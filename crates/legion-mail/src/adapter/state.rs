//! **游标归邮局** —— 以及「先落库、后推游标」这条判据唯一的落点。
//!
//! ```text
//! ① status()        没就绪 ⇒ 连 poll 都不调（adapter 自己也会拒，那是双保险）
//! ② 读游标          库里的已提交值；NULL ⇒ 交给 adapter 当 initial
//! ③ poll()          拿到一批
//! ④ post() × N      ⚠️ 逐条落库，任一条失败 ⇒ 整批不推游标，返回 Err
//! ⑤ 写游标          ← 只有第 ④ 步全部成功才走到这里
//! ```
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

use legion_core::db::{Db, DbError};

use super::{AdapterError, AdapterStatus, Cursor, InboundItem, MailAdapter, Need};
use crate::address::{Address, Channel};
use crate::id::{epoch_now, rfc3339};
use crate::post::{post, BodyStorage, NewMessage, NewRecipient};

// ─────────────────────── 库里的那一行 ───────────────────────

/// `mail_adapter_state` 的一行。
///
/// ⚠️ `cursor: None`（库里 `NULL`）**不是空游标**：前者是「从没成功拉过」，
/// 后者是「拉过，上游说从空开始」。对 adapter 行为一样，对诊断不一样。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorState {
    pub channel: String,
    pub cursor: Option<Cursor>,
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
                "SELECT cursor, last_poll_at, last_ok_at, last_error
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
                }),
                None => Ok(CursorState {
                    channel: name.clone(),
                    cursor: None,
                    last_poll_at: None,
                    last_ok_at: None,
                    last_error: None,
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
    fn record_ok(db: &Db, channel: &Channel, at: &str, cursor: &Cursor) -> Result<(), DbError> {
        let name = channel.as_str().to_string();
        db.with(|conn| {
            conn.execute(
                "INSERT INTO mail_adapter_state (channel, cursor, last_poll_at, last_ok_at, last_error)
                 VALUES (?1, ?2, ?3, ?3, NULL)
                 ON CONFLICT(channel) DO UPDATE SET
                     cursor       = excluded.cursor,
                     last_poll_at = excluded.last_poll_at,
                     last_ok_at   = excluded.last_ok_at,
                     last_error   = NULL",
                rusqlite::params![name, cursor.as_str(), at],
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
}

impl PollError {
    pub fn kind(&self) -> &'static str {
        match self {
            PollError::NotReady { .. } => "not_ready",
            PollError::Adapter(e) => e.kind(),
            PollError::Internal { .. } => "internal",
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
    let cursor = before.cursor_or_initial();

    // ③ 拉
    let batch = match adapter.poll(&cursor) {
        Ok(b) => b,
        Err(e) => {
            let _ = CursorState::record_attempt(db, &channel, &now, &e.to_string());
            return Err(PollError::Adapter(e));
        }
    };

    // ④ 逐条落库（显式遍历，不用迭代器链：出错要能立刻停下来说清是哪条）
    let mut inserted = 0usize;
    let mut duplicated = 0usize;
    for item in &batch.items {
        match post(db, inbound_message(item, &channel, inbox_owner)) {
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

    // ⑤ **全部落库之后**才推游标
    CursorState::record_ok(db, &channel, &now, &batch.next_cursor).map_err(|e| {
        PollError::Internal {
            what: "db",
            detail: e.to_string(),
        }
    })?;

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

/// `InboundItem` → `NewMessage`。**这是唯一一处翻译层**。
///
/// 三个字段这里不动，因为构造器已经给对了：
///
/// | 字段 | 值 | 为什么 |
/// |---|---|---|
/// | `origin` | `External` | 外部来信 ⇒ 链根，hop 0 |
/// | `expects_reply` | `false` | 外部发信人没走过这个协议，**不替他声明**「我要人回」 |
/// | `disposition` | `None` | 交给邮局按结构推导（cc 抄送不该把五个人全叫醒） |
///
/// 文字进 `Inline`：外部正文我们确实存了（有 IMAP 箱子那种「本来就不该我存」
/// 是 `Ref`，但 adapter 送来的是**内容**不是指针）。要变成 `Ref` 得 adapter
/// 明确给 `body_ref` —— 这一版契约没有这个字段，等 imap adapter 那天再加。
fn inbound_message(item: &InboundItem, channel: &Channel, owner: &Address) -> NewMessage {
    let mut msg = NewMessage::internal_in(channel.clone(), item.from.clone(), item.subject.clone());
    msg.body_text = Some(item.text.clone());
    msg.body_storage = BodyStorage::Inline;
    msg.external_id = Some(item.external_id.clone());
    msg.headers = item.raw.clone();
    msg.recipients = vec![NewRecipient::to(owner.clone())];
    msg
}
