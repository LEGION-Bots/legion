//! 闹钟工具的执行体 —— 4 条全接（2026-12-08）。
//!
//! 声明在 `legion_core::domain::schedule_tools`（4 条），这里给它们执行体。
//! `tests/toolset_coverage.rs` 现在**没有豁免机制** —— 声明了不实现会立刻红。
//!
//! # 三条贯穿全部 4 条工具的规矩
//!
//! ## ① 身份从装配点拿，不是参数
//!
//! `created_by` 由 [`ScheduleCtx::from_scope`] 在构造时读一次，此后不可变。
//! 做成参数就等于让 agent 自己声明自己是谁 ⇒ `may_write`（只有建者能改 / 删）当场失效。
//!
//! ⚠️ 但 `agentId`（挂在谁的泳道）**是**参数：派给别人是正当用法
//! （#1277：用户会让总管替他给一批 agent 挂闹钟）。两者是**两层**：
//! `createdBy = "agent:chief"` + `agentId = "t1"` 是合法的。
//!
//! ## ② 返回值是统一信封（`docs/tool-design.md` §0.5.4）
//!
//! ```jsonc
//! { "items": [...], "status": {...}, "changed": [...] }
//! ```
//!
//! ## ③ 失败返回**同形状的信封**，不是 `Err`
//!
//! `{ "error", "message", "hint", "status", "changed": [] }`
//! 只有内部错误（参数不是 JSON、库挂了）才 `Err`。
//!
//! # ⚠️ 口的形状：时间给人写，不给机器写
//!
//! 参数里是 `2026-12-15 10:00` / `09:00`，**不是 epoch 秒**。
//! 判据：agent 没有钟，让它算 epoch 是必错的。解析走
//! `legion_core::domain::schedule::parse_local_datetime`（界面那条口用的是同一个）。

mod read;
mod write;

pub use read::LegionScheduleListTool;
pub use write::{LegionScheduleCreateTool, LegionScheduleDeleteTool, LegionScheduleUpdateTool};

use std::sync::Arc;

use serde_json::{json, Value};

use legion_core::db::Db;
use legion_core::domain::todo::assignee_agent;
use legion_core::schedule;

use crate::scope::LegionScope;

/// 4 个工具共用的「我是谁 + 我读写哪个库」。
///
/// ⚠️ **身份只在装配点读一次**，此后不可变 —— 执行过程中没有第二处能改它。
#[derive(Clone)]
pub(crate) struct ScheduleCtx {
    pub(crate) db: Arc<Db>,
    /// 调用方身份，编码跟 `created_by` 同一套：`"user"` / `"agent:<name>"`
    pub(crate) actor: String,
    /// 我自己的 agent id（`"t2"`）—— `agentId` 参数缺省时用它。
    ///
    /// ⚠️ 跟 `actor` 是两个东西：`actor` 带 `agent:` 前缀（给 `created_by` 比对用），
    /// 这个不带（`agent_id` 列存的裸 id）。混用会让「给自己建」变成一条挂在不存在的
    /// agent 上的闹钟 —— 界面上的泳道是空的，而工具不报错。
    pub(crate) agent_id: String,
    /// 写成功之后通知界面一声。`None` = 这个环境没有界面（测试 / 探针 / 命令行）。
    pub(crate) notifier: Option<Arc<dyn ScheduleNotifier>>,
}

/// **「闹钟的数据变了」这件事怎么告诉界面**。
///
/// ## 为什么必须有（跟 `TodoNotifier` 同一个缺口）
///
/// agent 走这 4 个执行体建 / 改 / 删，而 `SchedulePanel` 只在 `onMount` 里刷一次。
/// 没有这条通知 ⇒ **用户正开着闹钟面板时让 agent 建一个，面板纹丝不动** ——
/// 不报错、库也真写了、界面看起来完全正常，就是少一行。
///
/// ⚠️ 「agent 说它建了、用户却看不到」比没做还糟。
///
/// ## 为什么是 trait 而不是直接拿 `AppHandle`
///
/// 工具在 `legion-ides` 里跑，`AppHandle` 是 tauri 的类型（铁律：core / ides 不碰 tauri）
/// ⇒ 收窄成一个 trait，由 shell 侧的装配点注入。
pub trait ScheduleNotifier: Send + Sync {
    /// 数据变了。**fire-and-forget** —— 通知失败不该让业务失败
    /// （数据已经在库里了，agent 也做不了什么）。
    fn changed(&self);
}

impl ScheduleCtx {
    /// 从 scope 造。没「身份 + 库」⇒ `None`（那就一条工具都不装）。
    ///
    /// 判据跟 `todo_tool` / `agent_tool` 完全一样：装一个一调就报「我没身份」的空壳，
    /// agent 会当成工具坏了去排查，而不是当成「我这里没这个能力」。
    pub(crate) fn from_scope(scope: &LegionScope) -> Option<Self> {
        let target = scope.audit_target()?;
        let agent_id = scope.agent_id()?;
        Some(Self {
            db: target.db().clone(),
            // ⚠️ **不是**裸 `agent_id`：`created_by` 存的是 `agent:<name>`，
            //    这里也必须是同一个编码，否则比对永远不相等（一条都改不掉）。
            actor: assignee_agent(agent_id),
            agent_id: agent_id.to_string(),
            notifier: None,
        })
    }

    pub(crate) fn with_notifier(mut self, notifier: Option<Arc<dyn ScheduleNotifier>>) -> Self {
        self.notifier = notifier;
        self
    }

    /// 写成功之后叫一声。**只该在数据真落库之后调**。
    pub(crate) fn notify_changed(&self) {
        if let Some(n) = &self.notifier {
            n.changed();
        }
    }

    /// 测试用：直接给库和身份（不走 scope）。
    #[cfg(test)]
    pub(crate) fn with_identity(db: Arc<Db>, agent_id: &str) -> Self {
        Self {
            db,
            actor: assignee_agent(agent_id),
            agent_id: agent_id.to_string(),
            notifier: None,
        }
    }

    /// 失败时也能给的最小态势 —— 让 agent 分得清「我 id 记错了」和「真被删了」。
    pub(crate) fn brief_status(&self) -> Value {
        match schedule::list(&self.db, None) {
            Ok(l) => json!({
                "total": l.alarms.len(),
                "enabled": l.alarms.iter().filter(|a| a.enabled).count(),
                "skipped": l.skipped.len(),
            }),
            // ⚠️ 读库失败**不**升级成整个调用失败 —— 它是「顺便告知」，主角已经定了。
            //    给 null 比给 0 诚实。
            Err(_) => json!({ "total": null, "enabled": null, "skipped": null }),
        }
    }
}

// ───────────────────────── 参数与信封 ─────────────────────────

/// 解析参数。**不是合法 JSON ⇒ `Err`**（调用方的编程错误，不是它能自救的）。
pub(crate) fn parse_args(arguments: &str) -> anyhow::Result<Value> {
    serde_json::from_str(arguments)
        .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))
}

/// 取一个可选字符串。
///
/// * 键不存在 / `null` / 不是字符串 ⇒ `None`（= **别动这个字段**）
/// * `""` ⇒ `Some("")` —— ⚠️ 空串和「没传」是两件事（空串在 `endAt` 上表示「清掉终点」）
pub(crate) fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(|v| v.as_str()).map(str::to_string)
}

pub(crate) fn opt_bool(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(|v| v.as_bool())
}

/// 失败信封（带 `status`）。
pub(crate) fn fail(error: &str, message: impl Into<String>, hint: &str, status: Value) -> Value {
    json!({
        "error": error,
        "message": message.into(),
        "hint": hint,
        "status": status,
        "changed": [],
    })
}

/// 失败信封（还没查到库的时候用，没有 `status`）。
pub(crate) fn envelope_err(error: &str, message: impl Into<String>, hint: &str) -> Value {
    json!({
        "error": error,
        "message": message.into(),
        "hint": hint,
        "changed": [],
    })
}

/// 取必填的 id。空串**当场拒**，不猜「最近那条」（猜错就是动了别的东西）。
///
/// 返回的 `Err` 是**现成的信封**（`Value`）—— 调用方直接 `emit` 它，
/// 不用再包一层（包一层就是「错误里套错误」，agent 读到的 message 是 JSON）。
pub(crate) fn required_id(args: &Value) -> Result<String, Value> {
    let id = opt_str(args, "id").unwrap_or_default();
    let id = id.trim().to_string();
    if id.is_empty() {
        return Err(envelope_err(
            "schedule_missing_id",
            "缺 `id`：要动哪一条？",
            "先用 `legion_schedule_list` 拿到闹钟 id（形如 `s1a2b…`）。\
             本工具不会替你猜最近那条。",
        ));
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ides_core::tool::Tool;
    use legion_core::domain::schedule::now_secs;

    fn fresh() -> Arc<Db> {
        let db = Db::open_in_memory().unwrap();
        schedule::migrate(&db).unwrap();
        Arc::new(db)
    }

    async fn call(tool: &dyn Tool, args: serde_json::Value) -> Value {
        let s = tool.call(&args.to_string()).await.unwrap();
        serde_json::from_str(&s).unwrap_or_else(|e| panic!("返回的不是 JSON：{e}\n原文：{s}"))
    }

    fn actor(agent: &str) -> ScheduleCtx {
        ScheduleCtx::with_identity(fresh(), agent)
    }

    /// 建一条每天 09:00 的，然后 list 里能看到 —— 连 `nextAt` 都算出来了。
    ///
    /// ⚠️ 这条打的是「工具声明了但执行体是空的」那个病：
    /// 光编译过 + coverage 对得上账，**不代表真能建**。
    #[tokio::test]
    async fn create_then_list_shows_it_with_next_at() {
        let ctx = actor("t2");
        let db = Arc::clone(&ctx.db);

        let created = call(
            &LegionScheduleCreateTool::new(ctx.clone()),
            json!({"name": "晨间巡检", "prompt": "看一眼评论区", "kind": "daily", "time": "09:00"}),
        )
        .await;
        assert_eq!(created["changed"][0]["field"], "created");
        let id = created["items"][0]["id"].as_str().unwrap().to_string();
        assert!(id.starts_with('s'), "id 前缀该是 s：{id}");

        let listed = call(&LegionScheduleListTool::new(ctx), json!({})).await;
        assert_eq!(listed["status"]["matched"], 1);
        let it = &listed["items"][0];
        assert_eq!(it["id"], json!(id));
        assert_eq!(it["agentId"], "t2");
        assert_eq!(it["createdBy"], "agent:t2", "建者由平台注入，不是参数");
        assert_eq!(it["state"], "active");
        assert!(
            it["nextAt"].is_i64(),
            "每天 9 点的闹钟一年内必有下次，算不出来就是 occurrences 坏了：{}",
            it["nextAt"]
        );

        // 真落库了（不是只回了个信封）
        let n = db
            .with(|c| {
                Ok(c.query_row("SELECT COUNT(*) FROM schedule_alarm", [], |r| {
                    r.get::<_, i64>(0)
                })?)
            })
            .unwrap();
        assert_eq!(n, 1);
    }

    /// 给别人挂：`agentId` 是对方，`createdBy` 是自己 —— **两层不能混**。
    #[tokio::test]
    async fn create_for_someone_else_keeps_two_identity_layers() {
        let ctx = actor("t2");
        let created = call(
            &LegionScheduleCreateTool::new(ctx.clone()),
            json!({
                "name": "三点提醒", "prompt": "起来走走",
                "kind": "daily", "time": "03:00", "agentId": "t1"
            }),
        )
        .await;
        assert_eq!(created["items"][0]["agentId"], "t1");
        assert_eq!(created["items"][0]["createdBy"], "agent:t2");

        // 按泳道筛：t1 那条在；t2 自己的泳道是空的，但库里有 1 条
        let only_t1 = call(&LegionScheduleListTool::new(ctx), json!({"agentId": "t1"})).await;
        assert_eq!(only_t1["status"]["matched"], 1);
        assert_eq!(only_t1["status"]["libraryTotal"], 1);
    }

    /// ⚠️ **别人建的你改 / 删不了**，而且要说清是谁建的。
    ///
    /// 判据：`NotOwner` 和 `NotFound` 合并成一个 `null` 就是静默失效 ——
    /// agent 会以为 id 写错了，换个 id 再试。
    #[tokio::test]
    async fn cannot_touch_what_someone_else_created() {
        let owner = actor("t2");
        let db = Arc::clone(&owner.db);
        let intruder = ScheduleCtx::with_identity(Arc::clone(&owner.db), "t1");

        let created = call(
            &LegionScheduleCreateTool::new(owner),
            json!({"name": "我的", "prompt": "x", "kind": "daily", "time": "09:00"}),
        )
        .await;
        let id = created["items"][0]["id"].as_str().unwrap().to_string();

        let upd = call(
            &LegionScheduleUpdateTool::new(intruder.clone()),
            json!({"id": id, "enabled": false}),
        )
        .await;
        assert_eq!(upd["error"], "schedule_not_owner");
        assert!(
            upd["message"].as_str().unwrap().contains("agent:t2"),
            "要说出真正的主人：{}",
            upd["message"]
        );

        let del = call(&LegionScheduleDeleteTool::new(intruder), json!({"id": id})).await;
        assert_eq!(del["error"], "schedule_not_owner");

        // ⭐ 真查库：**那条还在，而且还是启用着的**。
        //    只断言返回的 error 不够 —— 闸装在 core 里，这里验的是「闸真的生效了」。
        let (n, enabled) = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*), MAX(enabled) FROM schedule_alarm",
                    [],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!(n, 1, "别人的删除不该真删掉");
        assert_eq!(enabled, Some(1), "别人的停用不该真改");
    }

    /// 时间写错 ⇒ **信封**（agent 能自救），不是 `Err`（它会以为工具坏了）。
    #[tokio::test]
    async fn bad_time_returns_envelope_not_error() {
        let ctx = actor("t2");
        let r = call(
            &LegionScheduleCreateTool::new(ctx.clone()),
            json!({"name": "x", "prompt": "y", "kind": "once", "at": "明天早上"}),
        )
        .await;
        assert_eq!(r["error"], "schedule_bad_trigger");
        assert!(
            r["hint"].as_str().unwrap().contains("time"),
            "hint 要指路到正确的写法：{}",
            r["hint"]
        );

        // 库里一条都没有 —— 失败不能留下半截数据
        let listed = call(&LegionScheduleListTool::new(ctx), json!({})).await;
        assert_eq!(listed["status"]["matched"], 0);
    }

    /// 改节奏必须**整套给** —— 只给 kind 不给 time 要报错，而不是留一条「每天 00:00」。
    #[tokio::test]
    async fn update_trigger_needs_the_whole_set() {
        let ctx = actor("t2");
        let created = call(
            &LegionScheduleCreateTool::new(ctx.clone()),
            json!({"name": "x", "prompt": "y", "kind": "daily", "time": "09:00"}),
        )
        .await;
        let id = created["items"][0]["id"].as_str().unwrap().to_string();

        let r = call(
            &LegionScheduleUpdateTool::new(ctx.clone()),
            json!({"id": id, "kind": "weekly"}),
        )
        .await;
        assert_eq!(r["error"], "schedule_bad_trigger");
        assert!(r["message"].as_str().unwrap().contains("days"));

        // 原来的 09:00 还在（没被改成半截）
        let listed = call(&LegionScheduleListTool::new(ctx), json!({})).await;
        assert_eq!(listed["items"][0]["describe"], "每天 09:00");
    }

    /// 幂等写：同值再改一遍 ⇒ `changed: []`（不是「又变了一次」）。
    #[tokio::test]
    async fn idempotent_update_reports_no_change() {
        let ctx = actor("t2");
        let created = call(
            &LegionScheduleCreateTool::new(ctx.clone()),
            json!({"name": "巡检", "prompt": "y", "kind": "daily", "time": "09:00"}),
        )
        .await;
        let id = created["items"][0]["id"].as_str().unwrap().to_string();

        let r = call(
            &LegionScheduleUpdateTool::new(ctx.clone()),
            json!({"id": id, "name": "巡检"}),
        )
        .await;
        assert_eq!(r["changed"], json!([]), "没真变就不该报 changed");

        // 真变了才报
        let r = call(
            &LegionScheduleUpdateTool::new(ctx),
            json!({"id": id, "enabled": false}),
        )
        .await;
        assert_eq!(r["changed"][0]["field"], "enabled");
        assert_eq!(r["changed"][0]["to"], false);
    }

    /// 缺 `id` / 找不到 id 都是**信封**，且 `hint` 指向 list。
    #[tokio::test]
    async fn missing_or_unknown_id_points_at_list() {
        let ctx = actor("t2");

        let r = call(&LegionScheduleDeleteTool::new(ctx.clone()), json!({})).await;
        assert_eq!(r["error"], "schedule_missing_id");
        assert!(r["hint"].as_str().unwrap().contains("legion_schedule_list"));

        let r = call(
            &LegionScheduleDeleteTool::new(ctx),
            json!({"id": "s不存在"}),
        )
        .await;
        assert_eq!(r["error"], "schedule_not_found");
    }

    /// list 筛窄了要说清 —— `matched: 0` 而 `libraryTotal > 0` 不是「你没有闹钟」。
    #[tokio::test]
    async fn list_reports_when_the_filter_narrowed_it() {
        let ctx = actor("t2");
        call(
            &LegionScheduleCreateTool::new(ctx.clone()),
            json!({"name": "自己的", "prompt": "y", "kind": "daily", "time": "09:00"}),
        )
        .await;

        let r = call(&LegionScheduleListTool::new(ctx), json!({"agentId": "t4"})).await;
        assert_eq!(r["status"]["matched"], 0);
        assert_eq!(
            r["status"]["libraryTotal"], 1,
            "筛之前有 1 条 ⇒ agent 才知道是筛窄了，不是真的没有"
        );
    }

    /// `every` 的 anchor 缺省 = 窗口起点（给了 `startAt` 就用它），不是「现在」。
    ///
    /// 判据（煊 2026-12-08）：「每 6 小时，从明天开始」应当是明天 00:00 起算，
    /// 否则第一个点会落在今天某个奇怪的钟点上。
    #[tokio::test]
    async fn every_anchor_defaults_to_window_start() {
        let ctx = actor("t2");
        let start = "2027-01-01 00:00";
        let created = call(
            &LegionScheduleCreateTool::new(ctx),
            json!({
                "name": "每 6 小时", "prompt": "y",
                "kind": "every", "everyMinutes": 360, "startAt": start
            }),
        )
        .await;
        let anchor = created["items"][0]["trigger"]["anchor"].as_i64().unwrap();
        let want = legion_core::domain::schedule::parse_local_datetime(start).unwrap();
        assert_eq!(anchor, want, "anchor 该等于 startAt，不是 now");
        assert!(anchor > now_secs(), "startAt 在未来说明了它是真被用上的");
    }
}
