//! webhook 的 **listener**（tiny_http）—— 走完 鉴权 → 解析 → 过滤 → 交给 Deliverer。
//!
//! ## 它只认一个路由
//!
//! `POST /api/webhook`（其余一律 404；非 POST 405）。
//! **没有 GET、没有别的路径** —— 这个口的能力只有「塞一封信」，不开任何读接口。
//!
//! ## 一层一层挡什么
//!
//! | 层 | 挡什么 | 失败回什么 |
//! |---|---|---|
//! | 路由 | 顺手扫到别的路径 | 404 |
//! | `Authorization: Bearer <token>` | 没钥匙的人 | 401 |
//! | 限流（每 IP 60 次 / 60 秒） | 拿到钥匙后打满 CPU | 429 |
//! | 体长 ≤ 64 KiB | 往这儿灌大包 | 413 |
//! | JSON 解析 + 地址归一 | 写错 / 写歪 | 400 |
//! | 静音名单 · 自激闸 · CI 未完成 | 用户配的 / 写死的 | 200（`skipped` 里带原因） |
//! | 路由不出收件人（payload 没 assignee / 没 sender） | 没人该收这一封 | 200（`skipped: no-recipient`） |
//!
//! ## ⚠️ 为什么这里**不做 Host / Origin 校验**（跟 local_server 不一样）
//!
//! local_server 那两道挡的是**浏览器**：DNS rebinding（Host）和别的网页跨源
//! 调我们的 API（Origin）。这里调它的是 Gitea 服务端 / CI runner ——
//! **它们不是浏览器**：不带 Origin、Host 是 LAN IP（`192.168.0.8:18990`）。
//! 浏览器那条路呢？浏览器发 `Authorization` 头必须过 CORS 预检 ⇒
//! 我们**不回任何 CORS 头** ⇒ 跨源请求会被浏览器自己拦下。
//!
//! ## ⚠️ 绑哪张网卡是配置说了算，**不是 `0.0.0.0`**
//!
//! 见 `config.rs` 的 `validate`：`0.0.0.0` / `::` 被拒。要露 LAN 就得写明
//! 是哪张网卡的 IP。IP 变了 ⇒ `bind` 起不来 ⇒ 明确报错（见壳的 `apply`），
//! **不静默换一张网卡**。

use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tiny_http::{Header, Method, Request, Response, StatusCode};

use super::config::WebhookConfig;
use super::message::{self, Inbound, MAX_BODY_BYTES};

/// 唯一的路由。
pub const PATH: &str = "/api/webhook";

/// 每个 IP 在 [`RATE_WINDOW`] 里最多能打多少次。
pub const RATE_MAX: u32 = 60;
pub const RATE_WINDOW: Duration = Duration::from_secs(60);

/// 一个收件人的投递结果 —— 由调用方的 [`Deliverer`] 给回来。
#[derive(Debug, Clone, PartialEq)]
pub enum RecResult {
    Delivered {
        message_id: String,
        /// `false` = 幂等命中（这封以前就收过了）—— 不是错
        inserted: bool,
    },
    Skipped {
        reason: String,
    },
}

/// 落信那一步 —— **core 不认识 legion-mail**，所以由调用方注入。
///
/// 入参是**已经过滤过**的 `Inbound`（静音 / 自激已经不在 `to` 里）。
/// 返回的 Vec 应当**跟 `inbound.to` 一一对齐**（第 i 个结果就是第 i 个收件人）；
/// 少了的位置服务端会按 `skipped: "no-result"` 补上（不静默丢）。
///
/// 返回 `Err` ⇒ 整次请求 500。
pub type Deliverer = Arc<dyn Fn(&Inbound) -> Result<Vec<RecResult>, String> + Send + Sync>;

/// 一个跑着的 webhook listener。
pub struct WebhookServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl WebhookServer {
    /// 起一个 listener。`cfg` 里的 `bind` + `port` 就是监听地址。
    ///
    /// ⚠️ 绑不上（端口被占 / 这张网卡现在没有这个 IP）⇒ `Err`。
    /// 调用方要把它如实报出来 —— 「配置里写着启用、其实没在听」是最坏的静默。
    ///
    /// 收到请求会把**原文**落到 [`crate::paths::webhook_spool_root`]，
    /// 并在通知正文末尾给一行 `原文: <path>`（见 [`Self::start_with_spool`]）。
    pub fn start(cfg: &WebhookConfig, deliver: Deliverer) -> std::io::Result<Self> {
        Self::start_with_spool(cfg, deliver, Some(crate::paths::webhook_spool_root()))
    }

    /// 跟 [`Self::start`] 一样，但**原文落盘根可以指定**：`None` = 不落盘。
    ///
    /// 生产走 [`Self::start`]（数据根下的 `webhook-spool/`）；测试传 `None`
    /// 或临时目录 —— 别让测试往数据根里写。
    pub fn start_with_spool(
        cfg: &WebhookConfig,
        deliver: Deliverer,
        spool_root: Option<PathBuf>,
    ) -> std::io::Result<Self> {
        let ip: IpAddr = cfg.bind.trim().parse().map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("监听地址 `{}` 不是合法 IP", cfg.bind),
            )
        })?;
        let want = SocketAddr::new(ip, cfg.port);
        let server = tiny_http::Server::http(want)
            .map_err(|e| std::io::Error::other(format!("webhook 起不来（{want}）：{e}")))?;
        let addr = server
            .server_addr()
            .to_ip()
            .ok_or_else(|| std::io::Error::other("拿不到 webhook 的监听地址"))?;

        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = Arc::clone(&stop);
        let ctx = Arc::new(Ctx {
            token: cfg.token.clone(),
            muted_keys: cfg.muted_keys(),
            deliver,
            limiter: Limiter::new(),
            spool_root,
        });

        let handle = std::thread::Builder::new()
            .name("legion-webhook".to_string())
            .spawn(move || {
                while !stop2.load(Ordering::Relaxed) {
                    match server.recv_timeout(Duration::from_millis(200)) {
                        Ok(Some(req)) => handle(req, &ctx),
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
            })?;

        Ok(Self {
            addr,
            stop,
            handle: Some(handle),
        })
    }

    /// 实际监听地址（`port=0` 时这里是系统给的端口）。
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// 停掉并等端口**真的放掉**（**消费 self** —— 返回后在同一个 `addr` 上立刻
    /// `start` 不会撞 EADDRINUSE）。
    ///
    /// ⚠️ 「我们的线程 join 完了」≠「端口放掉了」：`tiny_http::Server` 的 accept
    /// 线程是它自己 spawn 的 **detached** 线程，listener 握在那根线程手里；
    /// `Drop for Server` 只 `close=true` + connect 自己一下把它戳醒，**不等它退**
    /// （tiny_http 0.12 `src/lib.rs:421-445`）。所以 join 之后还得等端口真能 bind 上
    /// —— 不然 CI 上 `stopping_releases_the_port` 会随机红（#1695）。
    ///
    /// **尽力**等端口放掉：最多 `STOP_WAIT`（1s），到点还是绑不上就如实打一行
    /// 到 stderr 后返回 —— 别把「停 listener」变成卡死。`stop()` 没有失败通道（返回 `()`），
    /// 所以**不静默**：那一行就是超时的痕迹（多半是别的进程占着这个端口，不是我们这边）。
    ///
    /// ⚠️ 探针绑上之后**立刻 drop**（`wait_port_free` 里做了）：忘 drop 的话 `stop()`
    /// 返回时端口就被探针自己占着，紧接着的 `start()` 会撞上自己。
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        if !wait_port_free(self.addr, STOP_WAIT) {
            eprintln!(
                "[webhook] stop() 等了 {STOP_WAIT:?} 端口 {} 还没放掉（可能被别的进程占着）",
                self.addr
            );
        }
    }
}

/// `stop()` 里等端口放掉的上限。正常情况被戳醒的 accept 线程几毫秒就退了。
///
/// 实测（Windows，2026-12-21，30 轮）：~2s 的停顿落在 `join` 里（tiny_http 的
/// `Server::drop` 里 connect 自己；join 的 p50 2047ms / max 2068ms），**已经
/// 被 join 等掉了**；join 之后到能 bind 上只剩 p50 0ms / max 7ms。
/// ⇒ 1s 是那截余量的 ~140 倍。（#1695 评论 26040 的 drop 最长 2.06s 也是
/// 那一段 —— 它在 join 里，不在这个 deadline 内。）
const STOP_WAIT: Duration = Duration::from_millis(1000);
/// 等端口时两次探针的间隔。
const STOP_POLL: Duration = Duration::from_millis(5);

/// 等 `addr` 能 `TcpListener::bind` 上（**绑上就立刻放掉**）—— `true` = 端口空了。
///
/// 判据是「能不能绑上」，不是「线程还在不在」：别的进程占着同一个端口也会一直
/// 绑不上，那种情况到 `deadline` 就返回 `false`，别硬等。
///
/// ⚠️ 探针本身是一次**真 bind**：Linux 的 `TcpListener::bind` 带 SO_REUSEADDR，
/// 但那只放过 TIME_WAIT —— 旧 listener 还在 LISTEN 时照样 EADDRINUSE
/// ⇒ 「绑上了」确实等于「旧的已经不听了」。
fn wait_port_free(addr: SocketAddr, deadline: Duration) -> bool {
    let t0 = Instant::now();
    loop {
        if let Ok(l) = TcpListener::bind(addr) {
            drop(l);
            return true;
        }
        if t0.elapsed() >= deadline {
            return false;
        }
        std::thread::sleep(STOP_POLL);
    }
}

impl Drop for WebhookServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // ⚠️ 不 join：Drop 可能发生在自己的线程里（panic 展开等），join 会自锁。
        //    要「立刻能重绑同一个端口」请显式调 [`WebhookServer::stop`]。
        self.handle.take();
    }
}

// ─────────────────────── 请求处理 ───────────────────────

struct Ctx {
    token: String,
    muted_keys: Vec<String>,
    deliver: Deliverer,
    limiter: Limiter,
    /// 原文落盘的根；`None` = 不落盘（测试）。
    spool_root: Option<PathBuf>,
}

/// 往通知正文末尾加一行；正文为空时不留空行。
fn append_line(body: &mut String, line: &str) {
    if !body.is_empty() {
        body.push('\n');
    }
    body.push_str(line);
}

fn handle(mut req: Request, ctx: &Ctx) {
    let url = req.url().to_string();
    let (path, qs) = crate::local_server::router::split_url(&url);

    if path != PATH {
        return reply_json(
            req,
            404,
            serde_json::json!({"ok": false, "error": "not found"}),
        );
    }
    if req.method() != &Method::Post {
        return reply_json(
            req,
            405,
            serde_json::json!({"ok": false, "error": "只收 POST"}),
        );
    }

    // 限流：拿到钥匙后才算贵，但限流放在鉴权前 —— 不然靠猜 token 就能打满
    if let Some(ip) = peer_ip(&req) {
        if !ctx.limiter.allow(ip) {
            return reply_json(
                req,
                429,
                serde_json::json!({"ok": false, "error": "太频繁了（每 IP 60 秒 60 次）"}),
            );
        }
    }

    // 鉴权：Authorization: Bearer <token>（容错：裸 token 也认 —— Gitea 那个
    // 「授权标头」字段里用户可能就是把 token 原样贴进去的）
    let got = request_header(&req, "authorization");
    if !token_ok(&ctx.token, got.as_deref()) {
        return reply_json(
            req,
            401,
            serde_json::json!({"ok": false, "error": "bad token"}),
        );
    }

    // 体长：先看 Content-Length（不回读），再按上限截断读
    if let Some(cl) =
        request_header(&req, "content-length").and_then(|v| v.trim().parse::<usize>().ok())
    {
        if cl > MAX_BODY_BYTES {
            return reply_json(
                req,
                413,
                serde_json::json!({"ok": false, "error": format!("请求体太大（上限 {MAX_BODY_BYTES} 字节）")}),
            );
        }
    }
    let mut buf = Vec::new();
    let read = {
        let mut r = req.as_reader().take((MAX_BODY_BYTES + 1) as u64);
        r.read_to_end(&mut buf)
    };
    if let Err(e) = read {
        return reply_json(
            req,
            400,
            serde_json::json!({"ok": false, "error": format!("读请求体失败：{e}")}),
        );
    }
    if buf.len() > MAX_BODY_BYTES {
        return reply_json(
            req,
            413,
            serde_json::json!({"ok": false, "error": format!("请求体太大（上限 {MAX_BODY_BYTES} 字节）")}),
        );
    }

    let query = crate::local_server::router::parse_query(qs);
    let headers: Vec<(String, String)> = req
        .headers()
        .iter()
        .map(|h| {
            (
                h.field.as_str().as_str().to_ascii_lowercase(),
                h.value.as_str().to_string(),
            )
        })
        .collect();

    let mut inbound = match message::parse(&query, &headers, &buf) {
        Ok(x) => x,
        Err(e) => {
            return reply_json(req, 400, serde_json::json!({"ok": false, "error": e}));
        }
    };

    // 原文落盘：通知里只放摘要 + 一行 `原文: <path>` —— 要细节的 agent 自己 `read`。
    // ⚠️ 落盘失败**不改 HTTP 结果**：信还是要送到的，只是正文里没有那一行。
    if let Some(root) = ctx.spool_root.as_deref() {
        match super::spool::write(root, &buf) {
            Ok(p) => append_line(&mut inbound.body, &format!("原文: {}", p.display())),
            Err(e) => tracing::warn!(error = %e, "webhook 原文落盘失败（通知里不带路径）"),
        }
    }

    // 路由不出来（比如没人领的 issue）—— 不是 400：Gitea 会把 400 记成投递失败、重试。
    if inbound.to.is_empty() {
        tracing::info!(event = ?inbound.event, "webhook 路由不出收件人");
        return reply_json(
            req,
            200,
            serde_json::json!({
                "ok": true,
                "delivered": [],
                "skipped": [{"reason": "no-recipient"}]
            }),
        );
    }

    // 过滤：静音名单 + 自激闸
    let (keep, pre_skipped) = message::filter_recipients(&inbound, &ctx.muted_keys);
    let mut skipped: Vec<serde_json::Value> = pre_skipped
        .iter()
        .map(|(to, reason)| serde_json::json!({"to": to, "reason": reason}))
        .collect();
    for (to, reason) in &pre_skipped {
        tracing::info!(to = %to, reason = %reason, "webhook 跳过收件人");
    }

    if keep.is_empty() {
        return reply_json(
            req,
            200,
            serde_json::json!({"ok": true, "delivered": [], "skipped": skipped}),
        );
    }

    let filtered = Inbound {
        to: keep.clone(),
        ..inbound.clone()
    };
    let results = match (ctx.deliver)(&filtered) {
        Ok(r) => r,
        Err(e) => {
            return reply_json(
                req,
                500,
                serde_json::json!({"ok": false, "error": e, "skipped": skipped}),
            );
        }
    };

    let mut delivered: Vec<serde_json::Value> = Vec::new();
    for (i, to) in keep.iter().enumerate() {
        match results.get(i) {
            Some(RecResult::Delivered {
                message_id,
                inserted,
            }) => {
                tracing::info!(to = %to, message_id = %message_id, inserted, "webhook 落信");
                delivered.push(serde_json::json!({
                    "to": to, "messageId": message_id, "inserted": inserted
                }));
            }
            Some(RecResult::Skipped { reason }) => {
                skipped.push(serde_json::json!({"to": to, "reason": reason}));
            }
            None => {
                // ⚠️ 不静默丢：Deliverer 少给一个结果 = 这个收件人下落不明，必须说出来
                skipped.push(serde_json::json!({"to": to, "reason": "no-result"}));
            }
        }
    }

    reply_json(
        req,
        200,
        serde_json::json!({"ok": true, "delivered": delivered, "skipped": skipped}),
    );
}

/// token 对不对。
///
/// 收两种写法：`Bearer <token>` 和**裸 token**（Gitea 的「授权标头」输入框里
/// 用户可能原样贴）。空 expected ⇒ 永远 false（不许「没配 token = 谁都能进」）。
fn token_ok(expected: &str, got: Option<&str>) -> bool {
    let Some(g) = got else { return false };
    let g = g.trim();
    let g = if g.len() >= 7 && g[..7].eq_ignore_ascii_case("bearer ") {
        g[7..].trim()
    } else {
        g
    };
    !expected.is_empty() && g == expected
}

fn request_header(req: &Request, name: &str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().to_string())
}

fn peer_ip(req: &Request) -> Option<IpAddr> {
    req.remote_addr().map(|sa| sa.ip())
}

fn reply_json(req: Request, code: u16, body: serde_json::Value) {
    let data = body.to_string().into_bytes();
    let mut resp = Response::from_data(data).with_status_code(StatusCode(code));
    if let Ok(h) = Header::from_bytes(b"Content-Type", b"application/json; charset=utf-8") {
        resp = resp.with_header(h);
    }
    if let Ok(h) = Header::from_bytes(b"Connection", b"close") {
        resp = resp.with_header(h);
    }
    let _ = req.respond(resp);
}

// ─────────────────────── 限流 ───────────────────────

/// 每 IP 固定窗口计数（60s / 60 次）。
///
/// ⚠️ 不做得更细（令牌桶 / 滑动窗口）—— 这是个局域网里的 webhook 口，
/// 目的是「拿到 token 之后别把 CPU 打满」，不是防 DDoS。
struct Limiter {
    inner: Mutex<HashMap<IpAddr, (Instant, u32)>>,
}

impl Limiter {
    fn new() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
        }
    }

    fn allow(&self, ip: IpAddr) -> bool {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() > 512 {
            m.retain(|_, (t, _)| t.elapsed() < RATE_WINDOW);
        }
        let e = m.entry(ip).or_insert_with(|| (Instant::now(), 0));
        if e.0.elapsed() >= RATE_WINDOW {
            *e = (Instant::now(), 0);
        }
        if e.1 >= RATE_MAX {
            return false;
        }
        e.1 += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpStream;

    const TOKEN: &str = "00000000000000000000000000000001";

    fn cfg() -> WebhookConfig {
        WebhookConfig {
            enabled: true,
            bind: "127.0.0.1".into(),
            port: 0, // 让系统挑端口
            token: TOKEN.into(),
            muted: vec![],
        }
    }

    /// 发一条原始 HTTP 请求，回 (状态码, 响应体)。
    ///
    /// ⚠️ 不能 `read_to_string` 等 EOF —— tiny_http 默认是 keep-alive，
    /// 写完响应不关连接，读到超时（实测 10060 TimedOut）。
    /// ⇒ 先读头、按 `Content-Length` 读够那么多字节就停。
    fn http(
        port: u16,
        method: &str,
        target: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("连不上 listener");
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut req = format!(
            "{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n"
        );
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
        req.push_str(body);
        // ⚠️ 写完也不管：413 那条路服务端**不等体读完就回了**，
        //    客户端这边可能吃 EPIPE —— 那正是预期，不是失败。
        let _ = s.write_all(req.as_bytes());
        let _ = s.flush();

        // 读头：一个字节一个字节读到 \r\n\r\n
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        loop {
            match s.read(&mut b) {
                Ok(0) => break,
                Ok(_) => {
                    head.push(b[0]);
                    if head.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let head_s = String::from_utf8_lossy(&head).to_string();
        let code = head_s
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        let clen: usize = head_s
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
        let mut body_bytes = vec![0u8; clen];
        if clen > 0 {
            let _ = s.read_exact(&mut body_bytes);
        }
        (code, String::from_utf8_lossy(&body_bytes).to_string())
    }

    fn deliverer_of(received: Arc<Mutex<Vec<Inbound>>>) -> Deliverer {
        Arc::new(move |m: &Inbound| {
            received.lock().unwrap().push(m.clone());
            Ok(m.to
                .iter()
                .map(|to| RecResult::Delivered {
                    message_id: format!("m_{}", to.split('@').next().unwrap_or("x")),
                    inserted: true,
                })
                .collect())
        })
    }

    /// 测试起的 listener 一律**不落盘**（`spool_root = None`）—— 别往（隔离的）数据根写。
    /// 落盘那一条单独用 [`start_with_spool`] 验。
    fn start(cfg: &WebhookConfig, d: Deliverer) -> std::io::Result<WebhookServer> {
        WebhookServer::start_with_spool(cfg, d, None)
    }

    #[test]
    fn token_chars_are_accepted_with_and_without_bearer_prefix() {
        assert!(token_ok("abc", Some("abc")));
        assert!(token_ok("abc", Some("Bearer abc")));
        assert!(token_ok("abc", Some("bearer abc")));
        assert!(!token_ok("abc", Some("Bearer  abc2")));
        assert!(!token_ok("", Some("")));
        assert!(!token_ok("abc", None));
        assert!(!token_ok("abc", Some("")));
    }

    #[test]
    fn valid_post_is_delivered() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let srv = start(&cfg(), deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();

        let body = serde_json::json!({
            "to": ["zg@legion.local"],
            "subject": "门禁红了",
            "body": "失败 3 条"
        })
        .to_string();
        let (code, resp) = http(
            port,
            "POST",
            PATH,
            &[
                ("Authorization", &format!("Bearer {TOKEN}")),
                ("Content-Type", "application/json"),
            ],
            &body,
        );
        assert_eq!(code, 200, "{resp}");
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["delivered"][0]["to"], "zg@legion.local");
        assert_eq!(v["delivered"][0]["messageId"], "m_zg");

        let rec = got.lock().unwrap();
        assert_eq!(rec.len(), 1);
        assert_eq!(rec[0].subject, "门禁红了");
        srv.stop();
    }

    #[test]
    fn wrong_token_is_401_and_deliverer_is_not_called() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let srv = start(&cfg(), deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();
        let body = serde_json::json!({"to": "zg", "subject": "s", "body": "b"}).to_string();
        let (code, _) = http(
            port,
            "POST",
            PATH,
            &[("Authorization", "Bearer nope")],
            &body,
        );
        assert_eq!(code, 401);
        assert!(got.lock().unwrap().is_empty());
        srv.stop();
    }

    #[test]
    fn other_paths_are_404_and_get_is_405() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let srv = start(&cfg(), deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();

        let (c1, _) = http(
            port,
            "POST",
            "/api/other",
            &[("Authorization", TOKEN)],
            "{}",
        );
        assert_eq!(c1, 404);
        let (c2, _) = http(port, "GET", PATH, &[("Authorization", TOKEN)], "");
        assert_eq!(c2, 405);
        srv.stop();
    }

    #[test]
    fn muted_recipient_is_skipped_and_reported() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let mut c = cfg();
        c.muted = vec!["ade".into()];
        let srv = start(&c, deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();

        let body =
            serde_json::json!({"to": ["zg", "ade"], "subject": "s", "body": "b"}).to_string();
        let (code, resp) = http(port, "POST", PATH, &[("Authorization", TOKEN)], &body);
        assert_eq!(code, 200, "{resp}");
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["delivered"].as_array().unwrap().len(), 1);
        assert_eq!(v["skipped"][0]["to"], "ade@legion.local");
        assert_eq!(v["skipped"][0]["reason"], "muted");
        // Deliverer 只看到过滤后的那个
        assert_eq!(got.lock().unwrap()[0].to, vec!["zg@legion.local"]);
        srv.stop();
    }

    #[test]
    fn all_muted_still_returns_200_without_calling_deliverer() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let mut c = cfg();
        c.muted = vec!["zg".into()];
        let srv = start(&c, deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();
        let body = serde_json::json!({"to": "zg", "subject": "s", "body": "b"}).to_string();
        let (code, resp) = http(port, "POST", PATH, &[("Authorization", TOKEN)], &body);
        assert_eq!(code, 200);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(v["delivered"].as_array().unwrap().is_empty());
        assert_eq!(v["skipped"][0]["reason"], "muted");
        assert!(got.lock().unwrap().is_empty(), "全被静音就不该落信");
        srv.stop();
    }

    #[test]
    fn self_trigger_is_skipped() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let srv = start(&cfg(), deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();
        let body = serde_json::json!({
            "to": ["zg", "achen"],
            "subject": "s",
            "body": "b",
            "sender": "achen"
        })
        .to_string();
        let (code, resp) = http(port, "POST", PATH, &[("Authorization", TOKEN)], &body);
        assert_eq!(code, 200);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["delivered"].as_array().unwrap().len(), 1);
        assert_eq!(v["skipped"][0]["to"], "achen@legion.local");
        assert_eq!(v["skipped"][0]["reason"], "self-trigger");
        srv.stop();
    }

    #[test]
    fn payload_is_routed_to_the_assignee_without_any_to() {
        // 2026-12-21 煊定：一个全局 webhook 当入口，路由在 legion 里做 ——
        // URL 上不写 `?to=` 也能按 payload 的 assignee 投到人。
        let got = Arc::new(Mutex::new(Vec::new()));
        let srv = WebhookServer::start(&cfg(), deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();
        let body = serde_json::json!({
            "action": "created",
            "issue": {"number": 1703, "title": "t", "assignee": {"login": "zg"}, "user": {"login": "dengxuan"}},
            "comment": {"body": "hi", "user": {"login": "dengxuan"}},
            "repository": {"full_name": "r/x"},
            "sender": {"login": "dengxuan"}
        })
        .to_string();
        let (code, resp) = http(
            port,
            "POST",
            PATH,
            &[("Authorization", TOKEN), ("X-Gitea-Event", "issue_comment")],
            &body,
        );
        assert_eq!(code, 200, "{resp}");
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["delivered"][0]["to"], "zg@legion.local");
        assert_eq!(got.lock().unwrap()[0].to, vec!["zg@legion.local"]);
        srv.stop();
    }

    #[test]
    fn payload_without_recipient_is_200_no_recipient() {
        // 路由不出来也不能回 400 —— Gitea 会把它记成投递失败、重试。
        let got = Arc::new(Mutex::new(Vec::new()));
        let srv = WebhookServer::start(&cfg(), deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();
        let body = serde_json::json!({
            "action": "opened",
            "issue": {"number": 1, "title": "t"},
            "repository": {"full_name": "r/x"}
        })
        .to_string();
        let (code, resp) = http(
            port,
            "POST",
            PATH,
            &[("Authorization", TOKEN), ("X-Gitea-Event", "issues")],
            &body,
        );
        assert_eq!(code, 200, "{resp}");
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(v["delivered"].as_array().unwrap().is_empty());
        assert_eq!(v["skipped"][0]["reason"], "no-recipient");
        assert!(got.lock().unwrap().is_empty());
        srv.stop();
    }

    #[test]
    fn ci_in_progress_is_skipped_and_completed_is_delivered() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let srv = WebhookServer::start(&cfg(), deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();
        // 还在跑：整封不投
        let running = serde_json::json!({
            "action": "requested",
            "workflow": {"name": "ci"},
            "workflow_run": {"run_number": 1, "display_title": "x", "status": "queued", "actor": {"login": "zg"}},
            "repository": {"full_name": "r/x"},
            "sender": {"login": "zg"}
        })
        .to_string();
        let (code, resp) = http(
            port,
            "POST",
            PATH,
            &[("Authorization", TOKEN), ("X-Gitea-Event", "workflow_run")],
            &running,
        );
        assert_eq!(code, 200, "{resp}");
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["skipped"][0]["reason"], "ci-not-completed");
        assert!(got.lock().unwrap().is_empty(), "没跑完的不该投");

        // 跑完了（失败也算）：投给 actor
        let done = serde_json::json!({
            "action": "completed",
            "workflow": {"name": "ci"},
            "workflow_run": {"run_number": 1, "display_title": "x", "status": "completed", "conclusion": "failure", "actor": {"login": "zg"}},
            "repository": {"full_name": "r/x"},
            "sender": {"login": "zg"}
        })
        .to_string();
        let (code, resp) = http(
            port,
            "POST",
            PATH,
            &[("Authorization", TOKEN), ("X-Gitea-Event", "workflow_run")],
            &done,
        );
        assert_eq!(code, 200, "{resp}");
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["delivered"][0]["to"], "zg@legion.local");
        srv.stop();
    }

    #[test]
    fn bad_json_is_400() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let srv = start(&cfg(), deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();
        let (code, resp) = http(port, "POST", PATH, &[("Authorization", TOKEN)], "{not json");
        assert_eq!(code, 400, "{resp}");
        srv.stop();
    }

    #[test]
    fn oversized_body_is_413() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let srv = start(&cfg(), deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();
        let big = "x".repeat(MAX_BODY_BYTES + 10);
        let body = serde_json::json!({"to": "zg", "subject": "s", "body": big}).to_string();
        let (code, _) = http(port, "POST", PATH, &[("Authorization", TOKEN)], &body);
        assert_eq!(code, 413);
        assert!(got.lock().unwrap().is_empty());
        srv.stop();
    }

    #[test]
    fn deliverer_error_is_500() {
        let d: Deliverer = Arc::new(|_| Err("库挂了".to_string()));
        let srv = start(&cfg(), d).unwrap();
        let port = srv.addr().port();
        let body = serde_json::json!({"to": "zg", "subject": "s", "body": "b"}).to_string();
        let (code, resp) = http(port, "POST", PATH, &[("Authorization", TOKEN)], &body);
        assert_eq!(code, 500, "{resp}");
        srv.stop();
    }

    #[test]
    fn stopping_releases_the_port() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let srv = start(&cfg(), deliverer_of(got)).unwrap();
        let port = srv.addr().port();
        srv.stop();
        // 端口能立刻重绑 ⇒ stop 真的等到了线程退出
        let again = start(&WebhookConfig { port, ..cfg() }, Arc::new(|_| Ok(vec![])));
        assert!(again.is_ok(), "stop 之后同一个端口应该能立刻重绑");
        again.unwrap().stop();
    }

    /// 同一个端口上 `start → stop → start` 转 10 圈（`stopping_releases_the_port`
    /// 只转一圈，竞态不一定命中）。
    #[test]
    fn stop_then_start_same_port_in_a_loop() {
        let first = start(&cfg(), Arc::new(|_| Ok(vec![]))).unwrap();
        let port = first.addr().port();
        first.stop();
        for i in 0..10 {
            let srv = start(&WebhookConfig { port, ..cfg() }, Arc::new(|_| Ok(vec![])))
                .unwrap_or_else(|e| panic!("第 {i} 圈：stop 之后同一个端口 {port} 重绑不上：{e}"));
            assert_eq!(srv.addr().port(), port);
            srv.stop();
        }
    }

    /// 正向对照（会红的那种）：端口还被占着 ⇒ 探针必须一直 `false`。
    ///
    /// 这条不红，下面那条「等到了」就是假的 —— 探针要是对占着的端口也说空，
    /// `wait_port_free` 永远立刻回 `true`，`stop()` 就等于没等。
    #[test]
    fn port_probe_says_busy_while_a_listener_holds_the_port() {
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = held.local_addr().unwrap();
        let t0 = Instant::now();
        assert!(
            !wait_port_free(addr, Duration::from_millis(120)),
            "端口还被占着（{addr}），探针不该说空"
        );
        assert!(
            t0.elapsed() >= Duration::from_millis(120),
            "该等满 deadline 才放弃，实际只等了 {:?}",
            t0.elapsed()
        );
        drop(held);
    }

    /// 真等到：别的线程占 150ms 才放 ⇒ 探针得等到「放了」之后才回 `true`。
    #[test]
    fn port_probe_waits_until_the_listener_is_really_gone() {
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = held.local_addr().unwrap();
        let hold = Duration::from_millis(150);
        let holder = std::thread::spawn(move || {
            std::thread::sleep(hold);
            drop(held); // 放掉端口
        });
        let t0 = Instant::now();
        assert!(
            wait_port_free(addr, Duration::from_secs(2)),
            "端口放掉之后探针该说空"
        );
        let waited = t0.elapsed();
        assert!(
            waited >= hold,
            "提前说空了：只等了 {waited:?}，而对面 {hold:?} 才放"
        );
        holder.join().unwrap();
    }

    #[test]
    fn rate_limit_returns_429_after_the_window_quota() {
        // 不走真 HTTP（要打 60 次）—— 直接测 Limiter
        let l = Limiter::new();
        let ip: IpAddr = "10.0.0.9".parse().unwrap();
        for _ in 0..RATE_MAX {
            assert!(l.allow(ip));
        }
        assert!(!l.allow(ip), "第 61 次该被限流");
        // 别的 IP 不受影响
        assert!(l.allow("10.0.0.10".parse().unwrap()));
    }

    // ─────────── 原文落盘 + 通知里那一行 `原文: <path>` ───────────

    /// 一次请求一个临时目录（不碰数据根）。
    fn spool_tmp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "legion-webhook-srv-spool-{}-{tag}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        p
    }

    /// ⭐ 原文落到指定目录，通知正文末尾多一行 `原文: <path>`；文件里是**原样字节**。
    #[test]
    fn payload_is_spooled_and_its_path_is_in_the_body() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let dir = spool_tmp("yes");
        let srv =
            WebhookServer::start_with_spool(&cfg(), deliverer_of(got.clone()), Some(dir.clone()))
                .unwrap();
        let port = srv.addr().port();

        let body = serde_json::json!({
            "to": "zg",
            "subject": "s",
            "body": "b",
            "padding": "x".repeat(2000)
        })
        .to_string();
        let (code, resp) = http(port, "POST", PATH, &[("Authorization", TOKEN)], &body);
        assert_eq!(code, 200, "{resp}");

        let rec = got.lock().unwrap();
        let last = rec[0].body.lines().last().unwrap_or("");
        let path = last
            .strip_prefix("原文: ")
            .unwrap_or_else(|| panic!("正文最后一行得是 `原文: <path>`，实际：{last:?}"));
        let path = PathBuf::from(path);
        assert!(path.starts_with(&dir), "{}", path.display());
        assert_eq!(
            std::fs::read(&path).unwrap(),
            body.as_bytes(),
            "落盘的是原样的请求体"
        );
        drop(rec);
        srv.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `spool_root = None` ⇒ 不写文件，正文里也没有 `原文:` 那一行。
    #[test]
    fn without_a_spool_root_there_is_no_path_line() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let srv = start(&cfg(), deliverer_of(got.clone())).unwrap();
        let port = srv.addr().port();
        let body = serde_json::json!({"to": "zg", "subject": "s", "body": "b"}).to_string();
        let (code, _) = http(port, "POST", PATH, &[("Authorization", TOKEN)], &body);
        assert_eq!(code, 200);

        let rec = got.lock().unwrap();
        assert!(!rec[0].body.contains("原文: "), "{}", rec[0].body);
        drop(rec);
        srv.stop();
    }

    /// 收件人全被拦（静音 / 自激）时原文**也落** —— 它不靠投递成功才有。
    #[test]
    fn payload_is_spooled_even_when_every_recipient_is_skipped() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let dir = spool_tmp("muted");
        let mut c = cfg();
        c.muted = vec!["zg".into()];
        let srv = WebhookServer::start_with_spool(&c, deliverer_of(got.clone()), Some(dir.clone()))
            .unwrap();
        let port = srv.addr().port();
        let body = serde_json::json!({"to": "zg", "subject": "s", "body": "b"}).to_string();
        let (code, _) = http(port, "POST", PATH, &[("Authorization", TOKEN)], &body);
        assert_eq!(code, 200);
        assert!(got.lock().unwrap().is_empty(), "静音了就不该落信");

        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let e = e.unwrap();
            assert_eq!(std::fs::read(e.path()).unwrap(), body.as_bytes());
            n += 1;
        }
        assert_eq!(n, 1, "被跳过也留一份原文");
        srv.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 解析失败（400）不落盘 —— 垃圾请求不该往盘上写东西。
    #[test]
    fn a_bad_request_is_not_spooled() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let dir = spool_tmp("bad");
        let srv =
            WebhookServer::start_with_spool(&cfg(), deliverer_of(got.clone()), Some(dir.clone()))
                .unwrap();
        let port = srv.addr().port();
        let (code, _) = http(port, "POST", PATH, &[("Authorization", TOKEN)], "{not json");
        assert_eq!(code, 400);
        assert!(!dir.exists(), "400 不该建落盘目录：{}", dir.display());
        srv.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 正文为空时，路径行前面不留空行（`append_line`）。
    #[test]
    fn append_line_does_not_leave_a_blank_line() {
        let mut b = String::new();
        append_line(&mut b, "原文: x");
        assert_eq!(b, "原文: x");

        let mut b = String::from("第一行");
        append_line(&mut b, "原文: x");
        assert_eq!(
            b,
            "第一行
原文: x"
        );
    }
}
