//! **一个 server 卡住时，别的还该照常干活**（#812 拆锁，2026-11-22）。
//!
//! # 这条测试防的是什么
//!
//! 拆锁之前：`tools/call` 只能走 `McpManager::call_tool(&mut self)` ⇒ 调用方
//! 必须握着**整把** manager 锁。而它是一次真往返（stdio 读写 / http 请求，
//! 最长 `HTTP_TIMEOUT_GLOBAL` = 120s）。一个 server 不吭声 ⇒
//!
//! ```text
//! agent A 调 hangy.hang   → 持锁 …
//! agent B 调 brisk.echo   → 等锁（本来 5ms 的事，变成 120s）
//! 界面刷新 MCP 面板        → 等锁
//! HUD 态势                 → 等锁
//! ```
//!
//! 拆锁之后：短锁拿一个 `ServerHandle`，锁放掉，只锁**那一个 server**。
//!
//! # 判据（三条，缺一条都不算）
//!
//! | # | 判据 | 反例长什么样 |
//! |---|---|---|
//! | ① | `list()` 在别人卡着时能拿到锁 | 拿不到锁 / 等到调用结束才返回 |
//! | ② | 另一个 server 的调用**照常快** | 被拖到 6 秒（= 跟着排队）|
//! | ③ | **卡住的那个真的卡住了** | 它其实早返回 ⇒ ①② 是假绿 |
//!
//! ⚠️ 判据 ③ 是这条测试的命门：没有它，「另一个很快就回来了」可能只是
//! 因为 `hang` 工具压根没挂住。所以夹具进到 `hang` 里会写一行标记文件，
//! 测试**等标记出现**才开始量 —— 条件是被造出来之后才比较的。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use legion_core::domain::mcp::{McpError, McpServerConfig, McpServerStatus, McpTransport};
use legion_core::mcp::manager::{call_tool_shared, start_all};
use legion_core::McpManager;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hang_mcp_server.py")
}

/// 一个**独立**的标记文件路径（文件本身还不存在，由被测子进程创建）。
///
/// ## ⚠️ 唯一性**不能靠时钟**（#958）
///
/// 这里原来是 `pid + 纳秒 + tag`，注释还写着「带上 pid + 纳秒：同进程并行跑的测试会撞」——
/// 结论对、**修法错**：同一 test binary 里的测试本来就跑在**同一个进程**里，
/// `pid` 恒定，真正想防的那个撞它一点也没防住。
/// 而 `SystemTime::now()` 在同一进程内高频取样会拿到**重复值**
/// （实测：Windows 上 6000 次取样仅 1246 个不同值，重复率 79.2%）。
///
/// ⇒ 交给 `tempfile`：它建目录**失败时重试**，不靠时钟赌。
///
/// ⚠️ 要把返回的 `TempDir` **一起存住** —— 它一 drop 目录就没了。
fn mark_path(tag: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix(&format!("legion-splitlock-{tag}-"))
        .tempdir()
        .expect("建临时目录失败");
    let mark = dir.path().join("fixture.mark");
    (dir, mark)
}

fn server(id: &str, mark: &std::path::Path, hang_secs: u32) -> McpServerConfig {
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
            env: vec![
                (
                    "LEGION_FIXTURE_MARK".to_string(),
                    mark.to_string_lossy().to_string(),
                ),
                (
                    "LEGION_FIXTURE_HANG_SECS".to_string(),
                    hang_secs.to_string(),
                ),
            ],
        },
    }
}

fn lines_in(mark: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(mark)
        .map(|s| s.lines().map(|l| l.trim().to_string()).collect())
        .unwrap_or_default()
}

/// 等到标记文件里出现某一行（最多 `limit`）。等不到 ⇒ 条件没造出来，直接失败。
fn wait_for_line(mark: &std::path::Path, needle: &str, limit: Duration) {
    let t0 = Instant::now();
    while t0.elapsed() < limit {
        if lines_in(mark).iter().any(|l| l == needle) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!(
        "{:?} 里没等到「{}」—— 这一步没发生，后面的结论都不算数。实际内容：{:?}",
        mark,
        needle,
        lines_in(mark)
    );
}

/// 起两个 server：`hangy`（会挂住）+ `brisk`（正常）。
///
/// ⚠️ **两个各用一份标记文件** —— 共用一个的话分不清哪个 pid 属于谁
/// （`kill` 的那个和 `call` 的那个必须是同一个，否则「救活」验的就不是它）。
fn two_servers(
    hangy_mark: &std::path::Path,
    brisk_mark: &std::path::Path,
    hang_secs: u32,
) -> Arc<Mutex<McpManager>> {
    let shared = Arc::new(Mutex::new(McpManager::new()));
    {
        let mut m = shared.lock().unwrap();
        m.register(server("hangy", hangy_mark, hang_secs)).unwrap();
        m.register(server("brisk", brisk_mark, hang_secs)).unwrap();
    }
    let rep = start_all(&shared);
    assert!(
        rep.failed.is_empty(),
        "两个 server 都应该起来，失败的：{:?}",
        rep.failed
    );
    shared
}

// ============================================================================
// ① 主判据
// ============================================================================

/// ⭐ **一个 server 卡着的时候，别人不该跟着排队。**
#[test]
fn 一个server卡住时_别的server和list都不排队() {
    let (_d1, mark) = mark_path("queue-hangy");
    let (_d2, brisk_mark) = mark_path("queue-brisk");
    let shared = two_servers(&mark, &brisk_mark, 6);

    // 后台：调 hangy.hang —— 它会挂 6 秒
    let s2 = Arc::clone(&shared);
    let t = std::thread::spawn(move || {
        let t0 = Instant::now();
        let r = call_tool_shared(&s2, "hangy", "hang", serde_json::json!({}));
        (t0.elapsed(), r)
    });

    // ⭐ 等它**真的进到 hang 里**（否则下面两条是假绿）
    wait_for_line(&mark, "hang-entered", Duration::from_secs(15));

    // ── 判据 ①：`list()` 能拿到锁（1 秒内；拆锁前会等到 6 秒后）──
    let t0 = Instant::now();
    let count = loop {
        match shared.try_lock() {
            Ok(g) => break g.list().len(),
            Err(std::sync::TryLockError::WouldBlock) => {
                assert!(
                    t0.elapsed() < Duration::from_secs(1),
                    "hangy 卡着的时候 `list()` 拿不到 manager 锁 —— 全平台还在排队（{:?} 都没拿到）",
                    t0.elapsed()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(std::sync::TryLockError::Poisoned(_)) => panic!("manager 锁中毒"),
        }
    };
    assert_eq!(count, 2, "注册表里应该有 2 个 server");

    // ── 判据 ②：调**另一个** server 照常快 ──
    let t0 = Instant::now();
    let out = call_tool_shared(
        &shared,
        "brisk",
        "echo",
        serde_json::json!({"text": "还活着"}),
    )
    .expect("brisk.echo 应该成功");
    let took = t0.elapsed();
    assert!(
        took < Duration::from_secs(2),
        "brisk.echo 花了 {:?} —— 说明它在等 hangy 的锁（拆锁失败）",
        took
    );
    assert!(
        serde_json::to_string(&out).unwrap().contains("还活着"),
        "brisk 的结果不对：{out:?}"
    );

    // ── 判据 ③：卡住的那个**真的**卡住了（不是早返回）──
    let (hung_for, r) = t.join().expect("调用线程 panic 了");
    assert!(
        hung_for >= Duration::from_secs(5),
        "hangy.hang 只花了 {:?} 就返回了 ⇒ 它压根没挂住，上面两条判据不算数",
        hung_for
    );
    assert!(r.is_ok(), "挂完之后应该正常返回：{:?}", r.err());
}

// ============================================================================
// ② 保活不能因为拆锁丢掉
// ============================================================================

/// ⭐ **生产路径（`call_tool_shared`）也得保住「进程死了救一次」。**
///
/// 拆锁把调用拆成了「短锁 + 锁外」，一不留神就会把保活那段留在旧路径上 ——
/// 那样测试全绿（它们调 `McpManager::call_tool`），而生产（走 shared）不救。
#[test]
fn 共享路径的保活还在_进程被杀之后救一次() {
    let (_d1, hangy_mark) = mark_path("revive-hangy");
    let (_d2, mark) = mark_path("revive-brisk");
    let shared = two_servers(&hangy_mark, &mark, 6);

    // 找到 **brisk** 的 pid 并硬杀（各用一份标记 ⇒ 不会杀错）
    let pids: Vec<u32> = lines_in(&mark)
        .iter()
        .filter_map(|l| l.strip_prefix("start ").and_then(|p| p.trim().parse().ok()))
        .collect();
    assert_eq!(pids.len(), 1, "brisk 应该只起了一个进程：{pids:?}");
    let pid = pids[0];
    legion_core::spawn::kill_pid_hard(pid).expect("硬杀失败");
    for _ in 0..50 {
        if !legion_core::spawn::pid_alive(pid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!legion_core::spawn::pid_alive(pid), "没杀掉 pid {pid}");

    let before = lines_in(&mark)
        .iter()
        .filter(|l| l.starts_with("start "))
        .count();
    let out = call_tool_shared(
        &shared,
        "brisk",
        "echo",
        serde_json::json!({"text": "起来了没"}),
    )
    .expect("应该被救活");
    assert!(
        serde_json::to_string(&out).unwrap().contains("起来了没"),
        "救活之后的结果不对：{out:?}"
    );
    let after = lines_in(&mark)
        .iter()
        .filter(|l| l.starts_with("start "))
        .count();
    assert!(
        after > before,
        "进程被杀了却没重启（start 记录 {before} → {after}）—— 保活在拆锁时丢了"
    );
}

/// ⭐ **业务错误不许触发重启** —— 拆锁之后这条边界也得在。
///
/// （重复副作用是最贵的 bug：删两次、发两条。）
#[test]
fn 共享路径的业务错误不触发重启() {
    let (_d1, hangy_mark) = mark_path("bizerr-hangy");
    let (_d2, mark) = mark_path("bizerr-brisk");
    let shared = two_servers(&hangy_mark, &mark, 6);
    let before = lines_in(&mark)
        .iter()
        .filter(|l| l.starts_with("start "))
        .count();

    let e = call_tool_shared(&shared, "brisk", "没有这个工具", serde_json::json!({}))
        .expect_err("应该报错");
    assert!(
        matches!(e, McpError::Protocol(_)),
        "不存在的工具应该是业务错（Protocol），实际：{e:?}"
    );

    let after = lines_in(&mark)
        .iter()
        .filter(|l| l.starts_with("start "))
        .count();
    assert_eq!(after, before, "业务错误触发了重启 —— 会重复副作用");
}

// ============================================================================
// ③ 停：卡着的时候也停得掉
// ============================================================================

/// ⭐ **调用卡着的时候，`shutdown` 不能等它。**
///
/// `client` 现在是 `Arc<Mutex<…>>`：正在跑的调用持着它。如果只靠
/// `Drop ⇒ 收进程`，那「用户点了停」要等这次调用结束（最长 120s）才生效。
/// 所以 `shutdown` 显式 `kill()` 进程组（见 `Entry.group` 的注释）。
#[test]
fn 调用卡着的时候_停得掉而且进程真的没了() {
    let (_d1, mark) = mark_path("stop-hangy");
    let (_d2, brisk_mark) = mark_path("stop-brisk");
    let shared = two_servers(&mark, &brisk_mark, 20); // 挂久一点，确保我们停的时候它还在挂着

    let s2 = Arc::clone(&shared);
    let t = std::thread::spawn(move || {
        let t0 = Instant::now();
        let r = call_tool_shared(&s2, "hangy", "hang", serde_json::json!({}));
        (t0.elapsed(), r)
    });
    wait_for_line(&mark, "hang-entered", Duration::from_secs(15));

    // 停它 —— 必须立刻返回（不能等那 20 秒）
    let t0 = Instant::now();
    shared
        .lock()
        .expect("manager 锁中毒")
        .shutdown("hangy")
        .expect("shutdown 失败");
    let stopped_in = t0.elapsed();
    assert!(
        stopped_in < Duration::from_secs(2),
        "shutdown 花了 {:?} —— 它在等那次卡住的调用",
        stopped_in
    );

    // 卡着的那次调用应该**很快**收到 EOF 返回（而不是等满 20 秒）
    let (call_took, r) = t.join().expect("调用线程 panic 了");
    assert!(
        call_took < Duration::from_secs(10),
        "停掉之后那次调用还等了 {:?} —— 进程没被真的收掉",
        call_took
    );
    assert!(r.is_err(), "server 都被停了，这次调用不该成功");

    // 状态如实落 Stopped（不是还写着 Ready）
    let st = shared
        .lock()
        .unwrap()
        .status("hangy")
        .cloned()
        .expect("entry 不见了");
    assert!(
        matches!(st, McpServerStatus::Stopped),
        "停完状态应该是 Stopped，实际：{st:?}"
    );
}
