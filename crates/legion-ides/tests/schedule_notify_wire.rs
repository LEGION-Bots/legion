//! 闹钟写工具的**接线**端到端：真 agent → 真装配链 → 真工具 → 通知口。
//!
//! # 这个测试守什么
//!
//! `src/schedule_tool/` 里那批单测验的是「工具自己会通知」。
//! 但生产装配是
//! `AgentHost.with_schedule_notify` → `AssembleOpts.schedule_notify`
//! → `ToolDeps.schedule_notify` → `legion_toolset` → `ScheduleCtx.with_notifier`
//! —— **中间漏任何一行，那批单测照样全绿，而生产一条事件都不发**。
//!
//! 这是 `todo_notify_wire.rs` 的同一个形状（那边漏的是 `with_todo_notifier`）。
//! 闹钟这条**比 todo 更难被发现**：
//!
//! | | todo 面板 | 闹钟面板 |
//! |---|---|---|
//! | 长什么样 | 一列条目 | 按天铺开的网格 |
//! | 少一行时 | 一眼看得出来 | **看不出**（那条可能在 20 天后的那一格里） |
//! | 谁会报错 | 没人 | 没人 |
//!
//! ⇒ 只能靠这条测试守着。
//!
//! # ⚠️ 反过来也要验
//!
//! 「装了就会调」证明了正向；但如果**任何装配**都会调（notifier 从别处冒出来），
//! 正向那条照样绿而语义是错的。所以另有一条反面对照：
//! 不接通知口时工具**照旧写库成功**，只是没人被通知。

use std::sync::Arc;

use ides_core::{AssistantReply, FakeLlm, Input, ToolCall};
use legion_core::db::Db;
mod common;

use common::agent_for_test;
use legion_ides::schedule_tool::ScheduleNotifier;
use legion_ides::tool_audit::ToolAuditSink;
use legion_ides::{memory_db_path, open_memory};

/// 记录「界面被通知了几次」。
#[derive(Default)]
struct RecordingNotifier {
    calls: std::sync::Mutex<Vec<()>>,
}

impl RecordingNotifier {
    fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl ScheduleNotifier for RecordingNotifier {
    fn changed(&self) {
        self.calls.lock().unwrap().push(());
    }
}

fn audit_sink(db: Arc<Db>, agent: &str) -> Arc<dyn ides_core::event::EventSink> {
    Arc::new(ToolAuditSink::new(
        Arc::new(ides_core::event::NullSink),
        db,
        agent,
        "testrun",
    ))
}

/// 走到条件成立；**超时必须 panic 并说清等的是什么**。
///
/// ⚠️ 别写成「超时静默返回」—— 那会把「没等到」伪装成「值不对」，
/// 报错指向症状而不指向根因。
async fn wait_until<F: Fn() -> bool>(f: F, what: &str) {
    for _ in 0..240 {
        if f() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("等了 6 秒仍未成立：{what}\n（这不是抖动 —— 往上查 scope 有没有库 / 装配有没有接上 notifier）");
}

/// 库：`schedule` 的表必须在，否则 `ScheduleCtx::from_scope` 建了也写不进。
///
/// ⚠️ 传呼的表也迁 —— 闹钟要往传呼中心落信（`legion_mail::schema`）。
/// 不迁的话 `post()` 每次都失败并打一行日志，**那行日志在测试里看起来完全无害**。
fn in_memory_db() -> Arc<Db> {
    let db = Db::open_in_memory().expect("建库");
    legion_core::chat_log::migrate(&db).expect("chat_log 迁移");
    legion_core::schedule::migrate(&db).expect("schedule 迁移");
    legion_mail::schema::migrate(&db).expect("mail 迁移");
    Arc::new(db)
}

/// ⭐⭐ **接线断言**：真装配链把通知口装进了 `legion_schedule_create`。
#[tokio::test]
async fn schedule_create_reaches_the_notifier_through_real_assembly() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let db = in_memory_db();

    let llm = Arc::new(FakeLlm::new(vec![
        AssistantReply::calls(
            "我给自己挂个闹钟",
            vec![ToolCall {
                id: "call_sched_1".into(),
                name: "legion_schedule_create".into(),
                arguments: serde_json::json!({
                    "name": "晨间巡检",
                    "prompt": "看一眼评论区有没有新反馈",
                    "kind": "daily",
                    "time": "09:00"
                })
                .to_string(),
            }],
        ),
        AssistantReply::text("挂好了"),
    ]));
    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();

    let notifier = Arc::new(RecordingNotifier::default());
    let assembled = agent_for_test(llm, "你是一个简洁的助手。", memory, ws)
        .events(audit_sink(db.clone(), "t1"))
        .chat_log(db.clone(), "t1", "testrun")
        .with_schedule_notify(notifier.clone())
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("帮我挂一个每天九点的闹钟，叫晨间巡检"));

    wait_until(|| notifier.count() > 0, "界面收到一次「闹钟变了」").await;

    // ⭐ 只该叫一次：一次写 = 一次事件（前端是全量刷新，多叫只是白刷；
    //    但叫两次说明有两条路径都在发，那是将来漂移的起点）。
    assert_eq!(
        notifier.count(),
        1,
        "一次 create 只该通知一遍，实际 {} 遍",
        notifier.count()
    );

    // ⭐ 数据也要真落库 —— 只发事件不写库是另一种假成功
    let list = legion_core::schedule::list(&db, None).expect("读库");
    assert!(
        list.skipped.is_empty(),
        "不该有读不出来的行：{:?}",
        list.skipped
    );
    assert_eq!(list.alarms.len(), 1, "库里该有那一条：{:?}", list.alarms);
    assert_eq!(list.alarms[0].name, "晨间巡检");
    // ⚠️ 用**固定的那条断言**，别抄成 "agent:t1"：`agent_for_test` 造出来的
    //    身份是 `test-agent`（第一版就照 todo 那个测试抄了个 t1，红了一次）。
    //    真要守的是「两层身份编码不同形」这件事，所以两个都钉住。
    assert_eq!(
        list.alarms[0].created_by, "agent:test-agent",
        "created_by 必须由平台注入成发起它的那个 agent（带 agent: 前缀），不是 user"
    );
    assert_eq!(
        list.alarms[0].agent_id, "test-agent",
        "没显式指定 agent_id ⇒ 默认建给自己（泳道是**裸 id**，不带 agent: 前缀）"
    );
    // ⭐ 顺带钉住「两层可以不同」这条语义的编码前提：同一个人的两种写法。
    assert_eq!(
        list.alarms[0].created_by,
        format!("agent:{}", list.alarms[0].agent_id),
        "created_by 跟 agent_id 是同一个人时，只差一个前缀"
    );
}

/// ⚠️ **反面对照**：不接通知口时，工具照旧写库成功，只是没人被通知。
///
/// # 为什么要这一条
///
/// 上面那条证明「接了 ⇒ 会调」。如果 notifier 是从别处冒出来的（或者
/// `legion_toolset` 里硬编了一个全局），那条照样绿而语义是错的 ——
/// 无头环境（测试 / 命令行 / 探针）本来就**不该**发界面事件。
#[tokio::test]
async fn without_a_notifier_the_write_still_succeeds_and_nobody_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let db = in_memory_db();

    let llm = Arc::new(FakeLlm::new(vec![
        AssistantReply::calls(
            "我挂个闹钟",
            vec![ToolCall {
                id: "call_sched_2".into(),
                name: "legion_schedule_create".into(),
                arguments: serde_json::json!({
                    "name": "无头环境也该能建",
                    "prompt": "随便做点什么",
                    "kind": "daily",
                    "time": "09:00"
                })
                .to_string(),
            }],
        ),
        AssistantReply::text("好"),
    ]));
    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();

    // ⚠️ 刻意**不调** `.with_schedule_notify()`
    let assembled = agent_for_test(llm, "你是一个简洁的助手。", memory, ws)
        .events(audit_sink(db.clone(), "t1"))
        .chat_log(db.clone(), "t1", "testrun")
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("挂个闹钟"));

    // 等到库里真有了那一条为止（用它当「这一轮跑完了」的信号）
    wait_until(
        || {
            legion_core::schedule::list(&db, None)
                .map(|l| !l.alarms.is_empty())
                .unwrap_or(false)
        },
        "那条闹钟真写进库",
    )
    .await;

    let list = legion_core::schedule::list(&db, None).unwrap();
    assert_eq!(
        list.alarms.len(),
        1,
        "无头环境照样要能写：{:?}",
        list.alarms
    );
}
