//! **`legion-websearch` 的真 HTTP 端到端**（issue #855）—— 不用真 dgc。
//!
//! # 它在哪个缝里
//!
//! | 层 | 谁验 |
//! |---|---|
//! | 参数解析 / 错误码分支 / 信封 / 单轮上限 | `websearch_tool.rs` 的单测（假 `DgcTransport`） |
//! | **真 HTTP 往返 + 真 URL 拼接 + 真 session 读取** | **本文件** |
//! | 真上游的 summary 长度 / 延迟 / token 过期 | cet 那台机器（真 dgc） |
//!
//! # ⚠️ 为什么值得单开一个文件
//!
//! 假 `DgcTransport` 验不到两件事：
//!
//! 1. **`base_url` + 路径拼出来是什么**（`http://host` + `/v1/web-search/search`
//!    —— 少一个 `/` 或多了双斜杠，假 transport 一样"通过"，真服务回 404）
//! 2. **ureq 真的会把 4xx 当 `Ok` 交回来**（`http_status_as_error(false)`
//!    —— 这个开关一旦被改掉，所有错误码分支都会变成"网络失败"）
//!
//! 这两条恰好是「本机能验、且只有真 socket 能验」的部分。
//!
//! # ⚠️ 端口用 `127.0.0.1:0`
//!
//! 让操作系统分配 —— 写死端口在 CI 上迟早撞（同 `#697` 那类"共享资源"事故）。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;

use ides_core::tool::Tool;
use serde_json::{json, Value};

use legion_ides::dgc_account::{DgcAccount, DgcTransport, UreqTransport, SESSION_FILE};
use legion_ides::websearch_tool::{LegionWebSearchTool, WebSearchRuntime};

/// ⭐ **本文件内部的串行门** —— 3 个测试会共用 `DgcAccount` 的**进程级单槽** token 缓存。
///
/// # ⚠️ 为什么必须串行（这里埋着 flaky 的种子）
///
/// `REFRESH_GATE` 是一个 `static`，**一个进程只放一份 token**。而本文件每个测试
/// 都用**自己的临时 session 路径** ⇒ 路径互不匹配 ⇒
///
/// ```text
/// A 刷 → 槽=A     B 刷 → 槽=B（顶掉 A）
/// A 要发搜索 → 缓存 miss（槽是 B）→ **再刷一次**
///   ⇒ A 的假 dgc 只准备了 2 条脚本（token + 搜索），这里却来了 3 个请求
///   ⇒ 第 2 个 refresh 收到的是「搜索结果」的 JSON ⇒ 报「刷新响应里没有 access_token」
/// ```
///
/// 那条报错跟被测代码毫无关系，纯粹是测试自己撞了共享状态。
///
/// ⚠️ **注意这把锁跟 lib 里那把不是同一把**（`legion_ides::dgc_account::test_serial`
/// 是 `#[cfg(test)] pub(crate)`，集成测试是外部 crate，看不见 —— 那边的 cfg 不生效）。
/// 而且它们是**不同进程**，本来就该各有一把。
///
/// 判据同 lib 那边：**共享一个 `static` 就必须共享一把锁**。
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 拿串行锁（中毒也继续 —— 保护的是「别并发」，不是绝对正确）。
fn gate() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// 跑一个 async 测试体 —— **同步外壳**，这样锁不会跨 await 持有。
///
/// # ⚠️ 为什么不用 `#[tokio::test]`
///
/// `#[tokio::test]` 生成的是一个 `async fn`，而串行门的 `MutexGuard` 要活到整个
/// 测试结束 ⇒ 它就**跨 await 持有**了。clippy 的 `await_holding_lock`
/// （correctness 级，`-D warnings` 下直接红）就是这么抓的：
///
/// ```text
/// error: this `MutexGuard` is held across an await point
/// ```
///
/// 那**不是误报**：跨 await 持 std 锁在真多线程 runtime 下会死锁。
/// ⇒ 改成「同步函数拿锁 → `block_on` 跑 async 体」：锁在 async 块**外面**，
/// 从编译器视角它是同步持有的，而实际语义完全一样（测试本来就是串行的）。
fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("建测试 runtime")
        .block_on(fut)
}

/// 起一个「按脚本回固定响应」的假 dgc —— 返回 (base_url, 已收到的请求行, 线程句柄)。
///
/// ⚠️ 每个请求一条响应，按顺序发；脚本用完还有请求进来 ⇒ **panic 在服务端线程**。
/// 那正是我们想抓的「多发了一次」。
fn fake_dgc(
    script: Vec<(u16, String)>,
) -> (
    String,
    Arc<std::sync::Mutex<Vec<String>>>,
    std::thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑端口");
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen2 = Arc::clone(&seen);

    let handle = std::thread::spawn(move || {
        for (status, body) in script {
            let (mut sock, _) = listener.accept().expect("accept");
            // 读到空行为止（headers 结束）+ 按 Content-Length 读 body
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).expect("请求行");
            seen2.lock().unwrap().push(line.trim_end().to_string());

            let mut content_len = 0usize;
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 {
                    break;
                }
                if h == "\r\n" || h == "\n" {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_len = v.trim().parse().unwrap_or(0);
                }
            }
            if content_len > 0 {
                let mut buf = vec![0u8; content_len];
                reader.read_exact(&mut buf).expect("body");
            }

            let reason = match status {
                200 => "OK",
                401 => "Unauthorized",
                403 => "Forbidden",
                429 => "Too Many Requests",
                502 => "Bad Gateway",
                503 => "Service Unavailable",
                _ => "Status",
            };
            let resp = format!(
                "HTTP/1.1 {status} {reason}\r\n\
                 Content-Type: application/json\r\n\
                 Content-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes());
            let _ = sock.flush();
        }
    });

    (format!("http://127.0.0.1:{port}"), seen, handle)
}

fn token_body() -> (u16, String) {
    (
        200,
        json!({
            "access_token": "a1",
            "refresh_token": "r2",
            "token_type": "Bearer",
            "expires_in": 7200
        })
        .to_string(),
    )
}

/// 造一个「用真 `UreqTransport`、session 在临时目录」的账户。
fn real_transport_account(base_url: &str) -> (tempfile::TempDir, DgcAccount) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(SESSION_FILE);
    std::fs::write(
        &path,
        "refresh_token = \"r1\"\nidentifier = \"me@example.com\"\n",
    )
    .unwrap();
    let account: Arc<dyn DgcTransport> = Arc::new(UreqTransport);
    let acc = DgcAccount::with_transport(base_url, account, &path);
    (dir, acc)
}

#[test]
fn 真_http_往返_路径和响应都对得上() {
    let _g = gate();
    block_on(async {
        let (base, seen, handle) = fake_dgc(vec![
            token_body(),
            (
                200,
                json!({
                    "query": "rust",
                    "provider": "deepseek",
                    "degraded": false,
                    "count": 1,
                    "results": [{
                        "title": "Rust",
                        "url": "https://www.rust-lang.org/",
                        "snippet": "短",
                        "summary": "长",
                        "site_name": "rust-lang.org"
                    }]
                })
                .to_string(),
            ),
        ]);

        let (dir, account) = real_transport_account(&base);
        let runtime = Arc::new(WebSearchRuntime::new(dir.path(), Some("t2".into())));
        let tool = LegionWebSearchTool::with_account(runtime, Arc::new(account));

        let out = tool.call(r#"{"query":"rust"}"#).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();

        assert_eq!(v["results"][0]["summary"], "长");
        assert!(v["billing"].as_str().unwrap().contains("未回传"));

        // ⚠️ 这两条是全文件的核心：路径拼对了没有（假 transport 验不到这一层）
        let lines = seen.lock().unwrap().clone();
        assert_eq!(
            lines.len(),
            2,
            "应该正好两个请求：refresh + search，收到 {lines:?}"
        );
        assert!(
            lines[1].starts_with("POST /v1/web-search/search "),
            "搜索路径必须是 `/v1/web-search/search`（单斜杠），实际：{}",
            lines[1]
        );

        handle.join().unwrap();
    })
}

#[test]
fn 真_http_下_429_不被当成网络错() {
    let _g = gate();
    block_on(async {
        let (base, _seen, handle) = fake_dgc(vec![
            token_body(),
            (429, json!({"detail": "too many"}).to_string()),
        ]);

        let (dir, account) = real_transport_account(&base);
        let runtime = Arc::new(WebSearchRuntime::new(dir.path(), Some("t2".into())));
        let tool = LegionWebSearchTool::with_account(runtime, Arc::new(account));

        let out = tool.call(r#"{"query":"x"}"#).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();

        // ⚠️ 这条守的是 `UreqTransport` 的 `http_status_as_error(false)`：
        //    那个开关一旦被改掉，429 会变成 `DgcError::Net("status code 429")`
        //    ⇒ 用户看到「检查网络」，而真实原因是限流。
        assert_eq!(
            v["error"], "rate_limited",
            "429 必须走限流分支，不是网络分支：{v}"
        );

        handle.join().unwrap();
    })
}

#[test]
fn 真_http_下_502_带出对面原话() {
    let _g = gate();
    block_on(async {
        let (base, _seen, handle) = fake_dgc(vec![
            token_body(),
            (
                502,
                json!({"detail": {"providers": {"deepseek": "timeout"}}}).to_string(),
            ),
        ]);

        let (dir, account) = real_transport_account(&base);
        let runtime = Arc::new(WebSearchRuntime::new(dir.path(), Some("t2".into())));
        let tool = LegionWebSearchTool::with_account(runtime, Arc::new(account));

        let out = tool.call(r#"{"query":"x"}"#).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();

        assert_eq!(v["error"], "upstream_down");
        assert!(
            v["message"].as_str().unwrap().contains("timeout"),
            "502 的正文（逐家原因）必须活到 agent 手上：{v}"
        );

        handle.join().unwrap();
    })
}
