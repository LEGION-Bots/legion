//! `legion_browser_ex` 的声明（Phase1 · computer-use 地基）。
//!
//! # 跟老 `legion_browser` 的关系
//!
//! 老工具（`domain/browser_tools.rs`）一行不改、继续注册。本声明是新工具，
//! 执行体在 `legion-ides/src/browser_tool_ex.rs`，走 computer-use 的 browser 地基。
//! 真机验证稳定后改 `tools.rs` 一行切换，老模块原地冻结。
//!
//! # ⚠️ schema 与 action 清单必须一致
//!
//! `tests` 里钉了「enum 与 action.description 双向一致」，加 action 时两处都要写。

use crate::domain::agent::ToolDescriptor;

/// 新工具名字。老工具叫 `legion_browser`，这个带 `_ex` 后缀以便并存。
pub const NAME: &str = "legion_browser_ex";

pub fn tools() -> Vec<ToolDescriptor> {
    vec![ToolDescriptor {
        icons: vec![],
        name: NAME.to_string(),
        description: Some(
            "驱动一个**真实浏览器**（computer-use 新地基，实验版）。给用户看的用 `legion_show`。\n\
             ⚠️ 验交互用 `click` / `type`，别用 `eval` —— eval 里 el.click() 是合成事件，React/Vue 会忽略。\n\
             ⚠️ 单会话：再 `open` 会关掉旧的。浏览器按 agent 独立，切换聊天不破坏会话。"
                .to_string(),
        ),
        input_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["open", "snapshot", "eval", "click", "type", "screenshot", "status", "close"],
                    "description": "要做什么。open=打开 URL / snapshot=读可访问性树（带 ref，比 innerText 结构化） / eval=跑 JS / click=真实鼠标点击 / type=真实键盘打字 / screenshot=截图（落盘 + 回流） / status=查当前会话 / close=关窗口。滚动用 eval（window.scrollTo）"
                },
                "url": {
                    "type": "string",
                    "description": "open 用：URL 或本地文件路径"
                },
                "visible": {
                    "type": "boolean",
                    "description": "open 用：默认 false = 无头不弹窗。传 true 才开真窗口",
                    "default": false
                },
                "expression": {
                    "type": "string",
                    "description": "eval 用：要执行的 JS 表达式（如 `document.title`）"
                },
                "selector": {
                    "type": "string",
                    "description": "click / type 用：CSS 选择器（如 `#submit`）。跟 ref 二选一；页面能 snapshot 时优先用 ref"
                },
                "ref": {
                    "type": "string",
                    "description": "click / type 用：snapshot 返回的 ref（如 `e1`）。跟 selector 二选一；页面变了要重新 snapshot。ref 命中不了会明确报 stale，不会点错元素"
                },
                "text": {
                    "type": "string",
                    "description": "type 用：要输入的文本"
                },
                "path": {
                    "type": "string",
                    "description": "screenshot 用：截图落盘位置。不传落临时目录"
                },
                "max_side": {
                    "type": "integer",
                    "description": "screenshot 用：回流缩略图长边上限。看不清传 1024 / 1920",
                    "default": 512
                },
                "interactive_only": {
                    "type": "boolean",
                    "description": "snapshot 用：只留可交互控件（按钮 / 链接 / 输入框…），省 token。默认 false = 整棵树",
                    "default": false
                },
                "max_nodes": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "snapshot 用：最多渲染几个节点（≥1 的整数）。不传 = 上游默认 400（复杂页可调大，省 token 可调小）"
                },
                "diff": {
                    "type": "boolean",
                    "description": "snapshot 用：只要相对上一次 snapshot 的变化（delta）。没有基线时上游给全量、返回里的 \"diff\" 为 false。默认 false",
                    "default": false
                }
            },
            "required": ["action"]
        })),
        ui_resource: None,
        visibility: None,
        entrypoints: None,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_actions_match_the_description() {
        let t = tools().into_iter().next().expect("该有一条声明");
        let schema = t.input_schema.expect("必须有 schema");
        let from_schema: Vec<String> = schema["properties"]["action"]["enum"]
            .as_array()
            .expect("action 必须有 enum")
            .iter()
            .map(|v| v.as_str().expect("enum 元素必须是字符串").to_string())
            .collect();
        let action_desc = schema["properties"]["action"]["description"]
            .as_str()
            .expect("action 必须有 description");
        let from_desc: Vec<String> = action_desc
            .split(" / ")
            .filter_map(|seg| {
                let seg = seg.strip_prefix("要做什么。").unwrap_or(seg);
                let (name, _) = seg.split_once('=')?;
                let name = name.trim();
                (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                    .then(|| name.to_string())
            })
            .collect();
        assert!(
            !from_desc.is_empty(),
            "没从 action description 认出任何动作"
        );
        for a in &from_schema {
            assert!(
                from_desc.contains(a),
                "action `{a}` 在 enum 里但 description 没写它"
            );
        }
        for a in &from_desc {
            assert!(
                from_schema.contains(a),
                "description 写了 `{a}` 但 enum 没有"
            );
        }
    }

    #[test]
    fn description_has_real_newlines() {
        let t = tools().into_iter().next().unwrap();
        let desc = t.description.unwrap();
        assert!(!desc.contains("\\n"), "字面反斜杠+n，转义写多了");
        assert!(desc.contains('\n'), "description 没有真换行");
    }

    #[test]
    fn schema_exposes_ref_for_click_and_type() {
        // 回归判据：snapshot 标了 ref，agent 拿 ref 去 click/type 必须走得通。
        // 接口断层曾表现为：schema 只有 selector、执行体把 ref_id 写死 None，
        // 于是 agent 按引导传 ref 却报 `element not found: selector matched no element: e1`。
        let t = tools().into_iter().next().unwrap();
        let schema = t.input_schema.expect("必须有 schema");
        let r = &schema["properties"]["ref"];
        assert_eq!(r["type"], "string", "schema 没暴露 ref 参数");
        let ref_desc = r["description"].as_str().unwrap_or("");
        assert!(
            ref_desc.contains("snapshot") && ref_desc.contains("selector"),
            "ref 的 description 没说清它来自 snapshot、跟 selector 二选一：{ref_desc}"
        );
    }

    #[test]
    fn schema_exposes_snapshot_switches() {
        // #1638：三个开关原本写死在执行体里、schema 里也没有 —— agent 根本够不着。
        // 这里钉 schema 侧（执行体侧透传在 legion-ides 的单测里钉）。
        let t = tools().into_iter().next().unwrap();
        let schema = t.input_schema.expect("必须有 schema");
        let p = &schema["properties"];
        assert_eq!(p["interactive_only"]["type"], "boolean");
        assert_eq!(p["diff"]["type"], "boolean");
        assert_eq!(p["max_nodes"]["type"], "integer");
        assert_eq!(
            p["max_nodes"]["minimum"], 1,
            "max_nodes 的 minimum 该跟执行体的 ≥1 一致"
        );
        for k in ["interactive_only", "max_nodes", "diff"] {
            let d = p[k]["description"].as_str().unwrap_or("");
            assert!(
                d.contains("snapshot"),
                "{k} 的 description 没说清是 snapshot 用的：{d}"
            );
        }
    }
}
