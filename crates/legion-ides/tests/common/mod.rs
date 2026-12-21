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

// ══════════════════════════════════════════════════════════════
// #697：测试的「家」必须每个测试一份
// ══════════════════════════════════════════════════════════════

/// 测试用的临时「家」—— **每个测试一份**，测试跑完自动删。
///
/// # 为什么不能再用固定名
///
/// 原来每个测试文件都写：
///
/// ```rust,ignore
/// fn tmp_ws() -> PathBuf {
///     let d = std::env::temp_dir().join("legion-test-workspace");  // ← 固定名
///     std::fs::create_dir_all(&d).ok();
///     d
/// }
/// ```
///
/// 同一个 binary 里多条测试并发调它 ⇒ **拿到同一个目录**：
///
/// | 行为 | 后果 |
/// |---|---|
/// | 甲 `remove_dir_all` 乙正在写的目录 | 乙的数据凭空消失 |
/// | 两个测试写 `memory.db` / 日志 | 断言看到别人的内容 |
///
/// 症状是「**单跑绿、全量偶尔红**」，而且每次红的测试不一样 ——
/// 没人会想到是共享目录，都会去查那个测试本身的逻辑。
///
/// # 为什么用 `thread_local`（而不是返回一个 guard）
///
/// libtest 默认**每个测试跑在自已的线程里** ⇒ 一个线程就是一个测试，
/// `thread_local` 天然就是「每个测试一份」，而且线程结束时 `TempDir`
/// 跟着 drop ⇒ **目录自动删**，不需要每个调用点都小心地绑变量。
///
/// 这比「返回 guard、调用方自己保证活到测试结束」稳得多：
/// 后者只要有一次写成 `agent_for_test(.., TempHome::new("x").to_path_buf())`，
/// guard 当场 drop、目录当场被删，而**编译能过、跑起来也不报错**。
///
/// ⚠️ 同一个测试里多次调 `temp_home` 返回**同一个**路径 —— 这是故意的：
/// 有些测试写 `home: ws().join(".home"), workspace: ws()`，靠的就是这一点。
///
/// ⚠️ 已知边界：`--test-threads=1` 时 libtest 在当前线程串行跑所有测试，
/// 它们会共用一份 —— 但那是**串行**，不会互相踩。
/// 同理，若将来有测试改成 `#[tokio::test(flavor = "multi_thread")]` 并在
/// 别的线程里调它，会拿到另一份（也仍然唯一，只是不再「同一测试同一个」）。
///
/// ⚠️ **还有一个真的边界**（实测 2026-11-20）：目录活到**线程退出**为止。
/// 所以在 `spawn` 出来的线程里拿的路径，子线程一 join 完就指着一片不存在了。
/// 这不是 bug，是「测试结束就清干净」的实现方式 —— 但如果你要把路径**跨线程带走**，
/// 得让那个线程一直活着（或者干脆在目标线程里现拿）。
/// 当前仓库里没有这种用法（所有 `tmp_ws()` 都在测试自己的线程里用）。
pub fn temp_home(tag: &str) -> std::path::PathBuf {
    thread_local! {
        // `RefCell<Option<..>>`：第一次调用时建，之后复用。
        static HOME: std::cell::RefCell<Option<tempfile::TempDir>> =
            const { std::cell::RefCell::new(None) };
    }
    HOME.with(|h| {
        let mut h = h.borrow_mut();
        if h.is_none() {
            *h = Some(
                tempfile::Builder::new()
                    .prefix(tag)
                    .tempdir()
                    .expect("建测试的临时家失败"),
            );
        }
        h.as_ref().expect("刚刚才填过").path().to_path_buf()
    })
}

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
        docs: None,
        todo_notify: None,
        schedule_notify: None,
        browser_notify: None,
        git_email: None,
        git_username: None,
        git_remote_base: None,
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
        docs: None,
        todo_notify: None,
        schedule_notify: None,
        browser_notify: None,
        git_email: None,
        git_username: None,
        git_remote_base: None,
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
    /// ⭐ 界面那边的文档展示口（`None` = 无头环境）
    docs: Option<std::sync::Arc<dyn legion_core::document::DocPresenter>>,
    /// ⭐ todo 改完通知界面那个口（`None` = 无头环境）。
    ///
    /// ## 为什么它必须存在
    ///
    /// 跟 `docs` 同一类：工具在 ides 里、`AppHandle` 在壳里，中间靠一个 trait。
    /// 漏接的症状是「agent 说它加了，用户开着面板就是看不见」，
    /// 而**工具不报错、库也真写进去了** —— 没有任何地方能自己暴露。
    /// ⇒ `tests/todo_notify_wire.rs` 走真装配链验证这一格。
    todo_notify: Option<std::sync::Arc<dyn legion_ides::todo_tool::TodoNotifier>>,
    /// ⭐ 闹钟改完到底通知了谁（**接线断言用**，2026-12-08）。
    ///
    /// 跟 `todo_notify` 同一个缺口，但更隐形：闹钟面板是按天铺的网格，
    /// agent 新建的那条会落在未来某一天的那一格里 —— 少一行不会被当场发现。
    /// ⇒ `tests/schedule_notify_wire.rs` 走真装配链验证这一格。
    schedule_notify: Option<std::sync::Arc<dyn legion_ides::schedule_tool::ScheduleNotifier>>,
    /// ⭐ agent 开浏览器后通知界面开投屏口（A 方案）—— 接线断言可用。
    browser_notify: Option<std::sync::Arc<dyn legion_ides::browser_tool_ex::BrowserOpenNotifier>>,
    /// ⭐ git 提交签名邮箱（`None` = 没配，`bash` 回落 `{id}@legion.local`）。
    ///
    /// ## 为什么这个字段必须存在（而不只是硬编码 `None`）
    ///
    /// 「字段存在」和「值到了工具层」是两件事。它中间隔着
    /// `TestAgent` → `AssembleOpts` → `LegionScope` → `BashTool` 四段，
    /// 断任何一段都不会报错，只会静默回落。
    /// ⇒ `tests/assembly.rs::装配链把_git_email_交给_bash_工具` 靠它走完整链。
    git_email: Option<String>,
    /// ⭐ 凭据库里的用户名（#848）—— 同理，它必须能走完整链到 `BashTool`。
    git_username: Option<String>,
    /// ⭐ 凭据匹配用的 URL 基（#848）—— 同理。
    git_remote_base: Option<String>,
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

    /// ⭐ 界面那边的文档展示口 —— 设了才能验「`legion_show` 把路径交给了界面」。
    ///
    /// ⚠️ 不设时 `legion_show` 对 HTML 会如实返回「这个环境没有界面」——
    /// 那是无头环境下的**正确**行为，不是失败。
    pub fn with_docs(
        mut self,
        presenter: std::sync::Arc<dyn legion_core::document::DocPresenter>,
    ) -> Self {
        self.docs = Some(presenter);
        self
    }

    /// todo 改完到底通知了谁（接线断言用）。
    pub fn with_todo_notify(
        mut self,
        notifier: std::sync::Arc<dyn legion_ides::todo_tool::TodoNotifier>,
    ) -> Self {
        self.todo_notify = Some(notifier);
        self
    }

    /// 闹钟改完到底通知了谁（接线断言用）。
    pub fn with_schedule_notify(
        mut self,
        notifier: std::sync::Arc<dyn legion_ides::schedule_tool::ScheduleNotifier>,
    ) -> Self {
        self.schedule_notify = Some(notifier);
        self
    }

    /// ⭐ 接上开浏览器后的投屏通知口（A 方案）—— 给接线断言用。
    pub fn with_browser_notify(
        mut self,
        notifier: std::sync::Arc<dyn legion_ides::browser_tool_ex::BrowserOpenNotifier>,
    ) -> Self {
        self.browser_notify = Some(notifier);
        self
    }

    /// 工作台。
    /// ⭐ 装上 git 提交签名邮箱（`AgentProfile::git_email`）。
    ///
    /// 存在的理由见字段注释：**为了能真的验「值到底走到工具层没有」**。
    pub fn with_git_email(mut self, email: impl Into<String>) -> Self {
        self.git_email = Some(email.into());
        self
    }

    /// ⭐ 装上凭据归属（#848）—— 两个必须一起配。
    ///
    /// 判据：`tests/assembly.rs` 里那两条「装配链把 … 交给 bash 工具」
    /// 验的是**值到底走到工具层没有** —— 四段中间断一段都不会报错。
    pub fn with_git_credential(
        mut self,
        username: impl Into<String>,
        remote_base: impl Into<String>,
    ) -> Self {
        self.git_username = Some(username.into());
        self.git_remote_base = Some(remote_base.into());
        self
    }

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
            // ⚠️ 测试不装付费能力开关：测的是「装配出来的 agent 有什么」，
            //    而真实开关会读测试机的 `~/.legion/preferences.json`（隔离之外的盘）。
            //    开关本身在 `capability_sync` 的单元测试里验（带临时目录）。
            websearch: None,
            datapro: None,
            // ⚠️ 媒体三件套同理（#1490）：测试不装 —— 真实开关会读测试机的
            //    `~/.legion/preferences.json`。开关与落盘在 `media_common` / `capability_sync` 的
            //    单元测试里验（各自带临时目录）。
            media: None,
            docs: self.docs,
            todo_notify: self.todo_notify,
            schedule_notify: self.schedule_notify,
            // ⭐ 测试不装 MCP notifier（无界面，agent 装完不需要刷启动台）。
            mcp_notify: None,
            browser_notify: self.browser_notify,
            // ⚠️ 默认 `None` —— 测试不装 agent 管理（它是壳的能力，
            //    替身会掩盖「谁真的有这个工具」这个问题）。
            agent_admin: None,
            // ⚠️ 默认 `None` —— 测的是「装配出来的 agent 有什么」，
            //    邮箱只有真的配了才有意义（见 `.with_git_email()`）。
            //    走完整链的验证在 `tests/assembly.rs`。
            git_email: self.git_email,
            git_username: self.git_username,
            git_remote_base: self.git_remote_base,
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

// ═══════════════════════════════════════════════════════════════════════
// ⭐ iter 打标的**唯一判据**（#289）
// ═══════════════════════════════════════════════════════════════════════

/// 断言「每个带 iter 的事件，都被标上了它真正所属的那一轮」。
///
/// # 它守的是什么
///
/// `Emitter` 里 `current_turn` / `current_iter` 是两个 `AtomicUsize`，
/// 靠「`IterStart` 先到」+「`exec_tools` await 完才返回」才成立。
/// **标错了不会报错**，只会让前端圆点归错轮、工具块放错层 —— 静默错误。
///
/// # 为什么不用「范围断言」
///
/// ```text
/// | 断言写法                        | iter=1（对） | 1 标成 2 | 2 标成 1 |
/// |---------------------------------|-------------|----------|----------|
/// | `1 <= iter <= len`              | ✅          | ✅ 漏     | ✅ 漏     |
/// | 绑到「之前最后一个 IterStart」   | ✅          | ❌ 红     | ❌ 红     |
/// ```
///
/// ⚠️ 而且这个写法**在任意 iter 数量下都成立**，不依赖 `iters.len()`。
///
/// # ⚠️ 它**不**断言「有几个 iter」
///
/// 那是**模型的行为**，不是代码的正确性：模型爱调几次工具是它的自由。
/// 把「模型这次没调工具」写成判据，就是在测随机性（#289 的根因）。
///
/// 需要数量判断的调用方自己加，且只写**有语义依据**的（如「调了工具就该 ≥2 个」）。
pub fn assert_iter_labels_are_consistent(events: &[AgentEvent]) {
    use AgentEvent as E;

    // ── ① iter 序列本身：从 1 开始、连续递增 ──
    let iters: Vec<usize> = events
        .iter()
        .filter_map(|e| match e {
            E::IterStart { iter, .. } => Some(*iter),
            _ => None,
        })
        .collect();

    assert!(
        !iters.is_empty(),
        "应当至少有一个 IterStart（iter 层没转发？），实际事件: {events:?}"
    );
    assert_eq!(
        iters[0], 1,
        "iter 编号应当从 1 开始（1-based），实际 {iters:?}"
    );
    assert!(
        iters.windows(2).all(|w| w[1] == w[0] + 1),
        "iter 编号必须连续递增（中间漏了说明 IterStart 丢事件），实际 {iters:?}"
    );

    // ── ② 每个带 iter 的事件，都必须绑到它之前最后一个 IterStart ──
    //
    // ⚠️ 上游按序发：`IterStart(i)` → 该轮的 delta / 工具 → `IterDone(i)`
    //    所以「最后一个见过的 IterStart」就是「当前轮」。
    let mut current_iter = 0usize;
    for e in events {
        match e {
            E::IterStart { iter, .. } => current_iter = *iter,

            E::ToolCall { iter, name, .. } | E::ToolResult { iter, name, .. } => {
                assert_eq!(
                    *iter, current_iter,
                    "⚠️ 工具 `{name}` 的 iter={iter}，但它所在那一轮是 IterStart={current_iter}\n\
                     —— 打标错了。后果不是报错，是前端圆点归错轮、工具块放错层。"
                );
            }

            E::Delta { iter, text, .. } | E::ThinkingDelta { iter, text, .. } => {
                assert_eq!(
                    *iter,
                    current_iter,
                    "⚠️ 增量（{:?}）的 iter={iter}，但它所在那一轮是 IterStart={current_iter}\n\
                     —— 打标错了。`0` 说明 `current_iter` 从没被 `IterStart` 更新过。",
                    text.chars().take(20).collect::<String>()
                );
            }

            _ => {}
        }
    }
}
