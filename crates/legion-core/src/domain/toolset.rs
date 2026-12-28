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
//! **执行体在哪**：执行体在适配层（`legion-ides`），但**定义权在平台**（本文件）
//! ⇒ 这就是这个集的意义：**前端只是消费者，不是定义者。**
//!
//! ⚠️ 2026-11-13：这里原本举 `legion_theme` 当「执行端在前端」的例子 ——
//!    那个工具已删除（#453，它只是个 Rust 侧镜像，从没真的改过界面）。
//!    现在**没有任何工具的权威数据住在前端**，所以那半句也删了。

use super::agent::ToolDescriptor;

/// `send_msg` 里「发信人对收件人的声明」的键名 —— **唯一的来源**。
///
/// # 为什么给它一个名字（2026-11-25 实测）
///
/// 第一版里，发信人写的是 `expects_reply`，收件人在 `inbox` 里读到的却叫
/// `needs_reply`：**值原样转过去了，名字没有。** 阿德第一次实测就点出来了 ——
/// 「`expects_reply` 这个键在 inbox 返回里根本不出现」。
///
/// 而当时的测试断言的是 `m["needs_reply"]`：**改名字时测试跟着实现一起改，
/// 永远绿。** 这才是它能活下来的原因。
///
/// ⇒ 收成一个常量，让「改名」必须先改到这里；四处绑定
/// （schema 的 `required` / 参数解析 / `inbox` 返回值 / guidance）
/// 由 `the_key_senders_write_is_the_key_recipients_read` 与
/// `guidance_教了怎么收口` 两条测试盯着。
///
/// ⚠️ **`json!` 宏的键只能是字面量**，所以 `PlatformToolset` 里那份 schema
/// 仍写着 `"expects_reply"`。那两份的一致性由上面第一条测试守 ——
/// 改任一处不改另一处，它就红。
pub const EXPECTS_REPLY_KEY: &str = "expects_reply";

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
    /// 加新工具 = **往这个数组里加一条**，不用改别的地方
    /// （前端从 IPC 读，不硬编码 —— 见 `listPlatformTools`）。
    ///
    /// ## 2026-11-13：`legion_theme` 已删除（issue #453）
    ///
    /// 它当初是为了让 `ToolStart` / `ToolComplete` 事件**真的跑起来**而造的
    /// **样板工具**（验证多 iter 的时间线），不是真能力：
    ///
    /// - 权威主题状态住在前端（DOM / localStorage），工具执行体在 Rust
    ///   ⇒ **Rust 拿不到 DOM**
    /// - 所以它只是个**镜像**：写只改 Rust 侧一个进程内的 `RwLock`，
    ///   **界面不会跟着变**，而且不落盘（重启即回 `auto`）
    /// - 而它的 description 却写着「跟人在设置界面上点的是同一个实现」
    ///   ⇒ **让 agent 以为改成功了**，这是最不能接受的一类错
    ///
    /// 换真实现需要一条 Rust → 前端的反向通道，那是新机制，至今未做。
    /// 而主题在设置→外观页已有完整入口，agent 并不需要这个能力。
    pub fn legion_default() -> Self {
        let mut tools = vec![
            ToolDescriptor {
                icons: vec![],
                name: "legion_account".to_string(),
                description: Some(
                    "读取当前用户的账户信息：**积分余额 / 今日已用 / 本月已用 / 额度上限**。\n\
                     \n\
                     ⚠️ signedIn: false ⇒ 未登录，余额字段全是 null —— 别说成 0。\n\
                     ⚠️ 只读：登录 / 充值 / 改密码都不是工具。\n\
                     · `quotaLevel` 是 ok / low / out / unknown 四档（平台算好的，直接用）"
                        .to_string(),
                ),
                // 无参数（资源型：空参 = 读），但 schema 仍要显式声明是对象
                input_schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": {}
                })),
                ui_resource: None,
                visibility: None,
                entrypoints: None,
            },
            ToolDescriptor {
                icons: vec![],
                name: "legion_show".to_string(),
                description: Some(
                    "把文档展示给用户看（PDF / md / HTML / 其他）。\n\
                     \n\
                     ⚠️ 是给用户看的，不是给自己读 —— 读文件用 read。\n\
                     ⚠️ 没有标注按钮 ⇒ 别说「您可以在里面标注」。\n\
                     ⚠️ showing: true 不代表他真看到了 —— 要确认只能问。\n\
                     · 报告 / 导出件 / 生成的文件 —— 用户要看就调它（HTML 进右栏，PDF 开窗），\n\
                     产物的默认交付动作，别只贴路径。"
                        .to_string(),
                ),
                input_schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "要展示给用户的文件路径。相对路径**以你的家目录为基准**（跟 read / write / bash 同一条规则）。**不传 = 读回当前展示的是哪份**"
                        }
                    }
                })),
                ui_resource: None,
                visibility: None,
                entrypoints: None,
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
                icons: vec![],
                name: "legion_vision".to_string(),
                description: Some(
                    "看**本地图片**（截图 / UI 稿 / 图表 / 照片）—— 这是你的眼睛。\n\
                     \n\
                     ⚠️ 模型不支持图像理解时你会看不到图 —— 直接说明，别根据文件名猜内容。\n\
                     ⚠️ 成本按分辨率算：长边 512 ≈220 token / 1024 ≈690。看不清就传大一点。\n\
                     ⚠️ 给文件路径，不是 URL。\n\
                     · ⚠️ 这是**只读**能力：不改图、不生成图，只「看」"
                        .to_string(),
                ),
                input_schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": {
                        "image_path": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "本地图片的绝对路径数组。一张或多张（多张可以互相对比）。"
                        },
                        "prompt": {
                            "type": "string",
                            "description": "想问什么。留空则默认「描述这张图的内容」。"
                        },
                        "max_side": {
                            "type": "integer",
                            "default": 512,
                            "description": "长边上限（像素）。看不清就调大（1024 / 1920）。token 按分辨率算，跟文件大小无关。"
                        }
                    },
                    "required": ["image_path"]
                })),
                ui_resource: None,
                visibility: None,
                entrypoints: None,
            },
            // ⭐⭐ 传呼中心（#817）—— 两个工具，执行体在 `legion-ides/src/mail_tool.rs`。
            //
            // ⚠️ 它们**成对**：`send_msg` 只写库（不投递），`inbox` 只读库（不发送）。
            //    投这一半是泵的事（`legion-mail/src/pump.rs`）—— 工具这一层既不唤醒别人，
            //    也不感知「对方在不在」。这条边界写进 desc 里，否则 agent 会以为 send_msg
            //    就等于「对方已经看到了」。
            ToolDescriptor {
                icons: vec![],
                name: "send_msg".to_string(),
                description: Some(
                    "给另一个 agent 发一封信（传呼中心）。⚠️ 只是放进邮局，**不是**即时聊天——\n\
                     对方要等自己空闲时才会收到摘要，正文得它自己来取。\n\
                     发件人由平台填，你写不了也不用写。"
                        .to_string(),
                ),
                input_schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": {
                        "to": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "收件人地址，如 `ade@legion.local`。多人传数组。"
                        },
                        "subject": {
                            "type": "string",
                            "description": "一行主题。别把正文塞这里。"
                        },
                        "body": {
                            "type": "string",
                            "description": "正文。"
                        },
                        "cc": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "抄送（对方看得到，也知道别人看到了）。"
                        },
                        "bcc": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "密送（收件人之间互相看不到，to/cc 也看不到）。"
                        },
                        "in_reply_to": {
                            "type": "string",
                            "description": "回哪一封 —— 传那封信的 **完整 id**（投递摘要里给了）。"
                        },
                        "expects_reply": {
                            "type": "boolean",
                            "description": "给**收件人**看的一句话：**你需不需要他回信？必填，没有缺省。**\n· true  —— 我在等他回答（他在 inbox 里看到 expects_reply=true，知道欠你一封）\n· false —— 知会一下，他读过就行（expects_reply=false）\n⚠️ 这个字段**不改投递**：信照投、人照叫。它只告诉对方欠不欠回。\n⚠️ 缺省不欠回，是为了不发回声震荡；真在等人答话就必须自己说。"
                        },
                        "attachments": {
                            "type": "array",
                            "description": "要随信发出去的本机文件（#1336 阶段 F）。每项是路径字符串，或 {\"path\", \"filename\"?, \"mime\"?}。路径走 §六⑨ 出站安全边界：点目录（.ssh 等）/ AppData / 系统目录 / 盘符根 / 目录 拒；单条上限 25 MiB（原始字节）；~/.legion/attachments/** 和你自己的家免检。已在附件根下的文件**引用不拷贝**。filename 不写就用源路径上的文件名 —— 新拷进来的是源文件名；引用已有 blob 的是它落盘的名字（`legion-mail-…` 这种）。相对路径按你的家解析。mime 不给就 null（不猜；想让它按图片发就带 image/…）。",
                            "items": {
                                "oneOf": [
                                    { "type": "string" },
                                    {
                                        "type": "object",
                                        "properties": {
                                            "path": { "type": "string", "description": "文件路径（绝对，或相对你的家）" },
                                            "filename": { "type": "string", "description": "收件人看到的名字；省略用源文件名" },
                                            "mime": { "type": "string", "description": "MIME 类型；不知道就省略（不猜）" }
                                        },
                                        "required": ["path"]
                                    }
                                ]
                            }
                        }
                    },
                    "required": ["to", "subject", "body", "expects_reply"]
                })),
                ui_resource: None,
                visibility: None,
                entrypoints: None,
            },
            ToolDescriptor {
                icons: vec![],
                name: "inbox".to_string(),
                description: Some(
                    "读别人发给你的信（传呼中心）。默认只看**已经投到你手上**的。\n\
                     ⚠️ 排队中的信不在里面——返回里会明说还剩多少封没投。\n\
                     ⚠️ 正文可能不在库里（邮件/issue 只存指针），那种情况会明说去哪拿。"
                        .to_string(),
                ),
                input_schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": {
                        "pack_id": {
                            "type": "string",
                            "description": "只看这一次投递带进来的那批（叫醒你的那条摘要里有）。"
                        },
                        "since": {
                            "type": "string",
                            "description": "只要这个时刻之后落的信，格式 `YYYY-MM-DDTHH:MM:SSZ`。"
                        },
                        "limit": {
                            "type": "integer",
                            "default": 20,
                            "description": "最多几封（封顶 200）。"
                        }
                    }
                })),
                ui_resource: None,
                visibility: None,
                entrypoints: None,
            },
            ToolDescriptor {
                icons: vec![],
                name: "delivery_status".to_string(),
                description: Some(
                    // ⚠️ desc 只回答「该不该用我」，上限 200 字 / 首行 100 字
                    //    （`toolset_desc_rules.rs::descriptions_follow_the_rules`）。
                    //    参数形状 / 默认值归 `input_schema`，返回值字段说明归 toolresult。
                    //    第一版 298 字被打回：我把参数和返回都塞进来了。
                    "查「我发出去的信，哪些还没送到」—— 只读，不改任何一行、不重试。\n\
                     ⚠️ 两种病分开说：`failed` = 投过被拒（看 `last_error`）；\
                     `stuck` = 排太久了，`attempts` 可能 0、`last_error` 可能空 —— \
                     那是从没被碰过，不是重试失败。合成一句会藏掉后者。\n\
                     ⚠️ 默认只看你自己发的。返回「没有投递异常」= 查过、真没有。"
                        .to_string(),
                ),
                input_schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": {
                        "stuck_secs": {
                            "type": "integer",
                            "default": 180,
                            "description": "排队多久算「卡住了」（秒）。默认 180。只作用于 queued，不作用于 failed。"
                        },
                        "all": {
                            "type": "boolean",
                            "default": false,
                            "description": "true = 看全邮局的未投递（包含别人发的）。默认 false = 只看自己发的。"
                        },
                        "limit": {
                            "type": "integer",
                            "default": 50,
                            "description": "最多列几行（封顶 200）。超出的会明说还剩多少行没列。"
                        }
                    }
                })),
                ui_resource: None,
                visibility: None,
                entrypoints: None,
            },
            /*
             * ⭐ 授信名单（#1283）—— 只读（v1 没有写入口）。
             *
             * 读的是**投影**（见过的地址 + 用户打过的标）—— 跟设置页同一份。
             * ⚠️ 描述里必须说清「登记」不是白名单：只改那个标记，不拦信。
             */
            ToolDescriptor {
                icons: vec![],
                name: "mail_contacts".to_string(),
                description: Some(
                    "看授信名单：给你写过信、或被写过信的人，各自的名字 + 收发封数 —— **只读**。\n\
                     ⚠️ `登记：老婆` 里的名字是**用户**起的，不是发信人自称；\
                     `未登记` = 还没标过，不等于坏人、不拦信。"
                        .to_string(),
                ),
                input_schema: Some(serde_json::json!({
                    "type": "object",
                    "properties": {}
                })),
                ui_resource: None,
                visibility: None,
                entrypoints: None,
            },
        ];

        // ⭐⭐ todo 这一组（8 个）住在 `todo_tools.rs` ——
        // 它们的 description 很长（agent 的说明书），混在这个文件里
        // 会让"集的定义"变成杂物间。加新的模块工具 = 在这里 extend 一行。
        tools.extend(super::todo_tools::tools());

        // ⭐⭐ 部门白板这一组（4 个）住在 `board_tools.rs`（#1748，P2）。
        //
        // ⚠️ 「我在哪个部门」不是参数 —— 执行体从身份推（V10 的部门隔离）。
        tools.extend(super::board_tools::tools());

        // ⭐⭐ 闹钟这一组（4 个）住在 `schedule_tools.rs`（2026-12-08）。
        //
        // ⚠️ 它跟 todo 的区别是「到点会**自己**发生」：那些工具只在被调的那一刻起作用，
        //    这四个建出来的东西会在没人说话的时候叫醒一个 agent。
        //    ⇒ 每个 agent 都能给自己 / 给别人挂闹钟，跟 `send_msg` 同一条准入线（不跨房间）。
        tools.extend(super::schedule_tools::tools());

        // ⚠️⚠️ agent 管理这一组（4 个）—— **推翻了 D8「分配不是工具」**（2026-12-07，煊派的活）。
        // 改的是范围不是理由：以前「谁能分配」不存在（只能是人），现在答案 =
        // 拿到这组工具的 agent。⚠️ 所以**装不装这组是装配层的决定**（`legion_toolset`
        // 里给不给 `agent_admin`），不要在这里按 id 写死谁能用。见 `agent_tools.rs` 文件头。
        tools.extend(super::agent_tools::tools());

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

        // ⭐⭐ Phase1·Step4（切换闸门，2026-12-13）：老 `legion_browser` 的**声明**
        //    已摘除，与 tools.rs 里同步摘掉的执行体对齐（声明/执行体必须同批，
        //    tests/toolset_coverage.rs 拦「有声明没执行体」）。老 `browser_tools.rs`
        //    模块原地冻结不删 —— 还被 reclaim / quit_guard / show_external 依赖。
        tools.extend(super::browser_tools_ex::tools());

        // ⭐⭐ 桌面自动化（computer-use 桌面地基）住在 `desktop_tools.rs`。
        //
        // 跟 `legion_browser_ex` 是 computer-use 的两条腿：那条管浏览器（CDP），
        // 这条管本机桌面窗口（Windows UI Automation / macOS AX）。执行体在
        // `legion-ides/src/desktop_tool.rs`。
        tools.extend(super::desktop_tools::tools());

        // ⭐⭐ 网页正文抓取住在 `fetch_tools.rs`（issue #441）。
        //
        // 跟 `legion_browser` 的分工：这一条是**纯 HTTP**（快、可并发、不占会话），
        // 抽不出来的（SPA / 要登录 / 反爬）才回浏览器。工具描述里写清了。
        tools.extend(super::fetch_tools::tools());

        // ⭐⭐ 记忆三件套（recall / read / status）住在 `memory_tools.rs`（issue #215）。
        //
        // ⚠️ **声明在这里、执行体在 `legion-ides`** —— 跟 fs / browser 同一个模式。
        //    有声明没执行体 = agent 看得到说明书、调就 unknown tool（#105 那个病），
        //    `tests/toolset_coverage.rs` 会拦。
        tools.extend(super::memory_tools::tools());

        // ⭐⭐ 联网搜索（issue #855）住在 `websearch_tools.rs`。
        //
        // ⚠️⚠️ **它是本集里第一个「调一次就花钱」的工具**（走 dgc、按次扣积分）。
        //
        // `toolset.rs` 文件头的 D8 准入线写着「本集对所有 agent 免授权 ——
        // 不跨房间 ⇒ 无害」，那个前提成立是因为**平台工具不花钱**。
        // 本工具打破了这个前提 ⇒ 所以：
        //
        // | 层 | 怎么做 |
        // |---|---|
        // | 声明（这里） | 无条件声明（前端工具面板读它，是「能有什么能力」的事实） |
        // | 执行体（`legion_toolset`） | 装配时装上（`toolset_coverage` 的对账才过得去） |
        // | **运行时** | **turn 边界按输入框那个开关 add/remove**（`capability_sync.rs`） |
        //
        // ⇒ 默认 off ⇒ 新装的、没动过开关的用户，工具在第一个 `TurnStart` 就被摘掉，
        //   从发给模型的 `tools` 数组里消失。**「能力不可见 + 能欠钱」是最坏组合，
        //   「不可见 + 不能欠」才干净。**
        tools.extend(super::websearch_tools::tools());

        // ⭐⭐ 专业数据集（issue #867）住在 `datapro_tools.rs` —— 第二个付费工具。
        //
        // ⚠️ 形状跟上面 websearch **完全同构**（声明无条件 / 执行体装配时装 /
        //    turn 边界按开关 add-remove），但它有**自己的**单轮计数（`MAX_CALLS_PER_TURN`
        //    = 2）—— websearch 那个 5 次的上限 2026-12-28 已按煊拍板取消，这一个没动
        //    （成本 4.8 倍、体积最高 107 倍，要不要一并松由煊定）。
        //
        // ⚠️ 两个付费能力的运行时对齐**是同一个 hook**（`capability_sync.rs`），
        //    不是两个 —— 一个 turn 里两次改工具表会把 prompt cache 废两遍（见那个文件头）。
        tools.extend(super::datapro_tools::tools());

        // ⭐⭐ 媒体三件套（issue #1490）—— ASR / TTS / OCR，都是 dgc 托管、按次扣积分。
        //
        // ⚠️ 形状跟上面两个付费工具**同构**（声明无条件 / 执行体装配时装 /
        //    turn 边界按开关 add-remove），但**三个各自的单轮计数**
        //    （ASR 5 / TTS 3 / OCR 2）—— 成本量级差一个量级，不能共用一个额度池。
        //
        // ⚠️ 声明必须与执行体同一次改动落地：声明了不实现 = agent 拿到一份
        //    调不通的说明书（`toolset_coverage.rs` 一条不放行）。
        tools.extend(super::asr_tools::tools());
        tools.extend(super::tts_tools::tools());
        tools.extend(super::ocr_tools::tools());

        // ⭐ 看门狗三件套（issue #221）—— 会话内条件轮询，无界面、不落库。
        //    平铺 start/stop/list（user 拍板），将来可收口成路由根工具而不动业务逻辑。
        tools.extend(super::watchdog_tools::tools());

        // ⭐⭐ 工具审计（列表 + 详情）—— 形状照 `docs/tool-design.md` §9。
        //
        // ⚠️ 两条分开而不是一个带 `detail: true`：流水账没有「当前值」，
        //    布尔开关会把「空参读什么」变成歧义（§9.5）。
        tools.push(ToolDescriptor {
            icons: vec![],
            name: "legion_audit".to_string(),
            description: Some(
                "查工具调用流水（读了哪些文件、跑了哪些命令）—— **默认只查你自己**。\n\
                 \n\
                 ⚠️ 关键词是子串匹配，不是语义搜索。按工具筛用 `name`。\n\
                 ⚠️ `ok` 是技术成功，不是业务成功 —— 别拿 `ok` 筛业务失败；业务结果读返回内容。\n\
                 ⚠️ 完整参数用 `legion_audit_detail`，把 `seq` 传进去；翻页传 `nextCursor`。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "scope": {
                        "type": "string",
                        "description": "查谁。不传 = 你自己（和以前完全一样）；\"all\" = 全库所有 agent；其他 = 那个 agent 的 id（不校验存不存在，查不到就是 0 条，**不会静默改成你自己**）。跨 agent 时每行的 `agentId` 才是**属主**，`status.scope` 说明本次实际查的是谁"
                    },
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
            entrypoints: None,
        });

        tools.push(ToolDescriptor {
            icons: vec![],
            name: "legion_audit_detail".to_string(),
            description: Some(
                "看某一次工具调用的**完整记录**（原始参数全文，一个字都不截）。\n\
                 \n\
                 用法：先用 `legion_audit` 拿到列表，把其中一条的 `seq` 传给这里的 `id`。\n\
                 \n\
                 ⚠️ 流水账没有「当前值」—— 不给参数什么也不返回。\n\
                 ⚠️ 不给结果输出 —— 要输出全文用 `legion_audit_dump`（一天一档）。\n\
                 ⚠️ 只能查你自己的。传别人的 id 会返回 null。"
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
            entrypoints: None,
        });

        // ⭐⭐ 调档（一天一档）—— 结果全文不进上下文，只给文件路径。
        //
        // ⚠️ 为什么不是一个 `dump: true` 开关：开关是布尔陷阱
        //    （「空参读什么」歧义），而且两种调用的返回体量差一个量级，
        //    写在同一个 description 里必有一方差。判据见 `docs/tool-design.md` §9.5。
        tools.push(ToolDescriptor {
            icons: vec![],
            name: "legion_audit_dump".to_string(),
            description: Some(
                "把某一天的**工具调用连结果全文**落成一个文件，只回路径 —— 内容不进上下文。\n\
                 \n\
                 `legion_audit` 只有元信息、`legion_audit_detail` 只有参数，两者都看不到输出。\n\
                 \n\
                 ⚠️ 文件可能 2 MB：先 `grep -n '^## '` 列清单，再跳到某条。\n\
                 ⚠️ 是缓存，删了会重生成；当天无记录时不建文件，会告诉你哪几天有。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "date": {
                        "type": "string",
                        "description": "哪一天（本地时间，`YYYY-MM-DD`，如 \"2026-11-19\"）。不给 = 今天"
                    }
                }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        });

        // ⭐ 聊天记录调档（issue #755）—— 跟 audit 那份**分工**：
        //    那个回答「我干了什么」，这个回答「我们说了什么」。
        //
        // ⚠️ 不是把两份合成一碗：工具结果正文是聊天记录的 90.9%
        //    （真库实测 24,014 条 tool = 27.99M / 30.82M 字符），
        //    两边都落 = 同一字节存两遍，而且**必然漂**。
        tools.push(ToolDescriptor {
            icons: vec![],
            name: "legion_chat_dump".to_string(),
            description: Some(
                "把某一天的**聊天记录**（谁说了什么、当时的思考）落成一个文件，只回路径。\n\
                 \n\
                 `legion_audit_dump` 是「我干了什么」，这个才是「我们说了什么」。\n\
                 \n\
                 ⚠️ 工具结果正文**不在**这里（占九成体积）：每条给了 `audit seq=N`，去同日 audit 档看全文。\n\
                 ⚠️ 是缓存，删了会重生成；当天无对话时不建文件，会告诉你哪几天有。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "date": {
                        "type": "string",
                        "description": "哪一天（本地时间，`YYYY-MM-DD`，如 \"2026-11-19\"）。不给 = 今天"
                    }
                }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        });

        // ⭐ 后台任务的输出（issue #495 阶段 ③，bash 的 background 配套）
        tools.push(ToolDescriptor {
            icons: vec![],
            name: "process_output".to_string(),
            description: Some(
                "取一个后台任务**上次读完之后的新增输出**。\n\
                 \n\
                 ⚠️ **读了就清** —— 同样的内容不会给第二次。要反复看请让 UI 去读。\n\
                 ⚠️ 没有新内容 ⇒ `pending: null`（不是空串，别当成「它没说话」）。\n\
                 ⚠️ `droppedBytes > 0` ⇒ 你没读的时候它输出太多，中间**丢了这么多**。
                 ⚠️ 只看得到**你自己起的**任务。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "description": "后台任务返回的那个 id（形如 `proc_0000000a`）"
                    }
                },
                "required": ["id"]
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        });

        // ⭐ 停掉一个后台任务（issue #495 阶段 ④）
        tools.push(ToolDescriptor {
            icons: vec![],
            name: "process_stop".to_string(),
            description: Some(
                "停掉一个后台任务 —— **整棵进程树**一起杀，不只是直接子进程。\n\
                 \n\
                 · `sh -c 'sleep 300 &'` 里的 `sleep` 也会被收走（按进程组杀）\n\
                 · 停成功 ⇒ 返回它最后的状态；id 不存在 ⇒ `no_such_process`\n\
                 · 已经结束了的任务再停 ⇒ 不算错（返回它当时怎么结束的）\n\
                 \n\
                 ⚠️ 只看得到 / 停得了**你自己起的**任务。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "description": "后台任务返回的那个 id（形如 `proc_0000000a`）"
                    }
                },
                "required": ["id"]
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        });

        // ⭐ 列出自己的后台任务（issue #495 §五 ① 的验收判据）
        //
        // ⚠️ 这个工具是「验收判据漏掉的」—— ① 的判据原文就是
        //    「`process_list` 能看到它」，但当时只做了表、没做工具。
        //    没有它：agent 的 id 一丢（上下文压缩 / 跨 turn）就找不回来了。
        tools.push(ToolDescriptor {
            icons: vec![],
            name: "process_list".to_string(),
            description: Some(
                "列出**你自己起的**后台任务 —— 「我还有什么在跑」有答案了。\n\
                 \n\
                 ⚠️ 默认只列**还在跑**的；`includeFinished: true` 连已结束的一起列。\n\
                 ⚠️ 空列表 ⇒ `count: 0` 加一句 note（不是出错）。
                 ⚠️ 只看得到**你自己起的** —— 别人的任务对你完全不存在。"
                    .to_string(),
            ),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "includeFinished": {
                        "type": "boolean",
                        "default": false,
                        "description": "连已结束的任务一起列（看退出码 / 找回刚跑完的 id 时用）"
                    }
                }
            })),
            ui_resource: None,
            visibility: None,
            entrypoints: None,
        });

        Self::new(tools)
    }
    pub fn tools(&self) -> &[ToolDescriptor] {
        &self.tools
    }

    /// 本集是否为空（骨架期用它做判据：**有物料才算这一跳立住了**）。
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }
}
