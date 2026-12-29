//! **`legion-watchdog_*` 三件套的声明**（issue #221）—— 会话内的条件轮询看门狗。
//!
//! # 为什么是三个平铺工具，不是一个带 action 的工具
//!
//! user 拍板：平铺三件套 `watchdog_start` / `watchdog_stop` / `watchdog_list` 先做，
//! action 模型先不做。将来要收口成一个 `legion_watchdog` 路由根工具时，
//! 只需加一个转发层把三个工具调一遍、再把这三个取消注册——**业务逻辑住在本 crate 的
//! `processes::watchdog`，不搬家**（这也是「业务逻辑从第一天就住 core」的纪律）。
//!
//! # 判据住在执行体旁边
//!
//! 声明这里只放「该不该用我」的选择依据（desc 六条硬规范），
//! 参数说明全进 `input_schema`。真正的判据（行级匹配 / 首跑回显 / 四终局）
//! 在 `processes::watchdog` 的纯函数里，有单测守着。

use serde_json::json;

use crate::domain::agent::ToolDescriptor;

/// 工具名前缀（执行体、hook、前端都读这些常量，别各写一份字面量）。
pub const START_NAME: &str = "watchdog_start";
pub const STOP_NAME: &str = "watchdog_stop";
pub const LIST_NAME: &str = "watchdog_list";

pub fn tools() -> Vec<ToolDescriptor> {
    vec![
        ToolDescriptor {
            icons: vec![],
            name: START_NAME.to_string(),
            // ⚠️ ≤200 字 / 首行 ≤100（toolset_desc_rules.rs 硬闸门）。
            // 只说「该不该用我」：会话内盯长任务（跑命令或盯 MCP tool）、不阻塞、条件达成叫醒你。
            description: Some(
                "起一个看门狗：后台反复跑一条 command，或反复调一个 MCP tool（mcp），某行命中正则就叫醒你。适合盯 CI / 文件 / API / 长任务状态，不阻塞你继续干活。\n\
                 start 会同步首跑一次回显，正则写错当场能看出来。复杂逻辑（command 模式）建议写 python 脚本封装轮询，跨 shell 通用。会话内一次性，超时自动停。"
                    .to_string(),
            ),
            input_schema: Some(json!({
                "type": "object",
                "properties": {
                    "tag": { "type": "string", "description": "任务标识（通知里带，用来认领 / stop）。同名已存在会拒绝，先 stop 再 start" },
                    "command": { "type": "string", "description": "每拍跑的 shell 命令（与 bash 工具同一 shell；Windows 装了 git-bash 就用它，否则 pwsh → powershell → cmd），stdout+stderr 合并后按行匹配。复杂轮询逻辑建议写成 python 脚本再调 python <脚本>，跨 shell 通用、不受方言影响。与 mcp 二选一（两个都给会报错）" },
                    "mcp": {
                        "type": "object",
                        "description": "MCP tool 探针（与 command 二选一）：每拍在宿主里调一次 MCP tool，把结果（或 field 指的那个字段）按行匹配 matchRegex。适合轮询 server 自己的查状态 tool（如 meshy 的 get_task）：先调创建类 tool 拿到 task_id，再起 watchdog 盯 get_task。权限：公共 server 没 attach 也放行（有 attach 规则时仍要过 include/exclude）；私有 server 只有自己的且 attach 了才放行。失败语义：Timeout / Transport 算这一拍没成、下一拍接着试；其余（没权限 / 没这个 server / 没这个 tool / 要登录）直接失败终局",
                        "properties": {
                            "server": { "type": "string", "description": "MCP server 的 id（legion_mcp list 里那个，如 meshy）" },
                            "tool": { "type": "string", "description": "要调的 tool 名（如 get_task）" },
                            "args": { "type": "object", "description": "原样传给 tool 的参数（如 {\"task_id\":\"...\"}）" },
                            "field": { "type": "string", "description": "从 tool 结果里取哪个字段当匹配文本（点分路径，如 status / data.status）；省略则拼 content[].text。取值三层兜底：structuredContent → content[].text 里的 JSON → 结果平铺；路径写错/不存在给哨兵文本 [探针字段不存在：path]。字段值按行匹配" }
                        },
                        "required": ["server", "tool"]
                    },
                    "matchRegex": { "type": "string", "description": "按行匹配的正则，任一行命中即达成。务必写锚定整行结论（如 ^SUCCESS$），别写裸词 success——会命中 not success 造成假阳性" },
                    "intervalSecs": { "type": "integer", "description": "轮询间隔秒", "default": 30 },
                    "timeoutSecs": { "type": "integer", "description": "总超时秒，到点未达成会通知并停止", "default": 1800 }
                },
                "required": ["tag", "matchRegex"]
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: STOP_NAME.to_string(),
            description: Some(
                "停掉一个看门狗（含正在跑的命令整棵树）。你主动停的，不发达成通知。\n\
                 tag 用 watchdog_list 查。"
                    .to_string(),
            ),
            input_schema: Some(json!({
                "type": "object",
                "properties": {
                    "tag": { "type": "string", "description": "要停的看门狗 tag" }
                },
                "required": ["tag"]
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: LIST_NAME.to_string(),
            description: Some(
                "列出你自己起的活跃看门狗（覆盖式快照，不是读了就清的流）。\n\
                 只列还在轮询的；达成 / 超时 / 失败后会自动消失。"
                    .to_string(),
            ),
            input_schema: Some(json!({
                "type": "object",
                "properties": {},
                "required": []
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
    ]
}
