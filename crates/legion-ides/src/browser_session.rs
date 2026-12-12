//! per-agent 单例浏览器的**统一入口** —— 「ensure：活着就直连，死了/没有才建」。
//!
//! # 为什么需要这一层（煊 2026-12-12 拍板）
//!
//! 三条路以前各写一套判断，才有了「右侧栏报无法打开」和「agent open 冲掉用户进度」：
//! - agent `open`：曾在 Launch 前先 take+Quit（`browser_tool_ex`），把 computer-use 天生
//!   的复用亲手毁掉；
//! - agent `snapshot/eval`：内存 handle 为空就报「先 open」，接手不了用户在右栏开的浏览器；
//! - 用户点右栏投屏：`cast_start` 只读 cdp-port，僵尸/没开就裸报错，也不会创建。
//!
//! 而 computer-use 的 `BrowserCommand::Launch` **本身就是 ensure**（`launch.rs:394-416`）：
//! profile 上有活实例就 `adopt`（`reused:true`、原 cdp_url、**不导航不重启**），僵尸就清理
//! 重建，还带 fingerprint 三重防串号。本模块只做薄封装 + 一条统一语义。
//!
//! # 所有权（关键，别删）
//!
//! [`Session::session`] 为 `None` = **接手的别人的浏览器**（adopt / 磁盘 attach）。
//! 这种 handle 绝不 Quit：`computer_use::launch::quit(None)` 会 `list_records().pop()`
//! 关掉本进程**最后一个**会话 —— agent 接手后关掉用户正在用的浏览器就是这么来的。
//! 只有本进程 Launch 出来的（有真实 session id）才拥有、才 Quit。

use std::path::{Path, PathBuf};

use computer_use::browser::{self, BrowserCommand, BrowserOptions};

/// 一条可 attach 的浏览器会话端点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// 填进 `BrowserOptions.debug_url` 的 HTTP 端点。
    pub cdp_url: String,
    /// 本进程 Launch 时的真实 session id；`None` = 接手的，不拥有、不 Quit。
    pub session: Option<String>,
    /// 最终用的 per-agent profile 路径。
    pub profile: PathBuf,
    /// true = 复用了活实例（没新建、没导航）。
    pub reused: bool,
}

impl Session {
    /// 是否由本进程拥有、可以 Quit。判据：有真实 session id。
    pub fn owned(&self) -> bool {
        self.session.is_some()
    }
}

/// ensure：profile 上有活浏览器就直连，没有/死了才建。
///
/// `url` 只在**新建**时生效（computer-use 在 adopt 路径直接返回、忽略 url）——
/// 这正是「复用不冲掉对方当前页」的语义：人先开并登录，agent 接手时看到同一页。
/// agent 想换页用 `eval(location.href=…)` 或 `cast_nav`，不靠 open 重启。
pub fn ensure(profile: &Path, url: Option<String>, headless: bool) -> Result<Session, String> {
    let value = browser::run(
        BrowserCommand::Launch {
            browser: None,
            headless,
            profile: Some(profile.display().to_string()),
            owner: None,
            port: None,
            window_size: None,
            url,
        },
        &BrowserOptions::default(),
    )
    .map_err(|e| format!("确保浏览器实例失败：{e}"))?;

    let cdp_url = value["cdp_url"]
        .as_str()
        .ok_or_else(|| "launch 没返回 cdp_url".to_string())?
        .to_string();
    // adopt 路径的 session 可能查不到（跨进程 / records 不在）——降级为「接手、不拥有」，
    // 宁可不主动关，也不冒 quit(None) 误关最后一个会话的险。
    let session = value["session"].as_str().map(str::to_string);
    let reused = value["reused"].as_bool().unwrap_or(false);
    let resolved_profile = value["profile"]
        .as_str()
        .map(PathBuf::from)
        .unwrap_or_else(|| profile.to_path_buf());

    Ok(Session {
        cdp_url,
        session,
        profile: resolved_profile,
        reused,
    })
}

/// 只从磁盘 cdp-port **接手**一个已存在的实例：不 Launch、不导航、不拥有。
///
/// 用途：agent 的 tool 内存 handle 为空、但用户已在右栏开了浏览器（煊的例子1）。
/// 先 `list_targets` 探活，挡掉「进程死了但 port 文件还在」的僵尸，避免假成功。
/// 返回的 `session=None` ⇒ 调用方持有它时不会 Quit。
pub fn attach_from_disk(profile: &Path) -> Option<Session> {
    let (port, _browser_id) = legion_core::browser::portfile::read_port_file(profile)?;
    legion_core::browser::launch::list_targets(port).ok()?;
    Some(Session {
        cdp_url: format!("http://127.0.0.1:{port}"),
        session: None,
        profile: profile.to_path_buf(),
        reused: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_requires_real_session() {
        let owned = Session {
            cdp_url: "http://127.0.0.1:9333".into(),
            session: Some("browser-123".into()),
            profile: PathBuf::from("p"),
            reused: false,
        };
        let attached = Session {
            cdp_url: "http://127.0.0.1:9333".into(),
            session: None,
            profile: PathBuf::from("p"),
            reused: true,
        };
        assert!(owned.owned(), "本进程 Launch 的才拥有");
        assert!(!attached.owned(), "接手的浏览器不拥有 —— 绝不 Quit");
    }

    #[test]
    fn attach_from_disk_missing_port_file_is_none() {
        let d = tempfile::tempdir().unwrap();
        assert!(attach_from_disk(d.path()).is_none());
    }
}
