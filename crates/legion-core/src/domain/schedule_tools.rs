//! **闹钟这一组平台工具**（`legion_schedule_*`，共 4 个）。
//!
//! 跟 `todo_tools.rs` 同一个理由单独成文件：这一组 description 是常驻在每轮
//! 上下文里的，要逐个按硬规范打磨，混进 `toolset.rs` 会变杂物间。
//!
//! ## ⚠️ 为什么口上的时间**不是** epoch 秒
//!
//! 库里存的是 epoch 秒（机器做区间比较），但**口的形状是给人 / 给 agent 写的**：
//! `2026-12-15 10:00` / `09:00` / `[mon, wed, fri]`。
//! 判据：**agent 没有钟** —— 让它自己算 epoch 是必错的（它不知道时区偏移，
//! 也不知道今天几号）。解析在 `domain::schedule::parse_local_datetime`，
//! 界面那条口用的是同一个（见那里的注释）。
//!
//! ## 四条贯穿全部 description 的规矩
//!
//! 1. **身份注入**：`createdBy` 由平台填，**不是参数** —— 否则 agent 能冒充人类建闹钟。
//!    `agentId` 是参数（派给别人是正当用法，见 #1277：用户会让总管替他建一批）。
//! 2. **到点只发通知，不执行脚本** —— 做什么由被叫醒的 agent 自己决定。
//! 3. **不补偿**：legion 没在跑的那段时间里的点不会补跑。
//! 4. **停用不是删除**：`enabled=false` 可逆，`delete` 不可逆。

use crate::domain::agent::ToolDescriptor;

/// 闹钟这一组的 4 个工具。
///
/// ⚠️ **顺序有意义**：agent 读列表时前面的更容易被记住。按「先看 → 再动手」排。
pub fn tools() -> Vec<ToolDescriptor> {
    vec![
        ToolDescriptor {
            icons: vec![],
            name: "legion_schedule_list".to_string(),
            description: Some(
                "读闹钟 —— 全部（含禁用的、已过期的），可按 agent 筛。\n\
                 \n\
                 ⚠️ 不传 agentId = 全部泳道。它**含禁用的行**（界面上压暗但可见），\
                 别据「它在列表里」判断「它现在会响」—— 看每条的 enabled + 窗口。\n\
                 ⚠️ 每条带 `nextAt`（算出来的下次触发时刻，`null` = 不会再响）和 `describe`（人话）。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "agentId": {
                        "type": "string",
                        "description": "只看某条泳道（agent id，如 \"t2\"）；不传 = 全部"
                    }
                }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_schedule_create".to_string(),
            description: Some(
                "建一条闹钟 —— 到点唤醒指定 agent，并把 prompt 原文交给它。\n\
                 \n\
                 ⚠️ 这是「按时间叫醒」不是定时脚本：到点只发一条通知，做什么由被叫醒的 agent 自己决定。\n\
                 ⚠️ **错过不补**：legion 没在跑的那段时间里的点不会补跑。\n\
                 ⚠️ 没有 cron 表达式：用 kind 选节奏。你建的，建者记成你。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "闹钟名，一句话，如「晨间巡检」"
                    },
                    "prompt": {
                        "type": "string",
                        "description": "到点要让 agent 做什么。**原文**交给它，不摘要 —— 它没地方去查正文"
                    },
                    "kind": {
                        "type": "string",
                        "enum": ["once", "daily", "weekly", "every"],
                        "description": "什么时候响：一次 / 每天 / 每周几 / 每隔多久"
                    },
                    "at": {
                        "type": "string",
                        "description": "kind=once 必填：本地时间 `2026-12-15 10:00`（也可只写日期 = 当天 00:00）"
                    },
                    "time": {
                        "type": "string",
                        "description": "kind=daily / weekly 必填：本地钟点 `09:00`"
                    },
                    "days": {
                        "type": "array",
                        "items": {
                            "type": "string",
                            "enum": ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
                        },
                        "description": "kind=weekly 必填：哪几天。工作日 = [\"mon\",\"tue\",\"wed\",\"thu\",\"fri\"]"
                    },
                    "everyMinutes": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "kind=every 必填：每隔多少分钟（360 = 每 6 小时）。最细 1 分钟"
                    },
                    "startAt": {
                        "type": "string",
                        "description": "活性窗口起点（本地时间）。不传 = 创建时刻（现在就生效）"
                    },
                    "endAt": {
                        "type": "string",
                        "description": "活性窗口终点（本地时间）。不传 = 永不结束"
                    },
                    "agentId": {
                        "type": "string",
                        "description": "挂在谁的泳道上（agent id，如 \"t1\"）。不传 = 你自己"
                    },
                    "enabled": {
                        "type": "boolean",
                        "default": true,
                        "description": "建完是否启用。默认 true"
                    }
                },
                "required": ["name", "prompt", "kind"]
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_schedule_update".to_string(),
            description: Some(
                "改一条闹钟（字段级）。只传要改的字段。\n\
                 \n\
                 ⚠️ 改**节奏**要整套给：kind + 对应的 time/at/days/everyMinutes —— \
                 换了 kind，旧字段就无意义了。\n\
                 ⚠️ 只想让它别响 ⇒ enabled=false，**别 delete**（删了不可逆）。\n\
                 ⚠️ 别人建的你改不了（返回 notOwner + 真正的主人）。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "description": "闹钟 id（形如 `s1a2b…`）。先 list 拿"
                    },
                    "name": { "type": "string", "description": "新名字" },
                    "prompt": { "type": "string", "description": "新的「到点做什么」原文" },
                    "kind": {
                        "type": "string",
                        "enum": ["once", "daily", "weekly", "every"],
                        "description": "换节奏时一起给，不是单独给"
                    },
                    "at": { "type": "string", "description": "kind=once：本地时间 `2026-12-15 10:00`" },
                    "time": { "type": "string", "description": "kind=daily / weekly：本地钟点 `09:00`" },
                    "days": {
                        "type": "array",
                        "items": { "type": "string", "enum": ["mon", "tue", "wed", "thu", "fri", "sat", "sun"] },
                        "description": "kind=weekly：哪几天"
                    },
                    "everyMinutes": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "kind=every：每隔多少分钟"
                    },
                    "startAt": { "type": "string", "description": "新的窗口起点（给了就整套换窗口）" },
                    "endAt": {
                        "type": "string",
                        "description": "新的窗口终点。⚠️ 传空串 = 清掉终点（永不结束）"
                    },
                    "enabled": {
                        "type": "boolean",
                        "description": "停用 / 启用。⚠️ 停用它，别删"
                    }
                },
                "required": ["id"]
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_schedule_delete".to_string(),
            description: Some(
                "删一条闹钟（**物理删，不可逆**）。只认建它的人。\n\
                 \n\
                 ⚠️ 别人建的你删不了（返回 notOwner + 真正的主人）—— 那是留给建它的人。\n\
                 ⚠️ 只想让它别响 ⇒ 用 update 的 `enabled: false`，不要删。\n\
                 ⚠️ 删了连「它曾经存在过」都不剩：`lastFiredAt` 一起没了。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "闹钟 id（形如 `s1a2b…`）。先 list 拿" }
                },
                "required": ["id"]
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str) -> ToolDescriptor {
        tools()
            .into_iter()
            .find(|t| t.name == name)
            .unwrap_or_else(|| panic!("没有 `{name}`"))
    }

    /// desc 硬规范：首行 ≤100 字、总 ≤1000 字（`todo_tools` 同一条闸）。
    ///
    /// ⚠️ 这里卡 1000 是因为**闸门只认字数**；规范本身要求 ≤200（见 SKILL.md）。
    /// 所以下面的实测断言用 260（留一点余量给中文标点），超了应该去砍 ——
    /// 砍的顺序：先丢「什么时候用我」，再丢可推出来的说明。
    #[test]
    fn desc_遵守字数硬规范() {
        for t in tools() {
            let d = t.description.as_deref().unwrap_or("");
            assert!(
                !d.is_empty(),
                "{} 没有 description —— agent 不知道怎么用",
                t.name
            );

            let first = d.lines().next().unwrap_or("");
            let first_n = first.chars().count();
            assert!(first_n <= 100, "{} 首行 {first_n} 字，超 100", t.name);

            let total = d.chars().count();
            assert!(total <= 1000, "{} 的 desc {total} 字，超 1000", t.name);
            // ⚠️ 目标值 260，不是 1000 —— 这条是「别退化成文档」的护栏
            assert!(
                total <= 260,
                "{} 的 desc {total} 字，超 260（规范是 200，别写成文档）",
                t.name
            );

            assert!(
                !d.contains("\n## "),
                "{} 的 desc 里有 `##` 小节标题 —— 那是文档不是 desc（参数形状归 input_schema）",
                t.name
            );
        }
    }

    #[test]
    fn required_fields_match_the_spec() {
        let req = |name: &str| -> Vec<String> {
            let t = tool(name);
            t.input_schema.as_ref().unwrap()["required"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        assert!(req("legion_schedule_list").is_empty(), "list 可以空参");
        assert_eq!(
            req("legion_schedule_create"),
            vec!["name", "prompt", "kind"]
        );
        assert_eq!(req("legion_schedule_update"), vec!["id"]);
        assert_eq!(req("legion_schedule_delete"), vec!["id"]);
    }

    /// ⚠️ **`createdBy` 绝不能是参数** —— 出现了就意味着 agent 能填 `"user"` 冒充人类，
    /// 而 `may_write` 那道闸（只有建者能改 / 删）当场失效。
    ///
    /// `agentId` 反而是参数：派给别人是正当用法（#1277 的「总管替用户建一批」）。
    #[test]
    fn identity_fields_are_never_parameters() {
        for t in tools() {
            let props = &t.input_schema.as_ref().unwrap()["properties"];
            assert!(
                props.get("createdBy").is_none(),
                "{} 不能有 createdBy（平台注入）",
                t.name
            );
        }
        // agentId 允许在 create 里（给别人建），但 update 不给 —— 换泳道等于换一条闹钟的归属，
        // 那种操作应该「删了重建」，否则 createdBy 和 agentId 的关系会变得说不清。
        let upd = tool("legion_schedule_update");
        assert!(
            upd.input_schema.as_ref().unwrap()["properties"]
                .get("agentId")
                .is_none(),
            "update 不该能改 agentId —— 换泳道请删了重建"
        );
    }

    /// `kind` 的枚举必须与 Rust 的 `Trigger` 变体**一一对应**。
    ///
    /// ⚠️ 这条会随着变体增加自己红 —— 加第 5 种触发方式时，先改这里。
    #[test]
    fn kind_enum_matches_trigger_variants() {
        let t = tool("legion_schedule_create");
        let kind = &t.input_schema.as_ref().unwrap()["properties"]["kind"]["enum"];
        let vals: Vec<&str> = kind
            .as_array()
            .expect("kind 必须是枚举")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(
            vals,
            vec!["once", "daily", "weekly", "every"],
            "kind 枚举跟 `Trigger` 的变体对不上（变了就两边一起改）"
        );
    }
}
