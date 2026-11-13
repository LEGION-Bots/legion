//! **启动即拉起**（#314 批 1）—— `start_all` 的三条约束。
//!
//! | 约束 | 断言在哪 |
//! |---|---|
//! | **并发起，不串行** | `三个_server_同时连_总耗时小于串行和` |
//! | **起不来不阻塞别人** | `一个起不来_其余照常起来` |
//! | **enabled = false 不拉** | `停用的不拉起来` |
//!
//! ⚠️ 为什么用**真 manager + 真 transport**（而不是 mock）：
//! `start_all` 的价值全在「真的 spawn / 真的握手」上。用假 transport 测，
//! 只能证明「我调了 start」，证明不了「进程真的起来了、工具真的拿到了」。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use legion_core::domain::mcp::{McpServerConfig, McpServerStatus, McpTransport};
use legion_core::mcp::{spawn_start_all, start_all};
use legion_core::McpManager;

/// 内置 stopwatch —— 真握手、真 `tools/list`，但**不用**spawn 外部进程。
fn builtin(id: &str) -> McpServerConfig {
    McpServerConfig {
        owner: None,
        tools_filter: Default::default(),
        enabled: true,
        id: id.to_string(),
        name: id.to_string(),
        transport: McpTransport::InProcess {
            builtin: "stopwatch".to_string(),
        },
    }
}

/// 一个**保证起不来**的 stdio server（命令不存在）。
fn broken(id: &str) -> McpServerConfig {
    McpServerConfig {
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
    m.register(builtin("zzz-good")).expect("注册失败");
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
    let mut off = builtin("stopwatch-off");
    off.enabled = false;
    m.register(off).expect("注册失败");
    m.register(builtin("stopwatch-on")).expect("注册失败");
    let shared = shared(m);

    let report = start_all(&shared);

    assert_eq!(
        report.disabled,
        vec!["stopwatch-off".to_string()],
        "{report:?}"
    );
    assert_eq!(
        report.started,
        vec!["stopwatch-on".to_string()],
        "{report:?}"
    );
    // 停用的那个必须**还是 Stopped** —— 不能「报告说跳过了，其实起了」
    assert!(
        matches!(
            status_of(&shared, "stopwatch-off"),
            McpServerStatus::Stopped
        ),
        "停用的不该被起"
    );
}

/// ⭐ **幂等**：已经在跑的**不重建**。
///
/// 这条不是优化，是**正确性** —— 有状态的 server（秒表）重建 = 清库，
/// 表现是「我的表自己消失」。`start()` 原本就有这条短路，
/// `start_all` 不能绕过它。
#[test]
fn 已经在跑的不重建() {
    let mut m = McpManager::new();
    m.register(builtin("stopwatch")).expect("注册失败");
    m.start("stopwatch").expect("第一次起不来");
    let shared = shared(m);

    let report = start_all(&shared);

    assert_eq!(report.already, vec!["stopwatch".to_string()], "{report:?}");
    assert!(report.started.is_empty(), "不该重复起：{report:?}");
}

/// ⭐ **并发，不串行** —— 用一个**真的会慢**的 server 量出来。
///
/// ## 为什么必须让它慢
///
/// 内置 server（stopwatch）握手是微秒级，串行和并发**量不出差别** ——
/// 那种断言等于恒真（踩过：断言引用被测常量 = 自己骗自己）。
/// 所以这里用 python fixture + `LEGION_FIXTURE_STARTUP_DELAY_MS`，
/// 每个 server 起来前 sleep 400ms：
///
/// | 实现 | 预期总耗时 |
/// |---|---|
/// | 串行（`for` 循环） | ≥ 800ms |
/// | **并发（`scope.spawn`）** | ≈ 400ms |
///
/// ⚠️ 阈值取 650ms：离两边都留余量，但**方向是死的** ——
/// 把 `scope.spawn` 改回 `for` 循环，这里必红。
#[test]
fn 两个_server_是并发连的() {
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/minimal_mcp_server.py");
    let slow = |id: &str| McpServerConfig {
        owner: None,
        tools_filter: Default::default(),
        enabled: true,
        id: id.to_string(),
        name: id.to_string(),
        transport: McpTransport::Stdio {
            command: "python3".to_string(),
            args: vec![script.to_string_lossy().to_string()],
            // ⚠️ 每个 server 自己一份 env ⇒ 延迟是**各自**的，不共享
            env: vec![(
                "LEGION_FIXTURE_STARTUP_DELAY_MS".to_string(),
                "400".to_string(),
            )],
        },
    };

    let mut m = McpManager::new();
    m.register(slow("slow-1")).expect("注册失败");
    m.register(slow("slow-2")).expect("注册失败");
    let shared = shared(m);

    let t = Instant::now();
    let report = start_all(&shared);
    let elapsed = t.elapsed();

    assert_eq!(report.started.len(), 2, "两个都该起来：{report:?}");
    // 串行至少 800ms；并发 ≈ 400ms。650ms 是分界线。
    assert!(
        elapsed < std::time::Duration::from_millis(650),
        "start_all 应该是**并发**的：两个各 400ms 的 server 花了 {elapsed:?} \
         （>650ms 说明退回成串行了）"
    );
}

/// ⭐ 后台线程版：`spawn_start_all` 起完能 join 回账（启动路径不用等它）。
#[test]
fn 后台启动也能拿到账() {
    let mut m = McpManager::new();
    m.register(builtin("bg")).expect("注册失败");
    let shared = shared(m);

    let handle = spawn_start_all(Arc::clone(&shared)).expect("开线程失败");
    let report = handle.join().expect("线程 panic");

    assert_eq!(report.started, vec!["bg".to_string()]);
    assert!(matches!(
        status_of(&shared, "bg"),
        McpServerStatus::Ready(_)
    ));
}
