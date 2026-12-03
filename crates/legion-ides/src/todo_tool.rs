//! Todo 工具的执行体。
//!
//! # 这个文件现在只有一条工具 —— 故意的
//!
//! 9 条 `legion_todo_*` 的**声明**早在 `PlatformToolset` 里躺着（2026-10-21 写的），
//! 但执行体一条都没有 ⇒ `toolset_coverage.rs` 用 `DEFERRED_PREFIX` 整段豁免着，
//! agent 手里根本没有这些工具（`legion_toolset()` 里 0 条 `set.add`）。
//!
//! 2026-12-03 的阶段**只接 `delete` 一条**，理由是：它是软闸（
//! [`legion_core::domain::todo::may_delete`]）唯一的**可验证入口**。
//! 不接它，那句「agent 只能删自己建的」就还是一句没人调、没人守的话
//! —— 连一条造不出红的判据都算不上。
//!
//! ⚠️ **不是「先接一条试试」**：其余 8 条在第三阶段整体接（届时
//! `DEFERRED_COUNT` 归零、这个前缀整个删掉）。现在留 8 条豁免是**明账**，
//! 不是漏了 —— 那条测试会盯着数字不许变，直到第三阶段主动改成 0。

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};

use legion_core::db::Db;
use legion_core::domain::todo::{assignee_agent, assignee_agent_name, DeleteOutcome};
use legion_core::todo;

use crate::scope::LegionScope;
use crate::tools::platform_spec;

/// `legion_todo_delete` 的执行体 —— 第一次让 agent 真的够到 todo 表。
///
/// # 为什么绑 scope 而不是做成无状态单例
///
/// 它要知道**这条是我建的还是别人建的**。答案是 `created_by` 跟**调用方的身份**比 ——
/// 所以这个工具必须一人一份，带着「我是谁」和「我读写哪个库」。
///
/// ⚠️ 身份只在装配点从 [`LegionScope`] 拿一次，**不从参数里收** ——
/// 收参数就等于让 agent 自己声明自己是谁，软闸当场失效。
pub struct LegionTodoDeleteTool {
    db: Arc<Db>,
    /// 调用方身份，编码跟 `created_by` 同一套：`"user"` / `"agent:<name>"`
    actor: String,
}

impl LegionTodoDeleteTool {
    /// 从装配点拿不到「身份 + 库」时返回 `None` ⇒ **不装这个工具**。
    ///
    /// ⚠️ 不装空壳：装一个「一调就报没身份」的工具，agent 会把它当成
    /// 「工具坏了」去排查（同 `legion_mcp` / 记忆三件套 / `send_msg` 那条判据）。
    pub fn from_scope(scope: &LegionScope) -> Option<Self> {
        let target = scope.audit_target()?;
        let agent_id = scope.agent_id()?;
        Some(Self {
            db: target.db().clone(),
            // ⚠️ **不是**裸 `agent_id`：`created_by` 存的是 `agent:<name>`，
            //    这里也必须是同一个编码，否则比对永远不相等（一条都删不掉）。
            actor: assignee_agent(agent_id),
        })
    }

    /// 测试用：直接给库和身份（不走 scope）。
    pub fn with_identity(db: Arc<Db>, actor: impl Into<String>) -> Self {
        Self {
            db,
            actor: actor.into(),
        }
    }
}

/// 「谁建的」翻成人话 —— agent 要能一字不差地转告用户。
fn owner_label(created_by: &str) -> String {
    match assignee_agent_name(created_by) {
        Some(name) => format!("agent `{name}`"),
        None => "用户自己".to_string(),
    }
}

#[async_trait]
impl Tool for LegionTodoDeleteTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_todo_delete")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args: serde_json::Value = serde_json::from_str(arguments)
            .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))?;

        // ⚠️ `id` 空串必须**当场拒**，不能当成「没传」去猜一条最近的
        //    —— 猜错就是删了别的东西。
        let id = args
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if id.is_empty() {
            anyhow::bail!(
                "缺 `id`：要收起哪一条？\n\
                 先用 `legion_todo_list` / `legion_todo_my` 拿到条目 id（形如 `i3f9a…`）。"
            );
        }

        let out = todo::delete_item(&self.db, id, &self.actor)
            .map_err(|e| anyhow::anyhow!("读库失败：{e}"))?;

        // ⭐ 三态各自说人话。**拒绝和不存在绝不能合成一个读数** ——
        //    合成之后 agent 只会说「删除失败」，用户根本不知道是自己记的
        //    那条 agent 动不了。
        let out = match out {
            DeleteOutcome::Deleted => serde_json::json!({
                "ok": true,
                "kind": "deleted",
                "id": id,
                "message": format!(
                    "已收起 `{id}`（状态置 `cancelled`，数据一条没丢，随时能改回来）。"
                ),
            }),
            DeleteOutcome::NotFound => serde_json::json!({
                "ok": false,
                "kind": "notFound",
                "id": id,
                "message": format!(
                    "没有 `{id}` 这条待办。\n\
                     ⚠️ 但它可能只是**已取消**而默认查不出来 —— 别急着断定 id 写错，\n\
                     用 `legion_todo_status` 看看总数对不对得上。"
                ),
            }),
            DeleteOutcome::NotOwner { created_by } => {
                let who = owner_label(&created_by);
                serde_json::json!({
                    "ok": false,
                    "kind": "notOwner",
                    "id": id,
                    "createdBy": created_by,
                    "message": format!(
                        "`{id}` 是{who}建的，**你不能删**。\n\
                         \n\
                         · 事实：agent 之间共用一个数据层，只有「自己建的」才删得掉。\n\
                         · 该做的：把这条的现状说一声，让他决定 —— **不要**改写它来「绕过去」。\n\
                         · 这条路也别试：`legion_todo_update` 不接受 `status: cancelled`\n\
                           （一个动作一个入口，收起只有 `legion_todo_delete` 这一个）。"
                    ),
                })
            }
        };

        Ok(out.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::todo::{TodoItemInput, ASSIGNEE_USER};

    fn fresh() -> Arc<Db> {
        let db = Db::open_in_memory().unwrap();
        todo::migrate(&db).unwrap();
        Arc::new(db)
    }

    fn make(db: &Db, content: &str, created_by: &str) -> String {
        let it = todo::create_item(
            db,
            TodoItemInput {
                content: content.to_string(),
                created_by: Some(created_by.to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        it.id
    }

    async fn call(tool: &LegionTodoDeleteTool, args: serde_json::Value) -> serde_json::Value {
        let s = tool.call(&args.to_string()).await.unwrap();
        serde_json::from_str(&s).unwrap()
    }

    /// ⭐ 自己建的删得掉 —— 而且**是软删**（还在库里、状态是 cancelled）。
    #[tokio::test]
    async fn agent_deletes_its_own_and_item_survives_as_cancelled() {
        let db = fresh();
        let id = make(&db, "我自己记的", "agent:adai");
        let tool = LegionTodoDeleteTool::with_identity(db.clone(), "agent:adai");

        let out = call(&tool, serde_json::json!({ "id": id })).await;
        assert_eq!(out["kind"], "deleted");
        assert_eq!(out["ok"], true);

        // ⭐⚠️ 关键：**数据一行没丢**，只是状态变了。
        //    这条断言是「改软删」这件事的唯一证据 —— 少了它，
        //    `DELETE FROM` 照样能通过上面那条。
        let still = todo::item(&db, &id)
            .unwrap()
            .expect("软删之后条目必须还在库里");
        assert_eq!(
            still.status,
            legion_core::domain::todo::TodoStatus::Cancelled,
            "软删 = 状态置 cancelled"
        );
        assert_eq!(still.content, "我自己记的", "正文不该被抹掉");
    }

    /// ⭐⭐ 别人建的删不掉，而且**明确说是谁的**。
    #[tokio::test]
    async fn agent_cannot_delete_another_agents_item() {
        let db = fresh();
        let id = make(&db, "t1 记的", "agent:t1");
        let tool = LegionTodoDeleteTool::with_identity(db.clone(), "agent:adai");

        let out = call(&tool, serde_json::json!({ "id": id })).await;
        assert_eq!(out["kind"], "notOwner");
        assert_eq!(out["ok"], false);
        // ⚠️ 这条断言检的是**本文件手写的 JSON key**，**验不到 `DeleteOutcome` 的 serde 属性**
        //    （少了 `rename = "createdBy"` 它照样绿 —— 因为 `"createdBy"` 是这里自己写进去的）。
        //    真钉子住在 `legion-core` 的 `delete_outcome_serializes_with_kind_tag`。
        assert_eq!(out["createdBy"], "agent:t1");
        // 人话里必须点名真正的主人，否则 agent 只能转述「删失败」
        assert!(
            out["message"].as_str().unwrap().contains("t1"),
            "拒绝理由要点名是谁建的，实际：{}",
            out["message"]
        );

        // 而且真的没被动过
        let still = todo::item(&db, &id)
            .unwrap()
            .expect("被拒的条目必须原封不动");
        assert_eq!(
            still.status,
            legion_core::domain::todo::TodoStatus::Pending,
            "被拒 ≠ 软删，状态不该变"
        );
    }

    /// ⭐ 用户自己记的东西，agent 也删不掉（`created_by = "user"`）。
    ///
    /// 这条容易被当成「太严了」，但判据是同一条：
    /// **不是你的就不是你的**。人是全权的，agent 不是。
    #[tokio::test]
    async fn agent_cannot_delete_a_user_item() {
        let db = fresh();
        let id = make(&db, "用户记的", ASSIGNEE_USER);
        let tool = LegionTodoDeleteTool::with_identity(db.clone(), "agent:adai");

        let out = call(&tool, serde_json::json!({ "id": id })).await;
        assert_eq!(out["kind"], "notOwner");
        assert_eq!(out["createdBy"], "user");
        assert!(
            out["message"].as_str().unwrap().contains("用户"),
            "对用户建的条目，拒绝理由要说得出来是用户的"
        );
    }

    /// 「没有这条」和「不是你的」必须是**两个不同的读数**。
    #[tokio::test]
    async fn not_found_is_not_the_same_as_not_owner() {
        let db = fresh();
        let tool = LegionTodoDeleteTool::with_identity(db.clone(), "agent:adai");

        let out = call(&tool, serde_json::json!({ "id": "i_no_such_id" })).await;
        assert_eq!(out["kind"], "notFound");
        assert_eq!(out["ok"], false);
        // ⚠️ 这条断言是这次改动的全部意义：合成一个 `false` 的话，
        //    `notOwner` 和 `notFound` 在 agent 嘴里会变成同一句话。
        assert!(out.get("createdBy").is_none(), "不存在的东西不该有主人字段");
    }

    /// ⭐⭐ 拒绝理由里**不许**教 agent 走 `update` 抄近路（2026-12-03 阶段二）。
    ///
    /// ## 这条钉的是一句我自己写错的提示
    ///
    /// 第一阶段这里的原话是：「真要它消失：`legion_todo_update` 设
    /// `status: \"cancelled\"` 是改状态，不是删」。它当时是真的 ——
    /// 但它等于**亲手告诉 agent 一条旁路**，而且阶段二把那条旁路封了之后，
    /// 这句话就从「真但危险」变成了**假且危险**。
    ///
    /// 没有任何测试会拦住这种漂移（它是一句给人读的话），
    /// 所以只好把它钉成断言：被拒的提示只能说「别绕」，不能说「从这儿绕」。
    #[tokio::test]
    async fn refusal_text_does_not_teach_the_bypass() {
        let db = fresh();
        let id = make(&db, "t1 的活", "agent:t1");
        let tool = LegionTodoDeleteTool::with_identity(db.clone(), "agent:adai");

        let out = call(&tool, serde_json::json!({ "id": id })).await;
        let msg = out["message"].as_str().unwrap();

        // ⚠️ 得区分两种写法：
        //   “真要它消失：update 设 cancelled”   ← 教它绕（旧文案）
        //   “这条路也别试：update 不接受 cancelled” ← 堵路（现文案）
        // 所以不能只查 `contains("cancelled")`，要查「真要/可以/用」这类引导词。
        for bad in ["真要它消失", "可以设", "用 `legion_todo_update` 设"] {
            assert!(
                !msg.contains(bad),
                "拒绝理由里在教 agent 走旁路（命中「{bad}」）：\n{msg}"
            );
        }
        assert!(
            msg.contains("不接受"),
            "应该明说 update 不接受这条路：\n{msg}"
        );
    }
    /// 空 id 当场拒，不许猜。
    #[tokio::test]
    async fn empty_id_is_rejected_loudly() {
        let db = fresh();
        let tool = LegionTodoDeleteTool::with_identity(db.clone(), "agent:adai");
        let e = tool
            .call(&serde_json::json!({ "id": "  " }).to_string())
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("缺 `id`"), "报错要说清缺什么，实际：{e}");
    }
}
