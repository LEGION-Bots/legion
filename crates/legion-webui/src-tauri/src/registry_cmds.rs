//! ⭐ **MCP 订阅源 + hub 缓存的 IPC 转发** —— issue #355 / P2。
//!
//! ## ⚠️ 铁律回顾（AGENTS.md §1.2）
//!
//! > `src-tauri/` **只放窗口 + IPC 转发**。业务逻辑一律不进壳。
//!
//! 所以这个文件里**一行业务判断都不该有**：
//! 没有「缺省给哪几个源」、没有「什么算合法 id」、没有「缓存过期了没」。
//! 那些全在 `legion-core`（`registries.rs` / `mcp::hub_cache.rs`，含 23 条单测）。
//!
//! 判据（每个 `if` 都该问一句）：「这是格式问题还是业务问题？」
//! - `map_err` 把 `String` 错误转出去 ⇒ **格式**
//! - 「文件不存在要不要给默认值」 ⇒ **业务**（住 `core_registries::load` 的调用方语义里，
//!   见 [`list_mcp_registries`] 的注释：这里只做 `Option → 默认` 的**一步**
//!   选择，选择本身由 core 的 `default_list()` 定义）
//!
//! ## ⚠️ 参数名是 snake_case，但**前端传 camelCase**
//!
//! Tauri 2 的 `#[tauri::command]` wrapper 带 `rename_all = "camelCase"`
//! ⇒ 前端传 `{ sourceId }` 才对。**我们不许在这里手动转**（那个坑踩过：
//! `Option` 参数找不到时静默变 `None`，然后不报错、写错数据）。
//!
//! ## 字段名的 camelCase 靠 serde，不靠手写
//!
//! 前端 `RegistryInfo.secretRef` / `HubCacheInfo.fetchedAt`
//! ↔ Rust `Registry.secret_ref` / `HubCache.fetched_at`，
//! 由 `#[serde(rename_all = "camelCase")]` 转（在类型上，不是逐字段 `rename`）——
//! 漏一个的下场是「读回来永远是 `None`」（`preferences.rs` 踩过）。

use legion_core::mcp::hub_cache::{self, HubCache};
use legion_core::paths::Roots;
use legion_core::registries as core_registries;
use legion_core::registries::{Registry, RegistryList};
use serde::{Deserialize, Serialize};

/// 数据根（`~/.legion`）。
fn data_root() -> std::path::PathBuf {
    Roots::detect().data().to_path_buf()
}

/// hub 缓存目录（`~/.legion/mcp/hub-cache/`）。
fn cache_dir() -> std::path::PathBuf {
    Roots::detect().hub_cache()
}

/// 订阅源的 **wire 形状**（跨 IPC 用）。
///
/// ## ⚠️ 为什么要单独一个类型，不复用 `core_registries::Registry`
///
/// 判据：**跨 IPC 的形状是契约，不是领域类型。** 领域类型将来可能长出
/// 只在 Rust 侧有意义的东西（比如内部状态、缓存句柄）——
/// 那些一旦出现在 `Registry` 上，就会**自动**变成前端契约的一部分
/// （因为序列化是全量出去的），而且没人会注意到契约变了。
///
/// 这里显式列一遍 = 改契约必须来改这个文件。代价是多十几行；
/// 收益是「前端看到的字段」是**能一眼读完**的。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryWire {
    pub id: String,
    pub name: String,
    /// `null` = 内置源（地址不暴露：不落盘、不过 IPC）
    pub url: Option<String>,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// ⚠️ secrets 里的**名字**，不是真值（结构上装不下真值）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_fetched_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// `enabled` 缺省 `true` —— ⚠️ 必须独立函数（serde 的 `default = "路径"`）。
fn enabled_by_default() -> bool {
    true
}

impl From<Registry> for RegistryWire {
    fn from(r: Registry) -> Self {
        Self {
            id: r.id,
            name: r.name,
            url: r.url,
            enabled: r.enabled,
            secret_ref: r.secret_ref,
            last_fetched_at: r.last_fetched_at,
            last_error: r.last_error,
        }
    }
}

impl From<RegistryWire> for Registry {
    fn from(w: RegistryWire) -> Self {
        Self {
            id: w.id,
            name: w.name,
            url: w.url,
            enabled: w.enabled,
            secret_ref: w.secret_ref,
            last_fetched_at: w.last_fetched_at,
            last_error: w.last_error,
        }
    }
}

/// ⭐ 读订阅源列表。
///
/// ## ⚠️ 文件不存在 ⇒ 返回**默认的内置源**（精选 = dgc 自营 registry），不是空数组
///
/// 「没配过」和「用户删光了」是两件事：
///
/// | 磁盘状态 | `core_registries::load` | 这里返回 | 为什么 |
/// |---|---|---|---|
/// | 文件不存在 / 空 | `Ok(None)` | `default_list()` | 首次启动要有东西可用 |
/// | 文件在，`registries = []` | `Ok(Some(空))` | **空数组** | 用户真的删光了，别塞回来 |
/// | 文件坏了 | `Err` | ⚠️ 见下 | |
///
/// ⚠️ **坏了也不抛前端** —— 跟 `read_preferences` 同一个决定：
/// 一份读不出来的订阅清单不该让整个设置界面打不开。
/// 但**也不静默**：打一条带路径和原因的日志（用户报「源没了」时这是唯一线索），
/// 同时退化成默认清单（至少能拉）。
fn err_ctx(what: &str, e: String) -> String {
    let msg = format!("{what}：{e}");
    eprintln!("[legion] {msg}");
    msg
}

#[tauri::command]
pub fn list_mcp_registries() -> Vec<RegistryWire> {
    let root = data_root();
    let picked = match core_registries::load(&root) {
        Ok(Some(list)) => list.registries,
        Ok(None) => core_registries::default_list().registries,
        Err(e) => {
            // ⚠️ 不静默：坏文件是最容易被误判成「用户删了源」的一种
            eprintln!(
                "[legion] 订阅源读取失败（{}），本次退化为默认清单：{e}",
                core_registries::path(&root).display()
            );
            core_registries::default_list().registries
        }
    };
    picked.into_iter().map(RegistryWire::from).collect()
}

/// ⭐ 整份覆盖写订阅源。
///
/// ⚠️ **校验失败要抛**（`Err` 会让前端看到原文）—— 这不是"读不到就算了"，
/// 是用户刚点保存：静默成功等于告诉他「存住了」，而下次启动就没了。
#[tauri::command]
pub fn save_mcp_registries(registries: Vec<RegistryWire>) -> Result<(), String> {
    let list = RegistryList {
        registries: registries.into_iter().map(Registry::from).collect(),
        unknown: Default::default(),
    };
    core_registries::save(&data_root(), &list).map_err(|e| err_ctx("订阅源保存失败", e))
}

/// ⭐ 读一个源的 hub 缓存。
///
/// ## ⚠️ 三个返回值，别合并
///
/// | 磁盘 | 返回 | 界面该说什么 |
/// |---|---|---|
/// | 没有文件 | `Ok(None)` → 前端 `null` | 「还没拉过」（给一个拉取按钮） |
/// | `entries: []` | `Some(HubCache{entries:[]})` | 「拉过了，这个源里什么都没有」 |
/// | 坏了 | `Err` → 前端看到错误 | 如实报错 + 重试 |
///
/// 前两者混成 `[]` 的后果：界面显示「0 个可装的」，用户以为源坏了去删源。
#[tauri::command]
pub fn get_mcp_hub_cache(source_id: String) -> Result<Option<HubCache>, String> {
    hub_cache::read_cache(&cache_dir(), &source_id)
        .map_err(|e| err_ctx(&format!("读 hub 缓存 {source_id:?} 失败"), e))
}

/// ⭐⭐ **记一次拉取结果**（#473 / S4）—— 成功写时间、失败写原因。
///
/// # 为什么必须在 Rust 侧读-改-写
///
/// `registries.toml` 是一份**整文件**。前端拿着它渲染，然后去掉一次网络
/// （可能几秒），回来再整份存回去 —— 中间要是有人改了别的源，就被覆盖了。
///
/// 这里在**同一次调用里**读-改-写，窗口小到只有这一条命令的执行时间。
///
/// ## ⚠️ 为什么失败也记
///
/// 只记成功的话，界面分不清两件事：
///
/// | 症状 | 真相 |
/// |---|---|
/// | 从没拉过（`last_fetched_at` 空）| 用户没点过 |
/// | 一直失败（有时间 + `last_error`）| 点了，但源挂了 |
///
/// 混成一句「还没拉过」，用户会一直以为是自己没点。
///
/// ## 参数
///
/// - `ok = true` ⇒ 记 `lastFetchedAt = now`，**清掉** `lastError`
///   （拉成功了，旧错误就不再是当前状态 —— 留着会让人以为它还在坏）
/// - `ok = false` ⇒ 只记 `lastError`，**不动** `lastFetchedAt`
///   （「上次成功是什么时候」是独立信息，被一次失败冲掉就没了）
#[tauri::command]
pub fn mark_mcp_registry_fetched(
    source_id: String,
    ok: bool,
    error: Option<String>,
) -> Result<(), String> {
    let root = data_root();
    let mut list = match core_registries::load(&root) {
        Ok(Some(l)) => l,
        // 没有落盘过 ⇒ 用默认清单（里面有这个源）
        Ok(None) => core_registries::default_list(),
        Err(e) => return Err(err_ctx("拉取记录写不进去（读失败）", e)),
    };

    let Some(reg) = list.registries.iter_mut().find(|r| r.id == source_id) else {
        // ⚠️ 不静默：记一个不存在的源，说明前端的 id 跟盘上对不上 ——
        //    那本身就是 bug，吞掉就永远发现不了。
        return Err(format!("没有这个订阅源：{source_id}"));
    };

    if ok {
        reg.last_fetched_at = Some(legion_core::mcp::hub_cache::now_secs());
        reg.last_error = None;
    } else {
        reg.last_error = Some(error.unwrap_or_else(|| "未知错误".to_string()));
    }

    core_registries::save(&root, &list).map_err(|e| err_ctx("拉取记录写不进去", e))
}
