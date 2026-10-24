//! 手验：todo 的 schema 迁移（在**指定的库文件**上真跑一遍）。
//!
//! ```bash
//! # 先拿副本试（安全）
//! cargo run -q -p legion-core --example todo_migrate_probe -- /tmp/legion-copy.db
//!
//! # 确认没问题再对真库跑
//! cargo run -q -p legion-core --example todo_migrate_probe -- ~/.legion/legion.db
//! ```
//!
//! ⚠️ 这个 example **不建库**（文件不存在就报错）—— 它只用来验证"已有的库能不能迁上去"，
//! 而不是造一个新库。造新库是 app 首次启动做的事。

use legion_core::domain::todo::TodoQuery;
use legion_core::{todo, Db};
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path: PathBuf = std::env::args()
        .nth(1)
        .ok_or("用法：todo_migrate_probe <db 路径>")?
        .into();
    if !path.exists() {
        return Err(format!("库不存在：{}", path.display()).into());
    }

    println!("═══ todo 迁移手验 ═══");
    println!("库：{}", path.display());
    println!();

    let db = Db::open(&path)?;
    let before = db.schema_version(todo::MODULE)?;
    println!("① 迁移前版本：v{before}（目标 v{}）", todo::SCHEMA_VERSION);

    // 迁移前先看一眼老数据（如果 v2 的话）
    if before < 3 {
        let count: i64 = db.with(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM todo_item WHERE note IS NOT NULL AND trim(note) <> ''",
                [],
                |r| r.get(0),
            )?)
        })?;
        println!("   带旧 note 正文的条目：{count} 条");
    }

    todo::migrate(&db)?;
    let after = db.schema_version(todo::MODULE)?;
    println!("② 迁移后版本：v{after}");
    if after != todo::SCHEMA_VERSION {
        return Err("版本没跟上 —— 迁移没跑完".into());
    }

    // ③ 结构确认
    let tables: Vec<String> = db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT name FROM sqlite_master WHERE type='table' AND name LIKE 'todo_%' ORDER BY name",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })?;
    println!("③ 表：{}", tables.join(", "));

    for t in ["todo_note", "todo_tag"] {
        if !tables.iter().any(|x| x == t) {
            return Err(format!("缺表 {t}").into());
        }
    }

    // ④ 数据确认：每个条目都读一遍，统计 notes / tags
    let items = todo::query_items(
        &db,
        &TodoQuery {
            include_done: true,
            ..Default::default()
        },
    )?;
    let notes: usize = items.iter().map(|i| i.notes.len()).sum();
    let tags: usize = items.iter().map(|i| i.tags.len()).sum();
    println!(
        "④ 条目 {} 条 · 笔记 {} 条 · 标签 {} 个",
        items.len(),
        notes,
        tags
    );

    for it in &items {
        let n = it.notes.len();
        let t = if it.tags.is_empty() {
            String::new()
        } else {
            format!("  [{}]", it.tags.join(", "))
        };
        println!(
            "   · {} … {}{}",
            &it.id[..it.id.len().min(14)],
            it.content,
            if n + t.len() > 0 {
                format!("  (笔记 {n}{t})")
            } else {
                String::new()
            }
        );
    }

    // ⑤ 旧 note 列还在（历史化石），确认没被删掉
    let has_note_col: bool = db.with(|c| {
        let mut stmt = c.prepare("PRAGMA table_info(todo_item)")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>("name"))?;
        let names = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(names.iter().any(|n| n == "note"))
    })?;
    println!(
        "⑤ 旧 note 列：{}（留着不删 = 出问题还能回退）",
        if has_note_col {
            "在"
        } else {
            "被删了 ⚠️"
        }
    );

    println!();
    println!("✅ 迁移完成");
    Ok(())
}
