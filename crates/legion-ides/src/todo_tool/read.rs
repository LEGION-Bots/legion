//! 4 条**读**工具：`list` / `my` / `status` / `groups`。
//!
//! 它们的共同点：不写库、`changed` 永远是 `[]`、都要带「态势」
//! （`matched` / `libraryTotal` / `hasMore`）—— 否则 agent 筛出 0 条时
//! 分不清「真没事」和「筛错了」（`docs/tool-design.md` §0.5.1.1）。

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::json;

use legion_core::domain::todo::TodoQuery;
use legion_core::todo;

use crate::tools::platform_spec;

use super::{
    arg_limit, brief_status, fail, opt_bool, opt_str, parse_args, read_status, TodoCtx,
    DEFAULT_LIMIT,
};

// ═════════════════════════════ legion_todo_list ═════════════════════════════

/// 原始查询 —— **不做任何「我的」逻辑**（那个是 `legion_todo_my`）。
///
/// ## ⚠️ `limit` 在工具层截，不在 SQL 里
///
/// `query_items` 一次全给（它没有 limit 概念，前端视图也不用它）。
/// 在这里 `take(limit)` 之后，`matched` 仍然是**截断前**的条数 ——
/// 这样 `matched > limit` 才等于 `hasMore`，两个读数才对得上。
pub struct LegionTodoListTool {
    ctx: TodoCtx,
}

impl LegionTodoListTool {
    pub(crate) fn new(ctx: TodoCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionTodoListTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_todo_list")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let db = &self.ctx.db;
        let status = brief_status(db);

        let limit = match arg_limit(&args, &status) {
            Ok(n) => n,
            Err(e) => return Ok(e),
        };

        // ⚠️ **空串的 assignee 当场拒**：schema 里已经写了「未指派用
        //    `assigned: false`」，但 agent 真传 `""` 的话，SQL 会去匹配
        //    `assignee = ''`（库里根本没有这个值）⇒ `matched: 0` 而
        //    `libraryTotal: 200`。它拿到的读数是「我筛出来的什么都没有」，
        //    而真相是「你这个参数没意义」。静默失效，必须拦。
        let assignee = opt_str(&args, "assignee");
        if assignee.as_deref() == Some("") {
            return Ok(fail(
                "todo_bad_assignee",
                "`assignee` 传了空串 —— 那个条件的含义是「归属等于空串」，库里不存在这种条目。",
                "要看**未指派**的条目：用 `assigned: false`，不要传空串。要看某个人：\
                 `\"user\"` 或 `\"agent:<名字>\"`。",
                status,
            )
            .to_string());
        }

        let q = TodoQuery {
            list_id: opt_str(&args, "listId"),
            assignee,
            created_by: opt_str(&args, "createdBy"),
            assigned: opt_bool(&args, "assigned"),
            starred: opt_bool(&args, "starred"),
            has_due: opt_bool(&args, "hasDue"),
            include_done: opt_bool(&args, "includeDone").unwrap_or(false),
        };

        let all = todo::query_items(db, &q).map_err(|e| anyhow::anyhow!("读库失败：{e}"))?;
        let matched = all.len();
        let has_more = matched > limit;
        let items: Vec<_> = all.into_iter().take(limit).collect();

        let library_total = match todo::stats(db) {
            Ok(st) => st.total,
            Err(e) => return Err(anyhow::anyhow!("读库失败：{e}")),
        };

        Ok(json!({
            "items": items,
            "status": read_status(matched, library_total, has_more),
            "changed": [],
        })
        .to_string())
    }
}

// ══════════════════════════════ legion_todo_my ══════════════════════════════

/// 派给我、还没做完的。
///
/// ## ⭐ 「我」是**注入**的，不是参数
///
/// 没有 `assignee` 参数 —— 有的话 agent 就能传 `"user"` 查人类的事。
pub struct LegionTodoMyTool {
    ctx: TodoCtx,
}

impl LegionTodoMyTool {
    pub(crate) fn new(ctx: TodoCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionTodoMyTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_todo_my")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let db = &self.ctx.db;
        let actor = &self.ctx.actor;
        let include_done = opt_bool(&args, "includeDone").unwrap_or(false);

        let q = TodoQuery {
            assignee: Some(actor.clone()),
            include_done,
            ..Default::default()
        };
        let all = todo::query_items(db, &q).map_err(|e| anyhow::anyhow!("读库失败：{e}"))?;
        let matched = all.len();
        let has_more = matched > DEFAULT_LIMIT;
        let items: Vec<_> = all.into_iter().take(DEFAULT_LIMIT).collect();

        let all_stats = todo::stats(db).map_err(|e| anyhow::anyhow!("读库失败：{e}"))?;
        let mine = todo::stats_for(db, actor).map_err(|e| anyhow::anyhow!("读库失败：{e}"))?;
        // ⭐ 「我做完了多少」—— `includeDone: false` 时也看得到，
        //    否则 agent 没法回答「我干完几件了」。
        let done_by_me = mine.by_status.get("done").copied().unwrap_or(0);

        Ok(json!({
            "items": items,
            "status": {
                "matched": matched,
                "doneByMe": done_by_me,
                "libraryTotal": all_stats.total,
                "hasMore": has_more,
            },
            "changed": [],
        })
        .to_string())
    }
}

// ════════════════════════════ legion_todo_status ════════════════════════════

/// 看全貌 —— 只回计数，**不受 limit 约束**。
///
/// ## 它顺手解决了「doing 卡住看不见」
///
/// `list` 有 limit + 固定 `createdAt DESC` 排序 ⇒ 最老的 `doing` 会被截掉，
/// 而「挂了 2 天没人管」恰恰是最该被看见的。这里 `byStatus.doing` 永远看得见。
pub struct LegionTodoStatusTool {
    ctx: TodoCtx,
}

impl LegionTodoStatusTool {
    pub(crate) fn new(ctx: TodoCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionTodoStatusTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_todo_status")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let db = &self.ctx.db;
        let actor = &self.ctx.actor;
        let scope = opt_str(&args, "scope").unwrap_or_else(|| "all".to_string());

        let as_of = legion_core::domain::todo::now();
        let mine = todo::stats_for(db, actor).map_err(|e| anyhow::anyhow!("读库失败：{e}"))?;

        match scope.as_str() {
            // ⭐ 根字段**本身就是**态势（其它工具是「附带告知」，这个的主业就是它）
            "all" => {
                let st = todo::stats(db).map_err(|e| anyhow::anyhow!("读库失败：{e}"))?;
                Ok(json!({
                    "scope": "all",
                    "total": st.total,
                    "byStatus": st.by_status,
                    "byAssignee": st.by_assignee,
                    // ⚠️ 这三项**永远是模块级**，不随 scope 变（列目录的对象没有归属者）
                    "lists": st.lists,
                    "groups": st.groups,
                    "trash": st.trash,
                    "mine": mine.by_status,
                    "status": { "asOf": as_of },
                    "changed": [],
                })
                .to_string())
            }
            // ⚠️ `scope: "mine"` 时**不出现** `total` / `byStatus` ——
            //    让同一批键在不同口径下有两个意思，是最难查的那种漂移。
            //    少给几个键，读的人看 `scope` 就知道这批数是什么口径。
            "mine" => Ok(json!({
                "scope": "mine",
                "mine": mine.by_status,
                "status": { "asOf": as_of },
                "changed": [],
            })
            .to_string()),
            other => Ok(fail(
                "todo_bad_scope",
                format!("`scope` 只能是 `all` 或 `mine`，收到 `{other}`。"),
                "不传就是 `all`（整个模块）。只想看自己名下的传 `mine`。",
                brief_status(db),
            )
            .to_string()),
        }
    }
}

// ═══════════════════════════ legion_todo_groups ═════════════════════════════

/// 看目录结构：有哪些分组、每组下有哪些列表、哪些列表没归组。
///
/// ## ⭐ 它的不可替代性：**空列表**
///
/// 条目的 `listId` 是有的（`TodoItem.list_id` 正常序列化），所以「往某个
/// 已有条目的列表里放东西」从 `list` 就够。真正只有这里能看见的是：
///
/// - **一个条都没有的列表** —— 从条目永远反推不出它
/// - 每个列表的 `openCount`（哪个最满、哪个是空的）
///
/// ⚠️ 旧 description 里写着「`list` 的条目只有 `listName` 没有 id」——
/// 那句话是错的（2026-12-03 实测，`listId` 一直在），已订正。
pub struct LegionTodoGroupsTool {
    ctx: TodoCtx,
}

impl LegionTodoGroupsTool {
    pub(crate) fn new(ctx: TodoCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionTodoGroupsTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_todo_groups")
    }

    async fn call(&self, _arguments: &str) -> Result<String> {
        let db = &self.ctx.db;
        let tree = todo::tree(db).map_err(|e| anyhow::anyhow!("读库失败：{e}"))?;

        let group_count = tree.groups.len();
        let list_count =
            tree.groups.iter().map(|g| g.lists.len()).sum::<usize>() + tree.ungrouped.len();

        Ok(json!({
            "groups": tree.groups,
            // ⚠️ `ungrouped` 不能因为空就省掉 —— 它是「用户新建的列表默认落这儿」
            "ungrouped": tree.ungrouped,
            "status": { "groups": group_count, "lists": list_count },
            "changed": [],
        })
        .to_string())
    }
}

// ══════════════════════════════════ 测试 ══════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::todo_tool::write_status;
    use legion_core::db::Db;
    use legion_core::domain::todo::{TodoItemInput, ASSIGNEE_USER};
    use std::sync::Arc;

    fn fresh() -> Arc<Db> {
        let db = Db::open_in_memory().unwrap();
        todo::migrate(&db).unwrap();
        Arc::new(db)
    }

    fn make(db: &Db, content: &str, created_by: &str, assignee: Option<&str>) -> String {
        todo::create_item(
            db,
            TodoItemInput {
                content: content.to_string(),
                created_by: Some(created_by.to_string()),
                assignee: assignee.map(str::to_string),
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

    fn list_tool(db: Arc<Db>, actor: &str) -> LegionTodoListTool {
        LegionTodoListTool::new(TodoCtx::with_identity(db, actor))
    }

    // ───────────────────────────── list ─────────────────────────────

    /// 空参 = 原始查询：只给**未结束**的（`default` 的 includeDone 是 false）。
    ///
    /// ⚠️ 这条钉的是「空参不等于全抓」—— 界面上「任务」视图的口径就是
    /// pending + doing，`done` 不该混进来。
    #[tokio::test]
    async fn list_defaults_to_unfinished_only() {
        let db = fresh();
        let a = make(&db, "没做", "user", None);
        let b = make(&db, "做完了", "user", None);
        todo::update_item(
            &db,
            &b,
            legion_core::domain::todo::TodoItemPatch {
                status: Some(legion_core::domain::todo::TodoStatus::Done),
                ..Default::default()
            },
        )
        .unwrap();

        let tool = list_tool(db.clone(), "agent:adai");
        let out = call(&tool, json!({})).await;

        assert_eq!(out["status"]["matched"], 1);
        assert_eq!(
            out["status"]["libraryTotal"], 2,
            "库里有 2 条（总数不受筛条件影响）"
        );
        assert_eq!(out["status"]["hasMore"], false);
        assert_eq!(
            out["changed"],
            json!([]),
            "读操作的 changed 必须是空数组，不是省略"
        );
        let ids: Vec<&str> = out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec![a.as_str()]);
    }

    /// ⭐ `limit` 截断时，`matched` 必须是**截断前**的条数、`hasMore` 为 true。
    ///
    /// 这条防的是「拿 items.len() 当 matched」——那样 hasMore 永远是 false，
    /// agent 会以为「就这几条」，而实际被截掉了。
    #[tokio::test]
    async fn list_reports_has_more_before_truncating() {
        let db = fresh();
        for i in 0..5 {
            make(&db, &format!("第 {i} 条"), "user", None);
        }
        let tool = list_tool(db.clone(), "agent:adai");
        let out = call(&tool, json!({ "limit": 2 })).await;

        assert_eq!(out["items"].as_array().unwrap().len(), 2);
        assert_eq!(out["status"]["matched"], 5, "matched 是截断前的数");
        assert_eq!(out["status"]["hasMore"], true);
    }

    /// ⚠️ `limit` 超上限**报错**，不静默截到 200。
    #[tokio::test]
    async fn list_rejects_limit_over_max() {
        let db = fresh();
        let tool = list_tool(db.clone(), "agent:adai");
        let out = call(&tool, json!({ "limit": 201 })).await;
        assert_eq!(out["error"], "todo_limit_exceeded");
        assert_eq!(out["changed"], json!([]));
        assert!(
            out["hint"].as_str().unwrap().contains("legion_todo_status"),
            "hint 要指向能看全貌的那条工具，实际：{}",
            out["hint"]
        );
    }

    /// ⚠️ `assignee: ""` 当场拒 —— 否则 agent 拿到「筛出 0 条」的假读数。
    #[tokio::test]
    async fn list_rejects_empty_assignee_string() {
        let db = fresh();
        make(&db, "没人领的", "user", None);
        let tool = list_tool(db.clone(), "agent:adai");
        let out = call(&tool, json!({ "assignee": "" })).await;
        assert_eq!(out["error"], "todo_bad_assignee");
        assert!(
            out["hint"].as_str().unwrap().contains("assigned"),
            "hint 要说清正确写法，实际：{}",
            out["hint"]
        );
    }

    /// ⭐ `createdBy` 只读筛选（#1531）：查「我建过哪些」，跟 assignee 正交。
    #[tokio::test]
    async fn list_filters_by_created_by() {
        let db = fresh();
        let by_adai = make(&db, "阿呆建的", "agent:adai", Some("agent:xiaoyue"));
        make(&db, "用户建的", "user", None);
        make(&db, "小月建的", "agent:xiaoyue", Some("agent:adai"));
        let tool = list_tool(db.clone(), "agent:adai");

        // 按创建者筛：只出阿呆建的
        let out = call(&tool, json!({ "createdBy": "agent:adai" })).await;
        assert_eq!(out["status"]["matched"], 1);
        let ids: Vec<&str> = out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec![by_adai.as_str()]);

        // 正交：阿呆建的 + 派给小月 ⇒ 命中；阿呆建的 + 派给阿呆 ⇒ 空
        let combo = call(
            &tool,
            json!({ "createdBy": "agent:adai", "assignee": "agent:xiaoyue" }),
        )
        .await;
        assert_eq!(combo["status"]["matched"], 1);
        let miss = call(
            &tool,
            json!({ "createdBy": "agent:adai", "assignee": "agent:adai" }),
        )
        .await;
        assert_eq!(miss["status"]["matched"], 0);
    }

    // ────────────────────────────── my ──────────────────────────────

    /// ⭐ 「我」是注入的：只看派给当前 agent 的，用户的和别人的都不出现。
    #[tokio::test]
    async fn my_only_returns_items_assigned_to_the_caller() {
        let db = fresh();
        let mine = make(&db, "我的活", "user", Some("agent:adai"));
        make(&db, "t1 的活", "user", Some("agent:t1"));
        make(&db, "用户自己的", "user", Some(ASSIGNEE_USER));
        make(&db, "没人认领", "user", None);

        let tool = LegionTodoMyTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({})).await;

        assert_eq!(out["status"]["matched"], 1);
        let ids: Vec<&str> = out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec![mine.as_str()]);
    }

    /// ⭐⭐ `doneByMe` 在 `includeDone: false` 时**也要看得到**。
    ///
    /// 否则 agent 回答不了「我干完几件了」—— 那是「my」这个词的第二半意思。
    #[tokio::test]
    async fn my_reports_done_by_me_even_when_not_listing_done() {
        let db = fresh();
        let done = make(&db, "干完了", "user", Some("agent:adai"));
        todo::update_item(
            &db,
            &done,
            legion_core::domain::todo::TodoItemPatch {
                status: Some(legion_core::domain::todo::TodoStatus::Done),
                ..Default::default()
            },
        )
        .unwrap();
        make(&db, "还在做", "user", Some("agent:adai"));

        let tool = LegionTodoMyTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({})).await;

        assert_eq!(out["status"]["matched"], 1, "默认不含已完成");
        assert_eq!(out["status"]["doneByMe"], 1);

        // includeDone: true ⇒ 两条都在
        let out2 = call(&tool, json!({ "includeDone": true })).await;
        assert_eq!(out2["status"]["matched"], 2);
    }

    // ───────────────────────────── status ─────────────────────────────

    /// ⭐ `scope: "all"`：根字段就是态势，四种状态全部预置 0。
    #[tokio::test]
    async fn status_all_counts_every_status() {
        let db = fresh();
        make(&db, "p1", "user", None);
        let d = make(&db, "d1", "user", Some("agent:adai"));
        todo::update_item(
            &db,
            &d,
            legion_core::domain::todo::TodoItemPatch {
                status: Some(legion_core::domain::todo::TodoStatus::Done),
                ..Default::default()
            },
        )
        .unwrap();

        let tool = LegionTodoStatusTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({})).await;

        assert_eq!(out["scope"], "all");
        assert_eq!(out["total"], 2);
        for s in ["pending", "doing", "done", "cancelled"] {
            assert!(
                out["byStatus"].get(s).is_some(),
                "四种状态必须全部出现（没有的给 0），缺了 `{s}`"
            );
        }
        assert_eq!(out["byStatus"]["pending"], 1);
        assert_eq!(out["byStatus"]["done"], 1);
        assert_eq!(out["mine"]["done"], 1);
        assert!(out["status"]["asOf"].is_string(), "要带快照时刻");
        assert_eq!(out["changed"], json!([]));
    }

    /// ⚠️ `scope: "mine"` 时**不出现** `total` —— 不给同一个键两个口径。
    #[tokio::test]
    async fn status_mine_does_not_share_keys_with_all() {
        let db = fresh();
        make(&db, "我的", "user", Some("agent:adai"));
        make(&db, "别人的", "user", Some("agent:t1"));

        let tool = LegionTodoStatusTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({ "scope": "mine" })).await;

        assert_eq!(out["scope"], "mine");
        assert_eq!(out["mine"]["pending"], 1);
        assert!(
            out.get("total").is_none(),
            "`total` 在 mine 口径下必须**缺席**，不能给一个不同口径的同名键"
        );
    }

    #[tokio::test]
    async fn status_rejects_unknown_scope() {
        let db = fresh();
        let tool = LegionTodoStatusTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({ "scope": "everything" })).await;
        assert_eq!(out["error"], "todo_bad_scope");
    }

    // ───────────────────────────── groups ─────────────────────────────

    /// ⭐⭐ 一个**条都没有的列表**只有这里看得见。
    ///
    /// 这就是 `groups` 不可替代的地方：从条目反推列表 id，
    /// 空列表永远反推不出来（它没有条目）。
    #[tokio::test]
    async fn groups_sees_a_list_that_has_no_items() {
        let db = fresh();
        let g = todo::create_group(&db, "工作").unwrap();
        let empty = todo::create_list(&db, "空列表", Some(&g.id)).unwrap();
        let loose = todo::create_list(&db, "没归组的", None).unwrap();

        let tool = LegionTodoGroupsTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({})).await;

        let names: Vec<&str> = out["groups"][0]["lists"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["空列表"], "有组但要能看到组下那个空列表");

        let ungrouped: Vec<&str> = out["ungrouped"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ungrouped,
            vec![loose.id.as_str()],
            "未分组的列表必须单独一栏"
        );

        assert_eq!(out["status"]["groups"], 1);
        assert_eq!(out["status"]["lists"], 2, "组下 1 个 + 未分组 1 个");
        // ⭐ 空列表的 `openCount` 必须是 0（不是“没有这个字段”）——
        //    靠它才分得清「这个列表是空的」和「我不知道它多满」。
        let first = &out["groups"][0]["lists"][0];
        assert_eq!(first["id"], empty.id.as_str());
        assert_eq!(first["openCount"], 0, "一条都没的列表 openCount 是 0");
    }

    /// ⚠️ `groups` 只能读 —— 传什么参数都不该报错，也不该改东西。
    #[tokio::test]
    async fn groups_ignores_arguments() {
        let db = fresh();
        let tool = LegionTodoGroupsTool::new(TodoCtx::with_identity(db.clone(), "agent:adai"));
        let out = call(&tool, json!({ "action": "create", "name": "我帮你建个组" })).await;
        assert_eq!(out["changed"], json!([]));
        assert_eq!(todo::groups(&db).unwrap().len(), 0, "没有组被建出来");
    }

    /// 写工具的 `status` 里 `mine` 与 `total` 是**两个口径**，别混。
    #[test]
    fn write_status_keeps_module_and_mine_apart() {
        let db = fresh();
        make(&db, "我的", "user", Some("agent:adai"));
        make(&db, "别人的", "user", Some("agent:t1"));
        let v = write_status(&db, "agent:adai");
        assert_eq!(v["total"], 2, "模块总数");
        assert_eq!(v["mine"]["pending"], 1, "我名下的");
    }
}
