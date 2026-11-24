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
    spawn_sleep_as(secs, kind, "test-agent")
}

/// 同上，但**指定归属** —— `list_live(Some(agent))` 的过滤要真验。
fn spawn_sleep_as(secs: u32, kind: ProcessKind, agent: &str) -> ProcessId {
    spawn_sleep_with_notify(secs, kind, agent, None)
}

/// 同上，但**指定「跑太久」阀值**（issue #692 要用）。
fn spawn_sleep_with_notify(
    secs: u32,
    kind: ProcessKind,
    agent: &str,
    notify_after: Option<std::time::Duration>,
) -> ProcessId {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!("sleep {secs}"));
    crate::spawn::configure_process_group(&mut cmd);

    let child = cmd.spawn().expect("起 sh 不该失败");
    let group = ProcessGroup::attach(&child);

    processes::register(
        child,
        group,
        processes::ProcessMeta {
            agent: agent.to_string(),
            kind,
            command: format!("sleep {secs}"),
            cwd: "/tmp".to_string(),
            title: None,
        },
        notify_after,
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
        processes::ProcessMeta {
            agent: "test-agent".to_string(),
            kind: ProcessKind::Bash,
            command: "tree".to_string(),
            cwd: "/tmp".to_string(),
            title: None,
        },
        None,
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

// ═══════════════════════════════════════════════════════════════════
// 阶段 ④：结束通知 + stop 的新语义
// ═══════════════════════════════════════════════════════════════════

/// ⭐ **`stop` 之后那行要还在** —— 否则 agent 停完就读不到最后一段输出了。
///
/// ## 这是阶段 ④ 改掉的旧行为
///
/// 之前 `stop()` 最后一句是 `t.remove(idx)`：一停，行和它的输出缓冲一起没。
/// agent 的典型动作恰恰是「跑了 3 分钟太久了 → 停 → 看看它报了什么错」——
/// 停完查无此进程，**而且不报错**。又一个静默丢数据。
#[test]
fn stop_keeps_the_row_so_the_output_is_still_readable() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);

    let stopped = processes::stop(&id).expect("该能停掉");
    assert_eq!(stopped.status, ProcessStatus::Killed);

    // ⭐ 关键断言：还能查到
    let after = processes::get(&id).expect("停掉之后行该还在（留给 agent 读最后输出）");
    assert_eq!(after.status, ProcessStatus::Killed);
    assert!(after.ended_at.is_some(), "停了就该有 ended_at");
}

/// ⚠️ **停一个已经结束的任务，不该把它的死因改写成 `Killed`。**
///
/// 它是 `Exited(code 1)` 还是被我们杀的，是两个不同的事实。
/// 顺手篡改审计信息 = 事后没人能查清「到底是谁杀的」。
#[test]
fn stop_does_not_rewrite_an_already_finished_status() {
    let _guard = reset();
    // `sleep 0` 立刻自己退；退出码 0
    let id = spawn_sleep(0, ProcessKind::Bash);

    // 等它真的退掉
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(r) = processes::get(&id) {
            if r.status.is_terminal() {
                break;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "5 秒还没退 —— 环境有问题"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let before = processes::get(&id).expect("该在表里").status;
    assert!(
        matches!(before, ProcessStatus::Exited { .. }),
        "前提：它已经自己退出了，实际 {before:?}"
    );

    let stopped = processes::stop(&id).expect("停一个已结束的不该返回 None");
    assert_eq!(
        stopped.status, before,
        "⚠️ 死因被篡改了：本来是 {before:?}，停完之后变成 {:?}",
        stopped.status
    );
}

/// ⭐ **`sweep_finished` 要报出「这一轮刚结束的」。**
///
/// 这就是通知线程的判据 —— 它不需要知道进程表怎么实现的，
/// 只需要「有谁刚结束」。
#[test]
fn sweep_finished_reports_a_process_that_exited_on_its_own() {
    let _guard = reset();
    let id = spawn_sleep(0, ProcessKind::Bash);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut reported = Vec::new();
    loop {
        let batch = processes::sweep_finished();
        reported.extend(batch);
        if reported.iter().any(|f| f.row.id == id) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "5 秒内 sweep 一直没报出这条 —— 通知线程会永远静默"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let f = reported
        .iter()
        .find(|f| f.row.id == id)
        .expect("刚才已确认在里面");
    assert_eq!(f.row.agent, "test-agent");
    // ⚠️ 通知里必须带上 kind，否则消息里说不出「是什么任务结束了」
    assert_eq!(f.notice().kind, ProcessKind::Bash);
    assert_eq!(f.notice().id, id.as_str());
}

/// ⚠️⚠️ **`sweep_finished` 必须幂等** —— 同一行只报一次。
///
/// 不幂等的话，轮询线程每秒都会重发同一条通知 ⇒ agent 的上下文里
/// 每秒多一句「后台任务结束了」，而且**永远不会停**。
///
/// （这也是「不需要额外的『已通知过』集合」的依据：判据是状态本身。）
#[test]
fn sweep_finished_is_idempotent() {
    let _guard = reset();
    let id = spawn_sleep(0, ProcessKind::Bash);

    // 第一条必须先出现
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let batch = processes::sweep_finished();
        if batch.iter().any(|f| f.row.id == id) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "5 秒还没报出来");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    // 再扫几次，**都不该再报同一条**
    for round in 0..3 {
        let again = processes::sweep_finished();
        assert!(
            !again.iter().any(|f| f.row.id == id),
            "第 {round} 次重扫又把 {id} 报了一遍 —— 通知线程会无限刷屏"
        );
    }
}

/// ⭐⭐ **整条链：进程结束 ⇒ 投递口真的被调到。**
///
/// ## 它守的是那半根**接线**
///
/// `sweep_finished` 和 `fire` 各有自己的用例 —— 但「扫出来的东西**有没有
/// 交给** `fire`」是第三件事，而那正是最容易漏的一步：
/// 漏了之后生产里**通知永远发不出去**，而表照常工作、测试照常全绿
/// （因为两半各自都对）。
///
/// ## ⚠️ 为什么手动调 `tick` 而不是等真线程
///
/// 真线程每 1 秒自己抢一次，会把「刚结束的」先扫走 ⇒ 这个用例拿到空 ⇒
/// **随机失败**。所以用 `set_notifier_no_thread` 只装不启线程，
/// 一拍一拍地推进 —— 断言就确定了。
#[test]
fn tick_actually_delivers_to_the_notifier() {
    use std::sync::Mutex as StdMutex;

    #[derive(Default)]
    struct Fake {
        got: StdMutex<Vec<(String, crate::ports::ProcessNotice)>>,
        /// 「跑太久」告警（issue #692）—— 这个用例不断言它，但要实现方法
        stalled: StdMutex<Vec<(String, crate::ports::ProcessStall)>>,
    }

    impl crate::ports::ProcessNotifier for Fake {
        fn finished(&self, agent: &str, notice: crate::ports::ProcessNotice) {
            self.got.lock().unwrap().push((agent.to_string(), notice));
        }

        fn stalled(&self, agent: &str, notice: crate::ports::ProcessStall) {
            self.stalled
                .lock()
                .unwrap()
                .push((agent.to_string(), notice));
        }
    }

    let _guard = reset();
    let fake = std::sync::Arc::new(Fake::default());
    super::notify::set_notifier_no_thread(fake.clone());

    let id = spawn_sleep(0, ProcessKind::Bash);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        super::notify::tick();
        let arrived = {
            let got = fake.got.lock().unwrap();
            got.iter().any(|(_, n)| n.id == id.as_str())
        };
        if arrived {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "tick 推进了 5 秒还没把通知投出去 —— sweep 和 fire 之间的接线断了"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    // ⚠️ 收尾：清掉投递口，免得污染后面的用例
    super::notify::clear_notifier();

    let got = fake.got.lock().unwrap();
    let (agent, notice) = got
        .iter()
        .find(|(_, n)| n.id == id.as_str())
        .expect("刚才已确认在里面");
    assert_eq!(agent, "test-agent", "归属要带对");
    assert_eq!(notice.kind, ProcessKind::Bash, "kind 要带对");
    assert_eq!(
        notice.id,
        id.as_str(),
        "id 要是 `proc_xxx` 那个形状，不是别的"
    );
}

// ─────────────────────────────────────────────────────────────
// `list_live`（issue #571）—— UI 面板看的那个接口
// ─────────────────────────────────────────────────────────────

/// ⭐ **只给活的**：结束了的行还留在表里（`list()` 能看到），但 UI 不该看到它。
#[test]
fn list_live_leaves_out_finished_processes() {
    let _guard = reset();
    let alive = spawn_sleep(30, ProcessKind::Bash);
    let dead = spawn_sleep(0, ProcessKind::Bash); // sleep 0 = 立刻退

    // 等它真的死掉（跟 `reconcile_notices_a_process_that_exited_on_its_own` 同一套等法）
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if processes::get(&dead).is_some_and(|r| r.status.is_terminal()) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "等了 5 秒 `sleep 0` 还没结束，后面的断言没意义"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let live = processes::list_live(None);
    assert!(
        live.iter().any(|p| p.row.id == alive),
        "还在睡的那条应该在 live 里"
    );
    assert!(
        !live.iter().any(|p| p.row.id == dead),
        "⚠️ 已经结束的出现在 live 里了 —— UI 会把它画成「正在跑」"
    );

    // ⚠️ 反面对照：结束的**没有从表里消失**，只是不给 UI 看
    assert!(
        processes::list().iter().any(|r| r.id == dead),
        "`list()` 是另一回事 —— 工具侧还要靠它答「我刚起的那个怎么样了」"
    );

    processes::stop(&alive);
}

/// ⭐ **只看当前 agent 的**（煊 2026-11-16 拍板：每个聊天显示当前 agent 的）。
#[test]
fn list_live_filters_by_agent() {
    let _guard = reset();
    let mine = spawn_sleep_as(30, ProcessKind::Bash, "ui-agent-mine");
    let other = spawn_sleep_as(30, ProcessKind::Bash, "ui-agent-other");

    let only_mine = processes::list_live(Some("ui-agent-mine"));
    assert!(only_mine.iter().any(|p| p.row.id == mine));
    assert!(
        !only_mine.iter().any(|p| p.row.id == other),
        "⚠️ 看到别的 agent 起的任务了 —— 过滤没生效"
    );

    let all = processes::list_live(None);
    assert!(all.iter().any(|p| p.row.id == mine));
    assert!(
        all.iter().any(|p| p.row.id == other),
        "`None` 应该给全部（诊断用）"
    );

    processes::stop(&mine);
    processes::stop(&other);
}

/// ⭐⭐ **耗时是真算的** —— 不是常量，也不是拿错了起点。
///
/// ## ⚠️ 上下界都要断
///
/// - 只断下界 ⇒ 拿 Unix epoch 当起点也能过（数很大）
/// - 只断上界 ⇒ 恒返回 0 也能过
#[test]
fn list_live_reports_real_elapsed_time() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);

    std::thread::sleep(std::time::Duration::from_millis(1200));

    let live = processes::list_live(None);
    let p = live.iter().find(|p| p.row.id == id).expect("该在 live 里");
    assert!(
        p.elapsed_secs >= 1,
        "跑了 1.2 秒，elapsed 是 {} —— 耗时没真算（恒 0？）",
        p.elapsed_secs
    );
    assert!(
        p.elapsed_secs < 10,
        "才跑 1.2 秒，elapsed 报到 {} 秒 —— 起点拿错了（用墙上时钟从 epoch 算？）",
        p.elapsed_secs
    );

    processes::stop(&id);
}

// ─────────────────────────────────────────────────────────────
// `tail`（issue #571）—— UI 展开一行时看的那个接口
// ─────────────────────────────────────────────────────────────

/// ⭐ **`tail()` 拿到的是刚推的那段**，而且带精确行数。
#[test]
fn tail_returns_output_and_line_count() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);

    assert!(processes::push_output(&id, b"line1\nline2\nline3\n"));

    let snap = processes::tail(&id).expect("该能拿到");
    assert_eq!(snap.tail, "line1\nline2\nline3\n");
    assert_eq!(snap.line_count, 3);
    assert_eq!(snap.dropped, 0);
    assert!(snap.last_output_at.is_some(), "推过输出就该有时间戳");

    processes::stop(&id);
}

/// ⭐⭐ **`tail()` 是只读的** —— 调两次拿到一样的东西，
/// 而且**不会偷走 agent 的增量**（那是 `take_output` 的事）。
///
/// ⚠️ 这条守的是整个双游标设计的目的：UI 用错接口会静默让 agent 看不到字节。
#[test]
fn tail_is_readonly_and_does_not_steal_agent_pending() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);
    assert!(processes::push_output(&id, b"hello\n"));

    let a = processes::tail(&id).expect("第一次");
    let b = processes::tail(&id).expect("第二次");
    assert_eq!(a.tail, b.tail, "UI 看两遍必须是同一份");

    // agent 那边应该还能完整拿到
    let taken = processes::take_output(&id).expect("agent 该拿到增量");
    assert_eq!(
        taken.chunk.expect("该有新内容").text,
        "hello\n",
        "UI 看过之后 agent 也得拿全"
    );

    processes::stop(&id);
}

// ══════════════════════════════════════════════════════════════
//  ⭐⭐ `output_complete` 的判据（#635）
// ══════════════════════════════════════════════════════════════

/// ⚠️⚠️ **进程还在跑时不许说「输出搬完了」** —— 哪怕 `pending_drains` 恰好是 0。
///
/// # 这条守的是 #635 的第二层（比 issue 里写的更深）
///
/// `pending_drains` 的**初始值是 0**，只有接管管道的人调 [`processes::expect_drains`]
/// 才会设成 N。所以在「进程登记了但还没挂上排空线程」那个窗口里：
///
/// ```text
/// status         = Running / Starting   ← 进程活着
/// pending_drains = 0                    ← 但排空线程还一个都没起
/// ⇒ 以前 output_complete = (0 == 0) = true   ❌ 撒谎
/// ```
///
/// 而 `outputComplete: true` 的语义是「**输出已经全部搬完、可以收工**」——
/// agent 看到它就会停止等待。此时输出一个字都还没搬。
///
/// ⇒ 判据必须是「**进程已终态 且 排空都结束了**」。
///
/// ⚠️ 这条不需要等任何竞态：刚 `register` 就 `take_output`，稳定复现。
///    （Windows 上那条 flaky 的 hint 测试是同一片原因在**另一个面**上的表现。）
#[test]
fn 进程还在跑时_output_complete_必须是_false_哪怕排空线程还没起() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);

    // ⚠️ 故意**不调 `expect_drains`** —— 模拟「刚登记、排空线程还没挂上」
    let taken = processes::take_output(&id).expect("刚登记的该能拿到");

    assert!(
        !taken.row.status.is_terminal(),
        "前提：sleep 30 的进程此刻不该是终态，实际 {:?}",
        taken.row.status
    );
    assert!(
        !taken.output_complete,
        "⚠️ 进程还在跑就说「输出搬完了」—— 那是撒谎（pending_drains 的 0 是「还没开始」，不是「排完了」）"
    );

    processes::stop(&id);
}

/// ⭐ **不变量**：`output_complete == true` ⇒ `row.status` 必然是终态。
///
/// # 这条守的是 #635 的第一层（两个维度不同源）
///
/// 以前调用方先 `get()` 再 `take_output()` —— 两次独立的锁 + 对账。
/// 两次之间进程退出 ⇒ 信封里 `outputComplete: true` + `status: running`。
///
/// 现在两者来自**同一次锁**，所以这条不变量结构上必须成立。
/// ⚠️ 它不依赖时序，任何一次 `take_output` 都该满足 —— 所以可以在这里断言。
#[test]
fn 不变量_搬完了就一定是终态() {
    let _guard = reset();
    // `sleep 0` = 立刻退。让它自己结束（不 stop），这样才有「真·终态」可测。
    let id = spawn_sleep(0, ProcessKind::Bash);

    // 给它一点时间真的退出（进程状态切换不是同步的）
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let taken = processes::take_output(&id).expect("该能拿到");
        if taken.output_complete {
            assert!(
                taken.row.status.is_terminal(),
                "⚠️ 说「搬完了」但状态是 {:?} —— 两个字段不是同一次快照",
                taken.row.status
            );
            break;
        }
        if std::time::Instant::now() > deadline {
            panic!("5 秒内没等到 output_complete —— 这条测试的前提没成立");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    processes::stop(&id);
}

/// **终态了但排空还没完 ⇒ 仍然 false**（原有的那一半语义，别改坏）。
///
/// `output_complete` 的两半是 `is_terminal() && pending_drains == 0`，
/// 上面那条守前半，这条守后半。
#[test]
fn 终态但排空没完时_output_complete_仍是_false() {
    let _guard = reset();
    let id = spawn_sleep(0, ProcessKind::Bash);

    // 报 2 个排空线程，但**一个都不标记完成** ⇒ 模拟「最后一块还在路上」
    processes::expect_drains(&id, 2);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let taken = processes::take_output(&id).expect("该能拿到");
        if taken.row.status.is_terminal() {
            assert!(
                !taken.output_complete,
                "⚠️ 进程退了但排空线程还没结束 ⇒ 不能说搬完了（agent 会以为可以收工，其实还有输出在路上）"
            );
            break;
        }
        if std::time::Instant::now() > deadline {
            panic!("5 秒内没等到终态 —— 这条测试的前提没成立");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    processes::stop(&id);
}

/// ⭐ **行数精确**：`aggregated` 溢出过也不影响（跟 output.rs 那条单测同源，
/// 这里验的是「经过 registry 这一层还是准的」）。
#[test]
fn tail_line_count_is_exact_after_overflow() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);

    let line = format!("{}\n", "x".repeat(999));
    for _ in 0..300 {
        assert!(processes::push_output(&id, line.as_bytes()));
    }

    let snap = processes::tail(&id).expect("该能拿到");
    assert!(
        snap.dropped > 0,
        "前提：必须真的让 aggregated 溢出，否则这条没验到东西"
    );
    assert_eq!(snap.line_count, 300, "行数必须精确（按原始字节数）");
    assert!(
        snap.tail.len() <= 2000,
        "尾巴该被截到 2000 字，实际 {}",
        snap.tail.len()
    );

    processes::stop(&id);
}

/// 没输出过 ⇒ `last_output_at` 是 `None`（UI 显示「还没出过输出」）。
#[test]
fn tail_of_silent_process_has_no_timestamp() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);

    let snap = processes::tail(&id).expect("该能拿到");
    assert_eq!(snap.tail, "");
    assert_eq!(snap.line_count, 0);
    assert!(
        snap.last_output_at.is_none(),
        "⚠️ 从没输出过是 None，不是「很久以前」—— 这两件事 UI 要分开显示"
    );

    processes::stop(&id);
}

/// 不存在的 id ⇒ `None`（不是空快照）。
#[test]
fn tail_of_unknown_id_is_none() {
    let _guard = reset();
    assert!(processes::tail(&ProcessId::new(999_999)).is_none());
}

// ─────────────────────────────────────────────────────────────
// 序列化契约（issue #571）—— 「类型检查全绿、运行值 undefined」那道坑
// ─────────────────────────────────────────────────────────────

/// ⭐⭐ **`LiveProcess` 出去必须是 camelCase**。
///
/// ## 为什么值得专门写一条
///
/// `ProcessRow` 上已经有同样的测试（`row_serializes_to_json`），因为那个坑
/// 真的踩过：漏 `rename_all` 时 Rust 给 `elapsed_secs`，TS 声明 `elapsedSecs`
/// ⇒ **编译全绿、运行值是 `undefined`**，界面上表现为「耗时那一格永远空白」。
#[test]
fn live_process_serializes_to_camel_case() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);

    let live = processes::list_live(None);
    let p = live.iter().find(|p| p.row.id == id).expect("该在里面");
    let v = serde_json::to_value(p).expect("该能序列化");

    assert!(v.get("row").is_some(), "外层要有 row");
    assert!(
        v.get("elapsedSecs").is_some(),
        "⚠️ 必须是 elapsedSecs（camelCase）—— 实际：{v}"
    );
    assert!(
        v.get("elapsed_secs").is_none(),
        "⚠️ snake_case 漏出去了 —— 前端会拿到 undefined"
    );
    // 内层 row 还是它自己那套 camelCase
    assert!(v["row"].get("startedAt").is_some(), "row 里是 startedAt");

    processes::stop(&id);
}

/// ⭐ **`TailSnapshot` 出去也必须是 camelCase**（同上，另一个类型）。
#[test]
fn tail_snapshot_serializes_to_camel_case() {
    let _guard = reset();
    let id = spawn_sleep(30, ProcessKind::Bash);
    processes::push_output(&id, b"hi\n");

    let snap = processes::tail(&id).expect("该能拿到");
    let v = serde_json::to_value(&snap).expect("该能序列化");

    assert_eq!(v["tail"], "hi\n");
    assert!(v.get("lineCount").is_some(), "必须是 lineCount：{v}");
    assert!(v.get("line_count").is_none(), "snake_case 漏出去了");
    assert!(v.get("lastOutputAt").is_some(), "必须是 lastOutputAt");

    processes::stop(&id);
}

// ══════════════════════════════════════════════════════════════
//  「跑太久」告警（issue #692）
// ══════════════════════════════════════════════════════════════
//
// 每一条都对应一个**会真的坑到人**的行为：
//
// - oneshot：不钉住的话，一个跑了 10 分钟的任务会**每秒**发一条消息
// - 已结束的不报：会跟 `finished` 抢活，agent 收到两条自相矛盾的消息
// - null/0 关掉：agent 想关却关不掉，那就只能去杀任务

/// 收集「跑太久」告警的假投递口。
#[derive(Default)]
struct StallFake {
    got: std::sync::Mutex<Vec<(String, crate::ports::ProcessStall)>>,
}

impl crate::ports::ProcessNotifier for StallFake {
    fn finished(&self, _agent: &str, _notice: crate::ports::ProcessNotice) {
        // 本组用例只关心 stalled
    }

    fn stalled(&self, agent: &str, notice: crate::ports::ProcessStall) {
        self.got.lock().unwrap().push((agent.to_string(), notice));
    }
}

/// ⭐ **oneshot** —— 拍了 10 次 tick，只能收到 1 条。
///
/// ## ⚠️ 这条是整个特性最要紧的闸门
///
/// sweeper 每 1 秒一拍。`stall_notified` 那个 bool 一旦漏了，
/// 一个跑了 10 分钟的任务会在之后**每一秒**都命中阈值 ⇒ 一秒一条消息，
/// 而 sweeper 自己不会报错、表照常工作 —— **除了 agent 被轰死，没任何症状**。
#[test]
fn a_stalled_process_is_reported_exactly_once() {
    let _guard = reset();
    let fake = std::sync::Arc::new(StallFake::default());
    super::notify::set_notifier_no_thread(fake.clone());

    // 阈值 0 ⇒ 下一秒就超（不用真等 600 秒）
    let id = spawn_sleep_with_notify(
        30,
        ProcessKind::Bash,
        "test-agent",
        Some(std::time::Duration::from_secs(0)),
    );

    for _ in 0..10 {
        super::notify::tick();
    }

    super::notify::clear_notifier();
    let got = fake.got.lock().unwrap();
    let mine: Vec<_> = got.iter().filter(|(_, n)| n.id == id.as_str()).collect();
    assert_eq!(
        mine.len(),
        1,
        "⚠️ oneshot 破了 —— 拍了 10 次 tick 收到 {} 条。\
         生产里这个任务会**每秒**给 agent 发一条消息。",
        mine.len()
    );

    processes::stop(&id);
}

/// 已结束的任务**不许**走 `stalled` —— 它有 `finished` 那条路。
///
/// ## ⚠️ 两条都发会怎样
///
/// agent 会先收到「还在跑」、再收到「已结束」，自相矛盾。
/// 而且 `stalled` 的文案里写着「没有出错，也不是被停掉了」——
/// 任务已经结束了的话，那句话是**假的**。
#[test]
fn a_finished_process_is_never_reported_as_stalled() {
    let _guard = reset();
    let fake = std::sync::Arc::new(StallFake::default());
    super::notify::set_notifier_no_thread(fake.clone());

    // sleep 0 = 立刻就退
    let id = spawn_sleep_with_notify(
        0,
        ProcessKind::Bash,
        "test-agent",
        Some(std::time::Duration::from_secs(0)),
    );

    // 等它真退（`try_wait` 返回 Some 之后 status 才是终态）
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let row = processes::get(&id).expect("还在表里");
        if row.status.is_terminal() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "5 秒了 sleep 0 还没退出 —— 环境问题"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    super::notify::tick();

    super::notify::clear_notifier();
    let got = fake.got.lock().unwrap();
    assert!(
        got.iter().all(|(_, n)| n.id != id.as_str()),
        "⚠️ 一个**已经结束**的任务被报成了「还在跑」—— \
         它会收到一条说「没有出错，也不是被停掉了」的假消息"
    );
}

/// 没超阈值的不报 —— 差一点点也不行。
///
/// ⚠️ 这条防的是「阈值根本没生效」（比如把 `notify_after` 当成
/// `Option` 判了个 `is_some()` 就发）：那种实现下**所有**后台任务
/// 都会被立刻叫一次，等于把提醒变成噪音。
#[test]
fn a_process_below_the_threshold_is_not_reported() {
    let _guard = reset();
    let fake = std::sync::Arc::new(StallFake::default());
    super::notify::set_notifier_no_thread(fake.clone());

    // 阈值给 1 小时 —— 这个用例绝对等不到
    let id = spawn_sleep_with_notify(
        30,
        ProcessKind::Bash,
        "test-agent",
        Some(std::time::Duration::from_secs(3600)),
    );

    super::notify::tick();
    super::notify::tick();

    super::notify::clear_notifier();
    let got = fake.got.lock().unwrap();
    assert!(
        got.iter().all(|(_, n)| n.id != id.as_str()),
        "⚠️ 还没到阈值就报了 —— 提醒会变成噪音，agent 很快学会无视它"
    );

    processes::stop(&id);
}

/// `None` = 订阅了「别管我」。
///
/// ⚠️ 这条是 `notify_after_secs: null` 的**整条链路**能不能用的判据。
/// 漏了的话 agent 根本没法关掉提醒（它想关的时候只能不给，而不给就是开）。
#[test]
fn a_process_without_subscription_is_never_reported() {
    let _guard = reset();
    let fake = std::sync::Arc::new(StallFake::default());
    super::notify::set_notifier_no_thread(fake.clone());

    let id = spawn_sleep_with_notify(30, ProcessKind::Bash, "test-agent", None);

    for _ in 0..5 {
        super::notify::tick();
    }

    super::notify::clear_notifier();
    let got = fake.got.lock().unwrap();
    assert!(
        got.iter().all(|(_, n)| n.id != id.as_str()),
        "⚠️ `notify_after: None` 却报了 —— agent 没法关掉提醒"
    );

    processes::stop(&id);
}

/// ⭐ **文案只给事实，不下判断**。
///
/// ## ⚠️ 这条守的是什么
///
/// `types.rs` 写死了一条纪律：`ProcessStatus` **不回答**「它是不是卡死了」。
/// 而一个 `npm run dev` 静默半小时**完全正常**。
///
/// ⇒ 文案里出现「卡住 / 卡死 / 可能挂了 / 建议终止」这类词，就是在
/// **对着能力说谎** —— agent 会据它把一个正常干活的长任务杀掉。
#[test]
fn stall_message_states_facts_not_judgements() {
    let notice = crate::ports::ProcessStall {
        id: "proc_0000000a".to_string(),
        name: "npm run dev".to_string(),
        kind: ProcessKind::Bash,
        elapsed_secs: 1860,
        notify_after_secs: 600,
        last_output_at: Some("2026-11-19T15:00:00+08:00".to_string()),
    };
    let msg = notice.message();

    // 必须有：三个能对账的事实 + 怎么操作 + 怎么关掉
    for must in [
        "还在跑",
        "1860",
        "2026-11-19T15:00:00",
        "process_stop",
        "process_output",
    ] {
        assert!(msg.contains(must), "文案缺「{must}」：\n{msg}");
    }

    // 必须说清「不是出错、不是被停掉」—— 否则 agent 会以为任务挂了去重起
    assert!(
        msg.contains("没有出错"),
        "文案没说清「没有出错」—— agent 会以为任务挂了，跑去做没用的事：\n{msg}"
    );

    // ⚠️ 不许下判断
    for forbidden in ["卡住", "卡死", "可能挂了", "建议终止", "已经无响应"] {
        assert!(
            !msg.contains(forbidden),
            "⚠️ 文案下了判断（「{forbidden}」）—— dev server 静默半小时是正常的，\
             平台不知道它是不是该结束了：\n{msg}"
        );
    }
}

/// 从没输出过的任务，文案要**明说**，不能编一个时间出来。
#[test]
fn stall_message_says_so_when_there_was_no_output_at_all() {
    let notice = crate::ports::ProcessStall {
        id: "proc_0000000a".to_string(),
        name: "sleep 9999".to_string(),
        kind: ProcessKind::Bash,
        elapsed_secs: 700,
        notify_after_secs: 600,
        last_output_at: None,
    };
    let msg = notice.message();

    assert!(
        msg.contains("一个字节都没输出过"),
        "没输出过就要说没输出过 —— 编一个时间出来是谎报：\n{msg}"
    );
}

// ============================================================================
// #874 —— 没有护栏时「至少杀掉壳」
//
// ## 为什么这里的判据是「标记文件出没出现」，而不是 `row.status`
//
// `stop()` **无论杀没杀掉**都会把 status 写成 `Killed`（那个分支的语义是
// 「这次 stop 之后它不再是活的」，不是「内核里真的没这个进程了」）。
// 拿 `status == Killed` 当判据 = 拿代码自己的结论验代码自己，永远是绿的。
//
// 标记文件是**外部事实**：命令是 `sh -c 'sleep 2; touch <marker>'`，
// `touch` 由 **shell 自己**执行 ⇒ shell 活着才会写，死了就永远不写。
// 所以「marker 没出现」= shell 真死了。这是内核层面的事实，不是自证。
//
// ## 这三条测试的关系
//
// - `stop_...` / `close_all_...`：验降级生效（marker 不该出现）
// - `marker_appears_when_nobody_kills_the_shell`：**正对照**，验这个判据
//   本身有分辨力（没人杀时 marker 必须出现）
//
// 没有正对照的话，万一 helper 起错了命令（touch 根本没写），上面两条会
// 「绿着通过」而什么都没验到 —— 那种绿是装饰。
// ============================================================================

/// 起 `sh -c 'sleep 2; touch <marker>'`，用指定护栏登记。
///
/// 返 `(id, marker, tempdir)` —— tempdir 要由调用方持有（drop 了目录就没了）。
fn spawn_shell_that_marks_later(
    group: ProcessGroup,
) -> (ProcessId, std::path::PathBuf, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("建临时目录");
    let marker = dir.path().join("shell-survived.marker");
    let marker_for_sh = marker.display().to_string().replace('\\', "/");

    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!("sleep 2; touch {marker_for_sh}"));
    // 和产品一样的形状：shell 自成进程组（`ProcessGroup::attach` 靠它拿 pgid）
    crate::spawn::configure_process_group(&mut cmd);
    let child = cmd.spawn().expect("起 sh 不该失败");

    // ⚠️ `group` 由调用方给：传 `ProcessGroup::none()` 就是「护栏拿不到」，
    //    也就是 #874 说的 Windows 上 `attach_handle` 失败那个分支。
    let id = processes::register(
        child,
        group,
        processes::ProcessMeta {
            agent: "test-agent".to_string(),
            kind: ProcessKind::Bash,
            command: "sleep-then-touch".to_string(),
            cwd: "/tmp".to_string(),
            title: None,
        },
        None,
    )
    .id;

    (id, marker, dir)
}

/// **正对照**：没人杀它的时候，标记**必须**出现。
///
/// 没有这条，另外两条 `!marker.exists()` 没有分辨力。
#[test]
fn marker_appears_when_nobody_kills_the_shell() {
    let _guard = reset();
    let (id, marker, _dir) = spawn_shell_that_marks_later(ProcessGroup::none());

    // 什么都不做，只等（sleep 2 之后 touch）
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while std::time::Instant::now() < deadline && !marker.exists() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    assert!(
        marker.exists(),
        "8 秒内 shell 没写出标记 —— **判据本身是坏的**（命令没跑起来 / touch 没执行）。\n\
         这条红了说明另外两条「marker 不存在」的测试是假绿。"
    );

    // 收尾：这个 shell 还活着，停掉别留孤儿
    let _ = processes::stop(&id);
}

/// #874 判据①：`stop()` 在**没有护栏**时至少杀掉直接子进程。
#[test]
fn stop_without_a_guard_still_kills_the_shell() {
    let _guard = reset();
    let (id, marker, _dir) = spawn_shell_that_marks_later(ProcessGroup::none());

    let row = processes::stop(&id).expect("这行该还在");
    assert_eq!(row.status, ProcessStatus::Killed, "停掉之后状态该是 Killed");

    // ⭐ 真判据：壳到底死没死。等过 sleep 2 的窗口再查。
    std::thread::sleep(std::time::Duration::from_millis(3000));
    assert!(
        !marker.exists(),
        "`stop()` 说「已停止」，但 shell 还活着、把标记写出来了 ——\n\
         **降级没生效，连壳都没杀**（#874）。用户会看到「已停止」而进程还在跑。"
    );
}

/// #874 判据②：`close_all()` 在**没有护栏**时同样至少杀掉直接子进程。
///
/// 这条比 `stop()` 更严重：它在**宿主退出**时跑，杀掉的是所有后台任务；
/// 一个都没杀掉 ⇒ 用户关掉 legion，后台那堆命令全都成了孤儿。
#[test]
fn close_all_without_a_guard_still_kills_the_shell() {
    let _guard = reset();
    let (_id, marker, _dir) = spawn_shell_that_marks_later(ProcessGroup::none());

    let n = processes::close_all();
    assert!(n >= 1, "至少停掉一个，实际 {n}");

    std::thread::sleep(std::time::Duration::from_millis(3000));
    assert!(
        !marker.exists(),
        "`close_all()` 之后 shell 还活着 —— 宿主退出时这个后台任务会变成孤儿（#874）"
    );
}
