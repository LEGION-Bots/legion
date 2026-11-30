//! **#1237 ① 的端到端判据** —— 审计事件到底有没有落进日志文件。
//!
//! `tests/oauth_audit.rs` 那一条守的是**形状**（纯数据）；这一条守的是**通道**：
//! `audit::emit` → `tracing` → `tracing_bridge::LegionLayer` → `LogWriter` → 磁盘。
//!
//! # 为什么必须单独一个文件
//!
//! `tracing_bridge::install` 是 `set_global_default` —— **进程级、只能成功一次**。
//! 放进多测试的文件里会污染同进程的其它测试（`cargo test` 默认多线程共享进程）。
//! 同 `tests/tracing_bridge_install.rs` 的先例。
//!
//! # 这条守的病
//!
//! 「代码里写了 `tracing::warn!`」≠「日志文件里有那一行」。中间隔着：subscriber 装没装、
//! 级别过不过、Layer 的字段采集对不对、writer 的目录在不在。
//! 2026-11-29 那次「重连失败只有一句、说完没下文」正是**通道这一层**没接上的另一种形态 ——
//! 当时连那一句都是前端 console 转发过来的，core 侧一个字都没写。

use legion_core::logging::{LogConfig, LogLevel, LogWriter};
use legion_core::mcp::oauth::audit::{self, Audit, BearerMark};

fn writer_for(tmp: &std::path::Path) -> std::sync::Arc<LogWriter> {
    std::sync::Arc::new(LogWriter::new(LogConfig {
        dir: tmp.to_path_buf(),
        fallback_dir: tmp.join("fallback"),
        // ⚠️ **Trace**：这条测试要同时验「warn 落了」和「info 也落了」，
        //    不能被 WARN 闸门挡住。生产默认是 WARN，那条策略另有一条测试守
        //    （`oauth_audit.rs::level_makes_failures_visible_in_release`）。
        level: LogLevel::Trace,
        max_file_bytes: 10 * 1024 * 1024,
        keep_days: 7,
        crash_keep_days: 30,
        max_total_bytes: 50 * 1024 * 1024,
    }))
}

fn read_all(tmp: &std::path::Path) -> (String, Vec<serde_json::Value>) {
    let mut raw = String::new();
    for entry in std::fs::read_dir(tmp).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("legion-") && name.ends_with(".jsonl") {
            raw.push_str(&std::fs::read_to_string(entry.path()).unwrap());
        }
    }
    let records = raw
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    (raw, records)
}

#[test]
fn emit_really_lands_in_the_log_file() {
    assert!(
        !tracing::dispatcher::has_been_set(),
        "本测试二进制里已经有全局 subscriber ⇒ 这条测试的前提不成立"
    );

    let tmp_dir = tempfile::Builder::new()
        .prefix("legion-oauth-audit-")
        .tempdir()
        .expect("建临时目录失败");
    let tmp = tmp_dir.path().to_path_buf();

    assert!(
        legion_core::logging::tracing_bridge::install(writer_for(&tmp), "audit-e2e"),
        "装 subscriber 失败"
    );

    // ── 一条「带了票被 401 拒」──────────────────────────────
    //
    // ⚠️ 这里的 token 字符串是**故意可 grep 的**（真实票据不会长这样）：
    //    后面那条负向断言要在文件全文里搜它。
    const SECRET: &str = "SECRET-TOKEN-MUST-NOT-APPEAR";
    audit::emit(&Audit::Rejected {
        server: "t1.sentry".to_string(),
        bearer: audit::mark_bearer(Some(SECRET)),
        client: audit::mark_client(Some("client-abc")),
        http: 401,
        challenge: Some("invalid_token".to_string()),
        after_refresh: false,
    });

    // ── 一条「刷新成功」—— level 是 INFO ─────────────────────
    audit::emit(&Audit::Refreshed {
        server: "t1.sentry".to_string(),
        bearer: BearerMark::Present {
            sha8: "deadbeef".to_string(),
        },
        ok: true,
        detail: None,
    });

    let (raw, records) = read_all(&tmp);

    assert_eq!(
        records.len(),
        2,
        "应该正好落两条（Rejected + Refreshed），实际：{raw}"
    );

    // ── Rejected 那一条的形状 ─────────────────────────────
    let rejected = records
        .iter()
        .find(|r| r["level"] == "warn")
        .unwrap_or_else(|| panic!("没找到那条 warn：{raw}"));

    // ⚠️ `src` 是 `upstream` —— 见 `audit.rs` 模块注释「为什么是 tracing」。
    //    这条断言是**故意钉住**这个已知偏差的：改了 `LogSource` 分类就会红，
    //    提醒改的人回来更新注释（而不是让它悄悄漂成两种说法）。
    assert_eq!(rejected["src"], "upstream");
    assert_eq!(
        rejected["fields"]["target"], "legion_core::mcp::oauth::audit",
        "`fields.target` 是唯一能把这条从上游日志里认出来的键"
    );
    assert_eq!(
        rejected["fields"]["channel"], "mcp-auth",
        "`channel` 是给人 grep 用的过滤键"
    );
    assert_eq!(rejected["session"], "audit-e2e");

    // `event` 是一串 JSON（摊平后塞进一个字段，见 `emit` 的注释）
    let payload: serde_json::Value =
        serde_json::from_str(rejected["fields"]["event"].as_str().unwrap()).unwrap();
    assert_eq!(payload["op"], "rejected");
    assert_eq!(payload["server"], "t1.sentry");
    assert_eq!(payload["http"], 401);
    assert_eq!(payload["challenge"], "invalid_token");
    assert_eq!(payload["afterRefresh"], false);
    assert_eq!(payload["bearer"]["state"], "present");
    assert_eq!(payload["client"]["state"], "known");

    // ⛔ 红线：**整个文件**（不是这一条）都不能出现 token 原文
    assert!(
        !raw.contains(SECRET),
        "日志文件里出现了 token 明文 —— 用户会把它贴给别人看！\n{raw}"
    );

    // ── Refreshed 那一条：level 必须是 info ────────────────
    //
    // 这条断言的意思是：**「刷新成功」在发布版（默认 WARN）里看不见**。
    // 它是设计（`audit.rs` 模块注释那张表），不是遗漏 —— 判据钉住它，
    // 免得下次有人把成功也改成 warn 却没意识到自己在改可见性策略。
    let refreshed = records
        .iter()
        .find(|r| r["level"] == "info")
        .unwrap_or_else(|| panic!("没找到那条 info：{raw}"));
    assert_eq!(
        refreshed["fields"]["target"],
        "legion_core::mcp::oauth::audit"
    );
    let payload: serde_json::Value =
        serde_json::from_str(refreshed["fields"]["event"].as_str().unwrap()).unwrap();
    assert_eq!(payload["op"], "refreshed");
    assert_eq!(payload["ok"], true);
}
