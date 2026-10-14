//! 权限的**领域类型** —— 纯数据，无 IO。
//!
//! ## ⭐ 权限管的是「工具」，不是「意图」（煊，2026-10-14）
//!
//! > 「权限其实应该针对 agent 可做的 **action** …工作台暴露的工具也是**每条工具**做权限…
//! >  **权限是对 agent 的 tool 做的，而不是意图**。」
//!
//! 这跟后台系统的老做法一致：**scope 就是"某个 api 的读写"**。
//! 很多 agent 权限方案去对"意图"建模 —— 煊判断那**方向错了**（见下"为什么"）。
//!
//! ## ⭐ 只管**工作台**（位置决定的，不只是"应该"）
//!
//! | | 工作台 | agent 自己的 MCP |
//! |---|---|---|
//! | 连接谁建的 | **平台**建的（`host.ts` 的 `connectServer`） | **agent 内核**自己连 |
//! | 平台在调用路径上吗 | ✅ **在** → **拦得住** | ❌ **不在** → 想拦也拦不住 |
//!
//! ⇒ 授权表限于工作台 = **平台唯一在那个位置**。
//! （合租房隐喻：物业管公共设施，管不了你房间里的私人电器 —— **不是不想管，是它不在你房间里**。）
//!
//! **agent 自己的 tools 不在此列**：那是他的能力扩展、本地活、他自己带的 ⇒ 不拦。
//! ⚠️ 唯一代价：他若装了个"危险且不可逆"的 MCP（如能操作生产库），平台也拦不住 ——
//! 那**不是授权表的事，是「准入」的事**（能不能装 ⇒ 分配档 ⇒ 人类批一次）。
//!
//! ## 什么才值得拦：两条判据
//!
//! | 判据 | 意思 | 例 |
//! |---|---|---|
//! | **① 跨出房间** | 动作对**外部系统**生效 | 提现、转账、买入、发布 |
//! | **② 不可逆** | 出了事**收不回来** | 同上 |
//!
//! **两条都满足才值得拦**：只满足①（查行情）拦了收益为负；只满足②（删自己文件）是他自己的地盘。

use std::fmt;

/// 一条工具的策略 —— **三态**（煊：「要么禁止、要么审批、要么始终允许」）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolPolicy {
    /// 始终允许
    Allow,
    /// **审批** —— 每次调用要有个**停机点**。
    ///
    /// ⚠️ 这一态**不是纯配置**，是运行时交互：它需要人（或某个关卡）在场说"可以"。
    /// 落点：D11 那个「关卡 consent」；标准也说 Host **MAY request user consent**。
    Ask,
    /// 禁止
    Deny,
}

impl fmt::Display for ToolPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Allow => "允许",
            Self::Ask => "审批",
            Self::Deny => "禁止",
        })
    }
}

/// ⭐ 一条工具的**地址**。
///
/// ## 为什么 `workbench` 是**必需的**（不是"防撞名"）
///
/// 起初以为这个字段是防两个工作台有同名工具 —— **错了**。它是**设计的本质**：
///
/// > **授权表只对工作台生效** ⇒ 不带 `workbench` 的 key 就是错的。
///
/// （顺带它也天然解决了撞名 —— 两件事合一。）
///
/// ## `workbench` 的名字就是它的唯一 id（煊：最 KISS 的防呆）
///
/// **同一个名字的工作台只允许装一个** —— 名字即 id。
/// 将来允许第三方侧载时，照 profile 的发现原则来：**文件夹 = 工作台名 = id**，
/// 同一个目录里不可能有两个同名文件夹 ⇒ **天然隔绝了撞名**。
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ToolRef {
    /// 工作台 id（= 它的名字；重名不允许装）
    pub workbench: String,
    /// 工具名（在**这个工作台内**唯一，不要求全局唯一）
    pub tool: String,
}

impl ToolRef {
    pub fn new(workbench: impl Into<String>, tool: impl Into<String>) -> Self {
        Self {
            workbench: workbench.into(),
            tool: tool.into(),
        }
    }
}

impl fmt::Display for ToolRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}·{}", self.workbench, self.tool)
    }
}

/// 谁在动授权表。
///
/// ⭐ **这是「自授防线」的落点**：只有 [`Principal::Human`] 能改表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Principal {
    /// 人类（房东）—— 唯一能改授权表的
    Human,
    /// 某个 agent（含管家）—— **改不了**
    Agent(String),
}

/// 决策的依据 —— **给审计用的**。
///
/// 授权表要解决的是「垂直业务 / 敏感生产系统交互的**审计环节**」（煊），
/// 所以"为什么放行/拒绝"必须是**能被说出来的**，不能只是个 bool。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// 表里明确写了这条
    Granted(ToolPolicy),
    /// 表里没有 ⇒ **缺省拒绝**
    Default,
}

/// 一次权限判定的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// 干什么（允许 / 审批 / 禁止）
    pub policy: ToolPolicy,
    /// 为什么（审计）
    pub reason: Reason,
    /// 判定的是哪条工具（回执里带上，方便日志/界面）
    pub tool: ToolRef,
}

impl Decision {
    /// 直接放行（无需停机点）
    pub fn allowed(&self) -> bool {
        self.policy == ToolPolicy::Allow
    }
    /// 需要停下来问一声
    pub fn needs_consent(&self) -> bool {
        self.policy == ToolPolicy::Ask
    }
    /// 被拦住了
    pub fn denied(&self) -> bool {
        self.policy == ToolPolicy::Deny
    }
}

impl fmt::Display for Decision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let why = match &self.reason {
            Reason::Granted(_) => "表里写了",
            Reason::Default => "缺省",
        };
        write!(f, "{} → {}（{}）", self.tool, self.policy, why)
    }
}

/// 改表失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorityError {
    /// ⭐ **不是人类** ⇒ 一律拒绝（自授防线）
    NotOwner { who: Principal },
}

impl fmt::Display for AuthorityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOwner { who } => match who {
                Principal::Agent(id) => write!(
                    f,
                    "agent「{id}」不能改授权表 —— 授权表在「物业」层（agent 永远碰不到）"
                ),
                Principal::Human => write!(f, "（不该发生）"),
            },
        }
    }
}

impl std::error::Error for AuthorityError {}

/// ⭐⭐ **server 自报的工具提示** —— **绝不进决策**。
///
/// ## 为什么单独拿出来（标准自己说的）
///
/// MCP 的 `ToolAnnotations` 里有 `readOnlyHint` / `destructiveHint`（正对"读写两个 scope"），
/// **但标准紧接着警告**：
///
/// > all properties in ToolAnnotations are **hints**. They are not guaranteed to provide a
/// > faithful description of tool behavior. Clients should **never** make tool use decisions
/// > based on ToolAnnotations received from **untrusted servers**.
///
/// 这正好撞上我们自己的**自授防线**：
///
/// | | 谁能定义 |
/// |---|---|
/// | 工具**自报**它只读 | 工具（**不可信**） |
/// | **这个工具允不允许调** | ⚠️ **必须在它之外定**（人类 / 平台） |
///
/// ⇒ 这些提示只能用于：**给默认值 / 分组展示 / 提示"这个建议审批"**。
/// **绝不能**拿它当"已经安全了"的依据。
///
/// （跟"工作台暴露多少能力在它之外定义"是**同一条规律**：**描述者不能给自己发许可**。）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolHints {
    pub read_only_hint: Option<bool>,
    pub destructive_hint: Option<bool>,
}

impl ToolHints {
    /// 把提示翻成**建议的**默认值 —— 只用于「人类还没拍时，给他一个起点」。
    ///
    /// ⚠️ 返回值**不是**决策，只是一个建议；真正的放行只看 [`AuthorityTable`]。
    ///
    /// 逻辑（保守）：
    /// - 自称"只读"：建议 Allow？——**不**。仍然建议 `Ask`。
    ///   因为**造假的成本太低**：一个 server 说自己是只读就能免检了？不行。
    /// - 自称"有破坏性"：建议 `Ask`（提醒人类重点看）
    /// - 什么也没说：建议 `Ask`（保守）
    ///
    /// 判据：**别人的自述只能让事情更谨慎，不能让它更宽松。**
    pub fn suggest_default(&self) -> ToolPolicy {
        // 注意：**没有一条路径能返回 Allow** —— 这是有意的。
        ToolPolicy::Ask
    }
}
