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
}

impl AttachStorage {
    pub fn as_str(&self) -> &'static str {
        match self {
            AttachStorage::Ref { .. } => "ref",
            AttachStorage::Blob { .. } => "blob",
            AttachStorage::Inline { .. } => "inline",
            AttachStorage::Gone => "gone",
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
    /// adapter 私货的逃生舱。⚠️ 只有一种源才有的东西才准放这里
    pub headers: serde_json::Value,

    pub recipients: Vec<NewRecipient>,
    pub attachments: Vec<NewAttachment>,
}

impl NewMessage {
    /// 内部消息（`legion-local`）的最小构造：入站、正文在库内。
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
            let thread_id: String = tx.query_row(
                "SELECT thread_id FROM mail_message WHERE id = ?1",
                [&id],
                |r| r.get(0),
            )?;
            let outcome = PostOutcome {
                message_id: id,
                thread_id,
                inserted: false,
                thread_created: false,
            };
            tx.rollback()?;
            return Ok(outcome);
        }
    }

    // ② 归串
    let (thread_id, thread_created) = resolve_thread(&tx, msg, &ts)?;

    // ③ 落信
    let message_id = new_id("m_");
    tx.execute(
        "INSERT INTO mail_message
           (id, thread_id, channel, external_id, from_addr, from_name, reply_to, subject,
            body_text, body_html, body_ref, body_storage, direction, in_reply_to,
            refs, headers, size_bytes, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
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
            ts,
        ],
    )?;

    for r in &msg.recipients {
        tx.execute(
            "INSERT INTO mail_recipient (message_id, addr, role) VALUES (?1,?2,?3)",
            params![message_id, r.addr.key(), r.role.as_str()],
        )?;
    }

    for a in &msg.attachments {
        let (uri, blob_path, inline_data, size) = match &a.storage {
            AttachStorage::Ref { uri } => (Some(uri.clone()), None, None, 0i64),
            AttachStorage::Blob { path, size } => (None, Some(path.clone()), None, *size),
            AttachStorage::Inline { data } => (None, None, Some(data.clone()), data.len() as i64),
            AttachStorage::Gone => (None, None, None, 0i64),
        };
        tx.execute(
            "INSERT INTO mail_attachment
               (id, message_id, filename, mime, size_bytes, storage, uri, blob_path, inline_data)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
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
