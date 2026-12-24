//! **Todo** —— 用户的待办（本地「用户 + 多 agent」协作看板）。
//!
//! ## 三层实体（仿 Microsoft To Do 的**结构**，不抄业务）
//!
//! ```text
//! todo_group   组   —— 多个 list 打组；点 group 进「看板视图」
//!   └ todo_list 列表 —— item 的容器；点 list 进「列表视图」
//!       └ todo_item 条目 —— 基本单元
//! ```
//!
//! ## ⭐ 智能视图**全是查询，不是字段**
//!
//! | 视图 | 怎么来的 |
//! |---|---|
//! | 任务 | `status = 'pending'`（**孤儿 item 全抓这里**） |
//! | 重要 | `starred = 1` |
//! | 计划内 | `due_at IS NOT NULL` |
//! | 已分配 | `assignee IS NOT NULL` |
//!
//! 判据：**存事实，不存状态** —— 存了就有两份真相要对账。
//!
//! ## ⚠️ 这一版**不做**的
//!
//! 拖拽排序 · 子任务 · 标签 · 重复任务 · 提醒 · 我的一天 · agent 自动认领与编排。
//! 这轮只搭数据结构 + 界面，**业务逻辑等 agent 接进来才打通**（煊 2026-10-18）。
//!
//! ## ⚠️ assignee 是字符串不是外键
//!
//! `'user'` 或 `'agent:<name>'`。**不建 agent 外键** ——
//! agent 可能被删，但历史任务该留着「当时分给谁」。

use serde::{Deserialize, Serialize};

/// 条目的状态。
///
/// ⚠️ 四态，`doing` 是给 agent 用的：它领了活去干，用户要能看见「它在做这件事」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    /// 待办
    Pending,
    /// 进行中（通常意味着某个 agent 正在做）
    Doing,
    /// 已完成
    Done,
    /// 已取消 —— **软删除**。agent 不给删除权，要"消失"就用这个
    Cancelled,
}

impl TodoStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Doing => "doing",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
        }
    }

    /// ⚠️ 解析失败**不 panic**：从库里读出来的字符串可能是未来版本写的。
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "pending" => Self::Pending,
            "doing" => Self::Doing,
            "done" => Self::Done,
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }
}

/// 一个组（多个列表打组）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoGroup {
    pub id: String,
    pub name: String,
    pub sort_order: i64,
    pub created_at: String,
}

/// 一个列表（item 的容器）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoList {
    pub id: String,
    pub name: String,
    /// ⚠️ 可空 —— **列表可以不属于任何组**（那样它只在左树里平铺显示）
    pub group_id: Option<String>,
    pub sort_order: i64,
    pub created_at: String,
    /// 该列表下未完成的条目数 —— **查询时算出来，不存字段**
    #[serde(default)]
    pub open_count: i64,
}

/// 一条**笔记** —— 挂在条目下面的正文片段。
///
/// ## ⚠️ 为什么是独立表，不是一个 JSON 列
///
/// 煊 2026-10-19 定的：
/// - 塞进单列 JSON ⇒ **改一条要整组重写**（费 token）
/// - 并发下更容易丢更新（两个 agent 同时追加，后写的覆盖前写的）
/// - 独立表 = `INSERT` / `UPDATE` 一行，天然增量、天然并发安全
///
/// ## `body` 是 md，不是 html
///
/// 渲染在**读的时候**做（前端 `marked`）。存的如果是 html，
/// 以后想换渲染器就得回头洗一遍历史数据 —— 而 md 是长期格式。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoNote {
    pub id: String,
    /// 属于哪条 item
    pub item_id: String,
    /// md 正文
    pub body: String,
    /// ⭐ **谁写的**（v4 加）—— `"user"` / `"agent:<name>"`
    ///
    /// ⚠️ 编码跟 [`TodoItem::created_by`] **同一套**。
    /// 同一件事在两个字段上用两套编码，迟早要在某处写转换、然后漏一处。
    ///
    /// 加它的理由（煊 2026-10-21，issue #15 定案）：
    /// > 用户打开 detail 看到 **agent 最后的评论**，可以从评论里点开跳转他的产物
    ///
    /// 没有这个字段，抽屉里只能显示「一条笔记」，显示不出「谁说的」。
    pub author: String,
    pub created_at: String,
    pub sort_order: i64,
}

/// 一条待办。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItem {
    pub id: String,
    /// ⚠️ 可空 —— **孤儿 item 落在「任务」视图**（删了 list 也不该把 item 弄丢）
    pub list_id: Option<String>,
    pub content: String,
    /// 正文片段（**独立表 `todo_note`**，按 `sort_order` 排好）
    ///
    /// ⚠️ 2026-10-21 从 `note: Option<String>` 改成独立表：
    /// 单列改一条要整组重写，且并发下会丢更新。
    #[serde(default)]
    pub notes: Vec<TodoNote>,
    /// 自由标签（**独立表 `todo_tag`**，⚠️ 没有定义表 —— 不用先建就能打）
    #[serde(default)]
    pub tags: Vec<String>,
    pub status: TodoStatus,
    /// 重要（★）
    pub starred: bool,
    /// ⚠️ `'user'` / `'agent:<name>'` / `None`（未分配）
    pub assignee: Option<String>,
    /// 截止时间（RFC3339）—— 有它就进「计划内」
    pub due_at: Option<String>,
    /// 进「我的一天」的时刻（RFC3339）
    ///
    /// ⚠️ **存时间戳不存布尔值**：存布尔值永远不会过期，就得靠定时任务每天清；
    /// 存时刻，查询时判 `date(my_day_at) = date('now','localtime')` 自然过期。
    ///
    /// ⚠️ 这个视图**界面上搁置了**（煊：自己都不怎么用），但字段先留着。
    pub my_day_at: Option<String>,
    pub completed_at: Option<String>,
    /// 审批通过的时刻（RFC3339）—— done 条目专用：
    /// `Some` = 已通过，`None` = 待审批。
    ///
    /// ⚠️ 跟 `completed_at` 是两件事：那个记「何时做完」，这个记「人有没有审过」。
    ///    done 可以是待审批的（刚做完还没人看），也可以是已通过的。
    ///    status 离开 done 时自动清掉（跟 completed_at 同一纪律）。
    #[serde(default)]
    pub approved_at: Option<String>,
    /// 谁记的：`'user'` / `'agent:<name>'`
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub sort_order: i64,

    // ══════════════════════════════════════════════════════════
    // 下面两个是**读时补全**的，不落库（煊 2026-10-21）
    // ══════════════════════════════════════════════════════════
    /// 所在列表的名字（`list_id` 为 `None` 或列表已不存在 ⇒ `None`）
    ///
    /// ## ⭐ 为什么加在数据结构上，而不是让调用方自己查
    ///
    /// `list_id` 是 `l2a1b3c4d5` 这种随机串。agent 拿到一串 id
    /// **等于拿到了无法解读的信息** —— 它没法说「『产品设计』里有 3 条」，
    /// 只能说「l2a1b3c4d5 里有 3 条」。
    ///
    /// 人说"分组 JSON 更易理解"，但 agent 一目十行，**嵌套结构只是多一层要走的路**。
    /// 它需要的是<b>每条自解释</b>：这条属于哪儿，名字直接写在旁边。
    ///
    /// ## ⚠️ 这不是"存了两份真相"
    ///
    /// 它**不进 `todo_item` 表**（`INSERT`/`UPDATE` 都不写），每次读的时候
    /// 由 [`crate::todo::attach_children`] 从 `todo_list` 现场 join 出来。
    /// 名字的唯一来源仍只有 `todo_list.name` 一处 —— 没有第二份可漂移。
    #[serde(default)]
    pub list_name: Option<String>,
    /// 所属分组的名字（列表没归组 / 孤儿条目 ⇒ `None`）
    ///
    /// 同上：读时补全，不落库。多这一跳是因为**分组挂在列表上**，
    /// 不在条目上 —— 条目自己并不"知道"它在哪个组。
    #[serde(default)]
    pub group_name: Option<String>,
}

/// ⭐ 废纸篓里的一个**桶** —— 废纸篓界面上一个可折叠的块（v7）。
///
/// | 桶 | `list_in_trash` | `list_id` | `name` |
/// |---|---|---|---|
/// | 被扔掉的列表 | `true` | 列表 id | 列表名 |
/// | 活列表里被单独扔掉的条目 | `false` | 列表 id | 列表名 |
/// | 「未归类」 | `false` | `None` | `None`（前端翻成「未归类」） |
///
/// ⚠️ `list_in_trash` 决定「恢复」走哪条路：
/// 列表桶 ⇒ [`crate::todo::restore_list`]（整桶），
/// 条目桶 ⇒ [`crate::todo::restore_trashed_items`]（把这桶里 `trashed_at` 清回来）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoTrashBucket {
    pub list_id: Option<String>,
    pub name: Option<String>,
    pub list_in_trash: bool,
    pub items: Vec<TodoItem>,
}

/// ⭐ **目录树**：分组 + 各自的列表 + **散落的列表**（`legion_todo_groups` 的数据源）。
///
/// ## 为什么这个返回树形，而 `legion_todo_list` 返回平铺
///
/// 两个 tool 回答的是**不同的问题**：
///
/// | | `legion_todo_list` | `legion_todo_groups` |
/// |---|---|---|
/// | 问 | 「**有哪些事**」 | 「**事放在哪儿**」 |
/// | 筛条件 | 有（status/assignee/…） | 无 |
/// | 树形合适吗 | ❌ 筛完变**空壳森林** | ✅ **结构本身就是答案** |
///
/// 判据：**树形只在「问结构」时成立**。查条目时树形只会让人多走一层。
///
/// ## ⚠️ `ungrouped` 不能丢
///
/// 「没有组」和「未分组」是**同一件事**（煊 2026-10-21：「因为没 group
/// = 未分组，一样能看到」）。所以不另开一个「未分组组」，
/// 而是平铺在 `ungrouped` 这一栏。
///
/// 丢了它的后果：用户新建的列表（还没归组）在 agent 眼里**根本不存在**。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoTree {
    /// 有归属的组（**可能 `lists` 是空的** —— 刚建的组，下面还没放列表）
    pub groups: Vec<TodoGroupNode>,
    /// 没有组 / 组的 id 已失效的列表 —— ⚠️ 必须有这一栏
    pub ungrouped: Vec<TodoListBrief>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoGroupNode {
    pub id: String,
    pub name: String,
    /// ⚠️ **空数组是正常值**（刚建的组就是这样），不是「没数据」
    pub lists: Vec<TodoListBrief>,
}

/// 列表的**精简视图** —— 只给 agent 真正用得上的三样。
///
/// ## ⚠️ 为什么不直接返回 `TodoList`
///
/// `TodoList` 有 `sortOrder` / `createdAt` / `groupId`，对 agent 全是噪音
/// （排序后端已经做了，`groupId` 在外层已经表达了）。
/// 20 个列表 ⇒ 60 个它永远不会读的字段。
///
/// 判据：**这是 API 契约，该按「消费者需要什么」裁**，不是把内部结构直接倒出去。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoListBrief {
    pub id: String,
    pub name: String,
    /// 这个列表里**还没做完**的条目数（`pending` + `doing`）
    ///
    /// ⭐ 这就是「态势」：agent 看列表时就该知道「哪个列表最满、哪个是空的」，
    /// 不用它再逐个去查。
    pub open_count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoStats {
    /// 未在废纸篓里的条目总数
    pub total: i64,
    /// 按状态分（`pending` / `doing` / `done` / `cancelled` **四种都出现**，
    /// 没有的给 0 —— 别让调用方自己补）
    pub by_status: std::collections::BTreeMap<String, i64>,
    /// 按归属分（`"user"` / `"agent:阿呆"` / `""` = 未指派）
    pub by_assignee: std::collections::BTreeMap<String, i64>,
    /// 活着的列表数（不含废纸篓、不含已清空的）
    pub lists: i64,
    /// 分组数（不含废纸篓那个 well-known 组）
    pub groups: i64,
    /// 废纸篓里的**桶**数（v7 起：列表桶 + 条目桶，跟界面同口径）—— **必须报**：
    /// 它既是「该不该提醒用户清理」的依据，也是「id 找不到，可能被删了」的事实基础
    pub trash: i64,
}

/// ⭐ **对 `todo_item` 的唯一查询** —— 所有视图都是它，没有第二种。
///
/// ## 为什么不是 `enum SmartView`
///
/// Redmine 的模型：**issue 是唯一实体，视图只是"一次 query 的结果"**。
///
/// - 「任务 / 重要 / 计划内 / 已分配」= 一组预置条件
/// - 「某个列表」= 条件 `list_id = X`
///
/// 两者**结构上完全等价** ⇒ 没有理由做成两个入口。
/// 加一个「今天到期」视图 = 前端填一个新的 `TodoQuery`，**不用碰 Rust**。
///
/// ## 字段语义
///
/// - `None` = 不限制；`Some(v)` = 要求等于 v（所以 `starred: Some(false)` 是"只看没星标的"）
/// - `include_done = false` ⇒ 只返回 `pending` / `doing`
/// - `include_done = true` ⇒ **不按状态过滤，`done` 和 `cancelled` 都返回**
///   （⚠️ 查出来就交给前端显示，**不许中途丢掉** —— 那是对数据撒谎）
///
/// ## 排序
///
/// **一律按 `created_at DESC`**（2026-10-19 定：不做特殊处理，少一个维度就少一处漂移）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoQuery {
    /// 限定某个列表；`None` = 不限（**孤儿 item 也在结果里**）
    pub list_id: Option<String>,
    /// 只看星标（`Some(true)`）/ 只看没星标的（`Some(false)`）/ 不限（`None`）
    pub starred: Option<bool>,
    /// 只看有截止日期的
    pub has_due: Option<bool>,
    /// 只看已分配的
    pub assigned: Option<bool>,
    /// ⭐ 按**归属者**筛：`Some("agent:阿呆")` = 只看派给阿呆的
    ///
    /// ## ⚠️ 「未指派」**不用这个字段**表达
    ///
    /// 用 `assigned: Some(false)` —— 它已经能表达这件事了。
    ///
    /// 如果这里也约定「空串 = 未指派」，就出现了**两套说同一件事的约定**
    /// （`assigned: Some(false)` 和 `assignee: Some("")`），
    /// 迟早有人用一套、有人用另一套，而它们的行为要一直保持一致。
    ///
    /// ⇒ 这里只有两种意思：`None` = 不限，`Some(v)` = 等于 v。
    pub assignee: Option<String>,
    /// ⭐ 按**创建者**筛：`Some("agent:阿呆")` = 只看阿呆建的。
    ///
    /// 跟 `assignee` 正交：按谁建的查 ≠ 按谁负责查。编码同样是 `agent:<name>` / `user`。
    /// 这是**只读筛选**，不是身份注入 —— `legion_todo_list` 用它回答「我建过哪些」。
    pub created_by: Option<String>,
    /// 是否包含已结束（`done` + `cancelled`）
    #[serde(default)]
    pub include_done: bool,
}

/// 新建/更新条目时的入参。
///
/// ⚠️ 和时间戳字段**刻意分开**：入参里没有 `created_at` / `updated_at` / `id`，
/// 那些由 repo 独占赋值 —— **模型连「传了被丢弃」的机会都没有**。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItemInput {
    pub list_id: Option<String>,
    pub content: String,
    /// 初始正文 —— 有值就落成**第一条** `todo_note`
    ///
    /// ⚠️ 这里保留 `note`（单数）而不改成 `notes`：
    /// 「新建时顺手写一段」和「往已有条目上追加」是两个动作，
    /// 新建只会产生一条，用数组表达反而让调用方要自己造 id / 时间戳。
    pub note: Option<String>,
    /// 初始标签（自由字符串，⚠️ 没有定义表）
    pub tags: Option<Vec<String>>,
    pub starred: Option<bool>,
    pub assignee: Option<String>,
    pub due_at: Option<String>,
    /// 初始状态（#1442）。`None` = pending —— 新建的默认态。
    ///
    /// ⚠️ 只有 `pending` / `doing` / `done` 合法；`cancelled` 是软删除，
    ///    新建不该能直接建出一个「已消失」的条目（那要走 `delete`）。
    ///    校验在工具层（`write.rs`），这里只负责落地。
    pub status: Option<TodoStatus>,
    pub created_by: Option<String>,
}

/// 改某一条笔记（`updateNote` 动作的入参）。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoNoteUpdate {
    pub id: String,
    pub body: String,
}

/// 追加一条笔记（`addNote` 动作的入参）。
///
/// ⚠️ 从「只给正文的字符串」升级成结构体，因为 v4 起要带 `author`。
///
/// ## 为什么 `author` 不做成 `Option`
///
/// 漏写 author ⇒ 笔记变成"匿名"，而这正是 v4 要解决的问题。
/// 做成必填，编译器帮你在所有调用点查一遍 —— **不用靠人记得**。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoNoteInput {
    /// md 正文
    pub body: String,
    /// 谁写的 —— `"user"` / `"agent:<name>"`
    ///
    /// ⚠️ **不让前端凭空填**：这个值必须是壳/适配器注入的（它知道当前是谁在调）。
    /// 前端自报 `"user"` 就等于 agent 能冒充人类 —— 虽然目前没有恶意动机，
    /// 但"身份的来源"只该有一处。
    pub author: String,
}

/// 更新条目 —— **只带要改的字段**（`None` = 不改）。
///
/// ## ⚠️ 为什么笔记拆成三个动作，而不是一个 `note: Option<String>`
///
/// 笔记已经是**独立表**了，一行一条。于是「改」这件事天生有三个语义：
///
/// | 动作 | 语义 | 为什么不能用同一个字段表达 |
/// |---|---|---|
/// | `add_note` | **追加**一条 | 只给正文，id / 时间戳由 repo 生成 |
/// | `update_note` | 改**指定**那条 | 必须带 id，否则改谁？ |
/// | `delete_note` | 删**指定**那条 | 只给 id，没有正文 |
///
/// 塞进一个 `Option<String>` 里就得靠约定（空串=删？），那是隐式协议 —— 迟早错。
/// 拆成三个 `Option` 之后，**每个动作的参数形状都不一样**，编译器帮你查。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItemPatch {
    pub content: Option<String>,
    /// 追加一条笔记（正文 + 作者）
    pub add_note: Option<TodoNoteInput>,
    /// 改某一条笔记（id + 新正文）
    pub update_note: Option<TodoNoteUpdate>,
    /// 删某一条笔记（id）
    pub delete_note: Option<String>,
    /// 标签**全量替换**（`Some(vec![])` = 清空，`None` = 不动）
    ///
    /// ⚠️ 为什么是替换不是增量：标签是「这条待办现在有哪些标签」的**快照**，
    /// 增量（加/删单个）会让调用方必须知道当前状态才能正确操作 —— 多一个会漂的真相。
    /// 而且一屏标签就几个，全量的代价可以忽略。
    pub tags: Option<Vec<String>>,
    pub status: Option<TodoStatus>,
    /// 审批：**`true` = 标记通过（repo 填 approved_at），`false` = 清除**。
    ///
    /// ⚠️ 布尔而非时间戳：时间戳由 repo 生成，模型连「传错时间」的机会都没有 ——
    ///    跟 `completed_at` 同一纪律。agent 的 update 路径在 `may_update_as` 挡这个字段。
    pub approved: Option<bool>,
    pub starred: Option<bool>,
    pub assignee: Option<String>,
    pub due_at: Option<String>,
    pub list_id: Option<String>,
}

// ─────────────────────── 纯函数（可单测，无 IO） ───────────────────────

/// 生成一个 id。
///
/// ⚠️ **不用自增整数**：导出、同步、多台机器合并时会撞。
/// 这里用「时间戳 + 随机」而不是引 uuid 依赖 —— 够用且零依赖。
/// 排序不看它（看 `sort_order` / `created_at`），所以可读性不重要。
pub fn new_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // 简单的 xorshift 拿点随机性（不引 rand：这里不需要密码学强度）
    let mut x = nanos as u64 ^ (std::process::id() as u64) << 32;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    format!("t{nanos:x}{:04x}", (x & 0xffff) as u16)
}

/// 现在（RFC3339，本地时区偏移）。
pub fn now() -> String {
    // 只依赖 std：秒级精度够了（UI 上展示到分钟）
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    fmt_rfc3339(secs as i64)
}

/// 秒级时间戳 → RFC3339（UTC）。纯函数，可单测。
///
/// ⚠️ 用 UTC 而不是本地时区：**存储统一 UTC，显示时才转本地**。
/// 混着存会在跨时区/夏令时炸。
fn fmt_rfc3339(secs: i64) -> String {
    // 手算公历（不引 chrono：这里只需要一个方向的转换）
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (h, mi, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);

    // 1970-01-01 起的天数 → 年月日（Howard Hinnant 的算法）
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };

    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// `dueAt` 的**写入口径**（#1767）—— 把「截止」归一成存库形态：UTC 的 RFC3339 毫秒串。
///
/// | 输入 | 落库 | 为什么 |
/// |---|---|---|
/// | `2026-12-25`（裸日期） | 当天**本地 00:00** 的 UTC（东八区 = `2026-12-24T16:00:00.000Z`） | agent 说「25 号到期」指的是**本地那一天**；跟日期选择器 `dateInputToIso()` 写出来的同形 |
/// | RFC3339（`…Z` / `+08:00`） | 同一瞬间的 UTC 毫秒串 | 写的是**时刻**，不是日历日 |
/// | 空串 / 纯空白 | `None`（清空） | 跟 `assignee` / `listId` 的「空串清空」一致 |
/// | 认不出来 | `Err` | 原样落库 UI 会**静默**显示成另一天：`2026-12-09T23:59:59Z` 在东八区是 12-10 07:59 ⇒ 显示 12-10 |
///
/// ⚠️ 只认两种写法：`YYYY-MM-DD` 或带偏移的 RFC3339（如 `2026-12-25T10:00:00+08:00`）。
/// 不带偏移的 `…T00:00:00` 会被拒 —— 那正是「差一天」的来源（不知道写的是哪个时区的零点）。
pub fn normalize_due_at(raw: &str) -> Result<Option<String>, String> {
    use chrono::{DateTime, Local, NaiveDate, SecondsFormat, TimeZone, Utc};

    let s = raw.trim();
    if s.is_empty() {
        return Ok(None);
    }

    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let Some(naive) = d.and_hms_opt(0, 0, 0) else {
            return Err(format!("`{raw}` 不是合法的日期"));
        };
        let local = match Local.from_local_datetime(&naive) {
            chrono::LocalResult::Single(dt) => dt,
            // 夏令时「重叠」的 00:00（极少见）：取较早的那一次
            chrono::LocalResult::Ambiguous(a, _) => a,
            // 夏令时「跳过」的 00:00：本地不存在这个时刻
            chrono::LocalResult::None => {
                return Err(format!("`{raw}` 这个本地日期没有 00:00（夏令时跳变）"))
            }
        };
        return Ok(Some(
            local
                .with_timezone(&Utc)
                .to_rfc3339_opts(SecondsFormat::Millis, true),
        ));
    }

    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(Some(
            dt.with_timezone(&Utc)
                .to_rfc3339_opts(SecondsFormat::Millis, true),
        ));
    }

    Err(format!(
        "`{raw}` 看不懂 —— 只认两种写法：`YYYY-MM-DD`（本地日历日，推荐）\
         或带偏移的 RFC3339（如 `2026-12-25T10:00:00+08:00`）"
    ))
}

/// 「谁记的 / 分给谁」的两种取值。
pub const ASSIGNEE_USER: &str = "user";

/// `agent:<name>` 形式（跟 `'user'` 并列）。
pub fn assignee_agent(name: &str) -> String {
    format!("agent:{name}")
}

/// 从 assignee 里取 agent 名（用户自己 = `None`）。
pub fn assignee_agent_name(assignee: &str) -> Option<&str> {
    assignee.strip_prefix("agent:")
}

/// 删一条待办的结果 —— **三态，不是 `bool`**。
///
/// ## 为什么不能是 `bool`
///
/// `false` 有两种完全不同的意思：
///
/// | 实际发生了什么 | `bool` 说什么 | 该说什么 |
/// |---|---|---|
/// | 这条本来就不存在 | `false` | 「没有这条」 |
/// | 这条存在，是 `<谁>` 建的，你不能删 | `false` | 「这是 `<谁>` 的，删不了」 |
///
/// 合成一个 `false` 就是**静默失效**：agent 会以为「id 写错了」而换一个 id 再试、
/// 或者重试同一个 id，**永远不知道自己是被拒了**。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum DeleteOutcome {
    /// 已软删（状态置 `cancelled`，数据一行不丢，随时能改回来）
    Deleted,
    /// 这条本来就不存在
    NotFound,
    /// 存在，但不是调用方建的 —— **明确拒绝**（带上真正的主人，好让调用方去说）
    NotOwner {
        /// 真正建它的人：`"user"` / `"agent:<name>"`
        ///
        /// ⚠️⚠️ **`rename` 不能省**（2026-12-03 踩过）：枚举上的
        /// `rename_all = "camelCase"` 只改**变体名**，**不改变体里的字段名**。
        /// 少了这一行，序列化出来的是 `created_by`，而前端 TS 里写的是
        /// `createdBy` —— 两边静静不一致（TS 只在编译期把关、mock 不走 serde，
        /// 两道门都拦不住）。`delete_outcome_serializes_with_kind_tag` 打的就是它。
        #[serde(rename = "createdBy")]
        created_by: String,
    },
}

/// agent 走 `update` 时被软闸挡住的两种理由 —— **不是 `bool`**。
///
/// ## 为什么不是 `bool`
///
/// 同 [`DeleteOutcome`] 那条判据，但更狠一点：这两种病**下一步该去的地方也不一样** ——
/// 一个该去 `legion_todo_delete`，一个该去 `legion_todo_claim`。
/// 合成一个 `false` 之后，agent 只知道「不让改」，它最可能的反应是**换一种改法绕** ——
/// 那恰恰是这两道闸要防的事。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateRefusal {
    /// 想把状态设成 `cancelled` —— 那是「收起」，只有 `legion_todo_delete` 一个入口。
    UseDelete,
    /// 想把自己的名字填进 `assignee` —— 那是「认领」，只有 `legion_todo_claim` 一个入口。
    UseClaim,
    /// 想设 `approved` —— 审批是人的动作，agent 没有这条入口。
    UseReview,
}

/// agent 的 `update` 走完之后是什么结果 —— 三态，理由同 [`DeleteOutcome`]。
///
/// ⚠️ 它**不能** derive `PartialEq` —— [`TodoItem`] 自己没实现。
/// 测试里用 `matches!` / 模式匹配断，别为了好写去给 `TodoItem` 加 `PartialEq`
/// （那会给一个 20 多字段的大结构强加一份语义不明的相等定义）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum UpdateOutcome {
    /// 改成这样了（**回读**过的那份，不是内存里拼的）
    Updated(Box<TodoItem>),
    /// 这条本来就不存在
    NotFound,
    /// 存在，但这个动作不该从这条路进来（带上该走哪条）
    Refused {
        /// ⚠️ 字段名 `reason` 是单词，`rename_all` 对它没有影响 —— 但**别因此以为
        /// 变体字段都自动 camelCase**：枚举上的 `rename_all` 只改**变体名**。
        /// 踩过的坑见 [`DeleteOutcome::NotOwner::created_by`]。
        reason: UpdateRefusal,
    },
}

/// 统一信封里的第三格：**这个动作改了什么**（`docs/tool-design.md` §0.5.4）。
///
/// ## 为什么不是 `{ok:true, message}`
///
/// 光说「成功了」，agent 还得再调一次读接口才知道改成了什么 ——
/// 一次写变两次调用，中间还有别人插手的窗口。
///
/// ## ⚠️ 只报**真变了的**
///
/// 没改的字段列进去是噪音：agent 会以为那是「这次动过的地方」。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedField {
    /// 字段名，跟 DTO 的 camelCase 一致（`assignee` / `dueAt` / `listId` …）
    pub field: String,
    /// 改之前的值 —— **新建时是 `null`**（从无到有）
    pub from: serde_json::Value,
    /// 改之后的值
    pub to: serde_json::Value,
}

/// 把一条待办的**前后两态**转成 `changed`。
///
/// ## 为什么住在 domain 而不是工具层
///
/// 它是**纯函数、无 IO**（跟 [`may_delete`] / [`may_update_as`] 同一类），
/// 而且五个写工具（`add` / `update` / `note` / `claim` / `delete`）全都要用。
/// 放进 `legion-ides` 就是同一份差分写五遍，然后各自漂。
///
/// ## `before: None` = 新建
///
/// 每一项的 `from` 都是 `null`，并额外带上 `createdBy`（作者是事实，建的时候就定了）。
pub fn diff_items(before: Option<&TodoItem>, after: &TodoItem) -> Vec<ChangedField> {
    use serde_json::Value;

    fn text(v: &Option<String>) -> Value {
        v.as_ref()
            .map(|s| Value::String(s.clone()))
            .unwrap_or(Value::Null)
    }
    fn strings(v: &[String]) -> Value {
        Value::Array(v.iter().map(|s| Value::String(s.clone())).collect())
    }

    let mut out: Vec<ChangedField> = Vec::new();
    let mut push = |field: &str, from: Value, to: Value| {
        if from != to {
            out.push(ChangedField {
                field: field.to_string(),
                from,
                to,
            });
        }
    };

    let b = before;
    push(
        "content",
        b.map(|x| Value::String(x.content.clone()))
            .unwrap_or(Value::Null),
        Value::String(after.content.clone()),
    );
    push(
        "status",
        b.map(|x| Value::String(x.status.as_str().to_string()))
            .unwrap_or(Value::Null),
        Value::String(after.status.as_str().to_string()),
    );
    push(
        "approved",
        b.map(|x| text(&x.approved_at)).unwrap_or(Value::Null),
        text(&after.approved_at),
    );
    push(
        "assignee",
        b.map(|x| text(&x.assignee)).unwrap_or(Value::Null),
        text(&after.assignee),
    );
    push(
        "listId",
        b.map(|x| text(&x.list_id)).unwrap_or(Value::Null),
        text(&after.list_id),
    );
    push(
        "dueAt",
        b.map(|x| text(&x.due_at)).unwrap_or(Value::Null),
        text(&after.due_at),
    );
    push(
        "starred",
        b.map(|x| Value::Bool(x.starred)).unwrap_or(Value::Null),
        Value::Bool(after.starred),
    );
    push(
        "tags",
        b.map(|x| strings(&x.tags)).unwrap_or(Value::Null),
        strings(&after.tags),
    );
    // ⚠️ 笔记只报**条数**，不报全文 —— changed 是态势，不是内容搬运。
    push(
        "notes",
        b.map(|x| Value::Number(x.notes.len().into()))
            .unwrap_or(Value::Null),
        Value::Number(after.notes.len().into()),
    );
    push(
        "createdBy",
        b.map(|x| Value::String(x.created_by.clone()))
            .unwrap_or(Value::Null),
        Value::String(after.created_by.clone()),
    );

    out
}

/// ⭐ **谁能删这条** —— 全仓唯一判据，人 / agent 两个入口都走它。
///
/// | `actor` | `created_by` | 能不能删 |
/// |---|---|---|
/// | `user` | 任何 | ✅ **人是全权的**（他自己的东西，他做主） |
/// | `agent:a` | `agent:a` | ✅ 自己建的 |
/// | `agent:a` | `agent:b` | ❌ 别人建的 |
/// | `agent:a` | `user` | ❌ **用户记的，agent 不该删** |
///
/// ## 为什么这只是一道「软闸」而不是权限系统
///
/// 煊 2026-12-03：不做重权限管理（那至少是 redmine 级别，还得给调度台开一个
/// 「去哪儿设这些权限」的地方，注意力又回去了）。agent 之间**本来就共用一个数据层**,
/// 区分彼此靠的是 scope 指定 + 回显实体 id，**不是隔离**。
///
/// 所以这里只挡一件事：**A 不能把 B 的活从表里抹掉**。
///
/// ⚠️ 2026-12-03 实测过一条旁路：只管 `delete` 是不够的 —— agent 删不掉别人的，
/// 但能用 `update` 把别人的设成 `cancelled`（界面上和删掉一模一样）。
/// 那道口子由 [`may_update_as`] 收，判据同样是「一个动作一个入口」。
/// 还挡不住的一并写在明面上（`docs/design.md` 的 D17「十七-4」）。
///
/// ## 为什么 `actor` 是字符串而不是枚举
///
/// 编码跟 [`TodoItem::created_by`] / [`TodoNote::author`] **同一套**
/// （`"user"` / `"agent:<name>"`）。同一个概念在这儿换一种表示法，
/// 迟早要在某处写转换、然后漏一处。
pub fn may_delete(actor: &str, created_by: &str) -> bool {
    actor == ASSIGNEE_USER || actor == created_by
}

/// ⭐ **这个动作该不该从 `update` 这条路进来** —— 全仓唯一判据。
///
/// ## 它挡的是两件具体的事，不是「权限」
///
/// 2026-12-03 实测（一次性探针，验完已删）：第一阶段的软闸只管了 `delete`，
/// `update` 旁边敞着两条：
///
/// 1. **`status: cancelled`** —— agent 删不掉别人的，但能把别人的「收起」。
///    数据还在、能改回来，可**在界面上「这条消失了」和删掉一模一样**。
/// 2. **`assignee: 自己`** —— 不经过 `claim` 就把别人的活接管到自己名下，
///    连 `claim` 那条「`changed.from` 回显原主人」的态势都绕掉了。
///
/// 判据不是「agent 能不能改这条」（那不是本仓库的事），而是
/// **「这个动作该不该从这条路进来」**：一个动作一个入口，闸才只需要守一处。
///
/// ## ⚠️ 只挡「改成自己」，不挡派活
///
/// `assignee: 别人` / `assignee: user`（退回给用户）都是正常派活，放行。
///
/// ## 人是全权的
///
/// `actor == "user"` 一律放行 —— 他手上没有「入口」可选，界面就是他的入口。
pub fn may_update_as(actor: &str, patch: &TodoItemPatch) -> Option<UpdateRefusal> {
    if actor == ASSIGNEE_USER {
        return None;
    }
    if patch.status == Some(TodoStatus::Cancelled) {
        return Some(UpdateRefusal::UseDelete);
    }
    if patch.assignee.as_deref() == Some(actor) {
        return Some(UpdateRefusal::UseClaim);
    }
    // 审批是人的动作：通过/打回都从人类界面进来，agent 的 update 不许设 approved。
    if patch.approved.is_some() {
        return Some(UpdateRefusal::UseReview);
    }
    None
}

// ═════════════════════ 派活通知（2026-12-04 阶段四）═════════════════════

/// 一条待办被改动之后，**该通知谁、说什么** —— 全仓唯一判据。
///
/// # 为什么这个判据该住在 core
///
/// 跟 [`may_update_as`] 同一个理由：**同一件事只能有一处定义**。
/// 而它确实有两拨不同的调用方：
///
/// | 谁在改 | 从哪进来 |
/// |---|---|
/// | 人 | 前端 IPC（`todo_cmds.rs`） |
/// | agent | 平台工具（`todo_tool/write.rs`） |
///
/// 判据写在 ides 或壳里，人那条路要么抄一份、要么干脆不发 —— 两条路分叉。
///
/// # 判据
///
/// ```text
/// 收件人 = { after.assignee, after.created_by }
///         − { actor }                 ← 自己改的不用通知自己
///         ∩ { "user", "agent:*" }       ← 只认这两种身份编码
/// ```
///
/// ⚠️ **用 `after` 不用 `before`**：派活走了之后，**新主人**要知道。
/// 原主人如果还是 `created_by`，他本来就在集合里；如果他只剩 `assignee`
/// 而这个字段被改掉了 —— 那时候他确实不该再收到「你的活被改了」，
/// 因为他已经不是它的主人了。
///
/// # ⚠️ 为什么 `user` 也在收件人里
///
/// 煊 2026-12-04 拍：**用户自己建的活被别人动过，他要收到**。
/// 这条量不小（用户是大多数待办的 author），但这不是可以提前优化的东西 ——
/// 「只通知 assignee」是**另一种判据**，要改得另拍，不能在这里悄悄缩窄。
///
/// # ⚠️ 哪些变化值得叫醒人（2026-12-06 加的触发门）
///
/// 收件人算对了不等于该发。光是追加笔记（`notes: 5→6`）也发一封信，
/// 等于把传呼中心当日志表 —— 而 agent 干活时改待办是高频动作。
/// 所以先用 [`has_notifiable_change`] 过一道：**只有任务态势真的变了才发**，
/// 归档类小改（笔记 / 标签 / 星标 / 分组 / 作者）静默。
///
/// 这是「触发门」不是「内容过滤」：`changed` 仍完整来自 [`diff_items`]，
/// 一封信里该报什么报什么，只是决定是否发。白名单而非黑名单 ——
/// 将来新增字段默认静默，不会悄悄再来一轮通知风暴。
///
/// # 返回什么
///
/// 身份串（`"user"` / `"agent:t1"`），**不是地址** ——
/// 地址是投递层的事，core 不知道 `@legion.local` 存在。
/// 转地址在 `legion-ides::todo_notify`。
///
/// ⚠️ 只 `PartialEq` 不 `Eq`：`ChangedField` 里的 `serde_json::Value`
/// 只有 `PartialEq`（`Value::Number` 含浮点）。为了一个 derive 去改 diff 的类型不值得。
#[derive(Debug, Clone, PartialEq)]
pub struct TodoNotice {
    /// 该通知谁（已去重、已排序 —— 排序是为了确定性，不是语义）
    pub recipients: Vec<String>,
    /// 变了什么。直接来自 [`diff_items`]，**不另算一份**
    pub changed: Vec<ChangedField>,
}

/// 哪些字段的变化**值得叫醒收件人**。
///
/// 任务态势变了（状态 / 派活 / 审批 / 内容 / 期限）才发；
/// 归档类小改（笔记 / 标签 / 星标 / 分组 / 作者）静默 —— 那些从正文里看一眼就有，
/// 不值得为它单独叫醒一个人。'user' 是大多数待办的 author，量本来就大，
/// 这道门挡的是「agent 每次记笔记都给 author 发一封」那种噪声。
///
/// 字段名跟 [`diff_items`] 的 `push` 逐字一致（camelCase）。
/// ⚠️ 白名单：新增字段默认**静默**，要让它触发通知得显式加进来。
pub const NOTIFIABLE_FIELDS: &[&str] = &["content", "status", "approved", "assignee", "dueAt"];

/// `changed` 里有没有任一字段属于 [`NOTIFIABLE_FIELDS`]。
///
/// 纯函数，单独可测。空 `changed`（幂等写入）自然是 `false`。
pub fn has_notifiable_change(changed: &[ChangedField]) -> bool {
    changed
        .iter()
        .any(|c| NOTIFIABLE_FIELDS.contains(&c.field.as_str()))
}

/// 算一次写入的通知。`None` = **什么都不用发**。
///
/// 三种「不用发」被合成一个 `None`，因为对调用方来说处置完全一样（什么都不做）：
///
/// | 情况 | 为什么 |
/// |---|---|
/// | 没有字段变化 | 幂等写入。跟 `notify_changed` 那条「`changed: []` 不叫」同一条判据 |
/// | 只有归档类小改 | 触发门 [`has_notifiable_change`] 判定不值得叫醒人 |
/// | 算出来的收件人是空的 | 自己改自己的 / 便条没人收 —— 发了也是对自己的噪音 |
///
/// ⚠️ 合成一个 `None` 的风险是「分不清为什么没发」。这里接受它，因为
/// **两边都不该产生任何可观测动作**；真正需要区分的是「发了但失败了」，那是另一层。
pub fn notice_for(before: Option<&TodoItem>, after: &TodoItem, actor: &str) -> Option<TodoNotice> {
    let changed = diff_items(before, after);
    if changed.is_empty() || !has_notifiable_change(&changed) {
        return None;
    }

    let mut set = std::collections::BTreeSet::new();
    for who in [after.assignee.as_deref(), Some(after.created_by.as_str())]
        .into_iter()
        .flatten()
    {
        if !is_notifiable_identity(who) || who == actor {
            continue;
        }
        set.insert(who.to_string());
    }

    if set.is_empty() {
        return None;
    }
    Some(TodoNotice {
        recipients: set.into_iter().collect(),
        changed,
    })
}

/// `"user"` / `"agent:<非空>"` —— 跟 `assignee` 的编码同一套。
///
/// ⚠️ 这里在**守一道真实的闸**：库里那个列是 `TEXT`，没有任何约束保证
/// 它一定是这两种形态。一个空串 / 一个裸名字（`"阿呆"`）能落库，
/// 而拿它去拼地址会拼出 `@legion.local` 或 `阿呆@legion.local` ——
/// 一个投不出去、一个直接不合法。守在这里比守在每个调用方便宜。
fn is_notifiable_identity(s: &str) -> bool {
    if s == ASSIGNEE_USER {
        return true;
    }
    matches!(assignee_agent_name(s), Some(name) if !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_roundtrip() {
        for s in [
            TodoStatus::Pending,
            TodoStatus::Doing,
            TodoStatus::Done,
            TodoStatus::Cancelled,
        ] {
            assert_eq!(TodoStatus::parse(s.as_str()), Some(s));
        }
    }

    #[test]
    fn unknown_status_is_none_not_panic() {
        // 库里可能是未来版本写的值 —— 不 panic 是纪律
        assert_eq!(TodoStatus::parse("archived"), None);
    }

    #[test]
    fn ids_are_unique_enough() {
        let a = new_id();
        let b = new_id();
        assert_ne!(a, b);
        assert!(a.starts_with('t'));
    }

    #[test]
    fn rfc3339_epoch() {
        assert_eq!(fmt_rfc3339(0), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn rfc3339_known_time() {
        // 2026-10-18T22:49:00Z
        assert_eq!(fmt_rfc3339(1_792_363_740), "2026-10-18T22:49:00Z");
    }

    #[test]
    fn now_looks_like_rfc3339() {
        let n = now();
        assert_eq!(n.len(), 20, "got {n}");
        assert!(n.ends_with('Z'));
        assert_eq!(&n[4..5], "-");
        assert_eq!(&n[10..11], "T");
    }

    // ═══════════════ IPC 契约形状（⚠️ 快通道发现不了这类 bug）═══════════════
    //
    // 2026-10-18 慢通道实测炸了：`tauri-adapter` 只转**命令名**，不转参数名，
    // 而 domain 的字段是 snake_case、前端传的是 camelCase
    // ⇒ 前端读到的 `listId` 是 undefined，`listTodoItems` 直接缺参数报错。
    //
    // ⚠️ **快通道永远发现不了这个**：mock 是手写的 JS 对象，天然 camelCase。
    // 所以只能在 Rust 侧用测试钉住序列化形状。

    #[test]
    fn dto_serializes_as_camel_case() {
        let it = TodoItem {
            id: "i1".into(),
            list_id: Some("l1".into()),
            content: "x".into(),
            notes: vec![],
            tags: vec![],
            status: TodoStatus::Pending,
            starred: false,
            assignee: None,
            due_at: Some("2026-10-20T00:00:00Z".into()),
            my_day_at: None,
            completed_at: None,
            approved_at: None,
            created_by: "user".into(),
            created_at: "2026-10-18T00:00:00Z".into(),
            updated_at: "2026-10-18T00:00:00Z".into(),
            sort_order: 0,
            list_name: None,
            group_name: None,
        };
        let v = serde_json::to_value(&it).unwrap();
        let obj = v.as_object().unwrap();

        // 前端按这些名字读 —— 少一个就是"界面上一片空白"
        for k in [
            "listId",
            "dueAt",
            "myDayAt",
            "completedAt",
            "createdBy",
            "createdAt",
            "updatedAt",
            "sortOrder",
        ] {
            assert!(
                obj.contains_key(k),
                "序列化缺字段 {k}（前端读到 undefined）"
            );
        }
        // 不能再出现 snake_case 的键
        for k in [
            "list_id",
            "due_at",
            "created_by",
            "created_at",
            "sort_order",
        ] {
            assert!(!obj.contains_key(k), "不该出现 snake_case 键 {k}");
        }
    }

    #[test]
    fn dto_deserializes_from_camel_case() {
        // 前端传的是这个形状（`TodoItemInput`）
        let input: TodoItemInput = serde_json::from_value(serde_json::json!({
            "content": "帮我记一下",
            "listId": "l1",
            "dueAt": "2026-10-20T00:00:00Z",
            "createdBy": "agent:adai"
        }))
        .unwrap();

        assert_eq!(input.content, "帮我记一下");
        assert_eq!(
            input.list_id.as_deref(),
            Some("l1"),
            "listId 没解进来 ⇒ 变成孤儿"
        );
        assert_eq!(input.due_at.as_deref(), Some("2026-10-20T00:00:00Z"));
        assert_eq!(input.created_by.as_deref(), Some("agent:adai"));
    }

    #[test]
    fn patch_deserializes_from_camel_case() {
        let patch: TodoItemPatch = serde_json::from_value(serde_json::json!({
            "status": "done",
            "dueAt": "2026-10-20T00:00:00Z",
            "listId": "l2"
        }))
        .unwrap();
        assert_eq!(patch.status, Some(TodoStatus::Done));
        assert_eq!(patch.due_at.as_deref(), Some("2026-10-20T00:00:00Z"));
        assert_eq!(patch.list_id.as_deref(), Some("l2"));
    }

    /// ⭐ 笔记的三个动作 + 标签，前端按这些键名传 —— **少一个就是"点了没反应"**。
    #[test]
    fn patch_note_actions_deserialize_from_camel_case() {
        let patch: TodoItemPatch = serde_json::from_value(serde_json::json!({
            "addNote": { "body": "追加一条", "author": "user" },
            "updateNote": { "id": "n1", "body": "改这条" },
            "deleteNote": "n2",
            "tags": ["a", "b"]
        }))
        .unwrap();
        let an = patch.add_note.as_ref().expect("addNote 没解进来");
        assert_eq!(an.body, "追加一条");
        assert_eq!(an.author, "user");
        let nu = patch.update_note.as_ref().expect("updateNote 没解进来");
        assert_eq!(nu.id, "n1");
        assert_eq!(nu.body, "改这条");
        assert_eq!(patch.delete_note.as_deref(), Some("n2"));
        assert_eq!(patch.tags, Some(vec!["a".to_string(), "b".to_string()]));

        // ⚠️ 旧的 `note` 键**不该再被认识** —— 静默接受它 = 前端以为改了、其实没改
        let legacy: TodoItemPatch = serde_json::from_value(serde_json::json!({
            "note": "旧写法"
        }))
        .unwrap();
        assert!(legacy.add_note.is_none());
    }

    #[test]
    fn item_serializes_notes_and_tags() {
        let it = TodoItem {
            id: "i1".into(),
            list_id: None,
            content: "x".into(),
            notes: vec![TodoNote {
                id: "n1".into(),
                item_id: "i1".into(),
                body: "正文".into(),
                author: "agent:阿呆".into(),
                created_at: "2026-10-21T00:00:00Z".into(),
                sort_order: 0,
            }],
            tags: vec!["rust".into()],
            status: TodoStatus::Pending,
            starred: true,
            assignee: None,
            due_at: None,
            my_day_at: None,
            completed_at: None,
            approved_at: None,
            created_by: "user".into(),
            created_at: "2026-10-21T00:00:00Z".into(),
            updated_at: "2026-10-21T00:00:00Z".into(),
            sort_order: 0,
            list_name: None,
            group_name: None,
        };
        let v = serde_json::to_value(&it).unwrap();
        assert_eq!(v["notes"][0]["itemId"], "i1");
        assert_eq!(v["notes"][0]["body"], "正文");
        assert_eq!(v["notes"][0]["sortOrder"], 0);
        assert_eq!(v["tags"][0], "rust");
        assert!(
            !v.as_object().unwrap().contains_key("note"),
            "不该再吐 note 单列"
        );
    }

    /// 旧后端吐的数据没有 notes / tags —— 前端读到 undefined 会炸。
    /// `#[serde(default)]` 让它退化成空数组。
    #[test]
    fn item_tolerates_missing_children() {
        let it: TodoItem = serde_json::from_value(serde_json::json!({
            "id": "i1",
            "content": "x",
            "status": "pending",
            "starred": false,
            "createdBy": "user",
            "createdAt": "2026-10-21T00:00:00Z",
            "updatedAt": "2026-10-21T00:00:00Z",
            "sortOrder": 0
        }))
        .unwrap();
        assert!(it.notes.is_empty());
        assert!(it.tags.is_empty());
    }

    #[test]
    fn list_and_group_serialize_as_camel_case() {
        let l = TodoList {
            id: "l1".into(),
            name: "产品设计".into(),
            group_id: Some("g1".into()),
            sort_order: 2,
            created_at: "2026-10-18T00:00:00Z".into(),
            open_count: 3,
        };
        let v = serde_json::to_value(&l).unwrap();
        let obj = v.as_object().unwrap();
        for k in ["groupId", "sortOrder", "createdAt", "openCount"] {
            assert!(obj.contains_key(k), "TodoList 缺 {k}");
        }

        let g = TodoGroup {
            id: "g1".into(),
            name: "工作".into(),
            sort_order: 0,
            created_at: "2026-10-18T00:00:00Z".into(),
        };
        let gv = serde_json::to_value(&g).unwrap();
        assert!(gv.as_object().unwrap().contains_key("sortOrder"));
    }

    #[test]
    fn assignee_helpers() {
        assert_eq!(assignee_agent("adai"), "agent:adai");
        assert_eq!(assignee_agent_name("agent:adai"), Some("adai"));
        assert_eq!(assignee_agent_name("user"), None);
    }

    /// ⭐⭐ 软闸判据的**全表** —— 四种组合一个不漏。
    ///
    /// 这是纯函数，所以四种都能直接断。仓储层那几条测的是「真去库里看一下」；
    /// 这条测的是【判据本身】—— 两个都要，少一个都不算钉住。
    #[test]
    fn may_delete_covers_all_four_cases() {
        // ① 人删任何
        assert!(may_delete(ASSIGNEE_USER, ASSIGNEE_USER));
        assert!(may_delete(ASSIGNEE_USER, "agent:adai"));

        // ② agent 删自己建的
        assert!(may_delete("agent:adai", "agent:adai"));

        // ③ agent 删别的 agent 建的
        assert!(!may_delete("agent:adai", "agent:t1"));

        // ④ agent 删用户建的
        assert!(!may_delete("agent:adai", ASSIGNEE_USER));
    }

    /// `DeleteOutcome` 过 IPC 后的形状 —— 前端靠这个 discriminant 分支。
    ///
    /// ⚠️ 钉住 `kind` 字段和 camelCase：改 `serde` 属性会让前端静默拿到
    /// `undefined`（TS 只在编译期把关，快通道跑 mock 拦不住）。
    #[test]
    fn delete_outcome_serializes_with_kind_tag() {
        let v = serde_json::to_value(DeleteOutcome::Deleted).unwrap();
        assert_eq!(v["kind"], "deleted");

        let v = serde_json::to_value(DeleteOutcome::NotFound).unwrap();
        assert_eq!(v["kind"], "notFound");

        let v = serde_json::to_value(DeleteOutcome::NotOwner {
            created_by: "agent:t1".into(),
        })
        .unwrap();
        assert_eq!(v["kind"], "notOwner");
        assert_eq!(v["createdBy"], "agent:t1");
    }
    // ═══════════════ 派活通知：该通知谁（阶段四）═══════════════

    /// 一条待办的最小形态。只填判据用得到的两个字段，其余给中性值 ——
    /// 目的是让下面每一格**只改它要验的那个字段**，一眼看出变量是哪个。
    fn item(assignee: Option<&str>, created_by: &str) -> TodoItem {
        TodoItem {
            id: "i1".into(),
            list_id: None,
            content: "写文档".into(),
            notes: vec![],
            tags: vec![],
            status: TodoStatus::Pending,
            starred: false,
            assignee: assignee.map(str::to_string),
            due_at: None,
            my_day_at: None,
            completed_at: None,
            approved_at: None,
            created_by: created_by.into(),
            created_at: "2026-12-04T00:00:00Z".into(),
            updated_at: "2026-12-04T00:00:00Z".into(),
            sort_order: 0,
            list_name: None,
            group_name: None,
        }
    }

    /// ⭐⭐ **收件人那张表逐格过。**
    ///
    /// 每一格写死的期望都是煊 2026-12-04 拍的那句话的直接翻译：
    /// 「todo 数据变化只针对 assignee 和 author 投递通知」。
    #[test]
    fn notice_recipients_table() {
        // 格 1：user 建、派给 adai ⇒ 只有 adai 收到（user 不自己通知自己）
        let n = notice_for(
            Some(&item(None, "user")),
            &item(Some("agent:adai"), "user"),
            "user",
        )
        .expect("派活必须发");
        assert_eq!(n.recipients, vec!["agent:adai"]);

        // 格 2：adai 建的活、user 改期 ⇒ 只有 user 收到
        let n = notice_for(
            Some(&item(None, "agent:adai")),
            &item(None, "agent:adai"),
            "user",
        );
        // 没有字段变化 ⇒ 根本不发，这条单独验
        assert!(n.is_none(), "没改动不该发通知");

        // 格 3：adai 把自己的活转给 t1（author=user）⇒ t1 + user
        let n = notice_for(
            Some(&item(Some("agent:adai"), "user")),
            &item(Some("agent:t1"), "user"),
            "agent:adai",
        )
        .expect("转手要发");
        assert_eq!(n.recipients, vec!["agent:t1", "user"], "新主人 + 原作者");

        // 格 4：adai 改自己名的活 ⇒ 一个人都不通知
        let n = notice_for(
            Some(&item(Some("agent:adai"), "agent:adai")),
            &item(Some("agent:adai"), "agent:adai"),
            "agent:adai",
        );
        assert!(n.is_none(), "自己改自己的不该吵");

        // 格 5：便条（没人认领、user 记的），user 改内容 ⇒ 没人可通知
        let mut after = item(None, "user");
        after.content = "写文档（改）".into();
        let n = notice_for(Some(&item(None, "user")), &after, "user");
        assert!(n.is_none(), "便条改内容，没有第三方需要知道");

        // 格 6：便条派给 adai ⇒ adai 收到
        let n = notice_for(
            Some(&item(None, "user")),
            &item(Some("agent:adai"), "user"),
            "user",
        )
        .expect("派活要发");
        assert_eq!(n.recipients, vec!["agent:adai"]);
    }

    /// 同一封变的两个字段，收件人**不重复** —— 去重按身份串，不按来源字段。
    ///
    /// 一个 assignee 和 created_by 恰好是同一个人时，朴素实现会算两次，
    /// 而那会造出**两封信**（或者一次 `post` 里两个相同收件人 ⇒ `DuplicateRecipient` 报错）。
    #[test]
    fn same_person_from_both_fields_is_listed_once() {
        // 没有变化 ⇒ None。先把这个事实钉住：
        assert!(
            notice_for(
                Some(&item(Some("agent:t1"), "agent:t1")),
                &item(Some("agent:t1"), "agent:t1"),
                "agent:adai",
            )
            .is_none(),
            "什么都没变，不该发"
        );

        // 真有变化时，同一个名字只出现一次：
        let mut after = item(Some("agent:t1"), "agent:t1");
        after.status = TodoStatus::Done;
        let n = notice_for(Some(&item(Some("agent:t1"), "agent:t1")), &after, "user")
            .expect("状态变了要发");
        assert_eq!(n.recipients, vec!["agent:t1"], "同一个人只出现一次");
        let _ = n;
    }

    /// ⚠️ **非法身份不许拼进收件人。**
    ///
    /// 库里那一列是裸 `TEXT`，没有约束。一个空串或裸名字能落库，
    /// 而拿它去拼地址会拼出 `@legion.local` / `阿呆@legion.local` —— 投不出去。
    /// 这条守的是「宁可少通知一个人，也不发一封投不出去的信」。
    #[test]
    fn malformed_identities_are_not_recipients() {
        for bad in ["", "阿呆", "agent:", "agent", "user:x"] {
            let mut after = item(Some(bad), bad);
            after.content = "改过".into();
            let n = notice_for(Some(&item(Some(bad), bad)), &after, "agent:adai");
            assert!(n.is_none(), "{bad:?} 不该成为收件人");
        }
    }

    /// 收件人列表是**排序**的 —— 不是为了语义，是为了让测试和日志可比。
    ///
    /// 不排序的话，同一件事在两次运行里顺序可能不同，测试会闪。
    #[test]
    fn recipients_are_sorted_deterministically() {
        let n = notice_for(
            Some(&item(None, "user")),
            &item(Some("agent:t2"), "user"),
            "agent:adai",
        )
        .expect("要发");
        let mut sorted = n.recipients.clone();
        sorted.sort();
        assert_eq!(n.recipients, sorted);
    }

    /// `changed` 直接来自 `diff_items` —— **不另算一份**。
    ///
    /// 这条防的是「通知里说变了 A，返回给 agent 的 `changed` 说变了 B」。
    /// 两处算 diff 迟早漂，所以必须是同一次调用。
    #[test]
    fn notice_changed_matches_diff_items_exactly() {
        let before = item(Some("agent:t1"), "user");
        let mut after = item(Some("agent:t1"), "user");
        after.status = TodoStatus::Done;
        after.content = "改过".into();

        let n = notice_for(Some(&before), &after, "agent:adai").expect("要发");
        assert_eq!(n.changed, diff_items(Some(&before), &after));
    }

    // ═════════ 触发门：不是所有变化都值得叫醒人（2026-12-06）═════════

    fn note(author: &str, text: &str) -> TodoNote {
        TodoNote {
            id: "n1".into(),
            item_id: "i1".into(),
            body: text.into(),
            author: author.into(),
            created_at: "2026-12-06T00:00:00Z".into(),
            sort_order: 0,
        }
    }

    /// ⭐⭐ 病根本条：**只追加一条笔记 ⇒ 不发信**。
    ///
    /// 这正是 12-06 那天 t3 连记 6 条笔记、给 author（adai）发 6 封的形状。
    #[test]
    fn adding_a_note_alone_sends_nothing() {
        let db_note = note("agent:t3", "阶段③做完了");
        let before = item(Some("agent:t3"), "agent:adai");
        let mut after = item(Some("agent:t3"), "agent:adai");
        after.notes = vec![db_note.clone()];

        // diff 里确有 notes 变化（0→1），但触发门判定不值得叫醒
        let diff = diff_items(Some(&before), &after);
        assert!(diff.iter().any(|c| c.field == "notes"));
        assert!(!has_notifiable_change(&diff));
        assert!(
            notice_for(Some(&before), &after, "agent:t3").is_none(),
            "纯笔记追加不该发信"
        );
    }

    /// 所有归档类字段各自单变 ⇒ 都不发。白名单外的整条边界，一次钉死。
    #[test]
    fn archival_field_changes_send_nothing() {
        let base = item(Some("agent:t1"), "user");

        let mut with_note = base.clone();
        with_note.notes = vec![note("agent:t1", "一条")];
        let mut with_tag = base.clone();
        with_tag.tags = vec!["上线".into()];
        let mut starred = base.clone();
        starred.starred = true;
        let mut moved = base.clone();
        moved.list_id = Some("l2".into());
        let mut due = base.clone();
        due.my_day_at = Some("2026-12-06T00:00:00Z".into()); // my_day_at 不在 diff_items 里 ⇒ 无变化

        for (name, after) in [
            ("notes", &with_note),
            ("tags", &with_tag),
            ("starred", &starred),
            ("listId", &moved),
            ("myDayAt(不在diff)", &due),
        ] {
            assert!(
                notice_for(Some(&base), after, "agent:t1").is_none(),
                "{name} 单变不该发信"
            );
        }
    }

    /// 所有白名单字段各自单变 ⇒ 都发。防的是触发门误伤真正该通知的。
    #[test]
    fn notifiable_field_changes_all_send() {
        let base = item(Some("agent:t1"), "user");

        let mut content = base.clone();
        content.content = "改过的标题".into();
        let mut status = base.clone();
        status.status = TodoStatus::Doing;
        let mut approved = base.clone();
        approved.approved_at = Some("2026-12-06T00:00:00Z".into());
        let mut assignee = base.clone();
        assignee.assignee = Some("agent:t2".into());
        let mut due = base.clone();
        due.due_at = Some("2026-12-10T00:00:00Z".into());

        for (name, after) in [
            ("content", &content),
            ("status", &status),
            ("approved", &approved),
            ("assignee", &assignee),
            ("dueAt", &due),
        ] {
            assert!(
                notice_for(Some(&base), after, "agent:adai").is_some(),
                "{name} 变了必须发信"
            );
        }
    }

    /// 混合变化（态势 + 笔记）⇒ 发，且 `changed` 仍含 notes。
    ///
    /// 钉住「触发门不是内容过滤」：只决定是否发，不删 changed 里的字段 ——
    /// 那封该发的信里，笔记这条变化照样报出来。
    #[test]
    fn mixed_change_keeps_full_diff_in_the_letter() {
        let before = item(Some("agent:t1"), "user");
        let mut after = item(Some("agent:t1"), "user");
        after.status = TodoStatus::Done;
        after.notes = vec![note("agent:t1", "做完了")];

        let n = notice_for(Some(&before), &after, "agent:adai").expect("状态变了要发");
        assert_eq!(n.changed, diff_items(Some(&before), &after));
        assert!(
            n.changed.iter().any(|c| c.field == "status"),
            "态势字段在信里"
        );
        assert!(
            n.changed.iter().any(|c| c.field == "notes"),
            "笔记字段没被触发门吞掉"
        );
    }

    // ─────────── dueAt 的写入口径（#1767） ───────────

    /// 裸日期 ⇒ **当天本地 00:00** 的 UTC 毫秒串（跟日期选择器写出来的同形）。
    #[test]
    fn normalize_due_at_bare_date_is_local_midnight() {
        use chrono::{Local, TimeZone};
        let got = normalize_due_at("2026-12-25").unwrap().unwrap();
        let expect = Local
            .with_ymd_and_hms(2026, 12, 25, 0, 0, 0)
            .single()
            .unwrap()
            .with_timezone(&chrono::Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        assert_eq!(got, expect);
        assert!(got.ends_with('Z'), "落库形态应该是 UTC `…Z`：{got}");
    }

    /// RFC3339 ⇒ 按**时刻**归一（同一瞬间，改成 UTC 毫秒串）；空串 ⇒ 清空。
    #[test]
    fn normalize_due_at_rfc3339_is_an_instant() {
        assert_eq!(
            normalize_due_at("2026-12-25T10:00:00+08:00")
                .unwrap()
                .unwrap(),
            "2026-12-25T02:00:00.000Z"
        );
        // UTC 23:59 的边界样本 —— 写的是时刻，不改日历日
        assert_eq!(
            normalize_due_at("2026-12-25T23:59:59Z").unwrap().unwrap(),
            "2026-12-25T23:59:59.000Z"
        );
        // 已经归一过的串再归一一次不变（幂等）
        assert_eq!(
            normalize_due_at("2026-12-25T02:00:00.000Z")
                .unwrap()
                .unwrap(),
            "2026-12-25T02:00:00.000Z"
        );
        assert_eq!(normalize_due_at("").unwrap(), None);
        assert_eq!(normalize_due_at("   ").unwrap(), None);
    }

    /// 认不出来 ⇒ 拒，不原样落库。
    #[test]
    fn normalize_due_at_rejects_unknown_shapes() {
        for bad in [
            "2026-02-30", // 不存在的日期（不能静默进位）
            "2026-13-01",
            "2026-12-25T00:00:00", // 没偏移的 RFC3339 —— 正是「差一天」的来源
            "25/12/2026",
            "明天",
            "2026-12",
        ] {
            assert!(
                normalize_due_at(bad).is_err(),
                "{bad:?} 必须被拒（原样落库 UI 会静默显示成另一天）"
            );
        }
    }
}
