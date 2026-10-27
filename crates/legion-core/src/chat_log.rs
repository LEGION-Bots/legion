//! 聊天记录的仓储 —— **SQL 只有这一处**。
//!
//! ## 边界
//!
//! | 谁 | 干什么 |
//! |---|---|
//! | 本模块 | 建表（迁移）+ 全部 SQL |
//! | `crates/legion-ides` | 把 `ides_core::Message` **翻译成** [`ChatMessage`]，再调这里 |
//! | `db` 原语 | 提供 `Db` 实例 + 迁移账本，**不认识 chat** |
//!
//! ## 为什么这块必须存在（不是「有 gnm raw 就够了吗」）
//!
//! `ides-gnm` 的 raw **不能**代替这个：
//!
//! | | gnm raw | chat_log |
//! |---|---|---|
//! | 目标 | **喂提炼**（`render_for_refine` 会剔 System、把工具结果截到 200 字） | **给人看** |
//! | `reasoning` | ❌ **字段都没有** | ✅ 有 |
//! | 粒度 | per-turn + HLC | 逐条消息 |
//!
//! ⚠️ **关键**：raw 里没有 `reasoning`（只有 role / content / tool_calls / tool_call_id）。
//! 从 raw 派生聊天记录 ⇒ **思维链永久丢失**。
//!
//! 但两者**不构成双事实源**，因为**同源**：
//!
//! ```text
//! TurnCtx.own_messages() ──┬─→ gnm raw   （喂提炼，丢 reasoning）
//!                          └─→ chat_log  （给用户看，含 reasoning）
//! ```
//!
//! 同一个输入、同一时刻、两个投影。**不是谁派生谁。**
//!
//! ## ⚠️ 为什么是 `own_messages()` 不是 `messages`
//!
//! `TurnCtx.messages` **含从历史注入的消息**（`messages[1..1+history_len]`）。
//! 拿它落盘 ⇒ 每轮都把「历史 + 本轮」存一份 ⇒ **嵌套重复**，
//! 注入量每轮翻倍（ides-core 实测 5 轮就到 32 条，真实只需 10 条）。
//!
//! ⇒ 调用方必须传 `own_messages()` 的结果。本模块**验不了**这一点
//! （它只看到一串消息），所以这条纪律写在调用点（`legion-ides`）那里。
//!
//! ## schema 版本
//!
//! `v1` 一次建好两张表。将来加字段走 `v2`（`ALTER`），**不跳版**。

use super::db::{Db, DbError};
use super::domain::chat::{
    ChatMessage, ChatRole, ChatTurn, ChatTurnBrief, ChatTurnEnd, ToolCallRecord,
};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

/// 模块名 —— 也是迁移账本的键。
pub const MODULE: &str = "chat";

/// ⚠️ **加迁移就必须改这里** —— 它跟 [`MIGRATIONS`] 的最后一项是同一个数。
pub const SCHEMA_VERSION: i64 = 2;

/// 列表页摘要最多留多少**字符**（不是字节）。
///
/// 判据：列表页只需要「这是哪轮对话」，不需要全文。
/// 50 字大约一行到一行半，够认出来。
pub const BRIEF_PREVIEW_CHARS: usize = 50;

/// 一页默认多少轮。
///
/// Q2 的答案：50 条一页，滚到顶拉上一页。
pub const DEFAULT_PAGE_SIZE: usize = 50;

/// v1：两张表。
///
/// ## 为什么是两张表而不是一张
///
/// 一轮有 1 个「元数据」（什么时候、多久、怎么结束的）+ N 条消息。
/// 塞一张表就得每条消息重复存 elapsed_ms / started_at ⇒ 冗余，
/// 而且改一个元数据要改 N 行。
///
/// ## ⚠️ 外键策略：`ON DELETE CASCADE`
///
/// 跟 todo 那边**相反**（那边是 `SET NULL`，删列表不该删条目）。
/// 判据是**子数据脱离父数据还有没有意义**：
///
/// | 关系 | 脱离父之后 | 策略 |
/// |---|---|---|
/// | todo item 脱离 list | 还是「一件事」 | `SET NULL` |
/// | chat message 脱离 turn | **没意义**（谁说的、什么时候、哪一轮，全不知道） | **`CASCADE`** |
///
/// ## ⚠️ `elapsed_ms` / `end_reason` / `error` 全部可空
///
/// `NULL` = **不知道**，不是 0、不是「正常」。
/// 见 [`super::domain::chat`] 的模块文档「`Option` 和零值不是一回事」。
const V1: &str = "
CREATE TABLE IF NOT EXISTS chat_turn (
    -- ⭐ 全局单调序号：翻页和排序都靠它。
    --    为什么不用 started_at 排：同一毫秒可能来两轮，排序就不稳了。
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    id          TEXT    NOT NULL UNIQUE,
    agent_id    TEXT    NOT NULL,
    started_at  TEXT    NOT NULL,
    elapsed_ms  INTEGER,
    end_reason  TEXT,
    error       TEXT
);

-- 主查询：某个 agent 的历史，新的在前，游标翻页
CREATE INDEX IF NOT EXISTS idx_chat_turn_agent_seq
    ON chat_turn(agent_id, seq DESC);

CREATE TABLE IF NOT EXISTS chat_message (
    turn_seq     INTEGER NOT NULL REFERENCES chat_turn(seq) ON DELETE CASCADE,
    -- 轮内顺序，从 0 开始
    seq          INTEGER NOT NULL,
    role         TEXT    NOT NULL,
    content      TEXT    NOT NULL,
    -- JSON 数组；NULL = 纯文本消息（99% 走这条）
    -- ⚠️ 图片在 parts 里，content 只是文本视图。只存 content = 图片永久丢失。
    parts        TEXT,
    reasoning    TEXT,
    -- JSON 数组；NULL = 没调工具
    tool_calls   TEXT,
    tool_call_id TEXT,
    PRIMARY KEY (turn_seq, seq)
);
";

/// v2：工具调用流水（**审计日志**，不是聊天记录的一部分）。
///
/// ## 为什么单独一张表（不塞进 `chat_message.tool_calls`）
///
/// `chat_message.tool_calls` 是**模型的请求**（JSON 数组，模型视角）。
/// 它**没有** `ok` / `elapsed_ms` —— 那两个值只在事件流里
/// （`ToolComplete`），而 `TurnEnd` hook 拿到的 `TurnCtx` **根本没有工具信息**。
///
/// ⇒ 审计的正确数据源是**事件流**，不是 TurnEnd 快照。
///
/// | | `chat_message.tool_calls` | `chat_tool_call` |
/// |---|---|---|
/// | 来源 | `TurnCtx.own_messages()` | `ToolStart` + `ToolComplete` 事件 |
/// | 时机 | TurnEnd（一次性） | **实时**（工具一跑完就写） |
/// | 有 `ok` / 耗时 | ❌ | ✅ |
/// | 轮次崩了 | **整轮丢** | **还在** |
/// | 用途 | 回放上下文 / 渲染 | **审计**（agent 干过什么） |
///
/// ⚠️ `name` / `arguments` 两边都有 —— 这是**有意的冗余**，
/// 但它们**同一个写入语义、不能两处独立改**：
/// 一个是「模型说要调什么」，一个是「实际调了什么」。
///
/// ## ⚠️ 为什么用 `(agent_id, turn_id, call_id)` 而不是外键 `turn_seq`
///
/// 工具事件在**轮次中间**到达，而 `chat_turn.seq` 要 TurnEnd 才生成 ——
/// 那时候还不存在，没法当外键。
///
/// **这反而是好事**：轮次崩了/被中断，工具记录**照样在**，
/// 而那正是审计最需要看的场景（"它挂之前干了什么"）。
///
/// ## ⚠️ `ok` 三态，不是两态
///
/// | `ok` | 含义 |
/// |---|---|
/// | `NULL` | 请求了，**但没收到结果**（崩了 / 被中断 / 还在跑） |
/// | `0` | 跑了，**失败** |
/// | `1` | 跑了，成功 |
///
/// 把 `NULL` 和 `0` 混起来就分不清「失败了」和「不知道」——
/// 而这俩对审计的意义完全相反。
///
/// ## ⚠️ `arguments` 存原始 JSON，不解析
///
/// 判据同 `chat_message`：**解析是不可逆的加工**。
/// 代价是「操作了哪个文件」要自己写 `json_extract(arguments, '$.path')`，
/// 而且**每个工具的参数形状不一样**（`read` 是 path、`bash` 是 cmd）。
///
/// ⭐ 接受这个代价：event log 是**给技术人看的诚实记录**，不是人类友好视图。
/// 不做「统一目标字段」——那会给每个工具加一层必填约定，改动面大得多。
const V2: &str = "
CREATE TABLE IF NOT EXISTS chat_tool_call (
    -- ⚠️ 没有外键到 chat_turn：工具事件在轮次**中间**到，那时 turn 还没写。
    --    主键三元组就是这个约束的替代品。
    agent_id    TEXT    NOT NULL,
    turn_id     TEXT    NOT NULL,
    call_id     TEXT    NOT NULL,
    -- 第几次迭代（事件给的，1-based）
    iter        INTEGER NOT NULL,
    name        TEXT    NOT NULL,
    -- 原始 JSON 参数（不解析、不美化、不截断）
    arguments   TEXT    NOT NULL,
    -- ⚠️ NULL = 没收到 ToolComplete（不是失败，是不知道）三态见模块文档
    ok          INTEGER,
    elapsed_ms  INTEGER,
    -- 短原因：超时 / 被中断 / 未知工具 ……
    detail      TEXT,
    -- 结果多大（全文在 chat_message 里，这里只存大小给审计扫一眼）
    result_size INTEGER,
    -- ⚠️ sink 落盘时补记 —— 事件本身**没有**时间戳。
    --    sink 是唯一知道「现在」的地方，所以这不算第二份事实源。
    started_at  TEXT    NOT NULL,
    PRIMARY KEY (agent_id, turn_id, call_id)
);

-- 审计主查询①：某个 agent 按工具统计
CREATE INDEX IF NOT EXISTS idx_chat_tool_agent_name
    ON chat_tool_call(agent_id, name);

-- 审计主查询②：某段时间干了什么 / 失败清单
CREATE INDEX IF NOT EXISTS idx_chat_tool_agent_time
    ON chat_tool_call(agent_id, started_at DESC);
";

const MIGRATIONS: &[(i64, &str)] = &[(1, V1), (2, V2)];

/// 建表（幂等，每次启动都可以无条件调）。
pub fn migrate(db: &Db) -> Result<(), DbError> {
    for (version, sql) in MIGRATIONS {
        db.migrate(MODULE, *version, sql)?;
    }
    Ok(())
}

// ───────────────────────── 读 ─────────────────────────

/// 一轮的元数据部分（消息单独读）。
fn row_to_turn_head(r: &Row) -> rusqlite::Result<TurnHead> {
    let end_reason: Option<String> = r.get("end_reason")?;
    Ok(TurnHead {
        seq: r.get("seq")?,
        id: r.get("id")?,
        agent_id: r.get("agent_id")?,
        started_at: r.get("started_at")?,
        elapsed_ms: r.get("elapsed_ms")?,
        end_reason: end_reason.as_deref().and_then(ChatTurnEnd::parse),
        error: r.get("error")?,
    })
}

struct TurnHead {
    seq: i64,
    id: String,
    agent_id: String,
    started_at: String,
    elapsed_ms: Option<i64>,
    end_reason: Option<ChatTurnEnd>,
    error: Option<String>,
}

/// 库里的 JSON 列解析失败 —— 报错不吞（吞掉就是把「存坏了」伪装成「没这个数据」）。
fn json_err(col: &str, detail: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{col} 不是合法 JSON：{detail}"),
        )),
    )
}

fn row_to_message(r: &Row) -> rusqlite::Result<ChatMessage> {
    let role: String = r.get("role")?;
    let parts: Option<String> = r.get("parts")?;
    let reasoning: Option<String> = r.get("reasoning")?;
    let tool_calls: Option<String> = r.get("tool_calls")?;
    let tool_call_id: Option<String> = r.get("tool_call_id")?;

    Ok(ChatMessage {
        // ⚠️ 库里的 role 认不出来 ⇒ 报错，不猜。
        role: ChatRole::parse(&role).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("库里有不认识的角色：{role:?}"),
                )),
            )
        })?,
        content: r.get("content")?,
        // ⚠️ 解析失败**报错不吞** —— 静默变成空 vec 等于把「带图」伪装成「纯文本」
        parts: match parts {
            Some(json) => {
                serde_json::from_str(&json).map_err(|e| json_err("parts", &e.to_string()))?
            }
            None => Vec::new(),
        },
        reasoning,
        tool_calls: match tool_calls {
            // ⚠️ 解析失败**报错不吞**：工具参数是排查依据，静默变成空 vec
            //    等于把「查不了」伪装成「没调工具」。
            Some(json) => serde_json::from_str(&json).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Text,
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("tool_calls 不是合法 JSON：{e}"),
                    )),
                )
            })?,
            None => Vec::new(),
        },
        tool_call_id,
    })
}

/// 读一轮完整对话（含全部消息）。查无此轮 ⇒ `None`。
pub fn get_turn(db: &Db, id: &str) -> Result<Option<ChatTurn>, DbError> {
    db.with(|conn| {
        let head = conn
            .query_row(
                "SELECT seq, id, agent_id, started_at, elapsed_ms, end_reason, error
                 FROM chat_turn WHERE id = ?1",
                [id],
                row_to_turn_head,
            )
            .optional()?;

        let Some(head) = head else { return Ok(None) };

        let mut stmt = conn.prepare(
            "SELECT role, content, parts, reasoning, tool_calls, tool_call_id
             FROM chat_message WHERE turn_seq = ?1 ORDER BY seq ASC",
        )?;
        let messages = stmt
            .query_map([head.seq], row_to_message)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(Some(ChatTurn {
            id: head.id,
            agent_id: head.agent_id,
            started_at: head.started_at,
            elapsed_ms: head.elapsed_ms,
            end_reason: head.end_reason,
            error: head.error,
            messages,
        }))
    })
}

/// 列某个 agent 的历史（**新的在前**），游标翻页。
///
/// # 参数
///
/// - `before_seq`：`None` = 第一页（最新）；`Some(seq)` = 取比它更早的
/// - `limit`：`None` 用 [`DEFAULT_PAGE_SIZE`]；传 0 也按默认算（防呆）
///
/// # 为什么用 `seq` 游标而不是 OFFSET
///
/// OFFSET 在「翻页期间新来一轮」时会**重复/漏**条目。
/// `seq` 游标只看「比这个小的」，天然稳定。
pub fn list_turns(
    db: &Db,
    agent_id: &str,
    before_seq: Option<i64>,
    limit: Option<usize>,
) -> Result<Vec<ChatTurnBrief>, DbError> {
    let limit = limit.filter(|n| *n > 0).unwrap_or(DEFAULT_PAGE_SIZE);

    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT t.seq, t.id, t.agent_id, t.started_at, t.elapsed_ms, t.end_reason,
                    -- ⭐ 摘要**读的时候**才截（写的时候存全文）
                    (SELECT content FROM chat_message m
                      WHERE m.turn_seq = t.seq AND m.role = 'user'
                      ORDER BY m.seq ASC LIMIT 1) AS first_user,
                    (SELECT COUNT(*) FROM chat_message m WHERE m.turn_seq = t.seq) AS msg_count
             FROM chat_turn t
             WHERE t.agent_id = ?1 AND (?2 IS NULL OR t.seq < ?2)
             ORDER BY t.seq DESC
             LIMIT ?3",
        )?;

        let rows = stmt
            .query_map(params![agent_id, before_seq, limit as i64], |r| {
                let first_user: Option<String> = r.get("first_user")?;
                Ok(ChatTurnBrief {
                    id: r.get("id")?,
                    cursor: r.get("seq")?,
                    agent_id: r.get("agent_id")?,
                    started_at: r.get("started_at")?,
                    elapsed_ms: r.get("elapsed_ms")?,
                    end_reason: r
                        .get::<_, Option<String>>("end_reason")?
                        .as_deref()
                        .and_then(ChatTurnEnd::parse),
                    preview: truncate_chars(
                        first_user.as_deref().unwrap_or(""),
                        BRIEF_PREVIEW_CHARS,
                    ),
                    message_count: r.get::<_, i64>("msg_count")? as usize,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(rows)
    })
}

/// 某个 agent 有多少轮（给「共 N 条」用）。
pub fn count_turns(db: &Db, agent_id: &str) -> Result<usize, DbError> {
    db.with(|conn| {
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM chat_turn WHERE agent_id = ?1",
            [agent_id],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    })
}

/// 按**字符**截断（不是字节 —— 中文字符 3 字节，按字节切会把字劈开）。
fn truncate_chars(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

// ───────────────────────── 写 ─────────────────────────

/// 追加一轮对话。
///
/// # 幂等
///
/// 同一个 `turn.id` 已经存在 ⇒ **什么都不做**，返回已有的 `seq`。
/// 理由：`TurnEnd` hook 每轮跑一次，理论上不会重；但重试/重启不该产生两条。
///
/// # 原子性
///
/// 1 个 turn + N 条消息在**同一个事务**里 —— 中途失败不会留下「有轮没消息」的空壳。
///
/// # 返回值
///
/// `chat_turn.seq`（全局单调号），调用方用它当翻页游标。
///
/// # ⚠️ 调用方注意
///
/// 传进来的 `turn.messages` **必须是 `own_messages()`**（不含注入的历史），
/// 否则会嵌套重复。见模块文档。
pub fn append_turn(db: &Db, turn: &ChatTurn) -> Result<i64, DbError> {
    db.with(|conn| {
        // 已存过 ⇒ 幂等返回（不覆盖：turn 是既成事实，不该被后来的写改动）
        if let Some(existing) = conn
            .query_row("SELECT seq FROM chat_turn WHERE id = ?1", [&turn.id], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
        {
            return Ok(existing);
        }

        let tx = conn.unchecked_transaction()?;

        tx.execute(
            "INSERT INTO chat_turn (id, agent_id, started_at, elapsed_ms, end_reason, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                turn.id,
                turn.agent_id,
                turn.started_at,
                turn.elapsed_ms,
                turn.end_reason.map(|e| e.as_str()),
                turn.error,
            ],
        )?;

        let turn_seq = tx.last_insert_rowid();

        {
            let mut stmt = tx.prepare(
                "INSERT INTO chat_message
                     (turn_seq, seq, role, content, parts, reasoning, tool_calls, tool_call_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for (i, m) in turn.messages.iter().enumerate() {
                // 空 vec 存 NULL（省空间，且读回来语义一样）
                let parts = to_json_or_null(&m.parts)?;
                let tool_calls = to_json_or_null(&m.tool_calls)?;
                stmt.execute(params![
                    turn_seq,
                    i as i64,
                    m.role.as_str(),
                    m.content,
                    parts,
                    m.reasoning,
                    tool_calls,
                    m.tool_call_id,
                ])?;
            }
        }

        tx.commit()?;
        Ok(turn_seq)
    })
}

/// 序列化成 JSON 列；空集合存 `NULL`（省空间，读回来语义一样）。
fn to_json_or_null<T: serde::Serialize>(v: &[T]) -> Result<Option<String>, DbError> {
    if v.is_empty() {
        return Ok(None);
    }
    serde_json::to_string(v)
        .map(Some)
        .map_err(|e| DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(e))))
}

// ─────────────── 工具调用流水（审计） ───────────────

/// 记一次工具**开始执行**（`ok` 留 `NULL`）。
///
/// # ⚠️ 为什么是「开始」就写，不是「等结果一起写」
///
/// 如果只等到 `ToolComplete` 才写，那**崩掉/被强杀的那次调用永远没有记录** ——
/// 而那恰恰是审计最需要看的：「它挂之前干了什么」。
///
/// 代价：成功的调用会写两次（INSERT + UPDATE），比一次写完慢一点。
/// 判据：**宁可多写一次，不可漏掉崩的那次。**
///
/// # 幂等
///
/// 同一个 `(agent_id, turn_id, call_id)` 重复 start ⇒ `INSERT OR IGNORE`，
/// **不覆盖已有记录**（既成事实不该被后来的写改动）。
pub fn record_tool_start(db: &Db, rec: &ToolCallRecord) -> Result<(), DbError> {
    db.with(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO chat_tool_call
                 (agent_id, turn_id, call_id, iter, name, arguments, ok, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7)",
            params![
                rec.agent_id,
                rec.turn_id,
                rec.call_id,
                rec.iter,
                rec.name,
                rec.arguments,
                rec.started_at,
            ],
        )?;
        Ok(())
    })
}

/// 记一次工具**执行结果**（填 `ok` / 耗时 / 明细）。
///
/// # 返回值
///
/// `true` = 更新到了一行；`false` = **没有对应的 start 记录**。
///
/// ⚠️ `false` 不该被静默吞掉 —— 那说明 start 那次写入失败了（库坏了？），
/// 调用方应当记一条日志。这里**不抛错**，因为丢一条审计不该让整轮出错。
/// 一次工具调用的**结果**（喂给 [`record_tool_complete`]）。
///
/// ⚠️ 收成结构体不是为了好看 —— 8 个位置参数太容易传错。
/// `agent_id` / `turn_id` / `call_id` 三个邻参都是 `&str`，
/// **传反了编译不报错、数据静默写错行**（clippy 的 `too_many_arguments` 也是这个意思）。
#[derive(Debug, Clone)]
pub struct ToolCallOutcome<'a> {
    pub agent_id: &'a str,
    pub turn_id: &'a str,
    pub call_id: &'a str,
    pub ok: bool,
    pub elapsed_ms: i64,
    pub detail: &'a str,
    pub result_size: i64,
}

pub fn record_tool_complete(db: &Db, out: &ToolCallOutcome) -> Result<bool, DbError> {
    db.with(|conn| {
        let n = conn.execute(
            "UPDATE chat_tool_call
                SET ok = ?4, elapsed_ms = ?5, detail = ?6, result_size = ?7
              WHERE agent_id = ?1 AND turn_id = ?2 AND call_id = ?3",
            params![
                out.agent_id,
                out.turn_id,
                out.call_id,
                out.ok,
                out.elapsed_ms,
                out.detail,
                out.result_size
            ],
        )?;
        Ok(n > 0)
    })
}

/// 列某个 agent 的工具调用流水（**新的在前**）。
///
/// # 参数
///
/// - `name`：只看某个工具（`None` = 全部）
/// - `only_failed`：只看失败 / 没结果的
/// - `limit`：`None` 用 [`DEFAULT_PAGE_SIZE`]
///
/// # ⚠️ `only_failed` 的语义
///
/// 包括 **`ok IS NULL`**（请求了没结果）—— 从审计角度那也是「不正常」，
/// 和 `ok = 0` 一样需要被看见。
pub fn list_tool_calls(
    db: &Db,
    agent_id: &str,
    name: Option<&str>,
    only_failed: bool,
    limit: Option<usize>,
) -> Result<Vec<ToolCallRecord>, DbError> {
    let limit = limit.filter(|n| *n > 0).unwrap_or(DEFAULT_PAGE_SIZE);

    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT agent_id, turn_id, call_id, iter, name, arguments,
                    ok, elapsed_ms, detail, result_size, started_at
               FROM chat_tool_call
              WHERE agent_id = ?1
                AND (?2 IS NULL OR name = ?2)
                AND (?3 = 0 OR ok IS NULL OR ok = 0)
              ORDER BY started_at DESC, turn_id DESC, iter DESC
              LIMIT ?4",
        )?;

        let rows = stmt
            .query_map(
                params![agent_id, name, only_failed as i64, limit as i64],
                |r| {
                    let ok: Option<i64> = r.get("ok")?;
                    Ok(ToolCallRecord {
                        agent_id: r.get("agent_id")?,
                        turn_id: r.get("turn_id")?,
                        call_id: r.get("call_id")?,
                        iter: r.get::<_, i64>("iter")? as u32,
                        name: r.get("name")?,
                        arguments: r.get("arguments")?,
                        // ⚠️ 三态：NULL 保持 None，不是 false
                        ok: ok.map(|v| v != 0),
                        elapsed_ms: r.get("elapsed_ms")?,
                        detail: r.get("detail")?,
                        result_size: r.get("result_size")?,
                        started_at: r.get("started_at")?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// 按工具分组统计（审计最常看的那张表）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolStat {
    pub name: String,
    /// 一共调用多少次
    pub calls: i64,
    /// 成功几次
    pub ok: i64,
    /// 失败几次（`ok = 0`）
    pub failed: i64,
    /// **没有结果**几次（`ok IS NULL` —— 崩了/被中断）
    pub unknown: i64,
    /// 平均耗时（只算有结果的）
    pub avg_ms: Option<i64>,
}

/// 某个 agent 按工具分组统计。
pub fn tool_stats(db: &Db, agent_id: &str) -> Result<Vec<ToolStat>, DbError> {
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT name,
                    COUNT(*)                              AS calls,
                    SUM(CASE WHEN ok = 1 THEN 1 ELSE 0 END) AS ok,
                    SUM(CASE WHEN ok = 0 THEN 1 ELSE 0 END) AS failed,
                    SUM(CASE WHEN ok IS NULL THEN 1 ELSE 0 END) AS unknown,
                    CAST(AVG(elapsed_ms) AS INTEGER)      AS avg_ms
               FROM chat_tool_call
              WHERE agent_id = ?1
              GROUP BY name
              ORDER BY calls DESC, name ASC",
        )?;
        let rows = stmt
            .query_map([agent_id], |r| {
                Ok(ToolStat {
                    name: r.get("name")?,
                    calls: r.get("calls")?,
                    ok: r.get("ok")?,
                    failed: r.get("failed")?,
                    unknown: r.get("unknown")?,
                    avg_ms: r.get("avg_ms")?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// 删掉某个 agent 的全部聊天记录，返回删掉的轮数。
///
/// ⚠️ **这是用户的动作，不是卸载/自动清理的副作用**（AGENTS.md：
/// 用户数据是用户资产）。目前没有任何地方自动调它。
pub fn delete_agent_history(db: &Db, agent_id: &str) -> Result<usize, DbError> {
    db.with(|conn| {
        // ⚠️ 工具流水**没有外键**（工具事件在轮次中间到，那时 turn 还不存在），
        //    所以 CASCADE 不会帮我们删，必须显式删。**顺序不能反**：
        //    先删流水再删轮次（虽然没外键，但先删子数据更符合直觉，
        //    也让「删一半崩了」停在「多留数据」而不是「多删数据」）。
        conn.execute("DELETE FROM chat_tool_call WHERE agent_id = ?1", [agent_id])?;
        // 消息靠 CASCADE 跟着走（外键已 ON）
        let turns = conn.execute("DELETE FROM chat_turn WHERE agent_id = ?1", [agent_id])?;
        // 返回轮数（工具条数不混进返回值 —— 调用方问的是「删了几轮」）
        Ok(turns)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::chat::{ChatMessage, ChatRole, ChatToolCall};

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        // ⚠️ 内存库也有 foreign_keys 吗？`Db::tune` 统一设了 ON。
        //    这里断言一下：CASCADE 靠它，关着的话删 turn 会留孤儿消息。
        db.with(|c| {
            let on: i64 = c.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
            assert_eq!(on, 1, "外键必须是开的，否则 CASCADE 不生效");
            Ok(())
        })
        .unwrap();
        db
    }

    fn msg(role: ChatRole, content: &str) -> ChatMessage {
        ChatMessage {
            role,
            content: content.into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![],
            tool_call_id: None,
        }
    }

    fn turn(id: &str, agent: &str, started: &str) -> ChatTurn {
        ChatTurn {
            id: id.into(),
            agent_id: agent.into(),
            started_at: started.into(),
            elapsed_ms: Some(1000),
            end_reason: None,
            error: None,
            messages: vec![
                msg(ChatRole::User, "你好"),
                msg(ChatRole::Assistant, "你好呀"),
            ],
        }
    }

    #[test]
    fn migrate_is_idempotent() {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        migrate(&db).unwrap();
        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn append_and_read_back() {
        let db = fresh();
        let mut t = turn("t1#1", "t1", "2026-10-27T12:00:00Z");
        // 带 thinking + 工具调用的一轮（验字段不被吞）
        t.messages = vec![
            msg(ChatRole::User, "读一下 a.rs"),
            ChatMessage {
                role: ChatRole::Assistant,
                content: "我看看".into(),
                parts: vec![],
                reasoning: Some("需要先读文件".into()),
                tool_calls: vec![ChatToolCall {
                    id: "c1".into(),
                    name: "read".into(),
                    arguments: r#"{"path":"a.rs"}"#.into(),
                }],
                tool_call_id: None,
            },
            ChatMessage {
                role: ChatRole::Tool,
                content: "fn main() {}".into(),
                parts: vec![],
                reasoning: None,
                tool_calls: vec![],
                tool_call_id: Some("c1".into()),
            },
            ChatMessage {
                role: ChatRole::Assistant,
                content: "看完了".into(),
                parts: vec![],
                reasoning: None,
                tool_calls: vec![],
                tool_call_id: None,
            },
        ];

        append_turn(&db, &t).unwrap();
        let got = get_turn(&db, "t1#1").unwrap().expect("应该读得到");

        assert_eq!(
            got, t,
            "roundtrip 必须完全一致（含 reasoning / tool_calls）"
        );
        assert_eq!(got.iter_count(), 2, "2 条 assistant = 2 个 iter");
        assert_eq!(got.first_user_input(), Some("读一下 a.rs"));
    }

    #[test]
    fn append_is_idempotent_and_does_not_overwrite() {
        let db = fresh();
        let t = turn("t1#1", "t1", "2026-10-27T12:00:00Z");
        let seq1 = append_turn(&db, &t).unwrap();

        // 同一 id 再写一次，但内容不同 —— 不该覆盖既有事实
        let mut changed = t.clone();
        changed.messages = vec![msg(ChatRole::User, "完全不同的话")];
        let seq2 = append_turn(&db, &changed).unwrap();

        assert_eq!(seq1, seq2, "同一 id 返回同一个 seq");
        assert_eq!(count_turns(&db, "t1").unwrap(), 1, "不能变成两轮");

        let got = get_turn(&db, "t1#1").unwrap().unwrap();
        assert_eq!(
            got.first_user_input(),
            Some("你好"),
            "既成事实不该被后来的写改掉"
        );
    }

    #[test]
    fn none_is_preserved_not_turned_into_zero() {
        let db = fresh();
        let mut t = turn("t1#1", "t1", "2026-10-27T12:00:00Z");
        t.elapsed_ms = None; // 没测到
        t.end_reason = None; // 正常结束
        append_turn(&db, &t).unwrap();

        let got = get_turn(&db, "t1#1").unwrap().unwrap();
        assert_eq!(got.elapsed_ms, None, "没测到 ≠ 0 毫秒");
        assert_eq!(got.end_reason, None, "正常结束 = 没有异常原因");
    }

    #[test]
    fn end_reason_roundtrip() {
        let db = fresh();
        for (i, reason) in [
            ChatTurnEnd::Aborted,
            ChatTurnEnd::MaxIterations,
            ChatTurnEnd::Failed,
        ]
        .into_iter()
        .enumerate()
        {
            let mut t = turn(&format!("t1#{i}"), "t1", "2026-10-27T12:00:00Z");
            t.end_reason = Some(reason);
            append_turn(&db, &t).unwrap();
            assert_eq!(
                get_turn(&db, &format!("t1#{i}"))
                    .unwrap()
                    .unwrap()
                    .end_reason,
                Some(reason)
            );
        }
    }

    #[test]
    fn list_is_newest_first_and_pages_by_cursor() {
        let db = fresh();
        for i in 0..5 {
            append_turn(&db, &turn(&format!("t1#{i}"), "t1", "2026-10-27T12:00:00Z")).unwrap();
        }

        // 第一页：2 条，新的在前
        let p1 = list_turns(&db, "t1", None, Some(2)).unwrap();
        assert_eq!(p1.len(), 2);
        assert_eq!(p1[0].id, "t1#4");
        assert_eq!(p1[1].id, "t1#3");

        // 第二页：游标用**第一页最后一条返回的 cursor**（模拟客户端真实用法，
        // 不硬编码 —— 硬编码的话测的是我的算术，不是 API）
        let p2 = list_turns(&db, "t1", Some(p1[1].cursor), Some(2)).unwrap();
        assert_eq!(p2.len(), 2);
        assert_eq!(p2[0].id, "t1#2");
        assert_eq!(p2[1].id, "t1#1");

        // 第三页：只剩 1 条
        let p3 = list_turns(&db, "t1", Some(p2[1].cursor), Some(2)).unwrap();
        assert_eq!(p3.len(), 1);
        assert_eq!(p3[0].id, "t1#0");

        // 翻完了 ⇒ 空
        assert!(list_turns(&db, "t1", Some(p3[0].cursor), Some(2))
            .unwrap()
            .is_empty());

        // 三页拼起来必须**不重不漏** —— 这才是翻页真正要保证的
        let all: Vec<String> = p1
            .iter()
            .chain(&p2)
            .chain(&p3)
            .map(|b| b.id.clone())
            .collect();
        assert_eq!(all, vec!["t1#4", "t1#3", "t1#2", "t1#1", "t1#0"]);

        assert_eq!(count_turns(&db, "t1").unwrap(), 5);
    }

    #[test]
    fn list_is_scoped_to_agent() {
        let db = fresh();
        append_turn(&db, &turn("t1#1", "t1", "2026-10-27T12:00:00Z")).unwrap();
        append_turn(&db, &turn("t2#1", "t2", "2026-10-27T12:00:00Z")).unwrap();

        assert_eq!(list_turns(&db, "t1", None, None).unwrap().len(), 1);
        assert_eq!(list_turns(&db, "t2", None, None).unwrap().len(), 1);
        assert_eq!(list_turns(&db, "t3", None, None).unwrap().len(), 0);
    }

    #[test]
    fn preview_truncates_by_chars_not_bytes() {
        let db = fresh();
        let long: String = "中".repeat(200);
        let mut t = turn("t1#1", "t1", "2026-10-27T12:00:00Z");
        t.messages = vec![msg(ChatRole::User, &long)];
        append_turn(&db, &t).unwrap();

        let brief = &list_turns(&db, "t1", None, None).unwrap()[0];
        assert_eq!(
            brief.preview.chars().count(),
            BRIEF_PREVIEW_CHARS + 1,
            "50 字 + 一个省略号（按字符切，不能把中文劈成半个）"
        );
        assert!(brief.preview.ends_with('…'));
        assert_eq!(brief.message_count, 1);
    }

    #[test]
    fn delete_cascades_to_messages() {
        let db = fresh();
        append_turn(&db, &turn("t1#1", "t1", "2026-10-27T12:00:00Z")).unwrap();

        let n = delete_agent_history(&db, "t1").unwrap();
        assert_eq!(n, 1);

        // 消息必须跟着走，不能留孤儿
        let orphans: i64 = db
            .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM chat_message", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(orphans, 0, "turn 删了，消息必须跟着删（CASCADE）");
        assert!(get_turn(&db, "t1#1").unwrap().is_none());
    }

    #[test]
    fn unknown_role_in_db_is_an_error_not_a_guess() {
        let db = fresh();
        append_turn(&db, &turn("t1#1", "t1", "2026-10-27T12:00:00Z")).unwrap();

        // 手改库，塞个不认识的角色
        db.with(|c| {
            c.execute("UPDATE chat_message SET role = 'hacker' WHERE seq = 0", [])?;
            Ok(())
        })
        .unwrap();

        let err = get_turn(&db, "t1#1").unwrap_err();
        assert!(
            err.to_string().contains("hacker"),
            "应该报出那个不认识的角色，而不是静默降级：{err}"
        );
    }

    /// ⚠️ 图片在 `parts` 里，不在 `content` 里。
    /// 只存 content 的话，用户的图**永久没了** —— 而这是不可逆的。
    #[test]
    fn multimodal_parts_survive_roundtrip() {
        let db = fresh();
        let mut t = turn("t1#1", "t1", "2026-10-27T12:00:00Z");
        t.messages = vec![ChatMessage {
            role: ChatRole::User,
            // 文本视图（人读的那份）
            content: "看看这张图".into(),
            // 真身在这里
            parts: vec![
                crate::domain::chat::ChatPart::Text {
                    text: "看看这张图".into(),
                },
                crate::domain::chat::ChatPart::Image {
                    url: "data:image/png;base64,iVBORw0KGgo=".into(),
                },
            ],
            reasoning: None,
            tool_calls: vec![],
            tool_call_id: None,
        }];
        append_turn(&db, &t).unwrap();

        let got = get_turn(&db, "t1#1").unwrap().unwrap();
        assert_eq!(
            got.messages[0].parts, t.messages[0].parts,
            "图片必须原样存回来 —— 否则就是永久丢失"
        );
    }

    /// 纯文本消息的 parts 存 NULL、读回空 vec（语义一样，但省空间）。
    #[test]
    fn empty_parts_are_stored_as_null() {
        let db = fresh();
        append_turn(&db, &turn("t1#1", "t1", "2026-10-27T12:00:00Z")).unwrap();

        let raw: Option<String> = db
            .with(|c| {
                // ⚠️ 不能只按 `seq = 0` 查 —— 主键是 `(turn_seq, seq)`，
                //    seq 在不同轮里会重复。按 PK 全序取第一条才是确定的。
                Ok(c.query_row(
                    "SELECT parts FROM chat_message ORDER BY turn_seq, seq LIMIT 1",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(raw, None, "空 vec 应该存 NULL");
        assert!(get_turn(&db, "t1#1").unwrap().unwrap().messages[0]
            .parts
            .is_empty());
    }

    // ─────────── 工具调用流水（审计） ───────────

    fn tool_rec(call_id: &str, name: &str) -> ToolCallRecord {
        ToolCallRecord {
            agent_id: "t1".into(),
            turn_id: "t1#1".into(),
            call_id: call_id.into(),
            iter: 1,
            name: name.into(),
            arguments: r#"{"path":"/etc/a.rs"}"#.into(),
            ok: None,
            elapsed_ms: None,
            detail: None,
            result_size: None,
            started_at: "2026-10-27T12:00:01Z".into(),
        }
    }

    /// ⭐⭐⭐ **核心**：start 一写就有记录，`ok` 是 NULL（不是 false）。
    ///
    /// 这守的是「崩了/被强杀的那次调用也必须留下痕迹」——
    /// 如果只等 complete 才写，崩溃场景就永远没记录，而那正是审计最要看的。
    #[test]
    fn tool_start_is_recorded_before_result_arrives() {
        let db = fresh();
        record_tool_start(&db, &tool_rec("c1", "read")).unwrap();

        let got = list_tool_calls(&db, "t1", None, false, None).unwrap();
        assert_eq!(got.len(), 1, "start 就该有一条记录");
        assert_eq!(
            got[0].ok, None,
            "还没结果 ⇒ ok 必须是 None。存成 false 就把「不知道」说成「失败」了"
        );
        assert_eq!(got[0].elapsed_ms, None);
    }

    /// complete 把结果填进去（不新增行）。
    #[test]
    fn tool_complete_fills_the_same_row() {
        let db = fresh();
        record_tool_start(&db, &tool_rec("c1", "read")).unwrap();

        let hit = record_tool_complete(
            &db,
            &ToolCallOutcome {
                agent_id: "t1",
                turn_id: "t1#1",
                call_id: "c1",
                ok: true,
                elapsed_ms: 42,
                detail: "",
                result_size: 1024,
            },
        )
        .unwrap();
        assert!(hit, "应当更新到已有的那一行");

        let got = list_tool_calls(&db, "t1", None, false, None).unwrap();
        assert_eq!(
            got.len(),
            1,
            "**不能变成两行**（complete 是 UPDATE 不是 INSERT）"
        );
        assert_eq!(got[0].ok, Some(true));
        assert_eq!(got[0].elapsed_ms, Some(42));
        assert_eq!(got[0].result_size, Some(1024));
    }

    /// ⚠️ 没有 start 就 complete ⇒ 返回 false（让调用方记日志），**不抛错**。
    #[test]
    fn complete_without_start_reports_missing() {
        let db = fresh();
        let hit = record_tool_complete(
            &db,
            &ToolCallOutcome {
                agent_id: "t1",
                turn_id: "t1#1",
                call_id: "nope",
                ok: true,
                elapsed_ms: 1,
                detail: "",
                result_size: 0,
            },
        )
        .unwrap();
        assert!(!hit, "应当如实说「没更新到」");
        assert_eq!(
            list_tool_calls(&db, "t1", None, false, None).unwrap().len(),
            0
        );
    }

    /// ⚠️ 三态必须能区分：NULL（不知道）/ 0（失败）/ 1（成功）。
    #[test]
    fn ok_three_states_are_distinguishable() {
        let db = fresh();
        // c1: 成功
        record_tool_start(&db, &tool_rec("c1", "read")).unwrap();
        record_tool_complete(
            &db,
            &ToolCallOutcome {
                agent_id: "t1",
                turn_id: "t1#1",
                call_id: "c1",
                ok: true,
                elapsed_ms: 5,
                detail: "",
                result_size: 10,
            },
        )
        .unwrap();
        // c2: 失败
        record_tool_start(&db, &tool_rec("c2", "read")).unwrap();
        record_tool_complete(
            &db,
            &ToolCallOutcome {
                agent_id: "t1",
                turn_id: "t1#1",
                call_id: "c2",
                ok: false,
                elapsed_ms: 7,
                detail: "权限不足",
                result_size: 0,
            },
        )
        .unwrap();
        // c3: 只有 start（崩了）
        record_tool_start(&db, &tool_rec("c3", "bash")).unwrap();

        let got = list_tool_calls(&db, "t1", None, false, None).unwrap();
        let by = |id: &str| got.iter().find(|r| r.call_id == id).unwrap();

        assert_eq!(by("c1").ok, Some(true));
        assert_eq!(by("c2").ok, Some(false));
        assert_eq!(by("c2").detail.as_deref(), Some("权限不足"));
        assert_eq!(by("c3").ok, None, "没结果 ≠ 失败");
    }

    /// start 重复写不覆盖既有事实。
    #[test]
    fn duplicate_start_does_not_overwrite() {
        let db = fresh();
        record_tool_start(&db, &tool_rec("c1", "read")).unwrap();
        record_tool_complete(
            &db,
            &ToolCallOutcome {
                agent_id: "t1",
                turn_id: "t1#1",
                call_id: "c1",
                ok: true,
                elapsed_ms: 9,
                detail: "",
                result_size: 1,
            },
        )
        .unwrap();

        // 模拟重放/重试：再来一次 start
        record_tool_start(&db, &tool_rec("c1", "read")).unwrap();

        let got = list_tool_calls(&db, "t1", None, false, None).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].ok, Some(true), "既成事实不该被后来的 start 抹掉");
        assert_eq!(got[0].elapsed_ms, Some(9));
    }

    /// only_failed 包括「没结果」（ok IS NULL），不只是 ok=0。
    #[test]
    fn only_failed_includes_unknown() {
        let db = fresh();
        record_tool_start(&db, &tool_rec("ok1", "read")).unwrap();
        record_tool_complete(
            &db,
            &ToolCallOutcome {
                agent_id: "t1",
                turn_id: "t1#1",
                call_id: "ok1",
                ok: true,
                elapsed_ms: 1,
                detail: "",
                result_size: 1,
            },
        )
        .unwrap();

        record_tool_start(&db, &tool_rec("bad1", "read")).unwrap();
        record_tool_complete(
            &db,
            &ToolCallOutcome {
                agent_id: "t1",
                turn_id: "t1#1",
                call_id: "bad1",
                ok: false,
                elapsed_ms: 2,
                detail: "err",
                result_size: 0,
            },
        )
        .unwrap();

        record_tool_start(&db, &tool_rec("ghost", "bash")).unwrap();

        let got = list_tool_calls(&db, "t1", None, true, None).unwrap();
        let ids: Vec<&str> = got.iter().map(|r| r.call_id.as_str()).collect();
        assert!(ids.contains(&"bad1"), "失败的要进来");
        assert!(
            ids.contains(&"ghost"),
            "没结果（崩溃）的也要进来 —— 审计角度那也是异常"
        );
        assert!(!ids.contains(&"ok1"), "成功的不该进来");
    }

    /// 按工具名过滤。
    #[test]
    fn filter_by_tool_name() {
        let db = fresh();
        record_tool_start(&db, &tool_rec("c1", "read")).unwrap();
        record_tool_start(&db, &tool_rec("c2", "bash")).unwrap();

        let got = list_tool_calls(&db, "t1", Some("read"), false, None).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "read");
    }

    /// 统计：成功/失败/不知道要分开数。
    #[test]
    fn stats_separate_unknown_from_failed() {
        let db = fresh();
        // read: 1 成功
        record_tool_start(&db, &tool_rec("r1", "read")).unwrap();
        record_tool_complete(
            &db,
            &ToolCallOutcome {
                agent_id: "t1",
                turn_id: "t1#1",
                call_id: "r1",
                ok: true,
                elapsed_ms: 10,
                detail: "",
                result_size: 1,
            },
        )
        .unwrap();

        // bash: 1 失败 + 1 没结果
        record_tool_start(&db, &tool_rec("b1", "bash")).unwrap();
        record_tool_complete(
            &db,
            &ToolCallOutcome {
                agent_id: "t1",
                turn_id: "t1#1",
                call_id: "b1",
                ok: false,
                elapsed_ms: 20,
                detail: "timeout",
                result_size: 0,
            },
        )
        .unwrap();
        record_tool_start(&db, &tool_rec("b2", "bash")).unwrap();

        let stats = tool_stats(&db, "t1").unwrap();
        let bash = stats.iter().find(|s| s.name == "bash").unwrap();
        assert_eq!(bash.calls, 2);
        assert_eq!(bash.failed, 1);
        assert_eq!(
            bash.unknown, 1,
            "没结果要单独数 —— 和 failed 混起来就分不清「失败」和「不知道」"
        );
        assert_eq!(bash.ok, 0);

        let read = stats.iter().find(|s| s.name == "read").unwrap();
        assert_eq!(read.calls, 1);
        assert_eq!(read.ok, 1);
        assert_eq!(read.avg_ms, Some(10));
    }

    /// 删历史要**连工具流水一起删**（没外键，CASCADE 不会帮忙）。
    #[test]
    fn delete_history_also_clears_tool_calls() {
        let db = fresh();
        append_turn(&db, &turn("t1#1", "t1", "2026-10-27T12:00:00Z")).unwrap();
        record_tool_start(&db, &tool_rec("c1", "read")).unwrap();

        delete_agent_history(&db, "t1").unwrap();

        assert_eq!(
            list_tool_calls(&db, "t1", None, false, None).unwrap().len(),
            0,
            "工具流水必须跟着删 —— 它没有外键，不显式删就会变成永久孤儿"
        );
    }

    #[test]
    fn tool_calls_are_scoped_to_agent() {
        let db = fresh();
        record_tool_start(&db, &tool_rec("c1", "read")).unwrap();
        let mut other = tool_rec("c2", "read");
        other.agent_id = "t2".into();
        record_tool_start(&db, &other).unwrap();

        assert_eq!(
            list_tool_calls(&db, "t1", None, false, None).unwrap().len(),
            1
        );
        assert_eq!(
            list_tool_calls(&db, "t2", None, false, None).unwrap().len(),
            1
        );
        assert_eq!(
            list_tool_calls(&db, "t3", None, false, None).unwrap().len(),
            0
        );
    }

    /// 同一个 turn 里两个不同 call_id 是两行（同名工具并发）。
    #[test]
    fn same_tool_same_turn_different_calls_are_two_rows() {
        let db = fresh();
        record_tool_start(&db, &tool_rec("c1", "read")).unwrap();
        record_tool_start(&db, &tool_rec("c2", "read")).unwrap();

        let got = list_tool_calls(&db, "t1", None, false, None).unwrap();
        assert_eq!(got.len(), 2, "call_id 才是配对键，name 不是");
    }

    #[test]
    fn missing_turn_returns_none() {
        let db = fresh();
        assert!(get_turn(&db, "nope").unwrap().is_none());
    }

    #[test]
    fn empty_agent_id_does_not_crash() {
        let db = fresh();
        assert_eq!(list_turns(&db, "", None, None).unwrap().len(), 0);
        assert_eq!(count_turns(&db, "").unwrap(), 0);
    }
}
