//! `read` / `write` / `bash` 三个工具的行为测试。
//!
//! 每条测试都对应一个**会真的坑到 agent** 的行为，不是凑覆盖率。
//!
//! ⚠️ 这些测试**自己造夹具**（`tempfile`），不依赖仓库外的文件。

use ides_core::tool::Tool;
use legion_ides::fs_tools::{scoped_tools, BashTool, EditTool, FsScope, ReadTool, WriteTool};

/// 等一条后台命令「输出真搬完」的上限（毫秒）。
///
/// ## 为什么是二十秒，而不是五秒（#1271）
///
/// 这个 target 有 100+ 条测试、大量起真实子进程，`cargo test` 默认多线程并行。
/// Windows 上进程启动要过 Defender 实时扫描 —— `echo done` 在并行负载下
/// 5 秒内可能连一个字都没搬过来（实测三条无关分支全红在这里）。
///
/// 正常情况这里是毫秒级返回，二十秒只是天花板，不拖慢快路径。
/// 一开始写成 5 秒是因为在 macOS 上从未见过接近的数字 —— 那是**只在一个平台量过**。
const OUTPUT_WAIT_MS: u64 = 20_000;

/// 造一个临时「家」+ 三个绑了它的工具。
fn setup() -> (tempfile::TempDir, FsScope) {
    let dir = tempfile::tempdir().expect("建临时目录");
    let scope = FsScope::new(dir.path());
    (dir, scope)
}

async fn call<T: Tool>(tool: &T, args: serde_json::Value) -> serde_json::Value {
    let out = tool.call(&args.to_string()).await.expect("call 不该 Err");
    serde_json::from_str(&out).unwrap_or_else(|_| serde_json::json!({ "raw": out }))
}

// ══════════════════════════════════════════════════════════════
//  命令的方言适配（issue #491）
// ══════════════════════════════════════════════════════════════
//
// ## 为什么需要这一节
//
// 下面的测试测的是 bash 工具的**管道**（cwd 绑定 / 信封形状 / 截断 /
// 进程组回收 / 固定开销），**不是 shell 语法**。但命令必须由**产品实际
// 用的那个 shell** 来跑。
//
// `a3dd78b`（#391）之后 Windows 上产品探测到的是 **pwsh**，而命令字面量
// 还全是 bash 写法 ⇒ 7 条测试在 Windows 上全红，而 CI 全是 ubuntu 所以
// 永远绿（issue #491）。
//
// ## ⚠️ 判方言**不能用 `cfg!(windows)`**
//
// 那是「假设 Windows = pwsh」。而产品是**探测**出来的
// （`pick_available_shell()`，`LEGION_SHELL_BACKEND` 还能覆盖）。
// 测里写 `cfg!(windows)` = 给测试开**第二个事实源**，产品换候选链
// （比如以后 Windows 改成 Git Bash 优先）它会再红一次。
//
// ⭐ 这里用 `get_shell_args()` 判家族 —— 那正是产品决定「怎么调这个
// shell」的**同一个函数**。产品怎么调，测试就怎么写命令。
//
// ## ⭐ 怎么在本地把 PowerShell 分支真跑一遍（mac/Linux 也能做）
//
// 「Windows 上没机器验」不是借口 —— 产品选哪个 shell 是 `LEGION_SHELL_BACKEND`
// 说了算，装一份**便携版** pwsh（不用装系统，解压即用）：
//
// ```sh
// # 下载解压到 /tmp（不进系统）
// curl -sL -o /tmp/pwsh.tar.gz \
//   https://github.com/PowerShell/PowerShell/releases/download/v7.4.6/powershell-7.4.6-osx-x64.tar.gz
// mkdir -p /tmp/pwsh && tar xzf /tmp/pwsh.tar.gz -C /tmp/pwsh && chmod +x /tmp/pwsh/pwsh
//
// # 让产品以为自己在 PowerShell 上（配置链优先级最高）
// LEGION_SHELL_BACKEND=/tmp/pwsh/pwsh \
//   cargo test -p legion-ides --test fs_tools
// ```
//
// ⭐ 这套跑过之后，本文件 **66 条在 bash 和 pwsh 两种模式下全绿**。
// ⚠️ 那是 2026-11-18 的数字；#1347 之后 Windows 上**少两条**（
//    `bash_does_not_wait_for_background_daemon` / `bash_simple_background_was_always_fine`
//    改成 `#[cfg(unix)]` —— 它们守的「子 shell 继承 stdout 管道」在 Windows 上没有对应物，
//    而且换到 PowerShell 上夹具是 ParserError，连跑都跑不起来）。
// 它盖不到的东西只有：Job Object / `tasklist` / Windows 路径写法 ——
// 那几样才真需要 Windows 机器。

/// shell 家族的三个可区分类型。
///
/// ⭐ 与 [`legion_core::platform::get_shell_args`] 一一对应 ——
/// 不自己再维护一套「哪些名字算 bash」的列表。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ShellFamily {
    /// bash / zsh / sh / dash / ksh —— flag 是 `-c`
    Posix,
    /// pwsh / powershell —— flag 是 `-Command`
    PowerShell,
    /// cmd.exe —— flag 是 `/C`
    Cmd,
}

/// 产品实际会用哪个 shell 家族。
fn shell_family() -> ShellFamily {
    let effective = legion_core::platform::effective_shell();
    match legion_core::platform::get_shell_args(&effective) {
        "-c" => ShellFamily::Posix,
        "-Command" => ShellFamily::PowerShell,
        "/C" => ShellFamily::Cmd,
        other => panic!(
            "未知的 shell flag `{other}`（effective_shell = `{effective}`）—— \
             `get_shell_args` 加了新的 flag，`shell_family()` 要跟着加"
        ),
    }
}

/// 「把当前路径打印到 stdout」—— cwd 绑定测试用。
fn cmd_print_cwd() -> &'static str {
    match shell_family() {
        // ⚠️ Windows + Git Bash（#1577 之后 Windows 的首选）：`pwd` 打的是
        //    MSYS 形式（`/c/...`、`/tmp/...`），而 agent 的家是 Windows 原生路径
        //    （`C:\...`）—— 两边直接比会假红。`-W` 是 Git Bash 扩展，给原生形式。
        ShellFamily::Posix if cfg!(windows) => "pwd -W",
        ShellFamily::Posix => "pwd",
        // ⚠️ 不用 `$PWD` —— 它是 PowerShell 的自动变量，但打印出来可能带引号
        //    / 被格式化；`(Get-Location).Path` 是明确的字符串。
        ShellFamily::PowerShell => "(Get-Location).Path",
        ShellFamily::Cmd => "cd",
    }
}

/// 「把整个 PATH 打印成一行」—— PATH 测试用。
fn cmd_print_path() -> &'static str {
    match shell_family() {
        ShellFamily::Posix => r#"printf '%s' "$PATH""#,
        // ⚠️ `$env:PATH` 不是 `$PATH` —— 这正是 issue #491 里第 4 条的内容
        //    （`$PATH` 在 pwsh 里未定义 ⇒ 输出空串）。
        ShellFamily::PowerShell => "Write-Output $env:PATH",
        ShellFamily::Cmd => "echo %PATH%",
    }
}

/// 「打印一行字然后带着指定退出码结束」—— 信封测试用。
///
/// ⚠️ 用 `;` 而不是 `&&`：PowerShell 5.1 **不支持 `&&`**（parse error），
/// 而候选链里 `powershell` 是 `pwsh` 的后一个。`;` 三种 shell 都认。
fn cmd_echo_then_exit(code: i32) -> String {
    match shell_family() {
        ShellFamily::Posix | ShellFamily::PowerShell => format!("echo hello; exit {code}"),
        // cmd 的 `&` 是顺序分隔，`exit /b` 才是设退出码（不是 `exit`）
        ShellFamily::Cmd => format!("echo hello & exit /b {code}"),
    }
}

/// 「init 空仓 → 空 commit → 吐出 commit 对象」—— git 身份端到端测试用。
///
/// ⚠️ 用 `;` 而不是 `&&`：**PowerShell 5.1 不认 `&&`**（`ParserError`，见 #1347），
/// 而开发机上生效的 shell 正是 5.1（没装 `pwsh`）。`;` 在 POSIX 和 PowerShell 上
/// 都是语句分隔。
///
/// ⚠️ cmd 分支用 `&&` 而**不是** [`cmd_echo_then_exit`] 那种 `&`：cmd.exe 认 `&&`，
/// 而它是**条件执行**（前一步失败就不再往下 commit）；换成 `&` 是无条件执行，
/// 这条判据就松了。
///
/// ⚠️ 这条**不能**像那两条 daemon 用例一样整条 `#[cfg(unix)]` 掉：
/// 它验的是「git 身份真的进了 commit 对象」，跟子 shell / 管道无关，
/// 在 Windows 上是**真覆盖**（CI 的 windows job 一直在跑它）。
fn cmd_git_init_commit_and_cat() -> &'static str {
    match shell_family() {
        ShellFamily::Posix | ShellFamily::PowerShell => {
            "git init -q .; git commit --allow-empty -q -m probe; git cat-file commit HEAD"
        }
        ShellFamily::Cmd => {
            "git init -q . && git commit --allow-empty -q -m probe && git cat-file commit HEAD"
        }
    }
}

/// 「把一个大文件全倒到 stdout」—— 截断测试用。
///
/// ⚠️ 不用 `yes abcdefgh | head -c 100000`（那是 bash 专属）。
/// 改成「先造文件再 cat」：`cat` 在 bash 里是本体、在 pwsh 里是
/// `Get-Content` 的别名、在 cmd 里是 `type`。
fn cmd_dump_big_file(path: &str) -> String {
    match shell_family() {
        ShellFamily::Posix | ShellFamily::PowerShell => format!("cat {path}"),
        ShellFamily::Cmd => format!("type {path}"),
    }
}

/// 「后台起一个长睡进程，把它的 pid 写进文件，然后等它」
/// —— 进程组回收测试用。
///
/// 形状必须和 POSIX 版一一对应：
///
/// | POSIX | PowerShell |
/// |---|---|
/// | `sleep 30 &` | `Start-Process ... -PassThru` |
/// | `echo $! > file` | `$p.Id \| Out-File file` |
/// | `wait` | `Wait-Process -Id $p.Id` |
///
/// ⚠️ 两方面都得是「孙进程」：工具 spawn 的是 shell（直接子进程），
/// 而 sleep / Start-Process 起来的是 shell 的子进程（工具的孙进程）。
/// 这样才能验证「只杀直接子进程 ⇒ 孙进程会活下来」这个缺陷。
///
/// ## ⚠️ cmd 家族没写
///
/// cmd 里没有 `$!` 这种「拿上一个后台进程的 pid」的东西，要拿 pid 只能
/// `wmic` / `tasklist` 反查，脆且不好写。而 Windows 默认是 pwsh，cmd
/// 只在候选链最后兜底时才会用到。
///
/// ⇒ **直接 panic**，不静默跳过 —— 「门控掉 ⇒ 没人站岗」正是 #479 的
/// 病根，而一条悄悄不测的测试比一条红的测试危险得多。
fn cmd_background_sleeper(pid_path: &str) -> String {
    match shell_family() {
        ShellFamily::Posix => format!("sleep 30 >/dev/null 2>&1 & echo $! > {pid_path}; wait"),
        ShellFamily::PowerShell => format!(
            // `(Get-Process -Id $PID).Path` = 当前 shell 自己的可执行文件路径。
            // ⚠️ 不用裸 `pwsh`：候选链里可能是 `powershell`（5.1），那时
            //    PATH 里未必有 `pwsh`。用「我自己」最保险。
            "$p = Start-Process -FilePath (Get-Process -Id $PID).Path \
             -ArgumentList '-NoProfile','-Command','Start-Sleep -Seconds 30' -PassThru; \
             $p.Id | Out-File -Encoding ascii -NoNewline {pid_path}; \
             Wait-Process -Id $p.Id"
        ),
        ShellFamily::Cmd => panic!(
            "`bash_timeout_kills_the_whole_process_group` 还没为 cmd 家族写命令。\n\
             Windows 默认是 pwsh，cmd 只在候选链最后兜底时才会用到。\n\
             如果真跑到这里，来 `cmd_background_sleeper()` 补上（见 issue #491）。"
        ),
    }
}

/// 「让 shell 报出自己的名字」—— S2（hint == 实际）测试用。
///
/// ⚠️ issue #491 的第 1 条就是我在这里写错了：原来写的是 `echo %0`，
/// 那是 **cmd.exe 的语法**。pwsh 里 `%0` 不是变量 ⇒ 原样输出字面量 `%0`
/// ⇒ 断言必红。
fn cmd_self_shell_name() -> &'static str {
    match shell_family() {
        ShellFamily::Posix => r#"printf '%s' "$0""#,
        // pwsh / powershell 里没有 `$0`。取**当前进程自己的进程名**最直接 ——
        // 输出 `pwsh` / `powershell`，正是 hint 里会出现的东西。
        ShellFamily::PowerShell => "(Get-Process -Id $PID).ProcessName",
        // cmd 里 `%0` 是脚本名（不是 shell）；`%COMSPEC%` 才是 cmd.exe 本体
        ShellFamily::Cmd => "echo %COMSPEC%",
    }
}

/// 把 shell 打印出来的 PATH 串切成段 —— **用平台自己的分隔符**。
///
/// ## ⚠️ 不能用 `split(':')`
///
/// - Windows 的分隔符是 `;`
/// - 而段里本身就有冒号（`C:\Windows` 的盘符）⇒ 按 `:` 切会把一段拆成两段
///
/// `std::env::split_paths` 按**编译目标**选分隔符，正是我们要的。
///
/// ## ⚠️ 每段要 trim
///
/// 不同 shell 的「打印一个变量」尾巴不一样：
///
/// | shell | 命令 | 尾巴 |
/// |---|---|---|
/// | bash | `printf '%s' "$PATH"` | 无 |
/// | pwsh | `Write-Output $env:PATH` | **多一个 `\n`** |
///
/// 不 trim 的话最后一段会是 `/opt/homebrew/bin\n`，跟进程 PATH 的
/// `/opt/homebrew/bin` 对不上 ⇒ 报「PATH 丢了」（issue #491 实测踩到）。
///
/// ## ⚠️ Windows + Git Bash：`$PATH` 是 POSIX 表示法（#1577）
///
/// Windows 上产品默认改成 git-bash 后，`printf '%s' "$PATH"` 吐的是
/// **冒号分隔、`/c/...` 写法**（`/c/Users/kalul/.cargo/bin:...`），而不是
/// Windows 原生 `分号分隔`。`std::env::split_paths` 按**编译目标**选分隔符
/// （Windows 上是 `;`）⇒ 会把整串当成一段。
/// ⇒ Windows + POSIX 家族时按 `:` 切（MSYS 的 PATH 里不存在段内冒号：
/// 盘符已被转成 `/c`）。
fn split_path_list(s: &str) -> Vec<String> {
    let segments: Vec<String> = if cfg!(windows) && shell_family() == ShellFamily::Posix {
        s.split(':').map(str::to_string).collect()
    } else {
        std::env::split_paths(s)
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    };
    segments
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

// ══════════════════════════════════════════════════════════════
//  spec：一定要从平台声明里来
// ══════════════════════════════════════════════════════════════

/// ⭐ 三个工具的 spec 必须**真的存在**（不然 `platform_spec` 会 panic —— 那是刻意的）
#[test]
fn specs_come_from_platform_toolset() {
    let (_d, scope) = setup();
    let tools = scoped_tools(scope);
    assert_eq!(tools.len(), 4, "read / edit / write / bash 四个");

    let names: Vec<String> = tools.iter().map(|t| t.spec().name).collect();
    assert_eq!(names, vec!["read", "edit", "write", "bash"]);

    for t in &tools {
        let spec = t.spec();
        // description 是 agent 唯一的说明书，不能空
        assert!(
            spec.description.len() > 100,
            "{} 的 description 太短（{}），agent 会瞎猜",
            spec.name,
            spec.description.len()
        );
        // schema 必须能解析成 JSON
        serde_json::from_str::<serde_json::Value>(&spec.parameters)
            .unwrap_or_else(|e| panic!("{} 的 schema 不是合法 JSON：{e}", spec.name));
    }
}

// ══════════════════════════════════════════════════════════════
//  read
// ══════════════════════════════════════════════════════════════

#[tokio::test]
async fn read_returns_content_with_line_numbers() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.txt"), "第一行\n第二行\n第三行\n").unwrap();

    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": "a.txt" }),
    )
    .await;

    assert_eq!(out["lines"], 3);
    assert_eq!(out["totalLines"], 3);
    assert_eq!(out["truncated"], false);
    // 带行号（agent 引用行号时不会数错）
    assert!(
        out["content"].as_str().unwrap().contains("     1\t第一行"),
        "content 没有行号前缀：{}",
        out["content"]
    );
    // 读操作没有 changed —— 给 `[]` 不省略
    assert_eq!(out["changed"], serde_json::json!([]));
}

#[tokio::test]
async fn read_paginates_and_says_truncated() {
    let (dir, scope) = setup();
    let body: String = (1..=10).map(|i| format!("L{i}\n")).collect();
    std::fs::write(dir.path().join("a.txt"), body).unwrap();

    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": "a.txt", "offset": 3, "limit": 2 }),
    )
    .await;

    assert_eq!(out["lines"], 2);
    assert_eq!(out["totalLines"], 10);
    assert_eq!(out["truncated"], true, "还有没读的部分，必须标出来");
    let c = out["content"].as_str().unwrap();
    assert!(c.contains("L4"), "offset=3 应该从第 4 行开始：{c}");
    assert!(c.contains("L5"));
    assert!(!c.contains("L6"), "limit=2 不该多读");
}

#[tokio::test]
async fn read_missing_file_is_structured_error_not_panic() {
    let (_d, scope) = setup();
    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": "nope.txt" }),
    )
    .await;

    assert_eq!(out["error"], "not_found");
    assert!(out["hint"].as_str().unwrap().contains("bash"), "要给下一步");
}

#[tokio::test]
async fn read_directory_says_use_bash() {
    let (dir, scope) = setup();
    std::fs::create_dir(dir.path().join("sub")).unwrap();

    let out = call(&ReadTool::new(scope), serde_json::json!({ "path": "sub" })).await;
    assert_eq!(out["error"], "is_a_directory");
    assert!(out["hint"].as_str().unwrap().contains("ls"));
}

/// ⭐⭐ 二进制嗅探 —— 不嗅探的话 agent 会把 PNG 当文本读，得到一堆乱码，
/// 然后可能试图「理解」它（纯浪费）。
#[tokio::test]
async fn read_refuses_binary() {
    let (dir, scope) = setup();
    // PNG 魔数 + 一个 \0
    std::fs::write(
        dir.path().join("x.png"),
        [0x89, b'P', b'N', b'G', 0x00, 0x1a],
    )
    .unwrap();

    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": "x.png" }),
    )
    .await;
    assert_eq!(out["error"], "binary");
    assert!(
        out["hint"].as_str().unwrap().contains("legion_show"),
        "要告诉它正确的路"
    );
}

#[tokio::test]
async fn read_offset_out_of_range_says_so() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.txt"), "only\n").unwrap();

    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": "a.txt", "offset": 99 }),
    )
    .await;
    assert_eq!(out["error"], "offset_out_of_range");
}

// ══════════════════════════════════════════════════════════════
//  write
// ══════════════════════════════════════════════════════════════

#[tokio::test]
async fn write_creates_file_and_reports_created() {
    let (dir, scope) = setup();
    let out = call(
        &WriteTool::new(scope),
        serde_json::json!({ "path": "new.txt", "content": "hello" }),
    )
    .await;

    assert_eq!(out["created"], true);
    assert_eq!(out["overwritten"], false);
    assert_eq!(out["bytes"], 5);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("new.txt")).unwrap(),
        "hello"
    );
}

/// ⭐⭐ **覆盖已存在的文件必须回显** —— 写操作不能静默毁掉别人的文件。
#[tokio::test]
async fn write_overwrite_is_loudly_reported() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.txt"), "原来的内容").unwrap();

    let out = call(
        &WriteTool::new(scope),
        serde_json::json!({ "path": "a.txt", "content": "新的" }),
    )
    .await;

    assert_eq!(out["overwritten"], true, "覆盖了必须说");
    assert_eq!(out["created"], false);

    // changed 必须报出来（判据：写操作必须回显 changed）
    let changed = out["changed"].as_array().expect("changed 必须是数组");
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0]["field"], "content");
    // from 要说清「原来多大」，不是只说「变了」
    assert!(
        changed[0]["from"].as_str().unwrap().contains("字节"),
        "from 要说清原来多大：{}",
        changed[0]["from"]
    );
}

#[tokio::test]
async fn write_no_parent_says_build_it_first() {
    let (_d, scope) = setup();
    let out = call(
        &WriteTool::new(scope),
        serde_json::json!({ "path": "no/such/dir/a.txt", "content": "x" }),
    )
    .await;

    assert_eq!(out["error"], "no_parent");
    // ⚠️ 不替 agent 猜「要不要建目录」—— 但要告诉它怎么办
    assert!(out["hint"].as_str().unwrap().contains("mkdir"));
}

#[tokio::test]
async fn write_into_directory_is_refused() {
    let (dir, scope) = setup();
    std::fs::create_dir(dir.path().join("sub")).unwrap();

    let out = call(
        &WriteTool::new(scope),
        serde_json::json!({ "path": "sub", "content": "x" }),
    )
    .await;
    assert_eq!(out["error"], "is_a_directory");
}

// ══════════════════════════════════════════════════════════════
//  bash —— shellHint（issue #391 的 S2）
// ══════════════════════════════════════════════════════════════

/// ⭐⭐ **S2：`shellHint` 和实际执行的 shell 必须是同一个**。
///
/// # 这条测什么
///
/// 不是「都有值」（那个太弱）—— 是**两者指向同一个 shell**。
///
/// 做法：`$0` 会打印 shell 自己的名字。把那个名字去 `shellHint` 里找 ——
/// 找到了就说明提示和执行没分家。
///
/// # 为什么值得一个集成测试
///
/// 「提示和执行不一致」比没提示更糟：agent 会建立错误认知、把命令写成错的
/// 语法，而且**下次还会接着这么写**。而两边各写一份 `cfg!(windows)` / 各自
/// 拼一个名字，是极容易发生的事 —— S2 就是为了堵这个。
///
/// 它同时也锁住了「`Command::new` 用的是 `effective_shell()`，
/// 不是某个写死的 `sh`」—— 改回写死的话这里会红。
#[tokio::test]
async fn bash_shell_hint_matches_the_shell_that_actually_ran() {
    let (_d, scope) = setup();

    // `$0`（或等价物）= 当前 shell 的身份。三种 shell 写法完全不同
    // （issue #491 第 1 条 —— 我原来在这里写了 cmd 的 `%0`）
    let argv0_cmd = cmd_self_shell_name();

    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": argv0_cmd }),
    )
    .await;
    assert_eq!(out["exitCode"], 0, "跑 $0 不该失败：{out}");

    let hint = out
        .get("shellHint")
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| panic!("返回信封里缺 shellHint：{out}"));
    assert!(!hint.is_empty(), "shellHint 不能是空串");

    let actual = out["stdout"].as_str().unwrap_or("").trim();
    assert!(!actual.is_empty(), "$0 没打印出东西（返回：{out}）");

    // ⚠️ 用**文件名**比而不是整串比：
    //    hint 可能带路径（`bash (/bin/bash)`），而 `$0` 通常只是 `bash`。
    let actual_name = std::path::Path::new(actual)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(actual)
        .to_lowercase();
    assert!(
        hint.to_lowercase().contains(&actual_name),
        "提示和实际执行不一致：\n\
         shellHint   = {hint}\n\
         实际 $0     = {actual}\n\
         ⚠️ 这正是 S2 要堵的洞 —— 两边各拼一个名字就会这样"
    );
}

// ══════════════════════════════════════════════════════════════
//  bash
// ══════════════════════════════════════════════════════════════

/// ⭐⭐ **cwd 必须是 agent 自己的家** —— 这条是「本体 ≠ 家」的落地。
///
/// 打错的话 `rm -rf *` / `git clean -fdx` 会打在 legion 源码根目录上。
#[tokio::test]
async fn bash_runs_in_agent_home_not_process_cwd() {
    let (dir, scope) = setup();
    // ⚠️ 不要 canonicalize —— `pwd` 输出的是**逻辑路径**（`/var/…`），
    //    而 canonicalize 会得到 `/private/var/…`（macOS 的软链），两边直接比会假红。
    //    这条测试要验的是「cwd 是不是这个 agent 的家」，不是「软链解析对不对」。
    let home = dir.path().to_string_lossy().to_string();

    // 命令跟着**产品实际用的 shell** 走（issue #491）—— 不是跟着 `cfg!(windows)`。
    //
    // ⚠️ Windows 上：11-14（#491）那阵产品探测到的是 pwsh，所以当时把 Git Bash
    //    扩展 `pwd -W` 去掉了；12-16（#1577）起 Windows 首选 git-bash ⇒ 又回到
    //    `pwd -W`（理由见 `cmd_print_cwd`）。
    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": cmd_print_cwd() }),
    )
    .await;

    assert_eq!(out["exitCode"], 0);
    let printed = out["stdout"].as_str().unwrap().trim();
    // macOS 上 tempdir 可能是 /var 也可能是 /private/var ⇒ 都接受
    // Windows 上大小写可能不一致（`C:\` vs `c:\`）⇒ 忽略大小写再比一次
    let same = printed == home
        || std::path::Path::new(printed).canonicalize().ok()
            == std::path::Path::new(&home).canonicalize().ok()
        || (cfg!(windows) && printed.eq_ignore_ascii_case(&home));
    assert!(
        same,
        "bash 跑在 {printed} 而不是家 {home}\n⚠️ 这意味着 rm -rf * 会打错地方"
    );
    assert_eq!(out["cwd"], home, "返回的 cwd 必须跟家一致");
}

#[tokio::test]
async fn bash_returns_stdout_and_exit_code() {
    let (_d, scope) = setup();
    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": cmd_echo_then_exit(3) }),
    )
    .await;

    assert_eq!(out["stdout"].as_str().unwrap().trim(), "hello");
    // ⚠️ 退出码非 0 **不算工具失败** —— 没有 error 字段
    assert_eq!(out["exitCode"], 3);
    assert!(out.get("error").is_none(), "非 0 退出码不该是工具错误");
}

/// ⭐ 超时必须是**明确的 error**，且提示「别盲目重试」——
/// 否则 agent 会以为命令报错了，去修一个没坏的东西。
#[tokio::test]
async fn bash_timeout_is_explicit() {
    let (_d, scope) = setup();
    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": "sleep 5", "timeout_secs": 1 }),
    )
    .await;

    assert_eq!(out["error"], "timeout");
    assert!(
        out["hint"].as_str().unwrap().contains("别盲目重试"),
        "要拦住 agent 的重试冲动"
    );
    // 必须说清「已终止」，不是「还在跑」
    assert_eq!(out["status"]["killed"], true);
}

/// ⭐ **JSON 字段里不该混排版标记**（2026-10-26）。
///
/// # 为什么
///
/// 这份返回是给 agent 读的 **JSON 数据**，不是给人看的终端输出。
/// 原来有两处污染：
///
/// - `message` 写成 `**已终止该进程组**` —— 解析 markdown 的渲染层变粗体，
///   不解析的漏出星号。**同一份数据两种呈现，取决于谁在读。**
/// - `hint` 里「。」和「⚠️」之间夹了 **29 个空格**，像按终端宽度算的 padding，
///   在 JSON 里没有任何排版作用，只是白占 token（每轮都进上下文）。
///
/// 判据：**数据归数据，样式归样式。** 要强调让渲染层决定，别写进值里。
#[tokio::test]
async fn bash_timeout_json_has_no_markup() {
    let (_d, scope) = setup();
    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": "sleep 5", "timeout_secs": 1 }),
    )
    .await;

    let message = out["message"].as_str().unwrap();
    let hint = out["hint"].as_str().unwrap();

    // 弄坏方式：把 `**已终止该进程组**` 加回去 ⇒ 这条变红
    assert!(
        !message.contains("**"),
        "message 里混了 markdown 标记: {message:?}"
    );
    assert!(!hint.contains("**"), "hint 里混了 markdown 标记: {hint:?}");

    // 弄坏方式：把那段 padding 空格加回去 ⇒ 这条变红
    assert!(
        !hint.contains("  "),
        "hint 里有连续空格（疑似终端 padding 漏进 JSON）: {hint:?}"
    );

    // 「已终止」这句话本身必须还在 —— 否则 agent 以为有东西在后台跑
    assert!(
        message.contains("已终止"),
        "必须说清进程已被终止: {message:?}"
    );
}

/// ⭐⭐⭐ **超时必须真的把进程杀掉**（2026-10-26 慢通道发现的缺陷）。
///
/// # 原来错在哪
///
/// `tokio::time::timeout(dur, cmd.output())` 只是**放弃等待**，子进程照样跑。
/// 实测证据（agent 自己验出来的）：
///
/// > `sleep 20` **仍在运行**（PID 45984，状态 `S+`，已运行 2 秒）。
/// > 工具已经「超时放弃」了，但进程根本没有停
///
/// 更麻烦的是**孙进程**：`sh -c 'echo a; sleep 20'` 里 `sleep` 是 `sh` 的
/// 子进程，只杀 `sh` 会让 `sleep` 变孤儿。
///
/// # 这条测试怎么验
///
/// 让命令把自己的 pid 写进文件，超时后检查**那个 pid 是否还活着**。
/// ⚠️ 不用 `ps` 猜 —— 直接 `kill -0 <pid>`：进程在则退出码 0，不在则非 0。
#[tokio::test]
async fn bash_timeout_kills_the_whole_process_group() {
    let (dir, scope) = setup();
    let pid_file = dir.path().join("child.pid");

    // `sh -c` 里再起一个 sleep ⇒ sleep 是**孙进程**
    // （如果只 kill 直接子进程，sleep 会活下来）
    //
    // ⚠️ **路径必须转成正斜杠**（2026-11-08）：`pid_file.display()` 在 Windows 上
    //    给的是 `C:\Users\...\child.pid`，而在 bash 里反斜杠是**转义符**
    //    （`\U`、`\c` 会被吃掉）⇒ 文件根本写不出来 ⇒ 测试报「pid 文件不存在」，
    //    看起来像「超时没杀掉」，实际是命令压根没写成功。
    //
    //    判据：**给 shell 的路径一律正斜杠**，别把 Windows 原生表示法递进去。
    let pid_path = pid_file.display().to_string().replace('\\', "/");
    let cmd = cmd_background_sleeper(&pid_path);

    // ⚠️ **超时不能写死 1 秒**（issue #491 实测）。
    //
    // pwsh 启动就要 ~1s（本机 macOS 实测 1.05s；Windows 也有几百毫秒）——
    // 1 秒超时会把 shell 杀在「写 pid」**之前**，于是报的是
    // 「pid 文件不存在」，而不是「没杀干净」。那会把一个真实的
    // 断言失败成一个看起来像命令没跑起来的谜。
    //
    // POSIX 维持 1 秒：快，而且原判据没变（后台进程睡 30 秒）。
    let timeout_secs = if shell_family() == ShellFamily::PowerShell {
        8
    } else {
        1
    };

    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": cmd, "timeout_secs": timeout_secs }),
    )
    .await;

    assert_eq!(out["error"], "timeout", "应该超时");

    // 读出孙进程的 pid
    let pid_txt = std::fs::read_to_string(&pid_file)
        .expect("命令该把 pid 写进文件（如果连这个都没写，说明命令根本没跑起来）");
    let pid: i32 = pid_txt.trim().parse().expect("pid 该是数字");

    // ⚠️ 等孙进程真的消失 —— **轮询到总超时**，不是固定 sleep 一次就判（#1016）：
    //    固定 300ms 的余量在 CI runner 负载下不够，会把「已经杀掉了、
    //    只是还没从进程表里消失」判成「还活着」（2026-12-24 两次重跑转绿）。
    //
    // ⚠️⚠️ **不能用 `kill -0` 判断**（2026-10-26 CI 抓到）
    //
    // `kill -0` 对**僵尸进程**也返回成功 —— 而僵尸恰恰说明
    // **SIGKILL 已经送到了**（正是我们要验的）。
    //
    // 在 Linux 容器里，孙子进程被 kill 后，父进程（sh）已死 ⇒ 它被挂到
    // PID 1 名下，而容器的 PID 1 未必及时回收 ⇒ 它是僵尸
    // ⇒ `kill -0` 成功 ⇒ 测试**误判成「还活着」**。
    //
    // ⇒ 判据改成看**进程状态**：
    //   · 查不到进程   → 死了 ✅
    //   · 状态是 Z     → 僵尸（已死，等回收）✅
    //   · 状态是 R/S/D → **真的还活着** ❌
    let (dead, state, waited) = await_process_gone(pid, std::time::Duration::from_secs(10)).await;

    assert!(
        dead,
        "⚠️ 孙进程 {pid} 还活着（状态 {state:?}，轮询等了 {waited:?}）！超时只杀了 sh，\
         sleep 变孤儿继续跑 ——\n\
         这正是慢通道里 agent 抓到的缺陷（PID 45984 状态 S+）。\n\
         修法是 process_group(0) + killpg(-pid)，\
         而且**必须在 child 还活着时调用**（不能先 wait_with_output 消费掉）。"
    );
}

/// 查进程状态（Unix 走 `ps -o state=`；Windows 走 `tasklist`）。
///
/// 返回 `None` = 进程不存在；`Some("Z…")` = 僵尸；`Some("S")` = 在睡（活着）。
///
/// ## ⚠️ 两个平台的语义不一样（issue #491）
///
/// - **Unix**：`ps -o state=` 有真正的状态字符，`Z` 是僵尸
/// - **Windows**：Win32 用户态**没有僵尸**这个概念（进程退出即消失），
///   所以只能回答「在不在」。活着返回 `Some("R")`（借用 Unix 的「运行中」），
///   不在返回 `None`。
///
/// ## ⚠️ 以前这里只有 `ps`，而 `ps` 在 Windows 上不存在
///
/// `output()` 失败 ⇒ `.ok()?` 返回 `None` ⇒ 测试判成**「进程已死」**
/// ⇒ 那条进程组回收测试在 Windows 上**永远是绿的**。
///
/// 这跟 issue #491 里其他几条是同一类病：**「工具不可用」被当成了「符合预期」**。
/// 一个跑不起来的检查返回“通过”，比直接报错危险得多。
fn process_state(pid: i32) -> Option<String> {
    #[cfg(unix)]
    {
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
    #[cfg(not(unix))]
    {
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .ok()?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        if tasklist_has_pid(&stdout, pid) {
            Some("R".to_string())
        } else {
            None
        }
    }
}

/// 等一个进程**真的没了**（或成了僵尸）为止 —— 轮询 + 总超时。
///
/// ## 为什么不是「sleep 一下、判一次」（issue #1016，2026-12-24）
///
/// 「整树杀」之后，孙进程从进程表里消失所需的时间**不是常数** ——
/// Windows CI runner 负载下 300ms / 500ms 的固定余量不够，于是
/// `bash_timeout_kills_the_whole_process_group` 与 `process_stop_kills_the_whole_tree`
/// 在 2026-12-24 一天内各红一回，重跑同 sha 即绿。
///
/// 判据的分辨力不变（**这才是不把固定 sleep 调大的原因**）：
/// - 真没杀掉（孙进程成了孤儿继续睡）⇒ 它一直在，轮询到总超时仍是 `Some(_)` ⇒ 断言红
/// - 只是慢了点 ⇒ 在总超时之前等到 `None` / 僵尸 ⇒ 绿
///
/// 返回 `(是否已死, 最后一次查到的状态, 实际等了多久)` —— 红的时候把
/// 「等了多久、最后看到什么状态」写进断言语，下一个人不用猜。
async fn await_process_gone(
    pid: i32,
    total: std::time::Duration,
) -> (bool, Option<String>, std::time::Duration) {
    let started = std::time::Instant::now();
    loop {
        let state = process_state(pid);
        let dead = match state.as_deref() {
            None => true,                          // 查不到 ⇒ 没了
            Some(s) if s.starts_with('Z') => true, // 僵尸 ⇒ 已死
            Some(_) => false,                      // 还在跑
        };
        if dead || started.elapsed() >= total {
            return (dead, state, started.elapsed());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// `await_process_gone` 的**负对照**：活着的进程轮询到超时必须返回「没死」。
///
/// 这是判据的分辨力自证 —— 如果哪天 `process_state` 对活进程也返回 `None`
/// （比如查进程的工具起不来，被 `.ok()?` 吞成 None），这条会立刻红。
#[tokio::test]
async fn await_process_gone_reports_live_process_as_alive() {
    let me = std::process::id() as i32;
    let (dead, state, _waited) =
        await_process_gone(me, std::time::Duration::from_millis(300)).await;
    assert!(
        !dead,
        "自己明明是活的（pid {me}），却被判死了（state={state:?}）—— 轮询里的 process_state 坏了"
    );
    assert!(state.is_some(), "活着的进程该查到状态：{state:?}");
}

/// 从 `tasklist /FO CSV` 的输出判断某个 pid 在不在（**纯函数 —— 能跨平台测**）。
///
/// ## 两种输出形状
///
/// ```text
/// 找到了：  "chrome.exe","1234","Console","1","100,000 K"
/// 没找到：  INFO: No tasks are running which match the specified criteria.
/// ```
///
/// ## ⚠️ 为什么不能 `stdout.contains("1234")`
///
/// 内存那一列（`"100,000 K"`）里也会出现数字子串 —— 比如查 pid `100`
/// 时 `100,000 K` 会误命中。必须**按 CSV 字段切开、整个字段比对**。
///
/// ## ⚠️ 为什么这个函数要能在 mac/Linux 上编译
///
/// 它是 Windows-only 逻辑，但**不能只在 Windows 上才测试** ——
/// 否则写错了要等到真 Windows 机上买账。所以内核做成纯字符串，
/// 用假数据在三个平台上都跑。
#[cfg_attr(unix, allow(dead_code))]
fn tasklist_has_pid(stdout: &str, pid: i32) -> bool {
    let want = pid.to_string();
    stdout.lines().any(|line| {
        // ⚠️ 只认 **PID 列（index 1）**，不是「任何一列中于本 pid」
        csv_fields(line)
            .get(1)
            .is_some_and(|f| f.trim() == want.as_str())
    })
}

/// 把一行 CSV（`tasklist /FO CSV` 的输出）拆成字段。
///
/// ⚠️ 不能用 `line.split(',')` —— **内存列本身就带逗号**
/// （`"100,000 K"`），一切就错位，PID 不再落在 index 1。
///
/// 只支持 `tasklist` 会出现的形状：每个字段都被双引号包着，
/// 字段内的双引号用 `""` 转义（RFC 4180）。
///
/// 对不带引号的行（比如未找到时的 `INFO: ...`）它返回一个单字段列表
/// ⇒ `get(1)` 是 `None` ⇒ 不命中。正好。
#[cfg_attr(unix, allow(dead_code))]
fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '"' if in_quotes => {
                if chars.peek() == Some(&'"') {
                    // `""` = 一个字面双引号（RFC 4180）
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            }
            '"' => in_quotes = true,
            ',' if !in_quotes => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// `tasklist` 输出解析的用例 —— **在 mac / Linux 上也要跑**。
///
/// 用的是 Windows 真输出的形状（全部带引号，内存列里带逗号）。
#[test]
fn tasklist_output_parsing() {
    // 列：Image Name, PID, Session Name, Session#, Mem Usage
    let found = "\"chrome.exe\",\"1234\",\"Console\",\"1\",\"100,000 K\"\r\n";
    let not_found = "INFO: No tasks are running which match the specified criteria.\r\n";

    assert!(tasklist_has_pid(found, 1234), "在的 pid 却没认出来");
    assert!(!tasklist_has_pid(not_found, 1234), "不在却认成了在");

    // ⚠️ 下面两条是真正的陷阱，也是这个函数不该偷懒的理由
    //
    // 1️⃣ 内存列 `"100,000 K"` 里有 `100` 的子串
    // 2️⃣ Session# 列就是 `"1"`，而 PID 列不是
    //
    // ⇒ 「切完扫一遍有没有相等字段」和 `contains` 都会误命中。
    assert!(
        !tasklist_has_pid(found, 100),
        "pid=100 被内存列 `100,000 K` 的子串误命中"
    );
    assert!(
        !tasklist_has_pid(found, 1),
        "pid=1 被 Session# 列的 `1` 误命中 —— 必须只认 PID 列"
    );

    // CSV 转义：`"a""b"` → `a"b`（不改 PID 列的语义，只验解析不崩）
    let escaped = "\"weird\"\"name.exe\",\"42\",\"Console\",\"1\",\"1 K\"\r\n";
    assert!(tasklist_has_pid(escaped, 42), "带转义引号的行没解析对");
}

/// ⭐⭐⭐ **命令立刻结束，就不能等后台进程**（2026-10-26 慢通道抓到的 bug）。
///
/// # 现象（agent 报的）
///
/// `timeout_secs: 10`，命令是「后台起 daemon + 立刻 echo」，
/// 但工具跑了 **60027ms**，而且 `exitCode: 0`、**没有超时**。
///
/// # 根因
///
/// `sh` 退出 ≠ 输出结束。`cd /tmp && cmd &` 里 `&` 作用于整个列表
/// ⇒ 开一个**子 shell** ⇒ 它**继承了 stdout 管道** ⇒ 哪怕一个字都不写，
/// 也持有写端 ⇒ `read_to_end` 等不到 EOF ⇒ 一直等到它死。
///
/// 实测对照（`sleep 2`）：
///   `sleep 2 >/dev/null & echo hi`            → 0.01s ✅
///   `cd /tmp && sleep 2 >/dev/null & echo hi` → 2.02s ❌  ← 就是这种
///
/// # 判据
///
/// 命令体是「立刻返回」的，所以工具必须在**远小于**后台进程寿命的时间内返回。
/// 这里后台睡 30 秒，超时给 10 秒 —— 如果实现错了，就会**等到 30 秒**。
///
/// # ⚠️⚠️ 平台差异：在 Windows 上这条测试的**检出能力是零**（2026-11-18 实测）
///
/// 做负向验证时发现：把 `fs_tools.rs` 里 drain 的 `abort` **完全去掉**（退回等 EOF），
/// 这条测试**仍然绿** —— 工具只花了 716~925ms，没等 30 秒。
///
/// 同一个命令我用 `sh` 直接跑（stdout 接 pwsh 管道）：**30.16 秒** —— 所以命令本身确实持有管道。
/// 差别在 tokio 的 `ChildStdout`：`sh` 退出后 `read` 返回 `Ok(0)` 或 `Err`，
/// `pump` 直接 `break`，根本不进 `PIPE_DRAIN_GRACE` 那段。
///
/// 再加探针确认：`task.abort()` 分支**从来没被执行过**（加 `eprintln!` 后跑一遍，零输出）。
///
/// ⇒ 两个结论：
/// 1. **`PIPE_DRAIN_GRACE` + `abort` 在 Windows 上基本是死代码**（至少这个形状触发不到）。
///    不要去「修」它 —— 它守的是 Unix 侧那个真 bug。
/// 2. **这条测试在 Windows 上只能误报，不能报真错**（issue #666 就是因为这个：
///    CI 报的那 10.7s 是真慢，不是真 bug，而测试把它当成了 bug）。
///
/// ⚠️ 所以改判据时用了「注入 10s 白等」做负向验证（而不是去 `abort`），
/// 验的是**判据还抓不抓得到 10s 量级的 bug** —— 实测真红（多花 10.21s > 上界 5s）。
///
/// # ⚠️ 2026-12-03：Windows 上**直接不跑**了（`#[cfg(unix)]`，issue #1347）
///
/// 上面那节说的是「在 Windows 上跑起来也测不出东西」；这一天又多了一条更硬的理由：
/// 夹具是 POSIX 语法（`cd . && … &`），而开发机上生效的 shell 是 **PowerShell 5.1**
/// —— 它不认 `&&`、`&` 不是后台操作符、`/dev/null` 不存在 ⇒ **解析期**就错
/// （实测 `durationMs` 159~170、`exitCode` 1、`stderr` 是 `ParserError`），
/// 跟这条测试要验的东西毫无关系。
///
/// 两条合起来 ⇒ 它在 Windows 上**要么确定性红、要么绿的假象**，没有第三种。
/// 而它守的「子 shell 继承 stdout 管道」这个形状在 Windows 上**本来就不存在**，
/// 所以这是「这道门不该为它开」，不是「Windows 不支持所以跳过」。
///
/// ⚠️ 与 [`bash_simple_background_was_always_fine`] 是一对**反面对照**，
/// 门控必须一起加、一起摘 —— 否则又是一条跑一条不跑。
#[cfg(unix)]
#[tokio::test]
async fn bash_does_not_wait_for_background_daemon() {
    // 后台进程睡多久 —— 真 bug 的额外开销**一定**是这个量级。
    const DAEMON_LIFETIME: std::time::Duration = std::time::Duration::from_secs(30);

    // ⚠️⭐ **相对基线**的额外开销上界，不是绝对墙钟（issue #666）。
    //
    // 原来这里是 `elapsed < 5s` —— 那测的不是「代码对不对」，是「**这台机器此刻够不够快**」：
    //
    // | 环境 | 同一条测试耗时 |
    // |---|---|
    // | 本机空载 | **0.74s** |
    // | CI run 5948（job 11930） | **10.7155978s** |
    //
    // 14 倍 ⇒ 直接挂。而**同一个 job、同一时刻**，用相对基线的
    // `bash_fast_command_does_not_pay_a_drain_penalty` 跑了 15 秒（正常几十毫秒）却 PASS。
    // 同一台机器、同样慢：相对判据过了、绝对判据挂了 ⇒ **问题在判据类型**。
    //
    // 为什么是 5s（比 `bash_fast_command` 的 100ms 宽得多）—— 两条测试守的形态不同类：
    //   · `bash_fast_command` 守「**每条命令**都背了一笔固定白等」⇒ bug 只多 200ms ⇒ 阈值必须紧
    //   · 本测试守「**等到 daemon 死**」⇒ bug 多等 DAEMON_LIFETIME ⇒ 阈值必须宽
    // 阈值离真 bug 的量级（30s）差 6 倍；机器抖动交给基线抵掉。
    const MAX_EXTRA: std::time::Duration = std::time::Duration::from_secs(5);

    let (_d, scope) = setup();

    // ⚠️ `cd .` 是刻意的：`cd xxx && … &` 这个形状才会开子 shell 继承管道。
    //    去掉 `cd . &&` 就复现不了（那是另一种「恰好没事」）。
    let (out, samples) = sample_daemon_command(
        &scope,
        serde_json::json!({
            "command": "cd . && sleep 30 > /dev/null 2>&1 & echo started",
            "timeout_secs": 10
        }),
    )
    .await;

    // ① 命令本身成功了（不是超时）
    assert_eq!(out["exitCode"], 0, "命令该正常结束：{out}");
    assert!(out.get("error").is_none(), "不该报错：{out}");
    assert!(
        out["stdout"].as_str().unwrap().contains("started"),
        "该拿到命令的输出：{out}"
    );

    // ② ⭐ 关键：不能等到后台的 30 秒
    //
    // ⚠️ 取**最小值**（跟 `bash_fast_command_does_not_pay_a_drain_penalty` 同一条判据）：
    // - 真 bug（等 daemon）⇒ **每一轮**都等 ⇒ 最小值也带着它（**零衰减**）
    // - 机器抖动 ⇒ 时有时无 ⇒ 最小值落在正常区间
    // ⇒ 比绝对墙钟的检出力**更强**：绝对墙钟在慢机器上既会误报（这次）又会漏报（阈值放宽之后）。
    let min_extra = samples.iter().map(DaemonSample::extra).min().unwrap();
    assert!(
        min_extra < MAX_EXTRA,
        "⚠️ 比同形状的裸子进程**至少多花 {min_extra:?}**（{} 轮里的最小值，上界 {MAX_EXTRA:?}）\
         —— 它在等后台 daemon！\n\
         后台进程睡 {DAEMON_LIFETIME:?}，真 bug 的额外开销就是这个量级。\n\
         根因：`sh` 退出 ≠ 输出结束，后台进程继承了 stdout 管道写端，\n\
         `read_to_end` 等不到 EOF。修法：shell 退出后只给宽限排空，然后 abort。\n\
         各轮（基线 → 工具 → 多花）：\n{}",
        samples.len(),
        trace_of(&samples)
    );

    // ③ durationMs 要反映**命令的真实耗时**，不是等 daemon 的时间
    //
    // ⚠️ 这条同样要相对化：它是工具**自报**的数，机器慢时它跟着涨，
    //    所以只能问「它比基线多了多少」，不能问「它是否小于 5 秒」。
    let min_reported_extra = samples
        .iter()
        .map(DaemonSample::reported_extra)
        .min()
        .unwrap();
    assert!(
        min_reported_extra < MAX_EXTRA,
        "durationMs 比基线**至少多报 {min_reported_extra:?}** —— \
         报的该是命令耗时，不是等 daemon 的时间\n\
         各轮（基线 → durationMs → 多报）：\n{}",
        trace_of(&samples)
    );
}

/// 量「**这台机器此刻**跑一个极轻子进程」要多久 —— 当次机器速度的标尺。
///
/// # 为什么需要一把标尺（2026-10-28，issue #110 / #112）
///
/// `echo hi` 的**绝对耗时**会随机器忙不忙从 ~14ms 飘到 ~180ms。本机空载实测
/// 30 轮里 3 次异常，其中一次**连基线自己都是 178ms** ⇒ 那是 Windows 上
/// `sh -c` 起进程偶发变慢，**不是 `BashTool` 的错**，更不是「有固定白等」。
///
/// 所以判据不能问「快不快」，只能问「**比同一时刻的基线多花了多少**」——
/// 固定白等（如无条件 `sleep(200ms)`）会让**每一次**都多 200ms，
/// 而机器抖动是多多少少、时有时无。
///
/// ⚠️ 基线刻意跟 `BashTool` 走**同一条形状**（`sh -c` + 管道 + 读到 EOF），
/// 只是不含它的额外逻辑（进程组、channel、timeout、JSON 包装）
/// ⇒ 它天然是 `BashTool` 的**下界**，差值里不会混进无关开销。
async fn light_subprocess_cost() -> std::time::Duration {
    // ⚠️ **基线必须用产品实际用的那个 shell**（issue #491 第 7 条）。
    //
    // 以前这里写死 `sh`。在 mac/Linux 上这无所谓（产品原来也是 sh），
    // 但 Windows 上就变成了「拿 Git Bash 当基线、量 pwsh」—— 差的不是
    // drain 开销，是两个 shell 的**启动成本**（实测 +363ms）。
    //
    // ⇒ 两边用同一个 shell，差值才是这条测试真正要量的东西。
    let shell = legion_core::platform::effective_shell();
    let flag = legion_core::platform::get_shell_args(&shell);

    let started = std::time::Instant::now();
    let _ = tokio::process::Command::new(&shell)
        .arg(flag)
        .arg("echo hi")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .expect("基线子进程（shell 启动不了？）");
    started.elapsed()
}

/// 一次采样的三个数：同形状裸子进程的耗时、工具实际耗时、工具**自报**的耗时。
///
/// ⚠️ 三个字段放在一个结构里而不是三个 `Vec`：它们必须**同一轮对齐**，
///    分开存很容易在改的时候接错下标。
#[cfg(unix)]
struct DaemonSample {
    /// 同一时刻起一个同形状裸子进程要多久 —— 当次机器速度的标尺。
    baseline: std::time::Duration,
    /// 工具这次实际花了多久。
    elapsed: std::time::Duration,
    /// 工具在返回的 JSON 里**自报**的 `durationMs`。
    reported_ms: u64,
}

#[cfg(unix)]
impl DaemonSample {
    /// 工具比基线**多花**多少 —— 这才是判据要看的量（issue #666）。
    fn extra(&self) -> std::time::Duration {
        self.elapsed.saturating_sub(self.baseline)
    }

    /// `durationMs` 比基线多报多少（同 [`Self::extra`]，但对自报字段）。
    fn reported_extra(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.reported_ms).saturating_sub(self.baseline)
    }
}

/// 把采样排成人类可读的几行（报错时直接拼进 assert 消息）。
#[cfg(unix)]
fn trace_of(samples: &[DaemonSample]) -> String {
    samples
        .iter()
        .enumerate()
        .map(|(i, s)| {
            format!(
                "  #{} 基线 {:?} → 工具 {:?}（多花 {:?}），durationMs {}（多报 {:?}）\n",
                i + 1,
                s.baseline,
                s.elapsed,
                s.extra(),
                s.reported_ms,
                s.reported_extra()
            )
        })
        .collect()
}

/// 跑几轮「立刻返回 + 后台 daemon」的命令，**每轮都先量一次基线**。
///
/// 返回最后一轮的输出（给内容断言用）+ 全部采样。
///
/// # ⚠️ 为什么必须相对基线（issue #666）
///
/// 绝对墙钟（`elapsed < 5s`）测的不是「代码对不对」，是「**这台机器此刻够不够快**」。
/// CI 实测同一条 `bash_does_not_wait_for_background_daemon`：
///
/// | 环境 | 耗时 |
/// |---|---|
/// | 本机空载 | **0.74s** |
/// | CI run 5948（job 11930） | **10.7155978s** |
///
/// 14 倍。而**同一个 job、同一时刻**，用相对基线的
/// `bash_fast_command_does_not_pay_a_drain_penalty` 跑了 15 秒（正常几十毫秒）却 PASS
/// —— 同一台机器、同样慢，相对判据过了、绝对判据挂了。
///
/// # ⚠️ 为什么每轮都重量基线
///
/// 机器负载是**随时间变**的。拿第一轮的基线去比第三轮的耗时，
/// 等于假设「这十几秒内机器一样慢」—— 不成立（那正是这次 flaky 的环境：
/// 同一个 job 里 `echo hi` 从几十毫秒飘到两秒）。
#[cfg(unix)]
async fn sample_daemon_command(
    scope: &FsScope,
    args: serde_json::Value,
) -> (serde_json::Value, Vec<DaemonSample>) {
    // 3 轮足够。
    //
    // 为什么不是 `bash_fast_command` 的 7 轮：那里守的是 **100ms 级**抖动，
    // 单轮约 1/10 概率被击穿 ⇒ 需要 7 轮把概率压到可忽略。
    // 这里守的是 **30s 量级**的差异，单轮就不可能误判；3 轮只为让「取最小值」有意义。
    //
    // ⚠️ 而且慢机器上每轮要十几秒，7 轮会把这条测试拖到一分钟以上（见 issue #666）。
    //
    // ⚠️⚠️ **代价：3 轮 = 3 个后台 `sleep 30` 的孤儿进程**（原来只要 1 轮）。
    //   它们 30 秒后自然退出，**没有永久泄漏**，但短时间内会叠加。
    //   实测（2026-11-18）：孤儿堆积时整个 `fs_tools` 从 **8.8s 撞到 75s+**，
    //   而且连 `echo hi` 都要 10.3s —— 那不是机器慢，是残留进程在拖。
    //   等 45 秒让它们自然死透之后重跑，**96 passed / 8.84s**（同一份代码）。
    //   ⇒ 如果这两条又出现「多花 10s」，**先等 30 秒清场再跑**，不要先改判据。
    const ROUNDS: usize = 3;

    let mut samples = Vec::with_capacity(ROUNDS);
    let mut out = serde_json::Value::Null;

    for _ in 0..ROUNDS {
        let baseline = light_subprocess_cost().await;

        let started = std::time::Instant::now();
        out = call(&BashTool::new(scope.clone()), args.clone()).await;

        samples.push(DaemonSample {
            baseline,
            elapsed: started.elapsed(),
            // 拿不到 `durationMs` 就给个极大值 ⇒ 断言会挂（那确实说明返回形状不对）。
            reported_ms: out["durationMs"].as_u64().unwrap_or(u64::MAX),
        });
    }

    (out, samples)
}

/// ⭐ **普通命令不能白等**（2026-10-26 自查抓到）。
///
/// 修「等 daemon」那个 bug 的第一版是无条件 `sleep(200ms)` 再 abort ——
/// 能修好，但代价是**每条命令都白等 200ms**：
/// 实测 `echo hi` 从几毫秒变成 **206ms**。
///
/// ⇒ 正确语义：读任务结束了就**立刻**返回；只有它还在等
/// （后台进程还持有管道）才用宽限兜底。
///
/// 这条测试守的就是这个：`echo` 必须**没有固定白等**。
#[tokio::test]
async fn bash_fast_command_does_not_pay_a_drain_penalty() {
    // 允许的**额外开销**上界。
    //
    // 这个数不是「机器能跑多快」（那是基线的活），而是「**有没有一个固定的白等**」：
    // 无条件 `sleep(200ms)` 那版实测 +200ms，这里留一倍余量。
    const MAX_EXTRA: std::time::Duration = std::time::Duration::from_millis(100);

    // 跑几轮。
    //
    // ⚠️ **为什么不是跑一次**：本机实测单轮的抖动能到 ~170ms（约 1/10 概率），
    // 一次采样就会被击穿 —— 旧判据 `< 100ms` 在 Windows 上约 1/10 假红，
    // 只是 CI 上更容易撞见。
    //
    // ⭐ 取**最小值**不是「放宽阈值」，是**区分两种慢**：
    // - 固定白等 ⇒ **每一轮**都多 200ms ⇒ 最小值也带 200ms（**零衰减**）
    // - 机器抖动 ⇒ 时有时无 ⇒ 最小值落在正常区间
    //
    // 所以这个组合对「真 bug」的检出力**比原来更强**（原来在慢机器上会漏），
    // 对「环境噪声」免疫。7 轮是为了让「7 轮全被击穿」的概率低到可忽略。
    const ROUNDS: usize = 7;

    let (_d, scope) = setup();
    let mut min_gap = std::time::Duration::MAX;
    let mut trace = String::new();

    for _ in 0..ROUNDS {
        let baseline = light_subprocess_cost().await;

        let started = std::time::Instant::now();
        let out = call(
            &BashTool::new(scope.clone()),
            serde_json::json!({ "command": "echo hi" }),
        )
        .await;
        let elapsed = started.elapsed();

        assert_eq!(out["stdout"].as_str().unwrap().trim(), "hi");

        let gap = elapsed.saturating_sub(baseline);
        min_gap = min_gap.min(gap);
        trace.push_str(&format!(
            "  基线 {baseline:?} → bash {elapsed:?}（多花 {gap:?}）\n"
        ));
    }

    assert!(
        min_gap < MAX_EXTRA,
        "⚠️ `echo hi` 比同形状的裸子进程**至少多花 {min_gap:?}**（{ROUNDS} 轮里的最小值，\
         上界 {MAX_EXTRA:?}）—— 说明**每一条命令**都背上了一笔固定开销。\n\
         实测过：无条件 `sleep(200ms)` 那版就是 +200ms。\n\
         正确语义是「读任务结束了就立刻返回，只有它还挂着（后台进程持有管道）才用宽限兜底」。\n\
         各轮（基线 → bash）：\n{trace}"
    );
}

/// 同一件事的**反面对照**：不带 `cd … &&` 时本来就不会卡。
///
/// ⚠️ 这条不是多余的 —— 它记录「为什么原来的测试没抓到」：
/// 我原来只测了简单的 `sleep`，没测过「子 shell 继承管道」这个形状。
///
/// ⚠️ 与 [`bash_does_not_wait_for_background_daemon`] 是**一对**：
/// 一起 `#[cfg(unix)]`（理由见那条的文档，issue #1347）。摘掉一个只留另一个，
/// 留下那条就成了没有对照的孤证。
#[cfg(unix)]
#[tokio::test]
async fn bash_simple_background_was_always_fine() {
    // ⚠️ 判据与 [`bash_does_not_wait_for_background_daemon`] **同源**（相对基线，issue #666）。
    //
    // 两条守的是同一件事的两面 —— 改必须一起改，否则又是一条绿一条红。
    const MAX_EXTRA: std::time::Duration = std::time::Duration::from_secs(5);

    let (_d, scope) = setup();

    let (out, samples) = sample_daemon_command(
        &scope,
        serde_json::json!({
            "command": "sleep 30 > /dev/null 2>&1 & echo started",
            "timeout_secs": 10
        }),
    )
    .await;

    assert_eq!(out["exitCode"], 0);

    let min_extra = samples.iter().map(DaemonSample::extra).min().unwrap();
    assert!(
        min_extra < MAX_EXTRA,
        "这个形状本来就不该卡（后台进程没继承管道）—— \
         却比同形状的裸子进程**至少多花 {min_extra:?}**（上界 {MAX_EXTRA:?}）。\n\
         各轮（基线 → 工具 → 多花）：\n{}",
        trace_of(&samples)
    );
}

#[tokio::test]
async fn bash_missing_cwd_is_platform_fault_not_agents() {
    let dir = tempfile::tempdir().unwrap();
    let scope = FsScope::new(dir.path().join("does-not-exist"));

    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": "echo x" }),
    )
    .await;
    assert_eq!(out["error"], "no_cwd");
    assert!(
        out["hint"].as_str().unwrap().contains("不是你的错"),
        "平台的问题不该让 agent 自责"
    );
}

#[tokio::test]
async fn bash_truncates_huge_output() {
    let (dir, scope) = setup();

    // ⚠️ 不用 `yes abcdefgh | head -c 100000`（bash 专属，issue #491 第 5 条）。
    //    改成「先造文件再 cat」—— `cat` 三种 shell 都认（pwsh 里是 Get-Content 的别名）。
    //    造 108KB，超过 32KB 上限。
    let big = dir.path().join("big.txt");
    std::fs::write(&big, "abcdefgh\n".repeat(12_000)).expect("造大文件");
    // 给 shell 的路径一律正斜杠（Windows 上反斜杠是转义符）
    let big_arg = big.display().to_string().replace('\\', "/");

    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": cmd_dump_big_file(&big_arg) }),
    )
    .await;

    assert_eq!(out["status"]["truncatedStdout"], true, "超长输出必须标截断");
    assert!(
        out["stdout"].as_str().unwrap().len() <= 32 * 1024 + 8,
        "截断没生效"
    );
}

// ══════════════════════════════════════════════════════════════
//  scope 绑定
// ══════════════════════════════════════════════════════════════

/// ⭐⭐ **两个 agent 的工具互不串门** —— 这就是「绑了 scope 所以不跨房间」。
#[tokio::test]
async fn two_agents_do_not_see_each_others_home() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    std::fs::write(a.path().join("secret.txt"), "A 的").unwrap();
    std::fs::write(b.path().join("secret.txt"), "B 的").unwrap();

    let read_a = ReadTool::new(FsScope::new(a.path()));
    let read_b = ReadTool::new(FsScope::new(b.path()));

    let out_a = call(&read_a, serde_json::json!({ "path": "secret.txt" })).await;
    let out_b = call(&read_b, serde_json::json!({ "path": "secret.txt" })).await;

    assert!(out_a["content"].as_str().unwrap().contains("A 的"));
    assert!(out_b["content"].as_str().unwrap().contains("B 的"));
    // 关键：A 读不到 B 的同名文件（因为相对路径以各自的家为基准）
    assert!(!out_a["content"].as_str().unwrap().contains("B 的"));
}

/// ⚠️ 但**绝对路径不拦**（2026-10-26 煊：默认给，不拦）——
/// 这条测试是**记录事实**，不是「应该这样」的背书。
#[tokio::test]
async fn absolute_path_is_not_blocked() {
    let (_d, scope) = setup();
    let outside = tempfile::tempdir().unwrap();
    let f = outside.path().join("outside.txt");
    std::fs::write(&f, "外面的").unwrap();

    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": f.to_string_lossy() }),
    )
    .await;

    assert!(
        out["content"].as_str().unwrap_or("").contains("外面的"),
        "绝对路径没被拦 —— 这是刻意的（不拦），拦是另一层的事"
    );
}

// ══════════════════════════════════════════════════════════════
//  edit —— 验收判据来自 t1（第一个用户）
// ══════════════════════════════════════════════════════════════
//
// 对应 `docs/research/tech/2026-10-27-agent-edit-tool-designs.md` 附二 H 节那 9 条。
// 每条都标「弄坏哪一处它会红」—— 不能失败的测试等于没有测试。

/// 锚点带上下文才唯一时，**只改那一处**，别处的相同文本不动。
///
/// 弄坏它：把 `splice` 改成 `content.replace(old, new)`（全替换）⇒ 第 1 行的
/// `x = 1;` 也被改了 ⇒ 红。
#[tokio::test]
async fn edit_replaces_unique_anchor_only() {
    let (dir, scope) = setup();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "x = 1;\nkeep\nx = 1;\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "old": "keep\nx = 1;", "new": "keep\nx = 2;" }]
        }),
    )
    .await;

    assert!(out["error"].is_null(), "不该失败：{out}");
    assert_eq!(out["status"]["applied"], 1);
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "x = 1;\nkeep\nx = 2;\n",
        "只有带上下文的那一处该变"
    );
}

/// ⭐ 判据 1：锚点出现 2 次 ⇒ **拒绝**，并报出两处行号。
///
/// 弄坏它：多处时改成「改第一处」⇒ 文件被改了 + 没有 error ⇒ 红。
#[tokio::test]
async fn edit_refuses_ambiguous_anchor_and_reports_lines() {
    let (dir, scope) = setup();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "x = 1;\nkeep\nx = 1;\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "old": "x = 1;", "new": "x = 2;" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "ambiguous");
    assert_eq!(out["found"], 2);
    assert_eq!(out["lines"], serde_json::json!([1, 3]));
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "x = 1;\nkeep\nx = 1;\n",
        "拒绝时文件必须一个字都不动"
    );
}

/// ⭐⭐ 判据 2：找不到时，返回里必须带**文件里真实的那行**（`closest`），
/// 而不是只回显「我想找什么」。
///
/// 弄坏它：把 closest 那段删掉 ⇒ `out["closest"]["text"]` 是 Null ⇒ 红。
#[tokio::test]
async fn edit_no_match_returns_closest_real_text() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.txt"), "let x = 1;\n    let y = 2;\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "old": "let y = 3;", "new": "let y = 4;" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "no_match");
    assert_eq!(
        out["closest"]["text"], "    let y = 2;",
        "要回显文件里实际长什么样（含缩进），不是我想找的"
    );
    assert_eq!(out["closest"]["line"], 2);
    assert!(!out["hint"].as_str().unwrap_or("").is_empty(), "得给下一步");
}

/// ⭐ 判据 3：3 个编辑里第 2 个不合法 ⇒ **文件一个字都不动**。
///
/// 弄坏它：改成边验证边写（第 1 条先落盘）⇒ 文件变成 "ALPHA\nbeta\n" ⇒ 红。
#[tokio::test]
async fn edit_any_invalid_edit_leaves_file_untouched() {
    let (dir, scope) = setup();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "alpha\nbeta\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [
                { "old": "alpha", "new": "ALPHA" },
                { "old": "根本不存在", "new": "x" },
                { "old": "beta", "new": "BETA" }
            ]
        }),
    )
    .await;

    assert_eq!(out["error"], "no_match");
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "alpha\nbeta\n",
        "第 2 条失败时，第 1 条也不能落盘"
    );
}

/// ⭐⭐⭐ 判据 5（t1 最在意的一条）：**CRLF 文件改一处，其余行尾必须还是 `\r\n`**。
///
/// 弄坏它：把实现改成 `content.lines().collect()` + `join("\n")` 重建
/// ⇒ 整个文件变成 LF ⇒ 红。这正是 `patch_tool.rs` 的 `fuzzy_replace` 踩过的坑。
#[tokio::test]
async fn edit_preserves_crlf_on_untouched_lines() {
    let (dir, scope) = setup();
    let p = dir.path().join("crlf.txt");
    std::fs::write(&p, b"line1\r\nline2 target\r\nline3\r\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "crlf.txt",
            "edits": [{ "old": "line2 target", "new": "CHANGED" }]
        }),
    )
    .await;

    assert!(out["error"].is_null(), "不该失败：{out}");
    let got = std::fs::read(&p).unwrap();
    assert_eq!(
        got, b"line1\r\nCHANGED\r\nline3\r\n",
        "未编辑行的 \\r\\n 必须原样保留（整个文件不能变成 LF）"
    );
}

/// ⭐ 判据 6：两个编辑改到同一段文本 ⇒ **拒绝**（结果会取决于执行顺序）。
///
/// 弄坏它：去掉重叠检查 ⇒ 会产出一个看执行顺序的结果 ⇒ 红。
#[tokio::test]
async fn edit_rejects_overlapping_edits() {
    let (dir, scope) = setup();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "abcdef\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [
                { "old": "abcd", "new": "X" },
                { "old": "cdef", "new": "Y" }
            ]
        }),
    )
    .await;

    assert_eq!(out["error"], "overlapping");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "abcdef\n");
}

/// 判据 7：`old == new` ⇒ 拒绝（无意义编辑）。
#[tokio::test]
async fn edit_rejects_old_equals_new() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.txt"), "same\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "old": "same", "new": "same" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "no_change");
}

/// ⭐⭐ 空 `old` 是最经典的陷阱：空串匹配一切位置。
///
/// 弄坏它：允许空 old ⇒ 每个字符之间都被插入 ⇒ 文件被毁 ⇒ 红。
#[tokio::test]
async fn edit_rejects_empty_old() {
    let (dir, scope) = setup();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "abc\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "old": "", "new": "X" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "empty_old");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "abc\n");
}

/// ⭐ 判据 9：`all: true` 但没写 `expect` ⇒ **拒绝**。
///
/// 理由：`all` 只声明「要全改」，没声明「我以为有几处」。
/// 弄坏它：允许缺省 expect ⇒ 静默按实际命中数全改 ⇒ 红。
#[tokio::test]
async fn edit_rejects_all_without_expect() {
    let (dir, scope) = setup();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "x\nx\nx\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "old": "x", "new": "y", "all": true }]
        }),
    )
    .await;

    assert_eq!(out["error"], "expect_required");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "x\nx\nx\n");
}

/// ⭐ 判据 8 正例：`all: true` + `expect: 3`，实际 3 处 ⇒ 全改。
///
/// 弄坏它：把 expect 校验改成「忽略」⇒ 这条仍然绿（它不是防缺省的，
/// 上一条才是）；把它改成「expect 必须为 1」⇒ 红。
#[tokio::test]
async fn edit_all_with_matching_expect_replaces_all() {
    let (dir, scope) = setup();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "x\nkeep\nx\nx\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "old": "x", "new": "y", "all": true, "expect": 3 }]
        }),
    )
    .await;

    assert!(out["error"].is_null(), "不该失败：{out}");
    assert_eq!(out["status"]["applied"], 3, "all 必须报实际改了几处");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "y\nkeep\ny\ny\n");
}

/// ⭐ 判据 8 反例：`all: true` + `expect: 2`，实际 3 处 ⇒ **拒绝**，报 3 处行号。
///
/// 这是 t1 被煊问出来的漏洞：光有 all 会「静默多改」。
/// 弄坏它：去掉 expect 与实际数的比较 ⇒ 静默改 3 处 ⇒ 红。
#[tokio::test]
async fn edit_all_expect_mismatch_refuses_and_reports_lines() {
    let (dir, scope) = setup();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "x\nkeep\nx\nx\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "old": "x", "new": "y", "all": true, "expect": 2 }]
        }),
    )
    .await;

    assert_eq!(out["error"], "expect_mismatch");
    assert_eq!(out["expected"], 2);
    assert_eq!(out["found"], 3);
    assert_eq!(out["lines"], serde_json::json!([1, 3, 4]));
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "x\nkeep\nx\nx\n",
        "预期不符时一个字都不能改"
    );
}

/// 一次调用改多处（数组是刻意的：绕开「并行 tool call 打同一个文件」）。
///
/// 弄坏它：只处理 `edits[0]` ⇒ 只有第一处变 ⇒ 红。
#[tokio::test]
async fn edit_multiple_edits_in_one_call() {
    let (dir, scope) = setup();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "alpha\nbeta\ngamma\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [
                { "old": "alpha", "new": "A" },
                { "old": "gamma", "new": "G" }
            ]
        }),
    )
    .await;

    assert!(out["error"].is_null(), "不该失败：{out}");
    assert_eq!(out["status"]["applied"], 2);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "A\nbeta\nG\n");
    // 成功要回显 diff，agent 不用再 read 一次
    assert!(!out["diff"].as_str().unwrap_or("").is_empty());
}

/// 失败时目录里不能留临时文件（原子写的收尾）。
///
/// 弄坏它：temp 写完不清理 / rename 前失败不删 ⇒ 红。
#[tokio::test]
async fn edit_leaves_no_temp_files() {
    let (dir, scope) = setup();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "alpha\n").unwrap();

    let _ = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "old": "alpha", "new": "A" }]
        }),
    )
    .await;

    let leftovers: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "留下了临时文件：{leftovers:?}");
}

/// ⭐ CRLF 文件 + 用 `\n` 写跨行锚点 ⇒ `no_match`，但**提示必须点出是行尾问题**。
///
/// 这个场景是从真实文件手验里发现的（`examples/edit_probe.rs`）：
/// agent 脑子里是 `\n`，遇到 CRLF 文件会一直失败，而只说「第 114 行最接近」
/// 等于没说 —— 它只会重读一遍再错一次。
///
/// 弄坏它：去掉 `closest.note` ⇒ 这条红。
#[tokio::test]
async fn edit_crlf_file_with_lf_anchor_explains_line_endings() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("w.txt"), b"alpha\r\nbeta\r\ngamma\r\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "w.txt",
            "edits": [{ "old": "alpha\nbeta", "new": "X" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "no_match", "精确匹配下这个锚点本来就该失败");
    let note = out["closest"]["note"].as_str().unwrap_or("");
    assert!(
        note.contains("CRLF"),
        "提示必须点出行尾差异，否则 agent 只会盲重试。实际 note：{note:?}"
    );
}

// ══════════════════════════════════════════════════════════════
//  #101 —— 文件里「agent 看不见的属性」
// ══════════════════════════════════════════════════════════════
//
// 事故链：read（`text.lines()` 吃掉 `\r`）→ agent 照着编辑 → write（整文件覆盖）
// ⇒ CRLF 静默变 LF。
//
// 修法分两半：① `write` 改原子写（不原地 truncate）② `read` 把这些属性**明说**，
// 让 agent 在动手之前就知道（而不是靠 edit 的 no_match 事后猜）。

/// ⭐ `read` 必须告诉 agent「这个文件用 CRLF」。
///
/// 不说的后果：agent 以为行尾是 `\n`，用 `edit` 写跨行锚点必失败，
/// 用 `write` 回写就把整个文件的行尾改掉。
///
/// 弄坏它：删掉 `status.lineEndings` ⇒ 这条红。
#[tokio::test]
async fn read_reports_crlf_line_endings() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("w.txt"), b"alpha\r\nbeta\r\n").unwrap();

    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": "w.txt" }),
    )
    .await;

    assert_eq!(out["status"]["lineEndings"], "crlf", "必须明说：{out}");
    assert!(
        out["notice"].as_str().unwrap_or("").contains("CRLF"),
        "还得给一句人话，agent 不一定去看 status"
    );
}

/// 纯 LF 文件也要报（agent 不该靠猜）。
#[tokio::test]
async fn read_reports_lf_line_endings() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("u.txt"), b"alpha\nbeta\n").unwrap();

    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": "u.txt" }),
    )
    .await;

    assert_eq!(out["status"]["lineEndings"], "lf");
    assert!(out["notice"].is_null(), "LF 是常态，不用打扰 agent");
}

/// ⭐ 混用（部分 `\r\n` 部分 `\n`）最难发现 —— 必须报出来并给出各有多少行。
///
/// 弄坏它：把 mixed 当成 crlf 或 lf ⇒ 这条红。
#[tokio::test]
async fn read_reports_mixed_line_endings_with_counts() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("m.txt"), b"a\r\nb\nc\r\n").unwrap();

    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": "m.txt" }),
    )
    .await;

    assert_eq!(out["status"]["lineEndings"], "mixed");
    assert_eq!(out["status"]["crlfLines"], 2);
    assert_eq!(out["status"]["lfLines"], 1);
}

/// ⭐ UTF-8 BOM：`\ufeff` 会黏在第一行开头，agent **看不见**。
/// 不说的话，它拿第一行做锚点会莫名其妙匹配不上。
///
/// 弄坏它：不检测 BOM ⇒ `status.bom` 缺失 ⇒ 红。
#[tokio::test]
async fn read_reports_utf8_bom() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("b.txt"), b"\xef\xbb\xbfalpha\nbeta\n").unwrap();

    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": "b.txt" }),
    )
    .await;

    assert_eq!(out["status"]["bom"], true, "必须报：{out}");
    assert!(
        out["notice"].as_str().unwrap_or("").contains("BOM"),
        "给一句人话"
    );
}

/// 没有 BOM 时如实说 false（`false` 和「不知道」是两件事）。
#[tokio::test]
async fn read_reports_no_bom_as_false() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("n.txt"), b"alpha\n").unwrap();

    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": "n.txt" }),
    )
    .await;

    assert_eq!(out["status"]["bom"], false);
}

/// ⭐⭐ `write` 必须是**原子写**，不能原地 `O_TRUNC`。
///
/// 判据：原子写走 `temp → rename`，**inode 一定会变**；
/// 原地覆盖（`tokio::fs::write`）inode 不变。
/// 这是能机械验证「不是 O_TRUNC」的唯一办法（中断行为测不出来）。
///
/// 弄坏它：把实现改回 `tokio::fs::write` ⇒ inode 不变 ⇒ 红。
#[cfg(unix)]
#[tokio::test]
async fn write_replaces_file_atomically_not_truncating() {
    use std::os::unix::fs::MetadataExt;

    let (dir, scope) = setup();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "before\n").unwrap();
    let ino_before = std::fs::metadata(&p).unwrap().ino();

    let out = call(
        &WriteTool::new(scope),
        serde_json::json!({ "path": "a.txt", "content": "after\n" }),
    )
    .await;

    assert!(out["error"].is_null(), "不该失败：{out}");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "after\n");

    let ino_after = std::fs::metadata(&p).unwrap().ino();
    assert_ne!(
        ino_before, ino_after,
        "inode 没变 ⇒ 是原地 O_TRUNC 覆盖，中断会留下半截文件"
    );
}

/// ⭐ 原子写不能把可执行位弄丢（新建的 temp 默认 644）。
///
/// 弄坏它：不把原 mode 应用给 temp ⇒ 755 变 644 ⇒ 红。
#[cfg(unix)]
#[tokio::test]
async fn write_preserves_mode_bits() {
    use std::os::unix::fs::PermissionsExt;

    let (dir, scope) = setup();
    let p = dir.path().join("run.sh");
    std::fs::write(&p, "#!/bin/sh\necho hi\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();

    let out = call(
        &WriteTool::new(scope),
        serde_json::json!({ "path": "run.sh", "content": "#!/bin/sh\necho bye\n" }),
    )
    .await;

    assert!(out["error"].is_null(), "不该失败：{out}");
    let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o755, "可执行位被弄丢了");
}

/// 写失败时：**原文件不能被毁**，且不留 temp。
///
/// ⚠️ 造「写失败」的方式有讲究 —— 这里**不能靠目录权限**。
/// 我第一版把父目录设成 `0o555`，本地（普通用户）红、**CI（Docker 里是 root）绿**：
/// root 无视权限位，照样能写进去 ⇒ 测试在 CI 上根本没验到东西。
///
/// ⇒ 改用**超长文件名**：`atomic_write` 的 temp 名是
/// `.{原文件名}.edit-{pid}-{nonce}.tmp`，原文件名 240 字符时 temp 名必然超过
/// 文件名长度上限（多数文件系统 255 字节）⇒ `File::create` 拿到 `ENAMETOOLONG`。
/// 这条路**与权限和运行身份都无关**，任何环境都会失败。
///
#[cfg(unix)]
#[tokio::test]
async fn write_failure_leaves_original_intact() {
    let (dir, scope) = setup();
    // 240 字符的文件名本身合法（< 255），但加前缀后缀后的 temp 名会超限
    let long_name = format!("{}.txt", "a".repeat(236));
    let p = dir.path().join(&long_name);
    std::fs::write(&p, "original\n").unwrap();

    let out = call(
        &WriteTool::new(scope),
        serde_json::json!({ "path": long_name, "content": "should not land\n" }),
    )
    .await;

    assert_eq!(out["error"], "write_failed", "应该报写失败：{out}");
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "original\n",
        "写失败时原文件必须完好"
    );

    // ⚠️ 这里**故意不验「不留 temp」**。
    //
    //    我起初加了这条断言，然后做负向验证（把 `remove_file(&tmp)` 删掉），
    //    结果**测试照样绿** —— 因为 ENAMETOOLONG 是在 `File::create` 阶段失败的，
    //    那时 temp 根本没建出来，没有可清理的东西。
    //
    //    ⇒ 「不留 temp」在这个场景下是一条**永远成立的断言**，
    //      而不可能失败的断言等于没有断言。删掉，别假装验过。
    //
    //    真正需要「清理 temp」的路径是「temp 建好了、后续失败」（比如 rename 失败），
    //    那个用现有手段造不出来（rename 对同目录很少失败），暂时不硬凑。
}

/// ⭐ BOM 文件：agent 用**不带 BOM**的锚点（它看不见 BOM，自然也写不出来）必须能匹配，
/// 且写回后 **BOM 要原样保留**。
///
/// ⚠️ 诚实说明这条测试守什么：它守的是**「BOM 没被弄丢/弄重」**，
/// 不是「edit 有 BOM 剥离逻辑」—— 实测确认过 BOM 在文件最开头，
/// 子串匹配本来就不受影响，剥不剥结果一样（所以实现里**故意**没做剥离）。
///
/// 弄坏它：写回时把 BOM 当普通内容处理掉（比如 `trim_start` 或用
/// `from_utf8_lossy` 后重建）⇒ 文件变成无 BOM ⇒ 红。
#[tokio::test]
async fn edit_skips_but_preserves_bom() {
    let (dir, scope) = setup();
    let p = dir.path().join("b.txt");
    // BOM + "alpha\nbeta\n"
    std::fs::write(&p, b"\xef\xbb\xbfalpha\nbeta\n").unwrap();

    // 锚点是第一行（也是 BOM 所在的那行），agent 写的是看不见 BOM 的版本
    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "b.txt",
            "edits": [{ "old": "alpha", "new": "ALPHA" }]
        }),
    )
    .await;

    assert!(
        out["error"].is_null(),
        "agent 看不见 BOM，不该因此失配：{out}"
    );
    assert_eq!(
        std::fs::read(&p).unwrap(),
        b"\xef\xbb\xbfALPHA\nbeta\n",
        "BOM 必须原样保留，否则会把文件编码搞坏"
    );
}

/// ⚠️ Classic Mac 的 CR（`\r`）行尾：必须单独报，否则灾难性地被当成「一整行」。
///
/// `str::lines()` 只按 `\n` 切 —— CR 行尾的 10 行文件，read 会返回 1 行。
/// agent 看到「totalLines: 1」会以为文件就一行，然后基于它做编辑。
///
/// 弄坏它：把 `"cr"` 分支去掉 ⇒ line_endings 变 "none" ⇒ 红。
#[tokio::test]
async fn read_reports_lone_cr_line_endings() {
    let (dir, scope) = setup();
    // Classic Mac 行尾：只有 \r，没有 \n
    std::fs::write(dir.path().join("c.txt"), b"alpha\rbeta\rgamma\r").unwrap();

    let out = call(
        &ReadTool::new(scope),
        serde_json::json!({ "path": "c.txt" }),
    )
    .await;

    assert_eq!(out["status"]["lineEndings"], "cr", "必须报出来：{out}");
    let note = out["notice"].as_str().unwrap_or("");
    assert!(note.contains("CR"), "要说清是 CR 行尾，实际：{note:?}");
    // 这条也是文档：确实只有 1 行 —— 别让 agent 以为是它读错了
    assert_eq!(
        out["totalLines"], 1,
        "lines() 只按 \\n 切，CR 文件就是 1 行"
    );
}

// ══════════════════════════════════════════════════════════════
//  PATH：agent 必须看得见用户日常用的命令
// ══════════════════════════════════════════════════════════════

/// ⭐ agent 的 `bash` 必须看得见用户日常用的命令（cargo / node / brew…）。
///
/// # 为什么会有这条测试（2026-11-04，t1 实测报的）
///
/// agent 在 `bash` 里 `cargo: command not found`，而用户在自己的终端里有。
/// 根因是**三层叠加**：
///
/// 1. legion 是 launchd 启动的 GUI app（`ps` 里 PPID = 1），继承的 PATH
///    只有 `/usr/bin:/bin:/usr/sbin:/sbin` —— 连 `/usr/local/bin` 都没有；
/// 2. `~/.cargo/bin` 写在 `/etc/paths.d/50-cargo`，而那里只有**登录 shell**
///    经 `path_helper` 才会被读进 PATH；
/// 3. `bash` 工具用 `sh -c`（非登录非交互）⇒ `.zprofile` / `.zshrc` 一个都不读。
///
/// # 判据为什么是「兜底目录」而不是「能找到 cargo」
///
/// 本机装了什么 ≠ CI 装了什么。断言「能找到 cargo」在 CI 上必挂；
/// 断言「找不到 cargo」又是假绿。**代码保证的是兜底目录在 PATH 里**，
/// 就测这个 —— 它确定、跨平台，且正是这次修的东西。
#[tokio::test]
async fn bash_path_includes_fallback_dirs() {
    let (_d, scope) = setup();
    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": cmd_print_path() }),
    )
    .await;

    let path = out["stdout"].as_str().unwrap_or("");
    assert!(
        !path.is_empty(),
        "PATH 不许为空 —— 那会让所有命令都找不到，比修之前更糟"
    );

    // ⚠️ 用平台自己的分隔符切（Windows 是 `;`，而且段里有盘符冒号）
    let segs = split_path_list(path);

    // ⭐ 跨平台不变式：**rustup 落点必须在**（这是本模块存在的起因 —— 找不到 cargo）。
    //
    // ⚠️ 不能断言具体字面量：`fallback_path_entries()` 按平台给不同目录
    //    （issue #254），而且 Git Bash 会把 `C:\Users\k\.cargo\bin`
    //    转成 `/c/Users/k/...` 或 `/tmp/...` 之类的 unix 形式。
    // ⇒ 判据是「有没有一段以 .cargo/bin 结尾」，而不是「等于某个字符串」。
    //    ⚠️ 两种分隔符都要剥 —— Windows 上是 `.cargo\bin`
    assert!(
        segs.iter().any(|s| {
            let t = s.trim_end_matches(['/', '\\']);
            t.ends_with(".cargo/bin") || t.ends_with(".cargo\\bin")
        }),
        "PATH 缺 rustup 落点（.cargo/bin），实际：{path}"
    );

    // 这两条是 mac/linux 专属的兜底目录，Windows 上不该有（也不该被期待）。
    #[cfg(not(windows))]
    for want in ["/usr/local/bin", "/opt/homebrew/bin"] {
        assert!(
            segs.iter().any(|s| s == want),
            "PATH 缺 {want}，实际：{path}"
        );
    }
}

/// ⭐ 换 PATH **不能把原来的丢了**。
///
/// 用户可能从终端 `export PATH=... && legion` 启动 —— 那些路径比兜底更该保留，
/// 因为它们是用户当场的意图。
#[tokio::test]
async fn bash_path_keeps_process_path() {
    let (_d, scope) = setup();
    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": cmd_print_path() }),
    )
    .await;

    let path = out["stdout"].as_str().unwrap_or("");
    let segs = split_path_list(path);

    let process_path = std::env::var("PATH").unwrap_or_default();

    // ⚠️ **只有「Windows + POSIX 家族（Git Bash）」这一种组合需要转换**。
    //
    //    Git Bash 里 `$PATH` 是 **unix 表示法**（`/c/Users/...`、`:` 分隔），
    //    而进程 PATH 是 **Windows 表示法**（`C:\Users\...`、`;` 分隔）——
    //    两套逐段比**永远不可能相等**，那测的不是「有没有丢」。
    //    ⇒ 用 `cygpath -p -u` 统一表示法。
    //
    //    ⭐ 而 **pwsh 家族不需要转换** —— 它打印的就是原生 Windows 表示法
    //      （`$env:PATH`），和 `std::env::var("PATH")` 是同一套。
    //      而 pwsh 正是 issue #491 之后 Windows 的默认。
    let needs_cygpath = cfg!(windows) && shell_family() == ShellFamily::Posix;

    let expected: Vec<String> = if needs_cygpath {
        let out = std::process::Command::new("cygpath")
            .args(["-p", "-u", &process_path])
            .output();
        match out {
            Ok(o) if o.status.success() => {
                split_path_list(String::from_utf8_lossy(&o.stdout).trim())
            }
            _ => {
                // ⚠️ 这里确实是一条「静默跳过」—— 坦白记一笔（见 issue #491 正文：
                //    这类 skip 是 #479 病根的同族）。但换个角度：真跑到这里说明
                //    机器上有 Git Bash 且产品选了它，而 cygpath 居然不在它的
                //    bin 里 —— 那本身就不正常，值得人看一眼。
                eprintln!(
                    "⚠️ [skip] 产品选了 POSIX shell 但 cygpath 不可用，跳过逐段核对\n\
                     PATH 内容：{path}"
                );
                return;
            }
        }
    } else {
        split_path_list(&process_path)
    };

    // ⚠️ 比较时**忽略末尾斜杠**：同一个目录在两边可能一个带一个不带。
    //    实测：原进程 PATH 里是 `C:\WINDOWS\...\v1.0\`（带尾反斜杠），
    //    cygpath 转成 `/c/WINDOWS/.../v1.0/`，而 bash 的 `$PATH` 里是
    //    `/c/WINDOWS/.../v1.0`（不带）—— 逐字比较会因为一个斜杠报「丢了」。
    let norm = |s: &str| s.trim_end_matches(['/', '\\']).to_string();
    let got: Vec<String> = segs.iter().map(|s| norm(s)).collect();

    for seg in &expected {
        let want = norm(seg);
        assert!(got.contains(&want), "PATH 丢了原进程的 {seg}，实际：{path}");
    }
}

/// 真实环境冒烟 —— **本地手动跑**，CI 上 `#[ignore]`。
///
/// ```bash
/// cargo test -p legion-ides --test fs_tools -- --ignored --nocapture smoke_probe
/// ```
///
/// ⚠️ 为什么 ignore：它依赖**本机的 shell 配置**（用户的 `.zshrc` 里有没有
/// mise、有没有 cargo）。CI 上没有用户配置，跑了也证明不了产品行为 ——
/// **与其造一条在 CI 里恒绿（或恒红）的测试，不如明确标成手动。**
#[tokio::test]
#[ignore = "依赖本机 shell 配置，CI 上没有用户的 .zshrc"]
async fn smoke_probe_real_shell() {
    let (_d, scope) = setup();

    let out = call(
        &BashTool::new(scope.clone()),
        serde_json::json!({ "command": "printf %s \"$PATH\"" }),
    )
    .await;
    println!(
        "\n--- agent 看到的 PATH ---\n{}\n",
        out["stdout"].as_str().unwrap_or("")
    );

    let probe = call(
        &BashTool::new(scope),
        serde_json::json!({
            "command": "for c in cargo node uvx git; do printf '%s -> %s\\n' \"$c\" \"$(command -v $c || echo 找不到)\"; done"
        }),
    )
    .await;
    println!(
        "--- 命令可达性 ---\n{}",
        probe["stdout"].as_str().unwrap_or("")
    );
}

// ══════════════════════════════════════════════════════════════
//  issue #210 —— 两短锚点切片 / occurrence / 逐行对齐报错
// ══════════════════════════════════════════════════════════════
//
// 背景：我在用 bash+python 改文件绕开 edit。做了对照实验（`/tmp/editlab/`）发现：
//
//   · 唯一匹配 + closest 只报一行：成功 73%、平均 3.84 次、1644 字节
//   · 两短锚点切片：              成功 100%、平均 1.00 次、134 字节
//
// **不是 python 精准，是短锚点精准。** 这三条就是让 edit 不再被绕开。

/// ⭐ 核心：两个短锚点切片，不用抄中间那一大段。
///
/// 弄坏它：把 between 当成 old 处理 ⇒ 这段一定找不到（它不是连续原文）。
#[tokio::test]
async fn edit_between_slices_out_the_middle() {
    let (dir, scope) = setup();
    std::fs::write(
        dir.path().join("a.txt"),
        "头\n# 开始\n旧内容一\n旧内容二\n# 结束\n尾\n",
    )
    .unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "between": ["# 开始", "# 结束"], "new": "新内容\n" }]
        }),
    )
    .await;

    assert!(out.get("error").is_none(), "不该失败：{out}");
    let got = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    assert_eq!(got, "头\n# 开始新内容\n# 结束\n尾\n");
}

/// ⭐ 护栏：切掉太多就拒绝 —— 这是 between 唯一的致命风险。
///
/// 实测（`/tmp/editlab/lab4.py`）：锚点选错时**静默删掉 742 字节（全文 812）而不报错**。
/// 跟 `all: true` 不配 `expect` 是同一个病。
///
/// 弄坏它：去掉 max_removed 检查 ⇒ 这条会「成功」但删掉了大半个文件。
#[tokio::test]
async fn edit_between_refuses_to_remove_too_much() {
    let (dir, scope) = setup();
    let big = "x".repeat(9000);
    std::fs::write(dir.path().join("a.txt"), format!("头\n{big}\n尾\n")).unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "between": ["头", "尾"], "new": "小" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "removes_too_much", "{out}");
    // 9000 个 x + 两边的 \n = 9002（`头` 是 3 字节 UTF-8，不算在里面）
    assert_eq!(out["would_remove"], 9002);
    // ⭐ 必须报出「会删多少」和「你只想写多少」——
    //    光说「太多了」我还得自己算，那等于没说。
    assert!(
        out["hint"].as_str().unwrap().contains("锚点选错了"),
        "要提示可能是锚点选错：{out}"
    );
    // 一个字都不能改
    assert!(std::fs::read_to_string(dir.path().join("a.txt"))
        .unwrap()
        .contains(&big));
}

/// 显式给 max_removed 就能放行（我不是在拦正常的批量替换）。
#[tokio::test]
async fn edit_between_allows_explicit_max_removed() {
    let (dir, scope) = setup();
    let big = "x".repeat(9000);
    std::fs::write(dir.path().join("a.txt"), format!("头\n{big}\n尾\n")).unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "between": ["头", "尾"], "new": "小", "max_removed": 20000 }]
        }),
    )
    .await;

    assert!(out.get("error").is_none(), "显式给了上限就该放行：{out}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "头小尾\n"
    );
}

/// ⚠️ 锚点不唯一 ⇒ 拒绝。不能「用第一处」—— 那是静默替我选位置。
#[tokio::test]
async fn edit_between_rejects_ambiguous_anchor() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.txt"), "A\n目标\n内容\n目标\nB\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "between": ["目标", "B"], "new": "X" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "ambiguous", "{out}");
    assert_eq!(out["which"], "start");
    assert_eq!(out["found"], 2);
    assert_eq!(out["lines"], serde_json::json!([2, 4]), "要报每一处的行号");
    // 一个字都没动
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "A\n目标\n内容\n目标\nB\n"
    );
}

/// end 在 start 之前 ⇒ 拒绝（写反了）。
#[tokio::test]
async fn edit_between_rejects_reversed_anchors() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.txt"), "第一\n第二\n第三\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "between": ["第三", "第一"], "new": "X" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "bad_between", "{out}");
    assert!(
        out["hint"].as_str().unwrap().contains("写反"),
        "要说可能是写反了：{out}"
    );
}

/// 给了 between 又给 old ⇒ 拒绝（形状歧义）。
#[tokio::test]
async fn edit_rejects_both_between_and_old() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.txt"), "abc\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "between": ["a", "c"], "old": "b", "new": "X" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "ambiguous_shape", "{out}");
}

/// between 形状也要校验空锚点。
#[tokio::test]
async fn edit_between_rejects_empty_anchor() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.txt"), "abc\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.txt",
            "edits": [{ "between": ["", "c"], "new": "X" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "empty_old", "{out}");
}

// ── occurrence ──

/// ⭐ 核心：多处命中时只改第 N 处 —— **不用把 old 写长**。
///
/// 弄坏它：忽略 occurrence（改第一处）⇒ 第 1 行会被改掉，这条红。
#[tokio::test]
async fn edit_occurrence_changes_only_the_nth_match() {
    let (dir, scope) = setup();
    std::fs::write(
        dir.path().join("a.rs"),
        "let x = 1;\nlet y = 2;\nlet x = 1;\nlet x = 1;\n",
    )
    .unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.rs",
            "edits": [{ "old": "let x = 1;", "new": "let x = 9;", "occurrence": 2 }]
        }),
    )
    .await;

    assert!(out.get("error").is_none(), "{out}");
    let got = std::fs::read_to_string(dir.path().join("a.rs")).unwrap();
    // ⭐ 只有**第三行**（第 2 处）变了，第 1、3 处不动
    assert_eq!(got, "let x = 1;\nlet y = 2;\nlet x = 9;\nlet x = 1;\n");
}

#[tokio::test]
async fn edit_occurrence_out_of_range_is_rejected() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.rs"), "a\na\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.rs",
            "edits": [{ "old": "a", "new": "b", "occurrence": 5 }]
        }),
    )
    .await;

    assert_eq!(out["error"], "occurrence_out_of_range", "{out}");
    assert_eq!(out["found"], 2);
}

/// occurrence 和 all 互斥 —— 「全改第 N 处」没意义。
#[tokio::test]
async fn edit_occurrence_conflicts_with_all() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.rs"), "a\na\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.rs",
            "edits": [{ "old": "a", "new": "b", "occurrence": 1, "all": true, "expect": 2 }]
        }),
    )
    .await;

    assert_eq!(out["error"], "conflicting_params", "{out}");
}

/// occurrence 从 1 开始，0 非法。
#[tokio::test]
async fn edit_occurrence_zero_is_rejected() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.rs"), "a\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.rs",
            "edits": [{ "old": "a", "new": "b", "occurrence": 0 }]
        }),
    )
    .await;

    assert_eq!(out["error"], "bad_occurrence", "{out}");
}

/// ambiguous 的错误信息要**教我用 occurrence** —— 这是打破「写长→漂→换 python」循环的关键。
#[tokio::test]
async fn edit_ambiguous_hint_mentions_occurrence() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.rs"), "a\na\na\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.rs",
            "edits": [{ "old": "a", "new": "b" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "ambiguous");
    assert!(
        out["hint"].as_str().unwrap().contains("occurrence"),
        "错误信息必须告诉我 occurrence 这条路，否则我只能把 old 写长：{out}"
    );
}

// ── 逐行对齐报错 ──

/// ⭐ 多行锚点漂了中间一行 ⇒ 要报**第几行**不一致 + 两边原文。
///
/// 这是 10-27 那份调研里最值钱的一条（`pi-semantic-edit` 的 "Hints, not dead ends"）：
/// **光看这个返回，我要能直接改对，不需要再 read 一次。**
///
/// 弄坏它：退回只报 closest（最像的一行）⇒ 「第几行」那条断言红。
#[tokio::test]
async fn edit_no_match_reports_first_mismatching_line() {
    let (dir, scope) = setup();
    std::fs::write(
        dir.path().join("a.rs"),
        "fn a() {\n    let x = 1;\n    let y = 2;\n    let z = 3;\n}\n",
    )
    .unwrap();

    // 第 3 行「let y = 2」被我打成了「let y = 9」—— 首行和末行都对，中间漂了
    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.rs",
            "edits": [{
                "old": "fn a() {\n    let x = 1;\n    let y = 9;\n    let z = 3;",
                "new": "X"
            }]
        }),
    )
    .await;

    assert_eq!(out["error"], "no_match");
    let m = &out["first_mismatch"];
    assert_eq!(m["your_line_index"], 3, "你给的第 3 行不对：{out}");
    assert_eq!(m["file_line"], 3, "文件里也是第 3 行：{out}");
    assert_eq!(m["you_wrote"], "    let y = 9;");
    assert_eq!(m["file_has"], "    let y = 2;");
    assert_eq!(m["identical_after_trim"], false);
}

/// 「只差空白」要单独点出来 —— 那是最常见的错法，而且结果最有误导性。
#[tokio::test]
async fn edit_no_match_flags_whitespace_only_difference() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.rs"), "fn a() {\n    let x = 1;\n}\n").unwrap();

    // 缩进写成了 8 空格（文件里是 4）
    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.rs",
            "edits": [{ "old": "fn a() {\n        let x = 1;", "new": "X" }]
        }),
    )
    .await;

    let m = &out["first_mismatch"];
    assert_eq!(m["identical_after_trim"], true, "去掉空白后应该一样：{out}");
    // closest.note 是已有保证，不能因为改成逐行对齐就丢掉
    assert!(
        out["closest"]["note"]
            .as_str()
            .unwrap_or("")
            .contains("空白"),
        "要说明差在空白：{out}"
    );
}

/// 找不到起始位置（连相似行都没有）⇒ 退回提示「路径错了 / 内容不在这里」。
#[tokio::test]
async fn edit_no_match_falls_back_when_nothing_similar() {
    let (dir, scope) = setup();
    std::fs::write(dir.path().join("a.rs"), "完全无关的内容\n").unwrap();

    let out = call(
        &EditTool::new(scope),
        serde_json::json!({
            "path": "a.rs",
            "edits": [{ "old": "这是另一段\n完全不同的东西", "new": "X" }]
        }),
    )
    .await;

    assert_eq!(out["error"], "no_match");
    assert!(
        out["hint"].as_str().unwrap().contains("read") || out["closest"].is_null(),
        "应该提示先 read 确认：{out}"
    );
}

// ══════════════════════════════════════════════════════════════
//  bash —— 后台形态（issue #495 阶段 ②）
// ══════════════════════════════════════════════════════════════

/// 造一个**绑了 agent 身份**的 BashTool（后台模式要求有归属）。
fn bash_with_agent(scope: FsScope, agent: &str) -> BashTool {
    BashTool::new(scope).with_agent(agent)
}

/// ⭐⭐ **后台模式必须立刻返回，不能等到命令结束。**
///
/// 这是整个后台形态存在的理由 —— agent 不该在一条长命令上卡死一整个 turn。
///
/// 判据：命令睡 30 秒，工具必须**远小于** 30 秒就返回。
/// 实现错了（比如还是 `child.wait()`）会等满 30 秒。
///
/// # ⚠️ 用**相对基线**，不是绝对墙钟（issue #666）
///
/// 原来是 `elapsed < 5s` —— 那测的是「这台机器此刻够不够快」。
/// 判据跟 [`bash_does_not_wait_for_background_daemon`] 同源：
/// **问「比同形状的裸子进程多花了多少」，而不是「花了多少」。**
///
/// ⚠️ 跟那两条的差别：**这里只要 1 轮**。
///
/// - `bash_fast_command_does_not_pay_a_drain_penalty` 守的是 **100ms 级**抖动，
///   单轮约 1/10 被击穿 ⇒ 必须 7 轮取最小值
/// - 本测试守的是 **30 秒量级**的差异，单轮就不可能误判
/// - 而多轮会 **多造几个后台任务**（每轮登一个再停一个），反而扩大状态面
///
/// # ⚠️ 诚实标注：这条的收益比那两条低
///
/// 它的余量本来就大：CI 实测正常路径 **~90ms**（run 5948 日志），而阈值是 5s === 55 倍。
/// 所以它历史上没怎么 flaky 过（我翻失败记录没看到它）。
///
/// 改它的理由是**一致性**（同类「立刻返回」判据用同一套口径）+ 消除理论上的误报，
/// 不是为了救一条已经在挂的测试。
///
/// # ⚠️ 已知未解：偶发 ~10s（原版也会挂）
///
/// 写这个注释的当天实测到两次：全量并行跑时这条**实耗 10.028s**。
/// 等一下再跑就回到 ~0.6s。参考前两条的发现，那大概率是**残留进程 / 机器负载**（现象 B）。
///
/// ⚠️ **这不是本改动引入的，也不是本改动能治的**：原版 `elapsed < 5s` 在 10s 时**同样会挂**。
/// ⇒ 遇到不要先改判据，先等 30 秒清场再跑（同 `sample_daemon_command` 那段注释）。
#[tokio::test]
async fn bash_background_returns_immediately() {
    // 阈值跟那两条一致：离真 bug 的量级（30s）差 6 倍，机器抖动交给基线抵掉。
    const MAX_EXTRA: std::time::Duration = std::time::Duration::from_secs(5);

    let (_d, scope) = setup();

    // ⚠️ 基线在**起后台任务之前**量 —— 它代表「这台机器此刻起一个裸子进程要多久」。
    let baseline = light_subprocess_cost().await;

    let started = std::time::Instant::now();
    let out = call(
        &bash_with_agent(scope, "test-agent"),
        serde_json::json!({ "command": "sleep 30", "background": true }),
    )
    .await;
    let elapsed = started.elapsed();

    assert_eq!(
        out["background"], true,
        "该明确告诉 agent 这是后台形态：{out}"
    );

    let extra = elapsed.saturating_sub(baseline);
    assert!(
        extra < MAX_EXTRA,
        "⚠️ 后台模式比同形状的裸子进程**多花 {extra:?}**（实耗 {elapsed:?}，基线 {baseline:?}，\
         上界 {MAX_EXTRA:?}）—— 它没有立刻返回！\n\
         后台存在的理由就是不阻塞这一轮；实现错了会等满 30 秒。"
    );

    // 收尾：把它停掉，别留 30 秒的孤儿
    if let Some(id) = out["id"].as_str() {
        stop_by_id(id);
    }
}

/// ⭐⭐ **登记的进程真的进了表**，而且归属是对的。
///
/// 这条不绿，UI 里「这个 agent 跑了几个后台任务」永远是 0。
#[tokio::test]
async fn bash_background_registers_in_the_process_table() {
    let (_d, scope) = setup();

    let out = call(
        &bash_with_agent(scope, "who-am-i"),
        serde_json::json!({ "command": "sleep 30", "background": true }),
    )
    .await;

    let id_str = out["id"].as_str().expect("后台必须返回 id");
    let id: legion_core::processes::ProcessId = id_str.parse().expect("id 形状该对");

    let row = legion_core::processes::get(&id).expect("刚登记的该在表里");
    assert_eq!(row.agent, "who-am-i", "归属必须是起它的那个 agent");
    assert_eq!(row.kind, legion_core::processes::ProcessKind::Bash);
    assert_eq!(row.command, "sleep 30");
    assert!(row.pid.is_some(), "该记下 pid（观察值）");
    // 立刻看应该是活着的
    assert!(
        !row.status.is_terminal(),
        "刚起的 30 秒 sleep 不该是终态：{:?}",
        row.status
    );

    stop_by_id(id_str);
}

/// ⭐ **人话名一路传到了表里**（issue #883）。
///
/// 判据从 args 一路查到 `processes::get()` 的 `row.title` —— 中间任何一段
/// 漏传（schema 没声明 / 解析丢了 / register 没存）都会红。
#[tokio::test]
async fn bash_background_carries_the_human_title() {
    let (_d, scope) = setup();

    let out = call(
        &bash_with_agent(scope, "test-agent"),
        serde_json::json!({
            "command": "sleep 30",
            "background": true,
            "title": "等 cicd 结果"
        }),
    )
    .await;

    let id_str = out["id"].as_str().expect("后台必须返回 id");
    let id: legion_core::processes::ProcessId = id_str.parse().expect("id 形状该对");
    let row = legion_core::processes::get(&id).expect("刚登记的该在表里");

    assert_eq!(
        row.title.as_deref(),
        Some("等 cicd 结果"),
        "人话名该原样存下"
    );
    // ⚠️ `name` 仍然是命令摘要 —— title 不能顶替它
    assert_eq!(row.name, "sleep 30", "title 不该改写 name");

    stop_by_id(id_str);
}

/// 填了空白 ⇒ `None`（UI 靠它决定要不要说「未说明用途」）。
///
/// ⚠️ 空白不是「填了」—— 存成 `Some("")` 会让界面显示一个空标题，
/// 比不显示更糟。
#[tokio::test]
async fn bash_background_blank_title_becomes_none() {
    let (_d, scope) = setup();

    let out = call(
        &bash_with_agent(scope, "test-agent"),
        serde_json::json!({ "command": "sleep 30", "background": true, "title": "   " }),
    )
    .await;

    let id_str = out["id"].as_str().expect("后台必须返回 id");
    let id: legion_core::processes::ProcessId = id_str.parse().expect("id 形状该对");
    let row = legion_core::processes::get(&id).expect("刚登记的该在表里");

    assert_eq!(row.title, None, "空白标题该收敛成 None");

    stop_by_id(id_str);
}

/// ⚠️ **没有 agent 身份时后台模式要拒绝**，不能登记一个无主的行。
///
/// 进程表里出现 `agent: ""` 的行，UI 和计数全是错的，而且**不报错**。
#[tokio::test]
async fn bash_background_without_agent_is_refused() {
    let (_d, scope) = setup();

    // ⚠️ 用 `BashTool::new`（不 with_agent）= 测试/探针路径
    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": "sleep 30", "background": true }),
    )
    .await;

    assert_eq!(out["error"], "no_agent", "该明确拒绝：{out}");
    let hint = out["hint"].as_str().unwrap_or("");
    assert!(
        hint.contains("不是你的错"),
        "平台侧装配问题不该让 agent 自责：{hint}"
    );
}

/// ⚠️ 前台模式**不受**「有没有 agent」影响 —— 这条守的是别把前台弄坏。
#[tokio::test]
async fn bash_foreground_still_works_without_agent() {
    let (_d, scope) = setup();

    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": "echo hi" }),
    )
    .await;

    assert_eq!(out["exitCode"], 0);
    assert_eq!(out["stdout"].as_str().unwrap().trim(), "hi");
    // 前台不该有 background 字段
    assert!(out.get("background").is_none(), "前台不该报后台标记");
}

/// 后台返回的信封里要带 `shellHint`（和前台一致）。
#[tokio::test]
async fn bash_background_reports_shell_hint() {
    let (_d, scope) = setup();

    let out = call(
        &bash_with_agent(scope, "test-agent"),
        serde_json::json!({ "command": "sleep 30", "background": true }),
    )
    .await;

    let hint = out["shellHint"].as_str().expect("后台也要报 shellHint");
    assert!(!hint.is_empty());

    if let Some(id) = out["id"].as_str() {
        stop_by_id(id);
    }
}

/// 按 id 停掉（测试收尾用）。
///
/// ⚠️ `processes::stop` 要 `ProcessId`，而信封里给的是 `&str` —— 走 `FromStr`。
fn stop_by_id(id: &str) {
    if let Ok(pid) = id.parse::<legion_core::processes::ProcessId>() {
        let _ = legion_core::processes::stop(&pid);
    }
}

// ══════════════════════════════════════════════════════════════
//  process_output —— 后台任务的增量输出（issue #495 阶段 ③）
// ══════════════════════════════════════════════════════════════

use legion_ides::process_tools::ProcessOutputTool;

/// 起一个后台命令（async 版），返回 id。
async fn start_background_async(scope: FsScope, agent: &str, command: &str) -> String {
    let out = call(
        &BashTool::new(scope).with_agent(agent),
        serde_json::json!({ "command": command, "background": true }),
    )
    .await;
    out["id"]
        .as_str()
        .unwrap_or_else(|| panic!("后台没返回 id：{out}"))
        .to_string()
}

/// ⭐⭐ **端到端：后台命令的输出真的能取到。**
///
/// 这是阶段 ③ 的全部价值 —— 阶段 ② 之前 agent 只能看到「起了个任务」。
#[tokio::test]
async fn process_output_returns_background_stdout() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "test-agent", "echo hello-from-bg").await;

    // ⚠️ 输出是**异步**到达的（排空线程 + 进程退出），要等一下
    let text = wait_for_output(&id, "test-agent", OUTPUT_WAIT_MS).await;
    assert!(
        text.contains("hello-from-bg"),
        "该拿到后台命令的输出，实际：{text:?}"
    );
}

/// ⭐⭐ **增量语义**：第二次只拿到新增的（第一次读过的不再给）。
///
/// ## ⚠️ 时序必须精确控制（我第一版写错过）
///
/// 第一版用 `wait_for_output` 等第一次读 —— 但那个 helper 会**一直等到进程退出**，
/// 于是把 `second-part` 也一起读走了，第二次自然是空。
///
/// ⇒ 正确做法：用 **UI 的只读接口**探「A 到了没」（它不消耗 agent 游标），
/// 到了就让 agent 读一次；然后再等 B 到，再读。
///
/// 这也顺带又验了一遍双游标：探路用的是 UI 接口，agent 的内容一点没少。
#[tokio::test]
async fn process_output_is_incremental() {
    let (_d, scope) = setup();
    // 中间 sleep 2 秒 —— 足够我们「在 B 输出之前先读掉 A」
    let id_str = start_background_async(
        scope,
        "test-agent",
        "echo first-part; sleep 2; echo second-part",
    )
    .await;
    let id: legion_core::processes::ProcessId = id_str.parse().expect("id 形状该对");

    // ① 等 A 到达（用只读接口探，**不消耗** agent 游标）
    wait_until_snapshot_contains(&id, "first-part").await;

    // ② agent 读第一次 —— 此刻 B 还没输出
    let out1 = call(
        &ProcessOutputTool::new(Some("test-agent")),
        serde_json::json!({ "id": id_str }),
    )
    .await;
    let t1 = out1["pending"].as_str().unwrap_or("");
    assert!(t1.contains("first-part"), "第一次该拿到 first-part：{t1:?}");
    assert!(
        !t1.contains("second-part"),
        "B 还没输出呢，不该在第一次里：{t1:?}"
    );

    // ③ 等 B 到达
    wait_until_snapshot_contains(&id, "second-part").await;

    // ④ 读第二次 —— **不该**再有 A
    let out2 = call(
        &ProcessOutputTool::new(Some("test-agent")),
        serde_json::json!({ "id": id_str }),
    )
    .await;
    let t2 = out2["pending"].as_str().unwrap_or("");
    assert!(
        !t2.contains("first-part"),
        "第一次已经读走的内容不该再给：{t2:?}"
    );
    assert!(
        t2.contains("second-part"),
        "第二次该拿到 second-part：{t2:?}"
    );
}

/// 等 UI 快照里出现某段文本（**只读，不消耗 agent 游标**）。
async fn wait_until_snapshot_contains(id: &legion_core::processes::ProcessId, needle: &str) {
    for _ in 0..120 {
        if let Some(snap) = legion_core::processes::snapshot_output(id) {
            if snap.aggregated.contains(needle) {
                return;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("6 秒内没等到输出 {needle:?}");
}

/// ⭐⭐⚠️ **UI 读快照不消耗 agent 的游标** —— issue §4.4 那条「唯一真会咬人」。
///
/// 顺序刻意是「UI 先看很多次、agent 后读」—— 那正是会出事的顺序。
#[tokio::test]
async fn ui_snapshot_does_not_steal_agent_output() {
    let (_d, scope) = setup();
    let id_str = start_background_async(scope, "test-agent", "echo precious").await;
    let id: legion_core::processes::ProcessId = id_str.parse().expect("id 形状该对");

    // 等输出到达（用 UI 的只读接口探，**不消耗**）
    let mut snap = None;
    for _ in 0..100 {
        if let Some(s) = legion_core::processes::snapshot_output(&id) {
            if s.aggregated.contains("precious") {
                snap = Some(s);
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let snap = snap.expect("5 秒内该收到输出");

    // ⚠️ 反复看 —— 每次都在（这是「只读」的定义）
    for _ in 0..5 {
        let again = legion_core::processes::snapshot_output(&id).expect("该还在表里");
        assert!(
            again.aggregated.contains("precious"),
            "UI 反复看该每次都看得到"
        );
    }
    // ⚠️ **别断言换行符**（Windows CI 抓到的）
    //
    // `echo` 在 Unix 产 `\n`、在 Windows 产 `\r\n`。写死 "precious\n"
    // 就是又一个「假设平台 = Unix」—— 而 CI 现在两个平台都跑。
    //
    // 判据只该是「内容没丢」：
    assert_eq!(
        snap.aggregated.trim(),
        "precious",
        "内容要完整（⚠️ 别断言换行符，两个平台的 echo 不一样）"
    );

    // ⭐ 关键：UI 看了 6 次之后，agent 仍然能完整拿到
    let agent_text = wait_for_output(&id_str, "test-agent", OUTPUT_WAIT_MS).await;
    assert!(
        agent_text.contains("precious"),
        "⚠️ UI 看过了就把 agent 的内容偷走了！agent 拿到：{agent_text:?}"
    );
}

/// 没有新内容时 `pending` 是 **null**，不是空串。
#[tokio::test]
async fn process_output_returns_null_when_no_new_content() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "test-agent", "echo once").await;

    // 先把内容读干净
    let _ = wait_for_output(&id, "test-agent", OUTPUT_WAIT_MS).await;

    // 再读 —— 该是 null
    let out = call(
        &ProcessOutputTool::new(Some("test-agent")),
        serde_json::json!({ "id": id }),
    )
    .await;

    assert_eq!(
        out["pending"],
        serde_json::Value::Null,
        "没新内容该是 null，不是空串：{out}"
    );
}

/// ⚠️ **看不到别人的任务** —— 而且不说「不是你的」（那等于确认存在）。
#[tokio::test]
async fn process_output_refuses_other_agents_tasks() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "owner-agent", "echo secret").await;

    // 换个 agent 去读
    let out = call(
        &ProcessOutputTool::new(Some("intruder")),
        serde_json::json!({ "id": id }),
    )
    .await;

    assert_eq!(out["error"], "no_such_process", "该当成不存在：{out}");
    let msg = out["message"].as_str().unwrap_or("");
    assert!(
        !msg.contains("不是你的") && !msg.contains("无权"),
        "⚠️ 别确认「有这个 id 但你没权限」—— 那本身就是信息泄漏：{msg}"
    );

    stop_by_id(&id);
}

/// ⚠️ id 打错 ⇒ 明确说是 id 的问题（不让 agent 以为「任务没了」）。
#[tokio::test]
async fn process_output_rejects_malformed_id() {
    let (_d, _scope) = setup();
    let out = call(
        &ProcessOutputTool::new(Some("test-agent")),
        serde_json::json!({ "id": "not-a-real-id" }),
    )
    .await;
    assert_eq!(out["error"], "bad_id", "{out}");
}

/// 缺 id 参数 ⇒ 明确的 `missing_id`。
#[tokio::test]
async fn process_output_requires_id() {
    let (_d, _scope) = setup();
    let out = call(
        &ProcessOutputTool::new(Some("test-agent")),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(out["error"], "missing_id", "{out}");
}

/// 没有 agent 身份 ⇒ 拒绝（不能变成「谁都能读」）。
#[tokio::test]
async fn process_output_without_agent_is_refused() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "test-agent", "echo x").await;

    let out = call(
        &ProcessOutputTool::new(None::<String>),
        serde_json::json!({ "id": id }),
    )
    .await;
    assert_eq!(out["error"], "no_agent", "{out}");

    stop_by_id(&id);
}

/// 信封里带 `status` —— agent 读输出时顺便知道「还在跑没」。
#[tokio::test]
async fn process_output_reports_status() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "test-agent", "echo done-now").await;

    let out = wait_for_output_envelope(&id, "test-agent", OUTPUT_WAIT_MS).await;
    assert!(out.get("status").is_some(), "信封里该有 status：{out}");
    assert!(out.get("statusLabel").is_some(), "该有人话的状态：{out}");
}

/// 轮询直到「输出真的搬完了」，返回累积文本。
///
/// ## ⚠️ 判据必须是 `outputComplete`，不是「status 退出了」
///
/// 我第一版用「status 是 exited 且 pending 是 null」判断收工 ——
/// **那是错的**，而且全量并行跑时真的 flaky 了一次（单跑绿）。
///
/// 时序：
///
/// ```text
/// ① 进程退出          → reconcile 把 status 改成 Exited
/// ② 排空线程读到 EOF  → 才把最后一块 push 进来
/// ```
///
/// ①② 之间的窗口里，`status=exited` 且 `pending=null`
/// ⇒ 旧判据认为「收工了」⇒ **最后那块输出丢了**。
///
/// ⇒ 用 `outputComplete`（= 所有排空线程都结束了）。
///
/// ⚠️ 这是**产品接口**存在的理由之一 —— agent 也需要这个信号，
/// 见 `processes::TakenOutput::output_complete` 的文档。
async fn wait_for_output(id: &str, agent: &str, timeout_ms: u64) -> String {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    let mut acc = String::new();
    loop {
        let out = call(
            &ProcessOutputTool::new(Some(agent)),
            serde_json::json!({ "id": id }),
        )
        .await;
        if let Some(s) = out["pending"].as_str() {
            acc.push_str(s);
        }
        // ⭐ 唯一正确判据：输出全部搬完
        if out["outputComplete"].as_bool() == Some(true) {
            return acc;
        }
        if std::time::Instant::now() >= deadline {
            // ⚠️ 超时就是**测试前提没成立**，不能静默返回已累积的部分。
            //
            // 早前这里 `return acc`。后果不是“少拿几个字”，而是**把一个失败
            // 伪装成另一个失败**：`process_output_returns_null_when_no_new_content`
            // 先调本函数“读干净”再断言 `pending` 是 null。Windows 上 5 秒没等完
            // ⇒ 这里满不在乎地返回 ⇒ 下一条断言报“没新内容该是 null”，
            // 把下一个人指向 `pending` 的实现 —— 而那里全对。
            // （#1271：三条无关分支全红在这条上。）
            panic!(
                "等了 {timeout_ms} ms 还没等到 outputComplete —— 测试前提没成立\
                 （已拿到 {} 字节，最后一次信封：{out}）",
                acc.len()
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// 同上，但返回**最后一个**信封（测字段用）。
async fn wait_for_output_envelope(id: &str, agent: &str, timeout_ms: u64) -> serde_json::Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        let out = call(
            &ProcessOutputTool::new(Some(agent)),
            serde_json::json!({ "id": id }),
        )
        .await;
        // ⚠️ 同 `wait_for_output`：判据是 `outputComplete`，不是 status
        if out["outputComplete"].as_bool() == Some(true) {
            return out;
        }
        // ⚠️ 同 `wait_for_output`：超时是**测试前提没成立**，不是“拿到部分也接着测”。
        if std::time::Instant::now() >= deadline {
            panic!("等了 {timeout_ms} ms 还没等到 outputComplete —— 测试前提没成立（最后一次信封：{out}）");
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// ⭐⭐ **进程还在跑时 `outputComplete` 必须是 false。**
///
/// ## 为什么这条必须有
///
/// 上面那些用例都用 `outputComplete == true` 当「收工」判据。
/// 如果实现里把它**恒返回 true**（比如漏了 `pending_drains` 的初始化），
/// 那些用例会**照样绿**（它们只是提前返回了，而输出恰好已经到了）。
///
/// ⇒ 这条锁住「它至少会在跑着的时候说 false」。
///
/// ⚠️ 这是负向断言：它守的是「这个字段不是个摆设」。
#[tokio::test]
async fn output_complete_is_false_while_process_is_running() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "test-agent", "echo started; sleep 30").await;

    // 立刻查 —— 进程还在睡，输出不可能「搬完」
    let out = call(
        &ProcessOutputTool::new(Some("test-agent")),
        serde_json::json!({ "id": id }),
    )
    .await;

    assert_eq!(
        out["outputComplete"], false,
        "⚠️ 进程还在跑（sleep 30）时不该说输出搬完了：{out}"
    );

    stop_by_id(&id);
}

// ══════════════════════════════════════════════════════════════
//  process_stop —— 停掉后台任务（issue #495 阶段 ④）
// ══════════════════════════════════════════════════════════════

use legion_ides::process_tools::ProcessStopTool;

/// ⭐⭐ **端到端：停掉一个后台任务，它真的不在了。**
#[tokio::test]
async fn process_stop_kills_the_background_task() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "test-agent", "sleep 30").await;

    let out = call(
        &ProcessStopTool::new(Some("test-agent")),
        serde_json::json!({ "id": id }),
    )
    .await;

    // ⚠️ `ProcessStatus` 序列化成 `{"state":"killed"}`（不是裸字符串）
    assert_eq!(out["status"]["state"], "killed", "该是 killed：{out}");
    assert_eq!(out["id"], id.as_str());
    assert_eq!(out["statusLabel"], "已停止", "给人看的那句也要对：{out}");

    // ⚠️ 停完之后**行还在**（阶段 ④ 改的：留给 agent 读最后一段输出）
    let pid: legion_core::processes::ProcessId = id.parse().expect("id 形状该对");
    let row = legion_core::processes::get(&pid).expect("停掉之后行该还在");
    assert_eq!(row.status, legion_core::processes::ProcessStatus::Killed);
}

/// ⭐ **杀的是整棵树，不只是 `sh`。**
///
/// `sh -c 'sleep 300 &'` —— sleep 是 sh 的**孙**进程。
/// 只杀直接子进程的话它会变孤儿继续睡 300 秒，而且我们再也管不到它。
#[tokio::test]
async fn process_stop_kills_the_whole_tree() {
    let (_d, scope) = setup();
    let dir = tempfile::tempdir().expect("临时目录");
    let pid_file = dir.path().join("grandchild.pid");

    // ⚠️ 复用已有的跨平台命令构造器（POSIX / pwsh 各一份），别自己拼 `sh -c`
    //    —— 那个在 Windows 上根本没有 `sh`，测试会红成「命令没跑起来」，
    //    看起来像「整树杀没生效」。
    //
    // ⚠️ 路径必须**转成正斜杠**：`display()` 在 Windows 上给 `C:\Users\...`，
    //    而在 shell 里反斜杠是转义符（`\U` / `\c` 会被吃掉）⇒ 文件写不出来。
    let pid_path = pid_file.display().to_string().replace('\\', "/");
    let cmd = cmd_background_sleeper(&pid_path);
    let id = start_background_async(scope, "test-agent", &cmd).await;

    // 等孙进程把 pid 写出来
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Ok(s) = std::fs::read_to_string(&pid_file) {
            if !s.trim().is_empty() {
                break;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "10 秒内孙进程没写出 pid —— 命令根本没跑起来"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    call(
        &ProcessStopTool::new(Some("test-agent")),
        serde_json::json!({ "id": id }),
    )
    .await;

    let pid: i32 = std::fs::read_to_string(&pid_file)
        .expect("pid 文件该在")
        .trim()
        .parse()
        .expect("pid 该是数字");

    // ⚠️ 等孙进程真的消失 —— **轮询到总超时**，不是固定 sleep 一次就判（#1016）
    let (dead, state, waited) = await_process_gone(pid, std::time::Duration::from_secs(10)).await;

    // ⚠️⚠️ 判定必须看**进程状态**，不能只看「在不在」（#479 的教训）：
    //    SIGKILL 之后父进程已死 ⇒ 它被挂到 PID 1 名下，容器里未必及时回收
    //    ⇒ 僵尸在 `ps` 里**还看得见**，`kill -0` 也返回成功。
    //
    // ⚠️ 用本文件已有的 `process_state`（Unix `ps` / Windows `tasklist`）——
    //    别在这儿再写一份平台分支（那是第二个事实源）。
    assert!(
        dead,
        "⚠️ 孙进程（pid {pid}）还活着，状态 {state:?}（轮询等了 {waited:?}）—— 整树杀没生效"
    );
}

/// ⚠️ **别人的任务停不了**，而且不能泄漏「有这么个 id」。
#[tokio::test]
async fn process_stop_cannot_touch_another_agents_task() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "test-agent", "sleep 30").await;

    let out = call(
        // ⚠️ 换个身份来停
        &ProcessStopTool::new(Some("intruder")),
        serde_json::json!({ "id": id }),
    )
    .await;

    assert_eq!(
        out["error"], "no_such_process",
        "⚠️ 要说「没有这个任务」，不能说「不是你的」（那等于确认了它存在）：{out}"
    );

    // ⭐ 关键：那个任务**必须还活着** —— 拒绝不能是「先杀了再拒绝」
    let pid: legion_core::processes::ProcessId = id.parse().expect("id 形状该对");
    let row = legion_core::processes::get(&pid).expect("该还在");
    assert!(
        !row.status.is_terminal(),
        "⚠️ 越权那次调用把它杀了 —— 判归属必须在 kill 之前：{:?}",
        row.status
    );

    stop_by_id(&id);
}

/// 没有 agent 身份 ⇒ 明确拒绝（不是「谁都能停」）。
#[tokio::test]
async fn process_stop_refuses_without_agent_identity() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "test-agent", "sleep 30").await;

    let out = call(
        &ProcessStopTool::new(None::<String>),
        serde_json::json!({ "id": id }),
    )
    .await;

    assert_eq!(out["error"], "no_agent", "该说不知道你是谁：{out}");
    stop_by_id(&id);
}

/// id 不存在 / 形状不对 —— 两种都要说清是哪种。
#[tokio::test]
async fn process_stop_reports_bad_and_missing_ids() {
    let (_d, _scope) = setup();

    // 形状不对
    let out = call(
        &ProcessStopTool::new(Some("test-agent")),
        serde_json::json!({ "id": "not-an-id" }),
    )
    .await;
    assert_eq!(out["error"], "bad_id", "该说是 id 形状的问题：{out}");

    // 形状对但不存在
    let out = call(
        &ProcessStopTool::new(Some("test-agent")),
        serde_json::json!({ "id": "proc_9999999" }),
    )
    .await;
    assert_eq!(out["error"], "no_such_process", "该说没有这个任务：{out}");

    // 连 id 都没给
    let out = call(
        &ProcessStopTool::new(Some("test-agent")),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(out["error"], "missing_id", "该说缺参数：{out}");
}

// ══════════════════════════════════════════════════════════════
//  process_list —— 列出自己的后台任务（issue #495 §五 ① 的验收判据）
// ══════════════════════════════════════════════════════════════
//
// ## 为什么这一节每个用例都用**自己独有的 agent 名**
//
// 进程表是进程内全局的（不落库，见 processes 模块文档），而 `cargo test`
// 是并行跑的。别的用例用 "test-agent" 起的后台任务会出现在 `list()` 里 ——
// 用共用名字的话，「只该看到我这一条」随时会红。
//
// ⚠️ 这不是「为了好写测试」放宽判据：判据本来就是「按归属过滤」，
//    那就得给每个用例一个不跟别人交叉的归属。
//
// 也因此这一节**不需要** `TEST_SERIAL` 那把锁 —— 那把锁是给「造表状态」
// 的用例的，这里的用例只读自己名下那一条。

use legion_ides::process_tools::ProcessListTool;

/// 每个用例一个不跟别人撞的 agent 名。
fn list_agent(tag: &str) -> String {
    format!("list-agent-{}-{tag}", std::process::id())
}

/// 等一个任务真的结束。
///
/// ⚠️ 判据是**对账之后**的 status（`processes::get` 内部会 reconcile），
/// 不是我们自己记的账 —— 否则这里「等到了」，agent 那边看到的还是 Running。
async fn wait_until_terminal(id: &str, timeout_ms: u64) {
    let pid: legion_core::processes::ProcessId = id.parse().expect("id 形状该对");
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        let row =
            legion_core::processes::get(&pid).unwrap_or_else(|| panic!("任务 {id} 从表里消失了"));
        if row.status.is_terminal() {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{timeout_ms}ms 内 {id} 没结束"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// ⭐⭐ **端到端：起了任务，`process_list` 能把它找回来。**
///
/// 这就是 §五 ① 的验收判据原文 ——「`process_list` 能看到它」。
#[tokio::test]
async fn process_list_shows_my_background_task() {
    let (_d, scope) = setup();
    let agent = list_agent("shows");
    let id = start_background_async(scope, &agent, "sleep 30").await;

    let out = call(&ProcessListTool::new(Some(agent)), serde_json::json!({})).await;

    assert_eq!(out["count"], 1, "该看到自己那一条：{out}");
    assert_eq!(out["runningCount"], 1, "{out}");
    assert_eq!(out["tasks"][0]["id"], id.as_str(), "{out}");
    // ⚠️ `ProcessStatus` 序列化成 `{"state":"running"}`，不是裸字符串
    assert_eq!(out["tasks"][0]["status"]["state"], "running", "{out}");
    assert_eq!(out["tasks"][0]["statusLabel"], "运行中", "{out}");
    assert_eq!(out["tasks"][0]["kindLabel"], "命令", "{out}");
    assert!(
        out["tasks"][0]["pid"].as_u64().is_some(),
        "pid 该带上（对账用）：{out}"
    );
    // 完整命令 —— id 丢了之后，这是重新认出这个任务最硬的线索
    assert_eq!(out["tasks"][0]["command"], "sleep 30", "{out}");

    stop_by_id(&id);
}

/// ⚠️ **看不到别人的任务**，而且整个信封里不能漏出别人的 id。
#[tokio::test]
async fn process_list_cannot_see_another_agents_task() {
    let (_d, scope) = setup();
    let mine = list_agent("hide-mine");
    let other = list_agent("hide-other");

    let other_id = start_background_async(scope, &other, "sleep 30").await;

    let out = call(&ProcessListTool::new(Some(mine)), serde_json::json!({})).await;

    assert_eq!(out["count"], 0, "⚠️ 看到了别人的任务：{out}");
    assert!(
        !out.to_string().contains(&other_id),
        "⚠️ 别人的 id 从信封里泄漏了（等于确认「有这么个任务」）：{out}"
    );

    stop_by_id(&other_id);
}

/// 默认**不列已结束的**，但必须**说出来有几个** —— 静默丢信息是这里最容易犯的错。
#[tokio::test]
async fn process_list_hides_finished_but_says_how_many() {
    let (_d, scope) = setup();
    let agent = list_agent("finished");
    let running_id = start_background_async(scope.clone(), &agent, "sleep 30").await;
    let done_id = start_background_async(scope, &agent, "echo done").await;

    wait_until_terminal(&done_id, 10_000).await;

    // ── 默认：只列还在跑的，但要把藏了几个说出来 ──
    let out = call(
        &ProcessListTool::new(Some(agent.clone())),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(out["count"], 1, "默认只列还在跑的：{out}");
    assert_eq!(
        out["finishedHidden"].as_u64(),
        Some(1),
        "⚠️ 藏了已结束的却不说，agent 就以为它凭空消失了：{out}"
    );
    assert!(
        out["hint"].is_string(),
        "要说清怎么办（includeFinished）：{out}"
    );

    // ── includeFinished：两条都在 ──
    let all = call(
        &ProcessListTool::new(Some(agent.clone())),
        serde_json::json!({ "includeFinished": true }),
    )
    .await;
    assert_eq!(all["count"], 2, "{all}");
    assert_eq!(all["runningCount"], 1, "{all}");
    let ids: Vec<&str> = all["tasks"]
        .as_array()
        .expect("tasks 该是数组")
        .iter()
        .filter_map(|t| t["id"].as_str())
        .collect();
    assert!(ids.contains(&done_id.as_str()), "已结束的也该列出来：{all}");
    assert!(
        all["finishedHidden"].is_null(),
        "都列出来了就不该再喊「还藏着 N 个」：{all}"
    );

    stop_by_id(&running_id);
}

/// 一个全新的 agent ⇒ 空列表 + 一句「怎么起一个」（**不是报错**）。
#[tokio::test]
async fn process_list_is_empty_and_says_how_to_start_one() {
    let (_d, _scope) = setup();
    let agent = list_agent("empty");

    let out = call(&ProcessListTool::new(Some(agent)), serde_json::json!({})).await;

    assert_eq!(out["count"], 0, "{out}");
    assert_eq!(out["runningCount"], 0, "{out}");
    assert!(
        out["tasks"].as_array().expect("tasks 该是数组").is_empty(),
        "{out}"
    );
    assert!(out["note"].is_string(), "空的时候该说一句怎么办：{out}");
    // ⚠️ 空是**正常结果**，不是错误
    assert!(out["error"].is_null(), "空列表不该是 error：{out}");
}

/// 没有 agent 身份 ⇒ 明确拒绝（不是「谁都能看全表」）。
#[tokio::test]
async fn process_list_refuses_without_agent_identity() {
    let (_d, _scope) = setup();

    let out = call(&ProcessListTool::new(None::<String>), serde_json::json!({})).await;

    assert_eq!(out["error"], "no_agent", "该说不知道你是谁：{out}");
}

// ══════════════════════════════════════════════════════════════
//  git 身份注入（issue #518）
// ══════════════════════════════════════════════════════════════
//
// ## 为什么这一节必须**两种形态各一条**
//
// `BashTool` 有两个 spawn 点：后台（`std::process::Command`）和前台
// （`tokio::process::Command`）。**只改一个不会报错** —— 那个形态的
// 提交静默还是「邓煊」，另一种形态的测试照样绿。
//
// ⇒ 两条注入测试各守一个 spawn 点，漏一处就有一半红。
//
// ## ⚠️ 为什么判据用 `git var` / `git cat-file`，不用 `git log --format`
//
// `git log --format='%an'` 里的 `%` 在 **cmd 家族**里会被当环境变量展开
// （`%an` ⇒ 空）。那会红成「名字是空的」，看起来像注入没生效，
// 其实是命令方言问题 —— 正是 #491 那类假信号。
//
// 这两个命令**没有任何特殊字符**，三个 shell 家族跑起来一模一样。

/// 前台形态：injected。
///
/// 守的是 `BashTool::call` 里那个 `tokio::process::Command` 的 spawn 点。
#[tokio::test]
async fn bash_foreground_injects_git_identity() {
    let (_d, scope) = setup();

    let out = call(
        &BashTool::new(scope).with_agent("test-agent"),
        serde_json::json!({ "command": "git var GIT_AUTHOR_IDENT" }),
    )
    .await;

    assert_eq!(out["exitCode"], 0, "命令没跑成：{out}");
    let stdout = out["stdout"].as_str().unwrap_or("");
    assert!(
        stdout.contains("test-agent <test-agent@legion.local>"),
        "⚠️ 前台 spawn 点没注入 git 身份 —— {stdout:?}（该看到 test-agent <test-agent@legion.local>）"
    );
}

/// 后台形态：injected。
///
/// 守的是 `BashTool::spawn_background` 里那个 `std::process::Command` 的 spawn 点。
#[tokio::test]
async fn bash_background_injects_git_identity() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "git-id-bg-agent", "git var GIT_AUTHOR_IDENT").await;

    let text = wait_for_output(&id, "git-id-bg-agent", OUTPUT_WAIT_MS).await;

    assert!(
        text.contains("git-id-bg-agent <git-id-bg-agent@legion.local>"),
        "⚠️ 后台 spawn 点没注入 git 身份 —— {text:?}"
    );
}

/// ⭐⭐ **配了 `git_email` ⇒ 子进程看到的确实是那个邮箱**（前台 spawn 点）。
///
/// ## 为什么不靠 `git_identity_ops` 的单测就够
///
/// 单测证明「决定要设什么」对。它**不证明**那个决定真的落到了子进程的
/// 环境块里 —— 中间还隔着 `with_git_email` → 字段 → `apply_git_identity`
/// → `cmd.env()` 四段。任何一段断了，单测照样绿，提交默默回落到
/// `@legion.local`（Gitea 上 = 未关联）。
///
/// 这是「能力存在 ≠ 能力可见」的同形状问题：字段在那儿，没接线。
#[tokio::test]
async fn bash_foreground_uses_configured_git_email() {
    let (_d, scope) = setup();

    let out = call(
        &BashTool::new(scope)
            .with_agent("pax")
            .with_git_email("tckm_paxc@configured.test"),
        serde_json::json!({ "command": "git var GIT_AUTHOR_IDENT" }),
    )
    .await;

    assert_eq!(out["exitCode"], 0, "命令没跑成：{out}");
    let stdout = out["stdout"].as_str().unwrap_or("");
    assert!(
        stdout.contains("pax <tckm_paxc@configured.test>"),
        "⚠️ 配了 git_email 但前台 spawn 点用的不是它 —— {stdout}\
         该看到 `pax <tckm_paxc@configured.test>`\n\
         （若看到 `pax@legion.local` ⇒ 字段没接到 apply_git_identity；\
         若看到别的 ⇒ 命令里的覆盖优先了）"
    );
    assert!(
        !stdout.contains("@legion.local"),
        "⚠️ 配了 git_email 却还注入了 @legion.local —— {stdout:?}"
    );
}

/// ⭐⭐ 同上，但守**后台** spawn 点（`std::process::Command`）。
///
/// ⚠️ 两个 spawn 点各一条：只接过一个不会报错，那个形态的提交静默回落。
#[tokio::test]
async fn bash_background_uses_configured_git_email() {
    let (_d, scope) = setup();

    let out = call(
        &BashTool::new(scope)
            .with_agent("git-id-bg-pax")
            .with_git_email("tckm_paxc@configured.test"),
        serde_json::json!({
            "command": "git var GIT_AUTHOR_IDENT",
            "background": true
        }),
    )
    .await;
    let id = out["id"]
        .as_str()
        .unwrap_or_else(|| panic!("后台没返回 id：{out}"))
        .to_string();

    let text = wait_for_output(&id, "git-id-bg-pax", OUTPUT_WAIT_MS).await;

    assert!(
        text.contains("git-id-bg-pax <tckm_paxc@configured.test>"),
        "⚠️ 配了 git_email 但后台 spawn 点用的不是它 —— {text:?}"
    );
    assert!(
        !text.contains("@legion.local"),
        "⚠️ 配了 git_email 却还注入了 @legion.local —— {text:?}"
    );
}

/// ⭐⭐ **端到端：凭据归属真的进了子进程的 git 配置**（#848）。
///
/// ## 为什么不靠 `git_identity_ops` 的单测就够
///
/// 单测只证明「决定要注什么」对。它**不证明**那串 `GIT_CONFIG_*` 真的
/// 落到了子进程环境块里 —— 中间隔着 `with_git_username` → 字段 →
/// `apply_git_identity` → `cmd.env()` 四段。断一处单测照样绿而凭据静默借人。
///
/// ## 判据用 `git config --get` 而不是 `echo $GIT_CONFIG_KEY_0`
///
/// 后者只能证明「环境变量存在」，证明不了「git 认它」。
/// `git config --get` 是让 **git 自己**按那套 `COUNT`/`KEY_n`/`VALUE_n`
/// 协议解析一遍 —— 那才是被测物（丢了 `COUNT` 就会 exit 1）。
#[tokio::test]
async fn bash_injects_credential_username_into_the_host_segment() {
    let (_d, scope) = setup();
    let tool = BashTool::new(scope)
        .with_agent("pax")
        .with_git_username("tckm.paxc")
        .with_git_remote_base("http://192.168.0.16:3000");

    let out = call(
        &tool,
        serde_json::json!({
            "command": "git config --get \"credential.http://192.168.0.16:3000.username\""
        }),
    )
    .await;
    assert_eq!(out["exitCode"], 0, "git 没看到那条配置：{out}");
    assert_eq!(
        out["stdout"].as_str().unwrap_or("").trim(),
        "tckm.paxc",
        "⚠️ 配了 git_username 但子进程里取不到 —— {out}"
    );

    // ⚠️ 同一次 spawn 里验「关交互」**不存在**（2026-11-27 把那条 `false` 拆了）
    //    —— 它是唯一的自救路径（弹出来输密码），配错时得有地方输。
    let out = call(
        &tool,
        serde_json::json!({ "command": "git config --get credential.interactive" }),
    )
    .await;
    assert_ne!(
        out["exitCode"], 0,
        "`credential.interactive` 不许注 —— 它会把用户自救的唯一入口关掉：{out}"
    );
}

/// ⭐⭐ **没配 `git_username` ⇒ 子进程里什么都看不到**（不配就不碰）。
///
/// ## 为什么不再是「注一个假名让它失败」
///
/// 那是初版写法，被 user 否了：不是每个用户都懂得给 agent 配凭证，
/// 硬拦截等于把这个功能对大多数机器直接废掉。而且那个红**没有读者** ——
/// agent 拿到 `Cannot prompt because user interactivity has been disabled`
/// 看不懂，只会当网络问题重试。
///
/// ⇒ 现在的契约：**不注**（按用户环境本来跑），而且**一句话也不说**。
/// agent 不需要知道、也不需要管这件事 —— push 归用户就是预期行为。
#[tokio::test]
async fn bash_injects_nothing_when_username_is_unconfigured() {
    let (_d, scope) = setup();
    let out = call(
        // 第一次就 clone：下面还要用同一个 scope 跑第二条命令
        &BashTool::new(scope.clone())
            .with_agent("hemo")
            .with_git_remote_base("http://192.168.0.16:3000"),
        serde_json::json!({
            "command": "git config --get \"credential.http://192.168.0.16:3000.username\""
        }),
    )
    .await;

    // ① 没注 ⇒ `git config --get` 查不到，exit 非 0（这正是「什么都没碰」的证据）
    assert_ne!(
        out["exitCode"], 0,
        "半配状态下不许注任何 credential 配置：{out}"
    );
    assert!(
        out.get("warnings").is_none(),
        "根本没这个字段了，更不该凭空冒出来：{out}"
    );

    // ② 真的 push（在临时目录里 ⇒ 立刻 `not a git repository` 退出，
    //    不连网、不弹窗）——同样不许出现任何警告。
    //    ⚠️ 这条是**反向断言**：哪天有人把「你可能借了别人」加回来，
    //    这里会红 —— 那个功能把正确行为（push 归用户）报成了异常。
    let out = call(
        &BashTool::new(scope.clone())
            .with_agent("hemo")
            .with_git_remote_base("http://192.168.0.16:3000"),
        serde_json::json!({ "command": "git push" }),
    )
    .await;
    assert!(
        out.get("warnings").is_none(),
        "没配不是错误（它 = 用用户自己的凭据），不许警告：{out}"
    );
}

/// ⭐ **不碰 git 远程的命令 ⇒ result 里连 `warnings` 字段都不出现**。
///
/// 这是「不妨碍 agent bash」的端到端判据：绝大多数命令是 `ls` / `cargo` /
/// `npm test`，它们不应该凭空多一个字段、多一行黄色噪音。
#[tokio::test]
async fn bash_adds_no_warnings_field_for_non_git_commands() {
    let (_d, scope) = setup();
    let out = call(
        &BashTool::new(scope).with_agent("hemo"),
        serde_json::json!({ "command": "echo hi" }),
    )
    .await;
    assert_eq!(out["exitCode"], 0, "命令本身必须照跑：{out}");
    assert!(
        out.get("warnings").is_none(),
        "不碰 git 的命令不该多出 warnings 字段：{out}"
    );
}

/// ⭐ **后台信封同样没有 `warnings` 字段** —— 两个返回体形状一致。
///
/// ⚠️ 历史：这里原本是 `bash_background_warns_when_unconfigured`。
/// 那条警告已于 2026-11-27 拆除（push 归用户是设计意图，不是异常），
/// 但**两个 spawn 点都要验**这条纪律没变 —— 只改前台、漏后台 = 形状不一致。
#[tokio::test]
async fn bash_background_has_no_warnings_field() {
    let (_d, scope) = setup();
    let out = call(
        &BashTool::new(scope).with_agent("hemo"),
        serde_json::json!({
            // 用 `git remote -v` 而不是真 push：这条也走凭据判定，
            // 但不会真去连网、也不会弹任何东西 —— 测试不该有网络依赖。
            "command": "git remote -v",
            "background": true,
            "notify_after_secs": null
        }),
    )
    .await;
    assert_eq!(out["background"], true, "应该是后台形态：{out}");
    assert!(
        out.get("warnings").is_none(),
        "后台信封也不许有 warnings：{out}"
    );
    assert!(
        out.get("id").is_some(),
        "反空转：信封本身得正常，不然上面那条断言是空转：{out}"
    );

    // ⚠️ 必须收掉这个后台进程 —— 留一个 proc 在表里会污染后面的测试
    stop_by_id(out["id"].as_str().unwrap_or_default());
}

/// ⚠️ **负向：没配 `git_remote_base` ⇒ 不许编一个 host 段出来**。
///
/// 这一格是已知缺口（拼不出段名 ⇒ 连假名都无处可注），但必须锁住
/// 「不许自己造一个 host」—— 那会让行为看着绿而指向一个不存在的地址。
#[tokio::test]
async fn bash_does_not_invent_a_host_segment_without_remote_base() {
    let (_d, scope) = setup();
    let out = call(
        &BashTool::new(scope)
            .with_agent("pax")
            .with_git_username("tckm.paxc"),
        serde_json::json!({
            "command": "git config --get \"credential.http://192.168.0.16:3000.username\""
        }),
    )
    .await;
    assert_ne!(
        out["exitCode"], 0,
        "没配 base 却造出了 host 段 —— 那是编事实：{out}"
    );
}

/// ⭐ **端到端：真的 commit 一次，author 和 committer 都是 agent。**
///
/// 单测证明「env 被设了」，不证明「git 真认了它」。
///
/// ⚠️ 这条同时守一个具体的坑：**只设 `GIT_AUTHOR_*` 不够** ——
/// 那样 `%an` 对了但 `%cn` 还是邓煊。2026-11-15 实测过
/// （干净环境 + 只设 AUTHOR ⇒ committer 是「邓煊」）。
///
/// 判据用 `git cat-file commit HEAD`（读原始 commit 对象）而不是
/// `git log --format` —— 理由见本节开头那个注释。
#[tokio::test]
async fn bash_git_commit_is_attributed_to_the_agent() {
    let (_d, scope) = setup();

    let out = call(
        &BashTool::new(scope).with_agent("e2e-agent"),
        serde_json::json!({
            // ⚠️ `--allow-empty` 而不是真写文件：跨平台稳（不碰编码，
            //    也不用关心 pwsh 的 `>` 写出来是 UTF-16）。
            // ⚠️ 命令里没有 `%` / 单引号 —— 三个 shell 家族通吃。
            // ⚠️ 分隔符按 shell 家族取，不写死 `&&`（PowerShell 5.1 不认，见 #1347）。
            "command": cmd_git_init_commit_and_cat()
        }),
    )
    .await;

    assert_eq!(out["exitCode"], 0, "git 命令没跑成：{out}");
    let stdout = out["stdout"].as_str().unwrap_or("");

    assert!(
        stdout.contains("author e2e-agent <e2e-agent@legion.local>"),
        "⚠️ commit 的 **author** 不是这个 agent：{stdout:?}"
    );
    assert!(
        stdout.contains("committer e2e-agent <e2e-agent@legion.local>"),
        "⚠️ commit 的 **committer** 不是这个 agent —— \
         是不是只注入了 GIT_AUTHOR_* 没注入 GIT_COMMITTER_*？：{stdout:?}"
    );
}

/// 命令里显式写的身份**仍然能盖掉**注入（注入不是锁死）。
///
/// 这是「无条件注入」这个取舍成立的前提：想临时换身份的人有路可走。
#[tokio::test]
async fn bash_git_identity_can_be_overridden_by_the_command() {
    let (_d, scope) = setup();

    // ⚠️ `env VAR=... cmd` 前缀是 POSIX 语法，所以按家族分。
    //    `shell_family()` 是本文件已有的真相源（#491 立的）——
    //    这里不写第二套 `cfg!(windows)`。
    let command = match shell_family() {
        ShellFamily::Posix => "GIT_AUTHOR_NAME=someone-else GIT_AUTHOR_EMAIL=x@y.z git var GIT_AUTHOR_IDENT",
        ShellFamily::PowerShell => {
            "$env:GIT_AUTHOR_NAME='someone-else'; $env:GIT_AUTHOR_EMAIL='x@y.z'; git var GIT_AUTHOR_IDENT"
        }
        // ⚠️ cmd 家族：`set VAR=x&&` 用 `&&` 连，且 **`set` 后面那个空格
        //    会进变量值**（`set X=1 && ...` ⇒ 值是 `1 `）—— 所以写 `set X=1&&`。
        //
        // ⚠️ **这一支没在本机验过**（macOS 上没有 cmd）。
        //    实际上也走不到：legion 在 Windows 上探测到的是 pwsh，
        //    cmd 要显式 `LEGION_SHELL_BACKEND` 才会走（#491 的口径）。
        //    真走到这里而语法错了，这条测试会红在 cmd 环境的 CI 上 —— 比静默跳过好。
        ShellFamily::Cmd => {
            "set GIT_AUTHOR_NAME=someone-else&& set GIT_AUTHOR_EMAIL=x@y.z&& git var GIT_AUTHOR_IDENT"
        }
    };

    let out = call(
        &BashTool::new(scope).with_agent("test-agent"),
        serde_json::json!({ "command": command }),
    )
    .await;

    assert_eq!(out["exitCode"], 0, "命令没跑成：{out}");
    let stdout = out["stdout"].as_str().unwrap_or("");
    assert!(
        stdout.contains("someone-else <x@y.z>"),
        "⚠️ 命令里显式设的身份被注入盖掉了 —— 注入**不该**锁死：{stdout:?}"
    );
    assert!(
        !stdout.contains("test-agent"),
        "⚠️ 注入赢了命令 —— 那 agent 就没法临时换身份了：{stdout:?}"
    );
}

/// 没有 agent 身份（测试 / 探针）⇒ **不注入任何身份**。
///
/// 不是漏洞，是诚实：不知道是谁就不编一个。宁可让 git 自己回落（或自己报错），
/// 也不冒充一个身份。
///
/// ## ⚠️⚠️ 2026-11-16：「什么都不做」变成了「把那四个变量清掉」
///
/// 这条测试原来在**本地必然红**（不是 flaky），根因是：
///
/// > 子进程会**继承父进程的环境块**。在 legion 进程里跑 `cargo test` 时，
/// > legion 自己就给进程注入了 `GIT_AUTHOR_NAME=t2` / `GIT_AUTHOR_EMAIL=t2@legion.local`
/// > ⇒ 子进程继承它们 ⇒ git 读到它们 ⇒ 这条断言「不能有 `@legion.local`」就必然失败。
///
/// 不止我一个人碰到（其他人跑也红）。而「带 `env -u GIT_AUTHOR_NAME -u ...` 跑测试」
/// 是**加一个会忘的手动步骤**，正是我们要避免的那类方案。
///
/// ⇒ 修在**产品侧**：`git_identity_ops(None)` 现在返回四个 `Remove`，
/// 两个 spawn 点都执行它们。于是不管父环境有什么脏值，子进程看到的都是干净的。
///
/// 这个修法还顺带纠正了一个语义问题：「不知道是谁」时让环境里一个**不知道哪来的值**
/// 静默生效，**那也是冒充** —— 只是冒充的不是我们编的。
///
/// 判据（现在这条测试验的就是这两个）：
/// 1. 输出里不能有 `@legion.local`（**不管环境多脏**，不需要 `env -u`）
/// 2. 不能断言 `exitCode == 0`（见下面那张表）
///
/// ## ⚠️⚠️ 这条测试的判据不能是 `exitCode == 0`（2026-11-15 CI 抓到的）
///
/// 第一版就是这么写的，macOS 上绿，**Linux CI 红**：
///
/// ```
/// exitCode: 128
/// stderr: "Author identity unknown ...
///          fatal: unable to auto-detect email address (got 'root@d5124d5af68f.(none)')"
/// ```
///
/// 原因：**三个平台对「没配身份」的反应不一样** ——
///
/// | 平台 | 无注入时 git 怎么办 |
/// |---|---|
/// | macOS | GECOS 有「邓煊」⇒ 给出一个身份 |
/// | Linux 容器 root | **没有 GECOS** ⇒ 直接报错 exit 128 |
/// | Windows | USERNAME 兜底 ⇒ 给出一个身份 |
///
/// 我第一版把「git 总能给出个身份」当成了通用事实 —— 那只是 **macOS 的事实**。
///
/// ⇒ 真正的判据是「**不管它怎么兜底，我们都没冒充**」：
/// 输出里不能出现 `@legion.local`。**成功失败都成立。**
#[tokio::test]
async fn bash_without_agent_identity_does_not_inject() {
    let (_d, scope) = setup();

    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": "git var GIT_AUTHOR_IDENT" }),
    )
    .await;

    // ⚠️ **不断言 exitCode** —— 见上面那张表：没 GECOS 的环境里 git 会直接失败，
    //    那也是「没注入」的正确表现。
    let stdout = out["stdout"].as_str().unwrap_or("");
    let stderr = out["stderr"].as_str().unwrap_or("");

    assert!(
        !stdout.contains("@legion.local"),
        "⚠️ 没有 agent 身份却注入了 —— 那是在冒充一个不知道是谁的身份：{out}"
    );
    assert!(
        !stderr.contains("@legion.local"),
        "⚠️ 没有 agent 身份却注入了（出现在 stderr）：{out}"
    );
}

// ─────────────────────────────────────────────────────────────────────────
// 「别用 sleep 等后台任务」—— 两条 hint 的闸门（煊 11-16 提出）
// ─────────────────────────────────────────────────────────────────────────
//
// # 为什么钉在 hint 上，而不是工具描述上
//
// 煊的原话：**「参数不读，但 tool result 的 hint 他肯定会注意」**。
//
// 实测也是这样：agent 拿到 `id` 之后，默认反应是 `sleep` 一下再回来取输出
// —— 因为训练数据里其它 agent 工具的后台任务全是这么等的。它不会去重读
// `bash` 的参数描述，但**自己刚拿到的返回值**它一定会看。
//
// 而那个 sleep **结构上等不到**：通知走 `submit()` 排队，要等这一轮结束
// 才进来。在 turn 里 sleep 等它，永远白等。
//
// ⇒ 光在 desc 里写不够（desc 是常驻成本，也只能写薄薄几句），
//    必须在**它正在做这件事的当下**说。

/// ⭐ **后台信封必须告诉 agent「跑完会通知你、别 sleep 等」**。
///
/// ⚠️ 还钉了**顺序**：重点必须先出现。agent 读信封时注意力递减，
/// 把「会通知你」放在「输出用 process_output 取」后面，等于没说。
#[tokio::test]
async fn bash_background_note_says_it_will_be_notified() {
    let (_d, scope) = setup();
    let out = call(
        &bash_with_agent(scope, "test-agent"),
        serde_json::json!({ "command": "sleep 30", "background": true }),
    )
    .await;

    let note = out["hint"].as_str().unwrap_or("");
    assert!(
        !note.is_empty(),
        "后台信封没有 `hint` —— agent 拿到 id 之后没有任何指引，\
         只会按训练先验去 sleep 等一个结构上等不到的通知：{out}"
    );
    assert!(
        note.contains("通知"),
        "note 里没提「通知」—— 通知链路（#495 阶段 ④）是装着的，\
         但 agent 读不到就等于没有，它只会 sleep 去等一个结构上等不到的东西。note 是：{note}"
    );
    assert!(
        note.contains("sleep"),
        "note 里没提 `sleep` —— 只说「会通知」不够，得把 agent 的默认反应\
         （sleep 完再查一次）明确否掉。note 是：{note}"
    );

    // ⚠️ 顺序：先讲「会通知你」，再提「输出怎么取」
    let pos_notice = note.find("通知").expect("上面刚断言过");
    let pos_output = note.find("process_output").expect("note 该说清输出怎么取");
    assert!(
        pos_notice < pos_output,
        "「会通知你」排在了「输出用 process_output 取」后面 —— \
         顺序就是重点（注意力递减），最重要的话必须最先读到。note 是：{note}"
    );

    if let Some(id) = out["id"].as_str() {
        stop_by_id(id);
    }
}

/// ⭐ **任务还在跑时调 `process_output`，信封要泼一盆冷水**。
///
/// 这个时机最准：agent 调这个工具的那一刻，就是它拿它当「sleep 完再查一次」用。
#[tokio::test]
async fn process_output_hints_against_polling_while_still_running() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "test-agent", "sleep 30").await;

    let out = call(
        &ProcessOutputTool::new(Some("test-agent")),
        serde_json::json!({ "id": id }),
    )
    .await;

    let hint = out["hint"]
        .as_str()
        .unwrap_or_else(|| panic!("任务还在跑，信封就该带 hint（别让它轮询）：{out}"));
    assert!(
        hint.contains("通知"),
        "hint 里没提「通知」—— 得告诉它「跑完会叫你」，否则它只会继续睡。hint 是：{hint}"
    );
    assert!(
        hint.contains("sleep"),
        "hint 里没提 `sleep` —— 得明确否掉它的默认反应。hint 是：{hint}"
    );

    stop_by_id(&id);
}

/// ⚠️ **已经结束了就别再带这条 hint** —— 恒带就是噪音。
///
/// 判据用 `outputComplete`（跟 `wait_for_output_envelope` 一致）：
/// 输出搬完 ⇒ 进程已终态 ⇒ 这时不该再说「还在跑」。
#[tokio::test]
async fn process_output_drops_the_polling_hint_once_finished() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "test-agent", "echo done").await;

    let out = wait_for_output_envelope(&id, "test-agent", OUTPUT_WAIT_MS).await;
    assert_eq!(
        out["outputComplete"].as_bool(),
        Some(true),
        "5 秒内没搬完输出，这条测试的前提没成立：{out}"
    );
    assert!(
        out.get("hint").is_none() || out["hint"].is_null(),
        "任务都结束了还在说「还在跑、别轮询」—— 恒带就是噪音：{out}"
    );
}

// ══════════════════════════════════════════════════════════════
//  「跑太久」告警 —— 参数解析 + 可发现性（issue #692）
// ══════════════════════════════════════════════════════════════
//
// 这里钉的是**可发现性**那一半：信封 `hint` 里说了这件事
// （否则跟 #608 一样：机制做了，但 agent 读不到）。
//
// 参数解析（`null` / `0` / 没给 的语义）在 `fs_tools.rs` 的
// `notify_after_args_tests` 里 —— 那是纯函数，能确定性地验。

/// ⭐ **信封 hint 必须提到「跑太久会叫你」**。
///
/// ## ⚠️ 这是 #608 的账
///
/// 那个能力（结束通知）做完了，但 agent 读不到 —— 闲置了两天，
/// 所有 agent 都在拿 `sleep` 干等。这次同一个坑不能再踩。
///
/// 落点选信封 hint，理由跟 #608 一样：**agent 拿到 id 的同一刻**，
/// 它一定会读这段；参数描述它可能永远不打开。
#[tokio::test]
async fn bash_background_hint_mentions_the_stall_notice() {
    let (_d, scope) = setup();
    let out = call(
        &bash_with_agent(scope, "test-agent"),
        serde_json::json!({ "command": "sleep 30", "background": true }),
    )
    .await;

    let hint = out["hint"].as_str().unwrap_or("");
    assert!(
        hint.contains("太久") || hint.contains("跑太久"),
        "信封 hint 里没提「跑太久会叫你」—— 这就是 #608 那个坑又踩一遍：\
         机制做完了但 agent 读不到，等于没有。hint 是：{hint}"
    );
    assert!(
        hint.contains("notify_after_secs"),
        "hint 里没给参数名 —— agent 想关掉的时候不知道该写什么。hint 是：{hint}"
    );

    if let Some(id) = out["id"].as_str() {
        stop_by_id(id);
    }
}

/// ⭐ **任务还在跑时调 `process_output`，hint 也要提「跑太久会叫你」**（#692）。
///
/// ## ⚠️ 为什么这个时刻特别重要
///
/// agent 调 `process_output` 的那一刻，问的恰好是
/// **「它跑了这么久了还没完，要不要管」** —— 而这句话正好回答那个疑问。
/// 这是它**正在做的事**的返回值，比任何描述页都更可能被读到。
#[tokio::test]
async fn process_output_hint_mentions_the_stall_notice() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "test-agent", "sleep 30").await;

    let out = call(
        &ProcessOutputTool::new(Some("test-agent")),
        serde_json::json!({ "id": id }),
    )
    .await;

    let hint = out["hint"].as_str().unwrap_or("");
    assert!(
        hint.contains("太久"),
        "还在跑的时候 hint 里没提「跑太久会叫你」—— agent 这一刻问的恰好是\
         「它跑这么久还没完要不要管」，而这句话正好回答它。hint 是：{hint}"
    );
    assert!(
        hint.contains("kill"),
        "hint 里没说「不会 kill 它」—— agent 会以为跑太久就被平台杀掉了。hint 是：{hint}"
    );

    stop_by_id(&id);
}

// ══════════════════════════════════════════════════════════════
//  子进程的 stdin 必须是 EOF（issue #709）
// ══════════════════════════════════════════════════════════════
//
// ## 这条守的是什么
//
// 不显式设 `.stdin()` ⇒ 子进程**继承父进程的 stdin**。如果父进程
// （legion 壳）从终端启动，那个 stdin 是一个**开着等输入的控制台**：
//
//   一条缺必选参数的命令去读 stdin → 没人敲字 → 干等到工具超时
//
// 实测（tckm.paxc 报的）：一条 1 秒的收工检查跑了 **96.8 秒**，
// 而且 `ok: true` —— 「看着没坏、只是慢」是这类 bug 的全部价值。
//
// ## ⚠️ 这条闸门的**局限**（必须写清楚，免得下一个人以为验过了）
//
// 它测的是「**会读 stdin 的命令能不能立刻拿到 EOF**」。
//
// - 如果跑测试的进程 stdin **本身就是 EOF**（CI 上常见），
//   那么**修复前它也会绿** ⇒ 这条是**必要不充分**的闸门。
// - 它真正的价值在**真机**：用户在终端里跑起来的 legion，stdin 是控制台。
//
// ⇒ 所以另配了一条**结构闸门**（`spawn.rs` 那个），那个才是可靠的那一半。
// 两条一起才完整：结构闸门保证「写了」，行为闸门保证「写了真的管用」
// —— **但后者只在真终端下成立**：无控制台 stdin 时它恒绿，实测见
// `a_command_reading_stdin_gets_eof_immediately` 的 docstring（2026-11-26 双负向验证）。

/// 一条**会读 stdin 直到 EOF** 的命令，按产品实际用的方言写。
///
/// 三个家族各一句，语义完全一样：**把 stdin 读到结尾**。
///
/// ⚠️ 方言从 [`shell_family`] 取（那是本文件已经在用的、跟产品同一个
/// 事实源），**不写 `cfg!(windows)`** —— 那等于给测试开第二个事实源
/// （#491 的教训：产品换候选链它会再红一次，而那次红是测试的错）。
fn reads_stdin_command() -> &'static str {
    match shell_family() {
        // PowerShell：直接读满 —— 比依赖「裸 echo 会报缺必选参数」更彻底，
        // 而且不依赖那个报错的具体文案。
        ShellFamily::PowerShell => "[Console]::In.ReadToEnd() | Out-Null; 'read-done'",
        // cmd：`more` 无参时读 stdin 到 EOF
        ShellFamily::Cmd => "more",
        // POSIX：`cat` 无参 = 一直读到 EOF
        ShellFamily::Posix => "cat; echo read-done",
    }
}

/// ⭐ **会读 stdin 的命令必须立刻拿到 EOF**，不能挂到超时。
///
/// ## 判据
///
/// 两道，各管一件事：
///
/// 1. **没被 kill** —— 真挂住（stdin 继承控制台）会等到 `timeout_secs` 才被杀。
///    这条不依赖机器快慢，是主判据。
/// 2. **比同形状的裸子进程多花不到 `MAX_EXTRA`** —— 问「多花了多少」，不是「花了多少」。
///
/// - 修复前（stdin 继承自控制台）：`cat` 挂住 ⇒ 被 kill ⇒ 红
/// - 修复后（stdin = null）：`cat` 立刻 EOF ⇒ 毫秒级绿
///
/// # ⚠️ 第二道为什么从绝对墙钟改成相对基线（2026-11-26）
///
/// 原版是 `elapsed < 6s`，而实测同一份代码（PR #1046 排查时量的）：
///
/// | 环境 | elapsed |
/// |---|---|
/// | 本机空载（load 21–45，两棵树各 12 次） | **228–449ms** |
/// | 本机满载（load 100，两棵树各 12 次） | **559–2174ms** |
/// | CI windows-latest（job 15022 / run 8243 / attempt 1） | **6131ms** ⇒ 红 |
///
/// 同一份代码，实测跨度 **228ms → 6131ms（27 倍）**，全部来自「此刻这台机器够不够快」。
/// 而 CI 那台并不是另一颗星球的机器：同一次里 `fs_tools` 整个二进制 **27.48s**，
/// 本机空载 **17.04s** —— 硬件只差 **1.6 倍**。把 400ms 推成 6s 的是**负载**，不是硬件。
/// ⇒ 6s 在 CI 上**没有余量**。这正是 issue #666 的同一类问题：
/// 绝对墙钟测的不是「代码对不对」，是「机器快不快」。
///
/// 同文件里另外两条「立刻返回」判据（`bash_does_not_wait_for_background_daemon`、
/// `bash_background_returns_immediately`）早已改成相对基线，**这条当初漏了**。
/// 现在三处同一个口径。
///
/// # ⚠️ 为什么 `timeout_secs` 从 8 提到 20
///
/// 8s 的余量在 CI 上只剩 **1.3 倍**（实测 6.131s / 8s）。机器再慢一点，
/// 一条**合法**的命令就会被 kill ⇒ 第一道判据假红——而且假在最难查的地方
/// （「被 kill」看上去像真 bug）。20s 把它变成 3 倍以上，
/// 代价只是「真挂住时这条跑 20 秒」，而那是坏状态下才有的事。
///
/// # ⚠️ 实测过：这条在本机/CI 上**抓不到真 bug**（2026-11-26 双负向验证）
///
/// 把 `stdin_eof()` 改成 `Stdio::inherit()`（= issue #709 的 bug 本身）后：
///
/// | 闸门 | 结果 |
/// |---|---|
/// | 结构闸门 `stdin_eof_is_really_null_not_inherit` | **红** ✅ |
/// | **本条行为闸门** | **绿（0.53s）** ❌ |
///
/// 原因就是本节开头那条局限：测试进程的 stdin 本身已经是 EOF，
/// `inherit` 拿到的也还是 EOF ⇒ 孩子立刻返回。**守 #709 的是结构闸门，不是本条。**
/// 本条只在「开发者从真终端跑 `cargo test`」时才真能咬住。
///
/// ⇒ 定位说清楚：**端到端冒烟 + 抓「命令自己变慢」**，不是抓 stdin 继承。
/// 第二道判据能咬住「慢」是验过的：给命令加 `Start-Sleep -Seconds 8`，
/// 红在「多花了 7.99s」（实耗 8.295s / 基线 301ms / 上界 5s），
/// 而「没被 kill」那道仍绿 —— 说明第二道判据**自己**能独立地红，不是只能当兜底。
#[tokio::test]
async fn a_command_reading_stdin_gets_eof_immediately() {
    // 跟同文件另外两条「立刻返回」判据同一个口径：判**差值**的上界，不判绝对墙钟。
    // 5s 对真 bug 的量级（要跑满 timeout）差 4 倍，机器抖动交给基线抵掉。
    const MAX_EXTRA: std::time::Duration = std::time::Duration::from_secs(5);

    let (_d, scope) = setup();

    // ⚠️ 基线必须在起被测命令**之前**量 —— 它代表「这台机器此刻起一个同 shell
    // 裸子进程要多久」。基线跟被测命令用同一个 shell（`light_subprocess_cost`
    // 里注释说明过为什么不能写死 `sh`）。
    let baseline = light_subprocess_cost().await;

    let started = std::time::Instant::now();

    let out = call(
        &bash_with_agent(scope, "test-agent"),
        serde_json::json!({
            "command": reads_stdin_command(),
            "timeout_secs": 20
        }),
    )
    .await;

    let elapsed = started.elapsed();

    assert!(
        out["status"]["killed"].as_bool() != Some(true),
        "⚠️ 读 stdin 的命令挂到了超时 —— 子进程**继承了父进程的 stdin**，\
         不是 EOF。生产里这条的代价是「一条 1 秒的命令跑 96 秒，而且 ok: true」，\
         查都没人会去查。信封：{out}"
    );
    let extra = elapsed.saturating_sub(baseline);
    assert!(
        extra < MAX_EXTRA,
        "⚠️ 比同形状的裸子进程**多花 {extra:?}**（实耗 {elapsed:?}，基线 {baseline:?}，\
         上界 {MAX_EXTRA:?}）—— 它应该在拿到 EOF 之后**立刻**结束。\n\
         ⚠️ 先确认不是机器慢：等 30 秒清场再跑一次（同 `sample_daemon_command` 那段注释），\
         不要先改判据。信封：{out}"
    );
}

/// ⭐ 管道 / 重定向**不受影响**（stdin 关掉不等于把 shell 弄坏）。
///
/// ## 为什么这条必须有
///
/// 改 stdin 时最容易的担心是「`echo hi | cat` 会不会坏」——**不会**，
/// 因为 `|` 和 `<` 是 shell 在**内部**重新绑定的，跟子进程继承的 stdin
/// 是两回事。但「不会」得被验过才算数，否则下一个人会不放心又改回去。
///
/// 方言适配：每条用产品实际的 shell 跑，判据是**看输出里有那个值**，
/// 不依赖退出码（`cmp` 之类在不同方言上退出码约定不一样）。
#[tokio::test]
async fn pipes_and_redirects_still_work_after_stdin_is_closed() {
    let (_d, scope) = setup();
    // 一条**只靠管道**产生输出的命令。三个方言的写法不同，语义一样。
    let cmd = match shell_family() {
        // PowerShell：管道交给 ForEach-Object
        ShellFamily::PowerShell => "Write-Output 'pipe-ok' | ForEach-Object { $_ }",
        // ⚠️ cmd 家族**没有** `| cat`（cat 不在 Windows 上）—— 只用 echo
        ShellFamily::Cmd => "echo pipe-ok",
        // POSIX：管道 → cat
        ShellFamily::Posix => "echo pipe-ok | cat",
    };

    let out = call(
        &bash_with_agent(scope, "test-agent"),
        serde_json::json!({ "command": cmd, "timeout_secs": 15 }),
    )
    .await;

    let stdout = out["stdout"].as_str().unwrap_or("");
    assert!(
        stdout.contains("pipe-ok"),
        "⚠️ 关掉 stdin 之后管道坏了 —— `|` 是 shell 内部重新绑定的，\
         不该受影响。这条红了说明 stdin 的处理方式不对（比如把整个 shell 的\
         输入都关了）。stdout={stdout:?} 信封：{out}"
    );
    assert!(
        out["status"]["killed"].as_bool() != Some(true),
        "管道命令挂到了超时：{out}"
    );
}

/// ⭐⭐ **Windows 真机验收**：pwsh 裸写 `echo` 不该挂到超时（issue #709）。
///
/// ## 这条为什么值得单独存在
///
/// issue #709 的验收判据原话就是「修完后用这条验：`echo`，期望**秒级返回**，
/// 不是 96 秒」。而它只可能在 Windows 上复现 —— macOS / Linux 上没有
/// `Write-Output` 这个「缺必选参数就等输入」的行为。
///
/// ## ⚠️ 为什么这条**只在 PowerShell 家族**才有意义
///
/// 裸 `echo` 会挂是因为 pwsh 把 `echo` 当 `Write-Output` 的别名，而
/// `InputObject` 是必选参数 —— 不传就提示并**等输入**。
/// 而在 bash / Git Bash 里，裸 `echo` 只是输出一个空行，无害。
///
/// ⇒ 如果 Windows 上产品探测到的是 Git Bash（`LEGION_SHELL_BACKEND` 可以覆盖），
/// 这条**不适用**。明着说出来并跳过，不装作测过了。
#[cfg(windows)]
#[tokio::test]
async fn bare_echo_on_powershell_returns_without_waiting_for_input() {
    use std::time::{Duration, Instant};

    if shell_family() != ShellFamily::PowerShell {
        // ⚠️ 不是静默跳过 —— 明说为什么，否则下一个人会以为这条验过了
        //    （比对 #479 那条纪律：一条悄悄不测的测试比一条红的危险）。
        eprintln!(
            "⚠️ 跳过 `bare_echo_on_powershell_returns_without_waiting_for_input`：\
             这台机器上产品用的不是 PowerShell（effective_shell = `{}`）。\
             裸 `echo` 只对 pwsh 有「缺必选参数等输入」的行为，\
             所以这条在这个配置下不适用，**不是**验过了。",
            legion_core::platform::effective_shell()
        );
        return;
    }

    let (_d, scope) = setup();
    let started = Instant::now();

    // 裸 echo —— 正是 issue 里踩的那一下
    let out = call(
        &bash_with_agent(scope, "test-agent"),
        serde_json::json!({ "command": "echo", "timeout_secs": 20 }),
    )
    .await;

    let elapsed = started.elapsed();

    assert!(
        out["status"]["killed"].as_bool() != Some(true),
        "⚠️ pwsh 里裸写 `echo` 挂到了超时 —— 子进程**继承了父进程的 stdin**，\
         不是 EOF。这就是 issue #709：一条本该 1 秒的命令跑 96 秒，\
         而且 exitCode 0、ok: true，没人会去查。信封：{out}"
    );
    assert!(
        elapsed < Duration::from_secs(15),
        "裸 `echo` 花了 {:.1} 秒 —— 它应该在拿到 EOF 之后立刻结束\
         （exit 1 也行，快就行）。信封：{out}",
        elapsed.as_secs_f64()
    );
}

// ══════════════════════════════════════════════════════════════
//  `${secret:名字}` 展开（issue #825）
// ══════════════════════════════════════════════════════════════

/// 在**隔离根**（测试进程专用，不是真实 `~/.legion`）里给某个 agent 写一份私有 secret。
///
/// ⚠️ 为什么敢写隔离根：`paths.rs` 的 `is_test_process()` 看的是
/// `current_exe` 的父目录是不是 `deps` —— integration test 也满足，
/// 所以 `Roots::detect()` 在测试里指向 `temp_dir()/legion-test-home-<pid>`，
/// 真实数据根一个字节都不会被碰。
fn seed_private_secret(agent: &str, name: &str, value: &str) {
    let roots = legion_core::paths::Roots::detect();
    let dir = roots.profile(agent).join("secrets");
    std::fs::create_dir_all(&dir).expect("建隔离根的私有 secrets 目录");
    legion_core::secrets::write_to(&dir, name, value).expect("写 secret");
}

/// ⭐⭐ **子进程真的收到了展开后的值** —— 验「调用点接上了」的唯一判据。
///
/// 为什么非要有这一条：`src/fs_tools.rs` 里那些单测测的是 `expand_with` /
/// `expand_secret_refs_with`，它们绿了只能证明**函数会替换**。
/// 「调用点有没有把它接进 `cmd.arg(...)`」它们管不着 —— 那正是
/// 「纯函数绿了但没接线」的假绿形态。
///
/// 判据选的是**子进程的 stdout**（真实现的产物），不是返回信封里的回显。
#[tokio::test]
async fn bash_expands_secret_into_the_real_command() {
    seed_private_secret("e2e-825", "e2e_token", "E2E-TOKEN-VALUE");

    let (_d, scope) = setup();
    let out = call(
        &bash_with_agent(scope, "e2e-825"),
        // `echo` 三种 shell 家族都认（pwsh 里是 `Write-Output` 的别名，
        // cmd 里是内置命令）。**别用 `printf`** —— PowerShell 没有它。
        serde_json::json!({ "command": "echo ${secret:e2e_token}" }),
    )
    .await;

    assert_eq!(
        out["stdout"].as_str().unwrap_or("").trim(),
        "E2E-TOKEN-VALUE",
        "子进程没收到展开后的值 —— 大概率是调用点没接上。信封：{out}"
    );
}

/// ⭐⭐ **负向：只有公共层有 ⇒ 一条命令都不跑。**
///
/// 这条同时验两件事，缺一条就漏一半：
///
/// | 判据 | 漏了会怎样 |
/// |---|---|
/// | 返回 `secret_ref_failed` | agent 不知道为啥失败，会以为 shell 坏了 |
/// | **副作用没发生** | 先 spawn 再报错 ⇒ agent 以为没跑，文件已经写出来了 |
#[tokio::test]
async fn bash_refuses_public_only_secret_without_running_anything() {
    let roots = legion_core::paths::Roots::detect();
    let dir = roots.secrets();
    std::fs::create_dir_all(&dir).expect("建公共层");
    legion_core::secrets::write_to(&dir, "public_only_825", "PUBLIC-VALUE").expect("写公共 secret");

    let (d, scope) = setup();
    let marker = d.path().join("should-not-exist.txt");
    let out = call(
        &bash_with_agent(scope, "e2e-825-public"),
        serde_json::json!({
            // 引号包住路径：Windows 的 %TEMP% 里可能有空格
            "command": format!("echo ${{secret:public_only_825}} > \"{}\"", marker.display())
        }),
    )
    .await;

    assert_eq!(
        out["error"].as_str().unwrap_or(""),
        "secret_ref_failed",
        "只有公共层有，却没报错 —— A 语义要求必须拒绝。信封：{out}"
    );
    assert!(
        !out["hint"].as_str().unwrap_or("").is_empty(),
        "报错了却没给下一步 —— agent 只能猜。信封：{out}"
    );
    assert!(
        !marker.exists(),
        "⚠️ 报错了但命令**已经跑过**（副作用已发生，文件被写出来了）：{out}"
    );
}

/// ⭐⭐ **后台进程表里留的是原文，不是真值。**
///
/// 这是 `BackgroundCommand` 那两个字段存在的全部理由：
///
/// - `effective`（真值）只进 `cmd.arg(...)`
/// - `display`（原文）进 `ProcessMeta.command` ⇒ 界面 / `legion.db` / agent 认领
///
/// 传反的话，**明文 token 会永久躺在进程表和数据库里** —— 而 `#950` 那个
/// 方向正要让 `scope=all` 跨 agent 可查，那就是把凭据摊给所有人。
#[tokio::test]
async fn bash_background_table_keeps_the_reference_not_the_value() {
    seed_private_secret("e2e-825-bg", "e2e_bg_token", "BG-SECRET-VALUE");

    let (_d, scope) = setup();
    let out = call(
        &bash_with_agent(scope, "e2e-825-bg"),
        serde_json::json!({
            "command": "echo ${secret:e2e_bg_token}; sleep 30",
            "background": true,
            "title": "验进程表存的是原文"
        }),
    )
    .await;

    let id_str = out["id"].as_str().expect("后台必须返回 id");
    let id: legion_core::processes::ProcessId = id_str.parse().expect("id 形状该对");
    let row = legion_core::processes::get(&id).expect("刚登记的该在表里");

    // ⚠️ 两条一起看才有分辨力：只说「真值不在」的话，
    //    表里存个空串也能过。
    assert!(
        !row.name.contains("BG-SECRET-VALUE"),
        "⚠️ 明文 secret 进了进程表（界面和 legion.db 都会看到）：{row:?}"
    );
    assert!(
        row.name.contains("${secret:e2e_bg_token}"),
        "表里该留着**原文**，否则人认不出这条任务在干嘛：{row:?}"
    );

    stop_by_id(id_str);
}

// ══════════════════════════════════════════════════════════════
//  「超时必须喊出来」—— 两个 helper 各钉一遍（#1271）
// ══════════════════════════════════════════════════════════════
//
// ## 为什么这两条必须有
//
// 本轮改动的核心主张是「超时不再静默返回」。但**主张本身也要有判据** ——
// 否则下一个人把 `panic!` 改回 `return acc`，全套测试照样绿，
// 而「一个失败伪装成另一个失败」立刻回来。
//
// 判据形态：预算给 0ms ⇒ 第一次轮询就过 deadline ⇒ 必须 panic。
// 如果它**正常返回**了，测试以 "did not panic as expected" 失败。
//
// ⚠️ 命令用 `sleep 2`：`should_panic` 的测试体在 panic 后就中断，
//    后面没机会 `stop_by_id`，所以要一条**自己会结束**的命令，不留孤儿。
// ⚠️ agent 名独立：避免泄漏的这条进程被别的用例的 `process_list` 数进去。

/// 一条**在两边都真的会活一会儿、并且自己会退出**的命令。
///
/// ## ⚠️ 为什么不直接写 `sleep 2`
///
/// **Windows 的 cmd 里没有 `sleep`。** 写了会立刻以
/// 「'sleep' 不是内部或外部命令」退出 ⇒ 进程瞬间终态 ⇒
/// `wait_for_output` 第一次轮询就拿到 `outputComplete: true` 而正常返回 ⇒
/// 两条 `should_panic` 用例在 Windows 上**稳定红**（"did not panic as expected"）。
///
/// 本 PR 第一版就是这么写的，macOS 全绿、Windows 必红 —— 典型的「本地绿≠CI 绿」。
///
/// ## 为什么不是 `ping` 单写
///
/// unix 上 `ping` 在部分 CI 镜像里要 `CAP_NET_RAW`/setuid，跑不起来同样是立刻退出。
/// 所以两边各用各的惯用写法，**不赌哪个命令跨平台**。
#[cfg(windows)]
const STAYS_ALIVE_BRIEFLY: &str = "ping -n 3 127.0.0.1 > NUL";
#[cfg(not(windows))]
const STAYS_ALIVE_BRIEFLY: &str = "sleep 1";

/// `wait_for_output` 超时必须 panic，不能静默返回已累积的内容。
#[tokio::test]
#[should_panic(expected = "测试前提没成立")]
async fn wait_for_output_shouts_when_it_times_out() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "timeout-loud-agent", STAYS_ALIVE_BRIEFLY).await;
    let _ = wait_for_output(&id, "timeout-loud-agent", 0).await;
}

/// `wait_for_output_envelope` 同上（两个 helper 各有各的静默返回分支）。
#[tokio::test]
#[should_panic(expected = "测试前提没成立")]
async fn wait_for_output_envelope_shouts_when_it_times_out() {
    let (_d, scope) = setup();
    let id = start_background_async(scope, "timeout-loud-envelope", STAYS_ALIVE_BRIEFLY).await;
    let _ = wait_for_output_envelope(&id, "timeout-loud-envelope", 0).await;
}
