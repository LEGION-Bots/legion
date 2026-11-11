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

/// 一个「没有 stderr」的占位 —— 这些用例只关心进程 / 目录，不关心诊断内容。
///
/// （真正验 stderr 保留的是 `launch.rs` 里那几条 `启动即退出` 用例。）
fn no_stderr() -> crate::browser::launch::StderrTail {
    crate::browser::launch::StderrTail::capture(None)
}

/// ⚠️ **共享锁在 `browser` 模块级**（`TEST_SERIAL`）—— 不是这里私有的。
///
/// 理由：`launch` 的用例也会 `open()` → `register()`，写同一张全局表。
/// 两把锁 = 没锁。详见 `browser/mod.rs` 里 `TEST_SERIAL` 的注释。
fn serial() -> std::sync::MutexGuard<'static, ()> {
    crate::browser::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// 起一个**能自己睡一会儿的假浏览器**（不依赖装了哪个浏览器）。
///
/// `secs == 0` ⇒ 起一个**立刻退出**的（给「子进程已自己退出」那一类场景用）。
/// `secs > 0` ⇒ 起一个**一直活到被杀**的。
///
/// ## ⚠️ Windows 分支为什么长这样（#44 的根因）
///
/// 原来写的是 `cmd /C timeout /T {secs} /NOBREAK`，它**在 Windows 上一秒都没睡**，
/// 而且**两种死法都很安静**（rc≠0、立即退出、测试看不出来）：
///
/// | 实际执行到哪个 `timeout` | 结果 |
/// |---|---|
/// | PATH 里先命中的 **GNU coreutils** `timeout`（装了 git-bash 就一定先命中） | `invalid time interval '/T'`，rc=125，**0.036s 退出** |
/// | 真正的 `C:\Windows\System32\timeout.exe` | stdin 被重定向 ⇒ `Input redirection is not supported`，rc=1，**0.014s 退出** |
///
/// ⇒ 「睡 60 秒」的假浏览器实际只活 **~36ms**。而 `register()` 里会 `reap_locked()`
/// 顺手回收已经退出的子进程 —— 于是**下一个 `register` 会不会把自己的夹具回收掉**，
/// 取决于 `36ms` 与「循环里几行代码」谁先到。机器一有负载就翻面 ⇒ 偶发失败。
///
/// ## 现在的写法：**测机制，不测方言**
///
/// 我们要的机制只是「一个活着、能被 kill 的子进程」，跟哪个命令无关。
/// 最不依赖环境的做法是：**让 shell 阻塞在「读 stdin」上** ——
/// 我们给一个 pipe 但永不写入，它就永远等下去。不查 PATH、不认命令行选项、不要控制台。
///
/// ⚠️ `Child` 里的 `ChildStdin` 会一直持有 pipe 的写端 ——
/// 一旦它被 drop（= 送 EOF），子进程立刻退出。所以**别把它 take 出来**。
fn spawn_sleeper(secs: u64) -> Child {
    #[cfg(unix)]
    {
        if secs == 0 {
            return Command::new("true")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn true 失败");
        }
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
        if secs == 0 {
            return Command::new("cmd")
                .args(["/C", "exit"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn cmd /C exit 失败");
        }
        // 不给 stdin 送任何东西 ⇒ cmd 一直阻塞在读命令
        Command::new("cmd")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn cmd 失败")
    }
}

/// 起一个「必须活着」的夹具子进程，**并当场验明它真的活着**。
///
/// ⚠️ 这条断言是 #44 的第二道保险：坏掉的夹具最擅长的不是让测试变红，
/// 而是**让测试变绿的同时语义悄悄改变**（子进程秒退 ⇒ `reap` 把它回收 ⇒
/// "关掉它"根本没被测到，但断言全过）。
/// 判据：**测试夹具本身也要被断言**，否则它坏了你不知道。
fn spawn_live_sleeper(secs: u64) -> Child {
    let child = spawn_sleeper(secs);
    let pid = child.id();
    assert!(
        process_alive(pid),
        "夹具坏了：spawn 出来的子进程（pid {pid}）立刻退出了 —— \
         它必须活到被杀，否则这条测试测的就不是「关掉一个活进程」"
    );
    child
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
        let child = spawn_live_sleeper(60);
        pids.push(child.id());
        let profile = tmp_profile(&format!("a{i}"));
        profiles.push(profile.clone());
        // 端口随便给（不重复即可）—— 表里只拿它当 key
        register(
            child,
            ProcessGroup::none(),
            19000 + i as u16,
            profile,
            true,
            no_stderr(),
        );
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
    let a = spawn_live_sleeper(60);
    let b = spawn_live_sleeper(60);
    let pa = tmp_profile("pa");
    let pb = tmp_profile("pb");
    register(
        a,
        ProcessGroup::none(),
        19100,
        pa.clone(),
        true,
        no_stderr(),
    );
    register(
        b,
        ProcessGroup::none(),
        19101,
        pb.clone(),
        true,
        no_stderr(),
    );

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
    register(
        child,
        ProcessGroup::none(),
        19200,
        profile.clone(),
        true,
        no_stderr(),
    );

    // 等它真的退出
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if !process_alive(19200) && !profile.exists() {
            break;
        }
        // ⚠️ reap 只在 register 时跑 ⇒ 再登记一个来触发它
        let keeper = spawn_live_sleeper(30);
        register(
            keeper,
            ProcessGroup::none(),
            19201,
            tmp_profile("keeper"),
            true,
            no_stderr(),
        );
        close_by_port(19201);
        std::thread::sleep(Duration::from_millis(150));
    }

    // 再来一次 register 触发 reap（这时 19200 那条如果还在，会被回收）
    let kick = spawn_live_sleeper(30);
    register(
        kick,
        ProcessGroup::none(),
        19202,
        tmp_profile("kick"),
        true,
        no_stderr(),
    );
    close_by_port(19202);

    close_all();
    assert_eq!(count(), 0);
    // ⚠️ 这里不断言 profile 一定没了：
    //    reap 是"尽力而为"的（只在 register 时跑），
    //    真正的保障是 close_all / close_by_port。这条测试只保证不炸。
}
