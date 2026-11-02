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
use legion_core::domain::chat::ToolCallQuery;

use legion_ides::tool_audit::ToolAuditSink;
use legion_ides::{assemble_agent_with_refresh, memory_db_path, open_memory, ChatLogTarget};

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

/// 走到条件成立；**超时必须 panic**。
///
/// ⚠️⚠️ 上一版是「超时静默返回」，等于把真正的根因藏起来：
/// 断言会报「应当有 1 条，实际 0 条」，而真相是**根本没等到**
/// （链路断了 / 事件没发 / hook 没装）。报错指向症状，不指向根因。
///
/// ⇒ 判据：**等待函数的超时必须自己叫**，带着「等的是什么」一起叫。
///
/// ⚠️⚠️ 另一个坑（这条才是 CI 红的原因）：**条件必须覆盖所有断言的前置**。
/// 见下面 `a_real_tool_call_lands_in_audit_table` 的注释 ——
/// 只等「审计表有条记录」，是等不到「聊天记录落了一轮」的（两件事不同时机落库）。
async fn wait_until<F: Fn() -> bool>(f: F, what: &str) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!(
        "等了 5 秒仍未成立：{what}\n（这不是超时抖动，是链路断了 —— 往上查事件/hook 有没有接上）"
    );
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
    rt.submit(Input::user("读一下 hello.txt"));

    // ⚠️⚠️ 等的东西必须**覆盖下面每一条断言的前置**，不能只等其中一件。
    //
    // 这里踩过一个真坑（CI 上红，本地绿）：
    //   - `record_tool_start` 在 **ToolStart** 就落一行（ok = NULL）
    //   - `append_turn` 要等 **TurnEnd**（整轮结束）才落 `chat_turn`
    //   - 两者**不同时机**落库，ToolStart 严格更早
    // ⇒ 只等「审计表有 1 条」，返回时 turn 很可能还没落
    //   ⇒ 断言 ③ `count_turns == 1` 立刻红（left: 0）
    //
    // 本地大多绿、CI 红，是因为「wait 第一次检查时审计落库了没」这个先后
    // 在两边不同：本地第一次检查通常**早于** ToolStart ⇒ 要 sleep 一轮，
    // 25ms 后 turn 也好了；CI 上第一次检查撞在 ToolStart 之后 ⇒ 立刻返回 ⇒ 红。
    // 换句话说：**这不是抖动，是测试自己的竞态**。
    wait_until(
        || {
            let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
            // ① 审计行有了（ToolStart）
            page.items.len() == 1
                // ② 结果也回了（ToolComplete）
                && page.items[0].ok.is_some()
                // ③ 整轮落进聊天记录了（TurnEnd）—— 断言 ③ 依赖这个
                && chat_log::count_turns(&db, "t1").unwrap() == 1
        },
        "审计表有 1 条带结果的 read，且同一轮已落进聊天记录",
    )
    .await;

    // ── 断言 ①：审计表里有一条 read ──
    let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
    assert_eq!(
        page.items.len(),
        1,
        "应当有 1 条工具调用记录（实际 {}）",
        page.items.len()
    );

    let c = &page.items[0];
    assert_eq!(c.name, "read");
    assert_eq!(c.call_id, "call_read_1");
    // ⚠️ 全文走**详情**取（列表只给摘要，见 docs/tool-design.md §9.5）——
    //    「参数必须原文照存」这条判据验的是**详情里的那个字段**。
    let full = chat_log::get_tool_call(&db, "t1", c.seq)
        .unwrap()
        .expect("这一行该在");
    assert_eq!(
        full.arguments, r#"{"path":"hello.txt"}"#,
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

    let assembled = assemble_agent_with_refresh(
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
        // 测试路径：不装 session-focus（需要 agent 身份 + 状态源）
        None,
        // 测试路径：没有工作台
        None,
        None, // 不装 turn 开始刷新的 hook（测试路径）
    );

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("读一下 does-not-exist.txt"));

    // 等 ok 落定（不是 NULL 就算到）；同样要求「只有 1 条」——
    // 因为下面断言了 `calls.len() == 1`，条件要和它对齐（见 wait_until 的注释）。
    wait_until(
        || {
            let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
            page.items.len() == 1 && page.items[0].ok.is_some()
        },
        "审计表有 1 条 read，且 ok 已落定（不是 NULL）",
    )
    .await;

    let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(
        page.items[0].ok,
        Some(true),
        "⚠️ 上游 `ok` = 技术成功（工具没崩），**不是业务成功**。\n\
         `read` 读不到文件时返回的是错误信封 `Ok(...)` ⇒ ok = true。\n\
         如果这里变成 Some(false)：说明上游把 ok 改成业务语义了，\
         那审计的判据要跟着改（本文件的文档注释写了为什么）。"
    );
    // ⚠️ 而「业务上失败」确实发生了 —— 结果里是**错误信封文本**（不是文件内容）。
    //    这正是「不能只看 ok」的证据：ok=true + 有结果 + 结果其实是错误。
    let size = page.items[0].result_size.unwrap_or(0);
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

    let assembled = assemble_agent_with_refresh(
        llm,
        "测试",
        memory,
        Arc::new(ides_core::event::NullSink),
        ws,
        None,
        // 测试路径：不装 session-focus（需要 agent 身份 + 状态源）
        None,
        // 测试路径：没有工作台
        None,
        None, // 不装 turn 开始刷新的 hook（测试路径）
    );

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("读 a.txt"));

    // ⚠️ 断言「**不该有**」之前，必须先保证「该发生的都发生完了」。
    //    原来是 `sleep(500ms)` 再断言空 —— 那是**假阴性**：
    //    链路要是拖到 800ms，表也是空的，测试照样绿，
    //    但它验的其实变成「还没写完」而不是「不该写」。
    //    `shutdown()` 会等任务收尾（TurnEnd 之后）⇒ 此刻表还空，才是真的没写。
    rt.shutdown().await;

    assert_eq!(
        chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default())
            .unwrap()
            .items
            .len(),
        0,
        "没给 ChatLogTarget 就不该写审计"
    );
}
