//! ⭐ **浏览器能力** —— 定位系统 Chromium 系浏览器、拉起独立窗口、等 CDP 就绪。
//!
//! ## 为什么这是一个「平台能力」而不是某个 tool 的私事
//!
//! 至少三类场景要用它：
//!
//! | 场景 | 用什么 |
//! |---|---|
//! | 把 HTML 报告展示给用户（无地址栏的干净窗口） | `--app` 模式 |
//! | 让 agent 驱动一个真浏览器（点、读、截图） | CDP |
//! | 打开 PDF 让用户自己看/标注 | `--app` 或普通窗口 |
//!
//! ⇒ 每个 tool 各写一遍 = 浏览器发现逻辑要维护 N 份，而且**每家都漏一样东西**
//!   （漏 `--user-data-dir` ⇒ CDP 连不上；漏 `--no-first-run` ⇒ 弹欢迎页）。
//!
//! ## ⚠️ 两个必须踩对的地方（都是「不报错、只是连不上」）
//!
//! 1. **必须给独立的 `--user-data-dir`**。
//!    用户默认 profile 已经被他自己的浏览器占用时，Chrome/Edge **会忽略**
//!    `--remote-debugging-port`（新进程直接并入已有实例）⇒ 端口永远不通。
//!    用临时目录既解决这个问题，又保证**不碰用户的浏览器配置**。
//! 2. **浏览器发现不要自己写**。交给 `browser-locations-core`
//!    （环境变量 → well-known 安装路径 → PATH 兜底，多平台）。
//!    ⚠️ **只挑 Chromium 系** —— Firefox / Safari 不支持 CDP。
//!
//! ## 分层
//!
//! ```text
//! mod.rs       ← 语义层：locate() / open()  ← 调用方只用这两个
//! launch.rs    ← 实现层：进程启动 + CDP 探测
//! registry.rs  ← 进程登记：防僵尸 / 防孤儿（退出时清理）
//! ```

/// ⭐ CDP 的 WebSocket 客户端（#189 —— agent 自己驱动浏览器的「发命令」这半边）。
pub mod cdp;
pub mod launch;
/// ⭐ **CDP 端口的落盘与校验**（issue #420）—— 给脚本一个不靠猜的出口。
pub mod portfile;
/// ⭐ **回收孤儿** —— 我们起的、但起它们的那次 legion 已经死了的进程。
pub mod reclaim;
/// ⭐ 我们 spawn 的浏览器进程的登记表（防僵尸 / 防孤儿）。
pub mod registry;

/// ⭐ **跨进程**的浏览器测试互斥（#697）。
///
/// `cargo test --workspace` 会**并行起多个 test binary**，而进程内的锁
/// （[`TEST_SERIAL`] / `browser_tool.rs` 的 `browser_lock()`）全都只管
/// **自己那个进程** ⇒ 两个 binary 会同时去抢 `9333..9433`。
/// 实测（2026-11-20）`browser_tool` ∥ `cdp` 并发 3 轮，**2 轮红**。
///
/// ⚠️ **只给测试用** —— `#[doc(hidden)]` + 名字带 `test` 是刻意的，
///    生产代码不该调它（它做的是「占一个固定端口」，跟产品行为无关）。
#[doc(hidden)]
pub mod test_lock;

/// ⚠️ **浏览器测试的全局串行锁**（2026-11-11，#385）。
///
/// `registry` 是**进程内全局表** —— 并行跑的测试会互相清空 / 互相
/// `close_by_port`，症状是「单跑绿、全量红」。
///
/// 原来是 `registry_tests` 里一把私有锁，只串行化了 registry 自己的用例；
/// 但 `launch` 的用例也会 `open()` → `register()`，所以**必须两边共用一把**，
/// 否则等于没锁（#385 加用例时当场撞到：`close_by_port_only_affects_that_one`
/// 期望剩 1 条，实际 3 条）。
#[cfg(test)]
pub(crate) static TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// ⚠️ **静态闸门**：碰进程表的测试必须拿 [`TEST_SERIAL`]（#801）。
///
/// 上面那把锁是**纪律**，没人检查新用例有没有拿；`launch.rs` 里 16 条 `#[test]`
/// 曾经只有 4 处拿锁，漏的那条让 CI 连红两次。这条闸门把纪律变成**能红的东西**。
#[cfg(test)]
#[path = "lint_tests.rs"]
mod lint_tests;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 一个可用的浏览器。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserSpec {
    /// 显示名（`Edge` / `Chrome` / …）
    pub name: String,
    /// 可执行文件绝对路径
    pub path: PathBuf,
}

/// 打开浏览器的选项。
#[derive(Debug, Clone)]
pub struct OpenOptions {
    /// 要打开的目标：**URL 或本地文件路径**（本地路径会自动转 `file://`）
    pub target: String,
    /// 相对路径的基准目录（`None` ⇒ 进程 cwd，即 `#846` 之前的旧行为）。
    ///
    /// ⭐ **为什么要这个字段**：`read` / `write` / `bash` 的「家」是
    /// `workspace/<agent>`，而 `browser` 以前用 **进程 cwd** ⇒ 同一个相对路径
    /// 在两个入口指向不同地方（#846）。字段本身解决不了，要由装配层
    /// （`tools.rs`）填上 `Roots::workspace(agent)`。
    ///
    /// ⚠️ `None` 不是「出错」，是「按旧行为」 —— 保持非 agent 调用方
    /// （`examples/browser.rs`、探针）不用改。
    pub base_dir: Option<PathBuf>,
    /// ⭐ `true` = `--app=` 无边框应用窗口（没有地址栏/标签栏/工具栏）。
    ///
    /// | 用什么 | 什么时候 |
    /// |---|---|
    /// | `true` | 展示产物（报告 / 文档）—— 用户看到的只有内容本身 |
    /// | `false` | 需要用户能导航（点链接跳走、开新标签） |
    pub app_mode: bool,
    /// ⭐ **无头模式**（`--headless=new`）—— 不开窗口，只走 CDP。
    ///
    /// ## 为什么默认是 `true`（2026-11-10，煊）
    ///
    /// > 「咱的 browser use 可不可以用 headless 启动……别每次挡着我。」
    ///
    /// agent 调浏览器是**干活**，不是给人看 —— 每开一次就弹一个窗口挡住桌子，
    /// 一整天下来完全没法工作。
    ///
    /// ## ⚠️ 跟 `app_mode` 的关系：**二者互斥**
    ///
    /// `--app=` 是「无地址栏的应用窗口」—— 它预设了**有窗口**。headless 下没有
    /// 窗口，两个参数一起给没有意义（实测有风险起不来）。
    ///
    /// ⇒ `launch.rs` 里：`headless == true` 时**跳过 `--app=`**。
    ///
    /// ## ⚠️ `legion_show` **必须**保持有头
    ///
    /// 它存在的目的就是**给人看文档**。那个走的是另一条路
    /// （`document/mod.rs` + `main.rs`），不经过 `browser_tool.rs`，
    /// 所以改这里的默认值**不会误伤它**。
    pub headless: bool,
    /// 窗口尺寸（`app_mode` 下才有意义；`None` = 用浏览器默认）
    pub window: Option<(u32, u32)>,
    /// CDP 端口。`None` = 自动找空闲（从 9333 起扫）
    pub cdp_port: Option<u16>,
    /// 用户数据目录。`None` = 建一个临时目录（**推荐**，见模块注释的坑 1）
    pub profile: Option<PathBuf>,
}

impl OpenOptions {
    /// 打开一个本地文件（`--app` 窗口，适合展示产物）。
    ///
    /// ⚠️ `app_mode: true` 意味着**要给人看** ⇒ `headless: false`。
    /// （`--app=` 和 `--headless` 互斥，一起给没有意义。）
    pub fn app(path: impl AsRef<Path>) -> Self {
        Self {
            target: path.as_ref().to_string_lossy().to_string(),
            app_mode: true,
            headless: false,
            window: None,
            cdp_port: None,
            profile: None,
            base_dir: None,
        }
    }

    /// 打开一个 URL（普通窗口，用户可以导航）。
    ///
    /// ⚠️ 这里**不是** `browser_tool` 的路径：那个会显式把 `headless` 设成
    /// 它想要的（默认无头）。这个构造器是「开个普通窗口」的老语义。
    pub fn url(url: impl Into<String>) -> Self {
        Self {
            target: url.into(),
            app_mode: false,
            headless: false,
            window: None,
            cdp_port: None,
            profile: None,
            base_dir: None,
        }
    }

    /// ⭐ **无头打开一个 URL** —— agent 干活用的那条路。
    ///
    /// 不开窗口，只走 CDP（`snapshot` / `eval` / `click` / `screenshot` 全都照常）。
    ///
    /// 实现见 [`Self::url`]，只是把 `headless` 打开 —— 判据：
    /// **“要不要打扰人”是一个独立的旋钮，不跟“打开什么”绑在一起。**
    pub fn headless_url(url: impl Into<String>) -> Self {
        Self {
            target: url.into(),
            app_mode: false,
            headless: true,
            window: None,
            cdp_port: None,
            profile: None,
            base_dir: None,
        }
    }

    pub fn window_size(mut self, w: u32, h: u32) -> Self {
        self.window = Some((w, h));
        self
    }
}

/// 一个已经起来的浏览器。
///
/// ⚠️ **它不会因为被 drop 而退出** —— 进程在后台独立运行。
/// 要关掉它，调 [`OpenedBrowser::close`]。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
// ⚠️ camelCase：前端契约（`contract.ts`）用的就是 camelCase，
//    Tauri 的 IPC 参数名会自动转，但**返回值里的字段名不会**（serde 直接序列化）。
#[serde(rename_all = "camelCase")]
pub struct OpenedBrowser {
    pub browser: BrowserSpec,
    /// CDP 端口（已确认就绪）
    pub cdp_port: u16,
    /// 这次用的用户数据目录
    pub profile: PathBuf,
    /// ⚠️ `true` = profile 是我们建的临时目录 ⇒ [`close`] 时一并删掉
    /// （否则反复打开会一直往 /tmp 堆临时目录）
    pub temp_profile: bool,
    /// 进程 id
    pub pid: u32,
    /// 实际打开的 URL（本地路径已转成 `file://`）
    pub url: String,
    /// ⭐ **这次 open 顺手回收掉的孤儿 pid**（`None` = 没回收任何东西）。
    ///
    /// ## 为什么要把它透出来而不只是打日志
    ///
    /// 「关闭留痕」是这个模块反复踩到的坑：**agent 不知道发生过什么，就会自己编一个解释**。
    /// 没这条的话，agent 可能以为「上次失败是我自己程序错了」，或者以为「现在开着的是上一次的窗口」。
    /// 说清楚「起步之前我把上个孤儿收了」，它才知道当前的浏览器是它自己刚开的。
    ///
    /// ⚠️ 只在**持久 profile** 上有意义（临时目录不会撞锁）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reclaimed_orphan: Option<u32>,
    /// ⭐ **这个浏览器实例的指纹**（issue #420）。
    ///
    /// 取的是 CDP `/json/version` 里 `webSocketDebuggerUrl` 的尾段 ——
    /// 一个**每个浏览器实例唯一的 UUID**（实测）。
    ///
    /// ## 为什么端口号不够
    ///
    /// 端口会被**复用**：文件说 9334，自己的浏览器死了，别人拿到 9334 ——
    /// 脚本连上去是**通的**，但对面不是自己的。
    /// ⇒ 验证时得比指纹，不能只比端口。
    ///
    /// 取不到就是 `None`（**不编一个**）—— 那就退化成「只验端口」，
    /// 会少一道保险，但不会给假的安全感。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_id: Option<String>,
}

impl OpenedBrowser {
    /// 关掉这个浏览器窗口。
    ///
    /// 优先走 CDP 的 **HTTP** `/json/close/{id}`（对 Edge 的多进程架构比 kill 可靠），
    /// 失败再退回 `kill`。
    ///
    /// ⚠️ 返回 `bool` 表示「有没有真的关掉」，不是成功/失败 ——
    /// 用户可能自己先关掉了，那也算关掉。
    pub fn close(&self) -> bool {
        // ⚠️ 先试 CDP 的优雅关闭（关页面），再走登记表 kill + wait。
        //    顺序有讲究：先请求关页面能让浏览器正常落盘 profile，
        //    直接 kill 有可能留下半写的配置。
        let _ = launch::close_all_targets(self.cdp_port);
        let handled = registry::close_by_port(self.cdp_port);
        // ⭐ **端口文件也一并删**（issue #420）。
        //
        // ⚠️ 这条必须在**真的关掉之后**做，而且不管 `handled` 是什么 ——
        //    用户可能自己先关了窗口（`close_by_port` 返回 false），
        //    那时端口同样会释放、同样会被别人复用 ⇒ 文件里那个数就是毒的。
        //    `remove_port_file` 对不存在的文件不报错（幂等）。
        portfile::remove_port_file(&self.profile, self.temp_profile);
        // 用户可能自己先关了窗口（表里还在，但 try_wait 已退出）⇒ 也算关掉
        handled || !self.is_alive()
    }

    /// 这个窗口还活着吗（进程还在不在）。
    pub fn is_alive(&self) -> bool {
        self.targets().is_ok()
    }

    /// 主页面（URL 跟我们打开的那个最接近的 page target）。
    ///
    /// ⚠️ `/json/list` 里会混进浏览器自带的扩展页（`background_page`），
    /// 直接取 `[0]` 会拿到扩展。这个方法只挑 **page**，并优先匹配我们的 URL。
    pub fn page(&self) -> BrowserResult<Option<CdpTarget>> {
        let ts = self.targets()?;
        let pages: Vec<CdpTarget> = ts.into_iter().filter(|t| t.kind == "page").collect();
        if let Some(t) = pages.iter().find(|t| t.url == self.url) {
            return Ok(Some(t.clone()));
        }
        Ok(pages.into_iter().next())
    }

    /// 这个窗口里现在有哪些页面（CDP `/json/list`）。
    pub fn targets(&self) -> Result<Vec<CdpTarget>, BrowserError> {
        launch::list_targets(self.cdp_port)
    }
}

/// CDP 的一个 target（通常就是一个页面）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CdpTarget {
    pub id: String,
    /// `page` / `iframe` / `service_worker` …
    pub kind: String,
    pub title: String,
    pub url: String,
    /// 连这个页面用的 WebSocket 地址（将来要做 eval/screenshot 就用它）
    pub web_socket_debugger_url: String,
}

/// 浏览器能力的错误。
#[derive(Debug)]
pub enum BrowserError {
    /// 系统里没有任何可用的 Chromium 系浏览器
    NotFound(String),
    /// 启动进程失败
    Launch(String),
    /// CDP 端口没在超时内就绪
    CdpTimeout { port: u16, seconds: u64 },
    /// ⭐ **浏览器进程启动后立刻就退出了**（2026-11-11，#385）
    ///
    /// ## 为什么要有这个变体，而不是让 `CdpTimeout` 兜底
    ///
    /// 之前只有 `CdpTimeout`：子进程毫秒级 abort 之后，我们不知道，还在
    /// `wait_cdp_ready()` 里轮询一个**没人监听的端口**，傻等满 15 秒，然后报
    /// 「CDP 端口没就绪（浏览器可能没起来）」。
    ///
    /// 那句话**每一半都是误导**：
    /// - 「CDP 端口」→ 把人送去查端口 / 防火墙 / 换端口
    /// - 「可能没起来」→ 它**确实**没起来，但原因是 profile 锁，不是端口
    ///
    /// t2 就是这么被骗去自己起 `chrome-headless-shell` 顶着用的。
    ///
    /// ⇒ 进程死没死是**已知事实**，不该降级成一次超时猜测。
    LaunchDied {
        /// 我们 spawn 的那个 pid
        pid: u32,
        /// 退出状态（`exit code N` / `signal N`）
        status: String,
        /// 进程自己写在 stderr 上的话（**这才是真原因**）
        stderr: String,
    },
    /// ⭐ **持久 profile 被另一个活着的浏览器占着**（2026-11-11，#385）
    ///
    /// 单独一个变体而不是并进 `Launch`：这个错误**有出路**（去关掉那个 pid），
    /// 而且我们要把 pid 明确交出去 —— 调用方/用户不需要自己去猜。
    ProfileLocked {
        profile: String,
        /// 占着锁的进程 pid（从 `SingletonLock` 符号链接里读出来的）
        pid: u32,
    },
    /// CDP 请求失败
    Cdp(String),
    /// 目标文件/路径不存在
    BadTarget(String),
}

impl std::fmt::Display for BrowserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(s) => write!(f, "{s}"),
            Self::Launch(s) => write!(f, "启动浏览器失败：{s}"),
            Self::CdpTimeout { port, seconds } => {
                write!(
                    f,
                    "CDP 端口 {port} 在 {seconds}s 内没就绪（浏览器进程还活着，但 CDP 一直没应答）"
                )
            }
            Self::LaunchDied {
                pid,
                status,
                stderr,
            } => {
                write!(f, "浏览器启动后立刻退出了（pid {pid}，{status}）")?;
                if stderr.is_empty() {
                    write!(f, "。⚠️ 它没有在 stderr 上留下任何东西")
                } else {
                    write!(f, "。它自己说的话：\n{stderr}")
                }
            }
            Self::ProfileLocked { profile, pid } => write!(
                f,
                "profile 被另一个浏览器占着：\n  {profile}\n  \
                 持有者 pid = {pid}\n\
                 Chromium 的 user-data-dir 是**单例**的 —— 同一个目录同时只能有一个实例，\
                 硬开会撞锁、新进程立刻退出（CDP 端口永远等不到）。\n\
                 出路：① 关掉那个 pid（`kill {pid}`）；\
                 ② 或改用 guest 模式（不传持久 profile，每次新建临时目录）。"
            ),
            Self::Cdp(s) => write!(f, "CDP 请求失败：{s}"),
            Self::BadTarget(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for BrowserError {}

pub type BrowserResult<T> = Result<T, BrowserError>;

// ─────────────────────── 语义层 ───────────────────────

/// 找系统里的 Chromium 系浏览器（**Edge 优先**）。
///
/// ## 优先级与理由
///
/// | 顺序 | 浏览器 | 为什么排这儿 |
/// |---|---|---|
/// | 1 | **Edge** | Windows 自带；macOS 上也常装；对 PDF 的支持最好 |
/// | 2 | Chrome | 最普及 |
/// | 3 | Chromium / Brave / Opera / Vivaldi | 都是 Chromium 内核，都能连 CDP |
///
/// ⚠️ **不含 Firefox / Safari**：它们不走 CDP（Firefox 有自己的一套，Safari 走 WebDriver）。
///
/// ⚠️ **找不到就直接报错**，不兜底猜路径 ——
/// 该由用户决定装哪个（同一个判据：我们不替用户做决策）。
pub fn locate() -> BrowserResult<BrowserSpec> {
    launch::locate_with(&["Edge", "Chrome", "Chromium", "Brave", "Opera", "Vivaldi"])
}

/// 同上，但**自定义优先级**（名字见 [`locate`] 注释的表）。
pub fn locate_with(preferences: &[&str]) -> BrowserResult<BrowserSpec> {
    launch::locate_with(preferences)
}

/// ⭐ **打开浏览器**（定位 → 启动 → 等 CDP 就绪，一步到位）。
///
/// 返回的 [`OpenedBrowser`] 里带着 `cdp_port` —— 之后要做 CDP 操作就用它。
pub fn open(opts: OpenOptions) -> BrowserResult<OpenedBrowser> {
    let browser = locate()?;
    open_with(&browser, opts)
}

/// 用指定的浏览器打开（跳过定位 —— 测试/重复打开时省一次扫描）。
pub fn open_with(browser: &BrowserSpec, opts: OpenOptions) -> BrowserResult<OpenedBrowser> {
    launch::open(browser, opts)
}

/// 本地路径 → `file://` URL（纯函数，可单测）。
///
/// | 输入 | 结果 |
/// |---|---|
/// | 带 scheme（`http://` / `https://` / `file://` / `about:blank` / `data:…`）| 原样返回 |
/// | 本地绝对路径 | 转 `file://`（Windows 反斜杠转正斜杠）|
/// | 本地相对路径 | `base` 下拼成绝对路径；`base = None` ⇒ 进程 cwd |
///
/// # `base` 参数的由来（#846）
///
/// 不传（`None`）就是 `#846` 之前的旧行为：相对路径按**进程 cwd** 解析。
/// agent 走这条路要传 `Some(agent 的家)` —— 否则同一个相对路径在
/// `read`/`write`/`bash` 和 `browser` 下会指向不同地方。
/// 装配层（`legion-ides/src/tools.rs`）已经填好，这里不重复。
pub fn to_file_url(target: &str, base: Option<&Path>) -> String {
    launch::to_file_url(target, base)
}

/// `file://` URL → 本地路径（`to_file_url` 的逆运算，纯函数，可单测）。
///
/// 非 `file://` 开头 ⇒ `None`。
///
/// ⚠️ 这两个函数**必须成对使用**：`to_file_url` 会把 Windows 盘符路径写成
/// `file:///C:/x`（三根斜杠），而 `file_url_to_path` 知道第三根属于 path 而不是
/// scheme —— 自己用 `trim_start_matches("file://")` 拼一个的话会得到 `/C:/x`（#273）。
pub fn file_url_to_path(url: &str) -> Option<&str> {
    launch::file_url_to_path(url)
}
