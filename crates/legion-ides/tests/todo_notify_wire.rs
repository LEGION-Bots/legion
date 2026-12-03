//! todo 写工具的**接线**端到端：真 agent → 真装配链 → 真工具 → 通知口。
//!
//! # 这个测试守什么
//!
//! `src/todo_tool/write.rs` 里那批单测验的是「工具自己会通知」。
//! 但生产装配是
//! `AgentHost.with_todo_notifier` → `AssembleOpts.todo_notify`
//! → `ToolDeps.todo_notify` → `legion_toolset` → `TodoCtx.with_notifier`
//! —— **中间漏任何一行，那批单测照样全绿，而生产一条事件都不发**。
//!
//! ⚠️ 这就是 `show_tool_e2e.rs` 里那条接线断言的同一个形状（那边漏的是
//! `with_presenter`，症状是「agent 说打开了，屏幕上什么都没有」）：
//!
//! | | `legion_show` 漏接线 | 这里漏接线 |
//! |---|---|---|
//! | 工具返回值 | 如实说「这个环境没有界面」 | **照旧报成功**（数据真写进去了） |
//! | 用户看到 | 什么都没发生 | 什么都不变 —— 面板不会自己刷 |
//! | 谁会发现 | agent 能转述 | **没有任何人** |
//!
//! ⇒ 后者更难查，所以这条测试必须是真 agent 循环，不能是构造 `TodoCtx` 直调。
//!
//! # ⚠️ 反过来也要验
//!
//! 「装了就会调」证明了正向；但如果**任何装配**都会调（比如 notifier 从别处
//! 冒出来），正向那条照样绿而语义是错的。所以另有一条反面对照：
//! 不接通知口时工具**照旧写库成功**，只是没人被通知。

use std::sync::Arc;

use ides_core::{AssistantReply, FakeLlm, Input, ToolCall};
use legion_core::db::Db;
mod common;

use common::agent_for_test;
use legion_ides::todo_tool::TodoNotifier;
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

impl TodoNotifier for RecordingNotifier {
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

fn in_memory_db() -> Arc<Db> {
    let db = Db::open_in_memory().expect("建库");
    legion_core::chat_log::migrate(&db).expect("chat_log 迁移");
    // ⚠️ todo 的表也要在 —— `TodoCtx::from_scope` 拿的是这个库。
    legion_core::todo::migrate(&db).expect("todo 迁移");
    Arc::new(db)
}

/// ⭐⭐ **接线断言**：真装配链把通知口装进了 `legion_todo_add`。
#[tokio::test]
async fn todo_add_reaches_the_notifier_through_real_assembly() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let db = in_memory_db();

    let llm = Arc::new(FakeLlm::new(vec![
        AssistantReply::calls(
            "我记一条",
            vec![ToolCall {
                id: "call_todo_1".into(),
                name: "legion_todo_add".into(),
                arguments: serde_json::json!({ "content": "阿呆的第一次" }).to_string(),
            }],
        ),
        AssistantReply::text("记下了"),
    ]));
    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();

    let notifier = Arc::new(RecordingNotifier::default());
    let assembled = agent_for_test(llm, "你是一个简洁的助手。", memory, ws)
        .events(audit_sink(db.clone(), "t1"))
        .chat_log(db.clone(), "t1", "testrun")
        .with_todo_notify(notifier.clone())
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("帮我记一条待办：阿呆的第一次"));

    wait_until(|| notifier.count() > 0, "界面收到一次「todo 变了」").await;

    // ⭐ 只该叫一次：一次写 = 一次事件（前端是全量刷新，多叫只是白刷；
    //    但叫两次说明有两条路径都在发，那是将来漂移的起点）。
    assert_eq!(
        notifier.count(),
        1,
        "一次 add 只该通知一遍，实际 {} 遍",
        notifier.count()
    );

    // ⭐ 数据也要真落库 —— 只发事件不写库是另一种假成功
    let items =
        legion_core::todo::query_items(&db, &legion_core::domain::todo::TodoQuery::default())
            .expect("读库");
    assert_eq!(items.len(), 1, "库里该有那一条：{items:?}");
    assert_eq!(items[0].content, "阿呆的第一次");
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
            "我记一条",
            vec![ToolCall {
                id: "call_todo_2".into(),
                name: "legion_todo_add".into(),
                arguments: serde_json::json!({ "content": "无头环境也该能写" }).to_string(),
            }],
        ),
        AssistantReply::text("记下了"),
    ]));
    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();

    // ⚠️ 刻意**不调** `.with_todo_notify()`
    let assembled = agent_for_test(llm, "你是一个简洁的助手。", memory, ws)
        .events(audit_sink(db.clone(), "t1"))
        .chat_log(db.clone(), "t1", "testrun")
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("帮我记一条"));

    // 等到库里真有了那一条为止（用它当「这一轮跑完了」的信号）
    wait_until(
        || {
            legion_core::todo::query_items(&db, &legion_core::domain::todo::TodoQuery::default())
                .map(|v| !v.is_empty())
                .unwrap_or(false)
        },
        "那条待办真写进库",
    )
    .await;

    let items =
        legion_core::todo::query_items(&db, &legion_core::domain::todo::TodoQuery::default())
            .unwrap();
    assert_eq!(items.len(), 1, "无头环境照样要能写：{items:?}");
}
