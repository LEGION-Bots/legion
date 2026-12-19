//! **MCP 客户端**（工作台那一路）—— 连真 server、调它的工具、读它的界面。
//!
//! ## 为什么这一整块在 Rust（**实测定的**，不是偏好）
//!
//! | 它要干的事 | 前端（webview）能做到吗 |
//! |---|---|
//! | **spawn 子进程** | ❌ 没有这个能力（也没装 shell 插件） |
//! | **拿子进程的 fd 走 stdio** | ❌ **物理不可能** —— 那是**跨进程**的句柄 |
//! | **收进程**（kill / wait） | ❌ 同上 |
//! | 连 HTTP server | ✅（跨源实测过） |
//!
//! ⇒ **Rust 是超集**。放前端 = 丢掉所有 **stdio 型 server**，
//! 而本地装 MCP 的主流形态恰恰就是 stdio（`npx xxx`）。
//!
//! ## 分层（三层，各自可测）
//!
//! | 文件 | 管什么 | 怎么测 |
//! |---|---|---|
//! | [`transport`] | 「发一条 JSON、收一条」（stdio / HTTP 的差别） | 单测：SSE 解析 |
//! | [`client`] | 「说什么」（initialize / tools / resources） | 单测：**假传输**按脚本回话 |
//! | [`manager`] | 「有哪些 server、谁在跑」（启动器 + 注册表） | 单测：注册表逻辑 |
//!
//! ⭐ **真进程验证走 `examples/`**（`mcp_stdio_probe` / `mcp_http_probe`）——
//! 单测不该依赖 `npx` 和网络（那会让 `cargo test -p legion-core` 变慢变脆）。

pub mod client;
/// ⭐ **hub 缓存**（`~/.legion/mcp/hub-cache/<source-id>.json`）—— issue #355 / P2。
///
/// 只存**公开元信息**（归一化后的 `HubEntry[]`），结构上装不下凭据。
/// ⚠️ 文件不存在 ⇒ `Ok(None)`，**不是空数组** —— 「没拉过」和「拉到空的」是两件事。
pub mod hub_cache;
/// 测试夹具：只有 `#[cfg(test)]` 的单元测试看得见（不是生产传输）。
#[cfg(test)]
pub(crate) mod inprocess;
/// ⭐ **装一个 server**（写盘 + 注册 + 握手）—— issue #798。
///
/// 这段逻辑原来只在 `legion-ides` 的 agent 工具里，**人没有入口**。
/// 搬到 core 是因为两个调用方（tool / IPC）必须走同一段：抄一遍一定会分叉。
pub mod install;
pub mod loader;
pub mod manager;
/// ⭐ **OAuth**（#1058）—— 发现链 / 动态注册 / PKCE / 授权 URL。
///
/// 见模块顶部那张「做 / 不做」表：这里**不**起监听、**不**收回调、**不**存 token。
pub mod oauth;
pub mod state;
pub mod transport;

pub use client::McpClient;
pub use hub_cache::HubCache;
pub use loader::{config_path, LoadFailure, LoadReport, LoadWarning};
pub use manager::{spawn_start_all, start_all, McpManager, StartReport};
pub use state::McpState;
pub use transport::Transport;
