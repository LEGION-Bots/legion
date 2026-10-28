//! 在**真实库**上手验 `list_turns_full`（N+1 修法）。
//!
//! ```bash
//! cargo run -q -p legion-ides --example turns_full_probe -- ~/.legion/legion.db t1
//! ```
//!
//! 验三件事：
//!
//! | # | 验什么 | 为什么 |
//! |---|---|---|
//! | ① | 一次拿回正文，**不是摘要** | 这是 N+1 存在的理由 |
//! | ② | 顺序跟 `list_turns` **一致** | 不一致前端会渲染反 |
//! | ③ | 体积多大 | 决定默认 limit |

use std::sync::Arc;

use legion_core::chat_log;
use legion_core::db::Db;
use legion_core::domain::chat::TurnQuery;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| {
        let home = std::env::var("HOME").unwrap_or_default();
        format!("{home}/.legion/legion.db")
    });
    let agent = args.next().unwrap_or_else(|| "t1".to_string());

    let db = Arc::new(Db::open(std::path::Path::new(&path))?);
    chat_log::migrate(&db)?;
    println!("库: {path}\nagent: {agent}\n");

    // ── ① 摘要 vs 全文 ──
    let briefs = chat_log::list_turns(
        &db,
        &agent,
        &TurnQuery {
            limit: Some(30),
            ..Default::default()
        },
    )?;
    let fulls = chat_log::list_turns_full(
        &db,
        &agent,
        &TurnQuery {
            limit: Some(30),
            ..Default::default()
        },
    )?;

    println!("① 摘要 {} 轮 / 全文 {} 轮", briefs.len(), fulls.len());
    if let (Some(b), Some(f)) = (briefs.first(), fulls.first()) {
        println!(
            "   第 1 轮 brief.first_user  = {} 字",
            b.first_user.chars().count()
        );
        println!("   第 1 轮 full.messages     = {} 条消息", f.messages.len());
        let total: usize = f.messages.iter().map(|m| m.content.chars().count()).sum();
        println!("   正文总字数 = {total}");
        println!(
            "   ⇒ {}",
            if f.messages.is_empty() {
                "⚠️ 全文是空的！"
            } else if total > b.first_user.chars().count() {
                "✅ 全文确实比摘要多（拿到了正文）"
            } else {
                "（这一轮正文本来就很短）"
            }
        );
    }

    // ── ② 顺序一致 ──
    let bids: Vec<String> = briefs.iter().map(|b| b.id.clone()).collect();
    let fids: Vec<String> = fulls.iter().map(|t| t.id.clone()).collect();
    println!(
        "\n② 顺序一致: {}",
        if bids == fids {
            "✅ 完全相同"
        } else {
            "❌ 不一致！"
        }
    );
    if bids != fids {
        println!("   briefs: {bids:?}");
        println!("   fulls:  {fids:?}");
    }

    // ── ③ 体积 ──
    println!("\n③ 体积（决定默认 limit）");
    for n in [10usize, 30, 50, 100] {
        let turns = chat_log::list_turns_full(
            &db,
            &agent,
            &TurnQuery {
                limit: Some(n),
                ..Default::default()
            },
        )?;
        // 粗略估算：消息正文 + 每条约 200 字节的 JSON 开销
        let bytes: usize = turns
            .iter()
            .flat_map(|t| t.messages.iter())
            .map(|m| m.content.len() + m.reasoning.as_ref().map(|r| r.len()).unwrap_or(0) + 200)
            .sum();
        let max_turn = turns
            .iter()
            .map(|t| t.messages.iter().map(|m| m.content.len()).sum::<usize>())
            .max()
            .unwrap_or(0);
        println!(
            "   limit={n:<4} 实际 {} 轮  ≈ {:.1} KB  单轮最大 {:.1} KB",
            turns.len(),
            bytes as f64 / 1024.0,
            max_turn as f64 / 1024.0
        );
    }

    // ── ④ 越权 ──
    let nobody = chat_log::list_turns_full(&db, "__nobody__", &TurnQuery::default())?;
    println!(
        "\n④ agent=__nobody__ → {} 轮 {}",
        nobody.len(),
        if nobody.is_empty() {
            "✅"
        } else {
            "❌ 越权！"
        }
    );

    // ── ⑤ 分组的正确性 ──
    println!("\n⑤ 抽查：每一轮的 turn_id 前缀 = agent？");
    let mut bad = 0;
    for t in &fulls {
        if !t.id.starts_with(&format!("{agent}#")) {
            println!("   ❌ {} 不属于 {agent}", t.id);
            bad += 1;
        }
    }
    println!(
        "   {} {}",
        bad,
        if bad == 0 {
            "✅ 全部合规"
        } else {
            "❌ 有串号！"
        }
    );

    Ok(())
}
