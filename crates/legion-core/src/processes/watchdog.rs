//! **条件轮询看门狗（issue #221）** —— agent 会话内主动 watch 自己关心的东西。
//!
//! # 它跟闹钟（cron / schedule）不是一回事
//!
//! | | watchdog | cron / 闹钟 |
//! |---|---|---|
//! | 谁发起 | agent 自己（会话内一次性） | 用户（跨重启的用户资产） |
//! | 触发载荷 | **零 LLM**，跑一条 shell 命令 | 每拍一个完整 turn |
//! | 持久化 | 不落库、timeout 封顶、进程死了就算 | `nextRunAt` 必须落库 |
//! | 界面 | 无 | 有 |
//!
//! ⇒ 触发层同构，但载荷层差一个数量级。**不合并、不做界面**。
//!
//! # 为什么是一等公民而不是 `bash` 的 background
//!
//! `process_output` 是**读了就清**的流语义；watchdog 每拍产出的是**覆盖式快照**
//! （这一拍的合并输出）。塞进 `process_output` 等于工具对 agent 说谎。
//! ⇒ 独立 registry + 独立三件套。
//!
//! # 判据住在事实旁边
//!
//! 本模块把三件最容易骗人的事做成**纯函数**，不依赖真线程就能验：
//! - [`regex_matches_any_line`] —— 行级匹配（#973 假阳性根治：裸词会命中 `not success`）
//! - [`combine_output`] —— stdout+stderr 合并 + trim（CRLF 下 `^SUCCESS$` 要能命中）
//! - [`first_run_envelope`] —— 首跑回显的形状（agent 当场判断正则写没写对）
//!
//! 终局只有四种：达成 / 超时 / spawn 失败 / 取消静默（取消**不通知**）。
//! 文案全部自带，走 [`crate::ports::ProcessNotifier::notify`]，不复用
//! `ProcessNotice::message()`（那句写死「后台结束」，watchdog 要说「条件达到了」）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;

use crate::ports::ProcessNotifier;
use crate::spawn::{ensure_path, ProcessGroup};

/// 轮询间隔默认值（秒）。
pub const DEFAULT_INTERVAL_SECS: u64 = 30;
/// 总超时默认值（秒）—— 防无限轮询。
pub const DEFAULT_TIMEOUT_SECS: u64 = 1800;
/// start 同步首跑的硬上限——10s vs 等满 1800s 超时差 180 倍。
pub const FIRST_RUN_TIMEOUT: Duration = Duration::from_secs(10);

/// 行级正则匹配（#973 假阳性根治）：按行拆，**任一行命中**才算达成。
///
/// 蓝本把整段输出当一坨 `is_match` ⇒ 日志正文里偶然出现某个词就提前叫停。
/// 按行拆后，锚定正则 `^...$` 才真正生效——整行结论 vs 中间撞词，壁垒分明。
///
/// `is_match(line)` 本身仍是子串语义（`success` 命中 `build success`），
/// 但**锚定由写正则的人负责**，这里只保证「行」这个边界。
pub fn regex_matches_any_line(re: &Regex, text: &str) -> bool {
    text.lines().any(|line| re.is_match(line))
}

/// stdout+stderr 合并 + 两端 trim。
///
/// # ⚠️ 为什么必须 trim
/// Windows / git-bash 下 `println` 带 `\r\n`：`$` 不吞 `\r`，
/// 锚定正则 `^(SUCCESS|FAILURE)$` 对 `SUCCESS\r\n` 匹配不到。
/// 两端 trim 把 `\r` 去掉，锚定正则才在跨平台都成立。
pub fn combine_output(stdout: &[u8], stderr: &[u8]) -> String {
    let mut s = String::with_capacity(stdout.len() + stderr.len());
    s.push_str(&String::from_utf8_lossy(stdout));
    s.push_str(&String::from_utf8_lossy(stderr));
    s.trim().to_string()
}

/// 命令没跑对的强特征——**shell 级**错误，不是业务上的非零退出。
///
/// 对齐 bash 工具后 Windows 优先 git-bash（#1577；没装才 pwsh / powershell / cmd）；
/// 但 agent 仍可能写错语法（或对齐前按 pwsh 写、落在别的 shell 上）。这些串是 shell 自己报的「命令根本没起来」，
/// 命中就在首跑信封里提示 agent，别让它等满 timeout 才发现白跑。
///
/// ⚠️ 不拿 exit code 当判据：watchdog 的合法命令经常非零退出（grep 未命中、
/// curl 探测失败、测试预期红），拿非零当错误会大面积误报。只认 shell
/// 拒绝命令本身的强特征串（大小写不敏感）。
fn command_looks_broken(output: &str) -> bool {
    const MARKERS: &[&str] = &[
        "is not recognized as an internal or external command", // cmd 拒 PowerShell 语法 / 变量
        "filename, directory name, or volume label syntax is incorrect", // cmd 把 `;` 后段当文件名
        "is not recognized as the name of a cmdlet",            // PowerShell 命令不存在
        "command not found",                                    // sh / bash / zsh
    ];
    let lower = output.to_ascii_lowercase();
    MARKERS.iter().any(|m| lower.contains(m))
}

/// 首跑命令没跑对时的提示文案；正常输出返回 None（信封里就不带这个字段）。
fn first_run_warning(output: &str) -> Option<String> {
    command_looks_broken(output).then(|| {
        "首跑输出像是命令没跑对（shell 报了语法/不识别错误）。\
         先核对 command 语法是否与 shellHint 一致，别等 timeout。"
            .to_string()
    })
}

/// 首跑回显信封——agent 当场看 `firstOutput` 判断正则对不对，
/// 写错了立刻 `stop`，不用等满 1800s 超时。
pub fn first_run_envelope(
    tag: &str,
    output: &str,
    matched: bool,
    interval: u64,
    timeout: u64,
) -> String {
    let lines: Vec<&str> = output.lines().collect();
    let mut envelope = serde_json::json!({
        "started": true,
        "tag": tag,
        // 跟 bash 工具同源的 shell 提示——agent 一眼看出实际用哪个 shell，
        // 不再「按 pwsh 写、被别的 shell 跑」（yan #1513 亲验两次白跑）。
        "shellHint": crate::platform::shell_hint(),
        "intervalSecs": interval,
        "timeoutSecs": timeout,
        // 前 10 行 + 总行数：给 agent 判断正则的依据，又不把几 MB 日志塞进上下文
        "firstOutput": format!("（前 10 行，共 {} 行）\n{}", lines.len(), lines.iter().take(10).copied().collect::<Vec<_>>().join("\n")),
        "firstMatched": matched,
    });
    // 命令没跑对时当场提示，别让 agent 等满 timeout（yan #1513 建议 2）。
    if let Some(warning) = first_run_warning(output) {
        envelope["firstRunWarning"] = serde_json::json!(warning);
    }
    envelope.to_string()
}

/// 一个 watchdog 条目。
struct WatchdogEntry {
    tag: String,
    /// 发起的 agent——UI IPC 按 agent 过滤要用（业务判断在 core，不在壳/前端）。
    agent: String,
    command: String,
    interval: Duration,
    started_at: Instant,
    /// 取消标志：stop 置 true ⇒ 轮询线程在 sleep 边界 / wait 返回后退出。
    cancelled: Arc<AtomicBool>,
    /// 当前正在跑的命令的进程组——stop 置 None ⇒ drop ⇒ 杀整棵树。
    active_group: Arc<Mutex<Option<ProcessGroup>>>,
}

/// 轮询线程的共享上下文。
struct WatchdogContext {
    notifier: Arc<dyn ProcessNotifier>,
    agent: String,
    tag: String,
    command: String,
    match_regex: Regex,
    interval: Duration,
    timeout: Duration,
    cancelled: Arc<AtomicBool>,
    active_group: Arc<Mutex<Option<ProcessGroup>>>,
}

/// 全局注册表：tag → 条目。进程内单例，跨 turn 存活（跟后台进程表同款生命周期）。
static WATCHDOG_REGISTRY: LazyLock<Mutex<HashMap<String, WatchdogEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// start 的输入（工具层解析 JSON 后传进来；业务逻辑不碰 JSON）。
pub struct StartParams {
    pub tag: String,
    pub command: String,
    pub match_regex: String,
    pub interval_secs: u64,
    pub timeout_secs: u64,
}

/// start 的结果——首跑回显的字符串，或错误。
pub type StartResult = Result<String, String>;

/// 启动一个 watchdog。
///
/// # 顺序（每一步都有理由）
/// 1. 编译正则——非法当场拒，不让 agent 白等首次执行
/// 2. 查重——同 tag 已存在就拒，先 stop 再 start
/// 3. 同步首跑（≤10s）——拿真实输出 + 是否命中回显给 agent
/// 4. spawn 轮询线程
/// 5. insert 进注册表（首跑期间可能有人插了同 tag ⇒ 复查）
///
/// ⚠️ 首跑命令**不能在持注册表锁时跑**——那会阻塞 stop/list，
/// 违背 watchdog「不阻塞」的设计（蓝本 #559 同款教训）。
pub fn start(params: StartParams, notifier: Arc<dyn ProcessNotifier>, agent: &str) -> StartResult {
    let compiled =
        Regex::new(&params.match_regex).map_err(|e| format!("matchRegex 不是合法正则：{e}"))?;

    if params.tag.trim().is_empty() {
        return Err("tag 不能为空".to_string());
    }
    if params.command.trim().is_empty() {
        return Err("command 不能为空".to_string());
    }

    {
        let registry = WATCHDOG_REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        if registry.contains_key(&params.tag) {
            return Err(format!(
                "tag '{}' 已存在。先 watchdog_stop '{}' 再重新 start",
                params.tag, params.tag
            ));
        }
    }

    let active_group: Arc<Mutex<Option<ProcessGroup>>> = Arc::new(Mutex::new(None));

    // 同步首跑——超时/失败都回显文本，不让 start 中断；
    // agent 从 firstOutput / firstMatched 当场判断正则写没写对。
    let first_output = run_once(&params.command, FIRST_RUN_TIMEOUT, &active_group);
    let first_matched = regex_matches_any_line(&compiled, &first_output);

    let cancelled = Arc::new(AtomicBool::new(false));
    let ctx = WatchdogContext {
        notifier,
        agent: agent.to_string(),
        tag: params.tag.clone(),
        command: params.command.clone(),
        match_regex: compiled,
        interval: Duration::from_secs(params.interval_secs),
        timeout: Duration::from_secs(params.timeout_secs),
        cancelled: cancelled.clone(),
        active_group: active_group.clone(),
    };
    // ⚠️ 先 insert 再 spawn：poll_loop 极快时首轮就能终局，
    // 若 registry 里还没有自己，终局清理会扑空 ⇒ 条目残留（体验实测抓到过）。
    // insert 失败则 ctx / Arc 一并 drop，不会有孤儿线程。
    {
        let mut registry = WATCHDOG_REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        if registry.contains_key(&params.tag) {
            return Err(format!(
                "tag '{}' 已存在。先 watchdog_stop '{}' 再重新 start",
                params.tag, params.tag
            ));
        }
        registry.insert(
            params.tag.clone(),
            WatchdogEntry {
                tag: params.tag.clone(),
                agent: agent.to_string(),
                command: params.command.clone(),
                interval: ctx_interval(params.interval_secs),
                started_at: Instant::now(),
                cancelled,
                active_group,
            },
        );
    }
    std::thread::spawn(move || poll_loop(ctx));

    Ok(first_run_envelope(
        &params.tag,
        &first_output,
        first_matched,
        params.interval_secs,
        params.timeout_secs,
    ))
}

fn ctx_interval(secs: u64) -> Duration {
    Duration::from_secs(secs)
}

/// 停掉一个 watchdog：置取消位 + 杀当前命令的整棵树。
///
/// ⚠️ 顺序：先置取消位，再 drop guard 杀树——
/// 反过来的话进程被杀后 `wait` 返回，轮询线程还没看到取消位，
/// 会误发一条「达成」通知（蓝本 #447 实测抓到过）。
/// 单一真相源：停一个 watchdog，返回停之前的 typed 快照。
/// `None` = tag 不存在（正常竞态，对应 IPC 契约的 `null`）。
fn stop_row(tag: &str) -> Option<WatchdogRow> {
    let entry = {
        let mut registry = WATCHDOG_REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        registry.remove(tag)
    };
    let entry = entry?;
    let row = WatchdogRow {
        tag: entry.tag.clone(),
        command: entry.command.clone(),
        interval_secs: entry.interval.as_secs(),
        running_for_secs: entry.started_at.elapsed().as_secs(),
        agent: entry.agent.clone(),
    };
    entry.cancelled.store(true, Ordering::Relaxed);
    if let Ok(mut active) = entry.active_group.lock() {
        // drop ProcessGroup ⇒ 杀整棵树 ⇒ wait 立即返回 ⇒ 轮询线程复查取消位退出
        *active = None;
    }
    Some(row)
}

/// agent 工具（`watchdog_stop`）用的老签名——继续返回 JSON 字符串信封。
/// 实际逻辑在 [`stop_row`]，避免两处各写一遍取消竞态。
pub fn stop(tag: &str) -> Result<String, String> {
    if stop_row(tag).is_some() {
        Ok(serde_json::json!({ "stopped": true, "tag": tag }).to_string())
    } else {
        Err(format!("tag '{tag}' 不存在（watchdog_list 查看活跃任务）"))
    }
}

/// UI IPC（`stop_watchdog`）用的 typed 出口——返回停之前的快照，`null` 表示没这个 tag。
pub fn stop_row_for_ipc(tag: &str) -> Option<WatchdogRow> {
    stop_row(tag)
}

/// 列出活跃 watchdog（覆盖式快照，不是读了一就清的流）。
/// UI IPC 的一行——serde camelCase，字段与前端 `WatchdogRow` 逐字对齐。
/// ⚠️ 五字段：看门狗没有 pid / cwd / 累积输出，别拿 `ProcessRow` 的形状套它。
///
/// `agent` 是发起者（issue：watchdog 活跃时点亮侧栏 avatar 环）。看门狗活在
/// 独立 registry、不在进程表，侧栏那道环的后台任务那路（`listProcesses`）看不到它
/// —— 必须把归属带出来，前端才能按 agent 过滤、只点亮它自己的头像。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchdogRow {
    pub tag: String,
    pub command: String,
    pub interval_secs: u64,
    pub running_for_secs: u64,
    /// 发起的 agent——侧栏环按它过滤（业务归属在 core，不在前端猜）
    pub agent: String,
}

/// agent 工具（`watchdog_list`）用的老签名——继续返回 JSON 字符串信封。
pub fn list() -> String {
    let rows = list_rows_inner(None);
    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "tag": r.tag,
                "command": r.command,
                "intervalSecs": r.interval_secs,
                "runningForSecs": r.running_for_secs,
                "agent": r.agent,
            })
        })
        .collect();
    serde_json::json!({ "count": items.len(), "items": items }).to_string()
}

/// 单一真相源：列出活跃 watchdog 的 typed 快照，按 tag 排序。
/// `Some(agent)` 只返回那个 agent 起的（UI 面板按会话隔离）；`None` = 全部。
fn list_rows_inner(agent: Option<&str>) -> Vec<WatchdogRow> {
    let registry = WATCHDOG_REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    let mut rows: Vec<WatchdogRow> = registry
        .values()
        .filter(|e| agent.is_none() || e.agent == agent.unwrap())
        .map(|e| WatchdogRow {
            tag: e.tag.clone(),
            command: e.command.clone(),
            interval_secs: e.interval.as_secs(),
            running_for_secs: e.started_at.elapsed().as_secs(),
            agent: e.agent.clone(),
        })
        .collect();
    // tag 排序——覆盖式快照要稳定，两次 list 的同一批不该乱序
    rows.sort_by(|a, b| a.tag.cmp(&b.tag));
    rows
}

/// UI IPC 用的 typed 出口。
pub fn list_rows_for_ipc(agent: Option<&str>) -> Vec<WatchdogRow> {
    list_rows_inner(agent)
}

/// 每拍命令的 spawn 参数 —— **跟 bash 工具同一套 shell 解析**（`platform.rs`）。
///
/// agent 看到的 `shellHint`（`platform::shell_hint`）和执行用的 `effective_shell` /
/// `get_shell_args` 同源；抽出来让"不硬编码 cmd / /bin/sh"这件事可被单测锚住。
fn watchdog_spawn_spec(command: &str) -> (String, &'static str, &str) {
    let shell_name = crate::platform::effective_shell();
    let shell_flag = crate::platform::get_shell_args(&shell_name);
    (shell_name, shell_flag, command)
}

/// 跑一次命令，返回 stdout+stderr 合并输出（已 trim）。
///
/// # 孤儿保护
/// spawn 后立即 `ProcessGroup::attach`——unix killpg / windows JobObject。
/// 超时或 drop 时 `active = None` ⇒ 杀整棵树，不让 wrapper 的孙进程变孤儿。
/// ⚠️ 走地基 [`ensure_path`]，不裸 `Command::new`（PATH 分层的铁律）。
fn run_once(command: &str, timeout: Duration, active: &Arc<Mutex<Option<ProcessGroup>>>) -> String {
    use std::process::{Command, Stdio};
    use std::sync::mpsc;

    ensure_path();
    // ⭐ 跟 bash 工具对齐：用 platform.rs 的 shell 解析，不再硬编码 cmd / /bin/sh。
    //    否则 Windows 上 agent 按 shellHint 写 pwsh 命令、这里却用 cmd 跑，必然劈裂。
    let (shell_name, shell_flag, cmd) = watchdog_spawn_spec(command);
    let spawn_result = Command::new(&shell_name)
        .arg(shell_flag)
        .arg(cmd)
        // ⚠️ 不写 .envs(std::env::vars())：Command 默认继承父进程 env，
        //    显式快照一次只会把主进程全部环境变量（含凭据）带进子进程。
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();

    let child = match spawn_result {
        Ok(c) => c,
        Err(e) => return format!("[命令无法启动] {e}"),
    };
    let group = ProcessGroup::attach(&child);
    {
        let mut slot = active.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(group);
    }

    // 在线程里 wait_with_output，主线程带超时 recv —— 超时就杀树。
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok(out)) => {
            if let Ok(mut slot) = active.lock() {
                *slot = None; // 进程已退出，释放 guard（不杀）
            }
            combine_output(&out.stdout, &out.stderr)
        }
        Ok(Err(e)) => {
            if let Ok(mut slot) = active.lock() {
                *slot = None;
            }
            format!("[命令执行错误] {e}")
        }
        Err(_) => {
            // 超时：drop guard ⇒ 杀整棵树
            if let Ok(mut slot) = active.lock() {
                *slot = None;
            }
            "[首次执行超时（命令可能较慢，watchdog 将在后台继续轮询）]".to_string()
        }
    }
}

/// 轮询线程终局时把自己从注册表移除。
/// ⚠️ 用 `cancelled` 这个 Arc 的身份校验（ptr_eq），只删「仍是自己」的那条：
/// 若期间被 stop + 同 tag 重新 start，registry 里已是新 entry，旧线程退出绝不能误删它（ABA）。
fn remove_self(tag: &str, cancelled: &Arc<AtomicBool>) {
    let mut registry = WATCHDOG_REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    let is_self = registry
        .get(tag)
        .map(|e| Arc::ptr_eq(&e.cancelled, cancelled))
        .unwrap_or(false);
    if is_self {
        registry.remove(tag);
    }
}

/// 轮询主循环——跑命令 → 行级匹配 → 四终局。
fn poll_loop(ctx: WatchdogContext) {
    let start = Instant::now();

    loop {
        // 取消检查：stop 已触发 → 静默退出（不通知）
        if ctx.cancelled.load(Ordering::Relaxed) {
            remove_self(&ctx.tag, &ctx.cancelled);
            return;
        }

        // 超时检查
        if start.elapsed() > ctx.timeout {
            remove_self(&ctx.tag, &ctx.cancelled);
            notify(&ctx, Terminal::Timeout);
            return;
        }

        let output = run_once(
            &ctx.command,
            ctx.timeout.min(Duration::from_secs(30)),
            &ctx.active_group,
        );

        // ⚠️ wait 返回后**复查取消位**（#447）：
        // stop 可能在 run_once 阻塞期间 drop guard 杀了进程，
        // 这里不复查就会把「被杀的命令输出」当成一次正常轮询，误发达成通知。
        if ctx.cancelled.load(Ordering::Relaxed) {
            remove_self(&ctx.tag, &ctx.cancelled);
            return;
        }

        if output.starts_with("[命令无法启动]") || output.starts_with("[命令执行错误]")
        {
            remove_self(&ctx.tag, &ctx.cancelled);
            notify(&ctx, Terminal::SpawnFailed(output));
            return;
        }

        if regex_matches_any_line(&ctx.match_regex, &output) {
            // 先清注册表再通知：收到「达成」时 list 已经干净，无残留窗口。
            remove_self(&ctx.tag, &ctx.cancelled);
            notify(&ctx, Terminal::Matched(output));
            return;
        }

        // 未命中 → sleep 间隔（分片，能被 stop 及时打断）
        let mut slept = Duration::ZERO;
        while slept < ctx.interval {
            if ctx.cancelled.load(Ordering::Relaxed) {
                remove_self(&ctx.tag, &ctx.cancelled);
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
            slept += Duration::from_millis(200);
        }
    }
}

/// 四种终局——文案自带，不复用「后台结束」那句。
enum Terminal {
    Matched(String),
    Timeout,
    SpawnFailed(String),
}

fn notify(ctx: &WatchdogContext, terminal: Terminal) {
    let msg = match terminal {
        Terminal::Matched(output) => format!(
            "【watchdog ✅ 达成】tag={}\n命令：{}\n输出：\n{}",
            ctx.tag, ctx.command, output
        ),
        Terminal::Timeout => format!(
            "【watchdog ⏰ 超时】tag={}（{}s 内未达成，已停止轮询）",
            ctx.tag,
            ctx.timeout.as_secs()
        ),
        Terminal::SpawnFailed(detail) => format!("【watchdog ❌ 失败】tag={}\n{detail}", ctx.tag),
    };
    ctx.notifier.notify(&ctx.agent, msg);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_spawn_跟_bash工具同源_不硬编码shell() {
        // 契约：watchdog 每拍用的 shell 必须跟 bash 工具同源（platform.rs），
        // 这样 agent 按 shellHint 写的命令才不会"写的 pwsh、跑的 cmd"。
        let (name, flag, cmd) = watchdog_spawn_spec("echo hi");
        assert_eq!(name, crate::platform::effective_shell());
        assert_eq!(flag, crate::platform::get_shell_args(&name));
        assert_eq!(cmd, "echo hi");
        // 只断言与 platform 同源、flag 非空；具体值由候选链（含覆盖）决定，不写死。
        assert!(!flag.is_empty());
    }

    #[test]
    fn 行级匹配拦住裸词假阳性() {
        let re = Regex::new(r"^SUCCESS$").unwrap();
        // 中间偶然撞词不算达成
        assert!(!regex_matches_any_line(&re, "build not SUCCESS yet"));
        assert!(!regex_matches_any_line(&re, "prefix SUCCESS suffix"));
        // 整行命中才算
        assert!(regex_matches_any_line(&re, "building\nSUCCESS\ndone"));
        assert!(regex_matches_any_line(&re, "SUCCESS"));
    }

    #[test]
    fn 裸词正则还是会命中_锚定由写的人负责() {
        // 这条是反向说明：行级匹配只保证「行」边界，
        // 裸词 success 仍会命中 not success ⇒ 文档要求写锚定正则。
        let re = Regex::new(r"success").unwrap();
        assert!(regex_matches_any_line(&re, "not success"));
    }

    #[test]
    fn 合并输出_trim_crlf_让锚定正则命中() {
        let out = combine_output(b"building\r\nSUCCESS\r\n", b"");
        // trim 之后末尾 \r\n 去掉，^SUCCESS$ 按行命中
        assert!(regex_matches_any_line(
            &Regex::new(r"^SUCCESS$").unwrap(),
            &out
        ));
    }

    #[test]
    fn 合并输出_stdout_在前_stderr_在后() {
        let out = combine_output(b"out", b"err");
        assert_eq!(out, "outerr");
    }

    #[test]
    fn 首跑回显带_前10行_和命中标记() {
        let env = first_run_envelope("ci", "1\n2\n3", true, 30, 1800);
        let v: serde_json::Value = serde_json::from_str(&env).unwrap();
        assert_eq!(v["tag"], "ci");
        assert_eq!(v["firstMatched"], true);
        assert!(v["firstOutput"].as_str().unwrap().contains("共 3 行"));
        assert_eq!(v["intervalSecs"], 30);
    }

    #[test]
    fn 命令没跑对_三类shell强特征都认_大小写不敏感() {
        // yan #1513 亲验的两条 cmd 原文 + PowerShell + sh
        assert!(command_looks_broken(
            "'$tok' is not recognized as an internal or external command, operable program or batch file."
        ));
        assert!(command_looks_broken(
            "The filename, directory name, or volume label syntax is incorrect."
        ));
        assert!(command_looks_broken(
            "The term 'foo' is not recognized as the name of a cmdlet, function, script file, or operable program."
        ));
        assert!(command_looks_broken("sh: 1: foo: command not found"));
        // 大小写不敏感（cmd 输出大小写随版本变）
        assert!(command_looks_broken("COMMAND NOT FOUND"));
    }

    #[test]
    fn 命令没跑对_业务非零退出文本不误报() {
        // ⚠️ 关键边界：watchdog 合法命令经常非零退出 / 输出失败字样，
        // 这些是业务结果，不是 shell 拒绝命令，绝不能当「命令没跑对」。
        for normal in [
            "exit code 1",
            "FAILURE\n3 tests failed, exit status 1",
            "ALL_GREEN",
            "grep: no match found",
            "curl: (22) The requested URL returned error: 404",
        ] {
            assert!(
                !command_looks_broken(normal),
                "业务输出不该误报为命令没跑对：{normal}"
            );
        }
    }

    #[test]
    fn 首跑命令没跑对_信封带warning_正常输出不带() {
        let bad = first_run_envelope(
            "ci",
            "'$tok' is not recognized as an internal or external command",
            false,
            30,
            1800,
        );
        let v: serde_json::Value = serde_json::from_str(&bad).unwrap();
        assert!(
            v["firstRunWarning"]
                .as_str()
                .unwrap()
                .contains("命令没跑对"),
            "命中强特征应带提示：{bad}"
        );

        let good = first_run_envelope("ci", "ALL_GREEN", true, 30, 1800);
        let v: serde_json::Value = serde_json::from_str(&good).unwrap();
        assert!(
            v.get("firstRunWarning").is_none(),
            "正常输出不该带 warning：{good}"
        );
    }

    #[test]
    fn 首跑信封_shellhint_跟bash工具同源() {
        let env = first_run_envelope("ci", "ALL_GREEN", true, 30, 1800);
        let v: serde_json::Value = serde_json::from_str(&env).unwrap();
        assert_eq!(
            v["shellHint"].as_str().unwrap(),
            crate::platform::shell_hint(),
            "watchdog 首跑信封的 shellHint 必须与 bash 工具的 shellHint 同源"
        );
    }

    /// ⭐ WatchdogRow 出去必须带 `agent`（camelCase 下就是 agent，没有下划线问题）。
    /// 坑跟 `live_process_serializes_to_camel_case` 同源：前端 interface 声明了 agent，
    /// 后端漏填 ⇒ 编译全绿、运行值 undefined ⇒ 侧栏永远认不出 watchdog 是谁的。
    #[test]
    fn watchdog_row_序列化带_agent_归属() {
        let tag = format!("wd-row-agent-{}", std::process::id());
        let params = StartParams {
            tag: tag.clone(),
            command: "echo never".into(), // 不命中，留着别让它自清
            match_regex: r"^NO_MATCH_EVER$".into(),
            interval_secs: 3600,
            timeout_secs: 3600,
        };
        start(params, Arc::new(NoopNotifier), "t2").unwrap();
        let row = list_rows_inner(None)
            .into_iter()
            .find(|r| r.tag == tag)
            .expect("该在里面");
        let v = serde_json::to_value(&row).unwrap();
        assert_eq!(v["agent"], "t2", "归属要带出去（camelCase）：{v}");
        assert_eq!(v["tag"], tag);
        // 清理：stop 掉，别让轮询线程留着
        let _ = stop(&tag);
    }

    /// ⭐ `list_rows_for_ipc(Some(agent))` 只返回那个 agent 起的 watchdog。
    /// 这是「按 agent 过滤在后端做」的判据（业务归属在 core），前端拿到就能直接用。
    #[test]
    fn list_rows_for_ipc_按_agent_过滤() {
        let tag_a = format!("wd-filter-a-{}", std::process::id());
        let tag_b = format!("wd-filter-b-{}", std::process::id());
        for (tag, agent) in [(&tag_a, "t1"), (&tag_b, "t2")] {
            start(
                StartParams {
                    tag: tag.clone(),
                    command: "echo never".into(),
                    match_regex: r"^NO_MATCH_EVER$".into(),
                    interval_secs: 3600,
                    timeout_secs: 3600,
                },
                Arc::new(NoopNotifier),
                agent,
            )
            .unwrap();
        }
        let for_t1 = list_rows_for_ipc(Some("t1"));
        assert!(for_t1.iter().any(|r| r.tag == tag_a && r.agent == "t1"));
        assert!(
            !for_t1.iter().any(|r| r.tag == tag_b),
            "t1 不该看到 t2 的 watchdog"
        );
        let for_t2 = list_rows_for_ipc(Some("t2"));
        assert!(for_t2.iter().any(|r| r.tag == tag_b && r.agent == "t2"));
        assert!(
            !for_t2.iter().any(|r| r.tag == tag_a),
            "t2 不该看到 t1 的 watchdog"
        );
        // None = 两个都看得到（侧栏全量拉取那条路）
        let all = list_rows_for_ipc(None);
        assert!(all.iter().any(|r| r.tag == tag_a) && all.iter().any(|r| r.tag == tag_b));
        let _ = stop(&tag_a);
        let _ = stop(&tag_b);
    }

    #[test]
    fn 非法正则当场拒() {
        let params = StartParams {
            tag: "t".into(),
            command: "echo hi".into(),
            match_regex: "[".into(), // 非法
            interval_secs: 1,
            timeout_secs: 10,
        };
        let err = start(params, Arc::new(NoopNotifier), "agent").unwrap_err();
        assert!(err.contains("不是合法正则"), "{err}");
    }

    #[test]
    fn 首跑真跑命令_回显真实输出() {
        let params = StartParams {
            tag: format!("ftp-{}", std::process::id()),
            command: "echo ALL_GREEN".into(),
            match_regex: r"^ALL_GREEN$".into(),
            interval_secs: 1,
            timeout_secs: 30,
        };
        let out = start(params, Arc::new(NoopNotifier), "agent").unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["firstMatched"], true, "首跑命中应回显 true：{out}");
        assert!(v["firstOutput"].as_str().unwrap().contains("ALL_GREEN"));
        // 清理：stop 掉，别让轮询线程留着
        let _ = stop(&format!("ftp-{}", std::process::id()));
    }

    struct NoopNotifier;
    impl ProcessNotifier for NoopNotifier {
        fn finished(&self, _agent: &str, _notice: crate::ports::ProcessNotice) {}
        fn stalled(&self, _agent: &str, _notice: crate::ports::ProcessStall) {}
        // notify 用默认空实现——正好验「加默认方法不破坏现有 impl」
    }

    /// 记录 notify 收到的（agent, text）—— 验唤醒通道真通。
    struct RecordingNotifier(std::sync::Mutex<Vec<(String, String)>>);
    impl ProcessNotifier for RecordingNotifier {
        fn finished(&self, _agent: &str, _notice: crate::ports::ProcessNotice) {}
        fn stalled(&self, _agent: &str, _notice: crate::ports::ProcessStall) {}
        fn notify(&self, agent: &str, text: String) {
            self.0.lock().unwrap().push((agent.to_string(), text));
        }
    }

    fn test_ctx(notifier: Arc<dyn ProcessNotifier>) -> WatchdogContext {
        WatchdogContext {
            notifier,
            agent: "t2".to_string(),
            tag: "ci-443".to_string(),
            command: "echo hi".to_string(),
            match_regex: Regex::new(r"^hi$").unwrap(),
            interval: Duration::from_secs(1),
            timeout: Duration::from_secs(1800),
            cancelled: Arc::new(AtomicBool::new(false)),
            active_group: Arc::new(Mutex::new(None)),
        }
    }

    #[test]
    fn 达成通知_走notify_且文案是watchdog自带不是后台结束() {
        let rec = Arc::new(RecordingNotifier(std::sync::Mutex::new(vec![])));
        let ctx = test_ctx(rec.clone());
        notify(&ctx, Terminal::Matched("ALL_GREEN".to_string()));
        let got = rec.0.lock().unwrap();
        assert_eq!(got.len(), 1, "恰好一条通知");
        assert_eq!(got[0].0, "t2", "通知发给发起的 agent");
        assert!(
            got[0].1.contains("watchdog"),
            "文案自带 watchdog 标记：{}",
            got[0].1
        );
        assert!(got[0].1.contains("达成"), "文案说「达成」：{}", got[0].1);
        assert!(
            !got[0].1.contains("后台") && !got[0].1.contains("取输出"),
            "绝不能复用 ProcessNotice 那句「后台结束 / 取输出」：{}",
            got[0].1
        );
    }

    #[test]
    fn 超时和失败通知文案各自独立() {
        let rec = Arc::new(RecordingNotifier(std::sync::Mutex::new(vec![])));
        let ctx = test_ctx(rec.clone());
        notify(&ctx, Terminal::Timeout);
        notify(
            &ctx,
            Terminal::SpawnFailed("[命令无法启动] boom".to_string()),
        );
        let got = rec.0.lock().unwrap();
        assert_eq!(got.len(), 2);
        assert!(got[0].1.contains("超时"), "{}", got[0].1);
        assert!(
            got[1].1.contains("失败") && got[1].1.contains("boom"),
            "{}",
            got[1].1
        );
        assert_ne!(got[0].1, got[1].1, "超时和失败文案不能撞");
    }

    /// 达成后条目要从 registry 自清——用户实测「通知到了但 list 还在涨秒数」。
    #[test]
    fn 达成后注册表自动清理_条目不再残留() {
        let tag = format!("v221-clean-{}", std::process::id());
        let params = StartParams {
            tag: tag.clone(),
            command: "echo V221_DONE".into(),
            match_regex: r"^V221_DONE$".into(),
            interval_secs: 1,
            timeout_secs: 30,
        };
        start(params, Arc::new(NoopNotifier), "t2").unwrap();
        // poll_loop 首轮就命中 → 等注册表把它清掉（带超时，避免死等）。
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let present = list_rows_inner(None).iter().any(|r| r.tag == tag);
            if !present {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "达成后条目应自动从 registry 移除，但仍残留：{tag}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// ABA：旧线程迟到退出不能误删「stop 后同 tag 重启」的新任务。
    #[test]
    fn 终局清理不误删同tag新任务_aba() {
        let tag = format!("v221-aba-{}", std::process::id());
        let cancelled_a = Arc::new(AtomicBool::new(false));
        let cancelled_b = Arc::new(AtomicBool::new(false));
        {
            let mut reg = WATCHDOG_REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
            reg.insert(
                tag.clone(),
                WatchdogEntry {
                    tag: tag.clone(),
                    agent: "t2".into(),
                    command: "echo A".into(),
                    interval: Duration::from_secs(1),
                    started_at: Instant::now(),
                    cancelled: cancelled_a.clone(),
                    active_group: Arc::new(Mutex::new(None)),
                },
            );
        }
        // B 顶掉 A（模拟 stop A + start 同 tag 的 B，cancelled 是全新 Arc）
        {
            let mut reg = WATCHDOG_REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
            reg.insert(
                tag.clone(),
                WatchdogEntry {
                    tag: tag.clone(),
                    agent: "t2".into(),
                    command: "echo B".into(),
                    interval: Duration::from_secs(1),
                    started_at: Instant::now(),
                    cancelled: cancelled_b.clone(),
                    active_group: Arc::new(Mutex::new(None)),
                },
            );
        }
        // 旧 A 的迟到清理：不能删掉 B
        remove_self(&tag, &cancelled_a);
        assert!(
            list_rows_inner(None)
                .iter()
                .any(|r| r.tag == tag && r.command == "echo B"),
            "旧线程的迟到清理误删了同 tag 的新任务"
        );
        // B 自己的清理：应该生效
        remove_self(&tag, &cancelled_b);
        assert!(
            !list_rows_inner(None).iter().any(|r| r.tag == tag),
            "B 自己的清理应生效"
        );
    }
}
