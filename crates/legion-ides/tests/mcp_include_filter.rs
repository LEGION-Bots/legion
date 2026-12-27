//! **agent 域 `include` 过滤的真实口径**（#497）。
//!
//! # 这批测试守什么
//!
//! `#471` 把 `include` 参数暴露出来之后，真机上撞到一个更深的 bug：
//!
//! ```text
//! attach include="get_me"  ⇒  tool_count: 1, installed_tools: []
//! ```
//!
//! 根因：`workbench_refresh` 那层过滤用的是 `WorkbenchTool::spec().name`
//! （带 `mcp_<server>__` 前缀），而 agent 传的 / `list` 报的 / capability 里存的
//! 全是**原始名**。`glob_match("get_me", "mcp_t1.gitea__get_me")` ⇒ false ⇒ 全挡掉。
//!
//! # ⚠️ 为什么 #471 的测试没抓到
//!
//! 那批测试**没接 `mount_now`**，所以 `installed_tools` 永远是 `[]`，
//! 只断言了 `tool_count` —— **验的是自己算的数，不是 agent 真拿到的东西**。
//!
//! 这里补上的正是那条：**走真实的 `build_tools`，数真装进去了几个。**

use std::sync::{Arc, Mutex};

use ides_core::tool::Tool;
use legion_core::domain::mcp::{McpServerConfig, McpTransport, ToolFilter};
use legion_core::WorkbenchCaller;
use legion_ides::mcp_registry::McpRegistry;
use legion_ides::workbench_refresh::{ManagerMountSource, MountSource};

/// 一个不会真被调用的 caller —— 这批测试只关心「装了哪些」，不关心调用。
struct NoopCaller;

impl WorkbenchCaller for NoopCaller {
    fn call_tool(
        &self,
        _server: &str,
        _tool: &str,
        _args: serde_json::Value,
    ) -> Result<serde_json::Value, legion_core::domain::mcp::McpError> {
        Ok(serde_json::json!({"ok": true}))
    }
}

/// 起一个真的夹具 server（python3 + `legion-core/tests/fixtures/probe_mcp_server.py`），
/// 返回它的**全量**工具名。
///
/// ⚠️ 不硬编码工具名：判据要引用被测系统，不是引用我记忆里的名字。
/// ⚠️ 内置 MCP App 已于 2026-12-19 废弃 —— 测试夹具走真 stdio 子进程。
fn probe_manager(id: &str) -> (Arc<Mutex<legion_core::McpManager>>, Vec<String>) {
    let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../legion-core/tests/fixtures/probe_mcp_server.py");
    let manager = Arc::new(Mutex::new(legion_core::McpManager::new()));
    manager
        .lock()
        .unwrap()
        .register(McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: Some("t1".to_string()),
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: ToolFilter::default(),
            transport: McpTransport::Stdio {
                command: "python3".to_string(),
                args: vec![script.to_string_lossy().to_string()],
                env: vec![],
            },
        })
        .unwrap();
    manager.lock().unwrap().start(id).unwrap();
    let names = manager
        .lock()
        .unwrap()
        .capability(id)
        .map(|c| c.tools.iter().map(|t| t.name.clone()).collect())
        .unwrap_or_default();
    (manager, names)
}

/// 造一个已经按 `filter` attach 过的注册表。
fn registry_with(agent: &str, server: &str, filter: ToolFilter) -> Arc<Mutex<McpRegistry>> {
    let reg = Arc::new(Mutex::new(McpRegistry::new()));
    reg.lock().unwrap().attach(agent, server, filter);
    reg
}

fn build(
    manager: Arc<Mutex<legion_core::McpManager>>,
    registry: Arc<Mutex<McpRegistry>>,
) -> Result<Vec<Arc<dyn Tool>>, String> {
    let src = ManagerMountSource {
        manager,
        caller: Arc::new(NoopCaller),
        registry,
    };
    src.build_tools("t1", "sw")
}

/// ⭐⭐ **B1：`include` 写**原始名**要真能筛出来。**
///
/// 这条如果红，症状就是真机上那个：`tool_count: 1` 而 `installed_tools: []`。
///
/// ⚠️ 判据是 **`build_tools` 返回几个 `Tool`** —— 不是 `tool_count`。
/// `tool_count` 是 `attach` 里另算的一条式子，它和这里**是两条独立的式子**；
/// 两条各自对、合起来撒谎，正是这次事故的形状。
#[test]
fn include_用原始名能筛出工具() {
    // 先拿全量名，用它当 include —— 不硬编码
    let (m, all) = probe_manager("sw");
    assert!(all.len() >= 2, "夹具至少 2 个工具，实际 {all:?}");
    let target = all[0].clone();

    let reg = registry_with(
        "t1",
        "sw",
        ToolFilter {
            include: vec![target.clone()],
            exclude: vec![],
        },
    );
    let tools = build(m, reg).expect("build_tools 不该失败");

    assert_eq!(
        tools.len(),
        1,
        "include={target:?} 该只装 1 个，实际装了 {} 个：{:?}\n\
         ⚠️ 如果这里是 0，说明过滤用的是带前缀的 spec.name（#497）",
        tools.len(),
        tools.iter().map(|t| t.spec().name).collect::<Vec<_>>()
    );
    // 装进来的那个必须**就是**它，而且装进 schema 的名字带前缀（那是展示名）
    assert_eq!(
        tools[0].spec().name,
        format!("mcp_sw__{target}"),
        "装进来的应该是它，只是展示名带 mcp_ 前缀"
    );
}

/// ⭐ **B2：glob 也按原始名匹配。**
///
/// `probe_st*` 匹配 `start` / `stop` —— 按带前缀的名字一个都匹配不上。
#[test]
fn include_glob_按原始名匹配() {
    let (m, all) = probe_manager("sw");
    let expect = all.iter().filter(|n| n.starts_with("probe_st")).count();
    assert!(expect >= 1, "夹具该有 probe_st* 的工具：{all:?}");

    let reg = registry_with(
        "t1",
        "sw",
        ToolFilter {
            include: vec!["probe_st*".to_string()],
            exclude: vec![],
        },
    );
    let tools = build(m, reg).unwrap();
    assert_eq!(
        tools.len(),
        expect,
        "probe_st* 该装 {expect} 个（全量 {all:?}），实际 {:?}",
        tools
            .iter()
            .map(|t| t.spec().name.clone())
            .collect::<Vec<_>>()
    );
}

/// ⭐ **B3：空 include = 全量**（回归，防止修 B1 时把它写反）。
#[test]
fn 空_include_是全量() {
    let (m, all) = probe_manager("sw");
    let reg = registry_with("t1", "sw", ToolFilter::default());
    let tools = build(m, reg).unwrap();
    assert_eq!(
        tools.len(),
        all.len(),
        "空规则 = 全量放行，不能变成「都不给」：{all:?}"
    );
}

/// ⭐ **`exclude` 跟 `include` 用同一套口径。**
///
/// ## ⚠️ 这条**不是**在修一个线上 bug
///
/// agent 域的 `exclude` 今天**恒为空**（`mcp_manager_tool.rs:917` ——
/// agent 不能设 exclude，那是人的开关）。所以这条路径在生产中不存在。
///
/// **平台域**的 exclude 在 `manager.mount()` 那层，用 `ToolDescriptor.name`（原始名），
/// **一直是好的**。
///
/// 那这条测什么？
///
/// `ToolFilter::allows()` 同时被 include 和 exclude 用。这两个调用点
/// （`manager.mount` 和本文件那个 `build_tools`）如果口径分叉，
/// 就会变成「平台挡得住的、agent 层挡不住」这种半对半错的状态。
/// 这条守住后者，防它将来开 agent 域 exclude 时跑偏。
///
/// ⚠️ 它在修之前是**真红的**（装了 4 个，一个没挡住）—— 有验证力。
#[test]
fn exclude_按原始名挡工具() {
    let (m, all) = probe_manager("sw");
    let expect = all.iter().filter(|n| !n.starts_with("probe_st")).count();

    let reg = registry_with(
        "t1",
        "sw",
        ToolFilter {
            include: vec![],
            exclude: vec!["probe_st*".to_string()],
        },
    );
    let tools = build(m, reg).unwrap();
    assert_eq!(
        tools.len(),
        expect,
        "probe_st* 该被挡掉（全量 {all:?}），实际装了 {:?}",
        tools
            .iter()
            .map(|t| t.spec().name.clone())
            .collect::<Vec<_>>()
    );
}

// ═══════════════ 端到端：`attach` 报出来的 `installed_tools` ═══════════════

/// ⭐⭐ **B4：`attach` 返回的 `installed_tools` 必须和真装进去的一致。**
///
/// ## 为什么非有这条不可
///
/// 真机上的事故形状是：
///
/// ```text
/// tool_count: 1        ← attach 里另算的一条式子（对）
/// installed_tools: []  ← mount_now 那条路（错）
/// hint: "已生效：0 个工具"
/// ```
///
/// **两条式子各自算、互不校验** —— 所以能一边说 1、一边装 0。
/// #471 的测试只断言了 `tool_count`，`installed_tools` 在那些测试里
/// **永远是默认值 `[]`**（没接 `mount_now`），所以它看起来一直"正常"。
///
/// ⇒ 这条走**完整链路**：`attach` → `ToolsetMounter` → 真 `ManagerMountSource`
/// → `build_tools`（就是修的那个过滤）→ 装进真 `ToolSet`。
#[tokio::test]
async fn attach_返回的_installed_tools_和真装进去的一致() {
    use ides_core::tool::ToolSet;
    use legion_ides::mcp_manager_tool::LegionMcpTool;
    use legion_ides::workbench_refresh::{ManagerMountSource, ToolsetMounter};

    let (manager, all) = probe_manager("sw");
    let target = all[0].clone();
    let registry = Arc::new(Mutex::new(McpRegistry::new()));
    let toolset = ToolSet::new();

    let mounter = Arc::new(ToolsetMounter::new(
        toolset.clone(),
        Arc::new(ManagerMountSource {
            manager: Arc::clone(&manager),
            caller: Arc::new(NoopCaller),
            registry: Arc::clone(&registry),
        }),
    ));

    let home = std::env::temp_dir().join(format!("legion-497-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let roots = legion_core::Roots::from_home(&home);
    let dir = roots.profile_mcp("t1");
    std::fs::create_dir_all(&dir).unwrap();

    let tool = LegionMcpTool::new(
        Some("t1"),
        Arc::clone(&registry),
        Arc::clone(&manager),
        dir.clone(),
    )
    .with_roots(roots.clone())
    .with_mount_now(mounter);

    let out: serde_json::Value = serde_json::from_str(
        &tool
            .call(
                &serde_json::json!({"action": "attach", "id": "sw", "include": target}).to_string(),
            )
            .await
            .expect("attach 该成功"),
    )
    .unwrap();

    let installed = out["installed_tools"]
        .as_array()
        .expect("installed_tools 该是数组")
        .len();
    assert_eq!(
        installed, 1,
        "⚠️ include={target:?} ⇒ installed_tools 该恰好 1 个，实际 {installed}：{out}"
    );
    // ⭐ 两条式子必须**指向同一个事实**
    assert_eq!(
        out["tool_count"].as_u64(),
        Some(1),
        "tool_count 和 installed_tools 不能各说各的：{out}"
    );
    // 真装进 ToolSet 了吗（不是只报告说装了）
    let in_set = toolset
        .specs()
        .into_iter()
        .filter(|s| s.name.starts_with("mcp_sw__"))
        .count();
    assert_eq!(
        in_set, 1,
        "ToolSet 里该真有 1 个 mcp_sw__ 工具（不是只报告）"
    );

    let _ = std::fs::remove_dir_all(&home);
}
