//! ⭐ **闹钟的 IPC 转发** —— 壳里只做「叫 core 干活 + 把结果转出去」。
//!
//! ## ⚠️ 铁律（AGENTS.md §3）
//!
//! > `src-tauri/` **只放窗口 + IPC 转发**。业务逻辑一律不进壳。
//!
//! 所以这个文件里**一行判断都没有**：
//!
//! | 想写的东西 | 它在哪 |
//! |---|---|
//! | 「哪一天」怎么切 | `legion_core::schedule::board` |
//! | 「此刻还会响吗」 | `Alarm::is_expired` / `Window::allows` |
//! | 「谁写的才算数」 | `legion_core::schedule::may_write` |
//! | 「触发规则怎么展开」 | `Alarm::occurrences` |
//!
//! ## 为什么参数名是 snake_case
//!
//! Tauri 2 不自动转大小写。前端 `contract.ts` 写 camelCase，
//! `tauri-adapter.ts` 用 `toSnake()` 转。⚠️ 漏了这步**真环境**才报
//! `Command not found`，快通道（mock）不报。
//!
//! ## ⭐ 一条纪律：**每个写命令都得发事件**
//!
//! 理由见 `change_events.rs` 那一大段。这里用一个 `notify_after` 收口 ——
//! 十个写命令各写一遍 `if ok { emit }` 一定会漏一个，而漏了**不报错**，
//! 只是「用户在另一个窗口改完，这个窗口不动」。

use legion_core::domain::schedule::Alarm;
use legion_core::schedule::{self, AlarmInput, AlarmPatch, BoardRange, WriteOutcome};
use tauri::State;

use crate::change_events;
use crate::TodoDb;

/// 把 core 的错误变成前端能读的字符串。
///
/// ⚠️ **不吞错**：`ScheduleError` 的 `Display` 已经分得清两种
/// （「你填错了：每 30 秒太细」vs「数据库错误：…”）—— 前端显示原文
/// 比显示「操作失败」有用得多。合一句就等于让用户猜。
fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// 写操作的统一收尾：**成功才发事件**。
///
/// ## ⚠️ 为什么失败不发
///
/// 让前端白刷一次没有意义，还可能掩盖错误 —— 用户看到界面重置了，
/// 却不知道操作其实失败了。
///
/// ## `by = User` 的理由
///
/// 这个文件是 **Tauri command**，调用方**只有人类界面**（webview）。
/// ⇒ 身份不从参数来，从**入口**来。
/// agent 建闹钟走的是另一条路（`legion_schedule_*` 工具执行体），
/// 那条路由 `ScheduleNotifier` 发 `by = Agent` —— 同一套判据，两个入口。
fn notify_after<T>(app: &tauri::AppHandle, r: Result<T, String>) -> Result<T, String> {
    if r.is_ok() {
        change_events::schedule_changed(app, change_events::ChangedBy::User);
    }
    r
}

// ───────────────────── 读 ─────────────────────

/// ⭐ **面板要的整块数据**：闹钟 + 按本地日切好的点阵。
///
/// `range` 只认四个值（`thisWeek` / `lastWeek` / `today` / `nextMonth`）—— 定死，
/// 不做日/周/月/年四视图。
///
/// ⚠️ 面板只给三个（没有 `lastWeek`）：它已经被 `thisWeek`（自然周）换掉了，
/// 但这里**仍然认** —— agent 工具口与旧客户端还在传，删了就是静默坏调用方。
///
/// ## ⚠️ `agent_id` 传空串 = 全部泳道
///
/// 用空串而不是 `Option`，因为前端 `toSnake()` 对 `undefined` 的处理
/// 跟 `null` 不一样（少传字段 vs 传 `null`），而在 Tauri 那边都是
/// 「缺参数」⇒ `Command not found` 式的报错很难懂。空串只有一个意思。
#[tauri::command]
pub fn schedule_board(
    db: State<'_, TodoDb>,
    agent_id: Option<String>,
    range: String,
) -> Result<schedule::ScheduleBoard, String> {
    let db = db.get()?;
    let range = parse_range(&range)?;
    let lane = agent_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    schedule::board(db, lane, range, legion_core::domain::schedule::now_secs()).map_err(err)
}

/// 只取闹钟（不切天）—— 给「设置列表 / 点名找一条」用。
///
/// `board` 那条会把每一天的每个点都算一遍（一个月 31 格 × N 条），
/// 只想要个列表时是白算。
#[tauri::command]
pub fn list_schedule_alarms(
    db: State<'_, TodoDb>,
    agent_id: Option<String>,
) -> Result<schedule::AlarmList, String> {
    let db = db.get()?;
    let lane = agent_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    schedule::list(db, lane).map_err(err)
}

/// 一条闹钟的详情。`None` = 不存在（不是错误 —— 可能刚被别处删了）。
#[tauri::command]
pub fn get_schedule_alarm(db: State<'_, TodoDb>, id: String) -> Result<Option<Alarm>, String> {
    schedule::get(db.get()?, &id).map_err(err)
}

/// 面板三个范围的解析。
///
/// ⚠️ **不认别的值**：写错了要报错，不能默认成 `today`
/// （默认成 `today` 的话，前端漏传范围时界面只显示一天，
/// 而用户会以为「我的闹钟都没了」）。
fn parse_range(raw: &str) -> Result<BoardRange, String> {
    match raw.trim() {
        "thisWeek" | "this_week" => Ok(BoardRange::ThisWeek),
        // `lastWeek` 已经没有界面入口了（`2026-12-09` 煊把「近一周」改成「本周」），
        // 但**不删**：它是 agent 工具口 / 旧客户端的入参，删了就是静默坏调用方。
        "lastWeek" | "last_week" => Ok(BoardRange::LastWeek),
        "today" => Ok(BoardRange::Today),
        "nextMonth" | "next_month" => Ok(BoardRange::NextMonth),
        other => Err(format!(
            "范围只认 thisWeek / lastWeek / today / nextMonth，收到 `{other}`"
        )),
    }
}

// ───────────────────── 写 ─────────────────────

/// 建一条闹钟。
///
/// ## ⚠️ `created_by` 由**入口**决定，不是参数
///
/// 人在界面上建 ⇒ `"user"`。agent 建走工具口（那边从上下文取身份）。
/// 如果让它从参数来，前端就能伪造「这条是别人建的」——
/// 而 `may_write` 的整个判据建立在 `created_by` 上。
#[tauri::command]
pub fn create_schedule_alarm(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    input: AlarmInput,
) -> Result<Alarm, String> {
    let db = db.get()?;
    let input = AlarmInput {
        created_by: schedule::CREATOR_USER.to_string(),
        ..input
    };
    notify_after(&app, schedule::create(db, input).map_err(err))
}

/// 改一条闹钟。
///
/// 返回**三态**（[`WriteOutcome`]）：成功（带改完的样子）/ 不存在 / 不是你的。
/// ⚠️ 不做成 `bool` —— `false` 有两种意思，合成一个就是静默失效。
#[tauri::command]
pub fn update_schedule_alarm(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
    patch: AlarmPatch,
) -> Result<WriteOutcome, String> {
    let db = db.get()?;
    notify_after(
        &app,
        schedule::update(db, &id, patch, schedule::CREATOR_USER).map_err(err),
    )
}

/// 删一条闹钟（物理删，没有回收站 —— 闹钟不是用户资产里会「误删心痛」的那类）。
#[tauri::command]
pub fn delete_schedule_alarm(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
) -> Result<WriteOutcome, String> {
    let db = db.get()?;
    notify_after(
        &app,
        schedule::delete(db, &id, schedule::CREATOR_USER).map_err(err),
    )
}

/// 开 / 关一条（界面上那个开关）。
///
/// 单独一个命令而不是让人传 `patch { enabled }`：这是**最高频**的一个动作，
/// 而 `AlarmPatch` 是全字段 `Option`，前端很容易把整个对象传回来
/// （含从列表里读到的旧值）⇒ 一开一关就把别处刚改的 prompt 覆写回旧值。
#[tauri::command]
pub fn set_schedule_alarm_enabled(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
) -> Result<WriteOutcome, String> {
    let db = db.get()?;
    let patch = AlarmPatch {
        enabled: Some(enabled),
        ..Default::default()
    };
    notify_after(
        &app,
        schedule::update(db, &id, patch, schedule::CREATOR_USER).map_err(err),
    )
}

// ───────────────────── 测试 ─────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// 范围解析：**认得出四个，认不出就报错**。
    ///
    /// ⚠️ 这条守的是「漏传范围时界面只显示一天，用户以为闹钟都没了」——
    /// 所以错值必须报错，不能静默退到 today。
    #[test]
    fn parse_range_accepts_four_and_rejects_the_rest() {
        assert_eq!(parse_range("today").unwrap(), BoardRange::Today);
        assert_eq!(parse_range("thisWeek").unwrap(), BoardRange::ThisWeek);
        assert_eq!(parse_range("lastWeek").unwrap(), BoardRange::LastWeek);
        assert_eq!(parse_range("nextMonth").unwrap(), BoardRange::NextMonth);
        // 前端 toSnake 之后可能变成下划线形式 —— 两种都认
        assert_eq!(parse_range("this_week").unwrap(), BoardRange::ThisWeek);
        assert_eq!(parse_range("last_week").unwrap(), BoardRange::LastWeek);

        assert!(parse_range("month").is_err(), "未知范围必须报错");
        assert!(parse_range("").is_err(), "空串也必须报错");
    }
}
