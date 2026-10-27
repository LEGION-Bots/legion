//! **工具审计的端到端验收**：真跑一轮带工具调用的对话，看审计表有没有东西。
//!
//! 判据：单测（`tool_audit.rs` 的 `records_start_then_complete`）验的是
//! **sink 层**；这里验的是**整条链路**——
//! `spawn_runtime` → LLM → 真工具执行 → `ToolStart`/`ToolComplete` →
//! `ToolAuditSink` → `chat_tool_call` 表。
//!
//! 只验 sink 层是不够的：插件装上了但没接进装配链，跟没装一样。

use std::sync::Arc;

use ides_core::{AssistantReply, FakeLlm, Input, ToolCall};
use legion_core::chat_log;
use legion_core::db::Db;

use legion_ides::tool_audit::ToolAuditSink;
use legion_ides::{assemble_agent, memory_db_path, open_memory, ChatLogTarget};

/// 造一个「包了审计 + 下游什么都不做」的 sink。
///
/// ⚠️ 生产路径里这一步由 `IdesAgentHost::create` 自动做
/// （见 `host.rs` 的 `event_sink` 那段）；测试里手搓一份，
/// 是为了**不依赖 host 的凭据/配置**也能验这件事。
fn audit_sink(db: Arc<Db>, agent: &str) -> Arc<dyn ides_core::event::EventSink> {
    Arc::new(ToolAuditSink::new(
        Arc::new(ides_core::event::NullSink),
        db,
        agent,
        "testrun",
    ))
}

fn chat_db() -> Arc<Db> {
    let db = Arc::new(Db::open_in_memory().expect("开内存库"));
    chat_log::migrate(&db).expect("建表");
    db
}

/// 走到 `count` 稳定（或超时）。
async fn wait_until<F: Fn() -> usize>(f: F, want: usize) {
    for _ in 0..200 {
        if f() >= want {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

/// ⭐⭐ 真跑一轮工具调用，验审计表。
///
/// 剧本：iter1 要求 `read` 某个文件 → iter2 给结论。
#[tokio::test]
async fn a_real_tool_call_lands_in_audit_table() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("hello.txt"), "你好，世界").unwrap();

    let llm = Arc::new(FakeLlm::new(vec![
        // iter 1：要求读文件（会继续循环）
        AssistantReply::calls(
            "我读一下",
            vec![ToolCall {
                id: "call_read_1".into(),
                name: "read".into(),
                arguments: r#"{"path":"hello.txt"}"#.into(),
            }],
        )
        .with_reasoning("需要先看看内容"),
        // iter 2：给结论（结束循环）
        AssistantReply::text("读到了：你好，世界"),
    ]));

    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();
    let db = chat_db();

    let assembled = assemble_agent(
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
    );

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("读一下 hello.txt"));

    wait_until(
        || {
            chat_log::list_tool_calls(&db, "t1", None, false, None)
                .unwrap()
                .len()
        },
        1,
    )
    .await;

    // ── 断言 ①：审计表里有一条 read ──
    let calls = chat_log::list_tool_calls(&db, "t1", None, false, None).unwrap();
    assert_eq!(
        calls.len(),
        1,
        "应当有 1 条工具调用记录（实际 {}）",
        calls.len()
    );

    let c = &calls[0];
    assert_eq!(c.name, "read");
    assert_eq!(c.call_id, "call_read_1");
    assert_eq!(
        c.arguments, r#"{"path":"hello.txt"}"#,
        "参数必须原文照存（不解析、不美化）"
    );
    assert_eq!(c.iter, 1, "第一次迭代");
    assert!(c.turn_id.starts_with("t1#"), "turn_id 要带 agent 前缀");

    // ── 断言 ②：拿到了结果（ok 不是 NULL）──
    assert_eq!(
        c.ok,
        Some(true),
        "读完应当有结果。如果是 None，说明 ToolComplete 没接上"
    );
    assert!(c.elapsed_ms.is_some(), "应当有耗时");
    assert!(
        c.result_size.unwrap_or(0) > 0,
        "结果大小应当 > 0（真读到了内容）"
    );

    // ── 断言 ③：聊天记录那边也有一轮（两条链路都要通）──
    assert_eq!(
        chat_log::count_turns(&db, "t1").unwrap(),
        1,
        "同一轮也要落进聊天记录"
    );

    rt.shutdown().await;
}

/// ⚠️⚠️ **`ok` 是「技术成功」，不是「业务成功」** —— 这条测试把它钉死。
///
/// `read` 一个不存在的文件：工具**正常返回**（把错误包成信封 `Ok(...)`），
/// 所以上游算 `ok = true`（`detail.is_none()`）。
///
/// 这不是 bug，是上游有意的设计：业务错误让模型看见并自己纠错，
/// 返回 `Err` 反而可能中断整轮。
///
/// **但它是个陷阱**：看审计表的人会以为「read 成功了」。
/// 想判断业务成败必须看结果内容，不能只看 `ok`。
///
/// ⇒ 这条测试的价值：如果哪天上游把 `ok` 改成业务语义，
/// 这里会红，提醒我们「审计的判据变了」。
#[tokio::test]
async fn ok_is_technical_success_not_business_success() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    // 不创建这个文件 ⇒ read 必失败

    let llm = Arc::new(FakeLlm::new(vec![
        AssistantReply::calls(
            "我读一下",
            vec![ToolCall {
                id: "c_fail".into(),
                name: "read".into(),
                arguments: r#"{"path":"does-not-exist.txt"}"#.into(),
            }],
        ),
        AssistantReply::text("读不到，文件不存在"),
    ]));

    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();
    let db = chat_db();

    let assembled = assemble_agent(
        llm,
        "测试",
        memory,
        audit_sink(db.clone(), "t1"),
        ws,
        Some(ChatLogTarget {
            db: db.clone(),
            agent_id: "t1".into(),
            run_id: "testrun".into(),
        }),
    );

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("读一下 does-not-exist.txt"));

    // 等 ok 落定（不是 NULL 就算到）
    for _ in 0..200 {
        let calls = chat_log::list_tool_calls(&db, "t1", None, false, None).unwrap();
        if calls.first().map(|c| c.ok.is_some()).unwrap_or(false) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    let calls = chat_log::list_tool_calls(&db, "t1", None, false, None).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].ok,
        Some(true),
        "⚠️ 上游 `ok` = 技术成功（工具没崩），**不是业务成功**。\n\
         `read` 读不到文件时返回的是错误信封 `Ok(...)` ⇒ ok = true。\n\
         如果这里变成 Some(false)：说明上游把 ok 改成业务语义了，\
         那审计的判据要跟着改（本文件的文档注释写了为什么）。"
    );
    // ⚠️ 而「业务上失败」确实发生了 —— 结果里是**错误信封文本**（不是文件内容）。
    //    这正是「不能只看 ok」的证据：ok=true + 有结果 + 结果其实是错误。
    let size = calls[0].result_size.unwrap_or(0);
    assert!(
        size > 0,
        "错误信封也是有内容的（实测 219 字节），所以 result_size > 0\n\
          ⇒ **光看 `ok=true` + `result_size>0` 也判断不了业务成败**，\n\
         必须看内容。这条断言就是在钉这个事。"
    );

    rt.shutdown().await;
}

/// ⚠️ 不装 `ChatLogTarget` ⇒ 审计表也**不该**有东西（跟聊天记录一致）。
#[tokio::test]
async fn without_target_audit_table_stays_empty() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("a.txt"), "x").unwrap();

    let llm = Arc::new(FakeLlm::new(vec![
        AssistantReply::calls(
            "",
            vec![ToolCall {
                id: "c1".into(),
                name: "read".into(),
                arguments: r#"{"path":"a.txt"}"#.into(),
            }],
        ),
        AssistantReply::text("好了"),
    ]));

    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();
    let db = chat_db();

    let assembled = assemble_agent(
        llm,
        "测试",
        memory,
        Arc::new(ides_core::event::NullSink),
        ws,
        None,
    );

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("读 a.txt"));
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    assert_eq!(
        chat_log::list_tool_calls(&db, "t1", None, false, None)
            .unwrap()
            .len(),
        0,
        "没给 ChatLogTarget 就不该写审计"
    );

    rt.shutdown().await;
}
