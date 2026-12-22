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

// ============ ① 身份 ============

/// ⭐ **一个 agent 是谁** —— 三个固有属性，别的一概不放。
///
/// ## 为什么单独一个类型（issue #222）
///
/// `id` / `home` / `workspace` 是**同一类东西**（都是 agent 的路径/标识属性），
/// 拆成三个位置参数传 ⇒ **必然**会出现「只传了一个」的路径。今天已经出现了：
///
/// - `assemble_*` 只收 `workspace`，于是 `home` 拿不到
/// - `agent_id` 只好塞进 `ChatLogTarget`（**落盘**结构）再借出来
///
/// ⇒ 打包成一个值：**要么全有，要么全没有**，不存在「挑着传」的半截状态。
///
/// ## ⚠️ 边界：只放身份，别放配置
///
/// `config` / `personality` / `workbenches` **不放这里** —— 它们是「怎么配的」，
/// 不是「是谁」。放进来这个类型就变成第二个 [`AgentSpec`] 了。
///
/// 判据：**换掉它 = 换人吗？** 换掉 `id`/`home`/`workspace` 就是换人（或者把人的家搬走），
/// 换掉 `config` 只是改了配置。
///
/// ## ⚠️ `home` ≠ `workspace`（AGENTS.md「本体 ≠ 家」）
///
/// - `home` = **本体**（gnm 记忆 / 配置）—— `~/.legion/profiles/<agent>/`
///   命门，agent 的人格，**不该让 agent 随便动**
/// - `workspace` = **家**（干活的地方）—— `~/Documents/legion_home/workspace/<agent>/`
///   相对路径的基准、`bash` 的 cwd
///
/// 绑成一体 ⇒ `rm -rf *` 直接打在记忆库上。
#[derive(Debug, Clone, PartialEq)]
pub struct AgentIdentity {
    /// agent 标识 = profile 名 = 房间名（1:1，同一个东西）
    pub id: String,
    /// 它的**本体**在哪（gnm 记忆 / 配置）—— `~/.legion/profiles/<agent>/`
    pub home: PathBuf,
    /// ⭐ 它的**家** —— `~/Documents/legion_home/workspace/<agent>/`
    pub workspace: PathBuf,
}

// ============ ② 实例化的输入 ============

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
    /// ⭐ **它是谁** —— `id` / `home` / `workspace` 打包在一起（issue #222）
    ///
    /// ## 为什么打包而不是平铺三个字段
    ///
    /// 平铺的时候，「只传一个」是**可能**的，而**可能就会发生**：
    /// `assemble_*` 只收 `workspace`，于是 `home` 拿不到、
    /// `agent_id` 只好塞进 `ChatLogTarget` 再借出来。
    ///
    /// 打包之后**不存在半截状态**：拿到 `identity` 就是全有。
    ///
    /// ⚠️ 访问器见 [`Self::id`] / [`Self::home`] / [`Self::workspace`] ——
    /// 那三个是**只读转发**，不是第二份存储（单一事实源）。
    identity: AgentIdentity,
    // ⚠️⚠️ 这里**故意没有 `model` 字段** —— #641 删掉的，别再加回来。
    //
    // 以前有一个，注释写的是「它用哪个模型 —— **逻辑名**」，而
    // `agent_cmds` 往里塞的是 profile 里的**真模型名**（`auto/deepseek-flash`）。
    // 于是 `route_name()` 拿真模型名当逻辑名去查表，而表 key 是 agent id
    // ⇒ 永远查不到 ⇒ **配了 model 的 agent 三样配置（model / provider / effort）
    // 全部静默失效**，落回平台默认，不报错、不打日志。
    //
    // 真模型名只有一个归宿：`AgentProfile.model` → `RouteTable`。
    // spec 不需要第三份 —— 见 `route_name()`。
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
    /// ⭐ **git 提交签名用的邮箱** —— 必须是这个 agent 在 Gitea 账号上已验证的那个。
    ///
    /// ## 为什么它在 `AgentSpec` 而不在 `AgentIdentity`
    ///
    /// `AgentIdentity` 自己的文档写着一条边界：「**只放身份，别放配置**」，
    /// 判据是「换掉它 = 换人吗？」。
    ///
    /// 换掉 `git_email` **不换人** —— `pax` 还是 `pax`，只是他对外声明的
    /// 那个外部账号地址变了。所以它跟 `personality` 归一类，不跟 `id`/`home` 归一类。
    ///
    /// ⚠️ `None` = 没配过 ⇒ `bash` 注入回落 `{id}@legion.local`（老行为）。
    /// **不编默认值**（同 `personality: None`）—— 编出来的地址在 Gitea 上
    /// 没有账号认领，提交会静默显示为**未关联**。
    git_email: Option<String>,
    /// ⭐ **凭据库里的用户名**（#848）—— 见 [`AgentProfile::git_username`]。
    /// ⚠️ 不是 Gitea 登录名（见 `AgentProfile::git_username` 那段）。
    git_username: Option<String>,
    /// ⭐ **凭据匹配用的 URL 基**（#848）—— 见 [`AgentProfile::git_remote_base`]。
    git_remote_base: Option<String>,
}

impl AgentSpec {
    /// 造一个 spec。`identity` 是唯一的身份来源，`config`/`workbenches`/… 是「怎么配的」。
    ///
    /// ⚠️ 字段私有 + 这个构造函数 = **不存在「只给了 id 没给 workspace」的半截状态**。
    pub fn new(
        identity: AgentIdentity,
        config: std::path::PathBuf,
        workbenches: Vec<WorkbenchMount>,
        platform_tools: Vec<ToolDescriptor>,
        personality: Option<crate::domain::Personality>,
    ) -> Self {
        Self {
            identity,
            config,
            workbenches,
            platform_tools,
            personality,
            // ⚠️ 默认不配 —— 要用就走 [`Self::with_git_email`]。
            //    把它加成 `new()` 的第六个参数会让所有调用点都得写一下，
            //    而大多数（测试 / 探针）根本不需要它。
            git_email: None,
            git_username: None,
            git_remote_base: None,
        }
    }

    /// ⭐ **带上 git 提交签名邮箱**（`AgentProfile::git_email`）。
    ///
    /// 为什么要单独一个 builder 而不加进 [`Self::new`]：
    /// **加一个能力不该改函数签名** —— 这条纪律在 `AssembleOpts` /
    /// `assemble_streaming_with_refresh` 那里已经写过两遍了。
    ///
    /// ⚠️ 这个值是**外部系统里的事实**（Gitea `email_address.is_activated=1`），
    /// 不是从 `id` / `home` 谁推得出来的东西。别在这里拼一个。
    pub fn with_git_email(mut self, email: impl Into<String>) -> Self {
        self.git_email = Some(email.into());
        self
    }

    /// git 提交签名用的邮箱。
    ///
    /// ⚠️ `None` = **没配过** ⇒ `bash` 回落 `{id}@legion.local`。
    pub fn git_email(&self) -> Option<&str> {
        self.git_email.as_deref()
    }

    /// ⭐ **凭据库里的用户名**（#848）—— 决定 `git credential` 拿谁的凭据。
    ///
    /// ⚠️ 跟 [`Self::git_email`] 不可互推：`pax` ↔ `tckm.paxc` 是两回事。
    /// ⚠️ 也不是 Gitea 登录名 —— 填错的后果是静默借人，不是报错。
    pub fn with_git_username(mut self, username: impl Into<String>) -> Self {
        self.git_username = Some(username.into());
        self
    }

    /// 凭据库里的用户名。`None` / 半配 = 一条 `GIT_CONFIG_*` 都不注 ⇒
    /// **静默借人**（在 result 里 warning，不拦）。不是「push 当场失败」。
    pub fn git_username(&self) -> Option<&str> {
        self.git_username.as_deref()
    }

    /// ⭐ **凭据匹配用的 URL 基**（#848）—— 必须是 insteadOf 改写之后的。
    pub fn with_git_remote_base(mut self, base: impl Into<String>) -> Self {
        self.git_remote_base = Some(base.into());
        self
    }

    /// 凭据匹配用的 URL 基。`None` = 拼不出 host 段名。
    pub fn git_remote_base(&self) -> Option<&str> {
        self.git_remote_base.as_deref()
    }

    /// ⭐ **对话路由的逻辑名** —— **恒等于 agent id**。
    ///
    /// ⚠️ 只给**对话**用。提炼的逻辑名是 `refine_route_name(self.route_name())`，
    /// 由 `local_server::model_routes` 算，**不存**。
    ///
    /// # ⚠️⚠️ 它为什么不再看用户配的模型（#641）
    ///
    /// 以前是 `self.model.as_deref().unwrap_or_else(|| self.id())` —— 想支持
    /// 「用户给 agent 起一个跟 id 不同的逻辑名，两个 agent 共用一条 route」。
    ///
    /// 但那个字段里装的是**真模型名**（`auto/deepseek-flash`），于是：
    ///
    /// ```text
    /// profile.model = "auto/deepseek-flash"
    ///   → 表 = { "adai": { model: "auto/deepseek-flash" } }   ← key 是 agent id
    ///   → 请求里 model 字段 = route_name() = "auto/deepseek-flash"
    ///   → resolve("auto/deepseek-flash") → 表里没有 → 落 Default
    ///   ⇒ provider / model / effort 三样全失效
    /// ```
    ///
    /// 而**没配 model 的 agent 碰巧全对**（退化成 id = 表 key）——
    /// 「配了反而挂，不配反而对」，这是最难查的形状，所以它在很长时间里没被发现。
    ///
    /// 判据：**一个字段只能有一种解释**。`model` 现在纯粹是真模型名，
    /// 逻辑名不再从它推导 —— 想要「两个 agent 共用一条 route」，把它们的
    /// `provider` + `model` 配成一样即可，表里两条 value 相同，效果等价。
    ///
    /// ⚠️ 别把它改回 `unwrap_or_else(|| self.id())` 那种形状 ——
    /// 那正是本条注释记的那个 bug。
    pub fn route_name(&self) -> &str {
        self.id()
    }

    /// agent 标识（= profile 名 = 房间名）。**只读转发**，不是第二份存储。
    pub fn id(&self) -> &str {
        &self.identity.id
    }

    /// 它的**本体**在哪（gnm 记忆 / 配置）。**只读转发**。
    ///
    /// ⚠️ **这不是「家」**（AGENTS.md「本体 ≠ 家」）：
    /// 本体是命门（记忆库 = agent 的人格），**不该让 agent 随便动**；
    /// 家是它干活的地方，见 [`Self::workspace`]。
    pub fn home(&self) -> &std::path::Path {
        &self.identity.home
    }

    /// ⭐ 它的**家**（相对路径基准 / `bash` cwd）。**只读转发**。
    ///
    /// ## 为什么它跟 `home` 分开（2026-10-26 加）
    ///
    /// 因为 `read` / `write` / `bash` 三个工具需要一个「干活的地方」：
    /// · 相对路径的基准
    /// · `bash` 的 cwd
    ///
    /// ⇒ 必须是**家**，不是本体。绑成本体会让 `rm -rf *`
    /// 直接打在记忆库上（那是 agent 的人格，删了就没了）。
    ///
    /// ⚠️ **它不是沙箱** —— agent 仍能 `cd /` 出去。这里只保证
    /// 「默认落在自己家里」，不保证「出不去」（2026-10-26 煊：不做沙箱）。
    pub fn workspace(&self) -> &std::path::Path {
        &self.identity.workspace
    }

    /// 只取身份那三个（给 `assemble_*` 用）。
    pub fn identity(&self) -> &AgentIdentity {
        &self.identity
    }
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
    /// 最早那批工具（`legion_account` / `legion_show`）参数都极简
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

    /// ⭐ 这条工具的图标（2025-11-25 新增，已过安全校验，见 [`crate::domain::mcp::Icon`]）。
    ///
    /// ⚠️ 平台工具**永远空** —— 它们没有图标来源。共用一个类型是 D8 的
    /// 「agent 眼里形状一样」，不是「它们真的一样」。
    #[serde(default, deserialize_with = "crate::domain::mcp::deserialize_icons")]
    pub icons: Vec<crate::domain::mcp::Icon>,

    /// ⭐ 这条工具**给谁用**（MCP Apps 的 `visibility`）。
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
    /// ## ⚠️ 为什么用 `Option` 而不是给个默认值
    ///
    /// `None` = **server 没声明**（等价于 `["model","app"]`），
    /// 跟「声明了 `["model"]`」是**两种不同的输入**，虽然对 agent 的结论相同。
    /// 值层面不区分，就没法在排查时回答「它到底写了没写」。
    ///
    /// ## ⚠️ 平台工具永远 `None`
    ///
    /// 平台工具不走 MCP，没有 `_meta` ⇒ 「没声明」是**事实**，不是占位。
    ///
    /// ⚠️ 这里存**原始字符串**（不做成 enum）：规范以后可能加新值，存成 enum
    /// 会让「不认识的值」变成解析失败 —— 而那**不该**让整份清单丢掉。
    /// 判据只有一条：**含不含 `"model"`**（见 [`Self::is_agent_visible`]）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<Vec<String>>,

    /// ⭐ 这条工具**能不能被用户从宿主 UI 当「入口」直接打开**（MCP Apps 的 `entrypoints`）。
    ///
    /// ## 规范原文（`specification/draft/apps.mdx` §Entrypoints）
    ///
    /// ```text
    /// _meta.ui.entrypoints?: [{ type: "global" | "thread" }]
    /// - A View is normally created when the agent calls its tool. With entrypoints,
    ///   a Server marks a tool whose View the user can also open directly from the Host's own UI.
    /// - Host MUST NOT open as an entrypoint a tool that its Server has not declared as one
    /// - Host MUST ignore an entry whose type it does not support or that is malformed
    /// ```
    ///
    /// ## ⚠️ 这里只存 `type` 字符串（原样，不认识的也留着）
    ///
    /// 规范以后可能加新 type（`"file"` 已预留），存成 enum 会让「不认识的值」
    /// 变成解析失败 —— 那**不该**让整份工具清单丢掉。
    /// 「哪个 type 是宿主支持的」由消费者判（前端 `catalog.ts`）。
    ///
    /// `None` = server 没声明（或没写 `_meta.ui.entrypoints`）⇒ 不是入口。
    /// `Some([])` = 写了但空 / 全是坏条目 ⇒ 也不是入口（但排查时答得出「它写过」）。
    ///
    /// ⚠️ 平台工具永远 `None`（它们没有 `_meta`，也没有界面）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrypoints: Option<Vec<String>>,
}

impl ToolDescriptor {
    /// ⭐ **判据**：这条工具该不该出现在 **agent** 的工具清单里。
    ///
    /// 唯一规则（规范原文）：**`visibility` 里含不含 `"model"`**。
    ///
    /// | `visibility` | agent 可见？ | 为什么 |
    /// |---|---|---|
    /// | `None`（没声明） | ✅ 可见 | 规范默认 `["model","app"]` |
    /// | `Some(["model"])` | ✅ 可见 | 明确给 agent |
    /// | `Some(["app"])` | ❌ **不可见** | 只给界面自己调 |
    /// | `Some([])` | ✅ 可见 | 空数组不含 `model`… **⚠️ 见下** |
    /// | `Some(["model","user"])` | ✅ 可见 | 不认识的值不影响 |
    ///
    /// ## ⚠️ `Some([])` 的取舍（这是个真歧义）
    ///
    /// 严格读规范「不含 `model` 就 MUST NOT 给」，空数组**不含** ⇒ 应当**挡住**。
    /// 但这里**放它过去**，理由：
    ///
    /// - `Some([])` 在实践中几乎不会出现（server 写了但写空，更像 bug 不像意图）
    /// - 挡住它 = **静默少一个工具**，排查成本远高于多给一个
    /// - 多给一个工具顶多让 agent 看见一个调不动的名字（报错可见），
    ///   少给一个则是**能力凭空消失**（没有任何信号）
    ///
    /// ⇒ **宁可多给，不可静默少给。** 这条与「未知值原样保留」同一取向。
    ///
    /// ## ⚠️ 为什么放在 `legion-core` 而不是适配器
    ///
    /// 这是**领域判据**，不是格式转换。放这里 ⇒ 将来不管谁去过滤
    /// （`tools/list` 消费点、`tools/call` 校验、前端），**都调同一个函数**，
    /// 不会长出第二份判据。适配器只负责「在正确的时机调它」。
    pub fn is_agent_visible(&self) -> bool {
        match &self.visibility {
            None => true,
            Some(v) => v.is_empty() || v.iter().any(|s| s == "model"),
        }
    }
}

// ============ ② 进出的形状 ============

/// agent 跑的时候**冒出来**的事件（自下而上）。
///
/// # 三层结构：turn ⊃ iter ⊃（delta / tool）
///
/// 这与上游 `ides_core::AgentEvent` **同构**，不多不少：
///
/// ```text
/// TurnStart{turn_id}
///   IterStart{turn_id, iter}
///     Delta / ThinkingDelta / ToolCall / ToolComplete
///   IterDone{turn_id, iter, has_message, reason}
///   IterStart{turn_id, iter+1}
///   ...
/// Done{turn_id}
/// ```
///
/// ⚠️ **不能压平**（2026-10-26 踩过）：之前用 `mid(turn_id)` 当 `message_id`，
/// 一个 turn 压成一条消息 ⇒ 「跑了几轮」这个信息丢了 ⇒ 前端画不出时间线的
/// 竖线和圆点。顺序信息在 parts[] 里，但**分段信息在 iter 层**，两者不能互替。
///
/// # 形状 = 前端契约（1:1）
///
/// 这 9 个变体跟 `contract.ts` 的 `AgentStreamEvent` **完全对齐**，
/// 字段名也一致（`camelCase` 序列化）⇒ **壳只做纯转发，一个字段都不用改**。
///
/// ⚠️ **2026-10-26 修的一处真 bug**：前端原来写的是 `tool_call` / `tool_result`，
/// 而 serde 这边 `rename_all = "camelCase"` 出的是 `toolCall` / `toolResult`。
/// 这个不一致**一直没暴露**，因为 legion 一个工具都没有 ⇒ 那两个事件从来不发。
/// 现在对齐到 **camelCase**（Rust 侧是被测试钉住的一边）。
///
/// ⇒ 教训：`tests/agent_event_contract.rs` 那条测试名叫「跟前端一致」，
///   其实只验了 Rust 自己。**跨语言的形状，"两边各自自洽" 不等于 "两边对得上"。**
///
/// ## ⚠️ `turn_id` 是谁
///
/// 值是 **`"{agent_id}#{turn_id}"`**（`host.rs` 的 `Mid`）——
/// 上游的 `turn_id` 是**实例内**自增，不全局唯一，所以必须拼上 agent 身份。
/// 前端只要「同一轮的所有事件 turnId 相同」这一个性质。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
// ⚠️⚠️ **两个 rename_all 缺一不可**（2026-10-24 实测踩过）：
//
//   `rename_all`         → 只改变**变体名**（`ToolCall` → `toolCall`）
//   `rename_all_fields`  → 才改变**变体内的字段名**（`turn_id` → `turnId`）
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
    /// 一轮开始（已经收齐输入、正在跑 hook）
    TurnStart { turn_id: String },
    /// 一次迭代开始（= 一次 LLM 调用 + 它要求的工具全部跑完）
    IterStart { turn_id: String, iter: usize },
    /// 正文增量（逐字）
    Delta {
        turn_id: String,
        iter: usize,
        text: String,
    },
    /// 思维链增量（DeepSeek thinking mode 等）
    ///
    /// ⚠️ **单独一个变体，不塞进 `Delta` 加个 `kind` 字段** —— 两者渲染完全不同，
    /// 而且关系是**并列**不是「主+附」：LLM 只思考不回答是常态。
    ThinkingDelta {
        turn_id: String,
        iter: usize,
        text: String,
    },
    /// 它要调一个工具
    ToolCall {
        turn_id: String,
        iter: usize,
        /// 跟 `ToolResult` 配对的**唯一**依据（不是 `name`）
        call_id: String,
        name: String,
        args: String,
    },
    /// 工具回来了（成功 / 失败 / 被中断都发）
    ToolResult {
        turn_id: String,
        iter: usize,
        call_id: String,
        name: String,
        result: String,
        /// `false` = 执行失败 / 未知工具 / 被用户中断
        ok: bool,
        /// 真实耗时（毫秒）。**这个数是真的** —— 叙事化可以演慢，不能编。
        elapsed_ms: u64,
        /// 短原因（超时 / 被中断 / 未知工具）。`ok = true` 时前端不显示。
        detail: String,
    },
    /// 一次迭代结束
    IterDone {
        turn_id: String,
        iter: usize,
        /// 这次迭代**产出 assistant 消息了吗**
        ///
        /// ⚠️ `false` 时前端不该留气泡；但**已经产生的 thinking part 不能删**
        /// （只有思维链时 `has_message` 仍为 true，删了用户什么都看不见）。
        has_message: bool,
        /// 怎么结束的。`None` = 正常收尾（前端**不显示任何提示**）。
        ///
        /// ⚠️ `skip_serializing_if` 不能省：`Option` 默认序列化成 `null`，
        /// 而前端写的是 `endReason?: ...`（可缺席，不是 `| null`）。
        /// 留个 `null` 进去会在 TS 里构成类型违约 —— 虽然有测试跑得过，
        /// 但下一个读代码的人不会知道该按哪个处理。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_reason: Option<IterEndReason>,
    },
    /// 这一轮结束了（含「被用户打断」—— 前端要收尾）
    Done {
        turn_id: String,
        /// 本轮总耗时（毫秒）。由**掐表方**填（legion 的 chatStore 用自己时钟），
        /// 缺席 = 历史消息（没有这个数）⇒ 前端不显示。
        ///
        /// ⚠️ 同样要 `skip_serializing_if`：缺席和 `null` 在前端是两回事
        /// （`elapsedMs?: number` vs `number | null`）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        elapsed_ms: Option<u64>,
        /// **最后一次**模型回复怎么停的（截断 / 被拦截才有值）。
        ///
        /// ⚠️ 跟 [`Self::IterDone::reason`] 是**两个维度**，别混：
        /// `reason` 说「这一轮为什么结束」，这里说「最后一次 LLM 调用为什么停」。
        ///
        /// ⚠️ 必须走这条**实时**通路，不只是落库：否则「实时看得到、刷新就没了」
        /// （2026-10-31 在 `endReason` 上踩过一模一样的坑，见 `history.test.ts`）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_finish: Option<crate::domain::chat::ReplyFinish>,
        /// 本轮 token 用量 + 估算费用（turn 级，跟 `elapsedMs` 同层）。
        ///
        /// ⚠️ 数据来源：router 旁路账本（`usage_ledger::summarize`）—— 按 `agent_id` + 本轮
        /// 起点汇总。缺席 = 这一轮没采到 usage（或老历史）⇒ 前端**不画**，不编 0。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<crate::local_server::usage_ledger::TurnUsage>,
    },
    /// 出错了（内核失败 / LLM 报错 / panic）
    Error { turn_id: String, detail: String },
}

/// 一次迭代**非正常**结束的原因。
///
/// ⚠️ 正常收尾（上游 `TurnEndReason::Completed`）**不在这里** ——
/// 它对应 `IterDone.end_reason = None`，前端不显示任何提示。
/// 「这一轮没有输出」也不能加提示：LLM 感到尴尬就不吐正文，那不是故障。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IterEndReason {
    /// 用户按了 STOP
    Aborted,
    /// 迭代到上限（⚠️ 前端**必须显式提示** —— 否则用户以为它还在想）
    MaxIterations,
    /// 本轮出错中断
    Failed,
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

#[cfg(test)]
mod tool_visibility_tests {
    //! `visibility` 判据的边界。
    //!
    //! ⚠️ **每条「该挡住」都配一条「该放行」** —— 否则一个恒返回 `false` 的
    //! 实现也能让「app-only 被挡住」变绿，等于什么都没验。
    //! （同 #140 / cb96069 那条教训：**不可能失败的断言等于没有断言**。）

    use super::ToolDescriptor;

    /// 造一个只关心 `visibility` 的 descriptor，其余字段给空值。
    fn d(v: Option<Vec<&str>>) -> ToolDescriptor {
        ToolDescriptor {
            icons: vec![],
            name: "t".into(),
            description: None,
            input_schema: None,
            ui_resource: None,
            visibility: v.map(|xs| xs.into_iter().map(str::to_string).collect()),
            entrypoints: None,
        }
    }

    // ============ 该放行的 ============

    /// `None`（server 没声明）⇒ 规范默认 `["model","app"]` ⇒ 可见。
    #[test]
    fn undeclared_is_visible() {
        assert!(d(None).is_agent_visible());
    }

    /// 明确给了 `model` ⇒ 可见。
    #[test]
    fn model_only_is_visible() {
        assert!(d(Some(vec!["model"])).is_agent_visible());
    }

    /// 两个都给 ⇒ 可见。
    #[test]
    fn model_and_app_is_visible() {
        assert!(d(Some(vec!["model", "app"])).is_agent_visible());
    }

    /// 含 `model` 且混了不认识的值 ⇒ 仍可见（未知值不影响判据）。
    #[test]
    fn unknown_values_do_not_block_when_model_present() {
        assert!(d(Some(vec!["model", "user", "future"])).is_agent_visible());
    }

    /// ⭐ `Some([])`（声明了但空）⇒ **放行**。
    ///
    /// 这是**有意的取舍**，严格读规范应当挡住（不含 `model`）。
    /// 理由：挡住 = 能力凭空消失且无信号；放行 = 顶多看见一个调不动的名字。
    /// **宁可多给，不可静默少给。**
    #[test]
    fn empty_vec_is_visible_by_deliberate_choice() {
        assert!(
            d(Some(vec![])).is_agent_visible(),
            "空数组放行 —— 挡住就是静默少工具，排查成本高于多给一个"
        );
    }

    // ============ 该挡住的 ============

    /// `["app"]` ⇒ agent 不该看见（只给界面自己调）。
    #[test]
    fn app_only_is_hidden() {
        assert!(!d(Some(vec!["app"])).is_agent_visible());
    }

    /// 全是 `app` 的复数写法 ⇒ 同样挡住。
    #[test]
    fn app_twice_is_hidden() {
        assert!(!d(Some(vec!["app", "app"])).is_agent_visible());
    }

    /// 只有不认识的值（不含 `model`）⇒ 挡住。
    ///
    /// 取向与「未知值原样保留」一致：**保留是为了排查，不是为了放行**。
    #[test]
    fn unknown_only_is_hidden() {
        assert!(!d(Some(vec!["user", "future"])).is_agent_visible());
    }

    // ============ 序列化契约 ============

    /// `None` 不序列化出去（`skip_serializing_if`）—— 前端不该看见 `visibility: null`。
    /// 而 `Some(["app"])` 必须序列化，否则排查时看不见 server 声明了什么。
    #[test]
    fn none_is_skipped_but_some_is_kept() {
        let v = serde_json::to_value(d(None)).unwrap();
        assert!(
            v.get("visibility").is_none(),
            "None 不该出现 —— 否则前端收到一个死字段"
        );

        let v = serde_json::to_value(d(Some(vec!["app"]))).unwrap();
        assert_eq!(v["visibility"], serde_json::json!(["app"]));
    }

    /// 反序列化时**缺字段**也算 `None`（`#[serde(default)]`）——
    /// 老的聊天记录 / 老的进程间报文不会因为加了字段就解析失败。
    #[test]
    fn missing_field_deserializes_as_none() {
        let t: ToolDescriptor = serde_json::from_value(serde_json::json!({
            "name": "t", "description": null, "inputSchema": null, "uiResource": null
        }))
        .unwrap();
        assert_eq!(t.visibility, None);
        assert_eq!(t.entrypoints, None);
        assert!(t.is_agent_visible());
    }

    /// `entrypoints: None` 不序列化出去（同 `visibility`）—— 前端不该看见 `entrypoints: null`。
    #[test]
    fn entrypoints_none_is_skipped_but_some_is_kept() {
        let d = |eps: Option<Vec<&str>>| ToolDescriptor {
            icons: vec![],
            name: "t".into(),
            description: None,
            input_schema: None,
            ui_resource: None,
            visibility: None,
            entrypoints: eps.map(|xs| xs.into_iter().map(str::to_string).collect()),
        };
        let v = serde_json::to_value(d(None)).unwrap();
        assert!(v.get("entrypoints").is_none());
        let v = serde_json::to_value(d(Some(vec!["global"]))).unwrap();
        assert_eq!(v["entrypoints"], serde_json::json!(["global"]));
    }
}
