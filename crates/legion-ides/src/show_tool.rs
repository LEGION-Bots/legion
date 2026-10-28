//! `legion_show` 的**执行体**。
//!
//! # 它薄到几乎没有逻辑 —— 这是对的
//!
//! 语义层（`legion_core::document::show` / `read_current`）已经把三件事定死了：
//! **一律开副本** / **状态住进程内** / **读回要现读文件**。
//! 这一层只做三件事：**收参数 → 调语义层 → 包信封**。
//!
//! ⚠️ **一旦在这里写下第一个 `if`（比如「PDF 走内置、HTML 走外部」），
//! 规则就有第二份了** —— core 那条会漂，而 agent 走的是这条路，
//! 界面走的是另一条，两边迟早不一致。
//!
//! # ⚠️ 当前实现的一个诚实说明：`changed` 恒为 `[]`
//!
//! 信封的第三格要求「这个动作改了什么」。但 `show()` 现在**全走外部浏览器**
//! （2026-10-18 煊定），而外部那条路**不写 `shown` 状态**
//! （只有 `show_inline` 会 `set_shown`）。
//!
//! ⇒ 我们**拿不到可信的 `from`**。编一个 `from: null` 看起来像「之前没展示」，
//! 那是撒谎 —— 用户可能刚看过另一份。
//!
//! ⇒ 所以这里 `changed: []`，而「现在展示的是哪份」放在根字段 `shown.original`。
//! **宁可少说，也不给一个会误导的对照。**

use std::sync::Arc;

use anyhow::{Context, Result};
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};

use legion_core::document::{self, DocResult, ShowResult};

use crate::scope::LegionScope;
use crate::tools::platform_spec;

/// 「把一份文件展示给用户」这个动作 —— 默认是 [`document::show`]。
///
/// # ⚠️ 为什么留一个注入点
///
/// `document::show` 会**真的起一个浏览器窗口**。自动化测试里弹窗既看不见、
/// 又要等 CDP 超时（实测十几秒），还依赖机器上装了浏览器。
///
/// ⇒ 留一个缝：生产用真函数，测试注入一个「记录被要求的路径并返回假结果」的闭包。
/// **缝只开在「动作」这一格，参数解析 / 信封拼装 / 错误传播全都还是真的。**
type Shower = Arc<dyn Fn(&str) -> DocResult<ShowResult> + Send + Sync>;

/// `legion_show` 的执行体。
pub struct LegionShowTool {
    shower: Shower,
}

impl LegionShowTool {
    /// 生产用：调真的 [`document::show`]。
    ///
    /// ⚠️ 现在**不需要 scope**（`document::show` 自己管副本根目录），
    /// 但签名仍收 `&LegionScope` —— 跟别的工具保持一致，将来若要
    /// 「副本落在 agent 家里」也不用改装配点。
    pub fn new(_scope: &LegionScope) -> Self {
        Self {
            shower: Arc::new(document::show),
        }
    }

    /// 测试用：把「展示」换成一个可观察的假动作。
    pub fn with_shower(
        _scope: &LegionScope,
        f: impl Fn(&str) -> DocResult<ShowResult> + Send + Sync + 'static,
    ) -> Self {
        Self {
            shower: Arc::new(f),
        }
    }
}

fn parse_args(arguments: &str) -> Result<serde_json::Value> {
    if arguments.trim().is_empty() {
        // ⚠️ 空参数是**正当用法**（资源型：空参 = 读回当前展示的文档）
        return Ok(serde_json::json!({}));
    }
    serde_json::from_str(arguments)
        .with_context(|| format!("参数不是合法 JSON（收到：{arguments}）"))
}

/// 把 `ShowResult` 包成统一信封（`docs/tool-design.md` §0.5.4）。
fn envelope(shown: ShowResult, message: Option<String>) -> String {
    let mode = match shown.mode {
        document::ShowMode::Inline => "inline",
        document::ShowMode::External => "external",
    };
    let mut out = serde_json::json!({
        "shown": shown,
        "status": {
            "showing": true,
            "mode": mode,
            // ⚠️ 外部模式没有副本 ⇒ `editing` 是 null。这是**不适用**，不是「拿不到」。
            "hasEditingCopy": shown_has_editing_copy(&shown),
        },
        "changed": [],
    });
    if let Some(m) = message {
        out["message"] = serde_json::json!(m);
    }
    out.to_string()
}

/// `editing` 有没有值 —— 单独抽出来是因为 `shown` 已经被 move 进 json 了。
fn shown_has_editing_copy(shown: &ShowResult) -> bool {
    shown.editing.is_some()
}

#[async_trait]
impl Tool for LegionShowTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_show")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        // 空参 = 读回当前（资源型工具的固定语义）
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        match path {
            // ── 读回：现在展示的是哪份 + 上面有哪些标注 ──
            None => {
                // ⚠️ 读文件是阻塞的（实测 28MB 约 20ms），别卡在 async 线程上
                let cur = tokio::task::spawn_blocking(document::read_current)
                    .await
                    .context("读回当前文档的任务挂了")?
                    .map_err(|e| anyhow::anyhow!("{e}"))?;

                match cur {
                    Some(shown) => Ok(envelope(shown, None)),
                    // ⚠️ 这不是失败 —— 「没有在展示」是一个**真实的状态**。
                    //    如实说「没有」，别让 agent 以为工具坏了、更别让它编。
                    None => Ok(serde_json::json!({
                        "shown": null,
                        "status": { "showing": false },
                        "changed": [],
                        "message": "现在没有在展示任何文档。\n\
                                    ⚠️ 如实告诉用户「没有」，**别编**一份出来。\n\
                                    要看文档请带 `path` 参数。"
                    })
                    .to_string()),
                }
            }

            // ── 打开给用户看 ──
            Some(path) => {
                let shower = self.shower.clone();
                let target = path.clone();
                // ⚠️ 起浏览器 / 等 CDP 是秒级的，必须进 spawn_blocking
                let got = tokio::task::spawn_blocking(move || shower(&target))
                    .await
                    .context("展示文档的任务挂了")?;

                match got {
                    Ok(shown) => Ok(envelope(
                        shown,
                        Some(
                            "已开在用户能看见的地方。\n\
                             ⚠️ 这是**给用户看**的，你自己要读文件请用文件读取能力。"
                                .to_string(),
                        ),
                    )),
                    // ⚠️ 打不开 = 这次调用**失败**（文件不存在 / server 没起来 / 没浏览器）。
                    //    用 `Err` 而不是信封 —— 它会进流水 `ok=false`，
                    //    agent 也更容易收敛到「改路径 / 报告环境问题」。
                    Err(e) => Err(anyhow::anyhow!("{e}")),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::document::{DocError, ShowMode};

    fn fake_shown(path: &str) -> ShowResult {
        ShowResult {
            mode: ShowMode::External,
            original: path.to_string(),
            editing: None,
            pages: None,
            annotations: Vec::new(),
            external: None,
        }
    }

    async fn call(tool: &LegionShowTool, args: &str) -> serde_json::Value {
        serde_json::from_str(&tool.call(args).await.unwrap()).unwrap()
    }

    /// ⭐ 带 `path` ⇒ 真的把那个路径交给展示器（不是自己拼、不是吞掉）。
    #[tokio::test]
    async fn path_is_passed_through_to_shower() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let rec = seen.clone();
        let tool = LegionShowTool::with_shower(&LegionScope::bare("/tmp"), move |p| {
            rec.lock().unwrap().push(p.to_string());
            Ok(fake_shown(p))
        });

        let v = call(&tool, r#"{"path":"/tmp/report.html"}"#).await;

        assert_eq!(seen.lock().unwrap().as_slice(), ["/tmp/report.html"]);
        assert_eq!(v["shown"]["original"], "/tmp/report.html");
        // 信封三格俱全
        assert_eq!(v["status"]["showing"], serde_json::json!(true));
        assert_eq!(v["status"]["mode"], serde_json::json!("external"));
        assert!(v["changed"].is_array(), "读/写操作都要给 changed，不能省");
    }

    /// ⚠️ 空串 path 等同于没给（`.env` 式笔误），要走「读回当前」那条路。
    #[tokio::test]
    async fn empty_path_means_read_back_not_open_empty_file() {
        let called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = called.clone();
        let tool = LegionShowTool::with_shower(&LegionScope::bare("/tmp"), move |p| {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(fake_shown(p))
        });

        let v = call(&tool, r#"{"path":"   "}"#).await;

        assert!(
            !called.load(std::sync::atomic::Ordering::SeqCst),
            "空 path 不该被当成要打开的文件名"
        );
        // 没展示过 ⇒ shown 是 null，且有话可说（不是空对象）
        assert!(v["shown"].is_null());
        assert_eq!(v["status"]["showing"], serde_json::json!(false));
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("没有在展示"), "要说清现状：{msg}");
    }

    /// ⭐ 展示失败 ⇒ **`Err`**（进流水 ok=false），不是伪装成成功的信封。
    #[tokio::test]
    async fn shower_failure_is_an_error_not_a_happy_envelope() {
        let tool = LegionShowTool::with_shower(&LegionScope::bare("/tmp"), |_| {
            Err(DocError::Io("文件不存在：/tmp/nope.pdf".into()))
        });

        let err = tool
            .call(r#"{"path":"/tmp/nope.pdf"}"#)
            .await
            .expect_err("打不开必须报错");

        let msg = err.to_string();
        assert!(msg.contains("文件不存在"), "要保留原文里的原因：{msg}");
    }

    /// 参数不是 JSON ⇒ 报错，且**把收到的原文带出来**（agent 好自查）。
    #[tokio::test]
    async fn bad_json_says_what_it_received() {
        let tool = LegionShowTool::new(&LegionScope::bare("/tmp"));
        let err = tool.call("path=/tmp/a.pdf").await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("path=/tmp/a.pdf"), "{msg}");
    }
}
