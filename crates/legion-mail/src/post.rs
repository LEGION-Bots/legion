//! **落信** —— 一件事（串）、一封信（正文）、N 个收件人、M 个附件，**一个事务**。
//!
//! ## 一次 `post` 干四件事（要么全成，要么全不成）
//!
//! ```text
//! ① 幂等：这个外部消息我是不是已经收过了
//! ② 归串：这封信属于哪件事（新开还是并进已有的串）
//! ③ 落信：正文 + 收件人（各自带 role）+ 附件
//! ④ 结账：串的 last_at / msg_count
//! ```
//!
//! ⚠️ **必须一个事务**：② 建的串如果 ③ 失败，会留下一个空串；
//! 而空串会让下一次同一件事的信「并进一个什么都没有的串」，看起来正常，其实断了。
//!
//! ## 归串判据（只有三条，按优先级）
//!
//! | 序 | 依据 | 适用 | 依据在哪 |
//! |---|---|---|---|
//! | 1 | `external_key` | 外部源（`gitea:issue:817` / `imap:<msgid>`） | 源头自己就有稳定 id |
//! | 2 | `in_reply_to` | 内部消息的回信 | 我们有父信的 id |
//! | 3 | 都没有 | 全新的对话 | 无依据 ⇒ 新开 |
//!
//! ### ⚠️ 故意不加第 4 条：「同 subject 并成一条串」
//!
//! email 客户端靠 subject 归并，是因为它**手上只有 subject**（Message-ID 常丢）。
//! 我们有不丢的 `external_key` / `in_reply_to`，**没有理由退回猜**。
//!
//! 猜的代价是安静的：两个不同的人各发一句「我觉得可以」，被并成一条串，
//! 界面上看不出错，只在人回头找的时候才发现串里混了别人的事。
//! `same_subject_stays_in_separate_threads` 这条测试钉住这里。
//!
//! ### ⚠️ `in_reply_to` 指向不存在的信 ⇒ **报错**，不静默新开串
//!
//! 「串断了」必须有人知道。静默新开一个串，症状就是「回信跑到另一个对话里去了」，
//! 而这件事不会以任何形式报警。
//! 给 adapter 的处理空间是：它可以先落父信，或者显式传 `external_key` 走判据 1。

use std::collections::HashSet;

use legion_core::db::{Db, DbError};
use rusqlite::{params, Connection, OptionalExtension};

use crate::address::{Address, Channel};
use crate::id::{new_id, now};

// ─────────────────────── 取值小枚举 ───────────────────────

/// 入站 / 出站。
///
/// ⚠️ **不能从 `from_addr` 推**：`ci@gitea.local` 看着像本机地址，
/// 实际是 adapter 入站的。只有 adapter 知道这批字节是「别人发给我的」还是
/// 「我替 agent 发出去的」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
}

impl Direction {
    pub fn as_str(&self) -> &'static str {
        match self {
            Direction::In => "in",
            Direction::Out => "out",
        }
    }
}

/// 正文存哪 —— 判据是**源头有没有一个比我们活得久的箱子**。
///
/// | 值 | 含义 | 谁是这样 |
/// |---|---|---|
/// | `Inline` | 正文在我们库里 | 内部消息 / 微信 / **所有出站** |
/// | `Ref` | 只存指针，源头还有 | IMAP / Gitea issue |
/// | `Gone` | 曾经有过，现在已经取不到了 | 上面的 ref 失效之后 |
///
/// ⚠️ `Ref` 和 `Gone` 必须分开：混成一个 NULL，就永远分不清
/// 「这功能退化了」还是「本来就该这样」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyStorage {
    Inline,
    Ref,
    Gone,
}

impl BodyStorage {
    pub fn as_str(&self) -> &'static str {
        match self {
            BodyStorage::Inline => "inline",
            BodyStorage::Ref => "ref",
            BodyStorage::Gone => "gone",
        }
    }
}

/// 收件人在**这封信里**的身份。
///
/// ⚠️ `Bcc` 存在这里而不是 `mail_message` 的字段上 —— 存成字段的话，
/// 三个人一查这封信都会看到「bcc = 阿德」，密送当场穿帮。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    To,
    Cc,
    Bcc,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::To => "to",
            Role::Cc => "cc",
            Role::Bcc => "bcc",
        }
    }
}

// ⭐ 2026-12-03（#1032）：这里**曾经**有一个 `Disposition` 枚举
// （`Reply` / `Ack` / `Over` / `Out`）和 `mail_message.disposition` 列。
//
// 它是「无线电原语搬到字段上」那个想法的产物：一封信自己声明「我要不要求回答」，
// 邮局按它决定叫不叫人。那个规则在 #1031 已经被判定为**错的** ——
// 要不要唤醒是邮局的事，不是信里一个字段说了算（`wakes_recipient()` 已删）。
//
// 砍掉投递作用之后，它只剩 `closes_thread()`（`Out` 关串）这一个行为，
// 而那个行为**没有任何闸门**：只是往 `mail_thread.state` 写一个状态位、
// 在回执里回一句提示，下一封信照样能落进已关的串，只是被标出来。
// 真实库里 `landed_in_closed_thread` 的发生次数是 **0** —— 关了串从来没有人再进来过。
//
// 所以它被完整删掉了（枚举 / 入参 / 三列 / 回执字段），连同整块推导逻辑。
// 防回声震荡现在靠两件**真的在起作用**的东西：`hop` 硬门 + `expects_reply` 语义约定。
//
// ⚠️ 别把它加回来。留着「字段还在、判断已砍」比删干净更贵：
//    下一个读到它的人会把投递规则找回来（我自己就犯过这个错）。

// ─────────────────────── 输入 ───────────────────────

/// 一个收件人。
#[derive(Debug, Clone)]
pub struct NewRecipient {
    pub addr: Address,
    pub role: Role,
}

impl NewRecipient {
    pub fn to(addr: Address) -> Self {
        Self {
            addr,
            role: Role::To,
        }
    }
    pub fn cc(addr: Address) -> Self {
        Self {
            addr,
            role: Role::Cc,
        }
    }
    pub fn bcc(addr: Address) -> Self {
        Self {
            addr,
            role: Role::Bcc,
        }
    }
}

/// 附件的四种存法。
///
/// 判据跟正文同源，但**下沉到附件粒度**：一封信可以正文存指针、附件存字节
/// （微信图片过期就永久没了，必须存；邮件 MIME 可重拉，不存）。
#[derive(Debug, Clone)]
pub enum AttachStorage {
    /// 源头还在，只记 uri。邮局**从不主动下载**（不在投递路径上做 I/O）
    Ref { uri: String },
    /// 我们自己存了字节（落盘路径）
    Blob { path: String, size: i64 },
    /// 小件直接进库
    Inline { data: Vec<u8> },
    /// 曾经有、已经没了
    Gone,
    /// 上游给了引用，但字节没拿到（过期 / 超限 / 上游拒 / 解密失败 …）——
    /// #1336 §六④：**「引用了但拿不到」和「根本没有附件」不能长得一样**。
    ///
    /// · `reason` 只说为什么（如 `too_large(26214400)`）
    /// · `upstream` 是上游给的可重放引用**原样**（键值对，adapter 原样搬、不解释）
    ///
    /// ⚠️ 这一格**不许**带 `path` —— 「库里有、盘上没有」比「没附件」更难查（§五.4）。
    Unavailable {
        reason: String,
        upstream: std::collections::BTreeMap<String, String>,
    },
}

impl AttachStorage {
    pub fn as_str(&self) -> &'static str {
        match self {
            AttachStorage::Ref { .. } => "ref",
            AttachStorage::Blob { .. } => "blob",
            AttachStorage::Inline { .. } => "inline",
            AttachStorage::Gone => "gone",
            AttachStorage::Unavailable { .. } => "unavailable",
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewAttachment {
    pub filename: Option<String>,
    /// 空 = `application/octet-stream`
    pub mime: Option<String>,
    pub storage: AttachStorage,
}

/// 这一跳的**上限**：允许几跳 agent → agent。
///
/// ⚠️ 数的是**跳**，不是**串**。`16` 意味着：人（或外部来信）起头之后，
/// agent 之间最多再走十六跳。跟 #817 §2.6 原来「上限 3 个 thread」**不是同一个基数** ——
/// 这是换了口径，不是调了阈值。
///
/// # ⚠️ 一跳 = 一封信，一个来回 = 两跳
///
/// 链根（`Fresh` / `External`）是 `0`，之后每叫醒一次就 +1。所以 `16` 允许
/// **16 封** agent 之间的信 = **8 个来回**，第 17 封被拒。别把 `16` 读成「十六个来回」，
/// 两个口径差一倍（跟 `HOP_MAX` 数「跳」不数「串」是同一个坑）。
///
/// # 为什么从 3 放宽到 16
///
/// 3 只够两个来回（确认 + 更正 + 收尾就到底了），前后端联调这类讨论（提接口 → 实现 →
/// 报错 → 修 → 再报 → 验收 → 收口）必然撞墙。
/// 硬闸本身留着 —— 它挡的是**回环**（A↔B 无新事实地互相回声），不是挡深入讨论；
/// 而「机器判不了这封有没有新事实」这个问题没有变，所以是一步步放宽、观察
/// 大家有没有主动收口的能力，而不是一次性摘掉。观察口径见 `REJECT_HOP_EXCEEDED`
/// 在 `mail_rejected` 里留下的记录。
pub const HOP_MAX: i64 = 16;

/// 写这封信的那一轮是**怎么起的**。
///
/// # ⚠️ 必填、无 `Default`、不是 `Option`
///
/// 少写一个变体是**编译错误**。做成 `Option` + 缺省的话，任何新调用点漏传
/// 都会静默变成 `hop = 0`（= 链根 = 最小值）—— 闸门从此对那条链不生效，
/// 而且什么都不响。这跟 `expects_reply` 必填是同一个理由（见 `schema::V3`）。
///
/// # 三态各是什么
///
/// | 变体 | 谁写 | hop |
/// |---|---|---|
/// | `Fresh` | 人说话了 / 引擎的其他注入（记忆提炼完成、abort 告知）| `0` |
/// | `Woken` | 泵叫醒的那一轮 —— 带上这一跳读的那批信 | `1 + max(它们的 hop)` |
/// | `External` | adapter 从外面收进来的信（gitea / imap）| `0` |
///
/// # ⚠️ `Fresh` 不是「不知道」
///
/// `TurnOriginRuntime::current()` 返回 `None`（hook 没装 / 没有轮在跑）
/// **不能**当成 `Fresh` 传进来 —— 那是把「不知道」写成「没有」。
/// 装配没接上时怎么处置是**接线层**的决定（`mail_tool` 那边会明说），
/// 不是这个类型的缺省值。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PostOrigin {
    /// 这一轮是人（或引擎的其他注入）起的 ⇒ 链根。
    Fresh,
    /// 泵叫醒的：这是下一跳，深度从这几封信里取。
    Woken {
        /// 这一跳读的那几封信（`DeliveryPack::message_ids()`）。
        message_ids: Vec<String>,
    },
    /// adapter 收进来的外部信 ⇒ 链根。
    External,
}

/// 一封待落的信。
#[derive(Debug, Clone)]
pub struct NewMessage {
    /// 这封信属于哪个通道（`legion` / `weixin` / …）。
    /// ⚠️ 由 adapter 显式给，不从 `from` 推 —— 见 [`Direction`] 的注释。
    pub channel: Channel,
    pub direction: Direction,
    pub from: Address,
    pub from_name: Option<String>,
    pub reply_to: Option<Address>,
    /// 原始 subject（`subject_norm` 由这里算出，见 [`NewMessage::subject_norm`]）
    pub subject: String,

    pub body_text: Option<String>,
    pub body_html: Option<String>,
    /// 指针：`imap:<uid>` / `gitea:<url>` / `weixin:<msg_id>`
    pub body_ref: Option<String>,
    pub body_storage: BodyStorage,

    /// adapter 侧稳定 id —— **幂等靠它**
    pub external_id: Option<String>,
    /// 串的稳定键（`gitea:issue:817`）—— **归串判据 1**
    pub external_key: Option<String>,
    /// 父信的 `mail_message.id` —— **归串判据 2**
    pub in_reply_to: Option<String>,

    /// 引用的其它信（JSON 数组存）
    pub refs: Vec<String>,

    /// ⭐ 发信人的**声明**：「我希望你回信」。
    ///
    /// # 它是防回声震荡的两个真控制点之一
    ///
    /// | | `hop` 硬门 | `expects_reply` |
    /// |---|---|---|
    /// | 管什么 | 链有多深 | 这一封欠不欠回 |
    /// | 撞上会怎样 | **整封拒发**（`HopExceeded`）+ 留痕 | 不拒，只是收件人不回 |
    /// | 谁在看 | 邮局 | **收件人** |
    ///
    /// 当年第三个候选控制点 `disposition`（声明「要不要叫醒」）已在 #1032 删掉：
    /// 要不要唤醒是邮局的决定，所有信都叫醒，这件事不由信里一个字段说了算。
    /// 见文件上方那段交代。
    ///
    /// # 为什么是 `bool` 不是 `Option<bool>`
    ///
    /// 调用点**必须表态**。写成 `Option` 会引诱人写 `None`，把缺省从后门放回来；
    /// 而这个字段缺省的失败模式（没人回、谁都看不见）比多填一个字段贵得多。
    /// 库层的 `DEFAULT 0` 是 SQLite 的技术需要（见 `schema::V3`），**不是 API 契约**。
    ///
    /// ⚠️ adapter 收外部邮件填 `false`：外部发信人**没通过这个协议声明过**，
    /// 我们不替他声明。
    /// # 为什么是 `bool` 不是 `Option<bool>`
    ///
    /// 调用点**必须表态**。写成 `Option` 会引诱人写 `None`，把缺省从后门放回来；
    /// 而这个字段缺省的失败模式（没人回、谁都看不见）比多填一个字段贵得多。
    /// 库层的 `DEFAULT 0` 是 SQLite 的技术需要（见 `schema::V3`），**不是 API 契约**。
    ///
    /// ⚠️ adapter 收外部邮件填 `false`：外部发信人**没通过这个协议声明过**，
    /// 我们不替他声明。
    pub expects_reply: bool,
    /// ⭐ 这一轮是怎么起的 —— 决定这封信的 `hop`（链的深度）。
    ///
    /// ⚠️ **必填，没有缺省**。见 [`PostOrigin`]。
    pub origin: PostOrigin,

    /// adapter 私货的逃生舱。⚠️ 只有一种源才有的东西才准放这里
    pub headers: serde_json::Value,

    pub recipients: Vec<NewRecipient>,
    pub attachments: Vec<NewAttachment>,
}

impl NewMessage {
    /// 内部消息（`legion` 通道）的最小构造：入站、正文在库内。
    pub fn internal_in(channel: Channel, from: Address, subject: impl Into<String>) -> Self {
        Self {
            channel,
            direction: Direction::In,
            from,
            from_name: None,
            reply_to: None,
            subject: subject.into(),
            body_text: None,
            body_html: None,
            body_ref: None,
            body_storage: BodyStorage::Inline,
            external_id: None,
            external_key: None,
            in_reply_to: None,
            // ⚠️ adapter 从外部收的信：那边的发信人没走过这个协议，
            //    没声明过「要人回」。替他声称 1 会让收件人真的去回一封。
            expects_reply: false,
            // ⚠️ 这个构造器造的是**入站**信（外部来的）⇒ 链根。
            //    造出站信的调用点必须显式改成 `Fresh` / `Woken` ——
            //    构造器替不了那个决定（`mail_tool::send_msg` 就是这么改的）。
            origin: PostOrigin::External,
            refs: Vec::new(),
            headers: serde_json::json!({}),
            recipients: Vec::new(),
            attachments: Vec::new(),
        }
    }

    /// 归一化后的 subject —— **只给展示和搜索用，不参与归串**（见模块文档）。
    pub fn subject_norm(&self) -> String {
        self.subject.trim().to_lowercase()
    }

    /// 正文的字节数（不信任调用方给的数字，自己算）。
    ///
    /// ⚠️ 只算正文，不算附件 —— 附件大小在 `mail_attachment.size_bytes` 上，
    /// 那边有硬配额要管。混在一起会让「这封信多大」和「库要炸了没」分不开。
    pub fn body_size(&self) -> i64 {
        self.body_text.as_ref().map(|s| s.len()).unwrap_or(0) as i64
            + self.body_html.as_ref().map(|s| s.len()).unwrap_or(0) as i64
    }

    /// 落库前的闸门。
    ///
    /// 为什么不写成 SQL 的 `CHECK`：schema v1 已经提交了，
    /// 改已提交的迁移等于让跑过 v1 的库和没跑过的库长得不一样。
    /// 而且这些是**跨列**的约束（「是 ref 就必须有指针」），
    /// 报错信息在这里能说人话，在 SQLite 里只能说 `CHECK constraint failed`。
    pub fn validate(&self) -> Result<(), PostError> {
        match self.body_storage {
            BodyStorage::Inline => {
                if self.body_text.is_none() && self.body_html.is_none() {
                    return Err(PostError::InlineWithoutBody);
                }
                if self.body_ref.is_some() {
                    return Err(PostError::InlineWithRef);
                }
            }
            BodyStorage::Ref => {
                if self.body_ref.is_none() {
                    return Err(PostError::RefWithoutPointer);
                }
                // 既有指针又有正文 ⇒ 到底是哪个？这种「两个真相」迟早漂
                if self.body_text.is_some() || self.body_html.is_some() {
                    return Err(PostError::RefWithBody);
                }
            }
            BodyStorage::Gone => {
                if self.body_text.is_some() || self.body_html.is_some() || self.body_ref.is_some() {
                    return Err(PostError::GoneWithContent);
                }
            }
        }

        // ⭐ 出站我们自己就是源头：SMTP 发出去之后手里这份是唯一一份。
        //    走 ref 等于「发完就把唯一一份交给源头」，而源头不会替我们留着。
        if self.direction == Direction::Out && self.body_storage != BodyStorage::Inline {
            return Err(PostError::OutboundMustBeInline);
        }

        if self.recipients.is_empty() {
            return Err(PostError::NoRecipient);
        }

        // ⚠️ 按 `key()` 去重，不是按原文比较 ——
        //    `Xuan@weixin.local` 和 `xuan@weixin.local` 是同一个人。
        let mut seen: HashSet<String> = HashSet::new();
        for r in &self.recipients {
            if !seen.insert(r.addr.key()) {
                return Err(PostError::DuplicateRecipient(r.addr.key()));
            }
        }

        Ok(())
    }
}

// ─────────────────────── 输出 ───────────────────────

/// 落完信的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostOutcome {
    pub message_id: String,
    pub thread_id: String,
    /// `false` = 幂等命中（这封信之前就收过了，本次没有新行）
    pub inserted: bool,
    /// 本次是否新开了一条串
    pub thread_created: bool,
    /// 最终落库的「发信人要不要求回信」—— 幂等命中时是**库里那条原值**，
    /// 不是本次调用传进来的（同一封信不能因为重发的参数不同就变卦）。
    pub expects_reply: bool,
    /// ⭐ 这封信的**跳深度**（`0` = 链根）。落库的值，幂等命中时是库里那条原值。
    pub hop: i64,
    /// 这一封**正好踩在上限上** —— 发出去了，但下一跳就会被拒。
    ///
    /// ⚠️ 它是「看得见的返回位」而不是一条只活在文档里的约定：
    ///
    /// 为什么需要它：`hop == HOP_MAX` 的信**能发**，发信人却不知道
    /// 「这是最后一封」—— 等他回了、要再补一句，才发现发不出去（整封不落库）。
    /// 真实事故里最有价值的那封正好是最后一封（#1091 第三节第 3 条）。
    pub at_hop_limit: bool,
}

// ─────────────────────── 错误 ───────────────────────

#[derive(Debug)]
pub enum PostError {
    /// `inline` 但既没有 text 也没有 html
    InlineWithoutBody,
    /// `inline` 却还带了指针
    InlineWithRef,
    /// `ref` 却没有指针
    RefWithoutPointer,
    /// `ref` 却还带了正文
    RefWithBody,
    /// `gone` 却还有正文或指针
    GoneWithContent,
    /// 出站必须 `inline`
    OutboundMustBeInline,
    /// 一封信一个收件人都没有（`bcc` 也算收件人）
    NoRecipient,
    /// 同一个收件人出现两次（按规范化后的地址比较）
    DuplicateRecipient(String),
    /// `in_reply_to` 指向一封不存在的信 —— 串断了，必须有人知道
    UnknownParent(String),
    /// 这一跳超过上限 ⇒ **拒发**。
    ///
    /// ⚠️ 不是不叫醒、不是降级：是这封信根本落不进去。
    /// 只写日志等于让发信人以为发出去了。
    ///
    /// ⚠️ `Display` 里**不许替发信人判「为什么被拒」**。
    /// 真环境里踩过：被拒的原因不一定是「再往下就是互回」——
    /// 也可能是「有一句实况非说不可，但链已经深到发不出去」。
    /// 文案只要报数（第几跳 / 上限几）、状态（整封没落库）、出路（换起点），
    /// 别加一句「这不是写错了，是因为……」把自己的猜测当事实说出去。
    HopExceeded {
        hop: i64,
        max: i64,
    },
    Db(DbError),
}

impl std::fmt::Display for PostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PostError::InlineWithoutBody => {
                write!(f, "正文标记为 inline，但既没有 text 也没有 html")
            }
            PostError::InlineWithRef => {
                write!(f, "正文标记为 inline，却还带了 ref 指针 —— 两个真相")
            }
            PostError::RefWithoutPointer => write!(f, "正文标记为 ref，但没有指针"),
            PostError::RefWithBody => {
                write!(f, "正文标记为 ref，却还带了正文 —— 到底以哪个为准")
            }
            PostError::GoneWithContent => {
                write!(f, "正文标记为 gone，却还有正文或指针 —— 那就不该叫 gone")
            }
            PostError::OutboundMustBeInline => write!(
                f,
                "出站消息必须 inline 存正文：发出去之后手里这份是唯一一份，源头不会替我们留"
            ),
            PostError::NoRecipient => write!(f, "一封信一个收件人都没有"),
            PostError::DuplicateRecipient(k) => write!(f, "收件人重复：{k}"),
            PostError::UnknownParent(id) => write!(
                f,
                "in_reply_to 指向一封不存在的信（{id}）；\
                 串断了必须报出来，不能静默新开一条串"
            ),
            PostError::HopExceeded { hop, max } => write!(
                f,
                "别重试 —— 这一封是第 {hop} 跳，超过上限 {max}，整封没落库，谁也不会收到。\
                 这一跳是从**这一轮怎么起的**算出来的，跟 in_reply_to 挂哪封无关：\
                 换一封浅父信换不掉它。要接着往下说，只能换一个新起点\
                 （人直接叫你 / 外部事件进来 = fresh = hop 0）。"
            ),
            PostError::Db(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PostError {}

impl From<DbError> for PostError {
    fn from(e: DbError) -> Self {
        PostError::Db(e)
    }
}

// `post_tx` 里直接操作事务（`rusqlite::Error`），不经过 `Db` 那一层，
// 所以这条也要有 —— 否则每个 `?` 都要手写一次 `.map_err()`。
impl From<rusqlite::Error> for PostError {
    fn from(e: rusqlite::Error) -> Self {
        PostError::Db(DbError::from(e))
    }
}

// ─────────────────────── 落信 ───────────────────────

/// 这个收件人的**原文形态** —— 就是最后交给适配器的那一个串。
///
/// ## 两个来源，优先顺序有讲究
///
/// 1. 库里**已经记过**同一个 `key()` 的原文 ⇒ 沿用
/// 2. 否则用这次给的串（`Display` 原样；入站适配器给的就是上游原文）
///
/// 为什么 1 排在 2 前面：agent 回信时 `to=` 往往是从 `inbox` 里抄下来的，
/// 那里是 `key()` 的形态（小写）。只看本次入参的话，回信那一行会把原文
/// 覆盖成小写，症状是「入站那一次对、回信那次错」—— 比全错更难查。
///
/// 这不影响 email：那个域大小写本来就该归一，沿用哪个都是同一个地址。
///
/// ⚠️ 读的是**已提交**的行。同一批里先落的那一行读不到（事务里逐条 execute，
/// 能读到 —— 但循环内 `seen` 已经去重了，同一个 key 一批只出现一次）。
fn known_raw_for(tx: &Connection, addr: &Address) -> rusqlite::Result<String> {
    let key = addr.key();
    // ── 来源 1：这个人是某封信的**收件人**，那一行已经有原文 ──
    //
    //    ⚠️ `addr_raw <> addr` 这个条件**不能省**（v9 修的，真机撞出来的）。
    //    `addr_raw IS NOT NULL` 只说明「这一列有值」，不说明「值里有原文」：
    //    v7 那个包落下的行，`addr_raw` 抄的就是 `key()`，非 NULL 但等于 `addr`。
    //    真机上那个人恰好有一行这种脏数据（早于 v8、早于本列有正确值的任何行），
    //    于是这里命中它、直接 return 小写 —— **永远走不到下面的来源 2**，
    //    症状就是「v8 明明写了 `from_raw`，`addr_raw` 却还是小写」。
    //
    //    原文恰好等于 `key()`（email、或本来就全小写的 openid）⇒ 这一列不携带
    //    额外信息 ⇒ 当作没有，回落到别处，结果与直接用它完全一致。所以排掉
    //    它是无损的；反之留着它会**冒充**一份原文，把真原文挡在后面。
    let from_recipient: Option<String> = tx
        .query_row(
            "SELECT addr_raw FROM mail_recipient
              WHERE addr = ?1 AND addr_raw IS NOT NULL AND addr_raw <> addr
              ORDER BY rowid LIMIT 1",
            params![key],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(raw) = from_recipient {
        return Ok(raw);
    }

    // ── 来源 2：这个人是某封信的**发件人**，`from_raw` 里存着原文 ──
    //
    //    ⚠️ v7 漏的正是这条。入站信的微信地址**永远不会出现在收件人行里**
    //    （那封信的收件人是 `xiaoyue@legion.local`），它只作为发件人存在。
    //    没有这一条，`addr_raw` 就只能回落到本次入参（agent 从 inbox 抄的
    //    大小写），等于白加一列（见 `schema::V8`）。
    let from_message: Option<String> = tx
        .query_row(
            "SELECT from_raw FROM mail_message
              WHERE from_addr = ?1 AND from_raw IS NOT NULL
              ORDER BY rowid LIMIT 1",
            params![key],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(raw) = from_message {
        return Ok(raw);
    }

    // ── 都没有：用这次给的串（`Display` 原样；若调用方从 inbox 抄的就只有小写）──
    Ok(addr.to_string())
}

/// 这一跳的深度：链根 `0`，被叫醒的 = `1 + max(这一批各封信的 hop)`。
///
/// # 为什么是 `max`，不是逐条配对
///
/// 一批里可能混了两个不同发件人、不同深度的信。取最大值是**保守方向**：
/// 多算会误停（看得见，人会问「这不该停」），少算才是漏（闸门永不触发，看不见）。
/// 逐条配对还要求知道「回的是哪一封」，而一批投递不带这个信息。
///
/// # 为什么在事务里算
///
/// 要读父信们的 hop。同一个 `tx` 里读到的才是已提交的值 —— 不在事务里算，
/// 可能读到一半被别的写入改了。
fn hop_of(tx: &Connection, origin: &PostOrigin) -> Result<i64, PostError> {
    let ids = match origin {
        // 链根：人起的那一跳 / 外部来信
        PostOrigin::Fresh | PostOrigin::External => return Ok(0),
        PostOrigin::Woken { message_ids } => message_ids,
    };
    if ids.is_empty() {
        // 空批次：没有父信可读。按「被叫醒就是跳了一步」算 1 —— 又是保守方向
        // （算 0 会把这一跳洗成链根，那个方向的错看不见）。
        return Ok(1);
    }
    // ⚠️ 逐条拼占位符，不用固定个数的 SQL：这批有几封信是运行时才知道的。
    let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!("SELECT MAX(hop) FROM mail_message WHERE id IN ({placeholders})");
    let max_hop: Option<i64> =
        tx.query_row(&sql, rusqlite::params_from_iter(ids.iter()), |r| r.get(0))?;
    // 父信一封都查不到（被删了 / id 写错）⇒ `1 + 0 = 1`，不是 0：
    // 链确实往下走了一跳，只是父信的深度不可考。
    Ok(1 + max_hop.unwrap_or(0))
}

/// 被拒信在 `mail_rejected.reason` 里的取值。
///
/// ⚠️ 用常量而不是字面量：写的人（`post`）和读的人（`read::rejected`、工具层）
/// 必须是同一个串。两处各写一遍迟早漂，而漂了是**静默的**：写入成功、查询 0 行，
/// 而「0 行」跟「从来没有被拒过」在返回值上长得一模一样。
pub const REJECT_HOP_EXCEEDED: &str = "hop_exceeded";

/// 拒发之后留一条痕（`schema::V10`）。
///
/// # 为什么返回 `()` 而不是 `Result`
///
/// 调用点必须原样返回 `PostError::HopExceeded`。要是把留痕的 `Err` 抛上去，
/// 「这封信超过上限发不出去」就会变成「库出错了」—— 信照样没发出去，
/// 而错误信息指向了一个错的地方。那是比不记更坏的失败。
///
/// # 但也不能默默吞
///
/// 记不住就打 `warn`：这一封除了审计流水之外就无处可查了，排障时得看得见。
fn record_rejected(conn: &Connection, msg: &NewMessage, hop: i64, ts: &str) {
    // 收件人存成 `[{"addr":"a@b","role":"to"}, …]` —— 跟 `mail_recipient` 的
    // `(addr, role)` 两列同形，要重发时能照着拼回参数。
    //
    // ⚠️ 用 `key()` 不用 `to_string()`：`key()` 是库内口径（小写归一），
    //    `to_string()` 是给人看的口径。要拼回 `send_msg(to=…)` 用哪一个都能解析，
    //    但跟 `mail_recipient.addr` 对齐才能事后 join 得上。
    let recipients = serde_json::Value::Array(
        msg.recipients
            .iter()
            .map(|r| serde_json::json!({ "addr": r.addr.key(), "role": r.role.as_str() }))
            .collect(),
    )
    .to_string();

    if let Err(e) = conn.execute(
        "INSERT INTO mail_rejected
           (id, from_addr, recipients, subject, body_text, hop, max_hop, reason, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            new_id("r_"),
            msg.from.key(),
            recipients,
            msg.subject,
            msg.body_text,
            hop,
            HOP_MAX,
            REJECT_HOP_EXCEEDED,
            ts,
        ],
    ) {
        tracing::warn!(
            from = %msg.from,
            hop,
            error = %e,
            "被拒的信没能留下痕迹 —— 信仍然没发出去（HopExceeded 照常返回），\
             但这一封的内容除审计流水之外无处可查"
        );
    }
}

/// 落一封信。**幂等**：同一个 `(channel, external_id)` 重复调用只会有一行。
///
/// 返回 `inserted: false` 表示「这封信之前就收过了」——
/// ⚠️ 这**不是错误**：泵重启重拉同一条消息是正常工作流。
/// 报错会逼调用方去区分「重复」和「失败」，而对投递来说这两者是同一件事：
/// 库里已经有这封信了，接着往下投就行。
pub fn post(db: &Db, msg: NewMessage) -> Result<PostOutcome, PostError> {
    msg.validate()?;
    // ⚠️ 两层 Result：外层 DbError 从这里冒泡（拿连接的失败不是业务错误），
    //    内层 PostError 才是「这封信有问题」。
    db.with(|c| Ok(post_tx(c, &msg)))?
}

fn post_tx(conn: &Connection, msg: &NewMessage) -> Result<PostOutcome, PostError> {
    let tx = conn.unchecked_transaction()?;
    let ts = now();

    // ① 幂等：查一下这个外部消息在不在
    if let Some(ext) = msg.external_id.as_deref() {
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM mail_message WHERE channel = ?1 AND external_id = ?2",
                params![msg.channel.as_str(), ext],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = existing {
            // 幂等命中：把库里那封信的实际情况报回去，**不重新推导** ——
            // 推导用的是「这一次」的输入，而事实在库里。两套结果迟早漂。
            let (thread_id, expects_reply, hop): (String, bool, i64) = tx.query_row(
                "SELECT thread_id, expects_reply, hop FROM mail_message WHERE id = ?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let outcome = PostOutcome {
                message_id: id,
                thread_id,
                inserted: false,
                thread_created: false,
                expects_reply,
                // ⚠️ 幂等命中要报**库里那条原值**的跳深度倒推出来的事实，
                //    不是「本次调用本来会算出多少」—— 同一封信不能因为重发就变脸。
                at_hop_limit: hop >= HOP_MAX,
                hop,
            };
            tx.rollback()?;
            return Ok(outcome);
        }
    }

    // ①.5 这一跳有多深 —— 在同一个事务里算（读父信 hop 必须是已提交的值）
    //
    // ⚠️ 放在归串**之前**：到顶时直接拒，不留下一条空 thread 行
    let hop = hop_of(&tx, &msg.origin)?;
    if hop > HOP_MAX {
        tx.rollback()?;
        // 留痕（#1091）：整封不落库是对的，但「发不出去」不能只活在那一次返回值里。
        // ⚠️ 必须在 rollback **之后** —— 在事务里写的会被这次 rollback 一并撒销。
        record_rejected(conn, msg, hop, &ts);
        return Err(PostError::HopExceeded { hop, max: HOP_MAX });
    }

    // ② 归串
    let (thread_id, thread_created) = resolve_thread(&tx, msg, &ts)?;

    // ②.5 串现在还开着吗（新开的串必然是 open）    // ③ 落信
    let message_id = new_id("m_");
    tx.execute(
        "INSERT INTO mail_message
           (id, thread_id, channel, external_id, from_addr, from_name, reply_to, subject,
            body_text, body_html, body_ref, body_storage, direction, in_reply_to,
            refs, headers, size_bytes, expects_reply, hop, created_at, from_raw)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
        params![
            message_id,
            thread_id,
            msg.channel.as_str(),
            msg.external_id,
            msg.from.key(),
            msg.from_name,
            msg.reply_to.as_ref().map(|a| a.key()),
            msg.subject,
            msg.body_text,
            msg.body_html,
            msg.body_ref,
            msg.body_storage.as_str(),
            msg.direction.as_str(),
            msg.in_reply_to,
            serde_json::to_string(&msg.refs).unwrap_or_else(|_| "[]".to_string()),
            serde_json::to_string(&msg.headers).unwrap_or_else(|_| "{}".to_string()),
            msg.body_size(),
            // ⚠️ 这个值**不影响投递** —— 它只是给收件人看的一句话。
            //    写成「没有它就不投」就是把声明当成了规则。
            msg.expects_reply as i64,
            // ⭐ 这一跳的深度。落库那一刻定下来，之后不变（不回溯，见 `schema::V4`）
            hop,
            ts,
            // ⭐ v8：发件人的**原文**。这是原文第一次不随进程重启消失的落点。
            //    `from_addr` 永远是 `key()`（小写）；出站时按 `key()` 把本列找回来。
            msg.from.to_string(),
        ],
    )?;

    for r in &msg.recipients {
        // ⭐ v7：**发出去的时候用原文**。`addr` 永远是 `key()`（比较口径，小写），
        //    `addr_raw` 是给适配器看的原文（openid 大小写敏感，见 `schema::V7`）。
        //
        //    ⚠️ 「同一把钥匙的原文已经知道了吗」这一步不能省。agent 回信时
        //    `to=` 往往是从 inbox 里抄下来的 —— 那里已经是 `key()` 的形态（小写）。
        //    如果每一行只看自己那个串，回信就会把原文又覆盖回小写，
        //    这一列就白加了（而且更难查：入站对、回信错）。
        //    所以：这个 key 以前落过原文 ⇒ 沿用那一个。
        let addr_raw = known_raw_for(&tx, &r.addr)?;

        // ⭐⭐ **人的信落库即终态（阶段四）**。
        //
        // 「送达」对两种收件人是两件事：
        //
        // | 收件人 | 送达 = 什么 | 谁干 |
        // |---|---|---|
        // | `agent:x` | 塞进她的轮次 | 泵（`who_has_mail` → `submit` → `mark_delivered`）|
        // | `user` | **落进库**（通知中心查得到就是送达） | 就是这里 |
        //
        // ⚠️ **不这么写会怎样**：收件行默认 `state='queued'` ⇒ `who_has_mail`
        //    把它拎出来 ⇒ 泵当它是一个 agent 去投 ⇒ `agent_id_of` 拿到
        //    `Ok("user")` ⇒ `agents` 表里没有 ⇒ `Err("没有这个 agent：user")`
        //    ⇒ `mark_failed` + 退避 ⇒ **每 60 秒失败一次，永远**。
        //    那不是报错，是「用户的信永远投不出去，日志里看起来只像一封投递失败的信」。
        //
        // ⚠️ 别把 `delivered` 读成「用户已经看过了」—— 它只是「送到了收件箱」。
        //    已读/未读是另一个字段，现在**没有**（见 `Address::is_human` 的注释）。
        let (state, delivered_at): (&str, Option<&str>) = if r.addr.is_human() {
            ("delivered", Some(ts.as_str()))
        } else {
            ("queued", None)
        };

        tx.execute(
            "INSERT INTO mail_recipient (message_id, addr, addr_raw, role, state, delivered_at)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                message_id,
                r.addr.key(),
                addr_raw,
                r.role.as_str(),
                state,
                delivered_at
            ],
        )?;
    }

    for a in &msg.attachments {
        let (uri, blob_path, inline_data, size, reason) = match &a.storage {
            AttachStorage::Ref { uri } => (Some(uri.clone()), None, None, 0i64, None),
            AttachStorage::Blob { path, size } => (None, Some(path.clone()), None, *size, None),
            AttachStorage::Inline { data } => {
                (None, None, Some(data.clone()), data.len() as i64, None)
            }
            AttachStorage::Gone => (None, None, None, 0i64, None),
            AttachStorage::Unavailable { reason, .. } => {
                (None, None, None, 0i64, Some(reason.clone()))
            }
        };
        // `upstream` 落成 JSON 一列 —— 原样搬（键值对不解释）。
        let upstream_refs = match &a.storage {
            AttachStorage::Unavailable { upstream, .. } => {
                Some(serde_json::to_string(upstream).unwrap_or_else(|_| "{}".to_string()))
            }
            _ => None,
        };
        tx.execute(
            "INSERT INTO mail_attachment
               (id, message_id, filename, mime, size_bytes, storage, uri, blob_path, inline_data,
                unavailable_reason, upstream_refs)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                new_id("at_"),
                message_id,
                a.filename,
                a.mime
                    .clone()
                    .unwrap_or_else(|| "application/octet-stream".to_string()),
                size,
                a.storage.as_str(),
                uri,
                blob_path,
                inline_data,
                reason,
                upstream_refs,
            ],
        )?;
    }

    // ④ 结账
    tx.execute(
        "UPDATE mail_thread SET last_at = ?1, msg_count = msg_count + 1 WHERE id = ?2",
        params![ts, thread_id],
    )?;

    tx.commit()?;
    Ok(PostOutcome {
        message_id,
        thread_id,
        inserted: true,
        thread_created,
        expects_reply: msg.expects_reply,
        // 能走到这里 ⇒ `hop <= HOP_MAX`（上面那道闸），所以 `>=` 等价于 `==`。
        // 用 `>=` 是为了万一以后 HOP_MAX 改成 0，这里不会变成恒 false。
        at_hop_limit: hop >= HOP_MAX,
        hop,
    })
}

/// 这封信属于哪条串。见模块文档的三条判据。
fn resolve_thread(
    conn: &Connection,
    msg: &NewMessage,
    ts: &str,
) -> Result<(String, bool), PostError> {
    // 判据 1：外部键
    if let Some(key) = msg.external_key.as_deref() {
        let found: Option<String> = conn
            .query_row(
                "SELECT id FROM mail_thread WHERE channel = ?1 AND external_key = ?2",
                params![msg.channel.as_str(), key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = found {
            return Ok((id, false));
        }
        let id = new_id("th_");
        conn.execute(
            "INSERT INTO mail_thread
               (id, channel, subject_norm, external_key, created_at, last_at, msg_count)
             VALUES (?1,?2,?3,?4,?5,?5,0)",
            params![id, msg.channel.as_str(), msg.subject_norm(), key, ts],
        )?;
        return Ok((id, true));
    }

    // 判据 2：回信 —— 并进父信那条串
    if let Some(parent) = msg.in_reply_to.as_deref() {
        let t: Option<String> = conn
            .query_row(
                "SELECT thread_id FROM mail_message WHERE id = ?1",
                [parent],
                |r| r.get(0),
            )
            .optional()?;
        return match t {
            Some(t) => Ok((t, false)),
            None => Err(PostError::UnknownParent(parent.to_string())),
        };
    }

    // 判据 3：全新的一条串（没有 external_key，所以不参与半唯一索引）
    let id = new_id("th_");
    conn.execute(
        "INSERT INTO mail_thread
           (id, channel, subject_norm, external_key, created_at, last_at, msg_count)
         VALUES (?1,?2,?3,NULL,?4,?4,0)",
        params![id, msg.channel.as_str(), msg.subject_norm(), ts],
    )?;
    Ok((id, true))
}
