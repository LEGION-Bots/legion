//! 浏览器能力的**真实验证**（本机跑，不在单测里跑）。
//!
//! 用法：
//! ```bash
//! cargo run -q -p legion-core --example browser -- <file-or-url> [app|window]
//! ```
//!
//! ⚠️ 为什么要 example 而不是单测：拉起真浏览器依赖本机装了什么浏览器，
//! CI 上不一定有 ⇒ 单测里只能测纯函数，真实启动必须手验。

use legion_core::browser::{self, OpenOptions};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let target = args
        .get(1)
        .expect("用法: browser <file-or-url> [app|window]");
    let mode = args.get(2).map(|s| s.as_str()).unwrap_or("app");

    println!("=== 1. 定位浏览器 ===");
    let spec = match browser::locate() {
        Ok(s) => s,
        Err(e) => {
            println!("❌ {e}");
            std::process::exit(1);
        }
    };
    println!("  ✅ {} → {}", spec.name, spec.path.display());

    println!("\n=== 2. URL 转换 ===");
    println!("  {} → {}", target, browser::to_file_url(target));

    println!("\n=== 3. 打开（{} 模式）===", mode);
    let mut opts = if mode == "app" {
        OpenOptions::app(target)
    } else {
        OpenOptions::url(browser::to_file_url(target))
    };
    opts.window = Some((1000, 900));

    let opened = match browser::open_with(&spec, opts) {
        Ok(o) => o,
        Err(e) => {
            println!("❌ {e}");
            std::process::exit(1);
        }
    };
    println!("  ✅ 起来了");
    println!("     pid        = {}", opened.pid);
    println!("     cdp_port   = {}", opened.cdp_port);
    println!("     profile    = {}", opened.profile.display());
    println!("     url        = {}", opened.url);

    println!("\n=== 4. 主页面（page()）===");
    match opened.page() {
        Ok(Some(t)) => println!(
            "  ✅ title={:?}\n     url={}",
            t.title, t.url
        ),
        Ok(None) => println!("  ⚠️ 没有 page target"),
        Err(e) => println!("  ❌ {e}"),
    }

    println!("\n=== 5. CDP /json/list ===");
    match opened.targets() {
        Ok(ts) => {
            println!("  {} 个 target：", ts.len());
            for t in &ts {
                println!(
                    "    [{}] {} — {}",
                    t.kind,
                    truncate(&t.title, 40),
                    truncate(&t.url, 60)
                );
            }
            // 存在 page target ⇒ CDP 真的在工作（不只是端口开着）
            let pages = ts.iter().filter(|t| t.kind == "page").count();
            println!("  其中 page: {pages}");
            if pages == 0 {
                println!("  ⚠️ 没有 page target —— 窗口可能没真的加载页面");
            }
        }
        Err(e) => println!("  ❌ {e}"),
    }

    println!("\n=== 6. 保持 5 秒，让你看一眼窗口 ===");
    std::thread::sleep(std::time::Duration::from_secs(5));

    println!("=== 7. 关闭 ===");
    println!("  close() = {}", opened.close());
    println!("  profile 还在吗：{}", opened.profile.exists());
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n).collect::<String>() + "…"
    }
}
