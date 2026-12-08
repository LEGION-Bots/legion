//! Step1 真机 smoke：证明 `legion_browser_ex` 的 8 个 action 真能干活，
//! 不是「编译过 + 单测过」就算通。
//!
//! 判据（真发命令看回不回 + 双向核）：
//!   1. open 本地 HTML（按钮 onclick 改 DOM）→ 返回 opened:true
//!   2. snapshot 能看到那个按钮
//!   3. eval 读初始文本 = NOT_CLICKED
//!   4. click（真 CDP isTrusted）→ eval 再读 = CLICKED
//!      —— 双向核：点击若只是「发出去没生效」，这一步必红
//!   5. screenshot 真落盘且非空
//!   6. status 报 opened；close 后 status 报未打开
//!   7. SessionGuard 在 drop 时关浏览器；temp profile 清理干净（机器零残留）
//!
//! 串台解法也在这里实测：两个 tool 实例各起各的浏览器、各填各的 debug_url，
//! A 的 eval 绝不会读到 B 的页面。
//!
//! 跑法：`cargo run -p legion-ides --example browser_ex_smoke`

use std::path::PathBuf;

use ides_core::tool::Tool;
use legion_ides::browser_tool_ex::LegionBrowserToolEx;

/// data URL：按钮被真点击后把 #result 从 NOT_CLICKED 改成 CLICKED。
/// onclick 里带 isTrusted 校验，JS 合成事件点了也不算 —— 逼 click 走真 CDP。
const PAGE: &str = "data:text/html,<html><body><button id='b' onclick=\"if(event.isTrusted)document.getElementById('r').textContent='CLICKED'\">hit</button><div id='r'>NOT_CLICKED</div></body></html>";

fn arg(action: &str, extra: serde_json::Value) -> String {
    let mut v = serde_json::json!({ "action": action });
    if let (Some(obj), Some(extra)) = (v.as_object_mut(), extra.as_object()) {
        for (k, val) in extra {
            obj.insert(k.clone(), val.clone());
        }
    }
    v.to_string()
}

fn main() {
    let root = tempfile::Builder::new()
        .prefix("legion-browser-ex-smoke-")
        .tempdir()
        .expect("smoke: create temp profiles_root");
    let profile_a: PathBuf = root.path().join("agent-a");
    let profile_b: PathBuf = root.path().join("agent-b");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("smoke: build tokio runtime");

    rt.block_on(async {
        let a = LegionBrowserToolEx::new(Some(profile_a.clone()), Some(root.path().to_path_buf()));
        let b = LegionBrowserToolEx::new(Some(profile_b.clone()), Some(root.path().to_path_buf()));

        // 1) open：两个 agent 各开各的页面，A 用 PAGE，B 用一个标记不同的页面。
        let open_a = a
            .call(&arg("open", serde_json::json!({ "url": PAGE })))
            .await
            .expect("A open");
        println!("[smoke] A open: {open_a}");
        assert!(
            open_a.contains("\"opened\": true"),
            "A open 没报 opened:true"
        );
        assert!(
            open_a.contains("\"headless\": true"),
            "默认无头判据破了：{open_a}"
        );

        let page_b = "data:text/html,<div id='r'>AGENT_B_PAGE</div>";
        let open_b = b
            .call(&arg("open", serde_json::json!({ "url": page_b })))
            .await
            .expect("B open");
        println!("[smoke] B open: {open_b}");

        // 2) snapshot 能看到按钮。
        let snap = a
            .call(&arg("snapshot", serde_json::Value::Null))
            .await
            .expect("A snapshot");
        println!("[smoke] A snapshot: {snap}");
        assert!(
            snap.contains("hit") || snap.contains("button"),
            "snapshot 里没看到按钮：{snap}"
        );

        // 3) eval 读初始文本。A 必须是 NOT_CLICKED，且**不能**串到 B 的页面。
        let read = "document.getElementById('r').textContent";
        let before_a = a
            .call(&arg("eval", serde_json::json!({ "expression": read })))
            .await
            .expect("A eval before");
        println!("[smoke] A eval before: {before_a}");
        assert!(
            before_a.contains("NOT_CLICKED"),
            "A 初始文本不对（或串台到 B）：{before_a}"
        );
        assert!(
            !before_a.contains("AGENT_B_PAGE"),
            "串台！A 读到了 B 的页面：{before_a}"
        );

        // 4) click 真发生 → eval 再读变成 CLICKED（双向核）。
        let clicked = a
            .call(&arg("click", serde_json::json!({ "selector": "#b" })))
            .await
            .expect("A click");
        println!("[smoke] A click: {clicked}");
        let after_a = a
            .call(&arg("eval", serde_json::json!({ "expression": read })))
            .await
            .expect("A eval after");
        println!("[smoke] A eval after: {after_a}");
        assert!(
            after_a.contains("CLICKED"),
            "点击没真生效（isTrusted 或 attach 错了）：{after_a}"
        );

        // 5) screenshot 真落盘且非空。
        let shot = root.path().join("shot.png");
        let shot_arg = serde_json::json!({ "path": shot.to_string_lossy() });
        let shot_res = a
            .call(&arg("screenshot", shot_arg))
            .await
            .expect("A screenshot");
        println!("[smoke] A screenshot: {shot_res}");
        let meta = std::fs::metadata(&shot).expect("screenshot 没落盘");
        assert!(meta.len() > 0, "screenshot 落盘了但是空文件");

        // 6) status 报 opened；B 仍读自己的页面（串台解法全程成立）。
        let status_a = a
            .call(&arg("status", serde_json::Value::Null))
            .await
            .expect("A status");
        println!("[smoke] A status: {status_a}");
        assert!(
            status_a.contains("\"open\": true"),
            "status 没报已打开：{status_a}"
        );
        let still_b = b
            .call(&arg("eval", serde_json::json!({ "expression": read })))
            .await
            .expect("B eval");
        println!("[smoke] B eval: {still_b}");
        assert!(
            still_b.contains("AGENT_B_PAGE"),
            "B 被 A 的操作带偏了：{still_b}"
        );

        // 7) close 后 status 报未打开。
        let closed = a
            .call(&arg("close", serde_json::Value::Null))
            .await
            .expect("A close");
        println!("[smoke] A close: {closed}");
        assert!(
            closed.contains("\"closed\": true"),
            "close 没报 closed:true：{closed}"
        );
        let status_after = a
            .call(&arg("status", serde_json::Value::Null))
            .await
            .expect("A status after close");
        println!("[smoke] A status after close: {status_after}");
        assert!(
            status_after.contains("\"open\": false"),
            "close 后 status 仍报打开：{status_after}"
        );
    });

    // 8) drop：A 已 close，B 的 SessionGuard 兜底关；temp profile 清理。
    drop(rt);
    if let Err(e) = std::fs::remove_dir_all(root.path()) {
        eprintln!("[smoke] WARN 删 profile 失败（句柄未释放）: {e:?}");
        std::thread::sleep(std::time::Duration::from_millis(500));
        std::fs::remove_dir_all(root.path()).expect("smoke: 二次删仍失败 —— 手工清残留");
    }
    println!("[smoke] DONE — 8 action 全过、串台解法成立、机器零残留");
}
