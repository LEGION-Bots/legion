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

use std::collections::BTreeMap;
use std::sync::Arc;

use legion_core::db::Db;
use legion_core::db::DbError;

use legion_core::domain::todo::TodoListBrief;
use legion_core::domain::{AgentProfile, ProfileError};
use legion_core::org::{ChiefLookup, OrgChart};
use legion_core::sensing::{
    AgentActivity, AgentActivitySource, AgentMemorySource, AgentRoster, PeerEntry, TodoBrief,
    TodoSource,
};
use legion_mail::address::{Address, Channel};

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
pub struct FsAgentRoster<F, G, H>
where
    F: Fn() -> Result<Vec<AgentProfile>, ProfileError> + Send + Sync,
    G: Fn() -> Result<OrgChart, ProfileError> + Send + Sync,
    H: Fn() -> Result<BTreeMap<String, String>, DbError> + Send + Sync,
{
    list: F,
    org: G,
    /// `agent_id → 部门名` —— **从 `legion.db` 读**（2026-12-24 起，#1746）。
    ///
    /// ⚠️ 以前部门在 `org.toml` 的 `[sections]` 里（`org.section_of`）。
    /// 那张表**退役**了：部门现在是 DB 实体（`board_section` / `board_section_member`）。
    /// 漏改这条是静默的 —— 白板正常，唯独同事行上的部门标签还是旧的。
    sections: H,
}

impl<F, G, H> FsAgentRoster<F, G, H>
where
    F: Fn() -> Result<Vec<AgentProfile>, ProfileError> + Send + Sync,
    G: Fn() -> Result<OrgChart, ProfileError> + Send + Sync,
    H: Fn() -> Result<BTreeMap<String, String>, DbError> + Send + Sync,
{
    /// ⭐ **两个数据源的 join**（#360）：
    ///
    /// ```text
    /// profiles（这个人是谁：id / 昵称）  ─┐
    ///                                     ├─→ PeerEntry { id, name, section, chief, address }
    /// org.toml（他在组织里的位置）        ─┘
    /// ```
    ///
    /// ## ⚠️ 为什么 join 放在这里（适配层）而不是领域层
    ///
    /// AGENTS.md §1.2 铁律 3：**`legion-ides` 只翻译，不决策**。
    ///
    /// | 层 | 知道什么 |
    /// |---|---|
    /// | `legion-core` | `AgentProfile`（人）、`OrgChart`（关系）—— **两个独立概念** |
    /// | **本文件** | 把两者**拼成 HUD 要看的样子** |
    ///
    /// ⇒ core 里 `AgentProfile` 保持干净（**只有人的属性**），
    ///   不会因为「HUD 要显示部门」就往领域对象上挂组织字段。
    ///   这正是 #354 犯过又改回来的错（`group`/`role` 挂在 profile 上）。
    ///
    /// ## ⚠️ 为什么用闭包不用 `Arc<dyn ProfileStore>`
    ///
    /// `ProfileStore` / `OrgStore` 服务单线程装配路径，而 `AgentRoster` 要求
    /// `Send + Sync`（sensor 要跨线程）。闭包是**最窄的接口**：
    /// 这里只需要「列一下」「读一下」两个能力。
    pub fn new(list: F, org: G, sections: H) -> Self {
        Self {
            list,
            org,
            sections,
        }
    }
}

impl<F, G, H> AgentRoster for FsAgentRoster<F, G, H>
where
    F: Fn() -> Result<Vec<AgentProfile>, ProfileError> + Send + Sync,
    G: Fn() -> Result<OrgChart, ProfileError> + Send + Sync,
    H: Fn() -> Result<BTreeMap<String, String>, DbError> + Send + Sync,
{
    fn peers(&self) -> Vec<PeerEntry> {
        let profiles = match (self.list)() {
            Ok(p) => p,
            // ⚠️ `Sensor` 的契约是「不许 panic、读不到就返回空（调用方会跳过并留痕）」。
            //    这里**必须 log** —— 静默返回空会让「HUD 里没有同事」和
            //    「磁盘读失败」长得一模一样，而后者是真的坏了。
            Err(e) => {
                tracing::warn!(
                    target: "legion::sensing",
                    error = %e,
                    "读 profiles 失败 —— 这个 agent 的 HUD 里不会有同事名单"
                );
                return vec![];
            }
        };

        /*
         * ⚠️ 组织读失败**不返回空列表** —— 人是真的存在的，只是不知道他们的部门。
         *
         * 这跟上面 profiles 失败不同：profile 是「有哪些人」的真源，
         * 它坏了就没有名单可言；而 org 只影响「部门 / 总管」这两项装饰。
         *
         * ⇒ 退回**空组织**（所有人都没部门、没人当总管），人照样列出来。
         *    `FsOrgStore::read` 自己已经 log 过了，这里不再重复刷屏。
         */
        let org = (self.org)().unwrap_or_else(|e| {
            tracing::warn!(
                target: "legion::sensing",
                error = %e,
                "读 org.toml 失败 —— 同事名单照常，但都没有部门/总管标记"
            );
            OrgChart::default()
        });

        /*
         * ⭐ 总管**只解一次**，而且在这里解 —— 三态需要「这个 id 还在不在名册里」，
         * 而这个信息只有本层有（profile 清单刚读到）。
         *
         * ⚠️ 为什么不再用 `is_chief_of_staff`（那东西已删，2026-11-29 / #1203）：
         *    它的名字说「是不是总管」，实现却是「配置里写的是不是你」——
         *    拿一个已经不存在的 id 去问，它会答 `true`。
         *
         *    逐行渲染时两条路恰好得出同样的布尔（因为 `p.id` 本身来自名册），
         *    所以这不是一个已经被触发的 bug，是**一个随时会出错的接口**：
         *    下一个人从别处（配置 / 界面 / 邮局路由）传个 id 进来，它就撒谎。
         *    ⇒ 只留一个方向（三态），那个错法无处发生。
         */
        let chief = org.resolve_chief(|id| profiles.iter().any(|p| p.id == id));
        if let ChiefLookup::Stale(id) = &chief {
            // 三态里唯一**只能在这里变响亮**的那个：HUD 是 bool，压不下「配置烂了」。
            tracing::warn!(
                target: "legion::sensing",
                stale_chief = %id,
                "org.toml 的 chief_of_staff 指向一个不在名册里的 agent —— 没人会被标成总管"
            );
        }

        /*
         * 部门表（`board_section_member`）读失败 ⇒ 同样退回「都没部门标签」。
         * 那不是「没有部门」的证据，所以**要留痕**（同 org 那条）。
         */
        let sections = match (self.sections)() {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!(
                    target: "legion::sensing",
                    error = %e,
                    "读部门表（board_section_member）失败 —— 同事名单照常，但都没有部门标签"
                );
                BTreeMap::new()
            }
        };

        profiles
            .iter()
            .map(|p| to_peer(p, &chief, &sections))
            .collect::<Vec<_>>()
    }

    fn name(&self) -> &str {
        "fs-roster"
    }
}

/// `agent_id → 发信地址`（`<id>@legion.local`）—— 拼不出来就 `None`。
///
/// ⚠️ 为什么判「合不合法」必须走 `Address::parse`：目录名是用户随便起的
/// （中文 / 空格 / 点号都可能），地址的 local part 不许有空白。
/// 这条规则的真源在 `legion-mail::address`，而 `legion-core` **依赖不了它**
/// （是 mail 依赖 core）⇒ 只能在这一层拼好再交给 `PeerEntry`。
///
/// ⚠️ 拼不出就 `None`，**不硬拼** —— 让 HUD 退回裸 id。硬拼一个非法地址，
/// agent 会以为能发，到 `send_msg` 那里当场报错，白跑一轮。
fn agent_address(agent_id: &str) -> Option<String> {
    let raw = format!("{agent_id}@{}", Channel::LEGION_DOMAIN);
    match Address::parse(&raw) {
        Ok(addr) => Some(addr.to_string()),
        Err(e) => {
            // 不静默：这也是「列表里为什么没有地址」的唯一线索
            tracing::warn!(
                target: "legion::sensing",
                agent = %agent_id,
                error = %e,
                "这个 id 拼不出合法发信地址 —— HUD 里退回裸 id"
            );
            None
        }
    }
}

/// 把「这个人」和「他在组织里的位置」拼成 HUD 的一行。
///
/// ⚠️ `chief` 是**已经解好的三态**（不是布尔）：只有它真的指向这个人时才算。
/// 传布尔进来的话，本函数就没机会区分「空位」和「配了个死人」。
fn to_peer(
    p: &AgentProfile,
    chief: &ChiefLookup,
    sections: &BTreeMap<String, String>,
) -> PeerEntry {
    PeerEntry {
        id: p.id.clone(),
        name: p.name.clone(),
        // ⚠️ 部门标签从 DB（board）读 —— 不再从 org.toml 的 [sections]（退役，#1746）
        section: sections.get(&p.id).cloned(),
        chief_of_staff: matches!(chief, ChiefLookup::Chief(id) if id == &p.id),
        address: agent_address(&p.id),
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

/// ⭐ **等级数据源** = 进程内 host 里那个 agent 攒了多少条记忆（#528）。
///
/// ## ⚠️ 为什么用闭包而不是直接依赖 `IdesAgentHost`
///
/// 同 [`HostAgentActivity`]：`IdesAgentHost` 是**整个** host 类型（平台相关、
/// 要起真进程），而这里只需要一个 `&str -> Option<usize>` 的能力。
/// 接口窄了，测试就不用起真 host。
///
/// ## ⚠️ `None` 的语义是「不知道」，**不是 0**
///
/// 那个 agent 还没 create（没有 Entry 就没有把手）或者数数失败 ——
/// 两种都是「不知道」。编成 0 会让一个几百条的老 agent 以为自己是新的。
///
/// ## ⚠️⚠️ 这个闭包会拿锁（它会进 host 的 `Mutex`）
///
/// `AgentMemorySource::rem_count_of` 在 `TurnStart` 的 async 上下文里被调。
/// 拿的是 `std::sync::Mutex`（跟 `activity_of` 同形状，先例在那儿）。
///
/// ⇒ **拿到锁的闭包里只能做廉价的读**（`rem_count()` 是一次 redb 查询），
///    不许 await、不许做重活。如果实测 turn 开始变慢，回头看这里。
pub struct HostAgentMemoryCount<F>
where
    F: Fn(&str) -> Option<usize> + Send + Sync,
{
    rem_count: F,
}

impl<F> HostAgentMemoryCount<F>
where
    F: Fn(&str) -> Option<usize> + Send + Sync,
{
    pub fn new(rem_count: F) -> Self {
        Self { rem_count }
    }
}

impl<F> AgentMemorySource for HostAgentMemoryCount<F>
where
    F: Fn(&str) -> Option<usize> + Send + Sync,
{
    fn rem_count_of(&self, agent_id: &str) -> Option<usize> {
        (self.rem_count)(agent_id)
    }

    fn name(&self) -> &str {
        "host-memory"
    }
}

/// **我的 todo 数据源** —— 把 todo 库查询翻成 [`TodoSource`]（2026-12-06）。
///
/// ## ⚠️ 为什么用闭包，不直接依赖 db 类型
///
/// 同 [`HostAgentActivity`]：本层只需要「给我相关条目」这一个能力。
/// 接口窄了，测试不用起真 db（core 那边的纯函数单测已经覆盖分桶）。
///
/// ## ⚠️ 一次查询，内存分桶
///
/// `query_items` 不支持「assignee = 我 **或** created_by = 我」的 OR 查询，
/// 而它明确支持 `include_done = true` 全抓。⇒ 拉全部、在 core 按身份分桶，
/// 比拼 SQL 的 OR 少一处漂移（todo 量级小，全抓可接受）。
pub struct DbTodoSource<F, G>
where
    F: Fn(&str) -> Vec<TodoBrief> + Send + Sync,
    G: Fn() -> Vec<TodoListBrief> + Send + Sync,
{
    related: F,
    lists: G,
}

impl<F, G> DbTodoSource<F, G>
where
    F: Fn(&str) -> Vec<TodoBrief> + Send + Sync,
    G: Fn() -> Vec<TodoListBrief> + Send + Sync,
{
    pub fn new(related: F, lists: G) -> Self {
        Self { related, lists }
    }
}

impl<F, G> TodoSource for DbTodoSource<F, G>
where
    F: Fn(&str) -> Vec<TodoBrief> + Send + Sync,
    G: Fn() -> Vec<TodoListBrief> + Send + Sync,
{
    fn related(&self, agent_id: &str) -> Vec<TodoBrief> {
        (self.related)(agent_id)
    }

    fn lists(&self) -> Vec<TodoListBrief> {
        (self.lists)()
    }

    fn name(&self) -> &str {
        "db-todo"
    }
}

/// **我的部门白板数据源** —— 把 `legion_core::board` 的读翻成 [`BoardSource`]（#1748）。
///
/// ## ⚠️ 一次读回两个 reading 的原料
///
/// `BoardSensor` 要 `board_charter` + `board_hint` 两个读数；`brief()` 一次给齐。
///
/// | 情况 | 返回 |
/// |---|---|
/// | 不在任何部门（或部门已归档） | `None` ⇒ 两个 reading 都不出 |
/// | 在部门里、没章程、三项全 0 | `Some(brief)`，但 `BoardSensor` 一个字也不出 |
/// | 读库失败 | `None`（log + 不 panic —— Sensor 契约） |
///
/// ⚠️ **不在任何部门不是错误**：很多 agent 还没被拉进部门（部署初期）。
/// 那不是「读失败」，但两者都不该往 prompt 里塞空块。
pub struct DbBoardSource {
    db: Arc<Db>,
}

impl DbBoardSource {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }
}

impl legion_core::sensing::BoardSource for DbBoardSource {
    fn brief(&self, agent_id: &str) -> Option<legion_core::sensing::BoardBrief> {
        let sec = match legion_core::board::section_of_agent(&self.db, agent_id) {
            Ok(Some(s)) => s,
            Ok(None) => return None,
            Err(err) => {
                tracing::warn!(
                    target: "legion::sensing",
                    agent = %agent_id,
                    %err,
                    "读部门白板的部门失败 —— 这个 agent 的 HUD 里不会有 board 段"
                );
                return None;
            }
        };

        let charters = match legion_core::board::charters(&self.db, &sec.id) {
            Ok(c) => c,
            Err(err) => {
                // ⚠️ 章程读失败不拖垮 hint —— 两件事，少一样就少一样
                tracing::warn!(
                    target: "legion::sensing",
                    agent = %agent_id,
                    %err,
                    "读部门章程失败 —— 这个 agent 的 HUD 里不会有 board_charter 行"
                );
                Vec::new()
            }
        };
        let charters = charters
            .into_iter()
            .map(|p| legion_core::sensing::BoardCharterBrief {
                title: p.title,
                body: p.body,
                version: p.version,
                // V15：注入带作者 —— `user` / `agent:<id>`
                author: match p.author_kind {
                    legion_core::domain::board::AuthorKind::User => "user".to_string(),
                    legion_core::domain::board::AuthorKind::Agent => {
                        format!("agent:{}", p.author_id)
                    }
                },
            })
            .collect();

        let hint = match legion_core::board::hint_counts(&self.db, &sec.id, agent_id) {
            Ok(h) => h,
            Err(err) => {
                tracing::warn!(
                    target: "legion::sensing",
                    agent = %agent_id,
                    %err,
                    "读部门白板计数失败 —— 这个 agent 的 HUD 里不会有 board_hint 行"
                );
                Default::default()
            }
        };

        Some(legion_core::sensing::BoardBrief {
            section_name: sec.name,
            lead: sec.lead_id.clone(),
            charters,
            hint,
        })
    }

    fn name(&self) -> &str {
        "db-board"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            // 2026-11-12：AgentProfile 加了 avatar（纯显示层，可改）
            avatar: None,
            // 2026-11-16：加了 model（逻辑名，#548 第 2 步）
            model: None,
            // 2026-11-16：加了 provider（#487，跟 model 成对）
            provider: None,
            // 2026-11-17：加了 effort（#612，跟 model / provider 同属用户偏好）
            effort: None,
            // 2026-12-13：加了 voice（#1510，音色偏好，跟 effort 同层）
            voice: None,
            // 2026-12-14：加了 note（备注标签，纯展示、不进上下文）
            note: None,
            // 2026-11-25：加了 git_email（提交签名用，跟 effort 同属「用户偏好」层）
            git_email: None,
            // 2026-11-26：加了 #848 的两个凭据字段（跟 git_email 同一层）
            git_username: None,
            git_remote_base: None,
            enabled: true,
        }
    }

    /// 没有组织 / 没有部门的 roster（省得每个用例都写一遍空 chart + 空部门表）
    fn roster_of(ps: Vec<AgentProfile>) -> impl AgentRoster {
        FsAgentRoster::new(
            move || Ok(ps.clone()),
            || Ok(OrgChart::default()),
            || Ok(BTreeMap::new()),
        )
    }

    fn sections(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(a, s)| (a.to_string(), s.to_string()))
            .collect()
    }

    #[test]
    fn roster_把_profile_翻成_peer() {
        let r = roster_of(vec![prof("adai", "阿呆"), prof("er", "er")]);
        let peers = r.peers();
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].id, "adai");
        assert_eq!(peers[0].name, "阿呆");
    }

    #[test]
    fn peer_带合法发信地址() {
        // 「怎么联系」不是拍脑袋拼的 —— 走的是 legion-mail 那份校验
        let r = roster_of(vec![prof("adai", "阿呆")]);
        let peers = r.peers();
        assert_eq!(peers[0].address.as_deref(), Some("adai@legion.local"));
    }

    #[test]
    fn id_拼不出合法地址时给空_且不影响别人() {
        // 目录名是用户起的，可以带空白 ⇒ 那不是一个合法的 local part。
        // 硬拼出来会让 agent 以为能发，到 send_msg 那里才报错。
        let r = roster_of(vec![prof("小 月", "小月"), prof("adai", "阿呆")]);
        let peers = r.peers();
        let bad = peers.iter().find(|p| p.id == "小 月").unwrap();
        assert_eq!(bad.address, None, "带空白的 id 拼不出合法地址");
        let ok = peers.iter().find(|p| p.id == "adai").unwrap();
        assert_eq!(
            ok.address.as_deref(),
            Some("adai@legion.local"),
            "一个人拼不出来不该拖累别人"
        );
    }

    #[test]
    fn roster_读失败返回空_不_panic() {
        // Sensor 的契约：不许 panic、读不到就返回空
        let r = FsAgentRoster::new(
            || Err(ProfileError::Root(std::io::Error::other("模拟磁盘坏了"))),
            || Ok(OrgChart::default()),
            || Ok(BTreeMap::new()),
        );
        assert!(r.peers().is_empty(), "读失败必须返回空而不是 panic");
    }

    // ══════════════════════════════════════════════════════════
    //  ⭐ #360：profile × org 的 join（部门那一半 2026-12-24 起读 DB）
    // ══════════════════════════════════════════════════════════

    #[test]
    fn 没有组织时_人照常列_只是没有部门和管理标记() {
        let r = roster_of(vec![prof("adai", "阿呆")]);
        let peers = r.peers();
        assert_eq!(peers.len(), 1, "没组织 ≠ 没人");
        assert!(peers[0].section.is_none());
        assert!(!peers[0].chief_of_staff);
    }

    #[test]
    fn join_能带出部门() {
        // 部门现在从 DB（board）来 —— roster 的第三个闭包
        let secs = sections(&[("adai", "开发")]);
        let r = FsAgentRoster::new(
            || Ok(vec![prof("adai", "阿呆")]),
            || Ok(OrgChart::default()),
            move || Ok(secs.clone()),
        );
        let peers = r.peers();
        assert_eq!(peers[0].section.as_deref(), Some("开发"));
    }

    #[test]
    fn join_能带出总管标记() {
        let org = OrgChart {
            chief_of_staff: Some("adai".into()),
        };
        let secs = sections(&[("adai", "开发"), ("er", "开发")]);

        let r = FsAgentRoster::new(
            || Ok(vec![prof("adai", "阿呆"), prof("er", "er")]),
            move || Ok(org.clone()),
            move || Ok(secs.clone()),
        );
        let peers = r.peers();
        let adai = peers.iter().find(|p| p.id == "adai").unwrap();
        let er = peers.iter().find(|p| p.id == "er").unwrap();
        assert!(adai.chief_of_staff, "总管要有标记");
        assert!(!er.chief_of_staff, "别人不该有");
        assert_eq!(adai.section.as_deref(), Some("开发"));
        assert_eq!(er.section.as_deref(), Some("开发"));
    }

    #[test]
    fn 组织读失败_人还是要列出来_只是没有部门() {
        // org.toml 坏了不该让「有哪些同事」也一起消失 ——
        // 那两件事的真源不同：人在 profiles，部门在 DB（board）
        let r = FsAgentRoster::new(
            || Ok(vec![prof("adai", "阿呆"), prof("er", "er")]),
            || Err(ProfileError::Root(std::io::Error::other("org.toml 坏了"))),
            || Ok(BTreeMap::new()),
        );
        let peers = r.peers();
        assert_eq!(peers.len(), 2, "⭐ 人还在（org 坏了不影响名单）");
        assert!(peers.iter().all(|p| p.section.is_none()));
        assert!(peers.iter().all(|p| !p.chief_of_staff));
    }

    #[test]
    fn 部门表读失败_人照常列_总管标记也还在() {
        // 部门读不到 ≠ 没人；也不该把总管那半丢掉
        let r = FsAgentRoster::new(
            || Ok(vec![prof("adai", "阿呆")]),
            || {
                Ok(OrgChart {
                    chief_of_staff: Some("adai".into()),
                })
            },
            || {
                Err(DbError::MigrationOutOfOrder {
                    module: "board".into(),
                    current: 0,
                    attempted: 1,
                })
            },
        );
        let peers = r.peers();
        assert_eq!(peers.len(), 1);
        assert!(peers[0].section.is_none(), "读不到部门表 ⇒ 只是没标签");
        assert!(peers[0].chief_of_staff, "org 那半边是好的，总管标记不能丢");
    }

    #[test]
    fn 部门里有不存在的_agent_不影响别人() {
        // board_section_member 里还挂着一个已经删掉的 agent（不对 profiles 建外键）
        let secs = sections(&[("已删除的", "开发"), ("adai", "开发")]);
        let org = OrgChart {
            chief_of_staff: Some("已删除的".into()),
        };

        let r = FsAgentRoster::new(
            || Ok(vec![prof("adai", "阿呆")]),
            move || Ok(org.clone()),
            move || Ok(secs.clone()),
        );
        let peers = r.peers();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].section.as_deref(), Some("开发"));
        assert!(!peers[0].chief_of_staff, "总管已不在，没人继承那个标记");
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
    // ── 部门白板数据源（#1748）──

    fn board_db() -> Arc<Db> {
        let db = Db::open_in_memory().unwrap();
        legion_core::todo::migrate(&db).unwrap();
        legion_core::board::migrate(&db).unwrap();
        Arc::new(db)
    }

    fn charter_in(
        sid: &str,
        title: &str,
        body: &str,
    ) -> legion_core::domain::board::BoardPostInput {
        use legion_core::domain::board::{BoardPostInput, PostKind};
        BoardPostInput {
            section_id: sid.into(),
            kind: PostKind::Charter,
            title: title.into(),
            body: body.into(),
            wish: None,
            why: None,
            evidence: None,
            scope: None,
            ask: None,
            cost: None,
            refs: vec![],
            urgent: false,
            valid_until: None,
            review_by: None,
            supersedes: None,
            reply_to: None,
        }
    }

    fn propose_in(sid: &str) -> legion_core::domain::board::BoardPostInput {
        use legion_core::domain::board::{BoardPostInput, Evidence, PostKind};
        BoardPostInput {
            section_id: sid.into(),
            kind: PostKind::Propose,
            title: "提议".into(),
            body: "展开".into(),
            wish: Some("我希望".into()),
            why: Some("依据".into()),
            evidence: Some(Evidence::Verified),
            scope: None,
            ask: None,
            cost: None,
            refs: vec![],
            urgent: false,
            valid_until: None,
            review_by: None,
            supersedes: None,
            reply_to: None,
        }
    }

    #[test]
    fn db_board_source_不在部门里_不出_brief() {
        use legion_core::sensing::BoardSource;
        let db = board_db();
        legion_core::board::create_section(&db, "开发", &["cet".to_string()], None).unwrap();
        let src = DbBoardSource::new(db);
        assert!(
            src.brief("没进部门的人").is_none(),
            "不在部门 ⇒ None（不编）"
        );
        assert_eq!(src.name(), "db-board");
    }

    #[test]
    fn db_board_source_读章程带作者_和三项计数() {
        use legion_core::domain::board::Author;
        use legion_core::sensing::BoardSource;
        let db = board_db();
        let sec = legion_core::board::create_section(
            &db,
            "开发",
            &["cet".to_string(), "er".to_string()],
            Some("er"),
        )
        .unwrap();
        let sid = &sec.section.id;
        // agent 写的章程（V15：作者 `agent:<id>`）
        let c1 = legion_core::board::create_post(
            &db,
            &charter_in(sid, "目标", "把白板做出来"),
            &Author::agent("cet"),
        )
        .unwrap();
        // er 发一条 propose ⇒ cet 的「新 propose」= 1
        legion_core::board::create_post(&db, &propose_in(sid), &Author::agent("er")).unwrap();

        let src = DbBoardSource::new(db.clone());
        let b = src.brief("cet").expect("在部门里");
        assert_eq!(b.section_name, "开发");
        assert_eq!(b.lead.as_deref(), Some("er"));
        assert_eq!(b.charters.len(), 1);
        assert_eq!(b.charters[0].author, "agent:cet");
        assert_eq!(b.charters[0].title, "目标");
        assert_eq!(b.charters[0].body, "把白板做出来");
        assert_eq!(b.hint.new_proposes, 1);
        assert_eq!(b.hint.my_open_proposes, 0);
        assert_eq!(b.hint.replied_to_mine, 0);

        // 用户写的另一条章程（改版带 supersedes；一份章程不变量下板上仍只 1 条）
        let mut c2 = charter_in(sid, "铁律", "先证据");
        c2.supersedes = Some(c1.id.clone());
        legion_core::board::create_post(&db, &c2, &Author::user()).unwrap();
        let b2 = src.brief("cet").expect("在部门里");
        assert_eq!(b2.charters.len(), 1, "永远只有一份当前章程");
        assert_eq!(b2.charters[0].author, "user");
        assert_eq!(b2.charters[0].title, "铁律");
        assert_eq!(b2.charters[0].body, "先证据");
    }
}
