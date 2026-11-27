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
use crate::post::{BodyStorage, Direction, Disposition, Role};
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
    /// `blob` 时本地路径
    pub blob_path: Option<String>,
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

    /// 这封信要不要唤醒收件人 / 要不要关串 —— 见 [`Disposition`]。
    ///
    /// ⚠️ **收件人必须看得见这个。** 写侧能填 `over`（说完了）、`ack`（抄收），
    /// 但读侧不给出来的话，收到的人看不出「他不用我回了」，照样再回一封 ——
    /// 闸门装了、白装。
    pub disposition: Disposition,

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
    /// 库里存了一个解析不了的地址（只可能是手改库或迁移出错）
    BadAddress(String),
    /// 库里存了一个不认识的 `disposition`。
    ///
    /// ⚠️ **不默认成 `Reply`。** 读侧默认成 Reply 意味着一条脏数据会让
    /// 收件人以为「他还在等我回」—— 而库里其实写着 `over`。
    /// 跟写侧 `PostError::BadDisposition` 是同一条纪律的两个方向。
    BadDisposition(String),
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
            ReadError::BadAddress(s) => write!(f, "库里有一个解析不了的地址：{s:?}"),
            ReadError::BadDisposition(s) => write!(
                f,
                "库里存了一个不认识的 disposition：{s:?}（不默认成 reply —— \
                 那会让收件人以为还得回，而信上写着「说完了」）"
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
                    disposition, expects_reply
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
    disposition_raw: String,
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
            disposition_raw: r.get(12)?,
            expects_reply: r.get(13)?,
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
            "SELECT id, filename, mime, size_bytes, storage, uri, blob_path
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
        // ⚠️ 不认识的值报错，**不默认成 Reply** —— 默认等于「脏数据静默开闸」
        disposition: parse_disposition(&head.disposition_raw)?,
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
                m.disposition, m.expects_reply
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
                    r.attempts, r.next_try_at, r.last_error, m.expects_reply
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
            ))
        })?;
        let mut out = Vec::new();
        for it in iter {
            let (mid, tid, a, subj, from_raw, created, attempts, next_try, err, expects_reply) =
                it?;
            let from = parse_addr(&from_raw)?;
            out.push(PendingItem {
                message_id: mid,
                thread_id: tid,
                addr: parse_addr(&a)?,
                subject: subj,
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

/// 跟 [`parse_direction`] 不同：
///
/// | 字段 | 读到不认识的值 | 为什么 |
/// |---|---|---|
/// | `direction` | 宽容（当 `in`） | 它只影响展示；判错不会让人做错事 |
/// | `disposition` | **报错** | 它会让人**决定要不要回这封信**；读错就是错动作 |
fn parse_disposition(raw: &str) -> Result<Disposition, ReadError> {
    Disposition::parse(raw).ok_or_else(|| ReadError::BadDisposition(raw.to_string()))
}

/// `since` 的形状校验：必须是 `YYYY-MM-DDTHH:MM:SSZ`。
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
