//! `legion-websearch` 的**执行体** —— 转发到 dgc 的 HTTP 壳（issue #855）。
//!
//! # 三块东西，别混
//!
//! | 类型 | 是什么 | 谁持有 |
//! |---|---|---|
//! | [`WebSearchRuntime`] | **跨轮的状态**：数据根（读开关）+ 本轮调用计数 | hook 与执行体**共用一个 `Arc`** |
//! | [`LegionWebSearchTool`] | 执行体（`impl Tool`） | `legion_toolset()` 装一份 |
//! | [`CapabilitySyncHook`](crate::capability_sync) | turn 边界按开关 add/remove（#867 之后管两个能力） | 装配时装进 agent |
//!
//! ⚠️ **计数不能放在工具实例的 `&self` 里**：`Tool::call` 拿不到 turn 上下文，
//! 它永远不知道「现在是第几轮」。所以「一轮 5 次」这个闸必须由**知道 turn 边界的那一方**
//! （hook 的 `TurnStart`）负责清零，工具只负责 +1 和判断。
//!
//! # ⚠️ 别在这里造第二份 token 缓存 / 别自己拼 base URL
//!
//! 地址走 [`DgcAccount::from_env`]（`DGC_BASE_URL` 三级解析），
//! token 走它已有的 refresh + 进程级缓存 + [`DgcAccount::invalidate_token_cache_for_self`]
//! （**按 session 路径清**，不是全局清 —— 理由见那个方法的注释）。
//! 两份缓存 = 两份过期时机 = 一定会有一份是错的。
//!
//! # ⚠️ 401 / 403 的重试是**一次**，不是循环
//!
//! 401 的处置是「作废缓存 → 重刷 → 再试一次」。重刷本身也可能 401（refresh token 也废了），
//! 那时候就该如实报「重新登录」—— 循环重试只会把一个确定的失败变成一串请求。
//!
//! # ⚠️ 计费回显**不能写死「免费」**
//!
//! #855 §7 的原话是「dgc 计费还没接线时写『本次免费（dgc 计费未接线）』」。
//! 那句话在 digitego-cloud#37 接线之后**立刻变成谎话**（它会一直说免费），
//! 而「以为不花钱」正是本工具最危险的一种误解。
//!
//! ⇒ **看响应里有没有计费字段，不写死、不猜**（dgc 自 #37 起每次成功都带 `billing`）：
//!
//! | dgc 响应 | 回显 |
//! |---|---|
//! | 带 `billing`，`credits > 0` | `本次消耗 N 积分 · 余额 M` |
//! | 带 `billing`，`credits == 0` | `本次消耗 0 积分 · 余额 M（<上游给的 reason>）` |
//! | 不带 `billing`（**旧版 dgc / 没接计费的壳**） | `本次消耗：dgc 未回传计费信息` |
//!
//! 第二行的 `reason` 由 dgc 给（跨工具一份：`schemas/billing_echo.py` 的 `UsageBilling`），
//! 客户端**原样透传、不解析、不自己拼定价** —— 定价改了不需要发版。
//!
//! ⚠️ 第三行只在回滚到旧版 dgc、或某个壳没接计费时才命中，**不是常态**。
//! 早先这里写的是「现在的情况」—— 自 #37 上线起那句就过期了。

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::{json, Value};

use legion_core::domain::websearch_tools::MAX_CALLS_PER_TURN;

use crate::dgc_account::{DgcAccount, DgcError, DgcResponse};
use crate::tools::platform_spec;

/// 搜索接口的路径（**带 `{base}` 之后的部分**）。
///
/// ⚠️ 只有这一处拼路径 —— base 由 [`DgcAccount::base_url`] 给，别在这里再算一次。
const SEARCH_PATH: &str = "/v1/web-search/search";

/// 上游对 `query` 的长度上限（1~128 字）。
const MAX_QUERY_CHARS: usize = 128;

/// 上游 `count` 的上限 / 默认值。
const MAX_COUNT: u32 = 50;
/// ⚠️ **3，不是上游的 10**（2026-11-22 真机实测后改）。
///
/// 真机量过：`count: 3` 的返回是 **7289 字节**，单条约 **2.4 KB**（`summary`
/// 常常上千字、带代码块）。按上游默认 10 算，一次搜索就是 ~24 KB，
/// 直接吃掉一大截上下文，而多出来的那 7 条多半用不上。
///
/// 要更多就显式给 `count` —— 默认省上下文，需要时自己开口。
const DEFAULT_COUNT: u32 = 3;

// ─────────────────────────────────────────────────────────────
// 跨轮状态
// ─────────────────────────────────────────────────────────────

/// **跨轮状态** —— hook 与执行体共用一个 `Arc`。
///
/// | 字段 | 谁读 | 谁写 |
/// |---|---|---|
/// | `data_root` | 执行体（不需要）／hook（读开关） | 构造时定 |
/// | `agent_id` | **`enabled()` 拿它去查自己那一格** | 构造时定（永不变） |
/// | `round_calls` | 执行体（判上限） | hook 在 `TurnStart` 清零 |
///
/// ## ⚠️ `agent_id` 是**构造时绑死**的，这不是「构造时读书」
///
/// 这两件事必须分开看：
///
/// | 什么 | 什么时候定 | 为什么 |
/// |---|---|---|
/// | **绑哪个 agent** | 构造（永不变） | `Tool::call` / `Hook::apply` 都拿不到 turn 上下文，只有构造点知道「我是谁」 |
/// | **开关的值** | **每次 turn 现读** | 用户可能刚点了 toggle |
///
/// ⇒ 同一个 `WebSearchRuntime` 实例永远服务同一个 agent，
/// 但它读到的开关值每轮都可能变。两件事各在自己的位置解决。
pub struct WebSearchRuntime {
    /// 数据根（`~/.legion`）—— `preferences.json` 在这儿。
    ///
    /// ⚠️ **不在构造时 `Roots::detect()`**：那样测试会读到真实的 `~/.legion`
    /// （#319 那类「隔离失灵」）。装配点传进来，测试传临时目录。
    data_root: PathBuf,
    /// 这个运行时服务哪个 agent —— 拿它去 `preferences.json` 里查自己那一格。
    ///
    /// ⚠️ `None` = **调用方不知道自己是哪个 agent**。此时 [`enabled`](Self::enabled)
    /// 恒返回 `false`（关）—— 不是「用一个默认值」，因为**没有身份就没法
    /// 问「这个人开没开」**，而瞎猜的代价是花别人的钱。
    ///
    /// 生产路径永远给得出（`agent.id` 从装配点直接进来，issue #222 之后
    /// 身份不再从落盘结构里借）；`None` 只会出现在探针里。
    agent_id: Option<String>,
    /// 本轮已调用次数。`Relaxed` 够了 —— 它不是同步原语，只是一个闸门计数器。
    round_calls: AtomicUsize,
}

impl WebSearchRuntime {
    /// 生产 / 测试构造。
    ///
    /// ⚠️ `agent_id` 是 `Option`，但**生产路径永远给得出** —— 传 `None` 的
    /// 只有探针（那种环境下开关恒为关，见 [`enabled`](Self::enabled)）。
    pub fn new(data_root: impl Into<PathBuf>, agent_id: Option<String>) -> Self {
        Self {
            data_root: data_root.into(),
            agent_id,
            round_calls: AtomicUsize::new(0),
        }
    }

    pub fn data_root(&self) -> &std::path::Path {
        &self.data_root
    }

    /// 这个运行时服务哪个 agent（诊断用）。
    pub fn agent_id(&self) -> Option<&str> {
        self.agent_id.as_deref()
    }

    /// **这个 agent** 开了联网开关没有？
    ///
    /// # ⚠️ 默认开（2026-12-12 翻转），但三道异常闸仍是「不确定就关」
    ///
    /// 煊 2026-12-12 拍板：**从没表态过的 agent 默认开**。原先怕扣积分而默认关、
    /// 要用户手动点开，是考虑过度 —— 牺牲了服务体验；让用户按需关才合适。
    ///
    /// | 情况 | 结果 | 为什么 |
    /// |---|---|---|
    /// | 显式 `true` / 显式 `false` | 照读 | 用户主动选的，尤其显式 `false`（按需关闭）必须生效 |
    /// | 文件不存在 / 空 / 没这个 agent 的格 | **开** | 从没表态 ⇒ 默认开（本次翻转的语义） |
    /// | 不知道自己是哪个 agent（`agent_id: None`） | 关 | 没身份没法问，瞎猜 = 花别人的钱 |
    /// | 读文件失败（权限 / JSON 坏） | 关 + 日志 | **没读到 ≠ 确认没配过** —— 不能假设用户没关，保守不花钱 |
    ///
    /// # ⚠️ 每次都真读盘
    ///
    /// 不缓存：用户可能刚在输入框点了 toggle，而这一轮才刚开始。
    /// 缓存就等于「点了没反应，得等下一轮」—— 而这个文件很小，读盘是微秒级。
    /// （`prefs` 模块的判据本来就是「不缓存，要保证另一个进程改了能看见」。）
    pub fn enabled(&self) -> bool {
        let Some(agent) = &self.agent_id else {
            // ⚠️ 静默（不打日志）：探针里每轮都会走到这儿，打日志是纯噪声。
            //    真要排查「为什么搜不了」，`legion_toolset` 那边压根不会装它。
            return false;
        };
        match legion_core::preferences::load(&self.data_root) {
            // 只查**自己那一格** —— 别人的开关跟这个 agent 无关
            Ok(Some(p)) => p
                .web_search
                .as_ref()
                .and_then(|m| m.get(agent))
                .copied()
                // 缺这一格 ⇒ 从没表态 ⇒ 默认开；显式 false 仍在此被照读为关
                .unwrap_or(true),
            // 文件不存在 / 空 ⇒ 没有用户表态过 ⇒ 默认开
            Ok(None) => true,
            Err(e) => {
                // ⚠️ 不静默：用户开了开关却发现工具不见了，日志里得有原因
                tracing::warn!(
                    target: "legion::websearch",
                    agent = %agent,
                    "读 preferences.json 失败，联网开关按【关】处理：{e}"
                );
                false
            }
        }
    }

    /// 新的一轮开始 —— 计数清零。**只有 hook 该调它**。
    pub fn begin_turn(&self) {
        self.round_calls.store(0, Ordering::Relaxed);
    }

    /// 本轮还有额度吗？有就消耗一次。
    ///
    /// 返回 `None` = 还有额度；`Some(已用次数)` = 撞上限了。
    ///
    /// ⚠️ `pub(crate)` 而不是 `pub`：只有钩子（同 crate）和本文件的测试需要它，
    /// 外面（工具表 / 前端）不该能直接拨这个计数器。
    pub(crate) fn take_call(&self) -> Option<usize> {
        let used = self.round_calls.fetch_add(1, Ordering::Relaxed) + 1;
        if used > MAX_CALLS_PER_TURN {
            Some(used - 1)
        } else {
            None
        }
    }
}

// ─────────────────────────────────────────────────────────────
// 执行体
// ─────────────────────────────────────────────────────────────

/// `legion-websearch` 的执行体。
pub struct LegionWebSearchTool {
    runtime: Arc<WebSearchRuntime>,
    account: AccountSource,
}

/// 「这个工具用哪个 `DgcAccount`」—— 生产走环境，测试注入。
///
/// ⚠️ `Fixed` 存在的唯一理由是**测试要能塞假 transport**
/// （`DgcAccount::with_transport`），而不是「支持多账号」。
///
/// ⚠️ 两种都用 `Arc` 收口：`DgcAccount` 故意没有 `Clone`（它持有传输层与
/// session 路径，复制一份会让「连哪里 / 用谁的会话」出现两个答案），
/// 而 `spawn_blocking` 需要把账户 move 进闭包 —— `Arc` 正好。
///
/// ⚠️ **`pub(crate)` 是 #867 改的**：`datapro_tool` 用同一套「从哪取账户」的
/// 逻辑。复制一份的代价是「生产走环境 / 测试注入」这条规则有两个实现，
/// 而其中一份会慢慢忘了 `from_env` 是**每次现造**（`DGC_BASE_URL` 运行期可覆盖）。
pub(crate) enum AccountSource {
    /// 生产：每次调用现造（`from_env` 只读环境变量 + 一个路径，很便宜）。
    ///
    /// ⚠️ 现造而不是构造时存一份：`DGC_BASE_URL` 是**运行期**可覆盖的（dev 排障），
    /// 存一份就等于把「我在启动时装的是什么」当成了「现在该连哪里」。
    FromEnv,
    /// 测试：固定一个（已经绑好假 transport）。
    Fixed(Arc<DgcAccount>),
}

impl AccountSource {
    pub(crate) fn resolve(&self) -> Result<Arc<DgcAccount>> {
        match self {
            Self::FromEnv => DgcAccount::from_env()
                .map(Arc::new)
                .map_err(|e| anyhow::anyhow!("{e}")),
            Self::Fixed(a) => Ok(Arc::clone(a)),
        }
    }
}

impl LegionWebSearchTool {
    /// 生产构造。
    pub fn new(runtime: Arc<WebSearchRuntime>) -> Self {
        Self {
            runtime,
            account: AccountSource::FromEnv,
        }
    }

    /// 测试构造：绑一个已经准备好的账户（假 transport / 临时 session）。
    pub fn with_account(runtime: Arc<WebSearchRuntime>, account: Arc<DgcAccount>) -> Self {
        Self {
            runtime,
            account: AccountSource::Fixed(account),
        }
    }

    pub fn runtime(&self) -> &Arc<WebSearchRuntime> {
        &self.runtime
    }
}

/// 解析出来的参数。
struct SearchArgs {
    query: String,
    count: u32,
}

fn parse_args(arguments: &str) -> Result<SearchArgs, String> {
    let v: Value = if arguments.trim().is_empty() {
        return Err("缺 `query`（搜索词，1~128 字）".to_string());
    } else {
        serde_json::from_str(arguments)
            .map_err(|e| format!("参数不是合法 JSON：{e}（收到：{arguments}）"))?
    };

    let query = v
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "缺 `query`（搜索词，1~128 字）".to_string())?
        .to_string();

    // ⚠️ 按**字符**数，不是字节数 —— 128 个汉字是 384 字节，按字节判会误伤。
    let chars = query.chars().count();
    if chars > MAX_QUERY_CHARS {
        return Err(format!(
            "`query` {chars} 字，超过上游上限 {MAX_QUERY_CHARS} 字 —— 收窄一点再搜"
        ));
    }

    // `count` 超范围**夹紧**（不是报错）：它只是「要几条」，给个 100 的人
    // 想要的是「尽量多」，报错让他重调一次没有意义。
    let count = match v.get("count") {
        None | Some(Value::Null) => DEFAULT_COUNT,
        Some(c) => match c.as_u64() {
            Some(n) => (n as u32).clamp(1, MAX_COUNT),
            None => return Err(format!("`count` 必须是整数，收到的是：{c}")),
        },
    };

    Ok(SearchArgs { query, count })
}

/// 失败信封 —— 跟别的平台工具同一个形状（`error` / `message` / `hint` / `changed`）。
pub(crate) fn err_envelope(
    code: &str,
    message: impl Into<String>,
    hint: impl Into<String>,
) -> String {
    json!({
        "error": code,
        "message": message.into(),
        "hint": hint.into(),
        "changed": [],
    })
    .to_string()
}

/// 一次搜索的原始结果（**已过 token / 401 重试**）。
enum Attempt {
    /// 200 且正文是 JSON。
    Ok(Value),
    /// 其他 —— 交给 [`explain`] 翻成人话。
    Failed(DgcError),
}

/// 发一次搜索请求（带 401 重试一次）。
///
/// # ⚠️ 为什么重试只有一次
///
/// 见文件头。第二次还 401 ⇒ refresh token 也废了 ⇒ 那就是「重新登录」，
/// 不是「再试一次」。
fn search_once(api: &DgcAccount, args: &SearchArgs) -> Attempt {
    let result = post_search(api, args);
    match result {
        Ok(resp) => match resp.status {
            // 401/403：作废缓存后**重试一次**
            401 | 403 => {
                // ⚠️ **按 session 路径清，不是全局清**（`invalidate_token_cache_for_self`）。
                //
                // 全局那个（`invalidate_token_cache`）会清掉进程里**任何**会话的缓存。
                // 生产上碰巧等价（一个进程一个 dgc 账号），但它分不清「谁的缓存」——
                // 代价实测过：本文件的两条 401 测试会清掉同进程里 `dgc_account`
                // 那些测试刚刷好的 token，害它们重刷、脚本错位（**Windows CI 真红过一次**：
                // `诊断_令牌被撤销直接判定_key_失效` 报「刷新响应里没有 access_token」）。
                //
                // 而「作废我自己的缓存」本来就是这件事的真实语义。
                api.invalidate_token_cache_for_self();
                match post_search(api, args) {
                    Ok(resp2) => finish(resp2),
                    Err(e) => Attempt::Failed(e),
                }
            }
            _ => finish(resp),
        },
        Err(e) => Attempt::Failed(e),
    }
}

fn post_search(api: &DgcAccount, args: &SearchArgs) -> Result<DgcResponse, DgcError> {
    api.post_json(
        SEARCH_PATH,
        json!({
            "query": args.query,
            "count": args.count,
            // ⚠️ **固定 false**（#855 §1 的实测建议）：`need_content=true` 会显著
            // 增加体积与延迟，而 15 秒的传输超时在真上游上够不够还没人验过。
            // 等真机验完再说 —— 别提前把参数暴露给 agent。
            "need_content": false,
        }),
    )
}

/// 把一次 HTTP 响应翻成 [`Attempt`]。
fn finish(resp: DgcResponse) -> Attempt {
    if (200..300).contains(&resp.status) {
        match serde_json::from_str::<Value>(&resp.body) {
            Ok(v) => Attempt::Ok(v),
            Err(e) => Attempt::Failed(DgcError::BadResponse(format!(
                "搜索响应不是 JSON：{e}（正文前 200 字：{}）",
                truncate(&resp.body, 200)
            ))),
        }
    } else if resp.status == 401 || resp.status == 403 {
        Attempt::Failed(DgcError::Unauthorized(resp.body))
    } else {
        Attempt::Failed(DgcError::Status {
            code: resp.status,
            body: resp.body,
        })
    }
}

/// 把错误翻成「agent 能据此行动」的 (code, message, hint)。
///
/// # ⚠️ 错误码必须分开
///
/// 糊成一句「搜索失败」的代价：用户看到「检查网络」，而真实原因是要重新登录 ——
/// 于是他检查了半小时网线（#855 §1 的错误码表就是为此写的）。
fn explain(e: &DgcError) -> (&'static str, String, &'static str) {
    match e {
        DgcError::NoBaseUrl => (
            "no_base_url",
            format!(
                "没配 {} —— 不知道 dgc 在哪",
                crate::dgc_account::BASE_URL_ENV
            ),
            "这是**配置问题**，不是网络问题：让用户设环境变量，或换一个装了地址的构建",
        ),
        DgcError::NotLoggedIn => (
            "not_logged_in",
            "没有登录态（会话文件不存在）".to_string(),
            "告诉用户去「设置 → 账户」登录，**别承诺你替他登录了**",
        ),
        DgcError::Unauthorized(why) => (
            "unauthorized",
            format!("登录态失效（401/403）：{}", truncate(why, 200)),
            "让用户重新登录。⚠️ 不要说成「网络问题」—— 网络是好的，是凭据不认了",
        ),
        DgcError::Status { code: 429, .. } => (
            "rate_limited",
            "搜索太频繁（429，限流 60 次/分钟）".to_string(),
            "稍后再试。⚠️ **别自动重试** —— 退避重试会更久才恢复",
        ),
        DgcError::Status { code: 502, body } => (
            "upstream_down",
            format!("搜索上游全挂（502）：{}", truncate(body, 400)),
            "这是 dgc 侧上游的问题，不是你的 query 有问题。**别换关键词重试**",
        ),
        DgcError::Status { code: 503, .. } => (
            "no_provider",
            "服务端没配搜索上游（503）".to_string(),
            "这是**部署配置问题**，你改不了。告诉用户即可，别重试",
        ),
        DgcError::Status { code, body } => (
            "upstream_error",
            format!("dgc 返回 {code}：{}", truncate(body, 400)),
            "看 message 里的服务端原话再决定下一步",
        ),
        DgcError::Net(why) => (
            "network",
            format!("网络失败：{}", truncate(why, 300)),
            "检查网络 / dgc 是否可达。⚠️ 传输层全局超时 15 秒 —— 长期超时说明上游太慢",
        ),
        DgcError::BadResponse(why) => (
            "bad_response",
            format!("响应形状不对：{}", truncate(why, 300)),
            "多半是接口变了 —— 报 bug，别重试",
        ),
        DgcError::UnsupportedChannel(c) => {
            ("upstream_error", format!("不支持的登录渠道：{c}"), "报 bug")
        }
        DgcError::Session(why) => (
            "session_broken",
            format!("会话文件读写失败：{}", truncate(why, 300)),
            "让用户重新登录一次",
        ),
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/// 计费那一行（见文件头「计费回显不能写死免费」）。
///
/// ⚠️ **`pub(crate)` 是 #867 改的**：`datapro_tool` 也用同一份契约
/// （dgc 的 `billing: {credits, balance}` 对两个付费工具是同构的，见
/// `digitego-cloud` 的 `schemas/billing_echo.py`）。
/// 复制一份的代价：下次 dgc 改字段名，两处只修一处 ⇒ 「本次消耗未知」活在
/// 一个工具里很久没人发现。
///
/// ⚠️ 它**不**带「哪类数据」—— datapro 的 `dataset_type` 由调用方自己拼。
/// 这里只管钱的大小，不管数据是什么（那是业务语义，不是计费）。
///
/// # ⚠️ 安全边界：`reason` 是**上游给的原文**，会被原样展示给用户
///
/// `billing_line` 拼进去的 `reason`（`credits == 0` 时）不是我们写的字，
/// 是 dgc 回传的字符串。它最后进工具返回体 ⇒ **agent 拿到什么，用户就看到什么**，
/// 中间没有任何转义或过滤。
///
/// 所以有一条**跨仓的隐式约定**必须成立：
///
/// > dgc 侧的 `reason` **永远不能包含用户输入**（尤其是 search 的 `query` 原文）。
///
/// 已核（2026-11-24）：dgc 当前四种文案都是固定句式，`query_key` 只进 `meta`
/// 且是 hash。**但这条约定在 legion 这边无从验证** —— 我们只能选择信，
/// 或者每次拼接前做一次「这串里有没有出现本轮的 query」的检查。
///
/// 现在选的是「信」，理由是这行计费会把 query 原文再贴一遍给同一个用户、
/// 对他没有额外泄漏（他自己问的）。⚠️ **但如果将来 agent 的会话被多一个人看到
/// （共享会话 / 日志上报），这个假设就不再安全** —— 那时得在这里加检查。
/// 写在这里而不是只写在 issue 里：下一个改这行的人最先看到的是这段代码。
pub(crate) fn billing_line(resp: &Value) -> String {
    match resp.get("billing") {
        Some(b) => {
            let cost = b.get("credits").and_then(Value::as_i64);
            let balance = b.get("balance").and_then(Value::as_i64);
            let head = match (cost, balance) {
                (Some(c), Some(bal)) => format!("本次消耗 {c} 积分 · 余额 {bal}"),
                (Some(c), None) => format!("本次消耗 {c} 积分 · 余额未知"),
                (None, Some(bal)) => format!("本次消耗未知 · 余额 {bal}"),
                (None, None) => "本次消耗未知（dgc 回的计费字段里没有数）".to_string(),
            };
            /*
             * ⚠️ **`credits == 0` 必须把 `reason` 带出来**（#867 补）。
             *
             * dgc 的 `UsageBilling` 有四个字段：`credits` / `balance` / `free` / `reason`，
             * `reason` 是「没扣的原因（人话，可直接展示给用户）」。
             *
             * # 为什么这个边界真的会发生
             *
             * | 情形 | `credits` | `count` |
             * |---|---|---|
             * | 查不到（假成功） | 0 | 0 |
             * | **幂等命中**（同一 query 在 600s 桶内） | **0** | **> 0** |
             *
             * 第二行是真的：用户拿到数据、看到「本次消耗 0 积分」——
             * 他会以为「这次免费」或者「计费坏了」。
             * 真相是「这 600 秒内有人刚查过同一个 query」。
             * 不说这一句，用户对账时对不上（也看不到扣钱机制在工作）。
             *
             * ⇒ 只在 `credits == 0` 时拼（`credits > 0` 时 reason 通常是空，
             * 拼上去只会多占 context）。
             */
            if cost == Some(0) {
                if let Some(reason) = b.get("reason").and_then(Value::as_str) {
                    let reason = reason.trim();
                    if !reason.is_empty() {
                        return format!("{head}（{reason}）");
                    }
                }
            }
            head
        }
        // ⚠️ #867 之后**两个付费工具都会走到这里就怪了** —— dgc 的契约说
        //    `billing` 总是返回（`DataproResponse.billing` 没有默认值）。
        //    这条留着是因为：旧 dgc 构建 / 将来某个新端点可能不带它。
        //    真出现时不是「免费」，是「这一次没回传」—— 两个意思不一样。
        None => "本次消耗：dgc 未回传计费信息（不是「免费」—— 账在 dgc 侧算）".to_string(),
    }
}

/// 把上游结果裁成「我们承诺只依赖的那几个字段」。
///
/// ⚠️ **别读 `extra`** —— dgc 侧明确写了它「跨 provider 不归一」
/// （digitego-cloud#36 记着这段注释与实际不符的事）。
fn pick_results(resp: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let Some(list) = resp.get("results").and_then(Value::as_array) else {
        return out;
    };
    for r in list {
        let mut o = serde_json::Map::new();
        for k in [
            "title",
            "url",
            "snippet",
            "summary",
            "content",
            "site_name",
            "published_at",
            "score",
        ] {
            if let Some(v) = r.get(k) {
                // null 也带上：`"content": null` 明确表示「没给正文」，
                // 比字段缺失更好读（缺失会被 agent 当成「工具没实现这个字段」）。
                o.insert(k.to_string(), v.clone());
            }
        }
        out.push(Value::Object(o));
    }
    out
}

#[async_trait]
impl Tool for LegionWebSearchTool {
    fn spec(&self) -> ToolSpec {
        // ⚠️ 声明只有一份（在 `legion_core`）—— 这里读，不抄
        platform_spec(legion_core::domain::websearch_tools::NAME)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = match parse_args(arguments) {
            Ok(a) => a,
            Err(msg) => {
                return Ok(err_envelope(
                    "bad_arguments",
                    msg,
                    "例如 {\"query\":\"rust tokio 超时\",\"count\":5}",
                ))
            }
        };

        // ── 单轮上限（三层保护里唯一绕不过的一层，所以在**发请求之前**）──
        if let Some(used) = self.runtime.take_call() {
            return Ok(json!({
                "error": "round_limit",
                "message": format!(
                    "本轮已达 {MAX_CALLS_PER_TURN} 次搜索上限（已发出去 {used} 次），这一次**没有**发请求，不花钱",
                ),
                "hint": "把问题收窄，下一轮再搜；或者把已经拿到的 summary 读完再决定要不要再搜",
                "changed": [],
            })
            .to_string());
        }

        let api = match self.account.resolve() {
            Ok(a) => a,
            Err(e) => {
                return Ok(err_envelope(
                    "no_base_url",
                    e.to_string(),
                    format!(
                        "设 {} 环境变量，或换一个装了地址的构建",
                        crate::dgc_account::BASE_URL_ENV
                    ),
                ))
            }
        };

        // ⚠️ `UreqTransport` 是**阻塞**的（ureq）⇒ 不能在这个 async 上下文里直接跑，
        //    否则会占住执行器线程最长 15 秒（同 `fetch_tool` / `show_tool` 的判据）。
        let args_for_block = SearchArgs {
            query: args.query.clone(),
            count: args.count,
        };
        let attempt = tokio::task::spawn_blocking(move || search_once(&api, &args_for_block))
            .await
            .map_err(|e| anyhow::anyhow!("搜索任务 panic：{e}"))?;

        match attempt {
            Attempt::Ok(v) => {
                let results = pick_results(&v);
                let count = v
                    .get("count")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(results.len());
                Ok(json!({
                    "query": args.query,
                    "count": count,
                    "provider": v.get("provider").cloned().unwrap_or(Value::Null),
                    "degraded": v.get("degraded").cloned().unwrap_or(Value::Bool(false)),
                    "results": results,
                    // ⭐ 硬要求（#855 §7）：每次成功都要说清花了多少
                    "billing": billing_line(&v),
                })
                .to_string())
            }
            Attempt::Failed(e) => {
                let (code, message, hint) = explain(&e);
                Ok(err_envelope(code, message, hint))
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::dgc_account::{DgcRequest, DgcResult, DgcTransport, SESSION_FILE};
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;

    /// ⭐ **所有会碰 `REFRESH_GATE`（进程级 token 缓存）的测试，第一行都要拿这把锁。**
    ///
    /// # ⚠️ 这条不加的后果（本 PR 真踩了）
    ///
    /// `DgcAccount` 的 access_token 缓存是**进程级单槽**（`REFRESH_GATE`）。
    /// `dgc_account` 自己的测试用一把 `serial()` 串行 —— 但它们**管不到本文件**。
    ///
    /// 于是全量 `legion-ides --lib` **稳定红 1 条**：`诊断_*` 系列里随机某个，
    /// 报「响应形状不对：刷新响应里没有 access_token」。
    /// 那句话跟被测代码毫无关系，纯粹是「槽里的 token 不是我刷的」。
    ///
    /// 判据：**共享一个 `static` 就必须共享一把锁** —— 各自持锁等于没锁。
    /// （同 `browser_tool` 那次「进程内锁管不了多进程」，方向反过来：
    ///  这次是同一进程里不同测试模块各用各的锁。）
    fn gate() -> std::sync::MutexGuard<'static, ()> {
        crate::dgc_account::test_serial::lock()
    }

    /// 跑一个 async 测试体 —— **同步外壳**，这样锁不会跨 await 持有。
    ///
    /// ⚠️ 不用 `#[tokio::test]`：它生成的 `async fn` 里持着 `MutexGuard`，
    /// 那个 guard 就跨 await 了 —— clippy 的 `await_holding_lock` 会红
    /// （correctness 级，`-D warnings` 下直接失败），而且它**不是误报**：
    /// 跨 await 持 std 锁在真多线程 runtime 下会死锁。
    ///
    /// 锁在 async 块**外面**拿，语义完全一样（这些测试本来就是串行的）。
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("建测试 runtime")
            .block_on(fut)
    }

    /// 假传输：**按路径路由**，不按到达顺序。
    ///
    /// # ⚠️ 为什么按路径而不是按顺序（2026-11-22，本 PR 改的）
    ///
    /// 第一版是「按顺序回脚本」：先是 refresh、再是 search。它跑单个测试没问题，
    /// 但 `DgcAccount` 的 access_token 缓存是**进程级单槽**（`REFRESH_GATE`），
    /// 而 `cargo test` 默认多线程 ⇒ 两个测试的 session 路径不同，谁后刷谁占，
    /// 另一个的缓存被挤掉 ⇒ 它**多发一次 refresh** ⇒ 顺序脚本当场"用尽"。
    ///
    /// 那不是被测代码的病，是**测试自己假设了不该假设的东西**（判据：结构性
    /// 必然红 = 测试设计错，不是 flaky）。
    ///
    /// ⇒ 按路径路由：refresh 永远有得回（且每次换个 token），search 才吃脚本。
    /// 「多发了一次请求」仍然抓得住 —— 判据换成**search 的计数**，更精准：
    /// 我们关心的本来就是「搜索发了几次」。
    struct Fake {
        seen: Mutex<Vec<DgcRequest>>,
        /// 第 N 次 search 回什么（用尽 = panic，抓「多发了一次搜索」）
        search: Mutex<VecDeque<(u16, String)>>,
        /// 刷过几次 token —— 每次给不同的 access_token，免得跟缓存撞
        refreshes: AtomicUsize,
    }

    impl Fake {
        fn new(search: Vec<(u16, String)>) -> Arc<Self> {
            Arc::new(Self {
                seen: Mutex::new(Vec::new()),
                search: Mutex::new(search.into()),
                refreshes: AtomicUsize::new(0),
            })
        }

        /// 收到的 **search** 请求数（不含 refresh）。
        fn search_calls(&self) -> usize {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.path.ends_with(SEARCH_PATH))
                .count()
        }

        /// 收到的所有请求（诊断用）。
        fn calls(&self) -> usize {
            self.seen.lock().unwrap().len()
        }

        /// 第一个 search 请求的 body。
        fn first_search_body(&self) -> Value {
            let seen = self.seen.lock().unwrap();
            let req = seen
                .iter()
                .find(|r| r.path.ends_with(SEARCH_PATH))
                .expect("还没发过 search");
            serde_json::from_str(req.body.as_ref().expect("search 一定有 body")).unwrap()
        }
    }

    impl DgcTransport for Fake {
        fn call(&self, req: DgcRequest) -> DgcResult<DgcResponse> {
            self.seen.lock().unwrap().push(req.clone());

            // ① 刷 token：**无条件成功**，每次换个新的（见上面那段注释）
            if req.path.ends_with("/v1/auth/refresh") {
                let n = self
                    .refreshes
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                return Ok(DgcResponse {
                    status: 200,
                    body: json!({
                        "access_token": format!("a{n}"),
                        "refresh_token": format!("r{n}"),
                        "token_type": "Bearer",
                        "expires_in": 7200
                    })
                    .to_string(),
                    ..Default::default()
                });
            }

            // ② 搜索：吃脚本
            let mut q = self.search.lock().unwrap();
            let (status, body) = q
                .pop_front()
                .unwrap_or_else(|| panic!("search 脚本已用尽，但又收到了搜索请求：{req:?}"));
            Ok(DgcResponse {
                status,
                body,
                ..Default::default()
            })
        }
    }

    /// 临时目录 + 一个绑了假传输的账户（session 文件写死 refresh_token）。
    struct Fixture {
        _dir: tempfile::TempDir,
        account: Arc<DgcAccount>,
        fake: Arc<Fake>,
        runtime: Arc<WebSearchRuntime>,
    }

    fn fixture(search: Vec<(u16, String)>) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        std::fs::write(
            &path,
            "refresh_token = \"r1\"\nidentifier = \"me@example.com\"\n",
        )
        .unwrap();
        let fake = Fake::new(search);
        let account = Arc::new(DgcAccount::with_transport(
            "http://dgc.test",
            fake.clone() as Arc<dyn DgcTransport>,
            &path,
        ));
        let runtime = Arc::new(WebSearchRuntime::new(dir.path(), Some("t2".into())));
        Fixture {
            _dir: dir,
            account,
            fake,
            runtime,
        }
    }

    fn ok_search(count: usize) -> (u16, String) {
        (200, json!({"results": [], "count": count}).to_string())
    }

    async fn call(f: &Fixture, args: &str) -> Value {
        let tool = LegionWebSearchTool::with_account(f.runtime.clone(), Arc::clone(&f.account));
        let out = tool.call(args).await.unwrap();
        serde_json::from_str(&out).unwrap()
    }

    // ── 成功路径 ────────────────────────────────────────────

    #[test]
    fn 成功时带回_summary_和计费那一行() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![(
                200,
                json!({
                    "query": "rust",
                    "provider": "deepseek",
                    "degraded": false,
                    "count": 1,
                    "results": [{
                        "title": "Rust 官网",
                        "url": "https://www.rust-lang.org/",
                        "snippet": "短摘要",
                        "summary": "长摘要……",
                        "site_name": "rust-lang.org",
                        "published_at": null,
                        "score": 0.93,
                        "extra": {"internal": "不该被读"}
                    }]
                })
                .to_string(),
            )]);

            let v = call(&f, r#"{"query":"rust"}"#).await;
            assert_eq!(v["count"], 1);
            assert_eq!(v["results"][0]["summary"], "长摘要……");
            // ⚠️ `extra` 明确「跨 provider 不归一」⇒ 必须被过滤掉（digitego-cloud#36）
            assert!(
                v["results"][0].get("extra").is_none(),
                "结果里不该出现 extra：{v}"
            );

            // 计费那一行必须存在，且**不能说「本次免费」**
            let billing = v["billing"].as_str().expect("必须有 billing 字段");
            // ⚠️ 这个 fixture **没放** `billing` 字段 ⇒ 走的是兜底分支。
            //    断言的是「兜底文案长什么样」，**不是**「dgc 现在不回传」
            //    （自 digitego-cloud#37 起每次成功都回，已接线）。
            assert!(
                billing.contains("未回传"),
                "fixture 缺 billing 字段时应走兜底文案：{billing}"
            );
            // ⚠️ 断言的是**「本次免费」这个说法**，不是「免费」二字：
            //    文案里那句「不是『免费』—— 账在 dgc 侧算」正是为了防误解而写的。
            assert!(
                !billing.contains("本次免费"),
                "不能写成「本次免费」—— 那是 digitego-cloud#37 接线之后会过期的谎话：{billing}"
            );
        })
    }

    #[test]
    fn 有些计费字段就如实显示() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![(
                200,
                json!({"results": [], "count": 0, "billing": {"credits": 1, "balance": 98}})
                    .to_string(),
            )]);
            let v = call(&f, r#"{"query":"x"}"#).await;
            assert_eq!(v["billing"], "本次消耗 1 积分 · 余额 98");
        })
    }

    // ---------- `billing_line` 的 reason 闸门（#870）----------
    //
    // 为什么直接测这个纯函数、不走 `call()`：
    //   · 集成路径已经有上面那条「有些计费字段就如实显示」在守；
    //   · 这里要钉的是**分支选择的判据**（== 0 才拼 / 空串不拼 / > 0 不拼），
    //     不是「工具返回体里有 billing 字段」—— 两件事，两条测试。
    //   · 纯函数零 fixture、零 HTTP，跑得比集成测试快一个数量级。

    /// ⭐ `credits == 0` 时**必须**把上游的 `reason` 带出来。
    ///
    /// # 为什么这条得单独钉住
    ///
    /// dgc 的定价是「1 积分含 2 次搜索」⇒ 每两次就有一次 `credits == 0`。
    /// 而这些 0 的 `reason` 各不相同（全局未启用 / 上游无结果 / 幂等命中 / 组内非首次），
    /// 四种对用户是**完全不同的信息**——但只要有一步不拼 reason，
    /// 它们在界面上就都退化成「本次消耗 0 积分」。
    ///
    /// 后果不是「少显示一句」：用户连看两次「0 积分」就会得出「搜索免费」，
    /// 第三次被扣时以为被偷扣，而我们对那两次为什么免费**没有任何地方能解释**。
    ///
    /// ⚠️ 这条在 `billing_line` 里 `if cost == Some(0)` 那个分支被删掉时会红，
    /// 也就是它是真闸门，不是复述实现。
    #[test]
    fn credits_为_0_时必须带出上游给的原因() {
        // 下面四条是 dgc（digitego-cloud#37，`services/web_search/billing.py`）
        // **现有的全部**不扣费情形，文案是原文不是编的：
        //   1. 全局未启用计费（灰度 / 排障）
        //   2. 上游没拿到结果
        //   3. 幂等窗口内已扣过
        //   4. 组内非首次（1 积分含 N 次）
        // 第 5 条是第 4 条的**变体**（bundle_size / bundle_seq 都换了值）：
        // 钉「客户端只透传、不解析定价」—— 谁把「1 积分含 2 次」写死在客户端，这条会红。
        //
        // 用表驱动而不是复制五遍：dgc 再加一种不扣费情形，添一行就够。
        for reason in [
            "当前未启用计费（DGC_WEBSEARCH_PRICE_CREDITS=0）",
            "上游未返回结果，本次不计费",
            "同一幂等窗口内已扣过，本次不重复扣费",
            "本次不扣积分：1 积分含 2 次搜索（本组第 2 次）",
            "本次不扣积分：1 积分含 5 次搜索（本组第 3 次）",
        ] {
            let v = json!({
                "billing": { "credits": 0, "balance": 41, "free": true, "reason": reason }
            });
            let line = billing_line(&v);
            assert!(
                line.contains(reason),
                "credits=0 时 reason 必须原样出现，否则用户只看到「0 积分」：{line}"
            );
            assert!(line.contains("41"), "带 reason 不能把余额弄丢：{line}");
        }
    }

    /// `credits == 0` 但上游没给原因（缺键 / 空串 / 纯空白）
    /// ⇒ 退回「0 积分」，**不能留一对空括号**。
    ///
    /// 三种输入喂同一条断言是有意的：它们走的是同一段 `trim().is_empty()`
    /// 判断，拆成三条只会让将来放宽其中一种时另两种仍然绿。
    #[test]
    fn credits_为_0_且没给原因时不留空括号() {
        for billing in [
            json!({ "credits": 0, "balance": 41 }),
            json!({ "credits": 0, "balance": 41, "reason": "" }),
            json!({ "credits": 0, "balance": 41, "reason": "   " }),
        ] {
            let line = billing_line(&json!({ "billing": billing }));
            assert_eq!(
                line, "本次消耗 0 积分 · 余额 41",
                "空 reason 不该被拼上去（会多出一对空括号）：{line}"
            );
        }
    }

    /// `credits > 0` 时**不**拼 `reason`。
    ///
    /// # 这条钉的是一个「选择」，不是一个「事实」
    ///
    /// 代码注释里写的是「`credits > 0` 时 reason 通常是空」——「通常」意思是
    /// **这是观察，不是契约**。dgc 没有任何地方保证扣费成功时 reason 一定为空。
    ///
    /// 所以现在这个行为是有意的取舍：扣费成功时用户最需要的信息是钱数，
    /// 拼一段上游备注只会多占 context。
    ///
    /// ⚠️ 将来若有人把条件从 `cost == Some(0)` 放宽成「有 reason 就拼」
    /// （比如想让用户看到「provider 降级」这类备注），**这条会红——那是提醒，
    /// 不是拦路**：确认要改就同时改这条测试和代码注释，别让两边各说一套。
    #[test]
    fn credits_大于_0_时不拼原因() {
        let v = json!({
            "billing": { "credits": 1, "balance": 40, "reason": "内部备注：provider 降级" }
        });
        let line = billing_line(&v);
        assert_eq!(
            line, "本次消耗 1 积分 · 余额 40",
            "扣费成功时不该拼 reason：{line}"
        );
    }

    #[test]
    fn count_超范围夹紧而不是报错() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![ok_search(0)]);
            call(&f, r#"{"query":"x","count":999}"#).await;
            let body = f.fake.first_search_body();
            assert_eq!(body["count"], 50);
            assert_eq!(body["need_content"], false, "第一版固定 false");
        })
    }

    /// ⭐ **不给 `count` 时发 3，不是上游的 10**（2026-11-22 真机实测后改）。
    ///
    /// # 判据为什么看**发出去的 body**，不看返回里的 `count`
    ///
    /// 返回里的 `count` 是上游回显的 —— 用它验默认值，等于拿被测对象验自己。
    /// 只有 `first_search_body()` 那个才是「我们到底要了几条」。
    ///
    /// # 为什么要这个测试
    ///
    /// 默认值回 10 不会报错、不会变红，只会让每次搜索静默多吐 ~17 KB ——
    /// 没有任何一条判据会因此变红。那正是静默失败，得专门钉住。
    #[test]
    fn 不给_count_时默认发_3() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![ok_search(0)]);
            call(&f, r#"{"query":"x"}"#).await;
            let body = f.fake.first_search_body();
            assert_eq!(
                body["count"], 3,
                "默认值理由见 DEFAULT_COUNT 的文档：单条约 2.4 KB，按上游默认 10 算就是 ~24 KB"
            );
        })
    }

    /// 「要更多就显式给」—— 默认省上下文，但不堵死这条路。
    #[test]
    fn 显式给_count_就照发() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![ok_search(0)]);
            call(&f, r#"{"query":"x","count":8}"#).await;
            assert_eq!(f.fake.first_search_body()["count"], 8);
        })
    }

    // ── 参数 ───────────────────────────────────────────────

    #[test]
    fn query_超长报错且不发请求() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![]);
            let long = "字".repeat(200);
            let v = call(&f, &json!({ "query": long }).to_string()).await;
            assert_eq!(v["error"], "bad_arguments");
            assert_eq!(f.fake.calls(), 0, "参数不合法时**一个请求都不该发出去**");
        })
    }

    #[test]
    fn 空_query_报错() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![]);
            let v = call(&f, r#"{"query":"   "}"#).await;
            assert_eq!(v["error"], "bad_arguments");
            assert_eq!(f.fake.calls(), 0);
        })
    }

    // ── 单轮上限 ────────────────────────────────────────────

    #[test]
    fn 单轮上限撞上时不再发请求() {
        let _g = gate();
        block_on(async {
            let f = fixture(
                (0..MAX_CALLS_PER_TURN)
                    .map(|_| ok_search(0))
                    .collect::<Vec<_>>(),
            );

            for i in 0..MAX_CALLS_PER_TURN {
                let v = call(&f, r#"{"query":"x"}"#).await;
                assert!(v["error"].is_null(), "第 {i} 次该成功：{v}");
            }
            let before = f.fake.search_calls();
            assert_eq!(before, MAX_CALLS_PER_TURN);

            let v = call(&f, r#"{"query":"x"}"#).await;
            assert_eq!(v["error"], "round_limit");
            assert_eq!(
                f.fake.search_calls(),
                before,
                "⚠️ 撞上限那一次**必须一个搜索请求都没发**（判据是对面日志，不是本地报错）"
            );
        })
    }

    #[test]
    fn 新一轮开始时计数清零() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![ok_search(0), ok_search(0)]);
            call(&f, r#"{"query":"x"}"#).await;
            f.runtime.begin_turn();
            let v = call(&f, r#"{"query":"x"}"#).await;
            assert!(v["error"].is_null(), "清零后应该又能搜：{v}");
        })
    }

    // ── 错误码分支 ──────────────────────────────────────────

    #[test]
    fn 限流不自动重试() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![(429, json!({"detail": "too many"}).to_string())]);
            let v = call(&f, r#"{"query":"x"}"#).await;
            assert_eq!(v["error"], "rate_limited");
            assert_eq!(
                f.fake.search_calls(),
                1,
                "429 **不该**触发重试 —— 退避重试会让限流更久"
            );
        })
    }

    #[test]
    fn 上游全挂带出_detail() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![(
                502,
                json!({"detail": {"providers": {"deepseek": "timeout"}}}).to_string(),
            )]);
            let v = call(&f, r#"{"query":"x"}"#).await;
            assert_eq!(v["error"], "upstream_down");
            assert!(
                v["message"].as_str().unwrap().contains("timeout"),
                "502 要把逐家原因带出来：{v}"
            );
        })
    }

    #[test]
    fn 未配置上游报_503_而不是网络错() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![(503, json!({"detail": "no provider"}).to_string())]);
            let v = call(&f, r#"{"query":"x"}"#).await;
            assert_eq!(v["error"], "no_provider");
            assert_ne!(v["error"], "network", "503 是部署配置问题，不是网络问题");
        })
    }

    #[test]
    fn 会话过期时作废缓存后重试一次() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![
                (401, json!({"detail": "expired"}).to_string()),
                ok_search(0),
            ]);
            let v = call(&f, r#"{"query":"x"}"#).await;
            assert!(v["error"].is_null(), "401 后重试一次应该成功：{v}");
            assert_eq!(f.fake.search_calls(), 2);
        })
    }

    #[test]
    fn 两次会话过期如实说重新登录() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![
                (401, json!({"detail": "expired"}).to_string()),
                (401, json!({"detail": "still expired"}).to_string()),
            ]);
            let v = call(&f, r#"{"query":"x"}"#).await;
            assert_eq!(v["error"], "unauthorized");
            assert!(
                v["hint"].as_str().unwrap().contains("重新登录"),
                "401 的处置是重新登录，不是检查网络：{v}"
            );
            assert_eq!(
                f.fake.search_calls(),
                2,
                "只重试一次，不循环（第二次还 401 = refresh token 也废了）"
            );
        })
    }

    // ── 开关（偏好的读写）──────────────────────────────────

    #[test]
    fn 开关默认开_没有文件也是开() {
        let dir = tempfile::tempdir().unwrap();
        let rt = WebSearchRuntime::new(dir.path(), Some("t2".into()));
        assert!(rt.enabled(), "没有 preferences.json ⇒ 从没表态 ⇒ 默认开");
    }

    /// 往 `preferences.json` 写一份 `webSearch` 分桶表。
    fn set_buckets(root: &std::path::Path, buckets: &[(&str, bool)]) {
        let mut m = std::collections::BTreeMap::new();
        for (agent, on) in buckets {
            m.insert((*agent).to_string(), *on);
        }
        let prefs = legion_core::preferences::Preferences {
            web_search: Some(m),
            ..Default::default()
        };
        legion_core::preferences::save(root, &prefs).unwrap();
    }

    #[test]
    fn 开关读的是自己那一格() {
        let dir = tempfile::tempdir().unwrap();
        set_buckets(dir.path(), &[("t2", true)]);
        let rt = WebSearchRuntime::new(dir.path(), Some("t2".into()));
        assert!(rt.enabled());
    }

    /// ⭐⭐ 这条是本设计的**存在理由** —— 第一版用全局 bool 时它是红的。
    ///
    /// 两个 agent 同时在跑：A 打开开关，**不该**改到 B 的 schema。
    #[test]
    fn 一个_agent_开开关不影响另一个() {
        let dir = tempfile::tempdir().unwrap();
        set_buckets(dir.path(), &[("t2", true), ("cet", false)]);

        let t2 = WebSearchRuntime::new(dir.path(), Some("t2".into()));
        let cet = WebSearchRuntime::new(dir.path(), Some("cet".into()));

        assert!(t2.enabled(), "t2 开了");
        assert!(!cet.enabled(), "⚠️ cet **不该**因为 t2 开了就跟着开");
    }

    /// 文件里有这个字段、但**没有我这个 agent 的格子** ⇒ 开（缺 key = 从没表态 ⇒ 默认开）。
    #[test]
    fn 别人的格子里有_自己那一格没有_是开() {
        let dir = tempfile::tempdir().unwrap();
        set_buckets(dir.path(), &[("cet", true)]);
        let rt = WebSearchRuntime::new(dir.path(), Some("t2".into()));
        assert!(rt.enabled(), "t2 从没表态 ⇒ 默认开，不受 cet 那格影响");
    }

    /// ⭐ 显式关必须盖过默认值：用户按需关闭是本次翻转的前提。
    #[test]
    fn 显式关掉必须生效() {
        let dir = tempfile::tempdir().unwrap();
        set_buckets(dir.path(), &[("t2", false)]);
        let rt = WebSearchRuntime::new(dir.path(), Some("t2".into()));
        assert!(!rt.enabled(), "显式 false 是用户主动关，必须盖住默认开");
    }

    /// ⚠️ **不知道自己是哪个 agent ⇒ 关**（不是「用一个默认值」）。
    ///
    /// 瞎猜的代价是「花了别人的钱」，而关着的代价只是「这次搜不了」。
    #[test]
    fn 没有身份就是关() {
        let dir = tempfile::tempdir().unwrap();
        // 文件里开着 —— 但没身份就查不到该信哪个
        set_buckets(dir.path(), &[("t2", true)]);
        let rt = WebSearchRuntime::new(dir.path(), None);
        assert!(
            !rt.enabled(),
            "没有 agent_id 时就算文件里有 t2:true 也不能开"
        );
    }
}
