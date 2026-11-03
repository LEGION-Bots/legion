//! 感知层的**端到端**测试：真 agent → 真装配链 → 真 hook → 真 system prompt。
//!
//! # 这个测试守什么
//!
//! `assembly.rs` 里的哨兵只证明「hook **装上了**」（`hooks().names()` 里有 sensing）。
//!
//! ⚠️ **「装上了」不等于「真的会跑」。** 这正是这个项目反复踩的形态：
//! 日志一路 ✓ 但下游从没被调用；`sendToolResult` 发出去了但 View 静默丢弃。
//!
//! ⇒ 这条测试让 agent **真跑一轮**，然后从 LLM 收到的 messages 里
//! **捞出 system prompt 的内容**，断言 `<perception>` 真的在里面。
//!
//! 判据放在**下游消费处**（模型收到的 prompt），不是发送处（hook 的 apply 被调了）。

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ides_core::{AssistantReply, FakeLlm, Input, LlmClient, Message, ToolSpec};
use legion_ides::{assemble_agent_with_refresh, memory_db_path, open_memory};

/// ⭐ 会**记住自己收到了什么**的假 LLM。
///
/// ⚠️ `ides_core::FakeLlm` 只记 `messages.len()`（看上下文长没长），
/// **不记内容** ⇒ 用它验不了「system prompt 里有什么」。所以这里自己写一个。
struct CapturingLlm {
    /// 每次 `complete` 收到的 `messages[0].content`（= 渲染后的 system prompt）
    seen_system: Mutex<Vec<String>>,
    /// 剧本（用完就报错，防止测试悄悄跑空）
    script: Mutex<Vec<AssistantReply>>,
}

impl CapturingLlm {
    fn new(script: Vec<AssistantReply>) -> Self {
        Self {
            seen_system: Mutex::new(Vec::new()),
            script: Mutex::new(script),
        }
    }

    fn system_prompts(&self) -> Vec<String> {
        self.seen_system.lock().unwrap().clone()
    }
}

#[async_trait]
impl LlmClient for CapturingLlm {
    async fn complete(
        &self,
        messages: &[Message],
        _tools: &[ToolSpec],
    ) -> anyhow::Result<AssistantReply> {
        if let Some(sys) = messages.first() {
            self.seen_system.lock().unwrap().push(sys.content.clone());
        }
        self.script
            .lock()
            .unwrap()
            .pop()
            .ok_or_else(|| anyhow::anyhow!("剧本用完 —— 测试里漏写了预期回复"))
    }
}

async fn wait_until<F: Fn() -> bool>(f: F, what: &str) {
    for _ in 0..240 {
        if f() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("等了 6 秒仍未成立：{what}");
}

/// ⭐⭐ agent 真跑一轮之后，**模型收到的 system prompt 里有 `<perception>`**。
#[tokio::test]
async fn perception_actually_reaches_the_model() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();

    // agent 用能捕获的，memory 用普通 FakeLlm（它的调用混进来会污染断言）
    let llm = Arc::new(CapturingLlm::new(vec![AssistantReply::text("好")]));
    let memory = open_memory(memory_db_path(dir.path()), Arc::new(FakeLlm::new(vec![]))).unwrap();

    let assembled = assemble_agent_with_refresh(
        llm.clone(),
        "你是一个简洁的助手。",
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
    rt.submit(Input::user("现在几点了？"));

    wait_until(
        || !llm.system_prompts().is_empty(),
        "agent 发出第一次 LLM 请求",
    )
    .await;
    rt.shutdown().await;

    let sys = &llm.system_prompts()[0];
    eprintln!("=== 模型实际收到的 system prompt ===\n{sys}\n===");

    // ① 原来的人格提示还在（hook 不能把它覆盖掉）
    assert!(
        sys.contains("你是一个简洁的助手。"),
        "感知注入把原来的 system prompt 弄丢了：\n{sys}"
    );

    // ② ⭐ 感知块真的到了模型那儿（不是只在 ctx 里）
    assert!(sys.contains("<perception>"), "模型没收到感知块：\n{sys}");
    assert!(sys.contains("</perception>"), "感知块没闭合：\n{sys}");

    // ③ 至少有一条真实事实（不是空壳）
    assert!(
        sys.contains("platform:") || sys.contains("now_utc:"),
        "感知块是空的：\n{sys}"
    );

    // ④ ⚠️ 默认清单里**不该**有 session_focus（那一版还没接状态源）
    assert!(
        !sys.contains("session_focus"),
        "默认清单不该包含 session-focus（它需要 IPC 写状态源）：\n{sys}"
    );
}

/// ⚠️ 反面对照：**没装感知 hook 的 agent，system prompt 里不该有 perception**。
///
/// 没有这一条，「有 perception」可能只是别的东西凑巧带的。
#[tokio::test]
async fn without_sensing_hook_there_is_no_perception_block() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();

    let llm = Arc::new(CapturingLlm::new(vec![AssistantReply::text("好")]));
    // ⚠️ 用 `Agent::new` 直接建（绕过 assemble_*，所以没有感知 hook）
    //    这条对照组**故意**不建 memory
    let agent = ides_core::Agent::new(llm.clone(), "你是一个简洁的助手。");
    let rt = ides_core::AgentRuntime::spawn(Arc::new(agent));
    rt.submit(Input::user("现在几点了？"));

    wait_until(
        || !llm.system_prompts().is_empty(),
        "agent 发出第一次 LLM 请求",
    )
    .await;
    rt.shutdown().await;

    let sys = &llm.system_prompts()[0];
    assert!(
        !sys.contains("<perception>"),
        "对照组不该有感知块（说明那条断言是假绿）：\n{sys}"
    );
}
