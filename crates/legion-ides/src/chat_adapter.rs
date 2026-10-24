//! 把 `ides_core::LlmClient` 适配成 `ides_gnm::Chat`。
//!
//! # 为什么需要这一层
//!
//! 两边各有一套「问一句话、拿一段回话」的接口，但**都不该认识对方**：
//!
//! - `ides-core` 的 `LlmClient::complete(&[Message], &[ToolSpec])` —— 能带工具、返回结构化回复
//! - `ides-gnm` 的 `Chat::chat(system, user)` —— 只要一段纯文本，gnm 用它做记忆提炼
//!
//! ⇒ core 不该知道 gnm 的 `Chat`，gnm 也不该知道 core 的 `Message`。
//! **翻译只发生在 legion 这一层**（AGENTS.md §3「适配器只做翻译，不做决策」）。
//!
//! # 为什么包 `Arc<dyn LlmClient>` 而不是包具体类型
//!
//! 官方范本（`ides-llm-chat/examples/gnm_demo.rs`）包的是具体类型 `ChatClient`。
//! 我们包 trait 对象，换来两件事：
//!
//! 1. **一份实例两处用** —— `Agent::new` 要的正好是 `Arc<dyn LlmClient>`，
//!    同一个 Arc 既给 agent 又给 adapter，不用建两份（同一份数据，两个出口）。
//! 2. **测试不用真 LLM** —— 换成 `FakeLlm` 就能验完整装配链，不联网、不花钱。
//!
//! ⚠️ 这里**不带工具**（`&[]`）：gnm 的提炼是纯文本任务，给它工具没有意义，
//!    多带一层反而可能让模型跑去调工具而忘了提炼。

use std::sync::Arc;

use async_trait::async_trait;
use ides_core::{LlmClient, Message};

/// `ides_gnm::Chat` ← `ides_core::LlmClient` 的翻译层。
pub struct ChatAdapter(pub Arc<dyn LlmClient>);

impl std::fmt::Debug for ChatAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ChatAdapter").finish_non_exhaustive()
    }
}

#[async_trait]
impl ides_core::gnm::Chat for ChatAdapter {
    async fn chat(&self, system: &str, user: &str) -> anyhow::Result<String> {
        let msgs = vec![Message::system(system), Message::user(user)];
        // ⚠️ 工具传空：gnm 提炼是纯文本任务，见模块注释。
        let reply = self.0.complete(&msgs, &[]).await?;
        Ok(reply.content)
    }
}
