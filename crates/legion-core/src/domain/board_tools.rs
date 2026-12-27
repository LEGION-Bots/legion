//! **部门白板这一组平台工具**（`legion_board_*`，共 5 个）—— P2（#1748）+ P4。
//!
//! | 工具 | 干什么 |
//! |---|---|
//! | [`legion_board_list`] | 看**本部门**的白板：章程 / 公告 / 最近的帖（propose） |
//! | [`legion_board_read`] | 一条帖全文 + 它下面的回复（并把已读水位推上去） |
//! | [`legion_board_post`] | 发 `charter` / `notice` / `propose`（帖） |
//! | [`legion_board_reply`] | 回任意一条顶层帖（正文 @ 到谁就叫醒谁） |
//! | [`legion_board_decide`] | 给一条 `propose`（帖）拍板（accepted 自动建待办；谁都能拍） |
//!
//! ## 跟 todo / schedule 那两组不同的是「没有 section 参数」
//!
//! 「我在哪个部门」由执行体从身份推（`board::section_of_agent`）——
//! 写成参数就等于让 agent 自己选一个部门去读 / 写（V10 的部门隔离当场失效）。
//!
//! ## v5 口径：没有权限硬门
//!
//! agent 也能写 `charter` / `notice`（`author_kind='agent'`、`author_id` 平台填）——
//! 这些**不在这里拦**（煊 2026-12-24）。
//! 写进 `input_schema` 的只有参数形状；「该不该用我」在 description；
//! 「出错了怎么自救」在执行体的 `hint`。
//!
//! ## ⭐ 2026-12-27「propose 贴吧化」
//!
//! `propose` 就是一条**帖**（title + body）；`wish / why / evidence / scope / ask /
//! cost / refs / urgent` 这 8 个入参**全删了**。叫醒只有一条规则：**正文里 `@`**。

use crate::domain::agent::ToolDescriptor;

/// 部门白板这一组的 5 个工具 —— 顺序：先读（list → read）再写（post → reply → decide）。
pub fn tools() -> Vec<ToolDescriptor> {
    vec![
        // ══════════════════════════════════════════════════════════
        // 读
        // ══════════════════════════════════════════════════════════
        ToolDescriptor {
            icons: vec![],
            name: "legion_board_list".to_string(),
            description: Some(
                "看本部门的白板：当前章程、公告、最近的帖（propose）。\n\
                 \n\
                 ⚠️ 只含**本部门** —— 别的部门看不见，也别试。\n\
                 ⚠️ 要某条帖的全文 / 回复用 `legion_board_read`。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 200,
                        "default": 20,
                        "description": "帖最多回几条（最新在上）。被截断时 status.hasMore=true"
                    }
                }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_board_read".to_string(),
            description: Some(
                "读一条白板帖的全文和它下面的回复 —— 同时把你的已读水位推上去。\n\
                 \n\
                 ⚠️ 只读；要回一条帖用 `legion_board_reply`（顶层帖都能回）。\n\
                 ⚠️ 推水位：读一条帖 / 一条回复都把水位推到它的 seq（只升不降）；读章程 / 公告不推。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "required": ["id"],
                "properties": {
                    "id": {
                        "type": "string",
                        "description": "帖子 id（帖 / 章程 / 公告 / 回复都行）—— 来自 legion_board_list 或总结里的提示"
                    }
                }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        // ══════════════════════════════════════════════════════════
        // 写
        // ══════════════════════════════════════════════════════════
        ToolDescriptor {
            icons: vec![],
            name: "legion_board_post".to_string(),
            description: Some(
                "在部门白板发一条帖：`charter`（章程）/ `notice`（公告）/ `propose`（帖 —— 发到帖流里）。\n\
                 \n\
                 ⚠️ 只要 `title` + `body`（三个 kind 都一样，没有别的必填）。\n\
                 ⭐ 叫醒只有一条规则：**正文里 @ 到谁就叫醒谁** —— `@<成员 id>` 叫醒他、`@all` 叫醒本部门全员（除自己）、`@user` 叫醒 user；不 @ 谁也不叫醒。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "required": ["kind", "title", "body"],
                "properties": {
                    "kind": {
                        "type": "string",
                        "enum": ["charter", "notice", "propose"],
                        "description": "charter 章程 / notice 公告 / propose 帖（要回复用 legion_board_reply，不在这里发）"
                    },
                    "title": { "type": "string", "description": "一句话标题" },
                    "body": { "type": "string", "description": "正文（展开）；`@<成员 id>` / `@all` / `@user` 会叫醒人" },
                    "supersedes": {
                        "type": "string",
                        "description": "charter / notice 改版：指向上一版的帖子 id（旧版留库，版本 +1）"
                    },
                    "validUntil": { "type": "string", "description": "notice：有效期到什么时候（RFC3339 或 YYYY-MM-DD）" },
                    "reviewBy": { "type": "string", "description": "notice：什么时候该复看（RFC3339 或 YYYY-MM-DD）" }
                }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_board_reply".to_string(),
            description: Some(
                "回一条帖（**顶层帖都能回**：帖 / 章程 / 公告；回复不能当父帖）。\n\
                 \n\
                 ⚠️ 正文里 `@<成员 id>` ⇒ 叫醒他；`@all` ⇒ 本部门全员（除自己）；`@user` ⇒ 叫醒 user；不 @ 谁也不叫醒。\n\
                 ⚠️ 要发新帖（章程 / 公告 / propose）用 `legion_board_post`，不是这里。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "required": ["id", "body"],
                "properties": {
                    "id": { "type": "string", "description": "回哪条帖（帖子 id）" },
                    "body": { "type": "string", "description": "回复正文；@<成员 id> / @all / @user 会叫醒人" }
                }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
        ToolDescriptor {
            icons: vec![],
            name: "legion_board_decide".to_string(),
            description: Some(
                "给本部门一条 propose（帖）拍板：`accepted`（采纳，自动建一条待办）/ `rejected`（要写理由）/ `withdrawn`。\n\
                 \n\
                 ⚠️ 谁都能拍板（不设权限门）；只有 `open` 的 propose 能拍，拍过的不再改判。\n\
                 ⭐ 拍板会落成一条回复（`[采纳]/[驳回]/[撤回]` + 你写的 outcome / reason）。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "required": ["id", "state"],
                "properties": {
                    "id": { "type": "string", "description": "propose 的帖子 id" },
                    "state": {
                        "type": "string",
                        "enum": ["accepted", "rejected", "withdrawn"],
                        "description": "accepted 采纳 / rejected 拒绝 / withdrawn 撤回"
                    },
                    "outcome": {
                        "type": "string",
                        "description": "accepted：补充说明（自由文本，可选）—— 拼在回复 `[采纳]` 后面"
                    },
                    "reason": { "type": "string", "description": "rejected 必填：为什么拒（拼在回复 `[驳回]` 后面）；withdrawn 可选" }
                }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        },
    ]
}
