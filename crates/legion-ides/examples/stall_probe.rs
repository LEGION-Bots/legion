//! 端到端探针：后台任务「跑太久」告警（issue #692）。
//!
//! ## 它验什么
//!
//! 三条判据，都是**真跑**出来的，不是从实现推的：
//!
//! | 判据 | 怎么验 |
//! |---|---|
//! | 超过阈值会叫 | 起一个 `sleep 20`，阈值给 1 秒，等 sweeper 拍到 |
//! | **oneshot** | 再等 5 秒（跨 5 拍），告警**还是一条** |
//! | 不 kill | 收到告警之后，进程**还在跑** |
//! | `null` 关掉 | 起一条订阅 `None` 的，跑够时间也不叫 |
//!
//! ## 怎么跑
//!
//! ```text
//! cargo run -p legion-ides --example stall_probe
//! ```
//!
//! ⚠️ 这里用的 `set_notifier` 是**真的会起 1 秒 sweeper 线程**那个，
//! 所以验的是**真线程 + 真表 + 真进程**，不是 `tick()` 手动推。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use legion_core::ports::{ProcessNotice, ProcessNotifier, ProcessStall};

/// 记下收到的每一条告警。
#[derive(Default)]
struct Recorder {
    finished: Mutex<Vec<String>>,
    stalled: Mutex<Vec<(String, String)>>,
}

impl ProcessNotifier for Recorder {
    fn finished(&self, agent: &str, notice: ProcessNotice) {
        self.finished
            .lock()
            .unwrap()
            .push(format!("[{agent}] {}", notice.message()));
    }

    fn stalled(&self, agent: &str, notice: ProcessStall) {
        self.stalled
            .lock()
            .unwrap()
            .push((agent.to_string(), notice.message()));
    }
}

fn main() {
    let rec = Arc::new(Recorder::default());
    legion_core::processes::set_notifier(rec.clone());

    let cwd = std::env::current_dir().unwrap();

    // ── ① 订阅了 1 秒的（不 kill，只叫） ──
    println!("── 起一条 sleep 20，阈值 1 秒 ──");
    let (child, group) = spawn("sleep 20");
    let row = legion_core::processes::register(
        child,
        group,
        legion_core::processes::ProcessMeta {
            agent: "probe-agent".to_string(),
            kind: legion_core::processes::ProcessKind::Bash,
            command: "sleep 20".to_string(),
            cwd: cwd.display().to_string(),
            title: Some("验 stall 通知（1 秒阈值）".to_string()),
        },
        Some(Duration::from_secs(1)),
    );
    let id = row.id.as_str().to_string();
    println!("   id = {id}");

    // ── ② 订阅了「别管我」的（同一条命令，`None`） ──
    let (child2, group2) = spawn("sleep 20");
    let row2 = legion_core::processes::register(
        child2,
        group2,
        legion_core::processes::ProcessMeta {
            agent: "probe-agent".to_string(),
            kind: legion_core::processes::ProcessKind::Bash,
            command: "sleep 20 (quiet)".to_string(),
            cwd: cwd.display().to_string(),
            title: None,
        },
        None,
    );
    let id2 = row2.id.as_str().to_string();
    println!("   id2 = {id2}（订阅 None，不该叫）");

    // 等 sweeper 拍到（它 1 秒一拍，阈值 1 秒 ⇒ 2～3 秒内必到）
    println!("\n等 4 秒……");
    std::thread::sleep(Duration::from_secs(4));

    let first_count = rec.stalled.lock().unwrap().len();
    println!("\n── 4 秒后：收到 {first_count} 条告警 ──");
    for (agent, msg) in rec.stalled.lock().unwrap().iter() {
        println!("[{agent}]\n{msg}\n");
    }

    // ── oneshot：再等 5 秒（跨 5 拍）──
    println!("再等 5 秒（跨 5 拍）验 oneshot……");
    std::thread::sleep(Duration::from_secs(5));
    let after_count = rec.stalled.lock().unwrap().len();
    println!("── 9 秒后：一共 {after_count} 条 ──");

    // ── 不 kill：进程还在跑吗？ ──
    let still_running = legion_core::processes::get(&id.parse().unwrap())
        .map(|r| !r.status.is_terminal())
        .unwrap_or(false);

    // ── 收尾 ──
    legion_core::processes::stop(&id.parse().unwrap());
    legion_core::processes::stop(&id2.parse().unwrap());

    // ── 判据汇总 ──
    println!("\n══════ 判据 ══════");
    let got_for_id = rec
        .stalled
        .lock()
        .unwrap()
        .iter()
        .any(|(_, m)| m.contains(&id));
    let got_for_id2 = rec
        .stalled
        .lock()
        .unwrap()
        .iter()
        .any(|(_, m)| m.contains(&id2));

    report("① 超阈值会叫", got_for_id);
    report(
        "② oneshot（只一条）",
        after_count == first_count && first_count >= 1,
    );
    report("③ 不 kill（进程还在跑）", still_running);
    report("④ None 订阅不叫", !got_for_id2);
}

fn spawn(cmd: &str) -> (std::process::Child, legion_core::spawn::ProcessGroup) {
    let mut c = std::process::Command::new("sh");
    c.arg("-c").arg(cmd);
    legion_core::spawn::configure_process_group(&mut c);
    let child = c.spawn().expect("起 sh 不该失败");
    let group = legion_core::spawn::ProcessGroup::attach(&child);
    (child, group)
}

fn report(name: &str, ok: bool) {
    println!("{} {name}", if ok { "✅" } else { "❌" });
}
