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

/// 一条待办。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItem {
    pub id: String,
    /// ⚠️ 可空 —— **孤儿 item 落在「任务」视图**（删了 list 也不该把 item 弄丢）
    pub list_id: Option<String>,
    pub content: String,
    /// 详细描述（md）
    pub note: Option<String>,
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
    /// 谁记的：`'user'` / `'agent:<name>'`
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub sort_order: i64,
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
    pub note: Option<String>,
    pub starred: Option<bool>,
    pub assignee: Option<String>,
    pub due_at: Option<String>,
    pub created_by: Option<String>,
}

/// 更新条目 —— **只带要改的字段**（`None` = 不改）。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItemPatch {
    pub content: Option<String>,
    pub note: Option<String>,
    pub status: Option<TodoStatus>,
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
            note: None,
            status: TodoStatus::Pending,
            starred: false,
            assignee: None,
            due_at: Some("2026-10-20T00:00:00Z".into()),
            my_day_at: None,
            completed_at: None,
            created_by: "user".into(),
            created_at: "2026-10-18T00:00:00Z".into(),
            updated_at: "2026-10-18T00:00:00Z".into(),
            sort_order: 0,
        };
        let v = serde_json::to_value(&it).unwrap();
        let obj = v.as_object().unwrap();

        // 前端按这些名字读 —— 少一个就是"界面上一片空白"
        for k in [
            "listId", "dueAt", "myDayAt", "completedAt", "createdBy", "createdAt",
            "updatedAt", "sortOrder",
        ] {
            assert!(obj.contains_key(k), "序列化缺字段 {k}（前端读到 undefined）");
        }
        // 不能再出现 snake_case 的键
        for k in ["list_id", "due_at", "created_by", "created_at", "sort_order"] {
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
        assert_eq!(input.list_id.as_deref(), Some("l1"), "listId 没解进来 ⇒ 变成孤儿");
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
}
