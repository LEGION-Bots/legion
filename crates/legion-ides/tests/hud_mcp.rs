//! **HUD 里的 MCP 清单** —— 端到端接线验收（issue #173）。
//!
//! # 这批测试守什么
//!
//! `McpSensor` 自己的行为在 `legion-core::sensing` 的单测里验（假 source，快）。
//! 这里验的是**另一件容易漏的事**：
//!
//! > **`SensingTarget` 带了 `mcp_inventory` ⇒ 那行真的进 system prompt 了吗？**
//!
//! ⚠️ 这正是坑⑦（`with_mount_source` 漏调）的同款：sensor 写好了、单测全绿，
//! 但装配时没人往传感器列表里塞它 ⇒ agent 的 HUD 里永远没有 `mcp:` 行，
//! **而且不报错**。
//!
//! # 为什么必须走 `assemble_*` 而不是直接 new 一个 SensingHook
//!
//! 直接 `SensingHook::new(vec![...])` 验的是「hook 会注入」（零件）。
//! 而这里要验的是「**装的人把线接上了**」（装配）。
//!
//! 判据（坑⑦ 的原话）：**零件绿 ≠ 装配通。**

use std::sync::{Arc, Mutex};

use ides_core::hook::Stage;
use ides_core::{FakeLlm, TurnCtx};
use legion_core::sensing::{McpEntry, McpInventorySource, McpState, MemoryActiveAgent};
use legion_core::McpManager;
use legion_ides::assembly::SensingTarget;
use legion_ides::mcp_inventory::RegistryInventory;
use legion_ides::mcp_registry::McpRegistry;
use legion_ides::{assemble_agent_with_refresh, open_memory_in_ram};

fn tmp_ws() -> std::path::PathBuf {
    let d = std::env::temp_dir().join("legion-test-hud-mcp");
    std::fs::create_dir_all(&d).ok();
    d
}

fn fake_llm() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![]))
}

/// 固定清单的假 source（不碰真 registry，只验接线）。
struct FixedInventory {
    entries: Vec<McpEntry>,
}

impl McpInventorySource for FixedInventory {
    fn inventory(&self, _agent_id: &str) -> Vec<McpEntry> {
        self.entries.clone()
    }
}

/// 造一个 agent，把它 TurnStart 的 hook 全跑一遍，返回最终的 system prompt。
async fn system_prompt_with(inventory: Option<Arc<dyn McpInventorySource>>) -> String {
    let memory = open_memory_in_ram(fake_llm());
    let assembled = assemble_agent_with_refresh(
        fake_llm(),
        "BASE",
        memory,
        Arc::new(ides_core::event::NullSink),
        tmp_ws(),
        None, // 不落盘
        // ⭐ 这里就是被测的东西：SensingTarget 带着 mcp_inventory
        Some(SensingTarget {
            agent_id: "t1".to_string(),
            active_agent: Arc::new(MemoryActiveAgent::new()),
            mcp_inventory: inventory,
        }),
        None, // 没工作台
        None, // 不装 turn 开始刷新的 hook
    );

    let mut ctx = TurnCtx::new(1, "q", "BASE");
    assembled
        .agent
        .hooks()
        .at(Stage::TurnStart, &mut ctx)
        .await
        .expect("TurnStart hook 不该失败");
    ctx.system_prompt().to_string()
}

/// ⭐⭐ **主验收**：给了 mcp_inventory ⇒ `mcp:` 那行真的进 system prompt。
#[tokio::test]
async fn mcp_inventory_reaches_system_prompt() {
    let sp = system_prompt_with(Some(Arc::new(FixedInventory {
        entries: vec![
            McpEntry {
                id: "stopwatch".to_string(),
                state: McpState::Ready { tools: 3 },
            },
            McpEntry {
                id: "github".to_string(),
                state: McpState::Failed {
                    why: "connection refused".to_string(),
                },
            },
        ],
    })))
    .await;

    assert!(
        sp.contains("mcp: stopwatch (ready, 3 tools), github (failed: connection refused)"),
        "MCP 清单没进 system prompt —— 装配线断了。实际：\n{sp}"
    );
}

/// ⚠️ **负向**：`mcp_inventory = None` ⇒ 没有 `mcp:` 行（也不许崩）。
///
/// 这条同时证明了上一条**不是恒真** —— 如果 sensor 无条件产出，
/// 这条会红。
#[tokio::test]
async fn no_inventory_means_no_mcp_line() {
    let sp = system_prompt_with(None).await;
    assert!(
        !sp.contains("mcp:"),
        "没给 inventory 却出现了 mcp 行，实际：\n{sp}"
    );
    // ⚠️ 但其它感知照常（不能因为一个 sensor 缺席就整块空掉）
    assert!(
        sp.contains("platform:"),
        "其它 sensor 不该被带坏，实际：\n{sp}"
    );
}

/// ⭐ 真注册表 + 真 manager：**「注册了但没起」必须报 `stopped`**。
///
/// ⚠️ 这条不能用假 source 代劳 —— 它验的是
/// `McpRegistry` / `McpManager` / `McpState` 三者的**形状真对得上**。
#[tokio::test]
async fn registered_but_not_started_shows_stopped() {
    let mut registry = McpRegistry::new();
    registry.attach("t1", "stopwatch");
    let registry = Arc::new(Mutex::new(registry));
    let manager = Arc::new(Mutex::new(McpManager::new()));

    let inventory: Arc<dyn McpInventorySource> = Arc::new(RegistryInventory { registry, manager });

    let sp = system_prompt_with(Some(inventory)).await;
    assert!(
        sp.contains("mcp: stopwatch (stopped)"),
        "注册了但没起 ⇒ stopped。实际：\n{sp}"
    );
}

/// ⚠️ 别的 agent 的 MCP 不该出现在我的 HUD 里（跨房间泄漏）。
///
/// ## ⚠️⚠️ 这条测试的**前提必须先钉住**
///
/// 2026-11-03 负向验证时实测到：**第一版写法在「装配线断了」时也是绿的** ——
/// 因为漏接线 ⇒ HUD 里压根没有 `mcp:` 行 ⇒ 「不含 t2-only-server」自然成立。
///
/// ⇒ 判据：**「不许出现 X」的断言，必须先把「该出现的 Y」钉住。**
/// 所以这里给 t1 自己也挂一个 server：有 `t1-own` 出现，才证明得了
/// `t2-only` 不出现是有意义的。
#[tokio::test]
async fn other_agents_mcp_does_not_leak() {
    let mut registry = McpRegistry::new();
    registry.attach("t1", "t1-own-server");
    registry.attach("t2", "t2-only-server");
    let inventory: Arc<dyn McpInventorySource> = Arc::new(RegistryInventory {
        registry: Arc::new(Mutex::new(registry)),
        manager: Arc::new(Mutex::new(McpManager::new())),
    });

    // system_prompt_with 造的 agent id 是 "t1"
    let sp = system_prompt_with(Some(inventory)).await;

    // ① 前提：自己那份必须在（否则下面那条断言没有验证力）
    assert!(
        sp.contains("t1-own-server"),
        "t1 自己的 server 没出现 —— 前提没成立，后面的「不泄漏」证明不了任何事。实际：\n{sp}"
    );
    // ② 结论：别人的不许在
    assert!(
        !sp.contains("t2-only-server"),
        "t1 的 HUD 里出现了 t2 的 server —— 跨 agent 泄漏。实际：\n{sp}"
    );
}
