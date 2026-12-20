//! **云账户（digitego-cloud）** —— 生产环境的凭据来源（issue #472）。
//!
//! # 它和 `FakeAccount` 是同一件事的两个答案
//!
//! 同一个问题「`api_key` / `base_url` 从哪拿」：
//!
//! | | 来源 | 类型 |
//! |---|---|---|
//! | 开发 / 测试 | `.env` 文件 | [`crate::FakeAccount`] |
//! | 生产 | 登录 digitego-cloud 下发 | [`DgcAccount`] |
//!
//! 组装方只认 `Arc<dyn CredentialSource>`，**不知道来源** —— 这是那层 trait 的全部意义。
//!
//! # ⚠️ `DGC_BASE_URL` 和 `IDES_BASE_URL` 是两件事
//!
//! | 变量 | 是什么 |
//! |---|---|
//! | `IDES_BASE_URL` | **LLM 的 OpenAI 兼容网关**（LLM provider，如 `https://api.deepseek.com`） |
//! | `DGC_BASE_URL` | **账户服务**的地址（digitego-cloud，如 `http://127.0.0.1:8100`） |
//!
//! 混用会得到一个很迷惑的现象：登录请求打到 LLM 网关上，回 404 或者模型报错。
//! ⇒ 本模块**只读 `DGC_BASE_URL`**，绝不碰 `IDES_*`。
//!
//! # 登录态：`~/.legion/session.toml`，**只存 refresh_token**
//!
//! 判据（不是取舍，是硬约束）：
//!
//! - `access_token` 只有 **7200 秒**，每次用之前现刷 ⇒ 存它没有任何收益，只有风险。
//! - `refresh_token` 有 **30 天**（`refresh_token_ttl_seconds = 2592000`），
//!   不存 ⇒ 每次开 app 都要重新收验证码邮件（桌面应用不可接受）。
//! - ⇒ **存最不坏的那一个**：短命、可 logout 立刻作废、可服务端撤销。
//!
//! ⚠️ **明文**（v1 不加密，与 `secrets.rs` 当初的拍板一致）。
//! 这里记下边界：`~/.legion` 是**用户资产**（人格/记忆/聊天记录，卸载不删、用户会想带走），
//! 而登录态是**设备级凭据**（该删、绝不能跟着备份上云）。
//! 两者的生命周期不同 ⇒ 将来上 OS 钥匙串时，**这个文件是第一个要搬走的**。
//!
//! # ⚠️ 为什么不复用 `secrets.rs`
//!
//! `secrets::resolve(name, scope)` 的语义是**按名字解析某个 agent 的某个 MCP server 的凭据**，
//! 给 `${secret:xxx}` 做插值，读一次、值不变。而登录态是**会话状态**——
//! 会过期、会轮换、全体 agent 共用一个用户账号（`domain/account.rs`：「不跨房间」）。
//!
//! 塞进 `Scope::Agent` 会变成「每个 agent 一份登录态」，**语义是错的**。
//! 塞进 `Scope::Root` 技术上能跑，但只是借用了那个目录 —— 机制对不上。
//! ⇒ 单独一个文件，不蹭别人的机制。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use legion_core::credentials::{BearerSource, CredentialError, CredentialSource, LlmCredentials};
// ⚠️ 充值相关类型从 core 引（#655）—— 形状在 core 定，这里只做 HTTP。
use legion_core::domain::account::{OrderStatus, PaymentError, PaymentOrder, PaymentPlan};

/// 会话文件名（在 `~/.legion/` 下）。
pub const SESSION_FILE: &str = "session.toml";

/// 账户服务地址的环境变量名。
///
/// ⚠️ **不是** `IDES_BASE_URL` —— 那个是 LLM 网关（见模块注释的表）。
pub const BASE_URL_ENV: &str = "DGC_BASE_URL";

/// 账户余额快照（`GET /v1/billing/balance`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Balance {
    /// 总余额（积分）。
    pub balance: i64,
    /// 当前可动用 —— 有冻结时**小于** `balance`。
    ///
    /// ⚠️ 「有钱但不能动」跟「没钱」不是一件事。额度判断按 `balance`
    /// （服务端设计者的判据），别拿这个当是否该充值的依据。
    pub available: i64,
}

/// LLM 令牌状态（`GET /v1/llm/status`，**不含 key**）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LlmStatus {
    /// 上次同步时 New API 那边剩下的额度。
    pub remain_quota: i64,
    /// 令牌被撤销了（`revoked_at` 非空）。
    pub revoked: bool,
}

/// LLM 令牌的**存在性**。
///
/// ⚠️ 这个枚举存在的理由：服务端用 **404** 表示「尚未申请过令牌」——
/// 那是**新账号的正常状态**，不是错误。如果让它走 `Err`，
/// 调用方（和日志）就会把正常状态当成故障去排查。
///
/// ⇒ 把「有没有」表达在**类型**里，而不是让调用方去比状态码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmTokenState {
    /// 有令牌 —— 里面的值可以拿去判断额度。
    Present(LlmStatus),
    /// **尚未申请过令牌**（新账号正常状态）。
    ///
    /// 该做的是调一次 [`DgcAccount::llm_credentials`] 把令牌建出来，**不是**报错给用户。
    NotRequested,
}

/// **一次 LLM 401 的真正原因** —— 定义在 core（跨 IPC 边界的东西形状由 core 定）。
///
/// ⚠️ 这里**只是重导出**，不是转发别名 —— 单一事实源在
/// `legion_core::domain::account::LlmAuthIssue`。别在这个文件里再定义一份
/// （两份枚举 = 两套判据，迟早漂移）。
pub use legion_core::domain::account::LlmAuthIssue;

/// 云账户出的错。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DgcError {
    /// 没配 `DGC_BASE_URL`。
    NoBaseUrl,
    /// 调用方给了一个我们不认识的登录渠道。
    ///
    /// ⚠️ 这是个**调用方 bug**，不是服务端问题 —— 所以它必须是独立变体，
    /// 不能混进 `Status` / `Unknown`：混进去以后上层没法把它映射成
    /// 「别让用户处置，报 bug」。
    UnsupportedChannel(String),
    /// 没登录（没有 session 文件）。
    NotLoggedIn,
    /// 服务端明确拒绝（401/403，refresh 已失效 ⇒ 需要重新登录）。
    Unauthorized(String),
    /// 服务端回了个非 2xx。
    Status { code: u16, body: String },
    /// 网络层失败。
    Net(String),
    /// 响应不是预期形状（多半是接口变了）。
    BadResponse(String),
    /// 读写 session 文件失败。
    Session(String),
}

impl std::fmt::Display for DgcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoBaseUrl => write!(f, "没配 {BASE_URL_ENV}"),
            Self::UnsupportedChannel(c) => {
                write!(f, "不支持的登录渠道：{c}（只有 email / sms）")
            }
            Self::NotLoggedIn => write!(f, "未登录（没有 session 文件）"),
            // ⚠️ 这里**不写「登录态已失效」** —— 那句话只在「带 token 的接口 401」时成立。
            // 登录接口的 401 是「验证码错」，发码接口的 401 什么都不像。
            // 写死一句语义，日志里就会出现 `BadCode ← 登录态已失效：验证码无效`
            // 这种自相矛盾的输出，把排查的人引到错方向。
            // ⇒ 只说发生了什么（谁拒绝的 + 服务端原话），**语义由调用点判定**
            //   （见 `auth_cmds::reason_of(ctx, e)`）。
            Self::Unauthorized(why) => write!(f, "服务端拒绝（401/403）：{why}"),
            Self::Status { code, body } => write!(f, "服务端返回 {code}：{body}"),
            Self::Net(why) => write!(f, "网络失败：{why}"),
            Self::BadResponse(why) => write!(f, "响应形状不对：{why}"),
            Self::Session(why) => write!(f, "session 文件读写失败：{why}"),
        }
    }
}

impl std::error::Error for DgcError {}

// ─────────────────────────────────────────────────────────────
// 传输层：抽成 trait 只为一件事 —— 测试不需要网络
// ─────────────────────────────────────────────────────────────

/// 一次调用的**默认**超时。
///
/// ⚠️ 15 秒是给「交互式端点」的（登录 / 下单 / 查余额）—— 那些超过 15 秒
/// 基本就是挂了。**慢端点必须自己传更长的**，见 [`DgcRequest::timeout`]。
pub const DEFAULT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// 响应体上限（64 MiB）。
///
/// # ⚠️ 为什么必须显式设，不能吃 ureq 的默认值
///
/// ureq 3 的默认体上限对 JSON 完全够，对**音频**不够：
/// TTS 的文本上限是 10000 计费字符 ⇒ 合成时长可达数分钟，
/// 24kHz 16bit mono 的 wav ≈ 48 KB/s ⇒ 10 分钟就 **28.8 MB**，
/// 会直接把一次正常合成卡在「响应体超限」上（错得很莫名）。
///
/// 64 MiB 留一倍余量；真超了说明契约漂了，报错比静默截断好。
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;

/// 一次 HTTP 调用的最小描述。
#[derive(Debug, Clone)]
pub struct DgcRequest {
    pub method: &'static str,
    /// 路径（`/v1/auth/login`），拼在 `base_url` 后面。
    pub path: String,
    /// 文本请求体（JSON）。**现有调用方一行不用改**。
    pub body: Option<String>,
    /// 二进制请求体 / **multipart 整包**（issue #1490）。
    ///
    /// # ⚠️ 为什么不是「把 body 改成 `Vec<u8>`」
    ///
    /// 那会让 12 处 JSON 调用方（登录 / 下单 / 查余额 / 搜索 / 检索）
    /// 每处都要 `.into_bytes()` —— 全是噪音，语义一个字没变。
    ///
    /// # ⚠️ 跟 `body` 同时给时，**这个赢**
    ///
    /// 两条都设是调用方的 bug（一个请求只有一个体），但静默挑一个
    /// 比 panic 好：multipart 拼的时候天然有 `body_bytes` 而没有 `body`。
    pub body_bytes: Option<Vec<u8>>,
    /// 显式 `Content-Type`。`None` = 沿用至今的 `application/json`。
    ///
    /// ⚠️ **multipart 必须带 boundary**，所以不能由传输层写死 ——
    /// boundary 是拼包的人（`media_common::multipart`）生成的，
    /// 传输层看不到它。
    pub content_type: Option<String>,
    /// 有就带 `Authorization: Bearer <token>`。
    pub bearer: Option<String>,
    /// 这次调用的超时。`None` = [`DEFAULT_TIMEOUT`]（15 秒）。
    ///
    /// # ⚠️ 为什么超时必须是**按请求**的，不是一个全局值
    ///
    /// 桶里现在有两种端点的耗时差 3 个数量级：
    ///
    /// | 端点 | 实测耗时 | 合适的超时 |
    /// |---|---|---|
    /// | 登录 / 下单 / 查余额 | 几十 ~ 几百 ms | 15 秒（现状） |
    /// | **`/v1/datapro/search`** | **6.9 ~ 18.3 秒**（上游 15~20 秒） | **必须 ≥60 秒** |
    ///
    /// 用一个值同时服务两边，只能取最长的 —— 那等于让「dgc 真挂了」时
    /// 用户干等 60 秒才看到登录失败。反过来取短的（15 秒）则 datapro
    /// **必然超时**，而且超时之后的重试会落到 dgc 新的幂等桶
    /// （桶宽 30 秒）⇒ **同一次检索扣两遍钱**。
    ///
    /// ⇒ 短的留短、长的显式给长。这是 [#867] 的前置条件，不是优化。
    pub timeout: Option<std::time::Duration>,
}

/// 响应：状态码 + 正文（文本或二进制）+ 响应头。
///
/// ⚠️ **4xx/5xx 不当作 `Err`** —— 那会把「验证码错了」和「网线断了」糊成一件事，
/// 而这两种情况给用户的提示完全不同（一个是「重新输」一个是「检查网络」）。
///
/// # ⚠️ 两个字段各管一类体，**按端点选一个读**（issue #1490）
///
/// | 端点 | 读哪个 |
/// |---|---|
/// | 所有 JSON 端点（登录 / 搜索 / 检索 / ASR / OCR） | [`body`](Self::body) |
/// | **TTS**（回包是 wav） | [`body_bytes`](Self::body_bytes)，走 [`bytes`](Self::bytes) 拿 |
///
/// 判据在传输层：`Content-Type` 明说是非文本（`audio/*` / `application/octet-stream`）
/// ⇒ 不进 `body`（硬塞会坏 UTF-8），进 `body_bytes`。
/// 没声明 `Content-Type` 的按**文本**处理 —— 那是抓取工具的默认（`fetch.rs` 同一判据），
/// 而且现有所有端点都声明了 `application/json`，不能让「服务端忘写头」变成解析失败。
#[derive(Debug, Clone, Default)]
pub struct DgcResponse {
    pub status: u16,
    /// 文本体（JSON / 错误信封）。二进制响应这里是空串。
    pub body: String,
    /// 二进制体。文本响应这里是 `None`。
    pub body_bytes: Option<Vec<u8>>,
    /// 响应头，**名字小写**（`x-dgc-credits`）。
    ///
    /// ⚠️ 只给一个形状（`Vec<(String, String)>`）而不是 map：
    /// HTTP 允许同名头多次出现，收成 map 会静默丢掉后面的。
    /// 我们的消费面（`X-Dgc-*`）每个只会来一次，但形状不该替调用方决定。
    pub headers: Vec<(String, String)>,
}

impl DgcResponse {
    /// 成功（2xx）？
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// 响应体的**原始字节** —— 文本 / 二进制都走它，**字节一模一样**。
    ///
    /// ⚠️ UTF-8 的 `decode → encode` 是恒等的，所以文本体走这条路也不丢字节
    /// （不是「差不多」）。二进制端点（TTS）该用它，不是 `body`。
    pub fn bytes(&self) -> &[u8] {
        match &self.body_bytes {
            Some(b) => b,
            None => self.body.as_bytes(),
        }
    }

    /// 取一个响应头（**名字大小写不敏感**，见 [`headers`](Self::headers) 的注释）。
    pub fn header(&self, name: &str) -> Option<&str> {
        let lower = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| *k == lower)
            .map(|(_, v)| v.as_str())
    }

    /// 2xx 且正文能解析成 JSON。
    ///
    /// ⚠️ 解析失败返回 `Err(为什么会失败)`，**不是** `Ok(None)`：
    /// 「成功但不是 JSON」是个真错误（契约漂了），要能报出来。
    pub fn json(&self) -> Result<serde_json::Value, String> {
        serde_json::from_str(&self.body).map_err(|e| {
            format!(
                "响应不是合法 JSON：{e}（正文前 200 字：{}）",
                truncate(&self.body, 200)
            )
        })
    }
}

/// 按**字符**截断（不是字节 —— 中文会切出半个字）。
fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let cut: String = s.chars().take(max_chars).collect();
    format!("{cut}…")
}

pub type DgcResult<T> = Result<T, DgcError>;

/// **HTTP 传输** —— 唯一的目的：让测试能在没有服务端的情况下跑完整链路。
///
/// 判据：这一层只做「发出去、拿回来」，**不做任何判断**
/// （不看状态码含义、不解析 JSON）。判断都在 [`DgcAccount`] 里——
/// 那样 mock 换掉传输层时，被测逻辑一行都不会变。
pub trait DgcTransport: Send + Sync {
    fn call(&self, req: DgcRequest) -> DgcResult<DgcResponse>;
}

/// 真传输：`ureq`（阻塞）。
///
/// ⚠️ 用 `ureq` 不是「够用」——是它**已经在树上**（`legion-core` 的
/// `fetch.rs` / `mcp/transport.rs` 在用）⇒ 零新增下载。
pub struct UreqTransport;

impl DgcTransport for UreqTransport {
    fn call(&self, req: DgcRequest) -> DgcResult<DgcResponse> {
        // ⚠️ 每次现建一个 agent 是**故意的**：ureq 的超时是 agent 级配置，
        //    agent 本身很轻（一个连接池配置），而超时需要按请求变（见 `DgcRequest::timeout`）。
        //    别为了「省一个分配」把它提成字段 —— 那就又变回全局一个超时了。
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(req.timeout.unwrap_or(DEFAULT_TIMEOUT)))
            .user_agent(legion_core::USER_AGENT)
            // ⚠️⚠️ **必须关掉「4xx/5xx 当错误」**。
            //
            // ureq 默认把非 2xx 变成 `Err(StatusCode(u16))` —— 那个错误**只带码不带正文**，
            // 而 digitego-cloud 的关键信息全在正文里：
            //   `{"detail":"New API 未启用（DGC_NEWAPI_ENABLED=false）"}`
            //   `{"detail":"验证码错误"}`
            // 丢掉正文就只能报「失败」，用户不知道是「重输验证码」还是「找人开配置」。
            //
            // ⇒ 让所有响应都从 `Ok` 出来，状态码 + 正文都拿得到，判断交给上层。
            .http_status_as_error(false)
            .build()
            .into();

        let auth = req.bearer.as_ref().map(|t| format!("Bearer {t}"));

        // ⚠️ multipart 的 boundary 在 `content_type` 里，**不能写死**
        //    （写死 application/json 会让 multipart 请求变成一整块乱文本）。
        let content_type = req.content_type.clone();

        // ⚠️ `get` / `post` 返回的是**不同类型**（`RequestBuilder<WithoutBody>` vs
        //    `<WithBody>`）⇒ 不能塞进同一个 `match` 表达式。分支各写一遍，
        //    收口在 `finish`。
        let result = match req.method {
            "GET" => {
                let mut r = agent
                    .get(&req.path)
                    .header("Content-Type", "application/json");
                if let Some(a) = &auth {
                    r = r.header("Authorization", a);
                }
                // WithoutBody 上没有 `send` / `send_empty`，只有 `call`。
                // （GET 本来也不带 body —— 有 body 的 GET 不是我们需要的形状）
                r.call()
            }
            _ => {
                let mut r = agent.post(&req.path).header(
                    "Content-Type",
                    content_type.as_deref().unwrap_or("application/json"),
                );
                if let Some(a) = &auth {
                    r = r.header("Authorization", a);
                }
                // ⚠️ `body_bytes` 优先（见 `DgcRequest::body_bytes`）——
                //    multipart / 二进制只能走这条。
                match (&req.body_bytes, &req.body) {
                    (Some(b), _) => r.send(b.as_slice()),
                    (None, Some(b)) => r.send(b.as_str()),
                    (None, None) => r.send_empty(),
                }
            }
        };

        // 网络层失败（DNS/连接/超时）仍然要区分出来 —— 那是「检查网络」，
        // 跟「服务端说不行」是两件事。
        let mut resp = result.map_err(|e| DgcError::Net(e.to_string()))?;
        let status = resp.status().as_u16();

        // ⚠️ 头先取完再碰 body：`body_mut()` 是可变借，拿到之后 `headers()` 就借不了。
        //    名字统一转小写（HTTP 头名大小写不敏感，消费侧不该关心服务端写的是
        //    `X-Dgc-Credits` 还是 `x-dgc-credits`）。
        let headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_ascii_lowercase(),
                    // 非 ASCII 的头值（理论上不该有）用 lossy：丢掉它比把整次响应变成
                    // 「网络失败」好 —— 头不是主体，丢一个不能连累状态码和 body。
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect();

        // ⚠️ 读**字节**，不读字符串：TTS 回包是 wav，`read_to_string` 会在
        //    「invalid utf-8」上报错 —— 而那是一个**完全正常**的成功响应。
        let bytes = resp
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_vec()
            .map_err(|e| DgcError::Net(e.to_string()))?;

        // 文本 / 二进制分派（判据写在 `DgcResponse` 的注释里）：
        //   · 服务端明说非文本（audio/*、octet-stream、image/*…）⇒ 只走 bytes
        //   · 其余（含**没声明** Content-Type）⇒ 先试 UTF-8，能解就进 `body`
        let declared = headers
            .iter()
            .find(|(k, _)| k == "content-type")
            .map(|(_, v)| v.as_str());
        let is_text = match declared {
            None => true,
            Some(ct) => {
                let ct = ct.to_ascii_lowercase();
                ct.starts_with("text/")
                    || ct.contains("json")
                    || ct.contains("xml")
                    || ct.contains("x-www-form-urlencoded")
            }
        };

        let (body, body_bytes) = if is_text {
            match String::from_utf8(bytes) {
                Ok(s) => (s, None),
                // 声明是文本、实际不是 ⇒ 不静默 lossy（会把 JSON 的解析错误变成
                // 「字段缺失」这种更难查的现象）；把字节留着，让调用方看到
                // 「成功但不是 JSON」时能自己看原始字节。
                Err(e) => (String::new(), Some(e.into_bytes())),
            }
        } else {
            (String::new(), Some(bytes))
        };

        Ok(DgcResponse {
            status,
            body,
            body_bytes,
            headers,
        })
    }
}

// ─────────────────────────────────────────────────────────────
// 登录渠道
// ─────────────────────────────────────────────────────────────

/// 验证码走哪条投递通道。
///
/// ## ⚠️ 值是 `"sms"` 不是 `"phone"`
///
/// 「手机号」说的是**用户输入的东西是什么**，「sms」说的是**码怎么送到他手上**。
/// 服务端的 `channel` 字段要的是后者，所以它叫 `sms`。
///
/// 曾经想过「IPC 边界收 `phone`、这里翻译成 `sms`」——**否掉了**：
/// 参数名叫 `channel`，取值就该是通道名。造两层词汇只会多一份要同步的事实源，
/// 而且将来加「手机号 + 语音播报」时，`phone` 这个值根本表达不了两件事。
///
/// ## ⚠️ 路径和 `channel` 字段出自同一条判据
///
/// 见 [`Self::code_path`]：服务端会校验两者一致（不一致回 400），
/// 所以它们必须是同一处产出的两个视图，不能各写一份。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthChannel {
    /// 邮箱验证码。
    Email,
    /// 短信验证码。
    Sms,
}

impl AuthChannel {
    /// 人读的名字 —— **只用于日志和探针输出，wire 上不传**。
    ///
    /// ⚠️ 别拿它去填请求体的 `channel` 字段：那个字段是冗余的，
    /// 传了就得保证跟路径一致（见 [`DgcAccount::request_code`]）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Sms => "sms",
        }
    }

    /// 发码端点的路径 —— **这是渠道的唯一事实源**（请求体里不传 `channel`）。
    ///
    /// ⚠️ 穷尽 match 是刻意的：加新通道时编译器会逼你在这里填一个路径，
    /// 而不是让 `_ => 默认` 悄悄把新通道发到旧端点上。
    pub fn code_path(self) -> &'static str {
        match self {
            Self::Email => "/v1/auth/email/code",
            Self::Sms => "/v1/auth/sms/code",
        }
    }

    /// 从 IPC 传来的字符串解析。
    ///
    /// ⚠️ 不认识的渠道返回 `Err` 而不是默认成 `Email` ——
    /// 默认会让「前端传了个我们没实现的值」悄悄变成「发了一封邮件」，
    /// 用户等了半天的短信，实际上邮件躺在垃圾箱里。
    pub fn parse(s: &str) -> DgcResult<Self> {
        match s {
            "email" => Ok(Self::Email),
            "sms" => Ok(Self::Sms),
            other => Err(DgcError::UnsupportedChannel(other.to_string())),
        }
    }
}

// ─────────────────────────────────────────────────────────────
// 会话文件
// ─────────────────────────────────────────────────────────────

/// 落盘的登录态 —— **只有 refresh_token**。
///
/// ⚠️ 别加 `access_token` 字段。理由见模块注释：它 7200 秒就废，
/// 存下来只会多一个泄露面、换不到任何好处。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Session {
    /// 服务端给的、30 天有效的那一个。
    refresh_token: String,
    /// 上次登录用的 identifier（邮箱/手机号）。
    ///
    /// ⚠️ 存它不是为了「自动重登」（做不到），是为了两件事：
    ///   1. 界面上能显示「当前登录的是谁」；
    ///   2. refresh 失效时，用户知道该用哪个邮箱重新收码。
    identifier: String,
}

// ─────────────────────────────────────────────────────────────
// 账户
// ─────────────────────────────────────────────────────────────

// ─────────────────────────────────────────────────────────────
// 进程级刷新闸门（#622）
// ─────────────────────────────────────────────────────────────

/// 一份**只存在于内存**的 access_token。
///
/// ⚠️ **绝不落盘** —— 既有判据：access token 7200 秒就废，
/// 存下去只有风险没有收益（测试 `登录之后 access_token 不落盘` 钉着）。
/// 进程重启后重新刷一次，那一次是**该花的**。
struct CachedAccessToken {
    token: String,
    /// 保守的过期时刻（服务端 TTL 的 80%）。
    expires_at: std::time::Instant,
    /// 这一份属于哪个 session 文件。
    ///
    /// ⚠️ **必须绑** —— 否则「登出再登另一个号」会拿到前一个号的 token。
    /// 那是把两个用户的身份混在一起，比 401 糟糕得多。
    session_path: std::path::PathBuf,
}

/// ⭐⭐ **进程级**的刷新闸门（#622）。
///
/// # ⚠️⚠️ 为什么必须是全局的，不是每个 `DgcAccount` 一把
///
/// `DgcAccount::from_env()` 每次调用都 new 一个新实例：
///
/// | 调用点 | 用途 |
/// |---|---|
/// | `resolve_sources()` | 拿 provider 凭据 |
/// | `model_refresh::fetch` | 拉模型清单 |
/// | `model_cmds::list_models` | 给前端下拉框 |
/// | `balance()` / `llm_status()` | 读余额 / 诊断 |
///
/// **每个实例一把锁等于没锁** —— 它们共享的是同一个 `session.toml`。
/// 而这正是 #622 那个风暴的来源：5 路并发，各自 new 一个实例，各自刷一次。
///
/// ⇒ 闸门必须是 `static`，全进程一个。
///
/// # 它同时干了 two 件事
///
/// 1. **single-flight** —— 同一时刻只有一个 refresh 在飞
/// 2. **缓存** —— 把刷新频率从「每次调用」降到「每 TTL 一次」
static REFRESH_GATE: std::sync::Mutex<Option<CachedAccessToken>> = std::sync::Mutex::new(None);

/// 去 digitego-cloud 登录、并下发 LLM 凭据。
///
/// 构造后**不持有任何 token** —— 每次都从 session 文件读、现刷。
/// 判据同 `CredentialSource` 的注释：缓存等于用过期凭据。
pub struct DgcAccount {
    base_url: String,
    transport: Arc<dyn DgcTransport>,
    session_path: PathBuf,
}

/// **编译期注入的账户服务地址**（release 包自带）。
///
/// ## ⭐ 为什么需要它（issue #486 的最后一个缺口）
///
/// release 包发给用户时不带环境变量 —— 用户机器上没人会替他 `export DGC_BASE_URL`。
/// 只靠 `std::env::var` 的话，**每一个打包出去的 release 都启动即死**。
///
/// 而这个地址不是密钥：它是公开的服务端点（用户随便 curl 一下就知道）。
/// 焊进二进制没有保密问题，恰恰相反 —— 焊进去才能「双击就能用」。
///
/// ## ⚠️ 优先级在 [`resolve_base_url`]，别单独用这个常量
const COMPILED_BASE_URL: Option<&str> = option_env!("DGC_BASE_URL");

/// 解析账户服务地址 —— **两级，运行期优先**。
///
/// ```text
/// ① std::env::var("DGC_BASE_URL")   ← dev / 排障：随时能改，不重编
/// ② option_env!("DGC_BASE_URL")     ← release：构建时从 secrets 焊进来
/// ③ 都没有 → NoBaseUrl               ← 明确报错，绝不给默认值
/// ```
///
/// ## ⚠️ 为什么运行期优先而不是编译期优先
///
/// 编译期优先的话，`tauri build --release` 打出来的包**永远**只能连构建时那个地址。
/// 用户想连自己的服务器？无解。我们想远程排查？无解。
///
/// 反过来，运行期没有时自动落到编译期那个值 —— 恰恰就是 release 包在用户机器上的情形。
/// 两种场景都照顾到了，而且**不需要判断自己是哪个构建**（`legion-ides` 根本不知道
/// tauri 的 `cfg(dev)`，它也不该知道）。
///
/// ## ⚠️ 空串和纯空白算「没配」
///
/// `.env` 里写了 `DGC_BASE_URL=` 是很常见的事故（复制模板忘了填）。
/// 把它当成「配了一个空地址」的话，ureq 会报一个跟真实原因完全无关的错。
fn resolve_base_url() -> DgcResult<String> {
    // ① 运行期（可覆盖，用于 dev / 排障）
    if let Ok(raw) = std::env::var(BASE_URL_ENV) {
        if let Some(v) = normalize_base_url(&raw) {
            return Ok(v);
        }
    }

    // ② 编译期（release 包自带）
    if let Some(v) = COMPILED_BASE_URL.and_then(normalize_base_url) {
        return Ok(v);
    }

    // ③ ⚠️ 不默认到任何地址 —— dev 请求会静默打到生产。
    Err(DgcError::NoBaseUrl)
}

/// 修边：去首尾空白 + 去尾部 `/`。
///
/// ⚠️ 去尾部 `/` 是**防双斜杠**，不是「顺手规范化」：
/// `http://host/` + `/v1/auth/login` 会拼出 `http://host//v1/auth/login`，
/// 有的服务端网关会把它当另一个路径 404。
///
/// # ⚠️ 这里**只削斜杠，不碰 `/v1`**
///
/// `DGC_BASE_URL` 的语义就是「`/v1` 前那段根」：所有控制面路径
/// （`/v1/auth/login`、`/v1/llm/token`、`/v1/llm/available-models`、
/// `/v1/web-search/search`）都在调用处硬拼 `/v1/...`。
/// 如果哪天有人把它配成带 `/v1` 的，会拼出 `/v1/v1/...` 404 ——
/// 报错里写着完整 URL，一眼能看出来。**代码不替他猜**（#946）。
///
/// ⚠️ 历史：这里以前的注释说「跟 `LlmUpstream::new` 削 `/v1` 是同一条判据」——
/// 那句在 #902 之后就不成立了（那里现在也只削尾部斜杠），已改。
fn normalize_base_url(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    Some(t.trim_end_matches('/').to_string())
}

impl DgcAccount {
    /// 生产构造：地址见 [`resolve_base_url`]，会话在 `~/.legion/session.toml`。
    pub fn from_env() -> DgcResult<Self> {
        Ok(Self {
            base_url: resolve_base_url()?,
            transport: Arc::new(UreqTransport),
            session_path: default_session_path(),
        })
    }

    /// 显式指定地址 / 传输 / 会话路径（**测试用**）。
    pub fn with_transport(
        base_url: impl Into<String>,
        transport: Arc<dyn DgcTransport>,
        session_path: impl Into<PathBuf>,
    ) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            transport,
            session_path: session_path.into(),
        }
    }

    pub fn session_path(&self) -> &Path {
        &self.session_path
    }

    /// 账户服务的根地址（**不带 `/v1`**）。
    ///
    /// ⚠️ 公开它是为了 #612 的 `available-models` —— 那个端点不在 `/v1/auth/`
    /// 那套里（是 `{base}/v1/llm/available-models`），调用方得自己拼。
    /// 而「地址从哪来」只能有一个答案（`resolve_base_url`），
    /// 所以不能让它到外面再算一遍。
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    // ── 协议三步 ────────────────────────────────────────────

    /// 发验证码。
    ///
    /// ⚠️ 请求体是 `{channel, target}`，**不是** `{identifier}`——
    /// 这个字段名我按 `{identifier}` 写过一次，服务端回 422 说
    /// `body.channel: Field required`。契约的实际形状以 openapi 为准。
    ///
    /// ## ⚠️⚠️ 请求体里**故意不传 `channel`** —— 渠道只由路径表达
    ///
    /// 这个字段是**冗余**的：`/v1/auth/email/code` 已经决定了渠道。
    /// 既然冗余，传它就要付两笔账：
    ///
    /// 1. **每个客户端各维护一份 `tab → channel 值` 的映射**，映射一漂移就撞 400
    ///    （服务端对「路径说 email、channel 说 sms」回 400，它把这当组合矛盾）；
    /// 2. 多一个要同步的事实源 —— 改路径忘了改字段，**只在真机暴露**
    ///    （假的传输层不会替我们校验一致性）。
    ///
    /// ⇒ **不传就没有第二份事实**，"矛盾" 从「靠校验拦住」变成「结构上写不出来」。
    /// 这比传了再对一遍强，跟项目里「结构禁用 > 判断禁用」是同一条判据。
    ///
    /// 服务端已支持省略（`channel` 可选）；省略**不绕过校验**，
    /// `target` 照样按路径对应的通道校验（`not-an-email` 仍是 422）。
    pub fn request_code(&self, identifier: &str, channel: AuthChannel) -> DgcResult<()> {
        let body = serde_json::json!({ "target": identifier });
        let resp = self.call("POST", channel.code_path(), Some(body), None)?;
        expect_ok(&resp, "发验证码")?;
        Ok(())
    }

    /// 登录。首次登录会在服务端**自动建号**（`find_or_create_user`）。
    ///
    /// 成功 ⇒ 把 `refresh_token` 写进 session 文件，**`access_token` 直接丢掉**。
    pub fn login(&self, identifier: &str, code: &str) -> DgcResult<()> {
        let body = serde_json::json!({
            "identifier": identifier,
            "code": code,
        });
        let resp = self.call("POST", "/v1/auth/login", Some(body), None)?;
        expect_ok(&resp, "登录")?;

        let v: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|e| DgcError::BadResponse(format!("登录响应不是 JSON：{e}")))?;
        let refresh = v
            .get("refresh_token")
            .and_then(|x| x.as_str())
            .ok_or_else(|| DgcError::BadResponse("登录响应里没有 refresh_token".into()))?;

        self.save_session(&Session {
            refresh_token: refresh.to_string(),
            identifier: identifier.to_string(),
        })
    }

    /// 登出：先让服务端作废，**再删本地文件**。
    ///
    /// ⚠️ 顺序不能反。先删本地再请求，网络一失败就变成
    /// 「本地看着已退出、服务端那把钥匙还活着 30 天」—— 用户以为退了，其实没有。
    /// 所以：**服务端成功或明确说「本来就没有」才删本地**，网络失败就把本地留着，
    /// 让用户能重试（留着一把废钥匙，比留下一把不知道自己还活着的钥匙安全）。
    pub fn logout(&self) -> DgcResult<()> {
        let session = self.load_session()?;
        let resp = self.call(
            "POST",
            "/v1/auth/logout",
            Some(serde_json::json!({ "refresh_token": session.refresh_token })),
            None,
        )?;

        match resp.status {
            // 204 正常；401 说明本来就已经废了 —— 两种都算「服务端已经不认它」
            204 | 200 | 401 => self.clear_session(),
            code => Err(DgcError::Status {
                code,
                body: resp.body,
            }),
        }
    }

    // ── token ──────────────────────────────────────────────

    /// 拿一个可用的 access_token。
    ///
    /// # ⭐⭐ 现在是「缓存 + single-flight」（#622，2026-11-17）
    ///
    /// ## 以前是什么样（以及它闯了什么祸）
    ///
    /// 每次调用都无条件打一次 `POST /v1/auth/refresh`，**没有锁、没有缓存**。
    /// 而 dgc 的 refresh 是**严格轮换制**（OAuth 2.1）：旧的当场作废、不可重放。
    ///
    /// ```text
    /// 登录后并发初始化（models / balance / 5 个 agent 凭据 / llm token ...）
    ///   ↓
    /// A 线程读到 rt_5 → 刷新 → 拿到 rt_6，rt_5 当场作废
    /// B 线程同时读到 rt_5 → 刷新 → 401（已被 A 作废）❌
    /// ```
    ///
    /// 实测（火山正式服 27.47.130.3）：250~300ms 内连续轮换 20+ 轮，
    /// refresh_tokens 表 id 27→39，**12 次 401**。
    ///
    /// ## 现在怎么修
    ///
    /// | 机制 | 解决什么 |
    /// |---|---|
    /// | **进程级闸门锁** | 同一时刻只有一个 refresh 在跑，其余等它 |
    /// | **双重检查** | 等在锁上的人醒来先看缓存，有新 token 就直接用 |
    /// | **内存缓存** | 刷新从「每次调用」降到「每 TTL 一次」（服务端给 7200 秒）|
    ///
    /// ⇒ 5 路并发只产生 **1 次** refresh，其余 4 路复用同一份结果。
    ///
    /// ## ⚠️ 缓存只在内存里，**绝不落盘**
    ///
    /// 既有判据（`登录之后 access_token 不落盘` 那条测试钉着）：
    /// access token 7200 秒就废，存它只有风险没有收益。
    /// 进程重启后重新刷一次即可 —— 那一次是**该花的**。
    ///
    /// ## ⚠️ 缓存绑定 `session_path`
    ///
    /// 换账号之后旧 token 不能复用，否则「登出再登另一个号」会拿到前一个号的 token。
    pub fn access_token(&self) -> DgcResult<String> {
        // ── 快路径：缓存新鲜就直接用（**不拿大锁做网络请求**）──
        if let Some(t) = self.cached_token() {
            return Ok(t);
        }

        // ── 慢路径：拿闸门（同一时刻只有一个能过）──
        //
        // ⚠️ `unwrap_or_else(|e| e.into_inner())`：上个持锁线程 panic 过，
        //    我们仍然要能继续 —— 这把锁保护的是「不要并发刷新」，
        //    不是「一致性必须绝对正确」。中毒就中毒，继续用它。
        let mut gate = REFRESH_GATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        // ── 双重检查：等在锁上的这段时间，别人可能已经刷好了 ──
        if let Some(c) = gate.as_ref() {
            if c.session_path == self.session_path && c.expires_at > std::time::Instant::now() {
                return Ok(c.token.clone());
            }
        }

        // ── 真刷（**持锁** —— 后面的人在这里排队，而不是各自去刷）──
        let (token, ttl) = self.refresh_access_token()?;

        *gate = Some(CachedAccessToken {
            token: token.clone(),
            expires_at: std::time::Instant::now() + ttl,
            session_path: self.session_path.clone(),
        });
        Ok(token)
    }

    /// 缓存里那份还新鲜吗（**读一次短锁，不做网络**）。
    fn cached_token(&self) -> Option<String> {
        // ⚠️ 中毒也要能读 —— 见 `invalidate_token_cache` 那段。
        //    用 `.ok()?` 的话，一旦中毒就**永远 miss**（每次都重新刷），
        //    而那恰好就是 #622 风暴的形状，只是原因不同，极难查。
        let gate = REFRESH_GATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let c = gate.as_ref()?;
        // ⚠️ 账号必须对得上 —— 否则换账号会拿到前一个的 token
        if c.session_path != self.session_path {
            return None;
        }
        if c.expires_at <= std::time::Instant::now() {
            return None;
        }
        Some(c.token.clone())
    }

    /// ⭐ **作废进程内的 access_token 缓存**。
    ///
    /// ## 什么时候必须调
    ///
    /// | 时机 | 为什么 |
    /// |---|---|
    /// | 登录成功之后 | 换了账号/新 session，旧 token 不能再用 |
    /// | 登出之后 | 别再拿它去发请求 |
    /// | 收到 401 之后（可选） | 让下一次调用重新刷 |
    ///
    /// ⚠️ 这是**进程级**的（不区分实例）—— 因为 session 文件本来就是进程共享的。
    pub fn invalidate_token_cache() {
        // ⚠️⚠️ **必须处理中毒，不能用 `if let Ok`。**
        //
        // `if let Ok` 的语义是「拿不到锁就什么都不做」——
        // 一旦锁中毒（某个持锁线程 panic 过），这个函数就**静默失效**：
        // 缓存永远清不掉，而调用方以为清了。
        //
        // 那意味着「登出再登另一个号」会拿到前一个号的 access_token。
        // 2026-11-17 实际踩到了：调试输出显示 `Err(PoisonError { .. })`，
        // 三条测试挂在这上面，而报错信息（`left: "a2", right: "a3"`）
        // 完全看不出是锁中毒。
        //
        // ⇒ 中毒就中毒，把毒药吃下去继续做 —— 这把锁保护的是
        //   「同一时刻只有一个在刷」，**不是**「数据绝对一致」。
        let mut gate = REFRESH_GATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *gate = None;
    }

    /// 真去打一次 refresh（**调用方必须持有闸门锁**）。
    ///
    /// 返回 `(access_token, 有效期)`。
    fn refresh_access_token(&self) -> DgcResult<(String, std::time::Duration)> {
        let session = self.load_session()?;
        let resp = self.call(
            "POST",
            "/v1/auth/refresh",
            Some(serde_json::json!({ "refresh_token": session.refresh_token })),
            None,
        )?;

        if resp.status == 401 || resp.status == 403 {
            return Err(DgcError::Unauthorized(resp.body));
        }
        expect_ok(&resp, "刷新 token")?;

        let v: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|e| DgcError::BadResponse(format!("刷新响应不是 JSON：{e}")))?;

        // ⚠️⚠️ **必须把轮换后的 refresh_token 写回**。
        //
        // 契约 §1.5：每次 refresh 都会**发出新 refresh 并作废旧的**。
        // 不写回的话，第二次刷新就会 401 —— 表现是
        // **「第一次调 LLM 好使，第二次就报登录失效」**，
        // 而用户刚登录完，看起来像是「登录没生效」。
        //
        // 这不是理论风险：2026-11-14 拿真服务联调时，
        // 探针先跑 `token` 再跑 `llm` 就撞上了（第一次成功、第二次 401）。
        // 单测里如果只刷一次，永远看不到这个 bug。
        if let Some(new_refresh) = v.get("refresh_token").and_then(|x| x.as_str()) {
            if new_refresh != session.refresh_token {
                // ⚠️ 写回失败**不能吞掉**：吞掉的后果是「这次能用、下次神秘失效」，
                //    比直接报错难查得多。
                self.save_session(&Session {
                    refresh_token: new_refresh.to_string(),
                    identifier: session.identifier.clone(),
                })?;
            }
        }

        let token = v
            .get("access_token")
            .and_then(|x| x.as_str())
            .map(str::to_string)
            .ok_or_else(|| DgcError::BadResponse("刷新响应里没有 access_token".into()))?;

        // ── 有效期 ──
        //
        // ⭐ 服务端返回 `expires_in`（秒，实测 7200）。**读它**，别写死。
        //
        // ⚠️ 取 80%：留出余量。token 在边界上失效 = 一次莫名其妙的 401，
        //    而那种 401 会让上层以为是「凭据坏了」去重新登录（全是无用功）。
        //
        // ⚠️ 服务端没给就降到**保守值**（60 秒）——
        //    宁可多刷几次（有闸门在，多刷不会打架），也不要拿一个
        //    已经过期的 token 去发请求。
        let ttl = v
            .get("expires_in")
            .and_then(|x| x.as_u64())
            .filter(|s| *s > 0)
            .map(|secs| std::time::Duration::from_secs(secs * 8 / 10))
            .unwrap_or(std::time::Duration::from_secs(60));

        Ok((token, ttl))
    }

    /// 当前登录的是谁（没登录 ⇒ `None`）。
    ///
    /// ⚠️ 只读本地文件，**不发请求** —— 界面渲染不该因为网络卡住。
    pub fn signed_in_as(&self) -> Option<String> {
        self.load_session()
            .ok()
            .map(|s| s.identifier)
            .filter(|s| !s.is_empty())
    }

    pub fn is_signed_in(&self) -> bool {
        self.signed_in_as().is_some()
    }

    // ── 诊断 401 ────────────────────────────────────────────

    /// ⭐ **带登录态的 POST** —— 给「不在 `/v1/auth` 那套里」的端点用（#855 的联网搜索）。
    ///
    /// ## 为什么收一个方法，而不是让调用方自己拼
    ///
    /// 一次调用的三样东西里：
    ///
    /// | 东西 | 拼错的后果 |
    /// |---|---|
    /// | base URL | 404（看得出来） |
    /// | 路径 | 404（看得出来） |
    /// | **token** | **拿别人的身份发请求**（看不出来） |
    ///
    /// 前两样外面本来就得知道（端点名是调用方的事），第三样不该外泄。
    /// 所以这里只让调用方给「路径 + 请求体」。
    ///
    /// ⚠️ **401/403 这里不重试、也不作废缓存** —— 那是调用方的决定
    /// （客服端该重试一次，记费端点可能该直接报「重新登录」）。
    /// 本方法只把 `DgcResponse` 原样交回（状态码 + 正文都在，判断在上面）。
    pub fn post_json(&self, path: &str, body: serde_json::Value) -> DgcResult<DgcResponse> {
        let token = self.access_token()?;
        self.call("POST", path, Some(body), Some(token))
    }

    /// ⭐ **带登录态 + 自定义超时的 POST** —— 给「一次要跑十几秒」的端点用（#867 datapro）。
    ///
    /// # ⚠️ 为什么不能直接用 [`post_json`](Self::post_json)
    ///
    /// 它走 [`DEFAULT_TIMEOUT`] = 15 秒。而 datapro 上游实测 **6.9 ~ 18.3 秒** ⇒
    /// 15 秒的超时**不是「偶尔超时」，是「大概率超时」**。而这里的超时是**客户端**
    /// 放弃，服务端那侧还在跑：
    ///
    /// ```text
    /// 客户端 15s 断开 ──→ legion 侧重试 ──→ dgc 新幂等桶（30s 才过）──→ 再扣一次钱
    ///                 └──→ 而上游那次可能跑完了、也计费了
    /// ```
    ///
    /// ⇒ 这个端点的超时**必须比服务端的幂等桶宽**，宁可让用户等，不能双扣。
    /// 60 秒的依据：上游最坏 20 秒 × 3，且 dgc 桶 30 秒 —— 超时 < 桶宽就必然双扣。
    ///
    /// ⚠️ 调用方**不要自己再加一层更短的超时**（`spawn_blocking` 的 await 没有超时，
    /// 这是对的）—— 两层超时取谁生效取决于实现顺序，而它决定扣不扣两次钱。
    pub fn post_json_with_timeout(
        &self,
        path: &str,
        body: serde_json::Value,
        timeout: std::time::Duration,
    ) -> DgcResult<DgcResponse> {
        let token = self.access_token()?;
        self.call_with_timeout("POST", path, Some(body), Some(token), Some(timeout))
    }

    /// ⭐ **只作废「我自己这个会话」的缓存** —— 按 `session_path` 匹配。
    ///
    /// # ⚠️ 为什么需要这个变体（2026-11-22，本 PR 加的）
    ///
    /// [`invalidate_token_cache`](Self::invalidate_token_cache) 是**进程级全清**。
    /// 那个语义在生产上碰巧对（一个进程只有一个 dgc 账号、一个 session 文件），
    /// 但它**分不清「谁的缓存」** —— 于是两处踩坑：
    ///
    /// | 场景 | 后果 |
    /// |---|---|
    /// | **测试**（每个用例一个临时 session） | 我的测试一 401 就清掉**别人那条测试**刚刷好的 token ⇒ 它被迫重刷 ⇒ 它那套按顺序回脚本的假 transport 当场错位，报「刷新响应里没有 access_token」（**实测撞过**：Windows CI 红在 `诊断_令牌被撤销直接判定_key_失效`）|
    /// | **将来多账号** | 同上，只是更难查 |
    ///
    /// 而「作废我自己的缓存」本来就是这件事的真实语义 —— 缓存项里本来就存了
    /// `session_path`（那是为了「登出再登另一个号」不串号）。
    ///
    /// ⇒ 执行体（`websearch_tool`）该用**这个**，不是全局那个。
    /// 全局那个留给「登录 / 登出」—— 那时确实要全清（换了账号，旧的全作废）。
    ///
    /// # ⚠️ 它**不**保证「别人的缓存一定还活着」
    ///
    /// 缓存是**单槽**（`REFRESH_GATE` 只放一份），所以「我不清你的」之后，
    /// 我一刷新仍然会顶掉你。这个方法的收益只有两条，别夸大：
    ///
    /// | 收益 | 能不能直接验 |
    /// |---|---|
    /// | **测试隔离**：我不再主动清掉别人刚刷好的 token | ✅ 连跑全量 lib，`dgc_account` 那批不再偶发错位 |
    /// | 生产上「别人的 token 在我用之前还活着」 | ❌ 单槽下这个窗口窄得几乎不可观测 |
    ///
    /// ⚠️ 我试过给第一条写单元测试（A 刷、B 清、A 再读该命中），
    /// **负向验证发现它是装饰性的**：把调用点改回全局清，那条测试照样绿 ——
    /// 因为它测的是这个方法本身、而调用点在另一个函数里，且单槽下那个差异
    /// 根本轮不到被观测。删掉了，改成用「连跑全量」当判据。
    /// 判据：**装饰性测试比一条红的还糟**。
    pub fn invalidate_token_cache_for_self(&self) {
        // 同 `invalidate_token_cache`：中毒也要能清（`if let Ok` 会让它静默失效）。
        let mut gate = REFRESH_GATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // 只清自己那一格 —— 别人的缓存跟他无关
        if gate
            .as_ref()
            .is_some_and(|c| c.session_path == self.session_path)
        {
            *gate = None;
        }
    }

    /// 读账户余额（`/v1/billing/balance`）。
    pub fn balance(&self) -> DgcResult<Balance> {
        let token = self.access_token()?;
        let resp = self.call("GET", "/v1/billing/balance", None, Some(token))?;
        expect_ok(&resp, "读余额")?;
        let v: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|e| DgcError::BadResponse(format!("余额响应不是 JSON：{e}")))?;
        Ok(Balance {
            balance: v.get("balance").and_then(|x| x.as_i64()).unwrap_or(0),
            available: v.get("available").and_then(|x| x.as_i64()).unwrap_or(0),
        })
    }

    /// 读 LLM 令牌状态（`/v1/llm/status`，**不含 key**）。
    ///
    /// ⚠️ 前置条件：**令牌必须先存在**（`status` 只读/操作已有令牌，不负责创建）。
    ///
    /// ⭐ **「尚未申请」从返回值里就看得出来，不用调用方去判状态码** ——
    /// 见 [`LlmTokenState`]。
    ///
    /// 契约 §6.0 的状态码语义（2026-11-14 与 ten 对齐后定的）：
    ///
    /// | 状态码 | 含义 | 这里怎么处理 |
    /// |---|---|---|
    /// | 200 | 有令牌 | `Ok(Present(..))` |
    /// | 404 | **尚未申请过令牌**（新账号正常状态） | `Ok(NotRequested)` |
    /// | 502 | 上游 New API 不可用 | `Err(Status{502})` —— 这才是真故障 |
    ///
    /// ⚠️ 404 曾经是 502（服务端复用 `NewApiError` 的 bug，2026-11-14 改成 404）。
    /// 当时 502 会让人误以为「云服务挂了」，把新账号的正常状态当成故障去排查。
    /// 这里保留这个注释是因为：**同一个数字换过一次含义**，将来看到旧日志别搞混。
    pub fn llm_status(&self) -> DgcResult<LlmTokenState> {
        let token = self.access_token()?;
        let resp = self.call("GET", "/v1/llm/status", None, Some(token))?;

        // 404 = 还没申请。这不是错误，是「新账号」的正常状态。
        if resp.status == 404 {
            return Ok(LlmTokenState::NotRequested);
        }
        expect_ok(&resp, "读 LLM 令牌状态")?;

        let v: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|e| DgcError::BadResponse(format!("令牌状态响应不是 JSON：{e}")))?;
        Ok(LlmTokenState::Present(LlmStatus {
            remain_quota: v.get("remain_quota").and_then(|x| x.as_i64()).unwrap_or(0),
            revoked: v.get("revoked").and_then(|x| x.as_bool()).unwrap_or(false),
        }))
    }

    /// ⭐ **诊断一次「LLM 调用返回 401」到底是什么原因**。
    ///
    /// # 为什么需要这个（不是过度设计）
    ///
    /// New API 对「**额度耗尽**」和「**key 失效**」返回**完全相同**的 401：
    ///
    /// ```json
    /// {"error":{"code":"","message":"Invalid token","type":"new_api_error"}}
    /// ```
    ///
    /// ⚠️⚠️ 所以**绝不能**「见 401 就重新申请 key」—— dgc 设计上 **key 永不更换**
    /// （充值只改令牌额度，不换 key），重取还是同一把，还是 401 ⇒ **死循环**。
    ///
    /// # 判定顺序（跟服务端设计者对齐过，2026-11-14）
    ///
    /// ```text
    /// 401 →
    ///   GET /v1/billing/balance
    ///     balance <= 0        → QuotaExhausted（提示充值，不重取 key）
    ///     balance >  0        → GET /v1/llm/status
    ///         remain_quota==0 → MirrorLagging（刚充值、同步未跑，等几秒重试）
    ///         remain_quota> 0 → KeyInvalid（这才考虑重新登录）
    /// ```
    ///
    /// # ⚠️ 它不在 [`CredentialSource`] 里，也不该自动调用
    ///
    /// 取凭据成功 ≠ 调用成功。**不能**每次 `llm_credentials()` 都打三个端点
    /// （那是给每次创建 agent 加三倍延迟）。这个方法要由「真的收到 401」的那一层调。
    ///
    /// 现在的状态：**能力已就绪，接线是下一件事** —— 因为上层只认
    /// `Arc<dyn CredentialSource>`，要让它能调到得动 trait（骨架），
    /// 那条已经开 issue 单独评估。
    pub fn diagnose_llm_auth_401(&self) -> LlmAuthIssue {
        let balance = match self.balance() {
            Ok(b) => b,
            Err(e) => {
                return LlmAuthIssue::Unknown {
                    why: format!("读余额失败：{e}"),
                }
            }
        };

        // 判据用 `balance`（服务端设计者的原话是 `balance <= 0`）。
        // `available` 是「当前可动用」，被冻结时它会小于 balance ——
        // 那种情况是「有钱但不能动」，跟「没钱」不是一件事，别混。
        if balance.balance <= 0 {
            return LlmAuthIssue::QuotaExhausted {
                balance: balance.balance,
            };
        }

        let status = match self.llm_status() {
            Ok(LlmTokenState::Present(s)) => s,
            // ⚠️ **「尚未申请」和「key 坏了」不是一回事**，别归到 KeyInvalid
            //    —— 那会让用户去重登一次，而真正该做的是取一次令牌。
            //
            //    而且注意一个反直觉的点：能走到这里说明客户端**手上已经有过一把 key**
            //    （401 是拿 key 调 LLM 才产生的）。所以撞 404 意味着
            //    **状态不一致**（令牌被清 / 账号切了）—— 这时重登是有效的，
            //    但**不能引导用户去「等云服务恢复」**。
            Ok(LlmTokenState::NotRequested) => {
                return LlmAuthIssue::Unknown {
                    why: "服务端说没有 LLM 令牌，但本地手上已有 key（状态不一致）。建议重新登录"
                        .into(),
                }
            }
            Err(e) => {
                return LlmAuthIssue::Unknown {
                    why: format!("读令牌状态失败：{e}"),
                }
            }
        };

        if status.revoked {
            return LlmAuthIssue::KeyInvalid;
        }
        if status.remain_quota <= 0 {
            return LlmAuthIssue::MirrorLagging {
                remain_quota: status.remain_quota,
            };
        }
        LlmAuthIssue::KeyInvalid
    }

    // ── 内部 ────────────────────────────────────────────────

    fn call(
        &self,
        method: &'static str,
        path: &str,
        body: Option<serde_json::Value>,
        bearer: Option<String>,
    ) -> DgcResult<DgcResponse> {
        self.call_with_timeout(method, path, body, bearer, None)
    }

    /// [`call`](Self::call) 的超时版。
    ///
    /// ⚠️ 收成一个内部函数而不是给 `call` 加参数：`call` 有 7 个调用点，
    /// 全都要改成传 `None` —— 那是 7 处噪音，而它们的语义一个字都没变。
    fn call_with_timeout(
        &self,
        method: &'static str,
        path: &str,
        body: Option<serde_json::Value>,
        bearer: Option<String>,
        timeout: Option<std::time::Duration>,
    ) -> DgcResult<DgcResponse> {
        self.send(
            method,
            path,
            body.map(|v| v.to_string()),
            None,
            None,
            bearer,
            timeout,
        )
    }

    /// ⭐ **带登录态 + 二进制体（multipart）+ 自定义超时** —— 给 ASR / OCR 用（#1490）。
    ///
    /// # ⚠️ 超时**必须显式给**
    ///
    /// ASR 上游 120 秒、OCR 200 秒，而 [`DEFAULT_TIMEOUT`] 是 15 秒。
    /// 拿默认值打这两个端点 = 必然超时，而超时后重试会落进 dgc **新的幂等桶**
    /// ⇒ 用户被扣两遍钱（datapro 那个坑的同一个形状，#867 记着）。
    /// 所以本方法**不提供** `None` 的默认分支 —— 想用 15 秒得自己写出来。
    ///
    /// # ⚠️ `content_type` 必须带着 boundary
    ///
    /// 它由拼包的人生成（[`crate::media_common::multipart`]），不是这里决定的 ——
    /// 传输层写死一个值会让整个请求变成乱文本（服务端报 400，而错因看不出来）。
    pub fn post_multipart_with_timeout(
        &self,
        path: &str,
        body: Vec<u8>,
        content_type: String,
        timeout: std::time::Duration,
    ) -> DgcResult<DgcResponse> {
        let token = self.access_token()?;
        self.send(
            "POST",
            path,
            None,
            Some(body),
            Some(content_type),
            Some(token),
            Some(timeout),
        )
    }

    /// **唯一拼 `DgcRequest` 的地方**（体分文本 / 二进制两种）。
    ///
    /// ⚠️ 抽出来而不是让每个 `post_*` 自己拼：`path` 要拼 `base_url`、
    /// 这是个**每次都得记住**的约定（忘了就是 404）。一处拼错全错，
    /// 一处忘了改全对。
    #[allow(clippy::too_many_arguments)]
    fn send(
        &self,
        method: &'static str,
        path: &str,
        body: Option<String>,
        body_bytes: Option<Vec<u8>>,
        content_type: Option<String>,
        bearer: Option<String>,
        timeout: Option<std::time::Duration>,
    ) -> DgcResult<DgcResponse> {
        self.transport.call(DgcRequest {
            method,
            // ⚠️ 拼完整 URL 在这里、不在传输层 —— 传输层不知道 base_url 存在。
            path: format!("{}{}", self.base_url, path),
            body,
            body_bytes,
            content_type,
            bearer,
            timeout,
        })
    }

    fn load_session(&self) -> DgcResult<Session> {
        let raw = std::fs::read_to_string(&self.session_path).map_err(|_| DgcError::NotLoggedIn)?;
        toml::from_str(&raw).map_err(|e| DgcError::Session(format!("解析失败：{e}")))
    }

    /// 原子写：先写 `.tmp` 再 rename。
    ///
    /// ⚠️ 直接写目标文件的话，写一半被 kill 会留下一个**语法坏掉**的 session ——
    /// 而下一次启动读它失败，用户看到的是「莫名其妙要重新登录」，
    /// 真实原因（文件损坏）不会有人知道。
    fn save_session(&self, s: &Session) -> DgcResult<()> {
        if let Some(dir) = self.session_path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| DgcError::Session(format!("建目录失败：{e}")))?;
        }
        let text = toml::to_string(s).map_err(|e| DgcError::Session(format!("序列化失败：{e}")))?;
        let tmp = self.session_path.with_extension("toml.tmp");

        std::fs::write(&tmp, text)
            .map_err(|e| DgcError::Session(format!("写临时文件失败：{e}")))?;
        // Unix 上收紧权限；Windows 上 `mode` 无意义，靠 ACL 默认（当前用户私有）。
        set_private_permissions(&tmp);
        std::fs::rename(&tmp, &self.session_path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            DgcError::Session(format!("替换失败：{e}"))
        })
    }

    fn clear_session(&self) -> DgcResult<()> {
        match std::fs::remove_file(&self.session_path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(DgcError::Session(format!("删文件失败：{e}"))),
        }
    }

    /// ⭐⭐ **本地作废登录态** —— 删 `session.toml`，**不调服务端 logout**。
    ///
    /// # 什么时候用它（#649 登录门硬卡）
    ///
    /// `login()` 成功**就已经把 session 写盘了**。之后的 priming（拿凭据 / 拉
    /// `available-models`）如果失败，登录命令要返回 `ok:false` 让用户重试 ——
    /// 但**光返回 false 不够**：
    ///
    /// ```text
    /// priming 失败 → 返回 ok:false → 前端回登录页
    /// 但 session.toml 还在
    ///   ⇒ 下次启动 authState 读到 signed_in = true
    ///   ⇒ 直接绕过登录门进主页
    ///   ⇒ 这道门形同虚设
    /// ```
    ///
    /// 所以要真的把那份 session 去掉，让重试是**一次干净的重来**。
    ///
    /// # ⚠️ 为什么不用 [`Self::logout`]
    ///
    /// `logout()` 要打 `POST /v1/auth/logout`。而调用本方法的场景**就是网络坏了**
    /// （拉不到清单才走到这里）—— 再去打一次只是多等一个超时，然后失败，
    /// 然后 session 还是没删掉。
    ///
    /// 服务端那把 refresh_token 会自然过期（7200 秒），留着它不再被使用即可。
    /// 这是「留一把已知作废的钥匙」与「留一把不知道怎么样的钥匙」之间选前者（同 `logout` 的判据）。
    ///
    /// ⚠️ 返回值**故意是 `()` 不是 `Result`**：调用它的时候已经在错误处理路径上了，
    /// 删不掉也只能记一笔（e.g. 文件被占用），**不能让它把真正的失败原因盖掉**。
    pub fn discard_session(&self) {
        match std::fs::remove_file(&self.session_path) {
            Ok(()) => eprintln!("[auth] 本地 session 已作废（priming 失败，让重试是干净的）"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                eprintln!("[auth] ⚠️ 作废本地 session 失败（{e}）—— 下次启动可能仍显示已登录")
            }
        }
    }
}

/// 非 2xx 统一成错误，但把**服务端的话**带上。
///
/// ⚠️ 只报「失败」是不够的：digitego-cloud 在 New API 没开时回
/// `{"detail":"New API 未启用"}`，那句话直接决定用户下一步该做什么
/// （找 ten 开配置，还是检查自己的网络）。
fn expect_ok(resp: &DgcResponse, what: &str) -> DgcResult<()> {
    if (200..300).contains(&resp.status) {
        return Ok(());
    }
    if resp.status == 401 || resp.status == 403 {
        return Err(DgcError::Unauthorized(format!("{what}：{}", resp.body)));
    }
    Err(DgcError::Status {
        // 状态码和正文分开给，调用方要按码分支时不用再解析文本
        code: resp.status,
        body: resp.body.clone(),
    })
}

/// ⭐⭐ **所有碰 `REFRESH_GATE`（进程级 token 缓存）的测试都必须拿这把锁。**
///
/// # ⚠️ 为什么提到 crate 级（2026-11-22）
///
/// 它原来是 `dgc_account::tests` 里的私有 static。那时只有一个测试文件用它，
/// 没问题。**现在有第二个消费者了**（`websearch_tool` 的测试也要用 `DgcAccount`
/// 刷 token），而它没拿这把锁 ⇒ 在别人的临界区里写同一个单槽缓存。
///
/// 实锤：`legion-ides --lib` 全量跑**稳定红 1 条**，红的是
/// `诊断_*` 系列里随机某个，报错永远是
/// 「响应形状不对：刷新响应里没有 access_token」——
/// 那句话跟被测代码毫无关系，是「槽里的 token 不是我刷的」。
///
/// 判据：**共享一个 `static` 就必须共享一把锁**。各自持锁等于没锁
/// （同 `browser_tool` 那次「进程内锁管不了多进程」的反向案例 —— 这次是同进程
/// 不同测试模块各用各的锁）。
///
/// ```ignore
/// let _g = crate::test_serial::lock();   // ← 碰 token 缓存的测试第一行
/// ```
#[cfg(test)]
pub(crate) mod test_serial {
    /// 进程级 token 缓存的串行门。中毒也继续用（保护的是「别并发」，不是绝对正确）。
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// 拿串行锁。**返回的 guard 要活到测试结束**（绑给 `_g`，别 `let _ =`）。
    pub(crate) fn lock() -> std::sync::MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(unix)]
fn set_private_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn set_private_permissions(_path: &Path) {
    // Windows：`mode` 没有语义。文件落在 %USERPROFILE%\.legion 下，
    // 默认 ACL 已是「当前用户 + Administrators」。
}

fn default_session_path() -> PathBuf {
    // ⚠️ 走 `Roots` 而不是自己拼 `$HOME/.legion` —— 那样 `LEGION_HOME`
    //    的隔离会失灵（破坏性测试会写进真实配置，`submit-mode.svelte.ts:14` 记过同一个坑）。
    legion_core::paths::Roots::detect()
        .data()
        .join(SESSION_FILE)
}

// ─────────────────────────────────────────────────────────────
// AccountSource —— 「我还剩多少钱」（#548 之后新开的一条线）
// ─────────────────────────────────────────────────────────────

/// ⚠️ 它跟上面的 `CredentialSource` 是**两件事**，别混：
///
/// | trait | 回答什么 | 谁关心 |
/// |---|---|---|
/// | `CredentialSource` | 「我拿什么去调模型」 | agent 装配 |
/// | `AccountSource` | 「我还剩多少钱」 | 界面 / `legion_account` 工具 |
///
/// 两个名字都带 account，是因为它们都挂在同一个 `DgcAccount` 上。
/// 但**调用点完全不同** —— 凭据是 create 时问一次，账户是用户点开设置页时问。
impl legion_core::domain::account::AccountSource for DgcAccount {
    /// 读一份账户快照。
    ///
    /// # ⚠️ 这个实现有三条「必须」
    ///
    /// 1. **没登录 ⇒ `signed_out()`，不报错也不发请求**
    ///    界面显示「未登录」是对的；把它当错误会让侧栏闪一下红。
    ///
    /// 2. **拿不到余额 ⇒ `balance: None`，绝不填 0**
    ///    0 是「真的一分没有」，None 是「不知道」—— 混了用户会以为额度被清了。
    ///
    /// 3. **不 panic** —— 这里会发 HTTP，网络什么样都可能。
    fn fetch(&self) -> legion_core::domain::account::AccountInfo {
        use legion_core::domain::account::AccountInfo;

        // ── ① 没 session ⇒ 未登录。**一个请求都不发。** ──
        let Some(identifier) = self.signed_in_as() else {
            return AccountInfo::signed_out();
        };

        // ── ② 有 session，去读余额 ──
        let balance = match self.balance() {
            Ok(b) => Some(b.balance),
            Err(e) => {
                // ⚠️ **不静默吞掉** —— 但也不往界面上抛（界面没有地方放这个错）。
                //    打日志，让排障的人看得到。界面上表现成「余额 —」，那是诚实的三态之一。
                eprintln!("[account] ⚠️ 读余额失败（{identifier}）：{e}");
                None
            }
        };

        // ── ③ 能确定的信息都填上；确定不了的留 None ──
        //
        //  ⚠️ **下面这几个字段 dgc 现在没有接口**，所以是 None 而不是 0：
        //
        //  | 字段 | 为什么是 None |
        //  |---|---|
        //  | `used_today` / `used_this_month` | 没有用量接口（只有 `/v1/billing/balance`） |
        //  | `monthly_quota` | 同上 |
        //  | `device_count` | 没有设备接口。而且煊 2026-11-16 明确「不限台数」⇒ 这个字段将来可能删掉 |
        //
        //  ⚠️ 等 ten 那边加了接口再填。**现在不许编**。
        AccountInfo {
            signed_in: true,
            // 显示名先用登录标识（邮箱 / 手机号）—— 等 dgc 下发 nickname 再换。
            name: Some(identifier.clone()),
            email: Some(identifier),
            // ⚠️ 登录方式现在只有 email 一条路（`request_code` 里 channel 写死），
            //    而且**没存到 session 里** ⇒ 拿不到就留 None，不猜。
            provider: None,
            balance,
            used_today: None,
            used_this_month: None,
            monthly_quota: None,
            device_count: None,
        }
    }

    /// ⭐ **接线**（#621）—— 把早就写好的 [`DgcAccount::diagnose_llm_auth_401`]
    /// 挂到 core 的契约上，让壳 / 界面能调到。
    ///
    /// # 为什么是 `Some(...)` 而不是 `None`
    ///
    /// `None` 的含义是「这个数据源不提供诊断」（`FakeAccount` 那种）。
    /// `DgcAccount` **提供** —— 哪怕判断不出来也要回
    /// `Some(LlmAuthIssue::Unknown { why })`：
    /// 「我查了但没查出来」和「我没这个能力」是两件事，
    /// 前者要写进日志让用户/我们能看到线索，后者才该静默。
    fn diagnose_llm_auth(&self) -> Option<legion_core::domain::account::LlmAuthIssue> {
        Some(self.diagnose_llm_auth_401())
    }

    // ── 充值支付（#655）───────────────────────────────────
    //
    // 契约：digitego-cloud `docs/contracts.md §2.4`。
    //
    // ⚠️ 三个方法都**不走缓存**：档位会改价，订单状态每次都要新的。
    //    唯一有缓存的是余额，它在 `payment_order` 拿到 `Paid` 时被作废。

    /// 档位列表（`GET /v1/payment/plans`）。
    ///
    /// ⚠️ **免鉴权** —— 契约明确如此（「购买页在登录前也要能看价格」），
    /// 所以这里**不带 bearer**。带上反而可能被服务端当异常请求。
    fn payment_plans(&self) -> Result<Vec<PaymentPlan>, PaymentError> {
        let resp = self
            .call("GET", "/v1/payment/plans", None, None)
            .map_err(map_payment_err)?;
        expect_payment_ok(&resp, "读档位")?;

        let v: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|e| PaymentError::BadResponse {
                why: format!("档位响应不是 JSON：{e}"),
            })?;
        let arr = v.as_array().ok_or_else(|| PaymentError::BadResponse {
            why: "档位响应不是数组".into(),
        })?;

        arr.iter().map(parse_plan).collect()
    }

    /// 下单（`POST /v1/payment/orders`）。
    ///
    /// ⚠️ 请求体**只有 `plan_code`**。契约的 schema 是 `extra="forbid"` ——
    /// 多传一个字段（比如好心把金额也带上）会被 400 拒。
    fn create_payment_order(&self, plan_code: &str) -> Result<PaymentOrder, PaymentError> {
        let token = self.access_token().map_err(map_payment_err)?;
        let body = serde_json::json!({ "plan_code": plan_code });

        let resp = self
            .call("POST", "/v1/payment/orders", Some(body), Some(token))
            .map_err(map_payment_err)?;
        expect_payment_ok(&resp, "创建订单")?;

        let v: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|e| PaymentError::BadResponse {
                why: format!("下单响应不是 JSON：{e}"),
            })?;
        parse_order(&v, true)
    }

    /// 查单（`GET /v1/payment/orders/{no}`）—— 轮询这个判断结果。
    ///
    /// ⭐⭐ **拿到 `Paid` 时作废余额缓存。**
    ///
    /// 这是全系统**唯一确知「账本刚变了」的时刻**。放在这一层是语义正确的：
    /// 查到 paid ⇒ 账本一定变了 ⇒ 缓存一定旧了，这三件事是同一件事的三个说法。
    ///
    /// ⚠️ 为什么不放前端：那会变成一条「记得付款成功后调一下 refresh」的纪律。
    /// 纪律会忘，忘了就是「付了钱余额不变」—— 用户会去重复付款。
    fn payment_order(&self, order_no: &str) -> Result<PaymentOrder, PaymentError> {
        let token = self.access_token().map_err(map_payment_err)?;
        let path = format!("/v1/payment/orders/{order_no}");

        let resp = self
            .call("GET", &path, None, Some(token))
            .map_err(map_payment_err)?;
        expect_payment_ok(&resp, "查询订单")?;

        let v: serde_json::Value =
            serde_json::from_str(&resp.body).map_err(|e| PaymentError::BadResponse {
                why: format!("查单响应不是 JSON：{e}"),
            })?;
        let order = parse_order(&v, false)?;

        // ⭐ 账本变了 ⇒ 余额缓存必须作废。让这一层负责，不让调用方记得。
        if matches!(order.status, OrderStatus::Paid) {
            legion_core::domain::account::invalidate_cache();
        }

        Ok(order)
    }
}

// ── 充值：错误映射与解析（#655）───────────────────────────
//
// ⚠️ 放在 `impl` 外面当自由函数，因为它们**没有用到 `self`** ——
// 放进去会让人以为它们依赖实例状态。

/// `DgcError` → `PaymentError`。
///
/// 判据是**调用方拿到之后能不能做对的事**：
///
/// | 情况 | 映射成 | 界面该说什么 |
/// |---|---|---|
/// | 没登录 / refresh 失效 | `NotLoggedIn` | 请先登录再充值 |
/// | 连不上 / 超时 | `Net` | 网络不通，稍后重试（**钱没被扣**） |
/// | 服务端 4xx/5xx | `Rejected`（**带原状态码**） | 5xx 可重试，4xx 多半不行 |
/// | 响应不是预期形状 | `BadResponse` | 服务端返回无法识别 |
fn map_payment_err(e: DgcError) -> PaymentError {
    match e {
        // ⚠️ 401/403 对充值意味着「登录态失效」—— 用户该做的是重新登录，
        //    不是「稍后重试」。所以映射到 NotLoggedIn 而不是 Rejected。
        DgcError::NotLoggedIn | DgcError::Unauthorized(_) => PaymentError::NotLoggedIn,
        DgcError::Net(why) => PaymentError::Net { why },
        DgcError::Status { code, body } => PaymentError::Rejected {
            status: code,
            // ⚠️ **原样透传，不改写成概括**。#640 的教训：4xx 正文被换成
            //    「upstream returned an error status」，真因（Invalid token /
            //    余额不足）就永远查不出来了。
            message: body,
        },
        other => PaymentError::BadResponse {
            why: other.to_string(),
        },
    }
}

/// 非 2xx ⇒ `Rejected`（带原状态码与原话）。
fn expect_payment_ok(resp: &DgcResponse, what: &str) -> Result<(), PaymentError> {
    if (200..300).contains(&resp.status) {
        return Ok(());
    }
    Err(PaymentError::Rejected {
        status: resp.status,
        message: if resp.body.trim().is_empty() {
            format!("{what} 被拒绝（无正文）")
        } else {
            resp.body.clone()
        },
    })
}

/// 解析一个档位。
///
/// ⚠️ 缺字段就 `BadResponse`，**不填默认值** ——
/// 价格/积分编一个默认值比报错危险得多（可能显示成 ¥0 让人以为免费）。
fn parse_plan(v: &serde_json::Value) -> Result<PaymentPlan, PaymentError> {
    let s = |k: &str| -> Result<String, PaymentError> {
        v.get(k)
            .and_then(|x| x.as_str())
            .map(|x| x.to_string())
            .ok_or_else(|| PaymentError::BadResponse {
                why: format!("档位缺少字符串字段 `{k}`"),
            })
    };
    let n = |k: &str| -> Result<i64, PaymentError> {
        v.get(k)
            .and_then(|x| x.as_i64())
            .ok_or_else(|| PaymentError::BadResponse {
                why: format!("档位缺少整数字段 `{k}`"),
            })
    };

    Ok(PaymentPlan {
        code: s("code")?,
        name: s("name")?,
        credits: n("credits")?,
        amount_cents: n("amount_cents")?,
        // ⚠️ 这两个是服务端算好的展示串，**只透传不重算**（契约 §三③）。
        amount_yuan: s("amount_yuan")?,
        unit_price_yuan: s("unit_price_yuan")?,
    })
}

/// 解析一张订单。
///
/// `with_pay_url`：**`pay_url` 缺了要不要报错**（不是「要不要读」）。
///
/// | 场景 | `pay_url` | 缺了怎么办 |
/// |---|---|---|
/// | 下单（`with_pay_url = true`） | 一定有 | **报错** —— 没它打不开收银页 |
/// | 查单 · `pending` | 有（2026-11-18 dgc `f35e41e` 起） | 不报错 |
/// | 查单 · `paid` / `expired` / `refunded` | `null` | 不报错（正常形状） |
///
/// ⚠️ **这里曾经写着「查单响应里没有 `pay_url`」** —— 那是旧契约（契约改之前的
/// 行为描述）。如果别处还有这种说法，是过时资料，别照着推理。
fn parse_order(v: &serde_json::Value, with_pay_url: bool) -> Result<PaymentOrder, PaymentError> {
    let opt_s =
        |k: &str| -> Option<String> { v.get(k).and_then(|x| x.as_str()).map(|x| x.to_string()) };

    let order_no = opt_s("order_no").ok_or_else(|| PaymentError::BadResponse {
        why: "订单响应里没有 `order_no`".into(),
    })?;

    // ⚠️ `status` 缺失 / 不是字符串 ⇒ **不能默认成 pending**。
    //    默认成 pending 会让界面一直转圈等一个永远不会来的结果。
    let raw_status = opt_s("status").ok_or_else(|| PaymentError::BadResponse {
        why: format!("订单 {order_no} 的响应里没有 `status`"),
    })?;

    let n = |k: &str, dflt: i64| -> i64 { v.get(k).and_then(|x| x.as_i64()).unwrap_or(dflt) };

    Ok(PaymentOrder {
        order_no,
        // ⭐ 白名单 + Unknown 兜底，见 `OrderStatus::parse`。
        status: OrderStatus::parse(&raw_status),
        credits: n("credits", 0),
        amount_cents: n("amount_cents", 0),
        amount_yuan: opt_s("amount_yuan").unwrap_or_default(),
        // ⭐ `pay_url`：**有就读，没有不编**。
        //
        // ## 契约（2026-11-18 dgc f35e41e 起）
        //
        // | 场景 | pay_url |
        // |---|---|
        // | 下单响应 | 一定有（指向收银页） |
        // | 查单 · `pending` | **有** |
        // | 查单 · `paid` / `expired` / `refunded` | `null` |
        //
        // 「可付款的链接只在能付款时存在」—— 服务端的设计判断，合理。
        //
        // ## ⚠️ 之前的写法是错的（我修过）
        //
        // 原来无条件 `else { None }`，也就是**查单时把服务端给的值丢掉**。
        // 在旧契约（查单不返回 pay_url）下看不出问题，但契约一变，
        // 我这边就成了「服务端给了、客户端不用」—— 静默丢数据。
        //
        // 判据：`with_pay_url` 只决定「**缺了要不要报错**」，不决定「要不要读」。
        pay_url: if with_pay_url {
            // 下单必须拿到，否则界面打不开收银页 —— 这是硬需求，缺了就是错。
            Some(opt_s("pay_url").ok_or_else(|| PaymentError::BadResponse {
                why: "下单响应里没有 `pay_url` —— 打不开收银页".into(),
            })?)
        } else {
            // 查单：有就透传，没有（已付款/已过期）就是 None，不算错。
            opt_s("pay_url")
        },
        expires_at: opt_s("expires_at"),
        paid_at: opt_s("paid_at"),
        trade_no: opt_s("trade_no"),
    })
}

// ─────────────────────────────────────────────────────────────
// CredentialSource —— 这才是组装方唯一看见的那一面
// ─────────────────────────────────────────────────────────────

impl CredentialSource for DgcAccount {
    /// 拿 LLM 凭据：**先刷 token，再去问云服务要 key**。
    ///
    /// 错误映射的判据 —— 调用方据此决定「提示用户重新登录」还是「报故障」：
    ///
    /// | 情况 | 映射成 | 用户该做什么 |
    /// |---|---|---|
    /// | 没登录 / refresh 失效 | `NotAvailable` | 重新登录 |
    /// | 网络断 / 5xx / New API 未启用 | `Failed` | 不是用户能修的，报出来 |
    fn llm_credentials(&self) -> Result<LlmCredentials, CredentialError> {
        let token = self.access_token().map_err(|e| match e {
            DgcError::NotLoggedIn => {
                // ⚠️ 这段话是**用户唯一看得到的解释**（#609）。
                //
                // 以前写的是「未登录 digitego-cloud」—— `digitego-cloud` 是内部代号，
                // 用户看到只会想「那是什么？我要登录谁？」。
                //
                // 要说三件事：**发生了什么** / **怎么修** / **要不要重启**。
                // 最后一条尤其重要：不知道不用重启的人会先去重启，
                // 然后以为是重启修好了，把真因（构造期判死）继续遮住。
                CredentialError::NotAvailable(
                    "还没登录 —— legion 要用云端模型得先登录 DGC 账号。\n\
                     登录后会自动生效，**不用重启**。"
                        .to_string(),
                )
            }
            DgcError::Unauthorized(why) => {
                CredentialError::NotAvailable(format!("登录态已失效，请重新登录（{why}）"))
            }
            other => CredentialError::Failed(other.to_string()),
        })?;

        let resp = self
            .call("GET", "/v1/llm/token", None, Some(token))
            .map_err(|e| CredentialError::Failed(e.to_string()))?;

        if !(200..300).contains(&resp.status) {
            // ⚠️ 502 在这里是**正常可能**：dev 环境 `DGC_NEWAPI_ENABLED=false` 时
            //    服务端就这么回，正文写着「New API 未启用」。原样传上去，
            //    别改写成「未知错误」——那句话是唯一能定位问题的线索。
            return Err(CredentialError::Failed(format!(
                "取 LLM 凭据失败（HTTP {}）：{}",
                resp.status, resp.body
            )));
        }

        let v: serde_json::Value = serde_json::from_str(&resp.body)
            .map_err(|e| CredentialError::Failed(format!("LLM 凭据响应不是 JSON：{e}")))?;

        let api_key = v
            .get("key")
            .and_then(|x| x.as_str())
            .ok_or_else(|| CredentialError::Failed("LLM 凭据响应里没有 key".into()))?;

        // ⚠️ **`base_url` 只认云服务给的那个，没有环境变量兜底**（#487）。
        //
        // # 以前有一段 `.or_else(|| std::env::var("IDES_BASE_URL").ok())`
        //
        // 那是 `.env` 时代的补丁：云服务没回地址时，退到本地配的那个。
        //
        // # 为什么现在把它删了（不是「退役了所以顺手删」）
        //
        // 去掉之后语义才**正确**：dgc 这条路的钱是从账户扣的，
        // 地址必须由云服务指定（能计费、能审计的那条）。
        //
        // 兜底到本地环境变量会让请求**发去别的地方而账户照样以为在用** ——
        // 静默降级，且用户/我们都看不出来。
        //
        // ⇒ 云服务没给地址 ⇒ **明确报错**。这是它的接口问题，不是让本地去猜。
        let base_url = v
            .get("base_url")
            .and_then(|x| x.as_str())
            .map(str::to_string)
            .ok_or_else(|| {
                CredentialError::Failed(
                    "LLM 凭据响应里没有 base_url —— 这是云服务的接口问题（dgc 这条路必须由它指定网关），                     不要试图用本地环境变量兜底：那会让请求发去别处而账户以为在用。"
                        .into(),
                )
            })?;

        Ok(LlmCredentials {
            api_key: api_key.to_string(),
            base_url,
        })
    }
}

// ─────────────────────────────────────────────────────────────
// BearerSource —— 给 MCP HTTP transport 现取 dgc 访问票（#1657）
// ─────────────────────────────────────────────────────────────

impl BearerSource for DgcAccount {
    /// 现取 fresh dgc access_token，注入 `X-DGC-Credential`。
    ///
    /// ⚠️ 直接复用 [`Self::access_token`] 的 single-flight refresh + TTL 缓存 ——
    /// **不再加一层缓存**（煊定的是 fresh，`DgcAccount` 自己就是唯一事实源）。
    ///
    /// 错误映射跟上面 `CredentialSource::llm_credentials` 同源（`access_token()`
    /// 是同一把入口）：没登录 / refresh 失效 = `NotAvailable`（用户该重新登录），
    /// 网络 / 5xx / 没配 base_url = `Failed`（不是用户能修的）。
    /// transport 拿到 `Err` 会在**发请求前**失败，绝不退化成匿名请求。
    fn bearer(&self) -> Result<Option<String>, CredentialError> {
        match self.access_token() {
            Ok(token) => Ok(Some(token)),
            Err(DgcError::NotLoggedIn) => Err(CredentialError::NotAvailable(
                "还没登录 DGC 账号".to_string(),
            )),
            Err(DgcError::Unauthorized(why)) => Err(CredentialError::NotAvailable(format!(
                "登录态已失效（{why}）"
            ))),
            Err(other) => Err(CredentialError::Failed(other.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // ⚠️ 必须显式引入 —— 充值三方法定义在 trait 上，`use super::*` 不会带进来。
    use legion_core::domain::account::AccountSource;
    use std::sync::Mutex;

    /// **假 DGC** —— 记录收到的请求、按预设脚本回话。
    ///
    /// ⚠️ 用「脚本队列」而不是「按 path 打表」是有意的：
    /// 打表会让测试退化成「只要调用过就行」，而队列能断言**顺序**——
    /// 「先 refresh 再取 token」这个顺序是契约的一部分（拿旧 token 去取会 401）。
    struct FakeDgc {
        /// (状态码, 正文) 队列，按调用顺序消费。
        script: Mutex<Vec<(u16, String)>>,
        /// 收到的请求原文（断言「发了什么」用）。
        seen: Mutex<Vec<DgcRequest>>,
    }

    impl FakeDgc {
        fn new(script: Vec<(u16, String)>) -> Arc<Self> {
            Arc::new(Self {
                script: Mutex::new(script),
                seen: Mutex::new(vec![]),
            })
        }

        fn seen(&self) -> Vec<DgcRequest> {
            self.seen.lock().unwrap().clone()
        }
    }

    impl DgcTransport for FakeDgc {
        fn call(&self, req: DgcRequest) -> DgcResult<DgcResponse> {
            self.seen.lock().unwrap().push(req);
            let mut s = self.script.lock().unwrap();
            if s.is_empty() {
                // 脚本用完了还在调 ⇒ 是「多发了一次请求」的 bug，别静默放过
                panic!("假 DGC 脚本已用尽，但还收到了请求");
            }
            let (status, body) = s.remove(0);
            Ok(DgcResponse {
                status,
                body,
                ..Default::default()
            })
        }
    }

    fn ok_token_body(access: &str, refresh: &str) -> (u16, String) {
        (
            200,
            serde_json::json!({
                "access_token": access,
                "refresh_token": refresh,
                "token_type": "Bearer",
                "expires_in": 7200
            })
            .to_string(),
        )
    }

    /// 临时目录 + 账户。用 `tempfile`（已是 dev-dep）避免碰真实 `~/.legion`。
    /// ⭐ **碰 `access_token` 缓存的测试必须串行**（#622）。
    ///
    /// ## ⚠️⚠️ 为什么（这不是洁癖）
    ///
    /// `REFRESH_GATE` 是**进程级 static**，而 `cargo test` 默认**并行跑**：
    ///
    /// ```text
    /// 线程 A: invalidate() → 开始刷 → 期望拿到 a2
    /// 线程 B: invalidate() ← 把 A 刚存的缓存清了
    /// 线程 A: 第二次调用 → 缓存 miss → 又刷一次 → 拿到 a3 ❌ 断言失败
    /// ```
    ///
    /// 症状是**随机失败**（跟调度顺序有关），而不是稳定红。
    /// 那是最难查的一种：重跑就绿了，让人以为是 flaky 而不是设计问题。
    ///
    /// ## 用它
    ///
    /// ```ignore
    /// let _g = serial();   // ← 测试第一行
    /// ```
    /// 拿串行锁 —— **转调 crate 级那把**（`super::test_serial::lock`）。
    ///
    /// ⚠️ 曾经是啊一个本模块私有的 static。提到 crate 级是因为出现了第二个
    /// 消费者（`websearch_tool` 的测试），各自持锁等于没锁 —— 详见那个模块的注释。
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        super::test_serial::lock()
    }

    fn account(script: Vec<(u16, String)>) -> (DgcAccount, Arc<FakeDgc>, tempfile::TempDir) {
        // ⚠️ **必须清进程级 token 缓存**（#622 加的全局 static）。
        //
        // 不清的话：上一个用例留下的 access_token 会漏到这个用例，
        // 而每一个用例的脚本都是「从第一条响应开始数」的 ⇒ 全部错位，
        // 报的错会千奇百怪（「响应不是 JSON」「状态码不对」），根本看不出是这个原因。
        //
        // ⚠️ 但这**不够** —— 并行跑时别的线程还会继续动它。
        //    碰 token 缓存的用例要额外拿 [`serial`]。
        DgcAccount::invalidate_token_cache();
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeDgc::new(script);
        let acc = DgcAccount::with_transport(
            "http://dgc.test",
            Arc::clone(&fake) as Arc<dyn DgcTransport>,
            dir.path().join(SESSION_FILE),
        );
        (acc, fake, dir)
    }

    // ── 登录 ────────────────────────────────────────────────

    /// ⭐⭐ **#609 的整个修法靠的就是这一条**：构造在前、登录在后，
    /// 同一个实例必须能**直接看到**后写下的 session。
    ///
    /// ## 为什么这条必须存在
    ///
    /// `AgentService::new` 在**进程启动那一刻**构造 `DgcAccount` —— 那时
    /// 首次安装的用户必然没登录。旧代码在那里 `return Err("未登录")`，
    /// 于是 `AgentState` 被 `.manage()` 钉成 `Broken`，**永远不重建**
    /// ⇒ 登录成功了整条 agent 链还是挂的，得重启。
    ///
    /// 现在的修法是「构造不判登录，到 `llm_credentials()` 才判」。
    /// 那个修法成立的**唯一前提**是：
    ///
    /// > 同一个 `DgcAccount` 实例，在 session 文件出现之后，
    /// > **不改任何内部状态**就能读到它。
    ///
    /// 即构造时不能把「没登录」缓存成字段。`load_session()` 现在确实每次现读
    /// （`dgc_account.rs:768`）—— 但那是**实现细节**，
    /// 哪天有人为了「少读几次盘」给它加个缓存，这个 bug 就会以
    /// 「登录后依然报未登录、但重启就好」的形式**默默回来**，
    /// 而且只在打包版现形（dev 根本不判登录）。
    ///
    /// ⇒ 把「构造 ⇄ 登录」的顺序无关性钉成测试。
    #[test]
    fn 构造在前_登录在后_同一个实例能直接看到() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // 脚本：第 1 条给 `login`（200 + refresh_token），第 2 条给 `logout`（204）。
                           // ⚠️ 顺序不能反 —— 假传输是**按调用顺序**取响应的。
        let (acc, _fake, dir) = account(vec![ok_token_body("a1", "r1"), (204, String::new())]);

        // ① 构造那一刻：没登录（这就是首次安装用户的真实状态）
        assert!(!acc.is_signed_in(), "刚构造、盘上没 session ⇒ 必须是未登录");
        assert!(
            !dir.path().join(SESSION_FILE).exists(),
            "前提：此刻盘上确实没有 session 文件"
        );

        // ② 用户登录（写盘）
        acc.login("me@example.com", "123456").unwrap();

        // ③ 同一个实例，不重建、不重启 —— 立刻可见
        assert!(
            acc.is_signed_in(),
            "登录后同一个实例必须立刻看得到 —— 否则 #609 的修法不成立，\
             用户会回到「登录了还要重启」"
        );

        // ④ 登出后也必须立刻失效（验收第三条：不能变成「登出了还能用」）
        acc.logout().unwrap();
        assert!(!acc.is_signed_in(), "登出后同一个实例必须立刻失效");
    }

    /// ⭐⭐ **渠道只由路径表达；请求体里不传 `channel`**。
    ///
    /// 两半都要钉住：
    /// - 路径跟着渠道走（`/email/code` vs `/sms/code`）
    /// - body **里没有** `channel` 键 —— 有的话就是又造了第二份事实，
    ///   而假传输不会替我们校验它跟路径一致（服务端会回 400，但那要真机才发现）
    #[test]
    fn 发码只靠路径表达渠道_body_里不带_channel() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        for (channel, want_path) in [
            (AuthChannel::Email, "/v1/auth/email/code"),
            (AuthChannel::Sms, "/v1/auth/sms/code"),
        ] {
            let (acc, fake, _dir) = account(vec![(200, "{\"ok\":true,\"ttl\":300}".to_string())]);

            acc.request_code("target-x", channel).unwrap();

            let seen = fake.seen();
            assert_eq!(seen.len(), 1);
            assert!(
                seen[0].path.ends_with(want_path),
                "{channel:?} 应该打到 {want_path}，实际 {}",
                seen[0].path
            );
            let sent: serde_json::Value =
                serde_json::from_str(seen[0].body.as_ref().unwrap()).unwrap();
            assert_eq!(sent["target"], "target-x");
            assert!(
                sent.get("channel").is_none(),
                "body 里不该有 channel（渠道由路径表达）—— 实际：{sent}"
            );
        }
    }

    /// 不认识的渠道 —— **不发任何请求**就报错。
    ///
    /// ⚠️ 判据：默认成 `Email` 会让「前端传了个我们没实现的值」悄悄变成
    /// 「发了一封邮件」，用户等的短信根本没发出（邮件躺在垃圾箱里）。
    #[test]
    fn 不认识的渠道不发请求() {
        let e = AuthChannel::parse("phone").unwrap_err();
        assert!(matches!(e, DgcError::UnsupportedChannel(ref c) if c == "phone"));
        // 错误文案要说清「有哪些」—— 排障的人不用去翻代码
        let msg = e.to_string();
        assert!(
            msg.contains("email") && msg.contains("sms"),
            "文案不完整：{msg}"
        );
    }

    #[test]
    fn 登录成功会落盘_refresh_并且不落盘_access() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        let (acc, fake, _dir) = account(vec![ok_token_body("access-AAA", "refresh-RRR")]);

        acc.login("me@example.com", "123456").unwrap();

        // ① 发了什么
        let seen = fake.seen();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].method, "POST");
        assert!(seen[0].path.ends_with("/v1/auth/login"));
        let sent: serde_json::Value = serde_json::from_str(seen[0].body.as_ref().unwrap()).unwrap();
        assert_eq!(sent["identifier"], "me@example.com");
        assert_eq!(sent["code"], "123456");

        // ② 落了什么
        let raw = std::fs::read_to_string(acc.session_path()).unwrap();
        assert!(raw.contains("refresh-RRR"), "refresh_token 必须落盘");
        assert!(
            !raw.contains("access-AAA"),
            "⚠️ access_token 绝不能落盘（7200 秒就废，存它只有风险没有收益）"
        );

        // ③ 状态
        assert!(acc.is_signed_in());
        assert_eq!(acc.signed_in_as().as_deref(), Some("me@example.com"));
    }

    #[test]
    fn 验证码错_不写_session() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        let (acc, _fake, _dir) = account(vec![(
            400,
            serde_json::json!({"detail":"验证码错误"}).to_string(),
        )]);

        let err = acc.login("me@example.com", "000000").unwrap_err();
        assert!(
            matches!(err, DgcError::Status { code: 400, .. }),
            "实际：{err:?}"
        );
        assert!(
            !acc.session_path().exists(),
            "登录失败绝不能留下 session 文件（否则下次启动会以为自己登录了）"
        );
        assert!(!acc.is_signed_in());
    }

    #[test]
    fn 响应里没有_refresh_token_要报错而不是存个空串() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        let (acc, _fake, _dir) = account(vec![(
            200,
            serde_json::json!({"access_token":"a","token_type":"Bearer"}).to_string(),
        )]);
        let err = acc.login("me@example.com", "123456").unwrap_err();
        assert!(matches!(err, DgcError::BadResponse(_)), "实际：{err:?}");
        assert!(!acc.session_path().exists());
    }

    #[test]
    fn 重新登录会覆盖旧_session_而不是叠加() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        let (acc, _fake, _dir) = account(vec![
            ok_token_body("a1", "refresh-OLD"),
            ok_token_body("a2", "refresh-NEW"),
        ]);
        acc.login("me@example.com", "111111").unwrap();
        acc.login("me@example.com", "222222").unwrap();

        let raw = std::fs::read_to_string(acc.session_path()).unwrap();
        assert!(raw.contains("refresh-NEW"));
        assert!(!raw.contains("refresh-OLD"), "旧 refresh 必须被覆盖");
    }

    // ── token 刷新 ──────────────────────────────────────────

    /// ⭐⭐ **TTL 内复用，不再每次现刷**（#622，2026-11-17 反向改的）。
    ///
    /// ## 这条以前叫什么
    ///
    /// 以前叫 `access_token_每次现刷_不缓存`，断言「两次调用拿到 a2、a3」。
    /// 那时候「每次现刷」被当成**特性**（避免用过期凭据）。
    ///
    /// ## 但它就是 #622 那个风暴的来源
    ///
    /// 登录后并发初始化（模型清单 / 余额 / 5 个 agent 凭据 / llm token），
    /// 每一路都 new 一个 `DgcAccount`、每一路都刷一次 ——
    /// 而 dgc 的 refresh 是**严格轮换**：旧的当场作废。
    ///
    /// ⇒ 5 路并发 = 互相把对方的 refresh_token 作废，12 次 401，
    ///    refresh_tokens 表 250ms 一串新记录。
    ///
    /// ## 现在
    ///
    /// 三次调用**只该产生一次 refresh**。
    #[test]
    fn access_token_在_ttl_内复用_不重复刷新() {
        let _g = serial();
        let (acc, fake, _dir) = account(vec![
            ok_token_body("a1", "r1"),
            ok_token_body("a2", "r2"),
            ok_token_body("a3", "r3"),
        ]);
        acc.login("me@example.com", "123456").unwrap();

        assert_eq!(acc.access_token().unwrap(), "a2");
        assert_eq!(acc.access_token().unwrap(), "a2", "TTL 内必须复用同一个");
        assert_eq!(acc.access_token().unwrap(), "a2");

        // ⭐ 只有 login + **一次** refresh。第三、四次调用一次网络都没打。
        let seen = fake.seen();
        let refreshes = seen
            .iter()
            .filter(|r| r.path.ends_with("/v1/auth/refresh"))
            .count();
        assert_eq!(
            refreshes, 1,
            "三次调用只该产生一次 refresh（#622：多刷会互相作废）"
        );
    }

    /// ⭐⭐ **并发 single-flight：N 路并发只产生一次 refresh**（#622 的核心判据）。
    ///
    /// ## 这条守的就是那个生产事故
    ///
    /// dgc 的 refresh 是**严格轮换**（旧的当场作废、不可重放）。以前没有锁：
    ///
    /// ```text
    /// A 读到 rt_5 → 刷新 → 拿到 rt_6，rt_5 作废
    /// B 读到 rt_5 → 刷新 → 401（已被 A 作废）  ← 12 次 401 的来源
    /// ```
    ///
    /// 现在有闸门：第一个拿锁去刷，其余在锁上等；等到了先看缓存，
    /// 有新鲜的直接复用，**不再各自去刷**。
    ///
    /// ## ⚠️ 为什么这条必须有（不能只测串行场景）
    ///
    /// 只测「调两次拿到同一个」的话，一条「每次都刷但碰巧返回相同值」的
    /// 实现也能过。这条测的是**请求次数**，那才是真判据。
    #[test]
    fn 并发拿_token_只刷一次() {
        let _g = serial();

        // 脚本只给 **1 条** refresh 响应 —— 如果实现真的并发刷了，
        // 第二个请求会撞到「脚本已用尽」而 panic，测试直接红。
        let (acc, fake, _dir) = account(vec![
            ok_token_body("a1", "r1"), // login
            ok_token_body("a2", "r2"), // 唯一一次 refresh
        ]);
        acc.login("me@example.com", "123456").unwrap();

        let acc = Arc::new(acc);
        let mut handles = Vec::new();
        for _ in 0..8 {
            let a = Arc::clone(&acc);
            handles.push(std::thread::spawn(move || a.access_token().unwrap()));
        }
        let tokens: Vec<String> = handles.into_iter().map(|h| h.join().unwrap()).collect();

        assert_eq!(tokens.len(), 8);
        assert!(
            tokens.iter().all(|t| t == "a2"),
            "8 路并发必须拿到同一个 token，实际：{tokens:?}"
        );

        let refreshes = fake
            .seen()
            .iter()
            .filter(|r| r.path.ends_with("/v1/auth/refresh"))
            .count();
        assert_eq!(
            refreshes, 1,
            "⚠️ 8 路并发只该产生 1 次 refresh —— 多刷会互相作废（#622）"
        );
    }

    /// ⚠️ 缓存**作废之后**必须真的重新刷 —— 否则「登录状态变了还拿旧 token」。
    ///
    /// 这是上一条的对照：它证明缓存不是「永远不刷」。
    #[test]
    fn 缓存作废之后会重新刷新() {
        let _g = serial();
        let (acc, fake, _dir) = account(vec![
            ok_token_body("a1", "r1"),
            ok_token_body("a2", "r2"),
            ok_token_body("a3", "r3"),
        ]);
        acc.login("me@example.com", "123456").unwrap();

        assert_eq!(acc.access_token().unwrap(), "a2");
        DgcAccount::invalidate_token_cache();
        assert_eq!(acc.access_token().unwrap(), "a3", "作废后必须重刷");

        let refreshes = fake
            .seen()
            .iter()
            .filter(|r| r.path.ends_with("/v1/auth/refresh"))
            .count();
        assert_eq!(refreshes, 2, "作废一次就多刷一次");
    }

    /// ⚠️ 换账号不能复用上一个账号的 token（缓存绑 session_path）。
    ///
    /// 复用的后果是把两个用户的身份混在一起 —— 比 401 糟糕得多。
    #[test]
    fn 换_session_之后不复用旧_token() {
        let _g = serial();
        let dir = tempfile::tempdir().unwrap();
        // 4 条：A 的 login + A 的 refresh + B 的 login + B 的 refresh
        //
        // ⚠️ B 必须**真的再刷一次**（不能复用 A 的）—— 这正是这条要验的。
        let fake = FakeDgc::new(vec![
            ok_token_body("a1", "r1"),
            ok_token_body("a2", "r2"),
            ok_token_body("a3", "r3"),
            ok_token_body("a4", "r4"),
        ]);
        // 两个不同 session 文件的实例（模拟「登出再登另一个号」）
        let acc_a = DgcAccount::with_transport(
            "http://dgc.test",
            Arc::clone(&fake) as Arc<dyn DgcTransport>,
            dir.path().join("a.toml"),
        );
        let acc_b = DgcAccount::with_transport(
            "http://dgc.test",
            Arc::clone(&fake) as Arc<dyn DgcTransport>,
            dir.path().join("b.toml"),
        );
        DgcAccount::invalidate_token_cache();
        acc_a.login("a@example.com", "111111").unwrap();
        assert_eq!(acc_a.access_token().unwrap(), "a2");

        acc_b.login("b@example.com", "222222").unwrap();
        let tb = acc_b.access_token().unwrap();
        assert_ne!(tb, "a2", "B 绝不能拿到 A 的 token");
    }

    #[test]
    fn 刷新会把轮换后的_refresh_写回_否则第二次必死() {
        let _g = serial();
        // ⚠️ 这条守的是**只在真服务上才暴露**的 bug（2026-11-14 联调撞上）：
        //    契约里 refresh 是**轮换**的（发新作废旧），不写回的话
        //    第一次刷成功、第二次 401 —— 用户视角是「刚登录就没登录」。
        let (acc, fake, _dir) = account(vec![
            ok_token_body("a1", "r1"), // login
            ok_token_body("a2", "r2"), // 第一次刷：发 r2，作废 r1
            ok_token_body("a3", "r3"), // 第二次刷：发 r3，作废 r2
        ]);
        acc.login("me@example.com", "123456").unwrap();

        assert_eq!(acc.access_token().unwrap(), "a2");
        // ⚠️ #622 之后 token 有缓存，想让第二次**真的再刷一次**必须显式作废。
        //    这一行是这条测试的关键动作 —— 去掉它第二次只会复用 a2，
        //    测不到「为什么不写回 refresh 会死」。
        DgcAccount::invalidate_token_cache();
        assert_eq!(acc.access_token().unwrap(), "a3");

        // ⭐ 关键断言：第二次刷新带的必须是**轮换后的 r2**，不是老的 r1
        let seen = fake.seen();
        let refreshes: Vec<&DgcRequest> = seen
            .iter()
            .filter(|r| r.path.ends_with("/v1/auth/refresh"))
            .collect();
        assert_eq!(refreshes.len(), 2, "前提：应该有两次刷新");
        let second_refresh: serde_json::Value =
            serde_json::from_str(refreshes[1].body.as_ref().unwrap()).unwrap();
        assert_eq!(
            second_refresh["refresh_token"], "r2",
            "⚠️ 没有把轮换后的 refresh 写回 ⇒ 第二次刷新会用已作废的 r1（真服务上必 401）"
        );

        // 磁盘上也必须是 r3（最新那个）
        let raw = std::fs::read_to_string(acc.session_path()).unwrap();
        assert!(
            raw.contains("r3"),
            "落盘的 refresh 必须是最新一次轮换的结果"
        );
        assert!(!raw.contains("r2") && !raw.contains("r1"));
    }

    #[test]
    fn 没登录时拿_token_报_not_logged_in() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        let (acc, _fake, _dir) = account(vec![]);
        assert_eq!(acc.access_token().unwrap_err(), DgcError::NotLoggedIn);
        assert_eq!(acc.signed_in_as(), None);
    }

    #[test]
    fn refresh_被拒_映射成_unauthorized() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        let (acc, _fake, _dir) = account(vec![
            ok_token_body("a1", "r1"),
            (
                401,
                serde_json::json!({"detail":"invalid refresh"}).to_string(),
            ),
        ]);
        acc.login("me@example.com", "123456").unwrap();
        let err = acc.access_token().unwrap_err();
        assert!(matches!(err, DgcError::Unauthorized(_)), "实际：{err:?}");
    }

    // ── logout ─────────────────────────────────────────────

    #[test]
    fn logout_成功后删掉_session() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        let (acc, _fake, _dir) = account(vec![ok_token_body("a1", "r1"), (204, String::new())]);
        acc.login("me@example.com", "123456").unwrap();
        assert!(acc.session_path().exists());

        acc.logout().unwrap();
        assert!(!acc.session_path().exists());
        assert!(!acc.is_signed_in());
    }

    #[test]
    fn logout_网络失败时保留_session_让用户能重试() {
        // ⚠️ 这条守的是「用户以为退出了、其实没退」——
        //    如果先删本地再请求，这里就会留下「本地干净、服务端钥匙还活着 30 天」。
        struct Boom;
        impl DgcTransport for Boom {
            fn call(&self, _req: DgcRequest) -> DgcResult<DgcResponse> {
                Err(DgcError::Net("断网".into()))
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        std::fs::write(
            &path,
            "refresh_token = \"r1\"\nidentifier = \"me@example.com\"\n",
        )
        .unwrap();

        let acc = DgcAccount::with_transport("http://dgc.test", Arc::new(Boom), &path);
        assert!(acc.logout().is_err());
        assert!(path.exists(), "网络失败时不该删本地 session");
    }

    // ── ⭐⭐ 本地作废登录态（#649 登录门硬卡）──────────────

    /// **网络已经坏了**也要能作废 —— 这正是它的使用场景。
    ///
    /// # 守的是什么
    ///
    /// #649 的登录门：`login()` 成功已经写了 session，之后的 priming
    /// （拿凭据 / 拉 `available-models`）失败时要返 `ok:false` **并且把 session 抹掉**。
    ///
    /// 不抹掉的后果是一道**形同虚设的门**：
    ///
    /// ```text
    /// 这次登录失败 → 前端回登录页
    /// 但 session.toml 还在 ⇒ 下次启动 authState 读到 signed_in=true
    ///   ⇒ 直接绕过登录门进主页，而且数据仍然不齐
    /// ```
    ///
    /// # ⚠️⚠️ 为什么用「计数 + 失败」的 transport，而不是光用一个失败的
    ///
    /// **第一版我光用了 `Boom`（永远返错），负向验证没红** —— 因为有人把
    /// `discard_session` 改成先 `let _ = self.logout()` 时，`logout` 返的错被
    /// `let _` 吃掉了，`remove_file` 照样执行，断言全过。
    ///
    /// ⇒ **测「结果对」不够，得测「那件事有没有发生」**。这里加一个调用计数器：
    /// 一旦有人往里塞网络请求，`calls == 0` 那条就红。
    ///
    /// 这不是洁癖 —— 走到这个函数时网络**已经坏了**，再打一次只是多等一个超时，
    /// 然后失败，然后 session 还是没删掉。
    #[test]
    fn discard_session_网络坏着也能把本地作废且一次请求都不发() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        std::fs::write(
            &path,
            "refresh_token = \"r1\"\nidentifier = \"me@example.com\"\n",
        )
        .unwrap();

        struct Boom {
            calls: Arc<AtomicUsize>,
        }
        impl DgcTransport for Boom {
            fn call(&self, _req: DgcRequest) -> DgcResult<DgcResponse> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Err(DgcError::Net("断网".into()))
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let acc = DgcAccount::with_transport(
            "http://dgc.test",
            Arc::new(Boom {
                calls: Arc::clone(&calls),
            }),
            &path,
        );
        assert!(acc.is_signed_in(), "前提：作废之前是登录着的");

        acc.discard_session();

        assert!(!path.exists(), "session 文件必须真被删掉");
        assert!(!acc.is_signed_in(), "作废之后必须读成未登录");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "⚠️ 不许发任何网络请求 —— 走到这里时网络已经坏了（改调 logout 就会红在这条）"
        );
    }

    /// **幂等**：本来就没登录（或者删两次）时不许 panic / 报错。
    ///
    /// 为什么重要：它在**错误处理路径**上。那里最不能出的事就是
    /// 「清理动作本身又炸了一次」，把真正的失败原因盖掉。
    #[test]
    fn discard_session_没有_session_也不报错() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        assert!(!path.exists());

        let fake = FakeDgc::new(vec![]);
        let acc = DgcAccount::with_transport(
            "http://dgc.test",
            Arc::clone(&fake) as Arc<dyn DgcTransport>,
            &path,
        );

        acc.discard_session(); // 不该 panic
        acc.discard_session(); // 再来一次也不该 panic
        assert!(!path.exists());
    }

    // ── 传输层 ─────────────────────────────────────────────

    #[test]
    fn base_url_末尾斜杠不会拼出双斜杠() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeDgc::new(vec![ok_token_body("a", "r")]);
        let acc = DgcAccount::with_transport(
            "http://dgc.test/",
            Arc::clone(&fake) as Arc<dyn DgcTransport>,
            dir.path().join(SESSION_FILE),
        );
        acc.login("me@example.com", "1").unwrap();
        assert_eq!(fake.seen()[0].path, "http://dgc.test/v1/auth/login");
    }

    #[test]
    fn 带_bearer_的请求会带上_header() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        let (acc, fake, _dir) = account(vec![
            ok_token_body("a1", "r1"),
            ok_token_body("a2", "r2"),
            (
                200,
                serde_json::json!({"key":"sk-dgc-xxx","base_url":"https://gw.example"}).to_string(),
            ),
        ]);
        acc.login("me@example.com", "123456").unwrap();
        let _ = acc.llm_credentials().unwrap();

        let seen = fake.seen();
        let last = seen.last().unwrap();
        assert_eq!(last.method, "GET");
        assert!(last.path.ends_with("/v1/llm/token"));
        assert_eq!(
            last.bearer.as_deref(),
            Some("a2"),
            "取 LLM 凭据必须带刚刷出来的 access_token"
        );
    }

    // ── CredentialSource ───────────────────────────────────

    #[test]
    fn llm_凭据_先刷新再取_并能拿到_key() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        let (acc, _fake, _dir) = account(vec![
            ok_token_body("access-1", "refresh-1"),
            ok_token_body("access-2", "refresh-2"),
            (
                200,
                serde_json::json!({
                    "key": "sk-dgc-abcdefghij",
                    "base_url": "https://gw.example.com"
                })
                .to_string(),
            ),
        ]);
        acc.login("me@example.com", "123456").unwrap();

        let c = acc.llm_credentials().unwrap();
        assert_eq!(c.api_key, "sk-dgc-abcdefghij");
        assert_eq!(c.base_url, "https://gw.example.com");
    }

    #[test]
    fn 云服务没给_base_url_时明确报错_而不是拿本地环境变量兜底() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // ⚠️ 2026-11-16 改了语义（#487）：原来这里断言「回退到 IDES_BASE_URL」。
                           //
                           //    那条兜底是**错的**：dgc 这条路的钱从账户扣，地址必须由云服务指定。
                           //    兜底到本地环境变量会让请求发去别处、而账户以为在用 ——
                           //    静默降级，且谁都看不出来。
                           //
                           // ⇒ 现在的判据：**没有就是没有，明确报错**。
                           //
                           // ⚠️ 顺便：即使环境里有 IDES_BASE_URL，也必须报错 ——
                           //    所以这条顺手把环境变量设上，验它**不生效**。
        std::env::set_var("IDES_BASE_URL", "https://should-not-be-used.example");
        let (acc, _fake, _dir) = account(vec![
            ok_token_body("a1", "r1"),
            ok_token_body("a2", "r2"),
            (200, serde_json::json!({"key":"sk-x"}).to_string()),
        ]);
        acc.login("me@example.com", "123456").unwrap();
        match acc.llm_credentials() {
            Err(CredentialError::Failed(msg)) => {
                assert!(msg.contains("base_url"), "错误要点名缺什么：{msg}");
                assert!(
                    msg.contains("云服务"),
                    "错误要说清这是服务端的问题，不是让本地去猜：{msg}"
                );
            }
            Ok(c) => panic!("不该成功，实际拿到了 base_url={}", c.base_url),
            Err(e) => panic!("应当是 Failed，实际：{e:?}"),
        }
        std::env::remove_var("IDES_BASE_URL");
    }

    #[test]
    fn new_api_未启用_502_要把服务端原话带上来() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // ⚠️ 这是**真实会发生**的情况：dev 环境 `DGC_NEWAPI_ENABLED=false`。
                           //    如果这里只报「取凭据失败」，用户就得自己去猜；带上「New API 未启用」
                           //    他才知道该找谁开配置。
        let (acc, _fake, _dir) = account(vec![
            ok_token_body("a1", "r1"),
            ok_token_body("a2", "r2"),
            (
                502,
                serde_json::json!({"detail":"New API 未启用（DGC_NEWAPI_ENABLED=false）"})
                    .to_string(),
            ),
        ]);
        acc.login("me@example.com", "123456").unwrap();

        let err = acc.llm_credentials().unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("502"), "要带状态码：{msg}");
        assert!(msg.contains("New API 未启用"), "要带服务端原话：{msg}");
        // 这是「环境问题」不是「登录问题」⇒ 必须是 Failed 不是 NotAvailable
        assert!(matches!(err, CredentialError::Failed(_)), "实际：{err:?}");
    }

    // ── AccountSource（余额那半段）───────────────────────────

    #[test]
    fn 没登录时读账户是未登录_且一个请求都不发() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        use legion_core::domain::account::AccountSource;

        let (acc, fake, _dir) = account(vec![]);
        let info = acc.fetch();

        assert!(!info.signed_in);
        assert!(info.balance.is_none(), "未登录不能有个余额数字");
        // ⚠️ 关键：**不该把空脚本打空**（打了会 panic 或返回错误）
        assert_eq!(fake.seen().len(), 0, "没登录时不该发任何请求");
    }

    #[test]
    fn 已登录时读出真余额() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        use legion_core::domain::account::AccountSource;

        let (acc, _fake, _dir) = account(vec![
            // ① login：拿 refresh_token
            ok_token_body("access-1", "refresh-1"),
            // ② access_token()：**每次现刷**，所以必然还有一跳
            //    （这条不是冗余 —— 它证明 fetch 走的是正常刷新路径，不是走缓存）
            ok_token_body("access-2", "refresh-2"),
            // ③ 真正的余额
            (
                200,
                serde_json::json!({"balance": 12480, "available": 12000}).to_string(),
            ),
        ]);
        acc.login("me@example.com", "123456").unwrap();

        let info = acc.fetch();
        assert!(info.signed_in);
        assert_eq!(info.balance, Some(12480), "⚠️ 用 balance 不是 available");
        assert_eq!(info.name.as_deref(), Some("me@example.com"));
        assert_eq!(info.email.as_deref(), Some("me@example.com"));
    }

    #[test]
    fn 余额真的为零时是_some_0_不是_none() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // ⚠️⚠️ 这条是三态判据的核心：0 和「不知道」必须分得开。
                           //    混成一个，用户会以为「额度被清零了」或者反过来「我明明没钱却说不知道」。
        use legion_core::domain::account::AccountSource;

        let (acc, _fake, _dir) = account(vec![
            ok_token_body("access-1", "refresh-1"),
            ok_token_body("access-2", "refresh-2"),
            (
                200,
                serde_json::json!({"balance": 0, "available": 0}).to_string(),
            ),
        ]);
        acc.login("me@example.com", "123456").unwrap();

        let info = acc.fetch();
        assert_eq!(
            info.balance,
            Some(0),
            "⚠️ 真的一分没有 = Some(0)，不是 None"
        );
    }

    #[test]
    fn 读余额失败时_是_none_不是_0() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // 已登录但服务端 500 ⇒ 拿不到。必须是 None（「不知道」），
                           // **绝不能** 退化成 Some(0)（那等于告诉用户「你没钱了」）。
        use legion_core::domain::account::AccountSource;

        let (acc, _fake, _dir) = account(vec![
            ok_token_body("access-1", "refresh-1"),
            ok_token_body("access-2", "refresh-2"),
            (500, "boom".to_string()),
        ]);
        acc.login("me@example.com", "123456").unwrap();

        let info = acc.fetch();
        assert!(info.signed_in, "登录态本身是确定的");
        assert!(info.balance.is_none(), "⚠️ 拿不到就是 None，不能填 0");
    }

    #[test]
    fn 用量和设备数永远是_none_因为_dgc_没有那些接口() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // ⚠️ 这条是**故意钉住「不编数据」**的。
                           //    将来 ten 加了接口，这条会挂 —— **那是好事**，提醒把字段填上。
        use legion_core::domain::account::AccountSource;

        let (acc, _fake, _dir) = account(vec![
            ok_token_body("access-1", "refresh-1"),
            ok_token_body("access-2", "refresh-2"),
            (
                200,
                serde_json::json!({"balance": 100, "available": 100}).to_string(),
            ),
        ]);
        acc.login("me@example.com", "123456").unwrap();

        let info = acc.fetch();
        assert!(info.used_today.is_none(), "没有用量接口 ⇒ 不能编");
        assert!(info.used_this_month.is_none());
        assert!(info.monthly_quota.is_none());
        assert!(info.device_count.is_none(), "没有设备接口 ⇒ 不能编");
        assert!(info.provider.is_none(), "登录方式没存进 session ⇒ 不能猜");
    }

    #[test]
    fn 没登录时取凭据是_not_available_而不是_failed() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // 判据：NotAvailable = 用户能修（去登录）；Failed = 用户修不了。
                           // 没登录是前者，不能混。
        let (acc, _fake, _dir) = account(vec![]);
        let err = acc.llm_credentials().unwrap_err();
        assert!(
            matches!(err, CredentialError::NotAvailable(_)),
            "实际：{err:?}"
        );

        // ⚠️ 文案本身也是判据（#609）—— 这是用户唯一看得到的解释。
        //
        // 断言三条，每条都对应一个真实的坏结果：
        // · 不含内部代号 ⇒ 否则用户问「digitego-cloud 是什么，我要登录谁」
        // · 提到登录 ⇒ 否则用户不知道该干什么
        // · 说了不用重启 ⇒ 否则用户会先去重启，然后以为重启修好了，
        //   把真因（构造期判死，当时要重启才能恢复）继续遮住
        let msg = err.to_string();
        assert!(
            !msg.contains("digitego-cloud"),
            "文案里不能出现内部代号，用户看不懂：{msg}"
        );
        assert!(msg.contains("登录"), "要说清下一步该干什么：{msg}");
        assert!(
            msg.contains("不用重启"),
            "要告诉用户不用重启，否则他会自己发现不了：{msg}"
        );
    }

    #[test]
    fn refresh_失效时取凭据提示重新登录() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        let (acc, _fake, _dir) = account(vec![ok_token_body("a1", "r1"), (401, "{}".to_string())]);
        acc.login("me@example.com", "123456").unwrap();
        let err = acc.llm_credentials().unwrap_err();
        assert!(
            matches!(err, CredentialError::NotAvailable(_)),
            "实际：{err:?}"
        );
        assert!(err.to_string().contains("重新登录"), "提示要可执行：{err}");
    }

    // ── 401 诊断 ───────────────────────────────────────────

    /// 帮诊断测试搭一个「已登录 + 余额 X + 令牌状态 Y」的账户。
    ///
    /// 脚本顺序严格跟着 `diagnose_llm_auth_401` 的执行顺序：
    /// login → refresh → balance →（可能）refresh → status
    fn diag_account(
        balance: i64,
        remain: i64,
        revoked: bool,
    ) -> (DgcAccount, Arc<FakeDgc>, tempfile::TempDir) {
        let script = vec![
            ok_token_body("a1", "r1"), // login
            // ⭐ 只刷**一次**（#622）：balance 拿到 a2 之后，status 那次调用
            //    在 TTL 内**复用**同一个 token，不再发第二次 refresh。
            ok_token_body("a2", "r2"), // 第一次（也是唯一一次）refresh
            (
                200,
                serde_json::json!({"balance": balance, "available": balance, "currency": "credit"})
                    .to_string(),
            ),
            // ⚠️ 这里以前还有一条 `ok_token_body("a3","r3")`。
            //    现在没有了 —— 不是漏了，是**不该再刷**。
            (
                200,
                serde_json::json!({"remain_quota": remain, "revoked": revoked}).to_string(),
            ),
        ];
        let (acc, fake, dir) = account(script);
        acc.login("me@example.com", "123456").unwrap();
        (acc, fake, dir)
    }

    #[test]
    fn 诊断_余额为零是额度不足_不是_key_失效() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // ⚠️⚠️ 这条是整个诊断存在的理由：
                           //    New API 对「额度耗尽」和「key 失效」返回**同一个 401**，
                           //    而处置完全相反 —— 前者去充值，后者重新登录。
                           //    判错就会把用户的「充值」引导成「重新登录」，白折腾。
        let (acc, _fake, _dir) = diag_account(0, 0, false);
        assert_eq!(
            acc.diagnose_llm_auth_401(),
            LlmAuthIssue::QuotaExhausted { balance: 0 }
        );
    }

    #[test]
    fn 诊断_有余额但镜像为零是滞后_不是额度不足() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // 刚充值、New API 那边还没同步 ⇒ 等几秒就好，不是让用户再充一次
        let (acc, _fake, _dir) = diag_account(100, 0, false);
        assert_eq!(
            acc.diagnose_llm_auth_401(),
            LlmAuthIssue::MirrorLagging { remain_quota: 0 }
        );
    }

    #[test]
    fn 诊断_余额和镜像都正常才是_key_真有问题() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        let (acc, _fake, _dir) = diag_account(100, 100, false);
        assert_eq!(acc.diagnose_llm_auth_401(), LlmAuthIssue::KeyInvalid);
    }

    #[test]
    fn 诊断_令牌被撤销直接判定_key_失效() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // revoked 比 remain_quota 更权威 —— 撤销了就是撤销了
        let (acc, _fake, _dir) = diag_account(100, 999, true);
        assert_eq!(acc.diagnose_llm_auth_401(), LlmAuthIssue::KeyInvalid);
    }

    #[test]
    fn 诊断_读余额失败就给_unknown_不硬给结论() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // ⚠️ 诊断不出来时必须说「不知道」，不能默认成某个结论 ——
                           //    默认成 QuotaExhausted 会误导用户去充值，默认成 KeyInvalid 会让他白重登。
        let (acc, _fake, _dir) =
            account(vec![ok_token_body("a1", "r1"), (500, "boom".to_string())]);
        acc.login("me@example.com", "123456").unwrap();
        assert!(matches!(
            acc.diagnose_llm_auth_401(),
            LlmAuthIssue::Unknown { .. }
        ));
    }

    #[test]
    fn status_404_是尚未申请_不是错误() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // ⭐ 服务端用 404 表示「尚未申请过令牌」—— 那是新账号的**正常状态**。
                           //    ⚠️ 它一度是 502（服务端复用 NewApiError 的 bug，2026-11-14 改成 404）。
                           //    这条守的是「别把正常状态当故障报出去」：404 必须走 Ok(NotRequested)。
        let (acc, _fake, _dir) = account(vec![
            ok_token_body("a1", "r1"),
            ok_token_body("a2", "r2"),
            (
                404,
                serde_json::json!({"detail":"尚未申请 LLM 令牌；请先调用 GET /v1/llm/token"})
                    .to_string(),
            ),
        ]);
        acc.login("me@example.com", "123456").unwrap();

        assert_eq!(
            acc.llm_status().unwrap(),
            LlmTokenState::NotRequested,
            "404 必须表达成「尚未申请」，不能是 Err"
        );
    }

    #[test]
    fn status_502_仍然是错误_那是上游真的挂了() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // 404 挪走之后 502 的含义变纯粹了：只剩「上游 New API 不可用」。
                           // 这正是当初把它俩分开的价值 —— 同为错误码，处置完全不同。
        let (acc, _fake, _dir) = account(vec![
            ok_token_body("a1", "r1"),
            ok_token_body("a2", "r2"),
            (
                502,
                serde_json::json!({"detail":"New API 不可用"}).to_string(),
            ),
        ]);
        acc.login("me@example.com", "123456").unwrap();

        let err = acc.llm_status().unwrap_err();
        assert!(
            matches!(err, DgcError::Status { code: 502, .. }),
            "实际：{err:?}"
        );
    }

    #[test]
    fn 诊断_撞到_404_不归_key_失效_而是提示状态不一致() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // 能走到 401 说明客户端手上已经有过 key，而服务端说没有令牌 ⇒ 状态不一致。
                           // 归 QuotaExhausted 会让人白充值，归 KeyInvalid 措辞不准确；
                           // 必须说清「状态不一致，建议重新登录」。
        let (acc, _fake, _dir) = account(vec![
            ok_token_body("a1", "r1"),
            ok_token_body("a2", "r2"),
            (
                200,
                serde_json::json!({"balance": 100, "available": 100}).to_string(),
            ),
            // ⚠️ 这里原来还有一条 `ok_token_body("a3","r3")`（第二次 refresh）。
            //    #622 之后 status 那次调用在 TTL 内复用 token ⇒ 不该再有。
            (
                404,
                serde_json::json!({"detail":"尚未申请 LLM 令牌"}).to_string(),
            ),
        ]);
        acc.login("me@example.com", "123456").unwrap();

        let issue = acc.diagnose_llm_auth_401();
        assert!(
            matches!(issue, LlmAuthIssue::Unknown { .. }),
            "实际：{issue:?}"
        );
        assert!(
            issue.to_string().contains("重新登录"),
            "要给出可执行动作：{issue}"
        );
    }

    #[test]
    fn 诊断过程里绝不重新申请_key() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
                           // ⚠️⚠️ 这条守的是**死循环**：
                           //    dgc 设计上 key 永不更换，所以「401 ⇒ 重取 key」会拿到同一把、还是 401，
                           //    无限循环。断言「诊断全程没打过 /v1/llm/token」。
        let (acc, fake, _dir) = diag_account(0, 0, false);
        let _ = acc.diagnose_llm_auth_401();

        let paths: Vec<String> = fake.seen().iter().map(|r| r.path.clone()).collect();
        assert!(
            !paths.iter().any(|p| p.ends_with("/v1/llm/token")),
            "⚠️ 诊断过程绝不能申请新 key（会死循环）：{paths:?}"
        );
    }

    #[test]
    fn 诊断的文案对用户是可执行的() {
        assert!(LlmAuthIssue::QuotaExhausted { balance: 0 }
            .to_string()
            .contains("充值"));
        assert!(LlmAuthIssue::MirrorLagging { remain_quota: 0 }
            .to_string()
            .contains("重试"));
        assert!(LlmAuthIssue::KeyInvalid.to_string().contains("重新登录"));
    }

    // ── 其他 ───────────────────────────────────────────────

    #[test]
    fn 没配_base_url_时报_no_base_url_而不是默认打到某个地址() {
        // ⚠️ 这条要**真的清掉**进程环境里的 `DGC_BASE_URL` —— 否则验不到「没配」。
        //
        // 2026-11-26 补了两道（#1015 挖出来的）：
        //
        // 1. **拿 crate 级串行锁** —— 原来没有。同一 binary 里其它测试也读/写
        //    这个变量，不拿锁就是「我能看到你、你看不到我」。
        // 2. **用 drop guard 恢复原值** —— 原来一句裸 `remove_var` 就没了：
        //    删掉就不管，后面读到它的测试会得到另一个结果（隐形耦合，重跑就绿）。
        let _g = serial();

        struct RestoreBaseUrl(Option<String>);
        impl Drop for RestoreBaseUrl {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => std::env::set_var(BASE_URL_ENV, v),
                    None => std::env::remove_var(BASE_URL_ENV),
                }
            }
        }
        let _restore = RestoreBaseUrl(std::env::var(BASE_URL_ENV).ok());

        // ⚠️ 默认一个地址是危险的：dev 请求会静默打到生产。
        std::env::remove_var(BASE_URL_ENV);

        // ⚠️ 2026-11-16：加了编译期注入（`COMPILED_BASE_URL`）之后，这条测试有个前提 ——
        //    「构建这个 crate 的时候也没人从环境里注入过」。
        //    在 CI / 干净机器上成立；在一个 `export DGC_BASE_URL=...` 过的 shell 里跑
        //    `cargo test` 就不成立。
        //
        //    **不静默跳过** —— 那样这条测试会变成一个永远绿的装饰。
        //    说出来：「这次没验到」，而不是「验过了，通过」。
        if COMPILED_BASE_URL.and_then(normalize_base_url).is_some() {
            eprintln!(
                "⚠️ 构建时注入了 DGC_BASE_URL ⇒ 本次运行验不到「都没配」这条。\
                 \n   想验就在干净的 shell 里重跑（`env -u DGC_BASE_URL cargo test`）。"
            );
            return;
        }

        // ⚠️ 用 `matches!` 不用 `unwrap_err()` —— `unwrap_err` 要求 `T: Debug`，
        //    而 `DgcAccount` 故意不实现 `Debug`（里面装着 transport，Debug 出来没意义）。
        assert!(matches!(DgcAccount::from_env(), Err(DgcError::NoBaseUrl)));
    }

    // ── 地址解析（issue #486）─────────────────────────────

    #[test]
    fn 空串和纯空白算没配_不是配了一个空地址() {
        // `.env` 里写 `DGC_BASE_URL=`（复制模板忘了填）是很常见的事故。
        // 把它当「配了个空地址」的话，ureq 会报一个跟真实原因完全无关的错。
        assert_eq!(normalize_base_url(""), None);
        assert_eq!(normalize_base_url("   "), None);
        assert_eq!(normalize_base_url("\t\n "), None);
    }

    #[test]
    fn 尾部斜杠会被削掉_防双斜杠() {
        // `http://host/` + `/v1/auth/login` = `http://host//v1/auth/login`
        // 有的网关会把它当另一个路径 404。
        assert_eq!(
            normalize_base_url("http://127.0.0.1:8100/"),
            Some("http://127.0.0.1:8100".into())
        );
        assert_eq!(
            normalize_base_url("http://127.0.0.1:8100///"),
            Some("http://127.0.0.1:8100".into())
        );
        // 首尾空白也算事故（`.env` 里手滑打空格很常见）
        assert_eq!(
            normalize_base_url("  http://dgc.test/  "),
            Some("http://dgc.test".into())
        );
    }

    #[test]
    fn 损坏的_session_文件只当没登录不_crash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        std::fs::write(&path, "这不是 toml {{{").unwrap();

        let acc = DgcAccount::with_transport("http://dgc.test", FakeDgc::new(vec![]), &path);
        // 界面渲染走这条：不能因为文件坏了就 panic
        assert_eq!(acc.signed_in_as(), None);
        assert!(matches!(
            acc.access_token().unwrap_err(),
            DgcError::Session(_) | DgcError::NotLoggedIn
        ));
    }

    #[test]
    fn 落盘文件在_unix_上是_600() {
        let _g = serial(); // #622：token 缓存是进程级 static，必须串行
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let (acc, _fake, _dir) = account(vec![ok_token_body("a", "r")]);
            acc.login("me@example.com", "1").unwrap();
            let mode = std::fs::metadata(acc.session_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "session 文件必须只有本人可读");
        }
        #[cfg(not(unix))]
        {
            // Windows 上 `mode` 无意义，跳过（见 `set_private_permissions` 注释）
        }
    }

    // ═══════════ 充值支付（#655）═══════════

    /// 已登录、且 access_token 已刷好的账户。
    ///
    /// ## ⚠️ 为什么前两条必须是 token 响应
    ///
    /// `login()` **只落盘 `refresh_token`**，不写 access_token 缓存 ——
    /// 这是刻意的（access 7200 秒就废，存它只有风险没有收益，见
    /// `登录成功会落盘_refresh_并且不落盘_access`）。所以：
    ///
    /// ```text
    /// 第 1 条 ← POST /v1/auth/login   （只取 refresh_token）
    /// 第 2 条 ← POST /v1/auth/refresh （第一次 access_token() 必然刷）
    /// 之后   ← `tail` 里的业务响应
    /// ```
    ///
    /// 不预先调一次 `access_token()`，业务调用就会把「第 2 条」当成
    /// 它自己期望的响应消费掉，报的错是「刷新响应里没有 access_token」——
    /// 看起来像接口坏了，其实是脚本错位。
    fn logged_in(tail: Vec<(u16, String)>) -> (DgcAccount, Arc<FakeDgc>, tempfile::TempDir) {
        let mut script = vec![ok_token_body("at0", "rt0"), ok_token_body("at1", "rt1")];
        script.extend(tail);
        let (acc, fake, dir) = account(script);
        acc.login("me@example.com", "123456").unwrap();
        acc.access_token().expect("前提：token 要能刷出来");
        (acc, fake, dir)
    }

    fn plans_body() -> (u16, String) {
        (
            200,
            serde_json::json!([
                {"code":"starter","name":"体验包","credits":500,"amount_cents":5000,
                 "amount_yuan":"¥50","unit_price_yuan":"¥0.10"},
                {"code":"standard","name":"标准包","credits":1000,"amount_cents":10000,
                 "amount_yuan":"¥100","unit_price_yuan":"¥0.10"},
                {"code":"pro","name":"专业包","credits":3000,"amount_cents":30000,
                 "amount_yuan":"¥300","unit_price_yuan":"¥0.10"}
            ])
            .to_string(),
        )
    }

    fn order_body(status: &str, with_pay_url: bool) -> (u16, String) {
        let mut v = serde_json::json!({
            "order_no": "PO20261118000001",
            "status": status,
            "credits": 1000,
            "amount_cents": 10000,
            "amount_yuan": "¥100",
            "gateway": "fake",
            "expires_at": "2026-11-18T16:00:00+08:00"
        });
        if with_pay_url {
            v["pay_url"] = serde_json::json!("http://127.0.0.1:8100/pay?order=PO20261118000001");
        }
        (200, v.to_string())
    }

    /// ⭐ 档位列表**免鉴权** —— 请求里绝不能带 bearer（契约明确）。
    #[test]
    fn 档位接口不带_token_且能解析() {
        let _g = serial();
        let (acc, fake, _dir) = account(vec![plans_body()]);

        let plans = acc.payment_plans().unwrap();
        assert_eq!(plans.len(), 3);
        assert_eq!(plans[0].code, "starter");
        assert_eq!(plans[1].credits, 1000);
        // ⚠️ 展示串原样透传，不重算
        assert_eq!(plans[2].amount_yuan, "¥300");
        assert_eq!(plans[0].unit_price_yuan, "¥0.10");

        let seen = fake.seen();
        assert_eq!(seen.len(), 1, "只该发一次请求");
        assert!(
            seen[0].bearer.is_none(),
            "⚠️ 档位是免鉴权接口，带 token 反而不对（契约 §2.4）"
        );
        assert!(seen[0].path.ends_with("/v1/payment/plans"));
    }

    /// ⚠️ 4xx 正文必须**原样透传**，不能改写成概括（#640 的教训）。
    #[test]
    fn 档位_4xx_原话不许被吞() {
        let _g = serial();
        let (acc, _fake, _dir) = account(vec![(
            400,
            r#"{"detail":"不支持的客户端版本"}"#.to_string(),
        )]);

        let e = acc.payment_plans().unwrap_err();
        match e {
            PaymentError::Rejected { status, message } => {
                assert_eq!(status, 400);
                assert!(
                    message.contains("不支持的客户端版本"),
                    "⚠️ 服务端原话必须带出来，实际: {message}"
                );
            }
            other => panic!("应该是 Rejected，实际 {other:?}"),
        }
    }

    /// ⚠️ 5xx 与 4xx 要能分开 —— 上层靠状态码判能不能重试。
    #[test]
    fn 档位_5xx_与_4xx_状态码都保留() {
        let _g = serial();
        let (acc, _fake, _dir) = account(vec![(503, "upstream down".into())]);

        match acc.payment_plans().unwrap_err() {
            PaymentError::Rejected { status, .. } => assert_eq!(status, 503),
            other => panic!("应该是 Rejected，实际 {other:?}"),
        }
    }

    /// ⭐⭐ 下单请求体**只有 `plan_code`** —— 多一个字段都会被 400 拒
    /// （契约 schema `extra="forbid"`）。
    #[test]
    fn 下单请求体只有_plan_code() {
        let _g = serial();
        let (acc, fake, _dir) = logged_in(vec![order_body("pending", true)]);

        let order = acc.create_payment_order("standard").unwrap();
        assert_eq!(order.status, OrderStatus::Pending);
        assert_eq!(order.order_no, "PO20261118000001");
        assert!(
            order.pay_url.as_deref().unwrap().contains("/pay?order="),
            "下单必须带回 pay_url，否则界面打不开收银页"
        );

        // 第 2 条是下单请求（第 1 条是 login）
        let seen = fake.seen();
        let req = seen.last().unwrap();
        assert!(req.path.ends_with("/v1/payment/orders"));
        assert!(req.bearer.is_some(), "下单要鉴权");

        let body: serde_json::Value =
            serde_json::from_str(req.body.as_deref().expect("下单必须有请求体")).unwrap();
        let obj = body.as_object().unwrap();
        assert_eq!(
            obj.len(),
            1,
            "⚠️ 请求体只能有 plan_code 一个字段（schema extra=forbid），实际: {obj:?}"
        );
        assert_eq!(body["plan_code"], "standard");
        assert!(
            !body.to_string().contains("amount"),
            "⚠️ 客户端绝不能传金额（契约 §三③）"
        );
    }

    /// ⭐ **查单响应里有 `pay_url` 时必须读到** —— 不能丢掉服务端给的值。
    ///
    /// ## 这条测试防的是什么（我修过一个真错）
    ///
    /// 契约 2026-11-18（dgc `f35e41e`）改成：**pending 时查单也返回 `pay_url`**。
    /// 理由是「可付款的链接只在能付款时存在」，同时客户端不用自己保管这个字段 ——
    /// 那类「轮询整体覆盖 → 刷成 null → 按钮变哑且不报错」的 bug 从结构上消失。
    ///
    /// 我原来的实现是 `if with_pay_url { Some(...) } else { None }` ——
    /// 查单时**无条件丢掉**。在旧契约下看不出问题（反正服务端不给），
    /// 契约一变就成了「服务端给了、客户端不用」的静默丢数据。
    #[test]
    fn 查单响应里的_pay_url_要被读到() {
        let _g = serial();
        let (acc, _fake, _dir) = logged_in(vec![order_body("pending", true)]);

        let order = acc.payment_order("PO20261118000001").unwrap();
        assert_eq!(order.status, OrderStatus::Pending);
        assert!(
            order
                .pay_url
                .as_deref()
                .unwrap_or("")
                .contains("/pay?order="),
            "⚠️ 查单响应里的 pay_url 被丢掉了 —— 界面上「重新打开支付页面」会变哑，实际: {:?}",
            order.pay_url
        );
    }

    /// 反向对照：查单响应**没** `pay_url` 时不算错（已付款/已过期的正常形状）。
    ///
    /// ⚠️ 没有这条，上面那条可能因为「查单一律报错」而通过 —— 那会让
    /// 用户付完款之后查单直接报错，永远看不到「支付成功」。
    #[test]
    fn 查单缺_pay_url_不算错误() {
        let _g = serial();
        let (acc, _fake, _dir) = logged_in(vec![order_body("paid", false)]);

        let order = acc.payment_order("PO20261118000001").unwrap();
        assert_eq!(order.status, OrderStatus::Paid);
        assert!(order.pay_url.is_none(), "已付款不该有付款链接");
    }

    /// ⚠️ 下单响应缺 `pay_url` 必须报错，不能返回一个没有收银页的订单。
    #[test]
    fn 下单缺_pay_url_是错误() {
        let _g = serial();
        // 故意不带 pay_url
        let (acc, _fake, _dir) = logged_in(vec![order_body("pending", false)]);

        match acc.create_payment_order("standard").unwrap_err() {
            PaymentError::BadResponse { why } => {
                assert!(why.contains("pay_url"), "实际: {why}")
            }
            other => panic!("应该报 BadResponse，实际 {other:?}"),
        }
    }

    /// ⭐ 查单认不出的状态必须走 `Unknown` 且带回原始串 ——
    /// 这是「不许 `_ => Pending`」在 ides 侧的落点。
    #[test]
    fn 查单未知状态带回原始串() {
        let _g = serial();
        let (acc, _fake, _dir) = logged_in(vec![order_body("held_by_risk", false)]);

        let order = acc.payment_order("PO20261118000001").unwrap();
        assert_eq!(
            order.status,
            OrderStatus::Unknown {
                raw: "held_by_risk".into()
            },
            "⚠️ 未知状态绝不能兜底成 pending"
        );
        assert!(order.status.is_terminal(), "未知状态要停轮询");
        // 查单响应没有 pay_url
        assert!(order.pay_url.is_none());
    }

    /// ⚠️ 响应里没有 `status` ⇒ 报错，**不能默认成 pending**
    /// （默认成 pending 会让界面等一个永远不来的结果）。
    #[test]
    fn 查单缺_status_是错误而非_pending() {
        let _g = serial();
        let (acc, _fake, _dir) = logged_in(vec![(
            200,
            serde_json::json!({"order_no": "PO1"}).to_string(),
        )]);

        match acc.payment_order("PO1").unwrap_err() {
            PaymentError::BadResponse { why } => assert!(why.contains("status"), "实际: {why}"),
            other => panic!("应该报 BadResponse，实际 {other:?}"),
        }
    }

    /// ⭐⭐ **拿到 paid ⇒ 余额缓存必须作废**。
    ///
    /// 这是「付了钱余额不变」那个 bug 的结构性防线：不作废的话，
    /// 前端拿到 paid 后再读余额会吃到 15 秒旧值。
    ///
    /// ## ⚠️ 判据是「数据源被调了几次」，不是「余额值变了」
    ///
    /// 假数据源恒定返回同一个数 ⇒ 值永远不变，比不出差别。
    /// 唯一可观测的事实是**缓存有没有命中**：
    ///
    /// ```text
    /// current() → fetch 次数 1（缓存填上）
    /// current() → 仍 1（缓存命中，没问数据源）
    /// payment_order(paid) → 必须 invalidate_cache()
    /// current() → 2（缓存没了，重新问）← 断言这个
    /// ```
    ///
    /// 这正是昨天 `non_200_html_keeps_original_status` 那条假绿的反面：
    /// **测试绿了不等于测到了你以为的分支。**
    #[test]
    fn 查到_paid_会作废余额缓存() {
        use legion_core::domain::account as core_account;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let _g = serial();
        let (acc, _fake, _dir) = logged_in(vec![order_body("paid", false)]);

        // 记账数据源：数一数被问了几次
        struct Counting(AtomicUsize);
        impl core_account::AccountSource for Counting {
            fn fetch(&self) -> core_account::AccountInfo {
                self.0.fetch_add(1, Ordering::SeqCst);
                let mut a = core_account::AccountInfo::signed_out();
                a.signed_in = true;
                a.balance = Some(7);
                a
            }
        }

        let src = std::sync::Arc::new(Counting(AtomicUsize::new(0)));
        core_account::clear_source();
        core_account::install_source(src.clone() as std::sync::Arc<dyn core_account::AccountSource>);

        // ① 填缓存
        assert_eq!(core_account::current().balance, Some(7));
        assert_eq!(src.0.load(Ordering::SeqCst), 1, "前提：第一次读了数据源");

        // ② 再读一次 —— 命中缓存，不该再问
        assert_eq!(core_account::current().balance, Some(7));
        assert_eq!(
            src.0.load(Ordering::SeqCst),
            1,
            "前提：缓存命中时不该重复问数据源（否则这个测试验不出东西）"
        );

        // ③ 查单拿到 paid
        let order = acc.payment_order("PO20261118000001").unwrap();
        assert_eq!(order.status, OrderStatus::Paid);

        // ④ ⭐ 关键断言：缓存必须已被作废 ⇒ 再读会重新问
        assert_eq!(core_account::current().balance, Some(7));
        assert_eq!(
            src.0.load(Ordering::SeqCst),
            2,
            "⚠️ 查到 paid 却没作废余额缓存 —— 用户会看到「付了钱余额没变」，然后去重复付款"
        );

        core_account::clear_source();
    }

    /// 反向对照：**非 paid** 的状态**不该**作废缓存。
    ///
    /// 没有这条，上面那个测试可能因为「每次查单都无脑清缓存」而通过 ——
    /// 那会让界面在轮询期间每 2 秒把余额缓存清一次，余额卡片狂闪。
    #[test]
    fn 查到_pending_不动余额缓存() {
        use legion_core::domain::account as core_account;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let _g = serial();
        let (acc, _fake, _dir) = logged_in(vec![order_body("pending", false)]);

        struct Counting(AtomicUsize);
        impl core_account::AccountSource for Counting {
            fn fetch(&self) -> core_account::AccountInfo {
                self.0.fetch_add(1, Ordering::SeqCst);
                let mut a = core_account::AccountInfo::signed_out();
                a.signed_in = true;
                a.balance = Some(7);
                a
            }
        }

        let src = std::sync::Arc::new(Counting(AtomicUsize::new(0)));
        core_account::clear_source();
        core_account::install_source(src.clone() as std::sync::Arc<dyn core_account::AccountSource>);
        assert_eq!(core_account::current().balance, Some(7));
        assert_eq!(src.0.load(Ordering::SeqCst), 1);

        let order = acc.payment_order("PO20261118000001").unwrap();
        assert_eq!(order.status, OrderStatus::Pending);

        assert_eq!(core_account::current().balance, Some(7));
        assert_eq!(
            src.0.load(Ordering::SeqCst),
            1,
            "⚠️ pending 不该作废余额缓存 —— 轮询期间每 2 秒清一次会让余额卡片狂闪"
        );

        core_account::clear_source();
    }

    // ── 按请求的超时（#867 的前置）──────────────────────────

    /// ⭐ `post_json_with_timeout` 的超时**真的传到了传输层**。
    ///
    /// 这条看起来像在测「赋值传了一圈」，但它保护的是一个**真钱**结论：
    /// datapro 上游 15~20 秒，而 dgc 的幂等桶只有 30 秒 —— 客户端若拿着
    /// 15 秒的默认超时去打，**必然**超时，然后重试落新桶 ⇒ 双扣用户积分。
    /// 所以「这个参数真的生效」不能靠读代码确认。
    #[test]
    fn 自定义超时真的传到传输层() {
        let _g = serial();
        let (acc, fake, _dir) = logged_in(vec![(200, "{}".to_string())]);

        acc.post_json_with_timeout(
            "/v1/datapro/search",
            serde_json::json!({ "query": "贵州茅台 净利润" }),
            std::time::Duration::from_secs(60),
        )
        .unwrap();

        let seen = fake.seen();
        let last = seen.last().expect("应该发过一次业务请求");
        assert_eq!(
            last.timeout,
            Some(std::time::Duration::from_secs(60)),
            "datapro 必须拿 60 秒 —— 拿 15 秒就是双扣"
        );
        assert!(
            last.path.ends_with("/v1/datapro/search"),
            "路径必须拼上 base：{}",
            last.path
        );
    }

    /// ⚠️ **防顺手改坏**：默认路径必须还是 `None`（= 15 秒）。
    ///
    /// 加 datapro 时最省事的做法是「把全局 15 秒改成 60 秒」—— 一行改完，
    /// 所有测试照样绿。代价是 dgc 真挂的时候，登录 / 查余额要干等 60 秒
    /// 才报错。这条钉住那个方向的退化。
    #[test]
    fn 默认超时没被_datapro_顺手改长() {
        let _g = serial();
        let (acc, fake, _dir) = logged_in(vec![(200, "{}".to_string())]);

        acc.post_json("/v1/billing/balance", serde_json::json!({}))
            .unwrap();

        let seen = fake.seen();
        let last = seen.last().expect("应该发过一次业务请求");
        assert_eq!(
            last.timeout, None,
            "默认必须走 DEFAULT_TIMEOUT（15 秒）；顺手改长会让「dgc 挂了」时用户白等 60 秒"
        );
    }

    /// 两条路径共用一把尺子：默认常量本身定在 15 秒。
    #[test]
    fn 默认超时常量是_15_秒() {
        assert_eq!(DEFAULT_TIMEOUT, std::time::Duration::from_secs(15));
    }
}
