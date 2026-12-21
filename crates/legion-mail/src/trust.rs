//! **授信** —— 「这个发信人是谁，我信他到哪一步」。
//!
//! # 一句话
//!
//! 三态：**家里人 / 已经登记过的外面人 / 不认识的人**。只标，不拦。
//!
//! # 这不是白名单
//!
//! #1062 定的口径是**授信名单**，不是白名单：
//!
//! | | 登记了 | 没登记 |
//! |---|---|---|
//! | 收信 | ✅ | ✅ **照收** |
//! | 叫醒 | ✅ | ✅ **照叫** |
//! | 打得出来那个标记 | `Registered` | `Unknown` |
//!
//! 入站**不做拒绝**。理由是不对称：
//!
//! | 方向 | 拦了会怎样 |
//! |---|---|
//! | 入站 | 退信且**不提示**，发信人根本不知道有信来过 |
//! | 出站 | `PublicNotAllowed` 当场报错，agent 立刻知道 |
//!
//! **叫醒不构成危害，发出去才有危害。** 所以「陌生人能叫醒我、但回不出去」
//! 现在就成立，不需要这里加任何东西 —— 出站闸在 [`crate::outbound`]。
//!
//! # 唯一一条硬编码规则：`legion.local` 恒可信
//!
//! ⚠️ **判据必须写 `domain() == "legion.local"`，不能写 `is_local()`。**
//!
//! [`Scope::Local`](crate::Scope) 认的是**整个 `*.local`**：
//!
//! | 地址 | `scope` | 谁发的 |
//! |---|---|---|
//! | `xiaoyue@legion.local` | `Local` | 进程内 `post()` |
//! | `xuan@weixin.local` | **`Local`** | **微信 adapter 的正常来信** |
//!
//! 拿 `is_local()` 当判据 ⇒ 每一条微信来信都会被记成「家里人」，
//! 也就是**把最该被审视的那一层直接升成可信**。#1147 在入站闸门上栽过一次
//! （实测红了 9 条），这里不重犯。
//!
//! 顺带排除另一种写法：`*.legion.local`（带子域）**不存在** ——
//! [`Address::parse`](crate::Address::parse) 对 `a@b.c.local` 直接报
//! `NestedChannel`。本地通道只有一层，所以 `legion.local` 就是一个元素，
//! 不是一个通配的家族。
//!
//! # `from_name` 永远不参与
//!
//! 发信人**自称**的名字（`from_name`）可以随便写，`From: 煊哥` 谁都能填。
//! 它只用来给人看（「对方自称张三，未登记」），**不参与任何判断**。
//! 这条有测试盯着（`from_name_never_affects_trust`）。
//!
//! # 标记在读取时算，不在落库时存
//!
//! `label` 会变。今天把某人从「陌生人」登记成「老婆」，
//! **昨天那封信也显示「老婆」** —— 这是故意的（单一真相）。
//!
//! ⚠️ 代价必须写明：**这个 label 是「现在」的判断，不是「当时」的判断。**
//! 将来拿历史信的 label 当「我当时就知道他是谁」的证据，是错的。
//! 要把「当时的判断」留下来，得另外存一份快照，那是另一个决定 —— 现在没做。

use legion_core::db::Db;
use rusqlite::Connection;

use crate::{Address, Channel};

/// 这张表的名字 —— 也只在 SQL 里出现一次。
pub const CONTACT_TABLE: &str = "mail_contact";

/// 「这个人是谁、我信他到哪一步」。
///
/// # ⚠️ 为什么不是 `Option<String>`
///
/// 塌成 `Option` 之后，「家里人」和「登记过的外面人」就都变成了
/// `Some(label)` —— 而这两件事的**根据完全不同**：
///
/// | 态 | 根据 | 会说谎吗 |
/// |---|---|---|
/// | `Local` | 地址域恒可信（硬编码） | 不会（#1147 挡住了 adapter 伪造） |
/// | `Registered` | 用户手工登记过 | 会（用户可能登记错人） |
/// | `Unknown` | 查无此人 | — |
///
/// 合成一个值以后，想再问「这条可信标记是系统给的还是用户给的」就只能靠猜。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FromTrust {
    /// 家里人 —— `x@legion.local`。`agent` 是 local part。
    Local { agent: String },
    /// 外面的人，用户在 `mail_contact` 里登记过。`label` 是**用户给的名字**。
    Registered { label: String },
    /// 不认识 —— 没登记、也不是家里人。**照收照叫醒**，只是标出来。
    Unknown,
}

impl FromTrust {
    /// 是不是「自己人」（家里人 **或** 登记过的）。
    ///
    /// ⚠️ 这个名字故意不叫 `trusted()` —— 「可信」在 #1062 里已经是一个
    /// **具体判断**（登记＝可信），这里回答的是更粗的一件事：
    /// 「我要不要把这个发信人当陌生的」。
    pub fn is_known(&self) -> bool {
        !matches!(self, Self::Unknown)
    }

    /// 给人看的一句话。`Unknown` 必须显式说出来 —— 那才是这个字段存在的理由。
    ///
    /// | 态 | 渲染 |
    /// |---|---|
    /// | `Local` | `家里人：xiaoyue` |
    /// | `Registered` | `登记：老婆` |
    /// | `Unknown` | `未登记` |
    pub fn label(&self) -> String {
        match self {
            Self::Local { agent } => format!("家里人：{agent}"),
            Self::Registered { label } => format!("登记：{label}"),
            Self::Unknown => "未登记".to_string(),
        }
    }
}

impl std::fmt::Display for FromTrust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label())
    }
}

/// 算一个地址的授信态。**纯读，零副作用，永不失败。**
///
/// # 顺序是有意的
///
/// 先判 `legion.local`（纯内存，一次字符串比较），再查表。
/// 家里人占绝大多数调用（agent 互通），让它永远不碰磁盘。
///
/// # 为什么永不失败
///
/// 它坐在**读信路径**上（`inbox` / `pending` → 渲染摘要）。
/// 让它报错 ⇒ 登记表一出问题就**整封读不出来**，而 #1062 的 E 条要求
/// 「表不存在也要降级成 `Unknown`，不 panic 也不整封拒收」。
///
/// ⇒ 所以所有查询失败一律降级成 `Unknown`（**不信**是安全方向：
/// 最差把熟人当陌生人，反过来才是灾难）。
///
/// ⚠️ **代价必须写明：这个函数把「查不了」和「不认识他」抹成了同一个值。**
/// 谁想看见区别，调 [`resolve_checked`] —— 它把两种失败分成 `NoTable` 和 `Db`。
/// 现在没有任何生产代码调它（读信路径不该为诊断失败），它留给下一步：
/// 设置页 / 健康检查要知道「登记表到底跑起来了没有」，只能靠它。
pub fn resolve(conn: &Connection, addr: &Address) -> FromTrust {
    // ⚠️ `resolve_checked` 唯一的失败来源是查表；域判断那支永不报错
    resolve_checked(conn, addr).unwrap_or(FromTrust::Unknown)
}

/// 同 [`resolve`]，但**把失败分开报**。
///
/// # 为什么两种失败要分开
///
/// | `TrustError` | 意味着 | 该谁管 |
/// |---|---|---|
/// | `NoTable` | `mail_contact` 不在 —— 迁移没跑过 / 库是旧的 | **不是 bug**，降级就对 |
/// | `Db(..)` | 表在，但查不了 —— 列名改了 / 库损坏 | **是 bug**，静默降级会变成「所有人都未登记」 |
///
/// 合成一种的话，（b）的症状就是「登记了却不生效」而没有任何报错 ——
/// 那是我今天已经记过三次的那类失败：**把「查不到」编码成「没问题」**。
///
/// ⚠️ 它按**错误消息**（`no such table`）判，不按 `ErrorCode` ——
/// rusqlite 把 `SQLITE_ERROR` 同时用于「没有这张表」和一大票语法/约束问题，
/// 拿错误码当判据 ⇒ 任何 SQL 写错都会被误归成「表不存在」。
pub fn resolve_checked(conn: &Connection, addr: &Address) -> Result<FromTrust, TrustError> {
    // ⚠️ `domain()` 比较，**不是** `is_local()` —— 见模块文档那张表
    if addr.domain() == Channel::LEGION_DOMAIN {
        return Ok(FromTrust::Local {
            agent: addr.local_part().to_string(),
        });
    }

    let sql = format!("SELECT label FROM {CONTACT_TABLE} WHERE addr = ?1");
    let mut stmt = conn.prepare(&sql).map_err(|e| {
        if is_no_table(&e) {
            TrustError::NoTable
        } else {
            TrustError::Db(e.to_string())
        }
    })?;

    let key = addr.key();
    match stmt.query_row([key.as_str()], |r| r.get::<_, String>(0)) {
        Ok(label) => Ok(FromTrust::Registered { label }),
        // 表在、人不在 —— 这是「不认识他」，不是错误
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(FromTrust::Unknown),
        Err(e) => Err(TrustError::Db(e.to_string())),
    }
}

/// 查授信态时的两种失败。**不许合成一种** —— 见 [`resolve_checked`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustError {
    /// `mail_contact` 不在。迁移没跑过 / 库是旧的 —— **预期状态，不是 bug**。
    NoTable,
    /// 表在，但查不了。代码和库对不上 —— **这是 bug**。
    Db(String),
}

impl std::fmt::Display for TrustError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoTable => write!(
                f,
                "{} 表不在（迁移没跑过 / 库是旧的）—— 所有人都会是「未登记」",
                CONTACT_TABLE
            ),
            Self::Db(e) => write!(f, "{} 查不了：{e}", CONTACT_TABLE),
        }
    }
}

impl std::error::Error for TrustError {}

/// `db.with` 的闭包只认 `DbError` ⇒ 拿不到连接也归成 `Db`（它不是「不认识他」）。
impl From<legion_core::db::DbError> for TrustError {
    fn from(e: legion_core::db::DbError) -> Self {
        Self::Db(e.to_string())
    }
}

/// `no such table: mail_contact`
fn is_no_table(e: &rusqlite::Error) -> bool {
    let msg = e.to_string();
    msg.contains("no such table") && msg.contains(CONTACT_TABLE)
}

// ─────────────────────── 登记（写侧） ───────────────────────

/// 往名单里加一个人 / 改一个人的名字。
///
/// 没有界面之前，代码和手工 SQL 都走这一个入口 ——
/// 两份实现迟早漂，而「漂了」的表现是**登记了却还是显示未登记**。
pub fn remember(
    conn: &Connection,
    addr: &Address,
    label: &str,
    note: Option<&str>,
    at: &str,
) -> rusqlite::Result<()> {
    let sql = format!(
        "INSERT INTO {CONTACT_TABLE} (addr, label, note, created_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(addr) DO UPDATE SET label = excluded.label, note = excluded.note"
    );
    conn.execute(&sql, rusqlite::params![addr.key(), label, note, at])?;
    Ok(())
}

/// 从名单里去掉一个人。
///
/// ⚠️ 只删这一行，**不动历史信** —— 那些信照旧在，只是从此显示「未登记」。
/// 历史信里没有存快照（见模块文档「标记在读取时算」）。
pub fn forget(conn: &Connection, addr: &Address) -> rusqlite::Result<usize> {
    let sql = format!("DELETE FROM {CONTACT_TABLE} WHERE addr = ?1");
    conn.execute(&sql, [addr.key()])
}

// ─────────────────────── 投影：见过的地址（读侧） ───────────────────────

/// 投影里的一行 —— **邮局见过**的一个外部地址 + 它在授信名单上的状态。
///
/// # 它不是一张表
///
/// 「见过的地址」不落盘：它是 `mail_message.from_addr`（入站发件人）
/// ∪ `mail_recipient.addr`（出站收件人）按 [`Address::key`] 去重**现算**的。
/// 唯一落盘的名单仍然只有 [`CONTACT_TABLE`]（用户说的话）。
///
/// 为什么要有这个投影（#1283）：微信来的是 openid（`o9cq…@im.wechat`，32 个字符），
/// 让用户手打一串去「登记」根本不成其为入口。见过的人自己冒出来、
/// 点一行打个名字 —— 那才是界面能做的事。
///
/// # ⚠️ 比较口径 `addr` 是 `key()`，原文在 `raw`
///
/// 微信 openid 大小写敏感（schema v7）：拿 `key()` 回信，上游回 `-3 invalid arguments`。
/// `raw` 只在**和 `addr` 不一样**时才有值（v9 的纪律：v7 落下的 `addr_raw` 抄的就是
/// `key()` —— 非 NULL 不等于有原文）。
///
/// # ⚠️ `channel` 取**入站信**那一列的 `mail_message.channel`
///
/// 不是 [`Address::channel`]：那是后缀推断，`im.wechat` 会被猜成 `Email`。
/// 真机上那列写的是 `weixin`。只有出站过、没来过信的地址 ⇒ `None`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenAddress {
    /// `Address::key()`（local part 小写归一）—— 去重键，也是写回 [`CONTACT_TABLE`] 的键
    pub addr: String,
    /// 原文（`from_raw` / `addr_raw`，且 `<> addr`）；没有 ⇒ `None`（界面回落 `addr`）
    pub raw: Option<String>,
    /// ⭐ [`resolve_checked`] 算出来的 —— **单一真相**：界面 / 工具都不许自己拿 `label` 拼。
    pub trust: FromTrust,
    /// `mail_contact.note`（人给自己看的备注）
    pub note: Option<String>,
    /// 最近一封**入站信**的 `mail_message.channel`（真机上是 `weixin`）
    pub channel: Option<String>,
    /// 入站封数（以这个地址为发件人）
    pub received: u32,
    /// 出站封数（以这个地址为收件人）
    pub sent: u32,
    /// 最近一封（入站或出站）的 `created_at`（UTC RFC3339）。
    /// 只在名单里、见过 0 封 ⇒ `None`
    pub last_at: Option<String>,
}

/// ⭐ **见过的地址** —— 授信名单那张单的「投影」（#1283）。
///
/// 两路并起来按 `addr` 聚合：
///
/// | 来源 | 谁 |
/// |---|---|
/// | `mail_message.from_addr` | 入站信的**发件人** |
/// | `mail_recipient.addr` | 出站信的**收件人** |
///
/// 再并上 `mail_contact` 里已有的行（手工 SQL 插的、或信已经删了的登记要留着 ——
/// 不然设置页上看不到、也删不掉）。
///
/// 排除 `@legion.local`：家里人恒 `Local`，不需要登记；留在单里会让人以为要登记自己。
///
/// # ⚠️ 失败要报出来，不许退化成空列表
///
/// 「查不了」和「一个人都没来过」在界面上是两句完全不同的话。所以这里返回
/// `Result<…, TrustError>`，**不是** `Vec` 配一个 `.unwrap_or_default()` ——
/// 那会让用户看着空名单以为「真没人来过」。
///
/// # 排序
///
/// 最近来过信的在前（`last_at DESC`），没有信的排最后；同刻按 `addr`。
/// [`seen_addresses_conn`] 的 `Db` 口（IPC 走这个）—— 跟 `read::inbox` 同一套两层 Result：
/// 外层是「拿不到连接」，内层才是「查不了 / 表不在」。
pub fn seen_addresses(db: &Db) -> Result<Vec<SeenAddress>, TrustError> {
    db.with(|c| Ok(seen_addresses_conn(c)))?
}

/// 投影 SQL 的中间一行：`(addr, raw, channel, received, sent, last_at)`。
///
/// 单独起个名字是为了 `clippy::type_complexity` —— 六个元组下标早就够不清谁是谁了。
type ProjectedRow = (
    String,
    Option<String>,
    Option<String>,
    i64,
    i64,
    Option<String>,
);

/// 投影的实体（拿 `&Connection`）—— 单测和库内调用用这个。
pub fn seen_addresses_conn(conn: &Connection) -> Result<Vec<SeenAddress>, TrustError> {
    let db_err = |e: rusqlite::Error| TrustError::Db(e.to_string());

    // ⚠️ `MAX(raw)` 忽略 NULL ⇒ 同一个人有几封老信（`from_raw` 是 NULL）时
    //    仍然拿得到那条有原文的。
    // ⚠️ `channel` 走子查询：最近一封**入站信**的 `mail_message.channel`。
    //    不取 `Address::channel()`（后缀推断，见 `SeenAddress` 的文档）。
    const SQL: &str = "
        SELECT s.addr, s.raw,
               (SELECT m.channel FROM mail_message m
                 WHERE m.from_addr = s.addr
                 ORDER BY m.created_at DESC LIMIT 1) AS channel,
               s.received, s.sent, s.last_at
          FROM (
                SELECT addr,
                       MAX(raw)    AS raw,
                       SUM(is_in)  AS received,
                       SUM(is_out) AS sent,
                       MAX(at)     AS last_at
                  FROM (
                        SELECT from_addr AS addr,
                               CASE WHEN from_raw IS NOT NULL AND from_raw <> from_addr
                                    THEN from_raw END AS raw,
                               1 AS is_in, 0 AS is_out, created_at AS at
                          FROM mail_message
                        UNION ALL
                        SELECT r.addr AS addr,
                               CASE WHEN r.addr_raw IS NOT NULL AND r.addr_raw <> r.addr
                                    THEN r.addr_raw END AS raw,
                               0 AS is_in, 1 AS is_out, m.created_at AS at
                          FROM mail_recipient r
                          JOIN mail_message m ON m.id = r.message_id
                  )
                 GROUP BY addr
          ) s
    ";

    let mut stmt = conn.prepare(SQL).map_err(db_err)?;
    let raw_rows: Vec<ProjectedRow> = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;

    let mut out: Vec<SeenAddress> = Vec::with_capacity(raw_rows.len());
    for (addr, raw, channel, received, sent, last_at) in raw_rows {
        // ⚠️ 库里手改出来的脏 addr（parse 不了）跳过 —— 没有 `Address` 就没法算
        //    trust；编一个出来比不显示更糟。
        let Ok(a) = Address::parse(&addr) else {
            continue;
        };
        if a.domain() == Channel::LEGION_DOMAIN {
            continue;
        }
        // ⭐ trust 一律走 `resolve_checked`（单一真相）。`NoTable` / `Db` 都往上抛 ——
        //    这条路径是设置页，不是读信路径：这里要看得到「登记表到底跑起来没」。
        let trust = resolve_checked(conn, &a)?;
        out.push(SeenAddress {
            addr: a.key(),
            raw,
            trust,
            note: None,
            channel,
            received: received.max(0) as u32,
            sent: sent.max(0) as u32,
            last_at,
        });
    }

    // ── 并上 `mail_contact` 里已有的行（只在名单里、信里没见过）──
    let sql = format!("SELECT addr, note FROM {CONTACT_TABLE}");
    let mut stmt = conn.prepare(&sql).map_err(|e| {
        if is_no_table(&e) {
            TrustError::NoTable
        } else {
            TrustError::Db(e.to_string())
        }
    })?;
    let contacts: Vec<(String, Option<String>)> = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;

    for (addr, note) in contacts {
        let Ok(a) = Address::parse(&addr) else {
            continue;
        };
        if a.domain() == Channel::LEGION_DOMAIN {
            continue;
        }
        let key = a.key();
        match out.iter_mut().find(|x| x.addr == key) {
            Some(row) => row.note = note,
            None => {
                let trust = resolve_checked(conn, &a)?;
                out.push(SeenAddress {
                    addr: key,
                    raw: None,
                    trust,
                    note,
                    channel: None,
                    received: 0,
                    sent: 0,
                    last_at: None,
                });
            }
        }
    }

    // `Option<String>` 的序：None < Some ⇒ `b.cmp(a)` 让 Some 在前、None 在后，
    // 且 Some 之间是降序（最近的在前）。
    out.sort_by(|a, b| b.last_at.cmp(&a.last_at).then_with(|| a.addr.cmp(&b.addr)));
    Ok(out)
}

// ─────────────────────── 写侧：打标 / 去掉标（#1283） ───────────────────────

/// 打标时的输入错误（#1283 判据 9）。
///
/// 每一条都对应一句**能直接给用户看**的话 —— 不写成「参数错误」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelError {
    /// `addr` 根本不是个地址（`Address::parse` 失败）
    BadAddress(String),
    /// `addr` 不是 `key()` 形态（大小写没归一 / 带空白）—— 只认列表里那一行的串
    NotNormalized { given: String, expected: String },
    /// `label` 去空白之后是空的（名字是登记本身，空名字不是登记）
    EmptyLabel,
    /// 库报错
    Db(String),
}

impl std::fmt::Display for LabelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadAddress(a) => {
                write!(f, "`{a}` 不是合法地址 —— 只能在列表里点那一行来登记")
            }
            Self::NotNormalized { given, expected } => write!(
                f,
                "`{given}` 不是规范化后的地址（要的是 `{expected}`）—— 把列表里那一行原样传过来"
            ),
            Self::EmptyLabel => write!(f, "名字不能是空的 —— 这行字就是登记本身"),
            Self::Db(e) => write!(f, "{} 写不进去：{e}", CONTACT_TABLE),
        }
    }
}

impl std::error::Error for LabelError {}

impl From<legion_core::db::DbError> for LabelError {
    fn from(e: legion_core::db::DbError) -> Self {
        Self::Db(e.to_string())
    }
}

/// ⭐ 给一个见过的地址打标（**写侧唯一入口**，#1283）—— 设置页那条路走这里。
///
/// 校验之后调 [`remember`]（不新写 SQL）。`at` 由这里给（`id::now()` — UTC RFC3339）。
///
/// # 为什么 `addr` 必须是 `key()` 形态
///
/// `mail_contact.addr` 存的是 [`Address::key`]（local part 小写归一）。
/// 收下 `Xuan@QQ.com` 这种裸串会写成一行 `resolve()` 永远查不到的数据 ——
/// 症状是「明明登记了，却还显示未登记」，而且只有真人踩到才发现（#1062 判据 5）。
/// 设置页传的本来就是列表里那一行，天然就是 `key()`。
pub fn set_label(db: &Db, addr: &str, label: &str, note: Option<&str>) -> Result<(), LabelError> {
    let at = crate::id::now();
    db.with(|c| Ok(set_label_conn(c, addr, label, note, &at)))?
}

fn set_label_conn(
    conn: &Connection,
    addr: &str,
    label: &str,
    note: Option<&str>,
    at: &str,
) -> Result<(), LabelError> {
    let a = Address::parse(addr).map_err(|_| LabelError::BadAddress(addr.to_string()))?;
    let key = a.key();
    if key != addr {
        return Err(LabelError::NotNormalized {
            given: addr.to_string(),
            expected: key,
        });
    }
    let label = label.trim();
    if label.is_empty() {
        return Err(LabelError::EmptyLabel);
    }
    // 备注：去空白；空串当成没填（存 NULL，不是存一个空字符串）
    let note = note.map(str::trim).filter(|s| !s.is_empty());
    remember(conn, &a, label, note, at).map_err(|e| LabelError::Db(e.to_string()))?;
    Ok(())
}

/// 去掉一个人的标（**写侧唯一入口**）—— 走 [`forget`]。
///
/// ⚠️ 只删那一行标，历史信不动（`trust` 模块文档「标记在读取时算」）——
/// 删完那封信立刻回到「未登记」。
pub fn clear_label(db: &Db, addr: &str) -> Result<(), LabelError> {
    db.with(|c| Ok(clear_label_conn(c, addr)))?
}

fn clear_label_conn(conn: &Connection, addr: &str) -> Result<(), LabelError> {
    let a = Address::parse(addr).map_err(|_| LabelError::BadAddress(addr.to_string()))?;
    let key = a.key();
    if key != addr {
        return Err(LabelError::NotNormalized {
            given: addr.to_string(),
            expected: key,
        });
    }
    forget(conn, &a).map_err(|e| LabelError::Db(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::migrate;
    use legion_core::db::Db;

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    fn a(s: &str) -> Address {
        Address::parse(s).unwrap()
    }

    /// 三种态各一条，且**互不相等** —— 塌成一个值的回归会在这里红。
    #[test]
    fn three_states_are_distinct() {
        let db = fresh();
        db.with(|c| {
            remember(c, &a("laopo@qq.com"), "老婆", None, "2026-11-27T00:00:00Z").unwrap();
            assert_eq!(
                resolve(c, &a("xiaoyue@legion.local")),
                FromTrust::Local {
                    agent: "xiaoyue".to_string()
                }
            );
            assert_eq!(
                resolve(c, &a("laopo@qq.com")),
                FromTrust::Registered {
                    label: "老婆".to_string()
                }
            );
            assert_eq!(resolve(c, &a("stranger@qq.com")), FromTrust::Unknown);
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ 这条是模块文档那张表的护栏：`*.local` 里**只有 `legion.local` 恒可信**。
    ///
    /// 微信 adapter 的来信域是 `weixin.local`，`Scope::Local` 但**不是家里人**。
    /// 判据写成 `is_local()` ⇒ 这里第一行就红（家人 → Unknown 是错的方向，
    /// 真错的更严重：陌生人被升成家里人）。
    #[test]
    fn only_legion_local_counts_as_family() {
        let db = fresh();
        db.with(|c| {
            assert!(
                matches!(
                    resolve(c, &a("xiaoyue@legion.local")),
                    FromTrust::Local { .. }
                ),
                "legion.local 必须是家里人"
            );
            assert_eq!(
                resolve(c, &a("xuan@weixin.local")),
                FromTrust::Unknown,
                "weixin.local 不是家里人 —— 拿 is_local() 当判据就会把它升成 Local"
            );
            assert_eq!(
                resolve(c, &a("someone@fake.local")),
                FromTrust::Unknown,
                "任何别的 *.local 都不是家里人"
            );
            Ok(())
        })
        .unwrap();
    }

    /// E：表不存在 ⇒ 全 `Unknown`，不 panic、不拒收。
    #[test]
    fn missing_table_degrades_to_unknown() {
        let db = Db::open_in_memory().unwrap();
        // 故意**不跑** migrate：模拟「迁移没执行 / 库是旧的」
        db.with(|c| {
            assert_eq!(
                resolve(c, &a("laopo@qq.com")),
                FromTrust::Unknown,
                "表不存在时必须降级成 Unknown"
            );
            // 家里人那条不查表，所以表不在也照样认得出来
            assert!(matches!(
                resolve(c, &a("xiaoyue@legion.local")),
                FromTrust::Local { .. }
            ));
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ 「表不在」和「表坏了」**必须分得开**。
    ///
    /// `resolve` 把两者抹成同一个 `Unknown`（读信路径不该为诊断失败）——
    /// 那正是为什么要有 `resolve_checked`。
    ///
    /// 判据：造一张**叫 `mail_contact` 但没有 `label` 列**的表。
    /// 这时 `resolve_checked` 必须是 `Db(..)`（bug），**不是 `NoTable`**（老库）。
    /// 两者都降级成 `Unknown` 的话，症状是「所有人都未登记」而没有一行报错。
    #[test]
    fn checked_distinguishes_no_table_from_broken_table() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            // (a) 表根本不在
            assert_eq!(
                resolve_checked(c, &a("laopo@qq.com")),
                Err(TrustError::NoTable),
                "表不在 ⇒ NoTable（预期状态）"
            );

            // (b) 表在，但形状对不上
            c.execute("CREATE TABLE mail_contact (x TEXT)", [])?;
            match resolve_checked(c, &a("laopo@qq.com")) {
                Err(TrustError::Db(_)) => {}
                other => panic!("表坏了必须是 Db(..)，实际：{other:?}"),
            }
            Ok(())
        })
        .unwrap();
    }

    /// 家里人那条**不查表** —— 表坏了也照样认得出来。
    ///
    /// 判据是「故障面不会传导」：登记表挂了不该把家里人降成陌生人。
    /// （`resolve` 里那一段在 `resolve_checked` 的**前面**，这条守着顺序。）
    #[test]
    fn broken_table_does_not_affect_family() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            c.execute("CREATE TABLE mail_contact (x TEXT)", [])?;
            assert_eq!(
                resolve(c, &a("xuan@legion.local")),
                FromTrust::Local {
                    agent: "xuan".to_string()
                },
                "登记表坏了不该把家里人降成陌生人"
            );
            Ok(())
        })
        .unwrap();
    }

    /// #1062：`from_name` **永远不参与**可信判断。
    ///
    /// 判据是结构性的：`resolve` 的签名里根本没有 `from_name` 这一项。
    /// 这条测试守的是「将来有人给它加一个参数」。
    #[test]
    fn from_name_never_affects_trust() {
        let db = fresh();
        db.with(|c| {
            // 自称煊哥的陌生地址 —— 依然是 Unknown
            assert_eq!(resolve(c, &a("someone@qq.com")), FromTrust::Unknown);
            // 而真正家里人的名字不是自称来的，是地址域来的
            assert_eq!(
                resolve(c, &a("xuan@legion.local")),
                FromTrust::Local {
                    agent: "xuan".to_string()
                }
            );
            Ok(())
        })
        .unwrap();
    }

    /// 改 label 之后，**老地址立刻显示新名字** —— C1「单一真相」。
    ///
    /// ⚠️ 这条同时钉住了代价：历史信也显示新 label。
    /// 想要「当时的判断」就必须另存快照，那是另一个决定。
    #[test]
    fn label_change_is_visible_immediately() {
        let db = fresh();
        db.with(|c| {
            let addr = a("someone@qq.com");
            remember(c, &addr, "某个人", None, "2026-11-27T00:00:00Z").unwrap();
            assert_eq!(
                resolve(c, &addr),
                FromTrust::Registered {
                    label: "某个人".to_string()
                }
            );
            remember(c, &addr, "老婆", Some("改成真的了"), "2026-11-27T01:00:00Z").unwrap();
            assert_eq!(
                resolve(c, &addr),
                FromTrust::Registered {
                    label: "老婆".to_string()
                },
                "改名字必须立刻生效（读取时算，不是落库快照）"
            );
            Ok(())
        })
        .unwrap();
    }

    /// `remember` 是 upsert，不是 insert —— 第二次登记同一个地址不该报错。
    #[test]
    fn remember_is_upsert() {
        let db = fresh();
        db.with(|c| {
            let addr = a("someone@qq.com");
            remember(c, &addr, "A", None, "2026-11-27T00:00:00Z").unwrap();
            remember(c, &addr, "B", None, "2026-11-27T00:00:00Z").unwrap();
            let n: i64 = c.query_row("SELECT COUNT(*) FROM mail_contact", [], |r| r.get(0))?;
            assert_eq!(n, 1, "同一个地址只该有一行");
            Ok(())
        })
        .unwrap();
    }

    /// 去掉登记之后回到 `Unknown`，历史行（那封信）不受影响。
    #[test]
    fn forget_returns_to_unknown() {
        let db = fresh();
        db.with(|c| {
            let addr = a("someone@qq.com");
            remember(c, &addr, "某人", None, "2026-11-27T00:00:00Z").unwrap();
            assert!(resolve(c, &addr).is_known());
            assert_eq!(forget(c, &addr).unwrap(), 1);
            assert_eq!(resolve(c, &addr), FromTrust::Unknown);
            // 再删一次：0 行，不报错
            assert_eq!(forget(c, &addr).unwrap(), 0);
            Ok(())
        })
        .unwrap();
    }

    /// `label()` 三种**态**都要说人话，而且 `Unknown` **必须是显式的**。
    ///
    /// ⚠️ 名字曾经叫 `label_renders_all_three` —— 那个名字把两件事撞在一起了：
    /// 这里验的是**三个变体**的 Display，不是「名单里三行同 label」。后者见
    /// [`same_label_three_rows_all_resolve_to_it`]。改名的理由跟 #1062 判据③ 有关：
    /// 旧名字让人（包括本文件作者）读成「判据③ 已经测了」，实际没有。
    #[test]
    fn label_renders_three_states() {
        assert_eq!(
            FromTrust::Local {
                agent: "xiaoyue".into()
            }
            .label(),
            "家里人：xiaoyue"
        );
        assert_eq!(
            FromTrust::Registered {
                label: "老婆".into()
            }
            .label(),
            "登记：老婆"
        );
        assert_eq!(FromTrust::Unknown.label(), "未登记");
    }

    /// **同一人的多个账号 = 多行同 label。** 不需要 person 表、不需要 group。
    ///
    /// 这是 #1062 判据③ 的载体：「同一 label 三行 ⇒ 三条消息都 `Registered { label: "老婆" }`」。
    ///
    /// 修之前这条**没有测试**，而名字撞车掩盖了这一点（`label_renders_all_three`
    /// 看着像覆盖了「三行」，实际测的是三个变体）。占上一条测试的旧名在这里被改掉了。
    ///
    /// 三个地址必须真的不同人：不同通道、不同域。
    /// 只靠 `addr` 是主键这一条结构事实是不够的 —— 那只能证明「能存三行」，
    /// 证明不了「三行读回来都是那个人」。
    #[test]
    fn same_label_three_rows_all_resolve_to_it() {
        let db = fresh();
        db.with(|c| {
            let wx = a("o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat");
            let qq = a("laopo@qq.com");
            let wk = a("laopo@weixin.local");
            for addr in [&wx, &qq, &wk] {
                remember(c, addr, "老婆", None, "2026-11-27T00:00:00Z").unwrap();
            }

            // 三行真的都在（没有因为 label 相同被去重/覆盖）
            let n: i64 = c
                .query_row(&format!("SELECT COUNT(*) FROM {CONTACT_TABLE}"), [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(n, 3, "三行同 label 必须都存下来，不能被 label 去重");

            // 三条读回来都指向同一个人，但**地址各自保真**
            for addr in [&wx, &qq, &wk] {
                assert_eq!(
                    resolve(c, addr),
                    FromTrust::Registered {
                        label: "老婆".to_string()
                    },
                    "{} 没读到登记",
                    addr.key()
                );
            }
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ 地址存的是 `key()`（规范化后），不是原文。
    /// 大小写不同的域名必须命中同一行 —— 否则「登记了却还是未登记」。
    #[test]
    fn registration_is_keyed_by_normalized_address() {
        let db = fresh();
        db.with(|c| {
            remember(
                c,
                &a("Someone@QQ.COM"),
                "某人",
                None,
                "2026-11-27T00:00:00Z",
            )
            .unwrap();
            assert_eq!(
                resolve(c, &a("someone@qq.com")),
                FromTrust::Registered {
                    label: "某人".to_string()
                },
                "域名大小写不同必须命中同一条登记"
            );
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ **同一个人 = 完整地址相同，不是 local part 相同。**
    ///
    /// 这条守的是「两边一起错」：`remember` 存 `local_part`、`resolve` 也查
    /// `local_part`，两边一致 ⇒ 上面那条 `registration_is_keyed_by_normalized_address`
    /// （它只验大小写）照样全绿，而真正的事故是「`a@qq.com` 登记了，`a@gmail.com`
    /// 也被当成他」—— 换了个域名就是另一个人，却显示已登记。
    ///
    /// 变异测试里 M9 只破坏写那一半（只 remember 丢域名）会被一堆用例抓住；
    /// 但**两边一起丢**只有这一条能抓。所以这条不是锦上添花。
    #[test]
    fn different_domain_is_a_different_person() {
        let db = fresh();
        db.with(|c| {
            remember(
                c,
                &a("someone@qq.com"),
                "老婆",
                None,
                "2026-11-27T00:00:00Z",
            )
            .unwrap();
            assert_eq!(
                resolve(c, &a("someone@gmail.com")),
                FromTrust::Unknown,
                "同一个 local part、不同域名 —— 这是另一个人，不能被认成已登记"
            );
            // 对照组：真本人还是能认出来（防止这条断言靠「谁都认不出」通过）
            assert_eq!(
                resolve(c, &a("someone@qq.com")),
                FromTrust::Registered {
                    label: "老婆".to_string()
                },
                "对照组：本人必须仍然是已登记"
            );
            Ok(())
        })
        .unwrap();
    }

    // ─────────────────── 投影：见过的地址（#1283） ───────────────────

    /// 插一封信（只要 `seen_addresses` 用得到的那几列）。
    fn insert_msg(
        c: &Connection,
        id: &str,
        channel: &str,
        from_addr: &str,
        from_raw: Option<&str>,
        created_at: &str,
    ) -> rusqlite::Result<()> {
        c.execute(
            "INSERT INTO mail_thread (id, channel, created_at, last_at) VALUES (?1, ?2, ?3, ?3)",
            rusqlite::params![format!("th_{id}"), channel, created_at],
        )?;
        c.execute(
            "INSERT INTO mail_message (id, thread_id, channel, from_addr, from_raw, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                id,
                format!("th_{id}"),
                channel,
                from_addr,
                from_raw,
                created_at
            ],
        )?;
        Ok(())
    }

    /// 给某封信插一个收件人（出站那一路的来源）。
    fn insert_recipient(
        c: &Connection,
        message_id: &str,
        addr: &str,
        addr_raw: Option<&str>,
    ) -> rusqlite::Result<()> {
        c.execute(
            "INSERT INTO mail_recipient (message_id, addr, addr_raw, role) VALUES (?1, ?2, ?3, 'to')",
            rusqlite::params![message_id, addr, addr_raw],
        )?;
        Ok(())
    }

    /// 判据 1：投影 = 入站发件人 ∪ 出站收件人，按 `key()` 去重 ——
    /// 同一个人收过 1 封、发过 1 封 ⇒ **一行**，两个计数分开。
    #[test]
    fn projection_unions_both_sides_and_dedups_by_key() {
        let db = fresh();
        db.with(|c| {
            insert_msg(
                c,
                "m_in",
                "weixin",
                "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat",
                Some("o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat"),
                "2026-12-20T14:03:37Z",
            )?;
            insert_msg(
                c,
                "m_out",
                "legion",
                "xiaoyue@legion.local",
                None,
                "2026-12-20T14:05:00Z",
            )?;
            insert_recipient(c, "m_out", "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat", None)?;

            let rows = seen_addresses_conn(c).expect("投影不该失败");
            assert_eq!(rows.len(), 1, "同一个人只能是一行：{rows:?}");
            let r = &rows[0];
            assert_eq!(r.addr, "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat");
            assert_eq!(r.received, 1);
            assert_eq!(r.sent, 1);
            assert_eq!(r.trust, FromTrust::Unknown, "没登记过 ⇒ Unknown");
            assert_eq!(r.last_at.as_deref(), Some("2026-12-20T14:05:00Z"));
            // ⭐ 通道取的是入站信那一列（weixin），不是 `Address::channel()` 猜的 Email
            assert_eq!(r.channel.as_deref(), Some("weixin"));
            Ok(())
        })
        .unwrap();
    }

    /// 判据 2：`legion.local` 不在单里 —— 家里人恒 `Local`，不需要登记；
    /// 留在名单里会让人以为要登记自己。
    #[test]
    fn projection_excludes_legion_local() {
        let db = fresh();
        db.with(|c| {
            insert_msg(
                c,
                "m1",
                "legion",
                "ade@legion.local",
                None,
                "2026-12-20T14:00:00Z",
            )?;
            insert_recipient(c, "m1", "xiaoyue@legion.local", None)?;
            assert!(
                seen_addresses_conn(c).expect("投影不该失败").is_empty(),
                "legion.local 不该出现在名单里"
            );
            Ok(())
        })
        .unwrap();
    }

    /// 判据 3：`raw` 只在**真的和 key 不一样**时才有值（v9 的纪律）。
    #[test]
    fn projection_raw_only_when_it_differs_from_the_key() {
        let db = fresh();
        db.with(|c| {
            insert_msg(
                c,
                "m1",
                "weixin",
                "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat",
                Some("o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat"),
                "2026-12-20T14:00:00Z",
            )?;
            insert_msg(
                c,
                "m2",
                "weixin",
                "lower@im.wechat",
                Some("lower@im.wechat"),
                "2026-12-20T14:01:00Z",
            )?;
            let rows = seen_addresses_conn(c).expect("投影不该失败");
            let wx = rows
                .iter()
                .find(|r| r.addr.starts_with("o9cq"))
                .expect("缺微信那行");
            assert_eq!(
                wx.raw.as_deref(),
                Some("o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat")
            );
            let lower = rows
                .iter()
                .find(|r| r.addr == "lower@im.wechat")
                .expect("缺小写那行");
            assert_eq!(lower.raw, None, "原文 == key 时不算原文（v7 落下的那种行）");
            Ok(())
        })
        .unwrap();
    }

    /// 判据 4/5：`trust` 就是 `resolve` 的结果（单一真相），不是自己拿 `label` 拼的。
    #[test]
    fn projection_trust_comes_from_resolve() {
        let db = fresh();
        db.with(|c| {
            remember(
                c,
                &a("laopo@qq.com"),
                "老婆",
                Some("产品群里的那个"),
                "2026-12-20T00:00:00Z",
            )?;
            insert_msg(
                c,
                "m1",
                "imap",
                "laopo@qq.com",
                None,
                "2026-12-20T14:00:00Z",
            )?;
            let rows = seen_addresses_conn(c).expect("投影不该失败");
            let r = rows
                .iter()
                .find(|r| r.addr == "laopo@qq.com")
                .expect("缺那一行");
            assert_eq!(r.trust, resolve(c, &a("laopo@qq.com")));
            assert_eq!(
                r.trust,
                FromTrust::Registered {
                    label: "老婆".to_string()
                }
            );
            assert_eq!(r.note.as_deref(), Some("产品群里的那个"));

            // 改个名字 ⇒ 同一张投影立刻跟着变（没有第二次缓存）
            remember(c, &a("laopo@qq.com"), "太太", None, "2026-12-20T00:00:00Z")?;
            let rows = seen_addresses_conn(c).expect("投影不该失败");
            let r = rows
                .iter()
                .find(|r| r.addr == "laopo@qq.com")
                .expect("缺那一行");
            assert_eq!(
                r.trust,
                FromTrust::Registered {
                    label: "太太".to_string()
                }
            );
            assert_eq!(r.note, None, "note 跟着 remember 的入参走");
            Ok(())
        })
        .unwrap();
    }

    /// 判据 6：只在 `mail_contact` 里、一封信用都没有的行也要出现 ——
    /// 手工 SQL 插的、或者信删了的登记，看不到也就删不掉。
    #[test]
    fn projection_keeps_registered_rows_without_any_mail() {
        let db = fresh();
        db.with(|c| {
            remember(c, &a("old@qq.com"), "老朋友", None, "2026-11-30T00:00:00Z")?;
            let rows = seen_addresses_conn(c).expect("投影不该失败");
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].addr, "old@qq.com");
            assert_eq!(rows[0].received, 0);
            assert_eq!(rows[0].sent, 0);
            assert_eq!(rows[0].last_at, None);
            assert_eq!(rows[0].channel, None);
            assert_eq!(rows[0].trust, resolve(c, &a("old@qq.com")));
            Ok(())
        })
        .unwrap();
    }

    /// 排序：最近来过信的在前；没见过信的排最后。
    #[test]
    fn projection_orders_by_last_activity() {
        let db = fresh();
        db.with(|c| {
            insert_msg(
                c,
                "m1",
                "imap",
                "early@qq.com",
                None,
                "2026-12-01T00:00:00Z",
            )?;
            insert_msg(c, "m2", "imap", "late@qq.com", None, "2026-12-20T00:00:00Z")?;
            remember(
                c,
                &a("never@qq.com"),
                "只在名单里",
                None,
                "2026-11-01T00:00:00Z",
            )?;
            let rows = seen_addresses_conn(c).expect("投影不该失败");
            let order: Vec<&str> = rows.iter().map(|r| r.addr.as_str()).collect();
            assert_eq!(order, vec!["late@qq.com", "early@qq.com", "never@qq.com"]);
            Ok(())
        })
        .unwrap();
    }

    /// 判据 10：**查不了 ≠ 空列表** —— 两种失败都要变成 `Err`，不许退成 `Ok(vec![])`。
    #[test]
    fn projection_never_turns_a_failure_into_an_empty_list() {
        // (a) 库根本没迁过表 —— 空库不是「没人来过」
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            assert!(seen_addresses_conn(c).is_err(), "没迁表的库不能返回空列表");
            Ok(())
        })
        .unwrap();

        // (b) 信表都在、`mail_contact` 没了 ⇒ NoTable（跟 resolve_checked 同一套分类）
        let db = fresh();
        db.with(|c| {
            c.execute("DROP TABLE mail_contact", [])?;
            match seen_addresses_conn(c) {
                Err(TrustError::NoTable) => Ok(()),
                other => panic!("应该是 TrustError::NoTable，收到 {other:?}"),
            }
        })
        .unwrap();
    }

    /// 判据 9：非法 `addr` / 空 `label` 被拒 —— 而且拒的时候库里什么都没多。
    #[test]
    fn set_label_rejects_bad_input_and_writes_nothing() {
        let db = fresh();
        // 不是地址
        let e = set_label(&db, "不是地址", "老婆", None).unwrap_err();
        assert!(matches!(e, LabelError::BadAddress(_)), "{e}");
        // 不是 key 形态（大写没归一）—— 只认列表里那一行的串
        let e = set_label(&db, "Laopo@QQ.com", "老婆", None).unwrap_err();
        match &e {
            LabelError::NotNormalized { expected, .. } => assert_eq!(expected, "laopo@qq.com"),
            other => panic!("应该是 NotNormalized，收到 {other:?}"),
        }
        // 空 / 只有空白的名字
        assert_eq!(
            set_label(&db, "laopo@qq.com", "   ", None).unwrap_err(),
            LabelError::EmptyLabel
        );
        db.with(|c| {
            let n: i64 = c.query_row("SELECT COUNT(*) FROM mail_contact", [], |r| r.get(0))?;
            assert_eq!(n, 0, "被拒的写入不许在库里留下东西");
            Ok(())
        })
        .unwrap();
    }

    /// 打标 ⇒ 那一行变 `Registered`；`clear_label` ⇒ 回到 `Unknown`（判据 6）。
    #[test]
    fn set_and_clear_label_round_trip() {
        let db = fresh();
        let key = "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat";
        db.with(|c| {
            insert_msg(c, "m1", "weixin", key, None, "2026-12-20T14:00:00Z")?;
            Ok(())
        })
        .unwrap();

        // 名字两边的空白会被削掉；备注同理，空串当没填（NULL）
        set_label(&db, key, "  老婆 ", Some("  ")).unwrap();
        let rows = seen_addresses(&db).expect("投影不该失败");
        assert_eq!(
            rows[0].trust,
            FromTrust::Registered {
                label: "老婆".to_string()
            }
        );
        assert_eq!(rows[0].note, None, "备注全是空白 ⇒ 存 NULL");
        db.with(|c| {
            let at: String = c.query_row(
                "SELECT created_at FROM mail_contact WHERE addr = ?1",
                [key],
                |r| r.get(0),
            )?;
            assert!(at.ends_with('Z'), "created_at 存 UTC RFC3339，收到 {at:?}");
            Ok(())
        })
        .unwrap();

        clear_label(&db, key).unwrap();
        let rows = seen_addresses(&db).expect("投影不该失败");
        assert_eq!(rows.len(), 1, "去标只删标，不删见过的地址");
        assert_eq!(rows[0].trust, FromTrust::Unknown);
    }

    /// 同一个人只是大小写不同的串 = 同一个人：`Laopo@qq.com` 被搢下来（NotNormalized），
    /// 规范后的 `laopo@qq.com` 打标之后，大写原文那个地址也看得出是登记过的。
    /// #1062 判据 5 这条规矩在投影里同样成立。
    #[test]
    fn label_keyed_by_normalized_address_shows_on_the_raw_spelling() {
        let db = fresh();
        db.with(|c| {
            insert_msg(
                c,
                "m1",
                "imap",
                "laopo@qq.com",
                Some("Laopo@QQ.com"),
                "2026-12-20T14:00:00Z",
            )?;
            Ok(())
        })
        .unwrap();
        set_label(&db, "laopo@qq.com", "老婆", None).unwrap();
        let rows = seen_addresses(&db).expect("投影不该失败");
        assert_eq!(
            rows[0].trust,
            FromTrust::Registered {
                label: "老婆".to_string()
            },
            "登记了就应该看到，不管原文怎么拼"
        );
        assert_eq!(rows[0].raw.as_deref(), Some("Laopo@QQ.com"));
    }
}
