//! **工作台工具的执行体** —— 把一个 MCP server 的工具面接进 agent 的 `ToolSet`。
//!
//! # 它解决什么问题（2026-11-02，A 方案）
//!
//! `McpManager::mount()` 的产出（[`WorkbenchMount`]）本来**从没到过 agent**：
//! `agent_cmds.rs` 里硬编码 `workbenches: Vec::new()`。
//! 这个文件是「接上那根线」的中间件。
//!
//! ```text
//! McpManager.mount() → WorkbenchMount { tools: Vec<ToolDescriptor> }
//!                              ↓  from_mount()
//!                       Vec<WorkbenchTool>   ← 每个工具一个实例
//!                              ↓  set.add()
//!                       agent 的工具集
//! ```
//!
//! # ⚠️ 两个结构性决定
//!
//! ## ① `server_id` 在**构造时**绑死
//!
//! [`ToolDescriptor`] 只有 name / description / input_schema，**没有「我属于哪个 server」**。
//! 平铺进 `ToolSet` 之后，这个归属关系就丢了 —— 所以必须在造实例时记住。
//! 手法同 `FsScope`（平台工具开发指引 §10：`Tool::call()` 拿不到 turn 上下文，
//! scope 只能构造时绑）。
//!
//! ## ② 同步 port + `spawn_blocking`
//!
//! [`WorkbenchCaller`] 是同步签名（core 不引 tokio）。而 MCP 调用可能几百毫秒到几秒，
//! **不能阻塞执行器线程** ⇒ 这里用 `spawn_blocking` 包一层。
//!
//! ⚠️ 别图省事直接 `.call_tool(...)` —— 那会在 async 上下文里同步阻塞，
//! 正好卡死别的 agent 的流式输出（症状是「一个 agent 调工具，另一个 agent 卡住」）。

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::sanitize_tool_name;
use ides_core::tool::{Tool, ToolSpec};
use legion_core::domain::agent::ToolDescriptor;
use legion_core::{WorkbenchCaller, WorkbenchMount};

/// 一个工作台工具 = 一条 `ToolSpec` + 「调哪个 server 的哪个工具」。
pub struct WorkbenchTool {
    /// 这个工具属于哪个 server（构造时绑死，见文件头 §①）
    server_id: String,
    /// MCP 侧的原始工具名（**不带 server 前缀** —— 前缀只加在 `spec.name` 上）
    tool_name: String,
    /// 给 agent 看的名字（可能带前缀，见 [`Self::qualified_name`]）
    spec: ToolSpec,
    /// 真正的执行通道（Tauri 层实现的 `McpManager` 适配器）
    caller: Arc<dyn WorkbenchCaller>,
}

/// 工具名冲突时的分隔符。
///
/// # ⚠️ 为什么需要前缀（未定项 #5 的最小答案）
///
/// 两个 server 都可能有 `search`。平铺进同一个 `ToolSet` 时，
/// 后加的会覆盖/冲突 —— 那时候 agent 只会看到其中一个，而且**不报错**。
///
/// 用 `<server>__<tool>` 的形式把归属写进名字里：
/// - 名字本身自解释（agent 读到 `stopwatch__start` 就知道是哪家的）
/// - 冲突在**结构上**不可能发生（同 server 内工具名 MCP 保证唯一）
///
///   ⚠️ 这句只在「名字原样照抄 id」时成立。名字要过 [`sanitize_tool_name`] 清洗（#892），
///   清洗是有损的 ⇒ **跨 server 可能撞**（`luigi.weixin` 与短名 `luigi_weixin`）。
///   所以装配那一层必须过 [`dedupe_names`]，不能靠「结构上不会撞」。
///
/// ⚠️ 用双下划线不用单下划线：单下划线在工具名里很常见（`legion_audit_detail`），
/// 双下划线能一眼切开归属段。
pub const NAME_SEP: &str = "__";

/// ⭐ **MCP 工具的名字前缀** —— `mcp_<server>__<tool>`。
///
/// # 为什么需要这个前缀（2026-11-02）
///
/// turn 开始时要把**上次装的 MCP 工具**从 `ToolSet` 里清掉再重装
/// （见 `workbench_refresh`）。而 `ToolSet` 是**一张扁平表**，
/// 平台工具和 MCP 工具混在一起：
///
/// ```text
/// ToolSet {
///   "legion_account"        ← 平台工具（常驻，不该动）
///   "read" / "write"        ← 平台工具
///   "mcp_stopwatch__start"  ← MCP 工具（要重装）
/// }
/// ```
///
/// ⇒ 需要一眼分清「哪些是 MCP 的」。
///
/// # 为什么不用「记录上次装了哪些名字」
///
/// 那个方案也对，但**多一份要对齐的状态**（记录 vs 实际表里有什么，
/// 一旦不同步就是「清了不该清的 / 没清干净」）。
/// 前缀是**从名字本身推出来的**，不存在第二份真相。
///
/// # ⚠️ 为什么不沿用 ides 的 `mcp_<server>_<tool>`
///
/// ides 用单下划线，但我们的 `NAME_SEP` 是 `__`（见上），
/// 而且**平台工具叫 `legion_audit_detail`** —— 用单下划线会分不清
/// `mcp_a_b_c` 里哪段是 server 哪段是 tool。
///
/// ⇒ 取两者并集：**`mcp_` 前缀（一眼认出）+ `__` 分隔（能切开归属）**。
pub const MCP_PREFIX: &str = "mcp_";

/// 「这个 agent 挂了哪些工作台」+「怎么调到它们」。
///
/// # ⚠️ 为什么把两样东西捆成一个结构
///
/// 因为它们是**同一个决定的两半**：`mounts` 是「有哪些」，`caller` 是「怎么够到」。
/// 拆成两个参数传，就会出现「传了 mounts 忘了 caller」这种半截状态 ——
/// 而那在类型上根本不该可以表达。
///
/// 手法同 `LegionScope`（平台工具开发指引：「再加一个参数就要收成结构体」；
/// 理由不是好看，是 `legion_toolset(scope, mounts, caller, …)` 里
/// 一旦出现同类型邻参，传反了编译不报错）。
pub struct WorkbenchBinding {
    /// 这个 agent 挂着的全部工作台（`McpManager::mount()` 的产出）
    pub mounts: Vec<WorkbenchMount>,
    /// 真的去调它们的通道（Tauri 层实现）
    pub caller: Arc<dyn WorkbenchCaller>,
}

impl WorkbenchTool {
    /// ⭐ **MCP 侧的原始工具名**（**不带** `mcp_<server>__` 前缀）。
    ///
    /// ## 为什么单独开一个 getter（#497）
    ///
    /// `spec().name` 是给 agent 看的**展示名**（`mcp_t1.gitea__get_me`），
    /// 而过滤规则（`include` / `exclude`）里的模式是**原始名**（`get_me`）——
    /// 因为 agent 在 `list` / capability / mount 里看到的全是原始名。
    ///
    /// ⚠️ 拿 `spec().name` 去跟规则比 ⇒ **永远匹配不上**，而且不报错：
    /// `include` 会筛成空（说筛到了 0 个），`exclude` 会一个都挡不住。
    ///
    /// ⇒ **过滤一律用这个，不用 `spec().name`。**
    pub(crate) fn tool_name(&self) -> &str {
        &self.tool_name
    }

    /// 从一个 MCP 工具声明造执行体。
    ///
    /// 描述不是原样透传 —— 见 [`patched_description`]（#1087）。
    pub fn from_descriptor(
        server_id: &str,
        d: &ToolDescriptor,
        caller: Arc<dyn WorkbenchCaller>,
    ) -> Self {
        let qualified = qualified_name(server_id, &d.name);
        Self {
            server_id: server_id.to_string(),
            tool_name: d.name.clone(),
            spec: ToolSpec {
                name: qualified,
                description: patched_description(
                    server_id,
                    &d.name,
                    d.description.as_deref().unwrap_or_default(),
                ),
                // schema 原样转字符串（内核不解析、直接喂 LLM）
                parameters: d
                    .input_schema
                    .as_ref()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| r#"{"type":"object","properties":{}}"#.to_string()),
            },
            caller,
        }
    }

    /// 把一个工作台的全部工具转成执行体。
    ///
    /// 返回的每个元素都可以直接 `set.add(...)`。
    ///
    /// # ⭐ 这里顺手堵了一个缺口：`visibility` 过滤
    ///
    /// `ToolDescriptor::is_agent_visible()` 早在 2026-10-21 就写好了（含判据 + 单测），
    /// 但**生产代码里一个调用者都没有** —— 实测 `grep -rn is_agent_visible` 只命中测试。
    ///
    /// ⇒ `visibility: ["app"]` 的工具会**漏进 agent 的工具清单**。规范原文是
    /// `tools/list: Host MUST NOT include tools whose visibility 不含 "model"`。
    ///
    /// 修在这一层最自然：**给 agent 造工具面的时候，就只造 agent 该看见的**。
    /// 放别的层（比如 client 抓完就筛）会让界面侧也拿不到 app-only 工具 —— 那不对，
    /// 「agent 看不见」和「谁都不能用」是两件事。
    pub fn from_mount(m: &WorkbenchMount, caller: Arc<dyn WorkbenchCaller>) -> Vec<Self> {
        m.tools
            .iter()
            .filter(|d| d.is_agent_visible())
            .map(|d| Self::from_descriptor(&m.id, d, Arc::clone(&caller)))
            .collect()
    }
}

/// 第三方工具描述的**追加说明**:`(server_id, tool_name) -> 接在原文后面的一段话`。
///
/// # 为什么要有这张表(#1087)
///
/// MCP server 是第三方的,实现改不了 —— 但**描述是 legion 侧给的**。
/// `tools/list` 回来的 description **原样透传**给模型,于是模型只知道
/// 「`NeedContent`: 是否返回网页正文」,**完全不知道它会将返回体积翻倍**。
///
/// 实测(`mcp_volcengine-search__web_search`,2026-11-30,server 1.30.0,控制变量):
///
/// | Count | 原始返回 | 是否落盘(>32 KiB) |
/// |---|---|---|
/// | 2 | 21.5 KB | 否 |
/// | 5 | 53.5 KB | **是** |
/// | 10 | 100.9 KB | **是** |
///
/// 约 **10.7 KB/条**,线性 —— `Count` 是唯一真实的体积杠杆。
/// 每条结果的 `Content` 与 `Summary` 是**同一段正文的副本**
/// (实测 5 条时 24 186 + 24 186 = 48 372 B,占总数 54 821 B 的 88%)。
///
/// > ⚠️ **两处被实测推翻的旧结论**(本单正文里的,已留评论更正):
/// > ① 「`NeedContent=true` 使体积翻倍」—— 控制变量实测该参数在此版本上
/// > **完全无效**(同 query 同 Count, 传 true / false / 不传,返回字节数逐字相同);
/// > 生产库里看到的 115 KB vs 57 KB 差异更可能是 `Count` 混淆。
/// > ② 「返回是单行 JSON」—— 今天是**美化输出**(多层缩进)。
///
/// 超过 32 KiB 自动落盘，之后模型只看到**头 40 行 / 2 KiB + 尾 200 行 / 8 KiB**
/// （约 10 KiB）。实测那类落盘文件被 `read` 打开过 **0 次**。
/// 净效果:付了 6 KB 的 context,拿到一段读不了的片段,然后不读文件 → 重搜或放弃。
///
/// # 为什么不直接改原文
///
/// 原文解释的是参数含义,删了模型就不知道 `NeedContent` 是什么。
/// 只追加,**不动原文一个字**。
///
/// # 为什么是表不是硬编 if
///
/// 这是**策略表**(数据),不是机制。机制是 [`patched_description`](纯函数)。
/// 表目前硬编在这里,因为只有一条。若条目变多、或需要人不改代码就能加,
/// 应该挪到配置/DB,而不是继续往这个数组里塞。
struct DescriptionPatch {
    server_id: &'static str,
    tool_name: &'static str,
    appendix: &'static str,
}

const DESCRIPTION_PATCHES: &[DescriptionPatch] = &[DescriptionPatch {
    server_id: "volcengine-search",
    tool_name: "web_search",
    appendix: "⚠️ 实测(2026-11-30, server 1.30.0):约 9~12 KB/条,Count=10 约 100~130 KB,\n               必然超过 32 KiB 落盘上限 —— 之后你只看到头 40 行 + 尾约 200 行(约 10 KiB)。\n               Count 请传 2~3。需要正文就抓具体 URL(legion_fetch)。\n               NeedContent / NeedUrl 在此版本实测无效,传了体积不变。",
}];

/// 查表:`(server_id, tool_name)` 都对上才算命中。
///
/// ⚠️ 两个字段**都**得对上。只按 `tool_name` 匹配会让「别的 server 也有同名工具」吃错补丁;
/// 只按 `server_id` 匹配会让同一个 server 的几十个工具全部被污染。
fn description_patch(server_id: &str, tool_name: &str) -> Option<&'static str> {
    DESCRIPTION_PATCHES
        .iter()
        .find(|p| p.server_id == server_id && p.tool_name == tool_name)
        .map(|p| p.appendix)
}

/// 原文 + 追加说明。没登记的工具**逐字返回原文**。
///
/// 空原文不留前导空行 —— 否则会变成以 `\n\n` 开头的描述。
fn patched_description(server_id: &str, tool_name: &str, original: &str) -> String {
    let Some(appendix) = description_patch(server_id, tool_name) else {
        return original.to_string();
    };
    if original.trim().is_empty() {
        return appendix.to_string();
    }
    format!("{original}\n\n{appendix}")
}

/// LLM 侧工具名的**合法字符集**：`^[a-zA-Z0-9_-]+$` —— **判据不在这里**。
///
/// ## 为什么名字必须清洗（#892）
///
/// `spec().name` 会**逐字**写进请求体的 `tools[].function.name`，上游拿上面那条正则验：
/// 不合就**整个请求 400** —— 不是「这个工具用不了」，而是**这一 turn 一个字都发不出去**。
/// 实测（2026-11-23，DeepSeek 直连）：`iterations = 0` 的纯聊天也炸，因为拒的是整个 body。
///
/// 而私有 MCP 的 `server_id` 天然带点：`qualify("weixin", Some("luigi"))` → `luigi.weixin`
/// ⇒ 拼出来是 `mcp_luigi.weixin__channel_emit`。这个点**在入口拦不住**
/// （`install::validate_short` 只拦人敲进去的 `.`）—— 它是 `qualify` 拼出来的。
///
/// ## ⭐ 为什么这里**不再有**自己那份实现（2026-11-23）
///
/// 工具名有**两个出口**，两边必须得到同一个结果：
///
/// | 出口 | 谁管 | 在请求体的哪一侧 |
/// |---|---|---|
/// | 注册 | 这里（[`qualified_name`]） | `tools[]` 数组 |
/// | 回放 | ides-core（`gnm_memory::from_raw_message`） | `messages[]` 历史 |
///
/// 原先这里有一份 `llm_safe`，ides-core 有一份 `sanitize_tool_name` —— 两份实现，
/// 靠「今天恰好写得一样」保持一致。漂了的后果很具体：**回放名 ≠ 注册名** ⇒
/// 模型看到历史里旧名「自己用过而且成功了」，下一轮照抄它 ⇒ 找不到工具。
/// 所以判据统一到 ides-core（[`sanitize_tool_name`]），这里只调不写。
///
/// ## 边界
///
/// - **只动 `spec().name`**（给 LLM 看的那个）。`server_id` / `tool_name` 保留原值，
///   调 MCP 时用的还是原始的（见 [`WorkbenchTool::call`]）。
/// - **可逆不是目标**：`.` 换 `_` ⇒ `a.b` 与 `a_b` 会撞名。撞名当场报错，
///   不靠猜 —— 见 [`dedupe_names`]。
/// - 不只是点：空格 / 中文 / 括号……一律换 `_`（短名只拦了 `. / \`）。
fn qualified_name(server_id: &str, tool: &str) -> String {
    format!(
        "{MCP_PREFIX}{}{NAME_SEP}{}",
        sanitize_tool_name(server_id),
        sanitize_tool_name(tool)
    )
}

/// 这个工具名是 MCP 来的吗（turn 开始刷新时靠它挑出要重装的）。
pub fn is_mcp_tool(name: &str) -> bool {
    name.starts_with(MCP_PREFIX)
}

/// **同名只留一个，撞了必须出声** —— 装配的**唯一**出口。
///
/// ## 为什么不能靠 `ToolSet::add` 自己处理
///
/// 它是 `HashMap::insert`：同名**静默替换**。而 [`sanitize_tool_name`] 清洗是有损的
/// ⇒ `luigi.weixin` 与短名 `luigi_weixin` 会拼成同一个名字，后装的把先装的顶掉。
/// 症状是「工具装上了，可调到的是另一个 server 的」—— 而**不报错**。
///
/// ## 调用点（一处规则，两条装配路径都过它）
///
/// - `tools::legion_toolset` 全量装配（一次看得到所有 mount）
/// - `workbench_refresh::WorkbenchRefreshHook::refresh` 的 turn 边界重装（`want` 同理）
///
/// ## 撞名了怎么办
///
/// **留先出现的、丢后出现的、`tracing::error!` 出声**。不给后一个编个新名字兜底：
/// 那样 agent 会去调一个「配置里根本不存在」的名字，比「少一个工具 + 一条错误」更难查。
pub(crate) fn dedupe_names(tools: Vec<Arc<dyn Tool>>) -> Vec<Arc<dyn Tool>> {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(tools.len());
    for t in tools {
        let name = t.spec().name;
        if !seen.insert(name.clone()) {
            tracing::error!(
                target: "legion::mcp",
                tool = %name,
                "两个工具清洗后撞了同一个名字 —— 后一个不装。\
                 多半是两个 server（如 `a.b` 与 `a_b`）拼出了相同的 LLM 侧名字（#892）"
            );
            continue;
        }
        out.push(t);
    }
    out
}

#[async_trait]
impl Tool for WorkbenchTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        // 参数是 MCP 要的 JSON 原样 —— 空参数当 `{}` 而不是报错
        // （空参调用是正当用法：很多工具全部参数可选）
        let args: serde_json::Value = if arguments.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(arguments)
                .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))?
        };

        let server_id = self.server_id.clone();
        let tool_name = self.tool_name.clone();
        let caller = Arc::clone(&self.caller);

        // ⚠️ 必须 spawn_blocking：MCP 调用是同步等待网络/进程
        // （理由见文件头 §②）
        let result =
            tokio::task::spawn_blocking(move || caller.call_tool(&server_id, &tool_name, args))
                .await
                .map_err(|e| anyhow::anyhow!("工作台调用任务失败（线程 panic？）：{e}"))?;

        match result {
            Ok(v) => Ok(v.to_string()),
            Err(e) => Err(anyhow::anyhow!(
                "工作台 `{}` 的工具 `{}` 调用失败：{e}",
                self.server_id,
                self.tool_name
            )),
        }
    }
}

/// 一个只为测试存在的「空工具」—— 名字/描述随便，`call` 直接返回 ok。
///
/// ⚠️ 用途：`workbench_refresh` 的测试要往 `ToolSet` 里塞东西，
/// 但**不该依赖真 MCP 连接**（单测不该起进程 / 连网）。
///
/// 放在 `pub` 而不是 `#[cfg(test)]`：跨模块测试要用（`workbench_refresh::tests`）。
pub struct FakeTool {
    name: String,
}

impl FakeTool {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

#[async_trait]
impl Tool for FakeTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.name.clone(),
            description: "测试用空工具".to_string(),
            parameters: r#"{"type":"object","properties":{}}"#.to_string(),
        }
    }

    async fn call(&self, _arguments: &str) -> anyhow::Result<String> {
        Ok("ok".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::mcp::McpError;
    use std::sync::Mutex;

    fn desc(name: &str) -> ToolDescriptor {
        ToolDescriptor {
            icons: vec![],
            name: name.to_string(),
            description: Some(format!("{name} 的说明")),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": { "x": { "type": "string" } }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        }
    }

    fn mount(id: &str, tools: &[&str]) -> WorkbenchMount {
        WorkbenchMount {
            id: id.to_string(),
            name: id.to_string(),
            tools: tools.iter().map(|t| desc(t)).collect(),
        }
    }

    /// 记下「谁调了什么」的假 caller
    struct FakeCaller {
        seen: Mutex<Vec<(String, String, serde_json::Value)>>,
    }

    impl FakeCaller {
        fn new() -> Self {
            Self {
                seen: Mutex::new(Vec::new()),
            }
        }
    }

    impl WorkbenchCaller for FakeCaller {
        fn call_tool(
            &self,
            server_id: &str,
            tool: &str,
            args: serde_json::Value,
        ) -> Result<serde_json::Value, McpError> {
            self.seen
                .lock()
                .unwrap()
                .push((server_id.to_string(), tool.to_string(), args));
            Ok(serde_json::json!({ "content": [{ "type": "text", "text": "ok" }] }))
        }
    }

    #[test]
    fn 工具名带_server_前缀() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let tools = WorkbenchTool::from_mount(&mount("stopwatch", &["start"]), caller);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].spec().name, "mcp_stopwatch__start");
        // ⚠️ 归属信息在名字里，但也必须记住原始名（调 MCP 时用原始的）
        assert_eq!(tools[0].tool_name, "start");
    }

    #[test]
    fn 两个_server_的同名工具不会撞() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let a = WorkbenchTool::from_mount(&mount("alpha", &["search"]), Arc::clone(&caller));
        let b = WorkbenchTool::from_mount(&mount("beta", &["search"]), caller);
        assert_ne!(a[0].spec().name, b[0].spec().name);
        assert_eq!(a[0].spec().name, "mcp_alpha__search");
        assert_eq!(b[0].spec().name, "mcp_beta__search");
    }

    /// 上游的正则：`tools[].function.name` 必须匹配 `^[a-zA-Z0-9_-]+$`。
    fn 合上游规范(name: &str) -> bool {
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }

    /// ⭐⭐ **#892 的判据**：私有 MCP 的 `server_id` 带点，进 schema 的名字不能带。
    ///
    /// 原点：`qualify("weixin", Some("luigi"))` → `luigi.weixin`
    /// ⇒ 拼出来是 `mcp_luigi.weixin__channel_emit` ⇒ DeepSeek 直连**整个请求 400**
    /// （连 `iterations = 0` 的纯聊天也炸）。
    ///
    /// ⚠️ 夹具必须带点 —— 用 `luigi_weixin` 这种**已经合法**的输入，这条测试
    /// 在没修之前也是绿的（假绿）。
    #[test]
    fn 带点的_server_id_给出的名字合上游规范() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let tools = WorkbenchTool::from_mount(&mount("luigi.weixin", &["channel_emit"]), caller);

        let name = &tools[0].spec().name;
        assert_eq!(
            name, "mcp_luigi_weixin__channel_emit",
            "点必须变成下划线。实际：{name}"
        );
        assert!(合上游规范(name), "名字不合 ^[a-zA-Z0-9_-]+$：{name}");
        // 负向控制：真带点的那个**不能**是合法的（证明探针不是永久为真）
        assert!(!合上游规范("mcp_luigi.weixin__channel_emit"));
    }

    /// ⚠️ 清洗只动 `spec().name` —— 调 MCP 时用到的两段原值必须**逐字不改**。
    ///
    /// 这是「修了 A 破了 B」的防线：`from_descriptor` 存的 `server_id` /
    /// `tool_name` 是执行路径的全部依据，它们一旦也被清洗，调用就打到不存在的 server 上。
    #[test]
    fn 清洗不动执行用的原值() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let tools = WorkbenchTool::from_mount(&mount("luigi.weixin", &["channel_emit"]), caller);

        assert_eq!(tools[0].server_id, "luigi.weixin", "server_id 被改了");
        assert_eq!(tools[0].tool_name(), "channel_emit", "工具原名被改了");
    }

    /// 不只是点：空格 / 中文 / 括号……短名入口只拦 `. / \\`，其余全靠这一层。
    #[test]
    fn 其它非法字符也一律清洗() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let server = "我的 服务";
        let tool = "a.b(c)";
        let tools = WorkbenchTool::from_mount(&mount(server, &[tool]), caller);

        let name = &tools[0].spec().name;
        assert!(合上游规范(name), "名字不合规范：{name}");
        // ⚠️ 期望值是算出来的，不是数下划线数出来的
        let expected = format!("mcp_{}__{}", "_".repeat(server.chars().count()), "a_b_c_");
        assert_eq!(name, &expected, "逐字对一下换成什么了。实际：{name}");
    }

    /// ⭐ 清洗是**有损**的：`luigi.weixin` 与短名 `luigi_weixin` 会拼出同一个名字。
    ///
    /// 而 `ToolSet::add` 是同名静默替换 ⇒ 过 [`dedupe_names`] 当场只留一个，
    /// 而不是「装上了，却调到另一个 server 的工具」。
    #[test]
    fn 清洗后撞名只留一个() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let a = WorkbenchTool::from_mount(&mount("luigi.weixin", &["emit"]), Arc::clone(&caller));
        let b = WorkbenchTool::from_mount(&mount("luigi_weixin", &["emit"]), caller);
        assert_eq!(
            a[0].spec().name,
            b[0].spec().name,
            "这正是这个测试要锁的有损性；如果不再相等，说明清洗变了"
        );

        let mut batch: Vec<Arc<dyn Tool>> = a
            .into_iter()
            .map(|t| Arc::new(t) as Arc<dyn Tool>)
            .collect();
        batch.extend(b.into_iter().map(|t| Arc::new(t) as Arc<dyn Tool>));

        let kept = dedupe_names(batch);
        assert_eq!(kept.len(), 1, "撞名之后只该装一个");
        assert_eq!(kept[0].spec().name, "mcp_luigi_weixin__emit");
    }

    /// ⭐ `visibility: ["app"]` 的工具**必须不出现在 agent 的工具面里**。
    ///
    /// 这条测试守的是「声明 ≠ 执行体」那个病：
    /// `is_agent_visible()` 早就写好了，但 2026-11-02 之前**生产代码零调用**。
    #[test]
    fn app_only_的工具不给_agent() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let mut m = mount(
            "wb",
            &["for_model", "for_app", "undeclared", "explicit_model"],
        );

        m.tools[0].visibility = Some(vec!["model".into()]); // 给 agent
        m.tools[1].visibility = Some(vec!["app".into()]); // ⚠️ 只给界面
        m.tools[2].visibility = None; // 没声明 ⇒ 默认可见
        m.tools[3].visibility = Some(vec!["model".into(), "app".into()]); // 都行

        let tools = WorkbenchTool::from_mount(&m, caller);
        let names: Vec<String> = tools.iter().map(|t| t.spec().name).collect();

        assert!(
            !names.iter().any(|n| n.ends_with("__for_app")),
            "app-only 的工具漏给 agent 了：{names:?}"
        );
        assert_eq!(
            names.len(),
            3,
            "应当只剩 3 个（for_model / undeclared / explicit_model），实际：{names:?}"
        );
        for want in [
            "mcp_wb__for_model",
            "mcp_wb__undeclared",
            "mcp_wb__explicit_model",
        ] {
            assert!(names.iter().any(|n| n == want), "少了 {want}：{names:?}");
        }
    }

    #[test]
    fn spec_保留说明和_schema() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let tools = WorkbenchTool::from_mount(&mount("wb", &["do"]), caller);
        let s = tools[0].spec();
        assert_eq!(s.description, "do 的说明");
        assert!(
            s.parameters.contains("\"x\""),
            "schema 丢了：{}",
            s.parameters
        );
    }

    // ── 描述补丁表（#1087）─────────────────────────────────────

    const PATCHED_SERVER: &str = "volcengine-search";
    const PATCHED_TOOL: &str = "web_search";

    /// 判据：没登记的工具描述**逐字不变**。
    ///
    /// 为什么重要：这张表是往别人（第三方 server）的描述里插话。
    /// 一旦匹配写宽了，全库几十个工具的描述都会被污染，而没有任何报错。
    #[test]
    fn 补丁表不碰没登记的工具() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let tools = WorkbenchTool::from_mount(&mount("some-other-server", &["lookup"]), caller);
        assert_eq!(
            tools[0].spec().description,
            "lookup 的说明",
            "没登记的工具描述被改了 —— 补丁表匹配写宽了"
        );
    }

    /// 判据：登记过的工具，**原文完整在前**、补丁在后，且整串逐字可预测。
    ///
    /// 这条断言不引用补丁的具体措词 —— 只用表里那条 appendix 本身来拼期望值。
    /// （初版用 `d.find("实测代价")` 定位，重写措词后用例就假红了：
    ///   那是测文案，不是测结构。测试不该因为改了说明文字就红。）
    #[test]
    fn 登记过的工具_原文在前补丁在后() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let tools = WorkbenchTool::from_mount(&mount(PATCHED_SERVER, &[PATCHED_TOOL]), caller);
        let d = tools[0].spec().description;
        let appendix = description_patch(PATCHED_SERVER, PATCHED_TOOL).expect("表里应该有这条");

        assert!(d.starts_with("web_search 的说明"), "原文被挤掉了：{d}");
        assert!(d.ends_with(appendix), "补丁没接在最后：{d}");
        assert_eq!(
            d,
            format!("web_search 的说明\n\n{appendix}"),
            "拼装形状变了（原文 + 空行 + 补丁）"
        );
    }

    /// 补丁必须**点名真正的那个杠杆**。
    ///
    /// ⚠️ 这条用例被真实测量改过一次，留着旧版会逼着实现去写一句假话：
    ///
    /// 初版断言补丁点名 `NeedContent`（照搬本单正文的结论）。
    /// 2026-11-30 控制变量实测（同 query 同 Count，传 true / false / 不传）
    /// 发现该参数在 server 1.30.0 上**完全无效**，返回字节数逐字相同；
    /// 真正决定体积的是 `Count`。⇒ 断言跟着从 `NeedContent` 换成 `Count`。
    ///
    /// 这不是测文案，是测「新增的这段字到底能不能让模型做决定」。
    #[test]
    fn 补丁必须点名真正的杠杆() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let tools = WorkbenchTool::from_mount(&mount(PATCHED_SERVER, &[PATCHED_TOOL]), caller);
        let d = tools[0].spec().description;
        assert!(
            d.contains("Count"),
            "补丁里没点名 Count —— 模型无法知道该动哪个参数：{d}"
        );
        assert!(
            d.contains("32 KiB"),
            "没说满在哪——模型无法判断传多少才不落盘：{d}"
        );
    }

    /// 判据：同一个 server 下的**其它**工具不吃这个补丁。
    ///
    /// 防的是「只比 server_id」—— 那会把整个 server 的工具全污染。
    #[test]
    fn 同一个_server_的其它工具不加补丁() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let tools =
            WorkbenchTool::from_mount(&mount(PATCHED_SERVER, &["web_image_search"]), caller);
        assert_eq!(tools[0].spec().description, "web_image_search 的说明");
    }

    /// 判据：**别的 server** 下的同名工具不吃这个补丁。
    ///
    /// 防的是「只比 tool_name」—— `web_search` 这种名字不只一家有。
    #[test]
    fn 别的_server_下同名工具不加补丁() {
        let caller: Arc<dyn WorkbenchCaller> = Arc::new(FakeCaller::new());
        let tools = WorkbenchTool::from_mount(&mount("another-search", &[PATCHED_TOOL]), caller);
        assert_eq!(tools[0].spec().description, "web_search 的说明");
    }

    /// 原文为空时不变成以空行开头的描述。
    #[test]
    fn 原文为空时不留前导空行() {
        let got = patched_description(PATCHED_SERVER, PATCHED_TOOL, "");
        assert!(!got.starts_with('\n'), "描述以换行开头：{got:?}");
        assert!(got.starts_with("⚠️"), "应当直接从补丁开头：{got:?}");
        // 只含空白的原文等同于空
        let got2 = patched_description(PATCHED_SERVER, PATCHED_TOOL, "  \n\t ");
        assert!(!got2.starts_with('\n'));
    }

    #[tokio::test]
    async fn 调用打到正确的_server_和工具() {
        let fake = Arc::new(FakeCaller::new());
        let caller: Arc<dyn WorkbenchCaller> = fake.clone();
        let tools = WorkbenchTool::from_mount(&mount("stopwatch", &["start"]), caller);

        let out = tools[0].call(r#"{"op":"go"}"#).await.unwrap();
        assert!(out.contains("ok"));

        let seen = fake.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "stopwatch", "server_id 传错了");
        assert_eq!(seen[0].1, "start", "工具名该是原始的，不该带前缀");
        assert_eq!(seen[0].2["op"], "go");
    }

    #[tokio::test]
    async fn 空参数当空对象不报错() {
        let fake = Arc::new(FakeCaller::new());
        let caller: Arc<dyn WorkbenchCaller> = fake.clone();
        let tools = WorkbenchTool::from_mount(&mount("wb", &["t"]), caller);

        tools[0].call("").await.unwrap();
        let seen = fake.seen.lock().unwrap();
        assert_eq!(seen[0].2, serde_json::json!({}));
    }

    #[tokio::test]
    async fn 非法_json_报错且不打到_server() {
        let fake = Arc::new(FakeCaller::new());
        let caller: Arc<dyn WorkbenchCaller> = fake.clone();
        let tools = WorkbenchTool::from_mount(&mount("wb", &["t"]), caller);

        let e = tools[0].call("{不是 json").await.unwrap_err();
        assert!(e.to_string().contains("不是合法 JSON"));
        // 负向：参数非法时**一次都不能**打到 server
        assert_eq!(fake.seen.lock().unwrap().len(), 0);
    }
}
