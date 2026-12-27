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
use legion_core::domain::mcp::{McpServerConfig, McpTransport};
use legion_core::sensing::{
    McpEntry, McpInventorySource, McpState, MemoryActiveAgent, MemoryUserPresence,
};
use legion_core::McpManager;
mod common;

use common::agent_for_test;
use legion_ides::assembly::SensingTarget;
use legion_ides::mcp_inventory::RegistryInventory;
use legion_ides::mcp_registry::McpRegistry;
use legion_ides::open_memory_in_ram;

/// 测试用的「家」—— **每个测试一份**（#697），跑完自动删。
fn tmp_ws() -> std::path::PathBuf {
    common::temp_home("legion-hud-mcp-ws-")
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

/// 造一个 agent，把它 TurnStart 的 hook 全跑一遍，返回**渲染后的完整对话文本**。
///
/// ## ⚠️ 为什么不是 `ctx.system_prompt()`（ides-core#63 / 2026-11-19）
///
/// 改之前 mcp/等级这些行在 **system prompt** 里，看 `system_prompt()` 就够了。
///
/// 现在 `SensingHook` 走 `push_tail`，感知块（含 `mcp manager:` 那行）
/// **搬到了 tail** —— 它由 `for_request()` 在发请求时拼进去。
///
/// ⇒ 盯 `system_prompt()` 会**漏掉整条 tail**，看到的永远是没有感知的视图。
/// 「agent 看得到吗」这个问题的答案在 `for_request()`，不在 `system_prompt()`。
async fn system_prompt_with(inventory: Option<Arc<dyn McpInventorySource>>) -> String {
    let memory = open_memory_in_ram(fake_llm());
    let assembled = agent_for_test(fake_llm(), "BASE", memory, tmp_ws())
        .sensing(SensingTarget {
            agent_id: "t1".to_string(),
            active_agent: Arc::new(MemoryActiveAgent::new()),
            todo_source: None,
            board_source: None,
            // #155：这些测试不测在场感知 ⇒ 内存实现（默认 Unknown，不注入）
            user_presence: Arc::new(MemoryUserPresence::new()),
            mcp_inventory: inventory,
            // #354：这个测试不测同事感知 ⇒ 两个都留空
            // （`AgentInfoSensor` 在 roster=None 时根本不装）
            agent_roster: None,
            agent_activity: None,
            // #528：这个测试也不测等级 ⇒ 留空
            agent_memory: None,
            // #765：这个测试也不测 skills 清单 ⇒ 留空
            skill_shelf: None,
            // #859：也不测语言 ⇒ 留空
            preferences_root: None,
            workbench_context: None,
        })
        .build();

    let mut ctx = TurnCtx::new(1, "q", "BASE");
    assembled
        .agent
        .hooks()
        .at(Stage::TurnStart, &mut ctx)
        .await
        .expect("TurnStart hook 不该失败");
    // ⭐ system + tail 全拼起来（理由见函数文档）
    ctx.for_request()
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// ⭐⭐ **主验收**：给了 mcp_inventory ⇒ `mcp manager:` 那行真的进 system prompt。
#[tokio::test]
async fn mcp_inventory_reaches_system_prompt() {
    let sp = system_prompt_with(Some(Arc::new(FixedInventory {
        entries: vec![
            McpEntry {
                description: None,
                title: None,
                id: "stopwatch".to_string(),
                state: McpState::Ready { tools: 3 },
                attached: 3,
                owner: None,
                tools: vec![],
            },
            McpEntry {
                description: None,
                title: None,
                id: "github".to_string(),
                state: McpState::Failed {
                    why: "connection refused".to_string(),
                    auth: None,
                },
                attached: 0,
                owner: None,
                tools: vec![],
            },
        ],
    })))
    .await;

    assert!(
        sp.contains("mcp manager:"),
        "MCP 清单没进 system prompt —— 装配线断了。实际：\n{sp}"
    );
    assert!(
        sp.contains("- stopwatch (3 tools, 3 attach)"),
        "挂了的 server 没带上工具数和 attach 计数。实际：\n{sp}"
    );
    // ⭐ 核心：没挂的那个必须单独读得出来
    assert!(
        sp.contains("- github (failed: connection refused)"),
        "failed 的原因没进 prompt。实际：\n{sp}"
    );
}

/// ⚠️ **负向**：`mcp_inventory = None` ⇒ 没有 `mcp:` 行（也不许崩）。
///
/// 这条同时证明了上一条**不是恒真** —— 如果 sensor 无条件产出，
/// 这条会红。
/// ⚠️ 断言用 `mcp manager` **不是** `mcp:` —— key 现在是两词了，
/// 拿旧的 `mcp:` 去断言会永远成立（**假绿**：改动后这行已经不含 `mcp:`）。
#[tokio::test]
async fn no_inventory_means_no_mcp_line() {
    let sp = system_prompt_with(None).await;
    assert!(
        !sp.contains("mcp manager"),
        "没给 inventory 却出现了 mcp 行，实际：\n{sp}"
    );
    // ⚠️ 但其它感知照常（不能因为一个 sensor 缺席就整块空掉）
    assert!(
        sp.contains("platform:"),
        "其它 sensor 不该被带坏，实际：\n{sp}"
    );
}

/// ⭐ 真注册表 + 真 manager：注册了但没起 ⇒ **只报 `0 attach`，不报任何状态**。
///
/// ⚠️ 这条不能用假 source 代劳 —— 它验的是
/// `McpRegistry` / `McpManager` / `McpState` 三者的**形状真对得上**。
/// ⚠️ 清单现在从 **manager**（全部注册）来，所以这里必须真 `register` 一个 ——
/// 只 attach 不 register，HUD 里什么也不会出现（而那是**对的**：
/// 注册表说“我挂了”，manager 说“压根没这个 server”，以 manager 为准）。
#[tokio::test]
async fn registered_but_not_started_reports_no_state() {
    let mut registry = McpRegistry::new();
    registry.attach(
        "t1",
        "stopwatch",
        legion_core::domain::mcp::ToolFilter::default(),
    );
    let registry = Arc::new(Mutex::new(registry));

    let mut manager = McpManager::new();
    manager
        .register(McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            tools_filter: Default::default(),
            enabled: true,
            id: "stopwatch".to_string(),
            name: "秒表".to_string(),
            transport: McpTransport::Http {
                url: "http://127.0.0.1:1/mcp".to_string(),
                headers: vec![],
            },
        })
        .expect("register 不该失败");
    let manager = Arc::new(Mutex::new(manager));

    let inventory: Arc<dyn McpInventorySource> = Arc::new(RegistryInventory { registry, manager });

    let sp = system_prompt_with(Some(inventory)).await;
    // ⭐ 核心：能看见、能 attach、**不报任何状态**
    assert!(
        sp.contains("- stopwatch (0 attach)"),
        "注册了但没起 ⇒ 只报 0 attach。实际：\n{sp}"
    );
    for forbidden in ["ready", "stopped", "suspended", "running"] {
        assert!(
            !sp.contains(forbidden),
            "HUD 里出现了状态词「{forbidden}」—— 状态是 manager 的事，不是 agent 的。实际：\n{sp}"
        );
    }
}

/// ⚠️ **别的 agent 的 attach 不许泄漏到我的 HUD 里**。
///
/// ## ⚠️⚠️ 语义在 2026-11-09 变了一次（煊的 HUD 格式改定）
///
/// 以前：HUD = 「我挂了哪些」⇒ 别的 agent 的 server **根本不出现**。
/// 现在：HUD = 「有哪些 + 我挂了几个」⇒ server 本身是 **legion 的共享资源**，
/// 哪个 agent 都能看到、都能 attach。
///
/// ⇒ 真正的不变量从「t2 的 server 不出现」变成
/// **「t2 的 attach 计数不出现」**（t1 看到的必须是 `0 attach`）。
///
/// 这不是放宽要求 —— **旧断言在新模型下是错的**：它会把
/// 「我能不能发现这个 server」也一起禁掉，而那正是 `0 attach` 要解决的问题。
///
/// ## ⚠️ 前提必须先钉住
///
/// 2026-11-03 负向验证时实测到：**第一版写法在「装配线断了」时也是绿的** ——
/// 因为漏接线 ⇒ HUD 里压根没有 `mcp` 行 ⇒ 「不含 t2-only-server」自然成立。
///
/// ⇒ 判据：**「不许出现 X」的断言，必须先把「该出现的 Y」钉住。**
#[tokio::test]
async fn other_agents_attachment_does_not_leak() {
    let mut registry = McpRegistry::new();
    registry.attach(
        "t1",
        "t1-own-server",
        legion_core::domain::mcp::ToolFilter::default(),
    );
    registry.attach(
        "t2",
        "t2-only-server",
        legion_core::domain::mcp::ToolFilter::default(),
    );

    let mut manager = McpManager::new();
    for id in ["t1-own-server", "t2-only-server"] {
        manager
            .register(McpServerConfig {
                icon: None,
                dgc_credential: false,

                owner: None,
                tools_filter: Default::default(),
                enabled: true,
                id: id.to_string(),
                name: id.to_string(),
                transport: McpTransport::Http {
                    url: "http://127.0.0.1:1/mcp".to_string(),
                    headers: vec![],
                },
            })
            .expect("register 不该失败");
    }

    let inventory: Arc<dyn McpInventorySource> = Arc::new(RegistryInventory {
        registry: Arc::new(Mutex::new(registry)),
        manager: Arc::new(Mutex::new(manager)),
    });

    // system_prompt_with 造的 agent id 是 "t1"
    let sp = system_prompt_with(Some(inventory)).await;

    // ① 前提：两边都得出现（否则下面的断言没有验证力）
    assert!(
        sp.contains("t1-own-server"),
        "t1 自己的 server 没出现 —— 前提没成立，后面的断言证明不了任何事。实际：\n{sp}"
    );
    assert!(
        sp.contains("t2-only-server"),
        "t2 的 server 应该出现（共享资源），否则「0 attach」这条没意义。实际：\n{sp}"
    );

    // ② 结论：两条都是 0 attach（没起，也没挂给 t1）——
    //    t2 把它挂上了，**但这个事实不该以任何形式出现在 t1 的计数里**
    assert!(
        !sp.contains("4 attach") && !sp.contains("1 attach"),
        "出现了非 0 的 attach 计数 —— t2 的挂载泄漏到 t1 的 HUD 了。实际：\n{sp}"
    );
}
