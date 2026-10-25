//! `ProfileStore` 的文件系统实现 —— **扫目录发现 agent** + **建房间**。
//!
//! ## 布局（煊拍板）
//!
//! ```text
//! ~/.legion/profiles/
//!   ├── adai/          ← 一个目录 = 一个 agent（房间名 = agent 标识）
//!   │   ├── config.toml    （ides-core 的，legion **不解析**，只递路径）
//!   │   ├── legion.toml    （⭐ legion 自己的：昵称 + 个性底色，见下）
//!   │   └── data/          （它的聊天记录 —— D8 说的"日志"）
//!   ├── er/
//!   └── yue/
//! ```
//!
//! **隔离天然成立** —— 文件系统边界就是房间边界。
//!
//! ## ⚠️ 为什么**不解析 `config.toml`**（煊）
//!
//! > **「能发现就算胜利，config.toml 解析它其实没啥意义。」**
//! > 房间名 = agent 名标识，**不需要做另外的配置解析**。
//!
//! 这条仍然成立。但现在多了 `legion.toml` —— 那个**是 legion 自己的**，
//! 里面是昵称和个性底色，不是"内核配置"。
//!
//! ## ⭐ 为什么另起 `legion.toml` 而不塞进 `config.toml`
//!
//! `config.toml` 是 **ides-core 的文件**，legion 只递路径、不解析
//! （`AgentSpec.config: PathBuf` 的注释写着「legion 不读它，只递过去」）。
//! 塞进去就等于 legion 要开始解析别人的文件，两边 schema 一改就崩。
//!
//! ⭐ 判据：**目录还是那个目录（符合「目录就是配置」），但文件归属不混**
//! —— `config.toml` 是它的，`legion.toml` 是我的。

use std::path::{Path, PathBuf};

use crate::domain::{AgentProfile, Personality, ProfileError};
use crate::ports::ProfileStore;

/// legion 自己的 profile 元数据文件名（**不是** ides-core 的 `config.toml`）
const LEGION_TOML: &str = "legion.toml";

/// 自定义标签的码点上限
const CUSTOM_MAX_CHARS: usize = 5;

/// Windows 保留名 —— 它们是**非法目录名**，创建会失败或行为诡异。
///
/// ⚠️ 这个黑名单必须在**领域层**（不是只在 UI）：
/// 前端能挡一次，但绕过前端的路径（脚本 / 以后的 CLI）也必须挡住。
const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// 从磁盘上扫 agent 的 `ProfileStore`。
pub struct FsProfileStore {
    root: PathBuf,
}

impl FsProfileStore {
    /// 指定 profiles 根目录（**传进来，不写死** —— 好测、好换）。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 读 `legion.toml`。**文件不存在 ⇒ `None`**（老 profile，不是错误）。
    ///
    /// ⚠️ 但**文件存在却读不出/解析失败 ⇒ 报错**，不能静默当成"没有"。
    /// 「没有设定」和「设定坏了」是两件事，后者要让人看见。
    fn read_meta(&self, home: &Path) -> Result<Option<LegionMeta>, ProfileError> {
        let path = home.join(LEGION_TOML);
        if !path.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&path).map_err(|e| ProfileError::BadConfig {
            path: path.clone(),
            source: e.to_string(),
        })?;
        let meta: LegionMeta = toml::from_str(&text).map_err(|e| ProfileError::BadConfig {
            path: path.clone(),
            source: e.to_string(),
        })?;
        Ok(Some(meta))
    }

    /// 校验 id。**格式 + 保留名 + 长度**，跟 `contract.ts` 里那条注释是同一套规则。
    fn validate_id(id: &str) -> Result<(), ProfileError> {
        // 只用 ASCII 小写 + 数字 + 下划线：它是目录名，跨平台安全优先
        if id.len() < 2 {
            return Err(ProfileError::InvalidId("至少 2 个字符".into()));
        }
        if id.len() > 24 {
            return Err(ProfileError::InvalidId("最多 24 个字符".into()));
        }
        if !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            return Err(ProfileError::InvalidId(
                "只能用小写字母、数字、下划线".into(),
            ));
        }
        if RESERVED.contains(&id) {
            return Err(ProfileError::InvalidId(format!("「{id}」是系统保留名")));
        }
        Ok(())
    }
}

/// `legion.toml` 的形状。
///
/// ⚠️ 字段名跟前端 `Personality` 一致（`expressiveness` / `thinking` / …），
/// 免得两边各叫一套、改的时候漏一处。
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct LegionMeta {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    nickname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    personality: Option<Personality>,
}

impl ProfileStore for FsProfileStore {
    fn list(&self) -> Result<Vec<AgentProfile>, ProfileError> {
        // 根目录还不存在 = 一个人都没有 ⇒ 空列表（**不是错误**）
        if !self.root.exists() {
            return Ok(Vec::new());
        }

        let entries = std::fs::read_dir(&self.root).map_err(ProfileError::Root)?;
        let mut out = Vec::new();

        for entry in entries {
            let entry = entry.map_err(|e| ProfileError::Entry {
                path: self.root.clone(),
                source: e,
            })?;
            let path = entry.path();

            // 只认**目录** —— 一个目录 = 一个房间
            let meta = entry.metadata().map_err(|e| ProfileError::Entry {
                path: path.clone(),
                source: e,
            })?;
            if !meta.is_dir() {
                continue;
            }

            // 目录名 = agent 标识（**不解析 config.toml**）
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue; // 名字不是合法 UTF-8，跳过（不崩）
            };
            // 跳过隐藏目录（.DS_Store 这类不会进，但 `.git` 之类要防）
            if name.starts_with('.') {
                continue;
            }

            // ⭐ 昵称 / 个性来自 legion.toml（**没有这个文件就是老 profile**）
            let meta = self.read_meta(&path)?;
            let nickname = meta.as_ref().and_then(|m| m.nickname.clone());
            let personality = meta.and_then(|m| m.personality);

            out.push(AgentProfile {
                id: name.to_string(),
                // 显示名：有昵称用昵称，没有退化成 id
                name: nickname.clone().unwrap_or_else(|| name.to_string()),
                home: path,
                nickname,
                personality,
            });
        }

        // 稳定排序：列表顺序不该随文件系统而变（否则 UI 会莫名跳动，测试也不稳）
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    fn create(
        &self,
        id: &str,
        nickname: Option<&str>,
        personality: Option<Personality>,
    ) -> Result<AgentProfile, ProfileError> {
        Self::validate_id(id)?;

        // 自定义标签长度：**按码点算**（不是字节、不是 UTF-16 码元）
        if let Some(p) = &personality {
            if let Some(c) = &p.custom {
                if c.chars().count() > CUSTOM_MAX_CHARS {
                    return Err(ProfileError::CustomTooLong(c.clone()));
                }
            }
        }

        let home = self.root.join(id);

        // ⚠️ **已存在就拒**，绝不覆盖 —— 覆盖等于毁掉别人的记忆
        if home.exists() {
            return Err(ProfileError::AlreadyExists(id.to_string()));
        }

        // 根目录可能还不存在（第一次创建）
        std::fs::create_dir_all(&self.root).map_err(ProfileError::Write)?;
        std::fs::create_dir(&home).map_err(ProfileError::Write)?;

        // 写 legion.toml。
        // ⚠️ `personality` 一个都没设 ⇒ **不写这一段**（空对象 ≠ 没设定）
        let personality = personality.filter(|p| !p.is_empty());
        let meta = LegionMeta {
            nickname: nickname
                .filter(|n| !n.trim().is_empty())
                .map(str::to_string),
            personality,
        };

        // 昵称和个性都为空 ⇒ 不写文件（老 profile 形态，list 时会得到 None）
        if meta.nickname.is_some() || meta.personality.is_some() {
            let text = toml::to_string_pretty(&meta).map_err(|e| ProfileError::BadConfig {
                path: home.join(LEGION_TOML),
                source: e.to_string(),
            })?;
            std::fs::write(home.join(LEGION_TOML), text).map_err(ProfileError::Write)?;
        }

        // ⭐ 返回**重新读出来的**，不是把入参回显 —— 返回值必须代表磁盘真相
        self.get(id)?
            .ok_or_else(|| ProfileError::AlreadyExists(id.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Expressiveness, Thinking};

    fn store() -> (tempfile::TempDir, FsProfileStore) {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = FsProfileStore::new(dir.path().join("profiles"));
        (dir, s)
    }

    #[test]
    fn create_then_list_roundtrip() {
        let (_d, s) = store();
        let p = Personality {
            expressiveness: Some(Expressiveness::Terse),
            thinking: Some(Thinking::Rigorous),
            custom: Some("较真".into()),
            ..Default::default()
        };
        let created = s
            .create("adai", Some("阿呆"), Some(p))
            .expect("create 应该成功");

        assert_eq!(created.id, "adai");
        assert_eq!(created.nickname.as_deref(), Some("阿呆"));
        assert_eq!(created.name, "阿呆"); // 显示名 = 昵称

        // 真的落盘了 —— 重新 list 读得出来
        let all = s.list().expect("list");
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "adai");
        assert_eq!(all[0].nickname.as_deref(), Some("阿呆"));
        assert_eq!(
            all[0].personality.as_ref().and_then(|p| p.custom.clone()),
            Some("较真".to_string())
        );
    }

    #[test]
    fn create_without_personality_writes_no_section() {
        let (_d, s) = store();
        // 一个都不设 ⇒ 语义上是"没设定"，不是"设了一组空的"
        let p = Personality::default();
        let created = s.create("bare", None, Some(p)).expect("create");
        assert!(
            created.personality.is_none(),
            "空 personality 必须存成 None"
        );
        assert!(created.nickname.is_none());
    }

    #[test]
    fn duplicate_id_is_rejected_not_overwritten() {
        let (_d, s) = store();
        s.create("adai", Some("阿呆"), None).expect("first");
        // ⚠️ 这条最关键：重名必须拒，覆盖会毁掉记忆
        let err = s.create("adai", Some("别人的阿呆"), None).unwrap_err();
        assert!(
            matches!(err, ProfileError::AlreadyExists(_)),
            "得到 {err:?}"
        );

        // 确认原来的没被改掉
        let all = s.list().expect("list");
        assert_eq!(all[0].nickname.as_deref(), Some("阿呆"));
    }

    #[test]
    fn invalid_ids_are_rejected() {
        let (_d, s) = store();
        for bad in ["a", "Abc", "ad ai", "阿呆", "con", "ad-ai"] {
            let err = s.create(bad, None, None).unwrap_err();
            assert!(
                matches!(err, ProfileError::InvalidId(_)),
                "{bad} 应该被拒，得到 {err:?}"
            );
        }
        // 合法的要过
        assert!(s.create("adai_bot_2026", None, None).is_ok());
    }

    #[test]
    fn custom_tag_over_five_codepoints_is_rejected() {
        let (_d, s) = store();
        let p = Personality {
            custom: Some("一二三四五六".into()), // 6 个码点
            ..Default::default()
        };
        let err = s.create("six_char", None, Some(p)).unwrap_err();
        assert!(
            matches!(err, ProfileError::CustomTooLong(_)),
            "得到 {err:?}"
        );

        // 5 个码点（含 emoji 也只算 1 个）要过
        let ok = Personality {
            custom: Some("一二三四五".into()),
            ..Default::default()
        };
        assert!(s.create("five_char", None, Some(ok)).is_ok());
    }

    #[test]
    fn old_profile_without_legion_toml_reads_as_unset() {
        let (d, s) = store();
        // 手工造一个"老 profile"：有目录，没有 legion.toml
        let old = d.path().join("profiles").join("legacy");
        std::fs::create_dir_all(&old).expect("mkdir");

        let all = s.list().expect("list");
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "legacy");
        // ⚠️ 关键：昵称和个性都是 None（**不编默认值**）
        assert!(all[0].nickname.is_none());
        assert!(all[0].personality.is_none());
        // 显示名退化成 id
        assert_eq!(all[0].name, "legacy");
    }

    #[test]
    fn missing_root_lists_empty_not_error() {
        let (_d, s) = store();
        // 根目录都不存在 ⇒ 空列表，不是错误
        assert_eq!(s.list().expect("list").len(), 0);
    }
}
