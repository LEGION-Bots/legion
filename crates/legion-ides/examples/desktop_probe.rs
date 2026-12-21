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

    // #1683：include_screenshot 的动作回执图（state.screenshot）→ reflow 同一回合回流。
    // screenshot 是 PostKind::Screenshot（会挂 state），拿它的真回执看两件事：
    //   ① 归一补的 state_diff 触发器真让上游挂上了图；② 非 screenshot 动作的 reflow 分支能读它。
    match tool
        .call(r#"{"action":"screenshot","max_width":200,"include_screenshot":true}"#)
        .await
    {
        Ok(out) => {
            let v: serde_json::Value = serde_json::from_str(&out).unwrap_or_default();
            println!(
                "=== tool screenshot + include_screenshot\nstate.screenshot.path = {:?}\nstate.diff = {}\n",
                v.pointer("/state/screenshot/path"),
                v.pointer("/state/diff").cloned().unwrap_or_default()
            );
            // 拿真回执喂一次「click(include_screenshot)」形状的 reflow —— 走新分支。
            let reflow = tool
                .reflow(
                    r#"{"action":"click","x":1,"y":1,"include_screenshot":true}"#,
                    &out,
                )
                .await;
            println!(
                "=== reflow(click 形状, 真回执): {} 图 | {}\n",
                reflow.as_ref().map(|r| r.images.len()).unwrap_or(0),
                reflow.as_ref().map(|r| r.text.as_str()).unwrap_or("None")
            );
        }
        Err(e) => println!("=== tool screenshot + include_screenshot\nERR: {e}\n"),
    }
    // 只读动作带 include_screenshot：上游不挂 state（PostKind::ReadOnly）⇒ 回执里要有一句人话。
    match tool
        .call(r#"{"action":"get_state","include_screenshot":true}"#)
        .await
    {
        Ok(out) => {
            let v: serde_json::Value = serde_json::from_str(&out).unwrap_or_default();
            println!(
                "=== tool get_state + include_screenshot\nstate 在吗: {} | warnings = {}\n",
                v.get("state").is_some(),
                v.get("warnings").cloned().unwrap_or_default()
            );
        }
        Err(e) => println!("=== tool get_state + include_screenshot\nERR: {e}\n"),
    }
    // 真·非 screenshot 的写动作：`move` 到**当前光标位**（等于没动鼠标）。
    // 这是 #1683 的正主：include_screenshot 的 mutating 动作 ⇒ state.screenshot 挂图 ⇒
    // reflow 走「从 output 读图」那条分支（不是 last_shot），且 last_shot 仍是空的。
    let cursor = tool
        .call(r#"{"action":"get_state"}"#)
        .await
        .ok()
        .and_then(|out| serde_json::from_str::<serde_json::Value>(&out).ok())
        .and_then(|v| v.pointer("/cursor").cloned())
        .unwrap_or_else(|| serde_json::json!({"x": 0, "y": 0}));
    let move_args = format!(
        r#"{{"action":"move","x":{},"y":{},"include_screenshot":true}}"#,
        cursor["x"], cursor["y"]
    );
    // 前面几次真 screenshot 已经把 last_shot 填了 —— 先把它抽干，后面那条「screenshot 形状应是 None」
    // 才是真的测「move 的 reflow 没往 last_shot 写东西」。
    let _ = tool.reflow(r#"{"action":"screenshot"}"#, "").await;
    println!(
        "=== move 前 last_shot 抽干，reflow(screenshot) 再查应 None: {}\n",
        tool.reflow(r#"{"action":"screenshot"}"#, "")
            .await
            .is_none()
    );
    match tool.call(&move_args).await {
        Ok(out) => {
            let v: serde_json::Value = serde_json::from_str(&out).unwrap_or_default();
            println!(
                "=== tool move(当前光标位) + include_screenshot\nstate.screenshot.path = {:?}\nstate.diff = {}\nwarnings = {}\n",
                v.pointer("/state/screenshot/path"),
                v.pointer("/state/diff").cloned().unwrap_or_default(),
                v.get("warnings").cloned().unwrap_or_default()
            );
            let reflow = tool.reflow(&move_args, &out).await;
            println!(
                "=== reflow(move, 真回执): {} 图 | {}\n",
                reflow.as_ref().map(|r| r.images.len()).unwrap_or(0),
                reflow.as_ref().map(|r| r.text.as_str()).unwrap_or("None")
            );
            // reflow 之后 last_shot 仍是空的 ⇒ 没有串到 screenshot 那条私账。
            let after = tool.reflow(r#"{"action":"screenshot"}"#, &out).await;
            println!(
                "=== reflow(screenshot 形状, 同一回执) 应为 None: {}\n",
                after.is_none()
            );
        }
        Err(e) => println!("=== tool move + include_screenshot\nERR: {e}\n"),
    }
}
