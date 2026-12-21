//! ⭐ **webhook → 传呼 inbox 的整条回路**（#1534）—— 真起 listener、真发 HTTP、真落库。
//!
//! 这条测试覆盖的是**三块拼起来**的样子：
//!
//! ```text
//! [1] legion_core::webhook::server   —— HTTP（鉴权 / 解析 / 过滤 / 限长）
//! [2] legion_ides::webhook_inbox     —— Inbound → post()
//! [3] legion_mail                    —— 落库（mail_message / mail_recipient）
//! ```
//!
//! 单元测试里这三块各自为战（每块有自己那一套）；这条要的是
//! 「**从一条 HTTP 请求到库里多一行**」—— 中间任何一格接错都会被它抓到。
//!
//! ⚠️ 用 `LEGION_HOME` 隔离（`paths::should_isolate_test_home` 自动做）——
//! 这个测试**不碰用户真正的 `~/.legion`**：它要往 `profiles/` 里造一个假的在册人。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use legion_core::db::Db;
use legion_core::webhook::config::WebhookConfig;
use legion_core::webhook::server::WebhookServer;
use legion_core::webhook::server::PATH;
use legion_ides::webhook_inbox;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

fn fresh_db() -> Arc<Db> {
    let db = Db::open_in_memory().unwrap();
    legion_mail::schema::migrate(&db).unwrap();
    Arc::new(db)
}

/// 造一个「在册的」agent（目录名 = id）—— 出站闸查的就是 `profiles/` 下的目录名。
fn ensure_profile(id: &str) {
    if let Ok(roots) = legion_core::paths::Roots::try_detect() {
        let _ = std::fs::create_dir_all(roots.profiles().join(id));
    }
}

/// 发一条 POST，回 (状态码, 响应体)。按 `Content-Length` 读 —— 不等 EOF（keep-alive）。
fn post(port: u16, token: Option<&str>, body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("连不上 listener");
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut req = format!(
        "POST {PATH} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    let _ = s.write_all(req.as_bytes());
    let mut out = Vec::new();
    let mut b = [0u8; 1];
    loop {
        match s.read(&mut b) {
            Ok(0) => break,
            Ok(_) => {
                out.push(b[0]);
                if out.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let head = String::from_utf8_lossy(&out).to_string();
    let code = head
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let clen: usize = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") {
                v.trim().parse().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    let mut body = vec![0u8; clen];
    if clen > 0 {
        let _ = s.read_exact(&mut body);
    }
    (code, String::from_utf8_lossy(&body).to_string())
}

fn start(db: &Arc<Db>) -> WebhookServer {
    let cfg = WebhookConfig {
        enabled: true,
        bind: "127.0.0.1".into(),
        port: 0,
        token: TOKEN.into(),
        muted: vec![],
    };
    WebhookServer::start(&cfg, webhook_inbox::deliverer(Arc::clone(db))).unwrap()
}

fn mail_count(db: &Db) -> i64 {
    db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap()
}

#[test]
fn http_post_lands_in_the_inbox_of_each_recipient() {
    ensure_profile("zg");
    let db = fresh_db();
    let srv = start(&db);
    let port = srv.addr().port();

    let body = serde_json::json!({
        "to": ["zg@legion.local"],
        "subject": "门禁红了: legion / main",
        "body": "cargo test 失败 3 条 —— http://gitea/run/1"
    })
    .to_string();
    let (code, resp) = post(port, Some(TOKEN), &body);
    assert_eq!(code, 200, "{resp}");
    assert_eq!(mail_count(&db), 1, "库里该多一封信：{resp}");

    // 信的内容对得上
    let (subject, channel, direction): (String, String, String) = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT subject, channel, direction FROM mail_message LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!(subject, "门禁红了: legion / main");
    assert_eq!(channel, "webhook");
    assert_eq!(direction, "in");
    srv.stop();
}

#[test]
fn unknown_recipient_is_reported_skipped_not_posted() {
    let db = fresh_db();
    // ⚠️ 不 ensure 「nosuch」⇒ 它不在册
    let srv = start(&db);
    let port = srv.addr().port();
    let body = serde_json::json!({
        "to": "nosuch@legion.local",
        "subject": "s",
        "body": "b"
    })
    .to_string();
    let (code, resp) = post(port, Some(TOKEN), &body);
    assert_eq!(code, 200, "{resp}");
    let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
    assert!(v["delivered"].as_array().unwrap().is_empty());
    assert_eq!(v["skipped"][0]["to"], "nosuch@legion.local");
    let reason = v["skipped"][0]["reason"].as_str().unwrap();
    assert!(reason.starts_with("blocked:"), "{reason}");
    assert_eq!(mail_count(&db), 0, "不在册的人不该落库");
    srv.stop();
}

#[test]
fn same_delivery_header_twice_lands_once() {
    ensure_profile("zg");
    let db = fresh_db();
    let srv = start(&db);
    let port = srv.addr().port();
    let body = serde_json::json!({"to": "zg", "subject": "s", "body": "b"}).to_string();

    // 同一个 X-Gitea-Delivery：两次请求
    for _ in 0..2 {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let req = format!(
            "POST {PATH} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nX-Gitea-Delivery: d-777\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let _ = s.write_all(req.as_bytes());
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
    }
    assert_eq!(mail_count(&db), 1, "同一个 delivery 重送只该有一封");
    srv.stop();
}

#[test]
fn no_token_is_401() {
    ensure_profile("zg");
    let db = fresh_db();
    let srv = start(&db);
    let port = srv.addr().port();
    let body = serde_json::json!({"to": "zg", "subject": "s", "body": "b"}).to_string();
    let (code, _) = post(port, None, &body);
    assert_eq!(code, 401);
    assert_eq!(mail_count(&db), 0);
    srv.stop();
}

/// ⭐ 绑**这张网卡的 IP**（不是 0.0.0.0，也不是 127.0.0.1）—— 真的能听、能连、能收。
///
/// 判据：Gitea / runner 在**别的机器**上，只能打到 LAN IP。
///
/// ⚠️ **opt-in**：只有显式设了 `WEBHOOK_TEST_BIND_IP=<网卡 IP>`（真机验收时用，
/// 如 `WEBHOOK_TEST_BIND_IP=192.168.0.8`）才跑；没设就打印 skip 直接 return。
///
/// 为什么不再「自己拿默认路由那张网卡的 IP 来 listen」（#1697）：Windows 上
/// 程序 listen 一个非回环地址、又没有现成的防火墙规则 ⇒ 系统弹「Windows 安全
/// 中心」的允许访问框，人不在就挂着；测试 exe 每次重编 hash 都变，旧规则匹配
/// 不上又弹一次（本机积了 16 条 Allow 规则，CI 的 windows job 也弹过）。
/// 绑 `127.0.0.1` 的那几条（`cfg()` 里 `bind: "127.0.0.1"`）不弹。
///
/// 代价：无人值守 / CI 不再自动验「绑 LAN IP 真能听」这一条 —— 这是有意的：
/// 让「跑测试」不再变成「得有人在 Windows 桌面前点一下允许」。
#[test]
fn binds_to_this_machines_lan_ip_when_it_has_one() {
    let raw = match std::env::var("WEBHOOK_TEST_BIND_IP") {
        Ok(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => {
            eprintln!(
                "[skip] 没设 WEBHOOK_TEST_BIND_IP —— 跳过 LAN 绑定测试（Windows 上绑非回环地址会弹防火墙框，#1697）"
            );
            return;
        }
    };
    let ip: std::net::IpAddr = raw.parse().expect("WEBHOOK_TEST_BIND_IP 得是 IP 字面量");
    if ip.is_loopback() || ip.is_unspecified() {
        eprintln!("[skip] WEBHOOK_TEST_BIND_IP={ip} 是 loopback / 未指定地址 —— 这条要的是网卡 IP");
        return;
    }
    eprintln!("[info] 绑的 LAN IP = {ip}");
    ensure_profile("zg");
    let db = fresh_db();
    let cfg = WebhookConfig {
        enabled: true,
        bind: ip.to_string(),
        port: 0,
        token: TOKEN.into(),
        muted: vec![],
    };
    let srv = WebhookServer::start(&cfg, webhook_inbox::deliverer(Arc::clone(&db))).unwrap();
    let addr = srv.addr();
    assert_eq!(addr.ip(), ip, "监听的该是那张网卡的 IP，不是 0.0.0.0");

    let mut s = TcpStream::connect(addr).expect("连 LAN IP 应该通");
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let body = serde_json::json!({"to": "zg", "subject": "lan", "body": "b"}).to_string();
    let req = format!(
        "POST {PATH} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(req.as_bytes());
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    assert_eq!(mail_count(&db), 1, "LAN IP 收的也该落库");
    srv.stop();
}
