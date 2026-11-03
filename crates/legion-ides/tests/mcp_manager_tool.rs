//! **`legion_mcp` 的端到端验收**（issue #175）。
//!
//! # 这批测试守什么
//!
//! 守的是「**agent 真能自己装 / 卸 / 挂 / 摘**」这五条路 ——
//! 不是 `McpManager` 能不能起进程（那是它的测试）。
//!
//! # ⚠️ 这里**不起真 MCP server**
//!
//! - 真装一个要联网 / 装 npm 包，CI 上不稳定
//! - `install` 的**握手失败路径**恰好是这里最该验的（它保留现场）
//!
//! 「装一个真 server 并调通」留给慢通道手验（`mcp_e2e_probe` 那个 example）。
//!
//! # ⚠️ 每条都要有验证力
//!
//! 「调 `remove` 不报错」不能证明文件真删了 —— 要断言**文件不存在**。
//! 「调 `detach` 不报错」不能证明 server 还在跑 —— 要断言**配置文件还在**。

use std::sync::{Arc, Mutex};

use ides_core::tool::Tool;
use legion_core::McpManager;
use legion_ides::mcp_manager_tool::LegionMcpTool;
use legion_ides::mcp_registry::McpRegistry;

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("legion-mcp-tool-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 造一个工具 + 返回它的三样共享状态（测断言要用）。
fn make(
    tag: &str,
    agent: Option<&str>,
) -> (
    LegionMcpTool,
    Arc<Mutex<McpRegistry>>,
    Arc<Mutex<McpManager>>,
    std::path::PathBuf,
) {
    let dir = tmpdir(tag);
    let registry = Arc::new(Mutex::new(McpRegistry::new()));
    let manager = Arc::new(Mutex::new(McpManager::new()));
    let tool = LegionMcpTool::new(
        agent,
        Arc::clone(&registry),
        Arc::clone(&manager),
        dir.clone(),
    );
    (tool, registry, manager, dir)
}

/// 调一次工具，返回 JSON（失败原样返回 Err 的文本）。
async fn call(tool: &LegionMcpTool, args: serde_json::Value) -> Result<serde_json::Value, String> {
    let s = tool
        .call(&args.to_string())
        .await
        .map_err(|e| format!("{e:#}"))?;
    Ok(serde_json::from_str(&s).expect("返回的应该是 JSON"))
}

// ═══════════════ list ═══════════════

#[tokio::test]
async fn list_空空如也时不报错() {
    let (tool, ..) = make("list-empty", Some("t1"));
    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert_eq!(out["count"], 0);
    assert!(out["servers"].as_array().unwrap().is_empty());
}

/// ⚠️ 没有 agent 身份 ⇒ **如实说不知道**，不能瞎挂
#[tokio::test]
async fn 没有_agent_身份时_list_报错而不是撒谎() {
    let (tool, ..) = make("no-agent", None);
    let e = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap_err();
    assert!(
        e.contains("没有 agent 身份"),
        "要说清是「不知道我是谁」，不是说「你没有 MCP」：{e}"
    );
}

// ═══════════════ install（校验路径）═══════════════

#[tokio::test]
async fn install_需要_id() {
    let (tool, ..) = make("no-id", Some("t1"));
    let e = call(&tool, serde_json::json!({"action": "install"}))
        .await
        .unwrap_err();
    assert!(e.contains("id"), "{e}");
}

/// ⚠️ id 会变成文件名 ⇒ 非法字符要挡（跟 loader 同一套规则）
#[tokio::test]
async fn install_拒绝非法_id() {
    let (tool, _, _, dir) = make("bad-id", Some("t1"));
    for bad in ["中文", "带 空格", "../逃逸", ".hidden"] {
        let e = call(
            &tool,
            serde_json::json!({"action": "install", "id": bad, "command": "echo"}),
        )
        .await
        .unwrap_err();
        assert!(e.contains("只能"), "id={bad:?} 应该被挡：{e}");
    }
    // ⚠️ 关键：一个文件都不该写出去
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        0,
        "非法 id 不许落盘"
    );
}

#[tokio::test]
async fn install_stdio_需要_command() {
    let (tool, ..) = make("no-cmd", Some("t1"));
    let e = call(
        &tool,
        serde_json::json!({"action": "install", "id": "x", "transport": "stdio"}),
    )
    .await
    .unwrap_err();
    assert!(e.contains("command"), "{e}");
}

#[tokio::test]
async fn install_http_需要_url() {
    let (tool, ..) = make("no-url", Some("t1"));
    let e = call(
        &tool,
        serde_json::json!({"action": "install", "id": "x", "transport": "http"}),
    )
    .await
    .unwrap_err();
    assert!(e.contains("url"), "{e}");
}

/// ⭐⭐ **握手失败 ⇒ 保留配置**（照 ides：让 agent 自己修，别删了让他重写）
///
/// 这里用一个必然不存在的命令 —— spawn 就失败。
#[tokio::test]
async fn install_握手失败时保留_toml_并说清原因() {
    let (tool, _, _, dir) = make("handshake-fail", Some("t1"));
    let e = call(
        &tool,
        serde_json::json!({
            "action": "install",
            "id": "broken",
            "command": "legion-definitely-not-a-real-command-xyz",
            "args": []
        }),
    )
    .await
    .unwrap_err();

    // ① 错误信息要说清「配置留着」+ 在哪
    assert!(e.contains("握手失败"), "{e}");
    assert!(e.contains("配置文件留着"), "{e}");
    assert!(e.contains("broken.toml"), "{e}");
    // ② 而且要给出下一步（自己修 / remove）
    assert!(e.contains("remove"), "否认之后必须给替代方案：{e}");

    // ③ ⭐ 文件真的还在（不是嘴上说说）
    let path = dir.join("broken.toml");
    assert!(path.exists(), "握手失败不该删配置");
    // ④ 而且内容是可读的 toml（不是半残）
    let body = std::fs::read_to_string(&path).unwrap();
    assert!(body.contains("transport = \"stdio\""), "{body}");
    assert!(
        body.contains("legion-definitely-not-a-real-command-xyz"),
        "{body}"
    );
}

// ═══════════════ remove ═══════════════

#[tokio::test]
async fn remove_不存在的_server_要报错() {
    let (tool, ..) = make("rm-missing", Some("t1"));
    let e = call(&tool, serde_json::json!({"action": "remove", "id": "nope"}))
        .await
        .unwrap_err();
    assert!(e.contains("没有叫"), "{e}");
}

// ═══════════════ attach / detach ═══════════════

#[tokio::test]
async fn attach_不存在的_server_要提示先_install() {
    let (tool, ..) = make("attach-missing", Some("t1"));
    let e = call(&tool, serde_json::json!({"action": "attach", "id": "nope"}))
        .await
        .unwrap_err();
    assert!(e.contains("install"), "要说清下一步：{e}");
}

/// ⚠️ 没有 agent 身份 ⇒ `attach` **不能瞎挂**（不然会挂到不存在的 agent 上）
#[tokio::test]
async fn 没有_agent_身份时_attach_报错() {
    let (tool, registry, manager, _) = make("attach-no-agent", None);
    // 先造一个真 server（inprocess 好起）
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            id: "x".into(),
            name: "x".into(),
            transport: legion_core::domain::mcp::McpTransport::Stdio {
                command: "echo".into(),
                args: vec![],
                env: vec![],
            },
        })
        .unwrap();

    let e = call(&tool, serde_json::json!({"action": "attach", "id": "x"}))
        .await
        .unwrap_err();
    assert!(e.contains("没有 agent 身份"), "{e}");

    // ⚠️ 关键：不许挂到任何 agent 上（哪怕空字符串）
    assert!(
        registry.lock().unwrap().servers_of("").is_empty(),
        "不许退化成一个空 agent_id"
    );
}

// ═══════════════ 未知 action ═══════════════

#[tokio::test]
async fn 未知_action_要列出可用的() {
    let (tool, ..) = make("bad-action", Some("t1"));
    let e = call(&tool, serde_json::json!({"action": "enable"}))
        .await
        .unwrap_err();
    // ⚠️ enable 是**故意不做的**（#175 的核心判据）—— 报错要列可用的
    assert!(e.contains("不认识的 action"), "{e}");
    assert!(e.contains("attach"), "要列出可用的：{e}");
    assert!(e.contains("detach"), "要列出可用的：{e}");
}
