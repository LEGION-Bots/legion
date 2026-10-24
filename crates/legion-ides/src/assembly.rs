//! 装配层：把 ides-core 的三个部件拼成一个能跑的 agent。
//!
//! # 这里放什么、不放什么
//!
//! **放**：装配顺序、类型转换、路径落到 `Store` 上。
//! **不放**：任何业务判断（该不该提炼、记忆保留多久、什么算重要）——
//! 那些都在 `GnmMemory` 里，legion 不碰。
//!
//! # 为什么 legion 不用自己实现 `Memory`
//!
//! `GnmMemory` 已经是 ides-core 的标配记忆（rem/raw/self 提炼、canon 图谱、热力统计）。
//! 重写一遍等于把 gnm 整个复刻 —— 没有任何理由。
//!
//! ⭐ **唯一的空间变量是「库放哪儿」**：`GnmMemory` 里一行路径都没有（纯依赖注入），
//! 它要的是 `Arc<dyn Store>`，而 `RedbStore::open(path)` 才吃路径。
//! ⇒ legion 的全部工作就是**挑一条路径**，然后把链子接上。

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use ides_core::gnm::RedbStore;
use ides_core::{Agent, AgentRuntime, GnmMemory, LlmClient};

use crate::chat_adapter::ChatAdapter;

/// 记忆库文件名 —— 一个 profile 一个库。
///
/// ⚠️ **一个 profile 一个库不是惯例，是硬约束**：redb 自己有文件锁，
/// 同一路径开两次会 `Database already open`。legion 一个 agent 一个 profile，
/// 天然对得上，所以这条既是约束也是加分项。
pub const MEMORY_DB_FILE: &str = "memory.redb";

/// 算某个 agent 的记忆库路径（纯函数，不碰磁盘）。
///
/// 约定：`<profile_dir>/memory.redb`，
/// 而 `profile_dir` 应当来自 `legion_core::paths::Roots::profile(agent)`
/// （= `~/.legion/profiles/<agent>`）。
///
/// ⚠️ 这里刻意只接 `profile_dir` 而不依赖 `legion_core::Roots` ——
/// 让本函数可测、也让 legion-ides 不必为了算个路径去依赖整个 core。
pub fn memory_db_path(profile_dir: impl AsRef<Path>) -> std::path::PathBuf {
    profile_dir.as_ref().join(MEMORY_DB_FILE)
}

/// 装配出来的三件套。
///
/// ⚠️ `memory` 必须同时给 `agent` 和 `runtime` —— 三处引用**同一份**记忆。
pub struct Assembled {
    /// 已装好记忆 hook 的 agent
    pub agent: Arc<Agent>,
    /// 记忆本体（`AgentRuntime` 要它做后台维护）
    pub memory: Arc<GnmMemory>,
}

/// 打开（或新建）一个 agent 的记忆库。
///
/// 做三件事，**顺序不能换**：
/// 1. 确保父目录存在（redb 不会替你建目录）
/// 2. `RedbStore::open` —— 真正的磁盘句柄
/// 3. `GnmMemory::with_entity_personas` —— 装上 `GraphCanon`（人物关系投影）
pub fn open_memory(db_path: impl AsRef<Path>, llm: Arc<dyn LlmClient>) -> Result<Arc<GnmMemory>> {
    let db_path = db_path.as_ref();

    // ① 父目录 —— redb 只建文件不建目录
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("建记忆库目录失败: {}", parent.display()))?;
    }

    // ② 真存储
    let store = RedbStore::open(db_path)
        .with_context(|| format!("打开记忆库失败: {}", db_path.display()))?;

    // ③ 记忆本体（store 与 chat 都是注入，GnmMemory 不认识路径也不认识具体 LLM）
    let memory = GnmMemory::with_entity_personas(
        Arc::new(store) as Arc<dyn ides_core::gnm::Store>,
        Arc::new(ChatAdapter(llm)),
    );

    Ok(Arc::new(memory))
}

/// 同上，但用**内存存储**（不落盘）。
///
/// # 什么时候用它
///
/// **验装配链 ≠ 验落盘**，是两件事：
///
/// | 你要验的 | 用哪个 |
/// |---|---|
/// | 类型接得上、hook 装得进、召回语义对不对 | ⭐ 这个（快、无磁盘残留、无需清理） |
/// | 重启后记忆还在不在 | [`open_memory`]（必须真 redb） |
///
/// ⚠️ 别用它去验「落盘」—— 内存存储**永远不会写文件**，
/// 那种测试会假装通过，而实际什么都没落。
/// （这就是「测量工具不对」的典型：用错了尺子，量出来还是个数。）
pub fn open_memory_in_ram(llm: Arc<dyn LlmClient>) -> Arc<GnmMemory> {
    let store = ides_core::gnm::InMemoryStore::new();
    let memory = GnmMemory::with_entity_personas(
        Arc::new(store) as Arc<dyn ides_core::gnm::Store>,
        Arc::new(ChatAdapter(llm)),
    );
    Arc::new(memory)
}

/// 组装一个带记忆、**带流式**的 agent。
///
/// # 跟 [`assemble_agent`] 的区别
///
/// | | `assemble_agent` | 这个 |
/// |---|---|---|
/// | 记忆 | ✅ | ✅ |
/// | 逐字增量（`DeltaSink`） | ❌ | ✅ |
/// | 工具事件（`EventSink`） | ❌ | ✅ |
/// | 用在哪 | 测试 / 不需要流式的场景 | **真 host**（UI 要看着字往外冒） |
///
/// ## ⚠️ 为什么 sink 在这里装，而不是 host 里自己 `Agent::new`
///
/// 因为「一个 agent 由哪几件东西组成」是**装配层的事**，不是适配层的事。
/// 让 host 自己拼，等于同一条装配链有两份写法，迟早漂移。
///
/// ⚠️ **`llm` 必须和 `open_memory` 拿到的是同一个 Arc** ——
/// 建两个 client 会变成两条独立连接池，将来记账会发现「有两个地方在花钱」。
pub fn assemble_streaming(
    llm: Arc<dyn LlmClient>,
    system_prompt: impl Into<String>,
    memory: Arc<GnmMemory>,
    delta: Arc<dyn ides_core::DeltaSink>,
    events: Arc<dyn ides_core::event::EventSink>,
) -> Assembled {
    let agent = Agent::new(llm, system_prompt)
        .with_memory(memory.clone())
        .with_delta_sink(delta)
        .with_event_sink(events);
    Assembled {
        agent: Arc::new(agent),
        memory,
    }
}

/// 组装一个带记忆的 agent。
///
/// # ⚠️ 这里有个容易漏的点
///
/// `Agent::new` 要 `Arc<dyn LlmClient>`，`ChatAdapter` 也要 ——
/// **必须是同一个 Arc**。如果建两个 client，记忆提炼和对话会走两条独立的连接池，
/// 而且将来要换模型/记账时会发现「有两个地方在花我的钱」。
pub fn assemble_agent(
    llm: Arc<dyn LlmClient>,
    system_prompt: impl Into<String>,
    memory: Arc<GnmMemory>,
) -> Assembled {
    let agent = Agent::new(llm, system_prompt).with_memory(memory.clone());
    Assembled {
        agent: Arc::new(agent),
        memory,
    }
}

/// 启动 runtime（带后台维护）。
///
/// ⭐ **别自己在主循环里 `memory.tick()`** —— 实测一次 tick = 两次真 LLM 请求，
/// 最长 8.4 秒。这几秒里用户发消息没人接。
/// `spawn_with_maintenance` 会在内部起两条平行循环：
/// `consume_loop`（等输入 → 跑 turn）+ `maintain_loop`（定时推进一步 → 没事就睡）。
///
/// ⚠️ `shutdown()` 会**等维护循环收尾** —— 跑到一半被杀 = 数据半截。
pub fn spawn_runtime(assembled: &Assembled) -> AgentRuntime {
    AgentRuntime::spawn_with_maintenance(assembled.agent.clone(), assembled.memory.clone())
}
