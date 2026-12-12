//! **host 层的契约测试** —— 验「走 legion 这条路」时，那些 ides-core 层的结论还成不成立。
//!
//! # 为什么这批测试跟 `ides-core` 自己的测试不重复
//!
//! ides-core 的测试验的是「**core 自己**怎么行为」。
//! 但 legion 用的是 **host → channel → 调用线程** 这条路，
//! 中间多了一段翻译和一个线程边界 —— 有些结论**可能在这一层被破坏**。
//!
//! 举例（都是真会出事的）：
//! - `turn_id` 实例内自增 ⇒ host 用 `{handle}-{turn_id}` 做 message_id，
//!   **两个 agent 的 message_id 会不会撞？**（如果只拿 turn_id 就撞）
//! - 流式增量 ⇒ 经过 channel 之后，还是「边生成边到」吗？还是被攒成一批？
//! - 关停 ⇒ core 层 abort+shutdown 能保住半截，**但 host 层有没有关的手段？**
//!
//! ⇒ 这批测试守的是**翻译这一层**，不是 core。

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use common::Recorder;
use legion_core::domain::agent::{AgentIdentity, AgentSpec};
use legion_core::AgentHost;

use legion_ides::IdesAgentHost;

// ============ 工具 ============

/// 造 spec。
///
/// ⚠️ **每个 agent 必须有独立的 home** —— home 是「房间」，
/// home 里有 `memory.redb`，而 redb 有文件锁：两个 agent 共用一个 home
/// 会在第二个 `create` 时报 `Cannot acquire lock`。
///
/// （这条是 AGENTS.md 的域模型：agent 域 = 房间，私有，靠 profile 隔离。）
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

/// 给 `n` 轮对话准备剧本（FakeLlm 的剧本是**消费式**的，空剧本一调用就报错）。
fn script(n: usize, text: &str) -> Arc<ides_core::FakeLlm> {
    Arc::new(ides_core::FakeLlm::new(
        (0..n)
            .map(|_| ides_core::AssistantReply::text(text))
            .collect(),
    ))
}

/// 分 N 段吐字、每段之间歇一下的 LLM —— 用来验「流式是真的实时，不是攒完一次给」。
///
/// ⚠️ **必须自己实现 `complete_stream`**（不能用 `StreamingLlm` 包装）：
/// 那个装饰器不 override `complete_stream`，走 trait 默认实现转调 `complete()`，
/// 中途会把自己收到的 sink 换掉 —— agent 传进来的 sink 一个增量都收不到，
/// 表现成「流式没反应」而不是崩溃。（2026-10-23 在探针里踩过，症状极难查。）
struct PacedLlm {
    chunks: Vec<&'static str>,
    gap: Duration,
}

#[async_trait]
impl ides_core::LlmClient for PacedLlm {
    async fn complete(
        &self,
        _m: &[ides_core::Message],
        _t: &[ides_core::ToolSpec],
    ) -> anyhow::Result<ides_core::AssistantReply> {
        // ⚠️⚠️ **这条真的会被调用**（2026-10-24 实测，我一开始写 `unreachable!()`，错了）。
        //
        // 谁调的：**gnm 的记忆提炼**，经 `ChatAdapter::chat()` → `complete()`。
        // 也就是说同一个 `LlmClient` 实例被两条路用：
        //
        //   agent 对话  → complete_stream()   （要流式，UI 看着字冒）
        //   gnm 提炼    → complete()          （要一段完整文本，不要流式）
        //
        // ⇒ 这正是 `assembly.rs` 里「同一个 Arc 递进去」那条注释的实证：
        //    **一份实例，两个出口**。如果建两个 client，就变成两条独立连接池。
        //
        // 提炼的内容对这批测试不重要（只验 host 的翻译层），给个固定串即可。
        Ok(ides_core::AssistantReply::text("（记忆提炼用）"))
    }

    async fn complete_stream(
        &self,
        _m: &[ides_core::Message],
        _t: &[ides_core::ToolSpec],
        sink: &dyn ides_core::DeltaSink,
    ) -> anyhow::Result<ides_core::AssistantReply> {
        for c in &self.chunks {
            sink.on_content(c);
            tokio::time::sleep(self.gap).await;
        }
        Ok(ides_core::AssistantReply::text(self.chunks.concat()))
    }
}

// ============ 测试 ============

/// ⭐ 组 key 契约：`message_id` 必须是 `(agent_id, turn_id)` 的组合。
///
/// # 为什么这条重要
///
/// 探针实测过：`turn_id` 是**实例内自增**（每个 agent 各自从 1 起），
/// 不是全局唯一。所以：
/// - ❌ 拿 `turn_id` 当 message_id ⇒ 两个 agent 的第 1 轮会**撞成同一条消息**
/// - ✅ 拼上 agent id ⇒ 不撞
///
/// legion 的前端要靠 message_id 做增量渲染锚点，撞了就是「A 的字画到 B 的框里」。
#[test]
fn message_id_is_unique_across_agents() {
    let dir = tempfile::tempdir().unwrap();
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(script(4, "嗯") as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");

    // 两个 agent，每个都要一份独立剧本（FakeLlm 剧本是消费式的）
    // ⚠️ sink 在 create 时装 —— 每个 agent 一个 Recorder
    let s1 = Recorder::new();
    let s2 = Recorder::new();
    let a = host
        .create(&spec_at(dir.path(), "alice"), s1.clone())
        .expect("create alice");
    let b = host
        .create(&spec_at(dir.path(), "bob"), s2.clone())
        .expect("create bob");

    // ⚠️ 这里关键是「各自第一轮」—— 如果 turn_id 是全局唯一，这条测不出问题；
    //    正因为它是实例内自增，两个 agent 的第一轮 turn_id **都是 1**。
    host.submit(&a, "第一问").expect("alice submit");
    host.submit(&b, "第一问").expect("bob submit");
    assert!(s1.wait(30), "alice 应当收到终态");
    assert!(s2.wait(30), "bob 应当收到终态");

    let id1 = s1.first_turn_id().expect("alice 有 message_id");
    let id2 = s2.first_turn_id().expect("bob 有 message_id");

    assert_ne!(
        id1, id2,
        "两个 agent 的第一轮撞了 message_id（都变成 {id1:?}）—— \
         turn_id 是实例内自增的，必须拼上 agent id 才能当唯一 key"
    );
    // 明确断言前缀，让失败信息自解释
    assert!(id1.starts_with("alice#"), "实际: {id1}");
    assert!(id2.starts_with("bob#"), "实际: {id2}");
}

/// 同一个 agent 连跑两轮，turn_id 应当自增（不是每轮都从 1 开始）。
#[test]
fn turn_id_increments_within_one_agent() {
    let dir = tempfile::tempdir().unwrap();
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(script(4, "嗯") as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");
    // ⚠️ 同一个 sink 收两轮 —— 靠 message_id 区分
    let sink = Recorder::new();
    let h = host
        .create(&spec_at(dir.path(), "carol"), sink.clone())
        .expect("create");

    // ⚠️ 必须**串行**：第一轮等完再投第二轮。
    //    如果两轮挤在一起，ides-core 的土狼时间（0.5s）会把它们合并成一个 turn。
    host.submit(&h, "一").expect("submit 1");
    assert!(sink.wait_for(1, 30), "第一轮应当收到终态");
    host.submit(&h, "二").expect("submit 2");
    assert!(sink.wait_for(2, 30), "第二轮应当收到终态");

    // 两轮的 Start 各一个 ⇒ 用它们取 turn_id
    let starts: Vec<String> = sink
        .events()
        .into_iter()
        .filter_map(|e| match e {
            legion_core::domain::agent::AgentEvent::TurnStart { turn_id } => Some(turn_id),
            _ => None,
        })
        .collect();
    assert_eq!(starts.len(), 2, "应当有两轮的 Start，实际: {starts:?}");
    assert_ne!(starts[0], starts[1], "同一 agent 两轮的 id 不该相同");
    let n1: u64 = starts[0].rsplit('#').next().unwrap().parse().unwrap();
    let n2: u64 = starts[1].rsplit('#').next().unwrap().parse().unwrap();
    assert_eq!(n2, n1 + 1, "turn_id 应当逐轮 +1，实际 {n1} → {n2}");
}

/// ⭐ 流式实时性：增量必须**边生成边到**，不能被 channel 攒成一批。
///
/// # 为什么必须验这条
///
/// 我们在中间插了一条 `mpsc::channel`。channel 是**无界**的，
/// 但如果实现时先在 runtime 里把增量攒起来、最后一起 send，
/// 「看着字往外冒」就退化成「憋 3 秒然后整段蹦出来」——
/// 功能测试全绿，**体验全废**。
///
/// ⇒ 只有**时间戳**能验出这件事。断言事件数量不够（数量对、时刻不对照样是假的）。
#[test]
fn deltas_arrive_in_real_time_not_batched() {
    let dir = tempfile::tempdir().unwrap();
    const GAP_MS: u64 = 150;
    const N_CHUNKS: usize = 4;

    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(PacedLlm {
            chunks: vec!["一", "二", "三", "四"],
            gap: Duration::from_millis(GAP_MS),
        }) as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");

    let sink = Recorder::new();
    let h = host
        .create(&spec_at(dir.path(), "paced"), sink.clone())
        .expect("create");
    let t0 = Instant::now();
    host.submit(&h, "慢慢说").expect("submit");
    assert!(sink.wait(30), "应当收到终态");
    let total = t0.elapsed();

    let deltas = sink.deltas();
    assert_eq!(
        deltas.len(),
        N_CHUNKS,
        "应当收到 {N_CHUNKS} 段增量，实际 {} 段: {:?}",
        deltas.len(),
        deltas.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>()
    );

    // ① ⭐ **每两段之间都必须有明显间隔** —— 这才是「不攒批」的**直接**判据。
    //
    // ⚠️⚠️ 为什么删掉了旧判据 `first_at < total / 2`（2026-11-16 被 CI 击穿，issue #597）
    //
    // 把式子展开就看得出来它在测什么：
    //
    // ```text
    // total    = O + 生成窗口 + 尾部
    // first_at = O                      ← O 是 t0 → 第一段的**固定启动开销**
    //                                      （建 host / sqlite / channel / 首次 poll）
    //
    // 过线 ⟺ O < (O + 生成窗口 + 尾部) / 2 ⟺ O < 生成窗口 + 尾部
    // ```
    //
    // ⇒ 它问的是「**启动开销是否小于生成窗口**」，也就是**这台机器够不够快**，
    //    不是「增量有没有被攒」。开销占一半时正好压在线上 —— 这不是偶发。
    //
    // 实测（2026-11-16，本机 + CI）：
    //
    // | 环境 | O | ratio |
    // |---|---|---|
    // | 本机 16 核压满 15 个忙进程 | 523ms | **0.446**（已经很贴线） |
    // | CI（Windows 容器） | 1198ms | **0.547**（击穿） |
    //
    // ⚠️ 而**段间隔**在同样负载下稳得像块石头：150.3 / 150.5 / 151.8ms
    //    （`PacedLlm` 设的就是 150ms）。攒批时它会塌成 ~0
    //    ⇒ 这才是这个测试该看的东西。
    //
    // 判据：**用「分量之间的关系」，不用「分量和总量比」**。
    // 后者分母里混着与它无关的量，必然随环境漂。
    // （同一个文件里的 `two_agents_run_concurrently_without_event_crosstalk`
    //   2026-10-28 就是因为同类问题改成结构判据的 —— 当时漏扫了这一条。）
    for i in 1..deltas.len() {
        let gap = deltas[i].0.duration_since(deltas[i - 1].0);
        assert!(
            gap >= Duration::from_millis(GAP_MS / 2),
            "第 {} 段和第 {} 段只隔了 {gap:?}（应当 ≥ {}ms）—— \
             说明增量被攒在一起送了，而不是边生成边到。\n\
             各段时刻（相对 t0）：{:?}",
            i,
            i + 1,
            GAP_MS / 2,
            deltas
                .iter()
                .map(|(t, _)| t.duration_since(t0))
                .collect::<Vec<_>>()
        );
    }

    // ② 首段必须明显早于末段（跨整段的粗判）。
    //
    // ⚠️ 它跟 ① **互补，不是重复**：
    //
    // | 情形 | 每段间隔 | span | ① | ② |
    // |---|---|---|---|---|
    // | 正常 | 150×3 | 450 | ✅ | ✅ |
    // | 全攒到最后 | ~0 | ~0 | ❌ | ❌ |
    // | 中间有一段被吞 | 0/150/150 | 450 或更小 | **❌** | ✅ |
    //
    // ⇒ 最后一行就是**为什么两个都要留**：只看总量会放过「部分攒批」。
    let span = deltas.last().unwrap().0.duration_since(deltas[0].0);
    assert!(
        span >= Duration::from_millis(GAP_MS * 2),
        "所有增量挤在 {span:?} 内到达 —— 中间那段等待被吞掉了，说明是批量送不是逐条送"
    );

    // ⚠️ `total` **不参与任何判据**，只打一行给人看。
    //
    //    留它是因为「整轮多久」是排障时第一个想知道的数字 ——
    //    但它当分母就会把启动开销混进来（就是上面那段注释在骂的事）。
    //    ⇒ 可以**看**，不可以**算**。
    eprintln!(
        "📊 整轮 {total:?} · 各段时刻 {:?} · 段间隔 {:?}",
        deltas
            .iter()
            .map(|(t, _)| t.duration_since(t0))
            .collect::<Vec<_>>(),
        deltas
            .windows(2)
            .map(|w| w[1].0.duration_since(w[0].0))
            .collect::<Vec<_>>()
    );

    // ③ 增量拼起来就是全文（终态不再带 text）
    assert_eq!(sink.text(), "一二三四");
}

/// 流式增量拼起来，必须和终态文本**一致**。
///
/// # ⚠️ 这条守的是「UI 别把字画两遍」
///
/// 如果将来给 host 加「终态也当成一条 Delta 发出去」的优化，
/// 前端就会看到「慢慢吐完 + 最后又整段来一遍」—— 字画两遍。
///
/// ⇒ 约定：**`Delta` 只承载增量，终态只走 `Reply.text`**，两者不重叠。
#[test]
fn deltas_do_not_overlap_final_text() {
    let dir = tempfile::tempdir().unwrap();
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(PacedLlm {
            chunks: vec!["你", "好", "呀"],
            gap: Duration::from_millis(20),
        }) as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");

    let sink = Recorder::new();
    let h = host
        .create(&spec_at(dir.path(), "overlap"), sink.clone())
        .expect("create");
    host.submit(&h, "hi").expect("submit");
    assert!(sink.wait(30), "应当收到终态");

    // ⚠️ 2026-10-24 改：终态**不再带 text**（`Done` 只有 message_id），
    //    所以「delta 拼起来 == 终态文本」这条结构上不可能重复了。
    //    现在守的是：delta 拼起来**就是**全文，一段不多一段不少。
    let joined: String = sink.deltas().iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(joined, "你好呀", "增量拼起来应当恰好是全文");

    // 而且 `Done` 只有一个，且不带正文 —— 前端不会把字画两遍
    let done_count = sink
        .events()
        .iter()
        .filter(|e| matches!(e, legion_core::domain::agent::AgentEvent::Done { .. }))
        .count();
    assert_eq!(done_count, 1, "一轮应当只有一个 Done");
}

/// ⭐ **对话和提炼必须用两个不同的 client** —— 这条守的是「effort 隔离」。
///
/// # 为什么要专门测这个
///
/// 用同一个 client 干两件事的后果**不会报错**，只是「慢一点 + 贵一点」——
/// 那正是最难发现的那类问题：
///
/// | | 后果 |
/// |---|---|
/// | effort 分不开 | 用户把对话调 `high`，提炼也跟着 `high` ⇒ 写小作文 |
/// | 连接池互相占 | 提炼长请求占住共享池 ⇒ **主对话排队等它**（hermes-rs-ides #516） |
///
/// ⚠️ 2026-10-24 实测（DeepSeek v4-pro，同题各 3 次）：
///    不传 effort = reasoning 169 字符；设 `low` = 86 字符；基线就是最重档。
///    ⇒ 提炼**必须**显式 low，否则每次提炼都在烧最贵的思考。
///
/// # 怎么验「两个 client」
///
/// 工厂被调用时记下 role。如果只被调用一次（或者两次拿到的是同一个对象），
/// 说明又退回复用一套了。
#[test]
fn chat_and_refine_get_separate_llm_clients() {
    let dir = tempfile::tempdir().unwrap();
    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();

    let host = IdesAgentHost::with_llm_factory(move |_spec, role| {
        seen2.lock().unwrap().push(format!("{role:?}"));
        Ok(Arc::new(ides_core::FakeLlm::new(vec![])) as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");

    host.create(&spec_at(dir.path(), "roles"), Recorder::new())
        .expect("create");

    let got = seen.lock().unwrap().clone();
    assert_eq!(
        got.len(),
        2,
        "create 应当向工厂要**两个** client，实际 {got:?}"
    );
    assert!(
        got.contains(&"Chat".to_string()),
        "应当要过 Chat 角色的 client，实际 {got:?}"
    );
    assert!(
        got.contains(&"Refine".to_string()),
        "应当要过 Refine 角色的 client，实际 {got:?} —— \
         只建一个的话提炼会跟着对话的 effort 走"
    );
}

/// ⭐ 两个 agent 共用同一个 home ⇒ 必须**用人话报错**。
///
/// # 为什么要这条
///
/// home 里有 `memory.redb`，redb 有文件锁。两个 agent 共用一个 home 时，
/// 底层报的是 `Database already open. Cannot acquire lock.` ——
/// 这句话对「你两个 agent 挤一个房间」这个错误**毫无解释力**，
/// 看到的人只会以为「库坏了」。
///
/// ⇒ host 要在**碰磁盘之前**拦住，并说清是「共用 home」的问题。
///
/// ⚠️ 2026-10-24 我自己写测试时就撞了这个（同一个 dir 给了两个 agent），
///    当时的报错完全没提这件事 —— 那条时间成本就是这条测试守的东西。
#[test]
fn two_agents_sharing_one_home_is_rejected_with_human_message() {
    let dir = tempfile::tempdir().unwrap();

    // ⚠️ 故意**不**用 spec_at（它会建子目录）—— 手动造两个指向同一 home 的 spec
    let shared_home = dir.path().join("shared");
    std::fs::create_dir_all(&shared_home).unwrap();
    let mk = |id: &str| {
        AgentSpec::new(
            AgentIdentity {
                id: id.into(),
                home: shared_home.clone(),
                workspace: shared_home.join("workspace"),
            },
            shared_home.join("config.toml"),
            vec![],
            vec![],
            None,
        )
    };

    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![])) as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");

    host.create(&mk("first"), Recorder::new())
        .expect("第一个应当成功");

    let err = host
        .create(&mk("second"), Recorder::new())
        .expect_err("共用 home 的第二个 agent 必须被拒");

    let msg = format!("{err:?}");
    assert!(
        msg.contains("同一个 home"),
        "错误信息必须**说清是共用 home**，实际是: {msg}"
    );
    assert!(
        msg.contains("first"),
        "错误信息里应当指出**谁占了**这个 home，实际是: {msg}"
    );
    // 反向：不能把底层那句「锁不住」直接甩给用户
    assert!(
        !msg.contains("Cannot acquire lock"),
        "不该把 redb 的底层报错直接甩出来（那对用户毫无解释力），实际是: {msg}"
    );
}

/// 并发跑两个 agent：互不阻塞、事件不串台。
///
/// # 为什么这条是「host 独有」的
///
/// ides-core 的探针验过 `TurnGate` 是**实例级**的（两个 agent 能真并发）。
/// 但经 host 之后多了一层 `Mutex<HashMap>` 和一条共享的 tokio runtime ——
/// 如果锁持得太久、或者 runtime 只有 1 个 worker，并发就会退化。
#[test]
fn two_agents_run_concurrently_without_event_crosstalk() {
    let dir = tempfile::tempdir().unwrap();
    const GAP_MS: u64 = 100;
    // ⚠️ N=5（不是 3）：见下面 ② 的注释 —— 窗口越宽，能容忍的**调度偏差**越大。
    const N: usize = 5;

    let host = Arc::new(
        IdesAgentHost::with_llm_factory(|_spec, _role| {
            Ok(Arc::new(PacedLlm {
                chunks: vec!["a", "b", "c", "d", "e"],
                gap: Duration::from_millis(GAP_MS),
            }) as Arc<dyn ides_core::LlmClient>)
        })
        .expect("建 host"),
    );

    // ⚠️ 每个 agent 一个 sink（create 时装），跨线程要用 Arc
    let sa = Recorder::new();
    let sb = Recorder::new();
    let ha = host
        .create(&spec_at(dir.path(), "left"), sa.clone())
        .expect("create left");
    let hb = host
        .create(&spec_at(dir.path(), "right"), sb.clone())
        .expect("create right");

    let t0 = Instant::now();

    // 两个线程同时投（host 是 &self，用 Arc 跨线程共享）
    // ⚠️ 现在线程里只做 `submit`（立刻返回），**不等** —— 等待放在外面。
    let (h1, ha2) = (host.clone(), ha.clone());
    let ta = std::thread::spawn(move || {
        h1.submit(&ha2, "左边").expect("left submit");
    });
    let (h2, hb2) = (host.clone(), hb.clone());
    let tb = std::thread::spawn(move || {
        h2.submit(&hb2, "右边").expect("right submit");
    });
    ta.join().expect("left 线程");
    tb.join().expect("right 线程");

    assert!(sa.wait(30), "left 应当收到终态");
    assert!(sb.wait(30), "right 应当收到终态");
    let elapsed = t0.elapsed();

    eprintln!("📊 并发跑两个 agent 耗时 {elapsed:?}");

    // ① 事件不串台：各自只收到自己的
    let na = sa.count_delta();
    let nb = sb.count_delta();
    assert_eq!(na, N, "left 应当收到 {N} 段");
    assert_eq!(nb, N, "right 应当收到 {N} 段");
    assert!(sa.first_turn_id().unwrap().starts_with("left#"));
    assert!(sb.first_turn_id().unwrap().starts_with("right#"));

    // ② 真并发：**两边的工作时间窗必须交叠**（结构性判据，不测绝对时间）
    //
    // ⚠️ 旧判据是「两边首个增量的时刻差 < GAP_MS(100ms)」，
    //    2026-10-28 CI 上实测 **145.9ms** 就被击穿（issue #110 / #112）。
    //    但那**不是并发没了**：同一批代码单独跑 CI 全绿、本地空载 5 次全绿。
    //    真因是 CI 机器忙（两个 `cargo test` 并行 6 分 27 秒），
    //    某个 agent 的 task 被**晚调度**了 145ms。
    //    ⇒ 「首字相差多少毫秒」测的是调度抖动，不是并发。
    //
    // ⭐ 新判据只问一个结构问题：**两边的时间窗有没有交集？**
    //
    //    串行（一个跑完另一个才开始）⇒ B 的窗口整个在 A 之后 ⇒ overlap ≤ 0
    //    并发                        ⇒ 两边窗口必然交叠      ⇒ overlap > 0
    //
    //    这个判据**跟机器快慢无关** —— 机器慢只会让两边各自的窗口一起变宽，
    //    不会把「交叠」变成「不交叠」。
    //
    // ⚠️ 为什么 N 从 3 提到 5：
    //    能容忍的调度偏差 = 单边窗口宽度 = (N-1) × GAP_MS。
    //    N=3 ⇒ 200ms（CI 上 145.9ms 的偏差已经吃掉大半余量，随时会假红）；
    //    N=5 ⇒ 400ms（余量翻倍）。代价只是多跑 200ms 生成时间 —— 划算。
    //
    // ⚠️ 为什么不用「总耗时 < 串行下界」（更早的旧判据）：
    //    `AgentRuntime` 有 **500ms 土狼时间**（合并连续输入的窗口）。
    //    两个 agent 各等 500ms 是**并行**的，但总耗时 = 500ms + 生成时间，
    //    那条判据会被这 500ms 顶破，从而**误报"并发没了"**。
    let da = sa.deltas();
    let db = sb.deltas();
    assert!(
        da.len() == N && db.len() == N,
        "`deltas()` 拿到的段数不对：left {} / right {}（期望各 {N}）—— \
         上面 `count_delta()` 数的是事件，这里数的是带时刻的增量，两者应当一致",
        da.len(),
        db.len()
    );

    let (a_first, a_last) = (da[0].0, da[N - 1].0);
    let (b_first, b_last) = (db[0].0, db[N - 1].0);
    let span_a = a_last.duration_since(a_first);
    let span_b = b_last.duration_since(b_first);

    // 交集：晚开始的那个起点 → 早结束的那个终点。
    // 不交叠时 `saturating_duration_since` 给 0 —— 正好当「红」的信号。
    let overlap = a_last
        .min(b_last)
        .saturating_duration_since(a_first.max(b_first));
    let skew = a_first.max(b_first).duration_since(a_first.min(b_first));

    eprintln!(
        "📊 总耗时 {elapsed:?}（其中 500ms 是土狼时间）· 起点差 {skew:?} · \
         left 窗口 {span_a:?} / right 窗口 {span_b:?} · 交叠 {overlap:?}"
    );
    assert!(
        !overlap.is_zero(),
        "两边的工作时间窗**没有交叠** ⇒ 是一个跑完另一个才开始，并发没了。\n\
         left  窗口 {a_first:?} .. {a_last:?}（{span_a:?}）\n\
         right 窗口 {b_first:?} .. {b_last:?}（{span_b:?}）\n\
         起点差 {skew:?} —— 只有它 ≥ 单边窗口 ({span_a:?}/{span_b:?}) 才会不交叠；\n\
         调度抖动远到不了这个量级。"
    );

    // 顺便消掉未用告警
    let _ = AtomicUsize::new(0).fetch_add(0, Ordering::SeqCst);
}

// ══════════════════════════════════════════════════════════════
// system prompt：个性底色 + 评价标签 ⇒ 「你 <tags>」（2026-10-25 煊定）
// ══════════════════════════════════════════════════════════════
//
// ⭐ 设计原话：「个性底色 tags + 评价 tags = all tags 注入到
//    『你是个 legion agent，id 是 xxx。你 <tags>。』」
//
// ⚠️ 它们**是同一类东西**（评价是个性底色的补充），所以拼成一句，
//    不分两段、不加标题、不按来源分组。

mod prompt {
    use legion_core::domain::agent::{AgentIdentity, AgentSpec};
    use legion_core::domain::{Expressiveness, Personality, Posture, Temperament, Thinking};
    use std::path::PathBuf;

    // ── ⭐⭐ 本体里有 secrets/（#438）──
    //
    // 判据（照 issue A1~A4）：
    //   A1 有 —— prompt 里出现 `secrets/`
    //   A2 对不对 —— 措辞对「空目录 / 没有这个目录」都成立
    //   A3 不越界 —— 不硬编码任何**密钥文件名**
    //   A4 哨兵不红 —— sensing 那条 forbidden 用例还绿

    /// A1：**说了**。
    #[test]
    fn whereabouts_提到本体里有_secrets() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));
        assert!(
            prompt.contains("secrets/"),
            "agent 不知道自己有钥匙 —— 它不会 ls 一个不知道该有东西的目录：{prompt}"
        );
    }

    /// A2：**措辞对「没有这个目录」也成立** —— 必须是「可能有」。
    ///
    /// 老 profile 可以压根没建过 `secrets/`。说「里面有钥匙」就成了谎言，
    /// 而 agent 会发现目录不存在、于是不信整段「你在哪」。
    #[test]
    fn whereabouts_的_secrets_措辞是可能有而不是一定有() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));
        assert!(
            prompt.contains("可能"),
            "必须说「可能有」—— 「有」在空 profile 上就是假话：{prompt}"
        );
    }

    /// A3：**不硬编码密钥文件名**。
    ///
    /// `secrets/` 是用户可写的，名字由用户定（今天 `gitea`，明天可能是别的）。
    /// 写死一个名字 ⇒ 用户加第二把钥匙时没人知道。
    ///
    /// ⚠️ 这里断言的是「不出现**具体的密钥名**」，不是「不出现 secrets 这个词」。
    #[test]
    fn whereabouts_不硬编码密钥文件名() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        // ⚠️ 只看**我加的那一段**，不是整个 prompt。
        //
        // 一开始我把断言打在全文上，结果 `ssh` 命中了 —— 那是**既有的**
        // 「`~/.ssh` 这类地方，动了就是事故」那句（在讲「别去」，不是在举钥匙的例子）。
        // ⇒ 断言范围过宽 = 假阳性。要精确到「描述 secrets 的那几句」。
        let seg_start = prompt.find("`secrets/` 里可能").expect("这段必须存在");
        let seg_end = prompt[seg_start..]
            .find("\n·")
            .map(|i| seg_start + i)
            .unwrap_or(prompt.len());
        let seg = &prompt[seg_start..seg_end];

        for name in ["gitea", "openai", "ssh", "github", "密码"] {
            assert!(
                !seg.to_lowercase().contains(name),
                "secrets 那段里出现了具体名字 {name:?} —— 名字是用户给的，写死就漂：\n{seg}"
            );
        }
    }

    /// A4 的实体：**说清「跟公共那把不同」**。
    ///
    /// 不说的话 agent 会去翻 `~/.legion/mcp/*.toml` 找 token，
    /// 或者反过来以为改了这儿 MCP 就跟着变。
    #[test]
    fn whereabouts_说清自己的钥匙跟公共的不同() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));
        assert!(
            prompt.contains("公共"),
            "要说清「跟公共那把不同」，否则会去翻 mcp 配置找：{prompt}"
        );
        assert!(
            prompt.contains("你自己的"),
            "要说清这把是「你自己的」—— 归属是这条的全部意义：{prompt}"
        );
    }

    fn spec_with(personality: Option<Personality>) -> AgentSpec {
        AgentSpec::new(
            AgentIdentity {
                id: "adai".into(),
                home: PathBuf::from("/tmp/adai"),
                workspace: PathBuf::from("/tmp/legion-workspace/adai"),
            },
            PathBuf::from("/tmp/adai/config.toml"),
            vec![],
            vec![],
            personality,
        )
    }

    /// ⭐ 4 轴 + 评价标签**拼成一句**，顺序是「先轴、后评价」
    #[test]
    fn personality_and_tags_become_one_sentence() {
        let p = Personality {
            expressiveness: Some(Expressiveness::Terse),
            thinking: Some(Thinking::Rigorous),
            posture: Some(Posture::Proactive),
            temperament: Some(Temperament::Calm),
            tags: vec!["记性好".into(), "爱较真".into()],
        };

        let prompt = legion_ides::system_prompt_for_test(&spec_with(Some(p)));

        // ⚠️ 用 `starts_with` 不是 `assert_eq!` —— prompt 末尾还有「你在哪」那一段
        //    （2026-10-26 加的位置信息）。这条测试要验的是**身份句怎么拼**，
        //    不该被后面追加的段落拴住。
        assert!(
            prompt.starts_with(
                "你是 legion 里的一个 agent（id=adai）。你话少、严谨、主动、冷静、记性好、爱较真。"
            ),
            "身份句不对：{prompt}"
        );
    }

    /// ⚠️ **没设个性 ⇒ 不提个性这一段**，绝不编默认值
    #[test]
    fn no_personality_means_no_trait_sentence() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));
        assert!(
            prompt.starts_with("你是 legion 里的一个 agent（id=adai）。"),
            "身份句不对：{prompt}"
        );
        assert!(!prompt.contains("你话少"), "不能编个性");
    }

    /// 空的 Personality（一个都没选）跟「没有」等价
    #[test]
    fn empty_personality_is_same_as_none() {
        let empty = Personality {
            expressiveness: None,
            thinking: None,
            posture: None,
            temperament: None,
            tags: vec![],
        };
        let with_empty = legion_ides::system_prompt_for_test(&spec_with(Some(empty)));
        let with_none = legion_ides::system_prompt_for_test(&spec_with(None));
        assert_eq!(with_empty, with_none);
    }

    /// 只有评价标签、没选轴 ⇒ 也能拼（评价是**独立可用的**补充）
    #[test]
    fn tags_alone_are_enough() {
        let p = Personality {
            expressiveness: None,
            thinking: None,
            posture: None,
            temperament: None,
            tags: vec!["记性好".into()],
        };
        let prompt = legion_ides::system_prompt_for_test(&spec_with(Some(p)));
        assert!(
            prompt.starts_with("你是 legion 里的一个 agent（id=adai）。你记性好。"),
            "身份句不对：{prompt}"
        );
    }

    /// ⭐⭐ **「你在哪」必须在 prompt 里**（2026-10-26）
    ///
    /// 这是 legion 在隔离这件事上**唯一**要做的事（煊：沙箱是系统层的事）。
    /// 少了它，agent 不知道自己的家在哪 —— `bash` 会打在进程启动目录，
    /// `read` 的相对路径会指到 legion 源码里。
    #[test]
    fn prompt_tells_agent_where_it_is() {
        let spec = spec_with(None);
        let prompt = legion_ides::system_prompt_for_test(&spec);

        // 家（cwd）
        assert!(
            prompt.contains(&spec.workspace().display().to_string()),
            "prompt 里没有「家」的路径：{prompt}"
        );
        // 本体（记忆库）—— 让它知道别乱动
        assert!(
            prompt.contains(&spec.home().display().to_string()),
            "prompt 里没有「本体」的路径：{prompt}"
        );
        // 资料库（从家推出来）
        assert!(
            prompt.contains("library"),
            "prompt 里没有「资料库」：{prompt}"
        );

        // ⚠️ 不能写成「你不能出去」那种假禁令 —— 没有沙箱，写了不生效
        assert!(
            prompt.contains("这不是沙箱"),
            "要如实说清「没有沙箱」，别写假禁令：{prompt}"
        );
    }

    /// ⭐⭐ **「不确定就先查自己的内部工具」必须在 prompt 里**（2026-11-21）
    ///
    /// # 守的是什么
    ///
    /// 三个记忆工具的 desc 全是**别误用**的判据（没找到分三种、近似候选是猜的、
    /// id 原样抄），全仓唯一一句「不确定 ⇒ 先看记忆」挂在 `memory_status` 上，
    /// 而它管的是元问题（「我到底**有没有**这段记忆」）。⇒
    /// **工具都在，但没人告诉 agent 什么时候该用它们。**
    ///
    /// 后果是静默的：agent 凭印象答一个 19 天前的结论，它不通也不报错，
    /// 用户只有自己去核才发现它记错了 —— 那正是「很好用的错觉」。
    ///
    /// # ⚠️ 篇幅：只一行（煊 2026-11-21 第二版拍板）
    ///
    /// 第一版写了 6 句，被按住两点：**例子偏写代码、话太长**。
    /// 原话是「其实要更泛……你来按我说的写，就一行就够了」。
    ///
    /// ⇒ 下面有一个**字数闸门**，防它将来又长回去。
    ///
    /// 第一版那两句反向边界（「记录不是现在的事实」「没搜到 ≠ 没有」）
    /// 现在不在这一段里了，删因和风险记在 `guidance()` 头上的注释里。
    /// 它们不是错的，别再重新发明一遍，也别当它们从来没写过。
    #[test]
    fn prompt_tells_agent_check_own_tools_first() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        // ① 这一段存在
        assert!(
            prompt.contains("关于不确定的事"),
            "prompt 里没有「不确定就先查自己」这一段 —— 记忆/审计工具都在，\
             但没有任何一句告诉 agent 什么时候该用：{prompt}"
        );

        // ② 举的是**类别**，不是工具名
        //
        // 第二版刻意不列工具名：工具表每轮都真给，prompt 再列一遍就是第二份事实，
        // 将来加个记忆工具还得记得改这里。**三个类别各验一次** ——
        // 只验记忆的话，另外两半被删也照样绿。
        for word in ["记忆", "聊天记录", "审计"] {
            assert!(
                prompt.contains(word),
                "没举「{word}」这个类别 —— agent 不知道「内部工具」指什么：{prompt}"
            );
        }

        // ③ ⚠️ **不能把例子写成全集**
        //
        // 煊当时的说法是「memory、session、audit 等工具」。这句在 2026-11-21 当天
        // 曾经**一半落不了地**：`session` 检索那时候还不存在（只是 #755 的提案），
        // 写进去 = 指引 agent 去调一个没有的工具，比不写更糟。
        //
        // 现在（同日下午）`legion_chat_dump` 落地了，能力有了；但写法不变 ——
        // 仍然只举类别 + 一句把判据交给**工具表**。理由是三类别之外的还会长，
        // 而 prompt 列一遍就是第二份清单。
        assert!(
            prompt.contains("以你的工具表为准"),
            "缺「以你的工具表为准」这句 —— agent 会把这几个例子当全集，\
             以后加了新内部工具它也不会去用：{prompt}"
        );

        // ④ ⚠️ **篇幅闸门**：这一版的核心就是「一行」
        //
        // 第一版 6 句被嫌长。光靠注释拦不住，得有个会自动红的数。
        // 只量这一段（到下一个 `## ` 前），不量整个 prompt。
        let start = prompt
            .find("## 关于不确定的事")
            .expect("上文已断言这段存在");
        let section = prompt[start..]
            .split("\n## ")
            .next()
            .expect("split 至少给一段");
        let len = section.chars().count();
        assert!(
            len <= 160,
            "这一段 {len} 字，超了 160 —— 这一版是刻意压成一行的，\
             别又写回六句（要加反向边界就先改这个数，别默默膨胀）：{section}"
        );
    }

    /// ⭐⭐ **「tool calls 是并行的」必须在 prompt 里**（2026-10-26，issue #95）
    ///
    /// # 为什么这条要守
    ///
    /// legion 的 `exec_tools()` 是**无条件并行**（`ides-core/src/agent.rs:865`
    /// 每个 tool call 各 `tokio::spawn`），而**绝大多数 agent 架构是串行的**。
    ///
    /// 模型按训练习惯写「先 mkdir 再 write」，实际两个同时跑 ⇒ `write`
    /// 可能先执行 ⇒ 报 `no_parent` ⇒ **agent 困惑**（它明明按顺序写的）。
    ///
    /// ⇒ 这是「平台特有、agent 训练里学不到、不写就会错」的事实。
    ///   它不属于任何一个工具（放 `description` 里不对），
    ///   也不是装配数据（不该进 `AgentSpec`）⇒ 归 `guidance()`。
    #[test]
    fn prompt_tells_agent_that_tool_calls_run_in_parallel() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        assert!(
            prompt.contains("同时执行") || prompt.contains("并行"),
            "prompt 里没告诉 agent「tool calls 是并行的」—— \
             它会按串行习惯写有依赖的调用，然后被 `no_parent` 搞懵：{prompt}"
        );

        // ⚠️ 光说「是并行的」不够 —— 还要告诉它**该怎么办**，
        //    否则它知道事实但不改变行为。
        assert!(
            prompt.contains("两轮") || prompt.contains("分轮"),
            "只说了事实没说对策 —— agent 知道了也不会改行为：{prompt}"
        );

        // ⚠️ 文案规矩（t1 的实测教训）：给 agent 读的要短、无装饰。
        //    这一段不该有 emoji 轰炸 —— 连成串的 emoji 等于没有。
        //
        // ⚠️ 切片起点是 guidance() 的**第一段**（2026-11-21 加了「关于不确定的事」
        //    之后它就不再是「关于工具调用」了）。写死成第二节的标题，这条闸门会
        //    静默地少扫一整段 —— 新加的段落就没人守了。
        let guidance_start = prompt.find("关于不确定的事").expect("该有 guidance 段");
        let guidance = &prompt[guidance_start..];
        assert!(
            !guidance.contains("⚠️"),
            "guidance 段不该塞 warning emoji（t1 抱怨过「眼睛都花了」）：{guidance}"
        );
    }

    /// ⭐⭐ **告知 agent「回复里可以画图解」**（issue #208）
    ///
    /// # 守的是什么
    /// 渲染器认 md 的结构块（任务列表 / callout / 表格 / 语言标签）——
    /// 但**agent 不知道**就会继续用 emoji 撑结构（#1326）。
    ///
    /// # 判据比 mermaid 那条多一层
    ///
    /// mermaid 那条是「**加一个能力**」——agent 原来不会画图，告诉它就完了。
    ///
    /// 这条是「**换掉一个错误做法**」。agent 现在已经在排清单、已经在写警示，
    /// 用的是 `✅` / `⚠️`。光告诉它「你也可以用 `- [x]`」是**不够**的：
    /// 两种都能用，它没必要换。必须点破「emoji 扫不出来」**这个理由**。
    ///
    /// ⚠️ 实测过的硬坑：这五个类型名**只认五个**（大小写不敏感，但名字不能编）。
    ///    agent 写 `[!Info]` 或 `[!提示]` 会退回普通引用 —— 内容不丢，
    ///    **但也没有颜色**，而它不知道，会以为「这功能没生效」。
    ///    所以五种名字必须写全。
    #[test]
    fn prompt_tells_agent_it_can_use_md_blocks() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        let start = prompt
            .find("关于正文里的结构")
            .expect("prompt 里没这一节 —— agent 会继续用 emoji 排清单、写警示");
        // 截到下一节为止，不然下面的断言会被别处的字句漏过
        let end = prompt[start..]
            .find("关于回复里的图解")
            .map(|i| start + i)
            .expect("结构段后面该是图解段（定位该段边界）");
        let section = &prompt[start..end];

        // ① 任务列表的两种写法都要在 —— 只写 `- [x]` 的话 agent 不知道空框怎么写
        assert!(
            section.contains("- [x]") && section.contains("- [ ]"),
            "没写全任务列表的两种写法：{section}"
        );
        // ② 只读：这条写反了就会变成「请你自己勾一下」，那是假承诺
        assert!(
            section.contains("不是给用户点的"),
            "没说清方框是只读的 —— agent 会把它当交互控件：{section}"
        );

        // ③ 五个类型名一个不能少 —— 缺哪个，agent 就会去编别的名字
        for kind in ["NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION"] {
            assert!(
                section.contains(kind),
                "callout 缺 {kind} —— agent 写它就会静默退回普通引用：{section}"
            );
        }
        // ④ 写错的后果要说 —— 不说它就会以为「这功能坏了」
        assert!(
            section.contains("内容不丢"),
            "没说「类型名写错也不丢内容」—— agent 会以为渲染丢了它的字：{section}"
        );

        // ⑤ 跟 mermaid 同一条：模型的默认假设是「用户没提就别自作主张」
        assert!(
            section.contains("不必等用户要求"),
            "没点破「不用等点名」—— agent 会一直等用户说「用表格列一下」：{section}"
        );

        // ⑥ ⭐ 这一条是**本节的灵魂**，也是它跟 mermaid 那条的本质区别。
        //
        // 光说「你能用 `- [x]`」不够，因为 emoji 也能用。
        // 必须给出**换的理由** —— 不然 agent 读完 Prompt 还是接着发 `✅`。
        //
        // ⚠️ 这里必须用 `//` 不能用 `/** */`：函数体里的块注释会被 rustc
        //    当成 doc comment，而它挂在一个 macro 调用上 ⇒ `unused_doc_comments`，
        //    `clippy -D warnings` 下直接红。
        assert!(
            section.contains("emoji") && section.contains("扫不出来"),
            "没给「为什么要换掉 emoji」的理由 —— 光说有能力，agent 不会换：{section}"
        );
    }

    ///
    /// 渲染器能把 ```` ```mermaid ```` 变成图卡片 —— 但**agent 不知道**就不会画。
    /// issue #208 自己写着「渲染器和告知**必须同时上线**，否则围栏画了不渲染，比不改还糟」。
    /// 对称的那句是：**渲染了但不告知 = 有门没门牌**。
    ///
    /// 不告知时的默认行为不是「用表格」，而是**画 ASCII 字符画** ——
    /// nextclaw 的四轮真机前向验收里第三轮就撞到：
    /// 「独立的五环节关系请求仍用 ASCII 流程代替 Mermaid」。
    ///
    /// # ⚠️ 为什么必须包含「不必等用户要求」（煊 2026-11-14 定）
    ///
    /// > mermaid 而已，不是 svg，不用 skill，属于正常 markdown 行为。
    ///
    /// 模型的默认假设是「用户没提 = 别自作主张」。不点破这一句，它就永远等点名 ——
    /// 而这个功能的全部价值恰恰是**主动把话说得更清楚**。
    ///
    /// ⚠️ 注意它跟「只告知能力，不规定时机」**不矛盾**：
    /// 去掉的是一个**错误假设**，不是给一条规矩。
    /// （对比：煊那条「半转比全不转更伤用户」是**择时机的品味**，那个没往 guidance 里写。）
    #[test]
    fn prompt_tells_agent_it_can_draw_mermaid() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        assert!(
            prompt.contains("mermaid"),
            "prompt 里没告诉 agent 能画 mermaid —— 它会退回 ASCII 字符画：{prompt}"
        );

        // ⚠️ 光说「能画」不够 —— 模型的默认假设是「用户没提就别自作主张」。
        assert!(
            prompt.contains("不必等用户要求"),
            "没点破「不用等点名」—— agent 会一直等用户明说才画：{prompt}"
        );

        // ⚠️ 实测过的硬坑：中文轴标签不加引号直接报词法错误。
        //    agent 不可能预想到（这跟 HTML 不同），不写它第一次画图就撞墙。
        assert!(
            prompt.contains("x-axis") && prompt.contains("引号"),
            "没写「中文轴标签要加引号」这个硬坑 —— 它第一次画 xychart 就会报词法错误：{prompt}"
        );

        // ⚠️ 文案规矩：给 agent 读的要短、无装饰（跟上面那条同一个纪律）。
        let start = prompt.find("关于回复里的图解").expect("该有图解段");
        let section = &prompt[start..];
        assert!(
            !section.contains("⚠️"),
            "图解段不该塞 warning emoji（t1 抱怨过「眼睛都花了」）：{section}"
        );
    }

    /// ⭐⭐ **prompt 里的路径示例必须是「本机」的形状**（#681 的回归）
    ///
    /// # 为什么需要这条（真出过事）
    ///
    /// 2026-11-19 的 guidance 把 `C:/绝对路径.png` 写成了**字面量**。
    /// prompt 只有一份、发给所有 agent ⇒ macOS / Linux 上的 agent 照着它
    /// 写出 `C:/Users/…/a.png`：
    ///
    /// | 写法 | 前端怎么判 | 用户看到 |
    /// |---|---|---|
    /// | 图片 `![](C:/…/a.png)` | `WINDOWS_DRIVE` 命中 ⇒ 转 `asset://` | 静默 404、灰占位 |
    /// | 交付 `[x](C:/…/a.md)` | `classifyLinkHref` ⇒ `open_path` | 点了打不开 |
    ///
    /// 两个症状、**同一个原因**：一个平台的事实用字面量代替了。
    /// 真正的问题不是「文案写错了」，是「写错的文案**没有任何机器会红**」。
    ///
    /// # ⚠️ 为什么必须是**双向**断言
    ///
    /// 只断「包含本机前缀」在写死的旧代码上也能绿 —— Windows 上
    /// `C:/Users/x` 恰好就是本机形状。**能红的是反向那一半：**
    /// 非 Windows 上不许出现 `C:/`，Windows 上不许出现 `/Users/x`。
    /// 而 CI 是 linux + windows 双跑 ⇒ 两半都有人验。
    #[test]
    fn prompt_path_examples_match_host_platform() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));
        let prefix = legion_core::platform::abs_path_example_prefix();

        // 只扫「图片 + 交付」两段：别处的真路径（agent 家目录等）不该被这条管。
        let start = prompt
            .find("关于回复里的图片")
            .expect("该有图片段（这一段是 #681 的第一个责任区）");
        let end = prompt
            .find("关于回复末尾的反问")
            .expect("该有反问段（用它当右边界）");
        assert!(start < end, "段落顺序变了 —— 先把切片边界调对再谈断言");
        let sections = &prompt[start..end];

        // ① 正向：两段各自都得有本机形状的示例
        assert!(
            sections.contains(&format!("![说明]({prefix}/a.png)")),
            "图片段没用本机形状的示例（期望 `![说明]({prefix}/a.png)`）：{sections}"
        );
        assert!(
            sections.contains(&format!("<{prefix}/My Documents/报告 2026.pdf>")),
            "交付段没用本机形状的示例（期望 `<{prefix}/My Documents/…>`）：{sections}"
        );

        // ② 反向：不许出现**别的平台**的前缀 —— 这条才是 #681 的守门
        for bad in foreign_path_literals(std::env::consts::OS) {
            assert!(
                !sections.contains(bad),
                "本机是 {}，prompt 里却出现了别的平台的写法 `{bad}` —— \
                 agent 会直接照抄、然后图片 404 / 链接打不开（#681）：{sections}",
                std::env::consts::OS
            );
        }
    }

    /// 「这个 OS 的 prompt 里**不许出现**的字面量」（#681 的反向判据）。
    ///
    /// ## 为什么抽成函数
    ///
    /// 因为「mac / linux 那一半」在 Windows 机上永远跑不到 ——
    /// 抽出来后 `foreign_path_literals_catch_the_old_guidance` 就能在**任何**机器上
    /// 把那两条判据拿去撞一遍 #681 的原文，不用等 CI。
    ///
    /// ## ⚠️ 为什么带链接语法边界（`](` / `<`）
    ///
    /// 第一版写的是 `"/Users/x"`，结果 Windows 的 `C:/Users/x` **包含**它 ——
    /// 本机自己撞自己，当场红。要判的是「示例的**开头**是外平台前缀」，
    /// 不是「任何一个位置出现过这串」。
    fn foreign_path_literals(os: &str) -> &'static [&'static str] {
        if os == "windows" {
            &["](/Users/x/", "](/home/x/", "</Users/x/", "</home/x/"]
        } else {
            &["C:/", "盘符"]
        }
    }

    /// ⚠️ **必红的反向验证**：把 #681 的原文拿来撞 mac / linux 那条判据。
    ///
    /// 这条测试本身不依赖宿主平台 —— 它验的是「**判据本身**能不能抓住旧文案」。
    /// 否则「我加了一道闸」永远只能是句声称：Windows 上跑全绿，Linux 上没人跑过。
    #[test]
    fn foreign_path_literals_catch_the_old_guidance() {
        // #681 的原文（2026-11-19 那版 guidance 里的两处示例）
        const OLD_IMAGE: &str = "`![说明](C:/绝对路径.png)`";
        const OLD_DELIVERY: &str = "`[季度报告](<C:/Users/x/My Documents/报告 2026.pdf>)`";

        for os in ["macos", "linux"] {
            let bad = foreign_path_literals(os);
            assert!(
                bad.iter().any(|b| OLD_IMAGE.contains(b)),
                "{os} 的判据 {bad:?} 抓不住旧图片示例 —— 闸门漏了：{OLD_IMAGE}"
            );
            assert!(
                bad.iter().any(|b| OLD_DELIVERY.contains(b)),
                "{os} 的判据 {bad:?} 抓不住旧交付示例 —— 闸门漏了：{OLD_DELIVERY}"
            );
        }

        // 反向的反向：同一串在 Windows 上**是合法的** ——
        // 别把闸门做成一刀切（那样 Windows 自己就先红了）。
        let win = foreign_path_literals("windows");
        assert!(
            !win.iter().any(|b| OLD_IMAGE.contains(b)),
            "Windows 不该把 `C:/` 当外平台写法。当前判据：{win:?}"
        );
    }

    /// ⭐⭐ **告知 agent「回复里可以贴本地图片」**（issue #675）
    ///
    /// # 守的是什么
    ///
    /// 渲染链路**早就通了**：`![](C:/绝对路径.png)` → `needsAssetScheme` 认盘符
    /// → `assetUrl()` 转 `asset://` → Tauri registered protocol → 正常显示。
    /// 三件套（`protocol-asset` feature / `assetProtocol.enable` / `scope`）全部就位。
    ///
    /// **但 agent 不知道。** 而且它不知道的方式比 mermaid 更糟：
    /// 训练语料里 99% 的场景是网页端 AI，那边贴本地路径**一定**是坏图，
    /// 所以「图已保存到 xxx.png」是它学到的**正确答案**。
    /// 它不是在偷懒，是在按它认为正确的方式办事 —— 连试都不会试。
    ///
    /// ⇒ 渲染层再就绪，不告知也不会产生任何行为变化。
    ///   判据：**能力存在 ≠ 能力可见。**
    ///
    /// # ⚠️ 为什么必须写「绝对路径」和「别加 file://」
    ///
    /// 这两条是**两个相反方向**的坑：
    ///
    /// | 写法 | 结果 |
    /// |---|---|
    /// | `C:/x.png` | ✅ 转 `asset://` |
    /// | `preview/x.png`（相对） | ❌ 不转 ⇒ 失效 chip（按 legion 进程 cwd 解析，不是 agent 的家）|
    /// | `file:///C:/x.png` | ❌ 带 scheme ⇒ 不转（`WINDOWS_DRIVE` 不匹配）|
    ///
    /// 第三条尤其容易踩：hermes 的 #676 用的就是 `file:///` 写法（它的
    /// `resolveImageSrc` 会转换）。**先例给的是判据，不是代码。**
    ///
    /// ⚠️ 不把这些写清就上 guidance，比不加更糟：agent 真的去试了、真的失败了，
    ///    用户看到一排失效 chip。
    #[test]
    fn prompt_tells_agent_it_can_embed_local_images() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        // ① 告知能力本身
        assert!(
            prompt.contains("关于回复里的图片"),
            "prompt 里没有图片这一段 —— agent 会继续写「图已保存到 xxx.png」：{prompt}"
        );

        // ② 模型的默认假设是「用户没提 = 别自作主张」，不点破就永远等点名
        assert!(
            prompt.contains("不必等用户要求"),
            "没点破「不用等点名」—— agent 产完图只会描述一句：{prompt}"
        );

        // ③ 硬坑一：相对路径一律失效（这条不写，新节反而让情况变坏）
        assert!(
            prompt.contains("绝对路径"),
            "没说「必须绝对路径」—— agent 写相对路径会全变失效 chip：{prompt}"
        );

        // ④ 硬坑二：带 scheme 的不转 —— 得给一个能直接抄的写法
        //
        // ⚠️ 这条原来是 `contains("盘符") || contains("C:/")`（#681）。
        // 它验的是「文案里有个能抄的例子」，不是「例子是**本机**的形状」——
        // 在 mac / Linux 上照样绿，而 agent 就拿去写出了 `C:/Users/…`。
        // **假绿的工位在这里**：真正的双向守门是
        // `prompt_path_examples_match_host_platform`，这条只留正向一半。
        let prefix = legion_core::platform::abs_path_example_prefix();
        assert!(
            prompt.contains(&format!("{prefix}/a.png")),
            "没给本机形状的绝对路径例子（应该包含 `{prefix}/a.png`）——\
             agent 会照 hermes 那样加 file:// 前缀：{prompt}"
        );

        // ⑤ 文案规矩：给 agent 读的要短、无装饰
        let start = prompt.find("关于回复里的图片").expect("该有图片段");
        let section = &prompt[start..];
        assert!(
            !section.contains("⚠️"),
            "图片段不该塞 warning emoji（t1 抱怨过「眼睛都花了」）：{section}"
        );
    }

    /// ⭐⭐ **告知 agent「回复里可以贴视频链接」**（#719 第三刀）
    ///
    /// # 守的是什么
    ///
    /// 跟 `mermaid`（#208）、本地图片（#675）、交付文件（#680）**同一个病**：
    /// 渲染层早就通了，agent 不知道。这是第三次重演 ——
    /// 判据一样：**能力存在 ≠ 能力可见。**
    ///
    /// 视频这条路更隐蔽一层：卡片是**懒加载**的（渲染时零请求），
    /// 所以 agent 就算见过别人发，也拿不到「它已经生效了」的反馈 ——
    /// 卡片不长出来，它只会以为用户没点。
    ///
    /// # ⚠️ 为什么必须点名短链
    ///
    /// `b23.tv` / `youtu.be` 是**手机 App 分享出来的默认形态**，
    /// 而这两个 host 不在 `video-embed.ts` 的白名单里（短链要发一次 HTTP
    /// 才拿得到真地址，客户端不能这么干）。不说这一条，agent 会持续贴短链 ——
    /// 表现是「有时候出卡有时候不出」，比一直不出更难查。
    ///
    /// # ⚠️ 断言必须限定在段内
    ///
    /// `不必等用户要求` 这四个字**图片段先已经有了** ⇒ 全 prompt 上 `contains`
    /// 会假绿（视频段写没写都绿）。切段再断言是这里的硬要求。
    #[test]
    fn prompt_tells_agent_it_can_embed_videos() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        let start = prompt
            .find("关于回复里的视频与音频")
            .expect("prompt 里没有视频/音频这一段 —— agent 不会想到可以贴链接");
        let end = prompt
            .find("关于交付文件")
            .expect("该有交付文件段（视频段排在它前面）");
        assert!(end > start, "视频段应在交付文件段之前：{start} .. {end}");
        let section = &prompt[start..end];

        // ① 模型的默认假设是「用户没提 = 别自作主张」，不点破就永远等点名
        assert!(
            section.contains("不必等用户要求"),
            "没点破「不用等点名」—— agent 有话想说时不会想到贴链接：{section}"
        );

        // ② 短链是这个能力最现实的失败形态
        assert!(
            section.contains("b23.tv") && section.contains("youtu.be"),
            "没说「短链不出卡」—— agent 会一直贴 App 分享出来的短链：{section}"
        );

        // ③ 反向：光说「不收」不够 —— agent 会理解成「那别贴了」而不是「换成完整地址」
        assert!(
            section.contains("真实地址"),
            "只说了短链不收、没说该发什么 —— agent 会退回「描述一句」：{section}"
        );

        // ④ 文案规矩：给 agent 读的要短、无装饰
        assert!(
            !section.contains("⚠️"),
            "视频段不该塞 warning emoji（t1 抱怨过「眼睛都花了」）：{section}"
        );

        // ⑤ 本地视频文件也能出卡（#1493）。只讲站方链接，agent 就会以为
        //    「本地视频没通路」，转头去写能力单—— 而 #962 起这条路早就通了，
        //    缺的是文案不是能力。
        assert!(
            section.contains(".mp4") && section.contains("legion_show"),
            "没写本地视频文件怎么贴 —— agent 会以为只有站方链接能出卡：{section}"
        );

        // ⑥ 音频文件也能出卡（#1495）—— 判据跟 ⑤ **同源**：只讲视频，agent
        //    就不会想到把配音 / 录音贴出来。而 `local-tts-gpt-sovits` 产的就是 wav
        //    —— 我们自己在造音频，却没告诉 agent 能贴。
        //
        //    ⚠️ 断的是**后缀清单里的那个词**（反引号内、不带点），不是 `.mp3` 字面。
        //    第一版断 `.wav`，结果文案写的是 `wav`（清单里反引号内不带点，
        //    跟视频段 `mp4` / `m4v` 同一口径）⇒ 断言红在符号，不在内容。
        //    **判据要贴住文案的真实形状**，否则测的是我脑子里那个版本。
        //
        //    ⚠️ 不能只要一个：`.wav` 是本地 TTS 的实际产物，最可能被用到的那一个。
        assert!(
            section.contains("认的后缀") && section.contains("`mp3`") && section.contains("`wav`"),
            "没写音频文件怎么贴 —— agent 会以为只有视频能出卡：{section}"
        );

        // ⑦ `.ogg`（音频）/ `.ogv`（视频）**只差一个字母**。
        //
        //    这是这段最容易被写错的一处：Ogg 容器两种都能装，扩展名是唯一线索；
        //    写错一个字母就退成文件卡（**静默**，不报错、不破图）。
        assert!(
            section.contains(".ogg") && section.contains(".ogv"),
            "没点破 `.ogg` / `.ogv` 的分界 —— 写错一个字母就静默退成文件卡：{section}"
        );
    }

    /// ⭐⭐ **告知 agent 「可以用 `[]()` 交付文件 / 目录」**（#680）
    ///
    /// # 守的是什么
    ///
    /// 跟 `![]()` 贴图是**同一个病**：能力早就在，agent 不知道。
    ///
    /// `[名字](C:/x/a.md)` 渲染成普通 `<a>`，点击走
    /// `attachLinkClick` → `classifyLinkHref` → `openWithDefault` → 系统默认程序。
    /// 指向目录时 `open_path` 开资源管理器（煊 2026-11-19 亲验）。
    ///
    /// **但 agent 不会想到用**。模型训练里的「交付」是一个动词、一个工具，
    /// dsh 那边真就造了一个 `present` 工具 + 一套 schema + 一条事件 + 一段
    /// 「呈现规范」prompt —— 三份负担全压在 agent 的判断力上。
    ///
    /// 这里的判据：**结构式 > 判断式**。`[]()` 是模型最熟的东西，
    /// 不需要教它「何时调、怎么调、要不要重复」，只需要标边界。
    ///
    /// # ⚠️ 为什么这条不是空话（写之前实测过）
    ///
    /// 写 guidance 的过程中拓出一个真 bug：marked 对 href 做 `encodeURI`，
    /// 中文名/空格 变 `%E5%B7%A5` / `%20`，而 `classifyLinkHref` 的盘符分支
    /// **一 return 就绕过了下面的解码** ⇒ target 带着编码交给 Rust
    /// ⇒ `Path::exists()` 永远 false ⇒ 「文件不存在」。
    ///
    /// 不先修这个，guidance 写下去就是「门牌挂了、门锁着」：
    /// agent 真的去试了、真的失败了，比不写更糟。
    #[test]
    fn prompt_tells_agent_it_can_deliver_files_with_links() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        // ① 告知能力本身
        assert!(
            prompt.contains("关于交付文件"),
            "prompt 里没有交付文件这一段 —— agent 只会写「已保存到 xxx」：{prompt}"
        );

        // ② 模型的默认假设是「用户没提 = 别自作主张」
        assert!(
            prompt.contains("不必等用户要求"),
            "没点破「不用等点名」—— agent 不会主动给交付链接：{prompt}"
        );

        // ③ 目录也算交付（煊明确要的：文件夹路径点开 = 资源管理器）
        assert!(
            prompt.contains("目录"),
            "没说「指向目录就打开目录」—— agent 不会想到可以用链接交付文件夹：{prompt}"
        );

        // ④ 硬坑：相对路径全失效（跟贴图同一条）
        assert!(
            prompt.contains("绝对路径"),
            "没说「必须绝对路径」—— 相对路径按 legion 进程 cwd 解析，打不开：{prompt}"
        );

        // ⑤ 带空格必须括尖括号（CommonMark 语法要求，不括就截断）
        assert!(
            prompt.contains("尖括号"),
            "没说「含空格的路径要括尖括号」—— 例子的路径会从空格处截断：{prompt}"
        );

        // ⑥ 文案规矩：给 agent 读的要短、无装饰
        let start = prompt.find("关于交付文件").expect("该有交付段");
        let section = &prompt[start..];
        assert!(
            !section.contains("⚠️"),
            "交付段不该塞 warning emoji（t1 抱怨过「眼睛都花了」）：{section}"
        );
    }

    /// ⭐⭐ **用 `[IMPORTANT]` + 第二人称强指定压过训练习惯**（煊 2026-12-10）
    ///
    /// # 守的是什么
    ///
    /// 绝对路径和「别用反引号包链接」两条，文案里**早就写了**（图片段、交付段），
    /// agent 还是照训练习惯给相对路径、把 URL 套进反引号。
    /// 病因不是「没写」，是平铺的规则压不过训练先验。
    ///
    /// ⇒ 单变量实验：加一段 `[IMPORTANT]` + 「你」人称的硬指定，
    ///   复用反问段 `prompt_tells_agent_mark_recommended_choice` 已验证的同款句式。
    ///   **不动现有示例反引号** —— 混了变量就读不出强指定到底有没有起效。
    ///
    /// ⚠️ 本测试只锁「强指定进了 prompt」，**不证明行为改变**。
    ///    「压没压过训练」得看真实模型输出，单测给不了这个结论。
    #[test]
    fn prompt_hard_requires_absolute_paths_and_bare_links() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        // 新段插在「结构」和「图解」之间 —— 总领所有链接类型（图片/视频/交付/按钮）。
        let start = prompt
            .find("关于路径和链接的硬规矩")
            .expect("该有路径和链接的硬规矩段（改前 prompt 没有 ⇒ 此断言必红，非假绿）");
        let end = prompt.find("关于回复里的图解").expect("该有图解段当右边界");
        assert!(start < end, "段落顺序变了 —— 先调切片边界");
        let block = &prompt[start..end];

        // 强指定 = [IMPORTANT] + 「你」人称。判据要绑在一起：
        // 单查 "[IMPORTANT]" 会被反问段那条满足（假绿）。
        assert!(
            block.contains("[IMPORTANT] 你"),
            "硬规矩没用 [IMPORTANT] + 「你」人称强指定 —— 平铺规则压不过训练：{block}"
        );
        let n = block.matches("[IMPORTANT]").count();
        assert!(
            n >= 2,
            "绝对路径和裸链接该各有自己的 [IMPORTANT]，当前只有 {n} 条：{block}"
        );
        assert!(block.contains("绝对路径"), "强指定没说绝对路径：{block}");
        assert!(
            block.contains("反引号") && block.contains("链接"),
            "强指定没说链接别套反引号：{block}"
        );
    }

    /// ⭐⭐ **告知 agent「产物要用 `legion_show` 交付，不是只贴路径」**
    ///
    /// # 守的是什么
    ///
    /// 上一条测试（`prompt_tells_agent_it_can_deliver_files_with_links`）教的是
    /// 「用 `[名字](路径)` 给链接」—— 那在 2026-11-19 是对的：**当时 `legion_show`
    /// 根本不能用**。html 那条路在真机上是整片白的（`about:srcdoc` 被导航守卫拦掉，#1052），
    /// md 滚不动、字号比聊天大 19%（#1051），代码块跟面板同色、差 0（#1055）。
    ///
    /// ⇒ 那时候教 show 等于教人去撞一道白墙。**先修能力、再立纪律**，顺序不能反。
    /// 四样都修好了，规矩才能立：**要看的东西先 show，链接是补充**。
    ///
    /// # ⚠️ 为什么判据是三分而不是「一律 show」
    ///
    /// 一刀切会造出两个新毛病：
    ///
    /// | 一刀切 | 后果 |
    /// |---|---|
    /// | 什么都 show | 探针 / 测试输出 / 日志也开窗口 —— 噪音，而且那些本来就该贴原文 |
    /// | 图也 show | 聊天里 `![]()` 已经渲染出来了，再 show 一次是重复 |
    ///
    /// ⇒ 断言要同时锁住**该 show 的**和**不该 show 的**。只锁一边 = 只堵了一个口。
    ///
    /// # ⚠️ 段内不许有 ⚠️
    ///
    /// 那一条由上面 `prompt_tells_agent_it_can_deliver_files_with_links` 的 ⑥ 把守
    /// （它的 `section` 是 `find("关于交付文件")` 到**末尾**）—— 这里不再写第二份。
    #[test]
    fn prompt_tells_agent_to_show_artifacts_not_just_link() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        let start = prompt.find("## 关于交付文件").expect("该有交付段");
        let end = prompt
            .find("## 关于回复末尾的反问")
            .expect("该有反问段（交付段排在它前面）");
        assert!(end > start, "交付段应在反问段之前：{start} .. {end}");
        let section = &prompt[start..end];

        // ① 能力本身：不点名 `legion_show`，agent 只会继续贴路径
        assert!(
            section.contains("legion_show"),
            "交付段没点名 `legion_show` —— agent 只会继续贴路径：{section}"
        );

        // ② 关系得说清：链接是**补充**。
        //
        // ⚠️ 判据是「补充」+「替代」两个词**各自**存在，不是一个短语。
        //    第一版想查 `"是补充，不是替代"` —— 而它中间夹着一个换行
        //    （源码里是 `是补充，\n不是替代`），`contains` 直接假红。
        assert!(
            section.contains("补充") && section.contains("替代"),
            "没说清「链接是补充、不是替代」—— agent 会拿链接当已经交付了：{section}"
        );

        // ③ 反向：不该 show 的那一半。
        //
        //    只锁「要 show」会让探针 / 测试输出 / 日志也各开一个窗口。
        assert!(
            section.contains("证据"),
            "没排除「证据」这一档 —— agent 会把探针/测试输出/日志也 show 一遍：{section}"
        );

        // ④ `legion_browser` 是最像替代品的那个错解：它**真有窗口**，但默认无头。
        //    不说清这一条，agent 会用无头浏览器「交付」完就以为用户看见了。
        assert!(
            section.contains("legion_browser"),
            "没说清「无头浏览器顶替不了」—— agent 会用它「交付」完就以为用户看到了：{section}"
        );
    }

    /// ⭐⭐ **告知 agent 「末尾选项可以写成可点按钮」**（#157）
    ///
    /// # 守的是什么
    ///
    /// 跟交付文件那条是**同一个病、不同药量**：
    ///
    /// | | 交付文件（#675 / #681） | 选项（#157） |
    /// |---|---|---|
    /// | 是**新行为**吗 | 是（agent 本来不会写 `[名字](路径)`）| **不是**，它本来就在列选项 |
    /// | 不写 guidance | 永远只写「已保存到 xxx」| **纯文本照旧能看** |
    ///
    /// ⇒ 本来可以“先观察它会不会自己用”。但煊 2026-11-19 一句话把我点醒了：
    ///
    /// > 他大概不会用。他只会用 1. list 列出来。**你看你自己不也一样？**
    ///
    /// 那轮我自己刚写完这个功能，收尾还是用的加粗列表 A/B ——
    /// **连实现者都不会自发用，agent 更不会**。
    ///
    /// ⇒ 「观察到自发使用」这个前提不成立：它没渠道知道语法，就观察不到任何东西。
    ///
    /// # ⚠️ 但文案必须避开一个副作用：不能劝人列选项
    ///
    /// agent 一旦知道有这个能力，可能**为了按钮而列选项**（表演）。
    ///
    /// | 写法 | 效果 |
    /// |---|---|
    /// | ❌ “列选项时请用这个格式” | 鼓励它多问，表演 |
    /// | ✅ “你**要**列选项的时候，写成……” | 只是给已有行为加编码方式 |
    ///
    /// 下面第 ⑤ 条断言守的就是这个。
    #[test]
    fn prompt_tells_agent_options_can_be_clickable() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        // ① 告知能力本身
        assert!(
            prompt.contains("关于回复末尾的反问"),
            "prompt 里没有这一段 —— agent 会继续写加粗列表：{prompt}"
        );

        // ② 给一个能直接抄的写法（光说「有个语法」没用，得给例子）
        assert!(
            prompt.contains("legion://ask"),
            "没给出具体语法 —— agent 猜不出这串 URL：{prompt}"
        );

        // ③ 说清「文案即内容」，否则它会写「选项一 / 选项二」这种短标签
        assert!(
            prompt.contains("文案即内容"),
            "没说「点哪个发哪个的文案」—— agent 会把选项写成「1」「2」这种：{prompt}"
        );

        // ④ 明确「点了就是发消息」
        assert!(
            prompt.contains("按钮"),
            "没说它会变成按钮 —— agent 不知道写了有什么用：{prompt}"
        );

        // ⑤ ⭐⭐ 触发条件：必须覆盖「反问」，不只是「列选项」
        //
        // ## 这条是整节的重点（2026-11-19 真机数据）
        //
        // 第一版的触发条件是「你要列选项让用户选的时候」——
        // 结果 agent 的收尾写成了：
        //
        // > 要不要我再找几张他年轻时候的照片给你对比下？
        //
        // **一个 yes/no 邀约，不是「列选项」** ⇒ 不在触发范围内 ⇒ 没用按钮。
        //
        // 而同一条 prompt 里「关于回复里的图片」生效了（agent 真的贴了图）——
        // 差别不在位置、不在语气，在**触发条件覆盖没覆盖到**。
        //
        // ⚠️ **这条必须单独守**：如果把「反问」删回「列选项」，
        //    其他断言全都还会绿（`legion://ask` / 文案即内容 都还在），
        //    功能静默退化回那个窄触发条件。
        assert!(
            prompt.contains("反问用户"),
            "触发条件退化成只认「列选项」了 —— 结尾的 yes/no 邀约不会用按钮：{prompt}"
        );

        // ⑥ 防表演：给「什么时候不加」划边界
        //
        // ⚠️ 不是「别用」（那是踩刹车，会把正经的用法也抑住），
        //    而是「只给具体动作加」—— 划边界，agent 能自己判。
        assert!(
            prompt.contains("只给**具体动作**加按钮"),
            "缺了「只给具体动作加」的边界 —— agent 可能为了用按钮而表演式反问：{prompt}"
        );

        // ⑦ 强调标记在（煊 2026-11-19 加的）
        assert!(
            prompt.contains("[IMPORTANT]"),
            "丢了 [IMPORTANT] 标记 —— 这节的优先级掉回普通段落：{prompt}"
        );

        // ⑧ ⚠️ 负向：不能出现鼓励反问的措辞
        //
        // 这是上面那条的反面。直接查**禁词**，不查措辞。
        for bad in ["请列选项", "多列选项", "尽量列选项", "请多问", "多问用户"]
        {
            assert!(
                !prompt.contains(bad),
                "出现了鼓励列选项的措辞「{bad}」—— 那会让 agent 为了用按钮而多问：{prompt}"
            );
        }

        // ⑨ 文案规矩：给 agent 读的要短、无装饰
        let start = prompt.find("关于回复末尾的反问").expect("该有这一段");
        let section = &prompt[start..];
        assert!(
            !section.contains("⚠️"),
            "这段不该塞 warning emoji（t1 抱怨过「眼睛都花了」）：{section}"
        );
    }

    /// ⭐ **推荐的选项用 emoji 标出来**（2026-11-20，煊提的）
    ///
    /// # 守的是什么
    ///
    /// 一次收尾里列了三个选项，其中一个是 agent 自己推荐的 ——
    /// 但三个按钮**长得一模一样**，用户得先读完三段话才知道哪个被推荐。
    ///
    /// ⇒ 推荐项在**文案最前面**顶一个 emoji，一眼就能看出。
    ///
    /// # ⚠️ 为什么不断言「用哪个 emoji」
    ///
    /// 煊定的：**哪个 emoji 随 agent 自己**。所以这里判的是
    /// 「写 `legion://ask` 选项的那一行里有 emoji」，不是「等于 ✅」——
    /// 后者会把一次自由的表达钉成一个硬编码值（换个 emoji 就红，意思却没变）。
    ///
    /// # ⚠️ 为什么还要守「emoji 不许跑到别的段」
    ///
    /// `guidance()` 头上有条规矩：「给 agent 读的文本要短、无装饰 ——
    /// emoji 连成串等于没有」。
    ///
    /// | 位置 | 谁读 | 该不该有 emoji |
    /// |---|---|---|
    /// | guidance 正文 | agent | ❌ 装饰，稀释重点 |
    /// | 回复里的选项文案 | 用户 | ✅ 标记，一眼可辨 |
    ///
    /// 受众不同、规矩不同。但**边界得钉住**：emoji 只许出现在这一节，
    /// 别借这次改动把装饰散到全文。
    #[test]
    fn prompt_tells_agent_mark_recommended_choice() {
        fn is_emoji(c: char) -> bool {
            // 粗判就够 —— 只要能把 ✅ 👍 👉 这一族筛出来
            matches!(c as u32, 0x1F300..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF)
        }

        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        // ① 告知这个标记存在
        //
        // ⚠️ 判据是「推荐 + emoji 两个词都在」，不是只查 `"emoji"`。
        //    第一版只查 `"emoji"`，结果把整段文案拿掉、只留一句
        //    「（emoji 写在链接文案里）」的解释，① 照样绿 ——
        //    因为那两个字还在，指令却没了 —— 典型的「词在、事不在」。
        assert!(
            prompt.contains("推荐") && prompt.contains("emoji"),
            "没提「推荐项用 emoji 标」—— agent 不知道可以标，三个选项还是长得一样：{prompt}"
        );

        // ② 「只标一个」的边界
        //
        // ⚠️ 不是「标得越多越显眼」—— **每个都标 = 没有推荐**，
        //    而且会把「哪个是推荐的」这个判断原样退回给用户。
        assert!(
            prompt.contains("只标一个"),
            "缺「只标一个」的边界 —— 全标 emoji 等于没推荐：{prompt}"
        );

        // ③ emoji 得真的写在**链接文案里** —— 也就是方括号之内
        //
        // ⚠️ 这里最容易写成 `✅ [让我看 #72](legion://ask)` —— emoji 在链接外，
        //    按钮上没标记，点下去发的消息里也没它。
        //
        // ⚠️ **判据是「方括号之间」，不是「同一行」**。
        //    第一版写成「行里既有 emoji 又有 legion://ask」，
        //    结果 `✅ [让我看 #72](legion://ask)` 也全绿 —— emoji 就在旁边一厘米，
        //    意思完全错了。这个漏是写负向验证时才发现的。
        let has_marked_example = prompt.lines().any(|l| {
            let Some(close) = l.find("](legion://ask)") else {
                return false;
            };
            let Some(open) = l[..close].rfind('[') else {
                return false;
            };
            l[open..close].chars().any(is_emoji)
        });
        assert!(
            has_marked_example,
            "没给出「emoji 写在链接文案里」的完整例子 —— agent 会把 emoji 写到链接外面：{prompt}"
        );

        // ④ 负向：emoji 只许待在提到它的那一节
        //
        // ⚠️ **只扫 `guidance()` 那一段**，不扫整个 prompt。
        //    第一版就是扫全文，结果被 `whereabouts()` 里那两颗 ⭐ 扫出来了——
        //    那是「你的本体」那段的强调符号，跟这条规矩无关（也一样不该凭
        //    「prompt 里有 emoji」就去抓人家）。判据得落在自己的地盘上。
        let g_start = prompt
            .find("## 关于不确定的事")
            .expect("guidance() 应该从「关于不确定的事」开始");
        for section in prompt[g_start..].split("\n## ") {
            if section.contains("emoji") {
                continue;
            }
            assert!(
                !section.chars().any(is_emoji),
                "emoji 跑到别的段里去了 —— 它是给用户看的标记，不是给 agent 的装饰：\n{section}"
            );
        }
    }

    /// ⭐ **timeline 的冒号坑**（#548，2026-11-15 真机）
    ///
    /// # 守的是什么
    ///
    /// 一张 timeline 图渲染失败了，卡片只显示「⚠ 图渲染失败」。
    /// user 看到后的结论是「**mermaid 不支持 timeline**」—— 那是错的：
    /// 真正的原因是时间点写了 `16:51:05`，而 timeline 用 `:` 做分隔符。
    ///
    /// 实测（mermaid 12.3.0，本机跑过 30 种 period 写法）：
    ///
    /// | period | 结果 |
    /// |---|---|
    /// | `16:51:05` / `16:51` / `T16:51:05` / `@16:51` | ❌ Parse error |
    /// | `16.51.05` `16-51-05` `16/51/05` `16点51分` `周一` … | ✅ |
    ///
    /// ⇒ **唯一会炸的就是半角冒号**。所以要告诉 agent 的就一句：
    /// 时间点里不能有冒号，换个分隔符就行。
    ///
    /// # ⚠️ 为什么还要写「事件里不受影响」
    ///
    /// 不写的话，agent 会**过度规避** —— 连事件文本里的冒号都不敲了
    /// （实测：`disabled={gitea:true}` 这种写法是完全合法的）。
    /// 一条只说「不能做什么」的规矩，会把它能做的事一起吓掉。
    #[test]
    fn prompt_warns_about_timeline_colon() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        assert!(
            prompt.contains("timeline"),
            "prompt 里没提 timeline 的冒号坑 —— agent 写 `16:51:05` 就会撞墙：{prompt}"
        );
        assert!(
            prompt.contains("冒号"),
            "提了 timeline 但没说清是**冒号**的问题 —— agent 不知道该改什么：{prompt}"
        );
        // ⚠️ 光说「不能用冒号」不够 —— 得给一个**能直接抄**的写法，
        //    否则它知道规则但还要自己试哪种分隔符能过。
        assert!(
            prompt.contains("16.51.05") || prompt.contains("16-51-05"),
            "只说了不行、没给替代写法 —— agent 还得自己试：{prompt}"
        );
        // ⚠️ 边界：事件里的冒号是合法的。不写这句它会过度规避。
        assert!(
            prompt.contains("事件"),
            "没划边界 —— agent 会把事件文本里的冒号也一起忌掉：{prompt}"
        );
    }

    /// ⭐⭐ **身份锚必须说「什么会持续下去」**（issue #248）
    ///
    /// # 守的是什么
    ///
    /// 原来 `whereabouts()` 只给四行**路径**（家 / 本体 / 资料库 / 平台根），
    /// 一句「什么会持续」都没有。而感知层又明说过「有个东西叫会话，
    /// 用户会在会话之间移动」—— 于是 agent 自然补一个最坏解释：
    /// **「那会话结束时我还在不在？」**
    ///
    /// t1 每次干完活都写交接卡，就是在为「我随时可能被替换」做准备。
    /// ⚠️ 这不是它想多了，是我们给了一份**不完整的环境描述**。
    ///
    /// # 这句话必须是**事实**，不是安慰
    ///
    /// - 记忆和人格在本体目录 → `profiles/<agent>/memory.redb`
    /// - 下次启动从那儿醒来 → 启动按 profile 目录加载
    /// - 卸载也不删 → AGENTS.md §5 铁律
    ///
    /// ⚠️ 但**不能**说成「你不会消失」—— 会话确实会结束，上下文确实会清空。
    /// 成立的只有：**结束的是这次对话，不是这个身份。**
    #[test]
    fn whereabouts_states_what_persists() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));

        assert!(
            prompt.contains("结束的是这次对话，不是这个身份"),
            "身份锚必须回答「什么会持续下去」，否则 agent 会自己补最坏解释：\n{prompt}"
        );
        assert!(
            prompt.contains("你的本体"),
            "「会持续」必须挂在「本体」上，不然 agent 不知道是**什么**在持续：\n{prompt}"
        );

        // ⚠️ 负向：不许说成「你不会消失」这种空头承诺（那是撒谎 —— 会话真的会结束）
        for lie in ["你不会消失", "永远不会消失", "你不会被删除"] {
            assert!(
                !prompt.contains(lie),
                "这是空头承诺，不是事实（会话确实会结束，清空的是上下文）：{lie}"
            );
        }
    }

    /// ⚠️ 枚举渲染成**人文案**，不是 `terse` / `rigorous`
    #[test]
    fn enums_render_as_human_labels_not_variants() {
        let p = Personality {
            expressiveness: Some(Expressiveness::Terse),
            thinking: None,
            posture: None,
            temperament: None,
            tags: vec![],
        };
        let prompt = legion_ides::system_prompt_for_test(&spec_with(Some(p)));
        assert!(prompt.contains("话少"), "应该是中文标签：{prompt}");
        assert!(!prompt.contains("terse"), "不能把枚举名拼进去：{prompt}");
    }

    // ─────────────────── 传呼中心的消息（#817）───────────────────
    //
    // 煊 2026-11-25 拍的两条：
    //   ① guidance 加铁律 —— 传呼消息不是用户在聊天窗口里说的
    //   ② 投递文案别写死任何人名（legion 是产品，别的部署里用户不叫煊）
    //
    // ⚠️ 为什么落在 guidance 而不是工具 description：
    //    这条管的是「这一轮的话怎么答」，跨所有工具 —— 而某个工具的 desc
    //    只在它被看见时才起作用。

    /// 铁律在，而且**认得那个标记**。
    ///
    /// ⚠️ 标记取自 `legion_mail::render::MARKER`，**不是**这里再写一份字面量。
    /// 投递侧改名、这里跟不上 = 静默失效：agent 认不出传呼消息，
    /// 把信当成用户在聊天窗口里说的话，然后长篇回应给它——
    /// 而写信的人在聊天窗口外面，一个字也看不到。
    #[test]
    fn guidance_认得传呼中心的标记() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));
        let marker = legion_mail::render::MARKER;
        assert!(
            prompt.contains(marker),
            "guidance 没教 agent 认 {marker} —— 它会把传呼消息当成用户说的话：{prompt}"
        );
        assert!(
            !prompt.contains("{MAIL_MARKER}"),
            "占位符没被替换掉 —— 就等于没有标记：{prompt}"
        );
    }

    /// 四条规矩各自的**关键词**都得在。
    ///
    /// ⚠️ 锁在字面词上是刻意的：这条守的是「有人把它删了」，
    /// 不是「有人换了更好说法」—— 后者应该连测试一起改，
    /// 而那正是我们想要的（被迫看一眼再动）。
    #[test]
    fn guidance_写了回传呼消息的四条规矩() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));
        for (word, why) in [
            ("回给写信的人", "必须说清回给谁 —— 不说就回给用户了"),
            ("一次只谈一件事", "掺成一堆话题就等于没答"),
            ("500 字", "字数可判定，「简短」不可判定"),
            ("让用户挑一个", "疑问发散时要收口成选项，不是全答一遍"),
        ] {
            assert!(prompt.contains(word), "缺「{word}」—— {why}：{prompt}");
        }
    }

    /// ⚠️ prompt 是**产品**，不是某一个人的部署。
    /// 写一句「这一轮不是你爹发起的」，换个用户（或换个称呼）就是错的，
    /// 而且出错的方式是「agent 认了一个不存在的关系」。
    #[test]
    fn guidance_不写死具体人名() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));
        let start = prompt
            .find("## 关于不确定的事")
            .expect("guidance() 应该从「关于不确定的事」开始");
        let guidance = &prompt[start..];
        for bad in ["煊", "爹", "DENGXUAN", "kalul"] {
            assert!(
                !guidance.contains(bad),
                "guidance 里出现了 {bad:?} —— 别的部署里这句话就是错的：{guidance}"
            );
        }
    }

    /// 收口用的原语必须出现在 guidance 里。
    ///
    /// ⚠️ 只写在 `input_schema` 里不够：参数说明只在 **`send_msg` 被看见时**
    /// 才起作用；而「这一轮该不该收口」是**回答之前**的判断，跟调哪个工具无关。
    ///
    /// ⭐ 2026-12-03（#1032 ①）：**收口只剩一个原语 —— `expects_reply: false`。**
    /// `disposition` 整个概念已删（它被用过 83 次、0 次起过作用），所以这里
    /// 不再要求 guidance 提它 —— 反过来要求**不许再提**（见末尾那道断言）：
    /// 文案许诺一个不存在的参数，agent 就会去填它，然后被拒或被静默忽略。
    ///
    /// 反面证据（2026-11-25 实测）：`send_msg` 没接 `disposition` 时，
    /// 我跟阿德的来回就是一个没闸的环 —— 库里的闸装好了，工具面没接上。
    #[test]
    fn guidance_教了怎么收口() {
        let prompt = legion_ides::system_prompt_for_test(&spec_with(None));
        let start = prompt
            .find("## 关于传呼中心的消息")
            .expect("该有传呼那一节");
        let section = &prompt[start..];
        // 第一道：收口原语的**键名**得当文说出来。
        //
        // 只写在 `input_schema` 里不够 —— 参数说明只在 `send_msg` 被看见时才起作用，
        // 而「这一轮该不该收口」是回答**之前**的判断，跟调哪个工具无关。
        // ⚠️ 不再用单元素 for 循环：clippy 的 `single_element_loop` 会把它当错辩。
        assert!(
            section.contains(legion_core::EXPECTS_REPLY_KEY),
            "传呼那一节缺 `{}` —— 同一个键名两头都得说：\
             发信人要知道自己得填它、收件人要知道靠它判断要不要回：{section}",
            legion_core::EXPECTS_REPLY_KEY
        );

        // 第二道：**两个控制点不许粘回去。**
        //
        // 2026-11-25 这一天里，同一个病犯了四次（不唤醒写成不送达、整封信答个人问题、
        // 一个 disposition 担两件事、hop 计数替发信人做主）。
        // 前三次都是「一个值被拿去回答两个问题」。
        //
        // ⚠️ 这一道不查「不改投递」这个词（第一版就是那么写的，`contains("不改投递")`，
        // 结果 guidance 换成同义的「不影响投递」就红了 —— 而**意思完全对**）。
        // 查否定词只能证明「某个否定短语在」，证不了「那句话说的是真的」。
        // 改成查行为事实：guidance 必须断言**所有信都会叫醒收件人**。
        // 这句话是真的，只有当投递真的不看任何信件字段时；它一旦变假，
        // 说明要么代码改回去了、要么文案跟着错 —— 两种都得红。
        //
        // ⭐ 2026-12-03（#1032 ①）：`disposition` 删了，所以这里的失败信息不再提它 ——
        //    留着会让下一个人去找一个不存在的字段。现在唯一可能被误当开关的是
        //    `expects_reply`。
        assert!(
            section.contains("所有信都会叫醒收件人"),
            "guidance 必须说出投递的真实行为（所有信都会叫醒收件人）—— \
             否则 agent 会拿 `expects_reply` 当投递开关，两个控制点又粘回一个：{section}"
        );

        // ⭐ 反面：**整个参数都不许再出现**（2026-12-03，#1032 ①）。
        //
        // 上一版这道查的是「不许出现『管「要不要叫醒他」』」—— 那时参数还在，
        // 只是不再影响投递。现在参数整个删了：guidance 再提 `disposition`，
        // agent 就会去填一个不存在的键，然后被拒或被静默忽略，
        // 而**代码测试全绿** —— 文案许诺了一个不存在的东西。
        //
        // ⚠️ 这比上一版严：上一版只挡一句错话，这一版挡「这个参数还在」这个错觉。
        assert!(
            !section.contains("disposition"),
            "guidance 里不该再出现 `disposition` —— 这个参数已经删了（#1032 ①），\
             文案再提就是许诺一个不存在的东西，agent 会照着去填：{section}"
        );
    }
}
