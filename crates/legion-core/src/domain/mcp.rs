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

    /// ⭐ **归属层**（#444）—— 这个 server 是谁的。
    ///
    /// ## ⚠️ 跟 `enabled` / `by_agent` 是**三条不同的轴**，别合并
    ///
    /// | 轴 | 字段 | 回答什么 | 谁改 |
    /// |---|---|---|---|
    /// | 进程层 | `enabled` | 这台机器**跑不跑** | **人** |
    /// | 上下文层 | `McpRegistry.by_agent` | **谁此刻挂着** | agent |
    /// | **归属层**（本字段） | `owner` | **谁装的** | **scope 自动** |
    ///
    /// 混轴的后果很具体：`legion_mcp list` 里一个 `attached_to_me` 布尔
    /// 同时想回答「我挂了吗」和「我该不该碰它」——
    /// 于是「公共的、我没挂」和「别人私有的、我不该碰」看起来一模一样。
    ///
    /// ## ⚠️ `None` = **公共**（客厅），不是「没设置」
    ///
    /// ```toml
    /// owner = "t1"     # t1 的私人房间
    /// # 字段省略     = 公共，任何 agent 都能 attach
    /// ```
    ///
    /// 为什么用 `Option<String>` 而不用 `Owner` 枚举：
    /// **toml 里要能省略**（写 `owner = { Agent = "t1" }` 没人受得了），
    /// 而省略必须有缺省语义 —— `None` 就是那个缺省。
    ///
    /// ## ⚠️ **不能由 agent 从 tool 参数填**
    ///
    /// 带 `to=` 参数的原语是**假原语** —— t1 写 `to=t2` 就当场失效。
    /// 它必须来自 `LegionScope`（构造时绑定，agent 不能自称，跟 uid 同构）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,

    /// ⭐ **安装时从 registry 写进 toml 的图标**（兜底用）。
    ///
    /// 运行时**优先**用 server 握手自报的 `ServerCapability.icons`；这个只在
    /// server 没给图标时兜底（例如没有 icons 的官方示例 / 离线也能显示）。
    /// 类型是 [`Icon`] ⇒ 能进这个字段的地址一定已经过了安全闸。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,

    /// ⭐ **这个 server 要不要注入 dgc 登录凭据**（#1657）。
    ///
    /// 只有 `true` 时 transport 才去全局 BearerSource 槽里现取票、注进
    /// `X-DGC-Credential` 头。**默认 `false`** —— 第三方 http MCP 绝不因为
    /// 用户装了 dgc 槽就把登录凭据发出去（leevirs 25590 ②）。
    ///
    /// toml 里写 `dgc_credential = true`（snake_case）；本结构带
    /// `rename_all = "camelCase"`，所以 IPC / JSON 侧自动是 `dgcCredential`。
    /// 这是跨版本契约（≤0.9.0 读到这个键会加载失败），发版顺序见 issue。
    #[serde(default)]
    pub dgc_credential: bool,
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
///
/// ## ⚠️ 为什么 `Ready` 带着一个大结构体、而**不 ** Box 掉
///
/// 2026-11-10（#315 补 `title` / `instructions`）把 `ServerCapability` 推过
/// 272 字节，clippy 报 `large_enum_variant`（Ready 比 Failed 大 11 倍）。
///
/// **看过之后决定不 Box**，因为这条警告想防的「复制开销」在这里不存在：
///
/// | 访问路径 | 返回什么 |
/// |---|---|
/// | `McpManager::list()` | `Vec<(&str, &McpServerConfig, &McpServerStatus)>` |
/// | `McpManager::status(id)` | `Option<&McpServerStatus>` |
/// | `McpManager::capability(id)` | `Option<&ServerCapability>` |
///
/// ⇒ **全部是引用**，构造时是 move。`grep` 过全仓，没有任何一处把
/// `McpServerStatus` / `ServerCapability` clone 出来。
///
/// ⇒ 也就是说：用箱子把 272 字节搬到堆上，换来的收益是 0，代价是
/// 全仓 22 处使用点加 `Box::new` / deref。**这是不必要的复杂度。**
///
/// ⚠️ 什么时候该回头把它改成 `Ready(Box<ServerCapability>)`：
/// **一旦有人开始 `clone()` 这个 enum**（比如缓存多份状态快照）。
/// 那时箱子就是真的省内存了，而不是白增一层间接。
/// 「这个 server 要你先登录」—— 从 401 + `WWW-Authenticate` 挑战头里
/// 拿到的**结构化事实**（RFC 9728）。
///
/// # 为什么需要这个类型（2026-11-29 真机撞的）
///
/// 「要登录」在 [`McpError`] 里早就是类型了（[`McpError::NeedsAuth`]），但
/// **它到不了注册表**：`adopt` 收到 `Err(NeedsAuth)` 之后写的是
/// `Failed { why: e.to_string() }` —— 一句人话字符串。类型在建模层就丢了。
///
/// 后果在 Sentry 上现场可见：
///
/// | 读者 | 读到什么 | 结论 |
/// |---|---|---|
/// | `legion-mcp list` | `capability: null` | 不像「要登录」，像「不知道」 |
/// | 界面 [`canConnect`] | `needsAuth == false` | **不画「连接」按钮** |
/// | `begin` 命令 | `login_entry_of(Failed) == None` | 就算点了也报错 |
///
/// 而 Sentry 的 401 落在 **`initialize`**，不是 `tools/list` —— 走的是
/// `adopt` 的 `Err` 分支，永远到不了 `Ready(cap)` 里那条 `CapabilityProbe`。
/// 也就是说：整条授权链对**这一类 server** 是死的，而判据全打在假 AS 上没照到。
///
/// ⇒ 把类型留在 `Failed` 里，别压成字符串。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthChallenge {
    /// 登录入口（RFC 9728 受保护资源元数据地址）—— 挑战头里的原值。
    ///
    /// ⚠️ **不拼不猜**：拿 `mcp.url` 或 origin 拼一个出来会被对方的
    /// audience restriction 拒（#1220 修的就是这个）。
    pub resource_metadata: String,
}

impl AuthChallenge {
    /// 从一个错误里抽 —— **只有 [`McpError::NeedsAuth`] 才有**。
    ///
    /// """唯一构造入口"""：调用方拿不到别的形状，所以「Failed 里塞了个
    /// 假的挑战」在类型上表达不出来。
    pub fn from_error(e: &McpError) -> Option<Self> {
        match e {
            McpError::NeedsAuth {
                resource_metadata, ..
            } => Some(Self {
                resource_metadata: resource_metadata.clone(),
            }),
            _ => None,
        }
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum McpServerStatus {
    /// 没起（还没 start，或已经 shutdown）
    Stopped,
    /// 起了、握手完了 —— 下面这些是**从 server 那儿问来的**
    Ready(ServerCapability),
    /// 起不来 / 中途挂了 —— 为什么在这儿（**不猜**，是它给的）
    Failed {
        /// 给人看的完整原因（`Display` 那段人话）
        why: String,
        /// ⭐ 失败的**结构化那一半**：它是不是「要登录」、入口在哪。
        ///
        /// ⚠️ 只留 `why` 的话，「要登录」在建模层就丢了 —— 见
        /// [`AuthChallenge`] 的文档。用 `Option` 而不是给它一个「空挑战」
        /// 哨兵值：「不是登录问题」和「是登录问题但入口是空的」是两个事实，
        /// 后者不该存在（`NeedsAuth` 必带入口），所以只留前者。
        auth: Option<AuthChallenge>,
    },
}

impl McpServerStatus {
    /// 这个状态是不是「要登录」—— 有它就是，没它就是 `None`。
    ///
    /// ⚠️ 只回答 `Failed` 这一支。`Ready(cap)` 的「要登录」在
    /// [`ServerCapability::probe`] 里（那条是 `tools/list` 401）。两个位置
    /// 是**两个不同的观测点**，不是同一件事的两种写法：
    ///
    /// | 401 出现在 | 状态 | 为什么 |
    /// |---|---|---|
    /// | `initialize` | `Failed { auth: Some(_) }` | 握手就没过，没有 capability 可言 |
    /// | `tools/list` | `Ready(cap)` + `probe: Unavailable{NeedsAuth}` | 握手过了，工具面没拿到 |
    pub fn auth_challenge(&self) -> Option<&AuthChallenge> {
        match self {
            Self::Failed { auth, .. } => auth.as_ref(),
            _ => None,
        }
    }
}

/// 一个**已就绪**的 server 的能力面（`initialize` 之后问出来的）。
///
/// ⚠️ 它用 `ToolDescriptor`（**跟平台工具同一个形状**）——
/// 这正是 D8「**在 agent 眼里形状一样**」的落地：
/// 两列来源不同，但汇进 `AgentSpec` 时是同一个类型。
/// ⭐ **MCP 的 `Icon`**（2025-11-25 新增）—— **只装已经过安全校验的**。
///
/// # ⚠️ 为什么字段是私有的
///
/// `src` 是 **server 自报的 URI**。按 AGENTS.md §5.3，外来内容是**不可信输入**，
/// 而 icon URL 会一路走到渲染路径。规范要求只接受 `https:` / `data:`，
/// **必须拒绝 `javascript:` / `file:` / `ftp:` / `ws:` 等**，且不得带凭证。
///
/// 如果 `src` 是 `pub String`，任何地方都能 `Icon { src: "javascript:..." }` ——
/// 校验就退化成「调用方记得校验」，而那正是会漏的东西。
///
/// ⇒ **私有字段 + 唯一构造入口 [`Icon::parse`]**：
/// **非法的 Icon 在类型上就不存在**。这不是「解析时挡一下」，是让错误状态不可表达。
///
/// ⚠️ 代价：不能 `derive(Deserialize)` 自动反序列化。但那本来就是我们要的 ——
/// 从 wire 上来的一切必须**过一道闸**，不能让 serde 直接造出实例。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Icon {
    src: String,
    mime_type: Option<String>,
    sizes: Vec<String>,
    theme: Option<String>,
}

impl Icon {
    /// ⭐ **从单个 URL 构造**（安装请求 / toml `icon` 字段）—— 与 [`Self::parse`]
    /// 共用同一道 [`Self::is_safe_uri`] 闸。不合法返回 `None`（丢弃图标，不拖垮 server）。
    pub fn parse_src(src: &str) -> Option<Self> {
        let src = src.trim();
        if !Self::is_safe_uri(src) {
            return None;
        }
        Some(Self {
            src: src.to_string(),
            mime_type: None,
            sizes: Vec::new(),
            theme: None,
        })
    }

    /// ⭐ **唯一 JSON 构造入口**：从一个不可信的 JSON 值里读出一个 `Icon`。
    ///
    /// 返回 `None` = **这个 icon 不要了**（而不是「给个默认值」）：
    /// 一个坏 icon 不该让整个 server 连不上，也不该被兜底成一个假图标。
    pub fn parse(v: &serde_json::Value) -> Option<Self> {
        let src = v.get("src")?.as_str()?;
        let mut icon = Self::parse_src(src)?;
        icon.mime_type = v
            .get("mimeType")
            .and_then(|x| x.as_str())
            .map(str::to_string);
        icon.sizes = v
            .get("sizes")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        icon.theme = v.get("theme").and_then(|x| x.as_str()).map(str::to_string);
        Some(icon)
    }

    /// 从一段 JSON 数组里读出全部**合法**的 icon（坏的那些静默丢掉，但有计数）。
    ///
    /// 返回 `(icons, dropped)` —— `dropped` 是给日志用的：
    /// 「被扔掉了几个」本身是**安全信号**，不该静默。
    pub fn parse_all(v: Option<&serde_json::Value>) -> (Vec<Self>, usize) {
        let Some(arr) = v.and_then(|x| x.as_array()) else {
            return (Vec::new(), 0);
        };
        let mut kept = Vec::new();
        let mut dropped = 0usize;
        for item in arr {
            match Self::parse(item) {
                Some(icon) => kept.push(icon),
                None => dropped += 1,
            }
        }
        (kept, dropped)
    }

    /// ⭐ **URI 安全闸**（唯一判据，别在别处再写一份）。
    ///
    /// 只放行两种 scheme：
    ///
    /// | scheme | 为什么放行 |
    /// |---|---|
    /// | `https:` | 远程图标，有传输层保护 |
    /// | `data:` | 内联，不发起网络请求 |
    ///
    /// **拒绝**：`javascript:`（脚本注入）、`file:`（读本地文件）、
    /// `ftp:` / `ws:` / `wss:`（其他协议）、以及任何**带凭证**的 URL
    /// （`https://user:pass@host/` —— 那是把密钥塞进图标 URL）。
    ///
    /// ⚠️ 大小写不敏感：`JaVaScRiPt:` 必须同样被挡。
    /// ⚠️ 必须在**解析层**挡，不能等渲染时过滤 —— 恶意 URL 一次都不该进内存。
    fn is_safe_uri(src: &str) -> bool {
        let lower = src.trim().to_ascii_lowercase();
        // ⚠️ data: 只放行图片 MIME —— `data:text/html` 进渲染路径就是个洞
        if let Some(rest) = lower.strip_prefix("data:") {
            return rest.starts_with("image/");
        }
        if let Some(rest) = lower.strip_prefix("https://") {
            // 拒绝带凭证的 URL：第一个 `/` 之前出现 `@` ⇒ 有 userinfo
            let authority = rest.split('/').next().unwrap_or("");
            return !authority.is_empty() && !authority.contains('@');
        }
        false
    }

    /// 图标地址（**已经过 [`Self::is_safe_uri`] 校验**）。
    pub fn src(&self) -> &str {
        &self.src
    }

    pub fn mime_type(&self) -> Option<&str> {
        self.mime_type.as_deref()
    }

    pub fn sizes(&self) -> &[String] {
        &self.sizes
    }

    pub fn theme(&self) -> Option<&str> {
        self.theme.as_deref()
    }
}
/// ⚠️ **`Serialize` 可以 derive**：能构造出来的 `Icon` 一定已经过闸，
/// 序列化它只是在输出合法数据。
///
/// ⚠️⚠️ **`Deserialize` 必须手写** —— 那是**另一个不可信入口**。
/// 如果 derive 了它，`serde_json::from_value` 就能绕开 [`Icon::parse`]
/// 直接造出 `src: "javascript:..."` 的实例 ⇒ 安全闸形同虚设。
///
/// ⇒ 手写的 `Deserialize` 内部**复用同一个** [`Icon::is_safe_uri`]，
/// 不管数据从 wire 来、从 JSON 文件来、还是从 IPC 来，**都得过这道闸**。
impl<'de> serde::Deserialize<'de> for Icon {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let v = serde_json::Value::deserialize(deserializer)?;
        Icon::parse(&v).ok_or_else(|| {
            serde::de::Error::custom(
                "icon 的 src 不安全（只接受 https: / data:image/，且不带凭证）",
            )
        })
    }
}

/// ⚠️ **列表版反序列化：坏的那些丢掉，不影响整条工具 / 资源**。
///
/// 跟 [`Icon::parse_all`] 语义一致：一个坏 icon 不该让整个 server 连不上
/// （同样也不该被兜底成一个假图标）。
pub(crate) fn deserialize_icons<'de, D>(deserializer: D) -> Result<Vec<Icon>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(Icon::parse_all(raw.as_ref()).0)
}

/// **一条工具的成本**（#341）—— 拆开算，不汇总成一个数。
///
/// ## 为什么必须拆开（这不是「多给几个字段」）
///
/// 实测（2026-11-10，见 #340）：
///
/// | server | description | inputSchema |
/// |---|---|---|
/// | tushare（269 工具） | 8% | **85%** |
/// | gitea（10 工具） | 9% | 71% |
///
/// **只报一个总数，人就不知道钱花在哪，也就没法决定砍什么。**
/// 而且真要去优化时，方向完全不同：description 短了不影响能力，schema 短了可能就传错参数。
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCost {
    pub name: String,
    /// `name` 本身的 token 估算。
    ///
    /// ⚠️ 别觉得这个可以省：tushare 269 个工具名 = 2,875 字符 ≈ **958 tokens**，
    /// 还没算任何说明。只算 description + schema 会漏掉这块。
    pub name_tokens_est: usize,
    pub description_tokens_est: usize,
    /// ⭐ **通常是大头**（tushare 占 85%）
    pub schema_tokens_est: usize,
    /// 原始字符数（UI 显示用：「多少字」比「多少 token」直观）
    pub description_chars: usize,
    pub schema_chars: usize,
}

/// **一个 server 的全部工具成本**（#341）。
///
/// ⚠️ **跟着 capability 走**：工具面变了 ⇒ capability 重建 ⇒ 成本重算。
/// 放 `ServerCapability` 里，结构上就不会出现「成本是旧的、工具是新的」。
///
/// 顺带一个自动的好处：`restart`（#314 批 2 保活）会重建 capability ⇒ 成本自动重算。
///
/// ## ⚠️ 口径：算的是「**我们传给模型的形状**」，不是 server 原始响应
///
/// 这两者不一样，实测差 12%（gitea 10 工具）：
///
/// | 口径 | token |
/// |---|---|
/// | server 原始 `tools[]`（含 `annotations` 等） | 1,666 |
/// | **只留 `name`/`description`/`inputSchema`**（我们真传的） | 1,466 |
///
/// 我们**不透传** server 原始 JSON：`ToolDescriptor` 是两条来源（平台 / 工作台）
/// 汇进 `AgentSpec` 时的**统一形状**（D8）。所以「成本」该按那个形状算 ——
/// 不然会把人吓一跳，而且吓的那部分是根本不进 context 的。
///
/// ⚠️ 判据：**算的是真的会进 context 的那些 token**，不是抓包看到的字节。
///
/// ## ⚠️ 全是**估算**
///
/// 用 `cl100k_base`（不是目标模型的 tokenizer），字段名带 `_est`、
/// 文档里明写，是为了不让人以为是精确值 —— 跟「假绿灯比红灯危险」是同一条判据。
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCost {
    /// 所有工具合起来的估算 token（name + description + schema）
    pub tools_tokens_est: usize,
    /// 每个工具的细分（给 UI 排序 / 看谁最贵）
    pub per_tool: Vec<ToolCost>,
}

impl McpCost {
    /// ⭐ **从工具列表算出成本**（纯函数，可秒级单测，不用起真 server）。
    ///
    /// ## 估法
    ///
    /// **真 BPE tokenizer（`cl100k_base`）**，见 [`estimate_tokens`]。
    /// 总数按**完整 wire payload** 序列化后算（含 JSON 结构开销），
    /// 不拿三块相加 —— 那样会系统性低估 17%。
    ///
    /// ⚠️ **这里曾经写的是「启发式，没有 tokenizer」** —— 那是 2026-11-10 换
    /// tokenizer **之前**的话，一直没跟着改。后果不是好看不好看：
    /// 下一个读到这里的人会以为这把尺子不准，于是要么不信这些数、
    /// 要么自己另写一把 —— 两把尺子就叫两个数不可比（#718 的验收第 1 条
    /// 就是「用同一把尺子复跑」）。
    ///
    /// ⚠️ **仍然叫 `_est`**：`cl100k_base` 不等于你 agent 实际用的那个模型的
    /// tokenizer，它是个**一致的参考基准**，不是账单。
    ///
    /// ## 什么时候调
    ///
    /// **`connect()` 拿到 tools 之后调一次**，不要每 turn 算：
    /// 成本是 server 的静态属性，工具面不变成本就不变。
    pub fn probe(tools: &[ToolDescriptor]) -> Self {
        // ⚠️ 空列表直接给 0，不去算 `"[]"` 的 token。
        //
        // 严格说 `[]` 序列化后在 context 里占 1 token，但那点量没有意义，
        // 而「没有工具 = 零成本」是**语义上正确且不会被误读**的答案。
        // （反例：如果这里算 1，UI 上会显示「这个 server 花 1 token」——
        //   比显示 0 更容易让人困惑。）
        if tools.is_empty() {
            return Self::default();
        }

        let per_tool: Vec<ToolCost> = tools
            .iter()
            .map(|t| {
                let desc = t.description.as_deref().unwrap_or("");
                // schema 按「序列化后的大小」算 —— 那才是真的进了 context 的量
                let schema = t
                    .input_schema
                    .as_ref()
                    .map(|s| serde_json::to_string(s).unwrap_or_default())
                    .unwrap_or_default();
                ToolCost {
                    name: t.name.clone(),
                    name_tokens_est: estimate_tokens(&t.name),
                    description_tokens_est: estimate_tokens(desc),
                    schema_tokens_est: estimate_tokens(&schema),
                    description_chars: desc.chars().count(),
                    schema_chars: schema.chars().count(),
                }
            })
            .collect();

        // ⚠️⚠️ **总数不能是「三块相加」** —— 那样会系统性低估。
        //
        // 实测（gitea 10 工具）：三块相加 = 1,381，而**真实进 context 的完整
        // payload 是 1,666** —— 差 17%，差在 JSON 结构上：
        //
        //     [{"name":"x","description":"…","inputSchema":{…}},…]
        //      ↑ 键名重复出现、花括号、引号、逗号，全都要 token
        //
        // 17% 在「装不装」上不影响决策，但**低估是最危险的方向** ——
        // 既然已经上了真 tokenizer，就不该留一个系统性偏低。
        //
        // ⇒ 总数按**完整 payload 序列化后**算，跟实际进 context 的形状一致。
        let payload = Self::payload_of(tools);
        let tools_tokens_est = estimate_tokens(&payload);

        Self {
            tools_tokens_est,
            per_tool,
        }
    }

    /// 按 **wire 形状**把工具列表序列化（`name` / `description` / `inputSchema`）。
    ///
    /// ⚠️ 不用 `ToolDescriptor` 直接序列化：它带 `ui_resource` / `visibility` /
    /// `entrypoints` / `icons` 这些**不进 tools 数组**的字段，算进去会高估。
    fn payload_of(tools: &[ToolDescriptor]) -> String {
        let wire: Vec<serde_json::Value> = tools
            .iter()
            .map(|t| {
                let mut o = serde_json::Map::new();
                o.insert("name".into(), serde_json::Value::String(t.name.clone()));
                if let Some(d) = &t.description {
                    o.insert("description".into(), serde_json::Value::String(d.clone()));
                }
                if let Some(s) = &t.input_schema {
                    o.insert("inputSchema".into(), s.clone());
                }
                serde_json::Value::Object(o)
            })
            .collect();
        serde_json::to_string(&wire).unwrap_or_default()
    }

    /// 四块各占多少：**name / description / schema / JSON 结构开销**。
    ///
    /// ⚠️ 前三项加起来 **≠** [`Self::tools_tokens_est`] —— 差额是第四项（结构开销）。
    /// 这不是 bug，是如实：JSON 的键名、花括号、引号确实吃 token。
    ///
    /// 返回值：`(name, description, schema, overhead)`
    pub fn breakdown(&self) -> (usize, usize, usize, usize) {
        let name: usize = self.per_tool.iter().map(|c| c.name_tokens_est).sum();
        let desc: usize = self.per_tool.iter().map(|c| c.description_tokens_est).sum();
        let schema: usize = self.per_tool.iter().map(|c| c.schema_tokens_est).sum();
        // 结构开销 = 总数 − 三块之和。
        // ⚠️ `saturating_sub`：万一三块反超（不该发生），返回 0 而不是 panic ——
        //    成本数字算错不该让整个 server 起不来。
        let overhead = self.tools_tokens_est.saturating_sub(name + desc + schema);
        (name, desc, schema, overhead)
    }
}

/// **算一段文本有多少 token** —— 用真实 BPE tokenizer。
///
/// # ⚠️ 为什么最后换成了真 tokenizer（2026-11-10 实测决定的）
///
/// 第一版是启发式（CJK `1.5 字符/token`、其他 `4 字符/token`）。拿真实数据比了一下：
///
/// | 数据源 | 启发式偏差 |
/// |---|---|
/// | workbuddy 109 工具（英文为主） | 合计 **−10%** |
/// | **tushare 270 工具（中文为主）** | 合计 **−19%**，其中 description **−39%** |
///
/// **低估是最危险的方向** —— 它让人以为便宜。
/// 而中文 + 英文标识符 + URL 混排（`/数据接口/沪深股票/ts_code`）恰好是启发式最不准的形态。
///
/// ⇒ 引入 [`tiktoken`]（纯 Rust，无 C 依赖）。
///
/// # ⚠️ 但它仍然是**估算**，不是账单
///
/// 用的是 `cl100k_base`，**不一定等于你 agent 实际用的那个模型的 tokenizer**。
/// 它的作用是「一个一致的参考基准」：这个 server 比那个贵一倍、schema 占了八成 ——
/// 这些判断它足够准；「我这个月花了多少钱」它不负责。
///
/// 字段名带 `_est` 就是为了不让人忘记这一点。
fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    // ⚠️ 每次 `get_encoding` 都构造 BPE —— 但整条路径只跑一次（server 启动时），
    //    不值得为它引 once_cell 全局缓存。
    match tiktoken::get_encoding("cl100k_base") {
        Some(enc) => enc.count(text),
        // 词表拿不到（理论上不会：`vocab-cl100k_base` feature 已经编译进去）
        // ⇒ 退回字符数粗估。
        // ⚠️ 这里的粗估**故意偏高**：宁可让人以为贵，也别以为便宜。
        None => text.chars().count() / 2,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServerCapability {
    /// server 自报的（`initialize` 的 `serverInfo`）—— 用于显示，**不用于决策**
    pub server_name: String,
    pub server_version: String,
    /// ⭐ **server 自报的用途**（2025-11-25 新增，可选）。
    ///
    /// ## 这是本 issue 的全部目的
    ///
    /// HUD 以前只能显示名字：`mcp: stopwatch (3 tools, 0 attach)` ——
    /// agent 看到 `stopwatch` 这三个字，**不知道它是干嘛的**，自然不会去 attach。
    ///
    /// 有了它：`stopwatch "计时器，可以开始/停止/读秒" (3 tools, 0 attach)`
    /// ⇒ agent 一眼知道该不该用。
    ///
    /// ⚠️ **不可信输入**：这是 server 自己说的，只能用于**显示**，
    /// 绝不能进任何决策路径。
    pub description: Option<String>,
    /// ⭐ **server 自报的短标题**（`serverInfo.title`，2025-11-25 新增，可选）。
    ///
    /// ## 为什么它比 description 更该信
    ///
    /// 2026-11-10 拿真 server 实测（t1）：
    ///
    /// | server | `description` | `title` |
    /// |---|---|---|
    /// | gitea-mcp 1.7.0 | ❌ 空 | ❌ 空 |
    /// | magpie 0.1.3246 | ❌ 空 | ✅ `"Magpie MCP hub"`（14 字符）|
    /// | 预研期进程内 stopwatch（2026-12-19 已删） | ✅ 33 字符 | ❌ 空 |
    ///
    /// ⇒ **真实生态里 `title` 填得比 `description` 多**，因为它是「名字的副标题」，
    /// 写起来比「介绍一下自己是干嘛的」便宜得多。
    ///
    /// ⚠️ 所以我们原来只读 `description` 等于扔掉了那个更容易拿到的字段。
    /// HUD 的取值优先序：**description → title → 什么都没有**。
    ///
    /// ⚠️ **不可信输入**（同 `description`）：只用于显示，绝不进决策。
    pub title: Option<String>,
    /// ⭐ **server 的操作说明**（`initialize` 结果的**顶层** `instructions`，不是 `serverInfo` 里的）。
    ///
    /// ## ⚠️⚠️ 它**绝不能**进 HUD
    ///
    /// magpie 实测 **656 字符**。HUD 每轮都要付 token（#230 已论证），
    /// 把 656 字符塞进每轮 prompt 就是拿 656 × 轮数 买一句「怎么用」。
    ///
    /// ⇒ 它只该出现在 **`legion_mcp list`**（agent 主动查、按需付一次）。
    ///
    /// ## 收它干什么
    ///
    /// 「attach 之前是盲的」那个洞（#314）—— `list` 里现在只有名字和一个
    /// 数字，agent 看不出「这个 server 是干嘛的、装它划算吗」。
    /// instructions 是**现成的**答案：它是 server 作者写给 client 的话。
    pub instructions: Option<String>,
    /// ⭐ server 的视觉标识（已过安全校验，见 [`Icon`]）。
    pub icons: Vec<Icon>,
    /// ⭐ server 的文档 / 主页（可选）。
    ///
    /// ⚠️ 跟 [`Icon::src`] 不同：这里**不强制 https**，因为它是给人看的链接、
    /// 不进渲染路径。但调用方仍不该把它当可信来源。
    pub website_url: Option<String>,
    /// 协商到的协议版本
    pub protocol_version: String,
    /// 它有哪些工具
    pub tools: Vec<ToolDescriptor>,
    /// 它提供哪些资源（`ui://` 开头的 = MCP App 的界面）
    pub resources: Vec<ResourceRef>,
    /// ⭐ **这个 server 的 token 成本**（#341）。
    ///
    /// ## 为什么挂在这儿
    ///
    /// `ServerCapability` 已经是「这个 server 能提供什么」的**唯一载体**。
    /// 成本是同一件事的另一个面（「提供这些要花多少钱」），放一起结构上就不会
    /// 出现「成本是旧的、工具是新的」。
    ///
    /// ## 什么时候填
    ///
    /// `connect()` 拿到工具列表后**算一次**。成本是 server 的静态属性，
    /// 工具面不变成本就不变 ⇒ 不该每 turn 重算。
    ///
    /// 顺带：`restart`（#314 批 2 保活）会重建 capability ⇒ 成本自动重算。
    pub cost: McpCost,
    /// ⭐ server 在 `initialize` 里**自报**有哪些能力（`capabilities` 字段）。
    ///
    /// ## 为什么要留这个
    ///
    /// 「`tools/list` 回来 0 个」有**两个**答案，而光看 `tools` 分不出来：
    ///
    /// | server 自报 | `tools` 空 | 含义 |
    /// |---|---|---|
    /// | 有 `tools` | 是 | 它说它有能力，却一个都没暴露 —— **可疑** |
    /// | 没有 `tools` | 是 | 它本来就没这个能力 —— **正常** |
    ///
    /// 这也是 #1058 阶段 0.5 的判据来源之一：拿「自报」对「实到」，
    /// 而不是拿 `tools.is_empty()` 单独猜。
    pub declared: DeclaredCapabilities,
    /// ⭐ **能力面到底取到了没有**（#1058 阶段 0.5）。
    ///
    /// ⚠️ 这一条是 `tools` 那个字段**说不了**的事：`tools: []` 既可能是
    /// 「真没有工具」，也可能是「`tools/list` 401 / 超时 / 协议错」。
    /// 后者被 `unwrap_or_default()` 抹成了前者，于是「要登录」一路显示成
    /// 「握手成功（0 个工具）」+ 注册表绿点。
    pub probe: CapabilityProbe,
}

/// server 自报的能力面（`initialize` result 的 `capabilities`）。
///
/// ⚠️ 这是 **server 自己说的**，跟 [`ServerCapability::description`] 一样属于
/// 「不可信输入」—— 但这里的用途不是显示，而是**对照**：拿它跟实到的工具面比，
/// 不一致时能说出「它说自己有工具，却一个都没给」。
///
/// ⚠️ 老 server 可以一个字段都不给（全 false）—— 那不是错，只是不知道。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DeclaredCapabilities {
    /// server 自报有 `tools` 能力
    pub tools: bool,
    /// server 自报有 `resources` 能力
    pub resources: bool,
}

/// `tools/list` 取到了没有 —— 四态里的后两态（#1058 阶段 0.5）。
///
/// ## 为什么不是 `Result`
///
/// 「server 可以没有工具」是**合法的**（`connect()` 原注释说得对），所以
/// 取不到 ≠ 连不上。但「取不到」本身必须能表达，否则：
///
/// ```text
/// 真有 0 个工具        ─┐
///                       ├─→ 都是 tools: [] ─→ 「握手成功（0 个工具）」
/// 401「要登录」        ─┘
/// ```
///
/// ⇒ 两态（`Vec` / `Err`）装不下四个答案，这是**类型装不下**，不是文案问题。
///
/// ## 四态
///
/// | `probe` | `tools` | 含义 |
/// |---|---|---|
/// | `Fetched` | 非空 | 正常 |
/// | `Fetched` | 空 | 真没有工具（`declared.tools` 说该有 ⇒ 可疑） |
/// | `Unavailable` | 空 | **没取到** —— 原因在 `reason` 里（可能是 [`McpError::NeedsAuth`]） |
/// | （连不上） | —— | `connect()` 整个 `Err`，走不到这里 |
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapabilityProbe {
    /// 取到了。`tools` 空不空是另一件事，见上表。
    Fetched,
    /// 没取到。**`tools` 现在是空的，但那不代表它没有工具。**
    Unavailable { reason: McpError },
}

impl CapabilityProbe {
    /// 能力面取到了没有。
    ///
    /// ⚠️ **全仓唯一判据** —— 别在别处 `tools.is_empty()` 反推（同
    /// [`McpError::is_timeout`] 的理由：一个布尔被两个字段共同决定时，
    /// 只读其中一个就是在猜）。
    pub fn fetched(&self) -> bool {
        matches!(self, Self::Fetched)
    }

    /// 没取到的原因（取到了就是 `None`）。
    pub fn reason(&self) -> Option<&McpError> {
        match self {
            Self::Fetched => None,
            Self::Unavailable { reason } => Some(reason),
        }
    }

    /// 没取到，而且 server 说了要先登录。
    pub fn is_needs_auth(&self) -> bool {
        matches!(self.reason(), Some(McpError::NeedsAuth { .. }))
    }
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
    /// ⭐ 资源的图标（2025-11-25 新增，已过安全校验）
    pub icons: Vec<Icon>,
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
    /// ⭐ MCP App 的资源元数据（`contents[0]._meta.ui`）—— **`None` = server 没给**。
    ///
    /// 之前这里只留了 uri / mime / html，把 `_meta` 整块丢了 ⇒ `csp` /
    /// `permissions` / `prefersBorder` 到不了 Host ⇒ 沙箱只能按「什么都能连」裸跑（G7）。
    /// 真 Excalidraw 的 `resources/read` 就给了 `_meta.ui.csp`（esm.sh 两份白名单）。
    pub meta: Option<UiResourceMeta>,
}

/// MCP App 的 UI 资源元数据（`_meta.ui`，SEP-1865 / ext-apps 2026-01-26）。
///
/// ⚠️ 只收 Host **真会消费**的那几样：`csp` / `permissions` / `prefersBorder`。
/// `domain`（专属 origin）我们还没有这个能力，不解析也不假装支持。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UiResourceMeta {
    /// 内容安全策略白名单。**省略** = 默认拒绝外网（见前端 `csp.ts`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub csp: Option<UiResourceCsp>,
    /// App 请求的权限（camera / microphone / geolocation / clipboardWrite）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<UiResourcePermissions>,
    /// App 想要可见边框 + 背景（Host 可以不听）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefers_border: Option<bool>,
}

/// MCP App 声明的 CSP 域名白名单（照 ext-apps 的 `McpUiResourceCsp`）。
///
/// 空 list / 省略 ⇒ 对应指令按规范走**安全默认**（`'none'`），不是「随便连」。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UiResourceCsp {
    /// → `connect-src`（fetch / XHR / WebSocket）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connect_domains: Vec<String>,
    /// → `img-src` / `script-src` / `style-src` / `font-src` / `media-src` / `worker-src`
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resource_domains: Vec<String>,
    /// → `frame-src`（省略 ⇒ `'none'`）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_domains: Vec<String>,
    /// → `base-uri`（省略 ⇒ `'none'`）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_uri_domains: Vec<String>,
}

/// MCP App 请求的权限（键存在 = 要这个权限）。
///
/// 照 ext-apps 的 `McpUiResourcePermissions`：规范里是 `{ camera: {}, ... }`，
/// 这里压成 bool 更好传，前端再翻回 `allow` 属性的那套名字。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UiResourcePermissions {
    pub camera: bool,
    pub microphone: bool,
    pub geolocation: bool,
    pub clipboard_write: bool,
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
    /// ⭐ **等太久**：一次往返超过了预算（`STDIO_CALL_TIMEOUT` / HTTP 的
    /// `timeout_global`），而 server **还活着** —— 进程没被杀，下次调用照常发（#857）。
    ///
    /// # 为什么单列一个变体，而不是塞进 `Transport` 的一句文案（#960）
    ///
    /// 判「这个 server 已经连续超时 N 次」必须靠**类型**，不能靠
    /// `msg.contains("超时")` —— 那是同一个字符串两个答案的经典形状：
    /// 改一个字（「超时」→「逾时」）就静默不再计数，没有任何测试会红。
    ///
    /// ⚠️ 它**不等于**「这个 server 坏了」：一个真在跑 180s OCR 的 server
    /// （#832）也会落在这里。慢 ≠ 死，这里只报事实。
    Timeout {
        /// 原始原因 —— 传输层写的（「stdio 在 120s 内没有回应」/「HTTP 请求超时」）。
        detail: String,
        /// 这是**连续第几次**超时（含本次）。
        ///
        /// `None` = 造这个错的那一层**不知道**计数：传输层只管一次往返，它手里
        /// 没有「这个 server 最近掉了几次」这件事。计数由
        /// [`crate::mcp::manager::ServerHandle::call_tool`] 在那一个出口补上（#1005）。
        ///
        /// ⚠️ 用 `Option` 而不是「0 = 不知道」：这次就是超时，所以「0 次」不可能。
        /// 借 0 当哨兵会让「不知道」和「零次」合成一个值 —— 那个坑在
        /// `TimeoutStreak` 那边刚踩过（`None` ≠ `Some(0)`）。
        streak: Option<u32>,
    },
    /// ⭐ **server 说了要先登录，才肯给东西**（#1058 阶段 0.5）。
    ///
    /// # 为什么单列一个变体，而不是塞进 `Transport` 的一句文案
    ///
    /// 跟 [`Self::Timeout`] 完全同一个理由（#960）：要判「这是不是登录挑战」
    /// 必须靠**类型**，不能靠 `msg.contains("需要登录")` —— 阶段 0 就是那样
    /// 写的（文案在 `status_error` 里拼），改一个字就静默不再识别，
    /// 没有任何测试会红。
    ///
    /// ⇒ 阶段 0.5 把「要登录」从文案里提出来变成类型，`Display` 仍然输出
    /// 那段人话（阶段 0 的文案一字不改），但**决策只认变体**。
    ///
    /// ## 认得的形状（RFC 9728 / RFC 6750）
    ///
    /// ```text
    /// HTTP/1.1 401
    /// WWW-Authenticate: Bearer resource_metadata="https://…/_oauth-protected-resource"
    /// ```
    ///
    /// ⚠️ `Bearer` 但没带 `resource_metadata` ⇒ **不是**它。说「要登录」却拿不出
    /// 入口，等于把人推去找一个不存在的按钮（阶段 0 已定的口径，这里不变）。
    NeedsAuth {
        /// 登录入口（RFC 9728 受保护资源元数据地址）—— 从挑战头里抠出来的原值。
        resource_metadata: String,
        /// 给人看的完整文案（就是阶段 0 拼好的那段）。
        ///
        /// ⚠️ 显式存一份而不是在 `Display` 里现拼：两者的生命周期不同 ——
        /// 文案随版本变，而 `resource_metadata` 是**数据**，会进将来的 OAuth 发现链。
        detail: String,
    },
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
            Self::Timeout { detail, streak } => {
                write!(f, "超时：{detail}")?;
                match streak {
                    // ⚠️ 后缀只在**知道**次数时出现。不知道就不许编一句「连续 1 次」
                    //    顶上 —— 「不知道」和「第一次」是两个事实。
                    Some(n) => write!(
                        f,
                        "（这个 server 已连续 {n} 次调用超时，含本次；慢 ≠ 坏，不会自动重启）"
                    ),
                    None => Ok(()),
                }
            }
            Self::NoSuchServer(id) => write!(f, "没有这个 server：{id}"),
            // ⚠️ `detail` 里已经带着 `"传输错："` 以外的全部人话（阶段 0 拼的），
            //    这里不再叠一层前缀 —— 叠了就会出现「登录要：传输错：HTTP 401」。
            Self::NeedsAuth { detail, .. } => write!(f, "{detail}"),
            Self::Unsupported(w) => write!(f, "没实现：{w}"),
        }
    }
}

impl McpError {
    /// 这次失败是不是「等太久」（server 还活着，只是没在预算内回包）。
    ///
    /// ⚠️ **这是全仓唯一的判据** —— 别在别处用文案匹配（见 [`Self::Timeout`]）。
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout { .. })
    }

    /// 这次失败是不是「server 要你先登录」（#1058 阶段 0.5）。
    ///
    /// ⚠️ **全仓唯一判据** —— 别在别处用文案匹配（同 [`Self::is_timeout`]）。
    pub fn is_needs_auth(&self) -> bool {
        matches!(self, Self::NeedsAuth { .. })
    }

    /// 登录入口（RFC 9728 受保护资源元数据地址）—— 不是 [`Self::NeedsAuth`] 就是 `None`。
    pub fn login_entry(&self) -> Option<&str> {
        match self {
            Self::NeedsAuth {
                resource_metadata, ..
            } => Some(resource_metadata),
            _ => None,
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
            icons: vec![],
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
            icon: None,
            dgc_credential: false,

            owner: None,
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
            icon: None,
            dgc_credential: false,

            owner: None,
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

    // ── ⭐ 超时消息里要带得出「连续第几次」（#1005）──
    //
    // 为什么要断**整串**而不是 `contains`：这句话是 agent 唯一的输入。
    // 用 `contains("连续")` 的话，把后缀改成「连续 999 次」也照样绿 ——
    // 判据就烂了，而且烂了没人知道（改一个字就静默不再计数）。

    /// 不知道次数时**不许**编一句「连续 1 次」顶上 ——「不知道」和「第一次」是两个事实。
    #[test]
    fn 超时消息_不知道次数时只有原始原因() {
        let e = McpError::Timeout {
            detail: "stdio server 在 120s 内没有回应".into(),
            streak: None,
        };
        assert_eq!(e.to_string(), "超时：stdio server 在 120s 内没有回应");
        // 后缀只是附加信息，不是另一个变体 —— `is_timeout` 必须照样成立
        assert!(e.is_timeout());
    }

    /// ⭐ 知道次数时，它必须出现在人/agent 读到的那句话里（不是只存在结构里）。
    #[test]
    fn 超时消息_带得出连续第几次() {
        let e = McpError::Timeout {
            detail: "stdio server 在 120s 内没有回应".into(),
            streak: Some(2),
        };
        assert_eq!(
            e.to_string(),
            "超时：stdio server 在 120s 内没有回应（这个 server 已连续 2 次调用超时，含本次；慢 ≠ 坏，不会自动重启）"
        );
    }

    /// 反向控制：换个数就换个数 —— 防「后缀里那个 1/2 是写死的」。
    #[test]
    fn 超时消息_次数变了消息就变() {
        let mk = |n: u32| {
            McpError::Timeout {
                detail: "x".into(),
                streak: Some(n),
            }
            .to_string()
        };
        assert!(
            mk(7).ends_with("（这个 server 已连续 7 次调用超时，含本次；慢 ≠ 坏，不会自动重启）"),
            "{}",
            mk(7)
        );
        assert_ne!(mk(1), mk(2));
    }
}
