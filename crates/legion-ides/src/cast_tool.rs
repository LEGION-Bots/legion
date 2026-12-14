//! Phase2 · ides 侧投屏执行体：把 computer-use 的 `CastSession` 包成 core 的
//! `FrameSource`，注册到 local_server，让 `<img>` 能从 `/api/cast` 拉真帧。
//!
//! ## 为什么这不是一个 Tool（跟 browser_ex 的关键差异）
//! `legion_browser_ex` 是 **agent 调的 tool**；投屏是**用户点右栏 app**触发的壳 command。
//! 所以这里只提供纯函数，壳在 `*_cmds` 里注册成 Tauri command。agent 的 toolset 不碰它。
//!
//! ## 归属（阿呆口径③ + 煊 2026-12-14 浏览器生命周期对齐 browser app）
//! - 浏览器实例/profile 是 agent 的（`~/.legion/browser/<agent>`）。开播走 `browser_session::ensure`
//!   （活则复用、死则新建）。
//! - **停帧源与退实例是两件事，两条命令**（煊 2026-12-14 拍板解读 B）：
//!   - `cast_close` = 只停 CastSession + 注销帧源，**不动浏览器**。切 agent、cleanup 都走它，
//!     绝不因为「切走会话」把人家的浏览器退掉。
//!   - `cast_close_and_quit` = 停帧源 + 退出这个 agent 的浏览器实例，**只有用户真正关 browser-cast
//!     tab ✕ 时**前端才发。浏览器生命周期跟 browser app 对齐——关了 app 就不能让视频/脚本在后台跑。
//! - 退出只 `quit(Some(session_id), false)`：按 profile 精确反查，绝不 `quit(None)`（那是 pop 最后一个
//!   record，会误关别人的浏览器）；`purge=false` 保住磁盘 profile 的登录态，下次开还在。
//! - ⚠️ 这跟 mcp-app-dev §7.1「关 tab 不停 MCP server」不冲突：那条是 MCP server 的**进程内状态**
//!   （工作台视图不管它的生命周期）；这里退的是**浏览器进程本身**，不是一层。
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
use computer_use::browser::{BrowserCommand, BrowserOptions};
use legion_core::local_server::cast::{CastFrame, FrameEvent, FrameSource};
use serde_json::Value;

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

    // 投哪一页：`browser_session` 记住的那一页（第一次开时只有一页，就此记下）。
    // ⚠️ 以前这里 `CastSession::start(None)` 由 upstream `resolve_page` 自己选页 ——
    //    它只认「浏览器里只有一个 page」，用户一点链接开新 tab 就报错（连重建投屏
    //    都不行）。现在把 target 显式传进去：投屏、输入、导航、改窗口全部同一个 target。
    let page = crate::browser_session::current_page(profile)
        .map_err(|e| format!("认不出要投哪一页：{e}"))?;

    // ⚠️ 先断旧连接：不断开，Chrome 那边旧 screencast 还占着，新的 start 出 0 帧。
    shutdown(session);

    // ⚠️ 只填 debug_url（attach 第一优先级）+ no_command_cap。
    //    profiles_root 是 launch 用来建 profile 的，attach 用不到；误设反而可能让
    //    CastSession 去解析另一个 root 下的 profile。浏览器已经起好，这里只连它。
    let mut opts = BrowserOptions {
        debug_url: Some(debug_url),
        no_command_cap: true, // CastSession 是长会话，不能被整命令墙钟 cap 切掉
        ..Default::default()
    };
    crate::browser_session::apply_page_policy(&mut opts);
    let cast = CastSession::start(&opts, Some(page), ScreencastConfig::for_panel(PANEL))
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

/// 从 computer-use `Sessions` 的返回里，按 profile 精确找出这个 agent **还活着**的 session id。
///
/// 抽成纯函数是为了单测「绝不误伤」：只有 profile **完全相等**的那一条才算。
/// 别的 agent 的 profile 不同、用户自己的 Edge/Chrome 根本不在 managed 表里，都匹配不上。
/// 拿不到 session id 就跳过退出 —— 关 app 是幂等操作，不该因为「实例已经退了」报错。
///
/// # ⚠️ 必须按 `alive` 过滤（2026-12-14 真机踩到）
///
/// `sessions()` 列的是 `list_records()` 的**全部历史 record** —— 死掉的从不清理，
/// 而且按 `created_unix_ms` **升序**（最老的排第一）。原来这里直接 `find_map` 取第一条
/// profile 匹配的 ⇒ 拿到的是**最老那条死 record**：
///
/// - `quit(Some(死id))` 杀不到活着的 chrome（还真返回 killed=true —— 它对死 pid 早退）；
/// - 更糟：`quit` 的「不在本进程表里」分支会 `remove_port_file(&profile)` ⇒ **把活着
///   那个实例的 `cdp-port` 删了**。下次 `cast_start` → `ensure` → `launch` 读不到 port
///   file，以为没实例 ⇒ 又起一个 Chrome ⇒ 新 Chrome 发现 profile 被占立刻退出（exit 21）
///   ⇒ 「exited before its debug port opened」。
///
/// 所以：只认 `alive == true` 的；同一个 profile 理论上只有一个活实例，多条就取最新那条。
/// 一条活的都没有 ⇒ `None`（没有可退的，不猜）。
fn session_id_for_profile(sessions: &Value, profile: &Path) -> Option<String> {
    let want = profile.to_string_lossy();
    sessions
        .get("sessions")?
        .as_array()?
        .iter()
        .filter(|entry| entry.get("profile").and_then(Value::as_str) == Some(want.as_ref()))
        // alive 缺字段 ⇒ 当作不活（宁可不退，也别拿死 record 去 quit：它会顺手删活实例的 cdp-port）
        .filter(|entry| entry.get("alive").and_then(Value::as_bool) == Some(true))
        .max_by_key(|entry| {
            entry
                .get("created_unix_ms")
                .and_then(Value::as_u64)
                .unwrap_or(0)
        })
        .and_then(|entry| {
            entry
                .get("session")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
}

/// 退出这个 agent 的浏览器实例（煊 2026-12-14：浏览器生命周期跟 browser app 对齐）。
///
/// 按 profile 反查到 session id 后 `quit(Some(id), false)`：
/// - 绝不 `quit(None)` —— 那是 `list_records().pop()`，会误关别人的浏览器
///   （`browser_session.rs` 反复警告的陷阱）；
/// - `purge=false` —— per-agent profile 是登录态资产（#223），只退进程不删 profile，
///   下次开 browser app 重建实例时登录态还在。
///
/// 尽力而为：列会话/退实例失败只记 warn，不让「关 tab」这个本地动作报错。
fn quit_browser_for_profile(profile: &Path) {
    let opts = BrowserOptions::default();
    let sessions = match computer_use::browser::run(BrowserCommand::Sessions, &opts) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, "列浏览器会话失败，跳过退出实例");
            return;
        }
    };
    let Some(id) = session_id_for_profile(&sessions, profile) else {
        return; // 没有这个 agent 的活实例（从没开 / 已退）—— 幂等
    };
    match computer_use::browser::run(
        BrowserCommand::Quit {
            session: Some(id.clone()),
            purge: false,
        },
        &opts,
    ) {
        Ok(v) => {
            // ⚠️ 选中的是 alive 的 record，quit 却说没杀掉 ⇒ 不可静默（2026-12-14：
            // 旧实现选了个死 record，quit 返回 killed:true，日志里一个字都没有）。
            if v.get("killed").and_then(Value::as_bool) != Some(true) {
                tracing::warn!(session = %id, result = %v, "退出浏览器实例没杀掉（killed != true）");
            }
        }
        Err(e) => tracing::warn!(error = %e, "退出浏览器实例失败"),
    }
}

/// cast_close：停帧源（core 侧）+ 断开真连接；**不动浏览器/profile**。
///
/// 切 agent、组件 cleanup 都走这条 —— 只停这一路流，绝不退实例。
/// 用户真正关 tab 时前端另发 [`cast_close_and_quit`] 退实例。
pub fn cast_close(session: &str) -> Result<(), String> {
    // 保留 core 的登记项（`stop_frame_source` 只停不删）：重开时 `cast_start` 会覆盖它。
    shutdown(session);
    Ok(())
}

/// cast_close_and_quit：停帧源 + 退出这个 agent 的浏览器实例。
///
/// ⭐ 煊 2026-12-14 拍板解读 B：只有用户**真正关 browser-cast tab ✕**时前端才发这条。
/// 切 agent 走 `cast_close`（只停流、不退实例）。这样浏览器生命周期跟 browser app 对齐，
/// 根治「关了右栏视频还在后台响、脚本还在跑、用户不知道哪个 agent 的浏览器没关」，
/// 又不会在切会话时误退人家的浏览器。登录态靠 `purge=false` 保住磁盘 profile。
///
/// ⚠️ 跟 mcp-app-dev §7.1「关 tab 不停 MCP server」不冲突：那条是 MCP server 的进程内状态；
/// 这里退的是浏览器进程，两者不是一层，别混。
pub fn cast_close_and_quit(session: &str, profile: &Path) -> Result<(), String> {
    // 先停帧源：让在途 HTTP 流 EOF、名额归还，再退浏览器进程。
    shutdown(session);
    quit_browser_for_profile(profile);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// session_id_for_profile：只认 profile 完全相等的那一条 —— 这是「不误伤」的判据。
    #[test]
    fn session_id_matches_profile_exactly() {
        let sessions = serde_json::json!({
            "sessions": [
                { "session": "s-yan", "profile": "C:/legion/browser/yan", "alive": true },
                { "session": "s-t1", "profile": "C:/legion/browser/t1", "alive": true },
                { "session": "s-user", "profile": "C:/Users/someone/AppData/Edge", "alive": true }
            ]
        });
        assert_eq!(
            session_id_for_profile(&sessions, Path::new("C:/legion/browser/yan")).as_deref(),
            Some("s-yan"),
            "只退这个 agent 的实例"
        );
        assert_eq!(
            session_id_for_profile(&sessions, Path::new("C:/legion/browser/t1")).as_deref(),
            Some("s-t1")
        );
        assert!(
            session_id_for_profile(&sessions, Path::new("C:/legion/browser/nobody")).is_none(),
            "没开浏览器的 agent 不该退任何实例"
        );
        // 用户自己的浏览器不在 managed 表里拿不到（这里用它的 profile 反查也匹配不上 yan/t1）
        assert!(session_id_for_profile(&sessions, Path::new("D:/other/profile")).is_none());
    }

    /// 反向验证：sessions 结构里没有 sessions 数组 / 没有 profile 字段 ⇒ None（不猜、不误退）。
    #[test]
    fn session_id_returns_none_on_missing_fields() {
        assert!(session_id_for_profile(&serde_json::json!({}), Path::new("x")).is_none());
        assert!(session_id_for_profile(
            &serde_json::json!({"sessions": [{"session": "s1"}]}),
            Path::new("x")
        )
        .is_none());
    }

    /// ⭐ 真机回归（2026-12-14）：同一 profile 的历史 record 有多条，老的早死了。
    ///
    /// 真实现场：`sessions()` 按 `created_unix_ms` 升序，yan 盘上 10 条 record，
    /// 第一条是 12/12 的 pid（早不在）—— 旧实现 `find_map` 拿到的就是它，
    /// 关 browser app 时 quit 打空炮、还顺手删了活实例的 cdp-port。
    #[test]
    fn session_id_skips_dead_records_and_picks_the_alive_one() {
        let sessions = serde_json::json!({
            "sessions": [
                { "session": "s-old-dead", "profile": "C:/legion/browser/yan", "alive": false, "created_unix_ms": 1 },
                { "session": "s-new-dead", "profile": "C:/legion/browser/yan", "alive": false, "created_unix_ms": 2 },
                { "session": "s-live", "profile": "C:/legion/browser/yan", "alive": true, "created_unix_ms": 3 },
                { "session": "s-other", "profile": "C:/legion/browser/t1", "alive": true, "created_unix_ms": 4 }
            ]
        });
        assert_eq!(
            session_id_for_profile(&sessions, Path::new("C:/legion/browser/yan")).as_deref(),
            Some("s-live"),
            "死的 record 在前也不能拿它们去 quit"
        );
    }

    /// 多条活的（理论上不该有，但别靠「应该没有」）⇒ 取最新那条。
    #[test]
    fn session_id_picks_the_newest_alive() {
        let sessions = serde_json::json!({
            "sessions": [
                { "session": "s-live-old", "profile": "C:/legion/browser/yan", "alive": true, "created_unix_ms": 10 },
                { "session": "s-live-new", "profile": "C:/legion/browser/yan", "alive": true, "created_unix_ms": 20 }
            ]
        });
        assert_eq!(
            session_id_for_profile(&sessions, Path::new("C:/legion/browser/yan")).as_deref(),
            Some("s-live-new")
        );
    }

    /// 全部都是死的 ⇒ None（没东西可退，不猜）。
    #[test]
    fn session_id_is_none_when_every_record_is_dead() {
        let sessions = serde_json::json!({
            "sessions": [
                { "session": "s-dead", "profile": "C:/legion/browser/yan", "alive": false, "created_unix_ms": 1 }
            ]
        });
        assert!(session_id_for_profile(&sessions, Path::new("C:/legion/browser/yan")).is_none());
    }

    /// 缺 `alive` 字段 ⇒ 当作不活（宁可不退，也别拿死 record 去 quit）。
    #[test]
    fn session_id_treats_missing_alive_as_not_alive() {
        let sessions = serde_json::json!({
            "sessions": [
                { "session": "s-unknown", "profile": "C:/legion/browser/yan", "created_unix_ms": 1 }
            ]
        });
        assert!(session_id_for_profile(&sessions, Path::new("C:/legion/browser/yan")).is_none());
    }

    /// 代数必须单调递增：前端靠 URL 变串重连，重复代数 = 画面换不过去。
    #[test]
    fn generation_is_monotonic() {
        let a = next_generation();
        let b = next_generation();
        assert!(b > a, "generation must increase: {a} -> {b}");
    }
}
