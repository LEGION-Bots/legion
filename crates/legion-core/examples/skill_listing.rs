//! 拿**真 skills 根**跑一遍 —— 阶段 2 / 生态架的真机自检（不是单测）。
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
//! ⚠️ 尤其要看的两条：
//! 1. **每条 `path` 都真的存在**（面板选中后插的就是它，错了不当场报错）
//! 2. **两个根都扫到了**（`~/.legion/skills` + `~/.agents/skills`），
//!    而且嵌套的那几本（`daisyui/usage` 那种）**没漏**
//!
//! ⚠️ 这个 example 不碰 tauri、不扫 `PATHS` 环境变量 —— 用 `Roots::detect()` 的真根，
//! 跟生产路径同源。

use legion_core::paths::Roots;
use legion_core::sensing::SkillRoot;
use legion_core::skill_catalog::catalog_of;

fn main() {
    let main_root = Roots::detect().skills();
    let eco_root = legion_core::paths::agents_skills_root();

    let mut roots = vec![SkillRoot::primary(&main_root)];
    if let Some(eco) = &eco_root {
        roots.push(SkillRoot::ecosystem(eco));
    }

    println!("主根：{}", main_root.display());
    match &eco_root {
        Some(p) => println!("生态根：{}", p.display()),
        None => println!("生态根：取不到家目录（跳过）"),
    }

    let t0 = std::time::Instant::now();
    let owned = roots.clone();
    let catalog = catalog_of(roots);
    let elapsed = t0.elapsed();

    for r in &catalog.roots {
        let label = if r.label.is_empty() {
            "主根"
        } else {
            &r.label
        };
        println!("  {label} = {}", r.path);
    }
    println!("扫到 {} 本，耗时 {:?}", catalog.skills.len(), elapsed);

    let mut missing = 0;
    let mut no_summary = 0;
    let mut max_summary = (0usize, String::new());
    let mut nested = Vec::new();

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
        if s.name.contains('/') {
            nested.push(s.name.clone());
        }
    }

    // 顺序稳定性：连扫两次，两次的名字序列必须一模一样。
    let again = catalog_of(owned);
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
    println!("嵌套（名字带 `/`）的：{} 本 {nested:?}", nested.len());
    println!(
        "没有 description 的：{} 本（仍然在清单里，是对的）",
        no_summary
    );
    println!("最长首句：{} 字符（{}）", max_summary.0, max_summary.1);
    println!("两次扫描顺序一致：{}", if stable { "✅" } else { "❌" });

    // ── 感知块渲染代价（真数据，不是估的）──
    //
    // ⚠️ 口径：这是**两段加起来**的字符数，中文按 char 算（不是字节）。
    //    token 估算按中文 ~1.5 字符/token 那套会高估 —— 这里**只报字符**，
    //    不报 token（不同模型分词器不一样，换一个就错一个数）。
    {
        use legion_core::sensing::{FsSkillSource, Sensor, SkillSensor};
        use std::sync::Arc;

        let mut shelf = vec![SkillRoot::primary(&main_root)];
        if let Some(eco) = &eco_root {
            shelf.push(SkillRoot::ecosystem(eco));
        }
        let sensor = SkillSensor::new(
            Arc::new(FsSkillSource::shelf(shelf)),
            main_root.display().to_string(),
        );
        let readings = sensor.read();

        println!();
        println!("感知块（{} 段）：", readings.len());
        let mut total = 0usize;
        let mut total_cjk = 0usize;
        for (key, body) in &readings {
            let chars = key.chars().count() + body.chars().count();
            let cjk = key.chars().filter(|c| !c.is_ascii()).count()
                + body.chars().filter(|c| !c.is_ascii()).count();
            total += chars;
            total_cjk += cjk;
            println!("  {key}");
            println!("    {} 字符（非 ASCII {}）", chars, cjk);
        }
        println!("  合计 {} 字符（非 ASCII {}）", total, total_cjk);
    }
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
