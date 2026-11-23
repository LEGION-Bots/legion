//! `/` 技能补全面板的 IPC（#4 阶段 2）—— **只做一行转发**。
//!
//! ## ⚠️ 这里没有逻辑，逻辑全在 `legion_core::skill_catalog`
//!
//! `AGENTS.md` §3「壳归壳」：壳里不许写业务逻辑 / 路径解析。而这条命令要做的事
//! （扫目录、排序、把目录名拼成 `SKILL.md` 路径）**全是逻辑** —— 所以它在 core。
//!
//! 住在 core 还多两个好处：
//! - 能单测（`cargo test -p legion-core skill_catalog`，不用编 tauri）
//! - 能跑 example 探针拿**真 43 本 skill** 跑一遍（`examples/skill_listing.rs`）

use crate::PlatformState;
use legion_core::skill_catalog::SkillCatalog;

/// 这台机器上有哪些 skill（`/` 补全面板用）。
///
/// 根走 [`legion_core::paths::Roots::skills`] —— **路径布局只认 `paths.rs` 一处**
/// （手拼 `data_root.join("skills")` 在换根那天会漏掉这里，而漏了不报错：
/// 目录不存在 ⇒ 静默返回空清单，面板看起来只是「一本都没有」）。
///
/// ⚠️ 空清单**不是错误**（新机器一本都没装），所以返回 `Ok` 而不是 `Err`。
#[tauri::command]
pub fn list_skills(state: tauri::State<'_, PlatformState>) -> Result<SkillCatalog, String> {
    Ok(legion_core::skill_catalog::catalog_at(
        &state.roots.skills(),
    ))
}
