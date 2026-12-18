//! **平台信息原语** —— 「壳开原语」的模板实现（issue #2）。
//!
//! ## 它回答什么
//!
//! 「这个进程跑在什么平台」—— **只回答事实，不做任何判断**
//! （`AGENTS.md` §3「壳归壳」）。
//!
//! 报不报、报哪个字段、怎么分析，**全在前端**。
//! 所以这里连「埋点需要什么」都不该知道 —— 它只是把平台事实摆出来。
//!
//! ## 为什么放在 core 而不是壳里
//!
//! 用 `std::env::consts::*`：**零依赖、零系统调用、跨平台一致**，
//! 且**没有任何 Tauri 依赖** ⇒ `cargo test -p legion-core` 能单跑
//! （这就是「壳归壳」铁律的验证方式）。
//!
//! 壳那边只做**一行转发**。
//!
//! ## ⚠️ 为什么不给 `osVersion`
//!
//! 需求（`docs/telemetry.md` §4.1）说的是「**平台分布 / 按平台看留存**」——
//! `osName` 就够（windows / macos / linux 三分）。
//!
//! 而 `osVersion` 在 Rust **std 里没有**，必须二选一：
//!
//! | 做法 | 代价 |
//! |---|---|
//! | 加依赖（`sysinfo` / `os_info`） | 一个只为一格埋点引入的整包依赖 |
//! | 三平台各写一段（Windows 读注册表 / macOS 起 `sw_vers` / Linux 读 `/etc/os-release`） | 三个平台分支 + 起子进程 |
//!
//! 两个都不划算 **在「还不确定要它」的时候**。
//! ⇒ 先不做。**需要时再加是加实现，不是改契约**（`OsInfo` 加字段向后兼容）。
//!
//! ⚠️ 但要记住这个代价：**埋点数据是一次性的 —— 没采集就永远没有。**
//! 如果将来确实要「Win10 vs Win11」这种细分，那今天这一段就得补，
//! 而**补不回历史数据**。
//!
//! ## 为什么带 `arch`
//!
//! `std::env::consts::ARCH` 同样是编译期常量，**零成本**。
//! 而它的分析价值高于 `osVersion`：**Apple Silicon 与 Intel 的差异，
//! 比 macOS 大版本之间的差异更可能影响留存**。
//!
//! ⚠️ 但**原语给全、前端只取所需** —— 埋点报不报 `arch` 是前端决定的事，
//! 不是这里替它砍掉的理由。这就是「壳只给原语，判断在前端」的具体样子。

use serde::Serialize;

/// 平台信息。
///
/// ⚠️ **字段是编译期常量，不是运行时探测。**
///
/// 来自 `std::env::consts`：交叉编译时它们反映的是**目标平台**，
/// 不是编译机 —— 这正是我们要的语义（「这个二进制会在什么平台跑」）。
///
/// ⚠️ `rename_all = "camelCase"` **必须有**：
/// 前端契约（`contract.ts`）是 camelCase，Rust 字段是 snake_case。
/// 少了这行，前端拿到的是 `os_name` 而 TS 声明 `osName`
/// ⇒ **类型检查全绿、运行值是 `undefined`**（最典型的假绿）。
/// `tests::serializes_to_camel_case` 就是钉这个的。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OsInfo {
    /// OS 名 —— `windows` / `macos` / `linux`
    /// （`std::env::consts::OS` 的取值，小写、无空格）。
    pub os_name: String,
    /// CPU 架构 —— `x86_64` / `aarch64` / `x86` 等
    /// （`std::env::consts::ARCH` 的取值）。
    pub arch: String,
}

/// 当前平台信息。
///
/// 纯函数（返回值只由编译目标决定）⇒ 可单测、无副作用。
pub fn os_info() -> OsInfo {
    OsInfo {
        os_name: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
    }
}

// ============================================================================
// 绝对路径示例 —— prompt 里举例子用的那个前缀（issue #681 的回归）
// ============================================================================
//
// ## 为什么这是个「平台事实」，值得放在这里
//
// agent 的 prompt 里有一句「贴图 / 交付文件必须写绝对路径」。
// 这句话是**平台无关**的，但「绝对路径长什么样」是**平台相关**的：
// Windows 是 `C:/Users/x/a.png`，macOS 是 `/Users/x/a.png`。
//
// 2026-11-21 之前那段 prompt 把 `C:/` 直接写死在字符串里 ⇒ macOS / Linux 上的
// agent 照着它写盘符路径 ⇒ 图片被转成 `asset://` 静默 404、链接 `open_path` 打不开。
// **一个平台的事实用字面量代替，就是一次系统性误导**（不是个别 agent 自作主张）。
// 这跟 [`effective_shell`] 那条「提示和执行必须走同一个解析」是同一个病，
// 只是对象从 shell 换成了路径分隔符。
//
// ## ⚠️ 判据是 OS，不是 shell
//
// 有个诱人的错解：按 `effective_shell()` 推。不对 ——
// Windows 上跑 git-bash 时 shell 是 bash，但文件系统的绝对路径照样是 `C:/...`。
// **路径写法跟「文件系统」有关，跟「agent 用哪个 shell」无关。**

/// [`abs_path_example_prefix`] 的**纯函数内核**（接 os 名，不读编译期常量）。
///
/// 拆出来的理由跟 `effective_shell_from` 一样：能在**任何**平台上
/// 把三个分支都测一遍。否则 macOS 那支要等真机才发现写错。
///
/// ⚠️ 未知平台落到 POSIX 形状（`/home/x`）：Windows 是需要盘符的那个**例外**，
/// 猜错方向的代价不对等 —— 给 Unix 机器一个盘符路径必然失效，
/// 给未知平台一个 POSIX 路径至少有一半机会对。
#[must_use]
pub fn abs_path_example_prefix_for(os: &str) -> &'static str {
    match os {
        "windows" => "C:/Users/x",
        "macos" => "/Users/x",
        _ => "/home/x",
    }
}

/// **本机**绝对路径的示例前缀（不带结尾分隔符）。
///
/// 只用于 prompt 里举例子 —— 不是真路径，`x` 是用户名的占位符。
/// 拼出来的成品：`{prefix}/a.png`。
#[must_use]
pub fn abs_path_example_prefix() -> &'static str {
    abs_path_example_prefix_for(std::env::consts::OS)
}

// ============================================================================
// shell —— agent 的 bash 工具该用哪个 shell（issue #391）
// ============================================================================
//
// ## 为什么是「写死 + env 覆盖」，不是「嗅探用户登录 shell」
//
// 嗅探技术上**完全可行**：`getpwuid(getuid()).pw_shell` 就是它
// （Node 的 `os.userInfo().shell`、社区包 `default-shell` 都这么干），
// VS Code 的 terminal profile 探测也走这套。
// 本仓库 `spawn.rs` 的 L3 PATH 探测也早就在读 `$SHELL`。
//
// **但嗅探到的是「用户的登录 shell」，不是「该塞给 agent 跑的 shell」。**
//
// 这一步之差是关键：
//
// | 用户把登录 shell 设成 | 塞给 agent 会怎样 |
// |---|---|
// | fish | `export FOO=1 && cmd` / `$()` / `2>&1` 全不兼容 —— **直接挂** |
// | zsh | 最阴：**默认不做 word splitting**。`files=$(ls); rm $files`
//        在 bash 删多个、在 zsh 当一个 —— **跑成功了，但行为不同** |
// | csh / tcsh / nushell | 完全是另一套语法 |
//
// 第二行才是真危险：**它不报错**。而这个工具要治的恰恰是「agent 不知道
// 自己用的什么」—— 嗅探会把「知道是 bash」变成「不知道是 bash 还是 zsh」，
// **方向反了**。
//
// ⇒ agent 要的不是「和用户一致」，是**一个语义确定的 shell**。
//   要变通就显式设 [`SHELL_BACKEND_ENV`]。
//
// ⚠️ 本仓库已经为这件事付过一次代价：`spawn.rs` 的 L3 探测失败清单里
//    明确写着「fish 语法不同」—— 所以才有了 L1 保底。
//
// ## ⚠️ macOS 上的 `bash` 是 3.2（2007）
//
// 实测（2026-11-14，macOS x86_64）：`/bin/sh` 和 `/bin/bash` **都是**
// bash 3.2.57，`readarray` / `${x^^}` / `shopt -s globstar` / `&>>` 全无。
// ⇒ 从 `sh` 改成 `bash` **在能力上零提升**，只是名字对了、「不是 POSIX 受限模式」了。
//
// 所以这里**不带路径**、走 PATH 解析：装了 Homebrew bash 5 的用户
// 自动拿到新版，没装的落到 `/bin/bash` 3.2 —— **跟现状一样，不会更坏**。
// 真实落点是哪一个，由 [`resolve_shell_path`] 算出、由 `shellHint` 告诉 agent。

/// env 覆盖 —— 设了就优先用它当 shell（对应 issue #391 的 D4）。
///
/// 为什么留这个口子：`pwsh` 不是每台 Windows 都有；某台机器上 shell 装在
/// 怪地方、或就想用 git-bash，得有一条**不改代码**的路。
///
/// ⚠️ 名字带 `LEGION_` 而不是沿用 hermes 的 `IDES_SHELL_BACKEND` ——
/// 那是另一个产品，它的 env 不该悄悄管到 legion 头上（同一个变量名
/// 两个含义是最坏的情况）。
pub const SHELL_BACKEND_ENV: &str = "LEGION_SHELL_BACKEND";

/// 当前平台的**默认 shell 名**（不带路径 ⇒ 交给 PATH 解析）。
///
/// ## Windows 为什么是 `pwsh` 而不是 `cmd`（决策 D1/D2，2026-11-14）
///
/// `cmd` 是 1987 年的产物：无管道对象、无 `$()`、旧版不认 `&&`、引号规则
/// 反直觉，另加 UTF-8 中文输出乱码（除非每次 `chcp 65001`）。
/// 更要紧的是 **LLM 训练量**：PowerShell 语料远多于 cmd。
///
/// ⚠️ 这与 hermes 的默认值**不一样**（那边选 `cmd`，因为它 `run_script`
/// 在 Windows 只能生成 `.bat`、走不了 pwsh）。legion 没有 `run_script`
/// 这个包袱 ⇒ **可以选更好的那个**。
///
/// ## ⚠️ 2026-12-16 起：这只是「探测全失败时的兜底名」，不是 Windows 首选（#1577）
///
/// 煊 12-16 拍：Windows 装了 git-bash 就**优先用它**（POSIX 语义、启动更快），
/// `pwsh` / `powershell` 退成 fallback —— 即 11-14 的 D1「Windows 默认 pwsh」
/// 被这条推翻（历史留着，不删）。真正的首选是 [`pick_available_shell`] 探测到的
/// **git-bash 绝对路径**；`shell()` 保持 `pwsh` 是因为它是「兜底名」，
/// 而裸名 `bash` 在 Windows 上会被 `CreateProcess` 解析到 `System32\bash.exe`
/// （WSL 启动器）—— 兜底名不能是它。
pub const fn shell() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "pwsh"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "bash"
    }
}

/// 实际生效的 shell：`LEGION_SHELL_BACKEND` 非空 → 用它；空/缺失 → 探测 / 平台默认。
///
/// ⚠️ 空白串当「没设」—— `FOO="  "` 是运维常态，不该当 shell 名。
///
/// ⚠️ 返回值统一过 [`resolve_shell_path`]（#1577）：env 里写的是裸名
/// （`LEGION_SHELL_BACKEND=bash`）也解析成**绝对路径**再交出去 ——
/// 这样「提示」和「执行」拿到的是同一个字符串（#391 S2），而且 Windows 上
/// 裸 `bash` 不会落进 `System32` 的 WSL 启动器。
pub fn effective_shell() -> String {
    let chosen = effective_shell_from(
        std::env::var(SHELL_BACKEND_ENV).ok(),
        pick_available_shell().as_deref(),
    );
    resolve_shell_path(&chosen)
}

/// [`effective_shell`] 的**纯函数内核**。
///
/// ## 为什么拆出来
///
/// 改 `std::env` 的测试在多线程里**互相打架**（env 是进程全局的）—— 那就是
/// 典型 flaky 的来源。把判定逻辑抽成「接两个参数」，测试就不必动 env 了。
///
/// ## 三级优先级
///
/// 1. **env 覆盖**（`LEGION_SHELL_BACKEND`）—— 人显式指定的，最高
/// 2. **探测到的可用 shell**（[`pick_available_shell`]）—— 本机真能跑的那个
/// 3. **平台默认**（[`shell()`]）—— 探测全部失败时的名实兼容值
///
/// ⚠️ 第 3 层给的是**名字**，这时 `Command::new` 可能还是找不到 —— 但那是
/// 真的没有 shell 可用，应该让它报出真实的 spawn 错误，而不是我们预先
/// 编一个看上去正常的路径。
fn effective_shell_from(raw: Option<String>, available: Option<&str>) -> String {
    custom_shell_from_env(raw)
        .or_else(|| available.map(str::to_string))
        .unwrap_or_else(|| shell().to_string())
}

/// env 覆盖值的清洗。`None` = 没设（或设了空白）。
fn custom_shell_from_env(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// 候选链 —— **按顺序探测，取第一个真能启动的**。
///
/// ## 这是「探测可用性」，不是「嗅探用户偏好」
///
/// 两者必须分清（我在 2026-11-14 的调查里一开始混了）：
///
/// | 探什么 | 例子 | 结论 |
/// |---|---|---|
/// | **用户偏好** | `$SHELL` / `getpwuid().pw_shell` | ⚠️ **不能用**（fish / nu 语义不同，且 GUI 启动时可能为空） |
/// | **可用性** | 这个候选能不能 stat 到、是不是 WSL 假 bash | 该用 |
/// | 主流 agent 做法（Docker / penguin-harness / MinimalCode / worktrunk / Pi） |
/// | 全是后者 |
/// | 反面教材：opencode issue #8396 | 优先 `$SHELL` | ⇒ Windows 上用 WSL bash，**Windows 环境变量全丢** |
///
/// ⇒ 候选链里**没有 `$SHELL` 的位置**。想要用户的 shell，请显式设
/// `LEGION_SHELL_BACKEND`。
///
/// ## 顺序
///
/// | 平台 | 顺序 | 理由 |
/// |---|---|---|
/// | Windows | **git-bash（探测绝对路径）** → `pwsh` → `powershell` → `cmd` | 煊 12-16 拍（#1577）：装了 git-bash 就优先它（POSIX 语义、启动快）；11-14 的 D1 曾定 pwsh 为默认，12-16 因 git-bash 优先而退为 fallback |
/// | 其他 | `bash` → `zsh` → `sh` | 煊 11-14 拍：Linux/macOS 用 bash |
///
/// ⚠️ **Windows 的 git-bash 不在下面这张名字表里** —— 裸名 `bash` 会被
/// `CreateProcess` 解析到 `System32\bash.exe`（WSL 启动器），所以它走
/// `windows_git_bash()` 探测**绝对路径**，排在所有名字候选之前
///（见 [`pick_available_shell`]；完整优先级钉在 `WINDOWS_SHELL_ORDER`）。
///
/// ⚠️ **Windows 上的 `bash` 可能是 WSL 启动器**（`%SystemRoot%\System32\bash.exe`）
/// —— 它会把命令扔进 Linux 命名空间，**而且不报错**。见 [`is_wsl_launcher_path`]。
///
/// ⚠️ 内部候选链**不是**用户偏好。比如 `bash` 不在时退到 `zsh`：agent 会通过
/// `shellHint` 知道自己拿到的是 zsh（分词差异就在提示里）。
fn shell_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        // 去掉首项 git-bash（它走绝对路径探测，不在名字表里）
        &WINDOWS_SHELL_ORDER[1..]
    }
    #[cfg(not(target_os = "windows"))]
    {
        &["bash", "zsh", "sh"]
    }
}

/// Windows 上 shell 的**完整优先级**（单一事实源 —— 测试钉住顺序）。
///
/// `"git-bash"` 是个逻辑名：真值是探测到的 `...\Git\bin\bash.exe`
/// **绝对路径**，不是能直接交给 `Command::new` 的名字。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
static WINDOWS_SHELL_ORDER: &[&str] = &["git-bash", "pwsh", "powershell", "cmd"];

/// [`pick_available_shell`] 的优先级内核：探测到的 git-bash **永远先于**名字候选。
fn pick_shell_from(git_bash: Option<String>, named: Option<String>) -> Option<String> {
    git_bash.or(named)
}

/// 本机真的有哪个候选 shell —— 返回**绝对路径**（不是名字）。
///
/// ## 为什么必须是绝对路径（#1577）
///
/// Windows 的 `CreateProcess` 查找顺序：exe 目录 → 当前目录 → **System32** → PATH。
/// 裸名 `bash` 命中的是 `C:\Windows\System32\bash.exe`（**WSL 启动器**），
/// 不是 git-bash —— 环境变量全丢、路径全对不上，而且**退出码可能是 0**。
/// 所以探测到路径就**把路径交出去**，让 `Command::new` 不再走它的搜索顺序。
///
/// ## 为什么要缓存
///
/// 探测要遍历 PATH（几十个目录 × 几个候选 = 上百次 `stat`），Windows 上还要
/// 起一次 `reg query` 查 Git for Windows 安装位置。
/// 每条 bash 工具调用都做一次就是白发开销。
///
/// 参考量级：Rust 的 `envvars` crate 完整探测一套要 **~1s（Windows）/ ~10ms（Unix）**
/// —— 那是它会把每个 shell 起起来拿环境变量。我们只 `stat`，便宜很多，
/// 但也没便宜到能每条命令都做。
///
/// 缓存到进程生命周期：改了 `LEGION_SHELL_BACKEND` 要重启才生效。
/// 这是**有意**的 —— shell 在会话中途变会让 agent 已经建立的语法认知失准。
pub fn pick_available_shell() -> Option<String> {
    static CACHED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    CACHED
        .get_or_init(|| {
            #[cfg(target_os = "windows")]
            let git_bash = windows_git_bash();
            #[cfg(not(target_os = "windows"))]
            let git_bash: Option<String> = None;

            let named = shell_candidates().iter().find_map(|cand| {
                let path = find_in_path(cand)?;
                // ⚠️ Windows 上的 WSL "bash.exe" 不是 git-bash —— 跳过它，
                //    否则会静默把命令扔进 Linux（opencode #8396 就是这么坏的）
                if is_wsl_launcher(&path) {
                    return None;
                }
                Some(path.display().to_string())
            });

            pick_shell_from(git_bash, named)
        })
        .clone()
}

/// 从 shell 名/路径推导「把一条命令当参数传」用的 flag。
///
/// ## 为什么从名字推导，不按平台硬编码（决策 D3）
///
/// Windows 上装了 git-bash 时，用户可能把 `LEGION_SHELL_BACKEND` 指到
/// `bash.exe` —— 那得走 `-c` 而不是 `/C`。按平台判断会错，按名字不会。
///
/// 用 `file_stem` 取主干 ⇒ `pwsh`（命令名）和
/// `C:\Program Files\PowerShell\7\pwsh.exe`（完整路径）两种都能判对。
///
/// ## 返回值
///
/// 只给 flag —— **没用的值不造**。
/// （hermes 那个版本还多返一个 `bool`，它自己的调用点也是拿 `_` 丢掉。
/// 哪天真需要再改契约，而不是先把空位占上。）
///
/// ## ⚠️ 名字认不出来时返回 `-c`
///
/// 因为「不认识」的绝大多数是我们自己设的昵称或 POSIX 家族的变体
/// （`bash` / `zsh` / `sh` / `dash` / `ksh` / `fish*`），`-c` 它们都认。
/// 宁可走对大多数，不要把陌生的东西一律当 cmd —— 那只会在 Windows 上
/// 把一个 git-bash 用户弄成硬错。
pub fn get_shell_args(shell_path: &str) -> &'static str {
    match shell_basename(shell_path).as_str() {
        "cmd" => "/C",
        "powershell" | "pwsh" => "-Command",
        _ => "-c", // bash / zsh / sh / dash / ksh / fish / git-bash …
    }
}

/// 取 shell 的**主干名字**（去掉目录和可执行后缀），小写。
///
/// ## ⚠️ 为什么不用 `Path::file_stem()`（这里踩过一次）
///
/// `Path` 的目录分隔符是**平台相关的**。在 macOS 上解析
/// `C:\\Program Files\\PowerShell\\7\\pwsh.exe` 时，`Path` 不认为 `\\` 是分隔符
/// ⇒ 整个字符串被当成一个文件名 ⇒ 主干变成 `...\\7\\pwsh` ⇒ 判成 `-c`。
///
/// 而**这正是 D3 要避免的东西**：说好了「从名字推导、不按平台硬编码」，
/// 结果底层用了平台相关的 API，等于把平台依赖偷偷装回去了。
///
/// ⇒ 两种分隔符都切，**不依赖宿主平台**。这是被测试
/// `shell_args_by_name` 里的 Windows 路径用例抓住的。
///
/// ## ⚠️ 只剥已知的可执行后缀
///
/// 不能无差别地 `rsplit_once('.')` —— 那样 `python3.11` 会被切成 `python3`。
/// 只认 `.exe` / `.cmd` / `.bat` 这三个，其余原样保留。
fn shell_basename(shell_path: &str) -> String {
    // `rsplit(['/', '\\'])` 两种分隔符都当边界
    let last = shell_path.rsplit(['/', '\\']).next().unwrap_or(shell_path);

    let stem = match last.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty() && matches!(ext.to_lowercase().as_str(), "exe" | "cmd" | "bat") =>
        {
            stem
        }
        _ => last,
    };

    stem.to_lowercase()
}

/// `shellHint` 用的**完整路径**（拿不到就返回原名）。
///
/// ## 为什么报路径而不是只报名字
///
/// 名字 `bash` 在 macOS 上同时可能是 `/bin/bash`（3.2）和
/// `/opt/homebrew/bin/bash`（5.x）—— **相差一代的能力**。
/// 路径一眼就能看出来是哪一个，而版本号得再起一个子进程去问（且每平台
/// 语法不同：`$BASH_VERSION` / `$ZSH_VERSION` / `$PSVersionTable`）。
/// ⇒ 报路径是用**一个字段**买到了两件事。
///
/// ## 已在 PATH 里带路径的就不找了
///
/// `LEGION_SHELL_BACKEND=/opt/homebrew/bin/bash` 这种值直接用；
/// `LEGION_SHELL_BACKEND=bash` 这种名字才去 PATH 里找。
pub fn resolve_shell_path(shell: &str) -> String {
    // 带路径分隔符（`/` 或 Windows 的 `\`）⇒ 已经是路径了，不再搜。
    if shell.contains('/') || shell.contains('\\') {
        return shell.to_string();
    }

    // ⚠️ Windows 上裸名 `bash` 走 PATH 会命中 System32 的 WSL 启动器 ——
    //    显式 `LEGION_SHELL_BACKEND=bash` 时先问 git-bash 探测（#1577）。
    #[cfg(target_os = "windows")]
    {
        if shell_basename(shell) == "bash" {
            if let Some(p) = windows_git_bash() {
                return p;
            }
        }
    }

    find_in_path(shell)
        .map(|p| p.display().to_string())
        // 找不到就老实返回原名 —— 不猜、不编造路径。
        .unwrap_or_else(|| shell.to_string())
}

/// 在 PATH 里找一个可执行文件，返回**绝对路径**。
///
/// ## Windows 后缀处理（#1609，2026-12-18 修）
///
/// 候选顺序见 [`candidate_names`]：名字不带后缀时**只试 `.exe` / `.cmd` / `.bat`**，
/// **不再先试原名** —— 原来 `[原名, .exe, .cmd, .bat]` 的顺序会先命中
/// 无扩展名的 sh 脚本（`C:\Program Files\nodejs\npx`），而 `is_executable`
/// 在 Windows 上只是 `is_file()` ⇒ 返回一个 CreateProcess 起不来的路径
/// （`os error 193`）。详见 [`candidate_names`]。
///
/// 不读 `PATHEXT` —— 它是个半文档化的变量，写死常用的三个更稳。
///
/// ## ⚠️ 走 PATH = 可能被执行路径劫持（CWE-426）
///
/// Docker 的 `shellpath` 包专门为此把 `cmd.exe` 固定走 `ComSpec` / `SystemRoot`
/// 而不是 PATH。我们这里**没跟**，理由两条：
///
/// 1. **已存在的前提**：PATH 本来就是用户 / 系统定的，而且本工具处处要用
///    PATH 找 `git` / `node` / `cargo` —— 把一个 shell 从 PATH 里拿掉不能降低
///    任何真实风险（能改 PATH 的人能改的东西太多了）。
/// 2. **能改的话**：`LEGION_SHELL_BACKEND` 已经支持绝对路径，那里完全可控。
///
/// ⚠️ 但这不代表可以随便挑：Windows 上 `bash.exe` 在 `System32` 里是 **WSL 启动器**，
/// 不是 git-bash —— 那个必须排除（见 [`is_wsl_launcher_path`]）。
fn find_in_path(name: &str) -> Option<std::path::PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    find_in_dirs(name, std::env::split_paths(&path_var), cfg!(windows))
}

/// [`find_in_path`] 的可测内核 —— 目录列表是参数（单测不用改全局 PATH）。
fn find_in_dirs<I>(name: &str, dirs: I, windows: bool) -> Option<std::path::PathBuf>
where
    I: IntoIterator<Item = std::path::PathBuf>,
{
    let candidates = candidate_names(name, windows);
    for dir in dirs {
        for cand in &candidates {
            let full = dir.join(cand);
            if is_executable(&full) {
                return Some(full);
            }
        }
    }
    None
}

/// 找一个名字在 Windows 上要试的文件名候选，**按尝试顺序**（#1609）。
///
/// | 输入 | `windows = true` 的候选 |
/// |---|---|
/// | `npx`（无后缀） | `npx.exe` → `npx.cmd` → `npx.bat`（**不试原名**） |
/// | `npx.cmd`（已带后缀） | `npx.cmd`（不拼 `.cmd.exe`） |
/// | 任何名字，`windows = false` | 原名一个 |
///
/// 为什么不先试原名：Windows 的 node 安装只放了 `npx`（无扩展名 sh 脚本）
/// 和 `npx.cmd`，**没有** `npx.exe`。无扩展名文件在 Windows 上不是可执行体 ——
/// CreateProcess 起它只会 `os error 193`（%1 不是有效的 Win32 应用程序）。
/// 2026-12-18 实测（`where npx` 先列无后缀那个），见 #1609。
fn candidate_names(name: &str, windows: bool) -> Vec<String> {
    if !windows {
        return vec![name.to_string()];
    }
    if std::path::Path::new(name).extension().is_some() {
        return vec![name.to_string()];
    }
    [".exe", ".cmd", ".bat"]
        .into_iter()
        .map(|ext| format!("{name}{ext}"))
        .collect()
}

/// Windows 上把配置里写的 `command` 解析成 **CreateProcess 真起得来**的路径（#1609）。
///
/// - 裸名（`npx` / `npx.cmd` / `uvx`）→ PATH 里按 `.exe` → `.cmd` → `.bat` 找绝对路径
/// - 带路径分隔符的无后缀路径（`C:\Program Files\nodejs\npx`）→ 补试 `.exe`/`.cmd`/`.bat`
/// - 已经带后缀的路径 → 原样
/// - **解析不到 → 原样返回**（交给 spawn 报原来的 `program not found`，文案不变）
///
/// 非 Windows 原样返回：unix 上裸名由 `execvp` 走 PATH，不需要这层。
///
/// ## ⚠️ 解析成 `.cmd` 之后，参数怎么走（2026-12-18 本机实测，rustc 1.99）
///
/// 直接 `Command::new("...\\npx.cmd")` —— Rust std 对批处理目标自己会加引号 / 转义
/// （BatBadBut 修复后的路径）。实测这些参数**原样到达**批处理：
/// 空格（`hello world`）、`&` `|` `<` `>` `^` `( )` `;` `,` `=` `~`、
/// 带查询串的 URL（`https://x?a=1&b=2`）、带空格的路径、字面 `%PATH%`（**不展开**）。
///
/// ⇒ **不要**自己再包一层 `cmd /c`：实测那样反而更坏 —— `%PATH%` 会被展开成
/// 整条 PATH，`&` 也会断行。
///
/// 已知两个边界（std 的批处理引号规则，不归我们改）：参数里有 `"` 会变成两个 `"`，
/// 尾部 `\`（`C:\a\`）会被多补一个。MCP 的 args 极少撞上，保持原样透传。
pub fn resolve_spawn_command(command: &str) -> std::path::PathBuf {
    let cmd = command.trim();
    if cmd.is_empty() || !cfg!(windows) {
        return std::path::PathBuf::from(command);
    }

    let looks_like_path = cmd.contains('\\') || cmd.contains('/');
    if !looks_like_path {
        return find_in_path(cmd).unwrap_or_else(|| std::path::PathBuf::from(cmd));
    }

    let as_written = std::path::PathBuf::from(cmd);
    if as_written.extension().is_some() {
        return as_written;
    }
    for ext in [".exe", ".cmd", ".bat"] {
        let cand = std::path::PathBuf::from(format!("{cmd}{ext}"));
        if is_executable(&cand) {
            return cand;
        }
    }
    as_written
}

// ============================================================================
// git-bash 探测（issue #1577，2026-12-16）
// ============================================================================
//
// ## 为什么不能只 `find_in_path("bash")`
//
// 1. Windows `CreateProcess` 的查找顺序里 **System32 排在 PATH 前** ⇒ 裸名
//    `bash` 命中的是 `C:\Windows\System32\bash.exe`（WSL 启动器），不是 git-bash。
// 2. Git for Windows 安装器默认只往 PATH 加 `Git\cmd`，那里**只有 `git.exe`、
//    没有 `bash.exe`**；PATH 顺序也不保证 `Git\bin` 在 System32 前面。
//
// ⇒ git-bash 必须**探测绝对路径**，并且排在 pwsh 之前（煊 2026-12-16 拍）。
// 探测来源（本机实测）：注册表 `HKLM\SOFTWARE\GitForWindows\InstallPath` →
// 常见安装目录 → PATH 里 git.exe 上推 → PATH 里的非 WSL bash。
//
// 判路径的几段全拆成**纯字符串内核**（同 is_wsl_launcher_path 那套）：
// Windows-only 逻辑要在 mac / Linux CI 上也能测。

/// 注册表 `reg query ... /v InstallPath` 输出里抽值（纯字符串）。
///
/// 真输出形如：
/// ```text
/// HKEY_LOCAL_MACHINE\SOFTWARE\GitForWindows
///     InstallPath    REG_SZ    C:\Program Files\Git
/// ```
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_reg_install_path(output: &str) -> Option<String> {
    for line in output.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("InstallPath") else {
            continue;
        };
        let Some(val) = rest.trim_start().strip_prefix("REG_SZ") else {
            continue;
        };
        let val = val.trim().trim_matches('"').trim_end_matches(['\\', '/']);
        if !val.is_empty() {
            return Some(val.to_string());
        }
    }
    None
}

/// 按「安装根目录 → `bin\bash.exe`」拼候选（纯字符串，`exists` 注入）。
#[cfg_attr(not(windows), allow(dead_code))]
fn git_bash_from_roots<F: Fn(&str) -> bool>(roots: &[String], exists: &F) -> Option<String> {
    for root in roots {
        let root = root.trim().trim_end_matches(['\\', '/']);
        if root.is_empty() {
            continue;
        }
        let cand = format!("{root}\\bin\\bash.exe");
        if exists(&cand) {
            return Some(cand);
        }
    }
    None
}

/// PATH 目录里有 git.exe 时，往上最多 3 层找 `<root>\bin\bash.exe`（纯字符串）。
///
/// 典型布局：PATH 里是 `Git\cmd`（只有 git.exe），bash 在 `Git\bin`；
/// 或 PATH 里是 `Git\mingw64\bin`（git.exe），同样上推回 `Git\bin`。
#[cfg_attr(not(windows), allow(dead_code))]
fn git_bash_from_path<F: Fn(&str) -> bool>(entries: &[String], exists: &F) -> Option<String> {
    for entry in entries {
        let dir = entry.trim().trim_end_matches(['\\', '/']);
        if dir.is_empty() {
            continue;
        }
        let has_git = exists(&format!("{dir}\\git.exe")) || exists(&format!("{dir}\\git.cmd"));
        if !has_git {
            continue;
        }
        let mut cur = dir.rsplit_once('\\').map(|(parent, _)| parent.to_string());
        for _ in 0..3 {
            let Some(parent) = cur else { break };
            if parent.is_empty() {
                break;
            }
            let cand = format!("{parent}\\bin\\bash.exe");
            if exists(&cand) {
                return Some(cand);
            }
            cur = parent.rsplit_once('\\').map(|(p, _)| p.to_string());
        }
    }
    None
}

/// 注册表里查 Git for Windows 的安装根目录（`reg query`，不引新依赖）。
#[cfg(windows)]
fn reg_git_install_path(hive: &str) -> Option<String> {
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};

    /// 不要弹一个控制台窗口（GUI 进程里起 `reg.exe` 会闪一下）。
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let key = format!("{hive}\\SOFTWARE\\GitForWindows");
    let out = Command::new("reg")
        .args(["query", &key, "/v", "InstallPath"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_reg_install_path(&String::from_utf8_lossy(&out.stdout))
}

/// 探测本机的 git-bash，返回**绝对路径**（`...\Git\bin\bash.exe`）。
///
/// 顺序：注册表 → 常见安装目录 → PATH 的 git.exe 上推 → PATH 里的非 WSL bash。
/// 缓存到进程生命周期（注册表查询要起一次 `reg` 子进程）。
#[cfg(windows)]
fn windows_git_bash() -> Option<String> {
    static CACHED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    CACHED.get_or_init(probe_windows_git_bash).clone()
}

#[cfg(windows)]
fn probe_windows_git_bash() -> Option<String> {
    use std::path::Path;

    let file_exists = |p: &str| Path::new(p).is_file();
    let not_wsl = |p: &str| !is_wsl_launcher(Path::new(p));

    // 1) 注册表（装机默认是 per-machine HKLM；HKCU 没实测过，查了不亏）
    let mut roots: Vec<String> = Vec::new();
    for hive in ["HKLM", "HKCU"] {
        if let Some(p) = reg_git_install_path(hive) {
            roots.push(p);
        }
    }

    // 2) 常见安装目录
    let env_dir = |var: &str| std::env::var_os(var).map(|v| v.to_string_lossy().into_owned());
    if let Some(base) = env_dir("ProgramFiles") {
        roots.push(format!("{base}\\Git"));
    }
    if let Some(base) = env_dir("ProgramFiles(x86)") {
        roots.push(format!("{base}\\Git"));
    }
    if let Some(base) = env_dir("LOCALAPPDATA") {
        roots.push(format!("{base}\\Programs\\Git"));
    }
    if let Some(p) = git_bash_from_roots(&roots, &file_exists) {
        if not_wsl(&p) {
            return Some(p);
        }
    }

    // 3) PATH 里 git.exe 上推
    let path_entries: Vec<String> = std::env::var_os("PATH")
        .map(|v| {
            std::env::split_paths(&v)
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    if let Some(p) = git_bash_from_path(&path_entries, &file_exists) {
        if not_wsl(&p) {
            return Some(p);
        }
    }

    // 4) PATH 里现成的 bash（非 WSL 才收，如 MSYS2 / 手工加进 PATH 的 Git\bin）
    let p = find_in_path("bash")?;
    if is_wsl_launcher(&p) {
        return None;
    }
    Some(p.display().to_string())
}

/// 这个路径是不是 **WSL 启动器**（`%SystemRoot%\System32\bash.exe`）。
///
/// ## 为什么这是个必须拦的东西
///
/// 装了 WSL 的 Windows 上，`bash` 在 PATH 里解析到 `C:\Windows\System32\bash.exe`
/// —— 那不是 git-bash，是个 **WSL 入口**。它会把命令扔进 Linux 命名空间：
///
/// - Windows 的环境变量（PATH / PYTHONPATH / 自定义的）**全部丢失**
/// - 路径全对不上（`C:\Users\...` 在 Linux 里不存在）
/// - 依赖 Windows 工具的命令全失败
/// - ⭐ **退出码可能是 0，不报错**
///
/// 实证（不是理论）：
/// - opencode #8396：优先 `$SHELL` 导致用 WSL bash，**Windows 环境变量全丢**
/// - MinimalCode / lingagent / penguin-harness 都明确写了「跳过 System32 的 bash」
/// - pi 专门写了 `isLegacyWslBashPath()` + 一组测试
///
/// ⇒ 宁可退到 `cmd`，也不能用 WSL 假 bash。
fn is_wsl_launcher(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        is_wsl_launcher_path(
            &path.display().to_string(),
            std::env::var("SystemRoot").ok().as_deref(),
        )
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// [`is_wsl_launcher`] 的**纯函数内核**（纯字符串 —— 所以能跨平台测）。
///
/// ## ⚠️ 为什么不能用 `Path`
///
/// 同一个坑踩第二次：`Path` 的分隔符是平台相关的。在 macOS 上解析
/// `C:\Windows\System32\bash.exe` 时，`Path` 不认 `\` 是分隔符
/// ⇒ 整个字符串被当成一个文件名 ⇒ 判定永远 false。
/// 而这又是 Windows-only 的逻辑，本地跑不到，到了 CI（Linux）也跑不到 ——
/// **只能在字符串层面判，然后拿假值在 mac/Linux 上测**。
///
/// ## 判定规则（对齐 pi 的 `isLegacyWslBashPath`）
///
/// 1. 文件名必须是 `bash.exe`（或不带后缀的 `bash`）
/// 2. 已知 `SystemRoot` ⇒ 只认**那个 root 下**的 `System32` / `Sysnative`
/// 3. 未知 `SystemRoot` ⇒ 看父目录名是不是 `System32` / `Sysnative`
///
/// ⚠️ 第 2 条的「只认那个 root」很重要：`C:\Windows\System32\bash.exe`
/// 在 `SystemRoot=D:\WinNT` 的机器上**不该**被当成 WSL —— 那是个真的
/// 我们认不出来的东西，不该靠猜把它排掉。
///
/// ## ⚠️ 非 Windows 上这个函数「没被用到」是故意的
///
/// 调用方 [`is_wsl_launcher`] 在非 Windows 上直接 `false`，碰不到它。
/// 但它**必须编译**、必须能被 `cargo test` 调到 —— 否则这段 Windows-only
/// 逻辑要一直到真 Windows 机上才会发现写错了。
///
/// CI 跑 `cargo clippy -- -D warnings`，所以这里精准 `allow`。
#[cfg_attr(not(windows), allow(dead_code))]
fn is_wsl_launcher_path(path: &str, system_root: Option<&str>) -> bool {
    fn norm(p: &str) -> String {
        p.replace('/', "\\").to_lowercase()
    }

    let full = norm(path);
    let Some((dir, file)) = full.rsplit_once('\\') else {
        return false;
    };
    if file != "bash.exe" && file != "bash" {
        return false;
    }

    if let Some(root) = system_root {
        if root.is_empty() {
            // 空串等同未知 —— 落到下面的形状判定
        } else {
            let root = norm(root);
            let root = root.trim_end_matches('\\');
            return ["system32", "sysnative"].iter().any(|sub| {
                let want = format!("{root}\\{sub}\\{file}");
                full == want
            });
        }
    }

    // SystemRoot 未知：只看父目录名
    let parent = dir.rsplit('\\').next().unwrap_or("");
    parent == "system32" || parent == "sysnative"
}

/// 这个文件是不是可执行（unix 看执行位；其他平台只看存在 + 是文件）。
#[cfg(unix)]
fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    path.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &std::path::Path) -> bool {
    path.is_file()
}

/// 给 agent 看的一句话：**我到底用的哪个 shell**。
///
/// ## 为什么常驻返回（不是只在失败时提醒）
///
/// agent 在**写**命令之前就该知道该用哪种语法 / 路径写法，而不是踩了再改。
/// 这就是 `#391` 与 `#385` 的区别：#385 修的是「踩了」，#391 修的是「不用踩」。
///
/// ## ⚠️ 必须和实际执行用**同一个解析**
///
/// 提示和执行不一致，比没提示更糟 —— 那会让 agent 建立错误认知。
/// 所以 [`effective_shell`] / [`resolve_shell_path`] 只在这里被调用，
/// 执行点（`legion-ides` 的 bash 工具）也调同一对函数。
pub fn shell_hint() -> String {
    let shell = effective_shell();
    let path = resolve_shell_path(&shell);

    // 名字和路径相同（已经给了路径 / 没找到）就别重复。
    if path == shell {
        shell
    } else {
        format!("{shell} ({path})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 已知的 `std::env::consts::OS` 取值（我们实际会遇到的）。
    const KNOWN_OSES: [&str; 3] = ["windows", "macos", "linux"];

    #[test]
    fn os_name_is_non_empty_and_known() {
        let info = os_info();
        assert!(!info.os_name.is_empty(), "osName 不该是空串");
        assert!(
            KNOWN_OSES.contains(&info.os_name.as_str()),
            "osName 不在已知集合里：{}（若是新平台，补进 KNOWN_OSES）",
            info.os_name
        );
    }

    #[test]
    fn arch_is_non_empty() {
        let info = os_info();
        assert!(!info.arch.is_empty(), "arch 不该是空串");
    }

    /// ⭐ **钉住序列化形状** —— 这是跨到前端的那一层。
    ///
    /// `rename_all` 忘了写 ⇒ 前端 `osName` 是 `undefined`，
    /// 而 TS 类型检查**看不出来**（契约是手写的）。
    /// 所以必须在 Rust 侧断言真实的 JSON 键名。
    #[test]
    fn serializes_to_camel_case() {
        let json = serde_json::to_value(os_info()).expect("OsInfo 必须能序列化");
        let obj = json.as_object().expect("应该序列化成对象");

        assert!(
            obj.contains_key("osName"),
            "缺 osName 键 —— 是不是漏了 #[serde(rename_all = \"camelCase\")]？实际：{obj:?}"
        );
        assert!(obj.contains_key("arch"), "缺 arch 键。实际：{obj:?}");
        assert!(
            !obj.contains_key("os_name"),
            "出现了 snake_case 的 os_name —— rename_all 没生效。实际：{obj:?}"
        );
    }

    /// 两次调用结果一致（纯函数，没有隐藏状态）。
    #[test]
    fn is_deterministic() {
        assert_eq!(os_info(), os_info());
    }

    // ---- 绝对路径示例前缀（issue #681 的回归）----

    /// ⭐ **三个分支全部在本机验** —— 这就是把纯内核拆出来的全部理由。
    ///
    /// macOS 那支写在 Windows 机上也能跑，不用等真机。
    #[test]
    fn abs_path_prefix_per_os() {
        assert_eq!(abs_path_example_prefix_for("windows"), "C:/Users/x");
        assert_eq!(abs_path_example_prefix_for("macos"), "/Users/x");
        assert_eq!(abs_path_example_prefix_for("linux"), "/home/x");
    }

    /// 未知平台不能给盘符路径 —— 理由见函数头（猜错方向的代价不对等）。
    #[test]
    fn abs_path_prefix_unknown_os_falls_back_to_posix() {
        let p = abs_path_example_prefix_for("freebsd");
        assert!(p.starts_with('/'), "未知平台应该落到 POSIX 形状，实际：{p}");
    }

    /// ⚠️ **必红的反向断言**：前缀必须能被「绝对路径」的消费方认出来。
    ///
    /// 两边不能各写一份判断 —— 前端 `needsAssetScheme` 认两种：
    /// 盘符（`^[a-zA-Z]:[\\/]`）或 `/` 开头。这里断言的就是那两条。
    #[test]
    fn abs_path_prefix_is_recognizable_as_absolute() {
        for os in KNOWN_OSES {
            let p = abs_path_example_prefix_for(os);
            let drive = p.len() >= 3
                && p.as_bytes()[0].is_ascii_alphabetic()
                && p.as_bytes()[1] == b':'
                && (p.as_bytes()[2] == b'/' || p.as_bytes()[2] == b'\\');
            assert!(
                p.starts_with('/') || drive,
                "{os} 的前缀 `${p}` 看起来不是绝对路径 —— 到前端会被当成相对路径/无 scheme，静默失效"
            );
        }
    }

    /// 本机那支和 `os_info()` 同源（两边都用 `std::env::consts::OS`）。
    #[test]
    fn abs_path_prefix_matches_current_os() {
        assert_eq!(
            abs_path_example_prefix(),
            abs_path_example_prefix_for(&os_info().os_name)
        );
    }

    // ---- shell（issue #391）----

    #[test]
    fn shell_is_non_empty() {
        assert!(!shell().is_empty(), "默认 shell 名不该是空串");
    }

    /// ⭐ **钉住平台默认值** —— 这是两个决策（D1 / 切换点）。
    ///
    /// 改它就等于改了「agent 写的命令该是什么语法」，应该有人看一眼。
    /// ⚠️ 2026-12-16（#1577）后 `shell()` 只是「探测全失败时的兜底名」：
    /// Windows 首选是 git-bash（走 `pick_available_shell` 的绝对路径探测），
    /// 所以这里仍断言 pwsh —— 它不能被换成裸名 `bash`（那会命 WSL）。
    #[test]
    fn platform_default_shell() {
        #[cfg(target_os = "windows")]
        assert_eq!(
            shell(),
            "pwsh",
            "Windows 兜底名是 pwsh（决策 D1 的历史值；首选 git-bash 不在 shell() 里）"
        );
        #[cfg(not(target_os = "windows"))]
        assert_eq!(
            shell(),
            "bash",
            "非 Windows 默认用 bash（Linux/macOS 都有）"
        );
    }

    /// 从名字推导参数 = 决策 D3（不按平台硬编码）。
    #[test]
    fn shell_args_by_name() {
        // cmd / cmd.exe → /C
        assert_eq!(get_shell_args("cmd"), "/C");
        assert_eq!(get_shell_args("cmd.exe"), "/C");
        // PowerShell 家族 → -Command
        assert_eq!(get_shell_args("pwsh"), "-Command");
        assert_eq!(get_shell_args("pwsh.exe"), "-Command");
        assert_eq!(get_shell_args("powershell"), "-Command");
        assert_eq!(get_shell_args("powershell.exe"), "-Command");
        // ⭐ 完整路径也要判对（file_stem）
        assert_eq!(
            get_shell_args("C:\\Program Files\\PowerShell\\7\\pwsh.exe"),
            "-Command"
        );
        // POSIX 家族 → -c
        for s in [
            "bash",
            "bash.exe",
            "/bin/bash",
            "/opt/homebrew/bin/bash",
            "zsh",
            "sh",
            "dash",
            "ksh",
        ] {
            assert_eq!(get_shell_args(s), "-c", "{s} 应该走 -c");
        }
        // ⭐ Windows 上配了 git-bash：按**平台**硬编码会错成 /C，按**名字**才对
        assert_eq!(
            get_shell_args("C:\\Program Files\\Git\\bin\\bash.exe"),
            "-c"
        );
    }

    /// 名字大小写不敏感（`PWSH.EXE` 也得认）。
    #[test]
    fn shell_args_case_insensitive() {
        assert_eq!(get_shell_args("PWSH.EXE"), "-Command");
        assert_eq!(get_shell_args("Cmd.EXE"), "/C");
    }

    /// 不认识的走 `-c`（安全兜底，不是硬错）。
    #[test]
    fn shell_args_unknown_falls_back_to_dash_c() {
        assert_eq!(get_shell_args("some-weird-shell"), "-c");
        assert_eq!(get_shell_args(""), "-c");
    }

    /// env 覆盖的判定（纯函数内核，不动真实 env）。
    #[test]
    fn effective_shell_priority() {
        // 1️⃣ env 设了 → 用它（最高优先级，连探测结果也不好使）
        assert_eq!(
            effective_shell_from(Some("zsh".into()), Some("bash")),
            "zsh"
        );
        // 两边空白要剥
        assert_eq!(
            effective_shell_from(Some("  /bin/zsh  ".into()), None),
            "/bin/zsh"
        );

        // 2️⃣ 没设 env → 用探测到的
        assert_eq!(effective_shell_from(None, Some("zsh")), "zsh");

        // ⚠️ 空白串当「没设」—— 否则会去 spawn 一个叫 "  " 的进程，且挡住探测
        assert_eq!(effective_shell_from(Some("   ".into()), Some("zsh")), "zsh");
        assert_eq!(effective_shell_from(Some(String::new()), None), shell());

        // 3️⃣ env 没设 + 探测也没结果 → 平台默认
        assert_eq!(effective_shell_from(None, None), shell());
    }

    /// 候选链必须非空，且**第一项就是平台默认** ——
    /// 否则「没装首选」的机器会拿到一个让人意外的 shell。
    ///
    /// ⚠️ Windows 上这张表只剩名字候选（`pwsh → powershell → cmd`）；
    /// git-bash 排在它们**前面**，但它是探测出来的绝对路径，不在这张表里
    /// （见 `windows_shell_order_pins_git_bash_first`）。
    #[test]
    fn candidates_start_with_platform_default() {
        let c = shell_candidates();
        assert!(!c.is_empty(), "候选链不能为空");
        assert_eq!(c[0], shell(), "候选链第一项应该就是平台默认");
    }

    /// ⭐ Windows 完整优先级：git-bash（探测）→ pwsh → powershell → cmd（#1577）。
    ///
    /// 煊 2026-12-16 拍；偷改顺序（比如把 pwsh 拉回第一）会直接红。
    #[test]
    fn windows_shell_order_pins_git_bash_first() {
        assert_eq!(
            WINDOWS_SHELL_ORDER,
            &["git-bash", "pwsh", "powershell", "cmd"],
            "Windows shell 优先级被改了 —— 12-16 的决定是 git-bash 优先"
        );
        #[cfg(target_os = "windows")]
        assert_eq!(
            shell_candidates(),
            &["pwsh", "powershell", "cmd"],
            "git-bash 不在名字候选表里（它走绝对路径探测），名字表从 pwsh 开始"
        );
    }

    /// 探测到的 git-bash **永远先于**名字候选。
    #[test]
    fn git_bash_wins_over_named_candidates() {
        let g = "C:\\Program Files\\Git\\bin\\bash.exe".to_string();
        let named = "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe".to_string();
        assert_eq!(
            pick_shell_from(Some(g.clone()), Some(named.clone())),
            Some(g),
            "git-bash 探测到了就该用它，不该被名字候选抢走"
        );
        assert_eq!(pick_shell_from(None, Some(named.clone())), Some(named));
        assert_eq!(pick_shell_from(None, None), None);
    }

    // ---- git-bash 探测（⭐ 全是跨平台的纯字符串测试，#1577）----

    /// 注册表 `reg query` 输出解析：带空格的值、尾部反斜杠、查不到。
    #[test]
    fn reg_install_path_parsing() {
        let real = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\GitForWindows\r\n    InstallPath    REG_SZ    C:\\Program Files\\Git\r\n\r\n";
        assert_eq!(
            parse_reg_install_path(real),
            Some("C:\\Program Files\\Git".to_string())
        );
        assert_eq!(
            parse_reg_install_path("    InstallPath    REG_SZ    C:\\Tools\\Git for Win\\"),
            Some("C:\\Tools\\Git for Win".to_string()),
            "尾部反斜杠要去掉，否则拼出 `Git\\\\bin\\bash.exe`"
        );
        // 查不到 / 是别的值 —— 不能把别的值当安装路径
        assert_eq!(
            parse_reg_install_path("错误: 系统找不到指定的注册表项或值。"),
            None
        );
        assert_eq!(
            parse_reg_install_path("    CurrentVersion    REG_SZ    2.42.0.2"),
            None
        );
    }

    /// 安装根目录 → `bin\bash.exe`，取第一个真存在的。
    #[test]
    fn git_bash_from_roots_checks_bin_bash_exe() {
        let roots = vec![
            "C:\\Program Files\\Git".to_string(),
            "D:\\Tools\\Git".to_string(),
        ];
        let exists = |p: &str| p == "D:\\Tools\\Git\\bin\\bash.exe";
        assert_eq!(
            git_bash_from_roots(&roots, &exists),
            Some("D:\\Tools\\Git\\bin\\bash.exe".to_string())
        );
        assert_eq!(
            git_bash_from_roots(&roots, &|_: &str| false),
            None,
            "一个都没有就该 None —— 不猜路径"
        );
    }

    /// PATH 里只有 `Git\cmd\git.exe`（安装器默认）时，上推找到 `Git\bin\bash.exe`。
    #[test]
    fn git_bash_from_path_climbs_to_git_root() {
        let entries = vec![
            "C:\\Windows\\System32".to_string(),
            "C:\\Program Files\\Git\\cmd".to_string(),
        ];
        let exists = |p: &str| {
            p == "C:\\Program Files\\Git\\cmd\\git.exe"
                || p == "C:\\Program Files\\Git\\bin\\bash.exe"
        };
        assert_eq!(
            git_bash_from_path(&entries, &exists),
            Some("C:\\Program Files\\Git\\bin\\bash.exe".to_string())
        );
        // 没有 git.exe 的目录不参与（不能让 System32 的 bash 混进来）
        let only_wsl = |p: &str| p == "C:\\Windows\\System32\\bin\\bash.exe";
        assert_eq!(git_bash_from_path(&entries, &only_wsl), None);
    }

    /// 本机自动选出来的 shell **永远不能是 WSL 启动器**（#1577 的硬不变量）。
    ///
    /// 不假设本机装了 git-bash（CI 那台机器未必有）—— 只押不变量：
    /// 选出来的路径如果叫 bash，它不能是 `System32\bash.exe`。
    #[test]
    fn picked_shell_is_never_a_wsl_launcher() {
        if let Some(p) = pick_available_shell() {
            assert!(
                !is_wsl_launcher(std::path::Path::new(&p)),
                "pick_available_shell() 选出了 WSL 启动器：{p} —— 裸名 bash 的坑又回来了"
            );
        }
    }

    /// 模拟「没装 git-bash」：名字候选按 pwsh → powershell → cmd 挨个解析，
    /// 能拿到一个真的绝对路径（本机没装 pwsh，就应落到 powershell）。
    #[cfg(target_os = "windows")]
    #[test]
    fn named_fallback_without_git_bash_resolves_an_absolute_path() {
        let named = shell_candidates().iter().find_map(|cand| {
            let path = find_in_path(cand)?;
            if is_wsl_launcher(&path) {
                return None;
            }
            Some(path.display().to_string())
        });
        let picked = pick_shell_from(None, named).expect("Windows 上至少有 powershell / cmd");
        assert!(
            picked.contains('\\') || picked.contains('/'),
            "fallback 也必须返回绝对路径，实际：{picked}"
        );
        assert!(
            !is_wsl_launcher(std::path::Path::new(&picked)),
            "fallback 选出了 WSL：{picked}"
        );
        assert!(
            matches!(get_shell_args(&picked), "-Command" | "/C"),
            "fallback 应该落到 pwsh/powershell/cmd，实际：{picked}"
        );
    }

    // ---- WSL 启动器识别（⭐ 全是跨平台的字符串测试）----
    //
    // 这段逻辑是 Windows-only 的，但**必须在 mac / Linux 上能测** ——
    // 否则一直到真 Windows 才会发现问题。所以内核是纯字符串。

    /// ⭐ 核心用例：**已知 SystemRoot 时，只认它下面那两个目录**。
    ///
    /// 这组数据抄自 pi 的 `isLegacyWslBashPath` 测试（那些都是它踩过的真实形状）。
    #[test]
    fn wsl_launcher_detection() {
        // (SystemRoot, 路径, 是不是 WSL)
        let cases: &[(Option<&str>, &str, bool)] = &[
            // ✅ System32 / Sysnative 下 = WSL 启动器
            (Some("D:\\WinNT\\"), "d:/WINNT/System32/BASH.EXE", true),
            (Some("D:\\WinNT"), "D:\\WinNT\\Sysnative\\bash.exe", true),
            (None, "E:\\Windows\\System32\\bash.exe", true),
            (Some("C:\\Windows"), "C:\\Windows\\System32\\bash.exe", true),
            // ✅ 真的 git-bash 不是 WSL
            (Some("D:\\WinNT"), "D:\\Git\\bin\\bash.exe", false),
            // ⭐ 路径不在当前 SystemRoot 下 → **不当 WSL**（不靠猜）
            (Some("D:\\WinNT"), "E:\\Windows\\System32\\bash.exe", false),
            // ⭐ SystemRoot 是个相对名 → 拼不出绝对路径 → 不当 WSL
            (Some("WinNT"), "C:\\Windows\\System32\\bash.exe", false),
            // 其他 shell 永远不被当成 WSL
            (
                Some("C:\\Windows"),
                "C:\\Windows\\System32\\pwsh.exe",
                false,
            ),
            // 相对路径 / 裸名字
            (None, "bash", false),
            (None, "System32\\bash.exe", true),
        ];

        for (root, path, want) in cases {
            assert_eq!(
                is_wsl_launcher_path(path, *root),
                *want,
                "is_wsl_launcher_path({path:?}, root={root:?}) 应该 = {want}"
            );
        }
    }

    /// 空串 SystemRoot 等同未知（走形状判定）—— 不能当成「空目录」拼出 `\system32\bash.exe`。
    #[test]
    fn wsl_empty_system_root_falls_back_to_shape() {
        assert!(
            is_wsl_launcher_path("C:\\Windows\\System32\\bash.exe", Some("")),
            "空 SystemRoot 应该走形状判定，不改判成非 WSL"
        );
    }

    /// 已经是路径的不再去 PATH 里找（原样返回）。
    #[test]
    fn resolve_keeps_existing_path() {
        let p = if cfg!(windows) {
            "C:\\Windows\\system32\\cmd.exe"
        } else {
            "/bin/bash"
        };
        assert_eq!(resolve_shell_path(p), p);
    }

    /// 找不到时**原样返回名字**，不编造路径。
    #[test]
    fn resolve_unknown_returns_name() {
        let ghost = "definitely-not-a-real-shell-xyzzy";
        assert_eq!(resolve_shell_path(ghost), ghost);
    }

    /// `shellHint` 非空，且**包含真实 shell 名** ——
    /// 它是 agent 判断该写哪种语法的唯一依据，不能是空串。
    #[test]
    fn shell_hint_mentions_shell() {
        let hint = shell_hint();
        assert!(!hint.is_empty(), "shellHint 不能为空");
        let effective = effective_shell();
        assert!(
            hint.contains(&effective),
            "shellHint [{hint}] 里没有生效 shell [{effective}]"
        );
    }

    // ---- #1609：Windows 上 PATH 解析 / spawn 前解析（无扩展名 sh 脚本不是可执行体）----

    /// Windows 候选顺序：裸名**不先试原名**（会命中无扩展名的 sh 脚本）；
    /// 已带后缀的只试原样；非 Windows 行为不变。
    #[test]
    fn candidate_names_windows_skips_extensionless() {
        assert_eq!(
            candidate_names("npx", true),
            vec!["npx.exe", "npx.cmd", "npx.bat"],
            "Windows 上裸名必须按 .exe → .cmd → .bat 试，不能先试无扩展名那个"
        );
        assert_eq!(
            candidate_names("npx.cmd", true),
            vec!["npx.cmd"],
            "已经带后缀的名字只试原样，不拼 .cmd.exe"
        );
        assert_eq!(candidate_names("npx", false), vec!["npx"]);
    }

    /// #1609 的现场：目录里同时有 `npx`（无扩展名脚本）和 `npx.cmd` ⇒ 必须命中 `.cmd`。
    #[cfg(windows)]
    #[test]
    fn find_in_dirs_prefers_cmd_over_extensionless_shim() {
        let dir = tempfile::tempdir().expect("建临时目录");
        std::fs::write(dir.path().join("npx"), "#!/bin/sh\n").unwrap();
        std::fs::write(dir.path().join("npx.cmd"), "@echo off\r\n").unwrap();
        let got =
            find_in_dirs("npx", [dir.path().to_path_buf()], true).expect("有 npx.cmd 就该找得到");
        assert_eq!(
            got.file_name().unwrap(),
            "npx.cmd",
            "命中了无扩展名脚本就是 #1609 又回来了：{}",
            got.display()
        );
        assert_eq!(
            got.parent().unwrap(),
            dir.path(),
            "应该是绝对路径（目录来自 PATH）"
        );

        // `.exe` 比 `.cmd` 优先
        std::fs::write(dir.path().join("npx.exe"), "MZ").unwrap();
        let got = find_in_dirs("npx", [dir.path().to_path_buf()], true).unwrap();
        assert_eq!(got.file_name().unwrap(), "npx.exe");

        // 负对照：目录里**只有**无扩展名脚本 ⇒ 返回 None（不能递一个 CreateProcess 起不来的路径）
        let only_shim = tempfile::tempdir().expect("建临时目录");
        std::fs::write(only_shim.path().join("npx"), "#!/bin/sh\n").unwrap();
        assert!(
            find_in_dirs("npx", [only_shim.path().to_path_buf()], true).is_none(),
            "只有无扩展名脚本时应该找不到，而不是把它交出去"
        );
    }

    /// `resolve_spawn_command`：带路径但无后缀的也补试后缀；已带后缀 / 不存在的原样返回。
    #[cfg(windows)]
    #[test]
    fn resolve_spawn_command_appends_ext_and_keeps_unknown() {
        let dir = tempfile::tempdir().expect("建临时目录");
        let bare_path = dir.path().join("npx");
        std::fs::write(dir.path().join("npx.cmd"), "@echo off\r\n").unwrap();
        let got = resolve_spawn_command(&bare_path.display().to_string());
        assert_eq!(got.extension().and_then(|e| e.to_str()), Some("cmd"));

        let suffixed = r"C:\Windows\System32\cmd.exe";
        assert_eq!(
            resolve_spawn_command(suffixed),
            std::path::PathBuf::from(suffixed)
        );

        let ghost = "definitely-not-a-real-command-xyzzy";
        assert_eq!(
            resolve_spawn_command(ghost),
            std::path::PathBuf::from(ghost)
        );
    }

    /// 裸名走 PATH：`cmd` 在 Windows 上必然解析到 `cmd.exe`（且是不带后缀跳过的那个）。
    #[cfg(windows)]
    #[test]
    fn resolve_spawn_command_bare_name_hits_exe() {
        let got = resolve_spawn_command("cmd");
        assert!(
            got.is_absolute() && got.to_string_lossy().to_lowercase().ends_with("cmd.exe"),
            "裸名 cmd 应该解到绝对路径的 cmd.exe，实际：{}",
            got.display()
        );
    }

    /// 非 Windows：原样返回（unix 裸名由 execvp 走 PATH，不吃这一层）。
    #[cfg(not(windows))]
    #[test]
    fn resolve_spawn_command_is_noop_outside_windows() {
        assert_eq!(
            resolve_spawn_command("npx"),
            std::path::PathBuf::from("npx")
        );
        assert_eq!(
            resolve_spawn_command("/usr/bin/env"),
            std::path::PathBuf::from("/usr/bin/env")
        );
    }
}
