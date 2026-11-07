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
                visibility: None,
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
                visibility: None,
            },
            ToolDescriptor {
                name: "legion_show".to_string(),
                description: Some(
                    "把一份文档**展示给用户看**（PDF / markdown / HTML / 其他）。\n\
                     \n\
                     ⚠️ 这个工具是**给用户看的**，不是给你自己读的 —— \
                     你自己要读文件请用文件读取能力。\n\
                     \n\
                     ## 打开方式（两种，都由**外部浏览器**渲染）\n\
                     \n\
                     · `.pdf` / `.md` → 我们自己的 viewer 页面（撑在本地 HTTP server 上）\n\
                     · 其余（`.html` 等）→ `file://`，浏览器自己渲染\n\
                     \n\
                     ## ⚠️ 没有「内置 viewer」，也不要在浏览器里承诺标注\n\
                     \n\
                     文档**一律开在外部浏览器窗口**（`--app` 那种，无地址栏）。\n\
                     窗口是浏览器开的 —— **浏览器里没有我们塞的标注按钮**。\n\
                     \n\
                     ⇒ **不要对用户说「您可以在里面标注」**。那是做不到的。\n\
                     真要标注，`legion_show()` 读回来的 `annotations` 是**之前已有的**，\n\
                     不是靠这次打开的窗口新加的。\n\
                     \n\
                     ## 两种调用\n\
                     \n\
                     · `legion_show({path})` = 打开给用户看。\n\
                       返回里 `original` 是**原件**路径（**不会**给你 `editing` —— 没有副本）。\n\
                     · `legion_show()` = 读回「现在展示的是哪份 + 上面有哪些标注」。\n\
                       ⚠️ 没有在展示文档时返回 null —— 如实说\"没有\"，别编。\n\
                     \n\
                     ## ⚠️ 这个工具**不修改**任何文件\n\
                     \n\
                     它是只读的：打开、读回，仅此而已。要改文档内容，\
                     用文件编辑能力直接改，别指望 show 帮你写。\n\
                     \n\
                     ## ⚠️ 返回值可能是骗人的（2026-11-05 发现的）\n\
                     \n\
                     返回 `{\"mode\": \"external\", \"showing\": true}` **不代表用户真的看到了**。\n\
                     如果本地 viewer server 坏掉（比如装了个 debug 包但没跑 vite），\n\
                     窗口会打开一个**打不开的页面**，而工具照样返回 success。\n\
                     \n\
                     ⇒ **要确认用户真看到了，得问他。** 别把 `showing: true` 当成「他看见了」。\n\
                     \n\
                     适用场景：报告太长不适合刷屏聊天时，让用户自己在浏览器里看。"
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
                visibility: None,
            },

            // ⭐⭐ **让 agent 自己看图**（issue #194）—— 亲看回流，不转述。
            //
            // 判据：**模型自己能看，就不该先让一个模型描述再转述给另一个**
            // （二次转述必然丢信息，而且多花一次钱）。
            //
            // ⚠️ 描述里**不提「模型必须支持视觉」这种前提** ——
            //   煊 2026-11-05 拍板：发过去等于你自己看，看不看得见它自己知道。
            //   这里能做的是**告诉它成本**（token 按分辨率算），让它自己决定要不要调大。
            ToolDescriptor {
                name: "legion_vision".to_string(),
                description: Some(
                    "看**本地图片**（截图 / UI 稿 / 图表 / 照片）—— 这是你的眼睛。\n\
                     \n\
                     ## 怎么用\n\
                     \n\
                     给**文件路径**，不是 URL。下一轮消息里你会**直接看到图片本身**\n\
                     （不是一段文字描述 —— 没有中间商转述）。\n\
                     \n\
                     多次传多个路径可以**互相对比**（如改前/改后两帧）。\n\
                     \n\
                     · `legion_vision({image_path: [\"/tmp/a.png\"]})`\n\
                     · `legion_vision({image_path: [\"/a.png\", \"/b.png\"], prompt: \"这两张哪里不同\"})`\n\
                     \n\
                     ## ⚠️ 看不看得见，你自己知道\n\
                     \n\
                     如果你的模型不支持图像理解，你会**看不到图** —— 那时请直接说明，\n\
                     **不要根据文件名或路径猜图片内容**。猜出来的东西看起来完全正常，\n\
                     但它是假的。\n\
                     \n\
                     ## 成本（token 按**分辨率**算，不按文件大小）\n\
                     \n\
                     | 长边 | token | 适合 |\n\
                     |---|---|---|\n\
                     | ≤512（默认） | ~220 | 截图、图标、UI |\n\
                     | 1024 | ~690 | 文字密集的图、表格、代码截图 |\n\
                     | 1920 | ~1000 | 极少需要 |\n\
                     \n\
                     ⇒ 默认缩到长边 **512**。**看不清就自己传大一点**：\n\
                     `max_side: 1024`。不要为了省 token 而看不清 —— 看不懂图更贵。\n\
                     \n\
                     ## 格式\n\
                     \n\
                     只收 **PNG / JPEG / GIF / WebP**。别的格式（BMP / TIFF / HEIC / SVG）\n\
                     会明确报错 —— 那时转一下格式再来。\n\
                     \n\
                     ⚠️ 这是**只读**能力：不改图、不生成图，只「看」。"
                        .to_string(),
                ),
                input_schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": {
                        "image_path": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "本地图片的绝对路径。一张或多张（多张可以互相对比）。"
                        },
                        "prompt": {
                            "type": "string",
                            "description": "想问什么。留空则默认「描述这张图的内容」。"
                        },
                        "max_side": {
                            "type": "integer",
                            "description": "长边上限（像素），默认 512。看不清就调大（1024 / 1920）。token 按分辨率算，跟文件大小无关。"
                        }
                    },
                    "required": ["image_path"]
                })),
                ui_resource: None,
                visibility: None,
            },
        ];

        // ⭐⭐ todo 这一组（8 个）住在 `todo_tools.rs` ——
        // 它们的 description 很长（agent 的说明书），混在这个文件里
        // 会让"集的定义"变成杂物间。加新的模块工具 = 在这里 extend 一行。
        tools.extend(super::todo_tools::tools());

        // ⭐⭐ MCP 自治管理（一个工具五个 action）住在 `mcp_tools.rs`。
        //
        // ⚠️ **没有 enable/disable** —— legion 按 agent 归属（attach/detach
        //    直接回答「进不进上下文」），不用绕道起停进程。详见那个模块的文档。
        tools.extend(super::mcp_tools::tools());

        // ⭐⭐ 文件系统四件套（read / edit / write / bash）住在 `fs_tools.rs`。
        //
        // ⚠️ **默认全给，不拦**（2026-10-26 煊）：拦是调用时那一层的事
        //    （`GuardedTool` wrap `call`），不是这里。**别在声明层加审批逻辑。**
        tools.extend(super::fs_tools::tools());

        // ⭐⭐ 浏览器驱动（一个工具 + action 路由）住在 `browser_tools.rs`（issue #189）。
        tools.extend(super::browser_tools::tools());

        // ⭐⭐ 记忆三件套（recall / read / status）住在 `memory_tools.rs`（issue #215）。
        //
        // ⚠️ **声明在这里、执行体在 `legion-ides`** —— 跟 fs / browser 同一个模式。
        //    有声明没执行体 = agent 看得到说明书、调就 unknown tool（#105 那个病），
        //    `tests/toolset_coverage.rs` 会拦。
        tools.extend(super::memory_tools::tools());

        // ⭐⭐ 工具审计（列表 + 详情）—— 形状照 `docs/tool-design.md` §9。
        //
        // ⚠️ 两条分开而不是一个带 `detail: true`：流水账没有「当前值」，
        //    布尔开关会把「空参读什么」变成歧义（§9.5）。
        tools.push(ToolDescriptor {
            name: "legion_audit".to_string(),
            description: Some(
                "查**你自己**干过什么（工具调用流水：读了哪些文件、跑了哪些命令）。\n\
                 \n\
                 `legion_audit()` = 最近 20 条；带参数就按参数筛。\n\
                 \n\
                 ⚠️ **只给摘要**。要看完整参数用 `legion_audit_detail({id})`，\n\
                 把列表里的 `seq` 传进去。\n\
                 \n\
                 ⚠️ **关键词是子串匹配，不是语义搜索** —— 搜「文件」找不到 `path`，\n\
                 搜近义词也找不到。要按工具筛请用 `name`。\n\
                 \n\
                 ⚠️ `ok` 是**技术成功**，不是业务成功：`read` 一个不存在的文件\n\
                 也可能 `ok=true`（上游把业务错误包成正常返回，好让你自己纠错）。\n\
                 ⇒ **别拿 `ok` 筛「业务上失败」** —— 它只回答「工具跑起来了吗」，\n\
                 不回答「你要的事成了没」。要看业务结果，得读那次调用的返回内容。\n\
                 \n\
                 ⚠️ **不能删、不能清空** —— 这是只读接口。清理记录是用户的动作，\n\
                 不是你能做的。\n\
                 \n\
                 翻页：返回里的 `nextCursor` 传给 `cursor`。**别用条数硬算偏移**，\n\
                 流水一直在新增，那样会重复读或漏读。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "只看某个工具（精确匹配，如 \"read\" / \"bash\"）"
                    },
                    "ok": {
                        "type": "string",
                        "enum": ["succeeded", "failed", "pending"],
                        "description": "结果如何。succeeded = 跑了且成功；failed = 跑了但失败；pending = 请求了**没收到结果**（崩了/被中断/还在跑）"
                    },
                    "q": {
                        "type": "string",
                        "description": "关键字，**子串**匹配 name / arguments / detail"
                    },
                    "from": {
                        "type": "string",
                        "description": "时间下界（含），ISO 8601，如 2026-10-27T00:00:00Z"
                    },
                    "to": {
                        "type": "string",
                        "description": "时间上界（含），ISO 8601"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 200,
                        "description": "要几条，默认 20。超 200 会被截到 200 并在返回的 message 里说明"
                    },
                    "cursor": {
                        "type": "integer",
                        "description": "上一页返回的 nextCursor（不是 offset）"
                    }
                }
            })),
            ui_resource: None,
            visibility: None,
        });

        tools.push(ToolDescriptor {
            name: "legion_audit_detail".to_string(),
            description: Some(
                "看某一次工具调用的**完整记录**（原始参数全文，一个字都不截）。\n\
                 \n\
                 用法：先用 `legion_audit` 拿到列表，把其中一条的 `seq` 传给这里的 `id`。\n\
                 \n\
                 ⚠️ **没有「不给参数就返回当前值」这种用法** —— 流水账没有「当前值」。\n\
                 \n\
                 ⚠️ 只能查**你自己的**。传别人的 id 会返回 null，不是报错。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": {
                        "type": "integer",
                        "description": "列表里的 `seq`"
                    }
                },
                "required": ["id"]
            })),
            ui_resource: None,
            visibility: None,
        });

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
