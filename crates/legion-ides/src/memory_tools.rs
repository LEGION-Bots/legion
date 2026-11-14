//! legion 自己的三个记忆工具 —— **在 [`LegionMemoryView`] 之上加工视图**。
//!
//! # 为什么 legion 要自己写，而不是接 ides-core 的那三个 `Tool`
//!
//! ides-core 的 `MemoryTool` / `MemoryStatusTool` / `ReadMemoryTool` 是
//! **示例打样**（只出现在 `examples/` 和它自己的单测里），schema、措辞、
//! 窗口大小都是**示例的默认值**。详见 [`crate::memory_view`] 的文件头。
//!
//! # ⭐ 本文件最核心的一条：**工具和 hook 对「没命中」的处理不一样**
//!
//! 同一个 `SearchReport`，两条出口，**结论相反**：
//!
//! | 出口 | 谁发起 | `Empty` / `Unmatched` | 理由 |
//! |---|---|---|---|
//! | Hook（`MemoryRecallHook`，每轮自动召回） | **系统** | **静默**（不注入） | 用户开个全新话题时每个词 df 都是 0，注入就是每轮塞一句「没找到」的噪音 |
//! | **Tool（本文件）** | **agent 自己** | **必须如实说「没找到」** | agent 是**主动问的**。它问了，就得拿到一个诚实的答案 —— 静默会让它以为「工具坏了」 |
//!
//! ⚠️ 这条不是风格问题。**同一个函数给两个读者，必须按读者分档** ——
//! ides-core 就是这么做的（`render_recall` 只在 `Matched` 时被调，`MemoryTool`
//! 另外处理 `None`），只是它把「工具那一档」压缩成了 `Option<String>`，
//! 丢掉了 `DidYouMean` / `Unmatched` / `Empty` 的区分。
//!
//! 我们手上有完整的 `SearchReport`，所以**能分得比打样更细**：
//!
//! ```text
//! Empty       → 记忆库还是空的（还没提炼出任何经历）
//! Unmatched   → 没有找到与「X」相关的记忆（库里共 N 条）
//! DidYouMean  → 没对上，但也许你要找的是：Y —— ⚠️ 猜的，不是确认
//! Matched     → 态势头 + 内容 + 每条的 id
//! ```
//!
//! ⇒ 这正是「gnm 给原子数据、legion 加工成视图」那句话的兑现：
//! **原子数据 = `SearchReport` 的四档；视图 = 上面这套措辞。**
//!
//! # 判据（每条都有测试）
//!
//! | # | 判据 | 为什么 |
//! |---|---|---|
//! | 1 | 查不存在的词 → 明确说「没有找到」，**不许硬凑内容** | 2026-10-27 的账：当时硬凑了 6 条不相关的还说「已全部」 |
//! | 2 | 传不存在的 id → 说「没有这条（可能抄错了）」 | 不能返回空窗口 —— 那会让 agent 以为那件事是孤立事件 |
//! | 3 | 窗口到最早 → 说「这已经是最早的经历了」 | ⭐ 沉默 = agent 以为「记忆从这里开始」，那是**错误的世界认知** |
//! | 4 | `memory_status` 有空白天 → 报「连续 X 天没有记忆」 | 四象限 ④ 的唯一出口。只报总数等于没说 |
//! | 5 | 不能空转 —— 测试必须 seed 真 REM 再查 | 「只 open 一次」的那批测试抓不到第二次 open 的 bug |

use anyhow::Result;
use async_trait::async_trait;
use chrono::TimeZone;
use ides_core::gnm::{RecallStatus, RemWindow, SearchReport, SearchRequest};
use ides_core::tool::{Tool, ToolSpec};
use serde_json::Value;

use crate::memory_view::LegionMemoryView;
use crate::tools::platform_spec;

/// 召回取几条。
///
/// ⚠️ 10 是「够看」和「不淹掉上下文」之间的取舍。实测 t1 的库（404 条 REM），
/// `recall('番茄炒蛋')` 命中 17 条、给 10 条 ≈ 1.2 万字符 —— 已经不小了。
pub const RECALL_TOP_N: usize = 10;

/// `read_memory` 默认前后各取几条。
///
/// # ⚠️ 这个数配多少，取决于**一条 REM 多大**——而 REM 大小不是常数
///
/// 实测 t1 的库（417 条 REM，2026-11-07）：
///
/// | 分位 | 字符数 |
/// |---|---|
/// | P25 | 484 |
/// | **P50** | **734** |
/// | P90 | 1,529 |
/// | P100 | 3,253 |
/// 全库平均 839。
///
/// ## ⭐ 但平均值会**过期** —— REM 大小跟着 turn 长度走
///
/// 一个 turn 干了很多活（跑了一堆命令、读了一堆文件），提炼出的 REM 就大；
/// 聊两句就完的 turn，REM 就小。
///
/// 实测按时间切 5 段（旧→新）的平均：**712 / 711 / 701 / 1121 / 952**。
/// 再看尾部：
///
/// | 范围 | 平均字符 |
/// |---|---|
/// | 全库 | 839 |
/// | 最近 100 条 | 935 |
/// | 最近 50 条 | 1,124 |
/// | **最近 10 条** | **1,543** ← 全库平均的 1.8 倍 |
///
/// ⇒ **越近的越大**，而且这个趋势会持续 —— 库里不会自动变“整齐”。
///
/// ## ⚠️ 而 read_memory 恰恰最常用在**贵的那一端**
///
/// agent 想去看某条的“前因后果”，往往是刚想起、刚被提到的事 ——
/// 那些集中在 **recent 端**，而 recent 端恰好最贵。
///
/// 实测同一个窗口（前 10 + 中心 + 后 10 = 21 条）：
///
/// | 位置 | 21 条总字符 |
/// |---|---|
/// | 库中间 | 10,122 |
/// | **最新端** | **26,403** |
///
/// ⇒ **最需要查的时候最贵。**
///
/// ## 为什么还是敢给 10
///
/// 因为**边界消息兜得住**：窗口两端会写「上面还有 N 条更早的经历没显示」/
/// 「下面还有 N 条更晚」，agent 看到数字就知道自己没看全，随时能自己缩窗口。
/// 默认大一点的代价只是 token，默认小一点的代价是 **agent 要反复试**。
///
/// ⚠️ 但如果哪天发现 agent 频繁调 `read_memory` 却看不完，先调的不是这里，
/// 是它的**使用习惯**（先 `recall_memory` 缩小范围，再用小窗口看）。
pub const DEFAULT_WINDOW: usize = 10;

/// `memory_status` 看最近几天。
///
/// ## ⚠️ 14 → 30（#242，2026-11-09）
///
/// 14 天看不见「我的记忆是从哪开始的」—— t1 出生第 14 天时窗口刚好跨过出生点，
/// 第 15 天起就完全看不见「出生前」那一段了。
///
/// 30 天 ≈ 一个月，是「一眼看出大致形状」的最小窗口。
/// 代价：字符图一行 30 格，加上解释行约 **350 字符**（原来约 225）。
///
/// ⚠️ **这只是「图表显示几格」，不是「能看见多少」（#516）**——
/// 找空白起点时可以往回要更长的一段，见 [`activity_for_status`]。
pub const STATUS_DAYS: u64 = 30;

/// 回溯找空白起点时，最多往回要多少天。
///
/// ## 为什么有上限
///
/// `activity_by_day(days)` 内部是 **先 `all_rem()` 全量读、再分桶**，
/// 所以多要几天几乎零 IO 成本。但**桶数是实打实的分配**：
/// 没有上限的话，一个 `earliest` 坏成 `0` 的库会让这里要出
/// 五十六万个桶。
///
/// 10 年 = 3650 天。正常 agent 的记忆不会比这更长；
/// 真超过 10 年的库，报一个「≥ 3650 天」也是诚实答案。
const STATUS_BACKTRACK_MAX_DAYS: u64 = 3_650;

/// 工具名 —— **必须和 `PlatformToolset` 里的声明逐字一致**
/// （`tests/toolset_coverage.rs` 会拦）。
pub const RECALL_TOOL: &str = "recall_memory";
pub const STATUS_TOOL: &str = "memory_status";
pub const READ_TOOL: &str = "read_memory";

// ══════════════════════════════════════════════════════════
//  小工具
// ══════════════════════════════════════════════════════════

/// 现在（毫秒）。
///
/// ⚠️ 自己算而不是问 ides-core：`now_ms` 在 `ides_gnm::storage` 里，
/// 而 legion **不该为了一行 `SystemTime` 去多拉一条 `ides-gnm` 依赖**
/// （那正是 `public_api_tests` 在防的依赖泄漏）。
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 一天的量 → 一个柱状字符（**对数分档**）。
///
/// ## ⚠️ 为什么是对数，不是线性
///
/// 真实库一天的量跨度极大：实测 t1（482 条 / 15 天）—— 最少 1 条，最多 **91 条**。
///
/// 线性分档下，1-3 条的日子全会压成最低那一档，**看起来跟空白差不多**；
/// 而它们其实是「那天有记忆」。
///
/// 逐级翻倍之后，1 条和 91 条能在同一行里都看出来：
///
/// ```text
///  条数    1-2   3-4   5-8   9-16  17-32  33+
///  字符     ▁     ▂     ▃     ▄     ▅     ▆
/// ```
///
/// ⚠️ 最高的 ▆ 也代表 33 **以上** —— 柱高只表形状，**精确条数看峰值那行**。
fn bar_char(count: u32) -> char {
    const BARS: [char; 6] = ['▁', '▂', '▃', '▄', '▅', '▆'];
    if count == 0 {
        return ' ';
    }
    // ⚠️ `count == 1` 必须单独返回 —— `(1-1).ilog2()` 是对 0 取 log，
    //    **会 panic**（"argument of integer logarithm must be positive"）。
    //    2026-11-09 实测撞到：三条 judge4 测试全炸在这里，
    //    而它们 seed 的恰好是「一天一条」的库。
    if count == 1 {
        return BARS[0];
    }
    let idx = ((count - 1).ilog2() as usize).min(BARS.len() - 1);
    BARS[idx]
}

/// 把毫秒格式化成「10月25日」（**本地时区**）。
///
/// ⚠️ 用 `Local` 而不是 UTC：记忆是人的经历，人的一天是本地的一天。
/// 在北京凌晨 5 点写的记忆算**今天**，不是 UTC 的昨天。
fn fmt_day(ms: u64) -> String {
    chrono::DateTime::from_timestamp((ms / 1000) as i64, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%m月%d日")
                .to_string()
        })
        .unwrap_or_else(|| "<时间未知>".to_string())
}

/// 把毫秒格式化成「2026年10月26日 16:58」（**本地时区**）。
fn fmt_datetime(ms: u64) -> String {
    chrono::DateTime::from_timestamp((ms / 1000) as i64, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y年%m月%d日 %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "<时间未知>".to_string())
}

/// 解析一个时间参数 —— 收 **ISO 日期字符串**或**毫秒整数**。
///
/// ## 收哪种，为什么
///
/// 日期字符串（`"2026-10-26"`）和毫秒数都收：
///
/// | 调用方 | 给什么 |
/// |---|---|
/// | agent 读 `memory_status` 看到「10月26日」，照着传 | 字符串 |
/// | 程序算好了时间戳 | 毫秒 |
///
/// 只收毫秒的话，agent 得自己把「10月26日」换算成毫秒，而它算不对时区 ——
/// 那是最难查的一类错（差 8 小时，看起来像「那天少了几条」）。
///
/// ## ⚠️ 用**本地时区**，不是 UTC
///
/// 跟 `activity_by_day` / `fmt_day` 同一口径。记忆是人的经历，
/// 人的一天是本地的一天：北京凌晨 1 点写的记忆算**今天**，不是 UTC 的昨天。
///
/// 混用会漂移出「status 说这天 3 条，点进去只查到 2 条」——
/// 而且只在跨时区或凌晨时出现，最难查的那种。
fn parse_time_arg(v: &Value) -> Option<u64> {
    match v {
        // 毫秒整数
        Value::Number(n) => n.as_u64(),
        // 日期字符串
        Value::String(s) => {
            let s = s.trim();
            if s.is_empty() {
                return None;
            }
            // `%Y-%m-%d` ⇒ 本地时区那天的 00:00
            if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
                let dt = d.and_hms_opt(0, 0, 0)?;
                return chrono::Local
                    .from_local_datetime(&dt)
                    .single()
                    .map(|t| t.timestamp_millis() as u64);
            }
            // 完整时间戳也认
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
                return Some(dt.timestamp_millis() as u64);
            }
            None
        }
        _ => None,
    }
}

/// 把 `until` 的语义补成「**含当天整天**」。
///
/// ## ⚠️ 为什么必须做这一步
///
/// agent 说 `until: "2026-10-26"` 时，它的意思**一定是**
/// 「10 月 26 日这一整天」，不是「到 26 日零点为止」。
///
/// 而 `parse_time_arg` 把它解析成 26 日 00:00 ——
/// 直接用会**一条都查不到**（右开区间 `at_ms < 26日00:00`）。
///
/// ⇒ 传日期字符串时右边界要 `+1 天`；传毫秒数时不加
/// （那是调用方自己算好的精确边界，替它加会多算一天）。
fn until_inclusive_of_day(v: &Value) -> Option<u64> {
    match v {
        Value::String(s) => {
            let ms = parse_time_arg(v)?;
            // 只有纯日期形式才补一天
            if chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").is_ok() {
                Some(ms.saturating_add(DAY_MS))
            } else {
                Some(ms)
            }
        }
        // 毫秒是精确边界，不替调用方改
        _ => parse_time_arg(v),
    }
}

/// 解析参数。解析失败当空对象 —— **不 panic**。
///
/// ⚠️ 解析失败不能报错：模型偶尔会传 `{}`、空串、或者带 markdown 包裹的 JSON。
/// 报错会让 agent 反复重试同一个坏参数。当成「没传」比当成「你错了」好 ——
/// 必需参数缺失那条路自然会说清楚（见 [`pick_u64`]）。
fn parse_args(arguments: &str) -> Value {
    if arguments.trim().is_empty() {
        return Value::Object(Default::default());
    }
    serde_json::from_str(arguments).unwrap_or_else(|_| Value::Object(Default::default()))
}

/// 抠一个 u64。
///
/// ⚠️ **同时认数字和字符串**：记忆 id 是 HLC raw（18-20 位），
/// 有些模型会把它当字符串传（`"117573627864285185"`）。
/// 只认数字会让它「抄对了却报参数错」，而那种错**看起来像它抄错了**。
fn pick_u64(v: &Value, key: &str) -> Option<u64> {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

// ══════════════════════════════════════════════════════════
//  渲染：SearchReport → 给 agent 看的文本
// ══════════════════════════════════════════════════════════

// ══════════════════════════════════════════════════════════
//  「为什么是它」—— 检索词的底 + 每条靠什么词进来
// ══════════════════════════════════════════════════════════

/// 渲染「这次拆出了哪些检索词，各自在库里有多少条含它」。
///
/// ## ⭐ 为什么给这个（煊 2026-11-09）
///
/// > 不让「排序骗」，同时让 agent 知道自己的某个关键字有多少命中，有个底。
///
/// 典型现场（真实库，473 条）：
///
/// ```text
/// query = 「shi 说好 约定」
/// 分词 = shi(35) / 好(186) / 约定(11)
/// ```
///
/// `好` 在 186 条里出现过（39%）—— 它算命中，但贡献的分数极低。
/// agent 看不到这个数，就会把「靠『好』混进来」的条当成真的跟「shi 约定」有关。
///
/// ## ⚠️ 这里**不给阈值**、不说「太常见」
///
/// 一旦定了阈值（比如 df/N > 0.2 就叫「虚词」），就是我又拍了一个数，
/// 而这个词到底算不算滥，agent 看两个数（df 和总数）自己能判。
///
/// 这也是「不给结论、给数据」的一贯做法：
/// **我只告诉你它出现了多少次，不替你决定这意味着什么。**
///
/// ## ⚠️ 分数不等于置信
///
/// `score = Σ idf(命中的词)` —— 它只代表**关键词命中的分布**：
/// 命中的词越罕见，分越高。它**不是**「这条有多相关」的置信度。
/// 所以这里只列词和 df，**一个分数都不往出报**。
fn render_query_terms(report: &SearchReport) -> Option<String> {
    if report.token_stats.is_empty() {
        return None;
    }

    let missing: Vec<&str> = report
        .token_stats
        .iter()
        .filter(|t| t.df == 0)
        .map(|t| t.token.as_str())
        .collect();

    let mut out = String::new();
    if report.token_stats.iter().any(|t| t.df > 0) {
        // 按 df 降序 —— **最常见的词排最前面**，一眼就能看见谁是烂词。
        //
        // ⚠️ 不是拍阈值说「df>N 就叫虚词」—— 只是把最容易骗人的东西
        //    放到最显眼的位置，判断留给 agent。
        let mut sorted: Vec<(String, usize)> = report
            .token_stats
            .iter()
            .filter(|t| t.df > 0)
            .map(|t| (t.token.clone(), t.df))
            .collect();
        sorted.sort_by_key(|(_, df)| std::cmp::Reverse(*df));

        let parts: Vec<String> = sorted.iter().map(|(t, df)| format!("{t}({df})")).collect();
        out.push_str(&format!(
            "检索词（括号=库里有几条含它，共 {} 条）：{}\n",
            report.stored,
            parts.join(" · ")
        ));
        // ⚠️ 这句是**解释怎么读这两个数**，不是给结论。
        //    没有它，agent 看到 `好(186)` 未必意识到「186 条里都有它」。
        out.push_str("（数字越大 = 这个词越常见 = 单独命中它说明的越少）\n");
    }
    // ⚠️ df=0 单独说：那不是「这个词不够好」，是**库里根本没有这个词**。
    //    两者对 agent 的含义完全不同：前者该换个说法，后者说明这个说法
    //    从来没在你记忆里出现过。
    if !missing.is_empty() {
        out.push_str(&format!(
            "⚠️ 这些词库里一条都没有（不是你搜错了，是记忆里没这个说法）：{}\n",
            missing.join(" · ")
        ));
    }

    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// 这一条是靠哪些词进来的。
///
/// ## ⭐ 为什么需要它
///
/// 分数降序只能告诉你「谁在前面」，不能告诉你**为什么在前面**。
/// 而真实情况下常见的两种截然不同：
///
/// ```text
/// 〔命中：只读边界·memoryquery·memory〕  ← 强锚点全中，值得看
/// 〔命中：好〕                          ← 只靠一个烂词进来，基本无关
/// ```
///
/// 不标出来，这两条在 agent 眼里长得一模一样。
///
/// ## ⚠️ 只在「没命中全部有效检索词」时标
///
/// 全命中是**默认状态**（所有词都中，它自然排前面）——
/// 给 10 条都标上「全中」是噪音，而且占位置。
/// 标记的价值在于**区分**：只标少数派。
///
/// `effective_tokens` 必须是 df > 0 的那些：
/// df=0 的词永远不会被命中，拿它算「全部」会导致**永远不省略**。
fn hit_reason(matched: &[String], effective_tokens: &[String]) -> Option<String> {
    if matched.is_empty() {
        return None;
    }
    let all_hit = !effective_tokens.is_empty()
        && effective_tokens
            .iter()
            .all(|t| matched.iter().any(|m| m == t));
    if all_hit {
        return None;
    }
    Some(matched.join("·"))
}

/// 把一次检索渲染成工具结果。
///
/// 四档分开处理，**每档措辞不同**（见文件头那张表）。
///
/// `window` 非空表示这是**按时间查**（`#242`）—— 措辞要跟着变：
/// 「这段时间」而不是「与某个词相关」，因为时间模式下根本没有关键词。
fn render_recall(query: &str, window: Option<&str>, report: &SearchReport) -> String {
    let now = now_ms();
    let mut out = String::with_capacity(2048);
    out.push_str("<memory_recall>\n");

    match report.status {
        // ① 库是空的 —— 和「没搜到」是两件事（那个是库里有、这次没关联）
        RecallStatus::Empty => {
            out.push_str(
                "记忆库还是空的 —— 还没有任何经历被提炼出来。\
                 （不是「你没搜到」，是**还没有东西可搜**）\n",
            );
            out.push_str("</memory_recall>");
            return out;
        }

        // ② 库里有，但这个词一条都没关联上，也没有近似候选
        RecallStatus::Unmatched => {
            out.push_str(&format!(
                "没有找到与「{query}」相关的记忆。\n\
                 （库里共 {} 条记忆，但没有一条跟这个词有关）\n",
                report.stored
            ));
            out.push_str("</memory_recall>");
            return out;
        }

        // ③ 库里有，没命中，**但有近似候选** —— 只给提示，不给内容
        //
        //    ⚠️ 必须标明「这是猜的」：候选字撞上了不等于语义对上了。
        //       10-27 那次就是「给了 6 条不相关的，还说得像真的」。
        RecallStatus::DidYouMean => {
            out.push_str(&format!(
                "关于「{query}」，库里有 {} 条记忆，但这次没对上。\n",
                report.stored
            ));
            if !report.did_you_mean.is_empty() {
                out.push_str(&format!(
                    "也许你要找的是：{} —— ⚠️ 这是按近似匹配**猜**的，不是确认。\n",
                    report.did_you_mean.join(" / ")
                ));
            }
            out.push_str("（可以换个说法再搜，或者直接开始新话题）\n");
            out.push_str("</memory_recall>");
            return out;
        }

        // ⑤ 时间窗有效，但窗内一条都没有（#23）
        //
        // ⚠️ 必须和 Unmatched 分开：那个是「换关键词」，这个是「换时间段」。
        //    复用同一句措辞会让 agent 去改词，而它真正该做的是看别的时间。
        RecallStatus::EmptyRange => {
            let scope = match (query.is_empty(), window) {
                (_, Some(w)) if !query.is_empty() => format!("「{query}」在 {} 这段时间", w),
                (_, Some(w)) => format!("{} 这段时间", w),
                _ => "这个时间范围".to_string(),
            };
            out.push_str(&format!(
                "{scope}里没有记忆。\n\
                 （库里共 {} 条记忆 —— 不是你搜错了，是**这段时间没有经历**）\n\
                 （换个时间段试试，或者不传时间范围直接按词查）\n",
                report.stored
            ));
            out.push_str("</memory_recall>");
            return out;
        }

        // ④ 命中了
        RecallStatus::Matched => {}
    }

    // ── 态势头 ──
    //
    // ⚠️「共 N 条、本次 K 条、**不是全部**」是判据级的：
    //    不写这句，agent 会把 top_k 截断当「就这几条」，
    //    然后基于不完整的信息下结论（老代码 #568 那个毛病）。
    let scope = if report.exhaustive {
        format!("就这 {} 条（已全部）", report.matched)
    } else {
        format!(
            "共 {} 条命中，本次给 {} 条（**不是全部**）",
            report.matched,
            report.hits.len()
        )
    };
    // 时间模式说「这段时间」，关键词模式说「命中」—— 两者含义不同
    let head = match window {
        Some(w) => format!(
            "态势：库里有 {} 条记忆，{} 这段时间里{}。\n",
            report.stored, w, scope
        ),
        None => format!("态势：库里有 {} 条记忆，{}。\n", report.stored, scope),
    };
    out.push_str(&head);

    // 反向撞命中的实体 —— 比 token 碎片命中更硬，值得单独说
    if !report.matched_entities.is_empty() {
        out.push_str(&format!(
            "（直接命中的实体：{}）\n",
            report.matched_entities.join(" / ")
        ));
    }

    // ── ⭐ 检索词的底（#263 后续，煊 2026-11-09）──
    //
    // 让 agent 知道每个词在库里有多少条含它 —— 有的词（如「好」）
    // 在库里几百条都有，它算命中但基本不说明什么。
    if let Some(terms) = render_query_terms(report) {
        out.push_str(&terms);
    }

    out.push_str("---\n");

    // 有效检索词（df > 0）—— 拿来判「这条是不是全命中」
    let effective: Vec<String> = report
        .token_stats
        .iter()
        .filter(|t| t.df > 0)
        .map(|t| t.token.clone())
        .collect();

    for (i, hit) in report.hits.iter().enumerate() {
        out.push_str(&format!("{}. ", i + 1));
        // ⭐ 为什么这条在这 —— 只标「没全中」的，全中是默认状态
        if let Some(reason) = hit_reason(&hit.matched, &effective) {
            out.push_str(&format!("〔命中：{reason}〕 ", reason = reason));
        }
        out.push_str(&hit.narrative.render_with_age(now));
        // ⭐ 带 id —— 这是 read_memory 的唯一入口
        //
        // ⚠️ 用**完整** u64（18-20 位），不用短形式：
        //    短形式会碰撞，而「读错一条记忆的前后文」比「多打几个字符」代价大得多。
        out.push_str(&format!(" 〔id={}〕", hit.narrative.id));
        out.push('\n');
    }

    out.push_str("---\n");
    // ⚠️ 这句必须是**真工具名** `read_memory`。
    //    ides-core 的 `render_recall` 这里写的是 `read_rem`（trait 方法名），
    //    agent 照着调会撞 unknown tool —— 已报 ides-core#19。
    out.push_str(
        "（想了解某条的**前因后果**，用 `read_memory` 传它的 id，\
         会返回那条前后各若干条经历。）\n",
    );
    out.push_str("</memory_recall>");
    out
}

/// 把「前因后果」窗口渲染成工具结果。
///
/// ⚠️ **两端的「还有 N 条」是判据级的**：不写的话，agent 会以为
/// 「前面没有了」＝「记忆从这里开始」，那是**错误的世界认知**。
fn render_window(w: &RemWindow) -> String {
    let now = now_ms();
    let mut out = String::with_capacity(1024);
    out.push_str("<memory_window>\n");

    if w.reached_start() {
        out.push_str("（这已经是最早的经历了 —— 前面真的没有了）\n");
    } else {
        out.push_str(&format!(
            "（上面还有 {} 条更早的经历没显示）\n",
            w.more_before
        ));
    }

    for n in &w.before {
        out.push_str(&n.render_with_age(now));
        out.push('\n');
    }

    if let Some(t) = &w.target {
        // ⭐ 标出中心 —— 否则 agent 分不清「哪条是我问的」
        out.push_str("▶ ");
        out.push_str(&t.render_with_age(now));
        out.push_str("   ← 你问的就是这条\n");
    }

    for n in &w.after {
        out.push_str(&n.render_with_age(now));
        out.push('\n');
    }

    if w.reached_end() {
        out.push_str("（这已经是最新的经历了 —— 后面真的没有了）\n");
    } else {
        out.push_str(&format!(
            "（下面还有 {} 条更晚的经历没显示）\n",
            w.more_after
        ));
    }

    out.push_str("</memory_window>");
    out
}

// ══════════════════════════════════════════════════════════
//  memory_status：视角数据（不塞内容）
// ══════════════════════════════════════════════════════════

/// 一天 = 86400000 毫秒。
///
/// ⚠️ 自己定这个常量而不是从 ides-gnm 引 —— 理由同 [`now_ms`]：
/// legion 不该为了一个常数多一条依赖。
const DAY_MS: u64 = 86_400_000;

/// 窗口里「0 天」的两种来源 —— 对 agent 的含义**完全相反**。
///
/// | 种类 | agent 该做什么 |
/// |---|---|
/// | `PreBirth` | **什么都不用做** —— 那时候没有你，搜也搜不到 |
/// | `Blank` | **值得去搜** —— 可能有没被提炼的东西 |
///
/// 合并成一句「没有记忆」，agent 就会去搜一段根本不存在的历史。
/// 这比不报更坏：它制造了一个**假的世界认知**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ZeroKind {
    /// 早于最早一条 REM —— 那时还没出生。
    PreBirth,
    /// 活过、但那几天一条 REM 都没有。
    Blank,
}

/// 一段连续的「0 天」。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ZeroRun {
    kind: ZeroKind,
    /// 这一段的**第一天**（本地 00:00 毫秒）。
    start_ms: u64,
    /// 连续几天。
    days: usize,
}

/// 这一天是不是「出生前」—— 即它的**最后一毫秒**也早于最早那条 REM。
///
/// ## ⚠️ 为什么是 `day_start + DAY <= earliest` 而不是 `day_start < earliest`
///
/// `earliest` 是**精确到毫秒**的时刻（如 `10-26 16:58`），
/// 而桶的 `day_start` 是那天 `00:00`。
///
/// 用 `day_start < earliest` 会把**出生那一天本身**判成出生前
/// （`10-26 00:00 < 10-26 16:58` 成立）—— 但那天明明有记忆。
/// 实际上那天 `count > 0` 走不到这里，可一旦分桶口径变了
/// （比如 `earliest` 来自另一个 store），这个判断就会悄悄错一天。
///
/// `day_start + DAY <= earliest` 说的是「这一整天结束之前就出生了」——
/// 语义正确，且**不依赖「那天 count 一定 > 0」这个巧合**。
///
/// ## ⚠️ `earliest == None` 时一律返回 false
///
/// 读不出最早时间就**不能断言**「那些天还没出生」。
/// 保守方向是「宁可多报空白」—— 报多了 agent 最多白搜一次，
/// 报少了 agent 会以为自己记得全。
fn is_pre_birth(day_start_ms: u64, earliest_ms: Option<u64>) -> bool {
    match earliest_ms {
        Some(e) => day_start_ms.saturating_add(DAY_MS) <= e,
        None => false,
    }
}

/// 毫秒 → **本地日期**（只用于算「活过多少天」）。
///
/// ⚠️ 用 `NaiveDate` 相减而不是拿毫秒除 `DAY_MS`：
/// 夏令时切换那天只有 23 或 25 小时，按固定 86400000 除会**算错一天**。
/// 这也是 ides-core 的 `bucket_by_day` 用 `NaiveDate` 做桶 key 的同一个理由。
fn local_date(ms: u64) -> Option<chrono::NaiveDate> {
    chrono::DateTime::from_timestamp((ms / 1000) as i64, 0)
        .map(|dt| dt.with_timezone(&chrono::Local).date_naive())
}

/// 把 `activity_by_day` 里的 0 天**合并成连续段**，并按「出生前 / 真空白」分开。
///
/// ## ⚠️ 为什么必须合并
///
/// 逐天列 14 行「10月11日没有记忆 / 10月12日没有记忆 / …」是噪音；
/// 而「连续 5 天没有记忆」是一句话就说得清的**事实**。
///
/// ## ⚠️ 为什么不能用「总数 − 有记忆的天数」推
///
/// 那样只知道**一共空几天**，不知道**空在哪**。
/// 而「空在哪」才是 agent 决定「要不要去搜那一段」的依据 ——
/// 这正是四象限 ④（不知道自己不知道）的全部意义。
///
/// ## ⭐ 为什么必须收 `earliest_ms`（#263）
///
/// 上一版没这个参数，于是窗口里**出生前**的天全被报成「没有记忆」。
/// 真实现场：2026-11-07 seq 2126，t1 的库最早一条是 `10-26 16:58`，
/// `STATUS_DAYS = 14`，窗口起点 `10-25` —— 报了「10月25日 这一天没有记忆」。
/// **10/25 在出生前，那不是空白。**
fn zero_runs(activity: &[(u64, u32)], earliest_ms: Option<u64>) -> Vec<ZeroRun> {
    let mut out: Vec<ZeroRun> = Vec::new();
    let mut cur: Option<ZeroRun> = None;

    for (ms, count) in activity {
        let kind = if *count > 0 {
            None
        } else if is_pre_birth(*ms, earliest_ms) {
            Some(ZeroKind::PreBirth)
        } else {
            Some(ZeroKind::Blank)
        };

        match kind {
            Some(k) => match &mut cur {
                // 同一种 0 连续 ⇒ 并进同一段
                Some(r) if r.kind == k => r.days += 1,
                // 换了种类（出生前 → 真空白）⇒ 收掉上一段，开新段
                _ => {
                    if let Some(r) = cur.take() {
                        out.push(r);
                    }
                    cur = Some(ZeroRun {
                        kind: k,
                        start_ms: *ms,
                        days: 1,
                    });
                }
            },
            None => {
                if let Some(r) = cur.take() {
                    out.push(r);
                }
            }
        }
    }
    if let Some(r) = cur {
        out.push(r);
    }

    out
}

/// 给 `memory_status` 取"看得到的窗口" —— **窗口被戳断时自动往回扩**（#516）。
///
/// ## 要解决的问题
///
/// `activity_by_day(STATUS_DAYS)` 只能看见最近 30 天。若**窗口第一天就是真空白**，
/// 那一片空白到底从哪天开始 —— **从这 30 个桶里永远看不出来**。
///
/// 真实现场（2026-11-14，rush 的库 4187 条）：
///
/// ```text
/// 最后一条：10月10日 21:11        下一条：11月14日 18:44
/// 旧输出：「从 10月16日 起连续 29 天没有记忆」   ← 10月16日 是窗口首日，不是空白起点
/// ```
///
/// 而 `render_status` 自己的注释写着「空在哪才是 agent 决定要不要去搜那一段的依据」——
/// 起点少报 6 天，agent 搜的就是**错的范围**。
///
/// ## 为什么扩窗几乎不要钱
///
/// `activity_by_day` 的实现是：
///
/// ```text
/// activity_by_day(days) = bucket_by_day(&all_rem()?, days, now)
/// ```
///
/// **全量读 + 分桶**。多要 30 天只是多几十个空桶，不多读一字节。
///
/// ## 什么时候不扩
///
/// 窗口第一天**不是真空白** ⇒ 空白找不到头只可能是「被有记忆的天挡住」⇒ 没截断，原样返回：
///
/// - 那天 `count > 0` —— 空白在这里就断了，看得见
/// - 那天是 `PreBirth` —— 撞到出生了，也看得见
fn activity_for_status(
    memory: &LegionMemoryView,
    days: u64,
    earliest_ms: Option<u64>,
) -> Result<Vec<(u64, u32)>> {
    let activity = memory.activity_by_day(days)?;
    let Some(&(head_ms, head_count)) = activity.first() else {
        return Ok(activity);
    };

    // 头非空白 ⇒ 没被戳断
    if head_count > 0 || is_pre_birth(head_ms, earliest_ms) {
        return Ok(activity);
    }

    // 头是真空白 ⇒ 往回扩。要够长才能看到「最早一条」所在的那天。
    let Some(earliest) = earliest_ms else {
        // ⚠️ 读不出最早时间就**不猜**——保持原窗口，宁可少报（空白段会被标成
        //    「从窗口首日起」，那也是诚实的：我们确实不知道它真从哪天起）。
        return Ok(activity);
    };

    // 从最早一条到今天需要多少天。`+2`：首尾各取整一天。
    let need = now_ms().saturating_sub(earliest) / DAY_MS + 2;
    let wider = need.clamp(days, STATUS_BACKTRACK_MAX_DAYS);
    if wider <= days {
        // 库没那么老，原窗口已经盖到出生了，再要也一样
        return Ok(activity);
    }

    memory.activity_by_day(wider)
}

/// 渲染「我的记忆体状态」。
///
/// ## ⭐ 为什么不塞「最近的经历」
///
/// ides-core 的 `status()` 会附上最近若干条内容（实测 t1 的库：5565 字符）。
/// **但 agent 每轮已经在 `recent_experiences()` 里拿到 5 万字符的近期经历了**
/// —— 再在 status 里给一遍是**同一批内容的第二次投递**。
///
/// ⇒ 这个工具的职责是「**我有多少、哪段是空的**」，不是「给我看内容」。
/// 要看内容用 `recall_memory`（按话题）或 `read_memory`（按位置）。
///
/// ## ⭐ 两个窗口，别撚（#516）
///
/// | 窗口 | 谁决定的 | 干什么 |
/// |---|---|---|
/// | `activity`（可能很长） | [`activity_for_status`] | **找真实起点** —— 空白段、出生前段、「活过多少天」 |
/// | `chart_days`（恒为 `STATUS_DAYS`） | #242 | **只画图** —— 一行最多 30 格 |
///
/// 为什么不能合成一个：为了看见起点就把 130 天全画出来，那一行回到
/// #242 修掉的那个毛病（一行几十格，一眼看不出形状）。
/// 反之只画 30 格却不往回看，就是本条要修的错。
fn render_status(
    total: usize,
    earliest_ms: Option<u64>,
    activity: &[(u64, u32)],
    chart_days: usize,
) -> String {
    let mut out = String::with_capacity(512);
    out.push_str("<memory_status>\n");

    if total == 0 {
        out.push_str(
            "记忆库还是空的 —— 还没有任何经历被提炼出来。\n\
             （不是「你没搜到」，是**还没有东西可搜**）\n",
        );
        out.push_str("</memory_status>");
        return out;
    }

    match earliest_ms {
        Some(ms) => out.push_str(&format!(
            "共 {total} 条经历，最早一条是 {}。\n",
            fmt_datetime(ms)
        )),
        // ⚠️ 有 REM 但读不出最早时间 —— 如实说，别编一个
        None => out.push_str(&format!("共 {total} 条经历（最早那条的时间读不出来）。\n")),
    }

    if activity.is_empty() {
        out.push_str("（按天统计不可用）\n");
        out.push_str("</memory_status>");
        return out;
    }

    // ── ⭐⭐ 两种 0 分开算（#263）──
    //
    // 出生前的天**不进分母**：说「3 / 14 天」会被读成「11 天没记忆」，
    // 而真相是那 11 天你还没出生。分母只算「你活过的日子」。
    let runs = zero_runs(activity, earliest_ms);
    let pre_birth_days: usize = runs
        .iter()
        .filter(|r| r.kind == ZeroKind::PreBirth)
        .map(|r| r.days)
        .sum();

    // ⭐ 「活过多少天」= 从**出生那天**到**窗口最后一天**，含两端（#516）。
    //
    // ⚠️ 旧写法 `activity.len() - pre_birth_days` 藏了一个假设：
    //    **出生在窗口内**。出生在窗口外时 `pre_birth_days == 0`，
    //    分母直接等于窗口长度 —— 实测 rush 的库就变成「活过 30 天」（真实 132）。
    //
    // 用真实日期相减，两种情形自动统一：窗口内有出生 ⇒ 结果跟旧写法一样。
    let lived_days = match (
        earliest_ms.and_then(local_date),
        activity.last().and_then(|(ms, _)| local_date(*ms)),
    ) {
        (Some(birth), Some(last)) => {
            (last.signed_duration_since(birth).num_days().max(0) as usize) + 1
        }
        // 读不出日期就不硬算 —— 退回旧口径，宁可少报
        _ => activity.len().saturating_sub(pre_birth_days),
    };
    let filled = activity.iter().filter(|(_, c)| *c > 0).count();

    // ── ⭐⭐ 字符图（#242）—— 一眼看出形状，不是一堆文字统计 ──
    //
    // 30 行表格吃掉 30 行上下文；一行图是**二维压缩**：形状一眼可见。
    //
    // ⚠️ 只取**尾巴** `chart_days` 格：`activity` 可能为了找起点回溯到很久前，
    //    但图表宽度是 #242 定的，不能跟着往回长。
    let chart_from = activity.len().saturating_sub(chart_days);
    let chart_slice = &activity[chart_from..];
    let first_day = chart_slice.first().map(|(ms, _)| *ms).unwrap_or(0);
    let last_day = chart_slice.last().map(|(ms, _)| *ms).unwrap_or(0);

    // 每一格：出生前 ─ / 真空白 · / 有记忆 ▁▂▃▄▅▆
    let chart: String = chart_slice
        .iter()
        .map(|(ms, count)| {
            if *count > 0 {
                bar_char(*count)
            } else if is_pre_birth(*ms, earliest_ms) {
                '─'
            } else {
                '·'
            }
        })
        .collect();

    out.push_str(&format!(
        "\n最近 {} 天（{} → {}，每格 1 天）\n  {}\n",
        chart_slice.len(),
        fmt_day(first_day),
        fmt_day(last_day),
        chart
    ));

    // 峰值 —— 「哪天最多」是态势的一部分（柱高只表形状，精确数看这里）
    // ⚠️ 在**图表那段**里找峰值，跟图上看到的一致；用全窗口会报出一个图上没有的日子。
    if let Some((peak_ms, peak_n)) = chart_slice.iter().max_by_key(|(_, c)| *c) {
        if *peak_n > 0 {
            out.push_str(&format!("  峰值 {peak_n} 条（{}）\n", fmt_day(*peak_ms)));
        }
    }

    out.push_str("  图例：─ 出生前 · 真空白 ▁▂▃▄▅▆ 有记忆（逐级翻倍）\n");

    // ⚠️ 今天没过完必须说 —— 否则 agent 会把「今天才 2 条」
    //    当成终态，然后据此判断「今天很闲」。
    if let Some((today_ms, today_n)) = activity.last() {
        let is_today = {
            let today = fmt_day(now_ms());
            fmt_day(*today_ms) == today
        };
        if is_today {
            out.push_str(&format!(
                "  · 今天（{}）还没过完，{today_n} 条不是最终数\n",
                fmt_day(*today_ms)
            ));
        }
    }

    out.push_str(&format!("\n有记忆 {filled} 天 / 活过 {lived_days} 天\n"));

    // ── 出生前（**不是空白**，是「那时候还没有你」）──
    let pre_birth: Vec<&ZeroRun> = runs
        .iter()
        .filter(|r| r.kind == ZeroKind::PreBirth)
        .collect();
    for r in &pre_birth {
        let when = fmt_day(r.start_ms);
        if r.days == 1 {
            out.push_str(&format!(
                "· {when} 在你出生前 —— 那时候还没有你，不是空白\n"
            ));
        } else {
            let last = fmt_day(r.start_ms + (r.days as u64 - 1) * DAY_MS);
            out.push_str(&format!(
                "· {when} – {last} 共 {} 天在你出生前 —— 那时候还没有你，不是空白\n",
                r.days
            ));
        }
    }
    // ⚠️ `earliest_ms == None` 时 `is_pre_birth` 一律 false，
    //    所以这里**不会**出现猜出来的「出生前」—— 宁可当空白报。

    // ── ⭐⭐ 真空白段（四象限 ④ 的唯一出口）──
    let blanks: Vec<&ZeroRun> = runs.iter().filter(|r| r.kind == ZeroKind::Blank).collect();
    if blanks.is_empty() {
        if pre_birth.is_empty() {
            out.push_str("（这段日子里每天都有记忆，没有空白）\n");
        } else {
            out.push_str("（活过的日子里每天都有记忆，没有空白）\n");
        }
    } else {
        for b in &blanks {
            let when = fmt_day(b.start_ms);
            if b.days == 1 {
                out.push_str(&format!("⚠️ {when} 这一天没有记忆\n"));
            } else {
                out.push_str(&format!("⚠️ 从 {when} 起连续 {} 天没有记忆\n", b.days));
            }
        }
        out.push_str(
            "（⚠️ 空白不等于「没发生事」—— 可能是那几天没聊，也可能是没被提炼。\n\
              不确定的话，可以用 recall_memory 换个词试试。）\n",
        );
    }

    out.push_str("\n（要看内容：recall_memory 按话题查，read_memory 按位置取前后文）\n");
    out.push_str("</memory_status>");
    out
}

// ══════════════════════════════════════════════════════════
//  三个工具
// ══════════════════════════════════════════════════════════

/// `recall_memory` —— 按关键词查自己的记忆。
pub struct LegionRecallMemoryTool {
    memory: LegionMemoryView,
}

impl LegionRecallMemoryTool {
    pub fn new(memory: LegionMemoryView) -> Self {
        Self { memory }
    }
}

#[async_trait]
impl Tool for LegionRecallMemoryTool {
    fn spec(&self) -> ToolSpec {
        platform_spec(RECALL_TOOL)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments);

        let query = args
            .get("query")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());

        let since_ms = args.get("since").and_then(parse_time_arg);
        let until_ms = args.get("until").and_then(until_inclusive_of_day);
        let has_window = since_ms.is_some() || until_ms.is_some();

        // ⚠️ 两个都不给 ⇒ 报错，**不许默认把全库倒出来**（#242 判据 1）
        //
        //    全库 482 条 ≈ 54 万字符。静默倒出来会撑爆上下文，
        //    而 agent 完全不知道自己触发了什么。
        if query.is_none() && !has_window {
            return Ok("参数里既没有 query 也没有时间范围。\n\
                 · 按话题查：{\"query\": \"某个词\"}\n\
                 · 按时间查：{\"since\": \"2026-10-26\", \"until\": \"2026-10-26\"}\n\
                 （不能两个都不给 —— 那等于把整个记忆库倒出来）"
                .to_string());
        }

        let offset = pick_u64(&args, "offset").unwrap_or(0) as usize;
        let limit = pick_u64(&args, "limit").unwrap_or(RECALL_TOP_N as u64) as usize;

        let req = SearchRequest {
            query: query.map(|s| s.to_string()),
            since_ms,
            until_ms,
            offset,
            limit: limit.max(1),
        };

        let report = self.memory.recall(&req)?;

        // 时间范围的描述（给渲染层用措辞）
        let window = has_window.then(|| {
            format!(
                "{} → {}",
                since_ms.map(fmt_day).unwrap_or_else(|| "最早".to_string()),
                // 右开边界，显示时退一天才符合人的直觉
                until_ms
                    .map(|u| fmt_day(u.saturating_sub(1)))
                    .unwrap_or_else(|| "现在".to_string())
            )
        });

        Ok(render_recall(
            query.unwrap_or(""),
            window.as_deref(),
            &report,
        ))
    }
}

/// `read_memory` —— 看某条记忆的前因后果。
pub struct LegionReadMemoryTool {
    memory: LegionMemoryView,
}

impl LegionReadMemoryTool {
    pub fn new(memory: LegionMemoryView) -> Self {
        Self { memory }
    }
}

#[async_trait]
impl Tool for LegionReadMemoryTool {
    fn spec(&self) -> ToolSpec {
        platform_spec(READ_TOOL)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments);

        let Some(id) = pick_u64(&args, "id") else {
            return Ok(format!(
                "参数里没有有效的 id（需要整数）—— 用 {} 返回的 〔id=...〕",
                RECALL_TOOL
            ));
        };

        let back = pick_u64(&args, "back").unwrap_or(DEFAULT_WINDOW as u64) as usize;
        let forward = pick_u64(&args, "forward").unwrap_or(DEFAULT_WINDOW as u64) as usize;

        match self.memory.read_rem(id, back, forward)? {
            Some(w) => Ok(render_window(&w)),
            // ⚠️ 说清「查不到」而不是「没有前因后果」——
            //    前者是 id 错了，后者会误导 agent 以为那件事是孤立事件。
            None => Ok(format!(
                "记忆里没有 id={id} 这条（可能抄错了）—— 重新 {} 拿准 id",
                RECALL_TOOL
            )),
        }
    }
}

/// `memory_status` —— 我的记忆体状态（有多少、哪段是空的）。
pub struct LegionMemoryStatusTool {
    memory: LegionMemoryView,
}

impl LegionMemoryStatusTool {
    pub fn new(memory: LegionMemoryView) -> Self {
        Self { memory }
    }
}

#[async_trait]
impl Tool for LegionMemoryStatusTool {
    fn spec(&self) -> ToolSpec {
        platform_spec(STATUS_TOOL)
    }

    async fn call(&self, _arguments: &str) -> Result<String> {
        let total = self.memory.rem_count()?;
        let earliest = self.memory.earliest_rem_ms()?;
        // ⚠️ 不是 `activity_by_day(STATUS_DAYS)` —— 窗口被戳断时它看不见起点（#516）。
        let activity = activity_for_status(&self.memory, STATUS_DAYS, earliest)?;
        Ok(render_status(
            total,
            earliest,
            &activity,
            STATUS_DAYS as usize,
        ))
    }
}
