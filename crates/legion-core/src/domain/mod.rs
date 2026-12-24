//! 领域类型 —— **纯数据，无 IO，无框架**。
//!
//! 判据：这里的东西 `cargo test` 能测，`serde` 能序列化跨 IPC，**不认识 Tauri / 文件系统**。
//!
//! | 模块 | 是什么 |
//! |---|---|
//! | 本文件 | 住户（`AgentProfile`） |
//! | [`account`] | 账户（用户的账号：余额 / 用量 / 设备） |
//! | [`agent`] | agent 契约（`AgentSpec` / `ToolDescriptor` / 事件 / 回复） |
//! | [`capability`] | 权限（`ToolPolicy` / `ToolRef` / `Decision`） |
//! | [`fs_tools`] | 文件系统三件套（`read` / `write` / `bash`）的声明 |
//! | [`toolset`] | 平台工具集（legion 自己给 agent 的能力，非 MCP） |
//! | [`mcp`] | MCP / 工作台（**真连接、要 spawn 进程**那一路） |
//! | [`input`] | 投给 agent 的一条输入（**「谁说的」**：#292 / #276） |
//! | [`level`] | ⭐ **等级曲线**（记忆条数 → Lv / 经验条）—— #443 开、#528 搬进 core |
//! | [`scope`] | ⭐ **作用域**（客厅 / 私人房间）—— mcp 与 secrets 的共享内核（#444） |

pub mod account;
pub mod agent;
pub mod agent_tools;
pub mod asr_tools;
pub mod board;
pub mod board_tools;
pub mod browser_tools;
pub mod browser_tools_ex;
pub mod capability;
pub mod chat;
pub mod datapro_tools;
pub mod desktop_tools;
pub mod fetch_tools;
pub mod fs_tools;
pub mod input;
pub mod level;
pub mod mcp;
pub mod mcp_tools;
pub mod memory_tools;
pub mod ocr_tools;
pub mod schedule;
pub mod schedule_tools;
pub mod scope;
pub mod todo;
pub mod todo_tools;
pub mod toolset;
pub mod tts_tools;
pub mod watchdog_tools;
pub mod websearch_tools;

/// ⭐ **agent 身份**（`id` / `home` / `workspace`）—— issue #222
///
/// 从 `agent` 模块 re-export：它是**装配点最常用的那一个**类型，
/// 让调用方写 `legion_core::domain::AgentIdentity` 而不是
/// `legion_core::domain::agent::AgentIdentity`。
pub use agent::AgentIdentity;
/// ⭐ **作用域**（#444）—— 同样 re-export：它是 mcp / secrets / skill 三方共用的原语。
pub use scope::Scope;

use std::path::PathBuf;

/// 一个 **agent 的 profile**（= 一个「房间」，D8）。
///
/// ## 一个 profile = 一个 agent（1:1，煊定）
///
/// 因为 **agent 层没有"会话"概念** —— 一个 profile = 一个 agent = 永远同一个会话。
/// ⇒ **`agent id` 就是 `profile id`**，不需要两套 id。
///
/// ## ⚠️ 刻意**没有**的字段（煊：「能发现就算胜利」）
///
/// - ❌ **不解析 `config.toml`** —— 那个解析"没啥意义"。
///   房间名就是 agent 标识，**不需要另外的配置**。
/// - ❌ 暂时没有权限 / 门牌（那是"分配档"，骨架期不碰）
///
/// 将来做「配置修改 / 管理」时再加字段 —— 但那时也不难，**能找到它就信手拈来**。
///
/// ⚠️ **只实现 `PartialEq`，没有 `Eq`** —— 头像里的眼睛坐标是 `f32`，
/// 而 `f32: !Eq`（NaN ≠ NaN）。为此把坐标改成整数是可能的，但那会逼着
/// schema 为一个「比较便利」而失真（眼睛坐标本来就可以是小数）。
/// 判据：**`Eq` 是给「集合/作键」用的，不需要就不勉强**。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AgentProfile {
    /// agent 标识 —— **= profile 名 = 房间名**（D8）。
    /// （1:1 所以这三样是同一个东西，不做多套 id。）
    pub id: String,
    /// 显示名 —— 有昵称就是昵称，没有就退化成 `id`。
    pub name: String,
    /// 它这个「房间」在磁盘上的位置（隔离落点）。
    /// 用 `String` 过 IPC 更方便，这里保留 `PathBuf`：领域层不该为传输层变形。
    pub home: PathBuf,
    /// 昵称 —— 用户平时怎么叫它（**纯显示层**）。
    ///
    /// ⭐ 跟 `id` 是**两套机制**（AGENTS.md 2026-10-24）：
    /// `id` 是目录名、**已进记忆**、不能改；昵称是用户打的备注、可改、不刻入上下文。
    ///
    /// ⚠️ `None` = **用户没起昵称**（老 profile 也没有）。
    /// 不要回填成 `id` —— 那会让「没起」和「起了个跟 id 一样的」分不开。
    pub nickname: Option<String>,
    /// **入职日期** —— 这个 profile 目录的创建时间（`YYYY-MM-DD`）。
    ///
    /// ⭐ 纯显示层（工牌上那一行）。**从目录的创建时间读**，不写进 `legion.toml` ——
    /// 一个事实只存一处（磁盘本来就有这个信息，别抄一份到配置里，抄了就会不一致）。
    ///
    /// ⚠️ 拿不到创建时间（某些文件系统不支持）⇒ `None`，UI 就**不显示这一行**，
    /// **不要编一个「今天」** —— 那是编数据。
    pub joined: Option<String>,
    /// 个性底色（出生时设定，**创建后不可改**）。
    ///
    /// ⚠️ `None` = **从没设定过**（老 profile）。UI 显示「未设定」，
    /// **绝不能编一组默认值** —— 那等于平台替它决定「你是谁」。
    pub personality: Option<Personality>,
    /// 头像 —— **纯显示层，可改**（跟 `nickname` 归一类，不跟 `personality` 归一类）。
    ///
    /// ⚠️ `None` = **从没设过**（老 profile 全都没）⇒ UI 退回首字母。
    /// **不编默认头像** —— 同上，那是平台替它决定「你长什么样」。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub avatar: Option<AvatarSpec>,
    /// ⭐ **它用哪个真模型**（如 `deepseek-flash`）—— 不是逻辑名。
    ///
    /// ## ⚠️⚠️ 这段注释以前写错了（2026-11-17 改正）
    ///
    /// 原文写的是：
    ///
    /// > 存的是 `adai` 这种**逻辑名**，不是 `deepseek-flash`。
    ///
    /// **那是错的。** 看 `model_routes::load_from_profiles`：
    ///
    /// ```text
    /// map.insert(p.id.clone(), ModelPreset { model: model.clone(), .. });
    /// ```
    ///
    /// 表里的 key 是 `p.id`（逻辑名），`ModelPreset.model` 存的是**这个字段的值**——
    /// 也就是真模型名。照旧注释实现的人会塞个 agent id 进去，然后一路 404，
    /// 而报错完全看不出是我们的锅。
    ///
    /// `None` = **没单独配过** ⇒ 用平台默认模型（`available-models` 的 `default_model`）。
    /// （跟 `nickname` 一样：不编默认值，让「没配」和「配了个同名模型」分得开。）
    ///
    /// ⚠️ 它跟 `personality` 的区别：个性创建后不可改，模型**随时可改** ——
    /// 这正是 #548 要解决的「改完要重启」。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub model: Option<String>,
    /// ⭐ **这个模型属于哪个 provider**（#487）。
    ///
    /// # ⚠️ 为什么不把它并进 `model`（比如 `"dgc/gpt-4o"`）
    ///
    /// 拼成一个字符串就得**解析**它，而解析就意味着：
    ///
    /// | 问题 | 后果 |
    /// |---|---|
    /// | provider id 里能不能含 `/` | 含了就分不开 |
    /// | model 名里能不能含 `/` | ⚠️ **能** —— magpie 现在就有一堆 `opencode-go/xxx` |
    ///
    /// 实测：本机网关 93 个模型里，`deepseek-flash` / `opencode-go/qwen3.8-flash`
    /// 两种形状同时存在。拿 `/` 当分隔符只能**猜**哪个是前缀。
    ///
    /// ⇒ 两个维度就存两个字段。靠字符串拼接省一个字段，代价是两类名字互相污染。
    ///
    /// ⚠️ `None` = **用平台默认 provider**（跟 `model: None` 同理：不编默认值）。
    /// 老 profile 也没有这个字段 ⇒ 自动落到平台默认，行为不变。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub provider: Option<String>,
    /// ⭐ **思考强度**（`reasoning_effort`）—— 每 agent 一个（#612）。
    ///
    /// ## 为什么是 agent 级，不是全平台一个
    ///
    /// 同一个模型，**对话**要强一点（deepseek-flash 实测 high 档思维链中位 63 字符，
    /// 更容易出工具调用），**提炼**要弱一点（`REFINE_EFFORT` 硬编码 low，
    /// 那是 #951 事故换来的判据：继承 high 会 180s 超时 + 卡死代谢队列）。
    ///
    /// 提炼那条**不受这个字段影响** —— 它走 `REFINE_EFFORT`，连看都不看。
    ///
    /// `None` = **用平台默认**（`RouteTable.default_effort`，也就是不传这个字段，
    /// 让上游用它的默认档）。**不编一个默认档** —— 同 `model: None` 的判据。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub effort: Option<crate::local_server::model_routes::ModelEffort>,
    /// ⭐ **音色偏好**（#1510）—— 聊天消息块 TTS 用它选 `voice_id`。
    ///
    /// 两个值：`Male` → `tide`（男声）、`Female` → `stella`（女声）。
    /// 用户/agent 不面对具体音色 ID，只面对男女。音色 ID 的映射在消费层
    /// （消息块 TTS）做，存储层只存偏好。
    ///
    /// ⚠️ `None` = **没设过**（老 profile 全都如此）⇒ 消费层回落到默认女声
    /// （对齐 dgc TTS 不传 `voice_id` 时的 stella）。**存储层不编默认值**
    /// （同 `model` / `avatar` / `effort` 的纪律：让「没配」和「显式配了」分得开）。
    /// 「缺格走女声」是**消费层**的行为，不是这里回填一个 `Some(Female)`。
    ///
    /// ⚠️ 它不是 `Personality` 的字段 —— 音色是**输出外观**，不进 system prompt，
    /// 跟 `avatar` 归一类（随时可改的显示层属性），不跟四轴归一类。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub voice: Option<Voice>,
    /// ⭐ **备注标签**（issue 待填）—— 用户给伙伴贴的一句话，纯展示。
    ///
    /// ## 它是干什么的
    ///
    /// 用户自己填的备注：比如岗位、负责内容（「负责支付」「总协调」）。
    /// 显示在左侧栏伙伴名字那一行，一行放不下就省略号截断。
    ///
    /// ## ⚠️ 纯展示、**不注入上下文**
    ///
    /// 跟 `nickname` / `avatar` / `voice` 归一类（随时可改的显示层），
    /// **`system_prompt_for()` 不读这个字段** —— 它是写给人看的，不是写给 agent 的。
    /// 改它不进 system prompt，跟改昵称同一条判据。
    ///
    /// ## 字数
    ///
    /// 最多 200 个**码点**（`chars().count()`，跟标签一样按码点不按字节）。
    /// 空串归一化成 `None`（没填），不编默认备注（同 `nickname: None` 的判据）。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub note: Option<String>,
    /// ⭐ **git 提交签名用的邮箱** —— 必须是这个 agent 在 Gitea 账号上**已验证**的那个。
    ///
    /// # 它治什么
    ///
    /// 以前 `BashTool` 无条件注入 `{agent}@legion.local`。那个地址在 Gitea 上
    /// **没有任何账号认领**，于是每条提交的 `author.email` 都对不上
    /// `email_address.is_activated=1` 那一行 ⇒ 网页上显示**未关联**：
    /// 没有头像、不计入贡献图、`@` 提不到人。
    ///
    /// 2026-11-25 实测（`tckm.paxc` 账号，Gitea 1.28）：
    ///
    /// | commit email | Gitea 关联 |
    /// |---|---|
    /// | `tckm_paxc@tachikoma-homebase.tailb3b369.ts.net`（已验证） | ✅ `tckm.paxc` |
    /// | `pax@legion.local` | ❌ 未关联 |
    /// | `probe@legion.local`（加进账号但 `is_activated=0`） | ❌ 未关联 |
    ///
    /// ⇒ 判据是「**这行邮箱在 Gitea 上验过**」，不是「格式像个邮箱」。
    ///
    /// ## ⚠️ 它跟 `email`（传呼中心地址）不是一回事
    ///
    /// `legion-mail`（#817，目前只在分支 `feat/817-mail-skeleton` 上，还没进 main）
    /// 把 `<agent>@legion.local` 定义成**进程内 agent ↔ agent
    /// 的传呼地址** —— 那是内部路由，不走公网、不需要任何账号认领。
    ///
    /// 而 git 提交要的是**对外身份声明**：哪个外部账号对这行签名负责。
    /// 两个语义被同一个字符串绑住过，这个字段就是把它们拆开：
    /// **传呼继续用 `@legion.local`，git 签名走这个字段。**
    ///
    /// ## ⚠️ `None` = 没配过 ⇒ 回落 `{agent}@legion.local`
    ///
    /// 保留老行为是**故意的**：测试用 `test-agent` 这类不存在的 agent 名，
    /// 它们没有 Gitea 账号，也没有必要造一个。
    ///
    /// 代价是「没配」和「配了但配错」在行为上分不开（都落不到关联）。
    /// 所以只能靠**配置覆盖率**发现漏配 —— 查 `legion.toml` 里有没有这个键，
    /// 而不是看运行时（运行时看不出来：两种情形的提交长得一模一样）。
    ///
    /// ⚠️ 不许回填成一个「看起来对」的域名 —— 那等于平台替 agent 编身份，
    /// 同 `nickname: None` / `avatar: None` 的判据。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub git_email: Option<String>,
    /// ⭐ **凭据库里的用户名**（#848）—— 决定 `git credential` 拿谁的凭据。
    ///
    /// ## ⚠️ 不是「Gitea 登录名」
    ///
    /// 它是 `git credential` 去凭据库里**按 key 查**的那个名字，而凭据库的
    /// key 是**注册凭据时那台机器上 git 用的用户名**——两者常常相同，但
    /// 不是同一个东西。填成 Gitea 账号登录名（如 `pax`）而库里那条记录的
    /// key 是别串（如 `tckm.paxc`）时，**查不到，且不报错**，静默回落成
    /// 共享库里别人的那条。
    ///
    /// 「填什么才对」的判据只有一条：
    /// `git credential fill` 之后 `username=` 后面是什么（配好之后用
    /// `git config --get credential.<base>.username` 能看到自己填的值）。
    ///
    /// ## 为什么它跟 `git_email` 是两个字段
    ///
    /// 判据是「换掉它 = 换人吗？」——两个都不换人，所以都住这里（不进 `AgentIdentity`）。
    /// 但它们**不可互推**：`pax` 的邮箱是 `tckm_paxc@…`、凭据用户名是 `tckm.paxc`
    /// （下划线 vs 点，前缀 vs 全名）。
    ///
    /// ## ⚠️ `None` = 没配齐时**一条都不注**，也不说一句
    ///
    /// 这里推翻过**两个**版本：
    ///
    /// · **版本一（2026-11-26 被否）**：没配 ⇒ 注一个库里必然不存在的假名，
    ///   让 push 当场红。那种红**没有读者**（agent 拿到
    ///   `fatal: Cannot prompt because user interactivity has been disabled`，
    ///   只会当网络问题重试），而且把「不想配凭据的大多数用户」整个废掉。
    /// · **版本二（2026-11-27 被否）**：在工具 result 里给一条
    ///   `warnings`（「你可能借了别人」）。它把**正确行为报成了异常** ——
    ///   没配 = 用用户自己的凭据，push 归用户本就是设计意图。细节见
    ///   `legion-ides/src/fs_tools.rs` 的 `git_identity_env`。
    ///
    /// 现行行为：`git_username` + `git_remote_base` **没配齐就一个
    /// `GIT_CONFIG_*` 都不注**，一个字也不说。这是**默认且正确**的状态；
    /// per-agent 独立凭据是高级特性，只在用户主动配了才生效。
    ///
    /// ⚠️ 所以**仍然不许编默认值**（同 `git_email`）—— 编出来的名字会静默
    /// 命中共享库里别人的记录，把一个错误身份变成看起来“配了”的样子。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub git_username: Option<String>,
    /// ⭐ **凭据匹配用的 URL 基**（#848）—— 形如 `http://192.168.0.16:3000`。
    ///
    /// ## ⚠️ 必须是 **insteadOf 改写之后**的地址
    ///
    /// git 先按 `url.<base>.insteadOf` 改写 remote URL，**再**去问凭据。
    /// 所以段名写改写前的域名（`https://tachikoma-homebase...`）完全不生效，
    /// 而且**不报错**，只是静默回落成别人。
    ///
    /// ⚠️ `None` = 拼不出段名 ⇒ 一条都不注 ⇒ 静默回落成共享库里别人那条。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub git_remote_base: Option<String>,
    /// ⭐ **这个 agent 是否在编**（软删除 / #1523）。
    ///
    /// `false` = 用户移除过它：目录和记忆还在盘上（不进回收站、不 rename），
    /// 但从伙伴列表里隐身、host 运行态已卸载。`true` = 正常在编。
    ///
    /// ## 为什么是 bool 而不是 Option
    ///
    /// 对外的语义就是「在不在」——没有「没设过」这第三种状态。老 profile
    /// 没有 `legion.toml`（或没有这个键）⇒ 读到 `None` ⇒ 在 `read_one_inner`
    /// 里归一成 `true`（默认在编），行为不变。存储层用 `Option<bool>` 是为了
    /// **正常 profile 的 toml 一个字都不写**，这里归一成 bool 是给消费者一个确定值。
    #[serde(default = "enabled_default")]
    pub enabled: bool,
}

/// `AgentProfile` 反序列化时 `enabled` 缺省 = 在编。
///
/// 老数据 / 测试替身 / IPC 对端可能不带这个键（它比其它字段晚加），
/// 按字段注释写明的归一语义当「在编」处理 —— 不是替它决定身份。
fn enabled_default() -> bool {
    true
}

/// **个性底色** —— 4 个对立轴（每轴取一端或不选）+ 1 个自定义标签。
///
/// ## ⭐ 为什么是对立轴，不是"最多勾 10 个标签"
///
/// 限定**数量**解决不了自我矛盾：10 个里放「内向 + 话痨」照样打架。
/// 人格本来就是按**维度**给的 —— 一个维度只取一端 ⇒ **结构上不可能矛盾**。
/// 「不选」是有意义的选项（= 没有先验设定，全靠 SELF 长），不是漏填。
///
/// ## ⭐ 它跟 SELF.md 的关系：一个是出生纸，一个是长出来的
///
/// `ides-gnm` 有 SELF 自画像机制，会从经历里提炼「你是谁」并**不断演化**。
/// 所以这里的字段是**初始条件**，不是当前结论 —— prompt 里要写「个性**底色**」，
/// 不能写「你的性格是」。这样 SELF 后来长出「你其实话不少」时不打架。
///
/// > 出生纸写「你出生时是什么样」，SELF 写「你长成什么样」。**两张纸都可以是真的。**
///
/// ⚠️ 每轴只能是枚举里那一个值，**不许自由文本** —— 自由文本就退回矛盾了。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Personality {
    /// 表达量
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub expressiveness: Option<Expressiveness>,
    /// 思维
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub thinking: Option<Thinking>,
    /// 姿态
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub posture: Option<Posture>,
    /// 情绪
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub temperament: Option<Temperament>,
    /// **评价标签** —— 个性底色的**补充**（2026-10-25 煊：「评价其实是个性底色的补充」）。
    ///
    /// ## ⭐ 它跟上面 4 轴是**同一类东西**
    ///
    /// 渲染 system prompt 时合在一起：
    ///
    /// ```text
    /// 个性底色 tags + 评价 tags = all tags
    /// ⇒ "你是 legion 里的一个 agent（id=adai）。你话少、严谨、记性好、爱较真。"
    /// ```
    ///
    /// 区别只在**怎么填**：4 轴是从预设里挑（有枚举语义），这里是自由输入。
    /// 落到磁盘上，它们共同构成「这个 agent 是什么样」。
    ///
    /// ⚠️ 原来是 `custom: Option<String>` 只存**一个** —— 那样多写的标签会丢。
    /// 改成 `Vec` 是**同一件事的完整版**，不是新概念。
    ///
    /// ⚠️ 老 profile 没有这个字段 ⇒ 空数组（`#[serde(default)]`），不用迁移。
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tags: Vec<String>,
}

/// 音色偏好（#1510）—— 用户只选男女，具体音色 ID 由消费层映射。
///
/// - `Female` → `stella`（女声，也是 dgc TTS 不传 `voice_id` 时的默认）
/// - `Male` → `tide`（男声）
///
/// ⚠️ 缺格（`None`）**不是**第三态：它表示「没设过」，消费层回落 `Female`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Voice {
    Female,
    Male,
}

impl Personality {
    /// 一个都没设 ⇒ `true`（此时应当**存成 `None`**，不是存一个空对象）
    pub fn is_empty(&self) -> bool {
        self.expressiveness.is_none()
            && self.thinking.is_none()
            && self.posture.is_none()
            && self.temperament.is_none()
            && self.tags.is_empty()
    }
}

/// **头像的形状**（`open-bot-avatar` 的 spec）—— **纯显示层**。
///
/// ## ⭐ 为什么存整个 JSON，不存一个「形状名」
///
/// 存形状名的话，能用的只有库里内置的那 7 个，且**升级库时枚举会漂**。
/// 而这个 spec 本来就是**数据驱动的**：一个 `100×100` 的 SVG path + 眼睛位置。
/// 存完整定义 ⇒
///
/// · 从官网编辑器导出的 22 种都能直接用（它们**不在 npm 包里**，是个坑）
/// · 将来换渲染库、换形状都不需要动 schema
/// · agent 自己生成的形状也能落盘（不用等我们加枚举）
///
/// ## 为什么同时存 `color`
///
/// 定义里只有**形状**，没有颜色。而颜色是这套头像最显眼的区分手段
/// （7 个形状 × 不同颜色 ≫ 7 个形状）。分两个字段存，不把颜色揉进 path。
///
/// ⚠️ `path` 的校验（真的是一个 path？在 0-100 框内？）**在写入端做**，
/// 不在这个结构里。领域层只负责诚实存放，不做业务判断。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AvatarSpec {
    /// 形状 id（`mug` / `chat` / 自定义）—— **只用于显示和人读**，不参与渲染逻辑。
    ///
    /// ⚠️ 拿它当「到底是哪个形状」的唯一依据是**错的** —— 真正的真相是 `path`。
    /// 留这个字段纯粹是为了人能看懂「它是哪个」、以及 UI 里高亮选中项。
    pub id: String,
    /// `0 0 100 100` 坐标系下的一条闭合路径。
    pub path: String,
    /// 眼睛：中心点 + 间距 + 缩放。
    pub eyes: AvatarEyes,
    /// 主体颜色（`#rrggbb`）。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub color: Option<String>,
}

/// 眼睛在头像里的位置（跟 `open-bot-avatar` 的 `eyes` 字段一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AvatarEyes {
    /// 两眼中心 x（0-100）
    pub x: f32,
    /// 眼睛的高度（0-100）
    pub y: f32,
    /// 两眼间距（0-100）
    pub spacing: f32,
    /// 眼睛大小倍率
    pub scale: f32,
}

/// 表达量：话少 / 话多
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Expressiveness {
    Terse,
    Verbose,
}
impl Expressiveness {
    /// 人类可读的标签文案（渲染 system prompt / UI 都用它）。
    ///
    /// ⚠️ **枚举是给代码看的，文案是给人（和 agent）看的** ——
    /// 这层映射必须只有一处，否则 prompt 里一套、界面上一套，迟早不一致。
    pub fn label(self) -> &'static str {
        match self {
            Self::Terse => "话少",
            Self::Verbose => "话多",
        }
    }
}

/// 思维：严谨 / 发散
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    Rigorous,
    Divergent,
}
impl Thinking {
    /// 人类可读的标签文案（渲染 system prompt / UI 都用它）。
    ///
    /// ⚠️ **枚举是给代码看的，文案是给人（和 agent）看的** ——
    /// 这层映射必须只有一处，否则 prompt 里一套、界面上一套，迟早不一致。
    pub fn label(self) -> &'static str {
        match self {
            Self::Rigorous => "严谨",
            Self::Divergent => "发散",
        }
    }
}

/// 姿态：主动 / 随和
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Posture {
    Proactive,
    Easygoing,
}
impl Posture {
    /// 人类可读的标签文案（渲染 system prompt / UI 都用它）。
    ///
    /// ⚠️ **枚举是给代码看的，文案是给人（和 agent）看的** ——
    /// 这层映射必须只有一处，否则 prompt 里一套、界面上一套，迟早不一致。
    pub fn label(self) -> &'static str {
        match self {
            Self::Proactive => "主动",
            Self::Easygoing => "随和",
        }
    }
}

/// 情绪：冷静 / 热忱
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Temperament {
    Calm,
    Warm,
}
impl Temperament {
    /// 人类可读的标签文案（渲染 system prompt / UI 都用它）。
    ///
    /// ⚠️ **枚举是给代码看的，文案是给人（和 agent）看的** ——
    /// 这层映射必须只有一处，否则 prompt 里一套、界面上一套，迟早不一致。
    pub fn label(self) -> &'static str {
        match self {
            Self::Calm => "冷静",
            Self::Warm => "热忱",
        }
    }
}

/// 领域错误 —— **不依赖任何框架的错误类型**（壳负责把它转成它能懂的）。
#[derive(Debug)]
pub enum ProfileError {
    /// 根目录不存在 / 读不了
    Root(std::io::Error),
    /// 某个条目读不出元信息
    Entry {
        path: PathBuf,
        source: std::io::Error,
    },
    /// 这个 id 已经有人用了（**不能覆盖** —— 那会毁掉别人的记忆）
    AlreadyExists(String),
    /// id 不合法（格式 / 保留名 / 长度）
    InvalidId(String),
    /// 自定义标签超过 5 个码点
    CustomTooLong(String),
    /// 写 `legion.toml` 失败
    Write(std::io::Error),
    /// `legion.toml` 存在但读/解析失败
    BadConfig { path: PathBuf, source: String },
    /// 找不到这个 agent（要删的人不存在）
    NotFound(String),
    /// 昵称必填（2026-10-25 煊定：工牌和左栏头像都取它，没有就认不出谁是谁）
    NicknameRequired,
    /// 评价标签太多（最多 5 个）
    TooManyTags { got: usize, max: usize },
    /// 空标签（只打了空格就当标签提交）
    EmptyTag,
    /// 备注超过 200 个码点
    NoteTooLong { got: usize, max: usize },
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Root(e) => write!(f, "读不了 profiles 根目录：{e}"),
            Self::Entry { path, source } => {
                write!(f, "读不了条目 {}：{source}", path.display())
            }
            Self::AlreadyExists(id) => write!(f, "已经有同名伙伴了：{id}"),
            Self::InvalidId(why) => write!(f, "id 不合法：{why}"),
            Self::CustomTooLong(s) => write!(f, "自定义标签最多 5 个字，收到「{s}」"),
            Self::Write(e) => write!(f, "创建失败：{e}"),
            Self::NotFound(id) => write!(f, "找不到这个伙伴：{id}"),
            Self::NicknameRequired => write!(f, "昵称必填 —— 工牌和左栏头像都取这个名字"),
            Self::TooManyTags { got, max } => write!(f, "评价标签最多 {max} 个，现在 {got} 个"),
            Self::EmptyTag => write!(f, "标签不能是空的"),
            Self::NoteTooLong { got, max } => write!(f, "备注最多 {max} 字，现在 {got} 字"),
            Self::BadConfig { path, source } => {
                write!(f, "读不了 {}：{source}", path.display())
            }
        }
    }
}

impl std::error::Error for ProfileError {}
