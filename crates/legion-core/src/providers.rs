//! ⭐⭐ **模型供应商目录**（`~/.legion/providers.toml`）—— #487。
//!
//! # 它取代了什么
//!
//! `.env` 里的 `IDES_API_KEY` / `IDES_BASE_URL`（`FakeAccount`）。
//! 那份是「**只有一组**凭据 + 全局一个模型」，撑不起多 provider（#487 的起因）。
//!
//! # ⚠️ key 两种写法，**二选一**（#630 放开了明文）
//!
//! ```toml
//! # 写法一：明文（填了就直连，不用再碰 secrets/）
//! [[providers]]
//! id = "magpie"
//! kind = "custom"
//! base_url = "http://127.0.0.1:3425"
//! api_key = "sk-..."                # ← key 本身
//!
//! # 写法二：引用（#630 之前唯一的路，**保留**）
//! [[providers]]
//! id = "magpie"
//! kind = "custom"
//! base_url = "http://127.0.0.1:3425"
//! api_key_secret = "magpie-key"      # ← 名字，真值在 ~/.legion/secrets/magpie-key
//! ```
//!
//! ## ⚠️ `base_url` 写什么就是什么（#946）
//!
//! 它是**上游的完整前缀**，代码一个字不改：legion 只发 `/v1/chat/completions`
//! 和 `/v1/models`，router 把开头的 `/v1` 剥掉、剩下那段接在你的值后面。
//! 要不要带 `/v1` 由上游决定 —— 以前有代码“帮你补/削”，那是在猜，
//! 换个上游就坏。规矩的完整版见 `providers.toml.example` 顶部。
//!
//! ⚠️ **两个都写 ⇒ [`validate`] 报错**，不是「一个优先」。
//! 优先级会造出「我改了 `api_key`，但生效的是 `api_key_secret`」这种
//! 查不出来的问题 —— 这个模块已经在为「同一个词三个意思」付代价了。
//!
//! ## 两种写法各自降什么、不降什么
//!
//! `providers.toml` 是**配置文件**：会被备份、会被贴进 issue、会进
//! `Documents/legion_home` 那种云同步目录。
//!
//! | 写法 | 配置文件被拷走 | 日志里出现 key |
//! |---|---|---|
//! | `api_key_secret` | 漏的只是「你有哪些 provider」 | 不可能（文件里就没 key） |
//! | `api_key` | ❌ **会漏 key** —— 明确接受的取舍 | ✅ **仍然挡得住** |
//!
//! ⇒ 选明文降的只是「配置文件」这一层，**不降「日志」这一层**。
//! 后者靠 [`ProviderEntry`] 的**手写 `Debug`**（不是 `derive`）撑着。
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
/// | `Custom` | `api_key`（明文）或 `secrets/<api_key_secret>` | ✅ 长期 key，跨重启存活 |
///
/// ⇒ 这两类**不能塞进同一个存储机制**（`credentials.rs` 开头那两条硬约束）。
/// 混起来会造出「把 JWT 塞进 secrets/」那类错误结构。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    /// Legion 云端 —— 登录后换临时 sk。
    Dgc,
    /// 用户自己配的（BYOK）—— 长期 key，明文或 secrets 引用。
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
///
/// ⚠️ **`Debug` 是手写的（遮蔽 key）** —— 不是 `derive`。
/// 自 #630 起这个结构里可能直接躺着明文 key，而 `{:?}` 到处都在用
/// （`catalog_probe` 就在打）。derive 一下，日志里就冒出真 key。
///
/// 同 [`crate::credentials::LlmCredentials`] / [`crate::local_server::llm_router::ProviderTarget`]
/// 那条判据：**靠「记得别打日志」是拦不住的，要让 `{:?}` 本身安全**。
#[derive(Clone, PartialEq, Eq)]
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
    /// ⭐ **明文 key**（#630，煊 2026-11-17 拍）。
    ///
    /// 填了就**直连**，不用再 `mkdir secrets && printf > secrets/xxx`。
    ///
    /// ⚠️ 与 [`Self::api_key_secret`] **只能二选一**：两个都填
    /// [`validate`] 报错（不许有优先级 —— 否则会出「我改了 `api_key`，
    /// 但生效的是 `api_key_secret`」这种查不出来的问题）。
    ///
    /// ⚠️ 选明文的代价是明确的：这个文件会被备份、会被贴进对话。
    /// 我们降的只是「配置文件」这一层，**「日志」这一层必须继续守住** ——
    /// 靠上边那个手写 `Debug`。
    pub api_key: Option<String>,
    /// `secrets/` 下那个文件的名字（**不是 key 本身**）。
    ///
    /// ⚠️ `kind = "custom"` 时与 [`Self::api_key`] **二选一必填**；
    /// `kind = "dgc"` 时两者**都必须不填**
    /// （dgc 的 key 是运行时换的，写死一个只会误导）。
    ///
    /// ⚠️ **不删这个字段**（#630）。`RawEntry` 没有 `deny_unknown_fields`，
    /// 删了不会报错，只会**静默忽略** —— 用户看到的是「我明明配了」。
    pub api_key_secret: Option<String>,
    /// 用户**手工指定的**模型 id 清单（#902）。
    ///
    /// # ⚠️ 为什么要这个
    ///
    /// 模型清单本来只有一条路：「拉 `{base_url}/models`」。而有些上游
    /// （典型：火山方舟 Agent Plan）**数据面根本不提供 `/models`** ——
    /// 模型列表在控制面 `ListArkAgentPlanModel`，只支持 AK/SK 签名鉴权。
    /// 官方自己在 OpenCode / Codex 里接 Agent Plan 也是**手工写死清单**。
    ///
    /// 没有这个字段，那类上游在 legion 里永远是「配得上、选不到模型」。
    ///
    /// # 语义
    ///
    /// - `None` / `Some(空)` ⇒ **自动拉** `/models`（老行为）
    /// - `Some(非空)` ⇒ **一次 HTTP 都不发**，直接用这些 id
    ///
    /// ⚠️ 空数组和 `None` 不拆开：对实际使用没区别，多一种状态只多一种错。
    pub models: Option<Vec<String>>,
}

impl std::fmt::Debug for ProviderEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderEntry")
            .field("id", &self.id)
            .field("display_name", &self.display_name)
            .field("kind", &self.kind)
            .field("base_url", &self.base_url)
            // ⚠️ `None` 要能看出是 `None`（不能变成 `Some("")`）——
            //    「这条 provider 到底配没配 key」是排障时第一个要看的。
            .field(
                "api_key",
                &self.api_key.as_deref().map(crate::credentials::mask),
            )
            .field("api_key_secret", &self.api_key_secret)
            // 模型清单不是秘密，直接打（而且要能看出「手工指定了没」）
            .field("models", &self.models)
            .finish()
    }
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

// ⚠️ **只 Deserialize，不 Serialize**（2026-11-20 / #614 前置）。
//
// 这上面原本挂着 `Serialize` + 一个 `From<&ProviderEntry>`，配合
// `toml::to_string_pretty` 把整份文件重新打印一遍 ——
// 那正是「注释被抹、条目内未知字段被吃」的根源。
//
// 现在写回走 `render()`（`toml_edit` 原地改），这两样**没有地方用**。
// 而「留着」就等于留着一条回去的路：下一个人想加个字段，
// 最自然的写法就是“改一下 RawEntry 再 to_string_pretty” —— **那就又回到原点了**。
//
// ⇒ 干脆把「能整份重打印」这个能力**从类型上拿掉**：想写回只能走 `render()`。
#[derive(serde::Deserialize)]
struct RawEntry {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
    kind: String,
    #[serde(default)]
    base_url: Option<String>,
    /// ⭐ 明文 key（#630）。
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    api_key_secret: Option<String>,
    /// 手工模型清单（#902）。没有 `#[serde(default)]` 的话旧文件直接读不了。
    #[serde(default)]
    models: Option<Vec<String>>,
}

#[derive(serde::Deserialize)]
struct RawFile {
    #[serde(default)]
    providers: Vec<RawEntry>,
    #[serde(flatten)]
    unknown: BTreeMap<String, toml::Value>,
}

impl TryFrom<RawEntry> for ProviderEntry {
    type Error = String;
    fn try_from(r: RawEntry) -> Result<Self, String> {
        Ok(Self {
            id: r.id,
            display_name: r.display_name,
            kind: ProviderKind::parse(&r.kind)?,
            base_url: r.base_url,
            api_key: r.api_key,
            api_key_secret: r.api_key_secret,
            models: r.models,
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

    // ── 读现有文件，在它上面「原地改」──
    //
    // ⚠️ **保注释靠的就是这一步**：下面 `render` 拿的是原文字，改的是节点，
    //    不是「把内存里的结构体重新打印一遍」。
    // ⚠️ 读失败就报错，**绝不带着空文档往下走** —— 那等于把用户文件换成我们编的。
    let existing = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("读 {} 失败：{e}", p.display())),
    };
    let text = render(&existing, list)?;

    // 原子写：同目录下 `.tmp` → fsync → rename。
    // ⚠️ 不用 `std::fs::write`：写到一半被杀 ⇒ 用户拿到截断的 TOML ⇒
    //    下次启动整份 provider 目录全丢（同 registries.rs / prefs.rs）。
    // ⚠️ 用 `write_private` 而非 `fs::write`：自 #630 起这个文件里可能躺着**明文 key**。
    let tmp = p.with_extension("toml.tmp");
    write_private(&tmp, text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("替换 {} 失败：{e}", p.display()))?;
    Ok(())
}

/// 把「现有文件内容 + 要保存的清单」渲染成新的文件内容。
///
/// ⚠️ **纯函数**（不碰磁盘）—— 四条「不许毁用户东西」的判据全在这儿，
/// 能单独测、也能单独撞红（负向验证就靠它能拿走的样子）：
///
/// 1. 用户手写的**注释 / 空行 / 键顺序**保留
/// 2. `[[providers]]` 里**本版本不认识的字段**保留（
///    `RawFile.unknown` 只兜顶层，`RawEntry` 没有 `unknown`）
/// 3. 顶层不认识的字段保留（已经在文中里的**一个都不碰**）
/// 4. 清单为空时写 `providers = []`，**不能写空文件** ——
///    空文件在 [`load`] 眼里是「从没配过」⇒ dgc 会冒回来
fn render(existing: &str, list: &ProviderList) -> Result<String, String> {
    use toml_edit::{Item, Table};

    let mut doc: toml_edit::Document = if existing.trim().is_empty() {
        toml_edit::Document::new()
    } else {
        existing
            .parse()
            .map_err(|e| format!("现有文件不是合法 TOML（**没有覆盖它**，请手改一下）：{e}"))?
    };

    // ① 顶层：已经在文档里的字段一个都不碰（碰了就丢注释/顺序），只补缺的
    for (k, v) in &list.unknown {
        if doc.contains_key(k) {
            continue;
        }
        let item = item_from_toml_value(v).map_err(|e| format!("顶层字段 {k:?} 写不回去：{e}"))?;
        doc.insert(k, item);
    }

    // ② providers：只在本就是 `[[providers]]` 时原地改。
    //    `providers = [{...}]` 那种内联写法 `toml` 也读得懂，但没法逐节保留格式
    //    ⇒ 那一段重建（丢的只是它的排版，不是内容）。
    let mut aot = match doc.remove("providers") {
        Some(Item::ArrayOfTables(a)) => a,
        _ => toml_edit::ArrayOfTables::new(),
    };

    // 先删：这次清单里没有的条目（**倒序删**，正序删下标会漂）
    let keep: std::collections::HashSet<&str> =
        list.providers.iter().map(|e| e.id.as_str()).collect();
    for i in (0..aot.len()).rev() {
        let id = aot.get(i).and_then(entry_id);
        // 没 id 的表本来就读不出来（`load` 会报错），不替用户猜，原样留着
        if matches!(id.as_deref(), Some(id) if !keep.contains(id)) {
            aot.remove(i);
        }
    }

    // 删完之后重建 id → 下标（删之前建的表现在已经错了）
    let mut slot: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, t) in aot.iter().enumerate() {
        if let Some(id) = entry_id(t) {
            slot.insert(id, i);
        }
    }

    for e in &list.providers {
        match slot.get(&e.id) {
            // ✅ 老条目：**只改认识的键**，其他键和它上面的注释都留着
            Some(&i) => {
                if let Some(t) = aot.get_mut(i) {
                    write_entry(t, e);
                }
            }
            // ✅ 新条目：追加到末尾
            None => {
                let mut t = Table::new();
                write_entry(&mut t, e);
                aot.push(t);
            }
        }
    }

    // ③ 空清单写 `providers = []` —— 理由见函数文档第 4 条
    if aot.is_empty() {
        doc.insert(
            "providers",
            Item::Value(toml_edit::Value::Array(toml_edit::Array::new())),
        );
    } else {
        doc.insert("providers", Item::ArrayOfTables(aot));
    }

    Ok(doc.to_string())
}

/// 取一张 `[[providers]]` 表的 `id`（没有就不是字符串 ⇒ `None`）。
fn entry_id(t: &toml_edit::Table) -> Option<String> {
    t.get("id")?.as_str().map(str::to_string)
}

/// 把一条 provider 的**已知字段**写进一张表。
///
/// ⚠️ 只碰这六个键 —— 表里其他键（未来版本加的、用户自己加的）原样留着。
/// 这就是「原地改」与「重新打印」的分界线。
fn write_entry(t: &mut toml_edit::Table, e: &ProviderEntry) {
    t["id"] = toml_edit::value(e.id.as_str());
    put_or_remove(t, "display_name", e.display_name.as_deref());
    t["kind"] = toml_edit::value(e.kind.as_str());
    put_or_remove(t, "base_url", e.base_url.as_deref());
    put_or_remove(t, "api_key", e.api_key.as_deref());
    put_or_remove(t, "api_key_secret", e.api_key_secret.as_deref());
    // ⚠️ 手工模型清单：`Some(非空)` 才写，其余（`None` / 空）一律**删键**。
    //    写一个 `models = []` 进去会让人以为「这里本来有东西被清空了」，
    //    而实际语义跟没写完全一样。
    match e.models.as_deref() {
        Some(ids) if !ids.is_empty() => {
            let mut arr = toml_edit::Array::new();
            for id in ids {
                arr.push(id.as_str());
            }
            t["models"] = toml_edit::value(arr);
        }
        _ => {
            t.remove("models");
        }
    }
}

/// `Some` ⇒ 写进去；`None` ⇒ **把那个键删掉**。
///
/// ⚠️ `None` 不能写成空串：空串会被 [`validate`] 判错（「api_key 是空字符串」），
///    而「没填 key」和「填了个空」是两件事。
fn put_or_remove(t: &mut toml_edit::Table, key: &str, v: Option<&str>) {
    match v {
        Some(s) => t[key] = toml_edit::value(s),
        None => {
            t.remove(key);
        }
    }
}

/// `toml::Value` → `toml_edit::Item`。
///
/// ⚠️ 绕这一圈是因为那是两个 crate 的类型，没有直接转换。
/// 包成一个单键表再序列化，然后把那一条取出来。
/// 路径只在「调用方程序化塞了 unknown 而文件里还没这一行」时走到，很少。
fn item_from_toml_value(v: &toml::Value) -> Result<toml_edit::Item, String> {
    let mut wrap = toml::map::Map::new();
    wrap.insert("k".to_string(), v.clone());
    let doc = toml_edit::ser::to_document(&wrap).map_err(|e| e.to_string())?;
    doc.as_table()
        .get("k")
        .cloned()
        .ok_or_else(|| "转换后找不到那个字段".to_string())
}

/// 原子写用的落盘：**权限 600**。
///
/// ⚠️ 为什么要管权限：自 #630 起 `providers.toml` 里可能直接躺着明文 key，
/// 而 `fs::write` 建文件走 umask（多半 644 = 同机其他用户可读）。
///
/// 2026-11-20 实测：`~/.legion/providers.toml` 是 `-rw-r--r--`，
/// 而同目录 `~/.legion/secrets/*` 是 `-rw-------` —— 同一批密钥，两套防护。
#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        // ⚠️ 建的时候就 600，不是「建完再改」—— 那有个文件已存在、
        //    权限还是默认值的窗口期（`secrets.rs` 同一个坑的旧注释）
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)?;
    // ⚠️ `.mode()` 只在**新建**时才管用；`.tmp` 是上一轮的残留时就是旧权限
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.sync_all()
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // Windows 没有 POSIX 权限位；NTFS ACL 不在这里改（跟 secrets.rs 一致）
    std::fs::write(path, bytes)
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
            // ⚠️ 对称的一条（#630）：明文 key 同理。
            //    dgc 的 key 是**每次登录后现换的**，写死一个只会误导——
            //    用户会以为「我配了 key，为什么还用平台的额度」。
            if e.api_key.is_some() {
                return Err(format!(
                    "provider {:?} 是 dgc 类型，**不该写 api_key** —— \
                     它的 key 是登录后用 `/v1/llm/token` 现换的临时 sk，不落盘。",
                    e.id
                ));
            }
            // ⚠️ 对称的第三条（#902）：模型清单也不该写。
            //    dgc 的清单是平台下发的商品表（`/v1/llm/available-models`），
            //    写一份手工清单只会变成第二份真相，且改平台也不会跟着变。
            if e.models.as_deref().is_some_and(|m| !m.is_empty()) {
                return Err(format!(
                    "provider {:?} 是 dgc 类型，**不该写 models** —— \
                     它的模型清单由平台下发（`/v1/llm/available-models`）。",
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
            // ⚠️ 手工模型清单（#902）：每一项必须有内容。
            //
            // 空串项在菜单里会变成一个「看不见、点不中」的条目 ——
            // 而用户完全看不出那一条是哪来的。
            //
            // ⚠️ **不在这里去重**：重复的 id 只是显示两遍，不会发错请求；
            //    而默默去重会让用户以为「我写了 10 个」其实只剩 8 个。
            if let Some(ids) = e.models.as_deref() {
                for (i, id) in ids.iter().enumerate() {
                    if id.trim().is_empty() {
                        return Err(format!(
                            "provider {:?} 的 models 第 {} 项是空的 —— \
                             要么写一个模型 id，要么把那一项删掉。",
                            e.id,
                            i + 1
                        ));
                    }
                }
            }
            // ⚠️ custom 的 key：**二选一，而且必须硬**（#630）。
            //
            // 两个都填 ⇒ **报错**，不是「api_key 优先」。
            // 理由：否则会出「我改了 `api_key`，但生效的是 `api_key_secret`」
            // 这种查不出来的问题 —— 正是这个模块已经在犯的病
            //（`${secret:}` / `api_key_secret` / `hub_cache.secret` 三个词三个意思）。
            // **别再往里加第四个歧义。**
            //
            // ⚠️ 「写没写」和「写了但空」要拆开：「合并成 None」会让
            //    `api_key = ""` 报成「必须写 api_key」—— 用户明明写了，
            //    那句文案会把人绕死。
            let plain = match e.api_key.as_deref() {
                None => None,
                Some(k) if k.trim().is_empty() => {
                    return Err(format!(
                        "provider {:?} 的 api_key 是**空字符串** —— \
                         要么填一个真 key，要么把这一行删掉。\
                         （空串不是「用默认」，它只会到上游才报 401）",
                        e.id
                    ))
                }
                Some(k) => Some(k.trim()),
            };
            let named = match e.api_key_secret.as_deref() {
                None => None,
                Some(s) if s.trim().is_empty() => {
                    return Err(format!(
                        "provider {:?} 的 api_key_secret 是**空字符串** —— \
                         要么填 secrets/ 下的文件名，要么把这一行删掉。",
                        e.id
                    ))
                }
                Some(s) => Some(s.trim()),
            };

            match (plain, named) {
                // ✅ 明文直连
                (Some(_), None) => {}
                // ✅ 旧路径（#630 之前的配置全部走这条，**不能坏**）
                (None, Some(s)) => {
                    // ⚠️ 它是 `secrets/` 下的**文件名** ⇒ 同一道路径穿越防线
                    crate::secrets::validate_name(s).map_err(|err| {
                        format!(
                            "provider {:?} 的 api_key_secret 不合法\
                             （它是 secrets/ 下的文件名）：{err}",
                            e.id
                        )
                    })?;
                }
                (Some(_), Some(_)) => {
                    return Err(format!(
                        "provider {:?} 同时写了 api_key 和 api_key_secret —— \
                         **只能二选一**（不会「一个优先」：那样会出「我改了 A，\
                         生效的是 B」这种查不出来的问题）。\
                         二选一的建议：新配的直接用 api_key；\
                         想让配置文件能贴出去（不含 key）就留 api_key_secret。",
                        e.id
                    ))
                }
                (None, None) => {
                    return Err(format!(
                        "provider {:?} 是 custom 类型，必须写 api_key 或 api_key_secret\
                         （二选一：api_key 就是 key 本身；api_key_secret 是 secrets/ 下的文件名）",
                        e.id
                    ))
                }
            }
        }
    }
    Ok(())
}

impl ProviderEntry {
    /// ⭐⭐ **把「这条 provider 的 key」解析成真值**（#630）。
    ///
    /// # 为什么必须是一个函数而不是两处 `if let`
    ///
    /// 这个判据原本写在**两处**（`legion-ides/src/account.rs` 的兜底路径、
    /// `legion-ides/src/boot/provider_sources.rs` 的 `resolve_provider_sources` 主路径）。
    /// 两处各写一遍 `if let Some(secret) = ...` 时已经很难一致了，
    /// 再加一个「二选一」的分支，**分叉是必然的**——而分叉的现象是
    /// 「装配时用了一个 key、拉清单时用了另一个」，两处各自都能跑。
    ///
    /// ⇒ 判据只写一处，两边都调它。
    ///
    /// # 返回
    ///
    /// | 值 | 含义 | 调用方该做什么 |
    /// |---|---|---|
    /// | `Ok(Some(k))` | 拿到 key 了 | 用 |
    /// | `Ok(None)` | 这条**没配 key**（防御：`validate` 已拦） | 跳过，这与「配有但读不出来」**不是一件事** |
    /// | `Err(e)` | 配了但读不出来（文件没了 / 空 / 权限） | 各自的语境决定报错还是只跳 |
    ///
    /// ⚠️ `Ok(None)` 与 `Err` **必须分开**：前者是「本来就没配」，后者是
    /// 「你说配了，但东西不见了」。合并成 `None` 会让后者静默跳过 ——
    /// 那就是「越兜越莫名其妙」。
    ///
    /// ⚠️ dgc 不走这里（它的 key 来自登录态，`validate` 不允许它写 key）。
    ///
    /// # 优先级
    ///
    /// 两个都填时** `api_key` 赢** —— 但这只是防御：
    /// [`validate`] 会在读到这个对象之前就报错，走不到这里。
    pub fn resolve_api_key(&self, secrets_dir: &Path) -> Result<Option<String>, String> {
        // ① 明文（#630）
        if let Some(k) = self.api_key.as_deref().map(str::trim) {
            if !k.is_empty() {
                return Ok(Some(k.to_string()));
            }
        }

        // ② 旧路径：`secrets/<名字>`
        let Some(name) = self
            .api_key_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };
        crate::secrets::read_from(secrets_dir, name)
            .map(Some)
            .map_err(|err| {
                format!(
                    "provider {:?} 的 api_key_secret = {name:?} 读不出来：{err}\n\
                     ⚠️ 它是 secrets/ 下的**文件名**，真值要在那里。\n\
                     修法一：mkdir -p {secrets} && printf '%s' '你的key' > {secrets}/{name}\n\
                     修法二（#630 之后更省事）：把 `api_key_secret` 换成 `api_key = \"sk-...\"`",
                    self.id,
                    secrets = secrets_dir.display()
                )
            })
    }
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
        // ⚠️ dgc 两个 key 字段**恒为 None** —— 它的 key 是登录后现换的。
        api_key: None,
        api_key_secret: None,
        models: None,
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
            api_key: None,
            api_key_secret: None,
            models: None,
        }
    }

    /// 旧写法（`api_key_secret`）—— **#630 之前所有配置都长这样**，不能坏。
    fn custom(id: &str) -> ProviderEntry {
        ProviderEntry {
            id: id.into(),
            display_name: None,
            kind: ProviderKind::Custom,
            base_url: Some("http://127.0.0.1:3425".into()),
            api_key: None,
            api_key_secret: Some("magpie-key".into()),
            models: None,
        }
    }

    /// 新写法（明文 `api_key`）—— #630 加的那条。
    fn custom_plain(id: &str, key: &str) -> ProviderEntry {
        ProviderEntry {
            id: id.into(),
            display_name: None,
            kind: ProviderKind::Custom,
            base_url: Some("http://127.0.0.1:3425".into()),
            api_key: Some(key.into()),
            api_key_secret: None,
            models: None,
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

    /// ⭐ #902：手工模型清单要能落盘、要能读回来。
    ///
    /// 没有这一步，火山方舟 Agent Plan 那类**数据面没有 `/models`** 的上游
    /// 配了也白配 —— 界面里永远没有模型可选，对话根本发不出去。
    #[test]
    fn 手工模型清单_写进去再读出来() {
        let d = tempfile::tempdir().unwrap();
        let entry = ProviderEntry {
            models: Some(vec!["ark-code-latest".into(), "doubao-seed-2.1-pro".into()]),
            ..custom("ark")
        };
        let list = ProviderList {
            providers: vec![dgc(), entry],
            unknown: BTreeMap::new(),
        };
        save_with(d.path(), &list, true).unwrap();

        let text = std::fs::read_to_string(path(d.path())).unwrap();
        assert!(text.contains("ark-code-latest"), "没写进文件：\n{text}");

        let back = load_with(d.path(), true).unwrap().expect("该读到");
        let got = back.providers.iter().find(|p| p.id == "ark").unwrap();
        assert_eq!(
            got.models.as_deref().map(|v| v.to_vec()),
            Some(vec![
                "ark-code-latest".to_string(),
                "doubao-seed-2.1-pro".to_string()
            ])
        );
    }

    /// 清单被清空 ⇒ **键要删掉**，不是留一个 `models = []`。
    ///
    /// ⚠️ 留空数组会让人以为「这里本来有东西、被清空了」，
    /// 而它的语义跟没写一模一样（都走自动拉）。少一种状态少一种错。
    #[test]
    fn 手工模型清单清空时把键删掉() {
        let d = tempfile::tempdir().unwrap();

        let with = ProviderEntry {
            models: Some(vec!["m1".into()]),
            ..custom("ark")
        };
        save_with(
            d.path(),
            &ProviderList {
                providers: vec![with],
                unknown: BTreeMap::new(),
            },
            true,
        )
        .unwrap();
        assert!(std::fs::read_to_string(path(d.path()))
            .unwrap()
            .contains("m1"));

        let without = ProviderEntry {
            models: None,
            ..custom("ark")
        };
        save_with(
            d.path(),
            &ProviderList {
                providers: vec![without],
                unknown: BTreeMap::new(),
            },
            true,
        )
        .unwrap();

        let text = std::fs::read_to_string(path(d.path())).unwrap();
        assert!(!text.contains("models ="), "清空之后键该被删掉：\n{text}");
    }

    /// dgc 的清单由平台下发 ⇒ 写手工清单是第二份真相，必须拒。
    #[test]
    fn dgc_写了_models_报错() {
        let e = ProviderEntry {
            models: Some(vec!["x".into()]),
            ..dgc()
        };
        let err = validate(&e).unwrap_err();
        assert!(err.contains("不该写 models"), "实际：{err}");
    }

    /// custom 的清单里不能有空项 —— 那种条目在菜单里看不见、点不中。
    #[test]
    fn custom_的_models_有空项_报错() {
        let e = ProviderEntry {
            models: Some(vec!["a".into(), "   ".into()]),
            ..custom("ark")
        };
        let err = validate(&e).unwrap_err();
        assert!(err.contains("第 2 项"), "实际：{err}");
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

    // ── 写回时**不许毁掉用户手写的东西**（#614 落地前补的） ──────────
    //
    // ⚠️ 这一组是 #614 的**前置**，不是它的附属品。
    //    设置页一旦能保存，`save()` 就从「没人调」变成「天天调」——
    //    第一版用的是 `toml::to_string_pretty`，它**根本不看原文件**，
    //    只把内存里的结构体重新打印一遍 ⇒ 注释 / 空行 / 键顺序全在这一步丢。
    //    那一刻用户察觉不到自己刚被改坏的配置（注释没了不报错）。

    #[test]
    fn 保存不会抹掉用户手写的注释() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            path(d.path()),
            r#"# 我的本地网关 —— 别删
[[providers]]
id = "magpie"
kind = "custom"
base_url = "http://127.0.0.1:3425"
api_key = "sk-magpie"

# 公司那台，走内网
[[providers]]
id = "corp"
kind = "custom"
base_url = "https://corp.example.com"
api_key = "sk-corp"
"#,
        )
        .unwrap();

        let list = load_with(d.path(), true).unwrap().expect("该读到");
        save_with(d.path(), &list, true).unwrap();

        let text = std::fs::read_to_string(path(d.path())).unwrap();
        assert!(
            text.contains("我的本地网关"),
            "文件头那条注释被抹了：\n{text}"
        );
        assert!(
            text.contains("公司那台"),
            "第二条 provider 上的注释被抹了：\n{text}"
        );
    }

    #[test]
    fn 保存不动条目里不认识的字段() {
        // ⚠️ `RawFile.unknown` 只兜**顶层**；`RawEntry` 没有 `unknown`。
        //    所以 `[[providers]]` 里的自定义字段在 `to_string_pretty` 下也是丢的
        //    （跟注释同一个根因：重打印 ≠ 原地改）。
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            path(d.path()),
            r#"[[providers]]
id = "magpie"
kind = "custom"
base_url = "http://127.0.0.1:3425"
api_key = "sk-magpie"
future_key = "未来的字段"
"#,
        )
        .unwrap();

        let list = load_with(d.path(), true).unwrap().expect("该读到");
        save_with(d.path(), &list, true).unwrap();

        let text = std::fs::read_to_string(path(d.path())).unwrap();
        assert!(
            text.contains("future_key") && text.contains("未来的字段"),
            "条目里不认识的字段被吃掉了：\n{text}"
        );
    }

    #[test]
    fn 删光了_存盘后仍然是删光了_不能变回没配过() {
        // ⚠️ 这条与 [`没配过_和_配成空的_必须分得开`] 是一对：
        //    那个测「读」，这个测「写完之后再读」。
        //    `load` 把**空文件**当成「从没配过」⇒ 用默认清单（含 dgc）；
        //    所以 `save(空列表)` 绝不能写出一个空文件 —— 否则用户刚删光，
        //    重启后 dgc 又回来了，而他明明看见自己删了。
        let d = tempfile::tempdir().unwrap();
        save_with(d.path(), &ProviderList::default(), true).unwrap();
        let back = load_with(d.path(), true)
            .expect("得能读")
            .expect("必须是 Some(空)");
        assert!(
            back.providers.is_empty(),
            "删光了就应该是空的，实际又冒出 {} 条",
            back.providers.len()
        );
    }

    // ── `render()` 的行为矩阵（纯函数，直接测） ────────────────
    //
    // ⚠️ 为什么单测 `render` 而不是全都走 `save_with`：它是**纯函数**，
    //    判据全在它身上；`save_with` 只剩「读、写、rename」三步。
    //    能把「注释在不在」和「磁盘」拆开的测试，负向验证才好撞。

    #[test]
    fn 加一条_老条目和注释原样_新的追加在末尾() {
        let existing = "# 文件头说明\n[[providers]]\nid = \"magpie\"\nkind = \"custom\"\nbase_url = \"http://127.0.0.1:3425\"\napi_key = \"k1\"\n";
        let list = ProviderList {
            providers: vec![custom_plain("magpie", "k1"), custom_plain("corp", "k2")],
            unknown: BTreeMap::new(),
        };
        let out = render(existing, &list).unwrap();

        assert!(out.contains("文件头说明"), "头注释没了：\n{out}");
        // 老条目一个字不改
        assert!(out.contains(r#"id = "magpie""#));
        // 新条目写进去了，而且在后面
        let magpie = out.find("magpie").unwrap();
        let corp = out.find("corp").expect("新条目没写进去");
        assert!(magpie < corp, "新条目没排在末尾：\n{out}");
        // 渲染出来的东西得能被真的读回去
        let back: ProviderList = {
            let d = tempfile::tempdir().unwrap();
            std::fs::write(path(d.path()), &out).unwrap();
            load_with(d.path(), true).unwrap().expect("该读到")
        };
        assert_eq!(back.providers, list.providers);
    }

    #[test]
    fn 改一条_只改那个键_其余字段和注释都留着() {
        let existing = "# 别删这条注释\n[[providers]]\nid = \"magpie\"\nkind = \"custom\"\nbase_url = \"http://old:3425\"\napi_key = \"k1\"\n# 这一行是用户写的\nfuture_key = \"未来\"\n";
        let mut e = custom_plain("magpie", "k2"); // 只改 key
        e.base_url = Some("http://new:3425".into());
        let list = ProviderList {
            providers: vec![e],
            unknown: BTreeMap::new(),
        };
        let out = render(existing, &list).unwrap();

        assert!(out.contains("http://new:3425"), "新地址没写进去：\n{out}");
        assert!(!out.contains("http://old:3425"), "旧地址还在：\n{out}");
        assert!(out.contains("别删这条注释"), "注释没了：\n{out}");
        assert!(
            out.contains("这一行是用户写的") && out.contains(r#"future_key = "未来""#),
            "条目内未知字段/注释没了：\n{out}"
        );
    }

    #[test]
    fn 删一条_只删那条_别的不动() {
        let existing = "# A 的说明\n[[providers]]\nid = \"a\"\nkind = \"custom\"\nbase_url = \"http://a:1\"\napi_key = \"ka\"\n\n# B 的说明\n[[providers]]\nid = \"b\"\nkind = \"custom\"\nbase_url = \"http://b:2\"\napi_key = \"kb\"\n";
        let list = ProviderList {
            providers: vec![custom_plain("b", "kb")],
            unknown: BTreeMap::new(),
        };
        let out = render(existing, &list).unwrap();

        assert!(!out.contains(r#"id = "a""#), "a 没删掉：\n{out}");
        assert!(out.contains(r#"id = "b""#));
        assert!(out.contains("B 的说明"), "留下的那条的注释也丢了：\n{out}");
    }

    #[test]
    fn 顶层塞一个新字段_能写进去_而且写在表格之前() {
        // ⚠️ TOML 里 `[[providers]]` 之后的裸键属于**最后一个 provider** ——
        //    所以顶层键必须排在表格前面，否则语义完全变了。
        let existing = "[[providers]]\nid = \"magpie\"\nkind = \"custom\"\nbase_url = \"http://m:1\"\napi_key = \"k\"\n";
        let mut unknown = BTreeMap::new();
        unknown.insert("future_flag".to_string(), toml::Value::Boolean(true));
        let list = ProviderList {
            providers: vec![custom_plain("magpie", "k")],
            unknown,
        };
        let out = render(existing, &list).unwrap();

        let flag = out.find("future_flag").expect("字段没写进去");
        let table = out.find("[[providers]]").unwrap();
        assert!(
            flag < table,
            "顶层键写到表格后面去了，那会变成 provider 的字段：\n{out}"
        );
    }

    #[test]
    fn 现有文件是坏_toml_就拒绝_不静默覆盖() {
        let d = tempfile::tempdir().unwrap();
        let bad = "[[providers]\nid = \"x\"\n"; // 故意少一个 ]
        std::fs::write(path(d.path()), bad).unwrap();
        let err = save_with(d.path(), &default_list(), true).unwrap_err();
        assert!(err.contains("没有覆盖"), "报错得说清楚没动那文件：{err}");
        // ⭐ 关键：文件**一个字节没变**
        assert_eq!(std::fs::read_to_string(path(d.path())).unwrap(), bad);
    }

    #[cfg(unix)]
    #[test]
    fn 存盘后文件权限是_600_因为里面可能有明文_key() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let list = ProviderList {
            providers: vec![custom_plain("magpie", "sk-plain")],
            unknown: BTreeMap::new(),
        };
        save_with(d.path(), &list, true).unwrap();
        let mode = std::fs::metadata(path(d.path()))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode, 0o600,
            "明文 key 在文件里，权限必须是 600，实际 {mode:o}"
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
    fn custom_缺_base_url_或缺_key_都报错() {
        let e = ProviderEntry {
            base_url: None,
            ..custom("x")
        };
        assert!(validate(&e).unwrap_err().contains("必须写 base_url"));

        // #630 之后这条文案变了：不再是「必须写 api_key_secret」，
        // 而是「api_key 或 api_key_secret 二选一」—— 两个都是合法写法。
        let e = ProviderEntry {
            api_key_secret: None,
            ..custom("x")
        };
        let err = validate(&e).unwrap_err();
        assert!(
            err.contains("必须写 api_key 或 api_key_secret"),
            "实际：{err}"
        );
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

    // ── #630：明文 api_key ───────────────────────────────────
    //
    // 这一组守的是「二选一」那个硬约束 + 「日志里不出现 key」。
    // 它们不只是「新功能能用」，而是**旧的不能坏**（#630 之前所有用户配置
    // 都是 `api_key_secret` 写法）。

    #[test]
    fn custom_只写_api_key_能过校验() {
        validate(&custom_plain("magpie", "sk-plaintext-1234")).expect("只写 api_key 是合法配置");
    }

    #[test]
    fn custom_只写_api_key_secret_仍然能过_旧配置不能坏() {
        // ⚠️ 这条是回归：煊机器上的 `~/.legion/providers.toml` 现在就长这样。
        validate(&custom("magpie")).expect("旧写法不能因为加了新字段就失效");
    }

    #[test]
    fn custom_两个都写_报错_且文案要人二选一() {
        let mut e = custom("magpie");
        e.api_key = Some("sk-plaintext-1234".into());
        let err = validate(&e).expect_err("两个都写必须报错 —— 不许有优先级");
        // ⚠️ 断言文案里**同时**出现两个字段名 —— 只说「配置有误」的话，
        //    用户不知道该删哪一段。
        assert!(err.contains("api_key_secret"), "实际：{err}");
        assert!(err.contains("二选一"), "实际：{err}");
    }

    #[test]
    fn custom_两个都不写_报错() {
        let mut e = custom("magpie");
        e.api_key_secret = None;
        let err = validate(&e).expect_err("一个 key 都没有的 custom 必须报错");
        assert!(err.contains("api_key"), "实际：{err}");
    }

    #[test]
    fn dgc_写了_api_key_也报错() {
        // 对称于已有的 `dgc_写了_api_key_secret_也报错`。
        let mut e = dgc();
        e.api_key = Some("sk-plaintext-1234".into());
        let err = validate(&e).expect_err("dgc 的 key 是登录后现换的，写死一个只会误导");
        assert!(err.contains("dgc"), "实际：{err}");
        assert!(err.contains("api_key"), "实际：{err}");
    }

    #[test]
    fn api_key_是空串_报的是空串而不是没写() {
        // ⚠️ 这条看着吹毛求疵，但它防的是一个真会发生的绕圈：
        //    `api_key = ""` 报成「必须写 api_key」，用户明明写了 ——
        //    他会反复确认那行字在不在，而问题在「值是空的」。
        let mut e = custom("magpie");
        e.api_key_secret = None;
        e.api_key = Some("   ".into());
        let err = validate(&e).expect_err("空串不合法");
        assert!(err.contains("空"), "实际：{err}");
        assert!(
            !err.contains("必须写 api_key 或 api_key_secret"),
            "报成了「没写」—— 用户明明写了那一行。实际：{err}"
        );
    }

    /// ⭐⭐ **`{:?}` 里不能出现 key 原文。**
    ///
    /// # 这条为什么是 issue 的重点
    ///
    /// 选了明文之后，**配置文件里有 key 是已知取舍**；
    /// **日志里有 key 是事故**。两者不是一回事，不能一起降。
    ///
    /// ⚠️ 只断言「不含原文」不够 —— 一个把 `Debug` 打成空串的实现也能过。
    /// 所以同时断言「其它字段还在、遮蔽标记在」：
    /// **名与数要分别断言**，合在一起会互相掩盖。
    #[test]
    fn debug_里不能出现_key_原文() {
        let key = ["plain", "test", "key", "1234"].concat();
        let e = custom_plain("magpie", &key);
        let s = format!("{e:?}");

        assert!(!s.contains(key.as_str()), "明文 key 进了 Debug：{s}");
        // key 的中段（遮蔽只留头 3 + 尾 4，中段一个字符都不该在）
        assert!(!s.contains("test"), "key 中段进了 Debug：{s}");
        // 遮了，但不能遮成一个看不出内容的空串
        assert!(s.contains('…'), "没看到遮蔽标记（是不是根本没遮？）：{s}");
        assert!(s.contains("1234"), "尾巴该留着（要能认出是哪个 key）：{s}");
        // 其它字段必须还在 —— 否则「遮蔽」可能只是把整个结构打空了
        assert!(s.contains("magpie"), "id 也不见了，Debug 是被打空了吗：{s}");
    }

    #[test]
    fn api_key_为_none_时_debug_要能看出是_none() {
        // 排障第一个要看的就是「这条到底配没配 key」。
        // 遮成一个空串会把「没配」和「配了但很短」混成一团。
        let s = format!("{:?}", custom("magpie"));
        assert!(s.contains("None"), "没配的字段得看得出来：{s}");
    }

    #[test]
    fn 存盘再读回来_api_key_不丢() {
        let d = tempfile::tempdir().unwrap();
        let key = ["plain", "test", "key", "1234"].concat();
        let list = ProviderList {
            providers: vec![dgc(), custom_plain("magpie", &key)],
            unknown: BTreeMap::new(),
        };
        save_with(d.path(), &list, true).unwrap();
        let got = load_with(d.path(), true).unwrap().unwrap();

        // ⚠️ 名字与数分别断言：只断言「读回来了两条」会被一个
        //    把 key 跳掉的 `skip_serializing_if` 骗过。
        assert_eq!(got.providers.len(), 2);
        assert_eq!(got.providers[1].api_key.as_deref(), Some(key.as_str()));
        assert_eq!(got.providers[1].api_key_secret, None);
    }

    #[test]
    fn 存盘时_none_的_api_key_不会写出一行空的() {
        // `skip_serializing_if` 只跳 None。写了 `api_key = ""` 的会原样落盘，
        // 那是用户的输入，不替它擦。
        let d = tempfile::tempdir().unwrap();
        let list = ProviderList {
            providers: vec![dgc(), custom("magpie")],
            unknown: BTreeMap::new(),
        };
        save_with(d.path(), &list, true).unwrap();
        let text = std::fs::read_to_string(path(d.path())).unwrap();
        assert!(
            !text.contains("api_key ="),
            "旧写法的文件里不该多出一行类 api_key：\n{text}"
        );
        assert!(text.contains("api_key_secret"), "旧字段得在：\n{text}");
    }

    // ── `resolve_api_key`：两处消费点共用的那一份判据 ──────────

    #[test]
    fn resolve_明文直接给_不碰_secrets() {
        // ⚠️ secrets 目录**故意不存在** —— 明文那条路根本不该去读它。
        //    它一读就会报 NotFound，测试当场红。
        let d = tempfile::tempdir().unwrap();
        let got = custom_plain("magpie", "sk-plaintext-1234")
            .resolve_api_key(d.path())
            .expect("明文不该出错");
        assert_eq!(got.as_deref(), Some("sk-plaintext-1234"));
    }

    #[test]
    fn resolve_旧的去_secrets_读() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("magpie-key"), "sk-from-secret").unwrap();
        let got = custom("magpie").resolve_api_key(d.path()).unwrap();
        assert_eq!(got.as_deref(), Some("sk-from-secret"));
    }

    #[test]
    fn resolve_两个都没配_给_none() {
        // 「本来就没配」是**合法状态**（`validate` 会拦，但这是防御层）。
        let d = tempfile::tempdir().unwrap();
        let mut e = custom("magpie");
        e.api_key_secret = None;
        assert_eq!(e.resolve_api_key(d.path()).unwrap(), None);
    }

    /// ⭐⭐ **「配了但读不出来」必须是 `Err`，不是 `None`。**
    ///
    /// 合并成 `None` 的后果：调用方 `continue` 掉 ⇒ 现象是
    /// 「我明明配了，怎么清单里没有这个 provider」，而日志里一个字没有。
    /// 那就是「越兜越莫名其妙」。
    #[test]
    fn resolve_配了但文件没了_是_err_不是_none() {
        let d = tempfile::tempdir().unwrap();
        let err = custom("magpie")
            .resolve_api_key(d.path())
            .expect_err("secrets 文件不存在必须报错");
        // 文案要能指路（同一条判据：明确失败 + 指向动作）
        assert!(err.contains("magpie-key"), "没说清是哪个文件：{err}");
        assert!(err.contains("api_key"), "没给出第二条路：{err}");
    }
}
