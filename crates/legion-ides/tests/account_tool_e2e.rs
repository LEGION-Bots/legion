//! `legion_account` 的**端到端**测试：真 agent → 真装配链 → 真工具。
//!
//! # 这个测试守什么
//!
//! `legion_account` 从 2026-10-16 起**只在 `PlatformToolset` 里有声明**，
//! `legion_toolset()` 里没 `set.add` ⇒ agent 看得到说明书、调就报 unknown tool
//! （issue #105）。单测发现不了这种事（执行体自己好好的），
//! 只有让**真的 agent 循环**去调它才行。
//!
//! # ⚠️ 判据：靠「结果」验，不靠「没报错」验
//!
//! 工具调用失败时上游可能把错误包成正常返回。所以不能只看 `ok`，
//! 要看**返回里有没有实质内容**（`result_size > 0`）。

use std::sync::Arc;

use ides_core::{AssistantReply, FakeLlm, Input, ToolCall};
use legion_core::chat_log;
use legion_core::db::Db;
use legion_core::domain::chat::ToolCallQuery;
use legion_ides::assembly::ChatLogTarget;
use legion_ides::tool_audit::ToolAuditSink;
use legion_ides::{assemble_agent_with_refresh, memory_db_path, open_memory};

fn audit_sink(db: Arc<Db>, agent: &str) -> Arc<dyn ides_core::event::EventSink> {
    Arc::new(ToolAuditSink::new(
        Arc::new(ides_core::event::NullSink),
        db,
        agent,
        "testrun",
    ))
}

async fn wait_until<F: Fn() -> bool>(f: F, what: &str) {
    for _ in 0..240 {
        if f() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("等了 6 秒仍未成立：{what}\n（这不是抖动 —— 往上查工具有没有注册、scope 有没有绑上）");
}

fn in_memory_db() -> Arc<Db> {
    let db = Db::open_in_memory().expect("建库");
    chat_log::migrate(&db).expect("迁移");
    Arc::new(db)
}

/// ⭐⭐ agent 真能调到 `legion_account`，且**拿到了实质内容**。
#[tokio::test]
async fn agent_can_call_legion_account() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();

    let db = in_memory_db();
    let llm = Arc::new(FakeLlm::new(vec![
        AssistantReply::calls(
            "我查一下账户",
            vec![ToolCall {
                id: "call_acct_1".into(),
                name: "legion_account".into(),
                arguments: "{}".into(),
            }],
        ),
        AssistantReply::text("好"),
    ]));
    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();

    let assembled = assemble_agent_with_refresh(
        llm,
        "你是一个简洁的助手。",
        memory,
        audit_sink(db.clone(), "t1"),
        ws,
        Some(ChatLogTarget {
            db: db.clone(),
            agent_id: "t1".into(),
            run_id: "testrun".into(),
        }),
        // 测试路径：不装 session-focus（需要 agent 身份 + 状态源）
        None,
        // 测试路径：没有工作台
        None,
        None, // 不装 turn 开始刷新的 hook（测试路径）
    );

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("我还剩多少额度？"));

    wait_until(
        || {
            let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
            page.items
                .iter()
                .any(|i| i.name == "legion_account" && i.ok.is_some())
        },
        "审计表里出现一条带结果的 legion_account 调用",
    )
    .await;

    let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
    let c = page
        .items
        .iter()
        .find(|i| i.name == "legion_account")
        .expect("该有一条 legion_account");

    // ── 断言 ①：这次调用成功了 ──
    // ⚠️ 没 `set.add` 的话（issue #105）这里是 `Some(false)` + detail 报 unknown tool
    assert_eq!(
        c.ok,
        Some(true),
        "legion_account 调用失败 —— 大概是没 `set.add`（有声明无执行体）\n detail: {:?}",
        c.detail
    );

    // ── 断言 ②：返回**不是空的** ──
    // 未登录也是「有内容」的返回（带 message 说看不到），所以这条照样成立。
    assert!(
        c.result_size.unwrap_or(0) > 0,
        "返回是空的 —— ok=true 但 result_size=0 说明里面是错误信封"
    );
}
