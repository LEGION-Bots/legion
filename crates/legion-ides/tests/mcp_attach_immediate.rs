//! **`attach` 立即生效**（issue #216）的验收。
//!
//! # 这批测试守什么
//!
//! 旧行为：`legion_mcp attach` 之后工具要等**下一个 turn** 才进 schema ——
//! agent 挂完 MCP 这一轮什么都做不了，**只能等人再说一句话**。
//! t1 原话：「不是慢，是缺一个人工触发器。」
//!
//! 新行为：`attach` 当场把工具装进 `ToolSet`，**同一轮的下一个 iter 就能调**。
//!
//! # 为什么 attach 可以、detach 不行
//!
//! 错位风险不对称：
//!
//! | 动作 | 风险 |
//! |---|---|
//! | **detach**（删） | ❌ LLM 可能调用刚删掉的工具 ⇒「未知工具」 |
//! | **attach**（加） | ✅ 零风险 —— 旧 schema 的 tool_calls 不可能包含没见过的工具 |
//!
//! ⇒ 所以下面有一条测试**专门钉住 detach 不动 toolset**。
//!
//! # ⚠️ 为什么要起真 server
//!
//! 「`attach` 调了 `mount_now`」不能靠读代码证明 —— 那正是**接线断了也不报错**
//! 的那一类（`with_mount_source` 漏接线踩过）。所以这里真起一个 python 子进程，
//! 走完整 `attach` 路径，然后断言 **`ToolSet` 里真的有工具了**。
//!
//! fixture 复用 `legion-core/tests/fixtures/minimal_mcp_server.py`
//! （一个文件、零依赖、离线可跑）。⚠️ 跨 crate 引用是刻意的：
//! 复制一份迟早漂移，而它测的只是「接线」，不是某个具体 server。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ides_core::tool::{Tool, ToolSet};
use legion_core::domain::mcp::{McpServerConfig, McpTransport};
use legion_core::McpManager;
use legion_ides::mcp_manager_tool::LegionMcpTool;
use legion_ides::mcp_registry::McpRegistry;
use legion_ides::workbench_refresh::{MountNow, MountSource, ToolsetMounter};

fn server_script() -> PathBuf {
    // `CARGO_MANIFEST_DIR` = `crates/legion-ides`
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../legion-core/tests/fixtures/minimal_mcp_server.py")
}

fn probe_config() -> McpServerConfig {
    McpServerConfig {
        icon: None,
        dgc_credential: false,

        owner: None,
        tools_filter: Default::default(),
        enabled: true,
        id: "probe".to_string(),
        name: "最小探针".to_string(),
        transport: McpTransport::Stdio {
            command: "python3".to_string(),
            args: vec![server_script().to_string_lossy().to_string()],
            env: vec![],
        },
    }
}

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("legion-mcp-immediate-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 假 `MountSource` —— 只验「装进 toolset」这一段，不碰真 MCP 连接
/// （`ManagerMountSource` 那条链已有 `workbench_wiring` 的测试）。
struct FakeSource {
    /// server_id → 工具名（不带 `mcp_` 前缀，跟真 `WorkbenchTool` 一致由调用方给全名）
    tools: std::collections::HashMap<String, Vec<String>>,
    broken: Vec<String>,
}

impl MountSource for FakeSource {
    fn build_tools(&self, _agent_id: &str, server_id: &str) -> Result<Vec<Arc<dyn Tool>>, String> {
        if self.broken.iter().any(|b| b == server_id) {
            return Err(format!("{server_id} 没就绪（测试故意）"));
        }
        Ok(self
            .tools
            .get(server_id)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|n| Arc::new(legion_ides::workbench_tool::FakeTool::new(n)) as Arc<dyn Tool>)
            .collect())
    }
}

/// 一个 `MountNow` 替身：记下被调过几次、参数是什么（验接线用）。
struct RecordingMounter {
    inner: ToolsetMounter,
    calls: Mutex<Vec<String>>,
}

impl MountNow for RecordingMounter {
    fn mount_now(&self, _agent_id: &str, server_id: &str) -> Result<Vec<String>, String> {
        self.calls.lock().unwrap().push(server_id.to_string());
        self.inner.mount_now(_agent_id, server_id)
    }
}

fn names(t: &ToolSet) -> Vec<String> {
    let mut v: Vec<String> = t.specs().into_iter().map(|s| s.name).collect();
    v.sort();
    v
}

/// `make_live` 的一整套句柄（测试要拿其中几样断言）。
struct Live {
    tool: LegionMcpTool,
    registry: Arc<Mutex<McpRegistry>>,
    toolset: ToolSet,
    mounter: Arc<RecordingMounter>,
}

/// 造一个**真起得来**的 `LegionMcpTool`（python 子进程 server）。
fn make_live(tag: &str) -> Live {
    let dir = tmpdir(tag);
    let registry = Arc::new(Mutex::new(McpRegistry::new()));
    let manager = Arc::new(Mutex::new(McpManager::new()));
    manager.lock().unwrap().register(probe_config()).unwrap();

    let toolset = ToolSet::new();
    let mounter = Arc::new(RecordingMounter {
        inner: ToolsetMounter::new(
            toolset.clone(),
            Arc::new(FakeSource {
                tools: [(
                    "probe".to_string(),
                    vec!["mcp_probe__echo".to_string(), "mcp_probe__add".to_string()],
                )]
                .into_iter()
                .collect(),
                broken: vec![],
            }),
        ),
        calls: Mutex::new(vec![]),
    });

    let tool = LegionMcpTool::new(Some("t1"), Arc::clone(&registry), Arc::clone(&manager), dir)
        .with_mount_now(Arc::clone(&mounter) as Arc<dyn MountNow>);

    Live {
        tool,
        registry,
        toolset,
        mounter,
    }
}

async fn call(tool: &LegionMcpTool, args: serde_json::Value) -> Result<serde_json::Value, String> {
    let s = tool
        .call(&args.to_string())
        .await
        .map_err(|e| format!("{e:#}"))?;
    Ok(serde_json::from_str(&s).expect("返回的应该是 JSON"))
}

// ═══════════════ 核心：attach 当场生效 ═══════════════

/// ⭐⭐ **本 issue 的判据 1**：`attach` 之后工具**立刻**在 toolset 里。
///
/// 「立刻」= 同一个 turn 的下一个 iter 读 `tools.specs()` 就能看见
/// （`ask_llm` 每个 iter 都重读，所以 toolset 变了就等于生效了）。
#[tokio::test]
async fn attach_之后工具立刻进_toolset() {
    let Live {
        tool,
        registry,
        toolset,
        mounter,
    } = make_live("attach-live");

    // 挂之前：空
    assert!(names(&toolset).is_empty(), "起手应该是空的");

    let out = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "probe"}),
    )
    .await
    .expect("attach 应该成功（python3 在 PATH 里吗？）");

    // ⭐ 注册表挂上了
    assert!(
        registry
            .lock()
            .unwrap()
            .servers_of("t1")
            .contains(&"probe".to_string()),
        "注册表里应该有 probe"
    );

    // ⭐⭐ 工具**当场**进了 toolset —— 这才是这条 issue 的全部意义
    assert_eq!(
        names(&toolset),
        vec!["mcp_probe__add", "mcp_probe__echo"],
        "🐛 attach 之后 toolset 里没有工具 —— 又退回等下一个 turn 了"
    );

    // ⭐ 返回值必须如实说「现在能用」
    assert_eq!(
        out["effective_now"], true,
        "effective_now 应该是 true：{out}"
    );
    assert_eq!(
        out["installed_tools"].as_array().unwrap().len(),
        2,
        "installed_tools 要列出来：{out}"
    );
    assert!(out["mount_error"].is_null(), "不该有错误：{out}");
    assert!(
        out["hint"].as_str().unwrap().contains("现在"),
        "hint 要说「现在」而不是「下一个 turn」：{out}"
    );

    // ⭐ 真的调了 mount_now（不是碰巧 toolset 里本来就有）
    assert_eq!(*mounter.calls.lock().unwrap(), vec!["probe".to_string()]);
}

/// ⭐ **判据 2**：重复 `attach` 幂等 —— 工具不会翻倍，也不会报错。
#[tokio::test]
async fn 重复_attach_幂等() {
    let Live { tool, toolset, .. } = make_live("attach-twice");

    call(
        &tool,
        serde_json::json!({"action": "attach", "id": "probe"}),
    )
    .await
    .unwrap();
    let out = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "probe"}),
    )
    .await
    .unwrap();

    assert_eq!(out["already_attached"], true);
    assert_eq!(
        names(&toolset),
        vec!["mcp_probe__add", "mcp_probe__echo"],
        "工具不该翻倍"
    );
}

// ═══════════════ 失败路径：hint 必须如实 ═══════════════

/// ⭐⭐ **判据 5**：装不上时**不许说「已生效」**。
///
/// 这是 t1 最在意的一条 —— 他一天里因为「返回的成功跟实际状态不符」踩了三次。
#[tokio::test]
async fn 装不上时_hint_不许说已生效() {
    let dir = tmpdir("mount-fail");
    let registry = Arc::new(Mutex::new(McpRegistry::new()));
    let manager = Arc::new(Mutex::new(McpManager::new()));
    manager.lock().unwrap().register(probe_config()).unwrap();

    let toolset = ToolSet::new();
    let tool = LegionMcpTool::new(Some("t1"), Arc::clone(&registry), Arc::clone(&manager), dir)
        .with_mount_now(Arc::new(ToolsetMounter::new(
            toolset.clone(),
            Arc::new(FakeSource {
                tools: Default::default(),
                broken: vec!["probe".to_string()],
            }),
        )));

    let out = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "probe"}),
    )
    .await
    .expect("mount 失败不该让 attach 失败（注册表已经挂上了）");

    assert!(names(&toolset).is_empty(), "失败就不该有工具");
    assert_eq!(out["effective_now"], false, "不能说已生效：{out}");
    assert!(
        out["mount_error"].as_str().unwrap().contains("没就绪"),
        "要带上原因：{out}"
    );

    let hint = out["hint"].as_str().unwrap();
    assert!(
        !hint.contains("现在就在"),
        "🐛 装不上却说「现在就在」—— 这正是 issue 里点名的假绿灯：{hint}"
    );
    assert!(
        hint.contains("没装进") && hint.contains("下一个 turn"),
        "要说清「没装上」+「下个 turn 重试」：{hint}"
    );

    // ⚠️ 注册表**还是挂上了**（下个 turn 的 hook 会再试一次）
    assert!(registry
        .lock()
        .unwrap()
        .servers_of("t1")
        .contains(&"probe".to_string()));
}

/// 没有 `mount_now` 通道（测试 / 探针路径）⇒ 如实说「下个 turn」，不许假装。
#[tokio::test]
async fn 没有立即通道时_hint_说下一个_turn() {
    let dir = tmpdir("no-channel");
    let registry = Arc::new(Mutex::new(McpRegistry::new()));
    let manager = Arc::new(Mutex::new(McpManager::new()));
    manager.lock().unwrap().register(probe_config()).unwrap();

    // ⚠️ 故意不调 `.with_mount_now(...)`
    let tool = LegionMcpTool::new(Some("t1"), registry, manager, dir);

    let out = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "probe"}),
    )
    .await
    .unwrap();

    assert_eq!(out["effective_now"], false);
    let hint = out["hint"].as_str().unwrap();
    assert!(
        hint.contains("下一个 turn 开始时"),
        "要说清时机（旧版「下一轮」有歧义）：{hint}"
    );
}

// ═══════════════ detach 必须**保持** turn 边界 ═══════════════

/// ⭐⭐ **判据 3**：`detach` **不动** toolset。
///
/// 为什么这条重要：detach 有真错位风险（LLM 可能调用刚删掉的工具 ⇒「未知工具」）。
/// 别为了对称把 attach 的立即生效也套到 detach 上 —— **对称好看，但不安全**。
#[tokio::test]
async fn detach_不立刻动_toolset_保持_turn_边界() {
    let Live { tool, toolset, .. } = make_live("detach-boundary");

    call(
        &tool,
        serde_json::json!({"action": "attach", "id": "probe"}),
    )
    .await
    .unwrap();
    assert_eq!(names(&toolset).len(), 2, "前提：attach 之后有工具");

    let out = call(
        &tool,
        serde_json::json!({"action": "detach", "id": "probe"}),
    )
    .await
    .unwrap();

    assert_eq!(
        names(&toolset),
        vec!["mcp_probe__add", "mcp_probe__echo"],
        "🐛 detach 把工具立刻删了 —— 会撞「未知工具」，必须等 turn 边界"
    );
    assert!(
        out["hint"].as_str().unwrap().contains("下一轮"),
        "detach 的 hint 应该说下一轮生效：{out}"
    );
}

// ═══════════════ ToolsetMounter 本身 ═══════════════

/// ⭐ `mount_now` **只加不清** —— 不能顺带把别的 server 的工具弄丢。
///
/// 判据：全量重建（`refresh()`）会把所有 `mcp_*` 先删后装，中间某个 mount 失败
/// 就白丢工具。attach 一个 server 不该有「影响别人」的能力。
#[test]
fn mount_now_只加不清() {
    let t = ToolSet::new();
    t.add(Arc::new(legion_ides::workbench_tool::FakeTool::new(
        "mcp_other__keep",
    )));
    t.add(Arc::new(legion_ides::workbench_tool::FakeTool::new(
        "legion_account",
    )));

    let m = ToolsetMounter::new(
        t.clone(),
        Arc::new(FakeSource {
            tools: [("probe".to_string(), vec!["mcp_probe__echo".to_string()])]
                .into_iter()
                .collect(),
            broken: vec![],
        }),
    );
    let got = m.mount_now("t1", "probe").unwrap();
    assert_eq!(got, vec!["mcp_probe__echo"]);

    assert_eq!(
        names(&t),
        vec!["legion_account", "mcp_other__keep", "mcp_probe__echo"],
        "别的 server 的工具和平台工具都不该被动"
    );
}

/// ⭐ 失败返回 `Err`，**不是空 Vec** —— 空的话调用方只会「少几个工具」，说不清为什么。
#[test]
fn mount_now_失败要报错_而不是空列表() {
    let m = ToolsetMounter::new(
        ToolSet::new(),
        Arc::new(FakeSource {
            tools: Default::default(),
            broken: vec!["probe".to_string()],
        }),
    );
    let e = m.mount_now("t1", "probe").unwrap_err();
    assert!(e.contains("没就绪"), "{e}");
}
