//! **协议层** —— 在传输之上说 MCP 的话（initialize / tools / resources）。
//!
//! ## 分工
//!
//! | 层 | 管什么 |
//! |---|---|
//! | [`super::transport`] | 「发一条 JSON、收一条 JSON」（stdio / HTTP 的差别都在那儿） |
//! | **本文件** | 「说什么」（方法名 / 参数 / 结果的形状） |
//! | [`super::manager`] | 「有哪些 server、谁在跑」（启动器 + 注册表） |
//!
//! ⇒ **换传输不动协议** —— 这正是把 HTTP 后端从"前端直连"换成 "Rust" 时
//! 前端一行不用改的原因（它本来就不该知道 MCP 原语）。
//!
//! ## ⚠️ 手写 JSON-RPC，**不用 `rmcp`**
//!
//! 起于骨架期（要看清协议），**2026-11-09 重新核过一次，结论不变**：
//!
//! - `rmcp` 的 `LATEST` 跟着上游往前跑（3.9 已指向 2026-07-28），
//!   默认 lifecycle 就是那个版本 ⇒ **对只支持 2025-11-25 的 server 默认连不上**
//!   （它其实有 `Auto` 能回退，但**默认值与回退条件归它定**）。
//! - 而"能不能连上某个第三方 server"是工作台的核心能力，
//!   不该由别人的常量决定版本 → 我们只维护一个 `PROTOCOL_VERSION`。
//!
//! 代价要认：**2798 行自己养**，协议大改时自己改。
//! 换来的是**决定支持到哪一版的权力在我们手里**。

use serde_json::{json, Value};

use super::transport::Transport;
use crate::domain::agent::ToolDescriptor;
use crate::domain::mcp::{
    CapabilityProbe, DeclaredCapabilities, Icon, McpCost, McpError, ResourceRef, ServerCapability,
    UiResource, UiResourceCsp, UiResourceMeta, UiResourcePermissions,
};

/// 我们支持的协议版本。
///
/// # ⚠️ 为什么是 `2025-11-25`（不是最新版）
///
/// **它是最后一个带 `initialize` 握手的版本。**
/// `2026-07-28` 取消了握手（改成 `server/discover`），而我们是**握手式客户端** ——
/// 所以 `2025-11-25` 是**该瞄准的终点**，不是「先升一半的中转站」。
///
/// ## 这一版给了什么
///
/// `Implementation` 加了三个**可选**字段：`description` / `icons` / `websiteUrl`。
/// 全是可选 ⇒ **老 server 不受影响**（它们的 `serverInfo` 里没有这三个，读到 `None`）。
///
/// ## 兼容性结论（逐字段核对过 schema，不是看博客）
///
/// `InitializeResult` / `ListToolsResult` / `Tool` / `CallToolResult` /
/// `ListResourcesResult` / `Resource` / `ReadResourceResult` —— **全部兼容**（只加字段）。
///
/// 唯一标红的 `InitializeRequest`（多出必填 `id`/`jsonrpc`）是 SEP-1319 把 payload
/// 从 RPC 方法定义里拆出来，**schema 组织变了、wire 没变**；我们本来就显式发
/// `{"jsonrpc":"2.0","id":..,"method":..,"params":..}` ⇒ 对我们完全透明。
///
/// ⇒ **这是低风险的加法，不是迁移。**
pub const PROTOCOL_VERSION: &str = "2025-11-25";

/// 客户端标识（server 那边能看到"谁在连"）。
pub const CLIENT_INFO: (&str, &str) = ("legion", env!("CARGO_PKG_VERSION"));

/// MCP Apps 扩展 id —— 规范（2026-01-26 稳定版，Extension Identifier）原话：
/// *This extension is identified as: `io.modelcontextprotocol/ui`*。
///
/// ⭐ **G4（2026-12-19）**：我们（作为 MCP client）在 `initialize` 的
/// `capabilities.extensions` 里**声明**它：
///
/// ```json
/// { "io.modelcontextprotocol/ui": { "mimeTypes": ["text/html;profile=mcp-app"] } }
/// ```
///
/// 不声明 ⇒ 按规范「没看见客户端要 UI 的 server 可以不注册带 UI 的工具」。
/// 真 Excalidraw 不吃这条（2026-12-19 核过：不声明它也把 `create_view` 注册出来），
/// 但别的 server 会 —— 所以按规范走。
pub const UI_EXTENSION_ID: &str = "io.modelcontextprotocol/ui";

/// MCP App 资源的唯一 MIME —— 规范 MUST：`mimeType` MUST be `text/html;profile=mcp-app`。
/// 也是 `initialize` 里 `extensions["io.modelcontextprotocol/ui"].mimeTypes` 该报的值。
pub const UI_RESOURCE_MIME: &str = "text/html;profile=mcp-app";

/// ⭐ 从一条工具的 `_meta` 里掏出它的**界面地址**（有的话）。
///
/// ## 照抄官方的两条规则（`getToolUiResourceUri`，ext-apps）
///
/// 1. **两种写法都认**：`_meta.ui.resourceUri`（新）/ `_meta["ui/resourceUri"]`（旧）
/// 2. 值**必须以 `ui://` 开头** —— 否则算**坏数据**
///
/// ## ⚠️ 一处**有意的偏离**（跟官方不一样，理由在这）
///
/// 官方碰到坏数据是 **throw**（`Invalid UI resource URI`），那会让**整次调用**炸掉。
/// 我们改成：**这条工具当"没有界面"（`None`），同时打一行警告**。
///
/// 判据：**一条工具的坏 meta，不该让整个 server 连不上**
/// （它会连带把"有哪些工具"一起丢掉，反而更难查）。
/// 但**也不静默** —— 警告落到 stderr（跟 server 日志一起，能看见）。
fn ui_resource_of(tool: &Value) -> Option<String> {
    let meta = tool.get("_meta")?;
    // 新写法优先，旧的兜底（顺序跟官方一致）
    let raw = meta
        .pointer("/ui/resourceUri")
        .or_else(|| meta.get("ui/resourceUri"))?;
    match raw.as_str() {
        Some(uri) if uri.starts_with("ui://") => Some(uri.to_string()),
        other => {
            eprintln!(
                "[legion] 忽略一条坏的工具 meta：ui resource uri 不是 ui:// 开头（{other:?}）"
            );
            None
        }
    }
}

/// ⭐ 从一条工具的 `_meta` 里掏出它的 **`visibility`**（谁能调）。
///
/// ## 规范原文（`specification/draft/apps.mdx`）
///
/// ```text
/// visibility?: Array<"model" | "app">
/// - defaults to ["model", "app"] if omitted
/// - "model": Tool visible to and callable by the agent
/// - "app":   Tool callable by the app from the same server connection only
/// - tools/list: Host MUST NOT include tools whose visibility 不含 "model"
/// ```
///
/// ## 返回值语义
///
/// - `None` = **server 没声明**（等价于双方都能用）
/// - `Some(v)` = server **明确声明了**（可能只含 `"app"` ⇒ agent 不该看见）
///
/// ⚠️ **两种写法都认**（跟 [`ui_resource_of`] 同一个道理）：
/// `_meta.ui.visibility`（新）/ `_meta["ui/visibility"]`（旧）。
///
/// ⚠️ **不认识的值原样保留**，不报错、不丢弃 —— 规范以后可能加新值，
/// 那时候不该让**整份工具清单**解析失败。
///
/// ⚠️ **形状不对时打警告但继续**：`visibility` 不是数组 ⇒ 当没声明。
/// 理由同 [`ui_resource_of`]：一条工具的坏 meta，不该让整个 server 连不上。
///
/// ⚠️ **这里只负责"读懂"，不负责"过滤"**。判据在
/// [`ToolDescriptor::is_agent_visible`]（`domain/agent.rs`），
/// 免得解析和判断各写一份、日后漂移。
fn visibility_of(tool: &Value) -> Option<Vec<String>> {
    let meta = tool.get("_meta")?;
    let raw = meta
        .pointer("/ui/visibility")
        .or_else(|| meta.get("ui/visibility"))?;
    match raw.as_array() {
        Some(arr) => Some(
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
        ),
        None => {
            eprintln!("[legion] 忽略一条坏的工具 meta：visibility 不是数组（{raw:?}）");
            None
        }
    }
}

/// ⭐ 从一条工具的 `_meta` 里掏出它的 **`entrypoints`**（用户能不能从宿主 UI 直接打开）。
///
/// ## 规范原文（`specification/draft/apps.mdx` §Entrypoints）
///
/// ```text
/// _meta.ui.entrypoints?: [{ type: "global" | "thread" }]
/// - 有它 = Server 把这个 tool 的 View 标成「用户也能从 Host 自己的 UI 直接打开」
/// - Host MUST NOT open as an entrypoint a tool that its Server has not declared as one
/// - Host MUST ignore an entry whose type it does not support or that is malformed
/// ```
///
/// ## 返回值语义（跟 [`visibility_of`] 同一个取向）
///
/// - `None` = server 没声明（没 `_meta` / 没 `ui.entrypoints` / 形状不对）
/// - `Some(v)` = 声明了；`v` 是逐个条目的 `type` 字符串（不认识的也留着，
///   「哪个 type 算支持」是消费者的事）
///
/// ⚠️ 只认官方字段 `_meta.ui.entrypoints`（issue #1681 的口径）—— 不读旧写法。
/// ⚠️ 坏条目（不是对象 / `type` 不是字符串）逐个跳过，不整条拒绝（规范说 MUST ignore）。
/// ⚠️ **这里只负责"读懂"，不负责"过滤"** —— 目录（启动台）要不要列它由
///    前端 `workbench/catalog.ts` 判。
fn entrypoints_of(tool: &Value) -> Option<Vec<String>> {
    let raw = tool.get("_meta")?.pointer("/ui/entrypoints")?;
    match raw.as_array() {
        Some(arr) => Some(
            arr.iter()
                .filter_map(|e| e.get("type").and_then(|t| t.as_str()).map(str::to_string))
                .collect(),
        ),
        None => {
            eprintln!("[legion] 忽略一条坏的工具 meta：entrypoints 不是数组（{raw:?}）");
            None
        }
    }
}

/// ⭐ 从 `resources/read` 的 `contents[0]` 里掏 `_meta.ui`（MCP App 的资源元数据）。
///
/// ## 为什么要读它
///
/// `resources/read` 回的不只是 HTML：真 Excalidraw 在 `contents[0]._meta.ui` 里给了
/// `csp`（esm.sh 白名单）/ `prefersBorder` / `permissions.clipboardWrite`。
/// 之前 `read_resource` 只取 uri / mimeType / text，**把 `_meta` 整块丢掉了**
/// ⇒ Host 不知道 App 要连谁，只能裸跑。
///
/// ## 容错
///
/// 跟 [`ui_resource_of`] 同一个判据：**坏 meta 不能把整份资源读失败**。
/// 形状不对的字段各自丢（打一行警告），不影响 html 本身。
fn ui_meta_of(first: &Value) -> Option<UiResourceMeta> {
    let ui = first.pointer("/_meta/ui")?;
    if !ui.is_object() {
        eprintln!("[legion] 忽略一条坏的 UI 资源 meta：_meta.ui 不是对象（{ui:?}）");
        return None;
    }
    let csp = match ui.get("csp") {
        None => None,
        Some(c) if c.is_object() => Some(UiResourceCsp {
            connect_domains: csp_domains(c.get("connectDomains"), "connectDomains"),
            resource_domains: csp_domains(c.get("resourceDomains"), "resourceDomains"),
            frame_domains: csp_domains(c.get("frameDomains"), "frameDomains"),
            base_uri_domains: csp_domains(c.get("baseUriDomains"), "baseUriDomains"),
        }),
        Some(other) => {
            eprintln!("[legion] 忽略一条坏的 UI 资源 meta：csp 不是对象（{other:?}）");
            None
        }
    };
    let permissions = match ui.get("permissions") {
        None => None,
        Some(p) if p.is_object() => {
            // 规范里 `{ camera: {} }` 的语义是「键存在 = 要这个权限」；布尔 false / null 当没有。
            let wants = |k: &str| {
                p.get(k)
                    .map(|v| !v.is_null() && v != &Value::Bool(false))
                    .unwrap_or(false)
            };
            Some(UiResourcePermissions {
                camera: wants("camera"),
                microphone: wants("microphone"),
                geolocation: wants("geolocation"),
                clipboard_write: wants("clipboardWrite"),
            })
        }
        Some(other) => {
            eprintln!("[legion] 忽略一条坏的 UI 资源 meta：permissions 不是对象（{other:?}）");
            None
        }
    };
    let prefers_border = ui.get("prefersBorder").and_then(|b| b.as_bool());
    Some(UiResourceMeta {
        csp,
        permissions,
        prefers_border,
    })
}

/// 一个域名列表字段：**不是数组 ⇒ 当空 + 警告**（不丢整份 meta）
fn csp_domains(raw: Option<&Value>, field: &str) -> Vec<String> {
    let Some(v) = raw else { return Vec::new() };
    match v.as_array() {
        Some(arr) => arr
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        None => {
            eprintln!("[legion] 忽略一条坏的 UI 资源 meta：csp.{field} 不是数组（{v:?}）");
            Vec::new()
        }
    }
}

/// 一个**连着的** MCP 会话 —— 传输 + 协议状态。
pub struct McpClient {
    transport: Box<dyn Transport>,
    next_id: i64,
}

impl McpClient {
    pub fn new(transport: Box<dyn Transport>) -> Self {
        Self {
            transport,
            next_id: 1,
        }
    }

    pub fn describe(&self) -> String {
        self.transport.describe()
    }

    /// ⭐ **底层通道的子进程 pid**（没有子进程 ⇒ `None`）。
    ///
    /// ## 为什么 `start_all` 的超时需要它
    ///
    /// `connect()` 是阻塞的（`read_line` 等回应）。**光设一个超时返回是不够的** ——
    /// 那个卡在 `read_line` 上的线程还在，`thread::scope` 照样 join 不完。
    ///
    /// ⇒ 必须拿到 pid、**杀掉进程**，阻塞的读才会拿到 EOF、线程才真退出。
    ///
    /// ⚠️ 拿不到 pid 的超时是**假超时**：它只是让调用方早点放弃，
    ///    `start_all` 该卡还是卡（实测 2026-11-13 17:03 卡了整整 600 秒）。
    pub fn pid(&self) -> Option<u32> {
        self.transport.pid()
    }

    /// ⭐ **底层通道的进程组** —— 超时回收用这个，**不要用 [`Self::pid`]**。
    ///
    /// pid 只能杀直接子进程，且 Windows 上建不出 Job Object
    /// ⇒ 用 pid 做超时回收在 Windows 上等于没做（issue #479）。
    /// 语义与「为什么」见 [`crate::spawn::ProcessGroup`]。
    pub fn group(&self) -> Option<crate::spawn::ProcessGroup> {
        self.transport.group()
    }

    fn id(&mut self) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// 取 `result`；server 回了 `error` 就翻成 [`McpError::Protocol`]。
    fn take_result(v: Value, what: &str) -> Result<Value, McpError> {
        if let Some(err) = v.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("(没给 message)");
            return Err(McpError::Protocol(format!("{what}: {msg}")));
        }
        v.get("result")
            .cloned()
            .ok_or_else(|| McpError::Protocol(format!("{what}: 响应里没有 result")))
    }

    /// ⭐ **握手 + 把能力面拉全** —— 这是"连上"的完整含义。
    ///
    /// 三步：`initialize` → `notifications/initialized` → `tools/list` + `resources/list`。
    /// 回来的是 [`ServerCapability`]（工具 + 资源），装进 manager 的注册表。
    pub fn connect(&mut self) -> Result<ServerCapability, McpError> {
        // ① initialize
        let id = self.id();
        let res = self.transport.request(
            id,
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                // ⭐ G4：client 侧能力面 —— 声明 MCP Apps 扩展。
                //   ⚠️ 别写回 `{}`：那等于告诉 server「这个客户端不认 UI」。
                "capabilities": {
                    "extensions": {
                        UI_EXTENSION_ID: { "mimeTypes": [UI_RESOURCE_MIME] }
                    }
                },
                "clientInfo": { "name": CLIENT_INFO.0, "version": CLIENT_INFO.1 }
            }),
        )?;
        let res = Self::take_result(res, "initialize")?;

        let server_name = res["serverInfo"]["name"]
            .as_str()
            .unwrap_or("(未知名)")
            .to_string();
        let server_version = res["serverInfo"]["version"]
            .as_str()
            .unwrap_or("(未知版本)")
            .to_string();
        let protocol_version = res["protocolVersion"]
            .as_str()
            .unwrap_or(PROTOCOL_VERSION)
            .to_string();

        // ② 握手收尾（通知，没有响应）
        self.transport
            .notify("notifications/initialized", Value::Null)?;

        // ③ 拉能力面 —— ⚠️ 拉不到**不算连不上**（server 可以没有工具/资源）
        //
        // ⚠️⚠️ 但「拉不到」和「本来没有」是**两件事**（#1058 阶段 0.5）。
        //
        // 2026-11-28 实测的真事：一个 `initialize` 正常、`tools/list` 回 401 + 登录
        // 挑战头的 server，走到这里是 `Ok`、`tools: []` —— 上层就报「装好并握手成功
        // （0 个工具）」+ 注册表绿点。整条链上没有一处提到登录，而**我们手里
        // 其实握着证据**（挑战头读到了），当场扔掉。
        //
        // ⇒ `Vec` / `Err` 两态**装不下四个答案**，加一层 `CapabilityProbe`：
        //    有 N 个 / 有 0 个 / 没取到（原因在 reason 里）。
        let (tools, probe) = match self.list_tools() {
            Ok(t) => (t, CapabilityProbe::Fetched),
            Err(reason) => (Vec::new(), CapabilityProbe::Unavailable { reason }),
        };
        // ⚠️ `resources/list` 失败**不改变 probe** —— 这是**有意的取舍**，不是遗漏：
        //    决定「这个 server 能不能被用」的是 tools 面；resources 面只影响
        //    `ui://`（MCP App 的界面）能不能列出来。两者同时 401 是常态（同一把授权），
        //    只保 resources 不保 tools 的 server 我没见过。
        let resources = self.list_resources().unwrap_or_default();

        // ⭐ `serverInfo` 的三个新字段（2025-11-25）。
        //
        // ⚠️ 全是**可选**的 —— 老 server 一个都不给，读到 None / 空数组，不能报错。
        let server_info = &res["serverInfo"];
        let description = server_info
            .get("description")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        // ⚠️ 这里走 `Icon::parse_all`（**唯一安全闸**）：非法 scheme 在解析层就被扔，
        //    绝不会以任何形式进内存 / 渲染路径。
        let (icons, dropped_icons) = Icon::parse_all(server_info.get("icons"));
        if dropped_icons > 0 {
            eprintln!(
                "[legion] server {} 报了 {} 个不安全的 icon（非 https/data 或带凭证），已丢弃",
                server_name, dropped_icons
            );
        }
        let website_url = server_info
            .get("websiteUrl")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        // ⭐ `serverInfo.title`（2025-11-25）。
        //
        // ⚠️ 2026-11-10 t1 实测：真实生态里 `title` 比 `description` **填得多**
        //    —— magpie 填了 `"Magpie MCP hub"` 但 `description` 是空的。
        //    只读 `description` 等于扔掉了那个更容易拿到的字段。
        let title = server_info
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        // ⭐ `instructions` —— ⚠️ 在 `result` 的**顶层**，不是 `serverInfo` 里。
        //
        // ⚠️⚠️ 它**不进 HUD**（magpie 实测 656 字符，每轮付钱太贵，#230）。
        //    只有 `legion_mcp list` 该显示它。
        let instructions = res
            .get("instructions")
            .and_then(|v| v.as_str())
            .map(str::to_string);

        // ⭐ **成本嗅探**（#341）—— 在这里算一次，跟 capability 一起存。
        //
        // ## 为什么是这儿
        //
        // 这是**唯一**知道「这个 server 到底有哪些工具」的时刻（`tools/list` 刚回来）。
        // 放到上层去算的话，要么重算（热路径），要么另存一份（会过期）。
        //
        // ⚠️ 仍是**估算**（cl100k_base 基准，不一定等于你 agent 实际模型的 tokenizer），
        //    但量级足够让人做「装不装」的决策 —— 那正是它的用途。
        let cost = McpCost::probe(&tools);

        // ⭐ server 自报的能力面（`initialize` result 的 `capabilities`）。
        //
        // ⚠️ 读它不是为了相信它，是为了**对照**：「它说自己有 tools，实到却是 0」
        //    和「它本来就没 tools」是两件事，而 `tools.is_empty()` 单独分不出来。
        // ⚠️ `capabilities` 整个缺失 ⇒ `Value::Null` ⇒ 两个 `.get()` 都是 `None`
        //    ⇒ 全 `false`（老的 / 精简的 server 常见，不是错）。
        let caps = &res["capabilities"];
        let declared = DeclaredCapabilities {
            tools: caps.get("tools").is_some(),
            resources: caps.get("resources").is_some(),
        };

        Ok(ServerCapability {
            server_name,
            server_version,
            protocol_version,
            description,
            title,
            instructions,
            icons,
            website_url,
            tools,
            resources,
            cost,
            declared,
            probe,
        })
    }

    pub fn list_tools(&mut self) -> Result<Vec<ToolDescriptor>, McpError> {
        let id = self.id();
        let v = self.transport.request(id, "tools/list", json!({}))?;
        let res = Self::take_result(v, "tools/list")?;
        Ok(res["tools"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|t| ToolDescriptor {
                        name: t["name"].as_str().unwrap_or_default().to_string(),
                        description: t["description"].as_str().map(str::to_string),
                        // ⭐ 照抄 server 自报的 `inputSchema`（MCP 标准字段）。
                        // 之前没读它 —— 现在平台工具也有了 schema，
                        // 两条来源（平台 / 工作台）在 agent 眼里必须同一个形状。
                        input_schema: t.get("inputSchema").cloned(),
                        ui_resource: ui_resource_of(t),
                        visibility: visibility_of(t),
                        entrypoints: entrypoints_of(t),
                        // ⚠️ 同样走安全闸：工具图标也是 server 自报的不可信 URI
                        icons: Icon::parse_all(t.get("icons")).0,
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn list_resources(&mut self) -> Result<Vec<ResourceRef>, McpError> {
        let id = self.id();
        let v = self.transport.request(id, "resources/list", json!({}))?;
        let res = Self::take_result(v, "resources/list")?;
        Ok(res["resources"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|r| ResourceRef {
                        uri: r["uri"].as_str().unwrap_or_default().to_string(),
                        mime: r["mimeType"].as_str().map(str::to_string),
                        name: r["name"].as_str().map(str::to_string),
                        icons: Icon::parse_all(r.get("icons")).0,
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// 读一份资源的内容 —— ⭐ **host 要交给 iframe 的那份 HTML 就从这儿来**。
    pub fn read_resource(&mut self, uri: &str) -> Result<UiResource, McpError> {
        let id = self.id();
        let v = self
            .transport
            .request(id, "resources/read", json!({ "uri": uri }))?;
        let res = Self::take_result(v, "resources/read")?;
        let first = res["contents"]
            .as_array()
            .and_then(|a| a.first())
            .ok_or_else(|| McpError::Protocol("resources/read: contents 是空的".into()))?;
        Ok(UiResource {
            uri: first["uri"].as_str().unwrap_or(uri).to_string(),
            mime: first["mimeType"]
                .as_str()
                .unwrap_or("text/html")
                .to_string(),
            html: first["text"].as_str().unwrap_or_default().to_string(),
            meta: ui_meta_of(first),
        })
    }

    /// 调一个工具，**原样拿回它的 `result`**（MCP 的 `CallToolResult`）。
    ///
    /// ⚠️ **不做任何加工** —— 尤其**不把它拼成文本**。
    ///
    /// 判据：`CallToolResult` 是**有结构**的（`content` 是块数组，可能是
    /// text/image/resource；还有 `structuredContent`）。拼成字符串就**丢了信息**
    /// —— 而这是**契约**，改晚了更贵（前端拿到手就用上了）。
    /// 要文本的地方（比如日志）自己从 `content` 里取。
    pub fn call_tool(&mut self, name: &str, args: Value) -> Result<Value, McpError> {
        let id = self.id();
        let v =
            self.transport
                .request(id, "tools/call", json!({ "name": name, "arguments": args }))?;
        Self::take_result(v, &format!("tools/call({name})"))
    }

    /// ⭐ **通道底下的进程还活着吗**（#314 批 2 保活重启用）。
    ///
    /// 直接转给传输层 —— 它是唯一知道「底下是什么」的那一层。
    pub fn is_alive(&mut self) -> bool {
        self.transport.is_alive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    /// 一个**假的传输** —— 按脚本回话。
    ///
    /// ⭐ 判据：**协议层该能不碰真进程就测**（真进程验证走 `examples/`）。
    /// 这样 `cargo test -p legion-core` 秒级跑完，不依赖 npx / 网络。
    struct Scripted {
        /// 每次 request 按序弹一条回来
        replies: RefCell<VecDeque<Value>>,
        /// 记下发出去的方法名（断言用）
        ///
        /// ⚠️ 用 `Arc<Mutex<…>>`：
        /// - 不用裸 `RefCell` —— 它 `clone()` 是**深拷贝**，测试里 clone 出来的是另一份空数据（踩过）
        /// - 也不用 `Rc<RefCell<…>>` —— 那**不是 `Send`**，而 `Transport: Send`（传输要能跨线程，见 transport.rs）
        sent: Arc<Mutex<Vec<String>>>,
        /// 记下 request 的 **params 原文**（跟 `sent` 同序）—— 要验「握手发了什么」就读它（G4）。
        sent_params: Arc<Mutex<Vec<Value>>>,
        notified: Arc<Mutex<Vec<String>>>,
    }

    impl Scripted {
        fn new(replies: Vec<Value>) -> Self {
            Self {
                replies: RefCell::new(replies.into()),
                sent: Arc::new(Mutex::new(vec![])),
                sent_params: Arc::new(Mutex::new(vec![])),
                notified: Arc::new(Mutex::new(vec![])),
            }
        }
    }

    impl Transport for Scripted {
        fn request(&mut self, _id: i64, method: &str, params: Value) -> Result<Value, McpError> {
            self.sent.lock().unwrap().push(method.to_string());
            self.sent_params.lock().unwrap().push(params);
            self.replies
                .borrow_mut()
                .pop_front()
                .ok_or_else(|| McpError::Transport("脚本用完了".into()))
        }
        fn notify(&mut self, method: &str, _params: Value) -> Result<(), McpError> {
            self.notified.lock().unwrap().push(method.to_string());
            Ok(())
        }
        fn describe(&self) -> String {
            "scripted".into()
        }
    }

    fn ok(result: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 1, "result": result })
    }

    #[test]
    fn connect_pulls_server_info_and_capabilities() {
        let t = Scripted::new(vec![
            ok(json!({
                "protocolVersion": "2025-06-18",
                "serverInfo": { "name": "CesiumJS Map Server", "version": "1.0.0" }
            })),
            ok(json!({ "tools": [{ "name": "get-version", "description": "版本" }] })),
            ok(json!({ "resources": [
                { "uri": "ui://cesium-map/mcp-app.html", "mimeType": "text/html;profile=mcp-app" }
            ]})),
        ]);
        let sent_log = t.sent.clone();
        let notified_log = t.notified.clone();
        let mut c = McpClient::new(Box::new(t));
        let cap = c.connect().unwrap();

        assert_eq!(cap.server_name, "CesiumJS Map Server");
        assert_eq!(cap.tools.len(), 1);
        assert_eq!(cap.tools[0].name, "get-version");
        assert_eq!(cap.resources.len(), 1);
        // ⭐ 认得出"这是界面"（D11 责任②的判据）
        assert!(cap.resources[0].is_ui());
        // 顺序：initialize → tools/list → resources/list，中间夹一条 initialized 通知
        assert_eq!(
            &*sent_log.lock().unwrap(),
            &["initialize", "tools/list", "resources/list"]
        );
        assert_eq!(
            &*notified_log.lock().unwrap(),
            &["notifications/initialized"]
        );
    }

    /// ⭐ G4：MCP client 的 `initialize` 要**声明 MCP Apps 扩展**。
    ///
    /// 规范（apps.mdx §Client<>Server Capability Negotiation）原话：
    ///   capabilities.extensions["io.modelcontextprotocol/ui"] = { mimeTypes: ["text/html;profile=mcp-app"] }
    ///
    /// 之前这里写的是 `"capabilities": {}` —— 全仓 grep `io.modelcontextprotocol/ui` 0 命中。
    /// 判据：读 **发出去的 params 原文**（不是读常量），否则把常量改了没接上也绿。
    #[test]
    fn connect_declares_mcp_apps_extension_capability() {
        let t = Scripted::new(vec![
            ok(json!({
                "protocolVersion": "2025-11-25",
                "serverInfo": { "name": "x", "version": "1.0.0" }
            })),
            ok(json!({ "tools": [] })),
            ok(json!({ "resources": [] })),
        ]);
        let params_log = t.sent_params.clone();
        let mut c = McpClient::new(Box::new(t));
        c.connect().unwrap();

        let sent = params_log.lock().unwrap();
        // 第一条就是 initialize（后面才是 tools/list、resources/list）
        let init = &sent[0];
        assert_eq!(
            init["capabilities"]["extensions"][UI_EXTENSION_ID]["mimeTypes"],
            json!([UI_RESOURCE_MIME]),
            "initialize 没声明 MCP Apps 扩展（或 mimeTypes 写错了）：{init}"
        );
        // 原样把规范要求的那两个值再钉一次 —— 常量被改掉时这里也要红
        assert_eq!(UI_EXTENSION_ID, "io.modelcontextprotocol/ui");
        assert_eq!(UI_RESOURCE_MIME, "text/html;profile=mcp-app");
    }

    /// ⭐⭐ `serverInfo.title` 和**顶层** `instructions` 都要读进来。#315
    ///
    /// ## 为什么这条值得单独写
    ///
    /// 2026-11-10 t1 拿真 server 实测（发 `2025-11-25`）：
    ///
    /// | server | `description` | `title` | `instructions` |
    /// |---|---|---|---|
    /// | gitea-mcp 1.7.0 | ❌ | ❌ | ❌ |
    /// | magpie 0.1.3246 | ❌ | ✅ `"Magpie MCP hub"` | ✅ 656 字符 |
    ///
    /// ⇒ 两个坑：
    /// 1. **`description` 在真实生态里几乎没人填，`title` 反而填得多** ——
    ///    原来只读 `description` 等于扔掉了那个更容易拿到的字段。
    /// 2. **`instructions` 在 `result` 的顶层，不在 `serverInfo` 里** ——
    ///    放错位置会静默拿到 `None`（不报错、不 warn）。
    #[test]
    fn connect_reads_title_and_top_level_instructions() {
        let t = Scripted::new(vec![
            ok(json!({
                "protocolVersion": "2025-11-25",
                "serverInfo": {
                    "name": "magpie",
                    "title": "Magpie MCP hub",
                    "version": "0.1.3246"
                },
                "instructions": "Tools of deepseek ..."
            })),
            ok(json!({ "tools": [] })),
            ok(json!({ "resources": [] })),
        ]);
        let cap = McpClient::new(Box::new(t)).connect().unwrap();

        assert_eq!(cap.title.as_deref(), Some("Magpie MCP hub"));
        // ⚠️ 这条正是真实情况：有 title、没 description
        assert_eq!(cap.description, None);
        assert_eq!(cap.instructions.as_deref(), Some("Tools of deepseek ..."));
    }

    /// ⚠️ 老 server（2025-06-18 之前）一个都不给 ⇒ 全 `None`，**不能报错**。
    ///
    /// 这是升级的兼容性底线：三个新字段全是 Optional。
    #[test]
    fn connect_tolerates_server_without_title_or_instructions() {
        let t = Scripted::new(vec![
            ok(json!({
                "protocolVersion": "2025-06-18",
                "serverInfo": { "name": "Gitea MCP Server", "version": "1.7.0" }
            })),
            ok(json!({ "tools": [] })),
            ok(json!({ "resources": [] })),
        ]);
        let cap = McpClient::new(Box::new(t)).connect().unwrap();

        assert_eq!(cap.title, None);
        assert_eq!(cap.description, None);
        assert_eq!(cap.instructions, None);
    }

    /// ⚠️ 有的 server **没有工具 / 没有资源**（或没实现这两个方法）——
    /// 那不算"连不上"。这条要是错了，连一个纯 HTTP server 会直接失败。
    #[test]
    fn connect_survives_server_without_tools_or_resources() {
        let t = Scripted::new(vec![
            ok(
                json!({ "protocolVersion": "2025-06-18", "serverInfo": { "name": "bare", "version": "0" } }),
            ),
            // 两步都回 error（方法没实现）
            json!({"jsonrpc":"2.0","id":2,"error":{"message":"method not found"}}),
            json!({"jsonrpc":"2.0","id":3,"error":{"message":"method not found"}}),
        ]);
        let mut c = McpClient::new(Box::new(t));
        let cap = c.connect().unwrap();
        assert_eq!(cap.server_name, "bare");
        assert!(cap.tools.is_empty());
        assert!(cap.resources.is_empty());
    }

    /// server 回 `error` 时要**翻成 Protocol 错**，不能当成成功（否则上层拿到空值还以为是正常）。
    #[test]
    fn protocol_error_is_surfaced() {
        let t = Scripted::new(vec![json!({
            "jsonrpc":"2.0","id":1,"error":{"message":"bad version"}
        })]);
        let mut c = McpClient::new(Box::new(t));
        let e = c.connect().unwrap_err();
        assert!(
            matches!(e, McpError::Protocol(_)),
            "应是 Protocol 错，得到 {e:?}"
        );
        assert!(format!("{e}").contains("bad version"));
    }

    #[test]
    fn read_resource_extracts_html_and_mime() {
        let t = Scripted::new(vec![
            ok(json!({ "protocolVersion": "x", "serverInfo": {} })),
            ok(json!({ "tools": [] })),
            ok(json!({ "resources": [] })),
            ok(json!({ "contents": [
                { "uri": "ui://x/a.html", "mimeType": "text/html;profile=mcp-app", "text": "<html>hi</html>" }
            ]})),
        ]);
        let mut c = McpClient::new(Box::new(t));
        c.connect().unwrap();
        let u = c.read_resource("ui://x/a.html").unwrap();
        assert_eq!(u.html, "<html>hi</html>");
        assert!(u.mime.contains("mcp-app"));
        assert_eq!(u.meta, None, "没有 _meta ⇒ None（不是空 meta）");
    }

    /// ⭐ `resources/read` 的 `contents[0]._meta.ui` —— **不能丢**。
    ///
    /// 真 Excalidraw 的 csp 就在这（esm.sh 白名单）；丢了 Host 就只能让 App 裸跑。
    #[test]
    fn read_resource_keeps_ui_meta() {
        let t = Scripted::new(vec![
            ok(json!({ "protocolVersion": "x", "serverInfo": {} })),
            ok(json!({ "tools": [] })),
            ok(json!({ "resources": [] })),
            ok(json!({ "contents": [{
                "uri": "ui://x/a.html",
                "mimeType": "text/html;profile=mcp-app",
                "text": "<html>hi</html>",
                "_meta": { "ui": {
                    "csp": {
                        "resourceDomains": ["https://esm.sh"],
                        "connectDomains": ["https://esm.sh", "wss://ws.example.com"],
                        "frameDomains": ["https://frame.example.com"],
                        "baseUriDomains": ["https://base.example.com"]
                    },
                    "permissions": { "clipboardWrite": {} },
                    "prefersBorder": true
                }}
            }]})),
        ]);
        let mut c = McpClient::new(Box::new(t));
        c.connect().unwrap();
        let u = c.read_resource("ui://x/a.html").unwrap();
        let m = u.meta.expect("_meta.ui 应该留下");
        let csp = m.csp.expect("csp 应该留下");
        assert_eq!(csp.resource_domains, vec!["https://esm.sh"]);
        assert_eq!(
            csp.connect_domains,
            vec!["https://esm.sh", "wss://ws.example.com"]
        );
        assert_eq!(csp.frame_domains, vec!["https://frame.example.com"]);
        assert_eq!(csp.base_uri_domains, vec!["https://base.example.com"]);
        let p = m.permissions.expect("permissions 应该留下");
        assert!(p.clipboard_write, "键存在 ⇒ 要这个权限");
        assert!(!p.camera && !p.microphone && !p.geolocation);
        assert_eq!(m.prefers_border, Some(true));
    }

    /// 形状不对的 meta 字段各自丢（警告），**不甩掉整份资源**。
    #[test]
    fn ui_meta_tolerates_bad_shapes() {
        let first = json!({
            "_meta": { "ui": {
                "csp": { "resourceDomains": "esm.sh", "connectDomains": ["https://esm.sh", 42] },
                "permissions": "yes",
                "prefersBorder": "maybe"
            }}
        });
        let m = ui_meta_of(&first).expect("ui 是对象 ⇒ meta 还在");
        let csp = m.csp.expect("csp 是对象 ⇒ 还留着");
        assert!(csp.resource_domains.is_empty(), "非数组 ⇒ 当空");
        assert_eq!(
            csp.connect_domains,
            vec!["https://esm.sh"],
            "非字符串项被过滤"
        );
        assert_eq!(m.permissions, None, "permissions 不是对象 ⇒ 当没声明");
        assert_eq!(m.prefers_border, None, "prefersBorder 不是 bool ⇒ None");

        // `_meta.ui` 自身形状不对 ⇒ 直接 None（不是 panic）
        assert_eq!(ui_meta_of(&json!({ "_meta": { "ui": "x" } })), None);
        assert_eq!(ui_meta_of(&json!({ "_meta": {} })), None);
        assert_eq!(ui_meta_of(&json!({})), None);
    }

    /// ⚠️ 这条测的是**契约**：`call_tool` **原样**返回 `result`，**不加工**。
    ///
    /// 要是有人"顺手拼成字符串"，这里会炸 —— 那是有意的（拼了就丢结构）。
    #[test]
    fn call_tool_returns_result_verbatim() {
        let t = Scripted::new(vec![
            ok(json!({ "protocolVersion": "x", "serverInfo": {} })),
            ok(json!({ "tools": [] })),
            ok(json!({ "resources": [] })),
            ok(json!({ "content": [
                { "type": "text", "text": "Echo: hi" },
                { "type": "image", "data": "BASE64..." }
            ], "structuredContent": { "n": 1 } })),
        ]);
        let mut c = McpClient::new(Box::new(t));
        c.connect().unwrap();
        let out = c.call_tool("echo", json!({"message":"hi"})).unwrap();
        // 块数组**原样**在（没被拼成字符串）
        assert_eq!(out["content"][0]["text"], "Echo: hi");
        assert_eq!(out["content"][1]["type"], "image");
        // 非 content 的字段也**没丢**
        assert_eq!(out["structuredContent"]["n"], 1);
    }

    // ============ `visibility` 解析 ============
    //
    // 守的是「server 声明 → legion 读懂」这一跳。
    // ⚠️ 过滤判据本身在 `ToolDescriptor::is_agent_visible`（`domain/agent.rs`），
    // 那边有独立的单测；这里只测**解析**。

    /// 新写法 `_meta.ui.visibility` ⇒ 读得到。
    #[test]
    fn visibility_new_spelling_is_read() {
        let t = json!({ "_meta": { "ui": { "visibility": ["app"] } } });
        assert_eq!(visibility_of(&t), Some(vec!["app".to_string()]));
    }

    /// 旧写法 `_meta["ui/visibility"]` ⇒ 也读得到（跟 `ui_resource_of` 同一个判据）。
    #[test]
    fn visibility_legacy_spelling_is_read() {
        let t = json!({ "_meta": { "ui/visibility": ["model"] } });
        assert_eq!(visibility_of(&t), Some(vec!["model".to_string()]));
    }

    /// **没声明 ⇒ `None`**，不是 `Some([])`。
    ///
    /// 这两者**含义不同**：`None` = server 没写；`Some([])` = 写了但空。
    /// 排查时「它到底声明了没」必须答得出来。
    #[test]
    fn visibility_absent_is_none_not_empty_vec() {
        let t = json!({ "name": "x" });
        assert_eq!(visibility_of(&t), None);
        let t2 = json!({ "_meta": { "ui": { "resourceUri": "ui://x" } } });
        assert_eq!(visibility_of(&t2), None, "有 ui 但没 visibility ⇒ None");
    }

    /// 形状不对（不是数组）⇒ `None` + 警告，**不 panic、不丢整个清单**。
    ///
    /// 判据同 `ui_resource_of`：一条工具的坏 meta，不该让整个 server 连不上。
    #[test]
    fn visibility_wrong_shape_falls_back_to_none() {
        let t = json!({ "_meta": { "ui": { "visibility": "app" } } });
        assert_eq!(visibility_of(&t), None, "字符串不是数组 ⇒ 当没声明");
        let t2 = json!({ "_meta": { "ui": { "visibility": 42 } } });
        assert_eq!(visibility_of(&t2), None);
    }

    /// 不认识的值**原样保留**（不报错、不丢弃）——
    /// 规范以后可能加新值，那时候不该让整份清单解析失败。
    #[test]
    fn visibility_unknown_values_are_preserved() {
        let t = json!({ "_meta": { "ui": { "visibility": ["model", "user", "future"] } } });
        assert_eq!(
            visibility_of(&t),
            Some(vec![
                "model".to_string(),
                "user".to_string(),
                "future".to_string()
            ]),
            "不认识的值也要留着 —— 丢掉就等于替 server 改声明"
        );
    }

    /// 数组里混了非字符串 ⇒ 跳过那个，其余照收（不整条丢）。
    #[test]
    fn visibility_mixed_array_keeps_strings() {
        let t = json!({ "_meta": { "ui": { "visibility": ["app", 123, null] } } });
        assert_eq!(visibility_of(&t), Some(vec!["app".to_string()]));
    }

    /// ⭐ 端到端：`list_tools` 真把 `visibility` 填进 `ToolDescriptor`。
    ///
    /// 上面六条只测了 `visibility_of()` 这个纯函数；
    /// **这条守的是「接线」** —— 解析函数写对了但忘了在 `list_tools` 里调，
    /// 上面全绿、这里会红。（#140 那类"注释里知道但没接上"的坑）
    #[test]
    fn list_tools_fills_visibility_into_descriptor() {
        // ⚠️ 不调 `connect()` —— 它会额外消耗 initialize / tools/list / resources/list
        // 三条脚本响应（见 `connect` ③）。这条只想验 `list_tools` 的接线。
        let t = Scripted::new(vec![ok(json!({ "tools": [
            { "name": "app_only",  "_meta": { "ui": { "visibility": ["app"] } } },
            { "name": "both",      "_meta": { "ui": { "visibility": ["model","app"] } } },
            { "name": "undeclared" }
        ]}))]);
        let mut c = McpClient::new(Box::new(t));
        let tools = c.list_tools().unwrap();

        assert_eq!(tools.len(), 3);
        assert_eq!(tools[0].visibility, Some(vec!["app".to_string()]));
        assert!(!tools[0].is_agent_visible(), "app-only ⇒ agent 不该看见");
        assert!(tools[1].is_agent_visible(), "含 model ⇒ 可见");
        assert_eq!(tools[2].visibility, None, "没声明 ⇒ None");
        assert!(tools[2].is_agent_visible(), "没声明 ⇒ 可见");
    }

    // ============ `entrypoints` 解析 ============
    //
    // 守的是「server 声明了入口 → legion 读得到」这一跳。
    // 「哪个 type 算入口」是前端的判据（`workbench/catalog.ts`），这里只测解析。

    /// `_meta.ui.entrypoints: [{type:"global"}]` ⇒ 读到 `["global"]`。
    #[test]
    fn entrypoints_global_is_read() {
        let t = json!({ "_meta": { "ui": { "entrypoints": [{ "type": "global" }] } } });
        assert_eq!(entrypoints_of(&t), Some(vec!["global".to_string()]));
    }

    /// 多个 type（`global` + `thread`）按顺序全收。
    #[test]
    fn entrypoints_multiple_types_are_read() {
        let t = json!({
            "_meta": { "ui": { "entrypoints": [{ "type": "global" }, { "type": "thread" }] } }
        });
        assert_eq!(
            entrypoints_of(&t),
            Some(vec!["global".to_string(), "thread".to_string()])
        );
    }

    /// 没声明 ⇒ `None`（不是 `Some([])`）：排查时答得出「它到底写了没写」。
    #[test]
    fn entrypoints_absent_is_none_not_empty_vec() {
        let t = json!({ "name": "x" });
        assert_eq!(entrypoints_of(&t), None);
        let t2 = json!({ "_meta": { "ui": { "resourceUri": "ui://x" } } });
        assert_eq!(entrypoints_of(&t2), None, "有 ui 但没 entrypoints ⇒ None");
    }

    /// 写了空数组 ⇒ `Some([])`（写了但空）：跟「没写」分开。
    #[test]
    fn entrypoints_empty_array_is_some_empty() {
        let t = json!({ "_meta": { "ui": { "entrypoints": [] } } });
        assert_eq!(entrypoints_of(&t), Some(vec![]));
    }

    /// 形状不对（不是数组）⇒ `None` + 警告，不 panic。
    #[test]
    fn entrypoints_wrong_shape_falls_back_to_none() {
        let t = json!({ "_meta": { "ui": { "entrypoints": { "type": "global" } } } });
        assert_eq!(entrypoints_of(&t), None);
        let t2 = json!({ "_meta": { "ui": { "entrypoints": "global" } } });
        assert_eq!(entrypoints_of(&t2), None);
    }

    /// 不认识 / 坏的条目逐个跳过（规范：MUST ignore），其余照收。
    #[test]
    fn entrypoints_malformed_or_unknown_entries_are_skipped() {
        let t = json!({
            "_meta": { "ui": { "entrypoints": [
                { "type": "future" }, { "type": 42 }, "global", { "kind": "x" }, { "type": "thread" }
            ] } }
        });
        assert_eq!(
            entrypoints_of(&t),
            Some(vec!["future".to_string(), "thread".to_string()]),
            "认识的与不认识的字符串 type 都留着；非对象 / type 非字符串的坏条目跳过"
        );
    }

    /// ⭐ 端到端：`list_tools` 真把 `entrypoints` 填进 `ToolDescriptor`。
    #[test]
    fn list_tools_fills_entrypoints_into_descriptor() {
        let t = Scripted::new(vec![ok(json!({ "tools": [
            { "name": "entry", "_meta": { "ui": { "resourceUri": "ui://a", "entrypoints": [{ "type": "global" }] } } },
            { "name": "plain", "_meta": { "ui": { "resourceUri": "ui://a" } } }
        ]}))]);
        let mut c = McpClient::new(Box::new(t));
        let tools = c.list_tools().unwrap();

        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].entrypoints, Some(vec!["global".to_string()]));
        assert_eq!(tools[1].entrypoints, None, "没声明 entrypoints ⇒ None");
    }
}
