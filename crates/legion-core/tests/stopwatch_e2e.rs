//! **内置 server 端到端**：真 manager → 真 inprocess transport → 真握手 → 真调工具。
//!
//! # 它跟 `mcp_e2e_probe.rs` 的关系
//!
//! | 文件 | 传输 | 验什么 |
//! |---|---|---|
//! | `mcp_e2e_probe.rs` | **stdio 子进程**（python fixture） | 第三方 server 那条路 |
//! | **本文件** | **inprocess**（内置） | 内置 server 那条路 |
//!
//! ⚠️ 两条路**只该差传输那一段** —— 握手 / `tools/list` / `tools/call`
//! 走的都是同一个 `McpClient`。这组测试就是在守这条：
//! 如果哪天「内置」需要写第二条调用路径，这里会露馅。
//!
//! # 为什么这条比单测更有价值
//!
//! `stopwatch.rs` 的单测直接调 `handle()`，**绕过了 client 和 manager** ——
//! 它证明不了「协议层能把这套认下来」。
//!
//! 这里是真的走：`register` → `start()` → `initialize` 握手 → `tools/list`
//! → `mount()` → `call_tool`。

use legion_core::domain::mcp::{McpServerConfig, McpServerStatus, McpTransport};
use legion_core::McpManager;

fn config() -> McpServerConfig {
    McpServerConfig {
        owner: None,
        tools_filter: Default::default(),
        enabled: true,
        id: "stopwatch".to_string(),
        name: "秒表".to_string(),
        transport: McpTransport::InProcess {
            builtin: "stopwatch".to_string(),
        },
    }
}

fn started() -> McpManager {
    let mut m = McpManager::new();
    m.register(config()).expect("注册失败");
    m.start("stopwatch").expect("内置 server 起不来");
    m
}

fn status_of(m: &McpManager, want: &str) -> McpServerStatus {
    m.list()
        .into_iter()
        .find(|(id, _, _)| *id == want)
        .map(|(_, _, s)| s.clone())
        .unwrap_or_else(|| panic!("注册表里没有 {want}"))
}

/// ⭐ 协议层能把这套认下来（`initialize` + `tools/list` + `resources/list`）
#[test]
fn 内置_server_能握手并报出工具和资源() {
    let m = started();

    let cap = match status_of(&m, "stopwatch") {
        McpServerStatus::Ready(c) => c,
        other => panic!("没就绪：{other:?}"),
    };

    assert_eq!(cap.server_name, "legion-stopwatch");

    let names: Vec<&str> = cap.tools.iter().map(|t| t.name.as_str()).collect();
    for want in [
        "stopwatch_start",
        "stopwatch_read",
        "stopwatch_stop",
        "stopwatch_list",
    ] {
        assert!(names.contains(&want), "少了 {want}：{names:?}");
    }

    // 每个工具都该带 UI 资源 ⇒ 客户端才认得「这是工作台」
    for t in &cap.tools {
        assert_eq!(
            t.ui_resource.as_deref(),
            Some("ui://stopwatch/app.html"),
            "{} 少了 ui_resource",
            t.name
        );
    }

    // 资源清单里有界面
    assert_eq!(cap.resources.len(), 1);
    assert_eq!(cap.resources[0].uri, "ui://stopwatch/app.html");
}

/// 真调一轮：start → read → stop，全走 manager
#[test]
fn 内置_server_的工具能真调() {
    let mut m = started();

    let out = m
        .call_tool(
            "stopwatch",
            "stopwatch_start",
            serde_json::json!({"label": "编译"}),
        )
        .expect("start 失败");

    let id = out["structuredContent"]["watch_id"]
        .as_str()
        .expect("没有 watch_id")
        .to_string();
    assert_eq!(out["structuredContent"]["label"], "编译");

    let out = m
        .call_tool(
            "stopwatch",
            "stopwatch_read",
            serde_json::json!({"watch_id": id}),
        )
        .expect("read 失败");
    assert_eq!(out["structuredContent"]["running"], true);

    let out = m
        .call_tool(
            "stopwatch",
            "stopwatch_stop",
            serde_json::json!({"watch_id": id}),
        )
        .expect("stop 失败");
    assert_eq!(out["structuredContent"]["running"], false);
    assert!(out["structuredContent"]["elapsed_ms"].as_u64().is_some());
}

/// ⭐⭐ 核心断言：**两个 agent 各开一个秒表，互不影响**
///
/// 这里用「两个 manager 各自的 server 实例」模拟两个 agent 挂的同一份 builtin ——
/// 因为 `transport_for()` 每调一次就新建一份状态（见 `inprocess.rs` 的
/// `两个_instance_状态独立`）。
///
/// ⚠️ 但这条只证明「实例之间不串」。**同一个实例里两个 agent 混用**
/// 要靠 handle 语义（id 不同就串不了），那条在 `stopwatch.rs` 的单测里。
#[test]
fn 两个_manager_的秒表互不影响() {
    let mut a = started();
    let mut b = started();

    let ida = a
        .call_tool("stopwatch", "stopwatch_start", serde_json::json!({}))
        .unwrap()["structuredContent"]["watch_id"]
        .as_str()
        .unwrap()
        .to_string();

    let idb = b
        .call_tool("stopwatch", "stopwatch_start", serde_json::json!({}))
        .unwrap()["structuredContent"]["watch_id"]
        .as_str()
        .unwrap()
        .to_string();

    assert_ne!(ida, idb, "两个实例不该造出同一个 id");

    // a 停了自己的，b 的还在跑
    a.call_tool(
        "stopwatch",
        "stopwatch_stop",
        serde_json::json!({"watch_id": ida}),
    )
    .unwrap();

    let rb = b
        .call_tool(
            "stopwatch",
            "stopwatch_read",
            serde_json::json!({"watch_id": idb}),
        )
        .unwrap();
    assert_eq!(rb["structuredContent"]["running"], true);
}

/// ⚠️ 不认识的内置名字要**明确报错**，不能静默成功
///
/// 静默成功的后果：`start()` 返回 Ok、`tools/list` 空、agent 看到「0 个工具」——
/// 看起来一切正常，实际上什么都没接上。这类假绿灯最难查。
#[test]
fn 不认识的内置_server_起不来且说明原因() {
    let mut m = McpManager::new();
    m.register(McpServerConfig {
        owner: None,
        tools_filter: Default::default(),
        enabled: true,
        id: "ghost".to_string(),
        name: "不存在的".to_string(),
        transport: McpTransport::InProcess {
            builtin: "no-such-builtin".to_string(),
        },
    })
    .unwrap();

    let r = m.start("ghost");
    assert!(r.is_err(), "不认识的名字居然起成功了：{r:?}");

    let msg = format!("{:?}", r.unwrap_err());
    assert!(
        msg.contains("no-such-builtin"),
        "错误里要点名是哪个名字：{msg}"
    );
    assert!(msg.contains("stopwatch"), "错误里该列出认识哪些：{msg}");

    // 状态也要是 Failed，不能停在 Stopped（否则界面显示「未启动」而不是「起不来」）
    match status_of(&m, "ghost") {
        McpServerStatus::Failed { why, .. } => assert!(why.contains("no-such-builtin")),
        other => panic!("状态该是 Failed，实际：{other:?}"),
    }
}

/// ⭐⭐ **重复 `start()` 不能清空状态**（2026-11-02 实测踩到的 bug）
///
/// # 现场
///
/// 每次切 agent，工作台会重新挂载 ⇒ `connectServer()` ⇒ `startMcpServer`。
/// 而 `start()` 原来**无条件重建 transport**（= 新的 `State`）⇒
/// **每次切 agent 都造一个全新的空 server**：
///
/// ```text
/// t1 开表      → 实例 A   ← 表在这儿
/// 切到 t2      → 实例 B   ← A 变孤儿
/// 切回 t1      → 实例 C
/// t1: "我的表没了"
/// ```
///
/// 用户看到的现象：「t1 说它的秒表不见了」，**而且不报错**。
///
/// # 判据
///
/// **`start` 是「确保它起来」，不是「重建」。**
/// 对有状态的 server，这不是优化，是正确性 ——
/// 不幂等就等于「任何重新挂载都等于清库」。
#[test]
fn 重复_start_不清空秒表状态() {
    let mut m = started();

    let id = m
        .call_tool(
            "stopwatch",
            "stopwatch_start",
            serde_json::json!({"label": "编译"}),
        )
        .unwrap()["structuredContent"]["watch_id"]
        .as_str()
        .unwrap()
        .to_string();

    // ⭐ 模拟「切 agent 又切回来」：再 start 两次
    m.start("stopwatch").expect("重复 start 失败了");
    m.start("stopwatch").expect("第三次 start 失败了");

    // 表必须还在，而且按原来的 id 能读到
    let out = m
        .call_tool(
            "stopwatch",
            "stopwatch_read",
            serde_json::json!({"watch_id": id}),
        )
        .expect("重复 start 之后表不见了 —— 状态被清空了");

    assert_eq!(out["structuredContent"]["watch_id"], id);
    assert_eq!(out["structuredContent"]["label"], "编译");
}

/// 界面资源能通过 manager 读到（不是只在 handler 里能读）
#[test]
fn 界面资源能通过_manager_读到() {
    let m = started();
    let cap = match status_of(&m, "stopwatch") {
        McpServerStatus::Ready(c) => c,
        other => panic!("没就绪：{other:?}"),
    };
    assert_eq!(cap.resources[0].uri, "ui://stopwatch/app.html");
}
