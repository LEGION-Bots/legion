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
//! ⚠️ **2026-11-12 翻了 2026-10-17 的定案** —— 那条定案的依据（「浏览器窗口
//! 用户看得见，他自己会关」）在 `#374` 把浏览器改成**默认无头**之后就不成立了。
//!
//! 现在三层各管一段（判据在 [`super::reclaim`] 的头注释里）：
//!
//! | 层 | 挂在哪 | 堵什么 |
//! |---|---|---|
//! | 退出时 | `quit_guard::close_agent_spawned` → [`close_all`] | Cmd+Q / SIGTERM / SIGINT |
//! | 撞墙时 | `launch::open`（是孤儿就自收） | 当下卡着的那一个 |
//! | 启动时 | `reclaim::reclaim_all` | `kill -9` / 崩溃 / 断电 |
//!
//! ⚠️ **壳里不许写清理逻辑** —— 只准调这里的函数（壳归壳）。

use std::path::PathBuf;
use std::process::Child;
use std::sync::{Mutex, OnceLock};

use super::launch::StderrTail;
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
    /// ⭐ 它自己的 stderr 尾巴（2026-11-11，#385）。
    ///
    /// 以前这里是 `Stdio::null()`，我们完全不知道子进程为什么死。
    /// 现在由 [`super::launch::StderrTail`] 在后台抽着，死的时候由
    /// [`take_exited`] 取出来当诊断。
    stderr: StderrTail,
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
    stderr: StderrTail,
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
        stderr,
    });
}

/// 如果登记表里这个 `port` 的进程**已经退出**，取出来并返回
/// `(退出状态描述, 它的 stderr 尾巴)`；还活着 / 没这条 ⇒ `None`。
///
/// ## 调用时机（2026-11-11，#385）
///
/// `launch::wait_cdp_ready()` 每轮「端口还不通」之后问一句。
///
/// **为什么不是 spawn 后统一等一小段再查**：那样成功路径也会被拖慢（正常
/// 冷启动 1~3 秒，观察窗得设得比它长才可靠）。现在这个形状**成功路径零开销**
/// —— 端口一通就返回，根本不会调到这里。
///
/// ## 为什么顺手就把条目移除
///
/// 进程已死 ⇒ 条目没用了：没什么可 `kill`、`wait` 已经在 `try_wait` 里收过尸了。
/// 但**临时 profile 目录还得删**（那就是这里的职责）。
pub(super) fn take_exited(port: u16) -> Option<(String, String)> {
    let mut t = table().lock().expect("browser 登记表锁中毒");
    let idx = t.iter().position(|s| s.port == port)?;
    let status = match t[idx].child.try_wait() {
        Ok(Some(st)) => st,
        _ => return None, // 还活着，或 try_wait 本身出错
    };

    let s = t.remove(idx);
    drop(t); // 读 stderr / 删目录可能慢，先放锁

    // 进程已死 ⇒ stderr 管道 EOF，抽线程几百毫秒内收尾（不等也能拿到已有的）
    s.stderr
        .finish_within(std::time::Duration::from_millis(500));
    let stderr = s.stderr.text();

    // 临时 profile 删掉（持久 profile 当然不能删）
    if s.temp_profile {
        let _ = std::fs::remove_dir_all(&s.profile);
    }

    Some((describe_exit(status), stderr))
}

/// 退出状态 → 人读的一句话。
fn describe_exit(st: std::process::ExitStatus) -> String {
    match st.code() {
        Some(c) => format!("exit code {c}"),
        None => "被信号终止".to_string(),
    }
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
// ──────────────────────────────────────────────────────────────────
// ⚠️⚠️ **上面那条的「不值得」是有前提的，而前提已经失效了**（2026-11-11，#385）：
//
// | 当初的前提 | 现在的事实 |
// |---|---|
// | 「浏览器窗口是用户看得见的东西，他自己会关」 | 2026-11-10 #374 改成**默认无头** —— **那个窗口根本不存在了**，没人看得见，也没人会去关 |
//
// 2026-11-11 的现成代价：t2 在 11-10 22:30 留了一个孤儿（PPID=1，活了 11 小时），
// 它手里握着 `~/.legion/browser/t2/SingletonLock`。legion 重启后登记表清空，
// 它从视野里消失 —— 第二天 t2 的 `open` 连续两次撞锁失败，各等满 15 秒，
// 报的却是「CDP 端口没就绪」。
//
// ⇒ **不是当初判断错了，是前提过期了。** 结论要重估，但这次**不做**：
// 「构建一套判断谁在用的逻辑」正是 #377（BrowserManager）要干的事，
// 它得先知道右侧栏的 viewer 模型。本节只**登记过期条件**，不实现。
//
// ⚠️ 也不要拿 `take_exited` / `profile_lock_holder` 当清扫：那两条是
// **启动时的诊断**（把「等 15 秒猜」换成「立刻说清」），不是主动治理。
// 它们只在有人调 `open()` 时才跑 —— 没人开浏览器的时候，孤儿依旧一直在。
//
// ⚠️ 但**下面的 `terminate` 里必须 `wait`** —— 那是**不产生**僵尸，
//    不是"产生后清理"。两码事，成本只是一次系统调用。

// ⚠️ 测试放这里而不是 `tests/`：要调 `register` / `close_by_port`（内部函数）。
//    把它们变 pub 只为测试 = 给外部开一个不该开的口子。
#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
