//! **声明 ↔ 执行体 的对账** —— 守住 issue #105 / #113 那个病。
//!
//! # 这个病长什么样
//!
//! `PlatformToolset` 里有声明（名字 + description + schema），
//! 但 `legion_toolset()` 里没 `set.add` ⇒ **agent 看得到说明书、调就失败**
//! （`unknown tool`）。
//!
//! ⚠️ **它特别难发现**，因为：
//!
//! | 检法 | 能不能发现 |
//! |---|---|
//! | 编译 | ❌ 两处都在，都能编过 |
//! | 单测每个工具 | ❌ 每个执行体自己工作良好 |
//! | 前端工具列表 | ❌ 列表读的是**声明**，`legion_account` 会正常显示 |
//! | ⭐ **只有「声明集 vs 执行集」对账** | ✅ |
//!
//! ⇒ 所以这条测试不是「再多一条覆盖率」，它是**唯一能挡住这个病的形状**。
//! 历史依据：`legion_account` / `legion_show` 从 2026-10-16 声明到 10-28
//! 一直没执行体，中间过了一打 PR、全绿。
//!
//! # ⚠️ 豁免清单为什么存在，以及它为什么必须小
//!
//! todo 那 9 条是**煊明确定的「暂不接入」**（`docs/business.md`：
//! 搞定聊天和基础工具之前不接 todo），不是漏了。
//!
//! 所以豁免用**前缀**而不是白名单文件：`legion_todo_` 一处写清，
//! 数量单独钉死一条测试 —— **豁免膨胀会被立刻发现**
//! （偷偷加「声明了不实现」= 悄悄给 agent 装一个假工具）。

use std::collections::BTreeSet;

use legion_core::PlatformToolset;
use legion_ides::scope::LegionScope;
use legion_ides::tools::{legion_toolset, ToolDeps};

/// 明确「声明了但暂不实现」的前缀。
///
/// ⚠️ 这里**只准放煊拍板过的东西**，不是「TODO 列表」。
/// 一个工具如果没打算实现，就不该有声明 —— 那才是正确的做法。
const DEFERRED_PREFIX: &str = "legion_todo_";

/// 已知豁免的**确切条数**（变多了 = 有人偷偷加声明）。
const DEFERRED_COUNT: usize = 9;

fn declared() -> BTreeSet<String> {
    PlatformToolset::legion_default()
        .tools()
        .iter()
        .map(|t| t.name.clone())
        .collect()
}

/// ⭐ 造一个「满配」的 scope —— **带上 MCP 能力**。
///
/// ## ⚠️ 为什么不能只用 `bare`
///
/// `legion_mcp`（#175）是**条件性工具**：它要 registry + manager + dir
/// 才装得上（没有这三样，装一个调不通的空壳比不装更糟）。
///
/// 用 bare scope 验「声明都有执行体」的话，它必然缺 —— 然后就会有人想把它
/// 加进 `DEFERRED_PREFIX` 蒙过去。**那是掩盖，不是解决。**
///
/// 正解：**给一个能力齐备的 scope**，让它真的有执行体。
/// 条件性本身另有一条测试（`legion_mcp_needs_mcp_access`）专门验。
fn full_scope(home: &std::path::Path) -> LegionScope {
    use std::sync::{Arc, Mutex};
    LegionScope::bare(home).with_agent("__probe__").with_mcp(
        Arc::new(Mutex::new(legion_ides::mcp_registry::McpRegistry::new())),
        Arc::new(Mutex::new(legion_core::McpManager::new())),
        home.join("mcp"),
    )
}

/// 一个**内存**记忆视图 —— 只为让记忆三件套有执行体。
///
/// ⚠️ 用 `InMemoryStore` 而不是真 redb：这条测试验的是「声明 ↔ 执行体对账」，
/// 不是「记忆能不能存」。碰磁盘会让它变慢、且在 CI 上可能撞锁。
fn probe_memory() -> legion_ides::memory_view::LegionMemoryView {
    let store: std::sync::Arc<dyn ides_core::gnm::Store> =
        std::sync::Arc::new(ides_core::gnm::InMemoryStore::new());
    legion_ides::memory_view::LegionMemoryView::new(store)
}

fn executors() -> BTreeSet<String> {
    let home = std::env::temp_dir().join("legion-toolset-coverage-probe");
    std::fs::create_dir_all(&home).expect("建临时家");
    legion_toolset(ToolDeps::new(full_scope(&home)).with_memory(probe_memory()))
        .specs()
        .iter()
        .map(|s| s.name.clone())
        .collect()
}

/// ⭐⭐ `legion_mcp` 是**条件性工具**：没有 MCP 能力就不装。
///
/// ## 为什么这条测试重要
///
/// 它同时钉住两件事：
///
/// | 环境 | 期望 | 不做会怎样 |
/// |---|---|---|
/// | `bare`（没 MCP 能力） | **不装** | 装一个一调就报错的空壳 —— agent 会一直试 |
/// | 有 MCP 能力 | **装**（且声明对得上） | agent 不知道自己能装 MCP |
///
/// ⚠️ 光验「有就装」不够 —— 那不能证明「没有就不装」。
/// 而「装了个空壳」恰恰是最坏的一种：**它看起来能用**。
#[test]
fn legion_mcp_needs_mcp_access() {
    let home = std::env::temp_dir().join("legion-toolset-coverage-mcp-cond");
    std::fs::create_dir_all(&home).expect("建临时家");

    let bare: BTreeSet<String> = legion_toolset(ToolDeps::new(LegionScope::bare(&home)))
        .specs()
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert!(
        !bare.contains("legion_mcp"),
        "没有 MCP 能力时**不该**装 legion_mcp —— \
         装一个调不通的空壳会让 agent 反复试错"
    );

    let full: BTreeSet<String> = legion_toolset(ToolDeps::new(full_scope(&home)))
        .specs()
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert!(
        full.contains("legion_mcp"),
        "有 MCP 能力时**必须**装 legion_mcp —— 否则 agent 装不了 MCP"
    );
}

/// ⭐⭐ 记忆三件套是**条件性工具**：没接记忆就不装。
///
/// ## 为什么这条重要
///
/// | 环境 | 期望 | 不做会怎样 |
/// |---|---|---|
/// | 没接记忆（测试 / 探针） | **不装** | 装了之后 agent 一调就得到「记忆库还是空的」—— 那不是诚实，是**假象**（它以为有记忆体，其实这个环境根本没有） |
/// | 接了记忆 | **装**（且声明对得上） | agent 不知道自己能查记忆 |
///
/// ⚠️ 光验「有就装」不够 —— 那不能证明「没有就不装」。而「装了个空壳」
/// 恰恰是最坏的一种：**它看起来能用**。
#[test]
fn memory_tools_need_memory_access() {
    let home = std::env::temp_dir().join("legion-toolset-coverage-memory-cond");
    std::fs::create_dir_all(&home).expect("建临时家");

    let names = |deps: ToolDeps| -> BTreeSet<String> {
        legion_toolset(deps)
            .specs()
            .iter()
            .map(|s| s.name.clone())
            .collect()
    };

    // 没接记忆 → 三个都不装
    let bare = names(ToolDeps::new(full_scope(&home)));
    for want in ["recall_memory", "read_memory", "memory_status"] {
        assert!(
            !bare.contains(want),
            "没接记忆时**不该**装 `{want}` —— 装一个只会说「记忆库还是空的」的\n\
             空壳，会让 agent 以为自己有记忆体"
        );
    }

    // 接了记忆 → 三个都在
    let with_mem = names(ToolDeps::new(full_scope(&home)).with_memory(probe_memory()));
    for want in ["recall_memory", "read_memory", "memory_status"] {
        assert!(
            with_mem.contains(want),
            "接了记忆时**必须**装 `{want}` —— 否则 agent 不知道自己能查记忆"
        );
    }
}

/// ⭐⭐ 核心：**每一条声明都必须有执行体**，除非在豁免前缀里。
#[test]
fn every_declared_tool_has_an_executor() {
    let declared = declared();
    let executors = executors();

    let unimplemented: Vec<&String> = declared
        .difference(&executors)
        .filter(|n| !n.starts_with(DEFERRED_PREFIX))
        .collect();

    assert!(
        unimplemented.is_empty(),
        "\n⚠️ 这些工具**有声明、没执行体** ⇒ agent 看得到说明书、调就报 unknown tool：\n\
         {unimplemented:#?}\n\
         \n\
         修法：在 `crates/legion-ides/src/tools.rs::legion_toolset()` 里补一条 `set.add(...)`，\n\
         或者（如果确实不打算实现）把**声明**删掉。\n\
         ⚠️ **不要**把名字加进 DEFERRED_PREFIX 蒙过去。\n"
    );
}

/// ⭐ 反向：**装了但没声明** 更坏（agent 不知道它存在，它却在占位）。
#[test]
fn every_executor_has_a_declaration() {
    let declared = declared();
    let executors = executors();

    let undeclared: Vec<&String> = executors.difference(&declared).collect();
    assert!(
        undeclared.is_empty(),
        "\n⚠️ 这些工具装了执行体、但 `PlatformToolset` 里没有声明：\n{undeclared:#?}\n\
         ⇒ agent 拿不到说明（`platform_spec` 会 panic），等于装了个不能用也不敢用的工具。\n"
    );
}

/// ⚠️ 豁免清单**不许悄悄膨胀**。
///
/// 这条测试的用意：将来有人想「先声明、回头实现」，会被这里拦下来问一句
/// 「这条进 DEFERRED_COUNT 了吗？进的理由是什么？」——
/// **让「假装有这个工具」成为一个需要显式确认的动作**。
#[test]
fn deferred_list_does_not_grow_silently() {
    let declared = declared();
    let executors = executors();

    let deferred: Vec<&String> = declared
        .difference(&executors)
        .filter(|n| n.starts_with(DEFERRED_PREFIX))
        .collect();

    assert_eq!(
        deferred.len(),
        DEFERRED_COUNT,
        "豁免条数变了（{DEFERRED_COUNT} → {}）。\n\
         ⚠️ 变少是好事：改小 DEFERRED_COUNT 钉住它。\n\
         ⚠️ 变多要问煊 —— 多出来的是哪一条、为什么先声明不实现。\n\
         当前豁免：{deferred:#?}",
        deferred.len()
    );
}

/// `legion_show` / `legion_account` 必须在执行体里 —— 这两条是本 issue 补的。
///
/// 上面那几条测试验的是「集合关系」，这条验的是**具体名字**：
/// 万一有人把两条声明一起删了，集合关系反而「一致」（都少了），
/// 但功能没了。**两条一起删是合法的一致状态，所以需要点名。**
#[test]
fn the_two_tools_this_issue_was_about_are_executable() {
    let executors = executors();
    for want in ["legion_show", "legion_account"] {
        assert!(
            executors.contains(want),
            "⚠️ `{want}` 不在执行体里 —— 它就是这个 issue 要补的东西，别又退回纯声明状态"
        );
    }
}
