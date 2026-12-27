//! **启动即拉起**（#314 批 1）—— `start_all` 的三条约束。
//!
//! | 约束 | 断言在哪 |
//! |---|---|
//! | **并发起，不串行** | `两个_server_是并发连的` |
//! | **起不来不阻塞别人** | `一个起不来_其余照常起来` |
//! | **enabled = false 不拉** | `停用的不拉起来` |
//!
//! ⚠️ 为什么用**真 manager + 真 transport**（而不是 mock）：
//! `start_all` 的价值全在「真的 spawn / 真的握手」上。用假 transport 测，
//! 只能证明「我调了 start」，证明不了「进程真的起来了、工具真的拿到了」。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use legion_core::domain::mcp::{McpServerConfig, McpServerStatus, McpTransport};
use legion_core::mcp::{spawn_start_all, start_all};
use legion_core::McpManager;

/// **真能起来**的测试夹具 server（python3 + `tests/fixtures/probe_mcp_server.py`）：
/// 真握手、真 `tools/list`。（内置 MCP App 已于 2026-12-19 废弃，没有进程内内置 server 了。）
fn runnable(id: &str) -> McpServerConfig {
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/probe_mcp_server.py");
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
            args: vec![script.to_string_lossy().to_string()],
            env: vec![],
        },
    }
}

/// 一个**保证起不来**的 stdio server（命令不存在）。
fn broken(id: &str) -> McpServerConfig {
    McpServerConfig {
        icon: None,
        dgc_credential: false,

        owner: None,
        tools_filter: Default::default(),
        enabled: true,
        id: id.to_string(),
        name: id.to_string(),
        transport: McpTransport::Stdio {
            command: "__legion_test_no_such_binary__".to_string(),
            args: vec![],
            env: vec![],
        },
    }
}

fn shared(m: McpManager) -> Arc<Mutex<McpManager>> {
    Arc::new(Mutex::new(m))
}

fn status_of(shared: &Arc<Mutex<McpManager>>, id: &str) -> McpServerStatus {
    let m = shared.lock().expect("锁中毒");
    m.list()
        .into_iter()
        .find(|(sid, _, _)| *sid == id)
        .map(|(_, _, s)| s.clone())
        .unwrap_or_else(|| panic!("注册表里没有 {id}"))
}

/// ⭐ **主判据**：一个坏 server 不该拖垮其余。
///
/// 这条守的是「起不来不阻塞别人」—— 如果实现里用 `?` 提前返回，
/// 后面那个好的就永远起不来，而这个测试会红。
#[test]
fn 一个起不来_其余照常起来() {
    let mut m = McpManager::new();
    // ⚠️ 顺序有讲究：坏的放**前面**，才能验「坏的不中断后面的」
    m.register(broken("aaa-broken")).expect("注册失败");
    m.register(runnable("zzz-good")).expect("注册失败");
    let shared = shared(m);

    let report = start_all(&shared);

    assert_eq!(
        report.started,
        vec!["zzz-good".to_string()],
        "好的应该起来：{report:?}"
    );
    assert_eq!(report.failed.len(), 1, "坏的应该记进 failed：{report:?}");
    assert_eq!(report.failed[0].0, "aaa-broken");
    // ⚠️ 失败原因不能是空的 —— 「failed」三个字不算日志
    assert!(!report.failed[0].1.is_empty(), "失败必须带原因：{report:?}");

    // 真的 Ready 了（不只是 report 说自己起了）
    assert!(
        matches!(status_of(&shared, "zzz-good"), McpServerStatus::Ready(_)),
        "注册表状态应该是 Ready"
    );
}

/// ⭐ `enabled = false` ⇒ **不拉起来**，且要**如实记账**（不是静默跳过）。
#[test]
fn 停用的不拉起来() {
    let mut m = McpManager::new();
    let mut off = runnable("ok-off");
    off.enabled = false;
    m.register(off).expect("注册失败");
    m.register(runnable("ok-on")).expect("注册失败");
    let shared = shared(m);

    let report = start_all(&shared);

    assert_eq!(report.disabled, vec!["ok-off".to_string()], "{report:?}");
    assert_eq!(report.started, vec!["ok-on".to_string()], "{report:?}");
    // 停用的那个必须**还是 Stopped** —— 不能「报告说跳过了，其实起了」
    assert!(
        matches!(status_of(&shared, "ok-off"), McpServerStatus::Stopped),
        "停用的不该被起"
    );
}

/// ⭐ **幂等**：已经在跑的**不重建**。
///
/// 这条不是优化，是**正确性** —— 有状态的 server 重建 = 清库，
/// 表现是「我的表自己消失」。`start()` 原本就有这条短路，
/// `start_all` 不能绕过它。
#[test]
fn 已经在跑的不重建() {
    let mut m = McpManager::new();
    m.register(runnable("ok")).expect("注册失败");
    m.start("ok").expect("第一次起不来");
    let shared = shared(m);

    let report = start_all(&shared);

    assert_eq!(report.already, vec!["ok".to_string()], "{report:?}");
    assert!(report.started.is_empty(), "不该重复起：{report:?}");
}

/// ⭐ **并发，不串行** —— 让两个 server **互相看得见**，判「事件」而不是「耗时」。
///
/// ## 为什么不再量耗时
///
/// 以前是「两个各 sleep 400ms 的 server，总耗时 < 650ms 就是并发」。
/// 那个判据在 runner 满载时**假红**（#1001 实测：并发 579–1091ms、串行 886–920ms，
/// **区间互相穿过** —— 满载并发的最慢值比空载串行的最快值还大，没有任何阈值能分开）。
///
/// ## 现在的判据
///
/// `minimal_mcp_server.py` 里加了一个**门闩**（见那边 `_join_gate` 的说明）：
/// 每个 server 启动后先往同一个目录写一个 marker，等目录里出现 2 个才继续握手。
///
/// | 实现 | 结果 |
/// |---|---|
/// | 并发（`scope.spawn`） | 两个进程互相看见 ⇒ 都握手 ⇒ `started.len() == 2` |
/// | 串行（改回 `for` 循环） | 第一个等不到第二个、超时退出 ⇒ 只起得来一个 ⇒ `started.len() == 1` |
///
/// ⚠️ 方向是死的：把 `manager.rs` 的 `scope.spawn` 改回 `for` 循环，这里必红。
/// 判的是「另一个进程当时**存不存在**」，负载推不动一个事件的有无。
#[test]
fn 两个_server_是并发连的() {
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/minimal_mcp_server.py");

    // ⚠️ **每个测试自己一个目录** —— 共用会串味：上一个测试留下的 marker
    //    会让门闩立刻通过，这条测试就变成恒绿了（比红更难发现）。
    let join_dir = tempfile::tempdir().expect("建临时目录");
    let dir = join_dir.path().to_string_lossy().to_string();

    let slow = |id: &str| McpServerConfig {
        icon: None,
        dgc_credential: false,

        owner: None,
        tools_filter: Default::default(),
        enabled: true,
        id: id.to_string(),
        name: id.to_string(),
        transport: McpTransport::Stdio {
            command: "python3".to_string(),
            args: vec![script.to_string_lossy().to_string()],
            env: vec![
                ("LEGION_FIXTURE_JOIN_DIR".to_string(), dir.clone()),
                ("LEGION_FIXTURE_JOIN_WAIT".to_string(), "2".to_string()),
            ],
        },
    };

    let mut m = McpManager::new();
    m.register(slow("slow-1")).expect("注册失败");
    m.register(slow("slow-2")).expect("注册失败");
    let shared = shared(m);

    let report = start_all(&shared);

    assert_eq!(
        report.started.len(),
        2,
        "并发起的那两个 server 应该都过门闩：{report:?}\n\
         （只起来 1 个通常意味着 start_all 退化成串行了 —— 门闩在等第二个进程，等不到就退出）"
    );

    // ⭐ **判据自身的判据**：门闩真的生效了吗？
    //
    // 若上面那两个 env 键名与 `minimal_mcp_server.py` 对不上（改了一边忘了另一边），
    // fixture 里的 `_join_gate()` 会在第一行直接 return —— 两个 server 立刻握手，
    // **串行也能过**，这条测试退化成恒绿。那种假绿比红难发现得多：它只有在
    // 真退化成串行的那天才会红，而那天你会以为是偶发。
    //
    // 门闩生效的唯一直接证据：目录里真的躺了两个进程写的 marker。
    let markers = std::fs::read_dir(join_dir.path())
        .expect("读门闩目录")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".marker"))
        .count();
    assert_eq!(
        markers, 2,
        "门闩没生效：目录里只有 {markers} 个 marker —— 多半是 env 键名与 \
         minimal_mcp_server.py 对不上，这条测试已经退化成恒绿了"
    );
}

/// ⭐ 后台线程版：`spawn_start_all` 起完能 join 回账（启动路径不用等它）。
#[test]
fn 后台启动也能拿到账() {
    let mut m = McpManager::new();
    m.register(runnable("bg")).expect("注册失败");
    let shared = shared(m);

    let handle = spawn_start_all(Arc::clone(&shared)).expect("开线程失败");
    let report = handle.join().expect("线程 panic");

    assert_eq!(report.started, vec!["bg".to_string()]);
    assert!(matches!(
        status_of(&shared, "bg"),
        McpServerStatus::Ready(_)
    ));
}
