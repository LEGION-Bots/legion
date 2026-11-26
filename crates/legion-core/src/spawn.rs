//! 统一 spawn 入口：**PATH 分层** + **孤儿回收**（issue #200）。
//!
//! # 这个模块解决什么
//!
//! legion 有 9 个 `Command::new` 的 spawn 点，此前各写各的：
//!
//! | 位置 | 之前 |
//! |---|---|
//! | `mcp/transport.rs` | 裸 spawn，`process_group(0)` + `SIGTERM`，无回收宽限 |
//! | `ides/fs_tools.rs` | 自己算 PATH + `SIGKILL` + 2 秒宽限（**踩过 4 个坑的成熟版**） |
//! | `browser/registry.rs` | 手写 `kill` / `taskkill` |
//! | `sensing.rs` / `browser/launch.rs` | 裸 spawn |
//!
//! 每加一个消费者就补一次丁 —— 这次收敛成一处。
//!
//! # PATH：分四层，明确「平台能承诺什么」
//!
//! GUI app（`.app`）由 launchd 启动，继承到的 PATH 只有
//! `/usr/bin:/bin:/usr/sbin:/sbin` —— **系统目录以外的整个世界都不在**。
//!
//! | 层 | 内容 | GUI 拿得到 | 该不该当契约 |
//! |---|---|---|---|
//! | **L0** | `/usr/bin` `/bin` `/usr/sbin` `/sbin` | ✅ launchd 保证 | **必须** |
//! | **L1** | `/etc/paths` + `/etc/paths.d/*` | ✅ macOS 官方注册表 | **必须** |
//! | **L2** | app 自带 bin | ✅ 自己控制 | **必须** |
//! | **L3** | 用户 shell rc（`.zshrc` / mise hook） | ❌ 天然拿不到 | 能白嫖就嫖，**不当基础** |
//!
//! > **判据**：平台只能承诺 L0+L1+L2。L3 是**加成**，不是契约。
//! > 某个工具只在 L3 里有 ⇒ 那不是「环境问题」，是「这个工具没被正确安装」。
//!
//! ## 为什么 L1 和 L3 都要，不是二选一
//!
//! 实测（2026-11-05，macOS x86_64）：
//!
//! ```text
//! 只读 /etc/paths + /etc/paths.d/*（L1）：
//!   cargo ✓（rustup 写了 /etc/paths.d/50-cargo）
//!   uv ✗ uvx ✗ node ✗ npm ✗      ← 这两个是 mise 从 .zshrc 挂的
//!
//! 探测用户 shell（L3，$SHELL -l -i -c 'echo $PATH'，0.11s）：
//!   全 ✓
//! ```
//!
//! ⇒ **L1 保底，L3 加成。** 探测失败（`SHELL=/bin/false`、fish 语法不同、超时）
//! 时仍然有 L1 可用；反过来只有 L3 的话，探测一失败就全空。
//!
//! # 为什么 `set_var` 一次就够，不用每个 spawn 点各设一次
//!
//! 实测（2026-11-05）：`Command::new` **默认继承父进程全部 env，包括 PATH**。
//! 用一个只打印 `$PATH` 的脚本当 MCP server 起来，子进程拿到的
//! `CHILD_PATH` 跟主进程 `ps eww` 里**一字不差**。
//!
//! ⇒ **修地基是一处，修消费者是每处。** 主进程 PATH 修好之后，
//! 所有裸 `Command::new` 的 spawn 点自动受益。
//!
//! # edition 与 `unsafe`
//!
//! workspace 是 `edition 2021` ⇒ `std::env::set_var` **不是 unsafe**。
//! ⚠️ 升到 2024 会变 unsafe（那时得多线程安全论证）。
//!
//! 调用时机：`main()` 里 `tauri::Builder::default()` **之前**那段单线程初始化 ——
//! 那时还没有别的线程在读环境变量。

use std::sync::OnceLock;

// ============================================================================
// PATH 分层
// ============================================================================

/// ⭐ PATH 里**段与段之间**的分隔符（issue #254）。
///
/// | 平台 | 分隔符 | 例 |
/// |---|---|---|
/// | unix | `:` | `/usr/bin:/bin` |
/// | **windows** | `;` | `C:\Windows;C:\Windows\System32` |
///
/// ## 为什么必须是个常量（2026-11-08 的 bug）
///
/// 这里原来**到处硬编码 `:`**（8 处产品代码 + 4 处测试）。在 unix 上没问题，
/// 但 Windows 的 PATH 是 `;` 分隔 —— 用 `:` 去切，`C:\Users\k` 会被切成
/// `C` 和 `\Users\k` 两段（盘符后面那个冒号）。实测后果：
///
/// ```text
/// 最终 PATH:
///    0. F                                    ← 裸盘符被切出来了
///    1. \rust-target\debug\...\out;F         ← 盘符丢了，; 混进段里
///   22. \WINDOWS\system32;C                  ← C:\WINDOWS\system32 被切开
/// ```
///
/// 而 `ensure_path()` 会把它 `set_var("PATH", ...)` 写进**主进程环境**
/// （`main.rs` 启动时就调）⇒ 之后所有 spawn 的子进程全部继承坏 PATH。
///
/// ## 使用纪律
///
/// **任何切/拼 PATH 的地方都必须用它，不许写字面量 `':'`。**
/// 判据：搜 `split(':')` / `join(":")` 应该只剩测试里的反例断言。
pub const PATH_SEP: char = if cfg!(windows) { ';' } else { ':' };

/// 把若干目录拼成一条 PATH 字符串（按当前平台的分隔符）。
///
/// ⚠️ 存在的理由：`vec.join(":")` 这种写法在 Windows 上是错的，
/// 但**编译器不会报** —— 它就是个普通字符串。所以把「拼 PATH」这件事
/// 收成一个函数，让写错的地方在类型/命名上就露馅。
pub fn join_path<S: AsRef<str>>(entries: &[S]) -> String {
    entries
        .iter()
        .map(|s| s.as_ref())
        .collect::<Vec<_>>()
        .join(&PATH_SEP.to_string())
}

/// 把一条 PATH 字符串切成段（丢掉空段）。
fn split_path(value: &str) -> impl Iterator<Item = &str> {
    value.split(PATH_SEP).filter(|s| !s.is_empty())
}

/// 用不可打印字符把 `$PATH` 包起来。
///
/// ⚠️ **必须用标记，不能取「最后一行」**：交互 shell 会往 stdout 打问候语、
/// 插件提示、`Last login: ...`。实测 `zsh -l -i -c` 在 macOS 上就会输出。
/// 取最后一行在「用户装了个开机打印日期的插件」那天就会静默取错。
pub const SHELL_PROBE_START: &str = "\u{1}LEGION_PATH_START\u{1}";
pub const SHELL_PROBE_END: &str = "\u{2}LEGION_PATH_END\u{2}";

/// 抓用户 shell PATH 的超时。
///
/// ⚠️ 用户的 `.zshrc` 里可能有联网插件（版本管理器 / 提示符框架），最坏情况
/// 能停好几秒。**宁可退回 L1 保底，也不能让启动卡住** ——
/// 一次 `ls` 等三秒，比找不到 `cargo` 更让人难受。
pub const SHELL_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// 从 `text` 里取出 `start` 与 `end` **之间**的内容。
///
/// 找不到任一端 ⇒ `None`（**不是空串** —— 空 PATH 和「没抓到」是两件事，
/// 前者会让命令全找不到）。多条时取**第一条**完整的。
pub fn extract_between(text: &str, start: &str, end: &str) -> Option<String> {
    let s = text.find(start)? + start.len();
    let e = text[s..].find(end)? + s;
    let inner = &text[s..e];
    if inner.is_empty() {
        None
    } else {
        Some(inner.to_string())
    }
}

/// 合并两段 PATH：`primary` 在前，`extra` 里**没出现过的**接在后面。
///
/// 去重是必须的 —— 用户 shell 的 PATH 本来就包含 `/usr/bin` 这些，
/// 原样拼上去会让 PATH 里同一目录出现两次（每条命令多一次 stat）。
///
/// ⚠️ **分隔符走 [`PATH_SEP`]**（unix `:` / windows `;`）。
///
/// ⚠️ 输入和输出**必须是同一个分隔符** —— 否则会「切开是对的、拼回去还是坏的」。
/// 这条不是废话：`merge_paths` 的入参是**字符串**，编译器不会替你把关
/// （issue #254 就是这么漏的）。
pub fn merge_paths(primary: &str, extra: &str) -> String {
    let mut seen: Vec<&str> = Vec::new();
    let mut out: Vec<&str> = Vec::new();
    for seg in split_path(primary).chain(split_path(extra)) {
        if seen.contains(&seg) {
            continue;
        }
        seen.push(seg);
        out.push(seg);
    }
    join_path(&out)
}

/// 抓不到用户 shell 时**静态兜底**的目录。
///
/// 这些是「装完就有、但 GUI app 拿不到」的高频路径。宁可多列几个空目录
/// （PATH 里不存在的目录是无害的），也不要漏 —— 漏了就是下一个「找不到命令」。
///
/// ⚠️ `/opt/homebrew/bin` 是 **Apple Silicon** 的路径。x86_64 上它是空目录，
/// 但留着无害（而且换机器就对了）。这就是「名字不等于现实」的样本：
/// 按「Mac 常见位置」的通用印象写，先别假设这台机器真的有。
///
/// ## Windows 上返回的是**另一套**（issue #254）
///
/// ⚠️ **不能直接把上面这几个 unix 路径塞给 Windows**，两个理由：
///
/// 1. **它们不是绝对路径**。`Path::new("/usr/local/bin").is_absolute()`
///    在 Windows 上返回 `false`（`has_root()` 是 true，但没有盘符/UNC 前缀）
///    ⇒ 塞进 PATH 只会让「每段都是绝对路径」这条不变式破掉。
/// 2. **它们多半根本不存在**。`/usr/local/bin` 在 Windows 上不是有效位置，
///    真正该兜的是 rustup / mise 那类「装了但可能不在系统 PATH」的用户落点。
///
/// 而且 Windows 上**本来就没有 mac 那个问题**：PATH 来自注册表，
/// 进程启动时继承得到，不存在「GUI app 拿不到 shell PATH」。
/// ⇒ 这里只做最小兜底，不照抄 unix 的清单。
pub fn fallback_path_entries() -> Vec<String> {
    #[cfg(windows)]
    {
        // Windows 的家目录是 `USERPROFILE`（`HOME` 是 Git Bash 之类才设的）。
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_default();
        let mut v = Vec::new();
        if !home.is_empty() {
            // rustup 的落点 —— 这正是本模块存在的起因（「cargo 找不到」），
            // 而且它**经常不在**系统 PATH 里（rustup 装完只改用户 PATH）。
            v.push(format!("{home}\\.cargo\\bin"));
        }
        v
    }

    #[cfg(not(windows))]
    {
        let home = std::env::var("HOME").unwrap_or_default();
        let mut v = vec![
            "/usr/local/bin".to_string(),
            "/opt/homebrew/bin".to_string(),
        ];
        if !home.is_empty() {
            v.push(format!("{home}/.cargo/bin"));
            v.push(format!("{home}/.local/bin"));
        }
        v
    }
}

/// **L1**：读 `/etc/paths` + `/etc/paths.d/*`（macOS 官方系统 PATH 注册表）。
///
/// 非 macOS 返回空（那里的系统 PATH 通常已由 shell / init 提供）。
///
/// ⚠️ 为什么不用 `path_helper`：那是 `/etc/zprofile` 在**登录 shell** 里调的，
/// GUI app 根本走不到那条路。这里直接读文件，等价且不依赖 shell。
pub fn system_path_entries() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        use std::fs;

        let mut out: Vec<String> = Vec::new();

        if let Ok(content) = fs::read_to_string("/etc/paths") {
            for line in content.lines() {
                let line = line.trim();
                if !line.is_empty() && !line.starts_with('#') {
                    out.push(line.to_string());
                }
            }
        }

        // 排序保证确定性：`read_dir` 的顺序是文件系统给的，不保证稳定。
        if let Ok(entries) = fs::read_dir("/etc/paths.d") {
            let mut files: Vec<_> = entries.filter_map(|e| e.ok()).collect();
            files.sort_by_key(|e| e.path());
            for entry in files {
                if let Ok(content) = fs::read_to_string(entry.path()) {
                    for line in content.lines() {
                        let line = line.trim();
                        if !line.is_empty() && !line.starts_with('#') {
                            out.push(line.to_string());
                        }
                    }
                }
            }
        }

        out
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

/// **探测用户 shell 时给子进程的「起步 PATH」**。
///
/// # 判据：探测的语义是「用户开一个新终端会看到什么」
///
/// 新终端继承的是 **launchd 给的极简 PATH**（`/usr/bin:/bin:/usr/sbin:/sbin`），
/// 再由 `/etc/zprofile` 的 `path_helper` 拼上 `/etc/paths`，最后由 `.zshrc` 加自己的。
/// **它继承的不是「我们这个进程的 PATH」。**
///
/// # ⚠️ 为什么不能用「当前进程 PATH」（2026-11-05 踩到的）
///
/// 如果 legion 是被另一个 app 拉起来的，那个 app 可能已经改写过了 PATH。
/// 实测（ides 的环境）：它把自己的 5 个目录**前置**：
///
/// ```text
/// .../ides.desktop/bin/mise-data/shims              ← 21 个 shim（node/npm/cargo…）
/// .../ides.desktop/bin/mise-data/installs/node/latest/bin
/// .../ides.desktop/bin/mise-data/installs/uv/...
/// .../ides.desktop/bin/mise-data/installs/protoc/latest/bin
/// .../ides.desktop/bin                              ← 含 mise 软链
/// ```
///
/// 拿这个当起步 PATH ⇒ 探测结果里会带上它们 ⇒ 用户看到的 `node` 可能是
/// **ides 那个版本的 node**，不是他自己的。**能跑但不对。**
///
/// ⇒ 用 **L1（`/etc/paths`）+ 静态兜底** 作起步 —— 那才是「新终端」的基线。
///
/// # 为什么不担心丢「用户从终端启动时手动加的 PATH」
///
/// `export PATH=/my/thing:$PATH && legion` 这种情况下那个 `/my/thing`：
///
/// 1. 本来就该由 `.zshrc` 管（那是「用户视角」的正规存放处）；
/// 2. 就算 `.zshrc` 不管，[`resolve_path`] 最后还会 **merge 继承的 PATH**，
///    不至于丢。
///
/// # 另一个作用：解决鸡生蛋
///
/// `.zshrc` 里 `eval "$(mise activate zsh)"` 这种「靠 PATH 找 mise」的写法，
/// 在极简起步 PATH 下会找不到 `mise` ⇒ 激活失败 ⇒ 探测也拿不到 mise 的路径。
/// 所以兜底目录（`/usr/local/bin` / `~/.local/bin` / `~/.cargo/bin`）必须在 ——
/// 那些正是 mise / rustup / pipx 的常见落地。
pub fn probe_bootstrap_path() -> String {
    // L1 系统注册表（读文件，不依赖 shell）。
    let base = join_path(&system_path_entries());
    // + 静态兜底（解决鸡生蛋）。
    merge_paths(&base, &join_path(&fallback_path_entries()))
}

/// 探测时**必须剔除**的、由**宿主 app 注入**的环境变量前缀。
///
/// # 为什么（2026-11-05 真实踩到的）
///
/// 探测的语义是「**用户自己开终端会看到什么**」。但探测子进程继承当前进程的
/// 环境 —— 而如果 legion 是被别的 app 拉起来的（或用户环境里已有这些变量），
/// 子进程看到的就不是用户的终端。
///
/// 实测（ides 的环境里跑）：
///
/// ```text
/// 带 MISE_DATA_DIR（ides 重定向到自己 bin/mise-data）：
///   .../ides.desktop/bin/mise-data/installs/node/latest/bin   ← 那里没有工具
/// 不带（用户真实视角）：
///   ~/.local/share/mise/installs/node/latest/bin              ← 真的有
/// ```
///
/// ⇒ 探测拿到的 13 条里 `node` / `npm` / `uv` / `uvx` **全 ✗**，
///   而用户自己开终端明明能用。
///
/// # 为什么剔除是安全的
///
/// 用户的 `.zshrc` 里如果**自己设了** `MISE_*`，`-l -i` 执行过程中会**重新生效**
/// ⇒ 剔除继承来的那份不会丢掉用户的真实配置，只会丢掉**宿主注入的**那份。
///
/// ⚠️ 前缀匹配（`MISE_*`）而不是逐个列举：mise 的变量一直在增加
/// （`MISE_DATA_DIR` / `MISE_CONFIG_DIR` / `MISE_CACHE_DIR` / `MISE_SHIMS_DIR` …），
/// 漏一个就是同一类 bug 换个名字回来。
const HOST_INJECTED_ENV_PREFIXES: &[&str] = &["MISE_", "IDES_"];

/// 某变量是不是「宿主 app 注入的」。
pub fn is_host_injected_env(key: &str) -> bool {
    HOST_INJECTED_ENV_PREFIXES
        .iter()
        .any(|p| key.starts_with(p))
}

/// **L3**：解析用户**登录 + 交互** shell 的 `$PATH`。失败返回 `None`（调用方走 L1 保底）。
///
/// ## 为什么必须 `-l` 和 `-i` 两个都要
///
/// | 启动方式 | `cargo` | `node` | `uvx` |
/// |---|---|---|---|
/// | `sh -c` | ✗ | ✗ | ✗ |
/// | `zsh -c` | ✗ | ✗ | ✗ |
/// | `zsh -l -c` | ✓ | ✗ | ✗ |
/// | `zsh -l -i -c` | ✓ | ✓ | ✓ |
///
/// `-l`（登录）才让 `/etc/zprofile` 跑 `path_helper` ⇒ 读到 `/etc/paths.d/*`；
/// `-i`（交互）才读 `.zshrc` ⇒ 拿到 mise 挂的 node / uv。**少任何一个都只修一半。**
///
/// ## 同步 + 超时（为什么有线程）
///
/// `legion-core` **不引 tokio**（它的契约是纯同步的）。所以这里用
/// 「子线程跑命令 + 主线程 `recv_timeout`」实现同步超时。
///
/// ⚠️ 超时后**必须把探测进程杀掉** —— 否则我们就是在修孤儿回收的 PR 里自己造孤儿。
/// 实现方式是子线程先回传 pid，主线程超时后 `kill` 它。
#[cfg(unix)]
pub fn probe_user_shell_path() -> Option<String> {
    use std::io::Read as _;
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};

    // `$SHELL` 是登录时定下的用户默认 shell。取不到就按 macOS 默认值猜。
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
    // ⚠️ 转义小心：这里要的是 shell 收到 `printf '<start>%s<end>' "$PATH"`，
    //    即**一个双引号**。写成 `\\\"` 会让 zsh 把 `\"` 当字面引号 ⇒
    //    PATH 值会被包上引号（实测过：最终变成 `":/opt/homebrew/bin"` 这种脏段）。
    let script = format!("printf '{SHELL_PROBE_START}%s{SHELL_PROBE_END}' \"$PATH\"");

    // 子线程把 pid 和输出分别回传；主线程先等 pid，再等输出。
    let (pid_tx, pid_rx) = mpsc::channel::<Option<u32>>();
    let (out_tx, out_rx) = mpsc::channel::<Option<Vec<u8>>>();
    // 超时后用来杀掉还活着的探测进程。
    let killer: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));
    let killer_in_thread = Arc::clone(&killer);

    std::thread::spawn(move || {
        let mut cmd = std::process::Command::new(&shell);
        cmd.arg("-l")
            .arg("-i")
            .arg("-c")
            .arg(&script)
            // ⭐ 给探测用的 shell 一个**兜底起步 PATH**（解决鸡生蛋）。
            //    否则 `.zshrc` 里 `eval "$(mise activate zsh)"` 这种
            //    「靠 PATH 找 mise」的写法在残 PATH 下会失败。
            //    详见 [`probe_bootstrap_path`]。
            .env("PATH", probe_bootstrap_path())
            // stdin 必须是 null：交互 shell 可能等输入，接管道会卡住。
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            // 交互 shell 会往 stderr 打「no job control」这类噪音，直接丢。
            .stderr(std::process::Stdio::null());

        // ⚠️ 剔除**宿主 app 注入的**变量（`MISE_*` / `IDES_*`）。
        //    不剔的话，探测看到的是「宿主 app 的终端」而不是「用户的终端」。
        //    详见 [`HOST_INJECTED_ENV_PREFIXES`]。
        //
        //    用前缀**遍历**而不是逐个列举 —— mise / ides 的变量一直在增加，
        //    漏一个就是同一类 bug 换个名字回来。
        for (k, _) in std::env::vars() {
            if is_host_injected_env(&k) {
                cmd.env_remove(&k);
            }
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(_) => {
                let _ = pid_tx.send(None);
                let _ = out_tx.send(None);
                return;
            }
        };

        if let Ok(mut slot) = killer_in_thread.lock() {
            *slot = Some(child.id());
        }
        let _ = pid_tx.send(Some(child.id()));

        // ⚠️ 不能用 `wait_with_output()` —— 它会消费 child，而我们要先拿到 pid。
        //    这里手动读 stdout + wait。
        let mut buf = Vec::new();
        if let Some(mut stdout) = child.stdout.take() {
            let _ = stdout.read_to_end(&mut buf);
        }
        let _ = child.wait();
        if let Ok(mut slot) = killer_in_thread.lock() {
            *slot = None; // 已经自己结束了，别让主线程再杀
        }
        let _ = out_tx.send(Some(buf));
    });

    // 先等 pid（最多等超时，起不来就别等了）。
    let _ = pid_rx.recv_timeout(SHELL_PROBE_TIMEOUT);
    let output = match out_rx.recv_timeout(SHELL_PROBE_TIMEOUT) {
        Ok(v) => v,
        Err(_) => {
            // 超时：把还活着的探测进程杀掉，别留孤儿。
            if let Ok(mut slot) = killer.lock() {
                if let Some(pid) = slot.take() {
                    unsafe {
                        libc::kill(pid as i32, libc::SIGKILL);
                    }
                }
            }
            None
        }
    }?;

    let text = String::from_utf8_lossy(&output);
    extract_between(&text, SHELL_PROBE_START, SHELL_PROBE_END)
}

/// 非 unix 平台没有这套问题（也拿不到 `sh -c` 的同样语义），返回 `None`。
#[cfg(not(unix))]
pub fn probe_user_shell_path() -> Option<String> {
    None
}

/// `ensure_path()` 的结果 —— 留下「每一层各贡献了什么」，方便排查。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathResolution {
    /// 最终写进进程环境的 PATH。
    pub value: String,
    /// L3 探测到的（`None` = 没探到或探超时了）。
    pub probed: Option<String>,
    /// L1 从 `/etc/paths*` 读到的目录。
    pub system: Vec<String>,
    /// 进 `set_var` 之前进程原本的 PATH。
    pub inherited: String,
}

impl PathResolution {
    /// 最终 PATH 里有没有这个目录。
    pub fn contains(&self, dir: &str) -> bool {
        split_path(&self.value).any(|s| s == dir)
    }

    /// 最终 PATH **按段切开**（平台分隔符，丢空段）。
    ///
    /// ⚠️ **调用方一律用这个，别自己 `split(':')`**（issue #254）。
    ///
    /// 这个方法是 2026-11-08 补的，起因很值得记：
    /// 修完分隔符后跑 `examples/path_report.rs` 验证，**打印出来还是坏的**
    /// （`0. F` / `1. \rust-target\...;F`）—— 差点以为改动没生效。
    /// 实际是 **example 自己 `value.split(':')` 切了一遍**：
    /// 产品修好了，展示层还在按老方式切。
    ///
    /// ⇒ 教训：**一个量只能有一处「怎么切」的定义**。多一处，就多一个
    /// 「看起来还是坏的」的假象。
    pub fn entries(&self) -> Vec<&str> {
        split_path(&self.value).collect()
    }

    /// 探测是否成功（`false` ⇒ 只有 L1 + 静态兜底，是降级状态）。
    pub fn probe_succeeded(&self) -> bool {
        self.probed.is_some()
    }
}

/// **纯计算**：把四层合成最终 PATH，**继承的那一段由调用方给**。
///
/// 顺序：**L3 探测结果**（用户意图最权威）→ **L1 系统注册表** → **继承的** → **静态兜底**。
/// 全段去重、丢空段。
///
/// ## 为什么 `inherited` 是入参而不是内部 `env::var("PATH")`（#1015）
///
/// 这个函数上一条注释原本就写着「不碰进程环境，可单测」，但实现里**偷读了**
/// `std::env::var("PATH")` —— 于是它没法单测，测试只能 `set_var("PATH", …)`
/// 来造场景。而 `std::env` 是**进程级**的、`cargo test` 默认多线程：
///
/// ```text
/// thread A（spawn::tests）  set_var("PATH", 污染值)
/// thread B（processes::registry_tests）Command::new("sh").spawn() → NotFound
/// ```
///
/// 两边的锁域不相交（A 拿 `spawn::tests` 的私有锁，B 拿 `processes::TEST_SERIAL`），
/// 所以护不住。同一个洞在 `browser` 那边已经踩过一次（「两把锁 = 没锁」）。
///
/// ⇒ 把「读进程环境」收成**唯一一处**（[`resolve_path`]），本函数只做纯合成。
/// 测试给入参就行，**一行 `set_var` 都不用写**。
///
/// ⚠️ **仍然读** `HOME` / `SHELL`（经 [`fallback_path_entries`] / [`probe_user_shell_path`]）：
/// 那是机器的属性，不是测试会改的量。真要较真，静态闸门
/// [`crate::lint_test_env`] 会拦住「测试改了一个生产代码会读的变量」。
/// **纯计算**：四层**全部由调用方给**，一次合成。
///
/// 顺序：探测 → L1 → 继承 → 静态兜底（全段去重，保留第一次出现的那层）。
///
/// ## 为什么四层都要入参（#1053 的教训）
///
/// 原来只有 `inherited` 是入参（#1015 为了消掉 `set_var`），另外三层仍在函数里
/// 现读 —— 于是一个**纯顺序问题**只能在那台机器上验：
///
/// ```text
/// 本机（Windows/Linux）  system 恒空、兜底只有 rustup 落点 ⇒ 「层间重叠」这个前提不存在
/// macOS              /usr/local/bin 同时属于 L1 和兜底 ⇒ 重叠才显形
/// ```
///
/// ⇒ 四层拆开之后，Linux CI 也能喂 macOS 的层数据，**顺序语义在所有平台每次都跑**。
/// 这不是洁癖：端到端那条测试在「探测成功且覆盖全部兜底」时**一条断言都不执行**
/// （见 [`fallback_order_violations`] 的说明），必须另有纯函数测试兜住。
fn merge_layers(
    probed: Option<&str>,
    system: &[String],
    inherited: &str,
    fallback: &[String],
) -> PathResolution {
    // 一段一段叠：前面的优先。
    let mut merged = String::new();
    if let Some(p) = probed {
        merged = merge_paths(&merged, p);
    }
    merged = merge_paths(&merged, &join_path(system));
    merged = merge_paths(&merged, inherited);
    merged = merge_paths(&merged, &join_path(fallback));

    PathResolution {
        value: merged,
        probed: probed.map(str::to_string),
        system: system.to_vec(),
        inherited: inherited.to_string(),
    }
}

pub fn resolve_path_with_inherited(inherited: &str) -> PathResolution {
    merge_layers(
        probe_user_shell_path().as_deref(),
        &system_path_entries(),
        inherited,
        &fallback_path_entries(),
    )
}

/// 合成最终 PATH，继承段取自**当前进程环境**。
///
/// ⚠️ **这是本模块唯一读 `PATH` 的地方** —— 想改它先看 [`resolve_path_with_inherited`]
/// 的文档（那里讲了为什么读环境必须只有一处）。
pub fn resolve_path() -> PathResolution {
    resolve_path_with_inherited(&std::env::var("PATH").unwrap_or_default())
}

static RESOLVED: OnceLock<PathResolution> = OnceLock::new();

/// ⭐ **修地基**：探测一次、`set_var` 一次，之后所有子进程自动继承。
///
/// 幂等 —— 多次调用只跑一次探测。
///
/// ## 调用时机（很重要）
///
/// 必须在**任何 spawn 之前**，且最好是**单线程**阶段：
/// `main()` 里 `tauri::Builder::default()` 之前那段初始化就正好。
///
/// ## 为什么要 `set_var` 而不是让每个 spawn 点各配一次
///
/// 实测：`Command::new` 默认继承父进程全部 env。修好主进程 ⇒
/// bash 工具、MCP transport、浏览器、以后所有 spawn 全部自动受益。
/// **修消费者是每处，修地基是一处。**
pub fn ensure_path() -> &'static PathResolution {
    RESOLVED.get_or_init(|| {
        let started = std::time::Instant::now();
        let resolved = resolve_path();
        // SAFETY(逻辑上的，不是内存上的)：edition 2021 里 `set_var` 不是 unsafe。
        // 这里的危险性在于「别的线程正在读环境变量」。调用时机被约束在
        // 单线程初始化阶段（见上方文档），所以是安全的。
        std::env::set_var("PATH", &resolved.value);

        // ⭐ 日志放在这里（跟着逻辑走），不放在壳里 ——
        //    AGENTS.md §5.5：日志是「用户报 bug 时帮我定位」的手段。
        //    用户报「命令找不到」时，第一个要回答的就是「你那一次 PATH 到底是什么」。
        tracing::info!(
            target: "legion::spawn",
            probe_ok = resolved.probe_succeeded(),
            l1_entries = resolved.system.len(),
            path_entries = split_path(&resolved.value).count(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            path = %resolved.value,
            "PATH 已解析（L3 探测 + L1 系统目录 + 继承 + 静态兜底）"
        );

        // ⚠️ 这条**只在降级时**才写。正常时不写 —— 日志里每多一行噪音，
        //    出事时就多一秒找不到那行真话（§5.5 的「不能就别打」）。
        if !resolved.probe_succeeded() {
            tracing::warn!(
                target: "legion::spawn",
                "拿不到用户 shell 的 PATH（SHELL 异常 / 超时）—— 已降级到 /etc/paths + 静态兜底。\
                 mise 装的 uv / node / npm 可能找不到；MCP server 可能起不来。"
            );
        }

        resolved
    })
}

/// 已经算过的 PATH（没调过 `ensure_path` 就返回 `None`）。
pub fn current_path_resolution() -> Option<&'static PathResolution> {
    RESOLVED.get()
}

// ============================================================================
// 孤儿回收
// ============================================================================

/// 一个子进程的**进程组 id**（unix）。
///
/// ## 为什么需要
///
/// `Child::kill()` 只杀**直接子进程**。而很多进程是 wrapper 起的：
///
/// ```text
/// legion ──spawn──> uvx / npx / sh -c（直接子进程）  ← Child::kill() 杀的是它
///                     └──spawn──> node / python / sleep（真正的活）  ← 变孤儿！
/// ```
///
/// 实测（2026-11-03，最小验证）：
///
/// ```text
/// 41470  bash -c 'sleep 300'      ← wrapper
/// ---- kill wrapper ----
/// 41471  41473  41474             ← 孙进程还活着（PPID=1）
/// ```
///
/// ## 怎么修
///
/// spawn 时 `process_group(0)` ⇒ 子进程成为**新进程组的组长**（pgid = 它的 pid）
/// ⇒ 回收时 `kill(-pgid)` 一条命令收掉**整棵树**。
///
/// ## 判据
///
/// > **只要 spawn 的是 `uvx` / `npx` / `sh -c` 这类 wrapper，
/// > `child.kill()` 就一定不够。**
/// >
/// > 判据：**看进程树有没有比 `Child` 更深的一层。**
///
/// ## Windows
///
/// **没有进程组这个概念**，用的是 **Job Object**：整棵树归属一个 job，
/// 关掉 job handle（配 `KILL_ON_JOB_CLOSE`）就把 job 里所有进程一起带走。
///
/// ⚠️ **两者不是同一个东西，别混着理解**：
///
/// | | unix 进程组 | Windows Job |
/// |---|---|---|
/// | 归属方式 | spawn 时 `process_group(0)` 自动成组 | spawn **之后**手动 `assign_process` |
/// | 拿什么建 | **pid** 就够 | **进程句柄**（pid 不是 handle！） |
/// | 怎么杀 | `kill(-pgid, SIGKILL)` | 关 job handle / `TerminateJobObject` |
/// | 先礼后兵 | 有（`SIGTERM` → 宽限 → `SIGKILL`） | **没有**（Windows 无信号语义） |
///
/// ⇒ 所以 **Windows 必须用 [`Self::attach`]，不能用 [`Self::from_child_id`]**：
/// 后者只有 pid，建不出 job（`is_supported()` 会是 `false`，退回只杀直接子进程）。
///
/// ## 实测（2026-11-08，`examples/orphan_probe_win.rs`）
///
/// 改造前 Windows 上的真实现状 —— **`ReapOutcome::Killed` 是假绿**：
///
/// ```text
/// spawn cmd.exe /C ping  →  cmd.exe pid=45316，孙进程 PING.EXE pid=44700
/// reap(child, group)     →  ReapOutcome::Killed      ← 报告「杀掉了」
///   cmd.exe              →  已收掉 ✓
///   PING.EXE             →  还活着 ❌                 ← 孤儿
/// ```
///
/// 上游看到 `Killed` 就以为干净了，实际任务管理器里还在跑。
///
/// ## 平台边界（煊 2026-11-08 拍板）
///
/// **只支持 `unix` 和 `windows`。wasm 等平台不在支持范围 —— 直接跳过，别管。**
///
/// 表现是那些平台**编译失败**（字段只有 `#[cfg(unix)]` / `#[cfg(windows)]`
/// 两个变体，别处访问不到 `self.pgid` / `self.job`）。
///
/// ⚠️ **不要为它加空实现**。加一个「非 win/unix 返回无护栏 group」的
/// `#[cfg(not(any(unix, windows)))]` 分支，等于给一个我们根本不支持的平台
/// 造出「看起来能用、其实没有孤儿回收」的假象 —— 那比编译不过坏得多。
///
/// ⇒ 判据：**不支持就不假装支持**。要真上 wasm，那时再重新设计（它连
/// 子进程都没有，这整套抽象都得换），不是现在加个 stub 的事。
#[derive(Debug, Clone)]
pub struct ProcessGroup {
    /// unix：进程组 id（spawn 时 `process_group(0)` 设好 ⇒ pgid = 子进程 pid）
    #[cfg(unix)]
    pgid: Option<i32>,
    /// windows：Job Object（`KILL_ON_JOB_CLOSE`）
    ///
    /// ⚠️ 两层 `Option` 的原因，别化简：
    /// - 外层 = 「job 挂上了没有」（`None` ⇒ 没护栏，只能退回只杀直接子进程）
    /// - 内层槽 = 「`kill()` 要能**主动放掉**它」——drop 掉 `Job` ⇒ `CloseHandle`
    ///   ⇒ 内核按 `KILL_ON_JOB_CLOSE` 带走整个 job
    ///
    /// ⚠️ `Arc<Mutex<_>>` 是为了 `Clone` 之后**共享同一个 job**：
    ///   多个 clone 里任何一个调 `kill()`，其余看到的也是 `None`（幂等）。
    #[cfg(windows)]
    job: Option<std::sync::Arc<std::sync::Mutex<Option<win32job::Job>>>>,
}

impl ProcessGroup {
    /// 从子进程 **pid** 建。
    ///
    /// - **unix**：就是这个 —— 前提是 spawn 时设了 `process_group(0)`。
    ///   ⚠️ 没设就调，pgid 会等于**父进程**的组 ⇒ 回收时 `kill(-pgid)`
    ///   会杀掉 legion 自己！
    /// - **windows**：**建不出来**（Job 要进程句柄，pid 不是 handle），
    ///   返回一个无护栏的 group（`is_supported() == false`）。
    ///   ⇒ Windows 上请用 [`Self::attach`]。
    pub fn from_child_id(id: u32) -> Self {
        #[cfg(unix)]
        {
            let _ = id;
            Self {
                pgid: Some(id as i32),
            }
        }
        #[cfg(windows)]
        {
            let _ = id;
            Self { job: None }
        }
    }

    /// ⭐ **推荐入口**：`spawn()` 之后**立刻**调（中间别插别的活）。
    ///
    /// - **unix**：等价于 [`Self::from_child_id`]`(child.id())`
    /// - **windows**：建 Job + `limit_kill_on_job_close` + `assign_process(句柄)`
    ///
    /// ## 为什么 spawn 之后要「立刻」
    ///
    /// Windows 的 assign 只能事后做（std 不给 `CREATE_SUSPENDED` 的主线程句柄，
    /// 也没有 `PROC_THREAD_ATTRIBUTE_JOB_LIST`）。⇒ 从 `CreateProcessW` 返回到
    /// `AssignProcessToJobObject` 之间有个**理论窗口**：子进程若在这期间
    /// spawn 了孙进程，后者就逃在 job 外面。
    ///
    /// 把 attach 紧贴 spawn、中间不做任何事，窗口就只剩几行 Rust。
    ///
    /// ⚠️ 这个窗口**没有被消除，只被压到最小**。实测（2026-11-08）：
    /// `cmd.exe /C ping` 跑 100 轮「spawn → 立刻 attach」，**0 轮漏**。
    /// 想自己复现 / 换样本重验：`cargo run -p legion-core --example orphan_probe_win`
    /// （它同时跑对照组 A=无 job / 实验组 B=job / 压测 C）。
    ///
    /// ⚠️ 但 n=100 只证明「这个样本 + 这台机器抓得住」，**不是数学保证**。
    /// 真要做到零窗口得上 `CREATE_SUSPENDED` 或 `PROC_THREAD_ATTRIBUTE_JOB_LIST`，
    /// 而 std 两样都不给（见上）—— 记在这里，免得将来有人以为已经彻底解决。
    pub fn attach(child: &std::process::Child) -> Self {
        #[cfg(unix)]
        {
            Self::from_child_id(child.id())
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle as _;
            Self::attach_handle(child.as_raw_handle() as isize)
        }
    }

    /// windows：从**进程句柄**建 job 并挂上去（`attach` 的底层形态）。
    ///
    /// 给拿不到 `std::process::Child` 的调用方（如 `tokio::process::Child`，
    /// 它暴露 `raw_handle()` 而不是 std child）。
    ///
    /// ## 挂不上怎么办
    ///
    /// **不 panic，降级为无护栏** + `warn!`。理由：护栏是「保命特性」，
    /// 但它失败不该让 spawn 本身失败 —— 进程起来了但没护栏，比进程起不来好。
    ///
    /// ⚠️ 已知会挂不上的情况（都留了 warn，撞上再处理）：
    /// - **进程已经退出**（句柄还在，但不是活进程）
    /// - **legion 自己已在某个 job 里**且系统 < Win8（Win8+ 支持嵌套；
    ///   若父 job 设了 `JOB_OBJECT_LIMIT_BREAKAWAY_OK` 才行，否则要
    ///   `CREATE_BREAKAWAY_FROM_JOB` 标志）
    #[cfg(windows)]
    pub fn attach_handle(proc_handle: isize) -> Self {
        use std::sync::{Arc, Mutex};

        let built = (|| -> Result<win32job::Job, win32job::JobError> {
            let job = win32job::Job::create()?;
            let mut info = job.query_extended_limit_info()?;
            // ⭐ 核心一行：job handle 一关（进程崩溃 / 我们的 guard 被 drop），
            //    内核就把 job 里**所有**进程终止。这就是「孤儿回收」的实现。
            info.limit_kill_on_job_close();
            job.set_extended_limit_info(&info)?;
            // ⚠️ 要**句柄**不是 PID —— 传 PID 要么 assign 到别的进程，要么直接失败。
            job.assign_process(proc_handle)?;
            Ok(job)
        })();

        match built {
            Ok(job) => Self {
                job: Some(Arc::new(Mutex::new(Some(job)))),
            },
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "Job Object 护栏挂载失败 ⇒ 这个子进程**没有孤儿回收保护**，\
                     它派生的孙进程在 kill 之后会留下来。"
                );
                Self { job: None }
            }
        }
    }

    /// 一个**明确没有护栏**的 group。
    ///
    /// 给「拿不到 pid 也拿不到句柄」的调用方做占位（例如 `tokio` 的
    /// `Child::id()` 在子进程退出后返回 `None`、`raw_handle()` 也是 `None`）。
    ///
    /// ⚠️ **别拿 `from_child_id(0)` 当占位** —— 0 在 unix 上是个合法数字，
    /// 语义是「pid=0 的进程组」，不是「没有护栏」。两者会混。
    pub fn none() -> Self {
        #[cfg(unix)]
        {
            Self { pgid: None }
        }
        #[cfg(windows)]
        {
            Self { job: None }
        }
    }

    /// 这个平台有没有**整树回收**的能力。
    ///
    /// `false` ⇒ 只能杀直接子进程（孙进程会成孤儿）。
    pub fn is_supported(&self) -> bool {
        #[cfg(unix)]
        {
            self.pgid.is_some()
        }
        #[cfg(windows)]
        {
            self.job.is_some()
        }
    }

    /// 这个平台能不能「先礼」（发一个**请它自己退**的请求）。
    ///
    /// - unix：能（`SIGTERM`，见 [`Self::terminate`]）
    /// - windows：**不能** —— Windows 没有信号语义。
    ///
    ///   煊 2026-11-08 拍板：**不模拟**「先礼后兵」。
    ///   理由：Windows 上「优雅退出」的等价物是 `WM_CLOSE` 给窗口 /
    ///   `GenerateConsoleCtrlEvent` 给控制台进程组 —— 前者对无窗口的
    ///   `cmd.exe /C xxx` 无效，后者要共享控制台且经常收不到。
    ///   硬凑出来的「先礼」是**假的**，还会让上层以为有宽限期。
    ///
    /// ⇒ `reap()` 据此**跳过宽限等待**，不做无意义的时间浪费。
    pub fn can_terminate(&self) -> bool {
        #[cfg(unix)]
        {
            self.pgid.is_some()
        }
        #[cfg(windows)]
        {
            false
        }
    }

    /// 回收**整棵树**（unix 用 `SIGKILL`）。
    ///
    /// ## 为什么是 SIGKILL 不是 SIGTERM
    ///
    /// （`fs_tools.rs` 踩过这个：超时后要的是**确定收掉**，不是「请求它退出」。）
    ///
    /// `SIGTERM` 可以被忽略（很多 Python / Node 的 server 会注册 handler，
    /// 甚至 `trap '' TERM`）。而这里是**兜底回收**，调用方已经决定不要它了 ——
    /// 给 `SIGKILL` 才是确定的。
    ///
    /// ⚠️ 想「先礼后兵」（先 TERM、给宽限、再 KILL）的调用方，
    /// 应该在**自己那一层**做，别指望这个函数。
    ///
    /// ## Windows
    ///
    /// **没有 `SIGKILL`，也不需要**：把 `Job` 放掉 ⇒ `CloseHandle`
    /// ⇒ 内核按 `KILL_ON_JOB_CLOSE` 终止 job 里**所有**进程（含孙进程）。
    /// 这比 `TerminateProcess` 强得多 —— 后者只杀一个，前者收整棵树。
    ///
    /// ⚠️ 重复调用无害（job 已经被 take 掉，第二次是 no-op）。
    pub fn kill(&self) {
        #[cfg(unix)]
        if let Some(pgid) = self.pgid {
            // SAFETY: pgid 是我们自己的子进程组（spawn 时 process_group(0) 设的）。
            // kill 一个整数没有内存安全含义；杀错了也就是返回 ESRCH。
            unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            }
        }
        #[cfg(windows)]
        if let Some(slot) = &self.job {
            // `take()` 出来的 `Job` 在本行结束就 drop ⇒ CloseHandle ⇒ 整树死。
            if let Ok(mut slot) = slot.lock() {
                drop(slot.take());
            }
        }
    }

    /// 杀整棵树；**没有护栏时退化成杀掉直接子进程**。
    ///
    /// ## 为什么要有这个函数，而不是各处自己写 `kill()`
    ///
    /// [`Self::kill`] 在 `is_supported() == false` 时是**纯 no-op** ——
    /// 两个 `if let Some` 直接跳过，连一行日志都没有。
    ///
    /// 调用方只调 `kill()` 就以为杀掉了，会得到一个**最毒的假绿**：
    /// 报告成功、进程还活着、而句柄已经被丢掉了（再也碰不到它）。
    ///
    /// 这个语义（整树优先 → 退化到壳）在 `browser/registry.rs` 手写过一份，
    /// 而 `processes/registry.rs` 的 `stop()` / `close_all()` 各写了一遍
    /// **都漏了降级**（#874）。本模块文件头那句「每加一个消费者就补一次丁
    /// —— 这次收敛成一处」，指的就是这件事：
    /// **规则只该有一处，别让第二个消费者从头再推一遍。**
    ///
    /// ## 返回值
    ///
    /// - `true`  = 走的是整树回收（护栏有效，孙进程一起死）
    /// - `false` = **只杀了直接子进程**，它派生的孙进程还活着（成孤儿）
    ///
    /// ⚠️ 调用方**必须**把 `false` 当事实用掉（记日志 / 别把状态说成「全停了」）。
    /// 吞掉返回值 = 又回到「静默报告成功」。
    ///
    /// ## 两个顺序问题（都会让降级本身失效）
    ///
    /// 1. **先判 `is_supported()` 再 `kill()`**。Windows 上 `kill()` 会把 job
    ///    `take()` 掉，之后 `is_supported()` 恒为 `false` —— 顺序反了的话，
    ///    明明走了整树回收也会去补一次 `child.kill()`（无害但会误报 `false`）。
    /// 2. **`kill()` 要在 child 还活着时调**。unix 上子进程被 `wait` 回收后，
    ///    它的 pgid 可能被系统**复用**给新进程组，那时 `kill(-pgid)` 是杀别人。
    ///    所以本函数**不碰** `wait`，回收始终由调用方在 `kill` 之后做。
    pub fn kill_tree_or_child(&self, child: &mut std::process::Child) -> bool {
        let whole_tree = self.is_supported();
        self.kill();
        if !whole_tree {
            // 没护栏 ⇒ 至少别留下一个还在跑的壳。
            // 失败（已经退出 / 权限不足）不是错：调用方随后 `try_wait` 会看到终态。
            let _ = child.kill();
        }
        whole_tree
    }

    /// 原始的 pgid（**仅 unix**），给需要自己发信号的调用方。
    ///
    /// Windows 恒为 `None` —— Job 的句柄不是 pgid，
    /// 用 [`Self::is_supported`] 判断有没有护栏。
    pub fn raw(&self) -> Option<i32> {
        #[cfg(unix)]
        {
            self.pgid
        }
        #[cfg(windows)]
        {
            None
        }
    }

    /// 先礼：给**整组**发 `SIGTERM`（请它自己收尾）。
    ///
    /// 为什么要有这一步：很多 server 需要清理临时文件 / 关连接 /
    /// 给子进程收尾。直接 `SIGKILL` 会把它切成半截。
    ///
    /// ⚠️ **不能只靠这一步** —— `SIGTERM` 是可以被忽略的
    /// （`trap '' TERM`，很多 Python / Node server 会注册 handler）。
    /// 所以调用方必须在宽限之后补 [`Self::kill`]。
    ///
    /// ⚠️ **Windows 上是空操作**（没有信号语义，见 [`Self::can_terminate`]）。
    /// 判断「该不该等宽限」用 `can_terminate()`，别用 `is_supported()`：
    /// Windows 上 `is_supported()` 是 `true`（有 job），但 `can_terminate()` 是 `false`。
    pub fn terminate(&self) {
        #[cfg(unix)]
        if let Some(pgid) = self.pgid {
            unsafe {
                libc::kill(-pgid, libc::SIGTERM);
            }
        }
        #[cfg(windows)]
        {
            // 故意什么都不做 —— 理由见 `can_terminate()`。
            // 别「好心」在这里补 job 终止：那等于把 kill() 提前，宽限期是假的。
        }
    }
}

/// [`reap`] 的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReapOutcome {
    /// 已经退出了，不用动它。
    AlreadyExited,
    /// `SIGTERM` 就够了 —— 它自己退的（干净）。
    Exited,
    /// `SIGTERM` 被忽略/没起作用，靠 `SIGKILL` 收的。
    Killed,
    /// 预算用完它还在 —— **没收到**（Windows 上的孙进程 / 极端卡死）。
    StillRunning,
}

/// `SIGKILL` 之后再给它多久把进程变成可回收的。
///
/// 这个不需要长 —— `SIGKILL` 不能被忽略，内核对它没有商量余地。
const KILL_GRACE: std::time::Duration = std::time::Duration::from_millis(200);

/// 轮询间隔 —— 跟内核调度粒度一个量级，再小就是空转。
const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(10);

/// 在 `budget` 之内等 `child` 退出（**不阻塞到底**）。
fn wait_until(child: &mut std::process::Child, budget: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + budget;
    loop {
        // `try_wait` 会**回收**已退出的子进程（避免僵尸）。
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => {}
            // 已经是「被丢弃」状态之类 —— 当它退了，别再等。
            Err(_) => return true,
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// ⭐ **分级回收**一个子进程（连同它的进程组）。**有界**，不会无限等。
///
/// # 三步
///
/// 1. `SIGTERM` 给整组 —— 请它自己收尾（清理临时文件 / 关连接）
/// 2. 等 `term_grace` —— 还没退就 `SIGKILL` 整组
/// 3. 再等 [`KILL_GRACE`]，然后**放弃**（返回 [`ReapOutcome::StillRunning`]）
///
/// # 为什么必须「有界」
///
/// 这是 `fs_tools.rs` 真踩过的坑（skill §10③）：超时后裸 `child.wait()`
/// 会阻塞到命令自己结束 —— `killpg` 万一没生效，`sleep 30` 就等 30 秒
/// ⇒ **「超时」变成「等更久」，比不超时还糟。**
///
/// 本函数总耗时上限 = `term_grace + KILL_GRACE`，跟子进程无关。
///
/// # 参数 `term_grace`
///
/// `bash` 工具用 **2 秒**（那里用户已经等过 `timeout_secs` 了，多给 2 秒
/// 换「干净退出」划算）；`Drop` 里用 **短预算**（那里没人在等超时，不能
/// 让一次 `remove` 卡 2 秒）。**分寸是调用方的，机制是这里的。**
///
/// # 为什么 `child.kill()` 不够
///
/// `Child::kill()` 只杀**直接子进程**。而很多进程是 wrapper 起的：
/// `legion → uvx → python`。杀 `uvx` 之后 `python` 变孤儿继续跑
/// —— 现象就是「卸载了但进程还在」。详见 [`ProcessGroup`]。
pub fn reap(
    child: &mut std::process::Child,
    group: ProcessGroup,
    term_grace: std::time::Duration,
) -> ReapOutcome {
    // 已经死了？那就没事了。
    match child.try_wait() {
        Ok(Some(_)) => return ReapOutcome::AlreadyExited,
        Err(_) => return ReapOutcome::AlreadyExited,
        Ok(None) => {}
    }

    // ① 先礼：只有**真能请它退**的平台才做。
    //
    // ⚠️ 判据是 `can_terminate()` 不是 `is_supported()`：
    //    Windows 有 job（`is_supported() == true`）但**没有先礼**。
    //    拿 `is_supported()` 当判据 ⇒ 白等一个 `term_grace`，然后照样强杀。
    if group.can_terminate() {
        // SIGTERM 给**整组**（不是只给 child —— 那是同一个 bug）。
        group.terminate();

        // ② 给它 `term_grace` 自己走。
        if wait_until(child, term_grace) {
            return ReapOutcome::Exited;
        }
    }

    // ③ 还活着 ⇒ 整树强杀，再短等。
    group.kill();
    if group.is_supported() {
        // unix：组信号覆盖了整棵树，`child` 当然也在里面。
        // windows：job 里所有进程都被带走，`child` 同样在里。
        // ⇒ 两边都不需要再 `child.kill()`，多发一次只是噪音。
    } else {
        // **降级路径**：没有任何整树机制（`from_child_id` 在 Windows 上、
        // 或 job 挂载失败）⇒ 只能杀直接子进程。
        // ⚠️ **孙进程会留下来**。见 [`ProcessGroup`] 的文档。
        let _ = child.kill();
    }

    if wait_until(child, KILL_GRACE) {
        ReapOutcome::Killed
    } else {
        ReapOutcome::StillRunning
    }
}

/// 给 `std::process::Command` 设「新进程组」（unix）。
///
/// ⚠️ **必须是 unix 才有意义**。非 unix 是空操作 ——
/// 那里要靠 Job Object，目前没做（见 [`ProcessGroup`] 文档）。
///
/// ## 什么该设
///
/// **任何可能 spawn 出孙进程的 wrapper**：`sh -c` / `uvx` / `npx` / 浏览器。
/// 纯工具类（`ps` / `hostname` / `kill`）不需要 —— 它们不派生后代。
pub fn configure_process_group(cmd: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    #[cfg(not(unix))]
    {
        let _ = cmd;
    }
}

/// ⭐ **硬杀一个「只知道 pid」的进程**（拿不到 `Child` / `ProcessGroup` 时用）。
///
/// ## 为什么需要它（issue #338）
///
/// [`ProcessGroup`] 要的是 `Child`（Windows 上必须拿**进程句柄**建 Job，
/// 而 PID 不是 HANDLE）。但有些场景**只有 pid**：测试里从日志读出的 pid
/// （server 是别人起的），或者跨过了持有 `Child` 的作用域。
///
/// ## ⚠️ 语义边界：**只杀这一个，不收进程树**
///
/// 收整棵树用 [`ProcessGroup::kill`]（unix=pgid、Windows=Job Object）。
/// 本函数是「一个进程」的最后手段，**别拿它当 reap 用** —— 对 `npx` / `uvx`
/// 这类 wrapper，杀壳会留孙进程（#385）。
///
/// ## 平台实现
///
/// | 平台 | 怎么做 | 为什么 |
/// |---|---|---|
/// | unix | `libc::kill(pid, SIGKILL)` | 系统调用，不派生进程 |
/// | windows | `taskkill /F /PID` | 见下 |
///
/// ⚠️ **Windows 为什么用 `taskkill` 而不是 `windows_sys`**：本模块的先例是
/// 「用安全封装的 crate，不手写 `windows_sys`」（见 `Cargo.toml` 里 `win32job`
/// 的注释）。按 pid 杀单进程要 `OpenProcess` + `TerminateProcess` + 两个
/// `CloseHandle`，约 15 行 unsafe，为它破先例不划算 —— 这个操作**不在热路径上**。
///
/// ⚠️ `taskkill` 的退出码坑（#338 记过）：**目标不存在时返回 `128`**，不是 0。
/// ⇒ 返回 `Err` 时先看 [`pid_alive`]，别把「本来就没这个进程」当成失败。
pub fn kill_pid_hard(pid: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        // SAFETY: kill 一个整数没有内存安全含义；pid 不存在就是 ESRCH。
        let rc = unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        if rc == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        let out = std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .output()?;
        if out.status.success() {
            Ok(())
        } else {
            // 把 taskkill 的 stderr 带出来，否则调用方只看到「失败」两个字
            let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(std::io::Error::other(format!(
                "taskkill /F /PID {pid} 失败（退出码 {:?}）：{msg}",
                out.status.code()
            )))
        }
    }
}

/// 这个 pid 还活着吗 —— **僵尸算「不在了」**。
///
/// ## 「活着」的判据
///
/// | 状态 | 算活？ |
/// |---|---|
/// | 查不到 | ❌ |
/// | 僵尸（unix `Z`，已死等父进程 reap） | ❌ ← 这条最容易搞错 |
/// | 运行中 | ✅ |
///
/// ⚠️ unix 上**别用 `kill(pid, 0)` 实现它**：那个对僵尸返回成功。
/// 实测见实现里的注释。
///
/// ## 什么时候用它 / 不用它
///
/// - 用它：只想问「这个 pid 还在不在」，手里**没有 `Child`**
///   （与 [`kill_pid_hard`] 配对）
/// - 不用它：有 `Child` ⇒ 用 `Child::try_wait()`（标准库，跨平台，还带退出码）
///
/// ⚠️ **两个平台都是起子进程查的**（unix `ps` / Windows `tasklist`，
/// 实测 Windows 150~240ms），别放进高频轮询。测试里「杀完等它退」够用
/// （通常 1~2 次就返回）。
pub fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // ⚠️ **不能用 `kill(pid, 0)`** —— 它对**僵尸**照样返回成功。
        //
        // 实测（2026-11-14，WSL）：SIGKILL 之后父进程没 reap 时
        //   `/proc/<pid>/stat` 的 state = `Z`（僵尸）
        //   `os.kill(pid, 0)`        = 成功
        // ⇒ 「已死但没回收」会被判成「活着」。
        //
        // 这正是本函数区分不了的那条语义：僵尸**不算活着**。
        // 同一个坑在 `spawn::tests::really_alive` 里已经躲过一次（用 `ps -o stat=`）。
        //
        // ⚠️ 用 `ps` 而不是读 `/proc`：`/proc` 只有 Linux 有，macOS 要 `ps`。
        //    为了「一份实现」选 `ps`（`-o stat=` GNU / BSD 都认）。
        let Ok(out) = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
        else {
            return false;
        };
        let st = String::from_utf8_lossy(&out.stdout);
        let st = st.trim();
        // 查不到（空）⇒ 不存在；`Z` 开头 ⇒ 僵尸（已死，只等父进程 reap）
        !st.is_empty() && !st.starts_with('Z')
    }
    #[cfg(windows)]
    {
        let Ok(out) = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
        else {
            // 查不出来就当「不在了」—— 调用方（等它退）会立刻继续，而不是卡满
            // 整个超时。⚠️ 这是**有意的**取舍，不是吞错误：反向（当它还活着）
            // 会让「等它退」白等 1 秒。
            return false;
        };
        let text = String::from_utf8_lossy(&out.stdout);
        // 没有匹配时 tasklist 输出 `INFO: No tasks are running which match...`
        !text.contains("INFO:") && text.contains(&pid.to_string())
    }
}

// ⚠️ **没有** `tokio::process::Command` 版本 —— 不是漏了。
//
// `legion-core` 故意不引 tokio（契约是纯同步的，桥只存在于适配层）。
// `tokio::process::Command::process_group(0)` 是**一行**调用，不需要包一层；
// 用 tokio 的调用方（`legion-ides`）直接写那一行，并在注释里指回本模块的
// [`ProcessGroup`] 拿语义。**规则只有一处（这里），表达式各写各的。**

#[cfg(test)]
mod tests {
    use super::*;

    // ⚠️ 这里原本有一把 `ENV_LOCK`（+ `with_env_lock` wrapper），2026-11-26 删了（#1015）。
    //
    // 它当初是为了防「一个测试 `set_var("PATH", …)`、另一个测试读到的就是这串脏值」。
    // 但它只能护住**自己模块内**的测试 —— `std::env` 是进程级的，真正的危险面是
    // 「本 lib test binary 里**所有**按 PATH 找程序的测试」（`processes::registry_tests`
    // 起 `sh`、`browser::*` 起 `ps` / `kill` / `cmd` ... 共 40 多处），而那些
    // 测试拿的是**另一个模块的锁**。锁域不相交 ⇒ 等于没锁（#385 在 `browser` 那边已经
    // 踩过同一个形状：「两把锁 = 没锁」）。
    //
    // 修法不是「再加一把锁」（那要把 40 多处读方全串行化，而且漏一个就复发），
    // 而是**把写方归零**：`probe_bootstrap_path()` 压根不读 PATH（只读 `/etc/paths`
    // 和 HOME），那条测试改用 [`resolve_path_with_inherited`] 显式传参，
    // 于是本 binary 里**一行 `set_var` 都不用写**，污染窗口从「微秒级 × 高频」变成「不存在」。
    //
    // 纪律师：`crate::lint_test_env` 静态闸门守着「测试不许改一个生产代码会读的变量」。

    // ---------- extract_between ----------

    #[test]
    fn extract_ignores_shell_greeting() {
        let raw = format!(
            "Last login: Wed Nov  5 09:00:00 on ttys001\n\
             {SHELL_PROBE_START}/a:/b{SHELL_PROBE_END}\n\
             some plugin noise"
        );
        assert_eq!(
            extract_between(&raw, SHELL_PROBE_START, SHELL_PROBE_END).as_deref(),
            Some("/a:/b")
        );
    }

    #[test]
    fn extract_missing_or_half_marker_is_none() {
        assert_eq!(
            extract_between("no markers", SHELL_PROBE_START, SHELL_PROBE_END),
            None
        );
        assert_eq!(
            extract_between(
                &format!("{SHELL_PROBE_START}only start"),
                SHELL_PROBE_START,
                SHELL_PROBE_END
            ),
            None
        );
        assert_eq!(
            extract_between(
                &format!("only end{SHELL_PROBE_END}"),
                SHELL_PROBE_START,
                SHELL_PROBE_END
            ),
            None
        );
    }

    #[test]
    fn extract_empty_content_is_none_not_empty_string() {
        // 「空 PATH」和「没抓到」是两件事 —— 前者会让命令全找不到。
        let raw = format!("{SHELL_PROBE_START}{SHELL_PROBE_END}");
        assert_eq!(
            extract_between(&raw, SHELL_PROBE_START, SHELL_PROBE_END),
            None
        );
    }

    #[test]
    fn extract_takes_first_complete_pair() {
        let raw = format!(
            "{SHELL_PROBE_START}/first{SHELL_PROBE_END}{SHELL_PROBE_START}/second{SHELL_PROBE_END}"
        );
        assert_eq!(
            extract_between(&raw, SHELL_PROBE_START, SHELL_PROBE_END).as_deref(),
            Some("/first")
        );
    }

    // ---------- merge_paths ----------
    //
    // ⚠️ **输入必须用 `join_path` 构造，不能写字面量 `"/a:/b"`**（issue #254）。
    //
    //    字面量版本在 unix 上没问题，在 Windows 上却是一整段（分隔符是 `;`）
    //    ⇒ 测试失败的原因变成「输入压根没被切成多段」，而不是合并逻辑错了。
    //    那测的就不是这个函数了。
    //
    //    这个坑很隐蔽：**测试本身写错了，看起来却像产品代码坏了**。
    //    判据：**构造输入的方式必须跟被测代码理解输入的方式一致。**

    #[test]
    fn merge_dedups_and_keeps_order() {
        let primary = join_path(&["/a", "/b"]);
        let extra = join_path(&["/b", "/c"]);
        assert_eq!(
            merge_paths(&primary, &extra),
            join_path(&["/a", "/b", "/c"]),
            "去重后应保留顺序：/a → /b → /c"
        );
    }

    #[test]
    fn merge_drops_empty_segments() {
        // 空段会让 PATH 里出现「当前目录」的语义，必须丢。
        let sep = PATH_SEP;
        let primary = format!("{sep}{sep}/a{sep}{sep}");
        let extra = format!("/b{sep}{sep}");
        assert_eq!(
            merge_paths(&primary, &extra),
            join_path(&["/a", "/b"]),
            "空段必须丢掉"
        );
    }

    #[test]
    fn merge_empty_primary_is_just_extra() {
        assert_eq!(
            merge_paths("", &join_path(&["/a", "/b"])),
            join_path(&["/a", "/b"])
        );
    }

    #[test]
    fn merge_both_empty_is_empty() {
        assert_eq!(merge_paths("", ""), "");
    }

    /// ⭐ 回归测试（issue #254 的核心）：**盘符里的冒号不能被当分隔符**。
    ///
    /// 这是 Windows 上那个 bug 的最小复现：`C:\Windows` 里有个冒号，
    /// 用 `:` 切就会变成 `C` + `\Windows` 两段。
    ///
    /// ⚠️ 这条**只在 Windows 上有意义**（unix 上 `C:\Windows` 本来就不是
    /// 合法路径，切了也不叫 bug）—— 所以加 `#[cfg(windows)]`，
    /// 不假装它跨平台通用。
    #[cfg(windows)]
    #[test]
    fn merge_paths_does_not_split_drive_letters() {
        let input = join_path(&["C:\\Windows", "D:\\Tools"]);
        let merged = merge_paths(&input, "C:\\Windows");
        let segs: Vec<&str> = split_path(&merged).collect();
        assert_eq!(
            segs,
            vec!["C:\\Windows", "D:\\Tools"],
            "盘符被当成分隔符切开了：{merged}"
        );
        // ⚠️ 用 `contains` 而不是 `iter().any(|s| *s == "C")` ——
        //    `clippy::manual_contains` 在 `-D warnings` 下会把它当 error。
        //    （2026-11-08 CI 教的。）
        assert!(
            !segs.contains(&"C"),
            "出现了裸盘符 `C` —— 说明还是按 `:` 切的：{merged}"
        );
    }

    // ---------- fallback ----------

    /// 兜底目录**必须含 rustup 落点**（这是本模块存在的起因）。
    ///
    /// ⚠️ **unix 和 Windows 的清单不同**（issue #254），所以断言分开写：
    /// 用 `#[cfg]` 而不是「一个 `contains` 兼容两边」—— 后者会变成
    /// 「两边都不断言什么」，等于没测。
    #[test]
    fn fallback_always_has_the_common_dirs() {
        let entries = fallback_path_entries();
        let joined = join_path(&entries);

        // ⭐ 跨平台共同的不变式：**每段都得是绝对路径**。
        // 这条比「含某个具体目录」更本质 —— 相对路径进 PATH 会被当成
        // 「相对当前目录」，等于把 cwd 变成可执行文件搜索路径（安全问题）。
        for seg in &entries {
            assert!(
                std::path::Path::new(seg).is_absolute(),
                "兜底目录不是绝对路径（会被当成相对 cwd）：{seg:?}\n全部：{joined}"
            );
        }

        #[cfg(windows)]
        {
            // Windows 上不照抄 unix 清单（那些路径在 Windows 上不存在、
            // 也不是绝对路径）。只兜 rustup 落点。
            if !std::env::var("USERPROFILE").unwrap_or_default().is_empty() {
                assert!(
                    joined.contains(".cargo\\bin"),
                    "缺 %USERPROFILE%\\.cargo\\bin（cargo 找不到的根源）：{joined}"
                );
            }
        }

        #[cfg(not(windows))]
        {
            // `~/.cargo/bin` 是 rustup 的落点，缺了就是「cargo 找不到」——
            // 这正是本模块存在的起因，不能漏。
            assert!(
                joined.contains("/usr/local/bin"),
                "缺 /usr/local/bin: {joined}"
            );
            assert!(
                joined.contains("/opt/homebrew/bin"),
                "缺 /opt/homebrew/bin: {joined}"
            );
            if !std::env::var("HOME").unwrap_or_default().is_empty() {
                assert!(joined.contains(".cargo/bin"), "缺 ~/.cargo/bin: {joined}");
                assert!(joined.contains(".local/bin"), "缺 ~/.local/bin: {joined}");
            }
        }
    }

    // ---------- probe_bootstrap_path（鸡生蛋加固）----------

    /// 探测用的起步 PATH 必须含静态兜底目录。
    ///
    /// 判据：`.zshrc` 里 `eval "$(mise activate zsh)"` 这种「靠 PATH 找工具」的
    /// 写法，在残 PATH 下会找不到 `mise` ⇒ 激活失败 ⇒ 探测也拿不到 mise 的路径。
    ///
    /// ⚠️ **这台机器上复现不了**：mise 装在 `/usr/local/bin`，而 `zsh -l` 会通过
    /// `path_helper` 读 `/etc/paths`（L1 已含它）。所以这条只是防**别的机器**
    /// （mise 装在 `~/.local/bin` 之类不在 L1 的位置）。
    #[test]
    fn probe_bootstrap_path_includes_fallback_dirs() {
        let boot = probe_bootstrap_path();

        // ⭐ 跨平台：起步 PATH 不许为空（空了连 `mise` 都找不到，探测必死）。
        assert!(
            !boot.is_empty(),
            "探测起步 PATH 是空的 —— 那 `eval \"$(mise activate ...)\"` 必然失败"
        );

        #[cfg(windows)]
        {
            if !std::env::var("USERPROFILE").unwrap_or_default().is_empty() {
                assert!(
                    boot.contains(".cargo\\bin"),
                    "探测起步 PATH 缺 %USERPROFILE%\\.cargo\\bin：\n{boot}"
                );
            }
        }

        #[cfg(not(windows))]
        {
            assert!(
                boot.contains("/usr/local/bin"),
                "探测起步 PATH 缺 /usr/local/bin：\n{boot}"
            );
            if !std::env::var("HOME").unwrap_or_default().is_empty() {
                assert!(
                    boot.contains(".cargo/bin"),
                    "探测起步 PATH 缺 ~/.cargo/bin：\n{boot}"
                );
                assert!(
                    boot.contains(".local/bin"),
                    "探测起步 PATH 缺 ~/.local/bin：\n{boot}"
                );
            }
        }
    }

    /// ⭐ **探测起步 PATH 不能继承「当前进程 PATH」**（2026-11-05 踩到的）。
    ///
    /// # 现场
    ///
    /// ides 把自己 5 个目录**前置**到 PATH（`bin/mise-data/shims` 等），因为它
    /// 设计时就想着便携模式（U 盘带着走）。所以在 ides 里跑 legion，
    /// 当前进程 PATH ≠ 用户的 macOS PATH。
    ///
    /// 如果起步 PATH 用「当前进程 PATH」，探测结果就会带上那些目录 ⇒
    /// 用户拿到的可能是 **ides 那个版本的 node**，不是他自己的。**能跑但不对。**
    ///
    /// # 判据
    ///
    /// 新终端继承的是 **launchd 的极简 PATH**，不是「我们这个进程的 PATH」。
    /// ⇒ 起步只用 L1（`/etc/paths`）+ 静态兜底。
    ///
    /// # ⚠️ 2026-11-26 改写：**不再 `set_var`**（#1015）
    ///
    /// 原来靠 `set_var("PATH", 注入值)` 造场景。但 [`probe_bootstrap_path`] **压根不读
    /// PATH**（只读 `/etc/paths` 和 `HOME`）—— 于是：
    ///
    /// | 写法 | 分辨力 | 代价 |
    /// |---|---|---|
    /// | `set_var` 后断言 `!boot.contains(注入)` | 与不 set_var **完全一样** | 整个 lib test binary 在这瞬间 PATH 是脏的 |
    ///
    /// 那行 `set_var` 一秒都没验到东西，代价却是 `processes::registry_tests`
    /// 起 `sh` 拿到 `NotFound`（#1015 的真实现场）。⇒ 抹掉写入，改显式传参。
    ///
    /// ## 它验什么 / 不验什么（写清楚，免得被当成全称保证）
    ///
    /// - ✅ 起步 PATH 不含宿主注入，且 L1 / 兜底在
    /// - ✅ 继承段被 merge 进来，且**排在静态兜底之前**（宿主注入不许盖掉 rustup 落点）
    /// - ❌ **不验**「L3 探测用的是干净起步 PATH」—— 那要 mock 一个 shell。
    ///   这一条归静态闸门 [`crate::lint_test_env`]：`probe_bootstrap_path` 的函数体
    ///   不许出现 `env::var`。
    #[test]
    fn probe_bootstrap_does_not_inherit_current_path() {
        // 一个绝不可能出现在 /etc/paths 或静态兜底里的目录。
        const HOST_INJECTED: &str = "/tmp/legion-test-host-injected-bin-does-not-exist";

        let boot = probe_bootstrap_path();

        assert!(
            !boot.contains(HOST_INJECTED),
            "探测起步 PATH 继承了当前进程的 PATH —— 宿主的注入会漏进「用户视角」：\n{boot}"
        );
        // 反过来：L1 和兜底必须在了（不然探测连 mise / cargo 都找不到）。
        // ⚠️ 兜底目录按平台不同（issue #254）：Windows 不返回 unix 路径。
        #[cfg(not(windows))]
        assert!(
            boot.contains("/usr/local/bin"),
            "起步 PATH 缺静态兜底 /usr/local/bin：\n{boot}"
        );
        // ⚠️ 实质断言，不是「非空」（同上一处的说明）。
        #[cfg(windows)]
        {
            let cargo_bin = fallback_path_entries()
                .into_iter()
                .find(|p| p.contains(".cargo"))
                .expect("兜底必须有 rustup 落点");
            assert!(
                boot.contains(&cargo_bin),
                "起步 PATH 缺静态兜底 {cargo_bin}：\n{boot}"
            );
        }
        #[cfg(target_os = "macos")]
        assert!(
            boot.contains("/usr/bin"),
            "起步 PATH 缺 L1 的 /usr/bin：\n{boot}"
        );

        // ── 合成顺序：继承段必须被 merge 进来，且排在静态兜底**之前** ──
        // 这一条护的是「cargo 找不到」那个远古 bug：宿主往 PATH 里塞了
        // 一堆目录时，rustup 落点不能因此沉到后面去。
        let r = resolve_path_with_inherited(HOST_INJECTED);
        let entries = r.entries();
        assert!(
            entries.contains(&HOST_INJECTED),
            "继承段被丢了 —— 用户从终端 `export PATH=… && legion` 加的东西不见了：\n{}",
            r.value
        );
        // ⚠️ 判据见 `fallback_order_violations`：只算「**仅由兜底层贡献**」的目录。
        // 拿 `position()` 直接判会假红（#1053：macOS 的 /usr/local/bin 是 L1 给的）；
        // 但它**也有盲区** —— 探测成功且覆盖全部兜底时一条也验不了，
        // 所以顺序语义另有纯函数测试（`merge_layers_mac_…`），不靠这里。
        let violations = fallback_order_violations(&r, &fallback_path_entries());
        assert!(
            violations.is_empty(),
            "静态兜底没排在继承段**之后**（继承来的目录会盖掉 rustup / mise 落点）：\
             {violations:?}\n{}",
            r.value
        );
    }

    // ---------- 层合成的顺序语义（纯函数，任何平台都跑） ----------

    /// 静态兜底里**没有排在继承段之后**的目录（空 = 合规）。
    ///
    /// 判据换过一次（#1053），两次的差别值得留痕：
    ///
    /// | 判据 | macOS 上的表现 |
    /// |---|---|
    /// | 拿 `position()` 看这条兜底目录落在哪 | `/usr/local/bin` 被 L1 授权在**最前面** ⇒ **假红，挡人** |
    /// | 只看「**仅由兜底层贡献**」的目录（本函数） | 那几条归上一层，跳过 ⇒ 假红消失 |
    ///
    /// ## ⚠️ 分辨力边界（必须知道，别把它当全称保证）
    ///
    /// 本函数能看见的只有「**没被前面三层覆盖**」的兜底目录：
    ///
    /// | L3 探测 | 兜底里有几条只由它贡献 | 本函数验几条 |
    /// |---|---|---|
    /// | 失败（只有 L1 + 兜底） | 4 | 4 |
    /// | 成功且覆盖全部兜底 | 0 | **0 —— 空转，不是通过** |
    ///
    /// 空转这一格是**实测**的（#1070）：把 `probe_user_shell_path()` 注入成「返回兜底全集」，
    /// 再故意把兜底合并到继承段之前 —— 端到端那条测试**仍然是绿的**，循环体一次都没进
    /// （`ITER` 1 次、`SKIP` 1 次、`CHECK` 0 次）。
    ///
    /// ⇒ 顺序语义的守卫是下面 `merge_layers_…` 那几条（喂注入的 mac 层数据），不是这里。
    /// 本函数只管「有没有被上一层授权」的归因。
    ///
    /// 继承段不在合并值里时返回空 —— 那是另一条判据的事（调用方自己断言）。
    ///
    /// ## 🔴 基准点必须是「真继承段起点」（#1070 的第二个盲区）
    ///
    /// 基准点原来取 `split_path(inherited).next()` —— 继承段的**第一项**。
    /// 但去重是保先出现的，若那一项**同时被 L1 / L3 给过**，它的位置落在**前面那层**：
    ///
    /// ```text
    /// probed   /opt/homebrew/bin
    /// system   /usr/local/bin, /usr/bin, …
    /// inherited /usr/local/bin, ~/mydir        ← brew shellenv 就是这样
    ///
    /// 合并值   … /usr/local/bin(下标 1, 来自 L1) … ~/mydir(下标 6)
    /// 老基准   pos_inherited = 1   ← 指到了 L1 的目录，不是继承段真正的起点
    /// ```
    ///
    /// ⇒ 兜底插到 `~/mydir` 之前（下标 5）也算 `5 > 1`，**假绿**。
    /// 实测（`fallback_order_violations_brew_shellenv_reversed_is_caught`）：
    /// 老实现返 `[]`，真数该是 `["~/.cargo/bin"]`。
    ///
    /// 修法：起点取 inherited 里**第一个不被 probed / system 覆盖**的目录 ——
    /// 那才是继承段真正带来的东西。
    ///
    /// ## ✅ 第三格（原「空转」格，改成逐条判之后已能看见）
    ///
    /// 继承段**全部**被前面两层覆盖时，「真起点」不存在 —— 老实现直接返回空。
    /// 但门槛取的是「全部 `inherited` 项的最大位置」，与「继承段有没有贡献新目录」
    /// 无关 ⇒ 兜底段整段越位照样咬得住。
    /// 见 `fallback_order_violations_caught_when_covered_reaches_all`。
    ///
    /// ## ⚠️ 第四格边界（曾经是真漏报，#1070 follow-up 修掉）
    ///
    /// **兜底项也出现在继承段里、但不是继承段真起点**时，兜底段被提到继承段之前
    /// 是**可观测**的顺序 bug（合成值从 `/a;/b` 变 `/b;/a`），但老实现一声不响。
    ///
    /// 根因：`earlier` 里含 `inherited` 自己 ⇒ `earlier.contains(beta)` ⇒ `continue`
    /// ⇒ 位置判据根本没跑。
    ///
    /// ⚠️ 这个形状**不是构造出来的**：用户从 Terminal 启动、`probe_user_shell_path()`
    /// 拿不到时，PATH 里本来就有 `~/.cargo/bin` / `/opt/homebrew/bin`，正好是兜底清单那几条。
    ///
    /// 修法（#1077 当时）：① `earlier` 只装 probed / system；② 比较符改 `>=`
    /// （兜底项正好等于真起点时它占的就是 `start` 那一位，用 `>` 会假报）。
    /// 两者**必须成对**：只改 ① 会让 S_A 恒报（好序坏序同一个输出 ⇒ 零分辨力）；
    /// 只改 ② 与修前完全一致（毫无作用）。
    ///
    /// ⚠️ 现在是**逐条门槛**（见下面第六格），`start` / `>=` 已不在实现里 ——
    /// 上面这两句是历史，说清「为什么当时那样改」，不是现在的形状。
    ///
    /// 见 `fb_in_inherited_promotion` / `fb_equals_start_no_false_alarm`。
    ///
    /// ## ⚠️ 第五格：信息不可得（数学上救不了，别白费力气）
    ///
    /// 兜底项**正好等于**继承段真起点时，兜底段越位后合成值**一个字都不变**
    /// （`/a` 怎么排都在第一位）⇒ `PathResolution` 四个字段全等 ⇒ 纯函数同输入同输出。
    ///
    /// ⇒ **不存在任何实现能让它对坏序报而对好序不报。** 这不是设计缺陷，是信息不可得：
    /// 「这个目录是谁贡献的」根本没存。要盖它得让 `merge_layers` 输出「每段贡献了哪几条」
    /// 的元数据，代价远大于收益（本函数零生产调用）。
    ///
    /// 见 `equals_start_mutation_is_invisible`（它先断言这个前提，前提破了先红）。
    ///
    /// ## 🔴 第六格：**一个基准点**管不了一整段（#1077 之后发现）
    ///
    /// 第四格修完，判据仍然只有一个基准 `pos_inherited`（继承段真起点的位置），
    /// 逐条比较 `pos_fb >= pos_inherited`。于是它只能保证
    /// 「兜底**不早于起点**」，保证不了「不早于继承段的**每一项**」。
    ///
    /// `fb[0] == start` 时兜底整段越位**没有任何位移**（第一项还在下标 0）
    /// ⇒ `pos_inherited` 仍是 0 ⇒ 后面每条都 `>= 0` ⇒ 一声不响：
    ///
    /// ```text
    /// system = []（非 mac 恒空）   inherited = /usr/local/bin:/usr/bin:/bin
    /// fallback = /usr/local/bin, /opt/homebrew/bin, ~/.cargo/bin, ~/.local/bin
    ///
    /// 合法  /usr/local/bin;/usr/bin;/bin;/opt/homebrew/bin;…
    /// 越位  /usr/local/bin;/opt/homebrew/bin;…;/usr/bin;/bin
    ///       ↑ /usr/bin 从下标 1 掉到 4，**合成值变了**，判据仍返空
    /// ```
    ///
    /// ⚠️ 这不是构造出来的：Linux 上 `system` 恒空（[`system_path_entries`]），
    /// 而 [`fallback_path_entries`] 的前两项就是 `/usr/local/bin` / `/opt/homebrew/bin`，
    /// 典型 PATH 的首项又正好是 `/usr/local/bin` ⇒ 生产目录数据直接就落进这个形状。
    ///
    /// 与第五格的区别：第五格合成值**一个字不变**（信息不可得）；这里变了。
    ///
    /// ⇒ 改成**逐条判相对位置**：兜底项必须排在「按原序该在它之前的那些项」之后。
    /// 一个基准点换成一整段门槛，第六格消失、第三格顺带也能看见了。
    ///
    /// ⚠️ **但这一版仍不完整** —— 「该在它前面的那些项」当时只取了 `inherited`
    /// 里在它前面的，外加一个 `covered.contains(fb) ⇒ continue` 的豁免。
    /// 那个豁免只在 `fb` 是该层**第一个**时才成立（第七格）。
    ///
    /// ⇒ **「第六格修完」不等于「整类盲区没了」**。实测：修完第六格那一版
    /// 在 743 个「两种层序合成值确实不同」的样本里仍漏 165；er 的补法漏 50；
    /// 现在是 0（fp 全程 0 —— 这条判据从来没假报过，只漏判）。
    ///
    /// ## 🔴 第七格：`fb` 在 `probed`/`system` 里，但**不是那一层的第一个**
    ///
    /// 上一版对「前面两层给过的目录」一律 `continue`。层内靠后时，兜底越位会把
    /// `fb` 提前到它**层内前驱之前**，合成值真的变了：
    ///
    /// ```text
    /// probed = /usr/bin:/opt/homebrew/bin   ← 它是第二项
    /// system = []        inherited = /usr/bin:/sbin
    /// fallback = /opt/homebrew/bin, /usr/local/bin
    ///
    /// 合法  /usr/bin;/opt/homebrew/bin;/sbin;/usr/local/bin
    /// 越位  /opt/homebrew/bin;/usr/local/bin;/usr/bin;/sbin
    ///       ↑ 从下标 1 掉到 0、`/usr/bin` 从 0 挪到 2 ⇒ 值变了，判据返空
    /// ```
    ///
    /// 可达性：非 Windows 上 `probed` 非空、`/opt/homebrew/bin` 在 PATH 里但
    /// **不在最前面**（zsh 下 `/usr/bin` 常排在它前面）就够，`system` 空也没关系；
    /// Windows 上兜底只有 `~\\.cargo\\bin` 一项，它排在 `C:\\Windows\\system32`
    /// 之后是常态 ⇒ 同形状。**不需要构造。**
    ///
    /// 与第五格的区别：这里合成值变了（信息可得）；第五格一个字不变。
    ///
    /// ⇒ 改成**按层精确算前驱**：`fb` 的首现在哪一层，就只看那一层里在它前面的项
    /// + 它前面所有层的**全部**项。第四、六、七格一次关掉。
    ///
    /// 见 `fb_after_every_preceding_inherited_entry`（第六格）与
    /// `fb_inside_probed_but_not_first_is_still_checked`（第七格）。
    ///
    /// ## 🔴 第八格（er 独立枚举）：`fb` 正好是 `inherited[0]`，证据落在 `system` 的位置
    ///
    /// 这一格的取巧处：「继承段里在它前面的项」为空 ⇒ **只看继承段推不出门槛**。
    /// 但越位后它被提到 `system` 首项之前，`/z` 从下标 0 退到 1 —— 值变了，
    /// 可观测证据在 `system` 那一层，不在继承段。
    ///
    /// ```text
    /// system = [/z]   inherited = [/a]   fallback = [/a]
    ///
    /// 合法  /z;/a      `/z` 在 0、`/a` 在 1
    /// 越位  /a;/z      `/a` 被兜底层提到 0、`/z` 退到 1 ⇒ 值变了，旧判据返空
    /// ```
    ///
    /// 按层精确算前驱**天然**覆盖它（它前面各层的**全部**项都进门槛）。
    /// 实测：`22dd5a1` / `5a87f51` 两版都返空（红在「越位静默」这条断言上），
    /// 现在返 `["/a"]`。
    ///
    /// ⚠️ 口径：本条判据在 800 组（可用 743）扫描里 `miss=0 fp=0`；
    /// er 那个 315 组生成器上他报 `5a87f51` 漏 8 —— 两个生成器的空间不同，
    /// 我没有在 `4d71610` 上重跑他那份扫描器，只逐个验了他的具体反例。
    fn fallback_order_violations(r: &PathResolution, fallback: &[String]) -> Vec<String> {
        // 按层精确算「该在 fb 前面的那些项」。
        //
        // 合并语义是**保留首现**、层序固定 `probed → system → inherited → fallback`：
        // `fb` 的首次出现在哪一层，就决定它必须排在哪些项之后。
        //
        //   在 `probed` 里   ⇒ 只需晚于 `probed` 里在它前面的项
        //   在 `system` 里   ⇒ 晚于**全部** `probed` + `system` 里在它前面的项
        //   在 `inherited` 里 ⇒ 晚于全部 `probed`/`system` + `inherited` 里在它前面的项
        //   都不在           ⇒ 晚于前三层**全部**
        //
        // 上一版用 `covered.contains(fb) ⇒ continue` 豁免「前面两层给过的目录」，
        // 理由写的是「它的位置由那两层决定，兜底提前与否都不改变可观测结果」——
        // **只有 `fb` 是该层最前一项时成立**。层内靠后时，兜底越位会把它提前到
        // 它**层内前驱之前**，合成值真的变了 ⇒ 可观测 ⇒ 必须判（第七格）。
        let probed_items: Vec<&str> = match &r.probed {
            Some(p) => split_path(p).collect(),
            None => Vec::new(),
        };
        let system_items: Vec<&str> = r.system.iter().map(String::as_str).collect();
        let inherited_items: Vec<&str> = split_path(&r.inherited).collect();
        let entries = r.entries();
        let pos_of = |e: &str| entries.iter().position(|x| *x == e);

        let mut out = Vec::new();
        for fb in fallback {
            let mut pre: Vec<&str> = Vec::new();
            if let Some(i) = probed_items.iter().position(|e| *e == fb.as_str()) {
                pre.extend(&probed_items[..i]);
            } else {
                pre.extend(&probed_items[..]);
                if let Some(i) = system_items.iter().position(|e| *e == fb.as_str()) {
                    pre.extend(&system_items[..i]);
                } else {
                    pre.extend(&system_items[..]);
                    if let Some(i) = inherited_items.iter().position(|e| *e == fb.as_str()) {
                        pre.extend(&inherited_items[..i]);
                    } else {
                        pre.extend(&inherited_items[..]);
                    }
                }
            }
            let bound = pre.iter().filter_map(|e| pos_of(e)).max();
            let ok = match (pos_of(fb.as_str()), bound) {
                // 门槛不存在（它前面那些项一条都没落进合并值）⇒ 无从判
                (_, None) => true,
                // 必须**严格**在后面：位置相等意味着它占的就是前面那项的位置
                (Some(p), Some(b)) => p > b,
                // 兜底项在合并值里根本找不到 ⇒ 兜底层丢了，是违约
                (None, Some(_)) => false,
            };
            if !ok {
                out.push(fb.clone());
            }
        }
        out
    }
    /// macOS 的**典型**四层数据（注入的，不是这台机器的）。
    ///
    /// 三个特征缺一不可，缺了判据就空转：
    ///
    /// 1. `probed` 覆盖了**部分**兜底（`/opt/homebrew/bin`、`~/.cargo/bin`）
    ///    —— 被覆盖的那部分本来就该跳过；
    /// 2. `system`（`/etc/paths`）覆盖 `/usr/local/bin` —— 这正是 #1053 假红的来源；
    /// 3. `inherited` 里有**前面三层都没有**的目录（`~/Library/pnpm`）——
    ///    否则「兜底 vs 继承」谁先谁后改了，合并值一个字都不变，顺序 bug 照样静音。
    ///
    /// ⚠️ **拼接一律走 `join_path`，不要写死 `:`**（issue #254 就在本文件里写着）。
    /// 第一次写这几行时手拼了 `"/a:/b"`，在 Windows 上 `PATH_SEP` 是 `;` ⇒
    /// 整串只算**一个**段，测试直接红（实测：left 里是
    /// `["/opt/homebrew/bin:/Users/x/.cargo/bin", …]`）。
    fn mac_layers() -> (Option<String>, Vec<String>, String, Vec<String>) {
        let probed = Some(join_path(&["/opt/homebrew/bin", "/Users/x/.cargo/bin"]));
        let system: Vec<String> = ["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let inherited = join_path(&["/Users/x/Library/pnpm", "/usr/bin", "/bin"]);
        let fallback: Vec<String> = [
            "/usr/local/bin",
            "/opt/homebrew/bin",
            "/Users/x/.cargo/bin",
            "/Users/x/.local/bin",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        (probed, system, inherited, fallback)
    }

    /// 探针→L1→继承→兜底，去重保先出现的那层。
    ///
    /// ⭐ 这是**唯一一条在「mac + 探测成功」下也能抓住顺序回归**的断言：
    /// 那时端到端那条一条断言都不执行（见 `fallback_order_violations` 的盲区说明）。
    #[test]
    fn merge_layers_mac_order_is_probed_system_inherited_fallback() {
        let (probed, system, inherited, fallback) = mac_layers();
        let r = merge_layers(probed.as_deref(), &system, &inherited, &fallback);
        assert_eq!(
            r.entries(),
            vec![
                "/opt/homebrew/bin",     // L3 探测
                "/Users/x/.cargo/bin",   // L3 探测
                "/usr/local/bin",        // L1（兜底也给了，但先被 L1 给）
                "/usr/bin",              // L1
                "/bin",                  // L1
                "/usr/sbin",             // L1
                "/sbin",                 // L1
                "/Users/x/Library/pnpm", // 继承段（前面三层都没有）
                "/Users/x/.local/bin",   // 只有兜底给的
            ],
            "四层合成顺序或去重变了：\n{}",
            r.value
        );
    }

    #[test]
    fn fallback_order_violations_mac_correct_order_is_clean() {
        let (probed, system, inherited, fallback) = mac_layers();
        let r = merge_layers(probed.as_deref(), &system, &inherited, &fallback);
        assert!(
            fallback_order_violations(&r, &fallback).is_empty(),
            "正常顺序被判成违规（假红）：\n{}",
            r.value
        );
    }

    /// 复刻「把兜底合并到继承段之前」这个 bug 的产物。
    ///
    /// 走的是产品自己的 `merge_paths`，只把层的顺序换掉 —— 不是手拼字符串。
    fn reversed_mac() -> (PathResolution, Vec<String>) {
        let (probed, system, inherited, fallback) = mac_layers();
        let mut merged = String::new();
        if let Some(p) = &probed {
            merged = merge_paths(&merged, p);
        }
        merged = merge_paths(&merged, &join_path(&system));
        merged = merge_paths(&merged, &join_path(&fallback)); // ← 顺序 bug
        merged = merge_paths(&merged, &inherited);
        (
            PathResolution {
                value: merged,
                probed,
                system,
                inherited,
            },
            fallback,
        )
    }

    #[test]
    fn fallback_order_violations_mac_reversed_flags_only_fallback_only_dirs() {
        let (r, fallback) = reversed_mac();
        let v = fallback_order_violations(&r, &fallback);
        // 只有「仅由兜底层贡献」的那条被抓；被 L1 / L3 授权的不许点名。
        assert_eq!(
            v,
            vec!["/Users/x/.local/bin".to_string()],
            "顺序 bug 的归因不精确：{v:?}\n{}",
            r.value
        );
        for not_flagged in ["/usr/local/bin", "/opt/homebrew/bin", "/Users/x/.cargo/bin"] {
            assert!(
                !v.iter().any(|e| e == not_flagged),
                "{not_flagged} 被上一层授权过，不该被点名：{v:?}"
            );
        }
    }

    /// 复刻「兜底段整段提到继承段之前」—— 好序/坏序都走产品自己的 `merge_paths`。
    ///
    /// 与 [`reversed_mac`] 的区别：那个是 mac 的四层真实数据，这个是**可调的小夹具**，
    /// 专供「兜底项与继承段重叠」这一类形状（`inherited` / `fallback` 由调用方给）。
    fn layers_with_fallback_promoted(
        inherited: &[&str],
        fallback: &[&str],
    ) -> (PathResolution, PathResolution, Vec<String>) {
        let inh = join_path(inherited);
        let fb: Vec<String> = fallback.iter().map(|s| s.to_string()).collect();
        let good = merge_layers(None, &[], &inh, &fb);
        let mut merged = merge_paths("", &join_path(&fb)); // ← 兜底段越位
        merged = merge_paths(&merged, &inh);
        let bad = PathResolution {
            value: merged,
            probed: None,
            system: Vec::new(),
            inherited: inh,
        };
        (good, bad, fb)
    }

    /// 🔴 **第六格回归守卫**：`fb[0] == start` 时兜底整段越位，
    /// 老实现一个基准点管不了 —— 合成值变了却一声不响。
    ///
    /// 层数据就是 **Linux 生产目录**：`system` 恒空、兜底头两项是
    /// `/usr/local/bin` + `/opt/homebrew/bin`、`PATH` 首项也是 `/usr/local/bin`。
    ///
    /// 两个断言缺一不可：
    /// - 合法顺序返空（否则是拿一个静默失效换了一个吵闹失效）；
    /// - 越位时**三条**都被点名（这才是与老实现的分界）。
    #[test]
    fn fb_after_every_preceding_inherited_entry() {
        let fb = [
            "/usr/local/bin",
            "/opt/homebrew/bin",
            "/Users/x/.cargo/bin",
            "/Users/x/.local/bin",
        ];
        let (good, bad, fbv) =
            layers_with_fallback_promoted(&["/usr/local/bin", "/usr/bin", "/bin"], &fb);

        // 前置事实：两种层序合成值确实不同 ⇒ 这是可观测 bug，不是第五格那种「信息不可得」
        assert_ne!(
            good.value, bad.value,
            "前置事实变了：两种层序合成值相同 ⇒ 这个形状已不可观测，请重写本测试"
        );
        assert_eq!(
            bad.entries(),
            vec![
                "/usr/local/bin",
                "/opt/homebrew/bin",
                "/Users/x/.cargo/bin",
                "/Users/x/.local/bin",
                "/usr/bin",
                "/bin"
            ],
            "兜底段没被整段提到继承段之前？夹具坏了"
        );

        assert!(
            fallback_order_violations(&good, &fbv).is_empty(),
            "合法顺序被误报：{:?}",
            fallback_order_violations(&good, &fbv)
        );
        assert_eq!(
            fallback_order_violations(&bad, &fbv),
            vec![
                "/opt/homebrew/bin".to_string(),
                "/Users/x/.cargo/bin".to_string(),
                "/Users/x/.local/bin".to_string()
            ],
            "兜底三项都被提到 /usr/bin 之前（合成值 {}）却没被点名",
            bad.value
        );
    }

    /// 🔴 **第七格回归守卫**：`fb` 在 `probed` / `system` 里，但**不是那一层的第一个**。
    ///
    /// 上一版的豁免是 `covered.contains(fb) ⇒ continue` —— 那只在 `fb` 正好是该层
    /// 最前项时成立。层内靠后时，兜底越位会把它**提前到它层内前驱之前**，
    /// 合成值变了 ⇒ 可观测 ⇒ 必须判。
    ///
    /// ```text
    /// probed = [/usr/bin, /opt/homebrew/bin]     ← 它是第二项
    /// system = []        inherited = [/usr/bin, /sbin]
    /// fallback = [/opt/homebrew/bin, /usr/local/bin]
    ///
    /// 合法  /usr/bin;/opt/homebrew/bin;/sbin;/usr/local/bin
    /// 越位  /opt/homebrew/bin;/usr/local/bin;/usr/bin;/sbin
    /// ```
    ///
    /// 可达性：非 Windows 上 `probed` 非空而 `/opt/homebrew/bin` 不在最前面就够；
    /// Windows 上兜底只有 `~\\.cargo\\bin` 一项，排在 `C:\\Windows\\system32` 之后
    /// 是常态 ⇒ 同形状。**不是缩到一条才造出来的个例。**
    ///
    /// ⚠️ **夹具必须用 `join_path` 拼，不能手写分隔符**：Windows 的 `PATH_SEP` 是
    /// `;`，手拼 `"/a:/b"` 在 Windows 上 `split_path` 一条都切不开，夹具整条变形，
    /// 测试会在**旧实现上假绿**（本文件已经栽过两次）。下面两道夹具自检兜住这点。
    #[test]
    fn fb_inside_probed_but_not_first_is_still_checked() {
        let probed_items = ["/usr/bin", "/opt/homebrew/bin"];
        let probed = join_path(&probed_items);
        let inh_items = ["/usr/bin", "/sbin"];
        let inh = join_path(&inh_items);
        let sys: Vec<String> = Vec::new();
        let fb: Vec<String> = ["/opt/homebrew/bin", "/usr/local/bin"]
            .iter()
            .map(|s| s.to_string())
            .collect();

        // 夹具自检：层数据必须真的切成预期段数，否则下面所有断言都是空转。
        assert_eq!(
            split_path(&probed).collect::<Vec<_>>().join("|"),
            probed_items.join("|"),
            "夹具变形：`split_path(probed)` 没按 PATH_SEP 切开（手拼分隔符了？）"
        );
        assert_eq!(
            split_path(&inh).collect::<Vec<_>>().join("|"),
            inh_items.join("|"),
            "夹具变形：`split_path(inherited)` 没按 PATH_SEP 切开"
        );

        let good = merge_layers(Some(probed.as_str()), &sys, &inh, &fb);
        // 坏序：兜底段整段提到最前，其余层按原序跟上
        let mut merged = merge_paths("", &join_path(&fb));
        merged = merge_paths(&merged, &probed);
        merged = merge_paths(&merged, &inh);
        let bad = PathResolution {
            value: merged,
            probed: Some(probed.clone()),
            system: sys,
            inherited: inh.clone(),
        };

        // 前置事实：合成值真的变了 ⇒ 可观测，不是第五格那种「信息不可得」
        assert_ne!(
            good.value, bad.value,
            "前置事实变了：两种层序合成值相同 ⇒ 不可观测，请重写本测试"
        );

        assert_eq!(
            fallback_order_violations(&good, &fb),
            Vec::<String>::new(),
            "合法顺序被误报"
        );

        let v = fallback_order_violations(&bad, &fb);
        assert!(
            v.contains(&"/opt/homebrew/bin".to_string()),
            "越位但没点名 `/opt/homebrew/bin`：它在 probed 层第二项，被兜底层提到了 \
             `/usr/bin` 之前 ⇒ 位置真的变了。实得 {:?}",
            v
        );
    }

    /// 兜底项**正好是继承段第一项**、但前面还有 `system` 给了目录时，越位后的
    /// 可观测证据落在 **`system` 的位置**上，而不在继承段的位置上。
    ///
    /// er 2026-11-26 10:30 独立枚举的这一族：`fb == inherited[0]` ⇒
    /// 「继承段里在它前面的项」为空 ⇒ 只靠继承段推不出门槛；
    /// 不把 `system` 整层补上，判据就返空。
    ///
    /// ```text
    /// system = [/z]   inherited = [/a]   fallback = [/a]
    ///
    /// 合法  /z;/a      `/z` 在 0、`/a` 在 1
    /// 越位  /a;/z      `/a` 被兜底层提到 0、`/z` 退到 1 ⇒ 值变了，旧判据返空
    /// ```
    ///
    /// 负向验证（实测，同一探针换版本跑）：`22dd5a1` EXIT=101、`5a87f51` EXIT=101，
    /// 两次都红在「越位静默」这条断言上；当前版本 EXIT=0。
    ///
    /// ⚠️ 前置断言不能省：两种层序合成值若相同，那就**不是**可观测 bug
    /// （那种形状见 [`equals_start_mutation_is_invisible`]）。
    #[test]
    fn fb_at_inherited_head_still_checked_against_system_position() {
        let sys_items = ["/z"];
        let sys: Vec<String> = sys_items.iter().map(|s| s.to_string()).collect();
        let inh_items = ["/a"];
        let inh = join_path(&inh_items);
        let fb: Vec<String> = ["/a"].iter().map(|s| s.to_string()).collect();

        // 夹具自检：层数据必须真的切开（手拼 PATH_SEP 会让这个夹具静默变形）
        assert_eq!(
            split_path(&inh).collect::<Vec<_>>().join("|"),
            inh_items.join("|"),
            "夹具变形：`split_path(inherited)` 没按 PATH_SEP 切开（手拼分隔符了？）"
        );

        let good = merge_layers(None, &sys, &inh, &fb);
        // 坏序：兜底段整段提到最前，其余层（system → inherited）按原序跟上
        let mut merged = merge_paths("", &join_path(&fb));
        merged = merge_paths(&merged, &join_path(&sys_items));
        merged = merge_paths(&merged, &inh);
        let bad = PathResolution {
            value: merged,
            probed: None,
            system: sys.clone(),
            inherited: inh.clone(),
        };

        assert_ne!(
            good.value, bad.value,
            "前置事实变了：两种层序合成值相同 ⇒ 不可观测，请重写本测试"
        );
        assert_eq!(
            fallback_order_violations(&good, &fb),
            Vec::<String>::new(),
            "合法顺序被误报"
        );
        let v = fallback_order_violations(&bad, &fb);
        assert!(
            v.contains(&"/a".to_string()),
            "越位但没点名 `/a`：它的位置由 `system` 那层推到 1，兜底越位把它提到 0 \
             ⇒ 值真的变了。实得 {:?}",
            v
        );
    }

    /// 兜底项**也出现在继承段里**、但**不是**继承段真起点时，兜底段越位是
    /// **可观测**的顺序 bug（合成值从 `a;b` 变 `b;a`），判据必须抓住。
    ///
    /// 回归守卫：`earlier` 曾经含 `inherited` 自己 ⇒ `earlier.contains(beta)`
    /// ⇒ `continue` ⇒ 位置判据根本没跑 ⇒ 这一格声不响（#1070 评论 20334/20339）。
    ///
    /// ⚠️ 前置断言不能省：两种层序合成值若相同，这就**不是**可观测 bug，
    /// 判据跳过是对的（那种形状见 [`equals_start_mutation_is_invisible`]）。
    #[test]
    fn fb_in_inherited_promotion() {
        let (good, bad, fb) = layers_with_fallback_promoted(&["/a", "/b"], &["/b"]);
        assert_ne!(
            good.value, bad.value,
            "前置事实变了：两种层序合成值相同 ⇒ 这个形状已不可观测，请重写本测试"
        );
        assert_eq!(good.entries(), vec!["/a", "/b"]);
        assert_eq!(
            bad.entries(),
            vec!["/b", "/a"],
            "兜底段没被提到前面？夹具坏了"
        );
        assert!(
            fallback_order_violations(&good, &fb).is_empty(),
            "合法顺序被误报：{:?}",
            fallback_order_violations(&good, &fb)
        );
        assert_eq!(
            fallback_order_violations(&bad, &fb),
            vec!["/b".to_string()],
            "兜底项 /b 被提前到继承段之前（合成值 {}）却没被点名",
            bad.value
        );
    }

    /// 兜底项**正好等于**继承段真起点时，合法顺序不许报 —— 这就是
    /// 门槛要按「它前面那几项」算、且必须**严格**在后的理由。
    ///
    /// 只把 `earlier` 里的 `inherited` 去掉、不改比较符，这一格会**恒报**：
    /// 好序坏序都报同一个值 ⇒ 零分辨力 —— 比假报更糟（假报至少还能被看见）。
    #[test]
    fn fb_equals_start_no_false_alarm() {
        let (good, _bad, fb) = layers_with_fallback_promoted(&["/a", "/b"], &["/a"]);
        assert_eq!(good.entries(), vec!["/a", "/b"]);
        assert!(
            fallback_order_violations(&good, &fb).is_empty(),
            "兜底项等于继承段真起点，合法顺序被误报：{:?}",
            fallback_order_violations(&good, &fb)
        );
    }

    /// ⚠️ **结构性边界，不是缺陷**：兜底项正好等于继承段真起点时，
    /// 兜底段越位**合成值一个字都不变**（`/a` 怎么排都在第一位）。
    ///
    /// ⇒ 「这个目录是谁贡献的」这条信息在 `PathResolution` 里根本不存在，
    /// 任何只看 `value` / `entries` 的判据都不可能看见 —— 比较符怎么改都一样。
    /// 要盖它得让 `merge_layers` 输出「每段贡献了哪几条」的元数据，
    /// 代价远大于收益（零生产调用，见 `fallback_order_violations` 的文档）。
    ///
    /// 这条**故意断言看不见**，但它先断言**前提**（整个 `PathResolution` 相同）：
    /// 哪天 `merge_paths` 的保留首现语义变了、前提不成立，这里会先红，
    /// 提示「这条边界已消失，请改成断言报红」——
    /// 而不是变成一个永远绿的假测试。
    ///
    /// ⚠️ 断言整个结构体而不是只比 `entries`：判据只拿得到 `&PathResolution`，
    /// 四个字段全同才谈得上「任何实现都不可能区分」。只比 `entries` 弱一层。
    ///
    /// ⚠️ **但这句断言的强度要如实说**（er 指出，本 PR 修正）：
    /// 夹具里 `good` 是 `merge_layers(None, &[], &inh, &fb)` 的产物、`bad` 是手写的
    /// `PathResolution` 字面量 —— 两者 `probed` / `system` / `inherited`
    /// 都是**同一批常量**。
    ///
    /// ⇒ 真正**测出来**的只有 `value`；另三个字段相等是**构造保证**，不是测量结果。
    ///
    /// `assert_eq!` 整结构体仍然留着，价值在别处：`PathResolution` 哪天加字段，
    /// `bad` 那个字面量会**编译失败**（隐式 tripwire），逼人重新想这条边界。
    /// 但它不能当成「四字段都验过了」的证据。
    #[test]
    fn equals_start_mutation_is_invisible() {
        let (good, bad, fb) = layers_with_fallback_promoted(&["/a", "/b"], &["/a"]);
        assert_eq!(
            good, bad,
            "前提变了：fb==start 时两种层序现在 PathResolution 不同了 \
             ⇒ 这条边界已消失，请改成断言报红"
        );
        // 结构体完全相同 ⇒ 同一个纯函数在同一输入上必然同一个输出。
        // 下面这两句其实等价，留着是为了把「返空不是漏报、是必然」写成可读的断言。
        assert!(fallback_order_violations(&good, &fb).is_empty());
        assert!(
            fallback_order_violations(&bad, &fb).is_empty(),
            "判据看见了这条 —— 说明有人给了它「谁贡献的」信息，是**改进**；\
             请更新本测试与盲区清单，不要直接删"
        );
    }

    /// ⚠️ **已知盲区，钉死在此**（不让它变成一个没人知道的静默失效）。
    ///
    /// 探测成功且覆盖**全部**兜底时，顺序判据一条也验不了 —— 反序也不报。
    /// 这时守顺序的是 `merge_layers_mac_order_…`（它断言的是合成结果本身）。
    ///
    /// 哪天判据变强了（能看见这种情况），这条会红 —— 那就把它改成断言报红，
    /// 并把上面的表改掉，别直接删。
    #[test]
    fn fallback_order_violations_is_blind_when_probe_covers_everything() {
        let (_, system, inherited, fallback) = mac_layers();
        let all: String = join_path(&fallback);
        let mut merged = merge_paths("", &all);
        merged = merge_paths(&merged, &join_path(&system));
        merged = merge_paths(&merged, &join_path(&fallback)); // ← 反序
        merged = merge_paths(&merged, &inherited);
        let r = PathResolution {
            value: merged,
            probed: Some(all),
            system,
            inherited,
        };
        assert!(
            fallback_order_violations(&r, &fallback).is_empty(),
            "盲区变了 —— 若判据现在能看见这种情况，改成断言报红并删掉这条：\n{}",
            r.value
        );
    }

    /// macOS 的**另一种**真实形状：继承段第一项**也是 L1 给的**。
    ///
    /// `eval "$(/opt/homebrew/bin/brew shellenv)"` 把 `/usr/local/bin`、`/opt/homebrew/bin`
    /// 塞进 PATH 的最前面 —— 于是 `inherited` 的第一项往往不是「继承段自己的新目录」，
    /// 而是 L1 / L3 已经给过的。
    ///
    /// ⚠️ 这一格是 #1070 的第一个**修正**：`mac_layers()` 把 `~/Library/pnpm`
    /// 放在第一个，正好绕开了这个形状。
    fn mac_layers_brew_shellenv() -> (Option<String>, Vec<String>, String, Vec<String>) {
        let probed = Some(join_path(&["/opt/homebrew/bin"]));
        let system: Vec<String> = ["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        // ← 第一项 /usr/local/bin 同时被 L1 给过
        let inherited = join_path(&["/usr/local/bin", "/Users/x/mydir"]);
        let fallback: Vec<String> = ["/usr/local/bin", "/opt/homebrew/bin", "/Users/x/.cargo/bin"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        (probed, system, inherited, fallback)
    }

    /// ⚠️ 这条守的是「继承段第一项被前面层覆盖」时的基准点。
    ///
    /// 老判据拿 `split_path(inherited).next()`（= `/usr/local/bin`）当基准，
    /// 而它在合并值里第一次出现在 L1 那层（下标 1）⇒ 兜底插到真继承段 `~/mydir`
    /// 之前也能过。**这是第二个盲区**（hemo 推演，本测试实测）。
    #[test]
    fn fallback_order_violations_brew_shellenv_reversed_is_caught() {
        let (probed, system, inherited, fallback) = mac_layers_brew_shellenv();

        // 先确认正序合规（不然下面的红可能是别的原因）
        let ok = merge_layers(probed.as_deref(), &system, &inherited, &fallback);
        assert!(
            fallback_order_violations(&ok, &fallback).is_empty(),
            "正序被判成违规：\n{}",
            ok.value
        );

        // 再把兜底插到继承段之前 —— 必须被抓
        let mut merged = String::new();
        if let Some(p) = &probed {
            merged = merge_paths(&merged, p);
        }
        merged = merge_paths(&merged, &join_path(&system));
        merged = merge_paths(&merged, &join_path(&fallback)); // ← 顺序 bug
        merged = merge_paths(&merged, &inherited);
        let bad = PathResolution {
            value: merged,
            probed,
            system,
            inherited,
        };

        let v = fallback_order_violations(&bad, &fallback);
        assert_eq!(
            v,
            vec!["/Users/x/.cargo/bin".to_string()],
            "兜底插到真继承段 `~/mydir` 之前没被抓住（第二个盲区）：{v:?}\n{}",
            bad.value
        );
    }

    /// 兜底段整段越位、且继承段两项**全被 `system` 给过**时，判据照样咬得住。
    ///
    /// ⚠️ 这条**曾经是「空转」格**（断言「看不见」）。改成逐条判相对位置之后
    /// 它能看见了 —— 按原注释的约定改成断言报红，不把旧断言留着。
    ///
    /// 历史：旧基准是「`inherited` 里第一个不被 probed/system 覆盖的目录」，
    /// 继承段一个目录也不贡献时它不存在 ⇒ 直接返回空。
    /// 现在的门槛是「全部 `inherited` 项的最大位置」，与「谁贡献了目录」无关。
    #[test]
    fn fallback_order_violations_caught_when_covered_reaches_all() {
        let system: Vec<String> = ["/usr/local/bin", "/usr/bin"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let fallback: Vec<String> = ["/usr/local/bin", "/Users/x/.cargo/bin"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        // 继承段两项**全在 system 里** —— 老实现里「真起点」不存在
        let inherited = join_path(&["/usr/local/bin", "/usr/bin"]);

        // 合法顺序：不许误报
        let good = merge_layers(None, &system, &inherited, &fallback);
        assert!(
            fallback_order_violations(&good, &fallback).is_empty(),
            "合法顺序被误报：{:?}\n{}",
            fallback_order_violations(&good, &fallback),
            good.value
        );

        // 病态的「兜底插最前」：必须报
        let mut merged = merge_paths("", &join_path(&fallback));
        merged = merge_paths(&merged, &join_path(&system));
        merged = merge_paths(&merged, &inherited);
        let r = PathResolution {
            value: merged,
            probed: None,
            system,
            inherited,
        };
        assert_eq!(
            fallback_order_violations(&r, &fallback),
            vec!["/Users/x/.cargo/bin".to_string()],
            "兜底段整段越位却没被点名：\n{}",
            r.value
        );
    }

    /// Windows 的真实层数据：`system` 恒空（非 mac），兜底只有 rustup 落点。
    #[cfg(windows)]
    #[test]
    fn fallback_order_violations_windows_data() {
        let fallback = fallback_path_entries();
        assert_eq!(
            fallback.len(),
            1,
            "Windows 兜底应该只有 rustup 落点：{fallback:?}"
        );
        let inherited = "C:\\Windows\\system32;C:\\Users\\x\\bin";
        let empty: Vec<String> = Vec::new();

        let ok = merge_layers(None, &empty, inherited, &fallback);
        assert!(
            fallback_order_violations(&ok, &fallback).is_empty(),
            "正序被判假红：\n{}",
            ok.value
        );

        // 反序：兜底挪到继承段之前 —— 必须点名 rustup 落点（#1053 的 G2 格）
        let mut merged = merge_paths("", &join_path(&fallback));
        merged = merge_paths(&merged, inherited);
        let bad = PathResolution {
            value: merged,
            probed: None,
            system: empty,
            inherited: inherited.to_string(),
        };
        assert_eq!(
            fallback_order_violations(&bad, &fallback),
            fallback,
            "反序没被抓住：\n{}",
            bad.value
        );
    }

    // ---------- system_path_entries (L1) ----------

    #[cfg(target_os = "macos")]
    #[test]
    fn system_path_reads_etc_paths() {
        let entries = system_path_entries();
        // macOS 一定有这个文件；空说明读失败了。
        assert!(!entries.is_empty(), "/etc/paths 读出来是空的");
        assert!(
            entries.iter().any(|e| e == "/usr/bin"),
            "/etc/paths 里应该有 /usr/bin: {entries:?}"
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn system_path_is_empty_off_macos() {
        assert!(system_path_entries().is_empty());
    }

    // ---------- ProcessGroup ----------

    #[cfg(unix)]
    #[test]
    fn process_group_supported_on_unix() {
        let pg = ProcessGroup::from_child_id(12345);
        assert!(pg.is_supported());
        assert_eq!(pg.raw(), Some(12345));
    }

    /// `from_child_id` 在 Windows 上建不出护栏 —— **这是 API 语义，不是缺陷**。
    ///
    /// Job 要的是**进程句柄**（`HANDLE`），而 pid 不是 handle（两个不同的
    /// 命名空间，数值上还可能撞）。只有 pid 时无从下手，只能返回无护栏。
    ///
    /// ⇒ 这个测试钉住的是「**别让人误以为 from_child_id 在 Windows 也能用**」。
    ///   要护栏请用 [`ProcessGroup::attach`]（见下面的 windows 测试）。
    #[cfg(not(unix))]
    #[test]
    fn from_child_id_cannot_build_guard_on_windows() {
        let pg = ProcessGroup::from_child_id(12345);
        assert!(
            !pg.is_supported(),
            "from_child_id 在 Windows 上不该声称有护栏 —— 它只有 pid，建不出 Job"
        );
        assert_eq!(pg.raw(), None, "Windows 没有 pgid 概念");
        assert!(!pg.can_terminate(), "Windows 没有 SIGTERM 语义");
    }

    #[cfg(unix)]
    #[test]
    fn kill_already_dead_group_is_harmless() {
        // 一个几乎不可能存在的 pgid —— kill 应该静默返回 ESRCH，不 panic。
        let pg = ProcessGroup {
            pgid: Some(999_999),
        };
        pg.kill();
        pg.kill(); // 幂等
    }

    /// ⭐ Windows 核心判据：**Job Object 必须收掉孙进程**。
    ///
    /// 这是 `reap_kills_grandchildren_too` 的 Windows 版。两边形状一样
    /// （wrapper 派生孙进程），但机制不同：unix 靠进程组，Windows 靠 Job。
    ///
    /// ⚠️ **CI 跑在 Linux，这条测试在 CI 上不执行**（`#[cfg(windows)]`）——
    /// 所以 Windows 上的行为只能本地验，改这块的人**必须在本机跑一遍**：
    ///
    /// ```bash
    /// cargo test -p legion-core spawn::tests::windows
    /// ```
    ///
    /// 负向验证（改坏它应该红）：把 `attach` 换回 `from_child_id`，
    /// 这条应该立刻失败 —— 2026-11-08 实测确实如此。
    #[cfg(windows)]
    #[test]
    fn windows_job_reaps_grandchildren() {
        use std::process::{Command, Stdio};
        use std::time::Duration;

        // `ping -n 30` ≈ 30 秒，够实验；输出丢 NUL 免得管道撑爆。
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/C", "ping -n 30 127.0.0.1 > NUL"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let mut child = cmd.spawn().expect("起不了 cmd.exe");

        // ⭐ 紧贴 spawn —— 这是 Windows 上唯一能建出 Job 的方式
        let group = ProcessGroup::attach(&child);
        assert!(
            group.is_supported(),
            "attach 没能挂上 Job Object（护栏失效）—— 检查 win32job 与权限"
        );

        // 等孙进程起来（`ping` 由 cmd 派生）。
        //
        // ⚠️ **必须轮询，不能固定 sleep**（2026-11-08 实测踩到）：
        //    单独跑 600ms 够，`cargo test` 并发跑同样的 600ms 就不够 ——
        //    每次查子进程都要**起一个 powershell.exe**（几百毫秒），加上
        //    并发抢 CPU，固定等待会在这里变成 flaky。
        //    跟 unix 那条 `reap_kills_grandchildren_too` 同款做法：重试到出现为止。
        let mut grandkids = Vec::new();
        for _ in 0..60 {
            grandkids = windows_children_of(child.id());
            if !grandkids.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !grandkids.is_empty(),
            "孙进程没起来 ⇒ 这个测试没验到东西（假绿），别当成通过"
        );

        let outcome = reap(&mut child, group, Duration::from_millis(200));
        assert!(
            matches!(outcome, ReapOutcome::Killed | ReapOutcome::AlreadyExited),
            "reap 结果异常：{outcome:?}"
        );

        // ⭐ 核心断言：孙进程必须没了
        std::thread::sleep(Duration::from_millis(400));
        let survivors: Vec<u32> = grandkids
            .into_iter()
            .filter(|pid| windows_pid_alive(*pid))
            .collect();

        // 清理，别把残留留给下一轮
        for pid in &survivors {
            let _ = Command::new("taskkill")
                .args(["/F", "/PID", &pid.to_string()])
                .output();
        }

        assert!(
            survivors.is_empty(),
            "Job Object 没带走孙进程：{survivors:?} 还活着 \
             ⇒ 孤儿回收在 Windows 上是坏的"
        );
    }

    /// 查 Windows 上某进程的直接子进程。
    ///
    /// ⚠️ 用 `Get-CimInstance`（能查 `ParentProcessId`），不用 `Get-Process`
    /// （查不了父子关系，且 PID 不存在会抛错）。
    #[cfg(windows)]
    fn windows_children_of(pid: u32) -> Vec<u32> {
        let out = match std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "Get-CimInstance Win32_Process -Filter 'ParentProcessId={pid}' | \
                     ForEach-Object {{ $_.ProcessId }}"
                ),
            ])
            .output()
        {
            Ok(o) => o,
            Err(_) => return Vec::new(),
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect()
    }

    #[cfg(windows)]
    fn windows_pid_alive(pid: u32) -> bool {
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "Get-CimInstance Win32_Process -Filter 'ProcessId={pid}' | \
                     ForEach-Object {{ $_.ProcessId }}"
                ),
            ])
            .output();
        match out {
            Ok(o) => !String::from_utf8_lossy(&o.stdout).trim().is_empty(),
            Err(_) => false,
        }
    }

    // ---------- resolve_path（不设 env，只验形状）----------

    #[test]
    fn resolve_path_keeps_inherited_and_adds_fallback() {
        let r = resolve_path();
        // 继承来的必须留着：可能是用户从终端 `export PATH=... && legion` 加的。
        let inherited_nonempty = !r.inherited.is_empty();
        if inherited_nonempty {
            for seg in split_path(&r.inherited) {
                assert!(r.contains(seg), "最终 PATH 丢了继承的 {seg}：\n{}", r.value);
            }
        }
        // 静态兜底必须在（按平台：issue #254）。
        //
        // ⚠️ 这里原来是 `#[cfg(windows)] assert!(!r.value.is_empty())` ——
        //    **弱断言**：只测到「没全丢」，没测到「兜底在不在」。
        //    为了「通用」削弱判据比复制粘贴糟糕，因为它看起来是绿的。
        //    ⇒ 两边各写**实质断言**（正确的期望值随平台变化 ⇒ `#[cfg]` 分叉）。
        #[cfg(not(windows))]
        assert!(r.contains("/usr/local/bin"), "最终 PATH 缺 /usr/local/bin");
        #[cfg(windows)]
        {
            let cargo_bin = fallback_path_entries()
                .into_iter()
                .find(|p| p.contains(".cargo"))
                .expect("兜底必须有 rustup 落点");
            assert!(
                r.contains(&cargo_bin),
                "最终 PATH 缺兜底 {cargo_bin}（cargo 找不到的根源）：\n{}",
                r.value
            );
        }

        // ⭐ 核心判据：即使探测失败，L1 那一层也必须在了。
        // —— 这是「L1 保底」的可执行版本。
        for seg in &r.system {
            assert!(r.contains(seg), "最终 PATH 丢了 /etc/paths 里的 {seg}");
        }
    }

    #[test]
    fn resolve_path_has_no_duplicates() {
        let r = resolve_path();
        let mut seen = std::collections::HashSet::new();
        for seg in split_path(&r.value) {
            assert!(seen.insert(seg), "PATH 里重复了 {seg}：\n{}", r.value);
        }
    }

    #[test]
    fn resolve_path_has_no_empty_segments() {
        let r = resolve_path();
        assert!(
            // ⚠️ 用 `PATH_SEP` 拼出平台对应的「双分隔符」（issue #254）：
            //    unix 是 `::`，Windows 是 `;;`。硬编码 `"::"` 在 Windows 上
            //    等于永远判为通过（因为 `;` 分隔的串里不会出现 `::`）。
            r.value
                .split(PATH_SEP)
                .all(|s| !s.is_empty() || r.value.is_empty()),
            "PATH 里有空段（会被解释成当前目录）：\n{}",
            r.value
        );
    }

    /// ⭐ 每一段都得是一个**干净的绝对路径**。
    ///
    /// 这条是补出来的 —— 2026-11-05 真踩过：探测脚本多转义了一层反斜杠，
    /// zsh 把 `\"$PATH\"` 当字面引号 ⇒ 最终 PATH 末尾出现
    /// `":/opt/homebrew/bin"` 这种脏段。
    ///
    /// **而当时那 15 条测试全绿** —— 因为它们只验了「不重复 / 不空段」，
    /// 没验「段本身是不是合法」。⇒ 测试绿 ≠ 对。
    ///
    /// # ⚠️ 什么算「脏」，什么不算（2026-11-05 评审纠正）
    ///
    /// 第一版把「含空白」也当成脏，那是**错的**：
    ///
    /// ```text
    /// /Users/mima0000/Library/Application Support/com.ides.desktop/bin
    ///                                  ↑ 空格，但这是**合法路径**
    /// ```
    ///
    /// ides 把自己装在 `Application Support` 里，那是 macOS 的标准位置。
    /// PATH 里带空格完全合法（shell 只在 split 时看 `:`，不看空格）。
    /// ⇒ 把空白判脏会让这条测试在**真实的 agent 环境里永久红**，
    ///   而 CI（Linux、路径短且无空格）把它掩盖了。
    ///
    /// **真正要抓的是「引号」和「相对路径」** —— 那两个才是探测环节的故障信号。
    /// 判据：**只断言「机制坏了会怎样」，不断言「环境长什么样」。**
    #[test]
    fn resolve_path_every_segment_is_a_clean_absolute_path() {
        let r = resolve_path();
        for seg in split_path(&r.value) {
            assert!(
                !seg.contains('"') && !seg.contains('\''),
                "PATH 段里混进了引号（探测脚本转义错了？）：{seg:?}\n完整 PATH：\n{}",
                r.value
            );
            // ⚠️ 判据是 `is_absolute()`，**不是** `starts_with('/')`（issue #254）：
            //    Windows 上 `/usr/local/bin` 是 rooted 但**不是** absolute（没有盘符），
            //    而 `C:\Windows` 才是。拿 `'/'` 当头字符判，在 Windows 上
            //    「全错」和「全对」看起来一模一样 —— 这条测试就白测了。
            assert!(
                std::path::Path::new(seg).is_absolute(),
                "PATH 段不是绝对路径（会被当成相对当前目录）：{seg:?}\n完整 PATH：\n{}",
                r.value
            );
        }
    }

    /// 探测成功时，结果里必须有用户 shell 才有的东西（`~/.cargo/bin` 之类
    /// 是 rustup 写进 PATH 的，但 **mise 目录只有 `.zshrc` 才挂**）。
    ///
    /// ⚠️ 这条**故意允许跳过**：`SHELL=/bin/false`、CI 容器、没装 mise 的机器
    /// 都会让探测失败 —— 那时降级到 L1 是**正确行为**，不该红。
    /// 但它能抓住「探测静默地什么都没拿到、而代码看起来在干活」。
    #[test]
    fn resolved_path_is_usable_when_probe_succeeds() {
        let r = resolve_path();
        if !r.probe_succeeded() {
            eprintln!("[skip] shell 探测失败（降级到 L1），跳过可执行性检查");
            return;
        }
        // 探测成功 ⇒ 至少应该有一条 L1 之外的路径（用户 shell 自己加的）。
        let outside_l1 = split_path(&r.value).any(|s| !r.system.iter().any(|l1| l1 == s));
        assert!(
            outside_l1,
            "探测说成功了，但最终 PATH 里全是 /etc/paths 的内容（探测等于没干活）：\n{}",
            r.value
        );
    }

    // ========================================================================
    // 孤儿回收（真起进程验，不是 mock）
    // ========================================================================

    /// 进程状态。
    ///
    /// ⚠️ 不能用 `kill(pid, 0)` 判活 —— **它对僵尸进程也返回成功**，
    /// 而僵尸恰恰说明信号已经送到了（正是我们要验的）。见 skill §10。
    #[cfg(unix)]
    fn process_state(pid: u32) -> Option<String> {
        let out = std::process::Command::new("ps")
            .args(["-o", "state=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    /// 「真的还活着吗」。
    ///
    /// | `ps` 结果 | 含义 | 算活？ |
    /// |---|---|---|
    /// | 查不到 | 没了 | ❌ |
    /// | `Z…` | 僵尸（已死，等回收） | ❌ |
    /// | `R` / `S` / `D` | 真的还活着 | ✅ |
    #[cfg(unix)]
    fn really_alive(pid: u32) -> bool {
        match process_state(pid) {
            None => false,
            Some(st) => !st.starts_with('Z'),
        }
    }

    /// 某个 pid 的直接子进程列表。
    ///
    /// 用 `-A -o pid=,ppid=` 而不是 `--ppid`：后者是 GNU ps 专属，
    /// macOS 的 BSD ps 不认。
    #[cfg(unix)]
    fn children_of(pid: u32) -> Vec<u32> {
        let out = match std::process::Command::new("ps")
            .args(["-A", "-o", "pid=,ppid="])
            .output()
        {
            Ok(o) => o,
            Err(_) => return Vec::new(),
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let mut it = line.split_whitespace();
                let child: u32 = it.next()?.parse().ok()?;
                let parent: u32 = it.next()?.parse().ok()?;
                (parent == pid).then_some(child)
            })
            .collect()
    }

    /// 起一个「wrapper + 两个孙进程」—— 正是 `uvx → python` 那个形状。
    ///
    /// ⚠️ `trap '' TERM` 让 wrapper **忽略 SIGTERM**（模拟那些注册了
    /// handler 的 Python / Node server）⇒ 保证走到 SIGKILL 那条路。
    /// 孙进程（`sleep`）不忽略，会被组里的 SIGTERM 收掉。
    #[cfg(unix)]
    fn spawn_wrapper_with_grandchildren() -> std::process::Child {
        let mut cmd = std::process::Command::new("sh");
        cmd.arg("-c")
            .arg("trap '' TERM; sleep 300 & sleep 300 & wait")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        configure_process_group(&mut cmd);
        cmd.spawn().expect("起不了 sh")
    }

    #[cfg(unix)]
    #[test]
    fn reap_nothing_to_do_on_already_exited_child() {
        let mut cmd = std::process::Command::new("true");
        configure_process_group(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        // 等它自己退干净。
        let _ = child.wait();
        // 再 reap 一次：应该是 AlreadyExited，而且**不能 panic**。
        let group = ProcessGroup::from_child_id(child.id());
        assert_eq!(
            reap(&mut child, group, std::time::Duration::from_millis(10)),
            ReapOutcome::AlreadyExited
        );
    }

    /// ⭐ 核心判据（#200 验收第 4 条）：**孙进程也必须没了**。
    ///
    /// 这一条是「以前 `Child::kill()` 只杀一层、孙进程变孤儿」的**负向对照**：
    /// 把 `configure_process_group` 那行去掉、把 `reap` 换成 `child.kill()`，
    /// 这个测试就该红。
    #[cfg(unix)]
    #[test]
    fn reap_kills_grandchildren_too() {
        let mut child = spawn_wrapper_with_grandchildren();
        let wrapper_pid = child.id();
        let group = ProcessGroup::from_child_id(wrapper_pid);
        // 让 `trap '' TERM` 先生效（sh 要跑到那一行）。
        std::thread::sleep(std::time::Duration::from_millis(60));

        // 先确认「孙进程真的起来了」——否则后面「已经没了」是假绿。
        let mut grandchildren = Vec::new();
        for _ in 0..50 {
            grandchildren = children_of(wrapper_pid);
            if !grandchildren.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            !grandchildren.is_empty(),
            "测试自身就不对：wrapper {wrapper_pid} 底下没看到孙进程"
        );

        let outcome = reap(&mut child, group, std::time::Duration::from_millis(100));
        assert_eq!(outcome, ReapOutcome::Killed, "应该靠 SIGKILL 收场");

        // ⭐ 孙进程必须跟着死。给一点点时间让内核完成状态变更。
        let mut survivors = Vec::new();
        for _ in 0..50 {
            survivors = grandchildren
                .iter()
                .copied()
                .filter(|p| really_alive(*p))
                .collect();
            if survivors.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            survivors.is_empty(),
            "孙进程还活着（这就是「卸载了但进程还在」）：{survivors:?}\n\
             wrapper={wrapper_pid} 当时的孙进程={grandchildren:?}"
        );
    }

    /// 回收**必须是有界的**：不管子进程多顽固，耗时都在预算附近。
    ///
    /// 这是 skill §10③ 那个坑的可执行版本：「超时」不能变成「等更久」。
    ///
    /// # ⚠️ 2026-11-07 修过一次 flaky（CI 上 `left: Exited, right: Killed`）
    ///
    /// 原来靠 `std::thread::sleep(60ms)` 猜「sh 已经跑到 `trap` 那一步了」。
    /// **这是 sleep-based synchronization** —— CI 慢机器上进程启动 + 跑到 trap
    /// 可能超过 60ms，SIGTERM 就打进了「trap 还没生效」的窗口 ⇒ sh 被直接杀掉
    /// ⇒ `reap` 返回 `Exited` ⇒ 测试红。
    ///
    /// 实测（本机 5 次/档）：`spawn 后 0ms 发 TERM` → **0/5 通过（全 Exited）**，
    /// `20ms` 之后才 5/5 通过。**那条 60ms 是在赌 CI 的速度。**
    ///
    /// ⇒ 现在改成**让子进程自己说「我准备好了」**：trap 生效后先 `echo ready`，
    /// 测试读到那一行才发 SIGTERM。**不赌时间，赌因果。**
    #[cfg(unix)]
    #[test]
    fn reap_is_bounded_even_if_child_ignores_signals() {
        // `trap '' TERM` + 无限 sleep ⇒ SIGTERM 一定被忽略。
        //
        // ⚠️ `echo ready` **必须放在 trap 之后**：它出现 ⇒ trap 一定已生效。
        let mut cmd = std::process::Command::new("sh");
        cmd.arg("-c")
            .arg("trap '' TERM; echo ready; sleep 300")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped()) // ← 为了读那一行 ready
            .stderr(std::process::Stdio::null());
        configure_process_group(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let group = ProcessGroup::from_child_id(child.id());

        // ⭐ 等到「ready」再发 TERM —— **不能用固定 sleep 猜。**
        //
        // 用 `recv_timeout` 而不是裸 `read_line`：万一 `sh` 起不来，
        // 裸读会把测试**挂死**（挂死比红更糟 —— CI 要等超时才报）。
        let stdout = child.stdout.take().expect("stdout 是 piped");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead as _;
            let mut line = String::new();
            let _ = std::io::BufReader::new(stdout).read_line(&mut line);
            let _ = tx.send(line);
        });
        let ready = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("sh 10 秒内没说出 ready —— 这是环境问题，不是被测代码的问题");
        assert_eq!(
            ready.trim(),
            "ready",
            "sh 的第一行输出应该是 ready（trap 已生效的标志），实际是 {ready:?}"
        );

        let started = std::time::Instant::now();
        let outcome = reap(&mut child, group, std::time::Duration::from_millis(200));
        let elapsed = started.elapsed();

        assert_eq!(
            outcome,
            ReapOutcome::Killed,
            "SIGTERM 被忽略，应该走 SIGKILL"
        );
        // 预算是 200ms(T) + 200ms(K)。给足余量应对 CI 慢机器，但必须远小于 sleep 300。
        assert!(
            elapsed < std::time::Duration::from_secs(4),
            "回收用了 {elapsed:?}，远超预算 —— 「超时」变成「等更久」了"
        );
    }

    /// `SIGTERM` 够用的场景要**返回 Exited**（走了干净退出，不是被 KILL 的）。
    #[cfg(unix)]
    #[test]
    fn reap_gentle_terminate_is_enough_for_cooperative_child() {
        // 普通 sleep 不忽略 SIGTERM，会老实退出。
        let mut cmd = std::process::Command::new("sleep");
        cmd.arg("300")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        configure_process_group(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let group = ProcessGroup::from_child_id(child.id());

        let outcome = reap(&mut child, group, std::time::Duration::from_secs(2));
        assert_eq!(
            outcome,
            ReapOutcome::Exited,
            "合作型子进程应该被 SIGTERM 干净收掉，而不是等到 SIGKILL"
        );
    }
}
