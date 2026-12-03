//! **回归 #1268：轮询线程 panic 一次之后，必须继续投递通知。**
//!
//! ## 病灶
//!
//! `panic = "unwind"` 落地（#1245）之后，`legion-proc-notify` 线程体
//! `loop { sleep; tick() }` 里**没有任何 `catch_unwind`**。
//! 线程一次 panic 就永久死掉，而 `SWEEPER_STARTED` 仍是 `true`
//! ⇒ 之后所有后台任务的完成通知**永久不发**、进程照活、界面零痕迹。
//!
//! ## 为什么必须是一个**独立进程**的集成测试
//!
//! 这个用例故意调 [`legion_core::processes::set_notifier`]，会起**真线程**。
//! `SWEEPER_STARTED` 是进程内的全局 `AtomicBool`，线程起来就一直活着；
//! 放在 `registry_tests`（lib 单测，同一进程多线程并跑）里，它会每 1 秒
//! 抢一次表，把别的用例「刚 spawn、还没自己 `tick`」的进程先扫走 —— 那批
//! 用例是**故意**用 `set_notifier_no_thread` 把线程关掉的（见 `notify.rs` 的注释）。
//! `tests/` 下每个文件是独立二进制 ⇒ 天然隔离。
//!
//! ## 为什么不给生产代码开测试钩子
//!
//! 触发 panic 的办法**不是**注入「下一拍 panic」，而是让 notifier 实现自己炸一次 ——
//! `tick()` 里的 `fire()` 正是调它的地方。这有两个好处：
//!
//! | | 注入点钩子 | 自己炸的 notifier（本文件） |
//! |---|---|---|
//! | 生产二进制里有没有这个字节 | 要 `#[cfg(test)]` 或 `#[doc(hidden)]` 开个口子 | **一个字都没有** |
//! | 验的是哪条路径 | 我挑的位置 | `fire → notifier.finished`，**最可能真炸的那条** |
//!
//! ## ⚠️ 它验什么、不验什么
//!
//! - ✅ 验：线程**没倒**，下一拍的投递照常到。
//! - ✅ 验：炸的那一拍**落了一条 release 包看得见的 `warn`**（级别写成 `info`
//!   就一条都不会有 —— 那正是 #1095 的形状：`LogLevel::default_for_build()`
//!   在 release 是 `Warn`，`LogWriter::write` 先 `enabled()` 一判就全丢）。
//! - ❌ 不验：panic 那一拍正在投递的**那一条**会丢（状态已经是终态、
//!   `sweep_finished` 幂等不会再报）。这是 `catch_unwind` 方案**明写在契约里的代价**，
//!   不是回归。
//! - ❌ 不验：连续 panic 的**日志节流**（`PANIC_LOG_EVERY`）—— 那要 60 拍，
//!   一分钟才凑够一个窗口，不值得为它把用例拖到那份上。未测，不是已验。
//!
//! ## ⚠️ 为什么日志这一面必须在这里验
//!
//! 日志调用**写对了、看起来对、不报错**，而测试进程里没装 subscriber 时
//! `tracing::warn!` 是个 no-op —— 那正是「声明静默失效」。
//! 所以本文件用**全局** subscriber（不是 `with_default` —— 那是线程局部的，
//! 而 warn 发生在 `legion-proc-notify` 线程上）：一个测试一个进程设置一次。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use legion_core::logging::tracing_bridge::LegionLayer;
use legion_core::logging::{LogConfig, LogLevel, LogWriter};
use legion_core::ports::{ProcessNotice, ProcessNotifier, ProcessStall};
use legion_core::processes::{self, ProcessKind};

/// 前 `panics_left` 次 `finished()` 故意 panic，之后正常记账。
///
/// ⚠️ **必须在 panic 前把锁放掉** —— 持着 `Mutex` panic 会毒化它，
/// 后面所有 `lock()` 都得走 `into_inner`。不毒化更接近真实形状
/// （notifier 实现里炸的位置通常不在锁上）。
///
/// ⚠️ 所有 `lock()` 一律 `unwrap_or_else(|e| e.into_inner())`：
/// 这个文件里真的有 panic，别让毒化把第二次失败伪装成第一次。
struct PanicThenRecord {
    panics_left: Mutex<usize>,
    got: Mutex<Vec<String>>,
}

impl PanicThenRecord {
    fn new(panics: usize) -> Self {
        Self {
            panics_left: Mutex::new(panics),
            got: Mutex::new(Vec::new()),
        }
    }

    fn panics_left(&self) -> usize {
        *self.panics_left.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn received(&self, id: &str) -> bool {
        self.got
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|x| x == id)
    }
}

impl ProcessNotifier for PanicThenRecord {
    fn finished(&self, _agent: &str, notice: ProcessNotice) {
        let should_panic = {
            let mut left = self.panics_left.lock().unwrap_or_else(|e| e.into_inner());
            if *left > 0 {
                *left -= 1;
                true
            } else {
                false
            }
        }; // ⚠️ 锁在这里放掉，下一行才 panic

        if should_panic {
            panic!("回归 #1268 用例：notifier 实现里故意炸一次（模拟 tick 链条上的 panic）");
        }

        self.got
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(notice.id);
    }

    fn stalled(&self, _agent: &str, _notice: ProcessStall) {}
}

/// 起一个立刻结束的真进程并登记，返回它的 id。
///
/// ⚠️ 形状照 `registry_tests` 的 `spawn_sleep`：用 `sh -c`（产品起的也是 shell）。
fn spawn_quick_exit() -> String {
    use std::process::Command;

    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg("sleep 0");
    legion_core::spawn::configure_process_group(&mut cmd);

    let child = cmd.spawn().expect("起 sh 不该失败");
    let group = legion_core::spawn::ProcessGroup::attach(&child);

    processes::register(
        child,
        group,
        processes::ProcessMeta {
            agent: "test-agent".to_string(),
            kind: ProcessKind::Bash,
            command: "sleep 0".to_string(),
            cwd: "/tmp".to_string(),
            title: None,
        },
        None,
    )
    .id
    .as_str()
    .to_string()
}

#[test]
fn sweeper_survives_a_panic_and_keeps_delivering() {
    // ── ⓪ 日志链路：全局装 LegionLayer，**级别设 Warn** ─────────────
    //
    // ⚠️ `Warn` 不是随手挑的：release 包的 `LogLevel::default_for_build()` 就是
    //    `Warn`。写成 `Trace` 的话，「`tracing::warn!` 被改成 `info!`」这种退化
    //    在本用例里就抓不到了。
    //
    // ⚠️ `set_global_default` 只能成功一次 ⇒ 本文件**只能有这一个测试**。
    //    以后再往这里加，日志断言会拿不到事件（第二个 set 会 return Err）。
    assert!(
        !tracing::dispatcher::has_been_set(),
        "本进程里已经有 dispatcher ⇒ 日志断言的前提不成立（本文件只允许一个测试）"
    );
    use tracing_subscriber::layer::SubscriberExt;
    let logs = tempfile::tempdir().expect("建临时日志目录");
    let writer = Arc::new(LogWriter::new(LogConfig {
        dir: logs.path().to_path_buf(),
        // ⚠️ 兜底目录不能落到真实的 `%TEMP%/legion-crash`（那是真机数据）
        fallback_dir: logs.path().join("fallback"),
        level: LogLevel::Warn,
        max_file_bytes: 10 * 1024 * 1024,
        keep_days: 7,
        crash_keep_days: 30,
        max_total_bytes: 50 * 1024 * 1024,
    }));
    tracing::subscriber::set_global_default(
        tracing_subscriber::registry().with(LegionLayer::new(writer, "test-1268")),
    )
    .expect("本进程没装过 dispatcher，这里不该失败");

    let sink = Arc::new(PanicThenRecord::new(1));
    // ⭐ 这个入口会**起真线程**（`set_notifier` 把「装投递口」和「起线程」绑在一起）
    processes::set_notifier(sink.clone());

    // ── ① 起第一个进程，等它的通知撞上那一次 panic ────────────────
    let first = spawn_quick_exit();
    let deadline = Instant::now() + Duration::from_secs(15);
    while sink.panics_left() > 0 {
        assert!(
            Instant::now() < deadline,
            "第一个进程（{first}）的通知 10 秒都没到 —— 这不是 #1268，\
             是轮询线程压根没在干活（先查 set_notifier / 线程起没起）"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    // ── ② 再起一个：线程若活着，它 1~2 拍内就会被扫到并投递 ────────
    let second = spawn_quick_exit();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !sink.received(&second) {
        assert!(
            Instant::now() < deadline,
            "⚠️ #1268 回归了：notifier 炸过一次之后，线程就再没投递过任何通知。\n\
             \x20  第二个进程 {second} 等了 10 秒没到 —— 线程已死、\
             `SWEEPER_STARTED` 仍是 true，进程照活，界面上一点痕迹都没有。\n\
             \x20  修法：线程体的 tick 调用必须被 catch_unwind 包住（见 notify.rs::sweeper_loop）。"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    // ── ③ 炸的那一拍必须留痕，而且是 release 包看得见的级别 ────────
    let lines: Vec<String> = std::fs::read_dir(logs.path())
        .expect("读临时日志目录")
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))
        .flat_map(|e| {
            std::fs::read_to_string(e.path())
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect();

    let swept: Vec<serde_json::Value> = lines
        .iter()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|r| r["fields"]["target"] == "legion::processes.notify")
        .collect();

    assert!(
        !swept.is_empty(),
        "⚠️ 线程 panic 了，日志里却一条 `legion::processes.notify` 的 warn 都没有 —— \
         `tracing::warn!` 要么没走到、要么被写成了 info（release 包就再也看不见）。\
         实际落盘 {} 行：{lines:#?}",
        lines.len()
    );
    let rec = &swept[0];
    assert_eq!(
        rec["level"], "warn",
        "级别不是 warn ⇒ release 包默认只写 warn 及以上，这条等于没写（#1095）"
    );
    assert!(
        rec["msg"].as_str().unwrap_or_default().contains("接住"),
        "日志那条不是「已接住」那条，实际 msg = {:?}",
        rec["msg"]
    );
    // ⭐ 字段得真能读出来。只断言「有这条 warn」会放过一个**永远为空**的字段
    //    （`&Box<dyn Any>` 被 unsize 成 `&dyn Any` 那个降，实测过：三种 panic 全读不出）。
    assert!(
        rec["fields"]["panic"]
            .as_str()
            .unwrap_or_default()
            .contains("故意炸一次"),
        "`panic` 字段没读出 notifier 那句原话 —— 字段是死的，读日志的人看不到炸在哪：{:?}",
        rec["fields"]["panic"]
    );
    println!("【日志】炸的那一拍落下了：{rec}");
}
