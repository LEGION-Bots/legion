//! 缓存命中观测的**端到端**测试：真 host → 真 agent → 真事件 → 真 JSONL。
//!
//! # 这个测试守什么
//!
//! `src/usage_trace.rs` 的单元测试只证明「`hit_ratio` 算得对」。
//!
//! ⚠️ **算得对 ≠ 日志里真有那行。** 这正是这个项目反复踩的形态：
//! 日志一路 ✓ 但下游从没被调用 —— 而 `tracing` 宏在**没有 subscriber 时是 no-op**，
//! 连「我丢了一条」都不会说。
//!
//! ⇒ 这条测试装一个**真 subscriber**（`LegionLayer`，生产用的那个），
//! 经过**真 host 装配**跑一轮，然后**从写出来的 JSONL 文件里捞**。
//!
//! ## ⚠️⚠️ 为什么必须走 `IdesAgentHost`，不能用 `agent_for_test`
//!
//! 第一版我用 `agent_for_test` 直接 `agent.run()`，**日志里一行 usage 都没有**。
//!
//! 原因：记账写在 [`Emitter::emit`]（`host.rs`）里，而 `Emitter` **只在
//! `IdesAgentHost::create` 里创建**。`agent_for_test` 装的是 `NullSink`
//! ⇒ `emit` 压根不跑 ⇒ `log_iter_usage` 从没被调用。
//!
//! 这不是测试写法问题，是一条**真实的结构事实**：
//!
//! > **记账生效依赖「走 host 装配」。** 直接 `assemble_agent` 跑（不经 host）
//! > 就没有记账 —— 因为 usage 只在 `IterDone` 事件里，而没有 sink 就收不到。
//!
//! 生产路径（`host.submit` → `runtime.submit`）只有这一条，所以生产不漏。
//! 但测试**必须走同一条路**，否则验的是空气。
//!
//! 判据表：
//!
//! | 断言 | 守什么 |
//! |---|---|
//! | 文件里**有** `legion::usage` 行 | 记账真的被调到，不是死代码 |
//! | **两条**（iter 1 / iter 2 各一） | 归属没串、没被聚合 |
//! | iter1 = 95%、iter2 = 0% | **塌陷能单独看见**（这是整个模块的意义） |
//!
//! ## ⚠️ 为什么用 `current_thread` runtime
//!
//! `tracing::subscriber::with_default` 是**线程局部**的。
//! 多线程 runtime 会把 future 挪到别的 worker 上跑 ⇒ 那些线程看不见这个 subscriber，
//! 日志**静默丢失**，而测试还会「通过」。

mod common;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use common::Recorder;
use legion_core::domain::agent::{AgentIdentity, AgentSpec};
use legion_core::logging::{tracing_bridge, LogConfig, LogWriter};
use legion_core::AgentHost;
use legion_ides::usage_trace::TARGET;
use legion_ides::IdesAgentHost;
use tempfile::TempDir;

/// 按剧本返回答复、**每次带不同 usage** 的假 LLM。
///
/// ⚠️ 不能用 `ides_core::FakeLlm` —— 它只会 `text()`，带不了 usage。
struct ScriptedLlm {
    script: Mutex<Vec<ides_core::AssistantReply>>,
}

#[async_trait]
impl ides_core::LlmClient for ScriptedLlm {
    async fn complete(
        &self,
        _m: &[ides_core::Message],
        _t: &[ides_core::ToolSpec],
    ) -> anyhow::Result<ides_core::AssistantReply> {
        let mut s = self.script.lock().unwrap();
        if s.is_empty() {
            anyhow::bail!("剧本用完了 —— 跑了比预期更多的 iter");
        }
        Ok(s.remove(0))
    }
}

fn usage(prompt: u32, cached: Option<u32>) -> ides_core::Usage {
    ides_core::Usage {
        prompt_tokens: prompt,
        completion_tokens: 10,
        total_tokens: prompt + 10,
        cached_tokens: cached,
    }
}

/// 调一次工具 —— 逼出下一个 iter。
fn reply_calling_tool(u: ides_core::Usage) -> ides_core::AssistantReply {
    let mut r = ides_core::AssistantReply::calls(
        "",
        vec![ides_core::ToolCall {
            id: "c1".into(),
            name: "list_processes".into(),
            arguments: "{}".into(),
        }],
    );
    r.usage = Some(u);
    r
}

fn reply_with(text: &str, u: ides_core::Usage) -> ides_core::AssistantReply {
    let mut r = ides_core::AssistantReply::text(text);
    r.usage = Some(u);
    r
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

/// ⭐⭐ **核心端到端**：两个 iter 的命中率各自可见，聚合不了。
///
/// - iter1：`cached 9500 / 10000` ⇒ **95%**（tail 挪走起效了）
/// - iter2：`cached 0    / 12000` ⇒ **0%**（塌了）
///
/// ⚠️ 两个数**故意不同** —— 相同的话测不出归属，日志写两份一样的也算「通过」。
#[test]
fn per_iter_usage_really_lands_in_the_log_file() {
    let tmp = TempDir::new().unwrap();
    let log_dir = tmp.path().join("logs");
    std::fs::create_dir_all(&log_dir).unwrap();

    // 真 host（**不是** `agent_for_test` —— 记账挂在 host 的 Emitter 上）
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ScriptedLlm {
            script: Mutex::new(vec![
                // iter1：调工具 ⇒ 逼出 iter2
                reply_calling_tool(usage(10000, Some(9500))),
                // iter2：收尾
                reply_with("好了", usage(12000, Some(0))),
            ]),
        }) as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");

    let sink = Recorder::new();
    let handle = host
        .create(&spec_at(tmp.path(), "trace"), sink.clone())
        .expect("create agent");

    // ⭐⭐ 装**全局** subscriber —— 必须跟生产同一条路
    //
    // ⚠️⚠️ 这里踩过坑：第一版用 `tracing::subscriber::with_default`（线程局部），
    //     日志 **0 行**。因为 `IdesAgentHost` 自己建了一个 `new_multi_thread`
    //     runtime（`host.rs:723`，2 个 worker），agent 跑在那些 worker 线程上，
    //     根本看不见当前线程的 subscriber。
    //
    //     生产用的是 `tracing_bridge::install`（= `set_global_default`），
    //     **全局的，所有线程都能看到**。测试要验真行为，就得走同一条。
    let writer = Arc::new(LogWriter::new(LogConfig::new(&log_dir)));
    assert!(
        tracing_bridge::install(writer, "usage-e2e"),
        "全局 subscriber 没装上 —— 本进程里已经有人装过了（这个 test target 只该有一个测试）"
    );

    host.submit(&handle, "你好").expect("submit");
    // ⚠️ host 是异步跑的（submit 立刻返回），等它出终态
    assert!(sink.wait(30), "这一轮该跑完");

    let lines = read_log_lines(&log_dir);
    let usage_lines: Vec<&String> = lines.iter().filter(|l| l.contains(TARGET)).collect();

    println!(
        "=== 日志 {} 行，其中 usage {} 行 ===",
        lines.len(),
        usage_lines.len()
    );
    for l in &usage_lines {
        println!("{l}");
    }

    // ① 真写进去了（不是 no-op）
    assert!(
        !usage_lines.is_empty(),
        "一条 usage 都没落盘 —— 记账是死代码，或 subscriber 没接上。\n全部日志：{lines:#?}"
    );

    // ② 两个 iter 各一条（不是聚合成一条）
    assert_eq!(
        usage_lines.len(),
        2,
        "该有两条（两个 iter 各一条）—— 只有一条说明被聚合了：\n{usage_lines:#?}"
    );

    // ③ 归属对：iter 1 和 iter 2 都在
    assert!(
        usage_lines.iter().any(|l| l.contains("\"iter\":1")),
        "缺 iter 1：\n{usage_lines:#?}"
    );
    assert!(
        usage_lines.iter().any(|l| l.contains("\"iter\":2")),
        "缺 iter 2：\n{usage_lines:#?}"
    );

    // ④ ⭐⭐ **塌陷能单独看见** —— 这是这个模块存在的全部理由。
    //
    // 聚合会把 95% / 0% 磨成 43%，那样「iter2 全废」这个信号就消失了。
    let iter1 = usage_lines
        .iter()
        .find(|l| l.contains("\"iter\":1"))
        .expect("上面刚断言过");
    let iter2 = usage_lines
        .iter()
        .find(|l| l.contains("\"iter\":2"))
        .expect("上面刚断言过");

    assert!(
        iter1.contains("\"cached_tokens\":9500"),
        "iter1 该是 9500：\n{iter1}"
    );
    assert!(
        iter2.contains("\"cached_tokens\":0"),
        "iter2 该是 0（塌了）—— 这就是要抓的信号：\n{iter2}"
    );
}
