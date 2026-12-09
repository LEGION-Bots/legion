//! Phase2 · MJPEG 投屏的**帧源抽象 + 注册表 + 流式 Read**（core 侧，零 computer-use 依赖）。
//!
//! ## 为什么 core 不认识 CastSession（阿呆评审 §4① 甲）
//! `CastSession` 住在 computer-use（只被 legion-ides 依赖），core 不能反向依赖它。
//! 所以这里只定义一个**最小 trait**：ides 用 CastSession 实现它、注册进来；core 的
//! local_server 只认 `Arc<dyn FrameSource>`。跨 crate 传的是注册关系，不是帧字节。
//!
//! ## 三态语义（对齐 CastSession，别揉）
//! - `Some(Frame(...))` —— 一帧 JPEG
//! - `Some(Ended)` —— 流正常/异常结束，帧泵应停
//! - `None` —— 超时，**静止页面是常态，不是错误**，帧泵继续轮询
//!
//! ## B 接缝（阿呆评审补的两条，已核实坐实）
//! 1. `multipart/x-mixed-replace` 的响应体是一个持续产帧的 `Read` 流，对接
//!    `next_event` 的**拉模型**。这个桥跑在 local_server 的**请求线程**里——
//!    `permit` 的生命周期天然等于流，不用另起线程。
//! 2. 关 viewer 必须真停帧泵 + 让 HTTP 线程退出、名额归还。**不能指望 Server::stop**
//!    （它只设一个 flag，且不管在途长连接）。这里两条路都退出：
//!    - `stop_source` 置 `Entry.stopped`，帧泵每轮轮询见到就 EOF；
//!    - 客户端断连时 tiny_http 的 `io::copy` 写失败，线程自然结束。
//!
//! 两者都让 `Read::read` 返回 0 → `io::copy` 结束 → 线程退 → `Permit` drop 归还名额。

use std::collections::HashMap;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 一帧投屏画面。第一档**只带 JPEG 字节**：
/// `css` / `frame` 尺寸是输入回传（点/打字坐标映射）才用的，P2 另走一条路，这里不带。
#[derive(Debug, Clone)]
pub struct CastFrame {
    pub jpeg: Vec<u8>,
}

/// 帧源返回的一件事（三态，见模块头）。
#[derive(Debug)]
pub enum FrameEvent {
    Frame(CastFrame),
    Ended,
}

/// 帧源 trait —— ides 用 `CastSession` 实现它并注册进来。
///
/// `Send + Sync` 是硬的：它会跨 crate 被放进 `Arc`、在 local_server 的请求线程里调用。
pub trait FrameSource: Send + Sync + 'static {
    /// 等下一帧，最多 `timeout`。`None` = 静止页，正常；见模块头三态。
    fn next_event(&self, timeout: Duration) -> Option<FrameEvent>;
    /// 请求停止（幂等）。ides 侧转发到 CastSession 的 stop flag。
    fn stop(&self);
}

/// 一个注册项：帧源 + 停止标志。
///
/// `stopped` 放在 registry 这侧（而不是只靠 source 内部状态），因为帧泵每轮都要查它，
/// 且 `stop_source` 是 core 的控制面入口——即使 source 实现有延迟，也能让帧泵尽快退出。
pub struct Entry {
    source: Arc<dyn FrameSource>,
    stopped: AtomicBool,
}

/// 帧源注册表，住 `router::Ctx`，全进程共享（跟随 local_server 单例）。
///
/// key 是 session_id。viewer↔session 1:1（阿呆 §③），所以一个 session 一条流；
/// 重复注册同一个 key 直接覆盖旧的那条（旧的 Arc drop 时 source 实现负责收尾）。
#[derive(Clone, Default)]
pub struct CastRegistry {
    entries: Arc<Mutex<HashMap<String, Arc<Entry>>>>,
}

impl std::fmt::Debug for CastRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.entries.lock().unwrap_or_else(|e| e.into_inner()).len();
        f.debug_struct("CastRegistry")
            .field("sessions", &n)
            .finish()
    }
}

impl CastRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册一个帧源。同名覆盖（先停旧的，避免两条帧泵抢一个 session）。
    pub fn register(&self, session: &str, source: Arc<dyn FrameSource>) {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = map.remove(session) {
            old.source.stop();
            old.stopped.store(true, Ordering::Relaxed);
        }
        map.insert(
            session.to_string(),
            Arc::new(Entry {
                source,
                stopped: AtomicBool::new(false),
            }),
        );
    }

    /// 注销（viewer 关）。帧源 drop；在途的帧泵下一轮会见 `Ended` 或写失败而退出。
    pub fn unregister(&self, session: &str) {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = map.remove(session) {
            entry.source.stop();
            entry.stopped.store(true, Ordering::Relaxed);
        }
    }

    /// 停止但保留注册项（cast_close 的语义：停流，不删登记，便于重开）。
    pub fn stop(&self, session: &str) {
        if let Some(entry) = self.lookup(session) {
            entry.source.stop();
            entry.stopped.store(true, Ordering::Relaxed);
        }
    }

    /// 取一个帧源条目（帧泵持有它直到流结束）。
    pub fn get(&self, session: &str) -> Option<Arc<dyn FrameSource>> {
        self.lookup(session).map(|e| Arc::clone(&e.source))
    }

    /// 取条目本体给帧泵用：`MjpegStream` 要同时读 source 和轮询 `stopped`。
    pub fn entry_for(&self, session: &str) -> Option<Arc<Entry>> {
        self.lookup(session)
    }

    /// 取条目本体（帧泵要轮询 `stopped`）。
    fn lookup(&self, session: &str) -> Option<Arc<Entry>> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session)
            .cloned()
    }
}

/// multipart 边界。固定值即可——它不是秘密，只是帧分隔符。
pub const BOUNDARY: &str = "legion-cast-frame";
/// 帧泵轮询间隔：静止页也定期醒来查 `stopped`，避免关 viewer 后卡在 next 里。
const POLL: Duration = Duration::from_millis(200);

/// MJPEG 响应体：一个从帧源拉帧、吐 multipart 字节的 `Read`。
///
/// tiny_http 见 `data_length=None` 会自动用 chunked 发它（亲验 response.rs:169-177），
/// 于是帧可以边产边发，不必预先知道总长度。
pub struct MjpegStream {
    entry: Arc<Entry>,
    /// 还没被读走的字节（一帧分多次 read 时暂存）。
    pending: Vec<u8>,
    offset: usize,
    /// 已经吐完结束标记了吗（保证 EOF 幂等）。
    eof: bool,
}

impl MjpegStream {
    pub fn new(entry: Arc<Entry>) -> Self {
        Self {
            entry,
            pending: Vec::new(),
            offset: 0,
            eof: false,
        }
    }

    /// 把一帧包成 multipart 的一段。
    fn wrap(frame: &CastFrame) -> Vec<u8> {
        let mut out = Vec::with_capacity(frame.jpeg.len() + 96);
        out.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        out.extend_from_slice(b"Content-Type: image/jpeg\r\n\r\n");
        out.extend_from_slice(&frame.jpeg);
        out.extend_from_slice(b"\r\n");
        out
    }
}

impl Read for MjpegStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        // 先把 pending 里的余字节吐完
        if self.offset < self.pending.len() {
            let n = buf.len().min(self.pending.len() - self.offset);
            buf[..n].copy_from_slice(&self.pending[self.offset..self.offset + n]);
            self.offset += n;
            if self.offset >= self.pending.len() {
                self.pending.clear();
                self.offset = 0;
            }
            return Ok(n);
        }
        if self.eof {
            return Ok(0);
        }

        // 拉帧，直到拿到一帧、或结束、或被 stop。
        loop {
            if self.entry.stopped.load(Ordering::Relaxed) {
                self.eof = true;
                // 补一个关闭边界，让 <img> 知道流结束（规范上的 multipart end）
                return Ok(self.fill_eof(buf));
            }
            match self.entry.source.next_event(POLL) {
                Some(FrameEvent::Frame(frame)) => {
                    self.pending = Self::wrap(&frame);
                    self.offset = 0;
                    let n = buf.len().min(self.pending.len());
                    buf[..n].copy_from_slice(&self.pending[..n]);
                    self.offset = n;
                    if self.offset >= self.pending.len() {
                        self.pending.clear();
                        self.offset = 0;
                    }
                    return Ok(n);
                }
                Some(FrameEvent::Ended) => {
                    self.eof = true;
                    return Ok(self.fill_eof(buf));
                }
                None => continue, // 静止页，继续轮询（每轮都会再查 stopped）
            }
        }
    }
}

impl MjpegStream {
    /// 结束边界写进 buf，返回字节数。下一次 read 就返回 0。
    fn fill_eof(&self, buf: &mut [u8]) -> usize {
        let end = format!("--{BOUNDARY}--\r\n").into_bytes();
        let n = buf.len().min(end.len());
        buf[..n].copy_from_slice(&end[..n]);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed {
        frames: Mutex<usize>,
        stop: AtomicBool,
    }
    impl FrameSource for Fixed {
        fn next_event(&self, _: Duration) -> Option<FrameEvent> {
            if self.stop.load(Ordering::Relaxed) {
                return Some(FrameEvent::Ended);
            }
            let mut n = self.frames.lock().unwrap();
            if *n == 0 {
                return None; // 静止
            }
            *n -= 1;
            Some(FrameEvent::Frame(CastFrame {
                jpeg: vec![0xFF, 0xD8, 1, 2, 3, 0xFF, 0xD9],
            }))
        }
        fn stop(&self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    #[test]
    fn wrap_produces_one_multipart_part() {
        let part = MjpegStream::wrap(&CastFrame {
            jpeg: vec![0xFF, 0xD8, 9, 0xFF, 0xD9],
        });
        let s = String::from_utf8_lossy(&part);
        assert!(s.starts_with("--legion-cast-frame\r\nContent-Type: image/jpeg\r\n\r\n"));
        assert!(s.ends_with("\r\n"));
        assert!(s.contains("\u{9}"));
    }

    #[test]
    fn stopped_stream_reaches_eof() {
        let reg = CastRegistry::new();
        reg.register(
            "s",
            Arc::new(Fixed {
                frames: Mutex::new(100),
                stop: AtomicBool::new(false),
            }),
        );
        let entry = reg
            .entries
            .lock()
            .unwrap()
            .get("s")
            .cloned()
            .expect("注册过");
        let mut stream = MjpegStream::new(entry);
        let mut buf = vec![0u8; 64];
        assert!(stream.read(&mut buf).unwrap() > 0, "stop 前应有帧");
        reg.stop("s");
        // 读到 EOF（可能先吐完 pending/结束边界，再 0）
        let mut saw_zero = false;
        for _ in 0..64 {
            if stream.read(&mut buf).unwrap() == 0 {
                saw_zero = true;
                break;
            }
        }
        assert!(saw_zero, "stop 后必须到 EOF");
    }

    #[test]
    fn registry_stop_is_idempotent() {
        let reg = CastRegistry::new();
        reg.register(
            "s",
            Arc::new(Fixed {
                frames: Mutex::new(1),
                stop: AtomicBool::new(false),
            }),
        );
        reg.stop("s");
        reg.stop("s"); // 不 panic
        reg.unregister("s");
        reg.unregister("s");
        assert!(reg.get("s").is_none());
    }
}
