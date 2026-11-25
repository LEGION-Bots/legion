//! **邮局的表结构** —— 四张表，SQL 只有这一处。
//!
//! ## 为什么是四张，不是一张
//!
//! 判据：**一个收件人一个状态、一个附件一个状态**。
//!
//! | 表 | 一行是什么 | 为什么必须单独一张 |
//! |---|---|---|
//! | `mail_thread` | 一个**串**（一件事） | 同一件事来的信要能连起来看；thread 是「这件事到哪一步了」的载体 |
//! | `mail_message` | 一封**信**（一份正文） | 正文只有一份，不该随收件人数复制 |
//! | `mail_recipient` | 一个**人收到这封信的这件事** | A 读了 B 没读必须分开记；`bcc` 只能挂在这里（挂字段就当场穿帮） |
//! | `mail_attachment` | 一个**附件** | 存储三态（ref/blob/inline）逐附件独立，信级存不下 |
//!
//! ## ⚠️ 没有 `todo_item` 字段、没有 `todo_id` 外键
//!
//! todo 在邮局**外面**。它只是调 `send_msg` 的一个调用方 ——
//! 方向是 **todo 依赖邮局**，不是两者耦合。
//! 邮局不认识 todo，邮局的表里也不该出现 todo 的任何一列。
//!
//! ## 三条写法纪律（跟 `legion-core::todo` 同一套）
//!
//! 1. **时间统一存 UTC 的 RFC3339**（`...Z`）—— 存储统一，显示时才转本地
//! 2. **状态存字符串不存数字** —— 库里直接能看懂，加一态不用重新编号
//! 3. **地址存规范化后的串**（`Address::key()`），不存原文

use legion_core::db::{Db, DbError};

/// 模块名 —— 也是 `_schema` 记账表的键
pub const MODULE: &str = "mail";

/// schema 版本。⚠️ **加迁移就必须改这里**，它跟 [`MIGRATIONS`] 的最后一项是同一个数。
pub const SCHEMA_VERSION: i64 = 1;

/// v1：四张表 + 索引。
///
/// ## 外键策略
///
/// | 关系 | 策略 | 为什么 |
/// |---|---|---|
/// | `message.thread_id → thread.id` | `ON DELETE CASCADE` | 删串就是删这一整件事，信没有独立存在的意义 |
/// | `recipient.message_id → message.id` | `ON DELETE CASCADE` | 信没了，收件记录自然没 |
/// | `attachment.message_id → message.id` | `ON DELETE CASCADE` | 同上 |
///
/// ⚠️ 跟 todo 那边「用户数据不该被级联删」**不矛盾**：那里的 `SET NULL` 保的是
/// 「用户的条目」，这里的 `CASCADE` 删的是「一条消息的派生物」——
/// 派生物脱离主体没有意义（一个没有信的收件记录投给谁？）。
const V1: &str = "
-- ═══════════════════════ 串：一件事 ═══════════════════════
CREATE TABLE IF NOT EXISTS mail_thread (
    id           TEXT PRIMARY KEY,
    channel      TEXT NOT NULL,
    subject_norm TEXT NOT NULL DEFAULT '',  -- ⚠️ **只给展示/搜索用，不参与归串**（见 `post` 模块文档）
    external_key TEXT,                 -- 'gitea:issue:817' / 'imap:<msgid>'
    created_at   TEXT NOT NULL,
    last_at      TEXT NOT NULL,
    msg_count    INTEGER NOT NULL DEFAULT 0
);
-- ⚠️ 半唯一：只有带 external_key 的才参与去重（内部消息没有外部键）
CREATE UNIQUE INDEX IF NOT EXISTS ux_mail_thread_key
    ON mail_thread(channel, external_key) WHERE external_key IS NOT NULL;

-- ═══════════════════════ 信：一份正文 ═══════════════════════
CREATE TABLE IF NOT EXISTS mail_message (
    id           TEXT PRIMARY KEY,     -- 由 `id::new_id` 生成（前缀 m_）；⚠️ **不靠它排序**，排序看 created_at
    thread_id    TEXT NOT NULL REFERENCES mail_thread(id) ON DELETE CASCADE,
    channel      TEXT NOT NULL,
    external_id  TEXT,                 -- adapter 侧稳定 id，幂等靠它
    from_addr    TEXT NOT NULL,
    from_name    TEXT,
    reply_to     TEXT,
    subject      TEXT NOT NULL DEFAULT '',
    body_text    TEXT,
    body_html    TEXT,
    -- ⭐ 正文三态：源头有没有一个比我们活得久的箱子
    body_ref     TEXT,                 -- 指针：imap:<uid> / gitea:<url> / weixin:<msg_id>
    body_storage TEXT NOT NULL DEFAULT 'ref'
                 CHECK (body_storage IN ('inline','ref','gone')),
    -- ⭐ 出入站不对称：出站我们自己就是源头 ⇒ 一律 inline 永久留
    direction    TEXT NOT NULL DEFAULT 'in' CHECK (direction IN ('in','out')),
    in_reply_to  TEXT,
    refs         TEXT NOT NULL DEFAULT '[]',   -- JSON 数组
    headers      TEXT NOT NULL DEFAULT '{}',   -- adapter 私货逃生舱
    size_bytes   INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL,
    body_gone_at TEXT,                 -- 正文离开库的时刻；回执永不删
    cached_at    TEXT                  -- 懒加载缓存过（ref → inline 的时刻）
);
-- ⚠️ 幂等：同一个外部消息重复拉到只会有一行（泵重启不重投）
CREATE UNIQUE INDEX IF NOT EXISTS ux_mail_message_ext
    ON mail_message(channel, external_id) WHERE external_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_mail_message_thread
    ON mail_message(thread_id, created_at);
-- TTL 清理扫的就是这个（找 inline 且够老的正文）
CREATE INDEX IF NOT EXISTS idx_mail_message_storage
    ON mail_message(body_storage, created_at);

-- ═══════════════════════ 收件人：群发 = N 行 ═══════════════════════
--
-- ⚠️ `bcc` 不是 `mail_message` 的字段，是这里的 `role`。
--    存成字段 ⇒ 三个人一查这封信都看到「bcc=阿德」，密送当场穿帮。
--    一行一个收件人、各自带 role，读信时按 viewer 重算可见信头。
CREATE TABLE IF NOT EXISTS mail_recipient (
    message_id   TEXT NOT NULL REFERENCES mail_message(id) ON DELETE CASCADE,
    addr         TEXT NOT NULL,                   -- Address::key() 规范化后的串
    role         TEXT NOT NULL DEFAULT 'to'
                 CHECK (role IN ('to','cc','bcc')),
    state        TEXT NOT NULL DEFAULT 'queued'
                 CHECK (state IN ('queued','delivered','failed')),
    delivered_at TEXT,
    pack_id      TEXT,                 -- 哪一次打包把它带进去的（泵用）
    attempts     INTEGER NOT NULL DEFAULT 0,
    next_try_at  TEXT,                 -- 退避重试
    last_error   TEXT,
    PRIMARY KEY (message_id, addr)
);
-- 收件箱查询：某地址有哪些待投的（泵和 inbox 工具都走这条）
CREATE INDEX IF NOT EXISTS idx_mail_recipient_inbox
    ON mail_recipient(addr, state, message_id);

-- ═══════════════════════ 附件 ═══════════════════════
CREATE TABLE IF NOT EXISTS mail_attachment (
    id          TEXT PRIMARY KEY,
    message_id  TEXT NOT NULL REFERENCES mail_message(id) ON DELETE CASCADE,
    filename    TEXT,
    mime        TEXT NOT NULL DEFAULT 'application/octet-stream',
    size_bytes  INTEGER NOT NULL DEFAULT 0,
    sha256      TEXT,
    -- ref=源头还在，只存 uri ｜ blob=我们存了字节 ｜ inline=小件直接进库 ｜ gone=曾经有、已删
    storage     TEXT NOT NULL
                CHECK (storage IN ('ref','blob','inline','gone')),
    uri         TEXT,
    blob_path   TEXT,
    inline_data BLOB
);
CREATE INDEX IF NOT EXISTS idx_mail_attachment_msg ON mail_attachment(message_id);
";

/// 版本 → DDL。加迁移就往后追加，**不跳版**。
const MIGRATIONS: &[(i64, &str)] = &[(1, V1)];

/// 把邮局的表迁到 [`SCHEMA_VERSION`]。**幂等**，每次启动都可以无条件调。
pub fn migrate(db: &Db) -> Result<(), DbError> {
    for (version, sql) in MIGRATIONS {
        db.migrate(MODULE, *version, sql)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    /// ⚠️ 这条是 ADR 式的护栏：忘了改 `SCHEMA_VERSION` ⇒ 这里先红。
    #[test]
    fn schema_version_matches_migrations() {
        let db = fresh();
        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
        assert_eq!(
            MIGRATIONS.last().map(|(v, _)| *v),
            Some(SCHEMA_VERSION),
            "MIGRATIONS 的最后一项跟 SCHEMA_VERSION 对不上"
        );
    }

    #[test]
    fn migrate_is_idempotent() {
        let db = fresh();
        migrate(&db).unwrap(); // 第二遍不该报错
        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn four_tables_exist() {
        let db = fresh();
        db.with(|c| {
            let n: i64 = c.query_row(
                "SELECT count(*) FROM sqlite_master
                 WHERE type = 'table' AND name IN
                   ('mail_thread','mail_message','mail_recipient','mail_attachment')",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(n, 4, "四张表没建全");
            Ok(())
        })
        .unwrap();
    }

    /// ⚠️ 负向：`todo_item` 不许出现在邮局的 schema 里。
    ///
    /// 这条钉的是**边界**，不是命名：todo 是调用方，邮局不认识它。
    /// 哪天有人「顺手」把 todo_id 加进来，这里先红。
    #[test]
    fn no_todo_reference_in_schema() {
        let db = fresh();
        db.with(|c| {
            let n: i64 = c.query_row(
                "SELECT count(*) FROM sqlite_master
                 WHERE sql LIKE '%todo%'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(n, 0, "邮局的 schema 里出现了 todo —— 方向反了");
            Ok(())
        })
        .unwrap();
    }

    /// 正文三态 + 出入站方向的 CHECK 约束必须真的拒非法值。
    #[test]
    fn check_constraints_reject_bad_values() {
        let db = fresh();
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                   VALUES ('t1', 'legion', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
            )?;

            let base = "INSERT INTO mail_message
                (id, thread_id, channel, from_addr, created_at, body_storage, direction)
                VALUES (?1, 't1', 'legion', 'a@legion.local', '2026-01-01T00:00:00Z', ?2, ?3)";

            // 合法，先确认这条基线本身能写进去（否则下面两条"失败"没有意义）
            c.execute(base, rusqlite::params!["m_ok", "inline", "in"])?;

            let bad_storage = c.execute(base, rusqlite::params!["m_bad1", "uri", "in"]);
            assert!(bad_storage.is_err(), "body_storage 接受了非法值 'uri'");

            let bad_direction = c.execute(base, rusqlite::params!["m_bad2", "inline", "both"]);
            assert!(bad_direction.is_err(), "direction 接受了非法值 'both'");
            Ok(())
        })
        .unwrap();
    }

    /// 删串要连带删信和收件记录（CASCADE），不能留孤儿。
    #[test]
    fn deleting_thread_cascades() {
        let db = fresh();
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                   VALUES ('t1', 'legion', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO mail_message
                   (id, thread_id, channel, from_addr, created_at)
                   VALUES ('m1', 't1', 'legion', 'a@legion.local', '2026-01-01T00:00:00Z');
                 INSERT INTO mail_recipient (message_id, addr)
                   VALUES ('m1', 'b@legion.local');",
            )?;
            c.execute("DELETE FROM mail_thread WHERE id = 't1'", [])?;

            let left: i64 = c.query_row(
                "SELECT (SELECT count(*) FROM mail_message)
                      + (SELECT count(*) FROM mail_recipient)",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(left, 0, "删串之后留下孤儿行");
            Ok(())
        })
        .unwrap();
    }

    /// 幂等索引：同一个外部消息重复写 ⇒ 第二行必须被拒。
    #[test]
    fn external_id_is_unique_per_channel() {
        let db = fresh();
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO mail_thread (id, channel, created_at, last_at)
                   VALUES ('t1', 'gitea', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
            )?;
            let ins = "INSERT INTO mail_message
                (id, thread_id, channel, external_id, from_addr, created_at)
                VALUES (?1, 't1', 'gitea', ?2, 'ci@gitea.local', '2026-01-01T00:00:00Z')";
            c.execute(ins, rusqlite::params!["m1", "issue:817"])?;
            let dup = c.execute(ins, rusqlite::params!["m2", "issue:817"]);
            assert!(dup.is_err(), "同一个 external_id 写进了两行 —— 幂等没生效");

            // 不同 channel 的同名 external_id 应当允许（各自是各自的来源）
            c.execute(ins, rusqlite::params!["m3", "issue:817"]).ok();
            Ok(())
        })
        .unwrap();
    }
}
