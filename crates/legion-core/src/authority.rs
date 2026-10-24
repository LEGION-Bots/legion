//! **授权表** —— 谁 + 哪条工作台工具 → 允许 / 审批 / 禁止。
//!
//! ## 它解决什么
//!
//! 煊：**「授权表要解决的是工作台这种垂直业务和敏感生产系统交互的审计环节。」**
//! 提现、转账、股票买入、自媒体发布 —— 这些**危险而不可逆**的，才值得拦。
//!
//! ## ⭐ 天然隔离 + 授权表 = 完整的一条链
//!
//! | 层 | 是什么 | 怎么实现 |
//! |---|---|---|
//! | **可见性** | 这个 agent 的工具有没有它 | **结构**：不是主理人 ⇒ 工具面里压根没有 ⇒ **不需要检查** |
//! | **调用策略** | 每次调用放不放行 | **规则**：本模块 |
//!
//! ⇒ 隔离不是"加"出来的，是"没有"出来的；授权表**只管"拿得到的工具里，哪些要拦"**。
//!
//! ## 它**不是**什么
//!
//! - ❌ 不是 ACL / 角色 / 权限树 —— legion 只需要一份**清单**（capability list）
//! - ❌ 不管 agent 自己的 MCP 工具（不在平台的调用路径上，**想管也管不着**）
//! - ❌ 不认 server 自报的 hint（见 [`ToolHints`]）
//!
//! ## 为什么用 `Vec` 而不是 `HashMap`
//!
//! 授权表是**人会去读、去审**的东西（审计环节）。`Vec` 保序 ⇒ 存成 JSON 后
//! **diff 是可读的**。这个规模（几个 agent × 几个工作台 × 几十个工具）线性查找毫无压力。

use crate::domain::capability::{AuthorityError, Decision, Principal, Reason, ToolPolicy, ToolRef};

/// 表里的一行。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Grant {
    /// 给谁（agent id）
    pub agent: String,
    /// 哪条工具（**含工作台** —— 见 `ToolRef` 的注释）
    pub tool: ToolRef,
    /// 什么策略
    pub policy: ToolPolicy,
}

/// 授权表 —— 平台唯一的"谁能干什么"事实源。
///
/// ## ⚠️ 缺省是 **Deny**，不是 Allow
///
/// 没写 = **不给**。这条决定了新增工作台/工具时**默认是安全的** ——
/// 忘了配 = 用不了，而不是"悄悄全开"。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AuthorityTable {
    grants: Vec<Grant>,
}

impl AuthorityTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// 从一份现成的清单建（配置文件的入口）。
    pub fn from_grants(grants: Vec<Grant>) -> Self {
        Self { grants }
    }

    /// 只读看一眼（**展示 / 审计用** —— 界面要能把它列出来）。
    pub fn grants(&self) -> &[Grant] {
        &self.grants
    }

    /// ⭐ **判定** —— 本模块的核心（纯函数，无副作用，可单测）。
    ///
    /// ⚠️ 注意签名里**没有** `ToolHints` —— 这是**故意的**：
    /// 从类型上就杜绝"拿 server 自报的提示做决策"（见 `capability.rs` 的 `ToolHints`）。
    pub fn decide(&self, agent: &str, tool: &ToolRef) -> Decision {
        let hit = self
            .grants
            .iter()
            .find(|g| g.agent == agent && &g.tool == tool);

        match hit {
            Some(g) => Decision {
                policy: g.policy,
                reason: Reason::Granted(g.policy),
                tool: tool.clone(),
            },
            None => Decision {
                // 缺省拒绝 —— 不是"忘了"，是**默认安全**
                policy: ToolPolicy::Deny,
                reason: Reason::Default,
                tool: tool.clone(),
            },
        }
    }

    /// ⭐ **改表** —— 只有 [`Principal::Human`] 能调（**自授防线**）。
    ///
    /// ## 为什么这条是整个权限设计的地基
    ///
    /// D8 写死了「管家能**用**平台能力，但**不能改授权表**」。
    /// 如果 agent 能改表 ⇒ 它给自己的工具写一条 `Allow` ⇒ **自授** ⇒ 整套权限白设。
    ///
    /// ## 顺带解决了「委派不可传递」
    ///
    /// 若只有人类能改表，那 agent 之间**根本没有"开权"这个动作** ——
    /// B 拿到的权限**没有任何路径**转给 C。
    /// 又是「**消灭问题而不是解决问题**」：不是"禁止传递"，是**没有传递这个操作**。
    pub fn grant(
        &mut self,
        by: &Principal,
        agent: impl Into<String>,
        tool: ToolRef,
        policy: ToolPolicy,
    ) -> Result<(), AuthorityError> {
        self.require_owner(by)?;
        let agent = agent.into();
        // 同 key 再写 = 覆盖（人改主意很正常，不留两行打架）
        self.grants
            .retain(|g| !(g.agent == agent && g.tool == tool));
        self.grants.push(Grant {
            agent,
            tool,
            policy,
        });
        Ok(())
    }

    /// 收回一条（同样只有人类能调）。
    pub fn revoke(
        &mut self,
        by: &Principal,
        agent: &str,
        tool: &ToolRef,
    ) -> Result<(), AuthorityError> {
        self.require_owner(by)?;
        self.grants
            .retain(|g| !(g.agent == agent && &g.tool == tool));
        Ok(())
    }

    fn require_owner(&self, by: &Principal) -> Result<(), AuthorityError> {
        match by {
            Principal::Human => Ok(()),
            other => Err(AuthorityError::NotOwner { who: other.clone() }),
        }
    }
}
