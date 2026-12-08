//! Step2 真机判据：登录态/会话持久化（判据 #4「登录态落 data 不落 cache」）。
//!
//! 这是煊最在意的语义「登录态是资产、关 app 不关浏览器、切换不破坏」在
//! computer-use 地基上的程序化验证：
//!   1. 起本地 HTTP server 造真实 origin（localStorage 在 data: URL 上不可用）
//!   2. 持久 profile P：open → eval 写 localStorage 假装登录态 → 断言写入成功
//!   3. close（Quit purge:false，profile 保留）
//!   4. 同一 profile P 再 open → eval 读回 → 断言登录态还在
//!   5. 断言两轮 cdp_url 不同（确实是新会话）、profile 路径相同（同一资产）
//!   6. 关 server + 清理 profile（机器零残留）
//!
//! 判据要会红：若 close 把 profile 清了、或登录态没落盘，第 4 步读回必失败。
//!
//! 当前状态：**绿**（2026-12-08 亲验，连跑 3 次）。
//! 曾红过，根因与修复留档（别让后人当成时序问题去 sleep 绕过）：
//!   - 现象：写入成功、同会话读得到、两轮 origin 相同、profile 目录在，
//!     但跨会话读回 null；leveldb 000003.log 只有 30 bytes。
//!   - 根因：legion-computer-use 的 `supervise::stop()` 用 taskkill /F 强杀、
//!     不走 CDP 优雅退出，Chromium 的 localStorage(leveldb) 停在内存没 flush。
//!   - 修复：computer-use commit 9f3b376，stop() 强杀前先发 CDP Browser.close，
//!     有界等退出、超时再强杀兜底。修后本判据转绿。
//!
//! 跑法：`cargo run -p legion-ides --example browser_ex_persist`

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use ides_core::tool::Tool;
use legion_ides::browser_tool_ex::LegionBrowserToolEx;

const BODY: &[u8] = b"<html><body>origin</body></html>";

/// 最小 HTTP server，绑 127.0.0.1:0（系统分配端口），用真实 origin serve 一个空页。
/// 浏览器会发多个请求（页面 + favicon），循环 accept 直到 listener 被 drop。
fn spawn_origin_server() -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind origin server");
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut sock) = stream else { break };
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf); // 读到请求头即可，不够精确也无妨——我们只认 origin
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                BODY.len()
            );
            let _ = sock.write_all(head.as_bytes());
            let _ = sock.write_all(BODY);
        }
    });
    (format!("http://127.0.0.1:{port}"), handle)
}

fn arg(action: &str, extra: serde_json::Value) -> String {
    let mut v = serde_json::json!({ "action": action });
    if let (Some(obj), Some(extra)) = (v.as_object_mut(), extra.as_object()) {
        for (k, val) in extra {
            obj.insert(k.clone(), val.clone());
        }
    }
    v.to_string()
}

/// 从 eval 返回信封里取 result 字符串。computer-use 的 Eval 返回 `{"result": ...}`。
/// open 返回时 launch 只保证 CDP endpoint 起来，不等页面导航完成（launch.rs 实测）。
/// readyState=complete 在 about:blank 也成立、会误判；必须等 href 真到我们的 origin，
/// 否则 localStorage 会写进 about:blank 的临时 origin（关会话即丢）。
async fn wait_ready(tool: &LegionBrowserToolEx, expected_origin: &str) {
    for _ in 0..40 {
        let probe = tool
            .call(&arg(
                "eval",
                serde_json::json!({ "expression": "location.href" }),
            ))
            .await;
        if let Ok(raw) = probe {
            if raw.contains(expected_origin) {
                return;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
    panic!("页面 6 秒内没导航到 {expected_origin}");
}

async fn href(tool: &LegionBrowserToolEx) -> String {
    tool.call(&arg(
        "eval",
        serde_json::json!({ "expression": "location.href" }),
    ))
    .await
    .map(|r| eval_result(&r))
    .unwrap_or_else(|e| format!("<eval err: {e}>"))
}

fn eval_result(raw: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(raw).expect("eval 返回必须是 JSON");
    v.get("result")
        .map(|r| match r {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .unwrap_or_default()
}

fn main() {
    let root = tempfile::Builder::new()
        .prefix("legion-browser-ex-persist-")
        .tempdir()
        .expect("persist: create temp profiles_root");
    let profile: PathBuf = root.path().join("agent-p");
    let (origin, server) = spawn_origin_server();
    println!("[persist] origin: {origin}");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("persist: build tokio runtime");

    rt.block_on(async {
        let tool = LegionBrowserToolEx::new(Some(profile.clone()), Some(root.path().to_path_buf()));

        // 1) open + 写登录态
        let open1 = tool
            .call(&arg("open", serde_json::json!({ "url": origin })))
            .await
            .expect("第一次 open");
        println!("[persist] open#1: {open1}");
        assert!(
            open1.contains("\"opened\": true"),
            "第一次 open 没成功：{open1}"
        );
        wait_ready(&tool, &origin).await;
        println!("[persist] 写入前 href: {}", href(&tool).await);
        let v1: serde_json::Value = serde_json::from_str(&open1).unwrap();
        let cdp1 = v1["cdp_url"]
            .as_str()
            .expect("open 返回 cdp_url")
            .to_string();
        let prof1 = v1["profile"]
            .as_str()
            .expect("open 返回 profile")
            .to_string();

        let key = "__legion_login_probe__";
        let token = "TOKEN_SURVIVES_CLOSE_42";
        let wrote = tool
            .call(&arg(
                "eval",
                serde_json::json!({
                    "expression": format!("localStorage.setItem('{key}','{token}'); 'WROTE'")
                }),
            ))
            .await
            .expect("写 localStorage");
        println!("[persist] write: {wrote}");
        assert_eq!(eval_result(&wrote), "WROTE", "登录态没写进去：{wrote}");

        // 同会话内立刻读：证明 write 不是假绿，把红点锁定在「跨会话」这一件事上。
        let same_session = tool
            .call(&arg(
                "eval",
                serde_json::json!({ "expression": format!("localStorage.getItem('{key}')") }),
            ))
            .await
            .expect("同会话读");
        println!("[persist] 同会话读: {same_session}");
        assert_eq!(
            eval_result(&same_session),
            token,
            "同会话都读不到——localStorage 在此 headless origin 下根本不工作：{same_session}"
        );

        // 2) close（Quit purge:false，profile 保留）
        let closed = tool
            .call(&arg("close", serde_json::Value::Null))
            .await
            .expect("close");
        println!("[persist] close: {closed}");
        assert!(
            closed.contains("\"closed\": true"),
            "close 没成功：{closed}"
        );

        // 诊断：close 后 profile 目录还在吗？Local Storage 文件在吗？

        // 3) 同一 profile 再 open
        let open2 = tool
            .call(&arg("open", serde_json::json!({ "url": origin })))
            .await
            .expect("第二次 open");
        println!("[persist] open#2: {open2}");
        assert!(
            open2.contains("\"opened\": true"),
            "第二次 open 没成功：{open2}"
        );
        wait_ready(&tool, &origin).await;
        println!("[persist] 读回前 href: {}", href(&tool).await);
        let v2: serde_json::Value = serde_json::from_str(&open2).unwrap();
        let cdp2 = v2["cdp_url"]
            .as_str()
            .expect("open 返回 cdp_url")
            .to_string();
        let prof2 = v2["profile"]
            .as_str()
            .expect("open 返回 profile")
            .to_string();
        assert_ne!(cdp1, cdp2, "两轮 cdp_url 相同——不是新会话，判据失效");
        assert_eq!(prof1, prof2, "两轮 profile 不同——不是同一份登录态资产");

        // 4) 读回登录态——核心判据
        let read = tool
            .call(&arg(
                "eval",
                serde_json::json!({ "expression": format!("localStorage.getItem('{key}')") }),
            ))
            .await
            .expect("读回 localStorage");
        println!("[persist] read back: {read}");
        assert_eq!(
            eval_result(&read),
            token,
            "登录态丢了（profile 被清或落到了 cache 侧）：{read}"
        );

        let _ = tool.call(&arg("close", serde_json::Value::Null)).await;
    });

    drop(rt);
    // server 线程随进程退出；主线程不 join（listener drop 后 accept 循环自然结束）。
    drop(server);
    if let Err(e) = std::fs::remove_dir_all(root.path()) {
        eprintln!("[persist] WARN 删 profile 失败: {e:?}");
        std::thread::sleep(std::time::Duration::from_millis(500));
        std::fs::remove_dir_all(root.path()).expect("persist: 二次删仍失败 —— 手工清残留");
    }
    println!("[persist] DONE — 登录态跨 close/open 存活、profile 同源、会话轮换、机器零残留");
}
