//! **三个记忆工具的声明** —— agent 查自己的记忆（issue #215）。
//!
//! 执行体在 `legion-ides` 的 `memory_tools.rs`（它持有 `LegionMemoryView`），
//! 这里只有**声明**（名字 + 说明 + schema）。单一事实源：执行体用
//! `platform_spec(name)` 读这里，**绝不抄第二份**。
//!
//! # 为什么是三个工具，不是一个带参数的
//!
//! 三条**输入轴完全不同**，合成一个会让 schema 变成「query 或 id 二选一」——
//! 模型很容易两个都不传、或者都传：
//!
//! | 工具 | 输入 | 回答 |
//! |---|---|---|
//! | `recall_memory` | **关键词** | 「关于 X 我记得什么」 |
//! | `read_memory` | **id + 范围** | 「这件事的前因后果」 |
//! | `memory_status` | **无** | 「我一共有多少记忆、哪段是空的」 |
//!
//! 分开之后，agent 在工具列表里**一眼就能看见「可以看前后文」这个能力** ——
//! 合成一个的话它根本不知道有这回事。
//!
//! # ⭐ 这三个工具合起来才构成「四象限」的闭环
//!
//! ```text
//! ① 知道自己知道    → recall_memory 命中，直接答
//! ② 知道自己不知道  → memory_status 报出空白段，于是去搜
//! ③ 不知道自己知道  → 靠每轮常驻注入（recent_experiences）提醒
//! ④ 不知道自己不知道 → ⚠️ 唯一没救的那个 —— memory_status 是**唯一的出口**
//! ```
//!
//! ⚠️ ④ 那条的关键：**只报总数等于没说**。必须报出「哪几天是空的」，
//! agent 才会想到去搜那段，而不是以为自己记得全。

use crate::domain::agent::ToolDescriptor;

/// 工具名 —— 执行体那边也要用，**别各写一份**。
pub const RECALL_NAME: &str = "recall_memory";
pub const READ_NAME: &str = "read_memory";
pub const STATUS_NAME: &str = "memory_status";

pub fn tools() -> Vec<ToolDescriptor> {
    vec![
        ToolDescriptor {
            icons: vec![],
            name: RECALL_NAME.to_string(),
            description: Some(
                "按关键词查你自己的记忆（过去的经历，不是聊天记录）。\n\
                 \n\
                 · 用户提到「上次」「之前」「你还记得吗」⇒ **先查，别凭印象答**\n\
                 · 要判断某件事是不是做过 ⇒ 查过再说，别猜\n\
                 · 用户说的东西你觉得眼熟但想不起细节\n\
                 · 返回的每条后面带 〔id=...〕，用 `read_memory` 看那条的前因后果\n\
                 · ⚠️ 「没找到」分三种，别混：记忆库还是空的（还没东西可搜）/ 没有找到与「X」相关的记忆（库里有，这个词没关联上）/ 没对上但有个近似候选\n\
                 · ⚠️ 近似候选是**猜的**不是确认，别当事实转述给用户\n\
                 · ⚠️ 命中多时只给前若干条，输出会写「共 N 条命中，本次给 K 条（不是全部）」—— 要更多就换更具体的词再查"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "检索关键词。**用实词**（人名 / 项目名 / 具体术语），\
                                        别用「上次那件事」这种代词 —— 检索是按字面匹配的"
                    }
                },
                "required": ["query"]
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: READ_NAME.to_string(),
            description: Some(
                "看某条记忆的**前因后果** —— 传 `recall_memory` 返回的 〔id=...〕，\
                 会返回那条之前和之后各若干条经历。\n\
                 \n\
                 · `recall_memory` 给的是**点**（碎片单句），这个工具把点变成线 —— 还原成一段叙事\n\
                 · 用于「我知道这件事发生过，但不知道为什么会发生 / 后来怎样了」\n\
                 · ⚠️ 两端会写「上面还有 N 条更早的没显示」或「这已经是最早的经历了」—— **这两个不是一回事**\n\
                 · 看到「还有 N 条」时别说「记忆从这里开始」；想看更早，用更靠前那条的 id 再读一次\n\
                 · ⚠️ 默认窗口前后各 10 条 ≈ 1 万字符 —— 只想看紧邻的几条就传 `back` / `forward`（如 2、2）"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": {
                        "type": "integer",
                        "description": "记忆的 id（`recall_memory` 结果里的 〔id=...〕，是 18-20 位的大整数，**原样抄**）"
                    },
                    "back": {
                        "type": "integer",
                        "default": 10,
                        "description": "往前取几条（更早的）"
                    },
                    "forward": {
                        "type": "integer",
                        "default": 10,
                        "description": "往后取几条（更晚的）"
                    }
                },
                "required": ["id"]
            })),
            ui_resource: None,
            visibility: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: STATUS_NAME.to_string(),
            description: Some(
                "查看你自己的记忆体状态：一共多少条经历、最早从哪天开始、\
                 最近哪些天没有记忆。\n\
                 \n\
                 · ⭐ **当你不确定「这件事我到底有没有记忆」时，先看这个，再决定要不要搜**\n\
                 · 唯一能救「不知道自己不知道」那种情况 —— 你**不知道**「10月15到20日一条记忆都没有」，就永远不会去搜那段，会以为自己记得全\n\
                 · 它把四象限的 ④ 降级成 ②：**先让你看见洞，你才会去填**\n\
                 · ⚠️ 空白**不等于**「那几天没发生事」—— 可能是没聊，也可能是没被提炼\n\
                 · ⚠️ 只给统计不给内容；要看内容用 `recall_memory`（按话题）或 `read_memory`（按位置取前后文）"
                    .to_string(),
            ),
            // 无参数（资源型：空参 = 读），但 schema 仍要显式声明是对象
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {}
            })),
            ui_resource: None,
            visibility: None,
        },
    ]
}
