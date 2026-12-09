//! 闹钟的仓储 —— **SQL 只有这一处**（issue #1277）。
//!
//! ## 边界
//!
//! | 谁 | 干什么 |
//! |---|---|
//! | 本模块 | 建表（迁移）+ 全部 SQL + 权限判据 |
//! | `domain::schedule` | 纯算术：[`Alarm::occurrences`](crate::domain::schedule::Alarm::occurrences) |
//! | 前端 / 壳 / 工具 | 只通过本模块的函数 |
//!
//! ## ⚠️ 时间统一存 **epoch 秒（INTEGER）**，不是 RFC3339 字符串
//!
//! 跟 `todo` 相反，判据是**谁消费**：`todo` 的时间给人看（「今天」「明天」），
//! 闹钟的时间给机器算（`(from, to]` 区间比较）。理由见 `domain::schedule` 模块文档。
//!
//! ## ⚠️ 刻意**没有**的列
//!
//! - ❌ **`next_run_at`** —— 「下次何时响」是算出来的。存了就是第二份真相：
//!   改规则忘了重算就开始漂，而漂了之后**界面上显示的时间是对的、实际响的时间是错的**。
//! - ❌ **`trigger_kind`**（跟 `trigger_json` 并存的冗余列）—— 同一个事实存两处，
//!   迟早不一致。要按类型筛就在 Rust 侧筛（总量几十条，不值得为它加一列）。
//! - ❌ **`tz`** —— 用系统本地时区。存任意 IANA 名要拖 `chrono-tz`（几百 KB 时区表），
//!   而用户在自己机器上设「每天 9 点」要的就是**这台机器的** 9 点。
//!
//! ## ⭐ 两个 fired 字段，分工不混
//!
//! | 字段 | 干什么 | 谁读 |
//! |---|---|---|
//! | `last_fired_at` | 界面显示「上次何时响过」+ once 过期判定 | 界面 |
//! | `last_fired_key` | **防同一个 occurrence 重复投递** | 调度器 |
//!
//! 判据：前者记「时间」，后者记「身份」。混成一个，就会在「处理得比现在慢」时算错 ——
//! agent 忙、信在泵里压了 3 分钟，这期间每拍都会看到「那个点已经过了」。

use super::db::{Db, DbError};
use super::domain::schedule::{
    fmt_epoch_local, new_id, now_secs, Alarm, Trigger, Window, MIN_EVERY_SECS,
};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

/// schema 版本 —— 加字段时 +1，并在 [`MIGRATIONS`] 里追加一段。
pub const MODULE: &str = "schedule";
/// ⚠️ **加迁移就必须改这里** —— 它跟 `MIGRATIONS` 的最后一项是同一个数。
pub const SCHEMA_VERSION: i64 = 1;

/// `'user'` —— 跟 `todo` 同一个哨兵值（两处写同一个字面量，判据是它已经是仓库级约定）。
pub const CREATOR_USER: &str = "user";

/// v1：一张表 + 两个索引。
///
/// ## 为什么 `trigger` 存 JSON 而 `window` 拆成列
///
/// 判据：**这个字段需不需要在 SQL 层按它过滤 / 排序**。
///
/// | 字段 | SQL 层要用吗 | 存法 |
/// |---|---|---|
/// | `trigger` | ❌ 从来不用（变体还在长，加一种不该加一列/一次迁移） | JSON |
/// | `window_start` / `window_end` | ✅ 是区间比较，调度器要筛「跟这一拍有交集的」 | 两个 INTEGER |
///
/// 副产品：加第 5 种 trigger **零迁移**。
const V1: &str = "
CREATE TABLE IF NOT EXISTS schedule_alarm (
    id             TEXT PRIMARY KEY,
    agent_id       TEXT NOT NULL,
    created_by     TEXT NOT NULL DEFAULT 'user',
    name           TEXT NOT NULL,
    prompt         TEXT NOT NULL,
    enabled        INTEGER NOT NULL DEFAULT 1,
    trigger_json   TEXT NOT NULL,
    window_start   INTEGER NOT NULL,
    window_end     INTEGER,
    created_at     INTEGER NOT NULL,
    last_fired_at  INTEGER,
    last_fired_key INTEGER
);

CREATE INDEX IF NOT EXISTS idx_schedule_alarm_agent   ON schedule_alarm(agent_id);
CREATE INDEX IF NOT EXISTS idx_schedule_alarm_enabled ON schedule_alarm(enabled);
";

const MIGRATIONS: &[(i64, &str)] = &[(1, V1)];

/// 跑迁移（幂等；跳版会报错，这一层是 `db::migrations` 守着的）。
pub fn migrate(db: &Db) -> Result<(), DbError> {
    for (version, sql) in MIGRATIONS {
        db.migrate(MODULE, *version, sql)?;
    }
    Ok(())
}

// ─────────────────────── 错误 ───────────────────────

/// 闹钟模块的错误。
///
/// ## ⚠️ 为什么「输入不合法」不是 [`DbError`]
///
/// 调用方对这两种的反应**完全不同**：
///
/// | | 谁该改 | 用户看到什么 |
/// |---|---|---|
/// | `Invalid` | 调用方 / 用户改输入 | 「每 30 秒太细了」 |
/// | `Db` | 谁都不该改，是系统故障 | 「数据库读不了」 |
///
/// 合进 `DbError` 会让工具层的错误信封把「你填错了」报成「系统坏了」。
#[derive(Debug)]
pub enum ScheduleError {
    Db(DbError),
    /// 校验没过（空名字 / 非法钟点 / 间隔太细 / 窗口颠倒）
    Invalid(String),
}

impl From<DbError> for ScheduleError {
    fn from(e: DbError) -> Self {
        Self::Db(e)
    }
}

impl std::fmt::Display for ScheduleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Db(e) => write!(f, "数据库错误：{e}"),
            Self::Invalid(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for ScheduleError {}

// ─────────────────────── 结果类型 ───────────────────────

/// 一条读不出来的行（`trigger_json` 解不动）。
///
/// ## ⚠️ 为什么不是「跳过就算了」
///
/// 静默跳过 = **用户设的闹钟凭空消失**，而且是那种「我明明设过」查不出来的消失。
/// 但让一条坏行把整个 `list` 拖挂也不对（一个手改坏的值不该让界面白屏）。
///
/// ⇒ 跳过它，但**把它带上**，让调用方能报出来。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedRow {
    pub id: String,
    /// 原始错误（解析器原文，不加工）
    pub error: String,
}

/// `list` 的结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmList {
    pub alarms: Vec<Alarm>,
    /// 读不出来的行 —— 空才是正常的
    pub skipped: Vec<SkippedRow>,
}

/// 改动一条闹钟的结果 —— **三态，不是 `bool`**。
///
/// 理由照 `todo::DeleteOutcome`：`false` 有两种意思（不存在 / 不是你的），
/// 合成一个就是**静默失效** —— 调用方会以为 id 写错了，换个 id 再试，
/// 永远不知道自己是被拒了。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum WriteOutcome {
    /// 成功（带上改完的样子，调用方不用再读一次库）
    Ok(Alarm),
    NotFound,
    NotOwner {
        /// 真正建它的人：`"user"` / `"agent:<name>"`
        ///
        /// ⚠️⚠️ **`rename` 不能省**：枚举上的 `rename_all` 只改**变体名**，
        /// 不改变体里的字段名（`domain::schedule` 的 Trigger 那条测试抓过同一个坑）。
        #[serde(rename = "createdBy")]
        created_by: String,
    },
}

/// 建一条闹钟的输入。
///
/// ⚠️ `created_by` 由**平台注入**（工具层从上下文取），不是用户填的 ——
/// 让人能自己填就是能冒名，那 `NotOwner` 那道闸等于不存在。
///
/// ## ⚠️ 为什么还是 `Deserialize` 的
///
/// 因为它要能被 IPC（Tauri 命令参数）和工具口直接反序列化。
/// 防冒名的做法**不在类型上，在入口上**：
///
/// | 入口 | 谁盖 `created_by` |
/// |---|---|
/// | `schedule_cmds::create_schedule_alarm` | 壳盖成 `"user"`（调用方只能是 webview） |
/// | `legion_schedule_create` 工具 | 执行体从上下文取（平台注入） |
///
/// ⇒ `#[serde(default)]` 让调用方**可以**不传，传了也会被入口覆盖。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmInput {
    /// 挂在谁身上（agent id）
    pub agent_id: String,
    /// 谁建的（`"user"` / `"agent:<name>"`）—— **入口盖，不信任参数**。
    #[serde(default)]
    pub created_by: String,
    pub name: String,
    pub prompt: String,
    pub trigger: Trigger,
    /// `None` = 创建时刻（煊 2026-12-08：「start-at 默认值是最确定的，
    /// 因为不可能早于闹钟被创建」）
    pub window_start: Option<i64>,
    /// `None` = 永不结束
    pub window_end: Option<i64>,
    pub enabled: bool,
}

/// 改一条闹钟 —— **字段级 patch**，`None` = 不改。
///
/// ⚠️ 但 `window` 是**整体替换**（不是窗口内的字段级 patch），因为：
/// 它只有两个字段，而「把结束时间设回 None」跟「不改结束时间」在字段级 patch 里
/// 需要 `Option<Option<i64>>`（三层），那种类型读起来比整体替换更难对。
/// 调用方（界面 / 工具）手里本来就是完整值。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmPatch {
    pub name: Option<String>,
    pub prompt: Option<String>,
    pub trigger: Option<Trigger>,
    pub window: Option<Window>,
    pub enabled: Option<bool>,
}

// ─────────────────────── 行映射 ───────────────────────

fn row_to_alarm(r: &Row) -> rusqlite::Result<Alarm> {
    // ⚠️ 解析失败要抛出去（不是 unwrap 一个空 Trigger）——
    //    调用方靠这个错误把这一行收进 `skipped`，而不是装作它不存在。
    let raw: String = r.get("trigger_json")?;
    let trigger: Trigger = serde_json::from_str(&raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;

    Ok(Alarm {
        id: r.get("id")?,
        agent_id: r.get("agent_id")?,
        created_by: r.get("created_by")?,
        name: r.get("name")?,
        prompt: r.get("prompt")?,
        enabled: r.get::<_, i64>("enabled")? != 0,
        trigger,
        window: Window {
            start_at: r.get("window_start")?,
            end_at: r.get("window_end")?,
        },
        created_at: r.get("created_at")?,
        last_fired_at: r.get("last_fired_at")?,
        last_fired_key: r.get("last_fired_key")?,
    })
}

// ─────────────────────── 读 ───────────────────────

/// 全部闹钟（含禁用的、含过期的）。`agent_id` 给了就只取那条泳道。
///
/// ⚠️ **不按 `enabled` 过滤** —— 界面要显示禁用行（压暗但可见），
/// 用户得能找回来重新打开。要「只取会响的」用 [`enabled_alarms`]。
pub fn list(db: &Db, agent_id: Option<&str>) -> Result<AlarmList, ScheduleError> {
    db.with(|c| {
        let mut out = AlarmList {
            alarms: Vec::new(),
            skipped: Vec::new(),
        };

        let sql_all = "SELECT * FROM schedule_alarm ORDER BY created_at ASC, id ASC";
        let sql_one = "SELECT * FROM schedule_alarm WHERE agent_id = ?1 \
                       ORDER BY created_at ASC, id ASC";

        let mut collect = |rows: &mut rusqlite::Rows| -> Result<(), DbError> {
            loop {
                match rows.next() {
                    Ok(Some(r)) => match row_to_alarm(r) {
                        Ok(a) => out.alarms.push(a),
                        Err(e) => {
                            // 拿 id 可能也失败（那一行整行是坏的）⇒ 用空串占位，
                            // 但错误原文照带 —— 有原文就能去 sqlite3 里查。
                            let id = r.get::<_, String>("id").unwrap_or_default();
                            out.skipped.push(SkippedRow {
                                id,
                                error: e.to_string(),
                            });
                        }
                    },
                    Ok(None) => break,
                    Err(e) => return Err(DbError::Sqlite(e)),
                }
            }
            Ok(())
        };

        match agent_id {
            Some(a) => {
                let mut st = c.prepare(sql_one)?;
                let mut rows = st.query(params![a])?;
                collect(&mut rows)?;
            }
            None => {
                let mut st = c.prepare(sql_all)?;
                let mut rows = st.query([])?;
                collect(&mut rows)?;
            }
        }

        Ok(out)
    })
    .map_err(ScheduleError::Db)
}

/// **会响的**那条泳道里的闹钟：`enabled = 1`，且窗口还没过期。
///
/// 调度器每拍调这个。窗口过滤放在 SQL 里（这是「拆列」白拿的好处）。
///
/// ⚠️ `window_start` **不参与筛选** —— 未来的闹钟要能被看见「还没开始」，
/// 而且每拍重新算一次窗口的代价是几次整数比较，不值得为它加一个
/// 「下次何时开始」的缓存（那就是又一份真相）。
pub fn enabled_alarms(db: &Db, now: i64) -> Result<AlarmList, ScheduleError> {
    db.with(|c| {
        let mut st = c.prepare(
            "SELECT * FROM schedule_alarm \
             WHERE enabled = 1 AND (window_end IS NULL OR window_end >= ?1) \
             ORDER BY created_at ASC, id ASC",
        )?;
        let mut rows = st.query(params![now])?;

        let mut out = AlarmList {
            alarms: Vec::new(),
            skipped: Vec::new(),
        };
        loop {
            match rows.next() {
                Ok(Some(r)) => match row_to_alarm(r) {
                    Ok(a) => out.alarms.push(a),
                    Err(e) => {
                        let id = r.get::<_, String>("id").unwrap_or_default();
                        out.skipped.push(SkippedRow {
                            id,
                            error: e.to_string(),
                        });
                    }
                },
                Ok(None) => break,
                Err(e) => return Err(DbError::Sqlite(e)),
            }
        }
        Ok(out)
    })
    .map_err(ScheduleError::Db)
}

/// 取一条（不存在 ⇒ `None`）。
pub fn get(db: &Db, id: &str) -> Result<Option<Alarm>, ScheduleError> {
    db.with(|c| {
        let a = c
            .query_row(
                "SELECT * FROM schedule_alarm WHERE id = ?1",
                params![id],
                row_to_alarm,
            )
            .optional()?;
        Ok(a)
    })
    .map_err(ScheduleError::Db)
}

// ─────────────────────── 写 ───────────────────────

/// 建一条。
///
/// `id` / `created_at` 在这里生成（不接受调用方给）—— 判据是：
/// 让调用方给 `created_at` 就能伪造「它从很久以前就在跑」，
/// 而那个值会被界面拿去显示。
pub fn create(db: &Db, input: AlarmInput) -> Result<Alarm, ScheduleError> {
    let now = now_secs();
    let alarm = Alarm {
        id: new_id(),
        agent_id: input.agent_id,
        created_by: input.created_by,
        name: input.name.trim().to_string(),
        prompt: input.prompt,
        enabled: input.enabled,
        trigger: input.trigger,
        window: Window {
            // ⚠️ 缺省 = **创建时刻**（不是 0、不是今天零点）
            start_at: input.window_start.unwrap_or(now),
            end_at: input.window_end,
        },
        created_at: now,
        last_fired_at: None,
        last_fired_key: None,
    };

    alarm.validate().map_err(ScheduleError::Invalid)?;

    let trigger_json =
        serde_json::to_string(&alarm.trigger).map_err(|e| ScheduleError::Invalid(e.to_string()))?;

    db.with(|c| {
        c.execute(
            "INSERT INTO schedule_alarm \
             (id, agent_id, created_by, name, prompt, enabled, trigger_json, \
              window_start, window_end, created_at, last_fired_at, last_fired_key) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, NULL)",
            params![
                alarm.id,
                alarm.agent_id,
                alarm.created_by,
                alarm.name,
                alarm.prompt,
                if alarm.enabled { 1i64 } else { 0i64 },
                trigger_json,
                alarm.window.start_at,
                alarm.window.end_at,
                alarm.created_at,
            ],
        )?;
        Ok(())
    })
    .map_err(ScheduleError::Db)?;

    Ok(alarm)
}

/// 改一条。`actor` 是调用方身份（`"user"` / `"agent:<name>"`）。
///
/// ## 权限判据
///
/// **只有 `created_by` 那个人能改**（`user` 能改任何人的）。
///
/// 为什么不跟「谁能建」一致（任何 agent 都能给别人建）：建是**一次性**的，
/// 改是**持续**的。允许别人改你设的闹钟，等于允许他悄悄改掉你的作息。
pub fn update(
    db: &Db,
    id: &str,
    patch: AlarmPatch,
    actor: &str,
) -> Result<WriteOutcome, ScheduleError> {
    let current = match get(db, id)? {
        Some(a) => a,
        None => return Ok(WriteOutcome::NotFound),
    };
    if !may_write(&current.created_by, actor) {
        return Ok(WriteOutcome::NotOwner {
            created_by: current.created_by,
        });
    }

    let mut next = current;
    if let Some(v) = patch.name {
        next.name = v.trim().to_string();
    }
    if let Some(v) = patch.prompt {
        next.prompt = v;
    }
    if let Some(v) = patch.trigger {
        next.trigger = v;
    }
    if let Some(v) = patch.window {
        next.window = v;
    }
    if let Some(v) = patch.enabled {
        next.enabled = v;
    }

    next.validate().map_err(ScheduleError::Invalid)?;

    let trigger_json =
        serde_json::to_string(&next.trigger).map_err(|e| ScheduleError::Invalid(e.to_string()))?;

    db.with(|c| {
        let n = c.execute(
            "UPDATE schedule_alarm SET \
             name = ?2, prompt = ?3, enabled = ?4, trigger_json = ?5, \
             window_start = ?6, window_end = ?7 \
             WHERE id = ?1",
            params![
                next.id,
                next.name,
                next.prompt,
                if next.enabled { 1i64 } else { 0i64 },
                trigger_json,
                next.window.start_at,
                next.window.end_at,
            ],
        )?;
        // 读到过、再写没写到 ⇒ 中间被删了（并发下会发生）
        if n == 0 {
            return Ok(WriteOutcome::NotFound);
        }
        Ok(WriteOutcome::Ok(next.clone()))
    })
    .map_err(ScheduleError::Db)
}

/// 删一条（**物理删**）。
///
/// ⚠️ 跟 `todo` 的软删除不同，这里是真删。判据：todo 是**用户资产**（写了一半的想法、
/// 忘了一年的待办，删错了没法重来）；闹钟是**配置**（重填一遍就回来了，且
/// 留着它会继续占一行界面）。软删除对配置类数据没有收益，只有「废纸篓里堆满
/// 十年前的一次性闹钟」。
pub fn delete(db: &Db, id: &str, actor: &str) -> Result<WriteOutcome, ScheduleError> {
    let current = match get(db, id)? {
        Some(a) => a,
        None => return Ok(WriteOutcome::NotFound),
    };
    if !may_write(&current.created_by, actor) {
        return Ok(WriteOutcome::NotOwner {
            created_by: current.created_by,
        });
    }

    db.with(|c| {
        let n = c.execute("DELETE FROM schedule_alarm WHERE id = ?1", params![id])?;
        if n == 0 {
            return Ok(WriteOutcome::NotFound);
        }
        Ok(WriteOutcome::Ok(current.clone()))
    })
    .map_err(ScheduleError::Db)
}

/// `actor` 能不能改 / 删 `created_by` 建的东西。
///
/// `user` 能改任何人的 —— 用户是这台机器的主人，而 agent 是它雇的。
pub fn may_write(created_by: &str, actor: &str) -> bool {
    actor == CREATOR_USER || actor == created_by
}

// ─────────────────────── 触发记账 ───────────────────────

/// 这次触发的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FireClaim {
    /// 抢到了，去投递吧
    Claimed,
    /// 这个 occurrence 已经被处理过了（上一拍 / 另一个调度器）
    AlreadyFired,
    /// 这条闹钟没了
    Gone,
}

/// ⭐⭐ **原子地认领一次触发** —— 防重复投递的**唯一**判据。
///
/// ## 为什么是条件 UPDATE 而不是「先读后写」
///
/// ```text
/// 读 last_fired_key  →  判断  →  投递  →  写 last_fired_key
/// ```
///
/// 这四步之间任何一处被打断（进程重启、投递失败要重试、将来真出现两个调度器），
/// 都会变成「同一个点投两次」。而投两次的后果不是多一封通知，是
/// **agent 被叫醒两次、干两遍同样的活**。
///
/// 所以判据收进一条 SQL：`WHERE last_fired_key IS NULL OR last_fired_key < ?`
/// —— 受影响行数为 0 就说明有人抢在前面了。**这是单点判定，不是两步**。
///
/// ## `last_fired_at` 只进不退
///
/// 它记「上一次真响了是何时」。用 `MAX(COALESCE(...), ?)` 而不是直接赋值：
/// 补投一个较早的 occurrence 时不该让「上次何时响过」往回退。
pub fn claim_fire(db: &Db, id: &str, occurrence_at: i64) -> Result<FireClaim, ScheduleError> {
    let now = now_secs();
    db.with(|c| {
        let n = c.execute(
            "UPDATE schedule_alarm SET \
             last_fired_key = ?2, \
             last_fired_at = MAX(COALESCE(last_fired_at, 0), ?3) \
             WHERE id = ?1 \
               AND (last_fired_key IS NULL OR last_fired_key < ?2)",
            params![id, occurrence_at, now],
        )?;
        if n > 0 {
            return Ok(FireClaim::Claimed);
        }
        // 没抢到 —— 分清「已经被处理过」和「这条不存在」
        let exists: Option<i64> = c
            .query_row(
                "SELECT 1 FROM schedule_alarm WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match exists {
            Some(_) => FireClaim::AlreadyFired,
            None => FireClaim::Gone,
        })
    })
    .map_err(ScheduleError::Db)
}

/// once 响完之后自动关（煊 2026-12-08 拍板：「按你的来」）。
///
/// ⚠️ **不承担正确性** —— 过期的点天然不会再触发（repeat 是虚拟的 n 个点，
/// once 是一个点，过期了机制上就不会再响）。这条只为**界面卫生**：
/// 别让三个月前响过的一次性闹钟还亮在列表里。
///
/// ⚠️ 所以它**可以随时砍掉**而不影响任何判据 —— 如果实现中发现它跟
/// `claim_fire` 抢同一行，砍它比加锁划算。
pub fn disable_if_finished_once(db: &Db, id: &str) -> Result<bool, ScheduleError> {
    // ⚠️ 这里刻意**不用** `json_extract(trigger_json, '$.kind')`：
    //    那等于在 SQL 层再放一套 JSON 解析器，跟 Rust 侧的 serde 并存。
    //    两套解析器对同一个字段的判断一旦分歧，就是「库说不该关、代码说该关」这种
    //    查不出来的病。判据：**同一个事实只用一个解析器。**
    //
    //    ⇒ 先读出来在 Rust 侧判。代价是「读-判断-写」三步之间有并发窗口，
    //    但这条本来就**不承担正确性**（只为界面卫生），窗口无害。
    let a = match get(db, id)? {
        Some(a) => a,
        None => return Ok(false),
    };
    if !matches!(a.trigger, Trigger::Once { .. }) || !a.enabled {
        return Ok(false);
    }

    db.with(|c| {
        let n = c.execute(
            "UPDATE schedule_alarm SET enabled = 0 WHERE id = ?1 AND enabled = 1",
            params![id],
        )?;
        Ok(n > 0)
    })
    .map_err(ScheduleError::Db)
}

/// 给界面 / 信里用的「一句话描述」。
///
/// 界面**不该**用它（界面有自己的 i18n，要能切英文）—— 见
/// `Trigger::describe_zh` 的注释。这里 re-export 一个便捷函数只是为了让
/// 工具层（写信）不用再 import 两层。
pub fn describe(a: &Alarm) -> String {
    let builtin = a.trigger.describe_zh();
    if a.is_expired(now_secs()) {
        format!("{builtin}（已过期）")
    } else {
        builtin
    }
}

/// 最小间隔的常量 re-export（工具层的错误文案要用，不该复制一个数）。
pub const MIN_INTERVAL_SECS: i64 = MIN_EVERY_SECS;

/// 给信里用的「到点时间」。
pub fn fmt_time(ts: i64) -> String {
    fmt_epoch_local(ts)
}

// ─────────────────────── 给界面的按天网格 ───────────────────────

/// 一天里最多给界面多少个点。
///
/// 超了就**明说截断**（格子上的 `truncated`），而不是淡淡地少画。
/// 一天 >200 次 = 比分钟还密，那本来就不是闹钟（`MIN_EVERY_SECS` 卡在 60）。
const MAX_POINTS_PER_DAY: usize = 200;

/// 界面要的**一天一个格子**。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleDay {
    /// 本地日 00:00（epoch 秒）。
    pub start_at: i64,
    /// 次日本地 00:00。⚠️ **不是** `start_at + 86400` —— 跳夏令时那天是 23/25 小时。
    pub end_at: i64,
    /// 这一格里的点，按时刻升序。
    pub points: Vec<AlarmPoint>,
    /// ⭐ **每条闹钟在这一格里真响了几次**（`alarmId → 次数`）。
    ///
    /// ## ⚠️ 为什么不给一个 `count: number`（整格合计）
    ///
    /// 我自己第一版就是这么想的，被 t3 跑场景照出来了：他照着 `count` 画，
    /// 界面上每一行的每一格都显示同一个数（`111×`），**因为格子是
    /// 「一条闹钟 × 一天」，而总数挂在「天」上、没有「哪条」这个维度**。
    ///
    /// 编译过、tsc 过、他那 31 条纯函数单测全绿 —— 纯函数级判据看不见这个。
    ///
    /// ## ⚠️ 它跟 `points` **可能不一致**，而且这是设计
    ///
    /// | 情况 | `points` | `counts[id]` |
    /// |---|---|---|
    /// | 正常 | 给全 | == 该 id 在 `points` 里的个数 |
    /// | 整格超过 [`MAX_POINTS_PER_DAY`] | **被截** | **仍是真实次数** |
    ///
    /// ⇒ 界面看到 `points 里该 id 的个数 != counts[id]` 时，**必须降级成
    /// 数字角标**，不能按点画 —— 那会画成「这条一天只响 3 次」，比空白更难发现。
    ///
    /// 稀疏：只含有响的闹钟。某条这天不响 ⇒ 这里没有它（前端 `?? 0`）。
    #[serde(default)]
    pub counts: std::collections::BTreeMap<String, usize>,
    /// 点被 [`MAX_POINTS_PER_DAY`] 截断了（高频闹钟）。
    pub truncated: bool,
}

/// 一个点。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmPoint {
    pub alarm_id: String,
    pub agent_id: String,
    /// 触发时刻（epoch 秒）。
    pub at: i64,
    /// 这条闹钟此刻是否启用 —— 决定画实心还是空心点。
    ///
    /// ⚠️ 禁用的行**照样有点**（只是压暗）：`occurrences` 不看 `enabled`，
    /// 这里也照实算 —— 界面要能让人看到「打开它之后会怎样」。
    pub enabled: bool,
    /// ⭐ **这个点真响过没有**（`alarm.last_fired_key == at`）。
    ///
    /// ## 为什么它必须存在（而不是让界面自己拿 `at < now` 去猜）
    ///
    /// 过去的点有**两件不同的事**，而它们现在长得一样：
    ///
    /// | 情况 | 该画成 | 用户在问什么 |
    /// |---|---|---|
    /// | 响过了 | 实心点 | 「它提醒过我了」 |
    /// | 到了但**没响**（legion 没在跑） | 空心 + 叉 | 「它错过了」 |
    ///
    /// 第二种必须让人看见 —— 「不补偿」是我们拍的板，代价就是会有真错过的点。
    /// 画成跟「响过了」一样 ⇒ 用户以为闹钟从不丢；画成空白 ⇒ 用户以为没设过。
    ///
    /// ⚠️ 判据只能在后端算：`last_fired_key` 是调度器的事实，
    /// 前端拿 `at < now` 只能推出「过去了」，推不出「响了没」。
    pub fired: bool,
}

/// 界面的完整一块。
///
/// ## ⚠️ 它**不含** agent 的显示名 —— 这是有意的，不是漏了
///
/// 分组表头要显示「阿平 5 个」，不能显示 `t2 5 个`（左栏叫阿平、这里叫 t2，
/// 同一个东西两个名字）。但名字**不该由 board 带**，三条：
///
/// 1. **显示名不是闹钟的事实。** 这个结构回答「哪些闹钟、什么时候响」。
///    带上 `agents: {id, name}[]` 等于让闹钟模块替 workbench 回答
///    「有哪些 agent、各叫什么」—— 那是 #354 收回去的权力
///    （`managers.svelte.ts`：「不要在这里再发一次 `listAgents`」）。
/// 2. **昵称可改，board 是快照。** 改完昵称要等下一次刷新才更新，
///    于是多一条「改昵称要通知闹钟面板」的链。
/// 3. **已经有走到头的口子**：前端 `getManagers().agents.list()`，
///    那个 `instance.name` **已经**是 `nickname || id`
///    （见 [`crate::domain::AgentProfile::name`] 的注释）。
///
/// ⇒ 前端拿 `id → name` 做一层映射即可；**映射不到就显示 `id`** ——
///    那正好覆盖「这个 agent 已经被删了，闹钟还指着它」这个真会发生的状态
///    （调度器那边的出站闸会拦下并留痕，所以界面显示 id 是事实，不是 bug）。
///
/// ## ⚠️ 空的泳道不画
///
/// `alarms` 只有库里真有的那些 ⇒ 没有闹钟的 agent 连分组表头都不出现。
/// 这是对的：
///
/// 「这个 agent 有 0 个闹钟」用户不在乎；它只在「我想给阿证建一个」时有用，
/// 而那正是「+」按钮里选 agent 的场景 —— **那个下拉才是 roster 全集**。
/// 别为了「看得到所有 agent」在这里 join roster。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleBoard {
    pub alarms: Vec<Alarm>,
    /// 按本地日切好的格子，升序。
    pub days: Vec<ScheduleDay>,
    /// 读不出来的行 —— 空才是正常的。
    pub skipped: Vec<SkippedRow>,
}

/// 面板的四个范围 —— 定死这几个，不做日/周/月/年四视图（烊 2026-12-08）。
///
/// | 范围 | 区间 | 格数 |
/// |---|---|---|
/// | `this_week` | **本周一 00:00 → 下周一 00:00** | 7 |
/// | `last_week` | 前 7 天 → 今天 | 8 |
/// | `today` | 今天一整天 | 1 |
/// | `next_month` | 今天 → 30 天后 | 31 |
///
/// ⚠️ `this_week` 与 `last_week` **不是同一段时间**（2026-12-09 炫要「本周」时加的）：
/// 前者是自然周，后者是滑动窗口，两者只在**周一整天**重合。
///
/// ⚠️ `last_week` 已经没有界面入口了（面板只剩 this_week / today / next_month），
/// 但 **解析仍然认它** —— agent 工具口与旧客户端还传这个值，删了就是静默坏调用方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BoardRange {
    LastWeek,
    ThisWeek,
    Today,
    NextMonth,
}

impl BoardRange {
    /// 范围 → `[起, 止)` 的本地日边界。
    ///
    /// `None` = 今天的 00:00 在这个时区不存在（极少见）—— 调用方把 `days` 给空。
    pub fn bounds(self, now: i64) -> Option<(i64, i64)> {
        let (today_start, today_end) = crate::domain::schedule::local_day_bounds(now)?;
        Some(match self {
            Self::Today => (today_start, today_end),
            Self::LastWeek => {
                // 往前 7 天：从今天 00:00 开始逐日往前取**前一日**的边界，
                // **不能** 拿 `today_start - 7*86400`（跨 DST 会错一天）。
                let mut from = today_start;
                for _ in 0..7 {
                    let (s, _) = crate::domain::schedule::local_day_bounds(from - 1)?;
                    from = s;
                }
                (from, today_end)
            }
            Self::ThisWeek => {
                // 本周 = 本地**周一 00:00 → 下周一 00:00**，固定 7 格。
                //
                // ⚠️ 跟 `LastWeek` 的区别就是煊 2026-12-09 要改的那一条：
                //
                // | | 起点 | 格数 | 语义 |
                // |---|---|---|---|
                // | `LastWeek` | 今天往前数 7 天 | **8**（含今天） | 「近一周」 |
                // | `ThisWeek` | 本周一 | **7** | 「本周」 |
                //
                // 两者只在周一一整天重合。所以这不是改文案，是另一段时间。
                //
                // ⚠️ 逐日退 / 逐日进，**不能** `± n * 86400`：跨 DST 那天是
                //    23/25 小时，算出来的“周一”会变成周日或周二。
                let back = crate::domain::schedule::days_since_monday(now)?;
                let mut from = today_start;
                for _ in 0..back {
                    let (s, _) = crate::domain::schedule::local_day_bounds(from - 1)?;
                    from = s;
                }
                let mut end = from;
                for _ in 0..7 {
                    let (_, e) = crate::domain::schedule::local_day_bounds(end)?;
                    end = e;
                }
                (from, end)
            }
            Self::NextMonth => {
                let mut end = today_end;
                for _ in 0..30 {
                    let (_, e) = crate::domain::schedule::local_day_bounds(end)?;
                    end = e;
                }
                (today_start, end)
            }
        })
    }
}

/// ⭐ **界面要的整块数据** —— 闹钟 + 按本地日切好的点阵。
///
/// ## 为什么这个函数在 core，不在壳里
///
/// 三个错处只有在 Rust 侧才能拦住，而且**三种都不报错**：
///
/// | 错 | 症状 |
/// |---|---|
/// | 前端自己 `startAt + 86400` | 跳夏令时那天多/少一小时，一年后歪出去一整天 |
/// | 前端自己按 UTC 切日 | UTC+8 看到「今天的闹钟」在昨天那格 |
/// | 前端自己展开 trigger | 跟调度器算出来的不是同一批点（§「看着该响却没响」） |
///
/// ⇒ 份内的算术（[`Alarm::points_on`]）和切日（[`BoardRange::bounds`]）全在这一处，
/// 壳与界面只负责画面。
pub fn board(
    db: &Db,
    agent_id: Option<&str>,
    range: BoardRange,
    now: i64,
) -> Result<ScheduleBoard, ScheduleError> {
    let list = list(db, agent_id)?;
    let mut days: Vec<ScheduleDay> = Vec::new();

    if let Some((from, end)) = range.bounds(now) {
        // 逐日切格：每格用 `local_day_bounds` 求边界，**不拿秒数除**。
        let mut cursor = from;
        while cursor < end {
            let Some((start, day_end)) = crate::domain::schedule::local_day_bounds(cursor) else {
                // 那个本地日的 00:00 不存在 ⇒ 不画这格（比编一个边界诚实）
                cursor += 3600;
                continue;
            };
            if start >= end {
                break;
            }

            let mut points: Vec<AlarmPoint> = Vec::new();
            // ⭐ `counts` 必须在**截断之前**算完 —— 它才是真实次数。
            let mut counts: std::collections::BTreeMap<String, usize> =
                std::collections::BTreeMap::new();
            let mut truncated = false;

            for a in &list.alarms {
                // ⚠️ `points_on` 按**一天**展开，而一天最多 1440 个点
                //    （`MIN_EVERY_SECS` = 60），`MAX_OCCURRENCES` 是 2000 ⇒
                //    **单条闹钟按天查永远不会被它的上限截到**。
                //    所以这里的 `truncated` 实际上只会由下面那道
                //    `MAX_POINTS_PER_DAY`（整格）产生。这条有测试钉着。
                if let Some((pts, cut)) = a.points_on(start) {
                    truncated |= cut;
                    for at in pts {
                        // `points_on` 用的是同一份 `occurrences`，窗口已经夹紧了；
                        // 这里只需把「落在本格」的挑出来（`end` 不含）。
                        if at >= start && at < day_end {
                            *counts.entry(a.id.clone()).or_insert(0) += 1;
                            points.push(AlarmPoint {
                                alarm_id: a.id.clone(),
                                agent_id: a.agent_id.clone(),
                                at,
                                enabled: a.enabled,
                                // ⚠️ 用 `last_fired_key`（**occurrence 时刻**），
                                //    不是 `last_fired_at`（那是「什么时候处理完的」）
                                fired: a.last_fired_key == Some(at),
                            });
                        }
                    }
                }
            }

            points.sort_by_key(|p| p.at);
            if points.len() > MAX_POINTS_PER_DAY {
                points.truncate(MAX_POINTS_PER_DAY);
                truncated = true;
            }

            days.push(ScheduleDay {
                start_at: start,
                end_at: day_end,
                points,
                counts,
                truncated,
            });
            cursor = day_end;
        }
    }

    Ok(ScheduleBoard {
        alarms: list.alarms,
        days,
        skipped: list.skipped,
    })
}

// ─────────────────────── 测试 ───────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::schedule::{TimeOfDay, Weekday};

    fn db() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    fn at(h: u8, m: u8) -> TimeOfDay {
        TimeOfDay::new(h, m).unwrap()
    }

    fn input() -> AlarmInput {
        AlarmInput {
            agent_id: "t2".into(),
            created_by: "user".into(),
            name: "巡检".into(),
            prompt: "看一眼评论区".into(),
            trigger: Trigger::Daily { at: at(9, 0) },
            window_start: None,
            window_end: None,
            enabled: true,
        }
    }

    // ── 迁移 ──

    #[test]
    fn migrate_is_idempotent_and_records_version() {
        let db = db();
        migrate(&db).unwrap();
        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
    }

    // ── create ──

    #[test]
    fn create_defaults_window_start_to_now() {
        let db = db();
        let before = now_secs();
        let a = create(&db, input()).unwrap();
        assert!(
            a.window.start_at >= before && a.window.start_at <= now_secs(),
            "窗口起点缺省 = 创建时刻（不是 0、不是今天零点）"
        );
        assert_eq!(a.window.end_at, None, "缺省永不结束");
        assert_eq!(a.last_fired_at, None);
        assert_eq!(a.last_fired_key, None);
        assert!(a.id.starts_with('s'), "id 前缀 s，跟 todo 的 t 分开");
    }

    #[test]
    fn create_rejects_invalid_input_with_invalid_not_db() {
        let db = db();
        let mut i = input();
        i.name = "".into();
        match create(&db, i) {
            Err(ScheduleError::Invalid(_)) => {}
            other => panic!("空名字该是 Invalid，不是 {other:?}"),
        }

        let mut i = input();
        i.trigger = Trigger::Every {
            every_secs: 30,
            anchor: 0,
        };
        match create(&db, i) {
            Err(ScheduleError::Invalid(msg)) => {
                assert!(msg.contains("1 分钟"), "错误要说清底线：{msg}")
            }
            other => panic!("间隔太细该是 Invalid，不是 {other:?}"),
        }
    }

    #[test]
    fn create_trims_name_but_keeps_prompt_verbatim() {
        let db = db();
        let mut i = input();
        i.name = "  巡检  ".into();
        i.prompt = "  看评论区\n有事先说  ".into();
        let a = create(&db, i).unwrap();
        assert_eq!(a.name, "巡检", "名字去掉首尾空白");
        assert_eq!(
            a.prompt, "  看评论区\n有事先说  ",
            "⚠️ prompt 一个字都不能动 —— 它是指令原文，trim 掉缩进可能改变语义"
        );
    }

    // ── 读 ──

    #[test]
    fn list_returns_all_including_disabled() {
        let db = db();
        let a1 = create(&db, input()).unwrap();
        let mut i = input();
        i.enabled = false;
        i.name = "关着的".into();
        let a2 = create(&db, i).unwrap();

        let all = list(&db, None).unwrap();
        assert_eq!(all.alarms.len(), 2, "界面要看到禁用的那些");
        assert!(all.skipped.is_empty());
        assert!(all.alarms.iter().any(|a| a.id == a1.id && a.enabled));
        assert!(all.alarms.iter().any(|a| a.id == a2.id && !a.enabled));
    }

    #[test]
    fn list_by_agent_filters_to_that_lane() {
        let db = db();
        create(&db, input()).unwrap();
        let mut i = input();
        i.agent_id = "t1".into();
        create(&db, i).unwrap();

        assert_eq!(list(&db, Some("t2")).unwrap().alarms.len(), 1);
        assert_eq!(list(&db, Some("t1")).unwrap().alarms.len(), 1);
        assert_eq!(list(&db, Some("nobody")).unwrap().alarms.len(), 0);
        assert_eq!(list(&db, None).unwrap().alarms.len(), 2);
    }

    #[test]
    fn enabled_alarms_excludes_disabled_and_expired_windows() {
        let db = db();
        let now = now_secs();

        // 开着的
        create(&db, input()).unwrap();
        // 关着的
        let mut i = input();
        i.enabled = false;
        create(&db, i).unwrap();
        // 窗口已经结束的
        let mut i = input();
        i.window_start = Some(now - 1000);
        i.window_end = Some(now - 10);
        create(&db, i).unwrap();
        // 窗口还没开始的（**要含**，它还没到响的时候，但调度器得看得见它）
        let mut i = input();
        i.window_start = Some(now + 10_000);
        create(&db, i).unwrap();

        let got = enabled_alarms(&db, now).unwrap().alarms;
        assert_eq!(got.len(), 2, "禁用的和窗口已过的被排除，未来开始的留着");
    }

    #[test]
    fn broken_trigger_json_is_reported_not_silently_dropped() {
        let db = db();
        let a = create(&db, input()).unwrap();
        // 模拟「手改库 / 跨版本残留」
        db.with(|c| {
            c.execute(
                "UPDATE schedule_alarm SET trigger_json = '{\"kind\":\"nope\"}' WHERE id = ?1",
                params![a.id],
            )?;
            Ok(())
        })
        .unwrap();

        let got = list(&db, None).unwrap();
        assert!(got.alarms.is_empty(), "这条读不出来");
        assert_eq!(got.skipped.len(), 1, "但必须报出来，不能凭空消失");
        assert_eq!(got.skipped[0].id, a.id);
        assert!(!got.skipped[0].error.is_empty(), "要带解析器原文");
    }

    // ── 权限 ──

    #[test]
    fn update_and_delete_only_by_creator_or_user() {
        let db = db();
        let mut i = input();
        i.created_by = "agent:t2".into();
        let a = create(&db, i).unwrap();

        // 别的 agent 改 ⇒ 拒绝，且带上真正的主人
        match update(
            &db,
            &a.id,
            AlarmPatch {
                name: Some("改个名".into()),
                ..Default::default()
            },
            "agent:adai",
        )
        .unwrap()
        {
            WriteOutcome::NotOwner { created_by } => {
                assert_eq!(created_by, "agent:t2", "必须带主人，否则调用方不知道该找谁")
            }
            other => panic!("该被拒：{other:?}"),
        }

        // 自己改 ⇒ 可以
        assert!(matches!(
            update(
                &db,
                &a.id,
                AlarmPatch {
                    name: Some("改个名".into()),
                    ..Default::default()
                },
                "agent:t2"
            )
            .unwrap(),
            WriteOutcome::Ok(_)
        ));

        // 别人删 ⇒ 拒绝
        assert!(matches!(
            delete(&db, &a.id, "agent:adai").unwrap(),
            WriteOutcome::NotOwner { .. }
        ));

        // user 删 ⇒ 可以（用户是这台机器的主人）
        assert!(matches!(
            delete(&db, &a.id, "user").unwrap(),
            WriteOutcome::Ok(_)
        ));
        assert!(get(&db, &a.id).unwrap().is_none(), "物理删干净");
    }

    #[test]
    fn not_found_and_not_owner_are_distinguishable() {
        let db = db();
        assert_eq!(
            delete(&db, "s_nope", "user").unwrap(),
            WriteOutcome::NotFound
        );
    }

    #[test]
    fn may_write_matches_creator_or_user() {
        assert!(may_write("user", "user"));
        assert!(may_write("agent:t2", "user"), "user 能改任何人建的");
        assert!(may_write("agent:t2", "agent:t2"));
        assert!(!may_write("agent:t2", "agent:adai"));
    }

    // ── update ──

    #[test]
    fn update_can_clear_window_end_by_replacing_window() {
        let db = db();
        let mut i = input();
        i.window_start = Some(1000);
        i.window_end = Some(2000);
        let a = create(&db, i).unwrap();

        // 窗口整体替换 ⇒ 能把 end 设回 None（字段级 patch 做不到这件事）
        let out = update(
            &db,
            &a.id,
            AlarmPatch {
                window: Some(Window {
                    start_at: 1000,
                    end_at: None,
                }),
                ..Default::default()
            },
            "user",
        )
        .unwrap();

        match out {
            WriteOutcome::Ok(next) => assert_eq!(next.window.end_at, None),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn update_rejects_invalid_trigger() {
        let db = db();
        let a = create(&db, input()).unwrap();
        let out = update(
            &db,
            &a.id,
            AlarmPatch {
                trigger: Some(Trigger::Weekly {
                    days: vec![],
                    at: at(9, 0),
                }),
                ..Default::default()
            },
            "user",
        );
        assert!(matches!(out, Err(ScheduleError::Invalid(_))));
        // 且没有半截写入
        let back = get(&db, &a.id).unwrap().unwrap();
        assert_eq!(
            back.trigger,
            Trigger::Daily { at: at(9, 0) },
            "校验失败不该留下半截改动"
        );
    }

    #[test]
    fn update_toggles_enabled_without_touching_history() {
        let db = db();
        let a = create(&db, input()).unwrap();
        claim_fire(&db, &a.id, 12345).unwrap();

        let out = update(
            &db,
            &a.id,
            AlarmPatch {
                enabled: Some(false),
                ..Default::default()
            },
            "user",
        )
        .unwrap();

        match out {
            WriteOutcome::Ok(next) => {
                assert!(!next.enabled);
                assert_eq!(next.last_fired_key, Some(12345), "历史不能被开关抹掉");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn update_trigger_does_not_reset_last_fired_key() {
        // ⚠️ 这条盯的是一个很容易犯的错：改规则时顺手把 last_fired_key 清了。
        // 清了之后的后果是「改完规则，同一个还没投的点又会被投一次」。
        let db = db();
        let a = create(&db, input()).unwrap();
        claim_fire(&db, &a.id, 999).unwrap();

        update(
            &db,
            &a.id,
            AlarmPatch {
                trigger: Some(Trigger::Daily { at: at(10, 0) }),
                ..Default::default()
            },
            "user",
        )
        .unwrap();

        let back = get(&db, &a.id).unwrap().unwrap();
        assert_eq!(back.last_fired_key, Some(999));
    }

    // ── claim_fire（防重复投递） ──

    #[test]
    fn claim_fire_is_once_only() {
        let db = db();
        let a = create(&db, input()).unwrap();

        assert_eq!(claim_fire(&db, &a.id, 1000).unwrap(), FireClaim::Claimed);
        assert_eq!(
            claim_fire(&db, &a.id, 1000).unwrap(),
            FireClaim::AlreadyFired,
            "同一个点第二次必须被拒 —— 否则 agent 会被叫醒两遍干两遍活"
        );

        // 更早的点（补投）也该被拒：水位线只往前走
        assert_eq!(
            claim_fire(&db, &a.id, 999).unwrap(),
            FireClaim::AlreadyFired
        );

        // 更晚的点可以
        assert_eq!(claim_fire(&db, &a.id, 2000).unwrap(), FireClaim::Claimed);
    }

    #[test]
    fn claim_fire_on_missing_alarm_is_gone_not_already_fired() {
        let db = db();
        assert_eq!(claim_fire(&db, "s_nope", 1).unwrap(), FireClaim::Gone);
    }

    #[test]
    fn last_fired_at_never_goes_backwards() {
        let db = db();
        let a = create(&db, input()).unwrap();
        claim_fire(&db, &a.id, 1000).unwrap();
        let first = get(&db, &a.id).unwrap().unwrap().last_fired_at.unwrap();
        assert!(first > 0);

        // 补投一个较早的 occurrence（key 更大，所以能抢到）
        claim_fire(&db, &a.id, 2000).unwrap();
        let second = get(&db, &a.id).unwrap().unwrap().last_fired_at.unwrap();
        assert!(
            second >= first,
            "「上次何时响过」不能往回退（补投历史不该把时钟拨回去）"
        );
    }

    #[test]
    fn claim_fire_is_atomic_under_concurrency() {
        // 条件 UPDATE 的意义就在这儿：同一行同一个 key，并发只该有一个 Claimed。
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Db::open(&dir.path().join("legion.db")).unwrap());
        migrate(&db).unwrap();
        let a = create(&db, input()).unwrap();

        let claimed = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let db = Arc::clone(&db);
            let id = a.id.clone();
            let claimed = Arc::clone(&claimed);
            handles.push(std::thread::spawn(move || {
                if matches!(claim_fire(&db, &id, 7777).unwrap(), FireClaim::Claimed) {
                    claimed.fetch_add(1, Ordering::SeqCst);
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(
            claimed.load(Ordering::SeqCst),
            1,
            "8 个并发认领同一个点，只能有一个成功"
        );
    }

    // ── once 自动关 ──

    #[test]
    fn once_is_disabled_after_firing_but_repeat_is_not() {
        let db = db();

        let once = create(
            &db,
            AlarmInput {
                trigger: Trigger::Once {
                    at: now_secs() + 60,
                },
                ..input()
            },
        )
        .unwrap();
        assert!(disable_if_finished_once(&db, &once.id).unwrap());
        assert!(!get(&db, &once.id).unwrap().unwrap().enabled);

        let daily = create(&db, input()).unwrap();
        assert!(
            !disable_if_finished_once(&db, &daily.id).unwrap(),
            "repeat 不该被自动关 —— 它是虚拟的 n 个点，永远还有下一个"
        );
        assert!(get(&db, &daily.id).unwrap().unwrap().enabled);
    }

    #[test]
    fn disable_if_finished_once_is_idempotent() {
        let db = db();
        let once = create(
            &db,
            AlarmInput {
                trigger: Trigger::Once {
                    at: now_secs() + 60,
                },
                ..input()
            },
        )
        .unwrap();
        assert!(disable_if_finished_once(&db, &once.id).unwrap());
        assert!(
            !disable_if_finished_once(&db, &once.id).unwrap(),
            "第二次调用返回 false（已经关过了），不该报错"
        );
    }

    // ── 落库 → 读回 的等价性（这条是仓储层最重要的一条） ──

    #[test]
    fn every_trigger_kind_round_trips_through_the_database() {
        let db = db();
        let triggers = vec![
            Trigger::Once { at: 1_800_000_000 },
            Trigger::Daily { at: at(9, 30) },
            Trigger::Weekly {
                days: vec![Weekday::Mon, Weekday::Wed, Weekday::Fri],
                at: at(7, 5),
            },
            Trigger::Every {
                every_secs: 3600,
                anchor: 1_700_000_000,
            },
        ];

        for t in triggers {
            let want = t.clone();
            let a = create(
                &db,
                AlarmInput {
                    trigger: t,
                    ..input()
                },
            )
            .unwrap();
            let back = get(&db, &a.id).unwrap().unwrap();
            assert_eq!(back.trigger, want, "落库再读回来必须一模一样");
        }
    }

    // ── describe（信里那句话） ──

    #[test]
    fn describe_marks_expired_once_but_not_repeat() {
        let db = db();
        let past = create(
            &db,
            AlarmInput {
                trigger: Trigger::Once {
                    at: now_secs() - 100,
                },
                ..input()
            },
        )
        .unwrap();
        assert!(describe(&past).contains("已过期"));

        let daily = create(&db, input()).unwrap();
        assert!(!describe(&daily).contains("已过期"));
        assert!(describe(&daily).contains("每天 09:00"));
    }

    // ── board（界面要的按天网格）──

    /// 四种范围各切出多少格 —— **这个是界面契约**，改了界面就会缺列或多列。
    #[test]
    fn board_range_gives_the_documented_number_of_days() {
        let db = db();
        create(&db, input()).unwrap();
        let now = now_secs();

        let today = board(&db, None, BoardRange::Today, now).unwrap();
        assert_eq!(today.days.len(), 1, "今天 = 一格");

        let this_week = board(&db, None, BoardRange::ThisWeek, now).unwrap();
        assert_eq!(this_week.days.len(), 7, "本周 = 周一..周日，7 格");

        let week = board(&db, None, BoardRange::LastWeek, now).unwrap();
        assert_eq!(week.days.len(), 8, "近一周 = 前 7 天 + 今天");

        let month = board(&db, None, BoardRange::NextMonth, now).unwrap();
        assert_eq!(month.days.len(), 31, "未来一月 = 今天 + 30 天");
    }

    /// 「本周」= **自然周**：从本地周一 00:00 起到下周一 00:00，且现在落在里面。
    ///
    /// ⚠️ 三条都要：
    /// - 7 格（数不对界面就多/少一列）
    /// - 首格是**周一**（退错一天的话周四会显示成周三，而列都在、看不出错）
    /// - 现在**在窗口里**（不然红线不画，用户看不到自己在哪）
    #[test]
    fn this_week_is_the_calendar_week_containing_now() {
        use crate::domain::schedule::days_since_monday;
        let db = db();
        let now = now_secs();
        let w = board(&db, None, BoardRange::ThisWeek, now).unwrap();

        assert_eq!(w.days.len(), 7, "本周固定 7 格");
        let from = w.days[0].start_at;
        let end = w.days[6].end_at;
        assert_eq!(days_since_monday(from), Some(0), "首格必须是周一");
        assert_eq!(days_since_monday(end), Some(0), "终点必须是下周一 00:00");
        assert!(
            from <= now && now < end,
            "现在（{now}）必须落在本周窗口 [{from}, {end}) 里，否则红线不画"
        );
        for pair in w.days.windows(2) {
            assert_eq!(pair[0].end_at, pair[1].start_at, "格子必须首尾相接");
        }
    }

    /// `ThisWeek` ≠ `LastWeek` —— 这就是煊 2026-12-09 要改的那一条。
    ///
    /// 只在**周一一整天**两者相同。其余六天起点都不同。所以「近一周 → 本周」
    /// 不能只改标签。
    #[test]
    fn this_week_is_a_different_window_than_last_week() {
        use crate::domain::schedule::days_since_monday;
        let db = db();
        let now = now_secs();
        let this_week = board(&db, None, BoardRange::ThisWeek, now).unwrap();
        let last_week = board(&db, None, BoardRange::LastWeek, now).unwrap();

        assert_eq!((this_week.days.len(), last_week.days.len()), (7, 8));
        // 今天不是周一 ⇒ 起点必须不同（周一那天两边重合，是允许的）
        if days_since_monday(now) != Some(0) {
            assert_ne!(
                this_week.days[0].start_at, last_week.days[0].start_at,
                "今天不是周一，两个窗口的起点就不该一样"
            );
        }
    }

    /// 格子必须**首尾相接** —— 中间断一秒，点就会掉进缝里消失。
    #[test]
    fn board_days_are_contiguous() {
        let db = db();
        let b = board(&db, None, BoardRange::NextMonth, now_secs()).unwrap();
        assert!(b.days.len() > 1);
        for w in b.days.windows(2) {
            assert_eq!(
                w[0].end_at, w[1].start_at,
                "前一格的 endAt 必须等于后一格的 startAt（差一秒就会丢点）"
            );
        }
    }

    /// ⭐ 每天 09:00 的闹钟：**每一格都恰好一个点，且落在本地 9 点**。
    ///
    /// ⚠️ 这条是「前端不许自己算日期」的守卫：如果 core 用 UTC 切日，
    /// UTC+8 的机器上会看到点跑进**前一天**那格（本地 9 点 = UTC 1 点）。
    #[test]
    fn board_puts_daily_point_on_the_local_day() {
        let db = db();
        create(&db, input()).unwrap(); // 每天 09:00
        let now = now_secs();

        let b = board(&db, None, BoardRange::NextMonth, now).unwrap();
        let mut days_with_point = 0;
        for d in &b.days {
            for p in &d.points {
                assert!(
                    p.at >= d.start_at && p.at < d.end_at,
                    "点 {} 掉到格子外面了（格 [{}, {})）",
                    p.at,
                    d.start_at,
                    d.end_at
                );
                // 本地 9 点 —— 拿 fmt_epoch_local 反查，比手算时区诚实
                let s = fmt_epoch_local(p.at);
                assert!(s.ends_with("09:00"), "点应该落本地 09:00，实际 {s}");
                days_with_point += 1;
            }
        }
        assert!(
            days_with_point >= 30,
            "一个月里该有三十来个点，只有 {days_with_point} 个"
        );
    }

    /// 禁用的闹钟**照样有点**，只是 `enabled=false`（界面压暗它，不能装作它不存在）。
    ///
    /// ⚠️ 窗口起点显式给到今天 00:00 —— 默认值是**创建时刻**（煊拍的），
    /// 而「今天 09:00」在创建时（09:2x）已经过去了 ⇒ 那条点落在窗口外是**对的**。
    /// 第一版这两条测试就是被这个默许值坑了（断言「今天该有点」而实际该没有）。
    #[test]
    fn board_keeps_points_of_disabled_alarm() {
        let db = db();
        let now = now_secs();
        let (today_start, _) = crate::domain::schedule::local_day_bounds(now).unwrap();
        let mut i = input();
        i.enabled = false;
        i.window_start = Some(today_start);
        create(&db, i).unwrap();

        let b = board(&db, None, BoardRange::Today, now_secs()).unwrap();
        assert_eq!(b.days.len(), 1);
        let all: Vec<_> = b.days.iter().flat_map(|d| d.points.iter()).collect();
        assert_eq!(all.len(), 1, "今天该有一个点");
        assert!(!all[0].enabled, "但要如实标成禁用");
    }

    /// 泳道筛选：只给 t2 挂的，就只出 t2 的格子内容。
    #[test]
    fn board_filters_by_agent_lane() {
        let db = db();
        create(&db, input()).unwrap();
        let mut other = input();
        other.agent_id = "t1".into();
        create(&db, other).unwrap();

        let b = board(&db, Some("t1"), BoardRange::Today, now_secs()).unwrap();
        assert_eq!(b.alarms.len(), 1);
        assert_eq!(b.alarms[0].agent_id, "t1");
        for d in &b.days {
            for p in &d.points {
                assert_eq!(p.agent_id, "t1", "别的泳道的点不该混进来");
            }
        }
    }

    /// 窗口外的天不画点 —— 「12 月 10~12 日每天 9 点」在 12 日之后就没有点了。
    #[test]
    fn board_respects_window() {
        let db = db();
        let now = now_secs();
        let (today_start, _) = crate::domain::schedule::local_day_bounds(now).unwrap();
        let mut i = input();
        // 只到今天为止
        i.window_start = Some(today_start);
        i.window_end = Some(today_start + 3600);
        create(&db, i).unwrap();

        let b = board(&db, None, BoardRange::NextMonth, now_secs()).unwrap();
        let total: usize = b.days.iter().map(|d| d.points.len()).sum();
        assert!(total <= 1, "窗口只覆盖今天头一小时，却画了 {total} 个点");
    }

    /// 高频闹钟（每 15 分钟）一天 96 个点 —— 不该被静默截成几个。
    #[test]
    fn board_keeps_every_quarter_hour_point() {
        let db = db();
        let now = now_secs();
        let (today_start, _) = crate::domain::schedule::local_day_bounds(now).unwrap();
        let mut i = input();
        i.trigger = Trigger::Every {
            every_secs: 900,
            anchor: today_start,
        };
        // 同上：窗口得从头盖住今天，否则只数到「从现在到午夜」那段（58 个）。
        i.window_start = Some(today_start);
        create(&db, i).unwrap();

        let b = board(&db, None, BoardRange::Today, now_secs()).unwrap();
        assert_eq!(b.days.len(), 1);
        assert_eq!(b.days[0].points.len(), 96, "每 15 分钟 = 一天 96 个点");
        assert!(!b.days[0].truncated);
    }

    // ── board 的 counts / fired（2026-12-08，t3 跑场景照出来的）──

    /// ⭐⭐ **`counts` 是按 alarm 拆的，不是整格合计。**
    ///
    /// ## 这条守的是一个真犯过的错
    ///
    /// 我第一版给的是 `count: number`（整格总数），t3 照着画出来一片：
    /// ```text
    /// 每日复盘  111×      ← 一天只响一次
    /// 0.8 发布  111×      ← once，总共响一次
    /// ```
    /// 每一行的每一格都是同一个数，因为总数挂在「天」上、没有「哪条」这个维度。
    ///
    /// ⚠️ 它当时**编译过、tsc 过、31 条纯函数单测全绿** —— 纯函数判据看不见。
    #[test]
    fn board_counts_are_per_alarm_not_per_day() {
        let db = db();
        let now = now_secs();
        let (today_start, _) = crate::domain::schedule::local_day_bounds(now).unwrap();

        // 一条每天一次（09:00），一条每 15 分钟（96 次）
        let mut daily = input();
        daily.name = "每日复盘".into();
        daily.window_start = Some(today_start);
        create(&db, daily).unwrap();

        let mut quarter = input();
        quarter.name = "心跳探针".into();
        quarter.trigger = Trigger::Every {
            every_secs: 900,
            anchor: today_start,
        };
        quarter.window_start = Some(today_start);
        create(&db, quarter).unwrap();

        let b = board(&db, None, BoardRange::Today, now).unwrap();
        assert_eq!(b.days.len(), 1);
        let d = &b.days[0];

        let daily_id = d
            .counts
            .iter()
            .find(|(_, n)| **n == 1)
            .map(|(id, _)| id.clone());
        let quarter_id = d
            .counts
            .iter()
            .find(|(_, n)| **n == 96)
            .map(|(id, _)| id.clone());

        assert!(
            daily_id.is_some(),
            "该有一条一天响 1 次的；实际 counts = {:?}",
            d.counts
        );
        assert!(
            quarter_id.is_some(),
            "该有一条一天响 96 次的；实际 counts = {:?}",
            d.counts
        );
        assert_ne!(
            daily_id, quarter_id,
            "⚠️ 两条闹钟拿到了同一个 count —— 那就是「整格合计」的老毛病又回来了"
        );
    }

    /// `counts[id]` 必须等于 `points` 里该 id 的个数（未截断时）。
    ///
    /// ⚠️ 这条是给**界面**看的判据：它靠「两边不相等 ⇒ 降级成数字角标」来
    /// 避免画出一个看着精确、实际错的刻度条。前提是「相等」这件事真的成立。
    #[test]
    fn board_counts_match_points_when_not_truncated() {
        let db = db();
        let now = now_secs();
        let (today_start, _) = crate::domain::schedule::local_day_bounds(now).unwrap();

        let mut a = input();
        a.trigger = Trigger::Every {
            every_secs: 900,
            anchor: today_start,
        };
        a.window_start = Some(today_start);
        create(&db, a).unwrap();

        let b = board(&db, None, BoardRange::Today, now).unwrap();
        let d = &b.days[0];
        assert!(!d.truncated, "这条不该被截断");

        for (id, n) in &d.counts {
            let actual = d.points.iter().filter(|p| &p.alarm_id == id).count();
            assert_eq!(
                *n, actual,
                "counts[{id}] = {n}，但 points 里有 {actual} 个 —— 界面会因此画错刻度"
            );
        }
    }

    /// 单条闹钟按天展开**撞不到** `MAX_OCCURRENCES` —— 所以截断只来自整格上限。
    ///
    /// 判据：一天最长 1440 分钟，`MIN_EVERY_SECS` = 60 ⇒ 最多 1440 个点 < 2000。
    /// 这条是给 `board()` 里那段注释兜底的：注释声称「`points_on` 的 truncated
    /// 在按天查时永远是 false」，得有人真的验它，否则那段注释是许愿。
    #[test]
    fn one_alarm_per_day_can_never_hit_the_occurrence_cap() {
        let db = db();
        let now = now_secs();
        let (today_start, _) = crate::domain::schedule::local_day_bounds(now).unwrap();

        let mut a = input();
        // 最细的间隔
        a.trigger = Trigger::Every {
            every_secs: crate::domain::schedule::MIN_EVERY_SECS,
            anchor: today_start,
        };
        a.window_start = Some(today_start);
        create(&db, a).unwrap();

        let b = board(&db, None, BoardRange::Today, now).unwrap();
        assert_eq!(b.days.len(), 1);
        // 1440 个点 < 200（MAX_POINTS_PER_DAY）不成立 ⇒ 这里**会被整格截**，
        // 但那是整格上限，不是 `MAX_OCCURRENCES`。
        assert!(
            b.days[0].truncated,
            "每分钟一次（1440 点）该撞上整格上限 200"
        );
        // counts 仍然准 —— 这就是「截断时 counts 才是真实次数」的意义
        let n = b.days[0].counts.values().next().copied().unwrap_or(0);
        assert_eq!(n, 1440, "counts 该是真实次数（1440），不受整格截断影响");
        assert_eq!(
            b.days[0].points.len(),
            200,
            "points 被截到上限，才能暴露「两边不一致」"
        );
    }

    /// ⭐ **`fired` 认得出「响过了」和「到了但没响」** —— 这两件事现在长得一样。
    ///
    /// ## 为什么要它
    ///
    /// 「不补偿」是我们拍的板，代价就是会有**真错过**的点。
    /// 界面把它画成跟「响过了」一样 ⇒ 用户以为闹钟从不丢；
    /// 画成空白 ⇒ 用户以为那天没设过。两种都是在说谎。
    #[test]
    fn board_marks_whether_a_past_point_really_fired() {
        let db = db();
        let now = now_secs();
        let (today_start, _) = crate::domain::schedule::local_day_bounds(now).unwrap();

        // 一条「今天 09:00」的 once，并**模拟它真响过**
        let a = create(
            &db,
            AlarmInput {
                agent_id: "t2".into(),
                created_by: "user".into(),
                name: "响过的".into(),
                prompt: "看一眼".into(),
                trigger: Trigger::Once {
                    at: today_start + 9 * 3600,
                },
                window_start: Some(today_start),
                window_end: None,
                enabled: true,
            },
        )
        .unwrap();
        // 另一条同刻的，但**没响过**
        let never = create(
            &db,
            AlarmInput {
                agent_id: "t2".into(),
                created_by: "user".into(),
                name: "错过".into(),
                prompt: "看一眼".into(),
                trigger: Trigger::Once {
                    at: today_start + 9 * 3600,
                },
                window_start: Some(today_start),
                window_end: None,
                enabled: true,
            },
        )
        .unwrap();

        // 用 `claim_fire` 让它「响过」—— 这是生产里唯一会写 last_fired_key 的路
        let claimed = claim_fire(&db, &a.id, today_start + 9 * 3600).unwrap();
        assert_eq!(claimed, FireClaim::Claimed);

        let b = board(&db, None, BoardRange::Today, now).unwrap();
        let d = &b.days[0];

        let fired_point = d
            .points
            .iter()
            .find(|p| p.alarm_id == a.id)
            .expect("该有点");
        let missed_point = d
            .points
            .iter()
            .find(|p| p.alarm_id == never.id)
            .expect("该有点");

        assert!(fired_point.fired, "这条真响过，fired 该是 true");
        assert!(
            !missed_point.fired,
            "这条到点了但没响，fired 必须是 false —— 否则界面会把它画成「响过了」"
        );
    }

    /// `fired` 认的是 **occurrence 时刻**，不是「处理时刻」。
    ///
    /// ⚠️ 这条守的是 `last_fired_at` 跟 `last_fired_key` 不能混用：
    /// 前者是「什么时候处理完的」（可能比 occurrence 晚几分钟），
    /// 后者才是「哪个点处理过了」。拿前者比 `at` 会永远不相等。
    #[test]
    fn fired_compares_against_the_occurrence_not_the_processing_time() {
        let db = db();
        let now = now_secs();
        let (today_start, _) = crate::domain::schedule::local_day_bounds(now).unwrap();
        let at = today_start + 9 * 3600;

        let a = create(
            &db,
            AlarmInput {
                agent_id: "t2".into(),
                created_by: "user".into(),
                name: "巡检".into(),
                prompt: "看一眼".into(),
                trigger: Trigger::Once { at },
                window_start: Some(today_start),
                window_end: None,
                enabled: true,
            },
        )
        .unwrap();

        // 认领时刻跟 occurrence **错开 7 秒**（生产里它们本来就不相等：
        // 调度器每 5 秒一拍，落在区间里的那一刻才认领）
        claim_fire(&db, &a.id, at).unwrap();

        let b = board(&db, None, BoardRange::Today, now).unwrap();
        let p = b.days[0]
            .points
            .iter()
            .find(|p| p.alarm_id == a.id)
            .unwrap();
        assert!(
            p.fired,
            "认的是 occurrence 时刻（{at}），跟「几点处理的」无关"
        );
    }
}
