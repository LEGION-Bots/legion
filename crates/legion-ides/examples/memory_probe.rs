//! 手验记忆三件套 —— 在**真库副本**上跑。
//!
//! 单测过了 ≠ 真数据没坏（`platform-tool-dev` §2）：
//! 真库里有 404 条 REM、4 万字 SELF、HLC 时间戳，单测的夹具造不出这个量级。
//!
//! ⚠️ **只跑副本**：原库正被 legion 主进程独占锁持有（redb 单写者）。
//!
//! 用法：
//!
//! ```bash
//! cp ~/.legion/profiles/t1/memory.redb /tmp/t1-memory.redb
//! cargo run -q -p legion-ides --example memory_probe -- /tmp/t1-memory.redb
//! ```

use std::sync::Arc;

use ides_core::gnm::RedbStore;
use ides_core::tool::Tool;
use legion_ides::memory_tools::{
    LegionMemoryStatusTool, LegionReadMemoryTool, LegionRecallMemoryTool,
};
use legion_ides::memory_view::LegionMemoryView;

fn dump(label: &str, s: &str) {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    println!("\n════════ {label} ════════");
    println!("【字符数】{n}");
    if n <= 1200 {
        println!("--- 全文 ---\n{s}");
    } else {
        let head: String = chars.iter().take(700).collect();
        let tail: String = chars.iter().skip(n.saturating_sub(250)).collect();
        println!("--- 头 700 ---\n{head}");
        println!("--- 尾 250 ---\n{tail}");
    }
}

fn first_id(s: &str) -> Option<u64> {
    let start = s.find("〔id=")? + "〔id=".len();
    let rest = &s[start..];
    let end = rest.find('〕')?;
    rest[..end].trim().parse().ok()
}

/// 生成一个**本次运行才存在**的「不存在的词」。
///
/// ## ⚠️ 为什么不能写死一个「冷门词」
///
/// 写死的词会腐烂 —— 不是「可能」，是「一定」，而且腐得很快：
///
/// | 日期 | 用的词 | 结果 |
/// |---|---|---|
/// | 2026-11-07 | 「量子色动力学博士论文答辩」 | 命中 5 条（我下午讨论过它） |
/// | 2026-11-09 | 「鳄鱼养殖水质监测周报」 | 命中 2 条（我讲「我用它验证」的那句话进了库） |
///
/// 两次的机制完全一样：**验证工具本身在对话里被提到，于是被记忆化**。
/// 换词只能拖一时 —— 所以换成随机的。
///
/// ## 为什么是这个形状
///
/// - 纯 ASCII 标识符（不是中文词）—— 分词器不会把它切成中文 n-gram
/// - 16 位十六进制 —— 撞库概率可忽略
/// - 前缀 `probe-miss-` 让它在输出里一眼能认出来
///
/// ⚠️ 不保证**绝对**不命中：如果哪天库大到能装下随机串，那也得认。
/// 但那种情况下的「命中」本身就是真发现，不是测试假绿。
fn fresh_miss_word() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // 异或一下进程号，避免「同一纳秒重跑」时两次拿到同一个词
    let mix = nanos ^ ((std::process::id() as u128) << 32);
    format!("probe-miss-{mix:016x}")
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .expect("用法: memory_probe <copy.redb>");
    println!("库: {path}");
    let store = Arc::new(RedbStore::open_without_maintenance(&path)?);
    let view = LegionMemoryView::new(store);
    println!("REM 条数: {}", view.rem_count()?);

    let tool = LegionMemoryStatusTool::new(view.clone());
    dump("memory_status", &tool.call("{}").await?);

    let tool = LegionRecallMemoryTool::new(view.clone());
    let hit = tool.call(r#"{"query":"番茄炒蛋"}"#).await?;
    dump("recall_memory('番茄炒蛋')", &hit);

    // ⚠️ **「不存在的词」必须真的不存在** —— 而「真的不存在」不能用固定词保证。
    //
    //    2026-11-07 踩第一次：我拿「量子色动力学博士论文答辩」当不存在的词，
    //    结果 recall 返回 5 条命中 —— 因为**我下午在对话里讨论过这个词**，
    //    它已经被写进记忆了。
    //
    //    2026-11-09 踩第二次：换上来躲第一次的那个词
    //    （「鳄鱼养殖水质监测周报」）**也被写进库了** ——
    //    因为我在对话里说「我用这个词验证判据 1」，那句话本身被提炼成 REM，
    //    里面就含这个短语。第三次同一个坑。
    //
    //    ⇒ 结论不是「找个更冷门的词」，而是「**任何固定词都会腐烂**」：
    //      只要它在对话里被提到过，它就会进库；而验证工具本身
    //      恰恰是在对话里被提到的。
    //
    //    ⇒ 默认值改成**运行时随机** —— 唯一不可能被提前记忆化的东西。
    //      （传第二个参数仍然可以指定词，但只在你知道它没进库时才该用。）
    let miss_word = std::env::args().nth(2).unwrap_or_else(fresh_miss_word);
    let miss = tool.call(&format!(r#"{{"query":"{miss_word}"}}"#)).await?;
    dump(&format!("recall_memory('{miss_word}') ← 判据1"), &miss);

    let tool = LegionReadMemoryTool::new(view.clone());
    if let Some(id) = first_id(&hit) {
        println!("\n（从 recall 输出抠到 id = {id}）");
        dump(
            &format!("read_memory(id={id}, back=2, forward=2)"),
            &tool
                .call(&format!(r#"{{"id":{id},"back":2,"forward":2}}"#))
                .await?,
        );
    } else {
        println!("⚠️ recall 输出里没有 〔id=...〕 —— 这本身是个发现");
    }

    dump(
        "read_memory(不存在的 id) ← 判据2",
        &tool.call(r#"{"id":999999999999999999}"#).await?,
    );

    Ok(())
}
