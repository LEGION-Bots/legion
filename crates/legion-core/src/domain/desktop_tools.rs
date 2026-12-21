//! `legion_desktop` 的声明（computer-use 桌面地基）。
//!
//! # 它是什么
//!
//! computer-use 有两条腿：`browser`（已由 `legion_browser_ex` 接）和**桌面**（本工具）。
//! 桌面这条腿走 `dispatch(Action)`：Windows 上是 UI Automation 读无障碍树 +
//! 后台 pattern 动作；没有 pattern 的点击/打字走 `activate`（前台 enigo）。
//!
//! # ⚠️ 跟 `legion_browser_ex` 的分工
//!
//! 浏览器的事用 `legion_browser_ex`（CDP，按 agent 隔离 profile，右栏投屏）。
//! 本工具面向**本机桌面上的窗口**：记事本、资源管理器、微信、设置页……
//! 两者共用同一台机，但会话状态互不相干。
//!
//! # ⚠️ schema 与 action 清单必须一致
//!
//! 本文件里钉了「enum 与 action.description 双向一致」的闸门，加 action 时两处都要写。
//! 执行体在 `legion-ides/src/desktop_tool.rs`，那里另有一条「每个 enum action 都真能被
//! computer-use parse 出来」的闸门（本 crate 不依赖 computer-use，不能在这里测）。

use crate::domain::agent::ToolDescriptor;

/// 工具名。
pub const NAME: &str = "legion_desktop";

/// v1 接的 action 清单（= schema enum）。
///
/// 只挑「桌面自动化最小闭环」：看（state/tree/screenshot/window/app）→ 动（UIA 后台 + 前台）→
/// 等 → 诊断。computer-use 有 83 个 Action，其中 30 多个是 browser_*（归 `legion_browser_ex`），
/// 余下的 macOS-only（menu_* / dock_* / spaces_* / apple_event / shortcuts_* / window_*）
/// 在 Windows 上本来就是 `unsupported`，不接。
pub const ACTIONS: &[&str] = &[
    "get_state",
    "tree",
    "screenshot",
    "list_windows",
    "list_apps",
    "press",
    "set_value",
    "focus",
    "scroll_to",
    "click",
    "type",
    "key",
    "scroll",
    "drag",
    "wait",
    "verify",
    "doctor",
];

pub fn tools() -> Vec<ToolDescriptor> {
    vec![ToolDescriptor {
        icons: vec![],
        name: NAME.to_string(),
        description: Some(
            "驱动本机真实桌面（computer-use 地基）：看窗口、读无障碍树、截图、点按打字。\n\
             后台优先（Windows UI Automation，不抢焦点）；没有 UIA pattern 的点击/打字走前台，会抢焦点。\n\
             浏览器里的活用 legion_browser_ex，不用这个。"
                .to_string(),
        ),
        input_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ACTIONS,
                    "description": "要做什么。get_state=看当前状态（显示器/光标/前台窗口/无障碍树） / tree=读目标窗口的无障碍树（节点带 element 序号） / screenshot=截图（落盘 + 回流给你看） / list_windows=列可见窗口（z-order，0 最前） / list_apps=列运行中的应用（带 pid） / press=按 element（UIA 后台，不抢焦点） / set_value=改 element 的值（密码框拒绝，不抢焦点） / focus=把焦点给 element（不抢焦点） / scroll_to=把 element 滚进可视区（不抢焦点） / click=点坐标或 element（Windows 走前台） / type=打字（Windows 走前台） / key=按组合键（如 ctrl+c） / scroll=滚轮 / drag=拖拽（按住→移动→松开） / wait=等条件成立（或纯睡 ms） / verify=断言条件成立（超时即失败） / doctor=查无障碍与输入能力"
                },
                "app": {
                    "type": "string",
                    "description": "目标应用：名字 / pid（list_apps 里那个）。不传 = 前台窗口的应用"
                },
                "window": {
                    "type": "string",
                    "description": "目标窗口：标题 / 序号（0=最前）/ `id:<数字>`（list_windows 里那个）。给了就按它定位（不必再给 app）；不传 = app 的窗口；两个都不传 = 前台窗口"
                },
                "element": {
                    "type": "integer",
                    "description": "tree 返回的 element 序号。对同一 app/window/session 的最近一次 tree 有效；树变了会报 stale_element 而不是点错"
                },
                "x": { "type": "integer", "description": "屏幕坐标 x（与 screenshot 的 region / origin 同一空间）" },
                "y": { "type": "integer", "description": "屏幕坐标 y（与 screenshot 的 region / origin 同一空间）" },
                "text": { "type": "string", "description": "type 用：要打的字 / wait、verify 的文本条件" },
                "keys": { "type": "string", "description": "key 用：组合键，如 `ctrl+c`、`enter`、`alt+tab`" },
                "value": { "type": "string", "description": "set_value 用：新值 / wait、verify 的值条件" },
                "count": { "type": "integer", "description": "click / press 的连点次数（1–3）" },
                "button": { "type": "string", "enum": ["left", "right", "middle"], "description": "click / drag 用：鼠标键" },
                "dx": { "type": "integer", "description": "scroll 用：横向滚轮量" },
                "dy": { "type": "integer", "description": "scroll 用：纵向滚轮量（正=向下）" },
                "path": {
                    "description": "drag 用：点序列 `x,y,x,y` 或 `[[x,y],…]`（数组会被压平成字符串）"
                },
                "output": { "type": "string", "description": "screenshot 用：落盘路径。不传落临时目录" },
                "region": { "type": "string", "description": "screenshot 用：区域 `x,y,w,h`" },
                "marks": { "type": "boolean", "description": "screenshot 用：在图上标出 element 编号（跟 tree 的序号对得上）" },
                "return_state": { "type": "boolean", "description": "动作执行后带回无障碍树（看这一下点对了没）" },
                "state_diff": { "type": "boolean", "description": "只带回树的 diff（比 return_state 省 token）。⚠️ Windows 上 diff 目前恒为 null（上游未实现），等于只挂 state、不带树" },
                "include_screenshot": { "type": "boolean", "description": "动作执行后另拍一张图，缩略图在同一回合回流给你看（省掉一次 screenshot 往返）。只对会改状态的动作有效，只读动作（tree/get_state/wait/verify…）不拍。图是动作刚结束那一刻的，界面可能还没稳定。为挂回执 legion 会自动补 state_diff" },
                "require_background": { "type": "boolean", "description": "true = 不许走前台（Windows 上的 click/type/key/scroll 会直接失败，不抢焦点）" },
                "timeout_ms": { "type": "integer", "description": "wait / verify 用：超时毫秒（wait 默认 10000，verify 默认 2000）" },
                "ms": { "type": "integer", "description": "wait 用：纯睡眠毫秒（不给条件时）" },
                "element_state": { "type": "string", "description": "wait / verify 用：等 element 进入的状态" },
                "window_state": { "type": "string", "description": "wait / verify 用：等目标窗口的状态" },
                "tree_change": { "type": "boolean", "description": "wait / verify 用：等树跟 baseline 相比变了" },
                "app_running": { "type": "string", "description": "wait / verify 用：等某个应用跑起来" },
                "title": { "type": "string", "description": "wait / verify 用：等窗口标题匹配" }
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
    fn 声明只有一条且名字对得上() {
        let t = tools();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].name, NAME);
    }

    #[test]
    fn enum_与_action_description_双向一致() {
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
        assert_eq!(from_schema.len(), ACTIONS.len());
    }

    #[test]
    fn action_清单与_const_一致() {
        let t = tools().into_iter().next().unwrap();
        let schema = t.input_schema.unwrap();
        let from_schema: Vec<&str> = schema["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(from_schema, ACTIONS);
    }

    #[test]
    fn include_screenshot_在_schema_里且写的是动作后() {
        let t = tools().into_iter().next().unwrap();
        let schema = t.input_schema.unwrap();
        let prop = &schema["properties"]["include_screenshot"];
        assert_eq!(
            prop["type"], "boolean",
            "缺 include_screenshot 属性：{prop}"
        );
        let desc = prop["description"].as_str().unwrap_or("");
        assert!(desc.contains("动作"), "描述得说清是动作之后的图：{desc}");
        assert!(desc.contains("只读"), "只读动作不拍 —— 得写出来：{desc}");
    }

    #[test]
    fn desc_硬规范_首行100_总200() {
        let t = tools().into_iter().next().unwrap();
        let desc = t.description.expect("必须有 desc");
        let first_line = desc.lines().next().unwrap_or("");
        assert!(
            first_line.chars().count() <= 100,
            "首行 {} 字 > 100",
            first_line.chars().count()
        );
        assert!(
            desc.chars().count() <= 200,
            "desc 总 {} 字 > 200",
            desc.chars().count()
        );
        assert!(!desc.contains("##"), "desc 不许有 ## 小节标题");
    }
}
