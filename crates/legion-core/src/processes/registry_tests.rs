//! `processes::registry` 的行为测试。
//!
//! 每条都对应一个**会真的坑到人**的行为，不是凑覆盖率。
//!
//! ## ⚠️ 这些测试**真的会 spawn 进程**
//!
//! 不是 mock —— 进程表的价值恰恰在「和内核打交道」的那部分，
//! mock 掉就什么都没验到。
//!
//! ## ⚠️ 表是进程内全局的 ⇒ 用例之间会互相看见
//!
//! 每个用例开头 `reset()`。⚠️ 这只在**测试**里安全（生产没有「忘掉所有
//! 进程」这个语义）。并行跑的用例仍可能互相干扰 —— 所以：
//!
//! - 断言**不假设表里只有自己那一条**，一律按 id 找
//! - 涉及「总数」的断言用**前后差值**，不用绝对值
//! - 每个用例开头拿 [`super::TEST_SERIAL`]（照 `browser` 那套）

use std::process::Command;

use crate::processes::{self, types::ProcessKind, ProcessId, ProcessStatus};
use crate::spawn::ProcessGroup;

/// 起一个真进程并登记。返回它的 id。
///
/// ⚠️ 用 `sh -c sleep`（不是裸 `sleep`）：形状要和产品一样 ——
/// 产品起的是 shell，命令是 shell 的子进程。这样才验得到
/// 「杀整棵树」而不是「杀 shell」。
fn spawn_sleep(secs: u32, kind: ProcessKind) -> ProcessId {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!("sleep {secs}"));
    crate::spawn::configure_process_group(&mut cmd);

    let child = cmd.spawn().expect("起 sh 不该失败");
    let group = ProcessGroup::attach(&child);

    processes::register(
        child,
        group,
        "test-agent",
        kind,
        format!("sleep {secs}"),
        "/tmp",
    )
    .id
}

/// 每个用例开头清表 + **拿全局串行锁**。
///
/// ## ⚠️ 为什么 `reset` 不够
///
/// 清表只清了**当下**。锁要一直持有到用例结束 —— 否则清完之后别的用例
/// 又往表里塞，断言还是会被打扰。
///
/// 返回的 guard 要**绑到变量上**（`let _guard = reset();`），
/// 写成 `reset();` 会立刻 drop ⇒ 等于没锁。
fn reset() -> std::sync::MutexGuard<'static, ()> {
    let guard = super::TEST_SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    processes::registry::reset_for_test();
    guard
}

#[test]
fn register_puts_a_row_in_the_table() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);

    let row = processes::get(&id).expect("刚登记的应该能拿到");
    assert_eq!(row.id, id);
    assert_eq!(row.agent, "test-agent");
    assert_eq!(row.kind, ProcessKind::Bash);
    assert_eq!(row.command, "sleep 30");
    assert_eq!(row.name, "sleep 30");
    assert!(row.pid.is_some(), "pid 该记下来（观察值）");
    assert!(row.ended_at.is_none(), "刚起的不该有结束时间");
    assert!(!row.status.is_terminal(), "刚起的不该是终态");

    processes::stop(&id);
}

/// ⭐⭐ **对账的核心用例**：进程自己跑完了，表要跟着变。
///
/// 这条如果不绿，整张表就是**会说谎的表** —— 它永远显示 `Running`。
#[test]
fn reconcile_notices_a_process_that_exited_on_its_own() {
    let _guard = reset();
    // 睡得很短 —— 我们自己不退它，让它自己结束
    let id = spawn_sleep(0, ProcessKind::Bash); // sleep 0 = 立刻退

    // ⚠️ 给内核一点时间让它真的退掉
    //    （`sleep 0` 是立刻，但进程状态切换不是同步的）
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut row;
    loop {
        // 每次 get 都会先 reconcile
        row = processes::get(&id);
        match &row {
            Some(r) if r.status.is_terminal() => break,
            _ => {}
        }
        if std::time::Instant::now() >= deadline {
            panic!("等了 5 秒还没对账到「它退了」—— 表是不是永远说 Running？");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let row = row.expect("该还在表里（结束的行要留给人看）");
    assert!(
        matches!(row.status, ProcessStatus::Exited { .. }),
        "应该是自己退出的 Exited，实际：{:?}",
        row.status
    );
    assert!(row.ended_at.is_some(), "结束了就该有 ended_at");
}

/// ⭐ **活着 → Running**（对账的另一个方向）。
#[test]
fn reconcile_marks_a_live_process_running() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);

    let row = processes::get(&id).expect("该在表里");
    assert_eq!(
        row.status,
        ProcessStatus::Running,
        "睡 30 秒的进程该是 Running"
    );

    processes::stop(&id);
}

/// ⭐⭐ **stop 杀的是整棵树，不是只杀 shell。**
///
/// 这就是 `fs_tools.rs` 那段长注释记的账：`kill_on_drop` 只杀掉 `sh`，
/// `sleep` 留下来继续跑。
///
/// 做法和产品侧那条 `bash_timeout_kills_the_whole_process_group` 一致 ——
/// 让命令把孙进程的 pid 写进文件，stop 之后检查它还活不活着。
#[test]
fn stop_kills_the_whole_tree_not_just_the_shell() {
    let _guard = reset();

    let dir = tempfile::tempdir().expect("建临时目录");
    let pid_file = dir.path().join("grandchild.pid");
    let pid_path = pid_file.display().to_string().replace('\\', "/");

    // `sh -c 'sleep 30 & echo $! > file; wait'`
    //   ⇒ sh 是直接子进程，sleep 是孙进程
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!(
        "sleep 30 >/dev/null 2>&1 & echo $! > {pid_path}; wait"
    ));
    crate::spawn::configure_process_group(&mut cmd);
    let child = cmd.spawn().expect("起 sh 不该失败");
    let group = ProcessGroup::attach(&child);

    let id = processes::register(
        child,
        group,
        "test-agent",
        ProcessKind::Bash,
        "tree",
        "/tmp",
    )
    .id;

    // 等 pid 文件出现（sh 要先起 sleep 才能写）
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let pid_txt = loop {
        if let Ok(s) = std::fs::read_to_string(&pid_file) {
            if !s.trim().is_empty() {
                break s;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "10 秒内没写出孙进程 pid —— 命令根本没跑起来"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    };

    let grandchild: i32 = pid_txt.trim().parse().expect("pid 该是数字");
    assert!(grandchild > 0, "孙进程 pid 该是正数");

    // 停掉
    let stopped = processes::stop(&id).expect("该能停掉");
    assert_eq!(stopped.status, ProcessStatus::Killed);

    // ⚠️ 给 kill 一点时间生效
    std::thread::sleep(std::time::Duration::from_millis(400));

    // ⚠️⚠️ **判定必须看进程状态，不能只看「在不在」**（CI 在 Linux 上抓到的）
    //
    // 这条在 macOS 上一直是绿的，在 Linux 容器里红。原因不是 kill 没生效，
    // 是**判定错了**：
    //
    // 孙子进程被 SIGKILL 后，父进程（sh）已死 ⇒ 它被挂到 **PID 1** 名下，
    // 而**容器的 PID 1 未必及时回收** ⇒ 它变成**僵尸**（`<defunct>`）。
    // 僵尸在 `ps` 里**还看得见**（`ps -o pid=` 有输出）⇒ 被判成「还活着」。
    //
    // ⇒ 判据（照 `legion-ides/tests/fs_tools.rs` 那条）：
    //   · 查不到进程   → 死了 ✅
    //   · 状态是 Z     → 僵尸（已死，等回收）✅
    //   · R/S/D        → 真的还活着 ❌
    //
    // ⚠️ 我第一版就是只判「在不在」—— 明明读过产品侧那条测试的注释，
    //    却没照着做。**读到 ≠ 用上。**
    let state = process_state(grandchild);
    let dead = match state.as_deref() {
        None => true,
        Some(s) if s.starts_with('Z') => true,
        Some(_) => false,
    };

    assert!(
        dead,
        "⚠️ 孙进程 {grandchild} 还活着（状态 {state:?}）！stop 只杀了 sh，\
         sleep 变孤儿继续跑 ——\n\
         这正是 fs_tools.rs 里 kill_on_drop 那段注释记的账。"
    );
}

/// 查进程状态。
///
/// 返回 `None` = 进程不存在；`Some("Z…")` = 僵尸；`Some("S")` = 在睡（活着）。
///
/// ## ⚠️ 为什么返回**状态**而不是 bool
///
/// 僵尸在 `ps` 里**看得见**，但它已经死了。只回答「在不在」的接口
/// 在 Linux 容器里会给出**错的答案**（详见调用点那段长注释）。
///
/// ## ⚠️ Windows 上没有 `ps` 也没有僵尸
///
/// Win32 用户态没有僵尸概念（进程退出即消失），所以那边只回答「在不在」：
/// 活着给 `Some("R")`、不在给 `None`。
///
/// ⚠️ 之前只调 `ps` 的版本在 Windows 上会 `output()` 失败 ⇒ 返回 `None`
/// ⇒ 测试判成「已死」⇒ **永远绿**（那是 issue #491 修的同一个坑）。
fn process_state(pid: i32) -> Option<String> {
    #[cfg(unix)]
    {
        let out = Command::new("ps")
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
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .ok()?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        // ⚠️ 只认 PID 列（index 1），不能 `contains` —— 见 issue #491 里
        //    `100,000 K` 那个坑
        if stdout.lines().any(|l| {
            l.split(',').nth(1).map(|f| f.trim().trim_matches('"')) == Some(&pid.to_string())
        }) {
            Some("R".to_string())
        } else {
            None
        }
    }
}

/// ⭐ **close_all 全停** —— 宿主退出走的就是这条。
#[test]
fn close_all_stops_everything() {
    let _guard = reset();
    spawn_sleep(30, ProcessKind::Bash);
    spawn_sleep(30, ProcessKind::Watchdog);

    assert!(!processes::list().is_empty(), "登记了两个该看得见");

    let n = processes::close_all();
    assert!(n >= 2, "至少停掉两个，实际 {n}");
    assert!(processes::list().is_empty(), "全停之后表该是空的");

    // ⚠️ 重复调用安全（宿主可能在多个退出路径里各调一次）
    assert_eq!(processes::close_all(), 0, "空表再调该是 0");
}

/// `count()` 只数**活着的**。
#[test]
fn count_only_counts_live_processes() {
    let _guard = reset();
    let a = spawn_sleep(30, ProcessKind::Bash);
    assert_eq!(processes::count(), 1, "起了一个，该数 1");

    let _ = spawn_sleep(30, ProcessKind::Cron);
    assert_eq!(processes::count(), 2);

    processes::stop(&a);
    assert_eq!(processes::count(), 1, "停掉一个该数 1");
}

/// 拿一个**不存在**的 id 不该 panic，该老实返回 `None`。
#[test]
fn get_unknown_id_returns_none() {
    let _guard = reset();
    let ghost = ProcessId::new(999_999);
    assert!(processes::get(&ghost).is_none());
    assert!(processes::stop(&ghost).is_none());
}

/// `kind` 要真的存下来 —— 它是将来 watchdog / cron / subagent 的地基。
#[test]
fn kind_is_preserved() {
    let _guard = reset();
    for kind in [
        ProcessKind::Bash,
        ProcessKind::Watchdog,
        ProcessKind::Cron,
        ProcessKind::Subagent,
    ] {
        let id = spawn_sleep(30, kind);
        let row = processes::get(&id).expect("该在表里");
        assert_eq!(row.kind, kind, "kind 存丢了");
        processes::stop(&id);
    }
}

/// 快照要能**序列化**给前端（阶段 ③/④ 的 UI 用）。
///
/// ⚠️ 这条不是形式主义：`ProcessStatus` 是带 tag 的 enum，
/// `serde` 的默认行为不一定是我们想要的形状。钉住它。
#[test]
fn row_serializes_to_json() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);
    let row = processes::get(&id).expect("该在表里");

    let json = serde_json::to_value(&row).expect("快照必须能序列化");
    let obj = json.as_object().expect("该是个对象");

    // 关键字段都在
    for key in ["id", "agent", "kind", "name", "command", "cwd", "startedAt"] {
        assert!(obj.contains_key(key), "序列化缺 {key} 键：{json}");
    }
    // status 是带 tag 的（`{"state":"running"}`），不是裸字符串
    assert_eq!(
        obj["status"]["state"], "running",
        "status 的形状该是 {{state: ...}}，实际：{}",
        obj["status"]
    );
    // kind 是 snake_case
    assert_eq!(obj["kind"], "bash");

    processes::stop(&id);
}
