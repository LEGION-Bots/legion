//! 一个 agent 的**域信息** —— 平台工具能拿到的全部「上下文」。
//!
//! # 为什么是一个东西，不是一串参数
//!
//! `Tool::call(&self, arguments)` **拿不到 turn 上下文**（见 `platform-tool-dev` §10），
//! 所以这些信息必须在**构造工具时**绑死。
//!
//! 一开始只有 `FsScope`（家目录），后来 `legion_audit` 还要「往哪个库读自己的流水」
//! ⇒ 如果每次加工具就加一个参数，`legion_toolset(workspace, db, agent_id, …)`
//! 会越滚越长，而且**全是 `String`/`Arc` 的邻参，传反了编译不报错**。
//!
//! ⭐ 所以收成一个结构体：**一个 agent 的域信息就该是一个东西**。
//!
//! # ⚠️ 绑了 scope 之后，「给全体 agent」不构成跨房间
//!
//! 判据（D8 准入线是「不跨房间」）：
//!
//! | 形状 | 跨房间？ | 能进平台工具集？ |
//! |---|---|---|
//! | 无参 `legion_toolset()`，全体共享一份实例 | ✅ 跨 | ❌ |
//! | `legion_toolset(scope)`，每人一份 | ❌ 不跨 | ✅ |
//!
//! 关键不是「加个参数」，是**实例化时绑**。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use legion_core::db::Db;

use crate::fs_tools::FsScope;

/// 审计要读的库 + **是谁**。
///
/// ⚠️ 和 [`crate::assembly::ChatLogTarget`] 的区别：
///
/// | | `ChatLogTarget` | `AuditTarget` |
/// |---|---|---|
/// | 方向 | **写**（落盘） | **读**（查自己的流水） |
/// | 有 `run_id` | ✅（拼 `chat_turn.id` 用） | ❌ 读历史不需要 |
///
/// ⇒ 不复用，因为名字是「往哪写」的语义，拿去读会让人以为读的是「这次运行」。
/// 但**两者必须指向同一个库、同一个 agent_id** —— 否则写进去的读不出来。
#[derive(Clone)]
pub struct AuditTarget {
    db: Arc<Db>,
    agent_id: String,
}

impl AuditTarget {
    pub fn new(db: Arc<Db>, agent_id: impl Into<String>) -> Self {
        Self {
            db,
            agent_id: agent_id.into(),
        }
    }

    pub fn db(&self) -> &Arc<Db> {
        &self.db
    }

    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }
}

/// 一个 agent 的域信息。
#[derive(Clone)]
pub struct LegionScope {
    workspace: PathBuf,
    /// ⚠️ `None` = **没有库**（测试 / 没接落盘）。
    ///
    /// 这时 `legion_audit` 必须**如实说「看不到」**，不能说成「0 条」。
    /// 0 和「不知道」是两件事（同 `legion_account` 那条判据）。
    audit: Option<AuditTarget>,
}

impl LegionScope {
    /// 只有家，没有库。
    pub fn bare(workspace: impl Into<PathBuf>) -> Self {
        Self {
            workspace: workspace.into(),
            audit: None,
        }
    }

    /// 家 + 审计库。
    pub fn with_audit(
        workspace: impl Into<PathBuf>,
        db: Arc<Db>,
        agent_id: impl Into<String>,
    ) -> Self {
        Self {
            workspace: workspace.into(),
            audit: Some(AuditTarget::new(db, agent_id)),
        }
    }

    /// 只换审计目标（装配时 `ChatLogTarget` 可能有、也可能没有）。
    pub fn audit(mut self, audit: Option<AuditTarget>) -> Self {
        self.audit = audit;
        self
    }

    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    pub fn audit_target(&self) -> Option<&AuditTarget> {
        self.audit.as_ref()
    }

    /// 文件系统那份（`read` / `write` / `bash` 要的）。
    pub fn fs(&self) -> FsScope {
        FsScope::new(self.workspace.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_scope_has_no_audit_target() {
        let s = LegionScope::bare("/tmp/home");
        assert!(s.audit_target().is_none());
        assert_eq!(s.workspace(), Path::new("/tmp/home"));
    }

    #[test]
    fn with_audit_carries_both() {
        let db = Arc::new(Db::open_in_memory().unwrap());
        let s = LegionScope::with_audit("/tmp/home", db, "t1");
        let t = s.audit_target().expect("该有");
        assert_eq!(t.agent_id(), "t1");
    }
}
