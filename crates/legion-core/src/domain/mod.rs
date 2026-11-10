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

pub mod account;
pub mod agent;
pub mod browser_tools;
pub mod capability;
pub mod chat;
pub mod fs_tools;
pub mod input;
pub mod mcp;
pub mod mcp_tools;
pub mod memory_tools;
pub mod todo;
pub mod todo_tools;
pub mod toolset;

/// ⭐ **agent 身份**（`id` / `home` / `workspace`）—— issue #222
///
/// 从 `agent` 模块 re-export：它是**装配点最常用的那一个**类型，
/// 让调用方写 `legion_core::domain::AgentIdentity` 而不是
/// `legion_core::domain::agent::AgentIdentity`。
pub use agent::AgentIdentity;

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
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

    /// **组织归属**（组 / 项目）—— ⚠️ **预留字段，当前恒为 `None`**。
    ///
    /// ## 为什么现在就加（#354，煊 2026-11-10）
    ///
    /// > 将来做简单的组织能力，比如组队（group）、总管 agent（leader）
    /// > 这样的职位身份安排……本质上就是给 agent 真源打标签然后统一 get。
    ///
    /// 位置先占住，让 `agent-info` 感知块有地方读。
    ///
    /// ## ⚠️ 为什么**不落盘**（关键决策）
    ///
    /// 煊 2026-11-10：
    /// > group role 我们只能预留 其实没有任何功能
    /// > group = none / role = 普通成员 / **只能这样**……
    ///
    /// ⇒ **没有写路径就不该落盘** —— `ProfileStore` 现在只有 create/delete/list，
    /// 没有 `update`。写不进去的持久化是假的（读得到 `legion.toml` 里的值
    /// 但永远写不进去，比不读更误导）。
    ///
    /// 等真要做组织功能时：加 `ProfileStore::update` + 原子写 `legion.toml`
    /// + 这里改成真读。**那时才动写路径。**
    pub group: Option<String>,

    /// **组织角色** —— ⚠️ **预留字段，当前恒为 [`AgentRole::NormalMember`]**。
    ///
    /// 同 [`Self::group`]：只占位、不落盘、无功能。
    ///
    /// ⚠️ 用枚举不用 `String`：角色是**有限集合**，自由文本会长出
    /// 「leader」/「Leader」/「总管」三种写法的同一个意思
    /// （同 [`Personality`] 那条「不许自由文本」的理由）。
    pub role: AgentRole,
}

/// **agent 在组织里的角色** —— ⚠️ 当前只有定义，没有功能（#354 预留）。
///
/// ## ⚠️ 为什么现在就定义
///
/// 不加的话 `AgentProfile` 只有 `group`，而「谁是总管」无处表达。
/// 定义了但大家恒等于 `NormalMember`，**行为上完全没变化** ——
/// 这是「预留」的正确形状：**类型存在，取值唯默认**。
///
/// ## ⚠️ `Default` 必须是 `NormalMember`
///
/// 「没设置」= 普通成员，**不是** Leader。默认值决定了「忘了设」的后果 ——
/// 往安全侧倒（谁都不是总管）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    /// 普通成员（**默认**）
    #[default]
    NormalMember,
    /// 总管 —— 将来用来做「派活给别的 agent」（#354 阶段 5 之后的事）
    Leader,
}

impl AgentRole {
    /// 渲染成 HUD 里的那个词（**英文** —— HUD 是纯数据仪表盘）。
    ///
    /// ⚠️ `match` 是穷尽的 ⇒ 将来加角色**编译不过**，不靠「记得改」。
    ///    （同 `McpState::from_status` 那条：结构挡错优于纪律。）
    pub fn render(self) -> &'static str {
        match self {
            Self::NormalMember => "member",
            Self::Leader => "leader",
        }
    }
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
            Self::BadConfig { path, source } => {
                write!(f, "读不了 {}：{source}", path.display())
            }
        }
    }
}

impl std::error::Error for ProfileError {}
