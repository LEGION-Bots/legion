//! `legion_browser` 执行体的集成测试（真浏览器）。
//!
//! ⚠️ 依赖本机装了 Chromium 系浏览器，找不到就跳过。

use ides_core::tool::Tool;
use legion_ides::browser_tool::LegionBrowserTool;

/// ⭐ open → eval → snapshot → close 整条链。
#[tokio::test]
async fn open_eval_snapshot_close_roundtrip() {
    let _serial = browser_lock().lock().await;
    if !browser_tests_enabled() {
        return;
    }

    let file =
        std::env::temp_dir().join(format!("legion-browser-tool-{}.html", std::process::id()));
    std::fs::write(
        &file,
        "<html><body><h1>hello</h1><p>world</p></body></html>",
    )
    .unwrap();

    let tool = LegionBrowserTool::new(None);

    // 先收集所有结果（不中途 panic），确保 close 一定会被调、文件一定会被删
    let open_r = tool
        .call(&format!(
            r#"{{"action":"open","url":"{}"}}"#,
            file.display()
        ))
        .await;
    let eval_r = tool.call(r#"{"action":"eval","expression":"1+2"}"#).await;
    let snap_r = tool.call(r#"{"action":"snapshot"}"#).await;
    let close_r = tool.call(r#"{"action":"close"}"#).await;
    let _ = std::fs::remove_file(&file);

    // 再统一断言（失败信息里带上原始返回，好定位）
    let opened: serde_json::Value = serde_json::from_str(&open_r.expect("open 失败")).unwrap();
    assert_eq!(opened["opened"], true, "open 应成功：{opened}");

    let ev: serde_json::Value = serde_json::from_str(&eval_r.expect("eval 失败")).unwrap();
    assert_eq!(ev["result"]["value"].as_i64(), Some(3), "1+2 应=3：{ev}");

    let snap: serde_json::Value = serde_json::from_str(&snap_r.expect("snapshot 失败")).unwrap();
    let text = snap["result"]["value"].as_str().unwrap_or("");
    assert!(text.contains("hello"), "snapshot 应含 hello：{text}");

    let closed: serde_json::Value = serde_json::from_str(&close_r.expect("close 失败")).unwrap();
    assert_eq!(closed["closed"], true, "close 应成功：{closed}");
}

/// 没 open 就 snapshot/eval ⇒ 明确报错「先 open」，不是空壳、不是 panic。
#[tokio::test]
async fn action_before_open_says_so() {
    let tool = LegionBrowserTool::new(None);

    let r = tool.call(r#"{"action":"snapshot"}"#).await;
    match r {
        Err(e) => assert!(
            e.to_string().contains("先 open"),
            "错误要说清先 open，实际：{e}"
        ),
        Ok(s) => panic!("没 open 就该报错，实际成功：{s}"),
    }

    let _ = tool.call(r#"{"action":"close"}"#).await; // 幂等清场
}

/// screenshot：落盘 tmp + reflow 回流缩略图 + 状态用完清空。
#[tokio::test]
async fn screenshot_saves_file_and_reflows() {
    let _serial = browser_lock().lock().await;
    if !browser_tests_enabled() {
        return;
    }

    let file =
        std::env::temp_dir().join(format!("legion-browser-shot-{}.html", std::process::id()));
    std::fs::write(
        &file,
        "<html><body style='background:red'><h1>shot</h1></body></html>",
    )
    .unwrap();

    let tool = LegionBrowserTool::new(None);
    let _ = tool
        .call(&format!(
            r#"{{"action":"open","url":"{}"}}"#,
            file.display()
        ))
        .await;

    let shot_r = tool.call(r#"{"action":"screenshot"}"#).await;
    let _ = std::fs::remove_file(&file);

    let shot: serde_json::Value = serde_json::from_str(&shot_r.expect("screenshot 失败")).unwrap();
    assert_eq!(shot["saved"], true, "screenshot 应成功：{shot}");
    let path = shot["path"].as_str().unwrap().to_string();
    assert!(
        path.contains("legion-shot"),
        "默认该落 tmp（legion-shot 前缀）：{path}"
    );

    // 文件真的存在、非空、是 PNG（不是黑图/空文件 —— 用 magic bytes 判）
    let bytes = std::fs::read(&path).expect("截图文件不存在");
    assert!(bytes.len() > 100, "截图太小像空的：{} 字节", bytes.len());
    assert_eq!(
        &bytes[..8],
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        "不是 PNG magic bytes"
    );

    // reflow 返回缩略图
    let reflow = tool.reflow(r#"{"action":"screenshot"}"#, "").await;
    let reflow = reflow.expect("screenshot 后应该回流");
    assert_eq!(reflow.images.len(), 1);
    assert!(
        reflow.images[0].starts_with("data:image/png;base64,"),
        "回流的是 data URL"
    );

    // ⭐ 用完清空：第二次回流 None（防止下次误回流旧图）
    let again = tool.reflow(r#"{"action":"screenshot"}"#, "").await;
    assert!(again.is_none(), "reflow 后状态应清空");

    let _ = tool.call(r#"{"action":"close"}"#).await;
    let _ = std::fs::remove_file(&path);
}

/// reflow 只在 screenshot 时触发；没截图就不回流。
#[tokio::test]
async fn reflow_only_for_screenshot_action() {
    let tool = LegionBrowserTool::new(None);
    // 非 screenshot action 不回流
    assert!(tool.reflow(r#"{"action":"eval"}"#, "").await.is_none());
    // 没截图，last_shot 空 ⇒ 也不回流
    assert!(tool
        .reflow(r#"{"action":"screenshot"}"#, "")
        .await
        .is_none());
}

// ─────────────── click / type（issue #189 坑②）───────────────
//
// ⚠️ 参数一律用 `json!` 构造再 `.to_string()`。
//    手写 `r#"{"selector":"#b"}"#` 会被 `"#` 提前终止原始字符串（真踩过）。

/// ⭐ **这个环境能不能真跑浏览器测试**（照 `SKIP_SLOW_CONTRACT` 的样板）。
///
/// # 为什么要显式开关，而不是只看 `locate()` 成不成功
///
/// `locate()` 成功 **≠** 能起窗口：
///
/// | 环境 | locate() | open() |
/// |---|---|---|
/// | 本机（macOS，有 Edge） | ✅ | ✅ |
/// | CI 容器（**没浏览器**） | ❌ | — |
/// | ⚠️ 容器里装了 chromium 但**没 DISPLAY** | ✅ | ❌ 15 秒超时 |
///
/// 第三行是最坏的：`locate()` 过了，`open()` 卡 15 秒再 panic，而且每条测试都来一遍。
///
/// # 开关：`SKIP_BROWSER_TESTS`
///
/// `.gitea/workflows/ci.yaml` 里设 `SKIP_BROWSER_TESTS: "1"`。
/// 本地跑（不设）时照常真起浏览器。
///
/// ⚠️ **代价必须说清：CI 上这些测试等于不跑** —— 真浏览器测试不进合并闸门。
/// 这不是偷懒：CI 里根本没有那个东西，让它在 CI 上「通过」只能靠跳过。
/// 「agent 真能驱动浏览器」这条判据只能在本机（或人肉）验。
///
/// ```bash
/// # 本机：真跑
/// cargo test -p legion-ides --test browser_tool
/// # 模拟 CI：跳过
/// SKIP_BROWSER_TESTS=1 cargo test -p legion-ides --test browser_tool
/// ```
fn browser_tests_enabled() -> bool {
    // ⚠️ **设了就跳过**（`.is_ok()`），不是严格等于 "1" ——
    //    跟 `SKIP_SLOW_CONTRACT` 同一个语义。写成 `== Ok("1")` 的陷阱：
    //    有人写 `SKIP_BROWSER_TESTS=true` 时会被当成「没设」⇒ 容器里照跑
    //    ⇒ 9 条测试各卡 15 秒超时。**那是静默失效。**
    if std::env::var("SKIP_BROWSER_TESTS").is_ok() {
        eprintln!("⏭  跳过真浏览器测试（SKIP_BROWSER_TESTS=1 —— CI 容器里没有浏览器）");
        return false;
    }
    legion_core::browser::locate().is_ok()
}

/// 串行化「起真浏览器」的测试 —— 浏览器窗口是**机器级独占资源**。
///
/// ## 为什么需要（实测，不是预防性）
///
/// 默认并行跑 9 个测试 ⇒ 同时起多个 Edge 实例，症状：
///
/// ```text
/// CDP 等 Page.captureScreenshot 响应超时/断连：Connection reset without closing handshake
/// CDP 发 Runtime.evaluate 失败：Trying to work with closed connection
/// ```
///
/// 根因是 `browser::launch::find_free_port()` 的「先 bind 试探、再交给 Edge」
/// 有 TOCTOU 窗口：两个测试同时拿到同一个端口，一个的 CDP 连接会被另一个踢掉。
///
/// ⚠️ **不是产品 bug**：一个 agent 一个会话的设计本来就假设单窗口。
///    要修也是修端口分配，不在测试这层。
/// ⚠️ 用 **`tokio::sync::Mutex`** 而不是 `std::sync::Mutex`：
/// 这把锁要跨 `await` 持有，而 `std::sync::MutexGuard` **不是 `Send`** ——
/// clippy 会报 `MutexGuard is held across an await point`，
/// 而 CI 的 clippy 是 `-D warnings` ⇒ **直接红**。`tokio::sync::Mutex` 的
/// guard 是 `Send` 的，跨 await 是它的正常用法。
fn browser_lock() -> &'static tokio::sync::Mutex<()> {
    use std::sync::OnceLock;
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn args(v: serde_json::Value) -> String {
    v.to_string()
}

/// 起一个只有按钮的页面；点中后把 `event.isTrusted` 和次数记到 window。
fn write_click_page(tag: &str) -> std::path::PathBuf {
    let file = std::env::temp_dir().join(format!("legion-click-{tag}-{}.html", std::process::id()));
    std::fs::write(
        &file,
        r#"<html><head><title>click test</title></head><body style="margin:0">
<button id="b" style="width:200px;height:100px"
  onclick="window.__trusted = event.isTrusted; window.__clicks = (window.__clicks||0)+1">
  点我
</button>
</body></html>"#,
    )
    .unwrap();
    file
}

/// 跑一段 JS，返回 CDP 的 `{result:{type,value}}`。
///
/// ⚠️ **不 panic**：返回值给调用方，让它在 `close` 之后再断言。
///    踩过 —— 这里 `.expect()` 在 close 之前炸，浏览器窗口就留成了孤儿。
async fn eval_raw(tool: &LegionBrowserTool, expr: &str) -> Result<serde_json::Value, String> {
    let out = tool
        .call(&args(
            serde_json::json!({ "action": "eval", "expression": expr }),
        ))
        .await
        .map_err(|e| format!("eval 失败：{e}"))?;
    serde_json::from_str(&out).map_err(|e| format!("eval 返回不是 JSON：{e}（{out}）"))
}

/// ⭐⭐ **核心判据**：click 发的是真实鼠标事件（`isTrusted: true`）。
///
/// 区分两种实现：
/// - `Input.dispatchMouseEvent`（我们用的）⇒ isTrusted = **true**
/// - `eval` 里 `el.click()`（合成事件）  ⇒ isTrusted = **false**
#[tokio::test]
async fn click_dispatches_a_real_trusted_event() {
    let _serial = browser_lock().lock().await;
    if !browser_tests_enabled() {
        eprintln!("⚠️ 本机没找到 Chromium 系浏览器，跳过");
        return;
    }

    let file = write_click_page("trusted");
    let tool = LegionBrowserTool::new(None);
    let _ = tool
        .call(&args(
            serde_json::json!({ "action": "open", "url": file.display().to_string() }),
        ))
        .await;

    let click_r = tool
        .call(&args(
            serde_json::json!({ "action": "click", "selector": "#b" }),
        ))
        .await;
    let ev = eval_raw(
        &tool,
        "JSON.stringify({trusted: window.__trusted, clicks: window.__clicks})",
    )
    .await;
    let _ = tool
        .call(&args(serde_json::json!({ "action": "close" })))
        .await;
    let _ = std::fs::remove_file(&file);

    let clicked: serde_json::Value = serde_json::from_str(&click_r.expect("click 失败")).unwrap();
    assert_eq!(clicked["clicked"], true, "click 应成功：{clicked}");

    let ev = ev.expect("读页面状态失败");
    let raw = ev["result"]["value"].as_str().unwrap_or("{}");
    let v: serde_json::Value = serde_json::from_str(raw).expect("页面状态不是 JSON");
    assert_eq!(
        v["clicks"].as_i64(),
        Some(1),
        "点击 handler 必须真跑一次：{v}"
    );
    assert_eq!(
        v["trusted"].as_bool(),
        Some(true),
        "⚠️ isTrusted 必须 true —— false 说明发的是合成事件（eval 的 el.click()），\
         那正是坑② 要堵的「点了但没效果」：{v}"
    );
}

/// ⭐ 点真链接 ⇒ URL 真的变了（issue #189 验收判据原话）。
#[tokio::test]
async fn click_on_link_changes_url() {
    let _serial = browser_lock().lock().await;
    if !browser_tests_enabled() {
        eprintln!("⚠️ 本机没找到 Chromium 系浏览器，跳过");
        return;
    }

    let page = std::env::temp_dir().join(format!("legion-nav-a-{}.html", std::process::id()));
    let target = std::env::temp_dir().join(format!("legion-nav-b-{}.html", std::process::id()));
    std::fs::write(
        &target,
        "<html><head><title>第二页</title></head><body>第二页</body></html>",
    )
    .unwrap();
    std::fs::write(
        &page,
        format!(
            r#"<html><head><title>nav-a</title></head><body><a id="go" href="file://{}">去第二页</a></body></html>"#,
            target.display()
        ),
    )
    .unwrap();

    let tool = LegionBrowserTool::new(None);
    let _ = tool
        .call(&args(
            serde_json::json!({ "action": "open", "url": page.display().to_string() }),
        ))
        .await;

    let before = eval_raw(&tool, "location.href").await;
    let before = before
        .as_ref()
        .ok()
        .and_then(|v| v["result"]["value"].as_str())
        .unwrap_or("")
        .to_string();

    let _ = tool
        .call(&args(
            serde_json::json!({ "action": "click", "selector": "#go" }),
        ))
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;

    let after = eval_raw(&tool, "location.href").await;
    let after = after.expect("读 URL 失败");
    let after = after["result"]["value"].as_str().unwrap_or("").to_string();

    let _ = tool
        .call(&args(serde_json::json!({ "action": "close" })))
        .await;
    let _ = std::fs::remove_file(&page);
    let _ = std::fs::remove_file(&target);

    assert!(before.contains("legion-nav-a"), "起点应还是 a：{before}");
    assert!(
        after.contains("legion-nav-b"),
        "点链接后 URL 该跳到 b（before={before}, after={after}）"
    );
}

/// ⚠️ 负向：选择器写错 ⇒ **明确报「没找到」**，不是「点了但没效果」。
#[tokio::test]
async fn click_with_wrong_selector_reports_not_found() {
    let _serial = browser_lock().lock().await;
    if !browser_tests_enabled() {
        eprintln!("⚠️ 本机没找到 Chromium 系浏览器，跳过");
        return;
    }

    let file = write_click_page("notfound");
    let tool = LegionBrowserTool::new(None);
    let _ = tool
        .call(&args(
            serde_json::json!({ "action": "open", "url": file.display().to_string() }),
        ))
        .await;

    let r = tool
        .call(&args(
            serde_json::json!({ "action": "click", "selector": "#no-such-button" }),
        ))
        .await;
    let _ = tool
        .call(&args(serde_json::json!({ "action": "close" })))
        .await;
    let _ = std::fs::remove_file(&file);

    match r {
        Err(e) => {
            let msg = e.to_string();
            assert!(msg.contains("没找到"), "错误要说「没找到」：{msg}");
            assert!(msg.contains("#no-such-button"), "错误要带选择器：{msg}");
        }
        Ok(s) => panic!("选择器写错必须报错，实际成功返回：{s}"),
    }
}

/// ⭐ type 真把字输进去了，且 input 事件是真实的。
#[tokio::test]
async fn type_inserts_text_into_input() {
    let _serial = browser_lock().lock().await;
    if !browser_tests_enabled() {
        eprintln!("⚠️ 本机没找到 Chromium 系浏览器，跳过");
        return;
    }

    let file = std::env::temp_dir().join(format!("legion-type-{}.html", std::process::id()));
    std::fs::write(
        &file,
        r#"<html><head><title>type test</title></head><body>
<input id="i" style="width:300px;height:40px"
  oninput="window.__inputTrusted = event.isTrusted; window.__inputs = (window.__inputs||0)+1">
</body></html>"#,
    )
    .unwrap();

    let tool = LegionBrowserTool::new(None);
    let _ = tool
        .call(&args(
            serde_json::json!({ "action": "open", "url": file.display().to_string() }),
        ))
        .await;

    let type_r = tool
        .call(&args(serde_json::json!({
            "action": "type", "selector": "#i", "text": "hello 世界"
        })))
        .await;

    let ev = eval_raw(
        &tool,
        "JSON.stringify({v: document.querySelector('#i').value, \
         trusted: window.__inputTrusted, inputs: window.__inputs})",
    )
    .await;
    let _ = tool
        .call(&args(serde_json::json!({ "action": "close" })))
        .await;
    let _ = std::fs::remove_file(&file);

    let typed: serde_json::Value = serde_json::from_str(&type_r.expect("type 失败")).unwrap();
    assert_eq!(typed["typed"], true, "type 应成功：{typed}");

    let ev = ev.expect("读页面状态失败");
    let raw = ev["result"]["value"].as_str().unwrap_or("{}");
    let v: serde_json::Value = serde_json::from_str(raw).expect("页面状态不是 JSON");
    assert_eq!(
        v["v"].as_str(),
        Some("hello 世界"),
        "输入框的值必须真的变了：{v}"
    );
    assert_eq!(
        v["trusted"].as_bool(),
        Some(true),
        "⚠️ input 事件 isTrusted 必须 true：{v}"
    );
}

/// type 不带 selector ⇒ 输到当前焦点。
#[tokio::test]
async fn type_without_selector_goes_to_focused_element() {
    let _serial = browser_lock().lock().await;
    if !browser_tests_enabled() {
        eprintln!("⚠️ 本机没找到 Chromium 系浏览器，跳过");
        return;
    }

    let file = std::env::temp_dir().join(format!("legion-type2-{}.html", std::process::id()));
    std::fs::write(
        &file,
        r#"<html><head><title>type2</title></head><body><input id="i"></body></html>"#,
    )
    .unwrap();

    let tool = LegionBrowserTool::new(None);
    let _ = tool
        .call(&args(
            serde_json::json!({ "action": "open", "url": file.display().to_string() }),
        ))
        .await;
    // 先点一下拿焦点，再不带 selector 输入
    let _ = tool
        .call(&args(
            serde_json::json!({ "action": "click", "selector": "#i" }),
        ))
        .await;
    let r = tool
        .call(&args(
            serde_json::json!({ "action": "type", "text": "abc" }),
        ))
        .await;

    let ev = eval_raw(&tool, "document.querySelector('#i').value").await;
    let _ = tool
        .call(&args(serde_json::json!({ "action": "close" })))
        .await;
    let _ = std::fs::remove_file(&file);

    assert!(r.is_ok(), "type 失败：{:?}", r.err());
    let ev = ev.expect("读输入框失败");
    assert_eq!(
        ev["result"]["value"].as_str(),
        Some("abc"),
        "没 selector 时该输到当前焦点：{ev}"
    );
}

// ─────────────── 持久 profile（issue #223）───────────────
//
// ⚠️ 这一节是**补一个漏掉的判据**：issue #189 的 9 条测试全都只 `open` 一次，
//    所以「连续 open 两次」这条路径**从来没被走过** —— 而持久 profile
//    一上来就走那条路。

/// ⭐⭐ **核心判据**：持久 profile 下，连续 `open` 两次**不能炸**。
///
/// # 这条测的是什么
///
/// Chromium 的单例锁：同一个 `--user-data-dir` 只能有一个实例。
/// 已有实例占着时，新进程**并入旧的**、`--remote-debugging-port` 被忽略。
///
/// 所以：
///
/// | `action_open` 的顺序 | 第二次 open 会怎样 |
/// |---|---|
/// | **先开后关**（改之前） | 新进程并入旧实例 → 新端口没人监听 → `wait_cdp_ready` 等满 **15 秒** → 报「CDP 端口未就绪」（**跟真实原因无关的错**） |
/// | **先关后开**（改之后） | 旧实例先退、锁释放 → 新实例正常起 |
///
/// ⇒ 这条测试在「先开后关」的实现上会**挂满 15 秒然后失败**，
///    在「先关后开」的实现上秒过。**它是那个 bug 的回归闸门。**
#[tokio::test]
async fn persistent_profile_survives_reopen() {
    if !browser_tests_enabled() {
        return;
    }
    let _serial = browser_lock().lock().await;

    // 用临时目录模拟「持久 profile」（不碰真实的 ~/.legion/browser/）
    let profile = std::env::temp_dir().join(format!("legion-test-profile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&profile);

    let page_a = std::env::temp_dir().join(format!("legion-reopen-a-{}.html", std::process::id()));
    let page_b = std::env::temp_dir().join(format!("legion-reopen-b-{}.html", std::process::id()));
    std::fs::write(
        &page_a,
        "<html><head><title>page A</title></head><body>A</body></html>",
    )
    .unwrap();
    std::fs::write(
        &page_b,
        "<html><head><title>page B</title></head><body>B</body></html>",
    )
    .unwrap();

    let tool = LegionBrowserTool::new(Some(profile.clone()));

    // 第一次 open
    let r1 = tool
        .call(&args(
            serde_json::json!({ "action": "open", "url": page_a.display().to_string() }),
        ))
        .await;
    assert!(r1.is_ok(), "第一次 open 失败：{:?}", r1.err());

    // ⭐ 第二次 open —— 同一个 profile，这条就是以前没测到的那条路
    let started = std::time::Instant::now();
    let r2 = tool
        .call(&args(
            serde_json::json!({ "action": "open", "url": page_b.display().to_string() }),
        ))
        .await;
    let elapsed = started.elapsed();

    let _ = tool
        .call(&args(serde_json::json!({ "action": "close" })))
        .await;
    let _ = std::fs::remove_file(&page_a);
    let _ = std::fs::remove_file(&page_b);

    assert!(
        r2.is_ok(),
        "⚠️ 第二次 open 炸了（同一个 profile）—— 这是「先开后关」撞 Chromium 单例锁的症状。\n\
         真实原因是「旧实例占着 user-data-dir」，不是「CDP 端口坏了」。\n\
         耗时 {elapsed:?}（接近 15s 说明是 wait_cdp_ready 等满了）\n\
         错误：{:?}",
        r2.err()
    );
    // 先关后开应该是「旧窗口关闭 ~1s + 新窗口冷启 1~3s」，远小于 15s
    assert!(
        elapsed < std::time::Duration::from_secs(12),
        "第二次 open 花了 {elapsed:?} —— 接近 15s 说明撞了等待超时，不是正常路径"
    );

    // 第二次真的换到了 page B
    let title = eval_raw(&tool, "document.title").await;
    if let Ok(v) = title {
        assert_eq!(
            v["result"]["value"].as_str(),
            Some("page B"),
            "该换到 page B：{v}"
        );
    }

    let _ = std::fs::remove_dir_all(&profile);
}

/// ⭐ 持久 profile：`close` 之后**目录还在**（登录态留着）。
#[tokio::test]
async fn persistent_profile_is_not_deleted_on_close() {
    if !browser_tests_enabled() {
        return;
    }
    let _serial = browser_lock().lock().await;

    let profile = std::env::temp_dir().join(format!("legion-test-keep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&profile);

    let page = std::env::temp_dir().join(format!("legion-keep-{}.html", std::process::id()));
    std::fs::write(
        &page,
        "<html><head><title>keep</title></head><body>keep</body></html>",
    )
    .unwrap();

    let tool = LegionBrowserTool::new(Some(profile.clone()));
    let _ = tool
        .call(&args(
            serde_json::json!({ "action": "open", "url": page.display().to_string() }),
        ))
        .await;
    let _ = tool
        .call(&args(serde_json::json!({ "action": "close" })))
        .await;

    // 浏览器写 profile 是异步的，给它一点时间落盘
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let exists = profile.exists();
    let entries = std::fs::read_dir(&profile).map(|d| d.count()).unwrap_or(0);

    let _ = std::fs::remove_dir_all(&profile);
    let _ = std::fs::remove_file(&page);

    assert!(
        exists,
        "⚠️ 持久 profile 被删了 —— close 应该只删「临时」的（temp_profile=true）"
    );
    assert!(
        entries > 0,
        "profile 目录是空的 —— 说明它没真被浏览器用过（{profile:?}）"
    );
}

/// ⚠️ 反向：`None`（guest 模式）⇒ 临时目录，`close` 之后应该被删掉。
///
/// 这一条证明「持久 / 临时」的分支真的分开了，不是所有情况都留着。
#[tokio::test]
async fn guest_mode_still_uses_temp_profile() {
    if !browser_tests_enabled() {
        return;
    }
    let _serial = browser_lock().lock().await;

    let page = std::env::temp_dir().join(format!("legion-guest-{}.html", std::process::id()));
    std::fs::write(
        &page,
        "<html><head><title>guest</title></head><body>guest</body></html>",
    )
    .unwrap();

    let tool = LegionBrowserTool::new(None); // ← guest
    let r = tool
        .call(&args(
            serde_json::json!({ "action": "open", "url": page.display().to_string() }),
        ))
        .await;
    assert!(r.is_ok(), "guest 模式 open 失败：{:?}", r.err());

    // open 的返回里应该写清 persistent=false
    let v: serde_json::Value = serde_json::from_str(&r.unwrap()).unwrap();
    assert_eq!(
        v["persistent"], false,
        "guest 模式 persistent 该是 false：{v}"
    );
    assert!(v["profile"].is_null(), "guest 模式不该有 profile 路径：{v}");

    let _ = tool
        .call(&args(serde_json::json!({ "action": "close" })))
        .await;
    let _ = std::fs::remove_file(&page);
}

// ══════════════════════════════════════════════════════════
//  #无头默认（2026-11-10）
// ══════════════════════════════════════════════════════════
//
// 煊：「咱的 browser use 可不可以用 headless 启动……别每次挡着我。」
//
// 判据：**默认不打扰**。agent 调浏览器是干活，不是给人看。

/// ⭐⭐ **默认无头** —— 不传 `visible` 就是无头。
///
/// 这条是本次改动的主判据：`headless` 字段必须如实回流，
/// 否则 agent 会跟用户说「你看屏幕上」而屏幕上什么都没有。
#[tokio::test]
async fn open_默认无头() {
    let _serial = browser_lock().lock().await;
    if !browser_tests_enabled() {
        return;
    }

    let file = std::env::temp_dir().join(format!(
        "legion-browser-headless-default-{}.html",
        std::process::id()
    ));
    std::fs::write(&file, "<html><body><h1>hi</h1></body></html>").unwrap();

    let tool = LegionBrowserTool::new(None);
    let r = tool
        .call(&args(serde_json::json!({
            "action": "open",
            "url": file.display().to_string()
        })))
        .await;
    let _ = tool.call(r#"--{"action":"close"}"#).await;
    let _ = std::fs::remove_file(&file);

    let opened: serde_json::Value =
        serde_json::from_str(&r.expect("open 失败")).expect("open 应返回 JSON");

    assert_eq!(
        opened["headless"], true,
        "默认必须是 headless（不传 visible 时），实际：{opened}"
    );
}

/// ⚠️ **反向**：显式传 `visible: true` 才开真窗口。
///
/// 这条挡的是「把 visible 参数读反了」或「根本没读」——
/// 两种都会表现为「想让人看却看不到」。
#[tokio::test]
async fn open_visible_true_才有窗口() {
    let _serial = browser_lock().lock().await;
    if !browser_tests_enabled() {
        return;
    }

    let file = std::env::temp_dir().join(format!(
        "legion-browser-visible-{}.html",
        std::process::id()
    ));
    std::fs::write(&file, "<html><body><h1>看这里</h1></body></html>").unwrap();

    let tool = LegionBrowserTool::new(None);
    let r = tool
        .call(&args(serde_json::json!({
            "action": "open",
            "url": file.display().to_string(),
            "visible": true
        })))
        .await;
    let _ = tool.call(r#"--{"action":"close"}"#).await;
    let _ = std::fs::remove_file(&file);

    let opened: serde_json::Value =
        serde_json::from_str(&r.expect("open 失败")).expect("open 应返回 JSON");

    assert_eq!(
        opened["headless"], false,
        "visible:true 时必须是有头，实际：{opened}"
    );
}

/// ⚠️ **无头下截图仍然要能截到真内容**。
///
/// 这是 headless 改动最容易坏的地方：参数发出去了、CDP 通了，
/// 但截图空白 —— 而 `Page.captureScreenshot` 照样返回 data，
/// **不会报错**。不看图发现不了。
#[tokio::test]
async fn headless_下截图不是空白() {
    let _serial = browser_lock().lock().await;
    if !browser_tests_enabled() {
        return;
    }

    let file = std::env::temp_dir().join(format!(
        "legion-browser-headless-shot-{}.html",
        std::process::id()
    ));
    std::fs::write(
        &file,
        r#"<html><body style="margin:0;background:#fff">
             <h1 style="font-size:60px;color:#000">HEADLESS OK</h1>
           </body></html>"#,
    )
    .unwrap();
    let shot = std::env::temp_dir().join(format!(
        "legion-browser-headless-shot-{}.png",
        std::process::id()
    ));

    let tool = LegionBrowserTool::new(None);
    let open_r = tool
        .call(&args(serde_json::json!({
            "action": "open",
            "url": file.display().to_string()
        })))
        .await;
    let shot_r = tool
        .call(&args(serde_json::json!({
            "action": "screenshot",
            "path": shot.display().to_string()
        })))
        .await;
    let _ = tool.call(r#"--{"action":"close"}"#).await;
    let _ = std::fs::remove_file(&file);

    open_r.expect("open 失败");
    let detail: serde_json::Value =
        serde_json::from_str(&shot_r.expect("screenshot 失败")).expect("screenshot 应返回 JSON");

    // ⚠️ 不能只看「有文件」—— 空白页也能截出一个小 PNG。
    //    判据：尺寸够大 + 字节数像真的渲染过（纯白图压缩后极小）。
    let bytes = std::fs::metadata(&shot).map(|m| m.len()).unwrap_or(0);
    let _ = std::fs::remove_file(&shot);
    assert!(
        bytes > 3000,
        "无头截图太小（{bytes} 字节）—— 可能是空白页。detail：{detail}"
    );
    let _ = detail;
}

/// ⭐⭐ **决定性判据：直接问浏览器自己**。
///
/// 前面两条验的是「工具返回的 headless 字段」—— 但那是**我们自己写的**，
/// 可能跟事实不一致（比如参数没真发出去，字段照样报 true）。
///
/// 这条绕开自己人：让页面读 `navigator.userAgent`。
///
/// | 模式 | UA 里有什么 |
/// |---|---|
/// | headless | `HeadlessChrome/157.0.0.0` |
/// | 有头 | `Chrome/157.0.0.0`（没有 Headless 前缀）|
///
/// 这是浏览器自己说的，不是我们说的。
#[tokio::test]
async fn headless_是真的_headless_浏览器亲口说() {
    let _serial = browser_lock().lock().await;
    if !browser_tests_enabled() {
        return;
    }

    let file = std::env::temp_dir().join(format!("legion-browser-ua-{}.html", std::process::id()));
    std::fs::write(&file, "<html><body><h1>ua</h1></body></html>").unwrap();

    let tool = LegionBrowserTool::new(None);
    let open_r = tool
        .call(&args(serde_json::json!({
            "action": "open",
            "url": file.display().to_string()
        })))
        .await;
    let ua_r = tool
        .call(r#"{"action":"eval","expression":"navigator.userAgent"}"#)
        .await;
    let _ = tool.call(r#"{"action":"close"}"#).await;
    let _ = std::fs::remove_file(&file);

    open_r.expect("open 失败");
    let ua: serde_json::Value =
        serde_json::from_str(&ua_r.expect("eval 失败")).expect("eval 应返回 JSON");
    let ua = ua["result"]["value"].as_str().unwrap_or("").to_string();

    assert!(
        !ua.is_empty(),
        "拿不到 navigator.userAgent —— 这条测试失去判据，不能算通过"
    );
    assert!(
        ua.contains("HeadlessChrome"),
        "浏览器自报的 UA 里没有 HeadlessChrome ⇒ **它其实是有头的**，\
         说明 --headless=new 没真发出去。UA：{ua}"
    );
}
