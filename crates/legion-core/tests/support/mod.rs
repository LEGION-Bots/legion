//! **测试共享夹具** —— 真 TCP 的假 MCP / 假授权服务器，以及几个 HTTP 小工具。
//!
//! # 为什么抽成一个模块
//!
//! 阶段 2/3a 的判据全部要求「真连接、真表单、真 S256」，于是假 AS 在
//! `oauth_flow.rs` / `oauth_wiring.rs` 里各长了一份。再各长第三份的话，
//! 「假 AS 到底验了什么」就有三处可能漂 —— 而它正是这套判据的可信度来源。
//!
//! ⚠️ `#![allow(dead_code)]`：每个用到它的测试文件只需要其中一部分，
//! 不 allow 的话每个文件都会为「另一个文件才用的那几个」报未使用。
#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};

// ==================== 通用 HTTP 夹具 ====================

pub fn read_full_request(s: &mut TcpStream) -> Vec<u8> {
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

pub fn write_response(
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

pub fn http_get(addr: &str, path_and_query: &str) -> (u16, String) {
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

// ==================== 假授权服务器（完整发现链） ====================

/// 一个会走完整发现链的假授权服务器：PRM → AS 元数据 → 注册 → 换 token。
///
/// `codes` 让测试**替用户同意**：把 code 绑到授权 URL 里那个 `code_challenge` 上，
/// 于是产品代码算的 S256 会被这里独立校验（换 token 时）。
pub struct FakeFullAs {
    pub base: String,
    /// 收到过几次 `/register` —— 判「连点两下是不是又注册了一次」的唯一依据。
    ///
    /// ⚠️ 不能拿「换 token 收到几个 form」代替：那是换 token 的次数，
    /// 而这里问的是**注册**的次数（一次授权只该注册一次 client）。
    pub registers: Arc<std::sync::atomic::AtomicUsize>,
    codes: Arc<Mutex<HashMap<String, String>>>,
    /// token 端点收到的 form（按到达顺序）—— 用来断言 `resource` 真的发出去了。
    ///
    /// ⚠️ 只记「有没有带」是不够的：`resource` 的值有两个可能来源（调用方猜的
    /// vs PRM 文档说的），**必须能看见值**才分得清是哪一个。
    forms: Arc<Mutex<Vec<HashMap<String, String>>>>,
    /// **撤销端点**收到的 form（按到达顺序）。
    ///
    /// ⚠️ 跟 `forms` 分开记：两者都是 form，但「换 token 发了几次」和
    /// 「撤销发了几次」回答的是完全不同的问题，混在一起就没法各自断言。
    revokes: Arc<Mutex<Vec<HashMap<String, String>>>>,
    /// 撤销端点回什么状态码 —— 验「对方拒了」那条路要用。
    revoke_status: Arc<std::sync::atomic::AtomicU16>,
}

impl FakeFullAs {
    pub fn start() -> Self {
        Self::start_with_prm(|base| {
            json!({ "resource": format!("{base}/mcp"),
                    "authorization_servers": [base] })
        })
    }

    /// 同一个假 AS，但 **PRM 文档由调用方决定**。
    ///
    /// 存在的理由：要验「PRM 说了算」就得能造出 PRM 说的和调用方能猜到的不一样、
    /// 或者 PRM 干脆没说。用默认那个夹具是验不出来的 —— 它两边恰好都能凑上。
    pub fn start_with_prm<F>(prm: F) -> Self
    where
        F: Fn(&str) -> Value + Send + 'static,
    {
        Self::start_full(prm, true)
    }

    /// 同上，但**不声明** `revocation_endpoint` —— 验「对方没这个能力」那条路。
    pub fn start_without_revocation() -> Self {
        Self::start_full(
            |base| {
                json!({ "resource": format!("{base}/mcp"),
                        "authorization_servers": [base] })
            },
            false,
        )
    }

    fn start_full<F>(prm: F, declare_revocation: bool) -> Self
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
        let regs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let r2 = Arc::clone(&regs);
        let revokes: Arc<Mutex<Vec<HashMap<String, String>>>> = Arc::new(Mutex::new(Vec::new()));
        let rv2 = Arc::clone(&revokes);
        let revoke_status = Arc::new(std::sync::atomic::AtomicU16::new(200));
        let rs2 = Arc::clone(&revoke_status);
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
                        let mut doc = json!({
                            "issuer": base2,
                            "authorization_endpoint": format!("{base2}/authorize"),
                            "token_endpoint": format!("{base2}/token"),
                            "registration_endpoint": format!("{base2}/register"),
                            "code_challenge_methods_supported": ["S256"]
                        });
                        if declare_revocation {
                            // ⚠️ 刻意跟 `token_endpoint` **不是**同一个地址：
                            //    真 Sentry 那两处恰好相等，所以拿它做夹具会把
                            //    「读字段」和「复用 token 端点」两种情况混在一起。
                            doc["revocation_endpoint"] = json!(format!("{base2}/revoke"));
                        }
                        let b = doc.to_string();
                        write_response(&mut s, 200, "OK", &[], &b);
                    }
                    "/revoke" => {
                        let f = parse_form(&body);
                        rv2.lock().unwrap().push(f);
                        let st = rs2.load(std::sync::atomic::Ordering::SeqCst);
                        if st == 200 {
                            write_response(&mut s, 200, "OK", &[], "");
                        } else {
                            write_response(&mut s, st, "Nope", &[], "{\"error\":\"server_error\"}");
                        }
                    }
                    "/register" => {
                        r2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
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

        FakeFullAs {
            base,
            registers: regs,
            codes,
            forms,
            revokes,
            revoke_status,
        }
    }

    /// 撤销端点收到的所有 form。
    pub fn revokes(&self) -> Vec<HashMap<String, String>> {
        self.revokes.lock().unwrap().clone()
    }

    /// 让撤销端点回一个非 200 —— 验「对方拒了」那条路必须是 `Failed`，
    /// 而不是安静地当成撤销成功。
    pub fn set_revoke_status(&self, s: u16) {
        self.revoke_status
            .store(s, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn prm_url(&self) -> String {
        format!("{}/.well-known/oauth-protected-resource", self.base)
    }

    /// token 端点收到的所有 form。
    /// 收到过几次动态注册 —— 判「连点两下没重复注册」用。
    pub fn registers(&self) -> usize {
        self.registers.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn forms(&self) -> Vec<HashMap<String, String>> {
        self.forms.lock().unwrap().clone()
    }

    pub fn issue(&self, code: &str, challenge: &str) {
        self.codes
            .lock()
            .unwrap()
            .insert(code.to_string(), challenge.to_string());
    }
}

// ==================== 小工具 ====================

pub fn parse_form(body: &str) -> HashMap<String, String> {
    body.split('&')
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (pct_decode(k), pct_decode(v)))
        .collect()
}

pub fn pct_decode(s: &str) -> String {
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
pub fn s256(verifier: &str) -> String {
    use sha2::Digest as _;
    let mut h = sha2::Sha256::new();
    h.update(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(h.finalize())
}

/// 从授权 URL 里抠一个查询参数（测试自己的解析，不借产品的）。
pub fn q(url: &str, key: &str) -> String {
    let query = url.split_once('?').map(|(_, q)| q).unwrap_or("");
    query
        .split('&')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| pct_decode(v))
        .unwrap_or_default()
}
