//! legion agent 事件的**线格式契约**。
//!
//! # 这批测试守什么
//!
//! 守「Rust 序列化出来的 JSON」和「`contracts/agent-event-wire.json`」**逐字段一致**。
//!
//! ## ⚠️ 为什么要有那个共享文件（2026-10-26 真踩过）
//!
//! 之前的测试叫「六个变体的type名**跟前端一致**」，但**它只验了 Rust 自己** ——
//! 前端那边写的是 `tool_call`，Rust 出的是 `toolCall`，两边各自都自洽、
//! 各自测试都绿，**但对不上**。
//!
//! 一直没暴露的原因是：legion 一个工具都没有 ⇒ `ToolCall`/`ToolResult` 从来不发。
//! 工具一接上，症状就是「工具块静默不显示」，不报错。
//!
//! ⇒ 判据：**跨语言的形状，「两边各自自洽」不等于「两边对得上」。**
//!    必须有一个**两边都读的同一份文件**，不能靠两份副本各自的测试。
//!
//! 现在 `contracts/agent-event-wire.json` 是单一事实源，
//! Rust 这边验「序列化结果 == 它」，TS 那边验「联合类型 == 它」。

use legion_core::domain::agent::{AgentEvent, IterEndReason};
use legion_core::domain::chat::ReplyFinish;

/// 读共享契约文件。
///
/// ⚠️ 用 `CARGO_MANIFEST_DIR` 反推仓库根 —— `crates/legion-core` 往上两级。
/// 这样不管在哪儿跑 `cargo test` 都找得到。
fn wire() -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/agent-event-wire.json");
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "读不到共享契约文件 {}：{e}\n\
             ⚠️ 它是 Rust 和 TS 的共同事实源，**必须随仓库走**（`git ls-files contracts/`）",
            path.display()
        )
    });
    serde_json::from_str(&raw).expect("contracts/agent-event-wire.json 不是合法 JSON")
}

fn json(e: &AgentEvent) -> serde_json::Value {
    serde_json::to_value(e).expect("序列化不该失败")
}

/// 拿一个具体样本（用来验「变体 + 字段名 + 值」三者都对）。
///
/// ⚠️ 样本的**值**故意和 `contracts/agent-event-wire.json` 里的 `samples` 完全一致 ——
/// 这样比对是整体相等，漏一个字段、多一个字段、类型不对，都会红。
fn samples() -> Vec<(&'static str, AgentEvent)> {
    vec![
        (
            "turnStart",
            AgentEvent::TurnStart {
                turn_id: "adai#1".into(),
            },
        ),
        (
            "iterStart",
            AgentEvent::IterStart {
                turn_id: "adai#1".into(),
                iter: 1,
            },
        ),
        (
            "delta",
            AgentEvent::Delta {
                turn_id: "adai#1".into(),
                iter: 1,
                text: "t".into(),
            },
        ),
        (
            "thinkingDelta",
            AgentEvent::ThinkingDelta {
                turn_id: "adai#1".into(),
                iter: 1,
                text: "t".into(),
            },
        ),
        (
            "toolCall",
            AgentEvent::ToolCall {
                turn_id: "adai#1".into(),
                iter: 1,
                call_id: "c".into(),
                name: "n".into(),
                args: "{}".into(),
            },
        ),
        (
            "toolResult",
            AgentEvent::ToolResult {
                turn_id: "adai#1".into(),
                iter: 1,
                call_id: "c".into(),
                name: "n".into(),
                result: "r".into(),
                ok: true,
                elapsed_ms: 7,
                detail: String::new(),
            },
        ),
        (
            "iterDone",
            AgentEvent::IterDone {
                turn_id: "adai#1".into(),
                iter: 1,
                has_message: true,
                end_reason: Some(IterEndReason::MaxIterations),
            },
        ),
        (
            "done",
            AgentEvent::Done {
                turn_id: "adai#1".into(),
                elapsed_ms: Some(72000),
                last_finish: Some(ReplyFinish::Length),
                usage: Some(legion_core::local_server::usage_ledger::TurnUsage {
                    input_tokens: 15000,
                    output_tokens: 2400,
                    cached_tokens: Some(9300),
                    calls: 2,
                    total_usd: Some(0.0142),
                    price_source: Some("embedded".into()),
                    price_updated_at: Some("2026-12-21".into()),
                }),
            },
        ),
        (
            "error",
            AgentEvent::Error {
                turn_id: "adai#1".into(),
                detail: "d".into(),
            },
        ),
    ]
}

/// ⭐⭐⭐ **这条是整个契约的守门人。**
///
/// 逐变体、逐字段、逐值与共享文件比对。任何一边改了形状而另一边没跟，这里就红。
#[test]
fn 序列化形状与共享契约逐字段一致() {
    let w = wire();
    let declared = w["types"].as_array().expect("types 必须是数组");

    let mut actual_names: Vec<String> = Vec::new();

    for (name, ev) in samples() {
        let got = json(&ev);
        let expected = w["samples"].get(name).unwrap_or_else(|| {
            panic!("共享契约里没有 `{name}` 的样本 —— 改了契约定要同步 `samples`")
        });

        assert_eq!(
            &got, expected,
            "变体 `{name}` 的序列化结果和共享契约对不上。\n\
             Rust 出的是：{got}\n\
             契约要求的是：{expected}\n\
             \n\
             ⚠️ 如果你是**故意**改协议：先改 contracts/agent-event-wire.json，\n\
                再改 TS 的 contract.ts（TS 那边有测试会一起红）。\n\
                只改一边 = 两边对不上，而两边各自的测试都可能是绿的。"
        );

        actual_names.push(got["type"].as_str().unwrap().to_string());
    }

    let declared_names: Vec<String> = declared
        .iter()
        .map(|v| v.as_str().expect("types 里必须都是字符串").to_string())
        .collect();

    assert_eq!(
        actual_names, declared_names,
        "变体的 `type` 名集合/顺序和共享契约对不上"
    );
}

/// ⭐ 契约里声明的每个 `type` 都必须有样本，反之亦然。
///
/// 防的是「加了变体但没加样本」—— 那样 `序列化形状…` 那条会漏掉它，静默通过。
#[test]
fn 每个type都有样本且没有多余样本() {
    let w = wire();
    let declared: Vec<&str> = w["types"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let sampled: Vec<&str> = samples().iter().map(|(n, _)| *n).collect();

    assert_eq!(
        declared, sampled,
        "`types` 和 `samples` 的键必须一一对应（顺序也一致，便于 diff）"
    );
}

/// 字段名必须是 `camelCase` —— 前端读的是 `e.turnId`，不是 `e.turn_id`。
///
/// ## ⚠️ 为什么函数名是英文（2026-10-25，issue #36）
///
/// 原来叫 `字段名是camelCase不是snake_case` —— 里面带了**大写 `C`**
/// ⇒ clippy 的 `non_snake_case` 报错 ⇒ `cargo clippy --all-targets -D warnings`
/// **整条闸门直接红**，意味着这条检查实际上**用不了**（谁跑谁红）。
///
/// ⭐ 根因不是「中文」，是「大写字母」（实测过，别搞错）。
/// ⇒ **纯中文的函数名完全合法**，只有夹带大写字母才会触发。
#[test]
fn field_names_are_camel_case_not_snake_case() {
    let delta = json(&AgentEvent::Delta {
        turn_id: "m".into(),
        iter: 1,
        text: "t".into(),
    });
    assert!(
        delta.get("turnId").is_some(),
        "必须是 turnId。实际 JSON: {delta}\n\
         ⚠️ 如果是 turn_id，说明 `rename_all_fields` 漏了 —— \
         前端 `e.turnId` 会是 undefined，第二条消息就会撞 duplicate key"
    );
    assert!(
        delta.get("turn_id").is_none(),
        "不该同时出现 snake_case 版本：{delta}"
    );

    let call = json(&AgentEvent::ToolCall {
        turn_id: "m".into(),
        iter: 2,
        call_id: "c1".into(),
        name: "n".into(),
        args: "{}".into(),
    });
    for k in ["callId", "turnId", "iter", "name", "args"] {
        assert!(call.get(k).is_some(), "ToolCall 缺 {k}：{call}");
    }

    let res = json(&AgentEvent::ToolResult {
        turn_id: "m".into(),
        iter: 1,
        call_id: "c1".into(),
        name: "n".into(),
        result: "r".into(),
        ok: false,
        elapsed_ms: 30,
        detail: "超时".into(),
    });
    // ⭐ 这三个字段是「工具叙事化」的数据来源，一个都不能少
    for k in ["callId", "ok", "elapsedMs", "detail"] {
        assert!(res.get(k).is_some(), "ToolResult 缺 {k}：{res}");
    }
    assert!(
        res.get("elapsed_ms").is_none(),
        "不该出现 snake_case 版本：{res}"
    );

    let iter_done = json(&AgentEvent::IterDone {
        turn_id: "m".into(),
        iter: 1,
        has_message: false,
        end_reason: Some(IterEndReason::Aborted),
    });
    assert!(
        iter_done.get("hasMessage").is_some(),
        "IterDone 缺 hasMessage：{iter_done}"
    );
    assert_eq!(
        iter_done["endReason"], "aborted",
        "endReason 必须是 snake_case 的值（前端 union 就是这么写的）"
    );
}

/// `IterEndReason` 三个值的字符串形式必须和前端 union 一致。
///
/// ⚠️ 这是 `rename_all = "snake_case"` 的事，跟外层的 camelCase 不冲突 ——
/// 容易写错，所以单独钉一条。
#[test]
fn 结束原因的取值与前端联合类型一致() {
    let cases = [
        (IterEndReason::Aborted, "aborted"),
        (IterEndReason::MaxIterations, "max_iterations"),
        (IterEndReason::Failed, "failed"),
    ];
    for (reason, expected) in cases {
        let v = serde_json::to_value(reason).unwrap();
        assert_eq!(v, expected, "迭代结束原因的字符串形式变了");
    }

    // 正常收尾**不产生任何值**（前端不显示提示）
    let normal = json(&AgentEvent::IterDone {
        turn_id: "m".into(),
        iter: 1,
        has_message: true,
        end_reason: None,
    });
    assert!(
        normal.get("endReason").is_none(),
        "正常收尾时 endReason 必须是 null/缺席，前端据此不显示提示：{normal}"
    );
}

/// ⭐ `done` **不许带正文**。
///
/// 正文已经逐字经 `Delta` 流过了。再发一遍 ⇒ 前端要么渲染两遍，要么得自己去重。
/// 契约层就掐掉它（「同一条信息只有一个来源」）。
#[test]
fn done不带正文() {
    let done = json(&AgentEvent::Done {
        turn_id: "m".into(),
        elapsed_ms: None,
        last_finish: None,
        usage: None,
    });
    assert!(
        done.get("text").is_none(),
        "`done` 不该带 text（正文已经过 Delta 流完了）：{done}"
    );
    assert!(done.get("turnId").is_some(), "`done` 必须有 turnId：{done}");
}

/// 反序列化也要能过 —— 契约是对称的。
#[test]
fn 往返之后完全一致() {
    for (name, original) in samples() {
        let s = serde_json::to_string(&original).unwrap();
        let back: AgentEvent =
            serde_json::from_str(&s).unwrap_or_else(|e| panic!("`{name}` 反序列化失败：{e}\n{s}"));
        assert_eq!(back, original, "`{name}` 往返之后不一致（JSON: {s}）");
    }
}
