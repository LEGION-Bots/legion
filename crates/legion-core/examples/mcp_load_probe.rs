//! **手验：从目录加载 MCP 配置**（issue #174）。
//!
//! ```bash
//! cargo run -p legion-core --example mcp_load_probe -- ~/.legion/mcp
//! # 也可以拿 ides 的真实配置试（同一个形状）：
//! cargo run -p legion-core --example mcp_load_probe -- \
//!   "$HOME/Library/Application Support/com.ides.desktop/mcp"
//! ```
//!
//! ⚠️ 它**只 register，不 start** —— 不会 spawn 任何进程，跑起来是安全的。

use std::path::PathBuf;

use legion_core::McpManager;

fn main() {
    let dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            eprintln!("用法: mcp_load_probe <dir>");
            std::process::exit(2);
        });

    println!("目录: {}", dir.display());
    println!("{}", "─".repeat(60));

    let mut manager = McpManager::new();
    let report = manager.load_from_dir(&dir);

    println!("✅ 加载成功 {} 个", report.loaded.len());
    for id in &report.loaded {
        println!("   {id}");
    }

    if !report.warnings.is_empty() {
        println!(
            "\n⚠️  有 {} 条警告（加载上了，但有字段被忽略）",
            report.warnings.len()
        );
        for w in &report.warnings {
            println!(
                "   {}: {}",
                w.path.file_name().unwrap_or_default().to_string_lossy(),
                w.message
            );
        }
    }

    if !report.failed.is_empty() {
        println!("\n❌ 失败 {} 个", report.failed.len());
        for f in &report.failed {
            println!("   {}: {}", f.path.display(), f.reason);
        }
    }

    println!("\n{}", "─".repeat(60));
    println!("注册表（只 register，没 start —— 状态应该全是 stopped）：");
    for (id, cfg, status) in manager.list() {
        println!("   {id:<24} name={:<20} {status:?}", cfg.name);
    }

    // ⭐ 可选：真起一个，验证「加载出来的配置**真能连**」
    //
    // ⚠️ 这一步才是「装配通」—— 只 load 成功不代表 `${VAR}` 展开对了、
    //    env 真喂给子进程了。要看 `Ready` 才算数。
    if let Some(id) = std::env::args().nth(2) {
        println!("\n{}", "─".repeat(60));
        println!("真起 {id}（会 spawn 进程）…");
        match manager.start(&id) {
            Ok(()) => {
                let n = manager.capability(&id).map(|c| c.tools.len()).unwrap_or(0);
                println!("✅ 连上了，{n} 个工具");
                if let Some(cap) = manager.capability(&id) {
                    for t in cap.tools.iter().take(5) {
                        println!("   · {}", t.name);
                    }
                    if cap.tools.len() > 5 {
                        println!("   …还有 {} 个", cap.tools.len() - 5);
                    }
                }
            }
            Err(e) => println!("❌ 起不来：{e}"),
        }
        manager.shutdown(&id).ok();
    }
}
