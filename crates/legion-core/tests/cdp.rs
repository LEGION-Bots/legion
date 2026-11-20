//! CDP 客户端的测试。
//!
//! ⚠️ **真连浏览器**的测试依赖本机装了 Chromium 系浏览器 + 能起窗口，
//!    跑不了就跳过；纯失败路径（连死端口）不依赖浏览器，**永远跑**。
//!
//! 跳过用 `SKIP_BROWSER_TESTS=1` 显式控制（CI 里就设这个）——
//! 理由见 `legion-ides/tests/browser_tool.rs` 的 `browser_tests_enabled`。

use legion_core::browser::{self, cdp::CdpClient, BrowserError, BrowserResult, OpenOptions};

/// 这个环境能不能真跑浏览器测试（`SKIP_BROWSER_TESTS=1` 或本机没浏览器 ⇒ 跳过）。
///
/// ⚠️ `locate()` 成功 ≠ 能起窗口（容器里装了 chromium 但没 DISPLAY 就是这种）。
///    所以显式开关优先于探测，跟 `legion-ides` 那边同一个判据。
fn browser_tests_enabled() -> bool {
    // ⚠️ **设了就跳过**（`.is_ok()`），不是严格等于 "1" ——
    //    跟 `SKIP_SLOW_CONTRACT` 同一个语义。写成 `== Ok("1")` 的陷阱：
    //    有人写 `SKIP_BROWSER_TESTS=true` 时会被当成「没设」⇒ 容器里照跑
    //    ⇒ 9 条测试各卡 15 秒超时。**那是静默失效。**
    if std::env::var("SKIP_BROWSER_TESTS").is_ok() {
        eprintln!("⏭  跳过真浏览器测试（SKIP_BROWSER_TESTS=1）");
        return false;
    }
    browser::locate().is_ok()
}

/// 连一个没监听的端口 ⇒ 必须报错（不是挂住、不是静默）。
#[test]
fn connect_to_dead_port_errors_cleanly() {
    // 127.0.0.1:1 几乎确定没人监听（跟 local_server 测试同款理由）
    let r = CdpClient::connect("ws://127.0.0.1:1/devtools/page/dead");
    assert!(r.is_err(), "连死端口不该成功");
}

/// ⭐ 真起浏览器 → 连 page 的 ws → `Runtime.evaluate("1+1")` 拿 2。
/// 这一条覆盖整条链：定位 / 启动 / CDP 握手 / 发命令 / 跳过事件 / id 配对。
#[test]
fn eval_on_real_browser_returns_value() {
    if !browser_tests_enabled() {
        return;
    }
    // ⚠️ **跨进程**互斥（#697）：这个文件是同步测试，直接阻塞等。
    //    没有它的时候，`cargo test --workspace` 会和 `browser_tool` 同时抢
    //    `9333..9433`，实测 3 轮 2 轮红。
    let _xproc = legion_core::browser::test_lock::acquire_blocking();
    let spec = browser::locate().expect("browser_tests_enabled 说能跑，这里就不该失败");

    // 写一个临时 HTML（app 模式要真实文件；about:blank 会被 to_file_url 当本地路径）
    let file = std::env::temp_dir().join(format!("legion-cdp-test-{}.html", std::process::id()));
    std::fs::write(&file, "<html><body>cdp test</body></html>").expect("写临时 HTML 失败");

    let opened = browser::open_with(&spec, OpenOptions::app(&file)).expect("起浏览器失败");

    // 无论下面结果如何，都要 close + 删文件（否则留孤儿窗口）
    let eval = run_eval(&opened);

    opened.close();
    let _ = std::fs::remove_file(&file);

    let v = eval.expect("Runtime.evaluate 失败");
    assert_eq!(
        v["result"]["value"].as_i64(),
        Some(2),
        "1+1 应该等于 2，实际：{v}"
    );
}

/// 发一个不存在的 method ⇒ CDP 回 `{id, error}`，必须如实报出来（不吞成“成功”）。
#[test]
fn unknown_method_reports_cdp_error() {
    if !browser_tests_enabled() {
        return;
    }
    // ⚠️ 跨进程互斥，同 `eval_on_real_browser_returns_value`（#697）。
    let _xproc = legion_core::browser::test_lock::acquire_blocking();
    let spec = browser::locate().expect("browser_tests_enabled 说能跑，这里就不该失败");

    let file = std::env::temp_dir().join(format!("legion-cdp-test-{}.html", std::process::id()));
    std::fs::write(&file, "<html><body>cdp test</body></html>").expect("写临时 HTML 失败");

    let opened = browser::open_with(&spec, OpenOptions::app(&file)).expect("起浏览器失败");

    let r = (|| -> BrowserResult<()> {
        let page = opened
            .page()?
            .ok_or_else(|| BrowserError::Cdp("没有 page target".into()))?;
        let mut client = CdpClient::connect(&page.web_socket_debugger_url)?;
        client.call("Totally.MadeUpMethod", serde_json::json!({}))?;
        Ok(())
    })();

    opened.close();
    let _ = std::fs::remove_file(&file);

    match r {
        Err(BrowserError::Cdp(msg)) => {
            assert!(
                msg.contains("Totally.MadeUpMethod"),
                "错误信息要带方法名，实际：{msg}"
            );
        }
        other => panic!("未知 method 必须报错，实际：{other:?}"),
    }
}

fn run_eval(opened: &browser::OpenedBrowser) -> BrowserResult<serde_json::Value> {
    let page = opened
        .page()?
        .ok_or_else(|| BrowserError::Cdp("没有 page target".into()))?;
    let mut client = CdpClient::connect(&page.web_socket_debugger_url)?;
    client.call(
        "Runtime.evaluate",
        serde_json::json!({ "expression": "1 + 1", "returnByValue": true }),
    )
}
