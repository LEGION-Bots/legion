//! Phase2 Step2 — MJPEG 投屏端点的**线上行为**测试（真起 server、真发 HTTP）。
//!
//! ## 为什么真发 HTTP
//! `auth.rs` 的 token/Host/Origin 有纯函数单测，但这块的核心判据在 **tiny_http 的
//! chunked 流式行为**里：帧是不是持续吐、关 source 后 HTTP 线程是不是真退出——
//! 这些只有真连 socket 才看得见。跟 `local_server.rs` 同族。
//!
//! ## 四条判据（先造红样本，再实现）
//! 1. token 错 → 401（复用现成闸，新端点不许漏）
//! 2. token 对但 session 未注册 → 404（不是 200 空流，也不 401）
//! 3. 注册后连续多帧：chunked + multipart/x-mixed-replace + ≥2 帧标记
//! 4. **关 source 后帧泵真停、HTTP 线程退出**（B 接缝）：stop 后有限时间内读到 EOF，
//!    且帧数不再增长 ⇒ permit 随线程 drop 归还（名额归还是 Drop 的结构保证）。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use legion_core::local_server::cast::{CastFrame, FrameEvent, FrameSource};
use legion_core::local_server::{AssetSource, Server, ServerOptions};

/// 假帧源：从 `next_event` 吐带可 grep 标记的 JPEG 帧；`infinite` 时永不自己结束。
/// `stop` 置位后 `next_event` 返回 `Ended`（模拟 cast_close 传到 CastSession）。
struct FakeSource {
    stopped: Arc<AtomicBool>,
    produced: Arc<AtomicUsize>,
}

impl FrameSource for FakeSource {
    fn next_event(&self, _timeout: Duration) -> Option<FrameEvent> {
        if self.stopped.load(Ordering::Relaxed) {
            return Some(FrameEvent::Ended);
        }
        let n = self.produced.fetch_add(1, Ordering::Relaxed);
        let mut jpeg = vec![0xFF, 0xD8]; // JPEG SOI
        jpeg.extend_from_slice(format!("FRAME_{n:04}").as_bytes());
        jpeg.extend_from_slice(&[0xFF, 0xD9]); // JPEG EOI
        Some(FrameEvent::Frame(CastFrame { jpeg }))
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}

fn cast_server() -> Server {
    Server::start(ServerOptions {
        assets: AssetSource::Vite {
            origin: "http://localhost:1420".to_string(),
        },
        llm: None,
    })
    .expect("起 server 失败")
}

fn open_cast(port: u16, token: &str, session: &str) -> TcpStream {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("连不上 server");
    s.set_read_timeout(Some(Duration::from_millis(200))).ok();
    let req = format!(
        "GET /api/cast?token={token}&session={session} HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).expect("写请求失败");
    s.flush().ok();
    s
}

/// 读到 EOF 或超时；返回 (全部字节, 是否见到 EOF)。
fn read_until(s: &mut TcpStream, deadline: Instant) -> (Vec<u8>, bool) {
    let mut all = Vec::new();
    let mut buf = [0u8; 8192];
    while Instant::now() < deadline {
        match s.read(&mut buf) {
            Ok(0) => return (all, true),
            Ok(n) => all.extend_from_slice(&buf[..n]),
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => continue,
            Err(_) => return (all, true),
        }
    }
    (all, false)
}

fn count_frames(bytes: &[u8]) -> usize {
    let needle = b"FRAME_";
    bytes.windows(needle.len()).filter(|w| *w == needle).count()
}

#[test]
fn cast_endpoint_rejects_bad_token() {
    let srv = cast_server();
    let mut s = open_cast(srv.port, "wrong-token", "any");
    let (bytes, _) = read_until(&mut s, Instant::now() + Duration::from_millis(800));
    let head = String::from_utf8_lossy(&bytes);
    assert!(
        head.starts_with("HTTP/1.1 401"),
        "token 错必须 401，实得：{head:?}"
    );
}

#[test]
fn cast_endpoint_404_for_unregistered_session() {
    let srv = cast_server();
    let mut s = open_cast(srv.port, &srv.token, "no-such-session");
    let (bytes, _) = read_until(&mut s, Instant::now() + Duration::from_millis(800));
    let head = String::from_utf8_lossy(&bytes);
    assert!(
        head.starts_with("HTTP/1.1 404"),
        "未注册 session 必须 404，实得：{head:?}"
    );
}

#[test]
fn cast_endpoint_streams_multipart_frames() {
    let srv = cast_server();
    let stopped = Arc::new(AtomicBool::new(false));
    let produced = Arc::new(AtomicUsize::new(0));
    srv.register_frame_source(
        "live",
        Arc::new(FakeSource {
            stopped: stopped.clone(),
            produced: produced.clone(),
        }),
    );
    let mut s = open_cast(srv.port, &srv.token, "live");
    let (bytes, _) = read_until(&mut s, Instant::now() + Duration::from_millis(700));
    let head = String::from_utf8_lossy(&bytes);
    assert!(
        head.starts_with("HTTP/1.1 200"),
        "注册后必须 200，实得：{head:?}"
    );
    let lower = head.to_ascii_lowercase();
    assert!(
        lower.contains("transfer-encoding: chunked"),
        "必须是 chunked 流式，实得：{head:?}"
    );
    assert!(
        lower.contains("multipart/x-mixed-replace"),
        "Content-Type 必须是 multipart/x-mixed-replace，实得：{head:?}"
    );
    assert!(
        count_frames(&bytes) >= 2,
        "必须连续吐 ≥2 帧（不是一帧后静默），实得 {} 帧",
        count_frames(&bytes)
    );
    srv.stop_frame_source("live");
}

#[test]
fn stopping_source_ends_stream_and_releases_slot() {
    let srv = cast_server();
    let stopped = Arc::new(AtomicBool::new(false));
    let produced = Arc::new(AtomicUsize::new(0));
    srv.register_frame_source(
        "closing",
        Arc::new(FakeSource {
            stopped: stopped.clone(),
            produced: produced.clone(),
        }),
    );
    let mut s = open_cast(srv.port, &srv.token, "closing");
    // 先确认流起来了
    let (first, _) = read_until(&mut s, Instant::now() + Duration::from_millis(500));
    assert!(count_frames(&first) >= 1, "stop 前必须已在吐帧");

    // cast_close：停 source，帧泵应结束 → tiny_http io::copy 走完 → 线程退 → permit drop 归还
    srv.stop_frame_source("closing");
    let n_at_stop = produced.load(Ordering::Relaxed);
    let (_after, saw_eof) = read_until(&mut s, Instant::now() + Duration::from_millis(1200));
    assert!(
        saw_eof,
        "stop 后必须有限时间内见到 EOF（HTTP 线程退出），否则名额不归还"
    );

    // 帧停：stop 之后 produced 不再增长（帧泵不再拉帧）
    std::thread::sleep(Duration::from_millis(300));
    let n_later = produced.load(Ordering::Relaxed);
    assert_eq!(
        n_at_stop, n_later,
        "stop 后帧泵必须停：produced 从 {n_at_stop} 涨到 {n_later}"
    );
    // ⚠️ 不要断言 `after` 里没有帧标记：那些是 stop **之前**已生产、还堆在 socket
    //    缓冲里的旧帧（假源没有背压，会狂产）。「帧泵停」的真判据是 produced 不再涨，
    //    上面已验。拿缓冲残留当新帧会误判（第一版就是这么红的）。
}
