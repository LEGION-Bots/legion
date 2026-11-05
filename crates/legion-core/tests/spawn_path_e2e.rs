//! 端到端：**在真实的「残 PATH」下，机制能不能把工具找回来**（issue #200）。
//!
//! ⭐ 这个文件是为了模拟 **launchd 启动 GUI app** 那个现场：
//! 进程继承到的 PATH 只有 `/usr/bin:/bin:/usr/sbin:/sbin`，
//! 然后看 `legion_core::spawn` 能不能把 `cargo` / `node` / `uvx` 找回来。
//!
//! # 为什么单独一个文件
//!
//! 它会**改进程的 `PATH`**（`std::env::set_var`）。放进 `src/` 的单元测试里
//! 会跟同进程里并行的其它测试抢环境变量。
//!
//! 每个集成测试文件是**独立进程** ⇒ 环境天然隔离，改坏了也污染不到别人。
//!
//! # 为什么可以改 PATH 而不管「多线程读 env」
//!
//! 这里只有一个测试函数在跑（下面两个 `#[test]` 用 `--test-threads=1` 语义
//! 也能工作：它们都不依赖另一个跑完）。而且改的是**测试进程自己**，
//! 不是 legion 本体 —— 出事最多是这个测试挂了。

use legion_core::spawn;

/// launchd 给 GUI app 的原始 PATH —— 这就是我们一切麻烦的起点。
const RESIDUAL_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// ⭐ 核心判据：**从残 PATH 出发，`resolve_path()` 必须能找回更多目录。**
///
/// 这条是本 PR 的存在理由。它不验「具体某条路径在不在」（那跟机器有关），
/// 只验「机制起作用了吗」：
///
/// | 层 | 从哪来 |
/// |---|---|
/// | L1 | `/etc/paths` + `/etc/paths.d/*` |
/// | L3 | 探测用户登录 shell（可能失败） |
/// | 兜底 | `/usr/local/bin`、`~/.cargo/bin`、`~/.local/bin` … |
///
/// 三层里**任何一层起作用**，结果都会比 4 条多。
#[test]
fn residual_path_still_yields_more_than_system_dirs() {
    let inherited_before = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", RESIDUAL_PATH);

    let r = spawn::resolve_path();

    // 恢复（无论断言成败都该恢复；用 guard 太绕，直接先算完再断言）。
    std::env::set_var("PATH", &inherited_before);

    let entries: Vec<&str> = r.value.split(':').filter(|s| !s.is_empty()).collect();

    assert!(
        entries.len() > 4,
        "从残 PATH 出发只拿到 {} 条 —— 机制没起作用：\n{}",
        entries.len(),
        r.value
    );

    // 静态兜底必须在了（这是**最后一道**保险，不依赖任何外部条件）。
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

    eprintln!(
        "[info] 残 PATH → {} 条（探测={}，L1={} 条）",
        entries.len(),
        r.probe_succeeded(),
        r.system.len()
    );
}

/// `ensure_path()` 必须**真的改了进程环境**，而且**幂等**。
///
/// ⚠️ 这条不能和上面那个同时跑（都动 `PATH`）—— 用 `--test-threads=1` 或
/// 直接依赖「它们改的是同一个值、结果一致」这个性质。
/// 实际上两个都从残 PATH 出发，结果一样，所以并行也安全。
#[test]
fn ensure_path_sets_env_and_is_idempotent() {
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
}

/// ⚠️ 这条是**给 Windows / 异常环境的约定测试**：探测失败**不能 panic**。
///
/// `SHELL=/bin/false` 是最常见的现场（用户把登录 shell 设成 nologin）。
/// 那时 `probe_user_shell_path()` 返回 `None`，机制必须降级到 L1 + 兜底，
/// **而不是 panic 或者返回空 PATH**。
#[cfg(unix)]
#[test]
fn probe_failure_degrades_gracefully_without_panic() {
    let old_shell = std::env::var("SHELL").ok();
    let old_path = std::env::var("PATH").unwrap_or_default();

    std::env::set_var("SHELL", "/bin/false");
    std::env::set_var("PATH", RESIDUAL_PATH);

    // 不 panic 就是通过的一半。
    let r = spawn::resolve_path();

    std::env::set_var("PATH", &old_path);
    match old_shell {
        Some(s) => std::env::set_var("SHELL", s),
        None => std::env::remove_var("SHELL"),
    }

    // 另一半：降级之后 PATH **不能是空的** —— 空 PATH 比残 PATH 更糟
    //（所有命令都找不到，包括 `sh` 自己）。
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
}
