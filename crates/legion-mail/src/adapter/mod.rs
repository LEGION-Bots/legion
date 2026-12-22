//! **adapter** —— 邮局与外部世界之间那条边的抽象。
//!
//! ```text
//! 外部世界（邮件 / Gitea / 微信）
//!      ↕  ① poll / send / status   ← 本模块
//! adapter（可卸载的消耗品）
//!      ↓  post()
//! 邮局（本体，进程级一份）
//!      ↓  pack → submit             ← 泵那条边，跟这里**不是一件事**
//! 本机 agent（*.local）
//! ```
//!
//! ## 为什么不复用泵那边的 `Deliverer`
//!
//! 两条边方向相反、失败语义完全相反：
//!
//! | | [`MailAdapter`]（adapter 边） | `Deliverer`（泵边） |
//! |---|---|---|
//! | 方向 | 邮局 ⇄ **外面** | 邮局 → **里面** |
//! | 失败能不能撤销 | `send` 失败可能**已经发出去了** | 失败就是没交到，重投即可 |
//! | 失败之后 | 按 `retryable` 分岔 | 一律退避重投 |
//! | 谁重试 | 不确定（对面是别人的系统） | 一定是我们 |
//!
//! 混成一个 `send` 的后果：日志里「信寄丢了」和「她没醒」长得一模一样。
//!
//! ## 三个面，不是一个
//!
//! | 面 | 方向 | 失败长什么样 |
//! |---|---|---|
//! | [`poll`](MailAdapter::poll) | adapter → 邮局 | `Err`，**不许用空 items 表示失败** |
//! | [`send`](MailAdapter::send) | 邮局 → adapter | `Err`，看 [`AdapterError::is_retryable`] |
//! | [`status`](MailAdapter::status) | 邮局 → adapter | `ready=false` ⇒ poll / send 都应被拒 |
//!
//! ides 的 channel 契约只有两个面（`ingest` / `emit`），缺的 `status` 恰是最贵的：
//! 未登录时 `channel_ingest` 返回 `{"messages":[]}` —— 在 ides 里那叫「零打扰」，
//! 在邮局里这叫 **把「adapter 坏了」静默成「今天没人找我」**。
//!
//! 微信 iLink 让这条变硬：扫码登录**人在环**，「等你扫码」是能持续几十分钟的
//! **正常状态**，不是错误。它必须能被单独表达，否则那几十分钟里所有入站
//! 都会被记成「没信」。
//!
//! ## 比 #1059 多一面：`channel()`
//!
//! issue 里 trait 是三个方法。这里多一个 [`channel`](MailAdapter::channel)，理由是
//! 游标归邮局之后（见 `schema` 的 v5）：游标表的主键是通道名，而
//! **「这个 adapter 是谁」和「游标该写哪一行」是同一个问题**。
//!
//! 让调用方另外传一个通道名 ⇒ 两个来源回答同一件事 ⇒ 迟早有一天不相等，
//! 而且是**静默**不相等（两条游标各自推进，谁也不报错）。
//!
//! ## 契约里三条要 adapter 实现方自己守的（不是建议）
//!
//! 1. **`send` 必须按 [`OutboundItem::message_id`] 幂等。** 我们重投时
//!    message_id 不变；adapter 不认这个键，微信用户就收到两遍 ——
//!    我们库里有幂等键，adapter 那边没有，所以这个责任只能压在 adapter 身上。
//! 2. **`status().ready == false` 时自己也要拒 `poll` / `send`**，
//!    不能只靠调用方守纪律。调用方守的是「别白跑」，adapter 守的是
//!    「别在未登录时把失败当成功」。
//! 3. **`poll` 不许产出 `from` 是 `@legion.local` 的条目。**
//!    `legion.local` 只有一条合法来源：**进程内 `post()`**（邮局自己不需要
//!    adapter，见 `lib.rs`）。adapter 是外部消息源，它造出来的
//!    `@legion.local` 一定是编的。
//!
//!    ⚠️ **这一条是双保险的一半，两半都得有：**
//!    - adapter 侧：自己在 poll 前就拒（这一条）
//!    - 邮局侧：[`poll_into`] 整批扫描后拒掉（[`PollError::Impersonation`]）
//!
//!    **哪一半都不能删**。只靠 adapter 侧 ⇒ 把「谁是家里人」托付给一个
//!    可卸载的消耗品（可能是第三方写的、可能有 bug、可能被攻破）；
//!    只靠邮局侧 ⇒ 坏 adapter 会把整条通道卡死而不是自己报错，人找不到原因。
//!
//!    判据是 `domain() == Channel::LEGION_DOMAIN`（精确相等）——
//!    **不是 `is_local()`**：`xuan@weixin.local` 也是 `Scope::Local`，
//!    拿它当判据会把微信通道的每条正常来信全拒掉。
//!
//! 前两条在 `tests/adapter_conformance.rs` 里有对应用例（8 / 6 / 7）；
//! 第 3 条是邮局侧那半（`poll_into_*` 那组）。
//!
//! ## 这轮不做什么
//!
//! 不写任何真 adapter（MCP / 内置 / 微信），不写 poll 的循环与退避 ——
//! 循环是装配层的事，这一轮只把契约立住。`FakeAdapter` 不是测试替身，
//! 它是契约的载体：只有它能稳定造出「poll 报错」「未就绪」「不可重试」这三种态，
//! 真 adapter 造不出来（你没法让微信恰好断网、恰好被拉黑）。

mod fake;
mod mcp;
mod route;
mod state;

pub use fake::{fake_address, FakeAdapter};
pub use mcp::{
    validate_channel_name, McpAdapter, McpProbeError, McpToolbox, SharedMcpToolbox,
    RESERVED_CHANNELS, TOOL_IDENTITY, TOOL_POLL, TOOL_SEND, TOOL_STATUS,
};
pub use route::{chief_inbox_owner, RouteError};
pub use state::{poll_into, CursorState, PollError, PollReport};

use std::collections::BTreeMap;
use std::fmt;

use serde_json::Value;

use crate::address::{Address, Channel};

// ─────────────────────── 游标 ───────────────────────

/// 上游的读数位置。**不透明**：内里是 `String`，但邮局不解释它。
///
/// iLink 的 `sync_buf` 有自己的格式，IMAP 那边是 `UIDVALIDITY:UID`，
/// Gitea 那边可能是一个时间戳。邮局一旦对它的形状有任何假设，
/// 换一个 adapter 就得改邮局 —— 而「换 adapter 不该动邮局一行代码」是这个模块的根。
///
/// 开放成裸 `String` 的后果更具体：调用方开始拼字符串
/// （`format!("{}:{}", a, b)`），拼错了没有任何一处会报错。
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Cursor(String);

impl Cursor {
    /// 空游标 —— 「从最开头拉」。**不是**「不知道」（那是库里 `cursor IS NULL`）。
    pub fn initial() -> Self {
        Self(String::new())
    }

    /// 从上游给的原始串造一个。邮局不理解它，只负责原样存、原样递回去。
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_initial(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Display for Cursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 空游标在日志里是一对空引号，看得出来「从头」；写成 "(none)" 会跟
        // 「库里没有这一行」混在一起。
        write!(f, "\"{}\"", self.0)
    }
}

// ─────────────────────── 健康 ───────────────────────

/// 未就绪时**卡在哪一步** —— 这一位是给人看的操作提示，不是给程序分岔用的。
///
/// 程序只该看 `ready`。分成三种是因为人对它们的反应完全不同：
/// 扫码 / 重新授权 / 去改配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// 等你扫码（微信 iLink：二维码登录，人在环）
    Login,
    /// 凭据过期了，要重新授权（token 被吊销 / 密码改了）
    Reauth,
    /// 配置不对（地址没填、appid 错了）—— 改配置，不是重试能好的
    Config,
}

impl Need {
    pub fn as_str(&self) -> &'static str {
        match self {
            Need::Login => "login",
            Need::Reauth => "reauth",
            Need::Config => "config",
        }
    }
}

impl fmt::Display for Need {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// adapter 这会儿能不能干活。
///
/// ⚠️ 字段是 `pub` 的，邮局**原样转述**、不替 adapter 做判断 ——
/// 跟 `expects_reply` 同一条账：声明不是判据。
/// `need` 是什么就报什么，邮局不猜「他为什么没就绪」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterStatus {
    pub ready: bool,
    /// `ready == false` 时卡在哪一步。`ready == true` 时留 `None`。
    pub need: Option<Need>,
    /// 给人看的一句话。`ready == true` 时也该写点什么（「已连上」），
    /// 否则这个字段只在坏的时候有内容，就没法回答「它好着吗」。
    pub detail: String,
}

impl AdapterStatus {
    pub fn ready(detail: impl Into<String>) -> Self {
        Self {
            ready: true,
            need: None,
            detail: detail.into(),
        }
    }

    pub fn blocked(need: Need, detail: impl Into<String>) -> Self {
        Self {
            ready: false,
            need: Some(need),
            detail: detail.into(),
        }
    }
}

// ─────────────────────── 错误三态 ───────────────────────

/// adapter 报的错。**三态不能合成一个**。
///
/// 「未登录」和「网络抖了」都按固定间隔重试 = 永远失败，而且日志里长得一样：
/// 前者要人等一步，后者自己会好，第三种永远好不了。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterError {
    /// 等你扫码 / 重新授权 —— **正常状态，不是故障**。
    ///
    /// 微信 iLink 的现实：登录是二维码、人在环，等十几分钟是常态。
    /// 把它归到 `Retryable` 会让日志里堆满「失败」，把真正的失败淹没。
    NotReady { need: Need },
    /// 上游暂时不行了（网络抖 / 5xx / 超时）。退避后重投。
    Retryable { detail: String },
    /// 别重试了（被拉黑 / 参数非法 / 上游明确拒收）。重试只是在耗时间。
    Fatal { detail: String },
}

impl AdapterError {
    /// **能不能重投** —— 出站循环唯一该看的一格。
    ///
    /// `NotReady` 是 `false`：它「不是失败」，但也不该立刻重投 ——
    /// 人还没扫码，一分钟后再试一次是白费。判据在调用方：看到 `NotReady`
    /// 就去报「等你扫码」，而不是进退避队列。
    pub fn is_retryable(&self) -> bool {
        matches!(self, AdapterError::Retryable { .. })
    }

    /// 日志用的稳定短名。顺序稳定才能被 diff。
    pub fn kind(&self) -> &'static str {
        match self {
            AdapterError::NotReady { .. } => "not_ready",
            AdapterError::Retryable { .. } => "retryable",
            AdapterError::Fatal { .. } => "fatal",
        }
    }
}

impl fmt::Display for AdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdapterError::NotReady { need } => {
                write!(f, "未就绪（需要：{need}）")
            }
            AdapterError::Retryable { detail } => write!(f, "可重试：{detail}"),
            AdapterError::Fatal { detail } => write!(f, "不可重试：{detail}"),
        }
    }
}

impl std::error::Error for AdapterError {}

// ─────────────────────── 入站 / 出站 ───────────────────────

/// 从外面收进来的一条。
///
/// ⚠️ 它**不是** `NewMessage`：这是 adapter 的语言（「上游给了我什么」），
/// `NewMessage` 是邮局的语言（「这封信怎么落库」）。中间那步翻译是
/// `state::poll_into` 的事 —— 让 adapter 直接造 `NewMessage`，
/// 就等于把归串规则、hop 递推、白名单这些邮局内部的知识塞给 adapter，
/// 而 adapter 是消耗品。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundItem {
    /// 上游侧的稳定 id —— **幂等靠它**。
    ///
    /// 「稳定」的意思是：同一条消息重投一次，这个值不变。
    /// 上游只给「这一批里的序号」就不算稳定 id，那样重投会落成新信。
    pub external_id: String,
    /// 发信人。⚠️ **adapter 负责把它算成一个合法地址**
    /// （`<上游身份>@weixin.local` 这类），邮局不解析外部身份。
    ///
    /// 用 [`Address`] 而不是 `String` 是比设计稿收紧的一处：这个 crate 的判据是
    /// 「类型里装着的东西必须已经过了校验」，否则每个用到它的地方都要重新怀疑一遍。
    pub from: Address,
    /// 发信人**自称**的名字（微信昵称 / 邮件 From 显示名 / …）。
    ///
    /// ⚠️ 这是**声明**，不是身份。谁都能在邮件头里写 `From: 煊哥`，
    /// adapter 也无从核实 —— 它只能把上游给的那串搬过来。
    ///
    /// 所以它只有一种用处：**给人看**（「外面有个自称张三的人来信了」）。
    /// 不能拿它判身份、不能拿它匹配登记表、不能拿它做权限 ——
    /// 要判「这是谁」只能看 [`Self::from`]（而且那个也得再验，见 `poll_into` 的冒名闸门）。
    ///
    /// 空串 / 纯空白归为 `None`（`None` = 「没给名字」，不是「名字是空」）。
    pub from_name: Option<String>,
    /// 原始 subject。微信没有这个概念 ⇒ 空串。
    pub subject: String,
    pub text: String,
    /// 上游时间戳（RFC3339）。
    ///
    /// ⚠️ **邮局不用它排序** —— `mail_message.created_at` 是我们落库的时刻。
    /// 它的用处是「补回了多久以前的消息」这类诊断。这轮只透传到 `headers`。
    pub timestamp: String,
    /// 上游那边「在回哪一条」的原串。微信没有 ⇒ `None`。
    pub reply_to: Option<String>,
    /// 附件。**空 = 没有附件**（不是「不知道」）。
    ///
    /// ⚠️ **必填、无缺省**（#1336 §五.8）：字段必须在这里亲手写下来，
    /// 写成 `Option`/`Default` 会让漏传静默变成「没附件」—— 跟 `hop` / `expects_reply`
    /// 同一个形状。
    ///
    /// 漏写这个字段是**编译错误**（下面这条 `compile_fail` doc 用例钉的就是它）：
    ///
    /// ```compile_fail
    /// # use legion_mail::adapter::InboundItem;
    /// # use legion_mail::address::Address;
    /// # fn build(from: Address) -> InboundItem {
    /// InboundItem {
    ///     external_id: "w1".into(),
    ///     from,
    ///     from_name: None,
    ///     subject: String::new(),
    ///     text: "hi".into(),
    ///     timestamp: String::new(),
    ///     reply_to: None,
    ///     raw: serde_json::Value::Null,
    /// }
    /// # }
    /// ```
    ///
    /// ⚠️ 它钉住的只是「字面构造时不能省」。要是有人把字段改成 `Option<...>`，它仍会绿
    /// （那个类型也省不得）—— 防那个的是 review，不是这条用例。
    pub attachments: Vec<InboundAttachment>,
    /// adapter 私货 → 原样落 `mail_message.headers`。
    pub raw: Value,
}

impl InboundItem {
    /// 造一条最小的入站消息（测试和 FakeAdapter 用）。
    ///
    /// ⚠️ 「最小」= **没有附件**。要带附件的用例自己往 `.attachments` 里放 ——
    /// 这里给 `Vec::new()` 是这条构造器**写死的**，不是字段的缺省值。
    pub fn new(external_id: impl Into<String>, from: Address, text: impl Into<String>) -> Self {
        Self {
            external_id: external_id.into(),
            from,
            from_name: None,
            subject: String::new(),
            text: text.into(),
            timestamp: String::new(),
            reply_to: None,
            attachments: Vec::new(),
            raw: Value::Null,
        }
    }
}

// ─────────────────────── 附件 ───────────────────────

/// 入站附件 —— adapter 在 `poll()` 里**已经把字节换出来了**（或者明说没换到）。
///
/// # ⚠️ 出入站故意不对称（#1336 §六④）
///
/// | | 给什么 | 为什么 |
/// |---|---|---|
/// | 入站 | `Vec<u8>` 或 [`AttachmentBytes::Unavailable`] | `poll()` 那一刻是唯一确定字节还在的时刻 —— 上游引用（微信 CDN / Telegram `file_path`）**会过期**，落成 `Ref` 就是落一个将来取不到、且没人报警的地址 |
/// | 出站 | [`OutboundAttachment`]（**路径**） | 字节在盘上，给路径就行；再抄一份进内存、穿过 IPC 是两跳白费 |
///
/// 「把上游引用换成字节」是 **adapter 的差事**，不是 agent 的（#1336 §六⑩）：
/// adapter 是可卸载的，让读一封老信的附件依赖它记得协议细节，等于让每个 agent 重造一个 iLink。
///
/// ⚠️ **`transcript` 必填、无缺省**（#1660）：字面构造时省了它就是编译错误（下面这条
/// `compile_fail` doc 用例钉的就是它）。
///
/// ```compile_fail
/// # use legion_mail::adapter::{AttachmentBytes, InboundAttachment};
/// # fn build() -> InboundAttachment {
/// InboundAttachment {
///     external_ref: String::new(),
///     bytes: AttachmentBytes::Bytes(vec![]),
///     filename: None,
///     mime: None,
/// }
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundAttachment {
    /// 上游那条引用（`encrypt_query_param` / `file_id` / `image_key` …）。
    ///
    /// ⚠️ **不是幂等键** —— 幂等键是 [`InboundItem::external_id`]。
    pub external_ref: String,
    /// 字节 —— 或者「引用了，但没拿到」。两态见 [`AttachmentBytes`]。
    pub bytes: AttachmentBytes,
    /// 上游给的文件名。没有就 `None`（**不编**）。
    pub filename: Option<String>,
    /// 上游声明的 mime。**不知道就 `None`，不猜**（#1336 §六⑩）——
    /// 传呼中心不做格式理解：不转码、不抽帧、不 OCR。
    pub mime: Option<String>,
    /// 上游**白给**的转写（微信 `voice_item.text` / 飞书语音转写 …）。没有就 `None`。
    ///
    /// ⚠️ **必填、无缺省**（跟 [`InboundItem::attachments`] 同一个形状）——
    /// 漏写是编译错误，不是静默 `None`。
    ///
    /// 这一层只管「搬」：**我们自己不做转写**（不解 SILK、不跑 ASR，§六⑩）；
    /// 上游给的也要**标来源**才能进正文（邮局那一层拼 `[语音转写·上游]`），
    /// 否则 agent 会把它当用户原话引用（#1660）。
    ///
    /// 空串 / 纯空白等同没给 ⇒ `None`（正文与没有这条逐字一致）。
    pub transcript: Option<String>,
}

/// 入站附件的字节两态。
///
/// ⚠️ 「引用了但拿不到」和「根本没有附件」**不能长得一样**（#1336 §五.4）：
/// 前者是 `Unavailable`（`attachments` 里有一条），后者是 `attachments` 为空。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentBytes {
    /// adapter 把字节换出来了。
    Bytes(Vec<u8>),
    /// 上游给了引用，但字节没拿到（过期 / 超限 / 上游拒 / 解密失败 …）。
    ///
    /// `upstream` 是**上游给的可重放引用原样**（键值对：adapter 原样搬、不做解释）——
    /// 例如 `{"encrypt_query_param": "…", "aes_key": "…"}`。
    /// 这样「我们拿不到」不堵死「你自己有本事就自己取一次」（#1336 §六⑩）。
    ///
    /// ⚠️ 这种条目**不许**为它编一个路径（§五.4）——「库里有、盘上没有」比「没附件」更难查。
    Unavailable {
        reason: String,
        upstream: BTreeMap<String, String>,
    },
}

/// 出站附件 —— 字节在盘上，**给路径不给字节**（#1336 §六④）。
///
/// 路径的安全边界（#1336 §六⑨：黑名单 + 免检根、canonicalize 之后判）由**读文件的那一侧**守；
/// 这个结构只负责把「要发哪个文件」写清楚。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundAttachment {
    pub path: String,
    /// 上游显示用的文件名。没有就 `None` —— 不许编。
    pub filename: Option<String>,
    /// 没有就 `None` —— 不猜。
    pub mime: Option<String>,
}

/// 交给外部世界的一条。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundItem {
    /// **我们侧的幂等键**（`mail_message.id`，形如 `m_xxx`）。
    ///
    /// ⚠️ 必带，空串算错（conformance 第 11 条）。理由见 [`MailAdapter`] 的文档：
    /// 重投时它不变，adapter 靠它去重 —— 否则用户收到两遍。
    pub message_id: String,
    pub to: Address,
    pub subject: String,
    pub text: String,
    /// 对方那条消息的 `external_id`（如果这封是在回它）。
    pub reply_to_ext: Option<String>,
    /// 附件。**空 = 没有附件**。
    ///
    /// ⚠️ **必填、无缺省**（#1336 §五.8）—— 理由跟 `InboundItem.attachments` 一样。
    pub attachments: Vec<OutboundAttachment>,
}

/// `send` 成功了 —— 事后能对上账的凭据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendReceipt {
    /// 上游给这条的 id。空串算错（conformance 第 12 条）：
    /// 空串意味着「发出去了但查不到是哪条」。
    pub external_id: String,
    /// 上游认为的发出时刻（RFC3339）。上游不给就用我们自己的。
    pub sent_at: String,
}

/// 一次 `poll` 的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollBatch {
    pub items: Vec<InboundItem>,
    /// 拉到这批之后，**下次该从哪开始**。
    ///
    /// ⚠️ 它**还没生效** —— 邮局落库成功之后才写进 `mail_adapter_state`。
    /// adapter 在返回之后不能自己记成「已经交过了」：中途崩了要能重拉。
    pub next_cursor: Cursor,
}

// ─────────────────────── trait ───────────────────────

/// 一条边。实现它的是「消耗品」，邮局不认识任何具体实现。
///
/// ## 三条形状上的决定（都不是随手）
///
/// | 决定 | 依据 |
/// |---|---|
/// | **纯同步** | legion 的 MCP client 本身就是同步的（`call_tool(&mut self, ...)`），`legion-core` 故意不引 tokio，这个 crate 全是同步 rusqlite。⇒ `McpAdapter` 不需要 `block_on` |
/// | **`&mut self`** | 要持有 socket / 子进程。消费者只有一个（tick 循环），不必为并发付锁的代价；哪天真要并发，外面套 `Arc<Mutex<dyn MailAdapter>>`，不改 trait |
/// | **错误是枚举不是 `Box<dyn Error>`** | 「未就绪 / 可重试 / 不可重试」是**契约的一部分**，必须能被穷举匹配。塞进 `Box<dyn Error>` 之后调用方只能靠读字符串分岔 |
pub trait MailAdapter {
    /// 这个 adapter 服务哪个通道。游标表按它分行（见模块文档「多一面」）。
    fn channel(&self) -> Channel;

    /// 这个 adapter 现在代表**上游的哪个账号**（例：微信 bot 的 id）。
    ///
    /// # 为什么邮局要问这个
    ///
    /// 游标是「上次拉到哪」的位置，而位置是**某个账号的时间线**上的位置。
    /// 换了账号（扫码重新注册、换 token、把 profile 拷给别人）之后，
    /// 旧位置对新账号毫无意义 —— 但上游不会报错：
    ///
    /// ```text
    /// HTTP 200 · ret=0 · 18 秒正常超时 · 0 条 · last_ok_at 照常刷新
    /// ```
    ///
    /// 也就是「静默收不到信，且每一处都自证健康」。邮局能拿到的唯一判据，
    /// 是问 adapter「你现在的账号是谁」，跟库里记的对一下。
    ///
    /// # 返回 `None` 的含义
    ///
    /// **「我不声明自己的身份」，不是「我的身份是无」。** 邮局对 `None` 的处置是
    /// 「不比、不清游标」—— 老 adapter（email 之类只靠地址就能唯一定位的）
    /// 一行不改也照旧工作。代价是：声明不了身份的 adapter 享受不到这道闸门。
    ///
    /// ⚠️ 它必须是**当前凭据算出来的**，不能是配置里写死的常量：
    /// 写死的值在换账号之后不会变，闸门就形同虚设。
    fn identity(&self) -> Option<String> {
        None
    }

    /// 现在能不能干活。**不返回 `Result`**：未就绪是状态，不是失败。
    fn status(&mut self) -> AdapterStatus;

    /// 从 `cursor` 之后拉一批。
    ///
    /// ## 失败必须是 `Err`
    ///
    /// 不能返回 `Ok(空 items)` 表示「拉了但上游坏了」—— 那和「上游说没新消息」
    /// 在库和日志里完全同形，而这两件事的处理方式相反（一个要报警，一个什么都不做）。
    ///
    /// ## `cursor` 永远是 `initial()` 起步
    ///
    /// 第一次调用拿到的是空游标，不是 `Option::None`。
    /// 「从没成功拉过」和「拉过但上游说从空开始」的区别留在库里（`cursor IS NULL`），
    /// 对 adapter 没有意义 —— 两者行为一样。
    ///
    /// ## 返回的条数有上限
    ///
    /// 上游可能一次给一万条。adapter 负责截断并如实给 `next_cursor`
    /// （给的是**这一批末尾**的位置，不是上游最新位置）——
    /// 否则截断就等于丢信。上限值由 adapter 自己定，契约不管。
    fn poll(&mut self, cursor: &Cursor) -> Result<PollBatch, AdapterError>;

    /// 把一条交给外部世界。
    ///
    /// ⚠️ 两条实现方义务：按 `item.message_id` 幂等（重投不重发）、
    /// `status().ready == false` 时自己拒（返回 `Err(NotReady)`）。
    fn send(&mut self, item: &OutboundItem) -> Result<SendReceipt, AdapterError>;
}
