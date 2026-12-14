//! `legion_browser_ex` 的**界面那一半** —— agent 开浏览器时，右栏亮出投屏口。
//!
//! # 为什么需要这个文件（A 方案）
//!
//! agent 用 `legion_browser_ex` 默认无头开浏览器、在背后操作，用户看不见它在做什么。
//! 煊定的语义：`legion` 是 agent 的身体，要让用户知道行动 —— 跟 `legion_show` 靠 emit
//! `doc:show` 让用户看见文档是同一件事。
//!
//! 执行体（`legion-ides::browser_tool_ex`）开好浏览器后叫一声
//! （[`BrowserOpenNotifier::opened`]），壳把这件事翻译成一条 `browser:open` 事件；
//! 前端收到后，若那是当前会话，就 `wb.openAppInTab("browser-cast")` 打开右栏投屏。
//!
//! # 为什么是「壳」实现这个 trait
//!
//! 铁律：`legion-core` / `legion-ides` 不碰 tauri，`AppHandle` 是 tauri 的类型 ⇒
//! 执行体结构上拿不到。分工跟 `doc_presenter.rs` / `todo_notifier.rs` 完全一致：
//! **执行体开浏览器、叫一声；壳把事实翻译成事件**。
//!
//! # ⚠️ 为什么不返回 Result、为什么懒绑定
//!
//! 同 `todo_notifier.rs`：浏览器**已经开好了**是工具的成功判据，通知是副作用 ——
//! 通知失败不该让 open 失败。窗口句柄用 `OnceLock` 在 `setup` 填一次
//! （`AgentService` 在 `tauri::Builder::build()` 之前构造，那时没有 `AppHandle`）。
//!
//! # ⚠️ 为什么是独立事件名，不塞进 `agent:stream`
//!
//! 同 `doc_presenter.rs` 文件头：`agent:stream` 要用户开着那个 agent 的聊天页才收得到
//! （`chatStore.route` 早退），而「开右栏投屏」跟聊天页开没开无关。

use std::sync::OnceLock;

use legion_ides::browser_tool_ex::BrowserOpenNotifier;
use tauri::{AppHandle, Emitter};

/// 前端监听的事件名（`contract.ts` 的 `"browser:open"` 必须跟这个一致）。
pub const EVT_BROWSER_OPEN: &str = "browser:open";

/// 「agent 把浏览器关掉了」的事件名（`contract.ts` 的 `"browser:closed"` 必须逐字一致）。
pub const EVT_BROWSER_CLOSED: &str = "browser:closed";

/// 事件负载 —— 字段名就是前端 `BrowserOpenEvent` 的形状。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserOpenPayload {
    /// 谁开的浏览器（界面据此判是不是当前会话；不是则不抢焦点）。
    pub agent_id: String,
}

/// `browser:closed` 的负载 —— 字段名就是前端 `BrowserClosedEvent` 的形状。
///
/// 跟 [`BrowserOpenPayload`] 逐字同形是故意的：两个事件说的是**同一个归属对象**，
/// 前端两边各读一个 `agentId`。将来要加字段时两边都得想清楚，别只改一边。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserClosedPayload {
    /// 谁的浏览器没了（界面据此收掉**那个 agent** 的投屏口，不是当前会话的）。
    pub agent_id: String,
}

/// 壳的实现：把「agent 开了浏览器」变成一条 `browser:open` 事件。
#[derive(Default)]
pub struct TauriBrowserNotifier {
    /// `setup` 时填一次。理由同 [`crate::doc_presenter`] 的文件头。
    app: OnceLock<AppHandle>,
}

impl TauriBrowserNotifier {
    pub fn new() -> Self {
        Self::default()
    }

    /// 填上窗口句柄。**幂等**（重复填保留第一次，不 panic）。
    pub fn attach(&self, app: AppHandle) {
        if self.app.set(app).is_err() {
            eprintln!("[browser] 开屏通知口的窗口句柄被填了第二次（忽略后一次）");
        }
    }
}

impl BrowserOpenNotifier for TauriBrowserNotifier {
    fn opened(&self, agent_id: &str) {
        let Some(app) = self.app.get() else {
            // ⚠️ 不能让工具的 open 失败（浏览器已经开好了）。但要留痕：
            //    这是「agent 开了浏览器、用户没看见」的唯一线索。
            eprintln!("[browser] 窗口句柄还没填上 —— 这次开浏览器没通知界面（右栏不会亮投屏）");
            return;
        };
        if let Err(e) = app.emit(
            EVT_BROWSER_OPEN,
            BrowserOpenPayload {
                agent_id: agent_id.to_string(),
            },
        ) {
            eprintln!("[browser] 把「打开投屏」发给界面失败：{e}");
        }
    }

    /// agent 真把浏览器退掉了 ⇒ 叫界面把投屏口收掉（煊 2026-12-14「A 才对称」）。
    ///
    /// # ⚠️ 跟 `opened` 有一处**故意的不同：不判当前会话**
    ///
    /// `opened` 只在事件属于当前会话时才抢焦点（用户在看 t2，t1 开浏览器不该顶掉右栏）。
    /// 收掉不一样：**任何一个 agent 的浏览器没了，它那个 tab 就已经是假的** ——
    /// 留着它，用户切回去看到的是冻住的最后一帧，而那台浏览器早已不在。
    /// 所以这条事件**总是**发给界面，由界面按 `agentId` 销对应会话的 tab。
    fn closed(&self, agent_id: &str) {
        let Some(app) = self.app.get() else {
            // 同 `opened`：不能让 agent 的 close 失败（浏览器已经退了）。但要留痕 ——
            // 这是「浏览器没了、界面还在投」的唯一线索。
            eprintln!("[browser] 窗口句柄还没填上 —— 这次关浏览器没通知界面（右栏会停在最后一帧）");
            return;
        };
        if let Err(e) = app.emit(
            EVT_BROWSER_CLOSED,
            BrowserClosedPayload {
                agent_id: agent_id.to_string(),
            },
        ) {
            eprintln!("[browser] 把「关掉投屏」发给界面失败：{e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ **没填句柄时不 panic，也不假装发出去**（同 todo_notifier 那条判据）。
    #[test]
    fn without_app_handle_it_fails_quietly_instead_of_panicking() {
        let n = TauriBrowserNotifier::new();
        n.opened("t1"); // 不 panic 就算过
        n.closed("t1"); // 一半也不能 panic
    }

    /// 事件名和负载键名是**跨语言的契约** —— 前端 `contract.ts` 按字面读。
    #[test]
    fn payload_keys_are_camel_case() {
        let json = serde_json::to_value(BrowserOpenPayload {
            agent_id: "t1".into(),
        })
        .unwrap();
        assert_eq!(json["agentId"], "t1");
    }

    #[test]
    fn event_name_is_stable() {
        assert_eq!(EVT_BROWSER_OPEN, "browser:open");
        // 第二个名字一样得钉：拼错了两边都静默。
        assert_eq!(EVT_BROWSER_CLOSED, "browser:closed");
    }

    #[test]
    fn closed_payload_keys_are_camel_case() {
        let json = serde_json::to_value(BrowserClosedPayload {
            agent_id: "t1".into(),
        })
        .unwrap();
        assert_eq!(json["agentId"], "t1");
    }
}
