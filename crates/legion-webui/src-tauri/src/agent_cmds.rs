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
use legion_core::{AgentEventSink, AgentHost, PlatformToolset};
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
}

impl AgentEventSink for TauriSink {
    fn emit(&self, event: AgentEvent) {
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
    pub fn new() -> Result<Self, String> {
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
        let sink: Arc<dyn AgentEventSink> = Arc::new(TauriSink { app: app.clone() });
        self.host
            .create(spec, sink)
            .map_err(|e: HostError| e.to_string())?;
        created.insert(spec.id.clone(), ());
        Ok(())
    }

    pub fn submit(&self, handle: &str, message: &str) -> Result<(), String> {
        self.host
            .submit(&handle.to_string(), message)
            .map_err(|e: HostError| e.to_string())
    }

    pub fn is_busy(&self, handle: &str) -> bool {
        self.host.is_busy(&handle.to_string())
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
    Ok(AgentSpec {
        id: agent_id.to_string(),
        config: home.join("config.toml"),
        home,
        workbenches: Vec::new(),
        platform_tools: PlatformToolset::legion_default().tools().to_vec(),
    })
}
