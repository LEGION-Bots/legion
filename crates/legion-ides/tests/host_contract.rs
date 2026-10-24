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

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use legion_core::domain::agent::{AgentEvent as LegionEvent, AgentSpec};
use legion_core::{AgentEventSink, AgentHost};

use legion_ides::IdesAgentHost;

// ============ 工具 ============

/// 记下「收到事件」的时刻 —— 用来验流式是不是**真的实时**。
#[derive(Default)]
struct TimingSink {
    /// (收到时刻, 事件)
    hits: Mutex<Vec<(Instant, LegionEvent)>>,
}

impl AgentEventSink for TimingSink {
    fn emit(&mut self, event: LegionEvent) {
        self.hits.lock().unwrap().push((Instant::now(), event));
    }
}

impl TimingSink {
    fn deltas(&self) -> Vec<(Instant, String)> {
        self.hits
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(t, e)| match e {
                LegionEvent::Delta { text } => Some((*t, text.clone())),
                _ => None,
            })
            .collect()
    }
}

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
    AgentSpec {
        id: id.into(),
        home: home.clone(),
        config: home.join("config.toml"),
        workbenches: vec![],
        platform_tools: vec![],
    }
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
    let a = host
        .create(&spec_at(dir.path(), "alice"))
        .expect("create alice");
    let b = host
        .create(&spec_at(dir.path(), "bob"))
        .expect("create bob");

    // ⚠️ 这里关键是「各自第一轮」—— 如果 turn_id 是全局唯一，这条测不出问题；
    //    正因为它是实例内自增，两个 agent 的第一轮 turn_id **都是 1**。
    let mut s1 = TimingSink::default();
    let mut s2 = TimingSink::default();

    // FakeLlm 空剧本 ⇒ 回复为空，但 turn_id 仍然会被分配
    let r1 = host.run(&a, "第一问", &mut s1).expect("alice run");
    let r2 = host.run(&b, "第一问", &mut s2).expect("bob run");

    assert_ne!(
        r1.message_id, r2.message_id,
        "两个 agent 的第一轮撞了 message_id（都变成 {:?}）—— \
         turn_id 是实例内自增的，必须拼上 agent id 才能当唯一 key",
        r1.message_id
    );
    // 明确断言前缀，让失败信息自解释
    assert!(r1.message_id.starts_with("alice-"));
    assert!(r2.message_id.starts_with("bob-"));
}

/// 同一个 agent 连跑两轮，turn_id 应当自增（不是每轮都从 1 开始）。
#[test]
fn turn_id_increments_within_one_agent() {
    let dir = tempfile::tempdir().unwrap();
    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(script(4, "嗯") as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");
    let h = host.create(&spec_at(dir.path(), "carol")).expect("create");

    let mut s1 = TimingSink::default();
    let mut s2 = TimingSink::default();
    let r1 = host.run(&h, "一", &mut s1).expect("run 1");
    let r2 = host.run(&h, "二", &mut s2).expect("run 2");

    assert_ne!(
        r1.message_id, r2.message_id,
        "同一 agent 两轮的 id 不该相同"
    );
    let n1: u64 = r1.message_id.rsplit('-').next().unwrap().parse().unwrap();
    let n2: u64 = r2.message_id.rsplit('-').next().unwrap().parse().unwrap();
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

    let h = host.create(&spec_at(dir.path(), "paced")).expect("create");
    let mut sink = TimingSink::default();
    let t0 = Instant::now();
    let reply = host.run(&h, "慢慢说", &mut sink).expect("run");
    let total = t0.elapsed();

    let deltas = sink.deltas();
    assert_eq!(
        deltas.len(),
        N_CHUNKS,
        "应当收到 {N_CHUNKS} 段增量，实际 {} 段: {:?}",
        deltas.len(),
        deltas.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>()
    );

    // ① 第一段必须在**整轮结束之前很早就到**（不是最后一刻一起到）
    let first_at = deltas[0].0.duration_since(t0);
    assert!(
        first_at < total / 2,
        "第一段增量来得太晚（{first_at:?}，整轮 {total:?}）—— \
         说明增量被攒到快结束才一起送，UI 会「憋一下然后整段蹦出来」"
    );

    // ② 段与段之间应当有明显间隔（不是同一瞬间全到）
    let span = deltas.last().unwrap().0.duration_since(deltas[0].0);
    assert!(
        span >= Duration::from_millis(GAP_MS * 2),
        "所有增量挤在 {span:?} 内到达 —— 中间那段等待被吞掉了，说明是批量送不是逐条送"
    );

    assert_eq!(reply.text, "一二三四");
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

    let h = host
        .create(&spec_at(dir.path(), "overlap"))
        .expect("create");
    let mut sink = TimingSink::default();
    let reply = host.run(&h, "hi", &mut sink).expect("run");

    let joined: String = sink.deltas().iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(
        joined, reply.text,
        "增量拼起来 ({joined:?}) 应当**恰好等于**终态 ({:?})。\
         不等的话前端要么少字，要么字画两遍",
        reply.text
    );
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

    host.create(&spec_at(dir.path(), "roles")).expect("create");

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
    let mk = |id: &str| AgentSpec {
        id: id.into(),
        home: shared_home.clone(),
        config: shared_home.join("config.toml"),
        workbenches: vec![],
        platform_tools: vec![],
    };

    let host = IdesAgentHost::with_llm_factory(|_spec, _role| {
        Ok(Arc::new(ides_core::FakeLlm::new(vec![])) as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");

    host.create(&mk("first")).expect("第一个应当成功");

    let err = host
        .create(&mk("second"))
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
    const N: usize = 3;

    let host = Arc::new(
        IdesAgentHost::with_llm_factory(|_spec, _role| {
            Ok(Arc::new(PacedLlm {
                chunks: vec!["a", "b", "c"],
                gap: Duration::from_millis(GAP_MS),
            }) as Arc<dyn ides_core::LlmClient>)
        })
        .expect("建 host"),
    );

    let ha = host
        .create(&spec_at(dir.path(), "left"))
        .expect("create left");
    let hb = host
        .create(&spec_at(dir.path(), "right"))
        .expect("create right");

    let t0 = Instant::now();
    let mut sink_a = TimingSink::default();
    let mut sink_b = TimingSink::default();

    // 两个线程同时跑（host 是 &self，用 Arc 跨线程共享）
    let (h1, ha2) = (host.clone(), ha.clone());
    let ta = std::thread::spawn(move || {
        let mut s = TimingSink::default();
        let r = h1.run(&ha2, "左边", &mut s).expect("left run");
        (r, s.deltas().len())
    });
    let (h2, hb2) = (host.clone(), hb.clone());
    let tb = std::thread::spawn(move || {
        let mut s = TimingSink::default();
        let r = h2.run(&hb2, "右边", &mut s).expect("right run");
        (r, s.deltas().len())
    });

    let (ra, na) = ta.join().expect("left 线程");
    let (rb, nb) = tb.join().expect("right 线程");
    let elapsed = t0.elapsed();

    eprintln!("📊 并发跑两个 agent 耗时 {elapsed:?}");

    // ① 事件不串台：各自只收到自己的
    assert_eq!(na, N, "left 应当收到 {N} 段");
    assert_eq!(nb, N, "right 应当收到 {N} 段");
    assert!(ra.message_id.starts_with("left-"));
    assert!(rb.message_id.starts_with("right-"));

    // ② 真并发：串行跑要 2×N×GAP，并发应当显著更短
    let serial_lower_bound = Duration::from_millis(GAP_MS * N as u64 * 2);
    assert!(
        elapsed < serial_lower_bound,
        "两个 agent 像是串行跑的（耗时 {elapsed:?} ≥ 串行下界 {serial_lower_bound:?}）—— \
         host 里的锁或 runtime 把并发弄没了"
    );

    // 顺便消掉未用告警
    let _ = (&mut sink_a, &mut sink_b);
    let _ = AtomicUsize::new(0).fetch_add(0, Ordering::SeqCst);
}
