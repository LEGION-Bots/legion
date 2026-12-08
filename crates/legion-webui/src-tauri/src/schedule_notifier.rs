//! `legion_schedule_*` 的**界面那一半** —— agent 改了闹钟，用户开着的面板要跟着动。
//!
//! # 为什么需要这个文件
//!
//! 跟 `todo_notifier.rs` 是同一个缺口，只是对象换成闹钟：
//!
//! `change_events::schedule_changed` 的**调用点**只有 `schedule_cmds.rs` 的
//! `notify_after`，而那里写死 `ChangedBy::User` —— 那是「**人在界面上点出来的**」改动。
//!
//! agent 走的是 `legion_schedule_*` 工具的执行体（`legion-ides/src/schedule_tool/`），
//! 那些执行体在 `legion-ides` 里跑，**结构上拿不到 `AppHandle`**（铁律：core / ides 不碰 tauri）。
//! 后果不是报错，是：
//!
//! > 用户正开着闹钟面板，agent 通过 tool 建了一个 —— 面板纹丝不动。
//!
//! 而 `SchedulePanel` 只在 `onMount` 里刷一次 ⇒ 面板挂上之后就静止了。
//!
//! ⚠️ 这条**已经在 todo 上真出过一次**（`ChangedBy::Agent` 那个变体挂了两个月没有构造点），
//! 所以这次四个写工具一次接齐，不留「将来再补」。
//!
//! # 为什么是「壳」实现这个 trait
//!
//! 分工跟 `todo_notifier` / `doc_presenter` 完全一致：
//! **执行体改数据、叫一声**；**壳把这个事实翻译成事件**。
//!
//! # ⚠️ 返回值是 `()`，不是 `Result`
//!
//! 通知是**副作用**：数据已经在库里了，agent 拿到「通知失败」也什么都做不了，
//! 只会学会「我的操作失败了」这个**错的**结论。失败打日志，不上抛。

use std::sync::OnceLock;

use legion_ides::schedule_tool::ScheduleNotifier;
use tauri::AppHandle;

use crate::change_events::{self, ChangedBy};

/// 壳的实现：把「闹钟变了」变成一条 `domain:changed{schedule, agent}` 事件。
#[derive(Default)]
pub struct TauriScheduleNotifier {
    /// `setup` 时填一次。理由同 `TauriTodoNotifier`：
    /// `AgentService` 在 `tauri::Builder::build()` 之前就构造好了，
    /// 那时还没有 `AppHandle`。
    app: OnceLock<AppHandle>,
}

impl TauriScheduleNotifier {
    pub fn new() -> Self {
        Self::default()
    }

    /// 填上窗口句柄。**幂等**（重复调用保留第一次的值，不 panic）。
    pub fn attach(&self, app: AppHandle) {
        if self.app.set(app).is_err() {
            // ⚠️ 不 panic：重复填是无害的。但要留痕 ——
            //    「有人填了两次」说明时序跟文档写的不一样。
            eprintln!("[schedule] 通知口的窗口句柄被填了第二次（忽略后一次）");
        }
    }
}

impl ScheduleNotifier for TauriScheduleNotifier {
    fn changed(&self) {
        let Some(app) = self.app.get() else {
            // ⚠️ 这条**不能**让工具的调用失败（数据已经写进库了）。
            //    但要留痕：这是「用户看不到 agent 的改动」的唯一线索。
            eprintln!("[schedule] 窗口句柄还没填上 —— 这次改动没通知界面（用户开着面板时看不到）");
            return;
        };
        // ⭐ `ChangedBy::Agent` —— 这条事件的语义就是「人不在场时谁改了数据」。
        change_events::schedule_changed(app, ChangedBy::Agent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ **没填句柄时不能 panic，也不能假装发出去。**
    ///
    /// 这条守的是整个文件的判据：工具那边是 fire-and-forget，
    /// 所以这里**任何** panic 都会变成「一次成功的写库被炸成调用失败」。
    #[test]
    fn without_app_handle_it_fails_quietly_instead_of_panicking() {
        let n = TauriScheduleNotifier::new();
        n.changed(); // 不 panic 就算过
    }

    /// ⭐ **事件名的跨语言契约**：`domain: "schedule"`。
    ///
    /// 拼错了 Rust 编译没问题、跑起来**静默收不到** —— 前端
    /// `change-wire.ts` 按字面 `e.domain` 分发，对不上就掉进
    /// `onUnknown` 打一句 warn 然后什么都不刷。
    ///
    /// ⚠️ 这条也守着前端 `PlatformDomain` 那个联合类型：
    /// 那边必须真有 `"schedule"` 这一项，否则 TS 会在 `DOMAIN_HANDLERS`
    /// 处报错（那是好事 —— 报错比静默强）。
    #[test]
    fn payload_matches_the_frontend_contract() {
        let payload = change_events::DomainChanged {
            domain: "schedule",
            by: ChangedBy::Agent,
        };
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["domain"], "schedule");
        assert_eq!(json["by"], "agent");
    }
}
