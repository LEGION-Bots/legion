//! 一次性手验：真的去扫 ~/.legion/profiles/ 看看发现了谁。
//! 用法：cargo run -p legion-core --example list_agents
use legion_core::{default_profiles_root, FsProfileStore, ProfileStore};

fn main() {
    let root = default_profiles_root();
    println!("扫的是：{}", root.display());
    let store = FsProfileStore::new(&root);
    match store.list() {
        Ok(agents) if agents.is_empty() => println!("  （一个都没有）"),
        Ok(agents) => {
            for a in agents {
                println!(
                    "  ✓ id={:<8} name={:<8} home={}",
                    a.id,
                    a.name,
                    a.home.display()
                );
            }
        }
        Err(e) => println!("  ✗ {e}"),
    }
}
