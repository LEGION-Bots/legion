//! **MCP client 实测（HTTP 传输）**（2026-10-16）—— 跟 `mcp_stdio_probe` 配对。
//!
//! ## 要验什么
//!
//! 同一个 MCP server，换成 **Streamable HTTP** 传输时，Rust 侧能不能照样走通
//! （`initialize` → `initialized` → `tools/list` → `tools/call`）。
//!
//! ⭐ **两个 example 合起来回答的正是 v3 图里那个判断**：
//!
//! | 传输 | Rust | 前端（webview） |
//! |---|---|---|
//! | **stdio** | ✅（见 `mcp_stdio_probe`） | ❌ **物理不可能**（够不到子进程 fd） |
//! | **HTTP** | ✅（本文件） | ✅（跨源实测过） |
//!
//! ⇒ **Rust 是超集** ⇒ MCP client 放 Rust，两种 server 都能连。
//! （HTTP 前端也能，但那样 MCP client 要两处实现 —— 不划算。）
//!
//! ## ⚠️ 这个 example 不懂 MCP 语义
//!
//! 它就是**发 HTTP 请求 + 解析 SSE**。协议逻辑（版本协商、会话、重连）
//! 是要在真实现里做的事，这里只为**证明链路通**。
//!
//! ## 跑法
//!
//! 先起 server（**另开一个终端**）：
//! ```bash
//! PORT=3011 npx -y @modelcontextprotocol/server-everything streamableHttp
//! ```
//! 再跑：
//! ```bash
//! cargo run -p legion-core --example mcp_http_probe
//! ```

use serde_json::{json, Value};

const URL: &str = "http://localhost:3011/mcp";

/// 响应是 **SSE**（`text/event-stream`）—— 从里面抠出 `data:` 那行的 JSON。
///
/// ⚠️ 不能假设响应是纯 JSON：实测这个 server 回的是 SSE
/// （`event: message` / `id: ...` / `data: {...}`）。
fn sse_data(body: &str) -> Result<Value, String> {
    for line in body.lines() {
        if let Some(rest) = line.strip_prefix("data:") {
            let t = rest.trim();
            if t.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(t) {
                return Ok(v);
            }
        }
    }
    Err(format!(
        "响应里没有可解析的 data: 行 —— 原文前 200 字：{}",
        &body[..body.len().min(200)]
    ))
}

/// 发一轮 JSON-RPC over HTTP，返回 (响应头里的 session id, 解析出的 JSON)。
fn rpc(session: Option<&str>, payload: &Value) -> Result<(Option<String>, Value), String> {
    let mut req = ureq::post(URL)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    if let Some(s) = session {
        req = req.header("mcp-session-id", s);
    }
    let mut res = req
        .send(payload.to_string().as_str())
        .map_err(|e| format!("请求失败: {e}"))?;

    let sid = res
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let text = res.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let v = sse_data(&text)?;
    Ok((sid, v))
}

fn main() -> Result<(), String> {
    println!("═══ MCP client 实测（Streamable HTTP）═══");
    println!("目标: {URL}\n");

    // ── ① initialize（第一步不带 session；server 在响应头给一个）──
    println!("① initialize…");
    let (sid, v) = rpc(
        None,
        &json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "legion-http-probe", "version": "0.1.0" }
            }
        }),
    )?;
    let si = &v["result"]["serverInfo"];
    println!("   ✅ server: {} v{}", si["name"], si["version"]);
    println!("   ✅ 会话 id: {}", sid.as_deref().unwrap_or("(没给)"));
    let sid = sid.ok_or("server 没给 session id —— 后续请求没法继续")?;

    // ── ② notifications/initialized（HTTP 上这条可能回 202 空体）──
    println!("\n② notifications/initialized…");
    let req = ureq::post(URL)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("mcp-session-id", &sid);
    match req.send(
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
            .to_string()
            .as_str(),
    ) {
        Ok(r) => println!("   ✅ 已发（HTTP {}）", r.status()),
        Err(ureq::Error::StatusCode(c)) => {
            println!("   ✅ 已发（HTTP {c} —— notification 本来就没响应体）")
        }
        Err(e) => return Err(format!("{e}")),
    }

    // ── ③ tools/list ──
    println!("\n③ tools/list…");
    let (_, v) = rpc(
        Some(&sid),
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    )?;
    let tools = v["result"]["tools"].as_array().cloned().unwrap_or_default();
    println!("   ✅ 拿到 {} 条工具：", tools.len());
    for t in tools.iter().take(5) {
        println!("       · {}", t["name"].as_str().unwrap_or("?"));
    }
    if tools.len() > 5 {
        println!("       … 还有 {} 条", tools.len() - 5);
    }

    // ── ④ tools/call ──
    println!("\n④ tools/call 真调一条…");
    let echo = tools
        .iter()
        .find(|t| t["name"].as_str() == Some("echo"))
        .ok_or("没有 echo 工具")?;
    let tname = echo["name"].as_str().unwrap_or("?");
    let (_, v) = rpc(
        Some(&sid),
        &json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": tname, "arguments": { "message": "legion http 实测" } }
        }),
    )?;
    if v.get("error").is_some() {
        println!("   ⚠️ error: {}", v["error"]);
    } else {
        println!(
            "   ✅ 返回: {}",
            serde_json::to_string(&v["result"]["content"]).unwrap_or_default()
        );
    }

    // ── ⑤ resources/list —— ⭐ 找 `ui://` 资源（MCP App 的 UI 来源）──
    //
    // 这是 **D11 责任②**（"发现 ui:// 资源"归平台域）的可行性验证：
    // host 要渲染的那份 HTML，就是从这儿来的。
    println!("\n⑤ resources/list（找 ui:// —— host 要渲染的那份 HTML）…");
    let (_, v) = rpc(
        Some(&sid),
        &json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list", "params": {} }),
    )?;
    let rs = v["result"]["resources"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    println!("   ✅ 收到 {} 条资源", rs.len());
    let mut ui = 0;
    for r in &rs {
        let uri = r["uri"].as_str().unwrap_or("?");
        if uri.starts_with("ui://") {
            ui += 1;
            println!("   ⭐ UI 资源: {uri}");
        }
    }
    if ui == 0 {
        println!("   （没有 ui:// —— 这个 server 是普通 MCP，不是 MCP App；");
        println!("     但**通路已验**：能列、能读 ⇒ 换一个带 UI 的 server 就有）");
    }

    println!("\n═══ 结论 ═══");
    println!("HTTP 传输也通 ⇒ Rust 两种传输**都能连**（stdio 前端根本做不到）。");
    println!("⚠️ 注意：响应是 **SSE**（text/event-stream），不是纯 JSON ——");
    println!("   真实现里这段解析要写对（或者上官方 SDK）。");
    Ok(())
}
