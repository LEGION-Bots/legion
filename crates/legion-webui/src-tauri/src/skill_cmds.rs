//! `/` 补全面板的 skill 清单（IPC `list_skills`）。
//!
//! ## ⚠️ 这里**不许再拼根**
//!
//! 以前这个函数自己写了一段 `vec![SkillRoot::primary]` + `push(ecosystem)`，
//! 而感知块那边（`legion-ides::assembly::install_sensing`）另有一份一模一样的。
//! 注释当时提醒「两边本数对不上就是 bug」—— 但没有任何机制保证。
//!
//! 现在只有一个来源：[`PlatformState`] 里那份
//! [`legion_core::skill_shelf::SkillShelf`]，由 `main.rs` 构造一次，
//! 感知侧和这里用的是**同一个值**。

use crate::PlatformState;

/// 这台机器上有哪些 skill（`/` 补全面板用）。
///
/// ⚠️ 返回的形状跟感知块不同（这里带每本的 `SKILL.md` 绝对路径，面板选中后
/// 要插附件卡），但**数据源是同一个** `FsSkillSource` —— 两边本数对不上就是 bug。
///
/// ⚠️ 空清单**不是错误**（新机器一本都没装），所以返回 `Ok` 而不是 `Err`。
#[tauri::command]
pub fn list_skills(
    state: tauri::State<'_, PlatformState>,
) -> Result<legion_core::skill_catalog::SkillCatalog, String> {
    Ok(state.skill_shelf.catalog())
}
