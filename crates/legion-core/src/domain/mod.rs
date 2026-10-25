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
//! | [`toolset`] | 平台工具集（legion 自己给 agent 的能力，非 MCP） |
//! | [`mcp`] | MCP / 工作台（**真连接、要 spawn 进程**那一路） |

pub mod account;
pub mod agent;
pub mod capability;
pub mod mcp;
pub mod todo;
pub mod todo_tools;
pub mod toolset;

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
    /// 自定义标签（≤ 5 个**码点**）。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub custom: Option<String>,
}

impl Personality {
    /// 一个都没设 ⇒ `true`（此时应当**存成 `None`**，不是存一个空对象）
    pub fn is_empty(&self) -> bool {
        self.expressiveness.is_none()
            && self.thinking.is_none()
            && self.posture.is_none()
            && self.temperament.is_none()
            && self.custom.is_none()
    }
}

/// 表达量：话少 / 话多
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Expressiveness {
    Terse,
    Verbose,
}

/// 思维：严谨 / 发散
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    Rigorous,
    Divergent,
}

/// 姿态：主动 / 随和
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Posture {
    Proactive,
    Easygoing,
}

/// 情绪：冷静 / 热忱
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Temperament {
    Calm,
    Warm,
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
            Self::BadConfig { path, source } => {
                write!(f, "读不了 {}：{source}", path.display())
            }
        }
    }
}

impl std::error::Error for ProfileError {}
