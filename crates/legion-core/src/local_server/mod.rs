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
//! ## 它服务谁
//!
//! | 用途 | 状态 |
//! |---|---|
//! | **viewer**（PDF / markdown 在外部窗口里渲染） | 当前需求 |
//!
//! 判据：**同一个能力被多处需要 ⇒ 它是平台能力**。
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
pub mod cast;
pub mod llm_router;
/// ⭐ 逻辑名 → 真模型 + effort 的路由表（#548 第 2 步）。
///
/// ⚠️ 单独一个模块而不是塞进 `llm_router`：它是**纯数据 + 纯函数**
///（不碰 HTTP、不碰网络），而 `llm_router` 是 I/O。混在一起的话，
/// 「提炼一定是 low」那条判据就得靠读 HTTP 处理代码才能验。
pub mod model_routes;
pub mod router;
pub mod usage_ledger;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};

/// 一个跑起来的本地 server。
///
/// ⚠️ 端口是**随机找的空闲端口**（不固定）—— 因为固定端口会撞；
/// 反正 URL 是拼出来给浏览器的一次性地址，不需要稳定。
#[derive(Debug, Clone)]
pub struct Server {
    /// Phase2 · MJPEG 投屏帧源注册表。ides 建好 CastSession 后注册进来，
    /// 帧泵按 session 取；Server 与 Ctx 共享同一份（CastRegistry 内部是 Arc）。
    cast: cast::CastRegistry,
    /// 实际监听端口
    pub port: u16,
    /// 一次性 token（每次启动都不同）
    pub token: String,
    stop: Arc<AtomicBool>,
    /// ⭐ LLM router 的上游配置（#548 第 2 步）。
    ///
    /// ## ⚠️ 为什么 `Server` 要存它
    ///
    /// 因为 agent 侧的 `ChatClient` 需要知道两件事：
    ///
    /// | 要什么 | 从哪拿 |
    /// |---|---|
    /// | 指到哪（`127.0.0.1:<port>/v1`） | 本结构体的 `port` |
    /// | 带什么 key（虚拟 token，**不是真 key**） | 这里的 `inbound_token` |
    ///
    /// 两样都在 `LlmUpstream` 里或能从它算出来 ⇒ 存一份 `Arc`（克隆很便宜）。
    ///
    /// ⚠️ **不存的话**，`build_llm` 就只能直连上游拿真 key ——
    /// 那等于 agent 手里攥着上游凭据，而且逻辑名没人改写。
    llm: Option<Arc<llm_router::LlmUpstream>>,
    /// ⭐ 用量账本（#1593）—— router 记账、宿主 Done 汇总共用**同一个**实例。
    usage: Arc<usage_ledger::UsageLedger>,
}

/// agent 侧的 `ChatClient` 该怎么配 —— **只有这两个字段**。
///
/// ⚠️ 名字里不要出现 `key` / `credential` 这类词：这不是凭据，
/// 是「本机 router 的一次性入场券」。叫它凭据会让人以为能存起来复用。
#[derive(Debug, Clone)]
pub struct LlmEndpoint {
    /// `http://127.0.0.1:<port>/v1` ——
    ///
    /// ⚠️ **带 `/v1`**。`ChatClient` 会在它后面拼 `/chat/completions`，
    /// 而 router 的 `owns()` 只认 `/v1/*` 开头 ⇒ 少一个 `/v1` 就 404。
    pub base_url: String,
    /// 本机 router 的虚拟 token。
    ///
    /// ⚠️ **它只能访问 127.0.0.1 上一个进程内端口** —— 拿到也没用，
    /// 也不能换成上游的真 key。这正是「凭据是物业的，不是房间的」的落地。
    pub api_key: String,
}

impl Server {
    /// ⭐⭐ **把凭据同步进 router**（#622）—— 登录成功后调。
    ///
    /// # ⚠️⚠️ 为什么需要它（「倒反天罡」的那一半）
    ///
    /// router 是**启动时**建的，而 dgc 的凭据要**登录后**才拿得到。
    /// 首次安装的用户启动那一刻必然没登录 ⇒ 建出来是空表。
    ///
    /// 以前没有任何人在登录后往里填 ⇒ 现象是
    /// `[models] 拉到了默认模型 ...，但没起 router ⇒ 不填`。
    ///
    /// ⇒ 现在：启动建空壳，**登录成功后再填**。
    ///
    /// # 返回
    ///
    /// provider 条数。`0` 意味着表是空的（用户没登录、也没配 custom）——
    /// 那不是错误，只是 `/v1/*` 现在回 503。
    ///
    /// # ⚠️ 没起 server 时返回 0 而不是错
    ///
    /// viewer 模式 / 测试里没有 router，那时「往上填 provider」这件事不适用。
    pub fn sync_llm_providers(&self, sources: &[crate::model_catalog::ProviderSource]) -> usize {
        let Some(up) = self.llm.as_deref() else {
            return 0;
        };
        up.sync_providers(sources)
    }

    // ⚠️ **`set_default_model` / `clear_default_model` 已删**（#648）。
    //
    // 它们做的事是「把平台默认模型填进路由表 / 登出时清掉」。路由表里
    // `default_model` 这个字段没了 ⇒ 这两个方法没有意义了。
    //
    // 「用哪个模型」现在的唯一来源是 `legion.toml`（经 `load_from_profiles` 搬进表）。
    // 平台默认模型仍然存在，但它的用途变成了**建 agent / 迁移时写进配置**
    // （`model_refresh::pick_default_model`），不再进 router。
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

// ───────────────────── 并发闸门（#992）─────────────────────

/// 同时在飞的请求上限（#992）。
///
/// ## ⚠️ 为什么必须有个上限
///
/// 主循环原来是**串行**的：`router::handle` 直接在 accept 线程上跑完才转下一圈。
/// 上游（真模型网关）一条要 1s，5 个并发请求就要 5s —— #992 实测 5032ms。
/// 改成每请求一个线程能治这个，但**裸 spawn 是另一种病**：
/// 上游挂死时「来多少请求就起多少线程」，而这条是所有对话和提炼的必经之路。
///
/// ## 超限时为什么**排队**而不是回 503
///
/// 排队就是**改动前的行为**（1 个名额的排队 ≡ 串行），所以这条路径不引入任何
/// 新的拒绝语义 —— 调用方看到的东西跟以前一模一样，只是等待时间变短了。
/// 回 503 的话调用方会读到「服务异常」，而真相是「上游慢」；
/// 猜错原因比慢更难查。
///
/// ## 16 是怎么来的
///
/// **不是**按实测并发峰值算的（本地单用户，峰值是个位数）。
/// 是给流式留余量：一条 SSE 会占住名额好几秒，一个对话窗口一条。
/// 宁可比峰值宽，也不要在「开了几个窗口」时莫名其妙地排队。
const MAX_IN_FLIGHT: usize = 16;

/// 在飞请求的有界闸门 —— 满 [`MAX_IN_FLIGHT`] 时 [`Gate::acquire`] 阻塞。
struct Gate {
    /// 当前在飞数（只由本结构体加减）。
    in_flight: Mutex<usize>,
    /// 有人归还名额时唤醒一个等待者。
    freed: Condvar,
}

/// 一个名额 —— **drop 就归还**，线程 panic 也走同一条路。
struct Permit {
    gate: Arc<Gate>,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            in_flight: Mutex::new(0),
            freed: Condvar::new(),
        })
    }

    /// 等到有名额为止，然后占一个。
    ///
    /// ⚠️ 锁 poisoning 用 `into_inner` 忽略：这里唯一的共享状态就是那个计数，
    /// 持锁者 panic 时计数**没有变坏**（加是一行 `*n += 1`，减在 `Drop` 里）。
    /// 而把 poison 传染给后来人，会让「一个请求炸了 ⇒ server 从此不接请求」。
    fn acquire(self: &Arc<Self>) -> Permit {
        let mut n = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        while *n >= MAX_IN_FLIGHT {
            n = self.freed.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
        Permit {
            gate: Arc::clone(self),
        }
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut n = self
            .gate
            .in_flight
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *n -= 1;
        // ⚠️ 放一个名额只叫醒一个 —— `notify_all` 会让 N 个等待者同时抢同一把锁再睡回去。
        self.gate.freed.notify_one();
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

        // ⚠️ 先 clone 一份给 agent 侧用 —— 下面的 `opts.llm` 会被 move 进 `Ctx`。
        //    `Arc` clone 只是加一个引用计数，不复制里面的表。
        let llm_for_agents = opts.llm.clone();

        let cast = cast::CastRegistry::new();
        // ⭐ 用量账本（#1593）：全局的优先（`init` 里建过、宿主 Done 汇总用的是同一个），
        //    没有就自己建一个（测试直接 `Server::start` 的情况）。
        let usage = match usage_ledger::global() {
            Some(l) => Arc::clone(l),
            None => Arc::new(usage_ledger::UsageLedger::new(&default_data_root())),
        };
        let ctx = Arc::new(router::Ctx {
            token: token.clone(),
            assets: opts.assets,
            port,
            llm: opts.llm,
            cast: cast.clone(),
            usage: Arc::clone(&usage),
        });

        let stop2 = stop.clone();
        let handle: JoinHandle<()> = std::thread::spawn(move || {
            let gate = Gate::new();
            // ⚠️ 阻塞循环：`recv()` 会卡住等请求。
            //    用 `timeout` 版本才能周期性检查 stop（否则停不下来）。
            while !stop2.load(Ordering::Relaxed) {
                match server.recv_timeout(std::time::Duration::from_millis(200)) {
                    // ⭐ 每个请求一条线程（#992）—— 之前是原地 `router::handle(req, &ctx)`，
                    //    一条慢上游会把所有请求（含 viewer 的静态资源）卡在后面排队。
                    //
                    // ⚠️ **先占名额再起线程**：满了就在这里等，所以线程数不会超过
                    //    `MAX_IN_FLIGHT`。反过来（先 spawn 再等）等于没有上限。
                    Ok(Some(req)) => {
                        let permit = gate.acquire();
                        let ctx = Arc::clone(&ctx);
                        if let Err(e) = std::thread::Builder::new()
                            .name("legion-http".to_string())
                            .spawn(move || {
                                // 名额活到 `handle` 结束（panic 也算 —— `Drop` 兜住）。
                                let _permit = permit;
                                router::handle(req, &ctx);
                            })
                        {
                            // 起不来只可能是资源耗尽。**这正是 `MAX_IN_FLIGHT` 要防的那件事**，
                            // 所以必须说一声，不能静默丢。
                            // `req` 已随闭包被丢弃 ⇒ 连接会关，客户端看到空响应，
                            // 不会干等到超时；`permit` 同路归还。
                            eprintln!("[local_server] 起不了请求线程：{e}");
                        }
                    }
                    Ok(None) => {} // 超时，继续转
                    Err(_) => break,
                }
            }
        });

        // 线程句柄不 join（server 要活得跟进程一样久）；stop 靠原子标志。
        std::mem::forget(handle);

        Ok(Self {
            cast,
            port,
            token,
            stop,
            llm: llm_for_agents,
            usage,
        })
    }

    /// 路由表（**给测试和壳的配置代码用**）。
    ///
    /// ## ⚠️ 为什么开这个口子
    ///
    /// 「改配置下一轮就生效」这条判据**必须能被验**。
    /// 不让拿表，就只能间接通过「改磁盘上的 legion.toml + 重读」来验 ——
    /// 那条链太长了，挂了你不知道是表没更新、文件没读对、还是改写没生效。
    ///
    /// 开个 `Arc` 出去，测试可以一行 `set` 进去然后发请求。
    /// 壳里将来做模型选择器也是同一条路。
    /// ⭐ 用量账本（#1593）。给测试断言「router 真的记了一条」用。
    pub fn usage(&self) -> &usage_ledger::UsageLedger {
        &self.usage
    }

    pub fn routes(&self) -> Option<Arc<model_routes::RouteTable>> {
        self.llm.as_ref().map(|u| Arc::clone(&u.routes))
    }

    /// ⭐ **agent 侧的 LLM client 该指向哪里**（#548 第 2 步）。
    ///
    /// 返回 `None` 的两种情况，都不该当成错误：
    ///
    /// | 情况 | 该怎么做 |
    /// |---|---|
    /// | 这是测试（根本没起 server） | 退回直连上游 —— 测试不该依赖 router |
    /// | 起了 server 但没配 `llm`（只当 viewer 用） | 同上 |
    ///
    /// ## ⚠️ 为什么不在 `Ctx` 上开个口子
    ///
    /// `Ctx` 是**请求处理侧**的东西（token / assets / port）。
    /// agent 侧要的是「我该连哪」——两件事方向相反，
    /// 混在一个结构里会让「谁能读什么」糊掉。
    pub fn llm_endpoint(&self) -> Option<LlmEndpoint> {
        let up = self.llm.as_deref()?;
        // ⚠️ 不完整就不给 —— 给了就是一个注定 401 的地址，
        //    而报错会是「unauthorized」，完全看不出「是没配」。（同 `is_configured`）
        if !up.is_configured() {
            return None;
        }
        Some(LlmEndpoint {
            // ⚠️ 带 `/v1`：`ChatClient` 会在后面拼 `/chat/completions`，
            //    而 router 的 `owns()` 只认 `/v1/*`。
            base_url: format!("http://127.0.0.1:{}/v1", self.port),
            api_key: up.inbound_token.clone(),
        })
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

    // ── Phase2 · MJPEG 投屏帧源注册（ides 建好 CastSession 后调）──

    /// 注册一个帧源（同名覆盖）。ides 的 cast_start 用。
    pub fn register_frame_source(&self, session: &str, source: Arc<dyn cast::FrameSource>) {
        self.cast.register(session, source);
    }

    /// 停一个帧源但保留登记（cast_close）。帧泵下一轮退出，名额归还。
    pub fn stop_frame_source(&self, session: &str) {
        self.cast.stop(session);
    }

    /// 注销一个帧源（viewer 彻底关闭）。
    pub fn unregister_frame_source(&self, session: &str) {
        self.cast.unregister(session);
    }

    /// 拼一个**带 token** 的 MJPEG 投屏 URL（给 `<img src>` 用）。
    pub fn cast_url(&self, session: &str) -> String {
        format!(
            "{}/api/cast?session={}&token={}",
            self.base_url(),
            urlencode(session),
            self.token
        )
    }

    /// 取帧源注册表（ides 的 CastSession adapter 内部若要二次取用）。
    pub fn frame_registry(&self) -> &cast::CastRegistry {
        &self.cast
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

/// 数据根（`~/.legion` 那种）= `<root>/providers.toml` 的父目录。
///
/// ⚠️ 走 `Roots::providers()` 而不是读私有字段 —— 跟 `providers.rs` 里同一个拼法。
fn default_data_root() -> std::path::PathBuf {
    crate::Roots::detect()
        .providers()
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// 初始化（宿主在启动时调一次）。
///
/// 重复调用是安全的（第二次直接返回已有的）。
pub fn init(opts: ServerOptions) -> std::io::Result<()> {
    if SERVER.get().is_some() {
        return Ok(());
    }
    // ⭐ 用量账本：全局单例（跟 SERVER 同款）。不碰网络 —— 价表先取本地缓存 / 内嵌快照；
    //    新鲜价表的拉取由宿主在后台线程调 `usage_ledger::spawn_price_refresh()`。
    usage_ledger::init_global(&default_data_root());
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
