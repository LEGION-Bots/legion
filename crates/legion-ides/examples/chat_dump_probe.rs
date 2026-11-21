//! 手验 `legion_chat_dump` —— 在**真实库**上跑（issue #755）。
//!
//! 单测过了 ≠ 真数据没坏：真库里有并行调用、半夜的轮次、超长思考、
//! 带图消息、`origin=injected` 的注入消息 —— 夹具未必都有。
//!
//! 用法：
//!
//! ```bash
//! # ⚠️ 先拷一份库再跑 —— `migrate` 会写库，别拿用户的真库试
//! cp ~/.legion/legion.db /tmp/probe.db
//! cargo run -q -p legion-ides --example chat_dump_probe -- /tmp/probe.db adai 2026-11-20
//! ```
//!
//! 它做三件事，都是**量数**而不是「看着对」：
//!
//! 1. 落盘一天，报轮数 / 消息数 / 调用数 / 文字量 / 文件大小
//! 2. 跑三种 `grep` 并计时（索引 / 跳一轮 / 去思考）—— 这是「不造检索工具」的成本面
//! 3. 打印头 40 行，人眼扫一眼格式对不对

use std::sync::Arc;
use std::time::Instant;

use ides_core::tool::Tool;
use legion_core::chat_log;
use legion_core::db::Db;
use legion_ides::chat_dump_tool::LegionChatDumpTool;
use legion_ides::scope::LegionScope;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| {
        let home = std::env::var("HOME").unwrap_or_default();
        format!("{home}/.legion/legion.db")
    });
    let agent = args.next().unwrap_or_else(|| "adai".to_string());
    let day = args.next();
    let root = std::env::temp_dir().join(format!("legion-chat-dump-probe-{}", std::process::id()));

    let db = Arc::new(Db::open(std::path::Path::new(&path))?);
    chat_log::migrate(&db)?;
    println!("库：{path}\nagent：{agent}\n落盘根：{}\n", root.display());

    let tool = LegionChatDumpTool::new(&LegionScope::with_audit("/tmp", db.clone(), &agent))
        .with_dump_root(&root);

    // ── ① 落盘耗时 ──
    let t0 = Instant::now();
    let raw = match &day {
        Some(d) => tool.call(&format!(r#"{{"date":"{d}"}}"#)).await?,
        None => tool.call("{}").await?,
    };
    let took = t0.elapsed();
    let v: serde_json::Value = serde_json::from_str(&raw)?;
    println!("① 落盘：{:.0} ms", took.as_secs_f64() * 1000.0);
    println!("   item = {}", v["item"]);
    println!("   返回 {} 字节（正文不进上下文）", raw.len());

    let Some(file) = v["item"]["path"].as_str() else {
        println!("\n{}", v["message"].as_str().unwrap_or("(没有 message)"));
        return Ok(());
    };
    let plain = std::fs::read_to_string(file)?;
    println!(
        "   文件 {} 字节 / {} 行",
        plain.len(),
        plain.lines().count()
    );

    // ── ② 三种 grep 的耗时（「不造检索工具」的成本面）──
    println!("\n② grep 计时（各跑 3 次取最好成绩）");
    let cases: [(&str, Vec<&str>); 3] = [
        ("列轮次", vec!["-c", "^## turn="]),
        ("列调用", vec!["-c", "^### call "]),
        ("去思考", vec!["-vc", "^> "]),
    ];
    for (label, flags) in cases {
        let mut best = f64::MAX;
        for _ in 0..3 {
            let t = Instant::now();
            let out = std::process::Command::new("grep")
                .args(&flags)
                .arg(file)
                .output()?;
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
            if !out.status.success() && out.status.code() != Some(1) {
                println!(
                    "   ⚠️ grep {flags:?} 失败：{}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
        }
        // 命中数单独跑一次（上面那轮已经耗掉了 out）
        let count = std::process::Command::new("grep")
            .args(&flags)
            .arg(file)
            .output()?;
        println!(
            "   {label:<6} {best:>6.1} ms    命中 {}",
            String::from_utf8_lossy(&count.stdout).trim()
        );
    }

    // ── ③ 头 40 行，人眼扫格式 ──
    println!("\n③ 头 40 行");
    for line in plain.lines().take(40) {
        println!("   {line}");
    }
    Ok(())
}
