//! ⭐⭐ **#1058 阶段 0.5：`tools/list` 取不到 ≠ 它没有工具**
//!
//! # 这组判据守的那件事
//!
//! 2026-11-28 实测：一个 `initialize` 正常、`tools/list` 回 `HTTP 401` +
//! `WWW-Authenticate: Bearer resource_metadata="…"` 的 server，
//! `legion_mcp install` 报的是
//!
//! ```text
//! 装好并握手成功（0 个工具）。
//! ```
//!
//! 注册表是绿点 `Ready`。**整条链上没有一处提到「登录」** —— 而我们手里
//! 其实握着证据（挑战头读到了），在 `client.rs` 的
//! `let tools = self.list_tools().unwrap_or_default();` 那一行当场扔掉。
//!
//! ⇒ 这组测试走**完整调用路径**（`tool.call("install")` → `install()` →
//!    `connect_one()` → 真 TCP → `tools/list`），不直接砸
//!    `CapabilityProbe::*`：直接砸只能证明「类型写得对」，证明不了
//!    「调用点接上了」—— 而这次的 bug 恰恰就在调用点上。
//!
//! # ⚠️ 为什么用 HTTP transport 而不是 stdio
//!
//! 401 这件事只在 HTTP 上有。stdio 的假 server 造不出「状态码」。

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use ides_core::tool::Tool;
use legion_core::McpManager;
use legion_ides::mcp_manager_tool::LegionMcpTool;
use legion_ides::mcp_registry::McpRegistry;
use serde_json::{json, Value};

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("legion-cap-probe-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn probe_tool(tag: &str) -> (LegionMcpTool, Arc<Mutex<McpManager>>, std::path::PathBuf) {
    let home = tmpdir(tag);
    let roots = legion_core::Roots::from_home(&home);
    std::fs::create_dir_all(roots.mcp()).unwrap();
    let manager = Arc::new(Mutex::new(McpManager::new()));
    let tool = LegionMcpTool::new(
        Some("t1"),
        Arc::new(Mutex::new(McpRegistry::new())),
        Arc::clone(&manager),
        roots.mcp(),
    )
    .with_roots(roots.clone());
    (tool, manager, home)
}

async fn call(tool: &LegionMcpTool, args: Value) -> Result<Value, String> {
    let s = tool
        .call(&args.to_string())
        .await
        .map_err(|e| format!("{e:#}"))?;
    Ok(serde_json::from_str(&s).expect("返回的应该是 JSON"))
}

/// 假 server 对 `tools/list` 的态度。
#[derive(Clone)]
enum ToolsFace {
    /// 正常回一组工具名
    Ok(Vec<String>),
    /// 回 401 + RFC 9728 登录挑战头
    NeedsLogin { prm: String },
    /// 回 401，**不带**挑战头 —— 「header 名/值填错了」那条路
    Http401Plain,
    /// 回 501 —— 一个**不是登录问题**的失败
    Http501,
}

/// 假 server 对 `initialize` 自报的能力面。
#[derive(Clone, Copy)]
enum Declares {
    Tools,
    Nothing,
}

/// 起一个**按 JSON-RPC 方法名分派**的假 MCP server，返回 (base_url, 见过的方法名)。
///
/// ⚠️ 按方法名分派而不是按顺序脚本：`connect()` 里 `tools/list` 与
/// `resources/list` 的先后、以及 ureq 会不会重发，都不是判据要盯的东西
/// —— 按顺序的夹具会因为一次意外重发而整体错位，然后报出一个假原因。
fn fake_mcp(
    tag: &'static str,
    face: ToolsFace,
    declares: Declares,
) -> (String, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen2 = Arc::clone(&seen);

    std::thread::spawn(move || {
        for conn in l.incoming() {
            let Ok(mut s) = conn else { continue };
            let Some(req) = read_request(&mut s) else {
                continue;
            };

            let body: Value = serde_json::from_str(&req.body).unwrap_or(Value::Null);
            let method = body
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let id = body.get("id").cloned().unwrap_or(Value::Null);
            seen2.lock().unwrap().push(method.clone());

            let (status, extra_headers, out) = match method.as_str() {
                "initialize" => {
                    let caps = match declares {
                        Declares::Tools => json!({ "tools": { "listChanged": false } }),
                        Declares::Nothing => json!({}),
                    };
                    (
                        200u16,
                        String::new(),
                        json!({
                            "jsonrpc": "2.0", "id": id,
                            "result": {
                                "protocolVersion": "2025-11-25",
                                "capabilities": caps,
                                "serverInfo": { "name": format!("probe-{tag}"), "version": "1.0" }
                            }
                        })
                        .to_string(),
                    )
                }
                // 通知：没有 id，回 202 空 body
                "notifications/initialized" => (202, String::new(), String::new()),
                "tools/list" => match &face {
                    ToolsFace::Ok(names) => (
                        200,
                        String::new(),
                        json!({
                            "jsonrpc": "2.0", "id": id,
                            "result": { "tools": names
                                .iter()
                                .map(|n| json!({ "name": n, "description": "d", "inputSchema": {"type":"object"} }))
                                .collect::<Vec<_>>() }
                        })
                        .to_string(),
                    ),
                    ToolsFace::NeedsLogin { prm } => {
                        // ⚠️ 挑战头是这条判据的**全部证据**：没有它就只是普通 401
                        (
                            401,
                            format!("WWW-Authenticate: Bearer resource_metadata=\"{prm}\"\r\n"),
                            String::new(),
                        )
                    }
                    ToolsFace::Http401Plain => (401, String::new(), String::new()),
                    ToolsFace::Http501 => (501, String::new(), String::new()),
                },
                "resources/list" => (
                    200,
                    String::new(),
                    json!({ "jsonrpc": "2.0", "id": id, "result": { "resources": [] } }).to_string(),
                ),
                _ => (
                    200,
                    String::new(),
                    json!({ "jsonrpc": "2.0", "id": id, "result": {} }).to_string(),
                ),
            };

            let reason = match status {
                200 => "OK",
                202 => "Accepted",
                401 => "Unauthorized",
                501 => "Not Implemented",
                _ => "Status",
            };
            let resp = format!(
                "HTTP/1.1 {status} {reason}\r\n\
                 Content-Type: application/json\r\n\
                 Content-Length: {}\r\n\
                 {extra_headers}\
                 Connection: close\r\n\r\n{out}",
                out.len()
            );
            let _ = s.write_all(resp.as_bytes());
            let _ = s.flush();
        }
    });

    (format!("http://127.0.0.1:{port}"), seen)
}

struct Req {
    body: String,
}

/// 把一个 HTTP 请求**读到完整为止**（头 + `Content-Length` 指定的 body）。
///
/// ⚠️ 必须读完再回包：只读一次就 `closesocket`，Windows 会发 **RST**
/// 而不是 FIN，对端那份**已经写好的响应**被重置吃掉，症状变成
/// 「连接失败」。那是 PR #1175 里真实撞过的坑（os error 10054），
/// 夹具 bug 伪装成产品 bug。
fn read_request(s: &mut std::net::TcpStream) -> Option<Req> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        match s.read(&mut tmp) {
            Ok(0) | Err(_) => return None,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
                    let want = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    let mut have = buf.len() - (pos + 4);
                    while have < want {
                        match s.read(&mut tmp) {
                            Ok(0) | Err(_) => return None,
                            Ok(n) => {
                                // ⚠️ **必须真把字节收进来**。
                                //
                                // 第一版只累加 `have` 计数、不 extend —— 于是
                                // `buf` 停在请求头那一段，而 `have` 已经涨到
                                // body 长度，取 body 时切片越界，夹具线程
                                // panic、连接直接断。
                                // 在产品那一侧看到的症状是：
                                //
                                //     连接失败：发不出去 / 连不上（不是超时）
                                //     —— io: Peer disconnected
                                //
                                // 又一次「夹具 bug 伪装成产品连不上」。
                                buf.extend_from_slice(&tmp[..n]);
                                have += n;
                            }
                        }
                    }
                    let start = pos + 4;
                    return Some(Req {
                        body: String::from_utf8_lossy(&buf[start..start + want]).to_string(),
                    });
                }
            }
        }
    }
}

fn http_transport(url: &str) -> Value {
    json!({ "transport": "http", "url": url })
}

// ═══════════════════════════════════════════════════════════
// 主判据
// ═══════════════════════════════════════════════════════════

/// ⭐⭐ **`tools/list` 401 + 挑战头 ⇒ install 必须说「要你先登录」。**
///
/// 这是本单的全部目的：那句「装好并握手成功（0 个工具）」在两个完全不同的
/// 处境下被说成同一句话 —— 而其中一个的下一步动作是「去登录」。
#[tokio::test]
async fn tools_list_401_登录挑战_install_要说要登录而不是握手成功() {
    const PRM: &str = "https://example.test/.well-known/oauth-protected-resource";
    let (url, seen) = fake_mcp(
        "needs-login",
        ToolsFace::NeedsLogin {
            prm: PRM.to_string(),
        },
        Declares::Tools,
    );
    let (tool, _mgr, home) = probe_tool("needs-login");

    let mut args = http_transport(&url);
    args["action"] = json!("install");
    args["id"] = json!("oauthprobe");
    let out = call(&tool, args).await.expect("装上配置本身是成功的");

    // ① 结构判据：`needs_auth` 是类型给的，不是文案匹配
    assert_eq!(
        out["needs_auth"],
        true,
        "🐛 `tools/list` 401 带挑战头，`needs_auth` 应该是 true。\
         实际返回：{out}\n服务端见过的方法：{:?}",
        seen.lock().unwrap()
    );
    assert_eq!(
        out["capability"]["fetched"], false,
        "🐛 工具面**没取到**，`fetched` 不能是 true：{out}"
    );
    assert_eq!(
        out["capability"]["loginEntry"], PRM,
        "🐛 登录入口没传到调用方 —— 那 agent 只能自己猜去哪登录：{out}"
    );

    // ② 文案判据：第一句必须说登录
    let hint = out["hint"].as_str().unwrap();
    assert!(
        hint.contains("要你先登录"),
        "🐛 这条走了「装好并握手成功」，人看不出要登录：{hint}"
    );
    assert!(hint.contains(PRM), "🐛 说了要登录却没给入口地址：{hint}");
    // ⚠️ 反向：**不许**同时说「装好并握手成功」
    assert!(
        !hint.contains("装好并握手成功"),
        "🐛 既说「要登录」又说「握手成功」—— 两句话互相抵消：{hint}"
    );

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐ **反向控制 1：真没有工具 ⇒ 必须说「本来就没有」，不能说「要登录」。**
///
/// 没有这一条，上面那条可以被一个「只要 `tools` 是空就说要登录」的实现满足
/// —— 那会把一个**完全正常**的 server 说成要登录，比原来的谎更坏。
#[tokio::test]
async fn tools_list_真的空_install_不许说要登录() {
    let (url, _seen) = fake_mcp("really-empty", ToolsFace::Ok(vec![]), Declares::Nothing);
    let (tool, _mgr, home) = probe_tool("really-empty");

    let mut args = http_transport(&url);
    args["action"] = json!("install");
    args["id"] = json!("emptyprobe");
    let out = call(&tool, args).await.expect("真没工具的 server 装得成");

    assert_eq!(out["needs_auth"], false, "🐛 它没要登录：{out}");
    assert_eq!(
        out["capability"]["fetched"], true,
        "🐛 取到了（只是 0 个），`fetched` 该是 true：{out}"
    );
    let hint = out["hint"].as_str().unwrap();
    assert!(
        !hint.contains("登录"),
        "🐛 一个本来就没工具的 server 被说成要登录 —— 会把人推去找一个不存在的按钮：{hint}"
    );
    assert!(
        hint.contains("本来就没有工具"),
        "🐛 该说清「它本来就没有」，否则读起来像「装坏了」：{hint}"
    );

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐ **反向控制 1.5：401 但没挑战头 ⇒ **不许**说要登录。**
///
/// 这条守的是这条判据的**边界**：`401` 本身不等于「要登录」。
/// RFC 9728 的登录挑战是 `Bearer` **且带 `resource_metadata`** 的那一次；
/// 一个裸 401 更可能是「header 名写错了 / token 值填错了」—— 那是**该改
/// header**，不是该去点一个不存在的登录按钮。
///
/// ⚠️ 没有这条，「401 ⇒ needs_auth」的实现也能让上面那条绿灯常绿。
#[tokio::test]
async fn tools_list_401_没有挑战头_不许说要登录() {
    let (url, _seen) = fake_mcp("plain-401", ToolsFace::Http401Plain, Declares::Tools);
    let (tool, _mgr, home) = probe_tool("plain-401");

    let mut args = http_transport(&url);
    args["action"] = json!("install");
    args["id"] = json!("plain401");
    let out = call(&tool, args).await.expect("配置写得下去，握手也通了");

    assert_eq!(
        out["needs_auth"], false,
        "🐛 裸 401 被当成登录挑战 —— 会把人推去找一个不存在的按钮：{out}"
    );
    assert_eq!(out["capability"]["fetched"], false, "工具面没取到：{out}");
    assert!(
        out["capability"]["loginEntry"].is_null(),
        "🐛 没挑战头却给出了登录入口：{out}"
    );
    let hint = out["hint"].as_str().unwrap();
    // ⚠️ 判的是「**不许说这是登录问题**」，不是「不许出现『登录』二字」——
    //    我们的文案里本来就有一句「（不是登录问题）」，它是**排除**，是好事。
    //    第一版这条写成 `!hint.contains("登录")`，当场被自己的实现打红 ——
    //    判据方向写反了会训练人删掉那句排除语。
    assert!(
        !hint.contains("要你先登录") && !hint.contains("登录入口"),
        "🐛 裸 401 被说成登录挑战 —— 这正是 #1058 开头那四种原因被压成一句的反面：{hint}"
    );
    assert!(
        hint.contains("401"),
        "🐛 状态码没带出来，人不知道该修哪里：{hint}"
    );

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐ **反向控制 2：501（非登录失败）⇒ 说「取不到」，但**不许**说要登录。**
///
/// 这条守的是「401 判据不能退化成『任何失败都要登录』」。
#[tokio::test]
async fn tools_list_501_install_说取不到但不说要登录() {
    let (url, _seen) = fake_mcp("http501", ToolsFace::Http501, Declares::Tools);
    let (tool, _mgr, home) = probe_tool("http501");

    let mut args = http_transport(&url);
    args["action"] = json!("install");
    args["id"] = json!("failprobe");
    let out = call(&tool, args).await.expect("配置写得下去，握手也通了");

    assert_eq!(out["needs_auth"], false, "🐛 501 不是登录问题：{out}");
    assert_eq!(
        out["capability"]["fetched"], false,
        "🐛 工具面没取到：{out}"
    );
    let hint = out["hint"].as_str().unwrap();
    assert!(
        hint.contains("取不到工具面") && hint.contains("不是登录问题"),
        "🐛 该说「取不到、但不是登录问题」，并带上原因：{hint}"
    );
    assert!(
        hint.contains("501"),
        "🐛 原始状态码没带出来，人还是不知道该修哪里：{hint}"
    );

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐ **自报 `capabilities.tools` 却 0 个工具 ⇒ 可疑，单独说。**
///
/// 这是第三种 0：不是「没有」、不是「要登录」，而是「它说自己有」。
#[tokio::test]
async fn 自报有工具却零个_install_要点出这个矛盾() {
    let (url, _seen) = fake_mcp("declares-but-empty", ToolsFace::Ok(vec![]), Declares::Tools);
    let (tool, _mgr, home) = probe_tool("declares-but-empty");

    let mut args = http_transport(&url);
    args["action"] = json!("install");
    args["id"] = json!("declprobe");
    let out = call(&tool, args).await.expect("装得成");

    let hint = out["hint"].as_str().unwrap();
    assert!(
        hint.contains("声明了有工具能力") && hint.contains("一个工具都没给"),
        "🐛 「它说它有、却一个都没给」是最值得报的矛盾之一，不能混进「本来就没有」：{hint}"
    );
    assert_eq!(out["needs_auth"], false, "不是登录问题：{out}");

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐ **正常 server 的回归**：有 3 个工具 ⇒ 仍是原来那句话，一字不改。
///
/// ⚠️ 这条不是凑数：上面四条都在改「0 个工具」那条路，很容易顺手把
/// 正常路也改成「取到了 3 个」之类的措辞漂移。
#[tokio::test]
async fn 正常三个工具_install_文案不变() {
    let (url, _seen) = fake_mcp(
        "normal",
        ToolsFace::Ok(vec!["a".into(), "b".into(), "c".into()]),
        Declares::Tools,
    );
    let (tool, _mgr, home) = probe_tool("normal");

    let mut args = http_transport(&url);
    args["action"] = json!("install");
    args["id"] = json!("okprobe");
    let out = call(&tool, args).await.expect("装得成");

    assert_eq!(out["tool_count"], 3, "{out}");
    assert_eq!(out["needs_auth"], false, "{out}");
    assert_eq!(out["capability"]["fetched"], true, "{out}");
    let hint = out["hint"].as_str().unwrap();
    assert!(
        hint.starts_with("装好并握手成功（3 个工具）"),
        "🐛 正常路的文案不该漂：{hint}"
    );

    let _ = std::fs::remove_dir_all(&home);
}

// ═══════════════════════════════════════════════════════════
// ⭐⭐ `list` —— 同一个事实的**第二个出口**
// ═══════════════════════════════════════════════════════════
//
// 上面那一组守的是 `install` 的回执。但 agent 不是只在「装」的那一刻才知道
// 有这么个 server —— 更多时候它是 `list` 一眼扫过去。
//
// 2026-11-29 实测（真机 0.5.6 包 + 假 OAuth server，同一个 server）：
//
// ```text
// install → needs_auth: true + 登录入口 + 「要你先登录」     ← #1180/#1184 修好的
// list    → {"tools":0,"error":null,"cost":{"tools_tokens_est":0,…}}
//            ↑ 没有 needs_auth；cost 是 0 不是 null
// ```
//
// UI 那一路（`view_of`）在 #1184 已经修了同一处，**工具这一路漏了**。
// 「同一个事实三个出口各写一份投影」就是这个漏法：修了两处，
// 第三处只是没人去看。
//
// ⇒ 这一组的判据全部打在 **`list` 序列化出来的 JSON** 上，不走结构体。

fn find_in<'a>(list: &'a Value, seg: &str, id: &str) -> &'a Value {
    list[seg]
        .as_array()
        .unwrap_or_else(|| panic!("list.{seg} 该是数组：{list}"))
        .iter()
        .find(|e| e["id"] == id)
        .unwrap_or_else(|| panic!("list.{seg} 里没有 {id}：{list}"))
}

/// 装一个 server，再 `list` 一次 —— 返回 (install 回执, list 里那一条, 临时家目录)。
///
/// 走的是 agent 的真实顺序：先 install，之后每次看都是 list。
async fn install_then_list(
    tag: &'static str,
    face: ToolsFace,
    declares: Declares,
    short: &str,
) -> (Value, Value, std::path::PathBuf) {
    let (url, _seen) = fake_mcp(tag, face, declares);
    let (tool, _mgr, home) = probe_tool(tag);

    let mut args = http_transport(&url);
    args["action"] = json!("install");
    args["id"] = json!(short);
    let installed = call(&tool, args).await.expect("装上配置本身是成功的");

    let list = call(&tool, json!({ "action": "list" }))
        .await
        .expect("list 该能跑");
    let full = format!("t1.{short}");
    let entry = find_in(&list, "mine", &full).clone();
    (installed, entry, home)
}

/// ⭐⭐ **要登录的 server，`list` 必须说出来。**
///
/// 这是本单的全部目的：`list` 是 agent 最常用的那一眼，它说「0 个工具」时
/// 人（和 agent）会去查命令、查地址，就是不会想到要登录。
#[tokio::test]
async fn list_要登录的_server_必须带_needs_auth() {
    const PRM: &str = "https://example.test/.well-known/oauth-protected-resource";
    let (installed, entry, home) = install_then_list(
        "list-needs-login",
        ToolsFace::NeedsLogin {
            prm: PRM.to_string(),
        },
        Declares::Tools,
        "oauthlist",
    )
    .await;

    // 前提：install 那一路已经是对的（#1180）。这条绿着而下面红，才是本单的锅。
    assert_eq!(
        installed["needs_auth"], true,
        "前提：install 回执该说要登录：{installed}"
    );

    // ⚠️ 用 `get(...)` 而不是 `entry["capability"]`：**字段缺失**和**值为 null**
    //    在 `j["capability"]` 上是同一个 `Null` —— #1184 里就有人写过一条
    //    「旧实现也绿」的无效断言。缺字段是「这个出口还没修」，值为 null 是
    //    「没取到握手信息」，两件事。
    let cap = entry.get("capability").unwrap_or_else(|| {
        panic!("🐛 list 里没有 capability 字段 —— 这个 server 要登录，list 却说不出：{entry}")
    });
    assert_eq!(cap["needsAuth"], true, "🐛 list 没说要登录：{entry}");
    assert_eq!(
        cap["fetched"], false,
        "🐛 工具面没取到，fetched 不能是 true：{entry}"
    );
    assert_eq!(
        cap["loginEntry"], PRM,
        "🐛 入口没给出来 —— agent 只能自己猜去哪登录：{entry}"
    );
    // `tools` 仍是 0（保留它，跟 `Installed::tool_count` 同一口径），
    // 但**判「怎么回事」要看 `capability`，不是看这个 0**。
    assert_eq!(entry["tools"], 0, "工具数本身不变：{entry}");

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐⭐ **取不到工具面时 `cost` 是 `null`，不是 `0`。**
///
/// 0 在界面上读作「不花钱」，面在 agent 眼里读作「装它免费」—— 真相是
/// 「不知道它要花多少钱」。这跟 `Stopped` 给 `None` 是同一条口径。
#[tokio::test]
async fn list_取不到工具面时_cost_必须是_null() {
    const PRM: &str = "https://example.test/.well-known/oauth-protected-resource";
    let (_installed, entry, home) = install_then_list(
        "list-cost-null",
        ToolsFace::NeedsLogin {
            prm: PRM.to_string(),
        },
        Declares::Tools,
        "oauthcost",
    )
    .await;

    let cost = entry.get("cost").unwrap_or_else(|| {
        panic!("🐛 list 里没有 cost 字段 —— 它该一直在（没有就是 null）：{entry}")
    });
    assert!(
        cost.is_null(),
        "🐛 取不到工具面，cost 却是 {cost} —— 0 会被读成「不花钱」，真相是「不知道」。\
         跟 `Stopped` 同一口径：没标注就是 null。整条：{entry}"
    );

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐ **反向控制 1：真取到了工具 ⇒ `cost` 必须还是个数字。**
///
/// 没有这一条，上一条可以被「`cost` 恒 `null`」的实现满足 —— 那会把
/// 「装它要花多少 context」这个本来就有的信息整个抹掉（#341 的初衷）。
#[tokio::test]
async fn list_真取到了工具_cost_仍然是个数字() {
    let (_installed, entry, home) = install_then_list(
        "list-cost-real",
        ToolsFace::Ok(vec!["alpha".into(), "beta".into()]),
        Declares::Tools,
        "oauthok",
    )
    .await;

    let cap = entry
        .get("capability")
        .unwrap_or_else(|| panic!("🐛 取到了工具面也该带 capability（同一套字段）：{entry}"));
    assert_eq!(cap["fetched"], true, "🐛 这次是真取到了：{entry}");
    assert_eq!(
        cap["needsAuth"], false,
        "🐛 正常 server 不是登录问题：{entry}"
    );

    let cost = entry.get("cost").expect("取到了就该报成本");
    assert!(
        !cost.is_null(),
        "🐛 取到了工具面，cost 不该是 null —— 这条守的是「别为了修上一条把 cost 恒设成 null」：{entry}"
    );
    let tokens = cost["tools_tokens_est"].as_u64().unwrap_or(0);
    assert!(
        tokens > 0,
        "🐛 两个工具的成本估不出 0 token 来 —— cost 是不是没真算：{entry}"
    );

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐ **反向控制 2：取不到、但不是登录问题 ⇒ 不许说要登录。**
///
/// 没有这一条，上面可以靠「只要没取到就说要登录」满足 —— 那会让一个
/// 501 的 server 把人赶去找一个根本不存在的 token。
#[tokio::test]
async fn list_不是登录问题的取不到_不许说要登录() {
    let (_installed, entry, home) =
        install_then_list("list-501", ToolsFace::Http501, Declares::Tools, "oauth501").await;

    let cap = entry
        .get("capability")
        .unwrap_or_else(|| panic!("🐛 取不到就该带 capability：{entry}"));
    assert_eq!(cap["fetched"], false, "前提：这次确实没取到：{entry}");
    assert_eq!(
        cap["needsAuth"], false,
        "🐛 501 不是登录问题，报成要登录会让人去找不存在的 token：{entry}"
    );
    assert!(
        cap["error"]
            .as_str()
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        "🐛 取不到要说明原因（原样给出，不加工）：{entry}"
    );

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐ **两个出口说的是同一件事。**
///
/// `install` 的回执和 `list` 的一行是同一个事实的两个出口。实现上两边
/// 都走 `CapabilityOutcome::from_cap`，但这条判的是**行为**：哪天有人在一个
/// 出口多读一个字段，这里会红。
#[tokio::test]
async fn list_和_install_对同一个_server_说的是同一件事() {
    const PRM: &str = "https://example.test/.well-known/oauth-protected-resource";
    let (installed, entry, home) = install_then_list(
        "list-vs-install",
        ToolsFace::NeedsLogin {
            prm: PRM.to_string(),
        },
        Declares::Tools,
        "oauthboth",
    )
    .await;

    let a = &installed["capability"];
    let b = entry
        .get("capability")
        .unwrap_or_else(|| panic!("🐛 list 那一路还没修：{entry}"));
    for field in ["fetched", "needsAuth", "declaresTools", "loginEntry"] {
        assert_eq!(
            a.get(field),
            b.get(field),
            "🐛 两个出口对 `{field}` 说的不一样 —— install 说 {a}，list 说 {b}。\
             同一个事实两个出口各写一份投影，就会漂。"
        );
    }

    let _ = std::fs::remove_dir_all(&home);
}
