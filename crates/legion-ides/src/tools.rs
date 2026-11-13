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
//! # ⚠️ 当前的诚实状态（2026-10-26）
//!
//! `legion_theme` 的**权威数据住在前端**（DOM / localStorage），
//! 见 `legion-webui/src-tauri/src/change_events.rs` 的分工表。
//!
//! 而工具的执行体在 Rust 侧 ⇒ **Rust 拿不到 DOM**。
//! 所以这一版是**镜像实现**：
//!
//! - 读：返回 Rust 侧记的值（默认 `auto`）
//! - 写：改 Rust 侧的值，并**在返回文本里明确说清「界面不会变」**
//!
//! ⇒ **绝不让 agent 以为它改了界面。** 「界面编数据」是最不能接受的一类错，
//!    而一个说谎的工具会让 agent 顺理成章地告诉用户「已切换」。
//!
//! ⭐ 这一版存在的目的是让 `ToolStart` / `ToolComplete` 事件**真的跑起来**
//!    （验证多 iter 的时间线）。接真实现要一条 Rust → 前端的反向通道，
//!    那是新机制，得单独定。

use std::sync::{Arc, RwLock};

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use legion_core::PlatformToolset;

/// 主题模式。取值必须和 `PlatformToolset` 里 `legion_theme` 的 enum 一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Auto,
    Light,
    Dark,
}

impl ThemeMode {
    fn as_str(self) -> &'static str {
        match self {
            ThemeMode::Auto => "auto",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }

    fn parse(s: &str) -> Result<Self> {
        match s {
            "auto" => Ok(ThemeMode::Auto),
            "light" => Ok(ThemeMode::Light),
            "dark" => Ok(ThemeMode::Dark),
            // 明确报错而不是静默回落 —— 静默回落会让 agent 以为切换成功了
            other => anyhow::bail!("未知主题模式 `{other}`，只能是 auto / light / dark"),
        }
    }
}

/// `legion_theme` 的执行体。
pub struct LegionThemeTool {
    /// Rust 侧的镜像值（**不是**权威值 —— 权威在前端）。
    mode: Arc<RwLock<ThemeMode>>,
}

impl Default for LegionThemeTool {
    fn default() -> Self {
        Self {
            mode: Arc::new(RwLock::new(ThemeMode::Auto)),
        }
    }
}

impl LegionThemeTool {
    pub fn new() -> Self {
        Self::default()
    }
}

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

#[async_trait]
impl Tool for LegionThemeTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_theme")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        // 空参数是**正当用法**（资源型：空参 = 读当前值），不能当错误
        let args: serde_json::Value = if arguments.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(arguments)
                .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))?
        };

        match args.get("mode").and_then(|m| m.as_str()) {
            // ── 读 ──
            None => {
                let cur = *self.mode.read().expect("主题锁中毒");
                Ok(format!("当前主题：{}", cur.as_str()))
            }
            // ── 写 ──
            Some(m) => {
                let new = ThemeMode::parse(m)?;
                *self.mode.write().expect("主题锁中毒") = new;
                Ok(format!(
                    "已记录主题：{}。\n\
                     ⚠️ 注意：这是 Rust 侧的镜像，**界面还没跟着变** —— \
                     切换主题的执行端在前端（DOM），反向通道尚未接通。",
                    new.as_str()
                ))
            }
        }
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
/// ```ignore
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
    pub memory: Option<crate::memory_view::LegionMemoryView>,
}

impl ToolDeps {
    /// 最常用：只有 scope，没挂工作台、也没接记忆。
    pub fn new(scope: crate::scope::LegionScope) -> Self {
        Self {
            scope,
            workbenches: None,
            memory: None,
        }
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
/// | `legion_theme` | ❌ | 全局状态，跟房间无关 |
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
/// 工具名会带 `<server>__` 前缀（见 [`crate::workbench_tool::NAME_SEP`]），
/// 所以工作台之间不会撞。**但跟平台工具之间理论上会撞** ——
/// 如果某个 server 恰好叫 `legion`、工具有个 `theme`，就会跟 `legion_theme` 冲突。
///
/// ⚠️ 现在的处理是**不处理**（`ToolSet` 后加的覆盖先加的），因为：
/// 起一个叫 `legion` 的 server 是用户自己的选择，且这种撞名一眼能看出来。
/// 真撞了再加显式检查 —— **别为没发生的事先造机制**（#147 的教训）。
pub fn legion_toolset(deps: ToolDeps) -> ides_core::tool::ToolSet {
    let ToolDeps {
        scope,
        workbenches,
        memory,
    } = deps;
    let set = ides_core::tool::ToolSet::new();
    set.add(Arc::new(LegionThemeTool::new()));
    // 账户信息：只读，给全体 agent（用户一个账号）
    set.add(Arc::new(crate::account_tool::LegionAccountTool::new()));
    // 展示文档给用户看（全走外部浏览器，语义层在 core）
    set.add(Arc::new(crate::show_tool::LegionShowTool::new(&scope)));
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
    set.add(Arc::new(crate::browser_tool::LegionBrowserTool::new(
        browser_profile,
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
    for tool in crate::fs_tools::scoped_tools(scope.fs()) {
        set.add(tool);
    }
    // 审计：**只看自己**（agent_id 在构造时绑死）
    set.add(Arc::new(crate::audit_tool::LegionAuditTool::new(&scope)));
    set.add(Arc::new(crate::audit_tool::LegionAuditDetailTool::new(
        &scope,
    )));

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
        set.add(Arc::new(crate::mcp_manager_tool::LegionMcpTool::new(
            scope.agent_id(),
            Arc::clone(mcp.registry()),
            Arc::clone(mcp.manager()),
            mcp.dir().to_path_buf(),
        )));
    }

    // 工作台工具（来自 MCP server 的 tools/list）—— 没有就不装
    if let Some(binding) = workbenches {
        for mount in &binding.mounts {
            for tool in
                crate::workbench_tool::WorkbenchTool::from_mount(mount, Arc::clone(&binding.caller))
            {
                set.add(Arc::new(tool));
            }
        }
    }

    set
}
