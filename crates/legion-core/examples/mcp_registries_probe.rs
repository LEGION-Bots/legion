//! **手验：订阅源列表 + hub 缓存**（issue #355 / P2）。
//!
//! ```bash
//! cargo run -p legion-core --example mcp_registries_probe
//! # 想看真实数据根（只读，不写）：
//! cargo run -p legion-core --example mcp_registries_probe -- --real
//! ```
//!
//! ⚠️ 默认跑在**临时目录**里，**不碰** `~/.legion` —— 这个探针会反复写文件，
//! 打在用户数据上就是「验一次改一次用户配置」（AGENTS.md §3.4）。
//!
//! ## 它验的四件事（单测验不到的那部分）
//!
//! | # | 验什么 | 为什么单测不够 |
//! |---|---|---|
//! | 1 | 真落盘的 `registries.toml` **长什么样** | 单测只看 roundtrip，不看可读性 |
//! | 2 | 文件里**没有凭据**（只有 `secretRef` 名字） | 得看真字节 |
//! | 3 | 「没配过」vs「配成空的」 | 单测有，但这里是端到端的 |
//! | 4 | hub 缓存的原文件 + 「没缓存」≠「空缓存」 | 同上 |

use std::path::PathBuf;

use legion_core::mcp::hub_cache::{self, HubCache};
use legion_core::registries::{self, RegistryList};

fn main() {
    let real = std::env::args().any(|a| a == "--real");
    let root: PathBuf = if real {
        legion_core::paths::Roots::detect().data().to_path_buf()
    } else {
        tempfile::TempDir::with_prefix("legion-registries-probe-")
            .expect("建临时目录")
            .keep()
    };

    println!("数据根: {}", root.display());
    println!("{}", "─".repeat(64));

    if real {
        // ⚠️ 只读：看一眼真环境是什么样，别写
        match registries::load(&root) {
            Ok(None) => println!("① 没配过 ⇒ 界面给默认两个源"),
            Ok(Some(list)) => {
                println!("① 真文件里有 {} 个源：", list.registries.len());
                for r in &list.registries {
                    println!(
                        "   {:12} {:<24} enabled={} url={} secretRef={:?}",
                        r.id,
                        r.name,
                        r.enabled,
                        r.url.as_deref().unwrap_or("(内置/无)"),
                        r.secret_ref.as_deref().unwrap_or("—")
                    );
                }
            }
            Err(e) => println!("① 读失败（会退化成默认清单）：{e}"),
        }
        match hub_cache::read_cache(&legion_core::paths::Roots::detect().hub_cache(), "official") {
            Ok(None) => println!("② hub 缓存: 没拉过（null）"),
            Ok(Some(c)) => println!("② hub 缓存: {} 条，fleshedAt={}", c.len(), c.fetched_at),
            Err(e) => println!("② hub 缓存读失败：{e}"),
        }
        return;
    }

    // ── 1. 写默认清单 ──
    let list = registries::default_list();
    registries::save(&root, &list).expect("写失败");
    println!("① 写完 {}", registries::path(&root).display());
    println!("{}", "─".repeat(64));
    print!(
        "{}",
        std::fs::read_to_string(registries::path(&root)).unwrap()
    );
    println!("{}", "─".repeat(64));

    // ── 2. 加一个内网源（只写 secretRef 名字）──
    let mut list = registries::load(&root).unwrap().unwrap();
    list.registries.push(legion_core::registries::Registry {
        id: "corp".into(),
        name: "公司内网".into(),
        url: Some("https://registry.corp.internal/v0/servers".into()),
        enabled: true,
        secret_ref: Some("corp-registry".into()),
        last_fetched_at: None,
        last_error: Some("HTTP 401 Unauthorized".into()),
    });
    registries::save(&root, &list).expect("写失败");
    let raw = std::fs::read_to_string(registries::path(&root)).unwrap();
    println!("② 加了内网源之后（注意 secretRef 只有名字）：");
    print!("{raw}");
    let leaked: Vec<&str> = ["token", "password", "apikey", "api_key", "bearer"]
        .into_iter()
        .filter(|k| raw.to_lowercase().contains(k))
        .collect();
    println!(
        "   凭据泄漏检查：{}",
        if leaked.is_empty() {
            "✅ 一个都没有".to_string()
        } else {
            format!("❌ 出现了 {leaked:?}")
        }
    );

    // ── 3. 「没配过」vs「配成空的」──
    println!("{}", "─".repeat(64));
    let empty_root = tempfile::TempDir::with_prefix("legion-registry-empty-")
        .unwrap()
        .keep();
    println!(
        "③ 没配过：{:?}（⇒ 给默认 {} 个）",
        registries::load(&empty_root).map(|o| o.is_some()),
        registries::default_list().registries.len()
    );
    registries::save(&empty_root, &RegistryList::default()).unwrap();
    println!(
        "   配成空的：{:?}（⇒ 尊重用户的选择，不是 2 个）",
        registries::load(&empty_root).map(|o| o.map(|l| l.registries.len()))
    );

    // ── 4. hub 缓存三态 ──
    println!("{}", "─".repeat(64));
    let cache_dir = root.join("mcp").join("hub-cache");
    println!(
        "④ 没缓存：{:?}",
        hub_cache::read_cache(&cache_dir, "corp").map(|o| o.is_some())
    );

    let empty = HubCache::new(vec![], hub_cache::now_secs());
    hub_cache::write_cache(&cache_dir, "corp", &empty).unwrap();
    println!(
        "   空缓存（拉到 0 条）：{:?} —— 跟上面必须不同",
        hub_cache::read_cache(&cache_dir, "corp").map(|o| o.map(|c| c.len()))
    );

    let with_data = HubCache::new(
        vec![serde_json::json!({
            "name": "ai.2kw/mcp-server",
            "version": "1.0.0",
            "env": [{"name": "API_KEY", "required": true, "secret": true, "kind": "env"}],
            "source": "corp"
        })],
        hub_cache::now_secs(),
    );
    hub_cache::write_cache(&cache_dir, "corp", &with_data).unwrap();
    println!(
        "   有缓存：{:?} 条",
        hub_cache::read_cache(&cache_dir, "corp").map(|o| o.map(|c| c.len()))
    );
    println!(
        "   文件: {}",
        hub_cache::cache_path(&cache_dir, "corp").unwrap().display()
    );
    print!(
        "{}",
        std::fs::read_to_string(hub_cache::cache_path(&cache_dir, "corp").unwrap()).unwrap()
    );

    println!("{}", "─".repeat(64));
    println!("✅ 全部跑完（数据根留在 {}，可自行删）", root.display());
}
