//! ⭐ **开机自启动**（#1719）—— 设置 → 通用 最顶上第一张卡的「开 / 关」。
//!
//! # 真值在系统，不在 `preferences.json`
//!
//! 这里**没有**一个 preferences 字段。开关回显读的是 `autolaunch().is_enabled()` ——
//! 也就是系统里**实际**有没有这条自启项（煊 2026-12-21 验收判据：在任务管理器的
//! 「启动」里手动禁掉，回来要显示「关」）。
//!
//! - Windows：`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 的 `legion` 值
//!   **且** `...\Explorer\StartupApproved\Run` 的启用标记没被关掉
//!   （`auto-launch` 0.6.1 的 `is_enabled()` 两处都读 —— 见 `auto-launch/src/windows.rs`）
//! - macOS：`~/Library/LaunchAgents/<name>.plist`（默认 LaunchAgent，煊 2026-12-21 拍板）
//! - Linux：`~/.config/autostart/<name>.desktop`
//!
//! ⇒ 两条好处：没有第二份能漂的状态；默认关 = 系统里本来就没条目 = `is_enabled()` 本来就是 false。
//!
//! # 写只走官方插件（`tauri-plugin-autostart` 2.7.0）
//!
//! 不手写注册表：插件 2.x 已处理 Windows「本来就禁用时 disable 抛 NotFound」的坑。
//! app 名用插件的默认（`app.package_info().name` = `legion`），条目名要跟用户看到的一致。
//!
//! # ⚠️ dev（debug 构建 / 隔离验证实例）不许往系统里写
//!
//! 判据在 [`may_touch_system`]：debug 构建一开就写，会把用户的自启项指向
//! `target/debug/legion.exe`（那个 exe 过两天就没了）。隔离验证实例同理 ——
//! 它用的是拷贝出去的测试 exe，不该改写用户机器的自启归属。
//! 逃生舱 [`FORCE_ENV`] 只在真机验证时用。
//!
//! # 启动时对齐（升级 / 挪位置）
//!
//! [`setup`] 里：系统里**开着** ⇒ 用当前 exe 路径重写一遍（旧的死路径被修掉）；
//! 系统里**关着** ⇒ 什么都不做 —— 用户在任务管理器里禁用的不能被我们反手打开。

use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;

/// 验证用逃生舱：设了就让 debug / 隔离实例也能读写系统自启项。
/// 只在真机验「开 → 注册表出现 / 关 → 消失」时用，别在用户机器上留。
pub(crate) const FORCE_ENV: &str = "LEGION_AUTOSTART_FORCE";

/// dev 构建点开关时给前端的拒绝理由（要能看懂，不是一句「失败」）。
pub(crate) const DEV_REFUSAL: &str = "这是开发构建，不会往系统里写自启项（安装版才有）";

/// 这个进程能不能读写系统自启项。
///
/// | 场景 | 能？ | 为什么 |
/// |---|---|---|
/// | release 正常实例 | ✅ | 用户装的那个 |
/// | debug 构建（dev） | ❌ | 会把自启项指向 `target/debug/legion.exe` |
/// | 隔离验证实例 | ❌ | 测试副本不该改写用户机器的自启归属（同 `single_instance` 的逃生舱） |
///
/// 显式设 [`FORCE_ENV`] 时覆盖上面两条（[`may_touch`]）。
pub(crate) const fn may_touch_system(is_debug: bool, is_isolated: bool) -> bool {
    !is_debug && !is_isolated
}

fn is_isolated_instance() -> bool {
    std::env::var_os(crate::single_instance::WEBVIEW2_DATA_DIR_ENV).is_some()
}

/// 这个进程实际能不能动系统自启项（带逃生舱）。
fn may_touch() -> bool {
    std::env::var_os(FORCE_ENV).is_some()
        || may_touch_system(cfg!(debug_assertions), is_isolated_instance())
}

/// 启动时要不要把那条自启项重写到当前 exe 路径。
///
/// 开着 ⇒ 要（升级 / 挪位置后旧路径就悬空了）；
/// 关着 ⇒ 不要（任务管理器里被用户禁用 / 用户压根没开 —— 都不能反手给他打开）。
pub(crate) const fn should_refresh_on_startup(is_enabled: bool, may_touch: bool) -> bool {
    is_enabled && may_touch
}

/// 在 `.setup()` 里调一次（插件已经初始化过 —— 它在 `Builder` 上注册，早于 setup）。
pub(crate) fn setup(app: &AppHandle) {
    if !may_touch() {
        return;
    }
    let mgr = app.autolaunch();
    match mgr.is_enabled() {
        Ok(enabled) => {
            if should_refresh_on_startup(enabled, true) {
                if let Err(e) = mgr.enable() {
                    eprintln!("[autostart] 启动时对齐自启项失败（下次点开关会再试）：{e}");
                }
            }
        }
        Err(e) => eprintln!("[autostart] 读系统自启状态失败：{e}"),
    }
}

/// 前端读开关回显：**系统里实际有没有**。
///
/// dev 构建固定回 `false`（也不读系统 —— 免得把安装版那条条目显示给 dev 界面看，
/// 用户一点「关」却因为 dev 不写而被拒，界面自相矛盾）。
#[tauri::command]
pub fn autostart_status(app: AppHandle) -> Result<bool, String> {
    if !may_touch() {
        return Ok(false);
    }
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

/// 点「开 / 关」：写系统自启项，**然后回读** `is_enabled()` 当返回值。
///
/// ⚠️ 回读而不是「写完就返回传进来的值」：写完系统里到底什么样只有再读一次才知道
/// （判据同 `set_mail_attach_keep_days` / `set_notify_on_done`：返回值 = 实际落下的值）。
#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> Result<bool, String> {
    if !may_touch() {
        return Err(DEV_REFUSAL.to_string());
    }
    let mgr = app.autolaunch();
    if enabled {
        mgr.enable().map_err(|e| e.to_string())?;
    } else {
        mgr.disable().map_err(|e| e.to_string())?;
    }
    mgr.is_enabled().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_正常实例能动系统自启项() {
        assert!(may_touch_system(false, false));
    }

    #[test]
    fn debug_构建不碰系统自启项() {
        assert!(!may_touch_system(true, false));
    }

    #[test]
    fn 隔离验证实例不碰系统自启项() {
        assert!(!may_touch_system(false, true));
    }

    /// 反向对照：两条判据各自都要有区分力（防有人把函数改成恒 true 还让上面三条一起绿）。
    #[test]
    fn 两条判据各自有区分力() {
        assert_ne!(
            may_touch_system(false, false),
            may_touch_system(true, false)
        );
        assert_ne!(
            may_touch_system(false, false),
            may_touch_system(false, true)
        );
    }

    /// 启动对齐：开着才重写；关着不碰（不能把用户在任务管理器里禁用的反手打开）。
    #[test]
    fn 启动对齐只在开着时做且要能动系统() {
        assert!(should_refresh_on_startup(true, true));
        assert!(!should_refresh_on_startup(false, true), "关着就别碰");
        assert!(
            !should_refresh_on_startup(true, false),
            "dev / 隔离实例不能动"
        );
    }

    /// 反向对照：`should_refresh_on_startup` 的两个参数都要有区分力。
    #[test]
    fn 启动对齐两个参数各自有区分力() {
        assert_ne!(
            should_refresh_on_startup(true, true),
            should_refresh_on_startup(false, true)
        );
        assert_ne!(
            should_refresh_on_startup(true, true),
            should_refresh_on_startup(true, false)
        );
    }
}
