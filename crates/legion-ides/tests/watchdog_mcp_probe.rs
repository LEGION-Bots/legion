//! **装配验收**（#1645）：`legion_toolset` 真的把 MCP 探针调用口接进了 `watchdog_start`。
//!
//! 单测 `watchdog_tool::tests` 验的是「工具层自己拿得到调用口时整条路通」；
//! 这条验的是**生产装配那条线**：`scope.mcp()` → `with_mcp_probe(HostMcpProbe)`。
//!
//! 判据：同一个 mcp 探针请求，**有 MCP 能力的 scope** 报「没有这个 server」（授权没过），
//! **没有 MCP 能力的 scope** 报「没有 MCP 能力」—— 两句话不能混（实话说清楚卡在哪层）。

mod common;

use std::sync::{Arc, Mutex};

use common::Recorder;
use legion_core::domain::agent::{AgentIdentity, AgentSpec};
use legion_core::{AgentHost, WorkbenchMount};
use legion_ides::mcp_registry::McpRegistry;
use legion_ides::scope::LegionScope;
use legion_ides::tools::{legion_toolset, ToolDeps};
use legion_ides::IdesAgentHost;
use serde_json::Value;

fn mcp_call_args(tag: &str) -> String {
    format!(
        r#"{{"tag":"{tag}","matchRegex":"^SUCCEEDED$","mcp":{{"server":"nope","tool":"get_task"}}}}"#
    )
}

#[tokio::test]
async fn watchdog_start_有mcp能力的scope_探针被接上并走授权判据() {
    let home = common::temp_home("legion-wd-mcp-wired-");
    let db = Arc::new(legion_core::db::Db::open_in_memory().expect("内存库"));
    let scope = LegionScope::with_audit(home.clone(), db, "t1").with_mcp(
        Arc::new(Mutex::new(McpRegistry::new())),
        Arc::new(Mutex::new(legion_core::McpManager::new())),
        home.join("mcp"),
    );
    let toolset = legion_toolset(ToolDeps::new(scope));
    let tool = toolset.get("watchdog_start").expect("watchdog_start 要装");
    let out = tool.call(&mcp_call_args("wd-wire-a")).await.unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["error"], "start_failed", "{out}");
    let msg = v["message"].as_str().unwrap();
    assert!(
        msg.contains("没有这个 server"),
        "接了 HostMcpProbe 才会走到授权判据：{msg}"
    );
}

#[tokio::test]
async fn watchdog_start_无mcp能力的scope_明说没有_mcp_能力() {
    let home = common::temp_home("legion-wd-mcp-bare-");
    let db = Arc::new(legion_core::db::Db::open_in_memory().expect("内存库"));
    // 故意不 with_mcp —— 跟测试 / 探针路径同形
    let scope = LegionScope::with_audit(home.clone(), db, "t1");
    let toolset = legion_toolset(ToolDeps::new(scope));
    let tool = toolset.get("watchdog_start").expect("watchdog_start 要装");
    let out = tool.call(&mcp_call_args("wd-wire-b")).await.unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["error"], "start_failed", "{out}");
    let msg = v["message"].as_str().unwrap();
    assert!(
        msg.contains("MCP 能力"),
        "没有调用口要说「没有 MCP 能力」，不能说成「没有这个 server」：{msg}"
    );
}

// ═══════════════════════ 生产装配路径（#1827）═══════════════════════
//
// ⚠️ 上面两条走的是 `legion_toolset(ToolDeps::new(scope))` —— 自己手搓 scope。
// 生产**不走那条**：`IdesAgentHost::create` → `assemble_*` 造的是 `bare` scope，
// MCP 能力是在 `host.rs` 里跟 `legion_mcp` 同一处补装的。
// 2026-12-28 真机就是栽在这个差上：上面两条全绿，而生产的 `watchdog_start`
// 压根没有 probe（一调 MCP 探针就报「没有 MCP 能力」）。
// ⇒ 下面两条**从 `IdesAgentHost` 造**（真 host + 真 create），不许再手搓 scope。

fn prod_spec(home: &std::path::Path, id: &str) -> AgentSpec {
    AgentSpec::new(
        AgentIdentity {
            id: id.into(),
            home: home.to_path_buf(),
            workspace: home.join("workspace"),
        },
        home.join("config.toml"),
        Vec::<WorkbenchMount>::new(),
        Vec::new(),
        None,
    )
}

fn prod_host(home: &std::path::Path, with_mcp: bool) -> IdesAgentHost {
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![])) as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");
    if with_mcp {
        host.with_mcp(
            Arc::new(Mutex::new(legion_core::McpManager::new())),
            home.join("mcp"),
        )
    } else {
        host
    }
}

/// ⚠️ 用同步 `#[test]`，不用 `#[tokio::test]`：`IdesAgentHost` 自己持有一个
/// tokio runtime，在 async 上下文里 drop 它会 panic（"Cannot drop a runtime
/// in a context where blocking is not allowed"）。工具调用另起一个 current_thread
/// runtime `block_on` 就行。
fn prod_watchdog_start_out(
    host: &IdesAgentHost,
    home: &std::path::Path,
    id: &str,
    tag: &str,
) -> String {
    let spec = prod_spec(home, id);
    let handle = host.create(&spec, Recorder::new()).expect("create");
    let toolset = host
        .toolset_of(&handle)
        .expect("create 后 toolsets 表里要有这个 agent");
    let tool = toolset.get("watchdog_start").expect("watchdog_start 要装");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime");
    rt.block_on(tool.call(&mcp_call_args(tag)))
        .expect("调用本身不该 Err")
}

#[test]
fn 生产装配路径_宿主有mcp能力_watchdog_start探针被接上() {
    let home = common::temp_home("legion-wd-prod-mcp-");
    let host = prod_host(&home, true);
    let out = prod_watchdog_start_out(&host, &home, "t1", "wd-prod-a");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["error"], "start_failed", "{out}");
    let msg = v["message"].as_str().unwrap();
    assert!(
        msg.contains("没有这个 server"),
        "生产路径的 watchdog_start 也要带 HostMcpProbe、走到授权判据（不能报「没有 MCP 能力」）：{msg}"
    );
}

#[test]
fn 生产装配路径_宿主没装mcp能力_仍明说没有_mcp_能力() {
    let home = common::temp_home("legion-wd-prod-bare-");
    let host = prod_host(&home, false);
    let out = prod_watchdog_start_out(&host, &home, "t1", "wd-prod-b");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["error"], "start_failed", "{out}");
    let msg = v["message"].as_str().unwrap();
    assert!(
        msg.contains("MCP 能力"),
        "宿主没装 MCP 能力时仍应如实说「没有 MCP 能力」：{msg}"
    );
}
