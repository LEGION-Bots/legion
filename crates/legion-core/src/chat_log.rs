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
    conclusion_of, AuditStatus, ChatMessage, ChatOrigin, ChatRole, ChatToolCall, ChatTurn,
    ChatTurnBrief, ChatTurnEnd, OkFilter, ReplyFinish, ToolCallBrief, ToolCallPage, ToolCallQuery,
    ToolCallRecord, ToolCallWithResult, TurnQuery,
};
use chrono::{DateTime, Local, NaiveDate};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

/// 模块名 —— 也是迁移账本的键。
pub const MODULE: &str = "chat";

/// ⚠️ **加迁移就必须改这里** —— 它跟 [`MIGRATIONS`] 的最后一项是同一个数。
pub const SCHEMA_VERSION: i64 = 8;

/// 审计列表里 `args_preview` 最多留多少**字节**。
///
/// ⚠️ 比聊天列表的 50 **字符**宽 —— 因为工具参数经常是 JSON，
/// 50 字连一个路径都放不下，列表就白给了。
///
/// ⚠️⚠️ 这是**摘要**，不是「详情截断」：全文始终能用
/// [`get_tool_call`] 按 id 拿到，一个字都不少（§9.5 两级方案）。
pub const ARGS_PREVIEW_BYTES: usize = 120;

/// 审计列表一页默认 / 上限。
///
/// 上限定 200：再大就违背「列表是索引」的定位了（要全文去查详情）。
pub const AUDIT_PAGE_SIZE: usize = 20;
pub const AUDIT_MAX_PAGE_SIZE: usize = 200;

/// 聊天记录一页的上限。
///
/// ⚠️ 超了会 **clamp**（不是报错，也不是静默截）—— 前端应当知道被夹了。
pub const TURNS_MAX_PAGE_SIZE: usize = 200;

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
    -- ⚠️ v7 起**只存指针**（只留 id 和 name 两个字段），`arguments` 在
    --    `chat_tool_call.arguments` 里（同一份数据，不存两遍）。
    --    读的时候由 [`TOOL_CALLS_EXPR`] join 回来 —— 消费方（`ChatMessage`）看不到差别。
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

/// v3：给 `chat_tool_call` 加 `seq INTEGER PRIMARY KEY AUTOINCREMENT`（游标翻页的锚）。
///
/// ## ⚠️ 为什么非加不可（实测，不是理论）
///
/// 翻页游标必须**唯一定位一行**。原来的排序是：
///
/// ```sql
/// ORDER BY started_at DESC, turn_id DESC, iter DESC
/// ```
///
/// 但 t1 的真库（54 条）实测：
///
/// | 现象 | 数据 |
/// |---|---|
/// | 时间戳撞车 | 54 条只有 **39 个不同** `started_at`（28% 撞车） |
/// | 同轮同 iter 多条（**并行工具调用是常态**） | `t1#1 / iter=1` 有 **5 条** |
///
/// ⇒ 那 5 条之间的先后由数据库随意决定，两次查询可能不一样
/// ⇒ **翻页必然重复读 / 漏读，而且不报错**。这是最难发现的那类 bug。
///
/// ## 为什么不用别的方案
///
/// | 备选 | 为什么不行 |
/// |---|---|
/// | 复合游标 `(started_at, turn_id, call_id)` | 序列化丑；撞车时要靠随机 `call_id` 串 tiebreak |
/// | 隐式 `rowid` | ⚠️ **`VACUUM` 会改它** ⇒ 清理一次库，翻页中途的 cursor 全失效 |
///
/// ## ⚠️ SQLite 改主键只能「新表 + INSERT SELECT + RENAME」
///
/// 而且 `AUTOINCREMENT` 要求 `INTEGER PRIMARY KEY` **精确这个写法**。
/// 原来的三元组主键降级成 `UNIQUE`（约束不丢，只是不再是主键）。
///
/// ⚠️ 回填时 `ORDER BY started_at ASC` —— 让 `seq` 的顺序**尽量**贴近时间顺序
/// （撞车的那几条内部顺序无所谓，它们本来就不可区分）。
///
/// ⚠️ 索引也一起重建：`DROP TABLE` 会把旧索引连带删掉。
const V3: &str = "
CREATE TABLE chat_tool_call_v3 (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id    TEXT    NOT NULL,
    turn_id     TEXT    NOT NULL,
    call_id     TEXT    NOT NULL,
    iter        INTEGER NOT NULL,
    name        TEXT    NOT NULL,
    arguments   TEXT    NOT NULL,
    ok          INTEGER,
    elapsed_ms  INTEGER,
    detail      TEXT,
    result_size INTEGER,
    started_at  TEXT    NOT NULL,
    -- 原来的三元组主键：约束不丢，只是不再是主键
    UNIQUE (agent_id, turn_id, call_id)
);

INSERT INTO chat_tool_call_v3
    (agent_id, turn_id, call_id, iter, name, arguments,
     ok, elapsed_ms, detail, result_size, started_at)
SELECT agent_id, turn_id, call_id, iter, name, arguments,
       ok, elapsed_ms, detail, result_size, started_at
  FROM chat_tool_call
 ORDER BY started_at ASC;

DROP TABLE chat_tool_call;

ALTER TABLE chat_tool_call_v3 RENAME TO chat_tool_call;

-- 游标翻页主查询：某 agent 的流水，seq 倒序
CREATE INDEX IF NOT EXISTS idx_chat_tool_agent_seq
    ON chat_tool_call(agent_id, seq DESC);

-- 审计主查询①：某个 agent 按工具统计
CREATE INDEX IF NOT EXISTS idx_chat_tool_agent_name
    ON chat_tool_call(agent_id, name);

-- 审计主查询②：某段时间干了什么 / 失败清单
CREATE INDEX IF NOT EXISTS idx_chat_tool_agent_time
    ON chat_tool_call(agent_id, started_at DESC);
";

/// v4：`chat_message.origin` —— 区分「人说的」和「引擎注入的」（ides-core#18）。
///
/// ## 为什么是**可空**列
///
/// `NULL` = **不知道**。老数据（v3 及以前落的盘）**没存过**这个信息，
/// 不能替它编一个：
///
/// - 填 `'injected'` ⇒ 所有历史用户消息在界面上消失（灾难）
/// - 填 `'user'` ⇒ 现有那几条 `[IMPORTANT]` 继续冒充用户（不变差，但也没修好）
///
/// ⇒ 如实留 `NULL`，由消费方（前端）决定怎么兜。前端当前按 `user` 兜
/// （保持现状，不倒退），等一次性数据清洗后再收紧。
///
/// ## 为什么不加索引 / 默认值
///
/// - 不查它（只在读出后按行判断）⇒ 不需要索引
/// - `DEFAULT` 会**掩盖**「老数据没这个信息」这个事实 ⇒ 不加
///
/// ## 顺带说明：新建库也会走这条
///
/// `V1` 建表时没有 `origin` 列，v4 这里 `ALTER TABLE ADD COLUMN` 补上 ——
/// 保证「老库升级」和「新库初始化」最终 schema **完全一致**
/// （同 V3 那个「建新表再 RENAME」的思路，但加列不需要重建表）。
const V4: &str = "
ALTER TABLE chat_message ADD COLUMN origin TEXT;
";

/// v5：记「最后一次模型回复怎么停的」。
///
/// 跟 `end_reason` **是两列，不是一个枚举的两档** —— 理由见
/// [`super::domain::chat::ReplyFinish`]：两者能同时成立（截断导致反复调工具
/// 撞满迭代），压成一列就丢掉一个事实。
///
/// ⚠️ 不加 `DEFAULT` —— `NULL` 表示「不知道 / 正常」，加默认值会掩盖这个区别。
/// ⚠️ 不加索引 —— 只在读出后按行判断，不查它。
const V5: &str = "
ALTER TABLE chat_turn ADD COLUMN last_finish TEXT;
";

/// v6：给「调档」（[`dump_day`]）补一条索引。
///
/// ## ⚠️ 先看这组数（真库实测，2026-11-20，adai，23570 条调用 / 23419 条消息）
///
/// | 查询形状 | 没索引 | 有索引 |
/// |---|---|---|
/// | **只**按 `tool_call_id` join（不走 turn） | **79 秒** | 0.03 秒 |
/// | `dump_day` 的**实际**形状（先经 turn 再取 message） | **170 毫秒** | 21 毫秒 |
///
/// ## ⚠️⚠️ 这里记录一次**误判**（写下来，免得下一个人重犯）
///
/// 这条注释的第一版写的是：「没索引 ⇒ 一天一档 79 秒 ⇒ 索引是功能的前提」。
/// **那是错的。** 79 秒量的是「只按 `tool_call_id` join」那个形状，
/// 而 `dump_day` 是先走 `chat_turn`（`id` 上有 UNIQUE 索引）再按主键
/// `(turn_seq, seq)` 定位消息 ⇒ **就算没有这条索引，也只有 170 毫秒**。
///
/// ⇒ 正确的因果：**避开 79 秒的是「先从 turn 走」这个 join 形状，不是这条索引。**
/// 我拿一条裸 `tool_call_id` 查询的耗时去给另一个形状的代码写结论，
/// 那正是「尺子量错了东西」的标准形状。
///
/// ## 那为什么还留着它
///
/// 因为**别的形状会用到**：`get_tool_call` 的详情、以及将来 UI 侧
/// 「按 `call_id` 补结果正文」都只有 `tool_call_id` 一个条件 ——
/// 那种形状没它就是 79 秒。1 MB 换这个保险，值。
///
/// ⚠️ 净收益说清楚：**8 倍（170 ms → 21 ms）+ 1 MB**。不是「从不可用到可用」。
///
/// ⚠️ `IF NOT EXISTS`：老库上这条索引可能已经被人手工建过（实测时建过），
/// 迁移必须幂等 —— 否则升级时炸在一个纯属好事的动作上。
const V6: &str = "
CREATE INDEX IF NOT EXISTS idx_chat_message_tool_call
    ON chat_message(tool_call_id);
";

/// v7：`chat_message.tool_calls` 只留 `[{"id":…,"name":…}]`，`arguments` 去重。
///
/// ## 为什么要去重（真库实测，2026-11-26，275.7 MB / 12 天数据）
///
/// | 列 | 实测 |
/// |---|---|
/// | `chat_message.tool_calls` | 28.8 MB |
/// | `chat_tool_call.arguments` | 24.8 MB |
///
/// 两边是**同一份数据**，按 `call_id` join 后 33,841 条**全部逐字节相同**
/// （即信息量为零的副本）。成因是两条独立写入路径：
/// [`record_tool_start`] 写 `chat_tool_call`，[`record_turn`] 写 `chat_message`。
///
/// 落盘只留指针后，读的时候用 [`TOOL_CALLS_EXPR`] join 回来 ——
/// 实现在 SQL 层重建出**和原来逐字节相同**的 JSON（见 `tool_calls` 往返测试）。
///
/// ## ⚠️ 迁移只改「磁盘上的形状」，**文件不会立刻变小**
///
/// UPDATE 之后旧页面进 freelist，文件大小不变；要回收得跑 `VACUUM`
/// （实测 276.3 MB → 241.0 MB）。这里**不自动 VACUUM** ——
/// 它会长时间独占写锁，那是维护动作该有的决定权，不是启动时该做的。
///
/// ## ⚠️ 幂等：靠「第一条元素还有没有 `arguments`」判断
///
/// 改写过的行，`tool_calls[0].arguments` 一定不存在 ⇒ 再跑一次不命中。
/// 用 `json_array_length` 兜住空数组（虽然 [`to_json_or_null`] 已经把空 vec
/// 存成 `NULL`，理论上不会有 `[]` —— 但迁移撞上脏数据时别让它变成 `NULL`）。
///
/// ## ⚠️⚠️ 只剥离「**每个** call_id 都能 join 到」的行
///
/// 这是安全阀。`chat_message.tool_calls` 里的引用**不保证**在
/// `chat_tool_call` 里有对应行，已知两条真实路径：
///
/// 1. `tool_audit.rs` 里 `record_tool_start` 失败只 `tracing::error!`，**不中断**
///    （那里自己的日志就写着「这条调用**没有记录**」）
/// 2. 模型返回了 `tool_calls` 但工具**没执行**（`ToolStart` 事件根本没发）
///
/// 对这些行若也剥离 `arguments`，读的时候 join 不到 ⇒ `null` ⇒
/// serde 反序列化 `String` 直接报错 ⇒ **整轮历史读不出来**。
/// 宁可它们继续存全文，也不要一个孤儿引用把一整轮封死。
const V7: &str = "
UPDATE chat_message
   SET tool_calls = (SELECT json_group_array(json_object(
                            'id',   json_extract(j.value, '$.id'),
                            'name', json_extract(j.value, '$.name')))
                       FROM json_each(chat_message.tool_calls) j)
 WHERE tool_calls IS NOT NULL
   AND json_array_length(tool_calls) > 0
   AND json_extract(tool_calls, '$[0].arguments') IS NOT NULL
   AND NOT EXISTS (
         SELECT 1 FROM json_each(chat_message.tool_calls) j
          LEFT JOIN chat_turn      t2 ON t2.seq     = chat_message.turn_seq
          LEFT JOIN chat_tool_call c  ON c.call_id  = json_extract(j.value, '$.id')
                                    AND c.agent_id = t2.agent_id
                                    AND c.turn_id  = t2.id
          WHERE c.call_id IS NULL);
";

/// v8：本轮 token 用量 + 估算费用（#1593）。
///
/// JSON 存 [`crate::local_server::usage_ledger::TurnUsage`]（camelCase）。
/// ⚠️ 不加 `DEFAULT` —— `NULL` = 没采到（老数据 / 那一轮没走 router），不编 0。
const V8: &str = "
ALTER TABLE chat_turn ADD COLUMN usage_json TEXT;
";

const MIGRATIONS: &[(i64, &str)] = &[
    (1, V1),
    (2, V2),
    (3, V3),
    (4, V4),
    (5, V5),
    (6, V6),
    (7, V7),
    (8, V8),
];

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
    let last_finish: Option<String> = r.get("last_finish")?;
    let usage_json: Option<String> = r.get("usage_json")?;
    Ok(TurnHead {
        seq: r.get("seq")?,
        id: r.get("id")?,
        agent_id: r.get("agent_id")?,
        started_at: r.get("started_at")?,
        elapsed_ms: r.get("elapsed_ms")?,
        end_reason: end_reason.as_deref().and_then(ChatTurnEnd::parse),
        last_finish: last_finish.as_deref().and_then(ReplyFinish::parse),
        error: r.get("error")?,
        // ⚠️ 跟 `parts` / `reasoning` 同一条约定：JSON 列坏了**报错不吞**
        //    （吞掉就是把「存坏了」伪装成「没这个数据」）。
        usage: match usage_json.as_deref() {
            None => None,
            Some(s) => {
                Some(serde_json::from_str(s).map_err(|e| json_err("usage_json", &e.to_string()))?)
            }
        },
    })
}

struct TurnHead {
    seq: i64,
    id: String,
    agent_id: String,
    started_at: String,
    elapsed_ms: Option<i64>,
    end_reason: Option<ChatTurnEnd>,
    last_finish: Option<ReplyFinish>,
    error: Option<String>,
    usage: Option<crate::local_server::usage_ledger::TurnUsage>,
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
    let origin: Option<String> = r.get("origin")?;

    Ok(ChatMessage {
        // NULL = **不知道**（v4 之前落的老数据没存过）—— 如实返回 None，
        // 不替它编一个。怎么兜由消费方决定。
        //
        // ⚠️ 但是认不出来的值（既不是 user 也不是 injected）要报错，不猜：
        //    那说明有人往库里写了别的东西，静默当成 None 会把脏数据洗白。
        origin: match origin {
            None => None,
            Some(s) => Some(match s.as_str() {
                "user" => ChatOrigin::User,
                "injected" => ChatOrigin::Injected,
                other => {
                    return Err(rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            format!("库里有不认识的 origin：{other:?}"),
                        )),
                    ))
                }
            }),
        },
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
                        // ⚠️ 带上原文片段：v7 之后这列是**指针**，join 不到时
                        //    `arguments` 会是 nul ⇒ serde 报错。光看 serde 的
                        //    「invalid type: null」看不出是哪个 `call_id` 坏了。
                        format!(
                            "tool_calls 不是合法 JSON：{e}（原文：{}）",
                            preview(&json, 200)
                        ),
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
                "SELECT seq, id, agent_id, started_at, elapsed_ms, end_reason, last_finish, error, usage_json
                 FROM chat_turn WHERE id = ?1",
                [id],
                row_to_turn_head,
            )
            .optional()?;

        let Some(head) = head else { return Ok(None) };

        // ⚠️ 别名 `m` 是 [`TOOL_CALLS_EXPR`] 的要求（它引用 `m.turn_seq`）
        let msg_sql = format!(
            "SELECT role, content, parts, reasoning,
                    {TOOL_CALLS_EXPR} AS tool_calls, tool_call_id, origin
               FROM chat_message m WHERE turn_seq = ?1 ORDER BY seq ASC"
        );
        let mut stmt = conn.prepare(&msg_sql)?;
        let messages = stmt
            .query_map([head.seq], row_to_message)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(Some(ChatTurn {
            id: head.id,
            agent_id: head.agent_id,
            started_at: head.started_at,
            elapsed_ms: head.elapsed_ms,
            end_reason: head.end_reason,
            last_finish: head.last_finish,
            error: head.error,
            usage: head.usage,
            messages,
            // 单查也有 seq —— 填上，别让它变成「假 0游标」
            seq: Some(head.seq),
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
/// 两个查询（摘要 / 全文）共用的 **WHERE 子句 + 绑定值**。
///
/// # ⚠️ 为什么要抽出来
///
/// `list_turns`（列表用）和 `list_turns_full`（首屏用）的筛选条件**必须一致** ——
/// 否则「列表里有这一轮，点开却没有」这种不一致会出现，而且**不报错**。
///
/// 各写一份 SQL = 迟早漂开（改一处忘另一处）。
///
/// # ⚠️ 手写 `?N` 编号的纪律
///
/// 不维护独立的计数器，每次从 `binds.len()` 现算 ——
/// 那是「忘加一次就静默错位」的形状（参数错位**不会报错**，只会查出空结果）。
fn turn_where(
    agent_id: &str,
    q: &TurnQuery,
    limit: usize,
) -> (String, Vec<rusqlite::types::Value>) {
    let mut sql = String::from(" WHERE t.agent_id = ?1");
    let mut binds = vec![rusqlite::types::Value::Text(agent_id.to_owned())];

    // ⚠️ 用「子查询里能看见 t.seq」的写法 ——
    //    `q` 要搜「这一轮里任意一条消息」，必须 EXISTS 子查询。
    if let Some(kw) = &q.q {
        let n = binds.len() + 1;
        sql.push_str(&format!(
            " AND EXISTS (SELECT 1 FROM chat_message m
                            WHERE m.turn_seq = t.seq AND m.content LIKE ?{n})"
        ));
        binds.push(rusqlite::types::Value::Text(format!("%{kw}%")));
    }

    // ⚠️ 闭区间；`started_at` 是 ISO 8601（带 Z），字符串比较即可
    if let Some(from) = &q.from {
        let n = binds.len() + 1;
        sql.push_str(&format!(" AND t.started_at >= ?{n}"));
        binds.push(rusqlite::types::Value::Text(from.clone()));
    }
    if let Some(to) = &q.to {
        let n = binds.len() + 1;
        sql.push_str(&format!(" AND t.started_at <= ?{n}"));
        binds.push(rusqlite::types::Value::Text(to.clone()));
    }

    // ⚠️ cursor **不参与筛选**，只是「从哪往后看」
    if let Some(cursor) = q.cursor {
        let n = binds.len() + 1;
        sql.push_str(&format!(" AND t.seq < ?{n}"));
        binds.push(rusqlite::types::Value::Integer(cursor));
    }

    sql.push_str(" ORDER BY t.seq DESC");
    let n = binds.len() + 1;
    sql.push_str(&format!(" LIMIT ?{n}"));
    binds.push(rusqlite::types::Value::Integer(limit as i64));

    (sql, binds)
}

/// 一页最多几条（把 `q.limit` 归一化 + clamp）。
fn page_limit(q: &TurnQuery) -> usize {
    q.limit
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .min(TURNS_MAX_PAGE_SIZE)
}

pub fn list_turns(db: &Db, agent_id: &str, q: &TurnQuery) -> Result<Vec<ChatTurnBrief>, DbError> {
    let limit = page_limit(q);

    db.with(|conn| {
        let (where_sql, binds) = turn_where(agent_id, q, limit);
        let sql = format!(
            "SELECT t.seq, t.id, t.agent_id, t.started_at, t.elapsed_ms, t.end_reason, t.last_finish,
                    (SELECT content FROM chat_message m
                      WHERE m.turn_seq = t.seq AND m.role = 'user'
                      ORDER BY m.seq ASC LIMIT 1) AS first_user,
                    (SELECT content FROM chat_message m
                      WHERE m.turn_seq = t.seq AND m.role = 'assistant'
                      ORDER BY m.seq DESC LIMIT 1) AS last_assistant,
                    (SELECT COUNT(*) FROM chat_message m WHERE m.turn_seq = t.seq) AS msg_count
             FROM chat_turn t{where_sql}"
        );

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(binds.iter()), |r| {
                let first_user: Option<String> = r.get("first_user")?;
                let last_assistant: Option<String> = r.get("last_assistant")?;
                Ok(ChatTurnBrief {
                    id: r.get("id")?,
                    cursor: r.get("seq")?,
                    agent_id: r.get("agent_id")?,
                    started_at: r.get("started_at")?,
                    elapsed_ms: r.get("elapsed_ms")?,
                    last_finish: r
                        .get::<_, Option<String>>("last_finish")?
                        .as_deref()
                        .and_then(ReplyFinish::parse),
                    end_reason: r
                        .get::<_, Option<String>>("end_reason")?
                        .as_deref()
                        .and_then(ChatTurnEnd::parse),
                    // ⚠️ **全文，不截断** —— 截多少字是渲染层的事（见 `ChatTurnBrief`）
                    first_user: first_user.unwrap_or_default(),
                    last_reply: last_assistant.as_deref().and_then(conclusion_of),
                    message_count: r.get::<_, i64>("msg_count")? as usize,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(rows)
    })
}

/// 一次带回最近 N 轮的**完整正文** —— 首屏用，把 N+1 压成 1 次。
///
/// # ⚠️ 为什么需要它（issue #117）
///
/// 原来的首屏路径是 **51 次 IPC**：
///
/// ```text
/// App.svelte:104   agentGetMessages(agentId)          → 最近 50 轮**摘要**  （1 次）
/// App.svelte:107   Promise.all(50 × agentGetTurn)     → 逐轮拉**正文**    （50 次）
/// ```
///
/// 一次一问的写法在 `limit=50` 时还能忍，但**它是 N+1**：
/// 换成 200 轮就是 201 次。虚拟列表要往前加载，轮数只会更多。
///
/// # 性能：2 次 SQL，不是 N+1
///
/// ```text
/// ① 查轮头（含 seq）           → N 个 seq
/// ② 一次 WHERE turn_seq IN (…) → 所有消息
/// ③ 内存里按 turn_seq 分组
/// ```
///
/// # 体积（真库实测 2026-10-28）
///
/// | 指标 | 值 |
/// |---|---|
/// | 15 轮（含 reasoning + tool_calls + JSON 开销）| **302 KB** |
/// | 单轮最大 | **49.7 KB**（工具输出很大）|
/// | 平均 | ≈ 20 KB/轮 |
///
/// ⇒ 30 轮 ≈ **600 KB**，本机 IPC 一次性传**可以接受**（不是网络）。
/// 但**别把 limit 开太大** —— 500 轮 ≈ 10 MB，首屏会卡。
///
/// # 返回顺序
///
/// ⚠️ 跟 `list_turns` 一样是 **`seq` 倒序（新的在前）**。
/// 渲染要「老的在上」是前端的事（`reverse()` 一下），**不在这里翻转** ——
/// 两个接口顺序不一致才是坑。
pub fn list_turns_full(db: &Db, agent_id: &str, q: &TurnQuery) -> Result<Vec<ChatTurn>, DbError> {
    let limit = page_limit(q);

    db.with(|conn| {
        // ── ① 先拿这一页的轮头 ──
        let (where_sql, binds) = turn_where(agent_id, q, limit);
        let head_sql = format!(
            "SELECT t.seq, t.id, t.agent_id, t.started_at, t.elapsed_ms, t.end_reason, t.last_finish, t.error, t.usage_json
               FROM chat_turn t{where_sql}"
        );
        let mut stmt = conn.prepare(&head_sql)?;
        let heads = stmt
            .query_map(rusqlite::params_from_iter(binds.iter()), row_to_turn_head)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        if heads.is_empty() {
            // ⚠️ 空数组 ≠ 出错：这个 agent 确实没有符合条件的记录
            return Ok(Vec::new());
        }

        // ── ② 一次把所有消息查回来（不是逐轮查）──
        //
        // ⚠️ 用 `IN (…)` 而不是循环 `get_turn` —— 后者就是 N+1。
        //    占位符按 heads 个数生成，参数同样用 `binds.len()` 式的纪律
        //    （这里用 enumerate 现算，不另维护计数器）。
        let placeholders = (0..heads.len())
            .map(|i| format!("?{}", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        let msg_sql = format!(
            "SELECT turn_seq, role, content, parts, reasoning,
                    {TOOL_CALLS_EXPR} AS tool_calls, tool_call_id, origin
               FROM chat_message m
              WHERE turn_seq IN ({placeholders})
              ORDER BY turn_seq ASC, seq ASC"
        );
        let mut mstmt = conn.prepare(&msg_sql)?;
        let seqs: Vec<i64> = heads.iter().map(|h| h.seq).collect();
        let all_msgs = mstmt
            .query_map(rusqlite::params_from_iter(seqs.iter()), |r| {
                let turn_seq: i64 = r.get("turn_seq")?;
                Ok((turn_seq, row_to_message(r)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        // ── ③ 内存里按 turn_seq 分组 ──
        use std::collections::HashMap;
        let mut by_turn: HashMap<i64, Vec<ChatMessage>> = HashMap::new();
        for (seq, msg) in all_msgs {
            by_turn.entry(seq).or_default().push(msg);
        }

        Ok(heads
            .into_iter()
            .map(|h| ChatTurn {
                id: h.id,
                agent_id: h.agent_id,
                started_at: h.started_at,
                elapsed_ms: h.elapsed_ms,
                end_reason: h.end_reason,
                last_finish: h.last_finish,
                error: h.error,
                usage: h.usage,
                // 没有消息的轮（异常的）给空数组，不塞假数据
                messages: by_turn.remove(&h.seq).unwrap_or_default(),
                // ⚠️⚠️ **必须搬**（2026-11-08 真 bug）：
                //    SQL 早就查了 `t.seq`，分组也用它，但组装 ChatTurn 时丢了。
                //    下游 `TurnDto.cursor` 因此只能写死 0 ⇒ 前端 `beforeSeq=0`
                //    ⇒ `WHERE seq < 0` 恒空 ⇒ 「加载更老」永远不触发。
                seq: Some(h.seq),
            })
            .collect())
    })
}

/// 某个 agent 在**指定月份**里，哪些天有记录（给日期选择器用）。
///
/// 返回本地日期字符串 `["2026-10-27", "2026-10-28"]`，**升序**。
///
/// # ⚠️ 为什么需要这个接口
///
/// 「没记录的日子置灰」听着简单，但前端**得先知道哪些天有记录** ——
/// 否则只能画一个全可点的日历，用户点了发现空的，会以为坏了。
///
/// # ⚠️ 时区（`tz_offset_minutes`）
///
/// 库里 `started_at` 存的是 **UTC**（`2026-10-28T01:40:00Z`）。
/// 但**用户看的是本地日期** —— 这两件事会跨天：
///
/// ```text
/// 2026-10-27T20:00:00Z   UTC 日期 = 10-27
///                       UTC+8 本地 = 10-28 04:00  ← 本地是 10-28
/// ```
///
/// ⇒ 调用方必须传本地的时区偏移。前端算：
///
/// ```ts
/// const tzOffsetMinutes = -new Date().getTimezoneOffset();  // 东八区 = 480
/// ```
///
/// # ⚠️ 为什么这个参数不能省
///
/// 不传（或用 UTC）**不会报错**，只会让日历上「有记录的那天」错一格。
/// 用户会看到「10月28日置灰但其实有消息」——
/// **这是不报错的数据错，比崩溃难查得多。**
///
/// 2026-10-28 在真库上验过：当时 0 条跨天记录，所以看不出来。
/// **但它是迟早的**（每天 08:00 之前的记录就会落进前一天）。
pub fn days_with_turns(
    db: &Db,
    agent_id: &str,
    year: i32,
    month: u32,
    tz_offset_minutes: i32,
) -> Result<Vec<String>, DbError> {
    let prefix = format!("{year:04}-{month:02}-");
    // ⚠️ `date(started_at, '+480 minutes')` —— SQLite 内建，不引时区库。
    //    负偏移用 `-330 minutes`，SQLite 认这个写法。
    let modifier = format!("{tz_offset_minutes:+} minutes");

    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT date(started_at, ?2) AS day
               FROM chat_turn
              WHERE agent_id = ?1 AND date(started_at, ?2) LIKE ?3
              ORDER BY day ASC",
        )?;
        let rows = stmt
            .query_map(params![agent_id, modifier, format!("{prefix}%")], |r| {
                r.get::<_, String>("day")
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

// ⚠️ 2026-10-28 删掉了 `truncate_chars`：
//    「截多少字」取决于窗口宽度和字号，后端算不出来。
//    ⇒ 存全文、传全文、让 CSS 截（`text-overflow: ellipsis`）。
//    防呆上限将来要做的话，要连带一个 `truncated: true` 标记，不能静默。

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
            "INSERT INTO chat_turn (id, agent_id, started_at, elapsed_ms, end_reason, last_finish, error, usage_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                turn.id,
                turn.agent_id,
                turn.started_at,
                turn.elapsed_ms,
                turn.end_reason.map(|e| e.as_str()),
                turn.last_finish.map(|f| f.as_str()),
                turn.error,
                turn.usage
                    .as_ref()
                    .and_then(|u| serde_json::to_string(u).ok()),
            ],
        )?;

        let turn_seq = tx.last_insert_rowid();

        // 这轮有哪些 `call_id` **真的**落了流水 —— 决定 `tool_calls` 能不能只存指针。
        //
        // ⚠️ 不能假定「消息里声明的就一定在流水里」：
        //    `tool_audit.rs` 里 `record_tool_start` 失败只记日志不中断；
        //    模型返回了 `tool_calls` 但工具没执行（`ToolStart` 根本没发）也会缺行。
        let known_calls: std::collections::HashSet<String> = {
            let mut s = tx.prepare(
                "SELECT call_id FROM chat_tool_call WHERE agent_id = ?1 AND turn_id = ?2",
            )?;
            let it = s.query_map(params![turn.agent_id, turn.id], |r| r.get::<_, String>(0))?;
            it.collect::<rusqlite::Result<_>>()?
        };

        {
            let mut stmt = tx.prepare(
                "INSERT INTO chat_message
                     (turn_seq, seq, role, content, parts, reasoning, tool_calls, tool_call_id, origin)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for (i, m) in turn.messages.iter().enumerate() {
                // 空 vec 存 NULL（省空间，且读回来语义一样）
                let parts = to_json_or_null(&m.parts)?;
                let tool_calls = tool_calls_json(&m.tool_calls, &known_calls)?;
                // `None` 存 NULL —— 「不知道」如实落到库里，不编一个值。
                let origin = m.origin.map(|o| match o {
                    ChatOrigin::User => "user",
                    ChatOrigin::Injected => "injected",
                });
                stmt.execute(params![
                    turn_seq,
                    i as i64,
                    m.role.as_str(),
                    m.content,
                    parts,
                    m.reasoning,
                    tool_calls,
                    m.tool_call_id,
                    origin,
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

/// `tool_calls` 列落盘：**能只存指针就只存指针**。
///
/// # 两种形状
///
/// | 情况 | 存什么 | 读的时候 |
/// |---|---|---|
/// | 每个 `call_id` 都在流水里 | `[{"id":…,"name":…}]` | [`TOOL_CALLS_EXPR`] join 回来 |
/// | 有 `call_id` 不在流水里 | **全文**（`id` + `name` + `arguments`） | `COALESCE` 从存储拿 |
///
/// # ⚠️⚠️ 为什么不能无条件只存指针
///
/// 「消息里声明的调用」不保证「流水里有那行」—— 两条真实路径：
///
/// 1. `tool_audit.rs` 里 `record_tool_start` 失败只 `tracing::error!`，不中断
/// 2. 模型返回了 `tool_calls` 但工具**没执行**（`ToolStart` 事件根本没发）
///
/// 对这种孤儿引用若也剥掉 `arguments`，读的时候 join 不到 ⇒ `null` ⇒
/// `ChatToolCall.arguments` 是 `String`，serde 直接报错 ⇒ **整轮历史读不出来**。
///
/// ⇒ 判据：**去重只发生在「确定有副本」的地方**。
/// 少省几行不可惜，丢了一轮历史才可惜。
///
/// # ⚠️ 别把 `arguments` 无条件加回来
///
/// 加回来就回到「同一事实存两份」：改一处不等于全改，两份副本永远会漂。
fn tool_calls_json(
    calls: &[ChatToolCall],
    known: &std::collections::HashSet<String>,
) -> Result<Option<String>, DbError> {
    /// 落盘形状。字段名必须和 [`ChatToolCall`] 一致 ——
    /// [`TOOL_CALLS_EXPR`] 按 `$.id` / `$.name` 取值。
    #[derive(serde::Serialize)]
    struct Ref<'a> {
        id: &'a str,
        name: &'a str,
    }

    if calls.is_empty() {
        return Ok(None);
    }

    let json = if calls.iter().all(|c| known.contains(&c.id)) {
        let refs: Vec<Ref<'_>> = calls
            .iter()
            .map(|c| Ref {
                id: &c.id,
                name: &c.name,
            })
            .collect();
        serde_json::to_string(&refs)
    } else {
        // 孤儿引用：保留全文（这是**降级但正确**，不是静默 ——
        // 读的时候 `COALESCE` 会优先用流水里的值，没流水才用这里的）。
        serde_json::to_string(calls)
    };
    json.map(Some)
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

/// 审计流水的**查询范围**。
///
/// ⚠️ 默认永远是 [`ToolCallScope::Agent`] —— `All` 只有调用方**显式**要才给。
/// 这不是「可选优化」，是这条查询的安全边界：不给 scope 就拿不到别人的流水。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCallScope<'a> {
    /// 只看这一个 agent（**默认**，也是 2026-11-25 之前的唯一行为）
    Agent(&'a str),
    /// 全库所有 agent —— 每行都带 `agent_id`，否则分不清谁是谁
    All,
}

/// 往 WHERE **片段**上接一个条件：**第一个用 `WHERE`，之后都用 `AND`**。
///
/// ⚠️ 只用于 [`build_filter`] 那种**从空串开始**的片段。判断依据是
/// `sql.is_empty()` —— 传一段已经以 `SELECT ...` 开头的完整 SQL 进来，
/// 它必然判成「已经有 WHERE 了」，拼出 `FROM chat_tool_call AND seq < ?1`。
///
/// ⚠️⚠️ 这不是假想：2026-11-25 我第一版就是这么用的，被
/// `all_scope_pages_by_seq_without_gaps_or_repeats` 当场抓住（`near "AND": syntax error`）。
/// 那次能抓住纯属运气 —— `all_scope_with_a_filter_and_cursor_still_pages`
/// （带 name 筛选）同时绿着，因为它的 `filter_sql` 非空，裸 `AND` 恰好对。
/// ⇒ **「无筛选 + 有 cursor」才是这个坑的区分点**，两条少一条都拓不到。
fn push_condition(sql: &mut String, clause: &str) {
    sql.push_str(if sql.is_empty() { " WHERE " } else { " AND " });
    sql.push_str(clause);
}

/// 列某个 agent 的工具调用流水（**新的在前**）。
///
/// ⭐ 这是 [`list_tool_calls_scoped`] 的薄包装：`scope` 恒为
/// [`ToolCallScope::Agent`]，行为和 2026-11-25 之前**逐字节相同**。
///
/// 留着它不是为了兼容 —— 是「只看自己」这个形态占了绝大多数调用点
/// （界面侧、40 多条测试），让它们不必写 `ToolCallScope::Agent(..)`。
///
/// # 参数
///
/// 筛选条件全在 [`ToolCallQuery`] 里（`name` / `ok` / `q` / `from` / `to` /
/// `limit` / `cursor`）。`limit` 为 `None` 时用 [`AUDIT_PAGE_SIZE`]，超
/// [`AUDIT_MAX_PAGE_SIZE`] 会被夹并在 `status` 里如实报。
pub fn list_tool_calls(
    db: &Db,
    agent_id: &str,
    q: &ToolCallQuery,
) -> Result<ToolCallPage, DbError> {
    list_tool_calls_scoped(db, ToolCallScope::Agent(agent_id), q)
}

/// 列工具调用流水（**新的在前**），范围由 `scope` 决定。
///
/// # ⚠️ `scope = All` 时 `status.scanned` 的语义变了
///
/// `scanned` 是「不带任何筛选的总数」：
///
/// | scope | `scanned` |
/// |---|---|
/// | `Agent(id)` | **这个 agent** 一共多少条 |
/// | `All` | **全库**一共多少条 |
///
/// ⇒ 拿 `scanned` 算「我这个 agent 的覆盖率」时，跨 agent 那次不能直接用。
///
/// # ⚠️ 每行必定带 `agent_id`
///
/// [`ToolCallBrief::agent_id`] 在 `Agent` 下也填（就是那一个 id），
/// 但只有 `All` 下它是**必需**的 —— 没有它，几十行流水分不清是谁的，
/// 会把别人删的东西写进「我干过什么」的叙事里。
pub fn list_tool_calls_scoped(
    db: &Db,
    scope: ToolCallScope<'_>,
    q: &ToolCallQuery,
) -> Result<ToolCallPage, DbError> {
    // ── 切片参数：默认 / clamp / **如实记账**（§9.4：不静默夹）──
    let limit_requested = q.limit.filter(|n| *n > 0);
    let limit_applied = limit_requested
        .unwrap_or(AUDIT_PAGE_SIZE)
        .min(AUDIT_MAX_PAGE_SIZE);

    db.with(|conn| {
        // ── ① 筛选条件（**参数化，绝不拼值**）──
        //
        // ⚠️ `cursor` 不在这里 —— 它只是「从哪往后看」，不该影响 matched 总数。
        let (filter_sql, filter_binds) = build_filter(scope, q);

        // ── ② matched：**符合条件的一共多少**（不含 cursor）──
        let matched: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM chat_tool_call{filter_sql}"),
            rusqlite::params_from_iter(filter_binds.iter()),
            |r| r.get(0),
        )?;

        // ── ③ scanned：不带任何筛选的总数 ──
        //
        // ⭐ 没有它，agent 分不出「真的只有 12 条」和「筛条件太窄了」。
        // ⚠️ `All` 下这里是**全库**总数，不是「某个 agent 的」—— 见函数文档。
        //    语义变了就得在文档里说，否则调用方会拿它算错覆盖率。
        let scanned: i64 = match scope {
            ToolCallScope::Agent(id) => conn.query_row(
                "SELECT COUNT(*) FROM chat_tool_call WHERE agent_id = ?1",
                [id],
                |r| r.get(0),
            )?,
            ToolCallScope::All => {
                conn.query_row("SELECT COUNT(*) FROM chat_tool_call", [], |r| r.get(0))?
            }
        };

        // ── ④ 主查询：**多取一条**用来判断 has_more（比再跑一次 COUNT 便宜）──
        //
        // ⚠️⚠️ 排序是 `seq DESC`，**不是** `started_at DESC, turn_id, iter`。
        //   后者定不住一行（实测 54 条只有 39 个不同时间戳；同轮同 iter 最多 5 条）
        //   ⇒ 翻页必然重复/漏，且不报错。
        let mut sql = format!(
            "SELECT seq, agent_id, turn_id, call_id, iter, name, arguments,
                    ok, elapsed_ms, detail, result_size, started_at
               FROM chat_tool_call{filter_sql}"
        );
        let mut binds = filter_binds;
        if let Some(cursor) = q.cursor {
            // ⚠️⚠️ 这里**不能**用 `push_condition` —— 它判的是「片段是否为空」，
            //    而 `sql` 此时已经以 `SELECT ...` 开头了，永远非空，会拼出
            //    `FROM chat_tool_call AND seq < ?1`（语法错误）。
            //
            // ⇒ 得看 **`filter_sql`**（那个片段）空不空：
            //    `scope = All` 且一个筛选都没给时它是空串，cursor 得自己起个 WHERE。
            let sep = if filter_sql.is_empty() {
                " WHERE "
            } else {
                " AND "
            };
            sql.push_str(&format!("{sep}seq < ?{}", binds.len() + 1));
            binds.push(rusqlite::types::Value::Integer(cursor));
        }
        sql.push_str(&format!(" ORDER BY seq DESC LIMIT ?{}", binds.len() + 1));
        binds.push(rusqlite::types::Value::Integer(limit_applied as i64 + 1));

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(binds.iter()), |r| {
                let arguments: String = r.get("arguments")?;
                let args_size = arguments.len();
                let ok: Option<i64> = r.get("ok")?;
                Ok(ToolCallBrief {
                    seq: r.get("seq")?,
                    agent_id: r.get("agent_id")?,
                    turn_id: r.get("turn_id")?,
                    call_id: r.get("call_id")?,
                    iter: r.get::<_, i64>("iter")? as u32,
                    name: r.get("name")?,
                    // ⚠️ 三态：NULL 保持 None，不是 false
                    ok: ok.map(|v| v != 0),
                    detail: r.get("detail")?,
                    elapsed_ms: r.get("elapsed_ms")?,
                    result_size: r.get("result_size")?,
                    started_at: r.get("started_at")?,
                    args_preview: preview(&arguments, ARGS_PREVIEW_BYTES),
                    args_size,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        // ── ⑤ 切掉「多取的那一条」，算出 has_more / next_cursor ──
        let has_more = rows.len() > limit_applied;
        let mut items = rows;
        items.truncate(limit_applied);
        let next_cursor = if has_more {
            items.last().map(|i| i.seq)
        } else {
            None
        };

        Ok(ToolCallPage {
            status: AuditStatus {
                matched,
                scanned,
                returned: items.len(),
                has_more,
                limit_requested,
                limit_applied,
            },
            items,
            next_cursor,
        })
    })
}

/// 拼审计列表的 WHERE（不含 cursor）+ 它的绑定值。
///
/// ⚠️ **只拼 SQL 结构，不拼值** —— 每个动态值都走占位符。
///
/// ⚠️ `scope = All` 且无任何筛选条件时**返回空串**，下游接 cursor 的地方
/// 必须走 [`push_condition`]，不能裸 `AND`。
fn build_filter(
    scope: ToolCallScope<'_>,
    q: &ToolCallQuery,
) -> (String, Vec<rusqlite::types::Value>) {
    use rusqlite::types::Value;

    // ⚠️ 不维护一个手写的 `n` 计数器 —— 那是「忘加一次就静默错位」的形状。
    //    每次从 `binds.len()` 现算，加条件时**结构上**不可能错。
    let mut sql = String::new();
    let mut binds: Vec<Value> = Vec::new();

    // ⚠️ `All` 这里**什么都不加** —— 不是「加了再删」，是根本没有这一段。
    if let ToolCallScope::Agent(id) = scope {
        push_condition(&mut sql, "agent_id = ?1");
        binds.push(Value::Text(id.to_owned()));
    }

    if let Some(name) = &q.name {
        let n = binds.len() + 1;
        push_condition(&mut sql, &format!("name = ?{n}"));
        binds.push(Value::Text(name.clone()));
    }

    // ⚠️ 三态筛选：`Failed` 不能把 `NULL` 一起捞进来（那两件事意义相反）
    match q.ok {
        Some(OkFilter::Succeeded) => push_condition(&mut sql, "ok = 1"),
        Some(OkFilter::Failed) => push_condition(&mut sql, "ok = 0"),
        Some(OkFilter::Pending) => push_condition(&mut sql, "ok IS NULL"),
        None => {}
    }

    if let Some(kw) = &q.q {
        // ⚠️ **子串匹配**，不是语义搜索（description 里必须写清）
        //    同一个占位符用三次（SQLite 允许 `?N` 重复引用同一个绑定值）
        let n = binds.len() + 1;
        let like = format!("%{kw}%");
        push_condition(
            &mut sql,
            &format!("(name LIKE ?{n} OR arguments LIKE ?{n} OR IFNULL(detail, '') LIKE ?{n})"),
        );
        binds.push(Value::Text(like));
    }

    // ⚠️ 闭区间；`started_at` 是 ISO 8601（带 Z），**字符串比较即可**
    if let Some(from) = &q.from {
        let n = binds.len() + 1;
        push_condition(&mut sql, &format!("started_at >= ?{n}"));
        binds.push(Value::Text(from.clone()));
    }
    if let Some(to) = &q.to {
        let n = binds.len() + 1;
        push_condition(&mut sql, &format!("started_at <= ?{n}"));
        binds.push(Value::Text(to.clone()));
    }

    (sql, binds)
}

/// 摘一段预览；**被截了就明说**（末尾加 `…`，并让调用方给出原始大小）。
fn preview(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    // ⚠️ 按字符边界切，别切断 UTF-8（中文 3 字节，硬切会 panic）
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// 「工具调用 + 结果正文」的 JOIN 形状 —— **只此一处**。
///
/// 用的地方：[`dump_day`]（结果落档）和 [`get_tool_call_with_result`]（界面详情）。
/// 抽出来的理由：这两处的 SQL 一旦各写一份，改一处忘另一处就会**静默漂** ——
/// 而漂出来的症状是「档里有、界面上没有」，很难往 SQL 上想。
///
/// ## ⚠️ 两个 JOIN 都必须是 LEFT，一个都不能改成 INNER
///
/// | 若改成 INNER | 后果 |
/// |---|---|
/// | `chat_turn` | 轮次**还在跑**的调用**整条查不出来**（`chat_turn` 是 TurnEnd 才写）|
/// | `chat_message` | 结果没写的调用消失 —— 而「没写」正是最需要看见的事实 |
///
/// 实测（2026-11-24，#387，真库）：37104 条调用里有 **238 条** `chat_turn` 行还不存在。
/// 改成 INNER 之后这 238 条在界面上就是「不存在」，而不是「还没写完」。
///
/// 第二行那个 `t.agent_id = c.agent_id` 是**安全隔离**：
/// 没有它，A 的 turn 能与 B 的 call 拼上，`seq` 一撞就串号。
///
/// ## ⚠️⚠️ 「这一轮收尾了没」的判据是 **`t.id` 在不在**，不是 `t.end_reason`
///
/// `end_reason` 的 NULL 有**两个不同含义**（写清楚在 `chat_log_hook::EndReason`）：
///
/// | 实际 | 落库 `end_reason` |
/// |---|---|
/// | 正常跑完 | **NULL** |
/// | 中断 / 超迭代 / 失败 | `'aborted'` / `'max_iterations'` / `'failed'` |
/// | 不知道怎么结束的（settle 没跑）| **NULL** |
///
/// ⇒ 拿 `end_reason IS NOT NULL` 当「收尾了」会**把每一个正常完成的轮次都判成「还没收尾」**，
/// 于是所有正常结果都被说成「还没写」。我第一版就是这么写的，
/// 直到在 `chat_log_hook.rs` 读到那张表才改（#387 实修记录）。
///
/// 真正的判据：`append_turn` 就跑在 TurnEnd hook 里 ⇒ **turn 行存在 = 已经 TurnEnd**。
const TOOL_CALL_RESULT_JOIN: &str = "\
   FROM chat_tool_call c
   LEFT JOIN chat_turn    t ON t.id = c.turn_id   AND t.agent_id = c.agent_id
   LEFT JOIN chat_message m ON m.turn_seq = t.seq AND m.tool_call_id = c.call_id
                               AND m.role = 'tool'";

/// 重建完整 `tool_calls` 的 SQL 表达式（`chat_message` 侧）。
///
/// # 干什么
///
/// `chat_message.tool_calls` 落盘只有 `[{"id":…,"name":…}]`（v7 起，见 [`V7`]），
/// 这里把 `arguments` 从 `chat_tool_call` 按 `call_id` join 回来，
/// 在 **SQL 层**重建出和 v7 之前**逐字节相同**的 JSON。
///
/// ⇒ [`row_to_message`] 一行不用改，消费方（`ChatMessage.tool_calls`）也不变。
///
/// # ⚠️ 引用方必须把 `chat_message` 别名成 `m`
///
/// 表达式里用了 `m.turn_seq`。
///
/// # ⚠️ 三列 join 条件都是必需的 —— 不是为了更严格，是索引必需
///
/// `(agent_id, turn_id, call_id)` 正好是 `chat_tool_call` 唯一索引的列序。
/// 少一列就退化成全表扫描：实测把 `c.turn_id = t2.id` 写成 `= t2.seq` 后，
/// 全库验证从秒级涨到 120 s 超时。
///
/// # ⚠️ `COALESCE` 是给「v7 迁移还没跑完的旧库」兜底，不是给 join 失败兜底
///
/// 旧行里还有 `arguments`，新行里没有。两种都能读 = 可以逐步迁移。
/// 但**新行 join 不到**时 `COALESCE` 拿到 `NULL` ⇒
/// `ChatToolCall.arguments` 是 `String` 不是 `Option`，serde 反序列化直接报错。
/// 那是想要的行为：静默给空串等于把「查不了」伪装成「没参数」。
const TOOL_CALLS_EXPR: &str = "(SELECT json_group_array(json_object(
            'id',        json_extract(j.value, '$.id'),
            'name',      COALESCE(c.name,      json_extract(j.value, '$.name')),
            'arguments', COALESCE(c.arguments, json_extract(j.value, '$.arguments'))))
       FROM json_each(m.tool_calls) j
       LEFT JOIN chat_turn      t2 ON t2.seq     = m.turn_seq
       LEFT JOIN chat_tool_call c  ON c.call_id  = json_extract(j.value, '$.id')
                                 AND c.agent_id = t2.agent_id
                                 AND c.turn_id  = t2.id)";

/// 一条调用 **+ 结果正文**（**界面**详情抽屉用，不是 agent 侧 tool）。
///
/// # ⚠️ 为什么不做进 [`get_tool_call`]
///
/// `get_tool_call` 的生产消费者是 `legion_audit_detail`，而 `docs/tool-design.md`
/// §9.5 定死了「详情 tool 只给参数全文、**不含结果正文**」（结果走调档）。
/// 如果直接往共用结构上挂 `result`，agent 一次详情就会吃到几 MB。
///
/// 所以这里是**同一份数据的另一种投影**（issue #387 A4），各走各的门。
pub fn get_tool_call_with_result(
    db: &Db,
    agent_id: &str,
    seq: i64,
) -> Result<Option<ToolCallWithResult>, DbError> {
    let sql = format!(
        "SELECT c.agent_id, c.turn_id, c.call_id, c.iter, c.name, c.arguments,
                c.ok, c.elapsed_ms, c.detail, c.result_size, c.started_at,
                m.content AS result,
                (t.id IS NOT NULL) AS turn_ended
         {TOOL_CALL_RESULT_JOIN}
         WHERE c.agent_id = ?1 AND c.seq = ?2"
    );
    db.with(|conn| {
        let row = conn
            .query_row(&sql, params![agent_id, seq], |r| {
                let ok: Option<i64> = r.get("ok")?;
                Ok(ToolCallWithResult {
                    call: ToolCallRecord {
                        agent_id: r.get("agent_id")?,
                        turn_id: r.get("turn_id")?,
                        call_id: r.get("call_id")?,
                        iter: r.get::<_, i64>("iter")? as u32,
                        name: r.get("name")?,
                        arguments: r.get("arguments")?,
                        ok: ok.map(|v| v != 0),
                        elapsed_ms: r.get("elapsed_ms")?,
                        detail: r.get("detail")?,
                        result_size: r.get("result_size")?,
                        started_at: r.get("started_at")?,
                    },
                    result: r.get("result")?,
                    turn_ended: r.get::<_, i64>("turn_ended")? != 0,
                })
            })
            .optional()?;
        Ok(row)
    })
}

/// 读一条工具调用的**全文**（详情的活，列表不给全文）。
///
/// # ⚠️ 按 `seq` 取，**不按 agent 过滤**（2026-11-25 煊拍板，见 #950）
///
/// `seq` 是 `AUTOINCREMENT` 主键，**全库唯一** ⇒ 不存在串号。
///
/// 曾经这里是 `WHERE agent_id = ?1 AND seq = ?2`，理由是「A 的界面能读到 B 的
/// 工具流水」。那个理由在 [`list_tool_calls_scoped`] 支持 [`ToolCallScope::All`]
/// 之后**不再成立**：想看别人的流水，列表里已经能拿到 `seq` 和 `agent_id`，
/// 详情只是展开同一条。多要一个 `scope` 参数就是多一个调用方会漏传的地方 ——
/// 靠纪律兜，不是靠结构。
///
/// ⭐ 返回体里的 `agent_id` 是**这条记录的属主**，不是调用者。跨 agent 取时
/// 靠它分辨是谁。
///
/// ⭐ **不含结果正文** —— 要那个用 [`get_tool_call_with_result`]。
pub fn get_tool_call(db: &Db, seq: i64) -> Result<Option<ToolCallRecord>, DbError> {
    db.with(|conn| {
        let row = conn
            .query_row(
                "SELECT agent_id, turn_id, call_id, iter, name, arguments,
                        ok, elapsed_ms, detail, result_size, started_at
                   FROM chat_tool_call
                  WHERE seq = ?1",
                params![seq],
                |r| {
                    let ok: Option<i64> = r.get("ok")?;
                    Ok(ToolCallRecord {
                        agent_id: r.get("agent_id")?,
                        turn_id: r.get("turn_id")?,
                        call_id: r.get("call_id")?,
                        iter: r.get::<_, i64>("iter")? as u32,
                        name: r.get("name")?,
                        arguments: r.get("arguments")?,
                        ok: ok.map(|v| v != 0),
                        elapsed_ms: r.get("elapsed_ms")?,
                        detail: r.get("detail")?,
                        result_size: r.get("result_size")?,
                        started_at: r.get("started_at")?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    })
}

// ───────────────────── “调档”：一天一档 ─────────────────────

/// 一天的档 —— 「调档」的产物。
///
/// ## ⚠️ 内容在这里，落盘是调用方的事
///
/// 本模块的第一条纪律是「**SQL 只有这一处**」。写文件、建目录、
/// 决定放哪个盘 —— 都不是仓储的事，所以 [`DayDump::content`] 只给出**该写什么**，
/// 不给出**写到哪**。
///
/// ## ⚠️ 为什么是「一天一个文件」而不是「一次调用一个文件」
///
/// 实测（2026-11-20，adai）：一天 825 条 / 1.37 MB（结果正文）。碎成一文件一条就是 825 个文件
/// ⇒ agent 要一个个开，而且 **不能跳着 grep**。一天一个文件之后：
///
/// ```text
/// grep -n '^## '       → 这一天的全部调用（索引）
/// grep -n 'seq=12345'  → 直接跳到那一条
/// read offset=N limit=200 → 只看那一段
/// ```
///
/// 所以「一天」是**最小粒度，也是唯一粒度** —— 不做时间段、不做分页、
/// 不做摘要。多一个粒度就多一条「什么时候用哪个」的规则要 agent 猜。
pub struct DayDump {
    /// 本地日期（`YYYY-MM-DD`）
    pub date: String,
    /// 切天用的时区偏移（分钟，东八区 = 480）
    pub tz_offset_minutes: i32,
    /// 这一天多少条
    pub calls: usize,
    /// 结果正文一共多少字节
    pub result_bytes: usize,
    /// **有过但没了**的条数（有结果、但正文不在）
    pub missing: usize,
    /// **本来就没有**的条数（调用没跑完 —— `ok IS NULL` 且无正文）
    ///
    /// ⚠️ 跟 `missing` **是两件事**，不能合并（同一个病：`Ok(None)` 和 `Err` 不同）。
    /// 前者是「数据丢了」，后者是「本来就没有」。
    pub unfinished: usize,
    /// 档的全文（就是该落盘的内容）
    pub content: String,
}

/// 把**某一天**的工具调用连结果全文一起取出来。
///
/// # 参数
///
/// - `day`：**本地**日期。切天的边界由 `tz_offset_minutes` 算
/// - `tz_offset_minutes`：本地时区偏移（东八区 = 480）
///
/// # ⚠️ 为什么日期和时区是两个参数，而不是一个「今天」
///
/// 「今天」是**执行层的事实**（它跑在哪台机器上），不是仓储的事实。
/// 仓储只回答「给定日期和偏移，有哪些记录」—— 这样测试能固定偏移，
/// 不会因为 CI 跑在 UTC、开发机跑在 +8 而红绿不同。
/// 这个坑 `days_with_turns` 已经踩过（那边是前端传偏移），同一个约定。
///
/// # ⚠️ 时区算错不会报错，只会让日子错一格
///
/// 真实库里 `started_at` 存的是 **UTC**（`2026-11-20T02:48:55.927Z`）。
/// 按 UTC 切天：本地 11-20 早上 08:00 之前的记录会全部落进 11-19。
/// agent 说「昨天」，拿到的其实是「前天下午 4 点到昨天下午 4 点」——
/// **有条数、有内容，就是日子不对**，比崩溃难查得多。
///
/// ⇒ 边界用 Rust 算（`chrono`），不用 SQL 的 `date(..., '+480 minutes')`：
/// 字符串范围比较能吃到 [`V6`] 那条索引，而 `date(列)` 会包一层函数、
/// 把索引变成扫表。
pub fn dump_day(
    db: &Db,
    agent_id: &str,
    day: NaiveDate,
    tz_offset_minutes: i32,
) -> Result<DayDump, DbError> {
    use chrono::FixedOffset;

    let offset = FixedOffset::east_opt(tz_offset_minutes * 60)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC 偏移恒存在"));
    let (lo, hi) = day_bounds_utc(day, tz_offset_minutes);

    db.with(|conn| {
        // ⚠️ LEFT JOIN：**不允许**变成 INNER JOIN。
        //    孤儿（有调用记录、没有结果消息）必须**出现在档里并标出原因**，
        //    不能“查不到就静默消失” —— 那会让 agent 以为「这条没输出」。
        let mut stmt = conn.prepare(&format!(
            "SELECT c.seq, c.name, c.ok, c.arguments, c.result_size, c.started_at,
                    m.content AS result
               {TOOL_CALL_RESULT_JOIN}
              WHERE c.agent_id = ?1
                AND c.started_at >= ?2 AND c.started_at < ?3
              ORDER BY c.seq ASC"
        ))?;

        struct CallRow {
            seq: i64,
            name: String,
            ok: Option<i64>,
            arguments: String,
            local_time: String,
            /// 调用当时声明的结果字节数（`result_size`）—— 孤儿时用来说「有过，多大」
            declared_size: Option<i64>,
            result: Option<String>,
        }

        let rows = stmt
            .query_map(params![agent_id, lo, hi], |r| {
                let started_at: String = r.get("started_at")?;
                // 解析不了**不报错**——改成档里一行看得见的标记。
                // ⚠️ 一条脏数据不该让「整天的档」都用不了；但也不能静默当成空。
                let local_time = DateTime::parse_from_rfc3339(&started_at)
                    .map(|t| t.with_timezone(&offset).format("%H:%M:%S").to_string())
                    .unwrap_or_else(|_| format!("<时间解析不了：{started_at}>"));
                Ok(CallRow {
                    seq: r.get("seq")?,
                    name: r.get("name")?,
                    ok: r.get("ok")?,
                    arguments: r.get("arguments")?,
                    local_time,
                    declared_size: r.get("result_size")?,
                    result: r.get("result")?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut result_bytes = 0usize;
        let mut missing = 0usize;
        let mut unfinished = 0usize;
        let mut content = String::with_capacity(rows.len() * 640);

        let date_str = day.format("%Y-%m-%d").to_string();
        let tz_label = format!(
            "UTC{:+}:{:02}",
            tz_offset_minutes / 60,
            (tz_offset_minutes % 60).abs()
        );
        content.push_str(&format!(
            "# {agent_id} @ {date_str}（本地时间 {tz_label}）—— {} 条工具调用\n",
            rows.len()
        ));
        content.push_str(&format!(
            "# 生成于 {} —— 这是**缓存**，库才是真相源，下次调会重新生成\n",
            Local::now().format("%Y-%m-%d %H:%M:%S")
        ));
        content.push_str("# 列全部：grep -n '^## '   跳一条：grep -n 'seq=12345'\n");
        content.push_str("# ⚠️ 结果缺失的条目会**写明原因**——不是「它没输出」。\n\n");

        for row in &rows {
            let verdict = match (row.ok, row.result.as_ref()) {
                (Some(1), Some(_)) => "ok".to_string(),
                (Some(0), Some(_)) => "failed".to_string(),
                (Some(_), Some(_)) => "ok(非 0/1 值)".to_string(),
                (None, Some(_)) => "pending".to_string(),
                (None, None) => {
                    unfinished += 1;
                    "⚠️ 没有结果（调用没跑完 / 被中断——本来就没有输出）".to_string()
                }
                (Some(_), None) => {
                    missing += 1;
                    // 带上当时声明的字节数：让「有过」是个具体的事实，不是猜
                    match row.declared_size {
                        Some(n) => {
                            format!("⚠️ 结果丢了（当时声明 {n}B，正文不在——这一轮没落盘就中断了）")
                        }
                        None => {
                            "⚠️ 结果丢了（这一轮没落盘就中断了——有过，但找不回来了）".to_string()
                        }
                    }
                }
            };

            match row.result.as_deref() {
                Some(s) => {
                    result_bytes += s.len();
                    content.push_str(&format!(
                        "## seq={} {} {} {verdict} {}B\n",
                        row.seq,
                        row.name,
                        row.local_time,
                        s.len()
                    ));
                }
                None => {
                    content.push_str(&format!(
                        "## seq={} {} {} {verdict}\n",
                        row.seq, row.name, row.local_time
                    ));
                }
            }
            content.push_str(&format!("args: {}\n", row.arguments));
            if let Some(s) = row.result.as_deref() {
                content.push_str("result:\n");
                content.push_str(s);
                if !s.ends_with('\n') {
                    content.push('\n');
                }
            }
            content.push('\n');
        }

        Ok(DayDump {
            date: date_str,
            tz_offset_minutes,
            calls: rows.len(),
            result_bytes,
            missing,
            unfinished,
            content,
        })
    })
}

/// 这个 agent **哪些天有记录**（最近的在前）—— 给「那天是空的」时指路。
///
/// ## ⚠️ 为什么必须给这个
///
/// 只回一句「这一天没有记录」，agent 不知道是「那天真没干活」还是
/// 「日期算错了 / 时区算错了」。它就会接着猜别的日子，一次猜一天。
/// 把**有记录的日子**摆出来，一次就到位。
///
/// 判据来源：`memory_status` 的「最近哪些天没有记忆」是同一个形状 ——
/// **先让它看见洞，它才会去填。**
pub fn days_with_calls(
    db: &Db,
    agent_id: &str,
    tz_offset_minutes: i32,
    limit: usize,
) -> Result<Vec<(String, usize)>, DbError> {
    let modifier = format!("{tz_offset_minutes:+} minutes");
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT date(started_at, ?2) AS d, COUNT(*) AS n
               FROM chat_tool_call
              WHERE agent_id = ?1
              GROUP BY d
              ORDER BY d DESC
              LIMIT ?3",
        )?;
        let rows = stmt
            .query_map(params![agent_id, modifier, limit as i64], |r| {
                Ok((r.get::<_, String>("d")?, r.get::<_, i64>("n")? as usize))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

// ───────────────── 调档：一天的**聊天记录** ─────────────────

/// 把「本地的一天」换算成 `started_at` 的 UTC 字符串区间 `[lo, hi)`。
///
/// ## ⚠️ 为什么抽成一个函数（2026-11-21）
///
/// 这个换算是**切天的唯一判据**。抽之前它只写在 [`dump_day`] 里，
/// 再加一份（聊天记录档）就得抄第二遍 —— 而「同一件事写两处」的代价
/// 刚刚付过一次学费：`memory_tools` 的测试 seed 用 UTC 日界、查询用本地日界，
/// 于是每天本地 00:00–08:00 那 1/3 的时间里测试必红（issue #778）。
///
/// ⇒ 判据**只写一处**，两份档（工具 / 对话）共用。
fn day_bounds_utc(day: NaiveDate, tz_offset_minutes: i32) -> (String, String) {
    use chrono::Duration;
    let start_local = day.and_hms_opt(0, 0, 0).expect("00:00:00 恒合法");
    // ⚠️ 用「本地零点减偏移」而不是「UTC 零点」—— 两者相差几小时就是切错天
    let start_utc = start_local - Duration::minutes(tz_offset_minutes as i64);
    let end_utc = start_utc + Duration::days(1);
    // ⚠️ 定长前缀格式：`started_at` 实测全部是 `YYYY-MM-DDTHH:MM:SS.mmmZ`（24 字符），
    //    所以**字符串比较就是时间比较**，而且吃得下索引。
    (
        start_utc.format("%Y-%m-%dT%H:%M:%S").to_string(),
        end_utc.format("%Y-%m-%dT%H:%M:%S").to_string(),
    )
}

/// 一天的聊天记录档 —— 「我们**说了**什么」。
///
/// ## ⚠️ 为什么要跟 [`DayDump`]（工具调用的档）**开两份**，而不是合成一份
///
/// 两个问题不一样，而且体积差一个量级：
///
/// | | [`DayDump`]（`legion_audit_dump`） | `ChatDayDump`（`legion_chat_dump`） |
/// |---|---|---|
/// | 回答 | 我**干了**什么 | 我们**说了**什么 |
/// | 带正文的 | 工具结果 + 完整参数 | user / assistant 的话 + 思考 |
/// | 工具那部分 | **全文** | 只有指针（`audit seq=N`） |
/// | 真库一天（adai 11-20） | 1.77 MB | ≈ 0.9 MB |
///
/// ⚠️ **重叠的部分只存一份**：工具结果正文是聊天记录体积的 90.9%
/// （`chat_message` 实测 24,014 条 tool = 27.99M 字符 / 30.82M），
/// 两边都落就是同一个字节存两遍，而且**两份必然漂**。
/// ⇒ 会话档里一次工具调用只留「名字 + 参数预览 + `audit seq=N`」，
///   要全文就跨一步：`grep -n 'seq=N' <那天的 audit 档>`。
///
/// ## ⚠️ 为什么思考（`reasoning`）**全文进档**
///
/// 实测它比正文还长得多（11-20：assistant 正文 108,833 字符 / 思考 750,284 字符 ——
/// **7 倍**）。看着像噪声，但它正是「我当时为什么这么判」的唯一记录，
/// 而那是翻聊天记录时最常问的问题。
///
/// ⇒ 不截断（截断 = 不可逆地丢掉信息），改成**可过滤**：每一行思考都以 `> ` 打头，
/// `grep -v '^> '` 就是只看说出口的话。
pub struct ChatDayDump {
    /// 本地日期（`YYYY-MM-DD`）
    pub date: String,
    /// 切天用的时区偏移（分钟，东八区 = 480）
    pub tz_offset_minutes: i32,
    /// 这一天多少轮
    pub turns: usize,
    /// 这一天多少条消息
    pub messages: usize,
    /// 这一天多少次工具调用（**只有指针，没有正文**）
    pub calls: usize,
    /// 叙事正文（user + assistant 文本 + 思考）一共多少字节
    pub text_bytes: usize,
    /// 有调用记录、**结果消息不在**的条数（过了但没落盘就中断了）
    pub missing: usize,
    /// 有结果消息、**调用记录不在**的条数（工具事件那半丢了 —— 极少）
    pub orphan_results: usize,
    /// 带结构化片段（图片等）的消息条数 —— 那些内容**不在本档里**，只在库 / UI
    pub multimodal: usize,
    /// 档的全文（就是该落盘的内容）
    pub content: String,
}

/// 单行预览：压成一行 + 截到 `max_chars` 个字符（**字符，不是字节**）。
///
/// ⚠️ 必须按字符切：`&s[..120]` 切在中文中间会 panic（字节边界不在 char 上）。
fn one_line_preview(s: &str, max_chars: usize) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    let flat = flat.trim();
    let mut out: String = flat.chars().take(max_chars).collect();
    if flat.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/// 把**某一天**的聊天记录（每轮 + 每条消息 + 工具指针）取出来。
///
/// 参数语义同 [`dump_day`]：`day` 是**本地**日期，切天边界由 `tz_offset_minutes` 算。
///
/// ## ⚠️ 切天按**轮**的 `started_at`，不是按消息
///
/// `chat_message` **没有时间戳**（只有 `turn_seq`）—— 逐条消息的时刻本来就不存在，
/// 所以档里也不会给每条消息编一个时间：轮头有真时间，消息只按顺序排。
/// 凭空造一个「看起来很准」的时刻，比不给更糟。
///
/// ## ⚠️ 工具正文的归属：查 `chat_tool_call`，不信模型的消息
///
/// 模型声明的 `tool_calls`（助手消息里）和**真正跑了的**（`chat_tool_call`）是两件事：
/// 前者可能崩在中途。两边都要出现，且要能对上：
///
/// | 情况 | 档里怎么写 |
/// |---|---|
/// | 都有 | `### call bash 09:12:11 1.2 KB ok audit seq=24148` |
/// | 只有调用记录（结果没落盘） | 同上，但标 `⚠️ 结果没落盘` |
/// | 只有结果消息（流水丢了） | `### tool <id> ⚠️ 没有调用记录`，计进 `orphan_results` |
/// | 只有模型声明（流水也没有） | `### call <name> ⚠️ 没有调用记录` |
pub fn dump_chat_day(
    db: &Db,
    agent_id: &str,
    day: NaiveDate,
    tz_offset_minutes: i32,
) -> Result<ChatDayDump, DbError> {
    use chrono::FixedOffset;
    use std::collections::{HashMap, HashSet};

    let (lo, hi) = day_bounds_utc(day, tz_offset_minutes);
    let offset = FixedOffset::east_opt(tz_offset_minutes * 60)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC 偏移恒存在"));
    let date_str = day.format("%Y-%m-%d").to_string();

    db.with(|conn| {
        struct TurnHead {
            seq: i64,
            started_at: String,
            elapsed_ms: Option<i64>,
            end_reason: Option<String>,
            error: Option<String>,
        }
        struct MsgRow {
            turn_seq: i64,
            role: String,
            origin: Option<String>,
            content: String,
            reasoning: Option<String>,
            tool_calls: Option<String>,
            tool_call_id: Option<String>,
            has_parts: bool,
        }
        struct CallRow {
            turn_seq: i64,
            call_id: String,
            seq: i64,
            name: String,
            arguments: String,
            started_at: String,
            declared_size: Option<i64>,
            ok: Option<i64>,
            /// 结果消息真在（`chat_message` 里找得到）
            has_result: bool,
            result_len: usize,
        }

        impl CallLike for CallRow {
            fn name(&self) -> &str {
                &self.name
            }
            fn arguments(&self) -> &str {
                &self.arguments
            }
            fn seq(&self) -> i64 {
                self.seq
            }
            fn started_at(&self) -> &str {
                &self.started_at
            }
            fn ok(&self) -> Option<i64> {
                self.ok
            }
            fn has_result(&self) -> bool {
                self.has_result
            }
            fn result_len(&self) -> usize {
                self.result_len
            }
            fn declared_size(&self) -> Option<i64> {
                self.declared_size
            }
        }

        // ① 轮头（按轮切天）
        let mut stmt = conn.prepare(
            "SELECT seq, started_at, elapsed_ms, end_reason, error
               FROM chat_turn
              WHERE agent_id = ?1 AND started_at >= ?2 AND started_at < ?3
              ORDER BY seq ASC",
        )?;
        let turns = stmt
            .query_map(params![agent_id, lo, hi], |r| {
                Ok(TurnHead {
                    seq: r.get("seq")?,
                    started_at: r.get("started_at")?,
                    elapsed_ms: r.get("elapsed_ms")?,
                    end_reason: r.get("end_reason")?,
                    error: r.get("error")?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        // ② 消息（一条 SQL 按轮的范围取回，不逐轮查 —— 那是 N+1）
        // ⚠️ 这里已经有 `chat_turn t` 别名，而 [`TOOL_CALLS_EXPR`] 内部用 `t2`
        //    —— 两边不能撞名。
        let msg_sql = format!(
            "SELECT m.turn_seq, m.role, m.origin, m.content, m.reasoning,
                    {TOOL_CALLS_EXPR} AS tool_calls, m.tool_call_id, (m.parts IS NOT NULL) AS has_parts
               FROM chat_turn t
               JOIN chat_message m ON m.turn_seq = t.seq
              WHERE t.agent_id = ?1 AND t.started_at >= ?2 AND t.started_at < ?3
              ORDER BY t.seq ASC, m.seq ASC"
        );
        let mut stmt = conn.prepare(&msg_sql)?;
        let msgs = stmt
            .query_map(params![agent_id, lo, hi], |r| {
                Ok(MsgRow {
                    turn_seq: r.get("turn_seq")?,
                    role: r.get("role")?,
                    origin: r.get("origin")?,
                    content: r.get("content")?,
                    reasoning: r.get("reasoning")?,
                    tool_calls: r.get("tool_calls")?,
                    tool_call_id: r.get("tool_call_id")?,
                    has_parts: r.get::<_, i64>("has_parts")? != 0,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        // ③ 工具调用（**按轮** join，不按调用的 started_at —— 跨零点的那次调用
        //    属于它那一轮，两边切法不一致会让同一次调用在两天里各出现一次）
        let mut stmt = conn.prepare(
            "SELECT t.seq AS turn_seq, c.call_id, c.seq AS call_seq, c.name, c.arguments,
                    c.started_at, c.result_size, c.ok,
                    EXISTS(SELECT 1 FROM chat_message m
                            WHERE m.turn_seq = t.seq AND m.tool_call_id = c.call_id) AS has_result,
                    COALESCE((SELECT LENGTH(m.content) FROM chat_message m
                               WHERE m.turn_seq = t.seq AND m.tool_call_id = c.call_id), 0) AS result_len
               FROM chat_tool_call c
               JOIN chat_turn t ON t.id = c.turn_id AND t.agent_id = c.agent_id
              WHERE c.agent_id = ?1 AND t.started_at >= ?2 AND t.started_at < ?3
              ORDER BY c.seq ASC",
        )?;
        let calls = stmt
            .query_map(params![agent_id, lo, hi], |r| {
                Ok(CallRow {
                    turn_seq: r.get("turn_seq")?,
                    call_id: r.get("call_id")?,
                    seq: r.get("call_seq")?,
                    name: r.get("name")?,
                    arguments: r.get("arguments")?,
                    started_at: r.get("started_at")?,
                    declared_size: r.get("result_size")?,
                    ok: r.get("ok")?,
                    has_result: r.get::<_, i64>("has_result")? != 0,
                    result_len: r.get::<_, i64>("result_len")? as usize,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut calls_by_turn: HashMap<i64, Vec<CallRow>> = HashMap::new();
        for c in calls {
            calls_by_turn.entry(c.turn_seq).or_default().push(c);
        }
        let mut msgs_by_turn: HashMap<i64, Vec<MsgRow>> = HashMap::new();
        for m in msgs {
            msgs_by_turn.entry(m.turn_seq).or_default().push(m);
        }

        let mut text_bytes = 0usize;
        let mut missing = 0usize;
        let mut orphan_results = 0usize;
        let mut multimodal = 0usize;
        let mut calls_written = 0usize;
        let mut messages_written = 0usize;

        let tz_label = format!(
            "UTC{:+}:{:02}",
            tz_offset_minutes / 60,
            (tz_offset_minutes % 60).abs()
        );
        let mut content = String::with_capacity(turns.len() * 512);
        content.push_str(&format!(
            "# {agent_id} @ {date_str}（本地时间 {tz_label}）—— {} 轮\n",
            turns.len()
        ));
        content.push_str(&format!(
            "# 生成于 {} —— 这是**缓存**，库才是真相源（删了下次调会重新生成）\n",
            Local::now().format("%Y-%m-%d %H:%M:%S")
        ));
        content.push_str(
            "# 列轮次：grep -n '^## turn='\n\
             # 只说出口的话：grep -v '^> '（思考每一行都以 '> ' 打头）\n\
             # ⚠️ 别用 '^## ' 当索引 —— 消息正文里的 markdown 小标题也长这样。\n\
             # ⚠️ 工具**结果正文**不在本文件（占一天体积的九成）—— 每条给了 `audit seq=N`，\n\
             #    去同一天的 audit 档（legion_audit_dump）里 grep -n 'seq=N' 看全文。\n\n",
        );

        for turn in &turns {
            let turn_msgs = msgs_by_turn.get(&turn.seq);
            let turn_calls = calls_by_turn.get(&turn.seq);
            let n_calls = turn_calls.map(Vec::len).unwrap_or(0);

            // 轮头：时间 + 耗时 + 调用数 + **第一句人话**（索引要能一眼看懂这轮在干嘛）
            let started = local_hms(&turn.started_at, offset);
            let elapsed = match turn.elapsed_ms {
                Some(ms) => format!("{:.1}s", ms as f64 / 1000.0),
                // ⚠️ `None` = 不知道，不是 0 秒
                None => "?s".to_string(),
            };
            let preview = turn_msgs
                .and_then(|v| {
                    v.iter()
                        .find(|m| m.role == "user" && m.origin.as_deref() != Some("injected"))
                        .or_else(|| v.iter().find(|m| m.role == "user"))
                })
                .map(|m| one_line_preview(&m.content, 60))
                .unwrap_or_default();
            let mut head = format!(
                "## turn={} {started} {elapsed} {n_calls}次调用",
                turn.seq
            );
            if !preview.is_empty() {
                head.push_str(&format!(" 「{preview}」"));
            }
            if let Some(e) = &turn.end_reason {
                head.push_str(&format!(" end={e}"));
            }
            if let Some(e) = &turn.error {
                head.push_str(&format!(" ⚠️error={}", one_line_preview(e, 80)));
            }
            head.push('\n');
            content.push_str(&head);

            // ⚠️ 本轮已经写过的调用（按 `(轮, call_id)` 去重）——
            //    call_id 只在**轮内**唯一（模型每轮都从 `call_0` 编起）
            let mut written: HashSet<String> = HashSet::new();

            if let Some(v) = turn_msgs {
                for m in v {
                    messages_written += 1;
                    if m.has_parts {
                        multimodal += 1;
                    }
                    match m.role.as_str() {
                        "user" => {
                            // ⚠️ `origin = injected` 是引擎塞的告知，不是人打的字。
                            //    混在一起问「我说过吗」会得到错答案。
                            let tag = match m.origin.as_deref() {
                                Some("injected") => "user(注入)",
                                _ => "user",
                            };
                            content.push_str(&format!("### {tag}\n"));
                            text_bytes += m.content.len();
                            content.push_str(&m.content);
                            if !m.content.ends_with('\n') {
                                content.push('\n');
                            }
                        }
                        "assistant" => {
                            content.push_str("### assistant\n");
                            if let Some(r) = &m.reasoning {
                                if !r.trim().is_empty() {
                                    text_bytes += r.len();
                                    content.push_str("思考：\n");
                                    for line in r.lines() {
                                        content.push_str("> ");
                                        content.push_str(line);
                                        content.push('\n');
                                    }
                                }
                            }
                            if !m.content.trim().is_empty() {
                                text_bytes += m.content.len();
                                content.push_str(&m.content);
                                if !m.content.ends_with('\n') {
                                    content.push('\n');
                                }
                            }
                        }
                        "tool" => {
                            // 结果正文**不进本档**（那是 audit 档的活）。
                            // 只有「流水里查不到这次调用」时才需要在这里留个痕，
                            // 否则这条结果会凭空消失。
                            let id = m.tool_call_id.clone().unwrap_or_default();
                            let known = turn_calls
                                .map(|v| v.iter().any(|c| c.call_id == id))
                                .unwrap_or(false);
                            if !known {
                                orphan_results += 1;
                                content.push_str(&format!(
                                    "### tool {id} ⚠️ 没有调用记录（结果 {}B，正文只在库里）\n",
                                    m.content.len()
                                ));
                            }
                        }
                        other => {
                            content.push_str(&format!("### {other}\n"));
                            text_bytes += m.content.len();
                            content.push_str(&m.content);
                            if !m.content.ends_with('\n') {
                                content.push('\n');
                            }
                        }
                    }

                    // ⚠️ 带图/多模态的消息：`content` 只是文本视图，真正的 parts 不在本档。
                    //    跟 role 无关 —— 实测真库里带 parts 的那一条是 **user** 消息
                    //    （「把这张截图里每个数字逐字抄下来」），所以不能只写在 assistant 分支里。
                    if m.has_parts {
                        content.push_str("[带结构化片段（图片等）—— 内容不在本档，在 UI / 库里]\n");
                    }

                    // 声明了哪些工具调用 —— 从**模型消息**里读 id/name/args，
                    // 再从 `chat_tool_call` 补 seq / 大小 / ok
                    if m.role == "assistant" {
                        if let Some(raw) = &m.tool_calls {
                            match serde_json::from_str::<Vec<super::domain::chat::ChatToolCall>>(raw) {
                                Ok(list) => {
                                    for tc in list {
                                        if !written.insert(tc.id.clone()) {
                                            continue;
                                        }
                                        let hit = turn_calls
                                            .and_then(|v| v.iter().find(|c| c.call_id == tc.id));
                                        match hit {
                                            Some(c) => {
                                                calls_written += 1;
                                                render_call(
                                                    &mut content,
                                                    &mut missing,
                                                    c,
                                                    offset,
                                                    None,
                                                );
                                            }
                                            None => {
                                                content.push_str(&format!(
                                                    "### call {} ⚠️ 没有调用记录（流水里查不到）\n",
                                                    tc.name
                                                ));
                                                content.push_str(&format!(
                                                    "args: {}\n",
                                                    one_line_preview(&tc.arguments, ARGS_PREVIEW_BYTES)
                                                ));
                                            }
                                        }
                                    }
                                }
                                Err(_) => {
                                    // ⚠️ 一条坏 JSON 不该让整天的档都用不了，
                                    //    但也不能静默 —— 留一行看得见的标记
                                    content.push_str(&format!(
                                        "### call ⚠️ tool_calls 不是合法 JSON：{}\n",
                                        one_line_preview(raw, 120)
                                    ));
                                }
                            }
                        }
                    }
                }
            }

            // 流水里有、模型消息里没声明的（少见）—— 也要出现，不能静默丢
            if let Some(v) = turn_calls {
                for c in v {
                    if !written.insert(c.call_id.clone()) {
                        continue;
                    }
                    calls_written += 1;
                    render_call(&mut content, &mut missing, c, offset, Some("模型消息里没声明"));
                }
            }

            content.push('\n');
        }

        Ok(ChatDayDump {
            date: date_str,
            tz_offset_minutes,
            turns: turns.len(),
            messages: messages_written,
            calls: calls_written,
            text_bytes,
            missing,
            orphan_results,
            multimodal,
            content,
        })
    })
}

/// 写一条工具调用的**指针行**（名字 + 时间 + 大小 + 结论 + `audit seq`）。
///
/// ⚠️ 正文和完整参数**不在这里** —— 那是 audit 档的活。这里只留预览，
/// 让「这一轮调了什么」在会话档里也读得出来。
fn render_call(
    content: &mut String,
    missing: &mut usize,
    c: &impl CallLike,
    offset: chrono::FixedOffset,
    note: Option<&str>,
) {
    let verdict = match (c.ok(), c.has_result()) {
        (Some(1), true) => "ok".to_string(),
        (Some(0), true) => "failed".to_string(),
        (Some(_), true) => "ok(非 0/1)".to_string(),
        (None, true) => "pending".to_string(),
        (Some(_), false) => {
            *missing += 1;
            "⚠️ 结果没落盘（有过，但正文不在了）".to_string()
        }
        (None, false) => {
            *missing += 1;
            "⚠️ 没有结果（调用没跑完，本来就没有输出）".to_string()
        }
    };
    let size = if c.has_result() {
        format!("{}B", c.result_len())
    } else {
        match c.declared_size() {
            Some(n) => format!("声明{n}B"),
            None => "?B".to_string(),
        }
    };
    let mut line = format!(
        "### call {} {} {size} {verdict} audit seq={}",
        c.name(),
        local_hms(c.started_at(), offset),
        c.seq()
    );
    if let Some(n) = note {
        line.push_str(&format!(" ⚠️{n}"));
    }
    line.push('\n');
    content.push_str(&line);
    content.push_str(&format!(
        "args: {}\n",
        one_line_preview(c.arguments(), ARGS_PREVIEW_BYTES)
    ));
}

/// [`render_call`] 的入参抽象 —— 只为让它在 `dump_chat_day` 里
/// 对两种来源（`chat_tool_call` 的行 / 结果）用同一个渲染。
trait CallLike {
    fn name(&self) -> &str;
    fn arguments(&self) -> &str;
    fn seq(&self) -> i64;
    fn started_at(&self) -> &str;
    fn ok(&self) -> Option<i64>;
    fn has_result(&self) -> bool;
    fn result_len(&self) -> usize;
    fn declared_size(&self) -> Option<i64>;
}

/// `started_at`（UTC）→ 本地 `HH:MM:SS`。
///
/// ⚠️ 解析不了**不报错** —— 改成一行看得见的标记（一条脏数据不该让整天的档作废）。
fn local_hms(started_at: &str, offset: chrono::FixedOffset) -> String {
    DateTime::parse_from_rfc3339(started_at)
        .map(|t| t.with_timezone(&offset).format("%H:%M:%S").to_string())
        .unwrap_or_else(|_| format!("<时间解析不了：{started_at}>"))
}

/// 这个 agent **哪些天有对话**（最近的在前）—— 给「那天是空的」时指路。
///
/// 跟 [`days_with_calls`] 是同一个形状（按**轮**而不是按调用算）。
pub fn days_with_turns_recent(
    db: &Db,
    agent_id: &str,
    tz_offset_minutes: i32,
    limit: usize,
) -> Result<Vec<(String, usize)>, DbError> {
    let modifier = format!("{tz_offset_minutes:+} minutes");
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT date(started_at, ?2) AS d, COUNT(*) AS n
               FROM chat_turn
              WHERE agent_id = ?1
              GROUP BY d
              ORDER BY d DESC
              LIMIT ?3",
        )?;
        let rows = stmt
            .query_map(params![agent_id, modifier, limit as i64], |r| {
                Ok((r.get::<_, String>("d")?, r.get::<_, i64>("n")? as usize))
            })?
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

// ─────────────── 工具调用历史的 TTL（#1064） ───────────────

/// 工具调用历史保留多少天。
///
/// ## 判据：「工具调用」= 请求 **+** 结果，是一个整体
///
/// 请求在 `chat_tool_call`（`arguments`）+ `chat_message.tool_calls`（v7 起只留指针），
/// 结果在 `role = 'tool'` 那条消息的 `content` 里。
/// **只清一半会留下一段「读得出来、但完全没意义」的历史。**
///
/// ## 为什么是 30 天
///
/// 日志 TTL 是 7 天（[`crate::logging`]），因为 99% 是噪音。
/// tool 历史不是噪音 —— 但它的**查询热度**随时间掉得很快：出事基本在当天/当周查。
/// 30 天是「留足复盘窗口」和「库别长成 8 GB」之间的折中。
pub const TOOL_HISTORY_KEEP_DAYS: i64 = 30;

/// 覆盖保留天数的环境变量。
///
/// | 值 | 行为 |
/// |---|---|
/// | 没设 | [`TOOL_HISTORY_KEEP_DAYS`] |
/// | 正整数 | 用它 |
/// | `0` / 负数 / 解析不了 | **不清理**（并 `eprintln` 一句）|
///
/// ⚠️ 表里最后一行是**故意**的：写错时回落到默认值，等于
/// 「用户以为自己关掉了/改大了，实际照删」。
/// 删数据这一步宁可不动 —— 少清一次只是多占点盘，多清一次是数据没了。
pub const TOOL_TTL_ENV: &str = "LEGION_TOOL_KEEP_DAYS";

/// TTL 清掉参数后写进 `arguments` 的墓碑。
///
/// # ⚠️ 为什么必须是**合法 JSON**
///
/// | 写成什么 | 读回时会发生什么 |
/// |---|---|
/// | `null`（join 不到又没兜底）| `ChatToolCall.arguments` 是 `String` 不是 `Option` ⇒ serde 报错 ⇒ **整轮历史读不出来** |
/// | `[已清理]`（裸文字）| 现在能读（没人 `from_str` 它），但将来谁这么干就炸在一个跟 TTL 无关的地方 |
/// | `{"_pruned":"ttl"}` ⇐ 现在这个 | 能读、能解析、一眼看出是被清掉的 |
///
/// 顺带：这个值是 `TOOL_CALLS_EXPR` 里 `COALESCE` 的**兜底分支**，
/// 也是 [`V7`] 那条 `json_extract(tool_calls,'$[0].arguments') IS NOT NULL` 的拦路虎
/// —— 墓碑非 `NULL` 且 `NOT EXISTS` 为假，所以 V7 不会把墓碑再「瘦」一遍。
pub const PRUNED_ARGUMENTS: &str = r#"{"_pruned":"ttl"}"#;

/// 工具结果正文墓碑的前缀（`printf` 拼在它后面）。
///
/// 用它判幂等：已经墓碑过的行不再改（否则每启动一次就把「原 N 字节」改小一圈）。
const PRUNED_RESULT_PREFIX: &str = "[工具结果已按 TTL 清理";

/// 一次 TTL 清理的战果。全 `0` = 今天没东西可清（**正常**，不是失败）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PruneStats {
    /// 用的截止时间：`started_at < cutoff` 的才算过期。
    pub cutoff: String,
    /// 删掉的工具流水行数。
    pub tool_calls_deleted: usize,
    /// 参数被换成墓碑的消息数。
    pub messages_marked: usize,
    /// 结果正文被换成墓碑的消息数。
    pub results_tombstoned: usize,
}

impl PruneStats {
    /// 什么都没清 —— 启动时不值得为它打一行日志。
    pub fn is_empty(&self) -> bool {
        self.tool_calls_deleted == 0 && self.messages_marked == 0 && self.results_tombstoned == 0
    }
}

/// `days` 天前的 UTC 时间，格式与 `chat_*.started_at` **逐字节同形**
/// （`2026-11-14T07:02:36.501Z`：定宽 + 毫秒 + `Z`）。
///
/// # ⚠️ 为什么能直接做字符串比较
///
/// 同形 ⇒ 字典序 == 时间序。真库实测（13 天数据、34,254 行 `chat_tool_call`）：
///
/// | 检查 | 结果 |
/// |---|---|
/// | `started_at` 长度种类 | **1 种** |
/// | 以 `Z` 结尾 | 34,254（全部）|
/// | 不以 `Z` 结尾 | **0** |
/// | `NULL` | **0** |
///
/// ⇒ 今天这批行全都会被正确比较。
/// 但这条前提**没有闸门守着**：将来谁写进本地时间 / 省毫秒的串，那批行会被**静默漏掉**
/// （不是「删错了」，是「该删的没删」，症状是库一直不缩小）。
/// 见测试 `cutoff_shape_matches_stored_timestamps`。
pub fn cutoff_days_ago(days: i64) -> String {
    let cutoff = chrono::Utc::now() - chrono::Duration::days(days);
    cutoff.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// 保留天数：环境变量优先，缺省 [`TOOL_HISTORY_KEEP_DAYS`]。
///
/// `None` = **不清理**（写错 / `0` / 负数都走这条，见 [`TOOL_TTL_ENV`] 的表）。
pub fn tool_keep_days() -> Option<i64> {
    let Ok(raw) = std::env::var(TOOL_TTL_ENV) else {
        return Some(TOOL_HISTORY_KEEP_DAYS);
    };
    match raw.trim().parse::<i64>() {
        Ok(d) if d > 0 => Some(d),
        Ok(d) => {
            eprintln!(
                "[legion] {TOOL_TTL_ENV}={d} ⇒ 工具历史 TTL 关闭\
                 （0/负数是「关」，不是「立刻全删」）"
            );
            None
        }
        Err(_) => {
            eprintln!(
                "[legion] {TOOL_TTL_ENV} 不是整数（收到 {raw:?}）⇒ 工具历史 TTL 关闭\
                 （不回落默认值：写错时宁可不删）"
            );
            None
        }
    }
}

/// 清掉 `cutoff` 之前的工具历史。
///
/// # ① 顺序只能是「先立墓碑、再删流水」
///
/// [`TOOL_CALLS_EXPR`] 是 `COALESCE(c.arguments, json_extract(j.value,'$.arguments'))`。
/// 流水行一删，`c.arguments` 就是 `NULL`；而 v7 之后消息里**没有** `arguments` 可兜底
/// ⇒ `COALESCE` 得到 `NULL` ⇒ `ChatToolCall.arguments` 是 `String` 不是 `Option`
/// ⇒ serde 报错 ⇒ **那一整轮历史读不出来**
/// （不是「少了个参数」，是「这一轮没了」）。
///
/// 真库快照实测（v7 之后，同一轮同一条消息）：
///
/// ```text
/// 删前: [{"id":"call_00_Ndz…","name":"process_output","arguments":"{\"id\": \"proc_00000013\"}"}]
/// 删后: [{"id":"call_00_Ndz…","name":"process_output","arguments":null}]   ← 会 serde 报错
/// ```
///
/// ⇒ 先把 `arguments` 换成墓碑（消息自己就能读），再删流水。
/// 反过来做，中间那一刻库是**读不出来**的。
///
/// ⚠️ 注意这和 [`delete_agent_history`] 的顺序**恰好相反**：
/// 那边「先删子」是为了「删一半崩了停在多留数据」；
/// 这里「先删子」会停在**读不出来**，那不是多留数据，那是坏了。
///
/// # ② 三条语句在一个事务里
///
/// 桌面应用被强杀是常态（见 `logging` 的 crash 检测）⇒ 半清状态得靠事务挡住，
/// 不能靠顺序。顺序那条是给「将来有人把事务拆了」留的注释。
pub fn prune_tool_history(db: &Db, cutoff: &str) -> Result<PruneStats, DbError> {
    db.with(|conn| {
        let tx = conn.unchecked_transaction()?;

        // ① 参数换成墓碑（此刻流水还在，读路径永远有兜底）
        //
        // ⚠️ 幂等门用 `json_extract(...) IS NOT ?2`，**不能用 `instr(tool_calls, ?2) = 0`**：
        //    `json_object('arguments', ?2)` 会把碑文当**字符串值**存进去，
        //    落盘是 `"arguments":"{\"_pruned\":\"ttl\"}"` —— 里面的引号全被转义。
        //    拿未转义的摹本去 `instr` 是找不着的（实测：第二次跑 `messages_marked` 又变 1）。
        //
        // ⚠️ 也不能用 `<> ?2`：`arguments` 缺失时它是 `NULL`，`NULL <> 'x'` 是 `NULL` ⇒
        //    那一行会被跳过，而它恰恰是要立碑的那一行（v7 瘦身之后就没有 `arguments`）。
        //    `IS NOT` 把 `NULL` 当普通值比，才是这里需要的语义。
        let messages_marked = tx.execute(
            "UPDATE chat_message
                SET tool_calls = (SELECT json_group_array(json_object(
                                      'id',        json_extract(j.value, '$.id'),
                                      'name',      json_extract(j.value, '$.name'),
                                      'arguments', ?2))
                                    FROM json_each(chat_message.tool_calls) j)
              WHERE tool_calls IS NOT NULL
                AND json_extract(tool_calls, '$[0].arguments') IS NOT ?2
                AND turn_seq IN (SELECT seq FROM chat_turn WHERE started_at < ?1)",
            params![cutoff, PRUNED_ARGUMENTS],
        )?;

        // ② 工具结果正文换成墓碑。
        //    ⚠️ 带上「原是多少字节」：让翻到这一轮的人知道**丢了多少**，
        //       而不是看到一段干净的占位以为自己记错了。
        let results_tombstoned = tx.execute(
            "UPDATE chat_message
                SET content = printf('%s，原 %d 字节]', ?2, LENGTH(CAST(content AS BLOB)))
              WHERE role = 'tool'
                AND substr(content, 1, length(?2)) <> ?2
                AND turn_seq IN (SELECT seq FROM chat_turn WHERE started_at < ?1)",
            params![cutoff, PRUNED_RESULT_PREFIX],
        )?;

        // ③ 删流水。
        //    按 agent 分组删 —— `idx_chat_tool_agent_time(agent_id, started_at DESC)`
        //    的首列是 `agent_id`，直接 `WHERE started_at < ?` 用不上它（退化成全表扫）。
        let mut tool_calls_deleted = 0usize;
        let agents: Vec<String> = {
            let mut st =
                tx.prepare("SELECT DISTINCT agent_id FROM chat_tool_call WHERE started_at < ?1")?;
            let rows = st.query_map(params![cutoff], |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<String>>>()?
        };
        for agent in &agents {
            tool_calls_deleted += tx.execute(
                "DELETE FROM chat_tool_call WHERE agent_id = ?1 AND started_at < ?2",
                params![agent, cutoff],
            )?;
        }

        tx.commit()?;
        Ok(PruneStats {
            cutoff: cutoff.to_string(),
            tool_calls_deleted,
            messages_marked,
            results_tombstoned,
        })
    })
}

/// 启动时入口：按 TTL 清一次工具历史。
///
/// 桌面应用**没有 cron**（同 `logging` 的判据）⇒ 启动是唯一自然的时机。
/// 返回 `None` = TTL 关闭；`Ok` 里的 [`PruneStats`] 全 `0` 也是正常的（今天没到期的）。
pub fn prune_tool_history_on_startup(db: &Db) -> Result<Option<(i64, PruneStats)>, DbError> {
    let Some(days) = tool_keep_days() else {
        return Ok(None);
    };
    let stats = prune_tool_history(db, &cutoff_days_ago(days))?;
    Ok(Some((days, stats)))
}

// ───────────────────────── 历史图片压缩成 WebP ─────────────────────────

/// PNG data URL 的前缀 —— 也是「还没转过」的判据。
const IMG_PNG_PREFIX: &str = "data:image/png;base64,";

/// 转好之后写进去的前缀。**幂等靠它**：下次扫到 webp 前缀就跳过。
const IMG_WEBP_PREFIX: &str = "data:image/webp;base64,";

/// 一批读多少条消息。
///
/// ⚠️ 不是性能参数，**是内存上限**：一条消息可能带好几张大图，
///    全表一次读进内存峰值会到几十 MB（真库实测 481 张 / 57 MB base64）。
const IMG_BATCH: usize = 20;

/// 抓候选行的 SQL —— 单独提成常量是为了让它**可被测试直接跑**。
///
/// ⚠️ 必须用 **GLOB 而不是 LIKE**。
///
/// SQLite 的 `LIKE` 对 ASCII **不区分大小写**（实测
/// `parts LIKE '%DATA:IMAGE/PNG;BASE64,%'` 同样命中 381 行），
/// 而 [`shrink_parts`] 里的 `find(IMG_PNG_PREFIX)` 是**区分**的。
/// 两者不一致的后果是**完全静默**：这种行被 SQL 每批都选中、
/// 被 Rust 永不转换、也不计入 `images_failed`（连日志都没有）。
/// `GLOB` 区分大小写，两边谓词才是同一件事。
///
/// ⚠️ `role = 'user'` 是个**前提**，不是过滤优化：
/// 真库 381 行带图消息全在 `role='user'`（`content` 里那 28 处
/// png 前缀是 tool 回显的文本，不是真图，合计 11.9 KB）。
/// 哪天工具结果里出现真截图，它压不到 —— 这条前提变了要回来改。
const IMG_CANDIDATES_SQL: &str = "SELECT turn_seq, seq, parts FROM chat_message \
      WHERE role = 'user' \
        AND parts GLOB '*data:image/png;base64,*' \
        AND (turn_seq, seq) > (?1, ?2) \
      ORDER BY turn_seq, seq \
      LIMIT ?3";

/// 转出来的 WebP 在**库里实际占的长度**是不是真的更小？
///
/// 治理的量是 base64 字符串长度（`4*ceil(n/3)`），不是二进制长度 ——
/// `n = 3k+1` 与 `n = 3k+2` 编码后**同长**，只比二进制会放过
/// 「二进制小了、base64 一样长」的情况（白写一次库、`images_converted` 虚高 1）。
///
/// 抽成纯函数是为了能直接测两边边界（见 `webp_b64_is_smaller_boundaries`）。
fn webp_b64_is_smaller(new_raw_len: usize, orig_b64_len: usize) -> bool {
    let b64_len = |n: usize| n.div_ceil(3) * 4;
    b64_len(new_raw_len) < orig_b64_len
}

/// 关掉图片压缩的环境变量（设成 `0` / `off` / `false` / 空 都算关闭）。
///
/// ⚠️ 留这个开关是**给自己留退路**：这是往用户数据里写东西的动作，
///    万一哪张图转坏了，用户得能一条命令停住，而不是等下一个版本。
pub const IMAGE_WEBP_ENV: &str = "LEGION_IMAGE_WEBP";

/// 历史图片压缩的统计。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ImageShrinkStats {
    /// 真的被改写了的消息条数。
    pub messages_touched: usize,
    /// 成功换成 WebP 的图片张数。
    pub images_converted: usize,
    /// 转完**反而变大**、于是原样留下的张数。
    pub images_skipped_bigger: usize,
    /// 解码 / 编码失败的张数（原样留下，不破坏数据）。
    pub images_failed: usize,
    /// 转换的那些图，转之前的 base64 字符数。
    pub bytes_before: u64,
    /// 转换的那些图，转之后的 base64 字符数。
    pub bytes_after: u64,
}

impl ImageShrinkStats {
    /// 什么都没改 —— 启动时不值得为它打一行日志。
    ///
    /// ⚠️ **「跳过变大」不算有事**（真实数据副本上踩过）：
    ///    那 2 张图永远是 png（我们没动它们），每次启动都会被重新判一遍、重新补一笔
    ///    `images_skipped_bigger`。若把它算进 `is_empty`，
    ///    —— 那就变成每次启动都打印一行「跳过 2 张」的**常驻噪声**。
    ///    （实测：第二遍跑字节完全不变，但 `is_empty()` 返回 false。）
    ///
    /// 算「有事」的只有两种：真改了消息，或真有图失败（后者可能是数据出了问题）。
    ///
    /// ⚠️ **`images_failed` 也是个永久条件，这里是故意不排除它的**（er review 20446 提的）：
    ///    一张确实解不开的图，下次启动会被重新捞出来、重新失败一次 ⇒ 每次启动都打一行日志。
    ///    这与「跳过变大」不同：跳过是**正常**（小图本来就压不动），失败是**异常**（数据坏了），
    ///    后者的每一行都是该被看见的。真受不了噪声那天，得先把失败行也迁移到墓碑，
    ///    而不是把 `images_failed == 0` 从 `is_empty` 里删掉 —— 删了就变成静默坏数据。
    pub fn is_empty(&self) -> bool {
        self.messages_touched == 0 && self.images_failed == 0
    }

    /// 省下来的 base64 字符数。
    pub fn saved(&self) -> u64 {
        self.bytes_before.saturating_sub(self.bytes_after)
    }
}

/// 单张图的转码结果。
///
/// ⚠️ `NotSmaller` 必须跟 `Failed` 分开：前者是**正常情况**
/// （小图 / 本身就是高熵噪声，WebP 无损压不动），后者是真出错了。
/// 混在一起报，用户会以为有一堆图坏了。
enum Transcode {
    Smaller(String),
    NotSmaller,
    Failed,
}

/// 把一张 PNG 的 base64 转成 WebP 无损的 base64。
///
/// # 为什么是**无损**
///
/// `image` 0.25 的 WebP 编码器**只有 lossless**
/// （`image-0.25.10/src/codecs/webp/encoder.rs:12`：
/// *"Right now only lossless encoding is supported."*）。
/// 这不是缺省值，是唯一的档 —— 没有 quality 可调。
///
/// 真库 481 张实测：省 31.4%（41.27 → 28.30 MiB），**逐张校验像素完全相同**。
///
/// ⚠️ 同一个 crate 的注释自己写着「达不到无损 WebP 的极限压缩率」
///    （`encoder.rs:22`）—— libwebp 能到 60.4%，是它的一倍。
///    要那个数就得引 C 依赖（`webp` crate），那是另一个取舍。
fn transcode_png_b64(b64: &str) -> Transcode {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    let Ok(raw) = STANDARD.decode(b64) else {
        return Transcode::Failed;
    };
    // ⭐ 正对照：证明我们真解出了一张 PNG。
    //    少了这一步，「解码成功」也可能解出个空数组，然后静静地把图弄坏。
    if !raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Transcode::Failed;
    }
    let Ok(img) = image::load_from_memory_with_format(&raw, image::ImageFormat::Png) else {
        return Transcode::Failed;
    };

    let mut buf: Vec<u8> = Vec::new();
    if img
        .write_to(
            &mut std::io::Cursor::new(&mut buf),
            image::ImageFormat::WebP,
        )
        .is_err()
        || buf.is_empty()
    {
        return Transcode::Failed;
    }

    // ⚠️ **必须**有这条：真库里有 2 张转完变大（最差 1.223 倍）。
    //    不判就会把用户的图改大 —— 空间治理做出负收益。
    //
    // ⚠️ 比的是 **base64 长度**，不是二进制长度。
    //    真正被治理的量是库里存的那个 base64 字符串（长度 `4*ceil(n/3)`）。
    //    `n = 3k+1` 与 `n = 3k+2` 编码后**同长** ⇒ 只比二进制度量会放过
    //    「二进制小了、base64 一样长」的情况，结果是白写一次库、
    //    `images_converted` 虚高 1。今天真库 0 张命中，但判据本身要对。
    //    （er review 20446 提的；他用 481 张实测最小节省 112 字符、零收益 0 张。）
    if !webp_b64_is_smaller(buf.len(), b64.len()) {
        return Transcode::NotSmaller;
    }

    Transcode::Smaller(STANDARD.encode(&buf))
}

/// 处理一条消息的 `parts`，返回（新 parts, 这条的统计）。
///
/// 用的是**字符串切片拼接**而不是 `serde_json` 反序列化再序列化：
/// base64 字符集是 `A-Za-z0-9+/=`，在 JSON 字符串里**不需要转义**，
/// 所以按前缀 + 闭合引号切是安全的；而重新序列化会改动键顺序和空白，
/// 那是不必要的风险。
fn shrink_parts(parts: &str) -> (String, ImageShrinkStats) {
    let mut st = ImageShrinkStats::default();
    let mut out = String::with_capacity(parts.len());
    let mut cur = 0usize;

    while let Some(rel) = parts[cur..].find(IMG_PNG_PREFIX) {
        let start = cur + rel;
        out.push_str(&parts[cur..start]);

        let b64_start = start + IMG_PNG_PREFIX.len();
        let Some(rel_end) = parts[b64_start..].find('"') else {
            // 没有闭合引号 —— 不是我们认识的形状，原样搬完收工。
            out.push_str(&parts[start..]);
            cur = parts.len();
            break;
        };
        let b64_end = b64_start + rel_end;
        let b64 = &parts[b64_start..b64_end];

        match transcode_png_b64(b64) {
            Transcode::Smaller(new_b64) => {
                out.push_str(IMG_WEBP_PREFIX);
                out.push_str(&new_b64);
                st.images_converted += 1;
                st.bytes_before += b64.len() as u64;
                st.bytes_after += new_b64.len() as u64;
            }
            Transcode::NotSmaller => {
                out.push_str(IMG_PNG_PREFIX);
                out.push_str(b64);
                st.images_skipped_bigger += 1;
            }
            Transcode::Failed => {
                out.push_str(IMG_PNG_PREFIX);
                out.push_str(b64);
                st.images_failed += 1;
            }
        }
        cur = b64_end;
    }
    out.push_str(&parts[cur..]);

    if st.images_converted > 0 {
        st.messages_touched = 1;
    }
    (out, st)
}

/// 把历史里所有 PNG 图片换成无损 WebP。
///
/// # 幂等
///
/// 判据是 **data URL 的前缀**：转过的是 `data:image/webp;base64,`，
/// 查询只捞 `data:image/png;base64,` ⇒ 第二遍跑 `messages_touched = 0`。
///
/// # 为什么不做成 migration
///
/// [`migrate`] 只收 SQL 字符串（`db.migrate(MODULE, version, sql)`），
/// 而转码要跑 Rust（`image` crate）。这条**只能是启动后的动作**，
/// 不是 schema 版本 —— 所以它不进 [`MIGRATIONS`]，也不动 [`SCHEMA_VERSION`]。
///
/// # 单张失败不影响整轮
///
/// 坏图 / 超时都只记一笔，原样留着。**不猜、不删、不改小**。
pub fn shrink_images(db: &Db) -> Result<ImageShrinkStats, DbError> {
    let mut total = ImageShrinkStats::default();

    // ⚠️⚠️ 游标必须是 **(turn_seq, seq) 两列**，不能用 seq 单列。
    //
    // `chat_message` 的主键是 `PRIMARY KEY (turn_seq, seq)` ——
    // `seq` 只是**轮内序号**，每条对话都从 0 重新数。
    // 真库实测：`seq = 0` 有 1866 行、`seq = 1` 有 1845 行。
    //
    // 用 `WHERE seq > ?` + `UPDATE ... WHERE seq = ?` 会：
    //   · 分页跳行（按 seq 排就乱了，大量行永远轮不到）
    //   · **把 1866 行的 parts 全写成同一条消息的内容** ← 灾难
    //
    // 这个 bug 最初没被测试抓到，因为夹具每个库只有一个 turn，seq 恰好唯一。
    // 现在 `shrink_images_follows_composite_primary_key` 专门盯它。
    let mut cursor: (i64, i64) = (i64::MIN, i64::MIN);

    loop {
        // ① 只读地抓一批候选
        let batch: Vec<(i64, i64, String)> = db.with(|conn| {
            let mut st = conn.prepare(IMG_CANDIDATES_SQL)?;
            let rows = st.query_map(params![cursor.0, cursor.1, IMG_BATCH as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            let v: Vec<(i64, i64, String)> = rows.collect::<rusqlite::Result<_>>()?;
            Ok(v)
        })?;

        if batch.is_empty() {
            break;
        }

        for (turn_seq, seq, parts) in &batch {
            cursor = (*turn_seq, *seq);
            let (new_parts, st) = shrink_parts(parts);
            if st.messages_touched > 0 {
                db.with(|conn| {
                    conn.execute(
                        "UPDATE chat_message SET parts = ?1 WHERE turn_seq = ?2 AND seq = ?3",
                        params![new_parts, turn_seq, seq],
                    )?;
                    Ok(())
                })?;
            }
            total.messages_touched += st.messages_touched;
            total.images_converted += st.images_converted;
            total.images_skipped_bigger += st.images_skipped_bigger;
            total.images_failed += st.images_failed;
            total.bytes_before += st.bytes_before;
            total.bytes_after += st.bytes_after;
        }
    }

    Ok(total)
}

/// 启动时入口：把历史图片压一遍。
///
/// 桌面没有 cron（同 `logging` / TTL 的判据）⇒ 启动是唯一自然的时机。
///
/// 返回 `None` = 被 [`IMAGE_WEBP_ENV`] 关掉了。
///
/// ⚠️ 真库 481 张全量实测 **2.2～2.7 秒**（首跑）/ **0.1～0.2 秒**（稳态：没东西可转时只扫一遍）
///    （`image` crate 是纯 Rust，比 libwebp 快两个数量级）
///    ⇒ 阻塞在启动路径上可以接受，不需要后台线程。
///    换成 libwebp 求那 60.4% 的话，这一步会变成 9 分钟 —— **那时就必须挪到后台**。
///
/// ⚠️ 早先这里写的「0.6 秒」**复现不出来**（2026-11-26 release 构建在真库副本上
///    多次实测：2.26 / 2.67 秒，独立复核 2.27 秒），已作废。结论（阻塞可接受）不变。
pub fn shrink_images_on_startup(db: &Db) -> Result<Option<ImageShrinkStats>, DbError> {
    if !image_webp_enabled() {
        return Ok(None);
    }
    shrink_images(db).map(Some)
}

/// 图片压缩开着吗？缺省开；`LEGION_IMAGE_WEBP` 设成关闭值就关。
fn image_webp_enabled() -> bool {
    image_webp_enabled_from(std::env::var(IMAGE_WEBP_ENV).ok().as_deref())
}

/// 开关判定的**纯函数**部分。
///
/// ⚠️ 为什么要拆出来：`std::env::var` 是**进程级全局**，
///    Rust 测试跑在同一进程的多个线程里，在测试里 `set_var` 会互相干扰
///    （同一个坑：并行跑时一个测试把开关关掉，另一个测试就绿不了）。
///    拆成纯函数后，每一个分支都能直接测到，不碰环境变量。
///
/// 缺省（未设置）= 开。往用户数据里写东西，得缺省能用，
/// 同时留一条命令能停住 —— 所以关闭值是「显式声明不要」。
fn image_webp_enabled_from(v: Option<&str>) -> bool {
    match v {
        Some(v) => !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "off" | "false" | "no" | ""
        ),
        None => true,
    }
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
            // ⚠️ `None` = 不关心来源（这些测试验的是别的字段）。
            //    要验 origin 进出的测试自己显式构造，别靠这个 helper。
            origin: None,
            content: content.into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![],
            tool_call_id: None,
        }
    }

    fn turn(id: &str, agent: &str, started: &str) -> ChatTurn {
        ChatTurn {
            usage: None,
            id: id.into(),
            agent_id: agent.into(),
            started_at: started.into(),
            elapsed_ms: Some(1000),
            end_reason: None,
            last_finish: None,
            error: None,
            messages: vec![
                msg(ChatRole::User, "你好"),
                msg(ChatRole::Assistant, "你好呀"),
            ],
            seq: None,
        }
    }

    /// ⭐⭐ **`origin` 必须能往返**（2026-11-01，ides-core#18）。
    ///
    /// 三种值分别验：`User` / `Injected` / `None`（不知道）。
    ///
    /// ⚠️ 特别是 `None`：它必须**原样回来**，不能被读成 `User` 或 `Injected`
    /// —— 那是「编造一个我们不知道的事实」。
    #[test]
    fn origin_survives_roundtrip_including_none() {
        let db = fresh();
        let mut t = turn("t1#1", "t1", "2026-11-01T00:00:00Z");
        t.messages = vec![
            ChatMessage {
                role: ChatRole::User,
                origin: Some(ChatOrigin::User),
                content: "用户真打的".into(),
                parts: vec![],
                reasoning: None,
                tool_calls: vec![],
                tool_call_id: None,
            },
            ChatMessage {
                // ⚠️ 这就是那个真 bug 的形状：role 是 User，但不是人说的
                role: ChatRole::User,
                origin: Some(ChatOrigin::Injected),
                content: "[IMPORTANT] 用户打断了你".into(),
                parts: vec![],
                reasoning: None,
                tool_calls: vec![],
                tool_call_id: None,
            },
            ChatMessage {
                role: ChatRole::User,
                origin: None, // 老数据：不知道
                content: "v3 时代落的盘".into(),
                parts: vec![],
                reasoning: None,
                tool_calls: vec![],
                tool_call_id: None,
            },
        ];
        append_turn(&db, &t).unwrap();

        let got = get_turn(&db, "t1#1").unwrap().expect("刚写的应该读得到");
        assert_eq!(got.messages[0].origin, Some(ChatOrigin::User));
        assert_eq!(got.messages[1].origin, Some(ChatOrigin::Injected));
        assert_eq!(
            got.messages[2].origin, None,
            "NULL 必须读回 None，不能替它编一个值"
        );

        // ⚠️ 负向对照：三条 role 完全一样，只有 origin 不同 ——
        //    能分得开才说明这一列真的存进去、真的读出来了。
        assert!(got.messages.iter().all(|m| m.role == ChatRole::User));
    }

    /// ⭐ 本轮 usage 往返（v8 `usage_json`）：存进去读出来是同一份；
    /// 没采到（None）就是 NULL ⇒ 读回 None（不编 0）。
    ///
    /// 两条读路径都验（`get_turn` 单查 + `list_turns_full` 一页）——
    /// 漏一条就是「详情看得到、刷新列表没了」。
    #[test]
    fn usage_json_roundtrip_and_none() {
        let db = fresh();
        let u = crate::local_server::usage_ledger::TurnUsage {
            input_tokens: 15000,
            output_tokens: 2400,
            cached_tokens: Some(9300),
            calls: 2,
            total_usd: Some(0.0142),
            price_source: Some("embedded".into()),
            price_updated_at: Some("2026-12-21".into()),
        };
        let mut t = turn("t1#usage", "t1", "2026-12-22T10:00:00Z");
        t.usage = Some(u.clone());
        append_turn(&db, &t).unwrap();

        let got = get_turn(&db, "t1#usage").unwrap().expect("刚写的该读得到");
        assert_eq!(got.usage, Some(u.clone()), "get_turn 要读回同一份 usage");

        let page = list_turns_full(&db, "t1", &TurnQuery::default()).unwrap();
        let hit = page
            .iter()
            .find(|x| x.id == "t1#usage")
            .expect("在列表页里");
        assert_eq!(hit.usage, Some(u), "list_turns_full 也要带 usage");

        // None ⇒ NULL ⇒ 读回 None（不编 0）
        let t2 = turn("t1#usage-none", "t1", "2026-12-22T10:01:00Z");
        append_turn(&db, &t2).unwrap();
        let got2 = get_turn(&db, "t1#usage-none").unwrap().unwrap();
        assert_eq!(got2.usage, None);
    }

    /// ⭐ 老库升级：v3 的表既没有 `origin` 也没有 `last_finish`，
    /// migrate 之后两列都必须有，且老数据都是 NULL。
    ///
    /// 这是「用户已经在用的库」的真实路径 —— 不是新建库。
    #[test]
    fn v3_database_upgrades_to_v5_and_old_rows_are_null() {
        let db = Db::open_in_memory().unwrap();

        // ① 手工造一个只到 v3 的库（复现升级前的现场）
        for (version, sql) in &MIGRATIONS[..3] {
            db.migrate(MODULE, *version, sql).unwrap();
        }
        assert_eq!(db.schema_version(MODULE).unwrap(), 3);

        // ② 写一条 v3 时代的数据（那时没有 origin）
        db.with(|c| {
            c.execute(
                "INSERT INTO chat_turn (id, agent_id, started_at) VALUES (?1, ?2, ?3)",
                params!["old#1", "old", "2026-10-01T00:00:00Z"],
            )?;
            c.execute(
                "INSERT INTO chat_message (turn_seq, seq, role, content)
                 VALUES (1, 0, 'user', '[IMPORTANT] 老数据里的注入')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        // ③ 升级
        migrate(&db).unwrap();
        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);

        // ④ 老数据读得出来，且 origin 是 None（**不知道**，不是编造的值）
        let got = get_turn(&db, "old#1")
            .unwrap()
            .expect("老数据不能因升级读不出来");
        assert_eq!(got.messages.len(), 1);
        assert_eq!(
            got.messages[0].origin, None,
            "老数据没存过 origin ⇒ None。\
             填 Injected 会让所有历史用户消息消失；填 User 是编造。"
        );
        // 内容没被迁移弄坏
        assert_eq!(got.messages[0].content, "[IMPORTANT] 老数据里的注入");

        // ⑤ v5 加的 `last_finish`：老数据同样必须是 None（「没记过」，不是编造）
        assert_eq!(
            got.last_finish, None,
            "老数据没存过 last_finish ⇒ None。填 Stop 是编造，填 Length 会平白报警"
        );
    }

    /// 认不出来的 origin 值要**报错**，不能静默当成 None（那会把脏数据洗白）。
    #[test]
    fn unknown_origin_value_is_an_error_not_silently_none() {
        let db = fresh();
        let mut t = turn("t1#1", "t1", "2026-11-01T00:00:00Z");
        t.messages = vec![msg(ChatRole::User, "x")];
        append_turn(&db, &t).unwrap();

        db.with(|c| {
            c.execute("UPDATE chat_message SET origin = 'garbage'", [])?;
            Ok(())
        })
        .unwrap();

        let err = get_turn(&db, "t1#1").unwrap_err();
        let text = format!("{err}");
        assert!(
            text.contains("origin"),
            "应该报出 origin 那列有问题，而不是静默降级：{text}"
        );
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
                origin: None,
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
                origin: None,
                content: "fn main() {}".into(),
                parts: vec![],
                reasoning: None,
                tool_calls: vec![],
                tool_call_id: Some("c1".into()),
            },
            ChatMessage {
                role: ChatRole::Assistant,
                origin: None,
                content: "看完了".into(),
                parts: vec![],
                reasoning: None,
                tool_calls: vec![],
                tool_call_id: None,
            },
        ];

        append_turn(&db, &t).unwrap();
        let got = get_turn(&db, "t1#1").unwrap().expect("应该读得到");

        // ⚠️ `seq` **不能**参与 roundtrip 比较：写进去时它还是 `None`
        //    （自增主键由 SQLite 分配），读回来才有值。这是**正确行为**，
        //    不是不一致 —— 所以单独断言，别拿它当漂移。
        assert!(got.seq.is_some(), "读回来的轮必须有 seq（翻页游标）");
        assert_eq!(
            ChatTurn {
                usage: None,
                seq: None,
                ..got.clone()
            },
            t,
            "roundtrip 必须完全一致（含 reasoning / tool_calls；seq 除外）"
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
        let p1 = list_turns(
            &db,
            "t1",
            &TurnQuery {
                limit: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(p1.len(), 2);
        assert_eq!(p1[0].id, "t1#4");
        assert_eq!(p1[1].id, "t1#3");

        // 第二页：游标用**第一页最后一条返回的 cursor**（模拟客户端真实用法，
        // 不硬编码 —— 硬编码的话测的是我的算术，不是 API）
        let p2 = list_turns(
            &db,
            "t1",
            &TurnQuery {
                cursor: Some(p1[1].cursor),
                limit: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(p2.len(), 2);
        assert_eq!(p2[0].id, "t1#2");
        assert_eq!(p2[1].id, "t1#1");

        // 第三页：只剩 1 条
        let p3 = list_turns(
            &db,
            "t1",
            &TurnQuery {
                cursor: Some(p2[1].cursor),
                limit: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(p3.len(), 1);
        assert_eq!(p3[0].id, "t1#0");

        // 翻完了 ⇒ 空
        assert!(list_turns(
            &db,
            "t1",
            &TurnQuery {
                cursor: Some(p3[0].cursor),
                limit: Some(2),
                ..Default::default()
            }
        )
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

        assert_eq!(
            list_turns(&db, "t1", &TurnQuery::default()).unwrap().len(),
            1
        );
        assert_eq!(
            list_turns(&db, "t2", &TurnQuery::default()).unwrap().len(),
            1
        );
        assert_eq!(
            list_turns(&db, "t3", &TurnQuery::default()).unwrap().len(),
            0
        );
    }

    /// ⭐⭐ **用户问题给全文，不截断**（2026-10-28 改）。
    ///
    /// 原来这里截到 50 字。改的理由：**截多少字取决于窗口宽度和字号**，
    /// 后端算不出来 ⇒ 存全文、传全文、让 CSS 截。
    ///
    /// 这个测试守的就是「读了之后还是原件」——
    /// 如果哪天有人又把 `truncate_chars` 加回来，它会红。
    #[test]
    fn first_user_is_full_text_not_truncated() {
        let db = fresh();
        let long: String = "中".repeat(200);
        let mut t = turn("t1#1", "t1", "2026-10-27T12:00:00Z");
        t.messages = vec![msg(ChatRole::User, &long)];
        append_turn(&db, &t).unwrap();

        let brief = &list_turns(&db, "t1", &TurnQuery::default()).unwrap()[0];
        assert_eq!(
            brief.first_user.chars().count(),
            200,
            "⚠️ 必须是全文 200 字 —— 后端不替渲染层决定「显示多少」"
        );
        assert!(
            !brief.first_user.ends_with('…'),
            "⚠️ 不许加省略号 —— 那是 CSS 的活（text-overflow: ellipsis）"
        );
        assert_eq!(brief.message_count, 1);
    }

    /// ⭐⭐ **结论段**：取最后一条 assistant 的最后一个非空段。
    ///
    /// 判据：agent 回复开头通常是清嗓子（「好的，我来看看…」），
    /// 信息密度最低；结论在最后。
    #[test]
    fn last_reply_is_the_conclusion_paragraph() {
        let db = fresh();
        let mut t = turn("t1#1", "t1", "2026-10-27T12:00:00Z");
        t.messages = vec![
            msg(ChatRole::User, "跑一下测试"),
            msg(ChatRole::Assistant, "好的，我来看看。"),
            msg(ChatRole::Tool, "…"),
            msg(
                ChatRole::Assistant,
                "跑完了。\n\n26 组测试全部通过，exit 0。",
            ),
        ];
        append_turn(&db, &t).unwrap();

        let brief = &list_turns(&db, "t1", &TurnQuery::default()).unwrap()[0];
        assert_eq!(
            brief.last_reply.as_deref(),
            Some("26 组测试全部通过，exit 0。"),
            "⚠️ 要的是**最后一条 assistant 的最后一个非空段**，不是第一条、不是前 200 字"
        );
        assert_eq!(brief.first_user, "跑一下测试", "first_user 仍是用户的问题");
    }

    /// 没有 assistant 消息 ⇒ `last_reply` 是 `None`，不是空串。
    ///
    /// ⚠️ 空串和 `None` 对上层意思不同：空串是「它说了但内容为空」，
    /// `None` 是「它压根没说」（中断了 / 还在跑）。
    #[test]
    fn last_reply_is_none_when_no_assistant_message() {
        let db = fresh();
        let mut t = turn("t1#1", "t1", "2026-10-27T12:00:00Z");
        t.messages = vec![msg(ChatRole::User, "在吗")];
        append_turn(&db, &t).unwrap();

        let brief = &list_turns(&db, "t1", &TurnQuery::default()).unwrap()[0];
        assert_eq!(brief.last_reply, None, "没回复就该是 None，不是空串");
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
            origin: None,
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

    // ─────────── `tool_calls` 去重（v7）：同一事实不许存两份 ───────────

    /// 先把 `chat_tool_call` 和 `chat_message` 两边写成一致（运行时就是这个形状）。
    ///
    /// 返回 (args, 已写入的 turn)。
    fn turn_with_one_tool_call(db: &Db) -> (String, ChatTurn) {
        let args = r#"{"path":"/etc/a.rs"}"#;
        // 运行时顺序：工具**先开始执行**（写 chat_tool_call），TurnEnd 才落消息。
        record_tool_start(db, &tool_rec("call_a", "bash")).unwrap();

        let mut t = turn("t1#1", "t1", "2026-10-27T12:00:00Z");
        t.messages.push(ChatMessage {
            role: ChatRole::Assistant,
            origin: None,
            content: "我查一下".into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![ChatToolCall {
                id: "call_a".into(),
                name: "bash".into(),
                arguments: args.into(),
            }],
            tool_call_id: None,
        });
        append_turn(db, &t).unwrap();
        (args.to_string(), t)
    }

    fn empty_turn_query() -> TurnQuery {
        TurnQuery {
            q: None,
            from: None,
            to: None,
            limit: None,
            cursor: None,
        }
    }

    /// 落盘只留指针，但**读回来必须和写入前一模一样**。
    ///
    /// 这是 v7 的及格线：省空间的前提是「信息一点不少」。
    ///
    /// ⚠️ 三处读各自的 SQL 是分开写的（不是共一个函数），所以两处都要过一遍。
    #[test]
    fn tool_calls_dedup_keeps_arguments_on_read_back() {
        let db = fresh();
        let (args, _) = turn_with_one_tool_call(&db);

        // ① 落盘的是 slim —— `arguments` 不该再出现在这一列里
        let raw: String = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT tool_calls FROM chat_message WHERE tool_calls IS NOT NULL \
                     ORDER BY turn_seq, seq LIMIT 1",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(
            !raw.contains("arguments"),
            "落盘不该再有 arguments（那就没省下空间）：{raw}"
        );
        assert!(
            raw.contains("call_a") && raw.contains("bash"),
            "但指针必须留着（id + name）：{raw}"
        );

        // ② `get_turn` 读回来是 full
        let got = get_turn(&db, "t1#1").unwrap().unwrap();
        let one = got
            .messages
            .iter()
            .find(|m| !m.tool_calls.is_empty())
            .expect("应该有一条带 tool_calls 的消息");
        assert_eq!(one.tool_calls[0].id, "call_a");
        assert_eq!(one.tool_calls[0].name, "bash");
        assert_eq!(
            one.tool_calls[0].arguments, args,
            "arguments 必须逐字节回来"
        );

        // ③ `list_turns_full` 是**另一条 SQL**，也得一样
        let list = list_turns_full(&db, "t1", &empty_turn_query()).unwrap();
        assert_eq!(list.len(), 1);
        let one2 = list[0]
            .messages
            .iter()
            .find(|m| !m.tool_calls.is_empty())
            .expect("list_turns_full 也该把 arguments join 回来");
        assert_eq!(one2.tool_calls[0].arguments, args);
    }

    /// `chat_tool_call` 那行不在了 ⇒ 读回来**报错**，不是静默空串。
    ///
    /// 判据：`ChatToolCall.arguments` 是 `String` 不是 `Option<String>` ——
    /// 静默给空串等于把「查不了」伪装成「没参数」。
    #[test]
    fn missing_tool_call_row_fails_loudly_not_empty_arguments() {
        let db = fresh();
        turn_with_one_tool_call(&db);
        // 模拟：崩掉了 / 迁移漏了 —— 调用流水那行不在
        db.with(|c| {
            c.execute("DELETE FROM chat_tool_call WHERE call_id = 'call_a'", [])?;
            Ok(())
        })
        .unwrap();

        let r = get_turn(&db, "t1#1");
        let e = r.expect_err("缺行必须报错，不能静默返回空 arguments");
        let msg = format!("{e}");
        assert!(
            msg.contains("tool_calls") || msg.contains("arguments"),
            "报错得说清楚是 tool_calls 坏了，而不是一个看不懂的 SQL 错：{msg}"
        );
    }

    /// v7 迁移：把**旧形状**（带 `arguments`）改成 slim，且跑两次结果不变。
    ///
    /// ⚠️ 幂等的判据是「第一条元素还有没有 `arguments`」——
    /// 这里故意跑两遍，第二遍必须一行不改。
    #[test]
    fn v7_migration_slims_old_rows_and_is_idempotent() {
        let db = fresh();
        let (args, _) = turn_with_one_tool_call(&db);

        // 把那一行改回**旧形状**（带 arguments），模拟升级前的库
        let full = format!(
            r#"[{{"id":"call_a","name":"bash","arguments":{}}}]"#,
            serde_json::to_string(&args).unwrap()
        );
        db.with(|c| {
            c.execute("UPDATE chat_message SET tool_calls = ?1", [&full])?;
            Ok(())
        })
        .unwrap();

        // 迁移前：读得出来（旧形状直接反序列化）
        assert_eq!(
            get_turn(&db, "t1#1").unwrap().unwrap().messages[2].tool_calls[0].arguments,
            args
        );

        // 跑 v7
        db.with(|c| Ok(c.execute_batch(V7)?)).unwrap();
        let after1: String = db
            .with(|c| Ok(c.query_row("SELECT tool_calls FROM chat_message", [], |r| r.get(0))?))
            .unwrap();
        assert!(
            !after1.contains("arguments"),
            "v7 没把 arguments 剥掉：{after1}"
        );

        // 再跑一遍 —— 必须一模一样（幂等）
        db.with(|c| Ok(c.execute_batch(V7)?)).unwrap();
        let after2: String = db
            .with(|c| Ok(c.query_row("SELECT tool_calls FROM chat_message", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(after1, after2, "v7 不幂等：第二遍又改了东西");

        // 迁移后：读回来还是老样子（arguments 从 chat_tool_call join）
        assert_eq!(
            get_turn(&db, "t1#1").unwrap().unwrap().messages[2].tool_calls[0].arguments,
            args
        );
    }

    /// ⚠️ ADR 式护栏：加了迁移忘改 `SCHEMA_VERSION` ⇒ 这里先红。
    #[test]
    fn migrations_last_version_matches_schema_version() {
        let last = MIGRATIONS.last().map(|(v, _)| *v).unwrap();
        assert_eq!(
            last, SCHEMA_VERSION,
            "MIGRATIONS 的最后一项（v{last}）跟 SCHEMA_VERSION（v{SCHEMA_VERSION}）对不上"
        );

        // 版本号必须从 1 连续到 SCHEMA_VERSION，不跳版
        let got: Vec<i64> = MIGRATIONS.iter().map(|(v, _)| *v).collect();
        let want: Vec<i64> = (1..=SCHEMA_VERSION).collect();
        assert_eq!(got, want, "迁移版本必须从 1 连续、不跳版、不重号");
    }

    /// 第三处 SQL（`dump_chat_day`）也得拿到 `arguments`。
    ///
    /// ## ⚠️ 测的必须是 `dump_chat_day`，不是 `dump_day`
    ///
    /// 我第一版这条测的是 `dump_day`，它读的是 `chat_tool_call` 的
    /// `name` / `arguments`，**压根不碰 `chat_message.tool_calls`** ——
    /// 改不改都绿，是条没有分辨力的测试。负向验证（摘掉 join 看红不红）
    /// 当场把它打回来了，同时暴露出 `dump_chat_day` 这一处**零覆盖**。
    ///
    /// 分辨力在哪：摘掉 `dump_chat_day` 里的 `TOOL_CALLS_EXPR`，
    /// `tool_calls` 就是 `[{"id":…,"name":…}]`，而
    /// `Vec<ChatToolCall>` 的 `arguments` 是 `String` 不是 `Option` ⇒
    /// 反序列化失败 ⇒ 档里冒出「tool_calls 不是合法 JSON」。
    #[test]
    fn dump_chat_day_still_sees_tool_calls_after_dedup() {
        let db = fresh();
        let (_args, _) = turn_with_one_tool_call(&db);
        // turn 的 `started_at` = 2026-10-27T12:00:00Z，按 UTC 切天
        let d = dump_chat_day(
            &db,
            "t1",
            chrono::NaiveDate::from_ymd_opt(2026, 10, 27).unwrap(),
            0,
        )
        .unwrap();
        assert_eq!(d.calls, 1, "这一天应该有 1 次调用");
        assert!(
            !d.content.contains("不是合法 JSON"),
            "消息侧 tool_calls 必须反序列化成功 —— 出现这行就说明 join 没接上：\n{}",
            d.content
        );
        assert!(
            !d.content.contains("模型消息里没声明"),
            "`call_a` 是模型声明过的，不该走「流水里有、消息里没声明」的兜底 ——\n\
             走兜底同样说明消息侧的 tool_calls 没被正确读出来：\n{}",
            d.content
        );
        assert!(
            d.content.contains("bash"),
            "档里得出现工具名：\n{}",
            d.content
        );
        assert!(
            d.content.contains("/etc/a.rs"),
            "参数正文也得在：\n{}",
            d.content
        );
    }

    /// 「模型声明了工具调用，但那个工具**没执行**」⇒ 这一条不能只存指针。
    ///
    /// 真实路径：`tool_audit.rs` 里 `record_tool_start` 失败只 `tracing::error!`
    /// 不中断；模型返回的 `tool_calls` 也不一定都执行。
    /// 对这些孤儿引用若剥掉 `arguments`，读的时候 join 不到 ⇒ 整轮历史读不出来。
    #[test]
    fn orphan_tool_call_keeps_full_arguments_and_stays_readable() {
        let db = fresh();
        // ⚠️ 故意**不**写 chat_tool_call —— 只有消息侧声明了这次调用
        let args = r#"{"path":"/etc/orphan.rs"}"#;
        let mut t = turn("t1#9", "t1", "2026-10-27T13:00:00Z");
        t.messages.push(ChatMessage {
            role: ChatRole::Assistant,
            origin: None,
            content: "我想想".into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![ChatToolCall {
                id: "call_orphan".into(),
                name: "read".into(),
                arguments: args.into(),
            }],
            tool_call_id: None,
        });
        append_turn(&db, &t).unwrap();

        // ① 落盘必须是**全文**
        let raw: String = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT tool_calls FROM chat_message WHERE tool_calls IS NOT NULL",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(
            raw.contains("arguments"),
            "孤儿引用必须保留 arguments，否则读回来就是 null：{raw}"
        );

        // ② 而且读得出来（这是重点：不能因为一个缺行把整轮封死）
        let got = get_turn(&db, "t1#9").unwrap().unwrap();
        let one = got
            .messages
            .iter()
            .find(|m| !m.tool_calls.is_empty())
            .expect("带声明的消息必须在");
        assert_eq!(one.tool_calls[0].arguments, args);
    }

    /// 一条消息里**有一个**孤儿就整体存全文 —— 不能一半 slim。
    #[test]
    fn one_orphan_among_known_calls_forces_full_shape() {
        let db = fresh();
        // call_known 有流水，call_orphan 没有
        record_tool_start(&db, &tool_rec("call_known", "bash")).unwrap();

        let mut t = turn("t1#1", "t1", "2026-10-27T12:00:00Z");
        t.messages.push(ChatMessage {
            role: ChatRole::Assistant,
            origin: None,
            content: "两个都调".into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![
                ChatToolCall {
                    id: "call_known".into(),
                    name: "bash".into(),
                    arguments: r#"{"path":"/etc/a.rs"}"#.into(),
                },
                ChatToolCall {
                    id: "call_orphan".into(),
                    name: "read".into(),
                    arguments: r#"{"path":"/etc/b.rs"}"#.into(),
                },
            ],
            tool_call_id: None,
        });
        append_turn(&db, &t).unwrap();

        let raw: String = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT tool_calls FROM chat_message WHERE tool_calls IS NOT NULL",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(
            raw.contains("arguments"),
            "其中有一个孤儿就得整体存全文：{raw}"
        );

        // 两个参数都得读得出来
        let got = get_turn(&db, "t1#1").unwrap().unwrap();
        let one = got
            .messages
            .iter()
            .find(|m| !m.tool_calls.is_empty())
            .unwrap();
        assert_eq!(one.tool_calls.len(), 2);
        assert_eq!(one.tool_calls[0].arguments, r#"{"path":"/etc/a.rs"}"#);
        assert_eq!(one.tool_calls[1].arguments, r#"{"path":"/etc/b.rs"}"#);
    }

    /// v7 迁移也守同一条规矩：**孤儿行不剥离**。
    #[test]
    fn v7_migration_leaves_orphan_rows_full() {
        let db = fresh();
        // 造一条**旧形状**且引用不存在的调用
        let full = r#"[{"id":"call_ghost","name":"read","arguments":"{\"path\":\"/g\"}"}]"#;
        db.with(|c| {
            c.execute(
                "INSERT INTO chat_turn (id, agent_id, started_at) VALUES ('t9#1','t9','2026-10-27T00:00:00Z')",
                [],
            )?;
            let seq = c.last_insert_rowid();
            c.execute(
                "INSERT INTO chat_message (turn_seq, seq, role, content, tool_calls)
                 VALUES (?1, 0, 'assistant', 'x', ?2)",
                params![seq, full],
            )?;
            Ok(())
        })
        .unwrap();

        db.with(|c| Ok(c.execute_batch(V7)?)).unwrap();

        let after: String = db
            .with(|c| Ok(c.query_row("SELECT tool_calls FROM chat_message", [], |r| r.get(0))?))
            .unwrap();
        assert!(
            after.contains("arguments"),
            "v7 不该剥离孤儿行（剥了就再也读不出来）：{after}"
        );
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

        let got = list_tool_calls(&db, "t1", &ToolCallQuery::default())
            .unwrap()
            .items;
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

        let got = list_tool_calls(&db, "t1", &ToolCallQuery::default())
            .unwrap()
            .items;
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
            list_tool_calls(&db, "t1", &ToolCallQuery::default())
                .unwrap()
                .items
                .len(),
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

        let got = list_tool_calls(&db, "t1", &ToolCallQuery::default())
            .unwrap()
            .items;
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

        let got = list_tool_calls(&db, "t1", &ToolCallQuery::default())
            .unwrap()
            .items;
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].ok, Some(true), "既成事实不该被后来的 start 抹掉");
        assert_eq!(got[0].elapsed_ms, Some(9));
    }

    /// ⚠️⚠️ 三态**必须分开**：`failed` **不含** `ok IS NULL`。
    ///
    /// 旧的 `only_failed: bool` 是「`0` 或 `NULL` 一起捞」——
    /// 那正是 §9.2 要废掉布尔谓词的原因：
    /// 「跑了但错」和「不知道跑没跑」对审计意义**相反**，
    /// 混一堆之后看审计的人分不清「工具坏了」还是「进程崩了」。
    #[test]
    fn failed_filter_excludes_pending() {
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

        let ids_for = |f: OkFilter| -> Vec<String> {
            list_tool_calls(
                &db,
                "t1",
                &ToolCallQuery {
                    ok: Some(f),
                    ..Default::default()
                },
            )
            .unwrap()
            .items
            .into_iter()
            .map(|r| r.call_id)
            .collect()
        };

        let failed = ids_for(OkFilter::Failed);
        assert_eq!(failed, vec!["bad1"], "failed 只该有真失败的");
        assert!(
            !failed.contains(&"ghost".to_string()),
            "❌ 没结果的不算 failed —— 那是「不知道」，不是「失败」"
        );

        let pending = ids_for(OkFilter::Pending);
        assert_eq!(pending, vec!["ghost"], "pending 只该有没有结果的");

        let succeeded = ids_for(OkFilter::Succeeded);
        assert_eq!(succeeded, vec!["ok1"]);
    }

    /// 按工具名过滤。
    #[test]
    fn filter_by_tool_name() {
        let db = fresh();
        record_tool_start(&db, &tool_rec("c1", "read")).unwrap();
        record_tool_start(&db, &tool_rec("c2", "bash")).unwrap();

        let got = list_tool_calls(
            &db,
            "t1",
            &ToolCallQuery {
                name: Some("read".into()),
                ..Default::default()
            },
        )
        .unwrap()
        .items;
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
            list_tool_calls(&db, "t1", &ToolCallQuery::default())
                .unwrap()
                .items
                .len(),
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
            list_tool_calls(&db, "t1", &ToolCallQuery::default())
                .unwrap()
                .items
                .len(),
            1
        );
        assert_eq!(
            list_tool_calls(&db, "t2", &ToolCallQuery::default())
                .unwrap()
                .items
                .len(),
            1
        );
        assert_eq!(
            list_tool_calls(&db, "t3", &ToolCallQuery::default())
                .unwrap()
                .items
                .len(),
            0
        );
    }

    /// 同一个 turn 里两个不同 call_id 是两行（同名工具并发）。
    #[test]
    fn same_tool_same_turn_different_calls_are_two_rows() {
        let db = fresh();
        record_tool_start(&db, &tool_rec("c1", "read")).unwrap();
        record_tool_start(&db, &tool_rec("c2", "read")).unwrap();

        let got = list_tool_calls(&db, "t1", &ToolCallQuery::default())
            .unwrap()
            .items;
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
        assert_eq!(list_turns(&db, "", &TurnQuery::default()).unwrap().len(), 0);
        assert_eq!(count_turns(&db, "").unwrap(), 0);
    }

    // ══════════════ 审计查询：docs/tool-design.md §9 的每条判据 ══════════════

    /// 造 `n` 条流水。**故意让时间戳撞车**（真库里 28% 撞车），
    /// 用来证明「cursor 靠 seq 不靠时间」。
    fn seed_tools(db: &Db, agent: &str, n: usize) {
        for i in 0..n {
            let call_id = format!("c{i}");
            let turn_id = format!("{agent}#{}", i / 3);
            let mut r = tool_rec(&call_id, if i % 2 == 0 { "read" } else { "bash" });
            r.agent_id = agent.into();
            r.turn_id = turn_id.clone();
            r.iter = (i % 3) as u32 + 1;
            // ⚠️ 只有 5 个不同时间戳 ⇒ 大量撞车（真库同理）
            r.started_at = format!("2026-10-27T12:00:{:02}Z", i % 5);
            r.arguments = format!(r#"{{"path":"/tmp/f{i}.rs"}}"#);
            record_tool_start(db, &r).unwrap();

            // ⚠️ `record_tool_start` **硬编码** `ok = NULL`（start 时还没有结果），
            //    所以要造出三态必须再补一条 complete。这本身就说明
            //    「列不是一次写全的」—— 写对了。
            match i % 3 {
                0 => {
                    record_tool_complete(
                        db,
                        &ToolCallOutcome {
                            agent_id: agent,
                            turn_id: &turn_id,
                            call_id: &call_id,
                            ok: true,
                            elapsed_ms: 10,
                            detail: "",
                            result_size: 5,
                        },
                    )
                    .unwrap();
                }
                1 => {
                    record_tool_complete(
                        db,
                        &ToolCallOutcome {
                            agent_id: agent,
                            turn_id: &turn_id,
                            call_id: &call_id,
                            ok: false,
                            elapsed_ms: 20,
                            detail: "boom",
                            result_size: 0,
                        },
                    )
                    .unwrap();
                }
                // 2 ⇒ **不写 complete** ⇒ ok 保持 NULL（「不知道跑没跑」）
                _ => {}
            }
        }
    }

    /// ⭐⭐⭐ **cursor 翻页不重复、不遗漏** —— 这是加 `seq` 的唯一理由。
    ///
    /// 反例（旧实现）：`ORDER BY started_at DESC, turn_id DESC, iter DESC`
    /// 在这批数据上定不住一行（大量撞车），翻页会重复读。
    #[test]
    fn cursor_paging_has_no_duplicates_and_no_gaps() {
        let db = fresh();
        seed_tools(&db, "t1", 17);

        let mut seen: Vec<i64> = vec![];
        let mut cursor = None;
        let mut rounds = 0;
        loop {
            rounds += 1;
            assert!(rounds < 20, "翻页没收敛（死循环）");
            let q = ToolCallQuery {
                limit: Some(5),
                cursor,
                ..Default::default()
            };
            let page = list_tool_calls(&db, "t1", &q).unwrap();
            seen.extend(page.items.iter().map(|i| i.seq));
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }

        assert_eq!(
            seen.len(),
            17,
            "17 条应当一条不多一条不少，实际 {}",
            seen.len()
        );
        let mut uniq = seen.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(uniq.len(), 17, "❌ 翻页出现了重复行 —— cursor 没定住");
        // 而且是**倒序**（最新在前）
        assert!(seen.windows(2).all(|w| w[0] > w[1]), "应当严格倒序");
    }

    /// ⭐ `matched` / `scanned` 是两个数：只给一个就分不出
    /// 「真的只有 3 条」和「筛条件太窄」。
    #[test]
    fn status_reports_both_matched_and_scanned() {
        let db = fresh();
        seed_tools(&db, "t1", 12);

        let q = ToolCallQuery {
            name: Some("read".into()),
            ..Default::default()
        };
        let page = list_tool_calls(&db, "t1", &q).unwrap();
        assert_eq!(page.status.matched, 6, "read 有 6 条");
        assert_eq!(page.status.scanned, 12, "库里一共 12 条");
    }

    /// ⭐⭐ **三态筛选不许混**：`failed` 不能把 `ok IS NULL` 一起捞进来。
    ///
    /// 这正是 `only_failed: bool` 那个形状的病。
    #[test]
    fn ok_filter_keeps_three_states_apart() {
        let db = fresh();
        seed_tools(&db, "t1", 9); // 0/3/6 成功、1/4/7 失败、2/5/8 没结果

        let count = |f: OkFilter| {
            list_tool_calls(
                &db,
                "t1",
                &ToolCallQuery {
                    ok: Some(f),
                    ..Default::default()
                },
            )
            .unwrap()
            .status
            .matched
        };

        assert_eq!(count(OkFilter::Succeeded), 3);
        assert_eq!(count(OkFilter::Failed), 3);
        assert_eq!(count(OkFilter::Pending), 3);

        // ⚠️ 加起来必须等于总数 —— 没有一条被两边同时算、也没有漏网
        assert_eq!(
            count(OkFilter::Succeeded) + count(OkFilter::Failed) + count(OkFilter::Pending),
            9
        );
    }

    /// 关键字是**子串**匹配，且三列都搜。
    #[test]
    fn keyword_searches_name_arguments_and_detail() {
        let db = fresh();
        let mut r = tool_rec("c1", "read");
        r.arguments = r#"{"path":"/tmp/needle.rs"}"#.into();
        record_tool_start(&db, &r).unwrap();
        let mut r2 = tool_rec("c2", "bash");
        r2.arguments = "{}".into();
        record_tool_start(&db, &r2).unwrap();
        // ⚠️ `detail` 只在 complete 时写（start 硬编码不写）⇒ 必须补一条
        record_tool_complete(
            &db,
            &ToolCallOutcome {
                agent_id: "t1",
                turn_id: "t1#1",
                call_id: "c2",
                ok: false,
                elapsed_ms: 1,
                detail: "timed out on needle",
                result_size: 0,
            },
        )
        .unwrap();

        let hit = |kw: &str| {
            list_tool_calls(
                &db,
                "t1",
                &ToolCallQuery {
                    q: Some(kw.into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .status
            .matched
        };

        assert_eq!(hit("needle"), 2, "arguments 和 detail 都该被搜到");
        assert_eq!(hit("read"), 1, "name 也该被搜到");
        assert_eq!(hit("完全不存在的词"), 0);
    }

    /// 时间范围是**闭区间**。
    #[test]
    fn time_range_is_inclusive() {
        let db = fresh();
        let mut a = tool_rec("c1", "read");
        a.started_at = "2026-10-27T10:00:00Z".into();
        record_tool_start(&db, &a).unwrap();
        let mut b = tool_rec("c2", "read");
        b.started_at = "2026-10-27T12:00:00Z".into();
        record_tool_start(&db, &b).unwrap();

        let page = list_tool_calls(
            &db,
            "t1",
            &ToolCallQuery {
                from: Some("2026-10-27T10:00:00Z".into()),
                to: Some("2026-10-27T12:00:00Z".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(page.status.matched, 2, "两端都算（闭区间）");
    }

    /// ⭐ `limit` 超上限要 **clamp 且如实报**（§9.4：不静默夹）。
    #[test]
    fn oversized_limit_is_clamped_and_reported() {
        let db = fresh();
        seed_tools(&db, "t1", 5);

        let page = list_tool_calls(
            &db,
            "t1",
            &ToolCallQuery {
                limit: Some(9999),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(page.status.limit_requested, Some(9999));
        assert_eq!(page.status.limit_applied, AUDIT_MAX_PAGE_SIZE);
        assert!(
            page.status.limit_clamped(),
            "被夹了就必须能被调用方看出来 —— 不许静默"
        );
    }

    /// ⭐⭐ **只看自己**（默认 scope）：`scanned` 只数自己那几笔。
    ///
    /// ⚠️ 2026-11-25 前这个测试叫 `agents_cannot_see_each_other`，后半还验了
    /// 「拿 alice 名义读 bob 的 seq ⇒ 读不到」。那个断言在 #950 拍板后
    /// **不再成立也不该成立**：`legion_audit` 支持 `scope: "all"` 之后，
    /// 「跨 agent 读不到」已经不是不变量了（列表里就能拿到别人的 seq）。
    ///
    /// ⇒ 后半拆去了 `detail_takes_any_seq_and_reports_the_real_owner`，
    /// 并且**换了个更硬的判据**：不是「读不到」，是「读到了、且属主写对了」。
    /// 把一条安全闸门删掉而不给替代品，比一开始就没有它更糟。
    #[test]
    fn self_scope_sees_only_its_own() {
        let db = fresh();
        seed_tools(&db, "alice", 3);
        seed_tools(&db, "bob", 4);

        let a = list_tool_calls(&db, "alice", &ToolCallQuery::default()).unwrap();
        assert_eq!(a.status.scanned, 3, "alice 只有自己的 3 条");
        assert_eq!(a.status.matched, 3, "没筛选 ⇒ matched 等于自己的总数");
        assert!(
            a.items.iter().all(|i| i.agent_id == "alice"),
            "❌ 只看自己时混进了别人的行"
        );
    }

    /// ⭐⭐ `detail` 按 `seq` 取 —**任何agent的都能取到**，但属主必须写对。
    ///
    /// 判据不是「能取到就算过」（那只要不报错就绿），是
    /// **`rec.agent_id == "bob"`** —— 实现在这里写成调用者就立刻红。
    #[test]
    fn detail_takes_any_seq_and_reports_the_real_owner() {
        let db = fresh();
        seed_tools(&db, "alice", 3);
        seed_tools(&db, "bob", 4);

        let b_first = list_tool_calls(&db, "bob", &ToolCallQuery::default())
            .unwrap()
            .items[0]
            .seq;

        let rec = get_tool_call(&db, b_first)
            .unwrap()
            .expect("按 seq 取时别人的流水也要能拿到（否则「谁删的」查不下去）");
        assert_eq!(
            rec.agent_id, "bob",
            "❌ 属主写错了 —— 返回的必须是这条记录的 agent，不是调用者"
        );
    }

    // ─────────────── #950：scope（self / 指定 agent / all）───────────────

    /// ⭐⭐ `All` 能看到**每一个人**，且每行都带属主；`scanned` 变全库。
    #[test]
    fn all_scope_sees_every_agent_and_tags_each_row() {
        let db = fresh();
        seed_tools(&db, "alice", 3);
        seed_tools(&db, "bob", 4);

        let page =
            list_tool_calls_scoped(&db, ToolCallScope::All, &ToolCallQuery::default()).unwrap();

        assert_eq!(
            page.status.scanned, 7,
            "⚠️ 跨 agent 时 scanned 是**全库**总数，不是某个人的"
        );
        assert_eq!(page.status.matched, 7, "没筛选 ⇒ matched 也是全库");
        assert_eq!(page.items.len(), 7, "两个 agent 的都要出来");

        // 每行都得能说出「这是谁的」—— 这是 All 下的硬要求
        for it in &page.items {
            assert!(
                it.agent_id == "alice" || it.agent_id == "bob",
                "属主写错了：{:?}",
                it.agent_id
            );
        }
        let owners: std::collections::BTreeSet<&str> =
            page.items.iter().map(|i| i.agent_id.as_str()).collect();
        assert_eq!(
            owners.len(),
            2,
            "❌ 两个 agent 都得出现，只剩一个说明筛选泄露了"
        );
    }

    /// ⭐⭐⭐ `All` **不带任何筛选**，且**带 cursor** —— 这是全仓第一次跑到
    /// `build_filter` 返回**空串**的那条路径。
    ///
    /// 没有 [`push_condition`] 的话，拼出来的 SQL 会是
    /// `FROM chat_tool_call AND seq < ?1`（语法错误）—— 而 `Agent` 分支永远
    /// 先塞一个 `agent_id = ?1` 挡在前面，所以**只测 self 的话它一直绿着**。
    /// 这条测试的存在就是为了让那个坑当场现形。
    #[test]
    fn all_scope_pages_by_seq_without_gaps_or_repeats() {
        let db = fresh();
        seed_tools(&db, "alice", 5);
        seed_tools(&db, "bob", 6);
        seed_tools(&db, "t3", 6);

        let mut seen: Vec<i64> = vec![];
        let mut cursor = None;
        let mut rounds = 0;
        loop {
            rounds += 1;
            assert!(rounds < 20, "翻页没收敛（死循环）");
            let q = ToolCallQuery {
                limit: Some(4),
                cursor,
                ..Default::default()
            };
            let page = list_tool_calls_scoped(&db, ToolCallScope::All, &q).unwrap();
            assert_eq!(page.status.scanned, 17, "全库 17 条，跨页不变");
            seen.extend(page.items.iter().map(|i| i.seq));
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }

        assert_eq!(
            seen.len(),
            17,
            "5+6+6 应当一条不多一条不少，实际 {}",
            seen.len()
        );
        let mut uniq = seen.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(
            uniq.len(),
            17,
            "❌ 跨 agent 翻页出现重复行 —— cursor 没定住"
        );
        assert!(
            seen.windows(2).all(|w| w[0] > w[1]),
            "❌ 跨 agent 也必须严格 `seq DESC`（别改成 started_at）"
        );
    }

    /// `All` + 筛选条件 + cursor：三个维度同时用。
    #[test]
    fn all_scope_with_a_filter_and_cursor_still_pages() {
        let db = fresh();
        seed_tools(&db, "alice", 6);
        seed_tools(&db, "bob", 6);

        let mut seen: Vec<i64> = vec![];
        let mut cursor = None;
        loop {
            let q = ToolCallQuery {
                name: Some("read".into()),
                limit: Some(2),
                cursor,
                ..Default::default()
            };
            let page = list_tool_calls_scoped(&db, ToolCallScope::All, &q).unwrap();
            // ⚠️ 两个数不能混：matched 是筛完的，scanned 是全库的
            assert_eq!(page.status.matched, 6, "两个 agent 各 3 条 read");
            assert_eq!(page.status.scanned, 12, "scanned 不受筛选影响");
            seen.extend(page.items.iter().map(|i| i.seq));
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }

        assert_eq!(seen.len(), 6, "6 条 read 应当一条不少，实际 {}", seen.len());
        let mut uniq = seen.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(uniq.len(), 6, "❌ 重复读");
    }

    /// `Agent` 分支：只看别人时，自己的不能混进来。
    #[test]
    fn agent_scope_pins_to_one_agent_and_ignores_others() {
        let db = fresh();
        seed_tools(&db, "alice", 3);
        seed_tools(&db, "bob", 4);

        let page =
            list_tool_calls_scoped(&db, ToolCallScope::Agent("bob"), &ToolCallQuery::default())
                .unwrap();

        assert_eq!(page.status.scanned, 4, "只看 bob ⇒ scanned 数 bob 的 4 条");
        assert_eq!(page.items.len(), 4);
        assert!(
            page.items.iter().all(|i| i.agent_id == "bob"),
            "❌ 只看 bob 却混进了 alice 的行"
        );
    }

    /// 列表给**摘要 + 原始大小**，详情给**全文** —— 两级，不是截断。
    #[test]
    fn list_gives_preview_detail_gives_everything() {
        let db = fresh();
        let big = "x".repeat(ARGS_PREVIEW_BYTES * 3);
        let mut r = tool_rec("c1", "write");
        r.arguments = big.clone();
        r.started_at = "2026-10-27T12:00:00Z".into();
        record_tool_start(&db, &r).unwrap();

        let brief = &list_tool_calls(&db, "t1", &ToolCallQuery::default())
            .unwrap()
            .items[0];

        assert!(brief.args_preview.len() < big.len(), "列表是摘要，不是全文");
        assert!(brief.args_preview.ends_with('…'), "截了就要明说");
        assert_eq!(brief.args_size, big.len(), "原始大小要如实给");

        // ⭐ 详情一个字都不少
        let full = get_tool_call(&db, brief.seq).unwrap().unwrap();
        assert_eq!(full.arguments, big, "详情必须是全文");
    }

    /// 中文参数**不能按字节硬切**（3 字节/字，切断会 panic）。
    #[test]
    fn preview_does_not_split_utf8() {
        let db = fresh();
        let mut r = tool_rec("c1", "write");
        r.arguments = "中文".repeat(ARGS_PREVIEW_BYTES); // 远超上限
        r.started_at = "2026-10-27T12:00:00Z".into();
        record_tool_start(&db, &r).unwrap();

        let page = list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
        let p = &page.items[0].args_preview;
        assert!(p.ends_with('…'));
        assert!(p.chars().count() > 1, "不该切成空串");
    }

    // ─────────────── #387：详情里的结果正文 ───────────────

    /// 造一条「turn 已写 + 调用已记 + 可选结果正文」的记录，返回那条的 seq。
    ///
    /// ⚠️ 不直接用 `dump_day_tests::seed_call` —— 那是另一个子模块的私有函数。
    /// 这里的 `end_reason` 特意留 `None`：真实数据里「正常完成」就是这样。
    fn seed_call_in_detail(db: &Db, turn_id: &str, call_id: &str, body: Option<&str>) -> i64 {
        let plain = |role: ChatRole, content: &str, tool_call_id: Option<&str>| ChatMessage {
            role,
            origin: None,
            content: content.into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![],
            tool_call_id: tool_call_id.map(String::from),
        };
        let mut messages = vec![plain(ChatRole::User, "跑一下", None)];
        if let Some(r) = body {
            messages.push(plain(ChatRole::Tool, r, Some(call_id)));
        }
        append_turn(
            db,
            &ChatTurn {
                usage: None,
                id: turn_id.into(),
                agent_id: "t1".into(),
                started_at: "2026-11-19T01:00:00.000Z".into(),
                elapsed_ms: Some(1000),
                end_reason: None,
                last_finish: None,
                error: None,
                messages,
                seq: None,
            },
        )
        .unwrap();

        record_tool_start(
            db,
            &ToolCallRecord {
                agent_id: "t1".into(),
                turn_id: turn_id.into(),
                call_id: call_id.into(),
                iter: 1,
                name: "bash".into(),
                arguments: r#"{"command":"ls"}"#.into(),
                ok: None,
                elapsed_ms: None,
                detail: None,
                result_size: None,
                started_at: "2026-11-19T01:00:00.000Z".into(),
            },
        )
        .unwrap();

        list_tool_calls(db, "t1", &ToolCallQuery::default())
            .unwrap()
            .items[0]
            .seq
    }

    /// ⭐ 结果正文原样读出来（不截）。后端给全文，截多少是渲染层的事（§9.5）。
    #[test]
    fn tool_call_with_result_returns_body_verbatim() {
        let db = fresh();
        let body = "第一行\n第二行\n{\"json\": true}";
        let seq = seed_call_in_detail(&db, "t1#1", "c1", Some(body));

        let w = get_tool_call_with_result(&db, "t1", seq)
            .unwrap()
            .expect("该有这条");
        assert_eq!(w.result.as_deref(), Some(body), "正文必须逐字原样");
        assert!(w.turn_ended, "turn 行存在 ⇒ 已收尾");
        assert_eq!(w.call.name, "bash", "原有字段不能被新查询弄丢");
    }

    /// ⭐⭐ turn 行**不存在** ⇒ 还没 TurnEnd ⇒ `turn_ended = false`。
    ///
    /// 这条钉住 LEFT JOIN：`chat_tool_call` **没有外键**到 `chat_turn`
    /// （工具事件在轮次中间就到，turn 要 TurnEnd 才写）。
    /// 改成 INNER JOIN 这条就查不到了 —— 界面上会变成「这条不存在」
    /// 而不是「还没写完」（真库实测 232 条这种）。
    #[test]
    fn tool_call_without_turn_row_is_unfinished_not_missing() {
        let db = fresh();
        // 只写 call，**不**写 turn
        let mut r = tool_rec("c1", "bash");
        r.started_at = "2026-11-19T01:00:00.000Z".into();
        record_tool_start(&db, &r).unwrap();
        let seq = list_tool_calls(&db, "t1", &ToolCallQuery::default())
            .unwrap()
            .items[0]
            .seq;

        let w = get_tool_call_with_result(&db, "t1", seq)
            .unwrap()
            .expect("❌ 用 INNER JOIN 的话这条会凭空消失");
        assert_eq!(w.result, None);
        assert!(!w.turn_ended, "turn 行不存在 ⇒ 还没收尾");
    }

    /// ⭐⭐⭐ turn 行**存在**但正文不在 ⇒ 真丢了。
    ///
    /// ## ⚠️ 这条专门钉住那个差点写错的判据
    ///
    /// 真实数据里「正常跑完」的 turn，`end_reason` 也是 **NULL**
    /// （`chat_log_hook::EndReason`：`Completed` 与 `Unknown` 都落 `None`）。
    /// 所以 `end_reason IS NOT NULL` **不能**当「收尾了」用 ——
    /// 那样每个正常轮次都会被说成「还没写完」。
    ///
    /// 这里 `seed_call` 造的正是 `end_reason = None` 的 turn：
    /// 拿 `end_reason` 判 ⇒ `turn_ended = false`（错）；
    /// 拿 turn 行在不在判 ⇒ `true`（对）。
    #[test]
    fn tool_call_with_turn_but_no_body_is_lost() {
        let db = fresh();
        let seq = seed_call_in_detail(&db, "t1#1", "c1", None);

        // 前提：这个 turn 的 end_reason 确实是 NULL（否则这条测试就失去意义了）
        let end_reason: Option<String> = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT end_reason FROM chat_turn WHERE id = 't1#1'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(
            end_reason, None,
            "前提：正常完成的 turn，end_reason 就是 NULL"
        );

        let w = get_tool_call_with_result(&db, "t1", seq).unwrap().unwrap();
        assert_eq!(w.result, None);
        assert!(
            w.turn_ended,
            "⭐ turn 行在 ⇒ 已收尾（哪怕 end_reason 是 NULL）—— 判据不是 end_reason"
        );
    }

    /// 越权：拿 alice 的名义读 bob 的调用 ⇒ 读不到（和 `get_tool_call` 同一条安全隔离）。
    #[test]
    fn tool_call_with_result_respects_agent_isolation() {
        let db = fresh();
        let mut r = tool_rec("c1", "bash");
        r.agent_id = "bob".into();
        r.turn_id = "bob#1".into();
        record_tool_start(&db, &r).unwrap();
        let seq = list_tool_calls(&db, "bob", &ToolCallQuery::default())
            .unwrap()
            .items[0]
            .seq;

        assert!(
            get_tool_call_with_result(&db, "alice", seq)
                .unwrap()
                .is_none(),
            "❌ 越权读到了别人的工具结果"
        );
    }
}

#[cfg(test)]
mod turn_query_tests {
    use super::*;
    use crate::domain::chat::{ChatMessage, ChatRole, ChatTurn};

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    fn msg(role: ChatRole, content: &str) -> ChatMessage {
        ChatMessage {
            role,
            // ⚠️ `None` = 不关心来源（这些测试验的是别的字段）。
            //    要验 origin 进出的测试自己显式构造，别靠这个 helper。
            origin: None,
            content: content.into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![],
            tool_call_id: None,
        }
    }

    /// 造一轮；`id` 形如 `{agent}#{n}`，agent_id 从 id 前缀取。
    ///
    /// ⚠️ 第一版这里硬编码 `agent_id: "t1"`，结果越权测试验了个寂寞
    /// （alice 查不到「自己的」那条，因为它的 agent_id 其实是 t1）。
    fn seed(db: &Db, id: &str, started: &str, user: &str, reply: &str) {
        let agent = id.split('#').next().unwrap_or("t1");
        let t = ChatTurn {
            usage: None,
            id: id.into(),
            agent_id: agent.into(),
            started_at: started.into(),
            elapsed_ms: Some(1),
            end_reason: None,
            last_finish: None,
            error: None,
            messages: vec![msg(ChatRole::User, user), msg(ChatRole::Assistant, reply)],
            seq: None,
        };
        append_turn(db, &t).unwrap();
    }

    fn seed3(db: &Db) {
        seed(
            db,
            "t1#1",
            "2026-10-26T10:00:00Z",
            "帮我看看 seq 那张表",
            "看了，得加 seq。",
        );
        seed(
            db,
            "t1#2",
            "2026-10-27T11:00:00Z",
            "改一下那个迁移",
            "好了，验过一条不差。",
        );
        seed(
            db,
            "t1#3",
            "2026-10-28T12:00:00Z",
            "跑一下 workspace 测试",
            "26 组全过。",
        );
    }

    /// ⭐ 关键字是**子串**匹配，而且是搜「这一轮里**任意一条**消息」。
    ///
    /// ⚠️ 不是只搜用户问题 —— 搜「一条不差」应该命中 #2 的 **assistant 回复**。
    #[test]
    fn keyword_searches_any_message_in_the_turn() {
        let db = fresh();
        seed3(&db);

        let hits = |kw: &str| {
            list_turns(
                &db,
                "t1",
                &TurnQuery {
                    q: Some(kw.into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .len()
        };

        assert_eq!(hits("迁移"), 1, "命中用户问题");
        assert_eq!(
            hits("一条不差"),
            1,
            "⭐ 命中 assistant 回复（不只搜用户问题）"
        );
        assert_eq!(
            hits("seq"),
            1,
            "#1 的用户问题和 #2 的回复里都有『seq』—— 等等，只该有 1 条"
        );
        assert_eq!(hits("完全不存在的词"), 0);
    }

    /// 时间范围是**闭区间**。
    #[test]
    fn time_range_is_inclusive() {
        let db = fresh();
        seed3(&db);

        let n = list_turns(
            &db,
            "t1",
            &TurnQuery {
                from: Some("2026-10-27T11:00:00Z".into()),
                to: Some("2026-10-28T12:00:00Z".into()),
                ..Default::default()
            },
        )
        .unwrap()
        .len();
        assert_eq!(n, 2, "两端都算（闭区间）");
    }

    /// 关键字 + 时间 + cursor 一起用，互不干扰。
    #[test]
    fn filters_compose_with_cursor() {
        let db = fresh();
        seed3(&db);

        let page1 = list_turns(
            &db,
            "t1",
            &TurnQuery {
                limit: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(page1.len(), 2);
        assert_eq!(page1[0].id, "t1#3", "最新在前");

        // 翻下一页
        let page2 = list_turns(
            &db,
            "t1",
            &TurnQuery {
                cursor: Some(page1[1].cursor),
                limit: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(page2.len(), 1);
        assert_eq!(page2[0].id, "t1#1");
    }

    /// ⭐⭐ `days_with_turns`：某月哪些天有记录 —— 给日期选择器置灰用。
    #[test]
    fn days_with_turns_returns_only_days_that_have_records() {
        let db = fresh();
        seed3(&db); // 26 / 27 / 28 号，都在 10 月

        let days = days_with_turns(&db, "t1", 2026, 10, 0).unwrap();
        assert_eq!(
            days,
            vec!["2026-10-26", "2026-10-27", "2026-10-28"],
            "⚠️ 只有这三天有记录 —— 其余 28 天该被日历置灰"
        );

        // 别的月份没有
        assert!(days_with_turns(&db, "t1", 2026, 9, 0).unwrap().is_empty());
        // 别的 agent 没有
        assert!(days_with_turns(&db, "t2", 2026, 10, 0).unwrap().is_empty());
    }

    /// ⚠️⚠️ **跨天记录必须按本地时区分组，不是 UTC。**
    ///
    /// 这个测试守的是「不报错但数据错」那类 bug：
    /// 用 UTC 分组**不会崩**，只会让日历上「有记录的那天」错一格，
    /// 用户看到「这天置灰但其实有消息」。
    #[test]
    fn days_with_turns_respects_timezone_offset() {
        let db = fresh();
        // UTC 10-27 20:00 = 东八区 10-28 04:00
        seed(&db, "t1#1", "2026-10-27T20:00:00Z", "深夜的问题", "回复");

        // 按 UTC 看：它是 10-27
        assert_eq!(
            days_with_turns(&db, "t1", 2026, 10, 0).unwrap(),
            vec!["2026-10-27"],
            "UTC 视角"
        );

        // 按东八区看：它是 10-28 ⭐
        assert_eq!(
            days_with_turns(&db, "t1", 2026, 10, 480).unwrap(),
            vec!["2026-10-28"],
            "⚠️ 东八区视角 —— 同一条记录落在不同的『天』"
        );

        // 西五区（-300）：20:00 UTC = 15:00 当天 ⇒ 还是 10-27
        assert_eq!(
            days_with_turns(&db, "t1", 2026, 10, -300).unwrap(),
            vec!["2026-10-27"],
            "西五区视角"
        );
    }

    /// 跨月边界：UTC 10-31 20:00 = 东八区 11-01 04:00 ⇒ 查 11 月要能查到。
    #[test]
    fn days_with_turns_handles_month_boundary() {
        let db = fresh();
        seed(&db, "t1#1", "2026-10-31T20:00:00Z", "跨月", "好");

        assert!(
            days_with_turns(&db, "t1", 2026, 10, 480)
                .unwrap()
                .is_empty(),
            "东八区下这条不在 10 月了"
        );
        assert_eq!(
            days_with_turns(&db, "t1", 2026, 11, 480).unwrap(),
            vec!["2026-11-01"],
            "⚠️ 它在 11 月 1 日 —— UTC 分组会把它算进 10 月"
        );
    }

    /// `limit` 超上限要 **clamp**（不是报错，也不是静默截）。
    #[test]
    fn oversized_limit_is_clamped() {
        let db = fresh();
        seed3(&db);

        let got = list_turns(
            &db,
            "t1",
            &TurnQuery {
                limit: Some(99999),
                ..Default::default()
            },
        )
        .unwrap();
        // 只有 3 条数据，clamp 后当然还是 3 条 —— 这里验的是「不 panic、不出错」
        assert_eq!(got.len(), 3);
    }

    /// ⭐ **只看自己**：A 读不到 B 的记录。
    #[test]
    fn agents_cannot_see_each_other() {
        let db = fresh();
        seed(&db, "alice#1", "2026-10-28T10:00:00Z", "我的秘密", "收到");
        seed(&db, "bob#1", "2026-10-28T10:00:00Z", "bob 的问题", "好的");

        let alice = list_turns(&db, "alice", &TurnQuery::default()).unwrap();
        assert_eq!(alice.len(), 1);
        assert_eq!(alice[0].first_user, "我的秘密");

        // 关键字也越不过 agent 边界
        let cross = list_turns(
            &db,
            "alice",
            &TurnQuery {
                q: Some("bob".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(cross.is_empty(), "❌ 用关键字搜到了别人的记录");
    }
}

#[cfg(test)]
mod list_turns_full_tests {
    use super::*;
    use crate::domain::chat::{ChatMessage, ChatRole, ChatTurn};

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    fn msg(role: ChatRole, content: &str) -> ChatMessage {
        ChatMessage {
            role,
            // ⚠️ `None` = 不关心来源（这些测试验的是别的字段）。
            //    要验 origin 进出的测试自己显式构造，别靠这个 helper。
            origin: None,
            content: content.into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![],
            tool_call_id: None,
        }
    }

    fn seed(db: &Db, id: &str, started: &str, msgs: Vec<ChatMessage>) {
        let agent = id.split('#').next().unwrap_or("t1");
        let t = ChatTurn {
            usage: None,
            id: id.into(),
            agent_id: agent.into(),
            started_at: started.into(),
            elapsed_ms: Some(100),
            end_reason: None,
            last_finish: None,
            error: None,
            messages: msgs,
            seq: None,
        };
        append_turn(db, &t).unwrap();
    }

    /// ⭐ 核心：一次拿回**正文**，不是摘要。
    #[test]
    fn returns_full_messages_not_briefs() {
        let db = fresh();
        let long = "很长的回复".repeat(100); // 500 字
        seed(
            &db,
            "t1#1",
            "2026-10-28T10:00:00Z",
            vec![msg(ChatRole::User, "问题"), msg(ChatRole::Assistant, &long)],
        );

        let turns = list_turns_full(&db, "t1", &TurnQuery::default()).unwrap();
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].messages.len(), 2, "⭐ 带回全部消息，不是摘要");
        assert_eq!(
            turns[0].messages[1].content.chars().count(),
            500,
            "⚠️ 正文一个字都不许截"
        );
    }

    /// ⚠️ 顺序跟 `list_turns` 一致（seq 倒序，新的在前）。
    ///
    /// 两个接口顺序不一致是最容易踩的坑 —— 前端换个接口就渲染反了。
    #[test]
    fn order_matches_list_turns() {
        let db = fresh();
        seed(
            &db,
            "t1#1",
            "2026-10-26T10:00:00Z",
            vec![msg(ChatRole::User, "一")],
        );
        seed(
            &db,
            "t1#2",
            "2026-10-27T10:00:00Z",
            vec![msg(ChatRole::User, "二")],
        );
        seed(
            &db,
            "t1#3",
            "2026-10-28T10:00:00Z",
            vec![msg(ChatRole::User, "三")],
        );

        let briefs = list_turns(&db, "t1", &TurnQuery::default()).unwrap();
        let fulls = list_turns_full(&db, "t1", &TurnQuery::default()).unwrap();

        assert_eq!(
            briefs.iter().map(|b| b.id.clone()).collect::<Vec<_>>(),
            fulls.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
            "⚠️ 两个接口的**顺序和内容**必须一一对应"
        );
        assert_eq!(fulls[0].id, "t1#3", "新的在前");
    }

    /// 筛选条件跟 `list_turns` **完全一致**（这是抽 `turn_where` 的理由）。
    ///
    /// 不一致会造出「列表里有这一轮，点开却没有」—— 而且**不报错**。
    #[test]
    fn filters_match_list_turns_exactly() {
        let db = fresh();
        seed(
            &db,
            "t1#1",
            "2026-10-26T10:00:00Z",
            vec![msg(ChatRole::Assistant, "命中关键字的回复")],
        );
        seed(
            &db,
            "t1#2",
            "2026-10-27T10:00:00Z",
            vec![msg(ChatRole::User, "别的")],
        );

        for q in [
            TurnQuery {
                q: Some("关键字".into()),
                ..Default::default()
            },
            TurnQuery {
                from: Some("2026-10-27T00:00:00Z".into()),
                ..Default::default()
            },
            TurnQuery {
                to: Some("2026-10-26T23:59:59Z".into()),
                ..Default::default()
            },
            TurnQuery {
                q: Some("不存在".into()),
                ..Default::default()
            },
        ] {
            let briefs: Vec<String> = list_turns(&db, "t1", &q)
                .unwrap()
                .into_iter()
                .map(|b| b.id)
                .collect();
            let fulls: Vec<String> = list_turns_full(&db, "t1", &q)
                .unwrap()
                .into_iter()
                .map(|t| t.id)
                .collect();
            assert_eq!(briefs, fulls, "⚠️ q={:?} 下两个接口的结果必须一致", q.q);
        }
    }

    /// 没有消息的轮 —— 给空数组，不塞假数据，也不整轮丢掉。
    #[test]
    fn empty_turn_gets_empty_messages() {
        let db = fresh();
        seed(&db, "t1#1", "2026-10-28T10:00:00Z", vec![]);

        let turns = list_turns_full(&db, "t1", &TurnQuery::default()).unwrap();
        assert_eq!(turns.len(), 1, "轮本身还在（它有 started_at 等元数据）");
        assert!(turns[0].messages.is_empty(), "但没有消息就是空数组");
    }

    /// ⚠️ 只看自己 —— 一次拿全部更容易越权，这里必须钉死。
    #[test]
    fn agents_cannot_see_each_other() {
        let db = fresh();
        seed(
            &db,
            "alice#1",
            "2026-10-28T10:00:00Z",
            vec![msg(ChatRole::User, "秘密")],
        );
        seed(
            &db,
            "bob#1",
            "2026-10-28T10:00:00Z",
            vec![msg(ChatRole::User, "别的")],
        );

        let alice = list_turns_full(&db, "alice", &TurnQuery::default()).unwrap();
        assert_eq!(alice.len(), 1);
        assert_eq!(alice[0].messages[0].content, "秘密");

        let nobody = list_turns_full(&db, "__nobody__", &TurnQuery::default()).unwrap();
        assert!(nobody.is_empty(), "❌ 查到了别人的记录");
    }

    /// 跨轮的消息**不能串**（分组要按 turn_seq，不是按顺序瞎塞）。
    #[test]
    fn messages_are_grouped_by_turn_not_mixed() {
        let db = fresh();
        seed(
            &db,
            "t1#1",
            "2026-10-26T10:00:00Z",
            vec![msg(ChatRole::User, "A问"), msg(ChatRole::Assistant, "A答")],
        );
        seed(
            &db,
            "t1#2",
            "2026-10-27T10:00:00Z",
            vec![
                msg(ChatRole::User, "B问"),
                msg(ChatRole::Assistant, "B答"),
                msg(ChatRole::Tool, "B的工具结果"),
            ],
        );

        let turns = list_turns_full(&db, "t1", &TurnQuery::default()).unwrap();
        let t2 = turns.iter().find(|t| t.id == "t1#2").unwrap();
        let t1 = turns.iter().find(|t| t.id == "t1#1").unwrap();

        assert_eq!(t1.messages.len(), 2);
        assert_eq!(t2.messages.len(), 3, "⚠️ 3 条消息不能跑到别的轮里去");
        assert_eq!(t2.messages[0].content, "B问");
        assert_eq!(t2.messages[2].content, "B的工具结果");
    }

    /// cursor 翻页可用（虚拟列表往前加载要靠它）。
    /// ⭐⭐ **`list_turns_full` 必须把 seq 带出来**（2026-11-08 真 bug）
    ///
    /// ## 事故现场
    ///
    /// 用户：「滚到顶不加载更多」。
    ///
    /// 链条：`list_turns_full` 明明查了 `t.seq`、分组也用它，
    /// 但组装 `ChatTurn` 时**丢掉了** ⇒ IPC 的 `TurnDto.cursor` 只能写死 0
    /// ⇒ 前端 `oldestCursor = 0` ⇒ `beforeSeq=0` ⇒ `WHERE seq < 0` 恒空
    /// ⇒ 前端判定「到头了」把 `hasOlder` 设成 false（再也回不来）。
    ///
    /// ## 为什么原来没测出来
    ///
    /// 隔壁 `cursor_paging_works` 用的是**硬编码**的 `let last_seq = 3i64;`
    /// —— 手写的数字当然能翻页，而真实链路里前端拿到的是 0。
    /// **测试替被测对象把答案写好了，所以永远验不到。**
    ///
    /// ⇒ 这条测试必须用**返回的 seq** 去翻页，一个数字都不许手写。
    #[test]
    fn list_turns_full_exposes_seq_for_paging() {
        let db = fresh();
        for i in 1..=5 {
            seed(
                &db,
                &format!("t1#{}", i),
                &format!("2026-10-2{}T10:00:00Z", i),
                vec![msg(ChatRole::User, &format!("第{}轮", i))],
            );
        }

        // ① 第一页
        let p1 = list_turns_full(
            &db,
            "t1",
            &TurnQuery {
                limit: Some(3),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(p1.len(), 3);

        // ⭐ 每一轮都必须有 seq —— 没有就说明下游 cursor 会变成假 0
        for t in &p1 {
            assert!(
                t.seq.is_some(),
                "list_turns_full 必须填 seq（否则前端翻页游标恒为 0，加载更老永远失效）"
            );
        }

        // ⭐ seq 必须**降序**（最新在前），且真的是库里的值
        assert!(p1[0].seq > p1[1].seq, "第 1 页必须按 seq 降序");
        assert!(p1[1].seq > p1[2].seq, "第 1 页必须按 seq 降序");

        // ② 用**最后一条的 seq**（真实链路里前端就是这么拿的）翻下一页
        let cursor = p1[2].seq.expect("上面断言过有值");
        let p2 = list_turns_full(
            &db,
            "t1",
            &TurnQuery {
                limit: Some(3),
                cursor: Some(cursor),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(p2.len(), 2, "比 cursor 更老的应该还剩 2 轮");
        assert_eq!(p2[0].id, "t1#2");
        assert_eq!(p2[1].id, "t1#1");

        // ⭐ 不许和第一页重复
        for t in &p2 {
            assert!(
                !p1.iter().any(|x| x.id == t.id),
                "翻页不能重复返回 {}",
                t.id
            );
        }

        // ③ 再往前翻应该空了
        let cursor2 = p2[1].seq.expect("有值");
        let p3 = list_turns_full(
            &db,
            "t1",
            &TurnQuery {
                limit: Some(3),
                cursor: Some(cursor2),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(p3.is_empty(), "已经到头了");
    }

    #[test]
    fn cursor_paging_works() {
        let db = fresh();
        for i in 1..=5 {
            seed(
                &db,
                &format!("t1#{i}"),
                &format!("2026-10-2{i}T10:00:00Z"),
                vec![msg(ChatRole::User, &format!("第{i}轮"))],
            );
        }

        let p1 = list_turns_full(
            &db,
            "t1",
            &TurnQuery {
                limit: Some(3),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(p1.len(), 3);
        assert_eq!(p1[0].id, "t1#5");

        let p2 = list_turns_full(
            &db,
            "t1",
            &TurnQuery {
                limit: Some(3),
                cursor: Some(p1[2].messages.len() as i64),
                ..Default::default()
            },
        )
        .unwrap();
        // ⚠️ 上面故意用错 cursor 只是确认它不 panic；下面用正确的
        let _ = p2;

        let last_seq = 3i64; // t1#3 的 seq
        let p3 = list_turns_full(
            &db,
            "t1",
            &TurnQuery {
                limit: Some(3),
                cursor: Some(last_seq),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(p3.len(), 2, "3 之前的只剩 2 轮");
        assert_eq!(p3[0].id, "t1#2");
    }
}

#[cfg(test)]
mod dump_day_tests {
    use super::*;

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    /// 一条调用 + 它的结果消息（`result = None` ⇒ **不建结果消息**，造孤儿）。
    ///
    /// ⚠️ 结果消息是 `role = Tool` + `tool_call_id`，而 `dump_day` 要经过
    /// `turn_id → chat_turn.seq → chat_message.turn_seq` 两条 join 才拿得到它。
    /// 所以 **turn 必须先落盘** —— 不落盘就是「结果丢了」那个形状。
    fn seed_call(
        db: &Db,
        agent: &str,
        turn_id: &str,
        call_id: &str,
        at: &str,
        result: Option<&str>,
    ) {
        let plain = |role: ChatRole, content: &str, tool_call_id: Option<&str>| ChatMessage {
            role,
            origin: None,
            content: content.into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![],
            tool_call_id: tool_call_id.map(String::from),
        };
        let mut messages = vec![plain(ChatRole::User, "跑一下", None)];
        if let Some(r) = result {
            messages.push(plain(ChatRole::Tool, r, Some(call_id)));
        }
        append_turn(
            db,
            &ChatTurn {
                usage: None,
                id: turn_id.into(),
                agent_id: agent.into(),
                started_at: at.into(),
                elapsed_ms: None,
                end_reason: None,
                last_finish: None,
                error: None,
                messages,
                seq: None,
            },
        )
        .unwrap();

        record_tool_start(
            db,
            &ToolCallRecord {
                agent_id: agent.into(),
                turn_id: turn_id.into(),
                call_id: call_id.into(),
                iter: 1,
                name: "bash".into(),
                arguments: r#"{"command":"ls"}"#.into(),
                ok: None,
                elapsed_ms: None,
                detail: None,
                result_size: None,
                started_at: at.into(),
            },
        )
        .unwrap();
    }

    /// ⭐⭐ **切天按本地时区，不是 UTC。**
    ///
    /// `2026-11-19T16:30:00Z` 在东八区是 **11-20 00:30**。
    /// 按 UTC 切会把它算进 11-19 —— agent 说「昨天」就拿到错的档，
    /// 而且**有条数、有内容，就是日子不对**（不报错的错）。
    ///
    /// ⚠️ 测试固定传 `+480`（不走 `Local::now()`）—— 否则同一份代码
    /// 在 CI（UTC）和开发机（+8）上红绿不同。
    #[test]
    fn dump_day_splits_by_local_day_not_utc() {
        let db = fresh();
        seed_call(
            &db,
            "t1",
            "t1#1",
            "c1",
            "2026-11-19T16:30:00.000Z",
            Some("半夜跑的"),
        );

        let local_20 = dump_day(&db, "t1", day("2026-11-20"), 480).unwrap();
        assert_eq!(local_20.calls, 1, "16:30Z = 本地 11-20 00:30，该算 11-20");
        assert!(local_20.content.contains("半夜跑的"));
        assert!(
            local_20.content.contains("00:30:00"),
            "档里的时间是**本地时间**，实际：{}",
            local_20.content
        );

        let local_19 = dump_day(&db, "t1", day("2026-11-19"), 480).unwrap();
        assert_eq!(local_19.calls, 0, "按 UTC 切会错把它算进 11-19");

        // ⚠️ 负向对照：偏移为 0（UTC）时它**确实**属于 11-19 ——
        //    证明上面那个 0 是「时区算对了」，不是「记录根本没进去」。
        let utc = dump_day(&db, "t1", day("2026-11-19"), 0).unwrap();
        assert_eq!(utc.calls, 1, "同一份数据在 UTC 下属于 11-19");
    }

    /// ⭐ **结果正文一字不截**（这是「调档」跟「截断」的分界线）。
    #[test]
    fn dump_day_keeps_the_whole_result_verbatim() {
        let db = fresh();
        // 100 KB —— 远超任何上下文预算，也远超以前那个 8 KB 的 spill 预览
        let big = format!("{}\nTHE-END", "x".repeat(100 * 1024));
        seed_call(
            &db,
            "t1",
            "t1#1",
            "c1",
            "2026-11-19T01:00:00.000Z",
            Some(&big),
        );

        let d = dump_day(&db, "t1", day("2026-11-19"), 480).unwrap();
        assert_eq!(d.calls, 1);
        assert_eq!(d.result_bytes, big.len(), "字节数要是真实的全文长度");
        assert!(d.content.contains(&big), "正文必须逐字在里面");
        assert!(d.content.contains("THE-END"), "尾部不能被切掉");
    }

    /// ⭐⭐ **「有过但没了」和「本来就没有」必须分开**。
    ///
    /// 两行都是「查不到结果」，但原因完全相反：
    /// - `ok = 1` 且没结果消息 ⇒ 结果**曾经存在**，是没落盘（丢了）
    /// - `ok = NULL` 且没结果消息 ⇒ 调用没跑完，**本来就没有**
    ///
    /// 合并成一个「无结果」会让 agent 以为前者「它没输出」—— 判据就错了。
    #[test]
    fn dump_day_distinguishes_lost_result_from_unfinished_call() {
        let db = fresh();
        seed_call(&db, "t1", "t1#1", "c1", "2026-11-19T01:00:00.000Z", None);
        seed_call(&db, "t1", "t1#2", "c2", "2026-11-19T02:00:00.000Z", None);

        // c1：跑完了（有结果），但消息没落盘
        record_tool_complete(
            &db,
            &ToolCallOutcome {
                agent_id: "t1",
                turn_id: "t1#1",
                call_id: "c1",
                ok: true,
                elapsed_ms: 12,
                detail: "",
                result_size: 4096,
            },
        )
        .unwrap();
        // c2：一直没跑完 ⇒ ok 还是 NULL

        let d = dump_day(&db, "t1", day("2026-11-19"), 480).unwrap();
        assert_eq!(d.calls, 2, "两条都得进档 —— 不许因为查不到结果就不显示");
        assert_eq!(d.missing, 1, "c1 是「结果丢了」");
        assert_eq!(d.unfinished, 1, "c2 是「本来就没有」");
        assert!(
            d.content.contains("结果丢了") && d.content.contains("4096B"),
            "丢的那条要说明「当时声明多大」：{}",
            d.content
        );
        assert!(
            d.content.contains("没有结果"),
            "没跑完的那条要另说一句：{}",
            d.content
        );
    }

    /// 档只装自己的 —— `agent_id` 是**查询条件**，不是事后过滤。
    #[test]
    fn dump_day_only_contains_your_own_calls() {
        let db = fresh();
        seed_call(
            &db,
            "t1",
            "t1#1",
            "c1",
            "2026-11-19T01:00:00.000Z",
            Some("t1 的输出"),
        );
        seed_call(
            &db,
            "t3",
            "t3#1",
            "c2",
            "2026-11-19T01:00:00.000Z",
            Some("t3 的输出"),
        );

        let d = dump_day(&db, "t1", day("2026-11-19"), 480).unwrap();
        assert_eq!(d.calls, 1);
        assert!(d.content.contains("t1 的输出"));
        assert!(
            !d.content.contains("t3 的输出"),
            "别人的输出不能出现在档里：{}",
            d.content
        );
    }

    /// ⭐ **索引存在性**（结构断言，`dump_day` 快不快全看它）。
    ///
    /// ⚠️ 这条只能验「索引在」；「它在多慢的查询上能救多少」是**实测**
    /// （两个形状的数都记在 `V6` 的文档里），不是这条测试能证明的。
    /// 差别在于：索引可能建了却用不上（列类型 / 表达式不同），
    /// 而且 `dump_day` 本身**不靠它**（真库实测无索引 170 ms / 有索引 21 ms）。
    /// ⇒ 别把这条绿当成「性能没问题」。
    #[test]
    fn tool_call_index_on_messages_exists() {
        let db = fresh();
        let n: i64 = db
            .with(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' \
                     AND name = 'idx_chat_message_tool_call'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(
            n, 1,
            "V6 的索引没建 —— 走 tool_call_id 的查询会退化成全表扫（真库实测 79 秒）"
        );
    }

    /// 「那天没记录」时要能指路 —— 列出**哪些天有**。
    #[test]
    fn days_with_calls_lists_the_recent_days() {
        let db = fresh();
        seed_call(
            &db,
            "t1",
            "t1#1",
            "c1",
            "2026-11-18T01:00:00.000Z",
            Some("a"),
        );
        seed_call(
            &db,
            "t1",
            "t1#2",
            "c2",
            "2026-11-19T01:00:00.000Z",
            Some("b"),
        );
        seed_call(
            &db,
            "t1",
            "t1#3",
            "c3",
            "2026-11-19T02:00:00.000Z",
            Some("c"),
        );
        seed_call(
            &db,
            "t3",
            "t3#1",
            "c4",
            "2026-11-19T03:00:00.000Z",
            Some("d"),
        );

        let days = days_with_calls(&db, "t1", 480, 7).unwrap();
        assert_eq!(
            days,
            vec![("2026-11-19".to_string(), 2), ("2026-11-18".to_string(), 1)],
            "新的在前，而且只数自己的"
        );
    }
}

#[cfg(test)]
mod chat_dump_tests {
    use super::*;

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn plain(role: ChatRole, content: &str, tool_call_id: Option<&str>) -> ChatMessage {
        ChatMessage {
            role,
            origin: None,
            content: content.into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![],
            tool_call_id: tool_call_id.map(String::from),
        }
    }

    /// 一轮：user → assistant（带思考 + 一次工具调用）→ tool 结果。
    ///
    /// ⚠️ 工具结果里放一个**只有会话档不该有的**哨兵串（`TOOL-BODY-ONLY`），
    /// 好让「正文没被抄进来」这条能反着验。
    fn seed_turn(db: &Db, agent: &str, turn_id: &str, at: &str, call_id: &str, user_says: &str) {
        append_turn(
            db,
            &ChatTurn {
                usage: None,
                id: turn_id.into(),
                agent_id: agent.into(),
                started_at: at.into(),
                elapsed_ms: Some(3400),
                end_reason: None,
                last_finish: None,
                error: None,
                messages: vec![
                    plain(ChatRole::User, user_says, None),
                    ChatMessage {
                        reasoning: Some("先看一眼 diff\n再看测试".into()),
                        tool_calls: vec![crate::domain::chat::ChatToolCall {
                            id: call_id.into(),
                            name: "bash".into(),
                            arguments: r#"{"command":"ls"}"#.into(),
                        }],
                        ..plain(ChatRole::Assistant, "我跑一下", None)
                    },
                    plain(ChatRole::Tool, "TOOL-BODY-ONLY", Some(call_id)),
                ],
                seq: None,
            },
        )
        .unwrap();

        record_tool_start(
            db,
            &ToolCallRecord {
                agent_id: agent.into(),
                turn_id: turn_id.into(),
                call_id: call_id.into(),
                iter: 1,
                name: "bash".into(),
                arguments: r#"{"command":"ls"}"#.into(),
                ok: None,
                elapsed_ms: None,
                detail: None,
                result_size: None,
                started_at: at.into(),
            },
        )
        .unwrap();
    }

    /// ⭐⭐ 这一条是**整个工具的判据**：文字进档，**工具正文不进档**（只给指针）。
    ///
    /// 两个方向一起验 —— 只验「文字在」的话，一个「把结果也内联」的实现照样绿，
    /// 而那正是要避开的（一天 1.7 MB × 复述一遍）。
    #[test]
    fn chat_dump_carries_the_words_and_only_points_at_tool_bodies() {
        let db = fresh();
        seed_turn(
            &db,
            "t1",
            "t1#1",
            "2026-11-19T01:00:00.000Z",
            "c1",
            "帮我看下这个 PR",
        );

        let d = dump_chat_day(&db, "t1", day("2026-11-19"), 480).unwrap();

        // 正面：人话、模型的回复、思考都在
        assert!(d.content.contains("帮我看下这个 PR"), "{}", d.content);
        assert!(d.content.contains("我跑一下"), "{}", d.content);
        assert!(
            d.content.contains("> 先看一眼 diff"),
            "思考要以 `> ` 打头（这样 grep -v '^> ' 就能只看说出口的话）：{}",
            d.content
        );

        // 反面：工具**结果正文**一个字都不能进来
        assert!(
            !d.content.contains("TOOL-BODY-ONLY"),
            "工具结果正文只该在 audit 档里：{}",
            d.content
        );

        // 但读者得知道去哪儿找 —— 指针要在，而且带的是**真 seq**
        let seq = db
            .with(|conn| {
                Ok(
                    conn.query_row("SELECT seq FROM chat_tool_call LIMIT 1", [], |r| {
                        r.get::<_, i64>(0)
                    })?,
                )
            })
            .unwrap();
        assert!(
            d.content.contains(&format!("audit seq={seq}")),
            "要有指向 audit 档的 seq={seq}：{}",
            d.content
        );
        assert!(d.content.contains("### call bash"), "{}", d.content);
        assert_eq!(d.calls, 1);
        assert_eq!(d.turns, 1);
    }

    /// 切天按**本地**时区 —— 跟 `dump_day` 同一套边界（`day_bounds_utc` 只写一处）。
    ///
    /// `2026-11-19T16:30:00Z` 在东八区是 **11-20 00:30**。
    #[test]
    fn chat_dump_splits_by_local_day_not_utc() {
        let db = fresh();
        seed_turn(
            &db,
            "t1",
            "t1#1",
            "2026-11-19T16:30:00.000Z",
            "c1",
            "半夜说的话",
        );

        let local_20 = dump_chat_day(&db, "t1", day("2026-11-20"), 480).unwrap();
        assert_eq!(local_20.turns, 1, "16:30Z = 本地 11-20 00:30，该算 11-20");
        assert!(local_20.content.contains("半夜说的话"));
        assert!(
            local_20.content.contains("turn=1 00:30:00"),
            "轮头的时间是**本地时间**：{}",
            local_20.content
        );

        let local_19 = dump_chat_day(&db, "t1", day("2026-11-19"), 480).unwrap();
        assert_eq!(local_19.turns, 0, "按 UTC 切会错把它算进 11-19");

        // ⚠️ 负向对照：偏移 0（UTC）时它**确实**属于 11-19 ——
        //    证明上面的 0 是「时区算对了」，不是「记录根本没进去」。
        let utc = dump_chat_day(&db, "t1", day("2026-11-19"), 0).unwrap();
        assert_eq!(utc.turns, 1);
    }

    /// 引擎注入的告知**不是人说的话** —— 混在一起会让「我说过吗」得到错答案。
    #[test]
    fn chat_dump_marks_injected_user_messages() {
        let db = fresh();
        let mut injected = plain(ChatRole::User, "[IMPORTANT] 会话焦点变了", None);
        injected.origin = Some(ChatOrigin::Injected);
        let mut real = plain(ChatRole::User, "这句是我打的", None);
        real.origin = Some(ChatOrigin::User);
        append_turn(
            &db,
            &ChatTurn {
                usage: None,
                id: "t1#1".into(),
                agent_id: "t1".into(),
                started_at: "2026-11-19T01:00:00.000Z".into(),
                elapsed_ms: None,
                end_reason: None,
                last_finish: None,
                error: None,
                messages: vec![injected, real],
                seq: None,
            },
        )
        .unwrap();

        let d = dump_chat_day(&db, "t1", day("2026-11-19"), 480).unwrap();
        assert!(
            d.content.contains("### user(注入)"),
            "注入的要单独标出来：{}",
            d.content
        );
        assert!(
            d.content.contains("### user\n这句是我打的"),
            "人打的就写 user：{}",
            d.content
        );
    }

    /// 带图的消息：**标记要落在它自己那一行下面**，而且跟 role 无关。
    ///
    /// ⚠️ 真库实测（adai 11-20）带 `parts` 的那**一条**是 **user** 消息
    /// （「把这张截图里每个数字逐字抄下来」）—— 第一版只在 assistant 分支里写
    /// 这个标记，于是 `multimodal` 计数是 1、档里却一处标记都没有。
    /// **数和内容对不上**，是那种「看着有、其实没有」的假绿。
    #[test]
    fn multimodal_messages_are_marked_where_they_occur() {
        let db = fresh();
        let mut with_image = plain(ChatRole::User, "看图：这张截图记一下", None);
        with_image.parts = vec![crate::domain::chat::ChatPart::Image {
            url: "data:image/png;base64,AAAA".into(),
        }];
        append_turn(
            &db,
            &ChatTurn {
                usage: None,
                id: "t1#1".into(),
                agent_id: "t1".into(),
                started_at: "2026-11-19T01:00:00.000Z".into(),
                elapsed_ms: None,
                end_reason: None,
                last_finish: None,
                error: None,
                messages: vec![with_image, plain(ChatRole::Assistant, "看到了", None)],
                seq: None,
            },
        )
        .unwrap();

        let d = dump_chat_day(&db, "t1", day("2026-11-19"), 480).unwrap();
        assert_eq!(d.multimodal, 1, "要数出来（工具返回值里会报这个数）");
        assert!(
            d.content.contains("带结构化片段"),
            "数出来了就必须在档里标出来，否则数和内容对不上：{}",
            d.content
        );
        // 标记必须紧跟那条 user 消息之后，不能跑到别处
        //
        // ⚠️ 别用「包含那句话」找 —— 轮头里的预览**也**含这句话，会先命中轮头
        //    （第一版就这么错了一次：断言红了，但它红在找错了行，不是功能坏了）。
        let lines: Vec<&str> = d.content.lines().collect();
        let i = lines
            .iter()
            .position(|l| *l == "看图：这张截图记一下")
            .expect("正文那一行在（不是轮头预览）");
        assert!(
            lines[i + 1].contains("带结构化片段"),
            "标记要紧跟那条消息：{:?}",
            &lines[i..(i + 3).min(lines.len())]
        );
        // ⚠️ 反方向：图本身（data URL）不进档
        assert!(!d.content.contains("base64"), "图片内容不该被抄进档里");
    }

    /// 调用跑完了但结果没落盘 —— **不能静默**，而且要说清是「有过但没了」
    /// 还是「本来就没有输出」（`ok` 三态，跟 audit 档同一条判据）。
    #[test]
    fn chat_dump_marks_calls_without_a_result_body() {
        let db = fresh();
        // 只落调用，不落结果消息
        record_tool_start(
            &db,
            &ToolCallRecord {
                agent_id: "t1".into(),
                turn_id: "t1#1".into(),
                call_id: "c1".into(),
                iter: 1,
                name: "bash".into(),
                arguments: r#"{"command":"sleep 9"}"#.into(),
                ok: None,
                elapsed_ms: None,
                detail: None,
                result_size: None,
                started_at: "2026-11-19T01:00:00.000Z".into(),
            },
        )
        .unwrap();
        append_turn(
            &db,
            &ChatTurn {
                usage: None,
                id: "t1#1".into(),
                agent_id: "t1".into(),
                started_at: "2026-11-19T01:00:00.000Z".into(),
                elapsed_ms: None,
                end_reason: None,
                last_finish: None,
                error: None,
                messages: vec![plain(ChatRole::User, "跑一下", None)],
                seq: None,
            },
        )
        .unwrap();

        let d = dump_chat_day(&db, "t1", day("2026-11-19"), 480).unwrap();
        assert_eq!(d.calls, 1, "流水里有就得进档 —— 不许因为没结果就消失");
        assert_eq!(d.missing, 1);
        assert!(
            d.content.contains("没有结果") || d.content.contains("结果没落盘"),
            "要标明为什么没有正文：{}",
            d.content
        );
    }

    /// 空的一天：**0 轮**，而且「哪些天有」要能查出来（指路）。
    #[test]
    fn empty_day_has_zero_turns_and_recent_days_point_the_way() {
        let db = fresh();
        seed_turn(&db, "t1", "t1#1", "2026-11-18T01:00:00.000Z", "c1", "前天");
        seed_turn(&db, "t1", "t1#2", "2026-11-19T01:00:00.000Z", "c2", "昨天");
        seed_turn(
            &db,
            "t3",
            "t3#1",
            "2026-11-19T02:00:00.000Z",
            "c3",
            "别人的",
        );

        let empty = dump_chat_day(&db, "t1", day("2026-11-17"), 480).unwrap();
        assert_eq!(empty.turns, 0);

        let days = days_with_turns_recent(&db, "t1", 480, 7).unwrap();
        assert_eq!(
            days,
            vec![("2026-11-19".to_string(), 1), ("2026-11-18".to_string(), 1)],
            "新的在前，且只数自己的"
        );
    }

    /// 别人的轮次和消息一个字都不许出现。
    #[test]
    fn chat_dump_only_contains_your_own_conversation() {
        let db = fresh();
        seed_turn(
            &db,
            "t1",
            "t1#1",
            "2026-11-19T01:00:00.000Z",
            "c1",
            "我的事",
        );
        seed_turn(
            &db,
            "t3",
            "t3#1",
            "2026-11-19T01:00:00.000Z",
            "c9",
            "别人的事",
        );

        let d = dump_chat_day(&db, "t1", day("2026-11-19"), 480).unwrap();
        assert_eq!(d.turns, 1);
        assert!(d.content.contains("我的事"));
        assert!(
            !d.content.contains("别人的事"),
            "别人的对话不能出现：{}",
            d.content
        );
    }

    /// 索引行就是查询语言：`grep -n '^## turn='` 必须能列出**每一轮**。
    ///
    /// ⚠️⚠️ 这条带着一个**真机上撞到的坑**（2026-11-21，拿 adai 11-20 的真库跑）：
    /// 拿 `grep -c '^## '` 当索引数出 **200** 行，而实际只有 66 轮 ——
    /// 多出来的 134 行是**消息正文里**的 markdown 小标题（`## 一、…`）。
    /// 所以索引必须是 `^## turn=`，而这条测试把那个坑钉住：
    /// 夹具里放一行以 `## ` 开头的人话，然后断言索引仍等于轮数。
    #[test]
    fn every_turn_gets_exactly_one_index_line() {
        let db = fresh();
        seed_turn(
            &db,
            "t1",
            "t1#1",
            "2026-11-19T01:00:00.000Z",
            "c1",
            "第一轮",
        );
        seed_turn(
            &db,
            "t1",
            "t1#2",
            "2026-11-19T02:00:00.000Z",
            "c2",
            "第二轮",
        );
        // ⚠️ 正文里自带一个 `## ` 小标题（agent 的回复经常长这样）
        seed_turn(
            &db,
            "t1",
            "t1#3",
            "2026-11-19T03:00:00.000Z",
            "c3",
            "第三轮\n## 我自己写的标题\n正文",
        );

        let d = dump_chat_day(&db, "t1", day("2026-11-19"), 480).unwrap();
        let heads: Vec<&str> = d
            .content
            .lines()
            .filter(|l| l.starts_with("## turn="))
            .collect();
        assert_eq!(heads.len(), 3, "索引只能数轮头：{}", d.content);
        assert!(
            heads[0].contains("第一轮"),
            "轮头要带一句人话：{}",
            heads[0]
        );
        assert!(heads[2].contains("第三轮"), "{}", heads[2]);

        // ⚠️ 反方向：正文里那行 `## ` **确实存在**也**确实会被 `^## ` 数进去** ——
        //    证明上面用 `^## turn=` 是必要的，不是随手写长一点。
        assert!(
            d.content.lines().any(|l| l == "## 我自己写的标题"),
            "正文要逐字保留（不能为了索引干净而改内容）：{}",
            d.content
        );
        assert!(
            d.content.lines().filter(|l| l.starts_with("## ")).count() > 3,
            "用 '^## ' 当索引会被正文污染 —— 这个夹具必须能复现那个形状"
        );
    }
}

/// `#1064` 的工具历史 TTL。
///
/// # ⚠️ 这组测试的支点是 `pruned_turn_stays_readable`
///
/// 它验的**不是**「删没删」，而是「删完之后那一轮还读不读得出来」。
///
/// 没有它，`prune_tool_history` 全实现成「无条件 DELETE」也能让其余几条全绿 ——
/// 那正是最坏的一种「绿」：TTL 天天在跑，历史从某天起整轮整轮地读不出来。
#[cfg(test)]
mod tool_ttl_tests {
    use super::*;

    fn db() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    /// 造一轮：user 提问 → assistant 声明调 `read` → tool 返回结果。
    fn turn_with_tool(id: &str, agent: &str, started: &str, call_id: &str) -> ChatTurn {
        ChatTurn {
            usage: None,
            id: id.into(),
            agent_id: agent.into(),
            started_at: started.into(),
            elapsed_ms: Some(1000),
            end_reason: None,
            last_finish: None,
            error: None,
            seq: None,
            messages: vec![
                ChatMessage {
                    role: ChatRole::User,
                    origin: None,
                    content: "读那个文件".into(),
                    parts: vec![],
                    reasoning: None,
                    tool_calls: vec![],
                    tool_call_id: None,
                },
                ChatMessage {
                    role: ChatRole::Assistant,
                    origin: None,
                    content: String::new(),
                    parts: vec![],
                    reasoning: None,
                    tool_calls: vec![ChatToolCall {
                        id: call_id.into(),
                        name: "read".into(),
                        arguments: ARGS.into(),
                    }],
                    tool_call_id: None,
                },
                ChatMessage {
                    role: ChatRole::Tool,
                    origin: None,
                    content: RESULT.into(),
                    parts: vec![],
                    reasoning: None,
                    tool_calls: vec![],
                    tool_call_id: Some(call_id.into()),
                },
            ],
        }
    }

    const ARGS: &str = r#"{"path":"/tmp/a.rs"}"#;
    const RESULT: &str = "文件内容 1234 —— 这段要在 TTL 之后变成墓碑";

    fn record(db: &Db, agent: &str, turn_id: &str, call_id: &str, started: &str) {
        record_tool_start(
            db,
            &ToolCallRecord {
                agent_id: agent.into(),
                turn_id: turn_id.into(),
                call_id: call_id.into(),
                iter: 1,
                name: "read".into(),
                arguments: ARGS.into(),
                ok: None,
                elapsed_ms: None,
                detail: None,
                result_size: None,
                started_at: started.into(),
            },
        )
        .unwrap();
    }

    /// ⭐⭐ **先写流水、再落轮次** —— 生产就是这个顺序：
    /// `record_tool_start` 在工具**开始**时写，`append_turn` 在 `TurnEnd` 才写。
    ///
    /// ⚠️ 顺序反了（先 `append_turn` 再 `record`），消息会落成
    /// 「带 `arguments` 的旧形状」（[`tool_calls_json`] 发现流水里没有 ⇒ 保留全文），
    /// 于是「删了流水也能读回来」—— 测试就测不到真实现场了。
    ///
    /// 这不是假设：第一版夹具就是那个顺序，负向验证时它红在了**错误的位置**
    /// （红在「参数不是墓碑」，而不是「整轮读不出来」）。
    fn seed_turn_with_call(db: &Db, turn_id: &str, agent: &str, at: &str, call_id: &str) {
        record(db, agent, turn_id, call_id, at);
        append_turn(db, &turn_with_tool(turn_id, agent, at, call_id)).unwrap();
    }

    /// 夹具自检：库里那条消息必须是**瘦**的（只有 `id` / `name`）。
    ///
    /// 它就是上面那段注释的机器版本。没这道自检时，夹具漂回「胖形状」也没人知道
    /// —— 测试会继续绿，但它绿的理由（「有兜底所以读得出来」）在现场不存在。
    fn assert_fixture_is_slim(db: &Db, turn_id: &str) {
        let raw: String = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT tool_calls FROM chat_message
                      WHERE turn_seq = (SELECT seq FROM chat_turn WHERE id = ?1)
                        AND tool_calls IS NOT NULL",
                    params![turn_id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(
            !raw.contains("\"arguments\""),
            "夹具不对：消息里还有 arguments（{raw}）⇒ 删了流水也能读回来，\
             这条测试就测不到「先立墓碑」的必要性"
        );
    }

    /// 截止时间的格式必须和库里的 `started_at` **逐字节同形**，否则字符串比较全错。
    ///
    /// ⚠️ 这条不是形式主义：比较是字典序，一旦格式漂了，
    /// 症状是「该删的没删、库一直不缩小」，而不是「删错了」——
    /// 前者没人会发现。
    #[test]
    fn cutoff_shape_matches_stored_timestamps() {
        let c = cutoff_days_ago(TOOL_HISTORY_KEEP_DAYS);
        assert_eq!(
            c.len(),
            24,
            "必须是定宽 24 字符（YYYY-MM-DDTHH:MM:SS.mmmZ），实际 {c:?}"
        );
        assert!(c.ends_with('Z'), "必须是 UTC + Z，实际 {c:?}");
        assert_eq!(&c[4..5], "-");
        assert_eq!(&c[10..11], "T");
        assert_eq!(&c[19..20], ".");

        // 能被 chrono 解析回来，且确实是「N 天前」（给 2 分钟容差）
        let parsed = chrono::DateTime::parse_from_rfc3339(&c).expect("必须能被 rfc3339 解析");
        let delta = chrono::Utc::now() - parsed.to_utc();
        let expect = chrono::Duration::days(TOOL_HISTORY_KEEP_DAYS);
        assert!(
            (delta - expect).num_minutes().abs() < 2,
            "算出来的不是 {TOOL_HISTORY_KEEP_DAYS} 天前：delta={delta}"
        );
    }

    /// 墓碑必须是**合法 JSON** —— 这是 `arguments` 能被反序列化的前提。
    ///
    /// 改成裸文字（`[已清理]`）时这条红：那时今天能读，将来谁 `from_str` 它就炸。
    #[test]
    fn pruned_arguments_is_valid_json() {
        let v: serde_json::Value =
            serde_json::from_str(PRUNED_ARGUMENTS).expect("墓碑必须是合法 JSON");
        assert_eq!(
            v["_pruned"], "ttl",
            "墓碑要能一眼看出是被 TTL 清掉的，实际 {v}"
        );
    }

    /// 只删过期的，不碰新的。
    #[test]
    fn ttl_drops_only_expired() {
        let db = db();
        let old_at = cutoff_days_ago(40);
        let new_at = cutoff_days_ago(1);

        seed_turn_with_call(&db, "t-old", "a1", &old_at, "c-old");
        seed_turn_with_call(&db, "t-new", "a1", &new_at, "c-new");

        let cutoff = cutoff_days_ago(TOOL_HISTORY_KEEP_DAYS);
        let st = prune_tool_history(&db, &cutoff).unwrap();

        assert_eq!(st.cutoff, cutoff);
        assert_eq!(st.tool_calls_deleted, 1, "只该删过期的 1 条流水");
        assert_eq!(st.messages_marked, 1, "只该给过期那轮的消息立墓碑");
        assert_eq!(st.results_tombstoned, 1, "只该给过期那轮的结果立墓碑");

        // 新那轮：流水还在、参数还是原文、结果没动
        let kept = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM chat_tool_call WHERE call_id = 'c-new'",
                    [],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .unwrap();
        assert_eq!(kept, 1, "新那轮的流水不该被删");

        let t = get_turn(&db, "t-new").unwrap().expect("新那轮必须还在");
        assert_eq!(t.messages[1].tool_calls[0].arguments, ARGS);
        assert_eq!(t.messages[2].content, RESULT);

        // 过期那轮：流水没了
        let gone = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM chat_tool_call WHERE call_id = 'c-old'",
                    [],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .unwrap();
        assert_eq!(gone, 0, "过期的流水该被删掉");
    }

    /// ⭐⭐ **支点**：TTL 清完之后，那一轮历史必须**还读得出来**。
    ///
    /// 这是 [`prune_tool_history`] 文档里那条「先立墓碑、再删流水」的机器版本。
    ///
    /// 改坏的方向（负向验证）：把 ①（立墓碑）去掉只留 ③（删流水）⇒
    /// `TOOL_CALLS_EXPR` 的 `COALESCE` 两边都是 `NULL` ⇒
    /// `ChatToolCall.arguments` 反序列化失败 ⇒ 这条红在「整轮读不出来」。
    #[test]
    fn pruned_turn_stays_readable() {
        let db = db();
        let old_at = cutoff_days_ago(40);
        seed_turn_with_call(&db, "t-old", "a1", &old_at, "c-old");

        // 前置①：夹具必须是生产的形状（瘦的 —— 消息自己不带 arguments）
        assert_fixture_is_slim(&db, "t-old");

        // 前置②：TTL 之前读得出来，参数是原文
        let before = get_turn(&db, "t-old")
            .unwrap()
            .expect("前置：这轮本来就该在");
        assert_eq!(before.messages[1].tool_calls[0].arguments, ARGS);

        prune_tool_history(&db, &cutoff_days_ago(TOOL_HISTORY_KEEP_DAYS)).unwrap();

        // 关键断言：**读得出来**（不是 `None`、不是 `Err`）
        let after = get_turn(&db, "t-old")
            .expect("TTL 之后读这一轮不能报错 —— 报错就是整轮历史丢了")
            .expect("TTL 不该删整轮，只该清工具细节");

        assert_eq!(
            after.messages[1].tool_calls[0].arguments, PRUNED_ARGUMENTS,
            "参数应当变成墓碑（能读、能解析），而不是读不出来或者悄悄变成别的值"
        );
        assert_eq!(
            after.messages[1].tool_calls[0].id, "c-old",
            "墓碑要保住 id —— 不然模型视角里这条调用就凭空没了"
        );
        assert_eq!(after.messages[1].tool_calls[0].name, "read", "名字也该保住");
        assert_eq!(
            after.messages[0].content, "读那个文件",
            "非工具消息一个字不该动"
        );
    }

    /// 结果正文变成墓碑，**并且写出原来多大**（别让人以为这轮本来就没内容）。
    #[test]
    fn result_content_becomes_tombstone_with_original_size() {
        let db = db();
        let old_at = cutoff_days_ago(40);
        seed_turn_with_call(&db, "t-old", "a1", &old_at, "c-old");

        // ⚠️ `str::len()` 在 Rust 里就是**字节**数（不是字符数）—— 和 SQL 里
        //    `LENGTH(CAST(content AS BLOB))` 同一个口径。
        //    （SQLite 的 `LENGTH(text)` 才是字符数，那个坑我在 #1064 里踩过。）
        let orig_bytes = RESULT.len();
        prune_tool_history(&db, &cutoff_days_ago(TOOL_HISTORY_KEEP_DAYS)).unwrap();

        let t = get_turn(&db, "t-old").unwrap().unwrap();
        let c = &t.messages[2].content;
        assert!(
            c.starts_with(PRUNED_RESULT_PREFIX),
            "结果正文该变成墓碑，实际 {c:?}"
        );
        assert!(
            c.contains(&orig_bytes.to_string()),
            "墓碑要写出原字节数 {orig_bytes}，实际 {c:?}"
        );
        assert_eq!(
            t.messages[2].tool_call_id.as_deref(),
            Some("c-old"),
            "配对 id 要留着"
        );
    }

    /// 幂等：第二次跑什么都没得清，且墓碑**不会越改越短**。
    ///
    /// ⚠️ 这条防的是「墓碑吃自己」：如果 ② 没有 `substr(...) <> prefix` 那道门，
    /// 第二次会把 `[工具结果已按 TTL 清理，原 51 字节]` 当成原文，
    /// 再包一层、并且把「原 N 字节」写成墓碑自己的长度。
    #[test]
    fn ttl_is_idempotent_and_tombstone_does_not_eat_itself() {
        let db = db();
        let old_at = cutoff_days_ago(40);
        seed_turn_with_call(&db, "t-old", "a1", &old_at, "c-old");

        let cutoff = cutoff_days_ago(TOOL_HISTORY_KEEP_DAYS);
        let first = prune_tool_history(&db, &cutoff).unwrap();
        assert!(
            !first.is_empty(),
            "第一次必须有东西可清（否则这条测试什么都没测到）"
        );

        let once = get_turn(&db, "t-old").unwrap().unwrap();
        let content_once = once.messages[2].content.clone();

        let second = prune_tool_history(&db, &cutoff).unwrap();
        assert_eq!(second.tool_calls_deleted, 0);
        assert_eq!(second.messages_marked, 0);
        assert_eq!(second.results_tombstoned, 0);
        assert!(second.is_empty());

        let twice = get_turn(&db, "t-old").unwrap().unwrap();
        assert_eq!(
            twice.messages[2].content, content_once,
            "第二次不该改墓碑 —— 改了说明墓碑在吃自己"
        );
    }

    /// 一条都没过期时：`is_empty`，不报错。
    #[test]
    fn nothing_expired_is_not_an_error() {
        let db = db();
        let new_at = cutoff_days_ago(1);
        seed_turn_with_call(&db, "t-new", "a1", &new_at, "c-new");

        let st = prune_tool_history(&db, &cutoff_days_ago(TOOL_HISTORY_KEEP_DAYS)).unwrap();
        assert!(st.is_empty(), "全部都在 30 天内，不该清任何东西：{st:?}");
        let t = get_turn(&db, "t-new").unwrap().unwrap();
        assert_eq!(t.messages[1].tool_calls[0].arguments, ARGS);
    }

    // ───────────────── 历史图片压缩成 WebP（#1083） ─────────────────

    /// 从 data URL 里切出 base64 本体。
    fn b64_of(url: &str) -> &str {
        let i = url.find(";base64,").expect("不是 data URL");
        &url[i + ";base64,".len()..]
    }

    /// 把任意 data URL 解成 (宽, 高, RGBA 像素)。
    fn decode_pixels(url: &str) -> (u32, u32, Vec<u8>) {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        let raw = STANDARD.decode(b64_of(url)).expect("base64 解不开");
        let img = image::load_from_memory(&raw).expect("图片解不开");
        let rgba = img.to_rgba8();
        (rgba.width(), rgba.height(), rgba.as_raw().clone())
    }

    fn encode_png_data_url(img: image::DynamicImage) -> String {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        let mut buf = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        format!("data:image/png;base64,{}", STANDARD.encode(&buf))
    }

    /// 造一张**确定能让 WebP 变小**的 PNG（横竖两向都有冗余）。
    ///
    /// ⚠️ 必须**真编一张图**，不能手拼 base64 ——
    /// 手拼的字节不是合法 PNG，会走进 `Failed` 分支，
    /// 那样测的是「失败处理」而不是「转换成功」。
    /// 造一张**指定颜色**的、确定能让 WebP 变小的 PNG。
    ///
    /// ⚠️ 颜色必须能变 —— 多轮测试靠它分辨「这张图是不是被串写到别的消息上了」。
    fn png_url_with(color: u8) -> String {
        use image::{Rgba, RgbaImage};
        let mut img = RgbaImage::new(64, 64);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = Rgba([((x / 8) * 32) as u8, ((y / 8) * 32) as u8, color, 255]);
        }
        encode_png_data_url(image::DynamicImage::ImageRgba8(img))
    }

    fn shrinkable_png_url() -> String {
        png_url_with(200)
    }

    /// 造一张**确定会让 WebP 反而变大**的 PNG。
    ///
    /// ⚠️ 这个构造不是猜的：`examples/webp_grow_probe.rs` 扫了 16 种构造
    /// （纯色 / 棋盘 / 灰度噪声 / RGB 噪声）才找到它 ——
    /// **灰度噪声只有 0.99，差一点就误判成「不存在会变大的」。**
    ///
    /// 拿一个不会变大的输入去验「跳过」分支，那条测试改不改代码都绿。
    fn growing_png_url() -> String {
        use image::{Rgb, RgbImage};
        let mut seed: u64 = 777;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut img = RgbImage::new(32, 32);
        for p in img.pixels_mut() {
            let v = next();
            *p = Rgb([v as u8, (v >> 8) as u8, (v >> 16) as u8]);
        }
        encode_png_data_url(image::DynamicImage::ImageRgb8(img))
    }

    fn turn_with_image(id: &str, url: &str) -> ChatTurn {
        // ⚠️ 不用 `tests::turn()` / `tests::msg()` —— 那两个 helper 在另一个 mod 里
        //    （`mod tests`），从 `tool_ttl_tests` 里看不见。自足构造更稳。
        ChatTurn {
            usage: None,
            id: id.into(),
            agent_id: "a1".into(),
            started_at: "2026-11-20T10:00:00Z".into(),
            elapsed_ms: Some(1000),
            end_reason: None,
            last_finish: None,
            error: None,
            messages: vec![ChatMessage {
                role: ChatRole::User,
                origin: None,
                content: "看图".into(),
                parts: vec![crate::domain::chat::ChatPart::Image {
                    url: url.to_string(),
                }],
                reasoning: None,
                tool_calls: vec![],
                tool_call_id: None,
            }],
            seq: None,
        }
    }

    /// ⭐⭐ 转换成功，且**像素无损**。
    #[test]
    fn shrink_parts_converts_png_to_webp_losslessly() {
        let url = shrinkable_png_url();
        let parts = format!(r#"[{{"type":"image","url":"{url}"}}]"#);

        let (out, st) = shrink_parts(&parts);
        assert_eq!(st.images_converted, 1, "该转一张：{st:?}");
        assert_eq!(st.images_failed, 0, "不该有失败：{st:?}");
        assert_eq!(st.messages_touched, 1);
        assert!(out.contains("data:image/webp;base64,"), "前缀必须换成 webp");
        assert!(!out.contains("data:image/png;base64,"), "不该再留 png 前缀");
        assert!(
            st.bytes_after < st.bytes_before,
            "无损 WebP 该更小：before={} after={}",
            st.bytes_before,
            st.bytes_after
        );

        // ⭐ 无损的定义：解回来像素逐字节相同。这一条才是「无损」，不是看注释。
        let before = decode_pixels(&url);
        let after_url = out
            .split('"')
            .find(|s| s.starts_with("data:image/webp"))
            .expect("输出里找不到 webp data URL");
        let after = decode_pixels(after_url);
        assert_eq!(before.0, after.0, "宽度变了");
        assert_eq!(before.1, after.1, "高度变了");
        assert_eq!(before.2, after.2, "像素不一致 —— 那就不是无损");
    }

    /// ⭐⭐ 转完**变大**时必须原样留着，一个字节都不能动。
    ///
    /// 真库里就有 2 张这种（最差 1.223 倍）。不判就会把用户的图改大 ——
    /// 空间治理做出负收益。
    #[test]
    fn shrink_parts_keeps_original_when_webp_is_bigger() {
        let url = growing_png_url();
        let parts = format!(r#"[{{"type":"image","url":"{url}"}}]"#);

        let (out, st) = shrink_parts(&parts);

        // ⭐ 前提自检：这条测试的有效性全靠「这个构造真的会变大」。
        //    哪天 image crate 换了编码器，让它先炸，而不是让测试静默变成空转。
        assert_eq!(
            st.images_skipped_bigger, 1,
            "前提失效：这个构造不再让 WebP 变大了（image crate 升级了？）。\
             得去 examples/webp_grow_probe.rs 重找一个会变大的输入。st={st:?}"
        );
        assert_eq!(st.images_converted, 0);
        assert_eq!(st.messages_touched, 0);
        assert_eq!(out, parts, "变大的必须原样留着，一个字节都不改");
    }

    /// ⭐ 开关：关闭值的每一个写法都得真关掉，其余都得开。
    ///
    /// 这条盯的是 PR 正文里那句「`LEGION_IMAGE_WEBP=0` 可关」——
    /// 写进 PR 的声明必须被测试盯住，否则就是过度声明。
    #[test]
    fn kill_switch_covers_every_spelling() {
        // 缺省开
        assert!(image_webp_enabled_from(None), "未设变量就该开");

        // 关闭值：0 / off / false / no / 空串，不区分大小写、允许前后空格
        for v in ["0", "off", "false", "no", "", " 0 ", "OFF", "False", "NO"] {
            assert!(
                !image_webp_enabled_from(Some(v)),
                "`LEGION_IMAGE_WEBP={v}` 应该关掉"
            );
        }

        // 其余任何值都是开 —— 包括容易误写的「yes」「1」「true」，
        // 也包括 unintentional 的乱填（乱填不该静默关掉压缩，那会让人以为在省空间）
        for v in ["1", "yes", "true", "on", "y", "garbage", "2"] {
            assert!(
                image_webp_enabled_from(Some(v)),
                "`LEGION_IMAGE_WEBP={v}` 不该关掉（只有明确关闭值才关）"
            );
        }
    }

    /// `is_empty()` 不能把「跳过变大」算成有事。
    ///
    /// 真实数据副本上实测：那 2 张图永远是 png，每次启动都会被重新判一遍、
    /// 重新补一笔 `images_skipped_bigger`。若算进 `is_empty`，
    /// 启动日志就变成「每次都说跳过 2 张」的常驻噪声。
    ///
    /// （这个设计错误是**真机跑出来的**：第二遍字节一个都没变，
    ///   `is_empty()` 却返回 false，让探针的「零改动」判据 FAIL。）
    #[test]
    fn is_empty_ignores_skipped_bigger_but_not_failures() {
        let mut st = ImageShrinkStats {
            images_skipped_bigger: 2,
            ..Default::default()
        };
        assert!(
            st.is_empty(),
            "只是跳过了变大 —— 字节一个没改，不该报：{st:?}"
        );

        st.messages_touched = 1;
        assert!(!st.is_empty(), "真改了东西必须报");

        let st = ImageShrinkStats {
            images_failed: 1,
            ..Default::default()
        };
        assert!(!st.is_empty(), "有图失败了必须报（可能是数据坏了）");
    }

    /// 幂等：转过的 parts 再过一遍，什么都不改。
    #[test]
    fn shrink_parts_is_idempotent() {
        let url = shrinkable_png_url();
        let parts = format!(r#"[{{"type":"image","url":"{url}"}}]"#);

        let (once, st1) = shrink_parts(&parts);
        assert_eq!(st1.images_converted, 1);

        let (twice, st2) = shrink_parts(&once);
        assert_eq!(st2.images_converted, 0, "第二遍不该再转");
        assert_eq!(st2.messages_touched, 0);
        assert!(st2.is_empty(), "幂等那遍不该报任何东西：{st2:?}");
        assert_eq!(once, twice, "第二遍不该改任何字节");
    }

    /// 坏 base64 / 坏 PNG：记一笔失败，**原样留着**。
    ///
    /// 这条防的是「为了省空间把用户的图弄丢」—— 那是比不省更严重的事故。
    #[test]
    fn shrink_parts_keeps_broken_data_untouched() {
        let cases = [
            // 不是 base64
            r#"[{"type":"image","url":"data:image/png;base64,!!!not-base64!!!"}]"#,
            // 是合法 base64，但不是 PNG（这里放 "hello" 的 base64）
            r#"[{"type":"image","url":"data:image/png;base64,aGVsbG8="}]"#,
        ];
        for parts in cases {
            let (out, st) = shrink_parts(parts);
            assert_eq!(st.images_failed, 1, "该记一笔失败：{parts} → {st:?}");
            assert_eq!(st.images_converted, 0);
            assert_eq!(out, parts, "坏数据必须原样留着：{parts}");
        }
    }

    /// 一条消息带好几张图时，逐张判断（能压的压、该跳的跳）。
    #[test]
    fn shrink_parts_handles_multiple_images_per_message() {
        let small = shrinkable_png_url();
        let grow = growing_png_url();
        let parts = format!(
            r#"[{{"type":"image","url":"{small}"}},{{"type":"text","text":"中间夹一段字"}},{{"type":"image","url":"{grow}"}}]"#
        );

        let (out, st) = shrink_parts(&parts);
        assert_eq!(st.images_converted, 1, "只该转那张能压的：{st:?}");
        assert_eq!(st.images_skipped_bigger, 1, "另一张该跳过：{st:?}");
        assert_eq!(st.messages_touched, 1);
        // 非图片的部分必须原样在
        assert!(out.contains("中间夹一段字"));
        // 跳过那张的原始 base64 必须还在
        assert!(out.contains(b64_of(&grow)), "该跳过的那张不能被改");
    }

    /// 端到端：库里存的 PNG 被换成 WebP，读回来还是同一张图；第二遍不动。
    #[test]
    fn shrink_images_end_to_end_then_idempotent() {
        let db = db();
        let url = shrinkable_png_url();
        append_turn(&db, &turn_with_image("t-img", &url)).unwrap();

        let st = shrink_images(&db).unwrap();
        assert_eq!(st.images_converted, 1, "该转一张：{st:?}");
        assert_eq!(st.messages_touched, 1);
        assert!(st.saved() > 0);

        let got = get_turn(&db, "t-img").unwrap().unwrap();
        let stored = match &got.messages[0].parts[0] {
            crate::domain::chat::ChatPart::Image { url } => url.clone(),
            _ => panic!("parts[0] 不是图片"),
        };
        assert!(
            stored.starts_with("data:image/webp;base64,"),
            "库里存的应该已经是 webp：{}",
            &stored[..40.min(stored.len())]
        );

        // 读回来的像素仍跟原图一致
        assert_eq!(
            decode_pixels(&url).2,
            decode_pixels(&stored).2,
            "落盘之后像素变了"
        );

        // 幂等
        let st2 = shrink_images(&db).unwrap();
        assert!(st2.is_empty(), "第二遍不该有任何动作：{st2:?}");
        let again = get_turn(&db, "t-img").unwrap().unwrap();
        match &again.messages[0].parts[0] {
            crate::domain::chat::ChatPart::Image { url } => assert_eq!(url, &stored),
            _ => panic!("parts[0] 不是图片"),
        }
    }

    /// 已经是 WebP 的图不该被 SQL 捞出来。
    #[test]
    fn shrink_images_ignores_already_webp() {
        let db = db();
        append_turn(&db, &turn_with_image("t-w", "data:image/webp;base64,AAAA")).unwrap();

        let st = shrink_images(&db).unwrap();
        assert!(st.is_empty(), "已经是 webp 的不该被抓：{st:?}");

        let got = get_turn(&db, "t-w").unwrap().unwrap();
        match &got.messages[0].parts[0] {
            crate::domain::chat::ChatPart::Image { url } => {
                assert_eq!(url, "data:image/webp;base64,AAAA")
            }
            _ => panic!("parts[0] 不是图片"),
        }
    }

    /// ⭐⭐ 按 **(turn_seq, seq) 复合主键**分页，而不是 seq 单列。
    ///
    /// 真库里 `chat_message` 的主键是 `PRIMARY KEY (turn_seq, seq)` ——
    /// `seq` 只是**轮内序号**，每轮从 0 重数（实测 `seq=0` 有 1866 行）。
    ///
    /// 拿 `UPDATE ... WHERE seq = ?` 会把**同 seq 的所有行**写成一条的内容。
    /// 这个 bug 在真库副本上真发生了（`parts` 读出来是 NULL，才发现 `WHERE seq` 匹配多行）。
    ///
    /// ⚠️ 三张图内容必须**各不相同**，否则「把 A 的 parts 写给 B」根本看不出来。
    #[test]
    fn shrink_images_follows_composite_primary_key() {
        let db = db();
        let colors = [40u8, 120, 200];

        // 三个 turn，每条都在 seq=0 带一张**不同颜色**的图
        for (i, c) in colors.iter().enumerate() {
            let mut t = turn_with_image(&format!("t-multi-{i}"), &png_url_with(*c));
            t.started_at = format!("2026-11-20T10:0{i}:00Z");
            append_turn(&db, &t).unwrap();
        }

        // ⭐ 前提自检：三条确实都落在 seq=0。
        //    不是的话，这条测试就测不到它该测的东西 —— 那就该炸，而不是静静变绿。
        let distinct_seq: i64 = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(DISTINCT seq) FROM chat_message WHERE role = 'user'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(
            distinct_seq, 1,
            "前提失效：三条消息的 seq 不都是 0，这条测试就测不到复合主键的坑"
        );

        let st = shrink_images(&db).unwrap();
        assert_eq!(st.images_converted, 3, "三条都该转：{st:?}");
        assert_eq!(st.messages_touched, 3);

        // ⭐ 每条装的必须是**自己那张**图的像素，不能是别人的
        for (i, want_c) in colors.iter().enumerate() {
            let got = get_turn(&db, &format!("t-multi-{i}")).unwrap().unwrap();
            let url = match &got.messages[0].parts[0] {
                crate::domain::chat::ChatPart::Image { url } => url.clone(),
                _ => panic!("turn {i} 的 parts[0] 不是图片"),
            };
            assert!(
                url.starts_with("data:image/webp;base64,"),
                "turn {i} 没转成 webp"
            );
            let (w, h, px) = decode_pixels(&url);
            // 中心像素是 ((32/8)*32, (32/8)*32, color) —— blue 通道就是那个 color
            let idx = (((h / 2) * w + w / 2) * 4) as usize;
            assert_eq!(
                px[idx + 2],
                *want_c,
                "turn {i} 的图串到别的消息上了（期望 blue={want_c}，实际={}）",
                px[idx + 2]
            );
        }
    }

    /// 造一轮里**多条**带图消息的 turn（每条一张不同颜色的图）。
    ///
    /// `turn_with_image` 只能造单条 —— 而真库每轮 39 条消息。
    fn turn_with_images(id: &str, urls: &[String]) -> ChatTurn {
        let mut t = turn_with_image(id, &urls[0]);
        t.messages = urls
            .iter()
            .enumerate()
            .map(|(i, u)| ChatMessage {
                role: ChatRole::User,
                origin: None,
                content: format!("看图 {i}"),
                parts: vec![crate::domain::chat::ChatPart::Image { url: u.clone() }],
                reasoning: None,
                tool_calls: vec![],
                tool_call_id: None,
            })
            .collect();
        t
    }

    /// ⭐⭐ 末尾有一条「转完变大」的行时，`shrink_images` 必须仍然**终止**。
    ///
    /// # 这条盯的是什么
    ///
    /// 游标如果只在「写成功」时才前进，末尾那条永远写不成功的行会让游标原地不动
    /// ⇒ 每一轮重新捞到同一批 ⇒ **启动时死循环**。
    ///
    /// # 为什么它必须真跑一次
    ///
    /// 2026-11-26 实测：把 `cursor = ...` 挪进 `if st.messages_touched > 0` 之后，
    /// 现有 8 条 `shrink_*` 测试**全绿** —— 因为夹具里没有一条「不写库」的行排在末尾。
    /// 真库今天不触发（2 张跳过的不在末尾），但「末尾一条小截图」就够。
    ///
    /// # 为什么要线程 + 超时
    ///
    /// 死循环的失败形态是「不返回」，不是「返回错值」。没有超时的话，
    /// 这条测试本身就变成挂死的那一个 —— 判据必须能把「不返回」表达成红色。
    #[test]
    fn shrink_images_terminates_when_last_row_is_skipped() {
        let db = std::sync::Arc::new(db());

        // 8 条能转的，最后一条「转完变大」—— 它永远不会被写。
        for i in 0..8u8 {
            let mut t = turn_with_image(&format!("t-ok-{i}"), &png_url_with(40 + i * 20));
            t.started_at = format!("2026-11-20T10:0{i}:00Z");
            append_turn(&db, &t).unwrap();
        }
        let mut last = turn_with_image("t-last-grow", &growing_png_url());
        last.started_at = "2026-11-20T11:00:00Z".into();
        append_turn(&db, &last).unwrap();

        // ⭐ 前提自检：末尾那条确实会被「跳过」，不是转成更小。
        //    不然这条测试测不到死循环条件 —— 那就该炸，而不是静静变绿。
        let (_, probe) = shrink_parts(&format!(
            r#"[{{"type":"image","url":"{}"}}]"#,
            growing_png_url()
        ));
        assert_eq!(
            probe.images_skipped_bigger, 1,
            "前提失效：末尾那条不再是「转完变大」，测不到死循环：{probe:?}"
        );

        let db2 = std::sync::Arc::clone(&db);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let r = shrink_images(&db2);
            let _ = tx.send(r.map(|s| s.messages_touched));
        });

        match rx.recv_timeout(std::time::Duration::from_secs(20)) {
            Ok(Ok(touched)) => assert_eq!(touched, 8, "8 条该转的都得转（末尾那条跳过不算）"),
            Ok(Err(e)) => panic!("shrink_images 报错：{e}"),
            Err(_) => panic!(
                "❌ shrink_images 20 秒没返回 —— 末尾那条「转完变大」的行让游标原地不动，\
                 死循环了。游标必须**无条件**前进，不能只在写成功时前进。"
            ),
        }
    }

    /// ⭐⭐ 一轮里有多条带图消息时，分页不能跳行。
    ///
    /// # 这条盯的是什么
    ///
    /// 查询用 `(turn_seq, seq) > cursor` 做 row-value 比较，那么 `ORDER BY` 必须是
    /// `turn_seq, seq` —— 两者字典序一致。换成 `ORDER BY seq, turn_seq` 之后，
    /// 游标位置与排序顺序不一致 ⇒ **静默少转**（不报错，就是有几张永远轮不到）。
    ///
    /// # 为什么现有测试守不住
    ///
    /// `shrink_images_follows_composite_primary_key` 是 3 轮 × 1 条（全 seq=0），
    /// 一批就捞完，永远不翻页。2026-11-26 实测：换序后现有 8 条 `shrink_*` 全绿，
    /// 而这条会红。真库每轮 39 条消息。
    #[test]
    fn shrink_images_pages_when_a_turn_has_many_messages() {
        let db = db();
        const PER_TURN: u8 = 15;

        // 2 轮 × 15 条 = 30 条 > IMG_BATCH ⇒ 必然翻页，且跨轮。
        for t in 0..2u8 {
            let urls: Vec<String> = (0..PER_TURN).map(|i| png_url_with(8 + i * 8 + t)).collect();
            let mut turn = turn_with_images(&format!("t-many-{t}"), &urls);
            turn.started_at = format!("2026-11-20T1{t}:00:00Z");
            append_turn(&db, &turn).unwrap();
        }

        // ⭐ 前提自检：夹具必须真的是「一轮多条 + 多轮 + 跨批」。
        //    只断言 `total > IMG_BATCH` 不够强 —— 它分不出「一轮 30 条」和「30 轮各一条」，
        //    而后者根本不验「轮内多条」。三个数一起钉（取自 er 在 #1088 评论 20446 的建议）。
        let (msgs, turns, max_seq): (i64, i64, i64) = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*), COUNT(DISTINCT turn_seq), MAX(seq) FROM chat_message \
                      WHERE role = 'user' AND parts LIKE '%data:image/png;base64,%'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .unwrap();
        assert_eq!(
            (msgs, turns, max_seq),
            (30, 2, (PER_TURN - 1) as i64),
            "前提失效：夹具不是「一轮多条消息 + 多轮」（IMG_BATCH={IMG_BATCH}）"
        );
        let total = msgs;

        let st = shrink_images(&db).unwrap();
        assert_eq!(
            st.images_converted, total as usize,
            "一共 {total} 条，只转了 {} —— 翻页跳行了（ORDER BY 与 row-value 游标的字典序不一致？）",
            st.images_converted
        );

        // 每一条都必须转成 webp —— 漏一行就是「有几张永远轮不到」。
        for t in 0..2u8 {
            let got = get_turn(&db, &format!("t-many-{t}")).unwrap().unwrap();
            assert_eq!(got.messages.len(), PER_TURN as usize, "t{t} 的消息条数变了");
            for (i, m) in got.messages.iter().enumerate() {
                let url = match &m.parts[0] {
                    crate::domain::chat::ChatPart::Image { url } => url.clone(),
                    _ => panic!("t{t} 第 {i} 条不是图片"),
                };
                assert!(
                    url.starts_with("data:image/webp;base64,"),
                    "t{t} 第 {i} 条没转成 webp —— 翻页把它漏掉了"
                );
            }
        }
    }

    /// ⚠️ 缺格 3：**没有任何一条测试看 SQL 谓词与 Rust 谓词是不是同一件事**。
    ///
    /// SQLite 的 `LIKE` 对 ASCII **不区分大小写**，而 `shrink_parts` 里的
    /// `find(IMG_PNG_PREFIX)` 区分大小写。两者不一致时，大写前缀的行会被
    /// SQL 每批都选中、被 Rust 永不转换、也不计入 `images_failed` —— **完全静默**。
    ///
    /// 这条跑的是产品真正用的 [`IMG_CANDIDATES_SQL`]（不是另手写一份），
    /// 并用 LIKE 版做**正对照**：少了它，「GLOB 只命中 1 行」在夹具造错时也成立。
    #[test]
    fn images_sql_predicate_is_case_sensitive_like_rust() {
        let db = db();
        append_turn(&db, &turn_with_image("t-lower", &png_url_with(40))).unwrap();
        let upper =
            png_url_with(120).replacen("data:image/png;base64,", "DATA:IMAGE/PNG;BASE64,", 1);
        append_turn(&db, &turn_with_image("t-upper", &upper)).unwrap();

        let (glob_n, like_n): (i64, i64) = db
            .with(|c| {
                Ok((
                    c.query_row(
                        "SELECT COUNT(*) FROM chat_message \
                          WHERE parts GLOB '*data:image/png;base64,*'",
                        [],
                        |r| r.get(0),
                    )?,
                    c.query_row(
                        "SELECT COUNT(*) FROM chat_message \
                          WHERE parts LIKE '%data:image/png;base64,%'",
                        [],
                        |r| r.get(0),
                    )?,
                ))
            })
            .unwrap();

        // ⭐ 正对照：LIKE 真的把大写那行也算进去（= 两者确实不是一回事）。
        assert_eq!(
            like_n, 2,
            "前提失效：LIKE 没命中大写那行，「LIKE 有 bug」根本没被验到"
        );
        // ⭐ GLOB 与 Rust 的 find() 同为区分大小写。
        assert_eq!(glob_n, 1, "GLOB 谓词也不区分大小写？两边还是不一致");
        // ⭐ 产品代码真的在用这个常量（否则上面验的是测试自己写的 SQL）。
        assert!(
            IMG_CANDIDATES_SQL.contains("GLOB '*data:image/png;base64,*'"),
            "产品 SQL 没走 GLOB：{IMG_CANDIDATES_SQL}"
        );
    }

    /// 大写前缀的行：产品不该改它（Rust 认不出）、也不该把它算进失败（它压根不是候选）。
    #[test]
    fn images_leaves_uppercase_prefix_untouched() {
        let db = db();
        append_turn(&db, &turn_with_image("t-ok", &png_url_with(40))).unwrap();
        let upper =
            png_url_with(120).replacen("data:image/png;base64,", "DATA:IMAGE/PNG;BASE64,", 1);
        append_turn(&db, &turn_with_image("t-upper", &upper)).unwrap();

        let st = shrink_images(&db).unwrap();
        assert_eq!(st.images_converted, 1, "只该转小写那张：{st:?}");
        assert_eq!(st.images_failed, 0, "大写前缀不该算失败：{st:?}");

        let got = get_turn(&db, "t-upper").unwrap().unwrap();
        let url = match &got.messages[0].parts[0] {
            crate::domain::chat::ChatPart::Image { url } => url.clone(),
            _ => panic!("不是图片"),
        };
        assert_eq!(url, upper, "大写前缀的行被改动了");
    }

    /// ⚠️ 缺格 4：`NotSmaller` 判据原来比的是**二进制长度**，
    /// 而治理的量是 base64 长度（`4*ceil(n/3)`）。
    /// `n = 3k+1` 与 `n = 3k+2` 编码后**同长**。
    #[test]
    fn webp_b64_is_smaller_boundaries() {
        // ① 真省：b64_len(100)=136 < 140
        assert!(webp_b64_is_smaller(100, 140), "136 < 140 应该算更小");
        // ② 同长：136 == 136 → 不划算（否则白写一次库）
        assert!(!webp_b64_is_smaller(100, 136), "136 == 136 不该算更小");

        // ③ ⭐ 关键格：原图 raw=101、新图 raw=100。
        //    二进制确实小了 1 字节，但 b64_len 两者都是 136 ⇒ 库里一样长。
        let new_raw = 100usize;
        let orig_raw = 101usize;
        let b64_of_101 = orig_raw.div_ceil(3) * 4;
        let b64_of_100 = new_raw.div_ceil(3) * 4;
        assert_eq!(
            b64_of_101, b64_of_100,
            "前提失效：这两个本该在 base64 上同长（{b64_of_100} vs {b64_of_101}）"
        );
        // 前提：二进制真的变小了（用表达式而不是字面量，否则 clippy 会报 always-true）
        assert_eq!(
            orig_raw.saturating_sub(new_raw),
            1,
            "前提失效：二进制并没有变小"
        );
        assert!(
            !webp_b64_is_smaller(new_raw, b64_of_101),
            "二进制小了 1 字节但 base64 一样长 —— 不该白写一次库"
        );
    }

    /// 人工核查（不进 CI）：拿**真库里那几张一直是 png 的行**，问产品函数
    /// 「你为什么跳过它」—— 是「转完变大」，还是「解码/编码失败」？
    ///
    /// 为什么要这条：真机验收只能看到「png 还剩 2 张」，看不到原因。
    /// 而「跳过」和「失败」在库里完全同形（都是没动、还是 png 前缀）。
    /// 用 PIL 去判也靠不住 —— PIL 的 lossless webp 和 `image` crate 的不是同一个编码器，
    /// 产物大小能差一倍（实测同一批图：PIL 16.33 MiB / image 28.30 MiB）。
    /// **只有走产品自己那条路，量到的才是产品的行为。**
    ///
    /// 跑法：
    /// ```text
    /// $env:HEMO_REAL_DB='C:\Users\...\legion.db'
    /// cargo test -p legion-core --lib -- --ignored --nocapture real_db_png_skip_report
    /// ```
    #[test]
    #[ignore = "人工核查：需要 HEMO_REAL_DB 指向真实 legion.db"]
    fn real_db_png_skip_report() {
        let path = std::env::var("HEMO_REAL_DB")
            .expect("跑这条核查，必须设 HEMO_REAL_DB=<真实 legion.db 路径>");
        let conn = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .expect("打不开真库（只读）");

        // 正对照：先证明探针看得见东西
        let n: i64 = conn
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))
            .unwrap();
        assert!(
            n > 0,
            "正对照失败：sqlite_master 0 条 —— URI 没打开文件，探针是瞎的"
        );

        // 产品那条 SQL 带三个参数（行值游标 + LIMIT），按产品的方式给。
        // 游标用 (-1,-1) 而不是 (0,0)：rowid 类主键从 0 开始时 (0,0) 会把那一行漏掉。
        let mut stmt = conn.prepare(IMG_CANDIDATES_SQL).unwrap();
        let rows: Vec<(i64, i64, String)> = stmt
            .query_map(params![-1i64, -1i64, i64::MAX], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        assert!(
            !rows.is_empty(),
            "库里没有 png 候选行了 —— 这条核查没有对象"
        );

        println!("\n候选行 {} 条（含 png 前缀的 chat_message）", rows.len());
        let mut n_conv = 0usize;
        let mut n_skip = 0usize;
        let mut n_fail = 0usize;

        for (turn_seq, seq, parts) in &rows {
            let (_, st) = shrink_parts(parts);
            n_conv += st.images_converted;
            n_skip += st.images_skipped_bigger;
            n_fail += st.images_failed;

            // 逐张把原因打出来（只读不写库）
            let v: serde_json::Value = serde_json::from_str(parts).unwrap_or_default();
            for item in v.as_array().cloned().unwrap_or_default() {
                let Some(url) = item.get("url").and_then(|u| u.as_str()) else {
                    continue;
                };
                if !url.starts_with(IMG_PNG_PREFIX) {
                    continue;
                }
                let b64 = &url[IMG_PNG_PREFIX.len()..];
                let orig = b64.len();
                match transcode_png_b64(b64) {
                    Transcode::Smaller(new) => println!(
                        "  turn={turn_seq} seq={seq} 转换：b64 {orig} → {}（省 {}）",
                        new.len(),
                        orig as i64 - new.len() as i64
                    ),
                    Transcode::NotSmaller => println!(
                        "  turn={turn_seq} seq={seq} **跳过**：b64 {orig} 字符，转完不比它小"
                    ),
                    Transcode::Failed => {
                        println!(
                            "  turn={turn_seq} seq={seq} **失败**：b64 {orig} 字符解不开/编不出"
                        )
                    }
                }
            }
        }

        println!("\n汇总：转 {n_conv} / 跳过变大 {n_skip} / 失败 {n_fail}");
        assert_eq!(
            n_fail, 0,
            "真库里有 {n_fail} 张图失败 —— 那不是「变大跳过」，是数据或编码出了问题"
        );
    }
}
