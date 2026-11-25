//! ⭐⭐ **模型候选清单**（#487）—— 从各 provider 用**标准 OpenAI `/models`** 拉回来合并。
//!
//! # 只用标准 OpenAI 字段（煊 2026-11-16 拍板）
//!
//! > 「所有的模型列表都用标准的 openai api 的 `/models` 拉就行了。」
//!
//! ```json
//! { "object": "list",
//!   "data": [ { "id": "deepseek-flash", "object": "model",
//!               "created": 0, "owned_by": "workbuddy" } ] }
//! ```
//!
//! ⚠️ **不依赖任何厂商扩展字段**。本机 magpie 会额外回 `context_length` /
//! `reasoning_levels` / `modalities` 这些 —— 但别的网关（OpenAI 官方、自建）
//! 根本没有。依赖它们就＝**绑死在某个网关上**，而 legion 要连的是所有网关。
//!
//! ⇒ 扩展字段一个都不读。要展示 token 数、能力这些，将来是另一件事。
//!
//! # ⚠️⚠️ 唯一标识是 `(provider_id, model_id)`
//!
//! 不同 provider **必然重名** —— `gpt-4o`、`deepseek-flash` 谁都有。
//! 只用 `model_id` 的话，用户切了 provider，另一个 provider 的同名模型会静默生效：
//! 花钱的账户变了、能力可能完全不同、**界面上看不出来**。
//!
//! 这跟 `ModelPreset::provider_id` 是同一条判据。
//!
//! # ⚠️ 缓存：过期不删，只标 stale
//!
//! | | 行为 |
//! |---|---|
//! | 新鲜（< [`TTL_SECS`]） | 直接用 |
//! | 过期 | **仍然返回**，但 `is_fresh()` 是 `false`（调用方决定要不要刷新） |
//! | 没有缓存 | `None` ⇒ 调用方必须知道「我不知道有哪些模型」 |
//!
//! ## 为什么过期不删
//!
//! 煊的场景：「外出想本地 test」。**离线时缓存是唯一的数据来源** ——
//! 过期就删等于「没网 = 什么模型都选不了」。
//!
//! 而模型列表变化**很慢**（一个 provider 几周才加一个模型），
//! 拿一天前的清单比「什么都没有」好得多。
//!
//! ⚠️ 但**必须标出来**：不然「服务端下架了，客户端还在用」会变成
//! 「用户选了一个不存在的模型，报一个看不懂的 404」。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 缓存多久算「新鲜」。24 小时。
///
/// ⚠️ 这个数字的依据：模型列表变化很慢（不是实时数据），
/// 而拉一遍要打 N 个网络请求。一天一次是「够新且不烦人」的平衡。
pub const TTL_SECS: u64 = 24 * 60 * 60;

const FILE_NAME: &str = "models-cache.json";

/// 一条候选模型。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModelEntry {
    /// 哪个 provider 的（**唯一标识的另一半**，见模块注释）。
    pub provider_id: String,
    /// `/models` 返回的 `id`。
    ///
    /// ⚠️ **用它，不是 `display_name`** —— 拿显示名当 model 参数会 400
    /// （`model_routes.rs` 里那条实测：`deepseek-v4.1-flash` 400）。
    pub model_id: String,
    /// 显示名。**只有 provider 真给了才有** —— 标准 OpenAI 没有这个字段，
    /// 那时界面显示 `model_id` 就行。
    ///
    /// ⚠️ 不要编一个（比如把 `deepseek-flash` 变成 "Deepseek Flash"）——
    /// 界面上的名字该跟 API 里的 id 对得上，否则用户搜不到。
    pub display_name: Option<String>,
}

impl ModelEntry {
    /// 界面 / 日志里用的名字。
    pub fn label(&self) -> &str {
        self.display_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.model_id)
    }

    /// `provider/model` —— **日志里**用它，因为单看 model_id 分不清是谁的。
    pub fn qualifier(&self) -> String {
        format!("{}/{}", self.provider_id, self.model_id)
    }
}

/// 一份缓存下来的候选清单。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModelCatalog {
    /// 拉回来的全部模型（**顺序 = provider 的顺序 + 各自 `/models` 的顺序**）。
    ///
    /// ⚠️ 不要在这里去重（跨 provider 重名是**合法**的），
    /// 也不要在 core 里排序 —— 排序是展示层的事（按 provider 分组、按名字排）。
    pub models: Vec<ModelEntry>,
    /// 上次拉取成功的时刻（epoch 秒）。
    ///
    /// ⚠️ `None` = **从没成功拉过**（不是「很久以前」）。
    /// 界面该区分这两种：「还没拉过」和「拉到过但旧了」。
    pub fetched_at: Option<u64>,
}

impl ModelCatalog {
    /// 新鲜吗（`fetched_at` 在 TTL 内）。
    pub fn is_fresh(&self, now: u64) -> bool {
        match self.fetched_at {
            Some(t) => now.saturating_sub(t) < TTL_SECS,
            None => false,
        }
    }

    /// 按 provider 分组（展示层用）。
    ///
    /// ⚠️ 用 `BTreeMap` 而不是 `HashMap`：**输出顺序必须稳定**，
    /// 否则界面上每刷新一次下拉框里的分组就换位置。
    pub fn by_provider(&self) -> BTreeMap<&str, Vec<&ModelEntry>> {
        let mut out: BTreeMap<&str, Vec<&ModelEntry>> = BTreeMap::new();
        for m in &self.models {
            out.entry(m.provider_id.as_str()).or_default().push(m);
        }
        out
    }

    /// 按 `(provider_id, model_id)` 找一条。**两个都要** —— 只按 model 找会撞名。
    pub fn find(&self, provider_id: &str, model_id: &str) -> Option<&ModelEntry> {
        self.models
            .iter()
            .find(|m| m.provider_id == provider_id && m.model_id == model_id)
    }

    /// 某 provider 下的模型数（日志用）。
    pub fn count_for(&self, provider_id: &str) -> usize {
        self.models
            .iter()
            .filter(|m| m.provider_id == provider_id)
            .count()
    }
}

/// 现在（epoch 秒）。
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ── 缓存读写 ─────────────────────────────────────────────────────────

pub fn path(data_root: &Path) -> PathBuf {
    data_root.join(FILE_NAME)
}

/// 读缓存。
///
/// - `Ok(None)` —— 没有缓存文件（从没拉过）
/// - `Err(e)` —— 文件坏了 / 读不了
///
/// ⚠️ **坏缓存不该让启动失败** —— 调用方拿到 `Err` 应当当成「没有」，
/// 然后去拉一次。缓存是**加速器**，不是事实源。
pub fn load_cache(data_root: &Path) -> Result<Option<ModelCatalog>, String> {
    let p = path(data_root);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读 {} 失败：{e}", p.display())),
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    let cat: ModelCatalog =
        serde_json::from_str(&text).map_err(|e| format!("{} 不是合法 JSON：{e}", p.display()))?;
    Ok(Some(cat))
}

/// 写缓存（**原子写**）。
pub fn save_cache(data_root: &Path, cat: &ModelCatalog) -> Result<(), String> {
    let p = path(data_root);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建 {} 失败：{e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(cat).map_err(|e| format!("序列化失败：{e}"))?;

    // 原子写：`.tmp` → rename。写到一半被杀 ⇒ 下次读到半截 JSON ⇒
    // 整个清单丢（同 registries.rs / providers.rs 的判据）。
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("替换 {} 失败：{e}", p.display()))?;
    Ok(())
}

// ── 拉取 ─────────────────────────────────────────────────────────────

/// 从一个 provider 拉 `/models`。
///
/// # ⚠️ 按标准 OpenAI 解析
///
/// 只认 `data[].id`（+ 可选的 `display_name`，非标但常见）。
/// **别的一律不读** —— 见模块注释。
///
/// # 参数
///
/// - `base_url` —— **上游的完整前缀**（#902）。带不带 `/v1` 都行：本函数**不削不补**，
///   就是直接在后面拼 `/models`。所以调用方填什么，上游就收到什么。
pub fn fetch_from(
    provider_id: &str,
    base_url: &str,
    api_key: &str,
    timeout: std::time::Duration,
) -> Result<Vec<ModelEntry>, String> {
    // ⚠️ **不削 `/v1`，也不补 `/v1`**（#902）。
    //
    // 以前的做法是「削尾部 /v1 → 再无条件补 /v1/models」。那个做法假设
    // 每个上游都在 `/v1` 下面。火山方舟 Agent Plan 的 OpenAI 兼容根是
    // `https://ark.cn-beijing.volces.com/api/plan/v3` —— 没有 v1 段，
    // 补上去必 404；而用户填带 /v1 的又被削掉再补回去，**两条路通到同一个 404**，
    // 用户改配置绕不过去，只能改代码。
    //
    // 现在的约定：`base_url` 就是「拼 `/models` 前那段完整前缀」。
    //
    // | 用户填的 | 打出去 |
    // |---|---|
    // | `https://api.deepseek.com/v1` | `/v1/models` |
    // | `https://api.deepseek.com` | `/models` |
    // | `.../api/plan/v3` | `/api/plan/v3/models` |
    //
    // ⚠️ 尾部斜杠还是要削（`https://x//models`）。
    let root = base_url.trim().trim_end_matches('/');
    if root.is_empty() {
        return Err(format!("provider {provider_id:?} 没有 base_url"));
    }
    let url = format!("{root}/models");

    // ⚠️ 这是**打到网关的第二个出口**（第一个是 `llm_router` 转发对话）。
    //    不设 UA 的话，magpie 上会同时出现 `ureq`（对话）和 `legion`（模型表）
    //    两个节点 —— 同一份客户端看起来像两个。
    //    后缀 `(models)` 是故意的：网关上能一眼分出「拉模型表」和「真对话」。
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .user_agent(format!("{} (models)", crate::USER_AGENT))
        .build()
        .into();

    let mut req = agent.get(&url).header("Accept", "application/json");
    if !api_key.trim().is_empty() {
        req = req.header("Authorization", &format!("Bearer {api_key}"));
    }

    let mut res = req.call().map_err(|e| match e {
        // ⚠️ 把状态码**原样带出来** —— 「404 = 这个路径不对」
        //    和「401 = key 不对」是完全不同的修法，糊成一句话用户没法查。
        //
        // ⚠️ 404 再多一句提示（#902）：改了「不削不补」的语义后，
        //    如果用户填的是**不带 `/v1`** 的根（旧文案教的写法），而
        //    这个上游只认 `/v1/models` —— 那就是这个 404。
        //    不提示的话用户只会看到「回了 404」，不知道该怎么办。
        ureq::Error::StatusCode(404) => format!(
            "provider {provider_id:?} 的 {url} 回了 404 —— \
             这个上游可能没有 `/models`，或者它的根不在你填的那一层。\n\
             如果它只认 `/v1/models`，就把 `/v1` 写进地址（现在**不会**再自动削/补）。"
        ),
        ureq::Error::StatusCode(code) => format!("provider {provider_id:?} 的 {url} 回了 {code}"),
        other => format!("provider {provider_id:?} 的 {url} 请求失败：{other}"),
    })?;

    let body = res
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("读 {url} 的响应失败：{e}"))?;

    parse_models(provider_id, &body)
}

/// 解析标准 OpenAI `/models` 响应。
///
/// ⚠️ 抽成独立函数是为了**能单测**（不用起服务器）。
pub fn parse_models(provider_id: &str, body: &str) -> Result<Vec<ModelEntry>, String> {
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| format!("provider {provider_id:?} 的响应不是 JSON：{e}"))?;

    let data = v.get("data").and_then(|d| d.as_array()).ok_or_else(|| {
        format!(
            "provider {provider_id:?} 的响应里没有 `data` 数组 —— \
                 这不是标准 OpenAI `/models` 格式"
        )
    })?;

    let mut out = Vec::with_capacity(data.len());
    for m in data {
        // ⚠️ `id` 是**唯一的必需字段**。没有它的条目直接跳过 ——
        //    宁可少一个模型，也不要一条「点下去会 400」的空 id。
        let Some(id) = m.get("id").and_then(|x| x.as_str()) else {
            continue;
        };
        if id.trim().is_empty() {
            continue;
        }

        out.push(ModelEntry {
            provider_id: provider_id.to_string(),
            model_id: id.to_string(),
            // ⚠️ `display_name` 是**非标**字段（OpenAI 官方没有）。
            //    有就用，没有就 None —— 界面退化成显示 id。
            display_name: m
                .get("display_name")
                .and_then(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        });
    }

    if out.is_empty() && !data.is_empty() {
        // ⚠️ 有 `data` 但一条都没解析出来 ⇒ 格式不对（比如 `id` 在别的键上）。
        //    这种情况**必须吭声**，否则现象是「这个 provider 一个模型都没有」。
        return Err(format!(
            "provider {provider_id:?} 回了 {} 条，但**没有一条有 `id`** —— \
             格式跟标准 OpenAI `/models` 不一致",
            data.len()
        ));
    }

    Ok(out)
}

// ── dgc 的商品清单（#612）─────────────────────────────────────
//
// ⚠️⚠️ **这跟上面那套 `/v1/models` 是两张不同形状的表，不要合并。**
//
// | | [`ModelEntry`]（`/v1/models`） | [`AvailableModel`]（`available-models`）|
// |---|---|---|
// | 谁定的 | **网关自报**（供给视图）| **dgc 后台定的**（商品视图）|
// | 有 ctx / vision 吗 | 没有（标准 OpenAI 不给）| **有** |
// | 谁用 | 用户自己配的 provider，只能拉 | 我们卖什么 |
//
// 合并会让「网关上有」和「我们卖」变成一件事 —— 那正是 #612 要分开的。

/// `GET {DGC_BASE_URL}/v1/llm/available-models` 里的一条模型。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AvailableModel {
    /// 模型 id —— **直接作为 `model` 传给 LLM 网关**，不做任何名字映射。
    ///
    /// ⚠️ #612 特地强调过：官方 DeepSeek 的 id 是 `deepseek-flash`，
    /// `deepseek-v4.1-flash` 是**火山方舟**的命名，两者不是一个东西。
    /// 目录里给什么就传什么。
    pub model: String,

    /// 展示名。服务端保证非空，但我们仍然按 `Option` 收 ——
    /// 缺了就用 `model` 显示（跟 [`ModelEntry::label`] 同一个做法：**不编名字**）。
    #[serde(default)]
    pub display: Option<String>,

    /// 上下文窗口。**0 = 未知**（#612）—— 不要当成 0 去算预算。
    #[serde(rename = "context", default)]
    pub context_window: u64,

    /// 能否看图。
    ///
    /// ## ⚠️ 为什么是 `Option<bool>` 而不是 `bool`
    ///
    /// **缺字段时不能猜。** 猜 `false` 会让 UI 把能看图的模型置灰；
    /// 猜 `true` 会让用户传图撞 `[Unsupported Image]`（#612 实测）。
    /// 未知就该显示成未知。
    #[serde(default)]
    pub vision: Option<bool>,

    /// 走哪条渠道（展示 + 排障用）。
    #[serde(default)]
    pub channel: String,

    /// 分组路由。**空 = default**（#612）。
    #[serde(default)]
    pub group: String,

    /// 服务端标的默认。UI 打标用。
    ///
    /// ⚠️ **不要靠遍历这个字段找默认** —— 顶层 `default_model` 已经算好了。
    #[serde(default)]
    pub is_default: bool,
}

impl AvailableModel {
    /// 界面用的名字（跟 [`ModelEntry::label`] 同一条判据）。
    pub fn label(&self) -> &str {
        self.display
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.model)
    }
}

/// `available-models` 的完整响应（#612 冻结的形状）。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AvailableModels {
    pub models: Vec<AvailableModel>,

    /// ⭐ 服务端**算好的**默认模型 —— 直接用，不用自己遍历。
    ///
    /// ## ⚠️ 为什么是 `Option<String>` 而不是 `String`
    ///
    /// **「服务端没给」和「默认模型叫空字符串」是两件事。**
    ///
    /// #612 保证了三条（ten 2026-11-17）：
    /// ① 永不为空（除非 `empty: true`）② 标了就是标了 ③ 类型稳定 `string`
    /// ⇒ 真出现 `None` 而 `models` 又非空，那就是**契约被违反**。
    /// 调用方要吭声，**不能自己挑一个兜底** —— 那就又变回写死了。
    ///
    /// ## ⚠️⚠️ 对「违反了怎么办」的判据变了（#649，2026-11-18）
    ///
    /// 上面那句是 #612 当时的判据。煊 2026-11-18 重新拍了：
    ///
    /// > 「如果没有，那么顺位取 model-list 第一个模型即可。」
    ///
    /// 不是自相矛盾 —— 区别在**有没有落成事实**：
    ///
    /// | | 以前担心的「挑一个」 | 现在允许的「顺位取」 |
    /// |---|---|---|
    /// | 何时定 | 每次请求、各处各挑 | **登录那一刻，一次性** |
    /// | 落不落盘 | 只在内存，下个进程就没了 | 当场写进路由表 + 缓存 |
    /// | 用户看得见吗 | 看不见 | 选择器里打钩，改得动 |
    ///
    /// ⇒ 判据：**「显式决定」和「静默兜底」的区别，是它有没有落成事实。**
    ///
    /// 具体在 `legion-webui::model_refresh::refresh` 里做 —— 那里才有
    /// 「登录那一刻」这个上下文。**本字段保持 `Option` 不变**：
    /// 「服务端没给」这个事实要如实传递上去，不能在数据层就抹平。
    #[serde(default)]
    pub default_model: Option<String>,

    /// 一个在售模型都没有。
    ///
    /// ⚠️ **这不是错误**（#612）—— 是「还没配货」的正常状态，
    /// 界面上该提示「暂无可选模型」，不该显示成网络故障。
    #[serde(default)]
    pub empty: bool,

    /// 目录版本（`条数-最新更新秒`）。
    ///
    /// ⚠️ **只做缓存判据，不做内容校验**（#612）。
    #[serde(default)]
    pub revision: String,
}

impl AvailableModels {
    /// 服务端给的默认模型（空串算「没给」）。
    pub fn default_model(&self) -> Option<&str> {
        self.default_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// 按模型 id 找一条（界面回填用）。
    pub fn get(&self, model: &str) -> Option<&AvailableModel> {
        self.models.iter().find(|m| m.model == model)
    }
}

/// 拉 dgc 的商品清单（#612）。
///
/// ## 跟 [`fetch_from`] 的三个不同
///
/// | | [`fetch_from`] | 本函数 |
/// |---|---|---|
/// | 路径 | `{provider}/v1/models` | `{dgc}/v1/llm/available-models` |
/// | 鉴权 | LLM 网关的 sk | **用户 JWT** |
/// | 查余额 | （New API 会查，这就是 #612 的病根）| **★ 不查** |
///
/// ## ⚠️ 401 的语义变了（#612 第 2 条）
///
/// 在这个端点上，401 **只剩一种含义：JWT 无效 / 过期**（用户没登录，或登录过期）。
/// 不再是「余额不足」—— 所以报错文案不能写「额度」相关的话，
/// 否则用户会去充值，而真正要做的是重新登录。
///
/// # 参数
///
/// - `base_url` —— `DGC_BASE_URL`，**原样用，一个字不改**（#946）。
///   约定是「不含 `/v1` 的根」，所以这里直接拼 `/v1/llm/available-models`。
///   如果配了带 `/v1` 的，会拼出 `/v1/v1/…` —— 报错里写着完整 URL，
///   一眼就能看出来（约定由 `DGC_BASE_URL` 自己的文档负责，代码不替它猜）。
pub fn fetch_available(
    base_url: &str,
    jwt: &str,
    timeout: std::time::Duration,
) -> Result<AvailableModels, String> {
    // ⭐ **不削 `/v1`，也不补**（#946，2026-11-25）。
    //
    // 这里以前有一段 `strip_v1()` 会把尾部的 `/v1` 削掉再拼 `/v1/llm/…`，
    // 理由是「`DGC_BASE_URL` 不带 `/v1`」。但那是在**猜**：
    // 同一个 `DGC_BASE_URL` 在 dgc 服务器的其他调用点（`dgc_account::call`）
    // 是直接 `{base}/v1/...`，两条路会漂。
    //
    // 现在的规矩：`DGC_BASE_URL` 就是「`/v1` 前那段根」，所有控制面路径
    // 统一拼 `/v1/...`。一个基址一个语义，grep 一次查得全。
    //
    // ⚠️ 尾部斜杠还是要削 —— 否则会拼出 `https://x//v1/llm/…`。
    let root = base_url.trim().trim_end_matches('/');
    if root.is_empty() {
        return Err("没有 DGC_BASE_URL ⇒ 拉不到商品清单".to_string());
    }
    let url = format!("{root}/v1/llm/available-models");

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .user_agent(format!("{} (catalog)", crate::USER_AGENT))
        .build()
        .into();

    let mut res = agent
        .get(&url)
        .header("Accept", "application/json")
        .header("Authorization", &format!("Bearer {}", jwt.trim()))
        .call()
        .map_err(|e| match e {
            // ⚠️ 401 说清是「登录态」问题，不要说成额度 —— 见函数文档。
            ureq::Error::StatusCode(401) | ureq::Error::StatusCode(403) => {
                format!(
                    "{url} 回了 401/403 —— 登录态无效或过期，需要重新登录（这**不是**额度问题）"
                )
            }
            ureq::Error::StatusCode(404) => {
                format!("{url} 回了 404 —— dgc 这一版还没有这个端点（#612）")
            }
            ureq::Error::StatusCode(code) => format!("{url} 回了 {code}"),
            other => format!("{url} 请求失败：{other}"),
        })?;

    let body = res
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("读 {url} 的响应失败：{e}"))?;

    parse_available(&body)
}

/// 解析 `available-models` 的响应。
///
/// ⚠️ 抽成独立函数是为了**能单测**（不用起服务器）—— 跟 [`parse_models`] 同一个理由。
pub fn parse_available(body: &str) -> Result<AvailableModels, String> {
    let v: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("available-models 响应不是 JSON：{e}"))?;

    let data = v.get("models").and_then(|d| d.as_array()).ok_or_else(|| {
        "available-models 响应里没有 `models` 数组 —— 这不是 #612 冻结的形状".to_string()
    })?;

    let mut out = Vec::with_capacity(data.len());
    for m in data {
        // ⚠️ `model` 是**唯一的必需字段**。缺了跳过这条 ——
        //    宁可少一个模型，也不要一条「点下去会 400」的空 id（跟 [`parse_models`] 同一条）。
        let Some(model) = m.get("model").and_then(|x| x.as_str()) else {
            continue;
        };
        if model.trim().is_empty() {
            continue;
        }

        out.push(AvailableModel {
            model: model.to_string(),
            display: m
                .get("display")
                .and_then(|x| x.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            // `context: 0` = 未知，原样收（**不要** fallback 到某个默认上下文）。
            context_window: m.get("context").and_then(|x| x.as_u64()).unwrap_or(0),
            // ⚠️ 缺字段 ⇒ `None`。**不猜**（见 `AvailableModel::vision` 的文档）。
            vision: m.get("vision").and_then(|x| x.as_bool()),
            channel: m
                .get("channel")
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string(),
            group: m
                .get("group")
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string(),
            is_default: m
                .get("is_default")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
        });
    }

    if out.is_empty() && !data.is_empty() {
        // ⚠️ 有 `models` 但一条都没解析出来 ⇒ 契约不匹配，必须吭声。
        return Err(format!(
            "available-models 回了 {} 条，但**没有一条有 `model`** —— 契约不匹配（#612）",
            data.len()
        ));
    }

    Ok(AvailableModels {
        models: out,
        // `null` / 缺失 ⇒ None。空串一律当「没给」（见 `default_model()`）。
        default_model: v
            .get("default_model")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        empty: v.get("empty").and_then(|x| x.as_bool()).unwrap_or(false),
        revision: v
            .get("revision")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐⭐ **`ProviderSource` 的 `{:?}` 里不能出现 key 原文**（#630）。
    ///
    /// 这个结构里躺着**解好码的真 key** —— 以前它是 `derive(Debug)`，
    /// 一句 `eprintln!("{sources:?}")` 就能把 key 写进日志。
    ///
    /// ⚠️ 不要因为「现在没人打它」就省掉这条：遮蔽是**结构属性**，
    /// 它得在有人打之前就生效。
    #[test]
    fn provider_source_的_debug_要遮_key() {
        let key = ["plain", "test", "key", "1234"].concat();
        let s = ProviderSource {
            id: "magpie".into(),
            base_url: "http://127.0.0.1:3425".into(),
            api_key: key.clone(),
            // 自动拉 /models（老行为）
            ..Default::default()
        };
        let out = format!("{s:?}");

        assert!(!out.contains(key.as_str()), "明文 key 进了 Debug：{out}");
        assert!(!out.contains("test"), "key 中段进了 Debug：{out}");
        assert!(out.contains('…'), "没看到遮蔽标记：{out}");
        // 其它字段必须还在 —— 否则「遮蔽」可能是把整个结构打空了
        assert!(out.contains("magpie"), "id 也不见了：{out}");
        assert!(out.contains("127.0.0.1"), "base_url 也不见了：{out}");
    }

    #[test]
    fn 解析标准_openai_格式() {
        let body = r#"{
          "object": "list",
          "data": [
            {"id": "gpt-4o", "object": "model", "created": 1, "owned_by": "openai"},
            {"id": "gpt-4o-mini", "object": "model", "created": 2, "owned_by": "openai"}
          ]
        }"#;
        let ms = parse_models("openai", body).unwrap();
        assert_eq!(ms.len(), 2);
        assert_eq!(ms[0].model_id, "gpt-4o");
        assert_eq!(ms[0].provider_id, "openai");
        // 标准格式没有 display_name ⇒ 界面退化成显示 id
        assert_eq!(ms[0].display_name, None);
        assert_eq!(ms[0].label(), "gpt-4o");
    }

    #[test]
    fn 带扩展字段也照样解析_但不读它们() {
        // ⚠️ 本机 magpie 就是这样：标准字段 + 一堆厂商扩展。
        //    判据是「有扩展不炸，但不依赖」—— 换个没有扩展的网关也得能解析。
        let body = r#"{"data":[
          {"id":"deepseek-flash","context_length":1048576,
           "reasoning_levels":["low","high"],"magpie_label":"x",
           "display_name":"DeepSeek-V4.1-Flash"}
        ]}"#;
        let ms = parse_models("magpie", body).unwrap();
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].model_id, "deepseek-flash");
        // 扩展字段被忽略；只有 display_name 被用上（界面名字更好看）
        assert_eq!(ms[0].display_name.as_deref(), Some("DeepSeek-V4.1-Flash"));
        assert_eq!(ms[0].label(), "DeepSeek-V4.1-Flash");
    }

    #[test]
    fn 没有_id_的条目跳过_不是塞个空的() {
        // ⚠️ 一条「点下去会 400」的空 id 比少一个模型危险得多。
        let body = r#"{"data":[
          {"object":"model"},
          {"id":""},
          {"id":"good-one"}
        ]}"#;
        let ms = parse_models("p", body).unwrap();
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].model_id, "good-one");
    }

    #[test]
    fn 有_data_但一条都解析不出来_要报错而不是给空列表() {
        // 现象是「这个 provider 一个模型都没有」—— 必须吭声。
        let body = r#"{"data":[{"name":"gpt-4o"},{"name":"x"}]}"#;
        let err = parse_models("p", body).unwrap_err();
        assert!(err.contains("没有一条有 `id`"), "实际：{err}");
    }

    #[test]
    fn 不是_openai_格式要报错() {
        let err = parse_models("p", r#"{"models":["a","b"]}"#).unwrap_err();
        assert!(err.contains("没有 `data` 数组"), "实际：{err}");
        // 而「data 是空数组」是**合法的**（那个 provider 真的一个模型都没有）
        assert_eq!(parse_models("p", r#"{"data":[]}"#).unwrap().len(), 0);
    }

    #[test]
    fn 两个_provider_重名时能区分() {
        // ⚠️⚠️ 这条是整个模块的核心判据。
        let cat = ModelCatalog {
            models: vec![
                ModelEntry {
                    provider_id: "a".into(),
                    model_id: "gpt-4o".into(),
                    display_name: None,
                },
                ModelEntry {
                    provider_id: "b".into(),
                    model_id: "gpt-4o".into(),
                    display_name: None,
                },
            ],
            fetched_at: None,
        };

        // 只按 model_id 找会撞，所以 `find` 要两个参数
        assert_eq!(cat.find("a", "gpt-4o").unwrap().provider_id, "a");
        assert_eq!(cat.find("b", "gpt-4o").unwrap().provider_id, "b");
        assert_eq!(cat.find("c", "gpt-4o"), None);

        // 日志里靠 qualifier 分开
        assert_eq!(cat.models[0].qualifier(), "a/gpt-4o");
    }

    #[test]
    fn 分组顺序稳定_不随刷新跳() {
        let mut cat = ModelCatalog::default();
        for (p, m) in [("zeta", "z1"), ("alpha", "a1"), ("zeta", "z2")] {
            cat.models.push(ModelEntry {
                provider_id: p.into(),
                model_id: m.into(),
                display_name: None,
            });
        }
        let g = cat.by_provider();
        let keys: Vec<&str> = g.keys().copied().collect();
        // BTreeMap ⇒ 字典序，稳定
        assert_eq!(keys, vec!["alpha", "zeta"]);
        assert_eq!(g["zeta"].len(), 2);
    }

    #[test]
    fn 缓存_过期不删只标_stale() {
        // ⚠️ 离线时缓存是唯一数据源 —— 过期就删等于「没网 = 什么都不能选」。
        let cat = ModelCatalog {
            models: vec![ModelEntry {
                provider_id: "p".into(),
                model_id: "m".into(),
                display_name: None,
            }],
            fetched_at: Some(1000),
        };
        assert!(cat.is_fresh(1000 + 60)); // 一分钟前
        assert!(cat.is_fresh(1000 + TTL_SECS - 1)); // 差一秒到期
        assert!(!cat.is_fresh(1000 + TTL_SECS)); // 到期
        assert!(!cat.is_fresh(1000 + TTL_SECS * 30)); // 一个月前
                                                      // 但**数据还在**
        assert_eq!(cat.models.len(), 1);
    }

    #[test]
    fn 从没拉过_和_拉过但旧了_要分得开() {
        let never = ModelCatalog::default();
        assert_eq!(never.fetched_at, None);
        assert!(!never.is_fresh(now_secs()));

        let old = ModelCatalog {
            fetched_at: Some(1000),
            ..Default::default()
        };
        assert!(!old.is_fresh(now_secs()));
        // ⚠️ 两者都「不新鲜」，但 `fetched_at` 一个是 None 一个是 Some ——
        //    界面该显示「还没拉过」vs「上次是 X 时候」。
        assert_ne!(never.fetched_at, old.fetched_at);
    }

    #[test]
    fn 缓存读写_一字不差() {
        let d = tempfile::tempdir().unwrap();
        let cat = ModelCatalog {
            models: vec![
                ModelEntry {
                    provider_id: "a".into(),
                    model_id: "m1".into(),
                    display_name: Some("M One".into()),
                },
                ModelEntry {
                    provider_id: "b".into(),
                    model_id: "m2".into(),
                    display_name: None,
                },
            ],
            fetched_at: Some(12345),
        };
        save_cache(d.path(), &cat).unwrap();
        assert_eq!(load_cache(d.path()).unwrap().unwrap(), cat);
    }

    #[test]
    fn 没有缓存文件时是_none_不是空清单() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(load_cache(d.path()).unwrap(), None);
    }

    #[test]
    fn 坏缓存返回_err_而不是让启动失败() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(path(d.path()), "{ 这不是 json").unwrap();
        assert!(load_cache(d.path()).is_err());
        // ⚠️ 调用方该把 Err 当成「没有」，去拉一次 —— 缓存是加速器不是事实源。
    }

    #[test]
    fn 原子写不留临时文件() {
        let d = tempfile::tempdir().unwrap();
        save_cache(d.path(), &ModelCatalog::default()).unwrap();
        let names: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(!names.iter().any(|n| n.contains("tmp")), "残留：{names:?}");
    }
}

#[cfg(test)]
mod fetch_tests {
    //! ⭐ **`fetch_from` 真的能打通吗** —— 上面那些只验纯函数解析。
    //!
    //! 这里起一个真的 HTTP 服务器，验三件纯函数验不到的事：
    //! ① URL 拼对（`/v1/v1/models` 会 404，而报错看不出是路径问题）
    //! ② `Authorization` 头真的发出去了
    //! ③ 状态码被原样带出来（401 和 404 的修法完全不同）

    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    struct Seen {
        request_line: String,
        headers: String,
    }

    /// 起一个只回一次响应的假服务器，返回 (端口, 收到的东西)。
    fn fake_models_server(
        status: &'static str,
        body: &'static str,
    ) -> (u16, Arc<Mutex<Vec<Seen>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑端口");
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = Arc::clone(&seen);

        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { break };
                let mut buf = [0u8; 8192];
                let n = s.read(&mut buf).unwrap_or(0);
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut lines = text.lines();
                let request_line = lines.next().unwrap_or("").to_string();
                let headers: String = lines
                    .take_while(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                seen2.lock().unwrap().push(Seen {
                    request_line,
                    headers,
                });

                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        (port, seen)
    }

    #[test]
    fn url_拼对_而且带上了_bearer() {
        let (port, seen) = fake_models_server(
            "200 OK",
            r#"{"object":"list","data":[{"id":"m1","object":"model"}]}"#,
        );

        // ⚠️ 故意带 `/v1` —— 模拟用户/配置里常见的写法
        let ms = fetch_from(
            "p",
            &format!("http://127.0.0.1:{port}/v1"),
            "sk-test",
            std::time::Duration::from_secs(5),
        )
        .expect("该拉到");

        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].model_id, "m1");

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        // ⭐ 只有一个 /v1
        assert_eq!(
            seen[0].request_line, "GET /v1/models HTTP/1.1",
            "路径不对（多 /v1 或少 /v1 都会 404）"
        );
        // ⭐ key 真的发出去了
        assert!(
            seen[0]
                .headers
                .to_ascii_lowercase()
                .contains("authorization: bearer sk-test"),
            "没带 Authorization：\n{}",
            seen[0].headers
        );
    }

    /// ⭐ #902 的**主判据**：`base_url` 里没有 v1 段时，**不能自己补 `/v1`**。
    ///
    /// 火山方舟 Agent Plan 的 OpenAI 兼容根是
    /// `https://ark.cn-beijing.volces.com/api/plan/v3` —— 路径里没有 v1 段。
    ///
    /// 以前这里会拼成 `.../api/plan/v3/v1/models`（必 404），而用户填带 `/v1`
    /// 的又被当时那个 `strip_v1`（**#946 已删**）削掉再补回去
    /// —— **两条路通到同一个 404**，用户改配置绕不过去，只能改代码。
    #[test]
    fn 地址里没有_v1_段时不能自己补_v1() {
        let (port, seen) = fake_models_server(
            "200 OK",
            r#"{"object":"list","data":[{"id":"ark-code-latest","object":"model"}]}"#,
        );

        let ms = fetch_from(
            "ark",
            &format!("http://127.0.0.1:{port}/api/plan/v3"),
            "sk-test",
            std::time::Duration::from_secs(5),
        )
        .expect("该拉到");

        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].model_id, "ark-code-latest");

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].request_line, "GET /api/plan/v3/models HTTP/1.1",
            "自己补了 /v1 —— 火山方舟那类上游会 404"
        );
    }

    /// 裸根（`https://api.deepseek.com` 这种，**旧文案教的写法**）⇒ 打 `/models`。
    ///
    /// ⚠️ 这跟上面那条是**同一个行为**的两个面：不削不补。
    /// 分开写是因为「旧配置会不会回归」是这单最容易出事的地方 ——
    /// 存量用户填的就是裸根。
    #[test]
    fn 地址是裸根时打_models_不加_v1() {
        let (port, seen) = fake_models_server(
            "200 OK",
            r#"{"object":"list","data":[{"id":"deepseek-chat","object":"model"}]}"#,
        );

        fetch_from(
            "ds",
            &format!("http://127.0.0.1:{port}"),
            "sk-test",
            std::time::Duration::from_secs(5),
        )
        .expect("该拉到");

        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].request_line, "GET /models HTTP/1.1");
    }

    /// 尾部斜杠要削（`https://x//models` 有些网关不认）。
    #[test]
    fn 尾部斜杠被削掉() {
        let (port, seen) = fake_models_server(
            "200 OK",
            r#"{"object":"list","data":[{"id":"m","object":"model"}]}"#,
        );

        fetch_from(
            "p",
            &format!("http://127.0.0.1:{port}/api/plan/v3///"),
            "k",
            std::time::Duration::from_secs(5),
        )
        .expect("该拉到");

        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].request_line, "GET /api/plan/v3/models HTTP/1.1");
    }

    /// ⭐ #902：**手工模型清单 ⇒ 一次 HTTP 都不发**。
    ///
    /// 用一个「绑完立刻释放」的死端口。只要它真发请求就必然连接被拒
    /// （`failures` 非空）—— 这条测试要证明的正是「根本没发」。
    ///
    /// 火山方舟 Agent Plan 的数据面没有 `/models`，这类上游只能这么配。
    #[test]
    fn 手工清单的_provider_不发任何请求() {
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").expect("绑端口");
            l.local_addr().unwrap().port()
        };

        let out = fetch_all(
            &[ProviderSource {
                id: "ark".into(),
                base_url: format!("http://127.0.0.1:{port}/api/plan/v3"),
                api_key: "k".into(),
                manual_models: vec!["ark-code-latest".into(), "  doubao-seed-2.1-pro  ".into()],
            }],
            std::time::Duration::from_millis(300),
        );

        assert!(
            out.failures.is_empty(),
            "不该有失败 —— 手工清单不该发请求：{:?}",
            out.failures
        );
        assert_eq!(out.models.len(), 2);
        assert_eq!(out.models[0].model_id, "ark-code-latest");
        assert_eq!(out.models[1].model_id, "doubao-seed-2.1-pro", "该 trim");
        assert_eq!(out.models[0].provider_id, "ark");
        assert_eq!(out.models[0].display_name, None, "不该编显示名");
    }

    /// 手工清单为空 = 没写 = 走自动拉（不引入第四种状态）。
    #[test]
    fn 空的手工清单等同于自动拉() {
        let (port, seen) = fake_models_server(
            "200 OK",
            r#"{"object":"list","data":[{"id":"pulled","object":"model"}]}"#,
        );

        let out = fetch_all(
            &[ProviderSource {
                id: "srv".into(),
                base_url: format!("http://127.0.0.1:{port}"),
                api_key: "k".into(),
                manual_models: Vec::new(),
            }],
            std::time::Duration::from_secs(5),
        );

        assert_eq!(out.models.len(), 1);
        assert_eq!(out.models[0].model_id, "pulled");
        assert_eq!(seen.lock().unwrap().len(), 1, "该真的发了请求");
    }

    /// ⚠️ 这条**改过断言**（#902）。
    ///
    /// 以前它守的是「用户不写 `/v1`，代码帮你补」；现在守的是
    /// 「用户不写 `/v1`，就打 `/models`」—— **不削不补**。
    ///
    /// 语义变了的理由见 [`fetch_from`] 的注释：补 `/v1` 是个猜测，
    /// 而火山方舟 Agent Plan 那种上游的路径里根本没有 v1 段，补上去必 404。
    #[test]
    fn 不带_v1_的_base_url_就打_models() {
        let (port, seen) = fake_models_server("200 OK", r#"{"object":"list","data":[]}"#);
        fetch_from(
            "p",
            &format!("http://127.0.0.1:{port}"),
            "",
            std::time::Duration::from_secs(5),
        )
        .expect("该拉到");
        assert_eq!(seen.lock().unwrap()[0].request_line, "GET /models HTTP/1.1");
    }

    #[test]
    fn 状态码_401_和_404_要能分开_不然没法查() {
        // ⚠️ 这两种的修法完全不同：401 = key 不对，404 = 这个网关没有 /v1/models。
        //    糊成一句话用户只能瞎试。
        let (p401, _) = fake_models_server("401 Unauthorized", "{}");
        let e = fetch_from(
            "p",
            &format!("http://127.0.0.1:{p401}"),
            "bad",
            std::time::Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(e.contains("401"), "要带状态码：{e}");

        let (p404, _) = fake_models_server("404 Not Found", "{}");
        let e = fetch_from(
            "p",
            &format!("http://127.0.0.1:{p404}"),
            "k",
            std::time::Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(e.contains("404"), "要带状态码：{e}");
    }

    #[test]
    fn 没配_base_url_时明确报错() {
        let e = fetch_from("p", "", "k", std::time::Duration::from_secs(1)).unwrap_err();
        assert!(e.contains("没有 base_url"), "实际：{e}");
    }

    /// ⭐ #946：`fetch_available` 的 `base_url` **原样用，不削 `/v1`**。
    ///
    /// 这条是**负向**判据 —— 钉住「不再有 `strip_v1`」这个契约：
    /// 以前先把尾部 `/v1` 削掉再拼，于是 `DGC_BASE_URL` 写不写 `/v1`
    /// 结果都一样（那是「猜」）；现在写什么就拼什么。
    #[test]
    fn available_的_base_url_一个字不改() {
        let (port, seen) = fake_models_server("200 OK", r#"{"models":[{"model":"m1"}]}"#);

        // ① 约定形态：根 + `/v1/llm/available-models`
        let got = fetch_available(
            &format!("http://127.0.0.1:{port}"),
            "jwt-test",
            std::time::Duration::from_secs(5),
        )
        .expect("该拉到");
        assert_eq!(got.models.len(), 1);

        // ② 带 `/v1` 的会被**原样**拼成 `/v1/v1/…` —— 故意不「修」它。
        let _ = fetch_available(
            &format!("http://127.0.0.1:{port}/v1"),
            "jwt-test",
            std::time::Duration::from_secs(5),
        );

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2, "两次请求都该发出去");
        assert_eq!(
            seen[0].request_line, "GET /v1/llm/available-models HTTP/1.1",
            "路径不对"
        );
        assert_eq!(
            seen[1].request_line, "GET /v1/v1/llm/available-models HTTP/1.1",
            "带 /v1 的 base 被削了 ⇒ `strip_v1` 又回来了（#946 明令删掉的东西）"
        );
    }

    /// 尾部斜杠还是要削 —— 否则会拼出 `//v1/llm/…`。
    #[test]
    fn available_尾部斜杠要削() {
        let (port, seen) = fake_models_server("200 OK", r#"{"models":[{"model":"m1"}]}"#);
        let _ = fetch_available(
            &format!("http://127.0.0.1:{port}///"),
            "jwt-test",
            std::time::Duration::from_secs(5),
        );
        let seen = seen.lock().unwrap();
        assert_eq!(
            seen[0].request_line, "GET /v1/llm/available-models HTTP/1.1",
            "尾部斜杠没削 ⇒ 拼出了 `///v1/`"
        );
    }
}

// ── 合并多个 provider ────────────────────────────────────────────────

/// 一个可拉取的 provider（**凭据已经解析好**）。
///
/// ⚠️ 为什么这里不直接接 `providers::ProviderEntry`：
/// 那个的 key 是个**引用**（`api_key_secret`），解析要碰 `secrets/` 和 dgc 登录态。
/// 把解析塞进来会让这个模块知道两件它不该知道的事。
///
/// ⇒ 调用方负责「provider → 凭据」，这里只负责「拉 + 合并」
/// （#630 之后统一走 [`crate::providers::ProviderEntry::resolve_api_key`]）。
///
/// ⚠️ **`Debug` 手写遮蔽 key**（#630）—— 以前这个是 `derive`，而它里面就躺着
/// 一把解好码的真 key。注释里写着「只在这个进程里出现」，但 `{:?}` 会把它写到日志。
/// 同 [`crate::credentials::LlmCredentials`] 那条判据：让 `{:?}` 本身安全，
/// 不靠「记得别打」。
///
/// 它是拉模型清单时的一个「上游」—— 从 [`crate::providers::ProviderEntry`]
/// 解出来的**执行视图**。
#[derive(Clone, Default)]
pub struct ProviderSource {
    pub id: String,
    pub base_url: String,
    pub api_key: String,
    /// 用户**手工指定的**模型 id（#902）。非空 ⇒ **不请求 `/models`**，直接用它。
    ///
    /// # ⚠️ 为什么必须有这个字段
    ///
    /// 火山方舟 Agent Plan 的**数据面根本不提供 `/models`**：模型列表在
    /// 控制面 `POST ark.cn-beijing.volcengineapi.com/?Action=ListArkAgentPlanModel`，
    /// 而那个接口**只支持 AK/SK 签名鉴权**（见 #902 里的官方文档链接）。
    ///
    /// 官方在 OpenCode / Codex 里接 Agent Plan 的文档也是**手工写死模型列表**，
    /// 一处都没调 `/models`。
    ///
    /// ⇒ 光修 `base_url` 路径（不再补 `/v1`），火山用户仍然拿不到任何模型
    /// —— 菜单里没得选，对话根本发不出去。得让用户能自己写。
    ///
    /// ⚠️ 空 `Vec` 与 `None` 同一个意思（都走自动拉）：`providers.toml` 里
    /// `models` 与「没写」无法区分（`#[serde(default)]`），而空数组的语义
    /// 「我知道它没有模型」对实际使用没有价值 —— 不引入第四种状态。
    pub manual_models: Vec<String>,
}

impl std::fmt::Debug for ProviderSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderSource")
            .field("id", &self.id)
            .field("base_url", &self.base_url)
            .field("api_key", &crate::credentials::mask(&self.api_key))
            .finish()
    }
}

/// 拉取结果 —— **部分失败不算整体失败**。
#[derive(Debug, Default)]
pub struct FetchOutcome {
    pub models: Vec<ModelEntry>,
    /// `(provider_id, 为什么失败)`。
    ///
    /// ⚠️ **必须返回给调用方**，不能只打日志：
    /// 「五个 provider 里有一个挂了」和「全都挂了」是完全不同的状态，
    /// 而界面上它们看起来都像「模型列表少了一些」。
    pub failures: Vec<(String, String)>,
}

impl FetchOutcome {
    /// 全挂了吗（一条都没拉到且至少试过一个）。
    pub fn all_failed(&self) -> bool {
        self.models.is_empty() && !self.failures.is_empty()
    }
}

/// 从多个 provider 各拉一次并合并。
///
/// # ⚠️ 顺序：`sources` 的顺序 = 输出顺序
///
/// 不排序、不去重。跨 provider **重名是合法的**（见模块注释），
/// 排序是展示层的事。
///
/// # ⚠️ 部分失败：记录，不中断
///
/// 一个网关挂了不该让「有网的那些」也用不了 —— 那正是多 provider 的意义。
/// 但失败**必须能上报**（见 [`FetchOutcome::failures`]）。
pub fn fetch_all(sources: &[ProviderSource], timeout: std::time::Duration) -> FetchOutcome {
    let mut out = FetchOutcome::default();
    for s in sources {
        // ⭐ 手工清单优先：用户写了就不猜（#902）。
        //
        // ⚠️ **一次 HTTP 也不发** —— 火山那种数据面没 `/models` 的上游，
        //    发了也只是等超时 / 吃 404，然后把用户的清单白白浪费掉。
        if !s.manual_models.is_empty() {
            out.models.extend(
                s.manual_models
                    .iter()
                    .map(|id| ModelEntry {
                        provider_id: s.id.clone(),
                        // ⚠️ trim + 跳过空白项：文件里手写了 `" a "` 也得能用；
                        //    空白项无法表达任何东西（`validate` 已拦，这里是第二道防线
                        //    —— 配置文件可能被手改、也可能来自旧版本）。
                        model_id: id.trim().to_string(),
                        // ⚠️ 不编显示名 —— 界面显示 `model_id` 就行（同 ModelEntry 的 doc）
                        display_name: None,
                    })
                    .filter(|m| !m.model_id.is_empty()),
            );
            continue;
        }
        match fetch_from(&s.id, &s.base_url, &s.api_key, timeout) {
            Ok(mut ms) => out.models.append(&mut ms),
            Err(e) => out.failures.push((s.id.clone(), e)),
        }
    }
    out
}

/// 「拉一遍 + 落盘」的结果。
///
/// 跟 [`FetchOutcome`] 的区别：那个只说「拉到了什么」，这个说「**存进去了没**」。
/// 界面和事件都只关心后者 —— 拉到了却没落盘，前端读缓存照样看不到。
#[derive(Debug, Default)]
pub struct StoreOutcome {
    /// 落盘的模型数（`stored == false` 时是「本来想写的条数」，不是缓存现状）。
    pub models: usize,
    /// 涉及的 provider 数（按 `provider_id` 去重）。
    pub providers: usize,
    /// `(provider_id, 为什么失败)`。
    pub failures: Vec<(String, String)>,
    /// 缓存**真的写进去了**没有。
    ///
    /// ⚠️ 调用方发 `domain:changed` 只能看这一位 —— 没落盘就发事件，
    /// 前端读到的还是旧缓存（`change-wire.ts` 那条顺序判据）。
    pub stored: bool,
    /// 没落盘的**原因**（`stored == false` 时才有）。
    ///
    /// ⚠️ 不能只打日志就往回走：调用方要能把它说给用户听。
    pub skipped: Option<String>,
}

/// ⭐ 拉一遍并落盘 —— 「刷新模型清单」这件事的**唯一实现**。
///
/// # 为什么非得抽出来
///
/// 有两个地方要做同一件事：进程启动时的后台线程，以及**保存/删除 provider 之后**
/// 的重拉（#890 —— 以前只有前者，于是「配了新供应商不重启就看不到」）。
/// 两份几乎一样的代码一定会漂移，而漂移的表现是「启动拉得好、保存后拉不好」
/// 这种用户报得出来、却没人查得动的现象。
///
/// # ⚠️⚠️ 三条判据（每条都对应过一种真实事故形态）
///
/// 1. **一个 source 都没有 ⇒ 不落盘**。空清单会把用户已有的离线可用模型清掉，
///    「宁可旧，不要空」。注意 [`FetchOutcome::all_failed`] **盖不住这一条**：
///    空 `sources` 时 `models` 和 `failures` 都空，它返回 `false`。
/// 2. **全失败 ⇒ 不落盘**。同上：全都拉不到不是「大家都没模型」。
/// 3. **部分失败 ⇒ 照样落盘**。成功的那几个是真的，失败清单交给调用方吭声。
///
/// 落盘**成功之后**才该发 `domain:changed` —— 顺序反了前端会读到旧缓存。
pub fn fetch_and_store(
    data_root: &Path,
    sources: &[ProviderSource],
    timeout: std::time::Duration,
) -> StoreOutcome {
    // 判据 1：没有 source 根本不叫「刷新」，什么都不该动。
    if sources.is_empty() {
        return StoreOutcome {
            skipped: Some("一个可用的 provider 都没有（没配 BYOK、也没登录 dgc）".to_string()),
            ..StoreOutcome::default()
        };
    }

    let out = fetch_all(sources, timeout);

    // 判据 2：全失败 ⇒ 保留旧缓存。
    if out.all_failed() {
        return StoreOutcome {
            failures: out.failures,
            skipped: Some("所有 provider 都没拉到 ⇒ 保留旧缓存不动".to_string()),
            ..StoreOutcome::default()
        };
    }

    // 判据 3：拉到几条就存几条。
    let cat = ModelCatalog {
        models: out.models,
        fetched_at: Some(now_secs()),
    };
    let models = cat.models.len();
    let providers = cat.by_provider().len();

    match save_cache(data_root, &cat) {
        Ok(()) => StoreOutcome {
            models,
            providers,
            failures: out.failures,
            stored: true,
            skipped: None,
        },
        Err(e) => StoreOutcome {
            models,
            providers,
            failures: out.failures,
            stored: false,
            skipped: Some(format!("缓存写不进去：{e}")),
        },
    }
}

/// 从缓存里**只剔掉某一个 provider** 的模型。
///
/// # 为什么不是「按当前配置过滤」（那版试过，错了）
///
/// 过滤的判据会是「缓存里的 provider 必须在 `providers.toml` 里」。
/// 但缓存里本来就有**不由用户配置管**的条目（dgc 走登录态；
/// `default_list()` 也只有 dgc 一条）—— 一刀切会把它们误杀，
/// 现象是「菜单里一大半模型凭空消失，而用户什么都没改」。
///
/// 删除动作是**精确的**：用户删的是哪个 id，就剔哪个。
/// 不需要知道「哪些 provider 应该合法存在」。
///
/// # 返回
///
/// 剔掉了几条。缓存不存在 ⇒ `Ok(0)`（没东西可剔，**不是错**）。
///
/// # ⚠️ 保留 `fetched_at`
///
/// 剔掉一条不等于「刚拉过」。把它刷成 now 会让 `stale` 变成 false，
/// 界面会误报「清单是新的」。
pub fn remove_provider(data_root: &Path, provider_id: &str) -> Result<usize, String> {
    let Some(cat) = load_cache(data_root)? else {
        return Ok(0);
    };
    let before = cat.models.len();
    let models: Vec<ModelEntry> = cat
        .models
        .into_iter()
        .filter(|m| m.provider_id != provider_id)
        .collect();
    let removed = before - models.len();
    if removed == 0 {
        return Ok(0);
    }
    save_cache(
        data_root,
        &ModelCatalog {
            models,
            fetched_at: cat.fetched_at,
        },
    )?;
    Ok(removed)
}

#[cfg(test)]
mod merge_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// 起一个只回一次响应的假服务器。
    fn serve(status: &'static str, body: &'static str) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").expect("绑端口");
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in l.incoming() {
                let Ok(mut s) = stream else { break };
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        port
    }

    #[test]
    fn 两个_provider_都成功_合并成一份清单() {
        let a = serve("200 OK", r#"{"data":[{"id":"a1"},{"id":"a2"}]}"#);
        let b = serve("200 OK", r#"{"data":[{"id":"b1"}]}"#);

        let out = fetch_all(
            &[
                ProviderSource {
                    id: "alpha".into(),
                    base_url: format!("http://127.0.0.1:{a}"),
                    api_key: "k1".into(),
                    // 自动拉 /models（老行为）
                    ..Default::default()
                },
                ProviderSource {
                    id: "beta".into(),
                    base_url: format!("http://127.0.0.1:{b}"),
                    api_key: "k2".into(),
                    // 自动拉 /models（老行为）
                    ..Default::default()
                },
            ],
            std::time::Duration::from_secs(5),
        );

        assert!(out.failures.is_empty(), "不该有失败：{:?}", out.failures);
        assert_eq!(out.models.len(), 3);
        // ⚠️ 顺序 = sources 的顺序（alpha 的两条在前）
        assert_eq!(out.models[0].provider_id, "alpha");
        assert_eq!(out.models[1].provider_id, "alpha");
        assert_eq!(out.models[2].provider_id, "beta");
    }

    #[test]
    fn 一个挂了_另一个照常_而且失败被记下来() {
        // ⚠️⚠️ 这条是多 provider 的核心价值：一个网关挂了不该带着全挂。
        //
        // ⚠️⚠️ **`dead` 必须排在 `alive` 前面。**
        //
        //    第一版写反了（活的在前），于是「挂了就 return」那种破坏**测不出来** ——
        //    因为中断发生时，活的那个结果已经在 `out.models` 里了。
        //    这是**假验证**：测试绿了，但它守的那件事根本没被验到。
        //
        //    ⇒ 顺序是这条测试的一部分，不是随便排的。
        let ok = serve("200 OK", r#"{"data":[{"id":"good"}]}"#);

        let out = fetch_all(
            &[
                ProviderSource {
                    id: "dead".into(),
                    // 没人听的端口
                    base_url: "http://127.0.0.1:1".into(),
                    api_key: "k".into(),
                    // 自动拉 /models（老行为）
                    ..Default::default()
                },
                ProviderSource {
                    id: "alive".into(),
                    base_url: format!("http://127.0.0.1:{ok}"),
                    api_key: "k".into(),
                    // 自动拉 /models（老行为）
                    ..Default::default()
                },
            ],
            std::time::Duration::from_secs(3),
        );

        assert_eq!(
            out.models.len(),
            1,
            "活着那个的模型必须还在（前面那个挂了不该中断）"
        );
        assert_eq!(out.models[0].model_id, "good");
        // ⚠️ 失败必须能上报 —— 不然「五个里挂了一个」和「全都好好的但模型少」
        //    在界面上长得一样。
        assert_eq!(out.failures.len(), 1);
        assert_eq!(out.failures[0].0, "dead");
        assert!(!out.all_failed());
    }

    #[test]
    fn 全挂时_all_failed_为真() {
        let out = fetch_all(
            &[ProviderSource {
                id: "dead".into(),
                base_url: "http://127.0.0.1:1".into(),
                api_key: "k".into(),
                // 自动拉 /models（老行为）
                ..Default::default()
            }],
            std::time::Duration::from_secs(3),
        );
        assert!(out.models.is_empty());
        assert!(out.all_failed());
    }

    #[test]
    fn 一个_provider_都没有时_不是_all_failed() {
        // ⚠️ 「一个都没配」和「配了但全挂」不一样 —— 前者没试过，后者试过失败了。
        let out = fetch_all(&[], std::time::Duration::from_secs(1));
        assert!(out.models.is_empty());
        assert!(!out.all_failed(), "没试过不该叫 all_failed");
    }

    #[test]
    fn 重名模型两个都留着_靠_provider_区分() {
        // ⚠️ 跨 provider 重名是**合法**的，合并时**不能**去重。
        let a = serve("200 OK", r#"{"data":[{"id":"gpt-4o"}]}"#);
        let b = serve("200 OK", r#"{"data":[{"id":"gpt-4o"}]}"#);
        let out = fetch_all(
            &[
                ProviderSource {
                    id: "a".into(),
                    base_url: format!("http://127.0.0.1:{a}"),
                    api_key: String::new(),
                    // 自动拉 /models（老行为）
                    ..Default::default()
                },
                ProviderSource {
                    id: "b".into(),
                    base_url: format!("http://127.0.0.1:{b}"),
                    api_key: String::new(),
                    // 自动拉 /models（老行为）
                    ..Default::default()
                },
            ],
            std::time::Duration::from_secs(5),
        );
        assert_eq!(out.models.len(), 2, "重名的两条都要留着");
        let labels: Vec<String> = out.models.iter().map(|m| m.qualifier()).collect();
        assert_eq!(labels, vec!["a/gpt-4o", "b/gpt-4o"]);
    }

    // ── available-models（#612）─────────────────────────────────

    /// ⭐ ten 2026-11-17 在 #612 里贴的**真实响应**（不是我自己编的样例）。
    ///
    /// ⚠️ 用真实响应而不是造一个「我觉得应该长这样」的 ——
    ///    后者只能证明「我写的解析器认我自己的格式」。
    const REAL_BODY: &str = r#"
    {
      "models": [
        {
          "model": "deepseek-flash",
          "display": "DeepSeek V4.1 Flash",
          "context": 1048576,
          "vision": true,
          "channel": "deepseek-official",
          "group": "default",
          "is_default": true
        }
      ],
      "default_model": "deepseek-flash",
      "empty": false,
      "revision": "1-1794861367"
    }"#;

    #[test]
    fn 解析真实_available_models_响应() {
        let a = parse_available(REAL_BODY).unwrap();

        assert_eq!(a.models.len(), 1);
        let m = &a.models[0];
        assert_eq!(m.model, "deepseek-flash");
        assert_eq!(m.display.as_deref(), Some("DeepSeek V4.1 Flash"));
        assert_eq!(m.context_window, 1048576);
        assert_eq!(m.vision, Some(true));
        assert_eq!(m.channel, "deepseek-official");
        assert_eq!(m.group, "default");
        assert!(m.is_default);

        // ⭐ 这是这一刀的目的：默认模型从**这里**来，不再写死在代码里。
        assert_eq!(a.default_model(), Some("deepseek-flash"));
        assert!(!a.empty);
        assert_eq!(a.revision, "1-1794861367");

        // 显示名是 `label()` 不是 `model`
        assert_eq!(m.label(), "DeepSeek V4.1 Flash");
    }

    /// ⚠️ **缺字段不能猜** —— 尤其是 `vision`。
    ///
    /// 猜 `false` ⇒ UI 把能看图的模型置灰；猜 `true` ⇒ 用户传图撞
    /// `[Unsupported Image]`（#612 实测过）。两种都是我们替用户做了错的判断。
    #[test]
    fn 缺_vision_字段时是_unknown_不是_false() {
        let body = r#"{"models":[{"model":"x"}],"default_model":"x"}"#;
        let a = parse_available(body).unwrap();
        assert_eq!(a.models[0].vision, None, "缺字段就是未知，不能当成 false");
        // 其他可选字段的降级也要钉住
        assert_eq!(a.models[0].context_window, 0, "缺 context ⇒ 0 = 未知");
        assert_eq!(a.models[0].display, None);
        assert_eq!(a.models[0].label(), "x", "没显示名就显示 id，不编一个");
    }

    /// `empty: true` 是**正常状态**（还没配货），不是错误。
    ///
    /// ⚠️ 这条如果当成错误，用户会以为是网络故障。
    #[test]
    fn empty_是正常状态不是错误() {
        let body = r#"{"models":[],"default_model":"","empty":true,"revision":"0-0"}"#;
        let a = parse_available(body).expect("empty 不能是 Err");
        assert!(a.empty);
        assert!(a.models.is_empty());
        // ⚠️ 空串要当「没给」（`None`），而不是 `Some("")` ——
        //    否则调用方会拿一个空 model 去发请求。
        assert_eq!(a.default_model(), None);
    }

    /// ⚠️ 「服务端没给 default_model」必须能被识别出来。
    ///
    /// #612 保证过「永不为空（除非 empty）」。真出现 None 而 models 非空，
    /// 那是**契约被违反** —— 调用方要吭声，**不能自己遍历挑第一个兜底**。
    /// （那就又变回写死了，只是写死的位置从代码挑到了运行时。）
    #[test]
    fn 有清单但没给默认模型时_不自己挑一个() {
        let body = r#"{"models":[{"model":"a"},{"model":"b"}],"empty":false}"#;
        let a = parse_available(body).unwrap();
        assert_eq!(a.models.len(), 2, "清单照收");
        assert_eq!(
            a.default_model(),
            None,
            "服务端没给就是没给 —— 不能拿 models[0] 充当默认"
        );
    }

    /// `is_default` 排最后也不会被顺序盖掉（ten 的第 ② 条保证）。
    ///
    /// ⚠️ 这个测试守的是：**别用「遍历找 is_default」替代顶层字段**。
    /// 如果哪天有人改成遍历，且按顺序取第一个，这条就红了。
    #[test]
    fn 默认标记在最后一条也算数() {
        let body = r#"{
          "models":[{"model":"a"},{"model":"b"},{"model":"z","is_default":true}],
          "default_model":"z",
          "empty":false
        }"#;
        let a = parse_available(body).unwrap();
        assert_eq!(a.default_model(), Some("z"));
        assert!(a.models[2].is_default);
        assert!(!a.models[0].is_default);
    }

    /// 契约被破坏时要吭声，不是默默少几个模型。
    #[test]
    fn 契约不对时报错_不静默() {
        // ① 根本没有 `models` 数组
        let e = parse_available(r#"{"data":[]}"#).unwrap_err();
        assert!(e.contains("models"), "要说清缺什么：{e}");

        // ② 有 models 但一条 `model` 都没有
        let e = parse_available(r#"{"models":[{"id":"x"},{"id":"y"}]}"#).unwrap_err();
        assert!(e.contains("2"), "要报出条数，否则看不出严重程度：{e}");

        // ③ 不是 JSON
        assert!(parse_available("not json").is_err());
    }

    // ── fetch_and_store（#890）────────────────────────────────────────
    //
    // 这组守的是「配了新 provider 之后能不能自己刷新」这条链的三条判据。
    // 它们刻意不碰 `AppHandle` / Tauri —— 事件那层是薄壳，真正的判据在这里。
    // 「落盘了没」是 `stored` 一位说了算，不能拿「拉到几条」代替。

    fn src(port: u16, id: &str) -> ProviderSource {
        ProviderSource {
            id: id.to_string(),
            base_url: format!("http://127.0.0.1:{port}"),
            api_key: "k".to_string(),
            // 自动拉 /models（老行为）
            ..Default::default()
        }
    }

    /// 一个确定打不通的端口：绑完立刻释放，端口上没人监听。
    fn dead_port() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").expect("绑端口");
        l.local_addr().unwrap().port()
    }

    #[test]
    fn store_拉到了就落盘并且写_fetched_at() {
        let d = tempfile::tempdir().unwrap();
        let p = serve("200 OK", r#"{"data":[{"id":"a1"},{"id":"a2"}]}"#);

        let out = fetch_and_store(
            d.path(),
            &[src(p, "alpha")],
            std::time::Duration::from_secs(5),
        );

        assert!(out.stored, "拉到东西就该落盘");
        assert_eq!(out.models, 2);
        assert_eq!(out.providers, 1);
        assert!(
            out.skipped.is_none(),
            "顺利时不该有 skipped：{:?}",
            out.skipped
        );

        // 真的进盘了 —— 只信返回值就是「测代理指标」。
        let cat = load_cache(d.path()).unwrap().expect("缓存文件该存在");
        assert_eq!(cat.models.len(), 2);
        assert_eq!(cat.models[0].provider_id, "alpha");
        assert!(cat.fetched_at.is_some(), "落盘必须写 fetched_at");
    }

    /// ⚠️ 这条是最容易被漏掉的：空 `sources` 时 `all_failed()` 返回 **false**
    /// （`models` 和 `failures` 都空），照着它走就会写一份**空清单**把
    /// 用户已有的离线可用模型全清掉。
    #[test]
    fn store_一个_source都没有时不许清掉旧缓存() {
        let d = tempfile::tempdir().unwrap();
        let old = ModelCatalog {
            models: vec![ModelEntry {
                provider_id: "magpie".into(),
                model_id: "m1".into(),
                display_name: None,
            }],
            fetched_at: Some(1),
        };
        save_cache(d.path(), &old).unwrap();

        let out = fetch_and_store(d.path(), &[], std::time::Duration::from_secs(1));

        assert!(!out.stored, "没有 source 不该写任何东西");
        assert!(out.skipped.is_some(), "必须说清为什么没写");
        let cat = load_cache(d.path()).unwrap().expect("旧缓存该还在");
        assert_eq!(cat.models.len(), 1, "旧缓存必须原样保留");
        assert_eq!(cat.fetched_at, Some(1), "连 fetched_at 都不该被刷新");
    }

    #[test]
    fn store_全失败时保留旧缓存() {
        let d = tempfile::tempdir().unwrap();
        let old = ModelCatalog {
            models: vec![ModelEntry {
                provider_id: "magpie".into(),
                model_id: "m1".into(),
                display_name: None,
            }],
            fetched_at: Some(1),
        };
        save_cache(d.path(), &old).unwrap();

        // 两个都打不通
        let out = fetch_and_store(
            d.path(),
            &[src(dead_port(), "a"), src(dead_port(), "b")],
            std::time::Duration::from_millis(300),
        );

        assert!(!out.stored, "全失败不能落盘");
        assert_eq!(
            out.failures.len(),
            2,
            "失败清单要交回去：{:?}",
            out.failures
        );
        let cat = load_cache(d.path()).unwrap().expect("旧缓存该还在");
        assert_eq!(cat.models.len(), 1, "旧缓存必须原样保留");
    }

    /// 部分失败 ⇒ **照样落盘**：成功那几个是真的，不能因为有一个挂了就全不要。
    #[test]
    fn store_部分失败照样落盘并交回失败清单() {
        let d = tempfile::tempdir().unwrap();
        let ok = serve("200 OK", r#"{"data":[{"id":"a1"}]}"#);

        let out = fetch_and_store(
            d.path(),
            &[src(ok, "alpha"), src(dead_port(), "broken")],
            std::time::Duration::from_millis(300),
        );

        assert!(out.stored, "有一个成功就该落盘");
        assert_eq!(out.models, 1);
        assert_eq!(out.failures.len(), 1);
        assert_eq!(out.failures[0].0, "broken");

        let cat = load_cache(d.path()).unwrap().expect("缓存该存在");
        assert_eq!(cat.models.len(), 1);
    }

    /// ⚠️ **剔一条不等于「刚拉过」**：`fetched_at` 必须原样保留。
    ///
    /// 刷成 now 的后果：`stale` 变 false，界面会报「清单是新的」——
    /// 而实际上那是很久以前拉的一份减了一条。
    #[test]
    fn remove_provider_不碰_fetched_at() {
        let d = tempfile::tempdir().unwrap();
        let old = ModelCatalog {
            models: vec![ModelEntry {
                provider_id: "gone".into(),
                model_id: "g1".into(),
                display_name: None,
            }],
            fetched_at: Some(1),
        };
        save_cache(d.path(), &old).unwrap();

        let n = remove_provider(d.path(), "gone").unwrap();
        assert_eq!(n, 1);

        let cat = load_cache(d.path()).unwrap().expect("缓存该还在");
        assert!(cat.models.is_empty(), "条数该剔干净了");
        assert_eq!(cat.fetched_at, Some(1), "fetched_at 不许被刷新");
    }

    /// 缓存不存在时剔一条 **不是错**（还没拉过 / 首次安装）。
    #[test]
    fn remove_provider_没有缓存时返回_0_不是错() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(remove_provider(d.path(), "gone").unwrap(), 0);
    }
}
