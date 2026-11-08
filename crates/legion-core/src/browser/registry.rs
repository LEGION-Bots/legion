//! ⭐ **我们 spawn 的浏览器进程的登记表**。
//!
//! ## 为什么需要它
//!
//! 我们拉起的是**独立进程**（不是我们自己的线程）。不登记就会出三个问题：
//!
//! | 问题 | 现象 |
//! |---|---|
//! | **不 `wait`** | 进程退出后变**僵尸**（`<defunct>`），直到 legion 自己退出 |
//! | **退出时不清理** | legion 关了，Edge 窗口还留着 ⇒ 用户机器上堆**孤儿进程** |
//! | 用户自己关窗口 | 我们的 `close()` 不会被调 ⇒ 临时 profile 目录残留 |
//!
//! ## 设计：`Child` 的所有权住在这里（单一所有权）
//!
//! `OpenedBrowser` 只是个**句柄**（带 `cdp_port` 做 key），真正的 `Child` 在这个表里。
//! 这样：
//! - 只有一个地方能 `wait`（避免 double-wait）
//! - `close()` 按 port 找到它、kill、`wait`、删 profile、移除
//! - 进程内状态 ⇒ 符合 AGENTS.md「读平台状态的一方必须在进程内」
//!
//! ## 退出时怎么办
//!
//! 宿主（Tauri 壳）在 `RunEvent::ExitRequested` 时调一次 [`close_all`]。
//! ⚠️ **壳里不许写清理逻辑** —— 只准调这个函数（壳归壳）。

use std::path::PathBuf;
use std::process::Child;
use std::sync::{Mutex, OnceLock};

use crate::spawn::ProcessGroup;

/// 一个我们 spawn 的浏览器。
struct Spawned {
    child: Child,
    /// ⭐ **整树回收护栏**（2026-11-08，#70）。
    ///
    /// 原来只有 `child`，靠 `terminate()` 里的 `kill` / `taskkill /T` 收尾。
    /// 那有个**覆盖不到的场景**：**legion 自己崩溃/被杀**时 `terminate()`
    /// 根本不会跑，Edge 整棵树（主进程 + renderer + gpu…）全留在用户机器上。
    ///
    /// 挂上 `ProcessGroup` 之后（Windows = Job + `KILL_ON_JOB_CLOSE`），
    /// 我们的句柄随进程消失 ⇒ 内核替我们收尸。
    ///
    /// ⚠️ 它**不替代** `terminate()`：正常关闭仍走「先请它退 → 等落盘 → 强杀」，
    /// 那套有 profile 落盘的时序考虑。护栏是**兜底**，不是主路径。
    group: ProcessGroup,
    /// CDP 端口（当 key 用 —— `OpenedBrowser` 里也有这个）
    port: u16,
    profile: PathBuf,
    temp_profile: bool,
}

fn table() -> &'static Mutex<Vec<Spawned>> {
    static T: OnceLock<Mutex<Vec<Spawned>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(Vec::new()))
}

/// 登记一个刚 spawn 的浏览器（`open()` 里调）。
pub(super) fn register(
    child: Child,
    group: ProcessGroup,
    port: u16,
    profile: PathBuf,
    temp_profile: bool,
) {
    let mut t = table().lock().expect("browser 登记表锁中毒");
    // 顺手回收已经自己退出的（用户手动关窗口的情况）
    reap_locked(&mut t);
    t.push(Spawned {
        child,
        group,
        port,
        profile,
        temp_profile,
    });
}

/// 关掉指定端口的浏览器：kill → `wait` → 删临时 profile → 从表里移除。
///
/// 返回 `true` = 表里**有**这一条并且处理了（不管进程本来死没死）。
pub(super) fn close_by_port(port: u16) -> bool {
    let mut t = table().lock().expect("browser 登记表锁中毒");
    let Some(idx) = t.iter().position(|s| s.port == port) else {
        return false; // 不是我们 spawn 的（或者是重复 close）
    };
    let mut s = t.remove(idx);
    drop(t); // 先把锁放掉，kill/wait 可能慢

    terminate(&mut s);
    true
}

/// ⭐ **退出时清理**：把所有我们 spawn 的浏览器关掉。
///
/// 返回关掉了几个。
///
/// ⚠️ 由宿主在退出流程里调用**一次**。重复调用是安全的（表空了就是 0）。
pub fn close_all() -> usize {
    let drained: Vec<Spawned> = {
        let mut t = table().lock().expect("browser 登记表锁中毒");
        std::mem::take(&mut *t)
    };
    let n = drained.len();
    for mut s in drained {
        terminate(&mut s);
    }
    n
}

/// 回收已经自己退出的（不关活着的）。
///
/// 用途：用户自己点了窗口的 ✕ ⇒ 进程没了，但它的临时 profile 还在。
/// 下次 `register` 时顺带清理，避免长期运行积累。
fn reap_locked(t: &mut Vec<Spawned>) {
    let mut i = 0;
    while i < t.len() {
        let exited = matches!(t[i].child.try_wait(), Ok(Some(_)));
        if exited {
            let s = t.remove(i);
            if s.temp_profile {
                let _ = std::fs::remove_dir_all(&s.profile);
            }
            // ⚠️ 这里 child 已经被 try_wait 回收（不留僵尸）
        } else {
            i += 1;
        }
    }
}

/// kill + `wait`（必须 wait，否则变僵尸）+ 删临时 profile。
fn terminate(s: &mut Spawned) {
    // 先试优雅关闭：SIGTERM（macOS/Linux）
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("kill")
            .arg(s.child.id().to_string())
            .status();
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &s.child.id().to_string(), "/T"])
            .status();
    }

    // 给它一点时间自己退（Edge 要落盘 profile）
    for _ in 0..20 {
        if matches!(s.child.try_wait(), Ok(Some(_))) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    // 还在 ⇒ 强杀**整棵树**
    if matches!(s.child.try_wait(), Ok(None)) {
        // ⭐ 有护栏 ⇒ 整树（unix `kill(-pgid)` / windows 关 job handle）
        s.group.kill();
        // 降级：没护栏（Windows 上句柄拿不到、或 job 挂载失败）时至少杀掉主进程
        if !s.group.is_supported() {
            let _ = s.child.kill();
        }
    }
    // ⭐ **必须 wait** —— 否则子进程变僵尸挂在 legion 名下
    let _ = s.child.wait();

    // ⚠️ **`wait()` 之后不许再碰 `group`**：
    //    unix 上子进程被回收后，它的 pgid 可能被系统**复用**给新进程组，
    //    这时候再 `kill(-pgid)` 就是杀别人。护栏的生命周期必须收在 `wait` 之前。
    //    （上面那次 `group.kill()` 发生在 child 还活着时，pgid 有效。）

    if s.temp_profile {
        // 浏览器刚退出时还在写文件，稍等一下
        for _ in 0..10 {
            if std::fs::remove_dir_all(&s.profile).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

/// 现在登记着几个（调试 / 测试用）。
pub fn count() -> usize {
    table().lock().expect("browser 登记表锁中毒").len()
}

// ⚠️ **这里故意没有"清扫残留"的逻辑**（2026-10-17 煊定）。
//
// 试过一轮（扫临时目录 + 杀没人用的进程 + 删目录），结论是**不值得**：
// 浏览器窗口是用户看得见的东西，他自己会关；残留目录也就是 /tmp 里几个文件夹，
// 系统会清。为这个维护一套"判断谁在用"的逻辑 = 复杂度换不来对应收益。
//
// ⚠️ 但**下面的 `terminate` 里必须 `wait`** —— 那是**不产生**僵尸，
//    不是"产生后清理"。两码事，成本只是一次系统调用。

// ⚠️ 测试放这里而不是 `tests/`：要调 `register` / `close_by_port`（内部函数）。
//    把它们变 pub 只为测试 = 给外部开一个不该开的口子。
#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
