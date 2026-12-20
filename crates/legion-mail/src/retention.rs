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
//! | 附件里 `storage = 'inline'` 的 | 字节在**库里**，烧了就真没了 |
//!
//! ⚠️ **2026-12-20 起（#1678）这张表里多了一行，原来的第五行也改了**：
//! `storage = 'blob'` 的**不再是「绝不烧」** —— 字节在盘上，现在有自己的到期路径
//! （见下一节）。它不归 `ATTACHMENTS` 那条 SQL 管（那条只看 `storage = 'inline'`）。
//!
//! # blob 附件：到期的是**文件**，不是信
//!
//! `mail_attachment.storage = 'blob'` 的字节在 `~/.legion/attachments/<日期>/legion-mail-*`（盘上）。
//! 它们按**文件层**判据到期（#1336 §六⑪）：
//!
//! - 按 `blob_path` 分组，一个文件到期 ⇔ 这组里 **`MAX(m.created_at) < cutoff`**
//!   （**按最晚那封信算**，不是最早的：同一文件可能被多封信引用 —— 引用式共享）；
//! - 组里还有 `mail_recipient.state = 'queued'` 的信 ⇒ **不删**（跟 inline 那条同一个保护）；
//! - 动作：把指向它的**所有**行 `storage = 'gone'`、`blob_path = NULL`、`gone_at = now`；
//!   文件在**事务外**才删（删文件进不了 SQL 事务）。
//!
//! ⚠️ **失败方向定死：先改行 commit → 再删文件**。删失败（Windows 被占用）
//! ⇒ 剩一个没人引用的孤儿文件，下一轮的孤儿回收能收；反过来（先删文件、改行失败）
//! ⇒ 行还是 `blob` 指着一个不存在的文件，收不回来。
//!
//! ⇒ **blob 段不能放进 [`burn`]**（那个把所有批套在同一个事务里）。
//!
//! 孤儿回收：另一遍扫「附件根/<日期>/legion-mail-*」—— 日期早于 cutoff 日
//! （**本地时区**，跟落盘的目录名同一个口径）且没有任何 `storage='blob'` 行指向它 ⇒ 删。
//! **只能按前缀认**（[`MAIL_BLOB_PREFIX`]）—— 那个目录里还有用户贴图 / 工作台 blob，不是 mail 的。
//!
//! **根是参数注入的**（[`RetentionConfig::blob_root`]）：`None` / 不存在 ⇒ 这一轮**跳过**
//! blob 清扫（一行都不改），**不是**「当空根 ⇒ 全改 gone」。
//!
//! （回到上面那张表的最后一行：）那条**`queued`** 值得多说一句：TTL 是天级，一封信用天级的时间还没投出去，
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

use std::path::{Component, Path, PathBuf};

use crate::id::rfc3339;
use legion_core::attachment_store::{day_name_of, is_date_dir_name, MAIL_BLOB_PREFIX};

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
    /// 邮件 blob 的附件根（`~/.legion/attachments/`）—— 库里 `blob_path` 是相对它的。
    ///
    /// ⚠️ **注入进来，不在这里 `Roots::try_detect()`**：测试要能指到临时目录。
    /// `None`（生产上拿不到家）/ 目录不存在 ⇒ 这一轮**跳过** blob 清扫
    /// （一行都不改）—— 跟「扫了、烧了 0 行」是两件事。
    pub blob_root: Option<PathBuf>,
}

impl Default for RetentionConfig {
    fn default() -> Self {
        Self {
            body_ttl_secs: None,
            attach_ttl_secs: None,
            sweep_every_secs: 3600,
            batch: 500,
            max_batches: 20,
            blob_root: None,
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
    /// **blob 附件被标 `gone` 的行数**（#1678）—— 一组行可能共用一个 `blob_path` ⇒
    /// 「行数」跟「文件数」不是一个数，别合成一个。
    pub blobs_gone: usize,
    /// **真删掉的文件数**（blob + 孤儿）
    pub files_removed: usize,
    /// 删文件失败的个数（行已经 `gone`，下轮的孤儿回收会再试）
    pub files_failed: usize,
    /// 孤儿回收删掉的个数（已经归在 `files_removed` 里，单独记一份）
    pub orphans_removed: usize,
    /// `blob_path` 越界（不在附件根内）而**没删**的个数 —— 该报出来
    pub blob_paths_rejected: usize,
    /// 根拿不到 / 不存在 ⇒ 这一轮**跳过了** blob 清扫（跟「烧了 0 行」不是一回事）
    pub blob_skipped_no_root: bool,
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
    ///
    /// ⚠️ **「碰了一鼻子灰」也算不得空转**（`files_failed` / `blob_paths_rejected` /
    /// `blob_skipped_no_root`）：泵里那条日志挂的是 `!is_noop() || capped`，
    /// 只数「动到了几行」的话，删不掉、越界、根拿不到都成了**每小时静默跳过**。
    pub fn is_noop(&self) -> bool {
        self.bodies_gone == 0
            && self.attachments_gone == 0
            && self.blobs_gone == 0
            && self.files_removed == 0
            && self.files_failed == 0
            && self.blob_paths_rejected == 0
            && !self.blob_skipped_no_root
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
       storage     = 'gone',
       gone_at     = ?2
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
        LIMIT ?3
 )";

/// 到期的 **blob 文件**候选。参数：`?1` 截止时刻、`?2` 批量。
///
/// ⚠️ 判据是**文件层**的：按 `blob_path` 分组，取**最晚**那封信的 `created_at`
/// （`MAX`，不是 `MIN`）—— 同一个文件可能被多封信引用（引用式共享）。
///
/// 两个排除：
/// - `a.blob_path IS NOT NULL` —— 脏数据（`storage='blob'` 但没路径）不进来，不 panic
/// - 组里还有 `queued` 的收件行 ⇒ 整组不进来（跟 inline 那条同一个保护）
///
/// ⚠️ **方向不筛**：出站行也算活引用（不数它 ⇒ 出站行指着被删的文件 ⇒ 悬空）。
pub const BLOB_CANDIDATES: &str = "\
SELECT a.blob_path
  FROM mail_attachment a
  JOIN mail_message m ON m.id = a.message_id
 WHERE a.storage    = 'blob'
   AND a.blob_path  IS NOT NULL
   AND a.blob_path NOT IN (
         SELECT a2.blob_path
           FROM mail_attachment a2
           JOIN mail_recipient r ON r.message_id = a2.message_id
          WHERE a2.storage = 'blob'
            AND a2.blob_path IS NOT NULL
            AND r.state = 'queued')
 GROUP BY a.blob_path
HAVING MAX(m.created_at) < ?1
 ORDER BY a.blob_path
 LIMIT ?2";

/// 把一个到期的 blob 文件对应的**所有**行标 `gone`。参数：`?1` blob_path、`?2` 现在（写进 `gone_at`）。
///
/// ⚠️ `blob_path = NULL` 必须清：`render_attachment` 会原样吐它
/// ⇒ 不清就是给 agent 一条指向不存在文件的路径（§五.4）。
pub const BLOB_MARK_GONE: &str = "\
UPDATE mail_attachment
   SET storage   = 'gone',
       blob_path = NULL,
       gone_at   = ?2
 WHERE blob_path = ?1
   AND storage   = 'blob'";

/// 还活着的 blob 引用（孤儿回收要问「这个文件还有没有人指着」）。
const BLOB_REFS: &str =
    "SELECT DISTINCT blob_path FROM mail_attachment WHERE storage = 'blob' AND blob_path IS NOT NULL";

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

    /// 改附件 TTL（「永不清理」= `None`）。
    ///
    /// ⚠️ **只改 cfg，不碰 `last_sweep_at`** —— 别用「重建 `Sweeper`」来现读偏好：
    /// `Sweeper::new` 把 `last_sweep_at` 置 `None`，而 [`Self::maybe_sweep`] 对 `None`
    /// 跳过节流（「第一次一定扫」）⇒ 每 tick 新建 = **每 2 秒扫一次**。
    ///
    /// 什么时候用：偏好里的「消息附件缓存超时清理」改了之后。#1678 C2 接。【#1678】
    pub fn set_attach_ttl_secs(&mut self, ttl: Option<i64>) {
        self.cfg.attach_ttl_secs = ttl;
    }

    /// 到点了就扫一遍。
    ///
    /// 返回 `Ok(None)` = **这一轮不该扫**（没配天数，或者没到间隔）——
    /// 跟「扫了」（`Some(report)`）是两件事。
    ///
    /// ⚠️ `Some(report)` **不等于**「动到了东西」：`[`BurnReport::is_noop`]` 在新语义下
    /// 把「碰了壁」（`files_failed` / `blob_paths_rejected` / `blob_skipped_no_root`）
    /// 也算进去 ⇒ 「扫了、什么都没发生」不是 `is_noop()`，是「没动到也没碰壁」。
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
            let gone = rfc3339(now_secs);
            let (n, capped) = burn(db, self.cfg.batch, self.cfg.max_batches, |conn| {
                conn.execute(ATTACHMENTS, params![cutoff, gone, self.cfg.batch as i64])
                    .map_err(DbError::from)
            })?;
            report.attachments_gone = n;
            report.capped = report.capped || capped;
            report.cutoff_attachments = Some(cutoff.clone());

            // ── blob 文件（#1678 A 段）──
            //
            // ⚠️ **不放进 `burn()`**：那里整轮一个事务，删文件落在事务里 ⇒
            //    回滚就是「文件没了、行还在」。这里是：事务内改行 → commit →
            //    出事务才 `remove_file`。
            match self.cfg.blob_root.as_deref() {
                Some(root) if root.is_dir() => {
                    let now_rfc = rfc3339(now_secs);
                    let b = sweep_blobs(db, &self.cfg, root, &cutoff, &now_rfc)?;
                    report.blobs_gone = b.blobs_gone;
                    report.files_removed = b.files_removed;
                    report.files_failed = b.files_failed;
                    report.blob_paths_rejected = b.rejected;
                    report.capped = report.capped || b.capped;
                    // 孤儿回收：早于 cutoff 日、没人引用的 `legion-mail-*`
                    if let Some(cutoff_day) = day_name_of(now_secs - ttl.max(0)) {
                        let (o, f) = sweep_orphans(db, root, &cutoff_day)?;
                        report.orphans_removed = o;
                        report.files_removed += o;
                        report.files_failed += f;
                    }
                }
                // ⚠️ 根拿不到 / 不存在 ⇒ **这一轮跳过 blob 清扫，一行都不改**。
                //    不是「当空根 ⇒ 全改 gone」——那是把库里的活引用全赊了。
                _ => report.blob_skipped_no_root = true,
            }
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

// ─────────────────────── blob 段（#1678） ───────────────────────

/// 一轮 blob 清扫的内部记录（对外是 [`BurnReport`] 的字段）。
#[derive(Debug, Default)]
struct BlobSweep {
    blobs_gone: usize,
    files_removed: usize,
    files_failed: usize,
    rejected: usize,
    capped: bool,
}

/// 把一个相对 `blob_path` 拼到附件根下，并**确认它没跑出根**（防 `..` / 绝对路径）。
///
/// `None` = 越界或认不出的形态 ⇒ **不删**（调用方数进 `blob_paths_rejected`）。
fn resolve_blob(root: &Path, rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    if p.is_absolute() {
        return None;
    }
    let mut out = root.to_path_buf();
    let mut normal = 0usize;
    for comp in p.components() {
        match comp {
            Component::Normal(s) => {
                out.push(s);
                normal += 1;
            }
            Component::CurDir => {}
            // `..` / 盘符根 / 前缀 —— 一概不认。
            _ => return None,
        }
    }
    if normal == 0 {
        return None;
    }
    Some(out)
}

/// 到期 blob 的**改行 + 删文件**。
///
/// ⚠️ **顺序定死**：事务内改行 → `COMMIT` → 出事务才 `remove_file`。
/// 删失败（Windows 被占用）只记数、**不改行**（行已经 `gone`）——
/// 剩下的孤儿文件下一轮的 [`sweep_orphans`] 会收。
///
/// ⚠️ **`resolve_blob` 在开事务之前**（李维斯 25852）：越界的 `blob_path`
/// （`..` / 绝对路径）**不进事务**。进了就会被标 `gone` + `blob_path = NULL`，
/// 而文件在根外根本删不掉 ⇒ 下一轮再也挑不到它 = **报一次之后静默**。
/// 被拒的保持 `storage='blob'` 原样 ⇒ 每一轮都会重挑到、每一次都 `warn`。
fn sweep_blobs(
    db: &Db,
    cfg: &RetentionConfig,
    root: &Path,
    cutoff: &str,
    now_rfc: &str,
) -> Result<BlobSweep, DbError> {
    let batch = cfg.batch.max(1);

    let (resolved, rejected, rows) = db.with(|conn| {
        let cand: Vec<String> = {
            let mut st = conn.prepare(BLOB_CANDIDATES).map_err(DbError::from)?;
            let it = st
                .query_map(params![cutoff, batch as i64], |r| r.get::<_, String>(0))
                .map_err(DbError::from)?;
            it.collect::<Result<Vec<String>, _>>()
                .map_err(DbError::from)?
        };

        let mut resolved: Vec<(String, PathBuf)> = Vec::new();
        let mut rejected = 0usize;
        for rel in cand {
            match resolve_blob(root, &rel) {
                Some(abs) => resolved.push((rel, abs)),
                None => {
                    tracing::warn!(
                        blob_path = %rel,
                        "blob 路径越界（不在附件根内）—— 没删它，也不改它（下一轮还会报）"
                    );
                    rejected += 1;
                }
            }
        }

        let tx = conn.unchecked_transaction().map_err(DbError::from)?;
        let mut rows = 0usize;
        for (rel, _) in &resolved {
            rows += tx
                .execute(BLOB_MARK_GONE, params![rel, now_rfc])
                .map_err(DbError::from)?;
        }
        tx.commit().map_err(DbError::from)?;
        Ok((resolved, rejected, rows))
    })?;

    let mut out = BlobSweep {
        blobs_gone: rows,
        rejected,
        // 被拒的也算「占了一个名额」—— 它们每轮都排在候选里（不静默的代价）。
        capped: resolved.len() + rejected >= batch,
        ..Default::default()
    };

    // ⚠️ 到这里事务已经 commit 了 —— 下面才碰盘。
    for (_, abs) in &resolved {
        match std::fs::remove_file(abs) {
            Ok(()) => {
                out.files_removed += 1;
                // 空了就顺手收掉；不空（还有别的文件）就静默失败，正常。
                if let Some(dir) = abs.parent() {
                    let _ = std::fs::remove_dir(dir);
                }
            }
            // 文件已经不在了（手动删了？）—— 行已经 gone，不是错误。
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => out.files_failed += 1,
        }
    }

    Ok(out)
}

/// 孤儿回收：早于 `cutoff_day` 的日期目录里、**没有任何 `storage='blob'` 行**引用的
/// `legion-mail-*` 删掉。返回 `(删掉了几个, 失败几个)`。
///
/// 为何需要它：`storage='gone'` 之后文件可能删失败（被占用），或者**上一版**删了行、
/// 没删掉文件 —— 那些文件没人指向，只能靠目录扫回来。
///
/// ⚠️ **只能按前缀认**（[`MAIL_BLOB_PREFIX`]）：同一目录里还有用户贴图 / 工作台 blob。
fn sweep_orphans(db: &Db, root: &Path, cutoff_day: &str) -> Result<(usize, usize), DbError> {
    let referenced: std::collections::HashSet<String> = db.with(|c| {
        let mut st = c.prepare(BLOB_REFS).map_err(DbError::from)?;
        let it = st
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(DbError::from)?;
        it.collect::<Result<std::collections::HashSet<_>, _>>()
            .map_err(DbError::from)
    })?;

    let mut removed = 0usize;
    let mut failed = 0usize;
    let Ok(entries) = std::fs::read_dir(root) else {
        return Ok((0, 0));
    };
    for entry in entries.flatten() {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if !is_date_dir_name(name) || name >= cutoff_day {
            continue;
        }
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for f in files.flatten() {
            let fname_os = f.file_name();
            let fname = fname_os.to_string_lossy();
            if !fname.starts_with(MAIL_BLOB_PREFIX) {
                continue;
            }
            let rel = format!("{name}/{fname}");
            if referenced.contains(&rel) {
                continue;
            }
            match std::fs::remove_file(f.path()) {
                Ok(()) => removed += 1,
                Err(_) => failed += 1,
            }
        }
        // 空了才收得掉。
        let _ = std::fs::remove_dir(&dir);
    }
    Ok((removed, failed))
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

    /// ⭐ 改附件 TTL **只改 cfg**，不动 `last_sweep_at`（#1678 C2 要靠它现读偏好）。
    ///
    /// 反例：拿「重建 Sweeper」来现读 ⇒ `last_sweep_at` 被置 None ⇒
    /// `maybe_sweep` 对 None 跳过节流 ⇒ **每 tick 扫一次**。
    #[test]
    fn set_attach_ttl_secs_keeps_the_throttle_clock() {
        let db = Db::open_in_memory().unwrap();
        crate::schema::migrate(&db).unwrap();
        let mut s = Sweeper::new(RetentionConfig {
            attach_ttl_secs: Some(1),
            sweep_every_secs: 3600,
            ..Default::default()
        });
        assert!(s.maybe_sweep(&db, 1_000).unwrap().is_some());

        // 「永不清理」= None ⇒ is_on() false ⇒ 直接不扫
        s.set_attach_ttl_secs(None);
        assert_eq!(s.maybe_sweep(&db, 2_000).unwrap(), None);

        // 又开回来：**节流照旧生效**（不是「刚改完就立刻扫」）
        s.set_attach_ttl_secs(Some(1));
        assert_eq!(s.last_sweep_at(), Some(1_000), "⚠️ 时刻不许被重置");
        assert_eq!(
            s.maybe_sweep(&db, 2_001).unwrap(),
            None,
            "⚠️ 改 cfg 不等于绕过节流"
        );
        assert!(s.maybe_sweep(&db, 4_600).unwrap().is_some(), "到点才扫");
    }
}
