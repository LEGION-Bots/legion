//! **接入链的判据**：真 HTTP 上的 `Bearer` + 401 → 刷新一次 → 重试（#1058 阶段 2）。
//!
//! # 这一组跟 `oauth_flow.rs` 的分工
//!
//! | 文件 | 量的是 |
//! |---|---|
//! | `oauth_flow.rs` | 机制本身（loopback / 换 token / 落盘 / 刷新轮转） |
//! | **本文件** | **接线**：这些机制有没有真的挂到「连一个 server」这条路上 |
//!
//! 分开的理由是阶段 1 的教训：积木全绿、产品代码零调用者，用户拿到手里一行都没有。
//! 所以这里**不打桩**，走的是 `from_server_config_with_roots` → `HttpTransport`
//! → `McpClient::connect()` 这条真实路径。
//!
//! # ⚠️ 这一条最容易写成假绿
//!
//! 「token 带上了」不能靠读代码断言。这里的假 MCP server **只认 `Bearer AT-NEW`**：
//! 带错或不带都是 401。所以「连上了」本身就证明了 Bearer 真的到了对端。
//!
//! 而且第一把 token 是**故意的废票**（`AT-OLD`）—— 连接成功只能来自
//! 「401 → 刷新 → 换新票再发」这一整条链，少任何一环都连不上。

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};

use legion_core::domain::mcp::{McpServerConfig, McpTransport, ToolFilter};
use legion_core::mcp::client::McpClient;
use legion_core::mcp::oauth::exchange::TokenSet;
use legion_core::mcp::oauth::store::{self, TokenRecord};
use legion_core::mcp::transport::from_server_config_with_roots;
use legion_core::paths::Roots;

// ==================== 假 MCP server（Streamable HTTP） ====================

struct FakeMcp {
    url: String,
    seen_auth: Arc<Mutex<Vec<String>>>,
}

impl FakeMcp {
    /// `accept` 是**唯一**认的 Authorization 值 —— 传什么就只认什么。
    fn start(accept: &str) -> Self {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind 假 MCP 失败");
        let port = l.local_addr().unwrap().port();
        let url = format!("http://127.0.0.1:{port}/mcp");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = Arc::clone(&seen);
        let accept = accept.to_string();

        std::thread::spawn(move || {
            for stream in l.incoming() {
                let Ok(mut s) = stream else { break };
                let raw = read_full_request(&mut s);
                let text = String::from_utf8_lossy(&raw).to_string();
                let mut lines = text.split("\r\n");
                let _req = lines.next().unwrap_or("");
                let headers: HashMap<String, String> = lines
                    .take_while(|l| !l.is_empty())
                    .filter_map(|l| l.split_once(':'))
                    .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
                    .collect();
                let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_string();

                let auth = headers.get("authorization").cloned().unwrap_or_default();
                seen2.lock().unwrap().push(auth.clone());

                if auth != accept {
                    // ⚠️ 401 **要带挑战头** —— 不带的话客户端连「这是登录问题」
                    //    都认不出来（#1058 阶段 0 定的口径）。
                    write_response(
                        &mut s,
                        401,
                        "Unauthorized",
                        &[("WWW-Authenticate", "Bearer realm=\"x\"")],
                        "{\"error\":\"unauthorized\"}",
                    );
                    continue;
                }

                let req: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let id = req.get("id").cloned();
                let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                let Some(id) = id else {
                    // 通知（notifications/initialized）没有 id —— 回 202。
                    write_response(&mut s, 202, "Accepted", &[], "");
                    continue;
                };
                let result = match method {
                    "initialize" => json!({
                        "protocolVersion": "2025-06-18",
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "fake-oauth-mcp", "version": "1.0" }
                    }),
                    "tools/list" => json!({
                        "tools": [{ "name": "whoami", "inputSchema": { "type": "object" } }]
                    }),
                    "resources/list" => json!({ "resources": [] }),
                    _ => json!({}),
                };
                let out = json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
                write_response(&mut s, 200, "OK", &[], &out);
            }
        });

        FakeMcp {
            url,
            seen_auth: seen,
        }
    }

    fn seen_auth(&self) -> Vec<String> {
        self.seen_auth.lock().unwrap().clone()
    }
}

// ==================== 假授权服务器（只做刷新） ====================

struct FakeAs {
    token_endpoint: String,
    refreshes: Arc<AtomicUsize>,
}

impl FakeAs {
    fn start(access_out: &str, fail_with: Option<&str>) -> Self {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind 假 AS 失败");
        let port = l.local_addr().unwrap().port();
        let token_endpoint = format!("http://127.0.0.1:{port}/token");
        let refreshes = Arc::new(AtomicUsize::new(0));
        let r2 = Arc::clone(&refreshes);
        let access_out = access_out.to_string();
        let fail = fail_with.map(str::to_string);

        std::thread::spawn(move || {
            for stream in l.incoming() {
                let Ok(mut s) = stream else { break };
                let _ = read_full_request(&mut s);
                r2.fetch_add(1, Ordering::SeqCst);
                match &fail {
                    Some(err) => {
                        let body = json!({ "error": err }).to_string();
                        write_response(&mut s, 400, "Bad Request", &[], &body);
                    }
                    None => {
                        let body = json!({
                            "access_token": access_out,
                            "token_type": "Bearer",
                            "expires_in": 3600,
                            // ⚠️ 轮转：必须给新的 refresh_token，
                            //    这条链要把新的存回去（否则下次刷新 invalid_grant）
                            "refresh_token": "R-NEW"
                        })
                        .to_string();
                        write_response(&mut s, 200, "OK", &[], &body);
                    }
                }
            }
        });

        FakeAs {
            token_endpoint,
            refreshes,
        }
    }

    fn count(&self) -> usize {
        self.refreshes.load(Ordering::SeqCst)
    }
}

// ==================== 夹具小工具 ====================

fn read_full_request(s: &mut TcpStream) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        match s.read(&mut tmp) {
            Ok(0) | Err(_) => return buf,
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
                            Ok(0) | Err(_) => return buf,
                            Ok(n) => {
                                buf.extend_from_slice(&tmp[..n]);
                                have += n;
                            }
                        }
                    }
                    return buf;
                }
            }
        }
    }
}

fn write_response(
    s: &mut TcpStream,
    status: u16,
    reason: &str,
    extra: &[(&str, &str)],
    body: &str,
) {
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(body.as_bytes());
    let _ = s.flush();
    let _ = s.shutdown(std::net::Shutdown::Write);
    let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
    let mut sink = [0u8; 256];
    let _ = s.read(&mut sink);
}

fn http_get(addr: &str, path_and_query: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).expect("连不上回环监听");
    let req = format!("GET {path_and_query} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        match s.read(&mut tmp) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    (status, body)
}

fn server_config(id: &str, url: &str) -> McpServerConfig {
    McpServerConfig {
        id: id.to_string(),
        name: id.to_string(),
        enabled: true,
        tools_filter: ToolFilter::default(),
        transport: McpTransport::Http {
            url: url.to_string(),
            headers: vec![],
        },
        owner: None,
    }
}

fn record(token_endpoint: &str, access: &str) -> TokenRecord {
    TokenRecord {
        tokens: TokenSet {
            access_token: access.to_string(),
            refresh_token: Some("R-1".to_string()),
            expires_at: None,
            token_type: Some("Bearer".to_string()),
            scope: None,
        },
        token_endpoint: token_endpoint.to_string(),
        client_id: "client-1".to_string(),
        resource: "https://mcp.example/mcp".to_string(),
    }
}

/// 把一份 token 记录写进「公共域」（`owner = None`）。
fn seed(tmp: &std::path::Path, id: &str, rec: &TokenRecord) {
    let roots = Roots::from_home(tmp);
    let dir = store::dir_for(&roots, &legion_core::domain::scope::Scope::Root);
    store::save(&dir, id, rec).expect("种 token 失败");
}

// ==================== 判据 ====================

/// **判据 W1（主判据）**：一把废票 → 401 → 刷新 → 换新票 → 连上、拿到工具。
///
/// 假 MCP 只认 `Bearer AT-NEW`，而磁盘上种的是 `AT-OLD`。
/// 所以这条能绿，唯一的解释就是整条链都通了：
/// 落盘读出来 → 带 Bearer 发 → 401 → 调 token 端点刷新 → 回写 → 再发。
#[test]
fn 废票_401_刷新_一次_之后能连上并拿到工具() {
    let tmp = tempfile::tempdir().unwrap();
    let as_ = FakeAs::start("AT-NEW", None);
    let mcp = FakeMcp::start("Bearer AT-NEW");
    seed(
        tmp.path(),
        "oauthsrv",
        &record(&as_.token_endpoint, "AT-OLD"),
    );

    let cfg = server_config("oauthsrv", &mcp.url);
    let roots = Roots::from_home(tmp.path());
    let transport =
        from_server_config_with_roots(&cfg, &roots, Duration::from_secs(10)).expect("建传输失败");
    let mut client = McpClient::new(transport);
    let cap = client.connect().expect("走完刷新之后应该能连上");

    assert_eq!(
        cap.tools.len(),
        1,
        "应该拿到 1 个工具，实际 {:?}",
        cap.tools
    );
    assert_eq!(as_.count(), 1, "应该只刷新 1 次");

    let seen = mcp.seen_auth();
    assert!(
        seen.first().map(String::as_str) == Some("Bearer AT-OLD"),
        "第一把必须是我们种进去的废票，实际 {seen:?}"
    );
    assert!(
        seen.contains(&"Bearer AT-NEW".to_string()),
        "刷新之后必须用新票重发，实际见过的 Authorization：{seen:?}"
    );

    // ⭐ 轮转后的 refresh token 必须落盘 —— 不然下次启动拿旧的去刷会 invalid_grant。
    let dir = store::dir_for(&roots, &legion_core::domain::scope::Scope::Root);
    let after = store::load(&dir, "oauthsrv").unwrap().expect("记录被删了");
    assert_eq!(after.tokens.access_token, "AT-NEW");
    assert_eq!(
        after.tokens.refresh_token.as_deref(),
        Some("R-NEW"),
        "新的 refresh_token 必须存回去"
    );
}

/// **判据 W2（反向控制）**：刷新失败**不许重试第二次**。
///
/// 没有这一条，W1 可以被「401 就一直刷」满足 —— 而那种实现对一个
/// 不认 OAuth 的 server 会变成无限打（每次调用刷一次、再 401 一次）。
#[test]
fn 刷新失败_只试一次_不许无限重试() {
    let tmp = tempfile::tempdir().unwrap();
    let as_ = FakeAs::start("unused", Some("invalid_grant"));
    let mcp = FakeMcp::start("Bearer NEVER");
    seed(
        tmp.path(),
        "always401",
        &record(&as_.token_endpoint, "AT-OLD"),
    );

    let cfg = server_config("always401", &mcp.url);
    let roots = Roots::from_home(tmp.path());
    let transport =
        from_server_config_with_roots(&cfg, &roots, Duration::from_secs(10)).expect("建传输失败");
    let mut client = McpClient::new(transport);
    let err = client.connect().expect_err("一直在 401 却连上了");

    assert_eq!(
        as_.count(),
        1,
        "刷新失败之后不许再试（实际刷了 {} 次）",
        as_.count()
    );
    let text = err.to_string();
    // ⚠️ 这里**只有**「刷新失败」这一个条件，没有 `||`。
    //    第一版写的是 `contains("刷新失败") || contains("invalid_grant")`，
    //    而底层的 `invalid_grant` 本来就会被拼进文案里 ⇒ 那个 `||` 让
    //    「仍然把原来那个 401 当开头」的坏实现照样通过（变异 M17 抓到的）。
    assert!(
        text.contains("刷新失败"),
        "必须说清是**刷新**失败，不能报回原来那个 401：{text}"
    );
    // 真正的底层原因也得在 —— 只说「刷新失败」而不给原因，人还是不知道该干嘛。
    assert!(
        text.contains("invalid_grant"),
        "底层原因（授权服务器说了什么）也要带出来：{text}"
    );
}

/// **判据 W3**：凭据文件坏了 ⇒ 建传输时就报错，**不许**退化成「没配 OAuth」。
///
/// 退化的症状：不带 Bearer ⇒ 401 ⇒ 界面说「要登录」⇒ 用户重新授权，
/// 而真相（文件被截断）一次都没说出来。
#[test]
fn 凭据文件坏了_建传输就要报错_不许当成没配() {
    let tmp = tempfile::tempdir().unwrap();
    seed(
        tmp.path(),
        "broken",
        &record("http://127.0.0.1:1/token", "AT"),
    );
    let roots = Roots::from_home(tmp.path());
    let dir = store::dir_for(&roots, &legion_core::domain::scope::Scope::Root);
    std::fs::write(dir.join("broken"), "{\"tokens\": ").unwrap();

    let cfg = server_config("broken", "http://127.0.0.1:1/mcp");
    // ⚠️ 不能 `expect_err`：`Box<dyn Transport>` 没实现 Debug（`expect_err` 要它）。
    let err = match from_server_config_with_roots(&cfg, &roots, Duration::from_secs(5)) {
        Ok(_) => panic!("坏凭据却建成功了"),
        Err(e) => e,
    };
    let text = err.to_string();
    assert!(
        text.contains("凭据读不出来"),
        "报错必须指向凭据文件，实际：{text}"
    );
}

/// **判据 W4**：没有凭据记录的 server **照常能连**（不需要 OAuth 的走老路）。
///
/// ⚠️ 这条防的是「为了做 OAuth 把普通 server 弄坏」—— 一个没有 token 记录的
/// HTTP server 必须原样工作，不带任何 Authorization。
#[test]
fn 没有凭据记录的_server_照常能连() {
    let tmp = tempfile::tempdir().unwrap();
    let mcp = FakeMcp::start(""); // 只认「没有 Authorization」的那种

    let cfg = server_config("plain", &mcp.url);
    let roots = Roots::from_home(tmp.path());
    let transport =
        from_server_config_with_roots(&cfg, &roots, Duration::from_secs(10)).expect("建传输失败");
    let mut client = McpClient::new(transport);
    let cap = client.connect().expect("普通 server 不该被 OAuth 影响");

    assert_eq!(cap.tools.len(), 1);
    assert_eq!(mcp.seen_auth()[0], "", "不该凭空多一个 Authorization 头");
}

// ==================== 整条旅程（W5） ====================

/// 一个会走完整发现链的假授权服务器：PRM → AS 元数据 → 注册 → 换 token。
///
/// `codes` 让测试**替用户同意**：把 code 绑到授权 URL 里那个 `code_challenge` 上，
/// 于是产品代码算的 S256 会被这里独立校验（换 token 时）。
struct FakeFullAs {
    base: String,
    codes: Arc<Mutex<HashMap<String, String>>>,
    /// token 端点收到的 form（按到达顺序）—— 用来断言 `resource` 真的发出去了。
    ///
    /// ⚠️ 只记「有没有带」是不够的：`resource` 的值有两个可能来源（调用方猜的
    /// vs PRM 文档说的），**必须能看见值**才分得清是哪一个。
    forms: Arc<Mutex<Vec<HashMap<String, String>>>>,
}

impl FakeFullAs {
    fn start() -> Self {
        Self::start_with_prm(|base| {
            json!({ "resource": format!("{base}/mcp"),
                    "authorization_servers": [base] })
        })
    }

    /// 同一个假 AS，但 **PRM 文档由调用方决定**。
    ///
    /// 存在的理由：要验「PRM 说了算」就得能造出 PRM 说的和调用方能猜到的不一样、
    /// 或者 PRM 干脆没说。用默认那个夹具是验不出来的 —— 它两边恰好都能凑上。
    fn start_with_prm<F>(prm: F) -> Self
    where
        F: Fn(&str) -> Value + Send + 'static,
    {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind 失败");
        let port = l.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let codes: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
        let c2 = Arc::clone(&codes);
        let forms: Arc<Mutex<Vec<HashMap<String, String>>>> = Arc::new(Mutex::new(Vec::new()));
        let f2 = Arc::clone(&forms);
        let base2 = base.clone();

        std::thread::spawn(move || {
            for stream in l.incoming() {
                let Ok(mut s) = stream else { break };
                let raw = read_full_request(&mut s);
                let text = String::from_utf8_lossy(&raw).to_string();
                let mut lines = text.split("\r\n");
                let req_line = lines.next().unwrap_or("").to_string();
                let mut it = req_line.split_whitespace();
                let _m = it.next().unwrap_or("");
                let path = it.next().unwrap_or("").to_string();
                let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_string();

                match path.as_str() {
                    "/.well-known/oauth-protected-resource" => {
                        let b = prm(&base2).to_string();
                        write_response(&mut s, 200, "OK", &[], &b);
                    }
                    "/.well-known/oauth-authorization-server" => {
                        let b = json!({
                            "issuer": base2,
                            "authorization_endpoint": format!("{base2}/authorize"),
                            "token_endpoint": format!("{base2}/token"),
                            "registration_endpoint": format!("{base2}/register"),
                            "code_challenge_methods_supported": ["S256"]
                        })
                        .to_string();
                        write_response(&mut s, 200, "OK", &[], &b);
                    }
                    "/register" => {
                        write_response(
                            &mut s,
                            201,
                            "Created",
                            &[],
                            &json!({"client_id":"cid"}).to_string(),
                        );
                    }
                    "/token" => {
                        let f = parse_form(&body);
                        f2.lock().unwrap().push(f.clone());
                        let code = f.get("code").cloned().unwrap_or_default();
                        let verifier = f.get("code_verifier").cloned().unwrap_or_default();
                        let want = c2.lock().unwrap().remove(&code);
                        let ok = want.map(|ch| ch == s256(&verifier)).unwrap_or(false);
                        if !ok {
                            let b = json!({"error":"invalid_grant"}).to_string();
                            write_response(&mut s, 400, "Bad Request", &[], &b);
                        } else {
                            let b = json!({"access_token":"AT-JOURNEY","token_type":"Bearer",
                                           "expires_in":3600,"refresh_token":"R-JOURNEY"})
                            .to_string();
                            write_response(&mut s, 200, "OK", &[], &b);
                        }
                    }
                    _ => write_response(&mut s, 404, "Not Found", &[], "{}"),
                }
            }
        });

        FakeFullAs { base, codes, forms }
    }

    fn prm_url(&self) -> String {
        format!("{}/.well-known/oauth-protected-resource", self.base)
    }

    /// token 端点收到的所有 form。
    fn forms(&self) -> Vec<HashMap<String, String>> {
        self.forms.lock().unwrap().clone()
    }

    fn issue(&self, code: &str, challenge: &str) {
        self.codes
            .lock()
            .unwrap()
            .insert(code.to_string(), challenge.to_string());
    }
}

fn parse_form(body: &str) -> HashMap<String, String> {
    body.split('&')
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (pct_decode(k), pct_decode(v)))
        .collect()
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(b[i]);
                        i += 1;
                    }
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

/// 独立算 S256（不用产品代码自证）。
fn s256(verifier: &str) -> String {
    use sha2::Digest as _;
    let mut h = sha2::Sha256::new();
    h.update(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(h.finalize())
}

/// 从授权 URL 里抠一个查询参数（测试自己的解析，不借产品的）。
fn q(url: &str, key: &str) -> String {
    let query = url.split_once('?').map(|(_, q)| q).unwrap_or("");
    query
        .split('&')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| pct_decode(v))
        .unwrap_or_default()
}

/// **判据 W5（整条旅程）**：`begin` → 用户在浏览器同意 → `complete` → 连上真 server。
///
/// 这条是这一单的**主判据**。它一个人覆盖了：
/// 发现链（PRM → AS 元数据）→ 先 bind 再注册（端口对得上）→ PKCE（S256 由假 AS
/// 独立校验）→ 回调（state 认过）→ 换 token（form）→ 落盘（600）→
/// 再次连接时带上 Bearer 并拿到工具。
///
/// ⚠️ 中间任何一环断掉都不会绿：
/// - 端口不一致 ⇒ 回调打不中，`complete` 超时
/// - PKCE 算错 ⇒ 假 AS 回 `invalid_grant`
/// - 没落盘 ⇒ 后面 `from_server_config_with_roots` 读不到记录，连不上
#[test]
fn 整条旅程_begin_到_连上真_server() {
    let tmp = tempfile::tempdir().unwrap();
    // ⚠️ 先起 MCP、再起 AS：这样 PRM 里的 `resource` 可以就是 MCP 自己的地址
    //    —— 这是真实世界的样子（R1/R2 那两条则**故意**让两者不同，用来分辨来源）。
    let mcp = FakeMcp::start("Bearer AT-JOURNEY");
    let mcp_url = mcp.url.clone();
    let as_ = FakeFullAs::start_with_prm(
        move |base| json!({ "resource": mcp_url, "authorization_servers": [base] }),
    );
    let roots = Roots::from_home(tmp.path());

    // ① 发起
    let pending = legion_core::mcp::oauth::flow::begin(
        &roots,
        &legion_core::domain::scope::Scope::Root,
        "journey",
        &as_.prm_url(),
    )
    .expect("begin 失败");

    let auth_url = pending.auth_url().to_string();
    let redirect = pending.redirect_uri().to_string();
    let state = pending.state().to_string();
    let port = pending.port();

    assert!(
        auth_url.starts_with(&format!("{}/authorize?", as_.base)),
        "授权 URL 该指向 /authorize，实际 {auth_url}"
    );
    assert!(
        redirect.starts_with(&format!("http://127.0.0.1:{port}")),
        "redirect_uri 的端口必须就是监听端口（{redirect} vs {port}）"
    );
    assert!(
        !q(&auth_url, "code_challenge").is_empty(),
        "URL 里必须有 PKCE 挑战"
    );

    // ② 替用户「同意」：把 code 绑到 URL 里那个挑战上
    as_.issue("CODE-J", &q(&auth_url, "code_challenge"));

    // ③ 让监听真的跑起来，再去模拟浏览器那一跳
    //
    // ⚠️ 顺序不能反 —— 我第一版写成「先 http_get 再 complete」，结果挂死：
    //    TCP backlog 会把连接**收下**（所以 connect/write 都成功），
    //    但没人 accept、没人回包，`http_get` 就一直读到天荒地老。
    //    症状是「测试跑了 60 秒还没完」，而这个坑在产品里等价于
    //    「用户在浏览器里点完，页面一直转圈」。
    let h = std::thread::spawn(move || pending.complete(Duration::from_secs(15)));
    std::thread::sleep(Duration::from_millis(50));

    // ④ 浏览器跳到回调（真 TCP）
    let addr = format!("127.0.0.1:{port}");
    let (status, _) = http_get(&addr, &format!("/callback?code=CODE-J&state={state}"));
    assert_eq!(status, 200, "回调那一页该是 2xx");

    // ⑤ 换 token + 落盘
    let rec = h.join().expect("complete 线程崩了").expect("complete 失败");
    assert_eq!(rec.tokens.access_token, "AT-JOURNEY");

    // ⑥ 用落盘的那份去连（走生产路径）
    let cfg = server_config("journey", &mcp.url);
    let transport =
        from_server_config_with_roots(&cfg, &roots, Duration::from_secs(10)).expect("建传输失败");
    let mut client = McpClient::new(transport);
    let cap = client.connect().expect("授权之后应该能连上");

    assert_eq!(cap.tools.len(), 1, "该拿到 1 个工具");
    assert!(
        mcp.seen_auth().contains(&"Bearer AT-JOURNEY".to_string()),
        "必须带着刚换到的 token 去请求，实际：{:?}",
        mcp.seen_auth()
    );
}

// ==================== `resource` 的来源（3a-1） ====================
//
// # 这一组量的是什么
//
// RFC 8707 的 `resource` 是**授权服务器用来 audience-restrict 的标识符**：
// 它必须出现在授权 URL 里、也必须出现在换 token / 刷新的 form 里。传错的话，
// 签出来的 token 可能不被那个 MCP server 认。
//
// # 为什么单独量它
//
// `flow::begin` 的签名原来要求**调用方传 `resource`**。可是调用方手里只有
// `login_entry`（PRM 地址）—— `resource` 是 PRM 文档里的字段，不 GET 就不知道。
// 于是「这个参数」就变成了一个**存在但无法正确填写**的参数：传 MCP server 的
// URL 能编译、传空串也能编译，两种都错。
//
// 正确的来源只有一个：**PRM 文档自己说的 `resource`**（RFC 9728 §2 把它列为
// REQUIRED）。下面四条判据钉的就是「只有这一个来源」。
//
// ⚠️ 上一单的夹具让这件事**看不见**：默认 PRM 说的 `resource` 是
// `{假AS的base}/mcp`，而测试传的是 `&mcp.url`（假 MCP 的 base，另一个端口）——
// 两个不同的字符串，但假 AS 只检查 `resource` 非空、不检查值，所以全绿。

/// **判据 R1**：授权 URL 里的 `resource` 必须是 **PRM 说的那个**。
///
/// 夹具里 PRM 说的和调用方能猜到的是**两个不同端口**，所以这条能分辨来源。
#[test]
fn prm_说的_resource_才是授权_url_里那个() {
    let tmp = tempfile::tempdir().unwrap();
    let as_ = FakeFullAs::start();
    let mcp = FakeMcp::start("Bearer X");
    let roots = Roots::from_home(tmp.path());

    let prm_resource = format!("{}/mcp", as_.base);

    let pending = legion_core::mcp::oauth::flow::begin(
        &roots,
        &legion_core::domain::scope::Scope::Root,
        "r1",
        &as_.prm_url(),
    )
    .expect("begin 失败");

    let got = q(pending.auth_url(), "resource");
    assert_eq!(
        got, prm_resource,
        "\n授权 URL 里的 resource 必须是 PRM 文档说的那个。\n\
         拿到：{got}\n\
         该是：{prm_resource}（PRM 说的）\n\
         另一个可能：{}（调用方传的 mcp.url）\n\
         ⇒ 两者不同说明这个值是**猜的**，不是文档说的",
        mcp.url
    );
}

/// **判据 R2**：换 token 的 form 里，`resource` 也必须是 PRM 说的那个。
///
/// ⚠️ R1 绿而 R2 红是可能发生的：URL 是 `build` 拼的，form 是 `exchange` 拼的，
/// 两处各接一遍。「同一个字符串几个出口」就是这种形状。
#[test]
fn prm_说的_resource_才是换_token_带上的那个() {
    let tmp = tempfile::tempdir().unwrap();
    let as_ = FakeFullAs::start();
    let roots = Roots::from_home(tmp.path());
    let prm_resource = format!("{}/mcp", as_.base);

    let pending = legion_core::mcp::oauth::flow::begin(
        &roots,
        &legion_core::domain::scope::Scope::Root,
        "r2",
        &as_.prm_url(),
    )
    .expect("begin 失败");

    let auth_url = pending.auth_url().to_string();
    let state = pending.state().to_string();
    let port = pending.port();
    as_.issue("CODE-R2", &q(&auth_url, "code_challenge"));

    let h = std::thread::spawn(move || pending.complete(Duration::from_secs(15)));
    std::thread::sleep(Duration::from_millis(50));

    let addr = format!("127.0.0.1:{port}");
    let (status, _) = http_get(&addr, &format!("/callback?code=CODE-R2&state={state}"));
    assert_eq!(status, 200, "回调那一页该是 2xx");
    let _ = h.join().expect("complete 线程挂了").expect("complete 失败");

    let forms = as_.forms();
    assert_eq!(forms.len(), 1, "假 AS 该收到 1 次 token 请求");
    let got = forms[0].get("resource").map(String::as_str);
    assert_eq!(
        got,
        Some(prm_resource.as_str()),
        "\n换 token 的 form 里 resource 必须是 PRM 说的那个，实际 {got:?}"
    );
}

/// **判据 R3**：PRM 里**没有** `resource` ⇒ 报错，而且要把缺的字段点名。
///
/// 反向控制的价值：没有这一条，「读不到就随便用个值」也是绿的。
/// RFC 9728 §2 把它列为 REQUIRED，没有就是对方文档不合格 —— 我们没有
/// 依据去猜一个（猜错了是拿着别人的 audience 去要 token）。
#[test]
fn prm_没有_resource_要报错并点名() {
    let tmp = tempfile::tempdir().unwrap();
    // 只有 authorization_servers，没有 resource
    let as_ = FakeFullAs::start_with_prm(|base| json!({ "authorization_servers": [base] }));
    let roots = Roots::from_home(tmp.path());

    let err = legion_core::mcp::oauth::flow::begin(
        &roots,
        &legion_core::domain::scope::Scope::Root,
        "r3",
        &as_.prm_url(),
    )
    .err()
    .expect("PRM 缺 resource 时必须失败，不能静默猜一个");

    // ⚠️ 判据不能只 `contains("resource")` —— PRM 的 URL 里本来就带
    //    `oauth-protected-resource`，那个词会把这条件蒙成真（2026-11-29
    //    变异 M5 抓到的：把 detail 从文案里去掉，这条照样绿）。
    //    所以要断言 **detail 独有的说法**，URL 里不可能出现的那句。
    let msg = format!("{err}");
    assert!(
        msg.contains("`resource` 不存在"),
        "错误文案里必须说清是 `resource` 缺失（不能只有「对方的文档不对」），实际：{msg}"
    );
    assert!(
        msg.contains("RFC 9728"),
        "要给出去哪儿查的依据（RFC 9728 §2 要求它必须有），实际：{msg}"
    );
}

/// **判据 R4**：PRM 的 `resource` 不是绝对 URI ⇒ 报错。
///
/// 为什么要有这条：2026-11-29 真机试 Linear 时，我把 `resource` 传成 `"Linear"`，
/// 对方回 **HTTP 200**，正文却是「resource must be a valid absolute URI」。
/// **状态码会骗人** —— 所以这种值我们在发出去之前就该拒，且报错要能看出
/// 是「对方文档里那个值不合法」，不是「我们网络有问题」。
#[test]
fn prm_的_resource_不是绝对_uri_要报错() {
    let tmp = tempfile::tempdir().unwrap();
    let as_ = FakeFullAs::start_with_prm(
        |base| json!({ "resource": "Linear", "authorization_servers": [base] }),
    );
    let roots = Roots::from_home(tmp.path());

    let err = legion_core::mcp::oauth::flow::begin(
        &roots,
        &legion_core::domain::scope::Scope::Root,
        "r4",
        &as_.prm_url(),
    )
    .err()
    .expect("resource 不是绝对 URI 时必须失败");

    // 同 R3：`contains("resource")` 会被 URL 蒙对，必须断言「绝对 URI」那句。
    let msg = format!("{err}");
    assert!(
        msg.contains("不是绝对 URI"),
        "错误文案里必须说清「不是绝对 URI」（不是随便一句文档不对），实际：{msg}"
    );
    assert!(
        msg.contains("Linear"),
        "要把对方给的那个坏值原样带出来，否则人不明白是哪个字段出了问题，实际：{msg}"
    );
}
