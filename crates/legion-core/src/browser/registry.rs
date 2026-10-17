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

use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Mutex, OnceLock};

/// 一个我们 spawn 的浏览器。
struct Spawned {
    child: Child,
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
pub(super) fn register(child: Child, port: u16, profile: PathBuf, temp_profile: bool) {
    let mut t = table().lock().expect("browser 登记表锁中毒");
    // 顺手回收已经自己退出的（用户手动关窗口的情况）
    reap_locked(&mut t);
    t.push(Spawned {
        child,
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

    // 还在 ⇒ 强杀
    if matches!(s.child.try_wait(), Ok(None)) {
        let _ = s.child.kill();
    }
    // ⭐ **必须 wait** —— 否则子进程变僵尸挂在 legion 名下
    let _ = s.child.wait();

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

/// ⭐ **启动时清扫上次异常退出留下的孤儿**。
///
/// ## 为什么需要（2026-10-17，搜出来的一条硬道理）
///
/// > The structural problem isn't "my cleanup is wrong."
/// > **It's "I'm the wrong place to do cleanup."**
/// > — 父侧补丁打不过 SIGKILL / 崩溃 / 断电 / AppKit 直接收摊。
///
/// 父侧能覆盖的只有**正常退出**（`ExitRequested`）。剩下的路必须换思路：
///
/// ## ⭐ 用"磁盘标记"代替"运行时父子关系"
///
/// 每个浏览器都有独立 profile 目录（`legion-browser-*`），
/// 而**正常退出时我们会把它删掉** ⇒
/// **启动时还看得到残留 ⇒ 上次一定是异常退出的** ⇒ 可以放心清。
///
/// 这样覆盖了 `ExitRequested` 到不了的所有情况（SIGKILL / 崩溃 / 断电 / 强关机），
/// 而且**不依赖任何信号**。
///
/// ## 做什么
///
/// 1. 扫临时目录里的 `legion-browser-*`
/// 2. 里面有 `.owner`（记录 pid）且那个**进程还活着** ⇒ 是当前另一个实例的，**别动**
///    （多实例场景：用户可能开了两个 legion）
/// 3. 否则 ⇒ 杀掉占用这个目录的进程 + 删目录
///
/// 返回清理了几个。
pub fn sweep_stale() -> usize {
    let Some(tmp) = temp_dir() else {
        return 0;
    };
    let Ok(entries) = std::fs::read_dir(&tmp) else {
        return 0;
    };

    let mut cleaned = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !name.starts_with(PROFILE_PREFIX) {
            continue;
        }

        // 有活着的 owner ⇒ 是别的实例在用，别碰
        if let Some(pid) = read_owner_pid(&path) {
            if pid_alive(pid) {
                continue;
            }
        }

        // 杀掉还在用这个 profile 的浏览器进程（孤儿）
        kill_processes_using(&path);
        // 删目录（可能被占用，多试几次）
        for _ in 0..10 {
            if std::fs::remove_dir_all(&path).is_ok() || !path.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        cleaned += 1;
    }
    cleaned
}

/// profile 目录的前缀（跟 `launch.rs` 建临时目录时用的保持一致）。
const PROFILE_PREFIX: &str = "legion-browser-";

/// owner 文件：记录"谁建的"。用于多实例场景区分。
const OWNER_FILE: &str = ".owner";

fn temp_dir() -> Option<PathBuf> {
    Some(std::env::temp_dir())
}

/// 写 owner 标记（`open()` 建完 profile 后调）。
pub(super) fn mark_owner(profile: &Path) {
    let _ = std::fs::write(profile.join(OWNER_FILE), std::process::id().to_string());
}

fn read_owner_pid(profile: &Path) -> Option<u32> {
    std::fs::read_to_string(profile.join(OWNER_FILE))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}")])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()))
            .unwrap_or(false)
    }
}

/// 杀掉所有用这个 profile 目录的进程。
///
/// ⚠️ 用 `ps` 扫命令行而不是记 pid —— 浏览器的 helper 进程是它自己 fork 的，
///    我们只知道主进程 pid，helper 得靠命令行里的 `--user-data-dir` 认。
fn kill_processes_using(profile: &Path) {
    let needle = profile.to_string_lossy().to_string();
    #[cfg(unix)]
    {
        let Ok(out) = std::process::Command::new("ps")
            .args(["-eo", "pid=,command="])
            .output()
        else {
            return;
        };
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if !line.contains(&needle) {
                continue;
            }
            let Some(pid) = line.split_whitespace().next() else {
                continue;
            };
            // 别杀自己
            if pid.parse::<u32>() == Ok(std::process::id()) {
                continue;
            }
            let _ = std::process::Command::new("kill").arg(pid).status();
        }
    }
    #[cfg(windows)]
    {
        let _ = &needle;
        // Windows：临时实现（用 wmic 找命令行含该路径的进程）
        let _ = std::process::Command::new("wmic")
            .args(["process", "where", &format!("CommandLine like '%{needle}%'"), "delete"])
            .status();
    }
}

// ⚠️ 测试放这里而不是 `tests/`：要调 `register` / `close_by_port`（内部函数）。
//    把它们变 pub 只为测试 = 给外部开一个不该开的口子。
#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
