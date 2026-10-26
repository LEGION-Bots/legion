//! `read` / `write` / `bash` 三个工具的行为测试。
//!
//! 每条测试都对应一个**会真的坑到 agent** 的行为，不是凑覆盖率。
//!
//! ⚠️ 这些测试**自己造夹具**（`tempfile`），不依赖仓库外的文件。

use ides_core::tool::Tool;
use legion_ides::fs_tools::{scoped_tools, BashTool, FsScope, ReadTool, WriteTool};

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
//  spec：一定要从平台声明里来
// ══════════════════════════════════════════════════════════════

/// ⭐ 三个工具的 spec 必须**真的存在**（不然 `platform_spec` 会 panic —— 那是刻意的）
#[test]
fn specs_come_from_platform_toolset() {
    let (_d, scope) = setup();
    let tools = scoped_tools(scope);
    assert_eq!(tools.len(), 3, "read / write / bash 三个");

    let names: Vec<String> = tools.iter().map(|t| t.spec().name).collect();
    assert_eq!(names, vec!["read", "write", "bash"]);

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

    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": "pwd" }),
    )
    .await;

    assert_eq!(out["exitCode"], 0);
    let printed = out["stdout"].as_str().unwrap().trim();
    // macOS 上 tempdir 可能是 /var 也可能是 /private/var ⇒ 都接受
    let same = printed == home
        || std::path::Path::new(printed).canonicalize().ok()
            == std::path::Path::new(&home).canonicalize().ok();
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
        serde_json::json!({ "command": "echo hello && exit 3" }),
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
    let cmd = format!(
        "sleep 30 >/dev/null 2>&1 & echo $! > {}; wait",
        pid_file.display()
    );

    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": cmd, "timeout_secs": 1 }),
    )
    .await;

    assert_eq!(out["error"], "timeout", "应该超时");

    // 读出孙进程的 pid
    let pid_txt = std::fs::read_to_string(&pid_file)
        .expect("命令该把 pid 写进文件（如果连这个都没写，说明命令根本没跑起来）");
    let pid: i32 = pid_txt.trim().parse().expect("pid 该是数字");

    // 给 kill 一点时间生效
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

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
    let state = process_state(pid);

    let dead = match state.as_deref() {
        None => true,                          // 查不到 ⇒ 没了
        Some(s) if s.starts_with('Z') => true, // 僵尸 ⇒ 已死
        Some(_) => false,                      // 还在跑
    };

    assert!(
        dead,
        "⚠️ 孙进程 {pid} 还活着（状态 {state:?}）！超时只杀了 sh，\
         sleep 变孤儿继续跑 ——\n\
         这正是慢通道里 agent 抓到的缺陷（PID 45984 状态 S+）。\n\
         修法是 process_group(0) + killpg(-pid)，\
         而且**必须在 child 还活着时调用**（不能先 wait_with_output 消费掉）。"
    );
}

/// 查进程状态（`ps -o state=`）。
///
/// 返回 `None` = 进程不存在；`Some("Z…")` = 僵尸；`Some("S")` = 在睡（活着）。
///
/// ⚠️ 不用 `kill -0` —— 它对僵尸也返回成功，判不出「已死但未回收」。
fn process_state(pid: i32) -> Option<String> {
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
#[tokio::test]
async fn bash_does_not_wait_for_background_daemon() {
    let (_d, scope) = setup();
    let started = std::time::Instant::now();

    // ⚠️ `cd .` 是刻意的：`cd xxx && … &` 这个形状才会开子 shell 继承管道。
    //    去掉 `cd . &&` 就复现不了（那是另一种「恰好没事」）。
    let out = call(
        &BashTool::new(scope),
        serde_json::json!({
            "command": "cd . && sleep 30 > /dev/null 2>&1 & echo started",
            "timeout_secs": 10
        }),
    )
    .await;

    let elapsed = started.elapsed();

    // ① 命令本身成功了（不是超时）
    assert_eq!(out["exitCode"], 0, "命令该正常结束：{out}");
    assert!(out.get("error").is_none(), "不该报错：{out}");
    assert!(
        out["stdout"].as_str().unwrap().contains("started"),
        "该拿到命令的输出：{out}"
    );

    // ② ⭐ 关键：不能等到后台的 30 秒
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "⚠️ 命令立刻结束，但工具等了 {elapsed:?} —— 它在等后台 daemon！\n\
         根因：`sh` 退出 ≠ 输出结束，后台进程继承了 stdout 管道写端，\n\
         `read_to_end` 等不到 EOF。修法：shell 退出后只给宽限排空，然后 abort。"
    );

    // ③ durationMs 要反映**命令的真实耗时**，不是等 daemon 的时间
    let reported = out["durationMs"].as_u64().unwrap_or(99_999);
    assert!(
        reported < 5_000,
        "durationMs={reported} —— 报的该是命令耗时，不是等 daemon 的时间"
    );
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
/// 这条测试守的就是这个：`echo` 必须快到毫秒级。
#[tokio::test]
async fn bash_fast_command_does_not_pay_a_drain_penalty() {
    let (_d, scope) = setup();
    let started = std::time::Instant::now();

    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": "echo hi" }),
    )
    .await;

    let elapsed = started.elapsed();
    assert_eq!(out["stdout"].as_str().unwrap().trim(), "hi");
    assert!(
        elapsed < std::time::Duration::from_millis(100),
        "⚠️ `echo hi` 花了 {elapsed:?} —— 不该有固定等待（宽限只在读任务         还挂着时才用）。实测过：无条件 sleep(200ms) 会让它变成 206ms。"
    );
}

/// 同一件事的**反面对照**：不带 `cd … &&` 时本来就不会卡。
///
/// ⚠️ 这条不是多余的 —— 它记录「为什么原来的测试没抓到」：
/// 我原来只测了简单的 `sleep`，没测过「子 shell 继承管道」这个形状。
#[tokio::test]
async fn bash_simple_background_was_always_fine() {
    let (_d, scope) = setup();
    let started = std::time::Instant::now();

    let out = call(
        &BashTool::new(scope),
        serde_json::json!({
            "command": "sleep 30 > /dev/null 2>&1 & echo started",
            "timeout_secs": 10
        }),
    )
    .await;

    assert_eq!(out["exitCode"], 0);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "这个形状本来就不该卡（后台进程没继承管道）"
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
    let (_d, scope) = setup();
    // 输出 100KB（超过 32KB 上限）
    let out = call(
        &BashTool::new(scope),
        serde_json::json!({ "command": "yes abcdefgh | head -c 100000" }),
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
