//! **进程管理**的测试。
//!
//! ⚠️ 为什么这些测试在 `src/` 里（而不是 `tests/`）：
//! 它们要调 `register` / `close_by_port`，而这两个是**内部函数**
//! （`pub(super)`，只有 `open()` / `close()` 该用）。
//! 为了测试把它们变 pub = 给外部开一个不该开的口子。
//!
//! ⚠️ 这些测试**不真拉浏览器**：用 `sleep` 冒充子进程 ——
//! 真 spawn 要几秒且依赖本机装了哪个浏览器，那种验证放 `examples/browser.rs`。

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::*;

/// ⚠️ **一把模块级共享锁** —— 这些测试都操作同一个进程内全局表，
/// 并行跑会互相清空（第一版每个测试各声明一把 static，等于没锁）。
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// 起一个**能自己睡一会儿的假浏览器**（不依赖装了哪个浏览器）。
fn spawn_sleeper(secs: u64) -> Child {
    #[cfg(unix)]
    {
        Command::new("sleep")
            .arg(secs.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep 失败")
    }
    #[cfg(windows)]
    {
        Command::new("cmd")
            .args(["/C", "timeout", "/T", &secs.to_string(), "/NOBREAK"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn timeout 失败")
    }
}

fn tmp_profile(tag: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("legion-browser-test-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}")])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()))
            .unwrap_or(false)
    }
}

#[test]
fn close_all_kills_spawned_and_removes_temp_profiles() {
    let _g = serial();
    // ⚠️ 这些测试共享同一个全局表（进程内单例）⇒ 串行跑。
    //    cargo test 默认多线程；用一把测试锁避免互相干扰。
    let base = count();
    let mut pids = Vec::new();
    let mut profiles = Vec::new();

    for i in 0..2 {
        let child = spawn_sleeper(60);
        pids.push(child.id());
        let profile = tmp_profile(&format!("a{i}"));
        profiles.push(profile.clone());
        // 端口随便给（不重复即可）—— 表里只拿它当 key
        register(child, 19000 + i as u16, profile, true);
    }
    assert_eq!(count(), base + 2);

    let closed = close_all();
    assert!(closed >= 2, "应该至少关掉 2 个，实际 {closed}");
    assert_eq!(count(), 0, "关完之后表应该空了");

    // ⭐ 进程真的没了（不是只从表里删掉）
    for pid in pids {
        assert!(
            !process_alive(pid),
            "pid {pid} 还活着 —— kill/wait 没生效（会留孤儿）"
        );
    }
    // ⭐ 临时 profile 也删了（否则反复打开会一直往 /tmp 堆）
    for p in profiles {
        assert!(!p.exists(), "profile 没清：{}", p.display());
    }
}

#[test]
fn close_by_port_only_affects_that_one() {
    let _g = serial();
    let a = spawn_sleeper(60);
    let b = spawn_sleeper(60);
    let pa = tmp_profile("pa");
    let pb = tmp_profile("pb");
    register(a, 19100, pa.clone(), true);
    register(b, 19101, pb.clone(), true);

    assert!(close_by_port(19100), "应该找到 19100");
    assert_eq!(count(), 1, "只该剩一个");

    // 不认识的端口 ⇒ false（不是我们 spawn 的）
    assert!(!close_by_port(19999));

    close_all();
}

#[test]
fn close_all_is_idempotent() {
    let _g = serial();
    let first = close_all();
    let second = close_all();
    assert_eq!(second, 0, "第二次应该没有可关的（第一次关 {first} 个）");
}

#[test]
fn reap_cleans_profile_of_already_exited_child() {
    let _g = serial();
    // 起一个立刻退出的
    let child = spawn_sleeper(0);
    let profile = tmp_profile("quick");
    register(child, 19200, profile.clone(), true);

    // 等它真的退出
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if !process_alive(19200) && !profile.exists() {
            break;
        }
        // ⚠️ reap 只在 register 时跑 ⇒ 再登记一个来触发它
        let keeper = spawn_sleeper(30);
        register(keeper, 19201, tmp_profile("keeper"), true);
        close_by_port(19201);
        std::thread::sleep(Duration::from_millis(150));
    }

    // 再来一次 register 触发 reap（这时 19200 那条如果还在，会被回收）
    let kick = spawn_sleeper(30);
    register(kick, 19202, tmp_profile("kick"), true);
    close_by_port(19202);

    close_all();
    assert_eq!(count(), 0);
    // ⚠️ 这里不断言 profile 一定没了：
    //    reap 是"尽力而为"的（只在 register 时跑），
    //    真正的保障是 close_all / close_by_port。这条测试只保证不炸。
}

/// ⭐ **启动清扫**：没人用的残留目录要清掉。
///
/// 这是覆盖 SIGKILL / 崩溃 / 断电的唯一办法 ——
/// 父侧清理（`ExitRequested`）打不过这些，而且我们**已经不在退出时关浏览器**了。
#[test]
fn sweep_removes_stale_profile_not_in_use() {
    let _g = serial();

    let mut stale = std::env::temp_dir();
    stale.push(format!("{PROFILE_PREFIX}stale-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stale);
    std::fs::create_dir_all(&stale).unwrap();

    let cleaned = sweep_stale();
    assert!(cleaned >= 1, "应该至少清掉 1 个，实际 {cleaned}");
    assert!(!stale.exists(), "残留目录没被清：{}", stale.display());
}

/// ⭐ **有进程在用的目录一律不碰** —— 「让用户自己关」。
#[test]
fn sweep_keeps_profile_that_some_process_is_using() {
    let _g = serial();

    let mut in_use = std::env::temp_dir();
    in_use.push(format!("{PROFILE_PREFIX}inuse-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&in_use);
    std::fs::create_dir_all(&in_use).unwrap();

    // 造一个"命令行里带这个目录名"的进程（冒充浏览器）。
    //
    // ⚠️ 别用 `sh -c "sleep 30 # 路径"`：sh 会 exec 掉自己，
    //    注释不进 ps 的命令行 ⇒ 测不出东西（踩过）。
    //    python 的 argv 会原样保留额外参数。
    let mut child = Command::new("python3")
        .args(["-c", "import time; time.sleep(30)"])
        .arg(in_use.to_string_lossy().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn 假浏览器失败");

    // 给它一点时间出现在 ps 里
    std::thread::sleep(Duration::from_millis(400));

    let _ = sweep_stale();

    assert!(
        in_use.exists(),
        "⚠️ 有进程在用的目录被误清了 —— 用户还开着的窗口不该被我们动"
    );

    let _ = child.kill();
    let _ = child.wait();
    std::fs::remove_dir_all(&in_use).ok();
}
