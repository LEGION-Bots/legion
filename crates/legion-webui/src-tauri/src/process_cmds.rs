//! ⭐ **后台任务的 IPC 转发**（issue #571）—— 壳里只做「叫 core 干活 + 转出去」。
//!
//! ## ⚠️ 铁律回顾（`AGENTS.md` §3）
//!
//! > `src-tauri/` **只放窗口 + IPC 转发**。业务逻辑一律不进壳。
//!
//! 所以这个文件里**一行业务判断都不该有**：没有「哪些该显示」、没有排序、
//! 没有时间格式化、没有「已结束的藏不藏」。那些全在 `legion-core`
//! （且已单测 —— `registry_tests.rs` 里 `list_live_*` / `tail_*` 共 10 条）。
//!
//! ## 为什么这个文件之前不存在
//!
//! `processes` 模块从 #495 阶段 ① 就在了，但它的消费者**只有 agent 工具**
//! （`legion-ides` 的 `process_tools.rs`）。UI 从来没有过入口 ——
//! `invoke_handler` 里一条 `process_*` 都没有。这个文件是那扇一直缺的窗。
//!
//! ## ⚠️ 参数名是 snake_case，但**前端传 camelCase**
//!
//! Tauri 2 的 `#[tauri::command]` wrapper 带 `rename_all = "camelCase"`
//! ⇒ 前端传 `{ agentId }` 才对。**我们不许在这里手动转**
//! （那个坑踩过：`Option` 参数找不到时静默变 `None`，不报错、写错数据）。
//!
//! `tauri-adapter.ts` 只转**命令名**（`listProcesses` → `list_processes`），
//! 参数名原样透传 —— 详见 `ipc/naming.ts` 里那段长注释。
//!
//! ## ⚠️ 字段名的 camelCase 靠 serde，不靠手写
//!
//! `LiveProcess.elapsedSecs` / `TailSnapshot.lineCount` 由 core 的
//! `#[serde(rename_all = "camelCase")]` 转。漏了的下场是
//! **「类型检查全绿、运行值是 `undefined`」** ——
//! 所以 `registry_tests.rs` 有两条专门钉它的测试
//! （`live_process_serializes_to_camel_case` / `tail_snapshot_serializes_to_camel_case`）。

use legion_core::processes::watchdog::{self as wd, WatchdogRow};
use legion_core::processes::{self, LiveProcess, ProcessId, ProcessRow, TailSnapshot};

/// 把 core 的错误变成前端能读的字符串。
///
/// ⚠️ **不吞错** —— core 那边的错误信息已经是人话了（比如
/// 「不是合法的 ProcessId：xxx（应该形如 proc_0000000a）」），
/// 直接转出去比前端显示「操作失败」有用得多。
fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// ⭐ **列出还活着的后台任务**（每个聊天只看当前 agent 的）。
///
/// ## `agent` 传什么
///
/// - `Some(id)` ⇒ 只看这个 agent 起的（**UI 的默认用法**）
/// - `None` ⇒ 全部（诊断用；agent 侧的 `process_list` 不走这里）
///
/// ## 为什么「只给活的」写在 core 而不是这几个 if
///
/// 判据：**「哪些该显示」是业务**。写在这里就等于同一个判断散在壳和前端两处，
/// 而它们迟早漂 —— 表现是「有时候会冒出一条已经结束的」。
/// core 的 `list_live` 直接只返回 `!is_terminal()` 的行。
#[tauri::command]
pub fn list_processes(agent: Option<String>) -> Result<Vec<LiveProcess>, String> {
    Ok(processes::list_live(agent.as_deref()))
}

/// ⭐ **只要尾巴**（面板里展开一行时调）。
///
/// ## ⚠️ 不要在列表里顺手调它
///
/// 列表用 [`list_processes`]（**不带输出**），展开那一行才调这个。
/// 反过来（列表就带 tail）等于每秒给 N 个进程各克隆一次缓冲 ——
/// 即使 tail 只有 2000 字，乘上「轮询频率 × 进程数」也是白烧。
///
/// ## 返回 `None` = 没这个 id
///
/// 可能它已经被 reap 掉了（表有 `MAX_FINISHED` 上限）。
/// 前端该显示「任务已经不在了」，不是报错。
#[tauri::command]
pub fn process_tail(id: String) -> Result<Option<TailSnapshot>, String> {
    let id: ProcessId = id.parse().map_err(err)?;
    Ok(processes::tail(&id))
}

/// ⭐ **停掉一个后台任务**（kill 整棵树 + wait 回收）。
///
/// ## 返回 `None` = 没这个 id
///
/// 「它已经结束了」是正常竞态（用户点的时候刚好跑完），**不是错误**。
///
/// ## ⚠️ 停了之后 agent **会收到通知**
///
/// `processes::stop` 会触发 sweeper，`ProcessNotice` 文案是
/// 「【后台命令结束】xxx —— 已停止」。所以人工 kill **不是静默的** ——
/// agent 知道自己被停了，能重跑。这也是「不做二次确认」的依据。
#[tauri::command]
pub fn stop_process(id: String) -> Result<Option<ProcessRow>, String> {
    let id: ProcessId = id.parse().map_err(err)?;
    Ok(processes::stop(&id))
}

/// ⭐ **列出活跃看门狗**（issue #221）—— 跟 `list_processes` 是两条独立的流。
///
/// 看门狗在独立 registry，不在进程表。UI store 把这两条流合流成同一个面板的两组。
/// `agent` 过滤是业务判断，在 core 的 `list_rows_for_ipc` 里做，这里只转发。
///
/// 返回只有四字段（tag / command / intervalSecs / runningForSecs）—— 看门狗没有
/// pid / cwd / 累积输出，别拿 `ProcessRow` 的形状套它。
#[tauri::command]
pub fn list_watchdogs(agent: Option<String>) -> Result<Vec<WatchdogRow>, String> {
    Ok(wd::list_rows_for_ipc(agent.as_deref()))
}

/// ⭐ **停掉一个看门狗**（按 tag，不是 id）—— `watchdog::stop(tag)` 置取消位 + 停线程。
///
/// `None` = 没这个 tag（正常竞态，跟 `stopProcess` 同语义）。
/// 跟 `stopProcess` 的区别：那个按 `proc_` id 杀进程树，这个按 tag 停轮询。
#[tauri::command]
pub fn stop_watchdog(tag: String) -> Result<Option<WatchdogRow>, String> {
    Ok(wd::stop_row_for_ipc(&tag))
}
