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
//! 3. **不做「软删除字段」**：`cancelled` 就是软删除 —— **entry / list / group 三样都走它**。
//!    全仓没有任何物理删除入口（2026-12-03 把条目那一条 `DELETE FROM` 也改掉了：
//!    同一张界面上删列表能救、删条目不能救，是不一致）。
//!
//! ## schema 版本
//!
//! `v1` 一次性把三张表建好。将来加字段走 `v2`（`ALTER TABLE`），**不跳版**。

use super::db::{Db, DbError};
use super::domain::todo::{
    may_delete, may_update_as, new_id, normalize_due_at, now, DeleteOutcome, TodoGroup,
    TodoGroupNode, TodoItem, TodoItemInput, TodoItemPatch, TodoList, TodoListBrief, TodoNote,
    TodoQuery, TodoStats, TodoStatus, TodoTrashBucket, TodoTree, UpdateOutcome,
};
use rusqlite::{params, Connection, OptionalExtension, Row};

/// schema 版本 —— 加字段时 +1，并在 [`MIGRATIONS`] 里追加一段。
pub const MODULE: &str = "todo";
/// ⚠️ **加迁移就必须改这里** —— 它跟 `MIGRATIONS` 的最后一项是同一个数。
/// 忘了改 ⇒ `migrate_is_idempotent` 会挂（它断言库里版本 == 这个常量）。
pub const SCHEMA_VERSION: i64 = 7;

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

/// v3：`note` 从单列拆成独立表 `todo_note`，并新增自由标签表 `todo_tag`。
///
/// ## 为什么要拆（煊 2026-10-19）
///
/// 单列 JSON / 单列文本改一条要**整组重写**，费 token，且并发下容易丢更新
/// （两个 agent 同时追加，后写的覆盖前写的）。独立表是 `INSERT` / `UPDATE` 一行，
/// 天然增量、天然并发安全。
///
/// ## ⚠️ 旧 `note` 列**留着不删**，值搬进 `todo_note` 第一条
///
/// 不 `DROP COLUMN` 的两个理由：
/// 1. SQLite 的 `DROP COLUMN` 要 3.35+，旧库可能有更老的（迁移一旦失败，用户库打不开）
/// 2. 万一搬值出问题，原数据还在 —— **用户数据不可逆操作一律不做**
///
/// 新代码不再读写这一列（`create_item` 写 NULL，`row_to_item` 不读它），
/// 它就变成一块"历史化石"，占几十字节，无所谓。
///
/// ## ⚠️ `todo_tag` **没有定义表**
///
/// 判据（煊）：tag ≠ label。**不用先建一个 tag 才能打** ——
/// 它就是个自由字符串，用来标记好找，也可以随手吐槽。
/// 有定义表就要维护"未使用的 tag"、要处理重命名、要处理删除时级联 —— 全是白给的复杂度。
const V3: &str = "
CREATE TABLE IF NOT EXISTS todo_note (
    id         TEXT PRIMARY KEY,
    item_id    TEXT NOT NULL REFERENCES todo_item(id) ON DELETE CASCADE,
    body       TEXT NOT NULL,
    created_at TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_todo_note_item ON todo_note(item_id);

CREATE TABLE IF NOT EXISTS todo_tag (
    item_id TEXT NOT NULL REFERENCES todo_item(id) ON DELETE CASCADE,
    tag     TEXT NOT NULL,
    PRIMARY KEY (item_id, tag)
);

CREATE INDEX IF NOT EXISTS idx_todo_tag_tag ON todo_tag(tag);

-- 把旧 note 列里已有的正文搬成第一条笔记（⚠️ 空串也跳过：空正文没有意义）
INSERT INTO todo_note (id, item_id, body, created_at, sort_order)
SELECT 'migrated-' || i.id, i.id, i.note, i.updated_at, 0
  FROM todo_item i
 WHERE i.note IS NOT NULL AND trim(i.note) <> ''
   AND NOT EXISTS (SELECT 1 FROM todo_note n WHERE n.item_id = i.id);
";

/// v4：给笔记补 `author`（谁写的）。
///
/// ## 为什么需要它（煊 2026-10-21 拍板）
///
/// issue #15 的定案里明写：
/// > 用户打开 detail 看到 **agent 最后的评论**，可以从评论里点开跳转他的产物
///
/// 而 v3 的 `todo_note` 只有 `body / created_at / sort_order` —— **显示不出"谁说的"**。
/// 详情抽屉里每条笔记的卡片头都要「谁写的 + 时间」，没有 author 就只剩时间。
///
/// ## 取值编码跟 `todo_item.created_by` **同一套**
///
/// `"user"` / `"agent:<name>"` —— 同一件事在两个字段上用两套编码，
/// 迟早要在某处写转换代码，然后漏一处。
///
/// ## ⚠️ 为什么是 `NOT NULL DEFAULT 'user'` 而不是可空
///
/// SQLite 的 `ALTER TABLE ADD COLUMN` **不允许** `NOT NULL` 不带 `DEFAULT`
/// （除非表是空的）。既然必须给默认值，`'user'` 是唯一合理的：
///
/// - v3 之前只有人类会写 note（agent 的 todo 工具还没做）⇒ 旧数据本来就是人写的
/// - 迁移时真库 **0 条笔记**（2026-10-21 实测），所以这个推断即使错了也不影响任何数据
///
/// ⚠️ 代价：将来若有代码 `INSERT` 忘了带 author，会**静默**变成 `'user'`。
/// 这条风险靠"SQL 只在 `todo.rs` 一处"这条纪律兜着（见文件头）。
const V4: &str = "
ALTER TABLE todo_note ADD COLUMN author TEXT NOT NULL DEFAULT 'user';
";

/// v5：给条目补审批时刻 `approved_at`（#1362 / 2026-12-05）。
///
/// ## 为什么单独一列，不复用 `completed_at`
///
/// 煊 2026-12-05 拍的审批流程：done 条目要有「待审批 / 已通过」两态，
/// 通过 = 发一条 note + 打通过标记，打回 = 发 note + 状态回 doing。
///
/// `completed_at` 记「**何时做完**」（随 status→done 自动填），
/// `approved_at` 记「**人有没有审过**」—— 两件事。复用会让「刚做完还没审」
/// 和「审过了」无法区分，而那正是审批流程要管的唯一区别。
///
/// ## 为什么可空、不 NOT NULL
///
/// 可空 = 待审批，天然表达两态；`ALTER TABLE ADD COLUMN` 也不允许
/// NOT NULL 不带 DEFAULT（见 v4 同理）。status 离开 done 时由 update 清掉。
const V5: &str = "
ALTER TABLE todo_item ADD COLUMN approved_at TEXT;
";

/// v6：全局设置表，目前只有一个住户 —— 「todo 自动通知」开关。
///
/// ## 为什么是通用 kv 表、不是 `todo_notify_enabled` 一列布尔
///
/// 开关是**全局**的（不挂在某条 todo / 某个 agent 上），而且这类「省 token、
/// 别叫醒我」的偏好以后还会加（通知中心、静默时段……）。一列布尔每加一个就要
/// 一次 `ALTER TABLE`，kv 表则只在第一次建、之后写 key 即可。值为 TEXT，
/// 读时按 key 决定怎么解析。
///
/// ⚠️ 表名带 `todo_` 前缀是为了留在 todo 这个 module 的迁移账本里 ——
/// `Db::migrate` 是按 module 记版本的，混进别的 module 会踩版本冲突。
const V6: &str = "
CREATE TABLE IF NOT EXISTS todo_setting (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
";

/// v7：**条目也能进废纸篓**（煊 2026-12-16 拍板）。
///
/// ## 为什么条目要自己两列，而不是继续借 `status = 'cancelled'`
///
/// `status` 管「这件事做没做」，`cancelled` 的语义是「不做了」（还在「已取消」组里看得见，能改回）。
/// 那和「扔进废纸篓」是两件事：用户攒了一堆 done 的孤儿条目想清掉，
/// 而 done 条目根本没有删除入口。
///
/// 所以拆两个维度：
///
/// | 列 | 管什么 | 用在哪 |
/// |---|---|---|
/// | `trashed_at` | 进废纸篓（可在废纸篓里恢复） | 条目桶的 `WHERE trashed_at IS NOT NULL` |
/// | `deleted_at` | 已清空（界面永远不再显示，**行还在**） | 跟 `todo_list.deleted_at` 同一含义 |
///
/// 列表进废纸篓仍然是「组」那套（`group_id = 'trash'`）—— 不改它们：
/// 列表桶和条目桶在 `trash_buckets()` 里汇到同一张桶表，界面看不出来。
///
/// ⚠️ `query_items` 里**必须**补上这两列的过滤，漏一个就是幽灵数据。
const V7: &str = "
ALTER TABLE todo_item ADD COLUMN trashed_at TEXT;
ALTER TABLE todo_item ADD COLUMN deleted_at TEXT;
";

/// 迁移表 —— 追加版本时在这里加一行 `(7, V7)`。
const MIGRATIONS: &[(i64, &str)] = &[
    (1, V1),
    (2, V2),
    (3, V3),
    (4, V4),
    (5, V5),
    (6, V6),
    (7, V7),
];

/// 确保 schema 到位（幂等，每次启动都可以调）。
///
/// ⚠️ `&Db` 不是 `&mut Db` —— 宿主（Tauri `manage`）只给 `&T`，见 [`Db::migrate`]。
pub fn migrate(db: &Db) -> Result<(), DbError> {
    for (version, sql) in MIGRATIONS {
        db.migrate(MODULE, *version, sql)?;
    }
    Ok(())
}

// ─────────────────── 全局设置（todo 通知开关）───────────────────

/// 自动通知开关在 `todo_setting` 表里的 key。
///
/// 收成一个常量，是为了让「写侧」和「读侧」不能各拼一个字符串 —— 那种
/// 漂移不会报错，只会表现为「关了没用」，跟 `EXPECTS_REPLY_KEY` 同一条理由。
pub const KEY_NOTIFY_ENABLED: &str = "notify_enabled";

/// todo 自动通知（派活唤醒信）**是否开启**。
///
/// ⚠️ **读不到 = 开**（fail-open）—— 两条理由：
/// 1. 老库还没跑到 v6 迁移、或者别的进程读到旧 schema 时，行为必须跟
///    加开关之前**一模一样**（照常通知），不能因为一行缺失就静默关掉通知。
/// 2. 开关是「省 token」的偏好，不是安全闸；放宽容错比误关更安全。
///
/// 值只有 `"0"` 表示关，其它任何值（含缺失）都表示开 —— 不用 `parse::<bool>()`，
/// 那会把手改脏的值当成关，反而制造「我没关却静默了」。
pub fn notify_enabled(db: &Db) -> bool {
    db.with(|c| {
        let v: Option<String> = c
            .query_row(
                "SELECT value FROM todo_setting WHERE key = ?1",
                params![KEY_NOTIFY_ENABLED],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v.as_deref() != Some("0"))
    })
    .unwrap_or(true)
}

/// 开 / 关 todo 自动通知。写的是**全局**开关：用户和 agent 两条写入路都读它。
///
/// 幂等：重复写同一个值不报错（`INSERT ... ON CONFLICT DO UPDATE`）。
pub fn set_notify_enabled(db: &Db, enabled: bool) -> Result<(), DbError> {
    let value = if enabled { "1" } else { "0" };
    db.with(|c| {
        c.execute(
            "INSERT INTO todo_setting(key, value) VALUES(?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![KEY_NOTIFY_ENABLED, value],
        )?;
        Ok(())
    })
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

fn row_to_note(r: &Row) -> rusqlite::Result<TodoNote> {
    Ok(TodoNote {
        id: r.get("id")?,
        item_id: r.get("item_id")?,
        body: r.get("body")?,
        // v4 起有这个列；迁移给旧数据补的默认值是 'user'
        author: r.get("author")?,
        created_at: r.get("created_at")?,
        sort_order: r.get("sort_order")?,
    })
}

/// ⚠️ `row_to_item` **只读 `todo_item` 那一行** —— notes / tags 在别的表里，
/// 由 [`attach_children`] 补。所以这里给它们空 vec 占位，别在这里写查询。
fn row_to_item(r: &Row) -> rusqlite::Result<TodoItem> {
    let status: String = r.get("status")?;
    Ok(TodoItem {
        id: r.get("id")?,
        list_id: r.get("list_id")?,
        content: r.get("content")?,
        // 由 attach_children 填
        notes: Vec::new(),
        tags: Vec::new(),
        // ⚠️ 未知状态不 panic：退回 pending（宁可显示错一态，也不让整个列表打不开）
        status: TodoStatus::parse(&status).unwrap_or(TodoStatus::Pending),
        starred: r.get::<_, i64>("starred")? != 0,
        assignee: r.get("assignee")?,
        due_at: r.get("due_at")?,
        my_day_at: r.get("my_day_at")?,
        completed_at: r.get("completed_at")?,
        // v5 起有这个列；迁移给旧数据补的默认值是 NULL = 待审批
        approved_at: r.get("approved_at")?,
        created_by: r.get("created_by")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
        sort_order: r.get("sort_order")?,
        // 由 attach_children 补（**读时 join，不落库**）
        list_name: None,
        group_name: None,
    })
}

/// 给一批条目补上 `notes` / `tags` / `list_name` / `group_name`。
///
/// ## ⚠️ 为什么是「一次查完再分配」而不是「每条查一次」
///
/// N+1：100 条待办就是 200 次查询。一次 `WHERE item_id IN (...)` 只要 2 次。
///
/// ## 为什么不做 join
///
/// join 会让「一条 item 有 3 条笔记」变 3 行，回来还得再去重 —— 去重逻辑比这里复杂。
/// 分开查 + 内存里分桶更直白。
fn attach_children(c: &rusqlite::Connection, items: &mut [TodoItem]) -> Result<(), DbError> {
    if items.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
    let ph = vec!["?"; ids.len()].join(",");

    // ── notes ──
    let note_sql =
        format!("SELECT * FROM todo_note WHERE item_id IN ({ph}) ORDER BY sort_order, created_at");
    let mut by_item: std::collections::HashMap<String, Vec<TodoNote>> =
        std::collections::HashMap::new();
    {
        let mut stmt = c.prepare(&note_sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(ids.iter()), row_to_note)?;
        for n in rows {
            let n = n?;
            by_item.entry(n.item_id.clone()).or_default().push(n);
        }
    }

    // ── tags ──
    let mut by_tag: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    {
        let tag_sql =
            format!("SELECT item_id, tag FROM todo_tag WHERE item_id IN ({ph}) ORDER BY tag");
        let mut stmt = c.prepare(&tag_sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(ids.iter()), |r| {
            Ok((r.get::<_, String>("item_id")?, r.get::<_, String>("tag")?))
        })?;
        for row in rows {
            let (item_id, tag) = row?;
            by_tag.entry(item_id).or_default().push(tag);
        }
    }

    // ── list_name / group_name（读时 join，不落库）──
    //
    // ⚠️ 跟 notes/tags 同一个手法：**一次 IN 查完再分桶**，不是每条查一次。
    //    100 条待办 = 1 次查 list + 1 次查 group，不是 200 次。
    //
    // ⚠️ 为什么不在主查询里 LEFT JOIN：主查询只在 `query_items` 一处，
    //    而 `item()`（单条）走另一条 SQL —— 两处 JOIN 就是两处会漂移的地方。
    //    放在这里，**两个入口自动都覆盖**（这正是 attach_children 存在的理由）。
    let mut list_name: std::collections::HashMap<String, (String, Option<String>)> =
        std::collections::HashMap::new();
    {
        let list_ids: Vec<String> = items
            .iter()
            .filter_map(|i| i.list_id.clone())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();

        if !list_ids.is_empty() {
            let lph = vec!["?"; list_ids.len()].join(",");
            let sql = format!("SELECT id, name, group_id FROM todo_list WHERE id IN ({lph})");
            let mut stmt = c.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(list_ids.iter()), |r| {
                Ok((
                    r.get::<_, String>("id")?,
                    r.get::<_, String>("name")?,
                    r.get::<_, Option<String>>("group_id")?,
                ))
            })?;
            for row in rows {
                let (id, name, gid) = row?;
                list_name.insert(id, (name, gid));
            }
        }
    }

    // ── group 名字（第二跳：条目 → list → group）──
    //
    // ⚠️ 只有真归了组的才查。全是孤儿 / 全没归组时这一跳直接跳过。
    let group_ids: Vec<String> = list_name
        .values()
        .filter_map(|(_, gid)| gid.clone())
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    let mut group_name: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    if !group_ids.is_empty() {
        let gph = vec!["?"; group_ids.len()].join(",");
        let sql = format!("SELECT id, name FROM todo_group WHERE id IN ({gph})");
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(group_ids.iter()), |r| {
            Ok((r.get::<_, String>("id")?, r.get::<_, String>("name")?))
        })?;
        for row in rows {
            let (id, name) = row?;
            group_name.insert(id, name);
        }
    }

    for it in items.iter_mut() {
        if let Some(v) = by_item.remove(&it.id) {
            it.notes = v;
        }
        if let Some(v) = by_tag.remove(&it.id) {
            it.tags = v;
        }
        // ⚠️ 列表/分组**在废纸篓里也照样补名字** ——
        //    查询已经把它们过滤掉了（除非显式查废纸篓），
        //    这里的职责只是"能查到就补上"，不重复做权限判断。
        if let Some(lid) = &it.list_id {
            if let Some((name, gid)) = list_name.get(lid) {
                it.list_name = Some(name.clone());
                if let Some(g) = gid {
                    it.group_name = group_name.get(g).cloned();
                }
            }
        }
    }
    Ok(())
}

/// 全部组（按 sort_order）。
pub fn groups(db: &Db) -> Result<Vec<TodoGroup>, DbError> {
    db.with(|c| {
        // ⚠️ **排除废纸篓** —— 它是 well-known 组（[`TRASH_GROUP_ID`]），
        //    但**不该出现在左树里当普通分组画**：左树是"活的东西"的导航，
        //    废纸篓有自己固定的入口（点它内容区切成废纸篓视图）。
        //    不排除的话，用户会看到一个叫 trash 的组，还能往里拖东西。
        let mut stmt =
            c.prepare("SELECT * FROM todo_group WHERE id <> ?1 ORDER BY sort_order, created_at")?;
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
                        AND i.status IN ('pending','doing')
                        AND i.trashed_at IS NULL AND i.deleted_at IS NULL) AS open_count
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

/// 组装目录树（`legion_todo_groups` 的数据源）。
///
/// ## ⚠️ 归桶规则跟前端 `buildTree()` **必须一致**
///
/// 前端 `model.ts` 里有一份同样逻辑（画左树用）。两份实现必然要人工对齐，
/// 所以规则写死在这里，改的时候两边一起改：
///
/// 1. `group_id` 为空 ⇒ 未分组
/// 2. `group_id` **指向一个已不存在的组** ⇒ 也算未分组
///    （组被删了但列表还在 —— 不能让它凭空消失）
/// 3. 顺序沿用 `groups()` / `lists()` 各自查出来的顺序（它们已经排好）
pub fn tree(db: &Db) -> Result<TodoTree, DbError> {
    let gs = groups(db)?;
    let ls = lists(db)?;

    let known: std::collections::HashSet<&str> = gs.iter().map(|g| g.id.as_str()).collect();
    let mut by_group: std::collections::HashMap<String, Vec<TodoListBrief>> =
        std::collections::HashMap::new();
    let mut ungrouped: Vec<TodoListBrief> = Vec::new();

    for l in ls {
        let brief = TodoListBrief {
            id: l.id.clone(),
            name: l.name.clone(),
            open_count: l.open_count,
        };
        match l.group_id.as_deref() {
            // 规则 ①②：有组且组还活着 ⇒ 归组；否则 ⇒ 未分组
            Some(gid) if known.contains(gid) => {
                by_group.entry(gid.to_string()).or_default().push(brief);
            }
            _ => ungrouped.push(brief),
        }
    }

    Ok(TodoTree {
        groups: gs
            .into_iter()
            .map(|g| {
                let lists = by_group.remove(&g.id).unwrap_or_default();
                TodoGroupNode {
                    id: g.id,
                    name: g.name,
                    lists,
                }
            })
            .collect(),
        ungrouped,
    })
}

/// 一个模块的**计数快照**（`legion_todo_status` 的数据源）。
///
/// ## ⭐ 为什么是独立一个函数，而不是「让 query_items 多回一个 total」
///
/// 明细和概览是**两种读取意图**：
///
/// | | `query_items` | `stats` |
/// |---|---|---|
/// | 回什么 | 条目**正文** | 只有**数字** |
/// | 体量 | 随条数线性增长（一条带笔记 ≈ 200 token） | 恒定（十几个计数） |
/// | 受 limit 约束 | 是 | **否** —— 根本没有"条数"这个概念 |
///
/// ⇒ 用同一个函数兼，就得在"要不要截断"上纠结。分开之后
/// **全貌永远可见**，而明细才需要 limit（见 `docs/tool-design.md` §0.5.2）。
///
/// ## ⚠️ 不复用 `query_items` 再在内存里数
///
/// 那是"把 200 条正文读出来只为了数一下" —— 白花 IO 和内存。
/// 这里直接 `COUNT(*) GROUP BY`，数据库干它擅长的事。
/// 统计整个模块（`legion_todo_status` 的 `scope: "all"`）。
pub fn stats(db: &Db) -> Result<TodoStats, DbError> {
    stats_matching(db, None)
}

/// 只看**某个归属者**名下的计数快照（`scope: "mine"` / `legion_todo_my` 的 `doneByMe`）。
///
/// ## ⚠️ `lists` / `groups` / `trash` 三项**仍是模块级**，不受归属过滤
///
/// 它们数的是目录（列表 / 分组 / 废纸篓），而**列表没有归属者** ——
/// 硬按 assignee 去筛会得到 0，那个 0 是假的（不是「他没有列表」，
/// 是「列表这个东西不归人」）。所以这三项照旧给全模块的值，
/// 调用方要分清：`total` / `by_status` / `by_assignee` 是**他名下的**，
/// 后三项是**模块的**。
pub fn stats_for(db: &Db, assignee: &str) -> Result<TodoStats, DbError> {
    stats_matching(db, Some(assignee))
}

fn stats_matching(db: &Db, who: Option<&str>) -> Result<TodoStats, DbError> {
    use rusqlite::params_from_iter;
    use rusqlite::types::Value;

    let mut st = TodoStats::default();

    // ⚠️ 归属过滤**只加在三个计数上**（总数 / 按状态 / 按归属），
    //    绝不用「拼进 `VISIBLE`」那种写法 —— 那样 `lists` / `groups` 会被
    //    一起筛掉，变成一行都数不出来。
    let (scope_sql, scope_args): (&str, Vec<Value>) = match who {
        Some(a) => (" AND assignee = ?", vec![Value::Text(a.to_string())]),
        None => ("", Vec::new()),
    };

    db.with(|c| {
        // ⚠️ 过滤条件必须跟 `query_items` **一致** —— 否则「status 说 42 条、
        //    list 只给 40 条」就是两套真相。废纸篓那套条件抄过来。
        // ⚠️⚠️ **这对括号不能省**（2026-12-03 踩过）：`VISIBLE` 自己是
        // `A OR B` 的形状，后面再拼一个 ` AND assignee = ?` 时，`AND` 会
        // **只跟 B 结合** ⇒ 变成 `A OR (B AND assignee = ...)`。
        // 而 `A` 是「孤儿条目（`list_id IS NULL`）」—— 那一支把所有孤儿
        // 条目无条件放进结果，归属过滤当场失效（测试量出来「我名下 2 条」
        // 而实际只有 1 条）。加括号才是 `(A OR B) AND assignee = ...`。
        const VISIBLE: &str = "(list_id IS NULL OR list_id NOT IN \
             (SELECT id FROM todo_list WHERE group_id = 'trash' OR deleted_at IS NOT NULL)) \
             AND trashed_at IS NULL AND deleted_at IS NULL";

        // ① 总数
        st.total = c.query_row(
            &format!("SELECT count(*) FROM todo_item WHERE {VISIBLE}{scope_sql}"),
            params_from_iter(scope_args.iter()),
            |r| r.get(0),
        )?;

        // ② 按状态 —— ⚠️ 四种状态**全部预置 0**，不让调用方判断"字段在不在"
        for s in ["pending", "doing", "done", "cancelled"] {
            st.by_status.insert(s.to_string(), 0);
        }
        {
            let mut stmt = c.prepare(&format!(
                "SELECT status, count(*) FROM todo_item WHERE {VISIBLE}{scope_sql} GROUP BY status"
            ))?;
            let rows = stmt.query_map(params_from_iter(scope_args.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (k, n) = row?;
                st.by_status.insert(k, n);
            }
        }

        // ③ 按归属 —— `assignee IS NULL` 归到 `""`（未指派）
        {
            let mut stmt = c.prepare(&format!(
                "SELECT coalesce(assignee, ''), count(*) FROM todo_item WHERE {VISIBLE}{scope_sql} GROUP BY 1"
            ))?;
            let rows = stmt.query_map(params_from_iter(scope_args.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (k, n) = row?;
                st.by_assignee.insert(k, n);
            }
        }

        // ④ 列表 / 分组 / 废纸篓
        st.lists = c.query_row(
            "SELECT count(*) FROM todo_list
              WHERE deleted_at IS NULL AND (group_id IS NULL OR group_id <> 'trash')",
            [],
            |r| r.get(0),
        )?;
        st.groups = c.query_row(
            "SELECT count(*) FROM todo_group WHERE id <> 'trash'",
            [],
            |r| r.get(0),
        )?;
        st.trash = c.query_row(
            // ⚠️ v7：跟界面的废纸篓同口径 —— **桶数**（列表桶 + 条目桶），不是列表数。
            //    只数列表的话，「扔掉了 5 条 done」的账面上 trash 还是 0。
            "SELECT
               (SELECT count(*) FROM todo_list
                 WHERE deleted_at IS NULL AND group_id = 'trash')
             + (SELECT count(*) FROM (
                  SELECT coalesce(list_id, '') AS k FROM todo_item
                   WHERE trashed_at IS NOT NULL AND deleted_at IS NULL
                     AND (list_id IS NULL OR list_id IN
                          (SELECT id FROM todo_list
                            WHERE deleted_at IS NULL AND (group_id IS NULL OR group_id <> 'trash')))
                   GROUP BY k))",
            [],
            |r| r.get(0),
        )?;

        Ok(())
    })?;

    Ok(st)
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

    // ⭐ v7：**条目自己也能进废纸篓**（`trashed_at`） / 被清空（`deleted_at`）。
    //
    // 跟上面那条列表过滤是两条独立的通道：
    //   - 列表在废纸篓里 ⇒ 它的条目全看不见（上面那条）
    //   - 条目被单独扔掉 ⇒ 只挡这一条（这两行）
    // ⚠️ 两条都得在**同一个出口**（本函数）里 —— 散出去写就一定漏。
    wheres.push("trashed_at IS NULL");
    wheres.push("deleted_at IS NULL");

    if let Some(list_id) = &q.list_id {
        wheres.push("list_id = ?");
        args.push(Value::Text(list_id.clone()));
    }
    if let Some(starred) = q.starred {
        wheres.push(if starred {
            "starred = 1"
        } else {
            "starred = 0"
        });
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
    // ⭐ 按归属者筛（`legion_todo_my` 靠它）
    //
    // ⚠️ 只做「等于」，不在这里表达「未指派」—— 那用 `assigned: Some(false)`。
    //    两个字段各管一件事，语义不重叠（见 `TodoQuery.assignee` 的注释）。
    if let Some(who) = &q.assignee {
        wheres.push("assignee = ?");
        args.push(Value::Text(who.clone()));
    }
    // ⭐ 按创建者筛（只读）—— 跟 assignee 正交，两者可同时给。
    if let Some(who) = &q.created_by {
        wheres.push("created_by = ?");
        args.push(Value::Text(who.clone()));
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
        // ⚠️ 先把 statement 用完再 drop —— 后面 attach_children 还要在同一个连接上 prepare
        let mut items = {
            let mut stmt = c.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args.iter()), row_to_item)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        attach_children(c, &mut items)?;
        Ok(items)
    })
}

// ⚠️ 曾经有个 `items_in_group`（跨列表按组取条目）—— 2026-10-18 **删掉**了：
// 「组不是看板，看板不过是同一个 list 的另一种画法」（煊）。
// 没人用的查询就是死代码，留着会让下一个读代码的人以为"组也能当视图"。

// ⚠️ 曾经有个 `smart_view(db, SmartView)` —— 2026-10-19 **删掉**了。
// 「智能视图 = 一次 query 的预置条件」，跟列表视图是同一个查询（见 `query_items`）。
// 留着它 = 同一份 where 逻辑两个入口，然后各自漂移（`All` 漏 `doing` 就是这么来的）。

/// 单条（找不到 = `None`，不是错误）。
///
/// ⚠️ 跟 [`query_items`] **走同一条补全路径**（`attach_children`）——
/// 否则会出现「列表里能看到笔记，点开详情就没了」这种灵异现象。
pub fn item(db: &Db, id: &str) -> Result<Option<TodoItem>, DbError> {
    db.with(|c| {
        let got: Option<TodoItem> = c
            .query_row("SELECT * FROM todo_item WHERE id = ?1", [id], row_to_item)
            .optional()?;
        let Some(mut it) = got else {
            return Ok(None);
        };
        attach_children(c, std::slice::from_mut(&mut it))?;
        Ok(Some(it))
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
    db.with(|c| insert_list_in(c, name, group_id))
}

/// ⭐ P1.1（`#1756`）：在**调用方的事务里**建一张未分组的列表。
///
/// 建白板时顺带建它那张 todo 列表（`board::create_section` 里的同一个 tx）——
/// 所以不自己开路闭包、不开事务：失败要跟调用方的写入一起回滚。
///
/// ⚠️ SQL 仍然只在本模块：board 不直接 `INSERT INTO todo_list`。
/// 不要传 `group_id`（白板的列表落在未分组）—— 现在的调用方只有那里。
pub fn create_list_in(c: &Connection, name: &str) -> Result<TodoList, DbError> {
    insert_list_in(c, name, None)
}

fn insert_list_in(c: &Connection, name: &str, group_id: Option<&str>) -> Result<TodoList, DbError> {
    let next_order: i64 = c.query_row(
        "SELECT coalesce(max(sort_order), -1) + 1 FROM todo_list
          WHERE group_id IS ?1",
        [group_id],
        |r| r.get(0),
    )?;
    let l = TodoList {
        id: new_id(),
        name: name.to_string(),
        group_id: group_id.map(str::to_string),
        sort_order: next_order,
        created_at: now(),
        open_count: 0,
    };
    c.execute(
        "INSERT INTO todo_list (id, name, group_id, sort_order, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![l.id, l.name, l.group_id, l.sort_order, l.created_at],
    )?;
    Ok(l)
}

/// ⭐ 伙伴自带的 todo 列表 —— 名字后缀。
///
/// 名字长成 `<昵称>的todo`（如「小拓的todo」）：感知信息里的 `todo_lists`
/// 会把列表名连同 id 一起报给 agent，带自己名字的那张它一眼就认得出是自己的
/// —— 不用另教「你的 todo 该记到哪张列表」。
pub const AGENT_TODO_LIST_SUFFIX: &str = "的todo";

/// 伙伴的 todo 列表归到哪个组 —— **按名字现找**，不写死 id。
///
/// 组是用户建的（id 是时间戳生成的，记不住）；找不着就叫未分组，
/// 不为了这个自动造一个组（组是用户的界面）。
pub const AGENT_TODO_GROUP_NAME: &str = "Agents";

/// 伙伴的 todo 列表叫什么：`<昵称>的todo`。
pub fn agent_todo_list_name(nickname: &str) -> String {
    format!("{}{}", nickname.trim(), AGENT_TODO_LIST_SUFFIX)
}

/// ⭐ 新建伙伴时给他建一张自己的 todo 列表（`<昵称>的todo`）。
///
/// 返回 `Some(list)` = 这次真建了；`None` = 已经有同名（活着）的列表 —— 不重复建。
///
/// - 归组：有叫 `Agents` 的组就进去；没有就未分组
/// - 「已有」的判据跟 [`lists`] 一个口径：废纸篓里的、清空过的都不算
pub fn ensure_agent_todo_list(db: &Db, nickname: &str) -> Result<Option<TodoList>, DbError> {
    let name = agent_todo_list_name(nickname);
    db.with(|c| {
        let existed: Option<String> = c
            .query_row(
                "SELECT id FROM todo_list
                  WHERE name = ?1 AND deleted_at IS NULL
                    AND (group_id IS NULL OR group_id <> ?2)
                  LIMIT 1",
                params![name, TRASH_GROUP_ID],
                |r| r.get(0),
            )
            .optional()?;
        if existed.is_some() {
            return Ok(None);
        }
        let group_id: Option<String> = c
            .query_row(
                "SELECT id FROM todo_group WHERE name = ?1 AND id <> ?2
                  ORDER BY sort_order, created_at LIMIT 1",
                params![AGENT_TODO_GROUP_NAME, TRASH_GROUP_ID],
                |r| r.get(0),
            )
            .optional()?;
        let list = insert_list_in(c, &name, group_id.as_deref())?;
        Ok(Some(list))
    })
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
///
/// ⚠️ v7：顺便把名下**被单独扔掉的条目**（`trashed_at`）一起放出来。
/// 桶头「恢复」是整桶动作 —— 恢复完列表还留几条在废纸篓里（多出一个同名条目桶）
/// 是障眼法。
pub fn restore_list(db: &Db, id: &str) -> Result<bool, DbError> {
    let ok = move_list(db, id, None)?;
    if ok {
        db.with(|c| {
            c.execute(
                "UPDATE todo_item SET trashed_at = NULL \
                  WHERE list_id = ?1 AND trashed_at IS NOT NULL",
                [id],
            )?;
            Ok(())
        })?;
    }
    Ok(ok)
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
        c.execute(
            "UPDATE todo_list SET group_id = NULL WHERE group_id = ?1",
            [id],
        )?;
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

/// 清空废纸篓 = 给废纸篓里的**列表和条目**打上 `deleted_at` —— **软删除，一行都不删**。
///
/// 打上之后：不在废纸篓里显示、[`query_items`] 也查不到。
/// 但数据还在库里（煊：todo 一辈子装不满 10MB，物理删除只有风险没有收益）。
///
/// ⚠️ v7：除了废纸篓里的列表，**单独进废纸篓的条目**（`trashed_at` 非空）也一起标。
/// 列表在废纸篓里的那些条目不用标 —— 它们跟着列表一起被挡住（[`query_items`] 第一条）。
///
/// 返回：这次标了多少样（列表 + 条目）。
pub fn empty_trash(db: &Db) -> Result<usize, DbError> {
    let ts = crate::domain::todo::now();
    db.with(|c| {
        let lists = c.execute(
            "UPDATE todo_list SET deleted_at = ?2
              WHERE group_id = ?1 AND deleted_at IS NULL",
            params![TRASH_GROUP_ID, ts],
        )?;
        let items = c.execute(
            "UPDATE todo_item SET deleted_at = ?1
              WHERE trashed_at IS NOT NULL AND deleted_at IS NULL",
            params![ts],
        )?;
        Ok(lists + items)
    })
}

/// 这条待办**是不是在废纸篓里**（两种通道：列表在废纸篓，或条目自己被扔进去）。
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
               LEFT JOIN todo_list l ON l.id = i.list_id
              WHERE i.id = ?1
                AND (i.trashed_at IS NOT NULL
                     OR i.deleted_at IS NOT NULL
                     OR l.group_id = ?2
                     OR l.deleted_at IS NOT NULL)",
            params![item_id, TRASH_GROUP_ID],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
    })
}

/// ⭐ 条目**单独**进废纸篓（v7）：打上 `trashed_at`，可在废纸篓里恢复。
///
/// 「进废纸篓」和「`status = cancelled`」是两件事（见 [`V7`]）：
/// 这里**不动 status** —— 一条 done 的待办被扔进废纸篓，它仍然是 done。
///
/// 返回：真的标记了吗（已经扔过 / 没这条 ⇒ `false`）。
pub fn trash_item(db: &Db, id: &str) -> Result<bool, DbError> {
    db.with(|c| {
        let ts = crate::domain::todo::now();
        Ok(c.execute(
            "UPDATE todo_item SET trashed_at = ?2, updated_at = ?2
              WHERE id = ?1 AND trashed_at IS NULL AND deleted_at IS NULL",
            params![id, ts],
        )? > 0)
    })
}

/// 把某个桶里**单独进废纸篓的条目**放出来（清 `trashed_at`）。
///
/// `list_id = None` ⇒ 「未归类」桶（无列表的孤儿条目）。
///
/// ⚠️ 只认「列表还活着」的那一支 —— 列表自己在废纸篓里的那些条目归列表桶，
/// 恢复要走 [`restore_list`]。这里的 WHERE 跟 [`trash_buckets`] 的归桶规则**同一条**，
/// 改一处就得改另一处。
///
/// 返回：放出来了几条。
pub fn restore_trashed_items(db: &Db, list_id: Option<&str>) -> Result<usize, DbError> {
    db.with(|c| {
        Ok(c.execute(
            "UPDATE todo_item SET trashed_at = NULL, updated_at = ?2
              WHERE trashed_at IS NOT NULL AND deleted_at IS NULL
                AND list_id IS ?1
                AND (list_id IS NULL OR list_id IN
                     (SELECT id FROM todo_list
                       WHERE deleted_at IS NULL AND (group_id IS NULL OR group_id <> ?3)))",
            params![list_id, crate::domain::todo::now(), TRASH_GROUP_ID],
        )?)
    })
}

/// ⭐ 废纸篓里的**桶** —— 废纸篓界面上的一个可折叠块（v7）。
///
/// 两种来源汇成同一种东西：
///
/// | 桶 | `list_in_trash` | 怎么来的 |
/// |---|---|---|
/// | 被扔掉的列表 | `true` | `todo_list.group_id = 'trash'`，桶里是它的条目 |
/// | 活列表里被单独扔掉的条目 | `false` | `todo_item.trashed_at` 非空，按 `list_id` 分桶 |
/// | 「未归类」 | `false`、`list_id = None` | 同上，但条目没有列表（孤儿） |
///
/// 顺序：列表桶在前（跟 [`trash_lists`] 同序），条目桶按列表名，未归类垫底。
///
/// ⚠️ 归桶规则（「条目的列表还活着」那一支）跟 [`restore_trashed_items`] 同一条。
pub fn trash_buckets(db: &Db) -> Result<Vec<TodoTrashBucket>, DbError> {
    let trashed_lists = trash_lists(db)?;

    db.with(|c| {
        let mut buckets: Vec<TodoTrashBucket> = Vec::new();

        // ① 列表桶 —— 整个列表在废纸篓里
        for l in &trashed_lists {
            let mut items = {
                let mut stmt = c.prepare(
                    "SELECT * FROM todo_item
                      WHERE list_id = ?1 AND deleted_at IS NULL
                      ORDER BY created_at DESC",
                )?;
                let rows = stmt.query_map([l.id.as_str()], row_to_item)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            attach_children(c, &mut items)?;
            buckets.push(TodoTrashBucket {
                list_id: Some(l.id.clone()),
                name: Some(l.name.clone()),
                list_in_trash: true,
                items,
            });
        }

        // ② 条目桶 —— 活列表里被单独扔掉的条目（+ 未归类）
        let mut item_only = {
            let mut stmt = c.prepare(
                "SELECT i.* FROM todo_item i
                  WHERE i.trashed_at IS NOT NULL AND i.deleted_at IS NULL
                    AND (i.list_id IS NULL OR i.list_id IN
                         (SELECT id FROM todo_list
                           WHERE deleted_at IS NULL AND (group_id IS NULL OR group_id <> ?1)))
                  ORDER BY i.created_at DESC",
            )?;
            let rows = stmt.query_map([TRASH_GROUP_ID], row_to_item)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        attach_children(c, &mut item_only)?;

        // 分桶 → 桶名 → 排序（有列表的按名字，未归类垫底）
        let mut by_list: std::collections::HashMap<Option<String>, Vec<TodoItem>> =
            std::collections::HashMap::new();
        for it in item_only {
            by_list.entry(it.list_id.clone()).or_default().push(it);
        }
        // 列表名（排序 + 桶名都要用）
        let mut names: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        {
            let mut s = c.prepare("SELECT id, name FROM todo_list WHERE deleted_at IS NULL")?;
            let rows = s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (id, name) = row?;
                names.insert(id, name);
            }
        }
        let mut keys: Vec<Option<String>> = by_list.keys().cloned().collect();
        keys.sort_by(|a, b| match (a, b) {
            (Some(x), Some(y)) => names
                .get(x)
                .cloned()
                .unwrap_or_default()
                .cmp(&names.get(y).cloned().unwrap_or_default())
                .then_with(|| x.cmp(y)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        });
        for k in keys {
            let name = k.as_ref().and_then(|id| names.get(id).cloned());
            buckets.push(TodoTrashBucket {
                list_id: k.clone(),
                name,
                list_in_trash: false,
                items: by_list.remove(&k).unwrap_or_default(),
            });
        }

        Ok(buckets)
    })
}

/// `dueAt` 写入口径的仓储层入口：None / 空串 ⇒ None；认不出来 ⇒ 拒（`DbError::InvalidInput`）。
///
/// ⚠️ 归一不在这里写第二份 —— 口径只在 [`normalize_due_at`] 一处（#1767）。
fn due_at_or_reject(raw: Option<&str>) -> Result<Option<String>, DbError> {
    match raw {
        None => Ok(None),
        Some(s) => normalize_due_at(s).map_err(DbError::InvalidInput),
    }
}

/// 把 [`TodoItemInput`] 展开成要落库的一行 + 首条正文 + 规范化标签（纯数据整理）。
fn prepare_item(
    input: TodoItemInput,
) -> Result<(TodoItem, Option<TodoNote>, Vec<String>), DbError> {
    let ts = now();
    let it = TodoItem {
        id: new_id(),
        list_id: input.list_id.filter(|s| !s.is_empty()),
        content: input.content,
        notes: Vec::new(),
        tags: Vec::new(),
        status: input.status.unwrap_or(TodoStatus::Pending),
        starred: input.starred.unwrap_or(false),
        assignee: input.assignee.filter(|s| !s.is_empty()),
        // #1767：裸日期归一成当地 00:00 的 UTC；RFC3339 归一到 UTC 毫秒串；认不出 ⇒ 拒
        due_at: due_at_or_reject(input.due_at.as_deref())?,
        my_day_at: None,
        completed_at: None,
        approved_at: None,
        created_by: input
            .created_by
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "user".to_string()),
        created_at: ts.clone(),
        updated_at: ts,
        sort_order: 0,
        // 由 attach_children 补（**读时 join，不落库**）
        list_name: None,
        group_name: None,
    };

    // ⚠️ author 沿用 created_by —— 我建的条目，第一段正文必然是我写的
    let first_note = input
        .note
        .filter(|s| !s.trim().is_empty())
        .map(|body| TodoNote {
            id: new_id(),
            item_id: it.id.clone(),
            body,
            author: it.created_by.clone(),
            created_at: it.created_at.clone(),
            sort_order: 0,
        });
    let tags = normalize_tags(input.tags.unwrap_or_default());
    Ok((it, first_note, tags))
}

/// 把一条已准备好的条目落库（**不 commit、不 attach_children**）——
/// `create_item` 与 `create_item_in` 共用这一份 SQL。
fn insert_item_in(
    c: &Connection,
    it: &TodoItem,
    first_note: Option<&TodoNote>,
    tags: &[String],
) -> Result<(), DbError> {
    c.execute(
        "INSERT INTO todo_item
            (id, list_id, content, status, starred, assignee, due_at,
             my_day_at, completed_at, created_by, created_at, updated_at, sort_order)
         VALUES (?1,?2,?3,?4,?5,?6,?7,NULL,NULL,?8,?9,?10,?11)",
        params![
            it.id,
            it.list_id,
            it.content,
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
    if let Some(n) = first_note {
        // ⚠️ 首条正文的 author **直接沿用 `created_by`**，不另开一个入参：
        //    「我建的条目，顺手写的第一段正文」——作者必然是创建者。
        //    多一个参数就多一个可以填错的地方（还会造出
        //    created_by=user 但 note.author=agent:xxx 这种怪状态）。
        c.execute(
            "INSERT INTO todo_note (id, item_id, body, author, created_at, sort_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                n.id,
                n.item_id,
                n.body,
                n.author,
                n.created_at,
                n.sort_order
            ],
        )?;
    }
    for tag in tags {
        c.execute(
            "INSERT OR IGNORE INTO todo_tag (item_id, tag) VALUES (?1, ?2)",
            params![it.id, tag],
        )?;
    }
    Ok(())
}

/// ⭐ 在**调用方的事务里**建条目（`legion_core::board::decide` 的 accepted 用）。
///
/// ⚠️ 不 commit、不开事务 —— 要跟调用方的写入一起回滚；也不 `attach_children`
/// （调用方只需要 id / 原字段，补全是读视图的事）。
pub fn create_item_in(c: &Connection, input: TodoItemInput) -> Result<TodoItem, DbError> {
    let (mut it, first_note, tags) = prepare_item(input)?;
    insert_item_in(c, &it, first_note.as_ref(), &tags)?;
    it.notes = first_note.into_iter().collect();
    it.tags = tags;
    Ok(it)
}

/// 新建条目。
///
/// ⚠️ `note` 列**不再写**（v3 起是历史化石），初始正文落成第一条 `todo_note`。
/// 整件事在一个事务里：条目建了但正文没落进去 = 数据悄悄少了半截。
pub fn create_item(db: &Db, input: TodoItemInput) -> Result<TodoItem, DbError> {
    let (mut it, first_note, tags) = prepare_item(input)?;

    db.with(|c| {
        let tx = c.unchecked_transaction()?;
        insert_item_in(&tx, &it, first_note.as_ref(), &tags)?;
        tx.commit()?;
        Ok(())
    })?;

    it.notes = first_note.into_iter().collect();
    it.tags = tags;

    // ⭐⭐ **让 create 的返回走同一个补全出口**（2026-10-21 修）。
    //
    // 原来这里是手动填 notes/tags，**绕过了 attach_children** ——
    // 结果 create 返回的条目没有 list_name / group_name，
    // 而 query_items 和 item() 有。同一个数据结构，三个入口三种完整度。
    //
    // 判据：**补全只能有一个出口**（跟"读条目只能有一个出口"是同一条）。
    // 手动填 = 每加一个补全字段就要记得改三处，而人一定会漏。
    db.with(|c| attach_children(c, std::slice::from_mut(&mut it)))?;

    Ok(it)
}

/// 标签规范化：**去空白、去空串、去重**（保留输入顺序）。
///
/// ⚠️ 不做大小写归一 —— 中文没有大小写，英文标签要不要合并是用户的语义，
/// 平台猜错（`Rust` 和 `rust` 被合并）比不猜更烦人。
fn normalize_tags(raw: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in raw {
        let t = t.trim().to_string();
        if t.is_empty() || out.contains(&t) {
            continue;
        }
        out.push(t);
    }
    out
}

/// 改条目（只改给了的字段）。
///
/// ⚠️ `status` 改成 `done` 时**自动填 `completed_at`**，改回来时清掉 ——
/// 这个规则住在这里，不住在调用方（否则前端和 agent 两条路要各写一遍）。
///
/// ## 笔记的三个动作在同一个事务里
///
/// `add_note` / `update_note` / `delete_note` / `tags` 跟字段更新一起提交：
/// 要么全成，要么全不成。半截成功（条目改了、笔记没落）是最难查的那类 bug。
///
/// ⚠️ 删/改笔记都带 `AND item_id = ?` —— 防止「拿别人的 note id 来删」。
/// 虽然 id 是随机生成的，但**输入检查不该靠 id 猜不到**。
pub fn update_item(db: &Db, id: &str, patch: TodoItemPatch) -> Result<Option<TodoItem>, DbError> {
    let Some(mut cur) = item(db, id)? else {
        return Ok(None);
    };

    if let Some(v) = &patch.content {
        cur.content = v.clone();
    }
    if let Some(v) = patch.starred {
        cur.starred = v;
    }
    if let Some(v) = &patch.assignee {
        cur.assignee = if v.is_empty() { None } else { Some(v.clone()) };
    }
    if let Some(v) = &patch.due_at {
        // #1767：跟新建走同一个口径（空串 = 清空；认不出 ⇒ 拒，不原样落库）
        cur.due_at = due_at_or_reject(Some(v))?;
    }
    if let Some(v) = &patch.list_id {
        cur.list_id = if v.is_empty() { None } else { Some(v.clone()) };
    }
    if let Some(v) = patch.status {
        cur.status = v;
        cur.completed_at = match v {
            TodoStatus::Done => Some(cur.completed_at.clone().unwrap_or_else(now)),
            _ => None,
        };
        // 离开 done ⇒ 审批标记作废（打回时不用再发一次 patch 去清）
        if v != TodoStatus::Done {
            cur.approved_at = None;
        }
    }
    // 审批通过 / 清除：布尔 → 时间戳，repo 独占赋值时间戳。
    // ⚠️ 放在 status 之后 —— 打回同时带 status:doing 时，status 那一支已经清过了，
    //    这里 patch.approved 若是 None 就不动它；若是 Some(false) 也只是再清一次（幂等）。
    if let Some(v) = patch.approved {
        cur.approved_at = if v {
            Some(cur.approved_at.clone().unwrap_or_else(now))
        } else {
            None
        };
    }
    cur.updated_at = now();

    let updated = cur.clone();
    db.with(|c| {
        let tx = c.unchecked_transaction()?;

        tx.execute(
            "UPDATE todo_item SET
                list_id = ?2, content = ?3, status = ?4, starred = ?5,
                assignee = ?6, due_at = ?7, completed_at = ?8, approved_at = ?9,
                updated_at = ?10
             WHERE id = ?1",
            params![
                updated.id,
                updated.list_id,
                updated.content,
                updated.status.as_str(),
                updated.starred as i64,
                updated.assignee,
                updated.due_at,
                updated.completed_at,
                updated.approved_at,
                updated.updated_at
            ],
        )?;

        // ── 追加一条笔记 ──
        if let Some(input) = &patch.add_note {
            if !input.body.trim().is_empty() {
                let next_order: i64 = tx.query_row(
                    "SELECT coalesce(max(sort_order), -1) + 1 FROM todo_note WHERE item_id = ?1",
                    [id],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO todo_note (id, item_id, body, author, created_at, sort_order)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![new_id(), id, input.body, input.author, now(), next_order],
                )?;
            }
        }

        // ── 改指定那条 ──
        if let Some(nu) = &patch.update_note {
            // ⚠️ 空正文 = **不改成空**（跟改名同一个判据：删光点确认，期望是"没改成"）
            if !nu.body.trim().is_empty() {
                tx.execute(
                    "UPDATE todo_note SET body = ?3 WHERE id = ?1 AND item_id = ?2",
                    params![nu.id, id, nu.body],
                )?;
            }
        }

        // ── 删指定那条 ──
        if let Some(nid) = &patch.delete_note {
            tx.execute(
                "DELETE FROM todo_note WHERE id = ?1 AND item_id = ?2",
                params![nid, id],
            )?;
        }

        // ── 标签全量替换 ──
        if let Some(raw) = &patch.tags {
            tx.execute("DELETE FROM todo_tag WHERE item_id = ?1", [id])?;
            for tag in normalize_tags(raw.clone()) {
                tx.execute(
                    "INSERT OR IGNORE INTO todo_tag (item_id, tag) VALUES (?1, ?2)",
                    params![id, tag],
                )?;
            }
        }

        tx.commit()?;
        Ok(())
    })?;

    // ⚠️ **回读**而不是返回 `updated`：notes / tags 是另外两张表算出来的，
    //    拿内存里那份旧的返回，前端会以为"加了笔记但没显示"。
    item(db, id)
}

/// 软删除一条待办 —— **不再是物理删除**（煊 2026-12-03）。
///
/// ## 改之前是什么样
///
/// `DELETE FROM todo_item WHERE id = ?1` —— 真的抺掉。同一张界面上：
/// 删列表进废纸篓（可恢复）、删分组列表回未分组（数据不丢）、**只有删条目一去不返**。
/// 三种“删”两种能救，第三种不能，而用户界面上它们长得一模一样。
///
/// ## 现在
///
/// 状态置 `cancelled`（[`TodoStatus`] 里本来就是为这个准备的，注释写着
/// “软删除”）。条目还在表里、还能被 `include_done` 查到、还能改回来。
/// 物理删**没有任何入口** —— 真要永久删，那是将来的“清空废纸篓”
/// （`todo_list` 那边已经是这个形状：标 `deleted_at`，不删数据）。
///
/// ## 软闸：谁能删谁建的
///
/// 判据在 [`may_delete`] —— **全仓唯一一处**：
///
/// - `user` 删任何（他自己的东西，他做主）
/// - `agent:a` 只能删 `created_by == "agent:a"` 的
///
/// 被拒返回 [`DeleteOutcome::NotOwner`] 而**不是** `Ok(false)` ——
/// 后者会把“没有这条”和“不是你的”合成一个读数，agent 永远不知道自己是撞了墙。
pub fn delete_item(db: &Db, id: &str, actor: &str) -> Result<DeleteOutcome, DbError> {
    // ⚠️ 先读再写（不是一条带条件的 `UPDATE`）：要回真正的 `created_by` 给调用方。
    // 两句话之间没有事务 —— 但这里抢的是“删除”，不是“修改所有权”；
    // `created_by` 一旦定下就不会变（create_item 之后全仓没有一句改它），
    // 所以读到的就是将来写的那份。
    let Some(cur) = item(db, id)? else {
        return Ok(DeleteOutcome::NotFound);
    };
    if !may_delete(actor, &cur.created_by) {
        return Ok(DeleteOutcome::NotOwner {
            created_by: cur.created_by,
        });
    }

    let cancelled = TodoStatus::Cancelled.as_str();
    db.with(|c| {
        c.execute(
            "UPDATE todo_item SET status = ?2, completed_at = NULL, updated_at = ?3 WHERE id = ?1",
            params![id, cancelled, now()],
        )?;
        Ok(())
    })?;
    Ok(DeleteOutcome::Deleted)
}

/// agent 走 `update` 的**唯一入口** —— 先判闸，再交给 [`update_item`]。
///
/// ## ⚠️ 它不是第二份实现
///
/// 闸通过之后**原样调 `update_item`** —— 写库逻辑全仓只有一份。
/// 这里只多一步「这个动作该不该从这条路进来」（[`may_update_as`]）。
///
/// ## 为什么 `update_item` 本体不加 `actor`
///
/// `update_item` 的另一个调用方是 IPC（`todo_cmds::update_todo_item`）——
/// **那是用户界面**，人是全权的，不该被挡。而它还有二十几个测试调用点，
/// 加参数是纯噪音。两个入口两个函数，闸只装在 agent 这条路上。
///
/// ## 先看存在、再判闸///
/// 反过来的话，id 写错的时候会告诉 agent「这个动作请走 delete」——
/// 而那条 id 根本就不存在，它照着去调只会再撞一次。
pub fn update_item_as(
    db: &Db,
    id: &str,
    patch: TodoItemPatch,
    actor: &str,
) -> Result<UpdateOutcome, DbError> {
    if item(db, id)?.is_none() {
        return Ok(UpdateOutcome::NotFound);
    }
    if let Some(reason) = may_update_as(actor, &patch) {
        return Ok(UpdateOutcome::Refused { reason });
    }
    match update_item(db, id, patch)? {
        Some(it) => Ok(UpdateOutcome::Updated(Box::new(it))),
        // 理论上前面刚查过，不会到这儿；但别人可能在这两句之间把它删了
        // （同进程内并发）。拿 `None` 当 `Updated` 会把“没改成”报成“改成了”。
        None => Ok(UpdateOutcome::NotFound),
    }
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
    use crate::domain::todo::{TodoNoteInput, TodoNoteUpdate, UpdateRefusal, ASSIGNEE_USER};

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db
    }

    /// 测试用：造一条笔记（默认"我写的"）。
    fn note(body: &str) -> TodoNoteInput {
        TodoNoteInput {
            body: body.to_string(),
            author: "user".to_string(),
        }
    }

    fn input(content: &str, list: Option<&str>) -> TodoItemInput {
        TodoItemInput {
            list_id: list.map(str::to_string),
            content: content.to_string(),
            ..Default::default()
        }
    }

    /// ⭐⭐ `list_name` / `group_name` 是**读时 join** 出来的。
    ///
    /// 钉住两件事：
    /// ① 两个入口都给（`query_items` 和 `item()`）——
    ///    否则会出现「列表里看得到名字，点开详情就没了」这种灵异现象。
    /// ② **孤儿条目**（没列表）两个字段都是 `None`，不 panic、不瞎填。
    #[test]
    fn list_and_group_names_are_joined_on_read() {
        let db = fresh();
        let g = create_group(&db, "工作").unwrap();
        let l = create_list(&db, "产品设计", Some(&g.id)).unwrap();

        let in_list = create_item(&db, input("列表里的", Some(&l.id))).unwrap();
        let orphan = create_item(&db, input("孤儿", None)).unwrap();

        // ① create 的返回值也带上（它也走 attach_children）
        assert_eq!(in_list.list_name.as_deref(), Some("产品设计"));
        assert_eq!(in_list.group_name.as_deref(), Some("工作"));

        // ② 列表查询
        let all = query_items(&db, &TodoQuery::default()).unwrap();
        let a = all.iter().find(|i| i.id == in_list.id).unwrap();
        assert_eq!(a.list_name.as_deref(), Some("产品设计"));
        assert_eq!(a.group_name.as_deref(), Some("工作"));

        // ③ 单条查询 —— **必须跟列表一致**（这条防的是"点开就没了"）
        let one = item(&db, &in_list.id).unwrap().unwrap();
        assert_eq!(one.list_name.as_deref(), Some("产品设计"));
        assert_eq!(one.group_name.as_deref(), Some("工作"));

        // ④ 孤儿：两个都是 None
        let o = item(&db, &orphan.id).unwrap().unwrap();
        assert!(o.list_name.is_none());
        assert!(o.group_name.is_none());
    }

    /// 列表没归组 ⇒ `group_name` 是 `None`，但 `list_name` 有。
    #[test]
    fn ungrouped_list_has_name_but_no_group_name() {
        let db = fresh();
        let l = create_list(&db, "散装列表", None).unwrap();
        let it = create_item(&db, input("x", Some(&l.id))).unwrap();
        assert_eq!(it.list_name.as_deref(), Some("散装列表"));
        assert!(it.group_name.is_none(), "没归组的列表不该有 group_name");
    }

    /// ⭐ 按归属者筛（`legion_todo_my` 的地基）。
    ///
    /// 钉三件事：
    /// ① 只返回那个人的
    /// ② **跟 `assigned` 不打架** —— 两个字段各管一件事，组合起来语义清楚
    /// ③ `Some("")` 不会意外匹配到未指派的（`assignee = ''` 谁都不等）
    #[test]
    fn query_filters_by_assignee() {
        let db = fresh();
        let me = create_item(&db, input("我的", None)).unwrap();
        let other = create_item(&db, input("别人的", None)).unwrap();
        let free = create_item(&db, input("没人的", None)).unwrap();

        update_item(
            &db,
            &me.id,
            TodoItemPatch {
                assignee: Some("agent:阿呆".into()),
                ..Default::default()
            },
        )
        .unwrap();
        update_item(
            &db,
            &other.id,
            TodoItemPatch {
                assignee: Some("agent:小月".into()),
                ..Default::default()
            },
        )
        .unwrap();

        // ① 按人筛
        let mine = query_items(
            &db,
            &TodoQuery {
                assignee: Some("agent:阿呆".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].id, me.id);

        // ② 跟 assigned 组合：只看某人 + 只要未指派的 ⇒ 空（不打架）
        let combo = query_items(
            &db,
            &TodoQuery {
                assignee: Some("agent:阿呆".into()),
                assigned: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            combo.is_empty(),
            "既有 assignee 又要 assigned=false，必然为空"
        );

        // ③ 空串不等于未指派（未指派的 assignee 是 NULL，不是 ''）
        let empty = query_items(
            &db,
            &TodoQuery {
                assignee: Some(String::new()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(empty.is_empty(), "空串不该匹配到未指派的条目");
        let unassigned = query_items(
            &db,
            &TodoQuery {
                assigned: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(unassigned.len(), 1);
        assert_eq!(unassigned[0].id, free.id);
    }

    /// ⭐ 按**创建者**筛（`legion_todo_list` 的 createdBy 地基）。
    ///
    /// 钉三件事：
    /// ① 只返回那个人建的（按 created_by 列筛，不是 assignee）
    /// ② 跟 `assignee` **正交**、可同时给：阿呆建的、派给小月的 ⇒ 两个条件都命中才返回
    /// ③ 身份编码是完整的 `agent:<name>` / `user`，裸 name 匹配不到
    #[test]
    fn query_filters_by_created_by() {
        let db = fresh();
        let by_adai = create_item(
            &db,
            TodoItemInput {
                created_by: Some("agent:adai".into()),
                ..input("阿呆建的", None)
            },
        )
        .unwrap();
        let by_user = create_item(
            &db,
            TodoItemInput {
                created_by: Some("user".into()),
                ..input("用户建的", None)
            },
        )
        .unwrap();

        // ① 按创建者筛
        let adais = query_items(
            &db,
            &TodoQuery {
                created_by: Some("agent:adai".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(adais.len(), 1);
        assert_eq!(adais[0].id, by_adai.id);

        // ② 正交：阿呆建的 + 派给小月 ⇒ 命中；阿呆建的 + 派给阿呆 ⇒ 空（它没派给阿呆）
        update_item(
            &db,
            &by_adai.id,
            TodoItemPatch {
                assignee: Some("agent:xiaoyue".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let combo = query_items(
            &db,
            &TodoQuery {
                created_by: Some("agent:adai".into()),
                assignee: Some("agent:xiaoyue".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(combo.len(), 1, "created_by 与 assignee 正交、可同时筛");
        let no_hit = query_items(
            &db,
            &TodoQuery {
                created_by: Some("agent:adai".into()),
                assignee: Some("agent:adai".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(no_hit.is_empty(), "阿呆建的这条派给了小月，不是阿呆");

        // ③ 裸 name 匹配不到（库里存的是 agent:adai）
        let bare = query_items(
            &db,
            &TodoQuery {
                created_by: Some("adai".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(bare.is_empty(), "裸 name 不该匹配到 agent:adai");
        let users = query_items(
            &db,
            &TodoQuery {
                created_by: Some("user".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].id, by_user.id);
    }

    /// ⭐ `stats()` —— `legion_todo_status` 的数据源。
    ///
    /// 钉三件事（都是"让 agent 看清全貌"的前提）：
    /// ① 四种状态**全部出现**（没有的给 0），调用方不用补
    /// ⭐⭐ `stats_for` 只数**那个归属者**名下的 —— 尤其是**孤儿条目**（`list_id IS NULL`）。
    ///
    /// ## 这条钉的是一个真实的算子优先级 bug（2026-12-03）
    ///
    /// 过滤条件原来是 `WHERE {VISIBLE}{scope}`，而 `VISIBLE` 本身是
    /// `A OR B` 的形状 ⇒ `AND assignee = ?` **只跟 B 结合**，`A`（孤儿条目）
    /// 那一支把归属过滤整个短路掉。当时测试量出「我名下 2 条」而实际只有 1 条。
    ///
    /// ⇒ 样本里**必须有孤儿条目**（`list_id: None`）：连着列表的那种条目
    /// 走的是 `B` 支，短路不了，测不出这个 bug。
    #[test]
    fn stats_for_filters_by_assignee_even_for_orphan_items() {
        let db = fresh();
        // 都是孤儿条目（不给 `list_id`）—— 这个形状才打得中那个短路
        let mk = |content: &str, assignee: Option<&str>| TodoItemInput {
            content: content.to_string(),
            assignee: assignee.map(str::to_string),
            ..Default::default()
        };
        let mine = create_item(&db, mk("我的", Some("agent:阿呆"))).unwrap();
        create_item(&db, mk("t1 的", Some("agent:t1"))).unwrap();
        create_item(&db, mk("没人领的", None)).unwrap();
        assert!(mine.list_id.is_none(), "样本必须是孤儿条目");

        let st = stats_for(&db, "agent:阿呆").unwrap();
        assert_eq!(st.total, 1, "只有 `mine` 一条是我名下的");
        assert_eq!(st.by_status["pending"], 1);
        assert_eq!(
            st.by_assignee.get("agent:阿呆").copied().unwrap_or(0),
            1,
            "按归属分组在过滤后也只剩我自己"
        );

        // 对照组：不过滤时三条都在（证明「少」不是数据没建进去）
        assert_eq!(stats(&db).unwrap().total, 3);
        // 而且那条孤儿确实存在（不是被可见性条件遮掉了）
        assert!(item(&db, &mine.id).unwrap().is_some());
    }

    /// ② 废纸篓里的**不计入** total（跟 `query_items` 一致，不能两套真相）
    /// ③ `trash` 单独报（"id 找不到可能被删了"的事实基础）
    #[test]
    fn stats_counts_by_status_and_assignee() {
        let db = fresh();
        let a = create_item(&db, input("待办甲", None)).unwrap();
        let b = create_item(&db, input("待办乙", None)).unwrap();
        let c = create_item(&db, input("待办丙", None)).unwrap();
        update_item(
            &db,
            &b.id,
            TodoItemPatch {
                status: Some(TodoStatus::Doing),
                assignee: Some("agent:阿呆".into()),
                ..Default::default()
            },
        )
        .unwrap();
        update_item(
            &db,
            &c.id,
            TodoItemPatch {
                status: Some(TodoStatus::Done),
                ..Default::default()
            },
        )
        .unwrap();

        let st = stats(&db).unwrap();
        assert_eq!(st.total, 3);
        // ① 四种全在
        for k in ["pending", "doing", "done", "cancelled"] {
            assert!(
                st.by_status.contains_key(k),
                "缺状态 {k} —— 调用方就得自己补 0"
            );
        }
        assert_eq!(st.by_status["pending"], 1);
        assert_eq!(st.by_status["doing"], 1);
        assert_eq!(st.by_status["done"], 1);
        assert_eq!(st.by_status["cancelled"], 0);
        // ② 未指派归到 ""
        assert_eq!(st.by_assignee[""], 2);
        assert_eq!(st.by_assignee["agent:阿呆"], 1);

        // ③ 扔进废纸篓的列表 ⇒ 它的条目不计入 total
        let l = create_list(&db, "要删的", None).unwrap();
        let in_trash = create_item(&db, input("跟着进去的", Some(&l.id))).unwrap();
        let before = stats(&db).unwrap().total;
        delete_list(&db, &l.id).unwrap();
        let after = stats(&db).unwrap();
        assert_eq!(
            after.total,
            before - 1,
            "废纸篓里的列表，其条目不该计入 total"
        );
        assert_eq!(after.trash, 1, "废纸篓里应该有 1 个列表");
        assert_eq!(after.lists, 0, "活着列表数不该包含废纸篓里的");
        assert!(
            item(&db, &in_trash.id).unwrap().is_some(),
            "软删除：条目数据还在"
        );
        let _ = a;
    }

    /// ⭐ `tree()` —— `legion_todo_groups` 的数据源。
    ///
    /// 钉四件事（前两条是**真会出事**的）：
    /// ① 未分组的列表**不能消失**（丢了 ⇒ agent 眼里那个列表不存在）
    /// ② 组被删了但列表还在 ⇒ 算未分组，**不能凭空消失**
    /// ③ 空组要出现（刚建的组下面还没有列表，但它是存在的）
    /// ④ openCount 只数没做完的（pending + doing），done/cancelled 不算
    #[test]
    fn tree_keeps_orphans_and_empty_groups() {
        let db = fresh();

        let g1 = create_group(&db, "工作").unwrap();
        let l_in = create_list(&db, "组里的", Some(&g1.id)).unwrap();
        let l_free = create_list(&db, "散装", None).unwrap();

        // ④ openCount：3 条里只有 2 条没做完
        let a = create_item(&db, input("甲", Some(&l_in.id))).unwrap();
        let b = create_item(&db, input("乙", Some(&l_in.id))).unwrap();
        let c = create_item(&db, input("丙", Some(&l_in.id))).unwrap();
        update_item(
            &db,
            &c.id,
            TodoItemPatch {
                status: Some(TodoStatus::Done),
                ..Default::default()
            },
        )
        .unwrap();

        let t = tree(&db).unwrap();

        // ① 未分组的在 ungrouped 里
        assert_eq!(t.ungrouped.len(), 1, "未分组的列表必须出现在 ungrouped");
        assert_eq!(t.ungrouped[0].name, "散装");

        // ③ 空组照样出现
        let g2 = create_group(&db, "空组").unwrap();
        let t2 = tree(&db).unwrap();
        let empty = t2
            .groups
            .iter()
            .find(|g| g.id == g2.id)
            .expect("空组必须出现");
        assert!(
            empty.lists.is_empty(),
            "空组的 lists 是空数组（正常值，不是没数据）"
        );

        // ④ openCount 只数未做完
        let g = t2.groups.iter().find(|g| g.id == g1.id).unwrap();
        assert_eq!(g.lists[0].open_count, 2, "3 条里 done 了 1 条 ⇒ open 是 2");

        // ② 组被删 ⇒ 它的列表掉进 ungrouped，不能消失
        delete_group(&db, &g1.id).unwrap();
        let t3 = tree(&db).unwrap();
        let names: Vec<&str> = t3.ungrouped.iter().map(|l| l.name.as_str()).collect();
        assert!(
            names.contains(&"组里的"),
            "组被删后，它的列表必须出现在 ungrouped：{names:?}"
        );
        assert_eq!(t3.ungrouped.len(), 2);

        let _ = (a, b, l_free);
    }

    #[test]
    fn migrate_is_idempotent() {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        migrate(&db).unwrap();
        assert_eq!(db.schema_version(MODULE).unwrap(), SCHEMA_VERSION);
    }

    /// ⭐ 开关默认开 —— 老库升级 / 迁移没跑到 v6 时，行为必须跟加功能前一模一样。
    #[test]
    fn notify_defaults_to_on() {
        let db = fresh();
        assert!(notify_enabled(&db), "空表 = 没关过 = 照常通知");
    }

    /// ⭐⭐ 关了就是关了，再开能恢复 —— 这一对是「开关接口」的全部语义。
    #[test]
    fn notify_can_be_turned_off_and_back_on() {
        let db = fresh();
        set_notify_enabled(&db, false).unwrap();
        assert!(!notify_enabled(&db), "关掉后必须读到关");
        // 幂等：再关一次不报错
        set_notify_enabled(&db, false).unwrap();
        assert!(!notify_enabled(&db));

        set_notify_enabled(&db, true).unwrap();
        assert!(notify_enabled(&db), "重开后必须读到开");
    }

    /// 手改脏值不该被当成关 —— 只有字面 `"0"` 才是关。
    #[test]
    fn only_literal_zero_means_off() {
        let db = fresh();
        db.with(|c| {
            c.execute(
                "INSERT INTO todo_setting(key, value) VALUES(?1, ?2)",
                params![KEY_NOTIFY_ENABLED, "false"],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(
            notify_enabled(&db),
            "\"false\" 不是 \"0\" ⇒ 仍视为开，不能静默关掉通知"
        );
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

    // ═══════════════ v3：notes / tags（独立表）═══════════════

    /// ⭐ **v2 的旧数据必须搬过来** —— 这是迁移里唯一会「碰到用户已有内容」的一步。
    ///
    /// 手法：只跑到 v2 ⇒ 插一条带 `note` 的旧数据 ⇒ 再跑 v3。
    /// （直接 `migrate()` 会一口气跑到 v3，测不到中间态。）
    #[test]
    fn v3_moves_legacy_note_column_into_todo_note() {
        let db = Db::open_in_memory().unwrap();
        db.migrate(MODULE, 1, V1).unwrap();
        db.migrate(MODULE, 2, V2).unwrap();

        db.with(|c| {
            c.execute(
                "INSERT INTO todo_item (id, content, note, created_at, updated_at)
                 VALUES ('i1', '旧待办', '这是旧的正文', '2026-10-01T00:00:00Z', '2026-10-02T00:00:00Z')",
                [],
            )?;
            // 空正文那条：不该搬（空串没有意义）
            c.execute(
                "INSERT INTO todo_item (id, content, note, created_at, updated_at)
                 VALUES ('i2', '只有空白', '   ', '2026-10-01T00:00:00Z', '2026-10-02T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        db.migrate(MODULE, 3, V3).unwrap();
        // ⚠️ 读路径要读 `author`（v4）和 `approved_at`（v5）列 ——
        //    所以还得把 v4/v5 跑完才能调 item()。
        //    **搬值本身是 v3 干的**，这里只是把 schema 补齐好读出来。
        db.migrate(MODULE, 4, V4).unwrap();
        db.migrate(MODULE, 5, V5).unwrap();

        let got = item(&db, "i1").unwrap().unwrap();
        assert_eq!(got.notes.len(), 1, "旧 note 列没搬进 todo_note");
        assert_eq!(got.notes[0].body, "这是旧的正文");
        assert_eq!(got.notes[0].sort_order, 0);
        // v4 的 DEFAULT 给旧笔记补了 "user"（v3 之前只有人类会写 note）
        assert_eq!(got.notes[0].author, "user");

        let blank = item(&db, "i2").unwrap().unwrap();
        assert!(blank.notes.is_empty(), "空白正文不该变成一条笔记");
    }

    #[test]
    fn initial_note_becomes_first_todo_note() {
        let db = fresh();
        let it = create_item(
            &db,
            TodoItemInput {
                content: "写稿".into(),
                note: Some("正文".into()),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(it.notes.len(), 1);
        assert_eq!(it.notes[0].body, "正文");

        // 从库里重读也对（不是内存里编出来的）
        let got = item(&db, &it.id).unwrap().unwrap();
        assert_eq!(got.notes.len(), 1);
    }

    /// ⭐ v4：笔记要知道「谁写的」—— 否则详情抽屉里显示不出「agent 说了什么」。
    #[test]
    fn note_remembers_who_wrote_it() {
        let db = fresh();
        let it = create_item(&db, input("x", None)).unwrap();

        // 人类写一条
        let a = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                add_note: Some(TodoNoteInput {
                    body: "我写的".into(),
                    author: "user".into(),
                }),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(a.notes[0].author, "user");

        // agent 写一条
        let b = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                add_note: Some(TodoNoteInput {
                    body: "阿呆写的".into(),
                    author: "agent:阿呆".into(),
                }),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(b.notes.len(), 2);
        assert_eq!(b.notes[1].author, "agent:阿呆");

        // 重读一遍（不是内存里编的）
        let got = item(&db, &it.id).unwrap().unwrap();
        assert_eq!(got.notes[0].author, "user");
        assert_eq!(got.notes[1].author, "agent:阿呆");
    }

    /// ⭐ 新建时顺手写的第一段正文，作者**必然是创建者**（不另开参数）。
    #[test]
    fn initial_note_author_follows_created_by() {
        let db = fresh();

        let by_me = create_item(
            &db,
            TodoItemInput {
                content: "我建的".into(),
                note: Some("正文".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(by_me.notes[0].author, "user", "不填 created_by 默认是 user");

        let by_agent = create_item(
            &db,
            TodoItemInput {
                content: "agent 建的".into(),
                note: Some("正文".into()),
                created_by: Some("agent:阿呆".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(by_agent.notes[0].author, "agent:阿呆");
    }

    #[test]
    fn notes_add_then_update_then_delete() {
        let db = fresh();
        let it = create_item(&db, input("x", None)).unwrap();
        assert!(it.notes.is_empty());

        let a = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                add_note: Some(note("第一条")),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(a.notes.len(), 1);

        let b = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                add_note: Some(note("第二条")),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(b.notes.len(), 2);
        assert_eq!(b.notes[1].body, "第二条");
        assert!(
            b.notes[1].sort_order > b.notes[0].sort_order,
            "追加的笔记要排后面（sort_order 取 max+1）"
        );

        // 改第一条
        let nid = b.notes[0].id.clone();
        let c = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                update_note: Some(TodoNoteUpdate {
                    id: nid.clone(),
                    body: "改过了".into(),
                }),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(c.notes.len(), 2, "改不该改变条数");
        assert_eq!(c.notes[0].body, "改过了");

        // 删第一条
        let d = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                delete_note: Some(nid),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(d.notes.len(), 1);
        assert_eq!(d.notes[0].body, "第二条");
    }

    /// ⚠️ 附录里那条纪律：**输入检查不该靠 id 猜不到**。
    #[test]
    fn cannot_touch_note_belonging_to_another_item() {
        let db = fresh();
        let a = create_item(
            &db,
            TodoItemInput {
                content: "A".into(),
                note: Some("A 的正文".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let b = create_item(&db, input("B", None)).unwrap();
        let a_note_id = a.notes[0].id.clone();

        // 拿 A 的 note id 去改 / 删 B
        let after_update = update_item(
            &db,
            &b.id,
            TodoItemPatch {
                update_note: Some(TodoNoteUpdate {
                    id: a_note_id.clone(),
                    body: "被篡改".into(),
                }),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert!(after_update.notes.is_empty());

        update_item(
            &db,
            &b.id,
            TodoItemPatch {
                delete_note: Some(a_note_id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let a_again = item(&db, &a.id).unwrap().unwrap();
        assert_eq!(a_again.notes.len(), 1, "A 的笔记被别人删掉了");
        assert_eq!(a_again.notes[0].body, "A 的正文");
    }

    #[test]
    fn tags_are_replaced_wholesale_and_normalized() {
        let db = fresh();
        let it = create_item(
            &db,
            TodoItemInput {
                content: "x".into(),
                tags: Some(vec![
                    "  rust ".into(),
                    "".into(),
                    "rust".into(),
                    "待办".into(),
                ]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(it.tags, vec!["rust".to_string(), "待办".to_string()]);

        // 全量替换
        let a = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                tags: Some(vec!["只留这个".into()]),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(a.tags, vec!["只留这个".to_string()]);

        // 空数组 = 清空
        let b = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                tags: Some(vec![]),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert!(b.tags.is_empty(), "空数组该清空标签");

        // None = 不动
        let c = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                content: Some("改名".into()),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert!(c.tags.is_empty());
    }

    /// ⚠️ 查询层和单条读必须给**同一份** notes / tags。
    /// 不然会出现「列表里看得到笔记，点开详情没了」。
    #[test]
    fn query_and_item_agree_on_children() {
        let db = fresh();
        let l = create_list(&db, "L", None).unwrap();
        let it = create_item(
            &db,
            TodoItemInput {
                content: "x".into(),
                list_id: Some(l.id.clone()),
                note: Some("正文".into()),
                tags: Some(vec!["t".into()]),
                ..Default::default()
            },
        )
        .unwrap();

        let from_query = query_items(
            &db,
            &TodoQuery {
                list_id: Some(l.id),
                ..Default::default()
            },
        )
        .unwrap();
        let q = from_query.iter().find(|x| x.id == it.id).unwrap();
        let single = item(&db, &it.id).unwrap().unwrap();

        assert_eq!(q.notes.len(), single.notes.len());
        assert_eq!(q.tags, single.tags);
    }

    #[test]
    fn approval_sets_approved_at_and_leaving_done_clears_it() {
        let db = fresh();
        let it = create_item(&db, input("x", None)).unwrap();
        assert!(it.approved_at.is_none(), "新建 = 待审批");

        // 做完（done）但还没审 —— approved_at 仍是 None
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
        assert_eq!(done.status, TodoStatus::Done);
        assert!(done.approved_at.is_none(), "刚做完 = 待审批，不是已通过");

        // 通过：只带 approved:true，status 不动
        let approved = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                add_note: Some(note("通过")),
                approved: Some(true),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(approved.status, TodoStatus::Done, "通过不改状态");
        assert!(approved.approved_at.is_some(), "通过必须打时间戳");
        assert_eq!(approved.notes.len(), 1, "通过也落一条 note");

        // 打回：status→doing，approved_at 自动清（一次 patch，不用第二次调用）
        let rejected = update_item(
            &db,
            &it.id,
            TodoItemPatch {
                status: Some(TodoStatus::Doing),
                add_note: Some(note("打回")),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(rejected.status, TodoStatus::Doing);
        assert!(rejected.approved_at.is_none(), "打回必须清掉通过标记");
        assert_eq!(rejected.notes.len(), 2, "打回也落一条 note");
    }

    #[test]
    fn approve_again_is_idempotent_on_timestamp() {
        let db = fresh();
        let it = create_item(&db, input("x", None)).unwrap();
        update_item(
            &db,
            &it.id,
            TodoItemPatch {
                status: Some(TodoStatus::Done),
                approved: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        let first = item(&db, &it.id).unwrap().unwrap().approved_at;
        // 再点一次通过 —— 不覆盖已有时间戳（幂等，不制造假时间）
        update_item(
            &db,
            &it.id,
            TodoItemPatch {
                approved: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        let second = item(&db, &it.id).unwrap().unwrap().approved_at;
        assert_eq!(first, second, "重复通过不该改时间戳");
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
        assert!(
            back.completed_at.is_none(),
            "改回 pending 必须清掉 completed_at"
        );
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
            .with(|c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM todo_list WHERE id = ?1",
                    [&l.id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        let raw_item: i64 = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM todo_item WHERE id = ?1",
                    [&it.id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(raw_list, 1, "列表数据必须还在（软删除）");
        assert_eq!(raw_item, 1, "条目数据必须还在（软删除）");
    }

    /// ⭐ v7：条目**单独**进废纸篓 —— 不动 status，只是从正常视图里消失。
    #[test]
    fn trashing_a_done_orphan_item_moves_it_to_an_uncategorized_bucket() {
        let db = fresh();
        let it = create_item(
            &db,
            TodoItemInput {
                status: Some(TodoStatus::Done),
                ..input("做完了的孤儿", None)
            },
        )
        .unwrap();

        assert!(trash_item(&db, &it.id).unwrap());
        assert!(
            !trash_item(&db, &it.id).unwrap(),
            "已经扔过的再扔一次 ⇒ false"
        );

        // ① 正常视图查不到（include_done 打开也查不到）
        assert!(!query_items(
            &db,
            &TodoQuery {
                include_done: true,
                ..Default::default()
            }
        )
        .unwrap()
        .iter()
        .any(|x| x.id == it.id));

        // ② status 没被改 —— 扔进废纸篓不是「取消」
        assert_eq!(item(&db, &it.id).unwrap().unwrap().status, TodoStatus::Done);

        // ③ 废纸篓里有一个「未归类」桶（list_id = None, name = None）
        let bs = trash_buckets(&db).unwrap();
        assert_eq!(bs.len(), 1);
        assert_eq!(bs[0].list_id, None);
        assert_eq!(bs[0].name, None);
        assert!(!bs[0].list_in_trash);
        assert_eq!(bs[0].items.len(), 1);
        assert_eq!(bs[0].items[0].id, it.id);

        // ④ item_in_trash 两种通道都认
        assert!(item_in_trash(&db, &it.id).unwrap());
    }

    /// ⭐ v7：恢复「未归类」桶 ⇒ 条目回到正常视图。
    #[test]
    fn restoring_an_uncategorized_bucket_brings_items_back() {
        let db = fresh();
        let a = create_item(&db, input("一", None)).unwrap();
        let b = create_item(&db, input("二", None)).unwrap();
        trash_item(&db, &a.id).unwrap();
        trash_item(&db, &b.id).unwrap();

        assert_eq!(restore_trashed_items(&db, None).unwrap(), 2);
        let ids: Vec<String> = query_items(&db, &TodoQuery::default())
            .unwrap()
            .into_iter()
            .map(|x| x.id)
            .collect();
        assert!(ids.contains(&a.id) && ids.contains(&b.id));
        assert!(trash_buckets(&db).unwrap().is_empty());
        assert!(!item_in_trash(&db, &a.id).unwrap());
    }

    /// ⭐ v7：废纸篓两种桶并存 —— 列表桶（整列表被扔）+ 条目桶（活列表里的几条）。
    #[test]
    fn trash_buckets_mix_list_buckets_and_item_buckets() {
        let db = fresh();
        let dead = create_list(&db, "被扔掉的列表", None).unwrap();
        let live = create_list(&db, "还活着的列表", None).unwrap();
        let dead_it = create_item(&db, input("跟着列表走的", Some(&dead.id))).unwrap();
        let live_it = create_item(&db, input("被单独扔掉的", Some(&live.id))).unwrap();
        let live_keep = create_item(&db, input("没被扔的", Some(&live.id))).unwrap();

        delete_list(&db, &dead.id).unwrap();
        trash_item(&db, &live_it.id).unwrap();

        let bs = trash_buckets(&db).unwrap();
        assert_eq!(bs.len(), 2);

        // 列表桶在前
        assert!(bs[0].list_in_trash);
        assert_eq!(bs[0].list_id.as_deref(), Some(dead.id.as_str()));
        assert_eq!(bs[0].name.as_deref(), Some("被扔掉的列表"));
        assert!(bs[0].items.iter().any(|x| x.id == dead_it.id));

        // 条目桶在后：活列表的名字 + 只有被扔掉的那条
        assert!(!bs[1].list_in_trash);
        assert_eq!(bs[1].list_id.as_deref(), Some(live.id.as_str()));
        assert_eq!(bs[1].name.as_deref(), Some("还活着的列表"));
        assert_eq!(bs[1].items.len(), 1);
        assert_eq!(bs[1].items[0].id, live_it.id);
        assert!(!bs[1].items.iter().any(|x| x.id == live_keep.id));

        // 活列表的未完成计数不把被扔掉的算进去
        let got = lists(&db)
            .unwrap()
            .into_iter()
            .find(|l| l.id == live.id)
            .unwrap();
        assert_eq!(got.open_count, 1, "被扔掉的那条不该还占着 open_count");

        // stats.trash 跟界面同口径：桶数
        assert_eq!(stats(&db).unwrap().trash, 2);
    }

    /// ⭐ v7：清空废纸篓 ⇒ 条目也被打上 deleted_at（软删除，行还在）。
    #[test]
    fn emptying_trash_marks_individually_trashed_items_too() {
        let db = fresh();
        let it = create_item(&db, input("要被清空的条目", None)).unwrap();
        trash_item(&db, &it.id).unwrap();

        assert_eq!(empty_trash(&db).unwrap(), 1, "应该标记了 1 条条目");
        assert!(trash_buckets(&db).unwrap().is_empty());
        assert!(!query_items(
            &db,
            &TodoQuery {
                include_done: true,
                ..Default::default()
            }
        )
        .unwrap()
        .iter()
        .any(|x| x.id == it.id));

        // 行还在（直接查库，绕过业务过滤）
        let raw: i64 = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM todo_item WHERE id = ?1",
                    [&it.id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(raw, 1, "条目数据必须还在（软删除）");
    }

    /// ⭐ v7：恢复列表桶时，名下被单独扔掉过的条目也一起回来。
    #[test]
    fn restoring_a_list_releases_its_trashed_items() {
        let db = fresh();
        let l = create_list(&db, "列表", None).unwrap();
        let it = create_item(&db, input("列表里的", Some(&l.id))).unwrap();
        trash_item(&db, &it.id).unwrap();
        delete_list(&db, &l.id).unwrap();

        assert!(restore_list(&db, &l.id).unwrap());
        assert!(query_items(&db, &TodoQuery::default())
            .unwrap()
            .iter()
            .any(|x| x.id == it.id));
        assert!(trash_buckets(&db).unwrap().is_empty());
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
        assert_eq!(query_items(&db, &TodoQuery::default()).unwrap().len(), 0);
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
        assert_eq!(
            ids,
            vec![second.id.as_str(), first.id.as_str()],
            "新建的排前面"
        );
    }

    #[test]
    fn unknown_status_in_db_falls_back_to_pending() {
        // 未来版本可能写了别的状态值 —— 不能让整个列表打不开
        let db = fresh();
        let it = create_item(&db, input("x", None)).unwrap();
        db.with(|c| {
            c.execute(
                "UPDATE todo_item SET status='archived' WHERE id=?1",
                [&it.id],
            )?;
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
            groups(&db)
                .unwrap()
                .iter()
                .find(|x| x.id == g.id)
                .unwrap()
                .name,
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
            groups(&db)
                .unwrap()
                .iter()
                .find(|x| x.id == g.id)
                .unwrap()
                .name,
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

    // ───────────── 删条目 = 软删 + 软闸（2026-12-03）─────────────

    /// ⭐⭐ 软删：数据**一行不丢**，只把状态置 `cancelled`。
    ///
    /// ## 这条为何必须盯得这么死
    ///
    /// 改之前这里是一句 `DELETE FROM todo_item`。两种实现都能让
    /// `delete_item` 返回 `Deleted` —— 只打断结果的话，**回退成物理删除
    /// 也能过**。必须断到「库里那条还在」这个层面。
    #[test]
    fn deleting_an_item_cancels_it_instead_of_purging() {
        let db = fresh();
        let it = create_item(
            &db,
            TodoItemInput {
                content: "写一篇文章".into(),
                created_by: Some("agent:adai".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let out = delete_item(&db, &it.id, "agent:adai").unwrap();
        assert_eq!(out, DeleteOutcome::Deleted);

        let still = item(&db, &it.id).unwrap().expect("软删后条目必须还在表里");
        assert_eq!(still.status, TodoStatus::Cancelled);
        assert_eq!(still.content, "写一篇文章", "正文不该被抹掉");
        assert!(still.completed_at.is_none(), "cancelled 不该带完成时间");

        // ⭐ 还能“救回来”：改回 pending 就是一条活条目了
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
        assert_eq!(back.status, TodoStatus::Pending);
    }

    /// ⭐⭐ 别人建的那一条删不掉，而且状态**一个字都没被动**。
    #[test]
    fn an_agent_cannot_delete_someone_elses_item() {
        let db = fresh();
        let theirs = create_item(
            &db,
            TodoItemInput {
                content: "t1 的活".into(),
                created_by: Some("agent:t1".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let out = delete_item(&db, &theirs.id, "agent:adai").unwrap();
        assert_eq!(
            out,
            DeleteOutcome::NotOwner {
                created_by: "agent:t1".into()
            }
        );

        // ⚠️ 「被拒」必须是**什么都没发生**，而不只是返回值对
        let untouched = item(&db, &theirs.id).unwrap().unwrap();
        assert_eq!(untouched.status, TodoStatus::Pending, "被拒不能顺手软删");
    }

    /// 用户是全权的 —— 包括删 agent 建的东西。
    #[test]
    fn the_user_can_delete_anything() {
        let db = fresh();
        let agents = create_item(
            &db,
            TodoItemInput {
                content: "阿呆记的".into(),
                created_by: Some("agent:adai".into()),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(
            delete_item(&db, &agents.id, ASSIGNEE_USER).unwrap(),
            DeleteOutcome::Deleted
        );
    }

    /// 「不存在」和「不是你的」是两个不同的读数。
    #[test]
    fn missing_item_reports_not_found_not_refusal() {
        let db = fresh();
        assert_eq!(
            delete_item(&db, "i_nope", "agent:adai").unwrap(),
            DeleteOutcome::NotFound
        );
        // 用户删一个不存在的 —— 一样是 NotFound，不是“被拒”
        assert_eq!(
            delete_item(&db, "i_nope", ASSIGNEE_USER).unwrap(),
            DeleteOutcome::NotFound
        );
    }

    // ───────────── 两条旁路（2026-12-03 阶段二）─────────────

    /// ⭐⭐ 判据的**全表** —— 纯函数，每种组合直接断。
    ///
    /// 仓储层那几条测的是「真去库里看一眼」；这条测的是【判据本身】。
    /// 两个都要，少一个都不算钉住。
    #[test]
    fn may_update_as_covers_the_two_doors() {
        let cancel = TodoItemPatch {
            status: Some(TodoStatus::Cancelled),
            ..Default::default()
        };
        let self_assign = TodoItemPatch {
            assignee: Some("agent:adai".into()),
            ..Default::default()
        };
        let other_assign = TodoItemPatch {
            assignee: Some("agent:t1".into()),
            ..Default::default()
        };
        let plain = TodoItemPatch {
            content: Some("改个标题".into()),
            ..Default::default()
        };
        let approve = TodoItemPatch {
            approved: Some(true),
            ..Default::default()
        };

        // ① agent 不许从 update 「收起」
        assert_eq!(
            may_update_as("agent:adai", &cancel),
            Some(UpdateRefusal::UseDelete)
        );
        // ② agent 不许从 update 「认领」
        assert_eq!(
            may_update_as("agent:adai", &self_assign),
            Some(UpdateRefusal::UseClaim)
        );
        // ③ 派给别人是正常派活 —— 放行
        assert_eq!(may_update_as("agent:adai", &other_assign), None);
        // ④ 普通改动放行
        assert_eq!(may_update_as("agent:adai", &plain), None);
        // ⑤ agent 不许审批（审批是人的动作）
        assert_eq!(
            may_update_as("agent:adai", &approve),
            Some(UpdateRefusal::UseReview)
        );
        // ⑥ 人是全权的：审批放行
        assert_eq!(may_update_as(ASSIGNEE_USER, &approve), None);
        // ⑦ 人是全权的：收起/认领也不挡
        assert_eq!(may_update_as(ASSIGNEE_USER, &cancel), None);
        assert_eq!(may_update_as(ASSIGNEE_USER, &self_assign), None);
    }

    /// ⭐⭐ 旁路一：agent 不能再从 `update` 把别人的条目「收起」。
    ///
    /// 钉的是**行为**不是返回值 —— 被拒之后库里那条必须一字未动。
    /// （返回 `Refused` 但库里的状态真变了，是最难查的那种假通过。）
    #[test]
    fn an_agent_cannot_cancel_through_update() {
        let db = fresh();
        let theirs = create_item(
            &db,
            TodoItemInput {
                content: "t1 的活".into(),
                created_by: Some("agent:t1".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let out = update_item_as(
            &db,
            &theirs.id,
            TodoItemPatch {
                status: Some(TodoStatus::Cancelled),
                ..Default::default()
            },
            "agent:adai",
        )
        .unwrap();

        assert!(
            matches!(
                out,
                UpdateOutcome::Refused {
                    reason: UpdateRefusal::UseDelete
                }
            ),
            "实际：{out:?}"
        );
        let still = item(&db, &theirs.id).unwrap().unwrap();
        assert_eq!(still.status, TodoStatus::Pending, "被拒 ≠ 改成了");
    }

    /// ⭐ 旁路一的另一半：**自己建的也走 `update` 收不起来**。
    ///
    /// 判据是「这个动作不该从这条路进来」，不是「谁建的」——
    /// 两个人两个入口，不是两个标准。
    #[test]
    fn an_agent_cannot_cancel_its_own_through_update_either() {
        let db = fresh();
        let mine = create_item(
            &db,
            TodoItemInput {
                content: "我的活".into(),
                created_by: Some("agent:adai".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let out = update_item_as(
            &db,
            &mine.id,
            TodoItemPatch {
                status: Some(TodoStatus::Cancelled),
                ..Default::default()
            },
            "agent:adai",
        )
        .unwrap();

        assert!(
            matches!(out, UpdateOutcome::Refused { .. }),
            "实际：{out:?}"
        );
        assert_eq!(
            item(&db, &mine.id).unwrap().unwrap().status,
            TodoStatus::Pending
        );
    }

    /// ⭐⭐ 旁路二：agent 不能借 `update` 把别人的活接管到自己名下。
    #[test]
    fn an_agent_cannot_self_assign_through_update() {
        let db = fresh();
        let theirs = create_item(
            &db,
            TodoItemInput {
                content: "t1 的活".into(),
                created_by: Some("agent:t1".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let out = update_item_as(
            &db,
            &theirs.id,
            TodoItemPatch {
                assignee: Some("agent:adai".into()),
                ..Default::default()
            },
            "agent:adai",
        )
        .unwrap();

        assert!(
            matches!(
                out,
                UpdateOutcome::Refused {
                    reason: UpdateRefusal::UseClaim
                }
            ),
            "实际：{out:?}"
        );
        let still = item(&db, &theirs.id).unwrap().unwrap();
        assert_eq!(still.assignee, None, "被拒之后归属不该变");
    }

    /// ⚠️ 但**派活是开放的** —— 派给别人 / 退回给 user 都放行。
    ///
    /// 这条钉的是「闸的边界没画歪」：闸得太宽（连派活也挡）
    /// 会让 agent 根本没法把活交出去。
    #[test]
    fn an_agent_can_still_dispatch_to_someone_else() {
        let db = fresh();
        let mine = create_item(
            &db,
            TodoItemInput {
                content: "要派出去的活".into(),
                created_by: Some("agent:adai".into()),
                ..Default::default()
            },
        )
        .unwrap();

        for target in ["agent:t1", ASSIGNEE_USER] {
            let out = update_item_as(
                &db,
                &mine.id,
                TodoItemPatch {
                    assignee: Some(target.into()),
                    ..Default::default()
                },
                "agent:adai",
            )
            .unwrap();
            match out {
                UpdateOutcome::Updated(it) => {
                    assert_eq!(
                        it.assignee.as_deref(),
                        Some(target),
                        "派给 {target} 应该生效"
                    )
                }
                other => panic!("派给 {target} 被挡了：{other:?}"),
            }
        }
    }

    /// 人不受这两道闸约束 —— 界面就是他的入口。
    #[test]
    fn the_user_can_still_cancel_through_update() {
        let db = fresh();
        let it = create_item(
            &db,
            TodoItemInput {
                content: "用户的事".into(),
                created_by: Some(ASSIGNEE_USER.into()),
                ..Default::default()
            },
        )
        .unwrap();

        let out = update_item_as(
            &db,
            &it.id,
            TodoItemPatch {
                status: Some(TodoStatus::Cancelled),
                ..Default::default()
            },
            ASSIGNEE_USER,
        )
        .unwrap();

        match out {
            UpdateOutcome::Updated(it) => assert_eq!(it.status, TodoStatus::Cancelled),
            other => panic!("人收起自己的东西不该被挡：{other:?}"),
        }
    }

    /// 「不存在」优先于「这个动作走错门」。
    ///
    /// 反过来的话，id 写错的时候会告诉 agent「这个动作请走 delete」——
    /// 而那条 id 根本不存在，它照着去调只会再撞一次。
    #[test]
    fn not_found_beats_refusal() {
        let db = fresh();
        let out = update_item_as(
            &db,
            "i_nope",
            TodoItemPatch {
                status: Some(TodoStatus::Cancelled),
                ..Default::default()
            },
            "agent:adai",
        )
        .unwrap();
        assert!(matches!(out, UpdateOutcome::NotFound), "实际：{out:?}");
    }

    /// `UpdateOutcome` / `UpdateRefusal` 过 IPC 后的形状 —— 前端靠 discriminant 分支。
    ///
    /// ⚠️ 这条打的就是 2026-12-03 踩过的坑：**枚举上的 `rename_all` 只改
    /// 变体名，不改变体里的字段名**。`reason` 是单词看不出区别，
    /// 但 `Refused { reason }` 的**变体名**必须真的是 `refused`、
    /// 里面那个枚举的值必须真的是 `useDelete` —— 前端 TS 写的就是这两串。
    #[test]
    fn update_outcome_serializes_with_kind_tag() {
        let v = serde_json::to_value(UpdateOutcome::NotFound).unwrap();
        assert_eq!(v["kind"], "notFound");

        let v = serde_json::to_value(UpdateOutcome::Refused {
            reason: UpdateRefusal::UseDelete,
        })
        .unwrap();
        assert_eq!(v["kind"], "refused");
        assert_eq!(v["reason"], "useDelete");

        let v = serde_json::to_value(UpdateOutcome::Refused {
            reason: UpdateRefusal::UseClaim,
        })
        .unwrap();
        assert_eq!(v["reason"], "useClaim");

        // ⭐ `Updated` 变体是 internally-tagged 的 newtype —— serde 会把
        //   `TodoItem` 的字段**铺平**到同一层，跟 `kind` 并列。
        //   这不是“想当然不会有错”的地方：模板一变它就是运行时错。
        let db = fresh();
        let it = create_item(
            &db,
            TodoItemInput {
                content: "随便一条".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let v = serde_json::to_value(UpdateOutcome::Updated(Box::new(it.clone()))).unwrap();
        assert_eq!(v["kind"], "updated");
        assert_eq!(v["id"], it.id, "字段该铺平在同一层");
        assert_eq!(v["content"], "随便一条");
    }

    // ───── 伙伴自带的 todo 列表（ensure_agent_todo_list）─────

    #[test]
    fn agent_todo_list_name_带上昵称_去掉首尾空白() {
        assert_eq!(agent_todo_list_name("小拓"), "小拓的todo");
        assert_eq!(agent_todo_list_name("  小拓 "), "小拓的todo");
    }

    /// 有叫 `Agents` 的组 ⇒ 新列表就归在它下面（按名字找，不认死 id）。
    #[test]
    fn ensure_agent_todo_list_归到_agents_组() {
        let db = fresh();
        let g = create_group(&db, AGENT_TODO_GROUP_NAME).unwrap();
        let l = ensure_agent_todo_list(&db, "小拓")
            .unwrap()
            .expect("该建一张");
        assert_eq!(l.name, "小拓的todo");
        assert_eq!(l.group_id.as_deref(), Some(g.id.as_str()));
        let all = lists(&db).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].name, "小拓的todo");
    }

    /// 没有 `Agents` 组 ⇒ 未分组（**不**自动造组，组是用户的界面）。
    #[test]
    fn ensure_agent_todo_list_没有_agents_组就未分组() {
        let db = fresh();
        let l = ensure_agent_todo_list(&db, "小拓")
            .unwrap()
            .expect("该建一张");
        assert_eq!(l.name, "小拓的todo");
        assert!(l.group_id.is_none(), "不该顺手造组：{:?}", l.group_id);
        assert!(groups(&db).unwrap().is_empty());
    }

    /// 已有同名（活着）的列表 ⇒ 不重复建，返回 `None`。
    #[test]
    fn ensure_agent_todo_list_同名只建一张() {
        let db = fresh();
        let first = ensure_agent_todo_list(&db, "小拓").unwrap().unwrap();
        assert!(ensure_agent_todo_list(&db, "小拓").unwrap().is_none());
        let all = lists(&db).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, first.id);
    }

    /// 废纸篓里的那张不算「已有」—— 再建一张新的（旧的不动）。
    #[test]
    fn ensure_agent_todo_list_废纸篓里的不算已有() {
        let db = fresh();
        let old = ensure_agent_todo_list(&db, "小拓").unwrap().unwrap();
        delete_list(&db, &old.id).unwrap();
        let fresh_one = ensure_agent_todo_list(&db, "小拓")
            .unwrap()
            .expect("该再建一张");
        assert_ne!(fresh_one.id, old.id);
        assert_eq!(lists(&db).unwrap().len(), 1, "左树只看见新那张");
        assert_eq!(trash_lists(&db).unwrap().len(), 1, "旧的在废纸篓里");
    }

    // ─────────── dueAt 的写入口径（#1767） ───────────

    /// 裸日期 `2026-12-25` ⇒ 落库是**当天本地 00:00** 的 UTC 毫秒串
    /// （跟前端日期选择器 `dateInputToIso()` 写出来的同形）。
    #[test]
    fn create_item_normalizes_bare_due_date_to_local_midnight() {
        let db = fresh();
        let it = create_item(
            &db,
            TodoItemInput {
                due_at: Some("2026-12-25".into()),
                ..input("有截止", None)
            },
        )
        .unwrap();
        let expect = crate::domain::todo::normalize_due_at("2026-12-25")
            .unwrap()
            .unwrap();
        assert_eq!(it.due_at.as_deref(), Some(expect.as_str()));
        assert!(expect.ends_with('Z'), "落库形态是 UTC `…Z`：{expect}");
        // 读回来的库里值也是归一后的（不是只在返回值上好看）
        let back = item(&db, &it.id).unwrap().unwrap();
        assert_eq!(back.due_at, it.due_at);
    }

    /// 认不出来的 `dueAt` ⇒ **拒**（不原样落库）。
    #[test]
    fn create_item_rejects_unrecognized_due_at() {
        let db = fresh();
        let err = create_item(
            &db,
            TodoItemInput {
                due_at: Some("2026-12-25T00:00:00".into()), // 没偏移 —— 正是「差一天」的来源
                ..input("坏截止", None)
            },
        )
        .unwrap_err();
        assert!(
            matches!(err, DbError::InvalidInput(_)),
            "应该是 InvalidInput，得到 {err}"
        );
        assert!(
            query_items(&db, &TodoQuery::default()).unwrap().is_empty(),
            "被拒的创建不该留下半截条目"
        );
    }

    /// `update_item` 走同一个口径：裸日期归一；空串清空；坏值 ⇒ 拒且库里的值不动。
    #[test]
    fn update_item_normalizes_and_rejects_due_at() {
        let db = fresh();
        let it = create_item(&db, input("改截止", None)).unwrap();

        let patch = |v: &str| TodoItemPatch {
            due_at: Some(v.to_string()),
            ..Default::default()
        };

        let up = update_item(&db, &it.id, patch("2026-12-25"))
            .unwrap()
            .unwrap();
        let expect = crate::domain::todo::normalize_due_at("2026-12-25")
            .unwrap()
            .unwrap();
        assert_eq!(up.due_at.as_deref(), Some(expect.as_str()));

        // 坏值 ⇒ 拒，库里还是刚才那个值
        let err = update_item(&db, &it.id, patch("明天")).unwrap_err();
        assert!(matches!(err, DbError::InvalidInput(_)), "得到 {err}");
        assert_eq!(
            item(&db, &it.id).unwrap().unwrap().due_at.as_deref(),
            Some(expect.as_str()),
            "被拒的更新不能动库里存的值"
        );

        // 空串 ⇒ 清空
        let cleared = update_item(&db, &it.id, patch("")).unwrap().unwrap();
        assert_eq!(cleared.due_at, None);
    }
}
