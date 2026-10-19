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
/// ⚠️ **加迁移就必须改这里** —— 它跟 `MIGRATIONS` 的最后一项是同一个数。
/// 忘了改 ⇒ `migrate_is_idempotent` 会挂（它断言库里版本 == 这个常量）。
pub const SCHEMA_VERSION: i64 = 2;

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

/// ⭐ **废纸篓 = 一个 well-known 组**（不是新表、不是新字段）。
///
/// ## 为什么是"组"而不是 `deleted` 字段
///
/// 煊 2026-10-19：**把「家里」扔进废纸篓 = 把它的分组改成「废纸篓」**。
///
/// 这一下省掉了一整串代价：不用给每张表加 `deleted_at`、
/// 不用在**每条查询**上都记得补 `AND deleted_at IS NULL`（漏一个就是幽灵数据）、
/// 也不用改 schema —— 删列表就是现成的 [`move_list`]。
///
/// ⚠️ item 一条都不死：`list_id` 不变，只是这个 list 现在归「废纸篓」组。
pub const TRASH_GROUP_ID: &str = "trash";

/// v2：软删除标记 + 废纸篓组。
///
/// ## `deleted_at` 只给 `todo_list` 用
///
/// 废纸篓**本身**是分组（见 [`TRASH_GROUP_ID`]），不需要字段。
/// 这个字段只服务「**清空废纸篓**」那一个动作：把它标记成"用户已经决定不要了"，
/// 于是连废纸篓视图也不再显示 —— 但**数据一行都不删**。
///
/// 判据（煊）：todo 数据一辈子装不满 10MB，物理删除没有收益，只有风险。
///
/// ## `trash` 组用固定 id 而不是 uuid
///
/// 它要能被代码找到（`WHERE group_id = 'trash'`），不靠名字匹配 ——
/// 名字会被翻译/改名，id 不会。
const V2: &str = "
ALTER TABLE todo_list ADD COLUMN deleted_at TEXT;

INSERT OR IGNORE INTO todo_group (id, name, sort_order, created_at)
VALUES ('trash', 'trash', 9007199254740991, strftime('%Y-%m-%dT%H:%M:%fZ','now'));
";

/// 迁移表 —— 追加版本时在这里加一行 `(2, V2)`。
const MIGRATIONS: &[(i64, &str)] = &[(1, V1), (2, V2)];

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
        // ⚠️ **排除废纸篓** —— 它是 well-known 组（[`TRASH_GROUP_ID`]），
        //    但**不该出现在左树里当普通分组画**：左树是"活的东西"的导航，
        //    废纸篓有自己固定的入口（点它内容区切成废纸篓视图）。
        //    不排除的话，用户会看到一个叫 trash 的组，还能往里拖东西。
        let mut stmt = c.prepare(
            "SELECT * FROM todo_group WHERE id <> ?1 ORDER BY sort_order, created_at",
        )?;
        let rows = stmt.query_map([TRASH_GROUP_ID], row_to_group)?;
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
              WHERE l.deleted_at IS NULL
                AND (l.group_id IS NULL OR l.group_id <> ?1)
              ORDER BY l.sort_order, l.created_at",
        )?;
        // ⚠️ 两个条件都得有：
        //   `deleted_at IS NULL` ⇒ 清空废纸篓后的不显示
        //   `group_id <> 'trash'` ⇒ **扔进废纸篓的也不显示**
        // 只写前一个的话，废纸篓里的列表会照样出现在左树里（写这条测试时真踩到了）
        let rows = stmt.query_map([TRASH_GROUP_ID], row_to_list)?;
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

    // ⭐⭐ **废纸篓里的条目一律查不出来**（煊 2026-10-19）。
    //
    // 这是**唯一**需要为废纸篓加的过滤，加在这儿就够了 ——
    // 因为读条目只有一个出口（本函数）。⚠️ 要是散在好几处，
    // 漏一个就是"删掉的东西还出现在「任务」视图里"，看着像没删干净。
    //
    // 两种"不在正常视图里"的情况：
    //   - 所在 list 在**废纸篓组**里（用户扔进去的）
    //   - 所在 list 被**清空废纸篓标记成 deleted_at**（用户连废纸篓都不要了）
    //
    // ⚠️ **孤儿 item（`list_id IS NULL`）必须留着** —— 它们是"没有列表的待办"，
    //    不是"被删掉的待办"。不加 `list_id IS NULL` 这个分支，它们会跟着一起消失。
    wheres.push(
        "(list_id IS NULL OR list_id NOT IN \
          (SELECT id FROM todo_list WHERE group_id = ? OR deleted_at IS NOT NULL))",
    );
    args.push(Value::Text(TRASH_GROUP_ID.to_string()));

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

/// 单条列表（找不到 = `None`，不是错误）。
///
/// 改名/移动之后用它回读——**别让调用方自己去 `lists()` 里 find**：
/// 那等于把「怎么查一条列表」的逻辑抄到每个调用点上。
pub fn list(db: &Db, id: &str) -> Result<Option<TodoList>, DbError> {
    db.with(|c| {
        // ⚠️ `open_count` 不是列，是**算出来的** —— `SELECT *` 会拿不到它
        //    （`row_to_list` 读这个字段，直接 `SELECT *` 会报 InvalidColumnName）。
        //    子查询必须跟 `lists()` 里那份保持一致。
        Ok(c.query_row(
            "SELECT l.*,
                    (SELECT count(*) FROM todo_item i
                      WHERE i.list_id = l.id
                        AND i.status IN ('pending','doing')) AS open_count
               FROM todo_list l WHERE l.id = ?1 AND l.deleted_at IS NULL",
            [id],
            row_to_list,
        )
        .optional()?)
    })
}

/// 单条组（同 [`list`]）。
pub fn group(db: &Db, id: &str) -> Result<Option<TodoGroup>, DbError> {
    db.with(|c| {
        Ok(
            c.query_row("SELECT * FROM todo_group WHERE id = ?1", [id], row_to_group)
                .optional()?,
        )
    })
}

// ───────────────────────── 写 ─────────────────────────

/// 建组。
///
/// ⚠️ `sort_order` 同理：取最大值 + 1（新建的排最后）。
pub fn create_group(db: &Db, name: &str) -> Result<TodoGroup, DbError> {
    let next_order: i64 = db.with(|c| {
        // ⚠️ **排除废纸篓** —— 它的 sort_order 是个极大值（就为了永远排最后）。
        //    不排除的话，新建的第一个组会拿到 `9007199254740992` 这种数字，
        //    整个组序列从此被污染（踩过：`new_groups_append_at_the_end` 挂了）。
        Ok(c.query_row(
            "SELECT coalesce(max(sort_order), -1) + 1 FROM todo_group WHERE id <> ?1",
            [TRASH_GROUP_ID],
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

/// 给组改名。返回 `false` = **没改**（空名字，或者 id 不存在）。
///
/// ⚠️ 空名字**不写库**：用户把名字删光点确认，期望是"没改成"。
/// 真写进去就是"没有名字的组"（左树多一条空白行，谁也认不出那是什么）。
pub fn rename_group(db: &Db, id: &str, name: &str) -> Result<bool, DbError> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(false);
    }
    db.with(|c| {
        Ok(c.execute(
            "UPDATE todo_group SET name = ?2 WHERE id = ?1",
            params![id, name],
        )? > 0)
    })
}

/// 给列表改名。（空名字同 [`rename_group`]，不生效）
pub fn rename_list(db: &Db, id: &str, name: &str) -> Result<bool, DbError> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(false);
    }
    db.with(|c| {
        Ok(c.execute(
            "UPDATE todo_list SET name = ?2 WHERE id = ?1",
            params![id, name],
        )? > 0)
    })
}

/// 把列表移到某个组；`group_id = None` ⇒ **变成孤儿列表**（脱离所有组）。
///
/// ## 为什么单独一个函数，而不是塞进 `update_list(patch)`
///
/// 「改归属」天生是**三态**：不动 / 进某组 / 变孤儿。
/// 塞进 patch 就得用 `Option<Option<String>>` 表达，而 serde 里
/// **`null` 和"字段缺失"都会变成 `None`** —— 分不开，结果就是"拖出来变孤儿"
/// 静默失效（拖了没反应）。拆成独立函数没有这个歧义。
///
/// ## sort_order 会被重排
///
/// 移过去之后取**目标组内的 max + 1**，否则它在目标组里可能跟别人撞号，
/// 顺序变成随机的（跟 `create_list` 同一个理由）。
pub fn move_list(db: &Db, id: &str, group_id: Option<&str>) -> Result<bool, DbError> {
    // ⚠️ 不用先查"这个列表存不存在" —— 下面的 UPDATE 影响 0 行就已经表达了
    //    "没这条"。多查一次只是白跑，不改变任何结果（2026-10-19 删）。
    let next_order: i64 = db.with(|c| {
        Ok(c.query_row(
            "SELECT coalesce(max(sort_order), -1) + 1 FROM todo_list WHERE group_id IS ?1",
            [group_id],
            |r| r.get(0),
        )?)
    })?;
    db.with(|c| {
        Ok(c.execute(
            "UPDATE todo_list SET group_id = ?2, sort_order = ?3 WHERE id = ?1",
            params![id, group_id, next_order],
        )? > 0)
    })
}

/// 把列表**扔进废纸篓** —— 就是 `move_list(list, "trash")`，没有别的动作。
///
/// ⚠️ 条目一条都不死：`list_id` 不变，数据都在。只是 [`query_items`] 不再返回它们。
pub fn delete_list(db: &Db, id: &str) -> Result<bool, DbError> {
    move_list(db, id, Some(TRASH_GROUP_ID))
}

/// 从废纸篓**恢复**到「未分组」。
///
/// ⚠️ 恢复到「未分组」而不是"原来的组"——原来的组可能已经不存在了
/// （用户可能在同一时间删了那个组）。猜一个不存在的组 = 静默丢数据。
pub fn restore_list(db: &Db, id: &str) -> Result<bool, DbError> {
    move_list(db, id, None)
}

/// 删除组 = **组里的列表全部变成「未分组」，组本身消失**。
///
/// MS To Do 就是这么做的（煊 2026-10-19）：组只是个容器，删容器不该连内容一起毁。
///
/// ⚠️ 所以「删组」**不进废纸篓** —— 组没有内容可回收，
/// 需要回收的是里面的列表，而它们全都好好地活着（只是没了归属）。
///
/// ⚠️ 废纸篓组本身不许删（它是 well-known 的），删了会让整个机制失去锚点。
pub fn delete_group(db: &Db, id: &str) -> Result<bool, DbError> {
    if id == TRASH_GROUP_ID {
        return Ok(false);
    }
    db.with(|c| {
        // 先把里面的列表放回未分组（ON DELETE SET NULL 也会这么干，
        // 但显式写出来更清楚：这是**有意的行为**，不是外键的副作用）
        c.execute("UPDATE todo_list SET group_id = NULL WHERE group_id = ?1", [id])?;
        Ok(c.execute("DELETE FROM todo_group WHERE id = ?1", [id])? > 0)
    })
}

/// 废纸篓里的列表（**含**它们的未完成计数）。
///
/// 单独一个函数，因为它是"反面视图"：正常读路径都排除废纸篓，
/// 只有这个入口能看见它们。
pub fn trash_lists(db: &Db) -> Result<Vec<TodoList>, DbError> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT l.*,
                    (SELECT count(*) FROM todo_item i
                      WHERE i.list_id = l.id
                        AND i.status IN ('pending','doing')) AS open_count
               FROM todo_list l
              WHERE l.group_id = ?1 AND l.deleted_at IS NULL
              ORDER BY l.sort_order, l.created_at",
        )?;
        let rows = stmt.query_map([TRASH_GROUP_ID], row_to_list)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// 清空废纸篓 = 给里面的列表打上 `deleted_at` —— **软删除，一行都不删**。
///
/// 打上之后：不在废纸篓里显示、[`query_items`] 也查不到。
/// 但数据还在库里（煊：todo 一辈子装不满 10MB，物理删除只有风险没有收益）。
///
/// 返回：这次标记了几个列表。
pub fn empty_trash(db: &Db) -> Result<usize, DbError> {
    db.with(|c| {
        Ok(c.execute(
            "UPDATE todo_list SET deleted_at = ?2
              WHERE group_id = ?1 AND deleted_at IS NULL",
            params![TRASH_GROUP_ID, crate::domain::todo::now()],
        )?)
    })
}

/// 这条待办所在的列表**是不是在废纸篓里**。
///
/// ⚠️ 用途是给 agent 的 hint（「这条已进废纸篓」），**不是用来过滤**：
/// 按 id 操作（mark / update）**照样生效**，只是要告诉 agent 一声。
///
/// 判据（煊）：按 id 操作和按 id 查询是两件事 ——
/// 让 mark 悄悄失败，agent 会误判"改成功了"或"改失败了"，两个都错。
pub fn item_in_trash(db: &Db, item_id: &str) -> Result<bool, DbError> {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT 1 FROM todo_item i
               JOIN todo_list l ON l.id = i.list_id
              WHERE i.id = ?1 AND (l.group_id = ?2 OR l.deleted_at IS NOT NULL)",
            params![item_id, TRASH_GROUP_ID],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
    })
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

// ⚠️ 2026-10-19：**删掉了物理删除版**的 `delete_list` / `delete_group`
// （原本是 `DELETE FROM todo_list`）。
//
// 煊的判据：todo 数据一辈子装不满 10MB，物理删除**没有收益，只有风险**。
// 现在删列表 = 扔进废纸篓组（[`delete_list`]），删组 = 列表回未分组（[`delete_group`]）。
// 两个函数名没变，但语义从"毁掉"变成了"挪走" —— 数据一行都不丢。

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

    /// ⭐⭐ 删列表 = **扔进废纸篓组**，不是物理删除。
    ///
    /// 关键断言：`list_id` **不变**（item 还在原来的列表里），
    /// 但 `query_items` **查不到**它了。
    #[test]
    fn deleting_a_list_moves_it_to_trash_and_hides_its_items() {
        let db = fresh();
        let l = create_list(&db, "会进废纸篓的列表", None).unwrap();
        let it = create_item(&db, input("别把我弄丢", Some(&l.id))).unwrap();

        // 删之前查得到
        assert!(query_items(&db, &TodoQuery::default())
            .unwrap()
            .iter()
            .any(|x| x.id == it.id));

        assert!(delete_list(&db, &l.id).unwrap());

        // ① item 还在，而且 **list_id 没变**（不是变孤儿）
        let still = item(&db, &it.id).unwrap().unwrap();
        assert_eq!(
            still.list_id.as_deref(),
            Some(l.id.as_str()),
            "item 不该变孤儿 —— 它还在那个列表里，只是列表进了废纸篓"
        );
        assert_eq!(still.content, "别把我弄丢");

        // ② 但正常视图查不到了（含「任务」这种不限 list_id 的）
        assert!(
            !query_items(&db, &TodoQuery::default())
                .unwrap()
                .iter()
                .any(|x| x.id == it.id),
            "废纸篓里的条目不该出现在任何正常视图"
        );

        // ③ 列表本身也不在 lists() 里了，但**在废纸篓里**
        assert!(!lists(&db).unwrap().iter().any(|x| x.id == l.id));
        assert!(trash_lists(&db).unwrap().iter().any(|x| x.id == l.id));

        // ④ 按 id 查还查得到（agent 的 hint 靠这个）
        assert!(item_in_trash(&db, &it.id).unwrap());
    }

    /// ⭐ 从废纸篓恢复 ⇒ 条目重新出现在正常视图里。
    #[test]
    fn restoring_a_list_brings_its_items_back() {
        let db = fresh();
        let l = create_list(&db, "来回折腾", None).unwrap();
        let it = create_item(&db, input("会回来的", Some(&l.id))).unwrap();

        delete_list(&db, &l.id).unwrap();
        assert!(!query_items(&db, &TodoQuery::default())
            .unwrap()
            .iter()
            .any(|x| x.id == it.id));

        assert!(restore_list(&db, &l.id).unwrap());
        assert!(
            query_items(&db, &TodoQuery::default())
                .unwrap()
                .iter()
                .any(|x| x.id == it.id),
            "恢复之后必须回来"
        );
        // 恢复到「未分组」
        assert!(list(&db, &l.id).unwrap().unwrap().group_id.is_none());
        assert!(!trash_lists(&db).unwrap().iter().any(|x| x.id == l.id));
    }

    /// ⭐⭐ 清空废纸篓 = **软删除**：一行都不删，只是谁都不显示。
    #[test]
    fn emptying_trash_soft_deletes_without_losing_data() {
        let db = fresh();
        let l = create_list(&db, "要被清空的", None).unwrap();
        let it = create_item(&db, input("数据还在", Some(&l.id))).unwrap();
        delete_list(&db, &l.id).unwrap();

        assert_eq!(empty_trash(&db).unwrap(), 1, "应该标记了 1 个列表");

        // ① 废纸篓里也不显示了
        assert!(!trash_lists(&db).unwrap().iter().any(|x| x.id == l.id));

        // ② 正常视图更查不到
        assert!(!query_items(&db, &TodoQuery::default())
            .unwrap()
            .iter()
            .any(|x| x.id == it.id));

        // ③ ⭐ 但数据一行都没少 —— 直接查库验证（绕过所有业务过滤）
        let raw_list: i64 = db
            .with(|c| Ok(c.query_row("SELECT count(*) FROM todo_list WHERE id = ?1", [&l.id], |r| r.get(0))?))
            .unwrap();
        let raw_item: i64 = db
            .with(|c| Ok(c.query_row("SELECT count(*) FROM todo_item WHERE id = ?1", [&it.id], |r| r.get(0))?))
            .unwrap();
        assert_eq!(raw_list, 1, "列表数据必须还在（软删除）");
        assert_eq!(raw_item, 1, "条目数据必须还在（软删除）");
    }

    /// ⭐ 删组 = 组消失、列表全部变「未分组」（MS To Do 的做法）。
    /// **列表不进废纸篓** —— 组只是容器，删容器不该毁内容。
    #[test]
    fn deleting_a_group_just_ungroups_its_lists() {
        let db = fresh();
        let g = create_group(&db, "要删的组").unwrap();
        let a = create_list(&db, "里面的 A", Some(&g.id)).unwrap();
        let b = create_list(&db, "里面的 B", Some(&g.id)).unwrap();
        let it = create_item(&db, input("A 里的条目", Some(&a.id))).unwrap();

        assert!(delete_group(&db, &g.id).unwrap());

        // ① 组没了
        assert!(!groups(&db).unwrap().iter().any(|x| x.id == g.id));

        // ② 两个列表都活着，而且都在「未分组」
        for l in [&a, &b] {
            let got = list(&db, &l.id).unwrap().unwrap();
            assert!(got.group_id.is_none(), "删组之后列表应该变未分组");
        }

        // ③ 条目也活着，而且照常能查到（没进废纸篓）
        assert!(query_items(&db, &TodoQuery::default())
            .unwrap()
            .iter()
            .any(|x| x.id == it.id));
        assert!(!item_in_trash(&db, &it.id).unwrap());
    }

    /// ⚠️ 废纸篓组本身不许删 —— 删了整套机制就没有锚点了。
    #[test]
    fn trash_group_cannot_be_deleted() {
        let db = fresh();
        assert!(!delete_group(&db, TRASH_GROUP_ID).unwrap());
    }

    /// 废纸篓组不出现在 `groups()` 里（它是固定入口，不是普通分组）。
    #[test]
    fn trash_group_is_hidden_from_normal_tree() {
        let db = fresh();
        assert!(!groups(&db).unwrap().iter().any(|g| g.id == TRASH_GROUP_ID));
    }

    /// ⚠️ 孤儿条目（没有列表）**必须留在「任务」视图里** ——
    /// 它们不是"被删掉的"，只是"没有归属"。
    /// （废纸篓过滤要是写成 `list_id NOT IN (...)` 而不带 `IS NULL` 分支，它们会一起消失）
    #[test]
    fn orphan_items_survive_the_trash_filter() {
        let db = fresh();
        let orphan = create_item(&db, input("没有列表的待办", None)).unwrap();
        assert!(
            query_items(&db, &TodoQuery::default())
                .unwrap()
                .iter()
                .any(|x| x.id == orphan.id),
            "孤儿条目不该被废纸篓过滤误伤"
        );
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

    // ───────────── 改名 / 移动归属（2026-10-19）─────────────

    #[test]
    fn rename_list_and_group() {
        let db = fresh();
        let g = create_group(&db, "旧组名").unwrap();
        let l = create_list(&db, "旧列表名", Some(&g.id)).unwrap();

        assert!(rename_list(&db, &l.id, "  新列表名  ").unwrap());
        assert!(rename_group(&db, &g.id, "新组名").unwrap());

        // ⚠️ 前后空白被 trim 掉（粘贴名字时常带空格）
        assert_eq!(list(&db, &l.id).unwrap().unwrap().name, "新列表名");
        assert_eq!(
            groups(&db).unwrap().iter().find(|x| x.id == g.id).unwrap().name,
            "新组名"
        );
    }

    /// ⚠️ 空名字**不写库** —— 否则左树会多一条认不出的空白行。
    #[test]
    fn rename_with_blank_name_is_a_noop() {
        let db = fresh();
        let g = create_group(&db, "有名字").unwrap();
        let l = create_list(&db, "也有名字", Some(&g.id)).unwrap();

        assert!(!rename_list(&db, &l.id, "   ").unwrap());
        assert!(!rename_group(&db, &g.id, "").unwrap());

        assert_eq!(list(&db, &l.id).unwrap().unwrap().name, "也有名字");
        assert_eq!(
            groups(&db).unwrap().iter().find(|x| x.id == g.id).unwrap().name,
            "有名字"
        );
    }

    #[test]
    fn rename_missing_id_reports_false() {
        let db = fresh();
        assert!(!rename_list(&db, "nope", "x").unwrap());
        assert!(!rename_group(&db, "nope", "x").unwrap());
    }

    /// ⭐ 拖进组 / 拖出来 —— 「列表可以脱离所有组」是这个功能的重点。
    #[test]
    fn move_list_in_and_out_of_group() {
        let db = fresh();
        let g = create_group(&db, "组").unwrap();
        let orphan = create_list(&db, "开始是孤儿", None).unwrap();
        assert!(orphan.group_id.is_none());

        // 拖进组
        assert!(move_list(&db, &orphan.id, Some(&g.id)).unwrap());
        assert_eq!(
            list(&db, &orphan.id).unwrap().unwrap().group_id.as_deref(),
            Some(g.id.as_str())
        );

        // 拖出来 ⇒ 变孤儿（**不是删除，数据还在**）
        assert!(move_list(&db, &orphan.id, None).unwrap());
        assert!(list(&db, &orphan.id).unwrap().unwrap().group_id.is_none());

        // 组还在，只是空了
        assert!(groups(&db).unwrap().iter().any(|x| x.id == g.id));
    }

    /// 移过去之后 sort_order 取**目标组内**的 max+1，不跟组里的人撞号。
    #[test]
    fn move_list_gets_a_fresh_sort_order_inside_target_group() {
        let db = fresh();
        let g = create_group(&db, "组").unwrap();
        let _a = create_list(&db, "组内一", Some(&g.id)).unwrap();
        let _b = create_list(&db, "组内二", Some(&g.id)).unwrap();
        let outside = create_list(&db, "外面", None).unwrap();

        move_list(&db, &outside.id, Some(&g.id)).unwrap();

        let moved = list(&db, &outside.id).unwrap().unwrap();
        assert_eq!(moved.sort_order, 2, "组内已有 0/1，移进来的应该是 2");
        // 组内没有重复的 sort_order
        let mut orders: Vec<i64> = lists(&db)
            .unwrap()
            .into_iter()
            .filter(|l| l.group_id.as_deref() == Some(g.id.as_str()))
            .map(|l| l.sort_order)
            .collect();
        let n = orders.len();
        orders.sort_unstable();
        orders.dedup();
        assert_eq!(orders.len(), n, "组内 sort_order 不许重复");
    }

    #[test]
    fn move_missing_list_reports_false() {
        let db = fresh();
        assert!(!move_list(&db, "nope", None).unwrap());
    }
}
