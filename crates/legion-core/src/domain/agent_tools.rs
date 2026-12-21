//! **agent 管理这一组平台工具**（`legion_agent_*`，共 4 个）。
//!
//! ## ⚠️⚠️ 这一组推翻了 D8 的一条判定（2026-12-07，煊派的活）
//!
//! D8 原文（`docs/design.md`「分配 vs 运维」）：
//!
//! > **分配**（创建 agent / 改门牌 / 装新工作台）❌ **人类** ——
//! > 分配压根不是工具，是平台 UI 动作 ⇒ agent 结构上够不到。
//!
//! 这条从 2026-10-16 起一直成立，代码里留了至少四处注释写着
//! 「不要把它注册进 PlatformToolset」。现在**用户明确要 agent 能管伙伴**
//! ⇒ 边界改了。改的是**范围**，不是理由：
//!
//! | 原来 | 现在 |
//! |---|---|
//! | 分配 = 人的动作 | 分配 = **有这组工具的 agent** 的动作 |
//! | 「谁能分配」这个问题不存在 | 它回来了，答案 = 拿到这组工具的人 |
//!
//! ⚠️ 结构性保险还在：**没装执行体的 agent，结构上够不到**
//! （同 D8「隔离不是加出来的，是没有出来的」）。所以「给谁能用」
//! 是装配层的决定（`legion_toolset` 里装不装这组），不是这里。
//!
//! ## 四条边界（写进 desc，也写在实现里）
//!
//! 1. **不能删自己**（执行体拦）—— agent 删自己等于自杀，而且它没法知道删完之后
//!    「自己」还存不存在
//! 2. **不能删总管**（壳里拦，`org.toml` 的 `chief_of_staff`）—— 删了组织就悬空
//! 3. **删除 = 移进回收站**（`FsProfileStore::delete` 早就是移走，不是 `rm -rf`）
//!    —— 人格（`memory.redb`）删了不可重建，所以**必须可找回**
//! 4. **id 与个性底色不可改**（`ProfileStore` 的定案）—— id 是身份、个性是出生纸
//!
//! ## description 硬规范（`platform-tool-dev` §3，闸门 `toolset_desc_rules.rs`）
//!
//! 首行 ≤100 字 · 总 ≤200 字 · 不列参数说明 · 不提前告知异常 · 冷指令。
//! 参数形状一律在 `input_schema` 里 —— **一份真相**。

use crate::domain::agent::ToolDescriptor;

/// 这一组的 4 个工具。
///
/// ⚠️ **顺序有意义**：先看（读）→ 再动手（写），跟 agent 干活的自然顺序一致。
pub fn tools() -> Vec<ToolDescriptor> {
    vec![
        ToolDescriptor {
            icons: vec![],
            name: "legion_agent_list".to_string(),
            description: Some(
                "列出全部 agent 伙伴的档案（id / 昵称 / 模型 / 个性 / 评价 / 入职日）。\n\
                 \n\
                 ⚠️ 感知块里只有 id 和昵称；要改谁之前先用它确认准确 id。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {}
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_agent_create".to_string(),
            description: Some(
                "新建一个 agent 伙伴（建目录 + legion.toml + 平台默认模型）。\n\
                 \n\
                 ⚠️ id 是身份，定下就永远不能改；昵称必填；个性底色创建后锁死。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "description": "目录名 = 身份。ASCII 字母数字 / - / _ / .，不能以 . 开头，不能撞已有的人"
                    },
                    "nickname": {
                        "type": "string",
                        "description": "显示名（工牌和头像都取它）。必填"
                    },
                    "personality": {
                        "type": "object",
                        "description": "个性底色（可省）。创建后不可改",
                        "properties": {
                            "expressiveness": { "type": "string", "enum": ["terse", "verbose"] },
                            "thinking": { "type": "string", "enum": ["rigorous", "divergent"] },
                            "posture": { "type": "string", "enum": ["proactive", "easygoing"] },
                            "temperament": { "type": "string", "enum": ["calm", "warm"] },
                            "tags": { "type": "array", "items": { "type": "string" }, "description": "评价标签（≤5 个，每个 ≤5 字）" }
                        }
                    },
                    "model": { "type": "string", "description": "真模型名（如 deepseek-flash）。不传 = 平台默认" },
                    "provider": { "type": "string", "description": "模型属于哪个 provider。不传 = 平台默认" },
                    "effort": {
                        "type": "string",
                        "enum": ["minimal", "low", "medium", "high", "xhigh"],
                        "description": "思考强度。不传 = 平台默认"
                    }
                },
                "required": ["id", "nickname"]
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_agent_update".to_string(),
            description: Some(
                "改伙伴的昵称 / 评价标签 / 模型 / 思考强度。id 和个性底色不可改。\n\
                 \n\
                 ⚠️ 只传要改的字段，至少传一个。改完立刻生效（路由表会重载）。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "改谁（agent id）" },
                    "nickname": { "type": "string", "description": "新昵称（纯显示层）" },
                    "tags": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "新评价标签（全量替换；空数组 = 清空）。≤5 个，每个 ≤5 字"
                    },
                    "model": { "type": "string", "description": "新真模型名" },
                    "provider": { "type": "string", "description": "新 provider" },
                    "effort": {
                        "type": "string",
                        "enum": ["minimal", "low", "medium", "high", "xhigh"],
                        "description": "新思考强度"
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
            name: "legion_agent_delete".to_string(),
            description: Some(
                "把伙伴移进回收站（盘上数据保留，可人工找回）。\n\
                 \n\
                 ⚠️ 她会立刻从名单消失、传呼投不到；不能删自己或总管。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "要移走谁（agent id）" }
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

    /// 4 条都在，且名字前缀一致 —— 加/删工具时这条会提醒你去对账执行体
    /// （`legion-ides/tests/toolset_coverage.rs` 才是真正的闸门，这里只防手滑）。
    #[test]
    fn four_tools_with_stable_names() {
        let names: Vec<String> = tools().into_iter().map(|t| t.name).collect();
        assert_eq!(
            names,
            vec![
                "legion_agent_list",
                "legion_agent_create",
                "legion_agent_update",
                "legion_agent_delete",
            ]
        );
    }

    /// 必填参数是**结构**，不是散文 —— `required` 里必须有它们。
    #[test]
    fn required_params_are_in_schema() {
        let find = |name: &str| {
            tools()
                .into_iter()
                .find(|t| t.name == name)
                .unwrap_or_else(|| panic!("没有 {name}"))
                .input_schema
                .expect("平台工具也要有 schema")
        };
        let req = |v: &serde_json::Value| -> Vec<String> {
            v.get("required")
                .and_then(|r| r.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        assert_eq!(req(&find("legion_agent_create")), vec!["id", "nickname"]);
        assert_eq!(req(&find("legion_agent_update")), vec!["id"]);
        assert_eq!(req(&find("legion_agent_delete")), vec!["id"]);
        assert!(req(&find("legion_agent_list")).is_empty());
    }
}
