//! **记忆三件套的判据测试** —— 验「agent 实际拿到什么」，不是「内部状态对不对」。
//!
//! # 为什么单独立一个文件
//!
//! `toolset_coverage.rs` 验的是「声明 ↔ 执行体对账」（工具**存在**）。
//! 这个文件验的是「调下去给什么」（工具**说人话吗、诚实吗**）。
//!
//! 两条完全不同的判据，混在一起会让人以为「覆盖了」。
//!
//! # 判据来源
//!
//! | # | 判据 | 来自 |
//! |---|---|---|
//! | 1 | 查不存在的词 → 明确说「没有找到」，**不许硬凑内容** | 2026-10-27 实测：当时硬凑 6 条不相关的、还说「已全部」、免责声明消失 |
//! | 2 | 传不存在的 id → 说「没有这条（可能抄错了）」 | 不能返回空窗口 —— 那会让 agent 以为那件事是孤立事件 |
//! | 3 | 窗口到最早/最新 → 明说「已经是最早/最新的了」 | ⚠️ 沉默 = agent 以为「记忆从这里开始」，那是**错误的世界认知** |
//! | 4 | `memory_status` 有空白天 → 报「连续 X 天没有记忆」 | 四象限 ④ 的唯一出口。只报总数等于没说 |
//! | 5 | 不能空转 —— 每条测试都**seed 真 REM** 再查 | 「只 open 一次」那批测试抓不到第二次 open 的 bug |

use std::sync::Arc;

// ⚠️ `MemoryQuery` 必须 import：`recent_rem` / `rem_count` 是它的方法，
//    而这里用的是**具体类型** `InMemoryStore`（不是 `dyn Store`）——
//    具体类型上调 trait 方法，trait 得在 scope 里。
use ides_core::gnm::{InMemoryStore, MemoryQuery, Store};
use ides_core::tool::Tool;
use legion_ides::memory_tools::{
    LegionMemoryStatusTool, LegionReadMemoryTool, LegionRecallMemoryTool, DEFAULT_WINDOW,
    STATUS_DAYS,
};
use legion_ides::memory_view::LegionMemoryView;

const DAY: u64 = 86_400_000;

/// 「现在」（毫秒）。
///
/// ⚠️ **必须真取**，不能写死常量 —— `memory_status` 的 `activity_by_day` 是
/// 按**真实今天**往回数 14 天分桶的。写死一个日期的话，那条判据测的是
/// 「某个历史时刻」而不是「现在」，就会假绿/假红。
///
/// （我第一版写了个常量，算错了一年 —— 数据全落在「最近 14 天」之外，
///   `judge4_status_no_false_blank` 立刻红了。**这就是判据的作用。**）
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 造一个装了 `n` 条 REM 的视图，第 i 条在 `now() - i*DAY`。
///
/// ⚠️ **必须真 seed**（判据 5）：空库上跑出来的结果不构成证据 ——
/// 它只能证明「空的时候说空」，证明不了「有内容时说对」。
/// 往 store 里种一条 REM，时间戳是 `at_ms`（**毫秒**）。
///
/// ## ⚠️ 为什么是 `at_ms << 16` 而不是直接传毫秒
///
/// `Store::append_rem(text, at_id)` 收的第二个参数是 **HLC raw**，不是毫秒。
/// ides-gnm 的编码是（见其 `storage` 文档）：
///
/// ```text
/// raw >> 16  = 毫秒
/// raw << 16  = 从毫秒构造（逻辑位 0）
/// ```
///
/// ⚠️ 这里**自己复制了这条编码规则**（legion 不该为测试去依赖 ides-gnm）。
/// 所以紧接着有一条**自我校验**：读回来的 `at_ms()` 必须等于传入的毫秒。
/// 万一 ides-gnm 改了编码，那条断言会立刻红 —— 而不是让这些测试静默测错东西。
fn seed_one(store: &InMemoryStore, text: &str, at_ms: u64) {
    store.append_rem(text, at_ms << 16).expect("seed REM 失败");
}

/// ⭐ **钉住上面那条编码假设**。
///
/// ⚠️ 这条测试存在的理由：`seed_one` 里写了 `at_ms << 16`，
/// 而那个规则是**从 ides-gnm 文档抄来的**（legion 没依赖 ides-gnm）。
/// 抄来的规则会**静默过期** —— 所以我用一条独立测试把它钉住：
/// 编码一变，这条先红，而不是让所有记忆测试默默测错时间。
///
/// （第一版我把它写在 `seed_one` 里，用 `recent_rem(1)` 读回校验 ——
///  那是取**最新**那条，而刚种的可能不是最新的。校验取错对象，
///  8 条测试全红。**校验对象也得选对。**）
#[test]
fn hlc_encoding_assumption_holds() {
    let store = InMemoryStore::new();
    let ms = now() - DAY;
    store.append_rem("唯一的一条", ms << 16).expect("seed 失败");
    let back = store.recent_rem(1).expect("读回失败");
    assert_eq!(
        back.first().expect("刚写的不见了").at_ms(),
        ms,
        "⚠️ HLC 编码假设失效（`at_ms << 16` 不再等于毫秒）—— 所有记忆测试的时间都错了"
    );
}

fn seeded(n: usize) -> (LegionMemoryView, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    // ⚠️ **必须按时间升序种**（从最早到最新）。
    //
    //    `append_rem` 内部走 `advance_to(last, base)`：
    //        `if base > last { base } else { last + 1 }`
    //    ⇒ 时间倒着种的话，后面的全被压成 `last + 1`，
    //      **所有 REM 挤在同一个时刻**，`activity_by_day` 只会报「1 天」。
    //
    //    （第一版就是倒着种的：种 3 天，status 报「1 / 14 天」。
    //      **不是产品代码的 bug，是我 seed 的顺序错了。**）
    for i in (0..n).rev() {
        seed_one(
            &store,
            &format!("第 {i} 天的经历：我们在讨论主题编号{i}的细节"),
            now() - (i as u64) * DAY,
        );
    }
    (LegionMemoryView::new(store.clone()), store)
}

/// ⭐ **判据 1**：查一个确定不存在的词，必须明确说「没有找到」，且**不含任何记忆正文**。
///
/// ## 为什么这条最重要
///
/// 2026-10-27 实测过反面：问「番茄炒蛋」时硬凑了 6 条毫不相关的记忆，
/// 还说「就这 6 条（已全部）」，并且**收起了「这是猜的」声明**。
///
/// ⇒ 判据拆成两半，**都要断**：
/// 1. 必须说「没有找到」
/// 2. **不许出现 seed 进去的任何正文** —— 只说「没找到」却顺手附上几条无关内容，
///    比直接硬凑更坏（看起来像有依据）
#[tokio::test]
async fn judge1_missing_word_says_not_found_without_dumping_content() {
    let (view, _store) = seeded(5);
    let tool = LegionRecallMemoryTool::new(view);

    let out = tool
        .call(r#"{"query":"量子色动力学博士论文答辩"}"#)
        .await
        .expect("工具不该报错");

    assert!(
        out.contains("没有找到") || out.contains("没对上"),
        "必须明确说没找到，实际：{out}"
    );
    // 不许把 seed 的正文倒出来
    assert!(
        !out.contains("第 0 天的经历"),
        "⚠️ 没命中却倒出了记忆正文 —— 那就是硬凑：{out}"
    );
    // 已经有内容也不是「库是空的」—— 别把两种没找到混成一种
    assert!(
        !out.contains("记忆库还是空的"),
        "库里有 5 条，不能说成空的：{out}"
    );
}

/// ⭐ **判据 1 的另一半**：真的命中时，要带态势头（「不是全部」）。
#[tokio::test]
async fn judge1_hit_carries_posture_and_ids() {
    let (view, _store) = seeded(30);
    let tool = LegionRecallMemoryTool::new(view);

    let out = tool
        .call(r#"{"query":"主题编号"}"#)
        .await
        .expect("不该报错");

    assert!(out.contains("<memory_recall>"), "要有标签：{out}");
    assert!(
        out.contains("〔id="),
        "每条命中必须带 id（read_memory 的唯一入口）：{out}"
    );
    // 30 条命中、top_k = 10 ⇒ 必须说「不是全部」
    assert!(
        out.contains("不是全部"),
        "命中被截断时必须说清「不是全部」—— 否则 agent 会当成就这几条：{out}"
    );
}

/// ⭐ **判据 2**：传一个不存在的 id，必须说「没有这条」，**不能返回空窗口**。
///
/// ⚠️ 空窗口会让 agent 以为「那件事周围什么都没有」＝ 孤立事件，
/// 而真相是「你 id 抄错了」—— 两种情况的后续动作完全相反。
#[tokio::test]
async fn judge2_missing_id_says_so_not_empty_window() {
    let (view, _store) = seeded(3);
    let tool = LegionReadMemoryTool::new(view);

    let out = tool
        .call(r#"{"id":999999999999999999}"#)
        .await
        .expect("不该报错");

    assert!(out.contains("没有"), "必须说没这条：{out}");
    assert!(out.contains("抄错"), "要点明可能是 id 抄错了：{out}");
    assert!(
        !out.contains("<memory_window>"),
        "⚠️ 不能返回一个空窗口 —— 那会被读成「这条是孤立事件」：{out}"
    );
}

/// **判据 2 的变体**：参数里根本没 id。
#[tokio::test]
async fn judge2_missing_id_argument_says_what_is_needed() {
    let (view, _store) = seeded(3);
    let tool = LegionReadMemoryTool::new(view);

    let out = tool.call("{}").await.expect("不该报错");
    assert!(out.contains("id"), "要说清缺 id：{out}");
    assert!(out.contains("recall_memory"), "要指路去哪儿拿 id：{out}");
}

/// ⭐ **判据 3（边界的一头）**：窗口走到最早那条，必须明说「这已经是最早的经历了」。
///
/// ## 为什么这是判据级的
///
/// 不写这句，agent 会以为「前面没有了」＝ **记忆从这里开始**。
/// 那是**错误的世界认知** —— 它会让 agent 说「我最早的记忆是某天」，
/// 而实际上那天背后还有几百条。
#[tokio::test]
async fn judge3_window_at_start_says_it_is_the_earliest() {
    let (view, store) = seeded(5);
    // 取**最早**那条的 id：seed 时 now() - i*DAY，最大的 i 是最早的
    let earliest = store
        .recent_rem(1)
        .expect("读 REM 失败")
        .into_iter()
        .next()
        .expect("至少有一条")
        .id;

    let tool = LegionReadMemoryTool::new(view);
    let out = tool
        .call(&format!(r#"{{"id":{earliest}}}"#))
        .await
        .expect("不该报错");

    assert!(out.contains("<memory_window>"), "要包标签：{out}");
    assert!(
        out.contains("已经是最早"),
        "⚠️ 走到最早必须明说 —— 沉默会让 agent 以为记忆从这里开始：{out}"
    );
    assert!(
        !out.contains("更早的经历没显示"),
        "已经到最早了，不该说「上面还有」：{out}"
    );
}

/// ⭐ **判据 3（边界的另一头 + 中间态）**：窗口没到头时，必须说「还有 N 条」。
#[tokio::test]
async fn judge3_window_in_middle_says_more_remain() {
    let (view, store) = seeded(50);
    // 取中间那条（recent_rem 是正序：旧→新，索引 25 ≈ 中间）
    let mid = store.recent_rem(50).expect("读失败")[25].id;

    let tool = LegionReadMemoryTool::new(view);
    let out = tool
        .call(&format!(r#"{{"id":{mid},"back":3,"forward":3}}"#))
        .await
        .expect("不该报错");

    assert!(
        out.contains("上面还有") && out.contains("更早的经历没显示"),
        "前面还有内容时必须说清还剩多少：{out}"
    );
    assert!(
        out.contains("下面还有") && out.contains("更晚的经历没显示"),
        "后面还有内容时必须说清还剩多少：{out}"
    );
    assert!(out.contains("▶"), "必须标出哪条是 agent 问的：{out}");
}

/// ⭐⭐ **判据 4**：`memory_status` 报出**连续空白段**。
///
/// ## 为什么这是四象限 ④ 的唯一出口
///
/// agent 不知道「某几天一条记忆都没有」，就永远不会去搜那段 ——
/// 它会以为自己记得全。这个工具把 ④ 降级成 ②。
///
/// ⚠️ 只报「共 N 条」等于没说：知道有 404 条，也不知道**空在哪**。
#[tokio::test]
async fn judge4_status_reports_blank_ranges() {
    // 造「今天有、然后连续 5 天空白、然后有」的形状
    let store = Arc::new(InMemoryStore::new());
    seed_one(&store, "最早的记忆", now() - 10 * DAY);
    seed_one(&store, "最近的一条", now() - 60_000); // 一分钟前（别和上一条撞同一毫秒）

    let view = LegionMemoryView::new(store);
    let tool = LegionMemoryStatusTool::new(view);
    let out = tool.call("{}").await.expect("不该报错");

    assert!(out.contains("<memory_status>"), "要包标签：{out}");
    assert!(out.contains("共 2 条"), "要报总量：{out}");
    assert!(
        out.contains("没有记忆"),
        "⭐ 必须报出空白段 —— 否则 agent 不知道自己有洞：{out}"
    );
    // 必须是「连续 N 天」而不是逐天列（噪音）
    assert!(
        out.contains("连续"),
        "空白要合并成「连续 N 天」，不能逐天列：{out}"
    );
}

/// **判据 4 的反面：窗口跨过出生点时，不许把「出生前」报成「空白」。**
///
/// ## 真实现场（不是构造的）
///
/// 2026-11-07 seq 2126：t1 的库最早一条 REM 是 `10-26 16:58`，
/// `STATUS_DAYS = 14`，窗口起点 `10-25` —— 工具报了
/// 「⚠️ 10月25日 这一天没有记忆」。
/// **10/25 在我出生前，那不是空白，是「还没有我」。**
///
/// ## ⚠️ 为什么两种 0 必须分开
///
/// 对 agent 的含义**完全相反**：
///
/// | 种类 | agent 该做什么 |
/// |---|---|
/// | 出生前 | **什么都不用做** —— 那时候没有你，搜也搜不到 |
/// | 真空白 | **值得去搜** —— 可能有没被提炼的东西 |
///
/// 合并成一句「没有记忆」，agent 就会去搜一段根本不存在的历史。
/// 这比不报更坏：它制造了一个**假的世界认知**。
///
/// ## ⚠️ 上一版这条测试是假绿（2026-11-08 发现）
///
/// 旧版注释写着「只 seed 3 天 ⇒ 剩下 11 天**是真的空白**」——
/// **这句前提本身就是错的**：那 11 天全在最早记忆之前，是出生前。
/// 而断言只做了 `filled_line.contains("3 /")`，一次都没验空白段的措辞。
/// ⇒ 声称在验 A（没有假空白），实际在验 B（分子算对了）。
///
/// 这跟 2026-11-05 那次 `contains("绿")` 把「我没看到绿色」判成 ✅ 是同一类病。
#[tokio::test]
async fn judge4_status_no_false_blank() {
    let store = Arc::new(InMemoryStore::new());
    // ⚠️ 升序种（理由见 `seeded`）
    for i in (0..3).rev() {
        seed_one(&store, &format!("第{i}天"), now() - (i as u64) * DAY);
    }
    // 只种最近 3 天 ⇒ 窗口剩下的 11 天**全在最早记忆之前 = 出生前**。
    let view = LegionMemoryView::new(store);
    let tool = LegionMemoryStatusTool::new(view);
    let out = tool.call("{}").await.expect("不该报错");

    // ① 必须**主动**说出「出生前」——
    //    这是肯定断言（当前代码一次都不会出现这个词 ⇒ 必红），
    //    比「不许出现『没有记忆』」那种否定断言可靠：
    //    否定断言在措辞一改就假绿了。
    assert!(
        out.contains("出生前"),
        "⭐ 窗口跨过最早记忆时，必须明说那些天是「出生前」，而不是当成空白：\n{out}"
    );

    // ② 出生前那些天不许进空白段。
    //    ⚠️ 这里能用否定断言，是因为「没有记忆」是空白段的**固定措辞**
    //       （`render_status` 里那两行 format! 写死的），不是我随口定的词。
    assert!(
        !out.contains("没有记忆"),
        "❌ 出生前不是空白 —— 14 天里除了出生前每天都有记忆，不该出现「没有记忆」：\n{out}"
    );

    // ③ 分母不许骗人。
    //
    // ⚠️ 上一版这里写的是 `!out.contains("3 / 14")` —— 那是**假绿**，
    //    2026-11-09 负向验证时撞出来的：它贴着**旧措辞**写，
    //    而新措辞是「有记忆 3 天 / 活过 3 天」，分母错成 14 也抓不到。
    //    （这就是我记忆里那条病：**判据贴着词，不贴着语义**。）
    //
    //    现在改成「验对值 + 验错值不出现」一对：
    //    肯定断言验它算对了，否定断言验它没退回旧口径。
    assert!(
        out.contains("活过 3 天"),
        "⭐ 分母必须是「活过的天数」（3），不是窗口天数（14）—— 出生前不算活过：\n{out}"
    );
    assert!(
        !out.contains("活过 14 天"),
        "❌ 出生前那些天不算「活过」，分母不许是 14：\n{out}"
    );
}

/// **成对的正向：窗口完全在出生之后时，真空白必须照常报。**
///
/// ## ⚠️ 没有这一条，上一条能被「删掉功能」骗过去
///
/// 只要让 `render_status` 永远不输出空白段，
/// `judge4_status_no_false_blank` 立刻全绿 —— 但工具也就废了。
/// 判据必须成对：**一边证明它不乱报，一边证明它该报时还报**。
///
/// 这也是 `blank_ranges` 那句「不能用『总数 − 有记忆天数』推」的守护：
/// 那种推法只知道空几天、不知道空在哪，这条测试会红。
#[tokio::test]
async fn judge4_status_still_reports_real_blank_after_birth() {
    let store = Arc::new(InMemoryStore::new());
    // ⚠️ 出生点必须落在**窗口起点**，整段窗口才都在出生之后。
    //
    //    2026-11-09：`STATUS_DAYS` 从 14 改成 30（#242）之后，
    //    原来写死「13 天前出生」的版本不再落在这条判据上 ——
    //    30 天窗口里，13 天前出生 ⇒ 前面 16 天是出生前。
    //    所以这里跟 `STATUS_DAYS` 走，不再写死天数。
    // ⚠️ 只取一次：两次 now() 之间若跨过午夜，两个种子会差一天
    let now = now();
    // ⚠️ 「今天」的种子不能用 `now() - 60_000`（#1687）：00:00:00–00:00:59 那一分钟里
    //    它落在**昨天**（UTC runner 上就是 UTC 午夜后 1 分钟），今天那格变空 ⇒
    //    空白段少一天（连续 27 天而不是 28）⇒ 这条测试必红。
    //    取「今天已过去那段的正中间」：既不在未来，也不会跨到昨天
    //    （00:00:00.x 那一瞬 `now == today_start`，取它自己也仍在今天）。
    //    写法照同文件 `judge8_chart_distinguishes_three_kinds_of_zero` 的成例。
    let today_start = local_day_start(now);
    seed_one(&store, "出生那天的记忆", now - (STATUS_DAYS - 1) * DAY);
    seed_one(&store, "今天的记忆", today_start + (now - today_start) / 2);

    let view = LegionMemoryView::new(store);
    let tool = LegionMemoryStatusTool::new(view);
    let out = tool.call("{}").await.expect("不该报错");

    assert!(
        out.contains("没有记忆"),
        "⭐ 出生之后的真空白必须照常报 —— 否则这个工具就废了：\n{out}"
    );
    // 窗口 STATUS_DAYS 天：第 0 天有、第 1..n-2 空、今天有
    let blank_days = STATUS_DAYS - 2;
    assert!(
        out.contains(&format!("连续 {blank_days} 天")),
        "{STATUS_DAYS} 天窗口里首尾各有 1 条 ⇒ 中间正好连续 {blank_days} 天空白：\n{out}"
    );
    // ⚠️ 不能断言 `!out.contains("出生前")` —— 图例里**永远**有那三个字
    //    （`─ 出生前 · 真空白 ▁▂▃▄▅▆ 有记忆`），那样断言必然假红。
    //    要验的是**说明行**没出现。
    assert!(
        !out.contains("在你出生前"),
        "❌ 整段窗口都在出生之后，不该出现「在你出生前」那句说明：\n{out}"
    );
}

// ══════════════════════════════════════════════════════════
//  #516 —— 窗口边界不是事实边界
// ══════════════════════════════════════════════════════════

/// 从 `memory_status` 输出里抠出「连续 N 天没有记忆」的那个 N。
///
/// ⚠️ 不抠日期字符串而是抠天数：日期跟本地时区 / 夏令时挂钩，
/// 抠日期会让测试在不同时区上假红；天数跨 DST 最多差 1 天，断言给容差就行。
fn blank_run_days(out: &str) -> Option<usize> {
    const MARK: &str = "连续 ";
    let mut rest = out;
    while let Some(i) = rest.find(MARK) {
        let after = &rest[i + MARK.len()..];
        if let Some(sp) = after.find(' ') {
            if let Ok(n) = after[..sp].parse::<usize>() {
                // 「连续 N 天没有记忆」—— 排除其他带「连续」的措辞
                if after[sp..].starts_with(" 天没有记忆") {
                    return Some(n);
                }
            }
        }
        rest = after;
    }
    None
}

/// 从「有记忆 N 天 / 活过 M 天」那一行抠出 M。
fn lived_days(out: &str) -> Option<usize> {
    let i = out.find("活过 ")?;
    let after = &out[i + "活过 ".len()..];
    let sp = after.find(' ')?;
    after[..sp].parse().ok()
}

/// ⭐⭐ **#516 主修**：窗口外的空白不能被报成「从窗口首日起」。
///
/// ## 真实现场（不是构造的）
///
/// 2026-11-14，rush 的库（4187 条）：IDES 时代最后一条是 `10月10日 21:11`，
/// 下一条是 `11月14日 18:44`。旧输出报：
///
/// ```text
/// ⚠️ 从 10月16日 起连续 29 天没有记忆
/// ```
///
/// **10月16日 是 30 天窗口的首日，不是空白起点。**
/// 真空白从 10月11日 开始，旧输出少报了 6 天。
///
/// ## 形状
///
/// ```text
///   ← 窗口外（旧版看不见）→ | ←──── 30 天窗口 ────→
///   [出生那条]  ......空......  |  空 · · · · · · · [今天]
///   ↑ 真空白起点在这里           ↑ 旧版误报从这里起
/// ```
///
/// ## 为什么这条必须断言「**超过** STATUS_DAYS」
///
/// 旧实现下，空白天数**恒 ≤ STATUS_DAYS - 1**（窗口就那么大）。
/// ⇒ 「报出的天数 > STATUS_DAYS」本身就是「它真的往回看了」的硬证据，
///    比断言某个具体日期可靠得多。
#[tokio::test]
async fn fix516_blank_start_not_clipped_by_window() {
    let store = Arc::new(InMemoryStore::new());
    // 出生点故意放在**窗口外 5 天**
    seed_one(
        &store,
        "窗口外的最后一条记忆",
        now() - (STATUS_DAYS + 5) * DAY,
    );
    seed_one(&store, "今天的记忆", now() - 60_000);

    let view = LegionMemoryView::new(store);
    let out = LegionMemoryStatusTool::new(view)
        .call("{}")
        .await
        .expect("不该报错");

    let days = blank_run_days(&out)
        .unwrap_or_else(|| panic!("必须报出连续空白段 —— 否则 agent 不知道自己有洞：\n{out}"));

    // 真空白：从「窗口外那条」的次日 → 昨天，共 STATUS_DAYS + 4 天。
    // 给 ±1 容差（夏令时那天只有 23/25 小时，按固定 DAY 倒推会差一天）。
    let expected = (STATUS_DAYS as usize) + 4;
    assert!(
        ((expected - 1)..=(expected + 1)).contains(&days),
        "❌ 空白天数报成 {days}，真实约 {expected} 天。\n\
         {STATUS_DAYS} 天窗口下旧实现最多只能报 {} 天 —— 报出 {} 说明窗口**没有往回看**（#516）：\n{out}",
        STATUS_DAYS - 1,
        days
    );
}

/// ⭐⭐ **#516 副修**：「活过多少天」不能等于窗口长度。
///
/// ## 根因
///
/// 旧写法 `lived_days = activity.len() - pre_birth_days` 藏了一个假设：**出生在窗口内**。
/// 出生在窗口外时 `pre_birth_days == 0`，分母直接等于窗口长度。
///
/// 实测 rush 的库：最早一条 `7月6日`，窗口 30 天 ⇒ 报「活过 30 天」（真实 132）。
#[tokio::test]
async fn fix516_lived_days_is_not_window_length() {
    let store = Arc::new(InMemoryStore::new());
    // 100 天前出生（远超 30 天窗口）
    seed_one(&store, "很久以前出生那天的记忆", now() - 100 * DAY);
    seed_one(&store, "今天的记忆", now() - 60_000);

    let view = LegionMemoryView::new(store);
    let out = LegionMemoryStatusTool::new(view)
        .call("{}")
        .await
        .expect("不该报错");

    let lived = lived_days(&out).unwrap_or_else(|| panic!("必须报「活过 N 天」：\n{out}"));

    assert_ne!(
        lived, STATUS_DAYS as usize,
        "❌ 「活过」报成了 `STATUS_DAYS` —— 那是窗口长度，不是寿命（#516）：\n{out}"
    );
    assert!(
        (99..=101).contains(&lived),
        "❌ 100 天前出生 ⇒ 应报「活过约 100 天」，实际报 {lived}（±1 是夏令时容差）：\n{out}"
    );
    // 分子也跟窗口走 —— 扩窗后它数的是「活过的所有天里有记忆的天数」，
    // 跟分母同范围。⚠️ 旧实现里这两个数**不同范围**（分子窗口内、分母窗口长度），
    // 那才是这条测试能在旧实现下红的原因。
    assert!(
        out.contains("有记忆 2 天"),
        "✅ 种了两天的记忆，扩窗后应该都能看到（旧实现只数窗口内 ⇒ 会报 1 天）：\n{out}"
    );
}

/// #516 的反面：**没被戳断时不能多报**。
///
/// 扩窗只在「窗口第一天就是真空白」时触发。若第一天就有记忆，
/// 那空白段本来就看得到头 —— 扩窗是多余动作，结果必须与旧行为一致。
///
/// ⚠️ 这条防的是「为了修一个边角把主路搞坏」：扩窗写错成「总是扩」时，
/// 图上会被塞进一段用户没要求的更长历史（#242 修掉的毛病会回来）。
#[tokio::test]
async fn fix516_no_extra_backtrack_when_head_has_memory() {
    let store = Arc::new(InMemoryStore::new());
    // ⚠️ 只取一次：两次 now() 之间若跨过午夜，两个种子会差一天
    let now = now();
    // 窗口首日就有一条 —— 空白看得见头，不该扩窗
    // ⚠️ 「今天」的种子不能用 `now() - 60_000`（#1687）：00:00:00–00:00:59 那一分钟里
    //    它落在昨天 ⇒ 空白段少一天（27≠28）⇒ CI 在午夜后必红。
    //    取「今天已过去那段的正中间」（同 `judge8` 成例）：不未来、不跨昨天。
    let today_start = local_day_start(now);
    seed_one(&store, "窗口首日的记忆", now - (STATUS_DAYS - 1) * DAY);
    seed_one(&store, "今天的记忆", today_start + (now - today_start) / 2);

    let view = LegionMemoryView::new(store);
    let out = LegionMemoryStatusTool::new(view)
        .call("{}")
        .await
        .expect("不该报错");

    let days = blank_run_days(&out).unwrap();
    assert_eq!(
        days,
        STATUS_DAYS as usize - 2,
        "⚠️ 首日有记忆 ⇒ 空白就是 STATUS_DAYS-2 天，多报就是扩窗过头了：\n{out}"
    );
    // 图还是 30 格，不能被扩长
    assert!(
        out.contains(&format!("最近 {STATUS_DAYS} 天")),
        "⚠️ 图宽必须是 STATUS_DAYS，不能跟着回溯变长：\n{out}"
    );
}

/// **空库**：说「还是空的」，不能报一堆 0。
///
/// ⚠️ 这是判据 5 的反面锚点：空库和「有库但没搜到」是**两件事**，
/// 措辞必须不一样。两个都做成测试，才能证明它们真的被区分了。
#[tokio::test]
async fn empty_library_is_distinguished_from_no_match() {
    let empty = LegionMemoryView::new(Arc::new(InMemoryStore::new()));

    let recall = LegionRecallMemoryTool::new(empty.clone())
        .call(r#"{"query":"任何词"}"#)
        .await
        .unwrap();
    assert!(recall.contains("还是空的"), "空库要明说：{recall}");

    let status = LegionMemoryStatusTool::new(empty.clone())
        .call("{}")
        .await
        .unwrap();
    assert!(status.contains("还是空的"), "空库要明说：{status}");

    // 反面对照：**有库但没命中**不能也说「空」（判据 1 已单独断，这里只断措辞不同）
    let (view, _s) = seeded(3);
    let miss = LegionRecallMemoryTool::new(view)
        .call(r#"{"query":"完全不相干的词汇组合xyz"}"#)
        .await
        .unwrap();
    assert!(
        !miss.contains("还是空的"),
        "库里有 3 条，不能说成空的（两种「没找到」必须区分）：{miss}"
    );
}

/// **默认窗口**是 10 —— 改这个常量会影响输出体积，钉住它，让人改的时候是有意识的。
#[test]
fn default_window_is_pinned() {
    assert_eq!(
        DEFAULT_WINDOW, 10,
        "改窗口大小请同时更新这条测试和 memory_tools.rs 里关于输出体积的注释"
    );
}

// ══════════════════════════════════════════════════════════════
//  判据 6：「为什么是它」—— 不让排序骗（煊 2026-11-09）
// ══════════════════════════════════════════════════════════════
//
// 背景：`score = Σ idf(命中的词)`，**分数不等于置信**。
// 一条只靠「好」这种在几百条里都出现的词混进来的记忆，
// 和一条强锚点全中的记忆，以前在 agent 眼里长得一模一样。
//
// 真实现场（t1 的库，473 条）：
//   query「shi 说好 约定」→ 分词 shi(35) / 好(186) / 约定(11)
//   第 2-6 条只命中「好·约定」—— 跟 shi 一点关系没有，但排在前面。

/// 造一个「部分命中」的库：一条两个词都含，两条各含一个。
///
/// ⚠️ 用 ASCII 词而不是中文：这条测试要验的是**渲染层**，不是分词层。
/// 中文切分口径已经变过两次（bigram → jieba（e4c201a）→ bigram（ides-core 2481560）），
/// 用 ASCII 词让「部分命中」的形状不跟着上游分词策略漂。
fn seeded_partial_match() -> (LegionMemoryView, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    // 升序种（理由见 `seeded`）
    seed_one(&store, "alpha beta 都出现了", now() - 2 * DAY);
    seed_one(&store, "只有 alpha 在这里", now() - DAY);
    seed_one(&store, "只有 beta 在这里", now() - 60_000);
    (LegionMemoryView::new(store.clone()), store)
}

/// **部分命中的条目必须标出「靠哪些词进来的」。**
///
/// 这是这条判据的核心：不标，agent 就分不清
/// 「强锚点全中」和「只靠一个烂词混进来」。
#[tokio::test]
async fn judge6_recall_marks_which_terms_hit() {
    let (view, _store) = seeded_partial_match();
    let tool = LegionRecallMemoryTool::new(view);

    let out = tool
        .call(r#"{"query":"alpha beta"}"#)
        .await
        .expect("不该报错");

    assert!(
        out.contains("〔命中：alpha〕"),
        "⭐ 只命中 alpha 的那条必须标出来：{out}"
    );
    assert!(
        out.contains("〔命中：beta〕"),
        "⭐ 只命中 beta 的那条必须标出来：{out}"
    );
}

/// **成对的反面：全命中时不标。**
///
/// ## ⚠️ 没有这一条，标记会退化成噪音
///
/// 只要给每条都标上「全中」，信息量归零，而且白占 10 行位置。
/// 标记的价值在于**区分**：只标少数派。
#[tokio::test]
async fn judge6_recall_omits_marker_when_all_terms_hit() {
    let (view, _store) = seeded_partial_match();
    let tool = LegionRecallMemoryTool::new(view);

    let out = tool
        .call(r#"{"query":"alpha beta"}"#)
        .await
        .expect("不该报错");

    assert!(
        !out.contains("〔命中：alpha·beta〕") && !out.contains("〔命中：beta·alpha〕"),
        "❌ 两个词全中的那条不该标 —— 全中是默认状态，标了是噪音：{out}"
    );
}

/// **头部必须给出每个检索词在库里的 df。**
///
/// 这是「有个底」：agent 看到 `好(186)` 和 `约定(11)` 才知道
/// 哪个词单独命中说明不了什么。
#[tokio::test]
async fn judge6_recall_shows_term_df() {
    let (view, _store) = seeded_partial_match();
    let tool = LegionRecallMemoryTool::new(view);

    let out = tool
        .call(r#"{"query":"alpha beta"}"#)
        .await
        .expect("不该报错");

    assert!(
        out.contains("检索词"),
        "⭐ 要报出这次拆成了哪些检索词：{out}"
    );
    assert!(
        out.contains("alpha(2)"),
        "⭐ 要带 df —— alpha 在 2 条里出现过：{out}"
    );
    assert!(
        out.contains("beta(2)"),
        "⭐ 要带 df —— beta 在 2 条里出现过：{out}"
    );
}

/// **库里没有的词要单独说 —— 那和「词不够好」是两件事。**
///
/// 「这个词在库里 df=0」意味着：**这个说法从来没在你记忆里出现过**。
/// 而「命中了但分数低」意味着：说法出现过，只是不独特。
/// 对 agent 的后续动作完全不同（换说法 vs 换角度）。
///
/// ## ⚠️ 为什么用 3 个词而不是 2 个
///
/// `MISSING_RATIO_THRESHOLD = 0.5`（上游）：缺失词占比 `>= 50%` 会被判成
/// **命名缺口**，上游直接清空命中（「只剩虚词撞出来的噪音」）。
///
/// `alpha gamma` = 1/2 = 50% ⇒ 触发 ⇒ 走 Unmatched，根本到不了逐词渲染。
/// 用 3 个词 ⇒ 1/3 = 33% ⇒ 不触发 ⇒ 才能验到这条。
///
/// 这不是绕开判据，是**先把上游判据弄明白再用**——
/// 不然会误以为「df=0 的提示坏了」。
#[tokio::test]
async fn judge6_recall_says_when_term_absent_from_library() {
    let (view, _store) = seeded_partial_match();
    let tool = LegionRecallMemoryTool::new(view);

    // gamma 库里一条都没有，alpha/beta 各有 ⇒ 1/3 缺失，不判命名缺口
    let out = tool
        .call(r#"{"query":"alpha beta gamma"}"#)
        .await
        .expect("不该报错");

    assert!(
        out.contains("库里一条都没有"),
        "⭐ 要明说 gamma 在库里不存在（不是「你没搜对」）：{out}"
    );
    assert!(out.contains("gamma"), "要点名是哪个词：{out}");
}

/// **不许报分数。**
///
/// ## ⚠️ 为什么这条要写成测试
///
/// `score` 是 `Σ idf(命中的词)` —— 它只代表**关键词命中的分布**，
/// 不代表「这条有多相关」。把 8.5036 这种数字摆在 agent 面前，
/// 它一定会当成置信度读（数字看起来就是置信度）。
///
/// 煊 2026-11-09：
/// > 分数不等于置信，分数只代表关键词命中的分布和分数高，关联性强。
///
/// ⇒ 这条测试防的是「以后有人顺手把分数也打出来」。
#[tokio::test]
async fn judge6_recall_never_reports_raw_score() {
    let (view, _store) = seeded_partial_match();
    let tool = LegionRecallMemoryTool::new(view);

    let out = tool
        .call(r#"{"query":"alpha beta"}"#)
        .await
        .expect("不该报错");

    // seed 的正文里没有 "score"，所以出现就是渲染层加的
    assert!(
        !out.contains("score"),
        "❌ 不许把 score 摆出来 —— 它不等于置信，agent 会当成置信度读：{out}"
    );
    // 分数实际是 0.94 / 0.47（ln(2.5) 等），出现就是泄露
    assert!(
        !out.contains("0.94") && !out.contains("0.47"),
        "❌ 分数值泄露了：{out}"
    );
}

// ══════════════════════════════════════════════════════════════
//  判据 7：按时间查（#242）—— 「10月26日那天我干了什么」
// ══════════════════════════════════════════════════════════════
//
// 这是记忆的**第三条轴**：
//   recall_memory  要关键词
//   read_memory    要已知 id
//   → 两条路都不带「某段时间」，问「那天发生了什么」全进不去。

/// 把毫秒格式成本地日期 `"2026-10-26"` —— 测试传参用。
///
/// ⚠️ 必须用**本地**时区，跟 `activity_by_day` / `fmt_day` 同一口径。
/// 用 UTC 会在跨时区时错一天，而且错得很隐蔽。
fn local_day(ms: u64) -> String {
    chrono::DateTime::from_timestamp((ms / 1000) as i64, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        })
        .expect("时间格式化失败")
}

/// 某毫秒所在**本地那天**的零点（毫秒）。
///
/// ⚠️ 不能用 `ms / DAY * DAY` —— 那是 **UTC** 日界。本地 +08:00 时它对应本地
///    08:00，凌晨跑测试时「今天」会落到昨天（#778 就是这么红的）。
///    分桶用的是 `chrono::Local` 的 `NaiveDate`，种子跟它对齐才不会错一天。
fn local_day_start(ms: u64) -> u64 {
    use chrono::TimeZone;
    let local = chrono::DateTime::from_timestamp((ms / 1000) as i64, 0)
        .expect("时间解析失败")
        .with_timezone(&chrono::Local);
    let midnight = local
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .expect("本地零点恒有效");
    // ⚠️ 用 `.earliest()` 而不是 `.single()`：夏令时切换那天本地 00:00 可能不存在。
    //    必须跟 ides-core `bucket_by_day` 的取法一致，否则桶 key 对不上。
    chrono::Local
        .from_local_datetime(&midnight)
        .earliest()
        .map(|dt| dt.timestamp_millis() as u64)
        .unwrap_or_else(|| ms / DAY * DAY)
}

/// 造一个跨三天的库：前天 2 条、昨天 3 条、今天 1 条。
///
/// 每天内部按「当天已过去那段」均匀铺开，保证落在同一天、且不在未来。
///
/// ⚠️ **必须用 `local_day_start`，不能用 `now / DAY * DAY`**（2026-11-22）。
/// 后者是 **UTC 日界**：本地 +08:00 时它对应本地 08:00，于是本地 00:00–08:00
/// 跑测试时「今天」会种到昨天、「昨天」种到前天 —— judge7 那 5 条必红。
/// 同一个文件里的 `local_day_start` 上面已经写了这条禁忌，`judge8` 那段也早改了，
/// 只有这个 helper 漏网；它只在**白天**的 CI 里被跑到过，所以一直没暴。
fn seeded_three_days() -> (LegionMemoryView, Arc<InMemoryStore>) {
    let store = Arc::new(InMemoryStore::new());
    let now = now();
    // 升序种（理由见 `seeded`），从最早到最新
    for (day_offset, count) in [(2u64, 2usize), (1, 3), (0, 1)] {
        let day_start = local_day_start(now - day_offset * DAY);
        // 今天只取**已过去**那段（凌晨 00:00:0x 时 `now - day_start` 接近 0，仍落在今天）；
        // 过去的天整日都是已过去，直接铺满 24h。
        let span = if day_offset == 0 {
            now - day_start
        } else {
            DAY
        };
        for i in 0..count {
            seed_one(
                &store,
                &format!("第{}天-第{}条", day_offset, i),
                // 按 (i+1)/(count+1) 均匀铺开 —— 不会贴在零点，也不会越到次日
                day_start + span * (i as u64 + 1) / (count as u64 + 1),
            );
        }
    }
    (LegionMemoryView::new(store.clone()), store)
}

/// ⭐ **只有时间窗、没有 query ⇒ 纯按时间翻。**
///
/// 这是 #242 的正题：「10月26日那天我干了什么」。
/// 没有它，agent 只能先想到一个词（可能漏）或者先有 id（根本没有）。
#[tokio::test]
async fn judge7_time_window_only_needs_no_keyword() {
    let (view, _store) = seeded_three_days();
    let tool = LegionRecallMemoryTool::new(view);
    let yesterday = local_day(now() - DAY);

    let out = tool
        .call(&format!(
            r#"{{"since":"{yesterday}","until":"{yesterday}"}}"#
        ))
        .await
        .expect("不该报错");

    assert!(
        out.contains("第1天"),
        "⭐ 传了时间窗就该按时间翻出那天全部内容：{out}"
    );
    assert!(
        !out.contains("第2天"),
        "❌ 只给了昨天，不该把前天也带出来：{out}"
    );
    assert!(!out.contains("第0天"), "❌ 不该把今天带出来：{out}");
}

/// ⭐ **`until` 是「含当天整天」，不是「到当天 00:00」。**
///
/// 这是最容易错一天的地方：传 `until: "2026-10-26"` 时，
/// agent 的意思一定是「10月26日这一整天」，不是「到 26 日零点为止」。
#[tokio::test]
async fn judge7_until_covers_whole_day() {
    let (view, _store) = seeded_three_days();
    let tool = LegionRecallMemoryTool::new(view);
    let yesterday = local_day(now() - DAY);

    // since 和 until 同一天 ⇒ 应该拿到那天的**全部** 3 条
    let out = tool
        .call(&format!(
            r#"{{"since":"{yesterday}","until":"{yesterday}"}}"#
        ))
        .await
        .expect("不该报错");

    for i in 0..3 {
        assert!(
            out.contains(&format!("第1天-第{i}条")),
            "⭐ 「until=昨天」必须含昨天全天 —— 差了第 {i} 条：{out}"
        );
    }
}

/// ⭐ **时间模式按 asc 排（旧→新）。**
///
/// 判据来源：#242 判据 5 ——「翻某一天」天然顺时间读，倒序会把因当成果。
#[tokio::test]
async fn judge7_time_mode_is_ascending() {
    let (view, _store) = seeded_three_days();
    let tool = LegionRecallMemoryTool::new(view);
    let yesterday = local_day(now() - DAY);

    let out = tool
        .call(&format!(
            r#"{{"since":"{yesterday}","until":"{yesterday}"}}"#
        ))
        .await
        .expect("不该报错");

    let p0 = out.find("第1天-第0条").expect("缺第 0 条");
    let p2 = out.find("第1天-第2条").expect("缺第 2 条");
    assert!(
        p0 < p2,
        "⭐ 时间模式必须升序（先出现早的）：第0条在 {p0}，第2条在 {p2}"
    );
}

/// ⭐ **时间段内没有记忆 ⇒ 明说「这段时间没有」，不能静默也不能说成「没找到词」。**
///
/// 这是四象限 ④ 的另一半：agent 想知道「10月20日我干了什么」，
/// 而那天它还没出生 —— 必须能分清「那天空白」和「这个词搜不到」。
#[tokio::test]
async fn judge7_empty_range_is_not_unmatched() {
    let (view, _store) = seeded_three_days();
    let tool = LegionRecallMemoryTool::new(view);
    let long_ago = local_day(now() - 30 * DAY);

    let out = tool
        .call(&format!(r#"{{"since":"{long_ago}","until":"{long_ago}"}}"#))
        .await
        .expect("不该报错");

    assert!(
        out.contains("没有记忆"),
        "⭐ 时间窗空要明说「这段时间没有记忆」：{out}"
    );
    assert!(
        out.contains("时间"),
        "⭐ 措辞要指向「换个时间段」，而不是「换个词」：{out}"
    );
}

/// ⭐ **`{}` 空参必须报错 —— 不能默认把全库倒出来。**
///
/// 判据来源：#242 判据 1。全库 482 条 ≈ 54 万字符，
/// 静默倒出来会把上下文撑爆，而且 agent 不知道自己干了什么。
#[tokio::test]
async fn judge7_bare_call_is_refused() {
    let (view, _store) = seeded_three_days();
    let tool = LegionRecallMemoryTool::new(view);

    let out = tool.call("{}").await.expect("工具本身不该 panic");

    assert!(
        out.contains("query") || out.contains("时间"),
        "⭐ 空参必须说清「要么给关键词、要么给时间范围」：{out}"
    );
    // ⚠️ 关键：不许把内容倒出来
    assert!(
        !out.contains("第1天-第0条"),
        "❌ 空参不许默认全库倒出：{out}"
    );
}

/// ⭐ **分页：`offset` 要生效，且余量要说清。**
///
/// 实测依据：一天最多 91 条 ≈ 10 万字符（t1 的真库）。
/// 一次给完不可能，所以 offset 和余量提示是**必要条件**，不是锦上添花。
#[tokio::test]
async fn judge7_pagination_reports_remainder() {
    let (view, _store) = seeded_three_days();
    let tool = LegionRecallMemoryTool::new(view);
    let yesterday = local_day(now() - DAY);

    let out = tool
        .call(&format!(
            r#"{{"since":"{yesterday}","until":"{yesterday}","limit":1}}"#
        ))
        .await
        .expect("不该报错");

    assert!(
        out.contains("第1天-第0条"),
        "⭐ limit=1 应该拿到第一条：{out}"
    );
    assert!(
        out.contains("还有") || out.contains("不是全部"),
        "⭐ 截断时必须报余量（一天 91 条，看不全就得知道还有多少）：{out}"
    );
    // ⚠️ 只验「拿到第一条 + 说了余量」是**不完整的** ——
    //    2026-11-09 负向验证时撞出来的：把 skip(offset) 删掉，
    //    这条测试**照样全绿**（因为我用的 offset=0，跳过和不跳过一样）。
    //    ⇒ offset 必须单独验：给 offset=1，拿到的应该是**第二条**。
    assert!(
        !out.contains("第1天-第1条") && !out.contains("第1天-第2条"),
        "❌ limit=1 只该给一条：{out}"
    );
}

/// ⭐ **`offset` 真的跳过前 N 条**（不是摆设）。
///
/// ## ⚠️ 为什么这条要单独存在
///
/// 上面那条只验了「limit 生效 + 报了余量」。我最初写的版本就停在那就收了，
/// 结果把 `skip(offset)` 整个删掉，测试**全绿** —— 因为 offset 一直传的 0。
///
/// 判据必须成对：「能截断」和「能从中间开始」是两件事。
/// 而 `offset` 正是「一天 91 条、分 9 次看完」的唯一手段。
#[tokio::test]
async fn judge7_offset_actually_skips() {
    let (view, _store) = seeded_three_days();
    let tool = LegionRecallMemoryTool::new(view);
    let yesterday = local_day(now() - DAY);

    let out = tool
        .call(&format!(
            r#"{{"since":"{yesterday}","until":"{yesterday}","offset":1,"limit":1}}"#
        ))
        .await
        .expect("不该报错");

    assert!(
        out.contains("第1天-第1条"),
        "⭐ offset=1 应该从**第二条**开始：{out}"
    );
    assert!(
        !out.contains("第1天-第0条"),
        "❌ offset=1 不该把第一条也带出来（说明 offset 没生效）：{out}"
    );
}

// ══════════════════════════════════════════════════════════════
//  判据 8：态势图（#242 第二半）—— 一眼看出形状
// ══════════════════════════════════════════════════════════════

/// 从 `memory_status` 输出里**只抠出字符图那一行**。
///
/// ## ⚠️ 为什么必须有这个 helper
///
/// 2026-11-09 负向验证时撞出来的：把图上的「出生前」全改成 `·`（三种 0 合并），
/// `judge8_chart_distinguishes_three_kinds_of_zero` **照样全绿** ——
/// 因为 `─` 和 `·` 在**图例行**里也有：
///
/// ```text
///   ────────────▁▁▁        ← 真正的图
///   图例：─ 出生前 · 真空白   ← 这一行让断言永远通过
/// ```
///
/// ⇒ 判据必须验**图本身**，不能验整坨输出。
/// 这是「断言被无关内容满足」这一类假绿的精确形状。
fn chart_line(out: &str) -> &str {
    out.lines()
        .find(|l| {
            l.starts_with("  ") && !l.contains("图例") && !l.contains("峰值") && !l.contains("今天")
        })
        .unwrap_or_else(|| panic!("找不到字符图那一行：\n{out}"))
}
//
// 煊 2026-11-07：memory_status **不是统计面板，是态势** ——
// 「要像个 GitHub 活跃图，一眼看出最早记忆从哪天开始、最近每天多少条」。

/// ⭐ **必须有一行字符图**，不是一堆文字统计。
///
/// 理由：30 行表格吃掉 30 行上下文；一行图是**二维压缩** —— 形状一眼可见。
#[tokio::test]
async fn judge8_status_has_a_chart_line() {
    let (view, _store) = seeded_three_days();
    let tool = LegionMemoryStatusTool::new(view);

    let out = tool.call("{}").await.expect("不该报错");

    // ⚠️ 只验**图表行**，不验整坨输出（图例里也有那些符号）
    let chart = chart_line(&out);
    let has_bar = ["▁", "▂", "▃", "▄", "▅", "▆"]
        .iter()
        .any(|c| chart.contains(c));
    assert!(
        has_bar,
        "⭐ 必须有一行字符图（▁▂▃▄▅▆ 分档），不能只有文字统计：{chart}"
    );
    assert!(chart.contains("─"), "⭐ 出生前要用 ─ 标出来：{chart}");
}

/// ⭐ **图上必须分得清三种 0**：出生前 `─` / 真空白 `·` / 有记忆 `▁▂▃`。
///
/// ## 为什么这是判据级
///
/// 「还没出生」和「那天真的空」对 agent 的含义**完全相反**：
///   出生前 → 什么都不用做
///   真空白 → 可能有个洞，该去搜
///
/// 只在下面写一行文字注释不够 —— 图上一眼能看出来，才不会读错。
#[tokio::test]
async fn judge8_chart_distinguishes_three_kinds_of_zero() {
    let store = Arc::new(InMemoryStore::new());
    let now = now();
    // ⚠️ 种子按**本地**日界放（#778）：`now / DAY * DAY` 是 UTC 日界，
    //    本地凌晨跑时「今天」会种到昨天，整条测试的语义就没了。
    let today_start = local_day_start(now);
    // 「今天的」取今天已过去那段的正中间：既不在未来，也不会跨到昨天
    // （本地 00:00:00.x 那一瞬 `now == today_start`，取它自己也仍在今天）。
    let today_point = today_start + (now - today_start) / 2;
    // 出生在 9 天前的中午（用半天偏移而不是 +1h：夏令时那天只有 23/25 小时）
    seed_one(&store, "出生那天", today_start - 9 * DAY + 12 * 3_600_000);
    seed_one(&store, "今天的", today_point);
    let view = LegionMemoryView::new(store);
    let tool = LegionMemoryStatusTool::new(view);

    let out = tool.call("{}").await.expect("不该报错");

    // ⚠️ 只验**图表行** —— 图例里三个符号都有，验整坨会假绿
    let chart = chart_line(&out);
    assert!(chart.contains("─"), "⭐ 出生前要有 ─：{chart}");
    assert!(chart.contains("·"), "⭐ 真空白要有 ·：{chart}");
    // ⭐ 验**今天那一格**（图表最后一格），不是「图上随便有根柱」。
    //
    // ⚠️ 旧写法 `chart.contains("▁") || ...` 结构上不可失败：库非空 ⇔ 至少一格
    //    count > 0 ⇔ 图上至少一根柱（空库在 render 里更早就 return「按天统计不可用」了，
    //    轮不到这条断言）。实测（#778）：把今天的数据全删掉，它照样 ok。
    let last = chart.chars().last().expect("图表行不该为空");
    assert!(
        ('▁'..='▆').contains(&last),
        "⭐ 今天那格必须有柱（最后一格）：{chart}"
    );
}

/// ⭐ **峰值要标出来** —— 「哪天最多」是态势的一部分。
#[tokio::test]
async fn judge8_status_reports_peak() {
    let (view, _store) = seeded_three_days();
    let tool = LegionMemoryStatusTool::new(view);

    let out = tool.call("{}").await.expect("不该报错");

    assert!(
        out.contains("峰值"),
        "⭐ 要报出峰值（哪天最多、几条）：{out}"
    );
}

/// ⭐ **今天没过完要说** —— 否则 agent 会以为「今天只有 2 条」是终态。
///
/// 判据来源：#242 设计稿里的「今天还没过完，22 条不是最终数」。
#[tokio::test]
async fn judge8_status_marks_today_as_incomplete() {
    let (view, _store) = seeded_three_days();
    let tool = LegionMemoryStatusTool::new(view);

    let out = tool.call("{}").await.expect("不该报错");

    assert!(
        out.contains("过完") || out.contains("不是最终"),
        "⭐ 今天还没过完，柱高不是终态：{out}"
    );
}
