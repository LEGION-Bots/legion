//! ⭐ **Todo 的 IPC 转发** —— 壳里只做「叫 core 干活 + 转出去」。
//!
//! ## ⚠️ 铁律回顾（AGENTS.md §3）
//!
//! > `src-tauri/` **只放窗口 + IPC 转发**。业务逻辑一律不进壳。
//!
//! 所以这个文件里**一行业务判断都不该有**：
//! 没有 `if`、没有排序、没有"哪些该显示"、没有时间格式化。
//! 那些全在 `legion-core`（且已单测）。
//!
//! ## 判据（每个 `if` 都该问一句）
//!
//! 「这是格式问题还是业务问题？」
//! - `map_err` 把 `DbError` 转成 `String` ⇒ **格式**，壳该做
//! - 「已完成的要不要隐藏」 ⇒ **业务**，不该在这儿
//!
//! ## 参数名为什么是 snake_case
//!
//! Tauri 2 不自动转大小写。前端 `contract.ts` 写 camelCase，
//! `tauri-adapter.ts` 用 `toSnake()` 转成 snake_case。
//! （这个坑踩过：漏了这步真环境报 `Command not found`，而快通道不报。）

use legion_core::domain::todo::{TodoItemInput, TodoItemPatch, TodoQuery, ASSIGNEE_USER};
use legion_core::todo;

/// ⭐ 读 todo 自动通知的总开关（省 token 那道）。
///
/// 只转发：开没开是 core 仓储里的一行，壳里不判断。
#[tauri::command]
pub fn get_todo_notify_enabled(db: State<'_, TodoDb>) -> Result<bool, String> {
    Ok(todo::notify_enabled(db.get()?))
}

/// ⭐ 开 / 关 todo 自动通知。全局开关，用户和 agent 两条写入路都读它。
#[tauri::command]
pub fn set_todo_notify_enabled(db: State<'_, TodoDb>, enabled: bool) -> Result<(), String> {
    todo::set_notify_enabled(db.get()?, enabled).map_err(err)
}

/// ⭐ **用户主动摇铃：叫这条 todo 的 assignee 来看**（#1474，详情面板铃铛）。
///
/// 壳里只做转发：按 id 取 item、交给 ides 的 `ring`（判据 + 发信全在那）、转错误。
/// 不读总闸、不判收件人——那是 `ring` 的职责，不在这里重复。
/// 按 id 取（而不是前端传整条 item）是为了防绕过界面改收件人。
#[tauri::command]
pub fn ring_todo_bell(db: State<'_, TodoDb>, id: String) -> Result<(), String> {
    let it = todo::item(db.get()?, &id)
        .map_err(err)?
        .ok_or_else(|| format!("这条 todo 不存在：{id}"))?;
    legion_ides::todo_notify::ring(db.get()?, &it, ASSIGNEE_USER)
}
use tauri::State;

use crate::change_events;
use crate::TodoDb;

/// 把 core 的错误变成前端能读的字符串。
///
/// ⚠️ **不吞错**：`DbError` 已经有 `Display`（含"迁移顺序错"这类人话），
/// 直接转出去，前端显示原文比显示"操作失败"有用得多。
fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// ⭐ **写操作的统一收尾**：成功才通知前端「todo 变了」。
///
/// ## 为什么挤成一个函数
///
/// 12 个写命令，每个都手写一遍 `if ok { emit }` ⇒ **一定会漏一个**。
/// 漏了不会报错，只会表现为「用户改了但界面没变」，而且**只有真环境才看得见**
/// （快通道 mock 不走 Rust）。
///
/// 挤成一个口还有第二个好处：将来要改「发什么事件」只改这里。
///
/// ## ⚠️ 失败不通知
///
/// 让前端白刷一次没有意义，还可能掩盖错误 —— 用户看到界面重置了，
/// 却不知道操作其实失败了。
///
/// ## `by = User` 的理由
///
/// 这个文件是 **Tauri command**，调用方**只有人类界面**（webview）。
/// ⇒ 身份不从参数来，从**入口**来（同一套纪律：`update_todo_item` 里
/// 把笔记 author 写死成 `"user"` 也是这个原因）。
///
/// ## ⭐ agent 那条路现在有了（2026-12-03 补）
///
/// 这里原本写着「agent 走的是另一条路（tool 执行体），那边会标记 `By::Agent`」——
/// **那句话挂了半天一直是假的**：`todo_changed` 全仓只有本函数一个调用点，
/// 而且写死 `User`；9 个写工具一条事件都不发（`legion-ides` 连 tauri 都不依赖，
/// 结构上拿不到 `AppHandle`）。
///
/// 后果不是报错，是「agent 说它加了一条，用户开着面板就是看不见」，
/// 而且面板**不会自己刷**（`TodoPanel` 只在 `onMount` 里刷一次）。
///
/// 现在那条路存在了，但**不在本文件**：
/// `todo_notifier.rs` → `change_events::todo_changed(app, ChangedBy::Agent)`，
/// 由 9 条工具成功写库后通过 `TodoNotifier` 这个 port 触发。
/// ⇒ **两个 `by` 值各有各的入口，同一套判据：身份从入口来，不从参数来。**
fn notify_after<T>(app: &tauri::AppHandle, r: Result<T, String>) -> Result<T, String> {
    if r.is_ok() {
        change_events::todo_changed(app, change_events::ChangedBy::User);
    }
    r
}

// ───────────────────── 读 ─────────────────────

/// 左树的全部数据（组 + 列表，列表带未完成计数）。
#[tauri::command]
pub fn list_todo_tree(db: State<'_, TodoDb>) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let groups = todo::groups(db).map_err(err)?;
    let lists = todo::lists(db).map_err(err)?;
    Ok(serde_json::json!({ "groups": groups, "lists": lists }))
}

/// 给列表改名。返回 `false` = 没改（空名字 / id 不存在）。
#[tauri::command]
pub fn rename_todo_list(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
    name: String,
) -> Result<bool, String> {
    let db = db.get()?;
    notify_after(&app, todo::rename_list(db, &id, &name).map_err(err))
}

/// 给组改名。同上。
#[tauri::command]
pub fn rename_todo_group(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
    name: String,
) -> Result<bool, String> {
    let db = db.get()?;
    notify_after(&app, todo::rename_group(db, &id, &name).map_err(err))
}

/// 把列表移到某个组；`groupId = null` ⇒ **变成孤儿列表**。
///
/// ⚠️ 「不改归属」不需要用这条命令表达 —— 调用方**不调它**就是不改。
/// 所以这里没有第三态，`Option` 只表示「进哪组 / 变孤儿」。
#[tauri::command]
pub fn move_todo_list(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
    group_id: Option<String>,
) -> Result<bool, String> {
    let db = db.get()?;
    notify_after(
        &app,
        todo::move_list(db, &id, group_id.as_deref()).map_err(err),
    )
}

/// ⭐ **查条目 —— 唯一的读入口**。
///
/// 「智能视图」和「某个列表」**共用这一条**：前者不填 `listId`，
/// 后者填 `listId`。视图的差别只是 query 参数不同，不是不同命令。
///
/// ⚠️ 将来加「今天到期」这类视图 ⇒ **改前端就够了，不用动 Rust**。
#[tauri::command]
pub fn query_todo_items(
    db: State<'_, TodoDb>,
    query: TodoQuery,
) -> Result<Vec<serde_json::Value>, String> {
    let db = db.get()?;
    let items = todo::query_items(db, &query).map_err(err)?;
    to_json_vec(items)
}

// ───────────────────── 写 ─────────────────────

#[tauri::command]
pub fn create_todo_group(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    name: String,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let g = todo::create_group(db, &name).map_err(err)?;
    notify_after(&app, serde_json::to_value(g).map_err(err))
}

#[tauri::command]
pub fn create_todo_list(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    name: String,
    group_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let l = todo::create_list(db, &name, group_id.as_deref()).map_err(err)?;
    notify_after(&app, serde_json::to_value(l).map_err(err))
}

#[tauri::command]
pub fn create_todo_item(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    input: TodoItemInput,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let it = todo::create_item(db, input).map_err(err)?;
    // ⭐ 派活通知（2026-12-04 阶段四）。
    //
    // 只转一手，不判任何东西 —— 判据（该不该发 / 发给谁）全在
    // `legion_core::domain::todo::notice_for`，跟本文件「壳里不放业务」的铁律一致。
    legion_ides::todo_notify::notify(db, None, &it, ASSIGNEE_USER);
    notify_after(&app, serde_json::to_value(it).map_err(err))
}

/// 改条目 —— 前端传 `patch`（只带要改的字段）。
///
/// ## ⚠️ 笔记的 `author` 在这里被**强制覆盖**成 `"user"`
///
/// 这条 IPC 的调用方**只有人类界面**（Tauri command 是给 webview 用的）。
/// 如果放任前端自报 `author`，就等于 agent 将来可以冒充人类写笔记 ——
/// 虽然现在没有恶意动机，但**「身份的来源只该有一处」**：
///
/// | 谁在写 | 从哪进来 | author 由谁定 |
/// |---|---|---|
/// | 人类 | **本命令**（webview） | **这里写死 `user`** |
/// | agent | 平台 tool（将来） | 那条路自己注入 `agent:<name>` |
///
/// ⇒ 前端**不需要**、也**不应该**关心 author 填什么。
#[tauri::command]
pub fn update_todo_item(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
    mut patch: TodoItemPatch,
) -> Result<serde_json::Value, String> {
    if let Some(note) = patch.add_note.as_mut() {
        note.author = "user".to_string();
    }
    let db = db.get()?;
    // ⚠️ **改之前先读一份**：`notice_for` 要 `before` 才能算出「变了什么」。
    //    这是多一次读，不是多一份真相 —— 真相还在库里，这里只是拿一个快照。
    let before = todo::item(db, &id).map_err(err)?;
    let it = todo::update_item(db, &id, patch).map_err(err)?;
    if let Some(after) = &it {
        // ⭐ 派活通知（阶段四）。`actor` 写死 `user` —— 这条 IPC 的调用方
        //    只有人类界面（同上面 `note.author` 那条判据：身份的来源只该有一处）。
        legion_ides::todo_notify::notify(db, before.as_ref(), after, ASSIGNEE_USER);
    }
    notify_after(&app, serde_json::to_value(it).map_err(err))
}

/// 删一条待办 —— **软删**（状态置 `cancelled`），不是物理删除。
///
/// ## 2026-12-03 改的两件事
///
/// 1. **不再真删**。之前这里是 `DELETE FROM todo_item`，而删列表能救、删分组不丢数据、
///    只有删条目一去不返 —— 三种“删”两种可救，用户看不出来。
/// 2. **要带 `actor` 了**。人在这里是全权（`ASSIGNEE_USER`），但同一个仓储函数
///    现在也被 agent 的工具调 —— 那边只能删自己建的（[`todo::may_delete`]）。
///
/// 返回三态 `{kind: ...}` 而不是 `bool`：「没有这条」和「不是你的」
/// 必须能分开，否则 agent 只知道删失败了。
#[tauri::command]
pub fn delete_todo_item(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    // ⚠️ **删之前的快照** —— `notice_for` 要 `before` 才能算出
    //    「status: doing → cancelled」这一条。删完之后再读只能是新形态。
    let before = todo::item(db, &id).map_err(err)?;
    let out = todo::delete_item(db, &id, ASSIGNEE_USER).map_err(err)?;
    // ⭐ 派活通知（阶段四）。
    //
    // ⚠️ 只有**真的删了**才发（`Deleted`）。「没这条」/「不是你的」两种失败
    //    都不改任何数据，发信只会让对方收到一封「什么都没变」的信。
    let deleted = matches!(&out, legion_core::domain::todo::DeleteOutcome::Deleted);
    if deleted {
        // 删完再读一遍拿「变化后的事实」——`todo::item()` 不过滤 `cancelled`
        // （跟 `query_items` 的默认过滤不一样）。读不到（并发硬删）就不发。
        if let Ok(Some(after)) = todo::item(db, &id) {
            legion_ides::todo_notify::notify(db, before.as_ref(), &after, ASSIGNEE_USER);
        }
    }
    notify_after(&app, serde_json::to_value(out).map_err(err))
}

/// 删列表 = **扔进废纸篓**（不是物理删除；数据一行不丢）。
#[tauri::command]
pub fn delete_todo_list(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
) -> Result<bool, String> {
    notify_after(&app, todo::delete_list(db.get()?, &id).map_err(err))
}

/// 从废纸篓恢复到「未分组」。
#[tauri::command]
pub fn restore_todo_list(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
) -> Result<bool, String> {
    notify_after(&app, todo::restore_list(db.get()?, &id).map_err(err))
}

/// 删组 = 组里列表全部变「未分组」，组本身消失（MS To Do 的做法）。
#[tauri::command]
pub fn delete_todo_group(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
) -> Result<bool, String> {
    notify_after(&app, todo::delete_group(db.get()?, &id).map_err(err))
}

/// 废纸篓里的**桶**（v7）：被扔掉的列表 + 被单独扔掉的条目（含「未归类」）。
#[tauri::command]
pub fn trash_todo_buckets(db: State<'_, TodoDb>) -> Result<Vec<serde_json::Value>, String> {
    let rows = todo::trash_buckets(db.get()?).map_err(err)?;
    to_json_vec(rows)
}

/// ⭐ 条目**单独**进废纸篓（v7）。不动 status —— done 扔进去还是 done。
#[tauri::command]
pub fn trash_todo_item(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    id: String,
) -> Result<bool, String> {
    notify_after(&app, todo::trash_item(db.get()?, &id).map_err(err))
}

/// 把某个桶里单独进废纸篓的条目放出来（清 `trashed_at`）。
/// `list_id = None` ⇒ 「未归类」桶。
#[tauri::command]
pub fn restore_todo_items(
    db: State<'_, TodoDb>,
    app: tauri::AppHandle,
    list_id: Option<String>,
) -> Result<usize, String> {
    notify_after(
        &app,
        todo::restore_trashed_items(db.get()?, list_id.as_deref()).map_err(err),
    )
}

/// 清空废纸篓 = **软删除**（标记 `deleted_at`，数据还在）。返回标了多少样（列表 + 条目）。
#[tauri::command]
pub fn empty_todo_trash(db: State<'_, TodoDb>, app: tauri::AppHandle) -> Result<usize, String> {
    notify_after(&app, todo::empty_trash(db.get()?).map_err(err))
}

// ───────────────────── 内部 ─────────────────────

/// core 的类型已经 `Serialize` 了，但 Tauri 对泛型返回值的推断不稳，
/// 所以显式转一遍 JSON。**这是格式转换，不是业务** —— 壳该做。
fn to_json_vec<T: serde::Serialize>(v: Vec<T>) -> Result<Vec<serde_json::Value>, String> {
    v.into_iter()
        .map(|x| serde_json::to_value(x).map_err(err))
        .collect()
}
