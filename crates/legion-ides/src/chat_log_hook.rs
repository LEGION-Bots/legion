//! **ChatLogHook** —— 把一轮对话落进 legion 的 `chat_log` 表。
//!
//! 这是 [`crate::assembly`] 里那条「落盘」链路的**内容侧**。
//!
//! ## 为什么是 Hook，不是 sink 装饰器
//!
//! | 方案 | 违规 | 要重复什么 |
//! |---|---|---|
//! | 壳里累积 | ❌ 违反「壳归壳」 | 前端那套 `AssistantTurn → Iter → Part` 的累积逻辑 |
//! | sink 装饰器 | ✅ | **同一套累积逻辑（Rust 再写一遍）** |
//! | **TurnEnd Hook** | ✅ | **什么都不用重复** |
//!
//! 上游在 `TurnEnd` 时已经**组装好整轮消息**（`TurnCtx.messages`），
//! 直接翻译就行。而且 `Message.reasoning` 就在里面 —— 思维链**免费拿到**。
//!
//! ## ⚠️⚠️ 必须用 `own_messages()`，不是 `messages`
//!
//! `TurnCtx.messages` **含从历史注入的消息**（`messages[1..1+history_len]`）。
//! 拿它落盘 ⇒ 每轮都把「注入的历史 + 本轮」存一份 ⇒ **嵌套重复**，
//! 而且每轮翻倍（ides-core 实测 5 轮就到 32 条，真实只需 10 条）。
//!
//! 上游踩过同一个坑并留了回归测试：
//! `record_hook_stores_only_this_turn_not_injected_history`。
//!
//! ## ⚠️ 为什么是**两个** Hook 实例（`start` / `end`）
//!
//! 需要「这一轮什么时候开始的」，而它只能在 `Stage::TurnStart` 记。
//! 但 `Hook::stage()` 一次只返回一个值 ⇒ 同一个结构注册两次，靠 `stage` 字段区分。
//!
//! ⚠️ **两个实例的 `name()` 必须不同** —— `Hooks::add` 是**按名字覆盖**的，
//! 同名的话第二个会静默顶掉第一个（于是永远记不到开始时间）。
//!
//! ## `elapsed_ms` 为什么留 `None`
//!
//! turn 级耗时在 ides-core **完全不存在**（只有 `ToolComplete` 的工具耗时）。
//! legion 现在的唯一事实源是**前端**（`chatStore` 用 `performance.now()` 掐表）。
//!
//! 适配器再掐一份 = 一个值两个事实源 ⇒ **不做**。
//! `None` 是诚实的表达（「没测到」≠「0 毫秒」）。
//!
//! ## 失败怎么办
//!
//! 落盘失败**不该让这一轮崩**（那一轮已经成功了）。所以：
//! - `append_turn` 出错 ⇒ 记 `tracing::error!` + 返回 `Ok(())`
//! - 只有「连消息都翻译不出来」这种结构性错误才往上抛
//!
//! ⚠️ 但**必须留下证据** —— 静默吞掉等于「用户以为存了，其实没有」。

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ides_core::ctx::TurnCtx;
use ides_core::hook::Stage;
use ides_core::{Hook, TurnEndReason};
use legion_core::chat_log;
use legion_core::db::Db;
use legion_core::domain::chat::{ChatMessage, ChatRole, ChatToolCall, ChatTurn, ChatTurnEnd};

/// 记「这一轮什么时候开始的」—— 两个实例共享。
///
/// 只保留**最近一轮**：不需要队列 —— 一个 agent 同一时刻只跑一轮（宿主层串行）。
struct StartedInfo {
    turn_id: u64,
    /// 给 `chat_turn.started_at` 用（UTC ISO8601，**存盘格式**）
    iso: String,
    /// 给「这轮花了多久」用（**单调时钟**，不受系统时间调整影响）
    ///
    /// ⚠️ 为什么不用 `SystemTime` 算差值：它是墙钟，用户校时/NTP 跳一下就
    /// 可能算出负数或荒谬值。`Instant` 单调递增，只用来测间隔。
    ///
    /// ⚠️ 为什么这里可以自己掐表（而适配器**不该**从别处拿耗时）：
    /// 这不是「第二份事实源」—— 那一轮只有这一个适配器实例，它测得的就是
    /// 这一轮在 legion 里的真实时长。前端那份是**另一个进程的视角**
    /// （含 IPC 和渲染排队），两者语义不同，各自诚实。
    at: std::time::Instant,
}

type Started = Arc<Mutex<Option<StartedInfo>>>;

pub struct ChatLogHook {
    db: Arc<Db>,
    /// 这个 hook 属于哪个 agent —— **构造时绑死**。
    ///
    /// ⚠️ `Hook::apply(&self, ctx)` 拿不到 agent 身份（`TurnCtx` 只有 turn_id），
    /// 所以只能在构造时绑。跟工具那边 `FsScope` 同一个道理。
    agent_id: String,
    /// 本次运行的标识 —— 见 [`ChatLogTarget::run_id`] 的说明（防跨运行 id 撞车）
    run_id: String,
    stage: Stage,
    started: Started,
}

impl ChatLogHook {
    /// 一对 hook（先 start 后 end），共享同一个「开始时间」槽。
    ///
    /// # 用法
    ///
    /// ```ignore
    /// let (start, end) = ChatLogHook::pair(db, agent_id);
    /// agent.hooks().add(Arc::new(start));   // Stage::TurnStart
    /// agent.hooks().add(Arc::new(end));     // Stage::TurnEnd
    /// ```
    ///
    /// ⚠️ 两个都要装。只装 `end` 不会报错，但 `started_at` 会退化成「结束时间」
    /// （见 [`Self::apply_end`] 的兜底）。`tests/chat_log_hook.rs` 有哨兵测试。
    pub fn pair(
        db: Arc<Db>,
        agent_id: impl Into<String>,
        run_id: impl Into<String>,
    ) -> (Self, Self) {
        let started: Started = Arc::new(Mutex::new(None));
        let agent_id = agent_id.into();
        let run_id = run_id.into();
        (
            Self {
                db: db.clone(),
                agent_id: agent_id.clone(),
                run_id: run_id.clone(),
                stage: Stage::TurnStart,
                started: started.clone(),
            },
            Self {
                db,
                agent_id,
                run_id,
                stage: Stage::TurnEnd,
                started,
            },
        )
    }

    /// 名字必须带 stage 后缀 —— 否则 `Hooks::add` 会按名字互相覆盖。
    fn hook_name(stage: Stage) -> &'static str {
        match stage {
            Stage::TurnStart => "chat-log-start",
            Stage::TurnEnd => "chat-log-end",
            // 这个结构只注册两档；别的位置不该出现
            Stage::PerIteration => "chat-log-iter",
        }
    }
}

#[async_trait]
impl Hook for ChatLogHook {
    fn name(&self) -> &str {
        Self::hook_name(self.stage)
    }

    fn stage(&self) -> Stage {
        self.stage
    }

    async fn apply(&self, ctx: &mut TurnCtx) -> anyhow::Result<()> {
        match self.stage {
            Stage::TurnStart => {
                if let Ok(mut guard) = self.started.lock() {
                    *guard = Some(StartedInfo {
                        turn_id: ctx.turn_id,
                        iso: legion_core::logging::now_iso8601(),
                        at: std::time::Instant::now(),
                    });
                }
                Ok(())
            }
            Stage::TurnEnd => self.apply_end(ctx).await,
            // 不注册在这一档；真被调到了也不做事
            Stage::PerIteration => Ok(()),
        }
    }
}

impl ChatLogHook {
    async fn apply_end(&self, ctx: &TurnCtx) -> anyhow::Result<()> {
        // ── ① 拿开始时间 + 算耗时 ──
        //
        // ⚠️ 兜底：没记到开始时间时，`started_at` 退化成结束时间、
        //    `elapsed_ms` 留 `None`（**不编一个猜的数**），并在日志里喊一声。
        //    正常情况一定会命中（TurnStart hook 在循环开始前跑）。
        let (started_at, elapsed_ms) = {
            let mut guard = self.started.lock().ok();
            match guard.as_mut().and_then(|g| g.take()) {
                Some(info) if info.turn_id == ctx.turn_id => {
                    // ⚠️ `as_millis()` 是 u128，转 i64 前先夹住 —— 超过
                    //    i64::MAX 毫秒是 2.9 亿年，但别让转换溢出（panic）。
                    let ms = info.at.elapsed().as_millis().min(i64::MAX as u128) as i64;
                    (info.iso, Some(ms))
                }
                _ => {
                    tracing::warn!(
                        target: "legion::chat_log",
                        "没记到 turn {} 的开始时间（TurnStart hook 没装？）—— \
                         started_at 退化成结束时间，耗时留空（不编）",
                        ctx.turn_id
                    );
                    (legion_core::logging::now_iso8601(), None)
                }
            }
        };

        // ── ② 翻译 ──
        //
        // ⚠️⚠️ `own_messages()` —— **不是** `ctx.messages`。
        //    后者含注入的历史，会嵌套重复。见模块文档。
        let messages: Vec<ChatMessage> = ctx.own_messages().iter().map(translate).collect();

        let turn = ChatTurn {
            // ⚠️⚠️ **必带 run_id**（2026-10-27 真 bug）：
            // 上游 `turn_id` 是实例内自增，重启后从 1 重来。
            // 只用 `{agent}#{turn_id}` 会和上次运行的记录撞主键
            // ⇒ `append_turn` 的幂等逻辑把新一轮当成「存过了」**静默丢弃**。
            //
            // ⚠️ 工具审计（`ToolAuditSink::turn_key`）必须用**同一个拼法**，
            // 否则 `chat_tool_call.turn_id` 关联不上 `chat_turn.id`。
            id: format!("{}#{}#{}", self.agent_id, self.run_id, ctx.turn_id),
            agent_id: self.agent_id.clone(),
            started_at,
            // ⭐ 适配器自己测的「这一轮在 legion 里花了多久」。
            //
            // ⚠️ 这跟前端那个数**不是同一个东西**，别当成「重复事实源」：
            //    - 前端：从 submit 到 done 收到（含 IPC、渲染排队）
            //    - 这里：从 TurnStart 到 TurnEnd（agent 真正在跑）
            //    历史消息只能用这个（前端那个刷新就没了）。
            //
            // ⚠️ 之前这里是写死的 `None` —— 于是刷新后耗时永远消失，
            //    那个「耗时小戳」在历史消息上再也不出现。2026-10-27 修。
            elapsed_ms,
            end_reason: ctx.end_reason.and_then(translate_end),
            // ⚠️ 错误详情 `TurnCtx` 里没有（`end_reason` 只说是 Failed，不说为什么）。
            //    留 None，不编。
            error: None,
            messages,
        };

        // ── ③ 落盘（挪到阻塞线程池）──
        //
        // `Db::with` 是同步的（`Mutex<Connection>`）。直接在 async 里调会占着
        // tokio worker 等 SQLite I/O —— 单次几毫秒，但不该赌它永远这么快。
        let db = self.db.clone();
        let turn_id = turn.id.clone();
        let res = tokio::task::spawn_blocking(move || chat_log::append_turn(&db, &turn)).await;

        // ── ④ 失败只记录，不让这一轮崩 ──
        match res {
            Ok(Ok(_seq)) => Ok(()),
            Ok(Err(e)) => {
                tracing::error!(
                    target: "legion::chat_log",
                    "聊天记录落盘失败（{turn_id}）：{e} —— 这一轮对话**没有存下来**"
                );
                Ok(())
            }
            Err(join_err) => {
                tracing::error!(
                    target: "legion::chat_log",
                    "落盘任务 panic（{turn_id}）：{join_err} —— 这一轮对话**没有存下来**"
                );
                Ok(())
            }
        }
    }
}

/// `ides_core::Message` → [`ChatMessage`]（**纯翻译，不加工**）。
///
/// ⚠️ 一个 `if` 都没有 —— 这正是适配器该有的形状（「只翻译，不决策」）。
fn translate(m: &ides_core::Message) -> ChatMessage {
    ChatMessage {
        role: translate_role(m.role),
        content: m.content.clone(),
        // ⚠️ 图片在 parts 里，content 只是文本视图 ⇒ 不搬 parts = 图片永久丢失
        parts: m.parts.iter().map(translate_part).collect(),
        // ⚠️ 原样搬。`None` = 这轮没思考，不是「有但没存」。
        reasoning: m.reasoning.clone(),
        tool_calls: m
            .tool_calls
            .iter()
            .map(|c| ChatToolCall {
                id: c.id.clone(),
                name: c.name.clone(),
                // 原始 JSON 原文照存：解析/美化/截断都是**不可逆**的加工
                arguments: c.arguments.clone(),
            })
            .collect(),
        tool_call_id: m.tool_call_id.clone(),
    }
}

fn translate_part(p: &ides_core::Part) -> legion_core::domain::chat::ChatPart {
    use legion_core::domain::chat::ChatPart;
    match p {
        ides_core::Part::Text(s) => ChatPart::Text { text: s.clone() },
        ides_core::Part::Image { url } => ChatPart::Image { url: url.clone() },
    }
}

fn translate_role(r: ides_core::Role) -> ChatRole {
    match r {
        ides_core::Role::System => ChatRole::System,
        ides_core::Role::User => ChatRole::User,
        ides_core::Role::Assistant => ChatRole::Assistant,
        ides_core::Role::Tool => ChatRole::Tool,
    }
}

/// `Completed` → `None`（正常收尾不需要一个枚举值来表示「一切正常」）。
fn translate_end(r: TurnEndReason) -> Option<ChatTurnEnd> {
    match r {
        TurnEndReason::Completed => None,
        TurnEndReason::Aborted => Some(ChatTurnEnd::Aborted),
        TurnEndReason::MaxIterations => Some(ChatTurnEnd::MaxIterations),
        TurnEndReason::Failed => Some(ChatTurnEnd::Failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⚠️ 两个实例的名字**必须不同** —— 同名的话 `Hooks::add` 会互相覆盖，
    /// 于是「开始时间」永远记不到，而**不会有任何报错**。
    #[test]
    fn two_instances_have_distinct_names() {
        let db = Arc::new(Db::open_in_memory().unwrap());
        chat_log::migrate(&db).unwrap();
        let (start, end) = ChatLogHook::pair(db, "t1", "run1");
        assert_ne!(
            Hook::name(&start),
            Hook::name(&end),
            "同名会被 Hooks::add 静默覆盖"
        );
        assert_eq!(Hook::name(&start), "chat-log-start");
        assert_eq!(Hook::name(&end), "chat-log-end");
    }

    #[test]
    fn stage_is_bound_at_construction() {
        let db = Arc::new(Db::open_in_memory().unwrap());
        let (start, end) = ChatLogHook::pair(db, "t1", "run1");
        assert!(matches!(start.stage(), Stage::TurnStart));
        assert!(matches!(end.stage(), Stage::TurnEnd));
    }

    #[test]
    fn completed_maps_to_none_not_a_variant() {
        assert_eq!(translate_end(TurnEndReason::Completed), None);
        assert_eq!(
            translate_end(TurnEndReason::Aborted),
            Some(ChatTurnEnd::Aborted)
        );
        assert_eq!(
            translate_end(TurnEndReason::MaxIterations),
            Some(ChatTurnEnd::MaxIterations)
        );
        assert_eq!(
            translate_end(TurnEndReason::Failed),
            Some(ChatTurnEnd::Failed)
        );
    }

    /// 翻译是纯搬运：4 个字段一个都不许改。
    #[test]
    fn translate_is_lossless() {
        let m = ides_core::Message {
            role: ides_core::Role::Assistant,
            content: "正文".into(),
            tool_calls: vec![ides_core::ToolCall {
                id: "c1".into(),
                name: "read".into(),
                arguments: r#"{"path":"a.rs"}"#.into(),
            }],
            tool_call_id: None,
            reasoning: Some("先读文件".into()),
            parts: vec![],
        };
        let got = translate(&m);
        assert_eq!(got.role, ChatRole::Assistant);
        assert_eq!(got.content, "正文");
        assert_eq!(got.reasoning, Some("先读文件".into()), "reasoning 不能丢");
        assert_eq!(got.tool_calls.len(), 1);
        assert_eq!(got.tool_calls[0].arguments, r#"{"path":"a.rs"}"#);
    }

    #[test]
    fn translate_keeps_none_as_none() {
        let m = ides_core::Message {
            role: ides_core::Role::User,
            content: "hi".into(),
            tool_calls: vec![],
            tool_call_id: None,
            reasoning: None,
            parts: vec![],
        };
        let got = translate(&m);
        assert_eq!(got.reasoning, None, "没有思考 ≠ 空字符串");
        assert!(got.tool_calls.is_empty());
    }
}
