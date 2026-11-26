//! **保留期** —— 到期的正文烧掉，**行留着**。
//!
//! 邮局是管道不是仓库。这条从期 0 就写在设计稿里，但代码里一行都没有 ——
//! 这个模块补的就是它。
//!
//! # 先说清它救什么、不救什么
//!
//! **不救库的体积。** 实测 2026-11-26（`C:\Users\kalul\.legion\legion.db`，261.3 MB）：
//!
//! | 数据 | 行数 | 文本量 |
//! |---|---|---|
//! | `mail_message` 全表 | 128 | **0.158 MB** |
//! | `chat_message` 三列（content/reasoning/tool_calls） | 67528 | **107.5 MB** |
//!
//! 邮件占 0.06%。压着库的是聊天表，跟这个模块无关。
//!
//! **它救的是这一条：**
//!
//! > 用户的微信聊天记录不该永久躺在明文库里。那是**别人的话**，
//! > 我们没有替他留档的授权。
//!
//! 这个理由跟库多大无关，跟**数据是谁的**有关。
//!
//! # 为什么烧正文、不删行
//!
//! 两个硬理由，删了行会一起塌：
//!
//! 1. **`hop` 递推**：[`crate::post::post`] 算链深时查父信的 `hop`
//!    （按 `pack_id`）。整行删了 ⇒ 查不到 ⇒ 落到「父信不可考」分支按 1 算
//!    ⇒ 老链被当成链根，hop 偏低。**降级方向是静的，看不见。**
//! 2. **幂等索引**：`ux_mail_message_ext (channel, external_id)`。行没了索引就没了
//!    ⇒ adapter 重投一轮旧消息 ⇒ 落成新信 ⇒ 用户看到两遍。
//!
//! 所以 `COUNT(*)` 在清扫前后**必须相等**（`tests/retention.rs` 钉这条）。
//!
//! # 五种行绝不烧
//!
//! | 行 | 为什么不烧 |
//! |---|---|
//! | `direction = 'out'` | **出站我们自己就是源头**。SMTP 发出去之后手里这份是唯一一份，源头不替我们留。见 [`crate::post::NewMessage::validate`] 里的 `OutboundMustBeInline` |
//! | `body_storage = 'ref'` | 源头有箱子（IMAP / Gitea）。本来就不该我存，也轮不到我焚 |
//! | `body_storage = 'gone'` | 已经烧过了。幂等靠它 |
//! | 还有收件行是 `queued` 的 | **还没人读过**。烧掉 = 让别人没读到的话消失，而且没人知道 |
//! | 附件里 `storage = 'blob'` 的 | 字节在**盘上**不在库里。只烧指针不删文件 ⇒ 留一个永远找不回来的孤儿，比不烧更坏。等有 file store 的归属规则再说 |
//!
//! 最后那条（`queued`）值得多说一句：TTL 是天级，一封信用天级的时间还没投出去，
//! 说明 adapter 或 pump 早就坏了。**但「系统坏了」不该由「把这封信烧掉」来表达** ——
//! 该由不烧它、让它留在队列里表达。坏掉的东西要显眼，不能靠删掉来收场。
//!
//! # 为什么不给默认天数
//!
//! TTL 必须**远大于 adapter 的游标回补窗口** —— 否则 adapter 重投一轮旧消息时，
//! 我们这边已经没有幂等记录，会把它们落成新信。
//!
//! iLink 的 `sync_buf` 服务端保留多久还没核（设计稿 §5 #3）。在核清之前
//! **默认是 `None` = 不焚**：只做机制，不留死值。配了一个数就干活，没配就一行 SQL 都不发。

use legion_core::db::{Db, DbError};
use rusqlite::params;

use crate::id::rfc3339;

/// 保留期参数。
#[derive(Debug, Clone)]
pub struct RetentionConfig {
    /// 入站正文保留多少秒。`None` = **不焚**（默认，理由见模块文档）。
    pub body_ttl_secs: Option<i64>,
    /// 入站附件（存在库里的那一份）保留多少秒。`None` = 不焚。
    ///
    /// ⚠️ 附件没有自己的时间戳 —— 判据是**父信的 `created_at`**。见 [`ATTACHMENTS`]。
    pub attach_ttl_secs: Option<i64>,
    /// 两次清扫之间至少隔多少秒。
    ///
    /// 泵每 2 秒 tick 一次，而清扫是**天级**的事 —— 不节流就是在
    /// 每 2 秒问一次「有没有一年前的信」（索引扫描，白烧 CPU）。
    /// `0` = 不节流（只给测试用）。
    pub sweep_every_secs: i64,
    /// 一条 `UPDATE` 最多动几行。
    pub batch: usize,
    /// 一次清扫最多跑几批 —— 兜住「启动时碰上巨大积压」。
    ///
    /// ⚠️ 没有这个上限的话，一年没开的库第一次启动会**在一次清扫里**
    /// 拿着写锁跑几十万行，泵的投递在这一轮全被卡住 —— 症状是「legion 启动后
    /// 头一分钟不收信」。跑不完的下一轮接着烧，不丢。
    pub max_batches: usize,
}

impl Default for RetentionConfig {
    fn default() -> Self {
        Self {
            body_ttl_secs: None,
            attach_ttl_secs: None,
            sweep_every_secs: 3600,
            batch: 500,
            max_batches: 20,
        }
    }
}

impl RetentionConfig {
    /// 配了天数才算「开着」—— 两个都是 `None` 时清扫是**空操作**（连 SQL 都不发）。
    pub fn is_on(&self) -> bool {
        self.body_ttl_secs.is_some() || self.attach_ttl_secs.is_some()
    }
}

/// 一轮清扫干了什么。
///
/// ⚠️ 字段全是**数**，不是判断 —— 调用方拿它写日志，别拿它做决策。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BurnReport {
    /// 正文被烧掉的信数（`inline → gone`）
    pub bodies_gone: usize,
    /// 库内附件被烧掉的个数（`inline → gone`）
    pub attachments_gone: usize,
    /// 这一轮**碰到了批量上限** ⇒ 还有到期的没烧完，下一轮接着烧。
    ///
    /// ⚠️ 它是「没做完」，不是「出错」。看见它是 `true` 只需要知道
    /// 「库里的积压比一次清扫能处理的多」。
    pub capped: bool,
    /// 这一轮用的截止时刻（正文）—— 写进日志，出问题能倒推
    pub cutoff_bodies: Option<String>,
    /// 这一轮用的截止时刻（附件）
    pub cutoff_attachments: Option<String>,
}

impl BurnReport {
    /// 这一轮有没有真动到东西
    pub fn is_noop(&self) -> bool {
        self.bodies_gone == 0 && self.attachments_gone == 0
    }
}

// ─────────────────────── SQL ───────────────────────

/// 烧正文。参数：`?1` 截止时刻、`?2` 现在（写进 `body_gone_at`）、`?3` 批量。
///
/// ⚠️ **五个 `WHERE` 条件一个都不能省**，每个对应一条「绝不烧」（见模块文档那张表）。
pub const BODIES: &str = "\
UPDATE mail_message
   SET body_text     = NULL,
       body_html     = NULL,
       body_storage  = 'gone',
       body_gone_at  = ?2
 WHERE id IN (
       SELECT m.id
         FROM mail_message m
        WHERE m.body_storage = 'inline'
          AND m.direction    = 'in'
          AND m.created_at   < ?1
          AND NOT EXISTS (
                SELECT 1 FROM mail_recipient r
                 WHERE r.message_id = m.id
                   AND r.state = 'queued')
        LIMIT ?3
 )";

/// 烧库内附件。参数：`?1` 截止时刻、`?2` 批量。
///
/// ⚠️ `storage = 'inline'` 才进来：`blob` 的字节在**盘上**，只标记 `gone`
/// 等于把唯一一份指针烧了、文件留在盘上没人认领。
pub const ATTACHMENTS: &str = "\
UPDATE mail_attachment
   SET inline_data = NULL,
       storage     = 'gone'
 WHERE id IN (
       SELECT a.id
         FROM mail_attachment a
         JOIN mail_message m ON m.id = a.message_id
        WHERE a.storage    = 'inline'
          AND m.direction  = 'in'
          AND m.created_at < ?1
          AND NOT EXISTS (
                SELECT 1 FROM mail_recipient r
                 WHERE r.message_id = m.id
                   AND r.state = 'queued')
        LIMIT ?2
 )";

// ─────────────────────── 扫 ───────────────────────

/// 清扫器。**有状态**（记上一次扫的时刻），没有自己的线程 —— 谁来驱动由调用方定。
///
/// 生产里挂在 [`crate::pump::Pump`] 的同一轮 tick 上（不新起线程）。
#[derive(Debug, Clone)]
pub struct Sweeper {
    cfg: RetentionConfig,
    last_sweep_at: Option<i64>,
}

impl Sweeper {
    pub fn new(cfg: RetentionConfig) -> Self {
        Self {
            cfg,
            last_sweep_at: None,
        }
    }

    pub fn config(&self) -> &RetentionConfig {
        &self.cfg
    }

    /// 上一次真扫是什么时候（`None` = 还没扫过）
    pub fn last_sweep_at(&self) -> Option<i64> {
        self.last_sweep_at
    }

    /// 到点了就扫一遍。
    ///
    /// 返回 `Ok(None)` = **这一轮不该扫**（没配天数，或者没到间隔）——
    /// 跟「扫了、一行没烧」（`Some(report)` 且 [`BurnReport::is_noop`]）是两件事。
    ///
    /// ⚠️ 第一次调用**一定扫**：`last_sweep_at` 是 `None`。这就是
    /// 「启动时扫一遍」—— 不需要另写一条启动路径。
    pub fn maybe_sweep(&mut self, db: &Db, now_secs: i64) -> Result<Option<BurnReport>, DbError> {
        if !self.cfg.is_on() {
            return Ok(None);
        }
        if let Some(t) = self.last_sweep_at {
            if self.cfg.sweep_every_secs > 0 && now_secs - t < self.cfg.sweep_every_secs {
                return Ok(None);
            }
        }
        // ⭐ **先记时刻再干活**：反过来，中途出错会每一轮都重扫一次
        //    （错是持久的，于是变成每 2 秒烧一次 CPU —— 错误自己长成了放大器）。
        self.last_sweep_at = Some(now_secs);
        self.sweep(db, now_secs).map(Some)
    }

    /// 立刻扫一遍，不看节流。**测试用**，也给「用户点了『现在清理』」这种入口留着。
    pub fn sweep(&self, db: &Db, now_secs: i64) -> Result<BurnReport, DbError> {
        let mut report = BurnReport {
            capped: false,
            ..Default::default()
        };

        if let Some(ttl) = self.cfg.body_ttl_secs {
            let cutoff = cutoff_of(now_secs, ttl);
            let gone = rfc3339(now_secs);
            let (n, capped) = burn(db, self.cfg.batch, self.cfg.max_batches, |conn| {
                conn.execute(BODIES, params![cutoff, gone, self.cfg.batch as i64])
                    .map_err(DbError::from)
            })?;
            report.bodies_gone = n;
            report.capped = report.capped || capped;
            report.cutoff_bodies = Some(cutoff);
        }

        if let Some(ttl) = self.cfg.attach_ttl_secs {
            let cutoff = cutoff_of(now_secs, ttl);
            let (n, capped) = burn(db, self.cfg.batch, self.cfg.max_batches, |conn| {
                conn.execute(ATTACHMENTS, params![cutoff, self.cfg.batch as i64])
                    .map_err(DbError::from)
            })?;
            report.attachments_gone = n;
            report.capped = report.capped || capped;
            report.cutoff_attachments = Some(cutoff);
        }

        Ok(report)
    }
}

/// 截止时刻。**负数 TTL 夹到 0** —— `rfc3339` 对负数会产出 `-001-…` 这种
/// 宽度不一样的串，而下面的比较是**字典序**比较，宽度一变就全错。
fn cutoff_of(now_secs: i64, ttl_secs: i64) -> String {
    rfc3339(now_secs - ttl_secs.max(0))
}

/// 一批一批地烧，直到烧完或者撞上 `max_batches`。
///
/// 返回 `(总共烧了几行, 是否撞上上限)`。
///
/// ⚠️ **整轮一个事务**：中途失败什么都不留，报告里的数也对得上库。
/// 分批不是为了事务小（那是 `batch` 的事），是为了**一次不拿写锁太久**。
fn burn(
    db: &Db,
    batch: usize,
    max_batches: usize,
    mut one_batch: impl FnMut(&rusqlite::Connection) -> Result<usize, DbError>,
) -> Result<(usize, bool), DbError> {
    let batch = batch.max(1);
    let rounds = max_batches.max(1);

    db.with(|conn| {
        let tx = conn.unchecked_transaction().map_err(DbError::from)?;
        let mut total = 0usize;
        let mut capped = false;
        for i in 0..rounds {
            let n = one_batch(&tx)?;
            total += n;
            if n < batch {
                // 没跑满 ⇒ 到期的一行不剩了
                break;
            }
            if i + 1 == rounds {
                capped = true;
            }
        }
        tx.commit().map_err(DbError::from)?;
        Ok((total, capped))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::epoch_now;

    #[test]
    fn default_is_off() {
        // ⚠️ 这是这条 feature 的**安全默认**：升级到这一版不该烧任何人的信
        let cfg = RetentionConfig::default();
        assert!(!cfg.is_on(), "默认必须是「不焚」—— 天数还没定");
    }

    #[test]
    fn cutoff_is_lexicographically_comparable() {
        // 整条 TTL 判据都建立在「created_at 是定宽串、能直接比大小」上，
        // 而 `fmt_rfc3339` 的宽度在负年份会变。
        let now = epoch_now();
        let a = cutoff_of(now, 0);
        let b = cutoff_of(now, 86_400);
        assert_eq!(a.len(), 20, "截止串必须是 20 字符：{a}");
        assert_eq!(b.len(), 20, "截止串必须是 20 字符：{b}");
        assert!(b < a, "一天前的截止时刻必须小于现在：{b} vs {a}");
        assert!(a.starts_with("20"), "必须是 UTC 的 Z 串：{a}");
    }

    #[test]
    fn negative_ttl_is_clamped_not_overflowed() {
        let now = epoch_now();
        let c = cutoff_of(now, -999);
        assert_eq!(c.len(), 20, "负 TTL 不能产出宽度不一样的串：{c}");
        assert_eq!(c, cutoff_of(now, 0));
    }

    #[test]
    fn unconfigured_sweeper_never_touches_the_db() {
        // 用一个**没建表**的库：真发 SQL 就会炸。它没炸 ⇒ 一行都没发。
        let db = Db::open_in_memory().unwrap();
        let mut s = Sweeper::new(RetentionConfig::default());
        assert_eq!(s.maybe_sweep(&db, 1_000).unwrap(), None);
        assert_eq!(s.last_sweep_at(), None, "没扫过就不该记时刻");
    }

    #[test]
    fn first_call_always_sweeps() {
        let db = Db::open_in_memory().unwrap();
        crate::schema::migrate(&db).unwrap();
        let mut s = Sweeper::new(RetentionConfig {
            body_ttl_secs: Some(1),
            ..Default::default()
        });
        let r = s.maybe_sweep(&db, 1_000).unwrap();
        assert!(r.is_some(), "第一次调用必须真扫（这就是启动时那一遍）");
        assert_eq!(s.last_sweep_at(), Some(1_000));
    }

    #[test]
    fn throttle_blocks_the_second_call() {
        let db = Db::open_in_memory().unwrap();
        crate::schema::migrate(&db).unwrap();
        let mut s = Sweeper::new(RetentionConfig {
            body_ttl_secs: Some(1),
            sweep_every_secs: 3600,
            ..Default::default()
        });
        assert!(s.maybe_sweep(&db, 1_000).unwrap().is_some());
        assert_eq!(s.maybe_sweep(&db, 1_001).unwrap(), None, "间隔没到就不该扫");
        assert!(s.maybe_sweep(&db, 4_600).unwrap().is_some(), "到点要扫");
    }
}
