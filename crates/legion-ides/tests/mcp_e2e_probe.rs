//! **全链路**：真子进程 MCP server → mount → 装配进工具集 → agent 真调通。
//!
//! # 为什么这条在 `legion-ides` 而不是 `legion-core`
//!
//! 因为它要用 `legion_toolset` + `ToolDeps`，而 `legion-ides` 依赖
//! `legion-core`（反向会成环）。所以：
//!
//! | 层 | 文件 | 验什么 |
//! |---|---|---|
//! | core | `legion-core/tests/mcp_e2e_probe.rs` | 真 manager ↔ 真子进程 |
//! | ides | **本文件** | 上面那段 + 装配 + 工具名 + 真调 |
//!
//! 两段合起来才是「工作台工具能真干活」。
//!
//! # fixture
//!
//! `legion-core/tests/fixtures/minimal_mcp_server.py` —— 三个工具：
//! `echo` / `add` / `secret`（`visibility: ["app"]`）。
//!
//! ⚠️ 用 python 不用 npx：零下载、毫秒级、离线可跑。测的是**接线**。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use legion_core::domain::agent::WorkbenchMount;
use legion_core::domain::mcp::{McpError, McpServerConfig, McpTransport};
use legion_core::{McpManager, WorkbenchCaller};
use legion_ides::scope::LegionScope;
use legion_ides::tools::{legion_toolset, ToolDeps};
use legion_ides::workbench_tool::{WorkbenchBinding, WorkbenchTool};

mod common;

/// fixture 路径（`CARGO_MANIFEST_DIR` = `crates/legion-ides` ⇒ 要往上一级走）
fn server_script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("没有上级目录")
        .join("legion-core/tests/fixtures/minimal_mcp_server.py")
}

fn config() -> McpServerConfig {
    McpServerConfig {
        icon: None,
        dgc_credential: false,

        owner: None,
        tools_filter: Default::default(),
        enabled: true,
        id: "probe".to_string(),
        name: "最小探针".to_string(),
        transport: McpTransport::Stdio {
            command: "python3".to_string(),
            args: vec![server_script().to_string_lossy().to_string()],
            env: vec![],
        },
    }
}

/// 生产里这层在 Tauri（`TauriWorkbenchCaller`）。这里形状一样但不引 tauri。
struct TestCaller {
    mcp: Mutex<McpManager>,
}

impl WorkbenchCaller for TestCaller {
    fn call_tool(
        &self,
        server_id: &str,
        tool: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, McpError> {
        self.mcp.lock().unwrap().call_tool(server_id, tool, args)
    }
}

/// 起真 manager 并 mount，返回 (mount, caller)
fn setup() -> (WorkbenchMount, Arc<dyn WorkbenchCaller>) {
    let mut m = McpManager::new();
    m.register(config()).expect("注册失败");
    m.start("probe")
        .expect("server 起不来（python3 在 PATH 里吗？）");
    let mount = m.mount("probe").expect("mount 失败");
    let caller: Arc<dyn WorkbenchCaller> = Arc::new(TestCaller { mcp: Mutex::new(m) });
    (mount, caller)
}

/// 测试用的「家」—— **每个测试一份**（#697），跑完自动删。
fn tmp_ws() -> PathBuf {
    common::temp_home("legion-e2e-workbench-")
}

// ───────────────────── ① 装配 ─────────────────────

#[test]
fn 真_server_的工具进了_agent_工具集_且带前缀() {
    let (mount, caller) = setup();
    let set = legion_toolset(ToolDeps::new(LegionScope::bare(tmp_ws())).with_workbenches(
        WorkbenchBinding {
            mounts: vec![mount],
            caller,
        },
    ));
    let names: Vec<String> = set.specs().iter().map(|s| s.name.clone()).collect();

    assert!(
        names.contains(&"mcp_probe__echo".to_string()),
        "工具集里没有 probe__echo：{names:?}"
    );
    assert!(
        names.contains(&"mcp_probe__add".to_string()),
        "工具集里没有 probe__add：{names:?}"
    );

    // ⭐ app-only 的 secret 不该出现（真 server 报的 visibility，不是手造的）
    assert!(
        !names.iter().any(|n| n.contains("secret")),
        "app-only 的 secret 进了工具集：{names:?}"
    );

    // 平台工具没被挤掉
    for want in ["legion_account", "read", "write", "bash"] {
        assert!(
            names.contains(&want.to_string()),
            "平台工具 {want} 被挤掉了：{names:?}"
        );
    }
}

#[test]
fn from_mount_之后工具数等于_agent_可见的工具数() {
    use ides_core::tool::Tool as _;

    let (mount, caller) = setup();
    let tools = WorkbenchTool::from_mount(&mount, caller);

    assert_eq!(
        tools.len(),
        2,
        "server 报 3 个工具，agent 该只看见 2 个（echo/add），实际 {}",
        tools.len()
    );
    let names: Vec<String> = tools.iter().map(|t| t.spec().name).collect();
    assert!(!names.iter().any(|n| n.contains("secret")), "{names:?}");
}

// ───────────────────── ② 真调 ─────────────────────

/// ⭐ 这条绿了，「工作台工具能真干活」就算成立（界面侧另说）。
#[tokio::test]
async fn 全链路_真_server_的工具调得通() {
    use ides_core::tool::Tool;

    let (mount, caller) = setup();
    let tools = WorkbenchTool::from_mount(&mount, caller);

    // echo：参数原样回来 ⇒ 证明参数真传过去了
    let echo = tools
        .iter()
        .find(|t| t.spec().name == "mcp_probe__echo")
        .expect("没找到 echo");
    let out = echo
        .call(r#"{"text": "端到端通了"}"#)
        .await
        .expect("echo 调用失败");
    assert!(out.contains("端到端通了"), "echo 没回显：{out}");

    // add：断言**算出来的值** ⇒ 证明 server 真执行了
    //
    // ⚠️⚠️ 别用「19 + 23 = 42」这种好记的数：我第一版就是这么写的，
    // 然后做负向验证（把 server 的 add 改成永远返回 "42"）—— **测试照样绿**。
    // 42 既是正确答案又是假答案，区分不了。
    //
    // ⇒ 用**两个不同的算式**，且都不是常见常量。常量实现不可能同时满足。
    let add = tools
        .iter()
        .find(|t| t.spec().name == "mcp_probe__add")
        .expect("没找到 add");

    let out1 = add
        .call(r#"{"a": 1234, "b": 8766}"#)
        .await
        .expect("add 调用失败");
    assert!(out1.contains("10000"), "端到端算错了（期望 10000）：{out1}");

    let out2 = add
        .call(r#"{"a": 7, "b": 12}"#)
        .await
        .expect("add 调用失败");
    assert!(out2.contains("19"), "端到端算错了（期望 19）：{out2}");
}

/// 负向：server 端不存在的工具，调了必须报错（不许静默成功）
#[tokio::test]
async fn 调不存在的工具_报错() {
    use ides_core::tool::Tool;

    let (mount, caller) = setup();
    let caller2 = Arc::clone(&caller);
    let tools = WorkbenchTool::from_mount(&mount, caller2);

    // 硬造一个指向不存在工具的执行体
    let fake = WorkbenchTool::from_descriptor(
        "probe",
        &legion_core::domain::agent::ToolDescriptor {
            icons: vec![],
            name: "no_such_tool".to_string(),
            description: None,
            input_schema: None,
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        caller,
    );

    let r = fake.call("{}").await;
    assert!(r.is_err(), "调不存在的工具居然成功了：{r:?}");

    // 顺便确认正常的还能用（没被上面那次失败污染）
    let echo = tools
        .iter()
        .find(|t| t.spec().name == "mcp_probe__echo")
        .expect("没找到 echo");
    assert!(echo.call(r#"{"text":"still ok"}"#).await.is_ok());
}

// ───────────────────── ③ 带点的 server id（#892）─────────────────────

/// ⭐⭐ **#892 的集成判据**：私有 MCP 的 `server_id` 是 `<agent>.<short>`（带点），
/// 进 schema 的名字必须合法，**而且还得真调得通**。
///
/// 两半都必须验：
/// - 只验名字 ⇒ 可能「名字干净了，调用打到不存在的 server 上」
/// - 只验调用 ⇒ 可能「调得通，但 schema 里还是带点的名字，直连上游照样 400」
#[tokio::test]
async fn 带点的_server_id_名字合法且真调得通() {
    // 跟 `config()` 只差一个 id：这是私有 MCP 的真实形状（`qualify` 拼出来的）
    let mut cfg = config();
    cfg.id = "t1.probe".to_string();

    let mut m = McpManager::new();
    m.register(cfg).expect("注册带点 id 的 server 失败");
    m.start("t1.probe").expect("带点 id 的 server 起不来");
    let mount = m.mount("t1.probe").expect("mount 失败");
    let caller: Arc<dyn WorkbenchCaller> = Arc::new(TestCaller { mcp: Mutex::new(m) });

    let set = legion_toolset(ToolDeps::new(LegionScope::bare(tmp_ws())).with_workbenches(
        WorkbenchBinding {
            mounts: vec![mount],
            caller,
        },
    ));
    let names: Vec<String> = set.specs().iter().map(|s| s.name.clone()).collect();

    assert!(
        names.contains(&"mcp_t1_probe__echo".to_string()),
        "带点 id 清洗后的名字不对：{names:?}"
    );
    // 全部名字都得合上游正则 —— 不只 echo 一个
    for n in &names {
        assert!(
            !n.is_empty()
                && n.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
            "工具集里出现了不合 ^[a-zA-Z0-9_-]+$ 的名字：{n}（全部：{names:?}）"
        );
    }

    // ⭐ 真调一次：执行路径用的必须是**原始** server_id（那个点没被打进调用）
    let echo = set.get("mcp_t1_probe__echo").expect("工具集里没有 echo");
    let out = echo
        .call(r#"{"text": "点没打坏执行"}"#)
        .await
        .expect("echo 调用失败 —— 说明清洗把执行路径也改了");
    assert!(out.contains("点没打坏执行"), "echo 没回显：{out}");
}
