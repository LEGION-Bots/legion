//! 手验：`legion_fetch` 在真实网页上跑一遍（issue #441）。
//!
//! ```bash
//! cargo run -q -p legion-core --example fetch_probe -- <url> [url...]
//! ```
//!
//! ⚠️ 这个探针**不进产品**，只是让我在真网页上看一眼提取质量。
//! 生产路径是 `legion_fetch` 工具（`legion_core::fetch`）。

use legion_core::fetch::{fetch, Mode};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let urls: Vec<String> = std::env::args().skip(1).collect();
    if urls.is_empty() {
        eprintln!("用法: fetch_probe <url> [<url>...]");
        return Ok(());
    }

    for url in &urls {
        println!("═══ {url} ═══");
        let t0 = std::time::Instant::now();
        match fetch(url, Mode::Text) {
            Ok(f) => {
                println!(
                    "  {:.0}ms  status={} extracted={} raw={} content={} compression={:.2}%",
                    t0.elapsed().as_millis(),
                    f.status,
                    f.extracted,
                    f.raw_chars,
                    f.content_chars,
                    f.compression() * 100.0
                );
                println!(
                    "  title={:?} site={:?} byline={:?}",
                    f.title, f.site_name, f.byline
                );
                let head: String = f.body.chars().take(200).collect();
                println!("  开头: {}", head.replace('\n', " ⏎ "));
            }
            Err(e) => println!("  ✗ {e}"),
        }
        println!();
    }
    Ok(())
}
