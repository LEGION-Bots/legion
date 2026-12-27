//! **保活重启**（#314 批 2）—— 调用时发现 server 挂了就救一次。
//!
//! # 怎么证明「真的重启了」
//!
//! 只看「调用成功了」不够：那分不清「重启过」和「压根没挂」。
//! 所以 fixture 每启动一次就往 `LEGION_FIXTURE_START_LOG` 追加一行 pid，
//! 测试**数行数** —— 这是重启次数的唯一可信证据。
//!
//! # 三条边界（对应 §11.5 批 2）
//!
//! | 边界 | 测试 |
//! |---|---|
//! | 进程死了 ⇒ 重启一次并重试成功 | 进程被杀之后_调用会救活一次 |
//! | 业务错误**绝不**触发重启 | 业务错误不触发重启 |
//! | 救不活 ⇒ 如实报 Failed | 救不活就如实报_不假装成功 |

use std::path::PathBuf;

use legion_core::domain::mcp::{McpError, McpServerConfig, McpServerStatus, McpTransport};
use legion_core::McpManager;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/minimal_mcp_server.py")
}

/// 造一个 server：每次启动往 `log` 追加一行 pid。
fn server(id: &str, log: &std::path::Path, max_starts: Option<u32>) -> McpServerConfig {
    let mut env = vec![(
        "LEGION_FIXTURE_START_LOG".to_string(),
        log.to_string_lossy().to_string(),
    )];
    if let Some(n) = max_starts {
        env.push(("LEGION_FIXTURE_MAX_STARTS".to_string(), n.to_string()));
    }
    McpServerConfig {
        icon: None,
        dgc_credential: false,

        owner: None,
        tools_filter: Default::default(),
        enabled: true,
        id: id.to_string(),
        name: id.to_string(),
        transport: McpTransport::Stdio {
            command: "python3".to_string(),
            args: vec![fixture().to_string_lossy().to_string()],
            env,
        },
    }
}

/// 一个**独立**的标记文件路径（文件本身还不存在，由被测子进程创建）。
///
/// ## ⚠️ 唯一性**不能靠时钟**（#958）
///
/// 这里原来是 `pid + 纳秒`，注释还写着「只有 tag 不一样是不够的」——
/// 那半句对，但 `pid` 半是**假的**：同一 test binary 里的测试跑在**同一个进程**里，
/// `std::process::id()` 恒定，唯一的变量就只剩那串纳秒。
/// 而 `SystemTime::now()` 在同一进程内高频取样会拿到**重复值**
/// （实测：Windows 上 6000 次取样仅 1246 个不同值，重复率 79.2%；
/// macOS 时钟粒度 1µs，更粗）。
///
/// ⇒ 交给 `tempfile`：它建目录**失败时重试**，不靠时钟赌。
///
/// ⚠️ 要把返回的 `TempDir` **一起存住**（`let (_d, log) = …`）—— 它一 drop 目录就没了。
fn tmp_file(tag: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix(&format!("legion-keepalive-{tag}-"))
        .tempdir()
        .expect("建临时目录失败");
    let log = dir.path().join("starts.log");
    (dir, log)
}

/// 数「它被起了几次」。
fn starts(log: &std::path::Path) -> usize {
    std::fs::read_to_string(log)
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

/// 从日志里读最后一次启动的 pid（fixture 写的）。
fn last_pid(log: &std::path::Path) -> u32 {
    std::fs::read_to_string(log)
        .expect("读不到启动日志")
        .lines()
        .rfind(|l| !l.trim().is_empty())
        .expect("启动日志是空的")
        .trim()
        .parse()
        .expect("pid 不是数字")
}

/// 硬杀掉那个子进程（模拟「server 自己崩了」）。
///
/// ## 为什么调 `spawn::kill_pid_hard` 而不是自己敲 `kill -9`（issue #338）
///
/// 原来这里是：
///
/// ```rust,ignore
/// Command::new("kill").arg("-9").arg(pid)      // Windows 上没有任何 kill.exe
/// Command::new("kill").arg("-0").arg(pid)      // 同上，探活也没有
/// ```
///
/// | 平台 | 原写法 | 结果 |
/// |---|---|---|
/// | Linux（CI） | `kill` 在 PATH 里 | ✅ 绿 |
/// | **Windows** | 没有原生 `kill.exe`（Git Bash 那个是 MSYS 的，**只认 MSYS 管的进程**） | ❌ `执行 kill 失败` panic |
///
/// ⇒ 这两条用例在 Windows 上**从来没绿过**，而 CI 只在 Linux 跑 ⇒ 永远发现不了。
///
/// ## 为什么不在这里写 `#[cfg(windows)] taskkill`
///
/// 那会让「怎么杀进程」这件事长在**测试**里，而 `spawn.rs` 已经是全仓唯一
/// 该知道平台生杀差异的地方（`ProcessGroup` / `configure_process_group` 都在这）。
/// ⇒ 收到 `spawn::kill_pid_hard` / `spawn::pid_alive`，测试零平台分支。
fn kill9(pid: u32) {
    legion_core::spawn::kill_pid_hard(pid).expect("硬杀进程失败");
    // 等它真的退（信号发出 ≠ 已经退出）
    for _ in 0..50 {
        if !legion_core::spawn::pid_alive(pid) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("kill9 之后 pid {pid} 还活着 —— 没杀掉");
}

/// ⭐ **主判据**：进程死了 ⇒ 救一次 ⇒ 这次调用还能成功。
#[test]
fn 进程被杀之后_调用会救活一次() {
    let (_d, log) = tmp_file("revive");
    let mut m = McpManager::new();
    m.register(server("probe", &log, None)).expect("注册失败");
    m.start("probe").expect("第一次起不来");
    assert_eq!(starts(&log), 1, "应该起了一次");

    kill9(last_pid(&log));

    // 关键：这次调用面对的是一个**死掉的** server
    let got = m
        .call_tool("probe", "echo", serde_json::json!({"text": "救活了吗"}))
        .expect("应该被救活");

    assert_eq!(starts(&log), 2, "应该重启了一次（起两次）");
    // 拿到的确实是新进程算出来的结果
    let s = serde_json::to_string(&got).unwrap();
    assert!(s.contains("救活了吗"), "工具结果不对：{:?}", s);

    // 状态回到 Ready（不是停在 Stopped）
    let st = m
        .list()
        .into_iter()
        .find(|(id, _, _)| *id == "probe")
        .map(|(_, _, s)| s);
    assert!(
        matches!(st, Some(McpServerStatus::Ready(_))),
        "救活后应该是 Ready"
    );
}

/// ⭐⭐ **业务错误绝不重试** —— 防「重复副作用」的那条线。
///
/// 调一个不存在的工具 ⇒ server 回 JSON-RPC error ⇒ 那是**业务结果**。
/// 如果实现写成「失败就重启重试」，这里会看到起 2 次。
#[test]
fn 业务错误不触发重启() {
    let (_d, log) = tmp_file("bizerr");
    let mut m = McpManager::new();
    m.register(server("probe", &log, None)).expect("注册失败");
    m.start("probe").expect("起不来");

    let e = m
        .call_tool("probe", "没有这个工具", serde_json::json!({}))
        .expect_err("应该报错");

    // 是业务错（Protocol），不是传输错
    assert!(
        matches!(e, McpError::Protocol(_)),
        "应该是 Protocol 错，实际：{:?}",
        e
    );
    // ⭐ 核心断言：**没有重启**
    assert_eq!(starts(&log), 1, "业务错误不许触发重启（会重复副作用）");
}

/// ⭐ **救不活就如实报** —— 不许假装成功，也不许把状态留在假的 Ready。
#[test]
fn 救不活就如实报_不假装成功() {
    let (_d, log) = tmp_file("cantrevive");
    let mut m = McpManager::new();
    // 只允许起 1 次：第一次成功，重启那次直接退出 ⇒ 握手失败
    m.register(server("probe", &log, Some(1)))
        .expect("注册失败");
    m.start("probe").expect("第一次起不来");
    kill9(last_pid(&log));

    let e = m
        .call_tool("probe", "echo", serde_json::json!({"text": "x"}))
        .expect_err("救不活就该报错");

    // ⚠️ 报错要带原因 —— 「failed」三个字不算日志
    let msg = e.to_string();
    assert!(!msg.trim().is_empty(), "错误必须有内容");

    // ⭐ 状态必须落 Failed（不许停在 Ready 假装还能用）
    let st = m
        .list()
        .into_iter()
        .find(|(id, _, _)| *id == "probe")
        .map(|(_, _, s)| s.clone())
        .expect("注册表里应该有它");
    match st {
        McpServerStatus::Failed { why, .. } => {
            assert!(!why.trim().is_empty(), "Failed 必须带原因");
        }
        other => panic!("救不活之后应该是 Failed，实际：{:?}", other),
    }

    // 只重启了**一次**（不是没完没了地试）
    assert_eq!(starts(&log), 1, "重启那次直接退出了，不该反复试");
}
