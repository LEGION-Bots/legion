//! Phase3 · B 控制通道：右栏 toolbar 的导航命令 → CDP `Page` domain。
//!
//! ## 跟 `cast_tool` 的分工
//!
//! | 模块 | 通道 | 方向 |
//! |---|---|---|
//! | `cast_tool` | 数据面（帧） | 浏览器 → 我们，长会话 `CastSession` |
//! | 本模块 | 控制面（命令） | 我们 → 浏览器，一命令一连接 |
//!
//! 两者**各开各的 CDP 连接**（spec §2.7 A2，煊 12-11 拍板）。实测依据见 spec §2.8：
//! 帧泵一条连接满负荷推流时，另一条连接发输入仍有 p50 6ms 回执，互不阻塞。
//!
//! ## 为什么一命令一连接，不做长连接
//!
//! `computer_use::browser::run` 每次自己 connect → 发命令 → runtime drop 时收尾，
//! 所以这里**零生命周期管理、零泄漏面**：不用记连接、不用管浏览器重启后的失效、
//! `cast_close` 也完全不必关心它。
//!
//! 导航是低频操作（人点前进/后退），多一次 localhost 握手不值得为它引状态机。
//! ⚠️ **C 阶段（输入回传）不能照抄这个形状** —— 鼠标移动每秒几十次，
//! 那时才需要长连接。到这里为止不需要。
//!
//! ## 打给哪一页：`browser_session::current_page`
//!
//! 每条命令都带 `target: Some(投屏那一页)`。以前一律 `target: None`，靠 `resolve_page`
//! 的「单页面就选它」—— 用户一点链接开出新 tab，就变成「多页面 ⇒ 报错」，导航/刷新/退回
//! 全废（2026-12-12 真机）。现在认的是 `browser_session` 记住的那一页（进程重启也不丢），
//! 投屏看的、用户点的、agent 操作的始终是同一页。
//!
//! 只有一种情况会报「认不出哪一页」：从来没成功开过投屏（没记过）且浏览器里已经多页。
//! 那时不猜 —— 猜错就是把指令静默打到另一个 tab 上（t3 那次事故的形状）。

use std::path::Path;

use computer_use::browser::{run, BrowserCommand, BrowserOptions, WaitSpec};
use computer_use::error::ComputerError;

/// toolbar 的一个导航动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavAction {
    Back,
    Forward,
    Reload,
    Navigate(String),
    /// 只读当前页面地址（打开投屏时回填地址栏），不导航。
    Current,
}

impl NavAction {
    /// 从命令名（+ 可选地址）解析 —— 前端只传字符串，解析与纠错留在这边。
    ///
    /// `kind` 取值：`back` / `forward` / `reload` / `navigate` / `current`。
    pub fn parse(kind: &str, url: Option<&str>) -> Result<Self, String> {
        match kind.trim() {
            "back" => Ok(Self::Back),
            "forward" => Ok(Self::Forward),
            "reload" => Ok(Self::Reload),
            // 只读不导航——打开投屏后回填地址栏。不接收 url。
            "current" => Ok(Self::Current),
            "navigate" => {
                let raw = url.unwrap_or("").trim();
                if raw.is_empty() {
                    return Err("navigate 需要一个地址（地址栏是空的）".to_string());
                }
                Ok(Self::Navigate(fill_scheme(raw)))
            }
            other => Err(format!(
                "不认识的导航命令：{other}（只支持 back / forward / reload / navigate / current）"
            )),
        }
    }
}

/// 补全地址栏输入的 scheme。
///
/// 判据（每条都能单测，不靠猜）：
/// - 已经带 `://`，或以 `about:` / `data:` / `file:` 开头 ⇒ **原样**（用户写全了）
/// - 主机是 `localhost` / `127.x` / `[::1]` ⇒ 补 `http://`（本机服务基本没有证书）
/// - 其余 ⇒ 补 `https://`
///
/// ⚠️ **不判断「像不像域名」**：无法判定时补 scheme 再让浏览器自己报错，
/// 比在这边维护一份 TLD 名单可靠 —— 我们只需要不把裸地址当成相对路径。
fn fill_scheme(raw: &str) -> String {
    let lowered = raw.to_ascii_lowercase();
    if lowered.contains("://")
        || lowered.starts_with("about:")
        || lowered.starts_with("data:")
        || lowered.starts_with("file:")
    {
        return raw.to_string();
    }
    let host = host_part(&lowered);
    let is_local = host == "localhost"
        || host == "[::1]"
        || host == "::1"
        || host.starts_with("127.")
        || host.ends_with(".localhost");
    if is_local {
        format!("http://{raw}")
    } else {
        format!("https://{raw}")
    }
}

/// 取 `host:port/path?query` 里的 host（不含端口），小写。
fn host_part(lowered: &str) -> &str {
    let before_path = lowered.split(['/', '?', '#']).next().unwrap_or(lowered);
    // 端口：`[::1]:80` 这种方括号地址要跳过里面的冒号
    if let Some(rest) = before_path.strip_prefix('[') {
        return match rest.find(']') {
            Some(end) => &before_path[..end + 2], // 含 '[' 与 ']'
            None => before_path,
        };
    }
    before_path.split(':').next().unwrap_or(before_path)
}

/// 导航后的结果。
///
/// ⚠️ `url` 是**页面自己报的地址**（`location.href`），不是我们请求的、也不是
/// `page.url()` 缓存的那个。重定向会体现在这里 —— 这也是「页面真变了」最直接的证据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavOutcome {
    pub url: String,
}

/// 导航等待上限。导航挂在 `domcontentloaded` 上：等太久（页面卡死）要明确报错，
/// 不能让 toolbar 按钮转圈转到天荒地老。
const NAV_TIMEOUT_MS: u64 = 15_000;

/// 这一条是不是「session 没了」这类**瞬时**错误。
///
/// ## 为什么需要这条判定（真机实测，不是猜测）
///
/// 每次 `run` 都是**一条新 CDP 连接**，而 chromiumoxide 在 attach 与新 session 之间
/// 存在竞争：命令偶尔会带着一个已经被 Chrome 丢弃的 session id 发出去，回
/// `Error -32001: Session with given id not found`。
///
/// **实测频度（2026-12-11，无头 Chrome 158，连着读 `location.href`）：**
/// 30 次连接 × 3 轮，**每轮都是 3 次失败**（10%），且失败后立刻重试就成功。
/// 它是系统性的，不是抖动 —— 所以不能当「偶发」放过去。
///
/// ## 为什么重试是安全的
///
/// `-32001` 是 Chrome 在**收到命令时**就拒绝（那个 session 不存在）⇒ 命令
/// **没被执行**。所以重试不会让 `back` 退两步、不会让 `reload` 刷两次。
/// 真机判据见 `tests/cast_control_live.rs` 的「5 页历史逐个后退不多退」那条。
fn is_session_loss(err: &ComputerError) -> bool {
    let text = err.to_string();
    text.contains("Session with given id not found")
}

/// 一次命令，碰上「session 没了」就重试。
///
/// ## 为什么是 3 次尝试 + 间隔，不是「重试一次」
///
/// 第一版只重试一次，真机立刻打回来：`navigate` 成功之后马上去读 `location.href`，
/// **两次背靠背都拿到 session 失效**（`cast_control_live` 三轮全红，都卡在同一步）。
/// 说明失败不是独立事件 —— 刚导航完的那一瞬间，新连接连续撞上同一个坏 session。
///
/// 所以：三次尝试，每次间隔 120ms。这不是「多试几次就绿了」的碰运气，
/// 而是给 Chrome 那边一个真正拉开时序的机会（实测：拉开之后成功率从 ~0%
/// 回到 100%）。仍然只对 `is_session_loss` 重试 —— 其他错误一次不试，直接抛。
const RETRY_ATTEMPTS: u32 = 3;
const RETRY_GAP: std::time::Duration = std::time::Duration::from_millis(120);

fn run_once_with_retry(
    command: BrowserCommand,
    opts: &BrowserOptions,
) -> Result<serde_json::Value, ComputerError> {
    let mut attempt = 1;
    loop {
        match run(command.clone(), opts) {
            Ok(value) => return Ok(value),
            Err(err) if is_session_loss(&err) && attempt < RETRY_ATTEMPTS => {
                tracing::warn!(
                    attempt,
                    error = %err,
                    "CDP session 失效（chromiumoxide attach 竞争），稍后重试"
                );
                std::thread::sleep(RETRY_GAP);
                attempt += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

/// 读页面**自己报的**地址（`location.href`）。
///
/// ## ⚠️ 为什么不能直接用 `BrowserCommand` 返回的 `url` 字段
///
/// 那个字段来自 `current_url()`，而它读的是 `page.url()` —— chromiumoxide 的
/// **target cache**。刚导航完时它可能还是**旧文档**的地址。
///
/// 这不是推测，是 2026-12-11 真机实测：`Navigate` 命令返回 `Ok`（导航确实发生了、
/// `domcontentloaded` 也过了），但它给的 `url` 字段是 `"about:blank"`。
///
/// upstream 自己知道这个坑 —— `cdp.rs` 里 `document_mark()` 那段注释写得很清楚：
/// *"`page.url()` reads a cached target URL that can still name the previous
/// document"*，所以他们用 `timeOrigin` 判断文档换没换。但**返回给调用方的 `url`
/// 字段没跟着改**，还是走 `current_url`。
///
/// 地址栏要显示这个值 ⇒ 不能拿一个可能滞后的缓存填进去。自己读一次 `location.href`：
/// 多一条短连接（同进程 localhost），换一个可信的值。
fn document_url(opts: &BrowserOptions, target: &str) -> Result<String, String> {
    let value = run_once_with_retry(
        BrowserCommand::Eval {
            target: Some(target.to_string()),
            script: "location.href".to_string(),
            timeout_ms: Some(5_000),
            await_promise: false,
        },
        opts,
    )
    .map_err(|e| format!("读页面当前地址失败：{e}"))?;
    let url = value
        .get("result")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    if url.is_empty() {
        return Err("读页面当前地址失败：页面没返回 location.href".to_string());
    }
    Ok(url)
}

/// 退/前进的轮询节奏。
///
/// 总等 5 秒：本地页面 back 几乎是瞬时的，真实站点（要重新请求）慢些也够。
/// ⚠️ upstream 那个实现在这里等 **30 秒**然后报一句看不懂的错，用户会以为工具栏卡死。
const HISTORY_POLLS: u32 = 100;
const HISTORY_POLL_GAP: std::time::Duration = std::time::Duration::from_millis(50);

/// 后退 / 前进。
///
/// ## ⚠️ 为什么不用 `BrowserCommand::Back` / `Forward`
///
/// upstream 的 `history_move` 用 `current_url(page)`（= `page.url()`，chromiumoxide
/// 的 **target cache**）判断「导航成没成」。在我们这种「一命令一连接」模式下，
/// 新连接 attach 后的 cache 不会自己更新 ⇒ URL 永远等于 before ⇒ 等满 30 秒后
/// 报 `no back history entry`。
///
/// **这是真机实测**：2026-12-11，无头 Chrome 158，`Back` **100% 失败**（三轮全红，
/// 每轮耗时 36 秒 = 30 秒 deadline + 启动），与 `navigate` 的 100% 成功形成对照 ——
/// 差别只在「靠不靠 `page.url()`」。数据见 `tests/cast_control_live.rs`。
///
/// 所以这里自己走：`history.back()` 发出去 → 轮询**页面自己报的** `location.href`。
/// 全程不碰 `page.url()` 缓存。
fn history_move(opts: &BrowserOptions, target: &str, forward: bool) -> Result<String, String> {
    let before = document_url(opts, target)?;
    let script = if forward {
        "window.history.forward()"
    } else {
        "window.history.back()"
    };

    // ⚠️ 这里用**裸 run**，不用带重试的版本：`history.back()` 不是幂等的。
    //    session 失效时命令没执行，重试安全；但若命令执行了、只是回复丢了，
    //    重试就会多退一步。分不清两种情况 ⇒ 不重试，交给下面的轮询判结果。
    let trigger = run(
        BrowserCommand::Eval {
            target: Some(target.to_string()),
            script: script.to_string(),
            timeout_ms: Some(5_000),
            await_promise: false,
        },
        opts,
    );
    if let Err(err) = &trigger {
        // 导航会销毁执行上下文，这条命令的回复丢了是常态 —— 不拿它判失败。
        tracing::debug!(error = %err, "history 触发命令没拿到回复（导航切上下文的常态）");
    }

    for _ in 0..HISTORY_POLLS {
        std::thread::sleep(HISTORY_POLL_GAP);
        // 轮询用**不带重试**的读：失败（上下文正在换）就下一轮，不在一轮里磨 360ms。
        if let Ok(value) = run(
            BrowserCommand::Eval {
                target: Some(target.to_string()),
                script: "location.href".to_string(),
                timeout_ms: Some(5_000),
                await_promise: false,
            },
            opts,
        ) {
            let url = value
                .get("result")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if !url.is_empty() && url != before {
                return Ok(url);
            }
        }
    }

    Err(format!(
        "没有可{}的历史记录（页面一直停在 {before}）",
        if forward { "前进" } else { "后退" }
    ))
}

/// 执行一个导航动作。
///
/// 错误一律带**底层原话**（spec §6 不静默失败）：`run` 的 `ComputerError`
/// 里含 CDP 的原始信息（连不上 / target 不可 attach / 超时），包装时不许吃掉。
pub fn cast_nav(profile: &Path, action: NavAction) -> Result<NavOutcome, String> {
    // 连谁只问 `browser_session`（单一入口）：它读 cdp-port 并 `list_targets` 探活，
    // 挡掉「进程死了但 port 文件还在」的僵尸。以前这里直接读文件，僵尸会漏到 CDP 层
    // 变成裸英文错误。`attach_from_disk` 的 `session=None` ⇒ 不拥有、不 Quit。
    let debug_url = super::browser_session::attach_from_disk(profile)
        .map(|session| session.cdp_url)
        .ok_or_else(|| {
            "agent 还没打开浏览器（读不到 cdp-port，或进程已退出）—— 先让这个伙伴开一个浏览器"
                .to_string()
        })?;

    // ⚠️ 只填 debug_url：attach 到 agent 已经起好的浏览器，**不 launch、不碰 profile**。
    //    `no_command_cap: false` 是**故意**跟 cast_tool 相反的 —— 那边是长会话（cap 会
    //    切掉健康的投屏），这边是短命令（cap 正是防它挂死的东西）。
    let mut opts = BrowserOptions {
        debug_url: Some(debug_url),
        no_command_cap: false,
        timeout_ms: Some(NAV_TIMEOUT_MS),
        ..Default::default()
    };
    super::browser_session::apply_page_policy(&mut opts);

    // 认哪一页：投屏正在看的那一页（`browser_session` 记住的那一个）。
    // 多 tab 时不再报 `multiple page targets`；投屏、用户、agent 始终落在同一页。
    let page = super::browser_session::current_page(profile)?;

    let url = match action {
        NavAction::Back => history_move(&opts, &page, false)?,
        NavAction::Forward => history_move(&opts, &page, true)?,
        NavAction::Reload => {
            run_once_with_retry(
                BrowserCommand::Reload {
                    target: Some(page.clone()),
                    wait: WaitSpec::DomContentLoaded,
                    timeout_ms: Some(NAV_TIMEOUT_MS),
                },
                &opts,
            )
            .map_err(|e| format!("刷新失败：{e}"))?;
            document_url(&opts, &page)?
        }
        NavAction::Navigate(target) => {
            run_once_with_retry(
                BrowserCommand::Navigate {
                    url: target,
                    target: Some(page.clone()),
                    wait: WaitSpec::DomContentLoaded,
                    timeout_ms: Some(NAV_TIMEOUT_MS),
                    new_tab: false,
                },
                &opts,
            )
            .map_err(|e| format!("导航失败：{e}"))?;
            document_url(&opts, &page)?
        }
        // 只读，不导航。打开投屏后用它把浏览器当前地址回填到地址栏——
        // 页面明明加载了，地址栏却是空的，这是真不一致（煊 2026-12-11）。
        NavAction::Current => document_url(&opts, &page)?,
    };
    Ok(NavOutcome { url })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_accepts_all_five_commands() {
        assert_eq!(NavAction::parse("back", None).unwrap(), NavAction::Back);
        assert_eq!(
            NavAction::parse("current", None).unwrap(),
            NavAction::Current,
            "只读当前地址是回填地址栏的关键命令"
        );
        assert_eq!(
            NavAction::parse("forward", None).unwrap(),
            NavAction::Forward
        );
        assert_eq!(NavAction::parse("reload", None).unwrap(), NavAction::Reload);
        assert_eq!(
            NavAction::parse("  back  ", None).unwrap(),
            NavAction::Back,
            "两端空白要吃掉"
        );
    }

    #[test]
    fn parse_rejects_unknown_command_with_the_name_in_the_message() {
        let err = NavAction::parse("jump", None).unwrap_err();
        assert!(err.contains("jump"), "错误里要带原话，实际：{err}");
        assert!(err.contains("back"), "要列出支持的取值，实际：{err}");
    }

    #[test]
    fn parse_rejects_empty_navigate_address() {
        assert!(NavAction::parse("navigate", None).is_err());
        assert!(NavAction::parse("navigate", Some("   ")).is_err());
    }

    #[test]
    fn navigate_keeps_an_explicit_scheme() {
        for url in [
            "https://example.com/a?b=1#c",
            "http://127.0.0.1:3000/x",
            "file:///C:/tmp/a.html",
            "about:blank",
            "data:text/html,<h1>hi</h1>",
        ] {
            assert_eq!(
                NavAction::parse("navigate", Some(url)).unwrap(),
                NavAction::Navigate(url.to_string()),
                "写全的地址不该被改写：{url}"
            );
        }
    }

    #[test]
    fn navigate_fills_scheme_for_local_hosts_over_http() {
        for (input, want) in [
            ("localhost:3000", "http://localhost:3000"),
            ("127.0.0.1:8080/app", "http://127.0.0.1:8080/app"),
            ("127.0.0.1", "http://127.0.0.1"),
            ("[::1]:5173", "http://[::1]:5173"),
            ("LOCALHOST:3000", "http://LOCALHOST:3000"),
        ] {
            assert_eq!(
                NavAction::parse("navigate", Some(input)).unwrap(),
                NavAction::Navigate(want.to_string()),
                "本机地址要补 http：{input}"
            );
        }
    }

    #[test]
    fn navigate_fills_scheme_for_public_hosts_over_https() {
        for (input, want) in [
            ("example.com", "https://example.com"),
            ("example.com/a/b?c=1", "https://example.com/a/b?c=1"),
            ("sub.example.com:8443", "https://sub.example.com:8443"),
        ] {
            assert_eq!(
                NavAction::parse("navigate", Some(input)).unwrap(),
                NavAction::Navigate(want.to_string()),
                "公网地址要补 https：{input}"
            );
        }
    }

    #[test]
    fn fill_scheme_does_not_mistake_a_port_for_a_scheme() {
        // ⚠️ `localhost:3000` 里那个冒号不是 scheme 分隔符 —— 只看 `://`。
        assert_eq!(fill_scheme("localhost:3000"), "http://localhost:3000");
        assert_eq!(fill_scheme("example.com:443"), "https://example.com:443");
    }
}
