//! **组织关系（总管 / 部门）的 IPC 转发**（#1102）。
//!
//! ══════════════════════════════════════════════════════════════
//! 这个文件在做的事：**翻译 + 编排**
//! ══════════════════════════════════════════════════════════════
//! AGENTS.md §3「壳归壳」：壳里**不写业务逻辑**。这里只有三件事：
//!
//! 1. 把两个 store（`FsOrgStore` / `FsProfileStore`）读出来，交给 core；
//! 2. 把 core 的 [`ChiefLookup`] 翻译成前端能吃的 JSON；
//! 3. 把 `Result` 翻译成「给前端的错误串」。
//!
//! 「谁是总管」「谁不能当总管」「脏 id 不能写盘」—— **全部在 core 里**
//! （`legion_core::org`），一行都不许搬到这儿。
//!
//! ══════════════════════════════════════════════════════════════
//! ⚠️ 为什么这里要**同时读两个 store**
//! ══════════════════════════════════════════════════════════════
//! 「总管」这个概念跨两个文件：
//!
//! ```text
//! ~/.legion/org.toml              ← 记的是「谁是」（chief_of_staff）
//! ~/.legion/profiles/<id>/        ← 记的是「有没有这个人」
//! ```
//!
//! 只读 `org.toml` 会得到一个可能指向死人的 id（`ChiefLookup::Stale`）。
//! ⇒ **必须两份都读**才能回答「有效总管是谁」。
//!
//! ⚠️ 但这里**不做判断** —— 判断是 `OrgChart::resolve_chief` 干的，
//! 这里只是把「人还在不在」这个事实递进去。
//!
//! ══════════════════════════════════════════════════════════════
//! ⚠️ 不缓存，每次现读
//! ══════════════════════════════════════════════════════════════
//! 同 `agent_cmds.rs` 里那条判据：**便宜的事实就现查，别引入会漏的缓存**。
//! `org.toml` 最多几十行、`profiles/` 最多几十个目录 —— 一次 IPC 读一遍
//! 是微秒级的事，而缓存会带来「用户改了文件、界面不认」这种**静默过期**。
//!
//! ⚠️ 特别注意：`org.toml` 是**用户可能手改的文件**，缓存连 invalidation
//! 的钩子都找不到（没有 watcher）—— 那就更不该缓存。

use std::collections::BTreeMap;

use legion_core::fs_org_store::FsOrgStore;
use legion_core::fs_profile_store::FsProfileStore;
use legion_core::org::{ChiefLookup, OrgChart};
// ⚠️ 两个 trait 必须 in scope —— `read` / `write` / `list` 都挂在 trait 上，
//    只在结构体上找不到（编译器会提示，但值得写一句：这是 Rust 的老兵坑）。
use legion_core::{OrgStore, ProfileStore};

/// ⭐ **总管的三态** —— 跨 IPC 的形状。
///
/// ## ⚠️ 为什么前端拿到的是三个 variant 而不是 `string | null`
///
/// 因为 `null` 会把两件事压成一件（见 [`ChiefLookup`] 的文档）：
///
/// - `vacant` —— 还没有总管，正常回退（默认打开第一个 agent）
/// - `stale` —— **配了个人，那个人已经没了** ⇒ 界面该提示用户
///
/// 前端要是只拿到 `null`，第二种情况就永远没人知道。
///
/// `kind` 用小写（`chief` / `vacant` / `stale`），跟前端其它 discriminated union 一致。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ChiefView {
    /// 有效总管。
    Chief { id: String },
    /// 没有总管 —— 默认状态。
    Vacant,
    /// 配了人，但那个人已经不在名单里。
    Stale { id: String },
}

impl From<ChiefLookup> for ChiefView {
    fn from(c: ChiefLookup) -> Self {
        match c {
            ChiefLookup::Chief(id) => Self::Chief { id },
            ChiefLookup::Vacant => Self::Vacant,
            ChiefLookup::Stale(id) => Self::Stale { id },
        }
    }
}

/// 一次 `org_get` 的完整回执。
#[derive(Debug, Clone, serde::Serialize)]
pub struct OrgView {
    /// 部门 → 成员 id。
    ///
    /// ⚠️ `BTreeMap` 出去是有序的（按部门名），前端**不用再排**。
    pub sections: BTreeMap<String, Vec<String>>,

    /// 谁是总管（三态）。
    pub chief: ChiefView,

    /// `org.toml` 在磁盘哪儿 —— 给界面显示「配置存在哪」。
    ///
    /// ⚠️ 文件可能**还不存在**（从没设过总管 / 部门），这时仍然给出路径
    /// （用户点「打开配置目录」时目录得先建出来）。
    pub path: String,
}

// ─────────────────────────────────────────────────────────────
// 内部：两个 store 的读取
// ─────────────────────────────────────────────────────────────

fn org_store() -> FsOrgStore {
    // ⚠️ 路径的算法只有一个事实源（`paths::Roots::detect()`）——
    //    别在这儿自己拼 `~/.legion/org.toml`。
    FsOrgStore::new(legion_core::default_org_toml_path())
}

fn read_org() -> Result<OrgChart, String> {
    // ⚠️ `FsOrgStore::read` 已经把「文件不存在」和「解析失败」都处理成空组织
    //    （并留痕），所以这里拿到的 `Err` 只有真正的 IO 失败。
    org_store().read().map_err(|e| e.to_string())
}

/// ⭐ **现在的总管是谁** —— `org.toml` 里原样写着的那个值（`None` = 没设）。
///
/// ## ⚠️ 给谁用、为什么不做 `resolve_chief`
///
/// `agent_admin::delete_profile` 的「不能删总管」判据。它只需要回答
/// 「配置里写的是不是你」，不需要名册（`resolve_chief` 要名册，那是界面那边的事）。
///
/// ## ⚠️ 读失败 ⇒ `Err`，**不要**退化成 `None`
///
/// 退化成 `None` 的语义是「没有总管」⇒ 于是谁都能删 —— 那是 **fail-open**：
/// 一个读配置的 IO 错误会把「不能删总管」这条静默解掉。
/// 调用方拿到 `Err` 会拒绝删除，宁可报错。
pub(crate) fn configured_chief() -> Result<Option<String>, String> {
    read_org().map(|c| c.chief_of_staff)
}

fn read_agents() -> Result<Vec<legion_core::domain::AgentProfile>, String> {
    FsProfileStore::new(legion_core::default_profiles_root())
        .list()
        .map_err(|e| e.to_string())
}

/// 把「读出来的两份东西」拼成一次回执。
///
/// ## ⚠️ 为什么收 `&[String]` 而不是 `&[AgentProfile]`
///
/// 判定只需要**一个事实**：「这个 id 在不在名单里」。收整个 `AgentProfile`
/// 等于让这个函数顺手能拿到昵称/头像/人格 —— 而那些东西跟「谁是总管」无关，
/// 多一个能拿到的东西就多一条将来被误用的路。
///
/// 好处还有：单测里不用造完整的 `AgentProfile`（它的字段很多且没有 `Default`）。
fn view_of(chart: OrgChart, agent_ids: &[String]) -> OrgView {
    // ⚠️ 严格判定：`a == id`（不是前缀、不是昵称）。
    //    宽容匹配会把别人的名字当成本人 —— 那比找不到更糟。
    let chief = chart.resolve_chief(|id| agent_ids.iter().any(|a| a == id));

    OrgView {
        sections: chart.sections,
        chief: chief.into(),
        path: legion_core::default_org_toml_path().display().to_string(),
    }
}

/// `list_agents` 那份结果里抽出 id（**只抽 id**，见 [`view_of`] 的理由）。
fn agent_ids() -> Result<Vec<String>, String> {
    read_agents().map(|v| v.into_iter().map(|a| a.id).collect())
}

// ─────────────────────────────────────────────────────────────
// IPC
// ─────────────────────────────────────────────────────────────

/// ⭐ **读组织关系 + 谁是总管**。
///
/// ## 形状（同 `list_agents`）
///
/// **不含逻辑**：两份 store 读出来，交给 core 判定，把结果转出去。
#[tauri::command]
pub fn org_get() -> Result<OrgView, String> {
    let chart = read_org()?;
    let ids = agent_ids()?;
    Ok(view_of(chart, &ids))
}

/// ⭐ **设 / 清总管**。
///
/// ## 参数
///
/// · `agent_id = Some("er")` ⇒ 把 er 设为总管（**覆盖**，总管全局唯一）
/// · `agent_id = None` ⇒ 清空总管
///
/// ## ⚠️ 校验在 core，这里只转发
///
/// 「这个人必须存在」是 `OrgChart::set_chief` 判的 —— 壳里再判一遍就是第二份规则，
/// 将来加 CLI 又一份，三份必然漂移。
///
/// ## ⚠️ 返回完整 `OrgView` 而不是 `()`
///
/// 前端拿到回执就能**一次刷新到位**（部门 + 总管 + 路径），
/// 不用「设完再 get 一次」——那是两次 IPC 和两个可能不同步的快照。
#[tauri::command]
pub fn org_set_chief(agent_id: Option<String>) -> Result<OrgView, String> {
    let store = org_store();
    let mut chart = store.read().map_err(|e| e.to_string())?;
    let ids = agent_ids()?;

    chart
        .set_chief(agent_id.as_deref(), |id| ids.iter().any(|a| a == id))
        .map_err(|e| e.to_string())?;

    store.write(&chart).map_err(|e| e.to_string())?;

    Ok(view_of(chart, &ids))
}

// ─────────────────────────────────────────────────────────────
// 给 main.rs 的 create_agent / delete_agent 用（不是 IPC）
// ─────────────────────────────────────────────────────────────

/// ⭐ **组织还没有总管 ⇒ 让新来的这位顶上**（#1102）。
///
/// 判据（煊 2026-11-27）：**第一个创建的 agent 就是总管**。
/// 为什么现在可以自动指定 —— 见 `legion_core::org` 里 `chief_of_staff` 的注释
/// （总管从「装饰身份」变成了「邮局的默认收件人」）。
///
/// ## ⚠️ 失败了**不能让创建失败**
///
/// 用户建 agent 是主操作，写组织文件是附带收尾。这里只 `warn`，不往上抛 ——
/// 同 `apply_agent_write` 那条「一次操作别因为附带项而整个回滚」的思路。
///
/// ## ⚠️ 只有**真的没有总管**才动
///
/// `chief_of_staff.is_some()` 就原样返回，**包括它指向一个已经不在的人**（Stale）。
/// 理由：Stale 说明用户**明确设过**那个人 —— 自动让新人接管是「猜用户意图」，
/// 而这个猜错会让用户莫名其妙地丢掉他设过的位置。
/// 正常流程下也不会留 Stale：删人时 [`forget_agent_in_org`] 已经清空了。
pub(crate) fn ensure_chief_after_create(agent_id: &str) {
    let store = org_store();

    let mut chart = match store.read() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[legion] 新建 agent 后读 org.toml 失败 —— 总管位没设上（不影响这位 agent 本身） (agent={agent_id}): {e}");
            return;
        }
    };

    if chart.chief_of_staff.is_some() {
        return;
    }

    chart.chief_of_staff = Some(agent_id.to_string());

    if let Err(e) = store.write(&chart) {
        eprintln!("[legion] 组织里还没有总管，但写 org.toml 失败了（agent={agent_id}）：{e} —— 手动设一下吧");
    }
}

/// ⭐ **这个人没了** —— 从 `org.toml` 里抹掉他（部门 + 可能的总管位）。
///
/// 判据：**「人没了」是一个事件**，不是一个「记得调两个方法」的约定。
/// 见 [`OrgChart::forget_agent`] 的文档。
///
/// ## ⚠️ 只在真变了才写盘
///
/// 删一个「不在任何部门、也不是总管」的人 → 文件内容一模一样 ⇒ 不写。
/// 少一次写盘就少一次「原子写失败」的可能，也少一次 mtime 变化。
///
/// ## ⚠️ 失败只 warn
///
/// 同 [`ensure_chief_after_create`]：删人是主操作，org.toml 收尾失败不该回滚它。
/// 但**必须留痕** —— 否则 `org.toml` 里会留一个指向死人的 id，没人知道为什么。
pub(crate) fn forget_agent_in_org(agent_id: &str) {
    let store = org_store();

    let mut chart = match store.read() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[legion] 删 agent 后读 org.toml 失败 —— 它可能还留在部门/总管位上 (agent={agent_id}): {e}");
            return;
        }
    };

    let before = chart.clone();
    let was_chief = chart.forget_agent(agent_id);

    if chart == before {
        return;
    }

    if let Err(e) = store.write(&chart) {
        eprintln!(
            "[legion] 删 agent 后写 org.toml 失败（agent={agent_id}, was_chief={was_chief}）：{e} —— 它可能还留在部门/总管位上"
        );
        return;
    }

    if was_chief {
        eprintln!(
            "[legion] 删掉的这位是总管（{agent_id}）—— 总管位已空，下一个新建的 agent 会顶上"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chief_view_三态各自翻译对() {
        assert!(matches!(
            ChiefView::from(ChiefLookup::Chief("er".into())),
            ChiefView::Chief { .. }
        ));
        assert!(matches!(
            ChiefView::from(ChiefLookup::Vacant),
            ChiefView::Vacant
        ));
        assert!(matches!(
            ChiefView::from(ChiefLookup::Stale("死人".into())),
            ChiefView::Stale { .. }
        ));
    }

    /// ⚠️ 反空转：确认 `stale` 真的带出了那个 id，而不是空壳
    #[test]
    fn chief_view_stale_带出那个死_id() {
        let v = ChiefView::from(ChiefLookup::Stale("已删除的".into()));
        match v {
            ChiefView::Stale { id } => assert_eq!(id, "已删除的"),
            other => panic!("应该是 Stale，实际是 {other:?}"),
        }
    }

    #[test]
    fn view_of_把总管判成三态_而不是只看配置() {
        // 名单里只有 er
        let ids = vec!["er".to_string()];

        let chart = OrgChart {
            chief_of_staff: Some("er".into()),
            ..Default::default()
        };
        assert!(matches!(
            view_of(chart, &ids).chief,
            ChiefView::Chief { .. }
        ));

        let chart = OrgChart {
            chief_of_staff: Some("查无此人".into()),
            ..Default::default()
        };
        assert!(
            matches!(view_of(chart, &ids).chief, ChiefView::Stale { .. }),
            "⚠️ 配置里写了但人不在 ⇒ 必须是 stale，不能是 vacant（也不是 chief）"
        );

        let chart = OrgChart::default();
        assert!(matches!(view_of(chart, &ids).chief, ChiefView::Vacant));
    }

    /// ⚠️ 严格判定：不能把「名字里有相同的字」当成本人
    #[test]
    fn view_of_不会把名字前缀当成同一个人() {
        let ids = vec!["er".to_string()];
        let chart = OrgChart {
            chief_of_staff: Some("e".into()), // er 的前缀
            ..Default::default()
        };
        assert!(
            matches!(view_of(chart, &ids).chief, ChiefView::Stale { .. }),
            "前缀匹配到这里就会误判成人还在"
        );
    }
}
