//! 手验：持久化层（`paths` + `db`）在真数据上跑一遍。
//!
//! ```bash
//! cargo run -q -p legion-core --example persistence                 # 只在临时目录跑（安全）
//! cargo run -q -p legion-core --example persistence -- --real       # 真的建 ~/.legion
//! ```
//!
//! ⚠️ 默认**不动**用户的 `~/.legion` —— 只在临时目录里造一遍，把要用的路径打出来。
//! 加 `--real` 才真的按检测到的路径建（那是 app 首次启动会做的事）。

use legion_core::{paths::Roots, Db};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let real = std::env::args().any(|a| a == "--real");

    println!("═══ 持久化层手验 ═══\n");

    // ① 路径解析（纯函数，不读盘）
    let detected = Roots::detect();
    println!("① 检测到的两棵树");
    println!("   本体+资产 data      = {}", detected.data().display());
    println!(
        "   合租房    documents = {}",
        detected.documents().display()
    );
    println!();
    println!("   派生路径：");
    println!("     legion_db        = {}", detected.legion_db().display());
    println!("     profiles         = {}", detected.profiles().display());
    println!(
        "     profile(adai)    = {}",
        detected.profile("adai").display()
    );
    println!(
        "     build_dir(adai)  = {}",
        detected.build_dir("adai").display()
    );
    println!(
        "     attachments      = {}",
        detected.attachments().display()
    );
    println!("     cron             = {}", detected.cron().display());
    println!("     library          = {}", detected.library().display());
    println!(
        "     workspace(adai)  = {}",
        detected.workspace("adai").display()
    );
    println!("     skills           = {}", detected.skills().display());
    println!();

    // ② 真跑一遍（默认在临时目录，避免污染用户数据）
    let tmp;
    let roots = if real {
        println!("⚠️ --real：真的在建 {}", detected.data().display());
        detected
    } else {
        tmp = tempfile::tempdir()?;
        println!("（用临时目录跑，不碰用户的 ~/.legion）");
        Roots::from_home(tmp.path())
    };

    roots.ensure_dirs()?;
    println!("\n② 目录骨架已建好（幂等）");
    let created = [
        roots.data().to_path_buf(),
        roots.profiles(),
        roots.library(),
        roots.skills(),
    ];
    for d in &created {
        println!("   {} {}", if d.is_dir() { "✓" } else { "✗" }, d.display());
    }

    // ③ 开库 + 迁移（模拟一个模块）
    let db = Db::open(&roots.legion_db())?;
    println!("\n③ 打开数据库 {}", roots.legion_db().display());

    let journal: String = db.with(|c| Ok(c.query_row("PRAGMA journal_mode", [], |r| r.get(0))?))?;
    let fk: i64 = db.with(|c| Ok(c.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?))?;
    let busy: i64 = db.with(|c| Ok(c.query_row("PRAGMA busy_timeout", [], |r| r.get(0))?))?;
    println!("   journal_mode = {journal}");
    println!("   foreign_keys = {fk}");
    println!("   busy_timeout = {busy}");

    // 模拟 todo 模块的 v1 迁移
    db.migrate(
        "todo",
        1,
        "CREATE TABLE IF NOT EXISTS todo (
            id         TEXT PRIMARY KEY,
            content    TEXT NOT NULL,
            status     TEXT NOT NULL,
            created_at TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_todo_status ON todo(status);",
    )?;
    println!("\n④ 迁移：todo → v{}", db.schema_version("todo")?);

    // 再跑一遍（幂等）—— 每次启动都会这样无条件调
    db.migrate(
        "todo",
        1,
        "CREATE TABLE IF NOT EXISTS todo (
            id TEXT PRIMARY KEY, content TEXT NOT NULL,
            status TEXT NOT NULL, created_at TEXT NOT NULL
         );",
    )?;
    println!("   重复调用是幂等的 → 仍是 v{}", db.schema_version("todo")?);

    // ⑤ 真写读一条
    db.with(|c| {
        c.execute(
            "INSERT INTO todo (id, content, status, created_at)
             VALUES ('demo-1', '验证持久化层能写能读', 'pending', datetime('now'))",
            [],
        )?;
        let content: String =
            c.query_row("SELECT content FROM todo WHERE id='demo-1'", [], |r| {
                r.get(0)
            })?;
        println!("\n⑤ 写读验证：{content}");
        Ok(())
    })?;

    // ⑥ 跳版必须报错（这是保护，不是限制）
    println!("\n⑥ 跳版保护：");
    match db.migrate("todo", 3, "ALTER TABLE todo ADD COLUMN x TEXT") {
        Err(e) => println!("   直接上 v3 被拒绝 ✓ —— {e}"),
        Ok(()) => println!("   ✗ 居然成功了？这是 bug"),
    }

    println!("\n═══ 完 ═══");
    Ok(())
}
