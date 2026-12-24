//! **打开 `legion.db` + 把每个模块的表迁到最新** —— 入口共用的那一段（#1738）。
//!
//! 从壳的 `main.rs::init_db` 开头搬来：以前「哪些模块要建表」这件事只写在壳里，
//! 另一个入口（CLI）照抄一遍就会漏 —— 而漏掉的后果**全是静默的**：
//!
//! | 漏了哪一行 | 什么时候炸 | 用户看到什么 |
//! |---|---|---|
//! | `todo::migrate` | 第一次调 `legion_todo_*` | 工具报 `no such table` |
//! | `schedule::migrate` | 第一次调 `legion_schedule_*` | 同上 |
//! | `chat_log::migrate` | 一轮跑完 `append_turn` | 历史一直空着（错被吞成一条日志） |
//! | `doc_history::migrate` | 前端第一次 `recordDocOpen` | 最近列表永远是空的 |
//! | `mail::schema::migrate` | 第一次 `send_msg` | 工具报 `no such table: mail_thread` |
//!
//! # ⚠️ 它**不做**壳的启动维护动作
//!
//! 工具历史 TTL 清理 / 历史图片压缩 WebP / 附件过期清理是**壳的启动维护**
//! （要 `say_startup` 的 stderr+JSONL 双写，是维护不是前置条件）——留在 `main.rs::init_db`。
//! CLI 只要「库能开、表都有」就走 [`open_db`]。

use legion_core::paths::Roots;
use legion_core::Db;

/// 保证目录在 → 打开 `legion.db` → **按固定顺序**把各模块的表迁到最新。
///
/// 同一个库、同一个实例（v6 纪律①）：所有模块共用这一份 `Db`。
///
/// # ⚠️ 迁移漏一行的后果
///
/// 不会在这里报错 —— 要等到第一次真用它才炸（`no such table`），而且往往被包在
/// 工具返回或 catch 成一条日志里。所以**每个模块新增 `migrate` 都要加到这里**，
/// 别只加在某个入口。
pub fn open_db(roots: &Roots) -> Result<Db, String> {
    roots
        .ensure_dirs()
        .map_err(|e| format!("建目录失败（{}）：{e}", roots.data().display()))?;

    let db = Db::open(&roots.legion_db())
        .map_err(|e| format!("打开数据库失败（{}）：{e}", roots.legion_db().display()))?;

    legion_core::todo::migrate(&db).map_err(|e| format!("todo 迁移失败：{e}"))?;
    // ⭐ 闹钟的表（2026-12-08）—— 同一个库、同一个实例。
    //    ⚠️ 忘这行不会在启动时报错：agent 第一次调 `legion_schedule_*` 才炸，
    //    而且那时错误是 `no such table: schedule_alarm` —— 看起来像工具坏了。
    legion_core::schedule::migrate(&db).map_err(|e| format!("schedule 迁移失败：{e}"))?;
    // ⭐ 聊天记录的表也在这里建 —— 同一个库、同一个实例（v6 纪律①）。
    //    ⚠️ 忘了这行不会立刻报错：agent 一轮跑完后 `append_turn` 才炸，
    //    而且错误被 catch 成一条日志 ⇒ 用户看到的是「历史一直空的」。
    legion_core::chat_log::migrate(&db).map_err(|e| format!("chat 迁移失败：{e}"))?;
    // ⭐ 最近打开文档历史的表（#1468）—— 同一个库、同一个实例。
    //    忘这行：前端 `recordDocOpen` 第一次调用才炸 `no such table`，
    //    而错误被 IPC 转成字符串 ⇒ 用户只看到空的最近列表。
    legion_core::doc_history::migrate(&db).map_err(|e| format!("doc_history 迁移失败：{e}"))?;
    // ⭐ 传呼中心的四张表（#817）。
    //
    // ⚠️ 跟上面 chat_log 完全是同一个坑：忘了这行**不会立刻报错** ——
    //    `send_msg` 一调才报 `no such table: mail_thread`，而那个错会
    //    包在工具返回里交给 agent，看起来像「工具坏了」。
    //
    // ⚠️ 这里**只管建表**。泵（投递循环）不在这里起 —— 它是「后台线程」，
    //    按壳那一段「壳归壳」的判据不该出现在壳里（更不该在这里）。
    legion_mail::schema::migrate(&db).map_err(|e| format!("mail 迁移失败：{e}"))?;

    // ⭐ 部门白板（#1746 / #1747）—— 四张表：board_section / board_section_member /
    //    board_post / board_read。同一个库、同一个实例。
    //    ⚠️ 忘这行不会在启动时报错 —— 第一次调 `board_*`（或 agent 的工具）才炸
    //       `no such table: board_section`。
    legion_core::board::migrate(&db).map_err(|e| format!("board 迁移失败：{e}"))?;

    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ `open_db` 之后 board 的四张表都得在（#1747）。
    ///
    /// 漏掉 `board::migrate` 那一行**不会在启动时报错** ——
    /// 第一次调 `board_*` 才炸 `no such table`。这条测试就钉住那行。
    #[test]
    fn open_db_之后_board_四张表都在() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = Roots::new(tmp.path().join("data"), tmp.path().join("out"));
        let db = open_db(&roots).expect("open_db");

        let n: i64 = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table' \
                     AND name IN ('board_section','board_section_member','board_post','board_read')",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(n, 4, "board 四张表要都在");

        // 不是「表名在但用不了」：真调一下仓储
        legion_core::board::list_sections(&db).expect("board 仓储能跑");
    }
}
