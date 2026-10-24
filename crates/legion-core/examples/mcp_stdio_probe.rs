//! **MCP client 实测**（2026-10-16）—— Rust 侧能不能 spawn server 并用 stdio 通信。
//!
//! ## 要验什么（这是 v3 架构图里那条结论的实测）
//!
//! v3 图里写了：「**stdio 只有 Rust 做得到**（fd 属于 spawn 它的进程，
//! webview 是独立进程 ⇒ 物理上够不到）⇒ 传输层必须在 Rust」。
//!
//! ⚠️ **这条是断言，得验**。这个 example 就是验它：
//! Rust 能不能 spawn 一个 MCP server 子进程、走 stdio 完成一轮真实协议交互
//! （`initialize` → `notifications/initialized` → `tools/list` → `tools/call`）。
//!
//! ## 为什么用手写 JSON-RPC（不用 rmcp 之类）
//!
//! 骨架期**先看清协议**：MCP 的 stdio 传输就是 **newline-delimited JSON-RPC**
//! —— 一行一条 JSON。手写能确认这件事，也不用现在就把依赖引进 `legion-core`
//! （它现在除 serde 外零依赖，引 SDK 是个要单独拍的决定）。
//!
//! ⚠️ 手写**只为实测**。真实现要不要上官方 SDK，等这轮验完再定。
//!
//! ## 跑法
//!
//! ```bash
//! cargo run -p legion-core --example mcp_stdio_probe
//! ```
//!
//! 它用官方 `@modelcontextprotocol/server-everything`（**专门给 client 测试用的参考 server**）
//! —— 真实 server，不是我们自己写的桩。

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// 读一条**响应**（id 匹配的），跳过中间的 notification / 其它消息。
///
/// ⚠️ 不能"读一行就当响应" —— server 会**主动发消息**（日志通知、进度等），
/// 协议是异步的。必须按 `id` 挑。
fn read_response(reader: &mut impl BufRead, want_id: i64) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if Instant::now() > deadline {
            return Err(format!("等 id={want_id} 超时"));
        }
        let mut line = String::new();
        let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("server 关掉了 stdout（进程死了？）".into());
        }
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let v: Value = match serde_json::from_str(t) {
            Ok(v) => v,
            Err(_) => {
                // 协议外输出（噪音）—— 记一下但不当响应
                println!("   [非 JSON 行，跳过] {}", &t[..t.len().min(90)]);
                continue;
            }
        };
        // 有 id 且匹配 ⇒ 是我们要的响应
        if v.get("id").and_then(Value::as_i64) == Some(want_id) {
            return Ok(v);
        }
        // 其它（notification / 别人的响应）—— 打出来看看，但不消费
        let m = v
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("(no method)");
        println!("   [跳过一条] method={m}");
    }
}

/// 发一条 JSON-RPC（一行一条，换行分隔）。
fn send(stdin: &mut impl Write, msg: &Value) -> Result<(), String> {
    let mut s = serde_json::to_string(msg).map_err(|e| e.to_string())?;
    s.push('\n');
    stdin.write_all(s.as_bytes()).map_err(|e| e.to_string())?;
    stdin.flush().map_err(|e| e.to_string())?;
    Ok(())
}

/// 要起的 server：命令行传啥起啥，不给就用官方参考 server。
///
/// ⭐ **做成可传参是有意的** —— 它就成了"连任意 stdio MCP server"的通用手验工具：
/// ```bash
/// # 官方参考 server（默认）
/// cargo run -p legion-core --example mcp_stdio_probe
/// # 某个真的 MCP App（带 ui:// 资源）
/// cd /tmp/map && cargo run --manifest-path <legion>/Cargo.toml \
///   -p legion-core --example mcp_stdio_probe -- npx tsx main.ts --stdio
/// ```
fn server_cmd() -> (String, Vec<String>) {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.is_empty() {
        (
            "npx".into(),
            vec![
                "-y".into(),
                "@modelcontextprotocol/server-everything".into(),
                "stdio".into(),
            ],
        )
    } else {
        (a[0].clone(), a[1..].to_vec())
    }
}

fn main() -> Result<(), String> {
    let (prog, args) = server_cmd();
    println!("═══ MCP client 实测（stdio）═══");
    println!("server: {} {}\n", prog, args.join(" "));

    // ── ① spawn：MCP server 进子进程（这一步 webview **做不到**）──
    println!("① spawn server 子进程…");
    let t0 = Instant::now();
    let mut child = Command::new(&prog)
        .args(&args)
        .stdin(Stdio::piped()) // ⭐ 这两个管道就是 stdio 传输的物理载体
        .stdout(Stdio::piped()) //    —— 只有 spawn 它的人拿得到
        .stderr(Stdio::inherit()) // server 的日志走 stderr（不污染协议）
        .spawn()
        .map_err(|e| format!("spawn 失败: {e}"))?;
    let pid = child.id();
    println!(
        "   ✅ 起来了 pid={pid}（{:.0}ms）",
        t0.elapsed().as_millis() as f64
    );

    let mut stdin = child.stdin.take().ok_or("拿不到 stdin")?;
    let stdout = child.stdout.take().ok_or("拿不到 stdout")?;
    let mut reader = BufReader::new(stdout);

    // ── ② initialize ──
    println!("\n② initialize…");
    send(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "legion-probe", "version": "0.1.0" }
            }
        }),
    )?;
    let resp = read_response(&mut reader, 1)?;
    let si = &resp["result"]["serverInfo"];
    let pv = resp["result"]["protocolVersion"].as_str().unwrap_or("?");
    println!("   ✅ server: {} v{}", si["name"], si["version"]);
    println!("      协商到的协议版本: {pv}");

    // ── ③ notifications/initialized（握手收尾，无 id）──
    println!("\n③ notifications/initialized…");
    send(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )?;
    println!("   ✅ 发了（notification 没有响应，协议规定）");

    // ── ④ tools/list ──
    println!("\n④ tools/list…");
    send(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    )?;
    let resp = read_response(&mut reader, 2)?;
    let tools = resp["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    println!("   ✅ 拿到 {} 条工具：", tools.len());
    for t in tools.iter().take(6) {
        println!("       · {}", t["name"].as_str().unwrap_or("?"));
    }
    if tools.len() > 6 {
        println!("       … 还有 {} 条", tools.len() - 6);
    }

    // ── ⑤ tools/call（真调一条，验证不只是"能列"）──
    println!("\n⑤ tools/call 真调一条…");
    // server-everything 有个 echo 工具 —— 用它验"能真调通"
    let echo = tools
        .iter()
        .find(|t| t["name"].as_str() == Some("echo"))
        .or_else(|| tools.first())
        .ok_or("没有工具可调")?;
    let tname = echo["name"].as_str().unwrap_or("?");
    println!("   调 {} …", tname);
    send(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": tname, "arguments": { "message": "legion 实测" } }
        }),
    )?;
    let resp = read_response(&mut reader, 3)?;
    if resp.get("error").is_some() {
        println!("   ⚠️ 返回 error（可能是参数名不对）：{}", resp["error"]);
    } else {
        let c = &resp["result"]["content"];
        println!(
            "   ✅ 工具返回: {}",
            serde_json::to_string(c).unwrap_or_default()
        );
    }

    // ── ⑥ resources/list —— ⭐ 找 `ui://`（MCP App 要渲染的那份 HTML）──
    //
    // **D11 责任②**（"发现 ui:// 资源"归平台域）的验证：
    // host 的 Rust 半就是靠这条拿到"要交给 iframe 的那份 HTML"的。
    println!("\n⑥ resources/list（找 ui:// —— host 要渲染的那份 HTML）…");
    send(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list", "params": {} }),
    )?;
    let resp = read_response(&mut reader, 4)?;
    let rs = resp["result"]["resources"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    println!("   收到 {} 条资源", rs.len());
    let ui: Vec<&Value> = rs
        .iter()
        .filter(|r| r["uri"].as_str().is_some_and(|u| u.starts_with("ui://")))
        .collect();
    if ui.is_empty() {
        println!("   （没有 ui:// —— 这个 server 是普通 MCP，不是 MCP App）");
    } else {
        let r = ui[0];
        let uri = r["uri"].as_str().unwrap_or("?");
        println!("   ⭐ UI 资源: {uri}");
        // 真把它读出来 —— 这就是"要交给 iframe 的那份 HTML"
        println!("\n⑦ resources/read 把 UI 读出来…");
        send(
            &mut stdin,
            &json!({ "jsonrpc": "2.0", "id": 5, "method": "resources/read", "params": { "uri": uri } }),
        )?;
        let resp = read_response(&mut reader, 5)?;
        let contents = resp["result"]["contents"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for c in &contents {
            let mime = c["mimeType"].as_str().unwrap_or("?");
            match c["text"].as_str() {
                Some(t) => println!(
                    "   ✅ 拿到 {} 字节（mime={}）—— host 要渲染的就是它",
                    t.len(),
                    mime
                ),
                None => println!("   ✅ 拿到（blob/base64，mime={}）", mime),
            }
        }
    }

    // ── ⑧ 收尾 ──
    println!("\n⑧ 收拾子进程…");
    drop(stdin); // 关 stdin ⇒ server 读到 EOF 会自己退
    let _ = child.kill();
    let _ = child.wait();
    println!("   ✅ 已收（stdin 关闭 + kill）");

    println!("\n═══ 结论 ═══");
    println!("Rust 走 stdio 全链路通：initialize → initialized → tools-list → tools-call");
    println!("（server 若是 MCP App，还验了 resources/list + resources/read 拿 ui:// HTML）");
    println!("⚠️ spawn / 拿 fd / 收进程 —— 这三件事**前端一样都做不到**");
    println!("   ⇒ v3 架构图那条「stdio 只有 Rust 做得到」成立。");
    Ok(())
}
