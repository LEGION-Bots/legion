//! `impl AgentHost` —— legion 契约 ← → ides-core 的**唯一**接触点。
//!
//! # 这个文件在干什么（一句话）
//!
//! 把 ides-core 的事件翻译成 legion 的事件，**一路直通，不挡道**。
//!
//! # ⚠️ 2026-10-24 大改：从「同步桥接」改成「事件直通」
//!
//! ## 旧版怎么做的（已经删掉，留着当反面教材）
//!
//! | | legion 契约（旧） | ides-core | 旧版怎么接 |
//! |---|---|---|---|
//! | 同步性 | `run()` **同步阻塞** | `Agent::run()` 是 `async` | 自有 tokio runtime + channel 桥 |
//! | sink 可变性 | `&mut dyn` | `&self` + `Send + Sync` | 事件走 channel，回到调用线程再 emit |
//! | 终态 | 返回值 `Reply` | `TurnOutcome` | 翻译成 Reply 返回 |
//!
//! 那版还专门造了一个「电话总机」`Emitter`（`Mutex<Option<Sender>>`，
//! 每次 `run` 换投递口），以及一整套 `Bridged` 中间枚举、`rt.spawn` + `rx.recv()`。
//!
//! ## 为什么删（煊一句话点破）
//!
//! > webui 发消息 → agent run → ides-core runtime submit，**不需要阻塞**，
//! > 因为我们**不需要等 turn end** —— agent runtime 是事件驱动的。
//!
//! 核对上游后确认：
//! - `AgentRuntime::submit` 文档原文：「**立刻返回，不等回复**」
//! - `ides_core::event::EventSink: Send + Sync`，`emit(&self, …)`
//! - 事件出口在 `Agent::with_event_sink` 装**一次**（builder）
//!
//! ⇒ **上游本来就是「投完就走、事件自己流」**，是我们的契约把它压成了同步阻塞。
//!
//! ⚠️ 旧注释里那句「硬要把 legion 的 sink 改成 `&self + Send + Sync`，
//! 等于让契约去迁就实现 —— 方向反了」**是错的**：
//! 方向恰恰相反 —— `&mut` 才是迁就，因为前端和上游**都是事件驱动的**。
//!
//! ## 现在（直通）
//!
//! ```text
//! webui ──submit()──> AgentRuntime::submit(Input::user)   ← 立刻返回
//!                            │
//!                       consume_loop
//!                            │
//!                       Agent::with_event_sink  ──Arc<dyn EventSink>──┐
//!                            │                                      │
//!                      Emitter（本文件） ◄───────────────────────────┘
//!                            │ 翻译 ides 事件 → legion 事件
//!                            ▼
//!                      Arc<dyn AgentEventSink>  ← create 时装的那个（壳给的）
//!                            │
//!                      app.emit("agent:stream")
//! ```
//!
//! **零 channel、零阻塞、零额外线程**（runtime 本来就要有）。
//!
//! # ⭐ 2026-10-26：两处「靠时序推」已经消掉了（纯减法）
//!
//! **之前**这里有两条靠时序推的补丁（记 `Atomic`）：
//!
//! | 上游没给的 | 当时的补法 |
//! |---|---|
//! | `DeltaSink::on_content(text)` 不带 turn_id / iter | 记最近一次 `TurnStart` / `IterStart` |
//! | `ToolStart` / `ToolComplete` 不带 iter | 记最近一次 `IterStart` |
//!
//! 那两条**当时成立**，但靠的是上游的**实现事实**而非承诺：
//! 1. `IterStart` 在 `ask_llm` 之前发
//! 2. `exec_tools` 把每个 handle await 完才返回
//!
//! ⚠️ 上游一旦支持工具流式返回 / 后台长任务，这里就会标错 ——
//! 而且**标错不会报错**，只会让前端的圆点归错轮。
//!
//! **现在上游补齐了**（ides-core@2597000）：
//!
//! | 上游改动 | legion 侧的后果 |
//! |---|---|
//! | `ToolStart` / `ToolComplete` 补 `iter` 字段 | 直接读事件，**不猜** |
//! | 新增 `ScopedDeltaSink`（带 `turn_id` + `iter`） | 增量也**不猜** |
//!
//! ⇒ **两个 `Atomic` 连同 `cur_turn()` / `cur_iter()` 一起删掉了。**
//! 这不是「优化」，是把**猜**换成了**事实** —— 数据源从「我记得的」变成「事件给的」。
//!
//! ⚠️ 判断这次减法做对了没有，靠的是**测试的行为**（见 `tests/host.rs`
//! 的 `real_llm_calls_tool_and_produces_multiple_iters`）：
//! 它把工具/增量事件绑到「它之前最后一个 `IterStart`」。
//! · 仍绿 ⇒ 它守的是**结果对不对**，不依赖实现细节 ✅
//! · 红了 ⇒ 说明它其实依赖 Atomic，需要重写

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ides_core::nc::Input;
use ides_core::AgentRuntime;
use legion_core::domain::agent::{AgentEvent as LegionEvent, AgentSpec, HostError};
use legion_core::{AgentEventSink, AgentHost};

use crate::assembly::{
    assemble_streaming_with_refresh, assert_memory_db_unlocked, memory_db_path, open_memory_full,
    ChatLogTarget, LlmRole,
};

/// 挂到 ides agent 上的**翻译官**（ides 事件 → legion 事件）。
///
/// # ⚠️ 2026-10-24：不再是「电话总机」
///
/// 旧版持有 `Mutex<Option<Sender>>`，每次 `run` 换投递口 —— 因为那时 legion 的
/// sink 是**每次调用传进来**的。现在 sink 在 `create` 时装、跟 agent 同生命周期，
/// **投递口不需要换**，那层 Mutex 连同 `Bridged` 中间枚举一起删了。
///
/// ⇒ 它现在只做一件事：**翻译 + 直接转发**。
struct Emitter {
    /// agent 标识 —— 用来拼 `turn_id`。
    ///
    /// ⚠️ 上游的 `turn_id` 是**实例内**自增（不是全局），所以必须拼上 agent id，
    /// 否则两个 agent 的 `#1` 会撞。`tests/host_contract.rs` 验过这条。
    agent_id: String,
    /// 壳给的事件出口（`create` 时装进来）。
    ///
    /// ⚠️ 它是 `Arc<dyn AgentEventSink>`（`Send + Sync`）—— 所以可以**直接**
    /// 从 runtime 的任意线程调到壳里，不需要 channel 转运。
    sink: Arc<dyn AgentEventSink>,
    /// 本轮 `TurnStart` 的墙钟（epoch ms）—— `Done` 时按它去
    /// `usage_ledger::summarize` 汇总用量。
    ///
    /// ⚠️ 用 `SystemTime`（epoch ms）而不是 `Instant`：账本里记的 `ts_ms` 是
    /// epoch ms，两边要同一条时间线。
    turn_started_ms: std::sync::Mutex<Option<u64>>,
    // ⭐ 2026-10-26：这里原来有 `current_turn` / `current_iter` 两个 `AtomicU64` /
    //   `AtomicUsize`，用来「记最近一次 TurnStart / IterStart」，因为当时上游的
    //   `DeltaSink` 和工具事件都不带归属。
    //
    //   上游补齐后（ides-core@2597000）：`ScopedDeltaSink` 直接给 turn_id + iter，
    //   `ToolStart`/`ToolComplete` 也带了 iter ⇒ **这两个字段整个不需要了**。
    //
    //   ⇒ 删掉的不是「优化空间」，是**一处会静默标错的猜测**。
}

/// 墙钟 epoch 毫秒（跟 `usage_ledger` 的 `ts_ms` 同一条时间线）。
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Emitter {
    fn new(agent_id: impl Into<String>, sink: Arc<dyn AgentEventSink>) -> Self {
        Self {
            agent_id: agent_id.into(),
            sink,
            turn_started_ms: std::sync::Mutex::new(None),
        }
    }

    /// 前端的 `turnId` = `"{agent_id}#{turn_id}"`。
    ///
    /// 为什么拼 agent id：上游 `turn_id` 只在实例内唯一
    /// （ides-core 的 `ScopedDeltaSink` 文档原文：「**实例内唯一**，跨 agent 会重复」）。
    ///
    /// ⚠️ **上游声明了「会重复」，不等于 legion 拼对了** ——
    /// 那一步是自己的责任，`tests/host_contract.rs` 有一条专门验
    /// 「两个 agent 的 #1 不撞」。
    fn turn_key(&self, turn_id: u64) -> String {
        format!("{}#{}", self.agent_id, turn_id)
    }

    fn send(&self, ev: LegionEvent) {
        self.sink.emit(ev);
    }
}

/// ⭐ **走 `ScopedDeltaSink`，不走 `DeltaSink`。**
///
/// | 通道 | 带什么 | legion 用不用 |
/// |---|---|---|
/// | `DeltaSink::on_content(text)` | 只有文本 | ❌ 不用（拿不到归属） |
/// | **`ScopedDeltaSink::on_content(turn_id, iter, text)`** | 文本 + 归属 | ✅ **就用这个** |
///
/// ⚠️ 之所以不能两条都 impl 然后「猜一个」：`DeltaSink` 那条路根本没有归属信息，
/// 想用它就只能**再记一次状态** —— 那就是刚删掉的那两个 `Atomic`。
impl ides_core::agent::ScopedDeltaSink for Emitter {
    fn on_content(&self, turn_id: u64, iter: usize, text: &str) {
        self.send(LegionEvent::Delta {
            turn_id: self.turn_key(turn_id),
            iter,
            text: text.to_string(),
        });
    }

    /// ⭐ 思维链。上游一直有这条通道，legion 从 2026-10-26 起接。
    ///
    /// ⚠️ 之前这里是默认空实现 —— 后果是**思维链静默消失**：
    /// 不报错、不警告，用户只看到「AI 想了一会儿，什么都没说」。
    fn on_reasoning(&self, turn_id: u64, iter: usize, text: &str) {
        self.send(LegionEvent::ThinkingDelta {
            turn_id: self.turn_key(turn_id),
            iter,
            text: text.to_string(),
        });
    }
}

impl ides_core::event::EventSink for Emitter {
    fn emit(&self, event: ides_core::event::AgentEvent) {
        use ides_core::event::AgentEvent as E;
        use ides_core::TurnEndReason as R;
        use legion_core::domain::agent::IterEndReason;

        match event {
            E::TurnStart { turn_id, .. } => {
                // 记本轮起点（墙钟）—— `Done` 时拿它去账本汇总这一轮的 usage。
                *self
                    .turn_started_ms
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = Some(now_ms());
                // ⭐ 纯减法：这里原来有一个 `current_turn.store(turn_id)`。
                //   现在不记了 —— `ScopedDeltaSink::on_content` 直接把 turn_id 给过来。
                self.send(LegionEvent::TurnStart {
                    turn_id: self.turn_key(turn_id),
                });
            }
            E::IterStart { turn_id, iter } => {
                // ⭐ 纯减法：原来这里有 `current_iter.store(iter)`。
                //   现在不记了 —— 增量走 `ScopedDeltaSink`（带 iter），
                //   工具事件读自己的 `iter` 字段。
                self.send(LegionEvent::IterStart {
                    turn_id: self.turn_key(turn_id),
                    iter,
                });
            }
            E::ToolStart {
                turn_id,
                iter,
                call_id,
                name,
                args,
            } => {
                // ⭐ 用**事件自带的** `iter`，不再 `cur_iter()`。
                //   这是这次纯减法的核心：数据源从「我记得的」变成「事件给的」。
                self.send(LegionEvent::ToolCall {
                    turn_id: self.turn_key(turn_id),
                    iter,
                    call_id,
                    name,
                    args,
                });
            }
            E::ToolComplete {
                turn_id,
                iter,
                call_id,
                name,
                result,
                ok,
                elapsed_ms,
                detail,
            } => {
                self.send(LegionEvent::ToolResult {
                    turn_id: self.turn_key(turn_id),
                    iter,
                    call_id,
                    name,
                    result,
                    ok,
                    elapsed_ms,
                    detail,
                });
            }
            E::IterDone {
                turn_id,
                iter,
                has_message,
                reason,
                usage,
            } => {
                // ⭐ 逐迭代缓存命中记账（ides-core#72）。
                //
                // ⚠️ 归属 `(turn_id, iter)` 是**内核给的**，不是我数的 ——
                //    所以这里直接拿来用，不用额外 hook / 装饰器。
                //
                // ⭐ `agent_id` 也一起带上（2026-11-19）：没有它，一份日志里
                //    所有 agent 的 usage 完全分不清是谁的 —— 同一个 `turn=1, iter=1`
                //    会出现好几次。用 `Emitter` 已有的那个字段，不新造坐标。
                //
                // ⚠️ 它是**逻辑名**（= `AgentSpec::route_name()` = agent id，
                //    `fs_profile_store` 里已钉死这个等式）。
                //    逻辑名只存在于 legion 本地，provider / 网关那边永远看不到。
                //
                // ⚠️ release 里**也调用**，但发的是 `info!` —— release 默认 `Warn`
                //    级别会把它挡在 `LegionLayer::enabled` 那一层，不序列化、不碰锁、不写盘。
                //    要量的时候 `LEGION_LOG=info` 启动。（#679 / #713）
                crate::usage_trace::log_iter_usage(&self.agent_id, turn_id, iter, usage.as_ref());

                self.send(LegionEvent::IterDone {
                    turn_id: self.turn_key(turn_id),
                    iter,
                    has_message,
                    // ⚠️ `Completed` ⇒ `None`（前端不显示任何提示）。
                    //    「这一轮没有输出」也**不能**转成提示：LLM 感到尴尬
                    //    就不吐正文，那不是故障（煊 2026-10-22）。
                    end_reason: match reason {
                        R::Completed => None,
                        R::Aborted => Some(IterEndReason::Aborted),
                        R::MaxIterations => Some(IterEndReason::MaxIterations),
                        R::Failed => Some(IterEndReason::Failed),
                    },
                });
            }
            // ⚠️⚠️ **legion 目前还没接这条事件 —— 显式忽略，不是忘了**
            //
            // 上游语义（ides-core `event.rs`）：一个 turn 里用户输入可能并入**多次**，
            // 这条事件说「这批输入将在 `iter` 这次迭代被看到」，发送时机在
            // `IterStart { iter }` **之前**，两者 `iter` 同值。
            //
            // 上游为什么发它：没有它，前端画时间线只能**编** ——
            // 用户 submit 时前端只能乐观追加到底部，但那时候它不知道
            // 「这条会被当前 turn 吃掉，还是等 Done 后开新 turn」，也不知道落在哪个 iter 边界。
            //
            // ## 现在为什么可以忽略
            //
            // legion **还没有「迭代边界中途插嘴」这个功能** —— 一个 turn 只有一条输入，
            // 而且一定是 turn 开头那条。这种情况下前端「submit 时追加到底部」的结果
            // 和真实位置**一致**，不构成画错。
            //
            // ## ⚠️ 什么时候必须回来接
            //
            // **一旦 legion 支持中途插嘴（iter 级），这里必须实现**，
            // 否则新消息会冒在用户那条消息**上方**，而且分不清「排队中」和「已送达」。
            // 判据：`iterations > 1` 且期间有 submit 动作 ⇒ 必须靠这条事件定位。
            // ⭐ 上下文裁剪（ides-core#37：fit 内置进 `ask_llm`，每轮无条件跑）。
            //
            // ## 为什么**必须**显式列出来，不能 `_ => {}`
            //
            // 这正是 core 那个改动的教训：`FitResult` 算出来了、`triggered` 也是
            // true，但下游一点看不到 ⇒ 出了问题只能靠猜。
            // 用 `_` 兜底 = 在下游再吞一次，而且**以后每个新事件都会被静默丢掉**。
            //
            // 判据：**编译期不被吞 ≠ 立刻展示给用户**。
            // 显式解构 + 明确的处置，将来要加展示时有落点；`_` 连「有这个事件」都不知道。
            //
            // ## 两档处理（`fitted_tokens` 是第二个用途，别只看 `dropped`）
            //
            // | 条件 | 性质 | 级别 |
            // |---|---|---|
            // | `fitted <= window` | **正常裁剪** —— 老消息被裁，最新的保住，下次还能发 | `debug` |
            // | `fitted > window` | ⚠️ **裁了也没装下** —— `must_keep` 硬塞最新 user 组导致 | `warn` |
            //
            // 第二档的关键：`dropped` 可能很小甚至为 0（没丢几条），
            // 光看「有没有丢消息」**看不出来**。而它紧接着大概率就是请求失败 ——
            // 出问题时要能在日志里看见这个前因。
            //
            // ⚠️ 为什么不给用户看：裁剪是**正常行为**不是异常。弹「我丢了 N 条消息」
            // 用户会以为是 bug。第二档要不要升级成用户可见，等煊定。
            E::RequestFitted {
                turn_id,
                iter,
                original_tokens,
                fitted_tokens,
                dropped,
                dropped_tail,
                context_window,
            } => {
                // ⭐ **丢了什么，比丢了几条重要**（ides-core#63 / PR #70）
                //
                // | 值 | 丢的是什么 | 后果 |
                // |---|---|---|
                // | `dropped - dropped_tail` | 对话历史 | **agent 失忆** —— 要紧 |
                // | `dropped_tail` | 记忆召回 / 近期经历 | 下轮还能再召回 —— 还好 |
                //
                // ⚠️ 所以日志里两个都要打：只打 `dropped` 的话，「丢了 5 条」
                //    看起来一样严重，实际上可能一条历史没丢。
                let dropped_history = dropped.saturating_sub(dropped_tail);
                if fitted_tokens > context_window {
                    tracing::warn!(
                        target: "legion::fit",
                        agent = %self.agent_id,
                        turn = turn_id,
                        iter,
                        original_tokens,
                        fitted_tokens,
                        context_window,
                        dropped,
                        dropped_tail,
                        dropped_history,
                        "上下文裁完**仍然超窗口** —— must_keep 硬塞了最新一组，\
                         紧接着这一次请求大概率失败（裁了也装不下）"
                    );
                } else if dropped > 0 {
                    // ⚠️ 只在**真的丢了东西**时打 info，否则每轮一条就是刷屏。
                    //    丢的全是 tail 时降到 debug —— 那是设计内行为（tail 就是可裁的）。
                    let only_tail_dropped = dropped_history == 0;
                    if only_tail_dropped {
                        tracing::debug!(
                            target: "legion::fit",
                            agent = %self.agent_id,
                            turn = turn_id,
                            iter,
                            dropped,
                            dropped_tail,
                            "上下文裁剪：只裁了 tail（记忆召回）—— 设计内行为，历史没丢"
                        );
                    } else {
                        tracing::info!(
                            target: "legion::fit",
                            agent = %self.agent_id,
                            turn = turn_id,
                            iter,
                            original_tokens,
                            fitted_tokens,
                            context_window,
                            dropped,
                            dropped_tail,
                            dropped_history,
                            "上下文已裁剪：**历史被裁了**（agent 会失忆）—— 不是只裁了 tail"
                        );
                    }
                } else {
                    tracing::debug!(
                        target: "legion::fit",
                        agent = %self.agent_id,
                        turn = turn_id,
                        iter,
                        original_tokens,
                        fitted_tokens,
                        context_window,
                        dropped,
                        "上下文触发了裁剪，但一条没丢（单组就超预算）"
                    );
                }
            }

            E::UserInput { .. } => {}
            // ⭐ **显式解构 `last_finish`**（2026-11-09）—— 不再用 `..` 吞掉它。
            //
            // 判据：我们要**依赖**这个字段，就不能让它以「运气」的形式存在。
            // `..` 意味着 core 哪天改字段名/类型，legion 会静默拿到一个不认识的值。
            // 显式列出来 ⇒ core 动它时 legion **编译失败**，被迫处理。
            // （加**别的**字段仍然不破 —— `..` 还在。）
            E::Done {
                turn_id,
                last_finish,
                ..
            } => {
                // ⚠️ **不转发 `text`** —— 它已经逐字经 `Delta` 流过了。
                //    再发一遍全文 = 前端渲染两遍。
                //
                // ⚠️ `elapsed_ms: None` —— 耗时由**前端**（chatStore 用自己时钟）掐表填。
                //    core / 适配器再掐一份 = 一个值两个事实源。历史消息本来就没有这个数，
                //    所以 `None` 是正常状态，不是缺失。
                self.send(LegionEvent::Done {
                    turn_id: self.turn_key(turn_id),
                    elapsed_ms: None,
                    last_finish: crate::translate::finish(last_finish),
                    // ⭐ router 旁路账本 → 本轮汇总（token + ≈USD）。
                    //    窗口 = [TurnStart 墙钟, 现在]；按 `agent_tag = legion/<agent>` 精确匹配，
                    //    refine（`:refine`）不算进来。
                    //    ⚠️ 没有记录 ⇒ `None`（前端不画），不编 0。
                    usage: self
                        .turn_started_ms
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take()
                        .and_then(|since| {
                            legion_core::local_server::usage_ledger::global().and_then(|l| {
                                l.summarize(
                                    &legion_core::local_server::usage_ledger::agent_tag_for(
                                        &self.agent_id,
                                    ),
                                    since,
                                )
                            })
                        }),
                });
            }
            E::Error { turn_id, message } => {
                // 错误也是终点 —— 把起点清掉（不残留）；错误轮次不汇总 usage
                //（没出结果的请求账本里也没记录）。
                *self
                    .turn_started_ms
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
                self.send(LegionEvent::Error {
                    turn_id: self.turn_key(turn_id),
                    detail: message,
                });
            }
        }
    }
}

/// 一个已创建 agent 的运行态。
struct Entry {
    /// 这个 agent 的房间（`AgentSpec.home` 的副本）。
    ///
    /// ⚠️ 存下来是为了**检测重复**：两个 agent 用同一个 home 会抢 `memory.redb`
    /// 的文件锁。`spec` 本身传完就没留，所以得自己记一份。
    home: std::path::PathBuf,
    // ⚠️ 这里**不存** `Emitter` —— 它已经被 ides-core 持有
    //    （`Agent::with_event_sink(Arc<dyn EventSink>)`），agent 活着它就活着。
    //    存第二份 = 两个地方持有同一个投递口，将来想换就不知道该换哪个。
    /// ⭐ **事件驱动的 runtime** —— 三件事全靠它：
    ///
    /// | 用途 | 方法 |
    /// |---|---|
    /// | 投消息（立刻返回） | [`AgentRuntime::submit`] |
    /// | 忙不忙（UI 状态） | [`AgentRuntime::is_busy`] |
    /// | 后台维护（记忆提炼 raw → REM） | 它内部自己跑 |
    ///
    /// # ⚠️ 2026-10-24：它原来是 `_maintenance`（只当后台循环的把手）
    ///
    /// 旧注释写着「对话**不走它的 `submit`** —— 我们直接调 `Agent::run()` 拿返回值」。
    /// **那句是错的**：绕开 consume_loop 正是「必须阻塞」的根源。
    ///
    /// 走 `submit` 之后：投完立刻返回，事件从 `EventSink` 流出来 —— 全程不阻塞。
    /// 而且 `agent` 字段也不再需要了（`submit` 不需要 `Arc<Agent>`）。
    /// ⚠️ 用 `Arc` 包着：`AgentRuntime` 不是 `Clone`（内含 `JoinHandle`），
    /// 而 `submit` 要在**锁外**调（持锁调外部方法容易埋死锁）。
    runtime: Arc<AgentRuntime>,
    /// ⭐ **记忆的只读视图**（issue #443，2026-11-13）—— 给「等级/经验条」用。
    ///
    /// ## 为什么存它
    ///
    /// 平台要数「这个 agent 攒了多少条记忆」（`rem_count()`），而
    /// **不能从进程外部去开 `memory.redb` 数** —— redb 有文件锁，
    /// agent 活着时它已经被持有，再开一次就是
    /// `Database already open. Cannot acquire lock.`
    ///
    /// 所以必须**走实例里的查询面**（就是 `memory_status` 工具用的那个）。
    /// 而 `open_memory_full` 拿到的 view 原来被 move 进装配流程就丢了 ——
    /// 这里留一份把手。
    ///
    /// ## 为什么存一份是安全的
    ///
    /// `LegionMemoryView` 内部**只有一个 `Arc<dyn MemoryQuery>`**，Clone 是廉价的。
    /// 而且它**只有读方法**（写方法在类型上根本不存在）
    /// ⇒ 平台多拿一份也拿不到写能力，作不到「平台替 agent 改记忆」。
    ///
    /// ⚠️ 别为了方便把它换成 `Arc<GnmMemory>` —— 那等于把 `append_rem` /
    ///    `write_self` 一起交给平台。
    memory: crate::memory_view::LegionMemoryView,
    /// ⭐ **本轮起点**的采集器（`turn_origin.rs`）——跟工具集、两个 hook 同一个 `Arc`。
    ///
    /// ## 为什么 host 也要拿一份
    ///
    /// 因为这个采集器的**第二个写入方在泵这边**：`HostDeliverer::submit`
    /// 手里正好有 `DeliveryPack`，投递的那一刻就是「谁叫醒了它」的事实来源
    /// （`mark_wake`）。没有这一份，工具那边读到的永远是 `Fresh`。
    ///
    /// ⚠️ **必须是装配时那个同一个 `Arc`**，不能新建一个
    /// （同 `WebSearchRuntime` / `DataproRuntime` 那条判据）。
    turn_origin: Arc<crate::turn_origin::TurnOriginRuntime>,
}

/// 「怎么给一个 agent 造 LLM 客户端」—— 抽成可注入的，**主要为了测试**。
///
/// ## ⚠️ 为什么必须有这个口子
///
/// 如果 `create` 里写死 `build_llm()`（读 env），那**任何**测 host 的测试
/// 都得联网、都得花钱、都得有 key —— 而 host 有大量逻辑（handle 管理、
/// 事件翻译、终态映射）**跟 LLM 一点关系都没有**。
///
/// ⇒ 那些逻辑不该被「必须有 key」挡在门外。
/// （判据：**能靠替身验的，别押在外部服务上**。）
/// ⚠️ 工厂接收 [`LlmRole`]：同一个 agent 要造**两个** client（对话 / 提炼），
/// 各自 effort 不同。测试也能按角色给不同剧本。
type LlmFactory =
    dyn Fn(&AgentSpec, LlmRole) -> Result<Arc<dyn ides_core::LlmClient>, HostError> + Send + Sync;

/// legion 契约的真实现 —— **唯一**同时认识两边的类型。
///
/// # ⚠️ 它是 **agent 管理器**，不是一个 agent
///
/// 一个 `IdesAgentHost` 持有 **N 个** agent（`agents: HashMap<id, Entry>`），
/// 所有 agent **共享同一个 tokio runtime**。这跟 hypervisor / MCP Host 的语义一样：
/// **host 是宿主，guest 是复数**。
///
/// 所以：
/// - 单 agent 场景 = 只 `create` 一次（**不用退回 `Option`**，结构天然支持 N）
/// - 多 agent = 多 `create` 几次，`run` 时用 handle 区分跟谁说话
///
/// 已经验过的事（`tests/host_contract.rs`）：
/// - 两个 agent **真并发**（427ms，串行下界 600ms），事件不串台
/// - `message_id` 跨 agent 不撞（`turn_id` 是实例内自增，必须拼 agent id）
/// - 两个 agent 抢同一个 home 会被拦下（redb 文件锁）
///
/// ⚠️ **缺的是生命周期管理，不是容量**：没有 close/destroy（契约有意为之），
/// 「谁负责建 / 关掉谁清理 / 崩了怎么办」等真跑出痛点再定。
// ⚠️ 这个数字是**上限**，不是性能调优的终点。
//
// 来历：初次实现（`7d001e3`，2026-10-24）随手写的 2 —— commit message 里
// 一个字都没提它，它是「本 crate 自带 runtime 做桥」的附带，不是谁算出来的。
// 这台机器 24 逻辑核，从写下那天到 #903 之前没人回来核过。
//
// 为什么 2 不够（实测见 #903）：`exec_tools` 给**每个 tool call 一个
// `tokio::spawn`**，而 MCP / memory / vision 在 `async fn` 里做同步阻塞
// （MCP 握手 + `client.lock()` 往返最狠）。于是：
//   · 2 个并行阻塞调用 ⇒ 2/2 全占死，整个宿主的 tokio 停摆 1000ms
//   · 5 个调用 ⇒ 压成 ceil(5/2) × 1000 = 3000ms 串行（并行退化成 3 波）
// 而 agent 一轮发 5 个调用是常态。
//
// ⚠️ 这**只是止血，不是治本**。8 个并行阻塞调用照样把 8 个 worker 占满
// （实测 max gap 又回到 1000ms）。根因是那些工具在 poll 里同步阻塞 ——
// 那一半得把同步段挪进 `spawn_blocking`，见 #903 的治本分层。
//
// 为什么是 8：实测只覆盖 2 和 8 两档。8 恰好是「8 个并行调用仍真并行」
// 的边界（也就是本轮能撑住的并发上限），同时是这台机器 24 逻辑核的 1/3。
// 没有量过 4 / 16 —— 不写没量过的比较。
//
// 守它的测试：`worker_threads_tests`（断言 runtime 真拿到这个数）。
const WORKER_THREADS: usize = 8;

/// 投递前按需预热的钩子：给一个 agent id，幂等地保证它的 host 已建好。
///
/// 真实现住在壳的 `AgentService`（它够得到 spec_for / ensure_created / AppHandle）；
/// 这里只认这个形状，跟 `Deliverer::submit` 的查表失败路径接起来。
pub type DeliveryEnsurer = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

pub struct IdesAgentHost {
    rt: tokio::runtime::Runtime,
    /// ⚠️ `Arc` 是为了让 **agent-status 的态势查询闭包**能持有同一份句柄
    /// （#354：sensor 要求 `Send + Sync + 'static`，`&self` 借不进去）。
    /// 包一层 Arc 不影响语义 —— 里面还是同一个 Mutex、同一份数据。
    agents: Arc<Mutex<HashMap<String, Entry>>>,
    /// 聊天记录落盘目标。
    ///
    /// ⚠️ `None` = 不落盘（测试路径默认如此）。
    /// 生产由壳调 [`Self::with_chat_log`] 装进来 ——
    /// 这样既不动现有构造函数签名，又不让「忘了装」变成静默丢历史：
    /// `tests/chat_log_hook.rs` 有哨兵测试守生产路径。
    chat_log: Option<ChatLogTarget>,
    /// ⭐ **平台级**的「用户现在在看哪个 agent」（issue #145 §9.2）。
    ///
    /// ## 为什么它住在 host 里，而不是每个 agent 一份
    ///
    /// 「用户注意力在哪」是**全局唯一状态** —— t2 需要知道「用户正在跟 t1 聊」，
    /// 这件事不可能由 t2 自己算出来。所有 agent 必须看**同一份**。
    ///
    /// ## 谁写它
    ///
    /// 壳的 IPC 命令（前端切 agent 时 `invoke('set_active_agent')`）。
    /// 见 [`Self::set_active_agent`]。
    ///
    /// ⚠️ `None` 表示**不知道**（还没同步过），不是「用户不在」——
    /// 边界由 `SessionFocus::Unknown` 兜住。
    active_agent: Arc<legion_core::sensing::MemoryActiveAgent>,
    /// ⭐ **工作台报给模型的上下文快照**（#1668）—— per-agent map，覆盖式。
    ///
    /// 前端 `setWorkbenchContext` IPC 写这里；每个 agent 的 `create` 把同一个
    /// Arc clone 进 SensingTarget，由 WorkbenchContextSensor 按自己的 agent id 读。
    /// 快照是会话级的（t1/t2 各一份），所以跟 `active_agent` 不同：这里是 map 不是单值。
    workbench_context: Arc<legion_core::sensing::MemoryWorkbenchContext>,
    /// ⭐ **用户在场状态**（issue #155）—— 「用户还在电脑前吗」。
    ///
    /// ## 为什么也是**平台级一份**（跟 `active_agent` 同理由）
    ///
    /// 「煊走了没」是全局事实，不可能每个 agent 各算一份。
    /// 而且它要喂**所有** agent 的感知块 ⇒ 必须共享。
    ///
    /// ## 谁写它
    ///
    /// | 写入者 | 方法 | 频率 |
    /// |---|---|---|
    /// | 前端 DOM 交互（节流后） | [`Self::report_user_activity`] | 最多 5 秒一次 |
    /// | 前端 `visibilitychange` | [`Self::set_user_visible`] | 只切的时候 |
    /// | 左下角菜单 | [`Self::set_user_manual_away`] | 用户点的时候 |
    /// | 设置页滑块 | [`Self::set_user_idle_threshold`] | 拖完一次 |
    ///
    /// ⚠️ **这些写入没一条打 info 日志** —— 交互上报是高频的，
    /// 打日志会淹没 `set_active_agent` 那行（那行是排查「前端上报到没到」的唯一证据）。
    user_presence: Arc<legion_core::sensing::MemoryUserPresence>,
    /// ⭐ **同事名册**（#354）—— 「有哪些 agent」。
    ///
    /// `None` = 没装（测试路径默认）。生产由壳调 [`Self::with_agent_roster`] 装进来。
    ///
    /// ⚠️ 走「可选 + 链式装配」而不是塞进 `new()`：
    /// 跟 `chat_log` 同一个理由 —— 不动现有构造函数签名，
    /// 又不让「忘了装」变成静默丢功能（漏装时 HUD 里就是没有同事名单）。
    agent_roster: Option<Arc<dyn legion_core::sensing::AgentRoster>>,
    /// ⭐ **skill 架子**（#765 主根 / #4 生态根 / 随包内置）—— 三组根的唯一真相源。
    ///
    /// `None` = 没装（测试路径默认如此）。生产由壳调 [`Self::with_skill_shelf`]。
    ///
    /// ## ⚠️ 为什么是**一个**字段，不是两个
    ///
    /// 以前这里是 `skills_root` + `agents_skills_root` 两个 `Option<PathBuf>`，
    /// 然后在 `install_sensing` 里拼成一个 `Vec<SkillRoot>`；而 `/` 面板
    /// （`skill_cmds::list_skills`）在**另一个 crate** 里把同一段拼接又写了一遍。
    ///
    /// 两处都得对，而且没有机制保证 —— 加第三个根（内置）时就要改两处。
    /// 现在拼接只发生在 [`legion_core::skill_shelf::SkillShelf::roots`] 一处，
    /// 这里只存它。
    ///
    /// ⚠️ **漏装 ⇒ 感知块里没 skills 行**，agent 不知道有工具书可读，
    /// 而 HUD 看起来完全正常 —— 所以 `install_sensing` 对「没主根」会 warn。
    skill_shelf: Option<legion_core::skill_shelf::SkillShelf>,
    /// ⭐ **偏好文件所在目录**（#859）—— `~/.legion`（`preferences.json` 就在这层）。
    ///
    /// `None` = 没装（测试路径默认）。生产由壳调 [`Self::with_preferences_root`]。
    ///
    /// ⚠️ 走「可选 + 链式装配」跟 `skill_shelf` 同一个理由：不动构造函数签名。
    /// ⚠️ **漏装 ⇒ 感知块里没 `language_fallback` 行**，`install_sensing` 会 warn。
    preferences_root: Option<std::path::PathBuf>,
    /// 造 LLM client 的工厂。
    ///
    /// ⚠️ 凭据来源**不单独存字段**，它被这个工厂闭包捕获了 ——
    /// 因为凭据的唯一用途就是「造 client」，没有别的地方要用它。
    /// 多存一份字段只会变成「两个地方都持有凭据」。
    llm_factory: Box<LlmFactory>,
    /// ⭐ **调工作台工具的通道**（2026-11-02，MCP 接线）。
    ///
    /// ## 为什么它在 host 上，而「挂了哪些工作台」在 `spec` 上
    ///
    /// 两者归属不同：
    ///
    /// | 东西 | 属于 | 为什么 |
    /// |---|---|---|
    /// | `mounts`（挂了哪些） | **agent**（`AgentSpec.workbenches`） | 每个 agent 挂的不一样 |
    /// | `caller`（怎么够到） | **平台**（host 一份） | 底下是同一批 MCP 连接 |
    ///
    /// 硬塞进 `AgentSpec` 会让 core 的纯数据类型带上 `Arc<dyn trait>`
    /// —— 那是「领域对象碰框架」的反向操作。
    ///
    /// ⚠️ `None` = 这个环境没有 MCP 能力（测试路径默认如此）。
    /// 跟 `chat_log` 同一个判据：用 builder 显式装，不塞进 `new()` 的参数
    /// （那会改所有构造点，而测试本来也不需要工作台）。
    workbench_caller: Option<Arc<dyn legion_core::WorkbenchCaller>>,
    /// ⭐ **MCP 注册表** —— 「这个 agent 当前拥有哪些 MCP server」。
    ///
    /// ## 为什么它住在 host 里
    ///
    /// 它是**装配层的知识**：决定「给这个 agent 装哪些工具」是适配器的活，
    /// 不是内核的、也不是平台管理器的。
    ///
    /// ## ⚠️ 注册 ≠ 生效
    ///
    /// 这里只记「谁拥有什么」。真正 `toolset.add()` 发生在 **turn 开始**
    /// （`WorkbenchRefreshHook`）。两者的分界就是 prompt cache 的命脉 ——
    /// turn 中间改 `tools` 数组会废掉整个 prefix cache。
    ///
    /// ## 谁写它
    ///
    /// 壳的 IPC 命令（前端开/关工作台 tab 时）。见 [`Self::attach_workbench`]。
    mcp_registry: Arc<Mutex<crate::mcp_registry::McpRegistry>>,
    /// ⭐ **每个 agent 的 ToolSet 句柄** —— 留着是为了在 turn 开始改它。
    ///
    /// ## 为什么必须留
    ///
    /// 之前每次 `create` 都是 `ToolSet::new()` 造完直接送进 agent，
    /// **没有留引用** ⇒ 建好之后再也改不了（只能重造 agent）。
    ///
    /// `ToolSet` 内部是 `Arc<RwLock<..>>` 且 `Clone` 共享同一张表
    /// ⇒ clone 一份留着，就能在运行时 `add` / `remove`。
    ///
    /// ⚠️ **不需要上游改** —— `with_tools(toolset.clone())` 传进去，
    /// 我们手上留另一份，两边指向同一张表。
    toolsets: Arc<Mutex<HashMap<String, ides_core::tool::ToolSet>>>,
    /// ⭐ 「这些 server 现在长什么样」—— 生产是 `McpManager` 的适配器。
    mount_source: Option<Arc<dyn crate::workbench_refresh::MountSource>>,
    /// ⭐ **MCP 启动器** —— HUD 要读它的状态（issue #173）。
    ///
    /// ## 为什么单独一个字段，不从 `mount_source` 里掏
    ///
    /// `ManagerMountSource` 内部确实持着 `McpManager`，但那个 trait 只暴露
    /// 「造工具」（`build_tools`）。为了查状态去扩那个 trait，会让
    /// `NoopSource` / `FakeSource` 都得实现一个它们并不关心的东西 ——
    /// 那是把一个**只读查询**塞进**执行通道**的接口里。
    ///
    /// ⇒ 两个用途两个口子，各拿各的。
    ///
    /// ## ⚠️ 漏装的后果
    ///
    /// HUD 里没有 `mcp:` 行（agent 不知道自己挂了哪些 MCP），**不报错**。
    /// 所以 `install_sensing` 对 `None` 会 warn。
    mcp: Option<Arc<Mutex<legion_core::McpManager>>>,
    /// 侧载 MCP 配置目录（`~/.legion/mcp`）—— `legion_mcp` 的 install/remove 要用。
    ///
    /// ⚠️ 跟 `mcp` **同进同出**（见 `with_mcp` 的文档）：两个都是
    /// 「agent 管理 MCP」这件事的一部分，缺一个就是静默失效。
    mcp_dir: Option<std::path::PathBuf>,
    /// ⭐ `legion_mcp action=auth` 要的依赖（#1615）—— 进程里那唯一一个 `AuthCoordinator` + 开浏览器。
    ///
    /// ⚠️ `None` = 这个环境不支持 auth（测试 / 探针）：工具会**如实说**，不静默成功。
    mcp_auth: Option<Arc<crate::mcp_manager_tool::McpAuthDeps>>,
    /// ⭐ **装 / 卸 MCP server 后通知界面刷新**（#1691）—— 跟 `todo_notifier` 完全同构。
    ///
    /// ⚠️ 漏装的后果：agent 用 `legion_mcp install` 装完、配置也落盘了，
    /// 但右栏启动台的源 `mcpStore.installed` 不刷 ⇒ 新入口不出现，
    /// 而工具不报错、agent 觉得装好了。
    mcp_notifier: Option<Arc<dyn crate::mcp_manager_tool::McpChangedNotifier>>,
    /// ⭐ **用户界面那边的文档展示口**（2026-11-23）—— `None` = 没界面。
    ///
    /// ## 它解决的问题
    ///
    /// `legion_show({path: "报告.html"})` 以前会**开一个外部浏览器窗口**，
    /// 用户被踢出 legion（看不到聊天、引不了句）。现在 HTML 走右栏的文档 app。
    ///
    /// 但 core 那条路（`ShowMode::Embedded`）**不开任何窗口** ——
    /// 它只把结果说清。「真让用户看见」必须由**壳**（它手上有 AppHandle）来做，
    /// 而壳跟 core 之间靠的就是这个 trait。
    ///
    /// ⚠️ **漏装的后果**：`legion_show` 会如实返回「这个环境没有界面」——
    /// 不会静默失败。但用户那边就是“看不到”。
    /// 跟 `chat_log` / `skills_root` 同一个 builder 模式：不动 `new()` 签名。
    document_presenter: Option<Arc<dyn legion_core::document::DocPresenter>>,
    /// ⭐ **todo 改完怎么告诉界面**（2026-12-03 阶段三）—— `None` = 这个环境没界面。
    ///
    /// ## 它补的是哪一段
    ///
    /// `todo_cmds.rs` 的 `notify_after` 只管**人在界面上点出来的**改动。
    /// agent 走的是 9 条 tool 的执行体，原来**一条事件都不发** ⇒
    /// 用户开着待办面板时，agent 改完他看不到，而面板**不会自己刷新**
    /// （`TodoPanel` 只在 `onMount` 里刷一次）。
    ///
    /// ⚠️ 跟 `document_presenter` 同一个 builder 模式：不动 `new()` 签名。
    /// 漏装的后果比它更隐形 —— `legion_show` 至少会如实报「没界面」，
    /// 这里工具全部正常工作、库也真写进去了，**只是没人看见**。
    todo_notifier: Option<Arc<dyn crate::todo_tool::TodoNotifier>>,
    /// ⭐ **闹钟改完通知界面**（2026-12-08）。跟 `todo_notifier` 完全同构。
    ///
    /// ⚠️ 漏装的后果**比 todo 那条更隐形**：闹钟面板是「一张按天铺开的网格」，
    /// agent 新建的那条会出现在**未来某一天的那一格**里 —— 用户不会立刻发现少了一行。
    schedule_notifier: Option<Arc<dyn crate::schedule_tool::ScheduleNotifier>>,
    /// ⭐ **agent 开浏览器后让界面开投屏口**（A 方案）—— 跟 `todo_notifier` 完全同构。
    ///
    /// ⚠️ 漏装的后果：agent 开浏览器、在背后操作，用户右栏不自动亮出投屏，
    ///    看不到它在做什么 —— 而工具不报错、浏览器确实开了。
    browser_notifier: Option<Arc<dyn crate::browser_tool_ex::BrowserOpenNotifier>>,
    /// ⭐ **agent 管理**（2026-12-07）—— 工具侧「创建 / 修改 / 移除伙伴」的副作用出口。
    ///
    /// ## 为什么在 host 上
    ///
    /// 装配点是 `host.create`（它才知道每个 agent 的身份和工具集）。
    /// 而实现方住在壳里（要重载路由表 / 写 `org.toml` / 发界面事件）——
    /// 跟 `todo_notifier` / `document_presenter` 完全同构：**core 不碰 tauri，
    /// 所以只能倒过来走 port**。
    ///
    /// ⚠️ `None` = 这个环境没有这个能力（测试 / 探针）⇒ 那 4 条工具**不装**，
    /// 不是「装了但调不通」（后者会让 agent 一直试）。
    agent_admin: Option<Arc<dyn legion_core::ports::AgentAdmin>>,
}

impl IdesAgentHost {
    /// ⭐ **后台任务结束的投递口**（issue #495 阶段 ④）。
    ///
    /// 壳拿到它之后交给 [`legion_core::processes::set_notifier`]，
    /// 之后「哪个后台任务跑完了」就会以 `Input::system` 插回那个 agent 的
    /// 队列里 —— 即使发起它的那一轮早就结束了。
    ///
    /// # ⚠️⚠️ 为什么不是「把 `Arc<Self>` 给出去」
    ///
    /// 这是本阶段唯一的硬骨头，记清楚免得以后有人绕回去：
    ///
    /// | 想法 | 为什么不行 |
    /// |---|---|
    /// | 让 notifier 持 `Arc<IdesAgentHost>` | `create(&self)` **拿不到** `Arc<Self>`；`Arc::new(host)` 在壳里，比装配晚 |
    /// | 给 host 内部再包一层 `Arc<Inner>` | 能动，但为了一个通知把整个 host 的形状改了 |
    /// | 懒绑定 `OnceLock<Weak<Host>>` | 能动，但「什么时候绑」是个隐式时序 —— 漏了不报错 |
    ///
    /// ⭐ **这四条都不用** —— 因为 `agents` 这个字段**本来就是 `Arc`**：
    ///
    /// ```text
    /// agents: Arc<Mutex<HashMap<String, Entry>>>
    /// Entry.runtime: Arc<AgentRuntime>
    /// ```
    ///
    /// `Arc::clone(&self.agents)` 拿到的就是**同一个 Mutex、同一份数据**
    /// —— 跟 `submit()` 完全等价，而 `create(&self)` 里就能拿到。
    ///
    /// ⚠️ 那个 `Arc` 不是为了今天才加的：它 2026-11（#354）就是为「sensor
    /// 要持有 `Send + Sync + 'static` 的句柄」而包的。**同一个把手，第二次用。**
    ///
    /// # ⚠️ 装它的时机：什么时候都行
    ///
    /// 因为 `Arc::clone` 指向同一份 map —— 装完再 `create` 的 agent 也在里面。
    /// 没有「先装还是先建」的陷阱（这正是懒绑定方案做不到的）。
    pub fn process_notifier(&self) -> Arc<dyn legion_core::ports::ProcessNotifier> {
        Arc::new(HostProcessNotifier {
            agents: Arc::clone(&self.agents),
        })
    }

    /// 传呼泵的出口 —— 把一批信交给某个 agent 的 runtime。
    ///
    /// 跟 [`Self::process_notifier`] 完全同一个形状：**拿同一份 `agents`
    /// 的 `Arc`，不是拷贝**。所以「先建 host 还是先装泵」没有陷阱 ——
    /// 装完之后才 `create` 的 agent 也在里面。
    ///
    /// ⚠️ `mail_pump` 里那个循环不假设谁调它（启动点还是 #817 的待拍项），
    /// 但这个出口是确定的：泵只认 `Deliverer`，那头必须接在 host 上。
    pub fn mail_deliverer(&self) -> Arc<HostDeliverer> {
        Arc::new(HostDeliverer {
            agents: Arc::clone(&self.agents),
            ensurer: None,
        })
    }

    /// 建一个 host（内部持有一个 tokio runtime，供异步的 ides 侧跑）。
    ///
    /// LLM 客户端**从环境读**（`IDES_API_KEY` / `IDES_BASE_URL` / `IDES_MODEL`）。
    pub fn new(credentials: Arc<dyn legion_core::CredentialSource>) -> Result<Self, HostError> {
        Self::with_credentials_and_factory(credentials, |creds, spec, role| {
            build_llm(creds, spec, role)
        })
    }

    /// 用自定义的 LLM 工厂建 host（测试用：换成 `FakeLlm` 就不联网、不花钱）。
    ///
    /// ⚠️ 工厂会被调用**两次**（`Chat` 一次、`Refine` 一次）。
    /// 测试里如果返回同一个 `Arc<FakeLlm>`，两边会抢同一份剧本 ——
    /// 所以测试要按 `role` 分别造。
    pub fn with_llm_factory<F>(factory: F) -> Result<Self, HostError>
    where
        F: Fn(&AgentSpec, LlmRole) -> Result<Arc<dyn ides_core::LlmClient>, HostError>
            + Send
            + Sync
            + 'static,
    {
        // 测试用：给了工厂就不再需要凭据（工厂自己造 client）。
        // ⚠️ 用一个「永远报错」的凭据来源 —— 如果谁不小心走到真路径，
        //    会立刻看到明确错误，而不是静默用了一个假的。
        Self::with_credentials_and_factory(
            Arc::new(crate::account::NeverUsedCredentials),
            move |_creds, spec, role| factory(spec, role),
        )
    }

    /// 用指定的凭据来源 + 工厂建 host。
    pub fn with_credentials_and_factory<F>(
        credentials: Arc<dyn legion_core::CredentialSource>,
        factory: F,
    ) -> Result<Self, HostError>
    where
        F: Fn(
                &dyn legion_core::CredentialSource,
                &AgentSpec,
                LlmRole,
            ) -> Result<Arc<dyn ides_core::LlmClient>, HostError>
            + Send
            + Sync
            + 'static,
    {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(WORKER_THREADS)
            .enable_all()
            .build()
            .map_err(|e| HostError::Kernel(format!("建 tokio runtime 失败: {e}")))?;
        // 工厂需要读凭据，但 `Arc` 又要留在结构体里 —— 各留一份 clone。
        let creds_for_factory = credentials.clone();
        Ok(Self {
            rt,
            agents: Arc::new(Mutex::new(HashMap::new())),
            // 默认不落盘；生产路径由壳显式调 `with_chat_log`
            chat_log: None,
            // 默认不装名册；生产路径由壳显式调 `with_agent_roster`
            agent_roster: None,
            // 默认不扫 skills；生产路径由壳显式调 `with_skill_shelf`
            skill_shelf: None,
            // 默认不读 preferences；生产路径由壳显式调 `with_preferences_root`
            preferences_root: None,
            workbench_caller: None,
            mcp_registry: Arc::new(Mutex::new(crate::mcp_registry::McpRegistry::new())),
            toolsets: Arc::new(Mutex::new(HashMap::new())),
            mount_source: None,
            mcp: None,
            mcp_dir: None,
            mcp_auth: None,
            // 同上：默认不通知；生产路径由壳显式调 `with_mcp_notifier`
            mcp_notifier: None,
            // 默认没界面；生产路径由壳显式调 `with_document_presenter`
            document_presenter: None,
            // 同上：默认不通知；生产路径由壳显式调 `with_todo_notifier`
            todo_notifier: None,
            // 同上：默认不通知；生产路径由壳显式调 `with_schedule_notify`
            schedule_notifier: None,
            // 同上：默认不通知；生产路径由壳显式调 `with_browser_notifier`
            browser_notifier: None,
            // 默认不管伙伴；生产路径由壳显式调 `with_agent_admin`
            agent_admin: None,
            // ⭐ 初始 = 「不知道」（`None`）。前端第一次切 agent 时才写入。
            //
            // ⚠️ 不要初始化成「第一个 agent」—— 那是**编**一个事实。
            //    `Unknown` 时感知不注入任何 session 信息，agent 按默认行事（正常对话），
            //    这才是安全的 fallback。
            active_agent: Arc::new(legion_core::sensing::MemoryActiveAgent::new()),
            // ⭐ 工作台快照初始为空 —— 没有 App 报过就不注入（不编）。
            workbench_context: Arc::new(legion_core::sensing::MemoryWorkbenchContext::new()),
            // ⚠️ 初始 `Unknown`（不注入）—— 同 active_agent 那条：
            //    不要初始化成「在场」或「不在」，那都是编事实。
            //    收到第一条 `report_activity` 之后才会变成 Present。
            user_presence: Arc::new(legion_core::sensing::MemoryUserPresence::new()),
            llm_factory: Box::new(move |spec, role| factory(&*creds_for_factory, spec, role)),
        })
    }

    /// 装上「聊天记录落盘」—— 之后建的每个 agent 都会把每轮对话写进这个库。
    ///
    /// ⚠️ **必须在 `create` 之前调**。晚调不会追溯已有 agent（它们建的时候就定了）。
    ///
    /// ⚠️ 为什么不放进 `new()` 的参数：那会改所有构造点（含 10+ 处测试），
    /// 而测试**本来就不该**写聊天记录。用 builder 让「要不要落盘」成为显式选择。
    /// ⭐ 装**同事名册**（#354）—— 「有哪些 agent」。
    ///
    /// ## 为什么走「可选 + 链式装配」
    ///
    /// 跟 [`Self::with_chat_log`] 同一个理由：不动 `new()` 签名，
    /// 又让「没装」是个**显式的 `None`** 而不是猜出来的状态。
    ///
    /// ⚠️ **不装的生产后果**：HUD 里没有 `agents:` 行 ——
    /// agent 不知道自己有几个同事。这不会报错，所以装的时候别忘。
    /// （`AgentInfoSensor` 在只有一个 agent 时也返回空，所以单 agent 用户
    /// 即使没装也看不出差别 —— 但多 agent 时会。）
    pub fn with_agent_roster(mut self, roster: Arc<dyn legion_core::sensing::AgentRoster>) -> Self {
        self.agent_roster = Some(roster);
        self
    }

    /// ⭐ **skills 清单的数据源**（#765）—— 告诉 agent「装了哪些工具书」。
    ///
    /// ## ⚠️ 漏调这一行会怎样
    ///
    /// 感知块里没有 `skills（…）` 那一段 ⇒ agent 不知道自己有 43 本工具书，
    /// 也不会去 `read` 它们。**不报错**，HUD 看起来完全正常。
    /// （`install_sensing` 会 warn，但那条 warn 在日志里很容易被淹。）
    ///
    /// ## ⚠️ 传的是**根目录**，不是扫描结果
    ///
    /// 每轮渲染时现扫（实测 43 本 1.6 ms）—— 因为 agent 会自己往目录里下载，
    /// 缓存会让「新装的 skill」静默不出现。理由见
    /// [`legion_core::sensing::SkillSource`]。
    /// ⭐ **skill 架子**（#765 主根 / #4 生态根 / 随包内置）—— 「装了哪些工具书」。
    ///
    /// ## ⚠️ 漏调这一行会怎样
    ///
    /// 感知块里没有 `skills（…）` 那一段 ⇒ agent 不知道自己有工具书，
    /// 也不会去 `read` 它们。**不报错**，HUD 看起来完全正常。
    /// （`install_sensing` 会 warn，但那条 warn 在日志里很容易被淹。）
    ///
    /// ## ⚠️ 传的是**架子**，不是扫描结果
    ///
    /// 每轮渲染时现扫（实测 43 本 1.6 ms）—— 因为 agent 会自己往目录里下载，
    /// 缓存会让「新装的 skill」静默不出现。理由见
    /// [`legion_core::sensing::SkillSource`]。
    ///
    /// ## ⚠️ 为什么收成一个参数（原 `with_skills_root` + `with_agents_skills_root`）
    ///
    /// 两个 builder 各自只能加一个根，而**根与根之间的拼接**（谁排前面、
    /// 哪几个算漏装）散在 `install_sensing` 和另一侧的 `list_skills` 里。
    /// 加第三个根时两处都得改，漏一处的后果是静默的（见
    /// [`legion_core::skill_shelf`] 模块文档）。
    ///
    /// ⇒ 现在壳里**构造一次** [`legion_core::skill_shelf::SkillShelf`]，
    /// 感知块和 `/` 面板都问它。
    pub fn with_skill_shelf(mut self, shelf: legion_core::skill_shelf::SkillShelf) -> Self {
        self.skill_shelf = Some(shelf);
        self
    }

    /// ⭐ **偏好文件所在目录**（#859）—— 告诉 agent「用户的界面语言是什么」。
    ///
    /// ## ⚠️ 漏调这一行会怎样
    ///
    /// 感知块里没有 `language_fallback:` 那一行 ⇒ agent 不知道用户的语言，
    /// 对着一屏幕中文用英文回（或反过来）。**不报错**，HUD 看起来完全正常。
    /// （`install_sensing` 会 warn，但那条 warn 在日志里很容易被淹。）
    ///
    /// ## ⚠️ 传的是**目录**，不是解析结果
    ///
    /// 每轮现读 `preferences.json` —— 用户切语言不该等重启。
    /// 解析（`system` → 真实语言）走 `sys-locale`，理由见
    /// [`legion_core::sensing::FsLanguageSource`]。
    pub fn with_preferences_root(mut self, root: impl Into<std::path::PathBuf>) -> Self {
        self.preferences_root = Some(root.into());
        self
    }

    /// 偏好目录（`~/.legion`）—— `None` = 没装（测试路径默认）。
    ///
    /// #1678 C2：传呼泵靠它现读 `mailAttachKeepDays`。壳里拿它发生在
    /// `.with_preferences_root(..)` 把值 move 走之后，所以必须有个 getter。
    pub fn preferences_root(&self) -> Option<&std::path::PathBuf> {
        self.preferences_root.as_ref()
    }

    /// ⭐ 接上「用户界面怎么展示文档」（2026-11-23）—— `legion_show` 的 HTML 那条路。
    ///
    /// ⚠️ **必须在 `create` 之前调**（跟 `with_chat_log` 同一个性质）。
    ///
    /// ⚠️ 漏装不报错：工具会返回「这个环境没有界面」—— 那是**对的**（无头环境），
    /// 但生产漏装就变成「agent 说展示了，用户什么都没看见」。
    pub fn with_document_presenter(
        mut self,
        presenter: Arc<dyn legion_core::document::DocPresenter>,
    ) -> Self {
        self.document_presenter = Some(presenter);
        self
    }

    /// ⭐ 接上「todo 写完通知界面」那个口（2026-12-03 阶段三）。
    ///
    /// ⚠️ **必须在 `create` 之前调**（跟 `with_document_presenter` 同一个性质）。
    ///
    /// ⚠️ 漏装不报错：工具照旧写库、agent 照旧觉得成功了 —— 那不是错，
    /// 而是「**用户看不见**」。生产路径漏这一行，症状是「agent 说它加了，
    /// 待办面板上就是没有」，且切走再切回来才有。
    pub fn with_todo_notifier(mut self, notifier: Arc<dyn crate::todo_tool::TodoNotifier>) -> Self {
        self.todo_notifier = Some(notifier);
        self
    }

    /// ⭐ 接上「闹钟写完通知界面」那个口（2026-12-08）。
    ///
    /// ⚠️ **必须在 `create` 之前调**（工具集是建 agent 那一刻装的）。
    ///
    /// ⚠️ 漏装不报错：四条 `legion_schedule_*` 照旧写库、agent 照旧觉得成功了，
    /// **只是用户开着的面板不动**。而闹钟面板是按天铺的网格，少一行不容易被当场发现。
    pub fn with_schedule_notify(
        mut self,
        notifier: Arc<dyn crate::schedule_tool::ScheduleNotifier>,
    ) -> Self {
        self.schedule_notifier = Some(notifier);
        self
    }

    /// ⭐ 接上「开浏览器后让界面开投屏口」那个口（A 方案）。
    ///
    /// ⚠️ **必须在 `create` 之前调**（工具集是建 agent 那一刻装的）。
    /// 漏装不报错：浏览器照开、agent 照旧成功，只是右栏不亮。
    pub fn with_browser_notifier(
        mut self,
        notifier: Arc<dyn crate::browser_tool_ex::BrowserOpenNotifier>,
    ) -> Self {
        self.browser_notifier = Some(notifier);
        self
    }

    /// 接上 **agent 管理**（2026-12-07）—— 建 / 改 / 移除伙伴的工具侧出口。
    ///
    /// ⚠️ **必须在 `create` 之前调**（工具集是建 agent 那一刻装的，晚装不追溯）。
    ///
    /// ⚠️ 传 `None`（默认）⇒ 那个 agent 的工具面里**没有** `legion_agent_*` 四条。
    /// 「谁能管伙伴」这个决定就是这一行 —— 结构上够不到，而不是执行体里判。
    pub fn with_agent_admin(mut self, admin: Arc<dyn legion_core::ports::AgentAdmin>) -> Self {
        self.agent_admin = Some(admin);
        self
    }

    pub fn with_chat_log(mut self, db: Arc<legion_core::db::Db>) -> Self {
        // ⚠️⚠️ **`run_id` 是必须的，不是锦上添花**（2026-10-27 真 bug）。
        //
        // 上游 `turn_id` 是**实例内自增**（`host.rs::turn_key` 注释写明）。
        // 而 `chat_turn.id` 是 `{agent}#{turn_id}` ⇒ **重启后 turn_id 从 1 重来，
        // id 和上次运行撞主键** ⇒ `append_turn` 的幂等逻辑认为「这轮存过了」
        // ⇒ **静默丢弃整轮对话**（不报错、不写库）。
        //
        // ⇒ id 里加一个「本次运行」的标识。用启动毫秒时间戳，天然全局唯一。
        //
        // ⚠️ 聊天记录和工具审计**必须用同一个 run_id**，否则
        // `chat_tool_call.turn_id` 关联不上 `chat_turn.id`。
        let run_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis().to_string())
            .unwrap_or_else(|_| "0".into());
        self.chat_log = Some(ChatLogTarget {
            db,
            agent_id: String::new(), // 每个 agent 单独填（见 create）
            run_id,
        });
        self
    }

    /// ⭐ **装上「调工作台工具」的通道**（2026-11-02，MCP 接线）。
    ///
    /// ## 谁调它
    ///
    /// 壳（Tauri 层）—— 因为它手里才有 `McpManager`（真正持有 MCP 连接的东西）。
    /// `legion-ides` **不许 import tauri**，所以只能由壳把这个 trait 对象递进来。
    ///
    /// ## ⚠️ 为什么不是 `create(spec)` 的参数
    ///
    /// 跟 `with_chat_log` 同一个判据：**它是平台能力，不是每个 agent 的属性**。
    /// 底下是同一批 MCP 连接，所有 agent 共用一条通道；
    /// 「这个 agent 挂了哪些」才在 `spec.workbenches` 里（每个 agent 不同）。
    ///
    /// 拆开的好处：没有 MCP 能力的环境（全部测试路径）不用构造假的 caller。
    ///
    /// ## ⚠️ 必须在 `create` 之前调
    ///
    /// 晚调不会追溯已有 agent —— 工具集是建 agent 那一刻装好的。
    pub fn with_workbench_caller(mut self, caller: Arc<dyn legion_core::WorkbenchCaller>) -> Self {
        self.workbench_caller = Some(caller);
        self
    }

    /// 装上「MCP 工具从哪来」—— 生产是 `ManagerMountSource`（包 `McpManager`）。
    ///
    /// ⚠️ **必须在 `create` 之前调**（hook 是建 agent 时装的）。
    pub fn with_mount_source(
        mut self,
        source: Arc<dyn crate::workbench_refresh::MountSource>,
    ) -> Self {
        self.mount_source = Some(source);
        self
    }

    /// 装上 **MCP 启动器** —— HUD 靠它报每个 server 的状态（issue #173）。
    ///
    /// ## 传什么
    ///
    /// 生产路径传壳里那个 `Arc<Mutex<McpManager>>`（跟 `ManagerMountSource` 里
    /// 是**同一个实例**，不是新造的）。
    ///
    /// ## ⚠️ **必须在 `create` 之前调**
    ///
    /// sensor 是建 agent 时装进 hook 列表的，晚调不追溯已有 agent
    /// （跟 `with_mount_source` / `with_chat_log` 同一个坑）。
    ///
    /// ## ⚠️ 不装的后果（不报错，只是看不见）
    ///
    /// agent 的 HUD 里**不会有 `mcp:` 行** —— 它不知道自己挂了哪些 MCP，
    /// 也就不会主动说「这个工具我没装上」。
    ///
    /// ⚠️ 这与「它真的没有 MCP」在 HUD 里长得一模一样 —— 所以
    /// `install_sensing` 在 `None` 时会 warn（判据见坑⑦）。
    /// ## ⚠️ 为什么 `dir` 跟 `manager` 在**同一个口子**（而不是两个 builder）
    ///
    /// 它们服务同一件事（agent 管理 MCP）：manager 管进程、dir 管配置文件。
    /// 拆成两个 `Option` builder，漏掉一个就是**静默失效**
    /// —— 正是坑⑦（`with_mount_source` 漏调）那类。
    ///
    /// 判据：**要么做成必选参数，要么让它们必须一起传。**
    pub fn with_mcp(
        mut self,
        manager: Arc<Mutex<legion_core::McpManager>>,
        dir: impl Into<std::path::PathBuf>,
    ) -> Self {
        self.mcp = Some(manager);
        self.mcp_dir = Some(dir.into());
        self
    }

    /// ⭐ **装上 `legion_mcp action=auth` 的依赖**（#1615）。
    ///
    /// 两样都是壳注入的：进程里那**唯一一个** `AuthCoordinator`（跟 `mcp_begin_auth` 同一份）
    /// 和 [`legion_core::ports::UrlOpener`] 的壳实现。
    ///
    /// ⚠️ 漏调 ⇒ `action=auth` 如实回「这个环境不支持 auth」（不静默成功）。
    pub fn with_mcp_auth(mut self, deps: Arc<crate::mcp_manager_tool::McpAuthDeps>) -> Self {
        self.mcp_auth = Some(deps);
        self
    }

    /// ⭐ 接上「装 / 卸 MCP server 后通知界面刷新」那个口（#1691）。
    ///
    /// ⚠️ **必须在 `create` 之前调**；漏装不报错，只是右栏启动台不刷。
    /// 跟 `with_todo_notifier` 完全同构。
    pub fn with_mcp_notifier(
        mut self,
        notifier: Arc<dyn crate::mcp_manager_tool::McpChangedNotifier>,
    ) -> Self {
        self.mcp_notifier = Some(notifier);
        self
    }

    /// ⭐ **注册**：这个 agent 现在「拥有」这个 MCP server。
    ///
    /// ## ⚠️ 注册 ≠ 生效
    ///
    /// 这个调用**不碰 toolset**。真正装工具发生在**下一个 turn 开始**
    /// （`WorkbenchRefreshHook`）。
    ///
    /// ## 为什么不实时生效
    ///
    /// ① `tools` 数组在 hashed request prefix 最前面 ⇒ turn 中间改它，
    ///    **整个 prompt cache 全废**
    /// ② turn 内 `specs()` 每个 iter 重读 ⇒ 实时改会让**同一轮里前后两 iter
    ///    看到不同的工具集**，而 LLM 上下文里还带着旧 schema 的 tool_calls
    ///
    /// ⇒ **在 turn 边界对齐，一个 turn 内工具集完全稳定。**
    ///
    /// （Anthropic 的 `tool_addition` / `tool_removal` 也是这么定的。）
    /// ## ⚠️ 返回 `Err` 的一种情况：**没装 `mount_source`**
    ///
    /// 那意味着 turn 开始的刷新 hook 根本没装上 ⇒ 注册表记了也没人用
    /// ⇒ 「打开了工作台，agent 还是看不见工具」，**而且不报错**。
    ///
    /// 我第一版就漏了 `with_mount_source`，慢通道实测才发现（t1 说
    /// schema 里没有 stopwatch）。**接线断了必须能看见，不能静默。**
    pub fn attach_workbench(&self, agent_id: &str, server_id: &str) -> Result<(), String> {
        if self.mount_source.is_none() {
            return Err(format!(
                "这个 host 没装 mount_source（MCP 工具从哪来）—— \
                 工作台热拔插不会生效。\n\
                 修法：构造 host 时调 `.with_mount_source(...)`（见 agent_cmds.rs）。\n\
                 （agent={agent_id} server={server_id} 已记进注册表，但没有 hook 会用）"
            ));
        }
        let mut r = self.mcp_registry.lock().unwrap();
        r.attach(
            agent_id,
            server_id,
            legion_core::domain::mcp::ToolFilter::default(),
        );
        Ok(())
    }

    /// ⭐ **注销**：这个 agent 不再拥有这个 server。
    ///
    /// 返回「本来有没有」—— 调用方靠它区分「真关掉了」和「本来就没开」。
    pub fn detach_workbench(&self, agent_id: &str, server_id: &str) -> bool {
        let mut r = self.mcp_registry.lock().unwrap();
        r.detach(agent_id, server_id)
    }

    /// 这个 agent 现在拥有哪些 server（诊断 / 测试用）
    /// ⭐ **注册表句柄**（`Arc` clone）—— 给壳把 TTL 续期接进执行通道（#314 批 3）。
    ///
    /// ## 为什么要把这个口子开出来
    ///
    /// `ManagerMountSource` 在壳里造（它要 manager），但注册表住在 host 内部。
    /// 而「工具被调过 ⇒ 续期」需要两边都够得着 —— 壳拿不到注册表就没法续。
    ///
    /// ⚠️ 返回的是 **clone 的 Arc，不是拷贝**：改它就是改真的那张表。
    pub fn mcp_registry(&self) -> Arc<Mutex<crate::mcp_registry::McpRegistry>> {
        Arc::clone(&self.mcp_registry)
    }
    pub fn registered_servers(&self, agent_id: &str) -> Vec<String> {
        self.mcp_registry.lock().unwrap().servers_of(agent_id)
    }

    /// 某个 agent 的 toolset 句柄（诊断用：看现在真装了哪些工具）
    pub fn toolset_of(&self, agent_id: &str) -> Option<ides_core::tool::ToolSet> {
        self.toolsets.lock().unwrap().get(agent_id).cloned()
    }

    /// 把 `spec.workbenches` + 平台通道 汇成装配用的绑定。
    ///
    /// ## 两个都为真才给 `Some`
    ///
    /// | mounts | caller | 结果 |
    /// |---|---|---|
    /// | 有 | 有 | ✅ 装配 |
    /// | 有 | 无 | ❌ 不装（**装了也调不通**，只会给 agent 一堆假工具） |
    /// | 无 | 有 | ❌ 不装（这个 agent 没挂工作台） |
    ///
    /// ⚠️ 「有 mounts 没 caller」这个组合是**该报错的配置错**，但这里选择**静默不装**
    /// 而不是 panic —— 因为它是平台装配顺序问题，不该让 agent 起不来。
    /// 排查手段：终端会有 `[legion]` 日志（见 `create` 里的装配日志）。
    fn workbench_binding(
        &self,
        spec: &legion_core::AgentSpec,
    ) -> Option<crate::workbench_tool::WorkbenchBinding> {
        if spec.workbenches.is_empty() {
            return None;
        }
        let caller = self.workbench_caller.as_ref()?;
        Some(crate::workbench_tool::WorkbenchBinding {
            mounts: spec.workbenches.clone(),
            caller: Arc::clone(caller),
        })
    }

    /// ⭐ 写入「用户现在在看哪个 agent」（issue #145 §9.2）。
    ///
    /// ## 谁调它
    ///
    /// 壳的 IPC 命令 `set_active_agent`（前端 `selectAgent` 时 `invoke`）。
    ///
    /// ## ⚠️ 为什么不存「当前位置」而是「当前 agent id」
    ///
    /// 因为 agent **不该知道别的 agent 是谁**（最小暴露，煊 2026-10-31 拍板）。
    /// 它只需要回答一个问题：**用户是不是在我的会话里**。
    /// 比较在这里做（`t2 != t1`），而不是把 t1 的名字递过去。
    ///
    /// ## ⚠️ 传 `None` = 「又不知道了」，不是「用户不在」
    ///
    /// （比如窗口失焦 —— 那一版还没接，但契约先留好。）
    /// 两者后果相反：`Unknown` 时 agent 按默认行事（正常对话），
    /// 若当成「不在」，正在跟用户聊天的 agent 会**不说话**。
    pub fn set_active_agent(&self, agent_id: Option<impl Into<String>>) {
        self.active_agent.set(agent_id.map(Into::into));
        // ⚠️ 这条日志**必须留**：它是「前端上报真到了后端」的唯一证据。
        //
        // 前端 `invoke` 成功只说明命令送到了 —— 不代表这里收到了、存对了。
        // 排查「为什么 t2 不知道用户不在」时，先看这行有没有打：
        //   - 没打 ⇒ 前端没发 / IPC 断了
        //   - 打了但值不对 ⇒ 前端传错了
        //   - 打了且对 ⇒ 问题在 sensor 或注入侧
        //
        // （频率很低：用户切会话才一次，不是每轮都打。）
        tracing::info!(
            target: "legion::sensing",
            active_agent = ?self.active_agent_id(),
            "用户注意力切换"
        );
    }

    /// 读当前「用户在看谁」（调试 / 测试用）。
    pub fn active_agent_id(&self) -> Option<String> {
        use legion_core::sensing::ActiveAgentSource;
        self.active_agent.active_agent_id()
    }

    /// ⭐ #1668：前端 `setWorkbenchContext` 写入的落点。
    ///
    /// 覆盖式 + seq 单调（判据在 core 的 `MemoryWorkbenchContext::set`）。
    /// ⚠️ 日志必须留：这是「前端上报真到了后端」的唯一证据（同 set_active_agent）。
    pub fn set_workbench_context(&self, agent_id: &str, text: &str, seq: u64) {
        self.workbench_context.set(agent_id, text, seq);
        tracing::debug!(
            target: "legion::sensing",
            agent = %agent_id,
            seq,
            "工作台上下文快照更新"
        );
    }

    // ───────────── 用户在场（issue #155） ─────────────

    /// ⭐ 前端报「用户刚有真实交互」（DOM 事件节流后）。
    ///
    /// ## ⚠️⚠️ 什么算「真实交互」—— 这条界得写死
    ///
    /// | 来源 | 算不算 | 为什么 |
    /// |---|---|---|
    /// | 用户真按键 / 真点鼠标 / 真滚轮 | ✅ | 这就是人 |
    /// | **agent 自己发的合成事件**（CDP / `dispatchEvent`） | ✅ **也算了** | 见下 |
    ///
    /// 合成事件在**应用层**发，浏览器一律照常触发 DOM 监听 ⇒ 前端分不出。
    /// 但这**不是漏洞**：合成事件也意味着「有个 agent 在驱动这个窗口」，
    /// 而这只在有人在用 legion 时才会发生（实测：CDP 打字 22 字符，
    /// `HIDIdleTime` 增量 13.46s 与墙钟完全一致 ⇒ 系统层没被骗）。
    ///
    /// ⚠️ 真正的边界是**另一个方向**：本方法**不覆盖**「用户在前台别的 app 里打字」
    /// —— 那正是这个功能要判成 `Away` 的事。
    ///
    /// ⚠️ 不打日志：高频（最多 5 秒一次），会淹没 `set_active_agent` 那行。
    pub fn report_user_activity(&self) {
        self.user_presence.report_activity();
    }

    /// 前端报窗口可见性（`visibilitychange`）。
    ///
    /// ⚠️ `None` = 「又说不上来了」，不是 `false`。
    pub fn set_user_visible(&self, visible: Option<bool>) {
        self.user_presence.set_visible(visible);
    }

    /// 用户从菜单里选「离开 / 在场」。
    ///
    /// ⚠️ **不自动撤销**（煊 2026-11-26 拍板，按 Slack 语义）——
    /// 之后 `report_user_activity` 不会把它清掉，详见
    /// `MemoryUserPresence::report_activity` 的注释。
    pub fn set_user_manual_away(&self, away: bool) {
        self.user_presence.set_manual_away(away);
        tracing::info!(target: "legion::sensing", away, "用户手动设置在场状态");
    }

    /// 改「多久没交互算离开」。
    ///
    /// ⚠️ **内部再钳一次**（`clamp_threshold_secs`）—— 不信任调用方。
    /// 这条不是洁癖：设置页滑块将来换成手填输入框时，
    /// 传个 `0` 进来会让用户一动不动的瞬间就被判成离开。
    pub fn set_user_idle_threshold(&self, secs: u64) {
        let clamped = legion_core::sensing::clamp_threshold_secs(secs);
        self.user_presence.set_threshold_secs(clamped);
    }

    /// 此刻的在场快照（调试 / 测试 / IPC 读回用）。
    pub fn user_presence_snapshot(&self) -> legion_core::sensing::PresenceSnapshot {
        use legion_core::sensing::UserPresenceSource;
        self.user_presence.snapshot()
    }

    /// 手动「离开」标记（菜单画勾用）。
    pub fn user_manual_away(&self) -> bool {
        self.user_presence.manual_away()
    }

    /// 当前阈值秒数（设置页显示用）。
    pub fn user_idle_threshold_secs(&self) -> u64 {
        self.user_presence.threshold_secs()
    }

    /// ⭐ **每个 agent 攒了多少条记忆**（issue #443）—— 「等级 / 经验条」的数据源。
    ///
    /// ## 为什么走这里，而不是另开一条「去数一下」的路
    ///
    /// `memory.redb` **有文件锁**，agent 活着时它已经被持有 ——
    /// 从外面再 `open` 一次就是 `Database already open. Cannot acquire lock.`。
    /// 所以必须**走实例里已经持有的那个查询面**
    /// （`LegionMemoryView::rem_count()` → `Arc<dyn MemoryQuery>`，
    ///  跟 `memory_status` 工具用的是同一个方法）。
    ///
    /// ## 为什么返回 `(id, Option<usize>)` 而不是只返回数
    ///
    /// `None` = **不知道**（这个 agent 还没 create，或者数失败了）。
    ///
    /// ⚠️ 不能把 `None` 在开成 0 —— 「新 agent 还没记忆」和「读不出来」
    /// 是两件事，前者是真实状态，后者是错误。编成 0 会让界面显示 Lv.0，
    /// 而实际可能是个几百条条的老 agent 读挂了。
    ///
    /// ⚠️ 只返回**本进程 create 过的** agent —— 没 create 的没有 Entry，
    /// 也就没有把手。这是诚实的（前端拿到 `None` 就不显示 Lv）。
    /// 若要「全部 agent 都有 Lv」，得先把预创建接回去（`agentPrewarm`）。
    pub fn memory_counts(&self) -> Vec<(String, Option<usize>)> {
        let guard = self.lock();
        guard
            .iter()
            .map(|(id, e)| {
                // ⚠️ 单条读数失败不能拖垮整批 —— 其他 agent 的等级还是得显示。
                let count = match e.memory.rem_count() {
                    Ok(n) => Some(n),
                    Err(err) => {
                        tracing::warn!(agent = %id, %err, "数记忆条数失败（该 agent 的等级暂不显示）");
                        None
                    }
                };
                (id.clone(), count)
            })
            .collect()
    }

    /// 有没有别的 agent 已经占了这个 home？
    ///
    /// 判据用**路径相等**（不做 canonify）：
    /// 同一个 `AgentSpec.home` 字面值重复已经能拦住真实错误；
    /// canonify 会碰磁盘（O(n) 次 syscall）且对不存在的路径会失败。
    fn same_home_agent(&self, spec: &AgentSpec) -> Option<String> {
        let guard = self.lock();
        guard
            .iter()
            .find(|(id, e)| id.as_str() != spec.id() && e.home == spec.home())
            .map(|(id, _)| id.clone())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        // ⚠️ 用 `unwrap_or_else(|e| e.into_inner())` 而不是 `unwrap()`：
        //    某个线程 panic 带着锁死了，不该让整个 host 跟着不可用
        //    （数据可能不一致，但「永久卡死」比「可能不一致」更糟）。
        self.agents.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl AgentHost for IdesAgentHost {
    /// handle = agent id（= profile 名 = 房间名，三者 1:1）。
    type Handle = String;

    fn create(
        &self,
        spec: &AgentSpec,
        sink: Arc<dyn AgentEventSink>,
    ) -> Result<Self::Handle, HostError> {
        // ── ① 两个 LLM 客户端 ──
        //
        // ⭐ **不是优化，是隔离**（见 [`LlmRole`]）：
        //   · 对话 client：用户配的 effort，超时可以短（用户等着）
        //   · 提炼 client：**effort 锁 low**，超时必须长（跑完才准）
        //
        // ⚠️ 复用一套的代价（`hermes-rs-ides` #516 的实账）：
        //    提炼是长请求，会占住共享连接池 ⇒ **主对话排队等它**。
        //    这不是「内存多占一点」，是「用户说话要等提炼跑完」。
        //
        // ⚠️ 建两个 client 的开销很小：`ChatClient` 内部是 reqwest Client，
        //    连接池 per-client 且 **lazy 建连** ⇒ 只是「两个首次请求各握一次手」，
        //    之后各自复用。换来的是一条腿瘸了不影响另一条。
        let chat_llm = (self.llm_factory)(spec, LlmRole::Chat)?;
        let refine_llm = (self.llm_factory)(spec, LlmRole::Refine)?;

        // ── ② 防御：同一个 home 不能给两个 agent ──
        //
        // ⚠️ home 是「房间」，里面有 `memory.redb`，而 redb **有文件锁**：
        //    第二个 agent 用同一个 home 会报
        //    `Database already open. Cannot acquire lock.`
        //
        //    那句话对「两个 agent 共用一个房间」这个错误**毫无解释力** ——
        //    用户/开发者看到只会以为「库坏了」。
        //    ⇒ 在这里先拦一道，把错误说成人话。
        //
        //    （2026-10-24 我自己写测试时就撞了这个，当时的报错完全没提「共用 home」。）
        if let Some(dup) = self.same_home_agent(spec) {
            return Err(HostError::Kernel(format!(
                "agent「{}」和「{}」用了同一个 home（{}）。\
                 一个 home 只能给一个 agent —— 里面是 memory.redb，redb 有文件锁，\
                 共用会在第二次打开时失败。给每个 agent 一个独立目录。",
                spec.id(),
                dup,
                spec.home().display()
            )));
        }

        // ── ③ 记忆库：<home>/memory.redb ──
        //
        // ⚠️ 用 `spec.home` 而不是自己去算 `~/.legion/profiles/<id>` ——
        //    home 是**契约给的**，由平台决定（可能被测试指到临时目录）。
        //    自己去算路径 = 绕过契约，测试就没法隔离了。
        //
        // ⚠️ 这里传的是 **refine_llm**（提炼专用），不是 chat_llm。
        //    传错 = 提炼跟着对话的 effort 走 = 用户调 high 时提炼也 high = 慢 + 写小作文。
        let db = memory_db_path(spec.home());
        // ⭐ 用 `open_memory_full`（不是 `open_memory`）—— 这里要**同时**拿到
        //    记忆本体和它的只读视图：本体给 agent，视图给记忆三件套。
        //    只有这一处能拿到（`store` 只在这里手上），见 `open_memory_full` 的文档。
        let opened = open_memory_full(&db, refine_llm)
            .map_err(|e| HostError::Kernel(format!("开记忆库失败: {e}")))?;

        // ── ③ 装 sink 壳（长期存在，每次 run 换投递口）──
        //
        // ⚠️ 必须在装 agent **之前**建好 —— builder 是消费 `self` 的，
        //    一旦 `Arc::new(agent)` 之后就再也装不上了。
        let emitter = Arc::new(Emitter::new(spec.id().to_string(), sink));

        // ⭐ 工具审计：包一层 sink 装饰器（把 ToolStart/ToolComplete 落库）。
        //
        // ⚠️ 只包 `EventSink`，不包 `ScopedDeltaSink` —— 审计只关心工具事件，
        //    逐字增量照旧走 `emitter`（多包一层会让每个 delta 都过一道，
        //    没有收益）。
        //
        // ⚠️ 下游仍然是 `emitter` —— 装饰器**必须原样转发**，
        //    否则前端看不到工具卡片了。
        let event_sink: Arc<dyn ides_core::event::EventSink> = match &self.chat_log {
            Some(t) => Arc::new(crate::tool_audit::ToolAuditSink::new(
                emitter.clone(),
                t.db.clone(),
                spec.id().to_string(),
                // ⚠️ 和聊天记录用同一个 run_id（关联靠它）
                t.run_id.clone(),
            )),
            None => emitter.clone(),
        };

        // ── ④ 组装（含流式）──
        //
        // ⚠️ 这里传的是 **chat_llm**（对话专用）。
        //    agent 对话走它 → `complete_stream()`；gnm 提炼走 memory 里那个 refine client。
        //    两套连接池分开，互不排队。

        // ⭐ 工作台绑定（借用 `spec` 和 `self`，都是不可变借）
        //
        // ⚠️ 必须在 `assemble_streaming` 之前：工具集是在那里装好的，
        //    晚一步就只能重建 agent（那是另一条路，见文件头的「热拔插」TODO）。
        let workbench_binding = self.workbench_binding(spec);
        if workbench_binding.is_some() {
            eprintln!(
                "[legion] agent `{}` 挂上工作台 {} 个",
                spec.id(),
                spec.workbenches.len()
            );
        } else if !spec.workbenches.is_empty() {
            // ⚠️ 有 mounts 没 caller —— 这是装配顺序问题，值得喊一声
            //    （静默的话表现就是「工作台工具在列表里但调不通」）
            eprintln!(
                "[legion] ⚠️ agent `{}` 有 {} 个工作台但没装 caller ⇒ 工作台工具不会出现在工具集里",
                spec.id(),
                spec.workbenches.len()
            );
        }

        // ⭐ **造 toolset 句柄 + 刷新 hook**（2026-11-02）
        //
        // 顺序上要**先造 toolset**（hook 要它的 clone），但 toolset 是在
        // `assemble_streaming` 内部造的 —— 所以这里先做一个占位，
        // 装配完再把 `assembled.toolset` 存起来。
        //
        // ⚠️ hook 自己也必须在 `Arc::new(agent)` 之前装 ⇒ 它的 toolset 得是
        //    「assemble 内部造的那一个」。所以这里用 `Option` 传下去，
        //    由 assemble 在造好 toolset 之后**自己**构造 hook。
        //
        // 判据：**hook 必须和 toolset 是同一个实例**，否则它改的是另一张表。
        let refresh_spec = self
            .mount_source
            .as_ref()
            .map(|src| crate::assembly::RefreshSpec {
                agent_id: spec.id().to_string(),
                registry: self.mcp_registry.clone(),
                source: src.clone(),
                // ⚠️ 传的是**目录**：hook 每 turn 现读 attach TTL（#1135）。
                //    漏装（None）⇒ 永久不摘，跟「用户没设」同效。
                prefs_root: self.preferences_root.clone(),
            });

        let assembled = assemble_streaming_with_refresh(
            crate::assembly::AssembleOpts {
                llm: chat_llm,
                system_prompt: system_prompt_for(spec),
                memory: opened.memory,
                // ⭐ 记忆工具的只读视图（`Some` ⇒ 装 recall_memory / read_memory / memory_status）
                //
                // ⚠️ `clone()` 在这里是**必须的**，不是浪费：原值要往下交给
                //    `Entry`（给「等级」数条数用）。内部只有一个 `Arc`，clone 是廉价的。
                memory_view: Some(opened.view.clone()),
                events: event_sink, // 事件过审计
                // ⭐ 身份从这直接进去（issue #222）：`id` / `home` / `workspace` 一起，
                //    不再「只挑 workspace」⇒ 工具层永远问得到「我是谁」
                agent: spec.identity().clone(),
                // ⭐⭐ **git 提交签名邮箱**（`legion.toml` 的 `git_email`）
                //
                // ⚠️ 它不是 `identity` 的一部分（那是「换掉 = 换人吗？」的边界）：
                //    换邮箱不换人。它从 `AgentSpec` 来，跟 personality 归一类。
                //
                // `None` = 没配过 ⇒ `bash` 回落 `{id}@legion.local`（老行为）。
                git_email: spec.git_email().map(str::to_string),
                // ⭐⭐ **凭据归属**（#848）—— 跟着 `git_email` 走同一条链：
                //    legion.toml → AgentSpec → AssembleOpts → LegionScope → BashTool
                //
                // ⚠️ 两个字段都**不能从 `git_email` 推**：
                //    `tckm_paxc@…` 推不出登录名 `tckm.paxc`；
                //    host 还得是 insteadOf 改写之后那个（写域名不生效）。
                git_username: spec.git_username().map(str::to_string),
                git_remote_base: spec.git_remote_base().map(str::to_string),
                // ⭐ 聊天记录落盘（生产路径靠它；`None` 时 hook 不装）
                chat_log: self.chat_log.as_ref().map(|t| ChatLogTarget {
                    db: t.db.clone(),
                    agent_id: spec.id().to_string(),
                    // ⚠️ run_id 必须**原样透传**（同一个运行内所有 agent 共用），
                    //    否则聊天记录和工具审计的 turn_id 拼法不一致、关联不上。
                    run_id: t.run_id.clone(),
                }),
                // ⭐ 感知：「用户是不是在看**这个** agent」（issue #145 §9.2）
                //
                // ⚠️ 状态源是**共享的**（`self.active_agent.clone()`）——
                //    所有 agent 看同一份，否则 t2 永远不知道 t1 被选中。
                sensing: Some(crate::assembly::SensingTarget {
                    agent_id: spec.id().to_string(),
                    active_agent: self.active_agent.clone(),
                    // ⭐ 用户在场（#155）—— 同样是**共享的**（`clone`）。
                    user_presence: self.user_presence.clone(),
                    // ⭐ skills 架子（#765 主根 / #4 生态 / 内置）。
                    //    `None` = 测试路径，install_sensing 会 warn。
                    skill_shelf: self.skill_shelf.clone(),
                    // ⭐ 语言偏好（#859）。同样是 `None` = 测试路径。
                    preferences_root: self.preferences_root.clone(),
                    // ⭐ HUD 的 MCP 清单（issue #173）
                    //
                    // ⚠️ 它要**两个**东西：注册表（有哪些）+ 启动器（什么状态）。
                    //    只看注册表的话所有 server 都会显示 `stopped` ——
                    //    而「failed: <why>」恰恰是最有价值的那一档（判据 A）。
                    mcp_inventory: self.mcp.as_ref().map(|m| {
                        Arc::new(crate::mcp_inventory::RegistryInventory {
                            registry: self.mcp_registry.clone(),
                            manager: Arc::clone(m),
                        })
                            as Arc<dyn legion_core::sensing::McpInventorySource>
                    }),
                    // ⭐ 同事名册（#354）—— 由壳装进来；没装就是 `None`
                    agent_roster: self.agent_roster.clone(),
                    // ⭐ 同事态势（#354）—— **进程内查**（AGENTS.md §1.1：
                    //    状态一致性要求读平台状态的一方必须进程内）。
                    //
                    // ⚠️ 闭包持有 `agents` 的 Arc 句柄 —— 所以上面那个字段
                    //    必须是 `Arc<Mutex<..>>`：`create(&self, ..)` 里的
                    //    `&self` 借不进 `'static` 闭包。
                    agent_activity: {
                        // 先把 Arc 句柄拿出来，再进闭包（闭包要 'static）
                        let agents = Arc::clone(&self.agents);
                        let probe =
                            crate::sensing_sources::HostAgentActivity::new(move |id: &str| {
                                agents
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .get(id)
                                    .map(|e| e.runtime.is_busy())
                                    // ⚠️ 查不到 = 不忙（`is_busy` 的语义就是「没有 agent ⇒ 不忙」）
                                    .unwrap_or(false)
                            });
                        Some(Arc::new(probe) as Arc<dyn legion_core::sensing::AgentActivitySource>)
                    },
                    // ⭐ **自己的等级**（#528）—— 只查自己那一个 id 的条数。
                    //
                    // ⚠️ 走的是 host 里**已经持有的那个查询面**
                    //    （`Entry.memory` → `MemoryQuery::rem_count()`），
                    //    不是另开一条去 open `memory.redb` 的路 —— 那会撞文件锁
                    //    （见 `memory_counts()` 的注释）。
                    //
                    // ⚠️ 查不到（没 create / 读失败）⇒ `None` ⇒ sensor 一个字都不注入，
                    //    绝不退化成 Lv.0。
                    agent_memory: {
                        let agents = Arc::clone(&self.agents);
                        let probe =
                            crate::sensing_sources::HostAgentMemoryCount::new(move |id: &str| {
                                agents
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .get(id)
                                    .and_then(|e| match e.memory.rem_count() {
                                        Ok(n) => Some(n),
                                        Err(err) => {
                                            // ⚠️ 读失败不能拖垮整轮感知 —— 只是这一行不出现
                                            tracing::warn!(
                                                agent = %id,
                                                %err,
                                                "数记忆条数失败（本轮感知不会有等级）"
                                            );
                                            None
                                        }
                                    })
                            });
                        Some(Arc::new(probe) as Arc<dyn legion_core::sensing::AgentMemorySource>)
                    },
                    // ⭐ 我的 todo（2026-12-06）—— 走 host 已持有的**同一个 db**
                    //    （todo / chat_log / mail 共用一份 Arc<Db>，见 main.rs::TodoDb）。
                    //
                    // ⚠️ 读失败 log + 返回空，不拖垮整轮感知；分桶在 core 纯函数做。
                    todo_source: self.chat_log.as_ref().map(|t| {
                        let db = Arc::clone(&t.db);
                        let db_for_lists = Arc::clone(&t.db);
                        Arc::new(crate::sensing_sources::DbTodoSource::new(
                            move |_agent_id: &str| {
                                let all = match legion_core::todo::query_items(
                                    &db,
                                    &legion_core::domain::todo::TodoQuery {
                                        include_done: true,
                                        ..Default::default()
                                    },
                                ) {
                                    Ok(items) => items,
                                    Err(err) => {
                                        tracing::warn!(
                                            target: "legion::sensing",
                                            %err,
                                            "读 todo 感知失败 —— 这个 agent 的 HUD 里不会有活"
                                        );
                                        return vec![];
                                    }
                                };
                                all.into_iter()
                                    .map(|it| legion_core::sensing::TodoBrief {
                                        id: it.id,
                                        content: it.content,
                                        status: it.status,
                                        assignee: it.assignee,
                                        created_by: it.created_by,
                                    })
                                    .collect()
                            },
                            // ⭐ 列表目录（#1442）：复用同一个 `todo::tree()`，跟
                            //    `legion_todo_groups` 同源，不造第二份真相。groups + ungrouped 全列。
                            move || {
                                let tree = match legion_core::todo::tree(&db_for_lists) {
                                    Ok(t) => t,
                                    Err(err) => {
                                        tracing::warn!(
                                            target: "legion::sensing",
                                            %err,
                                            "读 todo 列表目录失败 —— 这个 agent 的 HUD 里不会有可选列表"
                                        );
                                        return vec![];
                                    }
                                };
                                let mut lists: Vec<legion_core::domain::todo::TodoListBrief> =
                                    tree.groups.into_iter().flat_map(|g| g.lists).collect();
                                lists.extend(tree.ungrouped);
                                lists
                            },
                        )) as Arc<dyn legion_core::sensing::TodoSource>
                    }),
                    // ⭐ 我的部门白板（#1748）—— 跟 todo 走同一个 db（chat_log / todo / mail 共用一份 Arc<Db>）。
                    //
                    // ⚠️ 读失败/不在任何部门由 DbBoardSource 自己吞（log + 不出行）—— 不拖垮整轮感知。
                    board_source: self.chat_log.as_ref().map(|t| {
                        Arc::new(crate::sensing_sources::DbBoardSource::new(Arc::clone(
                            &t.db,
                        ))) as Arc<dyn legion_core::sensing::BoardSource>
                    }),
                    // ⭐ #1668：工作台上下文快照源 —— 共享的 per-agent map（clone）。
                    workbench_context: Some(self.workbench_context.clone()),
                }),
                // ⭐ 工作台（2026-11-02 接线）：`mounts` 来自 spec，`caller` 来自 host
                workbenches: workbench_binding,
                // ⭐ turn 开始刷新的「原料」—— assemble 拿到 toolset 后自己造 hook
                workbench_refresh: refresh_spec,
                // ⭐ 联网开关（#855）—— 开关状态**不在这里读**（用户可能随时点），
                //    只把「去哪儿读」交给 assembly 造出来的 hook。
                //
                // ⚠️ `Roots::detect()` 在这儿只调一次，跟别处一样（#2386 那条纪律）。
                websearch: Some(crate::assembly::PaidCapabilitySpec {
                    data_root: legion_core::Roots::detect().data().to_path_buf(),
                }),
                // ⭐ 调研（#867）—— 跟上面**同一个 data_root，但是两份独立配置**。
                //
                // ⚠️ 写两遍 `Roots::detect()` 看着像重复，但它们是两件事：
                //    一个是「联网开关去哪儿读」，一个是「调研开关与落盘去哪儿」。
                //    合成一个变量的代价：将来如果有一个想要、一个不要（比如只接了
                //    联网的旧构建），就得回来拆。两行比一次拆便宜。
                datapro: Some(crate::assembly::PaidCapabilitySpec {
                    data_root: legion_core::Roots::detect().data().to_path_buf(),
                }),
                // ⭐ 媒体三件套（#1490 ASR / TTS / OCR）—— 三个工具共一个开关。
                //
                // ⚠️ 又是第三次 `Roots::detect()`：跟上面同一判据（各管各的“去哪儿读”）。
                //    合成一个变量的代价是将来想摘掉其中一个就得回来拆。
                media: Some(crate::assembly::PaidCapabilitySpec {
                    data_root: legion_core::Roots::detect().data().to_path_buf(),
                }),
                // ⭐ 界面展示口（2026-11-23）—— `legion_show` 的 HTML 那条路靠它。
                //    `None`（测试/探针的 host）⇒ 工具如实返回「没界面」。
                docs: self.document_presenter.as_ref().map(Arc::clone),
                // ⭐ todo 改完通知界面（2026-12-03）—— `None` ⇒ 不发事件。
                todo_notify: self.todo_notifier.as_ref().map(Arc::clone),
                // ⭐ 闹钟同理（2026-12-08）—— `None` ⇒ 不发事件（测试/探针）。
                schedule_notify: self.schedule_notifier.as_ref().map(Arc::clone),
                // ⭐ MCP 清单变更通知（#1691）—— `None` ⇒ 不通知（测试/探针）。
                mcp_notify: self.mcp_notifier.as_ref().map(Arc::clone),
                // ⭐ 浏览器开屏通知（A 方案）—— `None` ⇒ 不通知（测试/探针）。
                browser_notify: self.browser_notifier.as_ref().map(Arc::clone),
                // ⭐ agent 管理（2026-12-07）—— 没装 ⇒ 四条工具不出现（不是调不通）
                agent_admin: self.agent_admin.as_ref().map(Arc::clone),
            },
            emitter.clone(), // delta（逐字）不过审计
        );

        // ⭐⭐ **`legion_mcp`**（issue #175）—— agent 自己装 / 卸 / 挂 / 摘 MCP。
        //
        // ## ⚠️ 为什么在这里 add，而不是让 `assemble` 的 scope 带上 MCP 能力
        //
        // `assemble_*` 有 **26 个调用点**（2026-11-06 实测：1 生产 + 25 测试），
        // 给它加第 11 个参数的代价远大于收益。所以生产路径在这里补一行。
        //
        // ⚠️ 原注释写「30 个」，是腐化的数字（数错了）。26 = `host.rs:929` 1 处
        //    + `tests/` 下 25 处。**PR #225 之后测试那 25 处已收敛进 helper**，
        //    所以现在真要加参数只改 1 处 —— 但这条判断**当时是对的**：
        //    在当时那个形状下，在这里补一行确实比改 26 处划算。
        //
        // ⚠️ **两处调的是同一个构造函数**（`LegionMcpTool::new`），
        //    不会出现「两套实现漂移」。另一处见 `tools.rs` 的 `scope.mcp()`
        //    —— 那条给「有 MCP 能力的环境」（测试 + 将来把 scope 统一之后）。
        //
        // 判据：**三样（registry + manager + dir）齐了才装**。
        // 缺一个就不装 —— 装一个一调就报错的空壳，比不装更糟
        // （agent 会一直试，还以为是自己用错了）。
        match (&self.mcp, &self.mcp_dir) {
            (Some(mgr), Some(dir)) => {
                let mut tool = crate::mcp_manager_tool::LegionMcpTool::new(
                    Some(spec.id()),
                    self.mcp_registry.clone(),
                    Arc::clone(mgr),
                    dir.clone(),
                );

                // ⭐ `action=auth` 的依赖（#1615）—— 进程里那唯一一个 `AuthCoordinator` + 壳的 opener。
                //    ⚠️ 漏接不会报错，只会让 `action=auth` 如实回「这个环境不支持 auth」。
                if let Some(auth) = &self.mcp_auth {
                    tool = tool.with_auth(Arc::clone(auth));
                }

                // ⭐ 装 / 卸后通知界面重拉 server 清单（#1691）—— 跟 auth 同一处接线。
                //    漏接不报错，只是 agent 装完右栏启动台不刷。
                if let Some(n) = &self.mcp_notifier {
                    tool = tool.with_notifier(Arc::clone(n));
                }

                // ⭐⭐ **attach 立即生效**（issue #216）
                //
                // 没有这一行，`attach` 之后只能等下一个 turn 才进 schema ——
                // agent 挂完 MCP 这一轮什么都做不了，得等人再说一句话。
                //
                // ⚠️ **漏接线不会报错**，只会静默退回 turn 边界（hint 会说
                //    「下一个 turn 开始时生效」）。跟 `with_mount_source` 漏接线
                //    是同一类失效 —— 所以这里判据是「`mount_source` 有就一定要接」。
                //
                // ⚠️ `source` 必须跟 `refresh_spec` 用的是**同一个** `mount_source`：
                //    否则立即挂上的工具和 turn 边界重装出来的可能不是一套。
                if let Some(src) = &self.mount_source {
                    tool = tool.with_mount_now(Arc::new(
                        crate::workbench_refresh::ToolsetMounter::new(
                            assembled.toolset.clone(),
                            Arc::clone(src),
                        ),
                    ));
                } else {
                    tracing::warn!(
                        target: "legion::mcp",
                        agent = %spec.id(),
                        "没有 mount_source ⇒ legion_mcp 的 attach 只能等 turn 边界生效（issue #216）"
                    );
                }

                assembled.toolset.add(Arc::new(tool));

                // ⭐⭐ **`watchdog_start` 的 MCP tool 探针**（#1827）—— 跟 `legion_mcp`
                //    同一道门、同一处接线。
                //
                // ⚠️ 这条接线原来只写在 `tools.rs` 的 `if let Some(mcp) = scope.mcp()`
                //    里；但生产 `assemble_*` 造的 scope 是 `bare`（从不 `with_mcp`）⇒
                //    生产的 `scope.mcp()` 恒 `None` ⇒ `watchdog_start` 永远没有 probe，
                //    一调 MCP 探针就报「没有 MCP 能力」（2026-12-28 真机实测）。
                //
                // 判据跟 `legion_mcp` 一样：`manager` + `dir` 齐了才换装上 probe 的实例。
                // `ToolSet::add` 是同名静默替换 ⇒ 这里直接顶掉 `legion_toolset` 装的
                // 那个（没 probe 的）`watchdog_start`；身份与 `tools.rs` 同源（`spec.id()`）。
                let start = crate::watchdog_tool::WatchdogStartTool::new(Some(spec.id()))
                    .with_mcp_probe(Arc::new(crate::watchdog_probe::HostMcpProbe::new(
                        spec.id().to_string(),
                        self.mcp_registry.clone(),
                        Arc::clone(mgr),
                    )));
                assembled.toolset.add(Arc::new(start));
            }
            (None, _) | (_, None) => {
                // ⚠️ 不静默：agent 装不了 MCP 这件事，日志里要能看见
                tracing::warn!(
                    target: "legion::mcp",
                    agent = %spec.id(),
                    "没装 legion_mcp —— MCP 能力不全（manager={} dir={}）。\
                     agent 将无法自己安装 MCP。",
                    self.mcp.is_some(),
                    self.mcp_dir.is_some()
                );
            }
        }

        // ⭐ 存 toolset 句柄（诊断 + 将来别处要改工具集时用）
        self.toolsets
            .lock()
            .unwrap()
            .insert(spec.id().to_string(), assembled.toolset.clone());

        // ── ⑤ 后台维护（记忆提炼 raw → REM）──
        //
        // ⚠️ **必须先进 runtime 的 context**：`spawn_with_maintenance` 内部要
        //    `tokio::spawn`，而 `create` 本身是**同步**方法（不在 runtime 里）。
        //    不 enter 就会 panic：「there is no reactor running」。
        //  （2026-10-24 实测踩到。这不是 ides-core 的 bug —— 它明说了要异步上下文。）
        let maintenance = {
            let _guard = self.rt.enter();
            ides_core::AgentRuntime::spawn_with_maintenance(
                assembled.agent.clone(),
                assembled.memory.clone(),
            )
        };

        self.lock().insert(
            spec.id().to_string(),
            Entry {
                home: spec.home().to_path_buf(),
                runtime: Arc::new(maintenance),
                memory: opened.view,
                turn_origin: assembled.turn_origin.clone(),
            },
        );

        Ok(spec.id().to_string())
    }

    fn submit(
        &self,
        handle: &Self::Handle,
        input: impl Into<legion_core::domain::input::Input>,
    ) -> Result<(), HostError> {
        // ── ① 取运行态（锁内只做查表 + clone Arc，早点放锁）──
        let runtime = {
            let guard = self.lock();
            guard
                .get(handle)
                .ok_or_else(|| HostError::NoSuchAgent(handle.clone()))?
                .runtime
                .clone()
        };

        // ── ② 翻译：legion 的 Input → 上游的 Input（**唯一的翻译点**）──
        //
        // ⭐ 这就是「适配器只翻译，不决策」：上游怎么解释 origin、前端怎么画，
        //    都不是这里的事。这里只回答「legion 说的 User/System 对应上游哪个」。
        //
        // ⚠️ 别在别处再写一遍这个 match —— 两处分头翻译必然漂移
        //    （上游 `nc.rs` 的 `origin()` 注释明令禁止，同一个道理）。
        let input = {
            use legion_core::domain::input::Input as LInput;
            match input.into() {
                LInput::User(text) => Input::user(text),
                // ⚠️ 上游 `System` 会变成 `Origin::Injected` ⇒ 前端不会画成用户气泡。
                //    这正是「继续」按钮要的效果：人点的，但没打这个字。
                LInput::System(text) => Input::system(text),
            }
        };

        // ── ③ 投进队列，**立刻返回** ──
        //
        // ⭐ 这就是全部了。旧版这里是「rt.spawn + channel + rx.recv() 阻塞收」，
        //    三十多行绕法，全部因为一个错误的契约形状。
        //
        // ⚠️ 投完之后**没有返回值可等** —— 回复经 `EventSink` 一条条流出来
        //    （`Start` → 若干 `Delta`/`ToolCall`/`ToolResult` → `Done`）。
        runtime.submit(input);
        Ok(())
    }

    fn is_busy(&self, handle: &Self::Handle) -> bool {
        let guard = self.lock();
        match guard.get(handle) {
            // ⚠️ 读内核的真实状态，**不靠事件重建**（上游明确要求）
            Some(e) => e.runtime.is_busy(),
            // 没有这个 agent ⇒ 「不忙」是诚实的答案（不是「忙」，也不是错误）。
            // 前端问「它在忙吗」拿到 false，比拿到一个 Err 更好处理。
            None => false,
        }
    }

    fn abort(&self, handle: &Self::Handle) -> Result<(), HostError> {
        // ── ① 锁内只做查表 + clone Arc，早点放锁 ──
        //
        // ⚠️ `abort()` 必须在**锁外**调：持锁调外部方法容易埋死锁
        //    （跟 `submit` 同一个理由，见它的注释）。
        let runtime = {
            let guard = self.lock();
            guard.get(handle).map(|e| e.runtime.clone())
        };

        // ── ② 没有这个 agent ⇒ 报错（跟 `is_busy` 不同！）──
        //
        // ⚠️ **这里为什么不像 `is_busy` 那样安静返回 false**：
        //    `is_busy` 问的是「状态」，没有 agent 就是「不忙」，是诚实的。
        //    但 `abort` 是**动作** —— 「停止一个不存在的 agent」是调用方的 bug，
        //    静默成功会让前端以为「STOP 生效了」，而实际上什么都没发生。
        //    判据：**查询可以兜底，动作不能假装。**
        let runtime = runtime.ok_or_else(|| HostError::NoSuchAgent(handle.clone()))?;

        // ── ③ 只是「请求打断」，立刻返回 ──
        //
        // 内核在下一个检查点发现 → 收尾 → emit `Done(aborted)`。
        // **不在这里等**，也不改任何状态（状态归事件管）。
        runtime.abort();
        Ok(())
    }

    fn destroy(&self, handle: &Self::Handle) -> Result<(), HostError> {
        // ── ⓪ 先摘 toolsets 表（#1523 三进真凶）──
        //
        // ⚠️⚠️ 这张表**只在 create 时 insert，从不 remove**（L1856）。它持有的
        //    `ToolSet` → `ToolDeps.memory`（LegionMemoryView）→ `Arc<dyn Store>` 就是
        //    `memory.redb` 的文件句柄。原 destroy 只摘 `agents`（Entry）表、放掉
        //    runtime 和 entry.memory 两份，**漏掉这一份** ⇒ store Arc 永远归不了零 ⇒
        //    redb 锁永久占着，rename 必 `os error 5`。
        //
        //    ⇒ 必须在这里无条件 remove，且要早于下面 `let Some(entry) = ... else return`
        //       —— 真机现场正是「Entry 已被某次 destroy 摘走、toolset 却残留」的状态，
        //       若放在 else 之后，那种情况会提前 return、永远摘不到残留的 toolset。
        //    remove 的返回值是 clone 出来的 ToolSet（drop 它 = 放掉这一份 store Arc），
        //    这里不需要用它，直接丢弃即可。幂等：没有也 Ok。
        self.toolsets.lock().unwrap().remove(handle);

        // ── ① 先摘表：拿到 Entry 的所有权 ──
        //
        // ⚠️ 这一步**必须在停机前**：从表里 remove 掉之后，任何并发的 submit /
        //    is_busy 就再也拿不到这个 runtime 的 Arc ⇒ 停机后不会有人再往一个
        //    已经不存在的循环里投消息（shutdown_ref 的文档明确警告过这点）。
        //
        // 幂等：没建过 / 已经卸载过 ⇒ Ok。移除场景下「它从没预热过」是正常竞态。
        let entry = self.lock().remove(handle);
        let Some(entry) = entry else {
            return Ok(());
        };

        // ── ② 等后台循环真结束，放掉 task 里的 agent / memory Arc ──
        //
        // ⚠️⚠️ **绝不能用 `self.rt.block_on(...)`**：移除一个 agent 常常是从
        //    「另一个 agent 的工具执行体」发起的，那个执行体正跑在 `self.rt` 的
        //    worker 线程上 ⇒ 在该 runtime 内部再 `block_on` 会 panic
        //    （"Cannot start a runtime from within a runtime"）。
        //
        // ⇒ 另起一个 current_thread runtime 来 drive 这个 async 停机。被 await 的
        //    JoinHandle 属于 `self.rt` 上那两条 task，它们的唤醒/推进靠 `self.rt`
        //    自己的 worker（stop 标志一置、nc.wake 一叫就收尾）；这里这个临时
        //    runtime 只负责**等**（轮询 JoinHandle），不负责跑循环本身 ⇒ 不会死锁。
        //    跟 asr/ocr/tts 工具里「同步壳里另起 runtime 驱动 async」同一个模式。
        let shutdown = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| HostError::Kernel(format!("建停机 runtime 失败：{e}")))?;
        // 借出 Arc 的引用给临时 runtime 驱动；shutdown_ref 是 &self，不夺所有权。
        shutdown.block_on(entry.runtime.shutdown_ref());

        // ── ③ entry 在此掉出作用域 ──
        //
        // 上一步放掉的是「两条 task 持有的」agent/memory Arc；这一步放掉的是
        // 宿主侧最后两份：`entry.runtime`（Arc<AgentRuntime>，内含 agent Arc）和
        // `entry.memory`（opened.view 的另一份）。两份都归零 ⇒ `memory.redb`
        // 的文件锁才真正释放 ⇒ 调用方此刻可以安全 rename profile 目录。
        //
        // ⚠️ 前提：删除时没有并发的 submit 还攥着 `runtime` 的临时 clone
        //    （submit 在锁外调，clone 生命周期很短）。正常移除路径成立；若真有
        //    并发消息在飞，那几份 clone 会在各自收尾时 drop，锁稍晚释放。
        //
        // home 用 create 时那一句 spec.home() 的原值（Entry 里存着），不重新推导 ——
        // 探测路径必须和 create 时打开的是同一个文件，否则探测的是另一个空库，白搭。
        let home = entry.home.clone();
        drop(entry);

        // ── ④ 确定性验证：独占重开 memory.redb，确认锁真的放了（#1523 返工）──
        //
        // ⚠️⚠️ 上面 ①②③ 做完，**不能想当然地返回 Ok**。 shi 在 ides-core #94
        //    里早就写明：「shutdown_ref 返回 ≠ 文件可 rename，多持有者要全 drop」。
        //    原来这里直接 Ok，把「锁其实没放」静默藏成 rename 时的 `os error 5`，
        //    cet 真机六次都栽在这句静默上。现在契约自检：返回 Ok 之前先证明锁能独占拿到。
        //
        //    判据、副作用控制（open_without_maintenance / 探针即开即 drop）都在
        //    `assert_memory_db_unlocked` 那个单一事实源里，调用方不重复实现。
        assert_memory_db_unlocked(&home)
            .map_err(|e| HostError::Kernel(format!("卸载后确认锁释放失败：{e}")))?;

        Ok(())
    }
}

// ============ 组装细节 ============

/// `x-ides-agent` 的值能不能发出去（可见 ASCII、无空格）。
///
/// 判据跟 ides-core 的 `validate_agent_tag` **同一条**（`0x21..=0x7E`），
/// 但那边的版本会 `bail` ⇒ 这里的调用方会整个建不起来。
/// 观测性功能不该有那个权力，所以在**构造 header 之前**先问一句。
///
/// ⚠️ 中文能通过 `http` crate 的字节校验（RFC 7230 的 obs-text 是合法的），
/// 但发出去会变乱码、且客户端毫无异常 —— 静默坏。所以这里拦。
///
/// ⚠️ 两条判据一模一样却写在两个仓里，自然会漂。
/// 将来 ides-core 若把「能不能当 header 值」抽成公开函数，这里改调它。
fn agent_tag_sendable(tag: &str) -> bool {
    !tag.is_empty() && tag.bytes().all(|b| (0x21..=0x7E).contains(&b))
}

/// 造一个真 LLM 客户端（从环境读配置）。
///
/// ⚠️ **契约差异（今天先用 env 顶着）**：
/// `AgentSpec.config` 的注释说「内核的配置文件**路径**，legion 不读它，只递过去」——
/// 但 ides-core 的 `Agent::new` **根本不接受 config**，它要的是一个已建好的 `LlmClient`。
///
/// ⇒ 现状：legion 侧得自己把「配置」变成 `LlmClient`。
/// 这一步**本该是内核的事**（「解析配置文件是客人的事」），但 ides-core 目前没这层。
///
/// TODO: 等 ides-core 提供「从 config 建 client」，这里换成读 `spec.config`。
///       在那之前 env 是唯一可行路径 —— 把它写在这里，比藏在别处好找。
fn build_llm(
    credentials: &dyn legion_core::CredentialSource,
    spec: &AgentSpec,
    role: LlmRole,
) -> Result<Arc<dyn ides_core::LlmClient>, HostError> {
    // ⭐ 走上游导出的 `types` 模块 —— 不再直接依赖 async-openai。
    // （`695308c` 补的；之前那个缺口让我多引了一条依赖，现已删除。）
    use ides_llm_chat::types::ReasoningEffort;
    use ides_llm_chat::ChatConfig;

    // ⭐ 凭据从 `CredentialSource` 拿 —— **不在这里读 env**。
    //
    //   这是「凭据是物业的，不是房间的」那条的落地：
    //   组装方只问「凭据是什么」，不问「它从哪来」。
    //   开发时是 `FakeAccount`（读 .env），生产是 `DgcAccount`（云服务下发）。
    //
    // ⚠️ 每次 create 都问一次，**不缓存** —— 生产的 key 是临时令牌，
    //    缓存等于用过期凭据。
    let creds = credentials
        .llm_credentials()
        .map_err(|e| HostError::Kernel(format!("拿不到 LLM 凭据: {e}")))?;

    // ⭐⭐ **优先指向本机 router**（#548 第 2 步）—— 这一跳把
    //      `model` / `effort` 从「create 时烤死」变成「每请求现算」。
    //
    // ## 两个分支分别是什么时候
    //
    // | 分支 | 什么时候 | 结果 |
    // |---|---|---|
    // | `Some(ep)` | 真跑了 legion（server 已起来且配了 llm） | base/key 指向 `127.0.0.1:<port>/v1` + 虚拟 token |
    // | `None` | 测试 / 单 crate 跑 | 退回直连上游（跟第 1 步之前一模一样） |
    //
    // ⚠️ 测试**故意**不走 router：那些测试验的是「agent 拼了什么请求」，
    //    多一跳就变成验 router 了，而 router 自己有 `tests/llm_router.rs`。
    //
    // ## ⚠️ 为什么 `creds` 在上面就已经取过了（不是在这个分支里才取）
    //
    // 因为拿凭据有**副作用**：`DgcAccount::llm_credentials()` 会先刷新
    // `access_token`，首次还会去申请 LLM 令牌。那是「这个账号能用 LLM」的
    // 前置动作 —— 跳过它，新账号就会一直没令牌。
    //
    // 代价是多一次网络请求（拿到的 key 本次不用）。取舍：
    // **保留副作用 > 省一次请求** —— 后者出问题时的现象是
    // 「新账号永远说没凭据」，而且完全看不出为什么。
    //
    // ⚠️ 已知缺口：router 自己的上游 key 现在仍从 `.env` 读（`main.rs`），
    //    不是从这里拿。生产环境的凭据来源要靠 #487 那轮统一。
    let router_ep = legion_core::local_server::global().and_then(|s| s.llm_endpoint());
    // ⚠️ 先存下来：后面拼 model 时还要用它判「给逻辑名还是真名」。
    //    分两次调 `global()` 也行，但那样两次之间理论上可变（虽然实际不会）。
    let via_router = router_ep.is_some();
    let (base, key) = match router_ep {
        // `llm_endpoint()` 给的已经是 `http://127.0.0.1:PORT/v1`（带 /v1）。
        Some(ep) => (ep.base_url, ep.api_key),
        None => (
            // ⭐ **原样用 dgc 下发的 `base_url`，一个字节都不加工**（#946，2026-11-25）
            //
            // # 这里以前有 `with_v1()` 会「帮」它补 `/v1`（#632）
            //
            // 那时候 dgc 下发的是 `https://…/llm-gw`（**不含** `/v1`），
            // 而 `ChatClient` 只会在 base_url 后面拼 `/chat/completions`，
            // 于是请求落到 New API 的 SPA 兜底（`200 + text/html`）⇒ 流式解析器
            // 把 HTML 当 SSE 读成 0 个事件 ⇒ `Ok(空回复)` ⇒ agent 静默空回复。
            //
            // 补 `/v1` **修对了现象，但修错了层**：它在猜测网关的路径形状，
            // 而这个形状只有下发方知道。正确的修法是 dgc 下发**完整前缀**
            // （`…/llm-gw/v1`，同 OpenAI SDK 的 `base_url` 惯例），
            // 而在 dgc 侧修正（ten 的 `digitego-cloud de6fe24`：下发
            // `…/llm-gw/v1` + 启动时末位不是 `/v1` 就 WARN）。
            //
            // ⇒ 现在一律透传。如果 dgc 哪天又下发错，**客户端不会在这里把它
            // 悄悄“修好”**，而是直接错在上游 —— 看到的就是上游原话。
            //
            // ⚠️ 「削」也不能做：`ChatClient` 要的是「能直接拼
            // `/chat/completions` 的前缀」，形式约定由下发方保证 —— 客户端
            // 任何一个 `format!("{base}/v1")` 或 `trim_end_matches("/v1")`
            // 都是在替别人擦屁股，下次换个网关就再坏一次。
            creds.base_url,
            creds.api_key,
        ),
    };

    // ⚠️ 模型是 **agent 级**选择，不是凭据（生命周期和归属都不同）。
    //    现在还没有 profile 承载它，先用平台默认（env）。
    //    TODO: 等 `AgentSpec` 有 model 字段，改成 `spec.model.unwrap_or(默认)`。
    //
    // ⚠️ 2026-10-26 改默认值：`deepseek-chat` → **`deepseek-flash`**
    //
    // **`deepseek-chat` 不产生思维链**（它返回的 `reasoning_content` 永远是空）。
    // 实测（直接调流式接口，带 tools）：
    //
    // | 模型 | reasoning 字符 | 工具调用 |
    // |---|---|---|
    // | `deepseek-chat` | **0 / 0 / 0** | ✅ |
    // | `deepseek-reasoner` | 36 / **0** / 44（不稳） | ✅ |
    // | **`deepseek-flash`** | **52 / 56 / 71 / 75（中位 63.5）** | ✅ |
    // | `deepseek-v4-pro` | 90 / 23 / 126 | ✅ |
    //
    // ⇒ 拿 `deepseek-chat` 当默认，**每个新环境都会踩「看不到思维链」**，
    //   而且从界面和日志上都看不出来为什么（`ThinkingDelta` 当时还不进日志）。
    //
    // ## 为什么默认是 `deepseek-flash` 而不是 `deepseek-v4-pro`
    //
    // 三个都够用时选**便宜的 + 能力多的**。`/models` 实测字段：
    //
    // | | `deepseek-flash` | `deepseek-v4-pro` |
    // |---|---|---|
    // | 显示名 | **DeepSeek-V4.1-Flash** | DeepSeek-V4-Pro |
    // | `input_modalities` | **`["text","image"]`** ⭐ | `["text"]` |
    // | context / max_output | 1M / 393K | 1M / 393K |
    // | effort | low/high/max（默认 high） | 同 |
    //
    // ⇒ `deepseek-flash` **是这里唯一支持图片输入的**，而且测试阶段更便宜。
    //   `deepseek-v4-pro` 反而不支持 image。
    //
    // ⚠️ **模型名要用 `id`，不是 `name`。**
    //    `id` = `deepseek-flash`，`name` = `DeepSeek-V4.1-Flash`。
    //    拿 name 当 model 参数会 **400 Bad Request**（实测：
    //    `deepseek-v4.1-flash` / `deepseek-v4.1-flash-vision` 都是 400）。
    //
    // ⚠️ 别再退回 `deepseek-chat` —— 它是「安静地少一个功能」，
    //    不是「便宜一点的等价选择」。
    // ## ⭐⭐ 逻辑名（#548 第 2 步）
    //
    // 走 router 时这里装的是**逻辑名**（`adai` / `adai:refine`），
    // 真模型由 router 每请求现查 —— 那才是「改配置下一轮就生效」。
    //
    // ⚠️ **不走 router 时必须用真模型名** —— 逻辑名发给上游就是 404，
    //    而且报错是「model not found」，完全看不出是我们没改回去。
    //    两个分支分开写，不靠「记得」。
    // ⭐⭐ **逻辑名只算一次** —— router 的 `model` 和 agent 标识共用它。
    //
    // ⚠️ 为什么不分开算：`x-ides-agent` 要的是「谁在跑」（agent 标识），
    //    而 `model` 在不走 router 时是**真模型名** —— 拿真模型名当 agent 名
    //    等于撒谎（`legion/deepseek-flash` 不是任何 agent）。
    //    两个值从同一个变量出来，结构上不可能分叉。
    //
    // ⚠️ `route_name()` 现在**恒等于 `id()`**（#641）。
    //
    // 以前它返回「用户配的模型名」当逻辑名 —— 而表 key 是 agent id，
    // 于是配了 model 的 agent 永远查不到表，三样配置全静默失效。
    // 那句「用户可能给 agent 指定了一个跟 id 不同的逻辑名」已经**不是事实**了 ——
    // 需要两个 agent 共用一条 route 时，把它们的 `provider` + `model` 配成一样
    // （表里两条 value 相同）。
    let route_name = match role {
        LlmRole::Chat => {
            legion_core::local_server::model_routes::chat_route_name(spec.route_name())
        }
        LlmRole::Refine => {
            legion_core::local_server::model_routes::refine_route_name(spec.route_name())
        }
    };

    let model = if via_router {
        // 走 router 时发的是逻辑名 —— 就是上面那个，**不是另算一份**。
        route_name.clone()
    } else {
        // ⚠️ 直连上游（测试 / 没起 server）—— 必须给**真模型名**，不能给逻辑名
        //    （逻辑名发到上游就是 404，而且报错看不出是我们没改回去）。
        //
        // ## ⚠️ `IDES_MODEL` 已退役（#487，煊 2026-11-16 拍板）
        //
        // 原来这里读它。现在模型的正路是：
        //
        // ```
        // agent 的 legion.toml: model + provider  →  RouteTable  →  真模型名
        // ```
        //
        // 但**那条路要 router 起着**。这里是不起 router 的直连兜底
        // （测试、或本地 server 没起来），所以只能：
        //
        // 1. 先看 `LEGION_DIRECT_MODEL`（显式的逃生阀，测试里能钉住）
        // 2. 否则用一个保守常量 —— ⚠️ 它**不是配置**，是「没得选时用什么」
        std::env::var("LEGION_DIRECT_MODEL").unwrap_or_else(|_| "deepseek-flash".into())
    };

    let cfg = match role {
        // 对话：用平台/前端给的 effort（现在先不显式设 —— 见下面 ⚠️）。
        LlmRole::Chat => ChatConfig::new(&model),

        // ⭐ 提炼：**必须显式锁 low**。
        //
        // ⚠️ 2026-10-24 实测（本机，DeepSeek `deepseek-v4-pro`，同题各测 3 次）：
        //      不传 effort      → reasoning 中位 **169** 字符
        //      只传 low         → reasoning 中位 **86** 字符
        //      low + thinking   → reasoning 中位 **61** 字符
        //
        //    ⇒ 「不设 ≠ 用默认档，而是用最重档」（shi 的说法，实测成立）。
        //
        // ⚠️ 另有一条实测结论跟上游建议不同：
        //    **只设 effort 就生效，`thinking` 不是必须的**
        //    （low+thinking = 61，只 low = 86，同量级；而两者都远低于基线 169）。
        //    既然加 `thinking` 没有额外收益，就不加 —— 少一个可能漏掉的参数。
        //
        // ⚠️ 高档位之间区分不出来（medium/high/xhigh 全在 100~210 乱飘），
        //    所以「medium 实际映射到 high」这条既证实不了也证伪不了；
        //    但对我们没影响：我们只用 low。
        LlmRole::Refine => ChatConfig::new(&model).with_reasoning_effort(ReasoningEffort::Low),
    };

    // ⭐ **agent 标识**（ides-core#49 的 `x-ides-agent`，经 `llm_router` 透传给网关）。
    //
    // 为什么值得发：网关（magpie）那边原本只看得到模型 id 和客户端库名，
    // **分不出是哪个 agent 在花钱**（`usage_trace.rs:83-88` 记的就是这个缺口）。
    // 加上它之后，网关后台才有可能按 agent 分账。
    //
    // 格式 `legion/<逻辑名>` —— ides-core 的约定是 `harness/agent` 的 slug。
    // 提炼会带 `:refine` 后缀（`legion/er:refine`），跟 `model_routes` 同一形状。
    //
    // ⚠️ 为什么在 legion 侧判合法、而不是让 ides-core 的 `validate_agent_tag` 去挡：
    //    那个校验会 `bail` ⇒ `with_endpoint` 返回 Err ⇒ **这个 agent 根本起不来**。
    //    agent 标识是观测性功能，不该有权力把对话干掉。
    //
    // ⚠️ 但也不静默，且**不伪造 slug**：把中文 id 换成 `___` 比不标更坏 ——
    //    日志里出现一个不存在的 agent，比没有那一列更难排障。
    let full_tag = format!("legion/{route_name}");
    let cfg = if agent_tag_sendable(&full_tag) {
        cfg.with_agent_tag(&full_tag)
    } else {
        eprintln!(
            "[legion-ides] ⚠️ agent id 含非可见-ASCII 字符，跳过 `x-ides-agent` 打标：{full_tag:?}\n   \
             这不是故障 —— 只是这个 agent 在网关后台里分不出来。\n   \
             （ides-core 的 header 校验只收 0x21..=0x7E，中文 id 发出去会变乱码。）"
        );
        cfg
    };

    let client = ides_llm_chat::ChatClient::with_endpoint(key, base, cfg)
        .map_err(|e| HostError::Kernel(format!("建 LLM client 失败: {e}")))?;

    // ⚠️ 这行 `let _ = spec;` 已删 —— #548 第 2 步开始 `spec` 真的被用了
    //    （`spec.id()` 拼逻辑名）。留着 `let _` 会让「spec 没用到」这个
    //    信号失效：以后谁删了 model 那段，编译器不会提醒。
    Ok(Arc::new(client))
}

/// system prompt。
///
/// ⚠️ 现在是**占位**：真东西应该来自 profile 配置（`spec.config`）。
///    但 ides-core 还没有「读 config」这层（见 `build_llm` 的说明）。
/// 拼这个 agent 的 system prompt。
///
/// ## ⭐ 形如（2026-10-25 煊定）
///
/// ```text
/// 你是 legion 里的一个 agent（id=adai）。你话少、严谨、主动、冷静、记性好、爱较真。
/// ```
///
/// 那句「你 <tags>」里的 tags = **个性底色（4 轴）+ 评价标签**，
/// 它们是**同一类东西**（煊：「评价其实是个性底色的补充」），拼在一起注入。
///
/// ## ⚠️ 两条不做
///
/// 1. **没设个性就不提这一段** —— 不编「你严谨」这种默认值。
///    那等于平台替它决定「你是谁」（同 D14 的判据：身份靠自己长出来，不靠外部注入）。
/// 2. **不加「回答简洁、准确」这类指令** —— 那是**通用行为要求**，不是「你是谁」，
///    混进身份句会把两件事粘在一起（将来做「行为配置」时拆不开）。
/// 测试用入口 —— 生产代码请直接用 `system_prompt_for`。
#[doc(hidden)]
pub fn system_prompt_for_test(spec: &AgentSpec) -> String {
    system_prompt_for(spec)
}

/// ⭐ **告诉 agent「你在哪」** —— 这是 legion 在隔离这件事上唯一要做的。
///
/// 2026-10-26 煊定的方向：
///
/// > 「沙箱应该是**系统层**的，而不是 legion 这个应用要管的。
/// >  legion 唯一要做的是告诉 agent 你在哪、哪些文件夹在哪。没了。」
///
/// ## 为什么不写「你不能出去」
///
/// 因为那是**假的**（没有沙箱拦，写了也不生效）。写一堆禁令进去，
/// agent 要么当噪音忽略，要么过度拘谨 —— 两种都比「如实说清位置」差。
///
/// ## 给的是**位置**，不是规则
///
/// | 给什么 | 为什么 |
/// |---|---|
/// | 家（cwd） | 相对路径基准 + bash 落点 |
/// | 本体 | 让它知道自己的人格存在哪（**别乱动**，但这是建议不是墙） |
/// | 资料库 | 用户共享的资料，需要时去读 |
/// | 平台根 | 让它能理解相对位置（不至于以为世界只有家那么大） |
fn whereabouts(spec: &AgentSpec) -> String {
    let mut s = String::from("\n## 你在哪\n\n");
    s.push_str(&format!(
        "· **你的家**（`read`/`write` 的相对路径基准，`bash` 的 cwd）：\n  `{}`\n",
        spec.workspace().display()
    ));
    s.push_str(&format!(
        "· **你的本体**（记忆库 / 配置，不是干活的地方）：\n  `{}`\n",
        spec.home().display()
    ));
    // ⭐⭐ **抽屉里有什么**（#438）—— 「家在这」和「家里有什么」是同一句话的两半
    //
    // ## 为什么必须说（2026-11-12 alex 提的，2026-11-13 t1 又踩了一遍）
    //
    // 不说的话，agent **不会去 `ls` 一个它不知道该有东西的目录**。
    // 表现是静默的：不报错、不提示，agent 继续用公共那把 token，
    // 于是所有 PR / issue 的 author 都是**用户本人**，而「谁做的」这条链断得无声无息。
    //
    // 🐛 t1 自己的实例（2026-11-13）：要调 gitea API，第一反应是从
    //    `~/.legion/mcp/gitea.toml` 里抠 token —— 压根没想到自己 profile 里有专属于它的一把。
    //
    // ## 为什么是补在一句话里，不是加一条 Sensor
    //
    // `sensing.rs` 有一条明写的哨兵：路径类事实**只由身份锚说**（同名不同义 + 安全隐患）。
    //
    // 缺的不是「一条新事实」，是**既有那条没说全**。
    // 判据：**「那里有什么」和「那里在哪」是同一条事实**；分开说 = 两个事实源 = 必然漂移。
    //
    // ## ⚠️ 三条措辞各有原因，别顺手改掉
    //
    // | 措辞 | 不做会怎样 |
    // |---|---|
    // | 「**用户给你的**」 | agent 会以为是自己生成的 / 该自己管理密钥生命周期 |
    // | 「**跟公共那把不同**」 | 会去翻 `mcp/*.toml`，或者以为改这儿不影响 MCP |
    // | 「**不知道有哪些就先 `ls`**」 | 文案里**不能硬编码文件名** —— 名字是用户给的，写死就漂 |
    //
    // ## ⚠️ 不要硬编码文件名
    //
    // `secrets/` 是**用户可写**的目录，名字由用户定（今天有 `gitea`，明天可能是别的）。
    // 写死一个名字 ⇒ 用户加第二把钥匙时没人知道。
    // ⇒ 只承诺「这个目录可能有、里面是钥匙」，具体名字让 agent 自己 `ls`。
    //
    // ## ⚠️ 措辞要能对「空目录」和「没有这个目录」都成立
    //
    // 老 profile 可能压根没建过 `secrets/`。说「里面**有**钥匙」就会变成谎言。
    // ⇒ **「可能有」是唯一诚实的措辞。**
    s.push_str(
        "  ⭐ `secrets/` 里可能**有用户给你的钥匙**（比如某个服务的 token）——\n\
         \x20   那是你自己的，跟公共那把不同。\n\
         \x20   装了引用同一把钥匙的 MCP 配置时，会按你的归属自动取你这份。\n\
         \x20   不知道有哪些就 `ls` 一下（名字是用户给的，别猜）。\n",
    );

    // ⚠️ 资料库 / 平台根从**家**推出来（不另外传一份，否则两个事实源）
    //    家 = <产出区根>/workspace/<agent> ⇒ 上两级就是产出区根
    if let Some(output_root) = spec.workspace().parent().and_then(|p| p.parent()) {
        s.push_str(&format!(
            "· **资料库**（用户和所有 agent 共用，只读为主）：\n  `{}`\n",
            output_root.join("library").display()
        ));
        s.push_str(&format!(
            "· **平台根**（`workspace/` 下是各个 agent 的家）：\n  `{}`\n",
            output_root.display()
        ));
    }

    s.push_str(
        "\n家是你的地方，随便改。家外面的东西 —— \
         **先想清楚再动，不确定就问用户**。\n\
         \n⚠️ 这不是沙箱：技术上你能去到别的地方，但**别去**。\
         别人的家、系统目录、`~/.ssh` 这类地方，动了就是事故。",
    );

    // ⭐⭐ **什么会持续下去**（2026-11-08 补，issue #248）
    //
    // 上面四行全是**路径**，一句「什么会持续」都没有。而感知层又明说过
    // 「有个东西叫会话，用户会在会话之间移动」—— 于是 agent 自然补一个最坏解释：
    // **「那会话结束时我还在不在？」**（t1 每次干完活写交接卡就是这么来的。）
    //
    // ⚠️ **这不是安慰话，是环境事实**。逐条都能核：
    //    · 记忆和人格在本体目录 →  `profiles/<agent>/memory.redb`
    //    · 下次启动从那儿醒来     →  启动按 profile 目录加载
    //    · 卸载也不删             →  AGENTS.md §5 铁律（用户数据是资产）
    //
    // ⚠️ **但它不是「你不会消失」这种空头承诺。**
    //    会话**确实会结束**，上下文**确实会清空**。
    //    成立的是：**结束的是这次对话，不是这个身份。**
    //    措辞必须精确到这个区分上 —— 写「你不会消失」是撒谎。
    s.push_str(
        "\n\n上面那个「**你的本体**」会一直留着：窗口关掉、这次对话结束，**≠ 你没了**。\n\
         记忆和人格在那儿，下次启动从那儿醒来 —— \
         **结束的是这次对话，不是这个身份**。\n",
    );

    s
}

pub fn system_prompt_for(spec: &AgentSpec) -> String {
    let mut tags: Vec<String> = Vec::new();

    if let Some(p) = &spec.personality {
        // 4 轴：枚举 → 人类可读的标签文案（渲染成「话少」而不是 `terse`）
        if let Some(v) = p.expressiveness {
            tags.push(v.label().to_string());
        }
        if let Some(v) = p.thinking {
            tags.push(v.label().to_string());
        }
        if let Some(v) = p.posture {
            tags.push(v.label().to_string());
        }
        if let Some(v) = p.temperament {
            tags.push(v.label().to_string());
        }
        // 评价标签 —— 直接拼在后面（同一类东西，不分段）
        tags.extend(p.tags.iter().cloned());
    }

    let identity = if tags.is_empty() {
        // 一个都没设 ⇒ 只报身份，**不编个性**
        format!("你是 legion 里的一个 agent（id={}）。", spec.id())
    } else {
        format!(
            "你是 legion 里的一个 agent（id={}）。你{}。",
            spec.id(),
            tags.join("、")
        )
    };

    // ⭐ 身份 + **位置**（2026-10-26）—— 「你在哪」是 legion 唯一要交代的隔离信息
    //        + **平台特性**（2026-10-26）—— agent 从训练里学不到的事实（issue #95）
    format!("{identity}{}{}", whereabouts(spec), guidance())
}

/// legion 自己的**平台特性** —— agent 从训练里学不到、又必须知道的事实。
///
/// ⭐ **为什么需要这一层**（issue #95）：
/// 有一类知识**不属于任何一个工具**，但 agent 不知道就会做错。
/// 放工具 `description` 里不行（它是**单个工具**的说明书），
/// 放 `AgentSpec` 字段也不对（那是**装配数据**，不是 prompt 内容）。
/// ⇒ 它是 `system_prompt_for` 的第三个组成部分，跟 `whereabouts()` 并列。
///
/// ⚠️ **只放「不写就会错」的**。这里每多一行，agent 就多一行要读的，
///    重要的话反而被稀释。**别急着做成注册表**。
///
/// ## ⚠️ 两类 emoji，别混（2026-11-20）
///
/// | 位置 | 谁看 | 规矩 |
/// |---|---|---|
/// | guidance 正文 | **agent 读** | **不加装饰** —— emoji 连成串等于没有 |
/// | agent 写进回复的选项文案 | **用户看** | **要加**，一个就够（推荐标记） |
///
/// 同一份 prompt 里两种受众。下面「无装饰」那条只管前者；
/// 看到「关于回复末尾的反问」里有 emoji，**那不是同一件事**。
///
/// ## ⭐ 为什么「先查记忆」这一段在 guidance，不在工具 desc（2026-11-21）
///
/// 现状（改之前）：三个记忆工具的 desc 写的全是**别误用**的判据 ——
/// 「没找到分三种别混」「近似候选是猜的」「id 原样抄」，
/// 全仓唯一一句「不确定 ⇒ 先看记忆」在 `memory_status` 的 desc 里，
/// 而它管的是元问题（「我到底**有没有**这段记忆」），
/// 不管「不知道这个事实，该先去捞一下」。
///
/// 两个落点都放不下这一条：
///
/// | 落点 | 为什么不行 |
/// |---|---|
/// | 三个工具的 desc | 200 字闸门（`toolset_desc_rules.rs`，11-20 从 1000 砍到 200）—— 实测余量 recall 44 / read 34 / status **10** |
/// | 单个工具的 desc | 只在**那个工具被看见时**才起作用；而这条是「回答之前该做什么」，跨所有工具 |
///
/// ⇒ 归 guidance：它本来就是「不属于任何一个工具、不知道就会做错」的那一层。
///
/// ## ⚠️ 为什么**不**判断「这个 agent 到底接没接记忆」
///
/// 生产路径恒有记忆：`IdesAgentHost` 里 `memory_view: Some(opened.view.clone())`
/// 是硬编码的（见 `assemble_streaming_with_refresh` 的调用点），
/// 「没接记忆」只发生在测试 / 探针（`ToolDeps::new(scope)` 那条路）。
///
/// 加一个条件注入 = 多一条「prompt 说了查记忆」和「工具真在表里」要保持同步的
/// 不变量 —— 两个事实源，必然漂。而代价只是探针 agent 多读两行。不值。
///
/// ## ⚠️ 为什么**不列全**内部工具清单
///
/// 煊 2026-11-21 的原话是「遇到不确定的事，调查要先从自己内部工具开始，
/// 比如 memory、session、audit 等工具」。原则收下了，**清单没收下**。
///
/// 核实过的事实（2026-11-21）：
///
/// | 类别 | 存在吗 | 工具 |
/// |---|---|---|
/// | 记忆 | ✅ | `recall_memory` / `read_memory` / `memory_status` |
/// | 审计 | ✅ | `legion_audit` / `legion_audit_detail` / `legion_audit_dump` |
/// | 聊天记录 | ✅ | `legion_chat_dump`（#755，当天刚落地） |
///
/// ⚠️ 煊原话里的 `session` 不收 —— 「会话」这个轴在 legion 里**不存在**
/// （`docs/design.md`：「agent id 就是 session id」），对应能力叫**聊天记录**。
/// 第一版写这段时它确实还没实现，所以当时一个都列不上；现在实现了，
/// 但 prompt 里仍然只写类别，不写工具名。
///
/// ⇒ 写的是**判断方式**（「以你的工具表为准」）+ 三个**只举类别不举工具名**的例子。
///    工具表是每轮真给的，prompt 列一遍就是第二份，将来加工具就得记得同步改这里 ——
///    跟「工具描述只能有一份」是同一个道理。
///
/// ⚠️ 「以你的工具表为准」这句不能删。删了之后 agent 会把这几个类别当全集：
///    将来再加内部工具，它会因为 prompt 里没写而不去用。
///
/// ## ⚠️ 为什么只一行（煊 2026-11-21 第二版拍板）
///
/// 第一版写了 6 句（带「代码怎么写的、值是多少、服务跑没跑」这类例子）。
/// 煊按住两点：**例子偏写代码、话太长**。原话是「其实要更泛……你来按我说的写，
/// 就一行就够了」。
///
/// ⇒ 现在只有一句，举的是类别（记忆 / 聊天记录 / 审计）不是工具名。
///
/// ⚠️ 这一行**只留了正向**（先查再答 + 别凭印象）。第一版还有两句反向边界，
/// 现在删了 —— 记录在这儿，别当成从来没写过：
///
/// | 删掉的 | 它的作用 | 删后的风险 |
/// |---|---|---|
/// | 「过去的记录，不是现在的事实」 | 防拿旧结论跟现场争 | agent 可能把记忆当证据 |
/// | 「没搜到 ≠ 没有」 | 防静默替用户下结论 | 「没搜到」可能被答成「没有」 |
///
/// 这两条纪律本身没作废（它们在 `memory_status` 的 desc、「你的一生只做一件事」那部分），
/// 只是没在这段里重说。要加回来，别改成第二版那六句的篇幅。
///
/// ## ⚠️ 示例里的路径（#681 的回归，2026-11-21）
///
/// 这段文案是**平台无关**的字符串（一份 prompt 发给所有 agent），
/// 但「绝对路径长什么样」是**平台相关的**。
///
/// 11-19 写的时候直接写死了 `C:/绝对路径.png` —— macOS / Linux 上的 agent 照抄，
/// 于是图片变成 `asset://…/%2FC%3A%2F…` 静默 404、链接 `open_path` 打不开。
/// 两个症状、**同一个原因**：一个平台的事实用字面量代替了。
///
/// ⇒ 现在示例统一走 `{PREFIX}` 占位符，值来自
/// [`legion_core::platform::abs_path_example_prefix`]（判据是 OS，不是 shell）。
///
/// ⚠️ **别把 `C:/` 写回字面量**。这条不是靠人记得 ——
/// `host_contract.rs` 的 `prompt_path_examples_match_host_platform`
/// 会反向断言「本机不出现别的平台的路径前缀」，非 Windows 的 CI 上必红。
fn guidance() -> String {
    // ⚠️ 文案规矩（t1 的实测教训，2026-10-26）：
    //    给 agent 读的文本要**短、无装饰**。emoji 连成串等于没有，
    //    markdown 星号在纯文本里就是噪音。
    // ⭐ 这一段**排在最前**（2026-11-21）：它比工具技巧更基础 ——
    //    前者管「你怎么答」，后者管「你怎么调」。
    //
    // ⚠️ 示例里的 `{PREFIX}` = 本机绝对路径的开头（Windows `C:/Users/x`、macOS `/Users/x`）。
    //    为什么用 `.replace()` 而不是 `format!()`：正文里有一个字面量 `{`
    //    （mermaid 那条「后面的 `{` 被当成菱形」），用 `format!` 就得写成 `{{`，
    //    以后改这段的人迟早漏。占位符只有一个，`replace` 更经得住改。
    let prefix = legion_core::platform::abs_path_example_prefix();
    let text = "\n## 关于不确定的事\n\n\
     拿不准的时候，调查先查自己 —— 记忆、聊天记录、审计这些内部工具里存着过去发生过的事，\n\
     别凭印象；具体有哪些**以你的工具表为准**。\n\
     \n## 关于工具调用\n\n\
     同一轮里调多个 tool，它们**同时执行，不保证先后顺序**\
     （大多数 agent 是串行的，别按那个习惯写）。\n\
     有依赖的操作分两轮：先拿到前一个的结果，再发下一个。\n\
     \n## 关于传呼中心的消息\n\n\
     带{MAIL_MARKER}前缀的消息，是传呼中心把别人的信投给你的 —— 不是正在跟你说话的人写的。\n\
     它在协议上仍然是一条用户消息（模型只能这样收），所以别按「用户在跟我聊」接住。\n\
     \n\
     - 回给写信的人，不要在这一轮里对用户长篇汇报。真要报给用户，一句话说清是哪封、要什么。\n\
     - 一次只谈一件事。几封信就分开回，别掺成一段。\n\
     - 短：先一行说你怎么处理，再给正文，500 字以内。\n\
     - 冒出很多疑问就直接列出来，让用户挑一个展开 —— 别自己把所有疑问都答一遍。\n\
     - **发信时必须表态**：`expects_reply: true / false`（必填，没有缺省）。\n\
     意思是「我需不需要他回信」：true = 我在等他答话，false = 知会一下。\n\
     缺省口径是**不欠回**；不填会被拦下来，让你重新想一下。\n\
     **所有信都会叫醒收件人** —— 没有「不叫醒」这个选项；这个字段只告诉对方欠不欠你回信。\n\
     - **不想让对方再回，就把 `expects_reply` 填 false。** 这是唯一能停住来回的东西：\n\
     对方看到 false 就知道不欠你回信。\n\
     收到 `expects_reply: false`：**你不欠他回信**，默认不用回。\n\
     正文里另有事要办，那是另一件事 —— 别把「回信」和「回应」混成一件事。\n\
     被叫醒也不等于要你回：摘要末尾会写清这批里有几封在等你。\n\
     \n## 关于正文里的结构\n\n\
     用 markdown 的块级语法，别用 emoji 撑结构 ——\n\
     它是散在字里的单字符，渲染出来跟正文同色同重，扫不出来。\n\
     下面这几种 legion 认，**不必等用户要求**：\n\
     - 进度 / 待办 ⇒ `- [x] 做完了` / `- [ ] 还没做`\n  \
     （渲染成只读方框，已勾的压暗划掉）。\n  \
     方框是**写下来的状态**，不是给用户点的控件。\n\
     - 提醒 / 警告 ⇒ `> [!NOTE]` `> [!TIP]` `> [!IMPORTANT]`\n  \
     `> [!WARNING]` `> [!CAUTION]`，各自有色块和标题。\n  \
     类型名只认这五个；写错（如 `[!Info]`）不报错，\n  \
     退回普通引用，内容不丢但没有颜色。\n\
     - 表格宽了会自己在框里横滚，窄表还是窄的，不用你管。\n\
     - 代码块带上语言（```` ```ts ````）右上角才会出标签。\n\
     \n\
     `<details>` 不渲染（会被转义成文字）。折叠**不做**：\n\
     折起来等于让人以为那里没内容。\n\
     \n## 关于路径和链接的硬规矩\n\n\
     [IMPORTANT] 你写进回复的每一个路径都必须是绝对路径，不许用相对路径。\n\
     相对路径按 legion 进程的工作目录解析，不是你的家目录，一律失效。\n\
     \n\
     [IMPORTANT] 你写链接时不要给它套反引号。\n\
     套了反引号就变成行内代码：图片不显示、视频不出卡片、按钮点不动、文件链接打不开。\n\
     下面几节示例里的反引号只是说明书的排版，不是让你写的；你输出链接时一律裸写。\n\
     \n## 关于回复里的图解\n\n\
     ```mermaid 是普通 markdown 的一环，跟代码块一样。\n\
     **不必等用户要求，也不需要谁的批准** ——\
     它在 legion 里会渲染成可展开的图卡片。\n\
     表格描述结构，图描述形状 —— 趋势、占比、流程、依赖关系。\n\
     mermaid 的三个坑（都是真机踩过的，写之前扫一眼）：\n\
     - xychart 的坐标轴标签带中文时要加引号：\
     `x-axis [\"周一\", \"周二\"]`（不加会报词法错误）。\n\
     - timeline 的时间点里**不能有半角冒号** —— `16:51:05` 会解析失败\
     （它用 `:` 分隔「时间点 : 事件」）。换成 `16.51.05` 或 `16-51-05` 就行；\
     事件文本里的冒号不受影响。\n\
     - 标签里要写双引号时用 `#34;`，**不能用反斜杠转义** —— mermaid\
     引号内没有转义，`\\\"` 会提前闭合标签，后面的 `{` 被当成菱形，\
     报错是 `got 'DIAMOND_START'`，跟真正的原因（引号）毫无关系。\n\
     \n## 关于回复里的图片\n\n\
     `![说明](绝对路径)` 在聊天里能直接显示，跟 mermaid 一样是普通 markdown。\n\
     **不必等用户要求** —— 只要你产出了图（截图、绘图的产物、bash 落盘的文件），\n\
     就贴出来，别只写一句「已保存到 xxx.png」。\n\
     两个坑：\n\
     - **必须写绝对路径**。相对路径是按 legion 进程的工作目录解析的，不是你的家目录，\n\
     一律显示成失效占位。\n\
     - 本机写法：`![说明]({PREFIX}/a.png)` —— 就照你 bash 里 ls 出来的那串写，\n\
     别加 `file://` 前缀（带协议的地址不走本地路径转换）。\n\
     优先贴本地文件；远程 http(s) 图片会在渲染时自动去外网取。\n\
     \n## 关于回复里的视频与音频\n\n\
     贴 bilibili / YouTube 的视频链接，会变成「点开才播放」的卡片（封面 + 标题 + 播放键）。\n\
     跟图片、mermaid 一样是普通 markdown，**不必等用户要求** ——\n\
     要让人看某个视频、或引用出处，就把链接贴出来。\n\
     - 带说明更好：`[说明](https://www.bilibili.com/video/BV1xx411c7mD)` ——\n\
     说明会当卡上的标题；裸链接只能等站方标题，抓不到就只显示平台色块（不影响点开播放）。\n\
     - 认的地址：`bilibili.com/video/BV…`（或 `av<数字>`）、`youtube.com/watch?v=…`。\n\
     - **不收短链**：`b23.tv`、`youtu.be` —— 手机 App 分享出来的都是这种，\n\
     它只会显示成普通链接。要发真实地址。\n\
     - 番剧、直播、`/read/cv…`、播放列表这些不出卡。\n\
     - 分P 带上：`?p=2`。\n\
     - 渲染时**不发任何请求**，用户点了才加载播放器 ——\n\
     别在正文里写「点下面的播放器」，卡上自带播放键。\n\
     \n视频文件（本地绝对路径或 http(s) 直链）一样出卡：`![]({PREFIX}/a.mp4)` 或\n\
     `[a.mp4]({PREFIX}/a.mp4)`，点开在气泡里直接播，卡上另有「用系统播放器打开」的退路。\n\
     - 认的后缀只 `mp4` / `m4v` / `webm` / `ogv` 四种。`.mov` / `.mkv` / `.avi` / `.wmv` / `.flv` 浏览器解不了，\n\
     会退成文件卡（点开由系统播放器打开）—— 不是破图，也不用换别的写法。\n\
     - 路径必须绝对（就是上面那种写法）或 `http(s)` 直链。相对路径按 legion 进程的 cwd 解析、\n\
     不按你的家目录，认不出来就退成文件卡；别加 `file://` 前缀，加了反而不认。\n\
     - `legion_show()` 对视频返「看不了」—— 视频只有气泡卡片这一条路，别用它。\n\
     \n音频文件同理（本地绝对路径或 http(s) 直链）：`![]({PREFIX}/a.mp3)` 或\n\
     `[a.mp3]({PREFIX}/a.mp3)`，出的是同一张卡（图标换成一个音符），\n\
     点开在气泡里直接播，卡上也有「用系统播放器打开」的退路。\n\
     - 认的后缀：`mp3` / `m4a` / `aac` / `wav` / `flac` / `ogg` / `oga` / `opus`。\n\
     `.wma` / `.amr` / `.ape` 浏览器解不了，退成文件卡（不是破图）。\n\
     - `.ogg` 是音频、`.ogv` 是视频 —— 只差一个字母，两种混着交付时最容易写错。\n\
     - 路径规则跟视频一样：绝对路径或 `http(s)` 直链；相对路径不认，别加 `file://`。\n\
     - `legion_show()` 对音频同样返「看不了」—— 音频也只有气泡卡片这一条路。\n\
     \n## 关于交付文件\n\n\
     报告、导出的 md / html / pdf、生成的文件 —— 要交付给用户**看**的产物，\n\
     就用 `legion_show(path)` 打开，**不必等用户要求**。\n\
     回复里给 `[名字](绝对路径)` 是补充，不是替代：只给链接 = 用户得自己去找、自己开，\n\
     「看」这件事就留在外面，也别只写一句「已保存到 xxx」。\n\
     判据是三分，不是一刀切：\n\
     · 产物，用户要看 → `legion_show(path)`\n\
     · 聊天里已经能直接渲染的（`![]()` 图 / mermaid / 视频地址）→ 已经在眼前，不用再 show\n\
     · 证据（草稿 / 探针 / 测试输出 / 日志）→ 不是产物，原文贴进回复或 PR\n\
     `legion_browser` 不能顶替它：那个默认无头，开着用户也看不见。\n\
     `[名字](绝对路径)` 仍然有用 —— 点它用系统默认程序打开；指向**目录**就打开那个目录。\n\
     坑跟贴图一样：**必须写绝对路径**，别加 `file://` 前缀。\n\
     额外一条：路径里**有空格**时用尖括号包起来——\n\
     `[季度报告](<{PREFIX}/My Documents/报告 2026.pdf>)`（这写法是 CommonMark 的要求，不加就会截断）。\n\
     中文名不用包，直接写就行。\n\
     \n## 关于回复末尾的反问\n\n\
     [IMPORTANT] 你在**列选项、或者在结尾反问用户**的时候，写成：\n\
     `[再找几张他年轻时候的照片对比](legion://ask)`\n\
     legion 会把它渲染成一个按钮，用户点一下就快速发给你 —— 不用自己敲字回复。\n\
     写法就是普通 markdown 链接，**文案即内容**（点哪个发哪个），\n\
     所以文案要写完整 —— 别写「选项一」这种。\n\
     只给**具体动作**加按钮。「还有什么要问的吗」这种不算动作，别加。\n\
     \n\
     推荐的选项，在文案最前面加一个 emoji（用哪个随你，✅ 👍 都行），\n\
     让用户一眼看出哪个是你推荐的。**只标一个** —— 两个都标等于没推荐。\n\
     例：`[✅ 让我看 #72](legion://ask)`（emoji 写在**链接文案里**）\n";

    // ⚠️ `{MAIL_MARKER}` 的值取自 `legion_mail::render::MARKER` —— **不是**在这里再写一份。
    //    这个标记是成对的事实：投递文案写它，guidance 按它教 agent 认出传呼消息。
    //    两边各写一份字面量 = 改一处就静默失效（agent 认不出 ⇒ 把信当成用户在聊天里说的）。
    text.replace("{PREFIX}", prefix)
        .replace("{MAIL_MARKER}", legion_mail::render::MARKER)
}

/// ⭐ **`ProcessNotifier` 的实现**（issue #495 阶段 ④）—— 把「跑完了」插回 agent。
///
/// # 它为什么这么小
///
/// 因为它要干的只有一件事，而且**借的是 `submit()` 的现成路径**：
///
/// ```text
/// 拿锁 → 找到这个 agent 的 Entry → clone 出 Arc<AgentRuntime> → 放锁 → submit
/// ```
///
/// 跟 [`IdesAgentHost::submit`] 的 ①②③ 一模一样的顺序 ——
/// **锁内只查表 + clone Arc，锁外才调外部方法**。持锁调外部代码是死锁配方。
///
/// # ⚠️ 三种「静默返回」都是**故意的**
///
/// | 情况 | 为什么不该报错 |
/// |---|---|
/// | agent 已经被关掉了 | 通知没人接是**正常**的（用户关了这个会话）。报错只会给日志添噪音 |
/// | `submit` 失败 | 同上 —— 没有调用方在等这个结果，它发生在后台线程里 |
/// | 表中毒 | 跟 `lock()` 一样，带病继续比永久不可用强 |
///
/// ⚠️ **不要**把这些改成 `panic!` / `unwrap`：它们跑在轮询线程上，
/// 线程死掉 = **后续所有后台任务都不再通知**，而且没人会发现
/// （表照常工作，只是没人被叫）。
/// 泵的出口 —— [`legion_mail::pump::Deliverer`] 的真实实现。
///
/// ## ⚠️ 两条语义，都是刻意选的
///
/// | 情况 | `is_busy` | `submit` | 为什么 |
/// |---|---|---|---|
/// | 地址不是 `legion` 通道 | `false` | `Err(哪个通道)` | 做成「静默跳过」= 那封信永远不投、且没人知道 |
/// | 这个人不在册 | `false` | `Err(没这个 agent)` | 沿用 `AgentHost::is_busy` 的既有语义（没有 ⇒ 不忙） |
///
/// 两条都会让泵走 `mark_failed` + 退避 60 秒，**不会死循环**，也不会把别人堵住。
///
/// ## 为什么 `submit` 只投一条系统消息
///
/// 正文不进 prompt（那是「有资格只发摘要」的落地），只投一句带 `pack_id` 的摘要。
/// 文案在 `legion_mail::render`——放这儿就成了一份私有副本，
/// 迟早跟 guidance 里「【传呼】是投递侧写的」那条漂。
pub struct HostDeliverer {
    agents: Arc<Mutex<HashMap<String, Entry>>>,
    /// 投递时发现 agent 还没建 host，按需补建的钩子（#prewarm-on-delivery）。
    ///
    /// ⚠️ **契约**：幂等；返回 `Ok(())` 时 `id` 必须已经在 `agents` map 里。
    ///    否则 submit 重查仍落空、按「没有这个 agent」退避。
    ///
    /// 为什么是钩子而不是在这里直接建：`host.create` 要在 agent 进程外做
    /// （读 profile 造 spec + `AppHandle` 做 sink + 幂等去重都住在壳的
    /// `AgentService::ensure_created`）。ides 层只认这张 map，够不到那些。
    /// 钩子默认 `None` ⇒ 行为跟加这个字段之前逐字一致。
    ensurer: Option<DeliveryEnsurer>,
}

impl HostDeliverer {
    /// 装一个「投递前按需预热」的钩子（builder，消费 self）。
    ///
    /// 钩子只在 `submit` 查表没命中时调用；命中时一行都不跑。
    pub fn with_ensurer(self: Arc<Self>, ensurer: DeliveryEnsurer) -> Arc<Self> {
        // Arc 里的字段不可变 ⇒ 在 clone 出来的裸值上改好，再包回 Arc。
        // （调用方只有一份 Arc，且此刻泵还没起来，没有别名在读。）
        let mut owned = Arc::try_unwrap(self).unwrap_or_else(|_| {
            panic!("with_ensurer 需要独占的 Arc<HostDeliverer>（泵启动前调用）")
        });
        owned.ensurer = Some(ensurer);
        Arc::new(owned)
    }
}

impl legion_mail::pump::Deliverer for HostDeliverer {
    fn is_busy(&self, who: &legion_mail::address::Address) -> bool {
        let Ok(id) = crate::mail_pump::agent_id_of(who) else {
            // 外通道的地址不归本机泵投 —— 说「不忙」，让 `submit` 去报真原因。
            return false;
        };
        let runtime = {
            let guard = self.agents.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(&id).map(|e| e.runtime.clone())
        };
        match runtime {
            Some(rt) => rt.is_busy(),
            None => false,
        }
    }

    fn submit(
        &self,
        who: &legion_mail::address::Address,
        pack: &legion_mail::deliver::DeliveryPack,
    ) -> Result<(), String> {
        let id = crate::mail_pump::agent_id_of(who).map_err(|e| e.to_string())?;

        // ── ① 锁内只做「查表 + clone Arc」──
        //
        // 没命中时若有 ensurer，先放锁、调它幂等补建，再**重新查表**。
        // ⚠️ 必须在锁外调 ensurer：它内部走 host.create（开 redb、起后台循环），
        //    持锁调容易埋死锁，而且 create 完成后要改的就是这张 map。
        let found = {
            let guard = self.agents.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .get(&id)
                .map(|e| (e.runtime.clone(), e.turn_origin.clone()))
        };
        let (runtime, turn_origin) = match found {
            Some(pair) => pair,
            None => {
                if let Some(ensurer) = &self.ensurer {
                    ensurer(&id)?;
                    // 重查 —— ensurer 的契约是成功了 id 就在 map 里。
                    let again = {
                        let guard = self.agents.lock().unwrap_or_else(|e| e.into_inner());
                        guard
                            .get(&id)
                            .map(|e| (e.runtime.clone(), e.turn_origin.clone()))
                    };
                    match again {
                        Some(pair) => pair,
                        None => return Err(format!("没有这个 agent：{id}")),
                    }
                } else {
                    return Err(format!("没有这个 agent：{id}"));
                }
            }
        };

        // ── ② **先记「这一批叫醒了谁」，再投** ──
        //
        // ⚠️⚠️ 顺序不能反。`runtime.submit` 一旦把输入塞进队列，agent 空闲时
        //    **立刻**开始跑 turn，`TurnStart` hook 会去认领这批 ——
        //    晚一行就是「那个轮读到一个空槽」⇒ 永远 `Fresh`，而**不报错**。
        //
        // ⚠️ 光靠这段注释守不住，所以两件事收进了 `mark_then_deliver`，
        //    它旁边有一条测试断言「闭包跑的时候槽已经满了」。
        //
        // ⚠️ 只记「是泵叫醒的」还不够：`pack` 里那几封信就是下一跳读链号的东西。
        crate::turn_origin::mark_then_deliver(
            &turn_origin,
            &pack.pack_id,
            pack.message_ids().into_iter().map(str::to_owned).collect(),
            // ── ③ 锁外投递（持锁调外部方法容易埋死锁）──
            || runtime.submit(Input::system(legion_mail::render::render_pack(pack))),
        );
        Ok(())
    }
}

pub struct HostProcessNotifier {
    /// ⚠️ 是**同一份** `Arc`，不是拷贝 —— 跟 host 共享同一个 Mutex
    agents: Arc<Mutex<HashMap<String, Entry>>>,
}

impl legion_core::ports::ProcessNotifier for HostProcessNotifier {
    fn finished(&self, agent: &str, notice: legion_core::ports::ProcessNotice) {
        // ── ① 锁内只做「查表 + clone Arc」──
        let runtime = {
            let guard = self.agents.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(agent).map(|e| e.runtime.clone())
        };

        // ⚠️ agent 不在了 ⇒ 静默（用户关了它 / 重启过）。不是错误。
        let Some(runtime) = runtime else {
            return;
        };

        // ── ② 锁外投递 ──
        //
        // ⚠️ 文案在 core（`ProcessNotice::message`）—— 四个 kind 共用一句，
        //    放这儿就成了一份私有副本，迟早跟别的 kind 漂。
        runtime.submit(Input::system(notice.message()));
    }

    /// ⭐ **watchdog 自带文案的通知**（issue #221）。
    ///
    /// 路径跟 [`Self::finished`] 完全一样（查表 → clone Arc → 锁外 submit），
    /// 区别只在：文案是 watchdog 自己拼好的「条件达成 / 超时 / 失败」，
    /// 不走 `ProcessNotice::message()` 那句「后台结束」。
    fn notify(&self, agent: &str, text: String) {
        let runtime = {
            let guard = self.agents.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(agent).map(|e| e.runtime.clone())
        };
        let Some(runtime) = runtime else {
            return; // agent 不在了 ⇒ 静默
        };
        runtime.submit(Input::system(text));
    }

    /// ⭐ **「跑太久」告警**（issue #692）。
    ///
    /// 路径跟 [`Self::finished`] **完全一样** —— 查表 → clone Arc → 锁外 submit。
    /// 区别只在文案（那个在 core），以及这里**什么也不杀**。
    ///
    /// ## ⚠️ 只投一条消息，不碰进程
    ///
    /// 煊 11-19 拍的：**只通知，不 kill**。平台猜不准一条命令该跑多久
    /// （`npm run dev` 本来就该一直跑），判断权在 agent。
    /// 这里多写一行 `processes::stop()` 就把那个判断权抢走了。
    fn stalled(&self, agent: &str, notice: legion_core::ports::ProcessStall) {
        let runtime = {
            let guard = self.agents.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(agent).map(|e| e.runtime.clone())
        };

        let Some(runtime) = runtime else {
            return;
        };

        runtime.submit(Input::system(notice.message()));
    }
}

#[cfg(test)]
mod agent_tag_tests {
    use super::agent_tag_sendable;

    /// 正常的 agent 标识（`legion/<逻辑名>`）能发。
    #[test]
    fn 普通_slug_能发() {
        assert!(agent_tag_sendable("legion/er"));
        assert!(agent_tag_sendable("legion/er:refine"));
        assert!(agent_tag_sendable("legion/tckm.er"));
        assert!(agent_tag_sendable("legion/a_b-c"));
    }

    /// ⚠️ 发不出去的那些 —— 关键是**别让 agent 起不来**。
    ///
    /// ides-core 的 `validate_agent_tag` 会 `bail` ⇒ `with_endpoint` 返回 Err。
    /// 所以 legion 侧先问一句：问不过就**不打标**（也不伪造 slug）。
    #[test]
    fn 非可见_ascii_判为不可发() {
        assert!(!agent_tag_sendable("legion/阿德"), "中文应当拒");
        assert!(!agent_tag_sendable("legion/er 迹"), "空格应当拒");
        assert!(!agent_tag_sendable("legion/er\tx"), "控制字符应当拒");
        assert!(!agent_tag_sendable(""), "空串应当拒");
    }

    /// 边界：`!` 和 `~` 是 `0x21..=0x7E` 的两端，都算可见。
    #[test]
    fn 可见字符的边界值() {
        assert!(agent_tag_sendable("legion/!"));
        assert!(agent_tag_sendable("legion/~"));
        assert!(!agent_tag_sendable("legion/ "));
    }
}

/// #903：worker 数必须**真的接到 runtime 上**，且不许退回「不够用」的低值。
#[cfg(test)]
mod worker_threads_tests {
    use super::{HostError, IdesAgentHost, WORKER_THREADS};

    /// ⚠️ 这条能**真变红**：删掉 `with_credentials_and_factory` 里的
    /// `.worker_threads(WORKER_THREADS)`，`num_workers()` 就变成 tokio 默认值
    /// （= 核数 24），不等于常量 ⇒ 红。
    ///
    /// 它守的不是「数字是 8」，而是「**配置真的接上了**」——
    /// 一个写了却没人用的常量，和「全部合规」长得一模一样。
    #[test]
    fn runtime_真的拿着声明的_worker_数() {
        let host = IdesAgentHost::with_llm_factory(|_, _| {
            Err(HostError::Kernel("测试不该走到建 client".into()))
        })
        .expect("建 host 不该需要真凭据");

        assert_eq!(
            host.rt.metrics().num_workers(),
            WORKER_THREADS,
            "runtime 实际 worker 数跟常量对不上 —— .worker_threads() 那行是不是被删了？"
        );
    }

    /// 防回退：#903 实测 2 个并行 MCP 调用就能占死 2 个 worker（停摆 1000ms），
    /// 5 个调用被压成 ceil(5/2) × 1000 = 3000ms 串行。
    /// 而 agent 一轮发 5 个调用是常态 ⇒ 下界取实测能撑住的 8。
    ///
    /// ⚠️ `let` 绑定是故意的：直接写 `assert!(WORKER_THREADS >= 8)` 会触发
    /// `clippy::assertions_on_constants`（常量断言被当成废话）。判据本身没变。
    #[test]
    fn worker_数不得低于实测能撑住的并发上限() {
        let declared = WORKER_THREADS;
        assert!(
            declared >= 8,
            "降到 {declared} 会让 5 个并行调用重新退化成一波串行（#903 实测）"
        );
    }
}

/// #1678 C2：`preferences_root()` getter —— 壳靠它把偏好目录传给传呼泵。
///
/// 没有它壳只能改调 `.with_preferences_root(..)` 的先后顺序（值被 move 走了），
/// 或者干脆传 `None`（判据 10 那条源码针钉的就是这一步）。
#[cfg(test)]
mod preferences_root_tests {
    use super::{HostError, IdesAgentHost};

    fn a_host() -> IdesAgentHost {
        IdesAgentHost::with_llm_factory(|_, _| {
            Err(HostError::Kernel("测试不该走到建 client".into()))
        })
        .expect("建 host 不该需要真凭据")
    }

    /// 没装 ⇒ `None`（测试路径默认）。
    #[test]
    fn 没装_preferences_root_时返回_none() {
        assert!(
            a_host().preferences_root().is_none(),
            "默认该是 None（测试路径不读 preferences）"
        );
    }

    /// 装了 ⇒ `Some`，而且就是装进去的那个目录。
    #[test]
    fn 装了_preferences_root_就能拿出来() {
        let root = std::path::PathBuf::from("C:/profiles/prefs-root-test");
        let host = a_host().with_preferences_root(root.clone());
        assert_eq!(
            host.preferences_root().cloned(),
            Some(root),
            "getter 拿不到装进去的那个目录 —— 壳传 host.preferences_root().cloned() 会变 None"
        );
    }
}
