//! 5 条**写**工具：`add` / `update` / `note` / `claim` / `delete`。
//!
//! 它们的共同点：`changed` **必须**是「真变了的字段」列表
//! （差分住在 `legion_core::domain::todo::diff_items`，这里只负责包信封）。
//!
//! # 一个动作一个入口
//!
//! | 想做的事 | 唯一入口 | 走 `update` 会被拒 |
//! |---|---|---|
//! | 收起（软删） | `legion_todo_delete` | ✅ `todo_refused_use_delete` |
//! | 认领（归属设自己） | `legion_todo_claim` | ✅ `todo_refused_use_claim` |
//!
//! 判据见 `docs/design.md` D17「十七-4」：闸只需要守一处，
//! 而这一处的价值全在**拒绝时把正确的路指出来** —— 光说「不让改」，
//! agent 只会换一种改法绕过去。

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::json;

use legion_core::domain::todo::{
    TodoItemInput, TodoItemPatch, TodoNoteInput, TodoStatus, UpdateOutcome,
};
use legion_core::todo;

use crate::tools::platform_spec;

use super::{
    brief_status, changed_of, fail, opt_bool, opt_str, owner_label, parse_args, parse_status,
    required_id, valid_assignee, write_status, TodoCtx,
};

/// `tags` 参数（数组；不传 = 不改，`[]` = 清空）。
fn opt_strings(args: &serde_json::Value, key: &str) -> Option<Vec<String>> {
    args.get(key).and_then(|v| v.as_array()).map(|a| {
        a.iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect()
    })
}

/// `dueAt` 参数（#1767）—— 归一成存库形态（UTC RFC3339 毫秒串）；认不出来返回 `fail` 信封。
///
/// ⚠️ 口径只在 `legion_core::domain::todo::normalize_due_at` 一处，这里不再写第二份判断。
fn parse_due_at(
    args: &serde_json::Value,
    status: serde_json::Value,
) -> Result<Option<String>, String> {
    match opt_str(args, "dueAt") {
        None => Ok(None),
        Some(v) => match legion_core::domain::todo::normalize_due_at(&v) {
            Ok(n) => Ok(n),
            Err(msg) => Err(fail(
                "todo_bad_due_at",
                format!("`dueAt` 不合法：{msg}"),
                "写 `YYYY-MM-DD`（**本地日历日**，会归一成当天本地 00:00）                 或带偏移的 RFC3339（如 `2026-12-25T10:00:00+08:00`）。                 ⚠️ 别为了表示「某一天」去写 UTC 的 `…T00:00:00Z` / `…T23:59:59Z` ——                  东八区下本地日历日会读成另一天。",
                status,
            )
            .to_string()),
        },
    }
}

// ═════════════════════════════ legion_todo_add ═════════════════════════════

/// 新建一条 —— `createdBy` 由平台注入。
pub struct LegionTodoAddTool {
    ctx: TodoCtx,
}

impl LegionTodoAddTool {
    pub(crate) fn new(ctx: TodoCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionTodoAddTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_todo_add")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let db = &self.ctx.db;
        let status = brief_status(db);

        let content = opt_str(&args, "content").unwrap_or_default();
        if content.trim().is_empty() {
            return Ok(fail(
                "todo_empty_content",
                "标题是空的 —— 建出来会是界面上一条看不见的空白行。",
                "给一句话当标题；细节写进 `note`。",
                status,
            )
            .to_string());
        }

        // 初始状态（#1442）。不传 = pending。⚠️ 只认三个值：cancelled 是软删除，
        //    不能直接建出一个「已消失」的条目（TodoStatus::parse 会认 cancelled，这里必须挡）。
        let initial_status = if let Some(v) = opt_str(&args, "status") {
            match parse_status(&v) {
                Some(s @ (TodoStatus::Pending | TodoStatus::Doing | TodoStatus::Done)) => Some(s),
                _ => {
                    return Ok(fail(
                        "todo_bad_status",
                        format!("`status` 不认识 `{v}`。"),
                        "它只能取 `pending` / `doing` / `done`。\
                         ⚠️ `cancelled`（收起）不在这个枚举里 —— 那条路只能走 \
                         `legion_todo_delete`。",
                        status,
                    )
                    .to_string())
                }
            }
        } else {
            None
        };

        // ⚠️ 列表不存在要**当场说**，不能让条目落在一个没人看得见的 list_id 上
        //    （`query_items` 会把它的 listName 补成 null，界面上归到「任务」视图，
        //    用户以为它丢了）。
        let list_id = opt_str(&args, "listId").filter(|s| !s.is_empty());
        if let Some(lid) = &list_id {
            let exists = todo::list(db, lid)
                .map_err(|e| anyhow::anyhow!("读库失败：{e}"))?
                .is_some();
            if !exists {
                return Ok(fail(
                    "todo_list_not_found",
                    format!("没有 `{lid}` 这个列表。"),
                    "用 `legion_todo_groups` 看现有的列表 id（空列表只有那里看得见）；\
                     或者不传 `listId` —— 条目落在「任务」视图，一样能查到。",
                    status,
                )
                .to_string());
            }
        }

        let assignee = opt_str(&args, "assignee").filter(|s| !s.is_empty());
        if let Some(a) = &assignee {
            if !valid_assignee(a) {
                return Ok(fail(
                    "todo_assignee_format",
                    format!("`assignee` 的值 `{a}` 不合法。"),
                    "只有两种写法：`\"user\"`（派给用户）或 `\"agent:<名字>\"`\
                     （比如 `\"agent:t1\"`）。⚠️ 漏了 `agent:` 前缀的话，\
                     库里会多一个**没有任何 agent 认得的归属**，谁都查不到它。",
                    status,
                )
                .to_string());
            }
        }

        // 截止日（#1767）：裸日期 ⇒ 本地当天 00:00；RFC3339 ⇒ 按时刻归一；认不出 ⇒ 当场拒
        let due_at = match parse_due_at(&args, status.clone()) {
            Ok(v) => v,
            Err(e) => return Ok(e),
        };

        let item = todo::create_item(
            db,
            TodoItemInput {
                list_id,
                content: content.trim().to_string(),
                note: opt_str(&args, "note"),
                tags: opt_strings(&args, "tags"),
                starred: opt_bool(&args, "starred"),
                assignee,
                due_at,
                status: initial_status,
                // ⚠️ 作者是**注入**的：agent 建的就是 agent:xxx
                created_by: Some(self.ctx.actor.clone()),
            },
        )
        .map_err(|e| anyhow::anyhow!("写库失败：{e}"))?;

        // ⭐ 数据已经落库 —— **通知界面一声**（用户可能正开着待办面板，
        //    而 `TodoPanel` 只在 `onMount` 里刷一次，不会自己变）。
        self.ctx.notify_changed();

        // ⭐ 派活通知（阶段四）—— 判据在 core，这里只管发。
        //    ⚠️ 跟 `notify_changed()` 是**两件事**：那个通知界面（本机、当前会话），
        //    这个通知具体的人（别的 agent / 用户本人）。见 `todo_notify` 文件头。
        crate::todo_notify::notify(&self.ctx.db, None, &item, &self.ctx.actor);

        Ok(json!({
            "item": item,
            "status": write_status(db, &self.ctx.actor),
            "changed": changed_of(None, &item),
        })
        .to_string())
    }
}

// ════════════════════════════ legion_todo_update ════════════════════════════

/// 改一条（内容 / 状态 / 归属 / 截止 / 标签 / 星标）。
pub struct LegionTodoUpdateTool {
    ctx: TodoCtx,
}

impl LegionTodoUpdateTool {
    pub(crate) fn new(ctx: TodoCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionTodoUpdateTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_todo_update")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let db = &self.ctx.db;

        let id = match required_id(&args) {
            Ok(v) => v,
            Err(e) => return Ok(e),
        };

        let mut patch = TodoItemPatch::default();
        // ⚠️ `TodoItemPatch` 没 derive `PartialEq`（它里面有 `TodoStatus`，而
        //    `TodoItem` 那个大结构刻意不实现相等）—— 所以「到底给没给字段」
        //    用一个显式标记，不拿 `patch == default()` 比。
        let mut any_field = false;

        if let Some(v) = opt_str(&args, "content") {
            // ⚠️ 标题改成空串 = 界面上一条看不见的空白行。
            //    `add` 那边拒了空标题，这里不拒的话等于从后门放进来一个。
            if v.trim().is_empty() {
                return Ok(fail(
                    "todo_empty_content",
                    "标题不能改成空串 —— 那会是界面上一条看不见的空白行。",
                    "想改标题就给新标题；不想改就别传 `content`。",
                    brief_status(db),
                )
                .to_string());
            }
            patch.content = Some(v);
            any_field = true;
        }
        if let Some(v) = opt_str(&args, "status") {
            match parse_status(&v) {
                Some(s) => {
                    patch.status = Some(s);
                    any_field = true;
                }
                None => {
                    return Ok(fail(
                        "todo_bad_status",
                        format!("`status` 不认识 `{v}`。"),
                        "它只能取 `pending` / `doing` / `done`。\
                         ⚠️ `cancelled`（收起）**不在这个枚举里** —— 那条路只能走 \
                         `legion_todo_delete`。",
                        brief_status(db),
                    )
                    .to_string())
                }
            }
        }
        // ⚠️ 空串 = 清空（schema 里写死的约定）；不传 = 不改。
        if let Some(v) = opt_str(&args, "assignee") {
            patch.assignee = Some(v);
            any_field = true;
        }
        if opt_str(&args, "dueAt").is_some() {
            // 空串 ⇒ 清空（`Some("")` 落库时变 None）；认不出 ⇒ 当场拒（#1767）
            match parse_due_at(&args, brief_status(db)) {
                Ok(n) => patch.due_at = Some(n.unwrap_or_default()),
                Err(e) => return Ok(e),
            }
            any_field = true;
        }
        // 挪列表（#1442）。⚠️ 空串 = 挪回未分组（仓储层把 Some("") 落成 None），
        //    跟 assignee/dueAt 的「空串清空、不传不改」一致。
        if let Some(v) = opt_str(&args, "listId") {
            if !v.is_empty() {
                let exists = todo::list(db, &v)
                    .map_err(|e| anyhow::anyhow!("读库失败：{e}"))?
                    .is_some();
                if !exists {
                    return Ok(fail(
                        "todo_list_not_found",
                        format!("没有 `{v}` 这个列表。"),
                        "用 `legion_todo_groups` 看现有的列表 id（空列表只有那里看得见）。",
                        brief_status(db),
                    )
                    .to_string());
                }
            }
            patch.list_id = Some(v);
            any_field = true;
        }
        if let Some(v) = opt_strings(&args, "tags") {
            patch.tags = Some(v);
            any_field = true;
        }
        if let Some(v) = opt_bool(&args, "starred") {
            patch.starred = Some(v);
            any_field = true;
        }

        // ⚠️ 一个字段都没给 ⇒ 当场说，别写库。
        //    写下去会白翻一次 `updated_at`，agent 还以为改成了什么。
        if !any_field {
            return Ok(fail(
                "todo_no_fields",
                "没给要改的字段 —— 这次调用什么都不会发生。",
                "至少要给一个：`content` / `status` / `assignee` / `dueAt` / `listId` / `tags` / `starred`。\
                 只想看现状用 `legion_todo_list`（读不需要这个工具）。",
                brief_status(db),
            )
            .to_string());
        }

        let before = todo::item(db, &id).map_err(|e| anyhow::anyhow!("读库失败：{e}"))?;

        let out = todo::update_item_as(db, &id, patch, &self.ctx.actor)
            .map_err(|e| anyhow::anyhow!("写库失败：{e}"))?;

        let body = match out {
            UpdateOutcome::Updated(after) => {
                // ⭐ 真的改了（`Updated` 只在库写成功后才出现）⇒ 通知界面。
                self.ctx.notify_changed();
                // ⭐ 派活通知（阶段四）。⚠️ 判据（该不该发 / 发给谁 / 是不是幂等）
                //    全在 core 的 `notice_for`，这里一句都不该再判一遍。
                crate::todo_notify::notify(&self.ctx.db, before.as_ref(), &after, &self.ctx.actor);
                json!({
                    "item": after,
                    "status": write_status(db, &self.ctx.actor),
                    "changed": changed_of(before.as_ref(), &after),
                })
            }
            UpdateOutcome::NotFound => fail(
                "todo_not_found",
                format!("没有 `{id}` 这条待办。"),
                "⚠️ 它可能只是**已取消**而默认查不出来 —— 别急着断定 id 写错；\
                 用 `legion_todo_status` 看总数对不对得上。",
                brief_status(db),
            ),
            // ⭐ 拒绝时**必须把正确的路指出来** —— 光说「不让改」，
            //    agent 只会换一种改法绕过去，那正是这两道闸要防的事。
            UpdateOutcome::Refused { reason } => match reason {
                legion_core::domain::todo::UpdateRefusal::UseDelete => fail(
                    "todo_refused_use_delete",
                    "想「收起」一条待办，不能用 `update` 改状态。".to_string(),
                    "用 `legion_todo_delete`：它把状态置 `cancelled`、数据一行不丢，\
                     而且只能收你自己建的那条。",
                    brief_status(db),
                ),
                legion_core::domain::todo::UpdateRefusal::UseClaim => fail(
                    "todo_refused_use_claim",
                    format!("`assignee` 不能填你自己（`{}`）。", self.ctx.actor),
                    "要认领用 `legion_todo_claim`：归属设成你 + 状态设 `doing`，**两个一起改**。\
                     用 update 分两次调会留下「已归属但仍 pending」的中间态，\
                     用户会以为你接了没在做。",
                    brief_status(db),
                ),
                legion_core::domain::todo::UpdateRefusal::UseReview => fail(
                    "todo_refused_use_review",
                    "`approved` 不能在 agent 的 update 里设。".to_string(),
                    "审批是人的动作：通过/打回都由用户在待办详情里点，\
                     agent 没有这条入口，也不该替人拍板。",
                    brief_status(db),
                ),
            },
        };

        Ok(body.to_string())
    }
}

// ═════════════════════════════ legion_todo_note ═════════════════════════════

/// 给一条待办追加笔记，**只能增**。
pub struct LegionTodoNoteTool {
    ctx: TodoCtx,
}

impl LegionTodoNoteTool {
    pub(crate) fn new(ctx: TodoCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionTodoNoteTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_todo_note")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let db = &self.ctx.db;

        let id = match required_id(&args) {
            Ok(v) => v,
            Err(e) => return Ok(e),
        };

        let body = opt_str(&args, "body").unwrap_or_default();
        // ⚠️⚠️ 空正文**必须当场拒**。业务层（`update_item`）对空正文的处理是
        //    「跳过不写」—— 那是一次**静默的不生效**：agent 调用成功、
        //    返回里笔记条数没变，它很可能以为写进去了。这一层唯一能拦住的地方。
        if body.trim().is_empty() {
            return Ok(fail(
                "todo_empty_note",
                "笔记正文是空的 —— 这次调用什么都没写进去。",
                "写清「查了什么 / 结论是什么 / 卡在哪 / 下一步」。\
                 ⚠️ 别写「开始处理」「已完成」这种零信息量的话。",
                brief_status(db),
            )
            .to_string());
        }

        let before = todo::item(db, &id).map_err(|e| anyhow::anyhow!("读库失败：{e}"))?;
        let was = before.as_ref().map(|x| x.notes.len()).unwrap_or(0);

        let out = todo::update_item_as(
            db,
            &id,
            TodoItemPatch {
                add_note: Some(TodoNoteInput {
                    body,
                    // ⚠️ 作者是注入的
                    author: self.ctx.actor.clone(),
                }),
                ..Default::default()
            },
            &self.ctx.actor,
        )
        .map_err(|e| anyhow::anyhow!("写库失败：{e}"))?;

        let body = match out {
            UpdateOutcome::Updated(after) => {
                let now_len = after.notes.len();
                // ⭐ 笔记真写进去了 ⇒ 通知界面（用户看着那条条目时也会跟着变）
                self.ctx.notify_changed();
                // ⭐ 派活通知（阶段四）。⚠️ 这里的 `changed` 会报 `notes: 1 → 2`
                //    （**条数**，不抄正文）—— 用户拍的「渐进式披露」就是这个意思。
                crate::todo_notify::notify(&self.ctx.db, before.as_ref(), &after, &self.ctx.actor);
                json!({
                    "item": after,
                    "status": {
                        "total": write_status(db, &self.ctx.actor)["total"],
                        "notesAdded": now_len.saturating_sub(was),
                    },
                    "changed": changed_of(before.as_ref(), &after),
                })
            }
            UpdateOutcome::NotFound => fail(
                "todo_not_found",
                format!("没有 `{id}` 这条待办。"),
                "笔记只能追加到**已有**条目上。要记一件新事用 `legion_todo_add`。",
                brief_status(db),
            ),
            UpdateOutcome::Refused { reason } => fail(
                "todo_refused",
                format!("这条笔记没写进去（原因：{reason:?}）。"),
                "这不该发生 —— 追加笔记不是被限制的动作。把这条错误原样告诉用户。",
                brief_status(db),
            ),
        };

        Ok(body.to_string())
    }
}

// ════════════════════════════ legion_todo_claim ════════════════════════════

/// 认领 = **归属设成我 + 状态设 `doing`**，一次改完。
///
/// ## ⚠️ 它直接调 `update_item`，**不走** `update_item_as`
///
/// 看起来像绕闸，其实正好相反：`update` 那条路禁止 `assignee` 填自己，
/// 目的就是**把人赶到这条工具上来**。这里是那个「唯一入口」本身 ——
/// 闸拦的是「从 update 偷偷改」，不是「认领」这个动作。
pub struct LegionTodoClaimTool {
    ctx: TodoCtx,
}

impl LegionTodoClaimTool {
    pub(crate) fn new(ctx: TodoCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionTodoClaimTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_todo_claim")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let db = &self.ctx.db;
        let actor = &self.ctx.actor;

        let id = match required_id(&args) {
            Ok(v) => v,
            Err(e) => return Ok(e),
        };

        let Some(before) = todo::item(db, &id).map_err(|e| anyhow::anyhow!("读库失败：{e}"))?
        else {
            return Ok(fail(
                "todo_not_found",
                format!("没有 `{id}` 这条待办。"),
                "先 `legion_todo_my` 看有没有派给你的，或 `legion_todo_list` 拿正确的 id。",
                brief_status(db),
            )
            .to_string());
        };

        let note = opt_str(&args, "note").filter(|s| !s.trim().is_empty());

        // ⭐ 已经是「我在做」⇒ 幂等：不写库、`changed: []`、不报错。
        //    重复调用必须安全（agent 忘了自己接过手是常事）。
        if before.assignee.as_deref() == Some(actor.as_str())
            && before.status == TodoStatus::Doing
            && note.is_none()
        {
            return Ok(json!({
                "item": before,
                "status": write_status(db, actor),
                "changed": [],
                "message": "已经是你在做 —— 幂等，什么都没改。",
            })
            .to_string());
        }

        let patch = TodoItemPatch {
            assignee: Some(actor.clone()),
            status: Some(TodoStatus::Doing),
            add_note: note.map(|body| TodoNoteInput {
                body,
                author: actor.clone(),
            }),
            ..Default::default()
        };

        let after =
            todo::update_item(db, &id, patch).map_err(|e| anyhow::anyhow!("写库失败：{e}"))?;
        let Some(after) = after else {
            // 前面刚读到，两句之间被别人删了（同进程并发）。
            return Ok(fail(
                "todo_not_found",
                format!("`{id}` 在读取之后不见了。"),
                "可能是别人刚删的。重新 `legion_todo_my` 看一眼。",
                brief_status(db),
            )
            .to_string());
        };

        // ⭐ 认领写成功了 ⇒ 通知界面（用户会看到这条的归属/状态变了）。
        //    ⚠️ 上面那个幂等分支（已经是你在做）**不叫** —— 那一次真的什么都没改。
        self.ctx.notify_changed();
        // ⭐ 派活通知（阶段四）。⚠️ 幂等分支走不到这里（它在上面就 return 了），
        //    所以不会凭空造一封信 —— 那里“没改”这个事实由控制流保证。
        crate::todo_notify::notify(&self.ctx.db, Some(&before), &after, &self.ctx.actor);

        Ok(json!({
            "item": after,
            "status": write_status(db, actor),
            // ⭐ 被别人认领过时，`from` 会写出原来是谁 —— 那就是「我抢了谁的活」的态势。
            "changed": changed_of(Some(&before), &after),
        })
        .to_string())
    }
}

// ════════════════════════════ legion_todo_delete ════════════════════════════

/// 把一条待办收起来（**软删**：状态置 `cancelled`，数据一行不丢）。
///
/// ## 软闸：只能收**自己建的**
///
/// 判据在 `legion_core::domain::todo::may_delete` —— **全仓唯一一处**。
/// 被拒返回 `todo_not_owner` 并带上真正的主人，**不**和 `todo_not_found`
/// 合成一个读数（合成之后 agent 只会说「删除失败」，用户根本不知道
/// 自己记的那条 agent 动不了）。
pub struct LegionTodoDeleteTool {
    ctx: TodoCtx,
}

impl LegionTodoDeleteTool {
    pub(crate) fn new(ctx: TodoCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionTodoDeleteTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_todo_delete")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let db = &self.ctx.db;

        let id = match required_id(&args) {
            Ok(v) => v,
            Err(e) => return Ok(e),
        };

        // 先读一份，只为了 `changed` 里能写出「从哪个状态变成 cancelled」。
        // （`delete_item` 自己会再读一遍 —— 两遍读之间没事务，
        //  但这里抢的不是所有权，`created_by` 定下就不会变。）
        let before = todo::item(db, &id).map_err(|e| anyhow::anyhow!("读库失败：{e}"))?;

        let out = todo::delete_item(db, &id, &self.ctx.actor)
            .map_err(|e| anyhow::anyhow!("写库失败：{e}"))?;

        let body = match out {
            legion_core::domain::todo::DeleteOutcome::Deleted => {
                // ⭐ 状态真的改成 `cancelled` 了 ⇒ 通知界面（那条会从列表里消失）。
                self.ctx.notify_changed();

                // ⭐ 派活通知（阶段四）。
                //
                // ⚠️ `delete_item` 只返回一个枚举，不返回改完的 item ⇒
                //    这里**再读一遍**。`todo::item()` 不过滤 `cancelled`（跟
                //    `query_items` 的默认过滤不一样），所以读得到。
                //    读不到（并发被人硬删）就不发 —— 那时候没有「变化后的事实」可说。
                if let Ok(Some(after)) = todo::item(db, &id) {
                    crate::todo_notify::notify(
                        &self.ctx.db,
                        before.as_ref(),
                        &after,
                        &self.ctx.actor,
                    );
                }

                let from = before
                    .as_ref()
                    .map(|x| x.status.as_str())
                    .unwrap_or("pending");
                json!({
                    "deleted": true,
                    "id": id,
                    "message": format!(
                        "已收起 `{id}`（状态 `{from}` → `cancelled`，数据一条没丢，随时能改回来）。"
                    ),
                    "status": brief_status(db),
                    "changed": [{
                        "field": "status",
                        "from": from,
                        "to": "cancelled",
                    }],
                })
            }
            legion_core::domain::todo::DeleteOutcome::NotFound => {
                let mut v = fail(
                    "todo_not_found",
                    format!("没有 `{id}` 这条待办。"),
                    "⚠️ 它可能只是**已取消**而默认查不出来 —— 别急着断定 id 写错；\
                     用 `legion_todo_status` 看总数对不对得上。",
                    brief_status(db),
                );
                v["deleted"] = json!(false);
                v
            }
            legion_core::domain::todo::DeleteOutcome::NotOwner { created_by } => {
                let who = owner_label(&created_by);
                let mut v = fail(
                    "todo_not_owner",
                    format!("`{id}` 是{who}建的，**你不能收起来**。"),
                    "agent 之间共用一个数据层，但只有「自己建的」能收。\
                     该做的：把这条的现状说一声，让他决定 —— **不要**改写它来「绕过去」。\
                     ⚠️ 这条路也别试：`legion_todo_update` 不接受 `status: cancelled`\
                     （一个动作一个入口，收起只有 `legion_todo_delete` 这一个）。",
                    brief_status(db),
                );
                v["deleted"] = json!(false);
                v["createdBy"] = json!(created_by);
                v
            }
        };

        Ok(body.to_string())
    }
}

// ══════════════════════════════════ 测试 ══════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::todo_tool::TodoNotifier;
    use legion_core::db::Db;
    use legion_core::domain::todo::{TodoStatus, ASSIGNEE_USER};
    use std::sync::Arc;

    fn fresh() -> Arc<Db> {
        let db = Db::open_in_memory().unwrap();
        todo::migrate(&db).unwrap();
        // ⚠️ 传呼中心的表也要在（阶段四）：写工具现在会往上头落一封派活通知。
        //
        // 不迁的话每个写工具的 `todo_notify::notify()` 都会在 `post()` 里失败，
        // 而那是个**被吞掉的错误**（打一行 `eprintln!` 就完）——
        // 于是「测试库少了张表」被静默成「通知发不出去」，而测试依旧全绿。
        legion_mail::schema::migrate(&db).unwrap();
        Arc::new(db)
    }

    fn make(db: &Db, content: &str, created_by: &str) -> String {
        todo::create_item(
            db,
            TodoItemInput {
                content: content.to_string(),
                created_by: Some(created_by.to_string()),
                ..Default::default()
            },
        )
        .unwrap()
        .id
    }

    async fn call(tool: &dyn Tool, args: serde_json::Value) -> serde_json::Value {
        let s = tool.call(&args.to_string()).await.unwrap();
        serde_json::from_str(&s).unwrap()
    }

    fn field<'a>(v: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
        v.as_array()?
            .iter()
            .find(|c| c["field"] == name)
            .map(|c| &c["to"])
    }

    // ────────────────────────────── add ──────────────────────────────

    /// ⭐ `createdBy` 是**注入**的：agent 建的就是 `agent:<自己>`，参数改不了。
    #[tokio::test]
    async fn add_injects_the_author() {
        let db = fresh();
        let tool = LegionTodoAddTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        // 就算 agent 想冒充用户（schema 里没这个参数，但参数是自由 JSON）
        let out = call(
            &tool,
            json!({ "content": "补 SQLite 选型", "createdBy": "user" }),
        )
        .await;

        assert_eq!(out["item"]["createdBy"], "agent:adai");
        assert_eq!(out["item"]["status"], "pending");
        // ⭐ 新建 ⇒ 每一项 from 都是 null
        assert_eq!(
            field(&out["changed"], "content"),
            Some(&json!("补 SQLite 选型"))
        );
        assert_eq!(
            field(&out["changed"], "createdBy"),
            Some(&json!("agent:adai"))
        );
        assert!(
            out["changed"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["from"].is_null()),
            "新建时每一项 from 都必须 null（从无到有）"
        );
    }

    #[tokio::test]
    async fn add_rejects_empty_content() {
        let db = fresh();
        let tool = LegionTodoAddTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({ "content": "   " })).await;
        assert_eq!(out["error"], "todo_empty_content");
        assert_eq!(todo::stats(&db).unwrap().total, 0, "被拒时一条都不该建出来");
    }

    #[tokio::test]
    async fn add_rejects_unknown_list_id() {
        let db = fresh();
        let tool = LegionTodoAddTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({ "content": "x", "listId": "l_no_such" })).await;
        assert_eq!(out["error"], "todo_list_not_found");
        assert!(
            out["hint"].as_str().unwrap().contains("legion_todo_groups"),
            "hint 要指向能查列表的地方"
        );
    }

    // ═══════════════ #1442：add 的 status ═══════════════

    /// 不传 status = pending（默认态不变）。
    #[tokio::test]
    async fn add_status_defaults_to_pending() {
        let db = fresh();
        let tool = LegionTodoAddTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({ "content": "默认态" })).await;
        assert_eq!(out["item"]["status"], "pending");
    }

    /// 带 status 能直接建成 done / doing（煊的场景：记下来就是完成态，不必再 pending 一轮）。
    #[tokio::test]
    async fn add_status_can_create_done_and_doing() {
        let db = fresh();
        let tool = LegionTodoAddTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let done = call(&tool, json!({ "content": "记一笔完成", "status": "done" })).await;
        assert_eq!(done["item"]["status"], "done");
        assert_eq!(field(&done["changed"], "status"), Some(&json!("done")));
        let doing = call(&tool, json!({ "content": "进行中", "status": "doing" })).await;
        assert_eq!(doing["item"]["status"], "doing");
        // 落库真的写进去了，不只是返回值对
        assert_eq!(
            todo::item(&db, doing["item"]["id"].as_str().unwrap())
                .unwrap()
                .unwrap()
                .status,
            TodoStatus::Doing
        );
    }

    /// ⚠️ cancelled 和乱值都拒 —— 不能建出「已软删」的条目。
    #[tokio::test]
    async fn add_status_rejects_cancelled_and_garbage() {
        let db = fresh();
        let tool = LegionTodoAddTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        for bad in ["cancelled", "wat"] {
            let out = call(&tool, json!({ "content": "x", "status": bad })).await;
            assert_eq!(out["error"], "todo_bad_status", "`{bad}` 该被拒");
        }
        assert_eq!(todo::stats(&db).unwrap().total, 0, "被拒时一条都不该建出来");
    }

    // ═══════════════ #1442：update 的 listId ═══════════════

    /// 能挪列表；空串挪回未分组；不存在的列表拒。
    #[tokio::test]
    async fn update_list_id_moves_and_clears() {
        let db = fresh();
        let id = make(&db, "会挪的", "agent:adai");
        let list = todo::create_list(&db, "目标列表", None).unwrap();
        let tool = LegionTodoUpdateTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        // 挪进去
        let moved = call(&tool, json!({ "id": id, "listId": list.id })).await;
        assert_eq!(
            field(&moved["changed"], "listId"),
            Some(&json!(list.id)),
            "changed 报出挪到了新列表"
        );
        assert_eq!(
            todo::item(&db, &id).unwrap().unwrap().list_id.as_deref(),
            Some(list.id.as_str()),
            "库里真的改了"
        );

        // 空串 = 挪回未分组
        let cleared = call(&tool, json!({ "id": id, "listId": "" })).await;
        assert_eq!(
            todo::item(&db, &id).unwrap().unwrap().list_id,
            None,
            "空串挪回未分组"
        );
        assert_eq!(
            field(&cleared["changed"], "listId"),
            Some(&serde_json::Value::Null)
        );

        // 不存在的列表拒
        let bad = call(&tool, json!({ "id": id, "listId": "l_nope" })).await;
        assert_eq!(bad["error"], "todo_list_not_found");
        assert_eq!(
            todo::item(&db, &id).unwrap().unwrap().list_id,
            None,
            "被拒时不该改动"
        );
    }

    /// ⚠️ 归属格式错要拦 —— 否则库里多一个没人认得的 assignee（孤儿数据）。
    #[tokio::test]
    async fn add_rejects_malformed_assignee() {
        let db = fresh();
        let tool = LegionTodoAddTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({ "content": "x", "assignee": "阿呆" })).await;
        assert_eq!(out["error"], "todo_assignee_format");
        assert_eq!(todo::stats(&db).unwrap().total, 0);
    }

    // ───────────────────────────── update ─────────────────────────────

    /// ⭐ `changed` 只报真变了的：改成一个和原来一样的值 ⇒ `changed: []`。
    #[tokio::test]
    async fn update_reports_only_fields_that_really_changed() {
        let db = fresh();
        let id = make(&db, "原标题", "agent:adai");
        let tool = LegionTodoUpdateTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id, "content": "原标题" })).await;
        assert_eq!(
            out["changed"],
            json!([]),
            "值没变就不该列进 changed（列了是噪音）"
        );

        let out2 = call(&tool, json!({ "id": id, "content": "新标题" })).await;
        assert_eq!(field(&out2["changed"], "content"), Some(&json!("新标题")));
        assert_eq!(
            out2["changed"].as_array().unwrap().len(),
            1,
            "只改了 content，就只有一条"
        );
    }

    /// ⭐⭐ 想收起 ⇒ 被拒，而且**指向 delete**。
    ///
    /// ## 为什么不是「不认识 cancelled」
    ///
    /// 解析层认得它（业务层四态都在），拦路的是 `may_update_as` —— 它给出的是
    /// `todo_refused_use_delete` + 「请走 delete」。这比「参数非法」有用得多：
    /// agent 的意图是明确的，只是走错了入口。
    #[tokio::test]
    async fn update_refuses_cancelled_and_points_to_delete() {
        let db = fresh();
        let id = make(&db, "不想做了", "agent:adai");
        let tool = LegionTodoUpdateTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id, "status": "cancelled" })).await;
        assert_eq!(out["error"], "todo_refused_use_delete");
        assert!(
            out["hint"].as_str().unwrap().contains("legion_todo_delete"),
            "要指出正确的路：{}",
            out["hint"]
        );
        // 而且真的没被改
        assert_eq!(
            todo::item(&db, &id).unwrap().unwrap().status,
            TodoStatus::Pending
        );
    }

    /// ⚠️ 真正不认识的字符串才走 `todo_bad_status`（别和「走错入口」合成一个读数）。
    #[tokio::test]
    async fn update_rejects_unknown_status_string() {
        let db = fresh();
        let id = make(&db, "一条", "agent:adai");
        let tool = LegionTodoUpdateTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id, "status": "archived" })).await;
        assert_eq!(out["error"], "todo_bad_status");
        assert!(
            out["hint"].as_str().unwrap().contains("pending"),
            "hint 要把合法值列出来：{}",
            out["hint"]
        );
    }

    /// ⭐⭐ 想自己认领 ⇒ 被拒，而且**指向 claim**。
    #[tokio::test]
    async fn update_refuses_self_assign_and_points_to_claim() {
        let db = fresh();
        let id = make(&db, "t1 的活", "agent:t1");
        let tool = LegionTodoUpdateTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id, "assignee": "agent:adai" })).await;
        assert_eq!(out["error"], "todo_refused_use_claim");
        assert!(
            out["hint"].as_str().unwrap().contains("legion_todo_claim"),
            "要指出正确的路：{}",
            out["hint"]
        );
        // ⭐ 拒绝理由里**不许**教它「分两次调 update」这种绕法
        let msg = out["hint"].as_str().unwrap();
        assert!(!msg.contains("先设 assignee 再"), "拒绝理由在教旁路：{msg}");
        assert!(todo::item(&db, &id).unwrap().unwrap().assignee.is_none());
    }

    /// ⚠️ 派活（派给别人 / 退回给用户）**不拦** —— 别把闸画宽。
    #[tokio::test]
    async fn update_allows_assigning_someone_else() {
        let db = fresh();
        let id = make(&db, "要派的活", "agent:adai");
        let tool = LegionTodoUpdateTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id, "assignee": "agent:t1" })).await;
        assert!(out.get("error").is_none(), "派活不该被拦：{out}");
        assert_eq!(out["item"]["assignee"], "agent:t1");
        assert_eq!(field(&out["changed"], "assignee"), Some(&json!("agent:t1")));
    }

    #[tokio::test]
    async fn update_with_no_fields_changes_nothing() {
        let db = fresh();
        let id = make(&db, "原样", "agent:adai");
        let tool = LegionTodoUpdateTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id })).await;
        assert_eq!(out["error"], "todo_no_fields");
    }

    #[tokio::test]
    async fn update_reports_not_found_with_status() {
        let db = fresh();
        make(&db, "随便一条", "user");
        let tool = LegionTodoUpdateTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": "t_no_such", "content": "x" })).await;
        assert_eq!(out["error"], "todo_not_found");
        // ⚠️ 失败也给态势 —— 它才分得清「id 记错了」和「真被删了」
        assert_eq!(out["status"]["total"], 1);
        assert!(out["status"].get("trash").is_some());
    }

    // ────────────────────────────── note ──────────────────────────────

    #[tokio::test]
    async fn note_appends_and_reports_the_length_change() {
        let db = fresh();
        let id = make(&db, "有笔记的", "agent:adai");
        let tool = LegionTodoNoteTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id, "body": "查了 A，结论 B" })).await;
        assert_eq!(out["status"]["notesAdded"], 1);
        assert_eq!(
            field(&out["changed"], "notes"),
            Some(&json!(1)),
            "报条数，不报全文"
        );
        assert_eq!(
            out["item"]["notes"][0]["author"], "agent:adai",
            "作者是注入的"
        );
        assert_eq!(out["item"]["notes"][0]["body"], "查了 A，结论 B");
    }

    /// ⚠️⚠️ 空正文**当场拒** —— 业务层对它的处理是「跳过不写」，
    /// 那是一次**静默的不生效**（调用成功、笔记没进去）。
    #[tokio::test]
    async fn note_rejects_empty_body_instead_of_silently_skipping() {
        let db = fresh();
        let id = make(&db, "有笔记的", "agent:adai");
        let tool = LegionTodoNoteTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id, "body": "  \n " })).await;
        assert_eq!(out["error"], "todo_empty_note");
        assert_eq!(
            todo::item(&db, &id).unwrap().unwrap().notes.len(),
            0,
            "笔记不该被写进去"
        );
    }

    /// ⚠️ **明账**：往别人的条目上写笔记目前是**允许**的。
    ///
    /// 这条不是在承诺「可以这么做」，而是把已知的口子钉成可查的事实
    /// （`docs/design.md` D17「十七-4.1 还挡不住什么」）。
    /// 哪天要收，先来改这条测试 —— 否则没人知道它变过。
    #[tokio::test]
    async fn note_on_another_agents_item_is_still_allowed() {
        let db = fresh();
        let id = make(&db, "t1 的活", "agent:t1");
        let tool = LegionTodoNoteTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id, "body": "我看了眼，卡在 X" })).await;
        assert_eq!(out["status"]["notesAdded"], 1);
        let it = todo::item(&db, &id).unwrap().unwrap();
        assert_eq!(it.notes[0].author, "agent:adai");
        assert_eq!(it.created_by, "agent:t1", "作者和归属是两件事");
    }

    // ───────────────────────────── claim ─────────────────────────────

    /// ⭐ 认领**一次改两个字段**，`changed` 里两条都在。
    #[tokio::test]
    async fn claim_sets_assignee_and_doing_together() {
        let db = fresh();
        let id = make(&db, "待认领", "user");
        let tool = LegionTodoClaimTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id })).await;
        assert_eq!(out["item"]["assignee"], "agent:adai");
        assert_eq!(out["item"]["status"], "doing");
        assert_eq!(
            field(&out["changed"], "assignee"),
            Some(&json!("agent:adai"))
        );
        assert_eq!(field(&out["changed"], "status"), Some(&json!("doing")));
    }

    /// ⭐ 幂等：已经是我在做 ⇒ `changed: []`，不报错。
    #[tokio::test]
    async fn claim_is_idempotent() {
        let db = fresh();
        let id = make(&db, "我的活", "user");
        let tool = LegionTodoClaimTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        call(&tool, json!({ "id": id })).await;
        let out = call(&tool, json!({ "id": id })).await;
        assert_eq!(out["changed"], json!([]));
        assert!(out["message"].as_str().unwrap().contains("幂等"));
    }

    /// ⭐⭐ 抢别人的活**允许**，但 `changed.from` 必须写出原来是谁。
    ///
    /// 判据（煊）：「gitea issue 也没限制任何用户自己去认领，我们不做多余的限制。
    /// 关键在于态势 —— 他做了这个动作变化了什么，省下自己再查一遍。」
    #[tokio::test]
    async fn claim_can_steal_but_says_who_it_was() {
        let db = fresh();
        let id = make(&db, "t1 正在做", "user");
        todo::update_item(
            &db,
            &id,
            TodoItemPatch {
                assignee: Some("agent:t1".into()),
                status: Some(TodoStatus::Doing),
                ..Default::default()
            },
        )
        .unwrap();

        let tool = LegionTodoClaimTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({ "id": id })).await;

        let changed = out["changed"].as_array().unwrap();
        let assignee = changed.iter().find(|c| c["field"] == "assignee").unwrap();
        assert_eq!(assignee["from"], "agent:t1", "要写出原来是谁 —— 这就是态势");
        assert_eq!(assignee["to"], "agent:adai");
        assert!(
            changed.iter().all(|c| c["field"] != "status"),
            "状态已经是 doing，没变就不列"
        );
    }

    // ───────────────────────────── delete ─────────────────────────────

    /// ⭐ 自己建的收得掉 —— 而且**是软删**（还在库里、状态是 cancelled）。
    #[tokio::test]
    async fn agent_deletes_its_own_and_item_survives_as_cancelled() {
        let db = fresh();
        let id = make(&db, "我自己记的", "agent:adai");
        let tool = LegionTodoDeleteTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id })).await;
        assert_eq!(out["deleted"], true);
        assert_eq!(field(&out["changed"], "status"), Some(&json!("cancelled")));

        // ⭐⚠️ 关键：**数据一行没丢**，只是状态变了。
        //    少了这条断言，`DELETE FROM` 照样能通过上面那条。
        let still = todo::item(&db, &id)
            .unwrap()
            .expect("软删之后条目必须还在库里");
        assert_eq!(
            still.status,
            TodoStatus::Cancelled,
            "软删 = 状态置 cancelled"
        );
        assert_eq!(still.content, "我自己记的", "正文不该被抹掉");
    }

    /// ⭐⭐ 别人建的收不掉，而且**明确说是谁的**。
    #[tokio::test]
    async fn agent_cannot_delete_another_agents_item() {
        let db = fresh();
        let id = make(&db, "t1 记的", "agent:t1");
        let tool = LegionTodoDeleteTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id })).await;
        assert_eq!(out["error"], "todo_not_owner");
        assert_eq!(out["deleted"], false);
        assert_eq!(out["createdBy"], "agent:t1");
        assert!(
            out["message"].as_str().unwrap().contains("t1"),
            "拒绝理由要点名是谁建的，实际：{}",
            out["message"]
        );
        assert_eq!(
            todo::item(&db, &id).unwrap().unwrap().status,
            TodoStatus::Pending,
            "被拒 ≠ 软删，状态不该变"
        );
    }

    /// 用户自己记的东西，agent 也删不掉（`created_by = "user"`）。
    #[tokio::test]
    async fn agent_cannot_delete_a_user_item() {
        let db = fresh();
        let id = make(&db, "用户记的", ASSIGNEE_USER);
        let tool = LegionTodoDeleteTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id })).await;
        assert_eq!(out["error"], "todo_not_owner");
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
        let tool = LegionTodoDeleteTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": "t_no_such_id" })).await;
        assert_eq!(out["error"], "todo_not_found");
        assert!(out.get("createdBy").is_none(), "不存在的东西不该有主人字段");
    }

    /// ⭐⭐ 拒绝理由里**不许**教 agent 走 `update` 抄近路（阶段二埋的钉子，搬家到这儿）。
    ///
    /// 阶段一这里的原话是「真要它消失：`legion_todo_update` 设 `status: cancelled`」——
    /// 它当时是真的，但阶段二把那条路封了，这句话就从「真但危险」变成**假且危险**。
    #[tokio::test]
    async fn refusal_text_does_not_teach_the_bypass() {
        let db = fresh();
        let id = make(&db, "t1 的活", "agent:t1");
        let tool = LegionTodoDeleteTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let out = call(&tool, json!({ "id": id })).await;
        let msg = out["message"].as_str().unwrap();
        let all = format!("{msg}\n{}", out["hint"].as_str().unwrap_or(""));

        // 得区分两种写法：
        //   “真要它消失：update 设 cancelled”      ← 教它绕（旧文案）
        //   “这条路也别试：update 不接受 cancelled” ← 堵路（现文案）
        for bad in ["真要它消失", "可以设", "用 `legion_todo_update` 设"] {
            assert!(
                !all.contains(bad),
                "拒绝理由里在教 agent 走旁路（命中「{bad}」）：\n{all}"
            );
        }
        assert!(
            all.contains("不接受"),
            "应该明说 update 不接受这条路：\n{all}"
        );
    }

    /// 空 id 当场拒，不许猜。
    #[tokio::test]
    async fn empty_id_is_rejected_loudly() {
        let db = fresh();
        let tool = LegionTodoDeleteTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({ "id": "  " })).await;
        assert_eq!(out["error"], "todo_missing_id");
        assert!(
            out["hint"].as_str().unwrap().contains("legion_todo_list"),
            "要告诉它去哪拿 id"
        );
    }

    // ────────────────── 通知界面（2026-12-03 阶段三） ──────────────────

    /// 记录「被通知了几次」的通知口。
    ///
    /// ⚠️ 数**次数**而不是记 bool：`claim` 有两条成功路径（幂等 / 真改），
    /// 用 bool 分不出「多调了一次」和「调对了」。
    #[derive(Default)]
    struct CountingNotifier {
        calls: std::sync::atomic::AtomicUsize,
    }

    impl CountingNotifier {
        fn count(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl TodoNotifier for CountingNotifier {
        fn changed(&self) {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn ctx_with_notifier(db: Arc<Db>) -> (TodoCtx, Arc<CountingNotifier>) {
        let n = Arc::new(CountingNotifier::default());
        (
            TodoCtx::with_identity(db, "agent:adai")
                .with_test_notifier(n.clone() as Arc<dyn TodoNotifier>),
            n,
        )
    }

    /// ⭐⭐ 每条写工具**只在真写成功之后**通知，而且**只通知一次**。
    ///
    /// # 这条守的缺口
    ///
    /// `TodoPanel` 只在 `onMount` 里刷一次，没有 `visibilitychange` / `focus`
    /// 钩子 ⇒ 面板挂上之后就静止了。没有这条事件，用户在面板上**永远看不到**
    /// agent 加的那条 —— 没报错、没加载态，就是少一行。
    #[tokio::test]
    async fn every_write_tool_notifies_exactly_once_on_success() {
        let db = fresh();
        let (ctx, n) = ctx_with_notifier(db.clone());

        // ① add
        let out = call(
            &LegionTodoAddTool::new(ctx.clone()),
            json!({ "content": "写文档" }),
        )
        .await;
        let id = out["item"]["id"].as_str().unwrap().to_string();
        assert_eq!(n.count(), 1, "add 写成功之后该通知一次：{out}");

        // ② update
        call(
            &LegionTodoUpdateTool::new(ctx.clone()),
            json!({ "id": id, "content": "写文档（改）" }),
        )
        .await;
        assert_eq!(n.count(), 2, "update 之后该通知一次");

        // ③ note
        call(
            &LegionTodoNoteTool::new(ctx.clone()),
            json!({ "id": id, "body": "查到一半，卡在版本号" }),
        )
        .await;
        assert_eq!(n.count(), 3, "note 之后该通知一次");

        // ④ claim
        call(&LegionTodoClaimTool::new(ctx.clone()), json!({ "id": id })).await;
        assert_eq!(n.count(), 4, "claim 之后该通知一次");

        // ⑤ delete
        call(&LegionTodoDeleteTool::new(ctx.clone()), json!({ "id": id })).await;
        assert_eq!(n.count(), 5, "delete 之后该通知一次");
    }

    /// ⭐ 失败 / 被拒 / 幂等 —— **一次都不该通知**。
    ///
    /// 通知了就等于让界面白刷一遍；更糟的是「用户以为改动发生了」。
    #[tokio::test]
    async fn failed_refused_and_noop_writes_never_notify() {
        let db = fresh();
        let (ctx, n) = ctx_with_notifier(db.clone());
        let others = make(&db, "别人建的", "agent:t1");

        // ① 删别人的 ⇒ 被软闸拒（NotOwner）
        let out = call(
            &LegionTodoDeleteTool::new(ctx.clone()),
            json!({ "id": others }),
        )
        .await;
        assert_eq!(out["error"], "todo_not_owner", "前提：这条该被拒");
        assert_eq!(n.count(), 0, "被软闸拒掉的不该通知界面");

        // ② update 想收起 ⇒ 被**领域闸**拒（schema 枚举里已经没这个词了，
        //    但那只是菜单 —— 真拦住它的是 `may_update_as`）
        let out = call(
            &LegionTodoUpdateTool::new(ctx.clone()),
            json!({ "id": others, "status": "cancelled" }),
        )
        .await;
        assert_eq!(
            out["error"], "todo_refused_use_delete",
            "前提：这条该被领域闸拒：{out}"
        );
        assert_eq!(n.count(), 0, "被拒的 update 不该通知界面");

        // ③ note 空正文 ⇒ 拒（否则是一次静默的不生效）
        let out = call(
            &LegionTodoNoteTool::new(ctx.clone()),
            json!({ "id": others, "body": "   " }),
        )
        .await;
        assert_eq!(out["error"], "todo_empty_note", "前提：这条该被拒");
        assert_eq!(n.count(), 0, "没写进去就不该通知界面");

        // ④ update 一个不存在的 id ⇒ NotFound
        let out = call(
            &LegionTodoUpdateTool::new(ctx.clone()),
            json!({ "id": "t_nope", "content": "x" }),
        )
        .await;
        assert_eq!(out["error"], "todo_not_found", "前提：这条该是找不到");
        assert_eq!(n.count(), 0, "什么都没改就不该通知界面");
    }

    /// ⚠️ `claim` 的**幂等那条路**（已经是你在做）不能叫 —— 它真的什么都没改。
    ///
    /// 单独一条，是因为上面那批验的是「失败不叫」；
    /// 而这条是**成功返回但没改数据**，最容易被顺手写成「只要没报错就叫」。
    #[tokio::test]
    async fn idempotent_claim_does_not_notify() {
        let db = fresh();
        let (ctx, n) = ctx_with_notifier(db.clone());
        let id = make(&db, "我的活", "agent:adai");

        let first = call(&LegionTodoClaimTool::new(ctx.clone()), json!({ "id": id })).await;
        assert!(
            !first["changed"].as_array().unwrap().is_empty(),
            "第一次认领该改出东西：{first}"
        );
        let after_first = n.count();
        assert_eq!(after_first, 1, "第一次认领该通知一次");

        let again = call(&LegionTodoClaimTool::new(ctx.clone()), json!({ "id": id })).await;
        assert_eq!(again["changed"], json!([]), "第二次该是幂等");
        assert_eq!(n.count(), after_first, "幂等那次什么都没改，不该通知");
    }

    /// 读工具**一次都不通知** —— 它们不改任何东西。
    #[tokio::test]
    async fn read_tools_never_notify() {
        use crate::todo_tool::{
            LegionTodoGroupsTool, LegionTodoListTool, LegionTodoMyTool, LegionTodoStatusTool,
        };

        let db = fresh();
        let (ctx, n) = ctx_with_notifier(db.clone());
        make(&db, "一条", "agent:adai");

        call(&LegionTodoListTool::new(ctx.clone()), json!({})).await;
        call(&LegionTodoMyTool::new(ctx.clone()), json!({})).await;
        call(&LegionTodoStatusTool::new(ctx.clone()), json!({})).await;
        call(&LegionTodoGroupsTool::new(ctx.clone()), json!({})).await;

        assert_eq!(n.count(), 0, "读操作不该通知界面");
    }

    /// ⭐ #1767：`legion_todo_add` 收裸日期 `YYYY-MM-DD` ⇒ 落成**本地当天 00:00** 的 UTC；
    /// 认不出来的写法 ⇒ `todo_bad_due_at`（当场拒，留下 hint 指正确的两种写法）。
    #[tokio::test]
    async fn add_normalizes_due_at_and_rejects_bad_shapes() {
        let db = fresh();
        let ctx = TodoCtx::with_identity(db.clone(), "agent:adai");
        let add = LegionTodoAddTool::new(ctx.clone());

        let ok = call(&add, json!({ "content": "有截止", "dueAt": "2026-12-25" })).await;
        let expect = legion_core::domain::todo::normalize_due_at("2026-12-25")
            .unwrap()
            .unwrap();
        assert_eq!(
            ok["item"]["dueAt"],
            json!(expect),
            "裸日期要归一成当地 00:00 的 UTC"
        );
        assert_eq!(field(&ok["changed"], "dueAt"), Some(&json!(expect)));

        // 带偏移的 RFC3339 按**时刻**归一（同一瞬间，改写成 UTC）
        let ok2 = call(
            &add,
            json!({ "content": "带偏移", "dueAt": "2026-12-25T10:00:00+08:00" }),
        )
        .await;
        assert_eq!(ok2["item"]["dueAt"], json!("2026-12-25T02:00:00.000Z"));

        // 坏值（没偏移的 RFC3339 —— 正是「差一天」的来源）⇒ 拒
        let bad = call(
            &add,
            json!({ "content": "坏的", "dueAt": "2026-12-25T00:00:00" }),
        )
        .await;
        assert_eq!(bad["error"], "todo_bad_due_at");
        assert!(
            bad["hint"].as_str().unwrap().contains("YYYY-MM-DD"),
            "hint 要指出正确写法：{}",
            bad["hint"]
        );
        assert_eq!(
            bad["status"]["total"], 2,
            "被拒的 add 不能落库（前面那两条还在）"
        );
    }

    /// `legion_todo_update` 的 `dueAt` 走同一个口径：空串清空、坏值拒、不传不改。
    #[tokio::test]
    async fn update_due_at_follows_the_same_contract() {
        let db = fresh();
        let id = make(&db, "有截止", "agent:adai");
        let tool = LegionTodoUpdateTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));

        let set = call(&tool, json!({ "id": id, "dueAt": "2026-12-25" })).await;
        let expect = legion_core::domain::todo::normalize_due_at("2026-12-25")
            .unwrap()
            .unwrap();
        assert_eq!(set["item"]["dueAt"], json!(expect));

        let bad = call(&tool, json!({ "id": id, "dueAt": "12-25-2026" })).await;
        assert_eq!(bad["error"], "todo_bad_due_at");
        assert_eq!(
            bad["item"],
            serde_json::Value::Null,
            "被拒的 update 不该报出一个「改完」的条目"
        );

        let cleared = call(&tool, json!({ "id": id, "dueAt": "" })).await;
        assert_eq!(cleared["item"]["dueAt"], serde_json::Value::Null);
        assert_eq!(field(&cleared["changed"], "dueAt"), Some(&json!(null)));
    }
}
