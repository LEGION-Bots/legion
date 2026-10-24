//! `impl AgentHost` —— legion 契约 ← → ides-core 的**唯一**接触点。
//!
//! # 这个文件在干什么（一句话）
//!
//! 把 ides-core 的「**异步 + `&self` sink + 流式**」翻译成 legion 契约的
//! 「**同步阻塞 + `&mut` sink + 返回终态**」。
//!
//! # 三处形状冲突，各自的解法
//!
//! | | legion 契约 | ides-core | 怎么接 |
//! |---|---|---|---|
//! | 同步性 | `run()` **同步阻塞** | `Agent::run()` 是 `async` | 自有 tokio runtime 做桥 |
//! | sink 可变性 | `&mut dyn` | `&self`（要 `Send + Sync`） | 事件走 channel，回到调用线程再 `emit` |
//! | 终态 | 返回值 | `TurnOutcome` | 翻译成 `Reply` |
//!
//! ## ⚠️ 为什么不把 sink 直接塞给 ides-core
//!
//! 因为两侧对它**可变性的要求是相反的**：
//!
//! - legion：`emit(&mut self, …)` —— 单线程顺序调用，`&mut` 够用且最省
//! - ides：`emit(&self, …)` + `Send + Sync` —— 因为工具可能并发执行，
//!   回调会在多个线程上同时发生
//!
//! `&mut dyn AgentEventSink` **不是 `Send`** ⇒ 它**物理上**进不了 ides 的 sink。
//! 所以只能「ides 侧往 channel 里扔，legion 侧在调用线程收回来再 emit」。
//!
//! ⚠️ 这不是绕路，这是**两侧并发模型不同的必然结果**。
//! 硬要把 legion 的 sink 改成 `&self + Send + Sync`，等于让契约去迁就实现 —— 方向反了。
//!
//! ## ⚠️ 一个必须知道的代价：流式是「跨线程转手」的
//!
//! 增量从 runtime 线程发出 → channel → 调用线程 emit。
//! 每条增量多一次线程间传递。**不用锁、不阻塞生产者**（无界 channel），
//! 但**消费者（调用线程）如果慢，事件会堆在内存里** —— 这是有意的取舍：
//! 宁可堆着，也不要让 LLM 的输出被 UI 拖慢。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ides_core::Agent;
use legion_core::domain::agent::{AgentEvent as LegionEvent, AgentSpec, HostError, Reply};
use legion_core::{AgentEventSink, AgentHost};

use crate::assembly::{assemble_streaming, memory_db_path, open_memory, LlmRole};

/// 从 ides 侧冒出来、要转给 legion 的东西。
///
/// ⚠️ `Done` **也走 channel** —— 这是刻意的：
/// 如果终态走另一条路（比如 oneshot），调用线程就得同时等两个通道，
/// 一旦其中一条永远不来，就会**卡死**。让终态走同一条流，
/// 「收到 Done 就结束」是个**单调**的判据，不会歧义。
enum Bridged {
    Delta(String),
    ToolCall { name: String, args: String },
    ToolResult { name: String, result: String },
    Done(Result<ides_core::TurnOutcome, String>),
}

/// 挂到 ides agent 上的**固定** sink —— 它活得比一次 `run` 长。
///
/// ## ⚠️ 为什么需要「可替换的投递口」
///
/// ides 用 builder 模式装 sink（`with_delta_sink(self) -> Self`），
/// **只能在 `create` 时装一次**；而 legion 的 `sink` 是**每次 `run` 传进来的**。
///
/// ⇒ 这里做一个长期存在的壳，里面那个 `Sender` 每次 `run` 时换掉。
///
/// （很像电话总机：线路是固定的，每次接哪个分机可以换。）
struct Emitter {
    tx: Mutex<Option<std::sync::mpsc::Sender<Bridged>>>,
}

impl Emitter {
    fn new() -> Self {
        Self {
            tx: Mutex::new(None),
        }
    }

    /// 设上本次 `run` 的投递口；`None` = 收工（之后的增量直接丢）。
    fn set(&self, tx: Option<std::sync::mpsc::Sender<Bridged>>) {
        *self.tx.lock().unwrap_or_else(|e| e.into_inner()) = tx;
    }

    fn send(&self, item: Bridged) {
        let guard = self.tx.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = guard.as_ref() {
            // 发送失败 = 调用方已经不听了（比如 panic）⇒ 丢掉，不报错。
            let _ = tx.send(item);
        }
    }
}

impl ides_core::DeltaSink for Emitter {
    fn on_content(&self, text: &str) {
        self.send(Bridged::Delta(text.to_string()));
    }
    // on_reasoning 用默认空实现：legion 的 AgentEvent 里没有「思维链」这一档。
    // ⚠️ 将来要显示 thinking，是**给 legion 契约加变体**，不是在这里偷偷塞。
}

impl ides_core::event::EventSink for Emitter {
    fn emit(&self, event: ides_core::event::AgentEvent) {
        use ides_core::event::AgentEvent as E;
        match event {
            E::ToolStart { name, args, .. } => {
                self.send(Bridged::ToolCall { name, args });
            }
            E::ToolComplete { name, result, .. } => {
                self.send(Bridged::ToolResult { name, result });
            }
            // ⚠️ 以下都是**有意丢弃**的，因为 legion 契约里没有对应变体：
            //    TurnStart / Done / Error  → 终态走 `run` 的返回值
            //    IterStart                 → legion 不区分 iter 层
            //    其余                        → 同上
            // 这不是「漏了」，是**契约只认三样**。要加就改契约，别在这里塞。
            _ => {}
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
    agent: Arc<Agent>,
    emitter: Arc<Emitter>,
    /// 后台维护循环（记忆提炼）。
    ///
    /// ⚠️ **不能省**：`GnmMemory` 的提炼（raw → REM）靠它推进。
    /// 但对话**不走它的 `submit`** —— 我们直接调 `Agent::run()` 拿返回值
    /// （runtime 的 consume_loop 只负责后台那套，两边不抢：
    ///  不 submit 它就一直空等，这是它的正常待机态）。
    _maintenance: ides_core::AgentRuntime,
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
pub struct IdesAgentHost {
    rt: tokio::runtime::Runtime,
    agents: Mutex<HashMap<String, Entry>>,
    /// 造 LLM client 的工厂。
    ///
    /// ⚠️ 凭据来源**不单独存字段**，它被这个工厂闭包捕获了 ——
    /// 因为凭据的唯一用途就是「造 client」，没有别的地方要用它。
    /// 多存一份字段只会变成「两个地方都持有凭据」。
    llm_factory: Box<LlmFactory>,
}

impl IdesAgentHost {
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
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| HostError::Kernel(format!("建 tokio runtime 失败: {e}")))?;
        // 工厂需要读凭据，但 `Arc` 又要留在结构体里 —— 各留一份 clone。
        let creds_for_factory = credentials.clone();
        Ok(Self {
            rt,
            agents: Mutex::new(HashMap::new()),
            llm_factory: Box::new(move |spec, role| factory(&*creds_for_factory, spec, role)),
        })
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
            .find(|(id, e)| id.as_str() != spec.id && e.home == spec.home)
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

    fn create(&self, spec: &AgentSpec) -> Result<Self::Handle, HostError> {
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
                spec.id,
                dup,
                spec.home.display()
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
        let db = memory_db_path(&spec.home);
        let memory = open_memory(&db, refine_llm)
            .map_err(|e| HostError::Kernel(format!("开记忆库失败: {e}")))?;

        // ── ③ 装 sink 壳（长期存在，每次 run 换投递口）──
        //
        // ⚠️ 必须在装 agent **之前**建好 —— builder 是消费 `self` 的，
        //    一旦 `Arc::new(agent)` 之后就再也装不上了。
        let emitter = Arc::new(Emitter::new());

        // ── ④ 组装（含流式）──
        //
        // ⚠️ 这里传的是 **chat_llm**（对话专用）。
        //    agent 对话走它 → `complete_stream()`；gnm 提炼走 memory 里那个 refine client。
        //    两套连接池分开，互不排队。
        let assembled = assemble_streaming(
            chat_llm,
            system_prompt_for(spec),
            memory,
            emitter.clone(),
            emitter.clone(),
        );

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
            spec.id.clone(),
            Entry {
                home: spec.home.clone(),
                agent: assembled.agent,
                emitter,
                _maintenance: maintenance,
            },
        );

        Ok(spec.id.clone())
    }

    fn run(
        &self,
        handle: &Self::Handle,
        message: &str,
        sink: &mut dyn AgentEventSink,
    ) -> Result<Reply, HostError> {
        // ── ① 取运行态 ──
        let (agent, emitter) = {
            let guard = self.lock();
            let entry = guard
                .get(handle)
                .ok_or_else(|| HostError::NoSuchAgent(handle.clone()))?;
            (entry.agent.clone(), entry.emitter.clone())
        };

        // ── ② 开一条本次 run 专用的管道 ──
        let (tx, rx) = std::sync::mpsc::channel::<Bridged>();
        emitter.set(Some(tx));

        // ── ③ 把这一轮丢到 runtime 上跑（**不阻塞调用线程**）──
        let msg = message.to_string();
        let em = emitter.clone();
        self.rt.spawn(async move {
            let out = agent.run(msg).await;
            em.send(Bridged::Done(out.map_err(|e| e.to_string())));
        });

        // ── ④ 阻塞收，逐条翻译成 legion 事件 ──
        //
        // ⚠️ 这里的 `sink` 活在**调用线程**，从头到尾没跨线程 ——
        //    这正是「`&mut` 不能 Send」的绕法（不是妥协，是唯一正确形状）。
        let outcome = loop {
            match rx.recv() {
                Ok(Bridged::Delta(text)) => sink.emit(LegionEvent::Delta { text }),
                Ok(Bridged::ToolCall { name, args }) => {
                    sink.emit(LegionEvent::ToolCall { name, args })
                }
                Ok(Bridged::ToolResult { name, result }) => {
                    sink.emit(LegionEvent::ToolResult { name, result })
                }
                Ok(Bridged::Done(out)) => break out,
                // 所有发送端都没了却还没收到 Done ⇒ 任务被意外终止（panic 等）
                Err(_) => {
                    emitter.set(None);
                    return Err(HostError::Kernel(
                        "agent 跑完但没给终态（内部任务可能 panic 了）".into(),
                    ));
                }
            }
        };

        // ── ⑤ 收工：摘掉投递口，免得下一轮的增量串到这里 ──
        emitter.set(None);

        // ── ⑥ 翻译终态 ──
        let outcome = outcome.map_err(HostError::Kernel)?;
        Ok(Reply {
            // ⚠️ message_id 用 `turn_id` 而不是 uuid：**它就是同一件事**（一轮 = 一条回复），
            //    再造一个 id 只会让「哪个 turn 对应哪条回复」多一层要维护的映射。
            message_id: format!("{}-{}", handle, outcome.turn_id),
            text: outcome.text,
        })
    }
}

// ============ 组装细节 ============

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
    let (key, base) = (creds.api_key, creds.base_url);

    // ⚠️ 模型是 **agent 级**选择，不是凭据（生命周期和归属都不同）。
    //    现在还没有 profile 承载它，先用平台默认（env）。
    //    TODO: 等 `AgentSpec` 有 model 字段，改成 `spec.model.unwrap_or(默认)`。
    let model = std::env::var("IDES_MODEL").unwrap_or_else(|_| "deepseek-chat".into());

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

    let client = ides_llm_chat::ChatClient::with_endpoint(key, base, cfg)
        .map_err(|e| HostError::Kernel(format!("建 LLM client 失败: {e}")))?;

    let _ = spec; // TODO: 模型名将来从 profile 来（现在全用平台 env）
    Ok(Arc::new(client))
}

/// system prompt。
///
/// ⚠️ 现在是**占位**：真东西应该来自 profile 配置（`spec.config`）。
///    但 ides-core 还没有「读 config」这层（见 `build_llm` 的说明）。
fn system_prompt_for(spec: &AgentSpec) -> String {
    format!(
        "你是 legion 里的一个 agent（id={}）。回答简洁、准确。",
        spec.id
    )
}
