//! **我自己当用户，试新版的 edit**（issue #210）。
//!
//! 判据只有一个：**用起来跟 python 一样省事吗？**
//!
//! ```bash
//! cargo run -q -p legion-ides --example edit_probe_new
//! ```
//!
//! # 它复现的是今天的三个真实场景
//!
//! | # | 场景 | 今天我怎么干的 |
//! |---|---|---|
//! | ① | 替换一大段中间内容 | 用 **python 两锚点切片** |
//! | ② | 改一处短词（多处命中） | 用 **python**（或把 old 写长） |
//! | ③ | 锚点漂了一个字 | **放弃 edit，换 python** |
//!
//! 现在这三条都该能用 `edit` 直接干。

use ides_core::tool::Tool;
use legion_ides::fs_tools::{EditTool, FsScope};

const TARGET: &str = r#"//! 探测模块。

/// **探测用户 shell 时给子进程的「起步 PATH」**。
///
/// # 为什么需要（鸡生蛋，2026-11-05 评审指出）
///
/// 探测子进程继承的是**当前进程的 PATH**。而 legion 是 GUI app（从 Finder
/// 或 Dock 启动），拿到的永远是 launchd 给的那份：
///
/// ```text
/// /usr/bin:/bin:/usr/sbin:/sbin
/// ```
///
/// ⚠️ 这不是「用户开一个终端会看到什么」。用户的 `.zshrc` / mise hook 全都不在里面。
pub fn probe_bootstrap_path() -> String {
    let mut parts: Vec<String> = Vec::new();
    for p in ["/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
        parts.push(p.to_string());
    }
    parts.join(":")
}
"#;

async fn call(tool: &EditTool, args: serde_json::Value) -> serde_json::Value {
    let out = tool.call(&args.to_string()).await.expect("call 不该 Err");
    serde_json::from_str(&out).unwrap_or_else(|_| serde_json::json!({ "raw": out }))
}

fn banner(t: &str) {
    println!("\n{}", "=".repeat(72));
    println!("{t}");
    println!("{}", "=".repeat(72));
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let scope = FsScope::new(dir.path());
    let tool = EditTool::new(scope);
    let file = dir.path().join("t.rs");
    std::fs::write(&file, TARGET)?;

    // ═══════════════════════════════════════════════════════
    banner("① 替换一大段中间内容 —— 今天我用 python 干的就是这个");
    // ═══════════════════════════════════════════════════════

    // 用 old 形状：得把整段抄一遍（今天就是这里漂的）
    println!(
        "  old 形状要抄：{} 字节（整段原文）",
        "/// # 为什么需要（鸡生蛋，2026-11-05 评审指出）\n///\n/// 探测子进程继承的是**当前进程的 PATH**。而 legion 是 GUI app（从 Finder\n/// 或 Dock 启动），拿到的永远是 launchd 给的那份：\n///\n/// ```text\n/// /usr/bin:/bin:/usr/sbin:/sbin\n/// ```\n///\n/// ⚠️ 这不是「用户开一个终端会看到什么」。用户的 `.zshrc` / mise hook 全都不在里面。".len()
    );

    let args = serde_json::json!({
        "path": "t.rs",
        "edits": [{
            "between": ["/// # 为什么需要（鸡生蛋，2026-11-05 评审指出）", "pub fn probe_bootstrap_path"],
            "new": "\n/// # 判据（2026-11-05 改过 —— 这条是新的）\n///\n/// 只承诺 L0+L1+L2，L3 是加成不是契约。\n///\n"
        }]
    });
    let args_size = args.to_string().len();
    println!("  between 形状只要：{args_size} 字节（两个短锚点 + 新内容）");
    let out = call(&tool, args).await;
    if out.get("error").is_some() {
        println!("  ❌ 失败：{out}");
    } else {
        println!("  ✅ 成功");
        println!(
            "     删了 {} 字节 / 加了 {} 字节",
            out["status"]["edits"][0]["removed_bytes"], out["status"]["edits"][0]["added_bytes"]
        );
    }
    println!("\n  现在文件长这样（前 20 行）：");
    let after = std::fs::read_to_string(&file)?;
    for (i, l) in after.lines().enumerate().take(20) {
        println!("    {:>2} | {l}", i + 1);
    }

    // ═══════════════════════════════════════════════════════
    banner("② 改一处短词（多处命中）—— 以前只能把 old 写长");
    // ═══════════════════════════════════════════════════════
    println!("  `parts.push(p.to_string());` 这行只出现 1 次，但假设它出现多次——");
    println!("  现在可以只改第 N 处，不用抄上下文。");

    // 先造多次出现
    std::fs::write(&file, "a.push(x);\nb.push(x);\nc.push(x);\n")?;
    let out = call(
        &tool,
        serde_json::json!({
            "path": "t.rs",
            "edits": [{ "old": ".push(x);", "new": ".push(y);", "occurrence": 2 }]
        }),
    )
    .await;
    println!(
        "\n  改第 2 处 → {}",
        if out.get("error").is_none() {
            "✅"
        } else {
            "❌"
        }
    );
    println!("  结果：{:?}", std::fs::read_to_string(&file)?);
    println!("  ⭐ 注意：第 1、3 处**没动** —— 这才是 occurrence 该有的行为");

    // ═══════════════════════════════════════════════════════
    banner("③ 锚点漂了一个字 —— 今天就是这里我换了 python");
    // ═══════════════════════════════════════════════════════
    std::fs::write(
        &file,
        "fn a() {\n    let x = 1;\n    let y = 2;\n    let z = 3;\n}\n",
    )?;

    println!("  我手打 old 时把「let y = 2」打成了「let y = 9」");
    println!("  （今天：similarity 1.0 → 不知道差在哪 → 换 python）\n");

    let out = call(
        &tool,
        serde_json::json!({
            "path": "t.rs",
            "edits": [{
                "old": "fn a() {\n    let x = 1;\n    let y = 9;\n    let z = 3;",
                "new": "fn a() {\n    let x = 1;\n    let y = 2;\n    let z = 4;"
            }]
        }),
    )
    .await;

    let m = &out["first_mismatch"];
    if m.is_null() {
        println!("  ❌ 没给 first_mismatch，我还是要重读文件：{out}");
    } else {
        println!("  ✅ 直接告诉我差在哪：");
        println!(
            "     你给的第 {} 行（文件第 {} 行）",
            m["your_line_index"], m["file_line"]
        );
        println!("     你写的：{}", m["you_wrote"]);
        println!("     文件是：{}", m["file_has"]);
        println!("\n  ⭐ 我照着 file_has 改那一行就行 —— **不用重读文件**");

        // 真的按提示改对（模拟我的行为）
        let fixed = "fn a() {\n    let x = 1;\n    let y = 2;\n    let z = 3;";
        let out2 = call(
            &tool,
            serde_json::json!({
                "path": "t.rs",
                "edits": [{ "old": fixed, "new": "fn a() {\n    let x = 1;\n    let y = 2;\n    let z = 4;" }]
            }),
        )
        .await;
        println!(
            "\n  按提示改第二次 → {}",
            if out2.get("error").is_none() {
                "✅ 成功（一次就改对了）"
            } else {
                "❌"
            }
        );
    }

    // ═══════════════════════════════════════════════════════
    banner("④ 护栏：锚点选错时，它会拦住我");
    // ═══════════════════════════════════════════════════════
    std::fs::write(&file, format!("头\n{}\n尾\n", "x".repeat(9000)))?;
    println!("  我有 9000 字节内容，只想改一小段，但锚点选成了「头」和「尾」");
    let out = call(
        &tool,
        serde_json::json!({
            "path": "t.rs",
            "edits": [{ "between": ["头", "尾"], "new": "小" }]
        }),
    )
    .await;
    if out["error"] == "removes_too_much" {
        println!("  ✅ 拦住了：{}", out["message"]);
        println!("     提示：{}", out["hint"]);
        println!("  ⭐ 这是今天我最需要的——python 切片遇到这种情况会**静默删掉大半个文件**");
    } else {
        println!("  ❌ 没拦住：{out}");
    }

    banner("结论");
    println!("  ① between      —— 不用抄整段，短锚点不会漂");
    println!("  ② occurrence   —— 多处命中不用写长 old");
    println!("  ③ first_mismatch —— 差在哪直接说，不用重读文件");
    println!("  ④ max_removed  —— 锚点选错时有护栏，不是静默删文件");
    println!("\n  ⇒ 这四件事以前我都得换 python。现在不用了。");

    Ok(())
}
