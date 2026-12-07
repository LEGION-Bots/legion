//! Todo 工具的执行体 —— **9 条全接**（2026-12-03 第三阶段）。
//!
//! # 这层干什么
//!
//! 声明早在 `legion_core::domain::todo_tools` 里躺着（2026-10-21 写的 9 条），
//! 这里给它们**执行体**。在那之前，`toolset_coverage.rs` 用 `DEFERRED_PREFIX`
//! 整段豁免着 —— agent 手里根本没有这些工具（`legion_toolset()` 里一条 `set.add` 都没有）。
//!
//! # 三个贯穿全部 9 条工具的规矩
//!
//! ## ① 身份**从装配点拿**，不是参数
//!
//! `created_by` / `author` / `assignee` 全部由 [`TodoCtx::from_scope`] 在构造时从
//! [`LegionScope`] 读一次。⚠️ 做成参数就等于让 agent 自己声明自己是谁，
//! 软闸（[`legion_core::domain::todo::may_delete`]）当场失效。
//!
//! ## ② 返回值是**统一信封**（`docs/tool-design.md` §0.5.4）
//!
//! ```jsonc
//! { "items": [...],              // ① 根：这次调用的结果本身
//!   "status": { ... },           // ② 态势：他原本不知道的整体
//!   "changed": [ ... ] }         // ③ 变化：这个动作改了什么（读操作给 []）
//! ```
//!
//! ## ③ 失败返回**同形状的信封**，不是 `Err`
//!
//! `{ "error": "todo_not_found", "message": "...", "hint": "...",
//!    "status": { ... }, "changed": [] }`
//!
//! 判据（`docs/tool-design.md` §6）：`error` 给机器分支、`message` 给人转述、
//! `hint` 给 agent 自救（**它没有眼睛**，看不见界面和日志）。
//! 失败时也给 `status` —— 它才分得清「我 id 记错了」和「真被删了」。
//!
//! ⚠️ 只有**内部错误**（库挂了、参数不是 JSON）才 `Err` —— 那不是 agent 能自救的事。
//!
//! # 为什么拆成三个文件
//!
//! `mod.rs` = 共用上下文 + 信封/参数工具；`read.rs` = 4 条读；`write.rs` = 5 条写。
//! 一个文件塞 9 个 `impl Tool` 会到 1500 行，改一条要在一堆别人的 `call` 里翻。

mod read;
mod settings;
mod write;

pub use read::{LegionTodoGroupsTool, LegionTodoListTool, LegionTodoMyTool, LegionTodoStatusTool};
pub use settings::LegionTodoNotifyTool;
pub use write::{
    LegionTodoAddTool, LegionTodoClaimTool, LegionTodoDeleteTool, LegionTodoNoteTool,
    LegionTodoUpdateTool,
};

use std::sync::Arc;

use serde_json::{json, Value};

use legion_core::db::Db;
use legion_core::domain::todo::{assignee_agent, assignee_agent_name, TodoItem, ASSIGNEE_USER};
use legion_core::todo;

use crate::scope::LegionScope;

/// `legion_todo_list` / `legion_todo_my` 的默认上限。
///
/// 跟 `legion_todo_list` 的 schema 默认值（20）同一个数 —— 两个读工具
/// 都在同一次对话里用，一边给 20 条一边给 50 条会让 agent 以为「my 更全」。
pub(crate) const DEFAULT_LIMIT: usize = 20;

/// `legion_todo_list` 的上限（schema 里写死的 `maximum: 200`）。
pub(crate) const MAX_LIMIT: usize = 200;

/// 9 个工具共用的「我是谁 + 我读写哪个库」。
///
/// ⚠️ **身份只在装配点读一次**（[`TodoCtx::from_scope`]），此后不可变 ——
/// 工具执行过程中没有第二处能改它。
#[derive(Clone)]
pub(crate) struct TodoCtx {
    pub(crate) db: Arc<Db>,
    /// 调用方身份，编码跟 `created_by` / `author` 同一套：`"user"` / `"agent:<name>"`
    pub(crate) actor: String,
    /// 写成功之后通知界面一声。`None` = **这个环境没有界面**（测试 / 探针 / 命令行）。
    ///
    /// ⚠️ `None` 不是「没配好」—— 跟 `ToolDeps::docs` 同一个语义：无头环境里
    /// 没有界面是**正常**的，工具照旧写库。生产路径漏装才是 bug，
    /// 那条由 `tests/todo_notify_wire.rs` 的接线断言守着（它跑真装配链）。
    pub(crate) notifier: Option<Arc<dyn TodoNotifier>>,
}

/// ⭐ **「todo 的数据变了」这件事怎么告诉界面**（2026-12-03 阶段三补）。
///
/// # 它补的是什么缺口
///
/// `change_events::todo_changed` 原来**只有一个调用点**（`todo_cmds.rs` 的
/// `notify_after`），而且写死 `By::User` —— 那是**在界面上点出来的**改动。
/// agent 走的是这 9 个执行体，而它们原来**一条事件都不发**（本 trait 就是补这一条），于是：
///
/// > 用户正开着待办面板，agent 通过 tool 加了一条 —— 面板纹丝不动。
///
/// 而且它**不会自己好**：`TodoPanel` 只在 `onMount` 里刷一次，没有
/// `visibilitychange` / `focus` 钩子 ⇒ 面板一旦挂上就静止了。
/// 用户看到的界面**完全正常、就是少一条**：没报错、没加载态、没有任何迹象。
///
/// ⚠️ 「agent 说它加了、用户却看不到」**比没做还糟**（`change_events.rs` 原话）。
///
/// # 为什么是 trait
///
/// 同 [`legion_core::document::DocPresenter`]：工具在 `legion-ides` 里跑，
/// **不知道宿主是 Tauri / 命令行 / 测试**；而 `AppHandle` 是 tauri 的类型，
/// core 与 ides 结构上都拿不到它（铁律：core 不碰 tauri）。
/// ⇒ 把「通知一声」收窄成一个 trait，由装配点注入。
///
/// # ⚠️ 为什么**不**返回 `Result`（跟 `DocPresenter` 不一样）
///
/// | | `DocPresenter::present` | 这里 |
/// |---|---|---|
/// | 「告诉界面」是什么 | **就是目的本身**（用户要看见那份文档） | 副作用（数据已经在库里了） |
/// | 失败时 agent 能做什么 | 换个路径重试 / 如实告诉用户 | **什么都做不了** |
///
/// ⇒ 通知失败不该让业务失败（`change_events.rs` 的 `emit` 同一条判据：
/// fire-and-forget + 失败打日志）。**工具的成功判据是「数据写进库」**。
pub trait TodoNotifier: Send + Sync {
    /// 这个域变了。**不返回 Result、不 panic** —— 见上面那张表。
    fn changed(&self);
}

impl TodoCtx {
    /// 从装配点拿「身份 + 库」；缺任何一样就返回 `None` ⇒ **不装这些工具**。
    ///
    /// ⚠️ 不装空壳：装一个「一调就报没身份」的工具，agent 会把它当成
    /// 「工具坏了」去排查，而不是当成「我这里没这个能力」
    /// （同 `legion_mcp` / 记忆三件套 / `send_msg` 那条判据）。
    ///
    /// ⚠️ 这里给 `notifier: None` —— **通知口由装配点单独接**（[`Self::with_notifier`]）。
    /// 让 `from_scope` 去读界面是把两件事塞进一个函数：一个要 `scope`，一个要 `AppHandle`。
    pub(crate) fn from_scope(scope: &LegionScope) -> Option<Self> {
        let target = scope.audit_target()?;
        let agent_id = scope.agent_id()?;
        Some(Self {
            db: target.db().clone(),
            // ⚠️ **不是**裸 `agent_id`：`created_by` 存的是 `agent:<name>`，
            //    这里也必须是同一个编码，否则比对永远不相等（一条都删不掉）。
            actor: assignee_agent(agent_id),
            notifier: None,
        })
    }

    /// 接上「改完之后通知界面」那个口。
    ///
    /// ⚠️ 传 `None` 是**合法**的（无头环境），不是配错。
    pub(crate) fn with_notifier(mut self, notifier: Option<Arc<dyn TodoNotifier>>) -> Self {
        self.notifier = notifier;
        self
    }

    /// 写成功之后叫一声。**只该在数据真落库之后调** —— 在失败分支上调
    /// 会让界面白刷一遍（更糟的是让人以为改动发生了）。
    ///
    /// ⚠️ 幂等 `changed: []` 那条**不叫**（`claim` 已经是你在做）：没改就不该通知。
    pub(crate) fn notify_changed(&self) {
        if let Some(n) = &self.notifier {
            n.changed();
        }
    }

    /// 测试用：直接给库和身份（不走 scope）。
    #[cfg(test)]
    pub(crate) fn with_identity(db: Arc<Db>, actor: impl Into<String>) -> Self {
        Self {
            db,
            actor: actor.into(),
            notifier: None,
        }
    }

    /// 测试用：接一个记录用的通知口。
    #[cfg(test)]
    pub(crate) fn with_test_notifier(mut self, notifier: Arc<dyn TodoNotifier>) -> Self {
        self.notifier = Some(notifier);
        self
    }
}

// ───────────────────────── 参数读取 ─────────────────────────

/// 解析参数。**不是合法 JSON ⇒ `Err`**（那是调用方的编程错误，不是它能自救的）。
pub(crate) fn parse_args(arguments: &str) -> anyhow::Result<Value> {
    serde_json::from_str(arguments)
        .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))
}

/// 取一个字符串参数。
///
/// * 键不存在 / 是 `null` / 不是字符串 ⇒ `None`（= **不改这个字段**）
/// * `""` ⇒ `Some("")` —— ⚠️ **空串和「没传」是两件事**：
///   前者是「清空」（schema 里写死的约定），后者是「别动它」。
pub(crate) fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(|v| v.as_str()).map(str::to_string)
}

pub(crate) fn opt_bool(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(|v| v.as_bool())
}

/// 取一个「必填」的 id。
///
/// ⚠️ 空串必须**当场拒**，不能当成「没传」去猜一条最近的 —— 猜错就是动了别的东西。
pub(crate) fn required_id(args: &Value) -> Result<String, String> {
    let id = opt_str(args, "id").unwrap_or_default();
    let id = id.trim();
    if id.is_empty() {
        return Err(envelope_err(
            "todo_missing_id",
            "缺 `id`：要动哪一条？",
            "先用 `legion_todo_list` / `legion_todo_my` 拿到条目 id（形如 `t3f9a…`）。\
             本工具不会替你猜最近那条 —— 猜错就是动了别的东西。",
        )
        .to_string());
    }
    Ok(id.to_string())
}

/// `limit` 参数：默认 [`DEFAULT_LIMIT`]，上限 [`MAX_LIMIT`]。
///
/// ⚠️ 超上限**报错**，不静默截到 200 —— 静默截断会让 agent 以为「就这么多」。
pub(crate) fn arg_limit(args: &Value, status: &Value) -> Result<usize, String> {
    let Some(raw) = args.get("limit") else {
        return Ok(DEFAULT_LIMIT);
    };
    let Some(n) = raw.as_u64() else {
        return Err(fail(
            "todo_bad_limit",
            "`limit` 要是正整数。",
            "不传就用默认 20。",
            status.clone(),
        )
        .to_string());
    };
    let n = n as usize;
    if n == 0 || n > MAX_LIMIT {
        return Err(fail(
            "todo_limit_exceeded",
            format!("`limit` 只能是 1..={MAX_LIMIT}，收到 {n}。"),
            "要全貌别加 limit —— 用 `legion_todo_status`（只回计数，根本不受 limit 约束）。",
            status.clone(),
        )
        .to_string());
    }
    Ok(n)
}

// ───────────────────────── 返回值（统一信封） ─────────────────────────

/// 失败信封 —— **和成功同一个形状**，失败时 `changed` 一定空。
///
/// 返回 `Value` 而不是 `String`：调用方常要往里补一两个字段
/// （`notOwner` 要带 `createdBy`），返回字符串就只能再解析一遍。
pub(crate) fn fail(error: &str, message: impl Into<String>, hint: &str, status: Value) -> Value {
    json!({
        "error": error,
        "message": message.into(),
        "hint": hint,
        "status": status,
        "changed": [],
    })
}

/// 同上，但没有 `status`（还没查到库的时候用）。
fn envelope_err(error: &str, message: impl Into<String>, hint: &str) -> Value {
    json!({
        "error": error,
        "message": message.into(),
        "hint": hint,
        "changed": [],
    })
}

/// 失败时也能给的最小态势：`total` + `trash`。
///
/// 判据（`docs/design/feature/todo-tool/v1-tool-interface.html` §6）：
/// `todo_not_found` 时带上 `{total, trash}`，agent 立刻能判断
/// 「是我 id 记错了」还是「真被删了」。
pub(crate) fn brief_status(db: &Db) -> Value {
    match todo::stats(db) {
        Ok(st) => json!({ "total": st.total, "trash": st.trash }),
        // ⚠️ 这里**不把读库失败升级成整个调用失败** —— 它是「顺便告知」的态势，
        //    主角（这次操作的结论）已经定了。给 null 比给 0 诚实。
        Err(_) => json!({ "total": null, "trash": null }),
    }
}

/// `status` 对象里那三样「他原本不知道的整体」。
pub(crate) fn read_status(matched: usize, library_total: i64, has_more: bool) -> Value {
    json!({
        "matched": matched,
        "libraryTotal": library_total,
        "hasMore": has_more,
    })
}

/// 按 `created_by` 翻成人话 —— agent 要能一字不差地转告用户。
pub(crate) fn owner_label(created_by: &str) -> String {
    match assignee_agent_name(created_by) {
        Some(name) => format!("agent `{name}`"),
        None => "用户自己".to_string(),
    }
}

/// 归属值合不合法：`"user"` 或 `"agent:<非空名字>"`。
///
/// ## ⚠️ 为什么要校验（不是多余的）
///
/// 不校验的话，agent 传一个 `"阿呆"`（忘了前缀）也建得成功 ——
/// 库里多了个**没有任何 agent 认得的 assignee**，而 `legion_todo_my` 永远查不到它。
/// 那是最坏的一种：**声明成功、数据进去了、但它从此是人类看不见也管不到的孤儿**。
pub(crate) fn valid_assignee(v: &str) -> bool {
    v == ASSIGNEE_USER
        || v.strip_prefix("agent:")
            .map(|name| !name.trim().is_empty())
            .unwrap_or(false)
}

/// 状态字符串 → 枚举，顺带给「给了个不认识的值」准备好人话。
pub(crate) fn parse_status(v: &str) -> Option<legion_core::domain::todo::TodoStatus> {
    legion_core::domain::todo::TodoStatus::parse(v)
}

/// 最近一次操作之后「整体什么样」—— 写工具共用的一段态势。
///
/// 给 `total` / `byStatus` / `mine`：前三者回答「模块现在多大」，
/// `mine` 回答「我手上还有多少」—— 写完之后 agent 通常紧接着要判断的是第二件。
pub(crate) fn write_status(db: &Db, actor: &str) -> Value {
    match (todo::stats(db), todo::stats_for(db, actor)) {
        (Ok(all), Ok(mine)) => json!({
            "total": all.total,
            "byStatus": all.by_status,
            "mine": mine.by_status,
        }),
        _ => json!({}),
    }
}

/// 把 item 折成 `changed` 用的小帮手（工具层只做「包一下」，差分住在 core）。
pub(crate) fn changed_of(before: Option<&TodoItem>, after: &TodoItem) -> Value {
    serde_json::to_value(legion_core::domain::todo::diff_items(before, after))
        .unwrap_or_else(|_| json!([]))
}
