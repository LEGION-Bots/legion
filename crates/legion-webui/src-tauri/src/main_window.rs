//! **把主窗口叫回用户面前**（unminimize → show → set_focus）。
//!
//! ## 为什么单独有这个模块（2026-12-23，煊报的 macOS bug）
//!
//! 关窗 = 隐藏到托盘（`tray::on_close`）。窗口一旦被 `hide()`（AppKit 的
//! `orderOut`），**系统不会替我们把窗口再显示出来** —— 点 Dock 图标时
//! macOS 只负责激活 App，然后走 `applicationShouldHandleReopen`：
//!
//! ```text
//! 点 Dock 图标
//!   → AppKit applicationShouldHandleReopen:hasVisibleWindows:
//!   → tao  Event::Reopen
//!   → Tauri RunEvent::Reopen
//!   → app.run 的回调（main.rs）
//! ```
//!
//! 之前 `app.run` 的回调只处理 `RunEvent::Exit`，这个事件被静默丢掉 ⇒
//! 点 Dock 什么都不会发生，只有托盘左键能 show 回来。Telegram 这类原生
//! App 在自己的 delegate 里把窗口重新抬出来，所以没这个毛病。
//!
//! ## 三个入口共用这一份
//!
//! | 入口 | 调用点 |
//! |---|---|
//! | 托盘左键（隐藏 → 显示） | `tray::toggle_main_window` |
//! | 第二个实例被单实例插件拦下 | `single_instance::reveal_existing_window` |
//! | macOS 点 Dock 图标 / `open -a legion` | `main.rs` 的 `RunEvent::Reopen` |
//!
//! ⚠️ **顺序 `unminimize → show → set_focus` 不能省、也不能被某一步的失败
//! 中断**：隐藏窗口只 `set_focus` 等于没做；最小化窗口只 `show` 只是把
//! 最小化窗口前置。每一步失败各自 eprintln 留证，然后继续后面的步骤。

use tauri::{AppHandle, Runtime};

/// 把主窗口还原、显示并前置。不 toggle —— 调用方决定「隐藏」那一半。
pub(crate) fn reveal_main_window<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager as _;
    let Some(window) = app.get_webview_window(crate::quit_guard::MAIN_WINDOW_LABEL) else {
        eprintln!(
            "[main-window] 找不到主窗口（label={}）",
            crate::quit_guard::MAIN_WINDOW_LABEL
        );
        return;
    };
    if let Err(e) = window.unminimize() {
        eprintln!("[main-window] 取消最小化失败：{e}");
    }
    if let Err(e) = window.show() {
        eprintln!("[main-window] 显示窗口失败：{e}");
    }
    if let Err(e) = window.set_focus() {
        eprintln!("[main-window] 前置窗口失败：{e}");
    }
}
