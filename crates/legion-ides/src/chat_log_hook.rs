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
use legion_core::domain::chat::{
    ChatMessage, ChatOrigin, ChatRole, ChatToolCall, ChatTurn, ChatTurnEnd,
};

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

/// ⭐ **「这一轮真的存下来了」** —— 给界面听的（2026-12-04）。
///
/// ## 为什么需要这个口子
///
/// 被传呼中心唤醒的 agent 会在后台跑一轮。用户切到它时聊天区是空的：
/// 内存里没有骨架（`chatStore.route` 对没打开过的会话整批丢事件），
/// 库里也还没有这一轮（落库就发生在**这里**）。⇒ 它跑完了也没人告诉界面，
/// 用户得切走再切回才看得到。
///
/// ## ⚠️ 为什么不在前端接 `done` 事件
///
/// 能接，但那要求「落库早于 `done`」这个**跨 crate 的时序**成立
/// （当前确实成立：`ides_core::Agent::drive` 先 `await` TurnEnd hook、
/// `run_inputs` 才 emit `Done`）。将来那边改成 fire-and-forget 落库时，
/// 前端会静默回到「空着」——而没有任何东西会报错。
///
/// ⇒ 这里把**事实**报出去：`append_turn` 成功之后才调，失败不调。
///
/// ## ⚠️ 为什么不属于 `legion-ides` 的实现
///
/// 铁律：`legion-ides` 不碰 tauri（判据：`cargo test -p legion-ides` 能单跑）。
/// `AppHandle` 是壳的类型 ⇒ 壳实现这个 trait 递进来，
/// 跟 `todo_tool::TodoNotifier` / `DocPresenter` 完全同一个分工。
pub trait ChatLogNotifier: Send + Sync {
    /// 一轮已经完整写进库（`chat_turn` + `chat_message` 都已落盘）。
    fn turn_saved(&self, agent_id: &str);
}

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
    /// 「这一轮存下来了」告诉谁（`None` = 不说 —— 测试路径 / 没装壳）。
    ///
    /// ⚠️ 只在 `append_turn` **成功**后调：落盘失败时说「存下来了」就是撒谎，
    /// 而谎在这里的后果是「界面重读一次库、还是空的」。
    notifier: Option<Arc<dyn ChatLogNotifier>>,
}

impl ChatLogHook {
    /// 一对 hook（先 start 后 end），共享同一个「开始时间」槽。
    ///
    /// # 用法
    ///
    /// ```text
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
        Self::pair_with_notifier(db, agent_id, run_id, None)
    }

    /// 同上，但**装上「存下来了」的通知口**（生产路径用这个）。
    ///
    /// ⚠️ 为什么不让 `pair` 多一个参数：`pair` 有 6+ 处调用点（全是测试），
    /// 给了 `None` 只为了让它编过 = 把一条「这里不通知界面」的事实伪装成选择。
    /// 两个构造函数各说各的，谁看谁明白。
    pub fn pair_with_notifier(
        db: Arc<Db>,
        agent_id: impl Into<String>,
        run_id: impl Into<String>,
        notifier: Option<Arc<dyn ChatLogNotifier>>,
    ) -> (Self, Self) {
        let started: Started = Arc::new(Mutex::new(None));
        let agent_id = agent_id.into();
        let run_id = run_id.into();
        // ⚠️ 两个实例都要挂：只有 `end` 会用到它，但两个实例是**同一份配置**
        //     的一份拷贝 —— 只给 `end` 挂会让「哪一半缺了什么」变成隐式知识。
        (
            Self {
                db: db.clone(),
                agent_id: agent_id.clone(),
                run_id: run_id.clone(),
                stage: Stage::TurnStart,
                started: started.clone(),
                notifier: notifier.clone(),
            },
            Self {
                db,
                agent_id,
                run_id,
                stage: Stage::TurnEnd,
                started,
                notifier,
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

        // ⚠️ 「为什么结束」有三种可能，落库只装得下两种 —— 先在类型上分开，
        //    再看要不要报警。见 [`EndReason`] 的说明。
        let end = resolve_end_reason(ctx.end_reason);
        if end == EndReason::Unknown {
            // ⭐ 这条 warn 就是「A 方案」的全部意义：
            //    `NULL` 既可以表示「正常完成」也可以表示「不知道」，
            //    光看数据库分不出来 ⇒ 只能靠这里留证据。
            //
            // ⚠️ 落库**仍然**是 NULL（不编一个假的 Completed 出来，
            //    也不改成 Failed —— 我们不知道发生了什么，就说不知道）。
            tracing::warn!(
                target: "legion::chat_log",
                agent_id = %self.agent_id,
                turn_id = ctx.turn_id,
                "聊天记录：这一轮结束时 ctx.end_reason 是 None —— \
                 `ctx.settle()` 没跑，或者上游改了 settle/hook 的顺序。\
                 落库的 end_reason 会是 NULL，但**这不代表正常完成**"
            );
        }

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
            // ⚠️ 用 `end.to_db()`，**不是** `ctx.end_reason.and_then(translate_end)`
            //    —— 后者把「正常完成」和「还没 settle」压成同一个 None。
            //    Unknown 的 warn 在上面已经打过了。
            end_reason: end.to_db(),
            // ⭐ 从 **`ctx`** 读，不是从事件读（2026-11-09）。
            //
            // ⚠️⚠️ 为什么必须是 ctx：`Stage::TurnEnd` hook **早于**
            // `AgentEvent::Done` 的 emit（`agent.rs`：drive → hook → finish_turn
            // → 回到 run 里才 emit Done）。落库发生在 hook 里 ⇒ 那时 Done
            // 还没发 ⇒ 从事件拿不到。而 `apply_end` 只拿得到 `&TurnCtx`，
            // 所以 `ctx.last_finish` 是**唯一**能到落库的路径。
            //
            // 判据：同一个事实要是走了两条路径（实时流 vs 落库），必须确认
            // 两条都能拿到它 —— 否则就是「实时看得见、刷新就没了」。
            last_finish: crate::translate::finish(ctx.last_finish),
            // ⚠️ 错误详情 `TurnCtx` 里没有（`end_reason` 只说是 Failed，不说为什么）。
            //    留 None，不编。
            error: None,
            messages,
            // 写入这一刻还没有 seq（自增主键由 SQLite 分配）——
            // 翻页用的是**读出来**的 seq，见 `list_turns_full`。
            seq: None,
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
            Ok(Ok(_seq)) => {
                // ⭐ **存下来了才算数**（2026-12-04）—— 通知放在这里而不是上面：
                //    落盘失败时告诉界面「存好了」= 让前端去读一个不存在的轮次，
                //    用户那边表现就是「闪了一下，还是空的」。
                //
                // ⚠️ 这行必须在 `append_turn` **之后**：`spawn_blocking` 上面已经
                //    `await` 过，所以走到这里时 `chat_turn` + `chat_message` 都在库里了。
                if let Some(n) = &self.notifier {
                    n.turn_saved(&self.agent_id);
                }
                Ok(())
            }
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
        // ⭐ 搬来源（2026-11-01，ides-core#18）。
        //
        // 这不是「加工」，是**搬运一个之前没搬的字段** —— `translate` 的职责
        // 就是把上游的事实原样搬过来，不判断、不修饰。
        //
        // ⚠️ 上游 `Origin` 是**必有值**的（三值枚举，`User` 是 default），
        //    所以我们这边永远是 `Some(..)`，`None` 只会出现在**老数据**读回时。
        //
        // ## ⚠️⚠️ `Tail` 不该走到这里（ides-core#63 / PR #70）
        //
        // `TailBlock` 渲染出来的那条消息 **不进 `messages`** —— 它由
        // `TurnCtx::for_request()` 在发请求时拼进去，而这里是 `own_messages()`
        // （`messages` 的子切片）。
        //
        // ⇒ **正常路径下这个分支永远不会命中。**
        //
        // ## 那为什么不写 `Tail => ChatOrigin::Injected`
        //
        // 那样写会**把一个坏掉的不变量藏起来**：万一将来有人把 tail 塞进
        // `messages`（比如改了 `for_request` 的实现），`Tail` 就会真的出现在这里，
        // 而静默映射成 `Injected` 的表现是「聊天记录里多了一条用户没打过的气泡」——
        // 看起来完全正常，没人会去查。
        //
        // ⇒ 写 `unreachable!`：**真收到它就炸**，而不是默默落盘。
        //    `debug` 下炸得早，`release` 下也会留下一条 panic 日志（不是静默）。
        origin: Some(match m.origin {
            ides_core::Origin::User => ChatOrigin::User,
            ides_core::Origin::Injected => ChatOrigin::Injected,
            ides_core::Origin::Tail => unreachable!(
                "tail 块进了 own_messages —— 它不该在 messages 里。\
                 这破坏了 `for_request()` 不污染 `messages` 的不变量（ides-core#63）"
            ),
        }),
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

/// 「这一轮为什么结束」的**三种**可能。
///
/// ⚠️⚠️ 为什么要有这个 enum —— 落库只装得下**两种**值，三种语义会压扁：
///
/// | 实际 | `ctx.end_reason` | 落库 `end_reason` |
/// |---|---|---|
/// | 正常跑完 | `Some(Completed)` | `NULL` |
/// | 中断/超迭代/失败 | `Some(Aborted/…)` | `'aborted'`/… |
/// | ⚠️ **不知道怎么结束的** | **`None`**（settle 没跑） | **`NULL`** ← 跟「正常」撞了 |
///
/// `NULL` 在 schema 里的定义是**「不知道」**（见 `chat_log` 建表注释），
/// 但「正常完成」也落 `NULL` ⇒ **光看数据库分不出这两者**。
///
/// ⇒ 判据：**值层面区分不了的，就在类型层面先分开**，
/// 让「该 warn 的那条路」有地方可写，而不是靠注释提醒下一个人。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndReason {
    /// 正常跑完（`Completed`）→ 落库 `NULL`
    Completed,
    /// 异常结束 → 落库对应枚举字符串
    Ended(ChatTurnEnd),
    /// ⚠️ `ctx.end_reason` 是 `None` —— `ctx.settle()` 没跑，或上游改了顺序
    Unknown,
}

impl EndReason {
    /// 落库值。⭐ `Completed` 和 `Unknown` **都**是 `None` —— 所以调用方
    /// 必须用 [`resolve_end_reason`] 的枚举值区分，不能拿这个函数的返回值区分。
    fn to_db(self) -> Option<ChatTurnEnd> {
        match self {
            Self::Ended(e) => Some(e),
            Self::Completed | Self::Unknown => None,
        }
    }
}

/// 把 `TurnCtx.end_reason` 解成三种可能。
///
/// ⚠️ **不要写成 `ctx.end_reason.and_then(translate_end)`** ——
/// 那样「正常完成」和「还没 settle」会压成同一个 `None`，
/// 「不知道」就被静默当成「正常完成」了。
fn resolve_end_reason(raw: Option<TurnEndReason>) -> EndReason {
    match raw {
        Some(r) => match translate_end(r) {
            Some(end) => EndReason::Ended(end),
            None => EndReason::Completed,
        },
        None => EndReason::Unknown,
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
            // ⚠️ 上游判据「这句话是不是人说的」⇒ assistant 不是，标 Injected。
            //    这里**显式写出**而不是靠 Default：这条测试正是验「搬运不加工」，
            //    漏搬 origin 就该被它抓住。
            origin: ides_core::Origin::Injected,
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
            origin: ides_core::Origin::User,
        };
        let got = translate(&m);
        assert_eq!(got.reasoning, None, "没有思考 ≠ 空字符串");
        assert!(got.tool_calls.is_empty());
    }

    /// ⭐⭐ **来源必须原样搬过来**（2026-11-01，ides-core#18）。
    ///
    /// 这条测试是「漏搬」的**反例**：`translate` 如果不搬 `origin`，
    /// 上游标的 `Injected` 会在这一层丢掉 ⇒ 前端又把 `[IMPORTANT]` 画成用户气泡。
    ///
    /// ⚠️ 两条**必须一起测**：只测 `Injected` 的话，「全填 Injected」的实现
    /// 也能过；只测 `User` 的话，「全填 User」能过。只有成对才验得出「搬运」。
    #[test]
    fn translate_carries_origin_both_ways() {
        let mk = |origin| ides_core::Message {
            role: ides_core::Role::User,
            content: "同样的话".into(),
            tool_calls: vec![],
            tool_call_id: None,
            reasoning: None,
            parts: vec![],
            origin,
        };

        // 人说的
        assert_eq!(
            translate(&mk(ides_core::Origin::User)).origin,
            Some(ChatOrigin::User),
            "用户消息必须搬成 ChatOrigin::User"
        );

        // 引擎注入的（ABORT_NOTICE 就是这条）
        assert_eq!(
            translate(&mk(ides_core::Origin::Injected)).origin,
            Some(ChatOrigin::Injected),
            "注入消息必须搬成 ChatOrigin::Injected —— 漏搬就等于没修 #18"
        );

        // ⚠️ 负向对照：两条 role 相同、content 相同，**只有 origin 不同**，
        //    搬完之后必须仍然分得开。这证明判据是来源不是文本。
        let a = translate(&mk(ides_core::Origin::User));
        let b = translate(&mk(ides_core::Origin::Injected));
        assert_eq!(a.role, b.role);
        assert_eq!(a.content, b.content);
        assert_ne!(a.origin, b.origin, "同样的文本，来源必须能分开");
    }

    // ── end_reason：三种可能不能在落库前被压扁 ──

    #[test]
    fn completed_is_completed_not_unknown() {
        assert_eq!(
            resolve_end_reason(Some(TurnEndReason::Completed)),
            EndReason::Completed
        );
    }

    /// ⭐ 这条是这次改动的**核心判据**。
    ///
    /// `None`（settle 没跑）和 `Some(Completed)`（正常跑完）落库**都是 NULL**，
    /// 但语义完全相反。这一条断言它们在**类型层面**分得开 ——
    /// 分不开就没法给「不知道」那条路打 warn。
    #[test]
    fn not_settled_is_unknown_not_completed() {
        let unknown = resolve_end_reason(None);
        assert_eq!(unknown, EndReason::Unknown, "None 必须是 Unknown");
        assert_ne!(
            unknown,
            EndReason::Completed,
            "⚠️ 「还没 settle」不能跟「正常完成」混成一种"
        );

        // 落库值确实一样（都是 None）—— 正因如此才必须靠类型区分
        assert_eq!(unknown.to_db(), EndReason::Completed.to_db());
    }

    #[test]
    fn abnormal_end_reasons_keep_their_variant() {
        for (raw, want) in [
            (TurnEndReason::Aborted, ChatTurnEnd::Aborted),
            (TurnEndReason::MaxIterations, ChatTurnEnd::MaxIterations),
            (TurnEndReason::Failed, ChatTurnEnd::Failed),
        ] {
            let got = resolve_end_reason(Some(raw));
            assert_eq!(got, EndReason::Ended(want), "{raw:?} 不该被映射成别的");
            assert_eq!(got.to_db(), Some(want), "{raw:?} 要真的落进库");
        }
    }
}
