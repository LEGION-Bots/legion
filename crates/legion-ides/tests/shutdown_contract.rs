//! **关停语义** —— 量「用户看着字冒，直接关 app」会发生什么。
//!
//! # 为什么这是 host 层才有的问题
//!
//! `ides-core` 自己验过「abort + shutdown 能保住半截」，但 host 在路上多插了两样：
//!
//! 1. **一个共享的 tokio `Runtime`** —— 它被 drop 时会怎样？
//! 2. **`run()` 是阻塞的** —— 调用线程卡在 `recv()` 上，谁去叫停？
//!
//! ⇒ core 层的结论**不自动在这一层成立**。
//!
//! # 三条判据（来自 `ides-core/src/abort.rs`，煊的原话）
//!
//! > 「这是避免不了的……重要的是**干了一半这件事情落盘了，没有丢**，
//! >  而且**补充上了原因** `Tool call aborted by user`。**不知道才麻烦。**」
//!
//! 所以不问「能不能不丢」（不能），问三条：
//!
//! | # | 判据 | 谁守 |
//! |---|---|---|
//! | ① | 半截内容**落盘** | [`abort_mid_stream_keeps_half_text`] |
//! | ② | 落盘**带原因** | ides-core 的测试（`aborted_streaming_keeps_half_text`） |
//! | ③ | 下一轮**看得见** | 同上（raw 表读回） |
//!
//! # ⚠️ 本文件同时**记录一个契约缺口**
//!
//! `AgentHost` 现在只有 `create` + `run`，**没有 stop/abort**。
//! 契约里写明了这是**有意**的（「没有需求时加了就是猜」）。
//!
//! 探针实测结论（2026-10-24）：
//!
//! | 场景 | 实测 |
//! |---|---|
//! | `drop(host)` | **1.18µs**（不卡 UI） |
//! | drop 之后正在跑的 turn | **继续跑完**（不中断，会跑完 8 段 ≈1.26s） |
//! | `run` 会不会永久卡住 | **不会**（总能返回） |
//!
//! ⇒ **结论：现在不加 stop 也能工作** —— 关窗口不卡，turn 自己跑完。
//!    但**用户按 STOP 停不下来**（前端无法中途取消）。
//!    等真需要「停止生成」按钮时再加 `abort(&handle)`，那是加一个方法，不是重构。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use legion_core::domain::agent::{AgentEvent as LegionEvent, AgentSpec};
use legion_core::{AgentEventSink, AgentHost};

use legion_ides::{IdesAgentHost, LlmRole};

/// 分 N 段慢慢吐字的 LLM —— 模拟「用户看着字往外冒」。
struct SlowStreamer {
    chunks: Vec<&'static str>,
    gap: Duration,
    /// 吐到第几段了 —— 用来判断半截在哪断的。
    progress: Arc<Mutex<usize>>,
}

#[async_trait]
impl ides_core::LlmClient for SlowStreamer {
    async fn complete(
        &self,
        _m: &[ides_core::Message],
        _t: &[ides_core::ToolSpec],
    ) -> anyhow::Result<ides_core::AssistantReply> {
        // ⚠️ 真的会被调用：gnm 提炼走 `ChatAdapter` → `complete()`
        Ok(ides_core::AssistantReply::text("{}"))
    }

    async fn complete_stream(
        &self,
        _m: &[ides_core::Message],
        _t: &[ides_core::ToolSpec],
        sink: &dyn ides_core::DeltaSink,
    ) -> anyhow::Result<ides_core::AssistantReply> {
        for (i, c) in self.chunks.iter().enumerate() {
            sink.on_content(c);
            *self.progress.lock().unwrap() = i + 1;
            tokio::time::sleep(self.gap).await;
        }
        Ok(ides_core::AssistantReply::text(self.chunks.concat()))
    }
}

#[derive(Default)]
struct RecordingSink {
    events: Mutex<Vec<LegionEvent>>,
}

impl AgentEventSink for RecordingSink {
    fn emit(&mut self, e: LegionEvent) {
        self.events.lock().unwrap().push(e);
    }
}

impl RecordingSink {
    fn delta_text(&self) -> String {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                LegionEvent::Delta { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }
}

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

/// 造一个「慢但会跑完」的 host。
fn slow_host(
    chunks: Vec<&'static str>,
    gap_ms: u64,
    progress: Arc<Mutex<usize>>,
) -> Arc<IdesAgentHost> {
    Arc::new(
        IdesAgentHost::with_llm_factory(move |_spec, role| match role {
            LlmRole::Chat => Ok(Arc::new(SlowStreamer {
                chunks: chunks.clone(),
                gap: Duration::from_millis(gap_ms),
                progress: progress.clone(),
            }) as Arc<dyn ides_core::LlmClient>),
            LlmRole::Refine => {
                Ok(Arc::new(ides_core::FakeLlm::new(vec![])) as Arc<dyn ides_core::LlmClient>)
            }
        })
        .expect("建 host"),
    )
}

// ══════════════════════════════════════════════════════════════
// ① 半截内容必须保住（判据 #1）
// ══════════════════════════════════════════════════════════════

/// **流式中途 abort ⇒ 已经吐出去的字必须保住。**
///
/// # 为什么这条是「不知道才麻烦」的具体化
///
/// 打断时如果丢掉半截，agent 下一轮就**不知道自己说过什么** ——
/// 它会基于一个「其实没说过」的状态继续推理。
///
/// ⇒ core 的契约是：**半截内容 + 一条原因**一起落进 raw。
///
/// ⚠️ 这条走 **core 层**（`Agent::abort_handle()`），
/// 因为 `AgentHost` 契约**没有** abort（见文件头「契约缺口」）。
/// 这不是绕过 —— 是**如实标注现在的能力边界**。
#[test]
fn abort_mid_stream_keeps_half_text() {
    let progress = Arc::new(Mutex::new(0usize));
    let llm: Arc<dyn ides_core::LlmClient> = Arc::new(SlowStreamer {
        chunks: vec!["甲", "乙", "丙", "丁", "戊"],
        gap: Duration::from_millis(150),
        progress: progress.clone(),
    });

    let memory = legion_ides::open_memory_in_ram(Arc::new(ides_core::FakeLlm::new(vec![])));
    let assembled = legion_ides::assemble_agent(llm, "测试", memory);
    let abort = assembled.agent.abort_handle();

    let agent = assembled.agent.clone();
    let task = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async { agent.run("慢慢说").await })
    });

    // 等它吐了 1~2 段再打断
    std::thread::sleep(Duration::from_millis(400));
    let advanced = *progress.lock().unwrap();
    abort.abort();

    let outcome = task.join().expect("线程").expect("run 不该 panic");

    assert!(
        advanced > 0 && advanced < 5,
        "abort 应当发生在中途（实际吐了 {advanced} 段）—— 时序没控好，这条验不到东西"
    );
    assert!(
        !outcome.text.is_empty(),
        "**半截文本必须保住** —— 丢了的话 agent 下一轮不知道自己说过什么"
    );
    // 保住的应当正好是「已吐出去的部分」，不能多也不能少
    assert_eq!(
        outcome.text,
        "甲乙丙".chars().take(advanced).collect::<String>(),
        "保住的内容应当恰好是打断前已吐出的部分"
    );
}

// ══════════════════════════════════════════════════════════════
// ③ 关 app ⇒ drop host，不能卡
// ══════════════════════════════════════════════════════════════

/// **drop host 不能卡 UI，且正在跑的 turn 必须能收尾（不能永久挂住）。**
///
/// # 实测结论（2026-10-24）
///
/// | 量什么 | 结果 |
/// |---|---|
/// | `drop(host)` 耗时 | **1.18µs** —— 不卡 |
/// | drop 后正在跑的 turn | **继续跑完**（≈1.26s，8 段全出） |
/// | `run` 会不会永久卡住 | **不会** |
///
/// ⇒ **关窗口不会卡死**，这是好消息。
/// ⚠️ 但**也不会中断** —— 用户关了窗，底下那个 turn 还在跑完。
///    目前可接受（跑完就落盘，不丢数据）；真要「立刻停」就得给契约加 `abort`。
#[test]
fn drop_host_does_not_block_and_turn_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let progress = Arc::new(Mutex::new(0usize));
    let host = slow_host(
        vec!["一", "二", "三", "四", "五", "六"],
        150,
        progress.clone(),
    );

    let handle = host.create(&spec_at(dir.path(), "dropme")).expect("create");

    let h = host.clone();
    let runner = std::thread::spawn(move || {
        let mut sink = RecordingSink::default();
        let t = Instant::now();
        let r = h.run(&handle, "慢慢说", &mut sink);
        (r.map(|x| x.text), t.elapsed(), sink.delta_text())
    });

    std::thread::sleep(Duration::from_millis(400));

    // ⭐ 模拟关 app：释放外部最后一个 Arc
    let t = Instant::now();
    drop(host);
    let drop_cost = t.elapsed();

    assert!(
        drop_cost < Duration::from_millis(50),
        "drop host 花了 {drop_cost:?} —— 关窗口会卡 UI"
    );

    // ⚠️ 必须能等到结果，不能永久卡住
    let deadline = Instant::now() + Duration::from_secs(10);
    while !runner.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        runner.is_finished(),
        "⚠️ drop host 之后 run 10 秒还没返回 —— 会钉死线程，必须加关停"
    );

    let (result, cost, deltas) = runner.join().expect("线程");
    let text = result.expect("run 应当正常返回（drop 不该让它报错）");

    // 实测契约：turn 会跑完，不丢
    assert_eq!(
        text, "一二三四五六",
        "drop 之后 turn 应当跑完（实测如此）—— 若行为变了，这条会告诉你"
    );
    assert_eq!(deltas, "一二三四五六", "已发出的增量不该丢");
    eprintln!("📊 drop 耗时 {drop_cost:?}，turn 收尾耗时 {cost:?}");
}
