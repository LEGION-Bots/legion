//! **把信交出去** —— 泵（期 1）唯一会碰的那一层。
//!
//! ## 三件事，不是一个 `deliver_pack()`
//!
//! ```text
//! pack()           挑出这一批 → 生成 pack_id → ⚠️ 一行都不改
//!   ↓  （调用方把它交给宿主：Deliverer::submit）
//! mark_delivered() 交成功了 → 打 pack_id + delivered_at + attempts+1
//! mark_failed()    交失败了 → attempts+1 + next_try_at 退避；到上限转 failed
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
//!
//! ## 死信必须自己停下来
//!
//! 光有退避**不够**：一封永远投不出去的信会以固定心跳一直重试，永不停止，
//! 也永不告诉任何人。2026-11-28 清出来的那批就是这个形状 ——
//! 最早一封空转了 **54.8 小时 / 2079 次**，全程没人知道（#1182 / #1189）。
//!
//! 所以 `mark_failed` 除了排下一次，还要问一句：**这封是不是该放弃了**
//!（[`RetryPolicy::max_attempts`]）。到顶就同一条 UPDATE 里把 `state` 写 `failed`
//! 并把 `next_try_at` 置 `NULL`。
//!
//! ⚠️ **转 `failed` 之后没人会因此收到通知** —— 那是 #1183（失败对发件人可见），
//! 不在本层。本层只负责「不再空转」，以及把原因留在 `last_error` 里可查。
//!
//! ⚠️ `local` 域内的信现在在 `send_msg` 那一刻就被地址闸拒了（#1182），
//! 到不了这一层。**这一层是外部通道（weixin / imap / 未来的 IM）唯一的兜底** ——
//! 那些通道本地无法知道收件人是否存在，只能等 send 失败。

use legion_core::db::{Db, DbError};
use rusqlite::{params, Connection};

use crate::address::{Address, Channel};
use crate::id::{epoch_now, new_id, rfc3339};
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

// ─────────────────────── 重试策略 ───────────────────────

/// 一封交不出去的信：**等多久再试、试到第几次放弃**。
///
/// 两个数字分开管两件不同的事：
///
/// | 旋钮 | 管什么 | 不管什么 |
/// |---|---|---|
/// | [`Self::delay_secs`] | 别把上游打疼，也别让瞬时故障的恢复被拖长 | 什么时候停 |
/// | [`Self::max_attempts`] | 什么时候停（转 `failed`，不再排期） | 停下来之后谁知道（那是 #1183） |
///
/// ⚠️ 只有退避没有上限 = 「每两小时一次、永不停止、永不告诉人」的心跳。
/// 那正是 #1189 要灭的那个形状。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// 第 1 次失败后等多久（秒）。之后每次**翻倍**。
    pub base_secs: i64,
    /// 翻倍的上限（秒）。翻到这里就不再涨。
    pub cap_secs: i64,
    /// 失败到第几次就转 `failed` 并停止重试。
    pub max_attempts: i64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            // 60s 起，跟改之前一样。真实网络抖动（本机切换网、对端重启）
            // 通常几十秒内自己好，第一轮就等 2 分钟只是把恢复时间拉长。
            base_secs: 60,
            // 1 小时封顶：再长已经没有意义 —— 那时候应该有人知道「这封没送到」，
            // 而不是让它以每几小时一次的心跳继续空转。
            cap_secs: 3600,
            // 20 次 ⇒ 60/120/240/480/960/1920/3600/3600/…
            // 前 6 次快速（累计约 63 分钟）覆盖绝大多数瞬时故障；
            // 之后每小时一次，累计约 **15 小时** 才放弃。
            //
            // 这把尺子是「一个晚上的故障窗口」，不是算出来的最优值：
            // 短于它，一次通宵的外网断开会把信全废成 failed；
            // 长于它，一封真死的信要空转一整天。
            max_attempts: 20,
        }
    }
}

impl RetryPolicy {
    /// 第 `failed_times` 次失败（**1-based**）之后该等多少秒。
    ///
    /// `base × 2^(failed_times-1)`，夹到 [`Self::cap_secs`]。
    ///
    /// ⚠️ 第 1 次失败就是 `base`（不是 `base/2`、也不是 `base×2`）：
    /// 改指数退避**不能把第一次失败变慢** —— 瞬时故障是绝大多数，
    /// 把它们一起拖慢等于对所有正常情况征税。只有**反复**失败才该拉开间隔。
    pub fn delay_secs(&self, failed_times: i64) -> i64 {
        let n = failed_times.max(1);
        // 指数先夹到 20：`base × 2^20` 早就超过任何合理的 cap，
        // 再往上算只是给自己造溢出风险。
        let shift = (n - 1).min(20) as u32;
        self.base_secs
            .max(0)
            .saturating_mul(1i64 << shift)
            .min(self.cap_secs.max(0))
    }

    /// 失败到第 `failed_times` 次时，该不该放弃。
    pub fn gives_up_at(&self, failed_times: i64) -> bool {
        // `max_attempts <= 0` 按 1 算：那意思是「第一次失败就放弃」，
        // 而不是「永不放弃」—— 配错了要倒在**响**的那边。
        failed_times >= self.max_attempts.max(1)
    }
}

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
          WHERE r.state = 'queued'
            AND r.addr LIKE ?2
            AND (r.next_try_at IS NULL OR r.next_try_at <= ?1)
          ORDER BY r.addr ASC",
    )?;
    let iter = stmt.query_map(params![at, local_suffix], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for raw in iter {
        // ⚠️ 解析失败**要报**，不能跳过。跳过的含义是「这些信永远投不出去，
        //    而没人知道」——那就是我们一直在防的静默丢失。
        //    这个串是 `post()` 从合法 Address 写进去的，解不出只能是库被人手改了。
        out.push(crate::read::parse_addr(&raw?)?);
    }
    Ok(out)
}

// ── ⓪-b' 谁有**外通道**的待发信 ──

/// **谁现在有要发到外部世界的信** —— [`who_has_mail`] 的另一半。
///
/// # 两半的关系
///
/// | | 管哪些地址 | 谁去处理 |
/// |---|---|---|
/// | [`who_has_mail`] | `@legion.local` | 泵 → 叫醒 agent |
/// | 本函数 | **其余全部** | 出站循环 → `adapter.send()` |
///
/// 两半合起来是全集，且不重叠（一个 `LIKE` 一个 `NOT LIKE`，同一个后缀）
/// —— 所以「按通道分工」这件事是**全序**的：一封信只可能被一边处理。
/// 这是「一个判据一处来源」在投递侧的形态：不是两个循环各写一份过滤，
/// 而是同一个谓词的两面。
///
/// ⚠️ 后缀拼接必须用 `Channel::LEGION_DOMAIN`，不写字面量 —— 跟 `who_has_mail`
/// 同源。两边各自写字面量的话，哪天常量改了，两边会**同时**漏掉同一批地址。
///
/// ⚠️ 没有任何 adapter 的通道（比如今天的 `shiguan@qq.com`）也会被返回：
/// 这**是有意的**。它会拿到 `Fatal` → `mark_failed` → 退避到上限 → `failed`，
/// 在 `undelivered()` 里看得见。比永远躺在 `queued`、日志全绿好。
pub fn who_has_outbound(db: &Db, at: &str) -> Result<Vec<Address>, DeliverError> {
    if !crate::read::valid_rfc3339_utc(at) {
        return Err(ReadError::BadSince(at.to_string()).into());
    }
    let at = at.to_string();
    db.with(|c| Ok(who_has_outbound_conn(c, &at)))?
        .map_err(DeliverError::from)
}

fn who_has_outbound_conn(c: &Connection, at: &str) -> Result<Vec<Address>, ReadError> {
    let local_suffix = format!("%@{}", Channel::LEGION_DOMAIN);
    // ⚠️ 这里取的是 **`addr_raw`（原文），不是 `addr`（`key()` 归一后的串）。**
    //
    //    外通道里有大小写敏感的身份（微信 openid：`o9cq80yv5ZBbqGSbubDsA0Th88QE`）。
    //    `addr` 会把它小写掉，而拿小写去发，上游直接 `ret=-3`（见 `schema::V7`）。
    //    本函数是「交给 adapter 前的最后一个取地址的地方」，原文只能在这里被原谅。
    //
    // ⚠️ **去重仍按 `addr`**（`GROUP BY`），不按 `addr_raw`：
    //    同一个人两种写法是同一个 `addr`，按 raw 去重会让同一个人出现两次 ——
    //    症状是泵把它当成「两个泵同时在跑」的异常信号，排查方向完全错。
    //    `MAX(addr_raw)` 只是从同一组里挑一个（v7 起 `post()` 会让同 key 的 raw
    //    保持一致，所以它本来就是同一个值；MAX 只是给 SQL 一个确定的说法）。
    //
    // ⚠️ 老行（v6 及以前落的）`addr_raw` 是 NULL ⇒ 再去看这个人的
    //    **发件人原文**（`mail_message.from_raw`，v8）。入站信的微信地址
    //    永远不会出现在收件人行里，只作为发件人存在 —— 这是 v7 漏掉的那条。
    //    两处都没有才回落 `addr`。那些行没有原文了，发不到就是发不到 ——
    //    但**看得见**（会退避到 `failed`），不是静默。
    //    ⚠️ `r2.addr_raw <> r2.addr` **不能省**（v9 修的，真机撞出来的）：
    //    v7 那个包落下的行，`addr_raw` 抄的就是 `key()` —— 「非 NULL」不等于
    //    「有原文」。不排掉它，它就在这里冒充原文，把后面的 `from_raw`
    //    （真原文）挡在原地，症状是「库里 `from_raw` 明明是大写，发出去还是小写」。
    //
    //    ⚠️ 选哪个：**非 NULL 里最早的那一条**（`rowid` 升序）。    //    不用 `MAX` —— 字符串比较里 `'o'(111) > 'O'(79)`，刚好会让**小写赢**，
    //    正好把这一列的效果抵消掉（而且看着很像对的）。
    //    不用 `MIN` 同理：它是「ASCII 小的赢」，不是「原文赢」。
    let mut stmt = c.prepare(
        "SELECT COALESCE(
                   (SELECT r2.addr_raw FROM mail_recipient r2
                     WHERE r2.addr = r.addr AND r2.addr_raw IS NOT NULL
                       AND r2.addr_raw <> r2.addr
                     ORDER BY r2.rowid LIMIT 1),
                   (SELECT m.from_raw FROM mail_message m
                     WHERE m.from_addr = r.addr AND m.from_raw IS NOT NULL
                     ORDER BY m.rowid LIMIT 1),
                   r.addr),
                r.addr
           FROM mail_recipient r
          WHERE r.state = 'queued'
            AND r.addr NOT LIKE ?2
            AND (r.next_try_at IS NULL OR r.next_try_at <= ?1)
          GROUP BY r.addr
          ORDER BY r.addr ASC",
    )?;
    let iter = stmt.query_map(params![at, local_suffix], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for row in iter {
        let (raw, key) = row?;
        // ⭐ 这一行是「冷启动能不能发」的直接判据：
        //    raw != key ⇒ 拿到了原文（不是 `key()` 小写那个）；
        //    raw == key ⇒ 库里没有原文，回落了 —— 外通道大概发不到。
        if raw == key {
            tracing::debug!(
                target: "legion_mail::deliver",
                addr = %key,
                "出站地址没有原文可用 —— 回落 key()（大小写敏感的外通道可能发不到）"
            );
        } else {
            tracing::debug!(
                target: "legion_mail::deliver",
                addr = %key,
                raw = %raw,
                "出站用原文（取自库，不依赖进程内缓存）"
            );
        }
        // 同 `who_has_mail`：解析失败要报，不能跳过 —— 跳过就是静默丢失。
        out.push(crate::read::parse_addr(&raw)?);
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
    // ⚠️ 2026-11-25：**这条路径已停用**，恒返回 0。
    //
    //    「要不要叫醒」不再由信里的字段决定（见 [`who_has_mail`]），
    //    于是不存在「不会唤醒任何人、只能静默送达」的信 ——
    //    所有 `queued` 的信都走 [`pack`] + 宿主。
    //
    //    为什么留着一个空函数而不是删掉：调用方（`pump`）和外部测试还在引用，
    //    一并删是清理工作，留给 issue。
    //
    //    为什么**不**保留旧 SQL 分支：留着就是一颗定时炸弹 ——
    //    谁再调一次，它会把本该叫醒的信静默吞掉，而且不报错。
    //    宁可它什么都不做（看得见），也不要它偷偷丢信（看不见）。
    let _ = (db, at_secs);
    Ok(0)
}

// ─────────────────────── ③ 交失败 → 退避 ───────────────────────

/// 交给宿主失败 → 排下一次重试；失败次数到上限的那封转 `failed`。
///
/// 每一封**各自**看 `attempts` 决定退避和是否放弃 —— 同一批里可能有的刚失败一次、
/// 有的已经失败二十次，它们不该共用一条曲线。
///
/// 仍然带上 `state = 'queued'` 的守卫：万一这一批已经被别的泵投出去了，
/// 不能被这条失败记录覆盖成「可重投」或「已失败」。
///
/// 返回改动的行数（每封一行）；到顶转 `failed` 的也在里面 ——
/// 它们确实被这一笔改了，只是不再排期。
pub fn mark_failed(
    db: &Db,
    pack: &DeliveryPack,
    err: &str,
    policy: &RetryPolicy,
) -> Result<usize, DeliverError> {
    mark_failed_at(db, pack, epoch_now(), err, policy)
}

/// 同上，但**时刻由调用方给**（理由同 [`mark_delivered_at`]）。
pub fn mark_failed_at(
    db: &Db,
    pack: &DeliveryPack,
    at_secs: i64,
    err: &str,
    policy: &RetryPolicy,
) -> Result<usize, DeliverError> {
    if pack.is_empty() {
        return Ok(0);
    }
    db.with(|c| Ok(mark_failed_tx(c, pack, at_secs, err, policy)))?
}

fn mark_failed_tx(
    c: &Connection,
    pack: &DeliveryPack,
    at_secs: i64,
    err: &str,
    policy: &RetryPolicy,
) -> Result<usize, DeliverError> {
    let tx = c.unchecked_transaction()?;
    let err = truncate(err, MAX_ERROR_CHARS);
    let mut n = 0usize;
    for item in &pack.items {
        // 这一封是第几次失败：`pack()` 拿到它时 `attempts` 是 k，这次失败就是第 k+1 次。
        //
        // ⚠️ 前置条件：`queued` 状态下 `attempts` 就等于失败次数。
        //    `mark_delivered` 只会把行推出 `queued`（见模块文档），
        //    所以还能走到这里的行，它的 `attempts` 没有一次是「成功」。
        let failed_times = item.attempts + 1;
        let give_up = policy.gives_up_at(failed_times);
        // 到顶：`NULL` 而不是空串。
        //
        // ⚠️ **它不是「唯一防线」，别这么读。** `pending_at` 的 WHERE 里
        //    `state = 'queued'` 排在 `next_try_at` **前面** —— failed 的行不管
        //    `next_try_at` 写什么（`NULL` / 空串 / 一年后）都挑不出来。
        //    钉那道 state 守卫的是 `failed_row_is_never_picked_again` 与
        //    `failed_row_with_empty_next_try_is_still_not_picked`。
        //
        //    写 `NULL` 是为了让「没有下一次」在**数据上**就是真的，而不是靠另一列
        //    挡住 —— 纵深防御。真正会因为「写成空串」变红的是
        //    `failure_at_the_cap_turns_the_row_into_failed` 里的
        //    `assert!(next_try.is_none())`：`row()` 用 `Option<String>` 读，
        //    空串读回来是 `Some("")` 而不是 `None`。
        //
        //    （2026-11-28 实测两次：把这里改成 `Some(String::new())` 后，
        //      只有 `failure_at_the_cap_turns_the_row_into_failed` 红，
        //      另外两条仍然绿。）
        let next_try = if give_up {
            None
        } else {
            Some(rfc3339(at_secs + policy.delay_secs(failed_times)))
        };
        // 一条 UPDATE 同时管三件事（自增 / 转 failed / 排下次），
        // 不引入「先读 attempts 再写」那种竞态。
        let rows = tx.execute(
            "UPDATE mail_recipient
                SET attempts    = attempts + 1,
                    state       = CASE WHEN ?1 THEN 'failed' ELSE state END,
                    next_try_at = ?2,
                    last_error  = ?3
              WHERE message_id = ?4 AND addr = ?5 AND state = 'queued'",
            params![
                i64::from(give_up),
                next_try,
                err,
                item.message_id,
                item.addr.key()
            ],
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
