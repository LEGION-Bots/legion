//! 系统通知：agent turn 结束、窗口失焦时弹（照搬 hermes-rs-ides `gateway.rs` 的成熟做法）。
//!
//! # 设计边界（先看清楚再改）
//!
//! - **声音交给 Windows**：不调 `sound()`，走系统默认（专注助手 / 音量归系统管）。
//! - **正文**：legion 的 `AgentEvent::Done` **不带回复正文**（只有 turn_id / elapsed_ms /
//!   last_finish），跟 hermes 的 `Done { content }` 不同。改法是在壳侧 `TauriSink` 累积
//!   `Delta { text }`（每 agent 一个 sink，不串台），Done 时 take 出来作通知 body 的
//!   前 [`BODY_MAX_CHARS`] 字符——不改 core 契约。
//! - **点击跳转**：通知 extra 里塞 `agentId`，点击回传时从 extra 取出来 emit 事件，
//!   前端走现成的 `messages/goto-agent` 路径跳到对应 agent。
//! - **开关**：`preferences.json` 的 `notifyOnDone`（默认开），settings → 通用 控制。
//!
//! # ⚠️ 照搬 hermes 的坑（#521）
//!
//! Windows 上 `is_focused()` 稳定返回 `Err`。查询失败一律当「有焦点」⇒ **不弹**。
//! 弹通知是打扰：宁可漏弹（用户在看窗口），不可错弹（窗口明明有焦点却弹）。
//! 所以 [`should_notify`] 的两个参数都是 `Option<bool>`，`None` = 查询失败 = 当作有焦点。

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::quit_guard::MAIN_WINDOW_LABEL;

/// 前端监听这个事件，跳到对应 agent（跟 `messages/goto-agent` 同一条路）。
pub const GOTO_AGENT_EVENT: &str = "notification:goto-agent";

/// 塞进通知 extra、点击回传时用来认出「哪个 agent 完成了」的 key。
const EXTRA_AGENT_ID: &str = "agentId";

/// 正文上限（字符，按 char 切不按 byte，避免截断 UTF-8）。
pub(crate) const BODY_MAX_CHARS: usize = 100;

/// 失焦判据：`visible` / `focused` 是查询结果，`None` = 查失败。
///
/// 不可见 **或** 可见但没焦点 ⇒ 弹；任一查询失败 ⇒ 当「看得见且有焦点」⇒ 不弹。
/// 这是 hermes #521 的 `unwrap_or(true)` 纪律，抽成纯函数好单测。
pub(crate) fn should_notify(visible: Option<bool>, focused: Option<bool>) -> bool {
    !visible.unwrap_or(true) || !focused.unwrap_or(true)
}

/// 把正文截到 `max` 个字符，超了加省略号。按 char 切，UTF-8 安全。
pub(crate) fn truncate_body(s: &str, max: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() > max {
        let head: String = trimmed.chars().take(max).collect();
        format!("{head}…")
    } else {
        trimmed.to_string()
    }
}

/// 开关值：缺键 / 读不出来 ⇒ `true`（默认开）。
///
/// 跟 `webSearch` / `dataPro` 的「默认开」口径一致：用户要的是通知，
/// 不能因为 preferences.json 手改坏了就静默不通知。显式 `false` 才关。
pub(crate) fn notify_enabled(prefs: Option<&legion_core::preferences::Preferences>) -> bool {
    prefs.and_then(|p| p.notify_on_done).unwrap_or(true)
}

/// 在 setup 阶段注册点击回调——**必须在发通知之前**注册，
/// 插件规定「监听器建立之前发出的通知不报告点击」。
///
/// 点击 toast 正文（`actionId = "tap"`）时，从 extra 取 agentId，emit 给前端去跳转。
/// ⚠️ Windows 上 toast 进了操作中心后再点不上报（插件文档明的），这是平台边界，
///    真壳验证时专门看这一条。
pub(crate) fn register_click_handler(app: &AppHandle) {
    let handle = app.clone();
    if let Err(e) = app.notification().on_action(move |performed| {
        if performed.action_id() != "tap" {
            return;
        }
        let Some(notification) = performed.notification() else {
            return;
        };
        let Some(agent_id) = notification
            .extra()
            .get(EXTRA_AGENT_ID)
            .and_then(|v| v.as_str())
        else {
            return;
        };
        // 回调在后台线程；emit 失败只记日志，不影响 app。
        if let Err(e) = handle.emit(GOTO_AGENT_EVENT, agent_id) {
            eprintln!("[notification] 点击事件发不出去（前端可能已关）：{e}");
        }
    }) {
        eprintln!("[notification] 点击回调注册失败：{e}");
    }
}

/// agent turn 结束：窗口失焦时弹系统通知。
///
/// 从 `agent_cmds.rs` 的 `TauriSink::emit` Done 分支调用（那里有 `app` 和 `agent_id`）。
/// 所有失败都静默降级（记日志）——通知是锦上添花，不该让 agent 事件链崩掉。
/// 通知正文：有回复正文就取前 [`BODY_MAX_CHARS`] 字符；没有（如纯工具轮 / 被打断）
/// 就退回「谁完成了」的提示。抽成纯函数好单测。
pub(crate) fn notification_body(agent_id: &str, reply_text: &str) -> String {
    let trimmed = reply_text.trim();
    if trimmed.is_empty() {
        format!("{agent_id} 的一轮对话已完成")
    } else {
        truncate_body(trimmed, BODY_MAX_CHARS)
    }
}

pub(crate) fn notify_done(app: &AppHandle, agent_id: &str, reply_text: &str) {
    // 1. 开关：读 preferences.json（每次现读，不用内存副本）。
    let root = legion_core::paths::Roots::detect().data().to_path_buf();
    let prefs = legion_core::preferences::load(&root).ok().flatten();
    if !notify_enabled(prefs.as_ref()) {
        return;
    }

    // 2. 失焦判据 + 主窗口。
    let Some(win) = app.get_webview_window(MAIN_WINDOW_LABEL) else {
        return;
    };
    let visible = win.is_visible().ok();
    let focused = win.is_focused().ok();
    if !should_notify(visible, focused) {
        return;
    }

    // 3. 任务栏闪烁提醒（照搬 hermes，跟弹通知同一触发点）。
    //    Informational = 闪几次（非紧急）；应用已聚焦时无效（正好——前台不需要提醒）。
    let _ = win.request_user_attention(Some(tauri::UserAttentionType::Informational));

    // 4. 发通知：title 带 agentId（用户看得出谁完成），extra 塞 agentId 供点击回传。
    //    不设 sound()——白嫖系统音量/专注助手。
    let title = format!("{agent_id} 完成");
    let body = notification_body(agent_id, reply_text);
    if let Err(e) = app
        .notification()
        .builder()
        .title(title)
        .body(body)
        .extra(EXTRA_AGENT_ID, agent_id)
        .show()
    {
        eprintln!("[notification] 通知发不出去：{e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_notify_只在_失焦或不可见时弹() {
        assert!(
            !should_notify(Some(true), Some(true)),
            "看得见且有焦点：不弹"
        );
        assert!(should_notify(Some(false), Some(true)), "不可见：弹");
        assert!(should_notify(Some(true), Some(false)), "可见但没焦点：弹");
        assert!(should_notify(Some(false), Some(false)), "都 false：弹");
    }

    #[test]
    fn should_notify_查询失败当不弹() {
        // hermes #521：is_focused 在 Windows 稳定 Err → None → 当有焦点处理。
        assert!(!should_notify(None, None), "两个查询都失败：不弹");
        assert!(!should_notify(Some(true), None), "焦点查询失败：不弹");
        assert!(should_notify(Some(false), None), "不可见（焦点失败）：仍弹");
    }

    #[test]
    fn truncate_body_按字符切且_utf8安全() {
        assert_eq!(truncate_body("  hello  ", 80), "hello");
        assert_eq!(truncate_body("abcdef", 3), "abc…");
        let cn = "一二三四五";
        assert_eq!(truncate_body(cn, 3), "一二三…");
        assert_eq!(truncate_body("短", 80), "短");
    }

    #[test]
    fn notification_body_有正文取前100字_无正文回退() {
        assert_eq!(
            notification_body("t1", ""),
            "t1 的一轮对话已完成",
            "空正文回退到提示"
        );
        assert_eq!(
            notification_body("t1", "  短回复  "),
            "短回复",
            "短回复原样"
        );
        // 断言钉死字面量 100，不引用 BODY_MAX_CHARS —— 否则改常量时两边一起变，
        // 判据失去牙齿（变异验证实测过：钉在常量上，把 100 改成 80 测试照样绿）。
        let long = "一二三四五六七八九零".repeat(20); // 200 字
        let body = notification_body("t1", &long);
        assert_eq!(body.chars().count(), 101, "100 字 + 省略号");
        assert!(body.ends_with('…'), "超长加省略号");
        assert_eq!(
            body.chars().take(100).collect::<String>(),
            long.chars().take(100).collect::<String>(),
            "前 100 字正确"
        );
    }

    #[test]
    fn notify_enabled_缺键默认开_显式false关() {
        let mut prefs = legion_core::preferences::Preferences::default();
        assert!(notify_enabled(None), "没读过文件：默认开");
        assert!(notify_enabled(Some(&prefs)), "没设过：默认开");
        prefs.notify_on_done = Some(false);
        assert!(!notify_enabled(Some(&prefs)), "显式 false：关");
        prefs.notify_on_done = Some(true);
        assert!(notify_enabled(Some(&prefs)), "显式 true：开");
    }
}
