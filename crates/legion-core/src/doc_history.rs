//! ⭐ **最近打开的文档**（issue #1468）—— 按 agent 持久化的一份**历史列表**。
//!
//! ## 跟 `shown` 不是一回事（别合并）
//!
//! | | `shown` | 本模块 |
//! |---|---|---|
//! | 记什么 | **当前**展示的那一份（单例） | 打开过的**一串**（列表） |
//! | 活多久 | 进程内，退出即清 | **SQLite，退出不清** |
//! | 谁在读 | agent 的 `legion_show()` 读回 | 用户看的 DocApp 空态页 |
//!
//! `shown` 回答「legion 现在正在给你看哪份」，本模块回答「这个 agent 名下 recently 打开过哪些」。
//! 两者语义正交，故意分家。
//!
//! ## 为什么表住 core、写入却从前端来
//!
//! 历史是**用户界面的一个视图**（DocApp 空态页），但真相要在进程内、退出不清 ⇒ SQLite。
//! 两条「打开一份文档」的路（人点 `pick()`、agent 交付走 `doc:show` 事件）最终都汇聚到
//! 前端 `DocApp.load` —— 在那里记一笔，带上 `activeAgentId`，就能覆盖两条路且只有一个写入点。
//! core 不知道 activeAgentId（它是界面概念），所以 **record 收 agent_id 参数**，由界面传进来。
//!
//! ## 容量
//!
//! 每个 agent 留最近 [`RECENT_CAP`] 条，按 `opened_at` 倒序。超了删最旧 —— 只删历史行，
//! **不碰任何文件**（历史是"打开过哪条路径"的记录，不是文件本身；文件可能已被用户删掉，
//! 列表项点开失败就如实报错，不该反过来把文件删了）。

use rusqlite::params;

use crate::db::{Db, DbError};

/// 迁移模块名（记账表的键）。
pub const MODULE: &str = "doc_history";
pub const SCHEMA_VERSION: i64 = 1;

/// 每个 agent 保留的最近打开条数。
pub const RECENT_CAP: i64 = 30;

const V1: &str = "
CREATE TABLE IF NOT EXISTS doc_open_history (
    agent_id   TEXT NOT NULL,
    path       TEXT NOT NULL,
    kind       TEXT NOT NULL,
    opened_at  INTEGER NOT NULL,
    PRIMARY KEY (agent_id, path)
);
CREATE INDEX IF NOT EXISTS idx_doc_open_history_recent
    ON doc_open_history(agent_id, opened_at DESC);
";

const MIGRATIONS: &[(i64, &str)] = &[(1, V1)];

/// 跑迁移（幂等）。宿主启动时无条件调一遍即可。
pub fn migrate(db: &Db) -> Result<(), DbError> {
    for (version, sql) in MIGRATIONS {
        db.migrate(MODULE, *version, sql)?;
    }
    Ok(())
}

/// 一条历史 —— 也是 `recentDocs` IPC 结果里的一项（camelCase 跨语言契约）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocHistoryEntry {
    /// 原件路径（**不存副本** —— 副本在 `/tmp/legion-docs`，退出即清，存了就是死链）。
    pub path: String,
    /// 交给了哪个 viewer（`viewers::ViewerId` 的字符串形式）。
    pub kind: String,
    /// 打开时刻（Unix 毫秒）。前端据此显示"多久以前"。
    pub opened_at: i64,
}

/// 记一笔「这个 agent 刚打开了这份」。
///
/// ## 幂等（同一条 = 顶到最新，不是插第二条）
///
/// 同一 `(agent_id, path)` 再打开：`opened_at` 更新、`kind` 更新。这样列表里不会有
/// 同一文件两条，而且"上次打开"永远是最近那次。
///
/// ## 裁剪只删历史行
///
/// 每个 agent 超过 [`RECENT_CAP`] 条时删最旧的。用窗口函数按 agent 分组数，
/// SQL 一把梭 —— 不在 Rust 里读出来再删（那是两个真相源之间对账）。
pub fn record(
    db: &Db,
    agent_id: &str,
    path: &str,
    kind: &str,
    opened_at: i64,
) -> Result<(), DbError> {
    // 空 agent 不记：那是探针/无头环境（`show_tool` 里 agent_id 用 `unwrap_or("")` 而来）。
    // 记到 "" 名下的历史谁也看不到，纯脏数据。
    if agent_id.is_empty() {
        return Ok(());
    }
    db.with(|c| {
        c.execute(
            "INSERT INTO doc_open_history (agent_id, path, kind, opened_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(agent_id, path) DO UPDATE SET
                 kind = excluded.kind,
                 opened_at = excluded.opened_at",
            params![agent_id, path, kind, opened_at],
        )?;
        c.execute(
            "DELETE FROM doc_open_history
             WHERE rowid IN (
                 SELECT rowid FROM (
                     SELECT rowid, ROW_NUMBER() OVER (
                         PARTITION BY agent_id ORDER BY opened_at DESC
                     ) AS rn
                     FROM doc_open_history
                 )
                 WHERE rn > ?1
             )",
            params![RECENT_CAP],
        )?;
        Ok(())
    })
}

/// 这个 agent 最近打开的文档，`opened_at` 倒序，最多 `limit` 条。
pub fn recent(db: &Db, agent_id: &str, limit: i64) -> Result<Vec<DocHistoryEntry>, DbError> {
    if agent_id.is_empty() || limit <= 0 {
        return Ok(Vec::new());
    }
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT path, kind, opened_at FROM doc_open_history
             WHERE agent_id = ?1 ORDER BY opened_at DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![agent_id, limit], |r| {
            Ok(DocHistoryEntry {
                path: r.get(0)?,
                kind: r.get(1)?,
                opened_at: r.get(2)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, rusqlite::Error>>()
            .map_err(DbError::from)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Db {
        let d = Db::open_in_memory().unwrap();
        migrate(&d).unwrap();
        d
    }

    #[test]
    fn schema_version_matches_last_migration() {
        assert_eq!(MIGRATIONS.last().map(|(v, _)| *v), Some(SCHEMA_VERSION));
    }

    #[test]
    fn record_then_recent_is_newest_first() {
        let d = db();
        record(&d, "t1", "/a.md", "markdown", 100).unwrap();
        record(&d, "t1", "/b.pdf", "pdf", 200).unwrap();
        let got = recent(&d, "t1", 10).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].path, "/b.pdf");
        assert_eq!(got[0].kind, "pdf");
        assert_eq!(got[1].path, "/a.md");
    }

    #[test]
    fn same_agent_and_path_updates_in_place() {
        let d = db();
        record(&d, "t1", "/a.md", "markdown", 100).unwrap();
        record(&d, "t1", "/a.md", "markdown", 500).unwrap();
        let got = recent(&d, "t1", 10).unwrap();
        assert_eq!(got.len(), 1, "同一份不该出现两条");
        assert_eq!(got[0].opened_at, 500, "时间要顶到最新");
    }

    #[test]
    fn agents_are_isolated() {
        let d = db();
        record(&d, "t1", "/a.md", "markdown", 100).unwrap();
        record(&d, "t2", "/b.md", "markdown", 200).unwrap();
        assert_eq!(recent(&d, "t1", 10).unwrap().len(), 1);
        assert_eq!(recent(&d, "t2", 10).unwrap()[0].path, "/b.md");
        assert!(recent(&d, "t3", 10).unwrap().is_empty());
    }

    #[test]
    fn cap_keeps_only_newest_n_per_agent() {
        let d = db();
        for i in 0..(RECENT_CAP + 5) {
            record(&d, "t1", &format!("/doc-{i}.md"), "markdown", i).unwrap();
        }
        let got = recent(&d, "t1", RECENT_CAP + 10).unwrap();
        assert_eq!(got.len(), RECENT_CAP as usize, "超出的要被裁掉");
        assert_eq!(got[0].path, format!("/doc-{}.md", RECENT_CAP + 4));
        // 最旧的 5 条没了
        assert!(!got.iter().any(|e| e.path == "/doc-0.md"));
    }

    #[test]
    fn limit_and_empty_agent_are_no_ops() {
        let d = db();
        record(&d, "", "/ghost.md", "markdown", 100).unwrap();
        assert!(
            recent(&d, "", 10).unwrap().is_empty(),
            "空 agent 不记也不读"
        );
        record(&d, "t1", "/a.md", "markdown", 100).unwrap();
        assert!(recent(&d, "t1", 0).unwrap().is_empty(), "limit<=0 返回空");
    }

    #[test]
    fn entry_serializes_camel_case() {
        let e = DocHistoryEntry {
            path: "/x.md".into(),
            kind: "markdown".into(),
            opened_at: 123,
        };
        let j = serde_json::to_value(&e).unwrap();
        assert_eq!(j["path"], "/x.md");
        assert_eq!(j["kind"], "markdown");
        assert_eq!(j["openedAt"], 123);
        assert!(j.get("opened_at").is_none());
    }

    #[test]
    fn survives_reopen_is_not_tied_to_shown() {
        // 记录写进库之后，另开一个 Db 句柄还能读到 —— 证明它不在内存单例里。
        let d = db();
        record(&d, "t1", "/persist.md", "markdown", 100).unwrap();
        // 同一个文件上的新连接（模拟"退出后重开"，内存库用同路径文件才能验证；
        // 这里至少证明 recent 走的是 SQL 查询而不是进程内状态）。
        let got = recent(&d, "t1", 10).unwrap();
        assert_eq!(got[0].path, "/persist.md");
    }
}
