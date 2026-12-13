//! Phase3 · C 阶段：投屏**输入回传**（壳 command 调，不是 agent tool）。
//!
//! ## 它做什么
//!
//! 用户在右栏投屏面板点/滚/打字 → 翻译成真实 CDP `Input.*` 事件，打到**投屏正在看的
//! 那个页面**。用途定位（煊 2026-12-12）：帮 agent 处理它搞不定的操作（扫码登录、
//! 验证码、点不准的元素），错峰、低频；不是给用户当完整浏览器用（完整体验走 #1475
//! 的「外部浏览器打开」）。
//!
//! ## 走哪条通道（2026-12-12 收敛）
//!
//! 走 `computer_use::browser::run` 的 `RawClick` / `RawWheel` / `RawText` / `RawKey`。
//! 那四个是 computer_use 里**专为「人在画面上操作」**加的像素级变体：不解析元素、
//! 不滚到可见、不等稳定，也不施加 password policy（`type_text` 拒绝往密码框打字的
//! 那条 policy，原文就是「让用户自己输」—— 人亲手输正是它指望的那只手）。
//!
//! 以前这里自己用 `legion_core::browser::cdp::CdpClient` 直连 page 的
//! `webSocketDebuggerUrl`，等于在 legion 里开了**第三条 CDP 通道**（另外两条是
//! `browser::run` 和 CastSession 帧泵）。现在跟 agent tool / `castNav` / `castStart`
//! 收敛到同一条。
//!
//! ### 代价（说清，别当没有）
//!
//! `RawClick` / `RawWheel` 收的是 **css 像素**，所以要先读真实 viewport —— 那是
//! 另一次 `browser::run(Eval)`。**一次点击 = 两次连接**（各 p50 约 6ms）。
//! 人工点击是低频操作，多一次连接的代价换「只有一套 CDP 通道」是划算的；
//! 真到需要两条命令共用一条连接时，应该给 computer_use 加「一次连接跑多命令」的
//! 能力，而不是在 legion 里再造一条通道。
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
//! ## 打给哪一页：投屏那一页（`browser_session::current_page`）
//!
//! 全部命令带 `target: Some(current_page)`。以前一律 `target: None` 由 `run_page` 解析，
//! 靠「浏览器里只有一个 page」这个隐含前提 —— 用户一点链接开出新 tab，前提就破了，
//! 连读视口都报 `multiple page targets`（2026-12-12 真机：百度首页点新闻）。
//! 现在认由 `browser_session` 记住的那一页：投屏看的、用户点的、agent 操作的同一页。
//!
//! ## 不复用帧通道 / 不碰所有权
//!
//! 输入另走一条 CDP 连接，不复用 MJPEG 帧通道（spec §0.1）。只 attach 已存在的
//! 浏览器（`browser_session::attach_from_disk`，`session=None` ⇒ 不拥有、不 Quit），
//! 不 launch、不关、不碰 profile（登录态资产 #223）。一命令一连接，低频足够，
//! 不需要长连接/状态机（takeover 已砍）。

use std::path::Path;

use computer_use::browser::{self, BrowserCommand, BrowserOptions};
use computer_use::{MouseButton, MousePhase};
use serde_json::Value;

/// 单条输入命令的超时。输入是人工低频操作，卡 5 秒就该报错而不是挂着。
const INPUT_TIMEOUT_MS: u64 = 5_000;

/// 鼠标键（前端协议层的 `button` 取值）。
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

    /// 映射到 computer_use 的鼠标键枚举（CDP 的 `button` 与 `buttons` 掩码由它内部管）。
    fn mouse_button(self) -> MouseButton {
        match self {
            Self::Left => MouseButton::Left,
            Self::Right => MouseButton::Right,
            Self::Middle => MouseButton::Middle,
        }
    }
}

/// 拖拽的一段（phase）。前端 pointerdown/move/up 映射成 down/move/up。
fn drag_phase(raw: Option<&str>) -> Result<MousePhase, String> {
    match raw.unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "down" => Ok(MousePhase::Down),
        "move" => Ok(MousePhase::Move),
        "up" => Ok(MousePhase::Up),
        other => Err(format!(
            "拖拽 phase 不认识：{other}（只支持 down / move / up）"
        )),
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
    /// 拖拽的一段。`nx/ny` 帧内归一化坐标，`button` 按住的键，`phase` 是 down/move/up。
    Mouse {
        nx: f64,
        ny: f64,
        button: ClickButton,
        phase: MousePhase,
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
            "mouse" => {
                let nx = normalized(event, "nx")?;
                let ny = normalized(event, "ny")?;
                let button = ClickButton::parse(event.get("button").and_then(|v| v.as_str()))?;
                let phase = drag_phase(event.get("phase").and_then(|v| v.as_str()))?;
                Ok(Self::Mouse {
                    nx,
                    ny,
                    button,
                    phase,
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
                // 先校验，别让非法键流到执行层。键表**只有一份**：computer_use 的
                // `browser::keys`（agent 的 Press 用的是它，这里也用同一个）。
                browser::keys::parse(key).map_err(|e| format!("不支持的按键 {key}：{e}"))?;
                Ok(Self::Key(key.to_string()))
            }
            other => Err(format!(
                "不认识的输入类型：{other}（只支持 click / wheel / mouse / text / key）"
            )),
        }
    }
}

/// 归一化坐标 → CDP 坐标（乘真实 viewport）。
fn to_cdp(nx: f64, ny: f64, viewport: (f64, f64)) -> (f64, f64) {
    (nx * viewport.0, ny * viewport.1)
}

/// 读页面真实 css viewport（`window.innerWidth/innerHeight`）。
fn viewport(opts: &BrowserOptions, target: &str) -> Result<(f64, f64), String> {
    let value = browser::run(
        BrowserCommand::Eval {
            target: Some(target.to_string()),
            script: "({w: window.innerWidth, h: window.innerHeight})".to_string(),
            timeout_ms: Some(INPUT_TIMEOUT_MS),
            await_promise: false,
        },
        opts,
    )
    .map_err(|e| format!("读浏览器视口尺寸失败：{e}"))?;

    // `Eval` 返回 `{"result": <值>, "script_chars": N, "script_hash": ".."}`。
    let view = value.get("result").unwrap_or(&Value::Null);
    let w = view.get("w").and_then(Value::as_f64);
    let h = view.get("h").and_then(Value::as_f64);
    match (w, h) {
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 => Ok((w, h)),
        _ => Err(format!("读不到有效的浏览器视口尺寸（w={w:?}, h={h:?}）")),
    }
}

/// 把归一化坐标换成这个页面上的 css 像素坐标（必要时才去读 viewport）。
fn page_point(opts: &BrowserOptions, target: &str, nx: f64, ny: f64) -> Result<(f64, f64), String> {
    Ok(to_cdp(nx, ny, viewport(opts, target)?))
}

/// 连到投屏正在看的那个页面，发一条输入事件。
pub fn cast_input(profile: &Path, action: InputAction) -> Result<(), String> {
    // 连谁只问 `browser_session`（单一入口，与 cast_start / cast_nav / cast_viewport 同源）。
    // 它顺带 `list_targets` 探活，僵尸 port 文件会被挡在这一层。
    let debug_url = super::browser_session::attach_from_disk(profile)
        .map(|session| session.cdp_url)
        .ok_or_else(|| {
            "agent 还没打开浏览器（读不到 cdp-port，或进程已退出）—— 先让这个伙伴开一个浏览器"
                .to_string()
        })?;

    // 认哪一页：投屏正在看的那一页（多 tab 也不飘）。
    // ⚠️ 以前这里传 `target: None`，靠「浏览器里只有一个 page」选页 —— 用户一点链接
    //    开出新 tab，这个前提就破了，连读视口都报 `multiple page targets`（真机现场）。
    let target = super::browser_session::current_page(profile)?;

    // ⚠️ `no_command_cap: false` 是**故意**的：cap 正是防短命令挂死的东西。
    let mut opts = BrowserOptions {
        debug_url: Some(debug_url),
        no_command_cap: false,
        timeout_ms: Some(INPUT_TIMEOUT_MS),
        ..Default::default()
    };
    super::browser_session::apply_page_policy(&mut opts);

    let command = match action {
        InputAction::Text(text) => BrowserCommand::RawText {
            target: Some(target.clone()),
            text,
        },
        InputAction::Key(keys) => BrowserCommand::RawKey {
            target: Some(target.clone()),
            keys,
        },
        InputAction::Click {
            nx,
            ny,
            button,
            click_count,
        } => {
            let (x, y) = page_point(&opts, &target, nx, ny)?;
            BrowserCommand::RawClick {
                target: Some(target.clone()),
                x,
                y,
                button: button.mouse_button(),
                count: click_count,
            }
        }
        InputAction::Wheel {
            nx,
            ny,
            delta_x,
            delta_y,
        } => {
            let (x, y) = page_point(&opts, &target, nx, ny)?;
            BrowserCommand::RawWheel {
                target: Some(target.clone()),
                x,
                y,
                dx: delta_x,
                dy: delta_y,
            }
        }
        InputAction::Mouse {
            nx,
            ny,
            button,
            phase,
        } => {
            let (x, y) = page_point(&opts, &target, nx, ny)?;
            BrowserCommand::RawMouse {
                target: Some(target.clone()),
                x,
                y,
                button: button.mouse_button(),
                phase,
            }
        }
    };

    browser::run(command, &opts).map_err(|e| format!("投屏输入失败：{e}"))?;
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
    fn parse_mouse_keeps_phase_and_button() {
        for (phase_str, expected) in [
            ("down", MousePhase::Down),
            ("move", MousePhase::Move),
            ("up", MousePhase::Up),
        ] {
            let a = InputAction::parse(&json!({
                "kind": "mouse", "nx": 0.4, "ny": 0.6,
                "button": "left", "phase": phase_str,
            }))
            .unwrap();
            assert_eq!(
                a,
                InputAction::Mouse {
                    nx: 0.4,
                    ny: 0.6,
                    button: ClickButton::Left,
                    phase: expected,
                }
            );
        }
    }

    #[test]
    fn parse_rejects_bad_drag_phase_and_coords() {
        let err = InputAction::parse(&json!({
            "kind": "mouse", "nx": 0.5, "ny": 0.5, "phase": "drag"
        }))
        .unwrap_err();
        assert!(err.contains("down / move / up"), "{err}");
        // phase 缺失也要报错（不能默认成 down —— 那会在没按住时误发按下）
        assert!(InputAction::parse(&json!({
            "kind": "mouse", "nx": 0.5, "ny": 0.5
        }))
        .is_err());
        assert!(InputAction::parse(&json!({
            "kind": "mouse", "nx": 1.5, "ny": 0.5, "phase": "down"
        }))
        .is_err());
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

    /// 键表只有一份：computer_use 的 `browser::keys`。这条钉住「它认得这些常用表单键」——
    /// 哪天上游改了键名，这里先红，而不是等用户在投屏上按 Enter 没反应。
    #[test]
    fn upstream_keys_cover_common_form_keys() {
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
            assert!(
                browser::keys::parse(key).is_ok(),
                "上游键表不认 {key} 了 —— 投屏输入会失效"
            );
        }
    }

    #[test]
    fn click_button_maps_to_mouse_button() {
        assert_eq!(ClickButton::Left.mouse_button(), MouseButton::Left);
        assert_eq!(ClickButton::Right.mouse_button(), MouseButton::Right);
        assert_eq!(ClickButton::Middle.mouse_button(), MouseButton::Middle);
        assert_eq!(ClickButton::parse(None).unwrap(), ClickButton::Left);
    }
}
