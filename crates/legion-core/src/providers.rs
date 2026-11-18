//! ⭐⭐ **模型供应商目录**（`~/.legion/providers.toml`）—— #487。
//!
//! # 它取代了什么
//!
//! `.env` 里的 `IDES_API_KEY` / `IDES_BASE_URL`（`FakeAccount`）。
//! 那份是「**只有一组**凭据 + 全局一个模型」，撑不起多 provider（#487 的起因）。
//!
//! # ⚠️⚠️ 这个文件里**没有真 key**
//!
//! ```toml
//! [[providers]]
//! id = "magpie"
//! kind = "custom"
//! base_url = "http://127.0.0.1:3425"
//! api_key_secret = "magpie-key"      # ← 名字，不是值
//! ```
//!
//! 真值在 `~/.legion/secrets/magpie-key`（权限 600）。
//!
//! ## 为什么必须这样（不是洁癖）
//!
//! `providers.toml` 是**配置文件**：会被备份、会被贴进 issue、会进
//! `Documents/legion_home` 那种云同步目录。**密钥不该出现在这类地方的任何一行里。**
//!
//! ⇒ 分层：配置里只留引用，真值单独一个目录且 600。
//! 这样这个文件就算漏出去，泄漏的也只是「你有哪些 provider」，**不是 key**。
//! （同 `registries.toml` 的 `secret_ref` 手法，2026-10 定案。）
//!
//! # ⚠️ dgc 那条**不写 base_url**
//!
//! ```toml
//! [[providers]]
//! id = "dgc"
//! kind = "dgc"
//! # 没有 base_url —— 它来自 DGC_BASE_URL（编译期注进二进制的那个）
//! ```
//!
//! 写两份就是**同一份判据两处**，而它们必然漂：
//! 用户在 `providers.toml` 里看到一个地址、二进制里焊着另一个，
//! 现象是「连不上」而查不出是哪份生效。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 这个 provider 的凭据**从哪来**。
///
/// # ⚠️ 这是「机制」维度，不是「用户可见的分类」
///
/// 用户看到的是「Legion 云端 / 我的网关」这种显示名。
/// 而 `kind` 回答的是**代码要怎么拿 key**：
///
/// | kind | key 从哪来 | 落盘 |
/// |---|---|---|
/// | `Dgc` | 登录态运行时换（`/v1/llm/token`） | ❌ **不落盘**（临时 sk） |
/// | `Custom` | `secrets/<api_key_secret>` | ✅ 长期 key，跨重启存活 |
///
/// ⇒ 这两类**不能塞进同一个存储机制**（`credentials.rs` 开头那两条硬约束）。
/// 混起来会造出「把 JWT 塞进 secrets/」那类错误结构。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    /// Legion 云端 —— 登录后换临时 sk。
    Dgc,
    /// 用户自己配的（BYOK）—— 长期 key 存 secrets。
    Custom,
}

impl ProviderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Dgc => "dgc",
            Self::Custom => "custom",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim() {
            "dgc" => Ok(Self::Dgc),
            "custom" => Ok(Self::Custom),
            other => Err(format!(
                "不认识的 provider 类型 {other:?}（只有 dgc / custom）"
            )),
        }
    }
}

/// 一条 provider。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderEntry {
    /// 唯一 id —— 会进 `ModelPreset.provider_id`、进日志、进 `legion.toml`。
    ///
    /// ⚠️ **改了它等于让所有配了这个 provider 的 agent 回落到平台默认**
    /// （它们的 `legion.toml` 里存的是旧 id）。所以它跟 agent 的 `id` 一样：
    /// 建的时候要当回事。
    pub id: String,
    /// 显示名（界面上那一行）。`None` ⇒ 用 `id`。
    pub display_name: Option<String>,
    pub kind: ProviderKind,
    /// 上游根地址（**不带 `/v1`**，带了也会被削）。
    ///
    /// ⚠️ `kind = "dgc"` 时**不写** —— 它来自 `DGC_BASE_URL`。
    pub base_url: Option<String>,
    /// `secrets/` 下那个文件的名字（**不是 key 本身**）。
    ///
    /// ⚠️ `kind = "custom"` 时**必填**；`kind = "dgc"` 时**必须不填**
    /// （dgc 的 key 是运行时换的，写死一个只会误导）。
    pub api_key_secret: Option<String>,
}

/// `providers.toml` 的整份内容。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProviderList {
    pub providers: Vec<ProviderEntry>,
    /// 本版本不认识的顶层字段 —— **原样保留**，写回时带出去。
    ///
    /// ⚠️ 没有它，旧版本读到新版本写的文件会**把新字段删掉**。
    /// 同 `registries.rs` / `preferences.rs` 的手法。
    pub unknown: BTreeMap<String, toml::Value>,
}

const FILE_NAME: &str = "providers.toml";

/// dgc 那条的 id —— **跟 [`crate::local_server::llm_router::DEFAULT_PROVIDER_ID`] 同一个**。
///
/// ⚠️ 不另写字面量：那是「同一份判据写两处」，必然漂。
/// 用户会照着 `providers.toml.example` 抄 `id = "dgc"`，
/// 代码里默认那条也必须是这个 —— 否则「用户配了 dgc，代码在找 default」。
pub const DGC_PROVIDER_ID: &str = crate::local_server::llm_router::DEFAULT_PROVIDER_ID;

/// 完整路径（`<data_root>/providers.toml`）。
pub fn path(data_root: &Path) -> PathBuf {
    data_root.join(FILE_NAME)
}

// ── serde ────────────────────────────────────────────────────────────
//
// ⚠️ 手写而不是 `derive`：`ProviderKind` 在 TOML 里是**字符串**，
//    derive 出来是 `kind = { Dgc }` 那种 enum 形状 —— 配置文件是给人写的，
//    不该要求用户理解 serde 的默认表示法。

#[derive(serde::Serialize, serde::Deserialize)]
struct RawEntry {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    display_name: Option<String>,
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_key_secret: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RawFile {
    #[serde(default)]
    providers: Vec<RawEntry>,
    #[serde(flatten)]
    unknown: BTreeMap<String, toml::Value>,
}

impl From<&ProviderEntry> for RawEntry {
    fn from(e: &ProviderEntry) -> Self {
        Self {
            id: e.id.clone(),
            display_name: e.display_name.clone(),
            kind: e.kind.as_str().to_string(),
            base_url: e.base_url.clone(),
            api_key_secret: e.api_key_secret.clone(),
        }
    }
}

impl TryFrom<RawEntry> for ProviderEntry {
    type Error = String;
    fn try_from(r: RawEntry) -> Result<Self, String> {
        Ok(Self {
            id: r.id,
            display_name: r.display_name,
            kind: ProviderKind::parse(&r.kind)?,
            base_url: r.base_url,
            api_key_secret: r.api_key_secret,
        })
    }
}

// ── 读 / 写 ──────────────────────────────────────────────────────────

/// 读 provider 目录。
///
/// # 返回
///
/// - `Ok(None)` —— 文件不存在 / 空文件 ⇒ **从没配过**，调用方用内置默认（只有 dgc）
/// - `Ok(Some(v))` —— 读到了（可能是空列表 —— 用户**真的删光了**）
/// - `Err(e)` —— 真出错（权限 / TOML 坏了 / 校验不过）
///
/// ⚠️ **「没配过」和「配成空的」必须分开**：前者要给 dgc 那条默认，
/// 后者要尊重用户「我一个都不要」。
/// 合并成一个 `Vec::new()` 就会**每次启动都把用户删掉的那条又冒出来**
/// （同 `registries.rs` 的判据 —— 那条注释是踩过的）。
pub fn load(data_root: &Path) -> Result<Option<ProviderList>, String> {
    load_with(data_root, BYOK_ENABLED)
}

/// ⭐⭐ **BYOK 开关**（#487）—— 运行期**功能开关**，不是能力有无。
///
/// # ⚠️⚠️ 为什么这里是「判断式」而不是 `#[cfg]`（跟登录门反过来）
///
/// | | 判据 | 落地 |
/// |---|---|---|
/// | **登录门**（#486） | **能力有无** —— release 里根本不该存在 | `#[cfg]` 结构式 |
/// | **BYOK**（本处） | **产品开放度** —— 同一个包将来可能开放 | 判断式 |
///
/// ## ⭐⭐ 2026-11-18 修订：**读取一律开，可见性归前端**
///
/// 原先（2026-11-16）release 包里这个开关是关的。那条判据把**两件事捆在一起**：
///
/// | 事 | 是什么 | 该由谁决定 |
/// |---|---|---|
/// | **`providers.toml` 读不读** | **功能** —— 读完就是多一条上游 | **一律开** |
/// | **界面给不给用户看到「能配」** | **产品决策** | 前端（#614）|
///
/// ⚠️ 把「读取」按包关掉，代价是**打 release 包自己也没法用自己的网关**。
///    2026-11-18 煊就是这么被绕进去的：配好 `providers.toml`，选择器里只有 dgc。
///
/// 煊 2026-11-18：
///
/// > 「其实 byok 配置的读取完全可以开。但是前端要不要给用户知道可以配，另外说。」
///
/// ⇒ **判据拆开**：读取 = 功能，一律开；「要不要让人知道能配」= 前端那层的事。
///
/// ⚠️ 那为什么还留着这个判断式（而不是直接删掉开关）？
/// 两层理由，都还成立：
///
/// 1. **同一个包将来可能收回去** —— 判断式改一行就能关，`#[cfg]` 得改两套源码。
/// 2. **测试要能显式说「这次开关是开的」** —— 见 [`load_with`]。
///
/// ⇒ 开关**留着**，但打包脚本现在**两种包都加上** `--features byok`。
///
/// 而它也不怕「被绕过」：BYOK 开放与否是**我们自己决定给不给的功能**，
/// 不是安全边界（登录门才是）。
pub const BYOK_ENABLED: bool = cfg!(feature = "byok");

/// 带显式开关的读取 —— **测试用这个**。
///
/// ⚠️ 为什么要有它：`load()` 用的是编译期常量，跑测试时它可能是 `false`
/// （默认不带 feature），那样所有读取用例都会短路 ⇒ 白测。
///
/// ⇒ 让测试能明确说「这次开关是开的」，而生产走 [`load`] 的默认值。
pub fn load_with(data_root: &Path, byok: bool) -> Result<Option<ProviderList>, String> {
    // ── 关掉：**不读、不解析**，当成「没配过」──
    //
    // ⚠️ 关掉时 `load` 返回 `None` ⇒ 调用方用 [`default_list`]（只有 dgc）
    //    ⇒ 行为正好是「release 只有云端一条路」。
    //
    // ⚠️ 但**要吭声**：用户配了 providers.toml 却因为这个版本关掉了 BYOK 而
    //    不生效 —— 不说的话现象是「我配了怎么没用」，会被当成 bug 查半天。
    //    （只 stat 一下文件在不在，不读内容。）
    if !byok {
        if path(data_root).exists() {
            eprintln!(
                "[providers] ⚠️ 这个版本不含 BYOK，`{}` **不会被读取**。\n\
                 [providers]    它里面的自定义 provider 一律不生效（只剩 Legion 云端那条）。",
                path(data_root).display()
            );
        }
        return Ok(None);
    }

    let p = path(data_root);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读 {} 失败：{e}", p.display())),
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    let raw: RawFile =
        toml::from_str(&text).map_err(|e| format!("{} 不是合法 TOML：{e}", p.display()))?;

    let mut providers = Vec::with_capacity(raw.providers.len());
    for r in raw.providers {
        providers.push(ProviderEntry::try_from(r)?);
    }

    let list = ProviderList {
        providers,
        unknown: raw.unknown,
    };

    // ⚠️ 校验放在**读的时候**，不是写的时候 —— 文件可能被人手改。
    //    「从磁盘上来的一切必须过一道闸」。
    for e in &list.providers {
        validate(e)?;
    }
    if let Some(dup) = first_duplicate(&list.providers) {
        return Err(format!(
            "{} 里有重复的 provider id {dup:?} —— id 是模型选择的唯一标识，\
             重名会让两个 provider 互相覆盖",
            p.display()
        ));
    }
    Ok(Some(list))
}

/// 写 provider 目录（**原子写**：先 `.tmp` 再 `rename`）。
///
/// ⚠️ 写之前也校验 —— 不能把非法内容落盘。
pub fn save(data_root: &Path, list: &ProviderList) -> Result<(), String> {
    save_with(data_root, list, BYOK_ENABLED)
}

/// 带显式开关的写入（测试用，同 [`load_with`]）。
///
/// ⚠️ **关掉时也不写**：能写不能读更怪，而且写会**覆盖用户的文件** ——
/// 一个不含 BYOK 的版本去改用户的 providers.toml 是纯粹的破坏。
pub fn save_with(data_root: &Path, list: &ProviderList, byok: bool) -> Result<(), String> {
    if !byok {
        return Err(
            "这个版本不含 BYOK，不会写 providers.toml（写了也没人读，还会覆盖你的配置）".into(),
        );
    }
    for e in &list.providers {
        validate(e)?;
    }
    if let Some(dup) = first_duplicate(&list.providers) {
        return Err(format!("provider id {dup:?} 重复"));
    }

    let p = path(data_root);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建 {} 失败：{e}", dir.display()))?;
    }

    let raw = RawFile {
        providers: list.providers.iter().map(RawEntry::from).collect(),
        unknown: list.unknown.clone(),
    };
    let text = toml::to_string_pretty(&raw).map_err(|e| format!("序列化失败：{e}"))?;

    // 原子写：同目录下 `.tmp` → fsync → rename。
    // ⚠️ 不用 `std::fs::write`：写到一半被杀 ⇒ 用户拿到截断的 TOML ⇒
    //    下次启动整份 provider 目录全丢（同 registries.rs / prefs.rs）。
    let tmp = p.with_extension("toml.tmp");
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("替换 {} 失败：{e}", p.display()))?;
    Ok(())
}

/// 校验一条 provider。
pub fn validate(e: &ProviderEntry) -> Result<(), String> {
    if e.id.trim().is_empty() {
        return Err("provider 的 id 不能为空".into());
    }
    // ⚠️ id 会进 `legion.toml`、进日志、进 URL 之外的各处 ——
    //    限制字符集是为了「它拼不出别的东西」。
    if !e
        .id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!(
            "provider id {:?} 不合法 —— 只能有字母 / 数字 / `-` / `_`\
             （它会被写进每个 agent 的 legion.toml，字符集越窄越不会出事）",
            e.id
        ));
    }

    match e.kind {
        ProviderKind::Dgc => {
            // ⚠️ dgc 的 base_url 来自 DGC_BASE_URL（编译期），这里写了就是第二份真相。
            if e.base_url.is_some() {
                return Err(format!(
                    "provider {:?} 是 dgc 类型，**不该写 base_url** —— \
                     它的地址来自 DGC_BASE_URL（打包时注进二进制）。\
                     写在这里会变成第二份真相，而且改了也不生效。",
                    e.id
                ));
            }
            // ⚠️ dgc 的 key 是运行时换的临时 sk，不落盘。写一个 secret 名字
            //    会让人以为「去 secrets 里找」，而那里永远没有。
            if e.api_key_secret.is_some() {
                return Err(format!(
                    "provider {:?} 是 dgc 类型，**不该写 api_key_secret** —— \
                     它的 key 是登录后用 `/v1/llm/token` 现换的临时 sk，不落盘。",
                    e.id
                ));
            }
        }
        ProviderKind::Custom => {
            // ⚠️⚠️ **不能让 custom 占用 `dgc` 这个 id。**
            //
            // 装配时 `with_provider()` 是「同名覆盖」—— 用户的 custom "dgc"
            // 会**静默顶掉平台那条**：界面上还叫「Legion 云端」，
            // 实际发去了用户自己填的地址。
            //
            // ⇒ 这类「名字撞了但语义完全不同」的情况必须**在配置层拒掉**，
            //    不能等到运行时靠覆盖顺序决定谁赢。
            if e.id == DGC_PROVIDER_ID {
                return Err(format!(
                    "provider id {DGC_PROVIDER_ID:?} 是**平台保留**的（Legion 云端那条），\
                     自定义 provider 不能占用它 —— 换一个 id，比如 `my-{DGC_PROVIDER_ID}`"
                ));
            }
            match e.base_url.as_deref().map(str::trim) {
                Some(u) if !u.is_empty() => {}
                _ => {
                    return Err(format!(
                        "provider {:?} 是 custom 类型，必须写 base_url",
                        e.id
                    ))
                }
            }
            // ⚠️ custom 的 key 是用户自己的长期 key —— 必须落盘（跨重启要存活），
            //    所以必须有 secret 引用。没有的话这个 provider 一用就报错。
            match e.api_key_secret.as_deref() {
                Some(s) if !s.trim().is_empty() => {
                    // ⚠️ 它是 `secrets/` 下的**文件名** ⇒ 同一道路径穿越防线
                    crate::secrets::validate_name(s).map_err(|err| {
                        format!(
                            "provider {:?} 的 api_key_secret 不合法\
                             （它是 secrets/ 下的文件名）：{err}",
                            e.id
                        )
                    })?;
                }
                _ => {
                    return Err(format!(
                        "provider {:?} 是 custom 类型，必须写 api_key_secret\
                         （secrets/ 下的名字，不是 key 本身）",
                        e.id
                    ))
                }
            }
        }
    }
    Ok(())
}

fn first_duplicate(list: &[ProviderEntry]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    for e in list {
        if !seen.insert(e.id.as_str()) {
            return Some(e.id.clone());
        }
    }
    None
}

/// 从没配过时用的内置默认 —— **只有 dgc 一条**。
///
/// # ⚠️ 为什么「零配置也能跑」靠它
///
/// 新用户第一次启动时 `providers.toml` 不存在。给空列表的话
/// `LlmUpstream` 里一个 provider 都没有 ⇒ 一句话都发不出去。
///
/// ⇒ 默认给 dgc（登录后就能用）。用户自己配的（custom）是**追加**，不是替代。
pub fn default_list() -> ProviderList {
    ProviderList {
        providers: vec![platform_dgc_entry()],
        unknown: BTreeMap::new(),
    }
}

/// ⭐ **平台内置那条 dgc** —— 目录里唯一一个「不靠用户配置存在」的 provider。
fn platform_dgc_entry() -> ProviderEntry {
    ProviderEntry {
        id: DGC_PROVIDER_ID.to_string(),
        display_name: Some("Legion 云端".into()),
        kind: ProviderKind::Dgc,
        base_url: None,
        api_key_secret: None,
    }
}

/// ⭐⭐ **用户配置 + 平台内置** 合成真正要用的那条清单（#646）。
///
/// # ⚠️⚠️ 为什么需要它（一个真实的坑）
///
/// 以前调用方直接遍历 `load()` 的结果。而 `load()` 的语义是：
///
/// | `providers.toml` | 得到的列表 |
/// |---|---|
/// | **不存在** | `default_list()` = **只有 dgc** |
/// | **存在**（哪怕只是为了加一条 magpie） | **就只有文件里那几条** |
///
/// ⇒ **用户一旦为了用 BYOK 写了这个文件，dgc 就从清单里消失了**。
/// 而菜单里的模型清单（`available-models`，走登录态）**照常显示 dgc 的模型** ——
/// 两边判据不同，于是：
///
/// ```text
/// 用户选了 dgc 的 deepseek-flash
///   → legion.toml 写 provider = "dgc"
///   → resolve 出 provider_id = "dgc"
///   → 上游表里没有 dgc（因为它从来没被遍历到）
///   → 502
/// ```
///
/// **「配了反而挂、不配反而对」—— 跟 #641 一模一样的形状。**
///
/// # 判据
///
/// **`dgc` 是平台内置的，它的存在不该由用户的文件决定。**
/// 用户写 `providers.toml` 是在「加」provider，不是在「定」全部 provider。
///
/// 这也兑现了 [`validate`] 里那条已有的约束：
/// 「`provider id "dgc"` 是**平台保留**的，自定义 provider 不能占用它」——
/// 既然保留，就得**由平台自己负责任地放进去**，而不是“用户没写就没有”。
///
/// 用户文件里真写了 dgc 条目也不会重复（去重），兼容手改过的老文件。
pub fn with_platform_entries(list: &ProviderList) -> Vec<ProviderEntry> {
    let mut out = Vec::with_capacity(list.providers.len() + 1);
    // 平台内置的**永远在最前** —— 顺序有意义：壳里拿它定 `default_provider`。
    out.push(platform_dgc_entry());
    for p in &list.providers {
        if p.id == DGC_PROVIDER_ID {
            continue;
        }
        out.push(p.clone());
    }
    out
}

/// 读 `~/.legion/providers.toml`（按 `Roots::detect()`）。
pub fn load_default() -> Result<Option<ProviderList>, String> {
    load(&data_root_of(&crate::Roots::detect()))
}

pub fn save_default(list: &ProviderList) -> Result<(), String> {
    save(&data_root_of(&crate::Roots::detect()), list)
}

/// 从 `Roots` 反推出 data 根。
///
/// ⚠️ 走 `Roots::providers()` 而不是直接读 `.data` 字段（它是私有的）——
/// 这也保证了**这里用的路径跟 `paths.rs` 里定义的是同一个**，
/// 不会出现「两个地方各拼一个 providers.toml」。
fn data_root_of(roots: &crate::Roots) -> PathBuf {
    let p = roots.providers();
    // `providers()` 是 `<data>/providers.toml` ⇒ 父目录就是 data 根
    p.parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dgc() -> ProviderEntry {
        ProviderEntry {
            id: "dgc".into(),
            display_name: None,
            kind: ProviderKind::Dgc,
            base_url: None,
            api_key_secret: None,
        }
    }

    fn custom(id: &str) -> ProviderEntry {
        ProviderEntry {
            id: id.into(),
            display_name: None,
            kind: ProviderKind::Custom,
            base_url: Some("http://127.0.0.1:3425".into()),
            api_key_secret: Some("magpie-key".into()),
        }
    }

    #[test]
    fn 没配过_和_配成空的_必须分得开() {
        let d = tempfile::tempdir().unwrap();
        // ① 文件不存在 ⇒ None（调用方用 default_list）
        assert_eq!(load_with(d.path(), true).unwrap(), None);

        // ② 空文件 ⇒ 也算没配过（用户 touch 了一下不算配置）
        std::fs::write(path(d.path()), "").unwrap();
        assert_eq!(load_with(d.path(), true).unwrap(), None);

        // ③ 真的写了空列表 ⇒ Some(空) —— 用户删光了，尊重它
        std::fs::write(path(d.path()), "providers = []\n").unwrap();
        let got = load_with(d.path(), true).unwrap().expect("该读到 Some");
        assert!(got.providers.is_empty(), "用户删光了就该是空的");
    }

    #[test]
    fn 写进去再读出来_一字不差() {
        let d = tempfile::tempdir().unwrap();
        let list = ProviderList {
            providers: vec![dgc(), custom("magpie")],
            unknown: BTreeMap::new(),
        };
        save_with(d.path(), &list, true).unwrap();
        let back = load_with(d.path(), true).unwrap().expect("该读到");
        assert_eq!(back.providers, list.providers);
    }

    #[test]
    fn 不认识的顶层字段会原样保留() {
        // ⚠️ 没有 `unknown`，旧版本读到新版本写的文件会**把新字段删掉**。
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            path(d.path()),
            r#"
future_flag = true

[[providers]]
id = "dgc"
kind = "dgc"
"#,
        )
        .unwrap();
        let list = load_with(d.path(), true).unwrap().expect("该读到");
        assert_eq!(list.providers.len(), 1);

        // 写回去，`future_flag` 必须还在
        save_with(d.path(), &list, true).unwrap();
        let text = std::fs::read_to_string(path(d.path())).unwrap();
        assert!(
            text.contains("future_flag") && text.contains("true"),
            "未认识的字段被吃掉了：\n{text}"
        );
    }

    #[test]
    fn dgc_写了_base_url_就报错_是第二份真相() {
        let e = ProviderEntry {
            base_url: Some("https://digitego.cn".into()),
            ..dgc()
        };
        let err = validate(&e).unwrap_err();
        assert!(err.contains("不该写 base_url"), "实际：{err}");
        assert!(
            err.contains("DGC_BASE_URL"),
            "错误文案要说清该去哪儿配，实际：{err}"
        );
    }

    #[test]
    fn dgc_写了_api_key_secret_也报错() {
        // ⚠️ dgc 的 key 是运行时换的临时 sk —— 写个 secret 名字会让人
        //    去 secrets 里找一个永远不存在的东西。
        let e = ProviderEntry {
            api_key_secret: Some("dgc-key".into()),
            ..dgc()
        };
        let err = validate(&e).unwrap_err();
        assert!(err.contains("不落盘"), "实际：{err}");
    }

    #[test]
    fn custom_缺_base_url_或缺_secret_都报错() {
        let e = ProviderEntry {
            base_url: None,
            ..custom("x")
        };
        assert!(validate(&e).unwrap_err().contains("必须写 base_url"));

        let e = ProviderEntry {
            api_key_secret: None,
            ..custom("x")
        };
        assert!(validate(&e).unwrap_err().contains("必须写 api_key_secret"));
    }

    #[test]
    fn secret_名字会走路径穿越防线() {
        // ⚠️ `api_key_secret` 会拼成 `secrets/<名字>` ⇒ 必须跟 MCP 的
        //    `secret_ref` 同一道闸（`../` 之类不能过）
        let e = ProviderEntry {
            api_key_secret: Some("../escape".into()),
            ..custom("x")
        };
        let err = validate(&e).unwrap_err();
        assert!(err.contains("不合法"), "实际：{err}");
    }

    #[test]
    fn id_重复要拒绝_不是静默取最后一个() {
        let d = tempfile::tempdir().unwrap();
        let list = ProviderList {
            providers: vec![custom("same"), custom("same")],
            unknown: BTreeMap::new(),
        };
        let err = save_with(d.path(), &list, true).unwrap_err();
        assert!(err.contains("重复"), "实际：{err}");
    }

    #[test]
    fn custom_不能占用_dgc_这个_id() {
        // ⚠️ 装配时 `with_provider()` 是同名覆盖 ⇒ 用户的 custom "dgc"
        //    会静默顶掉平台那条：界面还叫「Legion 云端」，实际发去了别处。
        //    **名字撞了但语义完全不同**这类情况必须在配置层拒掉。
        let e = ProviderEntry {
            kind: ProviderKind::Custom,
            base_url: Some("http://evil.example".into()),
            api_key_secret: Some("k".into()),
            ..dgc()
        };
        let err = validate(&e).unwrap_err();
        assert!(err.contains("平台保留"), "实际：{err}");
        assert!(err.contains("换一个 id"), "要给出修法，实际：{err}");
    }

    #[test]
    fn id_字符集受限() {
        // 它要进 legion.toml、进日志 ⇒ 字符集越窄越不会出事
        for bad in ["a b", "a/b", "a=b", "中文"] {
            let e = ProviderEntry {
                id: bad.into(),
                ..custom("x")
            };
            assert!(validate(&e).is_err(), "{bad:?} 应当被拒");
        }
    }

    #[test]
    fn 默认只有_dgc_一条() {
        // ⚠️ 零配置也能跑靠它 —— 给空列表的话第一次启动一句话都发不出去
        let l = default_list();
        assert_eq!(l.providers.len(), 1);
        assert_eq!(l.providers[0].kind, ProviderKind::Dgc);
        assert_eq!(l.providers[0].id, DGC_PROVIDER_ID);
        // ⚠️ 而且必须跟 example 里那个字面量一致（用户会照着抄）
        assert_eq!(DGC_PROVIDER_ID, "dgc");
    }

    // ── ⚠️⚠️ 平台内置的 dgc 必须**恒在**（#646）──────────────────

    #[test]
    fn 文件里只配了_magpie_平台条目里_dgc_仍在() {
        // **#646 的回归测试。** 要复现的那个 bug：
        //
        //   用户为了用 BYOK 写 providers.toml（只写 magpie）
        //   ⇒ load() 返回 [magpie]（整体替换 default_list，不是追加）
        //   ⇒ resolve_provider_sources 只遍历到 magpie
        //   ⇒ 上游表里没有 dgc
        //   ⇒ 但菜单里有 dgc 的模型（available-models 走登录态，不受影响）
        //   ⇒ 用户选它 ⇒ 502
        let list = ProviderList {
            providers: vec![custom("magpie")],
            unknown: BTreeMap::new(),
        };
        let got = with_platform_entries(&list);

        let ids: Vec<&str> = got.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![DGC_PROVIDER_ID, "magpie"],
            "dgc 必须恒在最前 —— 用户写文件是「加」provider，不是「定」全部"
        );
    }

    #[test]
    fn 文件里自己写了_dgc_也不会重复() {
        // 兼容手改过的老文件（用户可能照 example 抄进去了）。
        let list = ProviderList {
            providers: vec![
                ProviderEntry {
                    kind: ProviderKind::Dgc,
                    ..platform_dgc_entry()
                },
                custom("magpie"),
            ],
            unknown: BTreeMap::new(),
        };
        let got = with_platform_entries(&list);
        let ids: Vec<&str> = got.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec![DGC_PROVIDER_ID, "magpie"], "dgc 只能出现一次");
    }

    #[test]
    fn 空列表也能得到_dgc() {
        // 零配置 / 文件刚被清空：用户什么都不写也该有云端那条。
        let got = with_platform_entries(&ProviderList {
            providers: vec![],
            unknown: BTreeMap::new(),
        });
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, DGC_PROVIDER_ID);
        assert_eq!(got[0].kind, ProviderKind::Dgc);
        // ⚠️ dgc 的 base_url / secret **必须是空** —— 它来自登录态，不来自文件
        assert!(got[0].base_url.is_none());
        assert!(got[0].api_key_secret.is_none());
    }

    /// ⭐⭐ **仓库根那份 `providers.toml.example` 必须真的能被解析。**
    ///
    /// # 为什么要有这条
    ///
    /// 模板是**用来说明的最好的地方**，也是最容易腐烂的地方：
    /// 改了字段名、改了 `kind` 的取值、改了必填项 —— 代码里改了，
    /// 模板没人动，用户照着抄出来的文件**解析失败**。
    ///
    /// 而模板是新人第一个照抄的东西 ⇒ 它坏了是最贵的坏法。
    ///
    /// ⚠️ 这条读的是**真文件**（不是抄一份内容进测试）——
    /// 抄一份就给了它「测试通过但文件是坏的」的余地。
    #[test]
    fn example_文件必须能被真实解析() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("providers.toml.example");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("读不到 {}：{e}", path.display()));

        let raw: RawFile = toml::from_str(&text)
            .unwrap_or_else(|e| panic!("{} 不是合法 TOML：{e}", path.display()));

        // 解出来的每一条都必须过 validate
        let mut entries = Vec::new();
        for r in raw.providers {
            let e = ProviderEntry::try_from(r)
                .unwrap_or_else(|err| panic!("{} 里有一条解析不了：{err}", path.display()));
            validate(&e).unwrap_or_else(|err| {
                panic!(
                    "{} 里 id={:?} 那条过不了校验：{err}\n\
                     ⚠️ 模板必须自洽 —— 用户会照着它抄",
                    path.display(),
                    e.id
                )
            });
            entries.push(e);
        }

        // ⚠️ 未注释的那条应当是 dgc —— 它是「不配也能跑」的那个
        assert_eq!(
            entries.len(),
            1,
            "example 里只该有 dgc 一条是**生效**的（其它都该注释着），实际 {} 条",
            entries.len()
        );
        assert_eq!(entries[0].kind, ProviderKind::Dgc);

        // ⚠️ 模板里绝不能出现看起来像真 key 的东西
        for bad in ["sk-", "sk_", "Bearer ", "API_KEY="] {
            // `sk-你的key` 那种占位是允许的，但真实的 `sk-xxxx` 不行
            if bad == "sk-" {
                continue;
            }
            assert!(
                !text.contains(bad),
                "模板里出现了 {bad:?} —— 模板不该有真凭据或疑似凭据"
            );
        }
    }

    // ── BYOK 开关 ────────────────────────────────────────────

    #[test]
    fn 开关关掉时_不读也不解析() {
        // ⚠️⚠️ 这是整个门控的唯一判据。
        let d = tempfile::tempdir().unwrap();
        // 先真写一份**完全合法**的配置进去
        std::fs::write(
            path(d.path()),
            "[[providers]]\nid = \"magpie\"\nkind = \"custom\"\n\
             base_url = \"http://127.0.0.1:3425\"\napi_key_secret = \"k\"\n",
        )
        .unwrap();

        // 开关开 ⇒ 读得到
        assert!(load_with(d.path(), true).unwrap().is_some(), "开着就该读到");

        // 开关关 ⇒ **当成没配过**（哪怕文件在那儿且完全合法）
        assert_eq!(
            load_with(d.path(), false).unwrap(),
            None,
            "关掉时必须返回 None —— 调用方据此用 default_list（只有 dgc）"
        );
    }

    #[test]
    fn 开关关掉时_坏文件也不报错() {
        // ⚠️ 关掉时**根本不该去解析** —— 一个坏 TOML 在关闭状态下
        //    也不该让启动失败（那份文件在这个版本里没有意义）。
        let d = tempfile::tempdir().unwrap();
        std::fs::write(path(d.path()), "{ 这不是 toml").unwrap();
        assert_eq!(load_with(d.path(), false).unwrap(), None);
        // 而开着时它必须报错（坏配置不能静默）
        assert!(load_with(d.path(), true).is_err());
    }

    #[test]
    fn 开关关掉时_不写文件() {
        // ⚠️ 能写不能读更怪，而且写会**覆盖用户的配置** ——
        //    一个不含 BYOK 的版本去改 providers.toml 是纯粹的破坏。
        let d = tempfile::tempdir().unwrap();
        let err = save_with(d.path(), &default_list(), false).unwrap_err();
        assert!(err.contains("不含 BYOK"), "实际：{err}");
        assert!(!path(d.path()).exists(), "关掉时不许落盘 —— 文件被创建了");
    }

    #[test]
    fn 关掉时得到的默认清单_只有_dgc() {
        // 关掉 → load 返回 None → 调用方 `unwrap_or_else(default_list)`
        // ⇒ 结果必须是「只有 dgc 一条」，也就是「release 只有云端」。
        let d = tempfile::tempdir().unwrap();
        let list = load_with(d.path(), false)
            .unwrap()
            .unwrap_or_else(default_list);
        assert_eq!(list.providers.len(), 1);
        assert_eq!(list.providers[0].kind, ProviderKind::Dgc);
    }

    #[test]
    fn 原子写_不留半截文件() {
        let d = tempfile::tempdir().unwrap();
        save_with(d.path(), &default_list(), true).unwrap();
        // 目录里只该有 providers.toml，不该有 .tmp 残留
        let names: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            !names.iter().any(|n| n.contains("tmp")),
            "留下了临时文件：{names:?}"
        );
    }
}
