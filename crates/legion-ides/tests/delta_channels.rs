//! ⭐ **过渡期验证：两条 delta 通道收到的字，必须是同一批。**
//!
//! # 为什么需要这一层（2026-10-26，纯减法前后）
//!
//! legion 原来走 `DeltaSink::on_content(text)` —— **只有文本，没有归属**。
//! 于是 Emitter 里挂了两个 `Atomic` 记住「最近一次 TurnStart / IterStart」，
//! 靠**时序**给每个增量补 `turn_id` / `iter`。
//!
//! 上游补齐后（ides-core@2597000）多了 `ScopedDeltaSink`，直接把
//! `(turn_id, iter, text)` 给下来 ⇒ 那两个 `Atomic` 删掉了。
//!
//! ⚠️ **删掉之后，凭什么相信新通道没漏字？**
//!
//! 「删掉一段代码，测试还是绿的」只说明**测试没覆盖到它**，不说明它无害。
//! 所以这里把**两条通道同时装上**，跑同一轮，对比三者：
//!
//! ```text
//! ① DeltaSink（老，只记文本）        ─┐
//! ② ScopedDeltaSink（新，生产用）    ─┼─→ 三者必须一致
//! ③ Done.text（`run()` 的返回值）    ─┘
//! ```
//!
//! # 它验什么 / 不验什么（说清边界）
//!
//! | 能验 | 不能验 |
//! |---|---|
//! | 新通道**没漏字**（拼起来一样长） | 增量**到达顺序**（两条路无法可靠对比时刻） |
//! | 两条通道收到的**内容一致** | 「两份都对」（如果上游本身就少发了） |
//! | 分片边界不影响结果 | 真实网络下的时序（这里用 FakeStreamingLlm） |
//!
//! ⇒ 它守的是「**新通道没坏**」，不是「内容对」。
//!   「内容对」由 ③ `Done.text` 兜底 —— 那也是 core 的承诺：
//!   **增量是通知不是事实，完整内容永远以 `Done` 为准。**
//!
//! # 用 FakeStreamingLlm 而不是真 LLM
//!
//! 因为这里要验的是**通道**，不是模型。真 LLM 每次吐的字不一样，
//! 反而让「分片边界」不可控 —— 而分片边界恰恰是 delta 通道唯一容易出错的地方。
//!
//! ⇒ 判据（沿用 `tests/host.rs` 的分层）：**能靠替身验的，别押在外部服务上。**

mod common;

use std::sync::{Arc, Mutex};

use ides_core::agent::ScopedDeltaSink;
use ides_core::{Agent, AssistantReply, DeltaSink, FakeStreamingLlm, LlmClient};

/// 老通道的记录器：只收文本（它拿不到归属 —— 那正是被删掉的原因）。
#[derive(Default)]
struct PlainRecorder {
    chunks: Mutex<Vec<String>>,
}

impl DeltaSink for PlainRecorder {
    fn on_content(&self, text: &str) {
        self.chunks.lock().unwrap().push(text.to_string());
    }
}

impl PlainRecorder {
    fn joined(&self) -> String {
        self.chunks.lock().unwrap().join("")
    }
    fn count(&self) -> usize {
        self.chunks.lock().unwrap().len()
    }
}

/// 新通道的记录器：收 `(turn_id, iter, text)` —— **归属是上游给的，不是猜的**。
#[derive(Default)]
struct ScopedRecorder {
    chunks: Mutex<Vec<(u64, usize, String)>>,
}

impl ScopedDeltaSink for ScopedRecorder {
    fn on_content(&self, turn_id: u64, iter: usize, text: &str) {
        self.chunks
            .lock()
            .unwrap()
            .push((turn_id, iter, text.to_string()));
    }
}

impl ScopedRecorder {
    fn joined(&self) -> String {
        self.chunks
            .lock()
            .unwrap()
            .iter()
            .map(|(_, _, t)| t.as_str())
            .collect()
    }
    fn links(&self) -> Vec<(u64, usize)> {
        self.chunks
            .lock()
            .unwrap()
            .iter()
            .map(|(t, i, _)| (*t, *i))
            .collect()
    }
}

/// ⭐⭐ **两条通道 + `Done` 三者一致**。
///
/// 分片粒度设成 1（逐字），这样片数最多、边界最容易露问题。
#[test]
fn both_delta_channels_receive_the_same_text() {
    // 刻意带标点和空格 —— 分片可能切在奇怪的地方
    const TEXT: &str = "第一句。第二句，带逗号；第三句有空格 和 emoji 🙂";

    let llm: Arc<dyn LlmClient> =
        Arc::new(FakeStreamingLlm::new(vec![AssistantReply::text(TEXT)]).with_chunk_size(1));

    let plain = Arc::new(PlainRecorder::default());
    let scoped = Arc::new(ScopedRecorder::default());

    // ⚠️ **两条都装** —— 这正是过渡期验证的意义：
    //    如果只装新的，就没人能告诉你「旧的那条会收到什么」。
    let agent = Agent::new(llm, "测试")
        .with_delta_sink(plain.clone())
        .with_scoped_delta_sink(scoped.clone());

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let outcome = rt
        .block_on(async { agent.run("说点什么").await })
        .expect("run");

    // ── ① 老通道：收到了东西，而且拼起来对 ──
    assert!(
        plain.count() > 0,
        "老通道一段都没收到 —— TeeSink 只透传了一边（这个坑踩过）"
    );
    assert_eq!(plain.joined(), TEXT, "老通道拼出来的文本不对");

    // ── ② 新通道：也一样 ──
    assert!(
        !scoped.links().is_empty(),
        "新通道一段都没收到 —— 装配漏了 `with_scoped_delta_sink`"
    );
    assert_eq!(scoped.joined(), TEXT, "新通道拼出来的文本不对");

    // ── ③ 三者必须一致（`Done` 是**事实**，增量的目的是跟它对上）──
    assert_eq!(
        plain.joined(),
        scoped.joined(),
        "两条 delta 通道收到的字**不一致** —— 这是最危险的一种，\n\
         因为前端只看新的那条，而没人知道旧的那条收到了别的"
    );
    assert_eq!(
        scoped.joined(),
        outcome.text,
        "增量拼起来跟 `Done.text` 不一致 ——\n\
         ⚠️ 差一点都算 bug：前端看到的是增量，落库的是 Done"
    );

    // ── ④ 归属：一条流只能属于一个 turn、一个 iter ──
    let links = scoped.links();
    let turns: std::collections::BTreeSet<u64> = links.iter().map(|(t, _)| *t).collect();
    let iters: std::collections::BTreeSet<usize> = links.iter().map(|(_, i)| *i).collect();
    assert_eq!(
        turns.len(),
        1,
        "一条流里出现了多个 turn_id {turns:?} —— 归属是编的"
    );
    assert_eq!(
        iters.len(),
        1,
        "一条流里出现了多个 iter {iters:?} —— 这条流不该跨 iter"
    );
    assert!(
        iters.iter().all(|i| *i >= 1),
        "iter 必须 1-based（上游 `IterStart.iter` 的约定），实际 {iters:?}"
    );
}
