//! ⭐ **首次运行 seed 一个「总管」伙伴**（2026-12-22）—— 新装用户不用先自己建第一个 agent。
//!
//! # 为什么在「首次启动」做，而不是在安装包里
//!
//! `~/.legion` 是**按用户**的（`Roots::detect` 认 `LEGION_HOME` / `USERPROFILE`），
//! 而 MSI / deb 安装包是机器级的 —— 安装器不知道要写给哪个用户（提权安装时
//! 更是写给管理员）。所以「安装时 seed」落成**应用第一次启动时 seed**：
//! 不依赖安装器、Windows / macOS / Linux 同一条路、卸载重装也不会重复（见下）。
//!
//! # 什么时候才 seed（判据）
//!
//! **一个档案都没有**（在编 0 + 已移除 0）才 seed。这只是 [`should_seed_default_chief`]。
//!
//! - 已有任何 agent（老用户升级）⇒ 不 seed、什么都不碰（不会多出一个陌生的总管）。
//! - seed 过一次之后 ⇒ 已经有档案 ⇒ 永远不会再 seed（**不用额外的一标记文件**）。
//!   ⚠️ 而且总管不能被删（`agent_admin::delete_profile` 拦），所以「用户把总管删了
//!   下次启动又冒出来」这条路在结构上不存在。
//!
//! # 建出来的是什么
//!
//! - id = [`DEFAULT_CHIEF_ID`]（`chief`），昵称 = [`DEFAULT_CHIEF_NICKNAME`]（`总管`）——
//!   跟新建表单一样：四轴不预设、头像不预设（兜底首字「总」）、评价空。
//! - **组织里没有总管 ⇒ 它就是总管**（`ensure_chief_after_create`，沿用 #1102 的
//!   「第一个创建的 agent 就是总管」）。
//! - **模型**：有 `available-models` 缓存就填平台默认（`pick_default_model`）；
//!   **没有就留空** —— 首次安装的这一刻用户还没登录、没有清单可读。
//!   留空是合法状态：登录成功后 `auth_cmds::migrate_missing_models` 会把
//!   「缺 model 的 profile」补上平台默认模型 + dgc provider（#649 的老路，同一段）。
//!   所以「先 seed、后登录」不会让总管发不出消息。
//! - ⚠️ 走 `model_cmds::apply_agent_write` 而不是裸 `store.create`（#654）：
//!   写盘 + 重载路由表是一条链，漏了后半段「新建的 agent 立刻发不出消息」。

use legion_core::{FsProfileStore, ProfileStore, Roots};

/// seed 出来的总管 id —— JSON 里 `chief_of_staff` 写的也是它。
pub(crate) const DEFAULT_CHIEF_ID: &str = "chief";

/// seed 出来的总管昵称。
pub(crate) const DEFAULT_CHIEF_NICKNAME: &str = "总管";

/// ⭐ 判据本体：**一个档案都没有才 seed**。
///
/// 纯函数，测试直接喂数（在编数 / 已移除数）。
pub(crate) const fn should_seed_default_chief(active: usize, disabled: usize) -> bool {
    active == 0 && disabled == 0
}

/// 给 seed 的总管挑模型 —— 有缓存用平台默认，没有就留空（等登录后 migate 补）。
///
/// 抽出来好测：缓存是 `Option`，不该为了单测去造一份全局路径。
fn seed_model(data_root: &std::path::Path) -> (Option<String>, Option<String>) {
    let cached = match crate::model_refresh::load_cached(data_root) {
        Ok(Some(c)) => c,
        Ok(None) => return (None, None),
        Err(e) => {
            eprintln!("[seed] ⚠️ 读模型清单缓存失败（{e}）⇒ 总管先不填模型，登录后会补");
            return (None, None);
        }
    };
    match crate::model_refresh::pick_default_model(&cached.models) {
        Some(def) => (
            Some(def),
            Some(legion_core::providers::DGC_PROVIDER_ID.to_string()),
        ),
        None => (None, None),
    }
}

/// 首次启动的入口（`main.rs` 的 `setup` 里调一次，在窗口建出来之前）。
///
/// 不返回错误：seed 失败不该挡住启动 —— 记一条日志，下次启动再试。
pub(crate) fn seed_on_startup() {
    let roots = Roots::detect();
    match ensure_default_chief(&roots) {
        Ok(Some(p)) => eprintln!(
            "[seed] ⭐ 首次运行：已 seed 总管 {}（id={}，model={:?}）",
            p.nickname.as_deref().unwrap_or("?"),
            p.id,
            p.model
        ),
        Ok(None) => {}
        Err(e) => eprintln!("[seed] ⚠️ 首次运行 seed 总管失败（不影响启动，下次启动再试）：{e}"),
    }
}

/// 判据 + 建人。返回 `Some(profile)` = 这次真 seed 了一个；`None` = 不需要。
pub(crate) fn ensure_default_chief(
    roots: &Roots,
) -> Result<Option<legion_core::AgentProfile>, String> {
    let store = FsProfileStore::new(roots.profiles());
    let active = store.list().map_err(|e| e.to_string())?.len();
    let disabled = store.list_disabled().map_err(|e| e.to_string())?.len();
    if !should_seed_default_chief(active, disabled) {
        return Ok(None);
    }

    let (model, provider) = seed_model(roots.data());
    let created = crate::model_cmds::apply_agent_write(roots, |store| {
        store
            .create(
                DEFAULT_CHIEF_ID,
                DEFAULT_CHIEF_NICKNAME,
                None,
                model,
                provider,
                None,
            )
            .map_err(|e| e.to_string())
    })?;

    // ⭐ 组织里没有总管 ⇒ 它顶上（#1102 同一条；已有总管就不动）。
    crate::org_cmds::ensure_chief_after_create(DEFAULT_CHIEF_ID);

    Ok(Some(created))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 空档案才_seed() {
        assert!(should_seed_default_chief(0, 0));
    }

    #[test]
    fn 有在编的人就不_seed() {
        assert!(!should_seed_default_chief(1, 0));
        assert!(!should_seed_default_chief(3, 0));
    }

    #[test]
    fn 有已移除的人也不_seed() {
        assert!(!should_seed_default_chief(0, 1));
        assert!(!should_seed_default_chief(1, 1));
    }

    #[test]
    fn 默认总管_id_合法且不是保留名() {
        // 跟 FsProfileStore::validate_id 同一套：小写字母、2–24、非 Windows 保留名
        assert!(DEFAULT_CHIEF_ID.len() >= 2 && DEFAULT_CHIEF_ID.len() <= 24);
        assert!(DEFAULT_CHIEF_ID
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'));
        assert!(!DEFAULT_CHIEF_NICKNAME.trim().is_empty());
        // 昵称上限 12 码点（跟新建表单同一判据）
        assert!(DEFAULT_CHIEF_NICKNAME.chars().count() <= 12);
    }

    #[test]
    fn 没有缓存时模型留空_不编默认() {
        let dir = tempfile::TempDir::with_prefix("legion-seed-model-").expect("temp dir");
        assert_eq!(seed_model(dir.path()), (None, None));
    }
}
