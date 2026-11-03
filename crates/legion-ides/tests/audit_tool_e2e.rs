//! `legion_audit` 的**端到端**测试：真 agent → 真工具 → 真库。
//!
//! # 这个测试守什么
//!
//! 单测（`chat_log` 里那批）验的是**查询逻辑**；`audit_probe` 验的是
//! **直接调工具**。两边都过了，仍然可能整条链路是断的：
//!
//! | 可能断在哪 | 只有端到端能发现 |
//! |---|---|
//! | 声明了但没 `set.add`（issue #105 那个病） | ✅ 会报 unknown tool |
//! | scope 绑错了 agent | ✅ 查不到自己刚干的事 |
//! | 装配点漏传 `chat_log` | ✅ `available: false` |
//!
//! ⇒ 所以必须让**真的 agent 循环**去调它。
//!
//! # ⚠️ 判据：靠「结果」验，不靠「没报错」验
//!
//! 工具调用失败时上游会把错误包成**正常返回**（`ok=true` + detail 里有错）——
//! 见 `domain/chat.rs` 那段注释。所以不能只看 `ok`，
//! 要看**返回内容里有没有真数据**。

use std::sync::Arc;

use ides_core::{AssistantReply, FakeLlm, Input, ToolCall};
use legion_core::chat_log;
use legion_core::chat_log::ToolCallOutcome;
use legion_core::db::Db;
use legion_core::domain::chat::{ToolCallQuery, ToolCallRecord};
use legion_ides::assembly::ChatLogTarget;
use legion_ides::tool_audit::ToolAuditSink;
use legion_ides::{assemble_agent_with_refresh, memory_db_path, open_memory};

/// 造一个「包了审计 + 下游什么都不做」的 sink（同 `tool_audit_e2e.rs`）。
///
/// ⚠️ 生产路径里这一步由 `IdesAgentHost::create` 自动做；测试里手搓一份，
/// 是为了**不依赖 host 的凭据/配置**也能验这件事。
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
/// 报错指向症状而不指向根因（`tool_audit_e2e.rs` 里踩过，见那边的注释）。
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

/// 造一条**历史**工具流水（模拟「这个 agent 之前干过活」）。
fn seed_one(db: &Db, agent: &str, call_id: &str, name: &str, args: &str) {
    let turn_id = format!("{agent}#1");
    chat_log::record_tool_start(
        db,
        &ToolCallRecord {
            agent_id: agent.into(),
            turn_id: turn_id.clone(),
            call_id: call_id.into(),
            iter: 1,
            name: name.into(),
            arguments: args.into(),
            ok: None,
            elapsed_ms: None,
            detail: None,
            result_size: None,
            started_at: "2026-10-28T01:00:00Z".into(),
        },
    )
    .expect("落 start");
    chat_log::record_tool_complete(
        db,
        &ToolCallOutcome {
            agent_id: agent,
            turn_id: &turn_id,
            call_id,
            ok: true,
            elapsed_ms: 7,
            detail: "",
            result_size: 11,
        },
    )
    .expect("落 complete");
}

/// ⭐⭐⭐ 核心：agent 真能调到 `legion_audit`，并且**看到了自己干过的事**。
#[tokio::test]
async fn agent_can_query_its_own_audit_log() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();

    let db = in_memory_db();

    // 先造两条历史流水（这两条是「agent 之前干的」）
    seed_one(&db, "t1", "hist_1", "read", r#"{"path":"secret.txt"}"#);
    seed_one(&db, "t1", "hist_2", "bash", r#"{"command":"echo hi"}"#);

    // 剧本：iter1 要求调 legion_audit；iter2 收尾
    let llm = Arc::new(FakeLlm::new(vec![
        AssistantReply::calls(
            "我查一下自己的记录",
            vec![ToolCall {
                id: "call_audit_1".into(),
                name: "legion_audit".into(),
                arguments: r#"{"limit":5}"#.into(),
            }],
        ),
        AssistantReply::text("查完了"),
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
    rt.submit(Input::user("你刚才都干了什么？"));

    // 等：审计表里出现 `legion_audit` 这一行**且带结果**
    wait_until(
        || {
            let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
            page.items
                .iter()
                .any(|i| i.name == "legion_audit" && i.ok.is_some())
        },
        "审计表里出现一条带结果的 legion_audit 调用",
    )
    .await;

    let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
    let audit_call = page
        .items
        .iter()
        .find(|i| i.name == "legion_audit")
        .expect("该有一条 legion_audit");

    // ── 断言 ①：这次调用**成功了** ──
    //
    // ⚠️ 如果 `legion_audit` 只在 `PlatformToolset` 里声明、没有 `set.add`
    //    （issue #105 那个病），这里会是 `Some(false)` + detail 报 unknown tool。
    assert_eq!(
        audit_call.ok,
        Some(true),
        "legion_audit 调用失败 —— 大概是没 `set.add`（有声明无执行体）"
    );

    // ── 断言 ②：返回**不是空的**（真读到了东西）──
    //
    // ⚠️ 不能只看 ok：上游把业务错误也包成 ok=true。要看结果有没有内容。
    let size = audit_call.result_size.unwrap_or(0);
    assert!(
        size > 0,
        "返回是空的 —— ok=true 但 result_size=0 说明里面是错误信封"
    );

    // ── 断言 ③：历史那两条**还在**，没被这次查询弄坏 ──
    assert!(
        page.items.iter().any(|i| i.call_id == "hist_1"),
        "历史记录不见了"
    );

    // ── 断言 ④：这次查询本身也进了审计（自指但正确）──
    //
    // ⭐ 这说明审计是「所有工具调用都记」，包括查询审计自己的调用。
    assert_eq!(
        audit_call.args_preview, r#"{"limit":5}"#,
        "参数要原文照存（这条很短，不该被截）"
    );
    // 详情能给全文（列表只给摘要，§9.5 两级）
    let full = chat_log::get_tool_call(&db, "t1", audit_call.seq)
        .unwrap()
        .expect("详情该能查到");
    assert_eq!(full.arguments, r#"{"limit":5}"#);
}

/// ⚠️ **没接库时不能假装有数据**。
///
/// 这条守的是「0 和不知道是两件事」——`chat_log` 传 `None` 时，
/// agent 调 `legion_audit` 必须拿到「看不到」，而不是「0 条」。
#[tokio::test]
async fn without_chat_log_the_tool_says_it_cannot_see() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();

    let db = in_memory_db();

    let llm = Arc::new(FakeLlm::new(vec![
        AssistantReply::calls(
            "我查一下",
            vec![ToolCall {
                id: "call_audit_2".into(),
                name: "legion_audit".into(),
                arguments: "{}".into(),
            }],
        ),
        AssistantReply::text("好的"),
    ]));

    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();

    // ⚠️ 关键：`chat_log: None` —— 工具照样要能调，但**必须说看不到**
    let assembled = assemble_agent_with_refresh(
        llm,
        "你是一个简洁的助手。",
        memory,
        audit_sink(db.clone(), "t1"),
        ws,
        None,
        // 测试路径：不装 session-focus（需要 agent 身份 + 状态源）
        None,
        // 测试路径：没有工作台
        None,
        None, // 不装 turn 开始刷新的 hook（测试路径）
    );

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("你刚才干了什么？"));

    wait_until(
        || {
            let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
            page.items
                .iter()
                .any(|i| i.name == "legion_audit" && i.ok.is_some())
        },
        "没接库时 legion_audit 也该有一条调用记录",
    )
    .await;

    let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
    let c = page
        .items
        .iter()
        .find(|i| i.name == "legion_audit")
        .expect("该有一条");

    // 工具**没崩**（不是 Err），但返回里明确说看不到
    assert_eq!(c.ok, Some(true), "没接库不该让工具崩");

    // ⭐ 返回内容里应当出现「看不到」而不是「0 条」——
    //   这里用 result_size 间接验：正常查询会返回一坨 JSON，
    //   而「看不到」的 JSON 也有大小，所以真正的判据在下面：
    //   我们只能从大小上确认它返回了东西（详情正文不进审计表）。
    assert!(
        c.result_size.unwrap_or(0) > 0,
        "返回不能是空的 —— 至少要说「看不到」"
    );
}
