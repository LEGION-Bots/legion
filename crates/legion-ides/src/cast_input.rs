//! Phase3 · C 阶段：投屏**输入回传**（壳 command 调，不是 agent tool）。
//!
//! ## 它做什么
//!
//! 用户在右栏投屏面板点/滚/打字 → 翻译成真实 CDP `Input.*` 事件，打到**投屏正在看的
//! 那个页面**。用途定位（煊 2026-12-12）：帮 agent 处理它搞不定的操作（扫码登录、
//! 验证码、点不准的元素），错峰、低频；不是给用户当完整浏览器用（完整体验走 #1475
//! 的「外部浏览器打开」）。
//!
//! ## 为什么不用 computer-use 的 BrowserCommand
//!
//! `Click`/`Hover`/`Scroll`/`Press` 全是 selector/ref 通道，没有**自由坐标**入口；
//! 而用户在投屏上点的是像素。所以这里走 `legion_core::browser::cdp::CdpClient`
//! 直连 page 的 `webSocketDebuggerUrl`，发 trusted 的 `Input.dispatchMouseEvent`
//! （老 `browser_tool.rs:497 dispatch_left_click` 同款）。不用合成 DOM 事件
//! （`isTrusted:false`，React/Vue 会忽略）。
//!
//! ## 坐标映射（为什么不信任前端尺寸）
//!
//! 前端只传归一化坐标 `(nx, ny) ∈ [0,1]`（它按 `object-fit: contain` 的黑边算出点击
//! 在帧里的相对位置）。本模块连上页面后读**真实** `window.innerWidth/innerHeight`
//! 再换算成 CDP 坐标。理由：
//! - 前端 `screen` / 缓存的 viewport 可能过时（窗口刚 resize）；
//! - screencast 帧的像素尺寸 ≠ css viewport（dpr 未必 1），用帧尺寸会错位；
//! - CDP Input 用的正是 css viewport 坐标，读 `innerWidth` 是对齐的源头。
//!
//! ## 不猜 target（跟 cast_control / CastSession 同口径）
//!
//! 列出所有 `page`，**恰好一个**才发；0 或 >1 明确报错。投屏能开成功本身就意味着
//! 当时是单 page（CastSession target=None 多 page 会报错），所以这里不会打错 tab；
//! 若用户中途开了新 tab，宁可报错也不猜。
//!
//! ## 不复用帧通道 / 不碰所有权
//!
//! 输入另走一条 CDP 连接，不复用 MJPEG 帧通道（spec §0.1）。只 attach 已存在的
//! 浏览器，不 launch、不关、不碰 profile（登录态资产 #223）。一命令一连接，低频
//! 足够，不需要长连接/状态机（takeover 已砍）。

use std::path::Path;

use legion_core::browser::cdp::CdpClient;
use serde_json::Value;

/// 鼠标键（CDP `button` 字段）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickButton {
    Left,
    Right,
    Middle,
}

impl ClickButton {
    fn parse(raw: Option<&str>) -> Result<Self, String> {
        match raw.unwrap_or("left").trim().to_ascii_lowercase().as_str() {
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            "middle" => Ok(Self::Middle),
            other => Err(format!(
                "不认识的鼠标键：{other}（只支持 left / right / middle）"
            )),
        }
    }

    fn cdp(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Middle => "middle",
        }
    }

    /// CDP `buttons` 位掩码（按下时带上，松开时为 0）。
    fn mask(self) -> i64 {
        match self {
            Self::Left => 1,
            Self::Right => 2,
            Self::Middle => 4,
        }
    }
}

/// 一条输入事件。解析与纠错留在这一层（壳 main.rs 只收参数转发）。
#[derive(Debug, Clone, PartialEq)]
pub enum InputAction {
    /// 点击。`nx/ny` 是帧内归一化坐标，`click_count` 1=单击 / 2=双击。
    Click {
        nx: f64,
        ny: f64,
        button: ClickButton,
        click_count: u8,
    },
    /// 滚轮。`delta_x/delta_y` 已是像素（前端把 DOM line/page 换算过）。
    Wheel {
        nx: f64,
        ny: f64,
        delta_x: f64,
        delta_y: f64,
    },
    /// 插入可打印文本（含中文）——`Input.insertText`。
    Text(String),
    /// 具名特殊键（Enter/Tab/方向键…）——`Input.dispatchKeyEvent`。
    Key(String),
}

/// 读一个必填的有限数（挡 NaN / Infinity / 缺失 / 类型不对）。
fn finite(event: &Value, key: &str) -> Result<f64, String> {
    let v = event
        .get(key)
        .and_then(|x| x.as_f64())
        .ok_or_else(|| format!("输入事件缺少数值字段 {key}"))?;
    if !v.is_finite() {
        return Err(format!("{key} 不是有限数：{v}"));
    }
    Ok(v)
}

/// 读归一化坐标，必须在 [0,1]。超界 = 点在 contain 黑边上，前端本应忽略；
/// 这里再挡一道，避免异常输入把点击打到画面外。
fn normalized(event: &Value, key: &str) -> Result<f64, String> {
    let v = finite(event, key)?;
    if !(0.0..=1.0).contains(&v) {
        return Err(format!("{key} 必须在 0..1（归一化坐标），收到 {v}"));
    }
    Ok(v)
}

/// 具名特殊键 → (key, code, windowsVirtualKeyCode, keyDown 的 text)。
/// 只列高频、语义明确的；其余一律报错（不猜键码）。
fn key_spec(name: &str) -> Result<(&'static str, &'static str, i64, Option<&'static str>), String> {
    Ok(match name {
        "Enter" => ("Enter", "Enter", 13, Some("\r")),
        "Backspace" => ("Backspace", "Backspace", 8, None),
        "Tab" => ("Tab", "Tab", 9, None),
        "Escape" | "Esc" => ("Escape", "Escape", 27, None),
        "ArrowUp" => ("ArrowUp", "ArrowUp", 38, None),
        "ArrowDown" => ("ArrowDown", "ArrowDown", 40, None),
        "ArrowLeft" => ("ArrowLeft", "ArrowLeft", 37, None),
        "ArrowRight" => ("ArrowRight", "ArrowRight", 39, None),
        "Delete" => ("Delete", "Delete", 46, None),
        "Home" => ("Home", "Home", 36, None),
        "End" => ("End", "End", 35, None),
        other => return Err(format!("不支持的特殊键：{other}")),
    })
}

impl InputAction {
    /// 从前端的 `event` 对象解析。错误都带原话，不静默降级。
    pub fn parse(event: &Value) -> Result<Self, String> {
        let kind = event
            .get("kind")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "输入事件缺少 kind".to_string())?;
        match kind {
            "click" => {
                let nx = normalized(event, "nx")?;
                let ny = normalized(event, "ny")?;
                let button = ClickButton::parse(event.get("button").and_then(|v| v.as_str()))?;
                let click_count = match event.get("clickCount").and_then(|v| v.as_u64()) {
                    None => 1,
                    Some(n) if (1..=3).contains(&n) => n as u8,
                    Some(n) => return Err(format!("clickCount 只能是 1/2/3，收到 {n}")),
                };
                Ok(Self::Click {
                    nx,
                    ny,
                    button,
                    click_count,
                })
            }
            "wheel" => {
                let nx = normalized(event, "nx")?;
                let ny = normalized(event, "ny")?;
                let delta_x = finite(event, "deltaX")?;
                let delta_y = finite(event, "deltaY")?;
                Ok(Self::Wheel {
                    nx,
                    ny,
                    delta_x,
                    delta_y,
                })
            }
            "text" => {
                let text = event
                    .get("text")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "text 事件缺少 text".to_string())?;
                if text.is_empty() {
                    return Err("text 事件给了空文本".to_string());
                }
                Ok(Self::Text(text.to_string()))
            }
            "key" => {
                let key = event
                    .get("key")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "key 事件缺少 key".to_string())?;
                key_spec(key)?; // 先校验，别让非法键流到执行层
                Ok(Self::Key(key.to_string()))
            }
            other => Err(format!(
                "不认识的输入类型：{other}（只支持 click / wheel / text / key）"
            )),
        }
    }
}

/// 归一化坐标 → CDP 坐标（乘真实 viewport）。
fn to_cdp(nx: f64, ny: f64, viewport: (f64, f64)) -> (f64, f64) {
    (nx * viewport.0, ny * viewport.1)
}

/// 读页面真实 css viewport（`window.innerWidth/innerHeight`）。
/// CdpClient::call 已经剥掉外层 `result`，返回的是 `{"type":..,"value":{w,h}}`。
fn viewport(client: &mut CdpClient) -> Result<(f64, f64), String> {
    let res = client
        .call(
            "Runtime.evaluate",
            serde_json::json!({
                "expression": "({w: window.innerWidth, h: window.innerHeight})",
                "returnByValue": true,
            }),
        )
        .map_err(|e| format!("读浏览器视口尺寸失败：{e}"))?;
    let value = res
        .get("value")
        .ok_or_else(|| "读视口：Runtime.evaluate 没返回 value".to_string())?;
    let w = value.get("w").and_then(|n| n.as_f64());
    let h = value.get("h").and_then(|n| n.as_f64());
    match (w, h) {
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 => Ok((w, h)),
        _ => Err(format!("读不到有效的浏览器视口尺寸（w={w:?}, h={h:?}）")),
    }
}

/// 连到投屏正在看的唯一 page，发一条输入事件。
pub fn cast_input(profile: &Path, action: InputAction) -> Result<(), String> {
    let (port, _browser_id) = legion_core::browser::portfile::read_port_file(profile)
        .ok_or_else(|| "agent 还没打开浏览器（读不到 cdp-port）".to_string())?;

    let targets = legion_core::browser::launch::list_targets(port)
        .map_err(|e| format!("列出浏览器页面失败：{e}"))?;
    let pages: Vec<_> = targets.iter().filter(|t| t.kind == "page").collect();
    if pages.len() != 1 {
        return Err(format!(
            "投屏输入需要唯一的页面，当前有 {} 个 page（多 tab 无法判定打到哪个，不猜）",
            pages.len()
        ));
    }

    let mut client = CdpClient::connect(&pages[0].web_socket_debugger_url)
        .map_err(|e| format!("连浏览器页面失败：{e}"))?;

    match action {
        InputAction::Text(text) => {
            client
                .call("Input.insertText", serde_json::json!({ "text": text }))
                .map_err(|e| format!("输入文本失败：{e}"))?;
        }
        InputAction::Key(name) => {
            let (key, code, vk, text) = key_spec(&name)?;
            let mut down = serde_json::json!({
                "type": "keyDown",
                "key": key,
                "code": code,
                "windowsVirtualKeyCode": vk,
                "nativeVirtualKeyCode": vk,
            });
            if let Some(t) = text {
                down["text"] = serde_json::json!(t);
            }
            client
                .call("Input.dispatchKeyEvent", down)
                .map_err(|e| format!("按键 {name} 按下失败：{e}"))?;
            let up = serde_json::json!({
                "type": "keyUp",
                "key": key,
                "code": code,
                "windowsVirtualKeyCode": vk,
                "nativeVirtualKeyCode": vk,
            });
            client
                .call("Input.dispatchKeyEvent", up)
                .map_err(|e| format!("按键 {name} 抬起失败：{e}"))?;
        }
        InputAction::Click {
            nx,
            ny,
            button,
            click_count,
        } => {
            let (x, y) = to_cdp(nx, ny, viewport(&mut client)?);
            // 跟 computer-use actions.rs 的 click 同款：count 次 press/release，
            // 每次 clickCount 递增。双击才 reliably 触发 dblclick。
            for index in 1..=click_count.max(1) {
                let pressed = serde_json::json!({
                    "type": "mousePressed",
                    "x": x, "y": y,
                    "button": button.cdp(),
                    "buttons": button.mask(),
                    "clickCount": index,
                });
                client
                    .call("Input.dispatchMouseEvent", pressed)
                    .map_err(|e| format!("鼠标按下失败：{e}"))?;
                let released = serde_json::json!({
                    "type": "mouseReleased",
                    "x": x, "y": y,
                    "button": button.cdp(),
                    "buttons": 0,
                    "clickCount": index,
                });
                client
                    .call("Input.dispatchMouseEvent", released)
                    .map_err(|e| format!("鼠标抬起失败：{e}"))?;
            }
        }
        InputAction::Wheel {
            nx,
            ny,
            delta_x,
            delta_y,
        } => {
            let (x, y) = to_cdp(nx, ny, viewport(&mut client)?);
            let params = serde_json::json!({
                "type": "mouseWheel",
                "x": x, "y": y,
                "deltaX": delta_x,
                "deltaY": delta_y,
            });
            client
                .call("Input.dispatchMouseEvent", params)
                .map_err(|e| format!("滚动失败：{e}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_click_defaults_to_left_single() {
        let a = InputAction::parse(&json!({ "kind": "click", "nx": 0.5, "ny": 0.25 })).unwrap();
        assert_eq!(
            a,
            InputAction::Click {
                nx: 0.5,
                ny: 0.25,
                button: ClickButton::Left,
                click_count: 1,
            }
        );
    }

    #[test]
    fn parse_click_accepts_right_and_double() {
        let a = InputAction::parse(&json!({
            "kind": "click", "nx": 0.1, "ny": 0.9,
            "button": "right", "clickCount": 2,
        }))
        .unwrap();
        assert_eq!(
            a,
            InputAction::Click {
                nx: 0.1,
                ny: 0.9,
                button: ClickButton::Right,
                click_count: 2,
            }
        );
    }

    #[test]
    fn parse_rejects_out_of_range_coordinates() {
        for (nx, ny) in [(-0.01, 0.5), (1.01, 0.5), (0.5, -0.1), (0.5, 1.5)] {
            let err =
                InputAction::parse(&json!({ "kind": "click", "nx": nx, "ny": ny })).unwrap_err();
            assert!(err.contains("0..1"), "越界坐标要报错：{err}");
        }
    }

    #[test]
    fn parse_rejects_nan_and_missing() {
        // JSON 里没有 NaN 字面量，用字符串模拟 -> as_f64 拿到 None
        assert!(InputAction::parse(&json!({ "kind": "click", "nx": "x", "ny": 0.5 })).is_err());
        assert!(InputAction::parse(&json!({ "kind": "click", "nx": 0.5 })).is_err());
        assert!(InputAction::parse(&json!({ "kind": "click", "nx": null, "ny": 0.5 })).is_err());
    }

    #[test]
    fn parse_wheel_keeps_signed_pixel_deltas() {
        let a = InputAction::parse(&json!({
            "kind": "wheel", "nx": 0.3, "ny": 0.7,
            "deltaX": -12.5, "deltaY": 100.0,
        }))
        .unwrap();
        assert_eq!(
            a,
            InputAction::Wheel {
                nx: 0.3,
                ny: 0.7,
                delta_x: -12.5,
                delta_y: 100.0,
            }
        );
    }

    #[test]
    fn parse_text_and_key() {
        assert_eq!(
            InputAction::parse(&json!({ "kind": "text", "text": "验证码 123" })).unwrap(),
            InputAction::Text("验证码 123".to_string())
        );
        assert_eq!(
            InputAction::parse(&json!({ "kind": "key", "key": "Enter" })).unwrap(),
            InputAction::Key("Enter".to_string())
        );
        assert_eq!(
            InputAction::parse(&json!({ "kind": "key", "key": "Esc" })).unwrap(),
            InputAction::Key("Esc".to_string()),
            "Esc 是 Enter 之外唯一给的别名"
        );
    }

    #[test]
    fn parse_rejects_unknown_kind_and_key_with_reason() {
        let err = InputAction::parse(&json!({ "kind": "jump" })).unwrap_err();
        assert!(err.contains("jump"), "错误里要带原话：{err}");
        assert!(err.contains("click"), "要列出支持的取值：{err}");
        let err = InputAction::parse(&json!({ "kind": "key", "key": "F13" })).unwrap_err();
        assert!(err.contains("F13"), "非法键要带原话：{err}");
    }

    #[test]
    fn parse_rejects_empty_text() {
        assert!(InputAction::parse(&json!({ "kind": "text", "text": "" })).is_err());
    }

    #[test]
    fn to_cdp_scales_normalized_by_viewport() {
        assert_eq!(to_cdp(0.5, 0.25, (800.0, 600.0)), (400.0, 150.0));
        // 左上角 / 右下角边界
        assert_eq!(to_cdp(0.0, 0.0, (1000.0, 700.0)), (0.0, 0.0));
        assert_eq!(to_cdp(1.0, 1.0, (1000.0, 700.0)), (1000.0, 700.0));
    }

    #[test]
    fn click_button_cdp_and_mask_agree() {
        assert_eq!(ClickButton::Left.cdp(), "left");
        assert_eq!(ClickButton::Left.mask(), 1);
        assert_eq!(ClickButton::Right.cdp(), "right");
        assert_eq!(ClickButton::Right.mask(), 2);
        assert_eq!(ClickButton::Middle.cdp(), "middle");
        assert_eq!(ClickButton::Middle.mask(), 4);
        assert_eq!(ClickButton::parse(None).unwrap(), ClickButton::Left);
    }

    #[test]
    fn key_specs_cover_common_form_keys() {
        for key in [
            "Enter",
            "Backspace",
            "Tab",
            "Escape",
            "ArrowUp",
            "ArrowDown",
            "ArrowLeft",
            "ArrowRight",
            "Delete",
            "Home",
            "End",
        ] {
            let (name, code, vk, _) = key_spec(key).unwrap();
            assert!(
                !name.is_empty() && !code.is_empty() && vk > 0,
                "键 {key} 映射不完整"
            );
        }
        assert!(key_spec("Shift").is_err(), "修饰键不在第一档，明确报错不猜");
    }
}
