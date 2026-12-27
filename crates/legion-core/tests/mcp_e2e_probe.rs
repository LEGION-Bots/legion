//! **端到端**：真 manager → 真子进程 server → 真握手 → 真工具调用。
//!
//! # 为什么要这一层（`workbench_wiring.rs` 之外）
//!
//! `workbench_wiring.rs` 验的是**装配链**，但用的是假 caller ——
//! 它证明不了「MCP 连接真的能调到工具」。这批测试补上那一段：
//!
//! ```text
//! McpManager.register(真配置) → start() → 真 spawn python 子进程
//!      → initialize 握手 → tools/list → mount() → WorkbenchMount
//!      → 装配进 agent → agent 真调 → 打到真 server → 拿回真结果
//! ```
//!
//! # 为什么用 python 子进程而不是 npx
//!
//! `npx` 要下载包（几秒到几十秒，且依赖网络）。这个 fixture 是**一个文件**，
//! 零依赖、毫秒级起、离线可跑。测的是**接线**，不是某个具体 server。
//!
//! fixture：`tests/fixtures/minimal_mcp_server.py`
//!
//! # ⚠️ 需要 python3 在 PATH 里
//!
//! CI 上一般都有；没有的话这组测试会明确报「起不来」，不会静默通过。

use std::path::PathBuf;

use legion_core::domain::mcp::{McpServerConfig, McpServerStatus, McpTransport};
use legion_core::McpManager;

/// fixture 的绝对路径（`CARGO_MANIFEST_DIR` = `crates/legion-core`）
fn server_script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/minimal_mcp_server.py")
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

/// 起一个真的 manager（已 register + start）
fn started_manager() -> McpManager {
    let mut m = McpManager::new();
    m.register(config()).expect("注册失败");
    m.start("probe")
        .expect("server 起不来（python3 在 PATH 里吗？）");
    m
}

// ───────────────────── ① 握手 ─────────────────────

#[test]
fn 真子进程_server_能握手并报出工具() {
    let m = started_manager();

    let status = m
        .list()
        .into_iter()
        .find(|(id, _, _)| *id == "probe")
        .map(|(_, _, s)| s)
        .expect("注册表里没有 probe");

    let cap = match status {
        McpServerStatus::Ready(c) => c,
        other => panic!("server 没就绪：{other:?}"),
    };

    assert_eq!(cap.server_name, "legion-minimal-probe");
    let names: Vec<&str> = cap.tools.iter().map(|t| t.name.as_str()).collect();
    assert!(names.contains(&"echo"), "少了 echo：{names:?}");
    assert!(names.contains(&"add"), "少了 add：{names:?}");
    assert!(names.contains(&"secret"), "少了 secret：{names:?}");
}

// ───────────────────── ② visibility 过滤（真 server） ─────────────────────

/// ⭐ 这是这批测试**最有价值**的一条。
///
/// `is_agent_visible()` 的过滤是 2026-11-02 才补上的（之前生产代码零调用，
/// 只有单测守着）。现在有一个**真 server** 报出 `visibility: ["app"]` 的工具，
/// 能端到端验「agent 的工具面里真的没有它」。
#[test]
fn app_only_的工具不出现在_agent_工具面里() {
    let m = started_manager();
    let mount = m.mount("probe").expect("mount 失败");

    // server 自报三个工具
    assert_eq!(mount.tools.len(), 3, "server 该报 3 个工具");

    // 但 agent 只该看见两个
    let agent_visible: Vec<&str> = mount
        .tools
        .iter()
        .filter(|t| t.is_agent_visible())
        .map(|t| t.name.as_str())
        .collect();

    assert!(
        !agent_visible.contains(&"secret"),
        "app-only 的 secret 漏给 agent 了：{agent_visible:?}"
    );
    assert_eq!(
        agent_visible.len(),
        2,
        "agent 该看见 2 个工具，实际：{agent_visible:?}"
    );
    assert!(agent_visible.contains(&"echo"));
    assert!(agent_visible.contains(&"add"));

    // 顺便确认 visibility 真的被解析出来了（不是恰好为 None 蒙对的）
    let secret = mount.tools.iter().find(|t| t.name == "secret").unwrap();
    assert_eq!(
        secret.visibility.as_deref(),
        Some(&["app".to_string()][..]),
        "visibility 没解析出来"
    );
}

// ───────────────────── ③ 真调工具 ─────────────────────

#[test]
fn manager_能调到真_server_的_echo() {
    let mut m = started_manager();
    let out = m
        .call_tool("probe", "echo", serde_json::json!({"text": "你好 legion"}))
        .expect("调用失败");

    // MCP 的 CallToolResult 形状：content 是数组
    let text = out["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("你好 legion"), "返回值不对：{out}");
}

#[test]
fn manager_能调到真_server_的_add() {
    let mut m = started_manager();
    let out = m
        .call_tool("probe", "add", serde_json::json!({"a": 19, "b": 23}))
        .expect("调用失败");

    let text = out["content"][0]["text"].as_str().unwrap_or_default();
    // ⚠️ 断言**算出来的值**，不是「有返回就行」——
    //    后者 server 回个常量也能过
    assert_eq!(text, "42", "算错了：{out}");
}

#[test]
fn 调不存在的工具_报错而不是静默成功() {
    let mut m = started_manager();
    let r = m.call_tool("probe", "no_such_tool", serde_json::json!({}));
    assert!(r.is_err(), "调不存在的工具居然成功了：{r:?}");
}

#[test]
fn 调不存在的_server_报错() {
    let mut m = started_manager();
    let r = m.call_tool("no_such_server", "echo", serde_json::json!({}));
    assert!(r.is_err(), "不存在的 server 居然调成功了：{r:?}");
}

// ───────────────────── ④ 全链路（在别处） ─────────────────────

// ⚠️ **全链路测试不在这里** —— 它在 `legion-ides/tests/mcp_e2e_probe.rs`。
//
// 原因：`legion-ides` 依赖 `legion-core`，反向不行（会成环）。
// 「真 server → 装配进工具集」那一段要用 `legion_toolset`（工具集在 ides 侧），
// 所以只能住在 ides 那边。
//
// 本文件只管 **core 自己的那一段**：真 manager ↔ 真子进程 server。
