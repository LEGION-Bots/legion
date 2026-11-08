//! REM 大小**随时间**怎么变 —— 「平均值」最大的问题不是算错，是它会过期。
use anyhow::Result;
use ides_core::gnm::{MemoryQuery, Narrative, RedbStore};

fn main() -> Result<()> {
    let path = std::env::args()
        .nth(1)
        .expect("用法: rem_trend <copy.redb>");
    let store = RedbStore::open_without_maintenance(&path)?;
    let total = store.rem_count()?;
    let all: Vec<Narrative> = store.recent_rem(total)?; // 正序：旧→新

    println!("总 {total} 条\n");

    // 按**位置**分五段（每段约 20%），看大小趋势
    println!("=== 按时间顺序切 5 段（旧 → 新）===");
    println!(
        "{:>10}  {:>6}  {:>8}  {:>8}",
        "段落", "条数", "平均", "中位"
    );
    let n = all.len();
    for i in 0..5 {
        let lo = n * i / 5;
        let hi = n * (i + 1) / 5;
        let seg = &all[lo..hi];
        let mut sz: Vec<usize> = seg.iter().map(|x| x.text.chars().count()).collect();
        sz.sort_unstable();
        let avg = sz.iter().sum::<usize>() as f64 / sz.len() as f64;
        println!(
            "{:>10}  {:>6}  {:>8.0}  {:>8}",
            format!("{}-{}", lo, hi),
            sz.len(),
            avg,
            sz[sz.len() / 2]
        );
    }

    // 最近 N 条的平均 vs 全库平均
    println!("\n=== 最近 N 条 vs 全库 ===");
    let allavg = all.iter().map(|x| x.text.chars().count()).sum::<usize>() as f64 / n as f64;
    println!("  全库平均: {:.0}", allavg);
    for k in [10usize, 20, 50, 100] {
        if all.len() < k {
            continue;
        }
        let tail: usize = all[all.len() - k..]
            .iter()
            .map(|x| x.text.chars().count())
            .sum();
        println!("  最近 {k:>3} 条平均: {:.0}", tail as f64 / k as f64);
    }

    // 那条 14:04 的到底多大
    println!("\n=== 抽样：今天下午那几条 ===");
    let mut today: Vec<&Narrative> = all
        .iter()
        .filter(|x| x.at_ms() > 1_762_500_000_000)
        .collect();
    today.sort_by_key(|x| x.at_ms());
    for x in today.iter().rev().take(6) {
        println!("  {} 字符", x.text.chars().count());
    }
    today.reverse();
    Ok(())
}
