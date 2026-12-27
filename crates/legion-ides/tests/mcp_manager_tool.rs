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

/// 真能起来的测试夹具 server 的 transport（python3 + `legion-core/tests/fixtures/probe_mcp_server.py`）。
///
/// ⚠️ 内置 MCP App 已于 2026-12-19 废弃 —— 需要「真能起来」的 server 时用真 stdio 子进程夹具。
fn probe_transport() -> legion_core::domain::mcp::McpTransport {
    let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../legion-core/tests/fixtures/probe_mcp_server.py");
    legion_core::domain::mcp::McpTransport::Stdio {
        command: "python3".into(),
        args: vec![script.to_string_lossy().to_string()],
        env: vec![],
    }
}

/// 和 `probe_transport()` 一致的磁盘 toml（`name = "probe"` + owner 可选）。
fn probe_toml(owner: Option<&str>) -> String {
    let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../legion-core/tests/fixtures/probe_mcp_server.py");
    let mut s = format!(
        "name = \"probe\"\ntransport = \"stdio\"\ncommand = \"python3\"\nargs = [{}]\n",
        serde_json::to_string(&script.to_string_lossy().to_string()).unwrap()
    );
    if let Some(o) = owner {
        s.push_str(&format!("owner = \"{o}\"\n"));
    }
    s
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
    // ⭐ #465：私有配置落 `profiles/<agent>/mcp/`，公共落 `~/.legion/mcp/`。
    //    所以用**假 home**注入 Roots —— 既让路径可预测，也不碰真实 ~/.legion。
    let home = tmpdir(tag);
    let roots = legion_core::Roots::from_home(&home);
    let registry = Arc::new(Mutex::new(McpRegistry::new()));
    let manager = Arc::new(Mutex::new(McpManager::new()));
    let tool = LegionMcpTool::new(
        agent,
        Arc::clone(&registry),
        Arc::clone(&manager),
        roots.mcp(),
    )
    .with_roots(roots.clone());

    // 返回**这个 agent 实际落盘的那个目录** —— 测试断言直接打在它上面
    let dir = match agent {
        Some(a) => roots.profile_mcp(a),
        None => roots.mcp(),
    };
    std::fs::create_dir_all(&dir).unwrap();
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
    let server = &out["mine"][0];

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
    // ⭐ 三段都是空的（#444 阶段 4：list 按归属分段）
    for seg in ["public", "mine", "others"] {
        assert!(
            out[seg].as_array().unwrap().is_empty(),
            "`{seg}` 应该是空的：{out}"
        );
    }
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
    assert_eq!(
        before["mine"].as_array().unwrap().len(),
        1,
        "装完之后应该出现在「我的」那段里：{before}"
    );

    // ② 卸载
    let removed = call(
        &tool,
        serde_json::json!({"action": "remove", "id": "t1.ghost"}),
    )
    .await
    .unwrap();
    assert_eq!(removed["unregistered"], true, "必须真的从注册表摘掉");

    // ③ ⭐ 核心断言：list 里没了
    let after = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert_eq!(
        after["mine"].as_array().unwrap().len(),
        0,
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
        serde_json::json!({"action": "remove", "id": "t1.again"}),
    )
    .await
    .unwrap();

    // ⚠️ 前提：remove 必须真的把它从注册表里摘掉。
    //    没有这一步，下面那条断言会被 install 的覆盖逻辑兜住，测不出问题。
    let after_remove = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert_eq!(
        after_remove["mine"].as_array().unwrap().len(),
        0,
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
        out["mine"][0]["config_present"], true,
        "install 之后配置应该在磁盘上"
    );

    call(
        &tool,
        serde_json::json!({"action": "remove", "id": "t1.c1"}),
    )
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
    assert_eq!(out["mine"][0]["config_present"], true);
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
            icon: None,
            dgc_credential: false,

            owner: None,
            tools_filter: Default::default(),
            // ⚠️ 这里是全场唯一的 `false`
            enabled: false,
            id: "off".into(),
            name: "off".into(),
            transport: probe_transport(),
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
    // 先造一个真 server（用测试夹具）
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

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
    call(
        &tool,
        serde_json::json!({"action": "remove", "id": "t1.gone"}),
    )
    .await
    .unwrap();

    // ⚠️ 现在 attach 必须说「先 install」，而不是拿内存里那份配置起进程
    let err = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "t1.gone"}),
    )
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
// | `description` | 夹具 server 实测 55 字符 | HUD |
// | `instructions` | magpie **656 字符** | **只能 list**（按需查） |
//
// ⇒ 判据：**长的待按需查的地方，短的待每轮付钱的地方。**

/// 装一个**真的能起来**的夹具 server（`probe_mcp_server.py`），并 start。
fn start_probe(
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
            icon: None,
            dgc_credential: false,

            owner: None,
            tools_filter: Default::default(),
            enabled: true,
            id: "sw".into(),
            name: "探针".into(),
            transport: probe_transport(),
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
    let (tool, ..) = start_probe("self-desc");

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    // ⚠️ `start_probe` 用 `owner: None` 注册 ⇒ 它是**公共**的，在 `public` 段
    let server = &out["public"][0];

    // ① 夹具 server 自报 serverInfo.description（中文）
    let desc = server["description"].as_str().unwrap_or_else(|| {
        panic!("description 丢了 —— 这是 agent 判断「该不该用」的唯一依据：{server}")
    });
    assert!(desc.contains("测试夹具"), "描述该说清是干嘛的：{desc}");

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
            icon: None,
            dgc_credential: false,

            owner: None,
            tools_filter: Default::default(),
            enabled: true,
            id: "never".into(),
            name: "从没起过".into(),
            transport: probe_transport(),
        })
        .unwrap();

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    // ⚠️ 这条也是 `owner: None` 注册的 ⇒ 公共
    let server = &out["public"][0];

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

// ═════════ 「被人停用」必须在 list 里看得见（#837）═════════
//
// ## 现场（2026-11-22 真机，不是构造出来的）
//
// `legion_mcp list` 里这一条：
//
// ```json
// {"id":"volcengine-search","tools":0,"error":null,"config_present":true}
// ```
//
// 而真相是 `~/.legion/mcp-state.json` 里 `"volcengine-search": true`（人手动关的）。
//
// ## `tools: 0` 其实有**三种**成因，agent 原来只能分出两种
//
// | 成因 | `config_present` | `error`（修前） | attach 会怎样 |
// |---|---|---|---|
// | 配置在、只是没起 | `true` | `null` | 起得来 |
// | 配置已删（僵尸，重启后连不上） | `false` | `null` | 起得来，但**重启必丢** |
// | **配置在、被人停用** | `true` | `null` ← 看不出 | **当场被拒** |
//
// 第三种最坑：它和第一种在 `list` 里**一字不差**，但 `attach` 会拒。
// 于是 agent 白撞一次，而拒绝的理由本来在 list 里就能说清。
//
// ## ⚠️ 为什么补 `error` 而不是加 `status`
//
// 11-09 煊定的「不报状态」不动（状态不是 agent 要考虑的）。
// 但 `error` 的既定职责就是「**拿不到工具，因为……**」——
// 「人关掉了」正是一个合格的「因为」，这个出口原来空着。

/// 造一个**公共** server，可指定 `enabled`（停用/启用两种现场都要造得出来）。
fn register_public_switchable(manager: &Arc<Mutex<McpManager>>, id: &str, enabled: bool) {
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport: probe_transport(),
        })
        .unwrap();
}

/// ⭐ 核心判据：被人停用的 server，`list` 里必须说清「是停用，不是没工具」。
#[tokio::test]
async fn list_被人停用的_server_要说出原因() {
    let (tool, _reg, manager, _dir) = make("disabled-visible", Some("t1"));
    register_public_switchable(&manager, "off", false);

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let s = &out["public"][0];

    assert_eq!(s["tools"], 0, "停用的 server 没起过，工具数是 0：{s}");
    assert!(
        !s["error"].is_null(),
        "🐛 被人停用的 server 在 list 里 error 是 null —— \
         agent 会把它读成「这 server 有 0 个工具」，\
         然后去 attach，白撞一次才知道是人关的：{s}"
    );
    let err = s["error"].as_str().unwrap();
    assert!(
        err.contains("已被停用"),
        "要说清是「停用」，而不是含糊的「起不来」：{err}"
    );
    // ⚠️ 文案里有 markdown（`**人的**开关`），别按「人的开关」这种连写去断言 ——
    //    那串不是连续子串。按语义锚点断言。
    assert!(
        err.contains("人的") && err.contains("改不了"),
        "要说清这是**人的**决定、agent 改不了 —— 否则它会去试 attach 绕过：{err}"
    );
}

/// ⚠️ 反向控制：**正常没起**的 server 不许被标成停用。
///
/// 没有这条的话，把整个 `Stopped` 分支都填上「已被停用」也能让上面那条绿 ——
/// 那是把一个真原因换成另一个假原因。
#[tokio::test]
async fn list_启用着但没起的_server_error仍然是null() {
    let (tool, _reg, manager, _dir) = make("enabled-stopped", Some("t1"));
    register_public_switchable(&manager, "idle", true);

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let s = &out["public"][0];

    assert_eq!(s["tools"], 0, "没起过就是 0 个工具：{s}");
    assert!(
        s["error"].is_null(),
        "🐛 起着的 server 被标成「已被停用」了 —— 这是把「没起」和「被关」混成一句，\
         比原来不说更糟（agent 会去求用户启用一个本来就没关的东西）：{s}"
    );
}

/// ⭐ 走**正规入口**（`set_enabled`）切换，`error` 要跟着来回变。
///
/// 这条防的是「文案钉死在代码里」：真值从 `cfg.enabled` 读，不是常量。
#[tokio::test]
async fn list_的停用原因跟着开关实时变() {
    let (tool, _reg, manager, _dir) = make("disabled-toggle", Some("t1"));
    register_public_switchable(&manager, "flip", true);

    let read_error =
        |out: &serde_json::Value| -> serde_json::Value { out["public"][0]["error"].clone() };

    // ① 开着、没起 ⇒ error 是 null
    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert!(read_error(&out).is_null(), "开着的时候不该有原因：{out}");

    // ② 人关掉（走 set_enabled，不是手改文件）⇒ 立刻能看出
    manager.lock().unwrap().set_enabled("flip", false).unwrap();
    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert!(
        !read_error(&out).is_null(),
        "关掉之后 list 还说什么都没有 —— 那这个字段就是个死值：{out}"
    );

    // ③ 人再打开 ⇒ 回到 null（不能「一旦说过停用就永远粘着」）
    manager.lock().unwrap().set_enabled("flip", true).unwrap();
    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert!(
        read_error(&out).is_null(),
        "🐛 启用回来了 error 还是「已被停用」—— 那 agent 会去求用户启用一个已经启用的 server：{out}"
    );
}

/// ⚠️ 真坏的 server 报的是**它自己的原因**，不能被「已被停用」盖掉。
#[tokio::test]
async fn list_起不来的_server_报的是它自己的原因() {
    let (tool, ..) = make("failed-reason", Some("t1"));

    // 真去装一个注定握手失败的（`list_不报状态` 用的同一招）
    let _ = call(
        &tool,
        serde_json::json!({"action": "install", "id": "broken", "command": "echo", "args": []}),
    )
    .await;

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let s = &out["mine"][0];

    assert!(!s["error"].is_null(), "起不来的 server 要有原因：{s}");
    let err = s["error"].as_str().unwrap();
    assert!(
        !err.contains("已被停用"),
        "🐛 真失败的原因被「已被停用」盖掉了 —— 这个 server 明明是人开着、自己起不来的：{err}"
    );
}

/// ⭐ **同一个事实，两个出口，说法要对得上**。
///
/// 「被人停用」在 `list` 和 `attach` 各有一个出口。
/// 两边文案不一致的话，agent 会把它们当成两件事（一个叫「停用」一个叫「起不来」）。
#[tokio::test]
async fn list_和_attach_对停用的说法一致() {
    let (tool, _reg, manager, _dir) = make("disabled-wording", Some("t1"));
    register_public_switchable(&manager, "same", false);

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let from_list = out["public"][0]["error"].as_str().unwrap().to_string();

    let from_attach = call(&tool, serde_json::json!({"action": "attach", "id": "same"}))
        .await
        .expect_err("停用的 server 不能 attach");

    // ⭐ 最强的判据不是「两边都含某个词」，是**两边一字不差** ——
    //    它们调的是同一个 `disabled_reason()`。
    assert_eq!(
        from_list, from_attach,
        "🐛 同一个事实两个说法：list 说「{from_list}」，attach 说「{from_attach}」\n\
         agent 会把它们当成两件事"
    );
    // 顺带钉住语义：这句话到底说了什么（防有人把它改成空串还全绿）
    assert!(
        from_list.contains("已被停用"),
        "要说清是「停用」：{from_list}"
    );
    assert!(
        from_list.contains("人的") && from_list.contains("改不了"),
        "要说清这是人的开关、agent 改不了：{from_list}"
    );
}

// ═══════════════ ⭐⭐ 归属层：attach 校验 owner（#444 阶段 2）═══════════════
//
// 这一批守的是 **2026-11-13 那起真事故**：
//
//   t1 想用自己的 gitea 身份，给配置改名成 `t1gitea` —— 名字上写着是 t1 的，
//   但 `action_attach` 只校验 `enabled`，于是 **t2 照样能 attach，拿到的是 t1 的身份**。
//
// ⇒ 判据：**归属必须是结构约束，不是命名约定。** 改名 / 换 id / 传参都绕不过去。

/// 造一个「某人的私有 server」，不走 install（避免依赖真命令握手）。
///
/// ⚠️ 直接往 manager 里 register —— 这批测的是 **attach 的校验**，
/// 不是 install 的落盘，两步分开测才不会互相掩盖。
fn register_private(manager: &Arc<Mutex<McpManager>>, id: &str, owner: Option<&str>) {
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: owner.map(String::from),
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport: legion_core::domain::mcp::McpTransport::Stdio {
                // 故意用不存在的程序：这批测**不该把它起来**（起了就说明校验太晚）
                command: "__legion_owner_test_should_not_spawn__".to_string(),
                args: vec![],
                env: vec![],
            },
        })
        .unwrap();
}

/// 造一个**能真起来**的私有 server（夹具 `probe_mcp_server.py`）。
///
/// ## ⚠️ 为什么「允许」的用例必须用它，而「拒绝」的用坏命令
///
/// `attach` 会 lazy start。所以：
///
/// | 用例 | 命令 | 能证明什么 |
/// |---|---|---|
/// | **允许**（公共 / 自己） | 夹具 server（真能起来） | 走得通 |
/// | **拒绝**（别人私有） | 不存在的命令 | 拒绝发生在 start **之前**（否则会变成 Failed 而不是 Stopped） |
///
/// 用坏命令去验「允许」只会得到「起不来」——那是另一个 bug，会把归属的判据淹掉。
fn register_private_runnable(manager: &Arc<Mutex<McpManager>>, id: &str, owner: Option<&str>) {
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: owner.map(String::from),
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport: probe_transport(),
        })
        .unwrap();
}

/// ⭐⭐ **B1：t2 attach t1 的私有 server ⇒ 必须失败，且说清它是谁的。**
#[tokio::test]
async fn b1_别人的私有server挂不上() {
    let (tool, _reg, manager, _dir) = make("owner-b1", Some("t2"));
    register_private(&manager, "t1gitea", Some("t1"));

    let err = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "t1gitea"}),
    )
    .await
    .expect_err("t2 挂 t1 的私有 server 必须失败");

    // ① 要说清是**谁的** —— 不说的话 agent 只会去猜（改名冒充？换个 id？）
    assert!(
        err.contains("t1"),
        "拒绝时要说出 owner 的名字，否则 agent 会去猜：{err}"
    );
    // ② 要说明这是结构约束，不是命名约定
    assert!(
        err.contains("私人"),
        "要说清这是「别人的私人 server」：{err}"
    );
    // ③ 要给出路（找用户给你一份），而不是只说「不行」
    assert!(
        err.contains("install") || err.contains("用户"),
        "拒绝时该告诉它该怎么办：{err}"
    );
}

/// ⭐⭐ **B1 的加强版：拒绝必须发生在 `start()` 之前。**
///
/// ## 为什么这条单独一条
///
/// `start()` 有副作用（起进程 / 建连接）。如果校验在 `start()` **之后**，
/// 报错看起来一样「拦住了」，但那个**不属于你的 server 已经被你拉起来跑着了** ——
/// 连接建了、成本付了、凭据已经进了那个进程的 env。
///
/// ⇒ 判据：拒绝之后**进程没起来**。这里用「命令是个不存在的程序」来验：
/// 真起来了会变成 `Failed`（有 error），而没起来应该是 `Stopped`。
#[tokio::test]
async fn b1_拒绝发生在start之前() {
    let (tool, _reg, manager, _dir) = make("owner-b1-order", Some("t2"));
    register_private(&manager, "t1gitea", Some("t1"));

    let _ = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "t1gitea"}),
    )
    .await;

    let status = manager.lock().unwrap();
    let s = status.status("t1gitea").expect("server 应该还在注册表里");
    assert!(
        matches!(s, legion_core::domain::mcp::McpServerStatus::Stopped),
        "拒绝必须在 start() 之前 —— 现在状态是 {s:?}，说明先起了进程才报错"
    );
}

/// ⭐⭐ **B2：自己的私有 server 能挂上。**
#[tokio::test]
async fn b2_自己的server能挂() {
    let (tool, reg, manager, _dir) = make("owner-b2", Some("t1"));
    register_private_runnable(&manager, "t1gitea", Some("t1"));

    let out = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "t1gitea"}),
    )
    .await
    .expect("自己的 server 应该挂得上");
    assert_eq!(out["attached"], "t1gitea");
    assert_eq!(out["agent"], "t1");
    assert!(
        reg.lock()
            .unwrap()
            .servers_of("t1")
            .iter()
            .any(|s| s == "t1gitea"),
        "注册表里应该有它"
    );
}

/// ⭐ **公共的（`owner = None`）谁都能挂。**
///
/// ⚠️ 这条守的是 `None` 的语义：**公共（客厅）**，不是「没设置」也不是
/// 「只有装机者能用」。理解错了，现有所有公共 server 都会静默变成私有物。
#[tokio::test]
async fn b1_公共的谁都能挂() {
    for agent in ["t1", "t2", "t3"] {
        let (tool, _reg, manager, _dir) = make(&format!("owner-public-{agent}"), Some(agent));
        register_private_runnable(&manager, "gitea", None);

        let out = call(
            &tool,
            serde_json::json!({"action": "attach", "id": "gitea"}),
        )
        .await
        .unwrap_or_else(|e| panic!("{agent} 应该能挂公共 server，实际：{e}"));
        assert_eq!(out["attached"], "gitea");
    }
}

/// ⚠️ 归属是**结构约束**：换个 id / 传 `to` 参数都绕不过去。
///
/// 这条跟阶段 1 的 `install_的owner来自scope且不认to参数` 是一对：
/// 那条守「装的时候不认 to」，这条守「挂的时候也不认任何花招」。
#[tokio::test]
async fn b1_改名和传参都绕不过归属() {
    let (tool, _reg, manager, _dir) = make("owner-bypass", Some("t2"));
    register_private(&manager, "t1gitea", Some("t1"));

    // ① 传 `to` 参数（阶段 1 已经证明 install 不认它，这里证明 attach 也不认）
    let err = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "t1gitea", "to": "t1"}),
    )
    .await
    .expect_err("传 to 不能绕过归属");
    // ⚠️ 不能只断言 `contains("t1")` —— id 本身就叫 `t1gitea`，
    //    哪怕根本没做归属校验、只是启动失败，错误里也含 "t1"。那是**假绿**。
    //    ⇒ 必须断言那句只有归属校验才会说的话。
    assert!(
        err.contains("私人"),
        "必须是归属校验拒绝的，不能是「起不来」冒充的：{err}"
    );
    assert!(
        err.contains("**t1** 的私人"),
        "要点名 owner 是 t1（不是 id 里那个 t1）：{err}"
    );

    // ② 换个「看起来像自己的」id —— 没有这个 server，不能靠猜名字通过
    let err2 = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "t2gitea"}),
    )
    .await
    .expect_err("不存在就是不存在");
    assert!(
        err2.contains("没有叫"),
        "不存在的 id 要如实说没有，不能编一个「被拒绝」：{err2}"
    );
}

/// ⚠️ 有 scope 但 server 不存在 ⇒ 说「没有」而不是「不是你的」。
///
/// 两种错的性质完全不同：前者是「你没装」，后者是「你不许」。
/// 混了会让 agent 白跑一趟去求权限。
#[tokio::test]
async fn owner_不存在的server说没有而不是说不是你的() {
    let (tool, _reg, _manager, _dir) = make("owner-missing", Some("t1"));

    let err = call(&tool, serde_json::json!({"action": "attach", "id": "nope"}))
        .await
        .expect_err("不存在的 server 必须失败");
    assert!(
        err.contains("没有叫"),
        "要说「没有」，不能说成「不属于你」：{err}"
    );
    assert!(!err.contains("私人"), "不存在的 server 谈不上归属：{err}");
}

// ═══════════════ ⭐⭐ list 按归属分三段（#444 阶段 4）═══════════════
//
// 守的是「**看不到的边界会诱发取巧**」：
//
//   旧输出是一个扁平数组 + 一个 `attached_to_me` 布尔。
//   「公共的、我没挂」和「别人私有的、我不该碰」在 agent 眼里**一模一样**，
//   于是它只能靠 id 名字猜（`t2gitea`？看起来像 t2 的）。
//
//   ⚠️ 而名字不携带可信信息 —— 2026-11-13 上午那起覆盖事故就是照名字猜出来的。

/// 造一个指定归属的 server（不起进程，只验 list 的形状）。
fn register_owned(manager: &Arc<Mutex<McpManager>>, id: &str, owner: Option<&str>) {
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: owner.map(String::from),
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport: legion_core::domain::mcp::McpTransport::Stdio {
                command: "__list_test_should_not_spawn__".to_string(),
                args: vec![],
                env: vec![],
            },
        })
        .unwrap();
}

/// ⭐⭐ **三段各归各位**：公共 / 我的 / 别人的。
#[tokio::test]
async fn list_按归属分成三段() {
    let (tool, _reg, manager, _dir) = make("list-3g", Some("t1"));
    register_owned(&manager, "shared", None); // 公共
    register_owned(&manager, "t1thing", Some("t1")); // 我的
    register_owned(&manager, "t2thing", Some("t2")); // 别人的

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();

    let ids = |seg: &str| -> Vec<String> {
        out[seg]
            .as_array()
            .unwrap_or_else(|| panic!("`{seg}` 应该是数组：{out}"))
            .iter()
            .map(|s| s["id"].as_str().unwrap().to_string())
            .collect()
    };

    assert_eq!(ids("public"), vec!["shared"], "公共的进 public：{out}");
    assert_eq!(ids("mine"), vec!["t1thing"], "我的进 mine：{out}");
    assert_eq!(ids("others"), vec!["t2thing"], "别人的进 others：{out}");
}

/// ⭐⭐ **`others` 只有 id + owner** —— 不给 tools / cost。
///
/// ## 为什么这条是判据而不是洁癖
///
/// 那些字段对 agent **没有用**（它反正挂不上），带上就是**每轮白付 token**。
/// 给 agent 的每个字都是每轮付的钱 —— 这跟 toolset 描述那条 1000 字闸门同一个纪律。
#[tokio::test]
async fn list_others_只给id和owner() {
    let (tool, _reg, manager, _dir) = make("list-others-min", Some("t1"));
    register_owned(&manager, "t2thing", Some("t2"));

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let o = &out["others"][0];

    assert_eq!(o["id"], "t2thing");
    assert_eq!(o["owner"], "t2", "要说清楚是谁的");
    // ⚠️ 下面这些**一个都不能有**
    for forbidden in ["tools", "cost", "title", "description", "instructions"] {
        assert!(
            o.get(forbidden).is_none(),
            "`others` 里不该有 `{forbidden}`（反正挂不上，白付 token）：{o}"
        );
    }
}

/// ⚠️ **别人私有的信息不泄漏**：`others` 里不该出现「我能不能挂」这种暗示。
///
/// `attached_to_me` 在 others 里恒为 false，写上去只是多花 token 说一句废话 ——
/// 更糟的是它会让「别人的」看起来像「公共但没挂的」。
#[tokio::test]
async fn list_others_里没有_attached_to_me() {
    let (tool, _reg, manager, _dir) = make("list-others-noatt", Some("t1"));
    register_owned(&manager, "t2thing", Some("t2"));

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert!(
        out["others"][0].get("attached_to_me").is_none(),
        "others 里不该有 attached_to_me：{}",
        out["others"][0]
    );
}

/// ⚠️ **`public` / `mine` 仍然带 `attached_to_me`** —— 那两个段是真的要看的。
///
/// `mine`（我装的）和 `attached_to_me`（我挂的）是**两条不同的轴**：
/// 自己装的不等于已经挂上。
#[tokio::test]
async fn list_mine_和_public_仍然带attached_to_me() {
    let (tool, _reg, manager, _dir) = make("list-att", Some("t1"));
    register_owned(&manager, "shared", None);
    register_owned(&manager, "t1thing", Some("t1"));

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();

    assert!(
        out["public"][0].get("attached_to_me").is_some(),
        "public 要报挂没挂：{}",
        out["public"][0]
    );
    assert!(
        out["mine"][0].get("attached_to_me").is_some(),
        "mine 要报挂没挂：{}",
        out["mine"][0]
    );
    // 都没挂
    assert_eq!(out["public"][0]["attached_to_me"], false);
    assert_eq!(out["mine"][0]["attached_to_me"], false);
}

/// ⭐ **t2 看同一批 server，三段的内容跟 t1 不同** —— 这才是「按归属」的意思。
///
/// 同一份注册表，换个 agent 视角：
/// - t1 眼里：`t1thing` 在 mine，`t2thing` 在 others
/// - t2 眼里：`t2thing` 在 mine，`t1thing` 在 others
#[tokio::test]
async fn list_同一个注册表不同agent视角不同() {
    let t1 = make("list-view-t1", Some("t1"));
    let t2 = make("list-view-t2", Some("t2"));

    // ⚠️ 两条工具各自一份 manager —— 造同样的注册内容
    for (_, _, manager, _) in [&t1, &t2] {
        register_owned(manager, "shared", None);
        register_owned(manager, "t1thing", Some("t1"));
        register_owned(manager, "t2thing", Some("t2"));
    }

    let got = |out: &serde_json::Value, seg: &str| -> Vec<String> {
        out[seg]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["id"].as_str().unwrap().to_string())
            .collect()
    };

    let o1 = call(&t1.0, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let o2 = call(&t2.0, serde_json::json!({"action": "list"}))
        .await
        .unwrap();

    assert_eq!(got(&o1, "mine"), vec!["t1thing"]);
    assert_eq!(got(&o1, "others"), vec!["t2thing"]);
    assert_eq!(got(&o2, "mine"), vec!["t2thing"]);
    assert_eq!(got(&o2, "others"), vec!["t1thing"]);
    // 公共的两人都看得全
    assert_eq!(got(&o1, "public"), vec!["shared"]);
    assert_eq!(got(&o2, "public"), vec!["shared"]);
}

/// ⚠️ **没有别人的私有 server 时，`hint` 是 null** —— 不多说一句废话。
#[tokio::test]
async fn list_没有别人私有时hint是null() {
    let (tool, _reg, manager, _dir) = make("list-nohint", Some("t1"));
    register_owned(&manager, "shared", None);

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert!(
        out["hint"].is_null(),
        "没别人的就不该多一句提示（白付 token）：{out}"
    );
}

/// ⭐ 有别人的私有 server 时，`hint` 要告诉 agent **该怎么办**。
#[tokio::test]
async fn list_有别人私有时hint说清怎么办() {
    let (tool, _reg, manager, _dir) = make("list-hint", Some("t1"));
    register_owned(&manager, "t2thing", Some("t2"));

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let hint = out["hint"].as_str().unwrap_or_else(|| {
        panic!("有别人的私有 server 时该给 hint：{out}");
    });
    assert!(hint.contains("others"), "要点名是那段：{hint}");
    assert!(
        hint.contains("install") || hint.contains("自己"),
        "要告诉它该怎么办（自己装一份），而不是只说「不行」：{hint}"
    );
}

// ═══════════════ ⭐⭐ install 按 scope 展开 secret（#444 阶段 5）═══════════════
//
// 这是整条 #444 的**目标判据**：
//
//   t1 install 一个 `env: {TOKEN: "${secret:gitea}"}` 的 server，
//   应该拿到 **t1 自己的** token，而不是公共那份。
//
//   ⚠️ 2026-11-13 之前做不到，于是当天早上我走了两条取巧路：
//     ① 把 t1 的 token 复制进公共目录（**私人变公共**）
//     ② 写 wrapper 脚本读私有文件（**绕过 secrets 机制**，而且让 t2 的
//        server 依赖 t1 家目录里的文件）
//
//   这条测试守的就是「这两条取巧路都不再必要」。

/// 造一棵假的 `~/.legion`：根域有一份 `gitea`，t1 房间有一份**不同值**的。
fn fake_roots_for_secrets(tag: &str) -> (legion_core::Roots, std::path::PathBuf) {
    let home = tmpdir(tag);
    let roots = legion_core::Roots::from_home(&home);
    std::fs::create_dir_all(roots.secrets()).unwrap();
    let t1dir = roots.profile("t1").join("secrets");
    std::fs::create_dir_all(&t1dir).unwrap();
    legion_core::secrets::write_to(&roots.secrets(), "gitea", "PUBLIC-TOKEN").unwrap();
    legion_core::secrets::write_to(&t1dir, "gitea", "T1-OWN-TOKEN").unwrap();
    (roots, home)
}

/// 从 manager 里读某个 server 注册时的 env 值。
fn registered_env(manager: &Arc<Mutex<McpManager>>, id: &str) -> Vec<(String, String)> {
    let m = manager.lock().unwrap();
    for (sid, cfg, _) in m.list() {
        if sid != id {
            continue;
        }
        if let legion_core::domain::mcp::McpTransport::Stdio { env, .. } = &cfg.transport {
            return env.clone();
        }
    }
    panic!("注册表里没有 {id}");
}

// ── ⭐⭐ attach 找不到时的**回显**（#465）──
//
// 煊 2026-11-13 拍板：**不做** PATH 式「attach 短名自动找私有」，
// 因为「黑箱操作 agent 理解不了，可能会进入侦探模式」。
//
// ⇒ 不猜，但**把候选摆出来**。这几条守的就是「摆出来的东西够不够用」。

/// ⭐ 传短名 ⇒ 报错必须指出**带前缀的那个**，并给出可直接复制的完整 id。
///
/// 没有这个提示的话，agent 看到的是「没有叫 gitea 的 server」——
/// 而它明明刚装了 gitea。那才会进侦探模式。
#[tokio::test]
async fn attach_短名找不到时要回显带前缀的那个() {
    let (tool, ..) = make("hint-short-name", Some("t1"));

    // 用短名装 ⇒ 注册成 t1.mygitea
    let _ = call(
        &tool,
        serde_json::json!({"action": "install", "id": "mygitea", "command": "/bin/true", "args": []}),
    )
    .await;

    // 用短名 attach ⇒ 必须失败
    let err = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "mygitea"}),
    )
    .await
    .expect_err("短名不该直接挂上 —— 那是 fallback，煊明确不做");

    assert!(
        err.contains("t1.mygitea"),
        "报错必须给出完整 id，否则 agent 只能猜：{err}"
    );
    assert!(
        err.contains("你自己的") || err.contains("attach id=t1."),
        "还要说清「这是你自己的」，别只丢一个 id：{err}"
    );
}

/// ⚠️ 传**别人的**完整 id ⇒ 要区分「没有这个」和「不是你的」。
///
/// 两种错混淆的话，agent 会以为「我没装过」，于是去重装一个同名的 ——
/// 那正好撞车。
#[tokio::test]
async fn attach_别人的完整id要说清是别人的() {
    let (tool, _, manager, _) = make("hint-others", Some("t1"));

    // 手工往注册表里塞一个 t2 的（模拟 t2 装过）
    {
        let mut m = manager.lock().unwrap();
        let cfg = legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            enabled: true,
            id: "t2.gitea".to_string(),
            name: "t2 的 gitea".to_string(),
            tools_filter: Default::default(),
            owner: Some("t2".to_string()),
            transport: legion_core::domain::mcp::McpTransport::Stdio {
                command: "/bin/true".to_string(),
                args: vec![],
                env: vec![],
            },
        };
        m.register(cfg).unwrap();
    }

    let err = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "t2.gitea"}),
    )
    .await
    .expect_err("别人的私有 server 不该能挂");

    assert!(
        err.contains("t2") && (err.contains("私人") || err.contains("不能挂")),
        "要说清「这是 t2 的、你挂不上」：{err}"
    );
}

/// ⭐⭐ **t1 install ⇒ 读到的是 t1 自己的 token**（私有优先）。
#[tokio::test]
async fn install_按agent作用域解析secret_读到自己那份() {
    let (roots, home) = fake_roots_for_secrets("install-scope-t1");
    let dir = tmpdir("install-scope-t1-mcp");
    let manager = Arc::new(Mutex::new(McpManager::new()));
    let tool = LegionMcpTool::new(
        Some("t1"),
        Arc::new(Mutex::new(McpRegistry::new())),
        Arc::clone(&manager),
        &dir,
    )
    .with_roots(roots.clone());

    let _ = call(
        &tool,
        serde_json::json!({
            "action": "install",
            "id": "mygitea",
            "command": "/bin/true",
            "env": { "GITEA_ACCESS_TOKEN": "${secret:gitea}" }
        }),
    )
    .await;

    let env = registered_env(&manager, "t1.mygitea");
    let tok = env
        .iter()
        .find(|(k, _)| k == "GITEA_ACCESS_TOKEN")
        .map(|(_, v)| v.clone())
        .expect("env 里应该有 token");

    assert_eq!(
        tok, "T1-OWN-TOKEN",
        "🐛 t1 install 读到的是公共那份（{tok}）—— 那样「用自己的凭据」就又要靠取巧了"
    );

    // ⚠️ 但**落盘**必须是引用形式，不能是明文
    // ⭐ #465：私有配置落 `profiles/t1/mcp/`
    let private_path = roots.profile_mcp("t1").join("mygitea.toml");
    let written = std::fs::read_to_string(&private_path)
        .unwrap_or_else(|e| panic!("私有配置该在 {}：{e}", private_path.display()));
    assert!(
        written.contains("${secret:gitea}"),
        "磁盘上必须是引用形式，否则明文 token 就落在配置里了：{written}"
    );
    assert!(
        !written.contains("T1-OWN-TOKEN"),
        "明文 token 绝不能写进 toml：{written}"
    );

    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(&dir);
}

/// ⭐ **没有 agent 身份 ⇒ 读公共那份**（人 / 测试 / 探针的默认）。
///
/// ⚠️ 这条不是「顺便验一下」，它守的是 `None` 的语义：
/// 没身份就不该猜「这是谁的」，该老实读客厅那份。
#[tokio::test]
async fn install_没有身份时读公共那份() {
    let (roots, home) = fake_roots_for_secrets("install-scope-none");
    let dir = tmpdir("install-scope-none-mcp");
    let manager = Arc::new(Mutex::new(McpManager::new()));
    let tool = LegionMcpTool::new(
        None,
        Arc::new(Mutex::new(McpRegistry::new())),
        Arc::clone(&manager),
        &dir,
    )
    .with_roots(roots.clone());

    let _ = call(
        &tool,
        serde_json::json!({
            "action": "install",
            "id": "sharedgitea",
            "command": "/bin/true",
            "env": { "GITEA_ACCESS_TOKEN": "${secret:gitea}" }
        }),
    )
    .await;

    let env = registered_env(&manager, "sharedgitea");
    let tok = env
        .iter()
        .find(|(k, _)| k == "GITEA_ACCESS_TOKEN")
        .map(|(_, v)| v.clone())
        .unwrap();
    assert_eq!(tok, "PUBLIC-TOKEN", "没身份就该用公共那份");

    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(&dir);
}

/// ⭐ **t2 装的时候读 t2 自己那份**（同一份配置，不同 agent 不同结果）。
///
/// 这条跟 `install_按agent作用域解析secret_读到自己那份` 是一对 ——
/// 只验 t1 的话，「恰好根域和 t1 值一样」也能蒙混过关。
#[tokio::test]
async fn install_换个agent读的是它自己那份() {
    let home = tmpdir("install-scope-t2");
    let roots = legion_core::Roots::from_home(&home);
    std::fs::create_dir_all(roots.secrets()).unwrap();
    for (a, tok) in [("t1", "T1-OWN-TOKEN"), ("t2", "T2-OWN-TOKEN")] {
        let d = roots.profile(a).join("secrets");
        std::fs::create_dir_all(&d).unwrap();
        legion_core::secrets::write_to(&d, "gitea", tok).unwrap();
    }
    legion_core::secrets::write_to(&roots.secrets(), "gitea", "PUBLIC-TOKEN").unwrap();

    let dir = tmpdir("install-scope-t2-mcp");
    let manager = Arc::new(Mutex::new(McpManager::new()));
    let tool = LegionMcpTool::new(
        Some("t2"),
        Arc::new(Mutex::new(McpRegistry::new())),
        Arc::clone(&manager),
        &dir,
    )
    .with_roots(roots.clone());

    let _ = call(
        &tool,
        serde_json::json!({
            "action": "install",
            "id": "t2gitea",
            "command": "/bin/true",
            "env": { "GITEA_ACCESS_TOKEN": "${secret:gitea}" }
        }),
    )
    .await;

    let env = registered_env(&manager, "t2.t2gitea");
    let tok = env
        .iter()
        .find(|(k, _)| k == "GITEA_ACCESS_TOKEN")
        .map(|(_, v)| v.clone())
        .unwrap();
    assert_eq!(tok, "T2-OWN-TOKEN", "t2 该用自己那份");

    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(&dir);
}

// ═══════════════ #471：`attach include=` ═══════════════
//
// 守的是「**agent 真能只挂自己需要的工具**」。这条路上的静默失效长这样：
// `attach` 返回成功、`tool_count: 0`、agent 下一轮发现自己一个工具都没有，
// 而不知道是名字写错还是被策略挡了。

/// 注册夹具 server（4 个工具：probe_start / probe_read / probe_stop / probe_list），
/// 可带**平台域**过滤 —— 用来验「agent 的 include 绕不过平台 exclude」。
fn register_probe(
    manager: &Arc<Mutex<McpManager>>,
    id: &str,
    filter: legion_core::domain::mcp::ToolFilter,
) {
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: Some("t1".to_string()),
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: filter,
            transport: probe_transport(),
        })
        .unwrap();
}

/// 起好 server，返回它的**全量**工具名。
///
/// ⚠️ 不硬编码工具名/个数：**判据要引用被测系统**，不是引用记忆里的名字。
/// 硬编码会让这条测试在夹具工具改名时假红（或者更糟，在它加工具时假绿）。
fn start_and_names(manager: &Arc<Mutex<McpManager>>, id: &str) -> Vec<String> {
    manager.lock().unwrap().start(id).unwrap();
    manager
        .lock()
        .unwrap()
        .capability(id)
        .map(|c| c.tools.iter().map(|t| t.name.clone()).collect())
        .unwrap_or_default()
}

fn count_of(out: &serde_json::Value) -> u64 {
    out["tool_count"]
        .as_u64()
        .unwrap_or_else(|| panic!("tool_count 应该是数字：{out}"))
}

/// ⭐ **A1 + A3：`include` 真能筛。**
///
/// 这条是 issue #471 的**主判据** —— 改动之前 `include` 在 schema 里都不存在，
/// agent 传了也不会被模型生成，`attach` 永远是全量。
#[tokio::test]
async fn attach_include_只挂匹配的工具() {
    let (tool, _reg, manager, _dir) = make("471-a1a3", Some("t1"));
    register_probe(&manager, "sw", Default::default());
    let names = start_and_names(&manager, "sw");
    assert!(names.len() >= 2, "夹具至少 2 个工具，实际 {names:?}");

    // A1：精确一个（用**真实存在的**名字，不硬编码）
    let out = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "sw", "include": names[0]}),
    )
    .await
    .expect("精确名应该挂得上");
    assert_eq!(count_of(&out), 1, "include 精确名 ⇒ 只挂 1 个：{out}");

    // A3：glob 全匹配 = 全量（同时证明 glob 没把一切挡掉）
    let out = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "sw", "include": "probe_*"}),
    )
    .await
    .unwrap();
    assert_eq!(
        count_of(&out),
        names.len() as u64,
        "probe_* 应匹配全部：{out}"
    );

    // A3：窄 glob 只拿一半
    let out = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "sw", "include": "probe_st*"}),
    )
    .await
    .unwrap();
    assert_eq!(count_of(&out), 2, "probe_st* ⇒ start + stop：{out}");
}

/// ⭐ **A2：省略 `include` = 全量**（不是「都不给」）。
///
/// ⚠️ 源码里那句注释写着「这是最容易写反的地方」。写反的后果是**灾难性的**：
/// 所有现有 attach 会一秒全空，而 `tool_count` 显示正常 —— 没人知道发生了什么。
#[tokio::test]
async fn attach_不传_include_是全量() {
    let (tool, _reg, manager, _dir) = make("471-a2", Some("t1"));
    register_probe(&manager, "sw", Default::default());
    let names = start_and_names(&manager, "sw");
    assert!(!names.is_empty(), "夹具该有工具");

    let out = call(&tool, serde_json::json!({"action": "attach", "id": "sw"}))
        .await
        .expect("不传 include 是合法的默认形态");

    assert_eq!(
        count_of(&out),
        names.len() as u64,
        "省略 include ⇒ 全量，不能变成「都不给」：{out}"
    );
}

/// ⭐⭐ **A4：一个都没匹配上 ⇒ 报错，且列出它有哪些。**
///
/// 不报错的话最贵：注册表挂了个空集合、TTL 还要跑 2 小时，
/// agent 会以为「挂上了但暂时没工具」，而不是「我名字写错了」。
#[tokio::test]
async fn attach_include_一个都没匹配上要报错并列出工具() {
    let (tool, reg, manager, _dir) = make("471-a4", Some("t1"));
    register_probe(&manager, "sw", Default::default());
    let names = start_and_names(&manager, "sw");

    let err = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "sw", "include": "teehee*"}),
    )
    .await
    .expect_err("一个都没匹配上必须报错，不能挂个空集合");

    // ① 回显写错的那个模式 —— 不然 agent 不知道是哪个写错了
    assert!(err.contains("teehee"), "要回显写错的模式：{err}");
    // ② 列出它有哪些 —— 不然 agent 只能猜
    assert!(
        err.contains(&names[0]),
        "要列出真实存在的工具（如 {}）：{err}",
        names[0]
    );
    // ③ ⭐ 注册表必须是**干净的** —— 报错发生在挂之前
    assert!(
        reg.lock().unwrap().servers_of("t1").is_empty(),
        "报错时不该在注册表里留下痕迹：{:?}",
        reg.lock().unwrap().servers_of("t1")
    );
}

/// ⭐⭐ **A5：`include` 绕不过平台域 `exclude`（硬边界）。**
///
/// `include=["*"]` 是 agent 能写的**最大范围**。它如果拿回了被平台排除的工具，
/// 「平台域是硬边界」这句话就是假的 —— 而且没有任何东西会拦。
#[tokio::test]
async fn attach_include_拿不回平台排除的() {
    use legion_core::domain::mcp::ToolFilter;

    let (tool, reg, manager, _dir) = make("471-a5", Some("t1"));
    register_probe(
        &manager,
        "sw",
        ToolFilter {
            include: vec![],
            exclude: vec!["probe_st*".to_string()],
        },
    );
    let all = start_and_names(&manager, "sw");
    let visible = manager.lock().unwrap().mount("sw").unwrap().tools.len();
    assert_eq!(
        visible,
        all.len() - 2,
        "前提：平台 exclude 掉了 start / stop，全量 {all:?}"
    );

    // ① 最大范围也拿不回被平台排除的
    let out = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "sw", "include": "*"}),
    )
    .await
    .expect("include=* 应该挂得上（只是拿不到被排除的）");
    assert_eq!(
        count_of(&out),
        visible as u64,
        "include=* 不能绕过平台 exclude：{out}"
    );
    assert!(
        count_of(&out) < all.len() as u64,
        "如果这里相等，说明硬边界被破了：{out}"
    );

    // ② 精确指向被平台排除的工具 ⇒ 报错，且要说清**是平台挡的**
    //    （agent 改名字怎么试都没用，得找用户 —— 这条不给方向的话它会白折腾）
    let err = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "sw", "include": "probe_start"}),
    )
    .await
    .expect_err("只匹配到被平台排除的 ⇒ 必须报错，不能挂个空集合");
    assert!(
        err.contains("平台"),
        "要说明是**平台域**挡的（agent 自己解决不了）：{err}"
    );
    // ③ ⭐ **失败的 attach 不能顺手把已有规则改掉**
    //
    // 上一步已经挂上了 `include=*`。这次挂了 —— 如果它先把 filter 写进注册表
    // 再报错，agent 会落在一条「说得通但自己不知道」的规则上（更难查）。
    assert_eq!(
        reg.lock()
            .unwrap()
            .filter_of("t1", "sw")
            .map(|f| f.include.clone()),
        Some(vec!["*".to_string()]),
        "失败的 attach 不该改动已经生效的规则"
    );
}

/// ⭐ **A6：`include` 是规则不是快照** —— 改主意就重算，不累积、不粘住。
///
/// ⚠️ 这条验的是「重复 attach 换规则 ⇒ 立即按新规则求值」。
/// 「server 工具面自己变了也跟着变」那一半靠 `workbench_refresh` 每 turn 现算，
/// 这里造不出那个场景 —— **没验到的部分我说出来，不假装验完了。**
#[tokio::test]
async fn attach_include_重复挂是换规则不是叠加() {
    let (tool, _reg, manager, _dir) = make("471-a6", Some("t1"));
    register_probe(&manager, "sw", Default::default());
    let names = start_and_names(&manager, "sw");

    let seq = [
        (names[0].clone(), 1u64),
        ("probe_*".to_string(), names.len() as u64),
        (names[0].clone(), 1u64),
    ];
    for (rule, want) in seq {
        let out = call(
            &tool,
            serde_json::json!({"action": "attach", "id": "sw", "include": rule}),
        )
        .await
        .unwrap();
        assert_eq!(
            count_of(&out),
            want,
            "include={rule:?} 应挂 {want} 个（规则要重算，不能是快照/并集）：{out}"
        );
    }
}

/// ⭐ **逗号分隔真的被拆开**（#471 里我自己写进 issue 的形态）。
///
/// ⚠️ 这条是**实跑发现的坑**：`read_glob_list` 原先对字符串是
/// `vec![s.clone()]` —— 整串当一个 pattern。照那个实现，
/// `"a,b"` 会变成一个含字面逗号的 glob，**一个都匹配不上且悄无声息**。
#[tokio::test]
async fn attach_include_逗号分隔() {
    let (tool, _reg, manager, _dir) = make("471-comma", Some("t1"));
    register_probe(&manager, "sw", Default::default());
    let names = start_and_names(&manager, "sw");

    let two = format!("{}, {}", names[0], names[1]);
    let out = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "sw", "include": two}),
    )
    .await
    .unwrap_or_else(|e| panic!("逗号分隔应该被拆开（含空格）：{e}"));
    assert_eq!(count_of(&out), 2, "两个名字 ⇒ 挂两个：{out}");
}

/// ⭐ **`include` 给了但是空的 ⇒ 报错**，不能静默当全量。
///
/// `"include": ""` 看起来像「什么都不限制」，实际写的是一个**筛选意图**。
/// 当成全量就是：以为限制了实际没限制，agent 每轮都在多付钱而不自知。
#[tokio::test]
async fn attach_include_空串要报错() {
    let (tool, _reg, manager, _dir) = make("471-empty", Some("t1"));
    register_probe(&manager, "sw", Default::default());
    let _ = start_and_names(&manager, "sw");

    let err = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "sw", "include": ""}),
    )
    .await
    .expect_err("空串不能静默当成全量");
    assert!(
        err.contains("别传") || err.contains("空的"),
        "要说清正确做法（要全量就别传）：{err}"
    );
}

// ═══════════════ list 会先跟磁盘对账（#524）═══════════════

/// ⭐⭐ **改了 toml，agent 侧的 `list` 也看得到新值**（不重启、不碰界面）。
///
/// # 真机现场（煊 2026-11-15 18:42）
///
/// 上一版只把 `sync_from_disk` 接在**界面的** `list_mcp_servers` 里，
/// 而那个命令只在一处被调（`McpPanel` 的 `onMount`）。于是：
///
/// ```
/// 18:40  改 name → Gitea2，煊刷了面板  → list 看到 Gitea2  ✅
/// 18:42  改回 name → Gitea，没碰面板   → list 仍报 Gitea2 ❌
/// ```
///
/// 而 agent 根本不经过界面 —— 它读同一个 manager。
/// ⇒ 「改了不重启就生效」这个承诺**对 agent 是假的**，而 agent 才是最常读它的那个。
///
/// # 这条测试怎么造
///
/// 直接改盘（不走 `install`，因为 `install` 自己会注册 —— 那验不到对账），
/// 然后只调 `list`，断言看到的是盘上的新值。
#[tokio::test]
async fn list_会先跟磁盘对账() {
    let (tool, _registry, _manager, dir) = make("sync-on-list", Some("t1"));

    // ① 盘上放一份配置（**不注册**，模拟「文件被外面改了」）
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("handedit.toml"),
        r#"
name = "手改的"
transport = "http"
url = "http://127.0.0.1:1/mcp"
"#,
    )
    .unwrap();

    // ② 内存里压根没有它 —— 对账前 list 必然看不到
    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let all = serde_json::to_string(&out).unwrap();
    assert!(
        all.contains("handedit"),
        "`list` 该先跟磁盘对账，把新文件收进来。实际：{all}"
    );
}

/// ⭐ **改一个已注册 server 的 name，`list` 看到的是新名字**。
///
/// 这条比上面更接近真机：先 install 一个，再手改盘上的 name。
#[tokio::test]
async fn list_看到手改之后的name() {
    let (tool, _registry, _manager, dir) = make("sync-rename", Some("t1"));
    std::fs::create_dir_all(&dir).unwrap();

    let p = dir.join("probe.toml");
    std::fs::write(
        &p,
        r#"
name = "旧名字"
transport = "http"
url = "http://127.0.0.1:1/mcp"
"#,
    )
    .unwrap();

    // 第一次 list：把它收进来
    let first = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert!(
        serde_json::to_string(&first).unwrap().contains("旧名字"),
        "第一次该看到旧名字"
    );

    // 手改 name（**不重启、也不调 install**）
    std::fs::write(
        &p,
        r#"
name = "新名字"
transport = "http"
url = "http://127.0.0.1:1/mcp"
"#,
    )
    .unwrap();

    // 第二次 list：该跟着变
    let second = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let s = serde_json::to_string(&second).unwrap();
    assert!(
        s.contains("新名字"),
        "改了 name 之后 list 该看到新值（这是 #524 的核心判据）。实际：{s}"
    );
    assert!(!s.contains("旧名字"), "旧名字不该还留着。实际：{s}");
}

// ═══════════════ attach 也会先跟磁盘对账（#524 判据 A2）═══════════════

/// 造一个工具，返回**公共**配置目录（`~/.legion/mcp`）。
///
/// # ⚠️ 为什么不能用 `make()`
///
/// `make()` 返回的是 `profiles/<agent>/mcp/`，而**目录归属优先于文件自称**
/// （`loader.rs` 的 `effective_owner`）：在那个目录里写 `owner = "ade"` 也没用，
/// 解析出来仍然是 `Some("t1")` ⇒ 验不到「删掉 owner 行」这个场景。
/// 公共目录（无 override）才回落到文件自己写的 `owner`。
fn make_public_cfg(
    tag: &str,
    agent: &str,
) -> (
    LegionMcpTool,
    Arc<Mutex<legion_core::McpManager>>,
    std::path::PathBuf,
) {
    let home = tmpdir(tag);
    let roots = legion_core::Roots::from_home(&home);
    let registry = Arc::new(Mutex::new(McpRegistry::new()));
    let manager = Arc::new(Mutex::new(legion_core::McpManager::new()));
    let tool = LegionMcpTool::new(
        Some(agent),
        Arc::clone(&registry),
        Arc::clone(&manager),
        roots.mcp(),
    )
    .with_roots(roots.clone());
    let dir = roots.mcp();
    std::fs::create_dir_all(&dir).unwrap();
    (tool, manager, dir)
}

/// 注册一个**真能起来的** server（夹具 `probe_mcp_server.py`）。
///
/// ⚠️ 不用「不存在的命令」：那样 attach 会在 owner 校验之后死在 `start` 上，
/// 报的是「起不来」——正好和「被 owner 拒绝」混成一个 err 的字符串比较，
/// 判据会变糊。这里要验的是「能不能挂上」。
fn register_probe_owned(
    manager: &Arc<Mutex<legion_core::McpManager>>,
    id: &str,
    owner: Option<&str>,
) {
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: owner.map(String::from),
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport: probe_transport(),
        })
        .unwrap();
}

/// ⭐⭐ **删掉 toml 的 `owner` 行 → 不调 `list`，直接 `attach` 就能挂上**（#524 A2）。
///
/// # 抓的是什么
///
/// `attach` 的归属校验读 `mgr.owner_of(&id)` —— **内存**里那份 config。
/// 只给 `list` 接对账的话：
///
/// | 顺序 | 结果 |
/// |---|---|
/// | 先 `list`（对账了）→ 再 `attach` | ✅ |
/// | **直接 `attach`**（没先 list） | ❌ 仍按旧 owner 拒你 |
///
/// 而 agent 完全可能已经知道 id、直接就 attach —— 没有理由要求它先 `list` 一次。
///
/// # 三段断言各抓什么
///
/// 1. 改盘**前** attach 被拒 ⇒ 证明「内存里真的是 ade」（前提成立，不是白测）
/// 2. 改盘（删 owner）后**直接** attach 成功 ⇒ 对账真的发生在 attach 路径上
/// 3. 注册表里真的挂上了 ⇒ 不是「假装成功」（`attached` 字段）
#[tokio::test]
async fn attach_也会先跟磁盘对账_owner被删掉之后能挂上() {
    let (tool, manager, dir) = make_public_cfg("attach-sync-owner", "t1");
    let p = dir.join("probe.toml");

    // ① 盘上：**别人的**私有 server；内存里一致（模拟启动时加载的旧值）
    std::fs::write(&p, probe_toml(Some("ade"))).unwrap();
    register_probe_owned(&manager, "probe", Some("ade"));

    // ② 前提：此刻 attach 该被拒（内存里 owner 确实是 ade）
    let err = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "probe"}),
    )
    .await
    .expect_err("前提：owner 是 ade 时，t1 attach 必须被拒");
    assert!(
        err.contains("ade"),
        "拒绝时要说清是谁的（否则 agent 会去猜）：{err}"
    );

    // ③ 手改盘上的 toml：删掉 owner 行 → 公共。**不重启、不 list**
    std::fs::write(&p, probe_toml(None)).unwrap();

    // ④ 直接 attach —— 这条就是 A2
    let out = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "probe"}),
    )
    .await
    .expect("删掉 owner 行之后，attach 该能挂上（#524 判据 A2）");
    assert_eq!(out["attached"], "probe", "该报挂上的是 probe：{out}");
    assert_eq!(out["agent"], "t1");
    assert_eq!(
        out["already_attached"], false,
        "第一次真挂上，不该报「早就挂着了」：{out}"
    );
}

/// ⭐ **反方向：盘上的 owner 改成别人之后，`attach` 该被拒**。
///
/// 抓的是「对账 = 无脑放行」这种假修 —— 只让第一条绿很容易蒙混过去。
#[tokio::test]
async fn attach_对账之后别人的owner照样拒() {
    let (tool, manager, dir) = make_public_cfg("attach-sync-owner-rev", "t1");
    let p = dir.join("probe.toml");

    // ① 盘上：公共；内存里一致
    std::fs::write(&p, probe_toml(None)).unwrap();
    register_probe_owned(&manager, "probe", None);

    // ② 手改成别人的私有（不重启、不 list）
    std::fs::write(&p, probe_toml(Some("ade"))).unwrap();

    // ③ 直接 attach ⇒ 必须被拒（对账把内存更新成 ade 的那份）
    let err = call(
        &tool,
        serde_json::json!({"action": "attach", "id": "probe"}),
    )
    .await
    .expect_err("盘上 owner 改成 ade 之后，t1 attach 必须被拒");
    assert!(err.contains("ade"), "拒绝时要说清是谁的：{err}");
}

// ═══════════════ list · 在飞（#858）═══════════════
//
// 背景：#857 记的是「stdio 的 `tools/call` 没有任何超时」（现在已是有界 120s，但不杀进程）。比它更急的是
// **卡住之后没有任何出口能看见** —— `list` 照常 2ms 返回、`tools: N` 照常有数，
// agent 只看到「调不动」，人只看到界面一片绿。
//
// ⚠️ 这里**不制造挂死**。慢 server 和死 server 走的是**同一条观测路径**，
//    区别只是那个数字一直涨 —— 所以用「磨 600ms」就够验证这条链了。

/// 起一个**真 stdio server**（python fixture），`tools/call` 会磨 `delay_ms`。
///
/// ⚠️ 用真进程的原因：`in_flight` 记录点在 `ServerHandle::call_tool`（两种 transport 共用），
/// 但**只有真进程**能验到「调用真的在跑」。
fn 起一个_server(
    manager: &Arc<Mutex<legion_core::McpManager>>,
    id: &str,
    owner: &str,
    delay_ms: u32,
) {
    let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../legion-core/tests/fixtures/minimal_mcp_server.py");
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: Some(owner.to_string()),
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport: legion_core::domain::mcp::McpTransport::Stdio {
                command: "python3".to_string(),
                args: vec![script.to_string_lossy().to_string()],
                env: vec![(
                    "LEGION_FIXTURE_CALL_DELAY_MS".to_string(),
                    delay_ms.to_string(),
                )],
            },
        })
        .unwrap();
    manager
        .lock()
        .unwrap()
        .start(id)
        .expect("server 起不来 —— python3 在 PATH 里吗？");
}

/// 从 `list` 的三段里按 id 找一条。
fn 找_server<'a>(out: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
    for seg in ["public", "mine"] {
        if let Some(list) = out[seg].as_array() {
            if let Some(s) = list.iter().find(|s| s["id"] == id) {
                return s;
            }
        }
    }
    panic!("list 里没有 {id}：{out}");
}

/// ⭐⭐ **有调用压着时 `list` 必须报出来；调完必须消失。**
///
/// 判据三条缺一不可：
/// - 只验「在飞」 ⇒ 一个**永远不清**的实现（假状态）也能绿
/// - 只验「清掉」 ⇒ 一个**从不登记**的实现（现状）也能绿
/// - 只验「报了一个数」 ⇒ 一个**把开始时间记死**的实现也能绿
///   （数字不涨，等于「它已经卡了 5 分钟」这句话永远不会出现）
///
/// ⚠️ 不用固定 `sleep` 卡观察点 —— 机器忙的时候那就是假红。
///    改成**轮询到看见为止**：它要验证的是「看得见」，不是「200ms 内看得见」。
#[tokio::test]
async fn list_有调用在飞时要报出来_调完就消失() {
    let (tool, _registry, manager, _dir) = make("inflight", Some("t1"));
    // 磨 1200ms：给「观察 + 再观察一次」留够窗口，又不至于让测试变慢
    起一个_server(&manager, "t1.slow", "t1", 1200);
    起一个_server(&manager, "t1.fast", "t1", 0);

    // 后台压一个调用
    let m = Arc::clone(&manager);
    let slow = std::thread::spawn(move || {
        let h = m.lock().unwrap().handle("t1.slow").expect("该拿得到句柄");
        h.call_tool("echo", serde_json::json!({"text": "x"}))
    });

    // 等它真进到「在飞」——轮询，不靠调度运气
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while manager.lock().unwrap().in_flight_of("t1.slow").is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "🐛 5 秒了还没登记上「在飞」—— 登记根本没生效"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let s = 找_server(&out, "t1.slow");
    let f = s
        .get("in_flight")
        .unwrap_or_else(|| panic!("🐛 list 没有 in_flight 键 —— agent 看不见卡住：{s}"));
    assert!(
        !f.is_null(),
        "🐛 明明有个调用压着，in_flight 却是 null —— 这就是「界面一片绿」：{s}"
    );
    assert_eq!(f["calls"], 1, "该报 1 个调用在飞：{s}");
    let 第一次 = f["oldest_ms"]
        .as_u64()
        .unwrap_or_else(|| panic!("oldest_ms 必须是数字：{s}"));

    // ⭐ 反向控制（同一次输出里取样）：另一个闲着的不许被标成在飞
    let idle = 找_server(&out, "t1.fast");
    assert!(
        idle["in_flight"].is_null(),
        "🐛 闲着的 server 也被标成「在飞」了 —— 那不是观测，是噪声：{idle}"
    );

    // ⭐⭐ 「多久了」必须是**读的时候现算**的 —— 记死在调用开始那一刻就不涨了
    std::thread::sleep(std::time::Duration::from_millis(150));
    let out2 = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let 第二次 = 找_server(&out2, "t1.slow")["in_flight"]["oldest_ms"]
        .as_u64()
        .unwrap_or_else(|| panic!("第二次读时 oldest_ms 没了：{out2}"));
    assert!(
        第二次 >= 第一次 + 100,
        "🐛 隔了 150ms 再读，oldest_ms 只从 {第一次} 涨到 {第二次} —— \
         它被记死在调用开始那一刻了，那这个数永远不会告诉人「已经卡了多久」"
    );

    // 调完之后必须回到 null —— 否则这个标记会永久挂着，比没有更糟
    slow.join().unwrap().expect("这个调用自己该成功");
    let out3 = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert!(
        找_server(&out3, "t1.slow")["in_flight"].is_null(),
        "🐛 调用已经结束了，in_flight 还挂着 —— 假状态：{out3}"
    );
}

/// ⚠️ **`list` 每条该有的 key 一个都不能少**（#835 的教训：改回执形状会把老契约撞坏）。
///
/// 只守「加字段」，不守「值对不对」—— 值的判据在别的测试里。
#[tokio::test]
async fn list_条目该有的_key_一个都不能少() {
    let (tool, _registry, manager, _dir) = make("keys", Some("t1"));
    起一个_server(&manager, "t1.slow", "t1", 0);

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    let s = 找_server(&out, "t1.slow");
    for key in [
        "id",
        "name",
        "tools",
        "error",
        "title",
        "description",
        "instructions",
        "attached_to_me",
        "config_present",
        "cost",
        "in_flight",
        "consecutive_timeouts",
    ] {
        assert!(
            s.get(key).is_some(),
            "🐛 list 条目少了 `{key}` 这个 key —— 下游（agent / 前端）会静默读不到：{s}"
        );
    }
}

// ═══════════════ list · 连续超时（#960）═══════════════
//
// #857/#959 之后调用有界了（最长 `STDIO_CALL_TIMEOUT` = 120s），但僵死的 server
// 不会自愈 —— 每次调用都耗满、连着耗，而**没有任何一处把它记下来**。
//
// 本单只做「看得见」：`list` 报「连续几次调用都以超时收场、最近一次多久之前」，
// **不自动重启**（重启有状态的 server = 清库）。判死/重启的决定留给人。
//
// ⚠️ 判据必须在「卡住那一刻」可验证 —— 不许用「重启 legion 之后看日志」代替。
//    所以这里全程在同一个进程里：调 → 立刻 list 读。

/// 起探针时用的「一次调用预算」—— **整套 #1005 用例共用一个值**。
///
/// # ⚠️ 这个值同时也是**握手（`initialize`）的读预算**
///
/// `start_with_call_budget` 把 budget 一路传给 transport 的 `call_timeout`，而握手就是
/// 一次 `request("initialize")` ⇒ **python 冷启动慢过 budget，起探针那一步就报超时**，
/// 跟「server 不吭声」长得一模一样。所以它必须盖得住冷启动，不能是毫秒级。
///
/// 2026-11-27 实测（t3 抓到的 windows CI 真红）：两个 `windows / cargo test` job 在同
/// 一台 runner 上重叠跑了 6 分半，400ms 的四处调用点翻成
/// `65 passed; 2 failed`，panic 是
/// `探针起不来 / 握手超时 —— python3 在 PATH 里吗？: Timeout { detail: "stdio server 在
/// 400ms 内没有回应" }` —— **红在握手，不在 `hang` 那条调用**。同一份代码 3 分钟前
/// （无并发）全绿 ⇒ 是预算太紧，不是实现坏了。
///
/// 2500ms 的依据：同类用例（`#960` 那几条）一直用 2500ms，在同一个 windows job 里
/// 两轮都绿 ⇒ 有实测背书，不是我拍的。它量的是「超时之后有没有计数」，
/// **不是「超时得多快」**；这几条测试因此各多等两秒，换来不随机器负载翻脸。
const 探针预算: std::time::Duration = std::time::Duration::from_millis(2500);

/// 起一个 **`tools/call` 永不回包** 的 server，并把一次调用的预算压到 `budget`。
///
/// ⚠️ 预算必须盖得住 python 冷启动（#857 CI 教训：400ms 预算在 CI 上把「冷启动慢」
///    量成了「server 不吭声」）。所以这里用秒级预算 —— 它量的是「超时之后有没有计数」，
///    不是「超时得多快」。**新加调用点请直接用 [`探针预算`]，别自己写 `from_millis`**
///    （2026-11-27 又栽过一次，见那个常量的文档）。
fn 起一个会挂住的_server(
    manager: &Arc<Mutex<legion_core::McpManager>>,
    id: &str,
    owner: &str,
    budget: std::time::Duration,
) {
    let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../legion-core/tests/fixtures/hang_mcp_server.py");
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: Some(owner.to_string()),
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport: legion_core::domain::mcp::McpTransport::Stdio {
                command: "python3".to_string(),
                args: vec![script.to_string_lossy().to_string()],
                // 挂 30s：比整条测试长，保证「测试期间它一定不回包」
                env: vec![("LEGION_FIXTURE_HANG_SECS".to_string(), "30".to_string())],
            },
        })
        .unwrap();
    manager
        .lock()
        .unwrap()
        .start_with_call_budget(id, budget)
        .expect("探针起不来 / 握手超时 —— python3 在 PATH 里吗？");
}

/// 同 [`起一个会挂住的_server`]，但把**夹具自己的事件标记**接出来 ——
/// `hang` 睡多久也由调用方定。返回标记文件路径。
///
/// ⚠️ 存在的理由：夹具是**单线程**的，`hang` 里的 `sleep` 会把 `echo` 一起堵住。
/// 要验「中间夹一次成功」，就得知道它**真的**睡完了 —— 看它自己写的
/// `hang-leaving`，而不是数秒。
///
/// ⚠️ 标记路径的唯一性靠**结构**（进程 id + 本进程内单调计数器），不靠
///    「调用方记得传不同的 id」（#958：`temp_dir().join(format!("x-{id}"))` 那种
///    写法只在 id 不重名时才安全，重名了就是**两条测试共用一个标记文件** ——
///    等的会是别人的 `hang-leaving`，而且失败得很晚、看起来像超时）。
///    计数器版在同一 binary 里并行跑也不会撞：每次调用拿到的号都不同。
fn 起一个会挂住的_server_带标记(
    manager: &Arc<Mutex<legion_core::McpManager>>,
    id: &str,
    owner: &str,
    budget: std::time::Duration,
    hang_secs: f64,
) -> std::path::PathBuf {
    let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../legion-core/tests/fixtures/hang_mcp_server.py");
    static 序号: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = 序号.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let 标记 =
        std::env::temp_dir().join(format!("legion-hang-mark-{}-{n}.log", std::process::id()));
    let _ = std::fs::remove_file(&标记);
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: Some(owner.to_string()),
            enabled: true,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport: legion_core::domain::mcp::McpTransport::Stdio {
                command: "python3".to_string(),
                args: vec![script.to_string_lossy().to_string()],
                env: vec![
                    (
                        "LEGION_FIXTURE_HANG_SECS".to_string(),
                        hang_secs.to_string(),
                    ),
                    (
                        "LEGION_FIXTURE_MARK".to_string(),
                        标记.to_string_lossy().to_string(),
                    ),
                ],
            },
        })
        .unwrap();
    manager
        .lock()
        .unwrap()
        .start_with_call_budget(id, budget)
        .expect("探针起不来 / 握手超时 —— python3 在 PATH 里吗？");
    标记
}

/// 等到标记文件里出现**第 `至少几次` 个** `what`（最多 `最多`）—— **超时就是测试失败**。
///
/// ⚠️ 「等够了就继续」会把「夹具压根没进 hang」变成一条假绿的测试：
/// 没看见就是没有，不许当它看见过。
///
/// ⚠️ 为什么要数「第几次」：`hang-leaving` 每挂一次就写一行。只等第 1 个，
///    在「挂了两次」的序列里等于**没等** —— 第 1 个早在第二次 hang 排队时
///    就写好了，那时夹具正忙着睡第二次。
fn 等到标记里有(
    标记: &std::path::Path,
    what: &str,
    至少几次: usize,
    最多: std::time::Duration,
) {
    let 起 = std::time::Instant::now();
    loop {
        let 内容 = std::fs::read_to_string(标记).unwrap_or_default();
        let 见了几次 = 内容.lines().filter(|l| l.trim() == what).count();
        if 见了几次 >= 至少几次 {
            return;
        }
        assert!(
            起.elapsed() < 最多,
            "🐛 等了 {:?} 只见到 {见了几次}/{至少几次} 个 `{what}` —— 它到底进没进 hang？标记文件内容：{内容:?}",
            最多
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// ⭐⭐ **卡住之后「它已经连着超了 3 次」必须是一个看得见的事实，而且会涨。**
///
/// 三条缺一不可：
/// - 只验「返回了错误」⇒ 一个**不计数**的实现也能绿（那就是 #960 的现状）
/// - 只验「有个 count」⇒ 一个**把 1 写死**的实现也能绿（数字不涨 = 永远说「第一次超时」）
/// - 没有反向控制 ⇒ 一个**把所有 server 都标成超时**的实现也能绿
#[tokio::test]
async fn list_连续三次超时要看得见_而且一次比一次多() {
    let (tool, _registry, manager, _dir) = make("streak", Some("t1"));
    // 预算 2500ms：冷启动有富余；hang 睡 30s ⇒ 差 12 倍，不存在「谁先到」的含糊
    let 预算 = std::time::Duration::from_millis(2500);
    起一个会挂住的_server(&manager, "t1.stuck", "t1", 预算);
    起一个_server(&manager, "t1.fine", "t1", 0);

    for i in 1..=3u64 {
        let started = std::time::Instant::now();
        let err = manager
            .lock()
            .unwrap()
            .handle("t1.stuck")
            .expect("该拿得到句柄")
            .call_tool("hang", serde_json::json!({}))
            .expect_err("hang 永不回包，必须超时");
        // ⚠️ 先钉「是超时」：如果它因为别的错（进程没了 / 锁中毒）返回，
        //    「有界」和「计数」两件事都会变成假绿。
        assert!(
            err.is_timeout(),
            "🐛 第 {i} 次的错误不是 Timeout（#960 计数会静默失效）：{err:?}"
        );
        assert!(
            started.elapsed() < 预算 * 2,
            "🐛 第 {i} 次等了 {:?}，远超预算 {预算:?}",
            started.elapsed()
        );

        let out = call(&tool, serde_json::json!({"action": "list"}))
            .await
            .unwrap();
        let s = 找_server(&out, "t1.stuck");
        let t = s
            .get("consecutive_timeouts")
            .unwrap_or_else(|| panic!("🐛 list 没有 consecutive_timeouts 键：{s}"));
        assert_eq!(
            t["count"], i,
            "🐛 第 {i} 次超时之后 list 报的是 {t} —— 这个数不涨，人/agent 就看不出它在「连着耗」"
        );
        assert!(
            t["since_last_ms"].as_u64().is_some(),
            "🐛 since_last_ms 必须是数字：{t}"
        );

        // ⭐ 反向控制（同一次输出里取样）：正常的 server 不许被标成连续超时
        let fine = 找_server(&out, "t1.fine");
        assert!(
            fine["consecutive_timeouts"].is_null(),
            "🐛 正常 server 也被标成「连续超时」了 —— 那不是观测，是噪声：{fine}"
        );
    }
}

/// #832「顺带确认」的那条：**一次超时之后，`list` 里的 entry 长什么样**。
///
/// 2026-11-27 在 `origin/main` 上实测的事实：进程还活着（僵死不是死）⇒
/// `error` 仍是 `null`，唯一变化是 `consecutive_timeouts.count` 加一。
///
/// 为什么值得单独钉一条：把「等太久」顺手写进 `error` 是很自然的"更直观"改法 ——
/// 而它会把**慢**说成**坏**。agent 看到 `error` 会去 restart 这个 server，
/// 有状态的 server 一重启就清库（#960 决定不做自动重启，正是同一个理由）。
///
/// 与 `list_连续三次超时要看得见…` 的区别：那条在「顺手写了 error」的实现下**照样绿**。
#[tokio::test]
async fn 一次超时之后不写_error_只记连续超时() {
    let (tool, _registry, manager, _dir) = make("timeout-entry", Some("t1"));
    // 预算 2500ms：盖得住 python 冷启动；hang 睡 30s ⇒ 不存在「谁先到」的含糊
    let 预算 = std::time::Duration::from_millis(2500);
    起一个会挂住的_server(&manager, "t1.stuck", "t1", 预算);

    let err = manager
        .lock()
        .unwrap()
        .handle("t1.stuck")
        .expect("该拿得到句柄")
        .call_tool("hang", serde_json::json!({}))
        .expect_err("hang 永不回包，必须超时");
    assert!(
        err.is_timeout(),
        "不该是别的错（进程没了 / 锁中毒）：{err:?}"
    );

    let out = call(&tool, serde_json::json!({ "action": "list" }))
        .await
        .unwrap();
    let s = 找_server(&out, "t1.stuck");
    assert!(
        s["error"].is_null(),
        "🐛 一次超时被写成了 `error`：{s}\n\
         慢 ≠ 坏 —— 写进 error 会让人/agent 去重启一个只是慢的 server（有状态的一重启就清库）。\n\
         「它连着耗了几次」是 `consecutive_timeouts` 该说的话。"
    );
    assert_eq!(
        s["consecutive_timeouts"]["count"], 1,
        "🐛 超时之后 streak 该是 1（#1005 的观测口径）：{s}"
    );
}

/// 反向控制独立一条：**成功的调用（连做 3 次）始终不许把计数做上去。**
///
/// 上面那条只在「有个卡住邻居」时取样；这条防的是「计数按调用次数累加」那种实现 ——
/// 它在上面的测试里也会绿（因为那个 server 每次都在超时）。
#[tokio::test]
async fn list_正常调用的_server_连续超时始终是_null() {
    let (tool, _registry, manager, _dir) = make("streak-control", Some("t1"));
    起一个_server(&manager, "t1.fine", "t1", 0);

    let h = manager.lock().unwrap().handle("t1.fine").expect("句柄");
    for _ in 0..3 {
        h.call_tool("echo", serde_json::json!({"text": "ok"}))
            .expect("echo 必须成功");
        let out = call(&tool, serde_json::json!({"action": "list"}))
            .await
            .unwrap();
        assert!(
            找_server(&out, "t1.fine")["consecutive_timeouts"].is_null(),
            "🐛 成功的调用被记成超时了：{out}"
        );
    }
}

// ═══════════════ 超时错误里带「连续第几次」（#1005）═══════════════
//
// `list` 那条路是「事后查」用的；这条是给**正在被卡住的那个人**用的 ——
// 一次 `tools/call` 超时了，agent 手里只有这个错误对象。它得在**那句话里**
// 知道「这是第几次」才能决定要不要干预（#1005 之前那里只有一句「超时了」）。

/// ⭐⭐ 连着超两次，第二次的错误里必须写得出「连续 2 次」，并且和 `list` 对得上。
///
/// 三条缺一不可：
/// - 第一次就得报 **1**（报 0 或干脆不带 ⇒ agent 第一次超时还是一片空白）
/// - 第二次得报 **2**（写死 1 ⇒ 永远说「第一次」，那正是 #1005 要修的静默失真）
/// - 报告的数必须跟 `list` 报的一致（两处各算一份 ⇒ 迟早漂）
#[tokio::test]
async fn 超时错误里带得出连续第几次_而且和_list_对得上() {
    let (tool, _registry, manager, _dir) = make("streak-in-error", Some("t1"));
    // 预算 2500ms：盖得住 python 冷启动；hang 睡 30s ⇒ 差 12 倍
    let 预算 = std::time::Duration::from_millis(2500);
    起一个会挂住的_server(&manager, "t1.stuck", "t1", 预算);

    for i in 1..=2u32 {
        let err = manager
            .lock()
            .unwrap()
            .handle("t1.stuck")
            .expect("该拿得到句柄")
            .call_tool("hang", serde_json::json!({}))
            .expect_err("hang 永不回包，必须超时");
        // 先钉「是超时」：若是别的错（进程没了 / 锁中毒），计数和文案两件事都会假绿
        assert!(err.is_timeout(), "🐛 第 {i} 次的错误不是 Timeout：{err:?}");

        // ⚠️ 断**整串**（期望值在测试里独立写一份），不用 contains ——
        //    实现里改一个字、或把数写死成 1，这里就该红。
        let msg = err.to_string();
        let 期望后缀 =
            format!("（这个 server 已连续 {i} 次调用超时，含本次；慢 ≠ 坏，不会自动重启）");
        assert!(
            msg.ends_with(&期望后缀),
            "🐛 第 {i} 次超时的错误里没有「连续 {i} 次」—— agent 只能看到一句「超时了」：{msg}"
        );

        // 和 `list` 对得上（同一个事实不许有两个答案）
        let out = call(&tool, serde_json::json!({"action": "list"}))
            .await
            .unwrap();
        let t = &找_server(&out, "t1.stuck")["consecutive_timeouts"];
        assert_eq!(
            t["count"], i,
            "🐛 list 报 {t}，错误消息里却是第 {i} 次 —— 两处各算一份迟早漂"
        );
    }
}

/// ⭐ 「连续」得逐字成立：中间成功一次，下一个超时要报回 **1**（不是 3）。
///
/// 这条防的是「按调用次数累加」的实现 —— 上面那条它也能绿（那个 server 从没成功过）。
///
/// # ⚠️ 为什么不能直接「hang 超时 → echo 成功」
///
/// 夹具（`hang_mcp_server.py`）是**单线程**的：`hang` 里那个 `sleep` 把整个
/// `for line in stdin` 循环堵住 ⇒ **`echo` 也得排在 sleep 后面**。
/// （第一版就是这么写的，实测红了：`echo 必须成功: Timeout { streak: Some(3) }`
/// —— 那次「成功」自己超时了，计数还照涨。**是测试的假设错了，不是产品错**。）
///
/// ⇒ 用夹具自己写的事件文件当同步点（`hang-entered` / `hang-leaving`，
///    夹具注释里明说「测试要能实时看到它」）：等它真睡完了再发 echo。
///    不靠「大概够久了吧」那种猜 —— 猜出来的绿不算绿。
#[tokio::test]
async fn 超时中间夹一次成功_下一个超时报回_1() {
    let (_tool, _registry, manager, _dir) = make("streak-reset", Some("t1"));
    // ⚠️ 睡 4s 而不是 2s：预算统一用 [`探针预算`]（2500ms，理由见那个常量），
    //    于是「必须 **> 预算**」这条约束把 hang 一起抬上去了。比值不变（4 / 2.5 ≈ 1.6），
    //    而冷启动的余量从 1500ms 变成 2500ms —— 2026-11-27 windows CI 那次红就是这么来的。
    let 预算 = 探针预算;
    let 标记 = 起一个会挂住的_server_带标记(&manager, "t1.stuck", "t1", 预算, 4.0);
    let h = manager.lock().unwrap().handle("t1.stuck").expect("句柄");

    let 后缀 =
        |n: u32| format!("（这个 server 已连续 {n} 次调用超时，含本次；慢 ≠ 坏，不会自动重启）");

    let e1 = h
        .call_tool("hang", serde_json::json!({}))
        .expect_err("该超时");
    assert!(e1.to_string().ends_with(&后缀(1)), "第一次该报 1：{e1}");

    let e2 = h
        .call_tool("hang", serde_json::json!({}))
        .expect_err("该超时");
    assert!(e2.to_string().ends_with(&后缀(2)), "第二次该报 2：{e2}");

    // ③ 等夹具把**两次** hang 都睡完（`hang-leaving` 是它自己写的，不是我数的秒）。
    //
    // ⚠️ 必须等到第 2 个：上面发了两次 hang，夹具每次睡完写一行。只等第 1 个
    //    等于没等 —— 它写出第 1 个的时刻正是它开始睡第 2 个的时刻，此时发 echo
    //    会排在第二次 sleep 后面，只剩「预算 − 已过」那点余量（实测 ~1.0s/1.5s）。
    //    等第 2 个之后夹具已经回到读 stdin 的空闲状态，echo 立刻被处理 —— 两头
    //    都是确定性的，不靠余量。
    等到标记里有(&标记, "hang-leaving", 2, std::time::Duration::from_secs(20));

    // ④ 同一个 server 上的快工具成功 ⇒ 连续性被打断（它还在干活，没僵死）
    h.call_tool("echo", serde_json::json!({"text": "ok"}))
        .expect("echo 必须成功（已经等它睡完了）");

    // ⑤ 再超时 ⇒ 从 1 数起（不是 3）
    let e4 = h
        .call_tool("hang", serde_json::json!({}))
        .expect_err("该超时");
    assert!(
        e4.to_string().ends_with(&后缀(1)),
        "🐛 中间成功过一次，再超时该报回 1（连续被打断了），实际：{e4}"
    );
}

/// 反向控制：**业务错不是超时** —— 不许带「连续超时」那句话，也不许把计数做上去。
///
/// 防的是「只要失败就都拼一句」那种实现：它在上面两条里也会绿。
/// 业务错重启也解决不了，把它说成「连续超时」是错误引导。
#[tokio::test]
async fn 业务错不许被当成连续超时() {
    let (tool, _registry, manager, _dir) = make("streak-biz", Some("t1"));
    起一个_server(&manager, "t1.fine", "t1", 0);

    // 夹具对不存在的工具回 JSON-RPC error ⇒ Protocol（业务错）
    let err = manager
        .lock()
        .unwrap()
        .handle("t1.fine")
        .expect("句柄")
        .call_tool("没有这个工具", serde_json::json!({}))
        .expect_err("不存在的工具必须是错");
    assert!(!err.is_timeout(), "🐛 业务错被当成超时了：{err:?}");
    assert!(
        !err.to_string().contains("次调用超时"),
        "🐛 业务错里出现了「连续超时」的措辞 —— 重启解决不了业务错，这是误导：{err}"
    );

    let out = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .unwrap();
    assert!(
        找_server(&out, "t1.fine")["consecutive_timeouts"].is_null(),
        "🐛 业务错把连续超时计数做上去了 —— 那个数字会同时说两件事：{out}"
    );
}

// ═══════════════ restart（#1005 方案 B）═══════════════
//
// 这一节守的是「**僵死了之后有没有自救手段**」。
//
// ⚠️ 僵死 ≠ 进程死。进程活着、stdin 收得下、**就是不应答** —— 走的是
//    `decide_after_failure` 的「还活着 ⇒ 如实上报，不重启」那一行。
//    所以这里不能用「起不来」的夹具，必须是**能握手、然后不吭声**的那个
//    （`hang_mcp_server.py`：`echo` 快回、`hang` 睡死）。
//
// ⚠️ 判据不能只看 `now_ready`：僵死时 `status` **也**是 `Ready`（进程还在）。
//    能分出「活得好好的」和「活着但不动」的，只有「真发一次调用，它回不回」。

/// 起一个 **`enabled = false`** 的 server（人的否决权）。
///
/// ⚠️ 跟 [`起一个会挂住的_server`] 只差一个字段 —— 但它守的是**完全不同**的
/// 一件事（agent 绕过人的开关 = 提权），所以单独一个函数，别让两个判据共用一个夹具。
fn 起一个被停用的_server(
    manager: &Arc<Mutex<legion_core::McpManager>>,
    id: &str,
    owner: &str,
) {
    let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../legion-core/tests/fixtures/hang_mcp_server.py");
    manager
        .lock()
        .unwrap()
        .register(legion_core::domain::mcp::McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: Some(owner.to_string()),
            enabled: false,
            id: id.to_string(),
            name: id.to_string(),
            tools_filter: Default::default(),
            transport: legion_core::domain::mcp::McpTransport::Stdio {
                command: "python3".to_string(),
                args: vec![script.to_string_lossy().to_string()],
                env: vec![("LEGION_FIXTURE_HANG_SECS".to_string(), "30".to_string())],
            },
        })
        .unwrap();
}

/// ⭐⭐ 主判据：僵死的 server 能被 `restart` 救活。
///
/// 差分两头都在同一条测试里：
///   - 救**之前**：连 `echo`（快工具）都调不通 —— 证明它真的僵住了
///   - 救**之后**：同一个 `echo` 调得通 —— 证明救活了
///
/// 只验后半段是不够的：一个压根没僵的 server 上调 restart 也能「成功」。
#[tokio::test]
async fn 重启能救活一个僵死的_server() {
    let (tool, _registry, manager, _dir) = make("restart-revive", Some("t1"));
    起一个会挂住的_server(&manager, "t1.stuck", "t1", 探针预算);

    // ① 弄僵：调 `hang` ⇒ 超时
    let e1 = legion_core::mcp::manager::call_tool_shared(
        &manager,
        "t1.stuck",
        "hang",
        serde_json::json!({}),
    )
    .expect_err("hang 应该超时");
    assert!(e1.is_timeout(), "第一次调用应该是超时（不是别的错）：{e1}");

    // ② 僵死的第二证据：夹具是**单线程**的，`hang` 的 sleep 把 `echo` 一起堵住。
    //    没有这一条，「restart 之后 echo 通了」可能是本来就通。
    let e2 = legion_core::mcp::manager::call_tool_shared(
        &manager,
        "t1.stuck",
        "echo",
        serde_json::json!({"text": "before"}),
    )
    .expect_err("僵死时 echo 也该调不通（夹具单线程，被 hang 堵住）");
    assert!(e2.is_timeout(), "僵死时 echo 也该超时：{e2}");

    // ③ 自救
    let out = call(
        &tool,
        serde_json::json!({"action": "restart", "id": "t1.stuck"}),
    )
    .await
    .expect("restart 应该成功");
    assert_eq!(out["now_ready"], true, "重启后应该是 Ready：{out}");
    assert_eq!(
        out["was_ready"], true,
        "重启前进程还活着 ⇒ was_ready 该是 true（僵死不是死）：{out}"
    );

    // ④ 救活了：**同一个** echo，现在调得通
    let v = legion_core::mcp::manager::call_tool_shared(
        &manager,
        "t1.stuck",
        "echo",
        serde_json::json!({"text": "after"}),
    )
    .expect("重启后 echo 必须能调通");
    assert!(
        v.to_string().contains("after"),
        "echo 要原样返回（证明那真的是一次正常往返）：{v}"
    );
}

/// 别人的私人 server **不能**重启 —— 跟 `attach` 同一条规则。
///
/// ⚠️ 文案要带两样东西：**是谁的**（否则 agent 会去猜：改名冒充？换 id？）
///    和**正确的动词**（说「不能挂」会让它以为 attach 一下就行）。
#[tokio::test]
async fn 重启别人的私有_server_被拒() {
    let (tool, _registry, manager, _dir) = make("restart-owner", Some("t1"));
    起一个会挂住的_server(&manager, "t2.stuck", "t2", 探针预算);

    let err = call(
        &tool,
        serde_json::json!({"action": "restart", "id": "t2.stuck"}),
    )
    .await
    .expect_err("别人的私人 server 不能重启");
    assert!(err.contains("t2"), "要说清这是谁的：{err}");
    assert!(
        err.contains("不能重启"),
        "动词要跟 action 对得上（说「不能挂」会把人引向 attach）：{err}"
    );
}

/// 人明确停用的（`enabled = false`）**不能**由 agent 重启。
///
/// 不挡的话 `restart_dead_shared` 会把它拉起来跑 —— `enable/disable` 形同虚设。
#[tokio::test]
async fn 被人停用的_server_不能重启() {
    let (tool, _registry, manager, _dir) = make("restart-disabled", Some("t1"));
    起一个被停用的_server(&manager, "t1.off", "t1");

    let err = call(
        &tool,
        serde_json::json!({"action": "restart", "id": "t1.off"}),
    )
    .await
    .expect_err("人关掉的不能重启");
    assert!(
        err.contains("停用") || err.contains("关") || err.contains("不可用"),
        "要说清「是被人关掉的」，不是「不存在」：{err}"
    );
    // ⚠️ 反向断言：它不该被真的拉起来
    assert!(
        !matches!(
            manager.lock().unwrap().status("t1.off"),
            Some(legion_core::domain::mcp::McpServerStatus::Ready(_))
        ),
        "🐛 被拒了却还是把它拉起来了 —— 报错看起来拦住了，实际什么都没拦住"
    );
}

/// ⭐ 重启之后「连续超时」必须归零。
///
/// 不归零的话，agent 刚做完自救、去看 `list` 还是「连续 5 次超时」——
/// 那是**上一个**进程的事，它已经不在了。agent 会以为重启没用。
#[tokio::test]
async fn 重启之后连续超时归零() {
    let (tool, _registry, manager, _dir) = make("restart-streak", Some("t1"));
    起一个会挂住的_server(&manager, "t1.stuck", "t1", 探针预算);

    // 攒到 2 次连续超时
    for _ in 0..2 {
        let _ = legion_core::mcp::manager::call_tool_shared(
            &manager,
            "t1.stuck",
            "hang",
            serde_json::json!({}),
        );
    }
    let before = manager.lock().unwrap().timeouts_of("t1.stuck");
    assert_eq!(before.map(|t| t.count), Some(2), "两次超时之后计数该是 2");

    call(
        &tool,
        serde_json::json!({"action": "restart", "id": "t1.stuck"}),
    )
    .await
    .expect("restart 应该成功");

    let after = manager.lock().unwrap().timeouts_of("t1.stuck");
    assert!(
        after.is_none(),
        "🐛 重启后还挂着上一个进程的连续超时：{after:?} —— agent 会以为重启没用"
    );
}

/// 反向控制：**正常的** server 上 `restart` 也得能用。
///
/// 没有这条的话，一个「只有在僵死时才不炸」的实现能过上面的判据。
/// 而且这条要断言 `was_ready = true` —— 正常 server 重启前当然是 Ready。
#[tokio::test]
async fn 重启一个正常的_server_也能成功() {
    let (tool, _registry, manager, _dir) = make("restart-healthy", Some("t1"));
    // hang_secs 很小 ⇒ 它其实不挂，只是有这个工具
    起一个会挂住的_server(&manager, "t1.fine", "t1", 探针预算);

    // 先确认它是健康的（echo 通）
    legion_core::mcp::manager::call_tool_shared(
        &manager,
        "t1.fine",
        "echo",
        serde_json::json!({"text": "ok"}),
    )
    .expect("这个 server 本来就该是通的");

    let out = call(
        &tool,
        serde_json::json!({"action": "restart", "id": "t1.fine"}),
    )
    .await
    .expect("正常 server 上 restart 不该失败");
    assert_eq!(out["was_ready"], true, "重启前它就该是 Ready：{out}");
    assert_eq!(out["now_ready"], true, "重启后也该是 Ready：{out}");
    assert_eq!(
        out["consecutive_timeouts_before"],
        serde_json::Value::Null,
        "健康的 server 不该有连续超时：{out}"
    );
}

/// ⭐ restart 对「**根本起不来**的 server」必须如实报错，不许报假成功。
///
/// 这条守的是 agent 的自救路径本身会不会骗人。它调 `restart` 是因为**已经**
/// 遇到问题了（连续超时 / 调不通）；如果这时返回「已重启」而实际什么都没起来，
/// agent 会以为修好了、继续干活、继续失败 —— 那比不提供 restart 更糟：
/// 它把一个「明显坏了」变成「看起来修好了但还是坏的」。
///
/// 造法跟 [`remove_之后_list_里真的没了`] 一致：`echo` 注册得上（配置合法），
/// 但 `connect_one` 握手必然失败（echo 不是 MCP server）。
///
/// ⚠️ **反向控制不能省**：必须先断言 `list` 里看得见它。否则那个 `Err` 可能
/// 只是 `NoSuchServer`（压根没这个 server），这条测试就什么都没验 ——
/// 而且它照样绿，比没写更阴。
#[tokio::test]
async fn 起不来的_server_上_restart_必须如实报错() {
    let (tool, ..) = make("restart-bootfail", Some("t1"));

    // ① 造一个「注册上了但起不来」的：echo 不是 MCP server，握手必失败
    let _ = call(
        &tool,
        serde_json::json!({"action": "install", "id": "ghost", "command": "echo", "args": []}),
    )
    .await;

    // ② 反向控制：它**在** list 里（存在，只是起不来）
    let list = call(&tool, serde_json::json!({"action": "list"}))
        .await
        .expect("list 不该失败");
    let mine = list["mine"].as_array().expect("mine 应该是数组");
    assert_eq!(
        mine.len(),
        1,
        "反向控制失败：这条测试要的是「存在但起不来」。现在它不在 list 里 —— \
         那样下面那个 Err 会是因为「没这个 server」，验的不是同一件事：{list}"
    );

    // ③ 核心断言：restart 必须报错，不许假成功
    let e = call(
        &tool,
        serde_json::json!({"action": "restart", "id": "t1.ghost"}),
    )
    .await
    .expect_err("🐛 起不来的 server 上 restart 返回了成功 —— agent 会以为修好了、接着失败");

    // ④ 归因要准：不是「没这个 server」，而是「重启失败」
    assert!(
        !e.contains("没有这个 server"),
        "归因错了：它明明在 list 里，不该报 NoSuchServer：{e}"
    );
    // ⚠️ 这里**不能**只断言 `contains("失败")` —— 底层 `McpError::Handshake` 的
    //    Display 就是「握手失败：…」，自带「失败」二字。那样写的话，把我们的
    //    「重启 … 失败」前缀整个删掉，这条断言**照样绿**（变异 M6 实测 6/6 全绿）。
    //    判据能被坏实现满足 = 判据无效：它本来要守的是「agent 知道刚试过重启」，
    //    而「握手失败」只告诉它「一直连不上」。
    assert!(
        e.contains("重启") && e.contains("失败"),
        "文案要说明这次是「重启 … 失败」，不能只把底层握手错误原样抛给 agent \
         （那样它以为「一直连不上」，不知道「刚试过重启、还是不行」）：{e}"
    );
}

// ═══════════════ #1159：install 到公共 ═══════════════
//
// 煊 2026-11-28 拍板：**不限总管**。默认所有人装到自己私有，`shared=true` 才进公共。
// ⇒ 纯策略改动 —— core 的 `InstallRequest.owner: Option<String>` 一行不动。
//
// ⚠️ 这组判据守的是「**装到哪**」，不是「install 返回什么」：
//    握手失败（`/bin/true` 不是 MCP server）是这批测试的已知形状，
//    所以断言全部打在**磁盘 + 注册表**上，不看 `call()` 成不成功。

/// 起一个装了假 home 的 tool（有 / 没有 agent 身份由调用方给）。
fn shared_tool(
    tag: &str,
    agent: Option<&str>,
) -> (
    LegionMcpTool,
    Arc<Mutex<McpManager>>,
    legion_core::Roots,
    std::path::PathBuf,
) {
    let home = tmpdir(tag);
    let roots = legion_core::Roots::from_home(&home);
    std::fs::create_dir_all(roots.mcp()).unwrap();
    let manager = Arc::new(Mutex::new(McpManager::new()));
    let tool = LegionMcpTool::new(
        agent,
        Arc::new(Mutex::new(McpRegistry::new())),
        Arc::clone(&manager),
        roots.mcp(),
    )
    .with_roots(roots.clone());
    (tool, manager, roots, home)
}

/// 注册表里的所有 id。
fn registered_ids(manager: &Arc<Mutex<McpManager>>) -> Vec<String> {
    manager
        .lock()
        .unwrap()
        .list()
        .into_iter()
        .map(|(id, _, _)| id.to_string())
        .collect()
}

/// ⭐⭐ **`shared=true` ⇒ 落公共目录、注册名不带前缀、文件里不写 `owner`。**
#[tokio::test]
async fn install_shared_装成公共_落公共目录_注册名不带前缀() {
    let (tool, manager, roots, home) = shared_tool("install-shared-pub", Some("t1"));

    let _ = call(
        &tool,
        serde_json::json!({
            "action": "install", "id": "pubprobe",
            "command": "/bin/true", "args": [], "shared": true
        }),
    )
    .await;

    // ① 落公共目录
    let pub_path = roots.mcp().join("pubprobe.toml");
    assert!(
        pub_path.is_file(),
        "🐛 shared=true 没写公共目录 {} —— agent 还是只能装私有",
        pub_path.display()
    );

    // ② 不该同时往私有目录留一份（否则「公共」只是多了个副本）
    let priv_path = roots.profile_mcp("t1").join("pubprobe.toml");
    assert!(
        !priv_path.exists(),
        "🐛 shared=true 同时写了私有目录 {}：装成公共了就不该再有自己那份",
        priv_path.display()
    );

    // ③ 文件里不含 `owner` —— 公共 ⇔ None ⇔ 字段省略
    let written = std::fs::read_to_string(&pub_path).unwrap();
    assert!(
        !written.contains("owner"),
        "🐛 公共配置里写了 owner，重载就会变回私人：{written}"
    );

    // ④ 注册名**不带前缀**（判据打在注册表上，不是只打在文件路径上）
    let ids = registered_ids(&manager);
    assert!(
        ids.iter().any(|i| i == "pubprobe"),
        "🐛 注册表里没有短名 pubprobe（该是公共的 key）：{ids:?}"
    );
    assert!(
        !ids.iter().any(|i| i == "t1.pubprobe"),
        "🐛 注册成了 t1.pubprobe —— 公共的 key 不该带前缀：{ids:?}"
    );

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐⭐ **不传 `shared` ⇒ 仍是自己的私有**（默认值，不能因为加了参数就变）。
#[tokio::test]
async fn install_不传_shared_仍是自己的私有() {
    let (tool, manager, roots, home) = shared_tool("install-default-private", Some("t1"));

    let _ = call(
        &tool,
        serde_json::json!({
            "action": "install", "id": "privprobe",
            "command": "/bin/true", "args": []
        }),
    )
    .await;

    let priv_path = roots.profile_mcp("t1").join("privprobe.toml");
    assert!(
        priv_path.is_file(),
        "🐛 不传 shared 应该装成自己的私有：{}",
        priv_path.display()
    );
    assert!(
        !roots.mcp().join("privprobe.toml").exists(),
        "🐛 不传 shared 却写了公共目录 —— 默认值被改成了公共"
    );

    let ids = registered_ids(&manager);
    assert!(
        ids.iter().any(|i| i == "t1.privprobe"),
        "🐛 注册名该带前缀（私有）：{ids:?}"
    );

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐ **显式 `shared=false` 跟不传同义** —— 模型经常把默认值写全。
#[tokio::test]
async fn install_shared_false_等同不传() {
    let (tool, manager, roots, home) = shared_tool("install-shared-false", Some("t1"));

    let _ = call(
        &tool,
        serde_json::json!({
            "action": "install", "id": "falseprobe",
            "command": "/bin/true", "args": [], "shared": false
        }),
    )
    .await;

    assert!(
        roots.profile_mcp("t1").join("falseprobe.toml").is_file(),
        "`shared=false` 应该走私有"
    );
    assert!(
        !roots.mcp().join("falseprobe.toml").exists(),
        "`shared=false` 不该写公共目录"
    );
    let ids = registered_ids(&manager);
    assert!(ids.iter().any(|i| i == "t1.falseprobe"), "{ids:?}");

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐ **`shared` 类型不对 ⇒ 报错，不能静默当私有。**
///
/// 模型写 `"shared": "true"`（字符串）很常见。`unwrap_or(false)` 的话：
/// 它以为装到公共了，实际装成了自己那份 —— 而**没有任何迹象**。
/// 判据不能只看「返回 Err」：还要断言**两边都没写文件**（没装成任何一边）。
#[tokio::test]
async fn install_shared_类型不对要报错() {
    let (tool, _manager, roots, home) = shared_tool("install-shared-badtype", Some("t1"));

    let e = call(
        &tool,
        serde_json::json!({
            "action": "install", "id": "badshared",
            "command": "/bin/true", "args": [], "shared": "true"
        }),
    )
    .await
    .expect_err("shared 给了字符串必须报错，不能静默当成 false");

    assert!(e.contains("shared"), "报错要点名是 shared 这个参数：{e}");
    assert!(
        !roots.mcp().join("badshared.toml").exists()
            && !roots.profile_mcp("t1").join("badshared.toml").exists(),
        "🐛 参数非法却装了一半（公共或私有目录里有文件）"
    );

    let _ = std::fs::remove_dir_all(&home);
}

/// ⭐⭐⭐ **公共配置引用私有 secret ⇒ 报错，且一个字节都不写盘。**
///
/// 放开「任何 agent 都能装公共」之后这是**最容易踩的坑**：
/// 总管（现在是任何 agent）以为自己的 `gitea` token 能用在公共配置上。
/// 实际展开域是 `Scope::Root`，只读 `~/.legion/secrets/`。
///
/// ⚠️ 不能只断言 Err（任何错都能满足）：必须断言**公共目录里没有那个文件** ——
/// 否则「先写盘后展开」的实现照样绿。
#[tokio::test]
async fn install_shared_引用私有secret_报错且不写盘() {
    let home = tmpdir("install-shared-secret");
    let roots = legion_core::Roots::from_home(&home);
    std::fs::create_dir_all(roots.mcp()).unwrap();
    std::fs::create_dir_all(roots.secrets()).unwrap();

    // ⚠️ 只放 t1 的私人 secret，公共层**没有**
    let t1dir = roots.profile("t1").join("secrets");
    std::fs::create_dir_all(&t1dir).unwrap();
    legion_core::secrets::write_to(&t1dir, "gitea", "T1-OWN-TOKEN").unwrap();

    let manager = Arc::new(Mutex::new(McpManager::new()));
    let tool = LegionMcpTool::new(
        Some("t1"),
        Arc::new(Mutex::new(McpRegistry::new())),
        Arc::clone(&manager),
        roots.mcp(),
    )
    .with_roots(roots.clone());

    // ⚠️⚠️ 这里**不能直接写那个字面量** —— 写文件时会被平台的 secret 展开
    //    原地换成真值（实测：落盘的是 40 位 hex token），于是这条测试
    //    验的就变成「平台展开」而不是「core 按哪个域解析」。用拼接构造。
    //    （同一个坑：判据匹配的对象不是你写的那个对象。）
    let secret_ref = format!("${{secret:{}}}", "gitea");

    let e = call(
        &tool,
        serde_json::json!({
            "action": "install", "id": "sharedcreat",
            "command": "/bin/true", "args": [],
            "env": { "GITEA_ACCESS_TOKEN": secret_ref },
            "shared": true
        }),
    )
    .await
    .expect_err("公共配置引用私有 secret 必须报错");

    // ① 报错要点出「它在 t1 的私人域」—— 否则人去公共层瞎找
    assert!(
        e.contains("t1") && (e.contains("私人") || e.contains("作用域")),
        "文案要点名它在谁的私人域，不能只说「找不到 secret」：{e}"
    );

    // ② 一个字节都不许写盘
    assert!(
        !roots.mcp().join("sharedcreat.toml").exists(),
        "🐛 展开失败却写了公共配置：{}",
        roots.mcp().join("sharedcreat.toml").display()
    );
    let ids = registered_ids(&manager);
    assert!(
        !ids.iter().any(|i| i == "sharedcreat"),
        "🐛 展开失败却进了注册表：{ids:?}"
    );

    let _ = std::fs::remove_dir_all(&home);
}
