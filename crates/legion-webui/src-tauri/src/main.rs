// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![greet, get_version])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
