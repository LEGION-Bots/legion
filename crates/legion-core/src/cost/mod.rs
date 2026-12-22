//! ⭐ **token 费用估算**（#1720）—— 模型名 + input / 缓存命中 / output token → USD 估算。
//!
//! ## 它回答什么
//!
//! 「这次调用大概花了多少钱？」——采集到 usage 之后，**显示侧**调这个模块算出来。
//! 算价是纯函数（[`estimate`]，不碰网络）；价表另有一层（内嵌快照 / 本地缓存 / 拉取）。
//!
//! ## 两条边界（都在这里收口，别在外面另拼一遍公式）
//!
//! ### 1. `input_tokens` 是**总输入**（含命中缓存的那部分）
//!
//! 跟 `ides_core::llm::Usage::prompt_tokens` 同一个口径。各家协议不一样：
//!
//! | 谁 | 原始字段 |
//! |---|---|
//! | OpenAI | `prompt_tokens`（`prompt_tokens_details.cached_tokens` 是它的**子集**） |
//! | Anthropic | `input_tokens` 与 `cache_read_input_tokens` **单列**（互不包含） |
//!
//! ⇒ 调用方只传语义：`input_tokens` = 总共输入了多少、`cached_tokens` = 其中命中多少。
//! 「未命中按 input 价、命中按 input_cached 价」这套拆法**只在本模块里有一份**。
//! 手里是 Anthropic 那种分列数的话：先相加得到总输入（`input + cache_read`），再传进来。
//!
//! ### 2. `cached_tokens: None` 是「不知道」，不是 0
//!
//! 跟 `usage_trace.rs` 同一个口径（`None` 的三层别压成一层）：
//!
//! | 传入 | 意思 | 本模块怎么算 |
//! |---|---|---|
//! | `Some(n)` | provider 明确说命中了 n | 命中那部分按 `input_cached` 价算 |
//! | `Some(0)` | 明确没命中 | 全按 input 正价 |
//! | `None` | provider 没说 | **按 0 命中算**（全按 input 正价）—— 是**偏高**的估算，打 [`CostEstimate::cached_unknown`] |
//!
//! ⛔ 未知模型不返回 0 价 ⇒ [`CostError::UnknownModel`]。
//!
//! ## 价表：拉得到就覆盖用最新的，拉不到就兜底
//!
//! 煊 2026-12-22 拍板。优先级一条链：**新鲜拉取 > 本地缓存 > 内嵌快照**。
//!
//! | 档 | 怎么来的 |
//! |---|---|
//! | 内嵌快照 | `snapshot.json` 用 `include_str!` 打进二进制 —— 断网 / 冷启动也**永远有得算** |
//! | 本地缓存 | `<data_root>/llm-prices-cache.json`（上次拉到的那份） |
//! | 新鲜拉取 | [`DEFAULT_URL`]（simonw/llm-prices 的 JSON API） |
//!
//! 每条结果都带 [`CostEstimate::price_source`] 与 [`CostEstimate::price_updated_at`] ——
//! **用兜底算出来的钱要能看出是旧价**，别让人以为就是最新价。
//!
//! ### 为什么要重试 + 完整性校验
//!
//! 2026-12-21 本机直连实测（国内、没挂梯子）：这个站 IPv4 全挂、IPv6 通但**会断流**——
//! 8 次里 5 次完整 35278B（4~14 秒），3 次在 12~31KB 处断掉。
//! ⇒ 单次成功率只有六成左右 ⇒ [`fetch_from`] 默认试 [`DEFAULT_ATTEMPTS`] 次；
//! 半截 body 直接 `serde_json` 解析失败（完整性校验靠它 + [`validate`] 的非空校验）。
//! ⚠️ **不要强制 `-4`** —— 那会把本来能通的那条路砍掉。
//!
//! ## 网关前缀（#1732）
//!
//! 网关会给出 `auto/deepseek-v4-pro`、`opencode-go/…`、`deepseek/deepseek-v4-flash` 这类带路由前缀的 id。
//! 查价时**原名精确优先**；原名查不到才把最后一个 `/` 之前的前缀剥掉再**精确**查一次
//! （见 [`strip_gateway`]）。只剥前缀 —— 不大小写、不相似/子串匹配；剥完还查不到仍是
//! [`CostError::UnknownModel`]。命中时 [`CostEstimate::aliased_from`] 留原始名可追溯。
//!
//! ⚠️ 名字里根本没有网关前缀（`deepseek-flash`）⇒ 不归一，原样查。
//! 「`deepseek-flash` 该算哪个价表 id」不是前缀问题，**代码不猜**（#1732 待拍）。
//!
//! ## 没建模的东西（有意）
//!
//! - **`cache_write` 分档**（Anthropic `5m`/`1h`、OpenAI `30m`/`12h`）：上游价表里有这些字段，
//!   但 legion 侧**还没有数据源**（`ides_core::llm::Usage` 没有 cache 写入 token 数），
//!   用哪一档也是 provider 侧的事 —— 先不建模（#1720 开放问题）。上游 JSON 里那两档字段
//!   留在 `snapshot.json` 里**不读**（serde 忽略未知字段）。
//! - **长上下文档位**（`-272k` / `-100k`）：上游把它们拆成了**独立的 id**
//!   （`gpt-5.2`、`gpt-5.2-272k`）—— 这里只按 id 精确查，不替调用方切档位。
//! - **汇率 / 人民币**：价表是 USD，只回 USD。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// 上游价表地址（simonw/llm-prices 的 JSON API）。
pub const DEFAULT_URL: &str = "https://www.llm-prices.com/current-v1.json";

/// 缓存多久算「新鲜」（秒）—— 24 小时。同 `model_catalog::TTL_SECS`。
pub const TTL_SECS: u64 = 24 * 60 * 60;

/// [`fetch_from`] 默认试几次。
///
/// ⚠️ 依据（2026-12-21 实测）：直连这个站成功率约六成（IPv6 通但会断流）。
/// 3 次 ≈ `1 - 0.4³ ≈ 94%`。不是拍的。
pub const DEFAULT_ATTEMPTS: usize = 3;

/// [`resolve`] 单次拉取的超时建议值。
///
/// 实测一次完整拉取 4~14 秒 —— 30 秒是给最慢那次留的余量。
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// 缓存文件名（落 `<data_root>/llm-prices-cache.json`）。
const FILE_NAME: &str = "llm-prices-cache.json";

/// 包内自带的价表快照 —— 拉不到、没缓存时的兜底。
const SNAPSHOT: &str = include_str!("snapshot.json");

// ── 类型 ──────────────────────────────────────────────────────────────

/// 这份价表是从哪一档来的（**三档要能分开说**）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PriceSource {
    /// 这次拉到的（最新）
    Fresh,
    /// 本地缓存（上次拉到的）
    Cache,
    /// 包内自带的快照（兜底）
    #[default]
    Embedded,
}

impl std::fmt::Display for PriceSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Fresh => "fresh",
            Self::Cache => "cache",
            Self::Embedded => "embedded",
        })
    }
}

/// 一个模型的价目（USD / 1M token）。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PriceEntry {
    /// 模型 id（上游的 `id` —— 查表就按它，精确匹配）
    pub id: String,
    /// 厂商（上游的 `vendor`，只做展示用）
    #[serde(default)]
    pub vendor: String,
    /// 显示名（上游的 `name`，只做展示用）
    #[serde(default)]
    pub name: String,
    /// 输入价：USD / 1M token
    pub input: f64,
    /// 输出价：USD / 1M token
    pub output: f64,
    /// 缓存命中（cache read）的价：USD / 1M token。`None` = 上游没给这个模型的缓存价
    #[serde(default)]
    pub input_cached: Option<f64>,
}

/// 一份价表。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PriceTable {
    /// 上游价表日期（`updated_at`，形如 `2026-12-21`）—— **不是**拉取时刻
    pub updated_at: String,
    pub prices: Vec<PriceEntry>,
    /// 这份表落缓存的时刻（epoch 秒）。`None` = 没记录（内嵌快照 / 刚解析的上游 payload）
    #[serde(default)]
    pub fetched_at: Option<u64>,
    /// 来源。⚠️ **不进磁盘** —— 缓存文件里不写它；[`load_cache`] 读出来会设成
    /// [`PriceSource::Cache`]，[`parse_table`] 解析出来是默认值 [`PriceSource::Embedded`]
    /// （调用方自己设对）。
    #[serde(skip)]
    pub source: PriceSource,
}

impl PriceTable {
    /// 新鲜吗（`fetched_at` 在 [`TTL_SECS`] 内）。没记录（内嵌快照）永远不算新鲜。
    pub fn is_fresh(&self, now: u64) -> bool {
        match self.fetched_at {
            Some(t) => now.saturating_sub(t) < TTL_SECS,
            None => false,
        }
    }

    /// 按模型 id 找价目（**精确匹配**，两头空白先 `trim`）。
    ///
    /// ⚠️ 不猜别名、不切档位（见模块头「没建模的东西」）。网关前缀由 [`estimate`] 在
    /// 这里查不到时再做一步剥前缀（[`strip_gateway`]）—— `lookup` 本身只认字面。
    /// 上游有重复 id（`grok-4-fast` 出现两条、价格相同）⇒ 取第一条。
    pub fn lookup(&self, model: &str) -> Option<&PriceEntry> {
        let id = model.trim();
        if id.is_empty() {
            return None;
        }
        self.prices.iter().find(|p| p.id == id)
    }

    /// 价表里有几条。
    pub fn len(&self) -> usize {
        self.prices.len()
    }

    /// 空价表？（`validate` 已经拒了空表 —— 这个是配 `len` 用的）
    pub fn is_empty(&self) -> bool {
        self.prices.is_empty()
    }
}

/// 一次调用的用量 —— **语义口径**（不是某家的原始字段名）。
///
/// ⚠️ `input_tokens` 是**总输入**（含命中缓存的那部分），跟
/// `ides_core::llm::Usage::prompt_tokens` 同口径。见模块头 §两条边界。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageTokens {
    /// 总输入 token（未命中 + 命中）
    pub input_tokens: u64,
    /// 其中命中前缀缓存（cache read）的那部分。`None` = provider 没说（**不是 0**）
    pub cached_tokens: Option<u64>,
    /// 输出 token
    pub output_tokens: u64,
}

/// 算价失败的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CostError {
    /// 价表里没有这个模型 ⇒ **不返回 0 价**（0 比报错更容易被当成真的）
    UnknownModel { model: String },
    /// `cached_tokens > input_tokens` —— 用量数据自己对不上（不替调用方 clamp）
    CachedExceedsInput {
        input_tokens: u64,
        cached_tokens: u64,
    },
}

impl std::fmt::Display for CostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownModel { model } => {
                write!(f, "价表里没有模型 {model:?}（不返回 0 价）")
            }
            Self::CachedExceedsInput {
                input_tokens,
                cached_tokens,
            } => write!(
                f,
                "cached_tokens={cached_tokens} 大于 input_tokens={input_tokens} —— 用量数据对不上"
            ),
        }
    }
}

impl std::error::Error for CostError {}

/// 一次估算的结果（USD）。
#[derive(Debug, Clone, PartialEq)]
pub struct CostEstimate {
    /// 命中的价目 id（价表里的规范写法 —— 剥过网关前缀就是剥完的那个）
    pub model: String,
    /// ⭐ 原名带网关前缀、剥掉后才命中价表时的**原始名**（如 `auto/deepseek-v4-pro`）；
    /// 原名直接命中 ⇒ `None`。对账时要能看出这一条是按别名算的（#1732）。
    pub aliased_from: Option<String>,
    /// 按 input 正价计费的 token（= 总输入 − 命中）
    pub uncached_input_tokens: u64,
    /// 按缓存价计费的 token（`cached_tokens` 为 `None` 时这里是 0）
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    /// 未命中输入的价钱
    pub input_usd: f64,
    /// 命中缓存的价钱（没有缓存价时按 input 正价算，见 `cached_price_missing`）
    pub cached_input_usd: f64,
    /// 输出的价钱
    pub output_usd: f64,
    /// 合计
    pub total_usd: f64,
    /// `cached_tokens` 没给（`None`）⇒ 全按 input 正价算的，是**偏高**的估算
    pub cached_unknown: bool,
    /// 给了 `cached_tokens > 0`，但价表里这个模型没有 `input_cached` ⇒ 那部分按 input 正价算
    pub cached_price_missing: bool,
    /// 这份价表是哪一档来的
    pub price_source: PriceSource,
    /// 价表的日期（上游 `updated_at`）
    pub price_updated_at: String,
}

/// [`resolve`] 的结果。
#[derive(Debug, Clone)]
pub struct Resolved {
    /// 最终用的价表（`table.source` 说明是哪一档）
    pub table: PriceTable,
    /// 这次**试过拉但失败了**的原因；`None` = 没拉（缓存还新鲜）或拉成功了
    ///
    /// ⚠️ 不能省：界面 / 日志靠它说清「为什么用的是旧价」。
    pub fetch_error: Option<String>,
}

// ── 算价（纯函数）────────────────────────────────────────────────────

/// token 数 × 每百万 token 的美元单价。
fn per_million(tokens: u64, usd_per_million: f64) -> f64 {
    tokens as f64 * usd_per_million / 1_000_000.0
}

/// 剥掉网关 / 路由前缀：`auto/deepseek-v4-pro` → `deepseek-v4-pro`（#1732）。
///
/// 只认**最后一个** `/` 之后那一段 —— `opencode-go/…` 这种多段前缀也一次剥到只剩模型名。
/// 没有 `/`、`/` 后面是空的、剥完跟原名一样 ⇒ `None`（没剥出东西）。
///
/// ⚠️ 这里只做「剥前缀」这一件事：
/// - **不**大小写归一（`Alpha` ≠ `alpha`）
/// - **不**做相似 / 子串 / 版本号归一（`v4.1-flash` 不会变 `v4-flash`）
/// - **不** trim 中间空白（调用方已 `trim` 两头）
///
/// 这些都属于「猜映射」，得有人拍板才能做（见模块头「网关前缀」）。
fn strip_gateway(id: &str) -> Option<&str> {
    let (_, tail) = id.rsplit_once('/')?;
    if tail.is_empty() || tail == id {
        return None;
    }
    Some(tail)
}

/// 算一次调用的估算费用。
///
/// 纯函数：**不发网络**、不读盘 —— 价表由调用方传进来（[`embedded`] / [`load`] /
/// [`resolve`] 都行）。
///
/// ## 怎么拆
///
/// ```text
/// 未命中输入 = input_tokens − cached_tokens         → × input 价
/// 命中缓存   = cached_tokens                        → × input_cached 价（没有就按 input 正价）
/// 输出       = output_tokens                        → × output 价
/// total      = 三者相加
/// ```
///
/// ⚠️ 未知模型 ⇒ [`CostError::UnknownModel`]；`cached_tokens > input_tokens` ⇒
/// [`CostError::CachedExceedsInput`]。
pub fn estimate(
    prices: &PriceTable,
    model: &str,
    usage: &UsageTokens,
) -> Result<CostEstimate, CostError> {
    let requested = model.trim();

    // 查价两步（#1732）：
    //   1. **原名精确**（trim 后）—— 原来就命中价表的路径一个字都不变
    //   2. 原名查不到，才剥掉网关前缀再**精确**查一次（不做近似匹配）
    //
    // ⚠️ 顺序不能反：价表里如果同时有 `vendor/x` 和 `x`（价可能不同），
    //    原名命中的必须用原名那份 —— 剥前缀是兜底，不是归一化后的唯一入口。
    let (entry, aliased_from) = match prices.lookup(requested) {
        Some(e) => (e, None),
        None => match strip_gateway(requested).and_then(|id| prices.lookup(id)) {
            Some(e) => (e, Some(requested.to_string())),
            None => {
                return Err(CostError::UnknownModel {
                    model: requested.to_string(),
                })
            }
        },
    };

    // cached 的三态（同 usage_trace 的口径）：
    //   Some(n) → 就是它；Some(0) → 明确没命中；None → 「不知道」⇒ 按 0 命中算 + 打标记
    let (cached_input_tokens, cached_unknown) = match usage.cached_tokens {
        Some(c) if c > usage.input_tokens => {
            return Err(CostError::CachedExceedsInput {
                input_tokens: usage.input_tokens,
                cached_tokens: c,
            });
        }
        Some(c) => (c, false),
        None => (0, true),
    };

    let uncached_input_tokens = usage.input_tokens - cached_input_tokens;

    // 价表没给这个模型的 input_cached ⇒ 命中那部分按 input 正价算 + 打标记
    let cached_price_missing = cached_input_tokens > 0 && entry.input_cached.is_none();
    let cached_price = entry.input_cached.unwrap_or(entry.input);

    let input_usd = per_million(uncached_input_tokens, entry.input);
    let cached_input_usd = per_million(cached_input_tokens, cached_price);
    let output_usd = per_million(usage.output_tokens, entry.output);
    let total_usd = input_usd + cached_input_usd + output_usd;

    Ok(CostEstimate {
        model: entry.id.clone(),
        aliased_from,
        uncached_input_tokens,
        cached_input_tokens,
        output_tokens: usage.output_tokens,
        input_usd,
        cached_input_usd,
        output_usd,
        total_usd,
        cached_unknown,
        cached_price_missing,
        price_source: prices.source,
        price_updated_at: prices.updated_at.clone(),
    })
}

// ── 内嵌快照 ──────────────────────────────────────────────────────────

/// 包内自带的价表快照（已解析）。进程内只解析一次。
///
/// 这份是**兜底**：拉不到网络、还没有缓存时也永远有得算。
/// `source` 是 [`PriceSource::Embedded`]，`fetched_at` 是 `None`。
pub fn embedded() -> &'static PriceTable {
    static EMBEDDED: OnceLock<PriceTable> = OnceLock::new();
    EMBEDDED.get_or_init(|| {
        parse_table(SNAPSHOT).expect("内嵌价表快照 snapshot.json 必须是合法的价表 JSON")
    })
}

// ── 解析 / 校验 ───────────────────────────────────────────────────────

/// 解析上游 payload（`{"updated_at": "...", "prices": [...]}`）并校验。
///
/// ⚠️ 只解析，不设 `source`（解析出来是默认值 `Embedded` —— 来源由调用方设对）。
pub fn parse_table(json: &str) -> Result<PriceTable, String> {
    let table: PriceTable =
        serde_json::from_str(json).map_err(|e| format!("价表 JSON 解析失败：{e}"))?;
    validate(&table)?;
    Ok(table)
}

/// 完整性校验 —— 一份「看起来能解析、其实是空的 / 坏的」数据不能收。
///
/// - `updated_at` 不能空（不知道哪天的价表 = 没法对账）
/// - `prices` 不能空（空表算什么都查不到）
/// - 每条的价格必须是有限非负数（`serde_json` 会拒 NaN / Infinity，这里堵负数）
fn validate(t: &PriceTable) -> Result<(), String> {
    if t.updated_at.trim().is_empty() {
        return Err("价表里 updated_at 是空的 —— 不能确认这份表是哪天的".to_string());
    }
    if t.prices.is_empty() {
        return Err("价表里一条价格都没有 —— 空表不收".to_string());
    }
    for p in &t.prices {
        if p.id.trim().is_empty() {
            return Err("价表里有一条没有 id 的条目".to_string());
        }
        for (field, value) in [("input", p.input), ("output", p.output)] {
            if !value.is_finite() || value < 0.0 {
                return Err(format!("模型 {:?} 的 {field} 价不合法：{value}", p.id));
            }
        }
        if let Some(c) = p.input_cached {
            if !c.is_finite() || c < 0.0 {
                return Err(format!("模型 {:?} 的 input_cached 价不合法：{c}", p.id));
            }
        }
    }
    Ok(())
}

// ── 缓存读写 ──────────────────────────────────────────────────────────

/// 缓存文件路径：`<data_root>/llm-prices-cache.json`。
pub fn path(data_root: &Path) -> PathBuf {
    data_root.join(FILE_NAME)
}

/// 读缓存。
///
/// - `Ok(None)` —— 没有缓存文件（从没拉过）
/// - `Err(e)` —— 文件坏了 / 读不了 / 内容不完整
///
/// ⚠️ **坏缓存不该让启动失败** —— 调用方拿到 `Err` 应当当成「没有」，退回内嵌快照。
/// 缓存是**加速器**，不是事实源（同 `model_catalog::load_cache` 的判据）。
pub fn load_cache(data_root: &Path) -> Result<Option<PriceTable>, String> {
    let p = path(data_root);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读 {} 失败：{e}", p.display())),
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    let mut table: PriceTable = serde_json::from_str(&text)
        .map_err(|e| format!("{} 不是合法价表 JSON：{e}", p.display()))?;
    validate(&table).map_err(|e| format!("{} 里的价表不完整：{e}", p.display()))?;
    table.source = PriceSource::Cache;
    Ok(Some(table))
}

/// 写缓存（**原子写**：`.tmp` → rename）。
///
/// 写到一半被杀 ⇒ 下次读到半截 JSON ⇒ 整份价表丢（同 `model_catalog::save_cache`）。
pub fn save_cache(data_root: &Path, table: &PriceTable) -> Result<(), String> {
    let p = path(data_root);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建 {} 失败：{e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(table).map_err(|e| format!("序列化失败：{e}"))?;

    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("替换 {} 失败：{e}", p.display()))?;
    Ok(())
}

/// 离线取一份价表：**本地缓存（不管新不新）→ 内嵌快照**。**不碰网络**。
///
/// 缓存读不了（坏文件 / 权限）⇒ 也退回内嵌快照。
pub fn load(data_root: &Path) -> PriceTable {
    match load_cache(data_root) {
        Ok(Some(t)) => t,
        Ok(None) => embedded().clone(),
        Err(e) => {
            tracing::warn!("价表缓存读不了，退回内嵌快照：{e}");
            embedded().clone()
        }
    }
}

// ── 拉取 ──────────────────────────────────────────────────────────────

/// 拉一次价表（**带重试**）。
///
/// 重试 [`attempts`] 次，任何一次成功就返回（`source = Fresh`、`fetched_at = 现在`）。
/// 每次都失败 ⇒ `Err`，里面带**最后一次**的失败原因。
///
/// ⚠️ **不要强制 IPv4**（2026-12-21 实测那条路全挂，IPv6 才通）。
/// ⚠️ 半截 body 会在 `parse_table` 那步炸（JSON 解析失败）⇒ 也会重试。
pub fn fetch_from(url: &str, timeout: Duration, attempts: usize) -> Result<PriceTable, String> {
    let attempts = attempts.max(1);

    // 跟 `model_catalog` 一样的 UA 写法（网关上一眼分出是哪个出口）
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .user_agent(format!("{} (cost)", crate::USER_AGENT))
        .build()
        .into();

    let mut last_err = String::new();
    for _ in 0..attempts {
        match fetch_once(&agent, url) {
            Ok(mut table) => {
                table.source = PriceSource::Fresh;
                table.fetched_at = Some(crate::model_catalog::now_secs());
                return Ok(table);
            }
            Err(e) => last_err = e,
        }
    }
    Err(format!("拉了 {attempts} 次都失败：{last_err}"))
}

fn fetch_once(agent: &ureq::Agent, url: &str) -> Result<PriceTable, String> {
    let mut res = agent
        .get(url)
        .header("Accept", "application/json")
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(code) => format!("{url} 回了 {code}"),
            other => format!("{url} 请求失败：{other}"),
        })?;

    let body = res
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("读 {url} 的响应失败：{e}"))?;

    parse_table(&body)
}

// ── 三档合起来 ────────────────────────────────────────────────────────

/// 按 **新鲜拉取 > 本地缓存 > 内嵌快照** 取一份价表（煊 2026-12-22 拍板）。
///
/// 1. 缓存还在 TTL 内 ⇒ 直接用缓存（**一个请求也不发**）
/// 2. 缓存过期 / 没有 ⇒ 拉一次（重试 [`attempts`] 次）；成功 ⇒ 覆盖写缓存 → `Fresh`
/// 3. 拉失败 ⇒ 旧缓存（不管多旧）→ 没有缓存就内嵌快照；`fetch_error` 带失败原因
///
/// ⚠️ 拉到了但**没写进缓存** ⇒ 这次照样用新的（只是下次还得再拉）——
/// 记一条 warn，不算 `fetch_error`。
pub fn resolve(data_root: &Path, url: &str, timeout: Duration, attempts: usize) -> Resolved {
    let now = crate::model_catalog::now_secs();

    // ① 缓存还新鲜 ⇒ 直接用
    match load_cache(data_root) {
        Ok(Some(cached)) if cached.is_fresh(now) => {
            return Resolved {
                table: cached,
                fetch_error: None,
            };
        }
        Ok(Some(_)) => {} // 过期了 ⇒ 往下拉
        Ok(None) => {}    // 没缓存 ⇒ 往下拉
        Err(e) => {
            // ⚠️ 坏缓存当「没有」处理（不当成「有缓存」也不让启动失败）
            tracing::warn!("价表缓存读不了（当成没有）：{e}");
        }
    }

    // ② 拉一次
    match fetch_from(url, timeout, attempts) {
        Ok(fresh) => {
            if let Err(e) = save_cache(data_root, &fresh) {
                tracing::warn!("价表拉到了但没写进缓存：{e}");
            }
            Resolved {
                table: fresh,
                fetch_error: None,
            }
        }
        // ③ 拉不到 ⇒ 旧缓存 → 内嵌兜底
        Err(e) => Resolved {
            table: load(data_root),
            fetch_error: Some(e),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestDir;

    /// 小价表 —— 数字随手挑的，算起来好对。
    ///
    /// | 模型 | input | output | input_cached |
    /// |---|---|---|---|
    /// | `alpha` | 2.0 | 10.0 | 0.2 |
    /// | `beta`  | 1.0 | 4.0  | `null`（没有缓存价） |
    fn table() -> PriceTable {
        PriceTable {
            updated_at: "2026-12-21".to_string(),
            prices: vec![
                PriceEntry {
                    id: "alpha".to_string(),
                    vendor: "acme".to_string(),
                    name: "Alpha".to_string(),
                    input: 2.0,
                    output: 10.0,
                    input_cached: Some(0.2),
                },
                PriceEntry {
                    id: "beta".to_string(),
                    vendor: "acme".to_string(),
                    name: "Beta".to_string(),
                    input: 1.0,
                    output: 4.0,
                    input_cached: None,
                },
            ],
            fetched_at: None,
            source: PriceSource::Embedded,
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    // ── 算价 ──────────────────────────────────────────────────────────

    /// ⭐ 已知数手算对照。
    ///
    /// input = 1M（其中命中 200k）、output = 100k、alpha：
    /// - 未命中输入 800k × 2.0/1M = 1.6
    /// - 命中 200k × 0.2/1M = 0.04
    /// - 输出 100k × 10.0/1M = 1.0
    /// - 合计 = 2.64
    #[test]
    fn 已知数手算对照() {
        let u = UsageTokens {
            input_tokens: 1_000_000,
            cached_tokens: Some(200_000),
            output_tokens: 100_000,
        };
        let e = estimate(&table(), "alpha", &u).expect("该算得出来");

        assert_eq!(e.uncached_input_tokens, 800_000);
        assert_eq!(e.cached_input_tokens, 200_000);
        assert!(close(e.input_usd, 1.6), "input_usd = {}", e.input_usd);
        assert!(
            close(e.cached_input_usd, 0.04),
            "cached_input_usd = {}",
            e.cached_input_usd
        );
        assert!(close(e.output_usd, 1.0), "output_usd = {}", e.output_usd);
        assert!(close(e.total_usd, 2.64), "total_usd = {}", e.total_usd);

        assert!(!e.cached_unknown);
        assert!(!e.cached_price_missing);
        assert_eq!(e.price_source, PriceSource::Embedded);
        assert_eq!(e.price_updated_at, "2026-12-21");
    }

    /// ⭐ **缓存两口径归一化后等价**：Anthropic（分列）和 OpenAI（子集）
    /// 说的是同一笔用量，喂进本模块就该算出同一个数。
    ///
    /// 归一化在**边界**做（调用方按语义传）—— 模块里只有一份公式。
    #[test]
    fn 缓存两口径的等价样本算出同一个数() {
        // OpenAI 口径：prompt_tokens = 1M，其中 cached = 200k（子集）
        let openai = UsageTokens {
            input_tokens: 1_000_000,
            cached_tokens: Some(200_000),
            output_tokens: 100_000,
        };

        // Anthropic 口径：input_tokens（不含缓存）800k + cache_read 200k **单列** ⇒ 总输入 1M
        let anthropic = UsageTokens {
            input_tokens: 800_000 + 200_000,
            cached_tokens: Some(200_000),
            output_tokens: 100_000,
        };

        let a = estimate(&table(), "alpha", &openai).unwrap();
        let b = estimate(&table(), "alpha", &anthropic).unwrap();
        assert!(
            close(a.total_usd, b.total_usd),
            "两个口径算出来不一样：{} vs {}",
            a.total_usd,
            b.total_usd
        );
        assert!(close(a.total_usd, 2.64));
    }

    /// ⚠️ `cached_tokens: None` 是「不知道」⇒ 按 0 命中算（偏高）+ 打标记；
    /// `Some(0)` 是「明确没命中」⇒ 同样的钱但**不打标记**。两种要分得开。
    #[test]
    fn cached_的_不知道_和_明确零_要分开() {
        let unknown = UsageTokens {
            input_tokens: 1_000_000,
            cached_tokens: None,
            output_tokens: 0,
        };
        let zero = UsageTokens {
            input_tokens: 1_000_000,
            cached_tokens: Some(0),
            output_tokens: 0,
        };

        let a = estimate(&table(), "alpha", &unknown).unwrap();
        let b = estimate(&table(), "alpha", &zero).unwrap();

        assert!(a.cached_unknown, "None 必须打标记");
        assert!(!b.cached_unknown, "Some(0) 是明确的 —— 不打标记");
        assert_eq!(a.uncached_input_tokens, 1_000_000);
        assert_eq!(a.cached_input_tokens, 0);
        assert!(close(a.total_usd, 2.0), "全按 input 正价：{}", a.total_usd);
        assert!(close(a.total_usd, b.total_usd), "钱一样、标记不一样");
    }

    /// ⭐ 未知模型 ⇒ **报错**，不返回 0 价。
    #[test]
    fn 未知模型是_err_不是零元() {
        let u = UsageTokens {
            input_tokens: 1000,
            cached_tokens: None,
            output_tokens: 10,
        };
        let err = estimate(&table(), "no-such-model", &u).unwrap_err();
        assert_eq!(
            err,
            CostError::UnknownModel {
                model: "no-such-model".to_string()
            }
        );
        // 报错的文案里要带模型名（不然没法查）
        assert!(err.to_string().contains("no-such-model"));
    }

    // ── 网关前缀归一（#1732）────────────────────────────────────

    fn usage_1m() -> UsageTokens {
        UsageTokens {
            input_tokens: 1_000_000,
            cached_tokens: Some(0),
            output_tokens: 0,
        }
    }

    /// ⭐ 带网关前缀 ⇒ 剥掉后按**同一份价目**算，并在结果里留原始名。
    ///
    /// `auto/alpha` 和 `alpha` 必须是同一个钱、同一个规范 id，
    /// 但 `aliased_from` 能分出哪条是剥出来的。
    #[test]
    fn 网关前缀剥掉后命中同一份价目() {
        let direct = estimate(&table(), "alpha", &usage_1m()).unwrap();
        let aliased = estimate(&table(), "auto/alpha", &usage_1m()).unwrap();

        assert!(close(direct.total_usd, aliased.total_usd));
        assert_eq!(aliased.model, "alpha", "结果里的 id 是价表规范写法");
        assert_eq!(aliased.aliased_from.as_deref(), Some("auto/alpha"));
        assert_eq!(direct.aliased_from, None, "原名直接命中 ⇒ 不留痕");
    }

    /// 多段前缀也只剥到最后一个 `/` 之后那一段。
    #[test]
    fn 多段前缀剥到最后一个斜杠() {
        let e = estimate(&table(), "opencode-go/vendor/alpha", &usage_1m()).unwrap();
        assert_eq!(e.model, "alpha");
        assert_eq!(e.aliased_from.as_deref(), Some("opencode-go/vendor/alpha"));
    }

    /// ⚠️ **原名精确优先**：价表里同时有 `vendor/alpha` 和 `alpha` 时，
    /// 请求 `vendor/alpha` 必须用 `vendor/alpha` 那份价（不能剥成 `alpha` 的价）。
    #[test]
    fn 原名命中时不剥前缀() {
        let mut t = table();
        t.prices.push(PriceEntry {
            id: "vendor/alpha".to_string(),
            vendor: "acme".to_string(),
            name: "Alpha (vendor)".to_string(),
            input: 9.0,
            output: 90.0,
            input_cached: None,
        });

        let e = estimate(&t, "vendor/alpha", &usage_1m()).unwrap();
        assert_eq!(e.model, "vendor/alpha");
        assert_eq!(e.aliased_from, None, "原名命中 ⇒ 不算别名");
        assert!(close(e.total_usd, 9.0), "用的是 vendor/alpha 自己的价");
    }

    /// ⚠️ 负向：剥完还是查不到 ⇒ **照旧报错**，不模糊匹配、不兜底 0 元。
    #[test]
    fn 剥完查不到仍是_err_且报原名() {
        let u = usage_1m();

        // 前缀剥掉 = `no-such-model`，价表里没有
        let err = estimate(&table(), "auto/no-such-model", &u).unwrap_err();
        assert_eq!(
            err,
            CostError::UnknownModel {
                model: "auto/no-such-model".to_string()
            },
            "报错要带**原名**，不然不知道是哪个请求没算出来"
        );

        // 大小写不归一（`Alpha` ≠ `alpha`）
        assert!(estimate(&table(), "auto/Alpha", &u).is_err());
        // 子串 / 相似不匹配（`alpha-mini` 不会变 `alpha`）
        assert!(estimate(&table(), "alpha-mini", &u).is_err());
        // 只有前缀、没有模型名
        assert!(estimate(&table(), "auto/", &u).is_err());
        // 压根没前缀的名字（`deepseek-flash` 这类）原样查，不归一
        assert!(estimate(&table(), "deepseek-flash", &u).is_err());
    }

    /// `strip_gateway` 的形状判据（边界情况自己看）。
    #[test]
    fn strip_gateway_只剥前缀() {
        assert_eq!(strip_gateway("auto/alpha"), Some("alpha"));
        assert_eq!(strip_gateway("a/b/alpha"), Some("alpha"));
        assert_eq!(strip_gateway("alpha"), None, "没斜杠 ⇒ 不剥");
        assert_eq!(strip_gateway("auto/"), None, "剥完是空的 ⇒ 不算");
        assert_eq!(strip_gateway("/alpha"), Some("alpha"), "空前缀也可以剥");
    }

    /// ⚠️ `cached_tokens > input_tokens` ⇒ 报错，**不替调用方 clamp**。
    #[test]
    fn cached_大于_input_是_err() {
        let u = UsageTokens {
            input_tokens: 100,
            cached_tokens: Some(101),
            output_tokens: 0,
        };
        assert_eq!(
            estimate(&table(), "alpha", &u),
            Err(CostError::CachedExceedsInput {
                input_tokens: 100,
                cached_tokens: 101
            })
        );
    }

    /// 价表里这个模型**没有缓存价**（`input_cached: null`）⇒ 命中那部分按 input 正价算
    /// （偏高的估算）+ 打 `cached_price_missing` 标记。
    #[test]
    fn 没有缓存价的模型按正价算并打标记() {
        let u = UsageTokens {
            input_tokens: 1_000_000,
            cached_tokens: Some(400_000),
            output_tokens: 0,
        };
        let e = estimate(&table(), "beta", &u).expect("该算得出来");

        assert!(e.cached_price_missing);
        assert!(!e.cached_unknown);
        assert_eq!(e.cached_input_tokens, 400_000);
        // 全按 beta 的 input 正价 1.0：1M × 1.0/1M = 1.0
        assert!(close(e.total_usd, 1.0), "total_usd = {}", e.total_usd);
    }

    /// 零用量 ⇒ 0 元（这是**真的 0**，跟「不知道」不同）。
    #[test]
    fn 零用量算出来就是零() {
        let u = UsageTokens {
            input_tokens: 0,
            cached_tokens: Some(0),
            output_tokens: 0,
        };
        let e = estimate(&table(), "alpha", &u).unwrap();
        assert_eq!(e.total_usd, 0.0);
    }

    /// `lookup`：两头空白能容忍；空串 / 不认识的 id ⇒ None。
    #[test]
    fn lookup_精确匹配并_trim() {
        let t = table();
        assert_eq!(t.lookup(" alpha ").map(|p| p.id.as_str()), Some("alpha"));
        assert!(t.lookup("").is_none());
        assert!(t.lookup("   ").is_none());
        assert!(t.lookup("ALPHA").is_none(), "大小写不同就是不同 id");
        assert!(t.lookup("alp").is_none(), "不做前缀匹配");
    }

    // ── 解析 / 校验 ────────────────────────────────────────────────────

    #[test]
    fn 解析上游_payload_并忽略不认识的字段() {
        // 上游带 `cache_write` 这种还没建模的字段 ⇒ 忽略，不报错
        let json = r#"{
            "updated_at": "2026-12-21",
            "prices": [
                {"id": "x", "vendor": "acme", "name": "X", "input": 1.0, "output": 2.0,
                 "input_cached": 0.1, "cache_write": {"5m": 1.25, "1h": 2.0}}
            ]
        }"#;
        let t = parse_table(json).expect("该解析得出来");
        assert_eq!(t.updated_at, "2026-12-21");
        assert_eq!(t.prices.len(), 1);
        assert_eq!(t.prices[0].input_cached, Some(0.1));
    }

    #[test]
    fn 半截_json_解析失败() {
        let full = SNAPSHOT;
        let half = &full[..full.len() / 2];
        assert!(parse_table(half).is_err(), "截断的 body 必须报错");
    }

    #[test]
    fn 空价表或空日期不收() {
        let empty_prices = r#"{"updated_at": "2026-12-21", "prices": []}"#;
        assert!(parse_table(empty_prices).is_err());

        let empty_date = r#"{"updated_at": "", "prices": [
            {"id": "x", "input": 1.0, "output": 2.0, "input_cached": null}]}"#;
        assert!(parse_table(empty_date).is_err());

        let missing_output = r#"{"updated_at": "2026-12-21", "prices": [
            {"id": "x", "input": 1.0}]}"#;
        assert!(parse_table(missing_output).is_err(), "缺字段要报错");
    }

    #[test]
    fn 负价格不收() {
        let json = r#"{"updated_at": "2026-12-21", "prices": [
            {"id": "x", "input": -1.0, "output": 2.0, "input_cached": null}]}"#;
        assert!(parse_table(json).is_err());
    }

    // ── 内嵌快照 ──────────────────────────────────────────────────────

    #[test]
    fn 内嵌快照能解析_带模型_且标着_embedded() {
        let t = embedded();
        assert_eq!(t.source, PriceSource::Embedded);
        assert!(t.fetched_at.is_none(), "内嵌快照没有拉取时刻");
        assert!(!t.is_fresh(crate::model_catalog::now_secs()));
        assert!(!t.updated_at.trim().is_empty());
        assert!(t.len() > 100, "快照里只有 {} 条", t.len());

        // 至少得有一个认得的模型
        let p = t
            .lookup("claude-opus-4-5")
            .expect("快照里该有 claude-opus-4-5");
        assert!(p.input > 0.0 && p.output > 0.0);
    }

    /// ⭐ 内嵌快照端到端：gpt-5.2 在快照里是 input 1.75 / output 14 / input_cached 0.175。
    ///
    /// 1M 输入（命中 200k）+ 100k 输出：
    /// 0.8×1.75 + 0.2×0.175 + 0.1×14 = 1.4 + 0.035 + 1.4 = **2.835**。
    /// 这个数是用 python 直接读 snapshot.json 独立算过一遍的（2026-12-22）。
    /// ⚠️ 快照更新后这个数变了 ⇒ 这条会红 —— 正好逼人看一眼价改了没。
    #[test]
    fn 内嵌快照_gpt_5_2_手算对照() {
        let u = UsageTokens {
            input_tokens: 1_000_000,
            cached_tokens: Some(200_000),
            output_tokens: 100_000,
        };
        let e = estimate(embedded(), "gpt-5.2", &u).expect("快照里该有 gpt-5.2");
        assert!(close(e.input_usd, 1.4), "input_usd = {}", e.input_usd);
        assert!(
            close(e.cached_input_usd, 0.035),
            "cached_input_usd = {}",
            e.cached_input_usd
        );
        assert!(close(e.output_usd, 1.4), "output_usd = {}", e.output_usd);
        assert!(close(e.total_usd, 2.835), "total_usd = {}", e.total_usd);
        assert_eq!(e.price_source, PriceSource::Embedded);
        assert_eq!(e.price_updated_at, embedded().updated_at);
    }

    // ── 缓存读写 ──────────────────────────────────────────────────────

    #[test]
    fn 缓存读写_一字不差() {
        let dir = TestDir::new("cost-cache");
        let t = table();
        save_cache(&dir, &t).expect("该写得进去");

        let back = load_cache(&dir).expect("该读得回来").expect("该有");
        assert_eq!(back.updated_at, t.updated_at);
        assert_eq!(back.prices, t.prices);
        assert_eq!(back.source, PriceSource::Cache, "读缓存要标成 Cache");
    }

    #[test]
    fn 没有缓存文件时是_none_不是空表() {
        let dir = TestDir::new("cost-cache-none");
        assert_eq!(load_cache(&dir).unwrap(), None);
    }

    #[test]
    fn 坏缓存返回_err_而不是让启动失败() {
        let dir = TestDir::new("cost-cache-bad");
        std::fs::write(path(&dir), b"{ not json").unwrap();
        assert!(load_cache(&dir).is_err());
        // 坏缓存 ⇒ load 退回内嵌兜底（不 panic、不返回空表）
        assert_eq!(load(&dir).source, PriceSource::Embedded);
    }

    #[test]
    fn 原子写不留临时文件() {
        let dir = TestDir::new("cost-cache-atomic");
        save_cache(&dir, &table()).unwrap();
        let leftover = dir.join("llm-prices-cache.json.tmp");
        assert!(
            !leftover.exists(),
            "临时文件没删干净：{}",
            leftover.display()
        );
    }

    #[test]
    fn 缓存目录不存在时会自己建() {
        let dir = TestDir::new("cost-cache-nested");
        let nested = dir.join("sub").join("dir");
        save_cache(&nested, &table()).expect("该自己建目录");
        assert!(load_cache(&nested).unwrap().is_some());
    }

    // ── 拉取 + 三档优先级 ─────────────────────────────────────────────

    /// 一条合法的上游 payload（`updated_at` 跟 `table()` 区分开）。
    const GOOD_BODY: &str = r#"{"updated_at": "2099-01-01", "prices": [
        {"id": "alpha", "vendor": "acme", "name": "Alpha", "input": 2.0, "output": 10.0,
         "input_cached": 0.2}]}"#;

    /// 一个**监听但永远不通**的地址（取一个刚绑上又放掉的端口）。
    fn dead_url() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑端口");
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        format!("http://127.0.0.1:{port}/current-v1.json")
    }

    /// 新鲜的缓存 ⇒ `resolve` **一个请求也不发**（url 是不通的，能过就说明没发）。
    #[test]
    fn 缓存还新鲜时不去拉() {
        let dir = TestDir::new("cost-resolve-fresh");
        let mut cached = table();
        cached.fetched_at = Some(crate::model_catalog::now_secs());
        save_cache(&dir, &cached).unwrap();

        let r = resolve(&dir, &dead_url(), Duration::from_millis(300), 1);
        assert_eq!(r.table.source, PriceSource::Cache);
        assert!(
            r.fetch_error.is_none(),
            "该压根没发请求：{:?}",
            r.fetch_error
        );
    }

    /// 缓存过期 + 拉得到 ⇒ **覆盖用最新的**（Fresh），缓存文件也被更新。
    #[test]
    fn 缓存过期_拉到了就覆盖用最新的() {
        let dir = TestDir::new("cost-resolve-overwrite");
        let mut stale = table();
        stale.fetched_at = Some(1); // 很久以前
        save_cache(&dir, &stale).unwrap();

        let srv = crate::test_support::spawn_http(
            "200 OK",
            &[("Content-Type", "application/json")],
            GOOD_BODY,
        );

        let r = resolve(
            &dir,
            &format!("{}/current-v1.json", srv.base),
            Duration::from_secs(5),
            1,
        );
        assert_eq!(r.table.source, PriceSource::Fresh);
        assert_eq!(r.table.updated_at, "2099-01-01");
        assert!(r.fetch_error.is_none());

        // 缓存文件被覆盖成了新的
        let back = load_cache(&dir).unwrap().unwrap();
        assert_eq!(back.updated_at, "2099-01-01");
        assert!(back.fetched_at.is_some());
    }

    /// 缓存过期 + 拉不到 ⇒ 用**旧缓存**（不是内嵌），`fetch_error` 带原因。
    #[test]
    fn 拉不到时退回旧缓存() {
        let dir = TestDir::new("cost-resolve-stale");
        let mut stale = table();
        stale.fetched_at = Some(1);
        save_cache(&dir, &stale).unwrap();

        let r = resolve(&dir, &dead_url(), Duration::from_millis(300), 1);
        assert_eq!(r.table.source, PriceSource::Cache);
        assert!(r.table.updated_at != "2099-01-01");
        let err = r.fetch_error.expect("拉失败要有原因");
        assert!(err.contains("拉了"), "原因里要有失败信息：{err}");
    }

    /// 没缓存 + 拉不到 ⇒ 内嵌兜底。
    #[test]
    fn 没缓存又拉不到就用内嵌兜底() {
        let dir = TestDir::new("cost-resolve-embedded");
        let r = resolve(&dir, &dead_url(), Duration::from_millis(300), 1);
        assert_eq!(r.table.source, PriceSource::Embedded);
        assert!(r.fetch_error.is_some());
        assert_eq!(r.table.updated_at, embedded().updated_at);
    }

    /// 拉回来的是**半截 body / 空价表** ⇒ 当失败，退回兜底（不能把空表收下）。
    #[test]
    fn 拉回来的数据不完整时当失败处理() {
        let dir = TestDir::new("cost-resolve-partial");
        let srv = crate::test_support::spawn_http(
            "200 OK",
            &[("Content-Type", "application/json")],
            r#"{"updated_at": "2099-01-01", "prices": []}"#,
        );
        let r = resolve(
            &dir,
            &format!("{}/current-v1.json", srv.base),
            Duration::from_secs(5),
            1,
        );
        assert_eq!(r.table.source, PriceSource::Embedded);
        assert!(r.fetch_error.is_some(), "空价表不算成功");
        assert!(load_cache(&dir).unwrap().is_none(), "失败的不能写进缓存");
    }

    /// 起一个「前 `fail_first` 次回 500，之后回 200 + body」的假服务器。
    /// 返回端口 + 一共收到几单请求（验重试真的发生了）。
    fn flaky_server(
        fail_first: usize,
        body: &'static str,
    ) -> (u16, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑端口");
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits2 = Arc::clone(&hits);

        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { break };
                let n = hits2.fetch_add(1, Ordering::SeqCst) + 1;

                // 把请求头读干净（GET 没有 body）
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                loop {
                    match s.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(k) => {
                            buf.extend_from_slice(&chunk[..k]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }

                let (status, body) = if n <= fail_first {
                    ("500 Internal Server Error", "boom")
                } else {
                    ("200 OK", body)
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
                let _ = s.flush();
            }
        });

        (port, hits)
    }

    /// ⭐ 重试是真的在重试：前两次 500、第三次 200 ⇒ 最终成功，且一共打了 3 单。
    #[test]
    fn 重试_失败两次后第三次成功() {
        let (port, hits) = flaky_server(2, GOOD_BODY);
        let t = fetch_from(
            &format!("http://127.0.0.1:{port}/current-v1.json"),
            Duration::from_secs(5),
            3,
        )
        .expect("第三次该成功");

        assert_eq!(t.updated_at, "2099-01-01");
        assert_eq!(t.source, PriceSource::Fresh);
        assert!(t.fetched_at.is_some());
        assert_eq!(
            hits.load(std::sync::atomic::Ordering::SeqCst),
            3,
            "应当正好打了 3 单（重试 2 次后成功）"
        );
    }

    /// 全都失败 ⇒ 报错里要说清试了几次（不静默吞）。
    #[test]
    fn 全失败报错要说清楚试了几次() {
        let (port, hits) = flaky_server(99, GOOD_BODY);
        let err = fetch_from(
            &format!("http://127.0.0.1:{port}/current-v1.json"),
            Duration::from_secs(5),
            3,
        )
        .unwrap_err();
        assert!(err.contains("3 次"), "{err}");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    /// 上游回 404 ⇒ 报错里带状态码（不是一句糊的「请求失败」）。
    #[test]
    fn 非_200_把状态码带出来() {
        let srv = crate::test_support::spawn_http(
            "404 Not Found",
            &[("Content-Type", "application/json")],
            r#"{"error":"not found"}"#,
        );
        let err = fetch_from(
            &format!("{}/nope.json", srv.base),
            Duration::from_secs(5),
            1,
        )
        .unwrap_err();
        assert!(err.contains("404"), "{err}");
    }
}
