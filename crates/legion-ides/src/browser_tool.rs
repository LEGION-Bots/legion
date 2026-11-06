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

use std::path::PathBuf;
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
}

/// `legion_browser` 的执行体。
pub struct LegionBrowserTool {
    session: Arc<Mutex<Option<Session>>>,
    /// 最近一次 screenshot 落盘的路径（reflow 从这里读图回流）。
    last_shot: Arc<Mutex<Option<PathBuf>>>,
}

impl LegionBrowserTool {
    pub fn new() -> Self {
        Self {
            session: Arc::new(Mutex::new(None)),
            last_shot: Arc::new(Mutex::new(None)),
        }
    }
}

impl Default for LegionBrowserTool {
    fn default() -> Self {
        Self::new()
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
        tokio::task::spawn_blocking(move || dispatch(&action, &session, &last_shot, &args))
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
    args: &serde_json::Value,
) -> Result<String> {
    match action {
        "open" => action_open(session, args),
        "snapshot" => action_snapshot(session),
        "eval" => action_eval(session, args),
        "click" => action_click(session, args),
        "type" => action_type(session, args),
        "screenshot" => action_screenshot(session, last_shot, args),
        "close" => action_close(session),
        other => Err(anyhow::anyhow!(
            "不认识的 action {other:?}（可用：open / snapshot / eval / click / type / screenshot / close）"
        )),
    }
}

// ─────────────── open ───────────────

fn action_open(session: &Arc<Mutex<Option<Session>>>, args: &serde_json::Value) -> Result<String> {
    let url = args
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("open 需要 url"))?;

    // 先开新窗口（失败就不动旧的会话）
    let opened = browser::open(OpenOptions::url(url))?;
    let page = opened
        .page()?
        .ok_or_else(|| anyhow::anyhow!("没有 page target"))?;
    let client = CdpClient::connect(&page.web_socket_debugger_url)?;

    // ⚠️ 单会话：关掉旧的再存新的
    let mut guard = session
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?;
    if let Some(old) = guard.take() {
        let _ = old.opened.close();
    }

    let info = serde_json::json!({
        "opened": true,
        "url": opened.url.clone(),
        "title": page.title.clone(),
        "cdp_port": opened.cdp_port,
    });
    *guard = Some(Session { opened, client });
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

// ─────────────── close ───────────────

fn action_close(session: &Arc<Mutex<Option<Session>>>) -> Result<String> {
    let mut guard = session
        .lock()
        .map_err(|_| anyhow::anyhow!("浏览器会话锁中毒"))?;

    match guard.take() {
        Some(s) => {
            let closed = s.opened.close();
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
