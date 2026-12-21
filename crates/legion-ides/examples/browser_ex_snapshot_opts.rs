//! #1638 真机探针：snapshot 的三个开关（`interactive_only` / `max_nodes` / `diff`）
//! 真透到 computer-use 的 `BrowserCommand::Snapshot`，上游行为随之改变。
//!
//! 判据（每条都双向核 —— 「不给」与「给」要有差）：
//!   1. `diff:true` 且**没有基线** ⇒ 返回 `diff:false` + 全量树（上游诚实标没 diff）
//!   2. 默认 snapshot：静态文本在树里（STATIC_TEXT_MARK 命中）、`truncated:false`
//!   3. `interactive_only:true`：静态文本被滤掉、按钮仍在、node_count 变小
//!   4. `max_nodes:3`：node_count ≤ 3 且 `truncated:true`
//!   5. 有基线后 eval 改 DOM，再 `diff:true` ⇒ `diff:true`、text 只含变化
//!      （含 OUT_B、不含 STATIC_TEXT_MARK）
//!   6. `max_nodes:0` ⇒ 工具明确报错（不静默回落到上游 400）
//!
//! 跑法：`cargo run -p legion-ides --example browser_ex_snapshot_opts`

use std::path::PathBuf;

use ides_core::tool::Tool;
use legion_ides::browser_tool_ex::LegionBrowserToolEx;
use serde_json::Value;

const PAGE: &str = r#"<!doctype html>
<html><head><title>snapshot opts probe</title></head>
<body>
  <h1>标题一</h1>
  <p>STATIC_TEXT_MARK 这是一段静态说明文字，用来验证 interactive_only 会不会把它滤掉。</p>
  <p>另一段静态文字，也不该出现在 interactive_only 里。</p>
  <a href="https://example.com/">链接甲</a>
  <button>按钮甲</button>
  <button>按钮乙</button>
  <input aria-label="搜索框">
  <div id="out">OUT_A</div>
  <ul><li>条目一</li><li>条目二</li><li>条目三</li><li>条目四</li><li>条目五</li></ul>
</body></html>
"#;

fn arg(action: &str, extra: Value) -> String {
    let mut v = serde_json::json!({ "action": action });
    if let (Some(obj), Some(extra)) = (v.as_object_mut(), extra.as_object()) {
        for (k, val) in extra {
            obj.insert(k.clone(), val.clone());
        }
    }
    v.to_string()
}

fn parse(out: &str, what: &str) -> Value {
    serde_json::from_str(out).unwrap_or_else(|e| panic!("{what} 不是 JSON：{e}\n{out}"))
}

fn text_of(v: &Value) -> &str {
    v["text"].as_str().unwrap_or("")
}

fn main() {
    let root = tempfile::Builder::new()
        .prefix("legion-browser-ex-snapshot-opts-")
        .tempdir()
        .expect("probe: create temp dir");
    let profile: PathBuf = root.path().join("agent");
    let page_path = root.path().join("page.html");
    std::fs::write(&page_path, PAGE).expect("probe: write page.html");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("probe: build tokio runtime");

    rt.block_on(async {
        let tool = LegionBrowserToolEx::new(Some(profile.clone()), Some(root.path().to_path_buf()));
        let opened = tool
            .call(&arg(
                "open",
                serde_json::json!({ "url": page_path.to_string_lossy() }),
            ))
            .await
            .expect("open");
        assert!(
            opened.contains("\"opened\": true"),
            "open 没开成：{opened}"
        );

        // 1) diff:true 但还没有任何基线 ⇒ 上游给全量、返回 diff:false（不假装有 delta）。
        let no_base = parse(
            &tool
                .call(&arg("snapshot", serde_json::json!({ "diff": true })))
                .await
                .expect("diff 无基线 snapshot"),
            "diff 无基线 snapshot",
        );
        println!(
            "[probe] diff 无基线: diff={} node_count={}",
            no_base["diff"], no_base["node_count"]
        );
        assert_eq!(no_base["diff"], false, "没基线时 diff 该是 false");
        assert!(
            text_of(&no_base).contains("STATIC_TEXT_MARK"),
            "没基线时该给全量（含静态文本）：{}",
            text_of(&no_base)
        );

        // 2) 默认 snapshot —— 既有行为不变：整棵树、不截断。
        let full = parse(
            &tool
                .call(&arg("snapshot", Value::Null))
                .await
                .expect("默认 snapshot"),
            "默认 snapshot",
        );
        println!(
            "[probe] 默认: node_count={} truncated={} diff={}",
            full["node_count"], full["truncated"], full["diff"]
        );
        assert_eq!(full["diff"], false, "默认不带 diff 该是 false");
        assert_eq!(full["truncated"], false, "小页面默认不该截断");
        assert!(
            text_of(&full).contains("STATIC_TEXT_MARK"),
            "默认 snapshot 里没有静态文本：{}",
            text_of(&full)
        );

        // 3) interactive_only:true —— 静态文本被滤掉、控件还在、节点数变小。
        let inter = parse(
            &tool
                .call(
                    &arg("snapshot", serde_json::json!({ "interactive_only": true })),
                )
                .await
                .expect("interactive_only snapshot"),
            "interactive_only snapshot",
        );
        println!(
            "[probe] interactive_only: node_count={} truncated={}",
            inter["node_count"], inter["truncated"]
        );
        assert!(
            !text_of(&inter).contains("STATIC_TEXT_MARK"),
            "interactive_only 没滤掉静态文本：{}",
            text_of(&inter)
        );
        assert!(
            text_of(&inter).contains("按钮甲"),
            "interactive_only 把按钮也滤没了：{}",
            text_of(&inter)
        );
        assert!(
            inter["node_count"].as_u64().unwrap_or(u64::MAX)
                < full["node_count"].as_u64().unwrap_or(0),
            "interactive_only 节点数没变小：{} vs {}",
            inter["node_count"],
            full["node_count"]
        );

        // 4) max_nodes:3 —— 就渲染 3 个，且老实标 truncated。
        let tiny = parse(
            &tool
                .call(&arg("snapshot", serde_json::json!({ "max_nodes": 3 })))
                .await
                .expect("max_nodes:3 snapshot"),
            "max_nodes:3 snapshot",
        );
        println!(
            "[probe] max_nodes:3: node_count={} truncated={}",
            tiny["node_count"], tiny["truncated"]
        );
        assert!(
            tiny["node_count"].as_u64().unwrap_or(u64::MAX) <= 3,
            "max_nodes:3 没限住：{}",
            tiny["node_count"]
        );
        assert_eq!(tiny["truncated"], true, "max_nodes:3 该标 truncated");

        // 5) 有基线 + 页面真变了 ⇒ diff:true 给 delta。
        //    上一步的 3 节点快照已经覆盖了基线 —— 先重拍一张全量把它刷回去。
        let _ = tool
            .call(&arg("snapshot", Value::Null))
            .await
            .expect("重拍基线 snapshot");
        let mutated = tool
            .call(&arg(
                "eval",
                serde_json::json!({ "expression": "document.getElementById('out').textContent='OUT_B'" }),
            ))
            .await
            .expect("eval 改 DOM");
        println!("[probe] eval 改 DOM: {mutated}");
        let delta = parse(
            &tool
                .call(&arg("snapshot", serde_json::json!({ "diff": true })))
                .await
                .expect("diff 有基线 snapshot"),
            "diff 有基线 snapshot",
        );
        println!(
            "[probe] diff 有基线: diff={} text_len={}",
            delta["diff"],
            text_of(&delta).len()
        );
        assert_eq!(delta["diff"], true, "有基线时 diff 该是 true");
        assert!(
            text_of(&delta).contains("OUT_B"),
            "delta 里没有发生的变化（OUT_B）：{}",
            text_of(&delta)
        );
        assert!(
            !text_of(&delta).contains("STATIC_TEXT_MARK"),
            "delta 该只含变化，却把没变的静态文本也吐出来了：{}",
            text_of(&delta)
        );
        assert!(
            text_of(&delta).len() < text_of(&full).len(),
            "delta 不比全量短，diff 没起作用：{} vs {}",
            text_of(&delta).len(),
            text_of(&full).len()
        );

        // 6) max_nodes:0 —— 明确报错，不静默回落到上游 400。
        let bad = tool
            .call(&arg("snapshot", serde_json::json!({ "max_nodes": 0 })))
            .await;
        match bad {
            Ok(out) => panic!("max_nodes:0 该报错却成功：{out}"),
            Err(e) => {
                println!("[probe] max_nodes:0 报错: {e}");
                assert!(e.to_string().contains("max_nodes"), "报错没说清是 max_nodes：{e}");
            }
        }

        let closed = tool
            .call(&arg("close", Value::Null))
            .await
            .expect("close");
        println!("[probe] close: {closed}");
    });

    drop(rt);
    if let Err(e) = std::fs::remove_dir_all(root.path()) {
        eprintln!("[probe] WARN 删 profile 失败（句柄未释放）: {e:?}");
        std::thread::sleep(std::time::Duration::from_millis(500));
        std::fs::remove_dir_all(root.path()).expect("probe: 二次删仍失败 —— 手工清残留");
    }
    println!("[probe] DONE — 三个开关真透到上游（无基线/默认/interactive_only/max_nodes/diff/非法值都验过）");
}
