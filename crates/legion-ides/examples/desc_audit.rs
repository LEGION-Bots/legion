//! **desc 现状 dump + 200 字闸门的可行性测算**（#718 的质量门）。
//!
//! ```bash
//! cargo run -q -p legion-ides --example desc_audit -- <输出文件>
//! ```
//!
//! ## 它回答一个问题
//!
//! 「把总上限从 1000 字砍到 200 字，会丢掉什么？」
//!
//! 砍之前必须先知道答案，否则就是**为了过门而删真话**。
//! 这个探针把每条 desc 拆成三类行，分别计数：
//!
//! | 类别 | 例子 | 该去哪 |
//! |---|---|---|
//! | **参数清单** | `· url —— 必填。要带 scheme` | `input_schema` |
//! | **异常预告** | `⚠️ 找不到元素 ⇒ 明确报错` | toolresult hint |
//! | **决策信息** | `⭐ 需要某个能力就直接 attach，别绕道 bash` | **留在 desc** |
//!
//! ⚠️ 分类是**启发式**，只用于测算，**不当闸门**。
//! 真正的闸门判据在 `tests/toolset_desc_rules.rs`（要能机械可判、且不误判）。

use std::path::Path;
use std::sync::Arc;

use legion_ides::memory_view::LegionMemoryView;
use legion_ides::scope::LegionScope;
use legion_ides::tools::{legion_toolset, ToolDeps};

fn main() {
    // ⚠️ **必须跑在大栈线程里**：debug build 下 `McpCost::probe` 里的
    // tiktoken BPE 构造 + serde_json 递归会**爆栈**（#718 里 ade 踩过，
    // 2026-11-20 我重新踩了一次）。release 不会，但探针通常跑在 debug。
    let h = std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(run)
        .expect("起线程");
    h.join().expect("probe 线程 panic");
}

fn run() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "desc-audit.txt".into());
    let home = std::env::temp_dir().join(format!("legion-desc-audit-{}", std::process::id()));
    std::fs::create_dir_all(&home).expect("建临时家");

    let set = legion_toolset(ToolDeps::new(full_scope(&home)).with_memory(probe_memory()));
    let mut specs = set.specs();
    specs.sort_by(|a, b| {
        b.description
            .chars()
            .count()
            .cmp(&a.description.chars().count())
    });

    let mut buf = String::new();
    let mut total_chars = 0usize;

    for s in &specs {
        let d = &s.description;
        let n = d.chars().count();
        total_chars += n;

        // 参数名集合 —— 从 schema 里拿（这是「参数说明」的对照物）
        let params: Vec<String> = serde_json::from_str::<serde_json::Value>(&s.parameters)
            .ok()
            .and_then(|v| {
                v.get("properties")
                    .and_then(|p| p.as_object())
                    .map(|o| o.keys().cloned().collect())
            })
            .unwrap_or_default();

        let mut listed_rows = 0usize;
        let mut warn_rows = 0usize;

        buf.push_str(&format!(
            "\n{}\n{:<20} {} 字 | 参数 {} 个: {}\n{}\n",
            "═".repeat(78),
            s.name,
            n,
            params.len(),
            params.join(", "),
            "─".repeat(78)
        ));

        for line in d.lines() {
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            // 启发式分类（只用于测算）
            let mentions_param = params.iter().any(|p| {
                // 参数名作为「整词」出现：前后不是 ASCII 字母数字
                let mut from = 0;
                while let Some(i) = t[from..].find(p.as_str()) {
                    let abs = from + i;
                    let before_ok = abs == 0
                        || !t[..abs]
                            .chars()
                            .last()
                            .map(|c| c.is_ascii_alphanumeric() || c == '_')
                            .unwrap_or(false);
                    let after = abs + p.len();
                    let after_ok = after >= t.len()
                        || !t[after..]
                            .chars()
                            .next()
                            .map(|c| c.is_ascii_alphanumeric() || c == '_')
                            .unwrap_or(false);
                    if before_ok && after_ok {
                        return true;
                    }
                    from = abs + p.len();
                }
                false
            });
            // 「清单形状」：`·`/`-` 开头，或参数名后紧跟分隔符
            let bullet = t.starts_with('·') || t.starts_with("- ") || t.starts_with("* ");
            let param_then_sep = params.iter().any(|p| {
                t.contains(&format!("{p} ——"))
                    || t.contains(&format!("{p}——"))
                    || t.contains(&format!("{p}："))
                    || t.contains(&format!("{p}: "))
            });
            let tag = if bullet && mentions_param && (param_then_sep || t.contains(" ⇒ ")) {
                listed_rows += 1;
                "【参数清单】"
            } else if t.contains("⇒")
                || t.contains("会报错")
                || t.contains("报错")
                || t.contains("失败")
            {
                warn_rows += 1;
                "【异常预告】"
            } else {
                "          "
            };
            buf.push_str(&format!("{tag} {t}\n"));
        }
        buf.push_str(&format!(
            "  ── 计数：参数清单 {listed_rows} 行 / 异常预告 {warn_rows} 行\n"
        ));
    }

    buf.push_str(&format!(
        "\n{}\n合计 {} 条 / {} 字（200 字闸门 = 上限 {} 字，差 {}）\n{}\n",
        "═".repeat(78),
        specs.len(),
        total_chars,
        specs.len() * 200,
        total_chars as i64 - (specs.len() * 200) as i64,
        "═".repeat(78)
    ));

    // ⭐ token 用**生产同一把尺子**（McpCost::probe）—— 字符数不等于 token 数，
    //    PR 里要报的是后者。两把尺子会让两个数不可比（#718 的判据）。
    let descs: Vec<legion_core::ToolDescriptor> = specs
        .iter()
        .map(|s| legion_core::ToolDescriptor {
            name: s.name.clone(),
            description: Some(s.description.clone()),
            input_schema: serde_json::from_str(&s.parameters).ok(),
            ui_resource: None,
            icons: vec![],
            visibility: None,
            entrypoints: None,
        })
        .collect();
    let cost = legion_core::McpCost::probe(&descs);
    let (name_t, desc_t, schema_t, overhead) = cost.breakdown();
    let summary = format!(
        "\ntoken（cl100k，wire 形状）：合计 {} = desc {} / schema {} / name {} / 结构 {}\n",
        cost.tools_tokens_est, desc_t, schema_t, name_t, overhead
    );
    buf.push_str(&summary);
    std::fs::write(Path::new(&out), &buf).expect("写文件");
    println!("{total_chars} 字 / {} 条", specs.len());
    print!("{summary}");
}

fn full_scope(home: &Path) -> LegionScope {
    use std::sync::Mutex;
    LegionScope::bare(home).with_agent("__probe__").with_mcp(
        Arc::new(Mutex::new(legion_ides::mcp_registry::McpRegistry::new())),
        Arc::new(Mutex::new(legion_core::McpManager::new())),
        home.join("mcp"),
    )
}

fn probe_memory() -> LegionMemoryView {
    let store: Arc<dyn ides_core::gnm::Store> = Arc::new(ides_core::gnm::InMemoryStore::new());
    LegionMemoryView::new(store)
}
