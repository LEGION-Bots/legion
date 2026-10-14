// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! **legion 的壳** —— 只做「窗口 + IPC 转发」。
//!
//! ## ⚠️ 铁律（AGENTS.md §3）
//!
//! > `src-tauri/` **只放窗口 + IPC 转发**。业务逻辑一律不进壳。
//!
//! 平台的肉在 `legion-core`（**不依赖 tauri，能单跑**）。
//! 本文件只该做一件事：**把 core 的结果转给前端**。
//!
//! ides 的教训：壳里塞了 gateway/cloud/balance/provider… → `src-tauri` 3181 行
//! → 壳变"启动器" → 必须打包才能测。**别重犯。**

use legion_core::{default_profiles_root, AgentProfile, FsProfileStore, ProfileStore};

/// 骨架探针：验证前端 ↔ Rust IPC 链路通。
#[tauri::command]
fn greet(name: &str) -> String {
    format!("来自 Rust：你好，{name}！legion 骨架已就绪。")
}

/// 应用版本号 —— **App manager 的基础能力**（管家工作台工具面第一项）。
///
/// 版本号来源：本 crate 的 `CARGO_PKG_VERSION`（= `Cargo.toml` 的 version）。
#[tauri::command]
fn get_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// ⭐ **列出所有 agent** —— 扫 `~/.legion/profiles/` 发现（`legion-core`）。
///
/// ## 这个命令的形状
///
/// 它是**壳该做的样子**：**不含逻辑**，只是「叫 core 干活 + 把结果转出去」。
/// 一行业务判断都没有 —— 目录怎么扫、什么算 agent，全在 core 里（且已单测）。
///
/// ## 为什么返回一个结构体而不是裸数组
///
/// 因为**失败要能表达**。前端不该靠"空数组"猜"是没人还是读不了盘"。
/// （空数组 = **确实还没有 agent**，那是正常状态。）
#[derive(serde::Serialize)]
struct AgentsResult {
    agents: Vec<AgentProfile>,
    /// core 看到的 profiles 根目录 —— 界面上显示出来，方便人确认"它在看哪儿"
    root: String,
}

#[tauri::command]
fn list_agents() -> Result<AgentsResult, String> {
    let store = FsProfileStore::new(default_profiles_root());
    let agents = store.list().map_err(|e| e.to_string())?;
    Ok(AgentsResult {
        agents,
        root: store.root().display().to_string(),
    })
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![greet, get_version, list_agents])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
