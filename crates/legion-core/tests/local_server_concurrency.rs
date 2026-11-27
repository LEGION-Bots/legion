//! ⭐ #992：`local_server` 的**请求并发**。
//!
//! ## 改动前是什么样
//!
//! 主循环里 `router::handle(req, &ctx)` 是**原地同步调用** ——
//! 一条上游慢 1s，后面所有请求（连 viewer 的静态资源都算）排队等它。
//! 这是对话和提炼的**每一跳**都过的那条路。
//!
//! ## 判据怎么选（抄 #992 的，但装置是我自己的）
//!
//! 让假上游每条固定延迟 `UPSTREAM_DELAY`，然后同时发 N 条：
//!
//! | 实现 | 总墙钟 |
//! |---|---|
//! | 串行 | ≈ N × 延迟 |
//! | 并行（快峰） | ≈ 延迟 |
//! | 并行（慢峰） | ≈ ⌈N/4⌉ × 延迟 |
//!
//! ⇒ 用「中点」判，跟机器快慢无关（只跟上游延迟有关）。
//!
//! ## ⚠️ 并行墙钟是**离散双峰**，不是一个值
//!
//! 同一台**空闲**机器、同一份代码，每次跑落进两个峰之一，中间没有采样
//! （2026-11-27 实测，`cargo test` 每次一个新进程）：
//!
//! ```text
//! N=5 连跑 12 次
//!   快峰 511.175 / 510.182 / 505.962 / 509.514 / 509.016 ms                     ← 5 次，≈1 份
//!   慢峰 1.012738 / 1.013446 / 1.013596 / 1.012842 / 1.015782 / 1.015049 / 1.015930 s ← 7 次，≈2 份
//!   同期 single（正对照）12 次全在 508.04~509.46 ms                              ← ±0.15%，装置本身很稳
//!
//! N=20 连跑 9 次
//!   2.530933 / 2.532734 / 2.533205 / 2.534013 / 2.535711 / 2.536706 / 2.538103 / 2.539289 / 2.539530 s ← 9/9 慢峰
//!   alex 同一份代码另跑 9 次：3 次 1.0159 s 上下（快峰）、6 次 2.53 s 上下（慢峰）
//!   同一台机器随后 2 分钟内又各采到一次：1.0209 s（快峰）、2.5489 s（慢峰）
//!
//!   ⇒ 本机共 11 次：**10 慢 / 1 快**；合并 alex 那 9 次共 **20 次：慢 16 / 快 4**。
//! ```
//!
//! 折合批数（÷500ms）：N=5 慢峰 2 批；N=20 快峰 2 批 / 慢峰 5 批。
//!
//! ⚠️ 两个峰的「有效并发 c」可信度**不一样**，别都当量出来的：
//!
//! - **慢峰 c = 4 是夹死的**：N=5 慢峰 2 批 ⇒ c < 5；N=20 慢峰 5 批 ⇒ 3 < c ≤ 4 ⇒ **c = 4**。
//! - **快峰只夹到 c ∈ [10, 20)**：快峰采样只有 N=20 那一次（2 批），
//!   而 N=8 快峰 1 批只能给到 c ≥ 8。所以 c = 11 / 13 / 17 同样能产生这批采样。
//!
//! 文件里 `⌈N/16⌉` 的 **16 是 `MAX_IN_FLIGHT` 的设计值，不是一个被量出来的数** ——
//! 拿它当「已知有效并发」会把没验的东西当成验过的。（`local_server/mod.rs` 的 `Gate` 确实是 16，
//! 那是**设计意图**；实测能不能跑满 16 是另一件事，本文件没证。）
//!
//! 两个模型各自对上的部分（每个采样归到它所在的那个峰，不混算）：
//!
//! | N | 实测 | 峰 | 对上它的模型 |
//! |---|---|---|---|
//! | 4 | 513ms | 两模型同值 | 1 批，无分辨力 |
//! | 8 | 511ms | 快 | `⌈N/c⌉` c≥8 ⇒ 1 批 ✓ |
//! | 12 | 1.527s | 慢 | `⌈12/4⌉` = 3 批 ✓ |
//! | 16 | 2.024s | 慢 | `⌈16/4⌉` = 4 批 ✓ |
//! | 20 | 2.531s | 慢 | `⌈20/4⌉` = 5 批 ✓ |
//! | 20 | 1.021s | 快 | `⌈N/c⌉` c∈[10,20) ⇒ 2 批 ✓ |
//!
//! `single` 稳而 `elapsed` 跳 ⇒ 慢的不是机器，是有效并发自己。
//!
//! **机制没查出来，不猜**。已排除：`Gate` 的 `MAX_IN_FLIGHT = 16`、`tiny_http` 的
//! `pop_timeout`（FIFO + condvar，无节流）、`llm_router` 里每请求新建的 `ureq::Agent`、
//! `local_server/` 与 `llm_router.rs` 里任何 `Semaphore::new` / `buffered(` / `capacity(`
//! 的 4。那个「4」从哪来，得 instrument（spawn 计数 + 上游 accept 时序）才知道。
//!
//! ⚠️ 后果：**余量按慢峰算**。
//! N=5 判据 1500ms / 慢峰 1.013s ≈ **1.48 倍**；
//! N=20 判据 5s / 慢峰 2.53s ≈ **1.97 倍** ——
//! 都不是「串行预测的一半」那句暗示的 5 倍。而慢峰的踩中频率**不低**：
//! N=20 是 **16/20（80%）**，N=5 是 **7/12（≈58%）** —— 都在**空闲**机器上。
//! 频率只在这两台 mac 采过，**CI 的 Windows host runner 上没采**，别外推。
//!
//! ⚠️ **正对照必不可少**：先证「单条请求真的花了 ≈ 延迟」。
//! 否则「N 条只用 1 份延迟」也可能是上游根本没慢 —— 那判据没有分辨力。
//!
//! ## ⚠️ 装置本身必须支持并发
//!
//! 假上游如果 `for stream in listener.incoming()` 里同步处理，
//! **上游自己就是串行的** ⇒ router 再怎么并发，墙钟照样线性。
//! 那就是拿一把卡住的尺子量长度，只会以为东西短。
//! 所以这里每个连接起一条线程（`tiny_http` 的真实行为也是这样：#992 正文那句
//! 「tiny_http 是每请求一线程」写错了，但它**确实**有内部 accept 线程 +
//! 连接级 TaskPool，见 `tiny_http::lib` 的 `TaskPool`）。

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use legion_core::local_server::llm_router::{LlmUpstream, DEFAULT_PROVIDER_ID};
use legion_core::local_server::model_routes::ModelPreset;
use legion_core::local_server::{AssetSource, Server, ServerOptions};

const INBOUND_TOKEN: &str = "local-virtual-token-abc";
/// 占位符引用 —— 这个 key 只在本文件的假上游眼里，永远不出本机。
const UPSTREAM_KEY: &str = "fake-upstream-key-not-a-real-secret";
const DEFAULT_MODEL: &str = "deepseek-flash";
const REQ_BODY: &str = r#"{"model":"deepseek-flash","messages":[]}"#;

/// 假上游每条请求的固定延迟。
///
/// ⚠️ 500ms 是**故意**选的：够长，能压过调度抖动；又不够长，
/// 5 条串行 2.5s 不会让测试慢到让人想删掉它。
const UPSTREAM_DELAY: Duration = Duration::from_millis(500);

/// 串行（≈2500ms）与并行**快峰**（≈500ms）的中点。
///
/// ⚠️ 对并行**慢峰**（≈1013ms，见文件头）只有 ≈1.48 倍余量 —— 这才是它真正的窄处。
const SERIAL_PARALLEL_MIDPOINT: Duration = Duration::from_millis(1500);

// ─────────────────────── 假上游（**并发**的） ───────────────────────

/// 起一个「每条请求慢 `delay`」的假上游，返回 `(端口, 收到的请求数)`。
///
/// 响应是一个形状合法的 chat.completions 信封，够 router 原样转发。
fn slow_upstream(delay: Duration) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("假上游绑端口失败");
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits2 = Arc::clone(&hits);

    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { break };
            // ⚠️ 每连接一条线程 —— 装置自己必须能并发，理由见文件头。
            let hits = Arc::clone(&hits2);
            std::thread::spawn(move || {
                if !read_one_request(&mut s) {
                    return;
                }
                hits.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(delay);
                plain_response(&mut s, BODY_OK);
            });
        }
    });

    (port, hits)
}

const BODY_OK: &str = r#"{"choices":[{"message":{"role":"assistant","content":"ok"}}]}"#;

fn plain_response(s: &mut TcpStream, body: &str) {
    let _ = s.write_all(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    );
    let _ = s.flush();
    // ✅ 让客户端看到 EOF，它才认为响应结束
    let _ = s.shutdown(Shutdown::Both);
}

/// 把整条 HTTP 请求读完（头 + 按 `Content-Length` 读 body）。
///
/// ⚠️ 不读完 body 就回响应，客户端（`tiny_http`）那边可能还没发完 ——
/// 在 TCP 上就是「响应和请求交叉」，那测的就不是我们要测的东西了。
fn read_one_request(s: &mut TcpStream) -> bool {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        match s.read(&mut tmp) {
            Ok(0) | Err(_) => return false,
            Ok(k) => {
                buf.extend_from_slice(&tmp[..k]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                    let len = content_length(&head);
                    let body_start = pos + 4;
                    while buf.len() < body_start + len {
                        match s.read(&mut tmp) {
                            Ok(0) | Err(_) => break,
                            Ok(k) => buf.extend_from_slice(&tmp[..k]),
                        }
                    }
                    return true;
                }
            }
        }
    }
}

fn content_length(head: &str) -> usize {
    for line in head.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("content-length:") {
            let _ = rest;
            if let Some(n) = line.split(':').nth(1).and_then(|v| v.trim().parse().ok()) {
                return n;
            }
        }
    }
    0
}

// ─────────────────────── 我们这边的 server ───────────────────────

fn router_server(upstream_port: u16) -> Server {
    let srv = Server::start(ServerOptions {
        // viewer 那半用不上，给个什么都不返回的 resolver
        assets: AssetSource::Embedded(Arc::new(|_: &str| None)),
        llm: Some(Arc::new(LlmUpstream::new(
            DEFAULT_PROVIDER_ID,
            format!("http://127.0.0.1:{upstream_port}/v1"),
            UPSTREAM_KEY,
            INBOUND_TOKEN,
        ))),
    })
    .expect("起 router server 失败");

    // identity route：逻辑名 == 真模型名 ⇒ 短路 ⇒ body 原样转发
    srv.routes().expect("有表").set(
        DEFAULT_MODEL,
        ModelPreset {
            provider_id: DEFAULT_PROVIDER_ID.into(),
            model: DEFAULT_MODEL.into(),
            effort: None,
        },
    );
    srv
}

/// 发一条 `/v1/chat/completions`，返回状态码（连不上记 0）。
fn one_request(port: u16) -> u16 {
    ureq::post(&format!("http://127.0.0.1:{port}/v1/chat/completions"))
        .header("Content-Type", "application/json")
        .header("Authorization", &format!("Bearer {INBOUND_TOKEN}"))
        .send(REQ_BODY)
        .map(|r| r.status().as_u16())
        .unwrap_or(0)
}

/// 同时发 `n` 条，返回 `(总墙钟, 各条状态码)`。
///
/// ⚠️ 用 `Barrier` 保证**真的同时放行**（`n + 1`：主线程也参与，
/// 它从 `wait()` 返回的瞬间就是起跑线）。不起跑线的话，
/// 线程起得慢一点就可能被误判成串行。
fn run_concurrent(port: u16, n: usize) -> (Duration, Vec<u16>) {
    let barrier = Arc::new(Barrier::new(n + 1));
    let mut handles = Vec::with_capacity(n);

    for _ in 0..n {
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            one_request(port)
        }));
    }

    barrier.wait();
    let t0 = Instant::now();
    let codes: Vec<u16> = handles
        .into_iter()
        .map(|h| h.join().expect("客户端线程 panic"))
        .collect();
    (t0.elapsed(), codes)
}

// ─────────────────────── 测 ───────────────────────

/// ⭐ 核心判据：N 条并发请求不能被串行排队。
#[test]
fn concurrent_requests_do_not_serialize() {
    const N: usize = 5;

    let (up_port, hits) = slow_upstream(UPSTREAM_DELAY);
    let srv = router_server(up_port);

    // ── 正对照：先证「上游真的在慢」 ──
    // 没有这一条，下面的「5 条只用 1 份延迟」也可能是因为上游根本没慢，
    // 那样这条测试对「串行/并行」零分辨力。
    let t = Instant::now();
    let code = one_request(srv.port);
    let single = t.elapsed();
    assert_eq!(code, 200, "单条请求就没成功，后面不用测了");
    assert!(
        single >= UPSTREAM_DELAY.mul_f64(0.8),
        "⚠️ 正对照失败：单条请求只用了 {single:?}，上游那 {}ms 延迟没生效 —— \
         这条判据此时没有分辨力，先修装置。",
        UPSTREAM_DELAY.as_millis()
    );

    // ── 判据 ──
    let (elapsed, codes) = run_concurrent(srv.port, N);
    assert!(
        codes.iter().all(|c| *c == 200),
        "有请求失败：{codes:?}（全 200 才说明 N 条都走通了）"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        N + 1,
        "上游收到的条数不对 —— 说明有请求没到上游"
    );
    // 慢峰 = ⌈N/4⌉ 份延迟（实测有效并发会跳到 4，见文件头）。N=5 ⇒ 2 份。
    let slow_peak = UPSTREAM_DELAY * N.div_ceil(4) as u32;

    // 实测数字无论红绿都打出来 —— 红了没有数字等于没用
    println!(
        "\n[N={N}] 单条 {single:?} ｜ {N} 条并发 {elapsed:?} ｜ \
         串行预测 {:?} ｜ 并行快峰 {single:?} / 慢峰 ≈{slow_peak:?} ｜ 中点 {:?}",
        UPSTREAM_DELAY * N as u32,
        SERIAL_PARALLEL_MIDPOINT
    );

    assert!(
        elapsed < SERIAL_PARALLEL_MIDPOINT,
        "⚠️ {N} 条并发用了 {elapsed:?}（单条 {single:?}）。\n\
         串行预测 ≈ {:?}；并行正常的两个峰是 ≈{single:?}（有效并发 ≥5）和 ≈{slow_peak:?}（有效并发 4）；中点 {:?}。\n\
         ⇒ 超中点说明 router::handle 又被串行排队了（#992）。",
        UPSTREAM_DELAY * N as u32,
        SERIAL_PARALLEL_MIDPOINT
    );

    srv.stop();
}

/// 请求数**超过**在飞上限时：一条都不能丢（超限该排队，不是拒绝）。
///
/// ⚠️ 判据不用精确时间 —— 那是实现细节。用两件事：
/// ① 全部拿到 200（不丢、不拒）；② 总墙钟**远小于串行**。
///
/// 20 条 / 上限 16（`MAX_IN_FLIGHT` 的设计值，实测快峰只夹到 c∈[10,20)，见文件头）/ 每条 500ms：
/// - 串行 = 10s
/// - 快峰 = 2 批 ≈1s　—— 实测 1.0159 s / 1.0209 s
/// - 慢峰 = 5 批 ≈2.5s　—— 实测 2.5309~2.5489 s（本机 11 次里 10 次；合并 alex 那 9 次 ⇒ 20 次里 16 次）
///
/// 判据取 5s（串行的一半）—— 窄到串行必被抓到，但**对慢峰只有 ≈1.97 倍余量**，
/// 不是「两批 ≈1s」那句暗示的 5 倍。慢峰不是小概率事件：20 次里 16 次（见文件头）。
#[test]
fn more_requests_than_the_cap_all_complete() {
    const N: usize = 20;

    let (up_port, hits) = slow_upstream(UPSTREAM_DELAY);
    let srv = router_server(up_port);

    let (elapsed, codes) = run_concurrent(srv.port, N);

    assert!(
        codes.iter().all(|c| *c == 200),
        "超上限时有请求被丢了/拒了：{codes:?}。\
         超限应该**排队**（等于改动前的行为），不该回错误。"
    );
    assert_eq!(hits.load(Ordering::SeqCst), N, "上游收到的条数不对");
    println!(
        "\n[N={N}] 超上限（上限 16）｜ {N} 条并发 {elapsed:?} ｜ \
         串行预测 10s ｜ 快峰 ≈1s / 慢峰 ≈2.5s ｜ 判据 5s（对慢峰 ≈1.97 倍余量）"
    );

    assert!(
        elapsed < Duration::from_secs(5),
        "⚠️ {N} 条并发用了 {elapsed:?}，串行预测 10s、判据 5s。\n\
         正常的两个峰是 ≈1s（2 批）和 ≈2.5s（5 批，有效并发 4）。\n\
         ⇒ 明显超出 2.5s 才说明超上限那条路变成了串行或卡死；\
         落在 2.5s 附近只是踩了慢峰，别当回归。"
    );

    srv.stop();
}

/// ⭐ 流式并发**不会串台**（#992 正文的第 ③ 条）。
///
/// 两路 SSE 同时跑。上游按连接分给不同的「字」，每路吐 4 块。
/// 判据：各自拼出来的全部内容里**只能有自己的字**。
///
/// ⚠️ 这条防的是「并发之后共用了一个 sink」那类 bug ——
/// 现在结构上不可能（sink 来自各自的 `Request`），但它是**回归保护**：
/// 谁将来为了省事在 `llm_router` 里塞个共享缓冲，这里会红。
#[test]
fn two_streams_do_not_cross() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("假上游绑端口失败");
    let up_port = listener.local_addr().unwrap().port();
    let seq = Arc::new(AtomicUsize::new(0));
    let seq2 = Arc::clone(&seq);

    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { break };
            let letter = if seq2.fetch_add(1, Ordering::SeqCst) == 0 {
                'A'
            } else {
                'Z'
            };
            std::thread::spawn(move || {
                if !read_one_request(&mut s) {
                    return;
                }
                let _ = s.write_all(
                    b"HTTP/1.1 200 OK\r\n\
                      Content-Type: text/event-stream\r\n\
                      Transfer-Encoding: chunked\r\n\
                      Connection: close\r\n\r\n",
                );
                for _ in 0..4 {
                    // ⚠️ 长度用代码算 —— 手写十六进制算错了客户端不报错，会永远等下去
                    let payload = format!("data: {letter}\n\n");
                    let _ = s.write_all(format!("{:x}\r\n{payload}\r\n", payload.len()).as_bytes());
                    let _ = s.flush();
                    std::thread::sleep(Duration::from_millis(60));
                }
                let _ = s.write_all(b"0\r\n\r\n");
                let _ = s.flush();
                let _ = s.shutdown(Shutdown::Both);
            });
        }
    });

    let srv = router_server(up_port);

    let barrier = Arc::new(Barrier::new(3));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let barrier = Arc::clone(&barrier);
        let port = srv.port;
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            let mut res = ureq::post(&format!("http://127.0.0.1:{port}/v1/chat/completions"))
                .header("Content-Type", "application/json")
                .header("Authorization", &format!("Bearer {INBOUND_TOKEN}"))
                .send(REQ_BODY)
                .expect("流式请求失败");
            let mut body = String::new();
            res.body_mut()
                .as_reader()
                .read_to_string(&mut body)
                .expect("读流失败");
            body
        }));
    }
    barrier.wait();

    let bodies: Vec<String> = handles
        .into_iter()
        .map(|h| h.join().expect("客户端线程 panic"))
        .collect();

    for (i, body) in bodies.iter().enumerate() {
        let has_a = body.contains("data: A");
        let has_z = body.contains("data: Z");
        assert!(
            has_a ^ has_z,
            "⚠️ 第 {i} 路流里出现了两路的内容（A={has_a} Z={has_z}）—— 并发下串台了。\n\
             实际内容：{body:?}"
        );
        let letter = if has_a { 'A' } else { 'Z' };
        let n = body.matches(&format!("data: {letter}")).count();
        assert_eq!(
            n, 4,
            "第 {i} 路流应该收到 4 块 {letter}，实际 {n} 块：{body:?}"
        );
    }

    // 两路拿到的必须是**不同**的字（否则上面每条都能过，但其实是同一路被读了两次）
    assert_ne!(
        bodies[0], bodies[1],
        "两路流拿到完全相同的内容 —— 说明它们读的是同一个上游连接"
    );

    srv.stop();
}

/// `stop()` 的语义（#992 正文第 ① 条）：**在飞的请求不截断，之后不再接新的**。
///
/// ## 为什么这条和「并发」有关
///
/// 改成每请求一线程之后，「谁负责收尾」变模糊了：以前请求就在 accept 线程上，
/// stop 之后必然跟着那轮循环结束；现在请求在**别人**的线程上跑。
///
/// ## 判据为什么不用「线程数」
///
/// 「stop 之后没有存活的请求线程」最直接，但**没有跨平台手段数线程**
/// （Linux 能读 `/proc/self/task`，macOS 不能）。所以拆成两条可观测的事实：
///
/// 1. 在飞的请求**正常拿到 200** —— 不截断（跟改动前的行为一致）；
/// 2. stop 之后端口不再接新请求 —— 说明 accept 循环真的退出了。
///
/// ⚠️ 第 2 条是**外部观测**：`recv_timeout(200ms)` ⇒ 退出最多 200ms 后
/// listener 随闭包 drop 掉。这里等 600ms 再试，留 3 倍余量。
///
/// ## ⚠️ 为什么**不能**用 `sleep` 猜「请求已经在飞」（#1016，2026-11-27）
///
/// 这条原来写的是 `spawn(请求)` → `sleep(200ms)` → `stop()`，即**假设** 200ms 后
/// 请求已经送达。它在 CI 上假红过：`left: 0`，于是一口咬定「stop() 截断了
/// 在飞的请求」—— 而 `0` 根本不是 HTTP 状态码，是 `one_request` 里
/// `.unwrap_or(0)` 兜住的 `ureq` 发送错误，也就是**请求还没送到**。
///
/// 机制：`Server::stop()` 只写一个 `AtomicBool`，accept 循环用
/// `recv_timeout(200ms)` 轮询它（`local_server/mod.rs`）⇒ flag 生效最多晚 200ms。
/// 「线程起来 → TCP connect → 被 accept → 转发到上游」在满载机器上花掉 200ms
/// 完全可能，请求就敲到一扇已经关上的 listener 上了。
///
/// 现在改成等**上游真的收到请求**（`hits`）再 stop。这样两种成因分得开：
///
/// | 观测 | 结论 |
/// |---|---|
/// | `hits >= 1` 且 `code != 200` | **真的被截断** —— 产品 bug |
/// | 10 秒内 `hits == 0` | **请求没到假上游** —— 本条分不开下面两种成因 |
///
/// ⚠️ `hits == 0` 有**两种**成因（alex 在 #1121 review 时指出：这张表原来只写了第一种，
/// 等于给第二种盖了「不是产品失败」的章）：
///
/// 1. **环境慢**：线程起来 → connect → 被 accept 花掉太久，`stop()` 先关上了 listener
/// 2. **产品在 accept 之前就坏了**：那也不是 `stop()` 的问题，但它**是**产品问题
///
/// 本条测试自己分不开这两种。归属靠**本文件另外三条**测试 ——
/// 但**不能只看「红在哪一层」**：它们里有两条的核心判据本身就是时间
/// （`elapsed < SERIAL_PARALLEL_MIDPOINT`、`elapsed < 5s`），
/// 「只红在时间 ⇒ 环境」会把串行化回归（#992，它唯一的判据就是 `elapsed`）
/// 判成环境 —— 等于把正主判成路人。
///
/// 正确的判据是**比值**（`single` 是同机器的实测单条耗时，自带速度校准）：
///
/// | 观测 | 结论 |
/// |---|---|
/// | 功能层红（`code != 200` / 「上游收到的条数不对」/ `.expect("流式请求失败")`） | **产品侧** |
/// | 只红在 `elapsed`，且 `elapsed / single ≈ 1` 或 `≈ 2` | **仍是环境** —— 并行还在（1=快峰、2=慢峰，见文件头），只是整机慢 |
/// | 只红在 `elapsed`，且 `elapsed / single ≈ N` | **产品侧** —— 串行化回归（#992） |
/// | `more_requests_than_the_cap_all_complete` 只红 `elapsed < 5s` | **本条分不开** —— 它没有 `single` 可对照 |
///
/// ⚠️ 比值只解决**归属**，不消除假红：机器慢到 `elapsed > SERIAL_PARALLEL_MIDPOINT`
/// 时，正对照那条（`single` 自己也被拖慢）仍然会红 —— 那是判据用**绝对阈值**的代价。
/// 正对照那条（`single >= 0.8 × delay`）只保**下界**，慢机器反而不会让它红，
/// 所以它红是「装置没慢」而不是环境问题。
///
/// **别把这三条当冗余删掉** —— 它们是这条测试的分类依据。
///
/// 这样也**对机器速度不敏感**：只要 10 秒内能连上 127.0.0.1 就行，
/// 不再要求「200ms 内连上」。上游那 800ms 延迟保证等到 `hits` 之后请求仍在飞。
#[test]
fn stop_does_not_truncate_in_flight_requests_and_stops_accepting() {
    let (up_port, hits) = slow_upstream(Duration::from_millis(800));
    let srv = router_server(up_port);
    let port = srv.port;

    // 一条慢请求（800ms），在它飞着的时候 stop
    let inflight = std::thread::spawn(move || one_request(port));

    // ⚠️ 等「请求真的到了上游」这个**事实**，而不是 sleep 一个猜出来的时长。
    //    `hits` 是假上游**读完请求之后**才自增的 ⇒ 非零就意味着请求已经在飞。
    //    等不到就说清是装置问题，别让它继续冒充产品 bug。
    let deadline = Instant::now() + Duration::from_secs(10);
    while hits.load(Ordering::SeqCst) == 0 {
        assert!(
            Instant::now() < deadline,
            "10 秒内请求没到假上游（连接没建立 / 没被 accept）—— \
             本条**分不开**是『环境慢』还是『产品在 accept 之前就坏了』。\
             看本文件另外三条测试才能定位：\
             功能层红（code != 200 / 条数不对 / 流式串台）⇒ 产品侧；\
             只红在 elapsed 的，看 elapsed/single 比值：≈1（快峰）或 ≈2（慢峰）\
             ⇒ 仍是环境（整机慢），≈N ⇒ 串行化回归（产品侧）。别只看「红在哪一层」。"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    srv.stop();

    // ① 在飞的请求必须跑完，不是被截断
    let code = inflight.join().expect("请求线程 panic");
    assert_eq!(
        code, 200,
        "stop() 把在飞的请求截断了（拿到 {code}）—— \
         注意前置条件已满足（hits>=1，上游真的收到了请求），所以这不是装置问题"
    );

    // ② stop 之后（等 accept 循环退出）不再接新请求
    std::thread::sleep(Duration::from_millis(600));
    let served = try_one_request_raw(port);
    assert!(
        !served,
        "stop() 之后端口还在服务新请求 —— accept 循环没退出（会泄漏线程）"
    );
}

/// 原始套接字试一条请求：返回 `true` 表示**真的被服务了**（读到 HTTP 响应行）。
///
/// ⚠️ 不用 `ureq`：它自己带重试/超时逻辑，`stop` 之后的表现不好判。
/// 这里只要「连不上 / 连上但读不到响应」都算「没被服务」。
fn try_one_request_raw(port: u16) -> bool {
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else {
        return false; // 连不上 ⇒ 端口已关
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
    let req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
         Authorization: Bearer {INBOUND_TOKEN}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{REQ_BODY}",
        REQ_BODY.len()
    );
    let _ = s.write_all(req.as_bytes());
    let _ = s.flush();
    let mut buf = [0u8; 64];
    match s.read(&mut buf) {
        Ok(n) => n > 0 && String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/"),
        Err(_) => false,
    }
}
