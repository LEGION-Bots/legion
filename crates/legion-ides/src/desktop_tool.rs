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
    /// 谁在用（agent id）—— #1688 的活跃检测要报「谁在操控」。
    agent: String,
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
            agent: agent_id.unwrap_or("legion").to_string(),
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
        // #1688 拒门：用户接管中（`now < userDeadline`）⇒ 直接拒，**不碰桌面**。
        //
        // ⚠️ 无论拒不拒都先续上 agentDeadline（煊定的表：绿时被拒的尝试照样续）——
        //    被拒说明 agent 还在跑；它一停才该收条。
        // ⚠️ 这只是时间戳比较，不是状态机：T 秒没有用户操作就自己放过。
        if legion_core::desktop_activity::note_agent_call(&self.agent) {
            return Err(anyhow::anyhow!(
                "用户正在操作电脑 —— 接管中，这次没有执行。\
                 （用户停手一会儿、或点顶部的「继续」后，再试。）"
            ));
        }

        let args = normalize_args(arguments, &self.session)?;

        let last_shot = Arc::clone(&self.last_shot);
        tokio::task::spawn_blocking(move || dispatch(&args, &last_shot))
            .await
            .context("桌面任务挂了")?
    }

    /// 把这次调用拍到的图读回来给模型看。两条来源，**互不串**：
    ///
    /// - `action == "screenshot"` ⇒ `last_shot`（`call` 里记的落盘路径，`take()` 一次就清空）；
    /// - 其余动作的 `include_screenshot: true` ⇒ 从 **`output`** 里解析 `state.screenshot.path`
    ///   （上游 `attach_post_state` 把图挂在那里）。
    ///
    /// ⚠️ 动作回执的图**不走 `last_shot`** —— 那是 `screenshot` 的私账，混用会串图
    ///    （一个 `include_screenshot` 的 click 把 `last_shot` 填了，后面别人的图就被它顶走）。
    ///
    /// 读不到图（没 state / 截图失败 / 编码失败）⇒ `None`：失败原因得写在 `call` 的返回
    /// 文本里（`dispatch` 会往 `warnings` 塞一句），reflow 没错误通道。
    async fn reflow(&self, arguments: &str, output: &str) -> Option<Reflow> {
        let args: serde_json::Value = serde_json::from_str(arguments).ok()?;
        let action = args.get("action").and_then(|v| v.as_str())?;

        if action == "screenshot" {
            let path = {
                let mut guard = self.last_shot.lock().ok()?;
                guard.take()?
            };
            let img = encode_image(&path, clamp_max_side(None)).ok()?;
            return Some(Reflow {
                text: "这是你刚才 screenshot 截的屏幕图（落盘的是原图，这张是缩放过的缩略图）。如果看不到，说明主模型不支持图像理解，不要猜内容。".to_string(),
                images: vec![img.data_url],
            });
        }

        if args.get("include_screenshot").and_then(|v| v.as_bool()) != Some(true) {
            return None;
        }
        let output: serde_json::Value = serde_json::from_str(output).ok()?;
        let path = output
            .pointer("/state/screenshot/path")
            .and_then(|v| v.as_str())?;
        let img = encode_image(std::path::Path::new(path), clamp_max_side(None)).ok()?;
        Some(Reflow {
            text: "这是你上一个动作执行完之后立刻拍的屏幕图（落盘的是原图，这张是缩放过的缩略图）。它不代表动作之前的样子，也可能还没等界面稳定；如果看不到，说明主模型不支持图像理解，不要猜内容。".to_string(),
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
    // include_screenshot 在上游**不是独立开关**：`attach_post_state` 的早退条件是
    // `!(return_state || state_diff)` —— 只给 include_screenshot 时既不拍图也不挂 state
    // （上游 protocol.rs attach_post_state，legion 钉的 rev 5f3e923 实测如此）。
    // ⇒ 两个触发器都没给时补上最便宜的那个 `state_diff`：它是 diff 而不是整棵树。
    //   ⚠️ 补 `return_state` 会把 4-6k token 的整棵树拖进来，不要。
    //   ⚠️ Windows 上 diff 目前恒为 null（uia::to_report 写死 `diff: None`）⇒ 实际只挂图。
    if object.get("include_screenshot").and_then(|v| v.as_bool()) == Some(true)
        && !is_true(object, "return_state")
        && !is_true(object, "state_diff")
    {
        object.insert("state_diff".to_string(), serde_json::Value::Bool(true));
    }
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

/// 对象里某个键是不是字面 `true`（不是 `"true"`，也不是 `at`、缺省）。
fn is_true(object: &serde_json::Map<String, serde_json::Value>, key: &str) -> bool {
    object.get(key).and_then(|v| v.as_bool()) == Some(true)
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

    // include_screenshot 要了图、回执里却没有 —— 要说出来。静默没图跟「图给了但模型瞎」
    // 长得一模一样。
    let wants_shot = args.get("include_screenshot").and_then(|v| v.as_bool()) == Some(true);
    let shot_missing = wants_shot
        && value
            .pointer("/state/screenshot/path")
            .and_then(|v| v.as_str())
            .is_none();

    let mut object = match value {
        serde_json::Value::Object(map) => map,
        other => {
            let mut map = serde_json::Map::new();
            map.insert("result".to_string(), other);
            map
        }
    };
    if shot_missing {
        let note =
            "include_screenshot: 这次回执里没有图（只读动作不拍图；截图失败的上游原因看 warnings）";
        match object.get_mut("warnings") {
            Some(serde_json::Value::Array(items)) => items.push(serde_json::json!(note)),
            _ => {
                object.insert("warnings".to_string(), serde_json::json!([note]));
            }
        }
    }
    // legion 平台工具的统一信封（跟 browser_tool_ex 同形）。
    object.insert("status".to_string(), serde_json::json!("ok"));
    object.insert("changed".to_string(), serde_json::json!([]));
    Ok(serde_json::to_string(&serde_json::Value::Object(object))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⚠️ #1688 的拒门用**进程内全局**时间戳（`legion_core::desktop_activity`）——
    /// 会把它打开的那条测试跟同模块里别的 `t.call(...)` 并行跑会打架 ⇒ 用这把锁岔开。
    ///
    /// ⚠️ 用 tokio 的锁：这两条都是 `#[tokio::test]`，锁要跨 `await` 握着——
    /// `std::sync::MutexGuard` 跨 await 会被 `clippy::await_holding_lock` 拦（-D warnings）。
    static GATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
        let _g = GATE_LOCK.lock().await;
        let t = LegionDesktopTool::new(Some("yan"));
        let err = t.call("not json").await.unwrap_err().to_string();
        assert!(err.contains("参数不是合法 JSON"), "{err}");

        let err = t.call("[1,2]").await.unwrap_err().to_string();
        assert!(err.contains("必须是 JSON 对象"), "{err}");

        let err = t.call("{}").await.unwrap_err().to_string();
        assert!(err.contains("缺少 action"), "{err}");
    }

    /// #1688 拒门：用户接管中（`now < userDeadline`）⇒ `call` 直接拒，**不碰桌面**；
    /// 而且被拒的那一次也能续上 `agentDeadline`（煊定的表）。
    #[tokio::test]
    async fn 用户接管中_desktop_调用被拒且照样续蓝条() {
        let _g = GATE_LOCK.lock().await;
        use legion_core::desktop_activity as da;
        da::reset_for_test();
        da::note_user_activity(); // 用户在接管（等价于按了一下鼠标键）⇒ 绿

        let t = LegionDesktopTool::new(Some("yan"));
        let err = t
            .call(r#"{"action":"get_state"}"#)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("用户正在操作电脑"), "{err}");

        let s = da::snapshot();
        assert!(s.agent_remaining_ms > 0, "被拒也要续 agentDeadline");
        assert_eq!(s.agent_id.as_deref(), Some("yan"), "要报是谁在操控");

        da::reset_for_test();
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

    // ─────────── #1683 include_screenshot → reflow 挂图 ───────────

    /// 在临时目录里放一张真 PNG（`encode_image` 要读真文件）。
    fn png_in(dir: &std::path::Path, name: &str) -> PathBuf {
        let img = image::ImageBuffer::from_pixel(40, 30, image::Rgba([200u8, 100, 50, 255]));
        let path = dir.join(name);
        img.save(&path).unwrap();
        path
    }

    /// 上游回执的形状：`state.screenshot` 是 screenshot 的整个返回对象（带 `path`），
    /// 外面再裹一层 legion 信封。
    fn output_with_shot(path: &std::path::Path) -> String {
        serde_json::json!({
            "status": "ok",
            "state": {
                "diff": null,
                "screenshot": { "path": path.to_string_lossy(), "format": "png" }
            }
        })
        .to_string()
    }

    /// 正向：`include_screenshot: true` 的 click ⇒ reflow 把回执里的那张图挂出来，
    /// 文案说的是「动作之后」。
    #[tokio::test]
    async fn include_screenshot_的_click_reflow_挂回执里的图() {
        let dir = tempfile::tempdir().unwrap();
        let path = png_in(dir.path(), "after.png");
        let t = LegionDesktopTool::new(Some("yan"));

        let reflow = t
            .reflow(
                r#"{"action":"click","x":10,"y":20,"include_screenshot":true}"#,
                &output_with_shot(&path),
            )
            .await
            .expect("带 include_screenshot 的 click 应该回流图");

        assert_eq!(reflow.images.len(), 1);
        assert!(reflow.images[0].starts_with("data:image/png;base64,"));
        assert!(
            reflow.text.contains("之后"),
            "要说是动作之后的图：{}",
            reflow.text
        );
        assert!(
            reflow.text.contains("看不到"),
            "要带「看不到就说」：{}",
            reflow.text
        );
    }

    /// 反向：不带 include_screenshot 的 click 不回流；而且 click 的 reflow
    /// **不吃** `screenshot` 的 `last_shot`（先 screenshot，再 click(include_screenshot)，
    /// 再 click 不带 ⇒ 第三次必须是 None；last_shot 仍留给 screenshot）。
    #[tokio::test]
    async fn 不带_include_screenshot_的_click_不回流也不碰_last_shot() {
        let dir = tempfile::tempdir().unwrap();
        let before = png_in(dir.path(), "before.png");
        let after = png_in(dir.path(), "after.png");
        let t = LegionDesktopTool::new(Some("yan"));

        // 前一步：`action == "screenshot"` 把路径记到 last_shot（dispatch 里干的）。
        *t.last_shot.lock().unwrap() = Some(before.clone());

        // 第二步：click(include_screenshot) ⇒ 挂 output 里那张（after），不是 last_shot 那张。
        let with = t
            .reflow(
                r#"{"action":"click","include_screenshot":true}"#,
                &output_with_shot(&after),
            )
            .await
            .expect("带 include_screenshot 应该回流");
        let expected = encode_image(&after, clamp_max_side(None)).unwrap().data_url;
        assert_eq!(
            with.images[0], expected,
            "挂的该是回执里那张，不是 last_shot"
        );

        // 第三步：click 不带 ⇒ None（不把上一张图 / 别人的图顶出来）。
        let plain = t
            .reflow(
                r#"{"action":"click","x":1,"y":2}"#,
                &output_with_shot(&after),
            )
            .await;
        assert!(plain.is_none(), "不带 include_screenshot 的 click 不该回流");

        // last_shot 没被两次 click 的 reflow 吃掉：screenshot 自己的图还在。
        let shot = t
            .reflow(r#"{"action":"screenshot"}"#, "")
            .await
            .expect("screenshot 的图还应该在 last_shot 里");
        assert_eq!(shot.images.len(), 1);
        assert!(
            t.reflow(r#"{"action":"screenshot"}"#, "").await.is_none(),
            "take 一次就该清空"
        );
    }

    /// `state.screenshot` 缺 path / 是 null / 压根没 state（只读动作）⇒ None，不 panic。
    #[tokio::test]
    async fn 回执里没图就是_none_不崩() {
        let t = LegionDesktopTool::new(Some("yan"));
        let args = r#"{"action":"click","include_screenshot":true}"#;
        for output in [
            r#"{"status":"ok"}"#.to_string(),
            r#"{"status":"ok","state":{"screenshot":null}}"#.to_string(),
            r#"{"status":"ok","state":{"screenshot":{}}}"#.to_string(),
            r#"{"status":"ok","state":{"screenshot":{"path":"/no/such/图.png"}}}"#.to_string(),
            "not json".to_string(),
        ] {
            assert!(
                t.reflow(args, &output).await.is_none(),
                "没图就不该回流：{output}"
            );
        }
    }

    /// include_screenshot 在上游不是独立开关：两个触发器都没给 ⇒ 补上最便宜的 state_diff。
    #[test]
    fn include_screenshot_自动补_state_diff_触发器() {
        let bare = normalize_args(
            r#"{"action":"click","x":1,"y":2,"include_screenshot":true}"#,
            "legion-yan",
        )
        .unwrap();
        assert_eq!(bare["state_diff"], true, "不补触发器上游就不拍图");

        let with_return = normalize_args(
            r#"{"action":"click","include_screenshot":true,"return_state":true}"#,
            "legion-yan",
        )
        .unwrap();
        assert!(
            with_return.get("state_diff").is_none(),
            "已经给了 return_state 就别再补 state_diff"
        );

        let with_diff = normalize_args(
            r#"{"action":"click","include_screenshot":true,"state_diff":true}"#,
            "legion-yan",
        )
        .unwrap();
        assert_eq!(with_diff["state_diff"], true);

        let no_shot = normalize_args(r#"{"action":"click","x":1,"y":2}"#, "legion-yan").unwrap();
        assert!(no_shot.get("state_diff").is_none(), "没要图不该顺手补");
        let shot_false = normalize_args(
            r#"{"action":"click","include_screenshot":false}"#,
            "legion-yan",
        )
        .unwrap();
        assert!(shot_false.get("state_diff").is_none(), "显式 false 不该补");
    }

    /// 归一后的参数真能被上游 parse，且 context 里确实同时有 include_screenshot 和触发器
    /// （上游 `attach_post_state` 就靠这两个布尔值决定拍不拍图）。
    #[test]
    fn include_screenshot_归一后上游真的认() {
        let args = normalize_args(
            r#"{"action":"click","x":1,"y":2,"include_screenshot":true}"#,
            "legion-yan",
        )
        .unwrap();
        let request = computer_use::parse_request(args).expect("上游 parse 得过");
        assert!(request.context.include_screenshot);
        assert!(
            request.context.state_diff || request.context.return_state,
            "两个触发器都没给的话上游直接早退，图根本不会拍"
        );
    }
}
