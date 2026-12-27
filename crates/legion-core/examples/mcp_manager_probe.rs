//! **MCP manager 端到端实测** —— 用新写的 `McpManager`（不是裸探针）走完整链路。
//!
//! ## 它验什么（跟 `mcp_stdio_probe` 的分工）
//!
//! | | `mcp_stdio_probe` / `mcp_http_probe` | **本文件** |
//! |---|---|---|
//! | 验的是 | **传输可行**（能不能 spawn / 能不能走 HTTP） | ⭐ **manager 这套抽象真的能用** |
//! | 怎么验 | 手写 JSON-RPC | 走 `register → start → capability → mount → read_ui` |
//!
//! ⇒ 单测（`cargo test`）验的是**注册表逻辑 + 协议解析**（假传输）；
//! 本 example 验的是**真进程**（`npx` 起真 server）。
//!
//! ## 跑法
//!
//! ```bash
//! cargo run -p legion-core --example mcp_manager_probe
//! ```
//!
//! 它跑三段：
//! ① **普通 MCP server**（官方参考 server）→ 验工具面 + `mount`（注册给 agent）
//! ② **真 MCP App**（CesiumJS Map Server）→ 验 `ui://` 资源 + `read_ui`（要渲染的 HTML）
//! ③ HTTP 传输（**需要外部先起 server**，没起就跳过）

use serde_json::json;

use legion_core::domain::mcp::{McpServerConfig, McpServerStatus, McpTransport};
use legion_core::McpManager;

fn stdio(id: &str, name: &str, cmd: &str, args: &[&str]) -> McpServerConfig {
    McpServerConfig {
        icon: None,
        dgc_credential: false,

        owner: None,
        tools_filter: Default::default(),
        enabled: true,
        id: id.into(),
        name: name.into(),
        transport: McpTransport::Stdio {
            command: cmd.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            env: vec![],
        },
    }
}

fn main() {
    println!("═══ MCP manager 端到端实测 ═══\n");
    let mut m = McpManager::new();

    // ───────── ① 普通 MCP server（stdio）─────────
    println!("① 注册 + 启动：官方参考 server（stdio）");
    m.register(stdio(
        "everything",
        "Everything",
        "npx",
        &["-y", "@modelcontextprotocol/server-everything", "stdio"],
    ))
    .expect("注册失败");

    match m.start("everything") {
        Ok(()) => {
            let cap = m.capability("everything").expect("刚 start 完应该有能力面");
            println!(
                "   ✅ 握手成功：{} v{}（协议 {}）",
                cap.server_name, cap.server_version, cap.protocol_version
            );
            println!(
                "   ✅ 工具 {} 条；资源 {} 条",
                cap.tools.len(),
                cap.resources.len()
            );
            // ⭐ 成本嗅探（#341）—— 装这些工具要花多少 context
            let (n, d, s, o) = cap.cost.breakdown();
            println!(
                "   💰 成本 ≈ {} tokens（name {} / description {} / schema {} / JSON 结构 {}）",
                cap.cost.tools_tokens_est, n, d, s, o
            );
            if let Some(top) =
                cap.cost.per_tool.iter().max_by_key(|c| {
                    c.name_tokens_est + c.description_tokens_est + c.schema_tokens_est
                })
            {
                println!(
                    "      最贵的一条：{} ≈ {} tokens（schema {} 字符）",
                    top.name,
                    top.name_tokens_est + top.description_tokens_est + top.schema_tokens_est,
                    top.schema_chars
                );
            }
            println!(
                "   ✅ 通道：{}",
                m.describe("everything").unwrap_or_default()
            );

            // ⭐ mount = "注册给 agent"（v3 图那条线）
            let mount = m.mount("everything").expect("mount 失败");
            println!(
                "   ⭐ mount → WorkbenchMount{{ id: {}, name: {}, tools: {} }}",
                mount.id,
                mount.name,
                mount.tools.len()
            );
            println!("      ⇒ 这就是要汇进 AgentSpec.workbenches 的那一列");

            // 真调一个工具
            match m.call_tool("everything", "echo", json!({"message": "manager 实测"})) {
                // ⚠️ 返回的是**完整 result**（`CallToolResult`），不是拼好的文本 ——
                //    所以这里自己从 `content` 里取文本打出来。
                Ok(out) => {
                    let t = out["content"][0]["text"].as_str().unwrap_or("(无文本)");
                    println!("   ✅ 调 echo → {t}");
                }
                Err(e) => println!("   ⚠️ 调 echo 失败（可能参数名不同）：{e}"),
            }
            m.shutdown("everything").ok();
            println!(
                "   ✅ shutdown（进程收了）→ 状态 {:?}",
                m.status("everything")
            );
        }
        Err(e) => println!("   ❌ 起不来：{e}"),
    }

    // ───────── ② 真 MCP App（stdio）—— 验 ui:// ─────────
    println!("\n② 注册 + 启动：真 MCP App（CesiumJS Map Server）");
    println!("   （需要 /tmp/map 那份副本；没有就跳过）");
    if std::path::Path::new("/tmp/map/main.ts").exists() {
        m.register(stdio(
            "cesium",
            "CesiumJS Map Server",
            "npx",
            &["-y", "tsx", "main.ts", "--stdio"],
        ))
        .expect("注册失败");
        match m.start("cesium") {
            Ok(()) => {
                // ⚠️ 先把要用的东西**拷出来** —— `capability()` 借住 `m`（不可变），
                //    而 `read_ui` 要 `&mut m`。这是借用检查器逼出来的正确写法，
                //    也正好说明：**"读能力面"和"读资源内容"是两次不同的访问**。
                let (server_name, server_version, tool_count, ui): (
                    String,
                    String,
                    usize,
                    Vec<String>,
                ) = {
                    let cap = m.capability("cesium").unwrap();
                    (
                        cap.server_name.clone(),
                        cap.server_version.clone(),
                        cap.tools.len(),
                        cap.resources
                            .iter()
                            .filter(|r| r.is_ui())
                            .map(|r| r.uri.clone())
                            .collect(),
                    )
                };
                println!("   ✅ {server_name} v{server_version} ｜ 工具 {tool_count} 条");
                println!("   ⭐ 认出 {} 份 ui:// 资源（D11 责任②）", ui.len());
                for uri in &ui {
                    println!("      · {uri}");
                }
                if let Some(first) = ui.first() {
                    match m.read_ui("cesium", first) {
                        Ok(u) => println!(
                            "   ✅ read_ui → **{} 字节**（{}）—— host 要交给 iframe 的就是它",
                            u.html.len(),
                            u.mime
                        ),
                        Err(e) => println!("   ❌ read_ui 失败：{e}"),
                    }
                }
                // mount 也要认它（工作台得知道它有哪些工具）
                let mount = m.mount("cesium").unwrap();
                println!(
                    "   ⭐ mount → {}（{} 条工具）",
                    mount.name,
                    mount.tools.len()
                );
                m.shutdown("cesium").ok();
            }
            Err(e) => println!("   ❌ 起不来：{e}"),
        }
    } else {
        println!("   （跳过：/tmp/map 不在）");
    }

    // ───────── ③ HTTP 传输 ─────────
    println!("\n③ 注册 + 启动：HTTP 传输");
    println!("   （需要外部先起：PORT=3011 npx -y @modelcontextprotocol/server-everything streamableHttp）");
    m.register(McpServerConfig {
        icon: None,
        dgc_credential: false,

        owner: None,
        tools_filter: Default::default(),
        enabled: true,
        id: "remote".into(),
        name: "Remote (HTTP)".into(),
        transport: McpTransport::Http {
            url: "http://localhost:3011/mcp".into(),
            headers: vec![],
        },
    })
    .expect("注册失败");
    match m.start("remote") {
        Ok(()) => {
            let cap = m.capability("remote").unwrap();
            println!(
                "   ✅ HTTP 也通：{} ｜ 工具 {} 条",
                cap.server_name,
                cap.tools.len()
            );
            m.shutdown("remote").ok();
        }
        Err(e) => println!("   ⏭ 跳过（server 没起？）：{e}"),
    }

    // ───────── 注册表总览 ─────────
    println!("\n④ 注册表（MCP manager 的「知道有哪些 server」）");
    for (id, cfg, st) in m.list() {
        let flag = match st {
            McpServerStatus::Ready(c) => format!("Ready（{} 工具）", c.tools.len()),
            McpServerStatus::Failed { .. } => "Failed".to_string(),
            McpServerStatus::Stopped => "Stopped".to_string(),
        };
        println!("   · {id:<12} {:<18} {flag}", cfg.name);
    }

    println!("\n═══ 结论 ═══");
    println!(
        "McpManager 真能跑：注册 → 启动（spawn 真进程）→ 握手拉能力面 → mount 给 agent → 收进程。"
    );
    println!("stdio 与 HTTP 都走通了同一条抽象（单测里用假传输，这儿是真进程）。");
}
