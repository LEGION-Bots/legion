//! ⭐ **偏好设置**（`~/.legion/preferences.json`）—— 行为偏好，不参与任何匹配。
//!
//! 目前两项：`submitMode`（回车发送方式）、`language`（界面语言 / 感知语言，#859）。
//!
//! ## 为什么跟 hotkeys 分文件
//!
//! | 文件 | 装什么 | 语义 |
//! |---|---|---|
//! | `hotkeys.json` | `命令 id → 组合键` | **键位映射**，参与全局派发匹配 |
//! | `preferences.json`（本模块） | `submitMode: "double-enter"` / `language: "system"` | **行为偏好**，不参与任何匹配 |
//!
//! ⚠️ **绝不能把 submitMode 塞进 hotkeys 表**：
//!
//! - 四档里 `double-enter` **根本不是键位**（它是「连点 Enter」的语义）
//! - 塞进去会逼着 `enter.ts` 的语义跟命令派发系统耦合
//! - 判据：**一份事实放进错的抽屉，将来要搬就得改所有读它的地方**
//!
//! ## 为什么从 localStorage 搬过来
//!
//! `submitMode` 原本存 `localStorage["legion.submitMode"]`（阿呆 #305）。
//! 搬家的硬理由跟 hotkeys 一致：**`LEGION_HOME` 隔离会失灵** ——
//! 破坏性测试靠环境变量换数据根，但 localStorage 在 WebView 自己的用户目录，不跟着走。
//!
//! ## ⚠️ 迁移：不能让用户重新设一遍
//!
//! #305 已经合并上线，用户**可能已经改过**。所以：
//! 前端读到 localStorage 有值 → 写进 Rust → 清掉 localStorage 键。
//! 详见 `crates/legion-webui/src/lib/editor/submit-mode.svelte.ts` 的迁移注释。

use crate::prefs;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 偏好设置文件名（跟 `hotkeys.json` 同级，都住 `~/.legion`）。
pub const FILE_NAME: &str = "preferences.json";

/// 「回车发送方式」的四个合法档位 —— **必须跟前端 `SUBMIT_MODE_ORDER` 一字不差**。
///
/// ⚠️ 跨语言没法共享字面量，只能靠注释纪律 + 这个测试盯着。
/// 这里的顺序也跟前端一致（从易误发到不易误发），但 Rust 侧**不依赖顺序**，
/// 只做合法性校验。
pub const SUBMIT_MODES: [&str; 4] = ["send", "cmd-enter", "double-enter", "newline"];

/// 默认档位 —— 跟前端 `DEFAULT_SUBMIT_MODE` 一致。
pub const DEFAULT_SUBMIT_MODE: &str = "send";

/// `language` 的特殊值 —— **「跟随系统」**（#859）。
///
/// ⚠️ 这个值必须存在，不能用「字段缺失」来表达「跟随系统」：
/// 字段缺失只能表示「用户从没设过」。用户一旦显式选了 `zh`，
/// 就再也回不到「跟随系统」了 —— 没有值能表达那个意图。
/// 判据：**三态是三个状态，不是「有值 / 没值」两态**。
pub const LANGUAGE_SYSTEM: &str = "system";

/// 工作签名的最长字数（按 `char` 计，不是字节）。
///
/// 判据：签名是给 agent 感知里的一行（`user_signature: …`）+ 界面上一行 ——
/// 一行话，不是一段话。超了**截断**（不是拒），前端输入框另有一道 `maxlength` 提前拦。
/// ⚠️ 这个数也是前端 `MAX_SIGNATURE_CHARS` 的同值（跨语言只能靠注释 + 测试盯）。
pub const WORK_SIGNATURE_MAX_CHARS: usize = 30;

/// 工作签名备选列表最多几条。
///
/// 判据：列表是弹窗里滚着挑的一列 —— 条数无上限就成墙。
pub const WORK_SIGNATURE_PRESETS_MAX: usize = 16;

/// 偏好设置的**整体形状**。
///
/// ⚠️ 用 `#[serde(default)]` + `BTreeMap` 装未识别的字段：
/// 将来加新偏好时，**旧版本读到新文件不会把它删掉**（写回时原样带着）。
/// 判据：用户可能在两个版本间来回切（例如回滚），不能因为一次读写就丢设置。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Preferences {
    /// 回车发送方式。⚠️ 落盘前一定经过 [`normalize_submit_mode`] 校验
    ///
    /// ⚠️ `rename` 是必须的：落盘用 camelCase（`submitMode`），保持跟 JS 侧
    /// 和 localStorage 老键（`legion.submitMode`）一致的风格。
    /// 漏了这条 ⇒ 读回来的永远是 `None`（**实测踩过**：字段名对不上，
    /// serde 静默当「字段缺失」处理，因为有 `default`）。
    #[serde(
        default,
        rename = "submitMode",
        skip_serializing_if = "Option::is_none"
    )]
    pub submit_mode: Option<String>,

    /// ⭐ **联网搜索开关**（#855）—— 输入框左下角那个胶囊按钮。
    ///
    /// # ⚠️ 形状是「每个 agent 一个 bool」，不是全局一个
    ///
    /// ```json
    /// { "webSearch": { "t2": true, "cet": false } }
    /// ```
    ///
    /// ## 为什么不是全局一个 bool（这条改过一版，改的理由值得留着）
    ///
    /// 第一版写成 `Option<bool>`，理由是「`TurnStart` 只有 `turn_id`，
    /// 拿不到会话标识 ⇒ 只能全局」。
    ///
    /// **那个理由的前半截成立、结论错了**（cet 2026-11-22 指出，我核过）：
    ///
    /// | 我当时的假设 | 实际 |
    /// |---|---|
    /// | 「会话」在 webui 的 `chat_turn` 表 | `chat_turn` 的列是 `seq / id / agent_id / started_at / elapsed_ms / end_reason / error` —— **没有会话标识** |
    /// | 会话概念在 core 之外 | 索引就是 `idx_chat_turn_agent_seq ON chat_turn(agent_id, seq DESC)`，注释写「某个 agent 的历史」 |
    /// | — | webui 全仓搜 `conversation`：只有 2 处 i18n 文案，不是类型、不是表 |
    ///
    /// ⇒ **legion 里没有 conversation 这个维度**。一个 agent 就是一条对话流，
    /// 会话标识**就是** `agent_id`。所以「per-conversation」= **per-agent**，
    /// 而 `agent_id` 在 hook 构造时就绑死了（`Hook::apply` 拿不到身份，
    /// 见 `assembly.rs` 的 `ChatLogTarget` 注释）。
    ///
    /// 全局 bool 的实际后果（不是理论问题）：**A 打开开关，B 的 schema 也跟着变**
    /// —— 两个 agent 同时在跑时会互相改对方的工具集。分桶之后 A 只改 A 的。
    ///
    /// ## 为什么是 `Option<BTreeMap>` 而不是 `BTreeMap`
    ///
    /// `None` = **用户从没动过任何 agent 的开关**（老用户、新装、文件里没这个键）。
    /// 跟头像那五个开关同一条判据：`None` 要能跟「空 map」分开。
    ///
    /// ⚠️ `BTreeMap` 而不是 `HashMap`：落盘要**稳定顺序**（同一个配置反复读写不该
    /// 让 diff 抖）。这个文件是人可能手改的。
    ///
    /// ## ⚠️ **默认是开**（2026-12-12 翻转；缺 key / 没这个 agent 的格 ⇒ 开）
    ///
    /// 煊拍板：原先怕扣积分而默认关、要用户手动点开，是考虑过度。
    /// 现在从没表态的 agent 默认开，用户按需关；显式 `false` 仍照读为关。
    ///
    /// ## ⚠️ 它被两边读
    ///
    /// | 谁 | 怎么读 |
    /// |---|---|
    /// | 前端 | `readPreferences` 拿整份，按**当前 agent id** 取自己那一格 |
    /// | Rust（turn 边界的 hook） | [`load`] 直接读文件，按 `self.agent_id` 取 |
    ///
    /// 两边读的是**同一个文件**，没有内存副本 —— 所以「前端改了、后端没看见」不可能发生。
    #[serde(default, rename = "webSearch", skip_serializing_if = "Option::is_none")]
    pub web_search: Option<BTreeMap<String, bool>>,

    /// **专业数据集（datapro）开关** —— 跟 `webSearch` **平级**，不是嵌套在它下面。
    ///
    /// 形状和语义与 [`web_search`](Self::web_search) **完全同构**：per-agent 一格、
    /// 默认开、每次读盘不缓存。区别只有「控制哪个工具」。
    ///
    /// ## ⚠️ 为什么不合并成 `capabilities: { webSearch: …, dataPro: … }`
    ///
    /// 第二版最容易想到的就是那种「大表」。现在不能改，三个理由：
    ///
    /// 1. `webSearch` **刚跑过真机**（per-agent 三分账验过）。改键名 = 一次数据迁移
    ///    和一次回归，而收益只有「看起来整齐」。
    /// 2. 平级加一格的代价是**零**：`Default::default()` 自动兼容老文件（`None` = 没开过），
    ///    而 `unknown` 的 flatten 回写会保住旧版本不认识的键。
    /// 3. 真需要合并的时机是**第三个**能力出现时 —— 那时才知道共性是什么。
    ///    两个抽象不出东西，只会猜错。
    ///
    /// ⇒ 本题写清楚这一条，是为了让下一个人在加第三个能力时**先问一句**，
    /// 而不是「都三个了还不合并」。
    ///
    /// ## ⚠️ `rename` 不能省
    ///
    /// 落盘是 camelCase（`dataPro`）。漏了它就是「写进去了但永远读不回来」——
    /// 跟 `submitMode` 那条实测踩过的坑同型，而且这个漏了花的是用户的钱。
    #[serde(default, rename = "dataPro", skip_serializing_if = "Option::is_none")]
    pub data_pro: Option<BTreeMap<String, bool>>,

    /// **媒体工具开关（ASR / TTS / OCR）** —— 第三个付费能力（#1490）。
    ///
    /// 形状与 [`web_search`](Self::web_search) / [`data_pro`](Self::data_pro) **完全同构**，
    /// 但**语义上有一处不同，得看清楚**：
    ///
    /// | 键 | 控几个工具 |
    /// |---|---|
    /// | `webSearch` | 1（`legion-websearch`）|
    /// | `dataPro` | 1（`legion-datapro`）|
    /// | **`mediaTools`** | **3（`legion-asr` / `legion-tts` / `legion-ocr`）** |
    ///
    /// 三个合一个开关，是因为它们在**同一个决策**下：用户在意的是「我的音频/文档能不能上云」，
    /// 不是「ASR 和 OCR 分开算」。原来那个「单**轮**额度三个各算各的」（见 `MediaRuntime`）
    /// 2026-12-28 已按煊拍板取消 —— 现在一个开关管三个工具，没有计数。
    /// 将来若真需要拆，加两个键比拆一个键便宜 —— 反之不成立。
    ///
    /// ## ⚠️ 关于「都三个了，该合并了吧」
    ///
    /// [`data_pro`](Self::data_pro) 的注释写着「第三个能力出现时先问一句」。
    /// 这里回答：**不合并**。理由是可查的，不是偏好：
    ///
    /// 1. 合并需要一次**数据迁移**（老的 `webSearch` / `dataPro` 键都得搬），
    ///    而三个键的形状仍然是「`Option<BTreeMap<String, bool>>`」—— 共性已经
    ///    被「同一个类型 + 同一个读取口」表达了，再加一层嵌套只多一个层级。
    /// 2. 迁移的风险不对称：漏迁一个 agent 的 `false` = **付费能力静默重新打开**。
    /// 3. 真正值得合并的是**读取逻辑**（`enabled()`），而那个已经只有一份判据
    ///    （见 `media_common::MediaRuntime::enabled` 引用的那张表）。
    #[serde(
        default,
        rename = "mediaTools",
        skip_serializing_if = "Option::is_none"
    )]
    pub media_tools: Option<BTreeMap<String, bool>>,

    /// 界面语言 / 感知语言（#859）。取值：`"system"`（跟随系统）或 BCP-47 标签（`"zh"` / `"en"`）。
    ///
    /// ⚠️ **存的是用户的选择，不是解析后的结果** —— `"system"` 原样落盘。
    /// 解析（system → 实际语言）由消费者各自做：前端用 `navigator.language`，
    /// 感知用 `sys-locale`。把解析结果落盘会变成一份会腐化的缓存
    /// （用户换了系统语言，它不会跟着变）。
    ///
    /// ⚠️ **这里不需要 `rename`** —— `language` 的 snake_case 和 camelCase
    /// 是同一个词。（`submit_mode` 就必须 `rename = "submitMode"`，
    /// 漏了读回来永远是 `None`，那条坑**实测踩过**。）
    ///
    /// 写下这句是因为：下一个加字段的人会照抄上一段，而「照抄」正是
    /// 写出无效 `rename` 的方式 —— 它看着对、什么都没做。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,

    /// ⭐ **多久没交互算「离开」**（秒，默认 600 = 10 分钟，issue #155）。
    ///
    /// ## 为什么住在这个文件（它不属于任何现有模块）
    ///
    /// 设置页里它住在**「通用」**节（煊 2026-11-26 定的：专门放这种无法归类的）。
    /// 但落盘不能也搞一套新的 —— 那就变成第二个 preferences 文件，
    /// 迟早「前端改了这个、那边没改」。
    ///
    /// ## 跟 `submit_mode` 的差别：这个是**数**，不是枚举
    ///
    /// 它没有「合法取值集合」，只有上下限 ⇒ 校验在
    /// `sensing::clamp_threshold_secs`（那里定了 10s–1800s）。
    /// 本模块**不管范围** —— 只负责如实存着（脏值钳制由消费侧做，
    /// 同 `submit_mode` 的 `None = 用默认` 判据）。
    ///
    /// ## ⚠️ 写入只有**一个**入口
    ///
    /// `set_user_idle_threshold` 那个 IPC 命令：一次调用同时写内存和落盘。
    /// **前端不许自己拼一份 `Preferences` 再 `write_preferences`** ——
    /// 那条路绕过了钳制，而且两次 IPC 之间有漂移窗口。
    ///
    /// ## ⚠️ `rename` 不能省
    ///
    /// 落盘是 camelCase。漏了它就是「写进去了但永远读不回来」——
    /// 跟 `submitMode` 那条实测踩过的坑同型。
    #[serde(
        default,
        rename = "userIdleThresholdSecs",
        skip_serializing_if = "Option::is_none"
    )]
    pub user_idle_threshold_secs: Option<u64>,

    /// ⭐ **MCP attach 的 TTL**（秒，#1135）—— 「挂上多久没被调过就自动摘掉」。
    ///
    /// ## ⭐ `None` = **永久不摘**（这就是默认）
    ///
    /// 用户没设过 ⇒ `None` ⇒ 不扫 TTL，挂上就一直挂着，直到手动 `detach`
    /// 或 agent 重启。这是 owner 2026-11-27 定的产品选择：TTL 存在的理由是
    /// 「占着 context」，而默认应该是「不要替用户做决定地收回能力」。
    ///
    /// ## ⚠️ 这个耦合必须在改默认值那天被想起来
    ///
    /// `None` 现在同时背两个意思：
    ///
    /// | `None` 意味着 | 为什么现在是安全的 |
    /// |---|---|
    /// | 用户没设 | 默认就是永久 |
    /// | 永久 | 同上 —— 两件事刚好是一件事 |
    ///
    /// ⇒ **将来若把默认改回某个时长，这两件事就必须拆成三态**（`None` = 没设 /
    /// `Some(0)` 或新增的枚举 = 永久），否则改默认值会**静默把已经选了「永久」的人
    /// 改成 2 小时** —— 那是「用户没设」和「用户明确选了永久」变成同一个值，
    /// 正是本仓记过的那类「同一个字符串两个答案」。
    ///
    /// ## 写入只有一个入口
    ///
    /// `set_mcp_attach_ttl_secs` 那个 IPC 命令（壳侧）。**前端不许自己拼一份
    /// `Preferences` 再 `write_preferences`** —— 同在场阈值那条判据。
    ///
    /// 消费是**每 turn 现读盘**（`workbench_refresh`），所以改完下一个 turn 就生效，
    /// 不需要重启，也不需要另写一份内存态（没有第二份就能漂的东西）。
    ///
    /// ## ⚠️ `rename` 不能省 + 反序列化必须**宽进**
    ///
    /// 落盘是 camelCase。漏了 `rename` 就是「写进去了但永远读不回来」
    /// —— 跟 `submitMode` 那条实测踩过的坑同型。
    ///
    /// 另：这个字段用 [`de_ttl_secs_lenient`] 而不是直接 `Option<u64>` ——
    /// 因为这个文件对**整份** JSON 是一次性反序列化的，一个字段类型不对会让
    /// **整份** `load` 失败（用户的其余设置一起读不回来）。判据同
    /// [`normalize_submit_mode`]：垃圾值归 `None`，不报错。
    #[serde(
        default,
        rename = "mcpAttachTtlSecs",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_ttl_secs_lenient"
    )]
    pub mcp_attach_ttl_secs: Option<u64>,

    /// ⭐ **电脑操控活跃检测的阈值**（秒）（#1688）—— 顶部那条指示条多久没动静就收起，
    /// 以及用户点鼠标接管后多久把操控还回去。
    ///
    /// | 值 | 意思 |
    /// |---|---|
    /// | 缺键 / `null` | **30 秒**（缺省，[`crate::desktop_activity::DEFAULT_TTL_SECS`]）|
    /// | 5 / 10 / 20 / 30 / 60 | 五档之一（[`crate::desktop_activity::TTL_OPTIONS`]）|
    ///
    /// ⚠️ **不在五档里的值归 `None`（= 缺省 30），不报错** —— 文件可能被手改。判据同
    /// [`de_ttl_secs_lenient`]：一个字段类型不对会让**整份** `load` 失败（其余设置一起读不回来）。
    ///
    /// ## 消费侧
    ///
    /// 壳启动时读一次 + 改档位时再写进 [`crate::desktop_activity::set_ttl_secs`]（内存里那份）。
    /// 执行体（`desktop_tool`）**不读盘**，只读内存 —— 「改档位当次生效」靠壳那一次写入。
    ///
    /// ## 写入只有一个入口
    ///
    /// `set_desktop_activity_ttl_secs` 那个 IPC 命令（壳侧）。前端不许自己拼一份 `Preferences`
    /// 再 `write_preferences` —— 同 `mcp_attach_ttl_secs` 那条判据。
    #[serde(
        default,
        rename = "desktopActivityTtlSecs",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_desktop_activity_ttl_lenient"
    )]
    pub desktop_activity_ttl_secs: Option<u64>,

    /// ⭐ **消息附件（盘上 blob）保留多少天**（#1678 C2）—— 单位是**天**，不是秒。
    ///
    /// ## 语义
    ///
    /// | 值 | 表现 |
    /// |---|---|
    /// | 缺键 / `null` | **30 天**（缺省，跟 C1 的 `MAIL_ATTACH_KEEP_DAYS` 同数）|
    /// | `Some(N)` | N 天 |
    /// | `Some(0)` | **永不清理**（`attach_ttl_secs = None`）|
    ///
    /// ⚠️ **`0` 不许偷偷当缺省 30**：同一个值两个意思。「永不清理」是用户会长期停着的一档。
    ///
    /// ## 消费侧
    ///
    /// 传呼泵在 sweep 节流点**现读**（`legion_ides::mail_pump`）→
    /// `Sweeper::set_attach_ttl_secs`。只改 cfg、不重建 `Sweeper`。
    /// ⇒ 改完最多一小时内生效（`sweep_every_secs` 的节流）。
    ///
    /// 写入只有一个入口：壳侧的 `setMailAttachKeepDays` IPC。**前端不许自己拼一份
    /// `Preferences` 再 `writePreferences`**（同 `mcpAttachTtlSecs` 那条判据）。
    ///
    /// ## ⚠️ 上限钳在消费侧，不在这一层
    ///
    /// 值本身是 `u64` 原样存 —— `999999999999999999` 这种手改值会收到；
    /// 「钳到 3650 天 + warn」在 `legion_ides::mail_pump::attach_ttl_secs_for_days`。
    /// 这一层不钳，是因为钳了之后用户就分不出来「他写的值」和「真值」了。
    #[serde(
        default,
        rename = "mailAttachKeepDays",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_ttl_secs_lenient"
    )]
    pub mail_attach_keep_days: Option<u64>,

    /// ⭐ **右栏（工作台）开合偏好**（#1291）—— **全局一份，不带 agentId**。
    ///
    /// ## 语义
    ///
    /// | 值 | 表现 |
    /// |---|---|
    /// | `None`（缺省 / 从没手动开合过）| **收起**（默认） |
    /// | `Some(true)` | 启动时展开（仅大档；中小档是抽屉，不撑在聊天上） |
    /// | `Some(false)` | 启动时收起 |
    ///
    /// ## ⚠️ 为什么不按 agent 分桶
    ///
    /// [`web_search`](Self::web_search) / [`data_pro`](Self::data_pro) 是 per-agent 的，
    /// 因为「A 打开开关不该改 B 的工具集」。右栏开合不是能力开关、不花钱、
    /// 也不按会话路由 —— 它描述的是「这个人喜欢屏幕怎么摆」。切去别的伙伴，
    /// 屏幕还是那块屏幕。
    ///
    /// ## ⚠️ Rust 侧只负责存，不消费
    ///
    /// 开不开是前端布局的事（拿不到窗口档位就不能判）。这里唯一的契约是：
    /// 键名 `workbenchOpen`、类型 bool、读写往返不丢。
    ///
    /// ## ⚠️ `rename` 不能省 + 反序列化必须**宽进**
    ///
    /// 落盘是 camelCase（`workbenchOpen`）。漏了 `rename` 就是「写进去但永远读不回来」
    /// —— 跟 `submitMode` 那条实测踩过的坑同型。
    ///
    /// 另：用 [`de_opt_bool_lenient`] 而不是裸 `Option<bool>` —— 一个字段类型不对
    /// （手改成了 `"true"`）不能让**整份** `load` 失败，否则用户的其余设置一起读不回来。
    #[serde(
        default,
        rename = "workbenchOpen",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_opt_bool_lenient"
    )]
    pub workbench_open: Option<bool>,

    /// ⭐ **agent turn 结束系统通知开关**（2026-12-21）—— 全局一份，不按 agent 分桶。
    ///
    /// 跟 [`workbench_open`](Self::workbench_open) 同构：不是能力开关、不花钱、不按会话路由，
    /// 是「这个人要不要被打扰」的整体偏好。失焦弹通知在 Rust 侧（`notification_cmds`）做，
    /// 这里只负责**如实存着 + 读写往返不丢**。
    ///
    /// ## ⚠️ `None` / 缺键 = **开**（默认开）
    ///
    /// 用户要的就是通知，不能因为手改坏了文件就静默不通知。显式 `false` 才关。
    /// 判据同 `web_search` 的「默认开」：缺省状态是用户从没表态，不是用户选了关。
    ///
    /// ## ⚠️ `rename` 不能省 + 宽进反序列化
    ///
    /// 落盘是 camelCase（`notifyOnDone`）。漏了 `rename` 就是「写进去永远读不回来」——
    /// 跟 `submitMode` 那条实测踩过的坑同型。用 [`de_opt_bool_lenient`] 而不是裸 `Option<bool>`：
    /// 一个字段类型不对不该让**整份** `load` 失败、连累用户其它设置。
    #[serde(
        default,
        rename = "notifyOnDone",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_opt_bool_lenient"
    )]
    pub notify_on_done: Option<bool>,

    /// ⭐ **工作签名**（2026-12-26，煊定）—— 用户自己写的一句话（「生病难受中」）。
    ///
    /// # ⚠️ 它跟在场状态（`user_presence`）是两根轴，别混
    ///
    /// | | 在场状态 | 工作签名 |
    /// |---|---|---|
    /// | 从哪来 | **推断**（idle 超时 / 窗口可见性）+ 手动开关 | 用户**自己写**的一句话 |
    /// | 回答 | 「人还在电脑前吗」 | 「这个人现在是什么状态」 |
    /// | 注入给 agent | `user_presence`（只在 away 时） | `user_signature`（非空就注入） |
    ///
    /// ⇒ 设签名**不改**在场状态，切在场/离开**不清**签名。两件事互不碰。
    ///
    /// ## 值
    ///
    /// 归一后的一行文本（[`normalize_work_signature`]）：首尾空白去掉、所有空白压成一个空格、
    /// 截到 [`WORK_SIGNATURE_MAX_CHARS`] 字。`None` = 没设 / 被清掉。
    ///
    /// ⚠️ 落盘是 camelCase（`workSignature`）—— 漏了 `rename` 就是「写进去了永远读不回来」
    /// （跟 `submitMode` 那条实测踩过的坑同型）。
    /// ⚠️ 写入只有一个入口：壳侧的 `set_work_signature` IPC（前端不许自己拼整份再 `writePreferences`）。
    #[serde(
        default,
        rename = "workSignature",
        skip_serializing_if = "Option::is_none"
    )]
    pub work_signature: Option<String>,

    /// ⭐ **工作签名的备选列表** —— 用户可以在弹窗里自己加减的那一列。
    ///
    /// | 值 | 意思 |
    /// |---|---|
    /// | `None`（缺键） | 用户**没编辑过** ⇒ 界面用内置的六条默认（企微那套） |
    /// | `Some(list)` | 用户编辑过的**完整**列表（**可以是空** —— 用户有权删光） |
    ///
    /// ⚠️ `None` 和 `Some(vec![])` **不是一回事**：前者 = 用默认值，后者 = 「我就要空」。
    /// 跟 `avatarAnim` 的 undefined 判据同型（「没表态」≠「表态了不要」）。
    ///
    /// 每项都是归一后的一行文本（[`normalize_work_signature_presets`]：去空、去重、限条数）。
    /// ⚠️ 落盘是 camelCase（`workSignaturePresets`）。
    #[serde(
        default,
        rename = "workSignaturePresets",
        skip_serializing_if = "Option::is_none"
    )]
    pub work_signature_presets: Option<Vec<String>>,

    /// 本模块不认识的字段 —— 原样保留，写回时带出去。
    ///
    /// ⚠️ 这是「向前兼容」的关键：新版本加的偏好，旧版本不会静默删掉。
    #[serde(flatten)]
    pub unknown: BTreeMap<String, serde_json::Value>,
}

/// 宽进地读 `mcpAttachTtlSecs`：**垃圾值归 `None`，不报错**（#1135）。
///
/// ## 为什么不能直接 `Option<u64>`
///
/// `Preferences` 是**整份**一次性反序列化的。一个字段类型不对（手改错了、
/// 旧版本写过、前端传了字符串），serde 会直接失败 ⇒ `load` 返回 `Err` ⇒
/// **用户的所有设置一起读不回来**（不只是这一个）。
///
/// 而本仓对值类偏好的既有判据是「垃圾值归默认」（`normalize_submit_mode` /
/// `normalize_language`）。这里没有字符串归一那一步，所以把宽进放在反序列化。
///
/// ## 接受什么
///
/// | JSON | 结果 |
/// |---|---|
/// | `7200` | `Some(7200)` |
/// | 缺失 / `null` | `None` |
/// | `"7200"`（字符串）/ 负数 / 小数 / 对象 | `None` |
///
/// ⚠️ **不把 `"7200"` 当 7200**：那是在猜用户意图。`None` = 永久 =
/// 默认值，猜错了后果最小（跟「没设」同效）。
fn de_ttl_secs_lenient<'de, D>(d: D) -> Result<Option<u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<serde_json::Value>::deserialize(d)?;
    Ok(match raw {
        Some(serde_json::Value::Number(n)) => n.as_u64(),
        _ => None,
    })
}

/// 宽进地读 `desktopActivityTtlSecs`：**不在五档里的一律归 `None`**（= 缺省 30），不报错（#1688）。
///
/// 判据同 [`de_ttl_secs_lenient`]：整份文件一次性反序列化，一个字段坏掉会连累所有设置。
/// ⚠️ 不把 `"10"`（字符串）/ 负数 / 小数猜成档位 —— 那是在猜用户意图。
fn de_desktop_activity_ttl_lenient<'de, D>(d: D) -> Result<Option<u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<serde_json::Value>::deserialize(d)?;
    Ok(match raw {
        Some(serde_json::Value::Number(n)) => n
            .as_u64()
            .filter(|v| crate::desktop_activity::TTL_OPTIONS.contains(v)),
        _ => None,
    })
}

/// 宽进地读 `workbenchOpen`：**非 bool 归 `None`（= 默认收起），不报错**（#1291）。
///
/// ## 为什么不能直接 `Option<bool>`
///
/// 同 [`de_ttl_secs_lenient`] 的理由：`Preferences` 是**整份**一次性反序列化的。
/// 用户手改写成 `"true"`（字符串）或 `1`，裸 `Option<bool>` 会直接报错
/// ⇒ `load` 返回 `Err` ⇒ **所有设置一起读不回来**。
///
/// ⚠️ **不把 `"true"` / `1` 猜成 `true`**：那是在猜用户意图，而猜错时
/// 用户感觉是「我没动它，它自己变了」。归 `None` = 默认收起，后果最小。
fn de_opt_bool_lenient<'de, D>(d: D) -> Result<Option<bool>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<serde_json::Value>::deserialize(d)?;
    Ok(match raw {
        Some(serde_json::Value::Bool(b)) => Some(b),
        _ => None,
    })
}

/// 校验并规范化 submitMode。
///
/// 判据：**垃圾值归 `None`（= 用默认），不报错** ——
/// 设置文件可能被手改、被旧版本写过。一个坏字符串不该让输入框打不出字。
/// （同前端的 `parseSubmitMode`）
pub fn normalize_submit_mode(raw: &str) -> Option<String> {
    let v = raw.trim();
    if SUBMIT_MODES.contains(&v) {
        Some(v.to_string())
    } else {
        None
    }
}

/// 校验并规范化 `language`。
///
/// 判据（同 [`normalize_submit_mode`]）：**垃圾值归 `None`（= 用默认），不报错** ——
/// 文件可能被手改、被旧版本写过。一个坏字符串不该让界面语言变成未知状态。
///
/// ## ⚠️ 这里**不做**「支持语言白名单」
///
/// 白名单会把「支持哪些语言」这个事实复制进 Rust —— 跟前端 `i18n` 的 `TABLES`
/// 变成两个真相源。加第三种语言时忘改 Rust，会让用户的选择被**静默吞成 `None`**
/// （表现：设了日文，重启变回跟随系统），而且没有任何报错。
///
/// 所以只校验**形态**（BCP-47 的结构），不认识的语言照原样存 ——
/// 感知侧报事实（「这台机器的语言是 ja」），认不认识由看到它的 agent 自己决定。
///
/// ⚠️ 合法值**保真**：`"zh-Hans-CN"` 原样返回，不裁成 `"zh"` ——
/// 将来真要区分 `zh-Hans` / `zh-Hant` 时，信息不该在存这一步就丢掉。
pub fn normalize_language(raw: &str) -> Option<String> {
    let v = raw.trim();
    if v.is_empty() {
        return None;
    }
    if v == LANGUAGE_SYSTEM {
        return Some(LANGUAGE_SYSTEM.to_string());
    }

    // BCP-47 形态：基语言 2~3 位小写字母，后续每段 1~8 位字母数字，`-` 分隔。
    // 手写而不是引 regex：这条判断只此一处，多一个依赖不值。
    let mut parts = v.split('-');
    let base = parts.next()?;
    if !base.bytes().all(|b| b.is_ascii_lowercase()) || !(2..=3).contains(&base.len()) {
        return None;
    }
    for p in parts {
        if p.is_empty() || p.len() > 8 || !p.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
    }
    Some(v.to_string())
}

/// 归一一条工作签名：**一行 + 截到上限**。空 ⇒ `None`（= 没设）。
///
/// ⚠️ 空白（含换行 / tab）必须压成一个空格 —— 签名会被塞进感知的 `user_signature: <值>` 一行里。
/// 里面留一个换行，HUD 的行结构就破了（同 `sanitize_for_hud` 那条理由）。
///
/// 超长**截断**而不是拒：签名是「一行话」，截断后用户一眼能看出短了（前端还有 maxlength 先拦一道）。
pub fn normalize_work_signature(raw: &str) -> Option<String> {
    let one_line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.is_empty() {
        return None;
    }
    let capped: String = one_line.chars().take(WORK_SIGNATURE_MAX_CHARS).collect();
    Some(capped.trim_end().to_string())
}

/// 归一「备选签名列表」：**逐条走 [`normalize_work_signature`]、去空、去重（保序）、限条数**。
///
/// 去重的口径是**归一后的文本**（`" 在忙 "` 和 `"在忙"` 是同一条）。
pub fn normalize_work_signature_presets(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in list {
        let Some(item) = normalize_work_signature(raw) else {
            continue;
        };
        if out.contains(&item) {
            continue;
        }
        out.push(item);
        if out.len() >= WORK_SIGNATURE_PRESETS_MAX {
            break;
        }
    }
    out
}

/// `preferences.json` 的完整路径。
pub fn path(root: &Path) -> PathBuf {
    root.join(FILE_NAME)
}

/// 读偏好。`Ok(None)` = 文件不存在 / 空 ⇒ 全用默认。
pub fn load(root: &Path) -> Result<Option<Preferences>, String> {
    prefs::load_json(&path(root))
}

/// 写偏好（原子写）。
pub fn save(root: &Path, prefs_value: &Preferences) -> Result<(), String> {
    prefs::save_json(&path(root), prefs_value)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的临时根目录 —— **每次调用都是全新且唯一的一个**，`TempDir` drop 时自动删。
    ///
    /// ⚠️ **为什么这个 `tag` 现在只是「标签」而不是「唯一性来源」**（#319）：
    /// 改之前格式串是 `legion-prefs-test-{tag}-{pid}`，唯一性**全靠人起不重名的 tag** ——
    /// 而本文件和 `prefs.rs` 的格式串一字不差，tag 又有
    /// `missing` / `roundtrip` / `broken` 三个重名 ⇒ 并行跑时互相 `remove_dir_all`，
    /// 实测 `cargo test -p legion-core --lib` 三次有两次红。
    ///
    /// 现在唯一性由 `TempDir` 的**随机后缀**保证（结构保证），tag 只留下做可读性 ——
    /// 将来有人新加测试又起了重名的 tag，**也不会再撞**。
    ///
    /// 顺带：`remove_dir_all` 那一步本来就没意义（目录是 `create_dir_all` 刚建的），
    /// 却制造了一个「删完到再用之间」可以被别人踩的时间窗口 —— 现在整段消失。
    fn tmp_root(tag: &str) -> tempfile::TempDir {
        // ⚠️ 不要写成 `&format!(…)` —— clippy 的 `needless_borrows_for_generic_args`
        //    会报（`with_prefix` 收 `impl AsRef<Path>`，`String` 直接就能用）。
        tempfile::TempDir::with_prefix(format!("legion-prefs-{tag}-")).expect("建测试目录")
    }

    #[test]
    fn 没有文件时返回_none() {
        assert_eq!(load(tmp_root("missing").path()), Ok(None));
    }

    #[test]
    fn submit_mode_往返() {
        let dir = tmp_root("roundtrip");
        let root = dir.path();
        let p = Preferences {
            submit_mode: Some("double-enter".into()),
            ..Default::default()
        };
        save(root, &p).unwrap();
        assert_eq!(
            load(root).unwrap().unwrap().submit_mode.as_deref(),
            Some("double-enter")
        );
    }

    #[test]
    fn 四档全部合法() {
        for m in SUBMIT_MODES {
            assert_eq!(normalize_submit_mode(m).as_deref(), Some(m));
        }
    }

    #[test]
    fn 垃圾值归_none_不报错() {
        // 存储可能被手改 / 被旧版本写过 / 被别的分支污染
        assert_eq!(normalize_submit_mode("nonsense"), None);
        assert_eq!(normalize_submit_mode(""), None);
        assert_eq!(
            normalize_submit_mode("Send"),
            None,
            "大小写敏感 —— 档位是内部标识不是文案"
        );
    }

    #[test]
    fn 首尾空白会被裁掉() {
        assert_eq!(normalize_submit_mode("  send  ").as_deref(), Some("send"));
    }

    // ═══════════════════ language（#859） ═══════════════════

    /// 三态往返 —— **`"system"` 必须能原样存回来**。
    ///
    /// ⚠️ 这条盯的是那个设计决定：不能用「字段没值」表达「跟随系统」。
    /// 一旦谁把 `LANGUAGE_SYSTEM` 那条分支拆了（以为字段缺失就够了），
    /// 这里就红 —— 「跟随系统」存进去会变成 `None`。
    #[test]
    fn language_三态往返() {
        let dir = tmp_root("lang-roundtrip");
        let root = dir.path();
        for want in ["system", "zh", "en"] {
            save(
                root,
                &Preferences {
                    language: normalize_language(want),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                load(root).unwrap().unwrap().language.as_deref(),
                Some(want),
                "「{want}」没存住 —— 三态是三个状态，不是「有值 / 没值」"
            );
        }
    }

    /// 垃圾值归 `None`，不报错。
    #[test]
    fn language_垃圾值归_none() {
        for bad in [
            "", "   ", "NONSENSE", "ZH", "zh_Hans", "z", "zh-", "-zh", "中文",
        ] {
            assert_eq!(normalize_language(bad), None, "垃圾值「{bad}」应该归 None");
        }
    }

    /// 合法值**保真**，不裁成基语言。
    #[test]
    fn language_完整标签保真() {
        assert_eq!(
            normalize_language("zh-Hans-CN").as_deref(),
            Some("zh-Hans-CN"),
            "不裁成 zh —— 将来区分 Hans/Hant 时，信息不该在存这一步就丢"
        );
    }

    /// **不做白名单**：Rust 不认识的语言也要存得下。
    ///
    /// ⚠️ 这条防的是「在 Rust 再写一份支持语言列表」。那样加第三种语言时
    /// 忘改 Rust，用户的选择会被静默吞成 `None`（设了日文，重启变回跟随系统）。
    #[test]
    fn language_不做白名单_不认识的也存得下() {
        assert_eq!(normalize_language("ja").as_deref(), Some("ja"));
    }

    /// `language` 是自己的字段，不能漏进 `unknown`（`#[serde(flatten)]` 吃错东西）。
    #[test]
    fn language_不被当成未知字段() {
        let dir = tmp_root("lang-unknown");
        let root = dir.path();
        std::fs::write(path(root), r#"{"language":"en","other":1}"#).unwrap();
        let p = load(root).unwrap().unwrap();
        assert_eq!(p.language.as_deref(), Some("en"));
        assert_eq!(p.unknown.len(), 1, "language 不该漏进 unknown");
        assert!(p.unknown.contains_key("other"));
    }

    #[test]
    fn 未知字段必须原样保留_否则版本回滚会丢设置() {
        let dir = tmp_root("unknown");
        let root = dir.path();
        // 模拟「新版本写了一个本模块不认识的偏好」
        std::fs::write(
            path(root),
            r#"{"submitMode":"send","futurePref":"whatever","nested":{"a":1}}"#,
        )
        .unwrap();

        let mut p = load(root).unwrap().unwrap();
        assert_eq!(p.submit_mode.as_deref(), Some("send"));
        assert_eq!(p.unknown.len(), 2, "未知字段要留下来");

        // 写回 —— 未知字段必须还在
        p.submit_mode = Some("newline".into());
        save(root, &p).unwrap();

        let text = std::fs::read_to_string(path(root)).unwrap();
        assert!(
            text.contains("futurePref"),
            "写回时把未知字段弄丢了 = 用户设置被静默删除"
        );
        assert!(text.contains("nested"));
        assert!(text.contains("newline"));
    }

    #[test]
    fn 缺字段时用默认_而不是报错() {
        let dir = tmp_root("missing-field");
        let root = dir.path();
        std::fs::write(path(root), r#"{"futurePref":1}"#).unwrap();
        let p = load(root).unwrap().unwrap();
        assert_eq!(p.submit_mode, None, "没有 submitMode ⇒ None ⇒ 前端用默认");
    }

    #[test]
    fn 坏_json_如实报错() {
        let dir = tmp_root("broken");
        let root = dir.path();
        std::fs::write(path(root), "{ bad").unwrap();
        assert!(load(root).is_err());
    }

    #[test]
    fn 跟_hotkeys_是两个文件_互不覆盖() {
        let dir = tmp_root("separate");
        let root = dir.path();
        // hotkeys 自己的文件
        let mut hk = std::collections::BTreeMap::new();
        hk.insert("chat.abort".to_string(), Some("Mod+.".to_string()));
        crate::hotkeys::save(root, &hk).unwrap();

        // preferences 自己的文件
        save(
            root,
            &Preferences {
                submit_mode: Some("send".into()),
                ..Default::default()
            },
        )
        .unwrap();

        assert!(root.join("hotkeys.json").exists());
        assert!(root.join(FILE_NAME).exists());
        // 两个都能读回来
        assert!(crate::hotkeys::load(root).unwrap().is_some());
        assert!(load(root).unwrap().is_some());
    }

    // ── 两个付费能力的开关（#855 webSearch / #867 dataPro）──────────

    /// ⚠️ 落盘名必须是 **camelCase `dataPro`**。
    ///
    /// 这条看着像在验一个注解，但漏了 `rename` 的表现是**静默的**：前端写
    /// `dataPro` ⇒ 反序列化对不上 ⇒ 永远是 `None` ⇒ 开关永远关。
    /// 用户点开 ─ 重启 ─ 又关，而磁盘里确实存着那个键。
    /// （`submitMode` 就是这样“活了半年”的，这条不让同一类事再来一次。）
    #[test]
    fn datapro_落盘名是_camel_case_且能读回() {
        let dir = tmp_root("datapro-camel");
        let root = dir.path();

        let mut m = std::collections::BTreeMap::new();
        m.insert("t2".to_string(), true);
        m.insert("cet".to_string(), false);
        save(
            root,
            &Preferences {
                data_pro: Some(m),
                ..Default::default()
            },
        )
        .unwrap();

        let text = std::fs::read_to_string(path(root)).unwrap();
        assert!(
            text.contains("\"dataPro\""),
            "落盘必须是 dataPro（前端按这个名字读写），实际：{text}"
        );
        assert!(
            !text.contains("data_pro"),
            "不该有 snake_case 的残留：{text}"
        );

        let p = load(root).unwrap().unwrap();
        let m = p.data_pro.expect("能存就必须能读回来");
        assert_eq!(m.get("t2"), Some(&true));
        assert_eq!(m.get("cet"), Some(&false));
    }

    /// ⭐⭐ **写 A 不抹 B** —— 这条是本单最可能踩的坑（#867 §4.3）。
    ///
    /// `writePreferences` 是**整份覆盖**。前端第二个 store 如果漏了 `...current`，
    /// 写一次 `dataPro` 就会把 `webSearch` 整块抹掉，而用户会以为联网一直开着。
    ///
    /// 这里从 Rust 侧钉住“两个平级键能共存”这一半（前端那一半在
    /// `agent-flag.test.ts` 里验写路径）。两个键互相独立、不互为 unknown。
    #[test]
    fn 两个能力开关平级共存_互不覆盖() {
        let dir = tmp_root("two-caps");
        let root = dir.path();
        std::fs::write(
            path(root),
            r#"{"webSearch":{"t2":true},"dataPro":{"t2":true},"submitMode":"send"}"#,
        )
        .unwrap();

        let p = load(root).unwrap().unwrap();
        assert_eq!(p.web_search.as_ref().unwrap().get("t2"), Some(&true));
        assert_eq!(p.data_pro.as_ref().unwrap().get("t2"), Some(&true));
        assert!(
            p.unknown.is_empty(),
            "两个都是已命名字段，不该漏进 unknown：{:?}",
            p.unknown
        );

        // 只改 dataPro，再写回 —— webSearch 必须原样
        let mut p = p;
        p.data_pro.as_mut().unwrap().insert("cet".into(), true);
        save(root, &p).unwrap();

        let text = std::fs::read_to_string(path(root)).unwrap();
        assert!(
            text.contains("webSearch") && text.contains("\"t2\": true"),
            "写 dataPro 时把 webSearch 弄丢了：{text}"
        );
        assert!(text.contains("submitMode"), "别的偏好也不能丢：{text}");
    }

    /// 老用户的文件里没有 `dataPro` ⇒ `None`（= 没开过），不是报错、也不是空 map。
    #[test]
    fn 没配过_datapro_就是_none_不是空表() {
        let dir = tmp_root("no-datapro");
        let root = dir.path();
        std::fs::write(path(root), r#"{"webSearch":{"t2":true}}"#).unwrap();

        let p = load(root).unwrap().unwrap();
        assert!(
            p.data_pro.is_none(),
            "缺键 ⇒ None（区分「没动过」和「动过但都关」）"
        );
    }

    // ═══════════ #1688：电脑操控活跃检测阈值 ═══════════

    /// 落盘名必须是 `desktopActivityTtlSecs`，读得回来；缺键 ⇒ `None`（= 缺省 30）。
    #[test]
    fn 桌面活跃阈值_落盘名是_camel_case_且能读回() {
        let dir = tmp_root("desktop-activity-ttl");
        let root = dir.path();

        let p = Preferences {
            desktop_activity_ttl_secs: Some(20),
            ..Default::default()
        };
        save(root, &p).unwrap();

        let text = std::fs::read_to_string(path(root)).unwrap();
        assert!(
            text.contains("\"desktopActivityTtlSecs\"") && text.contains("20"),
            "落盘名错了：{text}"
        );
        assert!(
            !text.contains("desktop_activity_ttl_secs"),
            "落盘漏成 snake_case：{text}"
        );

        let back = load(root).unwrap().unwrap();
        assert_eq!(back.desktop_activity_ttl_secs, Some(20));
    }

    /// 垃圾值 **宽进**：不在五档里的归 `None`（缺省 30），而且**不拖垮其它设置**。
    #[test]
    fn 桌面活跃阈值_垃圾值归缺省不报错() {
        let dir = tmp_root("desktop-activity-ttl-junk");
        let root = dir.path();
        for junk in ["7", "\"10\"", "-5", "1.5", "999", "null", "{}"] {
            std::fs::write(
                path(root),
                format!(r#"{{"desktopActivityTtlSecs":{junk},"submitMode":"send"}}"#),
            )
            .unwrap();
            let p = load(root).unwrap().unwrap();
            assert_eq!(
                p.desktop_activity_ttl_secs, None,
                "垃圾值 {junk} ⇒ None（缺省 30）"
            );
            assert_eq!(
                p.submit_mode.as_deref(),
                Some("send"),
                "别的设置照常读得回来"
            );
        }
    }

    /// 五档全部合法（跟 `desktop_activity::TTL_OPTIONS` 是对表）。
    #[test]
    fn 桌面活跃阈值_五档全合法() {
        for s in crate::desktop_activity::TTL_OPTIONS {
            let dir = tmp_root(&format!("desktop-activity-ok-{s}"));
            let root = dir.path();
            std::fs::write(path(root), format!(r#"{{"desktopActivityTtlSecs":{s}}}"#)).unwrap();
            assert_eq!(
                load(root).unwrap().unwrap().desktop_activity_ttl_secs,
                Some(s)
            );
        }
    }

    // ═══════════ #1135：MCP attach TTL ═══════════

    /// 落盘名必须是 `mcpAttachTtlSecs`，而且**读得回来**。
    ///
    /// ⚠️ 这条测的是「`rename` 在不在」—— 漏了它文件里就是 `mcp_attach_ttl_secs`，
    /// 而 `default` 会让读回来永远是 `None`（`submitMode` 那条实测踩过同型的坑）。
    #[test]
    fn mcp_ttl_落盘名是_camel_case_且能读回() {
        let dir = tmp_root("mcp-ttl");
        let root = dir.path();

        let p = Preferences {
            mcp_attach_ttl_secs: Some(7200),
            ..Default::default()
        };
        save(root, &p).unwrap();

        let text = std::fs::read_to_string(path(root)).unwrap();
        assert!(
            text.contains("\"mcpAttachTtlSecs\"") && text.contains("7200"),
            "落盘名错了（读回来会永远是 None）：{text}"
        );
        assert!(
            !text.contains("mcp_attach_ttl_secs"),
            "落盘漏成 snake_case 了：{text}"
        );

        let back = load(root).unwrap().unwrap();
        assert_eq!(back.mcp_attach_ttl_secs, Some(7200), "写进去要读得回来");
    }

    /// 没这个键（老文件 / 新装）⇒ `None` = 永久不摘。
    #[test]
    fn 没配过_mcp_ttl_就是_none_即永久() {
        let dir = tmp_root("mcp-ttl-missing");
        let root = dir.path();
        std::fs::write(path(root), r#"{"submitMode":"send"}"#).unwrap();

        let p = load(root).unwrap().unwrap();
        assert_eq!(p.mcp_attach_ttl_secs, None, "缺键 ⇒ 永久（默认）");
        assert_eq!(p.submit_mode.as_deref(), Some("send"), "别的设置照常");
    }

    /// ⭐ 垃圾值归 `None`，**且不能让整份文件读不出来**（#1135 判据 5）。
    ///
    /// ## 为什么要单独一条
    ///
    /// `Preferences` 是整份一次性反序列化的。如果这个字段是裸 `Option<u64>`，
    /// 一个 `"abc"` 会让 `load` 直接 `Err` ⇒ **用户的其余设置一起消失**。
    /// 这条同时断言「归 None」和「别的不丢」，两个都要，少一个就是另一种事故。
    #[test]
    fn mcp_ttl_垃圾值归_none_且不拖累别的设置() {
        for bad in [r#""abc""#, r#""7200""#, "-1", "1.5", "{}", "[1]"] {
            let dir = tmp_root("mcp-ttl-bad");
            let root = dir.path();
            std::fs::write(
                path(root),
                format!(r#"{{"submitMode":"send","mcpAttachTtlSecs":{bad}}}"#),
            )
            .unwrap();

            let p = load(root)
                .unwrap_or_else(|e| panic!("垃圾值 {bad} 不该让整份文件读不出来：{e}"))
                .unwrap();
            assert_eq!(
                p.mcp_attach_ttl_secs, None,
                "垃圾值 {bad} 该归 None（= 永久 = 默认）"
            );
            assert_eq!(
                p.submit_mode.as_deref(),
                Some("send"),
                "垃圾值 {bad} 把别的设置拖没了 —— 那比这一个字段读不出来更贵"
            );
        }
    }

    // ═══════════ #1678 C2：消息附件保留天数（`mailAttachKeepDays`）═══════════

    /// 落盘名必须是 `mailAttachKeepDays`，而且**读得回来**（判据 5）。
    ///
    /// ⚠️ 漏了 `rename` 文件里就是 `mail_attach_keep_days`，而 `default` 会让读回来
    /// 永远是 `None` ⇒ 「用户改了档位，重启又是 30 天」，**不报错**。
    #[test]
    fn mail_keep_days_落盘名是_camel_case_且能读回() {
        let dir = tmp_root("mail-keep-days");
        let root = dir.path();

        let p = Preferences {
            mail_attach_keep_days: Some(90),
            ..Default::default()
        };
        save(root, &p).unwrap();

        let text = std::fs::read_to_string(path(root)).unwrap();
        assert!(
            text.contains("\"mailAttachKeepDays\"") && text.contains("90"),
            "落盘名错了（读回来会永远是 None ⇒ 永远 30 天）：{text}"
        );
        assert!(
            !text.contains("mail_attach_keep_days"),
            "落盘漏成 snake_case 了：{text}"
        );

        let back = load(root).unwrap().unwrap();
        assert_eq!(back.mail_attach_keep_days, Some(90), "写进去要读得回来");
    }

    /// ⚠️ `0` 是**有语义的真值**（永不清理），不是「没设」—— 写进去读回来必须还是 `Some(0)`。
    #[test]
    fn mail_keep_days_的_0_读回来还是_0() {
        let dir = tmp_root("mail-keep-days-zero");
        let root = dir.path();

        let p = Preferences {
            mail_attach_keep_days: Some(0),
            ..Default::default()
        };
        save(root, &p).unwrap();

        let text = std::fs::read_to_string(path(root)).unwrap();
        assert!(
            text.contains("\"mailAttachKeepDays\""),
            "0 写了但键名不对：{text}"
        );
        // ⚠️ 不盯空格：pretty 格式是 `"mailAttachKeepDays": 0`（冒号后面一个空格）
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            v.get("mailAttachKeepDays").and_then(|x| x.as_u64()),
            Some(0),
            "0 被写成了别的东西（或干脆没写）：{text}"
        );
        let back = load(root).unwrap().unwrap();
        assert_eq!(
            back.mail_attach_keep_days,
            Some(0),
            "0 读回来变成了 {back:?}"
        );
    }

    /// 没设过 ⇒ 盘上**不写这个键**（`skip_serializing_if = "Option::is_none"` 那条）。
    ///
    /// ⚠️ 漏了它就会写成 `"mailAttachKeepDays": null` —— 跟「没设过」同义但多一个键，
    /// 下一个人读盘分不清「写了 null」和「没写」。
    #[test]
    fn mail_keep_days_没设过就不写这个键() {
        let dir = tmp_root("mail-keep-days-absent");
        let root = dir.path();
        let p = Preferences {
            submit_mode: Some("send".to_string()),
            ..Default::default()
        };
        save(root, &p).unwrap();

        let text = std::fs::read_to_string(path(root)).unwrap();
        assert!(
            !text.contains("mailAttachKeepDays"),
            "没设过也写了这个键（`skip_serializing_if` 漏了？）：{text}"
        );
    }

    /// ⭐ **右栏开合偏好**：落盘名是 `workbenchOpen`（camelCase），读写往返不丢（#1291）。
    ///
    /// ⚠️ 这条测的同样是「`rename` 在不在」—— 漏了它文件里就是 `workbench_open`，
    /// 而 `default` 会让前端读回来永远是 `undefined`（= 收起），
    /// 表现是「用户点了展开、重启又是收起」，**不报错**。
    #[test]
    fn workbench_open_落盘名是_camel_case_且能读回() {
        let dir = tmp_root("wb-open");
        let root = dir.path();

        let p = Preferences {
            workbench_open: Some(true),
            ..Default::default()
        };
        save(root, &p).unwrap();

        let text = std::fs::read_to_string(path(root)).unwrap();
        assert!(
            text.contains("\"workbenchOpen\"") && text.contains("true"),
            "落盘名错了（前端读回来会永远是 undefined = 收起）：{text}"
        );
        assert!(
            !text.contains("workbench_open"),
            "落盘漏成 snake_case 了：{text}"
        );

        let back = load(root).unwrap().unwrap();
        assert_eq!(back.workbench_open, Some(true), "写进去要读得回来");

        // 反向也跑一格：`false` 不能被 `skip_serializing_if` 当成「没设过」吞掉。
        let p = Preferences {
            workbench_open: Some(false),
            ..Default::default()
        };
        save(root, &p).unwrap();
        let back = load(root).unwrap().unwrap();
        assert_eq!(
            back.workbench_open,
            Some(false),
            "`false` 必须能存住 —— 存成 None 的话，用户「我不要展开」这个选择就丢了"
        );
    }

    /// 没这个键（老文件 / 新装）⇒ `None` = 默认收起（#1291）。
    #[test]
    fn 没配过_workbench_open_就是_none_即默认收起() {
        let dir = tmp_root("wb-open-missing");
        let root = dir.path();
        std::fs::write(path(root), r#"{"submitMode":"send"}"#).unwrap();

        let p = load(root).unwrap().unwrap();
        assert_eq!(p.workbench_open, None, "缺键 ⇒ None ⇒ 前端用默认（收起）");
        assert_eq!(p.submit_mode.as_deref(), Some("send"), "别的设置照常");
    }

    /// 垃圾值归 `None`，**且不能让整份文件读不出来**（同 #1135 那条判据）。
    ///
    /// `"true"` / `1` 故意**不猜成 `true`**：猜错时用户感觉是「我没动它，它自己变了」。
    #[test]
    fn workbench_open_垃圾值归_none_且不拖累别的设置() {
        for bad in [r#""true""#, r#""false""#, "1", "0", "null", "{}", "[true]"] {
            let dir = tmp_root("wb-open-bad");
            let root = dir.path();
            std::fs::write(
                path(root),
                format!(r#"{{"submitMode":"send","workbenchOpen":{bad}}}"#),
            )
            .unwrap();

            let p = load(root)
                .unwrap_or_else(|e| panic!("垃圾值 {bad} 不该让整份文件读不出来：{e}"))
                .unwrap();
            assert_eq!(
                p.workbench_open, None,
                "垃圾值 {bad} 该归 None（= 默认收起）—— 不猜用户意图"
            );
            assert_eq!(
                p.submit_mode.as_deref(),
                Some("send"),
                "垃圾值 {bad} 把别的设置拖没了"
            );
        }
    }

    // ═══════════════════ 工作签名（2026-12-26） ═══════════════════

    /// `workSignature` / `workSignaturePresets` 的落盘名是 camelCase，且读写往返不丢。
    #[test]
    fn 工作签名_落盘名是_camel_case_且能读回() {
        let dir = tmp_root("work-signature");
        let root = dir.path();

        let p = Preferences {
            work_signature: Some("生病难受中".into()),
            work_signature_presets: Some(vec!["开会中".into(), "出差中".into()]),
            ..Default::default()
        };
        save(root, &p).unwrap();

        let text = std::fs::read_to_string(path(root)).unwrap();
        assert!(
            text.contains("\"workSignature\"") && text.contains("\"workSignaturePresets\""),
            "落盘名错了（前端读回来永远是 undefined）：{text}"
        );
        assert!(
            !text.contains("work_signature"),
            "落盘漏成 snake_case 了：{text}"
        );

        let back = load(root).unwrap().unwrap();
        assert_eq!(back.work_signature.as_deref(), Some("生病难受中"));
        assert_eq!(
            back.work_signature_presets,
            Some(vec!["开会中".to_string(), "出差中".to_string()])
        );
    }

    /// `None`（没编辑过 ⇒ 用内置默认）≠ `Some(vec![])`（用户把列表删光了）。
    #[test]
    fn 工作签名备选_空列表不等于没编辑过() {
        let dir = tmp_root("work-signature-empty-presets");
        let root = dir.path();
        let p = Preferences {
            work_signature_presets: Some(vec![]),
            ..Default::default()
        };
        save(root, &p).unwrap();
        let back = load(root).unwrap().unwrap();
        assert_eq!(
            back.work_signature_presets,
            Some(vec![]),
            "空列表要能存住 —— 存成 None 就会悄悄变回内置默认"
        );
    }

    /// 归一：去首尾空白 + 空白压成一个空格（含换行）+ 超长截断 + 空 ⇒ None。
    #[test]
    fn 工作签名_归一_压行去空截断() {
        assert_eq!(normalize_work_signature(""), None);
        assert_eq!(normalize_work_signature("   \n\t "), None);
        assert_eq!(
            normalize_work_signature("  我去吃饭了\n有事微信call我  ").as_deref(),
            Some("我去吃饭了 有事微信call我"),
            "换行必须压成空格 —— 不然 HUD 的行结构破了"
        );
        let long = "一".repeat(WORK_SIGNATURE_MAX_CHARS + 10);
        let got = normalize_work_signature(&long).unwrap();
        assert_eq!(got.chars().count(), WORK_SIGNATURE_MAX_CHARS);
    }

    /// 备选列表：逐条归一、去空、去重（保序）、限条数。
    #[test]
    fn 备选列表_去空去重保序限条() {
        let raw = vec![
            "  在忙 ".to_string(),
            "".to_string(),
            "在忙".to_string(),
            "出差中".to_string(),
            "   ".to_string(),
        ];
        assert_eq!(
            normalize_work_signature_presets(&raw),
            vec!["在忙", "出差中"]
        );

        let many: Vec<String> = (0..WORK_SIGNATURE_PRESETS_MAX + 5)
            .map(|i| format!("备选{i}"))
            .collect();
        assert_eq!(
            normalize_work_signature_presets(&many).len(),
            WORK_SIGNATURE_PRESETS_MAX
        );
    }
}
