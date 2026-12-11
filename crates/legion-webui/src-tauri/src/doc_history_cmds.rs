//! ⭐ **最近打开文档历史的 IPC 转发** —— 壳里只做「叫 core 干活 + 把结果转出去」。
//!
//! ## ⚠️ 铁律（AGENTS.md §3）
//!
//! > `src-tauri/` 只放窗口 + IPC 转发。业务逻辑一律不进壳。
//!
//! 这里没有一行判断：去重 / 裁剪 / 排序 / camelCase 形状全在 `legion_core::doc_history`
//! （已单测）。本文件只把 `TodoDb` 里的连接借出来，交给 core。
//!
//! ## 谁在写
//!
//! `record_doc_open` 由前端 DocApp 在一份文档**真正加载成功**后调一次（两条展示路
//! ——人点「打开」、agent 交付—— 都汇聚到 `DocApp.load`）。`agent_id` 是前端的
//! `activeAgentId`（当前会话），core 不认识这个概念，所以从参数进来。

use legion_core::doc_history::{self, DocHistoryEntry};
use tauri::State;

use crate::TodoDb;

/// 记一笔「这个 agent 刚打开了这份」。
///
/// `kind` 是前端从 `docInfo` 拿到的 viewer id 字符串（真相在 core 的表里，前端不自己判后缀）。
#[tauri::command]
pub fn record_doc_open(
    db: State<'_, TodoDb>,
    agent_id: String,
    path: String,
    kind: String,
    opened_at: i64,
) -> Result<(), String> {
    doc_history::record(db.get()?, &agent_id, &path, &kind, opened_at).map_err(|e| e.to_string())
}

/// 这个 agent 最近打开的文档，`opened_at` 倒序。
#[tauri::command]
pub fn recent_docs(
    db: State<'_, TodoDb>,
    agent_id: String,
    limit: i64,
) -> Result<Vec<DocHistoryEntry>, String> {
    doc_history::recent(db.get()?, &agent_id, limit).map_err(|e| e.to_string())
}

/// agent workspace 的绝对路径（在文件管理器里打开那个按钮用）。
///
/// ⚠️ **不判目录是否存在**：路径由 `Roots::workspace` 纯算出，存在性是界面该表达的
/// 状态（mock 环境和真环境不同）。硬在这里判，快通道和真环境会给出两种答案。
#[tauri::command]
pub fn agent_workspace_path(
    state: State<'_, crate::PlatformState>,
    agent: String,
) -> Result<String, String> {
    if agent.trim().is_empty() {
        return Err("还没有选中 agent".to_string());
    }
    Ok(state.roots.workspace(&agent).to_string_lossy().into_owned())
}
