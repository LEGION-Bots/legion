//! **`legion_mcp` 的声明**（issue #175）—— agent 自己装 / 卸 / 挂 / 摘 MCP。
//!
//! # 为什么单独一个模块
//!
//! 同 `todo_tools.rs` 的理由：**agent 的说明书很长**，混在 `toolset.rs` 里
//! 会让「集的定义」变成杂物间。加新模块工具 = 在 `toolset.rs` extend 一行。
//!
//! # ⭐ 一个工具 + 五个 action（照 ides 的形状）
//!
//! | action | 干什么 |
//! |---|---|
//! | `list` | 有哪些 server、各自什么状态 |
//! | `install` | 装一个（写 toml → 起进程 → 验证握手） |
//! | `remove` | 卸一个（停进程 → 清注册表 → 删 toml） |
//! | `attach` | **挂给我**（工具出现在我的 schema 里） |
//! | `detach` | **从我身上摘掉**（工具消失，但 server 还在跑、别的 agent 还能用） |
//!
//! # ⚠️⚠️ 没有 `enable` / `disable`（这是本 issue 的核心判据）
//!
//! **workbuddy 需要它们，我们没有同一个问题。**
//!
//! ```text
//! workbuddy = 单 agent 多 session
//!   每个 session 都注入全部 MCP ⇒ 上下文爆炸
//!   它唯一的控制手段：让这个 server 别起（不起就不进上下文）
//!   ⇒ 它的 enable/disable 实际在解决「进不进上下文」，借用了「起不起进程」实现
//!
//! legion = N 个 agent，各自一份 McpRegistry
//!   attach 了什么就注入什么
//!   ⇒ 「进不进上下文」由 attach/detach 直接回答，不用绕道「起不起进程」
//! ```
//!
//! ⇒ **enable/disable 在 legion 是重复能力，而且绕远路。**
//!
//! **「起没起」是 `attach` 的副作用，不是独立动作**：调 `attach` 时如果
//! server 没起，平台自己会起（lazy start）。
//!
//! # ⚠️ 也不自动停
//!
//! 煊 2026-11-03：「侧载就直接启动维持就完事了。」
//!
//! MVP 不做 idle timeout / 自动 shutdown。理由：侧载 MCP 数量少、停了要重连体验差、
//! 有状态的 server 停掉可能丢状态。**将来真有压力再加 —— 那是平台内部策略，不是接口。**

use crate::domain::agent::ToolDescriptor;

/// `legion_mcp` 工具的名字（执行体那边也要用，别各写一份）。
pub const NAME: &str = "legion_mcp";

pub fn tools() -> Vec<ToolDescriptor> {
    vec![ToolDescriptor {
        name: NAME.to_string(),
        description: Some(
            "管理 MCP server（**你自己装、自己挂**）。一个工具五个动作。\n\
             \n\
             ## 动作\n\
             \n\
             · `list` —— 有哪些 server、各自什么状态（装了没 / 起了没 / 挂给谁）\n\
             · `install` —— 装一个：写配置 → 起进程 → **验证握手**。装完要 `attach` 才能用\n\
             · `remove` —— 卸一个：停进程 → 清注册表 → 删配置\n\
             · `attach` —— **挂给我**：工具出现在你的 schema 里\n\
             · `detach` —— **从我身上摘掉**：工具消失，但 server 还在跑（别的 agent 还能用）\n\
             \n\
             ## ⚠️ 没有 enable / disable\n\
             \n\
             想让工具消失用 `detach`，想让工具出现用 `attach`。\n\
             「起不起进程」是 attach 的副作用，不用你操心。\n\
             \n\
             ## 典型链路\n\
             \n\
             用户甩给你一份 MCP 文档（命令行或网址）→\n\
             `install` → `attach` → 工具可用。\n\
             \n\
             装不上会返回**具体原因**（命令不在 PATH / 握手失败 / token 是占位符）——\n\
             **自己修完重试**，别跳过。\n\
             \n\
             ## ⚠️ install 的失败是「保留现场」\n\
             \n\
             握手失败时**配置文件会留着**（错误信息里会说是哪个）。\n\
             修好环境后重新 `install` 会覆盖它；不想要了就 `remove`。\n\
             \n\
             ## ⚠️ token 用 `${VAR}` 引用，别硬编码\n\
             \n\
             env / headers 里的密钥写成 `\"${GITHUB_TOKEN}\"`，不要写明文。\n\
             写明文会警告；写成 `<您的令牌>` 这种占位符会**直接报错**\n\
             （它能连上、能列工具，只在真调时报一个跟 token 毫无关系的编码错误）。"
                .to_string(),
        ),
        input_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "install", "remove", "attach", "detach"],
                    "description": "要做什么"
                },
                "id": {
                    "type": "string",
                    "description": "server 的 id（= 配置文件名，只能是字母数字 `-` `_` `.`）。\
                                   install / remove / attach / detach 都要"
                },
                "transport": {
                    "type": "string",
                    "enum": ["stdio", "http"],
                    "description": "install 用。stdio = 本地起进程（`npx xxx`）；http = 连远程地址"
                },
                "command": {
                    "type": "string",
                    "description": "install + stdio 用：可执行命令（如 `npx` / `uvx` / 绝对路径）"
                },
                "args": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "install + stdio 用：命令行参数"
                },
                "url": {
                    "type": "string",
                    "description": "install + http 用：MCP 端点地址"
                },
                "env": {
                    "type": "object",
                    "additionalProperties": { "type": "string" },
                    "description": "install + stdio 用：环境变量。密钥用 `\"${VAR}\"` 引用，别写明文"
                },
                "headers": {
                    "type": "object",
                    "additionalProperties": { "type": "string" },
                    "description": "install + http 用：请求头。密钥同样用 `\"${VAR}\"`"
                },
                "name": {
                    "type": "string",
                    "description": "install 用：显示名（可中文）。省略时用 id"
                }
            },
            "required": ["action"]
        })),
        ui_resource: None,
        visibility: None,
    }]
}
