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

use legion_core::domain::todo::{SmartView, TodoItemInput, TodoItemPatch};
use legion_core::todo;
use tauri::State;

use crate::TodoDb;

/// 把 core 的错误变成前端能读的字符串。
///
/// ⚠️ **不吞错**：`DbError` 已经有 `Display`（含"迁移顺序错"这类人话），
/// 直接转出去，前端显示原文比显示"操作失败"有用得多。
fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

// ───────────────────── 读 ─────────────────────

/// 左树的全部数据（组 + 列表，列表带未完成计数）。
#[tauri::command]
pub fn list_todo_tree(db: State<'_, TodoDb>) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let groups = todo::groups(db).map_err(err)?;
    let lists = todo::lists(&db).map_err(err)?;
    Ok(serde_json::json!({ "groups": groups, "lists": lists }))
}

/// 智能视图。`view` 是 `all` / `starred` / `planned` / `assigned`。
///
/// ⚠️ 未知取值 ⇒ 报错而不是猜一个。**静默兜底会让"我点的重要怎么变成了任务"这种 bug 极难查。**
#[tauri::command]
pub fn list_todo_smart(db: State<'_, TodoDb>, view: String) -> Result<Vec<serde_json::Value>, String> {
    let v = match view.as_str() {
        "all" => SmartView::All,
        "starred" => SmartView::Starred,
        "planned" => SmartView::Planned,
        "assigned" => SmartView::Assigned,
        other => return Err(format!("未知的智能视图：{other}")),
    };
    let db = db.get()?;
    let items = todo::smart_view(db, v).map_err(err)?;
    to_json_vec(items)
}

/// 某个列表下的条目（列表视图）。
#[tauri::command]
pub fn list_todo_items(
    db: State<'_, TodoDb>,
    list_id: String,
    include_done: bool,
) -> Result<Vec<serde_json::Value>, String> {
    let db = db.get()?;
    let items = todo::items_in_list(db, &list_id, include_done).map_err(err)?;
    to_json_vec(items)
}

/// 某个组下所有列表的条目（看板视图）—— 界面自己按状态分列。
#[tauri::command]
pub fn list_todo_board(
    db: State<'_, TodoDb>,
    group_id: String,
) -> Result<Vec<serde_json::Value>, String> {
    let db = db.get()?;
    let items = todo::items_in_group(db, &group_id).map_err(err)?;
    to_json_vec(items)
}

// ───────────────────── 写 ─────────────────────

#[tauri::command]
pub fn create_todo_group(db: State<'_, TodoDb>, name: String) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let g = todo::create_group(db, &name).map_err(err)?;
    serde_json::to_value(g).map_err(err)
}

#[tauri::command]
pub fn create_todo_list(
    db: State<'_, TodoDb>,
    name: String,
    group_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let l = todo::create_list(db, &name, group_id.as_deref()).map_err(err)?;
    serde_json::to_value(l).map_err(err)
}

#[tauri::command]
pub fn create_todo_item(
    db: State<'_, TodoDb>,
    input: TodoItemInput,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let it = todo::create_item(db, input).map_err(err)?;
    serde_json::to_value(it).map_err(err)
}

/// 改条目 —— 前端传 `patch`（只带要改的字段）。
#[tauri::command]
pub fn update_todo_item(
    db: State<'_, TodoDb>,
    id: String,
    patch: TodoItemPatch,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let it = todo::update_item(db, &id, patch).map_err(err)?;
    serde_json::to_value(it).map_err(err)
}

/// 物理删除 —— ⚠️ **只给用户界面**；agent 要用 `cancelled`（软删除）。
#[tauri::command]
pub fn delete_todo_item(db: State<'_, TodoDb>, id: String) -> Result<bool, String> {
    todo::delete_item(db.get()?, &id).map_err(err)
}

#[tauri::command]
pub fn delete_todo_list(db: State<'_, TodoDb>, id: String) -> Result<bool, String> {
    todo::delete_list(db.get()?, &id).map_err(err)
}

#[tauri::command]
pub fn delete_todo_group(db: State<'_, TodoDb>, id: String) -> Result<bool, String> {
    todo::delete_group(db.get()?, &id).map_err(err)
}

// ───────────────────── 内部 ─────────────────────

/// core 的类型已经 `Serialize` 了，但 Tauri 对泛型返回值的推断不稳，
/// 所以显式转一遍 JSON。**这是格式转换，不是业务** —— 壳该做。
fn to_json_vec<T: serde::Serialize>(v: Vec<T>) -> Result<Vec<serde_json::Value>, String> {
    v.into_iter()
        .map(|x| serde_json::to_value(x).map_err(err))
        .collect()
}


