//! `legion_browser_ex` 的执行体 —— agent 驱动真浏览器（computer-use 新地基）。
//!
//! # 跟老 `browser_tool.rs` 的关系
//!
//! 老执行体一行不改、继续注册。这里把「起浏览器 / 连 CDP / 发命令」交给
//! `computer_use::browser`，本层只做三件事：**收参数 → 映射成 BrowserCommand → 包返回**。
//! 12 条判据从老代码带走（见各行注释），不把老的实现包袱搬过来。
//!
//! # ⚠️ 会话状态住在哪（跟老地基的关键差异）
//!
//! 老地基是「进程内常驻 CdpClient」；computer-use 是**一次性连接**——每条命令
//! 新建 runtime → attach → 断。所以这里持有的不是连接，而是**端点句柄**
//! `BrowserHandle { cdp_url, session, profile }`：浏览器进程由 `launch` 起、独立常活，
//! 每条命令用 `cdp_url` 填 `BrowserOptions.debug_url`（attach 的第一优先级），
//! 从根上避开「newest session」串台。切换聊天只丢工具实例，浏览器进程仍在。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use async_trait::async_trait;
use computer_use::browser::{self, BrowserCommand, BrowserOptions, WaitSpec};
use ides_core::tool::{Reflow, Tool, ToolSpec};
use legion_core::vision::{clamp_max_side, encode_image};

/// ⭐ **agent 开浏览器时，让用户看见**的界面出口（A 方案，照 `todo_tool::TodoNotifier` 同构）。
///
/// # 为什么需要这一层
///
/// `legion_browser_ex` 默认无头开浏览器，agent 在背后操作，用户**不知道它在做什么**。
/// 煊定的语义：`legion` 是 agent 的身体，`legion_show` 靠 emit `doc:show` 让用户看见文档，
/// browser 也要有同样的一帧通知 —— 打开时把右栏的投屏 app 亮出来。
///
/// 工具在 `legion-ides` 里跑、拿不到 `AppHandle`（铁律：不碰 tauri）⇒ 收窄成 trait 由装配点注入，
/// 分工跟 `TodoNotifier` 一样：**执行体开浏览器、叫一声；壳把这件事翻译成事件**。
///
/// # ⚠️ 为什么不返回 `Result`（跟 `TodoNotifier` 一样，跟 `DocPresenter` 不一样）
///
/// 浏览器**已经开好了**是工具的成功判据；通知界面是副作用。通知失败时 agent 什么都做不了，
/// 只会学会「我的操作失败了」这个错的结论 ⇒ fire-and-forget + 失败打日志，不让业务失败。
///
/// # ⚠️ 为什么带 `agent_id`
///
/// 投屏绑的是「用户当前会话」的浏览器。后台 agent 开浏览器**不能抢焦点**投错对象 ——
/// 前端拿它跟当前会话比，只有一致时才开右栏（`doc:show` 同一条判据）。
pub trait BrowserOpenNotifier: Send + Sync {
    /// 浏览器 `open` 成功后叫一声。**不返回 Result、不 panic**。
    fn opened(&self, agent_id: &str);

    /// agent 真把浏览器 `close` 掉了之后叫一声（煊 2026-12-14 拍板「A 才对称」）。
    ///
    /// # 为什么必须有这一半
    ///
    /// 跟 [`Self::opened`] 是**一对**：那边界面亮出投屏口，这边界面把投屏口收掉。
    /// 不收的话右栏会**冻在最后一帧上骗人** —— 浏览器进程已经没了，可帧源断流走的是
    /// 正常 multipart EOF（`cast.rs` 的 `fill_eof` 写 `--boundary--` + HTTP 200 正常结束），
    /// `<img>` 既不报错也很少触发 `onerror`，界面没有任何别的线索知道浏览器没了。
    ///
    /// # ⚠️ 只在**真退掉了实例**时叫
    ///
    /// 接手的浏览器（`session=None`，`ensure` adopt / 磁盘 attach）`close` 只松开不关闭 ——
    /// 浏览器还活着，收掉投屏口是错的。`action_close` 里那条 early return 就是这件事。
    ///
    /// # ⚠️ 用户自己关 tab ✕ 那条路**不经过这里**
    ///
    /// 那是界面发起的（`castCloseTab` → `cast_close_and_quit`），tab 早已关掉，
    /// 再叫一声只会回声。这里只覆盖「**agent 主动退浏览器**」这半边。
    fn closed(&self, agent_id: &str);
}

/// 一次浏览器会话的**端点**（不是常驻连接）。
///
/// `session` 是本进程 `launch` 返回的真实 id（`browser-<ts>`）——`quit` 必须按它。
/// ⚠️ `None` = **接手的别人的浏览器**（`ensure` adopt / 磁盘 attach）：不拥有、绝不 Quit。
/// `computer_use::launch::quit(None)` 会关掉本进程最后一个会话，接手后误 Quit 就是这么来的。
#[derive(Debug, Clone)]
struct BrowserHandle {
    cdp_url: String,
    session: Option<String>,
    profile: PathBuf,
}

impl BrowserHandle {
    /// 每次命令都从这里取 options —— 显式 `debug_url` 命中 attach 第一优先级，
    /// 不依赖 newest-session 推断（多 agent 串台的根因）。
    fn options(&self) -> BrowserOptions {
        let mut opts = BrowserOptions {
            debug_url: Some(self.cdp_url.clone()),
            session: self.session.clone(),
            ..Default::default()
        };
        // 同一条策略：agent 用 browser-ex 点链接也不开新 tab，跟人看同一页。
        crate::browser_session::apply_page_policy(&mut opts);
        opts
    }

    fn owned(&self) -> bool {
        self.session.is_some()
    }

    /// 当前页的 target（跟投屏 / 看导航同一页）。
    ///
    /// ## 为什么要显式带 target（2026-12-12 真机）
    /// 以前全部传 `target: None`，靠 computer-use 的 `resolve_page`「只有一页就选它」。
    /// 用户一点链接开出新 tab，这个前提就破了 —— 连投屏里点一下都报
    /// `multiple page targets`。而 `browser_session::current_page` 记的就是「人机
    /// 共同看着的那一页」，agent 接着干必须落在同一页。
    ///
    /// 认不出来（多页且从没记过）就退 `None`，不上报 —— 让 upstream 按它自己的
    /// 口径报错，比在这里自己挑一页安全（t3 那次串台事故就是这么来的）。
    fn target(&self) -> Option<String> {
        crate::browser_session::current_page(&self.profile).ok()
    }
}

/// ⚠️ 清理挂在生命周期上，不挂在代码路径上（判据 #6，从老 Session 带走）。
///
/// 测试里每次断言失败都是一条泄漏路径，无法穷举 ⇒ 用 Drop 兜底。
/// 但 Drop 里绝不能 panic（unwind 中再 panic 会 abort 整个进程）——catch_unwind。
struct SessionGuard {
    handle: Arc<Mutex<Option<BrowserHandle>>>,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        let taken = self.handle.lock().ok().and_then(|mut g| g.take());
        if let Some(h) = taken {
            // 只 Quit 本进程 Launch 的会话。接手的（session=None）绝不 Quit：
            // 那是用户/别的进程正在用的浏览器，quit(None) 还会误关最后一个会话。
            if h.owned() {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _ = browser::run(
                        BrowserCommand::Quit {
                            session: h.session.clone(),
                            purge: false,
                        },
                        &h.options(),
                    );
                }));
            }
        }
    }
}

pub struct LegionBrowserToolEx {
    handle: Arc<Mutex<Option<BrowserHandle>>>,
    _guard: SessionGuard,
    last_shot: Arc<Mutex<Option<PathBuf>>>,
    /// 判据 #1：profile 构造时绑死（`Tool::call()` 拿不到 turn 上下文）。
    profile: Option<PathBuf>,
    /// 相对路径基准（#846），同 `read` / `write` / `bash` 的家。
    home: Option<PathBuf>,
    /// ⭐ 打开成功后通知界面开右栏投屏口（装配点注入，`None` = 无界面）。
    open_notifier: Option<Arc<dyn BrowserOpenNotifier>>,
    /// 这个 agent 的 id（通知要带，前端据此判是不是当前会话）。
    /// 同 profile：构造时绑死（`Tool::call()` 拿不到 turn 上下文）。
    agent_id: Option<String>,
}

impl LegionBrowserToolEx {
    pub fn new(profile: Option<PathBuf>, home: Option<PathBuf>) -> Self {
        let handle = Arc::new(Mutex::new(None));
        Self {
            handle: Arc::clone(&handle),
            _guard: SessionGuard { handle },
            last_shot: Arc::new(Mutex::new(None)),
            profile,
            home,
            open_notifier: None,
            agent_id: None,
        }
    }

    /// 接上「开浏览器后让界面看见」那个口。
    ///
    /// ⚠️ 传 `None` 是**合法**的（无头 / 测试），不是配错。
    /// `agent_id` 与 notifier 一起给：缺 agent_id 时前端无法判归属，那就干脆不通知。
    pub fn with_open_notifier(
        mut self,
        agent_id: Option<String>,
        notifier: Option<Arc<dyn BrowserOpenNotifier>>,
    ) -> Self {
        self.agent_id = agent_id;
        self.open_notifier = notifier;
        self
    }

    pub fn profile(&self) -> Option<&Path> {
        self.profile.as_deref()
    }

    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }
}

impl Default for LegionBrowserToolEx {
    fn default() -> Self {
        Self::new(None, None)
    }
}

#[async_trait]
impl Tool for LegionBrowserToolEx {
    fn spec(&self) -> ToolSpec {
        crate::tools::platform_spec(legion_core::domain::browser_tools_ex::NAME)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args: serde_json::Value = serde_json::from_str(arguments)
            .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))?;
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("缺少 action（open / snapshot / eval / click / type / screenshot / status / close）"))?
            .to_string();

        let handle = Arc::clone(&self.handle);
        let last_shot = Arc::clone(&self.last_shot);
        let profile = self.profile.clone();
        let home = self.home.clone();
        let open_notifier = self.open_notifier.clone();
        let agent_id = self.agent_id.clone();
        tokio::task::spawn_blocking(move || {
            dispatch(
                &action,
                &handle,
                &last_shot,
                profile.as_deref(),
                home.as_deref(),
                OpenNotice {
                    notifier: open_notifier.as_deref(),
                    agent_id: agent_id.as_deref(),
                },
                &args,
            )
        })
        .await
        .context("浏览器任务挂了")?
    }

    async fn reflow(&self, arguments: &str, _output: &str) -> Option<Reflow> {
        let args: serde_json::Value = serde_json::from_str(arguments).ok()?;
        if args.get("action").and_then(|v| v.as_str()) != Some("screenshot") {
            return None;
        }
        let max_side = clamp_max_side(
            args.get("max_side")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32),
        );
        let path = {
            let mut guard = self.last_shot.lock().ok()?;
            guard.take()?
        };
        let img = encode_image(&path, max_side).ok()?;
        Some(Reflow {
            text: "这是你刚才 screenshot 截的页面截图（落盘的是原图，这张是缩放过的缩略图）。如果看不到，说明主模型不支持图像理解，不要猜内容。".to_string(),
            images: vec![img.data_url],
        })
    }
}

/// 「通知界面」的出口 —— 谁通知（notifier）+ 通知谁（agent_id）成对出现。
/// 绑成一个既有语义（两者一起才构成一次有效通知），也让 dispatch 从 8 参数回到 7。
struct OpenNotice<'a> {
    notifier: Option<&'a dyn BrowserOpenNotifier>,
    agent_id: Option<&'a str>,
}

fn dispatch(
    action: &str,
    handle: &Arc<Mutex<Option<BrowserHandle>>>,
    last_shot: &Arc<Mutex<Option<PathBuf>>>,
    profile: Option<&Path>,
    home: Option<&Path>,
    notice: OpenNotice<'_>,
    args: &serde_json::Value,
) -> Result<String> {
    // ⭐ 单例接手（煊 2026-12-12）：除 open/close 外，内存没 handle 就从磁盘 cdp-port
    // attach 已存在的浏览器（例子1：用户先在右栏登录，agent 接手同一个实例）。
    // 只发生一次（attach 后写回内存）；session=None ⇒ 接手的，不拥有、不 Quit。
    // open 跳过（它自己 ensure）；close 跳过（接手的浏览器不该被本会话关掉）。
    if !matches!(action, "open" | "close") {
        let empty = handle.lock().map(|g| g.is_none()).unwrap_or(false);
        if empty {
            if let Some(p) = profile {
                if let Some(sess) = crate::browser_session::attach_from_disk(p) {
                    if let Ok(mut g) = handle.lock() {
                        // 并发下另一个命令可能刚 open 了 —— 只在仍为空时写入。
                        if g.is_none() {
                            *g = Some(BrowserHandle {
                                cdp_url: sess.cdp_url,
                                session: sess.session,
                                profile: sess.profile,
                            });
                        }
                    }
                }
            }
        }
    }

    match action {
        "open" => action_open(handle, profile, home, notice, args),
        "snapshot" => action_snapshot(handle, args),
        "eval" => action_eval(handle, args),
        "click" => action_click(handle, args),
        "type" => action_type(handle, args),
        "screenshot" => action_screenshot(handle, last_shot, args),
        "status" => action_status(handle, profile),
        "close" => action_close(handle, notice),
        other => Err(anyhow::anyhow!(
            "不认识的 action {other:?}（可用：open / snapshot / eval / click / type / screenshot / status / close）"
        )),
    }
}

/// 取当前会话句柄，没 open 就明确报错。
fn require_handle(handle: &Arc<Mutex<Option<BrowserHandle>>>) -> Result<BrowserHandle> {
    handle
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?
        .clone()
        .ok_or_else(|| anyhow::anyhow!("没有打开的浏览器，先 open"))
}

// ─────────────── open ───────────────

fn action_open(
    handle: &Arc<Mutex<Option<BrowserHandle>>>,
    profile: Option<&Path>,
    home: Option<&Path>,
    notice: OpenNotice<'_>,
    args: &serde_json::Value,
) -> Result<String> {
    let raw_url = args
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("open 需要 url"))?;
    // 判据 #846：相对本地路径按 agent 的家解析，跟 read/write/bash 同一个基准。
    // computer-use 的 launch 把 url 原样交给 Chromium，不做相对路径处理，
    // 所以这里复用 legion 的纯函数 to_file_url（http(s)/绝对 file:// 原样返回）。
    // 这是纯字符串变换、不依赖老地基的浏览器实现——「带走判据，不 reinvent」。
    let url = legion_core::browser::to_file_url(raw_url, home);

    // ⭐ 单例 ensure（煊 2026-12-12 拍板）：不再先关后开。
    // 以前先 take+Quit 把 computer-use 天生的复用亲手毁掉，每次 open 都重启、
    // 冲掉用户在右栏操作到一半的进度。现在统一走 browser_session::ensure：
    // profile 上有活浏览器就 adopt（不导航不重启），没有/死了才建。
    //
    // 判据 #3：默认无头（`visible=false`），别每次弹窗挡用户。
    let headless = !args
        .get("visible")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    // 判据 #4/#11：profile 是 per-agent 持久目录（登录态落 data 不落 cache），
    // 独立 user-data-dir，默认 profile 被占时端口才不会被忽略。
    // 只传完整 profile 路径、不传 owner（computer-use 拒绝两者同时给）。
    // 生产装配永远有 profile（tools.rs 绑 scope）；裸 None 直接报错，别假装能开。
    let sess = match profile {
        Some(p) => crate::browser_session::ensure(p, Some(url), headless)
            .map_err(|e| anyhow::anyhow!(e))?,
        None => return Err(anyhow::anyhow!("open 需要 per-agent profile")),
    };

    let cdp_url = sess.cdp_url.clone();
    let resolved_profile = sess.profile.clone();
    let h = BrowserHandle {
        cdp_url: cdp_url.clone(),
        session: sess.session.clone(),
        profile: resolved_profile.clone(),
    };

    // 语义诚实：复用时 computer-use 忽略 url（不导航、保住当前页）。明说这件事，
    // 免得 agent 以为已跳到 url；要换页用 eval(location.href=…) 或 castNav。
    let note = if sess.reused {
        "复用了已打开的浏览器，未导航（url 未生效）；要换页请用 eval(location.href=…) 或 castNav"
    } else {
        "已新建浏览器并打开 url"
    };
    let info = serde_json::json!({
        "opened": true,
        "cdp_url": cdp_url,
        "profile": resolved_profile.display().to_string(),
        "persistent": profile.is_some(),
        "headless": headless,
        "reused": sess.reused,
        "note": note,
        "status": "ok",
        "changed": []
    });
    *handle
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))? = Some(h);

    // ⭐ 浏览器真开好了 ⇒ 叫界面一声（A 方案：只在 open 时一帧）。
    signal_opened(notice.notifier, notice.agent_id);

    Ok(serde_json::to_string_pretty(&info)?)
}

/// 通知界面一声。**纯判据**，单独钉住「什么时候该叫」。
///
/// fire-and-forget：通知失败不让 open 失败 —— agent 的浏览器已经开好了。
/// 缺 `agent_id` 就不通知：前端没法判归属，通知过去只会投错会话的屏。
/// 缺 notifier 是合法的（无头 / 测试），不是配错。
fn signal_opened(notifier: Option<&dyn BrowserOpenNotifier>, agent_id: Option<&str>) {
    if let (Some(n), Some(id)) = (notifier, agent_id) {
        n.opened(id);
    }
}

/// 「浏览器没了」的通知出口 —— 判据跟 [`signal_opened`] 一模一样：
/// 缺 notifier 合法（无头 / 测试），缺 `agent_id` 就不叫（界面判不出归属，
/// 猜一个只会关错会话的 tab）。
///
/// ⚠️ 调用点只有一个：`action_close` 的 **killed 之后**。接手的浏览器（只松开）
/// 和「本来就没开」两条路都不该走到这里 —— 浏览器还活着 / 根本没有过，
/// 收掉投屏口都是在骗用户。
fn signal_closed(notifier: Option<&dyn BrowserOpenNotifier>, agent_id: Option<&str>) {
    if let (Some(n), Some(id)) = (notifier, agent_id) {
        n.closed(id);
    }
}

// ─────────────── snapshot ───────────────

/// snapshot 的三个可选开关 —— 原样透传给 computer-use 的 `BrowserCommand::Snapshot`。
///
/// #1638：这三个原本在 `action_snapshot` 里写死成字面量（`false` / `false` / `None`），
/// agent 完全够不着 —— `interactive_only` 是 #592 验收 ⑤ 缺的那条，`max_nodes` 是
/// 唯一能调 token 成本的旋钮（上游默认 400）。不给 = 走上游现默认，不改变既有行为。
#[derive(Debug, Default, PartialEq, Eq)]
struct SnapshotOpts {
    diff: bool,
    interactive_only: bool,
    max_nodes: Option<usize>,
}

/// 从 tool 参数取 snapshot 开关。**纯函数**：不碰浏览器，单测直接钉透传。
///
/// ⚠️ `max_nodes` 给错类型 / 给 0 明确报错，**不**静默回落到上游 400 ——
/// 「调小没生效又没报错」会让 agent 以为自己在省 token。
fn snapshot_opts(args: &serde_json::Value) -> Result<SnapshotOpts> {
    let max_nodes = match args.get("max_nodes") {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => {
            let n = v
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n >= 1)
                .ok_or_else(|| anyhow::anyhow!("max_nodes 必须是 ≥1 的整数（现在是 {v}）"))?;
            Some(n)
        }
    };
    Ok(SnapshotOpts {
        diff: args.get("diff").and_then(|v| v.as_bool()).unwrap_or(false),
        interactive_only: args
            .get("interactive_only")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        max_nodes,
    })
}

fn action_snapshot(
    handle: &Arc<Mutex<Option<BrowserHandle>>>,
    args: &serde_json::Value,
) -> Result<String> {
    let opts = snapshot_opts(args)?;
    let h = require_handle(handle)?;
    let value = browser::run(
        BrowserCommand::Snapshot {
            target: h.target(),
            diff: opts.diff,
            interactive_only: opts.interactive_only,
            max_nodes: opts.max_nodes,
        },
        &h.options(),
    )
    .map_err(|e| anyhow::anyhow!("读快照失败：{e}"))?;
    Ok(serde_json::to_string_pretty(&value)?)
}

// ─────────────── eval ───────────────

fn action_eval(
    handle: &Arc<Mutex<Option<BrowserHandle>>>,
    args: &serde_json::Value,
) -> Result<String> {
    let script = args
        .get("expression")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("eval 需要 expression"))?;
    let h = require_handle(handle)?;
    // 判据 #8：computer-use 的 Eval 内部查 exceptionDetails，JS 异常不会被当成功。
    let value = browser::run(
        BrowserCommand::Eval {
            target: h.target(),
            script: script.to_string(),
            timeout_ms: None,
            await_promise: true,
        },
        &h.options(),
    )
    .map_err(|e| anyhow::anyhow!("执行失败：{e}"))?;
    Ok(serde_json::to_string_pretty(&value)?)
}

/// 从 tool 参数取 click/type 的定位目标：snapshot ref 与 CSS selector 二选一。
///
/// 这里只做提取和二选一校验，语义对齐 computer-use 的 `element_args`；
/// 校验放 legion 这层是为了让 agent 收到中文、用参数名（不带 CLI 的 `--`）报的错。
/// ref → backend_node_id 的真解析在 computer-use 的 `cdp::resolve_ref`，从缓存
/// snapshot 查；命中不了报 stale，不会点错元素。
fn element_target(args: &serde_json::Value) -> Result<(Option<String>, Option<String>)> {
    let selector = args
        .get("selector")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let ref_id = args.get("ref").and_then(|v| v.as_str()).map(str::to_string);
    match (selector, ref_id) {
        (Some(_), Some(_)) => Err(anyhow::anyhow!("selector 和 ref 二选一，不能同时给")),
        (None, None) => Err(anyhow::anyhow!(
            "click / type 需要 selector 或 ref（二选一）"
        )),
        (some_selector, some_ref) => Ok((some_selector, some_ref)),
    }
}

// ─────────────── click ───────────────

fn action_click(
    handle: &Arc<Mutex<Option<BrowserHandle>>>,
    args: &serde_json::Value,
) -> Result<String> {
    let (selector, ref_id) = element_target(args)?;
    let h = require_handle(handle)?;
    // 判据 #7：computer-use Click 走 CDP Input（真 isTrusted），不是 JS 合成事件。
    let value = browser::run(
        BrowserCommand::Click {
            target: h.target(),
            selector,
            ref_id,
            button: computer_use::types::MouseButton::Left,
            count: 1,
            wait: WaitSpec::None,
            timeout_ms: None,
            force: false,
        },
        &h.options(),
    )
    .map_err(|e| anyhow::anyhow!("点击失败：{e}"))?;
    Ok(serde_json::to_string_pretty(&value)?)
}

// ─────────────── type ───────────────

fn action_type(
    handle: &Arc<Mutex<Option<BrowserHandle>>>,
    args: &serde_json::Value,
) -> Result<String> {
    let text = args
        .get("text")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("type 需要 text"))?;
    let (selector, ref_id) = element_target(args)?;
    let h = require_handle(handle)?;
    let value = browser::run(
        BrowserCommand::Type {
            target: h.target(),
            selector,
            ref_id,
            text: text.to_string(),
            clear: false,
            submit: false,
            wait: WaitSpec::None,
            timeout_ms: None,
        },
        &h.options(),
    )
    .map_err(|e| anyhow::anyhow!("输入失败：{e}"))?;
    Ok(serde_json::to_string_pretty(&value)?)
}

// ─────────────── screenshot ───────────────

fn action_screenshot(
    handle: &Arc<Mutex<Option<BrowserHandle>>>,
    last_shot: &Arc<Mutex<Option<PathBuf>>>,
    args: &serde_json::Value,
) -> Result<String> {
    let h = require_handle(handle)?;
    let output = args
        .get("path")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let value = browser::run(
        BrowserCommand::Screenshot {
            target: h.target(),
            output,
            full_page: false,
            format: browser::ScreenshotFormat::Png,
            quality: None,
            base64: false,
        },
        &h.options(),
    )
    .map_err(|e| anyhow::anyhow!("截图失败：{e}"))?;
    // 记落盘路径供 reflow 读（取完即清，防误回流旧图）。
    if let Some(p) = value["path"].as_str() {
        *last_shot
            .lock()
            .map_err(|_| anyhow::anyhow!("截图锁中毒"))? = Some(PathBuf::from(p));
    }
    Ok(serde_json::to_string_pretty(&value)?)
}

// ─────────────── status ───────────────

fn action_status(
    handle: &Arc<Mutex<Option<BrowserHandle>>>,
    profile: Option<&Path>,
) -> Result<String> {
    let guard = handle
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?;
    let info = match guard.as_ref() {
        Some(h) => serde_json::json!({
            "open": true, "cdp_url": h.cdp_url, "session": h.session,
            "owned": h.owned(),
            "profile": h.profile.display().to_string(), "status": "ok", "changed": []
        }),
        None => {
            // 没打开时不报假状态；如实说没有（判据：三态语义不揉合）。
            serde_json::json!({
                "open": false, "profile": profile.map(|p| p.display().to_string()),
                "status": "ok", "changed": []
            })
        }
    };
    Ok(serde_json::to_string_pretty(&info)?)
}

// ─────────────── close ───────────────

fn action_close(
    handle: &Arc<Mutex<Option<BrowserHandle>>>,
    notice: OpenNotice<'_>,
) -> Result<String> {
    let h = handle
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?
        .take();
    match h {
        Some(handle) if !handle.owned() => {
            // 接手的用户浏览器：从内存摘掉，但绝不 Quit（不是本会话开的）。
            // 三态语义不揉：明确说「没有关闭、只是松开」，不报 closed:true 骗人。
            Ok(serde_json::to_string_pretty(&serde_json::json!({
                "closed": false, "released": true,
                "reason": "这是接手的浏览器（不是本会话打开），已松开但不关闭",
                "status": "ok", "changed": []
            }))?)
        }
        Some(handle) => {
            let value = browser::run(
                BrowserCommand::Quit {
                    session: handle.session.clone(),
                    purge: false,
                },
                &handle.options(),
            )
            .map_err(|e| anyhow::anyhow!("关闭失败：{e}"))?;
            let killed = value["killed"].as_bool().unwrap_or(false);
            if !killed {
                return Err(anyhow::anyhow!(
                    "浏览器没关掉（killed:false）—— 可能进程还活着或不在登记表里：{}",
                    value
                ));
            }
            // ⭐ 真退掉了 ⇒ 叫界面把投屏口收掉（煊 2026-12-14「A 才对称」）。
            // 放在 killed 判据之后：没真关掉就不该收，否则界面以为浏览器没了、
            // 实际还在后台跑 —— 正好是这条要消灭的那种不一致。
            signal_closed(notice.notifier, notice.agent_id);
            Ok(serde_json::to_string_pretty(&serde_json::json!({
                "closed": true, "session": handle.session, "status": "ok", "changed": []
            }))?)
        }
        None => Ok(serde_json::to_string_pretty(&serde_json::json!({
            "closed": false, "reason": "没有打开的浏览器", "status": "ok", "changed": []
        }))?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 记录用的通知口 —— 只记「叫了几次、带的谁」。
    struct RecordingNotifier {
        calls: AtomicUsize,
        last: Mutex<Option<String>>,
        /// `closed` 单独一套 —— 见 impl 里的理由。
        closed_calls: AtomicUsize,
        closed_last: Mutex<Option<String>>,
    }
    impl RecordingNotifier {
        fn new() -> Self {
            Self {
                calls: AtomicUsize::new(0),
                last: Mutex::new(None),
                closed_calls: AtomicUsize::new(0),
                closed_last: Mutex::new(None),
            }
        }
    }
    impl BrowserOpenNotifier for RecordingNotifier {
        fn opened(&self, agent_id: &str) {
            self.calls.fetch_add(1, Ordering::SeqCst);
            *self.last.lock().unwrap() = Some(agent_id.to_string());
        }

        /// 单独计数：opened / closed 混在一个计数器里就分不出「叫了哪一声」。
        fn closed(&self, agent_id: &str) {
            self.closed_calls.fetch_add(1, Ordering::SeqCst);
            *self.closed_last.lock().unwrap() = Some(agent_id.to_string());
        }
    }

    #[test]
    fn signal_closed_calls_notifier_with_agent_id() {
        // 一对：浏览器真退掉了，界面得知道该把投屏口收掉。
        let n = RecordingNotifier::new();
        signal_closed(Some(&n), Some("t1"));
        assert_eq!(n.closed_calls.load(Ordering::SeqCst), 1);
        assert_eq!(n.closed_last.lock().unwrap().as_deref(), Some("t1"));
        // 不串台：发 closed 不该顺手发 opened（否则界面一会儿收一会儿亮）。
        assert_eq!(n.calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn signal_closed_skips_when_agent_id_missing() {
        // 缺 agent_id = 界面判不出是谁的 tab ⇒ 不叫（关错会话的 tab 比不收更糟）。
        let n = RecordingNotifier::new();
        signal_closed(Some(&n), None);
        assert_eq!(n.closed_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn signal_closed_is_noop_without_notifier() {
        // 无头 / 测试环境没装通知口 —— 合法，不 panic。
        signal_closed(None, Some("t1"));
    }

    #[test]
    fn close_without_open_does_not_signal_closed() {
        // ⚠️ 本来就没开浏览器 ⇒ 没东西可退，绝不能叫「浏览器没了」：
        // 否则界面会白白收掉一个用户看着的投屏口。
        let n = RecordingNotifier::new();
        let handle = Arc::new(Mutex::new(None));
        let out = action_close(
            &handle,
            OpenNotice {
                notifier: Some(&n),
                agent_id: Some("t1"),
            },
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["closed"], false);
        assert_eq!(n.closed_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn signal_opened_calls_notifier_with_agent_id() {
        let n = RecordingNotifier::new();
        signal_opened(Some(&n), Some("t1"));
        assert_eq!(n.calls.load(Ordering::SeqCst), 1);
        assert_eq!(n.last.lock().unwrap().as_deref(), Some("t1"));
    }

    #[test]
    fn signal_opened_skips_when_agent_id_missing() {
        // 缺 agent_id = 前端无法判归属 ⇒ 不通知（投错会话的屏比不投更糟）。
        let n = RecordingNotifier::new();
        signal_opened(Some(&n), None);
        assert_eq!(n.calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn signal_opened_is_noop_without_notifier() {
        // 无头 / 测试环境没装通知口 —— 合法，不 panic。
        signal_opened(None, Some("t1"));
    }

    #[test]
    fn with_open_notifier_wires_both_fields() {
        let n = Arc::new(RecordingNotifier::new());
        let t = LegionBrowserToolEx::new(None, None).with_open_notifier(
            Some("t2".into()),
            Some(n.clone() as Arc<dyn BrowserOpenNotifier>),
        );
        assert_eq!(t.agent_id.as_deref(), Some("t2"));
        assert!(t.open_notifier.is_some());
    }

    #[test]
    fn profile_and_home_are_bound_at_construction() {
        let t = LegionBrowserToolEx::new(Some(PathBuf::from("p")), Some(PathBuf::from("h")));
        assert_eq!(t.profile(), Some(Path::new("p")));
        assert_eq!(t.home(), Some(Path::new("h")));
    }

    #[test]
    fn handle_options_use_explicit_debug_url() {
        // 串台判据：options 必须带显式 debug_url，不能走 newest-session 推断。
        let h = BrowserHandle {
            cdp_url: "http://127.0.0.1:9333".into(),
            session: Some("browser-123".into()),
            profile: PathBuf::from("p"),
        };
        let opts = h.options();
        assert_eq!(opts.debug_url.as_deref(), Some("http://127.0.0.1:9333"));
        assert_eq!(opts.session.as_deref(), Some("browser-123"));
        assert!(h.owned());
    }

    #[test]
    fn to_file_url_uses_agent_home_for_relative_path() {
        // 判据 #846：相对本地路径按 agent 的家解析（不是进程 cwd）。
        let resolved =
            legion_core::browser::to_file_url("a/b.html", Some(Path::new("C:/home/agent")));
        assert!(
            resolved.contains("C:/home/agent"),
            "相对路径没按 home 解析：{resolved}"
        );
        assert!(
            resolved.starts_with("file://"),
            "本地路径没转成 file://：{resolved}"
        );
        // http(s) URL 原样返回，不受 home 影响。
        let http = legion_core::browser::to_file_url(
            "https://example.com/x",
            Some(Path::new("C:/home/agent")),
        );
        assert_eq!(http, "https://example.com/x");
    }

    #[test]
    fn status_without_open_is_honest() {
        let handle = Arc::new(Mutex::new(None));
        let out = action_status(&handle, Some(Path::new("p"))).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["open"], false);
    }

    #[test]
    fn element_target_accepts_ref_or_selector_but_not_both() {
        // ref 通道：snapshot 给的 e1 要被提取出来喂进 BrowserCommand.ref_id。
        let (sel, r) = element_target(&serde_json::json!({ "ref": "e1" })).unwrap();
        assert_eq!(sel, None);
        assert_eq!(r.as_deref(), Some("e1"));

        // selector 通道不受影响（既有调用不破坏）。
        let (sel, r) = element_target(&serde_json::json!({ "selector": "#submit" })).unwrap();
        assert_eq!(sel.as_deref(), Some("#submit"));
        assert_eq!(r, None);

        // 二选一：同时给 / 都不给都要报错，不能静默挑一个（对齐 CU 的 element_args）。
        assert!(element_target(&serde_json::json!({ "ref": "e1", "selector": "#x" })).is_err());
        assert!(element_target(&serde_json::json!({})).is_err());
    }

    // ─────────── #1638 snapshot 三个开关透传 ───────────

    #[test]
    fn snapshot_opts_default_to_upstream_defaults() {
        // 不给 = 原样走上游默认（diff=false / interactive_only=false / max_nodes=None → 400），
        // 既有调用行为不变。
        let o = snapshot_opts(&serde_json::json!({ "action": "snapshot" })).unwrap();
        assert_eq!(o, SnapshotOpts::default());
    }

    #[test]
    fn snapshot_opts_pass_through_all_three_switches() {
        // 三个开关都透传（#1638 的正向判据：这原本写死成字面量，agent 够不着）。
        let o = snapshot_opts(&serde_json::json!({
            "action": "snapshot",
            "diff": true,
            "interactive_only": true,
            "max_nodes": 120
        }))
        .unwrap();
        assert!(o.diff);
        assert!(o.interactive_only);
        assert_eq!(o.max_nodes, Some(120));
    }

    #[test]
    fn snapshot_opts_reject_bad_max_nodes() {
        // 0 / 负数 / 字符串 / 小数都要报错，不静默回落 400。
        for bad in [
            serde_json::json!(0),
            serde_json::json!(-1),
            serde_json::json!("200"),
            serde_json::json!(1.5),
        ] {
            let args = serde_json::json!({ "action": "snapshot", "max_nodes": bad });
            assert!(snapshot_opts(&args).is_err(), "max_nodes={bad} 该报错");
        }
    }
}
