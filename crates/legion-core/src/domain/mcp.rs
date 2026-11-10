//! **MCP 领域类型** —— 工作台（真 MCP）那一路的领域形状。
//!
//! ## 为什么它跟 `toolset.rs`（平台工具集）**分开**
//!
//! | | 平台工具集 | 本文件（MCP / 工作台） |
//! |---|---|---|
//! | 谁提供 | **平台自己** | 第三方（真 MCP server） |
//! | 有没有进程 | ❌ 进程内直调 | ✅ **要 spawn 子进程** |
//! | 有没连接 | ❌ 免连接 | ✅ **要连**（stdio / HTTP） |
//! | 准入 | 全体 agent 默认继承 | 走授权表（D14） |
//!
//! ⇒ 两者在 **agent 眼里形状一样**（都是 `ToolDescriptor`），
//! **但机制完全不同** —— 所以类型层面分开，汇合点在 `AgentSpec`（两列并列）。
//!
//! ## ⭐ MCP manager 是什么（2026-10-16 煊的纠正）
//!
//! > 「MCP manager 其实就是一个**启动器**，它启动 MCP server 进子进程，
//! >  然后 **hold 住那个进程**……它唯一干的事情就是**知道有哪些 MCP server 进程
//! >  和它们的连接配置，然后注册给 agent**。」
//!
//! ⚠️ **不是**「Rust 里写个 MCP server 类、内存里直接跑」——
//! 它管的是**进程与连接**，协议是跟**真 server** 说的。
//!
//! ## 位置：为什么在 `legion-core`（不依赖 tauri）
//!
//! 它要 spawn 子进程 —— 那是 `std::process`（**标准库**），不是 Tauri 的能力。
//! ⇒ 平台能力住 core，`cargo test -p legion-core` 仍然能单跑（铁律的验证方式）。

use serde::{Deserialize, Serialize};

use super::agent::ToolDescriptor;

// ============ ① 配置（"有哪些 server"）============

/// 怎么连一个 MCP server。
///
/// ⚠️ **两种传输不是二选一，是各 server 自己选**（v3 架构图定的）：
/// 本地装的多半是 stdio（`npx xxx`），远程的多半是 HTTP。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum McpTransport {
    /// 本地子进程，走 **stdin/stdout**（MCP 的 stdio 传输 = newline-delimited JSON-RPC）
    ///
    /// ⭐ **只有 Rust 能做这种** —— 管道 fd 属于 spawn 它的进程，
    /// webview 是独立进程，**物理上够不到**（2026-10-16 实测）。
    Stdio {
        /// 可执行文件（`npx` / 绝对路径 / PATH 里的名字）
        command: String,
        #[serde(default)]
        args: Vec<String>,
        /// 额外的环境变量（`KEY=VALUE`）
        #[serde(default)]
        env: Vec<(String, String)>,
    },
    /// 远程，走 **Streamable HTTP**
    ///
    /// ⚠️ 响应可能是 **SSE**（`text/event-stream`）**不是纯 JSON** ——
    /// 实测过：不按 SSE 解析会读不到东西。
    Http {
        url: String,
        #[serde(default)]
        headers: Vec<(String, String)>,
    },
    /// **进程内**，走两条 mpsc channel（server 住在 legion 自己进程里）。
    ///
    /// 给**内置工作台**用 —— 不用打 stdio exe 随包分发，也就不必管 exe 路径
    /// 和 debug/release 两套。
    ///
    /// ⚠️ 跟 Stdio / Http 的差别**只有传输**：握手、tools/list、tools/call
    /// 走的都是同一个 [`McpClient`]，一行不改。
    /// 如果发现要为「内置」写第二条调用路径 ⇒ 说明设计错了。
    #[serde(rename = "inprocess")]
    InProcess {
        /// 内置 server 的名字（查 `builtin::transport_for` 这张表）
        builtin: String,
    },
}

/// 一个 MCP server 的**配置**（"它是什么、怎么连"）。
///
/// ⚠️ 这是**配置**（静态），不是**状态**（运行时）—— 状态见 [`McpServerStatus`]。
/// 分开的理由：配置是"人/平台写的"，状态是"跑起来才知道的"。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfig {
    /// 唯一标识（**注册表的键** —— 重名不允许，见 D14 防呆）
    pub id: String,
    /// 显示名
    pub name: String,
    /// 本平台**要不要跑它**（`false` ⇒ 启动时不拉起、agent 也 attach 不了）。
    ///
    /// ## ⚠️ 这是**人的**控制面，不是 agent 的
    ///
    /// 两个维度别混（#314 §11.2）：
    ///
    /// | 层 | 动作 | 回答什么 |
    /// |---|---|---|
    /// | **进程层**（本字段） | enable / disable | 这台机器上**跑不跑**（只有人能改）|
    /// | **上下文层** | attach / detach | **这个 agent** 此刻挂哪几把（agent 自决）|
    ///
    /// ⚠️ **`disable` 必须连带 `detach`** —— 否则 agent 手里留着指向死进程的工具，
    /// 那是「假可用」，比「不可用」危险（它会调、然后炸）。
    ///
    /// ⚠️ **`enable` 不自动 attach** —— 人要的是「这东西可以用」，
    /// 不是「所有 agent 立刻都挂上」。attach 是 agent 的意图，平台不替它做。
    ///
    /// **缺省 `true`**：默认全开，人逐个关（跟 D14 授权表同一个取舍）。
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// 怎么连
    pub transport: McpTransport,
}

/// `enabled` 的缺省值 —— **`true`**。
///
/// ⚠️ 必须是独立函数：`#[serde(default = "...")]` 只认路径。
/// 而且**不能**用 `Default::default()`（那是 `false`）—— 缺省全开，人逐个关。
pub(crate) fn enabled_by_default() -> bool {
    true
}

// ============ ② 运行时状态（"跑起来是什么样"）============

/// 一个 server 的**连接状态**。
#[derive(Debug, Clone, PartialEq)]
pub enum McpServerStatus {
    /// 没起（还没 start，或已经 shutdown）
    Stopped,
    /// 起了、握手完了 —— 下面这些是**从 server 那儿问来的**
    Ready(ServerCapability),
    /// 起不来 / 中途挂了 —— 为什么在这儿（**不猜**，是它给的）
    Failed { why: String },
}

/// 一个**已就绪**的 server 的能力面（`initialize` 之后问出来的）。
///
/// ⚠️ 它用 `ToolDescriptor`（**跟平台工具同一个形状**）——
/// 这正是 D8「**在 agent 眼里形状一样**」的落地：
/// 两列来源不同，但汇进 `AgentSpec` 时是同一个类型。
#[derive(Debug, Clone, PartialEq)]
pub struct ServerCapability {
    /// server 自报的（`initialize` 的 `serverInfo`）—— 用于显示，**不用于决策**
    pub server_name: String,
    pub server_version: String,
    /// 协商到的协议版本
    pub protocol_version: String,
    /// 它有哪些工具
    pub tools: Vec<ToolDescriptor>,
    /// 它提供哪些资源（`ui://` 开头的 = MCP App 的界面）
    pub resources: Vec<ResourceRef>,
}

/// 一条资源的引用（**没读内容**，只列出来）。
///
/// ⚠️ 判据：`resources/list` 给的是「**有哪些**」，`resources/read` 才是内容。
/// 分开是因为**列表要便宜、读要贵**（有的 server 的 UI 是几百 KB HTML）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceRef {
    pub uri: String,
    /// MIME（有 `profile=mcp-app` 后缀的 = MCP App 的 UI）
    pub mime: Option<String>,
    pub name: Option<String>,
}

impl ResourceRef {
    /// 它是不是一份 **MCP App 的界面**（`ui://` 协议）。
    ///
    /// ⭐ **D11 责任②**（"发现 `ui://` 资源"归平台域）的判据就在这一行：
    /// host 要渲染的那份 HTML，就是从这儿认出来的。
    pub fn is_ui(&self) -> bool {
        self.uri.starts_with("ui://")
    }
}

/// **读出来**的一份 UI 资源 —— 就是「host 要交给 iframe 的那份东西」。
///
/// ⚠️ 它**不是进程**（那是 server），是 server 给的**一份 HTML 字符串**
/// —— 被**渲染**出来，不是被**启动**的。
/// （2026-10-16 澄清过这处混淆：`View ≠ Server`。）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiResource {
    pub uri: String,
    pub mime: String,
    /// HTML 原文（实测 CesiumJS Map Server 那份 **268074 字节**）
    pub html: String,
}

// ============ ③ 错误 ============

/// MCP 这一路的错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpError {
    /// 起不来（命令不存在 / 权限 / 端口占用…）
    Spawn(String),
    /// 进程起来了但握不上手（协议不对 / 超时 / 退出了）
    Handshake(String),
    /// 协议层的错（server 回了 `error`）
    Protocol(String),
    /// 传输层的错（写不进去 / 读不出来 / HTTP 状态不对）
    Transport(String),
    /// 没有这个 server（注册表里查不到）
    NoSuchServer(String),
    /// 一个实现细节没接上（**不是用户错误**，是开发期信号）
    Unsupported(String),
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn(w) => write!(f, "起不来：{w}"),
            Self::Handshake(w) => write!(f, "握手失败：{w}"),
            Self::Protocol(w) => write!(f, "协议错：{w}"),
            Self::Transport(w) => write!(f, "传输错：{w}"),
            Self::NoSuchServer(id) => write!(f, "没有这个 server：{id}"),
            Self::Unsupported(w) => write!(f, "没实现：{w}"),
        }
    }
}

impl std::error::Error for McpError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn res(uri: &str) -> ResourceRef {
        ResourceRef {
            uri: uri.into(),
            mime: None,
            name: None,
        }
    }

    /// ⭐ `is_ui()` 是 **D11 责任②的判据** —— 它认错，host 就会把
    /// 一份普通资源当界面渲染（或反过来漏掉真界面）。所以要有测。
    #[test]
    fn ui_resource_detected_by_scheme() {
        assert!(res("ui://cesium-map/mcp-app.html").is_ui());
        assert!(!res("file:///tmp/x.html").is_ui());
        assert!(!res("https://example.com/x.html").is_ui());
        // 前缀必须完整匹配 —— "ui" 开头但没冒号的不是
        assert!(!res("ui-thing").is_ui());
    }

    /// 配置要能过线（IPC / 落盘）—— 形状变了这里会先炸。
    #[test]
    fn config_roundtrips_through_json() {
        let cfg = McpServerConfig {
            enabled: true,
            id: "map".into(),
            name: "地图".into(),
            transport: McpTransport::Stdio {
                command: "npx".into(),
                args: vec!["-y".into(), "some-server".into()],
                env: vec![("TOKEN".into(), "x".into())],
            },
        };
        let s = serde_json::to_string(&cfg).unwrap();
        assert_eq!(serde_json::from_str::<McpServerConfig>(&s).unwrap(), cfg);

        let http = McpServerConfig {
            enabled: true,
            id: "remote".into(),
            name: "远程".into(),
            transport: McpTransport::Http {
                url: "http://localhost:3011/mcp".into(),
                headers: vec![],
            },
        };
        let s = serde_json::to_string(&http).unwrap();
        assert_eq!(serde_json::from_str::<McpServerConfig>(&s).unwrap(), http);
    }
}
