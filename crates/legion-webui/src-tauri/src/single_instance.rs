//! 单实例守卫 —— 同一台机器上只允许一个 legion 进程。
//!
//! ## 为什么需要（2026-12-12）
//!
//! 没有它时用户可以双开，而 legion 有大量**进程级独占**的东西：
//! iLink token 的轮询锁（`legion_ides::mail_lock`）、WebView2 用户目录、聊天库、
//! agent 泵。双开要么撞锁报错，要么两个实例各推一遍信 / 各起一遍 agent。
//! 单实例插件从源头挡掉，比在每一处各自加锁更彻底。
//!
//! ## 三条判据
//!
//! 1. **第二个实例被插件关掉，回调在第一个实例里跑** —— 这是 2.4.5 起的
//!    语义（changelog「second instance now allows the first instance to bring
//!    its window to the front before exiting」）。所以回调里拿到的是**第一个**
//!    实例的 AppHandle，前置它的窗口才有意义。
//!
//! 2. **回调必须 unminimize + show + set_focus，不能只 set_focus**（
//!    [`reveal_existing_window`]）—— 因为 2026-12-12 起关窗=隐藏到托盘
//!    （见 `tray.rs`）。官方示例的 `set_focus()` 针对「窗口还在、只是没焦点」，
//!    而 legion 的窗口**根本是隐藏的**：只给焦点，用户看到的是什么都没发生。
//!
//! 3. **逃生舱：隔离验证实例不受单实例限制**（[`should_enforce_single_instance`]）。
//!    `tauri-shell-cdp-verify` 靠三个环境变量开第二个隔离实例验真壳，其中
//!    `WEBVIEW2_USER_DATA_FOLDER` 是必需的（缺了 WebView2 直接 `0x8007139F` 崩）。
//!    一刀切上单实例会废掉这套验真壳的方法论 —— 那比双开本身更贵。正常用户
//!    不会设这个变量，所以逃生舱只影响自动化验证。

use tauri::{AppHandle, Runtime};

/// 隔离验证实例的判据变量。与 `tauri-shell-cdp-verify` skill 的三个变量一致。
pub(crate) const WEBVIEW2_DATA_DIR_ENV: &str = "WEBVIEW2_USER_DATA_FOLDER";

/// 是否要上单实例限制。**纯函数**，判据本体，供单测与变异验证直接喂值。
///
/// 设了 WebView2 数据目录 = 这是一个隔离的验证实例 ⇒ 放行多开；
/// 没设 = 正常用户 ⇒ 启用单实例。
pub(crate) const fn should_enforce_single_instance(has_isolated_webview2_dir: bool) -> bool {
    !has_isolated_webview2_dir
}

/// 从进程环境读逃生舱判据，交给纯函数。
/// 壳里只有这里读这个 env —— 判据集中在一处，别处别再各读一遍。
pub(crate) fn enforce_from_env() -> bool {
    let isolated = std::env::var_os(WEBVIEW2_DATA_DIR_ENV).is_some();
    should_enforce_single_instance(isolated)
}

/// 第二个实例被拦下时，把**第一个实例**的主窗口叫到用户面前。
///
/// ⚠️ 三段顺序不能省（理由见模块判据 2）：
/// `unminimize` → `show` → `set_focus`。隐藏窗口只 set_focus 等于没做。
/// label 复用 `quit_guard::MAIN_WINDOW_LABEL`，与托盘保持同一个事实源。
pub(crate) fn reveal_existing_window<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager as _;
    let Some(window) = app.get_webview_window(crate::quit_guard::MAIN_WINDOW_LABEL) else {
        eprintln!(
            "[single-instance] 第二个实例被拦下，但第一个实例找不到主窗口（label={}）",
            crate::quit_guard::MAIN_WINDOW_LABEL
        );
        return;
    };
    // 每一步都不让失败中断后面 —— 前置窗口是尽力而为，不该因为某一步
    // 平台不支持就把另外两步也跳过（真机上每一步的失败各自 eprintln 留证）。
    if let Err(e) = window.unminimize() {
        eprintln!("[single-instance] 取消最小化失败：{e}");
    }
    if let Err(e) = window.show() {
        eprintln!("[single-instance] 显示窗口失败：{e}");
    }
    if let Err(e) = window.set_focus() {
        eprintln!("[single-instance] 前置窗口失败：{e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ 判据本体：正常实例（没设隔离目录）要上单实例锁。
    #[test]
    fn 正常实例启用单实例锁() {
        assert!(should_enforce_single_instance(false));
    }

    /// ⭐ 逃生舱：隔离验证实例放行多开。
    #[test]
    fn 隔离验证实例跳过单实例锁() {
        assert!(!should_enforce_single_instance(true));
    }

    /// 反向对照：两种输入必须给出相反结果 —— 防止有人把函数改成恒 true/恒 false
    /// 还让上面两条一起绿（变异验证的靶子）。
    #[test]
    fn 两种实例判据相反() {
        assert_ne!(
            should_enforce_single_instance(false),
            should_enforce_single_instance(true)
        );
    }
}
