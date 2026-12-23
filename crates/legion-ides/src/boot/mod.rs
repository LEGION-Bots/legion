//! **入口共用的「开机装配」** —— 桌面壳（`src-tauri`）与将来的 CLI 共用这一份（#1738）。
//!
//! # 为什么有这一层
//!
//! 契约层（`legion_core::AgentHost` / [`crate::IdesAgentHost`]）本来就是 tauri-free 的，
//! 但**起一个 agent 之前要的几步**一直和壳长在一起（`src-tauri` 里的私有 fn）——
//! 另一个入口（`legion-cli`，见 #1738）要照抄一遍，抄漏哪一步都是**静默不生效**：
//!
//! | 要做的事 | 以前在哪（壳里） | 现在 |
//! |---|---|---|
//! | 凭据源（dev / release） | `agent_cmds.rs::build_credential_source` | [`credential_source`] |
//! | profile → [`AgentSpec`](legion_core::domain::AgentSpec) | `agent_cmds.rs::spec_for_in` / `with_profile_git_identity` | [`spec_for_in`] / [`with_profile_git_identity`] |
//! | 打开库 + 所有模块的建表/迁移 | `main.rs::init_db` 开头那一段 | [`open_db`] |
//! | provider → 已解析凭据 | `main.rs::resolve_provider_sources` | [`resolve_provider_sources`] |
//! | 起 local_server + LLM router + 后台拉价表 | `main.rs` 的 `setup` 块 | [`start_llm_router`] |
//!
//! ⚠️ 这一层是**搬家**，不是改行为：壳仍走同一条路，只是现在调这里。
//!
//! # 什么**不**在这（仍然留在壳里 —— 要 `AppHandle` / 是界面的事）
//!
//! - **模型清单**的后台拉取 + 平台默认模型刷新（拉完要 `emit` 给前端）
//! - `migrate_missing_models`（给老 `legion.toml` 补 `model`；走壳的 `apply_agent_write`）
//! - `AgentService` 那一整串可选的 `with_*`（挂在 `agent_cmds.rs`，要 `AppHandle` / 通知口）——
//!   CLI 用不着它们：自己 `IdesAgentHost::new(creds)`，要什么 `with_*` 就挂什么
//!   （落聊天记录只差 `with_chat_log(db)`）
//!
//! # ⚠️ 起完 router 还差一步：**装路由表**
//!
//! [`start_llm_router`] **不管**「`legion.toml` 里的 `model` → 路由表」那一步。
//! 不装表的话逻辑名查不到 ⇒ 请求直接回错（`LogicNameNotConfigured`）。
//!
//! 装表在 [`legion_core::local_server::model_routes::reload_from_profiles`]（它自己拿锁）。
//! 壳的启动顺序是「**先迁移 → 再装表**」，所以这两步是分开的两个口，没捆进
//! [`start_llm_router`]。

pub mod credential;
pub mod db;
pub mod llm_router;
pub mod provider_sources;
pub mod spec;

pub use credential::credential_source;
pub use db::open_db;
pub use llm_router::start_llm_router;
pub use provider_sources::resolve_provider_sources;
pub use spec::{spec_for_in, with_profile_git_identity};
