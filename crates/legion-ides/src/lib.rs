//! legion ⇄ ides-core 适配器。
//!
//! # 这一层只做翻译，不做决策
//!
//! 判据（AGENTS.md §3「壳归壳」）：这里每一行都应该是
//! **格式转换 / 生命周期管理**。一旦出现业务 `if`，就越线了。
//! 每个 `if` 都要问一句：「这是格式问题，还是业务问题？」
//!
//! # 依赖方向（不能反）
//!
//! ```text
//! legion-core  ←  legion-ides  →  ides-core
//! （我们的 trait）   （只有这里同时认识两边）
//! ```
//!
//! ⚠️ **不让 `ides-core` 实现我们的 trait** —— 那会反过来依赖 legion-core。
//! 我们写代理包住它：`impl AgentHost`，内部持有 `ides_core::Agent`。
//!
//! # 契约由本 crate 的集成测试钉住
//!
//! 详见 `tests/`（探针从 `/tmp/legion-multiagent-probe` 搬来，2026-10-24）。

pub mod account;
pub mod account_tool;
pub mod assembly;
pub mod audit_tool;
pub mod chat_adapter;
pub mod chat_log_hook;
pub mod fs_tools;
pub mod host;
pub mod scope;
pub mod sensing_hook;
pub mod show_tool;
pub mod tool_audit;
pub mod tools;
pub mod workbench_tool;

pub use account::FakeAccount;
pub use assembly::{
    assemble_agent, assemble_streaming, memory_db_path, open_memory, open_memory_in_ram,
    spawn_runtime, Assembled, ChatLogTarget, LlmRole,
};
pub use chat_adapter::ChatAdapter;
pub use host::{system_prompt_for, system_prompt_for_test, IdesAgentHost};
pub use tools::{legion_toolset, LegionThemeTool, ThemeMode};
