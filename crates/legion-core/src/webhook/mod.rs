//! ⭐ **webhook 接收**（#1534）—— 外部系统（Gitea / CI）POST 进来，转成传呼落进 inbox。
//!
//! ## 它在整条链上的位置
//!
//! ```text
//! Gitea 系统钩子 / Actions 最后一步 curl
//!        │  POST http://<LAN IP>:<port>/api/webhook   Authorization: Bearer <token>
//!        ▼
//! webhook::server   （本模块 —— 独立 listener，绑**指定的一张网卡**）
//!        │  解析 → 静音名单 → 触发者自跳过
//!        ▼
//! 调用方给的 Deliverer（壳里实现：legion_mail::post::post）
//!        │
//!        ▼
//! 邮局 → 泵 → 收件 agent 的 inbox
//! ```
//!
//! ## ⚠️ 为什么是**独立 listener**，不是塞进 `local_server`
//!
//! `local_server` 是 viewer / LLM router 那套：它**故意只绑 `127.0.0.1`**，
//! Host 校验也只认 loopback（`local_server::auth::host_ok`）。
//! webhook 的发送方（Gitea、CI runner）在**别的机器**上 ⇒ 那条口子进不来。
//!
//! 那能不能把 local_server 改成绑 `0.0.0.0`？**不能** —— 那等于把
//! viewer 的 token 面摊到所有网卡上。所以这里另起一个口：
//!
//! | | local_server | webhook |
//! |---|---|---|
//! | 绑哪 | `127.0.0.1:随机` | **用户在设置里填的那张网卡 + 端口**（不默认 `0.0.0.0`） |
//! | 谁在调 | 本机浏览器 / 本机 agent | 局域网里的 Gitea / runner |
//! | token | 每次启动随机（16 hex） | **长期**（32 hex = 128 bit），设置里能轮换 |
//! | 能干什么 | 看文档、调 LLM router | 往 `*@legion.local` 塞一封信（能叫醒人、能烧 token） |
//!
//! ⇒ token 规格不同不是拍脑袋：webhook 的 token 要长期写在 Gitea 配置里，
//! 而且它背后的能力更重（写 inbox = 喂话）。所以 128 bit、可轮换、**不与
//! local_server 的 token 互认**。
//!
//! ## 分层
//!
//! ```text
//! config.rs   —— `~/.legion/webhook.json`（enabled / bind / port / token / muted）
//! message.rs  —— 纯函数：HTTP 请求（query + headers + body）→ [`message::Inbound`]
//! server.rs   —— tiny_http listener：鉴权 → 解析 → 过滤 → 交给 Deliverer
//! ```
//!
//! ⚠️ **core 不认识 legion-mail**（依赖方向是 mail → core）⇒ 这里不直接
//! `post()` 落信。落信那一步由调用方以 [`server::Deliverer`]（一个闭包）传进来。
//! 壳那边（`src-tauri/src/webhook_cmds.rs`）把它接到 `legion_mail::post::post`。

pub mod config;
pub mod message;
pub mod server;
pub mod spool;

pub use config::{new_token, WebhookConfig, DEFAULT_BIND, DEFAULT_PORT, FILE_NAME, TOKEN_HEX_LEN};
pub use message::{Inbound, MAX_BODY_BYTES};
pub use server::{Deliverer, RecResult, WebhookServer, PATH};
