//! **`legion-datapro` 的执行体**（issue #867）—— dgc 托管的专业数据集检索。
//!
//! # 它跟 `websearch_tool.rs` 的差别（三处，每一处都有代价）
//!
//! | | `legion-websearch` | **本文件** |
//! |---|---|---|
//! | 超时 | 15 秒（默认） | **65 秒** —— 上游实测 6.9~18.3 秒，`post_json_with_timeout` |
//! | 结果 | 裁成 8 个字段，全进 context | **原样落盘 + 给索引**，agent 自己 grep |
//! | 单轮上限 | 5 | **2**（成本 4.8 倍、体积最高 107 倍） |
//!
//! ## ⚠️ 超时为什么是 65 秒，而不是「给宽一点」
//!
//! dgc 侧上游 15~20 秒，而**幂等桶只有 30 秒**。客户端超时之后的重试会落到
//! 新桶 ⇒ **同一次检索扣两遍用户积分**。
//!
//! ```text
//! 15s 超时 ──→ 重试 ──→ 新桶（30s 才过）──→ 再扣 1 积分
//!         └──→ 上游那次可能跑完并计费了
//! ```
//!
//! ⇒ 宁可让用户等（进度条还在转），不能双扣。65 = 上游最坏 20 秒 × 3 + 余量，
//! 且**必须 > dgc 的 30 秒桶宽**。
//!
//! ## ⚠️ 落盘为什么比投影好（这条推翻了 #867 初版设计）
//!
//! 初版想「dgc 返回 2~5 KB 摘要」。但投影**有损** —— 会砍掉 95%，
//! 且要 dgc 事前猜「什么重要」。实测同一份工商数据里：
//!
//! | grep | 结果 |
//! |---|---|
//! | `企业名称` / `注册资本` / `股东` | ✅ 明文命中 |
//! | **`股东出资`** | **❌ MISS** —— 藏在 9 个「(JSON字符串)」字段里，占 item0 的 39% |
//!
//! ⇒ 任何字段白名单都会在某次上游调整后静默失效（表现为「这家公司没有变更记录」
//! 那种**假答案**）。所以：**原文全落盘（pretty-print、解开嵌套转义 JSON 不需要，
//! 因为 grep 命中的是原文），agent 按需决定读什么。**
//!
//! ## ⚠️ 同一 `dataset_type` 的字段名会变（ten 实测）
//!
//! | 时间 | dataset_type | items[0] 的键 |
//! |---|---|---|
//! | 11-22 | `stock_finance` | `证券代码` / `table` |
//! | 11-23 | `stock_finance` | `security_code` / `records` |
//!
//! ⇒ 索引生成**必须数据驱动**（遍历键名 + 长度），不能写死字段名。
//!
//! ## ⚠️ 判成功不在我们这侧
//!
//! 「`code==0` 且 `items` 非空」写在 dgc 的 `billing.settle()` 里 ——
//! 判据与扣费同处。`code=0 + items=[]` 是假成功，**dgc 已拦下并不计费**。
//! legion 收到 200 且 `count=0` 时按「查不到」展示即可，**不要再判一次成败**
//! （两处判据必然漂移，而它们决定扣不扣钱）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::{json, Value};

use legion_core::domain::datapro_tools::MAX_CALLS_PER_TURN;

use crate::dgc_account::{DgcAccount, DgcError, DgcResponse};
use crate::tools::platform_spec;
use crate::websearch_tool::{billing_line, AccountSource};

/// 检索接口的路径（**带 `{base}` 之后的部分**）。
///
/// ⚠️ 只有这一处拼路径 —— base 由 [`DgcAccount::base_url`] 给，别在这里再算一次。
const SEARCH_PATH: &str = "/v1/datapro/search";

/// 这个端点的超时。**必须 ≥60 秒**，理由见文件头（双扣）。
const TIMEOUT: Duration = Duration::from_secs(65);

/// `query` 的长度上限。
///
/// # ⚠️ **这个数字是 dgc 的，不是我们拍的**
///
/// `digitego-cloud/backend/src/digitego_cloud/schemas/datapro.py` 里
/// `DataproRequest.query` 是 `max_length=200`。超了它会回 **422**，
/// 而 422 在 legion 侧只能归到 `upstream_error`（用户看到的是“dgc 返回 422”）——
/// 明明是他自己写了一堆字，却看起来像服务端出错。
///
/// ⇒ 本地先挡，并且**挡的理由要说清是“一次只问一个意图”**，
/// 而不是“你字太多了”—— 后者会被当成限流。
///
/// ⚠️ 改这个数字之前先去对 dgc 那个 `max_length`——两边漂了就是上面那个 422。
/// 这里是**镜像值**，真相在 dgc，我不另造一份判据（只提前一步报错，好让 agent
/// 改 query 而不是把它当成服务故障）。
const MAX_QUERY_CHARS: usize = 200;

/// 返回给 agent 的索引正文上限（字符）。
///
/// # ⚠️ 为什么是 3 KB，以及为什么它真会被撞到（2026-11-23 真机实测）
///
/// 刚开始写的是「每条条目都列字段表」—— 真机一跑就撞了：
///
/// ```text
/// query=贵州茅台 注册资本 → 2 条 items，raw.json 266,836 字节
/// 每条 70+ 个字段 ⇒ 两张表就超过 3 KB，被 truncate
/// ```
///
/// 那不只浪费 token，还把 `items[1]` 的字段表**砍一半** ——
/// agent 看到的是「这个字段表不完整」，而他不知道是不完整。
///
/// ⇒ 改成「第一条详细 + 其余只给【与第一条不同的字段】」。
/// 字段名是数据驱动的（不写死），体积与条目数**线性无关**（只与字段差异有关）。
const INDEX_MAX_CHARS: usize = 3000;

// ─────────────────────────────────────────────────────────────
// 跨轮状态
// ─────────────────────────────────────────────────────────────

/// **跨轮状态** —— hook 与执行体共用一个 `Arc`。
///
/// 形状与 `WebSearchRuntime` 同构，但**是另一个实例**：两个能力的单轮额度
/// 分开计数（用户做一次调研，不该让「查工商」把「搜线索」的额度吃掉）。
///
/// | 字段 | 谁读 | 谁写 |
/// |---|---|---|
/// | `data_root` | 执行体（落盘）／hook（读开关） | 构造时定 |
/// | `agent_id` | **`enabled()` 拿它去查自己那一格** | 构造时定（永不变） |
/// | `round_calls` | 执行体（判上限） | hook 在 `TurnStart` 清零 |
///
/// ⚠️ `agent_id` 是**构造时绑死**的，而开关的值**每轮现读** —— 两件事别混
/// （`WebSearchRuntime` 的文件头把这条推导写透了，同一套判据）。
pub struct DataproRuntime {
    /// 数据根（`~/.legion`）—— `preferences.json` 和落盘目录都在这儿。
    ///
    /// ⚠️ **不在构造时 `Roots::detect()`**：那样测试会读到真实的 `~/.legion`。
    data_root: PathBuf,
    /// 这个运行时服务哪个 agent。
    ///
    /// ⚠️ `None` = 调用方不知道自己是哪个 agent ⇒ `enabled()` 恒 `false`。
    /// **没有身份就没法问「这个人开没开」**，而瞎猜的代价是花别人的钱。
    agent_id: Option<String>,
    /// 本轮已调用次数。
    round_calls: AtomicUsize,
}

impl DataproRuntime {
    pub fn new(data_root: impl Into<PathBuf>, agent_id: Option<String>) -> Self {
        Self {
            data_root: data_root.into(),
            agent_id,
            round_calls: AtomicUsize::new(0),
        }
    }

    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    pub fn agent_id(&self) -> Option<&str> {
        self.agent_id.as_deref()
    }

    /// **这个 agent** 开了「调研」开关没有？
    ///
    /// 默认开（2026-12-12 翻转，同 `WebSearchRuntime::enabled`）：
    /// 显式值照读；文件不存在 / 没这一格 ⇒ 开（从没表态 ⇒ 默认开）。
    /// 两道异常闸仍是关：不知道身份（瞎猜=花别人的钱）、读失败（没读到≠确认没配过）。
    pub fn enabled(&self) -> bool {
        let Some(agent) = &self.agent_id else {
            return false;
        };
        match legion_core::preferences::load(&self.data_root) {
            Ok(Some(p)) => p
                .data_pro
                .as_ref()
                .and_then(|m| m.get(agent))
                .copied()
                // 缺这一格 ⇒ 从没表态 ⇒ 默认开；显式 false 仍照读为关
                .unwrap_or(true),
            // 文件不存在 / 空 ⇒ 没有用户表态过 ⇒ 默认开
            Ok(None) => true,
            Err(e) => {
                tracing::warn!(
                    target: "legion::datapro",
                    agent = %agent,
                    "读 preferences.json 失败，调研开关按【关】处理：{e}"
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

/// `legion-datapro` 的执行体。
pub struct LegionDataproTool {
    runtime: Arc<DataproRuntime>,
    account: AccountSource,
}

impl LegionDataproTool {
    /// 生产构造。
    pub fn new(runtime: Arc<DataproRuntime>) -> Self {
        Self {
            runtime,
            account: AccountSource::FromEnv,
        }
    }

    /// 测试构造：绑一个已经准备好的账户（假 transport / 临时 session）。
    pub fn with_account(runtime: Arc<DataproRuntime>, account: Arc<DgcAccount>) -> Self {
        Self {
            runtime,
            account: AccountSource::Fixed(account),
        }
    }

    pub fn runtime(&self) -> &Arc<DataproRuntime> {
        &self.runtime
    }
}

/// 解析出来的参数。
struct SearchArgs {
    query: String,
}

fn parse_args(arguments: &str) -> Result<SearchArgs, String> {
    let v: Value = if arguments.trim().is_empty() {
        return Err("缺 `query`（查询意图）".to_string());
    } else {
        serde_json::from_str(arguments)
            .map_err(|e| format!("参数不是合法 JSON：{e}（收到：{arguments}）"))?
    };

    let query = v
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "缺 `query`（查询意图）".to_string())?
        .to_string();

    let chars = query.chars().count();
    if chars > MAX_QUERY_CHARS {
        return Err(format!(
            "`query` {chars} 字，超过 {MAX_QUERY_CHARS} 字 —— 一次只问一个明确意图"
        ));
    }

    Ok(SearchArgs { query })
}

/// 失败信封 —— 跟别的平台工具同一个形状（`error` / `message` / `hint` / `changed`）。
fn err_envelope(code: &str, message: impl Into<String>, hint: impl Into<String>) -> String {
    json!({
        "error": code,
        "message": message.into(),
        "hint": hint.into(),
        "changed": [],
    })
    .to_string()
}

/// 把错误翻成「agent 能据此行动」的 (code, message, hint)。
///
/// ⚠️ **与 `websearch_tool::explain` 是两份而不是一份**，因为文案里有
/// 三个数字是 datapro 特有的（限流 30/分钟、超时 65 秒、上游 15~20 秒）。
/// 把它们塞进共用函数会让 websearch 报错的提示里出现错误的数字 ——
/// 那比多一份更糟（agent 会照错的数字行动）。
///
/// **形状（code 的名字）是刻意对齐的**：agent 已经认识 `not_logged_in` /
/// `upstream_down` 那套。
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
            "查得太频繁（429，限流 30 次/分钟）".to_string(),
            "稍后再试。⚠️ **别自动重试** —— 退避重试会更久才恢复",
        ),
        DgcError::Status { code: 502, body } => (
            "upstream_down",
            format!("数据上游全挂（502）：{}", truncate(body, 400)),
            "这是 dgc 侧上游的问题，不是你的 query 有问题。**别换关键词重试**（每次都会花钱）",
        ),
        DgcError::Status { code: 503, .. } => (
            "no_provider",
            "服务端没配数据上游（503）".to_string(),
            "这是**部署配置问题**（dgc 侧没配 DGC_DATAPRO_API_KEY），你改不了。告诉用户即可，别重试",
        ),
        DgcError::Status { code, body } => (
            "upstream_error",
            format!("dgc 返回 {code}：{}", truncate(body, 400)),
            "看 message 里的服务端原话再决定下一步",
        ),
        DgcError::Net(why) => (
            "network",
            format!("网络失败：{}", truncate(why, 300)),
            "检查网络 / dgc 是否可达。⚠️ 本端点超时 65 秒（上游要 15~20 秒），\
             长期超时说明上游太慢 —— **别立刻重试**：重试可能再扣一次钱",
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

/// 一次检索的原始结果（**已过 token / 401 重试**）。
enum Attempt {
    Ok(Value),
    Failed(DgcError),
}

/// 发一次请求（带 401 重试一次，同 `websearch_tool::search_once`）。
///
/// ⚠️ **只重试 401/403**，不重试超时 / 5xx：这个端点重试一次就是多扣一次钱
/// （dgc 的幂等桶只有 30 秒，而一次调用就要 15~20 秒）。
/// 那条「重试一次」能成立，靠的是「作废 token 之后重发**同一个** query
/// 会落进同一个桶」—— 前提是两次请求的间隔 < 30 秒，而 401 通常秒回。
fn datapro_once(api: &DgcAccount, args: &SearchArgs) -> Attempt {
    let result = post_search(api, args);
    match result {
        Ok(resp) => match resp.status {
            401 | 403 => {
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
    // ⚠️ **必须走 `post_json_with_timeout`**（65 秒）。
    //    `post_json` 是 15 秒，而 datapro 上游 15~20 秒 —— 用它会**必然超时**，
    //    超时之后的重试落新幂等桶 ⇒ 双扣。
    api.post_json_with_timeout(SEARCH_PATH, json!({ "query": args.query }), TIMEOUT)
}

fn finish(resp: DgcResponse) -> Attempt {
    if (200..300).contains(&resp.status) {
        match serde_json::from_str::<Value>(&resp.body) {
            Ok(v) => Attempt::Ok(v),
            Err(e) => Attempt::Failed(DgcError::BadResponse(format!(
                "检索响应不是 JSON：{e}（正文前 200 字：{}）",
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

// ─────────────────────────────────────────────────────────────
// 落盘 + 索引
// ─────────────────────────────────────────────────────────────

/// 落盘之后拿到的三样东西（回给 agent 的定位信息）。
struct Saved {
    dir: PathBuf,
    raw_bytes: usize,
    index: String,
}

/// 把 `items` 原样落盘，并生成一份**数据驱动**的索引。
///
/// ⚠️ 落盘失败**不该让这次调用变成错误** —— 用户已经花了积分，结果拿到了。
/// 失败就退化成「只返回 index（从内存算）」，并在信封里标 `saved: null`。
fn save_items(
    data_root: &Path,
    items: &Value,
    query: &str,
    dataset_type: &str,
    trace_id: &str,
) -> std::result::Result<Saved, String> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let short: String = if trace_id.is_empty() {
        "notrace".to_string()
    } else {
        trace_id.chars().take(8).collect()
    };
    let dir = data_root.join("datapro").join(format!("{ts}-{short}"));

    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败：{e}"))?;

    // ⚠️ **pretty-print**：实测工商原文整份是 **1 行 1,083,224 字节** ——
    //    grep 命中会返回那一整行进 context，等于完全没省。
    let raw = serde_json::to_string_pretty(items).map_err(|e| format!("序列化 items 失败：{e}"))?;
    std::fs::write(dir.join("raw.json"), raw.as_bytes())
        .map_err(|e| format!("写 raw.json 失败：{e}"))?;

    let index = build_index(items, query, dataset_type, trace_id, raw.len());
    // ⚠️ 索引写盘失败同样不算致命（下面返回的同名内容还在内存里）
    let _ = std::fs::write(dir.join("index.md"), index.as_bytes());

    Ok(Saved {
        dir,
        raw_bytes: raw.len(),
        index,
    })
}

/// 一个 JSON 值的「类型名」（给索引的表格用）。
fn kind_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// 一个 JSON 值的「量级」（字符串=字符数 / 数组=元素数 / 对象=键数）。
///
/// ⚠️ **只回量级，不回值** —— 原文里可能含身份证号 / 手机号，
/// 索引是要进 context 的，值不进。
fn size_of(v: &Value) -> usize {
    match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 1,
        Value::String(s) => s.chars().count(),
        Value::Array(a) => a.len(),
        Value::Object(o) => o.len(),
    }
}

/// 生成索引 —— **数据驱动**，绝不写死字段名。
///
/// # ⚠️ 为什么必须数据驱动（ten 2026-11-23 实测）
///
/// 同一个 `dataset_type` 的 `items[0]` 键名会变：
///
/// | 时间 | dataset_type | 键 |
/// |---|---|---|
/// | 11-22 | `stock_finance` | `证券代码` / `table` / `field_meta` |
/// | 11-23 | `stock_finance` | `security_code` / `records` |
///
/// 写死字段名的索引会在某次上游调整后**静默失效** —— 表现为「这家公司没有
/// 变更记录」那种假答案（因为那一格是 `null` 而不是缺字段）。
fn build_index(
    items: &Value,
    query: &str,
    dataset_type: &str,
    trace_id: &str,
    raw_bytes: usize,
) -> String {
    let mut s = String::new();
    s.push_str("# datapro 索引\n\n");
    s.push_str(&format!("- query: {query}\n"));
    s.push_str(&format!("- dataset_type: {dataset_type}\n"));
    if !trace_id.is_empty() {
        s.push_str(&format!("- trace_id: {trace_id}\n"));
    }
    s.push_str(&format!("- raw.json: {raw_bytes} 字节\n\n"));

    let empty = Vec::new();
    let arr = items.as_array().unwrap_or(&empty);
    s.push_str(&format!("## 共 {} 条\n\n", arr.len()));

    // ⚠️ **只有第一条给完整字段表**（真机实测：2 条 × 70 字段就撞上限）
    //
    // 其余条目只列「与第一条**不同**的字段名」—— 这才是 agent 真正需要知道的东西：
    // 「items[1] 里另有《企业迁移记录》这个字段」，于是他去 grep 这个词。
    // 把相同字段重复 N 遍只是把原文拎成表格，没有多给任何信息。
    let base_keys: std::collections::BTreeSet<&String> = arr
        .first()
        .and_then(Value::as_object)
        .map(|o| o.keys().collect())
        .unwrap_or_default();

    if let Some(first) = arr.first() {
        s.push_str("### items[0]（完整字段表）\n\n");
        match first {
            Value::Object(obj) => {
                // ⚠️ BTreeMap 按 key 排序，输出**稳定**（同一份数据两次生成的索引一致，
                //    这样 agent 前后对比 / 人读 diff 都不会被 hash 顺序干扰）
                let sorted: BTreeMap<&String, &Value> = obj.iter().collect();
                s.push_str("| 字段 | 类型 | 量级 |\n|---|---|---|\n");
                for (k, v) in sorted {
                    s.push_str(&format!("| {k} | {} | {} |\n", kind_of(v), size_of(v)));
                }
                s.push('\n');
            }
            other => {
                s.push_str(&format!(
                    "（非对象：{}，量级 {}）\n\n",
                    kind_of(other),
                    size_of(other)
                ));
            }
        }
    }

    if arr.len() > 1 {
        s.push_str(&format!(
            "### 其余 {} 条：只列与 items[0] **不同**的字段\n\n",
            arr.len() - 1
        ));
        for (i, item) in arr.iter().enumerate().skip(1) {
            let Some(obj) = item.as_object() else {
                s.push_str(&format!("- items[{i}]：非对象（{}）\n", kind_of(item)));
                continue;
            };
            // 本条多出来的字段（且按名字排序，保证稳定）
            let extra: Vec<&String> = {
                let mut v: Vec<&String> = obj.keys().filter(|k| !base_keys.contains(k)).collect();
                v.sort();
                v
            };
            if extra.is_empty() {
                s.push_str(&format!(
                    "- items[{i}]：字段与 items[0] 相同（{} 个）\n",
                    obj.len()
                ));
            } else {
                let list: Vec<String> = extra
                    .iter()
                    .map(|k| format!("{k}({})", size_of(&obj[*k])))
                    .collect();
                s.push_str(&format!(
                    "- items[{i}]（{} 字段，比 items[0] 多 {} 个）：{}\n",
                    obj.len(),
                    extra.len(),
                    list.join("、"),
                ));
            }
        }
        s.push('\n');
    }

    s.push_str(
        "> ⚠️ 用 `grep -n \"关键词\" raw.json` 查具体值。\n\
         > ⚠️ 原文可能含身份证号 / 手机号 —— **别整份贴进回复**。\n",
    );

    // 截断（索引本身不该吃掉上下文）
    if s.chars().count() > INDEX_MAX_CHARS {
        let cut: String = s.chars().take(INDEX_MAX_CHARS).collect();
        format!("{cut}\n\n（索引已截断 —— 完整内容见 index.md）")
    } else {
        s
    }
}

/// 把成功的响应渲染成回给 agent 的信封。
///
/// ⚠️ **`count == 0` 不是错误**：dgc 已经判过「假成功不扣费」，
/// 这里只管如实说「没查到」。写成 `error` 会让 agent 去重试（再花一次钱）。
fn render_ok(resp: &Value, args: &SearchArgs, data_root: &Path) -> String {
    let items = resp.get("items").cloned().unwrap_or_else(|| json!([]));
    let count = resp
        .get("count")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or_else(|| items.as_array().map(Vec::len).unwrap_or(0));
    let dataset_type = resp
        .get("dataset_type")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let trace_id = resp.get("trace_id").and_then(Value::as_str).unwrap_or("");
    let hint = resp.get("hint").and_then(Value::as_str).unwrap_or("");

    // ⚠️ 计费行**复用** websearch 那一个函数（同一份 dgc 契约），
    //    但要在前面补上「哪类数据」—— 用户控制不了 dataset_type，
    //    所以他必须知道这次花在了什么上（#867 §5.3）。
    let billing = format!("{dataset_type} · {}", billing_line(resp));

    let saved = save_items(data_root, &items, &args.query, dataset_type, trace_id);

    let mut env = json!({
        "query": args.query,
        "dataset_type": dataset_type,
        "count": count,
        "trace_id": trace_id,
        "provider": resp.get("provider").cloned().unwrap_or(Value::Null),
        "billing": billing,
    });

    // ⚠️ `hint` 非空**必须透出**（上游的「受执行预算限制未查询…」）。
    //    吞掉它 agent 会以为「数据就是这么少」。
    if !hint.is_empty() {
        env["hint"] = json!(hint);
    }

    match &saved {
        Ok(s) => {
            env["saved"] = json!({
                "dir": s.dir.display().to_string(),
                "raw": s.dir.join("raw.json").display().to_string(),
                "index": s.dir.join("index.md").display().to_string(),
                "bytes": s.raw_bytes,
            });
            env["index"] = json!(s.index);
        }
        Err(e) => {
            // 落盘失败：数据还在内存里，至少给一份索引，但**说清没存下来**
            let index = build_index(&items, &args.query, dataset_type, trace_id, 0);
            env["index"] = json!(index);
            env["saved"] = Value::Null;
            env["save_error"] = json!(format!(
                "结果没能落盘（{e}）—— 下面是内存里的索引，原文这次拿不到"
            ));
        }
    }

    if count == 0 {
        // 不是错误，但要明确：「查不到」和「查到了但空」是两件事，
        // 而 dgc 的契约里 `items=[]` 就一定意味着「这次不计费」。
        env["note"] = json!("没查到匹配的数据（本次不计费 —— 判据在 dgc 侧）");
    }

    env.to_string()
}

#[async_trait]
impl Tool for LegionDataproTool {
    fn spec(&self) -> ToolSpec {
        // ⚠️ 声明只有一份（在 `legion_core`）—— 这里读，不抄
        platform_spec(legion_core::domain::datapro_tools::NAME)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = match parse_args(arguments) {
            Ok(a) => a,
            Err(msg) => {
                return Ok(err_envelope(
                    "bad_arguments",
                    msg,
                    "例如 {\"query\":\"贵州茅台 2025年第三季度 净利润\"}",
                ))
            }
        };

        // ── 单轮上限（唯一绕不过的一层，所以**在发请求之前**）──
        if let Some(used) = self.runtime.take_call() {
            return Ok(json!({
                "error": "round_limit",
                "message": format!(
                    "本轮已达 {MAX_CALLS_PER_TURN} 次专业数据查询上限（已发出去 {used} 次），这一次**没有**发请求，不花钱",
                ),
                "hint": "把问题收窄，下一轮再查；或者先把已经落盘的 index 读完再决定要不要再查",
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

        let data_root = self.runtime.data_root().to_path_buf();

        // ⚠️ `UreqTransport` 是**阻塞**的（ureq）⇒ 不能在这个 async 上下文里直接跑。
        //    落盘也一起放进去 —— 752 KB 的写盘同样不该占执行器线程。
        let out = tokio::task::spawn_blocking(move || {
            let args_for_block = SearchArgs {
                query: args.query.clone(),
            };
            match datapro_once(&api, &args_for_block) {
                Attempt::Ok(v) => render_ok(&v, &args_for_block, &data_root),
                Attempt::Failed(e) => {
                    let (code, message, hint) = explain(&e);
                    err_envelope(code, message, hint)
                }
            }
        })
        .await
        .map_err(|e| anyhow::anyhow!("专业数据查询任务 panic：{e}"))?;

        Ok(out)
    }
}

// ═══════════════════════════════════════════════════════════════
// 测试
// ═══════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dgc_account::{DgcRequest, DgcResult, DgcTransport, SESSION_FILE};
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;

    /// ⭐ **所有会碰 `REFRESH_GATE`（进程级 token 缓存）的测试，第一行都要拿这把锁。**
    ///
    /// 转调 crate 级那把（`dgc_account::test_serial`）—— **别在本模块再造一把**。
    /// 各自持锁等于没锁：`REFRESH_GATE` 是进程级单槽，两个模块各用各的锁时
    /// 照样会互相挤掉 token，表现是随机某个测试报「刷新响应里没有 access_token」。
    fn gate() -> std::sync::MutexGuard<'static, ()> {
        crate::dgc_account::test_serial::lock()
    }

    /// 跑一个 async 测试体 —— **同步外壳**，这样锁不会跨 await 持有。
    ///
    /// ⚠️ 不用 `#[tokio::test]`：它生成的 `async fn` 里持着 `MutexGuard`，
    /// 那个 guard 就跨 await 了 —— clippy 的 `await_holding_lock` 会红
    /// （correctness 级，`-D warnings` 下直接失败），而且它**不是误报**。
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("建测试 runtime")
            .block_on(fut)
    }

    /// 假传输：**按路径路由**，不按到达顺序（理由同 `websearch_tool` 的 `Fake`）：
    /// `REFRESH_GATE` 是进程级单槽，别人多刷一次 token 就会把顺序脚本打乱。
    struct Fake {
        seen: Mutex<Vec<DgcRequest>>,
        /// 第 N 次 datapro 请求回什么（用尽 = panic，抓「多发了一次」）
        search: Mutex<VecDeque<(u16, String)>>,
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

        /// 收到的 **datapro** 请求数（不含 refresh）—— 这是「有没有花钱」的判据。
        fn search_calls(&self) -> usize {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.path.ends_with(SEARCH_PATH))
                .count()
        }

        fn first_search_req(&self) -> DgcRequest {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.path.ends_with(SEARCH_PATH))
                .expect("还没发过 datapro 请求")
                .clone()
        }
    }

    impl DgcTransport for Fake {
        fn call(&self, req: DgcRequest) -> DgcResult<DgcResponse> {
            self.seen.lock().unwrap().push(req.clone());

            // ① 刷 token：无条件成功，每次换个新的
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

            // ② datapro：吃脚本
            let mut q = self.search.lock().unwrap();
            let (status, body) = q
                .pop_front()
                .unwrap_or_else(|| panic!("datapro 脚本已用尽，但又收到了请求：{req:?}"));
            Ok(DgcResponse {
                status,
                body,
                ..Default::default()
            })
        }
    }

    struct Fixture {
        /// ⚠️ 从没读过，但**必须是字段**（不是局部变量）——
        /// `TempDir` 一 drop 就删目录，而 `runtime` / `account` 里的 session 和
        /// 落盘目录都挂在它下面。写成局部 `_` 会在函数返回时当场清掉。
        _dir: tempfile::TempDir,
        account: Arc<DgcAccount>,
        fake: Arc<Fake>,
        runtime: Arc<DataproRuntime>,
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
        let runtime = Arc::new(DataproRuntime::new(dir.path(), Some("t2".into())));
        Fixture {
            _dir: dir,
            account,
            fake,
            runtime,
        }
    }

    /// 一份真实的响应形状（字段名照 ten 2026-11-23 实测：`items` + `dataset_type` + `trace_id`）。
    fn ok_body(items: Value, count: usize) -> (u16, String) {
        (
            200,
            json!({
                "query": "贵州茅台 净利润",
                "dataset_type": "stock_finance",
                "count": count,
                "trace_id": "c3e2dc174bda4d818221758099ca156f",
                "provider": "volcengine",
                "items": items,
                "billing": { "credits": 1, "balance": 97 }
            })
            .to_string(),
        )
    }

    async fn call(f: &Fixture, args: &str) -> Value {
        let tool = LegionDataproTool::with_account(f.runtime.clone(), Arc::clone(&f.account));
        let out = tool.call(args).await.unwrap();
        serde_json::from_str(&out).unwrap()
    }

    // ── 成功路径 ────────────────────────────────────────────

    #[test]
    fn 成功时落盘_给索引_且计费行带数据集类型() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![ok_body(
                json!([{
                    "证券代码": "600519",
                    "证券简称": "贵州茅台",
                    "净利润": 60827560000_i64,
                    "table": [{"报告期": "2025Q3", "净利润": 20000000000_i64}]
                }]),
                1,
            )]);

            let v = call(&f, r#"{"query":"贵州茅台 净利润"}"#).await;

            assert_eq!(v["count"], 1);
            assert_eq!(v["dataset_type"], "stock_finance");
            assert_eq!(v["trace_id"], "c3e2dc174bda4d818221758099ca156f");

            // ⭐ 计费行必须**带数据集类型** —— 用户控制不了 dataset_type，
            //    所以他得知道这次钱花在了什么上。
            let billing = v["billing"].as_str().unwrap();
            assert!(billing.contains("stock_finance"), "计费行缺类型：{billing}");
            assert!(
                billing.contains("本次消耗 1 积分"),
                "计费行缺钱数：{billing}"
            );
            assert!(billing.contains("余额 97"), "计费行缺余额：{billing}");

            // ⭐ 落盘：raw + index 都得在
            let saved = &v["saved"];
            assert!(!saved.is_null(), "成功路径必须落盘：{v}");
            let raw = saved["raw"].as_str().unwrap();
            let idx = saved["index"].as_str().unwrap();
            assert!(std::path::Path::new(raw).exists(), "raw.json 不存在：{raw}");
            assert!(std::path::Path::new(idx).exists(), "index.md 不存在：{idx}");

            // ⭐ 原文**必须能 grep 到**（这是「落盘而不是投影」的全部意义）
            let raw_text = std::fs::read_to_string(raw).unwrap();
            assert!(
                raw_text.contains("600519") && raw_text.contains("贵州茅台"),
                "落盘的原文里找不到关键值 —— 那 agent grep 就白费了"
            );

            // ⭐ 索引要给字段清单，而不是数据本身
            let index_text = v["index"].as_str().unwrap();
            assert!(
                index_text.contains("证券代码") && index_text.contains("净利润"),
                "索引里该列出字段名：{index_text}"
            );
        });
    }

    /// ⚠️ **索引必须是数据驱动**：同一个 `dataset_type` 上游改字段名也要能列出来。
    ///
    /// ten 2026-11-23 实测：`stock_finance` 从 `证券代码`/`table` 变成
    /// `security_code`/`records`。写死字段名的索引会在那次调整后**静默失效** ——
    /// 表现是「这家公司没有数据」那种假答案。
    #[test]
    fn 上游改字段名_索引照样列得出来() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![ok_body(
                json!([{
                    "security_code": "600519",
                    "records": [{ "period": "2025Q3" }],
                    "note": null
                }]),
                1,
            )]);

            let v = call(&f, r#"{"query":"贵州茅台"}"#).await;
            let index = v["index"].as_str().unwrap();

            assert!(
                index.contains("security_code") && index.contains("records"),
                "上游换成英文键名后索引空了 —— 那就是「假答案」的源头：{index}"
            );
            assert!(
                index.contains("null"),
                "值为 null 的字段也该列出来（缺字段和 null 是两件事）：{index}"
            );
        });
    }

    /// ⭐ `count == 0` **不是错误**：dgc 已判「假成功不扣费」，这里只管如实说。
    /// 写成 `error` 会让 agent 去重试 —— 而每次重试都是一次计费尝试。
    #[test]
    fn 查不到不是错误_而且要说清不计费() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![ok_body(json!([]), 0)]);
            let v = call(&f, r#"{"query":"不存在的公司"}"#).await;

            assert!(
                v.get("error").is_none(),
                "查不到不该给 error（那会让 agent 重试着花钱）：{v}"
            );
            assert_eq!(v["count"], 0);
            let note = v["note"].as_str().unwrap_or("");
            assert!(
                note.contains("不计费"),
                "必须说清这次不计费（判据在 dgc 侧）：{note}"
            );
        });
    }

    /// ⚠️ 上游的 `hint`（「受执行预算限制未查询…」）**必须透出**。
    /// 吞掉它 agent 会以为「数据就是这么少」，而不是「还有一部分没查」。
    #[test]
    fn 上游_hint_必须透传() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![(
                200,
                json!({
                    "count": 1,
                    "items": [{"a": 1}],
                    "dataset_type": "enterprise_info",
                    "trace_id": "t1",
                    "hint": "受执行预算限制，未查询「分支机构」"
                })
                .to_string(),
            )]);

            let v = call(&f, r#"{"query":"某公司 分支机构"}"#).await;
            assert_eq!(
                v["hint"], "受执行预算限制，未查询「分支机构」",
                "上游的 hint 被吞了 —— agent 会以为数据本来就是这么少"
            );
        });
    }

    // ── 超时（真钱判据）────────────────────────────────────

    /// ⭐⭐ **这个端点必须拿 65 秒，不是 15 秒。**
    ///
    /// 上游实测 6.9~18.3 秒，而 dgc 的幂等桶只有 30 秒：
    /// 15 秒超时 → 重试落新桶 → **同一次检索扣两遍用户积分**。
    #[test]
    fn 请求带_65_秒超时() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![ok_body(json!([{"a": 1}]), 1)]);
            let _ = call(&f, r#"{"query":"x"}"#).await;

            let req = f.fake.first_search_req();
            assert_eq!(
                req.timeout,
                Some(Duration::from_secs(65)),
                "datapro 必须拿 65 秒 —— 拿 15 秒就是「必然超时 → 重试 → 双扣」"
            );
            assert!(
                req.timeout.unwrap() > Duration::from_secs(30),
                "超时必须比 dgc 的 30 秒幂等桶宽，否则重试必然落在新桶里"
            );
        });
    }

    // ── 单轮上限 ────────────────────────────────────────────

    /// ⭐⭐ **第 3 次必须被挡，且 transport 层收不到这次请求。**
    ///
    /// 判据同 #855：看的是**发出去没有**，不是「本地报错了」。
    /// 「本地拒绝但仍然发了请求」= 白花钱，而这个工具一次 0.024 元。
    #[test]
    fn 单轮第_3_次被挡_且请求没发出去() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![
                ok_body(json!([{"a": 1}]), 1),
                ok_body(json!([{"a": 2}]), 1),
                // 第 3 次的响应故意也给一份 —— 如果它被 consume 了，
                // 说明请求真发出去了（下面断言 search_calls == 2 会抓住）
                ok_body(json!([{"a": 3}]), 1),
            ]);

            let _ = call(&f, r#"{"query":"a"}"#).await;
            let _ = call(&f, r#"{"query":"b"}"#).await;
            let v = call(&f, r#"{"query":"c"}"#).await;

            assert_eq!(v["error"], "round_limit");
            assert_eq!(
                f.fake.search_calls(),
                2,
                "⚠️ 第 3 次**没有发请求**才对 —— 发出去就是白花 0.024 元"
            );
            let msg = v["message"].as_str().unwrap();
            assert!(msg.contains("不花钱"), "文案要说清这次没花钱：{msg}");
        });
    }

    #[test]
    fn turn_开始会清零本轮计数() {
        let _g = gate();
        let f = fixture(vec![]);
        for _ in 0..MAX_CALLS_PER_TURN {
            f.runtime.take_call();
        }
        assert!(f.runtime.take_call().is_some(), "前提：已撞上限");
        f.runtime.begin_turn();
        assert!(f.runtime.take_call().is_none(), "turn 开始必须清零");
    }

    // ── 参数 ────────────────────────────────────────────────

    #[test]
    fn 缺_query_给_bad_arguments_且不发请求() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![]);
            let v = call(&f, "{}").await;
            assert_eq!(v["error"], "bad_arguments");
            assert_eq!(
                f.fake.search_calls(),
                0,
                "参数坏就不该发请求（发一次花一次）"
            );
        });
    }

    #[test]
    fn 不是_json_给_bad_arguments() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![]);
            let v = call(&f, "不是 json").await;
            assert_eq!(v["error"], "bad_arguments");
        });
    }

    #[test]
    fn 空_query_给_bad_arguments() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![]);
            let v = call(&f, r#"{"query":"   "}"#).await;
            assert_eq!(v["error"], "bad_arguments");
        });
    }

    #[test]
    fn 超长_query_被挡() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![]);
            let long = "啊".repeat(MAX_QUERY_CHARS + 1);
            let v = call(&f, &json!({ "query": long }).to_string()).await;
            assert_eq!(v["error"], "bad_arguments");
            let msg = v["message"].as_str().unwrap();
            assert!(msg.contains("超过"), "{msg}");
        });
    }

    /// ⚠️ 长度按**字符**数，不是字节数 —— 400 个汉字是 1200 字节，
    /// 按字节判会把正常的中文 query 全部误伤。
    #[test]
    fn query_长度按字符算_不按字节() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![ok_body(json!([{"a": 1}]), 1)]);
            let s = "茅".repeat(MAX_QUERY_CHARS); // 正好 400 个汉字 = 1200 字节
            let v = call(&f, &json!({ "query": s }).to_string()).await;
            assert!(
                v.get("error").is_none(),
                "恰好 400 个汉字不该被挡（按字节判会误伤中文）：{v}"
            );
        });
    }

    /// ⭐ **幂等命中：`credits=0` 但 `count>0`** —— `reason` 必须带出来。
    ///
    /// 这不是理论边界：dgc 的幂等桶是 600 秒，「同一 query 在桶内重查」
    /// 会拿到**完整数据但一分不扣**。用户看到「本次消耗 0 积分」会以为
    /// 「这次免费」或「计费坏了」—— 真相是「刚刚有人查过同一句」。
    ///
    /// ⚠️ 这条跟「查不到不计费」是两个不同的 `credits=0`：
    /// 那个 `count=0`，这个 `count>0`。不分清就会把「重复查询」说成「没查到」。
    #[test]
    fn 幂等命中_credits_为_0_时带出原因() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![(
                200,
                json!({
                    "count": 1,
                    "items": [{ "证券简称": "贵州茅台" }],
                    "dataset_type": "stock_finance",
                    "trace_id": "t1",
                    "billing": {
                        "credits": 0,
                        "balance": 97,
                        // ⚠️ 与 dgc 权威一致（`services/datapro/billing.py`）：
                        //    `credits == 0` 时 dgc **一定**回 `free: true`，文案也是原文。
                        //    别在这里编文案 —— 编了就等于拿编的那句做断言，
                        //    真文案改了测试也不会红。
                        "free": true,
                        "reason": "同一幂等窗口内已扣过，本次不重复扣费"
                    }
                })
                .to_string(),
            )]);

            let v = call(&f, r#"{"query":"贵州茅台"}"#).await;
            assert_eq!(v["count"], 1, "幂等命中也是拿到数据的");

            let billing = v["billing"].as_str().unwrap();
            assert!(
                billing.contains("本次消耗 0 积分"),
                "该如实说没扣：{billing}"
            );
            assert!(
                billing.contains("本次不重复扣费"),
                "⚠️ 不说 reason，用户会以为「免费」或「计费坏了」：{billing}"
            );
        });
    }

    // ── 索引体积（真机发现的 bug）─────────────────────────

    /// ⭐⭐ **多条 items 不能让索引爆炸**（2026-11-23 真机实测的 bug）。
    ///
    /// 真机：`贵州茅台 注册资本` → 2 条 items，每条 **70+ 字段**。
    /// 第一版索引对每条都列完整字段表 ⇒ 两张表就超 3 KB，被截断 ——
    /// 而且截断后 agent 看到的是「一张不完整的表」，他不知道是在哪里断的。
    ///
    /// ⇒ 现在：第一条详细，其余**只列与第一条不同的字段**。
    /// 这条测试就是拿真机那个形状（70 字段 × 10 条）去撞。
    #[test]
    fn 十条各七十字段_索引仍然装得下() {
        let _g = gate();
        block_on(async {
            // 造 10 条，每条 70 个字段（字段名同真机那个形状：中文 + 「(JSON字符串)」后缀）
            let mut items = Vec::new();
            for n in 0..10 {
                let mut o = serde_json::Map::new();
                for f in 0..70 {
                    let key = if f % 7 == 0 {
                        format!("字段{f}(JSON字符串)")
                    } else {
                        format!("字段{f}")
                    };
                    o.insert(key, json!(format!("值{n}-{f}").repeat(3)));
                }
                // 每条都多一个「只属于自己」的字段（模拟真机里 items[1] 多出的迁移记录）
                o.insert(format!("仅第{n}条有的字段"), json!("x".repeat(50)));
                items.push(Value::Object(o));
            }

            let f = fixture(vec![ok_body(json!(items), 10)]);
            let v = call(&f, r#"{"query":"某集团 分支机构"}"#).await;

            let index = v["index"].as_str().unwrap();
            let n = index.chars().count();
            assert!(
                n <= INDEX_MAX_CHARS + 100,
                "索引 {n} 字，超了上限 {INDEX_MAX_CHARS} —— 10 条 × 70 字段不该爆（现在是第一条详列 + 其余只给差异）"
            );
            assert!(
                !index.contains("索引已截断"),
                "不该被截断 —— 截断后 agent 看到的是「一张不完整的表」而不知道断在哪"
            );

            // 第二条多出来的那个字段必须列出来（这才是 agent 要 grep 的目标）
            assert!(
                index.contains("仅第1条有的字段"),
                "items[1] 独有的字段没列出来 —— 那 agent 不知道要去 grep 什么：\n{index}"
            );
            assert!(
                index.contains("比 items[0] 多"),
                "该告诉 agent「这条比第一条多了哪些字段」：\n{index}"
            );
        });
    }

    /// 字段完全相同的情形：不重复抄一遍字段名，只给条数和字段数。
    #[test]
    fn 字段完全相同的多条_只给摘要不重复抄() {
        let _g = gate();
        block_on(async {
            let one = json!({"公司名称": "A", "注册资本": "100万"});
            let f = fixture(vec![ok_body(json!([one.clone(), one.clone(), one]), 3)]);
            let v = call(&f, r#"{"query":"某公司"}"#).await;

            let index = v["index"].as_str().unwrap();
            assert!(index.contains("共 3 条"), "{index}");
            assert!(
                index.contains("字段与 items[0] 相同"),
                "字段相同的条目只要一句摘要，不要重抄：{index}"
            );
            // 「公司名称」在第一条的字段表里出现 1 次 + 标题里的 query，不该在每条里重抄
            assert!(
                index.matches("公司名称").count() <= 2,
                "字段名被重复抄了：{index}"
            );
        });
    }

    // ── 错误映射 ──────────────────────────────────────────────

    #[test]
    fn 状态_503_说清是部署配置问题_且劝别重试() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![(
                503,
                r#"{"detail":"DGC_DATAPRO_API_KEY 未配置"}"#.into(),
            )]);
            let v = call(&f, r#"{"query":"x"}"#).await;
            assert_eq!(v["error"], "no_provider");
            let hint = v["hint"].as_str().unwrap();
            assert!(hint.contains("部署") || hint.contains("配置"), "{hint}");
            assert!(hint.contains("别重试"), "{hint}");
        });
    }

    #[test]
    fn 状态_502_说清是上游挂了_别换关键词重试() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![(502, "upstream down".into())]);
            let v = call(&f, r#"{"query":"x"}"#).await;
            assert_eq!(v["error"], "upstream_down");
            let hint = v["hint"].as_str().unwrap();
            assert!(
                hint.contains("花钱"),
                "502 的提示里必须提「再试一次要花钱」—— 否则 agent 会换词重试：{hint}"
            );
        });
    }

    /// ⚠️ **429 的提示里必须是 30 次/分钟**（datapro 的实际限流），
    /// 不能是 websearch 那个 60 —— 两个端点的限流不同，数字写错 agent 会照错的等。
    #[test]
    fn 状态_429_的限流数字是_datapro_自己的() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![(429, "".into())]);
            let v = call(&f, r#"{"query":"x"}"#).await;
            assert_eq!(v["error"], "rate_limited");
            let msg = v["message"].as_str().unwrap();
            assert!(msg.contains("30"), "datapro 限流是 30 次/分钟：{msg}");
        });
    }

    #[test]
    fn 状态_401_会重试一次_第二次失败才报错() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![(401, "expired".into()), ok_body(json!([{"a": 1}]), 1)]);
            let v = call(&f, r#"{"query":"x"}"#).await;

            assert_eq!(v["count"], 1, "作废缓存 + 重试一次后该成功");
            assert_eq!(f.fake.search_calls(), 2, "401 之后该重发一次");
        });
    }

    // ── 落盘失败不致命 ──────────────────────────────────────

    /// ⚠️ 落盘失败**不该让这次调用变成错误** —— 用户已经花了积分，结果拿到了。
    /// 退化成「只返回内存里的索引」并**明确标出没存下来**。
    #[test]
    fn 落盘失败时仍然返回索引_并说明没存下来() {
        let _g = gate();
        block_on(async {
            let f = fixture(vec![ok_body(json!([{"a": 1}]), 1)]);

            // 把数据根变成一个**文件**而不是目录 ⇒ create_dir_all 必失败
            let bad_root = tempfile::tempdir().unwrap();
            let as_file = bad_root.path().join("not-a-dir");
            std::fs::write(&as_file, b"x").unwrap();

            let rt = Arc::new(DataproRuntime::new(as_file.clone(), Some("t2".into())));
            let tool = LegionDataproTool::with_account(rt, Arc::clone(&f.account));
            let out = tool.call(r#"{"query":"x"}"#).await.unwrap();
            let v: Value = serde_json::from_str(&out).unwrap();

            assert!(
                v.get("error").is_none(),
                "落盘失败不该变成调用失败（钱已经花了、数据已经拿到了）：{v}"
            );
            assert!(v["saved"].is_null(), "该标成没存下来");
            let err = v["save_error"].as_str().unwrap();
            assert!(err.contains("没能落盘"), "{err}");
            assert!(
                !v["index"].as_str().unwrap().is_empty(),
                "至少要给一份内存里的索引"
            );
        });
    }

    // ── 声明一致性 ──────────────────────────────────────────

    /// 执行体读的 `spec()` 必须与 `legion_core` 的声明**同源**（不能各写一份名字）。
    #[test]
    fn spec_名字与声明同源() {
        let f = fixture(vec![]);
        let tool = LegionDataproTool::new(f.runtime.clone());
        assert_eq!(tool.spec().name, legion_core::domain::datapro_tools::NAME);
        assert_eq!(tool.spec().name, "legion-datapro");
    }

    /// ⭐ 两个付费能力的单轮上限**必须不同**（2 vs 5）。
    ///
    /// 这条防的是「为了让 `capability_sync` 简单，把两个常量合并成一个」——
    /// 那会让 datapro 也能一轮跑 5 次 = 0.12 元。
    #[test]
    fn 单轮上限是_2() {
        // 为什么比 `websearch` 的 5 更严：成本 4.8 倍、体积最高 107 倍。
        //
        // ⚠️ 这里**不**再写 `assert!(MAX_CALLS_PER_TURN < websearch::MAX_CALLS_PER_TURN)`：
        // 两个都是 `const`，clippy 会报「assertion has a constant value」——
        // 而它想表达的那个意图（「必须更严」）用一句注释说清就够了。
        // 真要防止有人把两个值改成一样，下面这个 2 本身就钉住了。
        assert_eq!(MAX_CALLS_PER_TURN, 2);
    }
}
