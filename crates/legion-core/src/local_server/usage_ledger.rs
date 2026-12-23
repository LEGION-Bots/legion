//! ⭐ **token 用量账本**（#1593）—— router 旁路采集 usage，按轮聚合 + 算价（#1720）。
//!
//! ## 为什么在 router 侧采（而不是 `IterDone.usage`）
//!
//! `IterDone.usage` 只有 token 数，**没有真模型名** —— agent 发给 router 的是逻辑名
//! （`adai`），真模型名只在 router 的 `rewrite_request_body` 里解析出来。
//! 价表按真模型 id 查（`cost::estimate`：源表 → 补充表 → 别名），拿逻辑名查必然 `UnknownModel`。
//! 而且 refine（记忆提炼）不走 `IterDone` —— 要在那边算账，只能从 router 看。
//!
//! ⇒ 账本**只有一个事实源**：router 转发时顺带把响应里的 `usage` 抄下来。
//!
//! ## 它不做什么
//!
//! - ⚠️ **不挡转发**：`feed` 是旁路，出错静默吞掉；首字节照旧逐块 flush。
//! - ⚠️ **不把价格写进记录**：记录只存 token 数；展示时按当前价表现算
//!   （`summarize` 里调 [`crate::cost::estimate`]）⇒ 价表更新可追溯重算。
//! - ⚠️ **`cached_tokens: None` 是「不知道」**，不是 0 —— 三层语义跟 `cost` 一致。
//!
//! ## 数据形状
//!
//! ```text
//! UsageRecord  ── 一次 LLM 请求一条（ts_ms / agent_tag / 真模型 / token 数）
//! TurnUsage    ── 一轮汇总（前端 footer 要显示的那个）
//! ```
//!
//! 落盘：`<data_root>/usage-ledger.jsonl`（append-only，一行一条）。重启后读回最近
//! [`KEEP_IN_MEMORY`] 条；写盘失败只告警，不影响采集与显示。

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use serde::{Deserialize, Serialize};

use crate::cost::{self, PriceTable, UsageTokens};

/// 落 `<data_root>/usage-ledger.jsonl`。
const FILE_NAME: &str = "usage-ledger.jsonl";

/// 进程内最多留多少条（够覆盖最近若干轮汇总；更老的查盘不管）。
const KEEP_IN_MEMORY: usize = 2000;

/// SSE 单行上限（防异常上游 / 大 delta 把内存打爆）。
const MAX_SSE_LINE_BYTES: usize = 64 * 1024;

/// 非流式响应体上限（超了就放弃解析，不影响转发）。
const MAX_NON_STREAM_BODY: usize = 4 * 1024 * 1024;

// ── 记录 ──────────────────────────────────────────────────────────────

/// 一次 LLM 请求的用量记录（**只有事实，没有价格**）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRecord {
    /// 响应结束时刻（epoch ms）—— 跟 `TurnStart` 的墙钟同一条时间线
    pub ts_ms: u64,
    /// 请求头上的 `x-ides-agent`（如 `legion/adai` / `legion/adai:refine`）
    pub agent_tag: String,
    /// router 解析出的 provider id
    pub provider_id: String,
    /// 请求体里的逻辑名（`adai` / `deepseek` 之类）
    pub logical_model: String,
    /// 真正发去上游的模型名（**价表按它查**）
    pub real_model: String,
    /// 总输入（含缓存命中）—— 同 `Usage::prompt_tokens` 口径
    pub input_tokens: u64,
    /// 其中命中缓存的部分；`None` = provider 没说
    pub cached_tokens: Option<u64>,
    /// 输出 token
    pub output_tokens: u64,
}

/// 一轮的用量汇总（前端 footer 显示的形状）。
///
/// ⚠️ `cached_tokens` / `total_usd` 都是 `Option`：
/// - `cached_tokens = None` ⇒ 这一轮里有一条记录 provider 没说 ⇒ **不知道**（不显示命中率）
/// - `total_usd = None` ⇒ 至少一个真模型价表里查不到 ⇒ **不填 0 价**
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<u64>,
    /// 这一轮里成功采到 usage 的请求数（iter 数）
    pub calls: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_usd: Option<f64>,
    /// 算价用的价表是哪一档（`fresh` / `cache` / `embedded`；命中补充表 ⇒ `supplement`）
    /// —— 给界面说清「旧价」/「自己补的价」
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_source: Option<String>,
    /// 价目日期（源表 `updated_at`；命中补充表 ⇒ 补充表 `updated_at`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_updated_at: Option<String>,
}

/// 侧栏底部用的总览（今日 token + 今日估算费用，USD）。
///
/// ⚠️ 跟 [`TurnUsage`] 一样**不把价格写进记录**：每次 [UsageLedger::stats] 现算，
/// 价表刷新后自然按新价重算。
/// ⚠️ 只看**本地日当天**（用户在乎今天用量，不展示历史累计）；过 0 点自然归零。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageStats {
    /// 今日输入 token（含缓存命中）
    pub today_input_tokens: u64,
    /// 今日输出 token
    pub today_output_tokens: u64,
    /// 今日 token 合计 = 输入 + 输出
    pub today_tokens: u64,
    /// 今日缓存命中 token；今天有任一记录 provider 没说 ⇒ `None`（**不是 0**）
    pub today_cached_tokens: Option<u64>,
    /// 今日成功采到 usage 的请求数
    pub today_calls: u32,
    /// 今日估算 USD；**今天无记录 = Some(0)**（真的 0）；**今天所有模型都查不到价 = None**
    pub today_usd: Option<f64>,
    /// 今日价表里查不到（或 token 对不上）的模型 —— 非空 ⇒ `today_usd` 只是下限
    pub unpriced_models: Vec<String>,
    /// 算价用的价表档位（第一个有价模型的来源；全无价 ⇒ None）
    pub price_source: Option<String>,
    /// 价目日期（同上）
    pub price_updated_at: Option<String>,
}

// ── 增量解析 ──────────────────────────────────────────────────────────

/// 从响应字节流里捞 `usage` 的探针。
///
/// - 流式（`text/event-stream`）：按行喂，只看 `data: {...}` 行；
///   协议约定最后一个 chunk `choices: []` 才带 `usage`（`include_usage` 生效时）。
/// - 非流式（`application/json`）：攒整份 body，`finish()` 时解顶层 `usage`。
///
/// ⚠️ **只取最后一次看到的非空 usage** —— 流式前面几片的 usage 一般是 `null`。
pub struct UsageProbe {
    stream: bool,
    pending: Vec<u8>,
    body: Vec<u8>,
    body_overflow: bool,
    usage: Option<UsageTokens>,
}

impl UsageProbe {
    /// 按上游响应的 `Content-Type` 决定走哪条解析路。
    pub fn new(content_type: &str) -> Self {
        let ct = content_type.to_ascii_lowercase();
        Self {
            stream: ct.contains("text/event-stream"),
            pending: Vec::new(),
            body: Vec::new(),
            body_overflow: false,
            usage: None,
        }
    }

    /// 喂一块响应体（**原样**，跟写给客户端的是同一片字节）。
    pub fn feed(&mut self, chunk: &[u8]) {
        if self.stream {
            self.feed_stream(chunk);
        } else if !self.body_overflow {
            if self.body.len() + chunk.len() > MAX_NON_STREAM_BODY {
                self.body_overflow = true;
                self.body.clear();
            } else {
                self.body.extend_from_slice(chunk);
            }
        }
    }

    fn feed_stream(&mut self, chunk: &[u8]) {
        self.pending.extend_from_slice(chunk);
        // 逐行切（`\n`）。最后一段没换行的留着等下一块。
        while let Some(pos) = self.pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=pos).collect();
            self.consume_line(&line);
        }
        // 半截行超长 ⇒ 放弃它（不积压内存）
        if self.pending.len() > MAX_SSE_LINE_BYTES {
            self.pending.clear();
        }
    }

    fn consume_line(&mut self, line: &[u8]) {
        let text = String::from_utf8_lossy(line);
        let text = text.trim();
        let Some(payload) = text.strip_prefix("data:") else {
            return;
        };
        let payload = payload.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) {
            if let Some(u) = usage_from_json(&v) {
                self.usage = Some(u);
            }
        }
    }

    /// 上游吐完了调一次（非流式在这里解 body）。
    pub fn finish(&mut self) {
        if self.stream {
            // 最后一行可能没有换行 —— 顺手处理掉
            if !self.pending.is_empty() {
                let line = std::mem::take(&mut self.pending);
                self.consume_line(&line);
            }
            return;
        }
        if self.body_overflow || self.body.is_empty() {
            return;
        }
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&self.body) {
            if let Some(u) = usage_from_json(&v) {
                self.usage = Some(u);
            }
        }
    }

    /// 采到的 usage（`None` = 整份响应里没有）。
    pub fn usage(&self) -> Option<UsageTokens> {
        self.usage
    }
}

/// 从一个 JSON 对象里取 `usage` → [`UsageTokens`]。
///
/// 主口径是 OpenAI（`prompt_tokens` / `completion_tokens` /
/// `prompt_tokens_details.cached_tokens`，跟 `ides-core::to_usage` 一致）；
/// 顺带兼容 Anthropic 的 `input_tokens` + `cache_read_input_tokens`（分列，要相加）。
fn usage_from_json(v: &serde_json::Value) -> Option<UsageTokens> {
    let u = v.get("usage")?;
    if !u.is_object() {
        return None;
    }

    let cache_read = u.get("cache_read_input_tokens").and_then(|x| x.as_u64());
    let cached = u
        .get("prompt_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(|x| x.as_u64())
        .or(cache_read);

    let (input_tokens, output_tokens) = match (
        u.get("prompt_tokens").and_then(|x| x.as_u64()),
        u.get("completion_tokens").and_then(|x| x.as_u64()),
    ) {
        (Some(p), Some(c)) => (p, c),
        (Some(p), None) => (p, u.get("output_tokens").and_then(|x| x.as_u64())?),
        _ => {
            // Anthropic 形状：input_tokens 不含 cache_read ⇒ 总输入要相加
            let i = u.get("input_tokens").and_then(|x| x.as_u64())?;
            let o = u.get("output_tokens").and_then(|x| x.as_u64())?;
            (i + cache_read.unwrap_or(0), o)
        }
    };

    Some(UsageTokens {
        input_tokens,
        cached_tokens: cached,
        output_tokens,
    })
}

// ── 账本 ──────────────────────────────────────────────────────────────

/// 进程级账本（`local_server::init` 时建一次）。
#[derive(Debug)]
pub struct UsageLedger {
    data_root: PathBuf,
    path: PathBuf,
    state: Mutex<LedgerState>,
    /// 当前价表（先读本地缓存 / 内嵌快照；后台 `refresh_prices` 替换成新鲜拉取）
    prices: RwLock<PriceTable>,
}

/// 内存里的账本状态：`records` 只留最近 [`KEEP_IN_MEMORY`] 条（够按轮 summarize）；
/// 按日汇总（`days`）**扫全文件建**，`record` 时增量更新 —— 不受那 2000 条上限影响。
#[derive(Debug, Default)]
struct LedgerState {
    records: Vec<UsageRecord>,
    /// 本地日零点 epoch ms → 当天（合计 + 按 `real_model` 分组的 token）
    days: BTreeMap<i64, DayAccum>,
}

/// 一个本地日的累加：合计给今日 token，分模型给今日估算价。
#[derive(Debug, Default)]
struct DayAccum {
    total: TokenAccum,
    /// `real_model` → 当天累加（只算当天，昨天/历史不混进今日估算）
    models: BTreeMap<String, TokenAccum>,
}

impl DayAccum {
    fn add(&mut self, rec: &UsageRecord) {
        self.total.add(rec);
        self.models
            .entry(rec.real_model.clone())
            .or_default()
            .add(rec);
    }
}

/// 一组记录的 token 累加（模型维度 / 日维度共用）。
///
/// `cached_tokens` 跟 `TurnUsage` 同语义：第一条决定初始值；
/// 之后有任一条 `None` ⇒ 整体 `None`（不知道，不冒充 0）。
#[derive(Debug, Clone, Default)]
struct TokenAccum {
    input_tokens: u64,
    output_tokens: u64,
    cached_tokens: Option<u64>,
    calls: u32,
}

impl TokenAccum {
    fn add(&mut self, rec: &UsageRecord) {
        self.input_tokens = self.input_tokens.saturating_add(rec.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(rec.output_tokens);
        if self.calls == 0 {
            self.cached_tokens = rec.cached_tokens;
        } else {
            self.cached_tokens = match (self.cached_tokens, rec.cached_tokens) {
                (Some(a), Some(b)) => Some(a.saturating_add(b)),
                _ => None,
            };
        }
        self.calls = self.calls.saturating_add(1);
    }

    fn tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }
}

impl LedgerState {
    fn accumulate(&mut self, rec: &UsageRecord) {
        if let Some(day) = local_day_start_ms(rec.ts_ms) {
            self.days.entry(day).or_default().add(rec);
        }
    }
}

/// `ts_ms` 所在**本地日**的零点 epoch ms。
///
/// ⚠️ 必须走 `Local`（复用 `domain::schedule::local_day_bounds`，跟闹钟同一个口径）；
/// 用 UTC 天数算会在 UTC+8 的凌晨把`今日`归错一天。
fn local_day_start_ms(ts_ms: u64) -> Option<i64> {
    let secs = i64::try_from(ts_ms / 1000).ok()?;
    crate::domain::schedule::local_day_bounds(secs).map(|(start, _)| start.saturating_mul(1000))
}

static GLOBAL: OnceLock<Arc<UsageLedger>> = OnceLock::new();

/// 壳注入的「账本/价表变了」通知器（core 不碰 tauri，所以只存一个回调）。
static CHANGE_NOTIFIER: OnceLock<Arc<dyn Fn() + Send + Sync>> = OnceLock::new();

/// 装一次变更通知器（宿主启动时调）。重复调用忽略 —— 跟 [`init_global`] 一样只装一次。
pub fn set_change_notifier(f: impl Fn() + Send + Sync + 'static) {
    let _ = CHANGE_NOTIFIER.set(Arc::new(f));
}

fn notify_changed() {
    if let Some(f) = CHANGE_NOTIFIER.get() {
        f();
    }
}

impl UsageLedger {
    /// 建一个账本（不碰网络 —— 价表先取本地缓存或内嵌快照）。
    pub fn new(data_root: &Path) -> Self {
        let path = data_root.join(FILE_NAME);
        let state = load_state(&path);
        let prices = cost::load_cache(data_root)
            .ok()
            .flatten()
            .unwrap_or_else(|| cost::embedded().clone());
        Self {
            data_root: data_root.to_path_buf(),
            path,
            state: Mutex::new(state),
            prices: RwLock::new(prices),
        }
    }

    /// 记一条请求（写内存 + append 盘）。
    ///
    /// ⚠️ 写盘失败只告警 —— 采集是旁路，不能影响主链路。
    pub fn record(&self, rec: UsageRecord) {
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.accumulate(&rec);
            st.records.push(rec.clone());
            if st.records.len() > KEEP_IN_MEMORY {
                let drop_n = st.records.len() - KEEP_IN_MEMORY;
                st.records.drain(..drop_n);
            }
        }
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            Ok(mut f) => {
                if let Ok(line) = serde_json::to_string(&rec) {
                    let _ = writeln!(f, "{line}");
                }
            }
            Err(e) => {
                eprintln!(
                    "[usage-ledger] ⚠️ 写 {} 失败（采集照常，只是没落盘）：{e}",
                    self.path.display()
                );
            }
        }
        // 侧栏摘要跟着新的一笔更新（壳注入后才会发事件；单测不装 ⇒ 空操作）。
        notify_changed();
    }

    /// 后台刷新价表（`cost::resolve`：新鲜 > 缓存 > 内嵌）。
    ///
    /// ⚠️ 可能拉 4~14 秒 —— 只适合在后台线程 / 启动后调，**别放请求路径里**。
    pub fn refresh_prices(&self) -> Option<String> {
        let r = cost::resolve(
            &self.data_root,
            cost::DEFAULT_URL,
            cost::DEFAULT_TIMEOUT,
            cost::DEFAULT_ATTEMPTS,
        );
        {
            let mut prices = self.prices.write().unwrap_or_else(|e| e.into_inner());
            *prices = r.table;
        }
        // 价表换了 ⇒ 今日估算要重算给界面看。
        notify_changed();
        r.fetch_error
    }

    /// 当前价表的一份快照（给测试 / 展示用）。
    pub fn prices(&self) -> PriceTable {
        self.prices
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// ⭐ 侧栏 footer 的总览：今日 token + 今日估算 USD（本地日，含 refine）。
    ///
    /// - 今日 = `ts_ms` 落在 `now_ms` 所在**本地日**的记录；过零点自然归零
    /// - 今日估算 = 当天按 `real_model` 分组后逐组调 [`cost::estimate`] 求和
    ///   （**昨天/历史不混进来**；账本全文件扫过的当天记录不受内存 2000 条上限影响）
    /// - 价表查不到 / token 对不上的模型进 `unpriced_models`；
    ///   有价的和进 `today_usd`，**全查不到 ⇒ `today_usd = None`**（不填 0）
    pub fn stats(&self, now_ms: u64) -> UsageStats {
        let today_key = local_day_start_ms(now_ms);
        let (today, models) = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let day = today_key.and_then(|k| st.days.get(&k));
            let today = day.map(|d| d.total.clone()).unwrap_or_default();
            let models = day.map(|d| d.models.clone()).unwrap_or_default();
            (today, models)
        };

        let table = self
            .prices
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut priced_sum = 0.0f64;
        let mut priced_any = false;
        let mut unpriced_models = Vec::new();
        let mut price_source: Option<String> = None;
        let mut price_updated_at: Option<String> = None;

        for (model, acc) in &models {
            let tokens = UsageTokens {
                input_tokens: acc.input_tokens,
                cached_tokens: acc.cached_tokens,
                output_tokens: acc.output_tokens,
            };
            match cost::estimate(&table, model, &tokens) {
                Ok(e) => {
                    priced_any = true;
                    priced_sum += e.total_usd;
                    if price_source.is_none() {
                        price_source = Some(e.source_label().to_string());
                        price_updated_at = Some(e.price_updated_at.clone());
                    }
                }
                Err(_) => unpriced_models.push(model.clone()),
            }
        }

        UsageStats {
            today_input_tokens: today.input_tokens,
            today_output_tokens: today.output_tokens,
            today_tokens: today.tokens(),
            today_cached_tokens: if today.calls == 0 {
                Some(0)
            } else {
                today.cached_tokens
            },
            today_calls: today.calls,
            // 今天无记录 ⇒ Some(0)；有记录但一个价都查不到 ⇒ None。
            today_usd: if models.is_empty() || priced_any {
                Some(priced_sum)
            } else {
                None
            },
            unpriced_models,
            price_source,
            price_updated_at,
        }
    }

    /// 一轮的汇总：`agent_tag` 精确匹配、`ts_ms >= since_ms`（再放一点容差）。
    ///
    /// - 没有记录 ⇒ `None`（不画）
    /// - `cached_tokens`：**所有**记录都有 `Some` 才给 `Some(和)`；有一条是 `None` ⇒ `None`
    /// - `total_usd`：按 `real_model` 分组调 [`cost::estimate`]；有一组 `Err` ⇒ `None`
    pub fn summarize(&self, agent_tag: &str, since_ms: u64) -> Option<TurnUsage> {
        // ⚠️ **不往 `since_ms` 之前放容差**（一开始写过一个 500ms slack，那会让
        //    下一轮的窗口把上一轮的尾记录也扫进去 —— 同一 agent 串行 ⇒ 两轮首尾
        //    可能只隔几十毫秒 ⇒ 双算）。记录 `ts_ms` 是响应结束时刻，**一定晚于**
        //    TurnStart 的墙钟 ⇒ `>= since_ms` 就够。
        let from = since_ms;
        let recs: Vec<UsageRecord> = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.records
                .iter()
                .filter(|r| r.agent_tag == agent_tag && r.ts_ms >= from)
                .cloned()
                .collect()
        };
        if recs.is_empty() {
            return None;
        }

        let calls = recs.len() as u32;
        let input_tokens: u64 = recs.iter().map(|r| r.input_tokens).sum();
        let output_tokens: u64 = recs.iter().map(|r| r.output_tokens).sum();
        let cached_tokens: Option<u64> = if recs.iter().all(|r| r.cached_tokens.is_some()) {
            Some(recs.iter().filter_map(|r| r.cached_tokens).sum::<u64>())
        } else {
            None
        };

        // 按真模型分组算价（同一轮里模型被换过的情况也要对）
        let mut total_usd = Some(0.0f64);
        let mut price_source: Option<String> = None;
        let mut price_updated_at: Option<String> = None;
        let table = self
            .prices
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();

        let mut groups: BTreeMap<&str, Vec<&UsageRecord>> = BTreeMap::new();
        for r in &recs {
            groups.entry(r.real_model.as_str()).or_default().push(r);
        }
        for (model, group) in &groups {
            let g_input: u64 = group.iter().map(|r| r.input_tokens).sum();
            let g_output: u64 = group.iter().map(|r| r.output_tokens).sum();
            let g_cached: Option<u64> = if group.iter().all(|r| r.cached_tokens.is_some()) {
                Some(group.iter().filter_map(|r| r.cached_tokens).sum::<u64>())
            } else {
                None
            };
            let tokens = UsageTokens {
                input_tokens: g_input,
                cached_tokens: g_cached,
                output_tokens: g_output,
            };
            match cost::estimate(&table, model, &tokens) {
                Ok(e) => {
                    if let Some(t) = total_usd.as_mut() {
                        *t += e.total_usd;
                    }
                    if price_source.is_none() {
                        price_source = Some(e.source_label().to_string());
                        price_updated_at = Some(e.price_updated_at.clone());
                    }
                }
                // ⚠️ 未知模型不填 0 价 —— 整轮 `total_usd = None`
                Err(_) => total_usd = None,
            }
        }

        Some(TurnUsage {
            input_tokens,
            output_tokens,
            cached_tokens,
            calls,
            total_usd,
            price_source,
            price_updated_at,
        })
    }

    /// 全部记录的快照（测试 / 排查用）。
    pub fn records(&self) -> Vec<UsageRecord> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .records
            .clone()
    }

    /// 数据根（测试用）。
    pub fn data_root(&self) -> &Path {
        &self.data_root
    }
}

fn load_state(path: &Path) -> LedgerState {
    let mut st = LedgerState::default();
    let Ok(text) = std::fs::read_to_string(path) else {
        return st;
    };
    for rec in text
        .lines()
        .filter_map(|l| serde_json::from_str::<UsageRecord>(l).ok())
    {
        st.accumulate(&rec);
        st.records.push(rec);
    }
    if st.records.len() > KEEP_IN_MEMORY {
        let drop_n = st.records.len() - KEEP_IN_MEMORY;
        st.records.drain(..drop_n);
    }
    st
}

/// 初始化全局账本（`local_server::init` 调一次）。重复调用安全。
pub fn init_global(data_root: &Path) -> &'static Arc<UsageLedger> {
    GLOBAL.get_or_init(|| Arc::new(UsageLedger::new(data_root)))
}

/// 全局账本（没 `init` ⇒ `None`）。
pub fn global() -> Option<&'static Arc<UsageLedger>> {
    GLOBAL.get()
}

/// 起一个后台线程拉一次价表（宿主启动时调；**不挡启动**，也不挡任何请求）。
///
/// ⚠️ 只适合现在调一次 —— `cost::resolve` 不新鲜时会拉 4~14 秒。
pub fn spawn_price_refresh() {
    let Some(ledger) = global() else {
        return;
    };
    let ledger = Arc::clone(ledger);
    let _ = std::thread::Builder::new()
        .name("usage-prices".to_string())
        .spawn(move || {
            if let Some(err) = ledger.refresh_prices() {
                tracing::warn!("价表拉取失败（用兜底价）：{err}");
            }
        });
}

/// 把 `agent_id` 拼成给 `x-ides-agent` 用的 tag（跟 `legion-ides` 的约定一致：`legion/<id>`）。
///
/// ⚠️ 只拼主轮那一个；refine 是 `legion/<id>:refine`，**故意不匹配** ——
/// 它不是「这一轮」的一部分（后台记忆提炼）。
pub fn agent_tag_for(agent_id: &str) -> String {
    format!("legion/{agent_id}")
}

// ── 测试 ──────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "legion-usage-ledger-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn rec(ts_ms: u64, tag: &str, model: &str, i: u64, c: Option<u64>, o: u64) -> UsageRecord {
        UsageRecord {
            ts_ms,
            agent_tag: tag.to_string(),
            provider_id: "dgc".to_string(),
            logical_model: "adai".to_string(),
            real_model: model.to_string(),
            input_tokens: i,
            cached_tokens: c,
            output_tokens: o,
        }
    }

    #[test]
    fn sse_最后一片带_usage_被采到() {
        let mut p = UsageProbe::new("text/event-stream; charset=utf-8");
        p.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n");
        p.feed(b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":20,\"prompt_tokens_details\":{\"cached_tokens\":60}}}\n\n");
        p.feed(b"data: [DONE]\n\n");
        p.finish();
        let u = p.usage().expect("该采到 usage");
        assert_eq!(u.input_tokens, 100);
        assert_eq!(u.output_tokens, 20);
        assert_eq!(u.cached_tokens, Some(60));
    }

    #[test]
    fn sse_行跨块边界也能拼起来() {
        let mut p = UsageProbe::new("text/event-stream");
        p.feed(b"data: {\"choices\":[],\"usage\":{\"prompt_tok");
        p.feed(b"ens\":7,\"completion_tokens\":3}}\n");
        p.finish();
        let u = p.usage().unwrap();
        assert_eq!((u.input_tokens, u.output_tokens), (7, 3));
        assert_eq!(u.cached_tokens, None, "provider 没说缓存 ⇒ None，不是 0");
    }

    #[test]
    fn 非流式_顶层_usage_被采到() {
        let mut p = UsageProbe::new("application/json");
        p.feed(br#"{"id":"x","usage":{"prompt_tokens":50,"completion_tokens":10,"prompt_tokens_details":{"cached_tokens":5}}}"#);
        p.finish();
        let u = p.usage().unwrap();
        assert_eq!(u.input_tokens, 50);
        assert_eq!(u.cached_tokens, Some(5));
    }

    #[test]
    fn 没有_usage_就是_none_不编零() {
        let mut p = UsageProbe::new("text/event-stream");
        p.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n");
        p.feed(b"data: [DONE]\n");
        p.finish();
        assert!(p.usage().is_none());
    }

    #[test]
    fn anthropic_分列口径相加() {
        let mut p = UsageProbe::new("application/json");
        p.feed(
            br#"{"usage":{"input_tokens":800,"cache_read_input_tokens":200,"output_tokens":100}}"#,
        );
        p.finish();
        let u = p.usage().unwrap();
        assert_eq!(u.input_tokens, 1000, "总输入 = input_tokens + cache_read");
        assert_eq!(u.cached_tokens, Some(200));
        assert_eq!(u.output_tokens, 100);
    }

    #[test]
    fn 坏行不影响后面的好行() {
        let mut p = UsageProbe::new("text/event-stream");
        p.feed(b"data: {not json}\n");
        p.feed(b"data: {\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":2}}\n");
        p.finish();
        assert_eq!(p.usage().unwrap().input_tokens, 1);
    }

    #[test]
    fn 汇总只算这个_agent_的主轮_不含_refine() {
        let root = tmp_root("sum");
        let l = UsageLedger::new(&root);
        let big = cost::embedded().prices[0].id.clone();
        l.record(rec(1000, "legion/adai", &big, 1000, Some(200), 100));
        l.record(rec(1100, "legion/adai:refine", &big, 9999, None, 9999));
        l.record(rec(1200, "legion/t1", &big, 8888, None, 8888));

        let s = l.summarize("legion/adai", 900).expect("该有一轮");
        assert_eq!(s.calls, 1);
        assert_eq!(s.input_tokens, 1000);
        assert_eq!(s.output_tokens, 100);
        assert_eq!(s.cached_tokens, Some(200));
        assert!(s.total_usd.is_some());
    }

    /// ⚠️ 相邻两轮：上一轮尾巴的记录不能被下一轮的窗口扫到（不双算）。
    #[test]
    fn 相邻两轮不互相串账() {
        let root = tmp_root("adjacent");
        let l = UsageLedger::new(&root);
        l.record(rec(1000, "legion/adai", "big", 10, None, 1));
        // 下一轮 TurnStart 紧接在 1001ms
        let s2 = l.summarize("legion/adai", 1001);
        assert!(s2.is_none(), "下一轮不该把上一轮的记录算进来");
    }

    #[test]
    fn 汇总窗口之前的记录不算() {
        let root = tmp_root("win");
        let l = UsageLedger::new(&root);
        l.record(rec(100, "legion/adai", "big", 1, None, 1));
        l.record(rec(5000, "legion/adai", "big", 2, None, 2));
        let s = l.summarize("legion/adai", 1000).unwrap();
        assert_eq!(s.input_tokens, 2, "窗口之前的旧记录不该混进来");
    }

    #[test]
    fn 有一条_cached_是_none_整轮就是_unknown() {
        let root = tmp_root("cached");
        let l = UsageLedger::new(&root);
        l.record(rec(1000, "legion/adai", "big", 10, Some(5), 1));
        l.record(rec(1100, "legion/adai", "big", 10, None, 1));
        let s = l.summarize("legion/adai", 900).unwrap();
        assert_eq!(
            s.cached_tokens, None,
            "有一条不知道 ⇒ 整轮不知道（不冒充 0）"
        );
    }

    #[test]
    fn 未知模型_total_usd_是_none_不填零() {
        let root = tmp_root("unknown");
        let l = UsageLedger::new(&root);
        l.record(rec(1000, "legion/adai", "no-such-model-xyz", 10, None, 1));
        let s = l.summarize("legion/adai", 900).unwrap();
        assert_eq!(s.total_usd, None);
        assert_eq!(s.input_tokens, 10, "token 数照样给");
    }

    /// ⭐ 网关前缀（#1732）：账本里 `real_model = auto/<价表 id>` 的轮次也要能算出 ≈$。
    ///
    /// 账本存的是**真实观察到的名字**（不在这里改写），归一化在 `cost::estimate` 里做。
    #[test]
    fn 网关前缀的真模型名也能算价() {
        let root = tmp_root("gateway");
        let l = UsageLedger::new(&root);
        let id = cost::embedded().prices[0].id.clone();
        l.record(rec(
            1000,
            "legion/adai",
            &format!("auto/{id}"),
            1000,
            Some(200),
            100,
        ));
        let s = l.summarize("legion/adai", 900).unwrap();
        assert!(s.total_usd.is_some(), "剥掉 auto/ 之后应命中价表");
    }

    #[test]
    fn 落盘再读回还是同一份() {
        let root = tmp_root("disk");
        {
            let l = UsageLedger::new(&root);
            l.record(rec(1000, "legion/adai", "big", 10, Some(2), 3));
            l.record(rec(2000, "legion/adai", "big", 20, Some(4), 5));
        }
        let l2 = UsageLedger::new(&root);
        let rs = l2.records();
        assert_eq!(rs.len(), 2);
        assert_eq!(rs[0].input_tokens, 10);
        assert_eq!(rs[1].ts_ms, 2000);
    }

    #[test]
    fn 坏行跳过不炸() {
        let root = tmp_root("badline");
        std::fs::write(root.join(FILE_NAME), "not json\n{\"broken\":1\n").unwrap();
        let l = UsageLedger::new(&root);
        assert!(l.records().is_empty());
    }

    #[test]
    fn 按真模型分组算价_两个模型相加() {
        let root = tmp_root("group");
        let l = UsageLedger::new(&root);
        // embedded 快照里挑两个存在的模型：用 lookup 找
        let table = cost::embedded();
        let a = table.prices[0].id.clone();
        let b = table.prices[1].id.clone();
        l.record(rec(1000, "legion/adai", &a, 1_000_000, Some(0), 0));
        l.record(rec(1100, "legion/adai", &b, 1_000_000, Some(0), 0));
        let s = l.summarize("legion/adai", 900).unwrap();
        let expect = table.prices[0].input + table.prices[1].input;
        let got = s.total_usd.unwrap();
        assert!((got - expect).abs() < 1e-9, "{got} vs {expect}");
    }

    /// 源表查不到的模型经补充表别名也能算出价 —— 来源标明 `supplement`。
    #[test]
    fn 别名走补充表也能算价_来源标_supplement() {
        let root = tmp_root("supp");
        let l = UsageLedger::new(&root);
        let entry = cost::supplement()
            .lookup("deepseek-flash")
            .expect("内嵌补充表里该有 deepseek-flash")
            .clone();
        // 这一轮：100 万输入全未命中缓存 + 10 万输出
        l.record(rec(
            1000,
            "legion/adai",
            "auto/deepseek-v4.1-flash",
            1_000_000,
            Some(0),
            100_000,
        ));
        let s = l.summarize("legion/adai", 900).unwrap();
        let expect = entry.input + entry.output * 0.1;
        let got = s.total_usd.expect("别名走补充表该算得出来");
        assert!((got - expect).abs() < 1e-9, "{got} vs {expect}");
        assert_eq!(s.price_source.as_deref(), Some("supplement"));
        assert_eq!(
            s.price_updated_at.as_deref(),
            Some(cost::supplement().updated_at.as_str())
        );
    }

    // ── 侧栏总览（stats）────────────────────────────────────────────

    /// 本地时间 → epoch ms（固定日期，不依赖跑测机器时区）。
    fn local_ms(y: i32, m: u32, d: u32, h: u32, min: u32) -> u64 {
        use chrono::TimeZone;
        chrono::Local
            .with_ymd_and_hms(y, m, d, h, min, 0)
            .single()
            .expect("本地时间构造失败")
            .timestamp_millis() as u64
    }

    fn usd_of(table: &PriceTable, model: &str, tokens: &UsageTokens) -> f64 {
        cost::estimate(table, model, tokens)
            .expect("该模型应有价")
            .total_usd
    }

    #[test]
    fn 总览_今日只算本地当天_今日估算不含昨天() {
        let root = tmp_root("stats-today");
        let l = UsageLedger::new(&root);
        let table = cost::embedded();
        let model = table.prices[0].id.clone();
        let today = local_ms(2026, 12, 23, 12, 0);
        let yesterday = local_ms(2026, 12, 22, 23, 59);

        l.record(rec(yesterday, "legion/adai", &model, 500, Some(100), 50));
        l.record(rec(today, "legion/adai", &model, 1000, Some(200), 100));
        l.record(rec(
            today + 1000,
            "legion/adai:refine",
            &model,
            300,
            None,
            30,
        ));

        let s = l.stats(today + 2000);
        assert_eq!(s.today_input_tokens, 1300);
        assert_eq!(s.today_output_tokens, 130);
        assert_eq!(s.today_tokens, 1430, "今日 = 输入 + 输出（含 refine）");
        assert_eq!(s.today_calls, 2);
        assert_eq!(
            s.today_cached_tokens, None,
            "今日有一条 provider 没说缓存 ⇒ 不知道（不是 0）"
        );
        assert!(s.unpriced_models.is_empty());

        // 今日估算 = 当天聚合成同一个模型后的 estimate
        // （该模型今天有一条 cached=None ⇒ 按「当日缓存未知」算，昨天不混进来）
        let today_tokens = UsageTokens {
            input_tokens: 1300,
            cached_tokens: None,
            output_tokens: 130,
        };
        let expect = usd_of(table, &model, &today_tokens);
        let got = s.today_usd.expect("有价模型应算出今日估算");
        assert!((got - expect).abs() < 1e-9, "{got} vs {expect}");

        // 负向对照：如果错把昨天也算进来，金额会明显不同
        let with_yesterday = usd_of(
            table,
            &model,
            &UsageTokens {
                input_tokens: 1800,
                cached_tokens: None,
                output_tokens: 180,
            },
        );
        assert!(
            (got - with_yesterday).abs() > 1e-6,
            "今日估算不应包含昨天的 token"
        );
    }

    #[test]
    fn 总览_跨本地零点今日清零_今日估算也归零() {
        let root = tmp_root("stats-rollover");
        let l = UsageLedger::new(&root);
        let table = cost::embedded();
        let model = table.prices[0].id.clone();
        let day1 = local_ms(2026, 12, 23, 12, 0);
        let day2 = local_ms(2026, 12, 24, 0, 1);
        l.record(rec(day1, "legion/adai", &model, 1000, Some(0), 100));
        let before = l.stats(day1 + 1000);
        let expect_before = usd_of(
            table,
            &model,
            &UsageTokens {
                input_tokens: 1000,
                cached_tokens: Some(0),
                output_tokens: 100,
            },
        );
        assert!((before.today_usd.unwrap() - expect_before).abs() < 1e-9);

        let after = l.stats(day2);
        assert_eq!(after.today_tokens, 0, "过零点后今日归零");
        assert_eq!(after.today_calls, 0);
        assert_eq!(after.today_cached_tokens, Some(0));
        assert_eq!(after.today_usd, Some(0.0), "清零后的今日估算 = 0");
        assert!(after.unpriced_models.is_empty());
        assert_eq!(after.price_source, None, "今天没记录，不带昨天的价表档位");

        l.record(rec(day2 + 1000, "legion/adai", &model, 10, Some(0), 1));
        let after2 = l.stats(day2 + 2000);
        assert_eq!(after2.today_tokens, 11);
        let expect2 = usd_of(
            table,
            &model,
            &UsageTokens {
                input_tokens: 10,
                cached_tokens: Some(0),
                output_tokens: 1,
            },
        );
        assert!((after2.today_usd.unwrap() - expect2).abs() < 1e-9);
    }

    #[test]
    fn 总览_未知模型只当下限_全未知才是_none() {
        let root = tmp_root("stats-unknown");
        let l = UsageLedger::new(&root);
        let table = cost::embedded();
        let model = table.prices[0].id.clone();
        let t = local_ms(2026, 12, 23, 12, 0);
        l.record(rec(t, "legion/adai", &model, 1_000_000, Some(0), 0));
        l.record(rec(
            t + 1,
            "legion/adai",
            "no-such-model-xyz",
            100,
            Some(0),
            1,
        ));

        let s = l.stats(t + 2);
        assert_eq!(s.unpriced_models, vec!["no-such-model-xyz".to_string()]);
        let expect = usd_of(
            table,
            &model,
            &UsageTokens {
                input_tokens: 1_000_000,
                cached_tokens: Some(0),
                output_tokens: 0,
            },
        );
        let got = s.today_usd.expect("有价的那部分照样给");
        assert!((got - expect).abs() < 1e-9, "{got} vs {expect}");
        assert_eq!(s.today_tokens, 1_000_101, "token 数照给");

        let root2 = tmp_root("stats-all-unknown");
        let l2 = UsageLedger::new(&root2);
        l2.record(rec(t, "legion/adai", "no-such-model-xyz", 100, Some(0), 1));
        let s2 = l2.stats(t + 2);
        assert_eq!(s2.today_usd, None, "今天全查不到 ⇒ None，不填 0");
        assert_eq!(s2.unpriced_models.len(), 1);
    }

    #[test]
    fn 总览_昨天模型无价不污染今日估算() {
        let root = tmp_root("stats-yesterday-unknown");
        let l = UsageLedger::new(&root);
        let table = cost::embedded();
        let model = table.prices[0].id.clone();
        let today = local_ms(2026, 12, 23, 12, 0);
        let yesterday = local_ms(2026, 12, 22, 12, 0);
        l.record(rec(
            yesterday,
            "legion/adai",
            "no-such-model-xyz",
            500,
            Some(0),
            50,
        ));
        l.record(rec(today, "legion/adai", &model, 1000, Some(0), 100));

        let s = l.stats(today + 1);
        assert!(
            s.unpriced_models.is_empty(),
            "今天只用了这个有价模型 ⇒ 昨天无价模型不该进今日 unpriced_models"
        );
        assert_eq!(s.today_tokens, 1100, "今日 token 也不含昨天");
        let expect = usd_of(
            table,
            &model,
            &UsageTokens {
                input_tokens: 1000,
                cached_tokens: Some(0),
                output_tokens: 100,
            },
        );
        assert!((s.today_usd.unwrap() - expect).abs() < 1e-9);
    }

    #[test]
    fn 总览_今日多模型分别算价相加() {
        let root = tmp_root("stats-multi-model");
        let l = UsageLedger::new(&root);
        let table = cost::embedded();
        let a = table.prices[0].id.clone();
        let b = table.prices[1].id.clone();
        let t = local_ms(2026, 12, 23, 12, 0);
        l.record(rec(t, "legion/adai", &a, 1_000_000, Some(0), 0));
        l.record(rec(t + 1, "legion/adai", &b, 0, Some(0), 1_000_000));
        let s = l.stats(t + 2);
        let expect = usd_of(
            table,
            &a,
            &UsageTokens {
                input_tokens: 1_000_000,
                cached_tokens: Some(0),
                output_tokens: 0,
            },
        ) + usd_of(
            table,
            &b,
            &UsageTokens {
                input_tokens: 0,
                cached_tokens: Some(0),
                output_tokens: 1_000_000,
            },
        );
        assert!((s.today_usd.unwrap() - expect).abs() < 1e-9);
    }

    #[test]
    fn 总览_无记录是真的零() {
        let root = tmp_root("stats-empty");
        let l = UsageLedger::new(&root);
        let s = l.stats(local_ms(2026, 12, 23, 12, 0));
        assert_eq!(s.today_tokens, 0);
        assert_eq!(s.today_calls, 0);
        assert_eq!(s.today_usd, Some(0.0), "没记录 = 真的零，不是不知道");
        assert!(s.unpriced_models.is_empty());
        assert_eq!(s.price_source, None);
    }

    #[test]
    fn 总览_今日缓存明确为零和不知道是两件事() {
        let root = tmp_root("stats-cached");
        let l = UsageLedger::new(&root);
        let model = cost::embedded().prices[0].id.clone();
        let t = local_ms(2026, 12, 23, 12, 0);
        l.record(rec(t, "legion/adai", &model, 100, Some(0), 10));
        let s = l.stats(t + 1);
        assert_eq!(s.today_cached_tokens, Some(0), "明确 0 命中");
    }

    #[test]
    fn 总览_重启后当天扫全文件_不受内存_2000_条上限影响() {
        let root = tmp_root("stats-fullfile");
        let table = cost::embedded();
        let model = table.prices[0].id.clone();
        let t = local_ms(2026, 12, 23, 12, 0);
        let n = KEEP_IN_MEMORY + 5;
        let mut body = String::new();
        for i in 0..n {
            let r = rec(t + i as u64, "legion/adai", &model, 1000, Some(0), 0);
            body.push_str(&serde_json::to_string(&r).unwrap());
            body.push('\n');
        }
        std::fs::write(root.join(FILE_NAME), body).unwrap();
        let l = UsageLedger::new(&root);
        assert_eq!(l.records().len(), KEEP_IN_MEMORY, "内存只留最近 2000 条");
        let s = l.stats(t + 10_000);
        assert_eq!(s.today_calls as usize, n);
        assert_eq!(s.today_tokens, n as u64 * 1000);
        let s_keep = l.stats(t + 10_000);
        assert!(s_keep.today_usd.is_some());
        let expect = usd_of(
            table,
            &model,
            &UsageTokens {
                input_tokens: n as u64 * 1000,
                cached_tokens: Some(0),
                output_tokens: 0,
            },
        );
        assert!((s_keep.today_usd.unwrap() - expect).abs() < 1e-9);
    }

    #[test]
    fn 总览_价表替换后今日估算跟着重算() {
        let root = tmp_root("stats-price-recalc");
        let l = UsageLedger::new(&root);
        let table = cost::embedded();
        let model = table.prices[0].id.clone();
        let p0 = table.prices[0].input;
        let t = local_ms(2026, 12, 23, 12, 0);
        l.record(rec(t, "legion/adai", &model, 1_000_000, Some(0), 0));
        let s1 = l.stats(t + 1);
        assert!((s1.today_usd.unwrap() - p0).abs() < 1e-9);

        let mut doubled = l.prices();
        let e = doubled
            .prices
            .iter_mut()
            .find(|p| p.id == model)
            .expect("价表里应有该模型");
        e.input *= 2.0;
        *l.prices.write().unwrap() = doubled;
        let s2 = l.stats(t + 1);
        assert!(
            (s2.today_usd.unwrap() - p0 * 2.0).abs() < 1e-9,
            "价表换了，今日估算应该按新价重算"
        );
    }
}
