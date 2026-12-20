//! **读信** —— 一封信按「谁在看」重算信头。
//!
//! ## 为什么要「重算」，不能直接查出来就给人看
//!
//! `mail_recipient` 一行一个收件人、各自带 `role`（`to` / `cc` / `bcc`）。
//! 这是**存**的形状。但「存进去的」和「读出来的」在 `bcc` 这一列上**不一样** ——
//! 全表只有这一处是这样。
//!
//! 如果原样返回：三个人查同一封信，都看到「bcc = 阿德」，密送当场穿帮。
//!
//! | 谁在看 | `to` | `cc` | `bcc` |
//! |---|---|---|---|
//! | 发件人 | 全 | 全 | **全**（他自己写的，本来就知道） |
//! | `to` 收件人 | 全 | 全 | **空**（连「有 bcc」这件事都不该知道） |
//! | `cc` 收件人 | 全 | 全 | **空** |
//! | `bcc` 收件人 | 全 | 全 | **只有她自己那一行** |
//!
//! 最后一行是标准邮件语义：你被密送了，你收到的信里 `To:` / `Cc:` 是完整的，
//! 你自己不在里面 —— 于是你**知道**自己是被密送的，但你看不到**另外还有谁**也被密送了。
//!
//! 判据一句话：**`bcc` 这一列，对非发件人最多只含 viewer 自己那一行。**
//!
//! ### 这条顺带解决了 reply-all 泄漏
//!
//! 一个 `to` 收件人点「全部回复」，实现自然是「把看得见的 to + cc 抄过来」。
//! 他看得见的 `bcc` 本来是空的 ⇒ **结构上就带不出 bcc**，不需要额外写一道检查。
//!
//! ## ⚠️ 这不是安全边界
//!
//! 同一个 legion 里的 agent 之间不设信任边界。这一层做的是**界面正确性**：
//! 别让人误看见不该看的。防恶意要另想办法（真需要的话）。
//!
//! ## 两种视野，不合并成一个参数
//!
//! | 函数 | 读什么 | 谁用 |
//! |---|---|---|
//! | [`inbox`] | `state = 'delivered'`（已经投给我的） | agent 的 `inbox` 工具 |
//! | [`pending`] | `state = 'queued'`（还在邮局排队的） | 泵（期 1） |
//!
//! 混成一个 `state: All` 参数的话，「这封信为什么我没收到」和
//! 「这封信为什么出现两次」会变得都可能，而且从调用点看不出来是哪边错了。
//! 跟出站那两道闸（授权 vs 可达）是同一个思路：**各自有名字，别共用一个开关。**

use legion_core::db::{Db, DbError};
use rusqlite::{params, Connection, OptionalExtension};

use crate::address::Address;
use crate::post::{BodyStorage, Direction, Role};
use crate::trust::FromTrust;

/// `inbox` 一次最多给多少条。
///
/// ⚠️ 硬顶，不是默认值：agent 一次拉一万条会把 turn 上下文直接撑爆，
/// 而这种事故在调用点看着完全正常（就是一次成功调用）。
pub const MAX_INBOX_LIMIT: usize = 200;

/// `inbox` 不传 limit 时给多少条。
pub const DEFAULT_INBOX_LIMIT: usize = 20;

// ─────────────────────── 我是谁 ───────────────────────

/// viewer 在这封信里的身份。
///
/// ⚠️ 跟 [`Role`] 不是一回事：`Role` 是「收件人在信里的角色」，
/// 这个还要多一个「我是发件人」——发件人**不是收件人**，但她看得到全部 bcc。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mine {
    /// 我是发件人 —— 看得到全部 `bcc`
    Sender,
    /// 我是收件人，这是我的角色
    Recipient(Role),
}

// ─────────────────────── 读出来的信 ───────────────────────

/// 一个附件 —— **不带字节**。
///
/// ⚠️ 读信接口永远不返回 `inline_data`。
/// 一封带 10 MB 附件的信混进 turn 上下文就完了，而它长得就像一次正常调用。
/// 要字节走单独的接口（按需拉），跟「原文在库里，所以敢只发摘要」是同一条判据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleAttachment {
    pub id: String,
    pub filename: Option<String>,
    pub mime: String,
    pub size_bytes: i64,
    /// `ref` / `blob` / `inline` / `gone` —— 原样带出来
    pub storage: String,
    /// `ref` 时源头地址
    pub uri: Option<String>,
    /// `blob` 时**相对附件根**的路径（`<日期>/legion-mail-…`，#1336 §七.5）——
    /// 拼根是读侧（`mail_tool`）的事。⚠️ 不是绝对路径，别直接 `fs::read`。
    pub blob_path: Option<String>,
    /// `unavailable` 时：为什么没拿到（如 `too_large(26214400)`）
    pub unavailable_reason: Option<String>,
    /// `unavailable` 时：上游给的可重放引用原样（JSON 对象串）
    pub upstream_refs: Option<String>,
}

/// 一封信，按 viewer 重算过信头。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleMessage {
    pub id: String,
    pub thread_id: String,
    pub channel: String,
    pub direction: Direction,
    pub from: Address,
    pub from_name: Option<String>,

    /// ⭐ 这个发信人是谁、我信他到哪一步 —— **读取时算**，不是存下来的。
    ///
    /// # ⚠️ 它跟 `from_name` 没有任何关系
    ///
    /// | | 从哪来 | 可信吗 |
    /// |---|---|---|
    /// | `from_name` | 发信人**自称** | **不可信**，只给人看 |
    /// | `from_trust` | 地址域 + 用户登记表 | 这就是判断本身 |
    ///
    /// 所以「自称煊哥的陌生人」会同时是 `from_name = Some("煊哥")`
    /// 和 `from_trust = Unknown` —— 那正是这两个字段该有的样子。
    ///
    /// # ⚠️ 它是「现在」的判断，不是「当时」的判断
    ///
    /// 登记表改了，历史信也跟着改（单一真相，见 [`crate::trust`] 模块文档）。
    /// 将来拿老信的 `Registered` 当「我当时就知道他是谁」的证据是错的。
    pub from_trust: FromTrust,
    pub subject: String,
    pub created_at: String,

    /// 正文三态**原样带出来**。
    ///
    /// ⚠️ `Gone` 和「本来就没正文」必须能分开：混成一个 `None`，
    /// 就永远分不清「这功能退化了」还是「本来就该这样」。
    pub body_storage: BodyStorage,
    pub body_text: Option<String>,
    pub body_html: Option<String>,
    /// `ref` 时指向源头（`imap:<uid>` / `gitea:<url>`）
    pub body_ref: Option<String>,

    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    /// ⚠️ 按 viewer 重算过 —— 见模块文档那张表
    pub bcc: Vec<Address>,

    /// 我在这封信里是谁
    pub mine: Mine,

    /// ⭐ 发信人的**声明**：「我希望你回信」—— **原样转述，不做推导**。
    ///
    /// # ⚠️ 这里曾经写错过两次
    ///
    /// 第一版是 `v.disposition.wakes_recipient()` —— 拿**投递规则**回答**声明**。
    /// `reply` 确实会叫醒，但「叫醒」和「我等你回」是两件事。
    ///
    /// 第二版把它按 `mine` 分三档（`to` 算欠回、`cc`/`bcc` 不算）——
    /// 那是**替发信人做决定**。`cc` 的人看到 `true` 之后回不回，是他的判断；
    /// 渲染层没权先替他算掉。加一层系统裁决，就把元信息变成了规则。
    ///
    /// `expects_reply` 就是答案：一个值，所有人看到一样。
    /// 发信人想让 `cc` 的人也回，就在 `expects_reply: true` 里说 ——
    /// 那是他的声明，不是我们的推导。
    pub expects_reply: bool,

    pub attachments: Vec<VisibleAttachment>,
}

impl VisibleMessage {
    /// 正文可读吗 —— 区分「没有正文」和「正文已经不在了」。
    pub fn body_available(&self) -> bool {
        match self.body_storage {
            BodyStorage::Inline => self.body_text.is_some() || self.body_html.is_some(),
            // ref 有指针 ⇒ 源头还有，调用方可以去拉
            BodyStorage::Ref => self.body_ref.is_some(),
            BodyStorage::Gone => false,
        }
    }
}

/// 一封还没投出去的信 —— 泵看到的形状。
///
/// ⚠️ 故意**不带信头也不带正文**：泵只决定「投给谁、什么时候投」，
/// 不需要知道信里写了什么。给它看正文只会诱导它去做不属于它的事。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingItem {
    pub message_id: String,
    pub thread_id: String,
    pub addr: Address,
    pub subject: String,
    /// 这封信**从哪条通道来** —— 库里 `mail_message.channel` 那一列的**原样**。
    ///
    /// ⚠️ 跟 `from.channel()` **不是一回事**，别拿后者替它（#1241）：
    ///
    /// | 来源 | 是什么 | 微信来信 `o9cq…@im.wechat` |
    /// |---|---|---|
    /// | 这个字段 | 入站 adapter **写下来的事实** | `"weixin"` ✅ |
    /// | `from.channel()` | 地址后缀**推断** | `"email"` ❌ |
    ///
    /// 后缀不是通道身份：`.local` 那半边准（`legion.local` 就是 legion 那条边），
    /// 公网那半边只能猜成 email —— 而 `im.wechat` 正是公网形状。
    /// 渲染「这封信从哪来」必须用这个字段。
    pub channel: String,
    pub from: Address,
    /// 同上：读取时算的授信态。泵不需要它来决策，但**渲染摘要需要** ——
    /// 那就是 agent 看到的第一行字。
    pub from_trust: FromTrust,
    pub created_at: String,
    pub attempts: i64,
    pub next_try_at: Option<String>,
    pub last_error: Option<String>,
    /// ⭐ 发信人说他要不要人回。
    ///
    /// ⚠️ 泵**不用它做任何过滤** —— 它只影响摘要里那句「这批有几封在等你回」。
    /// `expects_reply=false` 的信照样要被叫醒（那只是「不欠回」，不是「不投」）。
    pub expects_reply: bool,
}

// ─────────────────────── 查询参数 ───────────────────────

/// `inbox` 的查询条件。
#[derive(Debug, Clone)]
pub struct InboxQuery {
    /// 谁的收件箱
    pub addr: Address,
    /// 只看某一次投递带进来的那批（泵叫醒 agent 时用这个精确读）
    pub pack_id: Option<String>,
    /// 只要这个时刻之后落的信（含）。格式必须是 `YYYY-MM-DDTHH:MM:SSZ`
    pub since: Option<String>,
    pub limit: usize,
}

impl InboxQuery {
    pub fn new(addr: Address) -> Self {
        Self {
            addr,
            pack_id: None,
            since: None,
            limit: DEFAULT_INBOX_LIMIT,
        }
    }

    pub fn pack(mut self, pack_id: impl Into<String>) -> Self {
        self.pack_id = Some(pack_id.into());
        self
    }

    pub fn since(mut self, ts: impl Into<String>) -> Self {
        self.since = Some(ts.into());
        self
    }

    pub fn limit(mut self, n: usize) -> Self {
        self.limit = n;
        self
    }

    /// limit 压到 [`MAX_INBOX_LIMIT`]。
    ///
    /// ⚠️ 是**压**不是报错：调用方传大了是它想多要，不该整次失败；
    /// 但也不能真给它一万条。
    fn effective_limit(&self) -> usize {
        self.limit.clamp(1, MAX_INBOX_LIMIT)
    }
}

// ─────────────────────── 错误 ───────────────────────

#[derive(Debug)]
pub enum ReadError {
    /// 这封信在库里，但跟 viewer 没关系（既不是发件人也不是收件人）
    NotVisible(String),
    /// `since` 的格式不对 —— 见 [`valid_rfc3339_utc`]
    BadSince(String),
    /// `undelivered` 的参照时刻 `at` 格式不对。
    ///
    /// ⚠️ **不复用 `BadSince`**：错误文案里写着「since 必须是…」，
    /// 而调用方传的是 `at`。名字和文案对不上，读的人会去改错参数。
    BadAt(String),
    /// 库里存了一个解析不了的 `mail_message.created_at`。
    ///
    /// ⚠️ **必须报错，不许当成 age=0 跳过。** 一行算不出年龄的 queued 信
    /// 如果被静默算成「刚发出去」，它就从 `Stuck` 里消失了 ——
    /// 而它恰恰最可疑（手改库 / 迁移写坏了时间列）。
    /// 这是「看见 0 和没看见长得一样」那一类里最贵的一格。
    BadCreatedAt(String),
    /// 库里存了一个解析不了的地址（只可能是手改库或迁移出错）
    BadAddress(String),
    /// 库里存了一行解析不了的 `mail_rejected.recipients`。
    ///
    /// ⚠️ **不静默当成空数组。** 「收件人解析不出来」和「这封信本来就没有收件人」
    /// 在返回值上长得一模一样，而前者意味着发信人看不到自己当初想发给谁 ——
    /// 那正是这张表存在的理由（#1091）。
    BadRejected(String),
    Db(DbError),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::NotVisible(id) => write!(
                f,
                "信 {id} 存在，但既不是这个人发的、也不是发给她的 —— 看不到"
            ),
            ReadError::BadSince(s) => write!(
                f,
                "since 必须是 YYYY-MM-DDTHH:MM:SSZ（UTC），收到的是 {s:?}；\
                 格式不对会让字符串比较静默给出『全部』或『一条也没有』"
            ),
            ReadError::BadAt(s) => write!(
                f,
                "投递状态查询的参照时刻 at 必须是 YYYY-MM-DDTHH:MM:SSZ（UTC），收到的是 {s:?}；\
                 算不出 age 就会把『排太久了』静默成『刚发出去』"
            ),
            ReadError::BadCreatedAt(s) => write!(
                f,
                "库里有一行 created_at 解析不了：{s:?}；\
                 ⚠️ 它的年龄算不出来，所以**没把它算进『排太久了』** —— \
                 这不是『它没问题』，是『这条验不了』。去看库。"
            ),
            ReadError::BadAddress(s) => write!(f, "库里有一个解析不了的地址：{s:?}"),
            ReadError::BadRejected(s) => write!(
                f,
                "mail_rejected 里有一行收件人解析不了：{s:?}（不当成空数组 —— \
                 那会让「被拒时想发给谁」静默丢失）"
            ),
            ReadError::Db(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<DbError> for ReadError {
    fn from(e: DbError) -> Self {
        ReadError::Db(e)
    }
}

impl From<rusqlite::Error> for ReadError {
    fn from(e: rusqlite::Error) -> Self {
        ReadError::Db(DbError::from(e))
    }
}

// ─────────────────────── 读一封信 ───────────────────────

/// 读一封信。
///
/// | 返回 | 含义 |
/// |---|---|
/// | `Ok(Some(_))` | 看得到 |
/// | `Ok(None)` | 这封信不在库里 |
/// | `Err(NotVisible)` | 信在库里，但跟这个人无关 |
///
/// ⚠️ 「不存在」和「与你无关」**必须分开**。合并成同一个返回值，
/// 排查时的症状是「我明明收到通知说有这么封信，怎么读不到」，
/// 而「信根本不在」和「信在但不是给你的」是完全不同的两个问题，合并了就得翻日志。
pub fn read_message(
    db: &Db,
    message_id: &str,
    viewer: &Address,
) -> Result<Option<VisibleMessage>, ReadError> {
    // ⚠️ 两层 Result（跟 `post` 同一套）：外层 DbError 是「拿不到连接」，
    //    内层 ReadError 才是「这封信/这个人有问题」。
    db.with(|c| Ok(read_message_conn(c, message_id, viewer)))?
}

fn read_message_conn(
    conn: &Connection,
    message_id: &str,
    viewer: &Address,
) -> Result<Option<VisibleMessage>, ReadError> {
    let head: Option<MsgRow> = conn
        .query_row(
            "SELECT id, thread_id, channel, from_addr, from_name, subject,
                    body_text, body_html, body_ref, body_storage, direction, created_at,
                    expects_reply
               FROM mail_message WHERE id = ?1",
            [message_id],
            MsgRow::from_row,
        )
        .optional()?;

    let Some(head) = head else {
        return Ok(None);
    };

    build_visible(conn, head, viewer).map(Some)
}

/// 读某人**收件箱里**的一封 —— 只读 `delivered`（跟 [`inbox`] 同一口径）。
///
/// # 为什么要它，而不直接用 [`read_message`]
///
/// | | 可见条件 |
/// |---|---|
/// | [`read_message`] | 你是发件人**或**收件人（不看投递状态） |
/// | 本函数 | 有一条**投给你的 `delivered`** 行 |
///
/// 「你的消息」列表走 [`inbox`]（只列 `delivered`），**详情必须跟列表同一个视野** ——
/// 用 `read_message` 的话，列表里看不见的信（还没投递的 / 用户自己发出去的）
/// 靠猜 id 也能读出来。列表看不到的，详情也该看不到。
///
/// | 返回 | 含义 |
/// |---|---|
/// | `Ok(Some(_))` | 投给她了，看得到 |
/// | `Ok(None)` | 不在她的收件箱里（没这封信 / 不是给她的 / 还没投递） |
pub fn inbox_message(
    db: &Db,
    message_id: &str,
    addr: &Address,
) -> Result<Option<VisibleMessage>, ReadError> {
    db.with(|c| Ok(inbox_message_conn(c, message_id, addr)))?
}

fn inbox_message_conn(
    conn: &Connection,
    message_id: &str,
    addr: &Address,
) -> Result<Option<VisibleMessage>, ReadError> {
    // ⚠️ 比的是 `key()`（小写归一）—— 跟 `inbox` 的 `r.addr = ?1` 同一个口径。
    let delivered: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM mail_recipient
                        WHERE message_id = ?1 AND addr = ?2 AND state = 'delivered')",
        params![message_id, addr.key()],
        |r| r.get(0),
    )?;
    if !delivered {
        return Ok(None);
    }
    // ⚠️ 走同一个 build_visible：可见性重算 / bcc 过滤不能绕过。
    read_message_conn(conn, message_id, addr)
}

/// 一封信的行（不含收件人和附件）
struct MsgRow {
    id: String,
    thread_id: String,
    channel: String,
    from_raw: String,
    from_name: Option<String>,
    subject: String,
    body_text: Option<String>,
    body_html: Option<String>,
    body_ref: Option<String>,
    body_storage_raw: String,
    direction_raw: String,
    created_at: String,
    expects_reply: bool,
}

impl MsgRow {
    fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            thread_id: r.get(1)?,
            channel: r.get(2)?,
            from_raw: r.get(3)?,
            from_name: r.get(4)?,
            subject: r.get(5)?,
            body_text: r.get(6)?,
            body_html: r.get(7)?,
            body_ref: r.get(8)?,
            body_storage_raw: r.get(9)?,
            direction_raw: r.get(10)?,
            created_at: r.get(11)?,
            // ⚠️ 加在**末尾**，不插在中间 —— 两处 SELECT 共用一个 `from_row`，
            //    插在中间就得改所有下标，而那类改动错一个位置不会编译报错（都是 String）。
            expects_reply: r.get(12)?,
        })
    }
}

/// 从行 + 收件人 + 附件拼出一封「按 viewer 重算过」的信。
fn build_visible(
    conn: &Connection,
    head: MsgRow,
    viewer: &Address,
) -> Result<VisibleMessage, ReadError> {
    let from = parse_addr(&head.from_raw)?;
    let viewer_key = viewer.key();
    let from_key = from.key();

    // 全部收件人（这是「存」的形状，bcc 还没过滤）
    let mut rows: Vec<(Address, Role)> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT addr, role FROM mail_recipient WHERE message_id = ?1 ORDER BY rowid",
        )?;
        let iter = stmt.query_map([&head.id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for it in iter {
            let (raw, role_raw) = it?;
            let addr = parse_addr(&raw)?;
            let role = parse_role(&role_raw)?;
            rows.push((addr, role));
        }
    }

    // 我在这封信里是谁？
    let is_sender = from_key == viewer_key;
    let my_role = rows
        .iter()
        .find(|(a, _)| a.key() == viewer_key)
        .map(|(_, role)| *role);

    let mine = if is_sender {
        Mine::Sender
    } else {
        match my_role {
            Some(role) => Mine::Recipient(role),
            // 既不是发件人也不是收件人 —— 这封信跟这个人无关
            None => return Err(ReadError::NotVisible(head.id.clone())),
        }
    };

    // ⭐ 可见性重算：`bcc` 对非发件人最多只含 viewer 自己那一行
    let mut to = Vec::new();
    let mut cc = Vec::new();
    let mut bcc = Vec::new();
    for (addr, role) in rows {
        match role {
            Role::To => to.push(addr),
            Role::Cc => cc.push(addr),
            Role::Bcc => {
                if is_sender || addr.key() == viewer_key {
                    bcc.push(addr);
                }
            }
        }
    }

    let mut attachments = Vec::new();
    {
        // ⚠️ 不选 inline_data —— 见 VisibleAttachment 的注释
        let mut stmt = conn.prepare(
            "SELECT id, filename, mime, size_bytes, storage, uri, blob_path,
                    unavailable_reason, upstream_refs
               FROM mail_attachment WHERE message_id = ?1 ORDER BY rowid",
        )?;
        let iter = stmt.query_map([&head.id], |r| {
            Ok(VisibleAttachment {
                id: r.get(0)?,
                filename: r.get(1)?,
                mime: r.get(2)?,
                size_bytes: r.get(3)?,
                storage: r.get(4)?,
                uri: r.get(5)?,
                blob_path: r.get(6)?,
                unavailable_reason: r.get(7)?,
                upstream_refs: r.get(8)?,
            })
        })?;
        for it in iter {
            attachments.push(it?);
        }
    }

    // ⚠️ 先算授信态，再 move `from` 进结构体 ——
    //    写在字面量里会变成「先 move 后借用」（E0382）。
    let from_trust = crate::trust::resolve(conn, &from);

    Ok(VisibleMessage {
        id: head.id,
        thread_id: head.thread_id,
        channel: head.channel,
        direction: parse_direction(&head.direction_raw),
        from,
        from_name: head.from_name,
        from_trust,
        subject: head.subject,
        created_at: head.created_at,
        body_storage: parse_storage(&head.body_storage_raw),
        body_text: head.body_text,
        body_html: head.body_html,
        body_ref: head.body_ref,
        to,
        cc,
        bcc,
        mine,
        // ⚠️ 原样转述。别在这里加 role / 串状态之类的推导 —— 那是发信人的声明
        expects_reply: head.expects_reply,
        attachments,
    })
}

// ─────────────────────── 收件箱 ───────────────────────

/// 读某人的收件箱 —— **只读 `delivered`**（已经投给她的）。
///
/// 还在 `queued` 的信看不到：那是泵的视野，见 [`pending`]。
pub fn inbox(db: &Db, q: &InboxQuery) -> Result<Vec<VisibleMessage>, ReadError> {
    if let Some(s) = q.since.as_deref() {
        if !valid_rfc3339_utc(s) {
            return Err(ReadError::BadSince(s.to_string()));
        }
    }
    db.with(|c| Ok(inbox_conn(c, q)))?
}

fn inbox_conn(conn: &Connection, q: &InboxQuery) -> Result<Vec<VisibleMessage>, ReadError> {
    let addr_key = q.addr.key();

    let mut sql = String::from(
        "SELECT m.id, m.thread_id, m.channel, m.from_addr, m.from_name, m.subject,
                m.body_text, m.body_html, m.body_ref, m.body_storage, m.direction, m.created_at,
                m.expects_reply
           FROM mail_recipient r
           JOIN mail_message m ON m.id = r.message_id
          WHERE r.addr = ?1 AND r.state = 'delivered'",
    );
    // ⚠️ 参数按位置拼，值一律走 params —— 不拼进 SQL 串
    if q.pack_id.is_some() {
        sql.push_str(" AND r.pack_id = ?2");
    }
    if q.since.is_some() {
        sql.push_str(if q.pack_id.is_some() {
            " AND m.created_at >= ?3"
        } else {
            " AND m.created_at >= ?2"
        });
    }
    // ⚠️ `m.id` 只是 tiebreaker（同一秒内保证顺序确定，分页不重不漏），
    //    它**不带时间含义** —— 排序的主键是 `created_at`。
    sql.push_str(" ORDER BY m.created_at DESC, m.id ASC LIMIT ?");

    let limit = q.effective_limit() as i64;

    let mut args: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(addr_key)];
    if let Some(p) = q.pack_id.as_ref() {
        args.push(Box::new(p.clone()));
    }
    if let Some(s) = q.since.as_ref() {
        args.push(Box::new(s.clone()));
    }
    args.push(Box::new(limit));
    let arg_refs: Vec<&dyn rusqlite::ToSql> = args.iter().map(|b| b.as_ref()).collect();

    let heads: Vec<MsgRow> = {
        let mut stmt = conn.prepare(&sql)?;
        let iter = stmt.query_map(arg_refs.as_slice(), MsgRow::from_row)?;
        let mut v = Vec::new();
        for it in iter {
            v.push(it?);
        }
        v
    };

    // ⚠️ 每条再查收件人和附件 = N+1。
    //    对 limit ≤ 200 完全可接受，而用 GROUP BY 一次查完会让
    //    「一封信 N 个收件人 M 个附件」的笛卡尔积把代码复杂度抬十倍。
    //    这里选简单，不选快。
    let mut out = Vec::with_capacity(heads.len());
    for h in heads {
        // ⚠️ 走同一个 build_visible：inbox **不能**绕过可见性重算。
        //    另写一条「简化版」查询就是给自己留一个 bcc 泄漏口。
        out.push(build_visible(conn, h, &q.addr)?);
    }
    Ok(out)
}

// ─────────────────────── 泵的视野 ───────────────────────

/// 某人还有哪些信没投出去 —— **只读 `queued`**。
///
/// ⚠️ **跳过还在退避期的**（`next_try_at > 现在`）。
/// 退避的写入方是 [`crate::deliver::mark_failed`]，两边必须成对 ——
/// 只写不读等于每轮立刻重试（退避名存实亡），只读不写等于第一次失败就永远卡住。
///
/// 泵用这个决定「这一轮要送哪一批」。它看不到正文，也不需要。
pub fn pending(db: &Db, addr: &Address, limit: usize) -> Result<Vec<PendingItem>, ReadError> {
    pending_at(db, addr, &crate::now(), limit)
}

/// 同上，但**时刻由调用方给**。
///
/// 拆出来只为一个理由：测试要能问「这一刻该投什么」而不靠睡。
/// 这个地址名下**还有多少封没投出去**（全部 `queued`，不看退避）。
///
/// # 为什么 `inbox` 需要它
///
/// `inbox` 只读 `delivered`。泵没接上（或者退避中）的时候，agent 看到的
/// 就是一条空列表——它不会知道「其实有 3 封在排队」，只会以为没人找它。
///
/// 这是**静默丢失**那一类失败：界面、日志、返回全都正常，而东西就是没到。
/// ⇒ 把数目说出来，让「没收到」和「没信」能分开。
///
/// ⚠️ 跟 [`pending_at`] 的口径差在**退避**：那个是「这一刻能投什么」（泵要的），
///    这个是「总共欠我多少」（界面要的）。两个数不同不是 bug。
pub fn queued_count(db: &Db, addr: &Address) -> Result<usize, ReadError> {
    // ⚠️ 两层 Result（跟 `inbox` 同一套）：外层 DbError 是「拿不到连接」，
    //    内层 ReadError 才是「这个地址/这行有问题」。
    db.with(|c| Ok(queued_count_conn(c, addr)))?
}

fn queued_count_conn(c: &Connection, addr: &Address) -> Result<usize, ReadError> {
    let addr_key = addr.key();
    let n: i64 = c.query_row(
        "SELECT COUNT(*) FROM mail_recipient WHERE addr = ?1 AND state = 'queued'",
        params![addr_key],
        |r| r.get(0),
    )?;
    Ok(n as usize)
}

// ──────────────── 被拒的信（#1091、schema::V10） ────────────────

/// 一封**从来没进过投递队列**的信 —— 它在门口就被拒了。
///
/// # 为什么不能并进 [`UndeliveredRow`]
///
/// | | `UndeliveredKind` | 本结构 |
/// |---|---|---|
/// | 库里有行吗 | 有（`mail_recipient`） | 有（`mail_rejected`） |
/// | 会重试吗 | 会，有退避 | **永远不会** |
/// | 收件人那边 | 还没到，但**会到** | 永远不来 |
/// | 处置 | 等 | 重发（且当前这条链已经发不动了） |
///
/// 合成一个「有 N 封没送到」，人就会等一封永远不会到的信。
#[derive(Debug, Clone)]
pub struct RejectedRow {
    pub id: String,
    pub from_addr: String,
    /// `(addr, role)`，`role` 是 `to` / `cc` / `bcc`
    pub recipients: Vec<(String, String)>,
    pub subject: String,
    pub body_text: Option<String>,
    pub hop: i64,
    pub max_hop: i64,
    pub reason: String,
    pub created_at: String,
}

/// 这个人有多少封**没发出去**的信。
///
/// ⚠️ 比的是 `key()`（小写归一）—— 跟 `mail_recipient.addr` 同一个口径。
/// 拿 `to_string()` 比会永远命中 0 条，而「0 条」跟「从来没被拒过」
/// 在调用点长得一模一样。
pub fn rejected_count(db: &Db, from: &Address) -> Result<usize, ReadError> {
    db.with(|c| Ok(rejected_count_conn(c, from)))?
}

fn rejected_count_conn(c: &Connection, from: &Address) -> Result<usize, ReadError> {
    let n: i64 = c.query_row(
        "SELECT COUNT(*) FROM mail_rejected WHERE from_addr = ?1",
        params![from.key()],
        |r| r.get(0),
    )?;
    Ok(n as usize)
}

/// 列出这个人没发出去的信，**新的在前**。
///
/// 排序用 `created_at`（RFC3339 字符串比较）再拿 `rowid` 抖开 ——
/// 同一纳秒两封被拒时顺序才是稳定的。`id` 是 uuid v4，**不能拿来排**。
pub fn rejected(db: &Db, from: &Address, limit: usize) -> Result<Vec<RejectedRow>, ReadError> {
    // ⚠️ 里面那层 `Ok(…)` 不是多余的：`db.with` 的闭包只能返回 `DbError`。
    //    包一层把「拿不到连接」和「这行数据有问题」分开。（跟 `queued_count` 同形。）
    db.with(|c| Ok(rejected_conn(c, from, limit)))?
}

fn rejected_conn(
    c: &Connection,
    from: &Address,
    limit: usize,
) -> Result<Vec<RejectedRow>, ReadError> {
    let mut stmt = c.prepare(
        "SELECT id, from_addr, recipients, subject, body_text, hop, max_hop, reason, created_at
           FROM mail_rejected
          WHERE from_addr = ?1
          ORDER BY created_at DESC, rowid DESC
          LIMIT ?2",
    )?;
    // ⚠️ 逐行 `next()` 而不是 `query_map`：闭包只能返回 `rusqlite::Result`，
    //    而收件人 JSON 解析失败要变成 `ReadError::BadRejected`。
    //    在闭包里硬塞一个 ReadError 要么得改闭包签名（做不到），
    //    要么得把解析失败静默成空数组（那正是要防的）。
    let mut rows = stmt.query(params![from.key(), limit as i64])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let raw: String = r.get(2)?;
        out.push(RejectedRow {
            id: r.get(0)?,
            from_addr: r.get(1)?,
            recipients: parse_recipients(&raw)?,
            subject: r.get(3)?,
            body_text: r.get(4)?,
            hop: r.get(5)?,
            max_hop: r.get(6)?,
            reason: r.get(7)?,
            created_at: r.get(8)?,
        });
    }
    Ok(out)
}

/// `[{"addr":"a@b","role":"to"}, …]` → `[(a@b, to), …]`
///
/// ⚠️ 解析不了就报 `BadRejected`，**不回落成空数组** —— 理由见那个变体的注释。
fn parse_recipients(raw: &str) -> Result<Vec<(String, String)>, ReadError> {
    let v: serde_json::Value =
        serde_json::from_str(raw).map_err(|_| ReadError::BadRejected(raw.to_string()))?;
    let arr = v
        .as_array()
        .ok_or_else(|| ReadError::BadRejected(raw.to_string()))?;
    arr.iter()
        .map(|item| {
            let a = item.get("addr").and_then(|x| x.as_str());
            let r = item.get("role").and_then(|x| x.as_str());
            match (a, r) {
                (Some(a), Some(r)) => Ok((a.to_string(), r.to_string())),
                _ => Err(ReadError::BadRejected(raw.to_string())),
            }
        })
        .collect()
}

// ──────────────── 投递状态总览（#1207） ────────────────

/// 一封「没投出去」的信是**哪种病**。
///
/// ⚠️ 这两格是**两种病**，处置方式完全不同：
///
/// | kind | 库里长什么样 | 病因 | 该看哪里 |
/// |---|---|---|---|
/// | [`Failed`](UndeliveredKind::Failed) | `state='failed'`，`last_error` 有值 | 投过、被拒了 | `last_error` 说为什么 |
/// | [`Stuck`](UndeliveredKind::Stuck) | `state='queued'`，`attempts` 可能 **0**，`last_error` 可能 **NULL** | **从来没人碰过它** | `last_error` 是空的，因为根本没走到那一步 |
///
/// 合成一句「有 N 封没投出去」等于把第二种病藏进第一种里，而第二种最贵：
/// #1206 实测 `wxid_abc@weixin.local` 落库后跑 5 轮 tick，
/// 仍是 `queued / attempts=0 / last_error=NULL / next_try_at=NULL` —— 零痕迹。
/// 它在库里跟「一切正常」长得**一模一样**，区别只在时间。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UndeliveredKind {
    /// 投过，失败了（`state = 'failed'`）。
    Failed,
    /// 还在排队，但已经排太久了（`state = 'queued'` 且 `age > stuck_secs`）。
    Stuck,
}

impl UndeliveredKind {
    /// 给返回 JSON / 日志用的一行串。**两个值不许混。**
    pub fn as_str(self) -> &'static str {
        match self {
            UndeliveredKind::Failed => "failed",
            UndeliveredKind::Stuck => "stuck",
        }
    }
}

/// 一封**没投出去**的信 —— 一行 = 一个收件人 × 一封信。
#[derive(Debug, Clone)]
pub struct UndeliveredRow {
    /// 收件人，库里的原文（`Address::key()` 规范化后的串）。
    ///
    /// ⚠️ 这里**不** `parse_addr` 成 `Address`：外通道地址（如
    /// `wxid_*@weixin.local`）恰恰是本查询的重点对象，而让它经过
    /// 一遍地址解析只会在库里有脏地址时整个查询 `BadAddress` 失败 ——
    /// 那时你想要的正是看见那个脏地址的原文。
    pub addr: String,
    /// 发信人，库里的原文。
    ///
    /// ⚠️ **工具层靠它回答「我发的信送到了没有」** —— 那是本功能最原始的
    /// 需求（`send_msg` 返回「已放进邮局」之后，发件人想知道下文）。
    /// 没有这一列，工具层只能给「整个邮局的未投递」，那既不是 agent 要的，
    /// 也没法区分「这是我该管的那封」。
    pub from_addr: String,
    pub message_id: String,
    pub subject: String,
    pub kind: UndeliveredKind,
    /// 库里那一列的**原文**，不归一：`"failed"` / `"queued"`
    pub state: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    /// 从信落库（`mail_message.created_at`）到 `at` 的秒数。
    /// 可能是负数（`at` 早于落库时刻 —— 测试会造这种数据）。
    pub age_secs: i64,
}

/// 「哪些收件人的信还没投出去」—— **只读**：不投递、不重试、不改任何一行。
///
/// # 两个参数的用意
///
/// - `at`：参照时刻（RFC3339 UTC）。**调用方给**，不是取 `now()` ——
///   这样判据 4「不靠睡」成立：时钟推进靠造数据。
/// - `stuck_secs`：多大的「排队年龄」算异常。**只作用于 `queued`**，
///   不作用于 `failed`（见下面的判据表）。
///
/// # 判据（写错了它就是一个「看起来在查其实没查」）
///
/// | 行的情况 | 必须 |
/// |---|---|
/// | `state='delivered'` | **不出现**（负向，证明它不是「列出所有收件人」）|
/// | `state='failed'` | 出现，`kind=Failed`，**与 `age` / `stuck_secs` 无关** |
/// | `state='queued'` 且 `age > stuck_secs` | 出现，`kind=Stuck` —— **不看 `attempts`，不看 `last_error`** |
/// | `state='queued'` 且 `age <= stuck_secs` | **不出现**（刚发出去的信不该报警）|
///
/// ⚠️ 第二行那个「与 `stuck_secs` 无关」很容易写错：把两点写成
/// `... AND age > stuck_secs`，一封三个月前失败的信就消失了 ——
/// 而它恰恰**还在欠投**（终态不会自己好）。
///
/// ⚠️ 第三行不许写成 `WHERE last_error IS NOT NULL` —— 那会让
/// `attempts=0 / last_error=NULL` 那一格整格消失，而它是本单存在的理由。
///
/// ⚠️ **不加任何域过滤。** 外通道的 stuck 行是本查询最重要的客户，
/// 加 `addr LIKE '%@legion.local'` 就是把它删掉。
pub fn undelivered(db: &Db, at: &str, stuck_secs: i64) -> Result<Vec<UndeliveredRow>, ReadError> {
    if !valid_rfc3339_utc(at) {
        return Err(ReadError::BadAt(at.to_string()));
    }
    let at_secs = parse_rfc3339_secs(at).ok_or_else(|| ReadError::BadAt(at.to_string()))?;
    db.with(|c| Ok(undelivered_conn(c, at_secs, stuck_secs)))?
}

fn undelivered_conn(
    c: &Connection,
    at_secs: i64,
    stuck_secs: i64,
) -> Result<Vec<UndeliveredRow>, ReadError> {
    // ⚠️ 取值范围**只有两种状态**。`delivered` 不进 SELECT ——
    //    这是「它不是列出所有收件人」的**结构**保证，不是事后过滤。
    //
    // ⚠️⚠️ 没有 `addr LIKE '%@legion.local'`，**故意没有**（见函数文档）。
    let mut stmt = c.prepare(
        "SELECT r.addr, r.message_id, m.subject, r.state, r.attempts,\n                r.last_error, m.created_at, m.from_addr\n           FROM mail_recipient r\n           JOIN mail_message   m ON m.id = r.message_id\n          WHERE r.state IN ('failed','queued')\n          ORDER BY m.created_at ASC, r.message_id ASC, r.addr ASC",
    )?;
    let iter = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
        ))
    })?;

    let mut out = Vec::new();
    for it in iter {
        let (addr, message_id, subject, state, attempts, last_error, created_at, from_addr) = it?;

        // ⚠️ 算不出年龄 ⇒ **报错**，不当 0 跳过（见 `ReadError::BadCreatedAt`）。
        let created_secs = parse_rfc3339_secs(&created_at)
            .ok_or_else(|| ReadError::BadCreatedAt(created_at.clone()))?;
        let age_secs = at_secs - created_secs;

        // 阈值只判 `queued`（SQL 已保证只有 failed / queued 两种）。
        let kind = if state == "failed" {
            // ⭐ 终态：不看 age，也不看 stuck_secs
            UndeliveredKind::Failed
        } else if age_secs > stuck_secs {
            UndeliveredKind::Stuck
        } else {
            // 刚发出去、还在正常排队
            continue;
        };

        out.push(UndeliveredRow {
            addr,
            from_addr,
            message_id,
            subject,
            kind,
            state,
            attempts,
            last_error,
            age_secs,
        });
    }
    Ok(out)
}

pub fn pending_at(
    db: &Db,
    addr: &Address,
    at: &str,
    limit: usize,
) -> Result<Vec<PendingItem>, ReadError> {
    if !valid_rfc3339_utc(at) {
        return Err(ReadError::BadSince(at.to_string()));
    }
    let limit = limit.clamp(1, MAX_INBOX_LIMIT);
    let at = at.to_string();
    db.with(|c| Ok(pending_conn(c, addr, &at, limit)))?
}

fn pending_conn(
    c: &Connection,
    addr: &Address,
    at: &str,
    limit: usize,
) -> Result<Vec<PendingItem>, ReadError> {
    let addr_key = addr.key();
    let limit = limit as i64;
    {
        let mut stmt = c.prepare(
            "SELECT m.id, m.thread_id, r.addr, m.subject, m.from_addr, m.created_at,
                    r.attempts, r.next_try_at, r.last_error, m.expects_reply,
                    -- ⚠️ 加在**末尾** —— 改中间会让下面所有 `r.get(i)` 的索引全漂
                    m.channel
               FROM mail_recipient r
               JOIN mail_message m ON m.id = r.message_id
              WHERE r.addr = ?1 AND r.state = 'queued'
                -- ⚠️ 2026-11-25：**不再**按 `disposition` / 串状态过滤。
                --    「要不要叫醒」不是信说了算的（见 `deliver::who_has_mail`）。
                --    留着这两行的话症状是：泵把人叫醒了，包里却一件东西都没有
                --    —— 而 `skipped_idle` 会被当成「两个泵同时在跑」的异常信号。
                AND (r.next_try_at IS NULL OR r.next_try_at <= ?3)
              ORDER BY m.created_at ASC, m.id ASC
              LIMIT ?2",
        )?;
        let iter = stmt.query_map(params![addr_key, limit, at], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, bool>(9)?,
                r.get::<_, String>(10)?,
            ))
        })?;
        let mut out = Vec::new();
        for it in iter {
            let (
                mid,
                tid,
                a,
                subj,
                from_raw,
                created,
                attempts,
                next_try,
                err,
                expects_reply,
                channel,
            ) = it?;
            let from = parse_addr(&from_raw)?;
            out.push(PendingItem {
                message_id: mid,
                thread_id: tid,
                addr: parse_addr(&a)?,
                subject: subj,
                // ⚠️ 库里的列，不从地址推 —— 见 `PendingItem::channel` 的注释
                channel,
                from_trust: crate::trust::resolve(c, &from),
                from,
                created_at: created,
                attempts,
                next_try_at: next_try,
                last_error: err,
                expects_reply,
            });
        }
        Ok(out)
    }
}

// ─────────────────────── 小工具 ───────────────────────

pub(crate) fn parse_addr(raw: &str) -> Result<Address, ReadError> {
    Address::parse(raw).map_err(|_| ReadError::BadAddress(raw.to_string()))
}

fn parse_role(raw: &str) -> Result<Role, ReadError> {
    Ok(match raw {
        "to" => Role::To,
        "cc" => Role::Cc,
        "bcc" => Role::Bcc,
        other => return Err(ReadError::BadAddress(format!("未知的 role：{other}"))),
    })
}

fn parse_storage(raw: &str) -> BodyStorage {
    match raw {
        "inline" => BodyStorage::Inline,
        "gone" => BodyStorage::Gone,
        // ⚠️ 未知值一律当 `Ref`：REF 是「我不存正文、去源头拉」，
        //    比当成 Inline（假装正文在这、实际是空的）安全。
        _ => BodyStorage::Ref,
    }
}

fn parse_direction(raw: &str) -> Direction {
    if raw == "out" {
        Direction::Out
    } else {
        Direction::In
    }
}

/// 跟 [`parse_direction`] 不同：/// `since` 的形状校验：必须是 `YYYY-MM-DDTHH:MM:SSZ`。
///
/// ⚠️ 这条**必须有**。`created_at` 之间靠字符串比较，格式不对的话：
///
/// - `"2026"` ⇒ 字典序小于任何 `"2026-…"` ⇒ 静默返回**全部**
/// - `"2026-11-25 10:00:00"`（少了 T）⇒ 字典序大于 `"2026-11-25T…"` ⇒ 静默返回**空**
///
/// 两种都不会报错，调用方还以为是「今天没信」。宁可报错。
pub fn valid_rfc3339_utc(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 20 {
        return false;
    }
    for (i, ch) in b.iter().enumerate() {
        let ok = match i {
            4 | 7 => *ch == b'-',
            10 => *ch == b'T',
            13 | 16 => *ch == b':',
            19 => *ch == b'Z',
            _ => ch.is_ascii_digit(),
        };
        if !ok {
            return false;
        }
    }
    true
}

/// `YYYY-MM-DDTHH:MM:SSZ`（UTC）→ epoch 秒。
///
/// # 判据：**解出来再拼回去必须是同一串**
///
/// 只查「各段是数字」不够 —— `2026-02-30T00:00:00Z` 每段都是数字，
/// 能算出个值，但那天不存在（会算成 3 月 2 日）。所以最后一步拿
/// [`crate::id::rfc3339`] 反算比对：只有**往返一致**的串才算解析成功。
/// 这一条自动盖住所有范围问题（月份 0/13、日 32、时 24、秒 60……），
/// 不用再写一串手抄的上界。
///
/// # ⚠️ 这条自校验的局限（认领）
///
/// 它跟 `id::fmt_rfc3339` 共用同一套公历算术 —— **两个实现同时错的时候
/// 往返仍然一致**。所以测试里另有一条**独立口径**的正对照：
/// SQLite 的 `strftime('%s', …)` 给同一个答案。
/// （测量独立 ≠ 发现独立：同一份算法验两遍不算两个证据。）
pub fn parse_rfc3339_secs(s: &str) -> Option<i64> {
    if !valid_rfc3339_utc(s) {
        return None;
    }
    // 形状已被 `valid_rfc3339_utc` 卡死（20 字节、分隔符位置固定、
    // 其余全是 ASCII 数字），所以字节切片一定落在 char 边界上。
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (year, month, day) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (hour, min, sec) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);

    // days_from_civil（Howard Hinnant）—— `fmt_rfc3339` 那条的逆运算。
    // ⚠️ 用 `div_euclid` 跟 `fmt_rfc3339` 保持同一个 floor 除法口径；
    //    Rust 的 `/` 对负数是向零截断，两处口径一变就回不去了。
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + hour * 3600 + min * 60 + sec;

    // ⭐ 往返校验：能算 ≠ 对
    if crate::id::rfc3339(secs) == s {
        Some(secs)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_shape_is_strict() {
        assert!(valid_rfc3339_utc("2026-11-25T07:53:00Z"));
        assert!(!valid_rfc3339_utc("2026-11-25 07:53:00Z"), "少了 T");
        assert!(!valid_rfc3339_utc("2026-11-25T07:53:00+08:00"), "必须是 Z");
        assert!(!valid_rfc3339_utc("2026"), "只有年份");
        assert!(!valid_rfc3339_utc("2026-11-25T07:53:00Z "), "尾部空格");
        assert!(!valid_rfc3339_utc("2026-11-25T07:53:00z"), "小写 z");
    }

    #[test]
    fn limit_is_clamped_both_ways() {
        let a = Address::parse("x@legion.local").unwrap();
        assert_eq!(InboxQuery::new(a.clone()).limit(0).effective_limit(), 1);
        assert_eq!(
            InboxQuery::new(a.clone()).limit(10_000).effective_limit(),
            MAX_INBOX_LIMIT
        );
        assert_eq!(
            InboxQuery::new(a).limit(5).effective_limit(),
            5,
            "正常值不该被动"
        );
    }
}
