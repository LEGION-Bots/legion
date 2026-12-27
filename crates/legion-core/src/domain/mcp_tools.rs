//! **`legion_mcp` 的声明**（issue #175）—— agent 自己装 / 卸 / 挂 / 摘 MCP。
//!
//! # 为什么单独一个模块
//!
//! 同 `todo_tools.rs` 的理由：**agent 的说明书很长**，混在 `toolset.rs` 里
//! 会让「集的定义」变成杂物间。加新模块工具 = 在 `toolset.rs` extend 一行。
//!
//! # ⭐ 一个工具 + 七个 action（照 ides 的形状）
//!
//! | action | 干什么 |
//! |---|---|
//! | `list` | 有哪些 server、各能拿多少工具（**拿不到时给原因**，含「被人停用」） |
//! | `install` | 装一个（写 toml → 起进程 → 验证握手） |
//! | `remove` | 卸一个（停进程 → 配置移进回收站 → 清注册表 → 清开关记录） |
//! | `attach` | **挂给我**（工具出现在我的 schema 里） |
//! | `detach` | **从我身上摘掉**（工具消失，但 server 还在跑、别的 agent 还能用） |
//! | `restart` | **重启一个僵死的**（收尸 + 重连；进程活着但不应答时唯一的自救手段）|
//! | `auth` | **发起一次 OAuth 授权**（#1615）—— `begin` → 等 `Pending` 拿地址 → 拉起系统默认浏览器；返回值带 `AuthState` 原样 |
//!
//! ## `auth` 的边界（别做错）
//!
//! - **agent 发起 ≠ 同意**：同意永远在浏览器里、由人点。agent 只能把人带到授权页。
//! - **没有登录入口就报错** —— 不拿 `mcp.url` / origin 拼（猜的会被 audience restrict 拒）。
//! - **幂等**：`Starting` / `Pending` 期间再调 → 同一个 `authUrl`，不重新注册（`begin` 自带）。
//! - **没接 coordinator / opener 的环境**（测试 / 探针 / `scope.mcp()` 那条路径）→ 如实说「这个环境不支持 auth」。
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
        icons: vec![],
        name: NAME.to_string(),
        description: Some(
            "管理 MCP server（**你自己装、自己挂**）。action 就是它干的事。\n\
             \n\
             ⚠️ 没有 enable/disable —— 消失 `detach`，出现 `attach`。\n\
             ⚠️ `0 attach` ≠「不能用」，只是还没挂上你 —— attach 一次就够。\n\
             ⭐ 要能力直接 attach，别绕道 bash / curl。\n\
             ⚠️ 要登录 ⇒ `auth`（拉起浏览器，人点同意）。"
                .to_string(),
        ),
        input_schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": [
                        "list",
                        "install",
                        "remove",
                        "attach",
                        "detach",
                        "restart",
                        "auth"
                    ],
                    "description": "要做什么。list=有哪些 server、各能拿多少工具（拿不到时给原因） / install=装一个（写配置 → 起进程 → 验证握手；**默认装给自己**，`shared=true` 装到公共；装完要 attach 才能用）/ remove=卸一个（停进程 → 配置移进回收站，不是彻底删 → 清注册表 → 清开关记录；只能删自己的和公共的）/ attach=挂给我（工具进你的 schema）/ detach=从我身上摘掉（工具消失但 server 还在跑，别的 agent 还能用）/ restart=重启一个僵死的（收尸 → 重连 → 验证握手）/ auth=发起一次 OAuth 授权（该 server 要登录时；拉起系统默认浏览器，人在浏览器里点同意；返回里带授权地址，Pending 期间再调幂等拿同一地址）。**没有 enable / disable**"
                },
                "id": {
                    "type": "string",
                    "description": "server 的 id（= 配置文件名，只能是字母数字 `-` `_` `.`）。\
                                   install / remove / attach / detach / restart / auth 都要"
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
                },
                "icon": {
                    "type": "string",
                    "description": "install 用：server 图标 URL（`https://…` 或 `data:image/…`）。\
                                   从 registry 条目原样传；写进 mcp toml 的 `icon`，右栏 MCP App 在 server 没自报 icons 时显示。不安全地址会被忽略"
                },
                "shared": {
                    "type": "boolean",
                    "description": "install 用：`true` = 装到**公共**（`~/.legion/mcp/`，id 不带前缀，所有 agent 都能 attach）；\
                                   **默认 false** = 只装给自己（注册名 `<agent>.<id>`）。\
                                   ⚠️ 公共配置里的 `${secret:x}` 只读公共凭据层，**读不到任何 agent 的私有 secret** ——\
                                   要 per-agent 凭据就别装公共（会当场报错，不会静默写成空值）"
                },
                "include": {
                    "type": "string",
                    "description": "attach 用：只挂**匹配的工具**（glob：`*` 任意串 / `?` 单字符；多个用逗号分隔，如 `issue_*,get_me`）。\
                                   省略 = 全部。一个都没匹配上会**报错并列出它有哪些工具**。\
                                   注意：它只能**再筛**，平台排除掉的工具写什么都拿不回来"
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

    /// ⭐⭐ **#471 的真正判据：`include` 必须在**声明里**看得见。**
    ///
    /// ## 为什么这条非有不可
    ///
    /// `mcp_manager_tool.rs` 里 `read_glob_list(args, "include")` 一直存在 ——
    /// 代码路径是通的。但工具声明（模型看到的那份 schema）里没有这个字段，
    /// 所以**模型永远生成不出这个参数**。
    ///
    /// 作者读代码会看到「已经实现了」，只有用的人会发现门上没把手。
    /// 「代码有 ≠ 我拿到」—— 判据是**schema 里看得见的才算数**。
    ///
    /// ⚠️ 断言打在整个 `input_schema` 上而不是 `to_string().contains("include")`：
    /// 后者会被任何一段提到 include 的说明文字命中（**断言范围过宽 = 假阳性**）。
    #[test]
    fn attach_的_include_在声明里看得见() {
        let mcp = tools()
            .into_iter()
            .find(|t| t.name == "legion_mcp")
            .expect("应该有 legion_mcp 这个工具");

        let props = mcp
            .input_schema
            .as_ref()
            .and_then(|s| s.get("properties"))
            .and_then(|p| p.as_object())
            .expect("legion_mcp 应该有 properties");

        let inc = props
            .get("include")
            .expect("⚠️ schema 里没有 include —— agent 永远传不进来（#471）");

        // ① 要是 `string`：`read_glob_list` 两种都吃，但让模型写数组容易写错括号，
        //    而那种错会变成一个看不懂的 JSON 解析失败
        assert_eq!(
            inc.get("type").and_then(|t| t.as_str()),
            Some("string"),
            "include 该声明成 string（逗号分隔）：{inc}"
        );

        // ② 说明里要说清「省略 = 全部」—— 这是最容易写反的语义
        let desc = inc
            .get("description")
            .and_then(|d| d.as_str())
            .unwrap_or("");
        assert!(
            desc.contains("省略"),
            "必须说清省略的语义（省略 = 全部，不是都不给）：{desc}"
        );
        // ③ 也要说清它绕不过平台 exclude —— 不然 agent 会以为这是权限边界
        assert!(desc.contains("平台"), "必须说清它拿不回平台排除的：{desc}");
    }

    /// ⭐⭐ **#1159：`shared` 必须在声明里看得见。**
    ///
    /// 跟 `include` 那条同一个病根：`mcp_manager_tool` 里读 `args["shared"]`
    /// 只是代码路径通；模型看到的那份 schema 里没有它，就**永远生成不出来** ——
    /// 「代码有 ≠ 我拿到」。
    ///
    /// ⚠️ 同时守默认语义：`shared` 不传 = 私有。说明里必须说清，
    /// 否则模型会以为「大家默认都装公共」。
    #[test]
    fn install_的_shared_在声明里看得见() {
        let mcp = tools()
            .into_iter()
            .find(|t| t.name == "legion_mcp")
            .expect("应该有 legion_mcp 这个工具");

        let props = mcp
            .input_schema
            .as_ref()
            .and_then(|s| s.get("properties"))
            .and_then(|p| p.as_object())
            .expect("legion_mcp 应该有 properties");

        let shared = props
            .get("shared")
            .expect("⚠️ schema 里没有 shared —— agent 永远装不了公共 MCP（#1159）");

        assert_eq!(
            shared.get("type").and_then(|t| t.as_str()),
            Some("boolean"),
            "shared 该声明成 boolean：{shared}"
        );

        let desc = shared
            .get("description")
            .and_then(|d| d.as_str())
            .unwrap_or("");
        assert!(
            desc.contains("默认"),
            "必须说清缺省语义（不传 = 私有）：{desc}"
        );
        assert!(
            desc.contains("公共"),
            "必须说清 true 是装到公共（谁都能 attach）：{desc}"
        );
    }

    /// ⭐ `install` 的 `icon` 必须在声明里看得见（同 #471 / #1159 的病根：
    /// 执行体读 `args["icon"]` 只是代码路径通，schema 里没有模型就生成不出来）。
    #[test]
    fn install_的_icon_在声明里看得见() {
        let mcp = tools()
            .into_iter()
            .find(|t| t.name == "legion_mcp")
            .expect("应该有 legion_mcp 这个工具");
        let props = mcp
            .input_schema
            .as_ref()
            .and_then(|s| s.get("properties"))
            .and_then(|p| p.as_object())
            .expect("legion_mcp 应该有 properties");
        let icon = props
            .get("icon")
            .expect("⚠️ schema 里没有 icon —— agent 装的时候传不进图标");
        assert_eq!(
            icon.get("type").and_then(|t| t.as_str()),
            Some("string"),
            "icon 该声明成 string：{icon}"
        );
        let desc = icon
            .get("description")
            .and_then(|d| d.as_str())
            .unwrap_or("");
        assert!(desc.contains("https"), "要说明只接受安全 URL：{desc}");
    }

    /// ⭐⭐ #1615：`auth` 必须在**声明**里看得见。
    ///
    /// 跟 `include` / `shared` 同一病根：执行体里写了 `"auth" => …` 只是代码路径通；
    /// 模型看到的那份 schema 的 `enum` 里没有它，就永远生成不出这个 action。
    ///
    /// ⚠️ 断言打在 `properties.action.enum` 这个**数组**上，不是 `to_string().contains("auth")`
    /// —— 后者会被任何一段提到 auth 的说明文字命中（假阳性）。
    #[test]
    fn auth_的_action_在声明里看得见() {
        let mcp = tools()
            .into_iter()
            .find(|t| t.name == "legion_mcp")
            .expect("应该有 legion_mcp 这个工具");

        let props = mcp
            .input_schema
            .as_ref()
            .and_then(|s| s.get("properties"))
            .and_then(|p| p.as_object())
            .expect("legion_mcp 应该有 properties");

        let action = props.get("action").expect("legion_mcp 应该声明 action");
        let variants = action
            .get("enum")
            .and_then(|e| e.as_array())
            .expect("action 应该是一个 enum 数组");

        assert!(
            variants.iter().any(|v| v.as_str() == Some("auth")),
            "⚠️ schema 的 action enum 里没有 auth —— agent 永远调不到（#1615）：{variants:?}"
        );
        // 顺带钉住另外六个还在（没被这次改动掉）
        for a in ["list", "install", "remove", "attach", "detach", "restart"] {
            assert!(
                variants.iter().any(|v| v.as_str() == Some(a)),
                "action enum 少了 {a}：{variants:?}"
            );
        }
    }
}
