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

    // ⚠️ 切 PATH **一律走 `PATH_SEP`**（issue #254）。
    //
    // 这里原来写死 `split(':')`，于是修好产品代码之后跑这个 example
    // **打印出来还是坏的**（`0. F` / `1. \rust-target\...;F`）——
    // 差点以为改动没生效。实际是**展示层自己又按 `:` 切了一遍**。
    let inherited_n = r
        .inherited
        .split(spawn::PATH_SEP)
        .filter(|s| !s.is_empty())
        .count();
    println!("③ 继承自进程环境：{inherited_n} 条");

    println!("④ 静态兜底：{:?}", spawn::fallback_path_entries());

    println!();
    println!("══════ 最终 PATH ══════");
    // ⭐ 用 `entries()` —— 「怎么切」只在产品代码里定义一次。
    let entries = r.entries();
    for (i, d) in entries.iter().enumerate() {
        println!("  {i:>2}. {d}");
    }

    println!();
    println!("══════ 关键命令可达性 ══════");
    // 这几条是实测踩过的：不在 `/bin`、`/usr/bin` 里的工具在残 PATH 下全废。
    for tool in [
        "cargo", "rustc", "node", "npm", "npx", "uv", "uvx", "deno", "bun", "python3", "git",
    ] {
        // ⚠️ **Windows 上可执行文件带后缀**（issue #254 的另一个展示层坑）：
        //    `Path::join("cargo")` 在 Windows 上拼出来的是裸 `cargo`，
        //    而真实文件叫 `cargo.exe` ⇒ `is_file()` 恒 false ⇒
        //    这个表会报「全都找不到」，看起来像 PATH 还是坏的。
        //
        //    实测：修好分隔符之后这里仍然一片 ✗，查了半天才发现是**查法**错了。
        let candidates: Vec<String> = if cfg!(windows) {
            vec![
                format!("{tool}.exe"),
                format!("{tool}.cmd"),
                format!("{tool}.bat"),
                tool.to_string(),
            ]
        } else {
            vec![tool.to_string()]
        };

        let found = entries
            .iter()
            .flat_map(|d| {
                let dir = std::path::Path::new(d);
                candidates
                    .iter()
                    .map(move |c| dir.join(c))
                    .collect::<Vec<_>>()
            })
            .find(|p| p.is_file());
        match found {
            Some(p) => println!("  {tool:<8} ✓ {}", p.display()),
            None => println!("  {tool:<8} ✗ 找不到"),
        }
    }

    println!();
    println!("（注意：这里只查「文件在不在」，不验它能不能跑。）");
}
