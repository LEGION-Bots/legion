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
/// ⭐ **工具过滤规则**（#314 批 4）—— **纯数据，不含判断**。
///
/// # 两层控制面（别混）
///
/// | 层 | 谁定 | 存在哪 | 回答什么 |
/// |---|---|---|---|
/// | **平台域** | 人 | `McpServerConfig.exclude` | 这些工具**任何 agent 都不许用** |
/// | **agent 域** | agent 自己 | `McpRegistry` 的 attach 规则 | 我**这个 agent** 此刻要哪几把 |
///
/// ## ⚠️ 交集判据（这是本模块最重要的一句话）
///
/// ```text
/// agent 实际可见 = 平台域放行的 ∩ agent 域选的
/// ```
///
/// 平台域排除掉的，agent **不能**通过 attach include 拿回来 ——
/// 否则「能自己提权的开关不算开关」（跟 D14 同一条判据）。
///
/// ## ⚠️ 存的是**规则**不是**快照**
///
/// 每次 turn 按**当前**工具面重新求值。存快照会退化成会过期的缓存 ——
/// **跟懒启动是同一个错误**（再维护一份会过期的状态）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ToolFilter {
    /// 只要这些（**空 = 全量**）。支持 `*` / `?`。
    pub include: Vec<String>,
    /// 排除这些。**永远优先于 include**。
    pub exclude: Vec<String>,
}

impl ToolFilter {
    /// 空规则 —— 什么都不限制（全量放行）。
    pub fn is_empty(&self) -> bool {
        self.include.is_empty() && self.exclude.is_empty()
    }

    /// ⭐ **这个工具名放行吗**。
    ///
    /// 顺序**不能反**：先 include（空则全量）→ 再 exclude。
    /// exclude 永远优先，所以 `include=["issue_*"] exclude=["*_delete"]`
    /// 会把 `issue_delete` 挡掉。
    pub fn allows(&self, tool: &str) -> bool {
        // ① include：空 = 全量（不是「都不许」—— 这是最容易写反的地方）
        let picked = self.include.is_empty() || self.include.iter().any(|p| glob_match(p, tool));
        // ② exclude：永远优先
        picked && !self.exclude.iter().any(|p| glob_match(p, tool))
    }

    /// 从工具列表里挑出放行的（保序）。
    pub fn apply<T: Clone>(&self, tools: &[T], name_of: impl Fn(&T) -> &str) -> Vec<T> {
        if self.is_empty() {
            return tools.to_vec();
        }
        tools
            .iter()
            .filter(|t| self.allows(name_of(t)))
            .cloned()
            .collect()
    }
}

/// ⭐ **极简 glob**：只支持 `*`（任意串）和 `?`（单字符）。
///
/// ## 为什么手写、不引 `glob` crate
///
/// 判据：**引依赖就是引它的抽象与版本节奏**。这里要的语义小到可以一眼看完，
/// 而通用 glob 库带着 `[]`、`**`、路径分隔符一堆我们用不上的规则 ——
/// 那些只会让用户在 toml 里写出「以为能用其实不行」的模式。
///
/// ⚠️ **故意不支持 `[]`**：它在 toml 里是**数组语法**，
/// 用户在字符串里写 `[abc]` 会被 toml 解析器先吃掉，报一个看不懂的错。
/// 不支持反而安全（会被当成普通字符）。
///
/// ⚠️ 用**回溯**而不是正则：模式串都是人手写的短串（< 50 字符），
/// 回溯最坏 O(n*m) 在这里可以忽略，换来零依赖。
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    // star：最近一个 `*` 在 p 里的位置；mark：它当时匹配到 t 的哪里
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            // 单字符对上（`?` 或字面相等）
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            // 记下这个 `*`，先假设它匹配空串
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            // 对不上了 ⇒ 回头让那个 `*` 多吞一个字符
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    // 模式尾部剩下的必须全是 `*`（`a*` 能匹配 `a`）
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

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
    /// ⭐ **平台域工具过滤**（#314 批 4）—— 这些工具**任何 agent 都不许用**。
    ///
    /// ## ⚠️ 这是**硬边界**，不是「省 context」
    ///
    /// 代价必须说清：人在界面上划掉 20 个工具想省 context，
    /// 某个 agent 真要用其中一个，就得回来找人改配置 ——
    /// 因为 agent **不能**通过 attach include 把它拿回来（交集判据）。
    ///
    /// 为什么当硬边界：「安全不让用」和「省 context 用不上」性质完全不同，
    /// 混成一个字段将来必出事（以为是省 context、结果挡了安全工具）。
    /// 第一版选严格那侧 —— 严格那侧错了是麻烦，宽松那侧错了是漏洞。
    #[serde(default)]
    pub tools_filter: ToolFilter,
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
            tools_filter: Default::default(),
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
            tools_filter: Default::default(),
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
