//! ⭐ **作用域**（`Scope`）—— 「这东西属于哪一层」。
//!
//! issue #444 的共享内核。**mcp 和 secrets 都要用它**，所以它必须住在
//! `domain/`（纯类型、无 IO），不能住在 `mcp/` 或 `secrets` 里 ——
//! 住在任何一边，另一边就要反向依赖过去，依赖方向当场就反了。
//!
//! # 这是一个**合租房**
//!
//! | 层 | 目录 | 谁能看见 | 类比 |
//! |---|---|---|---|
//! | [`Scope::Root`] | `~/.legion/` | 所有人 | 客厅 |
//! | [`Scope::Agent`] | `~/.legion/profiles/<agent>/` | 只有那个 agent | 私人房间 |
//!
//! # ⚠️ 可见性是**单向**的
//!
//! ```text
//! 子域  →  能看根域   ✓
//! 根域  →  看不见子域 ✗
//! ```
//!
//! 跟词法作用域一样：内层能看外层，外层看不见内层。
//!
//! ⚠️ 这条不是洁癖，它防的是一个**具体的错**：
//!
//! > 根域的 `gitea.toml` 引用 `${secret:gitea}`，
//! > 而 `gitea` 这个 token 只在 t1 的房间里 —— 如果根域能"往下看"，
//! > **所有 agent 都会拿到 t1 的 token**，而且没人会察觉。
//!
//! # ⚠️ 展开在**定义处**求值，不在调用处
//!
//! 一个 toml 属于哪个 scope，由**它放在哪个目录**决定，跟谁 attach 它无关。
//!
//! 若按调用者作用域展开（动态作用域），同一个文件在 t1 手里读 t1 的、
//! 在 t2 手里读 t2 的 —— 那是最难查的形态：**没人会怀疑配置文件本身**。
//!
//! # ⚠️ 不追求「防恶意」
//!
//! 实测：所有 legion 进程 uid 都是 501，t1 的 bash 能直接读
//! `profiles/t2/secrets/gitea`。⇒ **这一层挡不住同 uid 的兄弟进程。**
//!
//! 它的目的是**防误用**：让「私人 / 公共」在代码里有表达，而不是靠命名约定
//! （`t1gitea.toml` 那种"名字上写着是 t1 的"—— 名字不携带可信信息）。
//!
//! 真要做到 uid 级隔离得给每个 agent 独立进程 + 独立系统用户，那是架构级改动，
//! 不在本 issue 的范围内（#444 第六节）。

use std::fmt;

/// 一个作用域：根域（客厅）或某个 agent（私人房间）。
///
/// ⚠️ 目前只有两层，**别往深处长**。Ansible 的变量优先级有 22 层，
/// 没人能背下来 —— 那就是「层数失控」的下场。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Scope {
    /// 根域 —— `~/.legion/`（客厅，所有人可见）
    Root,
    /// 某个 agent 的私人房间 —— `~/.legion/profiles/<id>/`
    Agent(String),
}

impl Scope {
    /// 是不是根域。
    pub fn is_root(&self) -> bool {
        matches!(self, Self::Root)
    }

    /// 如果是 agent 域，返回那个 agent 的 id。
    pub fn agent_id(&self) -> Option<&str> {
        match self {
            Self::Root => None,
            Self::Agent(a) => Some(a),
        }
    }

    /// 从「可能存在的 agent id」造 —— `None` 就是根域。
    ///
    /// ⚠️ 这个便利构造器**不该被用来猜归属**：agent 身份必须来自
    /// `LegionScope`（构造时绑定，agent 不能自称），不能来自 tool 参数。
    pub fn from_agent(agent: Option<impl Into<String>>) -> Self {
        match agent {
            Some(a) => Self::Agent(a.into()),
            None => Self::Root,
        }
    }
}

impl fmt::Display for Scope {
    /// 给人看的标签 —— 报错和 HUD 都用它。
    ///
    /// ⚠️ 措辞要能让人**一眼分清客厅和房间**，所以用「公共」/「`<id>` 的私人」，
    /// 而不是 `Root` / `Agent(t1)` 这种内部叫法。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Root => write!(f, "公共"),
            Self::Agent(a) => write!(f, "{a} 的私人"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Scope;

    #[test]
    fn 根域没有agent_id() {
        assert!(Scope::Root.is_root());
        assert_eq!(Scope::Root.agent_id(), None);
    }

    #[test]
    fn agent域带着自己的id() {
        let s = Scope::Agent("t1".into());
        assert!(!s.is_root());
        assert_eq!(s.agent_id(), Some("t1"));
    }

    /// ⚠️ 显示文案要能让人分清「公共」和「某人的」—— 这是报错可读性的基础。
    #[test]
    fn 显示文案分得清客厅和房间() {
        assert_eq!(Scope::Root.to_string(), "公共");
        assert_eq!(Scope::Agent("t1".into()).to_string(), "t1 的私人");
    }

    #[test]
    fn from_agent_的两种形态() {
        assert_eq!(Scope::from_agent(None::<String>), Scope::Root);
        assert_eq!(
            Scope::from_agent(Some("t1".to_string())),
            Scope::Agent("t1".into())
        );
    }
}
