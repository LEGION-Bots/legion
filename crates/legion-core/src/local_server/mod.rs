//! ⭐ **本地 HTTP 服务** —— 平台能力，**不是** browser 模块的延伸。
//!
//! ## 为什么需要（v4 架构图 `docs/arch/v4-viewer-http.html`）
//!
//! Tauri 打包后**不是** web server（`frontendDist` 被嵌进二进制，走自定义协议）。
//! 但「外部浏览器窗口里跑**我们自己的页面**」这条路必须有 HTTP ——
//! 因为 `file://` 有三个死穴（都实测过）：
//!
//! | 问题 | 后果 |
//! |---|---|
//! | 构建产物用绝对路径 `/assets/…` | `file://` 下解析成文件系统根 ⇒ 404 |
//! | `file://` 的 origin 是 `null` | ES module / fetch 被拦 |
//! | 无法区分「哪一次打开」 | 没法做 token |
//!
//! ## 它服务谁（不止 viewer）
//!
//! | 用途 | 状态 |
//! |---|---|
//! | **viewer**（PDF / markdown 在外部窗口里渲染） | 当前需求 |
//! | ⭐ **内置 MCP app**（自己的 server + 自己的端口） | 将来 |
//!
//! 判据：**同一个能力被两处需要 ⇒ 它是平台能力**。
//! 而内置 MCP app 用"我们自己的 server 挂自己的端口"，比"打包一个独立 binary 侧载"
//! 多一道**反剽窃保险** —— 代码在我们的二进制里，不是个能被人拷走的文件。
//!
//! ## 安全（四层，缺一层就漏）
//!
//! 1. **绑 127.0.0.1** —— 挡局域网（不是"绑 0.0.0.0 再靠 token"）
//! 2. **token** —— 挡浏览器里的恶意网页**盲扫端口**
//! 3. **Origin / Host 校验** —— 挡 DNS rebinding
//! 4. **`Referrer-Policy: no-referrer`** —— 挡 token 经 Referer 漏给第三方
//!    （实测：默认策略 `strict-origin-when-cross-origin` 已经只发 origin 不发 query，
//!     这条是零成本保险）
//!
//! ## 分层
//!
//! ```text
//! mod.rs    ← 语义层：Server::start() / url_for() / 关掉
//! router.rs ← 路由表：一个 request 进来，决定给什么
//! auth.rs   ← token / Origin 校验（纯函数，可单测）
//! ```

pub mod auth;
pub mod llm_router;
pub mod router;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};

/// 一个跑起来的本地 server。
///
/// ⚠️ 端口是**随机找的空闲端口**（不固定）—— 因为固定端口会撞；
/// 反正 URL 是拼出来给浏览器的一次性地址，不需要稳定。
#[derive(Debug, Clone)]
pub struct Server {
    /// 实际监听端口
    pub port: u16,
    /// 一次性 token（每次启动都不同）
    pub token: String,
    stop: Arc<AtomicBool>,
}

/// 启动参数。
#[derive(Debug, Clone)]
pub struct ServerOptions {
    /// 静态资源从哪来。
    pub assets: AssetSource,
    /// ⭐ **LLM router 的上游**（#548）。
    ///
    /// `None` ⇒ `/v1/*` 整条路回 503（viewer 不靠它，测试也不起真上游）。
    ///
    /// ⚠️ **生产必须传** —— 漏传的后果是「agent 一句话都说不出」而且
    /// 报的是 503，不报「谁忘了配」，很难查。所以 `main.rs` 那里漏传要 warn。
    pub llm: Option<Arc<llm_router::LlmUpstream>>,
}

/// 内嵌资源的取用函数：`(路径) → Option<(字节, MIME)>`。
///
/// ⚠️ 为什么是闭包而不是直接依赖 tauri：
/// **core 不许依赖 tauri**（铁律）。宿主把 `app.asset_resolver().get()`
/// 包成这个形状传进来，core 只认"给我路径，还我字节"。
pub type AssetGetter = Arc<dyn Fn(&str) -> Option<(Vec<u8>, String)> + Send + Sync>;

/// 静态资源（viewer 页面）的来源 —— **dev 和 prod 走的不是同一条路**。
#[derive(Clone)]
pub enum AssetSource {
    /// **dev**：前端在 vite 上跑（1420），我们只提供 API。
    ///
    /// ⭐ 好处：白嫖 HMR —— 改 viewer 立刻生效。
    Vite {
        /// 允许的源（CORS 白名单），如 `http://localhost:1420`
        origin: String,
    },
    /// **prod**：从 Tauri 内嵌资源读（`app.asset_resolver()`）。
    ///
    /// ⚠️ 这个结构故意是「拿一个路径，返回字节」的闭包，
    /// 而不是直接依赖 tauri —— **core 不许依赖 tauri**。
    /// 由宿主把 `asset_resolver().get()` 包成这个形状传进来。
    Embedded(AssetGetter),
}

impl std::fmt::Debug for AssetSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Vite { origin } => f.debug_struct("Vite").field("origin", origin).finish(),
            Self::Embedded(_) => f.write_str("Embedded(<resolver>)"),
        }
    }
}

/// **探测一个 origin 上是否有服务在跑**（dev 模式判断 vite 在不在）。
///
/// # 为什么需要（2026-11-05 真实踩到的）
///
/// 原来的接线是：
///
/// ```text
/// if cfg!(debug_assertions) { Vite { origin: "http://localhost:1420" } }
/// else                       { Embedded(...) }
/// ```
///
/// **它假设了「debug 构建 == 开发环境」**，而这两件事是独立的：
///
/// | | 是什么 |
/// |---|---|
/// | `debug_assertions` | 只是关了编译优化 |
/// | 开发环境 | 有 vite dev server 在 1420 跑 |
///
/// ⇒ 「debug 构建 + 生产环境」这个组合一旦出现（把 debug 包 `cp` 进
/// `/Applications` 就是这么用的），Vite 分支会给出一个**跳板页**，
/// 把用户浏览器重定向到 `http://localhost:1420/...` —— 而那里没人接。
///
/// 用户看到的是「打不开的页面」，而 `legion_show` 照样返回
/// `{"showing": true}` —— **静默失效**，agent 完全不知道坏了。
///
/// # 判据
///
/// **让「假设失效」有一个明确的行为，而不是跳到一个空地址。**
///
/// ⇒ 探测一次，不可达就降级到 [`AssetSource::Embedded`]。
///
/// # 超时
///
/// 200ms，而且只探一次（启动路径上，不能拖慢启动）。
/// 判据：**vite 在本机，正常响应是毫秒级**；200ms 没回来说明它没在跑，
/// 或者卡死了 —— 两种情况都该降级。
pub fn origin_reachable(origin: &str) -> bool {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_millis(200)))
        .build();
    let agent: ureq::Agent = config.into();
    // ⚠️ 状态码**无所谓** —— 只要 TCP 连上并且回了 HTTP，就说明有服务在。
    //    vite 对根路径可能回 404，那也算「活着」。
    match agent.get(origin).call() {
        Ok(_) => true,
        // ⚠️ `call()` 对 4xx/5xx 也返回 Err —— 但**有状态码就说明有服务**。
        //    只有连不上（无状态码）才算不可达。
        Err(ureq::Error::StatusCode(_)) => true,
        Err(_) => false,
    }
}

impl Server {
    /// ⭐ 起一个 server。
    ///
    /// 返回的 [`Server`] 被 drop 时不会自动停 —— 调 [`Server::stop`]。
    pub fn start(opts: ServerOptions) -> std::io::Result<Self> {
        let token = auth::new_token();
        let stop = Arc::new(AtomicBool::new(false));

        let addr = SocketAddr::from(([127, 0, 0, 1], 0)); // 0 = 让系统挑空闲端口
        let server = tiny_http::Server::http(addr)
            .map_err(|e| std::io::Error::other(format!("起 HTTP server 失败：{e}")))?;

        let port = server
            .server_addr()
            .to_ip()
            .map(|a| a.port())
            .ok_or_else(|| std::io::Error::other("拿不到端口"))?;

        let ctx = Arc::new(router::Ctx {
            token: token.clone(),
            assets: opts.assets,
            port,
            llm: opts.llm,
        });

        let stop2 = stop.clone();
        let handle: JoinHandle<()> = std::thread::spawn(move || {
            // ⚠️ 阻塞循环：`recv()` 会卡住等请求。
            //    用 `timeout` 版本才能周期性检查 stop（否则停不下来）。
            while !stop2.load(Ordering::Relaxed) {
                match server.recv_timeout(std::time::Duration::from_millis(200)) {
                    Ok(Some(req)) => router::handle(req, &ctx),
                    Ok(None) => {} // 超时，继续转
                    Err(_) => break,
                }
            }
        });

        // 线程句柄不 join（server 要活得跟进程一样久）；stop 靠原子标志。
        std::mem::forget(handle);

        Ok(Self { port, token, stop })
    }

    /// 这个 server 的基地址。
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// ⭐ 拼一个**带 token** 的页面地址（给浏览器打开用）。
    ///
    /// `path` 是要展示的文件（绝对路径）。
    pub fn url_for(&self, path: &str) -> String {
        // ⚠️ 路由用 `/doc` 而不是 `/view` —— 项目根目录已经有一个
        //    `view.html`（MCP App 试验台），vite dev server 会把 `/view`
        //    解析到它（实测：打开的确实是那个试验台页面，不是我们的 viewer）。
        format!(
            "{}/doc?file={}&token={}",
            self.base_url(),
            urlencode(path),
            self.token
        )
    }

    /// 停掉（幂等）。
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// 极简 URL 编码（只处理路径里会出现的字符）。
///
/// ⚠️ 不用 `url` crate：我们只需要"把路径塞进 query"这一件事，
/// 引入一整个 URL 解析库不划算（判据：依赖没解决我们自己解决不了的问题）。
fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ─────────────────────── 全局单例 ───────────────────────

/// 进程内唯一的 server 实例。
///
/// ## 为什么是单例
///
/// `legion_show` 每次打开文档都要一个 URL ⇒ **不能每次起一个 server**
/// （端口会泄漏、线程会堆积）。起一次，之后只拼 URL。
///
/// ⚠️ 生命周期跟着进程（不起停）—— 一个本地 HTTP server 的开销可以忽略，
/// 而"起了又停"会引入"这次怎么没起来"的状态机，不值。
static SERVER: std::sync::OnceLock<Server> = std::sync::OnceLock::new();

/// 初始化（宿主在启动时调一次）。
///
/// 重复调用是安全的（第二次直接返回已有的）。
pub fn init(opts: ServerOptions) -> std::io::Result<()> {
    if SERVER.get().is_some() {
        return Ok(());
    }
    let srv = Server::start(opts)?;
    let _ = SERVER.set(srv);
    Ok(())
}

/// 已经起好的 server（`None` = 还没 `init`）。
pub fn global() -> Option<&'static Server> {
    SERVER.get()
}

/// 给一份文件拼 URL（server 没起来 ⇒ `None`）。
pub fn url_for(path: &str) -> Option<String> {
    global().map(|s| s.url_for(path))
}

/// 文档信息（给 viewer 用）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DocMeta {
    pub path: String,
    pub name: String,
    /// `pdf` / `md` / `other`
    pub kind: String,
    /// PDF 页数（md / 其他 = 0）—— viewer 用它决定要不要建页面容器
    pub pages: u32,
    pub size: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urlencode_keeps_slashes_and_escapes_spaces() {
        assert_eq!(urlencode("/tmp/a.pdf"), "/tmp/a.pdf");
        assert_eq!(urlencode("/tmp/my report.md"), "/tmp/my%20report.md");
        assert_eq!(urlencode("/tmp/中文.pdf"), "/tmp/%E4%B8%AD%E6%96%87.pdf");
    }

    #[test]
    fn token_is_random_and_long_enough() {
        let a = auth::new_token();
        let b = auth::new_token();
        assert_ne!(a, b, "两次生成不该一样");
        assert_eq!(a.len(), 16, "16 个 hex 字符 = 64 bit");
    }

    // ---------- origin_reachable（2026-11-05）----------

    /// ⭐ 没服务在跑的端口 → false。
    ///
    /// 用 1 号端口（基本确定没人监听）而不是 1420 —— **测试不该依赖开发机上
    /// vite 有没有开**，那会让同一条测试在两个人机器上结果不同。
    #[test]
    fn origin_reachable_is_false_for_dead_port() {
        // 先确认这个端口真的没人监听，否则这条测试本身没意义
        let dead = std::net::TcpListener::bind("127.0.0.1:1");
        if dead.is_ok() {
            // 万一能绑上（root 环境）就跳过 —— 别让测试变成环境依赖
            eprintln!("[skip] 127.0.0.1:1 居然能绑上，跳过着一条");
            return;
        }
        assert!(
            !origin_reachable("http://127.0.0.1:1"),
            "1 号端口没服务，应该判不可达"
        );
    }

    /// ⭐ 有服务在跑（哪怕是 4xx）→ true。
    ///
    /// **判据：只看「有没有人接」，不看「回什么内容」。**
    /// vite 对根路径可能回 404，但它是活着的 —— 该走 Vite 分支。
    #[test]
    fn origin_reachable_is_true_for_any_http_server() {
        use std::io::{Read, Write};

        // 起一个只会回 404 的最小 server —— 模拟「vite 活着但对这个路径没内容」
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑不了端口");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });

        assert!(
            origin_reachable(&format!("http://127.0.0.1:{port}")),
            "回 404 也是「有服务」，必须判可达"
        );
    }

    /// 探测必须**快** —— 它在启动路径上，不能因为对方不回就卡住。
    #[test]
    fn origin_reachable_does_not_hang_on_silent_server() {
        // 一个只 accept 但**永不回响应**的 server
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑不了端口");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((_stream, _)) = listener.accept() {
                // 什么都不做，保持连接
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
        });

        let t = std::time::Instant::now();
        let _ = origin_reachable(&format!("http://127.0.0.1:{port}"));
        let elapsed = t.elapsed();

        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "探测卡了 {elapsed:?} —— 启动路径上不能这样"
        );
    }
}
