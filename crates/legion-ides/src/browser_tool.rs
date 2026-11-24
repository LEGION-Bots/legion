//! `legion_browser` 的执行体 —— agent 驱动真浏览器。
//!
//! # 分层（跟 `show_tool.rs` 同款）
//!
//! 语义层（`legion_core::browser` + `cdp::CdpClient`）已经把「起浏览器 / 连 CDP /
//! 发命令」定死。这一层只做三件事：**收参数 → 调语义层 → 包返回**。
//!
//! # ⚠️ 会话状态住哪
//!
//! 单会话：一个 agent 同一时刻一个浏览器窗口。状态（`OpenedBrowser` + `CdpClient`）
//! 存在 `Arc<Mutex<Option<Session>>>` 里 —— 进程内、每人一份（不跨房间）。
//!
//! # ⚠️ 同步阻塞进 spawn_blocking
//!
//! 起浏览器 / 连 CDP / 执行 JS 都是**同步阻塞**（秒级），不能卡在 async 线程上，
//! 所以 `call` 里包 `spawn_blocking`（跟 `show_tool.rs` 的 `document::show` 同款）。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use async_trait::async_trait;
use ides_core::tool::{Reflow, Tool, ToolSpec};

use legion_core::browser::{self, cdp::CdpClient, OpenOptions, OpenedBrowser};
use legion_core::vision::{clamp_max_side, encode_image};

/// 一个打开的浏览器会话（窗口 + 它的 CDP 连接）。
struct Session {
    opened: OpenedBrowser,
    client: CdpClient,
    /// [`Session::close`] 已经调过 —— 避免 `Drop` 重复关。
    ///
    /// ⚠️ 重复关本身不致命（`close_by_port` 表里没条目就 false），
    /// 但**端口会被复用**：9333–9433 是个区间，上一个释放后下一个可能拿到同一个。
    /// 那时第二次 `close` 就会**杀掉别人的浏览器**。
    closed: bool,
}

impl Session {
    /// 关掉这个会话（**幂等**）。返回「确定关了」。
    fn close(&mut self) -> bool {
        if self.closed {
            return true;
        }
        self.closed = true;
        self.opened.close()
    }
}

/// ⚠️⚠️ **清理挂在生命周期上，不挂在代码路径上**（2026-11-10）。
///
/// ## 为什么必须加
///
/// 煊：「你们的 test 会开浏览器。。。开完就没 kill 😂」
///
/// 真机数出来的现场：一轮变异验证跑完，进程表里 **21 个孤儿 Edge**，
/// 全是 `legion-browser-*` 临时 profile、`PPID=1`（cargo test 退出后没人管）。
///
/// 根因不是「忘了调 close」，是**错把清理绑在代码路径上**：
///
/// ```text
/// let r = tool.call(open).await;
/// assert!(...);            // ← 这里一 panic，后面的 close 永远不会被调
/// tool.call(close).await;  // ← 跳过了
/// ```
///
/// ⇒ 而 panic 路径是**无法穷举**的。测试里每一次断言失败、每一次变异验证，
/// 都是一条新的泄漏路径。
///
/// ## ⚠️ 为什么加在 `Session` 而不是 `OpenedBrowser`
///
/// `OpenedBrowser` 的文档写得很清楚：「**它不会因为被 drop 而退出**」——
/// 那是**故意的**。它是值对象（derive 了 `Serialize` / `Clone`），
/// `main.rs::open_external` 把它**返回给前端**，加 `Drop` 会当场把刚开的窗口关掉。
///
/// 而 `Session` 的语义就是「**我持有一次打开的会话，我负责关**」—— 那才是 RAII 的位置。
impl Drop for Session {
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;

        // ⚠️⚠️ **Drop 里绝不能 panic**。
        //
        // 正在 unwind 时再 panic ⇒ **整个进程 abort**（测试进程一 abort，
        // 同一个二进制里的其他测试也不跑了，反而更难查）。
        //
        // 而 `close()` 内部有 `expect("browser 登记表锁中毒")` —— 真会 panic。
        // ⇒ 必须兜住。
        let opened = &self.opened;
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            opened.close();
        }));
    }
}

/// `legion_browser` 的执行体。
pub struct LegionBrowserTool {
    session: Arc<Mutex<Option<Session>>>,
    /// 最近一次 screenshot 落盘的路径（reflow 从这里读图回流）。
    last_shot: Arc<Mutex<Option<PathBuf>>>,
    /// ⭐ 持久 profile 目录（issue #223）。
    ///
    /// | 值 | 语义 |
    /// |---|---|
    /// | `Some(path)` | **user 模式** —— 登录态留在 path，下次还能用 |
    /// | `None` | **guest 模式** —— 每次临时目录，用完删（测试 / 探针） |
    ///
    /// ⚠️ **必须在构造时绑死**：`Tool::call()` 拿不到任何 turn 上下文
    /// （不知道自己是哪个 agent），跟 `ChatLogHook` 同款做法。
    profile: Option<PathBuf>,
    /// ⭐ 相对路径的基准目录（`#846`）。
    ///
    /// 装配时传 `Roots::workspace(agent)` —— 跟 `read` / `write` / `bash`
    /// **同一个「家」**。`None` ⇒ dev 旧行为（进程 cwd）。
    ///
    /// ⚠️ 跟 `profile` 一样**必须构造时绑死**（`Tool::call()` 拿不到 turn 上下文）。
    home: Option<PathBuf>,
}

impl LegionBrowserTool {
    /// `profile = None` ⇒ guest 模式（临时目录，用完删）。
    /// `home = None` ⇒ 相对路径按进程 cwd（`#846` 前的旧行为，留给 examples / 探针）。
    pub fn new(profile: Option<PathBuf>, home: Option<PathBuf>) -> Self {
        Self {
            session: Arc::new(Mutex::new(None)),
            last_shot: Arc::new(Mutex::new(None)),
            profile,
            home,
        }
    }

    /// 它绑的持久 profile 目录（`None` = guest）。
    ///
    /// ⚠️ 存在理由：**验「身份真的到达了工具层」**。
    /// `Tool::call()` 拿不到 turn 上下文，所以「这个工具属于谁」只能构造时验 ——
    /// 没有这个访问器，测试就只能靠读代码相信它（而 #222 那五次全是「读代码看不出」）。
    pub fn profile(&self) -> Option<&Path> {
        self.profile.as_deref()
    }

    /// 它绑的相对路径基准（`None` = 进程 cwd）。
    ///
    /// ⚠️ 同 `profile()` 的理由：让「家真的传进来了」可被断言，
    /// 而不是靠读装配代码相信（#846 的验收判据要靠它）。
    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }
}

impl Default for LegionBrowserTool {
    fn default() -> Self {
        Self::new(None, None)
    }
}

#[async_trait]
impl Tool for LegionBrowserTool {
    fn spec(&self) -> ToolSpec {
        // ⚠️ 声明只在 PlatformToolset 写一份，这里从它读（读不到就 panic）
        crate::tools::platform_spec(legion_core::domain::browser_tools::NAME)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args: serde_json::Value = serde_json::from_str(arguments)
            .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))?;
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "缺少 action（open / snapshot / eval / click / type / screenshot / close）"
                )
            })?
            .to_string();

        let session = Arc::clone(&self.session);
        let last_shot = Arc::clone(&self.last_shot);
        let profile = self.profile.clone();
        let home = self.home.clone();
        tokio::task::spawn_blocking(move || {
            dispatch(
                &action,
                &session,
                &last_shot,
                profile.as_deref(),
                home.as_deref(),
                &args,
            )
        })
        .await
        .context("浏览器任务挂了")?
    }

    /// ⭐ 截图回流：`screenshot` 之后把缩略图塞回模型的眼睛。
    ///
    /// 复用 `legion_vision` 的 `encode_image`（读文件 → 缩到 max_side → data URL）。
    async fn reflow(&self, arguments: &str, _output: &str) -> Option<Reflow> {
        // ⚠️ 只有 screenshot action 才回流 —— 别的 action 不碰图。
        let args: serde_json::Value = serde_json::from_str(arguments).ok()?;
        if args.get("action").and_then(|v| v.as_str()) != Some("screenshot") {
            return None;
        }

        let max_side = clamp_max_side(
            args.get("max_side")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32),
        );

        // 取最近一次截图路径，同时清空（防止下次误回流旧图）
        let path = {
            let mut guard = self.last_shot.lock().ok()?;
            guard.take()?
        };

        let img = encode_image(&path, max_side).ok()?;

        Some(Reflow {
            text: "这是你刚才 screenshot 截的页面截图（落盘的是原图，这张是缩放过的缩略图）。如果你看不到它，直接说明你的主模型不支持图像理解，不要猜内容。".to_string(),
            images: vec![img.data_url],
        })
    }
}

fn dispatch(
    action: &str,
    session: &Arc<Mutex<Option<Session>>>,
    last_shot: &Arc<Mutex<Option<PathBuf>>>,
    profile: Option<&Path>,
    home: Option<&Path>,
    args: &serde_json::Value,
) -> Result<String> {
    match action {
        "open" => action_open(session, profile, home, args),
        "snapshot" => action_snapshot(session),
        "eval" => action_eval(session, args),
        "click" => action_click(session, args),
        "type" => action_type(session, args),
        "screenshot" => action_screenshot(session, last_shot, args),
        "status" => action_status(session),
        "close" => action_close(session),
        other => Err(anyhow::anyhow!(
            "不认识的 action {other:?}（可用：open / snapshot / eval / click / type / screenshot / status / close）"
        )),
    }
}

// ─────────────── open ───────────────

fn action_open(
    session: &Arc<Mutex<Option<Session>>>,
    profile: Option<&Path>,
    home: Option<&Path>,
    args: &serde_json::Value,
) -> Result<String> {
    let url = args
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("open 需要 url"))?;

    let mut guard = session
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?;

    // ⭐⭐ **先关后开**（issue #223）—— 顺序反了就会炸，见下
    //
    // ## 为什么必须是这个顺序（持久 profile 之后）
    //
    // Chromium 的**单例锁**：同一个 `--user-data-dir` 只能有一个实例。
    // 已有实例占着时，新进程会**并入旧的**，`--remote-debugging-port` 被忽略
    // （证据：`browser/launch.rs` 顶部那段注释）。
    //
    // 走「先开后关」的话：
    //
    // 1. 第二次 `open` → 新进程并入旧实例 → 新端口**没人监听**
    // 2. `wait_cdp_ready()` 轮询 `/json/version` → 等满 **15 秒**（`CDP_TIMEOUT_SECS`）
    // 3. 报错是「CDP 端口 15 秒内没就绪」
    //
    // ⇒ ⚠️ **用户看到的错和真实原因完全无关**：排查的人会先怀疑端口 / 防火墙 / CDP，
    //    想不到「你自己的浏览器占着 profile」。
    //
    // ## 为什么以前（临时 profile）没暴露
    //
    // 以前每次 `open` 都造**新的**临时目录 ⇒ 两个实例各用各的 user-data-dir，
    // 不撞锁。**「先开后关」对临时目录碰巧是对的，换个 profile 策略就崩。**
    //
    // ## 代价
    //
    // 新窗口起不来时，旧的已经关了 —— 但这是对的：
    // 不关也开不了（锁死），而「以为开了但连的是旧实例」比「明确失败」糟得多。
    if let Some(mut old) = guard.take() {
        // ⚠️ `close()` 内部是 SIGTERM → 等最多 1s → 强杀 → `wait()`，**同步的**，
        //    所以它返回时进程真的退了、`user-data-dir` 的锁真的放了。
        //
        // 返回 `false` 的语义是「它还活着且不在登记表里」
        // （比如上个进程启的浏览器，登记表已随进程重启清空）。
        // ⇒ 锁还被它占着，继续 open 必然撞单例锁，等满 15 秒后报一个
        //    跟真实原因无关的错。**不如在这里说清楚。**
        if !old.close() {
            return Err(anyhow::anyhow!(
                "上一个浏览器窗口关不掉（进程还活着）⇒ 不能开新窗口：\n\
                 同一个 profile 同时只能有一个实例，硬开会等 15 秒然后报一个\
                 跟真实原因无关的「CDP 端口未就绪」。\n\
                 先手动关掉那个窗口，或先用 guest 模式（不传持久 profile）。"
            ));
        }
    }

    // 旧实例已经退了、user-data-dir 的锁已经放了，现在才开新的
    //
    // ⭐⭐ **默认无头**（2026-11-10）。
    //
    // agent 调浏览器是干活，不是给人看 —— 每开一次弹一个窗口挡在人面前，
    // 一整天下来根本没法工作（煊的原话：「别每次挡着我」）。
    //
    // ⚠️ 要人看就显式传 `visible: true` —— **默认值选「不打扰」**，
    //    因为「没被看见」的代价远小于「每轮都被挡住」。
    //
    // ⚠️ `unwrap_or(false)` 而不是报错：`visible` 是可选参数，不传是常态。
    let headless = !args
        .get("visible")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let mut opts = if headless {
        OpenOptions::headless_url(url)
    } else {
        OpenOptions::url(url)
    };
    opts.profile = profile.map(|p| p.to_path_buf());
    // ⭐ 相对路径的基准（#846）—— 跟 `read`/`write`/`bash` 同一个家。
    //
    // ⚠️ 绝对路径 / 带 scheme 的目标不受影响（`to_file_url` 里先判那两种）。
    opts.base_dir = home.map(|p| p.to_path_buf());
    let opened = browser::open(opts)?;
    let page = opened
        .page()?
        .ok_or_else(|| anyhow::anyhow!("没有 page target"))?;
    let client = CdpClient::connect(&page.web_socket_debugger_url)?;

    let info = serde_json::json!({
        "opened": true,
        "url": opened.url.clone(),
        "title": page.title.clone(),
        "cdp_port": opened.cdp_port,
        "profile": profile.map(|p| p.display().to_string()),
        "persistent": profile.is_some(),
        // ⭐ 如实报当前模式 —— agent 要知道「人看不看得见」，
        //    否则它会跟 user 说「你看屏幕上」而屏幕上什么都没有。
        "headless": headless,
    });
    *guard = Some(Session {
        opened,
        client,
        closed: false,
    });
    Ok(serde_json::to_string_pretty(&info)?)
}

// ─────────────── snapshot ───────────────

fn action_snapshot(session: &Arc<Mutex<Option<Session>>>) -> Result<String> {
    let mut guard = session
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?;
    let s = guard
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("没有打开的浏览器，先 open"))?;

    let result = s
        .client
        .call(
            "Runtime.evaluate",
            serde_json::json!({
                "expression": "document.body ? document.body.innerText : '(无 body)'",
                "returnByValue": true,
            }),
        )
        .map_err(|e| anyhow::anyhow!("读页面失败：{e}"))?;

    Ok(result.to_string())
}

// ─────────────── eval ───────────────

fn action_eval(session: &Arc<Mutex<Option<Session>>>, args: &serde_json::Value) -> Result<String> {
    let expression = args
        .get("expression")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("eval 需要 expression"))?;

    let mut guard = session
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?;
    let s = guard
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("没有打开的浏览器，先 open"))?;

    let result = s
        .client
        .call(
            "Runtime.evaluate",
            serde_json::json!({
                "expression": expression,
                "returnByValue": true,
            }),
        )
        .map_err(|e| anyhow::anyhow!("执行失败：{e}"))?;

    Ok(result.to_string())
}

// ─────────────── click ───────────────

/// 定位一个元素，返回**视口坐标下的中心点**（CDP Input 要的就是这个坐标系）。
///
/// ⚠️ 找不到 / 不可见 ⇒ 明确报错（issue #189 坑②：「不是点了但没效果」）。
///
/// ⚠️⚠️ `Runtime.evaluate` 的 JS 异常在 `exceptionDetails` 里，**不是 CDP error** ——
/// 不检查它就会把「脚本抛异常」当成拿不到结果，甚至当成成功（假绿）。
fn resolve_element_center(
    client: &mut CdpClient,
    selector: &str,
) -> Result<(f64, f64, serde_json::Value)> {
    // ⚠️ selector 用 JSON 字面量嵌进 JS —— 天然处理引号/反斜杠，不手拼转义。
    let sel_json = serde_json::to_string(selector)?;
    let expr = format!(
        r#"(() => {{
  const el = document.querySelector({sel_json});
  if (!el) return {{ found: false, reason: "no_element" }};
  el.scrollIntoView({{ block: "center", inline: "center" }});
  const r = el.getBoundingClientRect();
  const st = getComputedStyle(el);
  if (st.display === "none" || st.visibility === "hidden" || r.width === 0 || r.height === 0) {{
    return {{ found: false, reason: "not_visible", tag: el.tagName.toLowerCase() }};
  }}
  return {{ found: true, x: r.left + r.width / 2, y: r.top + r.height / 2,
            w: r.width, h: r.height, tag: el.tagName.toLowerCase() }};
}})()"#
    );

    let res = client
        .call(
            "Runtime.evaluate",
            serde_json::json!({ "expression": expr, "returnByValue": true }),
        )
        .map_err(|e| anyhow::anyhow!("定位 {selector} 失败：{e}"))?;

    // ⚠️ JS 异常不走 CDP error 字段 —— 必须自己查
    if let Some(ex) = res.get("exceptionDetails") {
        return Err(anyhow::anyhow!(
            "定位 {selector} 时 JS 抛异常：{}",
            ex.get("text")
                .and_then(|t| t.as_str())
                .or_else(|| ex
                    .get("exception")
                    .and_then(|e| e.get("description"))
                    .and_then(|d| d.as_str()))
                .unwrap_or("（无描述）")
        ));
    }

    let v = res
        .get("result")
        .and_then(|r| r.get("value"))
        .ok_or_else(|| anyhow::anyhow!("定位 {selector} 没拿到返回值"))?;

    if v.get("found").and_then(|f| f.as_bool()) != Some(true) {
        let reason = v
            .get("reason")
            .and_then(|r| r.as_str())
            .unwrap_or("unknown");
        return Err(match reason {
            "no_element" => anyhow::anyhow!(
                "没找到元素：{selector}\n\
                 ⚠️ 选择器写错了？或者页面还没加载完（先 snapshot 看一眼）。"
            ),
            "not_visible" => anyhow::anyhow!(
                "元素存在但不可见（display:none / visibility:hidden / 尺寸为 0）：{selector}"
            ),
            other => anyhow::anyhow!("定位 {selector} 失败：{other}"),
        });
    }

    let x = v.get("x").and_then(|n| n.as_f64()).unwrap_or(0.0);
    let y = v.get("y").and_then(|n| n.as_f64()).unwrap_or(0.0);
    Ok((x, y, v.clone()))
}

/// 在 (x, y) 发一次**真实的**左键点击（mousePressed + mouseReleased）。
///
/// ⚠️ 不用 `eval` 的 `el.click()` —— 那是合成事件（`isTrusted: false`），
///    React / Vue 等框架常直接忽略，表现为「点了但没反应」。
fn dispatch_left_click(client: &mut CdpClient, x: f64, y: f64) -> Result<()> {
    for kind in ["mousePressed", "mouseReleased"] {
        client
            .call(
                "Input.dispatchMouseEvent",
                serde_json::json!({
                    "type": kind, "x": x, "y": y, "button": "left", "clickCount": 1
                }),
            )
            .map_err(|e| anyhow::anyhow!("{kind} 失败：{e}"))?;
    }
    Ok(())
}

fn action_click(session: &Arc<Mutex<Option<Session>>>, args: &serde_json::Value) -> Result<String> {
    let selector = args
        .get("selector")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("click 需要 selector（CSS 选择器，如 `#submit`）"))?;

    let mut guard = session
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?;
    let s = guard
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("没有打开的浏览器，先 open"))?;

    let (x, y, info) = resolve_element_center(&mut s.client, selector)?;
    dispatch_left_click(&mut s.client, x, y)?;

    Ok(serde_json::to_string(&serde_json::json!({
        "clicked": true,
        "selector": selector,
        "at": { "x": x, "y": y },
        "element": info,
        "changed": []
    }))?)
}

// ─────────────── type ───────────────

fn action_type(session: &Arc<Mutex<Option<Session>>>, args: &serde_json::Value) -> Result<String> {
    let text = args
        .get("text")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("type 需要 text（要输入的文本）"))?;
    let selector = args.get("selector").and_then(|v| v.as_str());

    let mut guard = session
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?;
    let s = guard
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("没有打开的浏览器，先 open"))?;

    // 给了 selector ⇒ 先真点一下拿焦点（真实点击会 focus 元素）
    let focused_by_click = match selector {
        Some(sel) => {
            let (x, y, _) = resolve_element_center(&mut s.client, sel)?;
            dispatch_left_click(&mut s.client, x, y)?;
            true
        }
        None => false,
    };

    // ⚠️ 真实输入（走输入管线，isTrusted: true），不是 `el.value = "..."`
    s.client
        .call("Input.insertText", serde_json::json!({ "text": text }))
        .map_err(|e| anyhow::anyhow!("输入失败：{e}"))?;

    Ok(serde_json::to_string(&serde_json::json!({
        "typed": true,
        "text": text,
        "chars": text.chars().count(),
        "selector": selector,
        "focused_by_click": focused_by_click,
        "changed": []
    }))?)
}

// ─────────────── screenshot ───────────────

fn action_screenshot(
    session: &Arc<Mutex<Option<Session>>>,
    last_shot: &Arc<Mutex<Option<PathBuf>>>,
    args: &serde_json::Value,
) -> Result<String> {
    let mut guard = session
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?;
    let s = guard
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("没有打开的浏览器，先 open"))?;

    // ⚠️ Page.captureScreenshot 返回**原始分辨率**的 base64 PNG（几百 KB）。
    let result = s
        .client
        .call(
            "Page.captureScreenshot",
            serde_json::json!({ "format": "png" }),
        )
        .map_err(|e| anyhow::anyhow!("截图失败：{e}"))?;

    let data = result
        .get("data")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("截图返回里没有 data 字段"))?;

    // 落盘位置：显式 save-as 用 path，否则 tmp（系统会清，不会撒得到处都是）
    let path: PathBuf = match args.get("path").and_then(|v| v.as_str()) {
        Some(p) if !p.trim().is_empty() => PathBuf::from(p),
        _ => {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            std::env::temp_dir().join(format!("legion-shot-{nanos}.png"))
        }
    };

    let bytes = legion_core::browser::cdp::save_screenshot_png(data, &path)
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    // ⚠️ 记录路径给 reflow 用（reflow 从这个路径读图回流）
    *last_shot
        .lock()
        .map_err(|_| anyhow::anyhow!("截图状态锁中毒"))? = Some(path.clone());

    Ok(serde_json::to_string(&serde_json::json!({
        "saved": true,
        "path": path.display().to_string(),
        "bytes": bytes,
        "note": "截图已落盘，并回流缩略图给你自己看（下一轮你会看到图）。原图在 path 里，可发给用户。",
        "changed": []
    }))?)
}

// ─────────────── status ───────────────

/// ⭐⭐ **查当前会话状态**（issue #420）。
///
/// ## 这个 action 存在的全部理由
///
/// 端口的全项目唯一出口原来是 `open` 的返回值 —— **之后拿不到**。
/// 于是 agent 想写脚本驱动自己的浏览器时只能**猜**。2026-11-12 真出事了：
///
/// ```text
/// t3 猜 9334 → 自己的浏览器关了、t2 拿到了 9334
///            → t3 的脚本连到了 t2 的浏览器，把它导航走了
/// ```
///
/// ⇒ **根本原因不是「硬编码」，是在一个「拿不到」的能力面前用了「猜」。**
///
/// ## 为什么直接读 `session.opened` 就够，不需要缓存
///
/// `registry::table()` 是**进程级全局表**，而 `Session.opened` 就是这个
/// 进程里那次 open 的返回值 —— **进程内真值，不可能过期**。
/// 再加一个 `profile → port` 缓存只会是第二份事实源，必然漂。
/// （详细理由见 `legion_core::browser::portfile` 的头注释。）
///
/// ## ⚠️ `closed` 那条语义（`Session` 上那个字段的注释）
///
/// 端口会被复用。一个**已经关掉**的会话如果还报端口，那个数就是毒的 ——
/// 它可能已经指向别人的浏览器。
/// ⇒ 这里多查一道 `closed`：`true` 就报 `open: false`，**不报旧端口**。
///
/// （注：`action_close` 会把整个 `Session` 从 `Option` 里 `take()` 掉，
///   所以正常情况下根本进不到 `Some(closed=true)` —— 但那是**另一个函数的**
///   行为，将来有人改成「只置 closed 不 take」时，这条判据得自己站得住。）
fn action_status(session: &Arc<Mutex<Option<Session>>>) -> Result<String> {
    let guard = session
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?;

    let info = match guard.as_ref() {
        // ⚠️ 已关的会话不算开着 —— 端口可能已经属于别人了
        Some(s) if !s.closed && s.opened.is_alive() => serde_json::json!({
            "open": true,
            "cdp_port": s.opened.cdp_port,
            /*
             * ⚠️ **跟 `open` 的语义对齐**（不是直接给 `opened.profile`）。
             *
             * `open` 报的是「调用方给的那个 profile 参数」，guest 模式就是 `null`；
             * 而 `opened.profile` 在 guest 模式下是一个**随机临时目录**。
             *
             * 两个接口对同一个概念给出不同答案 = 使用的人必须自己猜哪个是真的。
             * ⇒ 这里跟 `open` 走：guest 模式就报 `null`。
             *   （临时目录对 agent 也没用 —— 它 `close` 时就被删了。）
             */
            "profile": (!s.opened.temp_profile)
                .then(|| s.opened.profile.display().to_string()),
            "persistent": !s.opened.temp_profile,
            "url": s.opened.url,
            "pid": s.opened.pid,
            // ⭐ 实例指纹（跟 `<profile>/cdp-port` 文件里的一致）——
            //    脚本该拿它跟 `/json/version` 比一下再信任这个端口
            "browser_id": s.opened.browser_id,
        }),
        /*
         * 没开 / 已关 / 进程已死 ⇒ 一律 `open: false`。
         *
         * ⚠️ **不报错**（跟 issue 的验收里写的一样）：这是一个正常的回答，
         *    「现在没开」不是错误。报错会逼 agent 写 try/except，
         *    而且分不清「真没开」和「查状态本身挂了」。
         */
        _ => serde_json::json!({ "open": false }),
    };

    Ok(serde_json::to_string(&info)?)
}

// ─────────────── close ───────────────

fn action_close(session: &Arc<Mutex<Option<Session>>>) -> Result<String> {
    let mut guard = session
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?;

    match guard.take() {
        Some(mut s) => {
            // ⚠️ 走 `s.close()`（幂等）而不是 `s.opened.close()` ——
            //    否则 `s` 在作用域结束时 drop 会再关一次，
            //    而那时端口可能已经被别人复用 ⇒ 杀错人。
            let closed = s.close();
            Ok(serde_json::to_string(&serde_json::json!({
                "closed": closed,
                "message": if closed {
                    "已关掉窗口"
                } else {
                    "窗口没在跑（可能用户自己关了）"
                }
            }))?)
        }
        None => Ok(serde_json::to_string(&serde_json::json!({
            "closed": false,
            "message": "本来就没有打开的浏览器"
        }))?),
    }
}
