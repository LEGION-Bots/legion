//! ⭐ **首次运行 seed 一个默认伙伴**（2026-12-22）—— 新装用户不用先自己建第一个 agent。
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
//! - 已有任何 agent（老用户升级）⇒ 不 seed、什么都不碰（不会多出一个陌生伙伴）。
//! - seed 过一次之后 ⇒ 已经有档案 ⇒ 永远不会再 seed（**不用额外的标记文件**）。
//!   ⚠️ 而且它是总管，总管不能被删（`agent_admin::delete_profile` 拦），所以
//!   「用户把总管删了下次启动又冒出来」这条路在结构上不存在。
//!
//! # 建出来的是什么
//!
//! - **id = 昵称 = 从 [`SEED_NAME_POOL`] 里随机抽的一个英文名**（2026-12-22 煊定：
//!   别叫「总管」—— 那是角色不是名字，写死中文还得做 i18n；跟新建伙伴表单
//!   同一套「随机英文名、nickname = id」的口径）。
//!   四个轴不预设、头像不预设、评价空 —— 跟新建表单一样。
//!   ⚠️ 池子里的名字本身就合法 id（全小写字母、2–12 位、避开 Windows 保留名）；
//!   seed 的前提是「一个档案都没有」⇒ 池子里任何一个都不会撞名。
//!   ⚠️ 池子跟前端 `agent-name.ts` 的 `AGENT_NAME_POOL` 现在是同一张表的两份
//!   （前端那张在 #1734，当时还没合；合了以后可以收成一份共享数据）。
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

/// 首次 seed 的伙伴名字池 —— 英文人名，按字母序。
///
/// ⚠️ 每个词都必须是合法 id：小写字母/数字、2–24 位、避开 Windows 保留名
/// （单测盯着；昵称上限 12 码点也一起盯）。
/// ⚠️ 跟前端 `crates/legion-webui/src/lib/agent/agent-name.ts` 的 `AGENT_NAME_POOL`
/// 是同一张表（108 个）—— 那边还没合进来，先各留一份；合了再收成单一事实源。
pub(crate) const SEED_NAME_POOL: &[&str] = &[
    "aaron", "alice", "amber", "april", "asher", "austin", "ava", "basil", "bella", "benny",
    "bianca", "blake", "bonnie", "caleb", "carmen", "clara", "cleo", "colin", "cora", "daphne",
    "darius", "declan", "dina", "dora", "eden", "elias", "ellie", "elsa", "ember", "emil", "erin",
    "esther", "ezra", "felix", "fern", "finn", "flora", "gideon", "gina", "greta", "hank",
    "harper", "hazel", "hector", "helen", "hugo", "ines", "iris", "isaac", "ivan", "jade",
    "jasper", "jill", "jonah", "jude", "june", "kai", "kira", "lara", "leo", "leona", "liam",
    "lily", "lina", "lola", "lucas", "lucy", "luna", "mabel", "marco", "maren", "mason", "maya",
    "miles", "milo", "mira", "nadia", "nina", "nora", "olive", "otis", "owen", "paige", "pearl",
    "quinn", "rhea", "rico", "rosa", "ruby", "sadie", "sara", "seth", "silas", "simon", "sofia",
    "sonia", "stella", "tessa", "theo", "toby", "wade", "wendy", "willa", "xander", "yuri", "zara",
    "zeke", "zoe",
];

/// ⭐ 判据本体：**一个档案都没有才 seed**。
///
/// 纯函数，测试直接喂数（在编数 / 已移除数）。
pub(crate) const fn should_seed_default_chief(active: usize, disabled: usize) -> bool {
    active == 0 && disabled == 0
}

/// 从名字池里按下标取一个（`idx >= len` 时回绕）。
///
/// 抽出来是为了让随机那一层薄到不用测：纯函数，测试直接喂下标。
fn name_at(idx: usize) -> &'static str {
    SEED_NAME_POOL[idx % SEED_NAME_POOL.len()]
}

/// 随机抽一个默认名字。
///
/// ⚠️ 取 `u64` 不取 `usize` —— `rand 0.10` 的 `StandardUniform` 没给 `usize` 实现
/// （`random::<usize>()` 编译不过，报的是 trait bound 不满意）。
fn pick_seed_name() -> &'static str {
    let n = SEED_NAME_POOL.len() as u64;
    name_at((rand::random::<u64>() % n) as usize)
}

/// 给 seed 的伙伴挑模型 —— 有缓存用平台默认，没有就留空（等登录后 migrate 补）。
///
/// 抽出来好测：缓存是 `Option`，不该为了单测去造一份全局路径。
fn seed_model(data_root: &std::path::Path) -> (Option<String>, Option<String>) {
    let cached = match crate::model_refresh::load_cached(data_root) {
        Ok(Some(c)) => c,
        Ok(None) => return (None, None),
        Err(e) => {
            eprintln!("[seed] ⚠️ 读模型清单缓存失败（{e}）⇒ 默认伙伴先不填模型，登录后会补");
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
pub(crate) fn seed_on_startup(app: &tauri::AppHandle) {
    let roots = Roots::detect();
    match ensure_default_chief(&roots) {
        Ok(Some(p)) => {
            // ⭐ 跟手动新建的伙伴一样：seed 出来的这位也带一张自己的 todo 列表
            //    （`<名字>的todo`）。失败只 warn，不影响 seed 本身。
            let nickname = p.nickname.as_deref().unwrap_or(&p.id);
            crate::agent_admin::ensure_agent_todo_list(
                Some(app),
                nickname,
                crate::change_events::ChangedBy::System,
            );
            eprintln!(
                "[seed] ⭐ 首次运行：已 seed 默认伙伴 {}（id={}，model={:?}）",
                p.nickname.as_deref().unwrap_or("?"),
                p.id,
                p.model
            )
        }
        Ok(None) => {}
        Err(e) => {
            eprintln!("[seed] ⚠️ 首次运行 seed 默认伙伴失败（不影响启动，下次启动再试）：{e}")
        }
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

    // 新装 = 一个档案都没有 ⇒ 池子里任何一个都不会撞名（nickname = id）。
    let name = pick_seed_name();
    let (model, provider) = seed_model(roots.data());
    let created = crate::model_cmds::apply_agent_write(roots, |store| {
        store
            .create(name, name, None, model, provider, None)
            .map_err(|e| e.to_string())
    })?;

    // ⭐ 组织里没有总管 ⇒ 它顶上（#1102 同一条；已有总管就不动）。
    crate::org_cmds::ensure_chief_after_create(&created.id);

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
    fn 名字池每个词都是合法_id_和昵称() {
        use std::collections::HashSet;
        let reserved = [
            "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7",
            "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
        ];
        let mut seen = HashSet::new();
        for name in SEED_NAME_POOL {
            // 跟 FsProfileStore::validate_id 同一套：小写字母/数字、2–24、非保留名
            assert!((2..=24).contains(&name.len()), "id 长度不对：{name}");
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "不是合法 id：{name}"
            );
            assert!(!reserved.contains(name), "是 Windows 保留名：{name}");
            // 昵称上限 12 码点（跟新建表单同一判据）
            assert!(name.chars().count() <= 12, "昵称太长：{name}");
            assert!(seen.insert(*name), "重名：{name}");
        }
    }

    #[test]
    fn 按下标取名_越界回绕() {
        let n = SEED_NAME_POOL.len();
        assert_eq!(name_at(0), SEED_NAME_POOL[0]);
        assert_eq!(name_at(n), SEED_NAME_POOL[0]);
        assert_eq!(name_at(n + 1), SEED_NAME_POOL[1]);
    }

    #[test]
    fn 随机取的名字一定在池里() {
        for _ in 0..50 {
            let name = pick_seed_name();
            assert!(SEED_NAME_POOL.contains(&name), "不在池里：{name}");
        }
    }

    #[test]
    fn 没有缓存时模型留空_不编默认() {
        let dir = tempfile::TempDir::with_prefix("legion-seed-model-").expect("temp dir");
        assert_eq!(seed_model(dir.path()), (None, None));
    }
}
