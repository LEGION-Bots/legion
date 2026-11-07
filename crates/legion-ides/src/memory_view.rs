//! `LegionMemoryView` —— legion 自己的**只读记忆视图**。
//!
//! # 为什么不是直接用 ides-core 的东西（这是本文件存在的全部理由）
//!
//! ides-core 有两样长得像「给下游用的记忆接口」的东西，**都不是给 legion 的**：
//!
//! | 东西 | 是什么 | 为什么不能直用 |
//! |---|---|---|
//! | `memory::MemoryTool` / `MemoryStatusTool` / `ReadMemoryTool` | **打样的示例**（只在 `examples/` 和 ides-core 自己的单测里出现） | 那是 shi 用来演示「一个数据源两个出口」的骨架，不是产品接口。schema、措辞、窗口大小都是**示例的默认值**，不是 legion 的产品决定 |
//! | `MemoryQuery`（ides-gnm 的只读 trait） | 给「视图层」用的只读面 | ⚠️ **它没有 `search`** —— 而召回的本质就是检索 |
//!
//! ## ⭐ 为什么 `MemoryQuery` 会缺 `search`（这不是 shi 漏了）
//!
//! `ides-gnm/src/storage/mod.rs` 里 `Store::search` 的文档写得很清楚：
//!
//! > 检索需要**实体层**（反向撞的候选名、DYM 的候选词）。而实体层在 `Store` 上，
//! > 不在 `MemoryQuery` 上。
//!
//! 也就是说 `MemoryQuery` 缺 `search` 是**有意的**：检索是「REM + 实体层一起看」
//! 的操作，硬塞进只读视图就会把实体层也拖进去。
//!
//! ## ⭐ 而 `MemoryQuery` 也不该被补全
//!
//! 同样的文档里还有一句，才是真正的判据：
//!
//! > ⇒ gnm 给**原子数据**，legion 加工成视图。一旦 gnm 自己拼出
//! > `{count, recent}` 这种现成视图，**视角就被钉死了**，
//! > 换呈现方式还得回头改 gnm。
//!
//! ⇒ **ides-core 不可能知道 legion 要哪些数据面**（煊 2026-11-07 的原话）。
//! 这不是它没写好，是它**结构上就不该猜**。所以：
//!
//! **legion 持有 `Arc<dyn Store>`（它本来就持有 —— 要 `record_turn` 落盘），
//! 自己收窄成一个只读视图。要哪些数据面、怎么渲染，全归 legion 定。**
//!
//! # 只读边界：靠类型守，不靠自觉
//!
//! `store` 是**私有字段**，所以外面拿不到 `append_raw` / `write_self` /
//! `mark_refined` / `save_entity_snapshot`。这跟 `MemoryQuery` 是同一个思路
//! （「万一 legion 要是不小心写了 gnm db，那岂不是完蛋了」—— 煊 2026-10-23）。
//!
//! ## ⚠️ 一条必须说准的事：这里的边界**不是类型级的**
//!
//! `MemoryQuery` 的只读是**类型级**的（`Arc<dyn MemoryQuery>` 上根本没有写方法，
//! `impl_tests.rs` 里写着「编译期保证，不是文档约定」）。
//!
//! **但本视图拿的是 `Arc<dyn Store>` —— 那上面是有写方法的。**
//!
//! 为什么不用 `Arc<dyn MemoryQuery>`：**因为它没有 `search`**（见文件头）。
//! 要 search 就必须拿 `Store`；拿 `Store` 就带着写能力。
//!
//! ⇒ 所以这里的只读边界的真实形状是：
//!
//! | 层 | 守什么 |
//! |---|---|
//! | 类型 | ❌ **不守** —— `self.store` 上 `append_raw` 是可达的 |
//! | **字段私有** | ✅ 外面拿不到 `&self.store`，只能调本文件 `pub` 的方法 |
//! | **只暴露读方法** | ✅ 本文件 `impl` 里没有一条写方法 |
//!
//! ⚠️ **任何把它 `pub` 出去、或者加一个返回 `&Arc<dyn Store>` 的方法的改动，
//! 都会当场把只读边界打穿** —— 而编译器不会拦你。
//!
//! （真要类型级只读，得让 ides-core 把 `search` 搬到 `MemoryQuery` 上。
//!  但 `Store::search` 的文档写了为什么不能搬 —— 检索要实体层。
//!  ⇒ 这是**有意的取舍**：宁可要一个「文档+纪律守」的边界，也不要一个
//!    缺了核心能力的类型边界。**代价写在这里，别装作没有。**）
//!
//! # 暴露什么、不暴露什么
//!
//! | 暴露 | 谁要 |
//! |---|---|
//! | [`Self::search`] | `recall_memory` —— **`MemoryQuery` 缺的那一个** |
//! | [`Self::read_rem`] | `read_memory` —— 「前因后果」窗口 |
//! | [`Self::rem_count`] / [`Self::activity_by_day`] / [`Self::earliest_rem_ms`] | `memory_status` —— 四象限 ④（「哪几天是空的」） |
//! | [`Self::recent_rem`] | `memory_status` 的「最近的经历」那段 |
//!
//! 没暴露的：`page_rem`（那是给**人翻**的列表页，U 层的事，不是 agent 的事）、
//! `recent_raw` / `read_self` / `meta`（agent 用不上，且 `read_self` 已经在
//! 每轮的 `recent_experiences()` 注入里了，再开一个口子只会重复）。

use std::sync::Arc;

use anyhow::Result;
use ides_core::gnm::{Narrative, RemWindow, SearchReport, Store};

/// legion 的只读记忆视图。
///
/// ⚠️ `Clone` 是便宜的（里面只有一个 `Arc`）—— `ToolDeps` 要克隆它给每个工具。
#[derive(Clone)]
pub struct LegionMemoryView {
    /// ⚠️ **私有** —— 这是只读边界本身。想开放写能力，请显式加一个方法并写明理由，
    /// 不要把它 `pub` 出去（那等于把 `append_rem` 也送给了 agent）。
    store: Arc<dyn Store>,
}

impl LegionMemoryView {
    pub fn new(store: Arc<dyn Store>) -> Self {
        Self { store }
    }

    /// 按文本检索 REM —— 返回结果 + **四象限态势**。
    ///
    /// ⭐ 这是 `MemoryQuery` 缺的那一个，也是 [`LegionMemoryView`] 存在的直接原因。
    ///
    /// 调用方必须读 `report.status` 分档处理（见 [`crate::memory_tools`]），
    /// 不要只看 `report.hits.is_empty()` —— 那会把「库里真没有」和
    /// 「有，但我没搜对词」当成同一件事。
    pub fn search(&self, query: &str, top_k: usize) -> Result<SearchReport> {
        self.store.search(query, top_k)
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
