//! **部门白板（section board）** —— 纯领域类型（#1746 / #1747）。
//!
//! 这里只有**数据形状**：零 IO、不认识 SQLite、不认识 Tauri。
//! SQL 在 [`crate::board`]（同一个名字、上一层）。
//!
//! ## 一张表四种帖子
//!
//! | `kind` | 是什么 | 谁写的 |
//! |---|---|---|
//! | [`PostKind::Charter`] | 章程 —— 置顶块 | 谁都能写（v5 无硬门） |
//! | [`PostKind::Notice`] | 公告 —— 置顶 | 谁都能写（v5 无硬门） |
//! | [`PostKind::Propose`] | 提议（待拍板） | agent / 用户 |
//! | [`PostKind::Reply`] | 回复（只挂在 propose 下） | 本 section 的 agent / 用户 |
//!
//! ## ⚠️ 枚举存**码**，显示层翻中文
//!
//! `evidence` 存 `verified` / `inferred` / `unverified`，不存 `核过` / `推演` / `未核`
//! （v5.1，CET 提）：显示层要 i18n，库里存中文就多一层反查。

use serde::{Deserialize, Serialize};

/// 帖子四种。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PostKind {
    Charter,
    Notice,
    Propose,
    Reply,
}

impl PostKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Charter => "charter",
            Self::Notice => "notice",
            Self::Propose => "propose",
            Self::Reply => "reply",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "charter" => Some(Self::Charter),
            "notice" => Some(Self::Notice),
            "propose" => Some(Self::Propose),
            "reply" => Some(Self::Reply),
            _ => None,
        }
    }

    /// 能不能在它下面回帖（V7：只有 `propose` 可回；`charter` / `notice` 不可回）。
    pub fn replyable(self) -> bool {
        matches!(self, Self::Propose)
    }
}

impl std::fmt::Display for PostKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 一条 propose 的「证据强度」。**agent 写的 propose 必填**（v5.1：存码）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Evidence {
    Verified,
    Inferred,
    Unverified,
}

impl Evidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Inferred => "inferred",
            Self::Unverified => "unverified",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "verified" => Some(Self::Verified),
            "inferred" => Some(Self::Inferred),
            "unverified" => Some(Self::Unverified),
            _ => None,
        }
    }
}

impl std::fmt::Display for Evidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// propose 的生命周期。`open` 之外都是**终态**。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PostState {
    Open,
    Accepted,
    Rejected,
    Withdrawn,
}

impl PostState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
            Self::Withdrawn => "withdrawn",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Self::Open),
            "accepted" => Some(Self::Accepted),
            "rejected" => Some(Self::Rejected),
            "withdrawn" => Some(Self::Withdrawn),
            _ => None,
        }
    }
}

impl std::fmt::Display for PostState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 作者是「用户」还是「agent」。
///
/// ⚠️ 这是**平台填**的（入口决定），不是调用参数 —— v5 撤了权限硬门之后，
/// 这条出处是防扩散的**唯一**依据（`charter v3 · agent:阿沉`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthorKind {
    User,
    Agent,
}

impl AuthorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "user" => Some(Self::User),
            "agent" => Some(Self::Agent),
            _ => None,
        }
    }
}

impl std::fmt::Display for AuthorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 谁在写 —— **入口注入**的身份（不是参数里自报的）。
///
/// | 入口 | 造出来的 `Author` |
/// |---|---|
/// | Tauri command（webview） | [`Author::user`] —— 那条路只有人 |
/// | agent 工具（P2） | 执行体从上下文取（`Author::agent(id)`） |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author {
    pub kind: AuthorKind,
    /// 用户写死 `"user"`；agent 是它的 id（落 `board_post.author_id`）。
    pub id: String,
}

impl Author {
    pub fn user() -> Self {
        Self {
            kind: AuthorKind::User,
            id: "user".to_string(),
        }
    }

    pub fn agent(id: &str) -> Self {
        Self {
            kind: AuthorKind::Agent,
            id: id.to_string(),
        }
    }
}

/// 一个部门（section）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub id: String,
    /// 显示名。改名不改 id（帖子引的是 id）。
    pub name: String,
    pub sort_order: i64,
    /// 领队 —— v5 起只是约定（`ask` 的缺省值 + 界面标签），不是权限判据。
    pub lead_id: Option<String>,
    pub created_at: String,
    pub archived_at: Option<String>,
    /// ⭐ P1.1：这块白板关联的 todo_list（建板时同事务建出来的那张；P3 右栏直接投影它）。
    ///
    /// `None` = P1.1 之前建的板（没有这张列表）—— 空是真实状态，不回填假值。
    pub todo_list_id: Option<String>,
}

/// 一个部门 + 它的成员（界面 / 侧栏要的那一份）。
///
/// `members` 按 id 排序（渲染顺序稳定 —— prompt cache 那套）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionView {
    #[serde(flatten)]
    pub section: Section,
    pub members: Vec<String>,
}

/// 一条帖子 —— `board_post` 的一行，原样。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardPost {
    pub id: String,
    pub section_id: String,
    pub kind: PostKind,
    /// `kind = reply` 时指它回的那条 propose。
    pub reply_to: Option<String>,
    /// per-section 单调（读游标用）。
    pub seq: i64,
    pub author_kind: AuthorKind,
    pub author_id: String,
    pub title: String,
    pub body: String,
    // ── propose 专用（其它 kind 为 None）──
    pub wish: Option<String>,
    pub why: Option<String>,
    pub evidence: Option<Evidence>,
    pub scope: Option<String>,
    pub ask: Option<String>,
    pub cost: Option<String>,
    /// 引用（issue # / todo id / 文件 / 传呼 id）。
    pub refs: Vec<String>,
    // ── 生命周期（只有 propose 用；其它 kind 恒 open）──
    pub state: PostState,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    pub decision_reason: Option<String>,
    /// accepted 必填：`issue:<repo>#<n>` | `todo:<id>` | `charter:<post id>`。
    pub outcome: Option<String>,
    // ── charter / notice 专用 ──
    pub version: i64,
    pub supersedes: Option<String>,
    pub valid_until: Option<String>,
    pub review_by: Option<String>,
    /// notice 专用：1 = 叫醒本 section 全员（v5：谁都能标）。
    pub urgent: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// 发一条帖的输入（`board_create_post` 的参数形状）。
///
/// ⚠️ **没有 `author_kind` / `author_id`** —— 出处由入口注入
/// （[`Author`]），不是调用方填的（填了就能冒名）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardPostInput {
    pub section_id: String,
    pub kind: PostKind,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub wish: Option<String>,
    #[serde(default)]
    pub why: Option<String>,
    #[serde(default)]
    pub evidence: Option<Evidence>,
    #[serde(default)]
    pub scope: Option<String>,
    /// 请谁拍板 —— 不传：有领队 → 领队，没领队 → `user`（V12′）。
    #[serde(default)]
    pub ask: Option<String>,
    #[serde(default)]
    pub cost: Option<String>,
    #[serde(default)]
    pub refs: Vec<String>,
    #[serde(default)]
    pub urgent: bool,
    #[serde(default)]
    pub valid_until: Option<String>,
    #[serde(default)]
    pub review_by: Option<String>,
    /// charter / notice 改版：指向上一版。
    #[serde(default)]
    pub supersedes: Option<String>,
    /// `kind = reply` 时必填：回哪条 propose。
    #[serde(default)]
    pub reply_to: Option<String>,
}

/// 一块板（`board` 读出来的形状）。
///
/// - `charters` / `notices`：**当前版**（被 `supersedes` 掉的旧版不在这里，仍在库里）
/// - `proposes`：全部 propose（含已拍板的），`seq` **降序**（最新在上）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardView {
    pub section: SectionView,
    pub charters: Vec<BoardPost>,
    pub notices: Vec<BoardPost>,
    pub proposes: Vec<BoardPost>,
}

/// 一条帖子 + 它下面的回复（时间正序）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub post: BoardPost,
    pub replies: Vec<BoardPost>,
}

/// 读游标（`board_read` 的一行）—— **两列，不是一个 `last_seq`**（v5.1，CET 提）。
///
/// ## ⚠️ 为什么必须拆两列
///
/// 一个水位会被「读了别人 propose 下的一条 reply」顺手推高 ⇒
/// 「新 propose」那一段计数被一起归零，而那条 propose 根本没看过。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadCursor {
    pub section_id: String,
    pub agent_id: String,
    /// 新 propose 的水位（`seq > last_propose_seq` 的 propose）。
    pub last_propose_seq: i64,
    /// 「我的 propose 有新回复」的水位（只算 reply）。
    pub last_reply_seq: i64,
    pub updated_at: String,
}

impl ReadCursor {
    /// 从没读过（没有 `board_read` 行）时的零值 —— 两条水位都是 0。
    pub fn empty(section_id: &str, agent_id: &str) -> Self {
        Self {
            section_id: section_id.to_string(),
            agent_id: agent_id.to_string(),
            last_propose_seq: 0,
            last_reply_seq: 0,
            updated_at: String::new(),
        }
    }
}

/// 部门白板的三项计数 —— 感知块 `board_hint` 读数的**唯一**来源（V13）。
///
/// ⚠️ **只有计数，没有标题 / 正文**（煊 v3 定：摘要里只报数，不注入帖子标题）。
/// 三项全 0 ⇒ 整行 `board_hint` 不出现。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HintCounts {
    /// 我 authored、还没拍板（`state = 'open'`）的 propose 条数。
    pub my_open_proposes: usize,
    /// 我 authored 的 propose 里、有 `seq > last_reply_seq` 的 reply 的 —— **按 propose 条数**，不是回复条数。
    pub replied_to_mine: usize,
    /// 本部门里 `seq > last_propose_seq` 的 propose 条数。
    pub new_proposes: usize,
}

impl HintCounts {
    /// 三项全 0 ⇒ 整行不出现（不是显示一行 0）。
    pub fn is_zero(&self) -> bool {
        self.my_open_proposes == 0 && self.replied_to_mine == 0 && self.new_proposes == 0
    }
}

/// accepted 的 `outcome` 指针合法吗（v5.1：**验前缀**）。
///
/// 只认三种（见 #1747 DDL 注释）：
///
/// | 形状 | 例子 |
/// |---|---|
/// | `issue:<repo>#<n>` | `issue:tachikoma-big-family/legion#1746` |
/// | `todo:<id>` | `todo:t18f2e6e2a15f85a4d3af` |
/// | `charter:<post id>` | `charter:t1a2b3…` |
///
/// ⚠️ 不验的后果：指针写成随便一个字符串 = 空指针（等于没写），而
/// 「accepted 必带 outcome」那条门形同虚设。
pub fn outcome_is_valid(outcome: &str) -> bool {
    let s = outcome.trim();
    if let Some(rest) = s.strip_prefix("issue:") {
        // issue:<repo>#<n> —— repo 非空、数字是纯 ASCII 数字
        return match rest.rsplit_once('#') {
            Some((repo, num)) => {
                !repo.trim().is_empty()
                    && !num.is_empty()
                    && num.chars().all(|c| c.is_ascii_digit())
            }
            None => false,
        };
    }
    if let Some(rest) = s.strip_prefix("todo:") {
        return !rest.trim().is_empty();
    }
    if let Some(rest) = s.strip_prefix("charter:") {
        return !rest.trim().is_empty();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 枚举码来回一致() {
        for k in [
            PostKind::Charter,
            PostKind::Notice,
            PostKind::Propose,
            PostKind::Reply,
        ] {
            assert_eq!(PostKind::parse(k.as_str()), Some(k));
        }
        for e in [Evidence::Verified, Evidence::Inferred, Evidence::Unverified] {
            assert_eq!(Evidence::parse(e.as_str()), Some(e));
        }
        for s in [
            PostState::Open,
            PostState::Accepted,
            PostState::Rejected,
            PostState::Withdrawn,
        ] {
            assert_eq!(PostState::parse(s.as_str()), Some(s));
        }
        for a in [AuthorKind::User, AuthorKind::Agent] {
            assert_eq!(AuthorKind::parse(a.as_str()), Some(a));
        }
        assert_eq!(PostKind::parse("核过"), None, "存的是码不是中文");
    }

    #[test]
    fn 只有_propose_可回复() {
        assert!(PostKind::Propose.replyable());
        assert!(!PostKind::Charter.replyable());
        assert!(!PostKind::Notice.replyable());
        assert!(!PostKind::Reply.replyable());
    }

    #[test]
    fn outcome_只认三种前缀() {
        assert!(outcome_is_valid("issue:tachikoma-big-family/legion#1746"));
        assert!(outcome_is_valid("todo:t18f2e6e2a15f85a4d3af"));
        assert!(outcome_is_valid("charter:t1a2b3"));

        assert!(!outcome_is_valid(""), "空不是合法指针");
        assert!(!outcome_is_valid("1746"), "裸数字没有前缀");
        assert!(!outcome_is_valid("issue:没有井号"), "issue 要 <repo>#<n>");
        assert!(!outcome_is_valid("issue:repo#abc"), "编号要是数字");
        assert!(!outcome_is_valid("issue:#12"), "repo 不能空");
        assert!(!outcome_is_valid("todo:"), "todo: 后面不能空");
        assert!(!outcome_is_valid("pr:12"), "不在白名单里的前缀拒");
    }
}
