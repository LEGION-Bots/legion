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
