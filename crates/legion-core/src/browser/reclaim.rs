//! **回收孤儿浏览器** —— 那些"我们起的、但起它们的那次 legion 已经死了"的进程。
//!
//! ## 为什么需要这个模块（2026-11-12，煊拍板翻案）
//!
//! ### 2026-10-17 的定案
//!
//! > 「浏览器进程没必要纠结跟 legion 生命周期对齐。**让用户自己关吧。**」
//! > 「僵尸了就不帮用户管了，他自己会关。」
//!
//! 当时的改动（`3184abd` + `dfcd8d5`）：退出时不 `close_all`、启动时不清扫。
//!
//! ### 那条定案的前提，在 2026-11-10 失效了
//!
//! 它的全部依据是 **「浏览器窗口用户看得见，他自己会关」**。
//!
//! 而 `#374` 把 `legion_browser` 改成**默认无头**之后：
//!
//! | | 有头（`visible: true`） | 无头（默认） |
//! |---|---|---|
//! | 用户看得见 | ✅ 有个窗口 | ❌ **没有窗口** |
//! | 有 ✕ 可点 | ✅ | ❌ |
//! | 知道它在跑 | ✅ | ❌ |
//! | **能自己关** | ✅ | ❌ **不可能** |
//!
//! ⇒ 「让用户自己关」对无头浏览器**不是一个选项，是一个不可能的动作**。
//!
//! ### 2026-11-12 用户拍板
//!
//! > 「以前不随进程清理是因为不想提前引入复杂，不是不做。当时故意留余地，
//! >   看后面有没有问题，有问题就做清理。」
//! > 「其实随着 legion 一起杀也是合理。**因为毕竟是 legion agent 起的。**」
//!
//! ⇒ **不区分有头/无头** —— 只要是我们 spawn 的，就归我们收。
//!    （有头的也一样：legion 都退了，用户也没得看了，留个孤儿窗口更怪。）
//!
//! ## 孤儿是怎么产生的（三条路，堵不完）
//!
//! ```text
//! ① legion 被 kill -9 / 崩溃   → 退出收尾根本不跑
//! ② 断电 / 强制重启            → 同上
//! ③ 退出收尾本身出错            → 同上
//! ```
//!
//! ⇒ 所以要有**启动时扫一遍**（不依赖"上次好好退出了"），而不是只在退出时收拾。
//!
//! ## ⚠️ `ProcessGroup` 在 unix 上不是内核保证
//!
//! `spawn.rs` 里挂着 `ProcessGroup::attach`，那**不是**万能的：
//!
//! | | unix 进程组 | Windows Job |
//! |---|---|---|
//! | 崩溃时 | **靠 `Drop`** —— `kill -9` / panic 时 Drop 不跑 ⇒ **漏** | `KILL_ON_JOB_CLOSE` ⇒ **内核替我们收尸** |
//!
//! `registry.rs` 里那句「我们的句柄随进程消失 ⇒ 内核替我们收尸」**只对 Windows 成立**。
//! 我们在 macOS —— 崩溃路径上没有任何东西替我们收尸，必须自己扫。

use std::path::{Path, PathBuf};

// ⚠️ 只有 `reclaim()` 里的「等它退」用到这两个（unix 实现）。
//    Windows 那边整段是桩 ⇒ 不门控就是一条 unused_imports 警告。
#[cfg(unix)]
use std::time::{Duration, Instant};

/// 一个**孤儿浏览器**：进程还活着、但起它的 legion 已经死了。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Orphan {
    /// 占着 profile 锁的那个进程
    pub pid: u32,
    /// 它用的 profile 目录
    pub profile: PathBuf,
}

/// 一个进程的父进程 id。取不到 ⇒ `None`（进程不存在 / `ps` 失败）。
#[cfg(unix)]
fn parent_pid(pid: u32) -> Option<u32> {
    let out = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "ppid="])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// ⭐⭐ **判据：这个 pid 是「我们留下的孤儿」吗**（三条**同时**成立）。
///
/// | # | 判据 | 挡掉什么 |
/// |---|---|---|
/// | ① | 进程**还活着** | 已经死了的陈旧锁（不用管） |
/// | ② | **PPID == 1**（被 init 收养） | 别人的浏览器、以及**当前这个 legion 自己起的**（它们的 PPID = legion 的 pid ≠ 1） |
/// | ③ | 命令行里**真有** `--user-data-dir=<这个 profile>` | PID 复用造成的假警报；以及**用户自己那个 Edge**（它的 profile 不在我们目录下，命令行里自然没有这一条） |
///
/// ## 为什么 ② 是 PPID==1 而不是"锁指向的 pid 不等于我自己"
///
/// 因为孤儿是**上次 legion** 起的。那次 legion 死了 ⇒ 它的子进程被 init 收养 ⇒ PPID=1。
/// 而**同一个 profile 只能有一个实例**，所以「PPID==1 且锁指向它」= 上一次的残留，不是别人正在用的。
///
/// ## ⚠️ 反例（绝不能误杀）
///
/// ```text
/// pid=5239  ppid=1  --user-data-dir=(默认 profile)
///           └─ 也是 PPID=1，但 profile 不在 ~/.legion/browser/ 下
///              ⇒ 判据③ 挡住它（它命令行里没有我们那个 profile）
/// ```
///
/// ⇒ 三条合起来才是安全的。少任何一条都会误杀。
#[cfg(unix)]
pub fn is_orphan(pid: u32, profile: &Path) -> bool {
    // ① 还活着（`process_uses_profile` 内部走 process_cmdline，进程没了就 None）
    // ② PPID == 1
    if parent_pid(pid) != Some(1) {
        return false;
    }
    // ③ 命令行里真有这个 profile
    super::launch::process_uses_profile(pid, profile)
}

/// 扫一个目录下的所有 profile，找出孤儿（**不 kill，只找**）。
///
/// ## 为什么参数是 root 而不是硬编码 `~/.legion/browser`
///
/// 让测试能指向临时目录 —— 否则这函数没法写单测（真去动用户的
/// `~/.legion/browser/` 是不可接受的）。
#[cfg(unix)]
pub fn find_orphans_in(root: &Path) -> Vec<Orphan> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return out; // 目录不存在 = 从没用过持久 profile，正常
    };
    for entry in entries.flatten() {
        let profile = entry.path();
        if !profile.is_dir() {
            continue;
        }
        let Some(pid) = super::launch::profile_lock_holder(&profile) else {
            continue; // 锁指向的进程已经没了（陈旧锁）⇒ 不用管
        };
        if !is_orphan(pid, &profile) {
            continue; // 活着但不是孤儿（比如当前 legion 自己起的）
        }
        out.push(Orphan { pid, profile });
    }
    out
}

/// 扫默认位置（`~/.legion/browser/`）下的孤儿。
#[cfg(unix)]
pub fn find_orphans() -> Vec<Orphan> {
    find_orphans_in(&crate::paths::Roots::detect().browser_root())
}

/// **一步到位**：扫默认位置 → 回收 → 返回真收掉的。
///
/// 启动清理和退出前清理都只需要这一个调用（逻辑在上面两个函数里，不重复）。
#[cfg(unix)]
pub fn reclaim_all() -> Vec<Orphan> {
    let orphans = find_orphans();
    if orphans.is_empty() {
        return Vec::new();
    }
    reclaim(&orphans)
}

/// **回收**这些孤儿：`SIGTERM` → 等它退 → 超时再 `SIGKILL`。
///
/// 返回**真的回收掉的**（进程确认已经不在的）。
///
/// ## ⚠️ 为什么不需要 `wait()`
///
/// 孤儿的父进程是 init(1) —— 我们不是它的父进程，`wait()` 也 wait 不到。
/// init 会负责回收它的僵尸。我们只需要**确认它退出了**。
///
/// ## 实测（2026-11-12，本机 macOS）
///
/// 造一个 16 进程的孤儿 Edge，`SIGTERM` 主进程 ⇒ **1 秒内 16 个全退，零残留**。
/// 所以这里给 2 秒宽限是绰绰有余的（留一倍余量给慢机器）。
#[cfg(unix)]
pub fn reclaim(orphans: &[Orphan]) -> Vec<Orphan> {
    if orphans.is_empty() {
        return Vec::new();
    }

    // 先礼：SIGTERM（让 Chromium 有机会正常落盘 profile）
    for o in orphans {
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &o.pid.to_string()])
            .status();
    }

    // 等它们退（轮询到全部没了，或最多 2 秒）
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut alive: Vec<&Orphan> = orphans.iter().collect();
    while Instant::now() < deadline {
        alive.retain(|o| process_alive(o.pid));
        if alive.is_empty() {
            return orphans.to_vec();
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    // 后兵：赖着不走的 SIGKILL
    for o in &alive {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", &o.pid.to_string()])
            .status();
    }
    std::thread::sleep(Duration::from_millis(300));

    // 返回**确认真没了**的那些
    orphans
        .iter()
        .filter(|o| !process_alive(o.pid))
        .cloned()
        .collect()
}

/// 进程还活着吗？
///
/// ⚠️ 用 `ps -o stat=` 而不是 `kill -0`：**僵尸进程对 `kill -0` 是"活着"的**
/// （它还在进程表里，只是已经死了、等着被回收）。我们要的是"真的还在跑"。
#[cfg(unix)]
pub(super) fn process_alive(pid: u32) -> bool {
    let Ok(out) = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "stat="])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false; // 进程不存在
    }
    let s = String::from_utf8_lossy(&out.stdout);
    let s = s.trim();
    // 空 = 没了；Z = 僵尸（已死）
    !s.is_empty() && !s.starts_with('Z')
}

#[cfg(not(unix))]
pub fn is_orphan(_pid: u32, _profile: &Path) -> bool {
    false
}

#[cfg(not(unix))]
pub fn find_orphans_in(_root: &Path) -> Vec<Orphan> {
    Vec::new()
}

#[cfg(not(unix))]
pub fn find_orphans() -> Vec<Orphan> {
    Vec::new()
}

#[cfg(not(unix))]
pub fn reclaim_all() -> Vec<Orphan> {
    Vec::new()
}

#[cfg(not(unix))]
pub fn reclaim(_orphans: &[Orphan]) -> Vec<Orphan> {
    Vec::new()
}

// ⚠️ 测试放这里而不是 `tests/`：要调 `is_orphan` / `process_alive`（内部函数），
//    而且它们要**真造 PPID=1 的进程**，那是模块自己的知识。
#[cfg(test)]
#[path = "reclaim_tests.rs"]
mod tests;
