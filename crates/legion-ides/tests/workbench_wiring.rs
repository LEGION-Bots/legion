//! **工作台接线的端到端验收**（2026-11-02，A 方案）。
//!
//! # 这批测试守什么
//!
//! `McpManager::mount()` 造出来的 [`WorkbenchMount`] 曾经**从没到过 agent**：
//! `agent_cmds.rs` 里硬编码 `workbenches: Vec::new()`，`legion-ides` 里
//! `grep workbenches` 零命中。管子造好了，两头没接上。
//!
//! ⇒ 这批测试验的是**那根线真的通了**：
//!
//! | # | 验什么 | 为什么不能省 |
//! |---|---|---|
//! | 1 | 挂了工作台 ⇒ agent 的工具集里**真有**那些工具 | 「声明 ≠ 执行体」的病 |
//! | 2 | 没挂 ⇒ 一个都不多 | 反向：不许凭空多出工具 |
//! | 3 | **两条装配路径都接** | 「用哪条路径建 agent 悄悄决定它有什么能力」 |
//! | 4 | agent 真调一次 ⇒ 打到 caller | 光在列表里不算数 |
//!
//! ⚠️ 第 3 条是这个仓反复踩的坑（tools / chat_log / events / sensing 各踩过一次），
//! 所以必须单独钉。

use std::sync::{Arc, Mutex};

use ides_core::FakeLlm;
use legion_core::domain::agent::{ToolDescriptor, WorkbenchMount};
use legion_core::domain::mcp::McpError;
use legion_core::WorkbenchCaller;
use legion_ides::scope::LegionScope;
use legion_ides::tools::{legion_toolset, legion_toolset_with_workbenches};
use legion_ides::workbench_tool::{WorkbenchBinding, WorkbenchTool};
use legion_ides::{assemble_agent_with_refresh, open_memory_in_ram};

fn tmp_ws() -> std::path::PathBuf {
    let d = std::env::temp_dir().join("legion-test-workbench-wiring");
    std::fs::create_dir_all(&d).ok();
    d
}

fn fake_llm() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![]))
}

fn tool_desc(name: &str) -> ToolDescriptor {
    ToolDescriptor {
        name: name.to_string(),
        description: Some(format!("{name} 的说明")),
        input_schema: Some(serde_json::json!({
            "type": "object",
            "properties": { "action": { "type": "string" } }
        })),
        ui_resource: None,
        visibility: None,
    }
}

/// 一个假的工作台：`stopwatch`，两个工具
fn stopwatch_mount() -> WorkbenchMount {
    WorkbenchMount {
        id: "stopwatch".to_string(),
        name: "秒表".to_string(),
        tools: vec![tool_desc("start"), tool_desc("stop")],
    }
}

/// 记下「谁调了什么」的假 caller
#[derive(Default)]
struct FakeCaller {
    seen: Mutex<Vec<(String, String, serde_json::Value)>>,
}

impl FakeCaller {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    fn calls(&self) -> Vec<(String, String, serde_json::Value)> {
        self.seen.lock().unwrap().clone()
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

fn binding(mounts: Vec<WorkbenchMount>, caller: Arc<FakeCaller>) -> WorkbenchBinding {
    WorkbenchBinding {
        mounts,
        caller: caller as Arc<dyn WorkbenchCaller>,
    }
}

fn tool_names(set: &ides_core::tool::ToolSet) -> Vec<String> {
    set.specs().iter().map(|s| s.name.clone()).collect()
}

// ───────────────────── ① 正向上线 ─────────────────────

#[test]
fn 挂了工作台_工具集里就有它的工具() {
    let caller = FakeCaller::new();
    let set = legion_toolset_with_workbenches(
        LegionScope::bare(tmp_ws()),
        Some(binding(vec![stopwatch_mount()], caller)),
    );
    let names = tool_names(&set);

    assert!(
        names.iter().any(|n| n == "mcp_stopwatch__start"),
        "工作台工具没进工具集：{names:?}"
    );
    assert!(
        names.iter().any(|n| n == "mcp_stopwatch__stop"),
        "工作台工具没进工具集：{names:?}"
    );

    // ⚠️ 反向：平台工具**不许**被挤掉
    for want in ["legion_theme", "read", "write", "bash"] {
        assert!(
            names.iter().any(|n| n == want),
            "平台工具 `{want}` 被工作台挤掉了：{names:?}"
        );
    }
}

#[test]
fn 没挂工作台_一个都不多() {
    let bare_names = tool_names(&legion_toolset(LegionScope::bare(tmp_ws())));

    // `legion_toolset(scope)` 必须**等价于**「没有工作台」
    let caller = FakeCaller::new();
    let none_names = tool_names(&legion_toolset_with_workbenches(
        LegionScope::bare(tmp_ws()),
        None,
    ));

    // ⚠️ 比**集合**不比顺序：`ToolSet` 内部是 HashMap，顺序本来就不稳定
    //    （第一版这里用 `assert_eq!(vec, vec)` 红了，红线是测试写的，不是实现错）
    let as_set = |v: &[String]| v.iter().cloned().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        as_set(&bare_names),
        as_set(&none_names),
        "`legion_toolset(scope)` 和 `legion_toolset_with_workbenches(scope, None)` 应当完全一样"
    );
    assert!(
        !bare_names.iter().any(|n| n.contains("stopwatch")),
        "没挂工作台却凭空多出工具：{bare_names:?}"
    );

    // 空 mounts 也不该多东西
    let empty_names = tool_names(&legion_toolset_with_workbenches(
        LegionScope::bare(tmp_ws()),
        Some(binding(vec![], caller)),
    ));
    assert_eq!(
        as_set(&bare_names),
        as_set(&empty_names),
        "空 mounts 应当等价于 None"
    );
}

// ───────────────────── ② 两条装配路径 ─────────────────────

/// ⭐ 真 host 走 `assemble_streaming`，测试常走 `assemble_agent`。
///
/// 历史上「只装一条路径」害过四次（tools / chat_log / events / sensing）。
/// 这条钉死第五次不发生。
#[tokio::test]
async fn 两条装配路径都接上了工作台() {
    let caller = FakeCaller::new();

    // ① 非流式
    let plain = assemble_agent_with_refresh(
        fake_llm(),
        "测试用 system prompt",
        open_memory_in_ram(fake_llm()),
        Arc::new(ides_core::event::NullSink),
        tmp_ws(),
        None,
        None,
        Some(binding(vec![stopwatch_mount()], Arc::clone(&caller))),
        None, // 不装 turn 开始刷新的 hook（测试路径）
    );
    let plain_names: Vec<String> = plain
        .agent
        .tool_specs()
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert!(
        plain_names.iter().any(|n| n == "mcp_stopwatch__start"),
        "`assemble_agent` 路径没接上工作台：{plain_names:?}"
    );

    // ② 流式（真 host 走这条）
    struct NoopDelta;
    impl ides_core::agent::ScopedDeltaSink for NoopDelta {
        fn on_content(&self, _t: u64, _i: usize, _x: &str) {}
    }
    let streaming = legion_ides::assemble_streaming_with_refresh(
        fake_llm(),
        "测试用 system prompt",
        open_memory_in_ram(fake_llm()),
        Arc::new(NoopDelta),
        Arc::new(ides_core::event::NullSink),
        tmp_ws(),
        None,
        None,
        Some(binding(vec![stopwatch_mount()], caller)),
        None, // 不装 turn 开始刷新的 hook（这个测试只验装配链）
    );
    let stream_names: Vec<String> = streaming
        .agent
        .tool_specs()
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert!(
        stream_names.iter().any(|n| n == "mcp_stopwatch__start"),
        "`assemble_streaming` 路径没接上工作台：{stream_names:?}"
    );
}

// ───────────────────── ③ 真调一次 ─────────────────────

/// 光在 `tool_specs()` 里不算数 —— 要真调到 caller。
#[tokio::test]
async fn agent_调工作台工具_真的打到_caller() {
    use ides_core::tool::Tool;

    let caller = FakeCaller::new();
    let tools = WorkbenchTool::from_mount(
        &stopwatch_mount(),
        Arc::clone(&caller) as Arc<dyn WorkbenchCaller>,
    );

    let start = tools
        .iter()
        .find(|t| t.spec().name == "mcp_stopwatch__start")
        .expect("没找到 start 工具");

    let out = start.call(r#"{"action":"go"}"#).await.expect("调用失败");
    assert!(out.contains("ok"), "返回值不对：{out}");

    let calls = caller.calls();
    assert_eq!(calls.len(), 1, "caller 该被调一次，实际：{calls:?}");
    assert_eq!(calls[0].0, "stopwatch", "server_id 错了");
    assert_eq!(calls[0].1, "start", "工具名该是原始的（不带前缀）");
    assert_eq!(calls[0].2["action"], "go", "参数没原样传过去");
}

/// 调 stop 不该打到 start（同名不同工具的串线检查）。
#[tokio::test]
async fn 两个工具不会串线() {
    use ides_core::tool::Tool;

    let caller = FakeCaller::new();
    let tools = WorkbenchTool::from_mount(
        &stopwatch_mount(),
        Arc::clone(&caller) as Arc<dyn WorkbenchCaller>,
    );

    let stop = tools
        .iter()
        .find(|t| t.spec().name == "mcp_stopwatch__stop")
        .expect("没找到 stop 工具");
    stop.call("{}").await.expect("调用失败");

    let calls = caller.calls();
    assert_eq!(
        calls[0].1, "stop",
        "调 stop 却打到了 {}，串线了",
        calls[0].1
    );
}
