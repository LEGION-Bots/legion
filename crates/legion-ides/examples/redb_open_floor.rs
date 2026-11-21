//! 手验（#131 探针）：`RedbStore::open` 的 132ms 到底是不是「跟数据无关的固定成本」。
//!
//! ```bash
//! cargo run -q -p legion-ides --example redb_open_floor
//! ```
//!
//! 疑问：40KB 的库 open 要 132ms、1MB 的库要 166ms —— 差 34ms，
//! 说明**大头是固定成本**。那固定成本是什么？
//!
//! 这个 bench 量三件事：
//! 1. **全新空库**第一次 open（没有任何数据）
//! 2. 同一个库第二次 open（文件已存在、已预热）
//! 3. N 次 open 的分布（看是不是首开有一次性开销）
//!
//! 判据：如果空库首开就要 ~130ms ⇒ 那是 redb/文件系统的**地板价**，
//! 挪到后台是唯一出路，别指望优化它。

use ides_core::gnm::RedbStore;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("legion-redb-floor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("empty.redb");

    println!("═══ redb_open_floor（#131）═══");
    println!("全新空库 = {}\n", path.display());

    // ── ① 空库首开 ──
    let t = Instant::now();
    let s = RedbStore::open_without_maintenance(&path)?;
    println!(
        "① 空库首开            {:>8.1}ms   （文件 {} 字节）",
        t.elapsed().as_secs_f64() * 1000.0,
        std::fs::metadata(&path)?.len()
    );
    drop(s);

    // ── ② 空库再开 5 次 ──
    let mut times = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        let s = RedbStore::open_without_maintenance(&path)?;
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        drop(s);
    }
    println!(
        "② 空库再开 5 次        {:?}",
        times.iter().map(|x| format!("{x:.1}")).collect::<Vec<_>>()
    );

    // ── ③ 空库 maintain ──
    let mut s = RedbStore::open_without_maintenance(&path)?;
    let t = Instant::now();
    let r = s.maintain_disk()?;
    println!(
        "\n③ 空库 maintain        {:>8.1}ms   {r:?}",
        t.elapsed().as_secs_f64() * 1000.0
    );
    drop(s);

    // ── ④ 对照：真库大小差 500 倍，open 差多少 ──
    println!("\n─── 对照组（真库副本）───");
    for (label, p) in [
        ("t3 (48KB)", "/tmp/floor_t3.redb"),
        ("t1 (21MB 表观)", "/tmp/mem_sparse.redb"),
    ] {
        if std::path::Path::new(p).exists() {
            let t = Instant::now();
            let s = RedbStore::open_without_maintenance(p)?;
            println!(
                "   {label:<18} open {:>8.1}ms",
                t.elapsed().as_secs_f64() * 1000.0
            );
            drop(s);
        }
    }

    println!("\n─── 判读 ───");
    println!("① 若 ≈130ms 且 ② 也是同一个量级 ⇒ 这是「每次 open 都要付」的固定成本，");
    println!("   跟数据无关 ⇒ **优化不了**，只能挪到后台（预创建已做）。");

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
