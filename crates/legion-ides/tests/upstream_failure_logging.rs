//! **上游失败日志的端到端**：turn 失败时 ides-core 的 `error!` 真的落进 legion 的 JSONL。
//!
//! # 这个测试守什么
//!
//! 升 rev 到 `d0bdf2f` 的那一刻，两侧各自都有过"接日志"的改动：
//!
//! | 位置 | 谁 | 做了什么 |
//! |---|---|---|
//! | `agent_cmds.rs:389` | legion #730 | `AgentEvent::Error` 的 detail → `write_log` |
//! | `ides_core::agent::drive()` | ides-core #78 | turn 失败 → `tracing::error!` |
//!
//! **两边都写完，不等于日志里真有。** 中间还隔着一层 `tracing_bridge`，而
//! `tracing` 宏在**没有 subscriber 时是 no-op** —— 连"我丢了一条"都不会说。
//!
//! ⇒ 装**生产用的那个** subscriber（`tracing_bridge::install`），跑一轮
//! **必然失败**的 turn，然后从写出来的 JSONL 文件里捞。
//!
//! # ⚠️⚠️ 为什么断言这么松
//!
//! 不断言文案（"turn 失败"），只断言两件事：
//!
//! | 断言 | 守什么 |
//! |---|---|
//! | 文件里有 `src=upstream` + `level=error` 的行 | **通道**通着（上游日志 → legion 日志文件） |
//! | 那行带 `turn_id` 字段 | 是 `drive()` 收口点那条，不是别处蹭进来的 |
//!
//! 判据：**守「上游失败日志能不能进 legion 的日志文件」这条通道**，
//! 不守「ides-core 写了什么字」。
//!
//! 文案改一个字就让 legion 的测试红，是错的耦合（跨仓绑文案）；通道断了
//! 没人知道，才是真的漏。字段名是**行为契约**（`turn_id` 是定位唯一一轮的依据），
//! 值得守。
//!
//! # ⚠️ 本文件只验 tracing 那一段
//!
//! `agent_cmds.rs` 的 `write_log` 在 **webui 层**，本 crate 的测试跑不到它。
//! 那一段由 `legion-webui` 的 `tauri_state_types.rs` 守接口形态 + **真机验收**守
//! "日志里真有那一行"。两段不重叠，别把这里的绿当成那边的证明。
//!
//! # ⚠️ 为什么能在这里装全局 subscriber
//!
//! `set_global_default` 一个进程只能成功一次。**每个 integration test 文件
//! 是独立二进制 = 独立进程** ⇒ 本文件独占，不会和 `usage_trace_e2e` 抢。
//!
//! 同理，ides-core 那条 `error!` 的 **callsite interest 缓存**在这里不会中毒：
//! 本进程里它只会被本测试触发，而触发时 subscriber 已经装好了
//! （ides-core #78 的文档里记着这个坑：无 subscriber 时首次调用会把 callsite
//! 缓存成"没人关心"，**以后装了 subscriber 也直接跳过**）。

mod common;

use std::sync::Arc;

use async_trait::async_trait;
use common::Recorder;
use legion_core::domain::agent::{AgentIdentity, AgentSpec};
use legion_core::logging::{tracing_bridge, LogConfig, LogWriter};
use legion_core::AgentHost;
use legion_ides::IdesAgentHost;
use tempfile::TempDir;

/// 调一次就失败的 LLM —— 让 turn 必然走到 `drive()` 的错误收口点。
struct AlwaysFailLlm;

#[async_trait]
impl ides_core::LlmClient for AlwaysFailLlm {
    async fn complete(
        &self,
        _m: &[ides_core::Message],
        _t: &[ides_core::ToolSpec],
    ) -> anyhow::Result<ides_core::AssistantReply> {
        anyhow::bail!("上游必然失败（本测试注入）")
    }
}

fn spec_at(root: &std::path::Path, id: &str) -> AgentSpec {
    let home = root.join(id);
    std::fs::create_dir_all(&home).unwrap();
    AgentSpec::new(
        AgentIdentity {
            id: id.into(),
            home: home.clone(),
            workspace: home.join("workspace"),
        },
        home.join("config.toml"),
        vec![],
        vec![],
        None,
    )
}

/// 读目录下所有 `legion-*.jsonl` 的行。
fn read_log_lines(dir: &std::path::Path) -> Vec<String> {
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

/// ⭐⭐ turn 失败时，上游的 `error!` 必须出现在 legion 的日志文件里。
#[test]
fn turn_failure_from_ides_core_lands_in_legion_log_file() {
    let tmp = TempDir::new().unwrap();
    let log_dir = tmp.path().join("logs");
    std::fs::create_dir_all(&log_dir).unwrap();

    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(AlwaysFailLlm) as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");

    let sink = Recorder::new();
    let handle = host
        .create(&spec_at(tmp.path(), "failing"), sink.clone())
        .expect("create agent");

    // ⭐⭐ 装**全局** subscriber —— 必须跟生产同一条路。
    //
    // ⚠️ 不能用 `with_default`（线程局部）：`IdesAgentHost` 自己建了
    //    `new_multi_thread` runtime（`host.rs`），agent 跑在 worker 线程上，
    //    看不见当前线程的 subscriber。`usage_trace_e2e` 的文档里记着这个坑
    //    （线程局部装法 ⇒ 日志 0 行，而断言"过了"只是因为它没断言行数）。
    let writer = Arc::new(LogWriter::new(LogConfig::new(&log_dir)));
    assert!(
        tracing_bridge::install(writer, "upstream-failure"),
        "全局 subscriber 没装上 —— 本进程里已经有人装过了（本 test target 里**只有这一条**，装着失败说明被抢先了）"
    );

    host.submit(&handle, "你好").expect("submit");
    assert!(sink.wait(30), "这一轮该跑完（失败也是一轮）");

    let lines = read_log_lines(&log_dir);

    // 上游错误 = src 是 upstream、级别是 error
    let upstream_errors: Vec<&String> = lines
        .iter()
        .filter(|l| l.contains("\"src\":\"upstream\"") && l.contains("\"level\":\"error\""))
        .collect();

    println!(
        "=== 日志 {} 行，其中上游 error {} 行 ===",
        lines.len(),
        upstream_errors.len()
    );
    for l in &upstream_errors {
        println!("{l}");
    }

    // ① 通道通着 —— 有就是有，没有就是断了
    assert!(
        !upstream_errors.is_empty(),
        "⚠️ turn 失败，但日志里一条上游 error 都没有。\n\
         意思：ides-core 的 `error!` 打了但 legion 没接住，或者根本没打。\n\
         两种都让「用户报错后查日志」这件事失效。\n\
         全部日志：{lines:#?}"
    );

    // ② 是 `drive()` 收口点那条（带 turn_id），不是别处蹭进来的
    assert!(
        upstream_errors.iter().any(|l| l.contains("\"turn_id\"")),
        "上游 error 有，但**没有一条带 turn_id** —— 多轮对话里就分不清是哪一轮失败的。\n\
         实际：{upstream_errors:#?}"
    );
}
