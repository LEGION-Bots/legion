//! 手验：legion 进程里调 computer-use 的 **桌面** dispatch（不是 browser 那条）。
//!
//! 两段：
//!   1. 直接 `parse_request` + `dispatch_context` —— 看这台机器上哪些 action 通；
//!   2. 走 `LegionDesktopTool::call` —— 看执行体（归一 → dispatch → 信封）整条通。
//!
//! 只跑只读动作（doctor / displays / list_apps / get_state / list_windows / screenshot / tree）——
//! 不点不敲，不动用户的窗口。
//!
//! 跑法：`cargo run -p legion-ides --example desktop_probe`

use computer_use::{dispatch_context, parse_request};
use ides_core::tool::Tool;
use legion_ides::desktop_tool::LegionDesktopTool;

fn short(out: &str, n: usize) -> String {
    out.chars().take(n).collect()
}

#[tokio::main]
async fn main() {
    let requests = [
        r#"{"action":"doctor"}"#,
        r#"{"action":"displays"}"#,
        r#"{"action":"list_apps"}"#,
        r#"{"action":"get_state"}"#,
        r#"{"action":"list_windows"}"#,
        r#"{"action":"screenshot","max_width":0}"#,
        r#"{"action":"tree"}"#,
    ];
    for raw in requests {
        let value: serde_json::Value = serde_json::from_str(raw).expect("probe: valid json");
        match parse_request(value) {
            Ok(req) => {
                let resp = dispatch_context(req.action, &req.context);
                let out = serde_json::to_string(&resp.to_value()).unwrap_or_default();
                println!("=== 直调 {raw}\n{}\n", short(&out, 1500));
            }
            Err(e) => println!("=== 直调 {raw}\nparse error: {e:?}\n"),
        }
    }

    // 执行体整条：LegionDesktopTool::call（归一 → parse → dispatch → 信封）
    let tool = LegionDesktopTool::new(Some("probe"));
    match tool.call(r#"{"action":"get_state"}"#).await {
        Ok(out) => println!("=== tool get_state\n{}\n", short(&out, 1500)),
        Err(e) => println!("=== tool get_state\nERR: {e}\n"),
    }
    match tool.call(r#"{"action":"list_windows","all":null}"#).await {
        Ok(out) => println!("=== tool list_windows\n{}\n", short(&out, 800)),
        Err(e) => println!("=== tool list_windows\nERR: {e}\n"),
    }
    // 反向：不认识的 action 必须报错
    match tool.call(r#"{"action":"__nope__"}"#).await {
        Ok(out) => println!("=== tool __nope__ 竟然成功：{}\n", short(&out, 400)),
        Err(e) => println!(
            "=== tool __nope__\nERR（预期）: {}\n",
            short(&e.to_string(), 200)
        ),
    }
    // screenshot 的回流：落盘 + reflow 读回缩略图
    match tool
        .call(r#"{"action":"screenshot","max_width":200}"#)
        .await
    {
        Ok(out) => {
            let reflow = tool.reflow(r#"{"action":"screenshot"}"#, &out).await;
            println!(
                "=== tool screenshot\n{}\n=== reflow: {} 图\n",
                short(&out, 300),
                reflow.map(|r| r.images.len()).unwrap_or(0)
            );
        }
        Err(e) => println!("=== tool screenshot\nERR: {e}\n"),
    }
}
