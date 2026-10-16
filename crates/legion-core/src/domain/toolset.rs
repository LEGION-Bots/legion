//! **平台工具集** —— legion **自己**提供给 agent 的能力（D8）。
//!
//! ## ⭐ 为什么不是 MCP（2026-10-14 煊）
//!
//! > 「其实**确实不用是 MCP**……完全就是个 **tools 工具集**，
//! >  agent host 在创建智能体的时候，把这个 legion tools 打包注册进去。」
//!
//! ⇒ **省掉的是传输**（通信层 / 序列化 / 进程边界 / 生命周期 / 状态一致性），
//!   **省不掉的是形状**（工具名 / 说明 / 参数 schema —— 照 MCP 那套）。
//!
//! ## ⭐ 它跟「工作台」的关系（两者在 agent 眼里形状一样）
//!
//! | | 平台工具集 | 工作台 |
//! |---|---|---|
//! | 谁提供 | **平台自己** | 第三方（真 MCP） |
//! | 有没有 UI | 没有 | 有（MCP App） |
//! | 怎么给 agent | **创建 agent 时打包注册** | 会话内打开 tab ⇒ 注册 |
//! | 授权表管不管 | ⚠️ **不管**（在本集准入线内） | 管（D14） |
//!
//! **准入线（D8）：不跨房间** —— 跨房间的能力属于某个房间，不进这个集。
//! 理由：**平台工具集默认给全体 agent，且它不跨房间 ⇒ 无害**；
//! 而"工作台"是别人写的东西，才需要授权表盯着。
//!
//! ## ⚠️ 骨架期状态（2026-10-16）
//!
//! 这里目前只有**声明**（`ToolDescriptor`：名字 + 说明）。
//! ⚠️ **参数 schema 还没加** —— 见 `ToolDescriptor` 的注释（等接内核时补）。
//!
//! **执行体在哪**：`legion_theme` 这类工具的**执行端在前端**
//! （主题状态住在 DOM / localStorage）——
//! 但**定义权在平台**（本文件）⇒ 这就是这个集的意义：
//! **前端只是消费者，不是定义者。**

use super::agent::ToolDescriptor;

/// legion 内置的那一个平台工具集。
///
/// ⚠️ **本集对所有 agent 免授权**（D8 准入线：不跨房间 ⇒ 无害）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlatformToolset {
    tools: Vec<ToolDescriptor>,
}

impl PlatformToolset {
    /// 用一批工具组一个集（将来"加一个平台工具"= 往这里传一条）。
    pub fn new(tools: Vec<ToolDescriptor>) -> Self {
        Self { tools }
    }

    /// ⭐ **legion 内置的工具集** —— 平台自己提供的能力都在这儿。
    ///
    /// 现在只有一条（`legion_theme`）。加新工具 = **往这个数组里加一条**，
    /// 不用改别的地方（前端从 IPC 读，不硬编码 —— 见 `listPlatformTools`）。
    pub fn legion_default() -> Self {
        Self::new(vec![ToolDescriptor {
            name: "legion_theme".to_string(),
            description: Some(
                "读取或切换 legion 界面的主题模式（auto / light / dark）。\
                 不带参数=读当前；带 mode 参数=切换（跟人在设置界面上点的是同一个实现）。"
                    .to_string(),
            ),
            // ⚠️ 平台工具**没有界面** ⇒ 永远 None。
            //    （`ui_resource` 是给**工作台**用的：MCP 那条路的工具才有。）
            ui_resource: None,
        }])
    }

    /// 这个集里有哪几条工具（前端列表 / 注册进 agent 时都读它）。
    pub fn tools(&self) -> &[ToolDescriptor] {
        &self.tools
    }

    /// 本集是否为空（骨架期用它做判据：**有物料才算这一跳立住了**）。
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }
}


