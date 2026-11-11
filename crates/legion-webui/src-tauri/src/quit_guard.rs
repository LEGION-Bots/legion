//! **退出确认** —— 拦 Cmd+Q，别让它把应用直接杀掉。
//!
//! ══════════════════════════════════════════════════════════════
//! 为什么必须住在 Rust 侧（前端接不住）
//! ══════════════════════════════════════════════════════════════
//!
//! macOS 上 **Cmd+Q 是「应用菜单」的快捷键，不是 webview 的键盘事件** ——
//! AppKit 在菜单层就把它吃掉，`keydown` 根本派发不到页面。
//!
//! ⇒ 前端 `addEventListener("keydown")` 收不到 Cmd+Q，**纯前端拦不住**。
//!
//! ## 那这个菜单是谁建的？
//!
//! 我们 `tauri.conf.json` 里没配菜单，`main.rs` 里也没建 —— 但 **Tauri 会自己建一个**：
//!
//! ```rust
//! // tauri-2.12.3/src/app.rs:2412
//! #[cfg(target_os = "macos")]
//! if self.menu.is_none() && self.enable_macos_default_menu {
//!   self.menu = Some(Box::new(|app_handle| crate::menu::Menu::default(app_handle)));
//! }
//! ```
//!
//! 而 `Menu::default()` 里就有 `PredefinedMenuItem::quit`（见 `menu/menu.rs:194`），
//! 在 macOS 上它绑的是 AppKit 的 `terminate:` selector —— **点了就进程退出，没有商量**。
//!
//! ══════════════════════════════════════════════════════════════
//! 做法：保留默认菜单，只换掉 Quit 那一项
//! ══════════════════════════════════════════════════════════════
//!
//! ⚠️ **不能整个菜单自己重建**：macOS 上 `Cmd+C` / `Cmd+V` / `Cmd+Z` 这些
//! **依赖 Edit 菜单里的菜单项存在**（系统把快捷键路由到菜单项，再由它转给 responder chain）。
//! 自己重建时漏掉任何一项，对应的系统快捷键就**静默失效** —— 那是比"多按一次确认"严重得多的事故。
//!
//! ⇒ 正确做法：`Menu::default()` 拿现成的，**只把 Quit 项换掉**，
//!   其它一字不动。新项的 accelerator 还是 `CmdOrCtrl+Q`，
//!   行为改成"先问一句"。
//!
//! ## ⚠️ 拦不住的那些退出路径（如实记下，别当成已解决）
//!
//! | 路径 | 拦住了吗 |
//! |---|---|
//! | **Cmd+Q / 菜单「退出 legion」** | ✅ 本模块干的 |
//! | Dock 图标右键 →「退出」 | ❌ 走 AppKit 的 terminate，不过菜单 |
//! | 系统关机 / 注销 | ❌ 同上 |
//! | `kill -TERM <pid>` | ❌ 信号，管不着 |
//! | 关窗口（Cmd+W / 红点） | ❌ 那是关窗，不是退出（见下） |
//!
//! ⚠️ 最后一行要澄清：**macOS 上关掉窗口 ≠ 退出应用**（应用还在 Dock 里）。
//! 所以「关窗确认」是另一个问题，不在本模块范围内。

use tauri::menu::{Menu, MenuItem, MenuItemKind};
use tauri::{AppHandle, Runtime};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

/// 我们自己的「退出」菜单项 id。`on_menu_event` 靠它认人。
///
/// ⚠️ 带 `legion-` 前缀：菜单 id 是**全局命名空间**，通用词（`quit` / `exit`）
/// 容易跟默认菜单里那些预定义项撞车。
pub const QUIT_MENU_ID: &str = "legion-quit-with-confirm";

/// 建菜单：拿 Tauri 的默认菜单，把 `Quit` 项换成「先确认再退出」。
///
/// 在 `tauri::Builder::menu(...)` 里调：
///
/// ```ignore
/// .menu(|app| quit_guard::build_menu(app))
/// ```
pub fn build_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let menu = Menu::default(app)?;

    /*
     * ⚠️ 找不到 Quit 项时**必须留痕**，不能静默放过。
     *
     * 后果是「用户以为有确认、其实 Cmd+Q 还是直接退」—— 假绿灯比红灯更危险。
     * Tauri 升级后默认菜单结构变了，就是这里会响。
     */
    if !swap_quit_item(app, &menu)? {
        eprintln!(
            "[legion] ⚠️ 默认菜单里没找到 Quit 项 —— Cmd+Q 仍是直接退出（退出确认没装上）。\
             多半是 Tauri 升级后菜单结构变了，检查 quit_guard::swap_quit_item。"
        );
    }

    Ok(menu)
}

/// 在菜单树里找到 `Quit` 预定义项，原位换成我们自己的项。
///
/// @returns 找到了并换掉了没。
///
/// ⚠️ **只往子菜单里找一层** —— 够用，而且是刻意的：
/// 默认菜单里 Quit 只出现在顶层子菜单里（macOS 的 `legion` 菜单、
/// Windows/Linux 的 `File` 菜单）。往深了扫会误伤「设置子菜单里某个叫 Quit xxx 的项」，
/// 那种误伤比找不到更难查。
fn swap_quit_item<R: Runtime>(app: &AppHandle<R>, menu: &Menu<R>) -> tauri::Result<bool> {
    for item in menu.items()? {
        let MenuItemKind::Submenu(sub) = item else {
            continue;
        };

        for (idx, child) in sub.items()?.iter().enumerate() {
            let MenuItemKind::Predefined(p) = child else {
                continue;
            };

            /*
             * ⚠️ 判据是 **text 以 "Quit" 开头**，不是 id。
             *
             * 原因：`PredefinedMenuItem` 的 id 是 muda 内部生成的，
             * 没暴露成公开常量；而 text 是稳定的 ——
             * muda 在 macOS 上写死 `format!("Quit {}", app_name())`
             * （`platform_impl/macos/mod.rs:364`），非 macOS 平台是本地化的 "Quit"。
             *
             * ⚠️ 代价如实说：如果以后 Tauri 把它改成中文「退出」，
             * 这个判据就失效 —— 那时 `build_menu` 会 eprintln 告警，不会静默。
             */
            let text = p.text().unwrap_or_default();
            if !text.starts_with("Quit") {
                continue;
            }

            sub.remove_at(idx)?;
            let ours = MenuItem::with_id(
                app,
                QUIT_MENU_ID,
                // 沿用默认的文案（macOS 上是 "Quit legion"）—— 别自己起名字，
                // 用户在这个位置的预期就是那一条。
                &text,
                true,
                // 跟默认 Quit 一样的键位：macOS → Cmd+Q，其他平台 → Ctrl+Q
                Some("CmdOrCtrl+Q"),
            )?;
            sub.insert(&ours, idx)?;
            return Ok(true);
        }
    }

    Ok(false)
}

/// 菜单事件入口 —— 在 `tauri::Builder::on_menu_event(...)` 里调。
///
/// ```ignore
/// .on_menu_event(|app, event| quit_guard::on_menu_event(app, event.id()))
/// ```
pub fn on_menu_event<R: Runtime>(app: &AppHandle<R>, id: &tauri::menu::MenuId) {
    if id != QUIT_MENU_ID {
        return;
    }

    /*
     * ⚠️ 用 `show(回调)` 而不是 `blocking_show()`。
     *
     * 这个回调跑在 **主线程**（macOS 的菜单事件是从 AppKit 的主 runloop 派发的），
     * `blocking_show()` 会在这里原地等用户点按钮 ⇒ **死锁**（主线程被占着，对话框画不出来）。
     *
     * `show()` 是"弹出来就返回"，结果走回调 —— 那才是对的。
     */
    let handle = app.clone();
    app.dialog()
        .message("确定要退出 legion 吗？")
        .title("退出 legion")
        .buttons(MessageDialogButtons::OkCancelCustom(
            "退出".to_string(),
            "取消".to_string(),
        ))
        .show(move |confirmed| {
            if confirmed {
                handle.exit(0);
            }
            // 取消 ⇒ 什么都不做。**不要**在这里做任何"恢复"动作 ——
            // 用户只是改了主意，应用状态本来就该原样待着。
        });
}
