//! **迁移** —— schema 版本号 + 顺序执行。
//!
//! ## 为什么模块自己带迁移，而不是集中一份 DDL
//!
//! 六个模块（todo / 日程 / cron / mcp / chat / …）将来会分头演进。
//! 如果 DDL 集中在一个文件里，**每次加表都要所有人改同一处**（合并冲突的温床）。
//! 所以：
//!
//! - **表结构归模块**（谁的表谁写 DDL）
//! - **版本号和执行归这里**（保证顺序、事务、只跑一次）
//!
//! ## ⚠️ 顺序是强制的
//!
//! `migrate("todo", 2, …)` 在 `version 1` 没跑过时**直接报错**，不会"聪明地"跳过去。
//! 理由：跳过中间版本 = 数据可能缺列，等到运行时才炸，比启动时炸难查得多。
//!
//! ## 记账表
//!
//! ```sql
//! _schema(module TEXT PRIMARY KEY, version INTEGER NOT NULL, applied_at TEXT NOT NULL)
//! ```
//!
//! 一个模块一行（存**当前版本**，不是每次迁移一行）——
//! 判据：我们只需要"到哪了"，不需要"什么时候一步步走到这"（那是 changelog 的事）。

use rusqlite::Connection;

use super::DbError;

/// 记账表的建表语句（每次 `migrate` 都会先确保它存在 —— 幂等）
const SCHEMA_TABLE: &str = "
CREATE TABLE IF NOT EXISTS _schema (
    module     TEXT    PRIMARY KEY,
    version    INTEGER NOT NULL,
    applied_at TEXT    NOT NULL
)";

/// 某个模块当前已迁移到第几版（没跑过 = 0）
pub fn version_of(conn: &Connection, module: &str) -> Result<i64, DbError> {
    let v: Option<i64> = conn
        .query_row(
            "SELECT version FROM _schema WHERE module = ?1",
            [module],
            |r| r.get(0),
        )
        .ok();
    Ok(v.unwrap_or(0))
}

/// 把某个模块迁到 `version`（在事务里跑，跑完记账）。
///
/// ## 参数
///
/// - `module`：模块名（表前缀，如 `"todo"`）—— **也是记账表的键**
/// - `version`：目标版本号，**必须**是当前版本 + 1
/// - `sql`：这一版的 DDL/DML（可多语句）
///
/// ## 幂等
///
/// 已经到（或超过）这个版本 ⇒ **什么都不做**，返回 `Ok`。
/// 所以调用方可以每次启动都无条件调一遍，不用自己判断"要不要迁"。
pub fn migrate(conn: &Connection, module: &str, version: i64, sql: &str) -> Result<(), DbError> {
    conn.execute(SCHEMA_TABLE, [])?;

    let current = version_of(conn, module)?;

    if current >= version {
        return Ok(()); // 已经到过了（包括"降级运行旧二进制"的情况：不倒退）
    }

    // ⚠️ 顺序强制：不许跳版
    if version != current + 1 {
        return Err(DbError::MigrationOutOfOrder {
            module: module.to_string(),
            current,
            attempted: version,
        });
    }

    // ⚠️ `unchecked_transaction` 只要 `&Connection`（普通 `transaction()` 要 `&mut`）。
    // 调用方（`Db`）已经独占 `Mutex` ⇒ 此刻确实没有第二个写者。
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(sql)
        .map_err(|e| DbError::MigrationFailed {
            module: module.to_string(),
            version,
            source: e,
        })?;
    tx.execute(
        "INSERT INTO _schema (module, version, applied_at)
         VALUES (?1, ?2, datetime('now'))
         ON CONFLICT(module) DO UPDATE SET version = ?2, applied_at = datetime('now')",
        rusqlite::params![module, version],
    )?;
    tx.commit()?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn fresh_module_starts_at_zero() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| Ok(version_of(c, "todo").unwrap())).unwrap();
        let v = db.with(|c| Ok(version_of(c, "todo").unwrap())).unwrap();
        assert_eq!(v, 0);
    }

    #[test]
    fn migrate_applies_and_records() {
        let db = Db::open_in_memory().unwrap();
        db.migrate(
            "todo",
            1,
            "CREATE TABLE todo (id TEXT PRIMARY KEY, content TEXT)",
        )
        .unwrap();
        assert_eq!(db.schema_version("todo").unwrap(), 1);
    }

    #[test]
    fn migrate_is_idempotent() {
        let db = Db::open_in_memory().unwrap();
        let ddl = "CREATE TABLE t1 (id TEXT)";
        db.migrate("demo", 1, ddl).unwrap();
        // 再跑一遍：不该报错（已经到 1 了）
        db.migrate("demo", 1, ddl).unwrap();
        assert_eq!(db.schema_version("demo").unwrap(), 1);
    }

    #[test]
    fn migrate_refuses_to_skip_versions() {
        let db = Db::open_in_memory().unwrap();
        // 没跑过 1 就想上 2 ⇒ 必须报错，不许"聪明地"跳过去
        let err = db
            .migrate("demo", 2, "CREATE TABLE t2 (id TEXT)")
            .unwrap_err();
        match err {
            DbError::MigrationOutOfOrder {
                module,
                current,
                attempted,
            } => {
                assert_eq!(module, "demo");
                assert_eq!(current, 0);
                assert_eq!(attempted, 2);
            }
            other => panic!("expected MigrationOutOfOrder, got {other:?}"),
        }
    }

    #[test]
    fn versions_are_per_module() {
        let db = Db::open_in_memory().unwrap();
        db.migrate("todo", 1, "CREATE TABLE todo (id TEXT)")
            .unwrap();
        db.migrate("schedule", 1, "CREATE TABLE schedule (id TEXT)")
            .unwrap();
        db.migrate("todo", 2, "ALTER TABLE todo ADD COLUMN done INTEGER")
            .unwrap();

        assert_eq!(db.schema_version("todo").unwrap(), 2);
        assert_eq!(db.schema_version("schedule").unwrap(), 1);
        assert_eq!(db.schema_version("never-used").unwrap(), 0);
    }

    #[test]
    fn failed_migration_leaves_no_record() {
        let db = Db::open_in_memory().unwrap();
        // 语法错的 DDL ⇒ 事务回滚，记账也不该发生
        let err = db.migrate("broken", 1, "CREATE TABLE (((").unwrap_err();
        assert!(matches!(err, DbError::MigrationFailed { .. }));
        assert_eq!(db.schema_version("broken").unwrap(), 0);
    }

    #[test]
    fn migration_sql_can_be_multi_statement() {
        let db = Db::open_in_memory().unwrap();
        db.migrate(
            "multi",
            1,
            "CREATE TABLE a (id TEXT);
             CREATE TABLE b (id TEXT);
             CREATE INDEX idx_a ON a(id);",
        )
        .unwrap();
        // 三张都建出来了
        db.with(|c| {
            let n: i64 = c.query_row(
                "SELECT count(*) FROM sqlite_master WHERE type IN ('table','index') AND name IN ('a','b','idx_a')",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(n, 3);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn downgrade_run_is_a_noop() {
        let db = Db::open_in_memory().unwrap();
        db.migrate("demo", 1, "CREATE TABLE d (id TEXT)").unwrap();
        db.migrate("demo", 2, "ALTER TABLE d ADD COLUMN x TEXT")
            .unwrap();
        // 拿旧二进制（只认到 v1）跑：不该报错、不该倒退
        db.migrate("demo", 1, "CREATE TABLE d (id TEXT)").unwrap();
        assert_eq!(db.schema_version("demo").unwrap(), 2);
    }
}
