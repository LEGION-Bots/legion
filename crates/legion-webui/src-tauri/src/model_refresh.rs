//! **平台模型清单的刷新**（#612）。
//!
//! 一件事：拿用户 JWT → `GET {DGC_BASE_URL}/v1/llm/available-models` → 交出去。
//!
//! ## ⚠️⚠️ 为什么它必须是「能再刷一次」的
//!
//! 默认模型的真实来源要**登录 + 网络**，而进程启动那一刻两者都可能没就绪：
//!
//! | 场景 | 启动那一刻 | 结果 |
//! |---|---|---|
//! | 首次安装 | 没登录 | 拉不到 |
//! | 断网 | 有登录态但连不上 | 拉不到 |
//! | 正常已登录 + 通网 | 都能拿到 | 拉到了 |
//!
//! 如果把「拉到没拉到」在启动时定死（以前那种 `const DEFAULT_MODEL = "deepseek-flash"`），
//! 前两种用户就**永远**是错的 —— 那就是 #609 的形状：启动时判死、之后永不重建。
//!
//! ⇒ 这个模块是**幂等**的，登录成功后 `auth_cmds` 会再调一次。
//!
//! ## ⚠️ 为什么 `Ok(None)` 不是错误
//!
//! 没登录是**合法状态**（dev、刚装好）。它跟「登录了但 dgc 挂了」必须分开：
//!
//! - `Ok(None)` —— 没登录，不发请求，静默
//! - `Err(e)` —— 登录了但拉失败，**要吭声**（日志 + 界面上说清楚）

use std::path::{Path, PathBuf};

use legion_core::model_catalog::AvailableModels;

/// 拉超时。跟 `model_catalog::fetch_from` 那边的量级一致。
///
/// ⚠️ 别给太大：这是在**后台线程**里跑的，大了只是让线程多活一会儿；
/// 但也不能太小，dgc dev server 在 WSL 里、还要过一层端口转发，500ms 不够。
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

// ── 缓存 ─────────────────────────────────────────────────────────
//
// ⭐ 为什么要有这个（2026-11-17，煊问「为什么登录的时候不把选择器数据刷好」）
//
// 原来 `list_models` **每次都实打实打一轮网络**（15s 超时）。后果：
//
// | 时机 | 现象 |
// |---|---|
// | 用户第一次点开模型菜单 | 干等一轮网络（最坏 15s）|
// | 登录后 | Rust 已经把清单拉好了、默认模型也填了，**但前端不知道** |
//
// 第二行是真正的浪费：数据就在手边，界面却要用户再点一下、再拉一次。
//
// ⇒ 拉到就落盘。`list_models` 先读它（不打网络），只有「确实没有」
//    或用户**显式要求刷新**时才发请求。

/// 缓存文件名。
///
/// ⚠️ **跟 `models-cache.json` 不是一回事**，别搞混：
///
/// | 文件 | 装什么 | 谁拉的 |
/// |---|---|---|
/// | `models-cache.json` | 各 provider（dgc + byok）的 `/v1/models` 合并 | `model_catalog::fetch_all` |
/// | 本文件 | **dgc 的 `available-models`**（在售商品 + 默认模型） | 本模块 |
const CACHE_FILE: &str = "available-models.json";

/// 多久算「新鲜」。跟 `model_catalog::TTL_SECS` 同一个量级（24h）——
/// 商品清单变化得很慢（不是实时数据）。
const TTL_SECS: u64 = 24 * 60 * 60;

/// 落盘的那份缓存。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CachedAvailable {
    /// 拉到的那份清单（形状跟 dgc 的响应一致，不加工）。
    pub models: AvailableModels,
    /// 什么时候拉的（epoch 秒）。
    ///
    /// ⚠️ **界面要能显示它** —— 不然用户看着一份三天前的清单以为是实时的，
    /// 选了一个服务端已经下架的模型，报一个看不懂的 404
    /// （同 `model_catalog` 模块头那条判据）。
    pub fetched_at: u64,
}

impl CachedAvailable {
    /// 现在还新不新鲜（只影响展示，**不影响能不能用**）。
    ///
    /// ## ⚠️ 时钟倒退时**当成不新鲜**（2026-11-17，单测抓出来的）
    ///
    /// 第一版写的是 `now.saturating_sub(fetched_at) < TTL` ——
    /// 而 `saturating_sub` 在 `now < fetched_at` 时返回 **0**，
    /// 于是「时钟倒退」被**静默算成最新鲜**。
    ///
    /// 单测 `新鲜度按_ttl_判` 当场撞红（`assert!(!c.is_fresh(0))`）。
    ///
    /// 为什么该保守：这个字段唯一的用途是**提醒用户「这份清单可能过时」**。
    /// 时钟异常时我们**根本不知道它有多旧** —— 那就别说「新鲜」。
    /// 误报「新鲜」会让用户错过刷新；误报「过时」只是多一句提示。
    pub fn is_fresh(&self, now: u64) -> bool {
        match now.checked_sub(self.fetched_at) {
            Some(age) => age < TTL_SECS,
            // now < fetched_at ⇒ 时钟倒退 ⇒ 无法判断有多旧 ⇒ 不当成新鲜
            None => false,
        }
    }
}

pub fn cache_path(data_root: &Path) -> PathBuf {
    data_root.join(CACHE_FILE)
}

/// 读缓存。
///
/// - `Ok(None)` —— 没拉过（首次安装 / 刚登出删了）
/// - `Err(e)` —— 文件坏了 / 读不了
///
/// ⚠️ **坏缓存不是故障**：调用方当成「没有」去拉一次就行。
/// 缓存是**加速器**，不是事实源（同 `model_catalog::load_cache`）。
pub fn load_cached(data_root: &Path) -> Result<Option<CachedAvailable>, String> {
    let p = cache_path(data_root);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读 {} 失败：{e}", p.display())),
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    let c: CachedAvailable =
        serde_json::from_str(&text).map_err(|e| format!("{} 不是合法 JSON：{e}", p.display()))?;
    Ok(Some(c))
}

/// 写缓存（**原子写**：`.tmp` → rename）。
///
/// 写到一半被杀 ⇒ 下次读到半截 JSON ⇒ 整个清单丢。
/// 同 `model_catalog::save_cache` / `providers.rs` / `registries.rs` 的判据。
pub fn save_cached(data_root: &Path, avail: &AvailableModels) -> Result<(), String> {
    let c = CachedAvailable {
        models: avail.clone(),
        fetched_at: legion_core::model_catalog::now_secs(),
    };
    let p = cache_path(data_root);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建 {} 失败：{e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(&c).map_err(|e| format!("序列化失败：{e}"))?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("替换 {} 失败：{e}", p.display()))?;
    Ok(())
}

/// 登出时**删掉**缓存。
///
/// ## ⚠️ 为什么登出要删，不是留着
///
/// 那份清单是「**这个账户**能买什么」。登出之后它不再是事实 ——
/// 留着会让界面继续展示前一个账户的商品，而实际上根本发不出去请求。
///
/// 跟 `clear_default_model()` 同一条判据（那个也是登出时清）。
/// 老用户下次登录会重新拉，不亏。
pub fn clear_cached(data_root: &Path) -> Result<(), String> {
    let p = cache_path(data_root);
    match std::fs::remove_file(&p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("删 {} 失败：{e}", p.display())),
    }
}

/// 拉一次商品清单。
///
/// # 返回
///
/// | 结果 | 含义 | 调用方该做什么 |
/// |---|---|---|
/// | `Ok(Some(a))` | 拉到了 | 用 `a.default_model()` 填路由表 |
/// | `Ok(None)` | **没登录** | 静默 —— 这是合法状态，不是错误 |
/// | `Err(e)` | 登录了但拉失败 | 打日志，说清原因 |
pub fn fetch(data_root: &Path) -> Result<Option<AvailableModels>, String> {
    use legion_ides::dgc_account::DgcAccount;

    // ⚠️ `from_env()` 失败 = 这个包压根没配 DGC_BASE_URL（构建配置缺失）。
    //    那不是「用户该修」的事，但也不该让启动挂掉 —— 当成「拉不到」报出来。
    //
    // ⚠️ 注意这跟「没登录」是**两件不同的事**，返回也不同：
    //
    // | 情况 | 返回 | 为什么 |
    // |---|---|---|
    // | 没有 DGC_BASE_URL | `Err` | 包打错了，是**我们的问题** |
    // | 有 base_url 但没登录 | `Ok(None)` | 合法状态，静默 |
    //
    // 把它俩糊在一起会让首次安装的用户在日志里看到一堆失败。
    let dgc = DgcAccount::from_env().map_err(|e| format!("构造 DgcAccount 失败：{e}"))?;
    fetch_with(&dgc, data_root)
}

/// 跟 [`fetch`] 一样，但**账户由调用方给**。
///
/// ## ⚠️ 为什么要拆出这一层
///
/// 原来只有一个 `fetch()`，测试里直接调它 —— 那就**绑死在测试机的环境上**了：
///
/// | 这台机器 | `from_env()` | 结果 |
/// |---|---|---|
/// | 配了 `DGC_BASE_URL`、没登录 | Ok | `Ok(None)` ⇒ 断言通过 |
/// | **没配**（CI、干净的开发机） | Err | `Err(...)` ⇒ **断言红** |
///
/// 我第一版就是这么写的，CI 立刻挂了 —— 典型的「拿我这边的现状当系统的实际」。
///
/// ⇒ 拆出这一层，测试用 `DgcAccount::with_transport()` 造一个受控账户，
/// 跟环境彻底解耦。
pub fn fetch_with(
    dgc: &legion_ides::dgc_account::DgcAccount,
    _data_root: &Path,
) -> Result<Option<AvailableModels>, String> {
    // ⚠️ **没登录就静默返回 None**，不发请求。
    //    发的话会是一个注定失败的请求，而日志里那条失败会让
    //    「没登录」和「服务挂了」看起来一样。
    if !dgc.is_signed_in() {
        return Ok(None);
    }

    // JWT：`access_token()` 每次现刷（见它的注释 —— 轮换后的 refresh 会写回）。
    let jwt = dgc
        .access_token()
        .map_err(|e| format!("拿 access_token 失败：{e}"))?;

    let avail = legion_core::model_catalog::fetch_available(dgc.base_url(), &jwt, TIMEOUT)?;
    Ok(Some(avail))
}

/// 拉一次，**并把默认模型填进路由表**。
///
/// 这是给两个调用点用的同一个入口（启动、登录后）——
/// 两处各写一遍会导致「启动时填一半、登录后填另一半」。
///
/// ## ⚠️ 调用时机
///
/// 必须在 `local_server::init` **之后**（它填的是 server 里的路由表）。
/// 没起 server（viewer / 测试）⇒ `global()` 是 `None` ⇒ 跳过填，
/// 那只意味着「平台默认模型」这个概念不适用，不是错。
pub fn refresh(data_root: &Path) -> Result<Option<AvailableModels>, String> {
    let got = fetch(data_root)?;

    let Some(avail) = got.as_ref() else {
        // 没登录 —— 静默。这是合法状态（dev / 刚装好）。
        return Ok(None);
    };

    // ⭐ **拉到就落盘** —— 这是「点开菜单不用干等网络」的前提。
    //
    // ⚠️ 写缓存失败**不能让 refresh 失败**：清单已经在手上了、
    //    默认模型也该照填。下次启动再拉一遍就是了 —— 丢掉的是「速度」不是「正确」。
    //    同 `logging` 那条纪律：附带动作失败不该让主流程失败。
    if let Err(e) = save_cached(data_root, avail) {
        eprintln!("[models] ⚠️ 缓存写不进去（不影响本次使用，下次会重新拉）：{e}");
    }

    // ── 填默认模型 ──
    //
    // ⭐⭐ **没有 `default_model` 就顺位取清单第一个**（煊 2026-11-18 拍，#649）
    //
    // # 为什么这不是「兜底」
    //
    // 以前的注释写的是「**不能自己挑一个** —— 那就又变回我们替用户决定用哪个模型了」。
    // 那个担心**在当时是对的** —— 当时没有地方把「选定的默认」落盘，所以「挑一个」
    // 只是内存里的一时之计，下个进程就没了，各处的判断会漂。
    //
    // 现在不一样了：**登录那一刻一次性定下来，并且当场写进路由表 + 缓存**。
    // 用户看得见（选择器里打钩）、改得动（`set_agent_model` 覆盖）。
    // 这叫「显式决定」，不是「静默兜底」—— 区别就在**它有没有落成事实**。
    //
    // # 为什么不直接失败
    //
    // 契约（#612）说「除非 `empty`，否则 `default_model` 永不为空」，但那是**我们这边
    // 对服务端的期待**，不是保证。真不给的时候，把用户挡在登录门外（#649 的硬失败）
    // 是惩罚错了人 —— 他并不能修服务端。
    //
    // ⇒ 退一步：用清单第一个，**并且大声说出来是顺位取的**。
    //   真要查这个问题，日志里一眼能看到。
    // ⚠️⚠️ **不再往 router 里填了**（#648）。
    //
    // 以前这里 `srv.set_default_model(def)`，把平台默认写进 `RouteTable`，
    // 让 router 在「逻辑名查不到」时兜底。兜底已经拆掉 ⇒ 这个动作没有意义了。
    //
    // 平台默认模型现在只有**一个用途**：建 agent / 迁移时写进 `legion.toml`。
    // 那是 [`fill_default_model`] 和 `auth_cmds::migrate_missing_models` 的事，
    // 它们从**落盘缓存**读（不依赖 router 在不在）。
    //
    // ⇒ 这里只负责**说清楚默认是哪个**（给日志和排查用）。
    let picked = pick_default_model(avail);
    match &picked {
        Some(def) => eprintln!(
            "[models] ⭐ 平台默认模型 = {def:?}（来自 dgc available-models，{} 个在售）\
             \n   ⚠️ 它不进 router（#648）—— 建 agent / 迁移时才写进 legion.toml",
            avail.models.len()
        ),
        None if avail.empty => {
            // 这是正常状态（还没配货），不是故障 —— 别用 ⚠️ 吓人。
            eprintln!("[models] dgc 说一个在售模型都没有（empty: true）—— 还没配货，不是故障");
        }
        None => eprintln!("[models] ⚠️ 拿不到默认模型，而且清单非空 —— 数据自相矛盾"),
    }

    Ok(got)
}

/// 新建 agent 时那三个字段 —— `model` / `provider` / `effort`。
///
/// ⚠️ 它们必须**一起**处理：只给 `model` 不给 `provider` 会静默走错上游
/// （同名的 `gpt-4o` 谁都有），只给 `provider` 不给 `model` 是矛盾输入。
/// 用一个别名把「这三个是一组」这件事写进类型里。
pub type AgentModelTriple = (
    Option<String>,
    Option<String>,
    Option<legion_core::local_server::model_routes::ModelEffort>,
);

/// ⭐⭐ **新建 agent 时用什么模型** —— 纯判定，不碰磁盘（#649）。
///
/// # 为什么这件事必须在「建的那一刻」做
///
/// 煊 2026-11-18：
///
/// > 「agent 创建的那一下处理：如果新创建 agent model 是空的，要给他用哪个
/// >  provider 和 model 的问题。」
///
/// 以前是**留空**，等 router 在运行期落 `RouteSource::Default` 兜底。
/// 那条路的问题（#648）：兜底是**合法路径**不是错误分支 ⇒ 「配了没生效」全部静默，
/// 而且每加一层兜底就多一个「看着正常其实错了」的状态。
///
/// ⇒ 把不确定性收拢到创建这一下：**当场定下来、当场落盘**。
///
/// # ⚠️ 三种输入的语义差别
///
/// | 调用方给了 | 行为 |
/// |---|---|
/// | `model` 有值 | **照用**（`cached` 根本不会被读）|
/// | `model` 没给 | 用平台默认模型 + `dgc` 这个 provider —— 两个字段**成对**填 |
/// | 清单是空的 / 没有缓存 | **报错** —— 建出来的 agent 必然发不出消息，不如现在就说清 |
///
/// ⚠️ **只给 provider 不给 model 是矛盾输入**：我们不知道要给哪个模型，
///    而 provider 自身没有「默认模型」这个概念。
///
/// ⚠️ 为什么 provider 要跟着填：只写 `model` 不写 `provider` ⇒ 会落到
///    「平台默认 provider」，而那个默认是从 `providers.toml` 第一条取的
///    （可能是 magpie）—— 结果就是「模型来自 dgc、请求发去 magpie」，静默走错上游。
pub fn fill_default_model(
    model: Option<String>,
    provider: Option<String>,
    effort: Option<legion_core::local_server::model_routes::ModelEffort>,
    cached: Option<&CachedAvailable>,
) -> Result<AgentModelTriple, String> {
    if let Some(m) = model {
        return Ok((Some(m), provider, effort));
    }
    if provider.is_some() {
        return Err(
            "给了 provider 但没给 model —— 两个字段要成对给，否则不知道该用哪个模型".to_string(),
        );
    }

    let Some(c) = cached else {
        return Err("还没有模型清单 —— 先登录（或者重新登录一次）再来新建伙伴".to_string());
    };

    match pick_default_model(&c.models) {
        Some(def) => Ok((
            Some(def),
            Some(legion_core::providers::DGC_PROVIDER_ID.to_string()),
            effort,
        )),
        None => Err(
            "平台现在一个可选模型都没有（还没配货）—— 建出来的伙伴发不出消息，先等等".to_string(),
        ),
    }
}

/// ⭐⭐ **从清单里定一个默认模型** —— 服务端给了就用它的，没给就顺位取第一个。
///
/// # 为什么抽成纯函数
///
/// 它是「登录那一刻一次性决定」的**全部逻辑**（#649），而 `refresh()` 要打网络、
/// 测不动。抽出来之后可以穷举边界：给了 / 没给 / `empty` / 空清单。
///
/// # 判据（按顺序）
///
/// | 情况 | 结果 |
/// |---|---|
/// | 服务端给了 `default_model` | 用它，**不吭声**（这是正常情况） |
/// | 服务端没给，清单非空 | **顺位取第一个**，并且**大声说出来**（契约被违反，服务端该修）|
/// | `empty: true` | `None` —— 还没配货，不是该我们挑的时候 |
/// | 清单空且不 `empty` | `None` —— 数据自相矛盾，不编 |
///
/// ⚠️ 最后两种都是 `None`，但**含义不同**：前者是正常状态，后者是异常。
/// 调用方（`refresh`）靠 `avail.empty` 分流日志，不靠这个返回值区分。
///
/// ⚠️ 取的是 `m.model`（**模型 id**，直接发给网关的那个），不是 `m.display` ——
/// 拿显示名发请求会 400（实测：`deepseek-v4.1-flash` 就是 400）。
pub fn pick_default_model(avail: &legion_core::model_catalog::AvailableModels) -> Option<String> {
    if let Some(def) = avail.default_model() {
        return Some(def.to_string());
    }
    // `empty: true` ⇒ 一个都没有，那是「还没配货」，不是该我们挑的时候
    if avail.empty {
        return None;
    }
    avail.models.first().map(|m| {
        eprintln!(
            "[models] ⚠️ available-models 没给 `default_model`（契约应该是永不为空）—— \
             顺位取清单第一个 {:?}。这条日志在的话，说明服务端该修一下。",
            m.model
        );
        m.model.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_ides::dgc_account::DgcAccount;
    use std::sync::Arc;

    // ── ⭐⭐ 默认模型怎么定（#649）────────────────────────

    /// 造清单：`(model, display)` + 默认模型 + empty。
    fn avail(models: &[&str], default: Option<&str>, empty: bool) -> AvailableModels {
        AvailableModels {
            models: models
                .iter()
                .map(|m| legion_core::model_catalog::AvailableModel {
                    model: (*m).to_string(),
                    display: None,
                    context_window: 0,
                    vision: None,
                    channel: String::new(),
                    group: String::new(),
                    is_default: false,
                })
                .collect(),
            default_model: default.map(str::to_string),
            empty,
            revision: String::new(),
        }
    }

    // ── 新建 agent 时用什么模型（#649 第二步）──────────────

    /// 造一份缓存（`CachedAvailable`）。
    fn cached(models: &[&str], default: Option<&str>, empty: bool) -> CachedAvailable {
        CachedAvailable {
            models: avail(models, default, empty),
            fetched_at: legion_core::model_catalog::now_secs(),
        }
    }

    #[test]
    fn 新建_agent_没给模型就用平台默认且_provider_成对填() {
        let c = cached(&["m1", "m2"], Some("m2"), false);
        let (m, p, e) = fill_default_model(None, None, None, Some(&c)).unwrap();

        assert_eq!(m.as_deref(), Some("m2"), "用平台默认模型");
        assert_eq!(
            p.as_deref(),
            Some("dgc"),
            "⚠️ provider 必须一起填 —— 只填 model 会落到「平台默认 provider」，静默走错上游"
        );
        assert_eq!(e, None);
    }

    /// 没有 `default_model` ⇒ 顺位取第一个（同 `pick_default_model` 的判据）。
    #[test]
    fn 新建_agent_没默认模型时顺位取第一个() {
        let c = cached(&["first", "second"], None, false);
        let (m, p, _) = fill_default_model(None, None, None, Some(&c)).unwrap();
        assert_eq!(m.as_deref(), Some("first"));
        assert_eq!(p.as_deref(), Some("dgc"));
    }

    /// ⚠️ 调用方给了 model ⇒ **照用，不塞默认**（也根本不该读缓存）。
    ///
    /// 这条防的是「用户明明选了，被我们改成平台默认」——
    /// 那会让「在创建流程里选模型」这个交互完全失效。
    #[test]
    fn 新建_agent_给了模型就照用不覆盖() {
        let (m, p, _) = fill_default_model(
            Some("my-chosen".into()),
            Some("magpie".into()),
            None,
            None, // 缓存都不给 —— 走不到那条路
        )
        .unwrap();
        assert_eq!(m.as_deref(), Some("my-chosen"));
        assert_eq!(p.as_deref(), Some("magpie"), "用户选的 provider 也要保住");
    }

    /// 没有缓存（没登录 / 刚装好）⇒ **报错**，不建一个发不出消息的 agent。
    ///
    /// ⚠️ 注意它跟「`empty: true`」是两件事：
    /// 前者是「我们还没拉到」，后者是「拉到了但没货」。两种都不能凭空给一个模型，
    /// 但文案要能让人分清该去做什么（重登 vs 等等）。
    #[test]
    fn 新建_agent_没有缓存就报错而不是留空() {
        let err = fill_default_model(None, None, None, None).unwrap_err();
        assert!(
            err.contains("登录"),
            "文案要指向动作（去登录），实际：{err}"
        );
    }

    /// `empty: true` ⇒ 报错，且文案说「还没配货」而不是「去登录」。
    #[test]
    fn 新建_agent_平台没货时报错说清是没配货() {
        let c = cached(&[], None, true);
        let err = fill_default_model(None, None, None, Some(&c)).unwrap_err();
        assert!(
            err.contains("配货") || err.contains("没有"),
            "文案要指向「没货」而不是「没登录」，实际：{err}"
        );
    }

    /// ⚠️ **只给 provider 不给 model** 是矛盾输入 —— 必须报错。
    ///
    /// 为什么不能「顺手补个默认模型」：那等于把一个自相矛盾的输入
    /// 静默解释成我们猜的意思。用户说的是「用 magpie 的……哪个模型？」——
    /// 我们不知道，不该替他决定。
    #[test]
    fn 新建_agent_只给_provider_不给_model_要拒绝() {
        let c = cached(&["m1"], Some("m1"), false);
        let err = fill_default_model(None, Some("magpie".into()), None, Some(&c)).unwrap_err();
        assert!(err.contains("成对"), "要说清为什么拒绝，实际：{err}");
    }

    #[test]
    fn 服务端给了默认模型就用它的() {
        let a = avail(&["m1", "m2"], Some("m2"), false);
        assert_eq!(pick_default_model(&a).as_deref(), Some("m2"));
    }

    /// ⭐⭐ **#649 的核心判据**：没有 `default_model` ⇒ 顺位取第一个。
    ///
    /// 煊 2026-11-18：「如果没有，那么顺位取 model-list 第一个模型即可。」
    ///
    /// ⚠️ 取第一个而不是最后一个、也不是按字母排 —— **清单顺序是商品排序**，
    /// 服务端怎么排就怎么用（这条判据 t3 在 #619 里也提过）。
    #[test]
    fn 没给默认模型就顺位取第一个() {
        let a = avail(&["first", "second", "third"], None, false);
        assert_eq!(
            pick_default_model(&a).as_deref(),
            Some("first"),
            "必须取清单第一个 —— 不能自己排序、不能取最后一个"
        );
    }

    /// `empty: true` ⇒ **不挑**。那是「还没配货」，不是「该我们决定」。
    ///
    /// ⚠️ 跟上面那条的区别是**这一条一个模型都没有**。合成一个 `Some("")`
    /// 或者 panic 都是错的 —— 界面那边要能显示「暂无可选模型」。
    #[test]
    fn empty_清单不挑默认模型() {
        let a = avail(&[], None, true);
        assert_eq!(pick_default_model(&a), None);
    }

    /// 清单空且 `empty: false` —— **数据自相矛盾**，不编。
    #[test]
    fn 空清单且不_empty_也不编一个() {
        let a = avail(&[], None, false);
        assert_eq!(pick_default_model(&a), None, "没有模型就不该编出一个来");
    }

    /// ⚠️ 取的是**模型 id**（`model`），不是展示名（`display`）。
    ///
    /// 拿显示名发请求会 400 —— 实测 `deepseek-v4.1-flash` 就是 400（`model_catalog` 的注释里记着）。
    /// 而 `display` 恰好跟 `model` 不一样的形状最容易漏。
    #[test]
    fn 顺位取的是模型_id_不是展示名() {
        let mut a = avail(&["real-id"], None, false);
        a.models[0].display = Some("好看的显示名".to_string());
        assert_eq!(pick_default_model(&a).as_deref(), Some("real-id"));
    }

    /// 一个**保证不存在**的 session 路径。
    ///
    /// ⚠️ 不引 `tempfile` —— 这个 crate 没有 dev-dependencies，
    /// 为一条测试拉一个包不划算。目录不存在 ⇒ `load_session()` 必失败
    /// ⇒ `is_signed_in()` = false，这就够了。
    fn 不存在的_session() -> std::path::PathBuf {
        std::env::temp_dir()
            .join(format!("legion-model-refresh-test-{}", std::process::id()))
            .join("session.toml")
    }

    /// 造一个**没登录**的账户（session 文件不存在）。
    ///
    /// ⚠️ 用 `with_transport` 而不是 `from_env()` —— 后者绑死环境变量，
    /// 在没配 `DGC_BASE_URL` 的机器（CI 就是）上直接 Err。
    /// 我第一版就踩了这个，CI 红给我看。
    fn 未登录的账户() -> DgcAccount {
        struct NeverUsed;
        impl legion_ides::dgc_account::DgcTransport for NeverUsed {
            fn call(
                &self,
                _req: legion_ides::dgc_account::DgcRequest,
            ) -> Result<legion_ides::dgc_account::DgcResponse, legion_ides::dgc_account::DgcError>
            {
                // ⚠️ 走到这里说明**发了请求** —— 那正是这条测试要防的
                panic!("未登录时不该发任何网络请求");
            }
        }
        DgcAccount::with_transport(
            "http://dgc.invalid",
            Arc::new(NeverUsed) as Arc<dyn legion_ides::dgc_account::DgcTransport>,
            不存在的_session(),
        )
    }

    /// ⭐ **没登录 = 合法状态**（`Ok(None)`），不是错误，也**不发请求**。
    ///
    /// 判据两半，缺一不可：
    /// - 返回 `Ok(None)` 而不是 `Err` ⇒ 首次安装的用户日志里不会一堆失败
    /// - **真的没发请求**（上面的 transport 会 panic）⇒ 不做注定失败的尝试
    #[test]
    fn 没登录时返回_none_并且不发请求() {
        let acc = 未登录的账户();
        assert!(!acc.is_signed_in(), "前提：构造出来就是未登录");

        let r = fetch_with(&acc, &std::env::temp_dir());
        assert!(
            matches!(r, Ok(None)),
            "没登录必须是 Ok(None)（合法状态），实际：{r:?}"
        );
    }

    /// ⚠️ **没配 base_url 是另一件事**，必须报错（那是包打错了）。
    ///
    /// 这条不能跟上面糊在一起：糊了的话，包打错了的现象会是「静默没模型」，
    /// 而没人会想到去查构建配置。
    #[test]
    fn 没配_base_url_时报错_不静默() {
        // 这个测试**故意**依赖 `from_env()`：它验的就是 from_env 失败时的行为。
        // ⚠️ 只在没配 DGC_BASE_URL 的环境里有效 —— 配了的话跳过（前提不成立）。
        if std::env::var("DGC_BASE_URL")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
        {
            return;
        }
        let r = fetch(&std::env::temp_dir());
        assert!(
            r.is_err(),
            "没有 DGC_BASE_URL 必须报错（这是构建配置缺失），实际：{r:?}"
        );
        assert!(
            r.unwrap_err().contains("DGC_BASE_URL"),
            "报错要说清缺的是什么"
        );
    }

    // ── 缓存（2026-11-17）─────────────────────────────────────

    /// 一个**专属这个测试进程**的临时数据根。
    ///
    /// ⚠️ 不用 `tempfile`（这个 crate 没有 dev-dependencies），
    /// 也不跟别的用例共用目录 —— 缓存用例之间会互相踩。
    fn 临时根(名字: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "legion-available-cache-{}-{名字}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("建临时目录");
        d
    }

    fn 一份清单() -> AvailableModels {
        legion_core::model_catalog::parse_available(
            r#"{"models":[{"model":"deepseek-flash","display":"DeepSeek V4.1 Flash",
                 "context":1048576,"vision":true,"is_default":true}],
                "default_model":"deepseek-flash","empty":false}"#,
        )
        .expect("夹具要能解析")
    }

    /// ⭐ 存进去能原样读回来（**这是「点开菜单不用等网络」的前提**）。
    #[test]
    fn 缓存往返_存得下读得回() {
        let root = 临时根("roundtrip");
        let src = 一份清单();

        save_cached(&root, &src).expect("写缓存");
        let got = load_cached(&root).expect("读缓存").expect("应该读得到");

        assert_eq!(got.models, src, "内容必须逐字一致（不加工）");
        assert!(got.fetched_at > 0, "要记下什么时候拉的");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 没拉过 ⇒ `Ok(None)`（**不是错误**）。首次安装就是这个状态。
    #[test]
    fn 没有缓存时返回_none_不是错误() {
        let root = 临时根("nofile");
        assert!(matches!(load_cached(&root), Ok(None)));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// ⚠️ 坏缓存**不是故障** —— 返回 `Err` 让调用方当成「没有」去重拉，
    /// 而不是 panic 或让启动挂住。
    #[test]
    fn 坏缓存返回_err_不_panic() {
        let root = 临时根("broken");
        std::fs::write(cache_path(&root), b"{ not json").expect("写坏文件");
        let r = load_cached(&root);
        assert!(r.is_err(), "半截 JSON 必须报错（别当成有缓存）");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 半截文件（写到一半被杀）也要当成「没有」，不能当成空清单。
    ///
    /// ⚠️ 这两个不一样：空清单会让界面显示「暂无可选模型」（用户以为没配货），
    /// 而真相是我们写到一半被杀。
    #[test]
    fn 空文件当成没有_不是空清单() {
        let root = 临时根("emptyfile");
        std::fs::write(cache_path(&root), b"   ").expect("写空文件");
        assert!(matches!(load_cached(&root), Ok(None)));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// TTL：刚拉的新鲜，超过阈值就该标出来（但**仍然可用**）。
    #[test]
    fn 新鲜度按_ttl_判() {
        let c = CachedAvailable {
            models: 一份清单(),
            fetched_at: 1_000,
        };
        assert!(c.is_fresh(1_000), "同一秒 ⇒ 新鲜");
        assert!(c.is_fresh(1_000 + TTL_SECS - 1), "差一点到 TTL ⇒ 还新鲜");
        assert!(!c.is_fresh(1_000 + TTL_SECS), "到 TTL ⇒ 不新鲜");
        assert!(
            !c.is_fresh(0),
            "时钟倒退（now < fetched_at）不能 panic，也不算新鲜"
        );
    }

    /// 登出删缓存 —— 留着会让界面展示**前一个账户**的商品。
    #[test]
    fn 清缓存之后读不到() {
        let root = 临时根("clear");
        save_cached(&root, &一份清单()).expect("写缓存");
        assert!(load_cached(&root).expect("读").is_some());

        clear_cached(&root).expect("清缓存");
        assert!(matches!(load_cached(&root), Ok(None)), "清完必须读不到");

        // ⚠️ 再清一次不能报错（登出两次 / 本来就没缓存）
        clear_cached(&root).expect("重复清缓存不该失败");
        let _ = std::fs::remove_dir_all(&root);
    }
}
