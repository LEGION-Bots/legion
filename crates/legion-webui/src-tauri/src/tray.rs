//! **系统托盘**（2026-12-12，煊派单「托盘图标功能开发」方案第 1 条）。
//!
//! ══════════════════════════════════════════════════════════════
//! 它做什么
//! ══════════════════════════════════════════════════════════════
//!
//! | 动作 | 行为 |
//! |---|---|
//! | 关窗（红灯 / Alt+F4 / 任务栏关闭） | **隐藏到托盘**，应用继续跑（agent 不断片） |
//! | 左键点托盘图标 | 隐藏→显示 / 显示→前置（toggle） |
//! | 右键点托盘图标 | 弹菜单：「显示 / 隐藏 legion」+「退出 legion」 |
//! | 菜单「退出 legion」 | 走原来的确认 + drain + exit（真关闭） |
//!
//! ══════════════════════════════════════════════════════════════
//! ⚠️ 三条不能破的判据
//! ══════════════════════════════════════════════════════════════
//!
//! 1. **关窗=隐藏，只在托盘真的建起来之后才生效**（[`TRAY_READY`]）。
//!    建不起来（Linux 无 tray / 无桌面环境）时关窗**退回原来的确认退出** ——
//!    否则会出现「窗口关了、托盘也没有、只能杀进程」的孤儿应用。
//!    这个决策抽成纯函数 [`close_action`]，单测钉死。
//!
//! 2. **`show_menu_on_left_click(false)`** —— Tauri 默认左键会弹菜单（见
//!    `TrayIconBuilder::show_menu_on_left_click` 文档，默认 true），
//!    那样「左键显示窗口」会和菜单打架。关掉它，左键走图标事件，右键才弹菜单。
//!    ⚠️ Linux 上**根本不发 Click 事件**（Tauri 源码注释写明），
//!    所以菜单里必须有「显示 / 隐藏」项兜底 —— 那是 Linux 唯一能恢复窗口的入口。
//!
//! 3. **托盘实例必须活到进程结束** —— `TrayIcon` 一 drop，图标就从系统托盘消失。
//!    放进 [`TRAY`](`OnceLock`) 进程级单例，不用 `.manage()`（避开 state 白名单守卫）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Runtime, Wry};

use crate::quit_guard;

/// 托盘图标 id。用带前缀的常量，菜单事件靠 id 认人。
const TRAY_ID: &str = "legion-tray";
/// 菜单项 id —— 同样是全局命名空间，带 `legion-tray-` 前缀防撞车。
const TRAY_TOGGLE_ID: &str = "legion-tray-toggle";
const TRAY_QUIT_ID: &str = "legion-tray-quit";

/// 托盘**建成功了**吗。关窗行为的总闸（见判据 1）。
static TRAY_READY: AtomicBool = AtomicBool::new(false);

/// 托盘实例保活（见判据 3）。
static TRAY: OnceLock<TrayIcon<Wry>> = OnceLock::new();

/// 关窗这一下该做什么。
///
/// 抽成纯函数是为了单测能直接喂 `true/false`，不用真起一个托盘图标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// 隐藏到托盘，应用继续跑。
    Hide,
    /// 托盘不可用 ⇒ 退回原来的「确认 + drain + 退出」。
    ConfirmAndExit,
}

/// 关窗决策的**唯一判据**：托盘 ready 就隐藏，否则退回确认退出。
const fn close_action(tray_ready: bool) -> CloseAction {
    if tray_ready {
        CloseAction::Hide
    } else {
        CloseAction::ConfirmAndExit
    }
}

/// setup 里调一次，建托盘。失败不 panic：标记保持 false，关窗退回确认退出。
pub fn setup(app: &AppHandle<Wry>) {
    match build_tray(app) {
        Ok(tray) => {
            // ⚠️ 顺序：先存实例（保活），再置 ready。
            // 反过来的话，那一瞬间关窗会以为可以隐藏，而托盘图标还没就位。
            let _ = TRAY.set(tray);
            TRAY_READY.store(true, Ordering::SeqCst);
        }
        Err(e) => {
            // 日志走 eprintln（壳里没有 core 的 log bridge 在这里顺手可用），
            // 并且**如实**说清后果：关窗退回确认退出，不是静默降级。
            eprintln!("[tray] 托盘建不起来（{e}）—— 关窗退回「确认退出」，应用不会躲在后台");
        }
    }
}

/// 关窗请求入口 —— 由 `quit_guard::on_close_requested` 调用。
///
/// @returns 是否已处理（true = 隐藏了；false = 调用方应走原确认退出）。
/// 这样 `quit_guard` 不必认识 `tray` 的图标类型，只问一个 bool。
pub fn on_close<R: Runtime>(window: &tauri::Window<R>) -> bool {
    if close_action(TRAY_READY.load(Ordering::SeqCst)) != CloseAction::Hide {
        return false;
    }
    // ⚠️ hide 失败要如实报、且**不能**假装隐藏成功 —— 那样窗口还在、
    //    用户以为关了，而应用既不退出也不在托盘里（最坏的一种悬空）。
    //    失败就返回 false，让调用方走确认退出兜底。
    // ⚠️ 只 hide，不 minimize：hide() 已让窗口不可见并从任务栏消失。
    //    曾经想加 minimize 兜底「任务栏残影」，那是没证据的脑补；而且前身的
    //    #892 正是「隐藏态写了异常窗口状态 ⇒ 重启窗口变小」—— 别再引入多余状态变更。
    match window.hide() {
        Ok(()) => true,
        Err(e) => {
            eprintln!("[tray] 关窗隐藏失败（{e}）—— 退回确认退出");
            false
        }
    }
}

fn build_tray(app: &AppHandle<Wry>) -> tauri::Result<TrayIcon<Wry>> {
    // 图标：用已打包的 32x32（托盘标准尺寸，Windows 会自己缩放）。
    let icon = Image::from_bytes(include_bytes!("../icons/32x32.png"))?;

    let toggle = MenuItem::with_id(
        app,
        TRAY_TOGGLE_ID,
        "显示 / 隐藏 legion",
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, TRAY_QUIT_ID, "退出 legion", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&toggle, &quit])?;

    let tray = TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .menu(&menu)
        .tooltip("legion")
        // 判据 2：左键不弹菜单，只走图标点击（显示/隐藏）
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            // ⚠️ 这个 handler 对**所有**菜单事件都触发（含 mac 应用菜单）。
            // 只认我们自己的两个 id，其余（例如 quit_guard 的 QUIT_MENU_ID）一律放过，
            // 否则 mac 上点 Cmd+Q 会退出两次 / 触发两套逻辑。
            if event.id() == TRAY_TOGGLE_ID {
                toggle_main_window(app);
            } else if event.id() == TRAY_QUIT_ID {
                quit_guard::confirm_quit_and_exit(app, quit_guard::QuitReason::TrayMenu);
            }
        })
        .on_tray_icon_event(|tray, event| {
            // Linux 不发 Click 事件（Tauri 文档），这段在 Linux 上天然不跑 —— 靠菜单兜底。
            let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            else {
                return;
            };
            toggle_main_window(tray.app_handle());
        })
        .build(app)?;

    Ok(tray)
}

/// 显示/隐藏主窗口：隐藏则显示并前置，显示则隐藏。
///
/// ⚠️ 幂等细节：`show()` 之前先 `unminimize()` —— 最小化状态下只 show 会把
/// 一个最小化窗口前置，用户看到的是任务栏抖一下而不是界面回来。
fn toggle_main_window<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager as _;
    let Some(window) = app.get_webview_window(quit_guard::MAIN_WINDOW_LABEL) else {
        eprintln!(
            "[tray] 找不到主窗口（label={}）",
            quit_guard::MAIN_WINDOW_LABEL
        );
        return;
    };
    let visible = window.is_visible().unwrap_or(false);
    if visible {
        if let Err(e) = window.hide() {
            eprintln!("[tray] 隐藏窗口失败：{e}");
        }
    } else {
        if let Err(e) = window.unminimize() {
            eprintln!("[tray] 取消最小化失败：{e}");
        }
        if let Err(e) = window.show() {
            eprintln!("[tray] 显示窗口失败：{e}");
        }
        if let Err(e) = window.set_focus() {
            eprintln!("[tray] 前置窗口失败：{e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ 判据本体：托盘 ready ⇒ 隐藏；否则 ⇒ 确认退出。
    /// 改 `close_action` 必须让这两条之一红（这就是变异验证的靶子）。
    #[test]
    fn 托盘就绪则关窗隐藏() {
        assert_eq!(close_action(true), CloseAction::Hide);
    }

    #[test]
    fn 托盘没建起来则关窗退回确认退出() {
        assert_eq!(close_action(false), CloseAction::ConfirmAndExit);
    }

    /// 反向对照：两种状态必须给出**不同**动作 ——
    /// 防止有人把函数改成「永远 Hide」还让上面两条一起绿（不可能，但仍钉住意图）。
    #[test]
    fn 两种状态动作不同() {
        assert_ne!(close_action(true), close_action(false));
    }
}
