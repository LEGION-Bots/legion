//! Windows 孤儿进程实测（issue #70 / #200 补测）。
//!
//! # 验什么
//!
//! `spawn.rs` 曾自己写着「Windows 上的孙进程孤儿问题仍在」。这个 example 把它
//! 变成实测，并且**同时**验证修复。
//!
//! 形状（Windows 上最常见的 wrapper 三层）：
//!
//! ```text
//! legion ──spawn──> cmd.exe /C ping      ← Child::kill() 杀的是它
//!                      └──spawn──> ping.exe   ← 会不会变孤儿？
//! ```
//!
//! # 三段实验（**对照组是必需的**）
//!
//! | 段 | 用哪个 API | 预期 |
//! |---|---|---|
//! | A 对照（改造前行为） | `from_child_id`（Windows 建不出 job） | 孙进程**留下来** ❌ |
//! | B 实验（改造后） | `attach`（Job + KILL_ON_JOB_CLOSE） | 孙进程**被收掉** ✓ |
//! | C 竞态压测 | `attach`，跑 N 轮 | 漏了就是窗口真存在 |
//!
//! ⚠️ **A 段不能删**。只看 B 段「不漏」不足以证明是 Job 的功劳 ——
//! 也可能这台机器/这个 OS 版本恰好连带回收。A 段漏、B 段不漏才是因果。
//!
//! # 运行
//!
//! ```bash
//! cargo run -p legion-core --example orphan_probe_win
//! ```
//!
//! ⚠️ 只在 Windows 上有意义（unix 走进程组，`spawn.rs` 单测已覆盖）。
//! 非 Windows 上直接打印「不适用」退出，不报错。

// ⚠️ **这两个 use 必须带 `#[cfg(windows)]`**（2026-11-08 被 CI 教育了一次）：
//
//   本文件除了 `main()` 里那句 println，**全部**代码都在 `#[cfg(windows)]` 下。
//   而 `use` 是不受 cfg 保护的 —— 在 **Linux 上编译**时（CI 就是这样），
//   windows 那段不参与编译 ⇒ 这两个 import 变成 **unused** ⇒
//   `cargo clippy -- -D warnings` 直接红。
//
//   而在 Windows 上编译（我的机器）时它们**被用到**了 ⇒ 一条警告都没有。
//   ⇒ **本地绿、CI 红，且只在这个文件上发生。**
//
//   这正是本仓一直在讲的那件事：`#[cfg]` 分叉的另一半**永远不参与编译**，
//   写的时候看不出问题，换个平台才露馅。修法是把 import 也纳入同一个 cfg。
#[cfg(windows)]
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::time::Duration;

/// 跑 PowerShell 拿进程信息。
///
/// ⚠️ 用 `Get-CimInstance` 而不是 `Get-Process`：前者能查 `ParentProcessId`，
/// 后者不能。而且 `Get-Process` 遇到已退出的 PID 会抛错，不利于判「还在不在」。
#[cfg(windows)]
fn ps(script: &str) -> String {
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .expect("powershell 起不来");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// 查某个进程的直接子进程 → `[(pid, name), ...]`
#[cfg(windows)]
fn children_of(pid: u32) -> Vec<(u32, String)> {
    let raw = ps(&format!(
        "Get-CimInstance Win32_Process -Filter 'ParentProcessId={pid}' | \
         ForEach-Object {{ \"$($_.ProcessId)|$($_.Name)\" }}"
    ));
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let (p, n) = l.split_once('|')?;
            Some((p.trim().parse().ok()?, n.trim().to_string()))
        })
        .collect()
}

/// 这个 PID 还活着吗？
#[cfg(windows)]
fn is_alive(pid: u32) -> bool {
    !ps(&format!(
        "Get-CimInstance Win32_Process -Filter 'ProcessId={pid}' | \
         ForEach-Object {{ $_.ProcessId }}"
    ))
    .trim()
    .is_empty()
}

fn main() {
    // ⚠️ 不要写成 `{ print(...); return; }` —— 这是函数体的最后一句，
    //    `return` 是多余的，`clippy::needless_return` 会在 `-D warnings` 下报警。
    //    （2026-11-08 CI 教的，第二次。）
    #[cfg(not(windows))]
    println!("⚠️ 这个探针只在 Windows 上有意义（unix 走进程组，已被 spawn.rs 单测覆盖）。");

    #[cfg(windows)]
    real_probe();
}

#[cfg(windows)]
fn real_probe() {
    println!("════════ Windows 孤儿进程实测 ════════\n");

    let a_leaked = probe_once(Mode::Legacy, "A 对照：from_child_id（改造前行为）");
    let b_leaked = probe_once(Mode::Job, "B 实验：attach（Job Object）");
    let c_leaked = race_test(100);

    println!("\n════════ 结论 ════════");
    println!(
        "A 对照（无 job）    : {}",
        if a_leaked {
            "漏了 ❌"
        } else {
            "没漏（异常，见下）"
        }
    );
    println!(
        "B 实验（Job）       : {}",
        if b_leaked {
            "漏了 ❌"
        } else {
            "收干净 ✓"
        }
    );
    println!("C 竞态压测          : 100 轮里漏 {c_leaked} 轮");

    println!();
    if a_leaked && !b_leaked {
        println!("✅ **因果成立**：同一剧本，无 job 时漏、有 job 时干净 ⇒ 修复有效。");
        if c_leaked == 0 {
            println!("✅ 竞态窗口：100 轮零漏 —— 把 attach 紧贴 spawn，窗口在实践中抓得住。");
        } else {
            println!("⚠️ 竞态窗口：{c_leaked}/100 漏了 ⇒ 窗口是真的，需要再做点事。");
        }
    } else if !a_leaked {
        println!("⚠️ **对照组没漏** —— 说明这台机器有别的机制连带回收（OS 版本行为？）。");
        println!("   ⇒ 不能拿 B 段的「干净」当修复生效的证据，得换样本重验。");
    } else {
        println!("❌ 对照组漏、实验组也漏 ⇒ 修复没生效，回头查 job 有没有真挂上。");
    }
    println!("\n════════ 完 ════════");

    // 退出码：1 = **修复没生效**（给 CI / 脚本用）。
    //
    // ⚠️ A 段的「漏」是**预期结果**，不算失败 —— 它是对照组，
    //    证明「如果没有 job，这剧本确实会漏」。把它算进退出码会把
    //    「实验按设计跑完」误报成「有 bug」。
    let fix_failed = b_leaked || c_leaked > 0 || !a_leaked;
    std::process::exit(if fix_failed { 1 } else { 0 });
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// 改造前的行为：只有 pid，Windows 建不出 job
    Legacy,
    /// 改造后：spawn 后立刻 attach
    Job,
}

/// 跑一轮完整剧本 → 返回「孙进程是否泄漏」
#[cfg(windows)]
fn probe_once(mode: Mode, title: &str) -> bool {
    println!("────────────────────────────────────────────");
    println!("{title}");

    // `ping -n 60` 跑约 60 秒，足够实验；输出丢 NUL 免得管道撑爆。
    let mut cmd = Command::new("cmd.exe");
    cmd.args(["/C", "ping -n 60 127.0.0.1 > NUL"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let mut child = cmd.spawn().expect("spawn cmd.exe 失败");
    let wrapper_pid = child.id();

    // ⭐ 两种建法紧贴 spawn —— 对照组和实验组**只差这一个函数**。
    let group = match mode {
        Mode::Legacy => legion_core::spawn::ProcessGroup::from_child_id(wrapper_pid),
        Mode::Job => legion_core::spawn::ProcessGroup::attach(&child),
    };

    println!(
        "   wrapper pid = {wrapper_pid}, is_supported() = {}",
        group.is_supported()
    );

    // 等孙进程起来
    std::thread::sleep(Duration::from_millis(600));
    let kids = children_of(wrapper_pid);
    if kids.is_empty() {
        println!("   ❌ 孙进程没起来 —— 样本无效，跳过");
        let _ = child.kill();
        let _ = child.wait();
        return false;
    }
    let (grandkid_pid, grandkid_name) = kids[0].clone();
    println!("   孙进程 = {grandkid_name} pid={grandkid_pid}");

    // 走真实生产路径
    let outcome = legion_core::spawn::reap(&mut child, group, Duration::from_millis(300));
    println!("   reap → {outcome:?}");

    std::thread::sleep(Duration::from_millis(400));
    let wrapper_alive = is_alive(wrapper_pid);
    let grandkid_alive = is_alive(grandkid_pid);

    println!(
        "   wrapper  : {}",
        if wrapper_alive {
            "还活着 ❌"
        } else {
            "已收掉 ✓"
        }
    );
    println!(
        "   孙进程   : {}",
        if grandkid_alive {
            "还活着 ❌（孤儿）"
        } else {
            "已收掉 ✓"
        }
    );

    // 收尾：别留垃圾
    if grandkid_alive {
        let _ = Command::new("taskkill")
            .args(["/F", "/PID", &grandkid_pid.to_string()])
            .output();
    }
    if wrapper_alive {
        let _ = Command::new("taskkill")
            .args(["/F", "/PID", &wrapper_pid.to_string()])
            .output();
    }

    grandkid_alive
}

/// 竞态压测：`spawn` 紧贴 `attach`，跑 N 轮看漏几轮。
///
/// 为什么要测：Windows 的 assign 只能**事后**做（std 不给 `CREATE_SUSPENDED`
/// 的主线程句柄）。从 `CreateProcessW` 返回、到 `AssignProcessToJobObject`
/// 之间有个窗口 —— 子进程若在这期间就 spawn 了孙进程，后者逃在 job 外。
///
/// 这个数字就是「窗口在实践中到底有多大」的答案。
#[cfg(windows)]
fn race_test(rounds: usize) -> usize {
    println!("────────────────────────────────────────────");
    println!("C 竞态压测：100 轮 spawn→attach→立刻 reap（不等孙进程起来）");

    let mut leaked = 0;
    for i in 0..rounds {
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/C", "ping -n 30 127.0.0.1 > NUL"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                println!("   [{i}] spawn 失败：{e}");
                continue;
            }
        };
        // ⚠️ 零间隔 attach —— 这就是「窗口最小」的样子
        let group = legion_core::spawn::ProcessGroup::attach(&child);

        // 给孙进程一点时间起来（否则「没漏」是因为还没生，不是被抓进 job 了）
        std::thread::sleep(Duration::from_millis(150));

        // 先记下此刻所有后代，再 reap
        let before = children_of(child.id());
        let _ = legion_core::spawn::reap(&mut child, group, Duration::from_millis(100));
        std::thread::sleep(Duration::from_millis(150));

        let survivors: Vec<_> = before.into_iter().filter(|(p, _)| is_alive(*p)).collect();
        if !survivors.is_empty() {
            leaked += 1;
            println!("   [{i}] ⚠️ 逃出去 {} 个：{:?}", survivors.len(), survivors);
            for (p, _) in survivors {
                let _ = Command::new("taskkill")
                    .args(["/F", "/PID", &p.to_string()])
                    .output();
            }
        }
    }

    println!("   完成：{leaked}/{rounds} 轮有残留");
    leaked
}
