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

/// 统一给 legion 的浏览器连接装「单一页面」策略：
/// 网页里的链接收敛到当前页，真 popup（扫码/支付）保留。
///
/// ## 为什么不散在各处各写一次
/// 这是 per-agent 单例浏览器的**宿主策略**（一浏览器一页面、人机同一页），不是某条
/// 命令的局部选项。五个入口（投屏 / 导航 / 改窗口 / 投屏输入 / agent tool）只要
/// 有一处漏装，用户在那个入口点链接就又会开出新 tab —— 这正是 2026-12-12 那次
/// 「multiple page targets」的成因。所以只留这一个开关，谁建 BrowserOptions 谁调它。
///
/// 放在 `computer_use::BrowserOptions` 层、不在 CLI/MCP 暴露：agent 不该拿到
/// 「改变浏览器怎么用」的开关，它只管下语义动作。
pub fn apply_page_policy(opts: &mut browser::BrowserOptions) {
    opts.single_page = true;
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
        &{
            let mut opts = BrowserOptions::default();
            apply_page_policy(&mut opts);
            opts
        },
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

/// 当前页面文件名（跟 `cdp-port` 并列放在 profile 根下）。
///
/// 跟 `cdp-port` 同一个理由：Chromium 不清理 root 下它不认识的普通文件（实测），
/// 而它自己管理的子目录我们不碰。
const CURRENT_PAGE_FILE: &str = "current-page";

/// 这个 agent 浏览器**当前服务的那一页**（CDP target id）。
///
/// # 为什么需要「当前页面」这个概念（2026-12-12 真机）
///
/// 投屏看的、用户点的、agent 操作的必须是**同一页**。以前每条命令都传 `target: None`，
/// 靠「浏览器里只有一个 page」这个隐含前提选页 —— 用户一点链接开出新 tab，前提就破了，
/// 所有命令一起失败：
///
/// ```text
/// 百度首页点一条新闻 → 打开 news.baidu.com 新 tab
/// → 投屏里点/滚 全报 `multiple page targets: ...`（cast_input 第一步读视口就撞）
/// ```
///
/// # 认页顺序（不猜，但也不因多 tab 就废）
///
/// 1. `current-page` 记着的那一页还活着 ⇒ 就是它；
/// 2. 只剩一页 ⇒ 就是它，顺手记下来（这一页从此有名字）；
/// 3. 多页且记着的那个不在了 ⇒ 明确报错并列出来，让人处理。
///
/// 第 2 步是这套东西能自愈的关键：用户第一次点开右栏投屏时浏览器里只有一页，
/// 这一页就此被记住；之后他再点开多少 tab，投屏都还认这一页。浏览器重启后 target id
/// 全变 ⇒ 记的那个失效 ⇒ 回到第 2 步（单页）或第 3 步（多页报错）。
pub fn current_page(profile: &Path) -> Result<String, String> {
    let (port, _browser_id) =
        legion_core::browser::portfile::read_port_file(profile).ok_or_else(|| {
            "agent 还没打开浏览器（读不到 cdp-port）—— 先让这个伙伴开一个浏览器".to_string()
        })?;
    let targets = legion_core::browser::launch::list_targets(port)
        .map_err(|e| format!("列浏览器页面失败（cdp-port {port} 没有应答）：{e}"))?;
    let pages: Vec<_> = targets.into_iter().filter(|t| t.kind == "page").collect();
    if pages.is_empty() {
        return Err("agent 的浏览器里没有页面 —— 先打开一个页面".to_string());
    }

    if let Some(remembered) = read_current_page(profile) {
        if pages.iter().any(|t| t.id == remembered) {
            return Ok(remembered);
        }
    }

    if pages.len() == 1 {
        let only = pages[0].id.clone();
        write_current_page(profile, &only);
        return Ok(only);
    }

    Err(format!(
        "浏览器里开着 {} 个页面，认不出投屏看的是哪一个 —— 先关掉多余的再试：{}",
        pages.len(),
        pages
            .iter()
            .map(|t| format!("{} ({})", t.id, t.url))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

fn current_page_file(profile: &Path) -> PathBuf {
    profile.join(CURRENT_PAGE_FILE)
}

fn read_current_page(profile: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(current_page_file(profile)).ok()?;
    let id = raw.trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

/// 记住当前页面。**尽力而为**：记不住只是下次要求单页，
/// 不该让一条已经在路上的输入/导航命令因此失败。
fn write_current_page(profile: &Path, target_id: &str) {
    if let Err(e) = std::fs::write(current_page_file(profile), target_id) {
        tracing::debug!(error = %e, "记当前页面失败（不影响本次命令）");
    }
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

    /// 多 tab：记住了哪一页就认哪一页。
    ///
    /// 这条钉的是 2026-12-12 真机：百度首页点新闻 → 开出 `news.baidu.com` 新 tab
    /// → 投屏里点/滚/导航全报 `multiple page targets`。
    #[test]
    fn current_page_picks_remembered_page_among_many() {
        let (port, server) = serve_json_list(&[
            ("TAB_A", "https://www.baidu.com/"),
            ("TAB_B", "https://news.baidu.com/"),
        ]);
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("cdp-port"), format!("{port}\nbrowser-x\n")).unwrap();

        // 没记过 + 多页 ⇒ 不猜，明确报错（猜错就是 t3 那起事故的形状）
        let err = current_page(d.path()).expect_err("多页且没记过时不能静默挑一个");
        assert!(err.contains("2 个页面"), "{err}");

        // 记过且还在 ⇒ 就是它，不管旁边有多少 tab
        write_current_page(d.path(), "TAB_B");
        assert_eq!(
            current_page(d.path()).unwrap(),
            "TAB_B",
            "记住的那一页还在时，多 tab 不能把它报成错"
        );

        drop(server);
    }

    /// 记的那一页已经没了（浏览器重启 / 用户关了 tab）⇒ 单页时自动接管并重新记下。
    #[test]
    fn current_page_adopts_single_page_when_remembered_is_gone() {
        let (port, server) = serve_json_list(&[("FRESH", "https://example.com/")]);
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("cdp-port"), format!("{port}\nbrowser-x\n")).unwrap();
        write_current_page(d.path(), "STALE_FROM_LAST_RUN");

        assert_eq!(current_page(d.path()).unwrap(), "FRESH");
        assert_eq!(
            read_current_page(d.path()).as_deref(),
            Some("FRESH"),
            "接管后要重新记下，否则下次多 tab 又会认不出"
        );

        drop(server);
    }

    /// 起一个只答 `/json/list` 的假 CDP 端点。
    ///
    /// ⚠️ 要接**多次**：一个测试里 `current_page` 会被调不止一次（先报错、再认页）。
    /// 只接一次的话，第二次连接会失败 —— 测试变成时绿时红，比不写还差。
    fn serve_json_list(pages: &[(&str, &str)]) -> (u16, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};

        let body = serde_json::json!(pages
            .iter()
            .map(|(id, url)| serde_json::json!({
                "id": id,
                "type": "page",
                "title": "",
                "url": url,
                "webSocketDebuggerUrl": format!("ws://127.0.0.1/devtools/page/{id}"),
            }))
            .collect::<Vec<_>>())
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept() else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf);
                let _ = sock.write_all(response.as_bytes());
            }
        });
        (port, handle)
    }

    /// `current-page` 读回来是 trim 过的；空白文件当没记（不编一个空 target）。
    #[test]
    fn current_page_file_roundtrip_and_blank_is_none() {
        let d = tempfile::tempdir().unwrap();
        assert!(read_current_page(d.path()).is_none(), "没写过就是 None");

        write_current_page(d.path(), "A1B2C3");
        assert_eq!(read_current_page(d.path()).as_deref(), Some("A1B2C3"));

        // 尾随换行（手写/echo 写过）不能变成另一个 target id
        std::fs::write(current_page_file(d.path()), "A1B2C3\r\n").unwrap();
        assert_eq!(read_current_page(d.path()).as_deref(), Some("A1B2C3"));

        std::fs::write(current_page_file(d.path()), "   \n").unwrap();
        assert!(
            read_current_page(d.path()).is_none(),
            "空白文件必须当没记 —— 否则会拿一个空 target 去连"
        );
    }

    /// 僵尸端口：port 文件还在，但那里**不是一个可用的 CDP 端点**。
    ///
    /// 这条钉的是 2026-12-12 用户报的「右侧栏点开浏览器提示报错无法打开」：
    /// 当时 `cast_start` 只读 port 文件不验活，僵尸文件一路漏到 chromiumoxide，
    /// 变成裸英文 `NoResponse`。现在必须在这一层就被挡成 `None`（走友好空态）。
    ///
    /// ⚠️ 不要用「bind 一个空闲端口再关掉」来造僵尸：那种端口的连接受
    /// Windows/Linux 调度影响，有时秒拒、有时卡到超时，测试时绿时红。
    /// 这里改用一个**自己控制**的 listener：接上来就关，保证 `get_json` 一定读不到
    /// HTTP 响应 —— 这正是「端口有人占着、但不是 CDP」的形状。
    #[test]
    fn attach_from_disk_dead_port_is_none() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // ❗ 不 join 这个线程：探活一旦被拿掉，就没人来连，join 会永久阻塞（测试挂死）。
        // 接上来就关，保证 `get_json` 读不到 HTTP 响应 —— 这正是「端口有人占着、但不是 CDP」。
        std::thread::spawn(move || {
            if let Ok((sock, _)) = listener.accept() {
                drop(sock);
            }
        });

        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("cdp-port"), format!("{port}\nbrowser-dead\n")).unwrap();
        assert!(
            attach_from_disk(d.path()).is_none(),
            "探活不通时不能返回 Session —— 否则僵尸又会漏到 CDP 层"
        );
    }
}
