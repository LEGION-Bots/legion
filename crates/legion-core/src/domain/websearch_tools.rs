//! **`legion-websearch` 的声明**（issue #855）—— dgc 托管的联网搜索。
//!
//! # 它跟谁长得像、跟谁不一样
//!
//! | 工具 | 谁提供 | 花谁的钱 | 开关 |
//! |---|---|---|---|
//! | `legion_fetch` | legion 自己（纯 HTTP） | 用户的网费 | 无 |
//! | `web_search`（volcengine-search 等 MCP） | 用户自己装的 MCP | 用户自己的第三方 key | MCP 的 attach/detach |
//! | **`legion-websearch`（本工具）** | **dgc** | **用户的 dgc 积分（按次）** | 输入框的联网 toggle |
//!
//! ⚠️ **它是平台工具集里第一个「调一次就花钱」的**。
//!
//! `toolset.rs` 的 D8 准入线写着「本集对所有 agent 免授权 —— 不跨房间 ⇒ 无害」，
//! 那个前提成立是因为**平台工具不花钱**。本工具打破了这个前提 ⇒ 它**不能**无条件生效，
//! 必须由 toggle 控制（见 `legion-ides/src/capability_sync.rs` —— #867 之后那个 hook
//! 是**表驱动**的，同时管联网与专业数据集两个能力）。
//! 这是设计约束，不是实现选择。
//!
//! # ⚠️ 为什么描述里必须写清「跟本机的 `web_search` 不是一回事」
//!
//! 这台机器上**确实两个都有**（`volcengine-search` / 付费的 dgc 搜索）。
//! 不写清的话：
//!
//! - agent 会选错（选了免费的那个，用户以为关了开关就不花钱）
//! - 用户会以为「关了 toggle 就不花钱了」，而 agent 转去用另一个 ——
//!   **那也是花钱，只是花他自己的火山账号**
//!
//! 名字不撞车（`legion-websearch` vs `web_search`），冲突在**语义**。

use serde_json::json;

use crate::domain::agent::ToolDescriptor;

/// `legion-websearch` 工具的名字（执行体那边也要用，别各写一份）。
///
/// ⚠️ 名字带**连字符**，平台现有工具全是 `legion_xxx`（下划线）。
/// 本单按 #855 已拍的名字实现；要统一成下划线只需改这一个常量
/// （执行体、hook、前端都读它，没有第二份字面量）—— 但要先问一句。
pub const NAME: &str = "legion-websearch";

/// 单轮最多搜几次（硬闸，见 #855 §8）。
///
/// # ⚠️ 为什么是「单轮」而不是「每次会话」
///
/// legion **没有 subagent 工具**（全仓 grep `subagent|sub_agent|spawn_agent`
/// 只命中进程注册表）⇒ dsh 那种「agent 扇出子代理把额度跑爆」在结构上不可能发生。
/// 能发生的只有**单 agent 一轮里循环调**，5 次足够一次调研。
///
/// # ⚠️ 三层保护里只有这一层是安全边界
///
/// | 层 | 作用 | 能被绕过吗 |
/// |---|---|---|
/// | ① toggle（意图） | 让工具从 schema 消失 | 可能被 bug 绕过 |
/// | ② 计费回显（知情） | 每次告诉用户花了多少 | 只是告知 |
/// | ③ **单轮上限 + dgc 余额/熔断（止损）** | 真挡住 | **绕不过** |
pub const MAX_CALLS_PER_TURN: usize = 5;

pub fn tools() -> Vec<ToolDescriptor> {
    vec![ToolDescriptor {
        icons: vec![],
        name: NAME.to_string(),
        // ⚠️ **≤200 字**（`toolset_desc_rules.rs` 的硬闸门）：desc 只回答
        //    「该不该用我」。参数形状在 `input_schema`、出错了怎么办在
        //    `hint`、返回值字段在 toolresult 自己 —— 都不该在这儿重复。
        //
        // ⚠️ 「每次扣积分」和「本机另有搜索工具」这两条**必须留**：
        //    它们是**选择依据**（选错 = 花错人的钱），不是用法说明。
        description: Some(
            "联网搜索（dgc 托管）。**每次调用扣用户的 dgc 积分** —— 只在真需要现网信息时用。\n\
             \n\
             ⚠️ 读 `summary`，不是 `snippet`。\n\
             ⚠️ 结果带 `score`；分低=没打中（自造词尤其），换通用技术词重搜。\n\
             ⚠️ 本机另有 `web_search`（volcengine 等）—— 那是用户自己的 key，别混着用。"
                .to_string(),
        ),
        input_schema: Some(json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "搜索词，1~128 字。支持 `site:` / `-site:` / 引号（上游 DeepSeek 支持）"
                },
                "count": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 50,
                    "description": "要几条结果，默认 3。⚠️ 每条约 2.4 KB（summary 常常上千字），要 10 条约 24 KB、很吃上下文。上游上限 50，超了会被夹紧"
                }
            },
            "required": ["query"]
        })),
        // 平台工具没有界面（D8：「形状一样」不是「它们真的一样」）
        ui_resource: None,
        // 平台工具不走 MCP、没有 `_meta` ⇒ 「没声明」是**事实**，不是占位
        visibility: None,
        entrypoints: None,
    }]
}
