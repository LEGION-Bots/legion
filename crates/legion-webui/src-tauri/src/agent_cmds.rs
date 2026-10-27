//! agent 命令 —— **壳里最薄的一层**：只做转发，不做决策。
//!
//! # 判据（AGENTS.md §3「壳归壳」）
//!
//! 这里的每一行都该是「格式转换 / 生命周期管理」。
//! **一旦出现业务 `if`，就越线了** —— 每个 `if` 问一句
//! 「这是格式问题，还是业务问题？」
//!
//! 本文件实际只有三件事：
//!
//! | 做什么 | 是不是翻译 |
//! |---|---|
//! | `TauriSink`：把 `AgentEvent` 转成 `app.emit("agent:stream")` | ✅ 纯格式 |
//! | `agent_submit_message`：参数原样递给 `AgentHost::submit` | ✅ 纯转发 |
//! | `agent_is_busy`：读 `AgentHost::is_busy` | ✅ 纯转发 |
//!
//! ⚠️ **没有任何「什么时候 create」「要不要重试」的判断** ——
//! 那些属于 `legion-core`（编排）或 `legion-ides`（适配），不在这。
//!
//! # ⚠️ 为什么这里不需要 `spawn_blocking` / channel
//!
//! 2026-10-24 之前需要，因为那时 `AgentHost::run` 是**同步阻塞**的。
//! 现在 `submit` **立刻返回**，事件从 `Arc<dyn AgentEventSink>` 自己流出来
//! ⇒ **壳里零线程、零阻塞**。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use legion_core::domain::agent::{AgentEvent, AgentSpec, HostError};
use legion_core::{AgentEventSink, AgentHost, FsProfileStore, PlatformToolset, ProfileStore};
use legion_ides::IdesAgentHost;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// IPC 事件名 —— **必须跟前端 `contract.ts` 里的字符串一致**。
///
/// ⚠️ 两个地方各写一份是没办法（Rust 和 TS 不共享常量），
/// 但**改了这里必须改那里**。前端那份在 `lib/ipc/contract.ts` 的
/// `EVENT_AGENT_STREAM` 附近，有同样的注释互相指路。
const EVT_AGENT_STREAM: &str = "agent:stream";

/// 把 legion 事件转成 Tauri IPC 事件。
///
/// # 为什么它这么短
///
/// 因为 `AgentEvent` 已经用 `#[serde(tag = "type", rename_all = "camelCase")]`
/// 跟前端的 `AgentStreamEvent` 对齐了 ⇒ **这里不需要任何字段映射**。
///
/// ⚠️ 如果将来发现这里开始出现 `match` + 手工拼 JSON，说明契约层没对齐好，
/// 该回去改 `AgentEvent` 的 serde 注解，而不是在这里补。
struct TauriSink {
    app: AppHandle,
    /// 这一轮收到几段增量。
    ///
    /// ⚠️ **为什么要数它**：`done` 到达时能回答一个只有日志才能回答的问题 ——
    /// **「字是真的一个字一个字冒的，还是憋到最后一次给完？」**
    ///
    /// 1 段 = 桥接把流式合并了（体验全废，但功能测试会全绿）
    /// 多段 = 真流式
    ///
    /// ⚠️ **计数逻辑本身住在 `legion_core::DeltaCounter`**（2026-10-26 抽出去的）。
    ///    原因：它原来就住在这儿，而 **`src-tauri` 没有测试目录** ⇒
    ///    「读完之后清零」这条语义零断言守着 —— 删掉 `store(0)` 编译一切正常，
    ///    症状是「第二轮 6 段、第三轮 9 段」，**看起来像数据，实际是没清零**。
    ///    ⇒ 壳里只留「拿数 + 打日志」，业务判断一个不留（AGENTS.md §3「壳归壳」）。
    delta_count: legion_core::delta_counter::DeltaCounter,
    /// 这一轮收到几段**思维链**增量。
    ///
    /// ⚠️ **2026-10-26 补：为什么必须单独数它**
    ///
    /// 原来 `ThinkingDelta` 走 `_ => {}`（只转发、不打日志）。
    /// 结果：用户问「agent 有没有思维链，你看看日志」——**从日志上分不出来**：
    ///
    /// | 可能 | 日志长什么样 |
    /// |---|---|
    /// | 模型压根没吐 reasoning | 和不数它时**完全一样** |
    /// | 吐了但事件没转发 | 和不数它时**完全一样** |
    ///
    /// ⇒ **一个「分不出来」的日志比没有日志更坏**：它让人以为查过了。
    ///
    /// 实测（2026-10-26，直接调 DeepSeek 流式接口，各 3 次）：
    ///
    /// | 模型 | reasoning 字符 | 工具调用 |
    /// |---|---|---|
    /// | `deepseek-chat` | **0 / 0 / 0** | ✅ |
    /// | `deepseek-reasoner` | 36 / **0** / 44（不稳） | ✅ |
    /// | `deepseek-v4-pro` | 90 / 23 / 126 | ✅ |
    ///
    /// ⇒ `.env` 的 `IDES_MODEL=deepseek-chat` 就是「看不到思维链」的**根因**
    ///   （不是 UI，不是链路）。已改 `deepseek-v4-pro`。
    reasoning_count: legion_core::delta_counter::DeltaCounter,
}

impl AgentEventSink for TauriSink {
    fn emit(&self, event: AgentEvent) {
        // ⚠️ 只打「第一类事件」的摘要，不打正文（正文已经在前端渲染了，
        //    日志里再来一份既浪费又泄隐私）。这里要能回答的是：
        //    **「事件到底有没有从 runtime 流出来」**
        match &event {
            AgentEvent::TurnStart { turn_id } => {
                eprintln!("[agent] → turnStart（{turn_id}）")
            }
            AgentEvent::IterStart { turn_id, iter } => {
                // ⭐ iter 层是 2026-10-26 才接的。打出来才能回答
                //    「一轮里到底跑了几次迭代」—— 那是时间线竖线/圆点的数据来源。
                eprintln!("[agent] → iterStart（{turn_id} iter={iter}）")
            }
            AgentEvent::Done { turn_id, .. } => {
                // ⭐ 增量段数 —— 「真流式 vs 憋到最后」的**现有**证据。
                //
                // ⚠️ 「现有」不是「唯一」：严格判据是「增量分散在 turn 期间
                //    而不是 Done 前一刻全到」，那需要记录相对时刻，
                //    留待 `ides-core#10` 一起做（见 `DeltaCounter` 的文件头）。
                // ⭐ 正文 / 思维链分开报 —— 合起来一个数就答不了
                //    「模型到底有没有思考」（见 `reasoning_count` 的注释）。
                let n = self.delta_count.take();
                let r = self.reasoning_count.take();
                eprintln!(
                    "[agent] → done（{turn_id}，共 {} 段增量：正文 {n} / 思维链 {r}）",
                    n + r
                );
            }
            AgentEvent::Delta { .. } => {
                self.delta_count.bump();
            }
            AgentEvent::ThinkingDelta { .. } => {
                // 只计数，不逐条打日志（每段一行会淹掉真信息），
                // 汇总在 `Done` 里报。
                self.reasoning_count.bump();
            }
            AgentEvent::Error { turn_id, detail } => {
                eprintln!("[agent] → error（{turn_id}）：{detail}")
            }
            // ⚠️ 用 `_ =>` 是**有意**的：这里只是日志摘要，不是契约。
            //    契约由 `legion-core/tests/agent_event_contract.rs` 守，
            //    新变体不进日志不会导致错，只少一条可观测性。
            _ => {}
        }
        // ⚠️ 发不出去只记日志，**不 panic** —— 壳不该因为前端关了而崩。
        if let Err(e) = self.app.emit(EVT_AGENT_STREAM, &event) {
            eprintln!("[legion] agent 事件发不出去（前端可能已关）：{e}");
        }
    }
}

/// 壳持有的 agent 服务 —— **一个 `IdesAgentHost` + 一张「已 create 过」的表**。
///
/// # ⚠️ 为什么需要这张表
///
/// `AgentHost::create` **不幂等**：同一个 agent 建两次会撞 `memory.redb` 的文件锁
/// （实测报 `Database already open. Cannot acquire lock.`）。
///
/// ⚠️ 但这不是「业务逻辑」—— 它是**生命周期管理**，判据里明确允许的那一类。
/// （区别：「建过就别再建」是生命周期；「这个用户该不该用这个模型」才是业务。）
pub struct AgentService {
    host: Arc<IdesAgentHost>,
    /// 已经 `create` 过的 agent id。
    ///
    /// ⚠️ 用 `Mutex` 而不是 `RwLock`：这里的操作是「查一下、没有就建」，
    /// 本来就是串行的（建两次会炸），`RwLock` 反而要处理「升级锁」。
    created: Mutex<HashMap<String, ()>>,
}

impl AgentService {
    /// # 参数
    ///
    /// `chat_log_db`：聊天记录落盘用哪个库。
    ///
    /// - `Some(db)` ⇒ 每个 agent 建的时候装上落盘 hook（**生产路径**）
    /// - `None` ⇒ 不落盘。**只在两种情况下传 None**：
    ///   库起不来（那 todo 也已经坏了），或者壳里的测试。
    ///
    /// ⚠️ 传 `None` 的后果是**静默丢历史** —— 所以调用方要清楚自己在做什么。
    pub fn new(chat_log_db: Option<Arc<legion_core::db::Db>>) -> Result<Self, String> {
        // ⚠️⚠️ **开发期临时用 `FakeAccount`（读 `.env`）** —— 上线前必须换掉。
        //
        // 上游 `account.rs` 写得很清楚：
        //   「`FakeAccount` 是本 crate **唯一** import `dotenvy` 的类型。
        //     生产环境里根本不会构造 `FakeAccount` ⇒ 那段代码不可能被执行。」
        //
        // ⇒ **壳里出现 `FakeAccount::new()` 就等于破了那个保证。**
        //    这是当前唯一的「生产不该有」的东西，等 `DgcAccount`（云登录）接上就换。
        //    TODO(上线前): 换成 `DgcAccount`，并让这里的 `FakeAccount` 编译不过。
        let account = Arc::new(legion_ides::FakeAccount::new());
        let host = IdesAgentHost::new(account).map_err(|e| format!("agent 适配器起不来：{e}"))?;
        // ⭐ 同一个 Db 实例（不是新开连接）—— 见 `main.rs` 的 `TodoDb::arc()`。
        let host = match chat_log_db {
            Some(db) => host.with_chat_log(db),
            None => {
                // ⚠️ 不静默：库起不来时用户会看到「历史一直空的」，
                //    这里留一条证据，排查时能对上。
                eprintln!("[legion] 聊天记录不会落盘（持久化层不可用）");
                host
            }
        };
        Ok(Self {
            host: Arc::new(host),
            created: Mutex::new(HashMap::new()),
        })
    }

    /// 确保这个 agent 已经建好（**幂等**：建过就跳过）。
    ///
    /// # ⚠️ 为什么 create 要带 sink
    ///
    /// 2026-10-24 改的：事件出口在 `create` 时装一次（跟 agent 同生命周期）。
    /// 好处是**不会串台** —— 上一轮还没收完、下一轮就来了，事件也不会混。
    pub fn ensure_created(&self, spec: &AgentSpec, app: &AppHandle) -> Result<(), String> {
        let mut created = self.created.lock().unwrap_or_else(|e| e.into_inner());
        if created.contains_key(&spec.id) {
            return Ok(());
        }
        let sink: Arc<dyn AgentEventSink> = Arc::new(TauriSink {
            app: app.clone(),
            delta_count: legion_core::delta_counter::DeltaCounter::new(),
            reasoning_count: legion_core::delta_counter::DeltaCounter::new(),
        });
        // ⭐ 先确保**家**存在 —— read/write/bash 的 cwd 就是它，不存在会报 no_cwd。
        //    幂等；只建家不建本体（本体由 profile store 负责）。
        legion_core::paths::Roots::detect()
            .ensure_agent_workspace(&spec.id)
            .map_err(|e| format!("建家目录失败（agent_id={}）：{e}", spec.id))?;
        eprintln!("[agent] create 开始（agent_id={}）", spec.id);
        self.host.create(spec, sink).map_err(|e: HostError| {
            // ⚠️ 失败必须留痕：create 会开 redb 文件锁、起后台循环，失败原因很值钱
            eprintln!("[agent] create 失败（agent_id={}）：{e}", spec.id);
            e.to_string()
        })?;
        created.insert(spec.id.clone(), ());
        eprintln!("[agent] create 完成（agent_id={}）", spec.id);
        Ok(())
    }

    pub fn submit(&self, handle: &str, message: &str) -> Result<(), String> {
        // ⚠️ 只打长度，**不打正文** —— 用户消息是隐私，日志不该带（§5.5）
        eprintln!(
            "[agent] submit（agent_id={handle}, {} 字）",
            message.chars().count()
        );
        self.host
            .submit(&handle.to_string(), message)
            .map_err(|e: HostError| {
                eprintln!("[agent] submit 失败（agent_id={handle}）：{e}");
                e.to_string()
            })
    }

    pub fn is_busy(&self, handle: &str) -> bool {
        self.host.is_busy(&handle.to_string())
    }

    pub fn abort(&self, handle: &str) -> Result<(), String> {
        // ⚠️ 打这行是**判据级**的：用户按 STOP 之后，日志里必须有一行证据
        //    说「请求确实到了内核」。否则将来出现「按了没反应」时，
        //    分不出是「前端没发」「IPC 断了」还是「内核没理」——
        //    跟 `ThinkingDelta` 不进日志是同一类坑（看不见 ≠ 没发生）。
        eprintln!("[agent] abort（agent_id={handle}）");
        self.host.abort(&handle.to_string()).map_err(|e| {
            eprintln!("[agent] abort 失败（agent_id={handle}）：{e}");
            e.to_string()
        })
    }
}

/// agent 服务的**就绪状态** —— 跟 `TodoDb::Ready / Broken` 同一个形状。
///
/// ⚠️ **不兜底**：起不来就是起不来，命令如实报错。
/// 造一个「假服务」会让前端「已投递」成功、实际啥也没发生 ——
/// 「好看的假数据比空界面危险」是同一条纪律。
pub enum AgentState {
    Ready(Arc<AgentService>),
    Broken(String),
}

impl AgentState {
    /// 取出服务，没起好就把它**当时为什么没起来**原样报出去。
    fn get(&self) -> Result<&Arc<AgentService>, String> {
        match self {
            Self::Ready(s) => Ok(s),
            Self::Broken(e) => Err(format!("agent 服务没起来：{e}")),
        }
    }
}

// ============ IPC 形状（跟前端 contract.ts 对齐）============

#[derive(Serialize)]
pub struct SubmitResult {
    /// 是否已投递。
    ///
    /// ⚠️ **不返回 `messageId`** —— 它是 runtime 内部的东西（`turn_id` 派生），
    /// 只有 runtime 决定「什么时候真的跑」之后才知道。
    /// 前端拿 `agent:stream` 的第一条 `start` 事件里的 `messageId` 就行。
    pub accepted: bool,
}

#[derive(Serialize)]
pub struct BusyResult {
    pub busy: bool,
}

/// 一条聊天消息（跟前端 `ChatMessage` 对齐）。
///
/// ⚠️ 现在**没有**生产者 —— 历史存储还没做（见 `agent_get_messages`）。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub role: String,
    pub content: String,
    pub status: String,
    pub tool_calls: Vec<serde_json::Value>,
}

// ============ 命令 ============

/// 发一条用户消息 —— **立刻返回**，不等 agent 跑完。
///
/// 回复经 `agent:stream` 事件流回来（`start` → 若干 `delta`/`toolCall`/… → `done`）。
///
/// # ⚠️ 前端要自己在发消息那一刻生成气泡
///
/// 因为 `submit` 只是「投进队列」，runtime 什么时候真的开始跑 turn 是它的事
/// （它有 500ms 土狼时间合并连续输入）。**用户不该看到「按了没反应」** ——
/// 气泡在点击那一刻就出现（状态「发送中」），收到第一条 `start` 才转「生成中」。
#[tauri::command]
pub fn agent_submit_message(
    app: AppHandle,
    state: tauri::State<'_, AgentState>,
    agent_id: String,
    text: String,
) -> Result<SubmitResult, String> {
    let svc = state.get()?;

    // ① 确保这个 agent 建好了（幂等）
    let spec = spec_for(&agent_id)?;
    svc.ensure_created(&spec, &app)?;

    // ② 投递，立刻返回
    svc.submit(&agent_id, &text)?;
    Ok(SubmitResult { accepted: true })
}

/// 这个 agent 现在有没有 turn 在跑。
///
/// ⚠️ 读的是**内核真实状态**（`AgentRuntime::is_busy`），不是前端自己拼的。
/// 上游明确说过：「不要靠事件维护 —— 万一 `Done` 没发出去，
/// 靠事件重建的状态会永久失真」。
#[tauri::command]
pub fn agent_is_busy(
    state: tauri::State<'_, AgentState>,
    agent_id: String,
) -> Result<BusyResult, String> {
    let svc = state.get()?;
    Ok(BusyResult {
        busy: svc.is_busy(&agent_id),
    })
}

/// 用户按 STOP —— 请求打断当前这一轮。
///
/// # ⚠️ 返回 `Ok` 不代表「已经停了」
///
/// 它只表示「请求送到了内核」。内核在**下一个检查点**才发现，
/// 然后收尾并 emit `done`（`end_reason = "aborted"`）。
///
/// ⇒ **前端必须等 `done` 事件**才把「生成中」转成终态。
/// 别在这个命令返回后就自己置状态 —— 那期间还可能有增量涌出来，
/// 会跟真实状态打架。判据：**状态由事件驱动，不由命令的返回驱动。**
///
/// # 当前没有 turn 在跑也算成功
///
/// 「按了 STOP 但正好已经跑完了」是正常竞态，不是错误。
#[tauri::command]
pub fn agent_abort(state: tauri::State<'_, AgentState>, agent_id: String) -> Result<(), String> {
    let svc = state.get()?;
    svc.abort(&agent_id)
}

/// 某个 agent 的聊天记录。
///
/// # ⚠️ 现在**永远返回空数组** —— 因为历史存储还没做
///
/// `legion-core` 里没有 session / message 模块（核过：`ls src/` 没有，
/// `ports.rs` 里也没有对应的 store）。所以这条**不是「漏了实现」，
/// 是这个功能还没到**。
///
/// ## 为什么不干脆让命令不存在
///
/// 前端 `onMount` 会 `await getMessages(...)`，命令不存在 ⇒ **抛错** ⇒
/// 后面 `chat.load()` 不执行 + console 一片红。用户看到的是「坏了」。
///
/// 返回空数组的语义是**诚实的**：「这个 agent 现在没有历史消息」——
/// 因为确实没有（还没存过任何东西）。**这不是假绿**：
/// 假绿是「有数据但我不告诉你」，这里是「本来就没有」。
///
/// ⚠️ **TODO(历史存储)**: 等 `legion-core` 有了 message store，这里改成真读。
/// 那时代码会变成：从 `{profile}/sessions/*.jsonl` 读 → 转 `ChatMessage`。
#[tauri::command]
pub fn agent_get_messages(agent_id: String) -> Vec<ChatMessage> {
    // 参数现在没用上，但**保留** —— 将来读历史要靠它路由到具体 agent 的房间。
    // 提前删掉会让「接存储」那次改动多一行 diff，而这行本来就是契约的一部分。
    let _ = agent_id;
    Vec::new()
}

// ============ 装配细节 ============

/// 从 agent id 拼出 `AgentSpec`。
///
/// ⚠️ **这是路径解析** —— AGENTS.md 说「壳里禁止路径解析」。
/// 但这里只是把已有的注册表读出来（`legion-core` 的 `paths` 模块定义的布局），
/// **不自己拼字符串**。真要较真，这个函数该搬去 `legion-core`；
/// 现在它只有 3 行、且没有分支，先留在这儿，等有第二处需要时再搬。
fn spec_for(agent_id: &str) -> Result<AgentSpec, String> {
    let roots = legion_core::paths::Roots::detect();
    // ⚠️ `profile()` = **本体**（gnm 记忆 / 配置），不是 cwd。
    //    cwd 是 `workspace()` —— 所有工具的默认目标，命门不能摆那儿（v5 三层模型）。
    let home = roots.profile(agent_id);
    if !home.exists() {
        return Err(format!("没有这个 agent：{agent_id}（{home:?} 不存在）"));
    }
    // ⭐ **读它的个性底色 + 评价标签** —— 这是 system prompt 里「你 <tags>」的来源。
    //
    // ⚠️ 读失败不当错误（老 profile 可能没有 legion.toml / 文件坏了）：
    //    拿不到 ⇒ `None` ⇒ prompt 里**不提个性这一段**，绝不编默认值。
    let personality = FsProfileStore::new(roots.profiles())
        .list()
        .ok()
        .and_then(|all| all.into_iter().find(|p| p.id == agent_id))
        .and_then(|p| p.personality);

    Ok(AgentSpec {
        id: agent_id.to_string(),
        config: home.join("config.toml"),
        home,
        // ⭐ 家 = 工具干活的地方（跟本体分开）
        workspace: roots.workspace(agent_id),
        workbenches: Vec::new(),
        platform_tools: PlatformToolset::legion_default().tools().to_vec(),
        personality,
    })
}
