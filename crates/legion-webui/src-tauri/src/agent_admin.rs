//! **agent 管理**的壳侧实现 —— 建 / 改 / 移除伙伴的三个副作用都在这。
//!
//! # 它解决什么（2026-12-07）
//!
//! 工具执行体（`legion_ides::agent_tool`）在 agent 进程内跑，它够得到
//! `FsProfileStore`，但**够不到这三件必须一起发生的事**：
//!
//! | 副作用 | 不做会怎样 |
//! |---|---|
//! | **重载路由表**（#654） | 新建 / 改完的 agent **发不出消息**，必须重启才自愈 |
//! | **写组织收尾**（#1102） | 删掉的人还挂在 `org.toml`；新人来了总管位没人顶 |
//! | **通知界面**（`domain:changed`） | 用户开着「伙伴」页看不见 agent 的改动 |
//!
//! 那三件都住在壳里（全局路由表 / `AppHandle`）⇒ 工具那边只能倒过来走
//! [`legion_core::ports::AgentAdmin`]。
//!
//! # ⚠️ 这是**同一份实现**，不是工具专用副本
//!
//! 界面的 IPC 命令（`create_agent` / `delete_agent` / `update_agent_nickname` /
//! `update_agent_tags`）和 agent 的工具调用**必须走同一条路**——
//! 两条各写一遍的后果是「工具建的 agent 改了模型不生效，界面建的就正常」，
//! 而那种 bug 只有真机上试才知道（#654 就是这条路断过一次）。
//!
//! ⇒ 业务都收在下面的 `create_profile` / `update_profile` / `delete_profile`，
//! IPC 命令和 [`TauriAgentAdmin`] 都只是**调用方**。
//!
//! # ⚠️⚠️ 这条推翻了 D8「分配不是工具」
//!
//! 原来 `main.rs` 那几条命令的注释写着「**这是平台 UI 动作，不是工具；
//! agent 结构上不该能删掉同伴**」。2026-12-07 用户拍了新边界：
//! **agent 要能管伙伴**。结构性保险改成「装配时给不给
//! [`TauriAgentAdmin`]」—— 给谁装，谁才有这四条工具。

use legion_core::ports::{AgentAdmin, AgentDraft, AgentPatch, AgentRemoval};
use legion_core::{AgentProfile, FsProfileStore, ProfileStore};
use std::sync::{Arc, OnceLock};

/// 移除 agent 前的「卸载运行态」钩子（#1523）。
///
/// 真实现住在壳的 `AgentService`（它够得到 `IdesAgentHost`）；这里只认这个形状。
/// 用闭包而不是直接持 `AgentService`：`agent_admin` 是工具侧/IPC 共用的薄层，
/// 不该反过来依赖装配层的具体类型（同 `DeliveryEnsurer` 的套路）。
type AgentUnloader = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

static AGENT_UNLOADER: OnceLock<AgentUnloader> = OnceLock::new();

/// `setup` 里注入卸载钩子（重复注入忽略，同 `TauriAgentAdmin::attach_app`）。
///
/// ⚠️ 没注入 = no-op（测试 / 极早期 / 没开 agent 能力的环境）：那些场景里
/// 本来就没有预热过的 host 要卸，rename 不会撞 redb 锁。
pub(crate) fn attach_agent_unloader(unloader: AgentUnloader) {
    if AGENT_UNLOADER.set(unloader).is_err() {
        eprintln!("[legion] agent 卸载钩子已经填过了 —— 忽略第二次");
    }
}

/// 工具侧的 `AgentAdmin` 实现 —— 壳的一层薄转手。
///
/// ## 为什么只是薄薄一层
///
/// 它**不做业务判断**（那是 `legion-core` 的 `FsProfileStore` / `org` 的活），
/// 只负责三件壳才做得到的事：调共享函数、发界面事件。
///
/// ⚠️ 它**不预热新 agent 的 host** —— 那件事走跟启动时同一条路：
/// `domain:changed(agents)` → 前端 `loadAgents()` + `prewarmAll()`。
/// 自己在这里造第二条预热路径，迟早跟启动那条漂开（「用哪条路径见到的
/// agent 决定它有什么能力」这个坑本项目踩过）。
pub struct TauriAgentAdmin {
    /// ⚠️ `AgentService::new` 跑在 `tauri::Builder::build()` **之前** ——
    /// 那时还拿不到 `AppHandle`（`doc_presenter` / `todo_notifier` 同一个坑）。
    /// 所以在 `setup` 里填一次（[`Self::attach_app`]）。
    app: std::sync::OnceLock<tauri::AppHandle>,
}

impl TauriAgentAdmin {
    pub fn new() -> Self {
        Self {
            app: std::sync::OnceLock::new(),
        }
    }

    /// `setup` 里填窗口句柄。**填第二次不算错**（同 `doc_presenter::attach_app`）。
    pub fn attach_app(&self, app: tauri::AppHandle) {
        if self.app.set(app).is_err() {
            eprintln!("[legion] agent_admin 的 AppHandle 已经填过了 —— 忽略第二次");
        }
    }

    /// 「伙伴名单变了」—— 让开着的界面自己刷（全量刷新，不做增量）。
    ///
    /// ⚠️ 没有 `AppHandle`（启动极早期 / 测试）⇒ **跳过并留一条**：
    /// 那时候本来也没有界面要刷。
    fn announce(&self) {
        let Some(app) = self.app.get() else {
            eprintln!("[legion] agent_admin: 还没有 AppHandle，跳过 domain:changed(agents)");
            return;
        };
        crate::change_events::emit_domain_changed(
            app,
            "agents",
            crate::change_events::ChangedBy::Agent,
        );
    }
}

impl Default for TauriAgentAdmin {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentAdmin for TauriAgentAdmin {
    fn list(&self) -> Result<Vec<AgentProfile>, String> {
        list_profiles()
    }

    fn create(&self, draft: AgentDraft) -> Result<AgentProfile, String> {
        let created = create_profile(draft)?;
        self.announce();
        Ok(created)
    }

    fn update(&self, id: &str, patch: AgentPatch) -> Result<AgentProfile, String> {
        let updated = update_profile(id, patch)?;
        self.announce();
        Ok(updated)
    }

    fn delete(&self, id: &str) -> Result<AgentRemoval, String> {
        let removed = delete_profile(id)?;
        self.announce();
        Ok(removed)
    }
}

// ─────────────────────────── 共享业务 ───────────────────────────

/// 列出全部 agent（界面和工具**同一个实现**）。
pub(crate) fn list_profiles() -> Result<Vec<AgentProfile>, String> {
    FsProfileStore::new(legion_core::default_profiles_root())
        .list()
        .map_err(|e| e.to_string())
}

/// 建一个 agent（= 建一个房间）。
///
/// ## 跟 `create_agent` 命令逐字同源
///
/// `create_agent` 现在只是把参数打包成 [`AgentDraft`] 再调这里 ——
/// 校验（id 格式 / 保留名 / 重名 / 标签长度）全在 core 的 store 里，
/// 模型默认在 [`resolve_new_agent_model`]。
pub(crate) fn create_profile(draft: AgentDraft) -> Result<AgentProfile, String> {
    let (model, provider, effort) =
        resolve_new_agent_model(draft.model, draft.provider, draft.effort)?;

    // ⚠️⚠️ **必须走 `apply_agent_write`**（#654）——
    //    直接 `store.create()` 只写盘、不重载路由表 ⇒ 新建的 agent 立刻发不出消息。
    let roots = legion_core::Roots::detect();
    let created = crate::model_cmds::apply_agent_write(&roots, |store| {
        store
            .create(
                &draft.id,
                &draft.nickname,
                draft.personality,
                model,
                provider,
                effort,
            )
            .map_err(|e| e.to_string())
    })?;

    // ⭐ 组织里还没有总管 ⇒ 刚建的这个顶上（#1102）。失败不影响创建。
    crate::org_cmds::ensure_chief_after_create(&draft.id);

    Ok(created)
}

/// 改一个 agent 的**可改字段**（昵称 / 评价 / 模型三件套）。
///
/// ## ⚠️ `patch` 里的 `None` = **保持原值**（不是清空）
///
/// `ProfileStore::update_model` 的原始语义是「三个字段一起写，`None` 就是清空」——
/// 那对「只想改 effort」的调用方是灾难（会把 model/provider 一起抹掉）。
/// 所以这里**先读现状再补齐**，把「不传 = 不改」这个 patch 语义收在这一层。
/// （判据：`Option` 在 patch 里只有一个意思；要清空有专门的入口，不靠 `None` 兼职。）
///
/// ## 为什么三次写入放在**一个** `apply_agent_write` 里
///
/// 路由表是**整表重载**（读盘 → 替换）—— 分三次调就是三次重载，
/// 而且中间那两次读到的是一半新一半旧的快照。一次闭包里写完，一次重载。
///
/// ⚠️ 中途失败时前面的字段**已经落盘**（闭包里没法回滚磁盘）——
/// 错误信息里说清楚，别让人以为整件事没发生。
pub(crate) fn update_profile(id: &str, patch: AgentPatch) -> Result<AgentProfile, String> {
    if patch.is_empty() {
        return Err("一个字段都没给 —— 没东西可改".to_string());
    }

    let roots = legion_core::Roots::detect();
    let store = FsProfileStore::new(roots.profiles());

    // 先读现状：改模型三件套时要沿用没传的那两项（见上面的 patch 语义）。
    // ⚠️ `NotFound` 要在这里就说人话 —— 别等到写的时候才报 store 的内部错误。
    let Before {
        model: cur_model,
        provider: cur_provider,
        effort: cur_effort,
        ..
    } = read_before(&store, id)?;

    crate::model_cmds::apply_agent_write(&roots, |store| {
        let mut written: Option<AgentProfile> = None;

        if let Some(nickname) = patch.nickname.as_deref() {
            written = Some(
                store
                    .update_nickname(id, nickname)
                    .map_err(|e| format!("改昵称失败：{e}"))?,
            );
        }
        if let Some(tags) = patch.tags.as_ref() {
            written = Some(
                store
                    .update_tags(id, tags.clone())
                    .map_err(|e| format!("改评价失败：{e}"))?,
            );
        }
        if patch.model.is_some() || patch.provider.is_some() || patch.effort.is_some() {
            // ⚠️ 三件套**一起写**：没传的沿用现状，传了的换掉。
            written = Some(
                store
                    .update_model(
                        id,
                        patch.model.clone().or(cur_model.clone()),
                        patch.provider.clone().or(cur_provider.clone()),
                        patch.effort.or(cur_effort),
                    )
                    .map_err(|e| format!("改模型失败：{e}"))?,
            );
        }

        written.ok_or_else(|| "没有可写字段".to_string())
    })
}

/// 读现状要用到的那四项（只挑模型三件套 —— 「只补没传的」）。
struct Before {
    model: Option<String>,
    provider: Option<String>,
    effort: Option<legion_core::local_server::model_routes::ModelEffort>,
}

fn read_before(store: &FsProfileStore, id: &str) -> Result<Before, String> {
    let profile = store
        .get(id)
        .map_err(|e| format!("读 {id} 的档案失败：{e}"))?
        .ok_or_else(|| format!("没有这个 agent：{id}"))?;
    Ok(Before {
        model: profile.model,
        provider: profile.provider,
        effort: profile.effort,
    })
}

/// 让一个 agent 离开 —— **移进回收站**（不是 `rm -rf`）。
///
/// ## ⚠️⚠️ 总管不能删
///
/// 判据是 `org.toml` 里**原样写着的那个值**（不做 `resolve_chief` —— 那需要名册，
/// 而这里只需要拦一条）。删掉总管会让总管位指向死人（`Stale`），
/// 下一个新建的才会顶上 —— 中间那段时间组织是悬空的。
/// 要换人就先 `org_set_chief`，再删。
///
/// ## ⚠️ 读组织失败 ⇒ **拒绝删**（fail-closed）
///
/// 读不出组织就不知道谁是总管，这时候删人可能删到总管。
/// 判据跟 `mail` 那边一样：**看不清的时候选那个会报错的**，
/// 而不是「大概是安全的」。
pub(crate) fn delete_profile(id: &str) -> Result<AgentRemoval, String> {
    match crate::org_cmds::configured_chief() {
        Ok(Some(chief)) if chief == id => {
            return Err(format!(
                "`{id}` 是现在的总管（`org.toml` 里写着）—— 先把总管换成别人再移除"
            ))
        }
        Ok(_) => {}
        Err(e) => {
            return Err(format!(
                "读组织配置失败，不知道谁是总管 ⇒ 不敢移除（怕删到总管）：{e}"
            ))
        }
    }

    // ⭐⭐ **先卸载运行态，再 rename**（#1523）—— 顺序是这件事的全部：
    //
    // 已被预热过的 agent 持着 `memory.redb` 的文件锁。整目录 rename 进废纸篓时，
    // Windows 会报 `os error 5`（拒绝访问），macOS 上也可能留下一个「目录已挪走、
    // 但内存里的 host 还在跑」的野实例。必须先让它的后台循环停下、把 redb 句柄
    // 放掉，rename 才安全。
    //
    // ⚠️ 放在总管检查**之后**：不能删的人（总管）连卸载都不该发生。
    // ⚠️ 卸载失败 ⇒ **不碰盘上的数据**、带原因返回：否则 Windows 上又会退化成
    //    一句莫名其妙的 `os error 5`，把真原因藏起来。
    if let Some(unloader) = AGENT_UNLOADER.get() {
        unloader(id).map_err(|e| format!("移除前卸载 agent 运行态失败（没动盘上的数据）：{e}"))?;
    }

    // ⭐⭐ rename 前最后一道、无条件的锁探测（#1523 返工）
    //
    // 为什么要无条件（不只在 unloader 存在时）：钩子漏注入（setup 少一行）时 destroy
    // 根本不会被调用，上面那段直接跳过 —— 这时若不在 rename 前拦一道，又会退化成
    // 老「创建失败：拒绝访问」，跟没修一样、还查不出原因。这道探测让两种根因各有
    // 明确文案：钩子漏注入 ⇒ 这里报「锁未释放」，持有者没 drop 干净 ⇒ destroy 内部报。
    // 判据与副作用控制都在 legion_ides::assert_memory_db_unlocked 单一事实源里。
    let profiles_root = legion_core::default_profiles_root();
    legion_ides::assembly::assert_memory_db_unlocked(profiles_root.join(id))
        .map_err(|e| format!("移除前确认 memory.redb 锁已释放失败（没动盘上的数据）：{e}"))?;

    let store = FsProfileStore::new(profiles_root);
    let trash = store.delete(id).map_err(|e| e.to_string())?;

    // ⭐ 人没了是个事件：`org.toml` 里也得抹掉他（#1102）。失败只 warn，不回滚。
    crate::org_cmds::forget_agent_in_org(id);

    Ok(AgentRemoval {
        id: id.to_string(),
        trash,
    })
}

/// ⭐⭐ **新建 agent 时用什么模型** —— 用户没传就补平台默认（#649）。
///
/// 这层只做一件事：**拿到清单缓存**，然后交给纯函数
/// [`crate::model_refresh::fill_default_model`] 判定。
/// 判据和边界都在那个纯函数里（那里有测试）；这里只管「缓存从哪来」。
///
/// （从 `main.rs` 搬过来的 —— 实现一字未改，只是现在两个调用方共用。）
fn resolve_new_agent_model(
    model: Option<String>,
    provider: Option<String>,
    effort: Option<legion_core::local_server::model_routes::ModelEffort>,
) -> Result<crate::model_refresh::AgentModelTriple, String> {
    // 调用方给了 model ⇒ 根本不用读缓存（快速路径，也避免缓存坏了挡住正常创建）
    let cached = if model.is_none() {
        let data_root = legion_core::Roots::detect().data().to_path_buf();
        match crate::model_refresh::load_cached(&data_root) {
            Ok(c) => c,
            Err(e) => return Err(format!("读模型清单缓存失败：{e}")),
        }
    } else {
        None
    };

    crate::model_refresh::fill_default_model(model, provider, effort, cached.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一个字段都没给的 patch **不能**走到写盘 —— 空操作静默成功是最坏的一种。
    #[test]
    fn empty_patch_is_rejected() {
        let e = update_profile("whoever", AgentPatch::default()).unwrap_err();
        assert!(e.contains("一个字段都没给"), "{e}");
    }

    /// `AgentPatch::is_empty` 的判据本身：任一字段有值就不算空。
    #[test]
    fn patch_empty_predicate() {
        assert!(AgentPatch::default().is_empty());
        assert!(!AgentPatch {
            nickname: Some("小新".into()),
            ..Default::default()
        }
        .is_empty());
        assert!(!AgentPatch {
            tags: Some(vec![]),
            ..Default::default()
        }
        .is_empty());
    }
}
