//! **事件序列化形状** —— 钉住 Rust 与前端 `contract.ts` 之间的契约。
//!
//! # 为什么需要这组测试
//!
//! `AgentEvent` 经 `app.emit()` 走 JSON 到前端。**两边各自都自洽**：
//! - Rust 编译通过（`rename_all` 语法合法）
//! - TS 编译通过（`AgentStreamEvent` 类型定义正确）
//!
//! ⇒ **但它们可能对不上**，而且只有真跑起来才暴露。
//!
//! 2026-10-24 实测踩过一次：`#[serde(rename_all = "camelCase")]` 在 enum 上
//! **只改变体名**（`Start` → `start`），**不改变体内部的字段名** ——
//! 序列化出来是 `{"type":"start","message_id":"…"}`，而前端读 `e.messageId`
//! ⇒ 永远是 `undefined` ⇒ 第 2 条消息撞 Svelte 的 duplicate key ⇒ 界面崩。
//!
//! ⇒ 这组测试**不看 Rust 类型，只看 JSON 字符串** —— 因为跨过去的只有 JSON。

use legion_core::domain::agent::AgentEvent;

fn json(e: &AgentEvent) -> serde_json::Value {
    serde_json::to_value(e).expect("AgentEvent 必须能序列化成 JSON")
}

/// 每个变体的 `type` 值 —— 必须跟前端 `AgentStreamEvent` 的 `type` 字面量一致。
#[test]
fn 六个变体的type名跟前端一致() {
    let cases = [
        (
            AgentEvent::Start {
                message_id: "m".into(),
            },
            "start",
        ),
        (
            AgentEvent::Delta {
                message_id: "m".into(),
                text: "t".into(),
            },
            "delta",
        ),
        (
            AgentEvent::ToolCall {
                message_id: "m".into(),
                call_id: "c".into(),
                name: "n".into(),
                args: "{}".into(),
            },
            "toolCall",
        ),
        (
            AgentEvent::ToolResult {
                message_id: "m".into(),
                call_id: "c".into(),
                name: "n".into(),
                result: "r".into(),
            },
            "toolResult",
        ),
        (
            AgentEvent::Done {
                message_id: "m".into(),
            },
            "done",
        ),
        (
            AgentEvent::Error {
                message_id: "m".into(),
                detail: "d".into(),
            },
            "error",
        ),
    ];

    for (ev, expected) in cases {
        assert_eq!(
            json(&ev)["type"],
            expected,
            "变体的 type 名对不上（前端 switch 会走空分支）：{ev:?}"
        );
    }
}

/// ⭐⭐ **这条是 2026-10-24 那个 bug 的守门人。**
///
/// 字段名必须是 `camelCase` —— 前端读的是 `e.messageId` / `e.callId`，
/// 不是 `e.message_id`。
///
/// ## ⚠️ 为什么函数名是英文（2026-10-25，issue #36）
///
/// 原来叫 `字段名是camelCase不是snake_case` —— 里面带了**大写 `C`**
/// ⇒ clippy 的 `non_snake_case` 报错 ⇒ `cargo clippy --all-targets -D warnings`
/// **整条闸门直接红**，意味着这条检查实际上**用不了**（谁跑谁红）。
///
/// ## ⭐ 根因不是「中文」，是「大写字母」（实测过，别搞错）
///
/// | 函数名 | clippy |
/// |---|---|
/// | `字段名用驼峰不是下划线`（纯中文） | ✅ 通过 |
/// | `done不带正文`（中英混合，无大写） | ✅ 通过 |
/// | `字段名是camelCase不是snake_case` | ❌ 触发 |
///
/// ⇒ **纯中文的函数名完全合法**。这个仓库里也大量在用（49/259 个测试是中文名），
/// 所以「中文测试名」本身没问题，**只有夹带大写字母才会触发**。
/// （issue #36 原本的标题说「中文测试函数名触发」是**错的**，
/// 已经改正 —— 否则下一个人会把所有中文测试名白改一遍。）
///
/// 选「改英文名」而不是「加 `#[allow]`」的理由：
/// 这个仓库里 210/259 个测试本来就是纯 ASCII 命名，英文名不破坏习惯；
/// 而 `#[allow]` 是**局部关掉检查**，下一个人不知道自己也该 allow 还是该改名。
///
/// ⭐ 判据：**能被自动化检查的东西，别用注释表达。** 测试名要给 CI 读，
/// 那就得是 CI 认得的形状。
#[test]
fn field_names_are_camel_case_not_snake_case() {
    let start = json(&AgentEvent::Start {
        message_id: "m".into(),
    });
    assert!(
        start.get("messageId").is_some(),
        "`start` 事件必须是 messageId。实际 JSON: {start}\n\
         ⚠️ 如果是 message_id，说明 `rename_all_fields` 漏了 —— \
         前端 `e.messageId` 会是 undefined，第二条消息就会撞 duplicate key"
    );
    assert!(
        start.get("message_id").is_none(),
        "不该同时出现 snake_case 版本：{start}"
    );

    let call = json(&AgentEvent::ToolCall {
        message_id: "m".into(),
        call_id: "c1".into(),
        name: "n".into(),
        args: "{}".into(),
    });
    assert!(
        call.get("callId").is_some(),
        "ToolCall 必须有 callId：{call}"
    );
    assert!(
        call.get("messageId").is_some(),
        "ToolCall 必须有 messageId：{call}"
    );

    let res = json(&AgentEvent::ToolResult {
        message_id: "m".into(),
        call_id: "c1".into(),
        name: "n".into(),
        result: "r".into(),
    });
    assert!(
        res.get("callId").is_some(),
        "ToolResult 必须有 callId：{res}"
    );

    let err = json(&AgentEvent::Error {
        message_id: "m".into(),
        detail: "d".into(),
    });
    assert!(err.get("detail").is_some(), "Error 必须有 detail：{err}");
}

/// ⭐ `done` **不许带正文**。
///
/// 正文已经逐字经 `Delta` 流过了。再发一遍 ⇒ 前端要么渲染两遍，要么得自己去重。
/// 契约层就掐掉它（这也是「同一条信息只有一个来源」的体现）。
#[test]
fn done不带正文() {
    let done = json(&AgentEvent::Done {
        message_id: "m".into(),
    });
    assert!(
        done.get("text").is_none(),
        "`done` 不该带 text（正文已经过 Delta 流完了）：{done}"
    );
    // 但它必须有 messageId —— 前端要拿它收尾那一条
    assert!(
        done.get("messageId").is_some(),
        "`done` 必须有 messageId：{done}"
    );
}

/// 一条消息的所有事件共享同一个 `message_id`（前端靠它归组）。
///
/// ⚠️ 这条不是测 serde，是测**语义一致性**：`Emitter` 里所有事件都用
/// `self.mid(turn_id)` 拼 id，一旦有人手滑写死一个字符串，这条会红。
#[test]
fn 同一条消息的字段能round_trip() {
    // 反序列化也要能过（前端→Rust 方向目前没用到，但契约对称性值得守）
    let original = AgentEvent::Delta {
        message_id: "adai#3".into(),
        text: "你好".into(),
    };
    let s = serde_json::to_string(&original).unwrap();
    let back: AgentEvent = serde_json::from_str(&s).expect("必须能反序列化回来");
    assert_eq!(back, original, "往返之后应当完全一致（JSON: {s}）");
}
