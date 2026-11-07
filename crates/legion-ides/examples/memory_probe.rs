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

    // ⚠️ **「不存在的词」必须真的不存在**。
    //
    //    2026-11-07 踩过：我拿「量子色动力学博士论文答辩」当「不存在的词」，
    //    结果 recall 返回 5 条命中 —— 因为**我下午在对话里讨论过这个词**，
    //    它已经被写进记忆了（那条记忆 1 万多字符，把整个 query 的 n-gram 全覆盖）。
    //
    //    ⇒ 教训：**测试词本身会被记忆化**。真库验证要用与对话无关的词。
    //    （这跟判据 1 是两件事：渲染层没撒谎，它如实说「就这 5 条」；
    //      错的是「这几条相不相关」—— 那归检索层，不归这里。）
    let miss_word = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "鳄鱼养殖水质监测周报".to_string());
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
