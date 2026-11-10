//! **感知数据源适配器** —— 把 legion 已有的实现接到 `sensing` 的 trait 上（#354）。
//!
//! ## 为什么这一层在 legion-ides 而不是 legion-core
//!
//! AGENTS.md §1.2 铁律 3：**`legion-ides` 只翻译，不决策**。
//!
//! | 层 | 有什么 |
//! |---|---|
//! | `legion-core::sensing` | **只定 trait**（`AgentRoster` / `AgentActivitySource`），不认识任何具体实现 |
//! | **本文件** | 把「磁盘 profile 存储」「进程内 host」这两个**已有实现**翻译成感知接口 |
//!
//! ⇒ core 依然能 `cargo test -p legion-core` 单跑（不依赖 tauri / 不依赖 ides_core）。

use legion_core::domain::{AgentProfile, ProfileError};
use legion_core::sensing::{AgentActivity, AgentActivitySource, AgentRoster, PeerEntry};

/// **同事名册** = 磁盘上的 profiles（`~/.legion/profiles/`）。
///
/// ## ⚠️ 为什么直接扫，不加缓存
///
/// `sensing.rs` 模块文档已经定过调子：「每轮重新问一遍就行（μs 级）」。
/// profiles 目录只有几个子目录，`readdir` 是廉价操作；
/// **加缓存就要加失效机制**，而「什么时候失效」正是最难的部分
/// （新建 / 删除 agent / 外部改了目录 —— 漏掉一个就是「列表不更新」）。
///
/// ⇒ 便宜的事实就现查，别为它引入一个会漏的缓存。
/// 真到「几百个 agent」那种量级再谈优化（那时才有实测依据）。
pub struct FsAgentRoster<F>
where
    F: Fn() -> Result<Vec<AgentProfile>, ProfileError> + Send + Sync,
{
    list: F,
}

impl<F> FsAgentRoster<F>
where
    F: Fn() -> Result<Vec<AgentProfile>, ProfileError> + Send + Sync,
{
    /// 用一个「列出所有 profile」的闭包构造。
    ///
    /// ⚠️ **不直接持有 `Arc<dyn ProfileStore>`** —— `ProfileStore` 没有
    /// `Send + Sync`约束（它服务的是单线程装配路径），而 `AgentRoster`
    /// 要求 `Send + Sync`（sensor 要能跨线程）。
    ///
    /// 用闭包是**最窄的接口**：这里只需要「列一下」这一个能力，
    /// 把整个 store 拖进来既越权又多一层线程约束。
    /// （跟 [`HostAgentActivity`] 同一个理由。）
    pub fn new(list: F) -> Self {
        Self { list }
    }
}

impl<F> AgentRoster for FsAgentRoster<F>
where
    F: Fn() -> Result<Vec<AgentProfile>, ProfileError> + Send + Sync,
{
    fn peers(&self) -> Vec<PeerEntry> {
        match (self.list)() {
            Ok(profiles) => profiles.iter().map(to_peer).collect(),
            // ⚠️ `Sensor` 的契约是「不许 panic、读不到就返回空（调用方会跳过并留痕）」。
            //    这里**必须 log** —— 静默返回空会让「HUD 里没有同事」和
            //    「磁盘读失败」长得一模一样，而后者是真的坏了。
            Err(e) => {
                tracing::warn!(
                    target: "legion::sensing",
                    error = %e,
                    "读 profiles 失败 —— 这个 agent 的 HUD 里不会有同事名单"
                );
                vec![]
            }
        }
    }

    fn name(&self) -> &str {
        "fs-roster"
    }
}

fn to_peer(p: &AgentProfile) -> PeerEntry {
    PeerEntry {
        id: p.id.clone(),
        name: p.name.clone(),
        group: p.group.clone(),
        role: p.role,
    }
}

/// **同事态势** = 进程内 host 的忙闲状态。
///
/// ## ⚠️ 为什么必须是进程内（AGENTS.md §1.1）
///
/// > 读平台状态的一方必须**进程内** —— 状态一致性，别跨进程读。
///
/// 「在不在跑 / 忙不忙」是**进程内运行时状态**，写进磁盘就是错的
/// （进程崩了磁盘上还写着 busy）。所以这里只能问 host。
///
/// ## ⚠️ 为什么「不知道」返回 Idle
///
/// `is_busy` 对**不存在的 agent 返回 false**（`host.rs:1229` 那条注释写明了：
/// 「`is_busy` 问的是**状态**，没有 agent 就是**不忙**，是诚实的」)。
///
/// ⇒ 这里照搬那个语义：查不到 ⇒ Idle。
/// 后果是「最多没告诉它有人在忙」，**不会误报成「别去打扰」** —— 往安全侧倒。
pub struct HostAgentActivity<F>
where
    F: Fn(&str) -> bool + Send + Sync,
{
    is_busy: F,
}

impl<F> HostAgentActivity<F>
where
    F: Fn(&str) -> bool + Send + Sync,
{
    /// 用一个「查忙闲」的闭包构造 —— ⭐ **不直接依赖 `IdesAgentHost`**。
    ///
    /// 为什么：那会让感知适配层跟整个 host 类型绑死，测试要起真 host
    /// （慢、平台相关、还要处理 kill 进程）。而这里只需要一个
    /// `&str -> bool` 的能力 —— **接口尽量窄，测试才好写**。
    pub fn new(is_busy: F) -> Self {
        Self { is_busy }
    }
}

impl<F> AgentActivitySource for HostAgentActivity<F>
where
    F: Fn(&str) -> bool + Send + Sync,
{
    fn activity_of(&self, agent_id: &str) -> AgentActivity {
        if (self.is_busy)(agent_id) {
            AgentActivity::Busy
        } else {
            AgentActivity::Idle
        }
    }

    fn name(&self) -> &str {
        "host-activity"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::AgentRole;
    use legion_core::ProfileError;
    use std::path::PathBuf;

    fn prof(id: &str, name: &str) -> AgentProfile {
        AgentProfile {
            id: id.into(),
            name: name.into(),
            home: PathBuf::from(format!("/tmp/{id}")),
            nickname: None,
            joined: None,
            personality: None,
            group: None,
            role: AgentRole::NormalMember,
        }
    }

    #[test]
    fn roster_把_profile_翻成_peer() {
        let r = FsAgentRoster::new(|| Ok(vec![prof("adai", "阿呆"), prof("er", "er")]));
        let peers = r.peers();
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].id, "adai");
        assert_eq!(peers[0].name, "阿呆");
        assert_eq!(peers[0].role, AgentRole::NormalMember);
    }

    #[test]
    fn roster_读失败返回空_不_panic() {
        // Sensor 的契约：不许 panic、读不到就返回空
        let r =
            FsAgentRoster::new(|| Err(ProfileError::Root(std::io::Error::other("模拟磁盘坏了"))));
        assert!(r.peers().is_empty(), "读失败必须返回空而不是 panic");
    }

    #[test]
    fn activity_忙就是_busy() {
        let a = HostAgentActivity::new(|id: &str| id == "er");
        assert_eq!(a.activity_of("er"), AgentActivity::Busy);
        assert_eq!(a.activity_of("ten"), AgentActivity::Idle);
    }

    #[test]
    fn activity_查不到当_idle_不误报忙() {
        // 往安全侧倒：最多没告诉它有人在忙，不会误报成「别去打扰」
        let a = HostAgentActivity::new(|_: &str| false);
        assert_eq!(a.activity_of("不存在的agent"), AgentActivity::Idle);
    }
}
