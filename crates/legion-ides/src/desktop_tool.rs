//! `legion_desktop` 的执行体 —— agent 驱动本机真实桌面（computer-use 桌面地基）。
//!
//! # 形状
//!
//! 跟 `browser_tool_ex` 完全同构（同一条 computer-use 地基、同一个 platform tool 体系）：
//! 本层只做三件事：**收参数 → 交给 `computer_use::parse_request` + `dispatch_context` → 包返回**。
//! 动作语义、坐标换算、UIA/AX、tier 选择、policy、审计日志**全在 computer-use 里**，这里不重写。
//!
//! # ⚠️ session 必须绑 agent（cache 命名空间）
//!
//! computer-use 的树快照 / element 序号 / 截图 map 都挂在 `session` 这个 cache 命名空间下，
//! 而它的默认值是**进程 id** —— legion 里所有 agent 在同一个进程里，默认值 ⇒ 多个 agent
//! 共用一份 tree baseline，element 序号会串台（A 的 tree 编号拿去点 B 的窗口）。
//! ⇒ 构造时绑死 `legion-<agent>`，并**覆盖**调用方传的 session（不给 agent 改）。
//!
//! # ⚠️ 同步 dispatch 必须进 spawn_blocking
//!
//! `dispatch_context` 是阻塞的（UIA 调用带 2s 超时、截图等 5s）。在 tokio worker 上直接跑
//! 会卡住运行时 —— 跟 `browser_tool_ex` 一样一律 `spawn_blocking`。
//!
//! # ⚠️ Windows 上「动」会抢前台
//!
//! Windows 没有 event tier（`caps.event=false`）⇒ 坐标点击 / 打字 / 按键的 auto 计划是
//! `activate`（`SetForegroundWindow` + enigo）。「不抢焦点」的只有 UIA 那几条（press /
//! set_value / focus / scroll_to）。调用方要绝对不抢，就传 `require_background: true`。
//! 这是 computer-use 自己的语义，本层不私自改默认值。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use async_trait::async_trait;
use computer_use::{dispatch_context, parse_request};
use ides_core::tool::{Reflow, Tool, ToolSpec};
use legion_core::vision::{clamp_max_side, encode_image};

/// `legion_desktop` 的执行体。一个 agent 一个实例（构造时绑 session）。
pub struct LegionDesktopTool {
    /// computer-use cache 命名空间：`legion-<agent>`（无身份时 `legion`）。
    session: String,
    /// 最近一次 screenshot 落盘的路径 —— reflow 把它读回来给模型看。
    last_shot: Arc<Mutex<Option<PathBuf>>>,
}

impl LegionDesktopTool {
    pub fn new(agent_id: Option<&str>) -> Self {
        let session = match agent_id {
            Some(id) => format!("legion-{id}"),
            None => "legion".to_string(),
        };
        Self {
            session,
            last_shot: Arc::new(Mutex::new(None)),
        }
    }

    pub fn session(&self) -> &str {
        &self.session
    }
}

#[async_trait]
impl Tool for LegionDesktopTool {
    fn spec(&self) -> ToolSpec {
        crate::tools::platform_spec(legion_core::domain::desktop_tools::NAME)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = normalize_args(arguments, &self.session)?;

        let last_shot = Arc::clone(&self.last_shot);
        tokio::task::spawn_blocking(move || dispatch(&args, &last_shot))
            .await
            .context("桌面任务挂了")?
    }

    async fn reflow(&self, arguments: &str, _output: &str) -> Option<Reflow> {
        let args: serde_json::Value = serde_json::from_str(arguments).ok()?;
        if args.get("action").and_then(|v| v.as_str()) != Some("screenshot") {
            return None;
        }
        let path = {
            let mut guard = self.last_shot.lock().ok()?;
            guard.take()?
        };
        let img = encode_image(&path, clamp_max_side(None)).ok()?;
        Some(Reflow {
            text: "这是你刚才 screenshot 截的屏幕图（落盘的是原图，这张是缩放过的缩略图）。如果看不到，说明主模型不支持图像理解，不要猜内容。".to_string(),
            images: vec![img.data_url],
        })
    }
}

/// 把模型给的一次工具参数归一成 computer-use 的请求 JSON。
///
/// 纯粹的，不碰桌面 —— 单独抽出来为了能单测：
/// - 必须是 JSON 对象 + 有字符串 action；
/// - **null 值的字段直接删**：computer-use 的 `Action` 带 `deny_unknown_fields`，
///   模型惯于把没用到的可选字段写成 null，不删会直接 `invalid_arguments`；
/// - **`session` 一律覆盖**成构造时绑的 `legion-<agent>`（不给调用方改）。
fn normalize_args(arguments: &str, session: &str) -> Result<serde_json::Value> {
    let mut args: serde_json::Value = serde_json::from_str(arguments)
        .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))?;
    let Some(object) = args.as_object_mut() else {
        return Err(anyhow::anyhow!("参数必须是 JSON 对象（收到：{arguments}）"));
    };
    if object.get("action").and_then(|v| v.as_str()).is_none() {
        return Err(anyhow::anyhow!(
            "缺少 action（见 input_schema 的 action.enum）"
        ));
    }
    object.retain(|_, v| !v.is_null());
    // drag 的 path：模型爱写成 `[[x,y],…]`，而 computer-use 的 Point 是 `{x,y}` 对象 ——
    // 二维数组原样塞进去会报 `path x is not an integer: "[[4100"`（真机实测）。
    // 这里把 `[[x,y],…]` 压平成上游自己的 `x,y,x,y` 字符串；`x,y,x,y` 字符串与
    // `[{"x":…,"y":…},…]` 原样放行（上游原生能 parse）。
    if object.get("action").and_then(|v| v.as_str()) == Some("drag") {
        if let Some(flat) = object.get("path").and_then(flatten_pair_array) {
            object.insert("path".to_string(), serde_json::Value::String(flat));
        }
    }
    object.insert(
        "session".to_string(),
        serde_json::Value::String(session.to_string()),
    );
    Ok(args)
}

/// 把 `[[x,y],…]` 压平成 `x,y,x,y`。
/// 不是这个形状（空数组 / 元素不是两元组 / 不是整数）就返回 None —— 原样放行，
/// 让上游报它自己的 `invalid_arguments`，本层不吞错。
fn flatten_pair_array(value: &serde_json::Value) -> Option<String> {
    let items = value.as_array()?;
    if items.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = Vec::with_capacity(items.len() * 2);
    for item in items {
        let pair = item.as_array()?;
        if pair.len() != 2 {
            return None;
        }
        for n in pair {
            parts.push(n.as_i64()?.to_string());
        }
    }
    Some(parts.join(","))
}

/// 把一个请求 JSON 交给 computer-use 的 dispatch，并把 `Response` 翻成 legion 的返回。
fn dispatch(args: &serde_json::Value, last_shot: &Arc<Mutex<Option<PathBuf>>>) -> Result<String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("<missing>")
        .to_string();

    let request = parse_request(args.clone()).map_err(|e| anyhow::anyhow!("{}: {e}", e.code()))?;
    let response = dispatch_context(request.action, &request.context);
    let value = response.to_value();

    if !response.ok {
        let code = value
            .pointer("/error/code")
            .and_then(|v| v.as_str())
            .unwrap_or("execution_failed");
        let message = value
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .unwrap_or("desktop action failed");
        return Err(anyhow::anyhow!("{code}: {message}"));
    }

    // screenshot 的行车记录：记下路径给 reflow 用（模型看的缩略图从它来）。
    if action == "screenshot" {
        if let Some(path) = value.get("path").and_then(|v| v.as_str()) {
            if let Ok(mut guard) = last_shot.lock() {
                *guard = Some(PathBuf::from(path));
            }
        }
    }

    let mut object = match value {
        serde_json::Value::Object(map) => map,
        other => {
            let mut map = serde_json::Map::new();
            map.insert("result".to_string(), other);
            map
        }
    };
    // legion 平台工具的统一信封（跟 browser_tool_ex 同形）。
    object.insert("status".to_string(), serde_json::json!("ok"));
    object.insert("changed".to_string(), serde_json::json!([]));
    Ok(serde_json::to_string(&serde_json::Value::Object(object))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_绑到_agent_名字() {
        let t = LegionDesktopTool::new(Some("yan"));
        assert_eq!(t.session(), "legion-yan");
        assert_eq!(LegionDesktopTool::new(None).session(), "legion");
    }

    #[test]
    fn spec_跟声明同源() {
        let t = LegionDesktopTool::new(Some("yan"));
        let spec = t.spec();
        assert_eq!(spec.name, legion_core::domain::desktop_tools::NAME);
        let schema: serde_json::Value = serde_json::from_str(&spec.parameters).unwrap();
        assert!(schema["properties"]["action"]["enum"].is_array());
    }

    /// 参数不是 JSON 对象 / 缺 action ⇒ 报错里要说人话（不是 panic）。
    #[tokio::test]
    async fn 坏参数给清晰报错() {
        let t = LegionDesktopTool::new(Some("yan"));
        let err = t.call("not json").await.unwrap_err().to_string();
        assert!(err.contains("参数不是合法 JSON"), "{err}");

        let err = t.call("[1,2]").await.unwrap_err().to_string();
        assert!(err.contains("必须是 JSON 对象"), "{err}");

        let err = t.call("{}").await.unwrap_err().to_string();
        assert!(err.contains("缺少 action"), "{err}");
    }

    /// drag 的 path：`[[x,y],…]` 要能过（模型就这么写）—— 压平成上游的 `x,y,x,y`。
    #[test]
    fn drag_path_二维数组_压平成字符串() {
        let args = normalize_args(
            r#"{"action":"drag","path":[[4100,700],[4400,700]]}"#,
            "legion-yan",
        )
        .unwrap();
        assert_eq!(args["path"], "4100,700,4400,700");
    }

    /// 原生形状原样放行：`x,y,x,y` 字符串、`[{"x":…,"y":…},…]` 不动。
    #[test]
    fn drag_path_原生形状原样放行() {
        let text = normalize_args(r#"{"action":"drag","path":"1,1,2,2"}"#, "legion-yan").unwrap();
        assert_eq!(text["path"], "1,1,2,2");
        let objects = normalize_args(
            r#"{"action":"drag","path":[{"x":1,"y":1},{"x":2,"y":2}]}"#,
            "legion-yan",
        )
        .unwrap();
        assert!(objects["path"].is_array());
        assert_eq!(objects["path"][0]["x"], 1);
    }

    /// 不是 `[[x,y],…]` 形状的 path 不动（留给上游报错）；非 drag 的 path 也不动。
    #[test]
    fn 非二维数组形状的_path_不归() {
        let bad = normalize_args(
            r#"{"action":"drag","path":[[1,2,3],[4,5,6]]}"#,
            "legion-yan",
        )
        .unwrap();
        assert!(bad["path"].is_array(), "形状不对就别瞎改：{bad}");
        let other = normalize_args(
            r#"{"action":"screenshot","path":[[1,2],[3,4]]}"#,
            "legion-yan",
        )
        .unwrap();
        assert!(other["path"].is_array(), "非 drag 不该被归一：{other}");
    }

    /// session 一律覆盖（调用方传什么都不能抢命名空间）；null 字段删掉。
    #[test]
    fn normalize_覆盖_session_并删_null() {
        let args = normalize_args(
            r#"{"action":"get_state","app":"note","x":null,"session":"evil"}"#,
            "legion-yan",
        )
        .unwrap();
        assert_eq!(args["session"], "legion-yan");
        assert!(args.get("x").is_none(), "null 字段该被删掉");
        assert_eq!(args["app"], "note");
    }
}
