//! **游标归邮局** —— 以及「先落库、后推游标」这条判据唯一的落点。
//!
//! ```text
//! ① status()        没就绪 ⇒ 连 poll 都不调（adapter 自己也会拒，那是双保险）
//! ② 读游标          库里的已提交值；NULL ⇒ 交给 adapter 当 initial
//! ③ poll()          拿到一批
//! ③.5 冒名闸门      任何一条自称 @legion.local ⇒ 整批拒、不推游标
//! ④ post() × N      ⚠️ 逐条落库，任一条失败 ⇒ 整批不推游标，返回 Err
//! ⑤ 写游标          ← 只有第 ④ 步全部成功才走到这里
//! ```
//!
//! ③.5 为什么在 ④ 之前**整批**扫，而不是在 ④ 里逐条发现：判据不碰库，扫一遍免费；
//! 逐条发现的话，第 3 条冒名时前 2 条已经落库了 —— 那就不叫「整批拒」。
//! 详见 [`PollError::Impersonation`]。
//!
//! ④ 和 ⑤ 的顺序反了就是**静默丢信**：拉到了、没落库、游标已过。
//! 用户那边看到的是「这条我没收到」，而我们这边一切正常 —— 没有任何一处会报错。
//!
//! 反方向（先落库后推游标）的代价是**可能重复**：中途崩了，下一轮重拉同一批。
//! 重复靠 `mail_message` 上 `(channel, external_id)` 唯一索引吃掉，
//! 而且重复是**看得见**的（`PollReport::duplicated`），丢是看不见的。
//!
//! ## ⚠️ 这一批不做整体事务 —— 故意的
//!
//! 逐条 `post()`，每条自己一个事务。包成一个大事务的话，一条坏信会让整批回滚，
//! 下一轮重拉、又坏、又回滚 —— 后面的信永远拉不到（毒块）。
//!
//! 现在的取舍是「卡住且看得见」：任一条落库失败就 `Err` 且不推游标。
//! 代价是**一条坏信会卡住整条通道**。这在真 adapter 上线前必须有个说法
//! （跳过 = 丢信，得单独判断，不在这一轮）。见 `PollError::Internal` 的注释。

use std::path::Path;

use legion_core::db::{Db, DbError};
use rusqlite::OptionalExtension;

use super::{AdapterError, AdapterStatus, AttachmentBytes, Cursor, InboundItem, MailAdapter, Need};
use crate::address::{Address, Channel};
use crate::id::{epoch_now, rfc3339};
use crate::post::{post, AttachStorage, BodyStorage, NewAttachment, NewMessage, NewRecipient};

// ─────────────────────── 库里的那一行 ───────────────────────

/// `mail_adapter_state` 的一行。
///
/// ⚠️ `cursor: None`（库里 `NULL`）**不是空游标**：前者是「从没成功拉过」，
/// 后者是「拉过，上游说从空开始」。对 adapter 行为一样，对诊断不一样。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorState {
    pub channel: String,
    pub cursor: Option<Cursor>,
    /// 这个游标属于**上游的哪个账号**（`MailAdapter::identity`）。
    ///
    /// ⚠️ `None` 是「不知道这个游标是谁留下的」，不是「它不属于任何人」。
    /// v9 之前的库升上来就是 `None` —— [`poll_into`] 会因此把它当脏的作废一次。
    pub identity: Option<String>,
    /// 最近一次**尝试**（成功失败都写）—— 用来回答「它到底在试吗」
    pub last_poll_at: Option<String>,
    /// 最近一次**成功**（= 游标推进的时刻）
    pub last_ok_at: Option<String>,
    /// 最近一次失败。⚠️ 成功时清成 `NULL`：否则一条三天前的错会被当成现在的状态
    pub last_error: Option<String>,
}

impl CursorState {
    /// 读一行；没有就返回「从没拉过」的空行（**不写库**）。
    pub fn load(db: &Db, channel: &Channel) -> Result<Self, DbError> {
        let name = channel.as_str().to_string();
        db.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT cursor, last_poll_at, last_ok_at, last_error, identity
                   FROM mail_adapter_state WHERE channel = ?1",
            )?;
            let mut rows = stmt.query([name.as_str()])?;
            match rows.next()? {
                Some(r) => Ok(CursorState {
                    channel: name.clone(),
                    cursor: r.get::<_, Option<String>>(0)?.map(Cursor::new),
                    last_poll_at: r.get(1)?,
                    last_ok_at: r.get(2)?,
                    last_error: r.get(3)?,
                    identity: r.get(4)?,
                }),
                None => Ok(CursorState {
                    channel: name.clone(),
                    cursor: None,
                    last_poll_at: None,
                    last_ok_at: None,
                    last_error: None,
                    identity: None,
                }),
            }
        })
    }

    /// 交给 adapter 的那个游标。`None` ⇒ `initial()`。
    ///
    /// 这一步是「库里的 NULL 收敛成空游标」的唯一一处 —— 再往后就没有
    /// 「不知道 vs 空」的区别了，因为 adapter 对两者行为一致。
    pub fn cursor_or_initial(&self) -> Cursor {
        self.cursor.clone().unwrap_or_default()
    }

    /// 记一次尝试（**不动游标**）。
    fn record_attempt(db: &Db, channel: &Channel, at: &str, error: &str) -> Result<(), DbError> {
        let name = channel.as_str().to_string();
        db.with(|conn| {
            conn.execute(
                "INSERT INTO mail_adapter_state (channel, cursor, last_poll_at, last_ok_at, last_error)
                 VALUES (?1, NULL, ?2, NULL, ?3)
                 ON CONFLICT(channel) DO UPDATE SET
                     last_poll_at = excluded.last_poll_at,
                     last_error   = excluded.last_error",
                rusqlite::params![name, at, error],
            )?;
            Ok(())
        })
    }

    /// 记一次成功并**推进游标** —— 只有 [`poll_into`] 第 ④ 步全过了才该调。
    ///
    /// `identity` 顺带记下「这个游标是谁的」。传 `None`（adapter 不声明身份）时
    /// **保留库里原值**：不能因为一轮没带就把它抹掉，那会让一个已记好的身份
    /// 隔一轮就失效，闸门反复触发。
    fn record_ok(
        db: &Db,
        channel: &Channel,
        at: &str,
        cursor: &Cursor,
        identity: Option<&str>,
    ) -> Result<(), DbError> {
        let name = channel.as_str().to_string();
        db.with(|conn| {
            conn.execute(
                "INSERT INTO mail_adapter_state (channel, cursor, last_poll_at, last_ok_at, last_error, identity)
                 VALUES (?1, ?2, ?3, ?3, NULL, ?4)
                 ON CONFLICT(channel) DO UPDATE SET
                     cursor       = excluded.cursor,
                     last_poll_at = excluded.last_poll_at,
                     last_ok_at   = excluded.last_ok_at,
                     last_error   = NULL,
                     identity     = COALESCE(excluded.identity, mail_adapter_state.identity)",
                rusqlite::params![name, cursor.as_str(), at, identity],
            )?;
            Ok(())
        })
    }

    /// 把游标作废（置 NULL ⇒ 下一轮从空游标重拉），**不动**别的记账列。
    ///
    /// 两个调用方：
    ///
    /// 1. [`poll_into`] —— 发现游标属于另一个上游账号时自己调
    /// 2. 绑定动作（`weixin_cmds`）—— 新凭据落盘之后立刻调，用户不用等下一轮
    ///
    /// `identity` 一并清掉：清完的库对下一轮说的是「**不知道**这游标是谁的」，
    /// 而不是「知道、但它的值是 NULL」—— 后者会让闸门判不出来。
    pub fn reset_cursor(db: &Db, channel: &Channel) -> Result<(), DbError> {
        let name = channel.as_str().to_string();
        db.with(|conn| {
            conn.execute(
                "UPDATE mail_adapter_state
                    SET cursor = NULL, identity = NULL
                  WHERE channel = ?1",
                rusqlite::params![name],
            )?;
            Ok(())
        })
    }
}

// ─────────────────────── 错误 ───────────────────────

/// `poll_into` 的错。三态分开，理由跟 [`AdapterError`] 一样。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollError {
    /// 这一轮**根本没拉** —— adapter 说自己没就绪。
    ///
    /// ⚠️ **不是故障**：微信那边是「等你扫码」，等十几分钟很正常。
    /// `need` / `detail` 是 adapter 原样给的 —— 邮局不替它填、不猜「为什么没就绪」。
    /// （`need: None` 就照实是 `None`：`AdapterStatus` 声明了 `ready=false`
    /// 却没说卡在哪，那是它的声明，邮局不加默认值。）
    NotReady { need: Option<Need>, detail: String },
    /// 拉了 / 发了，adapter 报错。三态见 [`AdapterError`]。
    Adapter(AdapterError),
    /// 我们这边的问题：库坏了，或者某一封**落不下去**。
    ///
    /// ⚠️ 出现 `what == "post"` 意味着游标没推、这条通道会一直卡在这一批上。
    /// 「跳过它」= 丢信，那是另一个判断，不在这层偷偷做。
    Internal { what: &'static str, detail: String },
    /// adapter 交上来的这一批里，**有人声称自己的发信人是本机的家里人**。
    ///
    /// `@legion.local` 只有一条合法来源：**进程内的 `post()`**。
    /// 邮局自己不需要 adapter（`lib.rs`：「`legion.local` 自身**不需要** adapter ——
    /// 进程内投递就是调 `post()`」）。所以 adapter 吐出来的发信人
    /// **不可能是** `@legion.local` 的人 —— 出现了就是编的。
    ///
    /// 为什么单开一态，而不是塞进另外三个：
    ///
    /// | 状态 | 判据 | 这里为什么不适用 |
    /// |---|---|---|
    /// | `NotReady` | adapter 还没就绪 | adapter 好着，是它给的数据不可信 |
    /// | `Adapter` | 上游那边出错了 | 上游没出错 |
    /// | `Internal` | 我们这边坏了 | 我们没坏 |
    ///
    /// ⚠️ **整批拒、游标一步不动**：这一批里只要有一条冒名，`inserted = 0`。
    /// 逐条发现的话，第 3 条冒名时前 2 条已经落库了 —— 往一批里掺正常信
    /// 就能把冒名的夹带进去。
    ///
    /// 代价跟 `Internal { what: "post" }` 一样：游标不推 ⇒ 下一轮重拉同一批 ⇒
    /// **这条通道会一直卡住**。这个方向是故意的（宁可停，也不放一个假的
    /// 「自己人」进来），但它必须**看得见**：`last_error` 里有原话，
    /// 返回的 Err 里带 `external_id` + `from`，人能定位到是哪一条。
    Impersonation {
        /// 这一批里**第一条**冒名的 `external_id` —— 定位用
        external_id: String,
        /// 那一条声称的发信人（原样，便于核对）
        from: String,
        /// 这一批里一共几条冒名
        count: usize,
    },
}

impl PollError {
    pub fn kind(&self) -> &'static str {
        match self {
            PollError::NotReady { .. } => "not_ready",
            PollError::Adapter(e) => e.kind(),
            PollError::Internal { .. } => "internal",
            PollError::Impersonation { .. } => "impersonation",
        }
    }
}

impl std::fmt::Display for PollError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PollError::NotReady { need, detail } => match need {
                Some(n) => write!(f, "未就绪（需要：{n}）：{detail}"),
                None => write!(f, "未就绪：{detail}"),
            },
            PollError::Adapter(e) => write!(f, "{e}"),
            PollError::Internal { what, detail } => write!(f, "内部错误（{what}）：{detail}"),
            // ⚠️ 这句要能让**没读过这个模块的人**直接动手：说清「谁冒充谁」、
            //    「为什么这一定不是真的」、「整批到哪去了」。别写成「冒名校验失败」。
            PollError::Impersonation {
                external_id,
                from,
                count,
            } => write!(
                f,
                "adapter 声称发信人是家里人：{count} 条自称 @{domain}（首条 external_id={external_id}、from={from}）\
                 —— @{domain} 只能由进程内 post() 产生，adapter 给的一定是编的；整批一条没落库、游标未推进",
                domain = Channel::LEGION_DOMAIN,
            ),
        }
    }
}

impl std::error::Error for PollError {}

// ─────────────────────── 报告 ───────────────────────

/// 一轮拉取干了什么。**给日志和测试看，不是给调用方做判断用的。**
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollReport {
    pub channel: String,
    /// 库里推进之前的游标（`None` = 这是第一次成功拉）
    pub cursor_before: Option<Cursor>,
    /// 推进之后的值 —— 已落库
    pub cursor_after: Cursor,
    /// 这一批拉回几条
    pub fetched: usize,
    /// 真新落了几条
    pub inserted: usize,
    /// 幂等命中（之前就收过）几条。
    ///
    /// ⚠️ 这个数**不是错误**：它是 at-least-once 的正常代价（崩溃后重拉）。
    /// 但它必须看得见 —— 常态就应该是 0，长期非 0 说明游标一直没推进。
    pub duplicated: usize,
    pub status: AdapterStatus,
}

// ─────────────────────── 拉一轮 ───────────────────────

/// 从一个 adapter 拉一批，落进 `inbox_owner` 的信箱。
///
/// 返回 `Ok` 意味着**游标已经推进**（这一批全部落库成功）。
/// 返回 `Err` 意味着游标**一步没动**，下一轮会重拉同一批 —— 重复靠幂等索引吃掉。
///
/// ## `inbox_owner` 为什么是参数
///
/// 「微信上来的信该投给我哪一个 agent」是**用户的策略**，不是 adapter 的事
/// （adapter 不认识 legion 的 agent），也不是邮局能猜的。
/// 装配层决定，每轮传进来。
///
/// ## `attachments_root` 是什么
///
/// 附件的落盘根（生产 = `~/.legion/attachments/`，装配层 `Roots::detect().attachments()`）。
/// 入站附件的字节在**这一层**落盘（`legion-mail-*`，相对根记进 `mail_attachment.blob_path`，
/// #1336 §七.5）—— adapter 只负责把上游引用换成字节，存哪、存成什么样归邮局（§三）。
///
/// ## ⚠️ 这轮不做的两件事
///
/// 1. **入站白名单还没实现**（`outbound.rs` 只管出站）。真 adapter 接上之前，
///    外部任何人发来一条都算合法来信 —— 那是开工项，不是收尾项。
/// 2. `InboundItem::timestamp` **没有落库**：`mail_message` 没有「外部时间戳」这一列，
///    要落得走迁移。当前它只用于即时诊断；要留档请 adapter 自己放进 `raw`。
pub fn poll_into(
    db: &Db,
    adapter: &mut dyn MailAdapter,
    inbox_owner: &Address,
    attachments_root: &Path,
) -> Result<PollReport, PollError> {
    let channel = adapter.channel();
    let now = rfc3339(epoch_now());

    // ① 先问健康。没就绪 ⇒ 连 poll 都不调（adapter 自己也会拒，双保险）
    let status = adapter.status();
    if !status.ready {
        // 原样转述 adapter 的声明 —— 不替它填 need，也不猜原因
        let line = format!("ready=false：{}", status.detail);
        // ⚠️ 记账失败在这里被吞掉：adapter 的状态比「我们记没记住它」重要。
        //    下一轮会再写一次。
        let _ = CursorState::record_attempt(db, &channel, &now, &line);
        return Err(PollError::NotReady {
            need: status.need,
            detail: status.detail,
        });
    }

    // ② 已提交的游标（NULL ⇒ initial）
    let before = CursorState::load(db, &channel).map_err(|e| PollError::Internal {
        what: "db",
        detail: e.to_string(),
    })?;

    // ②.5 **身份闸门** —— 游标是「某个账号的时间线」上的位置。
    //
    // ⚠️ 这一条不是「防手滑」的补充，它是今天真机撞出来的主因（2026-11-29）：
    //    微信重新扫码会注册一个**新的 bot**（token 里的 bot id 换了），而库里
    //    留着上一个 bot 的游标。拿旧游标去问新 bot 的结果是：
    //
    //        HTTP 200 · ret=0 · errcode 空 · 18 秒正常超时 · 0 条 · last_ok_at 照刷
    //
    //    **每一处都说「好着」，只有消息永远不来。** 上游不认识的位置不发错，
    //    它返回自己记的位置 + 0 条 —— 所以判据只能自己造：这游标是谁的。
    let identity = adapter.identity();
    let mut cursor = before.cursor_or_initial();
    if let Some(who) = identity.as_deref() {
        // `before.cursor.is_some()` 才需要判：没有游标就没什么可作废的。
        if before.cursor.is_some() && before.identity.as_deref() != Some(who) {
            let was = before.identity.as_deref().unwrap_or("(未记录)");
            tracing::warn!(
                channel = %channel,
                was,
                now = who,
                "绑定的上游账号变了 —— 旧游标作废，这轮从空游标重拉。\
                 （上游对陌生游标不报错，只静静返回 0 条；不主动作废就会永久收不到信）"
            );
            CursorState::reset_cursor(db, &channel).map_err(|e| PollError::Internal {
                what: "db",
                detail: e.to_string(),
            })?;
            cursor = Cursor::initial();
        }
    }

    // ③ 拉
    let batch = match adapter.poll(&cursor) {
        Ok(b) => b,
        Err(e) => {
            let _ = CursorState::record_attempt(db, &channel, &now, &e.to_string());
            return Err(PollError::Adapter(e));
        }
    };

    // ③.5 **冒名闸门** —— 这一批里任何一条声称发信人是 `@legion.local`，
    //       整批不落、游标不推。理由见 [`PollError::Impersonation`]。
    //
    // ⚠️ 判据是 `domain() == LEGION_DOMAIN`（**精确相等**），
    //    **不是 `is_local()`**：`Scope::Local` 认的是整个 `*.local`，
    //    `xuan@weixin.local` 也是 `Local`（见 `address.rs` 的
    //    `parses_weixin_address`）。拿 `is_local()` 当判据 ⇒ 微信 adapter 的
    //    **每一条正常来信**都被拒，整条通道当场瘫痪，而且看起来像「adapter 坏了」。
    //    这种「包含关系用反了」的判据不会报错，只会静默挡错对象。
    //
    // ⚠️ 为什么在落库**之前整批扫**，而不是逐条发现：
    //    判据不碰库，扫一遍是免费的。逐条发现的话，第 3 条冒名时前 2 条
    //    已经落库了 —— 那就不叫「整批拒」，往一批里掺正常信就能夹带。
    //
    // ⚠️ 这只是**双保险的一半**。另一半在 adapter 侧（poll 之前自己就不许
    //    产出 `@legion.local` 的 from）。但那一半不能代替这一半：
    //    adapter 是**可卸载的消耗品**，可能是第三方写的、可能有 bug、
    //    可能被攻破 —— 把守住「谁是家里人」这件事托付给消耗品，本身就是错的。
    let impersonated: Vec<&InboundItem> = batch
        .items
        .iter()
        .filter(|it| it.from.domain() == Channel::LEGION_DOMAIN)
        .collect();
    if let Some(first) = impersonated.first() {
        let line = format!(
            "冒名：{} 条自称 @{}（首条 external_id={}、from={}）—— 整批未落库、游标未推",
            impersonated.len(),
            Channel::LEGION_DOMAIN,
            first.external_id,
            first.from
        );
        // 留痕：下一轮会再试一遍（游标没动），但 last_error 能回答「它到底卡在哪」
        let _ = CursorState::record_attempt(db, &channel, &now, &line);
        return Err(PollError::Impersonation {
            external_id: first.external_id.clone(),
            from: first.from.to_string(),
            count: impersonated.len(),
        });
    }

    // ④ 逐条落库（显式遍历，不用迭代器链：出错要能立刻停下来说清是哪条）
    let mut inserted = 0usize;
    let mut duplicated = 0usize;
    for item in &batch.items {
        // ⚠️ 附件在**这一层**落盘（#1336 阶段 D）—— adapter 已经把字节换出来了，
        //    「存哪 / 存成什么样」是邮局的活（§三）。落盘失败 ⇒ 不推游标、下一轮重来：
        //    库里有行、盘上没文件是 §五.4 禁止的形状，宁可整批重拉。
        // ⚠️ **幂等重放不涨文件**（#1336 阶段 D）——
        //    这封信之前已经落过了（游标没推 / 崩了重拉），就别再为它写一份盘上文件。
        //    （`post` 的幂等分支本来就不会插行；这里不拦文件，盘上就会多出孤儿。）
        let already = match message_already_landed(db, &channel, &item.external_id) {
            Ok(b) => b,
            Err(e) => {
                let line = format!("查幂等（external_id={}）失败：{e}", item.external_id);
                let _ = CursorState::record_attempt(db, &channel, &now, &line);
                return Err(PollError::Internal {
                    what: "db",
                    detail: line,
                });
            }
        };
        let built = if already {
            let mut replay = item.clone();
            replay.attachments.clear();
            inbound_message(&replay, &channel, inbox_owner, attachments_root)
        } else {
            inbound_message(item, &channel, inbox_owner, attachments_root)
        };
        let msg = match built {
            Ok(m) => m,
            Err(e) => {
                let line = format!(
                    "入站附件落盘失败（external_id={}，{} 个附件）：{e} —— 本轮不推游标",
                    item.external_id,
                    item.attachments.len()
                );
                let _ = CursorState::record_attempt(db, &channel, &now, &line);
                return Err(PollError::Internal {
                    what: "attachments",
                    detail: line,
                });
            }
        };
        match post(db, msg) {
            Ok(out) => {
                if out.inserted {
                    inserted += 1;
                } else {
                    duplicated += 1;
                }
            }
            Err(e) => {
                // ⚠️ 不推游标。这一批里有没落下的，重拉一遍靠幂等去重。
                let line = format!("落库失败（external_id={}）：{e}", item.external_id);
                let _ = CursorState::record_attempt(db, &channel, &now, &line);
                return Err(PollError::Internal {
                    what: "post",
                    detail: line,
                });
            }
        }
    }

    // ⑤ **全部落库之后**才推游标（顺带把「这游标是谁的」记下）
    CursorState::record_ok(db, &channel, &now, &batch.next_cursor, identity.as_deref()).map_err(
        |e| PollError::Internal {
            what: "db",
            detail: e.to_string(),
        },
    )?;

    Ok(PollReport {
        channel: channel.as_str().to_string(),
        cursor_before: before.cursor,
        cursor_after: batch.next_cursor,
        fetched: batch.items.len(),
        inserted,
        duplicated,
        status,
    })
}

/// 这封信之前是不是已经落过（`(channel, external_id)` 幂等键）。
///
/// 幂等命中时 `post` 不会再插行 —— 但它**也不管**盘上那张文件已经被写了一份。
/// 所以「重放」要先在这里认出来，别为它再写一份（#1336 阶段 D）。
fn message_already_landed(db: &Db, channel: &Channel, external_id: &str) -> Result<bool, DbError> {
    db.with(|c| {
        let found: Option<i64> = c
            .query_row(
                "SELECT 1 FROM mail_message WHERE channel = ?1 AND external_id = ?2",
                rusqlite::params![channel.as_str(), external_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    })
}

/// `InboundItem` → `NewMessage`。**这是唯一一处翻译层**。
///
/// 两个字段这里不动，因为构造器已经给对了：
///
/// | 字段 | 值 | 为什么 |
/// |---|---|---|
/// | `origin` | `External` | 外部来信 ⇒ 链根，hop 0 |
/// | `expects_reply` | `false` | 外部发信人没走过这个协议，**不替他声明**「我要人回」 |
///
/// 一个字段这里**必须**搬，不能让它默认掉：
///
/// | 字段 | 值 | 为什么 |
/// |---|---|---|
/// | `from_name` | `item.from_name` 归一后 | 发信人**自称**的名字。它是给人看的，不是判据 |
///
/// ⚠️ `from_name` 曾经在这里被静默丢掉：契约里有、库里有一列、写库函数也收，
/// 唯独这一层没赋 —— 于是外面来署名「张三」的信，落库之后永远没有名字。
/// 没有任何测试能发现，因为没人写过断言。本 PR 补的就是这一行。
///
/// 文字进 `Inline`：外部正文我们确实存了（有 IMAP 箱子那种「本来就不该我存」
/// 是 `Ref`，但 adapter 送来的是**内容**不是指针）。要变成 `Ref` 得 adapter
/// 明确给 `body_ref` —— 这一版契约没有这个字段，等 imap adapter 那天再加。
fn inbound_message(
    item: &InboundItem,
    channel: &Channel,
    owner: &Address,
    attachments_root: &Path,
) -> Result<NewMessage, std::io::Error> {
    let mut msg = NewMessage::internal_in(channel.clone(), item.from.clone(), item.subject.clone());
    // 发信人**自称**的名字 —— 只落到 `mail_message.from_name`，不参与任何判断。
    // 空白等于没给：`Some("")` 在库里是一行「有名字但空白」，跟「没有名字」不是一回事。
    msg.from_name = item.from_name.as_deref().and_then(normalize_from_name);
    msg.body_text = Some(item.text.clone());
    msg.body_storage = BodyStorage::Inline;
    msg.external_id = Some(item.external_id.clone());
    msg.headers = item.raw.clone();
    msg.recipients = vec![NewRecipient::to(owner.clone())];

    // ── 附件（#1336 阶段 D）──
    //
    // `Bytes` ⇒ 落盘 + `storage='blob'`（`blob_path` 存**相对附件根**，§七.5）
    // `Unavailable` ⇒ `storage='unavailable'`（**不许**编一个 path，§五.4）
    // 两者都往正文补一行（§六⑤：路径要写进正文，agent 才会去读）。
    let mut lines: Vec<String> = Vec::new();
    for att in &item.attachments {
        match &att.bytes {
            AttachmentBytes::Bytes(data) => {
                // 后缀：上游文件名带的 > 魔数认的；都不中就无后缀（**不编**）
                let ext = att
                    .filename
                    .as_deref()
                    .and_then(legion_core::attachment_store::safe_ext_from_filename)
                    .or_else(|| legion_core::attachment_store::sniff_ext(data).map(str::to_string));
                let rel = legion_core::attachment_store::save_mail_blob(
                    attachments_root,
                    data,
                    ext.as_deref(),
                )?;
                msg.attachments.push(NewAttachment {
                    filename: att.filename.clone(),
                    mime: att.mime.clone(),
                    storage: AttachStorage::Blob {
                        path: rel.clone(),
                        size: data.len() as i64,
                    },
                });
                // 正文给的是**绝对**路径（写库那一刻拼根）—— agent 拿到就能 `read`。
                let abs = attachments_root.join(&rel);
                lines.push(match att.filename.as_deref() {
                    Some(name) => format!("[附件] {name} → {}", abs.display()),
                    None => format!("[附件] {}", abs.display()),
                });
            }
            AttachmentBytes::Unavailable { reason, upstream } => {
                msg.attachments.push(NewAttachment {
                    filename: att.filename.clone(),
                    mime: att.mime.clone(),
                    storage: AttachStorage::Unavailable {
                        reason: reason.clone(),
                        upstream: upstream.clone(),
                    },
                });
                lines.push(format!("[附件未取得] {reason}"));
            }
        }
        // #1660：上游**白给**的转写 —— 紧跟在这一条的 `[附件]` 行之后。
        //
        // ⚠️ 前缀不能省：不标来源，agent 会把它当用户亲自打的字引用（#1660 硬约束）。
        // ⚠️ 转写里的换行要压掉：标注只盖第一行，第二行起就看不出是上游转写的了。
        // 空串 / 纯空白 ≡ 没给 ⇒ 一行都不补（正文与改前逐字一致）。
        let flat = att.transcript.as_deref().map(flatten_transcript);
        if let Some(t) = flat.as_deref().filter(|s| !s.is_empty()) {
            lines.push(format!("[语音转写·上游] {t}"));
        }
    }
    if !lines.is_empty() {
        let mut text = item.text.clone();
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&lines.join("\n"));
        msg.body_text = Some(text);
    }

    Ok(msg)
}

/// 上游转写压成**一行**（#1660 复核）。
///
/// 标注 `[语音转写·上游]` 只盖第一行 —— 转写里带换行的话，第二行起就成了一句
/// 看不出出处的字。所以按行切开、trim、丢空行、拿一个空格接起来。
/// 全是空白 ⇒ 空串（调用方据此「一行都不补」）。
fn flatten_transcript(t: &str) -> String {
    t.split(['\r', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// 发信人**自称**的名字归一。
///
/// 只做一件事：**空白 ⇒ `None`**。
///
/// 为什么不能直接把 `Some("")` 照搬下去：库里那一列一个空串在界面上
/// 会渲染成「有名字、但名字是空白」，跟「压根没给名字」长得不同，语义是一回事。
/// 两个语义不同的值存在同一列里，读的人就只能猜。
///
/// ⚠️ 这里**不**校验长度、不剔控制字符、不猜编码。那些是另一个决定（adapter
/// 侧该不该限制），不是翻译层能替它拍的 —— 这一层只负责「不丢」和「不混」。
fn normalize_from_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}
