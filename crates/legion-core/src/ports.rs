//! **端口**（port）—— 领域需要的能力，**用 trait 表达，不碰具体实现**。
//!
//! 这是 legion 已经用了三次的**同一手法**（AGENTS.md §2）：
//!
//! | 层 | 接口 | 真实现 | 假实现 |
//! |---|---|---|---|
//! | 前端 IPC | `IpcAdapter` | `tauri-adapter` | `mock-adapter` |
//! | 平台内核 | `ProfileStore` | `FsProfileStore`（扫磁盘） | 测试里的内存假实现 |
//!
//! **好处**：core 不认识文件系统/Tauri；将来换实现（远程 profile / 加密存储）**不动领域**。

use crate::domain::agent::{AgentEvent, AgentSpec, HostError, Reply};
use crate::domain::{AgentProfile, ProfileError};

/// 读 agent profile 的地方。
///
/// ⚠️ **只有"读"**（骨架期）。"写"（创建 / 删改）属**分配档** ——
/// 按 D8「管理拆两半」那是**人类**的事，等真做管理功能时再开。
pub trait ProfileStore {
    /// 列出全部 agent。
    ///
    /// 语义：**扫出来的** —— 根目录下每个子目录 = 一个 agent。
    /// 根目录不存在时返回**空列表**（不是错误）—— 第一次跑还没有 profiles 是正常状态。
    fn list(&self) -> Result<Vec<AgentProfile>, ProfileError>;

    /// 取某一个（`None` = 没有这个人）。
    ///
    /// 默认实现走 `list()` —— 骨架期数据量小，够用；
    /// 将来 profile 多了可以覆写成直接查目录。
    fn get(&self, id: &str) -> Result<Option<AgentProfile>, ProfileError> {
        Ok(self.list()?.into_iter().find(|p| p.id == id))
    }
}

// ============ agent 运行时（D10 说的那个「门」）============

/// 事件的去处 —— **谁调 `run`，谁提供**（一般就是壳，它转成 IPC 事件）。
///
/// 用 trait 而不是闭包：实现方能决定"怎么接"（攒起来 / 直接转发 IPC / 记日志）。
pub trait AgentEventSink {
    fn emit(&mut self, event: AgentEvent);
}

/// ⭐ **agent 运行时** —— 跟 agent 之间的**全部约定**（进出口只有两个）。
///
/// ## 它现在为什么能设计（虽然还没有 `ides-core`）
///
/// 因为**定的是"约定"，不是"实现"** —— 这正是 legion 一直在用的手法：
///
/// | 层 | 接口 | 真实现 | 假实现 |
/// |---|---|---|---|
/// | 前端 IPC | `IpcAdapter` | `tauri-adapter` | `mock-adapter` |
/// | 住户 | `ProfileStore` | `FsProfileStore` | 测试里的临时目录 |
/// | **agent** | **`AgentHost`** | ⬜ 将来 = `ides-core` | **桩**（`tests/agent_host.rs`） |
///
/// ⇒ **没有 `ides-core` 也能定形状、能验语义**；等它来了**换实现，不动契约**。
///
/// ## ⚠️ 语义是**阻塞**的（有意）
///
/// `run` 调用者视角是"给消息 → 等回复"（煊原话：「run 然后拿到返回值，完事」）。
/// **内部怎么不阻塞是实现的事**（可以起线程 / 用 channel）。
/// **trait 不预设并发模型** —— 这样进程内多实例（D10）怎么调度都行。
///
/// ## ⚠️ 现在**没有** `stop` / `destroy`（有意）
///
/// 「进出口没那么多」—— 没有"要停一个 agent"的需求时，加了就是猜。
/// 将来真需要（比如卸载工作台、关窗口）再加 —— 那时是**加一个方法**，不是重构。
pub trait AgentHost {
    /// 一次实例化产出的把手（实现自己决定是什么：id / `Arc<Agent>` / …）
    type Handle;

    /// ① **实例化** —— 组装并起一个 agent（[`AgentSpec`] 见下）。
    fn create(&self, spec: &AgentSpec) -> Result<Self::Handle, HostError>;

    /// ② **进出** —— 给一条消息，等它的回复。
    ///
    /// 过程（逐字 / 工具调用）经 `sink` 冒出来；**终态**走返回值。
    /// agent loop 怎么跑、怎么调工具 —— **已经在里面了**（那是内核的事，legion 不管）。
    fn run(
        &self,
        handle: &Self::Handle,
        message: &str,
        sink: &mut dyn AgentEventSink,
    ) -> Result<Reply, HostError>;
}
