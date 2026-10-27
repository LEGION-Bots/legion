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
#[derive(Debug, Clone, PartialEq, Default)]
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
        let mut tools = vec![
            ToolDescriptor {
                name: "legion_theme".to_string(),
                description: Some(
                    "读取或切换 legion 界面的主题模式（auto / light / dark）。\
                     不带参数=读当前；带 mode 参数=切换（跟人在设置界面上点的是同一个实现）。"
                        .to_string(),
                ),
                input_schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": {
                        "mode": {
                            "type": "string",
                            "enum": ["auto", "light", "dark"],
                            "description": "要切到的模式。**不传 = 读当前值**"
                        }
                    }
                    // 没有 required —— 空参是正当用法（资源型：空参 = 读）
                })),
                // ⚠️ 平台工具**没有界面** ⇒ 永远 None。
                //    （`ui_resource` 是给**工作台**用的：MCP 那条路的工具才有。）
                ui_resource: None,
            },
            ToolDescriptor {
                name: "legion_account".to_string(),
                description: Some(
                    "读取当前用户的账户信息：**积分余额 / 今日已用 / 本月已用 / 额度上限**。\n\
                     \n\
                     用法：`legion_account()`（**没有参数** —— 资源型工具，空参 = 读当前值）。\n\
                     \n\
                     ## 什么时候该用\n\
                     \n\
                     · 用户问「我还剩多少额度」—— 如实回答，别猜、别编数字。\n\
                     · 你跑了一个很长的任务，想把消耗情况告诉用户。\n\
                     · 用户抱怨额度用得快 —— 读出来给他看。\n\
                     \n\
                     ## ⚠️ 你**不能**做什么（结构上就做不到）\n\
                     \n\
                     这个工具**只读**。登录 / 退出 / 充值 / 删除账号 / 改密码\n\
                     **都不是工具** —— 那是人的动作。别承诺「我帮你充值了」，\n\
                     你只能告诉用户去设置里的账户页操作。\n\
                     \n\
                     ## ⚠️ 也别替用户做决定\n\
                     \n\
                     额度不够时**平台会拦**（服务端的事），不用你提前替他省。\n\
                     你要做的是：**如实说数字**，需要的话提醒一句「快用完了」，\n\
                     然后让他决定怎么办。\n\
                     \n\
                     ## 返回\n\
                     \n\
                     `signedIn` 为 false 表示用户没登录 —— 这时余额类字段**全是 null**，\n\
                     请如实说\"未登录所以看不到额度\"，**不要把它说成 0**。\n\
                     `quotaLevel` 是 ok / low / out / unknown 四档（平台算好的，直接用）。"
                        .to_string(),
                ),
                // 无参数（资源型：空参 = 读），但 schema 仍要显式声明是对象
                input_schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": {}
                })),
                ui_resource: None,
            },
            ToolDescriptor {
                name: "legion_show".to_string(),
                description: Some(
                    "把一份文档**展示给用户看**（PDF / markdown / HTML 报告），并读写上面的标注。\n\
                     \n\
                     ⚠️ 这个工具是**给用户看的**，不是给你自己读的 —— \
                     你自己要读文件请用文件读取能力。\n\
                     \n\
                     · `legion_show({path})` = 打开给用户看。\n\
                       **PDF** 开在内置 viewer（用户能选中文字标注）；\n\
                       **HTML / 其他** 开在独立的浏览器窗口（无地址栏，适合展示报告产物）。\n\
                       返回里 **`editing` 是你该读写的那份**（PDF 才有）。\n\
                     · `legion_show()` = 读回「现在展示的是哪份 + 上面有哪些标注」。\n\
                       ⭐ 用户标完后调这个，就能拿到**用户选中的原文**（不用 OCR）。\n\
                       ⚠️ 没有在展示文档时返回 null —— 如实说\"没有\"，别编。\n\
                     \n\
                     ## ⚠️ 一律开副本，你的改动不落在原件上\n\
                     \n\
                     `editing` 是**副本**路径（`/tmp/legion-docs/…`），`original` 是用户的原件。\n\
                     所有读写都请用 `editing` —— **原件永远不会被你改动**。\n\
                     \n\
                     用户想留下标注，**他自己另存为**（viewer 的保存按钮就是另存为）。\n\
                     如果用户要你帮他存到某个位置，你自己 copy 那份 `editing` 过去即可。\n\
                     \n\
                     ## 标注怎么标\n\
                     \n\
                     用户用鼠标选中文字标的，标注里存着**那段原文**，你直接读 `content` 就行。\n\
                     ⚠️ 手绘圈（`ink`）的 `content` 是**空的** —— 它是笔画，没有语义。\n\
                     不要试图从笔画坐标反推\"圈住了谁\"，那不可靠。\n\
                     \n\
                     适用场景：报告太长不适合刷屏聊天时，让用户自己看文档并标注重点。"
                        .to_string(),
                ),
                input_schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "要展示给用户的文件路径。**不传 = 读回当前展示的是哪份 + 有哪些标注**"
                        }
                    }
                })),
                ui_resource: None,
            },
        ];

        // ⭐⭐ todo 这一组（8 个）住在 `todo_tools.rs` ——
        // 它们的 description 很长（agent 的说明书），混在这个文件里
        // 会让"集的定义"变成杂物间。加新的模块工具 = 在这里 extend 一行。
        tools.extend(super::todo_tools::tools());

        // ⭐⭐ 文件系统四件套（read / edit / write / bash）住在 `fs_tools.rs`。
        //
        // ⚠️ **默认全给，不拦**（2026-10-26 煊）：拦是调用时那一层的事
        //    （`GuardedTool` wrap `call`），不是这里。**别在声明层加审批逻辑。**
        tools.extend(super::fs_tools::tools());

        Self::new(tools)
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
