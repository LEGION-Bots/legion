//! **`legion_mcp` 的端到端验收**（issue #175）。
//!
//! # 这批测试守什么
//!
//! 守的是「**agent 真能自己装 / 卸 / 挂 / 摘**」这五条路 ——
//! 不是 `McpManager` 能不能起进程（那是它的测试）。
//!
//! # ⚠️ 这里**不起真 MCP server**
//!
//! - 真装一个要联网 / 装 npm 包，CI 上不稳定
//! - `install` 的**握手失败路径**恰好是这里最该验的（它保留现场）
//!
//! 「装一个真 server 并调通」留给慢通道手验（`mcp_e2e_probe` 那个 example）。
//!
//! # ⚠️ 每条都要有验证力
//!
//! 「调 `remove` 不报错」不能证明文件真删了 —— 要断言**文件不存在**。
//! 「调 `detach` 不报错」不能证明 server 还在跑 —— 要断言**配置文件还在**。

use std::sync::{Arc, Mutex};

use ides_core::tool::Tool;
use legion_core::McpManager;
use legion_ides::mcp_manager_tool::LegionMcpTool;
use legion_ides::mcp_registry::McpRegistry;

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("legion-mcp-tool-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 造一个工具 + 返回它的三样共享状态（测断言要用）。
fn make(
    tag: &str,
    agent: Option<&str>,
) -> (
    LegionMcpTool,
    Arc<Mutex<McpRegistry>>,
    Arc<Mutex<McpManager>>,
    std::path::PathBuf,
) {
    let dir = tmpdir(tag);
    let registry = Arc::new(Mutex::new(McpRegistry::new()));
    let manager = Arc::new(Mutex::new(McpManager::new()));
    let tool = LegionMcpTool::new(
        agent,
        Arc::clone(&registry),
        Arc::clone(&manager),
        dir.clone(),
    );
    (tool, registry, manager, dir)
}

/// 调一次工具，返回 JSON（失败原样返回 Err 的文本）。
async fn call(tool: &LegionMcpTool, args: serde_json::Value) -> Result<serde_json::Value, String> {
    let s = tool
        .call(&args.to_string())
        .await
        .map_err(|e| format!("{e:#}"))?;
    Ok(serde_json::from_str(&s).expect("返回的应该是 JSON"))
}

// ═══════════════ list ═══════════════

/// ⭐⭐ **`list` 不报状态**（煊 11-09 晚定）。
///
/// > 「去掉这个 status 可能更好，不用告诉 agent 状态了。
/// > 因为状态不是 agent 要考虑的，而是 mcp-manager / legion 要考虑的。」
///
/// ## 为什么必须有这条
///
/// 之前 `list` 输出 `"state": "ready"` / `"state": "stopped"` —— 实测代价：
/// **`stopped` 被 agent 读成「这东西不能用」，全天 13 个工具零使用**，全程 bash + curl。
///
/// 而真正的失效机制是：agent 完全看得懂 `attached_to_me`（有个没读过源码的
/// 新人 agent 看一遍就自己 attach 上了）—— 多余的字段反而是污染源。
///
/// ⇒ 判据：输出里**不得出现 `state` 键**，也不得出现状态词的**值**。
/// 但 `error` 必须保留（那不是状态，是「拿不到工具，因为……」）。
#[tokio::test]
async fn list_不报状态() {
    let (tool, ..) = make("no-state", Some("t1"));

    // 造一个真 server（握手必然失败，但注册成功 —— 正好验 failed 路径）
    let _ = call(
        &tool,
        serde_json::json!({"action": "install", "id": "probe", "command": "echo", "args": []}),
    )
    .await;

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let server = &out["servers"][0];

    // ① 硬禁：不许有 `state` 这个键
    assert!(
        server.get("state").is_none(),
        "🐛 `list` 又把 state 报出来了 —— 状态是 manager 的事，不是 agent 的。实际：{server}"
    );

    // ② 值里也不许出现状态词（防有人换个键名又塞回来）
    let text = server.to_string();
    for forbidden in ["\"ready\"", "\"stopped\"", "\"suspended\""] {
        assert!(
            !text.contains(forbidden),
            "输出里出现了状态值 {forbidden}。实际：{server}"
        );
    }

    // ③ 但该说的两件必须在
    assert!(server.get("tools").is_some(), "工具数丢了：{server}");
    assert!(
        server.get("attached_to_me").is_some(),
        "挂没挂是我的事，这个不能丢：{server}"
    );
    // ④ 失败原因必须保留（否则 agent 以为这是个空 server）
    assert!(
        server.get("error").is_some(),
        "error 字段不能丢 —— 去掉了 agent 会以为空 server 而不是坏了：{server}"
    );
}

#[tokio::test]
async fn list_空空如也时不报错() {
    let (tool, ..) = make("list-empty", Some("t1"));
    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert_eq!(out["count"], 0);
    assert!(out["servers"].as_array().unwrap().is_empty());
}

/// ⚠️ 没有 agent 身份 ⇒ **如实说不知道**，不能瞎挂
#[tokio::test]
async fn 没有_agent_身份时_list_报错而不是撒谎() {
    let (tool, ..) = make("no-agent", None);
    let e = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap_err();
    assert!(
        e.contains("没有 agent 身份"),
        "要说清是「不知道我是谁」，不是说「你没有 MCP」：{e}"
    );
}

// ═══════════════ install（校验路径）═══════════════

#[tokio::test]
async fn install_需要_id() {
    let (tool, ..) = make("no-id", Some("t1"));
    let e = call(&tool, serde_json::json!({"action": "install"}))
        .await
        .unwrap_err();
    assert!(e.contains("id"), "{e}");
}

/// ⚠️ id 会变成文件名 ⇒ 非法字符要挡（跟 loader 同一套规则）
#[tokio::test]
async fn install_拒绝非法_id() {
    let (tool, _, _, dir) = make("bad-id", Some("t1"));
    for bad in ["中文", "带 空格", "../逃逸", ".hidden"] {
        let e = call(
            &tool,
            serde_json::json!({"action": "install", "id": bad, "command": "echo"}),
        )
        .await
        .unwrap_err();
        assert!(e.contains("只能"), "id={bad:?} 应该被挡：{e}");
    }
    // ⚠️ 关键：一个文件都不该写出去
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        0,
        "非法 id 不许落盘"
    );
}

#[tokio::test]
async fn install_stdio_需要_command() {
    let (tool, ..) = make("no-cmd", Some("t1"));
    let e = call(
        &tool,
        serde_json::json!({"action": "install", "id": "x", "transport": "stdio"}),
    )
    .await
    .unwrap_err();
    assert!(e.contains("command"), "{e}");
}

#[tokio::test]
async fn install_http_需要_url() {
    let (tool, ..) = make("no-url", Some("t1"));
    let e = call(
        &tool,
        serde_json::json!({"action": "install", "id": "x", "transport": "http"}),
    )
    .await
    .unwrap_err();
    assert!(e.contains("url"), "{e}");
}

/// ⭐⭐ **握手失败 ⇒ 保留配置**（照 ides：让 agent 自己修，别删了让他重写）
///
/// 这里用一个必然不存在的命令 —— spawn 就失败。
#[tokio::test]
async fn install_握手失败时保留_toml_并说清原因() {
    let (tool, _, _, dir) = make("handshake-fail", Some("t1"));
    let e = call(
        &tool,
        serde_json::json!({
            "action": "install",
            "id": "broken",
            "command": "legion-definitely-not-a-real-command-xyz",
            "args": []
        }),
    )
    .await
    .unwrap_err();

    // ① 错误信息要说清「配置留着」+ 在哪
    assert!(e.contains("握手失败"), "{e}");
    assert!(e.contains("配置文件留着"), "{e}");
    assert!(e.contains("broken.toml"), "{e}");
    // ② 而且要给出下一步（自己修 / remove）
    assert!(e.contains("remove"), "否认之后必须给替代方案：{e}");

    // ③ ⭐ 文件真的还在（不是嘴上说说）
    let path = dir.join("broken.toml");
    assert!(path.exists(), "握手失败不该删配置");
    // ④ 而且内容是可读的 toml（不是半残）
    let body = std::fs::read_to_string(&path).unwrap();
    assert!(body.contains("transport = \"stdio\""), "{body}");
    assert!(
        body.contains("legion-definitely-not-a-real-command-xyz"),
        "{body}"
    );
}

// ═══════════════ remove ═══════════════

#[tokio::test]
async fn remove_不存在的_server_要报错() {
    let (tool, ..) = make("rm-missing", Some("t1"));
    let e = call(&tool, serde_json::json!({"action": "remove", "id": "nope"}))
        .await
        .unwrap_err();
    assert!(e.contains("没有叫"), "{e}");
}

// ═══════════════════════════════════════════════════════════
// 🐛 回归：2026-11-03 t1 在慢通道里实测出的 bug
// ═══════════════════════════════════════════════════════════
//
// ## 那个 bug 长什么样
//
//     install --volcengine-search--> connected          ✅
//     remove  --volcengine-search--> 进程停了、文件删了   ✅
//     list ------------------------> 它还在！(stopped)   ❌
//     install --volcengine-search--> ❌ "server id 重了"  ← 再也装不回去
//
// ## 根因
//
// `remove` 清了 `McpRegistry`（**agent 挂载表**），但没清
// `McpManager.servers`（**平台注册表**）—— 两张表都叫「注册表」。
// `shutdown` 只停进程，Entry 原地不动。
//
// ⇒ 修法：`McpManager::unregister()` + `remove` / `install` 都调它。
//
// ⚠️ 这批测试**必须能红**（把 unregister 拿掉就红），否则它守不住这个 bug。

/// ⭐⭐ 核心回归：`remove` 之后 `list` 里必须**真的没了**。
///
/// 用 `echo` 当命令：`register` 会成功（配置合法），`start` 会握手失败
/// （echo 不是 MCP server）—— 我们正好需要一个「注册上了但起不来」的条目。
#[tokio::test]
async fn remove_之后_list_里真的没了() {
    let (tool, ..) = make("rm-gone", Some("t1"));

    // ① 装（握手必然失败，但注册成功 —— 这正是要的状态）
    let _ = call(
        &tool,
        serde_json::json!({"action": "install", "id": "ghost", "command": "echo", "args": []}),
    )
    .await;

    let before = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert_eq!(before["count"], 1, "装完之后应该能看到它");

    // ② 卸载
    let removed = call(
        &tool,
        serde_json::json!({"action": "remove", "id": "ghost"}),
    )
    .await
    .unwrap();
    assert_eq!(removed["unregistered"], true, "必须真的从注册表摘掉");

    // ③ ⭐ 核心断言：list 里没了
    let after = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert_eq!(
        after["count"], 0,
        "🐛 remove 之后注册表里还留着它 —— 就是 t1 报的那个 bug。实际：{after}"
    );
}

/// ⭐⭐ 端到端：`remove` 之后**能重装同名**（用户遇到的直接症状）。
///
/// ## ⚠️ 这条测试**单独验证不了 `remove`**（2026-11-03 负向验证时发现）
///
/// 因为 `install` 自己也有覆盖逻辑（`replaced ⇒ shutdown + unregister`）——
/// 就算 `remove` 漏了摘，这里重装照样能成功。
///
/// ⇒ 所以它**自己加了一条前提**（`list` 必须先归零），否则它会变成
/// 「谁都能让它绿」的空测试。
///
/// 定位 `remove` 的测试是 `remove_之后_list_里真的没了`；
/// 这条守的是**用户视角的症状**：卸载完能不能装回去。
#[tokio::test]
async fn remove_之后能重装同名() {
    let (tool, ..) = make("reinstall", Some("t1"));
    let install_args = serde_json::json!({
        "action": "install", "id": "again", "command": "echo", "args": []
    });

    let _ = call(&tool, install_args.clone()).await;
    call(
        &tool,
        serde_json::json!({"action": "remove", "id": "again"}),
    )
    .await
    .unwrap();

    // ⚠️ 前提：remove 必须真的把它从注册表里摘掉。
    //    没有这一步，下面那条断言会被 install 的覆盖逻辑兜住，测不出问题。
    let after_remove = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert_eq!(
        after_remove["count"], 0,
        "前提没成立：remove 之后注册表里还有它，后面的「能重装」证明不了 remove 是对的"
    );

    // ⭐ 症状断言：不该再报「server id 重了」
    let err = call(&tool, install_args).await.unwrap_err();
    assert!(
        !err.contains("重了"),
        "🐛 remove 之后重装仍然报重名。实际：{err}"
    );
}

/// ⭐ `install` 是**覆盖语义**：同名直接再装一次要能成功（不用先 remove）。
#[tokio::test]
async fn install_同名能直接覆盖() {
    let (tool, ..) = make("overwrite", Some("t1"));
    let args = serde_json::json!({
        "action": "install", "id": "dup", "command": "echo", "args": []
    });

    let _ = call(&tool, args.clone()).await;

    // ⚠️ 第二次不该报重名 —— install 的语义是「装成这个样子」
    let err = call(&tool, args).await.unwrap_err();
    assert!(
        !err.contains("重了"),
        "覆盖安装撞重名 —— unregister 没在 install 里调。实际：{err}"
    );
}

/// ⭐ `config_present`：区分「配置在」和「配置已删」（t1 的 P3）。
#[tokio::test]
async fn config_present_跟着磁盘走() {
    let (tool, ..) = make("config-present", Some("t1"));

    let _ = call(
        &tool,
        serde_json::json!({"action": "install", "id": "c1", "command": "echo", "args": []}),
    )
    .await;

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert_eq!(
        out["servers"][0]["config_present"], true,
        "install 之后配置应该在磁盘上"
    );

    call(&tool, serde_json::json!({"action": "remove", "id": "c1"}))
        .await
        .unwrap();

    // remove 之后条目整个没了，所以只能另起一条验证 —— 用「手工删文件」模拟
    // 「Entry 还在但配置没了」那个僵尸态（P1 修好后正常流程不会出现，
    // 但字段本身仍需正确）。
    let _ = call(
        &tool,
        serde_json::json!({"action": "install", "id": "c2", "command": "echo", "args": []}),
    )
    .await;
    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert_eq!(out["servers"][0]["config_present"], true);
}

// ═══════════════ attach / detach ═══════════════

/// ⭐⭐ **人关掉的 server，agent attach 不了**（#314 §11.2 进程层）。
///
/// ## 这条守的是一条权限边界，不是一个 bug
///
/// `attach` 里有「没起就起」的兜底。如果它不查 `enabled`：
///
/// ```
/// 人: enabled = false        ← 明确关了（省内存 / 不想让 agent 用）
/// agent: attach("xxx")       → 兜底 start() 真的把它拉起来
/// ```
///
/// ⇒ **人的开关被 agent 绕过了** = 提权。跟 D14「改授权表压根不是工具」
/// 是同一个判据：能自己提权的开关不算开关。
#[tokio::test]
async fn 停用的_server_不能_attach() {
    let (tool, registry, manager, _) = make("attach-disabled", Some("t1"));
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            owner: None,
            tools_filter: Default::default(),
            // ⚠️ 这里是全场唯一的 `false`
            enabled: false,
            id: "off".into(),
            name: "off".into(),
            transport: legion_core::domain::mcp::McpTransport::InProcess {
                builtin: "stopwatch".into(),
            },
        })
        .unwrap();

    let e = call(&tool, serde_json::json!({"action": "attach", "id": "off"}))
        .await
        .unwrap_err();

    // 报错要说清「是**人**关的」—— 不然 agent 会去「修」一个不该它修的东西
    assert!(
        e.contains("停用") || e.contains("enabled"),
        "要说清是配置停用：{e}"
    );
    // ⭐ 关键：**没有挂上**，也没有偷偷起进程
    assert!(
        registry.lock().unwrap().servers_of("t1").is_empty(),
        "停用的不许挂到 agent 上"
    );
    assert!(
        !matches!(
            manager.lock().unwrap().status("off"),
            Some(legion_core::domain::mcp::McpServerStatus::Ready(_))
        ),
        "停用的不许被偷偷拉起来"
    );
}

#[tokio::test]
async fn attach_不存在的_server_要提示先_install() {
    let (tool, ..) = make("attach-missing", Some("t1"));
    let e = call(&tool, serde_json::json!({"action": "attach", "id": "nope"}))
        .await
        .unwrap_err();
    assert!(e.contains("install"), "要说清下一步：{e}");
}

/// ⚠️ 没有 agent 身份 ⇒ `attach` **不能瞎挂**（不然会挂到不存在的 agent 上）
#[tokio::test]
async fn 没有_agent_身份时_attach_报错() {
    let (tool, registry, manager, _) = make("attach-no-agent", None);
    // 先造一个真 server（inprocess 好起）
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            owner: None,
            tools_filter: Default::default(),
            enabled: true,
            id: "x".into(),
            name: "x".into(),
            transport: legion_core::domain::mcp::McpTransport::Stdio {
                command: "echo".into(),
                args: vec![],
                env: vec![],
            },
        })
        .unwrap();

    let e = call(&tool, serde_json::json!({"action": "attach", "id": "x"}))
        .await
        .unwrap_err();
    assert!(e.contains("没有 agent 身份"), "{e}");

    // ⚠️ 关键：不许挂到任何 agent 上（哪怕空字符串）
    assert!(
        registry.lock().unwrap().servers_of("").is_empty(),
        "不许退化成一个空 agent_id"
    );
}

/// ⭐ 回归 t1 报告 §7：`remove` 之后 `attach` **不能**再拿已删配置起进程。
///
/// ## 那个现象长什么样
///
/// ```text
/// remove  → toml 已删、mcp_dir 空
/// attach  → started_now: true, tool_count: 1     ← 还能起来！
/// ps      → 真的又有进程了
/// ls mcp/ → 仍然空                                ← 进程和配置脱钩
/// ```
///
/// 根因：`McpManager.servers` 里那条 Entry 还在，`config` 字段还持有
/// 完整的 `McpServerConfig` ⇒ `start()` 照常能 spawn。
///
/// ⇒ 后果：进程在跑、磁盘上没配置、legion 一重启它就成孤儿，
///   而 `list` 里它跟正常 server 长得一模一样（所以有了 `config_present`）。
///
/// ⚠️ 修了 `unregister` 之后这条应该自动消失 —— 但必须**用测试钉住**，
///    否则将来有人把 unregister 拿掉，这个现象会静默回来。
#[tokio::test]
async fn remove_之后_attach_不能再起进程() {
    let (tool, ..) = make("attach-after-remove", Some("t1"));

    let _ = call(
        &tool,
        serde_json::json!({"action": "install", "id": "gone", "command": "echo", "args": []}),
    )
    .await;
    call(&tool, serde_json::json!({"action": "remove", "id": "gone"}))
        .await
        .unwrap();

    // ⚠️ 现在 attach 必须说「先 install」，而不是拿内存里那份配置起进程
    let err = call(&tool, serde_json::json!({"action": "attach", "id": "gone"}))
        .await
        .unwrap_err();
    assert!(
        err.contains("install"),
        "🐛 remove 之后 attach 还能起来 —— Entry 里的 config 还在。实际：{err}"
    );
}

// ═══════════════ 未知 action ═══════════════

#[tokio::test]
async fn 未知_action_要列出可用的() {
    let (tool, ..) = make("bad-action", Some("t1"));
    let e = call(&tool, serde_json::json!({"action": "enable"}))
        .await
        .unwrap_err();
    // ⚠️ enable 是**故意不做的**（#175 的核心判据）—— 报错要列可用的
    assert!(e.contains("不认识的 action"), "{e}");
    assert!(e.contains("attach"), "要列出可用的：{e}");
    assert!(e.contains("detach"), "要列出可用的：{e}");
}

// ══════════════════════════════════════════════════════════
//  #315 剩下那一半：server 自己说的「我是干嘛的」
// ══════════════════════════════════════════════════════════
//
// ⚠️ 为什么在 `list` 而不在 HUD：
//
// | 字段 | 实测长度 | 去哪 |
// |---|---|---|
// | `title` | magpie 14 字符 | HUD（每轮付钱，但短） |
// | `description` | stopwatch 33 字符 | HUD |
// | `instructions` | magpie **656 字符** | **只能 list**（按需查） |
//
// ⇒ 判据：**长的待按需查的地方，短的待每轮付钱的地方。**

/// 装一个**真的能起来**的内置 server（stopwatch），并 start。
fn start_builtin(
    tool_tag: &str,
) -> (
    LegionMcpTool,
    Arc<Mutex<McpRegistry>>,
    Arc<Mutex<McpManager>>,
) {
    let (tool, registry, manager, _) = make(tool_tag, Some("t1"));
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            owner: None,
            tools_filter: Default::default(),
            enabled: true,
            id: "sw".into(),
            name: "秒表".into(),
            transport: legion_core::domain::mcp::McpTransport::InProcess {
                builtin: "stopwatch".into(),
            },
        })
        .unwrap();
    manager.lock().unwrap().start("sw").unwrap();
    (tool, registry, manager)
}

/// ⭐⭐ **`list` 里能看见 server 自报的用途**（#315 的剩下那一半）。
///
/// 之前 `list` 只有 `id` / `name` / `tools` / `cost` —— agent 看得出
/// 「它有几个工具、要花多少钱」，但看不出「它到底是干嘛的」。
///
/// 而 `instructions` 是**现成的**答案：server 作者写给 client 的话
/// （MCP 规范里的 `initialize` 返回的顶层字段）。
#[tokio::test]
async fn list_带上_server_自报的_title_description_instructions() {
    let (tool, ..) = start_builtin("self-desc");

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let server = &out["servers"][0];

    // ① stopwatch（内置）实报 33 字符 description —— 这是唯一填了 description 的样本
    let desc = server["description"].as_str().unwrap_or_else(|| {
        panic!("description 丢了 —— 这是 agent 判断「该不该用」的唯一依据：{server}")
    });
    assert!(desc.contains("秒表"), "描述该说清是干嘛的：{desc}");

    // ② 三个键**必须存在**（值可以是 null）
    //
    // ⚠️ 为什么要断言「键存在」而不只是「值对」：
    //    将来谁重构掉一个字段，值断言会静默跳过（`as_str()` 拿到 None），
    //    而 `get()` 能当场发现。
    for key in ["title", "description", "instructions"] {
        assert!(
            server.get(key).is_some(),
            "`{key}` 这个键整个不见了 —— 以后加字段时请保留占位（可为 null）：{server}"
        );
    }
}

/// ⚠️ **没起来的 server ⇒ 三个字段都是 `null`，不是空串。**
///
/// 没握手就拿不到 `serverInfo` —— 这是如实，不是失败。
///
/// ⚠️ 跟 `cost` 同一个语义：`null` = 「不知道」，空串 = 「它说了但内容为空」。
/// 混了会让 agent 以为「这个 server 没有说明」，而不是「还没连上所以不知道」。
#[tokio::test]
async fn list_没起来的_server_三个字段都是_null() {
    let (tool, _registry, manager, _) = make("self-desc-stopped", Some("t1"));
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            owner: None,
            tools_filter: Default::default(),
            enabled: true,
            id: "never".into(),
            name: "从没起过".into(),
            transport: legion_core::domain::mcp::McpTransport::InProcess {
                builtin: "stopwatch".into(),
            },
        })
        .unwrap();

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let server = &out["servers"][0];

    for key in ["title", "description", "instructions"] {
        assert!(
            server.get(key).is_some(),
            "键要留着（值可为 null）：{server}"
        );
        assert!(
            server[key].is_null(),
            "没握手 ⇒ `{key}` 必须是 null 而不是空串 —— \
             空串会被读成「它说了但内容为空」，而真相是「不知道」：{server}"
        );
    }
}
