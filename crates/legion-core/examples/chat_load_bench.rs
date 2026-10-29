//! 手验（#131 探针）：在**真库**上量 `list_turns_full` 的耗时与体积。
//!
//! ```bash
//! cargo run -q -p legion-core --example chat_load_bench
//! cargo run -q -p legion-core --example chat_load_bench -- <agent_id> <limit>
//! ```
//!
//! 目的：把「切 agent 卡」拆开，先量**后端只占多少**。
//! 如果后端只有几毫秒，那 800ms 就全在前端（IPC 传输 + 渲染），
//! 优化方向完全不同 —— 所以这个数字必须先拿到。
//!
//! ⚠️ 只读，不写库。

use legion_core::chat_log::list_turns_full;
use legion_core::domain::chat::TurnQuery;
use legion_core::paths::Roots;
use legion_core::Db;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let agent_id = args.get(1).cloned().unwrap_or_else(|| "t1".to_string());
    let limit: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(30);

    let roots = Roots::detect();
    let db_path = roots.legion_db();
    println!("═══ chat_load_bench（#131）═══");
    println!("库  = {}", db_path.display());
    println!("agent = {agent_id}   limit = {limit}\n");

    let db = Db::open(&db_path)?;

    // 跑 5 次：第一次含建连接/预热，后面 4 次是稳态
    let mut times = Vec::new();
    let mut last: Option<(usize, usize)> = None; // (轮数, 消息数)

    for i in 0..5 {
        let q = TurnQuery {
            q: None,
            from: None,
            to: None,
            limit: Some(limit),
            cursor: None,
        };
        let t0 = std::time::Instant::now();
        let turns = list_turns_full(&db, &agent_id, &q)?;
        let dt = t0.elapsed();

        let msgs: usize = turns.iter().map(|t| t.messages.len()).sum();
        let bytes: usize = turns
            .iter()
            .flat_map(|t| t.messages.iter())
            .map(|m| {
                m.content.len()
                    + m.reasoning.as_ref().map(|s| s.len()).unwrap_or(0)
                    + m.parts
                        .iter()
                        .map(|p| match p {
                            legion_core::domain::chat::ChatPart::Text { text } => text.len(),
                            legion_core::domain::chat::ChatPart::Image { url } => url.len(),
                        })
                        .sum::<usize>()
            })
            .sum();

        let tag = if i == 0 {
            "首次(含预热)"
        } else {
            "稳态      "
        };
        println!(
            "  {tag}  {:>7.2}ms   轮={:<3} 消息={:<4} 正文={:.1}KB",
            dt.as_secs_f64() * 1000.0,
            turns.len(),
            msgs,
            bytes as f64 / 1024.0
        );
        times.push(dt.as_secs_f64() * 1000.0);
        last = Some((turns.len(), msgs));
    }

    let steady: Vec<f64> = times[1..].to_vec();
    let avg = steady.iter().sum::<f64>() / steady.len() as f64;
    let max = steady.iter().cloned().fold(0.0_f64, f64::max);
    let min = steady.iter().cloned().fold(f64::MAX, f64::min);

    println!(
        "\n稳态: 平均 {avg:.2}ms  最小 {min:.2}ms  最大 {max:.2}ms  （n={}）",
        steady.len()
    );
    if let Some((t, m)) = last {
        println!("返回: {t} 轮 / {m} 条消息");
    }
    println!("\n判读：这段数字 = 「后端读库 + 反序列化成领域对象」。");
    println!("      前端总耗时减去它，才是 IPC 传输 + 反序列化 + 渲染。");

    Ok(())
}
