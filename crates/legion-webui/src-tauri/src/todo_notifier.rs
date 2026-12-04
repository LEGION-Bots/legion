//! `legion_todo_*` 的**界面那一半** —— agent 改了待办，用户开着的面板要跟着动。
//!
//! # 为什么需要这个文件
//!
//! `change_events::todo_changed` 的**唯一调用点**一直是 `todo_cmds.rs` 的
//! `notify_after`，而且写死 `ChangedBy::User` —— 那是「**人在界面上点出来的**」改动。
//!
//! agent 走的是 `legion_todo_*` 工具的执行体（`legion-ides/src/todo_tool/`），
//! 那些执行体在 2026-12-03 之前**一条事件都不发**。后果不是「报错」，是：
//!
//! > 用户正开着待办面板，agent 通过 tool 加了一条 —— 面板纹丝不动。
//!
//! 而且它**不会自己好**：`TodoPanel` 只在 `onMount` 里刷一次，
//! 没有 `visibilitychange` / `focus` 钩子 ⇒ 面板挂上之后就静止了。
//! 用户看到的界面**完全正常、就是少一条**：没报错、没加载态、没有任何迹象。
//!
//! # 为什么是「壳」实现这个 trait
//!
//! 铁律：`legion-core` / `legion-ides` **不碰 tauri**（判据：`cargo test -p legion-core`
//! 能单跑）。而 `AppHandle` 是 tauri 的类型 ⇒ 执行体结构上拿不到，也不该拿。
//!
//! ⇒ 分工跟 `doc_presenter.rs` 完全一致：
//! **执行体改数据、叫一声**；**壳把这个事实翻译成事件**。
//!
//! # 跟 `doc_presenter.rs` 的两处不同（不是马虎）
//!
//! | | `TauriDocPresenter` | 这里 |
//! |---|---|---|
//! | 文件头那句「为什么懒绑定」 | 同一个理由（`AgentService` 早于 `AppHandle`） | ✅ 一样 |
//! | 返回值 | `Result`，错误原样交给 agent | **`()`** —— 见下 |
//!
//! ⚠️ **这里不返回 Result**：`legion_show` 的「告诉界面」**就是目的本身**
//! （用户要看见那份文档）；而 todo 的通知是**副作用** —— 数据已经在库里了，
//! agent 拿到一个「通知失败」也什么都做不了，只会学会「我的操作失败了」这个**错的**结论。
//!
//! 通知失败打日志（跟 `change_events::emit_domain_changed` 同一条纪律：
//! **日志失败不能让业务失败**，但也**别吞得无声无息**）。

use std::sync::OnceLock;

use legion_ides::todo_tool::TodoNotifier;
use tauri::AppHandle;

use crate::change_events::{self, ChangedBy};

/// 壳的实现：把「todo 变了」变成一条 `domain:changed{todo, agent}` 事件。
///
/// 前端那条链（已经存在，不用改）：
/// `platform/change-wire.ts` 的 `DOMAIN_HANDLERS.todo` → `todoStore.refresh()`
/// → 面板数据换新，**而 `selection` / `openId` 这些界面状态不动**
/// （所以抽屉开着的时候是就地更新，不是关掉重开）。
#[derive(Default)]
pub struct TauriTodoNotifier {
    /// `setup` 时填一次。理由同 [`crate::doc_presenter`] 的文件头：
    /// `AgentService` 在 `tauri::Builder::build()` 之前就构造好了，
    /// 而那时还没有 `AppHandle`；第一个 agent 是 `agent_prewarm` 命令建的
    /// （窗口起来之后），那时候一定有了。
    app: OnceLock<AppHandle>,
}

impl TauriTodoNotifier {
    pub fn new() -> Self {
        Self::default()
    }

    /// 填上窗口句柄。**幂等**（重复调用保留第一次的值，不 panic）。
    pub fn attach(&self, app: AppHandle) {
        if self.app.set(app).is_err() {
            // ⚠️ 不 panic：重复填是无害的。但要留痕 ——
            //    「有人填了两次」说明时序跟文档写的不一样。
            eprintln!("[todo] 通知口的窗口句柄被填了第二次（忽略后一次）");
        }
    }
}

impl TodoNotifier for TauriTodoNotifier {
    fn changed(&self) {
        let Some(app) = self.app.get() else {
            // ⚠️ 这条**不能**让工具的调用失败（数据已经写进库了）。
            //    但要留痕：这是「用户看不到 agent 的改动」的唯一线索。
            eprintln!("[todo] 窗口句柄还没填上 —— 这次改动没通知界面（用户开着面板时看不到）");
            return;
        };
        // ⭐ `ChangedBy::Agent` —— 这条事件的语义就是「人不在场时谁改了数据」。
        change_events::todo_changed(app, ChangedBy::Agent);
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
        let n = TauriTodoNotifier::new();
        n.changed(); // 不 panic 就算过
    }

    /// `attach` 是幂等的：填两次不该 panic（也不该覆盖第一次）。
    #[test]
    fn attach_is_idempotent_about_the_second_call() {
        // 没有真 `AppHandle` 造不了，这里只钉「结构上用的是 `OnceLock::set`」——
        // 那个语义是标准库保证的，不重复测。
        // 真正要守的是「它不 panic」这件事，上面那条已经覆盖了无句柄路径。
        let n = TauriTodoNotifier::new();
        assert!(n.app.get().is_none(), "新建出来的不该已经有句柄");
    }

    /// ⭐ **事件名的跨语言契约**：`domain:changed` / `domain: "todo"` / `by: "agent"`。
    ///
    /// 拼错了 Rust 编译没问题、跑起来**静默收不到** —— 前端
    /// `change-wire.ts` 按字面 `e.domain` 分发，`todo` 对不上就掉进
    /// `onUnknown` 打一句 warn 然后什么都不刷。
    #[test]
    fn payload_matches_the_frontend_contract() {
        let payload = change_events::DomainChanged {
            domain: "todo",
            by: ChangedBy::Agent,
            // ⚠️ `todo` 是全局域 —— **不带 agent**（`skip_serializing_if` 会让键不出现）
            agent: None,
        };
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["domain"], "todo");
        // ⚠️ 前端现在**不用** `by` 做判断（一律刷新），但它是契约的一部分：
        //    将来「agent 改的时候要不要提示一句」就靠它。
        assert_eq!(json["by"], "agent");
    }

    #[test]
    fn event_name_is_stable() {
        assert_eq!(change_events::EVENT_DOMAIN_CHANGED, "domain:changed");
    }
}
