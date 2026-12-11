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

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use computer_use::browser::cast::{CastEvent, CastSession, ScreencastConfig, Size};
use computer_use::browser::BrowserOptions;
use legion_core::local_server::cast::{CastFrame, FrameEvent, FrameSource};

/// 固定 capture 请求值（阿呆 §4④：只是请求值，不开 emulation；画质按实际 css）。
const PANEL: Size = Size::new(1000, 700);

/// 把 `CastSession` 包成 core 的帧源。
///
/// `CastEvent::Frame` → `FrameEvent::Frame`（只取 jpeg 字节，css/frame 留给输入回传）；
/// `Ended` → `Ended`；`None`（静止页）→ `None`，三态不揉。
struct CastSessionSource {
    session: CastSession,
    stopped: AtomicBool,
}

impl FrameSource for CastSessionSource {
    fn next_event(&self, timeout: Duration) -> Option<FrameEvent> {
        if self.stopped.load(Ordering::Relaxed) {
            return Some(FrameEvent::Ended);
        }
        match self.session.next(timeout) {
            Some(CastEvent::Frame(frame)) => {
                Some(FrameEvent::Frame(CastFrame { jpeg: frame.bytes }))
            }
            Some(CastEvent::Ended { .. }) => Some(FrameEvent::Ended),
            None => None,
        }
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        // CastSession 的 Drop 会设它自己的 stop flag；这里不必 close()（会阻塞等线程，
        // 而 core 的帧泵一旦见 Ended 就退出，不需要我们 join）。
    }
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

/// cast_start：attach 到 agent 浏览器 → 建 CastSession → 注册成帧源 → 返回投屏 URL。
///
/// `session` 参数即 core registry 的 key，用 agentId（浏览器 per-agent，同一时刻一条流）。
/// agent 没开浏览器时返回明确错误（前端据此显示空态）。
pub fn cast_start(session: &str, profile: &Path) -> Result<String, String> {
    let debug_url = debug_url_from_profile(profile).ok_or_else(|| {
        "agent 还没打开浏览器（读不到 cdp-port）—— 先用浏览器工具 open 再投屏".to_string()
    })?;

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
    srv.register_frame_source(
        session,
        Arc::new(CastSessionSource {
            session: cast,
            stopped: AtomicBool::new(false),
        }),
    );
    Ok(srv.cast_url(session))
}

/// cast_close：停帧源（core 侧），让帧泵退出、名额归还；不动浏览器/profile。
pub fn cast_close(session: &str) -> Result<(), String> {
    let srv =
        legion_core::local_server::global().ok_or_else(|| "local_server 还没启动".to_string())?;
    srv.stop_frame_source(session);
    // 不 unregister：保留登记便于重开，且 stop 已让帧泵 EOF。profile 绝不碰。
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
}
