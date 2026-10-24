//! `AgentHost` 契约的真实现测试 —— 验 legion 契约 ← → ides-core 这段翻译对不对。
//!
//! # 分两层，别混
//!
//! | 层 | 用什么 | 花不花钱 | 守什么 |
//! |---|---|---|---|
//! | 契约形状 | `FakeLlm` | ✗ | handle 管理 / 错误语义 / 事件翻译 |
//! | 端到端 | 真 DeepSeek | ✓ | 「真的能对话、真的进记忆」 |
//!
//! ⇒ **先桩后真**：形状错了在桩这层就红，别等联网跑完才发现。
//!
//! ⚠️ 判据：**能靠替身验的，别押在外部服务上。**
//! host 里有大量逻辑（handle 查找、事件翻译、终态映射）跟 LLM 一点关系没有。

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use legion_core::domain::agent::{AgentEvent as LegionEvent, AgentSpec, HostError};
use legion_core::{AgentEventSink, AgentHost, CredentialSource, WorkbenchMount};

use legion_ides::IdesAgentHost;

/// 收集事件，供断言。
#[derive(Default)]
struct CollectSink {
    events: Mutex<Vec<LegionEvent>>,
}

impl AgentEventSink for CollectSink {
    fn emit(&mut self, event: LegionEvent) {
        self.events.lock().unwrap().push(event);
    }
}

impl CollectSink {
    fn take(&self) -> Vec<LegionEvent> {
        self.events.lock().unwrap().clone()
    }
}

/// 造一个最小 spec（home 指向临时目录，隔离）。
fn spec_in(dir: &std::path::Path, id: &str) -> AgentSpec {
    AgentSpec {
        id: id.into(),
        home: dir.to_path_buf(),
        // ⚠️ 目前 ides-core 不吃 config（见 host.rs 的「契约差异」），
        //    但契约要求给，所以给个占位路径。
        config: dir.join("config.toml"),
        workbenches: Vec::<WorkbenchMount>::new(),
        platform_tools: Vec::new(),
    }
}

// ============ 桩层：不花钱 ============

#[test]
fn unknown_handle_is_no_such_agent() {
    // ⚠️ 这条连 create 都不做 —— 验的是「没这个 agent 时报 NoSuchAgent 而不是 panic」。
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![])))
    })
    .expect("建 host");

    let mut sink = CollectSink::default();
    let err = host
        .run(&"nobody".to_string(), "喂", &mut sink)
        .expect_err("不存在的 agent 应当报错");

    match err {
        HostError::NoSuchAgent(id) => assert_eq!(id, "nobody"),
        other => panic!("应当是 NoSuchAgent，实际: {other:?}"),
    }
}

#[test]
fn create_then_run_translates_text_reply() {
    let dir = tempfile::tempdir().unwrap();
    let spec = spec_in(dir.path(), "alice");

    // 剧本：一句话说完（没有工具调用 ⇒ 循环结束）
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![
            ides_core::AssistantReply::text("你好，我是 alice。"),
        ])))
    })
    .expect("建 host");

    let handle = host.create(&spec).expect("create 应当成功");
    assert_eq!(handle, "alice", "handle 应当就是 agent id");

    let mut sink = CollectSink::default();
    let reply = host
        .run(&handle, "你是谁？", &mut sink)
        .expect("run 应当成功");

    // ① 终态走返回值
    assert_eq!(reply.text, "你好，我是 alice。");
    // ② message_id 里含 turn_id（前端拿它做增量渲染锚点）
    assert!(
        reply.message_id.starts_with("alice-"),
        "message_id 应当带 agent 前缀，实际: {}",
        reply.message_id
    );

    // ③ 记忆库真的建起来了（一个 profile 一个库）
    assert!(
        dir.path().join("memory.redb").exists(),
        "create 应当在 home 下建出记忆库"
    );
}

#[test]
fn tool_events_are_translated() {
    let dir = tempfile::tempdir().unwrap();
    let spec = spec_in(dir.path(), "bob");

    // 剧本：先要调工具，再给结论。
    // ⚠️ FakeLlm 只会「返回 tool_calls」，真正执行工具的是 agent 的 ToolSet。
    //    这里没注册任何工具 ⇒ 工具会失败，但 ToolStart/ToolComplete 事件仍会冒出来
    //    （这正是要验的：**翻译层认不认得这两种事件**）。
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![
            ides_core::AssistantReply::calls(
                "",
                vec![ides_core::ToolCall {
                    id: "c1".into(),
                    name: "no_such_tool".into(),
                    arguments: "{\"x\":1}".into(),
                }],
            ),
            ides_core::AssistantReply::text("工具不给力，但我答完了。"),
        ])))
    })
    .expect("建 host");

    let handle = host.create(&spec).expect("create");
    let mut sink = CollectSink::default();
    let reply = host.run(&handle, "调个工具", &mut sink).expect("run");

    assert_eq!(reply.text, "工具不给力，但我答完了。");

    // ⭐ 核心断言：ides 的 ToolStart/ToolComplete 被翻成了 legion 的 ToolCall/ToolResult
    let events = sink.take();
    let has_call = events
        .iter()
        .any(|e| matches!(e, LegionEvent::ToolCall { name, .. } if name == "no_such_tool"));
    let has_result = events
        .iter()
        .any(|e| matches!(e, LegionEvent::ToolResult { name, .. } if name == "no_such_tool"));

    assert!(has_call, "应当翻译出 ToolCall 事件，实际事件: {events:?}");
    assert!(
        has_result,
        "应当翻译出 ToolResult 事件，实际事件: {events:?}"
    );
}

// ============ 真层：要 key ============

/// 真 DeepSeek 端到端 —— 没 key 就跳过（不 fail）。
#[test]
fn real_llm_end_to_end_via_host() {
    // ⚠️ **必须先用 FakeAccount 问一次**，别直接读 env。
    //
    //   `FakeAccount::new()` 才会去加载 `.env`（往进程环境注入）。
    //   如果先 `std::env::var(...)` 判断、后构造 FakeAccount，
    //   判断那一刻 `.env` 还没加载 ⇒ **永远跳过**，dotenv 等于白做。
    //   （2026-10-24 实测踩到：加了 dotenv 之后测试还是跳的。）
    //
    //   ⭐ 而且「能问到凭据吗」比「环境变量在不在」语义更准 ——
    //      它同时覆盖了「没配」和「配了但 base_url 空」两种情况。
    let account = legion_ides::FakeAccount::new();
    if let Err(e) = account.llm_credentials() {
        eprintln!("⏭  跳过：{e}（这条要真 LLM）");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let spec = spec_in(dir.path(), "real");

    let host = IdesAgentHost::new(Arc::new(account)).expect("建 host");
    let handle = host.create(&spec).expect("create");

    let deltas: RefCell<Vec<String>> = RefCell::new(Vec::new());
    struct DeltaGrab<'a>(&'a RefCell<Vec<String>>);
    impl AgentEventSink for DeltaGrab<'_> {
        fn emit(&mut self, event: LegionEvent) {
            if let LegionEvent::Delta { text } = event {
                self.0.borrow_mut().push(text);
            }
        }
    }
    let mut sink = DeltaGrab(&deltas);

    let reply = host
        .run(&handle, "用一句话介绍你自己。", &mut sink)
        .expect("run");

    let chunks = deltas.borrow();
    eprintln!(
        "📊 Delta 分片 {} 段，最终文本 {} 字",
        chunks.len(),
        reply.text.chars().count()
    );

    assert!(!reply.text.trim().is_empty(), "应当有回复文本");
    // ⭐ 流式断言：真 LLM 应当是多段增量，不是一次给完
    assert!(
        chunks.len() > 1,
        "流式应当分多段到达，实际只有 {} 段 —— 可能桥接把增量合并了",
        chunks.len()
    );
}
