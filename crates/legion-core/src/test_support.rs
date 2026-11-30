//! **测试专用工具**（issue #339）。
//!
//! ⚠️ 只在 `#[cfg(test)]` 下编译 —— 不进产品二进制。
//!
//! # 为什么有这个模块
//!
//! 全仓的测试各自写了一份 `tmp_root` / `tmpdir`：
//!
//! ```rust,ignore
//! fn tmp_root(tag: &str) -> PathBuf {
//!     let d = std::env::temp_dir().join(format!("legion-xxx-{tag}-{}", process::id()));
//!     let _ = std::fs::remove_dir_all(&d);
//!     std::fs::create_dir_all(&d).expect("建测试目录");
//!     d
//! }
//! ```
//!
//! 同一份逻辑抄了 N 遍，而且每一遍都带着同一个缺陷：
//!
//! | 问题 | 后果 |
//! |---|---|
//! | 唯一性靠 `{tag}-{pid}` | 全靠「人记得起不重名的 tag」。#319 就是两处**碰巧**同格式串撞的 |
//! | `remove_dir_all` → `create_dir_all` 之间有空窗 | 那一刻目录不存在，并行的同名测试会翻车 |
//! | 从不清理 | 实测 `%TEMP%` 堆了 3614 个 `legion*` 条目 / 156 次测试跑 |
//!
//! ⇒ 收到一处，用 [`TestDir`]。
//!
//! # 用法
//!
//! ```rust,ignore
//! let dir = TestDir::new("my-test");   // 随机后缀，立即建好
//! let root: &Path = &dir;              // Deref 到 Path，当普通路径用
//! drop(dir);                           // 目录被删（作用域结束自动）
//! ```

use std::path::{Path, PathBuf};

/// 测试用临时目录：**随机后缀 + 立即建好 + drop 自动删**。
///
/// ## 为什么不是直接用 `tempfile::TempDir`
///
/// `TempDir` 只实现了 `AsRef<Path>`，**没有 `Deref<Target = Path>`**
/// （实测 tempfile 3.27.0）。于是 `dir.join("x")` 编译不过，每个调用点都得写
/// `dir.path().join("x")` —— 全仓 51 个调用点，纯噪声。
///
/// ⇒ 这个 wrapper 补上那一块：`Deref` 让调用点写法和原来的 `PathBuf` **完全一样**，
/// `Drop` 交给内部 `TempDir`。
///
/// ⚠️ **不要**给它加 `Clone` / `Copy` —— 复制会得到两个 owner，
/// 先 drop 的那个就把目录删了，另一个还在用（静默丢文件，最难查的一种）。
pub struct TestDir(tempfile::TempDir);

impl TestDir {
    /// 建一个带 `prefix` 前缀的临时目录（实际名字 = `prefix` + 随机后缀）。
    ///
    /// ⚠️ **`prefix` 只用来给人和日志看，不承担唯一性** —— 唯一性由随机后缀保证。
    /// 所以两个测试用同一个 prefix 也不会打架（这点和旧的 `{tag}-{pid}` 相反）。
    pub fn new(prefix: &str) -> Self {
        Self(
            tempfile::Builder::new()
                .prefix(prefix)
                .tempdir()
                .expect("建测试临时目录失败"),
        )
    }
}

impl std::ops::Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        self.0.path()
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        self.0.path()
    }
}

impl TestDir {
    /// 路径本体（`&Path`）。
    ///
    /// 和 `&*dir` / `dir.as_ref()` 等价 —— 给「想写得明白一点」的调用点用。
    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// `PathBuf` 形态，给**需要拥有**路径的场景（比如喂进一个要 `PathBuf` 的 API）。
    ///
    /// ⚠️ 拿到 `PathBuf` 之后**别丢掉 `self`** —— 那会立刻删目录，
    /// `PathBuf` 就指向一个不存在的地方。
    pub fn to_path_buf(&self) -> PathBuf {
        self.0.path().to_path_buf()
    }
}

impl std::fmt::Debug for TestDir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 手写 Debug：`.expect()` 的失败信息里要能看见路径，
        // 而 `TempDir` 的字段是私有的。
        f.debug_tuple("TestDir").field(&self.0.path()).finish()
    }
}

// ─────────────────────────────────────────────────────────────────────────
// 假 HTTP server
// ─────────────────────────────────────────────────────────────────────────

/// 一个假 HTTP server 的句柄。
pub struct FakeHttpServer {
    /// `http://127.0.0.1:<port>`
    pub base: String,
    /// 服务端**实际从 socket 读到的请求字节数**（最后一条连接）。
    ///
    /// 这是 #1242 的判据载体：修好之后它应当等于客户端发出去的全部字节。
    ///
    /// ⚠️ 「只 read 一次」的实现在这里**停在第一个到达的量**，而这个量是**时序相关的**：
    /// 同一个变异连跑 6 次，实测 **96（4 次，只有请求头到了）/ 8192（2 次，缓冲先满）**
    /// 都出现过。
    ///
    /// ⇒ 预期值只能写成 `want`（全部字节），**不能写成某个具体数字**：
    /// • 写 96 —— 缓冲先满的那次就绿了；
    /// • 写 8192 —— 只有头到的那次反而「对上了」。
    /// 判据只靠一句「它远小于全部」。拿任何一边当「正确值」都是把时序当事实。
    ///
    /// ⚠️ **不用 RST 当判据** —— 实测（Windows / loopback）：旧实现下客户端照样能收到
    /// 一条完整的 401（`写体 Ok(())`、`读响应 Ok(124)`），`read_to_end` 不报错。
    /// 平台行为不能当判据，自己数。
    pub bytes_read: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

/// 起一个「**读完整个请求**再回答」的假 HTTP server。
///
/// 线程 detach，测试结束进程退出即止（和 `TestDir` 一样，调用方不用管收尾）。
///
/// # 为什么不是「read 一次就回」（#1242 的账）
///
/// `447f26c` 带进来的两处假 server 都是这么写的：
///
/// ```rust,ignore
/// std::thread::spawn(move || {
///     for s in l.incoming() {
///         let mut buf = [0u8; 8192];                       // 容量，不是返回值
///         let _ = std::io::Read::read(&mut s, &mut buf);   // ← 读一次就往下走（返回的是「这次到了多少」）
///         let _ = s.write_all(head.as_bytes());            // 回 401 + Connection: close
///         // s 在这里 drop ⇒ 立刻 close
///     }
/// });
/// ```
///
/// `Read::read` 只保证「这一次拿到多少」，**不保证读满请求**。客户端把请求拆成
/// 两个 TCP 段（头一个、体一个）时，假 server 拿着头就回了、接着 close；客户端还在
/// 写体 ⇒ 对端已关 ⇒ 那个 401 一个字都没送到。
///
/// 症状长得像产品坏了：单跑必绿（时序宽），`cargo test --lib` 并行负载下 2/3 次红
/// （#1242 实测 ok / FAILED / FAILED）。
///
/// # 保真的两半（⚠️ 两半的地位不一样）
///
/// 1. **读满请求** —— **判据就在这一半**：`bytes_read` 会停在第一个到达的量
///    （1 MiB 请求实测 **96 或 8192**，时序相关；137 B 拆段请求确定性地 **91** ——
///    拆段那条才是稳定的判据）。
/// 2. **关连接前把接收缓冲读空** —— **防御性**，当前**没有判据覆盖它**：
///    实测整段删掉后 legion-core 全绿（2026-11-30）。读满之后它永远触发不到；
///    它真正保护的场景是 chunked / 无 `Content-Length` 的请求。
///
/// # ⚠️ 为什么不用 RST 当判据（三种配置都实测过，结论不一样）
///
/// | 配置 | 客户端看到什么 |
/// |---|---|
/// | read 一次 + **读空** | `写体 Ok(())`、`读响应 Ok(124)` —— **完全无异常**，只有字节数能说 |
/// | read 一次 + 不读空，**1 MiB** | `读响应 Err(10054 ConnectionReset)` —— 401 真没送到 |
/// | read 一次 + 不读空，**137 B 拆段** | `读响应 Err(10053 ConnectionAborted)` —— 照样没送到 |
///
/// ⇒ 两件事：
/// 1. RST 会不会出现在客户端，取决于夹具的**另一半**在不在 —— 同一个探针换一个配置
///    结论就翻，所以它不是稳定判据载体。`bytes_read` 在**三种**配置下都红 —— 用它。
/// 2. **别拿 OS 错误码认亲**：同一个根因，1 MiB 上给 10054、137 B 上给 10053。
///    谁拿「是不是 10054」当「是不是同一个 bug」的判据，就会在小请求上判错。
///
/// # 用法
///
/// ```rust,ignore
/// let srv = spawn_http(
///     "401 Unauthorized",
///     &[("WWW-Authenticate", &challenge)],
///     r#"{"error":"unauthorized"}"#,
/// );
/// srv.base // ⇒ "http://127.0.0.1:54321"
/// srv.bytes_read.load(..) // ⇒ 服务端真读到的请求字节数
/// ```
pub fn spawn_http(status: &str, headers: &[(&str, &str)], body: &str) -> FakeHttpServer {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("假 HTTP server bind 失败");
    let base = format!("http://{}", listener.local_addr().expect("拿不到端口"));

    // 进线程前先转成 owned —— `&str` 活不过 `thread::spawn`
    let status = status.to_string();
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let body = body.to_string();
    let bytes_read = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&bytes_read);

    std::thread::spawn(move || {
        for s in listener.incoming() {
            let Ok(mut s) = s else { break };
            // ① 读满请求（读不到也不报错 —— 目的只是让客户端写完，报错交给调用方的断言）
            let n = read_full_request(&mut s).unwrap_or(0);
            counter.store(n, Ordering::SeqCst);

            // ② 回
            let mut head = format!("HTTP/1.1 {status}\r\n");
            for (k, v) in &headers {
                head.push_str(k);
                head.push_str(": ");
                head.push_str(v);
                head.push_str("\r\n");
            }
            head.push_str(&format!(
                "Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            ));
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(body.as_bytes());
            let _ = s.flush();

            // ③ **防御性**：关连接前读空接收缓冲（缓冲里还有未读字节就 drop ⇒ 内核回 RST）。
            //
            //    ⚠️ **这一段当前没有任何判据覆盖** —— 2026-11-30 实测：整段删掉，
            //    legion-core 全部测试仍绿（exit 0）。原因是 `read_full_request` 已经按
            //    `Content-Length` 读满了，缓冲本来就是空的；两个调用方走 ureq 也都带
            //    Content-Length，永远触发不到这一支。
            //
            //    它真正保护的是 **chunked / 无 Content-Length** 的请求（那种情况
            //    `read_full_request` 不知道读到哪停，剩下的字节就落在这里）。
            //    所以：这是防御，不是「缺它就复发」。别把注释写得比证据硬。
            let _ = s.shutdown(std::net::Shutdown::Write);
            let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut sink = [0u8; 4096];
            while let Ok(n) = s.read(&mut sink) {
                if n == 0 {
                    break;
                }
            }
        }
    });

    FakeHttpServer { base, bytes_read }
}

/// 读到「请求头结束 + `Content-Length` 声明的体」为止，返回**共读了多少字节**。
///
/// ⚠️ 这就是 `#1242` 的**修法本体**：改成「read 一次」那些字节数会停在**第一个到达的量**
/// （实测：1 MiB 请求 → 96 或 8192，时序相关；拆成两段的 137 B 请求 → 91），本文件的
/// 测试当场红。
fn read_full_request(s: &mut std::net::TcpStream) -> std::io::Result<usize> {
    use std::io::Read;

    /// 护栏：正常 HTTP 头远小于这个。超了就当「不是我们要的请求」，不在这里报
    const HEAD_LIMIT: usize = 64 * 1024;
    const BODY_LIMIT: usize = 4 * 1024 * 1024;

    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];

    // ① 头：读到 `\r\n\r\n`
    let head_end = loop {
        let n = s.read(&mut chunk)?;
        if n == 0 {
            return Ok(buf.len()); // 对端先关了：把已读的算给他看
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_head_end(&buf) {
            break pos + 4;
        }
        if buf.len() > HEAD_LIMIT {
            return Ok(buf.len());
        }
    };

    // ② 体：按 `Content-Length` 读够
    let want = content_length(&buf[..head_end]).unwrap_or(0);
    if want > BODY_LIMIT {
        return Ok(buf.len());
    }
    let mut have = buf.len().saturating_sub(head_end);
    while have < want {
        let n = s.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        have += n;
    }
    Ok(head_end + have)
}

fn find_head_end(b: &[u8]) -> Option<usize> {
    b.windows(4).position(|w| w == b"\r\n\r\n")
}

fn content_length(head: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(head).ok()?;
    for line in text.lines() {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                return value.trim().parse().ok();
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ **同一个 prefix 两次 ⇒ 两个不同目录**。
    ///
    /// 这是本模块存在的**核心理由**（issue #339）：唯一性由随机后缀保证，
    /// `prefix` 只承担可读性。所以「两个测试碰巧起了同一个 tag」不会打架 ——
    /// 而旧的 `{tag}-{pid}` 模式在这种情况下**必撞**（#319 就是这么来的）。
    #[test]
    fn 同一个_prefix_不会撞() {
        let a = TestDir::new("same-prefix-");
        let b = TestDir::new("same-prefix-");
        assert_ne!(a.path(), b.path(), "两次应当拿到不同目录");
        assert!(a.exists() && b.exists());
    }

    /// ⭐ **drop 之后目录消失** —— 「不再堆 `%TEMP%`」这个收益就靠它。
    ///
    /// ⚠️ 这条不能靠「跑完去看 `%TEMP%`」验（那是外部观察，容易漏），
    /// 必须在测试里**直接断言**，否则将来有人把 Drop 去掉也没人拦得住。
    #[test]
    fn drop_之后目录被删掉() {
        let p = {
            let dir = TestDir::new("drop-check-");
            let p = dir.to_path_buf();
            assert!(p.exists(), "建出来就该在");
            p
        }; // `dir` 在这里 drop
        assert!(!p.exists(), "drop 之后目录该没了 —— 否则就是又堆起来了");
    }

    /// `Deref` 生效：能直接当 `Path` 用（这是「51 个调用点不用改」的前提）。
    #[test]
    fn deref_到_path() {
        let dir = TestDir::new("deref-check-");
        // `join` 来自 `Path`，不是 `TestDir` 自己的方法
        let child = dir.join("a").join("b");
        assert!(child.starts_with(dir.path()));
        // 传给要 `&Path` 的函数也行
        fn takes_path(_p: &Path) {}
        takes_path(&dir);
    }

    /// ⭐⭐ **假 server 必须把请求读满**（#1242）
    ///
    /// 判据载体是 [`FakeHttpServer::bytes_read`]：服务端从 socket 实际读到的字节数，
    /// 必须等于客户端发出的全部字节。旧实现（read 一次）在 1 MiB 请求上只读到
    /// **96 或 8192**（时序相关，两种都实测到）—— 当场红。
    ///
    /// ⚠️ 别把 8192 当成「错误值」改成 96：两者都会出现（连跑 6 次：96×4、8192×2）。
    /// 判据是「远小于全部」，不是某个具体数字。
    ///
    /// ⚠️ **不能用「写请求体收到 RST」当判据**：三种配置实测下来结论不一样
    /// （见模块文档那张表）—— 平台行为不能当判据，自己数。
    ///
    /// ⚠️ 这条只证明「大请求一次读不完」，**不证明** #1242 的真实形态（小请求被拆段）。
    /// 那个形态在 `分段请求_旧实现必红`。
    #[test]
    fn 假_server_会读_满_请求() {
        use std::io::{Read, Write};
        use std::sync::atomic::Ordering;

        let srv = spawn_http(
            "401 Unauthorized",
            &[("Content-Type", "application/json")],
            RESP_BODY,
        );
        let mut s = std::net::TcpStream::connect(srv.base.trim_start_matches("http://"))
            .expect("连不上假 server");

        // 体要大过服务端第一次 read 的粒度，也大过 socket 缓冲 —— 不然一次就读完了，测不出区别
        let body = "x".repeat(1 << 20);
        let head = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );

        s.write_all(head.as_bytes()).expect("写请求头");
        // ⚠️ 下面三句**故意不 expect**：真·旧实现（read 一次 + 不读空）下
        //    这里会拿到 RST（实测 `读响应 Err(10053)`），而那时候该说话的是
        //    下面那条字节断言 —— 红在夹具的 panic 上就没人看得见真正的原因。
        //    （2026-11-30 实测：加回 expect 后本测试在 :331 的夹具上 panic，
        //      `读到 96 / 共 1048672` 一个字也打不出来。）
        let body_write = s.write_all(body.as_bytes()).and_then(|_| s.flush());
        let mut resp = Vec::new();
        let resp_read = s.read_to_end(&mut resp);
        let text = String::from_utf8_lossy(&resp);

        // ⭐ 真正的判据（放最前）：服务端到底读走了多少字节
        let want = head.len() + body.len();
        let got = srv.bytes_read.load(Ordering::SeqCst);
        assert_eq!(
            got, want,
            "假 server 没读满请求：读到 {got} / 共 {want}（读到几十字节 = 只有头）；\
             写体结果 {body_write:?}；读响应结果 {resp_read:?}"
        );

        assert!(
            text.starts_with("HTTP/1.1 401"),
            "读满了请求却没拿到 401，实际头：{}",
            &text[..text.len().min(200)]
        );
        // 响应体也得完整送到（不能只靠「拿到了开头」）
        let Some(split) = text.find("\r\n\r\n") else {
            panic!(
                "响应里没有头体分隔符，实际：{}",
                &text[..text.len().min(200)]
            );
        };
        assert_eq!(
            &text[split + 4..],
            RESP_BODY,
            "响应的体对不上 —— 只送到了一半"
        );
    }

    /// ⭐⭐ **请求被拆成两个 TCP 段时，旧实现必红**（#1242 的真实故障形态）
    ///
    /// 上一条用的是「1 MiB 大 body」—— 它证明的是「体大到一次读不完」。
    /// 而 #1242 撞的是**小请求也被拆段**：客户端 write 头、被调度打断、再 write 体，
    /// 假 server 拿着头就回了并 close。
    ///
    /// 这条把「拆段」**确定性地造出来**（`set_nodelay` + 两次写之间 sleep），
    /// 不依赖负载、不依赖机器快慢 —— 所以它能在**单跑**时抓住旧实现。
    ///
    /// ⚠️ 为什么必须 `set_nodelay(true)`：Nagle 默认开着，小包会被攒着合并成大包，
    /// 于是「两次 write」到对端可能合成**一次** read —— 那正是旧实现单跑一直绿的原因。
    /// （这是解释，不是判据；判据只需要「头先到、体后到」这个前提成立，而 flush + sleep 保证了它。）
    #[test]
    fn 分段请求_旧实现必红() {
        use std::io::{Read, Write};
        use std::sync::atomic::Ordering;
        use std::time::Duration;

        let srv = spawn_http(
            "401 Unauthorized",
            &[("Content-Type", "application/json")],
            RESP_BODY,
        );
        let mut s = std::net::TcpStream::connect(srv.base.trim_start_matches("http://"))
            .expect("连不上假 server");
        s.set_nodelay(true).expect("关 Nagle");

        // body **小到一次 read 装得下** —— 这是关键：旧实现的失败不是「体太大」，
        // 而是它拿着头就往下走了。install / manager 那两条真实测试就是这个形状。
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#;
        let head = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );

        s.write_all(head.as_bytes()).expect("写请求头");
        s.flush().expect("flush 头");
        // ⭐ 这 50ms 就是「客户端被调度打断」的等价物：头已上线，体还没写。
        std::thread::sleep(Duration::from_millis(50));
        // 不 expect：旧实现下这里会拿到 RST，让断言去说，不在 panic 上归因。
        let body_write = s.write_all(body.as_bytes()).and_then(|_| s.flush());

        let mut resp = Vec::new();
        let resp_read = s.read_to_end(&mut resp);
        let text = String::from_utf8_lossy(&resp);

        let want = head.len() + body.len();
        let got = srv.bytes_read.load(Ordering::SeqCst);
        assert_eq!(
            got,
            want,
            "分段请求没读满：读到 {got} / 共 {want}（读到 {} = 只有头，说明拿着头就往下走了）；\
             写体结果 {body_write:?}；读响应结果 {resp_read:?}",
            head.len()
        );
        assert!(
            text.starts_with("HTTP/1.1 401"),
            "分段请求也得拿到 401，实际前 120 字节：{}",
            &text[..text.len().min(120)]
        );
    }

    /// 假 server 回的 401 体（测试自己也要用它做断言，所以提成常量）
    const RESP_BODY: &str = r#"{"error":"unauthorized"}"#;
}
