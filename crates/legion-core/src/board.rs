//! **部门白板（section board）的仓储** —— SQL 只有这一处（#1746 / #1747）。
//!
//! ## 边界
//!
//! | 谁 | 干什么 |
//! |---|---|
//! | 本模块 | 建表（迁移）+ 全部 SQL + 数据边界校验 |
//! | 壳 / 界面 | 只通过 Tauri command 调这里的函数（`board_cmds.rs`） |
//! | agent 工具（P2） | 也调这里（`legion_board_*`） |
//!
//! ## v5 口径：**没有权限硬门**
//!
//! 「谁能写 charter / notice」「谁能拍板」「urgent 谁都能标」—— **一律不拦**
//! （煊 2026-12-24）。这里留着的只有**数据边界**（删了是静默出错，不是简化）：
//!
//! | 规则 | 在哪 |
//! |---|---|
//! | 一 agent 一 section | `ux_board_section_member_agent`（+ 先查一次给可读的错） |
//! | 只读 / 只写本 section | 仓储函数都带 `section_id` filter（V10） |
//! | `reply` 只挂 `propose` | [`create_post_in`]（V7） |
//! | `accepted` 自动建一条 pending 待办（`outcome` 自由文本；不填 → `todo:<id>`）；`rejected` 必带理由 | [`decide`]（V8′） |
//! | 公告可改 / 可软删（`deleted_at`） | [`edit_notice`] / [`delete_notice`] |
//! | 一条 charter / notice 改版只认一个「下一版」 | [`create_post_in`] |
//!
//! ## ⚠️ 三条写法纪律（同 `todo`）
//!
//! 1. 时间统一存 UTC 的 RFC3339。
//! 2. 枚举存**码**（`charter` / `verified` / `accepted`），不存中文。
//! 3. `author_kind` / `author_id` 由入口注入（[`Author`]），**不是参数**。

use std::collections::BTreeMap;

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::db::{Db, DbError};
use crate::domain::board::{
    Author, AuthorKind, BoardPost, BoardPostInput, BoardView, Evidence, HintCounts,
    NoticeEditInput, PostKind, PostState, ReadCursor, Section, SectionView, Thread,
};
// ⚠️ 复用 todo 的那两个零依赖小工具（时间戳 id / RFC3339 时间）——
//    不再抄一份（抄了就会有两套时间格式）。
use crate::domain::todo::{new_id, now, TodoItemInput};
// ⭐ P1.1：建板时顺带建它那张 todo 列表（走 todo 自己的建列入口 —— SQL 不留两份）。
use crate::todo;

/// schema 版本 —— 加字段时 +1，并在 [`MIGRATIONS`] 里追加一段。
pub const MODULE: &str = "board";
/// ⚠️ 跟 `MIGRATIONS` 的最后一项是同一个数。
pub const SCHEMA_VERSION: i64 = 3;

/// v1：四张表 + 索引（设计稿 v5.1 §2.4 / §3.3）。
///
/// ## 外键
///
/// `db/mod.rs` 的 `tune()` 显式开了 `foreign_keys` ⇒ 下面这些 REFERENCES 真的会生效。
/// `board_section_member.agent_id` **不**对 profiles 建外键（同 todo：
/// agent 可能被删；一个指向不再存在的人的成员行不是「数据坏了」）。
///
/// ⚠️ v1 **不提供删 section**（只有 archive）—— 帖子不会因为删部门变孤儿。
const V1: &str = "
CREATE TABLE IF NOT EXISTS board_section (
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL UNIQUE,
  sort_order  INTEGER NOT NULL DEFAULT 0,
  lead_id     TEXT,
  created_at  TEXT NOT NULL,
  archived_at TEXT
);

CREATE TABLE IF NOT EXISTS board_section_member (
  section_id TEXT NOT NULL REFERENCES board_section(id) ON DELETE CASCADE,
  agent_id   TEXT NOT NULL,
  joined_at  TEXT NOT NULL,
  PRIMARY KEY (section_id, agent_id)
);
-- 一个 agent 只能在一个 section（硬约束）
CREATE UNIQUE INDEX IF NOT EXISTS ux_board_section_member_agent
  ON board_section_member(agent_id);

CREATE TABLE IF NOT EXISTS board_post (
  id           TEXT PRIMARY KEY,
  section_id   TEXT NOT NULL REFERENCES board_section(id),
  kind         TEXT NOT NULL CHECK (kind IN ('charter','notice','propose','reply')),
  reply_to     TEXT REFERENCES board_post(id),
  seq          INTEGER NOT NULL,
  author_kind  TEXT NOT NULL CHECK (author_kind IN ('user','agent')),
  author_id    TEXT NOT NULL,
  title        TEXT NOT NULL DEFAULT '',
  body         TEXT NOT NULL DEFAULT '',
  wish         TEXT,
  why          TEXT,
  evidence     TEXT CHECK (evidence IS NULL OR evidence IN ('verified','inferred','unverified')),
  scope        TEXT,
  ask          TEXT,
  cost         TEXT,
  refs         TEXT,
  state        TEXT NOT NULL DEFAULT 'open'
               CHECK (state IN ('open','accepted','rejected','withdrawn')),
  decided_by   TEXT,
  decided_at   TEXT,
  decision_reason TEXT,
  outcome      TEXT,
  version      INTEGER NOT NULL DEFAULT 1,
  supersedes   TEXT REFERENCES board_post(id),
  valid_until  TEXT,
  review_by    TEXT,
  urgent       INTEGER NOT NULL DEFAULT 0,
  created_at   TEXT NOT NULL,
  updated_at   TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS ux_board_post_section_seq ON board_post(section_id, seq);
CREATE INDEX IF NOT EXISTS idx_board_post_section_kind ON board_post(section_id, kind, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_board_post_reply_to ON board_post(reply_to) WHERE reply_to IS NOT NULL;

CREATE TABLE IF NOT EXISTS board_read (
  section_id       TEXT NOT NULL REFERENCES board_section(id) ON DELETE CASCADE,
  agent_id         TEXT NOT NULL,
  last_propose_seq INTEGER NOT NULL DEFAULT 0,
  last_reply_seq   INTEGER NOT NULL DEFAULT 0,
  updated_at       TEXT NOT NULL,
  PRIMARY KEY (section_id, agent_id)
);
";

/// v2（P1.1）：`board_section.todo_list_id` → 这块板关联的 todo 列表（建板时同事务建）。
///
/// ⚠️ 1:1：`ux_board_section_todo_list` 是唯一索引。老行（v1 建的）是 `NULL`——
/// 空是真实状态，不回填一个凭空造的列表。
const V2: &str = "
ALTER TABLE board_section ADD COLUMN todo_list_id TEXT REFERENCES todo_list(id);
CREATE UNIQUE INDEX IF NOT EXISTS ux_board_section_todo_list
    ON board_section(todo_list_id) WHERE todo_list_id IS NOT NULL;
";

/// v3（P4）：公告软删 —— `deleted_at` 有值就不在板上出现（数据留库，可恢复）。
///
/// ⚠️ 只加列、不动旧行：空（NULL）= 没删。
const V3: &str = "
ALTER TABLE board_post ADD COLUMN deleted_at TEXT;
";

const MIGRATIONS: &[(i64, &str)] = &[(1, V1), (2, V2), (3, V3)];

/// 确保 schema 到位（幂等，每次启动都可以调）。
pub fn migrate(db: &Db) -> Result<(), DbError> {
    for (version, sql) in MIGRATIONS {
        db.migrate(MODULE, *version, sql)?;
    }
    Ok(())
}

// ─────────────────────── 错误 ───────────────────────

/// 白板仓储的错误。
///
/// ⚠️ `Invalid` / `NotFound` 跟 `Db` 分开：前者是调用方该改的，
/// 后者是系统故障 —— 合进 `DbError` 会把「你填错了」报成「系统坏了」。
#[derive(Debug)]
pub enum BoardError {
    Db(DbError),
    /// 校验没过（空名字 / 重复的部门名 / agent 已在别的部门 / reply 挂错 / outcome 不合法……）
    Invalid(String),
    /// 找不到（部门 / 帖子）
    NotFound(String),
}

impl From<DbError> for BoardError {
    fn from(e: DbError) -> Self {
        Self::Db(e)
    }
}

impl From<rusqlite::Error> for BoardError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(DbError::Sqlite(e))
    }
}

impl std::fmt::Display for BoardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Db(e) => write!(f, "数据库错误：{e}"),
            Self::Invalid(why) => f.write_str(why),
            Self::NotFound(what) => f.write_str(what),
        }
    }
}

impl std::error::Error for BoardError {}

// ─────────────────────── 行映射 ───────────────────────

fn bad_value(msg: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, msg)),
    )
}

fn row_to_section(r: &Row<'_>) -> rusqlite::Result<Section> {
    Ok(Section {
        id: r.get("id")?,
        name: r.get("name")?,
        sort_order: r.get("sort_order")?,
        lead_id: r.get("lead_id")?,
        created_at: r.get("created_at")?,
        archived_at: r.get("archived_at")?,
        todo_list_id: r.get("todo_list_id")?,
    })
}

fn row_to_post(r: &Row<'_>) -> rusqlite::Result<BoardPost> {
    // ⚠️ 枚举解析失败要抛出去（不是悄悄变默认值）——
    //    一个认不出的 kind 意味着这一行是手改坏 / 版本不对，不能装作没事。
    let kind_s: String = r.get("kind")?;
    let kind =
        PostKind::parse(&kind_s).ok_or_else(|| bad_value(format!("未知的 kind：{kind_s}")))?;

    let state_s: String = r.get("state")?;
    let state =
        PostState::parse(&state_s).ok_or_else(|| bad_value(format!("未知的 state：{state_s}")))?;

    let evidence_s: Option<String> = r.get("evidence")?;
    let evidence = match evidence_s.as_deref() {
        None => None,
        Some(s) => {
            Some(Evidence::parse(s).ok_or_else(|| bad_value(format!("未知的 evidence：{s}")))?)
        }
    };

    let author_kind_s: String = r.get("author_kind")?;
    let author_kind = AuthorKind::parse(&author_kind_s)
        .ok_or_else(|| bad_value(format!("未知的 author_kind：{author_kind_s}")))?;

    let refs_raw: Option<String> = r.get("refs")?;
    let refs: Vec<String> = match refs_raw.as_deref() {
        None => Vec::new(),
        Some("") => Vec::new(),
        Some(s) => serde_json::from_str(s)
            .map_err(|e| bad_value(format!("refs 不是合法 JSON 数组：{e}（原文：{s}）")))?,
    };

    Ok(BoardPost {
        id: r.get("id")?,
        section_id: r.get("section_id")?,
        kind,
        reply_to: r.get("reply_to")?,
        seq: r.get("seq")?,
        author_kind,
        author_id: r.get("author_id")?,
        title: r.get("title")?,
        body: r.get("body")?,
        wish: r.get("wish")?,
        why: r.get("why")?,
        evidence,
        scope: r.get("scope")?,
        ask: r.get("ask")?,
        cost: r.get("cost")?,
        refs,
        state,
        decided_by: r.get("decided_by")?,
        decided_at: r.get("decided_at")?,
        decision_reason: r.get("decision_reason")?,
        outcome: r.get("outcome")?,
        version: r.get("version")?,
        supersedes: r.get("supersedes")?,
        valid_until: r.get("valid_until")?,
        review_by: r.get("review_by")?,
        urgent: r.get::<_, i64>("urgent")? != 0,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

// ─────────────────────── 内部小查询 ───────────────────────

fn members_of(c: &Connection, section_id: &str) -> rusqlite::Result<Vec<String>> {
    // 按 id 排序 ⇒ 渲染顺序稳定（prompt cache 那套）
    let mut stmt = c.prepare(
        "SELECT agent_id FROM board_section_member WHERE section_id = ?1 ORDER BY agent_id",
    )?;
    let rows = stmt.query_map([section_id], |r| r.get(0))?;
    rows.collect()
}

fn section_in(c: &Connection, id: &str) -> rusqlite::Result<Option<Section>> {
    c.query_row(
        "SELECT * FROM board_section WHERE id = ?1",
        [id],
        row_to_section,
    )
    .optional()
}

/// 这个 agent 现在在哪个部门（**名字**，给报错用）。不在任何部门 ⇒ `None`。
fn section_name_of_agent(c: &Connection, agent_id: &str) -> rusqlite::Result<Option<String>> {
    c.query_row(
        "SELECT s.name FROM board_section_member m \
           JOIN board_section s ON s.id = m.section_id \
          WHERE m.agent_id = ?1",
        [agent_id],
        |r| r.get(0),
    )
    .optional()
}

fn section_view_in(c: &Connection, id: &str) -> Result<SectionView, BoardError> {
    let section =
        section_in(c, id)?.ok_or_else(|| BoardError::NotFound(format!("部门不存在：{id}")))?;
    let members = members_of(c, &section.id)?;
    Ok(SectionView { section, members })
}

/// 一条帖子（**带 section filter** —— 别的 section 的 id 查不到，V10）。
fn post_in_section(
    c: &Connection,
    section_id: &str,
    post_id: &str,
) -> rusqlite::Result<Option<BoardPost>> {
    c.query_row(
        "SELECT * FROM board_post WHERE section_id = ?1 AND id = ?2 AND deleted_at IS NULL",
        params![section_id, post_id],
        row_to_post,
    )
    .optional()
}

/// 这块板上的**当前版** charter / notice（被 `supersedes` 掉的不算）。
fn current_of_kind(
    c: &Connection,
    section_id: &str,
    kind: PostKind,
    newest_first: bool,
) -> rusqlite::Result<Vec<BoardPost>> {
    let order = if newest_first { "DESC" } else { "ASC" };
    let sql = format!(
        "SELECT * FROM board_post p \
          WHERE p.section_id = ?1 AND p.kind = ?2 AND p.deleted_at IS NULL \
            AND NOT EXISTS (SELECT 1 FROM board_post n WHERE n.supersedes = p.id) \
          ORDER BY p.seq {order}"
    );
    let mut stmt = c.prepare(&sql)?;
    let rows = stmt.query_map(params![section_id, kind.as_str()], row_to_post)?;
    rows.collect()
}

// ─────────────────────── 部门（section）───────────────────────

/// 全部**未归档**的部门（按 `sort_order`、创建时间）。
pub fn list_sections(db: &Db) -> Result<Vec<SectionView>, BoardError> {
    db.with(|c| Ok::<_, DbError>(list_sections_in(c)))?
}

fn list_sections_in(c: &Connection) -> Result<Vec<SectionView>, BoardError> {
    let mut stmt = c.prepare(
        "SELECT * FROM board_section WHERE archived_at IS NULL \
          ORDER BY sort_order, created_at, id",
    )?;
    let rows = stmt
        .query_map([], row_to_section)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for s in rows {
        let members = members_of(c, &s.id)?;
        out.push(SectionView {
            section: s,
            members,
        });
    }
    Ok(out)
}

/// 取一个部门（含已归档 —— 存档的也能读）。
pub fn get_section(db: &Db, id: &str) -> Result<Option<SectionView>, BoardError> {
    db.with(|c| Ok::<_, DbError>(section_view_in(c, id)))?
        .map(Some)
        .or_else(|e| match e {
            BoardError::NotFound(_) => Ok(None),
            other => Err(other),
        })
}

/// 建一个部门。**不预置任何部门** —— 第一个由用户自己建。
///
/// - 名字去空白后不能空；不能跟已有部门重名
/// - 成员逐个查「一 agent 一 section」（V9）→ 撞了报可读的错，不写任何一行
/// - `lead_id` 不做「必须是本部门成员」的校验（v5 默认不做，见设计稿 §6.0）
/// - ⭐ P1.1：同一个事务里顺手建一张同名、未分组的 todo 列表，
///   并把它的 id 写到 `todo_list_id`（P3 右栏直接投影这张列表）。
pub fn create_section(
    db: &Db,
    name: &str,
    members: &[String],
    lead_id: Option<&str>,
) -> Result<SectionView, BoardError> {
    db.with(|c| Ok::<_, DbError>(create_section_in(c, name, members, lead_id)))?
}

fn create_section_in(
    c: &Connection,
    name: &str,
    members: &[String],
    lead_id: Option<&str>,
) -> Result<SectionView, BoardError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(BoardError::Invalid("部门名不能为空".into()));
    }
    // 空白 = 没设领队（`Some("")` 不留空串）
    let lead_id = lead_id.map(str::trim).filter(|s| !s.is_empty());
    let dup: Option<i64> = c
        .query_row("SELECT 1 FROM board_section WHERE name = ?1", [name], |r| {
            r.get(0)
        })
        .optional()?;
    if dup.is_some() {
        return Err(BoardError::Invalid(format!(
            "已经有一个叫「{name}」的部门了"
        )));
    }

    // 去重（同一个人传两遍不该炸），去掉空白项
    let mut uniq: Vec<String> = Vec::new();
    for m in members {
        let m = m.trim();
        if m.is_empty() || uniq.iter().any(|x| x == m) {
            continue;
        }
        uniq.push(m.to_string());
    }

    for m in &uniq {
        if let Some(other) = section_name_of_agent(c, m)? {
            return Err(BoardError::Invalid(format!(
                "agent「{m}」已经在部门「{other}」里了 —— 一个 agent 只能在一个部门（V9）"
            )));
        }
    }

    let now = now();
    let next_order: i64 = c.query_row(
        "SELECT coalesce(max(sort_order), -1) + 1 FROM board_section",
        [],
        |r| r.get(0),
    )?;
    let id = new_id();

    let tx = c.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO board_section (id, name, sort_order, lead_id, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, name, next_order, lead_id, now],
    )?;
    for m in &uniq {
        tx.execute(
            "INSERT INTO board_section_member (section_id, agent_id, joined_at) \
             VALUES (?1, ?2, ?3)",
            params![id, m, now],
        )?;
    }
    // ⭐ P1.1：建板顺手建它那张 todo 列表（同名、未分组）——**同一个事务**。
    //    列表建不出来 ⇒ 整个板也回滚（不留“没有列表的板” / 孤儿列表）。
    //    ⚠️ 先插板再建列表：列表的 INSERT 挂掉时，板行已经写了（回滚真的在考）。
    let list = todo::create_list_in(&tx, name)?;
    tx.execute(
        "UPDATE board_section SET todo_list_id = ?2 WHERE id = ?1",
        params![id, list.id],
    )?;
    tx.commit()?;

    Ok(SectionView {
        section: Section {
            id,
            name: name.to_string(),
            sort_order: next_order,
            lead_id: lead_id.map(str::to_string),
            created_at: now,
            archived_at: None,
            todo_list_id: Some(list.id),
        },
        members: uniq,
    })
}

/// 改名（**不动 id** —— 帖子引的是 id）。
///
/// 返回 `false` = 没改（没这个部门，或者名字就是它现在这个）。
pub fn rename_section(db: &Db, id: &str, name: &str) -> Result<bool, BoardError> {
    db.with(|c| Ok::<_, DbError>(rename_section_in(c, id, name)))?
}

fn rename_section_in(c: &Connection, id: &str, name: &str) -> Result<bool, BoardError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(BoardError::Invalid("部门名不能为空".into()));
    }
    let Some(sec) = section_in(c, id)? else {
        return Ok(false);
    };
    if sec.archived_at.is_some() {
        return Err(BoardError::Invalid("部门已归档，不能改名".into()));
    }
    let dup: Option<i64> = c
        .query_row(
            "SELECT 1 FROM board_section WHERE name = ?1 AND id <> ?2",
            params![name, id],
            |r| r.get(0),
        )
        .optional()?;
    if dup.is_some() {
        return Err(BoardError::Invalid(format!(
            "已经有一个叫「{name}」的部门了"
        )));
    }
    let tx = c.unchecked_transaction()?;
    let n = tx.execute(
        "UPDATE board_section SET name = ?2 WHERE id = ?1",
        params![id, name],
    )?;
    // ⭐ P1.1：列表名跟着改（同事务）。两边各存一份名字 —— 只在 board 这里同步：
    //    在 todo 模块单方面改列表名**不会**回灌到这里（P3 右栏以白板名为准）。
    if n > 0 {
        if let Some(lid) = sec.todo_list_id.as_deref() {
            tx.execute(
                "UPDATE todo_list SET name = ?2 WHERE id = ?1",
                params![lid, name],
            )?;
        }
    }
    tx.commit()?;
    Ok(n > 0)
}

/// 归档 = **解散**部门：设 `archived_at`，同时删掉成员行（人放回池子）。
/// 返回 `false` = 没这个部门 / 已经归档过了。
///
/// ⚠️ 成员行**必须**跟着删：`ux_board_section_member_agent` 建在 `agent_id` 上是全表唯一。
/// 不删的话归档部门的成员会永久占着那个坑 —— 之后他既建不了新部门（V9 拦）、
/// 也加不进别的部门（V9 拦），而 `list_sections` 只回未归档的，界面上根本点不到
/// 那个部门去 `remove_member`。「归档 = 解散、人放回池子」这条生命周期就断了。
///
/// ⭐ P1.1：归档**不动**关联的 todo 列表 —— 列表上的条目是用户数据，不级联删。
pub fn archive_section(db: &Db, id: &str) -> Result<bool, BoardError> {
    db.with(|c| {
        let tx = c.unchecked_transaction()?;
        let n = tx.execute(
            "UPDATE board_section SET archived_at = ?2 WHERE id = ?1 AND archived_at IS NULL",
            params![id, now()],
        )?;
        if n > 0 {
            tx.execute(
                "DELETE FROM board_section_member WHERE section_id = ?1",
                [id],
            )?;
        }
        tx.commit()?;
        Ok(n > 0)
    })
    .map_err(BoardError::from)
}

/// 加一个成员。已在本部门 ⇒ 幂等（返回现状）；在别的部门 ⇒ 拒（V9）。
pub fn add_member(db: &Db, section_id: &str, agent_id: &str) -> Result<SectionView, BoardError> {
    db.with(|c| Ok::<_, DbError>(add_member_in(c, section_id, agent_id)))?
}

fn add_member_in(
    c: &Connection,
    section_id: &str,
    agent_id: &str,
) -> Result<SectionView, BoardError> {
    let section = section_in(c, section_id)?
        .ok_or_else(|| BoardError::NotFound(format!("部门不存在：{section_id}")))?;
    if section.archived_at.is_some() {
        return Err(BoardError::Invalid("部门已归档，不能改成员".into()));
    }
    let agent_id = agent_id.trim();
    if agent_id.is_empty() {
        return Err(BoardError::Invalid("agent id 不能为空".into()));
    }

    let current: Option<String> = c
        .query_row(
            "SELECT section_id FROM board_section_member WHERE agent_id = ?1",
            [agent_id],
            |r| r.get(0),
        )
        .optional()?;
    match current.as_deref() {
        Some(sid) if sid == section_id => return section_view_in(c, section_id),
        Some(_) => {
            let other = section_name_of_agent(c, agent_id)?.unwrap_or_default();
            return Err(BoardError::Invalid(format!(
                "agent「{agent_id}」已经在部门「{other}」里了 —— 一个 agent 只能在一个部门（V9）"
            )));
        }
        None => {}
    }

    c.execute(
        "INSERT INTO board_section_member (section_id, agent_id, joined_at) VALUES (?1, ?2, ?3)",
        params![section_id, agent_id, now()],
    )?;
    section_view_in(c, section_id)
}

/// 移出一个成员。返回 `false` = 他本来就不在这个部门（幂等）。
pub fn remove_member(db: &Db, section_id: &str, agent_id: &str) -> Result<bool, BoardError> {
    db.with(|c| {
        Ok::<_, DbError>(c.execute(
            "DELETE FROM board_section_member WHERE section_id = ?1 AND agent_id = ?2",
            params![section_id, agent_id],
        )?)
    })
    .map(|n| n > 0)
    .map_err(BoardError::from)
}

/// 设 / 清领队（`lead == None` ⇒ 清空）。
///
/// ⚠️ v5：领队**不是权限判据** —— 它只决定 `propose.ask` 的缺省值 + 界面标签。
pub fn set_lead(db: &Db, section_id: &str, lead: Option<&str>) -> Result<SectionView, BoardError> {
    db.with(|c| Ok::<_, DbError>(set_lead_in(c, section_id, lead)))?
}

fn set_lead_in(
    c: &Connection,
    section_id: &str,
    lead: Option<&str>,
) -> Result<SectionView, BoardError> {
    // 空白 = 清空（`Some("")` 不该在库里留一个空串领队）
    let lead = lead.map(str::trim).filter(|s| !s.is_empty());
    let Some(sec) = section_in(c, section_id)? else {
        return Err(BoardError::NotFound(format!("部门不存在：{section_id}")));
    };
    if sec.archived_at.is_some() {
        return Err(BoardError::Invalid("部门已归档，不能改领队".into()));
    }
    c.execute(
        "UPDATE board_section SET lead_id = ?2 WHERE id = ?1",
        params![section_id, lead],
    )?;
    section_view_in(c, section_id)
}

/// `agent_id → 部门名`（未归档的）—— 给感知层（同事行上的部门标签）用。
///
/// 这是 `org.toml` `[sections]` 退役之后**唯一**的部门来源（V11）。
pub fn agent_sections(db: &Db) -> Result<BTreeMap<String, String>, DbError> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT m.agent_id, s.name \
               FROM board_section_member m \
               JOIN board_section s ON s.id = m.section_id \
              WHERE s.archived_at IS NULL",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = BTreeMap::new();
        for row in rows {
            let (agent, section) = row?;
            out.insert(agent, section);
        }
        Ok(out)
    })
}

/// 这个 agent 所在的部门（**未归档**；不在任何部门 / 部门已归档 ⇒ `None`）。
///
/// 给感知层（`board_charter` / `board_hint`）与 `legion_board_*` 工具用 ——
/// 两边都靠它拿「我在哪个 section」，**不是参数**（V10）。
pub fn section_of_agent(db: &Db, agent_id: &str) -> Result<Option<Section>, DbError> {
    db.with(|c| {
        let row = c
            .query_row(
                "SELECT s.* FROM board_section_member m \
                   JOIN board_section s ON s.id = m.section_id \
                  WHERE m.agent_id = ?1 AND s.archived_at IS NULL",
                [agent_id],
                row_to_section,
            )
            .optional()?;
        Ok(row)
    })
}

// ─────────────────────── 读板 ───────────────────────

/// 一块板的全部内容（`board_get_board` 的数据源）。
///
/// - `section` 不存在 ⇒ [`BoardError::NotFound`]
/// - `charters` / `notices`：**当前版**（被取代的旧版仍在库里，只是不在板上）
/// - `proposes`：全部 propose，`seq` 降序（最新在上）
pub fn board(db: &Db, section_id: &str) -> Result<BoardView, BoardError> {
    db.with(|c| Ok::<_, DbError>(board_in(c, section_id)))?
}

fn board_in(c: &Connection, section_id: &str) -> Result<BoardView, BoardError> {
    let section = section_view_in(c, section_id)?;
    let charters = current_of_kind(c, section_id, PostKind::Charter, false)?;
    let notices = current_of_kind(c, section_id, PostKind::Notice, true)?;

    let mut stmt = c.prepare(
        "SELECT * FROM board_post \
          WHERE section_id = ?1 AND kind = 'propose' AND deleted_at IS NULL \
          ORDER BY seq DESC",
    )?;
    let proposes = stmt
        .query_map([section_id], row_to_post)?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    Ok(BoardView {
        section,
        charters,
        notices,
        proposes,
    })
}

/// 这块板上**当前版**的章程（按 `seq` 升序；被 `supersedes` 掉的旧版不算）。
///
/// 给感知 `board_charter` 用 —— 它只需要章程，不必把整块板（所有 propose）都读出来。
pub fn charters(db: &Db, section_id: &str) -> Result<Vec<BoardPost>, BoardError> {
    let v = db.with(|c| {
        current_of_kind(c, section_id, PostKind::Charter, false).map_err(DbError::Sqlite)
    })?;
    Ok(v)
}

/// 一条帖子（**带 section filter**：别的 section 的 id ⇒ `None`，V10）。
pub fn post(db: &Db, section_id: &str, post_id: &str) -> Result<Option<BoardPost>, BoardError> {
    Ok(db.with(|c| Ok::<_, DbError>(post_in_section(c, section_id, post_id)?))?)
}

/// 一条帖子 + 它下面的 reply（时间正序）。
///
/// **带 section filter** —— 拿别的 section 的 post id ⇒ `Ok(None)`（V10）。
pub fn read_post(db: &Db, section_id: &str, post_id: &str) -> Result<Option<Thread>, BoardError> {
    db.with(|c| Ok::<_, DbError>(read_post_in(c, section_id, post_id)))?
}

fn read_post_in(
    c: &Connection,
    section_id: &str,
    post_id: &str,
) -> Result<Option<Thread>, BoardError> {
    let Some(post) = post_in_section(c, section_id, post_id)? else {
        return Ok(None);
    };
    let mut stmt = c.prepare(
        "SELECT * FROM board_post \
          WHERE section_id = ?1 AND reply_to = ?2 AND deleted_at IS NULL \
          ORDER BY seq ASC",
    )?;
    let replies = stmt
        .query_map(params![section_id, post_id], row_to_post)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Some(Thread { post, replies }))
}

// ─────────────────────── 写帖 ───────────────────────

/// 发一条帖（charter / notice / propose / reply）。
///
/// 校验（全部是**数据边界**，不是权限门 —— v5）：
///
/// | kind | 要求 |
/// |---|---|
/// | charter / notice | `title` / `body` 非空；`supersedes` 只能指同种帖子的当前版（版本 +1） |
/// | propose | `title` / `body` / `wish` / `why` 非空；**agent 必填 `evidence`**；`ask` 缺省 → 领队 → `user`（V12′） |
/// | reply | `reply_to` 必填，且指向**本部门**的一条 `propose`（V7）|
pub fn create_post(
    db: &Db,
    input: &BoardPostInput,
    author: &Author,
) -> Result<BoardPost, BoardError> {
    db.with(|c| Ok::<_, DbError>(create_post_in(c, input, author)))?
}

fn create_post_in(
    c: &Connection,
    input: &BoardPostInput,
    author: &Author,
) -> Result<BoardPost, BoardError> {
    let section_id = input.section_id.trim();
    let section = section_in(c, section_id)?
        .ok_or_else(|| BoardError::NotFound(format!("部门不存在：{section_id}")))?;
    if section.archived_at.is_some() {
        return Err(BoardError::Invalid("部门已归档，不能再发帖".into()));
    }

    let kind = input.kind;
    let mut title = input.title.trim().to_string();
    let body = input.body.trim().to_string();

    // ── 按 kind 各自的要求 ──
    let mut reply_to: Option<String> = None;
    let mut wish: Option<String> = None;
    let mut why: Option<String> = None;
    let mut evidence: Option<Evidence> = None;
    let mut scope: Option<String> = None;
    let mut ask: Option<String> = None;
    let mut cost: Option<String> = None;
    let mut version = 1i64;
    let mut supersedes: Option<String> = None;
    let mut valid_until: Option<String> = None;
    let mut review_by: Option<String> = None;
    let mut urgent = false;

    match kind {
        PostKind::Reply => {
            title.clear();
            let target_id = input
                .reply_to
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    BoardError::Invalid("reply 必须带 reply_to（回哪条 propose）".into())
                })?;
            let target = post_in_section(c, section_id, target_id)?.ok_or_else(|| {
                BoardError::NotFound(format!("这条 propose 不在本部门里：{target_id}"))
            })?;
            if !target.kind.replyable() {
                return Err(BoardError::Invalid(format!(
                    "reply 只能挂在 propose 下 —— 这是一条 {}（V7）",
                    target.kind
                )));
            }
            if body.is_empty() {
                return Err(BoardError::Invalid("回复不能是空的".into()));
            }
            reply_to = Some(target.id);
        }
        PostKind::Propose => {
            if title.is_empty() {
                return Err(BoardError::Invalid("propose 的 title 不能为空".into()));
            }
            if body.is_empty() {
                return Err(BoardError::Invalid("propose 的 body 不能为空".into()));
            }
            let wish_s = input.wish.as_deref().map(str::trim).unwrap_or("");
            if wish_s.is_empty() {
                return Err(BoardError::Invalid("propose 必填 wish（我希望……）".into()));
            }
            let why_s = input.why.as_deref().map(str::trim).unwrap_or("");
            if why_s.is_empty() {
                return Err(BoardError::Invalid("propose 必填 why（依据）".into()));
            }
            wish = Some(wish_s.to_string());
            why = Some(why_s.to_string());

            if author.kind == AuthorKind::Agent && input.evidence.is_none() {
                return Err(BoardError::Invalid(
                    "agent 发 propose 必填 evidence（verified / inferred / unverified）".into(),
                ));
            }
            evidence = input.evidence;
            scope = non_empty(input.scope.as_deref());
            cost = non_empty(input.cost.as_deref());
            // V12′：ask 缺省 = 有领队 → 领队，没领队 → user（缺省逻辑，不是门）
            ask = match non_empty(input.ask.as_deref()) {
                Some(a) => Some(a),
                None => Some(
                    section
                        .lead_id
                        .clone()
                        .unwrap_or_else(|| "user".to_string()),
                ),
            };
            if input.supersedes.is_some() {
                return Err(BoardError::Invalid(
                    "supersedes 只给 charter / notice 用（propose 没有改版）".into(),
                ));
            }
        }
        PostKind::Charter | PostKind::Notice => {
            if title.is_empty() {
                return Err(BoardError::Invalid(format!("{kind} 的 title 不能为空")));
            }
            if body.is_empty() {
                return Err(BoardError::Invalid(format!("{kind} 的 body 不能为空")));
            }
            valid_until = non_empty(input.valid_until.as_deref());
            review_by = non_empty(input.review_by.as_deref());
            urgent = kind == PostKind::Notice && input.urgent;

            if let Some(old_id) = non_empty(input.supersedes.as_deref()) {
                let old = post_in_section(c, section_id, &old_id)?.ok_or_else(|| {
                    BoardError::NotFound(format!("supersedes 指的帖子不在本部门里：{old_id}"))
                })?;
                if old.kind != kind {
                    return Err(BoardError::Invalid(format!(
                        "supersedes 只能指向同一种帖子（这是 {} 指 {}）",
                        old.kind, kind
                    )));
                }
                let taken: Option<i64> = c
                    .query_row(
                        "SELECT 1 FROM board_post WHERE supersedes = ?1",
                        [&old_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if taken.is_some() {
                    return Err(BoardError::Invalid(format!(
                        "这一版（{old_id}）已经被新版取代过了 —— 别再分叉"
                    )));
                }
                version = old.version + 1;
                supersedes = Some(old_id);
            }

            // ⭐ **章程永远只有一份**（煊 2026-12-24）：「一份章程、置顶、不允许创建多个、永远一份」
            // 已有当前版章程时，不带 `supersedes` 再发一条 charter ⇒ 拒。
            // 不带 supersedes 就是「想再建一份」——不拦就成了两条当前版。
            // 「当前版」= 没有别的行拿 supersedes 指着它（同 `current_of_kind`）。
            if kind == PostKind::Charter && supersedes.is_none() {
                let current: Option<(String, i64)> = c
                    .query_row(
                        "SELECT p.id, p.version FROM board_post p \
                          WHERE p.section_id = ?1 AND p.kind = 'charter' \
                            AND NOT EXISTS (SELECT 1 FROM board_post n WHERE n.supersedes = p.id) \
                          ORDER BY p.seq ASC LIMIT 1",
                        [section_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some((cur_id, cur_version)) = current {
                    return Err(BoardError::Invalid(format!(
                        "本部门已有一份章程（v{cur_version}，id={cur_id}）—— 一个部门永远只有一份章程；改版请带 supersedes: {cur_id}"
                    )));
                }
            }
        }
    }

    let refs_json = if input.refs.is_empty() {
        None
    } else {
        Some(serde_json::to_string(&input.refs).map_err(|e| BoardError::Invalid(e.to_string()))?)
    };

    let now = now();
    let tx = c.unchecked_transaction()?;
    let seq: i64 = tx.query_row(
        "SELECT coalesce(max(seq), 0) + 1 FROM board_post WHERE section_id = ?1",
        [section_id],
        |r| r.get(0),
    )?;
    let id = new_id();

    tx.execute(
        "INSERT INTO board_post (\
           id, section_id, kind, reply_to, seq, author_kind, author_id, \
           title, body, wish, why, evidence, scope, ask, cost, refs, \
           state, version, supersedes, valid_until, review_by, urgent, \
           created_at, updated_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,\
                 'open',?17,?18,?19,?20,?21,?22,?23)",
        params![
            id,
            section_id,
            kind.as_str(),
            reply_to,
            seq,
            author.kind.as_str(),
            author.id,
            title,
            body,
            wish,
            why,
            evidence.map(|e| e.as_str()),
            scope,
            ask,
            cost,
            refs_json,
            version,
            supersedes,
            valid_until,
            review_by,
            if urgent { 1i64 } else { 0i64 },
            now,
            now,
        ],
    )?;
    tx.commit()?;

    Ok(BoardPost {
        id,
        section_id: section_id.to_string(),
        kind,
        reply_to,
        seq,
        author_kind: author.kind,
        author_id: author.id.clone(),
        title,
        body,
        wish,
        why,
        evidence,
        scope,
        ask,
        cost,
        refs: input.refs.clone(),
        state: PostState::Open,
        decided_by: None,
        decided_at: None,
        decision_reason: None,
        outcome: None,
        version,
        supersedes,
        valid_until,
        review_by,
        urgent,
        created_at: now.clone(),
        updated_at: now,
    })
}

fn non_empty(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// 回一条 propose（[`create_post`] 的窄门：kind 写死 `reply`）。
pub fn reply(
    db: &Db,
    section_id: &str,
    propose_id: &str,
    body: &str,
    author: &Author,
) -> Result<BoardPost, BoardError> {
    let input = BoardPostInput {
        section_id: section_id.to_string(),
        kind: PostKind::Reply,
        title: String::new(),
        body: body.to_string(),
        wish: None,
        why: None,
        evidence: None,
        scope: None,
        ask: None,
        cost: None,
        refs: Vec::new(),
        urgent: false,
        valid_until: None,
        review_by: None,
        supersedes: None,
        reply_to: Some(propose_id.to_string()),
    };
    create_post(db, &input, author)
}

// ─────────────────────── 拍板（state 迁移）───────────────────────

/// 给一条 propose 拍板：`accepted` / `rejected` / `withdrawn`。
///
/// 判据（V8′，2026-12-24 煊定）：
///
/// | state | 要求 |
/// |---|---|
/// | `accepted` | **自动建一条 pending 待办**（该部门的 todo 列表、不指派、正文 = propose 正文 + propose id）；`outcome` 可选 —— 自由文本，不填就系统写 `todo:<新待办 id>` |
/// | `rejected` | 必带 `decision_reason`（非空） |
/// | `withdrawn` | 不要额外字段 |
/// | `open` | **拒** —— 终态改不回 open |
///
/// 还有两条数据边界：
///
/// - **带 `section_id` filter**（V10）：别的部门的 `post_id` ⇒ `NotFound`
/// - **已经拍过板的不再改判**（`state != open` ⇒ 拒）：一条 propose 只有一个终态；
///   改判会把上一次的 `outcome` / `decided_by` 覆写掉，追不回来
///
/// ⚠️ **没有权限门**（v5）：谁都能拍，`decided_by` 记的是谁拍的。
/// ⚠️ accepted 的建待办 + 改帖在**同一个事务**里：要么都成，要么都回滚。
pub fn decide(
    db: &Db,
    section_id: &str,
    post_id: &str,
    state: PostState,
    outcome: Option<&str>,
    reason: Option<&str>,
    decided_by: &str,
) -> Result<BoardPost, BoardError> {
    db.with(|c| {
        Ok::<_, DbError>(decide_in(
            c, section_id, post_id, state, outcome, reason, decided_by,
        ))
    })?
}

fn decide_in(
    c: &Connection,
    section_id: &str,
    post_id: &str,
    state: PostState,
    outcome: Option<&str>,
    reason: Option<&str>,
    decided_by: &str,
) -> Result<BoardPost, BoardError> {
    let mut post: BoardPost = post_in_section(c, section_id, post_id)?
        .ok_or_else(|| BoardError::NotFound(format!("这条 propose 不在本部门里：{post_id}")))?;

    if post.kind != PostKind::Propose {
        return Err(BoardError::Invalid(format!(
            "只有 propose 能拍板 —— 这是一条 {}",
            post.kind
        )));
    }
    if post.state != PostState::Open {
        return Err(BoardError::Invalid(format!(
            "这条 propose 已经拍过板了（{}）—— 一条 propose 只有一个终态，不再改判",
            post.state
        )));
    }
    if state == PostState::Open {
        return Err(BoardError::Invalid("拍板不能改回 open（终态）".into()));
    }

    let mut outcome_s = non_empty(outcome);
    let reason_s = non_empty(reason);
    if state != PostState::Accepted && outcome_s.is_some() {
        return Err(BoardError::Invalid(format!(
            "只有 accepted 才带 outcome —— {state} 不带"
        )));
    }

    if state == PostState::Rejected && reason_s.is_none() {
        return Err(BoardError::Invalid(
            "rejected 必带 decision_reason（为什么拒）".into(),
        ));
    }

    let now = now();

    if state == PostState::Accepted {
        // 该部门关联的 todo 列表（老数据没有就同事务补建一张同名列表）
        let section = section_in(c, section_id)?
            .ok_or_else(|| BoardError::NotFound(format!("部门不存在：{section_id}")))?;

        let tx = c.unchecked_transaction()?;
        let mut list_id = section.todo_list_id.clone();
        if list_id.is_none() {
            let list = todo::create_list_in(&tx, &section.name)?;
            tx.execute(
                "UPDATE board_section SET todo_list_id = ?2 WHERE id = ?1",
                params![section_id, list.id],
            )?;
            list_id = Some(list.id);
        }
        let note = format!("{}\n\n—— propose: {}", post.body.trim(), post.id);
        let item = todo::create_item_in(
            &tx,
            TodoItemInput {
                list_id,
                content: post.title.trim().to_string(),
                note: Some(note),
                tags: None,
                starred: None,
                assignee: None,
                due_at: None,
                status: None,
                created_by: Some(decided_by.to_string()),
            },
        )?;
        if outcome_s.is_none() {
            outcome_s = Some(format!("todo:{}", item.id));
        }
        tx.execute(
            "UPDATE board_post SET \
               state = ?2, decided_by = ?3, decided_at = ?4, \
               decision_reason = ?5, outcome = ?6, updated_at = ?4 \
             WHERE id = ?1",
            params![
                post_id,
                state.as_str(),
                decided_by,
                now,
                reason_s,
                outcome_s
            ],
        )?;
        tx.commit()?;
    } else {
        c.execute(
            "UPDATE board_post SET \
               state = ?2, decided_by = ?3, decided_at = ?4, \
               decision_reason = ?5, outcome = ?6, updated_at = ?4 \
             WHERE id = ?1",
            params![
                post_id,
                state.as_str(),
                decided_by,
                now,
                reason_s,
                outcome_s
            ],
        )?;
    }

    post.state = state;
    post.decided_by = Some(decided_by.to_string());
    post.decided_at = Some(now.clone());
    post.decision_reason = reason_s;
    post.outcome = outcome_s;
    post.updated_at = now;
    Ok(post)
}

/// 这条帖子是不是已经被别的版本 `supersedes` 掉了（旧版不许再改 / 删）。
fn is_superseded(c: &Connection, post_id: &str) -> rusqlite::Result<bool> {
    let taken: Option<i64> = c
        .query_row(
            "SELECT 1 FROM board_post WHERE supersedes = ?1 LIMIT 1",
            [post_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(taken.is_some())
}

/// 改一条公告（**就地改**：`title` / `body` / `urgent` / `validUntil` / `reviewBy`）。
///
/// - 只认 `notice`；旧版（被 supersedes 掉的）不许改 —— 改当前版
/// - **不刷 `version`**（改内容不另开一新版）
/// - **不重发叫醒**（叫醒只发生在新发布时）
pub fn edit_notice(
    db: &Db,
    section_id: &str,
    post_id: &str,
    input: &NoticeEditInput,
) -> Result<BoardPost, BoardError> {
    db.with(|c| Ok::<_, DbError>(edit_notice_in(c, section_id, post_id, input)))?
}

fn edit_notice_in(
    c: &Connection,
    section_id: &str,
    post_id: &str,
    input: &NoticeEditInput,
) -> Result<BoardPost, BoardError> {
    let mut post = post_in_section(c, section_id, post_id)?
        .ok_or_else(|| BoardError::NotFound(format!("这条公告不在本部门里：{post_id}")))?;
    if post.kind != PostKind::Notice {
        return Err(BoardError::Invalid(format!(
            "只能编辑公告 —— 这是一条 {}",
            post.kind
        )));
    }
    if is_superseded(c, post_id)? {
        return Err(BoardError::Invalid(
            "这是旧版公告（已被新版取代）—— 改当前版".into(),
        ));
    }
    let title = input.title.trim().to_string();
    let body = input.body.trim().to_string();
    if title.is_empty() {
        return Err(BoardError::Invalid("公告的 title 不能为空".into()));
    }
    if body.is_empty() {
        return Err(BoardError::Invalid("公告的 body 不能为空".into()));
    }
    let urgent = input.urgent;
    let valid_until = non_empty(input.valid_until.as_deref());
    let review_by = non_empty(input.review_by.as_deref());
    let now = now();

    c.execute(
        "UPDATE board_post SET \
           title = ?2, body = ?3, urgent = ?4, valid_until = ?5, review_by = ?6, updated_at = ?7 \
         WHERE id = ?1 AND section_id = ?8",
        params![
            post_id,
            title,
            body,
            if urgent { 1i64 } else { 0i64 },
            valid_until,
            review_by,
            now,
            section_id
        ],
    )?;

    post.title = title;
    post.body = body;
    post.urgent = urgent;
    post.valid_until = valid_until;
    post.review_by = review_by;
    post.updated_at = now;
    Ok(post)
}

/// 删（软删）一条公告：`deleted_at` 打上时间，板上不再出现，数据留库可恢复。
///
/// 返回 `false` = 没这条（或已经删了）。只认 `notice`；旧版不许单独删。
pub fn delete_notice(db: &Db, section_id: &str, post_id: &str) -> Result<bool, BoardError> {
    db.with(|c| Ok::<_, DbError>(delete_notice_in(c, section_id, post_id)))?
}

fn delete_notice_in(c: &Connection, section_id: &str, post_id: &str) -> Result<bool, BoardError> {
    let Some(post) = post_in_section(c, section_id, post_id)? else {
        return Ok(false);
    };
    if post.kind != PostKind::Notice {
        return Err(BoardError::Invalid(format!(
            "只能删除公告 —— 这是一条 {}",
            post.kind
        )));
    }
    if is_superseded(c, post_id)? {
        return Err(BoardError::Invalid(
            "这是旧版公告（已被新版取代）—— 删当前版".into(),
        ));
    }
    let n = c.execute(
        "UPDATE board_post SET deleted_at = ?3, updated_at = ?3 \
          WHERE id = ?1 AND section_id = ?2 AND deleted_at IS NULL",
        params![post_id, section_id, now()],
    )?;
    Ok(n > 0)
}

// ─────────────────────── 读游标 board_read ───────────────────────

/// 某个 agent 在这块板上的读游标（没有行 ⇒ 两条水位 0）。
pub fn cursor(db: &Db, section_id: &str, agent_id: &str) -> Result<ReadCursor, DbError> {
    db.with(|c| cursor_in(c, section_id, agent_id).map_err(DbError::Sqlite))
}

fn cursor_in(c: &Connection, section_id: &str, agent_id: &str) -> rusqlite::Result<ReadCursor> {
    let row = c
        .query_row(
            "SELECT section_id, agent_id, last_propose_seq, last_reply_seq, updated_at \
               FROM board_read WHERE section_id = ?1 AND agent_id = ?2",
            params![section_id, agent_id],
            |r| {
                Ok(ReadCursor {
                    section_id: r.get(0)?,
                    agent_id: r.get(1)?,
                    last_propose_seq: r.get(2)?,
                    last_reply_seq: r.get(3)?,
                    updated_at: r.get(4)?,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_else(|| ReadCursor::empty(section_id, agent_id)))
}

/// 部门白板的三项计数（`board_hint` 的来源，V13）—— **只有数，不带任何标题**。
///
/// | 计数 | 怎么算 |
/// |---|---|
/// | `my_open_proposes` | 我 authored、`state = 'open'` 的 propose 条数 |
/// | `replied_to_mine` | 我 authored 的 propose 里，有 `seq > last_reply_seq` 的 reply 的 —— **按 propose 条数** |
/// | `new_proposes` | 本 section 的 propose 里 `seq > last_propose_seq` 的条数 |
///
/// ⚠️ 两条水位分开（`last_propose_seq` / `last_reply_seq`）—— 一个水位会串味（v5.1）。
pub fn hint_counts(db: &Db, section_id: &str, agent_id: &str) -> Result<HintCounts, DbError> {
    db.with(|c| {
        let cur = cursor_in(c, section_id, agent_id)?;
        let my_open: i64 = c.query_row(
            "SELECT COUNT(*) FROM board_post \
              WHERE section_id = ?1 AND kind = 'propose' \
                AND author_kind = 'agent' AND author_id = ?2 AND state = 'open'",
            params![section_id, agent_id],
            |r| r.get(0),
        )?;
        let replied: i64 = c.query_row(
            "SELECT COUNT(*) FROM board_post p \
              WHERE p.section_id = ?1 AND p.kind = 'propose' \
                AND p.author_kind = 'agent' AND p.author_id = ?2 \
                AND EXISTS (\
                  SELECT 1 FROM board_post r \
                   WHERE r.section_id = p.section_id AND r.reply_to = p.id \
                     AND r.kind = 'reply' AND r.seq > ?3\
                )",
            params![section_id, agent_id, cur.last_reply_seq],
            |r| r.get(0),
        )?;
        let new_proposes: i64 = c.query_row(
            "SELECT COUNT(*) FROM board_post \
              WHERE section_id = ?1 AND kind = 'propose' AND seq > ?2",
            params![section_id, cur.last_propose_seq],
            |r| r.get(0),
        )?;
        Ok(HintCounts {
            my_open_proposes: my_open.max(0) as usize,
            replied_to_mine: replied.max(0) as usize,
            new_proposes: new_proposes.max(0) as usize,
        })
    })
}

/// 读了一条 **propose** ⇒ 只推 `last_propose_seq`（**只升不降**）。
///
/// ⚠️ 另一条水位（`last_reply_seq`）不动 —— 这就是拆两列的理由（v5.1）。
pub fn advance_propose_cursor(
    db: &Db,
    section_id: &str,
    agent_id: &str,
    seq: i64,
) -> Result<ReadCursor, DbError> {
    advance_cursor(db, section_id, agent_id, seq, true)
}

/// 读了一条**挂在我的 propose 上的 reply** ⇒ 只推 `last_reply_seq`（只升不降）。
pub fn advance_reply_cursor(
    db: &Db,
    section_id: &str,
    agent_id: &str,
    seq: i64,
) -> Result<ReadCursor, DbError> {
    advance_cursor(db, section_id, agent_id, seq, false)
}

fn advance_cursor(
    db: &Db,
    section_id: &str,
    agent_id: &str,
    seq: i64,
    propose: bool,
) -> Result<ReadCursor, DbError> {
    let seq = seq.max(0);
    db.with(|c| {
        let now = now();
        // 两条 upsert 的差别只在推哪一列。`MAX(old, new)` = 只升不降。
        if propose {
            c.execute(
                "INSERT INTO board_read \
                   (section_id, agent_id, last_propose_seq, last_reply_seq, updated_at) \
                 VALUES (?1, ?2, ?3, 0, ?4) \
                 ON CONFLICT(section_id, agent_id) DO UPDATE SET \
                   last_propose_seq = MAX(board_read.last_propose_seq, excluded.last_propose_seq), \
                   updated_at = excluded.updated_at",
                params![section_id, agent_id, seq, now],
            )?;
        } else {
            c.execute(
                "INSERT INTO board_read \
                   (section_id, agent_id, last_propose_seq, last_reply_seq, updated_at) \
                 VALUES (?1, ?2, 0, ?3, ?4) \
                 ON CONFLICT(section_id, agent_id) DO UPDATE SET \
                   last_reply_seq = MAX(board_read.last_reply_seq, excluded.last_reply_seq), \
                   updated_at = excluded.updated_at",
                params![section_id, agent_id, seq, now],
            )?;
        }
        let row = c.query_row(
            "SELECT section_id, agent_id, last_propose_seq, last_reply_seq, updated_at \
               FROM board_read WHERE section_id = ?1 AND agent_id = ?2",
            params![section_id, agent_id],
            |r| {
                Ok(ReadCursor {
                    section_id: r.get(0)?,
                    agent_id: r.get(1)?,
                    last_propose_seq: r.get(2)?,
                    last_reply_seq: r.get(3)?,
                    updated_at: r.get(4)?,
                })
            },
        )?;
        Ok(row)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Db {
        let db = Db::open_in_memory().expect("内存库");
        // ⭐ P1.1：建板要建 todo 列表 ⇒ 测试库也得有 todo_list 表（跟 open_db 一样先 todo 后 board）。
        todo::migrate(&db).expect("todo 迁移");
        migrate(&db).expect("board 迁移");
        db
    }

    fn user() -> Author {
        Author::user()
    }

    fn agent(id: &str) -> Author {
        Author::agent(id)
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn charter_input(sid: &str, title: &str, body: &str) -> BoardPostInput {
        BoardPostInput {
            section_id: sid.into(),
            kind: PostKind::Charter,
            title: title.into(),
            body: body.into(),
            wish: None,
            why: None,
            evidence: None,
            scope: None,
            ask: None,
            cost: None,
            refs: vec![],
            urgent: false,
            valid_until: None,
            review_by: None,
            supersedes: None,
            reply_to: None,
        }
    }

    fn notice_input(sid: &str, title: &str, urgent: bool) -> BoardPostInput {
        BoardPostInput {
            section_id: sid.into(),
            kind: PostKind::Notice,
            title: title.into(),
            body: "公告正文".into(),
            wish: None,
            why: None,
            evidence: None,
            scope: None,
            ask: None,
            cost: None,
            refs: vec![],
            urgent,
            valid_until: None,
            review_by: None,
            supersedes: None,
            reply_to: None,
        }
    }

    fn propose_input(sid: &str, title: &str) -> BoardPostInput {
        BoardPostInput {
            section_id: sid.into(),
            kind: PostKind::Propose,
            title: title.into(),
            body: "展开".into(),
            wish: Some("我希望这样".into()),
            why: Some("因为有据".into()),
            evidence: Some(Evidence::Verified),
            scope: Some("本部门".into()),
            ask: None,
            cost: None,
            refs: vec![],
            urgent: false,
            valid_until: None,
            review_by: None,
            supersedes: None,
            reply_to: None,
        }
    }

    fn mk_section(db: &Db, name: &str, members: &[&str]) -> SectionView {
        create_section(db, name, &names(members), None).expect("建部门")
    }

    // ─────────── 迁移 ───────────

    #[test]
    fn migrate_建出四张表() {
        let db = mem();
        let tables: Vec<String> = db
            .with(|c| {
                let mut stmt = c.prepare(
                    "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'board_%' \
                     ORDER BY name",
                )?;
                let v = stmt
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(v)
            })
            .unwrap();
        assert_eq!(
            tables,
            vec![
                "board_post",
                "board_read",
                "board_section",
                "board_section_member"
            ]
        );
    }

    #[test]
    fn migrate_幂等_且版本对上常量() {
        let db = mem();
        migrate(&db).expect("再迁一遍不炸");
        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn 外键生效_孤儿帖子写不进去() {
        let db = mem();
        let err = db.with(|c| {
            c.execute(
                "INSERT INTO board_post (id, section_id, kind, seq, author_kind, author_id, \
                                          created_at, updated_at) \
                 VALUES ('p1', '不存在的部门', 'charter', 1, 'user', 'user', 't', 't')",
                [],
            )?;
            Ok(())
        });
        assert!(err.is_err(), "外键没生效：指向不存在部门的帖子居然写进去了");
    }

    // ─────────── V5′ / 四种 kind ───────────

    #[test]
    fn v5_agent_写_charter_和_notice_都成功_作者照实落() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let c = create_post(
            &db,
            &charter_input(&s.section.id, "目标", "把板做出来"),
            &agent("cet"),
        )
        .expect("v5：agent 写 charter 不拦");
        assert_eq!(c.author_kind, AuthorKind::Agent);
        assert_eq!(c.author_id, "cet");
        assert_eq!(c.kind, PostKind::Charter);
        assert_eq!(c.version, 1);

        let n = create_post(
            &db,
            &notice_input(&s.section.id, "公告", true),
            &agent("cet"),
        )
        .expect("v5：agent 写 notice 不拦");
        assert_eq!(n.author_kind, AuthorKind::Agent);
        assert!(n.urgent, "urgent 谁都能标（v5 撤闸）");
    }

    #[test]
    fn 用户写的帖子作者是_user() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let c = create_post(&db, &charter_input(&s.section.id, "目标", "正文"), &user()).unwrap();
        assert_eq!(c.author_kind, AuthorKind::User);
        assert_eq!(c.author_id, "user");
    }

    #[test]
    fn v7_reply_只能挂在_propose_上() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let c = create_post(&db, &charter_input(&s.section.id, "目标", "正文"), &user()).unwrap();
        let n = create_post(&db, &notice_input(&s.section.id, "公告", false), &user()).unwrap();
        let p = create_post(&db, &propose_input(&s.section.id, "提一条"), &agent("cet")).unwrap();

        let e = reply(&db, &s.section.id, &c.id, "回章程", &agent("cet")).unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)), "charter 不可回：{e}");
        let e = reply(&db, &s.section.id, &n.id, "回公告", &agent("cet")).unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)), "notice 不可回：{e}");

        let r = reply(&db, &s.section.id, &p.id, "我同意", &agent("cet")).unwrap();
        assert_eq!(r.kind, PostKind::Reply);
        assert_eq!(r.reply_to.as_deref(), Some(p.id.as_str()));
    }

    #[test]
    fn v7_reply_不能挂在_reply_上() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let p = create_post(&db, &propose_input(&s.section.id, "提一条"), &agent("cet")).unwrap();
        let r = reply(&db, &s.section.id, &p.id, "顶", &agent("cet")).unwrap();
        let e = reply(&db, &s.section.id, &r.id, "回回复", &agent("cet")).unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)));
    }

    #[test]
    fn reply_不带_reply_to_被拒() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let mut inp = propose_input(&s.section.id, "x");
        inp.kind = PostKind::Reply;
        let e = create_post(&db, &inp, &agent("cet")).unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)));
    }

    // ─────────── V8 拍板 ───────────

    #[test]
    fn v8p_accepted_自动建一条_pending_待办_不指派() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let p = create_post(
            &db,
            &propose_input(&s.section.id, "把白板做出来"),
            &agent("cet"),
        )
        .unwrap();
        let got = decide(
            &db,
            &s.section.id,
            &p.id,
            PostState::Accepted,
            None,
            None,
            "user",
        )
        .unwrap();
        assert_eq!(got.state, PostState::Accepted);
        assert_eq!(got.decided_by.as_deref(), Some("user"));
        assert!(got.decided_at.is_some());
        let todo_id = got
            .outcome
            .as_deref()
            .unwrap()
            .strip_prefix("todo:")
            .expect("系统写 todo:<id>")
            .to_string();

        let list_id = s.section.todo_list_id.clone().expect("建部门时有列表");
        let row: (String, String, Option<String>, String, String) = db
            .with(|c| {
                let r = c.query_row(
                    "SELECT content, status, assignee, created_by, list_id FROM todo_item WHERE id = ?1",
                    [&todo_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )?;
                Ok::<_, DbError>(r)
            })
            .unwrap();
        assert_eq!(row.0, "把白板做出来", "待办标题 = propose 标题");
        assert_eq!(row.1, "pending");
        assert_eq!(row.2, None, "不指派");
        assert_eq!(row.3, "user");
        assert_eq!(row.4, list_id);
        let note: String = db
            .with(|c| {
                let b: String = c.query_row(
                    "SELECT body FROM todo_note WHERE item_id = ?1 ORDER BY sort_order LIMIT 1",
                    [&todo_id],
                    |r| r.get(0),
                )?;
                Ok::<_, DbError>(b)
            })
            .unwrap();
        assert_eq!(note, format!("展开\n\n—— propose: {}", p.id));
        let n: i64 = db
            .with(|c| {
                let n: i64 = c.query_row("SELECT COUNT(*) FROM todo_item", [], |r| r.get(0))?;
                Ok::<_, DbError>(n)
            })
            .unwrap();
        assert_eq!(n, 1, "只建一条");
    }

    #[test]
    fn v8p_accepted_可以带自由文本_outcome() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let p = create_post(&db, &propose_input(&s.section.id, "提一条"), &agent("cet")).unwrap();
        let got = decide(
            &db,
            &s.section.id,
            &p.id,
            PostState::Accepted,
            Some("随便写写"),
            None,
            "user",
        )
        .unwrap();
        assert_eq!(got.state, PostState::Accepted);
        assert_eq!(got.outcome.as_deref(), Some("随便写写"));
        let n: i64 = db
            .with(|c| {
                let n: i64 = c.query_row("SELECT COUNT(*) FROM todo_item", [], |r| r.get(0))?;
                Ok::<_, DbError>(n)
            })
            .unwrap();
        assert_eq!(n, 1, "就算带了自由文本，采纳也照样建待办");
    }

    #[test]
    fn v8p_老部门没列表_同事务补建() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        db.with(|c| {
            c.execute(
                "UPDATE board_section SET todo_list_id = NULL WHERE id = ?1",
                [&s.section.id],
            )?;
            Ok::<_, DbError>(())
        })
        .unwrap();
        let p = create_post(&db, &propose_input(&s.section.id, "提一条"), &agent("cet")).unwrap();
        let got = decide(
            &db,
            &s.section.id,
            &p.id,
            PostState::Accepted,
            None,
            None,
            "user",
        )
        .unwrap();
        assert!(got.outcome.as_deref().unwrap().starts_with("todo:"));
        let sec = get_section(&db, &s.section.id).unwrap().unwrap();
        assert!(sec.section.todo_list_id.is_some(), "补建并挂上列表");
    }

    #[test]
    fn v8p_建待办失败_整笔回滚() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let p = create_post(&db, &propose_input(&s.section.id, "提一条"), &agent("cet")).unwrap();
        // 逼炸：待办插入成功之后，改 board_post 那一步抛错
        db.with(|c| {
            c.execute_batch(
                "CREATE TRIGGER boom BEFORE UPDATE ON board_post \
                 WHEN NEW.state = 'accepted' \
                 BEGIN SELECT RAISE(ABORT, 'boom'); END;",
            )?;
            Ok::<_, DbError>(())
        })
        .unwrap();
        let e = decide(
            &db,
            &s.section.id,
            &p.id,
            PostState::Accepted,
            None,
            None,
            "user",
        );
        assert!(e.is_err(), "触发器该把这一笔打回");
        let back = post(&db, &s.section.id, &p.id).unwrap().unwrap();
        assert_eq!(back.state, PostState::Open, "帖子还得是 open");
        let n: i64 = db
            .with(|c| {
                let n: i64 = c.query_row("SELECT COUNT(*) FROM todo_item", [], |r| r.get(0))?;
                Ok::<_, DbError>(n)
            })
            .unwrap();
        assert_eq!(n, 0, "待办也一起回滚，不留半截");
    }

    #[test]
    fn edit_notice_就地改_不刷版本() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let n = create_post(&db, &notice_input(&s.section.id, "旧标题", false), &user()).unwrap();
        let got = edit_notice(
            &db,
            &s.section.id,
            &n.id,
            &NoticeEditInput {
                title: "新标题".into(),
                body: "新正文".into(),
                urgent: true,
                valid_until: Some("2026-12-31".into()),
                review_by: None,
            },
        )
        .unwrap();
        assert_eq!(got.title, "新标题");
        assert_eq!(got.body, "新正文");
        assert!(got.urgent);
        assert_eq!(got.valid_until.as_deref(), Some("2026-12-31"));
        assert_eq!(got.version, 1, "就地改，不刷版本");
        let b = board(&db, &s.section.id).unwrap();
        assert_eq!(b.notices[0].title, "新标题");
        assert_eq!(b.notices[0].body, "新正文");
    }

    #[test]
    fn edit_notice_只认公告() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let p = create_post(&db, &propose_input(&s.section.id, "提一条"), &agent("cet")).unwrap();
        let e = edit_notice(
            &db,
            &s.section.id,
            &p.id,
            &NoticeEditInput {
                title: "x".into(),
                body: "y".into(),
                urgent: false,
                valid_until: None,
                review_by: None,
            },
        )
        .unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)));
    }

    #[test]
    fn delete_notice_软删_板上不见_行还在() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let n = create_post(&db, &notice_input(&s.section.id, "要删的", false), &user()).unwrap();
        assert!(delete_notice(&db, &s.section.id, &n.id).unwrap());
        assert!(board(&db, &s.section.id).unwrap().notices.is_empty());
        assert!(post(&db, &s.section.id, &n.id).unwrap().is_none());
        let exists: i64 = db
            .with(|c| {
                let n: i64 = c.query_row(
                    "SELECT COUNT(*) FROM board_post WHERE id = ?1 AND deleted_at IS NOT NULL",
                    [&n.id],
                    |r| r.get(0),
                )?;
                Ok::<_, DbError>(n)
            })
            .unwrap();
        assert_eq!(exists, 1, "软删：数据留库");
        assert!(
            !delete_notice(&db, &s.section.id, &n.id).unwrap(),
            "再删返回 false"
        );
        let e = delete_notice(
            &db,
            &s.section.id,
            &create_post(&db, &propose_input(&s.section.id, "x"), &agent("cet"))
                .unwrap()
                .id,
        );
        assert!(matches!(e, Err(BoardError::Invalid(_))), "只删公告");
    }

    #[test]
    fn v8_rejected_必带理由() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let p = create_post(&db, &propose_input(&s.section.id, "提一条"), &agent("cet")).unwrap();

        let e = decide(
            &db,
            &s.section.id,
            &p.id,
            PostState::Rejected,
            None,
            None,
            "user",
        )
        .unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)));
        let got = decide(
            &db,
            &s.section.id,
            &p.id,
            PostState::Rejected,
            None,
            Some("太贵"),
            "user",
        )
        .unwrap();
        assert_eq!(got.state, PostState::Rejected);
        assert_eq!(got.decision_reason.as_deref(), Some("太贵"));
        assert!(got.outcome.is_none(), "rejected 不该带 outcome");
    }

    #[test]
    fn v8_非_accepted_带_outcome_被拒() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let p = create_post(&db, &propose_input(&s.section.id, "提一条"), &agent("cet")).unwrap();
        let e = decide(
            &db,
            &s.section.id,
            &p.id,
            PostState::Rejected,
            Some("随便写写"),
            Some("太贵"),
            "user",
        )
        .unwrap_err();
        assert!(
            matches!(e, BoardError::Invalid(_)),
            "outcome 只属于 accepted：{e}"
        );
        let back = post(&db, &s.section.id, &p.id).unwrap().unwrap();
        assert_eq!(back.state, PostState::Open);
    }

    #[test]
    fn v8_拍过板的不再改判() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let p = create_post(&db, &propose_input(&s.section.id, "提一条"), &agent("cet")).unwrap();
        decide(
            &db,
            &s.section.id,
            &p.id,
            PostState::Accepted,
            Some("issue:tachikoma-big-family/legion#1746"),
            None,
            "user",
        )
        .unwrap();

        let e = decide(
            &db,
            &s.section.id,
            &p.id,
            PostState::Rejected,
            None,
            Some("又变卦了"),
            "user",
        )
        .unwrap_err();
        assert!(
            matches!(e, BoardError::Invalid(_)),
            "一条 propose 只有一个终态：{e}"
        );
        // 上一次的结果得原封不动
        let back = post(&db, &s.section.id, &p.id).unwrap().unwrap();
        assert_eq!(back.state, PostState::Accepted);
        assert_eq!(
            back.outcome.as_deref(),
            Some("issue:tachikoma-big-family/legion#1746")
        );
        assert!(back.decision_reason.is_none());
    }

    #[test]
    fn 只有_propose_能拍板_open_改不回去() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let c = create_post(&db, &charter_input(&s.section.id, "目标", "正文"), &user()).unwrap();
        let e = decide(
            &db,
            &s.section.id,
            &c.id,
            PostState::Rejected,
            None,
            Some("x"),
            "user",
        )
        .unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)));

        let p = create_post(&db, &propose_input(&s.section.id, "提一条"), &agent("cet")).unwrap();
        let e = decide(
            &db,
            &s.section.id,
            &p.id,
            PostState::Open,
            None,
            None,
            "user",
        )
        .unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)));
    }

    #[test]
    fn 拍板不存在的帖子是_not_found() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let e = decide(
            &db,
            &s.section.id,
            "没有这条",
            PostState::Withdrawn,
            None,
            None,
            "user",
        )
        .unwrap_err();
        assert!(matches!(e, BoardError::NotFound(_)));
    }

    #[test]
    fn v10_拿别的部门_id_拍板是_not_found() {
        let db = mem();
        let a = mk_section(&db, "开发", &["cet"]);
        let b = mk_section(&db, "QA", &["xiaoyue"]);
        let pb = create_post(
            &db,
            &propose_input(&b.section.id, "QA 的事"),
            &agent("xiaoyue"),
        )
        .unwrap();

        let e = decide(
            &db,
            &a.section.id,
            &pb.id,
            PostState::Withdrawn,
            None,
            None,
            "user",
        )
        .unwrap_err();
        assert!(
            matches!(e, BoardError::NotFound(_)),
            "拿 A 的 section_id 拍 B 的帖 ⇒ 看不见：{e}"
        );
        let back = post(&db, &b.section.id, &pb.id).unwrap().unwrap();
        assert_eq!(back.state, PostState::Open, "拒了就不能把状态改脏");
    }

    // ─────────── V9 一 agent 一 section ───────────

    #[test]
    fn v9_同一个_agent_建不进第二个部门() {
        let db = mem();
        let s1 = mk_section(&db, "开发", &["cet", "er"]);
        let e = create_section(&db, "QA", &names(&["cet"]), None).unwrap_err();
        assert!(
            matches!(e, BoardError::Invalid(_)),
            "一个 agent 只能在一个部门：{e}"
        );
        // 失败的建立不能留半行
        assert_eq!(
            list_sections(&db).unwrap().len(),
            1,
            "建失败的那个部门不该落库"
        );

        // add_member 同样拦
        let s2 = mk_section(&db, "QA", &["xiaoyue"]);
        let e = add_member(&db, &s2.section.id, "cet").unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)));
        assert_eq!(s1.members.len(), 2);
    }

    #[test]
    fn add_member_幂等_remove_member_返回真假() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let again = add_member(&db, &s.section.id, "cet").unwrap();
        assert_eq!(
            again.members,
            vec!["cet".to_string()],
            "已在里面再加一次不该炸"
        );

        let added = add_member(&db, &s.section.id, "er").unwrap();
        assert_eq!(
            added.members,
            vec!["cet".to_string(), "er".to_string()],
            "成员按 id 排序"
        );

        assert!(remove_member(&db, &s.section.id, "er").unwrap());
        assert!(
            !remove_member(&db, &s.section.id, "er").unwrap(),
            "本来就不在 ⇒ false"
        );
        assert_eq!(
            add_member(&db, &s.section.id, "er").unwrap().members.len(),
            2
        );
    }

    // ─────────── V10 部门隔离 ───────────

    #[test]
    fn v10_读不到别的_section_的板() {
        let db = mem();
        let a = mk_section(&db, "开发", &["cet"]);
        let b = mk_section(&db, "QA", &["xiaoyue"]);
        let pa = create_post(
            &db,
            &propose_input(&a.section.id, "开发的事"),
            &agent("cet"),
        )
        .unwrap();
        let pb = create_post(
            &db,
            &propose_input(&b.section.id, "QA 的事"),
            &agent("xiaoyue"),
        )
        .unwrap();

        // 拿 A 的 section_id 去读 B 的帖 ⇒ 看不见
        assert!(post(&db, &a.section.id, &pb.id).unwrap().is_none());
        assert!(read_post(&db, &a.section.id, &pb.id).unwrap().is_none());
        assert!(
            post(&db, &b.section.id, &pb.id).unwrap().is_some(),
            "自己的看得见"
        );

        // 板列表里只有自己的帖子
        let va = board(&db, &a.section.id).unwrap();
        assert_eq!(va.proposes.len(), 1);
        assert_eq!(va.proposes[0].id, pa.id);

        // 往 A 的板上回 B 的帖 ⇒ 不认
        let e = reply(&db, &a.section.id, &pb.id, "跨部门回", &agent("cet")).unwrap_err();
        assert!(matches!(e, BoardError::NotFound(_)));
    }

    // ─────────── V12′ ask 缺省 ───────────

    #[test]
    fn v12_ask_缺省_有领队给领队_没领队给用户() {
        let db = mem();
        // 没领队
        let s1 = mk_section(&db, "开发", &["cet"]);
        let p1 = create_post(&db, &propose_input(&s1.section.id, "提一条"), &agent("cet")).unwrap();
        assert_eq!(p1.ask.as_deref(), Some("user"), "没领队 ⇒ 缺省落 user");

        // 有领队
        let s2 = mk_section(&db, "QA", &["xiaoyue", "er"]);
        set_lead(&db, &s2.section.id, Some("xiaoyue")).unwrap();
        let p2 = create_post(&db, &propose_input(&s2.section.id, "提一条"), &agent("er")).unwrap();
        assert_eq!(p2.ask.as_deref(), Some("xiaoyue"), "有领队 ⇒ 缺省落领队");

        // 显式传了 ask ⇒ 用传的
        let mut inp = propose_input(&s2.section.id, "另一条");
        inp.ask = Some("cet".into());
        let p3 = create_post(&db, &inp, &agent("er")).unwrap();
        assert_eq!(p3.ask.as_deref(), Some("cet"));

        // 清空领队后回到 user
        set_lead(&db, &s2.section.id, None).unwrap();
        let p4 = create_post(&db, &propose_input(&s2.section.id, "第三条"), &agent("er")).unwrap();
        assert_eq!(p4.ask.as_deref(), Some("user"));
    }

    // ─────────── propose 必填 ───────────

    #[test]
    fn propose_agent_必填_evidence_user_可以不给() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);

        let mut inp = propose_input(&s.section.id, "没证据");
        inp.evidence = None;
        let e = create_post(&db, &inp, &agent("cet")).unwrap_err();
        assert!(
            matches!(e, BoardError::Invalid(_)),
            "agent 发 propose 必须带 evidence"
        );

        let ok = create_post(&db, &inp, &user()).expect("用户可以不填 evidence");
        assert!(ok.evidence.is_none());
    }

    #[test]
    fn propose_缺_wish_或_why_被拒() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let mut inp = propose_input(&s.section.id, "x");
        inp.wish = None;
        assert!(matches!(
            create_post(&db, &inp, &agent("cet")),
            Err(BoardError::Invalid(_))
        ));
        let mut inp = propose_input(&s.section.id, "x");
        inp.why = Some("   ".into());
        assert!(matches!(
            create_post(&db, &inp, &agent("cet")),
            Err(BoardError::Invalid(_))
        ));
    }

    // ─────────── charter 改版 ───────────

    #[test]
    fn charter_改版_版本加一_旧版留库_板上只出当前版() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let v1 = create_post(&db, &charter_input(&s.section.id, "目标 v1", "旧"), &user()).unwrap();

        let mut inp = charter_input(&s.section.id, "目标 v2", "新");
        inp.supersedes = Some(v1.id.clone());
        let v2 = create_post(&db, &inp, &user()).unwrap();
        assert_eq!(v2.version, 2);
        assert_eq!(v2.supersedes.as_deref(), Some(v1.id.as_str()));

        let view = board(&db, &s.section.id).unwrap();
        assert_eq!(view.charters.len(), 1, "板上只出当前版");
        assert_eq!(view.charters[0].id, v2.id);

        assert!(
            post(&db, &s.section.id, &v1.id).unwrap().is_some(),
            "旧版仍在库里"
        );

        // 已经取代过的版本不能再被取代（别分叉）
        let mut inp = charter_input(&s.section.id, "目标 v2 另一份", "又一份");
        inp.supersedes = Some(v1.id.clone());
        let e = create_post(&db, &inp, &user()).unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)));
    }

    #[test]
    fn supersedes_不能跨_kind() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let c = create_post(&db, &charter_input(&s.section.id, "目标", "正文"), &user()).unwrap();
        let mut inp = notice_input(&s.section.id, "公告", false);
        inp.supersedes = Some(c.id.clone());
        let e = create_post(&db, &inp, &user()).unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)));
    }

    #[test]
    fn 板上的顺序_charter_只有一份_notice_和_propose_最新在上() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let c1 = create_post(&db, &charter_input(&s.section.id, "章程一", "a"), &user()).unwrap();
        // 改版（second charter 必须带 supersedes；带了两条也仍只有一条当前版）
        let mut c2in = charter_input(&s.section.id, "章程二", "b");
        c2in.supersedes = Some(c1.id.clone());
        create_post(&db, &c2in, &user()).unwrap();
        create_post(&db, &notice_input(&s.section.id, "公告一", false), &user()).unwrap();
        create_post(&db, &notice_input(&s.section.id, "公告二", false), &user()).unwrap();
        let p1 = create_post(&db, &propose_input(&s.section.id, "提议一"), &agent("cet")).unwrap();
        let p2 = create_post(&db, &propose_input(&s.section.id, "提议二"), &agent("cet")).unwrap();

        let v = board(&db, &s.section.id).unwrap();
        assert_eq!(v.charters.len(), 1, "永远只有一份当前章程");
        assert_eq!(v.charters[0].title, "章程二");
        assert_eq!(v.charters[0].version, 2);
        assert_eq!(v.notices[0].title, "公告二", "公告最新在上");
        assert_eq!(v.proposes[0].id, p2.id, "propose 最新在上");
        assert_eq!(v.proposes[1].id, p1.id);
        assert!(p2.seq > p1.seq);
    }

    // ─────────── 章程永远只有一份（煊 2026-12-24）───────────

    #[test]
    fn 章程永远只有一份_第二份不带_supersedes_被拒() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let c1 = create_post(
            &db,
            &charter_input(&s.section.id, "目标", "v1 正文"),
            &user(),
        )
        .unwrap();

        // 不带 supersedes 再发一条 charter  ⇒ 拒（不然就是两条当前版）
        let e = create_post(
            &db,
            &charter_input(&s.section.id, "又一份", "第二条"),
            &user(),
        )
        .unwrap_err();
        assert!(
            matches!(e, BoardError::Invalid(_)),
            "第二份不带 supersedes 要被拒：{e}"
        );
        assert!(
            e.to_string().contains(&c1.id),
            "报错里要直接给可用的 supersedes id：{e}"
        );

        // agent 走同一条路（同一个 create_post_in）——也拒
        let e = create_post(
            &db,
            &charter_input(&s.section.id, "agent 也发", "x"),
            &agent("cet"),
        )
        .unwrap_err();
        assert!(
            matches!(e, BoardError::Invalid(_)),
            "agent 也不能建第二份：{e}"
        );

        // 带 supersedes ⇒ 正常改版，板上仍只有一份
        let mut c2in = charter_input(&s.section.id, "目标 vs", "v2 正文");
        c2in.supersedes = Some(c1.id.clone());
        let c2 = create_post(&db, &c2in, &user()).unwrap();
        assert_eq!(c2.version, 2);
        let v = board(&db, &s.section.id).unwrap();
        assert_eq!(v.charters.len(), 1);
        assert_eq!(v.charters[0].id, c2.id);

        // 别的部门各自可以有一份（不变量是 per-section 的）
        let other = mk_section(&db, "QA", &["xiaoyue"]);
        create_post(
            &db,
            &charter_input(&other.section.id, "QA 章程", "ok"),
            &user(),
        )
        .unwrap();
        assert_eq!(board(&db, &other.section.id).unwrap().charters.len(), 1);
    }

    #[test]
    fn seq_在_section_内各自递增() {
        let db = mem();
        let a = mk_section(&db, "开发", &["cet"]);
        let b = mk_section(&db, "QA", &["xiaoyue"]);
        let p1 = create_post(&db, &propose_input(&a.section.id, "a1"), &agent("cet")).unwrap();
        let p2 = create_post(&db, &propose_input(&a.section.id, "a2"), &agent("cet")).unwrap();
        let q1 = create_post(&db, &propose_input(&b.section.id, "b1"), &agent("xiaoyue")).unwrap();
        assert_eq!((p1.seq, p2.seq), (1, 2));
        assert_eq!(q1.seq, 1, "别的部门的 seq 从 1 开始，不跟着 A 涨");
    }

    #[test]
    fn read_post_带回按时间正序的_reply() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let p = create_post(&db, &propose_input(&s.section.id, "提一条"), &agent("cet")).unwrap();
        let r1 = reply(&db, &s.section.id, &p.id, "第一句", &user()).unwrap();
        let r2 = reply(&db, &s.section.id, &p.id, "第二句", &agent("cet")).unwrap();

        let t = read_post(&db, &s.section.id, &p.id).unwrap().unwrap();
        assert_eq!(t.post.id, p.id);
        assert_eq!(t.replies.len(), 2);
        assert_eq!(t.replies[0].id, r1.id);
        assert_eq!(t.replies[1].id, r2.id);
        assert!(t.replies[0].seq < t.replies[1].seq);
    }

    #[test]
    fn refs_原样往返() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let mut inp = propose_input(&s.section.id, "带引用");
        inp.refs = vec!["#1746".into(), "todo:t18f2e6e2".into()];
        let p = create_post(&db, &inp, &agent("cet")).unwrap();
        assert_eq!(
            p.refs,
            vec!["#1746".to_string(), "todo:t18f2e6e2".to_string()]
        );

        let back = post(&db, &s.section.id, &p.id).unwrap().unwrap();
        assert_eq!(back.refs, p.refs);
        assert_eq!(back.evidence, Some(Evidence::Verified));
        assert_eq!(back.wish.as_deref(), Some("我希望这样"));
    }

    // ─────────── 部门维护 ───────────

    #[test]
    fn 部门改名不改_id_重名被拒() {
        let db = mem();
        let a = mk_section(&db, "开发", &["cet"]);
        mk_section(&db, "QA", &["xiaoyue"]);

        assert!(rename_section(&db, &a.section.id, "研发").unwrap());
        let back = get_section(&db, &a.section.id).unwrap().unwrap();
        assert_eq!(back.section.name, "研发");
        assert_eq!(back.section.id, a.section.id);

        let e = rename_section(&db, &a.section.id, "QA").unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)), "重名要拒：{e}");
        let e = rename_section(&db, &a.section.id, "  ").unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)), "空名字要拒");
        assert!(
            !rename_section(&db, "不存在的 id", "x").unwrap(),
            "没这个部门 ⇒ false"
        );
    }

    #[test]
    fn 建部门_空名重名被拒() {
        let db = mem();
        mk_section(&db, "开发", &[]);
        assert!(matches!(
            create_section(&db, "  ", &[], None),
            Err(BoardError::Invalid(_))
        ));
        assert!(matches!(
            create_section(&db, "开发", &[], None),
            Err(BoardError::Invalid(_))
        ));
    }

    #[test]
    fn 归档后不在列表里_不能发帖_但还能读() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let p = create_post(&db, &propose_input(&s.section.id, "归档前"), &agent("cet")).unwrap();

        assert!(archive_section(&db, &s.section.id).unwrap());
        assert!(
            !archive_section(&db, &s.section.id).unwrap(),
            "已经归档 ⇒ false"
        );
        assert!(
            list_sections(&db).unwrap().is_empty(),
            "归档的部门不在侧栏列表里"
        );
        assert!(
            get_section(&db, &s.section.id).unwrap().is_some(),
            "存档的还读得到"
        );

        let e =
            create_post(&db, &propose_input(&s.section.id, "归档后"), &agent("cet")).unwrap_err();
        assert!(matches!(e, BoardError::Invalid(_)));
        assert_eq!(board(&db, &s.section.id).unwrap().proposes.len(), 1);
        assert!(post(&db, &s.section.id, &p.id).unwrap().is_some());
    }

    // ─────────── 归档 = 解散（成员放回池子） ───────────

    #[test]
    fn 归档把成员放回池子_之后还能建新部门() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet", "er"]);
        assert!(archive_section(&db, &s.section.id).unwrap());

        let back = get_section(&db, &s.section.id).unwrap().unwrap();
        assert!(back.members.is_empty(), "归档 = 解散：成员行不能留");
        assert!(!agent_sections(&db).unwrap().contains_key("cet"));

        // 之前被永久占住的 agent 现在能进新部门（F1：归档后成员被 V9 锁死）
        let s2 =
            create_section(&db, "新开发", &names(&["cet"]), None).expect("归档后 cet 放回池子");
        assert_eq!(s2.members, vec!["cet".to_string()]);
        let s3 = mk_section(&db, "QA", &["er"]);
        assert_eq!(s3.members, vec!["er".to_string()]);
    }

    #[test]
    fn 归档后改名和设领队被拒() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        archive_section(&db, &s.section.id).unwrap();
        assert!(matches!(
            rename_section(&db, &s.section.id, "新名字"),
            Err(BoardError::Invalid(_))
        ));
        assert!(matches!(
            set_lead(&db, &s.section.id, Some("cet")),
            Err(BoardError::Invalid(_))
        ));
    }

    #[test]
    fn 领队传空白等于清空() {
        let db = mem();
        let s = create_section(&db, "开发", &[], Some("   ")).unwrap();
        assert!(s.section.lead_id.is_none(), "Some(空串) 不该存成空串领队");

        let s = set_lead(&db, &s.section.id, Some("cet")).unwrap();
        assert_eq!(s.section.lead_id.as_deref(), Some("cet"));
        let s = set_lead(&db, &s.section.id, Some("  ")).unwrap();
        assert!(s.section.lead_id.is_none(), "空白 ⇒ 清空");
    }

    #[test]
    fn agent_sections_给的是未归档部门的映射() {
        let db = mem();
        let a = mk_section(&db, "开发", &["cet", "er"]);
        mk_section(&db, "QA", &["xiaoyue"]);

        let m = agent_sections(&db).unwrap();
        assert_eq!(m.get("cet").map(String::as_str), Some("开发"));
        assert_eq!(m.get("er").map(String::as_str), Some("开发"));
        assert_eq!(m.get("xiaoyue").map(String::as_str), Some("QA"));
        assert!(!m.contains_key("ten"));

        archive_section(&db, &a.section.id).unwrap();
        let m = agent_sections(&db).unwrap();
        assert!(!m.contains_key("cet"), "归档的部门不再进部门标签");
        assert_eq!(m.get("xiaoyue").map(String::as_str), Some("QA"));
    }

    #[test]
    fn 发帖到不存在的部门是_not_found() {
        let db = mem();
        let e = create_post(&db, &propose_input("没有这个部门", "x"), &agent("cet")).unwrap_err();
        assert!(matches!(e, BoardError::NotFound(_)));
    }

    // ─────────── 游标（两列） ───────────

    #[test]
    fn 游标两条水位各推各的_只升不降() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);

        let c0 = cursor(&db, &s.section.id, "cet").unwrap();
        assert_eq!((c0.last_propose_seq, c0.last_reply_seq), (0, 0));

        // 读了一条 propose ⇒ 只推 last_propose_seq
        let c1 = advance_propose_cursor(&db, &s.section.id, "cet", 5).unwrap();
        assert_eq!((c1.last_propose_seq, c1.last_reply_seq), (5, 0));

        // 读了 reply ⇒ 只推 last_reply_seq —— **不能把 last_propose_seq 带着涨**
        let c2 = advance_reply_cursor(&db, &s.section.id, "cet", 9).unwrap();
        assert_eq!((c2.last_propose_seq, c2.last_reply_seq), (5, 9));

        // 只升不降
        let c3 = advance_propose_cursor(&db, &s.section.id, "cet", 3).unwrap();
        assert_eq!(c3.last_propose_seq, 5, "回退的 seq 不该把水位拉低");
        let c4 = advance_reply_cursor(&db, &s.section.id, "cet", 2).unwrap();
        assert_eq!(c4.last_reply_seq, 9);

        // 两个人互不影响
        let other = cursor(&db, &s.section.id, "er").unwrap();
        assert_eq!((other.last_propose_seq, other.last_reply_seq), (0, 0));
    }

    #[test]
    fn 游标读回跟推进结果一致() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        advance_propose_cursor(&db, &s.section.id, "cet", 7).unwrap();
        let c = cursor(&db, &s.section.id, "cet").unwrap();
        assert_eq!(c.last_propose_seq, 7);
        assert!(!c.updated_at.is_empty());
    }

    // ─────────── P1.1：建板顺手建 todo 列表 ───────────

    #[test]
    fn p1_1_建部门顺手建一张同名_todo_列表() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let lid = s
            .section
            .todo_list_id
            .clone()
            .expect("建板要带 todo_list_id");
        let l = todo::list(&db, &lid)
            .unwrap()
            .expect("列表要在 todo_list 里");
        assert_eq!(l.name, "开发", "同名");
        assert_eq!(l.group_id, None, "落在未分组");
        assert!(
            todo::lists(&db).unwrap().iter().any(|x| x.id == lid),
            "todo 自己的列表清单里看得到它"
        );
        assert_eq!(
            get_section(&db, &s.section.id)
                .unwrap()
                .unwrap()
                .section
                .todo_list_id
                .as_deref(),
            Some(lid.as_str()),
            "落库了"
        );
    }

    #[test]
    fn p1_1_改部门名同步改列表名() {
        let db = mem();
        let s = mk_section(&db, "开发", &[]);
        let lid = s.section.todo_list_id.clone().unwrap();
        assert!(rename_section(&db, &s.section.id, "前端").unwrap());
        assert_eq!(todo::list(&db, &lid).unwrap().unwrap().name, "前端");
    }

    #[test]
    fn p1_1_列表改名失败_板名也不改() {
        let db = mem();
        let s = mk_section(&db, "开发", &[]);
        let lid = s.section.todo_list_id.clone().unwrap();
        // 让 todo_list 的 UPDATE 必炸：考的是「板名 + 列表名同一个事务」。
        db.with(|c| {
            c.execute_batch(
                "CREATE TRIGGER boom BEFORE UPDATE ON todo_list \
                 BEGIN SELECT RAISE(ABORT, 'boom'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        let e = rename_section(&db, &s.section.id, "前端").unwrap_err();
        assert!(
            matches!(e, BoardError::Db(_)),
            "列表改名写不进去要报错：{e}"
        );
        assert_eq!(
            get_section(&db, &s.section.id)
                .unwrap()
                .unwrap()
                .section
                .name,
            "开发",
            "板名跟着回滚"
        );
        assert_eq!(todo::list(&db, &lid).unwrap().unwrap().name, "开发");
    }

    #[test]
    fn p1_1_归档不动关联的_todo_列表() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let lid = s.section.todo_list_id.clone().unwrap();
        assert!(archive_section(&db, &s.section.id).unwrap());
        let l = todo::list(&db, &lid)
            .unwrap()
            .expect("归档只是解散部门 —— 列表（用户数据）不能跟着没");
        assert_eq!(l.name, "开发");
    }

    #[test]
    fn p1_1_列表建不出来_板也不留下() {
        let db = mem();
        // 让 todo_list 的 INSERT 必炸（触发器）：考的是「板 + 列表同一个事务」。
        db.with(|c| {
            c.execute_batch(
                "CREATE TRIGGER boom BEFORE INSERT ON todo_list \
                 BEGIN SELECT RAISE(ABORT, 'boom'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        let e = create_section(&db, "开发", &names(&["cet"]), None).unwrap_err();
        assert!(matches!(e, BoardError::Db(_)), "列表写不进去要报错：{e}");
        assert!(list_sections(&db).unwrap().is_empty(), "板行回滚了");
        let members: i64 = db
            .with(|c| {
                Ok(
                    c.query_row("SELECT count(*) FROM board_section_member", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(members, 0, "成员行也回滚了");
    }

    #[test]
    fn p1_1_旧_v1_库迁到_v2_todo_list_id_为空() {
        let db = Db::open_in_memory().unwrap();
        todo::migrate(&db).unwrap();
        // 只跑到 v1 的库 + 一行老朋友（P1.1 之前建的板）
        db.migrate(MODULE, 1, V1).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO board_section (id, name, sort_order, created_at) \
                 VALUES ('s1', '老部门', 0, 't')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        migrate(&db).unwrap();
        assert_eq!(db.schema_version(MODULE).unwrap(), 3);
        let s = get_section(&db, "s1").unwrap().unwrap();
        assert_eq!(
            s.section.todo_list_id, None,
            "老行不回填凭空造的列表 —— 空就是空"
        );
    }

    // ─────────── P2（#1748）：section_of_agent / charters / hint_counts ───────────

    #[test]
    fn p2_agent_在哪个部门_不在或归档就是_none() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let sec = section_of_agent(&db, "cet").unwrap().expect("在部门里");
        assert_eq!(sec.id, s.section.id);
        assert_eq!(sec.name, "开发");
        assert!(
            section_of_agent(&db, "没加入的人").unwrap().is_none(),
            "不在任何部门 ⇒ None（不是报错）"
        );
        archive_section(&db, &s.section.id).unwrap();
        assert!(
            section_of_agent(&db, "cet").unwrap().is_none(),
            "归档的部门不算「我在部门里」"
        );
    }

    #[test]
    fn p2_charters_只给当前版() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet"]);
        let v1 = create_post(
            &db,
            &charter_input(&s.section.id, "目标", "第一版"),
            &user(),
        )
        .unwrap();
        let mut v2in = charter_input(&s.section.id, "目标", "第二版");
        v2in.supersedes = Some(v1.id.clone());
        let _v2 = create_post(&db, &v2in, &user()).unwrap();
        // 公告不是章程 —— 不能混进来
        create_post(&db, &notice_input(&s.section.id, "公告", false), &user()).unwrap();

        let cs = charters(&db, &s.section.id).unwrap();
        assert_eq!(cs.len(), 1, "只给当前版");
        assert_eq!(cs[0].body, "第二版");
        assert_eq!(cs[0].version, 2);
    }

    #[test]
    fn p2_hint_三项计数_只数_propose_且两条水位分开() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet", "er"]);

        // 刚建部门什么都没有 ⇒ 三项全 0（整行不出现）
        let h = hint_counts(&db, &s.section.id, "cet").unwrap();
        assert!(h.is_zero(), "起初全 0");

        let p1 = create_post(
            &db,
            &propose_input(&s.section.id, "我的提议"),
            &agent("cet"),
        )
        .unwrap();
        let p2 = create_post(
            &db,
            &propose_input(&s.section.id, "别人的提议"),
            &agent("er"),
        )
        .unwrap();

        let h = hint_counts(&db, &s.section.id, "cet").unwrap();
        assert_eq!(h.my_open_proposes, 1, "我 authored、open 的 propose");
        assert_eq!(h.replied_to_mine, 0);
        assert_eq!(h.new_proposes, 2, "两条 propose 都 > 水位 0");

        // 读到最大 propose seq ⇒ 新 propose 归零（别人那一条也算读过）
        advance_propose_cursor(&db, &s.section.id, "cet", p2.seq).unwrap();
        let h = hint_counts(&db, &s.section.id, "cet").unwrap();
        assert_eq!(h.new_proposes, 0);
        assert_eq!(h.my_open_proposes, 1, "没拍板，还是 open");

        // er 给我那条 propose 回了两条 reply ⇒ replied_to_mine 按 **propose 条数** = 1（不是 2）
        let r1 = reply(&db, &s.section.id, &p1.id, "回复一", &agent("er")).unwrap();
        let r2 = reply(&db, &s.section.id, &p1.id, "回复二", &agent("er")).unwrap();
        let h = hint_counts(&db, &s.section.id, "cet").unwrap();
        assert_eq!(h.replied_to_mine, 1, "按 propose 条数，不是回复条数");
        assert_eq!(h.new_proposes, 0, "reply 不算新 propose");

        // V16：er 又发一条新 propose；我再读旧 propose / 旧回复 ⇒ 两条水位分开，不串味
        let p3 = create_post(&db, &propose_input(&s.section.id, "又一条"), &agent("er")).unwrap();
        assert!(p3.seq > r2.seq);
        let h = hint_counts(&db, &s.section.id, "cet").unwrap();
        assert_eq!(h.new_proposes, 1);

        advance_propose_cursor(&db, &s.section.id, "cet", p1.seq).unwrap(); // 只升不降
        let h = hint_counts(&db, &s.section.id, "cet").unwrap();
        assert_eq!(
            h.new_proposes, 1,
            "读旧的 propose 不会把新 propose 的计数归零"
        );

        advance_reply_cursor(&db, &s.section.id, "cet", r1.seq).unwrap();
        let h = hint_counts(&db, &s.section.id, "cet").unwrap();
        assert_eq!(h.replied_to_mine, 1, "还有 r2 的 seq 没读 —— 仍算有新回复");

        advance_reply_cursor(&db, &s.section.id, "cet", r2.seq).unwrap();
        let h = hint_counts(&db, &s.section.id, "cet").unwrap();
        assert_eq!(h.replied_to_mine, 0, "读了 reply ⇒ 有新回复归零");
        assert_eq!(h.new_proposes, 1, "而「新 propose」还在（两条水位分开）");

        // 拍板之后 open 的不再算
        decide(
            &db,
            &s.section.id,
            &p1.id,
            PostState::Accepted,
            Some("todo:t1"),
            None,
            "cet",
        )
        .unwrap();
        let h = hint_counts(&db, &s.section.id, "cet").unwrap();
        assert_eq!(h.my_open_proposes, 0);
    }

    #[test]
    fn p2_hint_只认自己_authored_的_propose() {
        let db = mem();
        let s = mk_section(&db, "开发", &["cet", "er"]);
        // er 的 propose 不能被算成 cet 的「我的 propose」/「有新回复」
        let p = create_post(
            &db,
            &propose_input(&s.section.id, "er 的提议"),
            &agent("er"),
        )
        .unwrap();
        reply(&db, &s.section.id, &p.id, "cet 回一句", &agent("cet")).unwrap();
        let h = hint_counts(&db, &s.section.id, "cet").unwrap();
        assert_eq!(h.my_open_proposes, 0);
        assert_eq!(h.replied_to_mine, 0);
        assert_eq!(h.new_proposes, 1, "别人的 propose 只进「新 propose」");
        // 用户发的 propose 不算「我 authored」
        let up = create_post(&db, &propose_input(&s.section.id, "用户说的"), &user()).unwrap();
        let _ = up;
        let h = hint_counts(&db, &s.section.id, "cet").unwrap();
        assert_eq!(h.my_open_proposes, 0, "用户 authored 的不算我的");
        assert_eq!(h.new_proposes, 2);
    }
}
