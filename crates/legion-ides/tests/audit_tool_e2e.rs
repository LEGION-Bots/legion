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
mod common;

use common::agent_for_test;
use legion_ides::tool_audit::ToolAuditSink;
use legion_ides::{memory_db_path, open_memory};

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

    let assembled = agent_for_test(llm, "你是一个简洁的助手。", memory, ws)
        .events(audit_sink(db.clone(), "t1"))
        .chat_log(db.clone(), "t1", "testrun")
        .build();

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
    let assembled = agent_for_test(llm, "你是一个简洁的助手。", memory, ws)
        .events(audit_sink(db.clone(), "t1"))
        .build();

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

/// 造一条**带结果正文**的历史流水 —— `dump` 要经 turn → message 两条 join 才拿到全文。
///
/// ⚠️ `started_at` 用 **12:00Z**（跟 `audit_tool` 的单测同一把尺子）：
/// UTC±11 都落在同一天，测试结果不取决于跑在哪台机器上。
fn seed_with_result(db: &Db, agent: &str, call_id: &str, result: &str) {
    use legion_core::domain::chat::{ChatMessage, ChatRole, ChatTurn};
    let at = "2026-11-19T12:00:00.000Z";
    let turn_id = format!("{agent}#{call_id}");
    let plain = |role: ChatRole, content: &str, tool_call_id: Option<&str>| ChatMessage {
        role,
        origin: None,
        content: content.into(),
        parts: vec![],
        reasoning: None,
        tool_calls: vec![],
        tool_call_id: tool_call_id.map(String::from),
    };
    chat_log::append_turn(
        db,
        &ChatTurn {
            id: turn_id.clone(),
            agent_id: agent.into(),
            started_at: at.into(),
            elapsed_ms: None,
            end_reason: None,
            last_finish: None,
            error: None,
            messages: vec![
                plain(ChatRole::User, "跑一下", None),
                plain(ChatRole::Tool, result, Some(call_id)),
            ],
            seq: None,
        },
    )
    .expect("落 turn");
    chat_log::record_tool_start(
        db,
        &ToolCallRecord {
            agent_id: agent.into(),
            turn_id,
            call_id: call_id.into(),
            iter: 1,
            name: "bash".into(),
            arguments: r#"{"command":"ls"}"#.into(),
            ok: None,
            elapsed_ms: None,
            detail: None,
            result_size: None,
            started_at: at.into(),
        },
    )
    .expect("落 start");
}

/// ⭐⭐⭐ agent 真能调到 `legion_audit_dump`：**文件真的落了，全文真的在里面**。
///
/// # 这条守的是单测守不到的那一段
///
/// | 可能断在哪 | 只有端到端能发现 |
/// |---|---|
/// | 声明了但没 `set.add`（#105 那个病） | ✅ 报 unknown tool |
/// | 工具拿到了 scope，但**没拿到 roots** | ✅ 文件落到别处 / 根本没落 |
/// | scope 绑错 agent | ✅ 档案里没有那条 |
///
/// ⚠️ 「返回里**不许**有正文」这条**不在**这里验 —— 它由 `audit_tool` 的
/// `dump_writes_the_file_and_returns_only_the_path` 守（那条直接看原始 JSON，
/// 比从事件流里翻更准）。这里验的是**整条链路通没通**。
#[tokio::test]
async fn agent_can_dump_a_whole_day_into_a_file() {
    const WHOLE: &str = "THE-WHOLE-OUTPUT-OF-THAT-BASH";

    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();

    let db = in_memory_db();
    seed_with_result(&db, "t1", "c1", WHOLE);

    let llm = Arc::new(FakeLlm::new(vec![
        AssistantReply::calls(
            "把那天调出来",
            vec![ToolCall {
                id: "call_dump_1".into(),
                name: "legion_audit_dump".into(),
                arguments: r#"{"date":"2026-11-19"}"#.into(),
            }],
        ),
        AssistantReply::text("拿到路径了"),
    ]));

    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();
    let assembled = agent_for_test(llm, "你是一个简洁的助手。", memory, ws)
        .events(audit_sink(db.clone(), "t1"))
        .chat_log(db.clone(), "t1", "testrun")
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("把 11-19 那天的工具输出给我"));

    wait_until(
        || {
            let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
            page.items
                .iter()
                .any(|i| i.name == "legion_audit_dump" && i.ok.is_some())
        },
        "审计表里出现一条带结果的 legion_audit_dump 调用",
    )
    .await;

    let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
    let call = page
        .items
        .iter()
        .find(|i| i.name == "legion_audit_dump")
        .expect("该有一条 legion_audit_dump");

    // ── 断言 ①：调用**真的成功了** ──
    // ⚠️ 不能只看 ok：上游把业务错误也包成 ok=true。要看返回有没有内容。
    assert_eq!(call.ok, Some(true), "legion_audit_dump 调用失败");
    let size = call.result_size.unwrap_or(0);
    assert!(
        size > 0,
        "返回是空的 —— ok=true 但 result_size=0 说明里面是错误信封"
    );

    // ── 断言 ②：文件**真的落了**，而且里面有全文 ──
    //
    // ⚠️ 路径走 `audit_dump_root()` 而不是写死 `$TMPDIR/legion-audit-dump`：
    //    测试进程会被 `should_isolate_test_home` 重定向到隔离根，
    //    写死会验到开发机真实的 TMPDIR 上去。
    let root = legion_core::paths::audit_dump_root();
    let expect = root.join("t1").join("2026-11-19.txt");
    let saved = std::fs::read_to_string(&expect).unwrap_or_else(|e| {
        panic!(
            "文件没落在 {}（{e}）—— 工具大概率没拿到落盘根",
            expect.display()
        )
    });
    assert!(
        saved.contains(WHOLE),
        "结果正文必须在文件里，实际内容：{saved}"
    );

    // ── 断言 ③：只建自己 agent 的目录 ──
    let other = root.join("t2");
    assert!(
        !other.exists(),
        "不该有别的 agent 的目录：{}",
        other.display()
    );
}
