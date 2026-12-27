//! **部门白板（section board）** —— 纯领域类型（#1746 / #1747）。
//!
//! 这里只有**数据形状**：零 IO、不认识 SQLite、不认识 Tauri。
//! SQL 在 [`crate::board`]（同一个名字、上一层）。
//!
//! ## 一张表四种帖子（`kind` 只管**显示**，不管行为）
//!
//! | `kind` | 是什么 | 谁写的 |
//! |---|---|---|
//! | [`PostKind::Charter`] | 章程 —— 置顶块 | 谁都能写（v5 无硬门） |
//! | [`PostKind::Notice`] | 公告 —— 置顶 | 谁都能写（v5 无硬门） |
//! | [`PostKind::Propose`] | 帖（帖流里的一条） | agent / 用户 |
//! | [`PostKind::Reply`] | 回复（挂在任意一条**顶层帖**下；回复不能当父帖） | 本 section 的 agent / 用户 |
//!
//! ⭐ 2026-12-27「propose 贴吧化」：`kind` 只决定摆在哪一区，**不决定能不能回 /
//! 叫醒谁 / 有没有水位**。正文里的 `@` 是唯一的叫醒规则（见 `board_notify`）。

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
}

impl std::fmt::Display for PostKind {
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
    // ── 生命周期（只有 propose 用；其它 kind 恒 open）──
    pub state: PostState,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    /// ⚠️ P5 起不再写（旧数据还在）：理由现在落成一条回复（`[驳回]理由`）。
    pub decision_reason: Option<String>,
    /// ⚠️ P5 起不再写（旧数据还在）：产出说明现在落成一条回复（`[采纳]说明`）。
    pub outcome: Option<String>,
    // ── charter / notice 专用 ──
    pub version: i64,
    pub supersedes: Option<String>,
    pub valid_until: Option<String>,
    pub review_by: Option<String>,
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

/// 改一条公告的输入（`board_edit_notice` / 界面编辑框的形状）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeEditInput {
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub valid_until: Option<String>,
    #[serde(default)]
    pub review_by: Option<String>,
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

/// 读游标（`board_read` 的一行）—— **一列 `last_seq`**（2026-12-27 贴吧化）。
///
/// 读到哪了：`seq > last_seq` 的帖算没读过。
///
/// ## ⚠️ 单水位的语义（李维斯 2026-12-27 拍板认下）
///
/// 读一条 reply 会把 `seq` 更低的未读顶层帖**一起吞掉** ——
/// v5.1「两列不串味」的判据**作废**。这个行为由 `board.rs` 的测试钉着。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadCursor {
    pub section_id: String,
    pub agent_id: String,
    /// 读到哪条 seq 了（只升不降）。
    pub last_seq: i64,
    pub updated_at: String,
}

impl ReadCursor {
    /// 从没读过（没有 `board_read` 行）时的零值 —— `last_seq = 0`。
    pub fn empty(section_id: &str, agent_id: &str) -> Self {
        Self {
            section_id: section_id.to_string(),
            agent_id: agent_id.to_string(),
            last_seq: 0,
            updated_at: String::new(),
        }
    }
}

/// 部门白板的**两项**计数 —— 感知块 `board_hint` 读数的**唯一**来源（V13）。
///
/// ⚠️ **只有计数，没有标题 / 正文**（煊 v3 定：摘要里只报数，不注入帖子标题）。
/// 两项全 0 ⇒ 整行 `board_hint` 不出现。
///
/// 2026-12-27 贴吧化：三项 → 两项（`my_open_proposes` 去掉），水位两列 → 一列。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HintCounts {
    /// 本部门里 `seq > last_seq` 的顶层帖（`propose`）条数 —— 「有未读帖」。
    pub unread_posts: usize,
    /// 我发的帖里、有 `seq > last_seq` 的 reply 的 —— **按帖条数**，不是回复条数。
    pub replied_to_mine: usize,
}

impl HintCounts {
    /// 两项全 0 ⇒ 整行不出现（不是显示一行 0）。
    pub fn is_zero(&self) -> bool {
        self.unread_posts == 0 && self.replied_to_mine == 0
    }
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
}
