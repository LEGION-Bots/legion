//! 端到端：**在真实的「残 PATH」下，机制能不能把工具找回来**（issue #200）。
//!
//! ⭐ 这个文件模拟 **launchd 启动 GUI app** 那个现场：
//! 进程继承到的 PATH 只有 `/usr/bin:/bin:/usr/sbin:/sbin`，
//! 然后看 `legion_core::spawn` 能不能把 `cargo` / `node` / `uvx` 找回来。
//!
//! # ⚠️⚠️ 为什么这里只有**一个** `#[test]`（2026-11-05 评审抓到的真 bug）
//!
//! 第一版拆成了三个测试。`cargo test` **默认多线程并行跑同一个文件里的测试**，
//! 而三个测试**都在改同一个进程的环境变量**（`PATH` / `SHELL`）——
//! 于是互相污染，实测 **8 次跑 2 次红**。
//!
//! 具体怎么红的：
//!
//! ```text
//! thread A: set_var("SHELL", "/bin/false")        ← 测降级
//! thread B: ensure_path()                          ← OnceLock，只跑一次！
//!           └→ 探测用的是 A 刚设的 SHELL ⇒ 失败 ⇒ 永久降级
//! thread A: 恢复 SHELL
//! thread B: 断言「环境里 PATH == ensure_path 算出的」 ⇒ 不相等 ⇒ 红
//! ```
//!
//! 更糟的是它**随机** —— 绿的时候你以为验过了。这正是「测试绿 ≠ 对」。
//!
//! ⇒ 合成一个测试，三步串行。进程环境只有一个，就不能让两个线程同时改它。
//!
//! # 为什么可以放心改进程的 `PATH`
//!
//! 集成测试每个文件是**独立进程** ⇒ 改坏了也只污染自己。

use legion_core::spawn;

/// launchd 给 GUI app 的原始 PATH —— 这就是我们一切麻烦的起点。
const RESIDUAL_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// 记录改动前的环境，`Drop` 时恢复 —— 让每一步都能独立使用。
struct EnvGuard {
    path: String,
    shell: Option<String>,
}

impl EnvGuard {
    fn capture() -> Self {
        Self {
            path: std::env::var("PATH").unwrap_or_default(),
            shell: std::env::var("SHELL").ok(),
        }
    }

    fn restore(&self) {
        std::env::set_var("PATH", &self.path);
        match &self.shell {
            Some(s) => std::env::set_var("SHELL", s),
            None => std::env::remove_var("SHELL"),
        }
    }
}

#[test]
fn residual_path_scenarios() {
    // ─────────────────────────────────────────────────────────────
    // 第 1 步：从残 PATH 出发，`resolve_path()` 必须找回更多目录
    // ─────────────────────────────────────────────────────────────
    step_residual_path_recovers_more();

    // ─────────────────────────────────────────────────────────────
    // 第 2 步：`ensure_path()` 真改进程环境，且幂等
    //         ⚠️ 必须在第 3 步**之前** —— 第 3 步会污染 SHELL
    // ─────────────────────────────────────────────────────────────
    step_ensure_path_sets_env_and_is_idempotent();

    // ─────────────────────────────────────────────────────────────
    // 第 3 步：探测失败时**优雅降级**，不 panic、不返回空 PATH
    // ─────────────────────────────────────────────────────────────
    step_probe_failure_degrades_gracefully();
}

/// ⭐ 核心判据：**从残 PATH 出发，`resolve_path()` 必须能找回更多目录。**
///
/// 它不验「具体某条路径在不在」（那跟机器有关），只验「机制起作用了吗」：
///
/// | 层 | 从哪来 |
/// |---|---|
/// | L1 | `/etc/paths` + `/etc/paths.d/*` |
/// | L3 | 探测用户登录 shell（可能失败） |
/// | 兜底 | `/usr/local/bin`、`~/.cargo/bin`、`~/.local/bin` … |
///
/// 三层里**任何一层起作用**，结果都会比 4 条多。
fn step_residual_path_recovers_more() {
    let guard = EnvGuard::capture();
    std::env::set_var("PATH", RESIDUAL_PATH);

    let r = spawn::resolve_path();
    guard.restore();

    let entries: Vec<&str> = r.value.split(':').filter(|s| !s.is_empty()).collect();

    assert!(
        entries.len() > 4,
        "从残 PATH 出发只拿到 {} 条 —— 机制没起作用：\n{}",
        entries.len(),
        r.value
    );

    // 静态兜底必须在了（**最后一道**保险，不依赖任何外部条件）。
    assert!(
        r.contains("/usr/local/bin"),
        "静态兜底没生效，PATH 里没有 /usr/local/bin：\n{}",
        r.value
    );

    // 机器上真有 `~/.cargo/bin` 的话，它必须被包含 ——
    // 「cargo 找不到」是这个 issue 的起因，这条是它的直接判据。
    if let Ok(home) = std::env::var("HOME") {
        let cargo_bin = format!("{home}/.cargo/bin");
        if std::path::Path::new(&cargo_bin).is_dir() {
            assert!(
                r.contains(&cargo_bin),
                "机器上有 {cargo_bin} 但最终 PATH 里没有它：\n{}",
                r.value
            );
        }
    }

    // ⭐ 说清「探测成没成」—— 这决定了这次跑出来的结果能证明多少：
    //
    //   探测成功 ⇒ L3 也贡献了（`node` / `uvx` 这类只在 mise 里的工具能拿到）
    //   探测失败 ⇒ 只剩 L1 + 兜底（`cargo` 有，`node` / `uvx` **没有**）
    //
    // ⚠️ 后者**不是失败**（降级是设计），但它意味着这次运行**证明不了
    //   「node/uvx 在残 PATH 下也能拿到」**。别把降级态当成功态汇报。
    eprintln!(
        "[info] 残 PATH → {} 条；L3 探测 {}；L1 {} 条",
        entries.len(),
        if r.probe_succeeded() {
            "成功"
        } else {
            "失败/降级"
        },
        r.system.len()
    );
}

/// `ensure_path()` 必须**真的改了进程环境**，而且**幂等**。
fn step_ensure_path_sets_env_and_is_idempotent() {
    std::env::set_var("PATH", RESIDUAL_PATH);

    let first = spawn::ensure_path();
    let second = spawn::ensure_path();

    // 幂等：同一个 `OnceLock`，返回同一个引用。
    assert_eq!(
        first as *const spawn::PathResolution, second as *const spawn::PathResolution,
        "ensure_path 不是幂等的（探测被重跑了）"
    );

    let now = std::env::var("PATH").unwrap_or_default();
    assert_eq!(now, first.value, "`ensure_path()` 没把结果写进进程环境");
    assert!(
        !now.contains("::"),
        "写进环境的 PATH 有空段（会被当成当前目录）：{now}"
    );

    // 已经算过了 ⇒ `current_path_resolution()` 应该有东西。
    assert!(
        spawn::current_path_resolution().is_some(),
        "ensure_path 跑过了，current_path_resolution 还是 None"
    );

    eprintln!(
        "[info] ensure_path 后 {} 条（探测 {}）",
        now.split(':').filter(|s| !s.is_empty()).count(),
        if first.probe_succeeded() {
            "成功"
        } else {
            "失败/降级"
        }
    );
}

/// ⚠️ `SHELL=/bin/false` 是最常见的现场（用户把登录 shell 设成 nologin）。
///
/// 那时 `probe_user_shell_path()` 返回 `None`，机制必须降级到 L1 + 兜底，
/// **而不是 panic 或者返回空 PATH**（空 PATH 比残 PATH 更糟 —— 连 `sh` 都找不到）。
#[cfg(unix)]
fn step_probe_failure_degrades_gracefully() {
    let guard = EnvGuard::capture();

    std::env::set_var("SHELL", "/bin/false");
    std::env::set_var("PATH", RESIDUAL_PATH);

    // 不 panic 就是通过的一半。
    let r = spawn::resolve_path();

    guard.restore();

    // 另一半：降级之后 PATH **不能是空的**。
    assert!(
        !r.value.is_empty(),
        "探测失败后 PATH 变空了 —— 这比原来更糟"
    );
    assert!(
        r.contains("/usr/bin"),
        "降级后连 /usr/bin 都没了：\n{}",
        r.value
    );
    assert!(
        r.contains("/usr/local/bin"),
        "降级后静态兜底没了：\n{}",
        r.value
    );

    eprintln!(
        "[info] SHELL=/bin/false 时 → {} 条（探测{}）",
        r.value.split(':').filter(|s| !s.is_empty()).count(),
        if r.probe_succeeded() {
            "竟然成功了？"
        } else {
            "如期失败，已降级"
        }
    );
}

/// 非 unix 没有 `SHELL` 这套东西，跳过。
#[cfg(not(unix))]
fn step_probe_failure_degrades_gracefully() {}
