//! `legion_mcp install/remove` 的**界面那一半** —— agent 装 / 卸了 MCP server，
//! 用户开着的右栏启动台要跟着刷（#1691）。
//!
//! # 为什么需要这个文件
//!
//! 右栏启动台的源是 `mcpStore.installed`。前端自己在 InstallDialog 里装/删/开关时，
//! `mcpStore.install()` 等末尾都 `await loadInstalled()`，会刷。但 agent 走
//! `legion_mcp` 工具的执行体（`legion-ides/src/mcp_manager_tool.rs`）装 / 卸时，
//! **前端没有任何事件可听** —— 配置落盘了、注册表也变了，而启动台纹丝不动，
//! agent 还觉得装好了。这跟 `todo_notifier.rs` / `schedule_notifier.rs` 是同一个缺口。
//!
//! # 为什么是「壳」实现这个 trait
//!
//! 分工跟那两个完全一样：**执行体改数据、叫一声**；**壳把这个事实翻译成事件**。
//! 执行体在 `legion-ides`，`AppHandle` 是 tauri 的类型（铁律：core / ides 不碰 tauri），
//! 结构上拿不到 ⇒ trait 收窄，壳实现。
//!
//! # ⚠️ 返回值是 `()`，不是 `Result`
//!
//! 通知是副作用：server 已经装好、配置已经落盘了，agent 拿到「通知失败」也做不了什么，
//! 只会学会「我的操作失败了」这个错的结论。失败打日志，不上抛。

use std::sync::OnceLock;

use legion_ides::mcp_manager_tool::McpChangedNotifier;
use tauri::AppHandle;

use crate::change_events::{self, ChangedBy};

/// 壳的实现：把「MCP 清单变了」变成一条 `domain:changed{mcp, agent}` 事件。
#[derive(Default)]
pub struct TauriMcpNotifier {
    /// `setup` 时填一次。理由同 `TauriTodoNotifier`：
    /// `AgentService` 在 `tauri::Builder::build()` 之前就构造好了，那时还没有 `AppHandle`。
    app: OnceLock<AppHandle>,
}

impl TauriMcpNotifier {
    pub fn new() -> Self {
        Self::default()
    }

    /// 填上窗口句柄。**幂等**（重复调用保留第一次的值，不 panic）。
    pub fn attach(&self, app: AppHandle) {
        if self.app.set(app).is_err() {
            eprintln!("[mcp] 通知口的窗口句柄被填了第二次（忽略后一次）");
        }
    }
}

impl McpChangedNotifier for TauriMcpNotifier {
    fn changed(&self) {
        let Some(app) = self.app.get() else {
            // ⚠️ 不能让工具的调用失败（server 已经装好了）。但要留痕 ——
            //    这是「用户看不到 agent 的改动」的唯一线索。
            eprintln!("[mcp] 窗口句柄还没填上 —— 这次改动没通知界面（用户开着启动台时看不到）");
            return;
        };
        // ⭐ `ChangedBy::Agent` —— agent 走工具装/卸，前端只能靠这条事件知道。
        change_events::mcp_changed(app, ChangedBy::Agent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ **没填句柄时不能 panic，也不能假装发出去。**
    #[test]
    fn without_app_handle_it_fails_quietly_instead_of_panicking() {
        let n = TauriMcpNotifier::new();
        n.changed(); // 不 panic 就算过
    }

    /// ⭐ **事件名的跨语言契约**：`domain: "mcp"` / `by: "agent"`。
    ///
    /// 拼错了 Rust 编译没问题、跑起来**静默收不到** —— 前端
    /// `change-wire.ts` 按字面 `e.domain` 分发，对不上就什么都不刷。
    #[test]
    fn payload_matches_the_frontend_contract() {
        let payload = change_events::DomainChanged {
            domain: "mcp",
            by: ChangedBy::Agent,
        };
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["domain"], "mcp");
        assert_eq!(json["by"], "agent");
    }
}
