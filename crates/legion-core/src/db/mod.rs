//! **数据库** —— 持久化层的原语②。
//!
//! ## 一个实例，模块共用（v6 纪律①）
//!
//! Legion 启动时 [`Db::open`] 一次，把返回的 `Db` 持有在应用状态里；
//! 各模块通过 [`Db::with`] 借连接干活 —— **不是每个模块各开一个连接池**。
//!
//! 好处：事务能跨模块（删 agent 连带清它的 todo）· 备份是拷一个文件 · 连接只有一份。
//! 代价：**迁移要统一管**（这个代价是真的，靠 [`migrations`] 的版本号兜住）。
//!
//! ## 为什么是 `Mutex<Connection>` 而不是连接池
//!
//! SQLite 在 WAL 模式下**同一时刻只有一个写者**。多开连接不会让写更快，
//! 只会让 `SQLITE_BUSY` 更难处理。legion 是单进程多 agent，
//! 一把锁 + [`BUSY_TIMEOUT`] 足够，而且行为**可预测**。
//!
//! ⚠️ 将来真出现"读把写堵住"的瓶颈，再换连接池 —— 那是**加实现**，不是改契约。
//!
//! ## 参数
//!
//! | PRAGMA | 值 | 为什么 |
//! |---|---|---|
//! | `journal_mode` | `WAL` | 读写不互相阻塞（多 agent 场景必须） |
//! | `busy_timeout` | 5s | 撞锁时等一会儿，别立刻失败 |
//! | `foreign_keys` | `ON` | 外键默认是**关**的（SQLite 的历史包袱），必须显式开 |
//!
//! ## ⚠️ 内存库没有 WAL
//!
//! `:memory:` 上设 WAL 会被 SQLite 静默忽略（它只能留在内存日志）。
//! 所以 [`Db::open_in_memory`] 的测试**验不到 WAL** ——
//! 那条靠 [`tests::wal_is_enabled_on_disk`] 用真文件验。

pub mod migrations;

use std::path::Path;
use std::sync::Mutex;

use rusqlite::Connection;

/// 撞锁时最多等多久
const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// 数据库错误。
///
/// 判据：**分开能区分的失败** —— 「迁移跳版」和「SQL 写错」对调用方的意义完全不同。
#[derive(Debug)]
pub enum DbError {
    /// 底层 SQLite 报错
    Sqlite(rusqlite::Error),
    /// 迁移跳版（没跑过前面那一版就想上后面）
    MigrationOutOfOrder {
        module: String,
        current: i64,
        attempted: i64,
    },
    /// 迁移语句本身跑挂了（已回滚，记账也没写）
    MigrationFailed {
        module: String,
        version: i64,
        source: rusqlite::Error,
    },
    /// 要写的字段不合法（不是 SQLite 报的错）—— 比如 todo 的 `dueAt` 认不出来。
    ///
    /// ⚠️ 拒绝而不是原样落库：原样落库 UI 会静默显示成另一天（#1767）。
    InvalidInput(String),
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(e) => write!(f, "sqlite: {e}"),
            Self::MigrationOutOfOrder { module, current, attempted } => write!(
                f,
                "迁移顺序错：模块 {module} 当前 v{current}，不能直接上 v{attempted}（必须逐个版本迁）"
            ),
            Self::MigrationFailed { module, version, source } => {
                write!(f, "迁移失败：模块 {module} v{version} —— {source}")
            }
            Self::InvalidInput(msg) => write!(f, "输入不合法：{msg}"),
        }
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(e) => Some(e),
            Self::MigrationFailed { source, .. } => Some(source),
            Self::MigrationOutOfOrder { .. } => None,
            Self::InvalidInput(_) => None,
        }
    }
}

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
    }
}

/// ⭐ **一个 `legion.db` 实例** —— 全应用共用这一份。
///
/// 用 `Mutex` 包一层：SQLite 的 `Connection` 不是 `Sync`，
/// 而我们要把它放进 `Send + Sync` 的应用状态里给多个 agent 共用。
pub struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    /// 打开（或创建）磁盘上的库 —— **启动时调一次**。
    ///
    /// ⚠️ 不建父目录：目录该由 [`crate::paths::Roots::ensure_dirs`] 负责。
    /// 一个函数做一件事。
    pub fn open(path: &Path) -> Result<Self, DbError> {
        let conn = Connection::open(path)?;
        Self::tune(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// 内存库 —— **只给测试用**（⚠️ 它没有 WAL，见模块文档）。
    pub fn open_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        Self::tune(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// ⚠️ **三条里只有 WAL 是我们的功劳**（反向验证过，见下）：
    ///
    /// | 设置 | rusqlite 默认 | 我们这行有用吗 |
    /// |---|---|---|
    /// | `journal_mode=WAL` | `delete` | ✅ **有用**（不设就是 delete） |
    /// | `foreign_keys` | **已开** | ⚠️ 冗余 —— 但**保留成显式意图**，不依赖库的默认 |
    /// | `busy_timeout` | **已 5000ms** | ⚠️ 同上 |
    ///
    /// 判据：**正确性关键项不依赖库的默认** —— 库改版悄悄改默认值这种事，
    /// 我们不该用"它一直是那样"去赌。多两行换确定性，值。
    fn tune(conn: &Connection) -> Result<(), DbError> {
        // 内存库上设 WAL 会被静默忽略（返回 "memory"）—— 不报错是**故意的**
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // 下面两条 rusqlite 当前默认已开/已设，这里再显式写一次（见上表）
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        Ok(())
    }

    /// 借连接干活。**所有读写都从这里进**（这样锁只有一处）。
    ///
    /// 闭包拿到的是 `&Connection` —— 想开事务的话用 `conn.unchecked_transaction()`
    /// 或者让上层用 [`Db::with_mut`]。
    pub fn with<T>(&self, f: impl FnOnce(&Connection) -> Result<T, DbError>) -> Result<T, DbError> {
        let guard = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()); // 中毒也要能用（只读场景）
        f(&guard)
    }

    /// ⭐ 跑一次迁移（模块自带 DDL）。细节见 [`migrations::migrate`]。
    ///
    /// ⚠️ **`&self` 不是 `&mut self`** —— 因为宿主（Tauri 的 `manage`）只给 `&T`。
    /// 内部用 `unchecked_transaction()` 拿事务（它只要 `&Connection`）。
    /// 这不是"绕过检查"：我们本来就独占这把 `Mutex`，同一时刻没有第二个写者。
    pub fn migrate(&self, module: &str, version: i64, sql: &str) -> Result<(), DbError> {
        self.with(|c| migrations::migrate(c, module, version, sql))
    }

    /// 某个模块迁到第几版了（`0` = 没跑过）
    pub fn schema_version(&self, module: &str) -> Result<i64, DbError> {
        self.with(|c| migrations::version_of(c, module))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_disk_db_and_runs_sql() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("legion.db")).unwrap();
        db.with(|c| {
            c.execute("CREATE TABLE t (id TEXT)", [])?;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn wal_is_enabled_on_disk() {
        // ⚠️ 这条必须用**真文件**：内存库上 WAL 会被静默忽略
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("legion.db")).unwrap();
        let mode: String = db
            .with(|c| Ok(c.query_row("PRAGMA journal_mode", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
    }

    /// ⚠️ 这条测的是**行为**，不是 PRAGMA 的值。
    ///
    /// 为什么改：原来我写的是 `assert_eq!(PRAGMA foreign_keys, 1)` ——
    /// **反向验证时发现它删掉设置也照样通过**（rusqlite 默认就开外键），
    /// 等于同义反复。违约被拒绝才是我们真正要的保证，谁是开启者不重要。
    #[test]
    fn foreign_key_violation_is_rejected() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| {
            c.execute_batch(
                "CREATE TABLE parent (id TEXT PRIMARY KEY);
                 CREATE TABLE child (id TEXT, parent_id TEXT REFERENCES parent(id));",
            )?;
            // 指向不存在的 parent ⇒ 必须被拒
            let err = c.execute("INSERT INTO child VALUES ('c1', 'nope')", []);
            assert!(err.is_err(), "外键约束没生效：孤儿行居然写进去了");
            Ok(())
        })
        .unwrap();
    }

    // ⚠️ busy_timeout **故意没有单测**：
    //    rusqlite 默认也是 5000ms，无论我们设不设 PRAGMA 值都一样 ⇒
    //    写 `assert_eq!(5000)` 是同义反复（反向验证过：删掉那行测试照样过）。
    //    真要测就得造锁竞争，5 秒起步、还容易 flaky —— 不值。
    //    **宁可不写，也不写假测试。**

    #[test]
    fn open_does_not_create_parent_dirs() {
        // 目录该由 paths 负责 —— open 只负责开库
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("nope").join("deep").join("legion.db");
        assert!(Db::open(&missing).is_err());
        assert!(!tmp.path().join("nope").exists());
    }

    #[test]
    fn two_handles_see_the_same_data() {
        // "一个实例" 是纪律，但底层允许同一文件多开 —— 这里验的是数据真的落盘了
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("legion.db");
        {
            let db = Db::open(&path).unwrap();
            db.with(|c| {
                c.execute("CREATE TABLE t (id TEXT)", [])?;
                c.execute("INSERT INTO t VALUES ('x')", [])?;
                Ok(())
            })
            .unwrap();
        }
        let db2 = Db::open(&path).unwrap();
        let n: i64 = db2
            .with(|c| Ok(c.query_row("SELECT count(*) FROM t", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(n, 1);
    }
}
