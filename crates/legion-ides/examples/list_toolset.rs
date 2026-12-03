//! 手验：`legion_toolset(scope)` 里到底装了几个工具、spec 长什么样，
//! **以及与 `PlatformToolset` 的声明是否对得上**。
//!
//! 用法：
//!
//! ```bash
//! cargo run -q -p legion-ides --example list_toolset
//! ```
//!
//! ⚠️ 为什么需要它：单测能证明「每个工具自己工作」，但证明不了
//! 「装配链把它们都装进去了」。这条走**真正的装配入口**。
//!
//! ⭐ 2026-10-28（issue #113）起它还会**喊出「有声明没执行体」**——
//! 那个病从 10-16 躺到 10-28 没人发现，就是因为没有这个对账。
//!
//! # ⚠️ 必须是「满配」scope，不能是 `bare`（#274）
//!
//! `legion_mcp` 和记忆三件套是**条件性工具**：没有对应能力就不装
//! （那是故意的 —— 装一个调不通的空壳比不装更糟）。
//!
//! ⇒ 用 `bare` scope 去比「全量声明」，**差集必定是这 4 个，与代码对不对没关系**。
//! 这条断言从装配分岔那天起就是死断言，每次都 panic 报「有声明没执行体」，
//! 把真问题淹掉。
//!
//! 正解跟 `tests/toolset_coverage.rs` 一致：**给一个能力齐备的 scope**，让它真的有执行体。
//!
//! ⚠️ **`full_scope` / `probe_memory` 与 `tests/toolset_coverage.rs` 同源，
//! 改这里必须改那边**（两边若漂移，就变成「example 绿、CI 红」或反之）。

use std::collections::BTreeSet;
use std::path::Path;

use legion_core::PlatformToolset;
use legion_ides::memory_view::LegionMemoryView;
use legion_ides::scope::LegionScope;
use legion_ides::tools::{legion_toolset, ToolDeps};

/// 造一个「满配」的 scope —— agent 身份 + **库** + MCP 能力。
///
/// ⚠️ 与 `tests/toolset_coverage.rs::full_scope` 同源，改一处必须改两处。
///
/// ## ⚠️⚠️ `db` 不能省（2026-12-03）
///
/// 这里曾经是 `LegionScope::bare(home).with_agent(...)` —— **没有库**。
/// 而 `send_msg` / `inbox` / **todo 那 9 条**都是「身份 + 库」齐备才装的
/// 条件性工具 ⇒ 这个 example 比 `tests/toolset_coverage.rs` **少装 12 条**，
/// 却因为两边各有一份 `DEFERRED_PREFIX` 蒙着而看不出来
/// （那句「两边若漂移就一绿一红」的告诫，自己先漂了）。
///
/// ⇒ 内存库、不跑迁移：这里验的是「装配链装没装」，不是「能不能真发信」。
fn full_scope(home: &Path) -> LegionScope {
    use std::sync::{Arc, Mutex};
    let db = Arc::new(legion_core::db::Db::open_in_memory().expect("内存库都开不起来"));
    LegionScope::with_audit(home, db, "__probe__").with_mcp(
        Arc::new(Mutex::new(legion_ides::mcp_registry::McpRegistry::new())),
        Arc::new(Mutex::new(legion_core::McpManager::new())),
        home.join("mcp"),
    )
}

/// 一个**内存**记忆视图 —— 只为让记忆三件套有执行体。
///
/// ⚠️ 用 `InMemoryStore` 而不是真 redb：这条验的是「声明 ↔ 执行体对账」，
/// 不是「记忆能不能存」。碰磁盘会让它变慢、且可能撞锁。
fn probe_memory() -> LegionMemoryView {
    let store: std::sync::Arc<dyn ides_core::gnm::Store> =
        std::sync::Arc::new(ides_core::gnm::InMemoryStore::new());
    LegionMemoryView::new(store)
}

/// 联网搜索的**开关运行时** —— 只为让 `legion-websearch` 有执行体。
///
/// ⚠️ 跟 `tests/toolset_coverage.rs::probe_websearch` 同源。
fn probe_websearch(home: &Path) -> std::sync::Arc<legion_ides::websearch_tool::WebSearchRuntime> {
    std::sync::Arc::new(legion_ides::websearch_tool::WebSearchRuntime::new(
        home,
        Some("__probe__".into()),
    ))
}

/// 同上，调研版（#867）。
fn probe_datapro(home: &Path) -> std::sync::Arc<legion_ides::datapro_tool::DataproRuntime> {
    std::sync::Arc::new(legion_ides::datapro_tool::DataproRuntime::new(
        home,
        Some("__probe__".into()),
    ))
}

fn main() {
    let home = std::env::temp_dir().join(format!("legion-toolset-probe-{}", std::process::id()));
    std::fs::create_dir_all(&home).expect("建临时家");

    let set = legion_toolset(
        ToolDeps::new(full_scope(&home))
            .with_memory(probe_memory())
            // ⚠️ 两个联网工具的开关运行时（缺了它们，这两条永远「有声明没执行体」）
            .with_websearch(probe_websearch(&home))
            .with_datapro(probe_datapro(&home)),
    );

    let specs = set.specs();
    println!("执行体里装了 {} 条工具：", specs.len());
    for s in &specs {
        println!(
            "  · {:<20} description {:>5} 字节  schema {:>5} 字节",
            s.name,
            s.description.len(),
            s.parameters.len()
        );
    }

    println!("\n家 = {}", home.display());
    println!("scope：agent 身份 + 内存库 + MCP 能力 + 内存记忆视图（满配）");

    // ⭐ 关键对账：**声明集 vs 执行集**
    let declared = PlatformToolset::legion_default();
    let declared_names: BTreeSet<&str> = declared.tools().iter().map(|t| t.name.as_str()).collect();
    let exec_names: BTreeSet<&str> = specs.iter().map(|s| s.name.as_str()).collect();

    println!(
        "\n声明 {} 条 / 执行体 {} 条",
        declared_names.len(),
        exec_names.len()
    );

    let missing: Vec<&&str> = declared_names.difference(&exec_names).collect();
    if !missing.is_empty() {
        eprintln!(
            "\n❌ 这些工具**有声明、没执行体** ⇒ agent 看得到说明书、调就报 unknown tool：\n   {missing:?}\n"
        );
    }

    let extra: Vec<&&str> = exec_names.difference(&declared_names).collect();
    if !extra.is_empty() {
        eprintln!("\n❌ 这些工具**装了执行体但没声明**（agent 拿不到说明）：{extra:?}\n");
    }

    // 关键断言：文件系统三件套 + #113 补的两条 + #274 点名的四个条件性工具
    for want in [
        "read",
        "write",
        "bash",
        "legion_show",
        "legion_account",
        // #274：这四个只在「能力齐备」时装 —— 这里点名，防止有人改用 bare 蒙混过关
        "legion_mcp",
        "recall_memory",
        "read_memory",
        "memory_status",
        // 两个联网工具（#855 / #867）也是条件性 —— 同上
        "legion-websearch",
        "legion-datapro",
        // 2026-12-03 阶段三：todo 9 条「有身份 + 有库」才装 —— 同样点名
        "legion_todo_list",
        "legion_todo_my",
        "legion_todo_status",
        "legion_todo_groups",
        "legion_todo_add",
        "legion_todo_update",
        "legion_todo_note",
        "legion_todo_claim",
        "legion_todo_delete",
    ] {
        assert!(
            specs.iter().any(|s| s.name == want),
            "⚠️ 执行体里没有 `{want}` —— 声明有、装配漏了，agent 会看见一个调不动的工具"
        );
    }
    println!("✅ 文件系统三件套 + legion_show/account + 四个条件性工具 + todo 九条都在执行体里");

    assert!(missing.is_empty(), "有声明没执行体的工具，见上");
    assert!(extra.is_empty(), "有执行体没声明的工具，见上");

    println!("\n✅ 对账通过：声明与执行体一致");
}
