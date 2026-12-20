//! **装配验收**（#1645）：`legion_toolset` 真的把 MCP 探针调用口接进了 `watchdog_start`。
//!
//! 单测 `watchdog_tool::tests` 验的是「工具层自己拿得到调用口时整条路通」；
//! 这条验的是**生产装配那条线**：`scope.mcp()` → `with_mcp_probe(HostMcpProbe)`。
//!
//! 判据：同一个 mcp 探针请求，**有 MCP 能力的 scope** 报「没有这个 server」（授权没过），
//! **没有 MCP 能力的 scope** 报「没有 MCP 能力」—— 两句话不能混（实话说清楚卡在哪层）。

mod common;

use std::sync::{Arc, Mutex};

use legion_ides::mcp_registry::McpRegistry;
use legion_ides::scope::LegionScope;
use legion_ides::tools::{legion_toolset, ToolDeps};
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
