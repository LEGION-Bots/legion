//! **孤儿回收**的测试。
//!
//! ⚠️ **只在 unix 上编**（`#![cfg(unix)]`，见下方属性）。理由不是「懒得适配」：
//! 下面每一件事在 Windows 上**都没有对应物** —— `sh -c "… &"`、把子进程交给
//! init 收养（造 PPID==1）、`SingletonLock` 符号链接、`chmod`。
//! 硬写一套 Windows 版就不是在测同一个东西了（Windows 压根没有「孤儿浏览器」
//! 这个概念：`reclaim.rs` 在那边整段是空实现）。
//!
//! ## ⚠️ 这些测试真起进程、真 kill
//!
//! 不能 mock —— 它验的就是**真实的进程语义**（PPID 到底是不是 1、kill 之后
//! 进程是不是真没了）。mock 掉就什么也没验。
//!
//! ## ⚠️ 造「PPID == 1」的办法
//!
//! 测试进程自己起的子进程 PPID 是**测试进程的 pid**，不是 1 —— 那正是
//! 「不是孤儿」的情形。要造真孤儿，得让**中间那层 shell 退出**，把子进程
//! 交给 init 收养。
//!
//! ```text
//! cargo test  ──spawn──>  sh -c "... & exit 0"   ← 它立刻退出
//!                              └──spawn──>  sh holder.sh fake-browser --user-data-dir=…
//!                                            ↑ 被 init 收养 ⇒ PPID == 1
//! ```
//!
//! ## ⚠️ 为什么 holder 脚本要以 `:` 收尾
//!
//! 脚本最后一条如果是简单命令（`sleep 30`），dash 会**直接 exec 掉自己**，
//! argv 就变成 `sleep 30` —— `--user-data-dir` 凭空消失，判据③永远不成立。
//! 以 `:` 收尾逼它必须 fork。（这个坑 #411 那次踩过。）

// ⚠️ 整份测试只编 unix（理由见模块注释）。
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;

/// 一个独立的临时目录（不依赖 tempfile crate 的行为细节）。
fn tmpdir(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "legion-reclaim-{}-{}-{tag}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    std::fs::create_dir_all(&p).expect("建临时目录");
    p
}

/// 起一个**真孤儿**：PPID == 1、argv 里带 `--user-data-dir=<profile>`。
///
/// 返回它的 pid。调用方负责回收（或由 `reclaim` 收掉）。
fn spawn_orphan(profile: &Path) -> u32 {
    let holder = profile.join("holder.sh");
    /*
     * `: ` 收尾是必须的 —— 见文件头。
     * `sleep 30` 让它活着（够测试跑完）。
     */
    std::fs::write(&holder, "#!/bin/sh\nsleep 30\n:\n").expect("写 holder 脚本");

    /*
     * 外层 sh **立刻退出**（`& exit 0`），于是内层被 init 收养。
     *
     * ⚠️ 必须 `>` / `2>` 重定向：不重定向的话外层 sh 会等内层的输出管道关掉，
     *    那就要等 30 秒才退 —— 孤儿造不出来，测试挂死。
     */
    let mut outer = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "sh {} fake-browser --user-data-dir={} >/dev/null 2>&1 & exit 0",
            holder.display(),
            profile.display()
        ))
        .spawn()
        .expect("spawn 外层 sh");
    let _ = outer.wait(); // 它秒退

    // 等内层真的起来并拿到 PPID=1
    //
    // ⚠️ 这里**不能**用 `profile_lock_holder` 找 pid —— 它读的是
    //    `profile/SingletonLock`，而那个锁是 **Chromium 自己写的**，
    //    我们造的假浏览器不会写它。（真有浏览器时那个锁才存在。）
    //    ⇒ 夹具自己扫进程表找。
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(pid) = find_orphan_pid(profile) {
            return pid;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!(
        "5 秒内没造出 PPID=1 的假浏览器（profile={}）—— 夹具没就绪，这条测试验不了东西",
        profile.display()
    );
}

/// 扫进程表，找那个「PPID==1 且 argv 里带这个 profile」的进程。
///
/// ⚠️ 这是**夹具自己的尺子**，刻意不复用 `process_uses_profile` ——
///    测试的尺子不跟被测的东西共用（#411 那条的教训）。
fn find_orphan_pid(profile: &Path) -> Option<u32> {
    let out = std::process::Command::new("ps")
        .args(["-eo", "pid=,ppid=,command=", "-ww"])
        .output()
        .ok()?;
    let marker = format!("--user-data-dir={}", profile.display());
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if !line.contains(&marker) {
            continue;
        }
        let mut it = line.split_whitespace();
        let Some(Ok(pid)) = it.next().map(str::parse::<u32>) else {
            continue;
        };
        let Some(Ok(ppid)) = it.next().map(str::parse::<u32>) else {
            continue;
        };
        if ppid == 1 {
            return Some(pid);
        }
    }
    None
}

/// 在 profile 目录里造一个 `SingletonLock` 符号链接，指向 `pid`。
///
/// Chromium 的锁就是这么个东西：链接名 = `{hostname}-{pid}`。
fn write_lock(profile: &Path, pid: u32) {
    let _ = std::fs::remove_file(profile.join("SingletonLock"));
    std::os::unix::fs::symlink(format!("some-host-{pid}"), profile.join("SingletonLock"))
        .expect("造 SingletonLock");
}

fn cleanup(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

// ─────────────────────── is_orphan 的三条判据 ───────────────────────

/// ⭐ **真孤儿 ⇒ 认出来**。
#[test]
#[cfg(unix)]
fn ppid_1_且命令行带这个_profile_是孤儿() {
    let dir = tmpdir("real-orphan");
    let pid = spawn_orphan(&dir);

    let got = is_orphan(pid, &dir);
    // 先收掉，别把进程留着
    let _ = std::process::Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .status();
    cleanup(&dir);

    assert!(
        got,
        "PPID=1 + 命令行带 --user-data-dir ⇒ 必须认成孤儿（pid {pid}）"
    );
}

/// ⭐⭐ **判据②：PPID != 1 ⇒ 不是孤儿，绝不碰**。
///
/// 这条挡的是「当前这个 legion 自己起的浏览器」和「另一个 legion 实例正在用的」
/// —— 杀了就是把人家正在看的东西杀掉。
///
/// ⚠️ 这是**最容易写错**的一条：只看「锁指向的 pid 不等于我自己」是不够的，
/// 因为同一个 profile 只能有一个实例，当前 legion 起的那个进程的 PPID
/// 就是 legion 的 pid —— 用 PPID==1 才分得开「上一次的残留」和「这一次的现役」。
#[test]
#[cfg(unix)]
fn 自己的子进程_ppid_不是_1_不算孤儿() {
    let dir = tmpdir("self-child");
    std::fs::write(dir.join("holder.sh"), "#!/bin/sh\nsleep 30\n:\n").expect("写脚本");

    // ⭐ 关键：**不脱离**父进程 ⇒ 它的 PPID 就是测试进程的 pid（≠ 1）
    let mut child = std::process::Command::new("sh")
        .arg(dir.join("holder.sh"))
        .arg("fake-browser")
        .arg(format!("--user-data-dir={}", dir.display()))
        .spawn()
        .expect("spawn 子进程");

    // 等它 exec 完（fork/exec 之间看到的是父进程的镜像 —— #411 的教训）
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if crate::browser::launch::process_uses_profile(child.id(), &dir) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let got = is_orphan(child.id(), &dir);
    let _ = child.kill();
    let _ = child.wait();
    cleanup(&dir);

    assert!(
        !got,
        "PPID 不是 1（是我们自己的子进程）⇒ 不是孤儿，绝不能杀"
    );
}

/// 判据①：进程已经不存在 ⇒ 不是孤儿（陈旧锁，不用管）。
#[test]
#[cfg(unix)]
fn 进程不存在_不算孤儿() {
    let dir = tmpdir("dead-pid");
    // 999999 在正常系统上不会存在（Linux 默认 pid_max 常是 4194304，
    // 但 999999 也极少被用到；真撞上了这条会误报 —— 可接受）
    let got = is_orphan(999_999, &dir);
    cleanup(&dir);
    assert!(!got, "进程不存在 ⇒ 不是孤儿");
}

/// ⭐ **判据③：PPID=1 但命令行里没有这个 profile ⇒ 不是孤儿**。
///
/// 这条挡的是**用户自己的 Edge** —— 它也可能是 PPID=1（从 Finder 启动的），
/// 但它的 profile 不在我们目录下。少了这条就会误杀用户窗口。
#[test]
#[cfg(unix)]
fn ppid_1_但用的是别的_profile_不算孤儿() {
    let ours = tmpdir("ours");
    let theirs = tmpdir("theirs");

    // 让它带着 *theirs* 的 profile 起，但拿 *ours* 去问
    let pid = spawn_orphan(&theirs);

    let got = is_orphan(pid, &ours);
    let _ = std::process::Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .status();
    cleanup(&ours);
    cleanup(&theirs);

    assert!(
        !got,
        "它的 --user-data-dir 指向 {} 而不是 {} ⇒ 不是我们的孤儿",
        theirs.display(),
        ours.display()
    );
}

// ─────────────────────── find_orphans_in ───────────────────────

/// ⭐ 扫目录：**只挑出孤儿，活着的现役一个都不碰**。
///
/// 这条是整个功能的判据所在 —— 它同时验「找得到该杀的」和「不碰不该杀的」。
#[test]
#[cfg(unix)]
fn 扫目录_只挑孤儿_不碰现役的() {
    let root = tmpdir("sweep");
    let orphan_dir = root.join("t2");
    let live_dir = root.join("t3");
    let stale_dir = root.join("t1");
    for d in [&orphan_dir, &live_dir, &stale_dir] {
        std::fs::create_dir_all(d).expect("建 profile 目录");
    }

    // ① 真孤儿
    let orphan_pid = spawn_orphan(&orphan_dir);
    write_lock(&orphan_dir, orphan_pid);

    // ② 现役：我们自己的子进程（PPID=测试进程）
    std::fs::write(live_dir.join("holder.sh"), "#!/bin/sh\nsleep 30\n:\n").expect("写脚本");
    let mut live = std::process::Command::new("sh")
        .arg(live_dir.join("holder.sh"))
        .arg("fake-browser")
        .arg(format!("--user-data-dir={}", live_dir.display()))
        .spawn()
        .expect("spawn 现役");
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if crate::browser::launch::process_uses_profile(live.id(), &live_dir) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    write_lock(&live_dir, live.id());

    // ③ 陈旧锁：指向一个不存在的进程
    write_lock(&stale_dir, 999_999);

    let found = find_orphans_in(&root);

    let _ = std::process::Command::new("kill")
        .args(["-KILL", &orphan_pid.to_string()])
        .status();
    let _ = live.kill();
    let _ = live.wait();
    cleanup(&root);

    assert_eq!(
        found.len(),
        1,
        "只该找到 1 个孤儿（t2），实际 {found:?}\n\
         ⚠️ 多出来的是现役（t3）或陈旧锁（t1）⇒ 判据写松了，会误杀别人的浏览器"
    );
    assert_eq!(found[0].pid, orphan_pid, "找到的必须是那个真孤儿");
    assert!(
        found[0].profile.ends_with("t2"),
        "profile 路径要带上，实际 {}",
        found[0].profile.display()
    );
}

// ─────────────────────── reclaim ───────────────────────

/// ⭐ **回收之后进程真的没了**（不是「发了信号就算完成」）。
///
/// 判据是 `process_alive(pid) == false` —— **必须真查进程表**，
/// 「kill 命令返回 0」说明不了任何事（进程可能赖着不走）。
#[test]
#[cfg(unix)]
fn reclaim_之后进程真没了() {
    let dir = tmpdir("reclaim");
    let pid = spawn_orphan(&dir);

    assert!(is_orphan(pid, &dir), "前提：它得先是孤儿");

    let killed = reclaim(&[Orphan {
        pid,
        profile: dir.clone(),
    }]);

    let still = process_alive(pid);
    cleanup(&dir);

    assert_eq!(killed.len(), 1, "应该报告回收了 1 个，实际 {killed:?}");
    assert_eq!(killed[0].pid, pid, "回收的应该是它");
    assert!(!still, "reclaim 返回了成功，但 pid {pid} 还活着 —— 假绿");
}

/// 空列表 ⇒ 什么都不做（幂等，退出时重复调用是安全的）。
#[test]
#[cfg(unix)]
fn reclaim_空列表是空操作() {
    assert!(reclaim(&[]).is_empty());
}

/// 僵尸进程**不算活着** —— 它已经死了，只是还没被回收。
///
/// ⚠️ 这条挡住一个具体的坑：`kill -0` 对僵尸是**成功**的（它还在进程表里），
/// 用它判活会把僵尸当成活进程，于是「回收完了」永远判不出来。
#[test]
#[cfg(unix)]
fn 僵尸不算活着() {
    // 造一个僵尸：fork 出来的子进程立刻退出，但**我们不 wait**
    let mut child = std::process::Command::new("sh")
        .args(["-c", "exit 0"])
        .spawn()
        .expect("spawn");
    let pid = child.id();

    // 等它退成僵尸
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if !process_alive(pid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let alive = process_alive(pid);
    let _ = child.wait(); // 收掉僵尸，别留给系统
    assert!(
        !alive,
        "已退出的子进程不该被判成活着（它是僵尸，不是活进程）"
    );
}

// ─────────────────── A 层：open() 撞到孤儿时自收 ───────────────────

/// 一个 `exit 0` 的假浏览器（真起来了也秒退 —— 那是**期望**的，
/// 我们只关心「它有没有被 ProfileLocked 拦住」）。
///
/// ⚠️ 为什么让它 `exit 0` 而不是真等：`open()` 走到 spawn 之后，
///    `take_exited` 会在 ~300ms 内发现它退了并报 `LaunchDied`。
///    **`LaunchDied` 恰好证明「预检查放行了」** —— 两个错误分得很开。
fn write_fake_browser(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("fake-browser");
    std::fs::write(&p, "#!/bin/sh\nexit 0\n").expect("写假浏览器");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    p
}

/// ⭐⭐ **持久 profile 被孤儿占着 ⇒ 自动回收后照常开，不把球踢回给 agent**。
///
/// 这是用户 2026-11-12 那句的直接落地：
///
/// > 「总不能每次都要撞南墙、agent 自己 kill。」
///
/// ## 判据为什么是「错误类型不是 ProfileLocked」
///
/// 假浏览器是 `exit 0` ⇒ 如果预检查**放行**了，一定会走到 spawn，
/// 于是报 `LaunchDied`（进程秒退）。而如果预检查**拦住**了，报的是
/// `ProfileLocked`。两个错误类型分得很开 ⇒ 看类型就能证明走没走到 spawn。
#[test]
#[cfg(unix)]
fn 持久_profile_被孤儿占着_自动回收后照常开() {
    // 这条会 open() → register()，写全局表
    let _g = crate::browser::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());

    let dir = tmpdir("open-reclaims");
    let profile = dir.join("profile");
    std::fs::create_dir_all(&profile).expect("建 profile");
    let script = write_fake_browser(&dir);

    // 造一个真孤儿占着这个 profile，并写下 Chromium 那种锁
    let orphan_pid = spawn_orphan(&profile);
    write_lock(&profile, orphan_pid);

    assert!(
        is_orphan(orphan_pid, &profile),
        "前提：它得先是孤儿（否则这条测试验的是别的路径）"
    );

    let spec = crate::browser::BrowserSpec {
        name: "Fake".into(),
        path: script,
    };
    let mut opts = crate::browser::OpenOptions::headless_url("http://127.0.0.1:1/");
    opts.profile = Some(profile.clone());

    let result = crate::browser::launch::open(&spec, opts);

    let orphan_gone = !process_alive(orphan_pid);
    cleanup(&dir);

    /*
     * ⚠️ 顺序有讲究：**先断言孤儿没了**，再断言错误类型。
     *    反过来的话，如果是「本来就没人占」这种假前提，第一条会先失败，
     *    报错会指向「错误类型不对」而不是「根本没造出孤儿」。
     */
    assert!(
        orphan_gone,
        "孤儿 pid {orphan_pid} 还活着 —— 根本没有被回收"
    );

    if let Err(e) = &result {
        assert!(
            !matches!(e, crate::browser::BrowserError::ProfileLocked { .. }),
            "孤儿已经被回收了，却还报 ProfileLocked ⇒ 预检查没放行。\
             实际错误：{e}\n\
             ⚠️ 这就是「撞南墙、agent 得自己 kill」那个现象"
        );
    }
}

/// ⭐ **反例：现役的（PPID != 1）占着 ⇒ 照旧报 ProfileLocked，绝不擅自杀**。
///
/// 没有这条，「自动回收」就会变成「谁来都杀」—— 另一个 legion 实例
/// 正在用的浏览器、用户正看着的窗口，都会被这一次 open 干掉。
#[test]
#[cfg(unix)]
fn 持久_profile_被现役占着_照旧报错不擅自杀() {
    let _g = crate::browser::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());

    let dir = tmpdir("open-refuses");
    let profile = dir.join("profile");
    std::fs::create_dir_all(&profile).expect("建 profile");
    let script = write_fake_browser(&dir);

    // 现役：我们自己的子进程（PPID = 测试进程 ≠ 1）
    std::fs::write(profile.join("holder.sh"), "#!/bin/sh\nsleep 30\n:\n").expect("写脚本");
    let mut holder = std::process::Command::new("sh")
        .arg(profile.join("holder.sh"))
        .arg("fake-browser")
        .arg(format!("--user-data-dir={}", profile.display()))
        .spawn()
        .expect("spawn 现役");
    let holder_pid = holder.id();

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if crate::browser::launch::process_uses_profile(holder_pid, &profile) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    write_lock(&profile, holder_pid);

    let spec = crate::browser::BrowserSpec {
        name: "Fake".into(),
        path: script,
    };
    let mut opts = crate::browser::OpenOptions::headless_url("http://127.0.0.1:1/");
    opts.profile = Some(profile.clone());

    let err = crate::browser::launch::open(&spec, opts).expect_err("现役占着必须失败");

    let still_alive = process_alive(holder_pid);
    let _ = holder.kill();
    let _ = holder.wait();
    cleanup(&dir);

    assert!(
        matches!(err, crate::browser::BrowserError::ProfileLocked { .. }),
        "必须报 ProfileLocked，实际：{err}"
    );
    assert!(
        still_alive,
        "⚠️ 现役进程被杀了 —— 那是别人的浏览器，绝不能碰"
    );
}

// ───────────── 真机探针（`#[ignore]`，要手动跑；不杀任何东西）─────────────

/// ⭐ **用真机上真实存在的孤儿验判据**（而不是我自己造的 sh 假进程）。
///
/// ```bash
/// cargo test -p legion-core --lib 真机探针 -- --ignored --nocapture
/// ```
///
/// ⚠️ **只查不杀** —— 打印 `find_orphans()` 看得到谁，绝不调 `reclaim`。
/// 那种「看到谁就杀谁」的探针很容易在别人的机器上误伤。
#[test]
#[ignore = "真机探针，要手动跑；只打印不杀"]
fn 真机探针_看看默认目录下有哪些孤儿() {
    let root = crate::paths::Roots::detect().browser_root();
    println!("扫 {}", root.display());
    let orphans = find_orphans();
    if orphans.is_empty() {
        println!("  → 没有孤儿");
        return;
    }
    for o in &orphans {
        println!("  → 孤儿 pid={} profile={}", o.pid, o.profile.display());
    }
    println!("共 {} 个（本探针**不会**杀它们）", orphans.len());
}
