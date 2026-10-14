//! `ProfileStore` 的文件系统实现 —— **扫目录发现 agent**。
//!
//! ## 布局（煊拍板）
//!
//! ```text
//! ~/.legion/profiles/
//!   ├── adai/          ← 一个目录 = 一个 agent（房间名 = agent 标识）
//!   │   ├── config.toml    （⚠️ 现在**不解析**，见下）
//!   │   └── data/          （它的聊天记录 —— D8 说的"日志"）
//!   ├── er/
//!   └── yue/
//! ```
//!
//! **隔离天然成立** —— 文件系统边界就是房间边界。
//! （hermes-agent 也是这么做智能体隔离的。）
//!
//! ## ⚠️ 为什么**不解析 `config.toml`**（煊）
//!
//! > **「能发现就算胜利，config.toml 解析它其实没啥意义。」**
//! > 房间名 = agent 名标识，**不需要做另外的配置解析**。
//!
//! 这条不是偷懒，是**排序**：现在做解析 = 发明一个还没有消费者的格式。
//! 等真要"配模型 / 配权限"时再定格式 —— 那时**能找到它就信手拈来**。

use std::path::{Path, PathBuf};

use crate::domain::{AgentProfile, ProfileError};
use crate::ports::ProfileStore;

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

            // 目录名 = agent 标识（**不解析里面的 config**）
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue; // 名字不是合法 UTF-8，跳过（不崩）
            };
            // 跳过隐藏目录（.DS_Store 这类不会进，但 `.git` 之类要防）
            if name.starts_with('.') {
                continue;
            }

            out.push(AgentProfile {
                id: name.to_string(),
                name: name.to_string(), // 骨架期显示名 = 标识
                home: path,
            });
        }

        // 稳定排序：列表顺序不该随文件系统而变（否则 UI 会莫名跳动，测试也不稳）
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }
}
