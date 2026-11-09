//! `LegionMemoryView` —— legion 的**只读记忆视图**（`Arc<dyn MemoryQuery>` 的窄包装）。
//!
//! # 它为什么还在（2026-11-08 之后）
//!
//! ⚠️ **它存在的理由换过一次。** 读这一节时别把它当成「不得不」的残留。
//!
//! ## 以前的理由（已作废，但要说清**为什么**）
//!
//! 2026-11-08 之前，`MemoryQuery`（ides-gnm 的只读 trait）**没有 `search`**，
//! 而召回的本质就是检索。于是两个入口各缺一半：
//!
//! | 入口 | 只读 | 有 `search` |
//! |---|---|---|
//! | `Arc<dyn MemoryQuery>` | ✅ 类型级 | ❌ |
//! | `Arc<dyn Store>` | ❌ 有写方法 | ✅ |
//!
//! 当时只能拿 `Arc<dyn Store>`（带着写能力），只读边界靠**字段私有 + 只暴露读方法**
//! 守着 —— **编译器不拦**。
//!
//! ### ⚠️ 上游当时的论据是错的（记在这里，免得下一个人以为「shi 改主意了」）
//!
//! `ides-gnm` 的 `Store::search` 文档曾写：
//!
//! > 检索需要**实体层**（反向撞的候选名、DYM 的候选词）。而实体层在 `Store` 上，
//! > 不在 `MemoryQuery` 上。
//!
//! **那个论证把「公开面声明什么」和「实现里能访问什么」混成一件事了。**
//! `impl MemoryQuery for RedbStore` 里的 `self` 依然是 `RedbStore`，
//! 照样能调 `all_rem()` / `load_entity_snapshot()` —— **实体层不用搬到 trait 上**。
//!
//! ⇒ 这不是「判断变了」，是**当初的论证本身不成立**。
//! （ides-core#24 连同旧论证一起更正了，PR 里留了「这个论证错在哪」的对照。）
//!
//! ## 现在的理由：**只暴露 6 个方法**
//!
//! `search` 已经在 `MemoryQuery` 上了（ides-core PR #25 / `d0402a5`），
//! 所以这一层不再是「不得不」。留着它只为一件事：**把 agent 能碰到的面收窄**。
//!
//! | 暴露 | 谁要 |
//! |---|---|
//! | [`Self::search`] | `recall_memory` —— 关键词召回 |
//! | [`Self::read_rem`] | `read_memory` —— 「前因后果」窗口 |
//! | [`Self::rem_count`] / [`Self::activity_by_day`] / [`Self::earliest_rem_ms`] | `memory_status` —— 四象限 ④（「哪几天是空的」） |
//! | [`Self::recent_rem`] | `memory_status` 的「最近的经历」那段 |
//!
//! 故意**不**暴露（换完之后可达但本文件不给口子）：
//!
//! | 方法 | 为什么不给 |
//! |---|---|
//! | `recent_raw` | 原始对话，未压缩，体积不可控（每轮注入的那份已经够大） |
//! | `page_rem` | 给**人翻**的倒序列表页，U 层的事，不是 agent 的事 |
//! | `read_self` | 每轮 `recent_experiences()` 已经注入了，再开口子只会重复投递 |
//! | `meta` | 引擎内部键值 |
//!
//! # 只读边界：**编译器拦，不是文档约定**
//!
//! `store` 字段是 `Arc<dyn MemoryQuery>` —— 这个类型上**根本没有**
//! `append_raw` / `write_self` / `mark_refined` / `append_rem` 这些方法。
//!
//! ⇒ 即使本文件被改坏（比如加了个返回 `&Arc<dyn MemoryQuery>` 的方法），
//!   **也写不出**一次写操作 —— 编译器会拦。
//!
//! 这跟 2026-11-08 之前那个「靠字段私有守」的假边界不是一回事：
//!
//! | | 2026-11-08 之前 | 现在 |
//! |---|---|---|
//! | 字段类型 | `Arc<dyn Store>` | `Arc<dyn MemoryQuery>` |
//! | 类型层拦写？ | ❌ 不拦（`append_raw` 可达） | ✅ **拦**（`E0599`） |
//! | 靠什么守 | 字段私有 + 纪律 | **类型** |
//!
//! 判据（可复验）：在 `self.store` 上写 `self.store.append_rem("x", 0)?;`
//! → `error[E0599]: no method named `append_rem` found for struct
//! `Arc<(dyn MemoryQuery + 'static)>``
//!
//! # ⚠️ 一个不会自己消失的代价
//!
//! 换完之后 `MemoryQuery` 上可达 **10 个**方法，本文件只给 6 个。
//! 也就是说那 4 个从「类型上没有」退成了「代码里没调用」——
//! **语义上退了一层，靠的是 legion 自己的纪律。**
//!
//! 换来的是一次编译期保证的只读边界 + 删掉 148 行里绝大部分过期论证。
//! 这笔交易划算，但代价别装作没有：**谁要在 legion 里用那 4 个方法，
//! 得先想清楚为什么，而不是顺手就调到。**

use std::sync::Arc;

use anyhow::Result;
use ides_core::gnm::{MemoryQuery, Narrative, RecallStatus, RemWindow, SearchHit, SearchReport};

/// legion 的只读记忆视图。
///
/// ⚠️ `Clone` 是便宜的（里面只有一个 `Arc`）—— `ToolDeps` 要克隆它给每个工具。
#[derive(Clone)]
pub struct LegionMemoryView {
    /// ⚠️ **私有** —— 这是只读边界本身。
    ///
    /// 类型是 `Arc<dyn MemoryQuery>`：写方法（`append_raw` / `append_rem` /
    /// `write_self` / `mark_refined` / `save_entity_snapshot`）在这个类型上
    /// **根本不存在** —— 写错一行编译器就红（`E0599`）。
    ///
    /// 2026-11-08 之前这里是 `Arc<dyn Store>`（因为 `MemoryQuery` 没 `search`），
    /// 那时只读靠字段私有 + 纪律守，编译器不拦。详见文件头。
    store: Arc<dyn MemoryQuery>,
}

impl LegionMemoryView {
    pub fn new(store: Arc<dyn MemoryQuery>) -> Self {
        Self { store }
    }

    /// 按文本检索 REM —— 返回结果 + **四象限态势**。
    ///
    /// 调用方必须读 `report.status` 分档处理（见 [`crate::memory_tools`]），
    /// 不要只看 `report.hits.is_empty()` —— 那会把「库里真没有」和
    /// 「有，但我没搜对词」当成同一件事。
    pub fn search(&self, query: &str, top_k: usize) -> Result<SearchReport> {
        self.store.search(query, top_k)
    }

    /// ⭐ **按时间 / 关键词查** —— 记忆的第三条轴（#242）。
    ///
    /// ## 为什么需要它
    ///
    /// 另外两条轴都不带「某段时间」：
    ///
    /// | 工具 | 轴 | 前提 |
    /// |---|---|---|
    /// | `recall_memory` | 关键词 | 你得先想到一个词 |
    /// | `read_memory` | id + 邻域 | **必须先有已知 id** |
    /// | **本方法** | **时间** | 什么都不用 |
    ///
    /// ⇒ 没有它，「10月26日那天我干了什么」这个问题**两条路都进不去**。
    ///
    /// ## ⚠️ 现在是 legion 层自己过滤（A 方案）
    ///
    /// 上游 `MemoryQuery::search_in` 已经有了（ides-core #23），但
    /// **`SearchRequest` 没被重导出** ⇒ legion 写不出那个类型（已报 ides-core#46）。
    ///
    /// 所以这里先自己实现：`recent_rem(total)` 全取 → 按 `at_ms` 过滤 → 分页。
    ///
    /// 实测代价（t1 的库，482 条）：全取 1.97ms + 过滤 0.02ms ≈ **1.99ms**。
    ///
    /// **终止判据**：全取 > 50ms（约 1 万条量级）就该换成上游的 `search_in`。
    ///
    /// ⚠️ **这个方法的形状是照着 `search_in` 定的**（同样的参数语义、同样的
    /// `matched` 语义、同样的 `EmptyRange`）。将来切换只换内部数据来源，
    /// 调用方和渲染层**不用改**。
    pub fn recall(&self, req: &RecallQuery) -> Result<SearchReport> {
        let has_window = req.since_ms.is_some() || req.until_ms.is_some();
        let query = req.query.as_deref().map(|q| q.trim()).unwrap_or("");

        // ① 既没关键词也没时间窗 ⇒ 报错（不许全库倒出）
        //
        //    全库 482 条 ≈ 54 万字符，静默倒出来会把上下文撑爆，
        //    而 agent 不知道自己干了什么。
        if query.is_empty() && !has_window {
            anyhow::bail!(
                "既没有 query 也没有时间窗 —— 不许全库倒出。\
                 要么给关键词，要么给 since / until"
            );
        }

        let all = self.store.recent_rem(self.store.rem_count()?)?;
        let stored_total = all.len();

        // ② 先按时间过滤（**在分页之前**）
        let in_window: Vec<Narrative> = all
            .into_iter()
            .filter(|n| {
                let at = n.at_ms();
                req.since_ms.is_none_or(|s| at >= s) && req.until_ms.is_none_or(|u| at < u)
            })
            .collect();

        // ③ 纯时间模式
        if query.is_empty() {
            // ⚠️ 升序（旧→新）：翻某一天必须顺时间读，倒序会把因当成果
            let mut hits_in_window = in_window;
            hits_in_window.sort_by_key(|n| n.id);

            let matched = hits_in_window.len();
            let hits: Vec<SearchHit> = hits_in_window
                .iter()
                .skip(req.offset)
                .take(req.limit)
                .map(|n| SearchHit {
                    narrative: n.clone(),
                    // 没有 query 就没有「相关度」—— 给 0.0 而不是编一个数
                    score: 0.0,
                    matched: Vec::new(),
                })
                .collect();

            let status = if matched > 0 {
                RecallStatus::Matched
            } else if stored_total == 0 {
                RecallStatus::Empty
            } else {
                RecallStatus::EmptyRange
            };

            return Ok(SearchReport {
                hits,
                status,
                stored: stored_total,
                matched,
                exhaustive: req.offset + req.limit.min(matched) >= matched,
                token_stats: Vec::new(),
                did_you_mean: Vec::new(),
                matched_entities: Vec::new(),
            });
        }

        // ④ 关键词模式
        //
        //    ⚠️ 有时间窗时**不能**只把 top_k 传 offset+limit ——
        //       那样过滤后可能不够。这里全量打分再过滤（A 方案的代价，如实写在这）。
        let top_k = if has_window {
            stored_total
        } else {
            req.offset + req.limit
        };
        let mut report = self.store.search(query, top_k.max(1))?;

        if has_window {
            report.hits.retain(|h| {
                let at = h.narrative.at_ms();
                req.since_ms.is_none_or(|s| at >= s) && req.until_ms.is_none_or(|u| at < u)
            });
            report.matched = report.hits.len();
        }

        // ⑤ 分页（在过滤之后）
        let total_matched = report.matched;
        report.hits = report
            .hits
            .into_iter()
            .skip(req.offset)
            .take(req.limit)
            .collect();
        report.exhaustive = req.offset + report.hits.len() >= total_matched;

        // ⚠️ 时间窗内没命中要和「关键词搜不到」分开：动作相反
        if report.matched == 0 && has_window && stored_total > 0 {
            report.status = RecallStatus::EmptyRange;
            report.hits.clear();
            report.exhaustive = true;
        }

        Ok(report)
    }

    /// 以某条记忆为中心，取前后各若干条 —— 「点变成线」。
    ///
    /// `Ok(None)` = 这个 id 不在库里（agent 抄错了 / 已被删）。
    /// ⚠️ 必须区分「没有这条」和「这条周围是空的」—— 后者不存在（中心一定在）。
    pub fn read_rem(&self, id: u64, back: usize, forward: usize) -> Result<Option<RemWindow>> {
        self.store.read_rem(id, back, forward)
    }

    /// REM 总条数 —— 态势感的**分母**。
    pub fn rem_count(&self) -> Result<usize> {
        self.store.rem_count()
    }

    /// 最近 `days` 天每天几条 REM，`(当天起点毫秒, 条数)`，**按天升序**。
    ///
    /// ⚠️ 空白天是**预填 0** 的（不是缺失）—— 这是「那天没有记忆」的唯一数据源，
    /// 也是四象限 ④（不知道自己不知道）唯一的出口。
    pub fn activity_by_day(&self, days: u64) -> Result<Vec<(u64, u32)>> {
        self.store.activity_by_day(days)
    }

    /// 最早一条 REM 的时间（毫秒）。空库 → `None`。
    ///
    /// ⭐ 没有它，「很早以前那段空白」会被误读成「那些天没活过」——
    /// 实际是**还没出生**。
    pub fn earliest_rem_ms(&self) -> Result<Option<u64>> {
        self.store.earliest_rem_ms()
    }

    /// 最近 `n` 条 REM（**正序**：旧→新）。
    ///
    /// ⚠️ 正序是给 LLM 读的：倒序会让它把因当成果。
    /// （给人翻的倒序视图是 `page_rem`，本视图**不暴露** —— 那是 U 层的事。）
    pub fn recent_rem(&self, n: usize) -> Result<Vec<Narrative>> {
        self.store.recent_rem(n)
    }
}

/// 一次「按时间 / 关键词」的查询 —— legion 侧的请求形状。
///
/// ## ⚠️ 为什么单独定义一个，而不是直接用上游的 `SearchRequest`
///
/// 上游有了（ides-core #23），但**没重导出** ⇒ legion 写不出那个类型
/// （已报 ides-core#46）。
///
/// 这个结构体的字段**和 `SearchRequest` 一一对应**，就是为了将来换过去时
/// 只改一处转换，调用方不动。
#[derive(Debug, Clone, Default)]
pub struct RecallQuery {
    /// 关键词。`None` 或空白 = 纯按时间翻（此时必须给时间窗）。
    pub query: Option<String>,
    /// 时间窗左边界（毫秒，**含**）。
    pub since_ms: Option<u64>,
    /// 时间窗右边界（毫秒，**不含**）。
    pub until_ms: Option<u64>,
    /// 跳过前 N 条 —— 在时间过滤**之后**生效。
    pub offset: usize,
    /// 本次返回几条。
    pub limit: usize,
}
