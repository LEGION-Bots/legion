//! 手验：`legion_toolset(scope)` 里到底装了几个工具、spec 长什么样。
//!
//! 用法：
//!
//! ```bash
//! cargo run -q -p legion-ides --example list_toolset
//! ```
//!
//! ⚠️ 为什么需要它：单测能证明「每个工具自己工作」，但证明不了
//! 「装配链把它们都装进去了」。这条走**真正的装配入口**。

fn main() {
    let home = std::env::temp_dir().join("legion-toolset-probe");
    std::fs::create_dir_all(&home).expect("建临时家");

    let set = legion_ides::tools::legion_toolset(legion_ides::scope::LegionScope::bare(&home));

    let specs = set.specs();
    println!("ExecuTorSet 里装了 {} 条工具：", specs.len());
    for s in &specs {
        println!(
            "  · {:<16} description {:>4} 字节  schema {:>4} 字节",
            s.name,
            s.description.len(),
            s.parameters.len()
        );
    }

    println!("\n家 = {}", home.display());

    // 关键断言：三个文件系统工具必须在
    for want in ["read", "write", "bash"] {
        assert!(
            specs.iter().any(|s| s.name == want),
            "⚠️ 执行体里没有 `{want}` —— 声明有、装配漏了，agent 会看见一个调不动的工具"
        );
    }
    println!("✅ read / write / bash 都在执行体里");
}
