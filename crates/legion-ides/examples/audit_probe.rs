//! 手验 `legion_audit` / `legion_audit_detail` —— 在**真实库**上跑。
//!
//! 单测过了 ≠ 真数据没坏（`platform-tool-dev` §2）：
//! 真库里有并行调用、时间戳撞车、超长 arguments，这些单测的夹具未必都有。
//!
//! 用法：
//!
//! ```bash
//! cargo run -q -p legion-ides --example audit_probe -- ~/.legion/legion.db t1
//! # 第三个参数可选：调档的日期（不给 = 今天）。第 ⑧ 段会用它量 `dump_day` 的耗时。
//! cargo run -q -p legion-ides --example audit_probe -- ~/.legion/legion.db adai 2026-11-19
//! ```

use std::sync::Arc;

use ides_core::tool::Tool;
use legion_core::chat_log;
use legion_core::db::Db;
use legion_ides::audit_tool::{LegionAuditDetailTool, LegionAuditDumpTool, LegionAuditTool};
use legion_ides::scope::LegionScope;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| {
        let home = std::env::var("HOME").unwrap_or_default();
        format!("{home}/.legion/legion.db")
    });
    let agent = args.next().unwrap_or_else(|| "t1".to_string());
    let dump_date = args.next();

    let db = Arc::new(Db::open(std::path::Path::new(&path))?);
    // ⚠️ 真库要**先迁移**（v2 → v3 加 seq），否则查询会炸
    chat_log::migrate(&db)?;
    println!("库：{path}\nagent：{agent}\n");

    let scope = LegionScope::with_audit("/tmp", db.clone(), &agent);
    let list = LegionAuditTool::new(&scope);
    let detail = LegionAuditDetailTool::new(&scope);

    // ── ① 空参 = 最近 20 条 ──
    let raw = list.call("").await?;
    let v: serde_json::Value = serde_json::from_str(&raw)?;
    println!("① 空参（最近 20 条）");
    println!("   status = {}", v["status"]);
    let first_seq = v["items"][0]["seq"].as_i64();
    for it in v["items"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[])
        .iter()
        .take(3)
    {
        println!(
            "   seq={:<4} {:>5} ok={:<5} {}  args={}",
            it["seq"], it["name"], it["ok"], it["startedAt"], it["argsPreview"]
        );
    }

    // ── ② 三态筛选 ──
    println!("\n② 三态筛选");
    for f in ["succeeded", "failed", "pending"] {
        let v: serde_json::Value =
            serde_json::from_str(&list.call(&format!(r#"{{"ok":"{f}"}}"#)).await?)?;
        println!(
            "   ok={f:<10} matched={:<4} scanned={}",
            v["status"]["matched"], v["status"]["scanned"]
        );
    }

    // ── ③ 关键字 ──
    println!("\n③ 关键字（子串匹配）");
    for kw in [".rs", "nonexistent-xyz"] {
        let v: serde_json::Value =
            serde_json::from_str(&list.call(&format!(r#"{{"q":"{kw}"}}"#)).await?)?;
        println!("   q={kw:<18} matched={}", v["status"]["matched"]);
    }

    // ── ④ limit clamp ──
    println!("\n④ limit clamp");
    let v: serde_json::Value = serde_json::from_str(&list.call(r#"{"limit":9999}"#).await?)?;
    println!(
        "   要 {} 条 ⇒ 实际 {} 条; message = {:?}",
        v["status"]["limitRequested"],
        v["status"]["limitApplied"],
        v["message"].as_str().unwrap_or("(无)")
    );

    // ── ⑤ 详情：全文一个字不少 ──
    if let Some(seq) = first_seq {
        println!("\n⑤ 详情 seq={seq}");
        let v: serde_json::Value =
            serde_json::from_str(&detail.call(&format!(r#"{{"id":{seq}}}"#)).await?)?;
        let args_len = v["item"]["arguments"].as_str().map(str::len).unwrap_or(0);
        println!("   arguments 全文 {args_len} 字节");
        println!("   arguments = {}", v["item"]["arguments"]);
    }

    // ── ⑥ 看不到别人的 ──
    println!("\n⑥ 越权（拿别人的 agent_id 去查）");
    let other = LegionScope::with_audit("/tmp", db.clone(), "__nobody__");
    let v: serde_json::Value = serde_json::from_str(&LegionAuditTool::new(&other).call("").await?)?;
    println!(
        "   agent=__nobody__  matched={} scanned={}",
        v["status"]["matched"], v["status"]["scanned"]
    );

    // ── ⑦ 没有库时如实说看不到 ──
    println!("\n⑦ 没有库（LegionScope::bare）");
    let bare = LegionScope::bare("/tmp");
    let v: serde_json::Value = serde_json::from_str(&LegionAuditTool::new(&bare).call("").await?)?;
    println!("   status = {}", v["status"]);

    // ── ⑧ 调档（一天一档）：全文进文件，返回只有路径 ──
    //
    // ⭐ 这段就是「79 秒 vs 170 毫秒 vs 21 毫秒」那三个数怎么量的——
    //    留着它，下次改 `dump_day` 或换索引策略时能当场再量一遍。
    println!("\n⑧ 调档（一天一档）");
    // ⚠️ 落盘根指到临时子目录，别在用户真实的 `$TMPDIR/legion-audit-dump` 里攒东西
    let probe_root =
        std::env::temp_dir().join(format!("legion-audit-probe-dump-{}", std::process::id()));
    let dump = LegionAuditDumpTool::new(&scope).with_dump_root(probe_root);
    let mut req = serde_json::Map::new();
    if let Some(d) = &dump_date {
        req.insert("date".into(), serde_json::json!(d));
    }
    let t0 = std::time::Instant::now();
    let raw = dump
        .call(&serde_json::Value::Object(req).to_string())
        .await?;
    let ms = t0.elapsed().as_millis();
    let v: serde_json::Value = serde_json::from_str(&raw)?;
    println!("   item = {}", v["item"]);
    println!("   耗时 {ms} ms（含 SQL + 落盘）");
    if let Some(p) = v["item"]["path"].as_str() {
        let n = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        println!("   文件 {} 字节，存在 = {}", n, n > 0);
        // 抽查索引行能 grep 到
        let body = std::fs::read_to_string(p).unwrap_or_default();
        let n_headers = body.lines().filter(|l| l.starts_with("## seq=")).count();
        println!("   '## seq=' 行数 = {n_headers}");
    }
    println!("   message = {}", v["message"].as_str().unwrap_or_default());

    Ok(())
}
