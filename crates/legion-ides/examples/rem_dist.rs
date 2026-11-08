//! 量 REM 的**字符数分布**（不是平均值 —— 平均值描述不了长尾）。
//!
//! ```bash
//! cargo run -q -p legion-ides --example rem_dist -- /tmp/t1-memory.redb
//! ```

use anyhow::Result;
use ides_core::gnm::{MemoryQuery, RedbStore};

fn pct(sorted: &[usize], p: f64) -> usize {
    if sorted.is_empty() {
        return 0;
    }
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i]
}

fn main() -> Result<()> {
    let path = std::env::args().nth(1).expect("用法: rem_dist <copy.redb>");
    let store = RedbStore::open_without_maintenance(&path)?;

    let total = store.rem_count()?;
    // 一次全取（本地库，够快）
    let all = store.recent_rem(total)?;
    let mut sizes: Vec<usize> = all.iter().map(|n| n.text.chars().count()).collect();
    sizes.sort_unstable();

    let sum: usize = sizes.iter().sum();
    let n = sizes.len();
    println!("REM 条数: {n}");
    println!("总字符:   {sum}");
    println!(
        "平均:     {:.0} 字符  ← ⚠️ 这个数最会骗人",
        sum as f64 / n as f64
    );
    println!();
    println!("=== 分位数（字符数）===");
    for p in [0.0, 0.10, 0.25, 0.50, 0.75, 0.90, 0.95, 0.99, 1.0] {
        println!("  P{:>4.0}%  {:>6}", p * 100.0, pct(&sizes, p));
    }
    println!();
    println!("=== 分桶 ===");
    let buckets = [
        (0, 200),
        (200, 500),
        (500, 1000),
        (1000, 2000),
        (2000, 5000),
        (5000, 10000),
        (10000, usize::MAX),
    ];
    for (lo, hi) in buckets {
        let c = sizes.iter().filter(|&&s| s >= lo && s < hi).count();
        if c > 0 {
            let label = if hi == usize::MAX {
                format!(">{lo}")
            } else {
                format!("{lo}-{hi}")
            };
            println!(
                "  {label:>12}  {c:>4} 条  ({:>5.1}%)  小计 {} 字符",
                c as f64 / n as f64 * 100.0,
                sizes.iter().filter(|&&s| s >= lo && s < hi).sum::<usize>()
            );
        }
    }
    println!();
    // 最大的 5 条占了多少
    let top5: usize = sizes.iter().rev().take(5).sum();
    let top10pct_start = (n as f64 * 0.9) as usize;
    let top10pct: usize = sizes[top10pct_start..].iter().sum();
    println!("=== 尾部集中度 ===");
    println!(
        "  最大的 5 条:      {top5} 字符 ({:.1}% 总量)",
        top5 as f64 / sum as f64 * 100.0
    );
    println!(
        "  最大的 10%:       {top10pct} 字符 ({:.1}% 总量)",
        top10pct as f64 / sum as f64 * 100.0
    );
    let bottom50: usize = sizes[..n / 2].iter().sum();
    println!(
        "  最小的 50%:       {bottom50} 字符 ({:.1}% 总量)",
        bottom50 as f64 / sum as f64 * 100.0
    );

    // 窗口在不同位置的实际代价
    println!();
    println!("=== 默认窗口（前10+中心+后10 = 21 条）的实际大小 ===");
    for label in ["最新端（后面没内容）", "中间位置"] {
        let _ = label;
    }
    // 从最新端往前滑一个 21 条窗口
    let mut flip = all.clone();
    flip.reverse(); // 最新在前
    if flip.len() >= 21 {
        let w_newest: usize = flip[..21].iter().map(|x| x.text.chars().count()).sum();
        println!("  最新端 21 条: {w_newest} 字符");
        let mid = flip.len() / 2;
        let w_mid: usize = flip[mid - 10..=mid + 10]
            .iter()
            .map(|x| x.text.chars().count())
            .sum();
        println!("  中间   21 条: {w_mid} 字符");
    }
    Ok(())
}
