//! **阶段 2（有状态那半）的判据**：loopback → 收回调 → 换 token → 落盘 → 刷新。
//!
//! # 为什么这一单不能只在单测里 mock
//!
//! 前一半（阶段 1：发现 + DCR + PKCE + 拼 URL）之所以能离线验，是因为它**产物是字符串**。
//! 这一半的产物是**端口、连接、文件**——它的错法全都发生在单测看不见的地方：
//!
//! | 错法 | mock 里 | 真机上 |
//! |---|---|---|
//! | token 端点拿 JSON 发 | 看不出来 | 400 `invalid_request`，像是「code 有问题」 |
//! | 先注册后找端口 | 看不出来 | client 绑死在另一个端口，回调永远打不中 |
//! | 裸 `accept()` 等回调 | 看不出来 | 用户关掉标签页 ⇒ 进程卡死，没有任何提示 |
//! | `state` 不匹配就收摊 | 看不出来 | 一个过期标签页把整个流程判死 |
//! | 刷新后不存新 `refresh_token` | 看不出来 | 第二次刷新 `invalid_grant`，用户被踢出登录 |
//!
//! ⇒ 这里起**真 TCP**：假 AS（会验 form / 验 S256 / 发一次性 code / 轮转 refresh），
//! 真 loopback 监听，`OauthHttp` 走完整 ureq 路径。
//!
//! # ⚠️ 夹具的两条硬要求（PR #1175 在 Windows 上红过，`os error 10054`）
//!
//! - **必须把整个请求（含 body）读完再回包**，否则 Windows 发 RST 而不是 FIN，
//!   对端手上写好的响应被连接重置吃掉 —— 症状是「产品连不上」，真凶是夹具。
//! - 回包后 `shutdown(Write)` + 限时排空到 EOF，让对端先见到 FIN。
//!
//! # ⚠️ S256 为什么在夹具里**自己算**
//!
//! 用 `pkce::s256` 去验 `pkce::s256` 是自证 —— 两边一起错就一起绿。
//! 夹具直接用 `sha2` + `base64` 独立算一遍。

use std::collections::{HashMap, HashSet};
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde_json::json;

use legion_core::domain::scope::Scope;
use legion_core::mcp::oauth::discovery::{AuthServer, DiscoverySource};
use legion_core::mcp::oauth::error::OAuthError;
use legion_core::mcp::oauth::exchange::{exchange_code, refresh, TokenSet};
use legion_core::mcp::oauth::http::OauthHttp;
use legion_core::mcp::oauth::loopback::{Callback, LoopbackListener, CALLBACK_PATH};
use legion_core::mcp::oauth::pkce::Pkce;
use legion_core::mcp::oauth::registration::dynamic_register;
use legion_core::mcp::oauth::store::{self, TokenRecord};
use legion_core::paths::Roots;

// ==================== 夹具：假授权服务器 ====================

#[derive(Default)]
struct AsState {
    /// 发出去的 code → 绑定的 `code_challenge`
    codes: HashMap<String, String>,
    /// 已经换过的 code（一次性）
    used: HashSet<String>,
    /// token 端点收到的 `Content-Type`（按到达顺序）
    content_types: Vec<String>,
    /// token 端点收到的 form 字段（按到达顺序）
    forms: Vec<HashMap<String, String>>,
    /// 当前仍有效的 refresh token（轮转：用掉就删，换一个新的）
    refresh_valid: HashSet<String>,
    /// 单调计数器，用来造 code / refresh token 的名字
    seq: usize,
    /// `/register` 收到的 `redirect_uris`（逐字符）
    registered_redirects: Vec<String>,
}

struct FakeAs {
    base: String,
    st: Arc<Mutex<AsState>>,
}

impl FakeAs {
    fn start() -> Self {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind 假 AS 失败");
        let port = l.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let st = Arc::new(Mutex::new(AsState::default()));
        let st2 = Arc::clone(&st);
        let base2 = base.clone();

        std::thread::spawn(move || {
            for stream in l.incoming() {
                let Ok(mut s) = stream else { break };
                let raw = read_full_request(&mut s);
                let text = String::from_utf8_lossy(&raw).to_string();

                let mut lines = text.split("\r\n");
                let req_line = lines.next().unwrap_or("").to_string();
                let mut it = req_line.split_whitespace();
                let method = it.next().unwrap_or("").to_string();
                let path = it.next().unwrap_or("").to_string();
                let headers: HashMap<String, String> = lines
                    .take_while(|l| !l.is_empty())
                    .filter_map(|l| l.split_once(':'))
                    .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
                    .collect();
                let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_string();

                let (status, out) = {
                    let mut g = st2.lock().unwrap();
                    route(&mut g, &method, &path, &headers, &body, &base2)
                };
                write_response(&mut s, status, &out);
            }
        });

        FakeAs { base, st }
    }

    fn token_endpoint(&self) -> String {
        format!("{}/token", self.base)
    }

    fn auth_server(&self) -> AuthServer {
        AuthServer {
            issuer: self.base.clone(),
            authorization_endpoint: format!("{}/authorize", self.base),
            token_endpoint: Some(self.token_endpoint()),
            registration_endpoint: Some(format!("{}/register", self.base)),
            // ⚠️ 夹具**不声明**撤销端点 ⇒ 断开时如实报「没法撤」，
            //    不会真的去打网络（跑得干净、可重放）。
            revocation_endpoint: None,
            code_challenge_methods: vec!["S256".to_string()],
            scopes_supported: vec![],
            source: DiscoverySource::AuthorizationServerMetadata {
                url: format!("{}/.well-known/oauth-authorization-server", self.base),
            },
            // ⚠️ 这个夹具只服务 DCR / 换 token 那几条，不读 resource；
            //    真值由 `discover` 从 PRM 填（见 `oauth_wiring.rs` 的 R1/R2）。
            resource: String::new(),
        }
    }

    /// 往假 AS 里种一个 code，绑到某个 challenge 上。
    fn issue_code(&self, challenge: &str) -> String {
        let mut g = self.st.lock().unwrap();
        g.seq += 1;
        let code = format!("CODE-{}", g.seq);
        g.codes.insert(code.clone(), challenge.to_string());
        code
    }

    fn content_types(&self) -> Vec<String> {
        self.st.lock().unwrap().content_types.clone()
    }

    fn forms(&self) -> Vec<HashMap<String, String>> {
        self.st.lock().unwrap().forms.clone()
    }

    fn registered_redirects(&self) -> Vec<String> {
        self.st.lock().unwrap().registered_redirects.clone()
    }
}

fn route(
    st: &mut AsState,
    method: &str,
    path: &str,
    headers: &HashMap<String, String>,
    body: &str,
    _base: &str,
) -> (u16, String) {
    match (method, path) {
        ("POST", "/register") => {
            let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
            let ru = v["redirect_uris"][0].as_str().unwrap_or("").to_string();
            st.registered_redirects.push(ru);
            (201, json!({ "client_id": "fake-client" }).to_string())
        }
        ("POST", "/token") => {
            let ct = headers.get("content-type").cloned().unwrap_or_default();
            st.content_types.push(ct.clone());

            // ⚠️ 这条是**判据 6 的反向控制**：不是 form 就当场拒。
            //    真 AS 也这么干，而它的报错（`invalid_request`）看起来像
            //    「我们的 code 不对」—— 所以必须在这里就分成两种失败。
            if !ct
                .to_ascii_lowercase()
                .starts_with("application/x-www-form-urlencoded")
            {
                return (
                    400,
                    json!({
                        "error": "invalid_request",
                        "error_description": "token 端点只接受 application/x-www-form-urlencoded"
                    })
                    .to_string(),
                );
            }

            let f = parse_form(body);
            st.forms.push(f.clone());

            match f.get("grant_type").map(String::as_str) {
                Some("authorization_code") => {
                    let code = f.get("code").cloned().unwrap_or_default();
                    let verifier = f.get("code_verifier").cloned().unwrap_or_default();

                    let Some(challenge) = st.codes.get(&code).cloned() else {
                        return (400, invalid_grant("未知的 code"));
                    };
                    if st.used.contains(&code) {
                        return (400, invalid_grant("这个 code 已经用过了"));
                    }
                    if s256(&verifier) != challenge {
                        return (400, invalid_grant("PKCE 校验失败"));
                    }

                    st.used.insert(code);
                    st.seq += 1;
                    let rt = format!("R{}", st.seq);
                    st.refresh_valid.insert(rt.clone());
                    (
                        200,
                        json!({
                            "access_token": "AT-1",
                            "token_type": "Bearer",
                            "expires_in": 3600,
                            "refresh_token": rt
                        })
                        .to_string(),
                    )
                }
                Some("refresh_token") => {
                    let rt = f.get("refresh_token").cloned().unwrap_or_default();
                    // 轮转：用掉即作废。第二次拿同一个来必须失败。
                    if !st.refresh_valid.remove(&rt) {
                        return (400, invalid_grant("refresh token 未知或已被轮转"));
                    }
                    st.seq += 1;
                    let new = format!("R{}", st.seq);
                    st.refresh_valid.insert(new.clone());
                    (
                        200,
                        json!({
                            "access_token": format!("AT-{}", st.seq),
                            "token_type": "Bearer",
                            "expires_in": 3600,
                            "refresh_token": new
                        })
                        .to_string(),
                    )
                }
                _ => (
                    400,
                    json!({ "error": "unsupported_grant_type" }).to_string(),
                ),
            }
        }
        _ => (404, "{}".to_string()),
    }
}

/// 判据里用的 `resource`（RFC 8707）—— 它必须**两次**都带上（换 token 和刷新）。
const RESOURCE: Option<&str> = Some("https://mcp.example/mcp");

fn invalid_grant(desc: &str) -> String {
    json!({ "error": "invalid_grant", "error_description": desc }).to_string()
}

/// **独立**算 S256（见文件头那条：不用产品的 `pkce::s256` 自证）。
fn s256(verifier: &str) -> String {
    use sha2::Digest as _;
    let mut h = sha2::Sha256::new();
    h.update(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(h.finalize())
}

// ==================== 夹具：HTTP 小工具 ====================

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

fn write_response(s: &mut TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        302 => "Found",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "OK",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(body.as_bytes());
    let _ = s.flush();
    let _ = s.shutdown(std::net::Shutdown::Write);
    // 限时排空到 EOF，让对端先见到 FIN（Windows 上不加会看到 RST）。
    let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
    let mut sink = [0u8; 256];
    let _ = s.read(&mut sink);
}

/// 模拟浏览器打一次 GET（真 TCP，不是函数调用）。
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

// ==================== 判据 ====================

/// **判据 1**：回调收得到 code，而且浏览器那边能看到一句人话。
///
/// ⚠️ 那一页不是装饰：用户此刻看着浏览器，什么都没有他会以为卡住了，
/// 然后反复刷新 —— 每次刷新都是一个带旧 code 的请求。
#[test]
fn 回调收得到_code_并且给浏览器一句人话() {
    let listener = LoopbackListener::bind().expect("bind 失败");
    let addr = format!("127.0.0.1:{}", listener.port());
    let state = "state-abc";

    let h = std::thread::spawn(move || {
        listener.wait(
            state,
            Duration::from_secs(5),
            &legion_core::mcp::oauth::loopback::CancelSignal::new(),
        )
    });
    let (status, body) = http_get(
        &addr,
        &format!("{CALLBACK_PATH}?code=CODE-X&state=state-abc"),
    );
    let cb = h.join().unwrap().expect("回调没等到");

    assert_eq!(status, 200, "浏览器那页必须是 2xx，实际 {status}");
    assert!(
        body.contains("可以关掉这个标签页") || body.contains("可以关掉这个标签"),
        "页面里得有一句人话，实际正文：{body}"
    );
    assert_eq!(cb, Callback::Code("CODE-X".to_string()));
}

/// **判据 2**：`state` 不匹配的请求不能把流程判死。
///
/// 真机场景：用户先点了一次连接、关掉标签页，然后再点一次。
/// 第一个标签页的 state 已经作废，它随时可能被刷新 —— 那个请求必须被拒，
/// 但**不能**让正在等的第二个流程收摊。
#[test]
fn 回调_state_不匹配_只回_4xx_继续等真回调() {
    let listener = LoopbackListener::bind().expect("bind 失败");
    let addr = format!("127.0.0.1:{}", listener.port());

    let h = std::thread::spawn(move || {
        listener.wait(
            "state-right",
            Duration::from_secs(5),
            &legion_core::mcp::oauth::loopback::CancelSignal::new(),
        )
    });

    let (bad_status, _) = http_get(
        &addr,
        &format!("{CALLBACK_PATH}?code=STALE&state=state-wrong"),
    );
    assert!(
        (400..500).contains(&bad_status),
        "state 不对必须回 4xx，实际 {bad_status}"
    );

    let (good_status, _) = http_get(
        &addr,
        &format!("{CALLBACK_PATH}?code=CODE-OK&state=state-right"),
    );
    let cb = h.join().unwrap().expect("交出真回调之后仍未结束");

    assert_eq!(good_status, 200);
    assert_eq!(
        cb,
        Callback::Code("CODE-OK".to_string()),
        "拿到的必须是被 state 认过的那个 code，不能是 STALE"
    );
}

/// **判据 3**：浏览器顺手来要 `/favicon.ico` 不能终止等待。
///
/// 真浏览器**一定**会来要它。如果实现里「accept 一次就当回调」，
/// 那么第一次拿到的永远是 favicon 请求 —— 症状是「回调里没有 code」，
/// 而且换任何一个浏览器都复现不了（取决于它有没有缓存图标）。
#[test]
fn 浏览器顺手要的_favicon_不终止等待() {
    let listener = LoopbackListener::bind().expect("bind 失败");
    let addr = format!("127.0.0.1:{}", listener.port());

    let h = std::thread::spawn(move || {
        listener.wait(
            "state-1",
            Duration::from_secs(5),
            &legion_core::mcp::oauth::loopback::CancelSignal::new(),
        )
    });

    let (fav_status, _) = http_get(&addr, "/favicon.ico");
    assert_eq!(
        fav_status, 404,
        "不是回调路径的请求该 404，实际 {fav_status}"
    );

    let (_, _) = http_get(&addr, &format!("{CALLBACK_PATH}?code=CODE-F&state=state-1"));
    let cb = h.join().unwrap().expect("favicon 把等待吃掉了");
    assert_eq!(cb, Callback::Code("CODE-F".to_string()));
}

/// **判据 4**：回调一直不来，必须**到点返回**，不许裸等。
///
/// 裸 `accept()` 的后果不是「慢」——是**进程里那个线程永远不回来**，
/// 而用户看到的只是「授权中」一直转。这一条不红，前面几条全绿也没意义。
#[test]
fn 回调一直不来_到点报超时_不许裸等() {
    let listener = LoopbackListener::bind().expect("bind 失败");
    let t0 = Instant::now();
    let err = listener
        .wait(
            "nobody",
            Duration::from_millis(300),
            &legion_core::mcp::oauth::loopback::CancelSignal::new(),
        )
        .expect_err("没人回调却返回了成功");
    let waited = t0.elapsed();

    assert!(
        matches!(err, OAuthError::CallbackTimeout { .. }),
        "必须报 CallbackTimeout，实际 {err:?}"
    );
    assert!(
        waited < Duration::from_secs(3),
        "给了 300ms 却等了 {waited:?} —— 超时没生效"
    );
}

/// **判据 5**：先 bind 再注册 —— `redirect_uri` 里的端口就是监听端口，
/// 而且**逐字符**原样进了 DCR。
///
/// 顺序反了（先注册后找端口）在真机上的症状是「同意之后什么都没发生」：
/// AS 把 code 送到注册时那个地址，而那个端口上没人听。
#[test]
fn 先_bind_再注册_redirect_uri_的端口就是监听端口() {
    let listener = LoopbackListener::bind().expect("bind 失败");
    let redirect = listener.redirect_uri().to_string();
    let port = listener.port();

    assert!(
        redirect.starts_with("http://127.0.0.1:"),
        "回环地址必须是字面量 127.0.0.1，实际 {redirect}"
    );
    assert!(
        redirect.ends_with(CALLBACK_PATH),
        "路径必须是 {CALLBACK_PATH}，实际 {redirect}"
    );
    assert!(
        redirect.contains(&port.to_string()),
        "redirect_uri 里的端口 {redirect} 跟监听端口 {port} 对不上"
    );

    let as_ = FakeAs::start();
    let http = OauthHttp::new();
    let server = as_.auth_server();
    let client_id = dynamic_register(&server, &redirect, &http).expect("注册失败");
    assert_eq!(client_id, "fake-client");
    assert_eq!(
        as_.registered_redirects(),
        vec![redirect.clone()],
        "DCR 收到的 redirect_uri 必须与监听地址逐字符相同"
    );
}

/// **判据 6**：换 token 必须发 **form**，不是 JSON。
///
/// 这条如果反了，真机上是 400 `invalid_request` —— 那个文案指向
/// 「code / redirect_uri 不对」，于是人往完全错的方向查。
#[test]
fn 换_token_必须发_form_不是_json() {
    let as_ = FakeAs::start();
    let pkce = Pkce::generate();
    let code = as_.issue_code(pkce.challenge());
    let redirect = "http://127.0.0.1:18765/callback";
    let http = OauthHttp::new();

    let ts = exchange_code(
        &http,
        &as_.token_endpoint(),
        "client-1",
        &code,
        redirect,
        pkce.verifier(),
        RESOURCE,
    )
    .expect("换 token 失败");

    let cts = as_.content_types();
    assert_eq!(cts.len(), 1);
    assert!(
        cts[0]
            .to_ascii_lowercase()
            .starts_with("application/x-www-form-urlencoded"),
        "token 请求的 Content-Type 必须是 form，实际 {:?}",
        cts[0]
    );
    assert_eq!(ts.access_token, "AT-1");
}

/// **判据 7**：form body 里的每个字段都对 —— 尤其是 `code_verifier`。
///
/// 断言是**逐字段逐字节**，不是「发出去就算」：少一个字段 AS 会回
/// `invalid_grant`，而那个错误长得跟「用户点了取消」一样。
#[test]
fn 换_token_的_form_字段逐项正确() {
    let as_ = FakeAs::start();
    let pkce = Pkce::generate();
    let code = as_.issue_code(pkce.challenge());
    let redirect = "http://127.0.0.1:18765/callback";
    let http = OauthHttp::new();

    exchange_code(
        &http,
        &as_.token_endpoint(),
        "client-1",
        &code,
        redirect,
        pkce.verifier(),
        RESOURCE,
    )
    .expect("换 token 失败");

    let f = as_.forms().remove(0);
    assert_eq!(
        f.get("grant_type").map(String::as_str),
        Some("authorization_code")
    );
    assert_eq!(f.get("code").map(String::as_str), Some(code.as_str()));
    assert_eq!(f.get("redirect_uri").map(String::as_str), Some(redirect));
    assert_eq!(f.get("client_id").map(String::as_str), Some("client-1"));
    assert_eq!(
        f.get("code_verifier").map(String::as_str),
        Some(pkce.verifier()),
        "`code_verifier` 必须是 PKCE 的原文（AS 要拿它重算 S256）"
    );
    assert_eq!(
        f.get("resource").map(String::as_str),
        RESOURCE,
        "RFC 8707 的 `resource` 必须带上 —— 不带的话 AS 签出的 token 在它下面所有资源上都通用"
    );
    // ⚠️ 公共客户端不能带 secret（RFC 7591：`token_endpoint_auth_method:none`）
    assert!(
        !f.contains_key("client_secret"),
        "公共客户端不许带 client_secret，实际带了"
    );
}

/// **判据 8**：AS 拒绝时要报成**它说过的那个原因**，不是泛泛一句 HTTP 400。
///
/// `invalid_grant` 跟「网络挂了」的下一步动作完全不同：
/// 前者要说「这 credential 没了，得重新授权」，后者要说「等它恢复」。
/// 压成同一个错误 = 阶段 0 那个毛病（四种 401 压成一句）换了层皮。
#[test]
fn 同一个_code_换两次_第二次要报_invalid_grant() {
    let as_ = FakeAs::start();
    let pkce = Pkce::generate();
    let code = as_.issue_code(pkce.challenge());
    let redirect = "http://127.0.0.1:18765/callback";
    let http = OauthHttp::new();

    exchange_code(
        &http,
        &as_.token_endpoint(),
        "c",
        &code,
        redirect,
        pkce.verifier(),
        RESOURCE,
    )
    .expect("第一次应该成功");

    let err = exchange_code(
        &http,
        &as_.token_endpoint(),
        "c",
        &code,
        redirect,
        pkce.verifier(),
        RESOURCE,
    )
    .expect_err("重复使用 code 竟然成功了");

    match &err {
        OAuthError::TokenRejected { error, .. } => {
            assert_eq!(
                error, "invalid_grant",
                "报错必须带对方给的错误码，实际 {error}"
            );
        }
        other => panic!("必须报 TokenRejected（带对方 error 码），实际 {other:?}"),
    }
    assert!(
        !err.summary().contains("HTTP 400"),
        "不许退化成「HTTP 400」这种没有下一步动作的说法：{}",
        err.summary()
    );
}

/// **判据 9**：刷新会轮转 —— 旧 refresh token 用过即废。
///
/// 这条不红说明我们可能在原地打转：拿同一个 refresh token 反复重试，
/// 每次都失败、每次都重试，对 AS 来说就是一串无效请求。
#[test]
fn 刷新会轮转_旧_refresh_token_第二次必须失败() {
    let as_ = FakeAs::start();
    let pkce = Pkce::generate();
    let code = as_.issue_code(pkce.challenge());
    let redirect = "http://127.0.0.1:18765/callback";
    let http = OauthHttp::new();

    let first = exchange_code(
        &http,
        &as_.token_endpoint(),
        "c",
        &code,
        redirect,
        pkce.verifier(),
        RESOURCE,
    )
    .expect("首次授权失败");
    let rt1 = first.refresh_token.clone().expect("AS 没给 refresh_token");

    let second =
        refresh(&http, &as_.token_endpoint(), "c", &rt1, RESOURCE).expect("第一次刷新失败");
    let rt2 = second
        .refresh_token
        .clone()
        .expect("轮转后必须给新的 refresh_token");
    assert_ne!(rt1, rt2, "轮转后必须换一个新的 refresh_token");

    // 刷新那次也必须带 resource，否则拿到的 token 可能不认这个 server
    let forms = as_.forms();
    let refresh_form = forms.last().expect("没有刷新请求");
    assert_eq!(
        refresh_form.get("resource").map(String::as_str),
        RESOURCE,
        "刷新时也要带 `resource`"
    );

    let err = refresh(&http, &as_.token_endpoint(), "c", &rt1, RESOURCE)
        .expect_err("旧 refresh token 竟然还能用");
    assert!(
        matches!(&err, OAuthError::TokenRejected { error, .. } if error == "invalid_grant"),
        "旧 refresh token 必须报 invalid_grant，实际 {err:?}"
    );
}

/// **判据 10**：token 落在 **`owner` 的域**里，公共与私人不混。
///
/// 判据是「共享的那份授权是谁的」，不是「谁在调用」。
/// 混了的后果是一条很安静的越权：公共 server 用上某人的私人 token。
#[test]
fn token_落在_owner_的域里_公共和私人不混() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());

    let public = store::dir_for(&roots, &Scope::Root);
    let private = store::dir_for(&roots, &Scope::Agent("t1".to_string()));

    assert_ne!(public, private, "公共和私人的 token 不能住同一个目录");
    // ⚠️ `Roots::from_home(home)` 的数据根是 **`home/.legion`**，不是 `home`。
    //    （这条期望值我第一版写错过 —— 少了一层，红的是测试不是实现。）
    let data = tmp.path().join(".legion");
    assert_eq!(
        public,
        data.join("secrets").join("mcp-oauth"),
        "公共 token 该在 <数据根>/secrets/mcp-oauth"
    );
    assert_eq!(
        private,
        data.join("profiles")
            .join("t1")
            .join("secrets")
            .join("mcp-oauth"),
        "私人 token 该在 <数据根>/profiles/t1/secrets/mcp-oauth"
    );
}

/// **判据 11**：真写进去、真读回来，且**权限是 600**。
///
/// 600 不是洁癖：`secrets/` 目录里本来就全是 600 的东西，
/// 一个 644 的 token 文件是这套约定里唯一的洞。
#[test]
fn token_落盘能读回_且权限是_600() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("mcp-oauth");

    let rec = TokenRecord {
        tokens: TokenSet {
            access_token: "AT-abc".to_string(),
            refresh_token: Some("R-1".to_string()),
            expires_at: Some(1_800_000_000),
            token_type: Some("Bearer".to_string()),
            scope: Some("read".to_string()),
        },
        token_endpoint: "https://as.example/token".to_string(),
        client_id: "client-1".to_string(),
        resource: "https://mcp.example/mcp".to_string(),
        revocation_endpoint: None,
    };

    let path = store::save(&dir, "fakeoauth401", &rec).expect("写失败");

    // ⚠️ 这两行不是凑数 —— 它们是**唯一**让 `path` 在非 unix 平台被用到的地方。
    //    之前这里只有下面那个 `#[cfg(unix)]` 块用 `path`，于是 Windows 上
    //    `-D warnings` 直接报 unused variable: path（#1219 的 CI 就是这么红的）。
    //    修法**不是**加 `_path` 或 `allow(unused)` —— 那样等于把跨平台警告盖掉；
    //    而是补一条两个平台都成立的判据：`save` 返回的路径必须就是真落盘的那个。
    assert!(
        path.exists(),
        "save 返回的路径必须真的落盘了：{}",
        path.display()
    );
    assert_eq!(
        path.file_name().and_then(|s| s.to_str()),
        Some("fakeoauth401"),
        "落盘文件名就是 server id 本身（`store::path_for` 不做扩展名 —— 我在这里先入为主写过 `.json`，被这条断言抓了）"
    );

    let back = store::load(&dir, "fakeoauth401")
        .expect("读失败")
        .expect("刚写进去却读不到");
    assert_eq!(back, rec, "存回来的必须逐字段一致");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "token 文件权限必须是 600，实际 {mode:o}");
    }

    // 幂等删除：删两次都不算错，但第二次要能区分「本来就没有」
    assert!(store::clear(&dir, "fakeoauth401").expect("删失败"));
    assert!(!store::clear(&dir, "fakeoauth401").expect("删失败"));
    assert!(store::load(&dir, "fakeoauth401").expect("读失败").is_none());
}

/// **判据 12**：文件被改坏必须**报错**，不许当成「没登录」。
///
/// 这是「缺字段 / null / 读不出来 / 没试过」那个老问题的文件版。
/// 压成 `None` 的后果：用户看到「未连接」→ 点连接 → 重新授权，
/// 而真相（文件被截断 / 磁盘坏了）永远不会被说出来。
#[test]
fn token_文件被改坏_要报错_不许当成没登录() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("mcp-oauth");
    let rec = TokenRecord {
        tokens: TokenSet {
            access_token: "AT".to_string(),
            refresh_token: None,
            expires_at: None,
            token_type: None,
            scope: None,
        },
        token_endpoint: "https://as.example/token".to_string(),
        client_id: "c".to_string(),
        resource: "https://mcp.example/mcp".to_string(),
        revocation_endpoint: None,
    };
    let path = store::save(&dir, "broken", &rec).expect("写失败");

    std::fs::write(&path, "{\"access_token\": ").unwrap();
    let err = store::load(&dir, "broken").expect_err("坏文件竟然读成功了");
    assert!(
        matches!(err, OAuthError::TokenStore { .. }),
        "坏文件必须报 TokenStore，实际 {err:?}"
    );
}

/// **判据 13**：`expires_in`（相对秒数）必须**当场换成绝对时刻**。
///
/// 直接把 `expires_in` 存进 `expires_at` 是最容易犯的错，而且它**当时不响**：
/// 存进去 3600，`now >= 3600` 恒真 ⇒ 每次用之前都判定「过期」⇒ 每次都刷新。
/// 对 AS 来说就是一串无意义的刷新请求，而界面上只是「有点慢」。
#[test]
fn expires_at_是绝对时刻_不是相对秒数() {
    let as_ = FakeAs::start();
    let pkce = Pkce::generate();
    let code = as_.issue_code(pkce.challenge());
    let redirect = "http://127.0.0.1:18765/callback";
    let http = OauthHttp::new();

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let ts = exchange_code(
        &http,
        &as_.token_endpoint(),
        "c",
        &code,
        redirect,
        pkce.verifier(),
        RESOURCE,
    )
    .expect("换 token 失败");

    let exp = ts
        .expires_at
        .expect("AS 给了 expires_in，必须换出 expires_at");
    assert!(
        exp > now + 3000 && exp <= now + 3700,
        "expires_at 必须是「现在 + 3600」这个绝对时刻，实际 {exp}（现在 {now}）\
         —— 如果它约等于 3600，说明把相对秒数直接存进去了"
    );
}

/// **判据 14**：server id 会被拼进文件路径 ⇒ 路径穿越必须挡在入口。
///
/// 挡不住的话，一个 id 里的 `../` 就能把 token 写到别的 agent 的域里 ——
/// 这不是「文件乱放」，是**把一把别人的钥匙放到我的房间**。
#[test]
fn server_id_里的路径穿越被拒() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("mcp-oauth");
    let rec = TokenRecord {
        tokens: TokenSet {
            access_token: "AT".to_string(),
            refresh_token: None,
            expires_at: None,
            token_type: None,
            scope: None,
        },
        token_endpoint: "https://as.example/token".to_string(),
        client_id: "c".to_string(),
        resource: "https://mcp.example/mcp".to_string(),
        revocation_endpoint: None,
    };

    for bad in ["../evil", "a/b", "a\\b", ".", "..", ""] {
        let err = store::save(&dir, bad, &rec)
            .err()
            .unwrap_or_else(|| panic!("{bad:?} 竟然被当成合法文件名"));
        assert!(
            matches!(err, OAuthError::TokenStore { .. }),
            "{bad:?} 该报 TokenStore，实际 {err:?}"
        );
    }
}

/// **判据 15**：用户点了「取消」要报成 `Denied`，不是「回调里没有 code」也不是超时。
///
/// 这三种在界面上是**三句不同的话**：
/// 取消 ⇒「你取消了，要不要再试一次」；没 code ⇒「对方回的东西不对」；
/// 超时 ⇒「你那边没走完」。压成一句的话，用户会对着「请重试」反复点。
#[test]
fn 用户点取消_要报_denied_不是超时也不是坏回调() {
    let listener = LoopbackListener::bind().expect("bind 失败");
    let addr = format!("127.0.0.1:{}", listener.port());

    let h = std::thread::spawn(move || {
        listener.wait(
            "state-d",
            Duration::from_secs(5),
            &legion_core::mcp::oauth::loopback::CancelSignal::new(),
        )
    });
    let (status, _) = http_get(
        &addr,
        &format!(
            "{CALLBACK_PATH}?error=access_denied&error_description=user+said+no&state=state-d"
        ),
    );
    let cb = h.join().unwrap().expect("取消回调没被收下");

    assert_eq!(
        status, 200,
        "取消也是「走完了一次回调」，浏览器那页仍该是 2xx"
    );
    assert_eq!(
        cb,
        Callback::Denied {
            error: "access_denied".to_string(),
            description: Some("user said no".to_string()),
        },
        "取消必须报 Denied，且原样带出 AS 给的原因"
    );
}
