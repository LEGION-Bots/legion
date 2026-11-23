//! 拿**真 skills 根**跑一遍 `catalog_at` —— 阶段 2 的真机自检（不是单测）。
//!
//! ```powershell
//! cargo run -p legion-core --example skill_listing
//! ```
//!
//! ## 为什么要这个（单测不够）
//!
//! 单测用的是 `tempfile` 造的假目录：能验逻辑，验不了**真数据**。
//! 真 43 本里有 9 本没写 `name`、有长到 322 字符的首句、
//! 有 10.9 MB 的 `taibu-divination` —— 这些形状只有真文件才有。
//!
//! ⚠️ 尤其要看的一条：**每条 `path` 都真的存在**。
//! 面板选中后插的就是它，路径错了不会当场报错（agent 去 `read` 时才算账）。
//!
//! ⚠️ 这个 example 不碰 tauri、不扫 `PATHS` 环境变量 —— 用 `Roots::detect()` 的
//! 真根，跟生产路径同源。

use legion_core::paths::Roots;
use legion_core::skill_catalog::catalog_at;

fn main() {
    let root = Roots::detect().skills();
    println!("根：{}", root.display());

    let t0 = std::time::Instant::now();
    let catalog = catalog_at(&root);
    let elapsed = t0.elapsed();

    println!("扫到 {} 本，耗时 {:?}", catalog.skills.len(), elapsed);

    let mut missing = 0;
    let mut no_summary = 0;
    let mut max_summary = (0usize, String::new());

    for s in &catalog.skills {
        if !std::path::Path::new(&s.path).is_file() {
            missing += 1;
            println!("  ❌ 路径不存在：{}", s.path);
        }
        if s.summary.is_empty() {
            no_summary += 1;
        }
        if s.summary.chars().count() > max_summary.0 {
            max_summary = (s.summary.chars().count(), s.name.clone());
        }
    }

    // 顺序稳定性：连扫两次，两次的名字序列必须一模一样。
    let again = catalog_at(&root);
    let same_order: Vec<&str> = catalog.skills.iter().map(|s| s.name.as_str()).collect();
    let again_order: Vec<&str> = again.skills.iter().map(|s| s.name.as_str()).collect();
    let stable = same_order == again_order;

    println!();
    println!("前 5 本：");
    for s in catalog.skills.iter().take(5) {
        println!("  - {} — {}", s.name, s.summary);
        println!("    {}", s.path);
    }
    println!();
    println!(
        "没有 description 的：{} 本（仍然在清单里，是对的）",
        no_summary
    );
    println!("最长首句：{} 字符（{}）", max_summary.0, max_summary.1);
    println!("两次扫描顺序一致：{}", if stable { "✅" } else { "❌" });
    println!(
        "路径全部存在：{}",
        if missing == 0 {
            "✅".to_string()
        } else {
            format!("❌ {missing} 条不存在")
        }
    );

    // 判据：路径一条都不能缺、顺序必须稳定
    if missing > 0 || !stable {
        std::process::exit(1);
    }
}
