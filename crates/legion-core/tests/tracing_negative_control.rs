//! ⭐⭐ **负向对照**（issue #31 的核心证据）—— 独立测试二进制 = 独立进程。
//!
//! 断言链：
//!
//! | 步骤 | 期望 |
//! |---|---|
//! | ① 不装任何 subscriber，打一条 `tracing::warn!` | 日志文件**一个字节都不多** |
//! | ② 装上 `LegionLayer`，**同一个调用**再打一次 | 文件里出现**正好一条** |
//!
//! 唯一变量 = 有没有 subscriber ⇒ 这才能证明「修复前是真丢了」，
//! 而不是「其实有人接了」。
//!
//! ⚠️ **为什么必须单独一个文件**：
//! `tracing::dispatcher::has_been_set()` 是**进程级**的（`EXISTS` 原子），
//! 而 `with_default` 也会把它置 true。放在 `src/` 的 `#[cfg(test)]` 里，
//! 同进程的其他测试一跑（libtest 默认多线程共享进程），
//! 「本进程没装过 subscriber」这个前提就不成立 —— 实测直接挂在这个断言上。
//! 独立二进制 = 独立进程 ⇒ 前提可控。

use std::sync::Arc;

use legion_core::logging::tracing_bridge::LegionLayer;
use legion_core::logging::{LogConfig, LogLevel, LogWriter};

fn writer(dir: &std::path::Path) -> Arc<LogWriter> {
    Arc::new(LogWriter::new(LogConfig {
        dir: dir.to_path_buf(),
        // ⚠️ 兜底目录不能落到真实的 `%TEMP%/legion-crash`（那是真机数据）
        fallback_dir: dir.join("fallback"),
        level: LogLevel::Trace,
        max_file_bytes: 10 * 1024 * 1024,
        keep_days: 7,
        crash_keep_days: 30,
        max_total_bytes: 50 * 1024 * 1024,
    }))
}

/// 读日志目录里所有 `legion-*.jsonl` 的行。
fn read_lines(dir: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("legion-") || !name.ends_with(".jsonl") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        out.extend(text.lines().map(str::to_string));
    }
    out
}

#[test]
fn without_subscriber_nothing_is_written_with_it_exactly_one() {
    use tracing_subscriber::layer::SubscriberExt;

    // ── 前提：本进程（独立二进制）里没有任何 dispatcher ──
    assert!(
        !tracing::dispatcher::has_been_set(),
        "本进程里已经有 dispatcher ⇒ 负向对照的前提不成立"
    );

    // ── ① 负向：不装 subscriber（= 修复前的 legion）──
    let tmp_before = tempfile::tempdir().unwrap();
    // writer 建好了，但**没接进任何 subscriber**
    let _unused_writer = writer(tmp_before.path());

    tracing::warn!(raw_id = 42, "测试事件");

    let before_files: Vec<String> = std::fs::read_dir(tmp_before.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    let before_lines = read_lines(tmp_before.path());

    println!("【① 不装 subscriber】目录内容 = {before_files:?}");
    println!("【① 不装 subscriber】日志行数 = {}", before_lines.len());

    assert!(
        before_files.is_empty(),
        "没有 subscriber 时连日志文件都不该被创建，实际 {before_files:?}"
    );
    assert!(
        before_lines.is_empty(),
        "没有 subscriber 时不该有任何日志行，实际 {before_lines:?}"
    );

    // ── ② 正向：装上 Layer，**同一个调用** ──
    let tmp_after = tempfile::tempdir().unwrap();
    let w = writer(tmp_after.path());
    let subscriber = tracing_subscriber::registry().with(LegionLayer::new(w, "neg-ctl"));

    tracing::subscriber::with_default(subscriber, || {
        tracing::warn!(raw_id = 42, "测试事件");
    });

    let after_lines = read_lines(tmp_after.path());
    println!("【② 装上 Layer】日志行数 = {}", after_lines.len());
    for line in &after_lines {
        println!("【② 装上 Layer】{line}");
    }

    assert_eq!(after_lines.len(), 1, "装上之后必须正好落一条");
    let rec: serde_json::Value = serde_json::from_str(&after_lines[0]).unwrap();
    assert_eq!(rec["src"], "upstream");
    assert_eq!(rec["level"], "warn");
    assert_eq!(rec["msg"], "测试事件");
    assert_eq!(rec["fields"]["raw_id"], 42);
}
