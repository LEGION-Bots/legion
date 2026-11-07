//! 测试共用的「事件记录器」。
//!
//! # ⚠️ 为什么需要它
//!
//! 2026-10-24 改成事件驱动后，`AgentHost::submit` **立刻返回**，不再有返回值。
//! 测试要「等这一轮跑完」该怎么办？
//!
//! **在测试侧等** —— 用一个 sink 收事件，收到 `Done`/`Error` 就放行。
//!
//! ⚠️ 这个等待是**测试的需要**，不是生产代码的需要：
//! 前端不需要等（它是事件驱动的），生产路径上**一条阻塞都不要有**。
//! 所以这个 helper 只活在 `tests/`，不进 `src/`。

// ⚠️ 这是测试 helper 库：不同 test binary 各用一部分子集，
//    逐个 `#[allow(dead_code)]` 太啰嗦，整库放行。
#![allow(dead_code)]

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use legion_core::domain::agent::AgentEvent;
use legion_core::AgentEventSink;

/// 收事件 + 在终态（`Done` / `Error`）时放行等待者。
pub struct Recorder {
    /// (收到时刻, 事件) —— 时刻是给「验流式实时性」用的
    events: Mutex<Vec<(Instant, AgentEvent)>>,
    /// 已经收到几个终态（`Done` / `Error`）
    ends: Mutex<usize>,
    /// 终态变化时唤醒等待者
    cv: Condvar,
}

impl Recorder {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            events: Mutex::new(Vec::new()),
            ends: Mutex::new(0),
            cv: Condvar::new(),
        })
    }

    /// 等**第 1 个**终态。`true` = 等到了，`false` = 超时。
    pub fn wait(&self, secs: u64) -> bool {
        self.wait_for(1, secs)
    }

    /// 等**第 n 个**终态（同一个 agent 连跑多轮时用）。
    ///
    /// ⚠️ 为什么要「第 n 个」而不是「等一次」：`create` 时装了 sink、
    /// 之后每轮都往同一个 sink 发事件 ⇒ 同一个 Recorder 会收到多个终态。
    pub fn wait_for(&self, n: usize, secs: u64) -> bool {
        let deadline = Instant::now() + Duration::from_secs(secs);
        let mut ends = self.ends.lock().unwrap_or_else(|e| e.into_inner());
        while *ends < n {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let (g, timeout) = self
                .cv
                .wait_timeout(ends, left)
                .unwrap_or_else(|e| e.into_inner());
            ends = g;
            if timeout.timed_out() && *ends < n {
                return false;
            }
        }
        true
    }

    /// 已经收到几个终态。
    #[allow(dead_code)]
    pub fn end_count(&self) -> usize {
        *self.ends.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn events(&self) -> Vec<AgentEvent> {
        self.timed_events().into_iter().map(|(_, e)| e).collect()
    }

    /// 带时刻的事件（验「增量是不是真的实时到」用）。
    pub fn timed_events(&self) -> Vec<(Instant, AgentEvent)> {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 带时刻的增量：`(到达时刻, 文本)`。
    pub fn deltas(&self) -> Vec<(Instant, String)> {
        self.timed_events()
            .into_iter()
            .filter_map(|(t, e)| match e {
                AgentEvent::Delta { text, .. } => Some((t, text)),
                _ => None,
            })
            .collect()
    }

    /// 所有 `Delta` 拼起来的文本（= 这一轮的回复正文）。
    pub fn text(&self) -> String {
        self.events()
            .iter()
            .filter_map(|e| match e {
                AgentEvent::Delta { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// 数一下收到了几段增量（断言用）。
    #[allow(dead_code)] // 不是每个测试文件都用得到
    pub fn count_delta(&self) -> usize {
        self.events()
            .iter()
            .filter(|e| matches!(e, AgentEvent::Delta { .. }))
            .count()
    }

    /// 第一个 `TurnStart` 的 `turn_id`（断言「同一轮 id 一致」用）。
    pub fn first_turn_id(&self) -> Option<String> {
        self.events().iter().find_map(|e| match e {
            AgentEvent::TurnStart { turn_id } => Some(turn_id.clone()),
            _ => None,
        })
    }

    /// 所有事件里的 `turn_id` 集合（断言「一轮只有一个 id」用）。
    ///
    /// ⚠️ 这里**故意穷举所有变体**（不用 `_ =>`）：上游加新事件时编译器会红，
    /// 逼你把新变体的 id 也纳进来。用 `_` 兜就漏了，而漏了不会报错。
    pub fn turn_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        for e in self.events() {
            let id = match &e {
                AgentEvent::TurnStart { turn_id }
                | AgentEvent::IterStart { turn_id, .. }
                | AgentEvent::Delta { turn_id, .. }
                | AgentEvent::ThinkingDelta { turn_id, .. }
                | AgentEvent::ToolCall { turn_id, .. }
                | AgentEvent::ToolResult { turn_id, .. }
                | AgentEvent::IterDone { turn_id, .. }
                | AgentEvent::Done { turn_id, .. }
                | AgentEvent::Error { turn_id, .. } => turn_id,
            };
            if !out.contains(id) {
                out.push(id.clone());
            }
        }
        out
    }

    /// 收到的 iter 编号序列（断言「iter 层真的转发出来了」用）。
    #[allow(dead_code)]
    pub fn iters(&self) -> Vec<usize> {
        self.events()
            .iter()
            .filter_map(|e| match e {
                AgentEvent::IterStart { iter, .. } => Some(*iter),
                _ => None,
            })
            .collect()
    }

    /// 每个事件都带 iter 的是哪几个（delta / thinking / tool）。
    ///
    /// 用来断言「delta 被正确标了 iter」—— 那是 Emitter 靠 `AtomicUsize` 补的，
    /// 补错了不报错，只会让前端圆点归错轮。
    #[allow(dead_code)]
    pub fn delta_iters(&self) -> Vec<usize> {
        self.events()
            .iter()
            .filter_map(|e| match e {
                AgentEvent::Delta { iter, .. } => Some(*iter),
                _ => None,
            })
            .collect()
    }

    /// 收了几个工具调用（`ToolCall` 次数）。
    pub fn count_tool_calls(&self) -> usize {
        self.events()
            .iter()
            .filter(|e| matches!(e, AgentEvent::ToolCall { .. }))
            .count()
    }
}

impl AgentEventSink for Recorder {
    fn emit(&self, ev: AgentEvent) {
        // ⚠️ 先判终态再入队：`matches!` 借的是 `&ev`
        let is_end = matches!(ev, AgentEvent::Done { .. } | AgentEvent::Error { .. });
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((Instant::now(), ev));
        if is_end {
            *self.ends.lock().unwrap_or_else(|e| e.into_inner()) += 1;
            self.cv.notify_all();
        }
    }
}

// ============================================================================
// 装配 helper —— #222 第 0 步
// ============================================================================

/// 测试用的装配入口：**只表达测试关心什么，不复述装配签名**。
///
/// # ⚠️ 为什么需要它（#222）
///
/// `assemble_*` 有 10 个位置参数，其中 6 个绝大多数测试都传 `None`：
///
/// ```ignore
/// assemble_agent_with_refresh(
///     fake_llm(), "测试用 system prompt", memory, NullSink, tmp_ws(),
///     None,   // chat_log
///     None,   // sensing
///     None,   // workbenches
///     None,   // workbench_refresh
/// )
/// ```
///
/// 于是「**装配有哪 10 个能力**」这个**实现细节**漏进了 25 个测试 ——
/// 加第 11 个参数就得改 25 处。
///
/// 这个 helper 把「装配签名」收成 **1 处**：测试只说要什么，
/// 不再复述「装配器现在支持哪些能力」。
///
/// # 用法
///
/// ```ignore
/// // 最常用：什么都不额外装
/// let assembled = agent_for_test(fake_llm(), "prompt", memory, tmp_ws()).build();
///
/// // 要落盘
/// let assembled = agent_for_test(fake_llm(), "prompt", memory, tmp_ws())
///     .chat_log(db.clone(), "t1", "testrun")
///     .build();
/// ```
///
/// # ⚠️ 判据：这里只放「测试造得出来的东西」
///
/// 别为了「覆盖所有参数」而加一堆永远没人调的 setter ——
/// 那只是把 10 个位置参数换成了 10 个方法，病没治。
/// **只有真被用到的能力才加 setter**（当前：chat_log / sensing / workbenches / events）。
pub fn agent_for_test(
    llm: Arc<dyn ides_core::LlmClient>,
    system_prompt: impl Into<String>,
    memory: Arc<ides_core::GnmMemory>,
    workspace: std::path::PathBuf,
) -> TestAgent {
    TestAgent {
        llm,
        system_prompt: system_prompt.into(),
        memory,
        // 测试默认身份：id 固定 `test-agent`（真要用别的 id 就 `.identity()` 覆盖）
        identity: test_identity(workspace),
        streaming: false,
        delta: None,
        events: None,
        chat_log: None,
        sensing: None,
        workbenches: None,
        memory_view: None,
    }
}

/// 流式装配的测试入口（多一个 `delta`）。
pub fn streaming_agent_for_test(
    llm: Arc<dyn ides_core::LlmClient>,
    system_prompt: impl Into<String>,
    memory: Arc<ides_core::GnmMemory>,
    delta: Arc<dyn ides_core::agent::ScopedDeltaSink>,
    workspace: std::path::PathBuf,
) -> TestAgent {
    TestAgent {
        llm,
        system_prompt: system_prompt.into(),
        memory,
        identity: test_identity(workspace),
        streaming: true,
        delta: Some(delta),
        events: None,
        chat_log: None,
        sensing: None,
        workbenches: None,
        memory_view: None,
    }
}

/// [`agent_for_test`] 的中间态：必填项已定，可选能力逐个加。
pub struct TestAgent {
    llm: Arc<dyn ides_core::LlmClient>,
    system_prompt: String,
    memory: Arc<ides_core::GnmMemory>,
    identity: legion_core::domain::AgentIdentity,
    streaming: bool,
    delta: Option<Arc<dyn ides_core::agent::ScopedDeltaSink>>,
    events: Option<Arc<dyn ides_core::event::EventSink>>,
    chat_log: Option<legion_ides::ChatLogTarget>,
    sensing: Option<legion_ides::assembly::SensingTarget>,
    workbenches: Option<legion_ides::workbench_tool::WorkbenchBinding>,
    /// ⭐ 记忆工具的只读视图（`None` = 不装记忆三件套）
    memory_view: Option<legion_ides::memory_view::LegionMemoryView>,
}

/// 测试用的默认身份 —— `home` 和 `workspace` 都从同一个目录派生。
///
/// ⚠️ 真 host 里 `home`（本体）和 `workspace`（家）是**两棵树**；
/// 测试不碰记忆库，所以从同一个临时目录派生足够，且**不会**污染真实用户目录。
fn test_identity(workspace: std::path::PathBuf) -> legion_core::domain::AgentIdentity {
    legion_core::domain::AgentIdentity {
        id: "test-agent".to_string(),
        home: workspace.join(".home"),
        workspace,
    }
}

impl TestAgent {
    /// 换一个身份（默认是 `test-agent`）。
    ///
    /// ⚠️ 需要它的场景很少 —— 目前只有「验 agent_id 真的到达了工具层」这类测试。
    pub fn identity(mut self, identity: legion_core::domain::AgentIdentity) -> Self {
        self.identity = identity;
        self
    }

    /// 事件出口。不设 = `NullSink`（**显式**的「我不收事件」，跟生产一致）。
    pub fn events(mut self, sink: Arc<dyn ides_core::event::EventSink>) -> Self {
        self.events = Some(sink);
        self
    }

    /// 聊天记录落盘。
    pub fn chat_log(
        mut self,
        db: Arc<legion_core::db::Db>,
        agent_id: impl Into<String>,
        run_id: impl Into<String>,
    ) -> Self {
        self.chat_log = Some(legion_ides::ChatLogTarget {
            db,
            agent_id: agent_id.into(),
            run_id: run_id.into(),
        });
        self
    }

    /// 感知层（HUD 的 mcp 清单等）。
    pub fn sensing(mut self, target: legion_ides::assembly::SensingTarget) -> Self {
        self.sensing = Some(target);
        self
    }

    /// ⭐ 记忆工具的只读视图 —— 设了才装 `recall_memory` / `read_memory` / `memory_status`。
    ///
    /// ⚠️ 用 [`legion_ides::open_memory_in_ram_full`] 拿（它同时给 `memory` 和 `view`）：
    ///
    /// ```ignore
    /// let opened = legion_ides::open_memory_in_ram_full(fake_llm());
    /// let a = agent_for_test(llm, "prompt", opened.memory, ws)
    ///     .with_memory_view(opened.view)
    ///     .build();
    /// ```
    pub fn with_memory_view(mut self, view: legion_ides::memory_view::LegionMemoryView) -> Self {
        self.memory_view = Some(view);
        self
    }

    /// 工作台。
    pub fn workbenches(mut self, binding: legion_ides::workbench_tool::WorkbenchBinding) -> Self {
        self.workbenches = Some(binding);
        self
    }

    /// 装配出来。
    pub fn build(self) -> legion_ides::Assembled {
        let events: Arc<dyn ides_core::event::EventSink> = self
            .events
            .unwrap_or_else(|| Arc::new(ides_core::event::NullSink));

        // ⭐ 装配原料打包（issue #222 第 1 步，2026-11-07）：
        //   加能力 = 加字段，**不改函数签名**。
        //
        //   这正是这个 helper 存在的理由 —— 上一轮（#225）把 25 处调用收敛到
        //   这一处，这一轮（#222）把签名从 10 个参数收成 1 个。
        //   下一轮（memory 工具）加 `memory` 字段，这里也只多一行。
        let opts = legion_ides::AssembleOpts {
            llm: self.llm,
            system_prompt: self.system_prompt,
            memory: self.memory,
            events,
            agent: self.identity,
            chat_log: self.chat_log,
            sensing: self.sensing,
            workbenches: self.workbenches,
            memory_view: self.memory_view,
            workbench_refresh: None, // 目前没有测试用到
        };

        if self.streaming {
            legion_ides::assemble_streaming_with_refresh(
                opts,
                self.delta.expect("streaming_agent_for_test 一定带了 delta"),
            )
        } else {
            legion_ides::assemble_agent_with_refresh(opts)
        }
    }
}
