//! legion 侧的工具**执行体**。
//!
//! # 分工（别搞混）
//!
//! | 谁 | 管什么 | 在哪 |
//! |---|---|---|
//! | **声明**（名字 / 说明 / schema） | 平台 | `legion_core::PlatformToolset` |
//! | **执行体** | 适配层 | **本文件** |
//!
//! ⚠️ **声明不许在这里抄第二份。** 本文件从 `PlatformToolset` 读，读不到就 panic ——
//! 一个工具的描述若有两处写法，迟早变成「模型看到的说明和实际行为不一致」。
//!
//! # ⚠️ `legion_theme` 已于 2026-11-13 删除（issue #453）
//!
//! 它曾经住在本文件里，是**样板工具**：为了让 `ToolStart` / `ToolComplete`
//! 事件真的跑起来（验证多 iter 的时间线），不是为了提供真能力。
//!
//! 为什么删：
//!
//! - 权威主题状态住在前端（DOM / localStorage），而执行体在 Rust
//!   ⇒ **Rust 拿不到 DOM**，它只能写自己一个进程内的 `RwLock`（不落盘）
//! - 但它的 description 写着「跟人在设置界面上点的是同一个实现」
//!   ⇒ **让 agent 以为改成功了**（实际返回值里才有「界面不会跟着变」的警告）
//! - 主题在设置→外观页已有完整入口，agent 不需要这个能力
//!
//! ⚠️ 要恢复的话，**先接上 Rust → 前端的反向通道**，别再把镜像版搬回来。
//!    注意本文件顶部的判据仍然成立：**声明不许在这里抄第二份** —— 声明在
//!    `legion_core::PlatformToolset`，这里只放执行体。

use std::sync::Arc;

use ides_core::tool::ToolSpec;
use legion_core::PlatformToolset;

/// 从平台声明里取一个工具的 spec（**单一事实源**）。
///
/// ⚠️ 找不到就 panic：那说明名字拼错了，或者 `PlatformToolset` 里真的没有 ——
/// 两种情况都该在启动时炸，而不是让 agent 面对一个没有说明的工具。
pub(crate) fn platform_spec(name: &str) -> ToolSpec {
    let set = PlatformToolset::legion_default();
    let d = set
        .tools()
        .iter()
        .find(|t| t.name == name)
        .unwrap_or_else(|| {
            let have: Vec<&str> = set.tools().iter().map(|t| t.name.as_str()).collect();
            panic!("平台工具集里没有 `{name}`，有的是：{have:?}")
        });

    ToolSpec {
        name: d.name.clone(),
        description: d.description.clone().unwrap_or_default(),
        // schema 原样转成字符串（内核不解析、直接喂 LLM）
        parameters: d
            .input_schema
            .as_ref()
            .map(|s| s.to_string())
            .unwrap_or_else(|| r#"{"type":"object","properties":{}}"#.to_string()),
    }
}

/// 构造一个 agent 的工具集**需要什么**。
///
/// # 为什么不是「再加一个参数」（issue #222 第 1 步，2026-11-07）
///
/// [`crate::scope::LegionScope`] 的模块文档早就写下了判据：
/// 「再加一个参数就要收成结构体」—— 理由是 `legion_toolset(workspace, db, agent_id, …)`
/// 里一旦出现**同类型邻参，传反了编译不报错**。
///
/// 但过去每次遇到都**各自新造一个结构**（`LegionScope` / `WorkbenchBinding`），
/// 然后把它们**平铺回签名** —— 于是又长出
/// `legion_toolset_with_workbenches(scope, workbenches)`：
/// 每加一个能力，就多一个 `_with_xxx` 变体或一个参数。
///
/// ⭐ **判据：加一个能力，不该改函数签名。**
///
/// # 下一个能力往哪加
///
/// **memory 工具**（agent 要查自己的记忆）—— 加一个字段：
///
/// ```text
/// pub memory: Option<Arc<dyn MemoryQuery>>,
/// ```
///
/// ⚠️ 类型是 **`MemoryQuery`（只读视图）**，不是 `GnmMemory`（有写能力）。
/// 工具能写记忆 = agent 能改自己的人格，那是产品语义级的事；
/// 要开放就**显式**加第二个字段，别靠「反正拿到的是 `GnmMemory`」悄悄放开。
///
/// 加完**调用点一行都不用改**（`ToolDeps::new(scope)` 里补个 `None` 即可），
/// 只有 [`legion_toolset`] 内部多一行 `set.add(...)`。
pub struct ToolDeps {
    /// 这个 agent 的域信息（workspace / home / db / agent_id / mcp）
    pub scope: crate::scope::LegionScope,
    /// 挂了哪些工作台 + 怎么调到它们（`None` = 没挂）
    pub workbenches: Option<crate::workbench_tool::WorkbenchBinding>,
    /// ⭐ **这个 agent 的记忆（只读视图）** —— `None` = 没接记忆（测试 / 探针）。
    ///
    /// ## 为什么是 `LegionMemoryView` 而不是 `Arc<GnmMemory>`
    ///
    /// 工具能写记忆 = agent 能改自己的人格，那是**产品语义级**的事。
    /// 所以这里收窄成**只读视图**（详见 [`crate::memory_view`]）。
    ///
    /// ⚠️ **不要**为了方便把它换成 `Arc<GnmMemory>` —— 那等于把
    /// `append_rem` / `write_self` 一起交给 agent。
    ///
    /// ## `None` 的语义
    ///
    /// | 情况 | 结果 |
    /// |---|---|
    /// | 生产（`assemble_*` 装配进去了） | 三个记忆工具都在 |
    /// | 测试 / `ToolDeps::new(scope)` | **不装记忆工具** |
    ///
    /// ⚠️ 「不装」而不是「装一个调不通的空壳」—— 后者会让 agent 反复试错
    /// （同 `legion_mcp` 那条判据）。
    /// ⭐ **联网搜索的开关状态**（#855）—— `None` = 这个环境没有开关（测试 / 探针）。
    ///
    /// ## 为什么 `None` 就不装
    ///
    /// 跟 `legion_mcp` / 记忆三件套同一条判据：**没有开关却把工具装上**，
    /// agent 会一直搜、每搜一次花用户的钱，而没有任何东西能拦住它
    /// （turn 边界的 hook 也据 `None` 不装）。
    ///
    /// ## 跟 hook 的关系
    ///
    /// 这里传的 `Arc` 必须跟 [`crate::capability_sync::CapabilitySyncHook`]
    /// 持的是**同一个**（装配处 clone 一下）—— 否则 hook 看到的开关跟工具不是同一份状态
    /// （单轮计数 2026-12-28 已取消，这里不再有计数器）。
    pub websearch: Option<Arc<crate::websearch_tool::WebSearchRuntime>>,
    /// ⭐ **专业数据集**（#867）—— `None` = 不装 `legion-datapro`。
    ///
    /// 判据与 `websearch` **完全一样**：没有开关就把工具装上 ⇒ agent 会一直查、
    /// 每查一次花 1 积分（0.024 元），而没有任何东西能拦住它。
    ///
    /// ⚠️ **`Arc` 必须与 `CapabilitySyncHook` 持的是同一个** —— 否则 hook 清零的是另一个计数器，
    /// 结果就是「上一轮用完了 2 次，这一轮一次都查不了」。
    pub datapro: Option<Arc<crate::datapro_tool::DataproRuntime>>,
    /// ⭐ **媒体三件套**（#1490）—— `None` = 不装 `legion-asr` / `legion-tts` / `legion-ocr`。
    ///
    /// 判据与上两个**完全一样**：没有开关就装工具 ⇒ agent 会一直调，
    /// 每次扣积分（OCR 一次可能上百积分），而没有任何东西能拦住它。
    ///
    /// ⚠️ **三个工具共一个 runtime、一个开关，但三个计数器**
    /// （见 `media_common::MediaRuntime` 的那张表）。
    ///
    /// ⚠️ 同样：`Arc` 必须与 `CapabilitySyncHook` 持的是**同一个** ——
    /// 否则 hook 清的是另一个计数器（「上一轮用完了 3 次，这一轮一次都合不了」）。
    pub media: Option<Arc<crate::media_common::MediaRuntime>>,
    /// 本模块不装的记忆（只读视图）—— `None` = 不装。
    pub memory: Option<crate::memory_view::LegionMemoryView>,
    /// ⭐ **界面那边的展示口**（2026-11-23）—— `None` = 这个环境没界面。
    ///
    /// ## 它管的是 HTML 那一条（`ShowMode::Embedded`）
    ///
    /// core 那条路**不开任何窗口** —— 它只把结果说清（`mode: embedded`）。
    /// 「用户真能看见」全靠这个 trait 的实现方。
    ///
    /// ⚠️ **跟 `events` 是两回事**：那个是「agent 跑去哪了」的事件流
    /// （前端得先开着那个 agent 的聊天才收得到）；这个是**动作指令**
    /// （「把右栏打开看这份」）。添在一个流里会让「用户没开聊天时展示静默丢掉」。
    ///
    /// ## `None` 的语义
    ///
    /// | 情况 | 结果 |
    /// |---|---|
    /// | 生产（`assemble_*` 装上了） | HTML 展示 → 右栏自动打开 |
    /// | 测试 / `ToolDeps::new(scope)` | HTML 展示 → 工具返回**「这个环境没有界面」**（不假装成功） |
    pub docs: Option<Arc<dyn legion_core::document::DocPresenter>>,
    /// ⭐ **本轮起点**（`turn_origin.rs`）—— `None` = 这个环境没有 collector
    /// （测试 / 探针），那时 `send_msg` 会如实说「不知道这一轮是谁起的」。
    ///
    /// ## 为什么走 `ToolDeps` 而不是直接给 `LegionSendMsgTool::new` 加参数
    ///
    /// 同 `websearch` / `datapro`：`Tool::call` 拿不到 turn 上下文，所以这个
    /// `Arc` 必须在**装配时**绑进执行体，而且必须跟两个 hook 持的是**同一个**。
    /// 装配点只有一个（`assembly.rs`），漏传就是「工具读的槽没人写」。
    pub turn_origin: Option<Arc<crate::turn_origin::TurnOriginRuntime>>,
    /// ⭐ **「todo 的数据变了」怎么告诉界面**（2026-12-03 阶段三补）——
    /// `None` = 这个环境没界面（测试 / 探针 / 命令行）。
    ///
    /// ## 为什么必须有这一格
    ///
    /// 9 条 todo 写工具在 `legion-ides` 里跑，`AppHandle` 是 tauri 的类型，
    /// 这里结构上拿不到。而 **agent 改了数据、用户正开着面板时不会自己刷** ——
    /// 同一个缺口 `legion_show` 也走过一次（见 `docs` 那一格）。
    ///
    /// ## `None` 的语义
    ///
    /// | 情况 | 结果 |
    /// |---|---|
    /// | 生产（`with_todo_notifier` 接上） | agent 一写 → 前端收到 `domain:changed(todo, agent)` → 面板自己刷 |
    /// | 测试 / `ToolDeps::new(scope)` | 照旧写库，**不发事件**（无头环境本来就没人看） |
    ///
    /// ⚠️ `None` **不是错**（无头环境合法）；但生产漏接就是「agent 说加了、用户看不见」。
    /// 那条由 `tests/todo_notify_wire.rs` 的接线断言守着（它跑真装配链）。
    pub todo_notify: Option<Arc<dyn crate::todo_tool::TodoNotifier>>,
    /// ⭐ **agent 管理**（2026-12-07）—— `None` = 这个环境没有「管伙伴」的能力
    /// （测试 / 探针 / 命令行），`legion_agent_*` 四条**一条都不装**。
    ///
    /// ## ⚠️⚠️ 它推翻了 D8 的「分配不是工具」
    ///
    /// 原来创建 / 删除 / 改 agent 只有界面能调（`main.rs` 那几条 `#[tauri::command]`），
    /// 注释写着「**不要顺手把它注册进 PlatformToolset —— agent 结构上不该能删掉同伴**」。
    /// 2026-12-07 用户改了这个边界：**agent 要能管伙伴**。
    ///
    /// 但**结构性保险不拆**：没给这个字段的装配点，工具面里压根没有那四条 ——
    /// 「谁能管」由装配层回答（给不给），不是执行体里按 id 判。
    ///
    /// ## 为什么必须是壳那边的实现
    ///
    /// 「建一个 agent」不只是写目录：还要**重载路由表**（#654，不然新人发不出消息）、
    /// 写组织收尾（#1102）、通知界面刷新。那三件都在壳里（`AppHandle` / 全局路由表），
    /// `legion-core` 不碰 tauri ⇒ 只能倒过来走 port。
    pub agent_admin: Option<Arc<dyn legion_core::ports::AgentAdmin>>,
    /// ⭐ **「闹钟的数据变了」怎么告诉界面**（2026-12-08）—— `None` = 这个环境没界面。
    ///
    /// ## 为什么必须有这一格
    ///
    /// 跟 `todo_notify` 同一个缺口，只是对象换成闹钟面板：4 条 `legion_schedule_*`
    /// 在 `legion-ides` 里跑，`AppHandle` 是 tauri 的类型，这里结构上拿不到。
    /// 而面板只在 `onMount` 里刷一次 ⇒ **agent 建了一个闹钟，用户开着的面板纹丝不动**。
    ///
    /// ⚠️ `None` **不是错**（无头环境合法）；生产漏接才是「agent 说建了、用户看不见」。
    pub schedule_notify: Option<Arc<dyn crate::schedule_tool::ScheduleNotifier>>,
    /// ⭐ **MCP server 清单变了通知界面**（#1691）—— `None` = 无界面 / 测试。
    ///
    /// 跟 `todo_notify` 同一个缺口：agent 用 `legion_mcp install/remove` 装完，
    /// 右栏启动台的源 `mcpStore.installed` 不刷就看不到新入口。
    pub mcp_notify: Option<Arc<dyn crate::mcp_manager_tool::McpChangedNotifier>>,
    /// ⭐ agent 开浏览器后通知界面开投屏口（A 方案）。`None` = 无界面 / 测试。
    pub browser_notify: Option<Arc<dyn crate::browser_tool_ex::BrowserOpenNotifier>>,
}

impl ToolDeps {
    /// 最常用：只有 scope，没挂工作台、也没接记忆。
    pub fn new(scope: crate::scope::LegionScope) -> Self {
        Self {
            scope,
            workbenches: None,
            websearch: None,
            datapro: None,
            media: None,
            memory: None,
            docs: None,
            turn_origin: None,
            todo_notify: None,
            agent_admin: None,
            schedule_notify: None,
            mcp_notify: None,
            browser_notify: None,
        }
    }

    /// ⭐ 接上「todo 改完通知界面」那个口（2026-12-03 阶段三）。
    ///
    /// ⚠️ 跟 `with_docs` 完全同构 —— 那里漏一行，`legion_show` 就只会
    /// 返回「这个环境没有界面」；这里漏一行，**工具全部正常工作、一条事件不发**，
    /// 而用户那边看到的是「agent 说它加了，面板上就是没有」——
    /// 后者更难查（工具没报错、库也真写进去了）。
    pub fn with_todo_notify(mut self, notifier: Arc<dyn crate::todo_tool::TodoNotifier>) -> Self {
        self.todo_notify = Some(notifier);
        self
    }

    /// ⭐ 接上「开浏览器后让界面开投屏口」那个口（A 方案）。
    ///
    /// ⚠️ 跟 `with_todo_notify` 同构：漏了这行，浏览器照开、agent 照旧成功，
    ///    只是右栏不自动亮出投屏 —— 用户看不到 agent 在浏览器里做什么。
    pub fn with_browser_notify(
        mut self,
        notifier: Arc<dyn crate::browser_tool_ex::BrowserOpenNotifier>,
    ) -> Self {
        self.browser_notify = Some(notifier);
        self
    }

    /// 接上 agent 管理（工具侧）。`None`（默认）⇒ 不装那四条。
    pub fn with_agent_admin(mut self, admin: Arc<dyn legion_core::ports::AgentAdmin>) -> Self {
        self.agent_admin = Some(admin);
        self
    }

    /// ⭐ 接上「闹钟改完通知界面」那个口（2026-12-08）。
    ///
    /// ⚠️ 跟 `with_todo_notify` 完全同构 —— 那里漏一行，就是
    /// 「agent 说它建了，面板上就是没有」。
    pub fn with_schedule_notify(
        mut self,
        notifier: Arc<dyn crate::schedule_tool::ScheduleNotifier>,
    ) -> Self {
        self.schedule_notify = Some(notifier);
        self
    }

    /// ⭐ 接上「MCP 清单变了通知界面」那个口（#1691）。
    ///
    /// ⚠️ 跟 `with_todo_notify` 完全同构：漏了这行，`legion_mcp install/remove`
    /// 照旧成功、配置照旧落盘，只是用户开着的右栏启动台不出现新入口。
    pub fn with_mcp_notify(
        mut self,
        notifier: Arc<dyn crate::mcp_manager_tool::McpChangedNotifier>,
    ) -> Self {
        self.mcp_notify = Some(notifier);
        self
    }

    /// ⭐ 接上「用户界面」那个展示口（2026-11-23）—— 装 `legion_show` 的 HTML 那条路。
    ///
    /// ⚠️ **不是测错漏**：不装的话 `legion_show({path: "x.html"})` 会如实返回
    /// 「这个环境没有界面可以展示」—— 那是**对的**（无头环境），不是静默失败。
    /// 但生产漏装就会变成「agent 说展了，用户什么都没看见」。
    pub fn with_docs(mut self, presenter: Arc<dyn legion_core::document::DocPresenter>) -> Self {
        self.docs = Some(presenter);
        self
    }

    /// ⭐ 接上网联搜索（#855）—— 装 `legion-websearch`。
    ///
    /// ⚠️ **装上 ≠ 能用**：真正能不能用由 turn 边界的 hook 按输入框那个开关决定
    /// （`capability_sync.rs`）。这里装上是为了让「声明 ↔ 执行体」的对账过得去
    /// （`tests/toolset_coverage.rs`）—— 没执行体的声明才是真病（#105）。
    pub fn with_websearch(mut self, runtime: Arc<crate::websearch_tool::WebSearchRuntime>) -> Self {
        self.websearch = Some(runtime);
        self
    }

    /// ⭐ 接上专业数据集（#867）—— 装 `legion-datapro`。
    ///
    /// ⚠️ **装上 ≠ 能用**：能不能用由 turn 边界那个**共享** hook 按输入框开关决定
    /// （`capability_sync.rs`）。这里装上是为了让「声明 ↔ 执行体」的对账过得去
    /// （`tests/toolset_coverage.rs`）。
    pub fn with_datapro(mut self, runtime: Arc<crate::datapro_tool::DataproRuntime>) -> Self {
        self.datapro = Some(runtime);
        self
    }

    /// ⭐ 接上媒体三件套（#1490）—— 装 `legion-asr` / `legion-tts` / `legion-ocr`。
    ///
    /// ⚠️ **装上 ≠ 能用**：能不能用由 turn 边界的 hook 按开关决定
    /// （`capability_sync.rs`，跟 websearch / datapro 同一个 hook）。
    /// 这里装上是为了让「声明 ↔ 执行体」的对账过得去（`toolset_coverage.rs`）。
    pub fn with_media(mut self, runtime: Arc<crate::media_common::MediaRuntime>) -> Self {
        self.media = Some(runtime);
        self
    }

    /// ⭐ 接上「本轮起点」（`turn_origin.rs`）。
    ///
    /// ⚠️ **必须是跟两个 hook 同一个 `Arc`** —— 传两份就变成「hook 写了一个槽、
    /// 工具读的是另一个」，两边永远对不上（同 `WebSearchRuntime` 那条判据）。
    pub fn with_turn_origin(mut self, runtime: Arc<crate::turn_origin::TurnOriginRuntime>) -> Self {
        self.turn_origin = Some(runtime);
        self
    }

    /// 挂上工作台。
    pub fn with_workbenches(mut self, binding: crate::workbench_tool::WorkbenchBinding) -> Self {
        self.workbenches = Some(binding);
        self
    }

    /// ⭐ 接上记忆（只读视图）—— 装 `recall_memory` / `read_memory` / `memory_status`。
    pub fn with_memory(mut self, memory: crate::memory_view::LegionMemoryView) -> Self {
        self.memory = Some(memory);
        self
    }
}

/// 造一个「legion 内置平台工具集」的 `ToolSet`（带执行体）。
///
/// # ⚠️ 为什么需要 `scope`
///
/// `Tool::call(&self, arguments)` **拿不到 turn 上下文** ⇒ 「这个 agent 的家在哪」
/// 必须在**构造时绑死**。所以每个 agent 一份实例，不是全局共享一份。
///
/// ⭐ 这不是「跨房间」：绑了 scope 之后，每个人拿到的是**自己房间里的一份**
/// （D8 准入线「不跨房间」因此没破）。
///
/// # 装了哪些
///
/// | 工具 | 需要 scope | 说明 |
/// |---|---|---|
/// | `legion_account` | ❌ | 账户是**用户**的，全体共用 ⇒ 不跨房间 |
/// | `legion_show` | ❌ | `document::show` 自己管副本根目录 |
/// | `legion_audit` / `_detail` | ✅ | 「往哪个库查自己的流水」 |
/// | `read` / `write` / `bash` / `edit` | ✅ | 相对路径基准 + bash 的 cwd |
///
/// ⚠️ 加新工具 = 这里多 `add` 一条 + `PlatformToolset` 里多一条声明。
/// **声明不许在这里抄第二份**（`platform_spec` 会去平台集里取）。
///
/// # ⚠️⚠️ 这条函数是「声明 ↔ 执行体」的唯一对账点
///
/// 2026-10-28 之前 `legion_account` / `legion_show` **只在 `PlatformToolset` 里有声明**，
/// 这里没 `add` —— agent 看得到说明、调就失败（issue #105）。
///
/// ⇒ 判据：**声明数 == `legion_toolset()` 里的 add 数**。
/// 多了少了都是病。`tests/toolset_coverage.rs` 把这条钉死，
/// `examples/list_toolset.rs` 手验时也会喊。
///
/// # 工作台工具（来自 MCP server）
///
/// 工作台的「声明」**不在 `PlatformToolset` 里** —— 它们来自 MCP server
/// 运行时返回的 `tools/list`。所以那套「声明 ↔ 执行体」对账**管不到它们**，
/// 硬塞进去会让 `every_executor_has_a_declaration` 误报。
/// 工作台的对账在 [`crate::workbench_tool::WorkbenchTool::from_mount`] 那一层
/// （mount 里的工具数 → 减掉 app-only → 剩下的都有执行体，且是同构映射）。
///
/// # 命名冲突
///
/// 工具名会带 `<server>__` 前缀（见 [`crate::workbench_tool::NAME_SEP`]）。
///
/// ## 工作台之间：**清洗之后会撞**（#892）
///
/// LLM 侧名字要过滤成 `^[a-zA-Z0-9_-]+$`，而过滤是**有损**的
/// ⇒ `luigi.weixin` 与短名 `luigi_weixin` 拼出同一个名字。
/// 而 `ToolSet::add` 是同名静默替换 ⇒ 必须过 [`crate::workbench_tool::dedupe_names`]
/// 当场守一下（撞了报错 + 后一个不装）。
///
/// ## 跟平台工具之间：**仍然不处理**
///
/// 如果某个 server 恰好叫 `legion`、工具有个 `account`，就会跟 `legion_account` 冲突。
/// 这种事用户自己能看到，且现在没发生过 —— **别为没发生的事先造机制**（#147 的教训）。
/// ⚠️ 两者区别在于：前者是**平台自己弄丢的信息**（用户看不到），后者用户看得到。
pub fn legion_toolset(deps: ToolDeps) -> ides_core::tool::ToolSet {
    let ToolDeps {
        scope,
        workbenches,
        websearch,
        datapro,
        media,
        memory,
        docs,
        turn_origin,
        todo_notify,
        agent_admin,
        schedule_notify,
        mcp_notify,
        browser_notify,
    } = deps;
    let set = ides_core::tool::ToolSet::new();
    // 账户信息：只读，给全体 agent（用户一个账号）
    set.add(Arc::new(crate::account_tool::LegionAccountTool::new()));
    // 展示文档给用户看（分流决策在 core：HTML → 右栏 app，其余 → 浏览器）
    let mut show = crate::show_tool::LegionShowTool::new(&scope);
    if let Some(p) = docs {
        show = show.with_presenter(p);
    }
    set.add(Arc::new(show));
    // ⭐ 看图（issue #194）—— 亲看回流，**不需要 scope**（只看本地路径）。
    set.add(Arc::new(crate::vision_tool::LegionVisionTool::new()));
    // ⭐ 驱动浏览器（issue #189 / #223）—— profile 按 agent 分开，登录态持久。
    //
    // ## 为什么在这里推（而不是 `host.rs` 装配后补）
    //
    // `legion_mcp` 走的是「装配后 `toolset.add`」，因为 `AgentSpec` 只有 `host`
    // 手上有。但 browser tool 要的东西不一样 —— 它只要一个 **agent id**，
    // 而 `scope.agent_id()` 就给了。
    //
    // ⇒ 不需要再开一条并行装配路径（那正是 #222 在数的问题）。
    //
    // ## `None` 的语义
    //
    // | 情况 | `agent_id` | 结果 |
    // |---|---|---|
    // | 生产 / 测试造了身份 | `Some("t1")` | 持久 profile `~/.legion/browser/t1/` |
    // | `LegionScope::bare()` 直接造、没 `.with_agent` | `None` | 临时目录（用完删） |
    //
    // ⚠️ **`None` 现在只剩「真的没有身份」这一种情况**（#222 第 1 步，2026-11-06）。
    //
    //    以前 `agent_id` 是从 `chat_log` 借的 ⇒ 「持久化层起不来」也会变成 `None`，
    //    于是 browser **静默退回 guest 模式**（用户莫名其妙要重扫一次码）。
    //    现在身份从装配点直接进来，那条降级路径**没了**。
    let browser_profile = scope
        .agent_id()
        .map(|id| legion_core::paths::Roots::detect().browser_profile(id));
    // ⭐ 相对路径的基准（#846）—— 跟 `read`/`write`/`bash` 同一个家。
    //
    // ## 为什么取 `scope.fs().root()` 而不是 `Roots::detect().workspace(id)`
    //
    // 两个公式在**生产上**相等（装配点给 scope 的 workspace 就是
    // `paths.workspace(spec.id())`），但相等不等于同源：
    // 写两份就是在赌它们永远相等。
    //
    // `scope.fs()` 里面就是 `FsScope::new(self.workspace)` ——
    // 跟 `read`/`write`/`bash` 拿到的**是同一个值**。
    // 取它的根 ⇒「同名同义」在结构上成立，不靠注释保证。
    //
    // ## 为什么不借 `FsScope` 去管权限
    //
    // `browser` 可以开**任何**本地文件（家外的产物、系统临时文件都行）——
    // 它不需要也不应该有 `FsScope` 的路径围栏。这里只取那个**目录字符串**
    // 当基准，门没变窄也没变宽。
    //
    // ⚠ `agent_id` 为 `None`（`LegionScope::bare()`）⇒ 不传，保持旧行为。
    let agent_home = scope.agent_id().map(|_| scope.fs().root().to_path_buf());
    // ⭐ Phase1·Step4（切换闸门）：老 `legion_browser` 已从 toolset 摘除，
    //    只注册新地基 `legion_browser_ex`（computer-use）。老 tool 的执行体和
    //    browser 模块**原地冻结不删** —— 还被 reclaim / quit_guard / show_external 依赖。
    //    判据：tests/assembly.rs::toolset_只注册新_browser_不注册老_browser。
    let browser_ex = crate::browser_tool_ex::LegionBrowserToolEx::new(browser_profile, agent_home);
    // ⭐ A 方案：开浏览器后让界面亮出右栏投屏口。
    //    agent_id 从 scope 取（构造时绑死），跟 profile 同源；没身份就不通知。
    //    ⚠️ 缺 notifier 是合法的（测试/无头）—— 浏览器照常工作。
    let browser_agent_id = scope.agent_id().map(str::to_string);
    let browser_ex = browser_ex.with_open_notifier(browser_agent_id, browser_notify);
    set.add(Arc::new(browser_ex));
    // ⭐ 桌面自动化（computer-use 桌面地基）—— 跟 `legion_browser_ex` 同一条地基的另一条腿。
    //    浏览器的事归上面那条（CDP + 投屏）；本机桌面窗口归这条（Windows UIA / macOS AX）。
    //    ⚠️ `session` 构造时绑死到 agent（`legion-<agent>`）—— computer-use 的 tree
    //    缓存默认按进程 id 命名空间，多 agent 同进程会串台。
    set.add(Arc::new(crate::desktop_tool::LegionDesktopTool::new(
        scope.agent_id(),
    )));
    // ⭐ 抓网页正文（issue #441）—— **纯 HTTP**，不占浏览器会话。
    //
    // ## 为什么它跟在 browser 后面
    //
    // 两个是**黄金搭档，不是二选一**：先拿这一个试（快、可并发、开销小），
    // 抽不出来（SPA / 要登录 / 反爬）再换 `legion_browser`。
    // 工具描述里写清了这条分工 —— 否则 agent 会以为它能抓一切。
    //
    // ## 为什么不需要 `scope`
    //
    // 它不碰文件系统、不碰身份（只有 `legion_browser` 因为按 agent 分 profile
    // 才需要身份）。无状态意味着它**天然可并发**。
    set.add(Arc::new(crate::fetch_tool::LegionFetchTool::new()));
    // 三个绑了 scope 的文件系统工具
    //
    // ⭐ 带上 agent 身份（issue #495 阶段 ②）—— bash 的后台模式要把
    //    「谁起的这个进程」登记进进程表。没身份时后台模式会**拒绝**
    //    （而不是登记一个无主的行），前台完全不受影响。
    //
    // ⭐⭐ **git 提交签名邮箱也从这里过**（`AgentProfile::git_email`）——
    //    它跟 `agent_id` 不是同一个值（`pax` ↔ `tckm_paxc@tachikoma-...`）。
    //    ⚠️ 不要在这里从 `agent_id` 编一个邮箱：编出来的地址在 Gitea 上
    //    没有账号认领，提交会静默显示为**未关联**。
    //
    // ⭐ **凭据归属（#848）也走同一条路**：`git_username` 决定拿谁的凭据，
    //    `git_remote_base` 决定往哪个 host 段里写。
    //    ⚠️ 两者都只能从 `scope` 取 —— 这里编不出来（`pax` ↔ `tckm.paxc`
    //    是下划线 vs 点的差别，host 还得是 insteadOf 改写之后的）。
    let git = crate::fs_tools::GitIdentity {
        agent: scope.agent_id(),
        email: scope.git_email(),
        username: scope.git_username(),
        remote_base: scope.git_remote_base(),
    };
    for tool in crate::fs_tools::scoped_tools_for(scope.fs(), git) {
        set.add(tool);
    }
    // ⭐ 后台任务的输出（issue #495 阶段 ③）—— **只能看自己的**
    //
    // 和 `legion_audit` 同一条纪律：`agent_id` 构造时绑死。
    // ⚠️ 没有身份时不装这个工具（而不是装一个永远报 no_agent 的空壳）——
    //    那会让 agent 反复试错。
    if let Some(agent) = scope.agent_id() {
        set.add(Arc::new(crate::process_tools::ProcessOutputTool::new(
            Some(agent),
        )));
        // ⭐ 停后台任务（阶段 ④）—— 跟 output 同一道归属门：只能停自己的
        set.add(Arc::new(crate::process_tools::ProcessStopTool::new(Some(
            agent,
        ))));
        // ⭐ 列出自己的后台任务（issue #495 §五 ① 的验收判据）
        //
        // ⚠️ 这个不装的话，「id 丢了」就等于**这个任务再也找不回来了**。
        set.add(Arc::new(crate::process_tools::ProcessListTool::new(Some(
            agent,
        ))));

        // ⭐ 看门狗三件套（issue #221）—— 同一道归属门：通知只发回发起的 agent。
        //    start 要绑 agent（要拿它做通知对象）；stop/list 用全局 registry，无需身份。
        //
        // ⭐ MCP tool 探针（#1645）：`scope.mcp()` 有才装调用口（跟 `legion_mcp` 同一道门：
        //    无 MCP 能力的环境不装 —— 不能静默当 `None` 然后报一个「没有这个 server」的假错）。
        //    授权判据在 `watchdog_probe::authorize`：只准公共 + 发起 agent 自己 attach 的，其余拒。
        //
        // ⚠️ **生产路径不走这里**（#1827）：生产的 `assemble_*` 造的是 `bare` scope，
        //    `scope.mcp()` 恒 `None` ⇒ 生产那条线在 `host.rs` 跟 `legion_mcp` 同一处
        //    再装一遍带 `HostMcpProbe` 的 `watchdog_start`（同名替换）。这条只覆盖
        //    「scope 本身就带 MCP 能力」的装配（测试 / 探针 / 将来统一 scope 之后）。
        let mut watchdog_start = crate::watchdog_tool::WatchdogStartTool::new(Some(agent));
        if let Some(mcp) = scope.mcp() {
            watchdog_start =
                watchdog_start.with_mcp_probe(Arc::new(crate::watchdog_probe::HostMcpProbe::new(
                    agent.to_string(),
                    mcp.registry().clone(),
                    mcp.manager().clone(),
                )));
        }
        set.add(Arc::new(watchdog_start));
        set.add(Arc::new(crate::watchdog_tool::WatchdogStopTool));
        set.add(Arc::new(crate::watchdog_tool::WatchdogListTool));
    }
    // 审计：**接口层只看自己**（`agent_id` 在构造时绑死）
    set.add(Arc::new(crate::audit_tool::LegionAuditTool::new(&scope)));
    set.add(Arc::new(crate::audit_tool::LegionAuditDetailTool::new(
        &scope,
    )));
    // ⭐ 调档（一天一档）：结果全文落文件，只回路径。
    //
    // ⚠️ 跟列表/详情**分三个工具**而不是一个带 `detail` / `dump` 开关：
    //    开关是布尔陷阱（「空参读什么」歧义、组合爆炸），三个工具各自
    //    的 description 能写清「什么场景用我」。判据见 `docs/tool-design.md` §9.5。
    set.add(Arc::new(crate::audit_tool::LegionAuditDumpTool::new(
        &scope,
    )));
    // ⭐ 聊天记录调档（issue #755）：跟 audit 那份分工 ——
    //    「干了什么」vs「说了什么」。工具正文只存一份（在 audit 档里），
    //    这份只给 `audit seq=N` 指针。
    set.add(Arc::new(crate::chat_dump_tool::LegionChatDumpTool::new(
        &scope,
    )));

    // ⭐⭐ 传呼中心（#817）—— 两个工具，执行体在 `mail_tool.rs`。
    //
    // ⚠️ 条件性（`None` 就不装），跟记忆三件套同一条判据：
    //    没有身份 / 没有库的环境（测试、探针）装上去，agent 会调，
    //    然后拿到「发不了」—— 而它会把这当成工具坏了去排查。
    //
    // ⚠️ **这一层只碰库，不碰唤醒**：`send_msg` 只写信，`inbox` 只读信。
    //    投递循环在 `legion-mail/src/pump.rs`，它的启动点**不在**这里 ——
    //    想让它真跑起来，得有人在装配点显式起泵（见 `pump` 模块文档）。
    //    现在没人起 ⇒ 信会一直停在 `queued`；`inbox` 会明说「还有 N 封没送过来」，
    //    不会假装没信。
    //
    // ⚠️ **撞名面**：`set.add` 是同名静默替换。我们这两个名字（`send_msg` / `inbox`）
    //    很普通，如果将来某个 MCP 工作台也叫 `inbox`，它的会顶掉我们的。
    //    真要防这个，得跟工作台那条一样先收齐再 `dedupe_names` —— 但那是
    //    跨装配路径的事，不是这一层能关掉的（先在这里留一个可见的记号）。
    if let Some(mut tool) = crate::mail_tool::LegionSendMsgTool::from_scope(&scope) {
        // ⭐ 本轮起点（`turn_origin.rs`）—— **接上才读得到**。
        //
        // ⚠️ 没接时 `send_msg` 返回的 `turn_origin` 是 `null`（不知道），
        //    不是 `"fresh"` —— 「0 和不知道是两件事」。
        if let Some(rt) = &turn_origin {
            tool = tool.with_turn_origin(Arc::clone(rt));
        }
        set.add(Arc::new(tool));
    }
    if let Some(tool) = crate::mail_tool::LegionInboxTool::from_scope(&scope) {
        set.add(Arc::new(tool));
    }
    // ⭐ 投递状态只读口（#1207）—— 「我发出去的信送到了没」。
    //
    // ⚠️ 它跟上面两个**不成对**：那两个是「现在」（发 / 收），
    //    这个是「过去到现在」（我放进去的那些后来怎样了）。
    //    少装它不会报错，只会让 agent 以为「send_msg 返回成功」就是终态。
    if let Some(tool) = crate::mail_tool::LegionDeliveryStatusTool::from_scope(&scope) {
        set.add(Arc::new(tool));
    }
    // ⭐ 授信名单（#1283）—— **只读**（v1 没有 agent 写入口）。
    //
    // ⚠️ 它跟上面三个读的不是同一类东西：那三个看的是「信」，它看的是「人呢 —— 我认得谁」。
    //    读的是投影（见过的地址 + 用户打过的标），跟设置 → 授信名单同一份。
    if let Some(tool) = crate::mail_tool::LegionMailContactsTool::from_scope(&scope) {
        set.add(Arc::new(tool));
    }

    // ⭐⭐ 记忆三件套（issue #215）—— **接了记忆才装**
    //
    // ⚠️ 条件性（`None` 就不装）而不是装一个空壳：
    //    没有记忆的环境（测试 / 探针）装上去，agent 会调，然后拿到
    //    「记忆库还是空的」—— 那不是诚实，那是**假象**（它以为有记忆体，其实没有）。
    //
    // ⚠️ 三个都是**只读**（`LegionMemoryView` 上没有写方法）。
    //    「工具能写记忆 = agent 能改自己的人格」—— 那是产品语义级的事，
    //    要开放得显式加，不能靠「反正拿到的是 GnmMemory」悄悄放开。
    if let Some(view) = memory {
        set.add(std::sync::Arc::new(
            crate::memory_tools::LegionRecallMemoryTool::new(view.clone()),
        ));
        set.add(std::sync::Arc::new(
            crate::memory_tools::LegionReadMemoryTool::new(view.clone()),
        ));
        set.add(std::sync::Arc::new(
            crate::memory_tools::LegionMemoryStatusTool::new(view),
        ));
    }

    // ⭐⭐ 联网搜索（issue #855）—— **接了开关才装**
    //
    // ⚠️ 这里有执行体不等于「agent 用得上」：turn 边界的 hook 会按输入框那个
    //    开关把它 add/remove（默认开 ⇒ 第一个 turn 保留；显式关才摘掉）。
    //    为什么「先装上再摘」而不是「初始就不装」：`toolset_coverage` 的对账
    //    拿的是 `legion_toolset()` 的产物 —— 声明有、执行体没有才是真病（#105）。
    if let Some(rt) = websearch {
        set.add(Arc::new(crate::websearch_tool::LegionWebSearchTool::new(
            rt,
        )));
    }

    // ⭐ 专业数据集（#867）—— 跟上面 websearch 同一个形状：装上，由 turn 边界的
    //    共享 hook 按开关 add/remove（默认开 ⇒ 第一个 turn 保留；显式关才摘掉）。
    //
    // ⚠️ 两个付费工具**各自一个 `Arc<Runtime>`**。单轮上限 2026-12-28 已按煊拍板
    //    全部取消（原来 websearch 5 / datapro 2）—— 两个 runtime 都只剩身份 + 数据根。
    if let Some(rt) = datapro {
        set.add(Arc::new(crate::datapro_tool::LegionDataproTool::new(rt)));
    }

    // ⭐ 媒体三件套（#1490）—— 同一条形状：装上，由 turn 边界的共享 hook 按开关
    //    add/remove（默认开 ⇒ 第一个 turn 保留；显式关才摘掉）。
    //
    // ⚠️ 三个工具**共一个 `Arc<Runtime>`**（一个开关）。原来还有三个各自的单轮
    //    计数器（ASR 5 / TTS 3 / OCR 2），2026-12-28 已按煊拍板一起取消。
    if let Some(rt) = media {
        set.add(Arc::new(crate::asr_tool::LegionAsrTool::new(Arc::clone(
            &rt,
        ))));
        set.add(Arc::new(crate::tts_tool::LegionTtsTool::new(Arc::clone(
            &rt,
        ))));
        set.add(Arc::new(crate::ocr_tool::LegionOcrTool::new(rt)));
    }

    // ⭐ MCP 自治管理（issue #175）—— **有 MCP 能力才装**
    //
    // ⚠️ 为什么在这里而不是「host 装配完手动 add」：**两条装配路径会漏一条**
    //    （`browser`/`tools`/`chat_log` 都踩过）。放进 scope ⇒ 两条路径
    //    都从同一个 scope 造工具集，结构上不可能漏。
    if let Some(mcp) = scope.mcp() {
        // ⚠️ 这条路径**没有** `with_mount_now`（issue #216）——
        //    scope 里拿不到 `ToolSet` 和 `MountSource`（它们由 `assemble` 内部造）。
        //    ⇒ 走这条装配路径时 `attach` 只能等下一个 turn 边界生效
        //    （hint 会如实说「下一个 turn 开始时」）。
        //
        //    生产路径（`IdesAgentHost::create`）**有**接上，见 `host.rs` 的
        //    「attach 立即生效」那段。将来若把 scope 统一成一条路径，
        //    这里也要接 —— 否则又变成「两条装配路径漏装一条」。
        let mut mcp_tool = crate::mcp_manager_tool::LegionMcpTool::new(
            scope.agent_id(),
            Arc::clone(mcp.registry()),
            Arc::clone(mcp.manager()),
            mcp.dir().to_path_buf(),
        );
        // ⭐ 通知口接上（#1691）—— 跟 todo/schedule 那两行同一处。
        //    漏了这行：这条 scope 装配路径装完 server 右栏不刷。
        if let Some(n) = mcp_notify {
            mcp_tool = mcp_tool.with_notifier(n);
        }
        set.add(Arc::new(mcp_tool));
    }

    // ⭐ Todo（2026-12-03 阶段三）—— **9 条全部接上**。
    //
    // ## 从「声明着、没人调」到「真能用」
    //
    // 9 条 `legion_todo_*` 的声明 2026-10-21 就写好了，执行体一直到
    // 2026-12-03 都没有 —— `toolset_coverage.rs` 用 `DEFERRED_PREFIX`
    // 整段豁免着（那段时间 agent 手里根本没有这些工具，界面上有、对话里没有）。
    //
    // 现在 `DEFERRED_PREFIX` 已整个删掉，那条测试改成「声明 ↔ 执行体
    // 一个都不能差」，所以**再想偷偷加一条声明不实现，会立刻红**。
    //
    // ## ⚠️ 条件性（同 `legion_mcp` / `send_msg`）
    //
    // 没「身份 + 库」就**一条都不装**：装一个“一调就报没身份”的空壳，
    // agent 会把它当成工具坏了去排查，而不是当成“我这里没这个能力”。
    //
    // ⚠️ 9 条共用一份 `TodoCtx`（同一个库 + 同一个身份）—— 身份只在这里
    //    从 `scope` 读一次，接下来 9 个执行体拿到的都是同一份，不可变。
    if let Some(ctx) = crate::todo_tool::TodoCtx::from_scope(&scope) {
        use crate::todo_tool::*;
        // ⭐ 通知口在这里接上 —— 9 条共用同一份。
        //    ⚠️ 漏了这一行，工具全部正常但**一条事件不发**：
        //    用户开着待办面板时看不到 agent 的改动，而工具不报错、库也真写了。
        let ctx = ctx.with_notifier(todo_notify);
        set.add(Arc::new(LegionTodoListTool::new(ctx.clone())));
        set.add(Arc::new(LegionTodoMyTool::new(ctx.clone())));
        set.add(Arc::new(LegionTodoStatusTool::new(ctx.clone())));
        set.add(Arc::new(LegionTodoGroupsTool::new(ctx.clone())));
        set.add(Arc::new(LegionTodoAddTool::new(ctx.clone())));
        set.add(Arc::new(LegionTodoUpdateTool::new(ctx.clone())));
        set.add(Arc::new(LegionTodoNoteTool::new(ctx.clone())));
        set.add(Arc::new(LegionTodoClaimTool::new(ctx.clone())));
        set.add(Arc::new(LegionTodoDeleteTool::new(ctx.clone())));
        // ⭐ 通知总开关（省 token）—— 跟其余 9 条共用同一份 db，读到的是同一份开关。
        set.add(Arc::new(LegionTodoNotifyTool::new(ctx.clone())));
    }

    // ⭐ 部门白板（#1748 / P2 + P4）—— **5 条全部接上**，条件跟 todo 完全一样：
    //    没「身份 + 库」就一条都不装（装一个一调就报「你没身份」的空壳比不装更糟）。
    //
    // ⚠️ 「我在哪个部门」不是参数 —— 执行体从 agent_id 推（V10 的部门隔离）。
    // ⚠️ 5 条共用一份 `BoardCtx`（同一个库 + 同一个身份）。
    if let Some(ctx) = crate::board_tool::BoardCtx::from_scope(&scope) {
        use crate::board_tool::*;
        set.add(Arc::new(LegionBoardListTool::new(ctx.clone())));
        set.add(Arc::new(LegionBoardReadTool::new(ctx.clone())));
        set.add(Arc::new(LegionBoardPostTool::new(ctx.clone())));
        set.add(Arc::new(LegionBoardReplyTool::new(ctx.clone())));
        set.add(Arc::new(LegionBoardDecideTool::new(ctx)));
    }

    // ⭐ 闹钟（2026-12-08）—— **4 条全部接上**，条件跟 todo 完全一样：
    //    没「身份 + 库」就一条都不装（装一个一调就报「我没身份」的空壳比不装更糟）。
    //
    // ⚠️ 为什么这里需要**身份**：`created_by` 由它填，而 `may_write`（只有建者能改 / 删）
    //    整道闸就架在这个值上。没身份则那道闸等于不存在。
    if let Some(ctx) = crate::schedule_tool::ScheduleCtx::from_scope(&scope) {
        use crate::schedule_tool::*;
        // ⚠️ 通知口在这里接上 —— 4 条共用同一份，漏了这行工具全正常但界面不刷。
        let ctx = ctx.with_notifier(schedule_notify);
        set.add(Arc::new(LegionScheduleListTool::new(ctx.clone())));
        set.add(Arc::new(LegionScheduleCreateTool::new(ctx.clone())));
        set.add(Arc::new(LegionScheduleUpdateTool::new(ctx.clone())));
        set.add(Arc::new(LegionScheduleDeleteTool::new(ctx)));
    }

    // ⭐ **agent 管理**（2026-12-07）—— 条件性工具：没有 admin 就**一条都不装**。
    //
    // ⚠️ 判据跟 `legion_mcp` / `send_msg` 完全一样：装一个一调就报
    //    「这里没有这个能力」的空壳，agent 会当成工具坏了去排查。
    // ⚠️ 还要有**身份**：`from_scope` 拿不到 agent_id ⇒ 不装 ——
    //    「不能删自己」那条靠它，没有身份就是假安全。
    if let Some(admin) = agent_admin {
        if let Some(ctx) = crate::agent_tool::AgentAdminCtx::from_scope(admin, &scope) {
            use crate::agent_tool::*;
            set.add(Arc::new(LegionAgentListTool::new(ctx.clone())));
            set.add(Arc::new(LegionAgentCreateTool::new(ctx.clone())));
            set.add(Arc::new(LegionAgentUpdateTool::new(ctx.clone())));
            set.add(Arc::new(LegionAgentDeleteTool::new(ctx)));
        }
    }

    // 工作台工具（来自 MCP server 的 tools/list）—— 没有就不装
    if let Some(binding) = workbenches {
        let tools: Vec<Arc<dyn ides_core::Tool>> = binding
            .mounts
            .iter()
            .flat_map(|mount| {
                crate::workbench_tool::WorkbenchTool::from_mount(mount, Arc::clone(&binding.caller))
            })
            .map(|t| Arc::new(t) as Arc<dyn ides_core::Tool>)
            .collect();

        // ⚠️ **撞名只能在这里拦**（#892）：`set.add` 是同名静默替换。
        //    先把整批收齐再查 —— 边建边装就看不到后面的那些。
        for tool in crate::workbench_tool::dedupe_names(tools) {
            set.add(tool);
        }
    }

    set
}
