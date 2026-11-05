//! 排查工具：**这次启动的 PATH 到底由哪几层拼出来的**。
//!
//! 用户报「agent 里 `cargo` / `uvx` / `node` 找不到」时，第一个要回答的是
//! 「它那一次拿到的 PATH 是什么、每一层各贡献了什么」。这个 example 就干这个。
//!
//! ```bash
//! cargo run -p legion-core --example path_report
//! ```
//!
//! ## 它**不**改任何东西
//!
//! 只调 [`legion_core::spawn::resolve_path`]（纯计算），**不** `set_var`。
//! 所以可以在正常跑着的 legion 旁边跑，不会互相影响。
//!
//! ⚠️ 但它会**真的 spawn 一次用户的登录 shell**（≤3s）—— 跟启动时做的是同一件事。

use legion_core::spawn;

fn main() {
    let r = spawn::resolve_path();

    println!("══════ PATH 分层报告 ══════");
    println!();
    println!(
        "① L3 用户 shell 探测：{}",
        if r.probe_succeeded() {
            format!("成功（{} 字符）", r.probed.as_ref().map_or(0, |s| s.len()))
        } else {
            "**失败 / 降级**（SHELL 异常 或 超时 3s）".to_string()
        }
    );

    println!("② L1 /etc/paths + /etc/paths.d/*：{} 条", r.system.len());
    for d in &r.system {
        println!("      {d}");
    }

    let inherited_n = r.inherited.split(':').filter(|s| !s.is_empty()).count();
    println!("③ 继承自进程环境：{inherited_n} 条");

    println!("④ 静态兜底：{:?}", spawn::fallback_path_entries());

    println!();
    println!("══════ 最终 PATH ══════");
    let entries: Vec<&str> = r.value.split(':').filter(|s| !s.is_empty()).collect();
    for (i, d) in entries.iter().enumerate() {
        println!("  {i:>2}. {d}");
    }

    println!();
    println!("══════ 关键命令可达性 ══════");
    // 这几条是实测踩过的：不在 `/bin`、`/usr/bin` 里的工具在残 PATH 下全废。
    for tool in [
        "cargo", "rustc", "node", "npm", "npx", "uv", "uvx", "deno", "bun", "python3", "git",
    ] {
        let found = entries
            .iter()
            .map(|d| std::path::Path::new(d).join(tool))
            .find(|p| p.is_file());
        match found {
            Some(p) => println!("  {tool:<8} ✓ {}", p.display()),
            None => println!("  {tool:<8} ✗ 找不到"),
        }
    }

    println!();
    println!("（注意：这里只查「文件在不在」，不验它能不能跑。）");
}
