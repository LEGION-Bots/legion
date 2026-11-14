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
                description: d.description.clone().unwrap_or_default(),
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

/// `stopwatch` + `start` ⇒ `mcp_stopwatch__start`
fn qualified_name(server_id: &str, tool: &str) -> String {
    format!("{MCP_PREFIX}{server_id}{NAME_SEP}{tool}")
}

/// 这个工具名是 MCP 来的吗（turn 开始刷新时靠它挑出要重装的）。
pub fn is_mcp_tool(name: &str) -> bool {
    name.starts_with(MCP_PREFIX)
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
