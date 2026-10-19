//! Todo 的仓储 —— **SQL 只有这一处**。
//!
//! ## 边界
//!
//! | 谁 | 干什么 |
//! |---|---|
//! | 本模块 | 建表（迁移）+ 全部 SQL |
//! | 前端 / 壳 | 只通过 IPC 调这里的函数 |
//! | `db` 原语 | 提供 `Db` 实例 + 迁移账本，**不认识 todo** |
//!
//! ## ⚠️ 三条写法纪律
//!
//! 1. **时间统一存 UTC 的 RFC3339**（`...Z`）：存储统一，显示时才转本地。
//!    混着存会在跨时区/夏令时炸。
//! 2. **status 存字符串不存数字**：库里直接能看懂，加一态不用重新编号。
//! 3. **不做「软删除字段」**：`cancelled` 就是软删除（agent 不给删权限）。
//!    真要物理删，那是用户的动作（界面上明确的操作）。
//!
//! ## schema 版本
//!
//! `v1` 一次性把三张表建好。将来加字段走 `v2`（`ALTER TABLE`），**不跳版**。

use super::domain::todo::{
    new_id, now, TodoGroup, TodoItem, TodoItemInput, TodoItemPatch, TodoList, TodoQuery, TodoStatus,
};
use super::db::{Db, DbError};
use rusqlite::{params, OptionalExtension, Row};

/// schema 版本 —— 加字段时 +1，并在 [`MIGRATIONS`] 里追加一段。
pub const MODULE: &str = "todo";
pub const SCHEMA_VERSION: i64 = 1;

/// v1：三张表 + 索引。
///
/// ## 外键策略
///
/// | 关系 | 策略 | 为什么 |
/// |---|---|---|
/// | `item.list_id → list.id` | **`ON DELETE SET NULL`** | ⚠️ 删列表**不该删条目** —— item 变孤儿，落在「任务」视图里。用户丢了列表结构，但没丢事 |
/// | `list.group_id → group.id` | **`ON DELETE SET NULL`** | 同理：删组不该删列表 |
///
/// 判据：**用户数据不该被级联删掉** —— 跟「卸载不删数据」是同一条思路。
const V1: &str = "
CREATE TABLE IF NOT EXISTS todo_group (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS todo_list (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    group_id   TEXT REFERENCES todo_group(id) ON DELETE SET NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS todo_item (
    id           TEXT PRIMARY KEY,
    list_id      TEXT REFERENCES todo_list(id) ON DELETE SET NULL,
    content      TEXT NOT NULL,
    note         TEXT,
    status       TEXT NOT NULL DEFAULT 'pending',
    starred      INTEGER NOT NULL DEFAULT 0,
    assignee     TEXT,
    due_at       TEXT,
    my_day_at    TEXT,
    completed_at TEXT,
    created_by   TEXT NOT NULL DEFAULT 'user',
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL,
    sort_order   INTEGER NOT NULL DEFAULT 0
);

-- 索引：都是「按这个筛」的高频查询
CREATE INDEX IF NOT EXISTS idx_todo_item_status   ON todo_item(status);
CREATE INDEX IF NOT EXISTS idx_todo_item_list     ON todo_item(list_id);
CREATE INDEX IF NOT EXISTS idx_todo_item_assignee ON todo_item(assignee);
CREATE INDEX IF NOT EXISTS idx_todo_item_due      ON todo_item(due_at);
CREATE INDEX IF NOT EXISTS idx_todo_list_group    ON todo_list(group_id);
";

/// 迁移表 —— 追加版本时在这里加一行 `(2, V2)`。
const MIGRATIONS: &[(i64, &str)] = &[(1, V1)];

/// 确保 schema 到位（幂等，每次启动都可以调）。
///
/// ⚠️ `&Db` 不是 `&mut Db` —— 宿主（Tauri `manage`）只给 `&T`，见 [`Db::migrate`]。
pub fn migrate(db: &Db) -> Result<(), DbError> {
    for (version, sql) in MIGRATIONS {
        db.migrate(MODULE, *version, sql)?;
    }
    Ok(())
}

// ───────────────────────── 读 ─────────────────────────

fn row_to_group(r: &Row) -> rusqlite::Result<TodoGroup> {
    Ok(TodoGroup {
        id: r.get("id")?,
        name: r.get("name")?,
        sort_order: r.get("sort_order")?,
        created_at: r.get("created_at")?,
    })
}

fn row_to_list(r: &Row) -> rusqlite::Result<TodoList> {
    Ok(TodoList {
        id: r.get("id")?,
        name: r.get("name")?,
        group_id: r.get("group_id")?,
        sort_order: r.get("sort_order")?,
        created_at: r.get("created_at")?,
        open_count: r.get("open_count")?,
    })
}

fn row_to_item(r: &Row) -> rusqlite::Result<TodoItem> {
    let status: String = r.get("status")?;
    Ok(TodoItem {
        id: r.get("id")?,
        list_id: r.get("list_id")?,
        content: r.get("content")?,
        note: r.get("note")?,
        // ⚠️ 未知状态不 panic：退回 pending（宁可显示错一态，也不让整个列表打不开）
        status: TodoStatus::parse(&status).unwrap_or(TodoStatus::Pending),
        starred: r.get::<_, i64>("starred")? != 0,
        assignee: r.get("assignee")?,
        due_at: r.get("due_at")?,
        my_day_at: r.get("my_day_at")?,
        completed_at: r.get("completed_at")?,
        created_by: r.get("created_by")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
        sort_order: r.get("sort_order")?,
    })
}

/// 全部组（按 sort_order）。
pub fn groups(db: &Db) -> Result<Vec<TodoGroup>, DbError> {
    db.with(|c| {
        let mut stmt = c.prepare("SELECT * FROM todo_group ORDER BY sort_order, created_at")?;
        let rows = stmt.query_map([], row_to_group)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// 全部列表，**带未完成计数**（左树要显示）。
///
/// ⚠️ `open_count` 是**查询时算的**，不是存的字段 —— 存了就要维护，维护就会漂。
///
/// ⚠️⚠️ **「未完成」= `pending` + `doing`**，不能只算 `pending`：
/// 有 agent 正在做的那条**也是没做完的**。只算 pending 会让左树数字比实际少，
/// 用户看到「产品设计 3」而列表里躺着 4 条（实测踩过）。
pub fn lists(db: &Db) -> Result<Vec<TodoList>, DbError> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT l.*,
                    (SELECT count(*) FROM todo_item i
                      WHERE i.list_id = l.id
                        AND i.status IN ('pending','doing')) AS open_count
               FROM todo_list l
              ORDER BY l.sort_order, l.created_at",
        )?;
        let rows = stmt.query_map([], row_to_list)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// ⭐ **对 `todo_item` 的唯一查询** —— 列表视图、智能视图、将来的自定义视图，全是它。
///
/// ## 为什么只有一个
///
/// Redmine 的模型：**issue 是唯一实体，视图只是"一次 query 的结果"**。
/// `list_id = ?` 和 `starred = 1` 本来就是同一个 WHERE 里的两个条件，
/// 做成两个函数 = 同一份拼 SQL 的逻辑写两遍，然后各自漂移（**已经漂过一次**：
/// 旧的 `smart_view` 里 `All` 漏了 `doing`，导致"正在进行"的条目从「任务」视图消失）。
///
/// ## ⚠️ 两个不能省的细节
///
/// 1. 不加条件时**不要写 `WHERE status <> 'x'` 这种补丁** —— 空 where 就是全抓，
///    `include_done = true` 时 `done` / `cancelled` 都要返回，**由前端负责显示**。
///    查出来再丢掉 = 对着数据撒谎。
/// 2. `include_done = false` 只挡 `done` / `cancelled`，
///    **`doing` 必须留着** —— 它是"正在做"，不是"做完了"。
pub fn query_items(db: &Db, q: &TodoQuery) -> Result<Vec<TodoItem>, DbError> {
    use rusqlite::params_from_iter;
    use rusqlite::types::Value;

    let mut wheres: Vec<&str> = Vec::new();
    let mut args: Vec<Value> = Vec::new();

    if let Some(list_id) = &q.list_id {
        wheres.push("list_id = ?");
        args.push(Value::Text(list_id.clone()));
    }
    if let Some(starred) = q.starred {
        wheres.push(if starred { "starred = 1" } else { "starred = 0" });
    }
    if let Some(has_due) = q.has_due {
        wheres.push(if has_due {
            "due_at IS NOT NULL"
        } else {
            "due_at IS NULL"
        });
    }
    if let Some(assigned) = q.assigned {
        wheres.push(if assigned {
            "assignee IS NOT NULL"
        } else {
            "assignee IS NULL"
        });
    }
    if !q.include_done {
        wheres.push("status IN ('pending','doing')");
    }

    let where_clause = if wheres.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", wheres.join(" AND "))
    };
    // ⚠️ 排序**一律 created_at DESC**（2026-10-19 定：不做特殊处理）
    let sql = format!("SELECT * FROM todo_item{where_clause} ORDER BY created_at DESC");

    db.with(|c| {
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args.iter()), row_to_item)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

// ⚠️ 曾经有个 `items_in_group`（跨列表按组取条目）—— 2026-10-18 **删掉**了：
// 「组不是看板，看板不过是同一个 list 的另一种画法」（煊）。
// 没人用的查询就是死代码，留着会让下一个读代码的人以为"组也能当视图"。

// ⚠️ 曾经有个 `smart_view(db, SmartView)` —— 2026-10-19 **删掉**了。
// 「智能视图 = 一次 query 的预置条件」，跟列表视图是同一个查询（见 `query_items`）。
// 留着它 = 同一份 where 逻辑两个入口，然后各自漂移（`All` 漏 `doing` 就是这么来的）。

/// 单条（找不到 = `None`，不是错误）。
pub fn item(db: &Db, id: &str) -> Result<Option<TodoItem>, DbError> {
    db.with(|c| {
        Ok(c.query_row("SELECT * FROM todo_item WHERE id = ?1", [id], row_to_item)
            .optional()?)
    })
}

// ───────────────────────── 写 ─────────────────────────

/// 建组。
///
/// ⚠️ `sort_order` 同理：取最大值 + 1（新建的排最后）。
pub fn create_group(db: &Db, name: &str) -> Result<TodoGroup, DbError> {
    let next_order: i64 = db.with(|c| {
        Ok(c.query_row(
            "SELECT coalesce(max(sort_order), -1) + 1 FROM todo_group",
            [],
            |r| r.get(0),
        )?)
    })?;
    let g = TodoGroup {
        id: new_id(),
        name: name.to_string(),
        sort_order: next_order,
        created_at: now(),
    };
    db.with(|c| {
        c.execute(
            "INSERT INTO todo_group (id, name, sort_order, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![g.id, g.name, g.sort_order, g.created_at],
        )?;
        Ok(())
    })?;
    Ok(g)
}

/// 建列表。`group_id` 可空（列表可以不属于任何组）。
///
/// ⚠️ `sort_order` **取同组内的最大值 + 1** —— 不能固定写 0：
/// 那样新建的列表顺序全靠名字排，「我刚建的列表跑中间去了」。
pub fn create_list(db: &Db, name: &str, group_id: Option<&str>) -> Result<TodoList, DbError> {
    let next_order: i64 = db.with(|c| {
        Ok(c.query_row(
            "SELECT coalesce(max(sort_order), -1) + 1 FROM todo_list
              WHERE group_id IS ?1",
            [group_id],
            |r| r.get(0),
        )?)
    })?;
    let l = TodoList {
        id: new_id(),
        name: name.to_string(),
        group_id: group_id.map(str::to_string),
        sort_order: next_order,
        created_at: now(),
        open_count: 0,
    };
    db.with(|c| {
        c.execute(
            "INSERT INTO todo_list (id, name, group_id, sort_order, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![l.id, l.name, l.group_id, l.sort_order, l.created_at],
        )?;
        Ok(())
    })?;
    Ok(l)
}

/// 新建条目。
pub fn create_item(db: &Db, input: TodoItemInput) -> Result<TodoItem, DbError> {
    let ts = now();
    let it = TodoItem {
        id: new_id(),
        list_id: input.list_id.filter(|s| !s.is_empty()),
        content: input.content,
        note: input.note,
        status: TodoStatus::Pending,
        starred: input.starred.unwrap_or(false),
        assignee: input.assignee.filter(|s| !s.is_empty()),
        due_at: input.due_at.filter(|s| !s.is_empty()),
        my_day_at: None,
        completed_at: None,
        created_by: input
            .created_by
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "user".to_string()),
        created_at: ts.clone(),
        updated_at: ts,
        sort_order: 0,
    };
    db.with(|c| {
        c.execute(
            "INSERT INTO todo_item
                (id, list_id, content, note, status, starred, assignee, due_at,
                 my_day_at, completed_at, created_by, created_at, updated_at, sort_order)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,NULL,NULL,?9,?10,?11,?12)",
            params![
                it.id,
                it.list_id,
                it.content,
                it.note,
                it.status.as_str(),
                it.starred as i64,
                it.assignee,
                it.due_at,
                it.created_by,
                it.created_at,
                it.updated_at,
                it.sort_order
            ],
        )?;
        Ok(())
    })?;
    Ok(it)
}

/// 改条目（只改给了的字段）。
///
/// ⚠️ `status` 改成 `done` 时**自动填 `completed_at`**，改回来时清掉 ——
/// 这个规则住在这里，不住在调用方（否则前端和 agent 两条路要各写一遍）。
pub fn update_item(db: &Db, id: &str, patch: TodoItemPatch) -> Result<Option<TodoItem>, DbError> {
    let Some(mut cur) = item(db, id)? else {
        return Ok(None);
    };

    if let Some(v) = patch.content {
        cur.content = v;
    }
    if let Some(v) = patch.note {
        cur.note = Some(v);
    }
    if let Some(v) = patch.starred {
        cur.starred = v;
    }
    if let Some(v) = patch.assignee {
        cur.assignee = if v.is_empty() { None } else { Some(v) };
    }
    if let Some(v) = patch.due_at {
        cur.due_at = if v.is_empty() { None } else { Some(v) };
    }
    if let Some(v) = patch.list_id {
        cur.list_id = if v.is_empty() { None } else { Some(v) };
    }
    if let Some(v) = patch.status {
        cur.status = v;
        cur.completed_at = match v {
            TodoStatus::Done => Some(cur.completed_at.clone().unwrap_or_else(now)),
            _ => None,
        };
    }
    cur.updated_at = now();

    let updated = cur.clone();
    db.with(|c| {
        c.execute(
            "UPDATE todo_item SET
                list_id = ?2, content = ?3, note = ?4, status = ?5, starred = ?6,
                assignee = ?7, due_at = ?8, completed_at = ?9, updated_at = ?10
             WHERE id = ?1",
            params![
                updated.id,
                updated.list_id,
                updated.content,
                updated.note,
                updated.status.as_str(),
                updated.starred as i64,
                updated.assignee,
                updated.due_at,
                updated.completed_at,
                updated.updated_at
            ],
        )?;
        Ok(())
    })?;
    Ok(Some(updated))
}

/// 物理删除（**只给用户**；agent 要用 `cancelled`）。
pub fn delete_item(db: &Db, id: &str) -> Result<bool, DbError> {
    db.with(|c| Ok(c.execute("DELETE FROM todo_item WHERE id = ?1", [id])? > 0))
}

/// 删列表 —— ⚠️ **条目不会跟着删**（`ON DELETE SET NULL`），它们变成孤儿落进「任务」视图。
pub fn delete_list(db: &Db, id: &str) -> Result<bool, DbError> {
    db.with(|c| Ok(c.execute("DELETE FROM todo_list WHERE id = ?1", [id])? > 0))
}

/// 删组 —— 同理，列表变「不属于任何组」。
pub fn delete_group(db: &Db, id: &str) -> Result<bool, DbError> {
    db.with(|c| Ok(c.execute("DELETE FROM todo_group WHERE id = ?1", [id])? > 0))
}

// ───────────────────────── 测试 ─────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    fn input(content: &str, list: Option<&str>) -> TodoItemInput {
        TodoItemInput {
            list_id: list.map(str::to_string),
            content: content.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn migrate_is_idempotent() {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        migrate(&db).unwrap();
        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn create_and_read_back() {
        let db = fresh();
        let g = create_group(&db, "工作").unwrap();
        let l = create_list(&db, "产品设计", Some(&g.id)).unwrap();
        let it = create_item(&db, input("写 v10 稿", Some(&l.id))).unwrap();

        assert_eq!(it.status, TodoStatus::Pending);
        assert!(!it.starred);
        assert_eq!(it.created_by, "user");

        let got = item(&db, &it.id).unwrap().unwrap();
        assert_eq!(got.content, "写 v10 稿");
        assert_eq!(got.list_id, Some(l.id));
    }

    #[test]
    fn list_open_count_is_computed_not_stored() {
        let db = fresh();
        let l = create_list(&db, "L", None).unwrap();
        create_item(&db, input("a", Some(&l.id))).unwrap();
        let b = create_item(&db, input("b", Some(&l.id))).unwrap();

        let found = lists(&db).unwrap();
        let target = found.iter().find(|x| x.id == l.id).unwrap();
        assert_eq!(target.open_count, 2);

        // 完成一条 ⇒ 计数跟着变（因为它是查询不是字段）
        update_item(
            &db,
            &b.id,
            TodoItemPatch {
                status: Some(TodoStatus::Done),
                ..Default::default()
            },
        )
        .unwrap();

        let found = lists(&db).unwrap();
        let target = found.iter().find(|x| x.id == l.id).unwrap();
        assert_eq!(target.open_count, 1, "计数没跟着状态变 ⇒ 它被存成字段了");
    }

    #[test]
    fn done_sets_completed_at_and_reverting_clears_it() {
        let db = fresh();
        let it = create_item(&db, input("x", None)).unwrap();
        assert!(it.completed_at.is_none());

        let done = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                status: Some(TodoStatus::Done),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert!(done.completed_at.is_some(), "done 必须自动填 completed_at");

        let back = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                status: Some(TodoStatus::Pending),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert!(back.completed_at.is_none(), "改回 pending 必须清掉 completed_at");
    }

    #[test]
    fn deleting_a_list_keeps_its_items_as_orphans() {
        // ⭐ 这条是「用户数据不该被级联删掉」的直接验证
        let db = fresh();
        let l = create_list(&db, "会没的列表", None).unwrap();
        let it = create_item(&db, input("别把我弄丢", Some(&l.id))).unwrap();

        assert!(delete_list(&db, &l.id).unwrap());

        let still = item(&db, &it.id).unwrap().unwrap();
        assert!(still.list_id.is_none(), "孤儿 item 的 list_id 应该被置空");
        assert_eq!(still.content, "别把我弄丢");

        // 而且能在「任务」视图（= 不限 list_id 的 query）里找到
        let all = query_items(&db, &TodoQuery::default()).unwrap();
        assert!(all.iter().any(|x| x.id == it.id), "孤儿 item 必须还能被找到");
    }

    #[test]
    fn deleting_a_group_keeps_lists_but_ungroups_them() {
        let db = fresh();
        let g = create_group(&db, "会没的组").unwrap();
        let l = create_list(&db, "留下的列表", Some(&g.id)).unwrap();

        assert!(delete_group(&db, &g.id).unwrap());
        let found = lists(&db).unwrap();
        let target = found.iter().find(|x| x.id == l.id).unwrap();
        assert!(target.group_id.is_none(), "删组后列表应该变成无组");
    }

    /// 「任务 / 重要 / 计划内 / 已分配」现在只是**不同的 TodoQuery**，不是不同的函数。
    #[test]
    fn query_conditions_filter_correctly() {
        let db = fresh();
        let a = create_item(&db, input("普通", None)).unwrap();
        let b = create_item(
            &db,
            TodoItemInput {
                starred: Some(true),
                ..input("星标", None)
            },
        )
        .unwrap();
        let c = create_item(
            &db,
            TodoItemInput {
                assignee: Some("agent:adai".into()),
                ..input("分给阿呆", None)
            },
        )
        .unwrap();
        let d = create_item(
            &db,
            TodoItemInput {
                due_at: Some("2026-10-20T00:00:00Z".into()),
                ..input("有截止", None)
            },
        )
        .unwrap();

        let ids = |q: TodoQuery| -> Vec<String> {
            query_items(&db, &q)
                .unwrap()
                .into_iter()
                .map(|x| x.id)
                .collect()
        };

        // 「任务」= 什么都不填
        let all = ids(TodoQuery::default());
        for x in [&a, &b, &c, &d] {
            assert!(all.contains(&x.id), "pending 的都应该在「任务」里");
        }

        // 「重要 / 已分配 / 计划内」= 只多一个条件
        assert_eq!(
            ids(TodoQuery {
                starred: Some(true),
                ..Default::default()
            }),
            vec![b.id.clone()]
        );
        assert_eq!(
            ids(TodoQuery {
                assigned: Some(true),
                ..Default::default()
            }),
            vec![c.id.clone()]
        );
        assert_eq!(
            ids(TodoQuery {
                has_due: Some(true),
                ..Default::default()
            }),
            vec![d.id.clone()]
        );
    }

    /// ⭐ 回归测试：`doing` 必须留在默认视图里。
    ///
    /// 旧实现 `SmartView::All => "status = 'pending'"` **漏了 doing**，
    /// 导致「正在进行」的条目不翼而飞（而其它三个视图都有 doing —— 四个视图各自硬编码的代价）。
    #[test]
    fn doing_items_stay_visible_by_default() {
        let db = fresh();
        let it = create_item(&db, input("正在做", None)).unwrap();
        update_item(
            &db,
            &it.id,
            TodoItemPatch {
                status: Some(TodoStatus::Doing),
                ..Default::default()
            },
        )
        .unwrap();

        let all = query_items(&db, &TodoQuery::default()).unwrap();
        assert_eq!(all.len(), 1, "doing 不是\"做完了\"，不该被默认视图过滤掉");
        assert_eq!(all[0].id, it.id);
    }

    #[test]
    fn done_items_drop_out_by_default() {
        let db = fresh();
        let it = create_item(
            &db,
            TodoItemInput {
                starred: Some(true),
                ..input("做完就不该在重要里", None)
            },
        )
        .unwrap();

        let starred = TodoQuery {
            starred: Some(true),
            ..Default::default()
        };
        assert_eq!(query_items(&db, &starred).unwrap().len(), 1);

        update_item(
            &db,
            &it.id,
            TodoItemPatch {
                status: Some(TodoStatus::Done),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(query_items(&db, &starred).unwrap().len(), 0);
        assert_eq!(
            query_items(&db, &TodoQuery::default()).unwrap().len(),
            0
        );
    }

    /// ⭐ `include_done = true` ⇒ **cancelled 也要返回**。
    ///
    /// 旧实现查出来了但前端静默丢掉 —— 查了不显示 = 对着数据撒谎。
    /// 现在约定：**查出来就交给前端显示**（前端补「已取消」分组）。
    #[test]
    fn include_done_keeps_cancelled_visible() {
        let db = fresh();
        let it = create_item(&db, input("取消我", None)).unwrap();
        update_item(
            &db,
            &it.id,
            TodoItemPatch {
                status: Some(TodoStatus::Cancelled),
                ..Default::default()
            },
        )
        .unwrap();

        // 默认（只看未结束）⇒ 看不见
        assert_eq!(query_items(&db, &TodoQuery::default()).unwrap().len(), 0);

        // 看全部 ⇒ cancelled 必须看得见
        let with_done = TodoQuery {
            include_done: true,
            ..Default::default()
        };
        let rows = query_items(&db, &with_done).unwrap();
        assert_eq!(rows.len(), 1, "include_done=true 时 cancelled 不许被丢掉");
        assert_eq!(rows[0].status, TodoStatus::Cancelled);

        // 但没被删除（软删除）
        assert!(item(&db, &it.id).unwrap().is_some());
    }

    #[test]
    fn list_filter_and_done_toggle() {
        let db = fresh();
        let l = create_list(&db, "L", None).unwrap();
        let other = create_list(&db, "别的列表", None).unwrap();
        let a = create_item(&db, input("未完", Some(&l.id))).unwrap();
        let b = create_item(&db, input("完成", Some(&l.id))).unwrap();
        let outsider = create_item(&db, input("别处", Some(&other.id))).unwrap();
        update_item(
            &db,
            &b.id,
            TodoItemPatch {
                status: Some(TodoStatus::Done),
                ..Default::default()
            },
        )
        .unwrap();

        let open = query_items(
            &db,
            &TodoQuery {
                list_id: Some(l.id.clone()),
                include_done: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, a.id);

        let all = query_items(
            &db,
            &TodoQuery {
                list_id: Some(l.id.clone()),
                include_done: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(all.len(), 2);
        assert!(
            !all.iter().any(|x| x.id == outsider.id),
            "list_id 是硬隔离，别的列表的条目不许混进来"
        );
    }

    /// 排序：**一律 created_at DESC**（不做特殊处理）。
    #[test]
    fn ordering_is_always_created_at_desc() {
        let db = fresh();
        let first = create_item(&db, input("先建", None)).unwrap();
        // 造一点时间差（created_at 精度到秒/毫秒都可能有，这里直接改库更稳）
        db.with(|c| {
            c.execute(
                "UPDATE todo_item SET created_at = '2020-01-01T00:00:00Z' WHERE id = ?1",
                [&first.id],
            )?;
            Ok(())
        })
        .unwrap();
        let second = create_item(&db, input("后建", None)).unwrap();

        let rows = query_items(&db, &TodoQuery::default()).unwrap();
        let ids: Vec<&str> = rows.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, vec![second.id.as_str(), first.id.as_str()], "新建的排前面");
    }

    #[test]
    fn unknown_status_in_db_falls_back_to_pending() {
        // 未来版本可能写了别的状态值 —— 不能让整个列表打不开
        let db = fresh();
        let it = create_item(&db, input("x", None)).unwrap();
        db.with(|c| {
            c.execute("UPDATE todo_item SET status='archived' WHERE id=?1", [&it.id])?;
            Ok(())
        })
        .unwrap();
        let got = item(&db, &it.id).unwrap().unwrap();
        assert_eq!(got.status, TodoStatus::Pending);
    }

    #[test]
    fn open_count_includes_doing() {
        // ⚠️ 曾经的真实 bug：open_count 只算 pending ⇒ 有 agent 在做的那条被漏掉，
        // 左树显示「3」而列表里有 4 条。这条钉住它。
        let db = fresh();
        let l = create_list(&db, "L", None).unwrap();
        create_item(&db, input("待办", Some(&l.id))).unwrap();
        let doing = create_item(&db, input("正在做", Some(&l.id))).unwrap();
        let done = create_item(&db, input("做完了", Some(&l.id))).unwrap();

        update_item(
            &db,
            &doing.id,
            TodoItemPatch {
                status: Some(TodoStatus::Doing),
                ..Default::default()
            },
        )
        .unwrap();
        update_item(
            &db,
            &done.id,
            TodoItemPatch {
                status: Some(TodoStatus::Done),
                ..Default::default()
            },
        )
        .unwrap();

        let found = lists(&db).unwrap();
        let target = found.iter().find(|x| x.id == l.id).unwrap();
        assert_eq!(target.open_count, 2, "pending + doing = 2，done 不算");
    }

    #[test]
    fn new_lists_append_at_the_end() {
        // 曾经的真实 bug：sort_order 固定写 0 ⇒ 新建的列表顺序全靠名字排，
        // 「我刚建的列表跑中间去了」。这条钉住它。
        let db = fresh();
        let g = create_group(&db, "工作").unwrap();
        let a = create_list(&db, "甲", Some(&g.id)).unwrap();
        let b = create_list(&db, "乙", Some(&g.id)).unwrap();
        let c = create_list(&db, "丙", Some(&g.id)).unwrap();
        assert_eq!((a.sort_order, b.sort_order, c.sort_order), (0, 1, 2));

        // 另一个组独立计数
        let g2 = create_group(&db, "生活").unwrap();
        let d = create_list(&db, "家里", Some(&g2.id)).unwrap();
        assert_eq!(d.sort_order, 0, "不同组的 sort_order 应该各自从 0 开始");
    }

    #[test]
    fn new_groups_append_at_the_end() {
        let db = fresh();
        assert_eq!(create_group(&db, "A").unwrap().sort_order, 0);
        assert_eq!(create_group(&db, "B").unwrap().sort_order, 1);
    }

    #[test]
    fn item_reads_empty_strings_as_none() {
        // 前端可能传空串（input 框没填）—— 统一当"没设置"
        let db = fresh();
        let it = create_item(
            &db,
            TodoItemInput {
                content: "x".into(),
                list_id: Some(String::new()),
                assignee: Some(String::new()),
                created_by: Some(String::new()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(it.list_id.is_none());
        assert!(it.assignee.is_none());
        assert_eq!(it.created_by, "user");
    }
}
