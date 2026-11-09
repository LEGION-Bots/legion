//! 浏览器能力的**实现层**：定位 / 启动 / CDP 探测。
//!
//! 调用方请用 `super::locate()` / `super::open()` —— 这个文件是细节。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use browser_locations_core::{locate_any_stable, Browser};

use super::{BrowserError, BrowserResult, BrowserSpec, CdpTarget, OpenOptions, OpenedBrowser};

/// CDP 就绪的默认超时（秒）。
///
/// 实测参考：冷启动 Edge 约 1~3s；给 15s 是留足余量（用户机器可能很慢）。
const CDP_TIMEOUT_SECS: u64 = 15;

/// 端口扫描范围起点（ides 用的同一个区间，避开常见端口）。
const PORT_RANGE_START: u16 = 9333;
const PORT_RANGE_END: u16 = 9433;

// ─────────────────────── 定位 ───────────────────────

/// 名字 → `browser_locations_core::Browser`。
///
/// ⚠️ 只列 **Chromium 系**。Firefox / Safari 不支持 CDP，给它们开了也连不上。
fn browser_kind(name: &str) -> Option<Browser> {
    Some(match name {
        "Edge" => Browser::Edge,
        "Chrome" => Browser::Chrome,
        "Chromium" => Browser::Chromium,
        "Brave" => Browser::Brave,
        "Opera" => Browser::Opera,
        "Vivaldi" => Browser::Vivaldi,
        _ => return None,
    })
}

pub(super) fn locate_with(preferences: &[&str]) -> BrowserResult<BrowserSpec> {
    let mut tried: Vec<&str> = Vec::new();
    for name in preferences {
        let Some(kind) = browser_kind(name) else {
            continue; // 不认识的跳过（不报错：可能上层传了个未来的名字）
        };
        tried.push(name);
        if let Ok(loc) = locate_any_stable(kind) {
            return Ok(BrowserSpec {
                name: (*name).to_string(),
                path: loc.path,
            });
        }
    }

    Err(BrowserError::NotFound(format!(
        "系统里没找到可用的 Chromium 系浏览器（已尝试：{}）。\n\
         需要装一个才能开浏览器窗口 —— Edge / Chrome / Chromium 任一即可。\n\
         ⚠️ Firefox 和 Safari 不行（它们不走 CDP）。",
        tried.join(" / ")
    )))
}

// ─────────────────────── 启动 ───────────────────────

pub(super) fn open(browser: &BrowserSpec, opts: OpenOptions) -> BrowserResult<OpenedBrowser> {
    let url = to_file_url(&opts.target);

    // ⚠️ 本地路径要先确认存在 —— 否则浏览器会开一个「文件不存在」的空白页，
    //    看起来像「打开了但没内容」，比直接报错难查得多。
    //
    // ⚠️ 必须走 `file_url_to_path` 而不是自己剥前缀：`file:///C:/x` 的第三根斜杠
    //    属于 path 的根位置，只剥 `file://` 会留下 `/C:/x`，Windows 上恒判不存在（#273）。
    if let Some(p) = file_url_to_path(&url) {
        if !Path::new(p).exists() {
            return Err(BrowserError::BadTarget(format!("要打开的文件不存在：{p}")));
        }
    }

    let port = match opts.cdp_port {
        Some(p) => p,
        None => find_free_port()?,
    };

    // ⚠️ 独立 profile 是**必需的**（不是洁癖）：
    //    用户默认 profile 已被占用时，Chrome/Edge 会忽略 --remote-debugging-port，
    //    新进程直接并入已有实例 ⇒ 端口永远不通。
    let (profile, temp_profile) = match &opts.profile {
        Some(p) => {
            std::fs::create_dir_all(p)
                .map_err(|e| BrowserError::Launch(format!("建 profile 目录失败：{e}")))?;
            (p.clone(), false)
        }
        None => {
            let dir = tempfile::Builder::new()
                .prefix("legion-browser-")
                .tempdir()
                .map_err(|e| BrowserError::Launch(format!("创建临时 profile 失败：{e}")))?
                .keep();
            (dir, true)
        }
    };

    let mut cmd = Command::new(&browser.path);

    if opts.app_mode {
        // ⭐ --app：无地址栏 / 无标签栏 / 无工具栏的「应用窗口」
        cmd.arg(format!("--app={url}"));
    } else {
        cmd.arg(&url);
    }

    cmd.arg(format!("--remote-debugging-port={port}"))
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-sync")
        .arg("--disable-features=Translate,msEdgeIdentity,msImplicitSignin");

    if let Some((w, h)) = opts.window {
        cmd.arg(format!("--window-size={w},{h}"));
    }

    // 不继承 stdio：浏览器的输出对我们没用，而且继承会挂住管道
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    // ⭐⭐ **整树回收的前提**（2026-11-08，#70）。
    //
    // unix：`process_group(0)` 让浏览器成为**新进程组**的组长。
    //   ⚠️ **这一行是 `ProcessGroup::from_child_id` 的安全前提**：
    //   不设的话 pgid 会等于 legion 自己的组 ⇒ 回收时 `kill(-pgid)`
    //   会把 legion 一起杀掉。**别删**。
    crate::spawn::configure_process_group(&mut cmd);

    let child = cmd
        .spawn()
        .map_err(|e| BrowserError::Launch(format!("{}: {e}", browser.path.display())))?;

    // ⭐ 紧贴 spawn 建护栏（Windows 上这是唯一能建出 Job 的位置）
    let group = crate::spawn::ProcessGroup::attach(&child);
    let pid = child.id();

    // ⭐ 立刻登记（所有权移进 registry —— 只有那里能 wait，避免 double-wait / 僵尸）
    super::registry::register(child, group, port, profile.clone(), temp_profile);

    if !wait_cdp_ready(port, CDP_TIMEOUT_SECS) {
        return Err(BrowserError::CdpTimeout {
            port,
            seconds: CDP_TIMEOUT_SECS,
        });
    }

    // CDP 端口通了 ≠ 页面加载完了 —— 再等真正的 page 出现（最多 8s，超时不算失败）
    let _ = wait_page_ready(port, 8);

    Ok(OpenedBrowser {
        browser: browser.clone(),
        cdp_port: port,
        profile,
        temp_profile,
        pid,
        url,
    })
}

// ─────────────────────── CDP（HTTP 部分）───────────────────────

fn agent(secs: u64) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        .build();
    config.into()
}

fn get_json(port: u16, path: &str, secs: u64) -> BrowserResult<String> {
    let url = format!("http://127.0.0.1:{port}{path}");
    agent(secs)
        .get(&url)
        .call()
        .map_err(|e| BrowserError::Cdp(format!("{url}：{e}")))?
        .body_mut()
        .read_to_string()
        .map_err(|e| BrowserError::Cdp(format!("{url} 读响应：{e}")))
}

/// 等 CDP 的 HTTP 端点就绪（轮询 `/json/version`）。
pub(super) fn wait_cdp_ready(port: u16, timeout_secs: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    while Instant::now() < deadline {
        if get_json(port, "/json/version", 2).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}

/// 等**真正的页面**出现（刚 launch 时 `/json/list` 里只有扩展的 background_page）。
///
/// 实测（2026-10-17）：拉起来立刻查 `/json/list`，page target 的 `title` 是**空的**
/// —— 页面还在加载。所以要等一下，否则调用方拿到的是"有个页面但没标题"。
pub(super) fn wait_page_ready(port: u16, timeout_secs: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    while Instant::now() < deadline {
        if let Ok(ts) = list_targets(port) {
            // 优先等「有 url **且**有 title」的 page —— title 是页面**真的解析完**的信号。
            //
            // ⚠️ 实测：url 先出现，title 晚几十~几百毫秒才有。
            //    只等 url 会拿到"页面在但没标题"的状态，调用方会以为页面是空的。
            //    但要有个兜底：有些页面（比如纯 canvas）title 可能一直空 ⇒ 超时不算失败。
            if ts
                .iter()
                .any(|t| t.kind == "page" && !t.url.is_empty() && !t.title.is_empty())
            {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// 列出这个浏览器里的页面（`/json/list`）。
pub(super) fn list_targets(port: u16) -> BrowserResult<Vec<CdpTarget>> {
    let body = get_json(port, "/json/list", 3)?;
    let raw: Vec<serde_json::Value> = serde_json::from_str(&body)
        .map_err(|e| BrowserError::Cdp(format!("/json/list 不是合法 JSON：{e}")))?;

    Ok(raw
        .into_iter()
        .map(|v| CdpTarget {
            id: s(&v, "id"),
            kind: s(&v, "type"),
            title: s(&v, "title"),
            url: s(&v, "url"),
            web_socket_debugger_url: s(&v, "webSocketDebuggerUrl"),
        })
        .collect())
}

fn s(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string()
}

/// 关掉所有页面（`/json/close/{id}`，HTTP 版，不需要 WebSocket）。
///
/// ⚠️ **只关 `page` 类型的** —— 关 `service_worker` 之类会把浏览器的内部状态搞乱。
/// 返回 `true` = 至少关掉了一个。
pub(super) fn close_all_targets(port: u16) -> bool {
    let Ok(targets) = list_targets(port) else {
        return false;
    };
    let mut closed = false;
    for t in targets.iter().filter(|t| t.kind == "page") {
        let url = format!("http://127.0.0.1:{port}/json/close/{}", t.id);
        if agent(3).get(&url).call().is_ok() {
            closed = true;
        }
    }
    closed
}

// ─────────────────────── 工具 ───────────────────────

/// 找空闲端口（从 9333 起扫）。
fn find_free_port() -> BrowserResult<u16> {
    for port in PORT_RANGE_START..PORT_RANGE_END {
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return Ok(port);
        }
    }
    Err(BrowserError::Launch(format!(
        "{PORT_RANGE_START}~{PORT_RANGE_END} 端口全被占用"
    )))
}

/// 目标 → `file://` URL。
///
/// - 已经是 `http(s)://` / `file://` ⇒ 原样返回
/// - 本地路径 ⇒ 转绝对路径 + `file://`（Windows 反斜杠转正斜杠）
pub(super) fn to_file_url(target: &str) -> String {
    if target.starts_with("http://")
        || target.starts_with("https://")
        || target.starts_with("file://")
    {
        return target.to_string();
    }
    let p = Path::new(target);
    let abs: PathBuf = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(p)
    };
    let s = abs.to_string_lossy().replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

/// `file://` URL → 本地路径（`to_file_url` 的逆运算，纯函数，可单测）。
///
/// 非 `file://` 开头 ⇒ 返回 `None`（调用方据此跳过「文件存在吗」这道检查）。
///
/// # 那第三根斜杠属于谁（#273）
///
/// `file:///C:/Users/x` 的三根斜杠是两回事：
///
/// | 部分 | 属于谁 |
/// |---|---|
/// | 前两根 `//` | **scheme 分隔符**（`scheme://authority`）|
/// | 第三根 `/` | **path 的根位置**（authority 为空 ⇒ path 以 `/` 开头）|
///
/// ⇒ `trim_start_matches("file://")` 只吃前两根，第三根就落到盘符前面变成 `/C:/x`。
/// 而 `Path::new("/C:/x").exists()` 在 Windows 上**恒为 false** ⇒ 恒报「文件不存在」。
///
/// ⚠️ 用 `strip_prefix` 而不是 `trim_start_matches`：后者**会重复剥**，
/// `file://file://x` 会被剥两次变成 `x`。URL 里 `file://` 只该出现一次。
///
/// ⚠️ 已知未覆盖：`file://server/share`（带 authority 的 UNC 形态）。
/// 这里会把 `server/share` 当相对路径返回 —— 与本次修复前的行为一致，未扩大范围。
pub(super) fn file_url_to_path(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("file://")?;

    // Windows 盘符形态：`/C:/x` ⇒ `C:/x`
    // 判据：前导 `/` + 单字母 + `:`。macOS/Linux 的 `/Users/x` 不满足 ⇒ 原样保留前导斜杠。
    if let Some(tail) = rest.strip_prefix('/') {
        let b = tail.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return Some(tail);
        }
    }

    Some(rest)
}
