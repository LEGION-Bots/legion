//! **本机回环监听** —— 授权码回到进程里的那一段（RFC 8252 §7.3）。
//!
//! # 为什么必须在本机起监听
//!
//! 授权码会被浏览器带到 `redirect_uri` 上。这个地址必须是**我们进程自己能收**的
//! 地方，否则 code 落在别处，等于把登录态交出去。
//!
//! 三个候选：
//!
//! | 方案 | 为什么不行 |
//! |---|---|
//! | 自定义 scheme（`legion://callback`） | macOS 上要注册 URL scheme，且能收到的人不止我们 |
//! | 公网回调地址 | 需要公网身份（域名 + TLS + 可达）—— 桌面 App 结构上做不到 |
//! | **`http://127.0.0.1:{port}`** | ✅ 不出机器、不需要证书、任何端口都能注册 |
//!
//! # ⚠️ 先 bind 再谈 redirect_uri
//!
//! 端口是 `bind("127.0.0.1:0")` **之后**才由内核分配的。而 `redirect_uri` 里写着端口，
//! 且它要参与两件只能做一次的事：
//!
//! 1. 动态注册（DCR 时就要提交 `redirect_uris`，注册下来的 client 绑死它）；
//! 2. 授权 URL（`redirect_uri` 必须与注册时**逐字相同**）。
//!
//! ⇒ 顺序反过来（先注册、后找端口）必然得到一个回调打不中的 client。
//!
//! # 两件浏览器会干但我们不认的事
//!
//! - **`/favicon.ico`** —— 真浏览器一定会来要，它不带 code。不能因为它就收摊。
//! - **`state` 不匹配的请求** —— 可能是过期的标签页、也可能是别人塞的。
//!   回 400 让它走，**继续等**那一个真的，不能把整个流程判死。
//!
//! ⇒ 判「收摊」只有一个条件：**超时**。

use std::io::{Read as _, Write as _};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::error::OAuthError;

/// 回调落在哪条路径上。
///
/// ⚠️ 不用 `/` —— 浏览器、系统代理、剪贴板工具都可能顺手打一下根路径，
/// 一个具体的子路径能把「顺手打一下」和「真回调」分开。
pub const CALLBACK_PATH: &str = "/callback";

/// 轮询间隔。监听是**非阻塞**的（`accept` 拿不到就 `WouldBlock`），
/// 因为它必须能被超时打断 —— 裸阻塞 `accept()` 在用户关掉标签页时会永远不回来。
const POLL: Duration = Duration::from_millis(10);

/// 读请求头的上限。回调请求只有几百字节，超过这个数就是别的东西。
const MAX_HEAD: usize = 8 * 1024;

/// 成功那一页。
///
/// ⚠️ 这页**不是装饰**：用户此刻正看着浏览器。什么都不显示，他会以为卡住了，
/// 然后反复刷新 —— 每次刷新都是一个带旧 code 的回调。
const OK_PAGE: &str = r#"<!doctype html><html lang="zh"><head><meta charset="utf-8">
<title>legion · 授权完成</title></head>
<body style="font-family:system-ui;margin:4rem auto;max-width:34rem;line-height:1.7">
<h1 style="font-size:1.4rem">授权完成</h1>
<p>可以关掉这个标签页了，回到 legion 继续。</p>
</body></html>"#;

/// 从浏览器带回来的东西。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Callback {
    /// 用户同意了，拿到了授权码。
    Code(String),
    /// 授权服务器明确拒绝（用户点了取消、或它自己出错）。
    ///
    /// ⚠️ 这**不是**我们的 bug，所以不能跟「超时」压成同一个错误。
    Denied {
        error: String,
        description: Option<String>,
    },
}

/// **叫停「等回调」的开关** —— 用户点了「取消」时按下去。
///
/// # 为什么必须贯穿到 `accept` 那一层
///
/// 只把状态表里的槽删掉是不够的：后台那条线程仍然卡在 [`LoopbackListener::wait`]
/// 里，白占端口和最多 5 分钟。用户看到「已取消」，而端口还开着、线程还活着 ——
/// 这就是「界面说的和实际干的两件事」。
///
/// # 为什么是 `Arc<AtomicBool>` 而不是 channel
///
/// 这里只有一个信号、且是「一次性的、幂等的」：按下去就对，按多少次都一样。
/// channel 要处理「发送端没了」「接收端还没建」两种边角，换不来任何好处。
/// 而它必须**可克隆**：状态表要留一份，等回调的那条线程手里拿另一份。
#[derive(Debug, Clone, Default)]
pub struct CancelSignal(Arc<AtomicBool>);

impl CancelSignal {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    /// 按下去。**幂等** —— 已经按过再按不会出错。
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// 一个已经 bind 好的回环监听。
///
/// 构造即占端口 ⇒ [`Self::redirect_uri`] 立刻可用（这就是「先 bind 再注册」那条约束的落点）。
pub struct LoopbackListener {
    listener: TcpListener,
    redirect_uri: String,
    port: u16,
}

impl LoopbackListener {
    /// 绑一个随机端口（`127.0.0.1:0` 由内核分配）。
    pub fn bind() -> Result<Self, OAuthError> {
        Self::from_listener(TcpListener::bind("127.0.0.1:0").map_err(|e| {
            OAuthError::LoopbackBind {
                detail: format!("bind 127.0.0.1:0 失败：{e}"),
            }
        })?)
    }

    /// 绑**指定**端口 —— 复用上次那个 client 时必须走这条。
    ///
    /// # 为什么复用 client_id 就得复用端口
    ///
    /// 授权服务器把 `redirect_uris` 逐字记住，回调时**逐字符**比对（RFC 6749 §3.1.2）。
    /// 而我们注册时提交的地址里带着端口 ⇒ 换一个端口就等于换一个 `redirect_uri`
    /// ⇒ 那个 `client_id` 用不了。
    ///
    /// ⇒ 想「断开之后不用再注册一个新 client」，就必须能绑回同一个端口。
    /// 绑不上（端口被别人占了）也不致命：调用方降级成随机端口 + 重新注册。
    pub fn bind_port(port: u16) -> Result<Self, OAuthError> {
        Self::from_listener(TcpListener::bind(("127.0.0.1", port)).map_err(|e| {
            OAuthError::LoopbackBind {
                detail: format!("bind 127.0.0.1:{port} 失败（上次那个端口被占了？）：{e}"),
            }
        })?)
    }

    fn from_listener(listener: TcpListener) -> Result<Self, OAuthError> {
        let port = listener
            .local_addr()
            .map_err(|e| OAuthError::LoopbackBind {
                detail: format!("拿到端口之后又读不出来：{e}"),
            })?
            .port();
        // ⚠️ 必须非阻塞：`wait` 要能用超时打断它（见 `POLL` 的说明）。
        listener
            .set_nonblocking(true)
            .map_err(|e| OAuthError::LoopbackBind {
                detail: format!("设非阻塞失败：{e}"),
            })?;
        Ok(Self {
            listener,
            redirect_uri: format!("http://127.0.0.1:{port}{CALLBACK_PATH}"),
            port,
        })
    }

    /// 交给 DCR 和授权 URL 的那个地址（`http://127.0.0.1:{port}/callback`）。
    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    /// 内核分配到的端口 —— 判据要拿它跟 `redirect_uri` 里那个比。
    pub fn port(&self) -> u16 {
        self.port
    }

    /// 等一次**真的**回调。
    ///
    /// - `state` 不匹配 ⇒ 回 400，继续等；
    /// - 路径不是 [`CALLBACK_PATH`] ⇒ 回 404，继续等；
    /// - 到点没等到 ⇒ [`OAuthError::CallbackTimeout`]；
    /// - **`cancel` 被按下去 ⇒ [`OAuthError::Cancelled`]**（用户主动停的，不是超时）。
    ///
    /// ## ⚠️ 取消判在超时之前
    ///
    /// 两个条件同时成立时（用户在第 300 秒点取消），正确答案是「取消」——
    /// 因为那是**他的动作**。反过来报「等超时了」，等于把人的选择说成机器的故障。
    pub fn wait(
        self,
        expected_state: &str,
        timeout: Duration,
        cancel: &CancelSignal,
    ) -> Result<Callback, OAuthError> {
        let deadline = Instant::now() + timeout;

        loop {
            if cancel.is_cancelled() {
                return Err(OAuthError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(OAuthError::CallbackTimeout {
                    waited_secs: timeout.as_secs(),
                });
            }

            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    // ⚠️⚠️ **必须显式改回阻塞**。
                    //
                    // macOS / *BSD 的 `accept()` 会让新 socket **继承监听 socket 的
                    // `O_NONBLOCK`**；Linux 不会；Windows 也不会。
                    // 继承的后果：`read_head` 第一次 `read` 在数据还没到时立刻返回
                    // `WouldBlock`，于是拿到的请求是空的 ⇒ 回 400 ⇒ 继续等 ⇒ 超时。
                    //
                    // 这个 bug 只在**并发跑**时现身（本机实测：单跑 8/8 绿，
                    // 整套并行跑 6/20 红）—— 正是那种「本地偶发、CI 偶发、
                    // 谁都不当回事」的形态。
                    let _ = stream.set_nonblocking(false);
                    stream
                        .set_read_timeout(Some(Duration::from_millis(500)))
                        .ok();
                    let head = read_head(&mut stream);

                    match classify(&head, expected_state) {
                        Verdict::Code(code) => {
                            respond(&mut stream, 200, "OK", OK_PAGE);
                            return Ok(Callback::Code(code));
                        }
                        Verdict::Denied { error, description } => {
                            respond(&mut stream, 200, "OK", ERROR_PAGE);
                            return Ok(Callback::Denied { error, description });
                        }
                        Verdict::WrongState => {
                            respond(
                                &mut stream,
                                400,
                                "Bad Request",
                                "<p>这个回调不是当前这次授权发起的（state 不匹配），已忽略。</p>",
                            );
                        }
                        Verdict::NotCallback => {
                            respond(&mut stream, 404, "Not Found", "<p>not found</p>");
                        }
                        Verdict::Unusable => {
                            respond(&mut stream, 400, "Bad Request", "<p>回调里没有 code。</p>");
                        }
                    }
                }
                // 非阻塞监听：没人来是常态，睡一小会儿再看超时。
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(POLL);
                }
                Err(e) => {
                    return Err(OAuthError::LoopbackBind {
                        detail: format!("accept 失败：{e}"),
                    })
                }
            }
        }
    }
}

/// 授权服务器说「不」时给用户看的那一页 —— 比成功页更需要人话。
const ERROR_PAGE: &str = r#"<!doctype html><html lang="zh"><head><meta charset="utf-8">
<title>legion · 授权没完成</title></head>
<body style="font-family:system-ui;margin:4rem auto;max-width:34rem;line-height:1.7">
<h1 style="font-size:1.4rem">授权没完成</h1>
<p>授权服务器没有同意。关掉这个标签页，回到 legion 看具体原因。</p>
</body></html>"#;

/// 一次请求的判决。
enum Verdict {
    Code(String),
    Denied {
        error: String,
        description: Option<String>,
    },
    /// `state` 对不上 —— **继续等**，不是收摊。
    WrongState,
    /// 不是回调路径（`/favicon.ico` 之类）。
    NotCallback,
    /// 是回调路径但既没有 code 也没有 error。
    Unusable,
}

fn classify(head: &str, expected_state: &str) -> Verdict {
    let Some(req_line) = head.lines().next() else {
        return Verdict::Unusable;
    };
    let mut it = req_line.split_whitespace();
    let method = it.next().unwrap_or("");
    let target = it.next().unwrap_or("");
    if method != "GET" {
        return Verdict::NotCallback;
    }

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (target, None),
    };
    if path != CALLBACK_PATH {
        return Verdict::NotCallback;
    }

    let params = parse_query(query.unwrap_or(""));

    // ⚠️ state 先判，且**必须**匹配。
    //    顺序不能反：一个不带正确 state 的 error 回调（伪造的取消）不能把流程打死。
    match params.get("state") {
        Some(s) if s == expected_state => {}
        _ => return Verdict::WrongState,
    }

    if let Some(error) = params.get("error") {
        return Verdict::Denied {
            error: error.clone(),
            description: params.get("error_description").cloned(),
        };
    }
    match params.get("code") {
        Some(code) if !code.is_empty() => Verdict::Code(code.clone()),
        _ => Verdict::Unusable,
    }
}

/// 读到请求头结束（`\r\n\r\n`）为止。
///
/// ⚠️ 回调是 GET，没有 body —— 不需要处理 `Content-Length`
/// （那是假 AS 那侧的夹具要管的事，不是这里的）。
fn read_head(stream: &mut TcpStream) -> String {
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 512];
    // ⚠️ 即便上面已经 `set_nonblocking(false)`，这里仍给 `WouldBlock` 一条
    //    有界的重试路 —— 平台之间的继承行为不该由一句话的注释来担保。
    let deadline = Instant::now() + Duration::from_millis(1000);
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() >= MAX_HEAD {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).to_string()
}

fn respond(stream: &mut TcpStream, status: u16, reason: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
}

fn parse_query(q: &str) -> std::collections::HashMap<String, String> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (pct_decode(k), pct_decode(v)))
        .collect()
}

/// `application/x-www-form-urlencoded` 的解码（`+` 是空格，`%XX` 是字节）。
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
