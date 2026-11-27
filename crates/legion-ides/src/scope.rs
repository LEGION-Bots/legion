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
//! ## ⚠️ 但「收成结构」不等于「收进签名」
//!
//! 每个能力各造一个结构（`LegionScope` / `WorkbenchBinding` / …）、
//! 再把它**平铺回签名**，等于没治 —— 那只是把「10 个 String 邻参」
//! 换成「10 个结构邻参」，加第 11 个能力照样要改签名。
//!
//! ⇒ **构造工具集的输入**另有 [`crate::tools::ToolDeps`]：
//! 新能力加字段，`legion_toolset` 签名不动（issue #222 第 1 步）。
//!
//! 分工：
//!
//! | | 是什么 | 谁用 |
//! |---|---|---|
//! | [`LegionScope`] | agent 的**域信息** | 工具内部（构造时绑死） |
//! | [`crate::tools::ToolDeps`] | **构造工具集的输入** | 只有 `legion_toolset` |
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
    /// ⭐ **这个 scope 属于哪个 agent**（issue #175 提上来的）。
    ///
    /// ## ⚠️ 为什么从 `AuditTarget` 提到顶层
    ///
    /// 它本来就是「**整体级的事实**」—— 这个 scope 是**谁的**域。
    /// 之前只有 `legion_audit` 需要「我是谁」，就顺手塞进了
    /// [`AuditTarget`]（局部字段）⇒ **层级错配**。
    ///
    /// `mcp_manager` 的 `attach` / `detach` 也要问「我是谁」
    /// （挂给哪个 agent），再往 `AuditTarget` 里掏就不对了。
    ///
    /// 判据：**一个事实天然是整体级的，就别在局部字段上判它。**
    ///
    /// ## ⚠️ 为什么是 `Option`
    ///
    /// `LegionScope::bare()` 在**测试和工具清单探针**里被大量使用，
    /// 那些场景没有「某个 agent」的概念。硬要必填会逼所有调用点造一个假 id ——
    /// 那比 `None` 危险（假 id 会让 `attach` 挂到不存在的 agent 上）。
    ///
    /// `None` 时工具必须**如实说「这个环境没有 agent 身份」**，
    /// 不能说成「你没有 MCP」（同 `audit` 的 0 vs 不知道）。
    agent_id: Option<String>,
    /// ⭐ **git 提交签名用的邮箱** —— 从 `legion.toml` 的 `git_email` 来。
    ///
    /// ⚠️ 跟 `agent_id` **不是同一件事**，也不能互相推：
    /// profile 名 `pax` ≠ Gitea 账号 `tckm.paxc` ≠ 已验证邮箱
    /// `tckm_paxc@tachikoma-homebase.tailb3b369.ts.net`。
    ///
    /// ⚠️ `None` = 没配过 ⇒ `bash` 注入回落 `{agent}@legion.local`（老行为）。
    git_email: Option<String>,
    /// ⭐ **凭据库里的用户名**（#848）—— 拼 `credential.<base>.username` 时用。
    ///
    /// ⚠️ `None` / 半配 ⇒ 一条 `GIT_CONFIG_*` 都不注（铁律：不配就不碰），
    /// 后果是走**用户自己的凭据** —— 那就是预期行为（push 归用户），
    /// 所以连一句提示都没有。详见 `fs_tools.rs::git_identity_env`。
    ///
    /// ⚠️ 2026-11-26 否掉过一版「注个必然不存在的假名让 push 当场红」——
    /// 那种红没有读者，见 `fs_tools.rs::git_identity_env` 的注释。
    git_username: Option<String>,
    /// ⭐ **凭据匹配用的 URL 基**（#848）—— 形如 `http://192.168.0.16:3000`。
    ///
    /// ⚠️ 必须是 **insteadOf 改写之后**的地址（git 先改写再问凭据）。
    git_remote_base: Option<String>,
    /// ⚠️ `None` = **没有库**（测试 / 没接落盘）。
    ///
    /// 这时 `legion_audit` 必须**如实说「看不到」**，不能说成「0 条」。
    /// 0 和「不知道」是两件事（同 `legion_account` 那条判据）。
    audit: Option<AuditTarget>,
    /// ⚠️ `None` = **这个环境没有 MCP 能力**（测试 / 探针）⇒ 不装 `legion_mcp`。
    mcp: Option<McpAccess>,
}

/// **MCP 能力** —— 三样必须一起给（见 [`LegionScope::with_mcp`]）。
#[derive(Clone)]
pub struct McpAccess {
    registry: std::sync::Arc<std::sync::Mutex<crate::mcp_registry::McpRegistry>>,
    manager: std::sync::Arc<std::sync::Mutex<legion_core::McpManager>>,
    dir: PathBuf,
}

impl McpAccess {
    pub fn registry(&self) -> &std::sync::Arc<std::sync::Mutex<crate::mcp_registry::McpRegistry>> {
        &self.registry
    }
    pub fn manager(&self) -> &std::sync::Arc<std::sync::Mutex<legion_core::McpManager>> {
        &self.manager
    }
    /// 侧载配置目录（`~/.legion/mcp`）。
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl LegionScope {
    /// 只有家 —— **没有库、没有 agent 身份**（测试 / 探针用）。
    pub fn bare(workspace: impl Into<PathBuf>) -> Self {
        Self {
            workspace: workspace.into(),
            agent_id: None,
            git_email: None,
            git_username: None,
            git_remote_base: None,
            audit: None,
            mcp: None,
        }
    }

    /// 家 + 审计库（`agent_id` 同时喂给顶层和 `AuditTarget`）。
    pub fn with_audit(
        workspace: impl Into<PathBuf>,
        db: Arc<Db>,
        agent_id: impl Into<String>,
    ) -> Self {
        let agent_id = agent_id.into();
        Self {
            workspace: workspace.into(),
            agent_id: Some(agent_id.clone()),
            git_email: None,
            git_username: None,
            git_remote_base: None,
            audit: Some(AuditTarget::new(db, agent_id)),
            mcp: None,
        }
    }

    /// ⭐ 装上 agent 身份（`legion_mcp` 的 `attach`/`detach` 要问「我是谁」）。
    ///
    /// ⚠️ 跟 [`Self::with_audit`] 的区别：那个**必须**有库；这个只装身份。
    /// 场景：装了 MCP 能力但没接落盘的环境。
    pub fn with_agent(mut self, agent_id: impl Into<String>) -> Self {
        self.agent_id = Some(agent_id.into());
        self
    }

    /// ⭐ **装上 git 提交签名用的邮箱**（`AgentProfile::git_email`）。
    ///
    /// ## 为什么要经过 scope 而不直接塞给 `BashTool`
    ///
    /// 因为**装配路径不止一条** —— 这就是 `with_mcp` 那段注释里写的同一条纪律：
    /// 「放进 scope ⇒ 两条路径都从同一个 scope 造工具集，结构上不可能漏」。
    ///
    /// 如果 hosts 在每个造 `BashTool` 的地方各自调 `.with_git_email()`，
    /// 漏一处不会报错 —— 那一路的提交就静默回落成 `@legion.local`（未关联），
    /// 而本地测试**完全看不出来**（它只看得到 env 里有个像邮箱的值）。
    ///
    /// ⚠️ 它跟 `agent_id` 是**两个独立的值**：
    /// `pax` ↔ `tckm_paxc@tachikoma-homebase.tailb3b369.ts.net`。
    /// 不要从 `agent_id` 推它 —— 推出来的那个在 Gitea 上没人认领。
    pub fn with_git_email(mut self, email: impl Into<String>) -> Self {
        self.git_email = Some(email.into());
        self
    }

    /// ⭐ **装上凭据库里的用户名**（`AgentProfile::git_username`，#848）。
    ///
    /// 为什么不直接塞给 `BashTool`：同 [`Self::with_git_email`] 的理由 ——
    /// 装配路径不止一条，放进 scope 就**结构上不可能漏**。
    pub fn with_git_username(mut self, username: impl Into<String>) -> Self {
        self.git_username = Some(username.into());
        self
    }

    /// ⭐ **装上凭据匹配用的 URL 基**（`AgentProfile::git_remote_base`，#848）。
    ///
    /// ⚠️ 要 **insteadOf 改写之后**的地址：git 先改写 remote URL 再问凭据，
    /// 写改写前的域名完全不生效（实测，而且不报错）。
    pub fn with_git_remote_base(mut self, base: impl Into<String>) -> Self {
        self.git_remote_base = Some(base.into());
        self
    }

    /// ⭐⭐ **装上 MCP 能力**（issue #175）—— 有它才会出现 `legion_mcp` 工具。
    ///
    /// ## ⚠️ 为什么三样必须一起给
    ///
    /// | 东西 | 没有它会怎样 |
    /// |---|---|
    /// | `registry` | `attach`/`detach` 不知道挂给谁 |
    /// | `manager` | 装不了、起不了、查不到状态 |
    /// | `dir` | `install`/`remove` 不知道往哪写 |
    ///
    /// 拆成三个 `Option` builder ⇒ 漏一个就是**静默失效**（坑⑦ 那类）。
    ///
    /// ## ⚠️ 为什么放进 scope 而不是「host 装配完手动 add」
    ///
    /// **两条装配路径会漏一条** —— `browser` / `tools` / `chat_log` 都踩过
    /// （`tests/assembly.rs::both_assembly_paths_install_the_sensing_hook`
    /// 就是钉这个病的）。
    ///
    /// 放进 scope ⇒ **两条路径都从同一个 scope 造工具集**，结构上不可能漏。
    pub fn with_mcp(
        mut self,
        registry: std::sync::Arc<std::sync::Mutex<crate::mcp_registry::McpRegistry>>,
        manager: std::sync::Arc<std::sync::Mutex<legion_core::McpManager>>,
        dir: impl Into<PathBuf>,
    ) -> Self {
        self.mcp = Some(McpAccess {
            registry,
            manager,
            dir: dir.into(),
        });
        self
    }

    /// MCP 能力（`None` = 这个环境没有 ⇒ 不装 `legion_mcp`）。
    pub fn mcp(&self) -> Option<&McpAccess> {
        self.mcp.as_ref()
    }

    /// 只换审计目标（装配时 `ChatLogTarget` 可能有、也可能没有）。
    ///
    /// ⚠️ 它**不**改顶层的 `agent_id` —— 两者必须一致，否则审计读到的
    /// 和 `attach` 挂上的会是两个 agent。装配处用同一个 id 喂。
    pub fn audit(mut self, audit: Option<AuditTarget>) -> Self {
        self.audit = audit;
        self
    }

    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    /// ⭐ 这个 scope 属于哪个 agent。
    ///
    /// ⚠️ `None` = **这个环境没有 agent 身份**（测试 / 探针）。
    /// 用到它的工具必须**如实说「不知道我是谁」**，
    /// 不能说成「你没有 MCP」（同 `audit` 的 0 vs 不知道那条判据）。
    pub fn agent_id(&self) -> Option<&str> {
        self.agent_id.as_deref()
    }

    /// ⭐ git 提交签名用的邮箱。
    ///
    /// ⚠️ `None` = **这个 agent 没配过**（老 profile / 测试 / 探针）
    /// ⇒ `BashTool` 回落成 `{agent}@legion.local`（老行为，未关联但无害）。
    /// 不要在这里编一个默认值。
    pub fn git_email(&self) -> Option<&str> {
        self.git_email.as_deref()
    }

    /// ⭐ 凭据库里的用户名（#848）。`None` / 半配 ⇒ 一条都不注 ⇒ 静默借人。
    pub fn git_username(&self) -> Option<&str> {
        self.git_username.as_deref()
    }

    /// ⭐ 凭据匹配用的 URL 基（#848）。`None` = 没配 ⇒ 不注 host 段。
    pub fn git_remote_base(&self) -> Option<&str> {
        self.git_remote_base.as_deref()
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
