//! **把信交出去** —— 泵（期 1）唯一会碰的那一层。
//!
//! ## 三件事，不是一个 `deliver_pack()`
//!
//! ```text
//! pack()           挑出这一批 → 生成 pack_id → ⚠️ 一行都不改
//!   ↓  （调用方把它交给宿主：Deliverer::submit）
//! mark_delivered() 交成功了 → 打 pack_id + delivered_at + attempts+1
//! mark_failed()    交失败了 → attempts+1 + next_try_at 退避 + last_error
//! ```
//!
//! 拆成三个的原因只有一个：**「交出去」是宿主的事，不是库的事。**
//! `legion-mail` 不依赖 `AgentHost`，所以它只能负责「挑」和「记账」；
//! 中间那一步由泵做，而泵在 `legion-ides` 里 —— 这就是「可独立测试」那条判据的落点。
//!
//! ## ⚠️ 为什么是「先交出去，再标已投」，不是反过来
//!
//! 两种情况都可能在崩溃/断电时发生，只能选一个：
//!
//! | 顺序 | 崩在中间的后果 | 谁看得见 |
//! |---|---|---|
//! | 先标后交 | 行里写着 `delivered`，agent **从没见过**这封信 | ❌ 谁都看不见（静默丢失） |
//! | **先交后标**（本实现） | agent 收到两次同一封信 | ✅ agent 自己看得见 |
//!
//! **选可见的那个。** 静默丢失是最坏的一类失败：界面、日志、`inbox` 全无异常，
//! 而消息就是没了。重复投递则是自愈的 —— agent 读到两条一样的，自己就知道。
//!
//! 代价说清楚：同一批在「提交成功」到「标记落库」之间的极短窗口里崩溃，
//! 下次会重投一次。这个窗口是进程内的两次函数调用，比一次网络往返小得多。
//!
//! ## `attempts` 的语义
//!
//! **成败都算一次。** 所以 `attempts = 3 && state = 'delivered'` 读作
//! 「失败了两次、第三次投出去了」。只记失败次数会丢掉「投了几次才成」这个信息，
//! 而排查投递问题时最想知道的恰好是这个。
//!
//! ## 退避与 `pending()`
//!
//! `mark_failed` 写 `next_try_at`，[`crate::read::pending_at`] 读它。
//! 两边必须都动 —— 只写不读等于退避不存在（每轮立刻重试，退避名存实亡）；
//! 只读不写等于第一次失败就永远卡住。这一对判据由 `backoff_blocks_retry` 钉住。

use legion_core::db::{Db, DbError};
use rusqlite::{params, Connection};

use crate::address::{Address, Channel};
use crate::id::{epoch_now, new_id, rfc3339};
use crate::post::Disposition;
use crate::read::{pending_at, PendingItem, ReadError};

/// 一次最多打包多少封。
///
/// 泵叫醒 agent 时会把这些信的**摘要**塞进 turn，条数直接决定这一轮的上下文成本。
pub const DEFAULT_PACK_LIMIT: usize = 20;

/// 硬顶 —— 跟 [`crate::read::MAX_INBOX_LIMIT`] 同一个理由：
/// 一次拉太多，事故发生的样子是「一次很正常的调用」。
pub const MAX_PACK_LIMIT: usize = 200;

/// `last_error` 最多存多少字符。
///
/// 错误串可能带着整段 SQL 和参数（几千字符）。不截的话，
/// 一封反复失败的信会把这几个字段撑成几百 KB，而且每次重试都再写一遍。
pub const MAX_ERROR_CHARS: usize = 500;

// ─────────────────────── 投递包 ───────────────────────

/// 一批「这次要交给某个 agent 的信」。
///
/// ⚠️ 它只是**快照**，不是认领 —— [`pack`] 生成它的时候没有改任何一行。
#[derive(Debug, Clone)]
pub struct DeliveryPack {
    /// 这一批的标记，落到 `mail_recipient.pack_id`。
    /// agent 被叫醒后可以凭它精确读出「这次带进来的那几封」。
    pub pack_id: String,
    /// 投给谁
    pub addr: Address,
    /// 打包时刻（UTC RFC3339）—— `pack_id` 是随机的，不承担时间语义，所以单独记
    pub packed_at: String,
    pub items: Vec<PendingItem>,
}

impl DeliveryPack {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// 这批里的消息 id（顺序跟 `items` 一致）。
    pub fn message_ids(&self) -> Vec<&str> {
        self.items.iter().map(|i| i.message_id.as_str()).collect()
    }
}

// ─────────────────────── 错误 ───────────────────────

#[derive(Debug)]
pub enum DeliverError {
    /// `pack()` 挑中的某一行，在标记时已经不是 `queued` 了。
    ///
    /// 只可能是：两个泵同时在不同窗口跑（legion 双开），或者有人手改了库。
    /// **必须报出来** —— 静默跳过的话，这封信会从「待投」直接消失。
    ClaimLost(String),
    Db(DbError),
    Read(ReadError),
}

impl std::fmt::Display for DeliverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeliverError::ClaimLost(id) => write!(
                f,
                "信 {id} 在标记投递时已经不在待投队列里 —— 有另一个泵在跑，或者库被人手改过"
            ),
            DeliverError::Db(e) => write!(f, "{e}"),
            DeliverError::Read(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for DeliverError {}

impl From<DbError> for DeliverError {
    fn from(e: DbError) -> Self {
        DeliverError::Db(e)
    }
}

impl From<rusqlite::Error> for DeliverError {
    fn from(e: rusqlite::Error) -> Self {
        DeliverError::Db(DbError::from(e))
    }
}

impl From<ReadError> for DeliverError {
    fn from(e: ReadError) -> Self {
        DeliverError::Read(e)
    }
}

// ────────────────── ⓪ 谁该被叫醒 ──────────────────

/// **谁现在有信可投** —— 泵自己问库，**不由调用方给名单**。
///
/// # 为什么这件事不能让调用方做
///
/// 上一版的 `tick(db, deliverer, addrs, now)` 把「投给谁」当参数。调用方只有
/// 两种拿名单的办法，**两种都错，而且都不报错**：
///
/// | 做法 | 后果 |
/// |---|---|
/// | 遍历所有 profile | 没信的人也被叫醒 —— 一次 LLM turn 白烧 |
/// | 只投「正开着的」（用户在看的） | **用户得手动切过去才收得到** ⇒ 传呼中心退化成一个传话筒 |
///
/// 而真正的语义是「**消息驱动行动**」：有多少封信、就醒多少个人。
/// 这句话的仓储存量形式恰好是一句 SQL —— 不需要知道有几个人在册、谁在看谁。
///
/// # 口径
///
/// - 只取 `state = 'queued'`：投出去的（`delivered`）不该再把人叫醒
/// - 跳过还在退避期的（`next_try_at > at`）：退避中的人第二轮不该被问第二次
/// - `DISTINCT`：同一个人被 cc 了五封，只叫一次
/// - 按 `addr` 升序：日志和测试要有确定顺序
///
/// ⚠️ 返回的地址是**规范化后的**（`Address::key()` 写进库的那份）。原样大小写
/// 丢了 —— 但唤醒只要认得出是谁，显示用的原串在信头里。
pub fn who_has_mail(db: &Db, at: &str) -> Result<Vec<Address>, DeliverError> {
    if !crate::read::valid_rfc3339_utc(at) {
        return Err(ReadError::BadSince(at.to_string()).into());
    }
    let at = at.to_string();
    db.with(|c| Ok(who_has_mail_conn(c, &at)))?
        .map_err(DeliverError::from)
}

fn who_has_mail_conn(c: &Connection, at: &str) -> Result<Vec<Address>, ReadError> {
    // ⚠️ 这里必须跟 `read::pending_conn` **同一套过滤**。两条查询各自维护的话，
    //    症状是「泵把这个人叫醒，包里却一件东西都没有」—— 而 `skipped_idle`
    //    会被当成「两个泵同时在跑」的异常信号，排查方向完全错。
    //
    // ⚠️ **只取本机直投通道（`legion.local`）的地址。**
    //
    //    给 `shiguan@qq.com` 发一封信，那行也是 `queued` —— 但它该由 email adapter
    //    投，不该由泵叫醒一个 email 服务器。不加这条过滤，泵会每 60 秒失败一次、
    //    永远失败，而日志里看起来像「这封信投不出去」。
    //
    //    期 2 / 期 3 接 adapter 时，这条过滤要变成「按通道注册表选投递者」。
    let local_suffix = format!("%@{}", Channel::LEGION_DOMAIN);
    let mut stmt = c.prepare(
        "SELECT DISTINCT r.addr FROM mail_recipient r
           JOIN mail_message m ON m.id = r.message_id
           JOIN mail_thread  t ON t.id = m.thread_id
          WHERE r.state = 'queued'
            -- ⚠ 这两个值不许写成字面量（见 `post::THREAD_OPEN`）
            AND m.disposition = ?3
            AND t.state = ?4
            AND r.addr LIKE ?2
            AND (r.next_try_at IS NULL OR r.next_try_at <= ?1)
          ORDER BY r.addr ASC",
    )?;
    let iter = stmt.query_map(
        params![
            at,
            local_suffix,
            crate::post::Disposition::Reply.as_str(),
            crate::post::THREAD_OPEN
        ],
        |r| r.get::<_, String>(0),
    )?;
    let mut out = Vec::new();
    for raw in iter {
        // ⚠️ 解析失败**要报**，不能跳过。跳过的含义是「这些信永远投不出去，
        //    而没人知道」——那就是我们一直在防的静默丢失。
        //    这个串是 `post()` 从合法 Address 写进去的，解不出只能是库被人手改了。
        out.push(crate::read::parse_addr(&raw?)?);
    }
    Ok(out)
}

// ─────────────────────── ① 打包 ───────────────────────

/// 挑出这个人当前该投的一批信，**不改任何一行**。
///
/// - 只挑 `queued`
/// - 跳过还在退避期的（`next_try_at > at`）
/// - 按 `created_at` 升序 —— 先来的先投，跟人读邮件的顺序一致
///
/// 返回空包不是错误：泵看到 `is_empty()` 就该什么都不做。
pub fn pack(db: &Db, addr: &Address, at: &str, limit: usize) -> Result<DeliveryPack, DeliverError> {
    let limit = limit.clamp(1, MAX_PACK_LIMIT);
    let items = pending_at(db, addr, at, limit)?;
    Ok(DeliveryPack {
        pack_id: new_id("p_"),
        addr: addr.clone(),
        packed_at: at.to_string(),
        items,
    })
}

// ─────────────────────── ② 交成功 → 标记 ───────────────────────

/// 这批已经交给宿主了 → 逐行标记 `delivered`。
///
/// **一个事务**：要么这一批全标上，要么一行都不动。
/// 半批标上的话，重投时会出现「同一批里一半重复一半不重复」——
/// 比整批重投更难查。
///
/// 返回标记的行数（应当等于 `pack.len()`）。
pub fn mark_delivered(db: &Db, pack: &DeliveryPack) -> Result<usize, DeliverError> {
    mark_delivered_at(db, pack, epoch_now())
}

/// 同上，但**时刻由调用方给**。
///
/// ⚠️ 泵必须用这个而不是 [`mark_delivered`]：一轮 tick 里的所有时间戳要来自
/// **同一个时刻**。混着用（挑信用参数、落账用墙钟）在测试里会变成
/// 「模拟时间已过去 60 秒，而库里的退避时刻才刚开始」—— 测试于是验不了任何东西。
pub fn mark_delivered_at(
    db: &Db,
    pack: &DeliveryPack,
    at_secs: i64,
) -> Result<usize, DeliverError> {
    if pack.is_empty() {
        return Ok(0);
    }
    db.with(|c| Ok(mark_delivered_tx(c, pack, at_secs)))?
}

fn mark_delivered_tx(
    c: &Connection,
    pack: &DeliveryPack,
    at_secs: i64,
) -> Result<usize, DeliverError> {
    let tx = c.unchecked_transaction()?;
    let ts = rfc3339(at_secs);
    let mut n = 0usize;
    for item in &pack.items {
        let rows = tx.execute(
            "UPDATE mail_recipient
                SET state = 'delivered', delivered_at = ?1, pack_id = ?2,
                    attempts = attempts + 1, last_error = NULL
              WHERE message_id = ?3 AND addr = ?4 AND state = 'queued'",
            params![ts, pack.pack_id, item.message_id, item.addr.key()],
        )?;
        if rows != 1 {
            // ⚠️ 在事务里 return 会把 tx drop 掉 —— rusqlite 的默认 drop 行为是回滚，
            //    所以这里不需要手写 rollback。但为了读代码的人不用猜，显式写一次。
            tx.rollback()?;
            return Err(DeliverError::ClaimLost(item.message_id.clone()));
        }
        n += 1;
    }
    tx.commit()?;
    Ok(n)
}

// ─────────────────────── ②-b 不唤醒的送达 ───────────────────────

/// 把**不会唤醒任何人**的信静默送达 —— 直接标 `delivered`，不经过宿主。
///
/// # 为什么需要这一步
///
/// 「不唤醒」和「不送达」不是一回事。我第一版把它们写成了一回事：
///
/// | | 唤醒 | 送达（`inbox` 读得到） |
/// |---|---|---|
/// | `reply` | ✅ | ✅（走 [`pack`] + 宿主） |
/// | `ack` / `over` | ❌ | ✅（本函数） |
/// | 串已关 | ❌ | ✅（本函数） |
///
/// 写成「不唤醒 = 不投」的后果：那些信永远停在 `queued`，
/// 而 `inbox` 只读 `delivered` ⇒ **收件人永远看不到「他说完了」**，
/// 于是照常再回一封。闸门装了、白装。
///
/// # 为什么不需要宿主
///
/// 宿主那一步（`Deliverer::submit`）的职责是「起一轮 turn，把摘要塞进 prompt」。
/// 这批信不该起 turn ⇒ 没有要提交给模型的东西 ⇒ 库里改个状态就够了。
///
/// # 为什么仍然给 `pack_id`
///
/// `inbox` 可以按批读（`pack_id` 筛）。没有 `pack_id` 的话，这批信在
/// 「按批看」的视角里等于不存在 —— 而它们明明已经到手了。
///
/// 返回：本次送达的**行数**（一封多人算多行，跟 `mark_delivered` 一个口径）。
pub fn settle_silent(db: &Db, at_secs: i64) -> Result<usize, DeliverError> {
    let ts = rfc3339(at_secs);
    let pack_id = new_id("p_silent_");
    db.with(|c| Ok(settle_silent_tx(c, &ts, &pack_id)))?
        .map_err(DeliverError::from)
}

fn settle_silent_tx(c: &Connection, ts: &str, pack_id: &str) -> Result<usize, ReadError> {
    let tx = c.unchecked_transaction()?;

    // 选出来再逐行改 —— 不在一个 `UPDATE ... WHERE` 里写子查询，
    // 因为「本批到底改了几行」和「哪些行」都得说得出。
    let rows: Vec<(String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT r.message_id, r.addr
               FROM mail_recipient r
               JOIN mail_message m ON m.id = r.message_id
               JOIN mail_thread  t ON t.id = m.thread_id
              WHERE r.state = 'queued'
                -- ⚠ 退避中的不动：那是**交失败过**的，得按退避节奏重试。
                --    把它们当「不用叫醒」静默送达，等于把交失败洗成交成功。
                AND (r.next_try_at IS NULL OR r.next_try_at <= ?1)
                -- ⚠ 这两个值不许写成字面量（见 `post::THREAD_CLOSED`）
                AND (m.disposition != ?2 OR t.state = ?3)",
        )?;
        let iter = stmt.query_map(
            params![ts, Disposition::Reply.as_str(), crate::post::THREAD_CLOSED],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        iter.collect::<rusqlite::Result<Vec<_>>>()?
    };

    let mut n = 0usize;
    for (mid, addr) in rows {
        n += tx.execute(
            "UPDATE mail_recipient
                SET state = 'delivered', delivered_at = ?1, pack_id = ?2,
                    attempts = attempts + 1, last_error = NULL
              WHERE message_id = ?3 AND addr = ?4 AND state = 'queued'",
            params![ts, pack_id, mid, addr],
        )?;
    }
    tx.commit()?;
    Ok(n)
}

// ─────────────────────── ③ 交失败 → 退避 ───────────────────────

/// 交给宿主失败 → 这批发回 `queued`，记一次失败和下次可重试时刻。
///
/// `state` 本来就是 `queued`（[`pack`] 没动过它），所以这里**只写记账字段**。
/// 仍然带上 `state = 'queued'` 的守卫：万一这一批已经被别的泵投出去了，
/// 不能被这条失败记录覆盖成「可重投」。
pub fn mark_failed(
    db: &Db,
    pack: &DeliveryPack,
    err: &str,
    retry_after_secs: i64,
) -> Result<usize, DeliverError> {
    mark_failed_at(db, pack, epoch_now(), err, retry_after_secs)
}

/// 同上，但**时刻由调用方给**（理由同 [`mark_delivered_at`]）。
pub fn mark_failed_at(
    db: &Db,
    pack: &DeliveryPack,
    at_secs: i64,
    err: &str,
    retry_after_secs: i64,
) -> Result<usize, DeliverError> {
    if pack.is_empty() {
        return Ok(0);
    }
    db.with(|c| Ok(mark_failed_tx(c, pack, at_secs, err, retry_after_secs)))?
}

fn mark_failed_tx(
    c: &Connection,
    pack: &DeliveryPack,
    at_secs: i64,
    err: &str,
    retry_after_secs: i64,
) -> Result<usize, DeliverError> {
    let tx = c.unchecked_transaction()?;
    // 负数没有意义，而且会让 next_try_at 落到过去 —— 退避静默失效。夹到 0。
    let next_try = rfc3339(at_secs + retry_after_secs.max(0));
    let err = truncate(err, MAX_ERROR_CHARS);
    let mut n = 0usize;
    for item in &pack.items {
        let rows = tx.execute(
            "UPDATE mail_recipient
                SET attempts = attempts + 1, next_try_at = ?1, last_error = ?2
              WHERE message_id = ?3 AND addr = ?4 AND state = 'queued'",
            params![next_try, err, item.message_id, item.addr.key()],
        )?;
        if rows != 1 {
            tx.rollback()?;
            return Err(DeliverError::ClaimLost(item.message_id.clone()));
        }
        n += 1;
    }
    tx.commit()?;
    Ok(n)
}

/// 按**字符**截断，不是按字节 —— 按字节切会把中文切在半个字符上。
fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_counts_chars_not_bytes() {
        // 500 个汉字是 1500 字节。按字节切会切出半个字（派生出非法 UTF-8）。
        let s = "错".repeat(600);
        let cut = truncate(&s, MAX_ERROR_CHARS);
        assert_eq!(cut.chars().count(), MAX_ERROR_CHARS + 1); // +1 是省略号
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn short_error_is_untouched() {
        assert_eq!(truncate("连不上", 10), "连不上");
    }
}
