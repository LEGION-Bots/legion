//! 手验：把平台工具集**真实打印出来**看看。
//!
//! ## 为什么需要它
//!
//! 单测能保证「8 个、名字不重、有 schema」，但**看不出 description 读起来顺不顺** ——
//! 而那正是 agent 唯一能看见的东西。
//!
//! ⇒ 改完 description 跑一遍，人肉读一次：
//!
//! ```bash
//! cargo run -q -p legion-core --example platform_tools
//! cargo run -q -p legion-core --example platform_tools -- --name legion_todo_update
//! ```

use legion_core::domain::toolset::PlatformToolset;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let only = args
        .iter()
        .position(|a| a == "--name")
        .and_then(|i| args.get(i + 1));

    let ts = PlatformToolset::legion_default();
    let tools = ts.tools();

    println!("═══ 平台工具集：{} 条 ═══\n", tools.len());

    // 一览表（先看全貌）
    for (i, t) in tools.iter().enumerate() {
        let params = t
            .input_schema
            .as_ref()
            .and_then(|s| s.get("properties"))
            .and_then(|p| p.as_object())
            .map(|o| {
                let mut ks: Vec<&str> = o.keys().map(String::as_str).collect();
                ks.sort_unstable();
                if ks.is_empty() {
                    "（无参数）".to_string()
                } else {
                    ks.join(", ")
                }
            })
            .unwrap_or_else(|| "（无 schema）".to_string());
        println!("{:>2}. {:<24} 参数：{}", i + 1, t.name, params);
    }

    // 详情
    let targets: Vec<&_> = match only {
        Some(n) => tools.iter().filter(|t| &t.name == n).collect(),
        None => tools.iter().collect(),
    };

    for t in targets {
        println!("\n════════════════════════════════════════════════════════");
        println!("{}", t.name);
        println!("════════════════════════════════════════════════════════");
        if let Some(d) = &t.description {
            println!("{}", d);
        }
        println!("\n── input_schema ──");
        match &t.input_schema {
            Some(s) => println!("{}", serde_json::to_string_pretty(s).unwrap()),
            None => println!("（无）"),
        }
        println!("ui_resource: {:?}", t.ui_resource);
    }
}
