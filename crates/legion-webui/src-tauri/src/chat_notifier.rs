//! `chat` 域的**界面那一半** —— 一轮聊天真的落库了，通知界面重读。
//!
//! # 为什么需要这个文件（2026-12-04，煊真机报）
//!
//! > 「agent 被消息唤醒后，切到他的聊天没看到新消息，而是默默在后台跑」
//!
//! 根因有两半：
//!
//! | 哪一半 | 在哪修的 |
//! |---|---|
//! | 那一轮的正文**从来没进过前端内存**（`chatStore.route` 对没打开过的会话整批丢事件） | 浮条那颗「正在运行中」胶囊（`ChatPane.svelte`） |
//! | 跑完落库了，**没人叫界面重读** | **本文件** |
//!
//! 第二半的形状跟 `todo_notifier.rs` 一模一样：数据住 Rust（SQLite），
//! 界面在前端进程，**改完不会自动同步**。用户在 `App.svelte` 那条链上是
//! 「切会话才拉库」（`loadMessages`），而「刚刚多了一轮」这件事不会触发它。
//!
//! ⇒ 不接这条，用户得**切走再切回**才看得见后台跑出来的那轮。
//!
//! # 为什么是「壳」实现这个 trait
//!
//! 铁律：`legion-core` / `legion-ides` **不碰 tauri**
//! （判据：`cargo test -p legion-ides` 能单跑）。而 `AppHandle` 是 tauri 的类型
//! ⇒ 落盘那侧结构上拿不到，也不该拿。
//!
//! 分工同 `doc_presenter` / `todo_notifier`：
//! **执行体改数据、叫一声**；**壳把这个事实翻译成事件**。
//!
//! # ⚠️ 为什么不在前端直接接 `done` 事件
//!
//! 能接，但那条路要求「落库早于 `done` emit」这个**跨 crate 的时序**成立
//! （当前确实成立：`ides_core::Agent::drive` 先 `await` TurnEnd hook，
//! `run_inputs` 才 emit `Done`）。将来那边改成 fire-and-forget 落库时，
//! 前端会**静默**回到「空着」—— 没有任何东西会报错。
//!
//! ⇒ 这里报的是**事实**：`append_turn` 成功之后才叫，失败不叫。
//!
//! # 为什么不返回 Result
//!
//! 跟 `todo_notifier` 同一条纪律：数据已经写进库了，通知失败是**副作用**失败。
//! 让 agent 拿到「通知失败」只会教它一个错的结论（「我这轮没存下来」）。
//! 失败打日志（同 `change_events::emit_domain_changed`：别吞得无声无息）。

use std::sync::OnceLock;

use legion_ides::chat_log_hook::ChatLogNotifier;
use tauri::AppHandle;

use crate::change_events;

/// 壳的实现：把「这一轮存下来了」变成一条 `domain:changed{chat, agent}` 事件。
///
/// 前端那条链：`App.svelte` 的 `wireDomainChanges({ chat })`
/// → `refreshCurrentChat(agent)` → 若用户正开着那个会话就 `loadMessages` 重读库。
#[derive(Default)]
pub struct TauriChatNotifier {
    /// `setup` 时填一次。理由同 [`crate::doc_presenter`] 的文件头：
    /// `AgentService` 在 `tauri::Builder::build()` 之前就构造好了，
    /// 而那时还没有 `AppHandle`；第一个 agent 是 `agent_prewarm` 命令建的
    /// （窗口起来之后），那时候一定有了。
    app: OnceLock<AppHandle>,
}

impl TauriChatNotifier {
    pub fn new() -> Self {
        Self::default()
    }

    /// 填上窗口句柄。**幂等**（重复调用保留第一次的值，不 panic）。
    pub fn attach(&self, app: AppHandle) {
        if self.app.set(app).is_err() {
            // ⚠️ 不 panic：重复填是无害的。但要留痕 ——
            //    「有人填了两次」说明时序跟文档写的不一样。
            eprintln!("[chat] 通知口的窗口句柄被填了第二次（忽略后一次）");
        }
    }
}

impl ChatLogNotifier for TauriChatNotifier {
    fn turn_saved(&self, agent_id: &str) {
        let Some(app) = self.app.get() else {
            // ⚠️ 这条**不能**让落盘失败（那一轮已经存好了）。
            //    但要留痕：这是「用户开着会话却看不到新消息」的唯一线索。
            eprintln!(
                "[chat] 窗口句柄还没填上 —— {agent_id} 这一轮落库了但没通知界面\
                 （用户开着那个会话时要切走再切回才看得见）"
            );
            return;
        };
        change_events::chat_turn_saved(app, agent_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change_events::{ChangedBy, DomainChanged};

    /// ⭐ **没填句柄时不能 panic，也不能假装发出去。**
    ///
    /// 这条守的是：落盘那侧是 fire-and-forget，所以这里**任何** panic
    /// 都会变成「一次成功的落库被炸成落盘失败」。
    #[test]
    fn without_app_handle_it_fails_quietly_instead_of_panicking() {
        let n = TauriChatNotifier::new();
        n.turn_saved("t1"); // 不 panic 就算过
    }

    /// `attach` 是幂等的（`OnceLock::set` 的语义，标准库保证，不重复测）；
    /// 这里只钉「新建出来是空的」—— 免得有人把它改成 `Some(假的)`。
    #[test]
    fn new_notifier_has_no_handle_yet() {
        let n = TauriChatNotifier::new();
        assert!(n.app.get().is_none(), "新建出来的不该已经有句柄");
    }

    /// ⭐ **事件形状的跨语言契约**：`domain: "chat"` + `agent` 带上 + `by: "agent"`。
    ///
    /// 拼错了 Rust 侧编译没问题、跑起来**静默收不到**：
    /// 前端 `change-wire.ts` 按字面 `e.domain` 分发，`chat` 对不上就掉进
    /// `onUnknown` 打一句 warn 然后什么都不刷。
    ///
    /// ⚠️ 第二个断言（`agent`）是这一单的重点：没有它，前端分不出
    /// 「你在看的那个跑完了」和「别的伙伴跑完了」，只能一律重读（会把用户
    /// 正在看的那份重置回首屏）。
    #[test]
    fn payload_matches_the_frontend_contract() {
        let payload = DomainChanged {
            domain: "chat",
            by: ChangedBy::Agent,
            agent: Some("t2".to_string()),
        };
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["domain"], "chat");
        assert_eq!(json["by"], "agent");
        assert_eq!(json["agent"], "t2");
    }

    /// ⚠️ `todo` / `models` 这类**全局**域**不该**带 `agent` 键
    /// （带了就有人会去读它，然后以为「这条改动属于某个 agent」）。
    ///
    /// `skip_serializing_if` 就是这个判据：键**不存在**，不是 `null`。
    #[test]
    fn global_domains_do_not_carry_an_agent_key() {
        let payload = DomainChanged {
            domain: "todo",
            by: ChangedBy::Agent,
            agent: None,
        };
        let json = serde_json::to_value(&payload).unwrap();
        assert!(
            json.get("agent").is_none(),
            "全局域不该带 agent 键，实际：{json}"
        );
    }
}
