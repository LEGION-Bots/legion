//! `AgentHost` 契约的真实现测试 —— 验 legion 契约 ← → ides-core 这段翻译对不对。
//!
//! # 分两层，别混
//!
//! | 层 | 用什么 | 花不花钱 | 守什么 |
//! |---|---|---|---|
//! | 契约形状 | `FakeLlm` | ✗ | handle 管理 / 错误语义 / 事件翻译 |
//! | 端到端 | 真 DeepSeek | ✓ | 「真的能对话、真的进记忆」 |
//!
//! ⇒ **先桩后真**：形状错了在桩这层就红，别等联网跑完才发现。
//!
//! ⚠️ 判据：**能靠替身验的，别押在外部服务上。**
//! host 里有大量逻辑（handle 查找、事件翻译、终态映射）跟 LLM 一点关系没有。

mod common;

use std::sync::Arc;

use common::Recorder;
use legion_core::domain::agent::{AgentEvent as LegionEvent, AgentIdentity, AgentSpec, HostError};
use legion_core::{AgentHost, CredentialSource, WorkbenchMount};

use legion_ides::IdesAgentHost;

/// 造一个最小 spec（home 指向临时目录，隔离）。
fn spec_in(dir: &std::path::Path, id: &str) -> AgentSpec {
    AgentSpec::new(
        AgentIdentity {
            id: id.into(),
            home: dir.to_path_buf(),
            workspace: dir.join("workspace"),
        },
        // ⚠️ 目前 ides-core 不吃 config（见 host.rs 的「契约差异」），
        //    但契约要求给，所以给个占位路径。
        dir.join("config.toml"),
        Vec::<WorkbenchMount>::new(),
        Vec::new(),
        None,
    )
}

// ============ 桩层：不花钱 ============

#[test]
fn unknown_handle_is_no_such_agent() {
    // ⚠️ 这条连 create 都不做 —— 验的是「没这个 agent 时报 NoSuchAgent 而不是 panic」。
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![])))
    })
    .expect("建 host");

    let err = host
        .submit(&"nobody".to_string(), "喂")
        .expect_err("不存在的 agent 应当报错");

    match err {
        HostError::NoSuchAgent(id) => assert_eq!(id, "nobody"),
        other => panic!("应当是 NoSuchAgent，实际: {other:?}"),
    }
}

#[test]
fn create_then_run_translates_text_reply() {
    let dir = tempfile::tempdir().unwrap();
    let spec = spec_in(dir.path(), "alice");

    // 剧本：一句话说完（没有工具调用 ⇒ 循环结束）
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![
            ides_core::AssistantReply::text("你好，我是 alice。"),
        ])))
    })
    .expect("建 host");

    // ⚠️ sink 在 create 时装（跟 agent 同生命周期）
    let sink = Recorder::new();
    let handle = host.create(&spec, sink.clone()).expect("create 应当成功");
    assert_eq!(handle, "alice", "handle 应当就是 agent id");

    host.submit(&handle, "你是谁？").expect("submit 应当成功");
    assert!(sink.wait(30), "应当在 30s 内收到终态");

    // ① 文本经 Delta 流出来（不再有返回值）
    assert_eq!(sink.text(), "你好，我是 alice。");
    // ② 有且只有一个 message_id（一条消息 = 一个 id）
    let ids = sink.turn_ids();
    assert_eq!(ids.len(), 1, "一轮只该有一个 message_id，实际: {ids:?}");
    assert!(
        ids[0].starts_with("alice#"),
        "message_id 应当带 agent 前缀，实际: {}",
        ids[0]
    );

    // ③ 记忆库真的建起来了（一个 profile 一个库）
    assert!(
        dir.path().join("memory.redb").exists(),
        "create 应当在 home 下建出记忆库"
    );
}

#[test]
fn tool_events_are_translated() {
    let dir = tempfile::tempdir().unwrap();
    let spec = spec_in(dir.path(), "bob");

    // 剧本：先要调工具，再给结论。
    // ⚠️ FakeLlm 只会「返回 tool_calls」，真正执行工具的是 agent 的 ToolSet。
    //    这里没注册任何工具 ⇒ 工具会失败，但 ToolStart/ToolComplete 事件仍会冒出来
    //    （这正是要验的：**翻译层认不认得这两种事件**）。
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![
            ides_core::AssistantReply::calls(
                "",
                vec![ides_core::ToolCall {
                    id: "c1".into(),
                    name: "no_such_tool".into(),
                    arguments: "{\"x\":1}".into(),
                }],
            ),
            ides_core::AssistantReply::text("工具不给力，但我答完了。"),
        ])))
    })
    .expect("建 host");

    let sink = Recorder::new();
    let handle = host.create(&spec, sink.clone()).expect("create");
    host.submit(&handle, "调个工具").expect("submit");
    assert!(sink.wait(30), "应当收到终态");

    assert_eq!(sink.text(), "工具不给力，但我答完了。");

    // ⭐ 核心断言：ides 的 ToolStart/ToolComplete 被翻成了 legion 的 ToolCall/ToolResult
    let events = sink.events();
    let has_call = events
        .iter()
        .any(|e| matches!(e, LegionEvent::ToolCall { name, .. } if name == "no_such_tool"));
    let has_result = events
        .iter()
        .any(|e| matches!(e, LegionEvent::ToolResult { name, .. } if name == "no_such_tool"));

    assert!(has_call, "应当翻译出 ToolCall 事件，实际事件: {events:?}");
    assert!(
        has_result,
        "应当翻译出 ToolResult 事件，实际事件: {events:?}"
    );
}

// ============ 真层：要 key ============

/// 真 DeepSeek 端到端 —— 没 key 就跳过（不 fail）。
#[test]
fn real_llm_end_to_end_via_host() {
    // ⚠️ **必须先用 FakeAccount 问一次**，别直接读 env。
    //
    //   `FakeAccount::new()` 才会去加载 `.env`（往进程环境注入）。
    //   如果先 `std::env::var(...)` 判断、后构造 FakeAccount，
    //   判断那一刻 `.env` 还没加载 ⇒ **永远跳过**，dotenv 等于白做。
    //   （2026-10-24 实测踩到：加了 dotenv 之后测试还是跳的。）
    //
    //   ⭐ 而且「能问到凭据吗」比「环境变量在不在」语义更准 ——
    //      它同时覆盖了「没配」和「配了但 base_url 空」两种情况。
    let account = legion_ides::FakeAccount::new();
    if let Err(e) = account.llm_credentials() {
        eprintln!("⏭  跳过：{e}（这条要真 LLM）");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let spec = spec_in(dir.path(), "real");

    let host = IdesAgentHost::new(Arc::new(account)).expect("建 host");
    let sink = Recorder::new();
    let handle = host.create(&spec, sink.clone()).expect("create");

    host.submit(&handle, "用一句话介绍你自己。")
        .expect("submit");
    assert!(sink.wait(60), "应当在 60s 内收到终态");

    let text = sink.text();
    let chunks = sink.count_delta();
    eprintln!(
        "📊 Delta 分片 {} 段，最终文本 {} 字",
        chunks,
        text.chars().count()
    );

    assert!(!text.trim().is_empty(), "应当有回复文本");
    // ⭐ 流式断言：真 LLM 应当是多段增量，不是一次给完
    assert!(
        chunks > 1,
        "流式应当分多段到达，实际只有 {} 段 —— 可能桥接把增量合并了",
        chunks
    );

    // ══════════════════════════════════════════════════════════════
    // ⭐⭐ 2026-10-26 新增：**iter 层真的转发出来了**（时间线的数据来源）
    // ══════════════════════════════════════════════════════════════
    //
    // 这一段守的是 Emitter 里那两个 `Atomic`（`current_turn` / `current_iter`）：
    // 它们靠「`IterStart` 先到」+「`exec_tools` await 完才返回」才成立。
    // ⚠️ 标错了**不会报错**，只会让前端的圆点归错轮 —— 所以必须实测断言。
    let events = sink.events();
    eprintln!("📊 事件序列：{events:?}");

    let iters = sink.iters();
    assert!(
        !iters.is_empty(),
        "应当至少有一个 IterStart（iter 层没转发？），实际事件: {events:?}"
    );
    assert_eq!(iters[0], 1, "iter 编号应当从 1 开始（1-based）");
    // 这一轮没工具，模型一次就答完 ⇒ 恰好 1 个 iter
    assert_eq!(
        iters,
        vec![1],
        "「用一句话介绍自己」应当只跑 1 个 iter，实际 {iters:?}"
    );

    // ⭐ 所有 delta 都必须被标上 iter=1。标成 0 说明 `current_iter` 没被更新
    //   （那正是「`IterStart` 没先到」或「Atomic 读错了」的症状）
    let d_iters = sink.delta_iters();
    assert!(!d_iters.is_empty(), "应当有 delta");
    assert!(
        d_iters.iter().all(|i| *i == 1),
        "所有 delta 的 iter 都该是 1，实际 {:?} —— \n         ⚠️ 出现 0 说明 Emitter 的 `current_iter` 没被 `IterStart` 更新过",
        d_iters
    );

    // ⭐ 一轮只有一个 turn_id（前端靠它归组）
    let tids = sink.turn_ids();
    assert_eq!(
        tids.len(),
        1,
        "一轮的所有事件应当共享同一个 turn_id，实际 {:?}",
        tids
    );
    assert!(
        tids[0].starts_with("real#"),
        "turn_id 应当拼了 agent 前缀，实际 {}",
        tids[0]
    );

    // ⭐ 顺序：IterDone 必须在 Done 之前（前端靠这个顺序收尾）
    use legion_core::domain::agent::AgentEvent as LE;
    let pos_iter_done = events
        .iter()
        .position(|e| matches!(e, LE::IterDone { .. }))
        .expect("必须有 IterDone");
    let pos_done = events
        .iter()
        .position(|e| matches!(e, LE::Done { .. }))
        .expect("必须有 Done");
    assert!(
        pos_iter_done < pos_done,
        "IterDone 必须在 Done 之前（前端按序收尾），实际位置 {pos_iter_done} vs {pos_done}"
    );

    // ⭐ 适配器不掐表 —— 耗时由前端算（一个值一个来源）
    match &events[pos_done] {
        LE::Done { elapsed_ms, .. } => assert_eq!(
            *elapsed_ms, None,
            "Done.elapsedMs 应当缺席（前端掐表，core 不掐）"
        ),
        _ => unreachable!(),
    }
}

// ============ 真层：工具 / 多 iter（2026-10-26 新增） ============

/// ⭐⭐ **工具真的被调用了吗？多 iter 真的发生了吗？**
///
/// 这条测试守的是**时间线（legion#79）的数据前提**：
/// 前端的竖线 + 圆点靠 `IterStart` / `IterDone` 画，工具的块靠 `ToolCall` /
/// `ToolResult` 画。而在此之前 `with_tools` 全仓 0 命中 ⇒ 这些事件**从不发出** ⇒
/// 那条时间线只在假 fixtures 上验过。
///
/// ⚠️ 断言的核心是 **iter ≥ 2**：
/// 一轮里如果模型调了工具，必然是
/// `iter1（决定调工具）→ 工具跑 → iter2（看结果给答案）`。
/// 只有一个 iter 说明工具**没被调用**，或者 iter 层没转发。
#[test]
fn real_llm_calls_tool_and_produces_multiple_iters() {
    use legion_core::domain::agent::AgentEvent as LE;

    let account = legion_ides::FakeAccount::new();
    if let Err(e) = account.llm_credentials() {
        eprintln!("⏭  跳过：{e}（这条要真 LLM）");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let spec = spec_in(dir.path(), "realtool");

    let host = IdesAgentHost::new(Arc::new(account)).expect("建 host");
    let sink = Recorder::new();
    let handle = host.create(&spec, sink.clone()).expect("create");

    // 明确指着工具问 —— 模型不调就没法回答
    host.submit(
        &handle,
        "用 legion_theme 工具查一下当前主题是什么，只回答主题名，不要做别的。",
    )
    .expect("submit");
    assert!(sink.wait(120), "应当在 120s 内收到终态");

    let events = sink.events();
    eprintln!("📊 事件序列：{events:#?}");

    // ── ① 工具真的被调了 ──
    let calls: Vec<&LE> = events
        .iter()
        .filter(|e| matches!(e, LE::ToolCall { .. }))
        .collect();
    assert!(
        !calls.is_empty(),
        "模型应当调用 legion_theme，实际没看到 ToolCall。\n\
         ⚠️ 两种可能：(a) 装配没装工具；(b) prompt 里没带工具说明。\n\
         事件：{events:#?}"
    );

    let results: Vec<&LE> = events
        .iter()
        .filter(|e| matches!(e, LE::ToolResult { .. }))
        .collect();
    assert_eq!(
        calls.len(),
        results.len(),
        "ToolCall 和 ToolResult 必须成对（一个没回 = UI 上那个块永远转圈）"
    );

    // 工具名和成功标志
    match results[0] {
        LE::ToolResult { name, ok, .. } => {
            assert_eq!(name, "legion_theme");
            assert!(*ok, "查主题不该失败");
        }
        _ => unreachable!(),
    }

    // ── ② ⭐⭐ 多个 iter ──
    let iters = sink.iters();
    assert!(
        iters.len() >= 2,
        "调了工具就该有 ≥2 个 iter（iter1 决定调工具 → 工具跑 → iter2 看结果回答），\n\
         实际只有 {:?} —— 说明 iter 层没转发，或者模型没真调工具",
        iters
    );
    assert_eq!(iters[0], 1, "iter 编号从 1 开始");
    assert!(
        iters.windows(2).all(|w| w[1] == w[0] + 1),
        "iter 编号必须连续递增，实际 {:?}",
        iters
    );

    // ── ③ 工具事件必须落在**它所在那一轮**的 iter 里 ──
    //
    // ⚠️ 这一条原来写的是**范围断言**（`1 <= iter <= iters.len()`），
    //    **它抓不住「标错一轮」** —— shi 2026-10-26 指出，我实测确认了：
    //
    //      注入「ToolCall 的 iter 强制 +1」⇒ 本测试**仍然绿**（1+1=2 在 1..=2 内）
    //
    //    而「标错一轮」恰恰是唯一**不报错**的那种错（只让圆点归错轮、
    //    气泡放错层）—— 也就是这条断言最该抓的东西。
    //
    // ⇒ 正确判据：**把工具事件绑到它之前最后一个 `IterStart`**，
    //   而不是绑到「范围」。范围断言只抓得住 iter=0 和越界两种。
    //
    // | 断言 | iter=1（对） | 1 标成 2 | 2 标成 1 |
    // |---|---|---|---|
    // | `1 <= iter <= len` | ✅ | ✅ **漏** | ✅ **漏** |
    // | `iter == current_iter` | ✅ | ❌ 红 | ❌ 红 |
    //
    // 而且这个写法在任意 iter 数量下都成立，不依赖 `iters.len()`。
    // 同一判据推广到**所有带 iter 的事件**：不只是工具，delta / thinkingDelta
    // 也一样 —— 它们全靠 Emitter 的 `current_iter` 补，标错了同样是静默的。
    let mut current_iter = 0usize;
    for e in &events {
        match e {
            // 上游按序发：`IterStart(i)` → 该轮的 delta / 工具 → `IterDone(i)`
            LE::IterStart { iter, .. } => current_iter = *iter,

            LE::ToolCall { iter, name, .. } | LE::ToolResult { iter, name, .. } => {
                assert_eq!(
                    *iter, current_iter,
                    "⚠️ 工具 `{name}` 的 iter={iter}，但它所在那一轮是 \
                     IterStart={current_iter} —— 打标错了。\n\
                     后果不是报错，是前端圆点归错轮、工具块放错层。"
                );
            }

            LE::Delta { iter, text, .. } | LE::ThinkingDelta { iter, text, .. } => {
                assert_eq!(
                    *iter,
                    current_iter,
                    "⚠️ 增量（{}）的 iter={iter}，但它所在那一轮是 \
                     IterStart={current_iter} —— 打标错了。\n\
                     文字：{text:?}",
                    if matches!(e, LE::Delta { .. }) {
                        "正文"
                    } else {
                        "思维链"
                    }
                );
            }
            _ => {}
        }
    }

    // 工具调用之后必须还有正文（模型看了结果才回答）
    let last_tool_pos = events
        .iter()
        .rposition(|e| matches!(e, LE::ToolResult { .. }))
        .unwrap();
    let has_text_after = events[last_tool_pos..]
        .iter()
        .any(|e| matches!(e, LE::Delta { text, .. } if !text.trim().is_empty()));
    assert!(
        has_text_after,
        "工具跑完之后模型应当给出回答，实际没看到 delta"
    );

    // ── ④ 一轮仍然只有一个 turn_id ──
    assert_eq!(
        sink.turn_ids().len(),
        1,
        "多 iter 仍是一轮，只该有一个 turn_id"
    );
}

// ============ ⭐ 工作台热拔插的「接线」============

/// ⚠️ **没装 `mount_source` 时，`attach_workbench` 必须报错**（2026-11-02）
///
/// # 这条守的是什么
///
/// `mount_source` 是 `Option`。没装时不报错的话，整个热拔插**静默失效**：
///
/// ```text
/// 用户打开工作台 tab
///   → attach_workbench 返回 Ok（看起来成功了）
///   → 注册表记了一笔
///   → 但 turn 开始的刷新 hook 根本没装上
///   → agent 的 schema 里没有那个工具，**而且没有任何错误**
/// ```
///
/// **我第一版就漏了 `with_mount_source`**，慢通道实测才发现
/// （t1 说「我这轮注入的工具 schema 里一共 9 个，没有 stopwatch 里的任何一个」）。
///
/// 判据：**接线断了必须能看见，不能静默。**
/// 静默失效比报错糟糕得多 —— 用户和我都不知道该去查什么。
#[test]
fn 没装_mount_source_时_attach_必须报错() {
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![])))
    })
    .expect("建 host");

    // ⚠️ 这个 host **故意**没调 `.with_mount_source(...)`
    let err = host
        .attach_workbench("t1", "stopwatch")
        .expect_err("没装 mount_source 时必须报错，否则热拔插静默失效");

    assert!(
        err.contains("mount_source"),
        "错误消息要点明是 mount_source 没装（不然照着报错也修不了）：{err}"
    );
}

/// 装了 `mount_source` 之后，`attach` / `detach` 正常
#[test]
fn 装了_mount_source_之后_attach_正常() {
    struct NoopSource;
    impl legion_ides::workbench_refresh::MountSource for NoopSource {
        fn build_tools(&self, _id: &str) -> Result<Vec<Arc<dyn ides_core::tool::Tool>>, String> {
            Ok(Vec::new())
        }
    }

    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![])))
    })
    .expect("建 host")
    .with_mount_source(Arc::new(NoopSource));

    host.attach_workbench("t1", "stopwatch").expect("该成功");
    assert_eq!(host.registered_servers("t1"), vec!["stopwatch"]);

    // ⚠️ 返回值区分「真关掉了」和「本来就没开」
    assert!(host.detach_workbench("t1", "stopwatch"), "本来有 ⇒ true");
    assert!(
        !host.detach_workbench("t1", "stopwatch"),
        "本来没有 ⇒ false"
    );
    assert!(host.registered_servers("t1").is_empty());
}
