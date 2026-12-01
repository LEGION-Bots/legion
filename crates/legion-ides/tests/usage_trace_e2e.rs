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
//! ## ⚠️ 装 subscriber 走过的三个坑（都真红过，记下来免得重走）
//!
//! | # | 写法 | 结果 | 根因 |
//! |---|---|---|---|
//! | 1 | `agent_for_test` 直接 `agent.run()` | usage **0 行** | `Emitter` 只在 `AgentHost` 里创建，`NullSink` 收不到 `IterDone` |
//! | 2 | 真 host + `with_default`（线程局部） | 还是 **0 行** | host 自己建了 `new_multi_thread` runtime，agent 跑在 worker 线程上，看不见当前线程的 subscriber |
//! | 3 | `tracing_bridge::install`（= `set_global_default`） | ✅ **2 条** | 跟**生产同一条路**，全局的 |
//!
//! ⇒ 判据：**测试必须跟生产走同一组装法**。自己发明一种「看起来等价」的装法，
//!   验到的就不是生产行为——而那两次「绿」都是假的（只看断言不看文件就会交了）。
//!
//! ## ⚠️ 两条测试各自装 subscriber 的方式
//!
//! - `per_iter_usage_really_lands_in_the_log_file` —— **全局**安装。
//!   它跑真 host，host 的多线程 runtime 看不见线程局部 subscriber（就是上面坑 2）。
//! - `info_is_silent_at_release_default_level` —— **`with_default`（线程局部）就够**。
//!   它**同步发一个事件**、不起 runtime，不存在被挪到别的线程的问题。
//!
//! 两者可共存：`set_global_default` 一个进程只有一个，而 `with_default` 优先级更高。

mod common;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use common::Recorder;
use legion_core::domain::agent::{AgentIdentity, AgentSpec};
use legion_core::logging::{tracing_bridge, LogConfig, LogLevel, LogWriter};
use legion_core::AgentHost;
use legion_ides::usage_trace::TARGET;
use legion_ides::IdesAgentHost;
use tempfile::TempDir;
use tracing_subscriber::layer::SubscriberExt;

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
/// 读目录里所有 `legion-*.jsonl` 的行。
///
/// ## 为什么这里**不许静默返回空**（2026-12-01）
///
/// Windows CI 上 [`different_agents_are_distinguishable_in_one_log_file`]
/// 挂了一次 `left: 0, right: 2`，本机 30 次跑不出来。
/// 当时这函数写的是 `let Ok(entries) = read_dir(..) else { return out }` ——
/// **目录不存在、读不了、文件名不匹配，三种成因全都返回空 `Vec`**，
/// 断言只能报「0 条」，分不清是「没写进去」还是「没读到」。
///
/// 判据一旦分不清成因，就会有人按错的那半去改。所以：
/// - 目录打不开 ⇒ **panic 带原因**，不再当成「没有日志」
/// - 文件读不了 ⇒ **panic 带路径**，不再当成「这个文件是空的」
/// - 「文件名都不匹配」不 panic（那是合法状态，由 [`describe_dir`] 在断言里交代）
fn read_log_lines(dir: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => panic!(
            "读不了日志目录 {dir:?}：{e}（目录存在={}）—— 这不是「没日志」，是读不到",
            dir.exists()
        ),
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => panic!("迭代日志目录 {dir:?} 出错：{e}"),
        };
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("legion-") || !name.ends_with(".jsonl") {
            continue;
        }
        let path = entry.path();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => panic!("读不了日志文件 {path:?}：{e}"),
        };
        out.extend(text.lines().map(str::to_string));
    }
    out
}

/// 断言失败时把目录里**实际有什么**打出来 —— 名字 + 字节数 + 匹配数。
///
/// 只列文件名和大小，不打印内容（`{lines:#?}` 那边已经在打行了）。
/// 它要回答的唯一问题是：**文件建没建、有没有内容**。
fn describe_dir(dir: &std::path::Path) -> String {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => return format!("{dir:?} 读不了：{e}（目录存在={}）", dir.exists()),
    };
    let mut names: Vec<String> = Vec::new();
    let mut matched = 0usize;
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if !is_dir && name.starts_with("legion-") && name.ends_with(".jsonl") {
            matched += 1;
        }
        names.push(if is_dir {
            format!("{name}/ (目录)")
        } else {
            format!("{name} ({size} B)")
        });
    }
    names.sort();
    if names.is_empty() {
        format!("{dir:?} 是**空目录** —— 一条日志文件都没建")
    } else {
        format!(
            "{dir:?} 里 {} 项，其中匹配 legion-*.jsonl 的 {matched} 个：{names:#?}",
            names.len()
        )
    }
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
        "全局 subscriber 没装上 —— 本进程里已经有人装过了（这个 test target 里**只有这一条**装全局，装着失败说明被别的测试抢先了）"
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

    // ⑤ ⭐⭐ **逻辑名真的落进去了，而且就是 spec 给的那个**。
    //
    // 没有它，一份日志里几个 agent 的 usage 完全分不清是谁的：
    // 同一个 `turn=1, iter=1` 会出好几次，只能靠 turn 号回退去猜流的边界。
    // （实测出过：两份「起步命中」42% 和 11.63% 都是真的，但是两条流。）
    //
    // ⚠️ 判据必须落在**文件**上而不是函数返回值上 —— `tracing` 没 subscriber 时是 no-op。
    assert!(
        usage_lines
            .iter()
            .all(|l| l.contains("\"agent\":\"trace\"")),
        "agent 字段不是 spec 的 id（`trace`）—— 归属丢或传错了：\n{usage_lines:#?}"
    );
}

// ─────────────────── ② 「不凭空刷用户硬盘」的运行期保证 ───────────────────

/// 在给定级别下经**真 `LegionLayer`** 发一条 usage 事件，返回落盘的行。
///
/// ⚠️ 这里用 `with_default`（线程局部）**是对的**：本函数**同步发事件**、不起 runtime
/// ⇒ 不存在「future 被挪到别的 worker 线程」的问题。
/// （隔壁 `per_iter_usage_really_lands_in_the_log_file` 必须用全局安装，
///   因为它跑真 host，而 `IdesAgentHost` 有自己的多线程 runtime。）
fn emit_usage_at_level(dir: &std::path::Path, level: LogLevel) -> Vec<String> {
    let mut cfg = LogConfig::new(dir);
    cfg.level = level;
    let writer = Arc::new(LogWriter::new(cfg));

    let subscriber =
        tracing_subscriber::registry().with(tracing_bridge::LegionLayer::new(writer, "level-gate"));

    tracing::subscriber::with_default(subscriber, || {
        legion_ides::usage_trace::log_iter_usage(
            "level-gate",
            1,
            1,
            Some(&usage(10000, Some(9500))),
        );
    });

    read_log_lines(dir)
}

/// ⭐⭐ **同一份日志里，不同 agent 必须分得清**。
///
/// ## 为什么单独一条
///
/// 上面那条 e2e 只验了「agent 字段等于 spec 的 id」——
/// 只能证明**字段存在且值对**，证明不了「**区分能力**」。
/// 一个把 agent 写死成常量的实现也能过那条。
///
/// 但真正要的能力是这个：**两条流、同一个 `turn=1, iter=1`、能分开**。
/// 实测出过这个坑：一份 Windows 日志里「起步命中 42%」和「11.63%」都是真的，
/// 它们是两条 agent 的流，差 6 倍，没这个字段就只能靠 turn 号回退去猜。
///
/// ## 为什么可以用 `with_default`
///
/// 本函数**同步发事件、不起 runtime** ⇒ 不存在 future 被挪到别的 worker 线程的问题。
/// （邻居 e2e 必须用全局安装，因为真 host 有自己的多线程 runtime。）
#[test]
fn different_agents_are_distinguishable_in_one_log_file() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = LogConfig::new(tmp.path());
    cfg.level = LogLevel::Info;
    let writer = Arc::new(LogWriter::new(cfg));
    let subscriber =
        tracing_subscriber::registry().with(tracing_bridge::LegionLayer::new(writer, "two-agents"));

    tracing::subscriber::with_default(subscriber, || {
        // ⚠️ turn / iter 故意一模一样 —— 跟真事故同形。
        //    能把它们分开的**只有** agent 字段。
        legion_ides::usage_trace::log_iter_usage("adai", 1, 1, Some(&usage(10000, Some(9500))));
        legion_ides::usage_trace::log_iter_usage("rush", 1, 1, Some(&usage(36826, Some(15488))));
    });

    let lines = read_log_lines(tmp.path());
    let usage_lines: Vec<&String> = lines.iter().filter(|l| l.contains(TARGET)).collect();

    assert_eq!(
        usage_lines.len(),
        2,
        "该两条（两个 agent 各一条）。\n读回总行数 = {}\n{}\n全部行：{lines:#?}",
        lines.len(),
        describe_dir(tmp.path())
    );

    let adai = usage_lines
        .iter()
        .find(|l| l.contains("\"agent\":\"adai\""))
        .unwrap_or_else(|| panic!("找不到 adai 那条：\n{usage_lines:#?}"));
    let rush = usage_lines
        .iter()
        .find(|l| l.contains("\"agent\":\"rush\""))
        .unwrap_or_else(|| panic!("找不到 rush 那条：\n{usage_lines:#?}"));

    // ⚠️ 不仅 agent 不同，**它们各自的 payload 也得各自对** ——
    //    「两行都写着不同名字但数一样」是另一种错（归属穿了，数没穿）。
    assert!(
        adai.contains("\"cached_tokens\":9500"),
        "adai 那条的缓存数错了：\n{adai}"
    );
    assert!(
        rush.contains("\"cached_tokens\":15488"),
        "rush 那条的缓存数错了：\n{rush}"
    );
}

/// ⭐⭐ **守「不凭空刷用户的硬盘」这条保证**。
///
/// ## 为什么需要这条测试
///
/// 我第一版用 `#[cfg(debug_assertions)]` 把这个模块从 release 产物里**删掉**，
/// 靠「代码不存在」保证不刷盘。现在改成「编进去 + 级别挡住」——
/// **那道编译期门没了，必须有运行期的东西接住它**，就是这条。
///
/// 👉 撤掉一道保证的同时补上一道，否则等于净损失。
///
/// ## 正反两面都要测（少一半就是假绿）
///
/// 只测「Warn 不写」是**假验证**：一个压根不工作的 writer 也能让它通过。
/// 配上「Info 必须写」才证明：链路通、事件真的发了、只是被级别挡住。
///
/// 这两半合起来才叫「**默认不刷盘，但能开**」。
#[test]
fn info_is_silent_at_release_default_level() {
    let tmp = TempDir::new().unwrap();

    // ① release 默认是 `Warn`（`LogLevel::default_for_build`）⇒ info 必须被挡住
    let warn_dir = tmp.path().join("warn");
    std::fs::create_dir_all(&warn_dir).unwrap();
    let at_warn = emit_usage_at_level(&warn_dir, LogLevel::Warn);
    assert!(
        at_warn.iter().all(|l| !l.contains(TARGET)),
        "release 默认 Warn 级别下 info 居然落盘了 —— 「不凭空刷用户硬盘」这条保证破了：\n{at_warn:#?}"
    );

    // ② 反面对照：`LEGION_LOG=info` 下**必须**落盘
    let info_dir = tmp.path().join("info");
    std::fs::create_dir_all(&info_dir).unwrap();
    let at_info = emit_usage_at_level(&info_dir, LogLevel::Info);
    assert!(
        at_info.iter().any(|l| l.contains(TARGET)),
        "LEGION_LOG=info 下 usage 还是没落盘 —— 那条路是死的，① 的「通过」不算数：\n{at_info:#?}"
    );
}
