//! `legion_mcp install/remove` 通知界面的**接线**断言（#1691）。
//!
//! # 这个测试守什么
//!
//! 真正的端到端（agent 装一个 server → 前端收到 `domain:changed{mcp}`）需要
//! 一个能完成 MCP 握手的测试 server，而现有单测的 `/bin/true` 握手必失败 ——
//! 拿它测会**假绿**（成功分支根本不进）。所以这里退一步，用**源码接线断言**
//! 钉住整条链上的每一处注入点：
//!
//! ```text
//! 壳 main.rs: TauriMcpNotifier::new → AgentService::new → setup attach
//!   → agent_cmds: .with_mcp_notifier → host.with_mcp_notifier
//!     → host.create: ToolDeps.mcp_notify + 生产路径 tool.with_notifier
//!       → legion_toolset: scope 路径 tool.with_notifier
//!         → LegionMcpTool.action_install/action_remove 成功 → notify_changed()
//!           → TauriMcpNotifier.changed → change_events::mcp_changed
//!             → 前端 change-wire: DOMAIN_HANDLERS.mcp → mcpStore.loadInstalled
//! ```
//!
//! ⚠️ 中间**漏任何一行，工具照旧成功、配置照旧落盘，只是右栏启动台不刷** ——
//! 跟 `todo_notify_wire.rs` 同一个病，而且这个连面板都不打开，没人会发现。
//! 所以每一处注入点都要能被「删了就红」钉住。
//!
//! # ⚠️ 慢通道未验，如实说
//!
//! Rust emit → 前端 listen 是 Tauri 真机 IPC，agent 验不了；这里只保证
//! 「链路上每一处都接上了」+「前端收到事件后会调 loadInstalled」。

use std::path::PathBuf;

fn repo_src(rel: &str) -> String {
    // CARGO_MANIFEST_DIR = crates/legion-ides；tests/ 下的源文件相对它
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("读不到 {rel}：{e}"))
}

/// 断言 `src` 里 `needle` 至少出现 `n` 次；报错说清是哪个文件、找什么。
fn assert_count(src: &str, needle: &str, n: usize, what: &str) {
    let got = src.matches(needle).count();
    assert!(
        got >= n,
        "{what}：在源码里只找到 {got} 处 `{needle}`（需要 >= {n}）"
    );
}

/// ⭐ 执行体：install / remove 成功路径都调了 notify_changed。
#[test]
fn action_install_and_remove_call_notify_changed() {
    let src = repo_src("src/mcp_manager_tool.rs");
    // 一次在 notify_changed 方法定义里（`fn notify_changed`），两次在成功路径调用。
    // 分开数：调用形态 `self.notify_changed();` 应恰好 2 处（install + remove）。
    assert_count(
        &src,
        "self.notify_changed();",
        2,
        "install 和 remove 两条成功路径都要通知界面",
    );
}

/// ⭐ 两条装配路径都注入了 notifier（漏一条 = 那条路径装完不刷）。
#[test]
fn both_assembly_paths_inject_the_notifier() {
    let tools = repo_src("src/tools.rs");
    assert_count(
        &tools,
        "mcp_tool = mcp_tool.with_notifier(n);",
        1,
        "tools.rs 的 scope 装配路径要给 LegionMcpTool 注入 notifier",
    );
    let host = repo_src("src/host.rs");
    assert_count(
        &host,
        "tool = tool.with_notifier(Arc::clone(n));",
        1,
        "host.rs 的生产装配路径要给 LegionMcpTool 注入 notifier",
    );
    assert_count(
        &host,
        "mcp_notify: self.mcp_notifier.as_ref().map(Arc::clone),",
        1,
        "host.rs 要把 notifier 传进 AssembleOpts",
    );

    // ⭐ assembly.rs 这一层（#1691 第一次实现时漏掉，cargo check 才抓到）：
    //    AssembleOpts.mcp_notify → ToolDeps.mcp_notify 的传递。两处 assemble 都要有。
    let assembly = repo_src("src/assembly.rs");
    assert_count(
        &assembly,
        "deps = deps.with_mcp_notify(n);",
        2,
        "assembly.rs 两处 assemble 都要把 mcp_notify 传进 ToolDeps",
    );
}

/// ⭐ 壳层：造 notifier、注入 host、setup attach，三处都在。
///
/// 这几处在 webui crate，路径跨 crate —— 用相对 legion-ides 的 `../legion-webui`。
#[test]
fn shell_creates_injects_and_attaches_the_notifier() {
    let main = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../legion-webui/src-tauri/src/main.rs"),
    )
    .expect("读 main.rs");
    assert_count(
        &main,
        "mcp_notifier::TauriMcpNotifier::new()",
        1,
        "main.rs 要造 TauriMcpNotifier",
    );
    assert_count(
        &main,
        "svc.attach_mcp_notifier(app.handle().clone());",
        1,
        "setup 要把窗口句柄补进 notifier",
    );

    let cmds = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../legion-webui/src-tauri/src/agent_cmds.rs"),
    )
    .expect("读 agent_cmds.rs");
    assert_count(
        &cmds,
        ".with_mcp_notifier(Arc::clone(&mcp_notifier)",
        1,
        "agent_cmds 要把 notifier 注入 host",
    );
}

/// ⭐ 前端：PlatformDomain 有 mcp，且 handler 调 loadInstalled。
#[test]
fn frontend_registers_the_mcp_domain_handler() {
    let wire = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../legion-webui/src/lib/platform/change-wire.ts"),
    )
    .expect("读 change-wire.ts");
    assert_count(&wire, "mcp: () => {", 1, "change-wire.ts 要登记 mcp 域");
    assert_count(
        &wire,
        "void mcpStore.loadInstalled();",
        1,
        "mcp 域要重拉 server 清单",
    );

    let contract = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../legion-webui/src/lib/ipc/contract.ts"),
    )
    .expect("读 contract.ts");
    assert!(contract.contains("\"mcp\""), "PlatformDomain 要含 \"mcp\"");
}
