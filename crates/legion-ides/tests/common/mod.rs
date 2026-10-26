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
