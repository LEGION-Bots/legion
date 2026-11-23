//! ⭐ **模型选择的 IPC**（#612）—— 聊天输入框那两个选择器要的两条命令。
//!
//! | 命令 | 干什么 |
//! |---|---|
//! | [`list_models`] | 平台现在卖哪些模型（带 `context` / `vision` / `default` 标记）|
//! | [`set_agent_model`] | 把某个 agent 改成用哪个模型 + 什么思考强度 |
//!
//! ## ⚠️ 它跟 `model_refresh` 的分工
//!
//! | 模块 | 管什么 |
//! |---|---|
//! | `model_refresh` | **平台默认**（`available-models` 的 `default_model` → 路由表）|
//! | 本文件 | **单个 agent 的选择**（`legion.toml` → 路由表）|
//!
//! 两条路都落到同一张 `RouteTable`，所以「谁决定这个 agent 用哪个模型」只有一处答案。
//!
//! ## ⚠️⚠️ 为什么改完必须重载路由表
//!
//! 路由表是**内存**里的（每请求现查），而 `set_agent_model` 写的是**磁盘**。
//! 中间没人搬这一下的话，现象是：
//!
//! ```text
//! 用户在输入框选了新模型 → IPC 返回 ok → 下一轮发消息 → 还是旧模型
//! ```
//!
//! 而且**不报错**。这正是 #548 要解决的问题（「改完要重启」），
//! 不能在 IPC 这一层把它重新引回来。

use legion_core::fs_profile_store::FsProfileStore;
use legion_core::local_server::model_routes::ModelEffort;
use legion_core::model_catalog::{AvailableModel, AvailableModels};
use legion_core::paths::Roots;
use legion_core::ports::ProfileStore;
use serde::Serialize;

/// 「刷新模型列表」时 BYOK 那半段的超时（**每个 provider**）。
///
/// ⚠️ 为什么是 5s 而不是 `providers_cmds::TEST_TIMEOUT`（10s）：
/// 那个是「测一条连接」，用户就等着那一个结果；这个是「把**所有**配置的
/// provider 都拉一遍」，而 `fetch_all` 是顺序拉 —— 每个 10s 的话，
/// 配了三个的用户点一下刷新要等半分钟。
///
/// ⚠️ 但也不能再短：dgc dev server 在 WSL 里、还过一层端口转发。
const BYOK_FORCE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// `list_models` 的一条 —— **给前端的形状**。
///
/// ## ⚠️ 为什么不直接返回 `AvailableModel`
///
/// 那个结构里有 `channel` / `group` / `is_default` —— 后端排障用的，界面不一定要。
/// 但更重要的原因是：**契约要能独立演进**。直接在 core 的类型上加 `#[serde]`
/// 就让「界面的形状」跟「dgc 的响应形状」绑死了，dgc 改一个字段前端就跟着抖。
///
/// ⇒ 多这一层转换，两边各自演进。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    /// 模型 id —— **直接作为 `model` 传给 LLM 网关**，不做任何映射。
    ///
    /// ⚠️ 前端**不要**把它显示名化再传回来。`model` 和 `display` 是两个东西，
    /// 拿显示名当 model 参数会 400（#612 实测过）。
    pub model: String,
    /// 展示名。服务端保证非空，但我们仍然兜底成 `model`（**不编名字**）。
    pub display: String,
    /// 上下文窗口。**0 = 未知**（不是「零上下文」）。
    pub context: u64,
    /// 能否看图。
    ///
    /// ⚠️ `null` = **未知**，`false` = 不能。**前端要区分这两个**：
    /// 把未知当 `false` 会让能看图的模型被置灰；把未知当 `true` 会让用户
    /// 传图撞 `[Unsupported Image]`。
    pub vision: Option<bool>,
    /// 服务端标的默认（UI 打标用）。
    ///
    /// ⚠️ 判断「当前是哪个默认」请用响应里的 `defaultModel`，**不要遍历这个**。
    pub is_default: bool,
    /// ⭐⭐ **这个模型属于哪个 provider**（#625 P1，2026-11-17）。
    ///
    /// ## ⚠️⚠️ 为什么必须有它
    ///
    /// **唯一标识是 `(provider, model)`，不是 `model`。**
    ///
    /// 不同 provider **必然重名** —— `gpt-4o`、`deepseek-flash` 谁都有。
    /// 只按 `model` 记选择的话：用户选了「magpie 的 deepseek-flash」，
    /// 发请求时落到默认 provider 上 ⇒ **花的钱换了账户、能力可能完全不同，
    /// 而界面上看不出来**。
    ///
    /// 这不是理论风险：`model_catalog.rs` 的模块头注释专门警告过同一件事，
    /// `ModelPreset.provider_id` 那个字段就是为它存在的。
    ///
    /// ## 值是什么
    ///
    /// - `"dgc"` —— 自营池（来自 `available-models`）
    /// - 其它 —— 用户在 `providers.toml` 里自己配的 provider id（BYOK）
    ///
    /// ⚠️ 前端**必须**把它一起传回 `set_agent_model` 的 `provider` 参数 ——
    /// 不传（或传 `null`）就等于「用平台默认 provider 的同名模型」。
    pub provider: String,
}

/// `list_models` 的返回。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoices {
    /// 可选模型。
    ///
    /// ## 顺序（#625 P1 之后）
    ///
    /// ```text
    /// ① 自营池（dgc available-models）—— **顺序 = 服务端给的**，别重排（那是商品排序）
    /// ② BYOK（各 provider 的 /v1/models）—— 按 providers.toml 的顺序
    /// ```
    ///
    /// ⚠️ **别按字母重排整个列表** —— 那会把主推的自营模型排到中间去。
    /// 要分组就按 `provider` 分，组内保持原序。
    ///
    /// ⚠️ **同名模型会出现多条**（不同 provider），这是**对的** ——
    /// 每条自带 `provider`，标签能区分。
    pub models: Vec<ModelOption>,
    /// 平台默认模型。`null` = **还不知道**（没登录 / 拉不到）。
    ///
    /// ⚠️ 前端别用 `models[0]` 兜底 —— 那是把「服务端没说」变成「我们替它选」。
    pub default_model: Option<String>,
    /// 一个在售模型都没有。
    ///
    /// ⚠️ **不是错误**（#612）—— 是「还没配货」的正常状态。
    /// 界面提示「暂无可选模型」，别显示成网络故障。
    pub empty: bool,
    /// 清单拉不到的原因（`null` = 拉到了）。
    ///
    /// ⚠️ 有这个就该显示出来 —— 否则用户看到空下拉框会以为是我们坏了。
    pub unavailable_reason: Option<String>,
    /// ⭐ 这份清单是**什么时候拉的**（epoch 秒）；`null` = 刚刚拉的（就是这次请求的结果）。
    ///
    /// ## ⚠️ 为什么必须让界面知道
    ///
    /// 清单现在走缓存（`list_models` 不强制刷时读 `available-models.json`）。
    /// 如果界面不显示时间，用户会对着**一份三天前的清单**以为是实时的，
    /// 选了一个服务端已经下架的模型，然后收到一个看不懂的 404
    /// （同 `model_catalog` 模块头那条判据：**过期不删，但必须标出来**）。
    pub cached_at: Option<u64>,
    /// ⭐ 这份缓存**可能过时了**（超过 TTL）。
    ///
    /// ## ⚠️ 为什么是 Rust 算、不是前端算
    ///
    /// TTL 是 Rust 的常量（`model_refresh::TTL_SECS`）。前端再写一个同样的数字
    /// = 同一份判据两处维护，迟早漂（一处改了另一处不知道）。
    ///
    /// ## ⚠️ 它只影响**展示**，不影响能不能用
    ///
    /// 过期的清单比「什么都没有」有用得多（离线场景的唯一来源）——
    /// 但**必须标出来**：服务端下架了模型而客户端还在用，
    /// 现象是「用户选了一个不存在的模型，报一个看不懂的 404」。
    pub stale: bool,
}

/// ⭐ 平台现在卖哪些模型。
///
/// # ⚠️ 什么时候会「空」
///
/// | 情况 | `models` | `unavailableReason` |
/// |---|---|---|
/// | 正常 | 有 | `null` |
/// | 没登录 | 空 | 有（说清要登录）|
/// | 登录了但 dgc 挂了 | 空 | 有（说清是网络/服务问题）|
/// | 登录了、dgc 说还没配货 | 空且 `empty: true` | `null`（**这不是错误**）|
///
/// # ⚠️⚠️ 它现在**默认不打网络**（2026-11-17 改）
///
/// 以前每次调用都实打实拉一轮（15s 超时）。后果是两条：
///
/// 1. 用户点开模型菜单要**干等一轮网络**
/// 2. 登录后 Rust 已经把清单拉好、默认模型也填了，**前端却还得再拉一遍**
///
/// ⇒ 现在先读 `model_refresh` 那份落盘缓存（`available-models.json`）。
/// `force: true` 才强制重新拉（用户的「刷新」按钮、或缓存确实没有时）。
///
/// # 参数
///
/// - `force` —— `true` = 忽略缓存重新拉。省略 = `false`。
#[tauri::command]
pub fn list_models(force: Option<bool>) -> ModelChoices {
    let force = force.unwrap_or(false);
    let empty = ModelChoices {
        models: Vec::new(),
        default_model: None,
        empty: false,
        unavailable_reason: Some("还没拉过模型清单".to_string()),
        cached_at: None,
        stale: false,
    };

    let data_root = legion_core::Roots::detect().data().to_path_buf();

    // ── 两半段**各自独立成败**，最后拼起来 ──
    //
    // ⚠️⚠️ 这是 #623 / #625 P1 的核心改动。
    //
    // 以前整个函数是「dgc 一条链」：没登录就 `return` 空清单，
    // 于是 **BYOK 的模型根本没机会出现**（#625 的 ②：纯 BYOK 用户跑不起来）。
    //
    // 现在 dgc 那半段失败只影响它自己，byok 照常拼进来。
    let dgc_part = dgc_choices(force, &data_root, empty);
    merge_byok(dgc_part, &data_root, force)
}

/// ⭐ **dgc 那半段**（自营池 = 「我们卖什么」）。
///
/// ⚠️ 它**只负责自己**：失败就返回带 `unavailable_reason` 的空清单，
/// **不阻断** byok 那半段（见 [`merge_byok`]）。
fn dgc_choices(force: bool, data_root: &std::path::Path, empty: ModelChoices) -> ModelChoices {
    use legion_ides::dgc_account::DgcAccount;

    let dgc = match DgcAccount::from_env() {
        Ok(d) => d,
        // ⚠️ 这不是「用户没登录」，是**包打错了**（没 DGC_BASE_URL）。
        Err(e) => {
            return ModelChoices {
                unavailable_reason: Some(format!(
                    "这个包没配 DGC 服务地址 —— 是构建配置的问题，不是你的操作。{e}"
                )),
                ..empty
            }
        }
    };

    // ⚠️ **登录态先判，在读缓存之前**：那份缓存是「这个账户能买什么」，
    //    登出之后它不再是事实 —— 展示它等于让用户对着一个发不出去的清单做选择。
    //    （登出时 `clear_cached` 也会删，但「另一个进程登出」这条路径靠这条兜住。）
    if !dgc.is_signed_in() {
        return ModelChoices {
            unavailable_reason: Some(
                "还没登录 —— 自营模型要登录后才能拿到（你自己配的 BYOK 模型不受影响）。"
                    .to_string(),
            ),
            ..empty
        };
    }

    // ── ① 不强制 ⇒ 先看缓存（**这一步不打网络**）──
    if !force {
        match crate::model_refresh::load_cached(data_root) {
            Ok(Some(c)) => return to_choices_cached(&c),
            // 没缓存（首次安装 / 刚登出删了）⇒ 往下走，老老实实拉一次
            Ok(None) => {}
            // ⚠️ 坏缓存**不是故障**：当成没有，重新拉
            Err(e) => eprintln!("[models] ⚠️ 缓存坏了（{e}）⇒ 当成没有，重新拉一次"),
        }
    }

    // ── ② 打网络（首次 / 强制刷新 / 缓存坏了）──
    let jwt = match dgc.access_token() {
        Ok(t) => t,
        Err(e) => {
            return ModelChoices {
                unavailable_reason: Some(format!("拿登录凭据失败：{e}")),
                ..empty
            }
        }
    };

    match legion_core::model_catalog::fetch_available(
        dgc.base_url(),
        &jwt,
        std::time::Duration::from_secs(15),
    ) {
        Ok(a) => {
            // 拉到就写缓存 —— 跟 `model_refresh::refresh` 走**同一个**写入函数，
            // 免得两处各写一遍、格式迟早漂。
            if let Err(e) = crate::model_refresh::save_cached(data_root, &a) {
                eprintln!("[models] ⚠️ 缓存写不进去（不影响本次使用）：{e}");
            }
            to_choices(&a)
        }
        Err(e) => ModelChoices {
            unavailable_reason: Some(format!("拉模型清单失败：{e}")),
            ..empty
        },
    }
}

/// ⭐⭐ **把 byok 的模型拼进清单**（#623 / #625 P1）。
///
/// # ⚠️⚠️ 关键判据：**dgc 拿不到 ≠ 整个清单为空**
///
/// 这是 #625 的 ②：「纯 BYOK 用户零配置跑不起来」。
/// 以前 `list_models` 只要没登录就**整个提前返回**，byok 的模型根本没机会出现。
///
/// 现在：dgc 那边失败只影响**它自己那段**，byok 照常出现。
/// 纯 BYOK 用户（没登录、自己填了 provider + key）**必须能选、能发** ——
/// 那是 BYOK 这个功能的全部意义。
fn merge_byok(dgc_part: ModelChoices, data_root: &std::path::Path, force: bool) -> ModelChoices {
    let byok = byok_choices(data_root, force);

    // ── 拼模型列表：**自营在前，byok 在后** ──
    //
    // ⚠️ 顺序不是随便定的：自营是「我们主推的商品」，该排前面；
    //    byok 是用户自己配的，排在后面但**必须在**。
    let mut models = dgc_part.models;
    models.extend(byok.models);

    // ── 失败原因：两边都有就拼起来；只有一边有就用那一边 ──
    //
    // ⚠️ 不能因为 byok 那半成功了就把 dgc 的失败**吞掉** ——
    //    用户会看到清单少了一整段，却不知道为什么。
    let unavailable_reason = match (dgc_part.unavailable_reason, byok.unavailable_reason) {
        (None, None) => None,
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
    };

    ModelChoices {
        models,
        // ⚠️ 默认模型**只认 dgc**（那是平台在售的默认），byok 不参与。
        //    「按 provider 各自给默认」是另一件事（#625 P3），别在这里顺手替用户挑一个。
        default_model: dgc_part.default_model,
        // `empty` = **一个可选的都没有**。两边都空才算空。
        empty: dgc_part.empty && byok.empty,
        unavailable_reason,
        cached_at: dgc_part.cached_at,
        stale: dgc_part.stale,
    }
}

/// 从 `models-cache.json` 读 byok 的模型。
///
/// # ⚠️ `force == false` 时为什么不现拉
///
/// 那要打 N 个 provider（每个一次请求 + 超时），而 `list_models` 是**同步 IPC**。
/// 常规路径（点开菜单）只读缓存；拉取由后台负责（启动时一次、保存/删除 provider
/// 后各一次 —— 见 `providers_cmds::spawn_catalog_refresh`）。
///
/// # ⚠️⚠️ `force == true` 时必须真的现拉（#890 —— 用户报的「点刷新没用」）
///
/// 以前这个参数根本不存在：不管 `list_models(force)` 传什么，BYOK 那半段
/// 都只读缓存。后果是菜单里那个「刷新」对 BYOK 用户**完全不生效** ——
/// 而且不报错，看起来像点了个假按钮。
///
/// 现拉的代价有上限（`BYOK_FORCE_TIMEOUT × provider 数`），而且这是
/// **用户主动点的「刷新」** —— 跟 `dgc_choices(force)` 一直以来的行为对齐。
/// 拉成功就落盘，下一次不开 force 也是新的。
///
/// # ⚠️ 缓存坏了不是故障
///
/// 当成「没有 byok 模型」继续，把原因交给 `unavailable_reason` 说清楚。
fn byok_choices(data_root: &std::path::Path, force: bool) -> ModelChoices {
    byok_choices_with(data_root, force, || {
        crate::resolve_provider_sources(data_root)
    })
}

/// [`byok_choices`] 的本体 —— **sources 从哪来是注入的**。
///
/// # ⚠️ 为什么要多这一层
///
/// 生产装配（`resolve_provider_sources`）读 `providers.toml`，而那份读取
/// 受 `byok` feature 开关控制（`BYOK_ENABLED`）。CI 跑的是**不带 feature** 的
/// 构建 —— 直接拿它写测试的话，`force` 这条判据在 CI 里永远测不到，
/// 等于「改坏了也没人发现」。
///
/// ⇒ sources 由调用方给：生产传真装配，测试传假 server。
/// 判据本身（force 到底有没有打网络、拉到的东西有没有落盘）就跟 feature 无关了。
fn byok_choices_with<F>(data_root: &std::path::Path, force: bool, sources_of: F) -> ModelChoices
where
    F: FnOnce() -> Vec<legion_core::model_catalog::ProviderSource>,
{
    if force {
        // 现拉一轮。注意这只刷新**落盘缓存**，下面的读取路径跟非 force 完全一致 ——
        // 两条路读同一个地方，不会出现「刷新走一套、平常走另一套」。
        let sources = sources_of();
        let out =
            legion_core::model_catalog::fetch_and_store(data_root, &sources, BYOK_FORCE_TIMEOUT);
        for (id, err) in &out.failures {
            eprintln!("[models] ⚠️ 刷新时 provider {id:?} 拉取失败：{err}");
        }
        if !out.stored {
            // 没落盘就继续读旧的 —— 「刷新失败」不等于「没有模型」，
            // 把用户手里的可用清单抹成空白比刷新失败糟糕得多。
            eprintln!(
                "[models] ⚠️ 刷新没落盘：{}",
                out.skipped.as_deref().unwrap_or("原因未知")
            );
        }
    }

    let empty = ModelChoices {
        models: Vec::new(),
        default_model: None,
        empty: true,
        unavailable_reason: None,
        cached_at: None,
        stale: false,
    };

    let cat = match legion_core::model_catalog::load_cache(data_root) {
        Ok(Some(c)) => c,
        // 没有缓存 = 还没拉过（首次安装 / 没配 provider）。
        // ⚠️ **不是错误** —— 大多数用户就没有 byok provider，他们不该看到红字。
        Ok(None) => return empty,
        Err(e) => {
            return ModelChoices {
                unavailable_reason: Some(format!("读 BYOK 模型缓存失败：{e}")),
                ..empty
            }
        }
    };

    if cat.models.is_empty() {
        return empty;
    }

    let models: Vec<ModelOption> = cat
        .models
        .iter()
        // ⚠️⚠️ **排除平台自营 provider**（#646）。
        //
        // `models-cache.json` 是 `fetch_all` 拉的，而 `fetch_all` 的 sources
        // 现在**含 dgc**（#646 把 dgc 变成恒在了）。而 dgc 的商品清单走的是
        // `available-models`（`dgc_choices`），不走 `/v1/models`。
        //
        // 不过滤的后果：同一批模型**在两半段各出现一次**（provider 都是 dgc），
        // 菜单里全是双胞胎 —— 而且“byok”那个标签会变成假的。
        //
        // 判据：`byok_choices` 的取义是「**用户自己配的** provider」。
        // 平台自营那条不属于它，它有自己的出处。
        .filter(|m| m.provider_id != legion_core::providers::DGC_PROVIDER_ID)
        .map(|m| ModelOption {
            model: m.model_id.clone(),
            display: m.label().to_string(),
            // ⚠️ 标准 OpenAI `/models` **不给** context / vision ——
            //    那是「未知」，不是 0 / false（同 `AvailableModel` 的判据）。
            context: 0,
            vision: None,
            is_default: false,
            provider: m.provider_id.clone(),
        })
        .collect();

    let now = legion_core::model_catalog::now_secs();
    let stale = cat
        .fetched_at
        .map(|t| now.saturating_sub(t) > legion_core::model_catalog::TTL_SECS)
        .unwrap_or(true);

    ModelChoices {
        // ⚠️ `empty` = 「**一个可选的都没有**」—— 过滤之后才算，
        //    不能拿过滤前的缓存非空当成非空（#646）。
        //    否则的后果：dgc 没登录 + 缓存里只剩 dgc 的模型（被过滤掉）
        //    ⇒ `empty` 报 false ⇒ 界面显示一个空白清单而不是「暂无模型」。
        empty: models.is_empty(),
        models,
        default_model: None,
        unavailable_reason: None,
        cached_at: cat.fetched_at,
        stale,
    }
}

/// `AvailableModels` → 前端形状（**只做形状转换，不改事实**）。
///
/// `cached_at = None` ⇒ 这是**这次请求刚拉的**。
fn to_choices(a: &AvailableModels) -> ModelChoices {
    ModelChoices {
        models: a.models.iter().map(model_option).collect(),
        default_model: a.default_model().map(str::to_string),
        empty: a.empty,
        unavailable_reason: None,
        cached_at: None,
        stale: false,
    }
}

/// 缓存那份 → 前端形状。**多带一个 `cached_at`**（界面要能显示「N 分钟前」）。
fn to_choices_cached(c: &crate::model_refresh::CachedAvailable) -> ModelChoices {
    let now = legion_core::model_catalog::now_secs();
    ModelChoices {
        cached_at: Some(c.fetched_at),
        stale: !c.is_fresh(now),
        ..to_choices(&c.models)
    }
}

fn model_option(m: &AvailableModel) -> ModelOption {
    ModelOption {
        model: m.model.clone(),
        // ⚠️ 跟 `AvailableModel::label()` 同一条判据：没显示名就显示 id，**不编**。
        display: m.label().to_string(),
        context: m.context_window,
        vision: m.vision,
        is_default: m.is_default,
        // ⚠️ `available-models` 是**自营池**的商品目录 ⇒ 它的 provider 恒为 dgc。
        //
        // 将来 dgc 侧要是给 `available-models` 加了 provider 维度（ten 在 #623 里
        // 提过这个可能），这里就改成读那个字段 —— 那时 `AvailableModel` 会多一个
        // `provider`，这个常量就该删掉。
        provider: legion_core::local_server::llm_router::DEFAULT_PROVIDER_ID.to_string(),
    }
}

/// `set_agent_model` 的结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetModelResult {
    /// 真的存进去了。
    pub ok: bool,
    /// 存完之后磁盘上的真相（**不是把入参回显**）。
    ///
    /// ⚠️ 前端该用它刷新界面，别用自己刚传的那个 —— 两者不一致时
    /// （比如 trim 过、被拒过）以这个为准。
    pub applied: Option<AppliedModel>,
    /// 失败原因（`None` = 成功）。
    pub error: Option<String>,
}

/// 存档之后**实际生效**的三个值。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedModel {
    pub model: Option<String>,
    pub provider: Option<String>,
    pub effort: Option<String>,
}

/// ⭐ **改某个 agent 用哪个模型 / provider / 思考强度**。
///
/// # 参数
///
/// - `effort` —— `"minimal"` / `"low"` / `"medium"` / `"high"` / `"xhigh"`。
///   **`null` = 用平台默认**（不传这个字段，让上游用它自己的默认档）。
///   传一个不认识的字符串**会报错**，不静默当成 `null` —— 那等于
///   「你说的话我不认识，我替你忽略掉」。
///
/// # ⚠️⚠️ 三件事必须一起做（少一件就是「改了没生效」）
///
/// | 步 | 做什么 | 少了的后果 |
/// |---|---|---|
/// | ① | 写 `legion.toml` | 重启就丢 |
/// | ② | **重载路由表** | 这轮生效不了（表是内存的）|
/// | ③ | 返回磁盘真相 | 前端显示的和实际的会漂 |
///
/// ② 是最容易漏的一条，而它的症状「改了没生效、也不报错」恰好最难查。
///
/// # ⚠️ 为什么不在写之前校验「模型在不在清单里」
///
/// 因为**清单可能是空的**（没登录），而用户配 `providers.toml` 里的自定义
/// provider 时，那个模型**本来就不在 dgc 的清单里**。在写入时强校验会把
/// 合法的自定义 provider 拦死。
///
/// ⇒ 校验放在**真正发请求**那一刻（`RouteTable::resolve` 查不到就报
/// `NoDefaultModel`），那里才是唯一能给出准确判断的地方。
#[tauri::command]
pub fn set_agent_model(
    agent_id: String,
    model: Option<String>,
    provider: Option<String>,
    effort: Option<String>,
) -> SetModelResult {
    let fail = |msg: String| SetModelResult {
        ok: false,
        applied: None,
        error: Some(msg),
    };

    // ── ① effort 解析（不认识就报错，不吞）──
    let effort_parsed = match effort.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(s) => match ModelEffort::parse(s) {
            Some(e) => Some(e),
            None => {
                return fail(format!(
                    "不认识的思考强度 {s:?} —— 只能是 \
                     minimal / low / medium / high / xhigh 之一（或留空用平台默认）"
                ))
            }
        },
    };

    // ⚠️ 空串一律当「没给」—— 前端清空输入框时会传 `""`，
    //    存进配置里会变成 `model = ""`，然后拿空模型名去发请求。
    let norm = |s: Option<String>| -> Option<String> {
        s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    };
    let model = norm(model);
    let provider = norm(provider);

    // ── ② 写盘 + 重载路由表（**一个动作，不能拆**）──
    //
    // ⚠️ 走 [`apply_agent_write`]（#654）：它内部固定「写盘 → 重载」。
    //    这里以前是手写两步，而**另外两个写盘入口根本没写第二步**。
    //    收进编排函数之后，想漏也漏不了。
    let roots = Roots::detect();
    let saved = match apply_agent_write(&roots, |store| {
        store
            .update_model(&agent_id, model, provider, effort_parsed)
            .map_err(|e| format!("保存失败：{e}"))
    }) {
        Ok(p) => p,
        Err(e) => return fail(e),
    };

    SetModelResult {
        ok: true,
        applied: Some(AppliedModel {
            model: saved.model,
            provider: saved.provider,
            effort: saved.effort.map(|e| e.as_str().to_string()),
        }),
        error: None,
    }
}

/// ⭐⭐ **写 profile 的唯一入口** —— 「写盘 → 重载路由表」是一个动作（#654）
///
/// # 为什么需要这一层
///
/// 有**一个不变量**：`legion.toml` 里写了模型，内存路由表就必须跟着更新。
///
/// 它曾经被三个调用点各实现一遍：
///
/// | 调用点 | 写了盘 | 重载了表 | 后果 |
/// |---|---|---|---|
/// | `set_agent_model` | ✅ | ✅ | 唯一对的 |
/// | `create_agent` | ✅ | ❌ | **新建的 agent 立刻发不出消息** |
/// | `migrate_missing_models_at` | ✅ | ❌ | 迁移完表还是旧的 |
///
/// ⚠️ 而 `model_cmds.rs` 里**判据早就写好、就写在唯一接对的那个旁边**：
///
/// > `// ── ③ 重载路由表（**这一步漏了就是「改了没生效」**）──`
///
/// **判据是对的，写下来了，但只在一处接了线。** 这不属于「不知道」，
/// 属于「知道但没做成结构」—— 而**同一个不变量被 N 个调用点各实现一遍，
/// 第 N+1 个必然漏**。
///
/// # 所以这个函数收的是**动作**，不是数据
///
/// ```ignore
/// apply_agent_write(&roots, |store| store.create(...))?   // ✅ 它自己会重载
/// store.create(...); reload_routes(&roots)?;              // ❌ 老写法，第二步随时会忘
/// ```
///
/// 调用方**拿不到「只写盘」的路径** —— 想把第二步漏掉，得先绕开这个函数。
///
/// # 顺序不能反
///
/// `load_from_profiles` 是**从盘读**的。先重载再写盘 ⇒ 读到旧值，白做。
///
/// # ⚠️ 重载失败 = **半成功**，必须说出来
///
/// 盘写成功了、表没重载成功 ⇒ 用户以为改好了，实际下一轮还是旧模型。
/// 这种静默半成功比明确失败贵得多（判据同 `set_agent_model` 里那条）。
///
/// # ⚠️⚠️ 整条链在 [`with_table_write`] 的临界区里（#721）
///
/// 锁必须盖住「写盘 → 读盘 → 替换」**整条链**，不能只盖住重载那半步 ——
/// 只盖重载的话，两个写者照样能交错（见那个函数的注释）。
pub(crate) fn apply_agent_write<T>(
    roots: &Roots,
    write: impl FnOnce(&FsProfileStore) -> Result<T, String>,
) -> Result<T, String> {
    with_table_write(|| {
        // ── ① 写盘 ──
        let store = FsProfileStore::new(roots.profiles());
        let saved = write(&store)?;

        // ── ② 重载路由表 ──
        if let Err(e) = reload_routes(roots) {
            return Err(format!(
                "已经写进配置了，但路由表重载失败 ⇒ 这一轮不会生效（重启后才行）：{e}"
            ));
        }

        Ok(saved)
    })
}

/// 整表替换的**进程级串行锁**（#721）。
///
/// # 为什么需要它
///
/// [`reload_routes`] 不是「增量改表」，而是**从盘读全表 → `replace_all`
/// 整表替换**。两个写者交错时，先读快照的那个会把后写的那个盖掉：
///
/// ```text
/// auth_login    读盘快照 {old}          ← 此刻 t1 还没写
/// create_agent  写 t1，替换成 {old, t1}
/// auth_login    替换成 {old}            ← t1 从内存表消失，但盘上有
/// ```
///
/// ⇒ **重启才自愈**。症状与 #654 一模一样，成因完全不同。
///
/// # ⚠️ 这是真并发，不是理论上的可能
///
/// | 调用者 | 形状 | 跑在哪 |
/// |---|---|---|
/// | `auth_login` → `prime_after_login` → `migrate_missing_models_at` | `async fn` | runtime 线程 |
/// | `create_agent` | 同步 `fn` | 主线程 |
///
/// 触发窗口：**登录成功后立刻新建 agent**。
///
/// # ⚠️ 所有整表替换都要走这里
///
/// 现在有两条 `load_from_profiles` 调用链（启动装表 / 写盘后重载），两条都走
/// 这把锁。**别在外面直接调 `load_from_profiles`** —— 那等于让不变量只在一处成立，
/// 而「同一个不变量只在一处成立」就是 #654 的成因。
///
/// # ⚠️ 别在闭包里调 `apply_agent_write`
///
/// std 的 `Mutex` **不可重入**，会当场死锁。现在三个调用点都只是「写一次盘」。
///
/// # 中毒怎么办
///
/// 吃下去继续用（`unwrap_or_else`）。这把锁保护的是「两次整表替换不要交错」，
/// 不是「数据必须绝对正确」—— 毒化后直接失败会让后续所有改模型都不可用，那更糟。
pub(crate) fn with_table_write<T>(f: impl FnOnce() -> T) -> T {
    static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    f()
}

/// 串行锁（#721）—— `local_server::global()` 是**进程级单例**，而所有碰
/// 路由表的用例（本模块 + [`crate::auth_cmds`] 的迁移测试）都要独占它：
/// `reload` 是**整表替换**，谁最后 `replace_all` 谁说了算。
///
/// ⚠️ **不能复用 [`with_table_write`] 里那把锁**：std 的 `Mutex` 不可重入，
/// 测试自己拿它之后又调 `apply_agent_write` 会当场死锁。
///
/// ⚠️ 锁的层级（防死锁）：**先 `TABLE_SERIAL`、再 `WRITE_LOCK`**，
/// 生产代码只拿后者（前者是 `cfg(test)`），所以不存在环。
///
/// ⚠️ 定义在 `mod tests` **外面**（只在 `cfg(test)` 下编译）：它得能被
/// `auth_cmds` 的测试引用，而 `mod tests` 是私有的。
#[cfg(test)]
pub(crate) static TABLE_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 保证全局 router 起来了（**幂等**）。
///
/// ⚠️ `llm: None` 时 `srv.routes()` 返回 `None` ⇒ `reload_routes` 直接
/// `Ok(0)` 什么也不做 —— 那样这个测试就**测不到任何东西**（假绿）。
/// 所以必须塞一个 upstream。
///
/// ⚠️ `pub(crate)` 是为了让 [`crate::auth_cmds`] 的迁移测试也能调（#721）：
/// 那两条以前既无锁也不起 router，**能不能测到东西取决于别的测试先跑过没** ——
/// 同一份代码换个执行顺序就在测另一件事。
#[cfg(test)]
pub(crate) fn ensure_router() {
    use legion_core::local_server::llm_router::LlmUpstream;
    use legion_core::local_server::{AssetSource, ServerOptions};
    if legion_core::local_server::global().is_some() {
        return;
    }
    let up = LlmUpstream::new("dgc", "http://127.0.0.1:1/v1", "sk-x", "");
    let _ = legion_core::local_server::init(ServerOptions {
        assets: AssetSource::Embedded(std::sync::Arc::new(|_: &str| None)),
        llm: Some(std::sync::Arc::new(up)),
    });
}

/// 把磁盘上所有 agent 的模型配置搬进内存路由表。
///
/// # 返回
///
/// 搬进去几条。
///
/// # ⚠️ 没起 router 时返回 `Ok(0)` 而不是错
///
/// viewer 模式 / 测试里压根没有路由表，这时「平台默认模型」这个概念不适用。
/// 把它当成错误会让这两种场景下改模型直接失败。
///
/// # ⚠️⚠️ 私有：只能经 [`apply_agent_write`] 进来（#654 / #721）
///
/// 它只做「重载」这半件事。**单独调它意味着你把「写盘 + 重载」这个不变量
/// 拆成了两步，而第二步随时可能被忘掉** —— 那正是 #654 的形状：
/// 三个写盘入口里只有一处接了线，另外两处漏了，于是「新建 agent 立刻发不出消息」。
///
/// 而且它是**整表替换**（从盘读全表 → `replace_all`），在 [`with_table_write`]
/// 的临界区外面调它会把别人的写入抹掉（#721）。
///
/// ⇒ 故意不是 `pub(crate)`：就一个调用点，收成私有后「绕过锁」在编译期
/// 就不可能，而不是靠人记住。
fn reload_routes(roots: &Roots) -> Result<usize, String> {
    let Some(routes) = legion_core::local_server::global().and_then(|s| s.routes()) else {
        return Ok(0);
    };
    let profiles = FsProfileStore::new(roots.profiles())
        .list()
        .map_err(|e| format!("读 profile 列表失败：{e}"))?;
    Ok(legion_core::local_server::model_routes::load_from_profiles(
        &routes, &profiles,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real_body() -> AvailableModels {
        // ten 在 #612 里贴的真实响应（跟 model_catalog 的测试同源）
        legion_core::model_catalog::parse_available(
            r#"{
              "models": [{
                "model": "deepseek-flash",
                "display": "DeepSeek V4.1 Flash",
                "context": 1048576,
                "vision": true,
                "channel": "deepseek-official",
                "group": "default",
                "is_default": true
              }],
              "default_model": "deepseek-flash",
              "empty": false,
              "revision": "1-1794861367"
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn 形状转换不改事实() {
        let c = to_choices(&real_body());
        assert_eq!(c.models.len(), 1);
        assert_eq!(c.models[0].model, "deepseek-flash", "id 逐字不变");
        assert_eq!(c.models[0].display, "DeepSeek V4.1 Flash");
        assert_eq!(c.models[0].context, 1048576);
        assert_eq!(c.models[0].vision, Some(true));
        assert!(c.models[0].is_default);
        assert_eq!(c.default_model.as_deref(), Some("deepseek-flash"));
        assert!(!c.empty);
        assert!(c.unavailable_reason.is_none());
    }

    /// ⚠️ `vision: null` 必须原样传到前端 —— 前端要靠它区分「不能看图」和「不知道」。
    #[test]
    fn vision_未知要原样传下去() {
        let a = legion_core::model_catalog::parse_available(
            r#"{"models":[{"model":"x"}],"default_model":"x"}"#,
        )
        .unwrap();
        let c = to_choices(&a);
        assert_eq!(c.models[0].vision, None, "未知就是未知，别变成 false");
    }

    /// `empty: true` 要传下去，且**不该被当成错误**。
    #[test]
    fn empty_传下去且不算错误() {
        let a = legion_core::model_catalog::parse_available(
            r#"{"models":[],"default_model":"","empty":true}"#,
        )
        .unwrap();
        let c = to_choices(&a);
        assert!(c.empty);
        assert!(c.models.is_empty());
        assert!(
            c.unavailable_reason.is_none(),
            "还没配货不是「拉不到」，别给一个错误原因"
        );
        assert_eq!(c.default_model, None, "空串要当「没给」");
    }

    // ══════════════════════════════════════════════════════
    //  ⭐⭐ #654：写盘之后路由表必须跟着更新
    // ══════════════════════════════════════════════════════

    /// 造一套隔离的 roots。
    fn tmp_roots(tag: &str) -> (legion_core::Roots, std::path::PathBuf) {
        let data = std::env::temp_dir().join(format!(
            "legion-apply-test-{}-{}-{tag}",
            std::process::id(),
            legion_core::model_catalog::now_secs()
        ));
        let home = data.join("home");
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let roots = legion_core::Roots::from_home_with_data(&home, Some(&data));
        (roots, data)
    }

    /// ⭐⭐⭐ **这条就是 #654 本身。**
    ///
    /// # 它守的是什么
    ///
    /// 煊 2026-11-18 真机：**新建 agent → 立刻发消息 → 发不出去**，必须重启才自愈。
    /// 根因是 `create_agent` 只写盘、没重载内存路由表。
    ///
    /// # 为什么负向验证会真红
    ///
    /// 把 [`apply_agent_write`] 里那次 `reload_routes` 删掉 ⇒ 表还是空的
    /// ⇒ `resolve("t1")` 返回 `LogicNameNotConfigured` ⇒ 这条断言红。
    ///
    /// ⚠️ 这条**不能只测「盘上有这个 profile」** —— 那测的是写盘，
    /// 而 bug 恰恰在「盘写了、表没跟上」。必须查**路由表**。
    ///
    /// ⚠️ 用 `resolve` 而不是「查 presets 长度」：`resolve` 才是
    /// agent 发消息时真正走的那条路（#641 的教训：测试和真实调用链之间那道缝）。
    #[test]
    fn 新建_agent_之后路由表里立刻有它() {
        use legion_core::ProfileStore as _;
        let _guard = TABLE_SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        ensure_router();
        let (roots, dir) = tmp_roots("create");

        apply_agent_write(&roots, |store| {
            store
                .create(
                    "t1",
                    "T1",
                    None,
                    Some("my-model".into()),
                    Some("dgc".into()),
                    None,
                )
                .map_err(|e| e.to_string())
        })
        .expect("创建应该成功");

        let routes = legion_core::local_server::global()
            .and_then(|s| s.routes())
            .expect("测试前提：全局 router 必须起来了");
        let r = routes
            .resolve("t1")
            .expect("⚠️ 新建的 agent 必须在内存路由表里 —— 不在就是 #654 复发了");

        assert_eq!(r.model, "my-model", "模型要跟着进表");
        assert_eq!(r.provider_id, "dgc", "provider 也要跟着进表");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ⭐ **迁移那条路也一样**（同一个缺口的另一个调用点）。
    ///
    /// `migrate_missing_models_at` 以前只写盘不重载 ⇒ 迁移补完 model 之后，
    /// **同一进程内那个 agent 依然发不出消息**。
    #[test]
    fn 走编排函数写盘_路由表跟着更新_老配置会被清掉() {
        use legion_core::ProfileStore as _;
        let _guard = TABLE_SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        ensure_router();
        let (roots, dir) = tmp_roots("replace");

        apply_agent_write(&roots, |store| {
            store
                .create(
                    "t2",
                    "T2",
                    None,
                    Some("m1".into()),
                    Some("dgc".into()),
                    None,
                )
                .map_err(|e| e.to_string())
        })
        .unwrap();

        let routes = legion_core::local_server::global()
            .and_then(|s| s.routes())
            .expect("前提：有路由表");
        assert_eq!(routes.resolve("t2").unwrap().model, "m1");

        // 改模型 → 必须立刻生效（同一条编排函数）
        apply_agent_write(&roots, |store| {
            store
                .update_model("t2", Some("m2".into()), Some("dgc".into()), None)
                .map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(
            routes.resolve("t2").unwrap().model,
            "m2",
            "⚠️ 改完必须立刻生效 —— 这就是「改了没生效」那个坑"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ⚠️⚠️ **重载失败不能被静默吞掉** —— 那是「半成功」。
    ///
    /// # 为什么必须有这条
    ///
    /// `apply_agent_write` 的两个步骤里，第一步（写盘）成功、第二步（重载）失败，
    /// 是最难查的形状：
    ///
    /// ```text
    /// 用户以为改好了 → 实际下一轮还是旧模型 → 不报错 → 他会一直试
    /// ```
    ///
    /// ⇒ 必须返回 `Err` 并把「已经写进配置了」说出来（**别让用户以为白写了**）。
    ///
    /// # 怎么造出「写盘成功、重载失败」
    ///
    /// 在写盘闭包里**把 `profiles` 目录换成一个文件** ——
    /// `list()` 里 `read_dir` 会失败（不是目录），于是重载必然报错。
    ///
    /// ⚠️ 这个手法有点人造，但它验的判据是真的：**半成功必须说出来**。
    #[test]
    fn 重载失败时_必须报错而不是静默成功() {
        use legion_core::ProfileStore as _;
        let _guard = TABLE_SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        ensure_router();
        let (roots, dir) = tmp_roots("reload-fail");

        let profiles_path = roots.profiles();
        let res = apply_agent_write(&roots, move |store| {
            let created = store
                .create("t9", "T9", None, Some("m".into()), Some("dgc".into()), None)
                .map_err(|e| e.to_string())?;
            // ⚠️ 写盘"成功"了 —— 现在把目录换成文件，让重载必然失败
            let _ = std::fs::remove_dir_all(&profiles_path);
            let _ = std::fs::write(&profiles_path, b"not a directory");
            Ok(created)
        });

        let err = res.expect_err("⚠️ 重载失败必须返回 Err，不能静默成功");
        assert!(
            err.contains("重载失败"),
            "文案要说清是哪一步坏了，实际：{err}"
        );
        assert!(
            err.contains("已经写进配置"),
            "⚠️ 必须告诉用户「盘上已经写了」—— 否则他会以为白改了一次。实际：{err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    // ══════════════════════════════════════════════════════
    //  ⭐⭐ #721：整表替换必须串行（两个写者不许交错）
    // ══════════════════════════════════════════════════════

    /// ⭐⭐⭐ **#721：两个写者不许同时进出临界区。**
    ///
    /// # 它守的是什么
    ///
    /// [`reload_routes`] 不是增量改表，而是「从盘读全表 → `replace_all` 整表替换」。
    /// 两个写者交错时，**先读快照的那个会把后写的盖掉**：
    ///
    /// ```text
    /// A 读盘快照 {old}  →  B 写 t2、替换成 {old,t2}  →  A 替换成 {old}
    /// ```
    ///
    /// ⇒ 表里凭空少一个 agent，**重启才自愈**。症状同 #654，成因完全不同。
    ///
    /// # 为什么不直接撞那个 bug
    ///
    /// 那个窗口只有几十纳秒（#721 里本地采样 200 轮没复现）。
    /// **靠运气命中的测试不算守** —— 所以换个能稳定复现的判据：
    /// 在写盘闭包里记下「我在临界区里」的起止时刻，两个线程的区间**必须不重叠**。
    /// 重叠 = 锁没生效 = 那个交错重新敞开。
    ///
    /// ⚠️ 负向验证：把 [`apply_agent_write`] 里那次 `with_table_write` 去掉 ⇒
    /// 两个区间重叠 ⇒ 红。
    ///
    /// ⚠️ 子线程**不拿** `TABLE_SERIAL`（拿了就串行了，测不到东西）——
    /// 主线程拿它独占全局表，挡住别的用例。
    #[test]
    fn 两个写者不会同时进出临界区() {
        use std::sync::mpsc;
        let _guard = TABLE_SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        ensure_router();

        let (ra, da) = tmp_roots("race-a");
        let (rb, db) = tmp_roots("race-b");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let (tx, rx) = mpsc::channel();

        let mut handles = Vec::new();
        for (roots, agent) in [(ra, "ra"), (rb, "rb")] {
            let b = barrier.clone();
            let tx = tx.clone();
            handles.push(std::thread::spawn(move || {
                use legion_core::ProfileStore as _;
                b.wait(); // 两边同时起步，尽量让它们真撞上
                let r = apply_agent_write(&roots, |store| {
                    let t0 = std::time::Instant::now();
                    store
                        .create(
                            agent,
                            agent,
                            None,
                            Some("m".into()),
                            Some("dgc".into()),
                            None,
                        )
                        .map_err(|e| e.to_string())?;
                    // 故意待在临界区里 —— 锁没生效的话这段就是重叠窗口
                    std::thread::sleep(std::time::Duration::from_millis(80));
                    let t1 = std::time::Instant::now();
                    let _ = tx.send((t0, t1));
                    Ok(())
                });
                r.expect("写盘应该成功");
            }));
        }
        for h in handles {
            let _ = h.join();
        }
        drop(tx);

        let mut spans: Vec<(std::time::Instant, std::time::Instant)> = rx.iter().collect();
        assert_eq!(spans.len(), 2, "两个写者都该跑完并报到");
        spans.sort_by_key(|s| s.0);
        assert!(
            spans[0].1 <= spans[1].0,
            "⚠️ 两个写者的临界区重叠了 —— 「写盘 + 读盘 + 整表替换」又可能交错，#721 复发"
        );

        let _ = std::fs::remove_dir_all(&da);
        let _ = std::fs::remove_dir_all(&db);
    }

    // ── byok 合并（#623 / #625 P1）─────────────────────────

    /// ⚠️ 造一个干净的 data_root（**不能碰真 `~/.legion`**）。
    fn tmp_root(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "legion-models-test-{}-{}-{tag}",
            std::process::id(),
            legion_core::model_catalog::now_secs()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 往 `models-cache.json` 写几条（模拟 `fetch_all` 已经拉过）。
    fn seed_cache(root: &std::path::Path, entries: &[(&str, &str)]) {
        let cat = legion_core::model_catalog::ModelCatalog {
            models: entries
                .iter()
                .map(|(pid, mid)| legion_core::model_catalog::ModelEntry {
                    provider_id: (*pid).to_string(),
                    model_id: (*mid).to_string(),
                    display_name: None,
                })
                .collect(),
            fetched_at: Some(legion_core::model_catalog::now_secs()),
        };
        legion_core::model_catalog::save_cache(root, &cat).unwrap();
    }

    /// ⭐⭐ **这一刀的核心判据**：dgc 拿不到 ≠ 整个清单为空。
    ///
    /// #625 的 ②：「纯 BYOK 用户零配置跑不起来」。
    /// 以前 `list_models` 只要 dgc 没登录就**整个提前返回**，
    /// byok 的模型根本没机会出现。
    #[test]
    fn dgc_没登录_byok_的模型照样在() {
        let root = tmp_root("dgc-down");
        seed_cache(&root, &[("magpie", "opencode-go/gpt-5")]);

        // dgc 那半段：失败（模拟没登录）
        let dgc = ModelChoices {
            models: Vec::new(),
            default_model: None,
            empty: false,
            unavailable_reason: Some("还没登录".to_string()),
            cached_at: None,
            stale: false,
        };

        let merged = merge_byok(dgc, &root, false);

        assert_eq!(merged.models.len(), 1, "byok 的模型必须在");
        assert_eq!(merged.models[0].provider, "magpie");
        assert_eq!(merged.models[0].model, "opencode-go/gpt-5");
        assert!(!merged.empty, "有一条可选就不算空");
        // ⚠️ dgc 的失败原因**不能吞掉** —— 用户要知道那半为什么没有
        assert!(
            merged.unavailable_reason.unwrap().contains("没登录"),
            "dgc 那半失败的原因要带出来"
        );
    }

    /// ⭐⭐ **测 `list_models` 本身，不是只测 `merge_byok`**（#625 P1）。
    ///
    /// ## ⚠️ 为什么必须补这一条
    ///
    /// 我第一版只测 `merge_byok`（纯函数，好测）。负向验证时发现：
    /// 把「dgc 失败就整个提前返回」改回 `list_models` 里，**11 条测试全绿**
    /// —— 它们都绕过了那个提前返回。
    ///
    /// ⇒ 测的是「拼接逻辑对不对」，漏了「拼接逻辑有没有被调用」。
    /// 而这正是 #625 那个 bug 的形状：**函数写对了，但从没被走到**。
    ///
    /// ## 怎么让它可测
    ///
    /// 测试进程的 `Roots::detect()` 指向一个隔离的临时 home（`paths.rs`
    /// 的 `isolated_test_home`），所以可以**往里面写缓存**再跑真函数。
    #[test]
    fn list_models_不会因为_dgc_没登录就吞掉_byok() {
        // ⚠️ 前提：本机没登录 dgc。登录着的话 dgc 会走通，测不到「失败分支」。
        let signed_in = legion_ides::dgc_account::DgcAccount::from_env()
            .map(|d| d.is_signed_in())
            .unwrap_or(false);
        if signed_in {
            eprintln!("跳过：本机已登录 dgc，测不到「dgc 失败」那条分支");
            return;
        }

        // ⚠️ 而且需要 `DGC_BASE_URL` 缺失或拿不到凭据 —— 两者都在才对得上现场。
        //    （配了 base_url 但没登录，dgc_choices 也走「没登录」那条。）

        let data_root = legion_core::Roots::detect().data().to_path_buf();
        std::fs::create_dir_all(&data_root).unwrap();

        // 往**隔离 home** 里写一份 byok 缓存（模拟 `fetch_all` 已经拉过）
        seed_cache(&data_root, &[("magpie", "opencode-go/gpt-5")]);

        let got = list_models(None);

        assert!(
            got.models.iter().any(|m| m.provider == "magpie"),
            "⚠️ dgc 没登录时，byok 的模型**仍然必须**出现在清单里 \
             （#625 的 ②：纯 BYOK 用户得能选模型）。实际拿到 {} 条：{:?}",
            got.models.len(),
            got.models
                .iter()
                .map(|m| format!("{}/{}", m.provider, m.model))
                .collect::<Vec<_>>()
        );
        assert!(!got.empty, "有 byok 模型就不算空");
    }

    /// 自营在前、byok 在后（顺序不是随便定的：自营是我们主推的商品）。
    #[test]
    fn 自营排前面_byok_跟在后面() {
        let root = tmp_root("order");
        seed_cache(&root, &[("magpie", "m1")]);

        let mut dgc = ModelChoices {
            models: Vec::new(),
            default_model: None,
            empty: false,
            unavailable_reason: None,
            cached_at: None,
            stale: false,
        };
        dgc.models = vec![ModelOption {
            model: "deepseek-flash".into(),
            display: "DeepSeek".into(),
            context: 100,
            vision: Some(true),
            is_default: true,
            provider: "dgc".into(),
        }];

        let merged = merge_byok(dgc, &root, false);
        assert_eq!(merged.models.len(), 2);
        assert_eq!(merged.models[0].provider, "dgc", "自营在前");
        assert_eq!(merged.models[1].provider, "magpie", "byok 在后");
    }

    /// ⚠️ **同名模型必须是两条**，且靠 `provider` 能分开。
    ///
    /// 这是 #625 第 ④ 条的直接反例：只按 `model` 选 ⇒ 静默走错上游、换错账单账户。
    #[test]
    fn 同名模型是两条_靠_provider_区分() {
        let root = tmp_root("dup");
        // byok 那条**故意**跟自营同名
        seed_cache(&root, &[("magpie", "deepseek-flash")]);

        let mut dgc = ModelChoices {
            models: Vec::new(),
            default_model: Some("deepseek-flash".into()),
            empty: false,
            unavailable_reason: None,
            cached_at: None,
            stale: false,
        };
        dgc.models = vec![ModelOption {
            model: "deepseek-flash".into(),
            display: "DeepSeek".into(),
            context: 100,
            vision: Some(true),
            is_default: true,
            provider: "dgc".into(),
        }];

        let merged = merge_byok(dgc, &root, false);

        let hits: Vec<&ModelOption> = merged
            .models
            .iter()
            .filter(|m| m.model == "deepseek-flash")
            .collect();
        assert_eq!(hits.len(), 2, "同名必须两条，不能去重");
        assert_eq!(hits[0].provider, "dgc");
        assert_eq!(hits[1].provider, "magpie");
        // ⚠️ `(provider, model)` 组合唯一 —— 这才是真正的唯一标识
        assert_ne!(
            (hits[0].provider.as_str(), hits[0].model.as_str()),
            (hits[1].provider.as_str(), hits[1].model.as_str())
        );
    }

    /// byok 那半段不会篡改「默认模型」—— 默认只认 dgc。
    ///
    /// ⚠️ 「按 provider 各自给默认」是 #625 P3 的事，别在这里顺手替用户挑一个。
    #[test]
    fn byok_不会抢默认模型() {
        let root = tmp_root("default");
        seed_cache(&root, &[("magpie", "m1")]);

        let dgc = ModelChoices {
            models: Vec::new(),
            default_model: Some("deepseek-flash".into()),
            empty: false,
            unavailable_reason: None,
            cached_at: None,
            stale: false,
        };
        let merged = merge_byok(dgc, &root, false);
        assert_eq!(merged.default_model.as_deref(), Some("deepseek-flash"));

        // dgc 没给默认 ⇒ 还是 None（**不要**拿 byok 的第一个顶上）
        let dgc2 = ModelChoices {
            models: Vec::new(),
            default_model: None,
            empty: false,
            unavailable_reason: None,
            cached_at: None,
            stale: false,
        };
        let merged2 = merge_byok(dgc2, &root, false);
        assert_eq!(merged2.default_model, None, "byok 不该被当成平台默认");
    }

    /// 没有 byok 缓存 ⇒ **不是错误**（大多数用户就没有 byok provider）。
    #[test]
    fn 没有_byok_缓存不是错误() {
        let root = tmp_root("nocache");
        let byok = byok_choices(&root, false);
        assert!(byok.models.is_empty());
        assert!(
            byok.unavailable_reason.is_none(),
            "没配 byok provider 是常态，不该给用户看红字"
        );
    }

    /// 缓存坏了 ⇒ 报原因，但不拖累别的。
    #[test]
    fn byok_缓存坏了要说原因() {
        let root = tmp_root("bad");
        std::fs::write(legion_core::model_catalog::path(&root), b"{ not json").unwrap();
        let byok = byok_choices(&root, false);
        assert!(byok.models.is_empty());
        assert!(byok.unavailable_reason.is_some(), "坏了要吭声");
    }

    /// byok 的模型没有 context / vision 信息 —— 是 `0` / `None`，**不是**编出来的值。
    #[test]
    fn byok_的_context_和_vision_是未知不是编的() {
        let root = tmp_root("unknown");
        seed_cache(&root, &[("magpie", "m1")]);
        let byok = byok_choices(&root, false);
        assert_eq!(byok.models[0].context, 0, "0 = 未知");
        assert_eq!(byok.models[0].vision, None, "None = 不知道，不是 false");
        assert!(!byok.models[0].is_default, "byok 不该自封默认");
    }

    // ── ⚠️⚠️ 两半段不能重叠（#646）──────────────────────────

    /// `byok_choices` 的取义是「**用户自己配的** provider」。
    ///
    /// # 为什么这条现在必须有
    ///
    /// `models-cache.json` 是 `fetch_all` 拉的，而 `fetch_all` 的 sources
    /// 在 #646 之后**含 dgc**（dgc 变成恒在了）。而 dgc 的商品清单走的是
    /// `available-models`（`dgc_choices`），不走 `/v1/models`。
    ///
    /// 不过滤的后果：同一个 `dgc/deepseek-flash` **在两半段各出现一次** ——
    /// 菜单里全是双胞胎，而且「自定义 provider」这个标签会变成假的。
    #[test]
    fn byok_那半段不列平台自营的模型() {
        let root = tmp_root("nodgc");
        // 模拟：fetch_all 同时拉了 dgc 和 magpie
        seed_cache(
            &root,
            &[
                ("dgc", "deepseek-flash"),
                ("dgc", "deepseek-v4-pro"),
                ("magpie", "auto/deepseek-flash"),
            ],
        );
        let byok = byok_choices(&root, false);

        let ids: Vec<(&str, &str)> = byok
            .models
            .iter()
            .map(|m| (m.provider.as_str(), m.model.as_str()))
            .collect();
        assert_eq!(
            ids,
            vec![("magpie", "auto/deepseek-flash")],
            "平台自营那条只能从 dgc_choices 出，不能跑到 byok 这半段来"
        );
    }

    /// 对照组：**只剩 dgc 时，byok 那半段是空的**（不是报错）。
    #[test]
    fn 缓存里只有_dgc_时_byok_半段为空且不报错() {
        let root = tmp_root("onlydgc");
        seed_cache(&root, &[("dgc", "deepseek-flash")]);
        let byok = byok_choices(&root, false);
        assert!(byok.models.is_empty());
        assert!(
            byok.unavailable_reason.is_none(),
            "用户没配 byok provider 是常态，不该因为“过滤后为空”而报错"
        );
    }

    /// effort 的词表要跟前端对得上（前端只能传这五个 + null）。
    #[test]
    fn effort_词表就这五个() {
        for (s, want) in [
            ("minimal", ModelEffort::Minimal),
            ("low", ModelEffort::Low),
            ("medium", ModelEffort::Medium),
            ("high", ModelEffort::High),
            ("xhigh", ModelEffort::Xhigh),
        ] {
            assert_eq!(ModelEffort::parse(s), Some(want), "{s} 应该认");
            assert_eq!(want.as_str(), s, "{s} 写回去要一致");
        }
        assert_eq!(
            ModelEffort::parse("HIGH"),
            Some(ModelEffort::High),
            "大小写不敏感"
        );
        assert_eq!(ModelEffort::parse("highest"), None, "不认识的必须 None");
    }

    // ══════════════════════════════════════════════════════
    //  ⭐⭐ #890：配了新 provider 之后，清单得自己跟上
    // ══════════════════════════════════════════════════════
    //
    // 煊 2026-11-23 报的是两句话，其实是**两个不同根因**：
    //
    // | 他说的 | 根因 | 守住它的测试 |
    // |---|---|---|
    // | 「加完供应商要重启才刷新」 | 保存后从来没人重拉缓存 | core 的 `store_*` 四条 |
    // | 「点刷新列表都没用」 | `force` 根本没传给 BYOK 那半段 | `force_*` 下面这条 |

    /// 起一个假的 `/models` 服务，返回固定 JSON。
    fn serve_models(body: &'static str) -> u16 {
        use std::io::{Read as _, Write as _};
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("绑端口");
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in l.incoming() {
                let Ok(mut s) = stream else { break };
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        port
    }

    /// 写一条 custom provider 进 `providers.toml`（明文 key，走 #630 那条路）。
    ///
    /// ⚠️ 只在 `byok` feature 下有用：不带 feature 时 `providers::save` 直接 Err，
    /// 而 `resolve_provider_sources` 也压根不读这个文件。
    #[cfg(feature = "byok")]
    fn seed_provider(root: &std::path::Path, id: &str, base_url: &str) {
        let list = legion_core::providers::ProviderList {
            providers: vec![legion_core::providers::ProviderEntry {
                id: id.to_string(),
                display_name: None,
                kind: legion_core::providers::ProviderKind::Custom,
                base_url: Some(base_url.to_string()),
                api_key: Some("sk-test".to_string()),
                api_key_secret: None,
                models: None,
            }],
            unknown: Default::default(),
        };
        // ⚠️ `save`（而不是 `save_with(.., true)`）在测试构建里会直接 Err：
        // 默认不带 `byok` feature ⇒ `BYOK_ENABLED = false`。测试要明确说「开关是开的」。
        legion_core::providers::save_with(root, &list, true).unwrap();
    }

    /// ⭐⭐⭐ **这条就是煊说的「点刷新列表都没用」。**
    ///
    /// # 它守的是什么
    ///
    /// `list_models(force)` 的 `force` 以前**只传给 dgc 那半段**；BYOK 那半段
    /// 怎么传都只读缓存。于是菜单里那个「刷新」对 BYOK 用户是个**假按钮** ——
    /// 点了、转一圈、什么都没变，而且不报错。
    ///
    /// # 为什么要分三段验
    ///
    /// 只验「force 后有一条」是不够的：把 force 实现成「返回别处的旧数据」
    /// 也能绿。所以三段是：
    ///
    /// 1. 不 force + 缓存空 ⇒ 空（**这就是用户重启前的现场**）
    /// 2. force ⇒ 真有（证明确实打了网络）
    /// 3. 不 force 再看 ⇒ 还有（证明 force 拉到的**落了盘**，不是只活在这一次返回值里）
    #[test]
    fn force_时_byok_真的现拉_不是只读缓存() {
        let root = tmp_root("force-fetch");
        // 现场：配了 provider，但缓存里一条都没有（跟煊那台机器上一模一样：
        // `models-cache.json` 里只有 dgc / magpie，deepseek 一条都没）
        seed_cache(&root, &[]);
        let port = serve_models(r#"{"data":[{"id":"deepseek-flash"}]}"#);
        let sources = vec![legion_core::model_catalog::ProviderSource {
            id: "deepseek".to_string(),
            base_url: format!("http://127.0.0.1:{port}"),
            api_key: "sk-test".to_string(),
            // 自动拉（#902 之前就是这个行为）
            manual_models: Vec::new(),
        }];

        // ① 不 force：只读缓存 ⇒ 一条都没有
        let cold = byok_choices(&root, false);
        assert!(
            cold.models.is_empty(),
            "不 force 时只读缓存，应该是空的；实际：{:?}",
            cold.models.iter().map(|m| &m.model).collect::<Vec<_>>()
        );

        // ② force：现拉 ⇒ 有
        let hot = byok_choices_with(&root, true, || sources);
        assert_eq!(
            hot.models.len(),
            1,
            "force 必须真的去打网络；实际：{:?}",
            hot.models.iter().map(|m| &m.model).collect::<Vec<_>>()
        );
        assert_eq!(hot.models[0].model, "deepseek-flash");
        assert_eq!(hot.models[0].provider, "deepseek");

        // ③ 真的落盘了 —— 下次不 force 也能看到（不然就是「刷一次新一次」）
        let after = byok_choices(&root, false);
        assert_eq!(after.models.len(), 1, "force 拉到的应该落盘");
    }

    /// ⭐ **删掉一个 provider 之后，它的模型立刻从菜单里消失**（验收判据 3）。
    ///
    /// 这里验的是 `delete_provider` 调的那一手 `remove_provider` ——
    /// **不依赖网络**。重拉可能失败（离线 / 剩下的全挂），而失败时缓存不会
    /// 更新，那些模型会一直留着，用户选一个发出去 404/502，
    /// 原因指向一个两天前就删掉的供应商。
    #[test]
    fn 删掉_provider_后它的模型立刻消失() {
        let root = tmp_root("deleted-provider");
        // 缓存里有两条：要删的 `gone` 和要留的 `magpie`
        seed_cache(&root, &[("gone", "g1"), ("magpie", "m1")]);

        let removed =
            legion_core::model_catalog::remove_provider(&root, "gone").expect("剔缓存不该失败");
        assert_eq!(removed, 1, "应剔掉 1 条（gone/g1）");

        let c = byok_choices(&root, false);
        let ids: Vec<&str> = c.models.iter().map(|m| m.provider.as_str()).collect();
        assert!(!ids.contains(&"gone"), "已删的还在：{ids:?}");
        assert!(ids.contains(&"magpie"), "不该误伤别的 provider：{ids:?}");
    }

    /// ⚠️ **不许按「配置白名单」过滤缓存**：缓存里有不由用户配置管的条目。
    ///
    /// 这条守的是一个我真实写错过一版的判据：第一版是「缓存里的 provider
    /// 必须在 `providers.toml` 里」，结果 `default_list()` 只有 dgc 一条
    /// ⇒ magpie 的模型全被误杀。现象是「菜单里一大半模型凭空消失」，
    /// 而用户什么都没改。
    #[test]
    fn 缓存里的_magpie_不因为不在_providers_toml_就消失() {
        let root = tmp_root("magpie-not-in-toml");
        seed_cache(&root, &[("magpie", "m1")]);
        // 完全没有 providers.toml（`load` → `None` → `default_list` 只有 dgc）

        let c = byok_choices(&root, false);
        assert_eq!(
            c.models.len(),
            1,
            "缓存里有的就该在；实际：{:?}",
            c.models.iter().map(|m| &m.model).collect::<Vec<_>>()
        );
    }

    /// 整机路径：`byok_choices(root, true)` 真的读 `providers.toml` 并拉网络。
    ///
    /// # ⚠️ 这条在 CI 里**不跑**
    ///
    /// `resolve_provider_sources` 读 `providers.toml` 受 `BYOK_ENABLED` 控制，
    /// 而 CI 的 `cargo test --workspace` **不带** `--features byok` ——
    /// 那个构建里 BYOK 功能整个不存在（只剩 dgc 一条路），这条测了也没意义。
    ///
    /// ⇒ 核心判据由上面那条**注入式**测试守（跟 feature 无关）；
    ///    这条是本地带 `--features byok` 时把「真实装配」也验一遍的补充。
    #[cfg(feature = "byok")]
    #[test]
    fn force_走真实装配_读_providers_toml_并现拉() {
        let root = tmp_root("force-real-wiring");
        seed_cache(&root, &[]);
        let port = serve_models(r#"{"data":[{"id":"ds-flash"}]}"#);
        seed_provider(&root, "deepseek", &format!("http://127.0.0.1:{port}"));

        let cold = byok_choices(&root, false);
        assert!(cold.models.is_empty(), "缓存空时不 force 应该是空的");

        let hot = byok_choices(&root, true);
        assert_eq!(
            hot.models.len(),
            1,
            "force + 真实装配必须拉到；实际：{:?}",
            hot.models.iter().map(|m| &m.model).collect::<Vec<_>>()
        );
        assert_eq!(hot.models[0].provider, "deepseek");
    }
}
