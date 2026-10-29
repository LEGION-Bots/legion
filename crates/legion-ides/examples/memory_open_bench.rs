//! 手验（#131 探针）：拆清 `open_memory` 610ms 到底花在哪。
//!
//! ```bash
//! cp ~/.legion/profiles/t1/memory.redb /tmp/mem_bench.redb   # 先复制，别碰真库
//! cargo run -q -p legion-ides --example memory_open_bench
//! ```
//!
//! 猜想（待验）：`RedbStore::open` 内部自动调 `maintain_disk()`
//! （= purge_expired + Database::compact），compact 要**重写整个文件**，
//! 21MB 跑 610ms 对得上。
//!
//! ⚠️ 这个 bench 会**改写**传入的文件（compact 是写操作）⇒ 必须先复制。

use ides_core::gnm::RedbStore;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/mem_bench.redb".to_string());

    let size = std::fs::metadata(&path)?.len();
    println!("═══ memory_open_bench（#131）═══");
    println!("文件 = {path}");
    println!("大小 = {:.1} MB\n", size as f64 / 1024.0 / 1024.0);

    // ── ① 只开，不维护 ──
    let t0 = Instant::now();
    let store = RedbStore::open_without_maintenance(&path)?;
    let open_only = t0.elapsed();
    println!(
        "① open_without_maintenance  {:>8.1}ms",
        open_only.as_secs_f64() * 1000.0
    );
    drop(store);

    // ── ② 开 + 维护（= 生产走的 open()）──
    let t1 = Instant::now();
    let mut store = RedbStore::open_without_maintenance(&path)?;
    let open2 = t1.elapsed();
    let t2 = Instant::now();
    let report = store.maintain_disk()?;
    let maintain = t2.elapsed();
    println!(
        "② open_without_maintenance  {:>8.1}ms",
        open2.as_secs_f64() * 1000.0
    );
    println!(
        "   maintain_disk            {:>8.1}ms   ← purge + compact",
        maintain.as_secs_f64() * 1000.0
    );
    println!(
        "   小计                     {:>8.1}ms",
        (open2 + maintain).as_secs_f64() * 1000.0
    );
    println!("   维护报告: {report:?}");
    drop(store);

    // ── ③ 再维护一次：已经整理过，应该快很多 ──
    let t3 = Instant::now();
    let mut store = RedbStore::open_without_maintenance(&path)?;
    let r2 = store.maintain_disk()?;
    let again = t3.elapsed();
    println!(
        "\n③ 第二次 open+maintain     {:>8.1}ms   （已整理过，{r2:?}）",
        again.as_secs_f64() * 1000.0
    );
    let after = std::fs::metadata(&path)?.len();
    println!(
        "   文件大小 {:.1}MB → {:.1}MB",
        size as f64 / 1024.0 / 1024.0,
        after as f64 / 1024.0 / 1024.0
    );

    println!("\n─── 判读 ───");
    println!("如果 ① 很快而 ② 的 maintain 很慢 ⇒ 罪魁是 compact，不是「打开文件」本身。");
    println!("如果 ③ 明显变快 ⇒ 说明代价随「有多少要整理」变化，不是固定开销。");

    Ok(())
}
