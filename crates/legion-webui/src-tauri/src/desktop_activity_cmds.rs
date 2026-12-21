//! 壳那一半：**电脑操控活跃检测**（#1688）。
//!
//! 状态（两个 deadline）住在 `legion_core::desktop_activity`（进程内原子量），
//! 壳这边只做四件事：
//!
//! | 事 | 在哪 |
//! |---|---|
//! | 启动时把阈值读进内存 | [`init`]（`setup` 里叫一次） |
//! | 全局鼠标钩子（用户动鼠标 ⇒ 续 `userDeadline`） | [`install_mouse_hook`]（Windows `WH_MOUSE_LL`）|
//! | 前端轮询的读数 | [`desktop_activity_status`] |
//! | 用户点「继续」/「×」 | [`desktop_activity_resume`] / [`desktop_activity_cancel`] |
//!
//! # 为什么不在这里做「发消息给 agent」
//!
//! 三个状态转换（蓝→绿 / 绿→蓝 / ×）的 `submit` 由**前端**在轮询看到的模式变化上做
//! （调已有的 `agentSubmitMessage` / `agentAbort` 命令）。壳这边不重复一份状态机 ——
//! 「谁在看着界面」只有一个（前端），两边都记「上一次是蓝还是绿」就会有两个答案。
//!
//! # ⚠️ 鼠标钩子只在「岛亮着」时算事
//!
//! 判据在 [`legion_core::desktop_activity::note_user_activity_if_lit`]：岛没亮（两个 deadline
//! 都过期）时鼠标动不算数 —— 否则平时一抖鼠标就给空闲 agent 发一条「用户正在操控电脑」，
//! 起一个 turn 烧 token。
//!
//! # ⚠️ 必须滤 `LLMHF_INJECTED`
//!
//! agent 自己的 enigo 移动（`SetCursorPos` / `SendInput`）也会进同一个钩子。
//! 不滤 ⇒ 「agent 每动一下 ⇒ 给自己发一条『用户正在操控电脑』」⇒ 立刻自锁。
//!
//! ⚠️ `SetCursorPos` 产生的移动带不带 `LLMHF_INJECTED` **还没真机验**（issue #1688
//! 「两个已知坑」第一条）。如果不带 ⇒ 这个钩子会把 agent 自己的移动当成用户接管。
//! 真机验收那一条（「agent 自己的 enigo 移动不会触发绿」）就是测这个。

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

/// 挂全局鼠标钩子（Windows `WH_MOUSE_LL`）。
///
/// 低层钩子是「在装它的那个线程的上下文里」被调的 ⇒ 得**起一个线程 + 跑消息循环**
/// （`GetMessageW` / `DispatchMessageW`），不能挂在没有消息循环的线程上。
#[cfg(windows)]
fn install_mouse_hook() {
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
        LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_MOUSEMOVE,
    };

    /// 钩子回调 —— **必须快**（它在系统把鼠标输入交给任何窗口之前跑）。
    unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && wparam.0 as u32 == WM_MOUSEMOVE {
            let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            // ⚠️ 合成/注入的事件（agent 的 enigo、各种自动化）带 LLMHF_INJECTED ⇒ 不算用户。
            if info.flags & LLMHF_INJECTED == 0 {
                let _ = da::note_user_activity_if_lit();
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
/// 指示条、拒门、`T` 过期这些都照常 —— 只少了「用户动鼠标 ⇒ 切绿」这一条。
#[cfg(not(windows))]
fn install_mouse_hook() {
    eprintln!(
        "[desktop-activity] 全局鼠标钩子只在 Windows 上实现（这一版）；\
         「用户动鼠标 ⇒ 接管」这一条不可用"
    );
}
