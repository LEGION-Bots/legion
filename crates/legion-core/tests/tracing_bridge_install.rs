use legion_core::logging::tracing_bridge;

/// ⭐ **`install` 的全局唯一性测试**（issue #31 硬约束 4）。
///
/// ⚠️ **必须单独一个文件**：`set_global_default` 是**进程级**的，
/// 同一个测试二进制里再装一次必然失败 —— 放模块内会污染同进程的其他测试
/// （`cargo test` 默认多线程共享进程）。
///
/// 这里验两条：
/// 1. 第一次装**成功**，且装完真的能落盘（证明 `install` 不是空壳）；
/// 2. 第二次装**失败但返回 false，不 panic**（日志不该是单点故障）。
#[test]
fn install_succeeds_once_then_returns_false_without_panicking() {
    // 前置条件：本二进制里没人装过（`install` 是本进程第一次调）
    assert!(
        !tracing::dispatcher::has_been_set(),
        "本测试二进制里已经有全局 subscriber ⇒ 这条测试的前提不成立"
    );

    // ⚠️ 目录唯一性**不能靠时钟**（#958）：同一 test binary 里的测试跑在
    //    同一个进程里，`process::id()` 恒定；而 `SystemTime::now()` 高频取样会重复
    //    （实测：Windows 上 6000 次仅 1246 个不同值）。
    //    交给 `tempfile`：建目录失败时**重试**，不靠时钟赌。
    let tmp_dir = tempfile::Builder::new()
        .prefix("legion-tracing-install-")
        .tempdir()
        .expect("建临时目录失败");
    let tmp = tmp_dir.path().to_path_buf();
    let writer = std::sync::Arc::new(legion_core::logging::LogWriter::new(
        legion_core::logging::LogConfig {
            dir: tmp.clone(),
            // ⚠️ 兜底目录不能落到真实的 `%TEMP%/legion-crash`（那是真机数据）
            fallback_dir: tmp.join("fallback"),
            level: legion_core::logging::LogLevel::Trace,
            max_file_bytes: 10 * 1024 * 1024,
            keep_days: 7,
            crash_keep_days: 30,
            max_total_bytes: 50 * 1024 * 1024,
        },
    ));

    // ① 第一次：装成功
    assert!(
        tracing_bridge::install(writer.clone(), "install-test"),
        "第一次 set_global_default 应该成功"
    );
    assert!(tracing::dispatcher::has_been_set());

    // 装完真的能落盘（不是空壳）
    tracing::warn!(raw_id = 7, "install 之后的真实事件");
    let mut lines = String::new();
    for entry in std::fs::read_dir(&tmp).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("legion-") && name.ends_with(".jsonl") {
            lines.push_str(&std::fs::read_to_string(entry.path()).unwrap());
        }
    }
    let records: Vec<serde_json::Value> = lines
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(
        records.len(),
        1,
        "install 之后应该落一条，实际 {records:#?}"
    );
    assert_eq!(records[0]["src"], "upstream");
    assert_eq!(records[0]["level"], "warn");
    assert_eq!(records[0]["fields"]["raw_id"], 7);
    assert_eq!(records[0]["session"], "install-test");

    // ② 第二次：失败 ⇒ 返回 false，**不 panic**
    let again = tracing_bridge::install(writer, "second");
    assert!(
        !again,
        "第二次 set_global_default 必然失败 ⇒ 应该返回 false"
    );
    // 而且第二次装失败之后，原来的 subscriber 依然在工作（没被搞坏）
    tracing::warn!("装失败之后照样要能打");
    let mut after = String::new();
    for entry in std::fs::read_dir(&tmp).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("legion-") && name.ends_with(".jsonl") {
            after.push_str(&std::fs::read_to_string(entry.path()).unwrap());
        }
    }
    assert_eq!(
        after.lines().count(),
        2,
        "第二次 install 失败不该影响已经装好的那条"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
