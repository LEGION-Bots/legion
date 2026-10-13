// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// 骨架探针：验证前端 ↔ Rust IPC 链路通。
#[tauri::command]
fn greet(name: &str) -> String {
    format!("来自 Rust：你好，{name}！legion 骨架已就绪。")
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![greet])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
