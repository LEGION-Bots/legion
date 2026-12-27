//! ⭐ **部门白板（section board）的 IPC 转发**（#1746 / #1747）—— 壳里只做「叫 core 干活 + 转出去」。
//!
//! ## ⚠️ 铁律（AGENTS.md §3）
//!
//! > `src-tauri/` **只放窗口 + IPC 转发**。业务逻辑一律不进壳。
//!
//! 所以这里每一条都只是：
//!
//! 1. `db.get()?` 拿库；
//! 2. 调 `legion_core::board::*`；
//! 3. `serde_json::to_value` 转出去 / `map_err` 把错误变字符串。
//!
//! **没有 `if`、没有排序、没有校验** —— 那些全在 `legion_core::board`（有单测）。
//!
//! ## ⚠️ 身份从入口来，不从参数来
//!
//! 本文件是 Tauri command ⇒ 调用方**只有人类界面**（webview）。
//! 「谁写的帖」在这里写死 [`Author::user`]、「谁拍的板」写死 `"user"` ——
//! **不给前端传 author 的口**（传了就是让人能冒充 agent / 冒充用户）。
//! agent 那条路（P2 的 `legion_board_*` 工具）自己从上下文取作者，不走这里。
//!
//! ## ⚠️ 参数名（前端 → Rust）
//!
//! 前端 `contract.ts` 写 camelCase，`tauri-adapter.ts` 的 `toSnake()` 转成 snake_case。
//! 所以 Rust 这边是 snake_case（`section_id` / `post_id` / `lead_id`）——
//! 跟 `todo_cmds` / `org_cmds` 同一套。
//!
//! ## ⚠️ 契约（`lib/ipc/contract.ts`）由 P3 接
//!
//! #1747 只落 Rust 侧的命令；前端契约 / 面板是 #1749（P3）的事。

use legion_core::board;
use legion_core::domain::board::{Author, BoardPostInput, NoticeEditInput, PostState};
use tauri::State;

use crate::TodoDb;

/// core 的错误 → 前端能读的字符串（不吞错：`Display` 已经是人话）。
fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn to_json<T: serde::Serialize>(v: T) -> Result<serde_json::Value, String> {
    serde_json::to_value(v).map_err(err)
}

fn to_json_vec<T: serde::Serialize>(v: Vec<T>) -> Result<Vec<serde_json::Value>, String> {
    v.into_iter().map(to_json).collect()
}

// ───────────────────── 部门（section）─────────────────────

/// 全部**未归档**的部门（侧栏那一组的数据源）。
#[tauri::command]
pub fn board_list_sections(db: State<'_, TodoDb>) -> Result<Vec<serde_json::Value>, String> {
    let db = db.get()?;
    to_json_vec(board::list_sections(db).map_err(err)?)
}

/// 建一个部门（名字 + 勾选的成员 + 可选领队）。
///
/// 「一 agent 一 section」在 core 里判（V9）—— 前端不要自己再检一遍。
#[tauri::command]
pub fn board_create_section(
    db: State<'_, TodoDb>,
    name: String,
    members: Vec<String>,
    lead_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let v = board::create_section(db, &name, &members, lead_id.as_deref()).map_err(err)?;
    to_json(v)
}

/// 改名（不动 id）。返回 `false` = 没这个部门 / 名字没变。
#[tauri::command]
pub fn board_rename_section(
    db: State<'_, TodoDb>,
    id: String,
    name: String,
) -> Result<bool, String> {
    let db = db.get()?;
    board::rename_section(db, &id, &name).map_err(err)
}

/// 解散部门 —— **硬删**（部门 + 成员 + 已读水位 + 该部门全部帖子）。
/// 返回 `false` = 没这个部门。
///
/// ⚠️ 不动关联的 todo 列表 / 条目（core 里保证）。二次确认由界面层做。
#[tauri::command]
pub fn board_delete_section(db: State<'_, TodoDb>, id: String) -> Result<bool, String> {
    let db = db.get()?;
    board::delete_section(db, &id).map_err(err)
}

/// 改一个部门：名称 + 成员 + 领队（**一个事务**，界面「编辑部门」dialog 用）。
#[tauri::command]
pub fn board_update_section(
    db: State<'_, TodoDb>,
    id: String,
    name: String,
    members: Vec<String>,
    lead_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let v = board::update_section(db, &id, &name, &members, lead_id.as_deref()).map_err(err)?;
    to_json(v)
}

/// 加一个成员（返回改完的整个部门 —— 界面一次刷新到位）。
#[tauri::command]
pub fn board_add_member(
    db: State<'_, TodoDb>,
    section_id: String,
    agent_id: String,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let v = board::add_member(db, &section_id, &agent_id).map_err(err)?;
    to_json(v)
}

/// 移出一个成员。返回 `false` = 本来就不在（幂等）。
#[tauri::command]
pub fn board_remove_member(
    db: State<'_, TodoDb>,
    section_id: String,
    agent_id: String,
) -> Result<bool, String> {
    let db = db.get()?;
    board::remove_member(db, &section_id, &agent_id).map_err(err)
}

/// 设 / 清领队（`lead_id = None` ⇒ 清空）。返回改完的整个部门。
#[tauri::command]
pub fn board_set_lead(
    db: State<'_, TodoDb>,
    section_id: String,
    lead_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let v = board::set_lead(db, &section_id, lead_id.as_deref()).map_err(err)?;
    to_json(v)
}

// ───────────────────── 读板 ─────────────────────

/// 一块板的全部内容：`{ section, charters, notices, proposes }`。
#[tauri::command]
pub fn board_get_board(
    db: State<'_, TodoDb>,
    section_id: String,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    to_json(board::board(db, &section_id).map_err(err)?)
}

/// 一条帖子 + 它的 reply（`{ post, replies }`）。别的部门的 id ⇒ `null`（V10）。
#[tauri::command]
pub fn board_read_post(
    db: State<'_, TodoDb>,
    section_id: String,
    post_id: String,
) -> Result<Option<serde_json::Value>, String> {
    let db = db.get()?;
    match board::read_post(db, &section_id, &post_id).map_err(err)? {
        Some(t) => Ok(Some(to_json(t)?)),
        None => Ok(None),
    }
}

// ───────────────────── 写帖 / 回复 / 拍板 ─────────────────────

/// 用户发一条帖（charter / notice / propose —— 也可 `kind = "reply"` 带 `reply_to`）。
///
/// ⚠️ 作者**写死 [`Author::user`]** —— 这条 IPC 的调用方只有人类界面。
#[tauri::command]
pub fn board_create_post(
    db_state: State<'_, TodoDb>,
    input: BoardPostInput,
) -> Result<serde_json::Value, String> {
    let db = db_state.get()?;
    let author = Author::user();
    let post = board::create_post(db, &input, &author).map_err(err)?;
    // ⭐ 跟 agent 工具走**同一份**出站规则（`board_notify`）：正文里 @ 到谁就叫醒谁。
    let notifier = legion_ides::board_notify::BoardNotify::new(db_state.arc()?);
    let _ = notifier.notify_post(&author, &post);
    to_json(post)
}

/// 用户回一条 propose。
#[tauri::command]
pub fn board_reply(
    db_state: State<'_, TodoDb>,
    section_id: String,
    post_id: String,
    body: String,
) -> Result<serde_json::Value, String> {
    let db = db_state.get()?;
    let author = Author::user();
    let post = board::reply(db, &section_id, &post_id, &body, &author).map_err(err)?;
    // ⭐ 正文里 @ 了谁 ⇒ 同一份 `board_notify` 发传呼（跟 agent 的 reply 工具一致）。
    let notifier = legion_ides::board_notify::BoardNotify::new(db_state.arc()?);
    let _ = notifier.notify_reply(&author, &post);
    to_json(post)
}

/// 拍板一条 propose：`state` = `accepted` / `rejected` / `withdrawn`。
///
/// `accepted` 自动建一条 pending 待办（`outcome` 可选自由文本）；`rejected` 要带
/// `reason`；`section_id` 是 V10 的部门隔离 filter；已拍过板的不能再拍 —— 校验全在
/// core。
///
/// ⭐ P5：拍板落成一条**回复** —— `label` 是回复前缀的标签（i18n：界面传
/// `t().board.accept / reject / withdraw`；正文 = `[label]` + outcome/reason）。
///
/// ⚠️ 拍板人写死 `"user"`（同 [`Author::user`] 那条判据：身份从入口来）。
#[tauri::command]
pub fn board_decide(
    db: State<'_, TodoDb>,
    section_id: String,
    post_id: String,
    state: PostState,
    outcome: Option<String>,
    reason: Option<String>,
    label: String,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let post = board::decide(
        db,
        &section_id,
        &post_id,
        board::Decision {
            state,
            outcome: outcome.as_deref(),
            reason: reason.as_deref(),
            decided_by: "user",
            label: &label,
        },
    )
    .map_err(err)?;
    to_json(post)
}

/// 改一条公告 —— **版本 +1**；叫醒规则跟发帖同一套（正文 `@` 到谁就叫醒谁），
/// 但**只叫醒新加进来的 @** —— 老正文里已经有过的不再吵一遍。
#[tauri::command]
pub fn board_edit_notice(
    db_state: State<'_, TodoDb>,
    section_id: String,
    post_id: String,
    input: NoticeEditInput,
) -> Result<serde_json::Value, String> {
    let db = db_state.get()?;
    // 改之前先记下旧正文（给「只叫醒新的 @」对着比）
    let old_body = board::post(db, &section_id, &post_id)
        .map_err(err)?
        .map(|p| p.body)
        .unwrap_or_default();
    let post = board::edit_notice(db, &section_id, &post_id, &input).map_err(err)?;
    let author = Author::user();
    let notifier = legion_ides::board_notify::BoardNotify::new(db_state.arc()?);
    let _ = notifier.notify_post_edit(&author, &old_body, &post);
    to_json(post)
}

/// **硬删**一条公告（没有废纸篓）。
#[tauri::command]
pub fn board_delete_notice(
    db: State<'_, TodoDb>,
    section_id: String,
    post_id: String,
) -> Result<bool, String> {
    let db = db.get()?;
    board::delete_notice(db, &section_id, &post_id).map_err(err)
}

/// **硬删**一条 propose（连同它的回复；自动建的待办不动）。
#[tauri::command]
pub fn board_delete_propose(
    db: State<'_, TodoDb>,
    section_id: String,
    post_id: String,
) -> Result<bool, String> {
    let db = db.get()?;
    board::delete_propose(db, &section_id, &post_id).map_err(err)
}
