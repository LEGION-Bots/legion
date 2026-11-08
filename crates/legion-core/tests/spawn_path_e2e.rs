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
/// 「残 PATH」—— 模拟**最坏情况**：一个几乎什么都没有的 PATH。
///
/// ⚠️ **必须按平台给**（issue #254）：原来写死
/// `"/usr/bin:/bin:/usr/sbin:/sbin"`，在 Windows 上那不是「残 PATH」，
/// 而是**一串非法路径**（既不是绝对路径、也不存在）——
/// 拿它当输入，测的就不是「能不能从残 PATH 恢复」了。
///
/// 各平台的「极简但合法」长这样：
/// - unix：`/usr/bin` 这几条确实够跑基本命令
/// - windows：`C:\Windows\System32` 是最小可用集（powershell/cmd 都在）
#[cfg(not(windows))]
const RESIDUAL_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

#[cfg(windows)]
const RESIDUAL_PATH: &str = r"C:\Windows\System32;C:\Windows";

/// rustup 落点（`.cargo/bin`）在**这个平台**上的真实字符串。
///
/// ⚠️ **从 [`spawn::fallback_path_entries`] 里取，不要在这里重写一遍**
/// （issue #254 的教训：同一个量两处定义，迟早漂移）。
/// 产品代码知道 Windows 用 `\` + `USERPROFILE`、unix 用 `/` + `HOME`，
/// 测试跟着用就行。
///
/// 兜底列表里只有 `.cargo` 这条是「跨平台都有」的，其余
/// （`/usr/local/bin`、`/opt/homebrew/bin`）是 unix 专属。
fn cargo_bin_dir() -> String {
    spawn::fallback_path_entries()
        .into_iter()
        .find(|p| p.contains(".cargo"))
        .expect("兜底列表里必须有 rustup 落点 —— 那是本模块存在的起因")
}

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

    // ─────────────────────────────────────────────────────────────
    // 第 4 步：**宿主注入的 MISE_* 不能污染探测**（2026-11-05 真实踩到）
    // ─────────────────────────────────────────────────────────────
    step_host_injected_env_does_not_pollute_probe();

    // ─────────────────────────────────────────────────────────────
    // 第 5 步：**宿主注入的 PATH 目录**也不能漏进「用户视角」
    // ─────────────────────────────────────────────────────────────
    step_host_injected_path_does_not_pollute_probe();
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

    let entries = r.entries();

    // ⚠️ **跟输入比，别硬编码条数**（issue #254）。
    //
    // 原来写 `entries.len() > 4` —— 那个 4 是 **unix 残 PATH 的段数**
    // （`/usr/bin:/bin:/usr/sbin:/sbin`）。Windows 上残 PATH 只有 2 段
    // （`C:\Windows\System32;C:\Windows`），加兜底也就 3 段 ⇒ `> 4` 恒假，
    // 而产品行为其实完全正确（`C:\Windows\System32;C:\Windows;C:\Users\k\.cargo\bin`）。
    //
    // ⇒ 真正的不变式是「**结果比输入多**」（有层起作用了），
    //    那跟残 PATH 具体几段无关。
    let input_len = RESIDUAL_PATH
        .split(spawn::PATH_SEP)
        .filter(|s| !s.is_empty())
        .count();
    assert!(
        entries.len() > input_len,
        "从残 PATH（{input_len} 条）出发只拿到 {} 条 —— 机制没起作用：\n{}",
        entries.len(),
        r.value
    );

    // 静态兜底必须在了（**最后一道**保险，不依赖任何外部条件）。
    //
    // ⚠️ 兜底目录**按平台不同**（issue #254），所以这里 `#[cfg]` 分叉。
    //    判据：**「正确的期望值」是否随平台变化** —— 这里变，所以分叉；
    //    而且两边都写**实质断言**，不用 `!is_empty()` 糊（那只是「没全丢」，
    //    不是「兜底生效了」）。
    #[cfg(not(windows))]
    assert!(
        r.contains("/usr/local/bin"),
        "静态兜底没生效，PATH 里没有 /usr/local/bin：\n{}",
        r.value
    );
    #[cfg(windows)]
    assert!(
        r.contains(&cargo_bin_dir()),
        "静态兜底没生效，PATH 里没有 {}：\n{}",
        cargo_bin_dir(),
        r.value
    );

    // 机器上真有 rustup 落点的话，它必须被包含 ——
    // 「cargo 找不到」是这个 issue 的起因，这条是它的直接判据。
    if std::path::Path::new(&cargo_bin_dir()).is_dir() {
        assert!(
            r.contains(&cargo_bin_dir()),
            "机器上有 {} 但最终 PATH 里没有它：\n{}",
            cargo_bin_dir(),
            r.value
        );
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
        now.split(spawn::PATH_SEP).filter(|s| !s.is_empty()).count(),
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
    // ⚠️ 按平台写实质断言（issue #254），别用「非空」糊 ——
    //    降级场景要证的是「**兜底目录还在**」，不是「PATH 不是空的」。
    #[cfg(not(windows))]
    {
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
    #[cfg(windows)]
    {
        assert!(
            r.contains(&cargo_bin_dir()),
            "降级后静态兜底 {} 没了：\n{}",
            cargo_bin_dir(),
            r.value
        );
    }

    eprintln!(
        "[info] SHELL=/bin/false 时 → {} 条（探测{}）",
        r.entries().len(),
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

/// ⭐⭐ **宿主 app 注入的 `MISE_*` 不能污染探测**（2026-11-05 真实踩到）。
///
/// # 现场
///
/// 阿呆在 **ides 的环境里**跑 legion 的测试 —— ides 把 `MISE_DATA_DIR` 重定向到
/// 它自己的 `bin/mise-data`（ides 内置一套 mise，**legion 没有**）。
///
/// 结果：探测拿到 13 条，但 `node` / `npm` / `uv` / `uvx` 全 ✗ ——
/// 因为 mise 挂出来的是 `.../ides.desktop/bin/mise-data/installs/node`，
/// 那里根本没有工具。而用户自己开终端明明能用。
///
/// # 判据
///
/// **探测的语义是「用户自己开终端会看到什么」，不是「我这个进程看到什么」。**
///
/// # 怎么验（第一版验法失败了，记下来）
///
/// 第一版：设一个**不存在的** `MISE_DATA_DIR`，看它会不会出现在结果里。
/// ❌ **抓不住** —— 目录不存在 ⇒ mise hook 输出为空 ⇒ 什么都不挂。
/// 假数据太假，测了个空气。
///
/// 现在：**用一个假 shell 直接回报它收到的环境**。这是验机制本身，
/// 不依赖 mise 的任何行为：
///
/// ```sh
/// #!/bin/sh
/// printf '<start>%s<end>' "$MISE_DATA_DIR"     ← 把收到的值原样吐回来
/// ```
///
/// 剔除生效 ⇒ 吐回空 ⇒ 拿不到；没剔除 ⇒ 吐回那个值。
/// **判据：让子进程自己说它看到了什么，别从结果倒推。**
#[cfg(unix)]
fn step_host_injected_env_does_not_pollute_probe() {
    use std::io::Write as _;

    let guard = EnvGuard::capture();

    // 造一个假的 shell：唯一作用是把收到的 `MISE_DATA_DIR` 吐回来。
    let dir = std::env::temp_dir().join(format!("legion-probe-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let fake_shell = dir.join("fakeshell.sh");
    let marker_start = legion_core::spawn::SHELL_PROBE_START;
    let marker_end = legion_core::spawn::SHELL_PROBE_END;
    {
        let mut f = std::fs::File::create(&fake_shell).expect("建不了假 shell");
        // 把 `$MISE_DATA_DIR` 和 `$IDES_HOME` 都吐回来（两个都要验）。
        write!(
            f,
            "#!/bin/sh\nprintf '{marker_start}%s|%s{marker_end}' \"$MISE_DATA_DIR\" \"$IDES_HOME\"\n"
        )
        .unwrap();
    }
    let mut perms = std::fs::metadata(&fake_shell).unwrap().permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        perms.set_mode(0o755);
    }
    std::fs::set_permissions(&fake_shell, perms).unwrap();

    const INJECTED: &str = "/somewhere/injected-by-host-app";
    std::env::set_var("SHELL", &fake_shell);
    std::env::set_var("MISE_DATA_DIR", INJECTED);
    std::env::set_var("IDES_HOME", INJECTED);

    let got = spawn::probe_user_shell_path();

    guard.restore();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        got.as_deref().is_none_or(|v| !v.contains(INJECTED)),
        "宿主注入的变量泄漏进了探测子进程 —— 假 shell 回报的是：{got:?}\n\
         （期望 MISE_DATA_DIR 和 IDES_HOME 都被剔除，即回报空串）"
    );

    eprintln!("[info] 宿主注入变量剔除检查：假 shell 回报 = {got:?}");
}

/// 非 unix 没有这套东西。
/// 非 unix 没有这套东西。
#[cfg(not(unix))]
fn step_host_injected_env_does_not_pollute_probe() {}

/// ⭐ **宿主前置到 PATH 的目录不能漏进「用户视角」**（2026-11-05）。
///
/// # 现场（煊指出的）
///
/// ides 设计上考虑便携模式（装 U 盘），所以启动时**前置** 5 个目录到 PATH：
///
/// ```text
/// .../ides.desktop/bin/mise-data/shims              ← 21 个 shim
/// .../ides.desktop/bin/mise-data/installs/node/latest/bin
/// .../ides.desktop/bin/mise-data/installs/uv/...
/// .../ides.desktop/bin/mise-data/installs/protoc/latest/bin
/// .../ides.desktop/bin                              ← 含 mise 软链
/// ```
///
/// ⇒ 在 ides 里跑 legion 时，**当前进程 PATH ≠ 用户的 macOS PATH**。
///
/// # 判据
///
/// 「用户视角」= 用户开新终端会看到的。新终端继承 launchd 的极简 PATH，
/// **不继承**宿主 app 改过的 PATH。
///
/// # 怎么验
///
/// 往当前 PATH 里塞一个**假目录**（`/tmp/...`，绝不可能出现在
/// `/etc/paths` 或静态兜底里），然后看探测结果里有没有它。
#[cfg(unix)]
fn step_host_injected_path_does_not_pollute_probe() {
    let guard = EnvGuard::capture();

    const HOST_ONLY_DIR: &str = "/tmp/legion-test-host-only-bin-does-not-exist";
    std::env::set_var("PATH", format!("{HOST_ONLY_DIR}:{RESIDUAL_PATH}"));

    let r = spawn::resolve_path();

    guard.restore();

    // ① 探测**那层**绝不能带它（这是核心）。
    if let Some(probed) = &r.probed {
        assert!(
            !probed.contains(HOST_ONLY_DIR),
            "宿主前置到 PATH 的目录漏进了「用户视角」——\n\
             用户拿到的可能是宿主 app 那个版本的工具（能跑但不对）：\n{probed}"
        );
    }

    eprintln!(
        "[info] 宿主 PATH 注入检查：探测={}，探测结果含宿主目录={}",
        if r.probe_succeeded() {
            "成功"
        } else {
            "失败/降级"
        },
        r.probed
            .as_deref()
            .is_some_and(|p| p.contains(HOST_ONLY_DIR))
    );
}

/// 非 unix 跳过。
#[cfg(not(unix))]
fn step_host_injected_path_does_not_pollute_probe() {}
