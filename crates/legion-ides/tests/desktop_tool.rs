//! `legion_desktop` 的闸门：**声明里的每个 action 都真能被 computer-use 认出来**。
//!
//! # 为什么要有这条
//!
//! 声明的 `action.enum` 是我们写给模型看的契约，执行体走 `computer_use::parse_request`。
//! 两边各自演化就会漂：声明里多写一个 computer-use 没实现的 action（模型照着调 = 每次都失败），
//! 或者 computer-use 改了名字（我们照旧名调 = invalid_arguments）。
//!
//! 这里只验「能被 parse」—— 真能不能在桌面上执行是另一回事（要真机），
//! 那条由 `examples/desktop_probe.rs` 手验、不由 CI 验（CI 上没有桌面）。

use legion_core::domain::desktop_tools::{ACTIONS, NAME};
use serde_json::json;

/// 每个 action 的最小必填字段（从 computer-use `src/protocol.rs` 的 Action 变体读出来）。
///
/// ⚠️ 新接一个 action 时这里也要补：`parse_request` 对必填字段缺失会报 invalid_arguments。
fn minimal_fields(action: &str) -> serde_json::Value {
    match action {
        "set_value" => json!({ "value": "x" }),
        "type" => json!({ "text": "hi" }),
        "key" => json!({ "keys": "ctrl+c" }),
        "drag" => json!({ "path": "1,1,2,2" }),
        _ => json!({}),
    }
}

#[test]
fn 每个声明_action_都能被_computer_use_parse() {
    for action in ACTIONS {
        let mut request = minimal_fields(action);
        request["action"] = json!(action);
        let parsed = computer_use::parse_request(request.clone());
        assert!(
            parsed.is_ok(),
            "`{NAME}` 的 action `{action}` 过不了 computer-use 的 parse_request：{request} → {:?}",
            parsed.err()
        );
    }
}

/// 反向：computer-use 不认识的 action 必须报错（防「parse 永远为真」的假绿灯）。
#[test]
fn 不认识的_action_必须_parse_失败() {
    let parsed = computer_use::parse_request(json!({ "action": "__not_an_action__" }));
    assert!(parsed.is_err(), "不认识的 action 竟然 parse 过了");
}

/// session 注入之后也能过 parse —— `normalize_args` 会塞一个 `session` 进去，
/// 得确认 `Action` 的 `deny_unknown_fields` 不会把它当成未知字段。
#[test]
fn 带_session_的请求也能_parse() {
    let mut request = json!({ "action": "get_state", "session": "legion-yan" });
    let parsed = computer_use::parse_request(request.clone());
    assert!(
        parsed.is_ok(),
        "带 session 的请求 parse 失败：{:?}",
        parsed.err()
    );
    let req = parsed.unwrap();
    assert_eq!(req.context.session.as_deref(), Some("legion-yan"));
    // 而且它确实被当成 context.session，不是 action 的字段
    request["session"] = json!("legion-other");
    let parsed = computer_use::parse_request(request).unwrap();
    assert_eq!(parsed.context.session.as_deref(), Some("legion-other"));
}
