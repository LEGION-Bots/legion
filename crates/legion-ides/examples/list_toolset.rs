//! 手验：`legion_toolset(scope)` 里到底装了几个工具、spec 长什么样，
//! **以及与 `PlatformToolset` 的声明是否对得上**。
//!
//! 用法：
//!
//! ```bash
//! cargo run -q -p legion-ides --example list_toolset
//! ```
//!
//! ⚠️ 为什么需要它：单测能证明「每个工具自己工作」，但证明不了
//! 「装配链把它们都装进去了」。这条走**真正的装配入口**。
//!
//! ⭐ 2026-10-28（issue #113）起它还会**喊出「有声明没执行体」**——
//! 那个病从 10-16 躺到 10-28 没人发现，就是因为没有这个对账。

use std::collections::BTreeSet;

use legion_core::PlatformToolset;

/// 明确「声明了但暂不实现」的前缀（煊拍板：todo 暂不接入）。
const DEFERRED_PREFIX: &str = "legion_todo_";

fn main() {
    let home = std::env::temp_dir().join("legion-toolset-probe");
    std::fs::create_dir_all(&home).expect("建临时家");

    let set = legion_ides::tools::legion_toolset(legion_ides::tools::ToolDeps::new(
        legion_ides::scope::LegionScope::bare(&home),
    ));

    let specs = set.specs();
    println!("执行体里装了 {} 条工具：", specs.len());
    for s in &specs {
        println!(
            "  · {:<20} description {:>5} 字节  schema {:>5} 字节",
            s.name,
            s.description.len(),
            s.parameters.len()
        );
    }

    println!("\n家 = {}", home.display());

    // ⭐ 关键对账：**声明集 vs 执行集**
    let declared = PlatformToolset::legion_default();
    let declared_names: BTreeSet<&str> = declared.tools().iter().map(|t| t.name.as_str()).collect();
    let exec_names: BTreeSet<&str> = specs.iter().map(|s| s.name.as_str()).collect();

    println!(
        "\n声明 {} 条 / 执行体 {} 条",
        declared_names.len(),
        exec_names.len()
    );

    let missing: Vec<&&str> = declared_names
        .difference(&exec_names)
        .filter(|n| !n.starts_with(DEFERRED_PREFIX))
        .collect();
    if !missing.is_empty() {
        eprintln!(
            "\n❌ 这些工具**有声明、没执行体** ⇒ agent 看得到说明书、调就报 unknown tool：\n   {missing:?}\n"
        );
    }

    let extra: Vec<&&str> = exec_names.difference(&declared_names).collect();
    if !extra.is_empty() {
        eprintln!("\n❌ 这些工具**装了执行体但没声明**（agent 拿不到说明）：{extra:?}\n");
    }

    let deferred: Vec<&&str> = declared_names
        .difference(&exec_names)
        .filter(|n| n.starts_with(DEFERRED_PREFIX))
        .collect();
    if !deferred.is_empty() {
        println!("⏸  已知豁免（煊定：暂不接入）：{} 条", deferred.len());
    }

    // 关键断言：文件系统三件套 + 本 issue 补的两条都必须在
    for want in ["read", "write", "bash", "legion_show", "legion_account"] {
        assert!(
            specs.iter().any(|s| s.name == want),
            "⚠️ 执行体里没有 `{want}` —— 声明有、装配漏了，agent 会看见一个调不动的工具"
        );
    }
    println!("✅ read / write / bash / legion_show / legion_account 都在执行体里");

    assert!(missing.is_empty(), "有声明没执行体的工具，见上");
    assert!(extra.is_empty(), "有执行体没声明的工具，见上");
}
