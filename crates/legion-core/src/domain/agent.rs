//! **agent 契约** —— legion 跟 agent 之间的约定（D10 说的那个 `AgentHost`）。
//!
//! ## ⭐ 进出口只有两个（煊）
//!
//! > 「简单的来讲就是：其实 agent 这个东西**进出口没你想得那么多**：
//! >  1. **实例化 create** —— 组装并实例化 agent，需要 `config.toml` + home 路径，
//! >     然后把属于它的**工作台注册进去**
//! >  2. **进出（通信层面）** —— 无非是 `agent.run("message")` 拿到返回值，
//! >     回复完事。它的 agent loop / turn 怎么跑、怎么 tool call、跟工作台怎么交互，
//! >     **已经在里面了**。」
//!
//! **话外音（重要）**：legion **不关心 agent 内部怎么跑**。
//! 那是**客人的事**（`ides-core`）—— legion 只认进出口。
//!
//! ## ⚠️ 两个不显眼但要紧的约定
//!
//! ### 一、`run` 的返回值是**终态**，过程走**信号**
//!
//! 终态 = 返回值（`Reply`）；中间过程（逐字、工具调用）= [`AgentEvent`] 经 [`AgentEventSink`] 冒出来。
//!
//! **不是第三个进出口** —— 是 `run` 本身的形状。而且合 D13 的判据：
//! 调用是**自上而下**（我知道找谁）；agent 内部冒出来的增量是**自下而上**（走信号）。
//!
//! ### 二、给 agent 的是「**平台已经连好的工具面**」，不是 URL
//!
//! 这条不能省，否则 D14 的授权表就废了：
//!
//! | 给它的东西 | 后果 |
//! |---|---|
//! | **URL**（让它自己去连） | ❌ 调用**不过平台** ⇒ **授权表拦不住** ⇒ 退回"信任 agent 自觉" |
//! | **已连好的工具面**（进程内直连） | ✅ 调用**过平台** ⇒ 拦得住；正是 D8 的「不做 MCP 封装」 |
//!
//! ⇒ **平台建连接，agent 拿工具面。**（物业管公共设施。）

use std::path::PathBuf;

// ============ ① 实例化的输入 ============

/// 实例化一个 agent 需要什么 —— [`AgentHost::create`] 的输入。
///
/// ## ⚠️ legion **不解析** `config.toml`，只**递路径**
///
/// 因为解析它是**客人的事**（`ides-core` / gNM 的格式），不是合租房的。
/// 跟 D8「profile 发现」一致：**能发现就算胜利**，格式是内核的私事。
///
/// ⇒ 将来换格式 / 加字段，**legion 一行不用改**。
#[derive(Debug, Clone, PartialEq)]
pub struct AgentSpec {
    /// agent 标识 = profile 名 = 房间名（1:1，同一个东西）
    pub id: String,
    /// 它的房间在哪（隔离落点）
    pub home: PathBuf,
    /// 内核的配置文件**路径**（legion 不读它，只递过去）
    pub config: PathBuf,
    /// ⭐ 属于它的工作台 —— **平台已经连好的那份**（见文件头「约定二」）
    pub workbenches: Vec<WorkbenchMount>,
    /// ⭐ **平台自己给它的工具**（D8 的「工具集」）—— 跟 `workbenches` **并列**。
    ///
    /// ## ⚠️ 为什么它跟工作台并列，而不是工作台的一种
    ///
    /// **在 agent 眼里两者形状一样**（都是 `ToolDescriptor`）——
    /// 差别只在**来源与传输**（平台工具集：进程内、免连接；工作台：真 MCP、要连）。
    /// ⇒ 对 agent 来说"能调就行"，它不需要知道这个区分。
    ///
    /// ## 为什么它是**平铺的一列**（不在 `WorkbenchMount` 里）
    ///
    /// 因为平台工具**不属于任何工作台** —— 它是平台自己的。
    /// 塞进工作台会让"工具来源"这个信息糊掉（将来要做审计/授权时就要用）。
    ///
    /// ## ⚠️ 授权表**不管这一列**（D8 准入线）
    ///
    /// 准入线 = **不跨房间** ⇒ 默认给全体 agent 且无害 ⇒ 不必逐条授权。
    /// （工作台是别人写的东西，才进 D14 那张表。）
    ///
    /// ## 谁往里填
    ///
    /// **创建 agent 的人**（= legion 平台）：`PlatformToolset::legion_default()` 的
    /// `tools()` 就是它的默认值。⇒ 加一条平台工具 = 改工具集**一处**，不用动这里。
    pub platform_tools: Vec<ToolDescriptor>,
    /// ⭐ **它的个性底色 + 评价标签** —— 拼 system prompt 用。
    ///
    /// ## ⚠️ 为什么要放进 `AgentSpec`
    ///
    /// spec 的语义是「**创建这个 agent 需要知道的一切**」。个性显然属于它 ——
    /// 没有它，`system_prompt_for()` 就拼不出「你是谁」，只能给一句通用的话。
    ///
    /// ⚠️ `None` = **从没设定过**（老 profile 没 legion.toml），
    /// prompt 里就**不提个性这一段** —— **不要编一组默认值**
    /// （那等于平台替它决定「你是谁」）。
    pub personality: Option<crate::domain::Personality>,
}

/// 挂给一个 agent 的一个工作台。
///
/// ⚠️ 它**不是**"一个 server 地址"，是**平台已经建好连接**之后交给 agent 的工具面。
#[derive(Debug, Clone, PartialEq)]
pub struct WorkbenchMount {
    /// 工作台 id = 它的名字（重名不允许装 —— D14 的防呆）
    pub id: String,
    /// 显示名
    pub name: String,
    /// 它的工具面（形状照 MCP 那套 —— D8：「能省掉的是传输，省不掉的是形状」）
    pub tools: Vec<ToolDescriptor>,
}

/// 一条工具的形状。
///
/// 判据（D8）：工具名 / 说明 / 参数 schema **必须保留** —— agent 靠它决定调不调。
///
/// ⚠️ `Serialize` 是给 **IPC 用的**：前端要列出平台工具（`listPlatformTools`），
/// 而它是**消费者、不是定义者** —— 所以形状得能过线。
///
/// ⚠️ **没有 `Eq`**（2026-10-21）：`input_schema` 是 `serde_json::Value`，
/// 里面可能有浮点数，而 `f64` 不实现 `Eq` ⇒ 只能到 `PartialEq`。
/// 查过了：没有任何地方把它当 `HashMap`/`HashSet` 的键，也没有结构要求 `Eq`。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDescriptor {
    pub name: String,
    pub description: Option<String>,
    /// ⭐ 参数 schema（**JSON Schema**，跟 MCP 的 `inputSchema` 同一个形状）。
    ///
    /// ## 为什么必须有（2026-10-21 加的）
    ///
    /// 前面三个工具（`legion_theme` / `legion_account` / `legion_show`）参数都极简
    /// （空参、一个 `mode`、一个 `path`），所以曾经只有 `description` 靠文字描述参数。
    ///
    /// **todo 这套不行**：`legion_todo_update` 有 7 个可选参数，
    /// 靠 description 写参数表 ⇒ agent 迟早传错（拼错名字 / 类型错 / 该给的没给）。
    ///
    /// > **能靠结构约束的，别靠文字。** 参数表是结构，description 是散文 ——
    /// > 散文能表达"大概"，schema 能保证"必须是这个"。
    ///
    /// ## 形状
    ///
    /// ```jsonc
    /// {
    ///   "type": "object",
    ///   "properties": {
    ///     "id": { "type": "string", "description": "改哪一条" }
    ///   },
    ///   "required": ["id"]
    /// }
    /// ```
    ///
    /// ⚠️ 平台工具**也要填** —— 虽然它不走 MCP 传输，但**形状照 MCP**
    /// （D8：「省掉的是传输，省不掉的是形状」）。
    pub input_schema: Option<serde_json::Value>,
    /// ⭐ 这条工具**带界面**时，界面的 `ui://` 地址（**MCP App** 的入口）。
    ///
    /// ## 为什么在这一格上（而不是另起一张表）
    ///
    /// 因为"是不是工作台"**是工具的属性**（D8：有 UI + 标记 = 工作台）。
    /// 另起一张 map 就等于**两份真相**（工具改了、表忘了改）。
    ///
    /// ## 从哪来
    ///
    /// `tools/list` 每条工具的 `_meta` 里，**两种写法都要认**：
    /// - `_meta.ui.resourceUri`（新）
    /// - `_meta["ui/resourceUri"]`（旧）
    ///
    /// ⚠️ 这是照抄官方 `getToolUiResourceUri`（ext-apps）的行为，不是猜的。
    /// 它同时还要求**必须以 `ui://` 开头** —— 不满足算**错**（官方直接 throw）。
    ///
    /// ⚠️ 平台工具**永远 `None`**（它们没有界面）—— 共用一个类型是 D8 的
    /// 「agent 眼里形状一样」，不是"它们真的一样"。
    pub ui_resource: Option<String>,
}

// ============ ② 进出的形状 ============

/// agent 跑的时候**冒出来**的事件（自下而上）。
///
/// # ⚠️ 2026-10-24 改：从「4 个过程事件 + 返回值终态」改成「6 个事件含终态」
///
/// **为什么改**（煊一句话点破）：
///
/// > webui 发消息 → agent run → ides-core runtime submit，**不需要阻塞**，
/// > 因为我们**不需要等 turn end** —— agent runtime 是事件驱动的。
///
/// 旧设计（终态走 `run` 的返回值）**强制调用方阻塞等到结束**。
/// 而 `ides_core::AgentRuntime::submit` 明确写着「**立刻返回，不等回复**」，
/// 事件从 `Arc<dyn EventSink>`（`Send + Sync`）出 —— 上游本来就是事件驱动的。
///
/// ⇒ 我们照抄上游的形状，而不是把它压成同步。
///
/// # 形状 = 前端契约（1:1）
///
/// 这 6 个变体跟 `contract.ts` 的 `AgentStreamEvent` **完全对齐**，
/// 字段名也一致（`camelCase` 序列化）⇒ **壳只做纯转发，一个字段都不用改**。
///
/// ## ⚠️ `message_id` 是谁
///
/// 现在用 **`turn_id` 派生**（`"{agent_id}#{turn_id}"`）—— 前端只要「同一条消息的
/// 所有事件 id 相同」这一个性质，不关心它长什么样。
/// 将来真要全局唯一，改派生规则即可，契约不动。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
// ⚠️⚠️ **两个 rename_all 缺一不可**（2026-10-24 实测踩过）：
//
//   `rename_all`         → 只改变**变体名**（`Start` → `start`）
//   `rename_all_fields`  → 才改变**变体内的字段名**（`message_id` → `messageId`）
//
// 只写第一个的后果（实测，不是推测）：
//
//   序列化出来是 {"type":"start","message_id":"adai#1"}
//   而前端读的是 `e.messageId` ⇒ **永远是 undefined**
//   ⇒ 每条 AI 消息的 key 都是 undefined
//   ⇒ 第 1 条能显示（只有一条，Svelte 不查重）
//   ⇒ 第 2 条 **duplicate key** ⇒ Svelte 整个渲染崩掉，界面像"没回复"
//
// ⚠️ 这个错 **TS 抓不到、Rust 也不报错**（两个语言各自都自洽）——
//    只有真的跑起来才会暴露。所以下面用 `序列化形状钉住契约` 那组测试守住它。
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AgentEvent {
    /// 一轮开始了
    Start { message_id: String },
    /// 又吐了一小段（逐字）
    Delta { message_id: String, text: String },
    /// 它要调一个工具
    ToolCall {
        message_id: String,
        /// 跟 `ToolResult` 配对的**唯一**依据（不是 `name`）
        call_id: String,
        name: String,
        args: String,
    },
    /// 工具回来了
    ToolResult {
        message_id: String,
        call_id: String,
        name: String,
        result: String,
    },
    /// 这一轮**正常**结束了（含「被用户打断」—— 前端要收尾）
    Done { message_id: String },
    /// 出错了（内核失败 / LLM 报错 / panic）
    Error { message_id: String, detail: String },
}

// （`AgentEventSink` 是 trait，放 `ports.rs` —— 跟 `AgentHost` 一起。）

/// agent 契约上的错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    /// 没有这个 agent（没创建过 / 已经没了）
    NoSuchAgent(String),
    /// 内核自己失败（起不来 / 跑崩了）—— 细节是它给的
    Kernel(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSuchAgent(id) => write!(f, "没有这个 agent：{id}"),
            Self::Kernel(why) => write!(f, "agent 内核失败：{why}"),
        }
    }
}

impl std::error::Error for HostError {}
