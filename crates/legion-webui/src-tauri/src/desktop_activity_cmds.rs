//! 壳那一半：**电脑操控活跃检测**（#1688）。
//!
//! 状态（两个 deadline）住在 `legion_core::desktop_activity`（进程内原子量），
//! 壳这边只做四件事：
//!
//! | 事 | 在哪 |
//! |---|---|
//! | 启动时把阈值读进内存 | [`init`]（`setup` 里叫一次） |
//! | 全局鼠标钩子（按鼠标键 ⇒ 触发接管；绿时移动 ⇒ 续命） | [`install_mouse_hook`]（Windows `WH_MOUSE_LL`）|
//! | 前端轮询的读数 | [`desktop_activity_status`] |
//! | 用户点「继续」/「×」 | [`desktop_activity_resume`] / [`desktop_activity_cancel`] |
//!
//! # 为什么不在这里做「发消息给 agent」
//!
//! 三个状态转换（蓝→绿 / 绿→蓝 / ×）的 `submit` 由**前端**在轮询看到的模式变化上做
//! （调已有的 `agentSubmitMessage` / `agentAbort` 命令）。壳这边不重复一份状态机 ——
//! 「谁在看着界面」只有一个（前端），两边都记「上一次是蓝还是绿」就会有两个答案。
//!
//! # ⚠️ 接管触发是「鼠标键按下」，不是「鼠标移动」（煊 2026-12-28 拍板）
//!
//! 以前：`WM_MOUSEMOVE` + 岛亮着 ⇒ 续 `userDeadline` —— 手搁在鼠标上抖一下就把操控抢走（太容易误触）。
//! 现在：
//!
//! - **按鼠标键**（左 / 右 / 中 / 侧键，`WM_*BUTTONDOWN`）⇒ [`desktop_activity::note_user_takeover_if_lit`]
//!   （岛亮着才算：岛没亮时点一下不能平白起一个 turn）
//! - **鼠标移动**（`WM_MOUSEMOVE`）⇒ [`desktop_activity::note_user_move_if_green`]
//!   （**只在已经绿**时续命；蓝亮着时移动不算）
//! - 滚轮（`WM_*WHEEL`）⇒ 不算（最容易手滑）
//!
//! # ⚠️ 必须滤 `LLMHF_INJECTED`
//!
//! agent 自己的 enigo 点击 / 移动（`SendInput`）也会进同一个钩子。
//! 不滤 ⇒ 「agent 每动一下 ⇒ 给自己发一条『用户正在操控电脑』」⇒ 立刻自锁。
//!
//! ⚠️ `SetCursorPos` 产生的移动带不带 `LLMHF_INJECTED` **还没真机验**（issue #1688
//! 「两个已知坑」第一条）。#1688 真机只验过 agent 的**移动**不切绿（当时触发也是移动）；
//! 现在触发是**点击** ⇒ 「agent 自己的点击不切绿」要补一条真机验证。

use legion_core::desktop_activity as da;

/// 启动时调一次（`setup` 里）。
///
/// 1. 把 `preferences.json` 里的阈值读进内存（缺键 / 坏值 ⇒ 缺省 30）；
/// 2. 挂全局鼠标钩子。
///
/// 阈值要在这儿读是因为**执行体不读盘**：`desktop_tool` 的拒门只读内存里那份 TTL，
/// 壳启动时写一次 + 改档位时（`set_desktop_activity_ttl_secs`）再写。
pub fn init() {
    let root = legion_core::paths::Roots::detect().data().to_path_buf();
    let secs = match legion_core::preferences::load(&root) {
        Ok(Some(p)) => p.desktop_activity_ttl_secs.unwrap_or(da::DEFAULT_TTL_SECS),
        // 文件不存在 / 读坏了 ⇒ 用缺省（读坏了的那一份 `read_preferences` 会报，这里不重复报）
        _ => da::DEFAULT_TTL_SECS,
    };
    da::set_ttl_secs(secs);
    install_mouse_hook();
}

/// 前端轮询：`ActivitySnapshot { agentId, ttlSecs, agentRemainingMs, userRemainingMs }`。
///
/// 前端拿 `ttlSecs` 当分母算 `--p`，然后在本地按 rAF 递减 —— 所以 500ms 一次的轮询
/// 也够顺（进度不靠轮询的频率）。
#[tauri::command]
pub fn desktop_activity_status() -> da::ActivitySnapshot {
    da::snapshot()
}

/// 用户点了绿条上的「继续」（recovery）⇒ 立刻把接管放掉（下个 tick 就回蓝）。
///
/// ⚠️ 只是清 `userDeadline`；「已经告知 agent 用户归还了操控」那条消息是前端发的
/// （同一个 tick 里，看到 green→blue 就 `agentSubmitMessage`）。
#[tauri::command]
pub fn desktop_activity_resume() {
    da::clear_user_activity();
}

/// 用户点了「×」（取消控制）⇒ 两个 deadline 都清，条立刻消失。
///
/// ⚠️ `agent_abort` 是前端另调的（`agentAbort`）：壳这边只管把指示条的时间戳清掉。
/// 顺序：先 abort 再清（否则清完那一瞬 agent 还能再调一次 desktop 把它顶回来）。
#[tauri::command]
pub fn desktop_activity_cancel() {
    da::clear_all();
}

/// 一条鼠标消息该算什么（纯函数 —— 钩子里只读 `wparam` / `LLMHF_INJECTED`，判据留在可单测的地方）。
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MouseAction {
    /// 鼠标按键按下（左/右/中/侧）—— 「接管」的**唯一触发**。
    TakeOver,
    /// 鼠标移动 —— 只在**已经绿**时续命。
    RenewWhileGreen,
    /// 别的（滚轮、注入事件）—— 不算用户。
    Ignore,
}

/// `injected` = `LLMHF_INJECTED` 置位（agent 的 enigo / 自动化）⇒ 永远不算用户。
#[cfg(windows)]
fn classify_mouse_event(msg: u32, injected: bool) -> MouseAction {
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_XBUTTONDOWN,
    };
    if injected {
        return MouseAction::Ignore;
    }
    match msg {
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => MouseAction::TakeOver,
        WM_MOUSEMOVE => MouseAction::RenewWhileGreen,
        _ => MouseAction::Ignore,
    }
}

/// 挂全局鼠标钩子（Windows `WH_MOUSE_LL`）。
///
/// 低层钩子是「在装它的那个线程的上下文里」被调的 ⇒ 得**起一个线程 + 跑消息循环**
/// （`GetMessageW` / `DispatchMessageW`），不能挂在没有消息循环的线程上。
#[cfg(windows)]
fn install_mouse_hook() {
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
        LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL,
    };

    /// 钩子回调 —— **必须快**（它在系统把鼠标输入交给任何窗口之前跑）。
    unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            match classify_mouse_event(wparam.0 as u32, info.flags & LLMHF_INJECTED != 0) {
                MouseAction::TakeOver => {
                    let _ = da::note_user_takeover_if_lit();
                }
                MouseAction::RenewWhileGreen => {
                    let _ = da::note_user_move_if_green();
                }
                MouseAction::Ignore => {}
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }

    let spawned = std::thread::Builder::new()
        .name("desktop-mouse-hook".into())
        .spawn(|| unsafe {
            // ⚠️ `hmod = None`：低层钩子（`WH_MOUSE_LL`）在**装它的那个线程的上下文里**被调，
            //    钩子过程就在当前可执行文件里 —— 不需要 DLL 模块句柄。
            match SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), None, 0) {
                Ok(hook) => {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    let _ = windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx(hook);
                }
                Err(e) => {
                    eprintln!("[desktop-activity] 全局鼠标钩子挂不上（用户接管检测不可用）：{e}")
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("[desktop-activity] 鼠标钩子线程起不来：{e}");
    }
}

/// 非 Windows：这一版还没实现（macOS 要走 `CGEventTap`）。
///
/// 指示条、拒门、`T` 过期这些都照常 —— 只少了「用户点鼠标 ⇒ 切绿」这一条。
#[cfg(not(windows))]
fn install_mouse_hook() {
    eprintln!(
        "[desktop-activity] 全局鼠标钩子只在 Windows 上实现（这一版）；\
         「用户点鼠标 ⇒ 接管」这一条不可用"
    );
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_XBUTTONDOWN,
    };

    /// 钩子判据：**按键按下 ⇒ 接管**；移动 ⇒ 只续绿；注入 / 滚轮 / 其它 ⇒ 不算。
    #[test]
    fn 鼠标事件分类() {
        for msg in [
            WM_LBUTTONDOWN,
            WM_RBUTTONDOWN,
            WM_MBUTTONDOWN,
            WM_XBUTTONDOWN,
        ] {
            assert_eq!(
                classify_mouse_event(msg, false),
                MouseAction::TakeOver,
                "{msg:#x} 该触发接管"
            );
            assert_eq!(
                classify_mouse_event(msg, true),
                MouseAction::Ignore,
                "注入的 {msg:#x} 不算用户"
            );
        }
        assert_eq!(
            classify_mouse_event(WM_MOUSEMOVE, false),
            MouseAction::RenewWhileGreen,
            "移动只续绿，不触发"
        );
        assert_eq!(
            classify_mouse_event(WM_MOUSEMOVE, true),
            MouseAction::Ignore,
            "注入的移动不算用户"
        );
        assert_eq!(
            classify_mouse_event(WM_MOUSEWHEEL, false),
            MouseAction::Ignore,
            "滚轮不算"
        );
        assert_eq!(classify_mouse_event(0, false), MouseAction::Ignore);
    }
}
