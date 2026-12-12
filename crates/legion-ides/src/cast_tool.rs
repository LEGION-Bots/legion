//! Phase2 · ides 侧投屏执行体：把 computer-use 的 `CastSession` 包成 core 的
//! `FrameSource`，注册到 local_server，让 `<img>` 能从 `/api/cast` 拉真帧。
//!
//! ## 为什么这不是一个 Tool（跟 browser_ex 的关键差异）
//! `legion_browser_ex` 是 **agent 调的 tool**；投屏是**用户点右栏 app**触发的壳 command。
//! 所以这里只提供纯函数，壳在 `*_cmds` 里注册成 Tauri command。agent 的 toolset 不碰它。
//!
//! ## 归属（阿呆口径③ + 三条硬语义）
//! - 浏览器实例/profile 是 agent 的（`~/.legion/browser/<agent>`），本模块只读它的
//!   `cdp-port`（带指纹）来 attach，**不启动、不关闭、不删 profile**。
//! - viewer↔session 1:1：cast_close 只停 CastSession + 注销帧源，不动浏览器。
//! - agent 没开浏览器 / port 文件读不到 ⇒ 空态错误，前端显示「agent 还没打开浏览器」。
//!
//! ## ⚠️ 为什么这里要维护一张会话表（2026-12-11 血的教训）
//!
//! `Browser.setWindowBounds` 一改窗口，**这一路 screencast 就死了**（不是慢慢不动，
//! 是当场结束）。两个视角看到的是同一件事：
//!
//! | 视角 | resize 之后看到什么 |
//! |---|---|
//! | 原始 CDP（裸 websocket 探针） | 会话仍 active、`startScreencast` 报 `already active`，但**不再推帧** |
//! | computer-use 的 `CastSession` | 推了**1 帧**就 `Ended`：`the frame is 302x482 but the page reports 758x482` —— 帧已经是新窗口的尺寸，而 `css` 还是 start 时测的旧值，它的 `shapes_agree` 校验把自己判死了 |
//!
//! 两者合起来就是用户看到的现象：**MJPEG 流 EOF，`<img>` 停在最后一帧（定格）**。
//! 真机复现：拖右栏 → 窗口尺寸跟了、比例也对了，画面就是不动；
//! 地址栏输网址 → 页面真跳了（CDP 读到 bilibili）、画面还是百度。
//!
//! 而 screencast 的帧**只流向发起 start 的那条连接**（跨连接另开 start 成功但 0 帧 ⇒ 被独占）。
//! 所以改完窗口必须**在本进程内**把旧连接关掉、重建一路会话：
//! 实测重建后 2s 出 20 帧，且帧报的 CSS 视口就是新视口（577×922）。
//!
//! 关连接要 `CastSession::close()`（join 线程），而 core registry 只存 `Arc<dyn FrameSource>`
//! 拿不回具体类型 ⇒ 这里自己留一份强引用（`LIVE`），这是那张表存在的**唯一**理由。
//!
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use computer_use::browser::cast::{CastEvent, CastSession, ScreencastConfig, Size};
use computer_use::browser::BrowserOptions;
use legion_core::local_server::cast::{CastFrame, FrameEvent, FrameSource};

/// 固定 capture 请求值（阿呆 §4④：只是请求值，不开 emulation；画质按实际 css）。
const PANEL: Size = Size::new(1000, 700);

/// 关旧会话时等线程退出的上限 —— 重建投屏要等它真的断，不能只设 stop flag。
const CLOSE_TIMEOUT: Duration = Duration::from_millis(1500);

/// 把 `CastSession` 包成 core 的帧源。
///
/// `CastEvent::Frame` → `FrameEvent::Frame`（只取 jpeg 字节，css/frame 留给输入回传）；
/// `Ended` → `Ended`；`None`（静止页）→ `None`，三态不揉。
///
/// ⚠️ 会话放在 `Mutex<Option<..>>` 里而不是直接持有，就是为了 [`close`]：
/// `CastSession::close` 消费 `self`，而 trait 方法只拿 `&self`。
struct CastSessionSource {
    inner: Mutex<Option<CastSession>>,
    stopped: AtomicBool,
}

impl CastSessionSource {
    fn new(cast: CastSession) -> Self {
        Self {
            inner: Mutex::new(Some(cast)),
            stopped: AtomicBool::new(false),
        }
    }

    /// 真正关掉：join 线程 + 断开 CDP 连接（幂等）。
    ///
    /// ⚠️ 重建投屏**必须**走它，不能只 `stop()` 设标志 —— 旧连接不断开，Chrome 那边
    /// 的 screencast 会话就还占着，新连接 start 出来是 0 帧（见模块头实测表）。
    ///
    /// 返回是否在 `timeout` 内真等到线程退出。等不到不算失败：连接会随 Drop 断，
    /// 调用方只是拿不到「干净关掉」这个确认。
    fn close(&self, timeout: Duration) -> bool {
        self.stopped.store(true, Ordering::Relaxed);
        let taken = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        match taken {
            Some(session) => session.close(timeout),
            None => true,
        }
    }
}

impl FrameSource for CastSessionSource {
    fn next_event(&self, timeout: Duration) -> Option<FrameEvent> {
        if self.stopped.load(Ordering::Relaxed) {
            return Some(FrameEvent::Ended);
        }
        // 持锁等帧：`close` 要等这把锁才能拿走去 join，最长被挡一个 timeout 切片
        // （帧泵的 POLL 是 200ms），换来的是「不会在取帧中途把会话抽走」。
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(session) = guard.as_ref() else {
            return Some(FrameEvent::Ended);
        };
        match session.next(timeout) {
            Some(CastEvent::Frame(frame)) => {
                Some(FrameEvent::Frame(CastFrame { jpeg: frame.bytes }))
            }
            Some(CastEvent::Ended { .. }) => Some(FrameEvent::Ended),
            None => None,
        }
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}

/// 活跃会话表（key = session = agentId）。只为了让「重建」能拿到具体类型去 `close`。
fn live() -> &'static Mutex<HashMap<String, Arc<CastSessionSource>>> {
    static LIVE: OnceLock<Mutex<HashMap<String, Arc<CastSessionSource>>>> = OnceLock::new();
    LIVE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 会话代数：每次重建 +1，拼进投屏 URL 当 cache-bust。
///
/// ⚠️ 不换这个串前端换不掉：`<img src>` 前后是**同一个字符串**，浏览器认为资源没变、
/// 不会重发请求 ⇒ 画面停在旧流上（新会话在推，没人接）。
fn next_generation() -> u64 {
    static GEN: AtomicU64 = AtomicU64::new(1);
    GEN.fetch_add(1, Ordering::Relaxed)
}

/// 从 per-agent profile 读 cdp-port，拼成 `debug_url`（attach 第一优先级）。
///
/// ⚠️ 只读不写、不启动浏览器。读不到 ⇒ `None`（空态）。port 文件带指纹防串号，
/// 这里只取 port 拼 URL —— `CastSession::start` 自己会校验 session 是否活着。
///
/// `pub(crate)`：`cast_control`（B 控制通道）跟投屏 attach 的是**同一个**浏览器，
/// 必须用**同一条**判断，不能各写一份（漏一处就是「投屏能看、导航报没浏览器」）。
pub(crate) fn debug_url_from_profile(profile: &Path) -> Option<String> {
    let (port, _browser_id) = legion_core::browser::portfile::read_port_file(profile)?;
    Some(format!("http://127.0.0.1:{port}"))
}

/// 关掉某一路投屏的**真会话**（旧 CDP 连接断开），返回是否干净关掉。
///
/// 三件事一起做，缺一件都会留下「看着关了、其实占着」的状态：
/// 1. 从 `LIVE` 摘掉（之后重启会建新的）
/// 2. 通知 core registry 停帧泵（让在途的 HTTP 流 EOF、名额归还）
/// 3. `close()` 等线程退出、断开连接（**只有这样才能让浏览器释放 screencast**）
fn shutdown(session: &str) -> bool {
    let old = live()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(session);
    if let Some(srv) = legion_core::local_server::global() {
        srv.stop_frame_source(session);
    }
    match old {
        Some(source) => {
            source.stop();
            source.close(CLOSE_TIMEOUT)
        }
        None => true,
    }
}

/// cast_start：ensure agent 浏览器 → attach → 建 CastSession → 注册成帧源 → 返回投屏 URL。
///
/// `session` 参数即 core registry 的 key，用 agentId（浏览器 per-agent，同一时刻一条流）。
///
/// ⭐ 单例对齐（煊 2026-12-12 拍板，覆盖旧「只读不创建」）：跟 `browser_ex open` 走同一个
/// `browser_session::ensure` —— 活着直连、没有/死了就建。所以用户在右栏点开浏览器 app
/// 跟 agent 调 open 是**同一个动作**：同一个 per-agent 实例、同一份登录态、同一个页面。
/// 旧实现只读 cdp-port，浏览器死了/没开就裸报错（就是「右侧栏无法打开」那个 bug 的根）。
///
/// **同名会话已存在时先真关掉再重建**（不是在旧会话上打补丁）：浏览器侧的 screencast
/// 是每条连接独占的，见模块头实测表。所以这条命令天然可当「重建」用。
pub fn cast_start(session: &str, profile: &Path) -> Result<String, String> {
    let browser = crate::browser_session::ensure(profile, None, true)
        .map_err(|e| format!("无法打开 agent 浏览器投屏：{e}"))?;
    let debug_url = browser.cdp_url;

    // ⚠️ 先断旧连接：不断开，Chrome 那边旧 screencast 还占着，新的 start 出 0 帧。
    shutdown(session);

    // ⚠️ 只填 debug_url（attach 第一优先级）+ no_command_cap。
    //    profiles_root 是 launch 用来建 profile 的，attach 用不到；误设反而可能让
    //    CastSession 去解析另一个 root 下的 profile。浏览器已经起好，这里只连它。
    let opts = BrowserOptions {
        debug_url: Some(debug_url),
        no_command_cap: true, // CastSession 是长会话，不能被整命令墙钟 cap 切掉
        ..Default::default()
    };
    let cast = CastSession::start(&opts, None, ScreencastConfig::for_panel(PANEL))
        .map_err(|e| format!("连不上 agent 浏览器投屏：{e}"))?;

    let srv =
        legion_core::local_server::global().ok_or_else(|| "local_server 还没启动".to_string())?;
    let source = Arc::new(CastSessionSource::new(cast));
    live()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(session.to_string(), Arc::clone(&source));
    let as_trait: Arc<dyn FrameSource> = source;
    srv.register_frame_source(session, as_trait);
    Ok(srv.cast_url(session))
}

/// 视口对齐**改过窗口**之后调用：重建这一路投屏，返回带新代数的新 URL。
///
/// 为什么必须重建：见模块头实测表 —— `setWindowBounds` 会把已开的 screencast 静默冻死
/// （不报错、改回去也不恢复），而帧只流向发起 start 的那条连接。**没有活跃会话就返回
/// `None`**：用户没在看投屏时不该白建一路流（也不该去连他的浏览器）。
///
/// 返回 `Option<Result<..>>` 的语义：外 `None` = 不用重建；内 `Err` = 该重建但没成。
pub fn cast_restart_if_live(session: &str, profile: &Path) -> Option<Result<String, String>> {
    let alive = live()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .contains_key(session);
    if !alive {
        return None;
    }
    Some(cast_start(session, profile).map(|url| format!("{url}&gen={}", next_generation())))
}

/// cast_close：停帧源（core 侧）+ 断开真连接；不动浏览器/profile。
pub fn cast_close(session: &str) -> Result<(), String> {
    // 保留 core 的登记项（`stop_frame_source` 只停不删）：重开时 `cast_start` 会覆盖它。
    shutdown(session);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// port 文件：`第一行 port / 第二行 browser_id`（legion-core portfile 约定）。
    fn write_port_file(dir: &Path, port: u16, id: &str) {
        std::fs::write(dir.join("cdp-port"), format!("{port}\n{id}\n")).unwrap();
    }

    #[test]
    fn debug_url_from_profile_reads_port() {
        let d = tempfile::tempdir().unwrap();
        write_port_file(d.path(), 9333, "browser-abc");
        assert_eq!(
            debug_url_from_profile(d.path()).as_deref(),
            Some("http://127.0.0.1:9333")
        );
    }

    #[test]
    fn debug_url_from_profile_missing_is_none() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(debug_url_from_profile(d.path()), None);
    }

    #[test]
    fn debug_url_from_profile_malformed_is_none() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("cdp-port"), "not-a-port\nbrowser-abc\n").unwrap();
        assert_eq!(debug_url_from_profile(d.path()), None);
    }

    /// 没有活跃会话 ⇒ 不重建（也不去连浏览器）。这条是「用户没在看投屏时别白建流」的判据。
    #[test]
    fn restart_without_live_session_is_noop() {
        let d = tempfile::tempdir().unwrap();
        // 连 cdp-port 都不写：真去建会话会报错，而这里必须直接返回 None。
        assert!(cast_restart_if_live("no-such-agent-xyz", d.path()).is_none());
    }

    /// 关一个不存在的会话不报错（幂等）：cast_close 在 tab 重挂时会被多调一次。
    #[test]
    fn close_unknown_session_is_ok() {
        assert!(cast_close("no-such-agent-xyz").is_ok());
    }

    /// 代数必须单调递增：前端靠 URL 变串重连，重复代数 = 画面换不过去。
    #[test]
    fn generation_is_monotonic() {
        let a = next_generation();
        let b = next_generation();
        assert!(b > a, "generation must increase: {a} -> {b}");
    }
}
