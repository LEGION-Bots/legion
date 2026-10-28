//! 在**真实库**上手验聊天记录查询（`list_turns` 的新筛选 + 结论段 + 按天聚合）。
//!
//! 用法：
//!
//! ```bash
//! cargo run -q -p legion-ides --example turns_probe -- ~/.legion/legion.db t1
//! ```
//!
//! 判据（`platform-tool-dev` §2）：单测过了 ≠ 真数据没坏。
//! 真数据里有并行调用、超长消息、各种奇怪排版 —— 夹具未必都有。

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

    // ── ① 空参：最近几条 ──
    let all = chat_log::list_turns(&db, &agent, &TurnQuery::default())?;
    println!("① 空参 → {} 轮", all.len());
    for b in all.iter().take(3) {
        println!(
            "   seq={:<3} {}  first_user={:?}",
            b.cursor,
            b.started_at,
            trunc(&b.first_user, 40)
        );
        println!(
            "        last_reply = {:?}",
            b.last_reply.as_deref().map(|s| trunc(s, 70))
        );
        println!("        msg_count  = {}", b.message_count);
    }

    // ── ② 结论段是不是真的「最后一段」──
    println!("\n② 结论段检查（取最近一条，看最后一条 assistant 原文）");
    if let Some(b) = all.first() {
        let turn = chat_log::get_turn(&db, &b.id)?;
        if let Some(t) = turn {
            let last_asst = t
                .messages
                .iter()
                .rev()
                .find(|m| m.role == legion_core::domain::chat::ChatRole::Assistant);
            match last_asst {
                Some(m) => {
                    println!(
                        "   最后一条 assistant 全文 {} 字：",
                        m.content.chars().count()
                    );
                    for (i, para) in m.content.split("\n\n").enumerate() {
                        let p = para.trim();
                        if p.is_empty() {
                            continue;
                        }
                        println!("     段{}: {:?}", i + 1, trunc(p, 60));
                    }
                    println!(
                        "   ⇒ 取出来的 = {:?}",
                        b.last_reply.as_deref().map(|s| trunc(s, 60))
                    );
                }
                None => println!("   （这一轮没有 assistant 消息）"),
            }
        }
    }

    // ── ③ 关键字 ──
    println!("\n③ 关键字（子串匹配任意一条消息）");
    for kw in ["cargo", "seq", "完全不存在的词zzz"] {
        let n = chat_log::list_turns(
            &db,
            &agent,
            &TurnQuery {
                q: Some(kw.into()),
                ..Default::default()
            },
        )?
        .len();
        println!("   q={kw:<20} → {n} 轮");
    }

    // ── ④ 时间范围（闭区间）──
    println!("\n④ 时间范围");
    let n = chat_log::list_turns(
        &db,
        &agent,
        &TurnQuery {
            from: Some("2026-10-28T00:00:00Z".into()),
            to: Some("2026-10-28T23:59:59Z".into()),
            ..Default::default()
        },
    )?
    .len();
    println!("   10-28 全天 → {n} 轮");

    // ── ⑤ 按天聚合（日期选择器置灰用）──
    println!("\n⑤ days_with_turns（哪些天有记录）");
    for m in [9, 10] {
        println!(
            "   2026-{:02} → {:?}",
            m,
            chat_log::days_with_turns(&db, &agent, 2026, m, 480)?
        );
    }

    // ── ⑥ 只看自己 ──
    println!("\n⑥ 越权检查");
    let nobody = chat_log::list_turns(&db, "__nobody__", &TurnQuery::default())?;
    println!("   agent=__nobody__ → {} 轮", nobody.len());

    Ok(())
}

fn trunc(s: &str, n: usize) -> String {
    let v: Vec<char> = s.chars().take(n).collect();
    let mut out: String = v.into_iter().collect();
    if s.chars().count() > n {
        out.push('…');
    }
    out
}
