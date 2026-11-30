//! **#1237 红线 · 端到端**：票**不能**从「对方的话」那条路漏进日志。
//!
//! # 这条守的是什么（一个具体的、会发生的场景）
//!
//! `oauth_audit.rs` 里那条 `never_leaks_the_token` 只保证：**我们自己**不把
//! `BearerMark` 拼成明文。它管不到另一条路 ——
//!
//! ```text
//! 对方回的 body  ⇒  OAuthError::BadDocument.detail（截 200 字符）
//!                ⇒  e.to_string()
//!                ⇒  Audit::Refreshed.detail
//!                ⇒  日志文件
//! ```
//!
//! 授权服务器把请求里的 `refresh_token` 回显在错误响应里是**现实里会发生的事**
//! （“unknown token …” 这类文案）。而 `~/.legion/logs/*.jsonl` **用户会拿去贴 issue**。
//!
//! ⇒ 只在类型上做脱敏不够：票还有第二个出口，而那个出口是**别人写的字符串**。
//!
//! # 这条测试为什么必须走真 TCP + 真 subscriber
//!
//! 它要证的是「**端到端**不漏」，不是「那个函数返回了对的值」：
//!
//! - 假 AS 要真的把票放进 body —— 否则根本没在测泄漏路径；
//! - 日志要真的经过 `tracing` → `Layer` → `Writer` 落到盘上 —— 否则「不漏」可能只是「没写」。
//!
//! # 两个断言，缺一不可
//!
//! 1. **正控**：错误文案里**确实**带着票（证明这条路径真的会把票带出来，
//!    测试没有因为「压根没走到那条分支」而假绿）；
//! 2. **判据**：日志文件全文 `contains(票)` 必须为 false。
//!
//! ⚠️ 只有第 2 条的话，哪天 `BadDocument` 改了文案、不再带 body，这条测试会**永远绿**
//! 而实际什么都没验 —— 那正是「看到绿点了但其实是空判据」。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;

use legion_core::domain::scope::Scope;
use legion_core::logging::{LogConfig, LogLevel, LogWriter};
use legion_core::mcp::oauth::exchange::TokenSet;
use legion_core::mcp::oauth::session::OAuthSession;
use legion_core::mcp::oauth::store::{self, TokenRecord};
use legion_core::paths::Roots;

/// 测试用的票 —— **故意做成可 grep 的**（真票不长这样）。
/// 它同时是「被回显进 body 的那个值」。
const SECRET_RT: &str = "SECRET-REFRESH-TOKEN-DO-NOT-LOG-9f2a1c";

/// 起一个「把传进来的 body 原样回吐」的假 token 端点。
///
/// 返回 `(addr, 收到的请求数是否至少一次)` —— 第二个值这里不用，但保留
/// 结构是为了让下一个人加断言时不用重写。
fn start_echo_server(body: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑不上回环端口");
    let addr = listener.local_addr().unwrap().to_string();
    let body = Arc::new(body);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { break };
            // 读掉请求（不用解析 —— 这个桩只关心「回了什么」）
            let mut buf = [0u8; 8192];
            let _ = s.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = s.write_all(resp.as_bytes());
            let _ = s.flush();
            let _ = s.shutdown(std::net::Shutdown::Write);
        }
    });
    addr
}

#[test]
fn echoed_token_never_reaches_the_log_file() {
    assert!(
        !tracing::dispatcher::has_been_set(),
        "本测试二进制里已经有全局 subscriber ⇒ 这条测试的前提不成立"
    );

    // ── 日志目录 ──────────────────────────────────────────
    let tmp_dir = tempfile::Builder::new()
        .prefix("legion-oauth-audit-redact-")
        .tempdir()
        .expect("建临时目录失败");
    let logdir = tmp_dir.path().join("logs");
    let writer = Arc::new(LogWriter::new(LogConfig {
        dir: logdir.clone(),
        fallback_dir: tmp_dir.path().join("fallback"),
        level: LogLevel::Trace,
        max_file_bytes: 10 * 1024 * 1024,
        keep_days: 7,
        crash_keep_days: 30,
        max_total_bytes: 50 * 1024 * 1024,
    }));
    assert!(
        legion_core::logging::tracing_bridge::install(writer, "redact-e2e"),
        "装 subscriber 失败"
    );

    // ── 假 token 端点：200 + 非 JSON，body 里**回显这张票** ──
    //
    // ⚠️ 为什么是 200 + 非 JSON：那样才会走到 `exchange::token_request` 的
    //    `BadDocument` 分支，而**只有那个分支的 `Display` 会把 body 拼进文案**
    //    （`error.rs` 里 `Self::Http` 用的是 `..`，故意不输出 detail）。
    //    换成 400 就测不到这条泄漏路径了。
    let echoed = format!("unknown refresh token: {SECRET_RT} (revoked)");
    let token_endpoint = format!("http://{}/token", start_echo_server(echoed.clone()));

    // ── 盘上一份指向那个端点的票 ───────────────────────────
    let home = tmp_dir.path().join("home");
    let roots = Roots::from_home(&home);
    let dir = store::dir_for(&roots, &Scope::Agent("t1".to_string()));
    store::save(
        &dir,
        "srv",
        &TokenRecord {
            tokens: TokenSet {
                access_token: "AT-whatever".to_string(),
                refresh_token: Some(SECRET_RT.to_string()),
                expires_at: Some(1_800_000_000),
                token_type: Some("Bearer".to_string()),
                scope: None,
            },
            token_endpoint,
            client_id: "client-under-test".to_string(),
            resource: "https://example.invalid/mcp".to_string(),
            revocation_endpoint: None,
        },
    )
    .expect("写票失败");

    // ── 真刷一次 ──────────────────────────────────────────
    let cfg = legion_core::domain::mcp::McpServerConfig {
        id: "srv".to_string(),
        name: "srv".to_string(),
        enabled: true,
        tools_filter: Default::default(),
        transport: legion_core::domain::mcp::McpTransport::Http {
            url: "https://example.invalid/mcp".to_string(),
            headers: vec![],
        },
        owner: Some("t1".to_string()),
    };
    let session = OAuthSession::load(&roots, &cfg)
        .expect("load 不该报错")
        .expect("应当读到刚写的那张票");

    let err = session
        .refresh_now()
        .expect_err("对方回了非 JSON，刷新必须失败");

    // ── 正控：错误文案里**确实**带着票 ────────────────────
    //
    // ⚠️ 这条红了说明「泄漏路径没被走到」，那第 2 条断言就是空判据。
    //    它红的时候**别删它**，去看 `exchange.rs` 是不是改了口径。
    assert!(
        err.to_string().contains(SECRET_RT),
        "正控失败：错误文案里没有票 ⇒ 这条测试没在测泄漏路径。\n实际文案：{err}"
    );

    // ── 判据：日志文件里绝不许有票 ────────────────────────
    let mut raw = String::new();
    for entry in std::fs::read_dir(&logdir)
        .expect("读日志目录失败")
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("legion-") && name.ends_with(".jsonl") {
            raw.push_str(&std::fs::read_to_string(entry.path()).unwrap());
        }
    }

    assert!(
        !raw.contains(SECRET_RT),
        "⛔ 日志文件里出现了票的明文（还是对方回显进来的）！\n{raw}"
    );
    // 连一段够长的前缀都不许有（防止「截一半算脱敏」）
    assert!(
        !raw.contains("SECRET-REFRESH-TOKEN"),
        "日志里出现了票的一段：\n{raw}"
    );

    // ── 而且那条审计确实写下来了（不是「压根没写所以不漏」）──
    assert!(
        raw.contains("refreshed"),
        "审计事件根本没落盘 —— 「不漏」是因为没写，不是因为脱敏。\n{raw}"
    );
    assert!(
        raw.contains(legion_core::mcp::oauth::audit::REDACTED),
        "脱敏标记没出现 ⇒ 要么没走脱敏，要么 body 压根没进 detail。\n{raw}"
    );
}
