//! ⭐ **MCP 订阅源列表**（`~/.legion/registries.toml`）—— issue #355 / P2。
//!
//! # 它回答什么问题
//!
//! 「**从哪几处找可装的 MCP server**」—— 只此一件。
//!
//! | 问题 | 谁答 |
//! |---|---|
//! | 有哪些可装的 | Hub（拉 registry） |
//! | 这台机器上装了哪些 | `~/.legion/mcp/*.toml`（真值） |
//! | **从哪拉** | **本模块** |
//!
//! ⚠️ **本模块不拉网络**。它只管「源的清单」—— 拉取归前端 `HubSource`
//! （CORS 实测全开，2026-11-10），归一化归 `lib/mcp/hub/normalize.ts`。
//! 判据：**清单是用户资产，拉取是可重试的 IO**。两者生命周期不同，
//! 混一起就会变成「网络慢一下把用户的源列表搞坏」。
//!
//! # ⚠️⚠️ `secret_ref` 只存名字，绝不存值
//!
//! ```toml
//! [[registries]]
//! id = "corp"
//! name = "公司内网"
//! url = "https://registry.corp.internal/v0/servers"
//! secret_ref = "corp-registry"   # ← 只有名字
//! ```
//!
//! 真值住在 `~/.legion/secrets/corp-registry`（权限 600，见 [`crate::secrets`]）。
//! 理由跟 `${secret:名字}` 完全一样（2026-11-10 定）：
//! **这个文件会被贴进 issue、发给同事、提交进 git** —— 顺手就漏了。
//!
//! ⇒ 判据：**配置可以到处飞，真值只留在原地。**
//! 这里多一条结构性保证：`Registry` 类型里**根本没有能装真值的字段**
//! （不是"约定不要填"，是**填不进去**）。
//!
//! # ⚠️ `id` 会变成文件名（缓存 `<id>.json`）
//!
//! 所以走 [`crate::mcp::loader`] 的同一套校验（`validate_id`）：
//! ASCII 字母数字 / `-` / `_` / `.`，不许 `.` 开头。
//! 这是**路径穿越防线**，不是洁癖 —— `../../profiles/adai/memory.redb`
//! 能读到任意文件、也能写到任意文件。
//!
//! # ⚠️ 顺序 = 用户排的顺序
//!
//! 用 `Vec` 不用 `BTreeMap`：界面要按用户排的显示（将来支持拖拽排序时，
//! map 的键序会把顺序吃掉）。判据：**这是列表，不是索引。**

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::Roots;

/// 文件名（住 `~/.legion/`，跟 `hotkeys.json` / `preferences.json` 同级）。
pub const FILE_NAME: &str = "registries.toml";

/// 2026-12-16 下线的社区官方源的地址 —— 只在迁移老清单时用来认它。
const LEGACY_COMMUNITY_URL: &str = "https://registry.modelcontextprotocol.io/v0/servers";

/// 一个订阅源。
///
/// ⚠️ **没有任何字段能装凭据** —— `secret_ref` 是名字，不是值。见模块文档。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Registry {
    /// 稳定 id（落盘键 / 缓存文件名）——
    /// 如 `"builtin"` / `"official"` / 用户自取。
    ///
    /// ⚠️ **它是 id，不是显示名**：改 id 等于换一个源（缓存对不上）。
    /// 显示名走 [`Self::name`]（可以中文、可以改）。
    pub id: String,
    /// 显示名。⚠️ 允许中文 / 空格（它不上磁盘路径）。
    pub name: String,
    /// 拉取地址。`None` = 内置源（自营 registry 地址**不落盘**，前端用内置常量解析）。
    pub url: Option<String>,
    /// 用户在订阅视图里关掉它 —— **不删**（关掉还能再开，删了就没了）。
    ///
    /// ⚠️ 缺省 `true`：`#[serde(default)]` 在 `bool` 上是 `false`，
    /// 所以这里必须显式给默认值函数，否则**老文件里没写这个字段的源会全部变禁用**。
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// ⚠️ **secret 的「名字」**（对应 `~/.legion/secrets/<名字>`），**不是值**。
    ///
    /// 内网 registry 要 token 时用。`None` = 不需要认证。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_ref: Option<String>,
    /// 上次成功拉取的 unix 秒。`None` = 从没拉过。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_fetched_at: Option<i64>,
    /// 上次失败的**人话原因**（原样给用户看）。`None` = 没失败过。
    ///
    /// ⚠️ 它跟 `last_fetched_at` **不是二选一**：可能「昨天成功过，今天挂了」
    /// ⇒ 两个都有值。界面要能同时说「显示的是昨天 18:20 的缓存」+「刚才 401 了」。
    /// 这是 `docs/design/README.md` 里立的判据：
    /// **状态陈旧的「假成功」比明确失败更危险。**
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// `enabled` 的默认值 —— **缺省开着**。
///
/// ⚠️ 必须是独立函数：`#[serde(default = "...")]` 只认路径。
/// （同 `domain::mcp::enabled_by_default` 的手法。）
fn enabled_by_default() -> bool {
    true
}

impl Registry {
    /// 内置精选源 —— dgc 自营 MCP registry（issue #1573）。
    ///
    /// ⚠️ **`url` 是 `None`（故意不落盘、不过 IPC、不上屏）**：
    /// 自营 registry 的地址**不暴露**（煊 2026-12-16：会被人拿去攻击）。
    /// 地址只在构建期从环境变量 `VITE_DGC_MCP_REGISTRY_URL`（Gitea 仓库变量
    /// `DGC_MCP_REGISTRY_URL`）注进前端（`hub/official-source.ts` 的 `dgcRegistryUrl()`），
    /// 源码里也没有字面量；前端见到 `id == "builtin" && url == null` 时自己拼出 baseUrl。
    ///
    /// ⇒ `registries.toml` 里写不出它、`listMcpRegistries` 返回 `null`、
    /// 订阅页也不显示它。用户删不掉这个源（id 固定 `builtin`）。
    pub fn builtin() -> Self {
        Self {
            id: "builtin".to_string(),
            name: "精选".to_string(),
            url: None,
            enabled: true,
            secret_ref: None,
            last_fetched_at: None,
            last_error: None,
        }
    }
}

/// `registries.toml` 的整体形状。
///
/// ⚠️ 用 `Vec` 不用 map：**顺序是用户排的**，见模块文档。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RegistryList {
    /// 源列表。
    ///
    /// ⚠️ `default` + `flatten`：将来加新顶层字段时，旧版本读到新文件
    /// **不会把它删掉**（写回时原样带出去）。同 `preferences.rs` 的手法。
    #[serde(default, rename = "registries")]
    pub registries: Vec<Registry>,
    /// 本版本不认识的顶层字段 —— 原样保留。
    #[serde(flatten)]
    pub unknown: std::collections::BTreeMap<String, toml::Value>,
}

/// 完整路径（`<data_root>/registries.toml`）。
pub fn path(data_root: &Path) -> PathBuf {
    data_root.join(FILE_NAME)
}

/// 读订阅源。
///
/// # 返回
///
/// - `Ok(None)` —— 文件不存在 / 空文件 ⇒ **用户从没配过**，调用方给默认值
///   （[`default_list`]）。
/// - `Ok(Some(v))` —— 读到了（可能是空列表 —— 那表示用户**真的删光了**）。
/// - `Err(e)` —— 真出错（权限 / TOML 坏了）。
///
/// ⚠️ **"没配过" 和 "配成空的" 必须分开**：前者要给默认清单（dgc 自营内置源），
/// 后者要尊重用户「我全都不要」。合并成一个 `Vec::new()` 就会
/// **每次启动都把用户删掉的源又冒出来**。
pub fn load(data_root: &Path) -> Result<Option<RegistryList>, String> {
    let p = path(data_root);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读 {} 失败：{e}", p.display())),
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    let mut list: RegistryList =
        toml::from_str(&text).map_err(|e| format!("{} 不是合法 TOML：{e}", p.display()))?;

    // 老版本的默认清单（builtin 无 url + official 社区源）自动升级到现在的形状。
    upgrade_legacy(&mut list);

    // ⚠️ 校验放在**读的时候**，不是写的时候 —— 文件可能被人手改。
    //    同 loader 的判据：「从 wire / 磁盘上来的一切必须过一道闸」。
    for r in &list.registries {
        validate(r)?;
    }
    // 重名 = 缓存文件名冲突 ⇒ **拒绝**，不是静默取最后一个。
    // 静默的行为是「A 的缓存被 B 覆盖」，而用户以为自己有两个源。
    if let Some(dup) = first_duplicate(&list.registries) {
        return Err(format!(
            "{} 里有重复的源 id {dup:?} —— id 会变成缓存文件名，重名会让两个源互相覆盖",
            p.display()
        ));
    }
    // `unknown` 只是"留着写回去"，校验时不需要它参与
    Ok(Some(list))
}

/// 写订阅源（**原子写**：先 `.tmp` 再 `rename`）。
///
/// ⚠️ 原子写的理由同 `prefs::save_json`：写到一半被杀 ⇒ 用户拿到截断的 TOML
/// ⇒ 下次启动整份源列表全丢。这个文件小但**改得不算少**（每次拉取成功都要
/// 更新 `lastFetchedAt`），窗口真实存在。
///
/// ⚠️ **写之前也校验** —— 不能把非法 id 落盘（它下一秒就要变成文件名）。
pub fn save(data_root: &Path, list: &RegistryList) -> Result<(), String> {
    for r in &list.registries {
        validate(r)?;
    }
    if let Some(dup) = first_duplicate(&list.registries) {
        return Err(format!("源 id {dup:?} 重复（id 会变成缓存文件名）"));
    }

    let p = path(data_root);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建目录 {} 失败：{e}", dir.display()))?;
    }
    let text = toml::to_string_pretty(list).map_err(|e| format!("序列化失败：{e}"))?;

    let tmp = {
        let mut s = p.clone().into_os_string();
        s.push(".tmp");
        PathBuf::from(s)
    };
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
    std::fs::rename(&tmp, &p).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("替换 {} 失败：{e}", p.display())
    })?;
    Ok(())
}

/// 默认清单（文件不存在时用）—— 只有内置精选（dgc 自营 registry）。
///
/// ⚠️ 只有**第一次**给这一条。用户删掉之后就不再塞回来
/// （见 [`load`] 的「没配过 vs 配成空的」）。
pub fn default_list() -> RegistryList {
    RegistryList {
        registries: vec![Registry::builtin()],
        unknown: Default::default(),
    }
}

/// 老版本默认清单的读时升级（幂等；只在内存里改，不落盘 —— 下一次 `save` 自然写稳）。
///
/// 2026-12-16 的两件事：
/// 1. `official`（社区 `registry.modelcontextprotocol.io`）**下线** ⇒ 删掉。
///    只认「id + 原 URL」都对得上的那条；用户自己造的别的源不碰。
/// 2. `builtin` 的地址**不许落盘**（自营 registry 地址不暴露，煊 2026-12-16）
///    ⇒ 万一盘上写了（早期版本 / 手改），清回 `None`。
///
/// ⚠️ 不改「用户真的删光了」的语义：空清单还是空清单。
pub fn upgrade_legacy(list: &mut RegistryList) {
    list.registries
        .retain(|r| !(r.id == "official" && r.url.as_deref() == Some(LEGACY_COMMUNITY_URL)));
    for r in &mut list.registries {
        if r.id == "builtin" && r.url.is_some() {
            r.url = None;
        }
    }
}

/// 校验一个源 —— id 合法 + url 非空（有 url 时）。
pub fn validate(r: &Registry) -> Result<(), String> {
    // ⚠️ 复用 loader 的同一份规则（它会变成文件名 ⇒ 路径穿越防线）
    crate::mcp::loader::validate_id(&r.id).map_err(|e| format!("源 id 不合法：{e}"))?;
    if r.name.trim().is_empty() {
        return Err(format!("源 {:?} 的 name 是空的", r.id));
    }
    if let Some(u) = &r.url {
        if u.trim().is_empty() {
            return Err(format!(
                "源 {:?} 的 url 是空字符串 —— 内置源要写成**不写 url**，不是写空串",
                r.id
            ));
        }
    }
    // ⚠️ `secret_ref` 是**名字**（会拼成 `~/.legion/secrets/<名字>`）⇒ 同一道防线
    if let Some(s) = &r.secret_ref {
        crate::secrets::validate_name(s).map_err(|e| {
            format!(
                "源 {:?} 的 secretRef 不合法（它是 secrets/ 下的文件名）：{e}",
                r.id
            )
        })?;
    }
    Ok(())
}

/// 第一个重复的 id（`None` = 没重复）。
fn first_duplicate(list: &[Registry]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    for r in list {
        if !seen.insert(r.id.as_str()) {
            return Some(r.id.clone());
        }
    }
    None
}

/// `~/.legion/registries.toml` —— 便捷版（走 [`Roots::detect`]）。
///
/// ⚠️ 跟 `secrets::dir()` 同一个纪律：`load/save` 收**数据根**，
/// 这一层才去探环境 —— 测试永远打纯函数，不碰用户真实数据。
pub fn load_default() -> Result<Option<RegistryList>, String> {
    load(Roots::detect().data())
}

/// 同上，写。
pub fn save_default(list: &RegistryList) -> Result<(), String> {
    save(Roots::detect().data(), list)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⚠️ `TempDir` 的随机后缀保证唯一性（#319 那条教训：别靠 tag 防撞）
    fn tmp(tag: &str) -> tempfile::TempDir {
        tempfile::TempDir::with_prefix(format!("legion-registries-{tag}-")).expect("建测试目录")
    }

    /// 默认清单（dgc 内置源）+ 一条自定义源 —— 测「顺序 + 多源」。
    fn two() -> RegistryList {
        let mut list = default_list();
        list.registries.push(Registry {
            id: "corp".to_string(),
            name: "公司内网".to_string(),
            url: Some("https://registry.corp.internal/v0/servers".to_string()),
            enabled: true,
            secret_ref: None,
            last_fetched_at: None,
            last_error: None,
        });
        list
    }

    #[test]
    fn 没有文件时返回_none_而不是空列表() {
        let d = tmp("missing");
        assert_eq!(load(d.path()), Ok(None));
    }

    #[test]
    fn 空文件当成没配过() {
        let d = tmp("empty");
        std::fs::write(path(d.path()), "  \n\t").unwrap();
        assert_eq!(load(d.path()), Ok(None));
    }

    #[test]
    fn 往返_保留顺序和所有字段() {
        let d = tmp("roundtrip");
        let mut list = two();
        list.registries[1].last_fetched_at = Some(1_700_000_000);
        list.registries[1].last_error = Some("HTTP 401".into());
        list.registries[0].enabled = false;
        save(d.path(), &list).unwrap();

        let back = load(d.path()).unwrap().unwrap();
        assert_eq!(back.registries, list.registries);
        // 顺序真的保住了（不是 set 语义）
        assert_eq!(back.registries[0].id, "builtin");
        assert_eq!(back.registries[1].id, "corp");
    }

    #[test]
    fn 默认清单只有一条内置源_且地址不落盘() {
        let l = default_list();
        assert_eq!(
            l.registries.len(),
            1,
            "社区 official 下线了，默认只剩内置源"
        );
        assert_eq!(l.registries[0].id, "builtin");
        assert_eq!(
            l.registries[0].url, None,
            "自营 registry 地址不暴露 —— url 要是 None"
        );
    }

    #[test]
    fn 老默认清单读时升级_删社区源_并清掉内置源地址() {
        let d = tmp("legacy");
        std::fs::write(
            path(d.path()),
            "[[registries]]\nid = \"builtin\"\nname = \"精选\"\nenabled = true\n\n\
             [[registries]]\nid = \"official\"\nname = \"官方 MCP Registry\"\n\
             url = \"https://registry.modelcontextprotocol.io/v0/servers\"\n\
             enabled = true\nlastFetchedAt = 1797383584\n\n\
             [[registries]]\nid = \"corp\"\nname = \"公司内网\"\n\
             url = \"https://registry.corp.internal/v0/servers\"\n",
        )
        .unwrap();
        let got = load(d.path()).unwrap().unwrap();
        let ids: Vec<&str> = got.registries.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["builtin", "corp"],
            "社区 official 该被删，自定义源不碰"
        );
        assert_eq!(got.registries[0].url, None, "内置源地址不落盘");
        // 读时升级是幂等的：再 save 再 read 一个样
        save(d.path(), &got).unwrap();
        assert_eq!(load(d.path()).unwrap().unwrap().registries, got.registries);
    }

    #[test]
    fn 盘上被写了内置源地址也清回来() {
        let d = tmp("builtin-url");
        std::fs::write(
            path(d.path()),
            "[[registries]]\nid = \"builtin\"\nname = \"精选\"\n\
             url = \"https://registry.example.com/v0.1/servers\"\n",
        )
        .unwrap();
        let got = load(d.path()).unwrap().unwrap();
        assert_eq!(
            got.registries[0].url, None,
            "内置源地址不许落盘 —— 读回来要清掉"
        );
    }

    #[test]
    fn 自己造的_official_id_但_url_不同_不被删() {
        let d = tmp("custom-official");
        std::fs::write(
            path(d.path()),
            "[[registries]]\nid = \"official\"\nname = \"自建\"\n\
             url = \"https://registry.example.com/v0/servers\"\n",
        )
        .unwrap();
        let got = load(d.path()).unwrap().unwrap();
        assert_eq!(got.registries.len(), 1);
        assert_eq!(
            got.registries[0].url.as_deref(),
            Some("https://registry.example.com/v0/servers")
        );
    }

    #[test]
    fn 配成空列表_不是没配过() {
        // ⚠️ 这条是「用户删光了源」—— 不该被默认值盖回来
        let d = tmp("emptylist");
        let list = RegistryList::default();
        save(d.path(), &list).unwrap();
        let back = load(d.path()).unwrap();
        assert_eq!(back, Some(list.clone()));
        assert_eq!(back.unwrap().registries.len(), 0);
    }

    #[test]
    fn 缺省_enabled_是_true_不写这个字段也是开的() {
        let d = tmp("default-enabled");
        // 手写一份**没有 enabled 字段**的 toml（老文件 / 手改）
        std::fs::write(
            path(d.path()),
            "[[registries]]\nid = \"corp\"\nname = \"内网\"\nurl = \"https://x/v0/servers\"\n",
        )
        .unwrap();
        let got = load(d.path()).unwrap().unwrap();
        assert!(
            got.registries[0].enabled,
            "缺省必须是开着 —— 否则老文件里的源全变禁用"
        );
    }

    #[test]
    fn 坏_toml_如实报错() {
        let d = tmp("bad");
        std::fs::write(path(d.path()), "[[registries]\nid = ").unwrap();
        let e = load(d.path()).unwrap_err();
        assert!(e.contains("不是合法 TOML"), "实际：{e}");
    }

    #[test]
    fn 路径穿越的_id_被拦() {
        let d = tmp("traversal");
        let bad = RegistryList {
            registries: vec![Registry {
                id: "../../profiles/adai/memory".into(),
                name: "evil".into(),
                url: Some("https://x".into()),
                enabled: true,
                secret_ref: None,
                last_fetched_at: None,
                last_error: None,
            }],
            unknown: Default::default(),
        };
        // 写也拦、读也拦（两个方向都要 —— 文件可能被人手改）
        assert!(save(d.path(), &bad).unwrap_err().contains("不合法"));
        std::fs::write(
            path(d.path()),
            "[[registries]]\nid = \"../../profiles/adai/memory\"\nname = \"evil\"\n",
        )
        .unwrap();
        assert!(load(d.path()).unwrap_err().contains("不合法"));
    }

    #[test]
    fn 上盘的文件里没有真值_只有名字() {
        let d = tmp("secret");
        let list = RegistryList {
            registries: vec![Registry {
                id: "corp".into(),
                name: "内网".into(),
                url: Some("https://registry.corp.internal/v0/servers".into()),
                enabled: true,
                secret_ref: Some("corp-registry".into()),
                last_fetched_at: None,
                last_error: None,
            }],
            unknown: Default::default(),
        };
        save(d.path(), &list).unwrap();
        let raw = std::fs::read_to_string(path(d.path())).unwrap();
        assert!(raw.contains("secretRef = \"corp-registry\""));
        // ⚠️ 判据：文件里出现的只能是**名字**。这条测试挡的是
        //    "将来有人加一个 `token` 字段" —— 那时的 diff 必须让它红。
        for forbidden in ["token", "password", "apiKey", "api_key"] {
            assert!(
                !raw.to_lowercase().contains(forbidden),
                "registries.toml 里不该出现 {forbidden:?}：\n{raw}"
            );
        }
    }

    #[test]
    fn 重名_id_被拒_不静默覆盖() {
        let d = tmp("dup");
        let mut list = two();
        let mut again = Registry::builtin();
        again.name = "另一个内置".into();
        list.registries.push(again);
        let e = save(d.path(), &list).unwrap_err();
        assert!(e.contains("重复"), "实际：{e}");
    }

    #[test]
    fn 空_url_被拒_内置源应该不写_url() {
        let d = tmp("empty-url");
        let list = RegistryList {
            registries: vec![Registry {
                id: "builtin".into(),
                name: "精选".into(),
                url: Some("   ".into()), // ← 手改的典型错误
                enabled: true,
                secret_ref: None,
                last_fetched_at: None,
                last_error: None,
            }],
            unknown: Default::default(),
        };
        let e = save(d.path(), &list).unwrap_err();
        assert!(e.contains("url 是空字符串"), "实际：{e}");
    }

    #[test]
    fn secret_ref_是名字_也会被路径穿越防线拦() {
        let d = tmp("bad-secret-ref");
        let list = RegistryList {
            registries: vec![Registry {
                id: "corp".into(),
                name: "内网".into(),
                url: Some("https://x".into()),
                enabled: true,
                secret_ref: Some("../profiles/adai/memory".into()),
                last_fetched_at: None,
                last_error: None,
            }],
            unknown: Default::default(),
        };
        let e = save(d.path(), &list).unwrap_err();
        assert!(e.contains("secretRef 不合法"), "实际：{e}");
    }

    #[test]
    fn 不认识的顶层字段写回时保留() {
        // 判据：用户可能在两个版本间来回切，不能因为一次读写就丢字段
        let d = tmp("forward-compat");
        std::fs::write(
            path(d.path()),
            "futureThing = \"x\"\n[[registries]]\nid = \"builtin\"\nname = \"精选\"\n",
        )
        .unwrap();
        let list = load(d.path()).unwrap().unwrap();
        save(d.path(), &list).unwrap();
        let raw = std::fs::read_to_string(path(d.path())).unwrap();
        assert!(raw.contains("futureThing"), "未知字段被吃掉了：\n{raw}");
    }

    #[test]
    fn 原子写不留_tmp_残骸() {
        let d = tmp("atomic");
        save(d.path(), &two()).unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "留了 tmp：{leftovers:?}");
    }
}
