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
//! 信封的第三格要求「这个动作改了什么」。但 `show()` **两种模式都不写 `shown` 状态**
//! （HTML 走 `ShowMode::Embedded`，只把路径交给界面；其余走 `show_external`）——
//! 只有 `show_inline`（PDF 标注那条旧路）会 `set_shown`。
//!
//! ⇒ 我们**拿不到可信的 `from`**。编一个 `from: null` 看起来像「之前没展示」，
//! 那是撒谎 —— 用户可能刚看过另一份。
//!
//! ⇒ 所以这里 `changed: []`，而「现在展示的是哪份」放在根字段 `shown.original`。
//! **宁可少说，也不给一个会误导的对照。**
//!
//! ⚠️ 连带后果：空参调 `legion_show()`（读回当前）现在**总是返回「没有在展示」** ——
//! 因为 `shown::current()` 只有 `show_inline` 会写。这是一个**已知的待补口子**
//! （要修就在 embedded 那条路上补 `set_shown`），不是这次引入的回归。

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
    /// ⭐ **界面那边的展示口**（2026-11-23）—— `None` = 这个环境没有界面。
    ///
    /// 只在 `mode == embedded`（HTML）时用得上：那条路 core **不开任何窗口**，
    /// 用户能不能看见全看这里。⇒ `None` 时必须如实告诉 agent。
    presenter: Option<Arc<dyn document::DocPresenter>>,
    /// 谁在展（给界面判断「该不该动当前会话的右栏」）。`None` = 探针/测试。
    agent_id: Option<String>,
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
            presenter: None,
            agent_id: _scope.agent_id().map(str::to_owned),
        }
    }

    /// ⭐ 接上「用户界面」那个展示口（生产路径必装 —— 不装就只剩 agent 一句空话）。
    ///
    /// 与 `with_shower` 是**两个独立的口**：那个换「怎么把文件展示出去」，
    /// 这个换「展示完怎么告诉界面」。测试可以只换前者（不断言界面）。
    pub fn with_presenter(mut self, presenter: Arc<dyn document::DocPresenter>) -> Self {
        self.presenter = Some(presenter);
        self
    }

    /// 测试用：把「展示」换成一个可观察的假动作。
    pub fn with_shower(
        _scope: &LegionScope,
        f: impl Fn(&str) -> DocResult<ShowResult> + Send + Sync + 'static,
    ) -> Self {
        Self {
            shower: Arc::new(f),
            presenter: None,
            agent_id: _scope.agent_id().map(str::to_owned),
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
        document::ShowMode::Embedded => "embedded",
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
                    Ok(shown) => {
                        // ⭐ **HTML ⇒ 交给界面**（2026-11-23）：core 那条路
                        // （`ShowMode::Embedded`）**不开任何窗口** —— 用户能不能
                        // 看见全看这一下。
                        //
                        // ⚠️ 界面没接上时**必须说出来**：否则 agent 会对用户说
                        //    「报告已打开」，而屏幕上什么都没有（静默半成功，比报错贵得多）。
                        let message = if shown.mode == document::ShowMode::Embedded {
                            let path = shown.original.clone();
                            match &self.presenter {
                                Some(p) => {
                                    match p.present(self.agent_id.as_deref().unwrap_or(""), &path) {
                                        Ok(()) => format!(
                                            "已打开在右栏的「文档」app 里（{path}）。\n\
                                         ⚠️ 这是**给用户看**的，你自己要读文件请用文件读取能力。"
                                        ),
                                        Err(why) => format!(
                                            "文件本身没问题，但**界面没能打开预览**：{why}\n\
                                         ⚠️ 如实告诉用户「我没能把它打开」，**别说已打开**。"
                                        ),
                                    }
                                }
                                // 无头环境（测试 / 探针）—— 不假装成功
                                None => {
                                    "文件本身没问题，但**这个环境没有界面可以展示**".to_string()
                                }
                            }
                        } else {
                            "已开在用户能看见的地方。\n\
                             ⚠️ 这是**给用户看**的，你自己要读文件请用文件读取能力。"
                                .to_string()
                        };
                        Ok(envelope(shown, Some(message)))
                    }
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

    // ─────────── HTML ⇒ 界面（2026-11-23）───────────

    /// 造一个「记下被要求展示什么」的假界面。
    #[derive(Default)]
    struct FakePresenter {
        calls: std::sync::Mutex<Vec<(String, String)>>,
        /// `Some(_)` ⇒ 每次都返回这个错误（模拟「界面没接上」）
        fail_with: Option<String>,
    }

    impl FakePresenter {
        fn ok() -> Arc<Self> {
            Arc::new(Self::default())
        }
        fn failing(why: &str) -> Arc<Self> {
            Arc::new(Self {
                calls: std::sync::Mutex::new(Vec::new()),
                fail_with: Some(why.to_string()),
            })
        }
    }

    impl document::DocPresenter for FakePresenter {
        fn present(&self, agent_id: &str, path: &str) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push((agent_id.to_string(), path.to_string()));
            match &self.fail_with {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            }
        }
    }

    fn embedded_shown(path: &str) -> ShowResult {
        ShowResult {
            mode: ShowMode::Embedded,
            original: path.to_string(),
            editing: None,
            pages: None,
            annotations: Vec::new(),
            external: None,
        }
    }

    /// ⭐ **HTML 那条路：工具必须真的告诉界面** —— 而且带上「谁展的」。
    ///
    /// ⚠️ `agent_id` 不是装饰：前端靠它决定「要不要动当前会话的右栏」
    /// （用户在看 t2 时，t1 展的文档不该改 t2 的布局）。传丢了不会报错，
    /// 表现是「别人展的报告也弹到我眼前」。
    #[tokio::test]
    async fn embedded_mode_presents_to_ui_with_agent_id() {
        let p = FakePresenter::ok();
        let scope = LegionScope::bare("/tmp").with_agent("t1");
        let tool = LegionShowTool::with_shower(&scope, |path| Ok(embedded_shown(path)))
            .with_presenter(p.clone() as Arc<dyn document::DocPresenter>);

        let v = call(&tool, r#"{"path":"/tmp/report.html"}"#).await;

        assert_eq!(
            p.calls.lock().unwrap().as_slice(),
            [("t1".to_string(), "/tmp/report.html".to_string())],
            "界面那边要收到（agent_id, path）两个值"
        );
        assert_eq!(v["status"]["mode"], serde_json::json!("embedded"));
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("右栏"), "要告诉 agent 它开在哪：{msg}");
    }

    /// ⚠️ **没界面时必须如实说**（无头环境 / 老的壳）。
    ///
    /// 这条守的是整个特性的底线：agent 说「报告已打开」而用户屏幕上什么都没有 ——
    /// 那比报错贵得多（用户会以为是自己不会用）。
    #[tokio::test]
    async fn embedded_without_presenter_says_so_instead_of_lying() {
        let tool = LegionShowTool::with_shower(&LegionScope::bare("/tmp"), |path| {
            Ok(embedded_shown(path))
        });

        let v = call(&tool, r#"{"path":"/tmp/report.html"}"#).await;

        // 工具本身**不算失败**（文件确实备好了），但话要说清
        assert_eq!(v["status"]["showing"], serde_json::json!(true));
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("没有界面"), "要说清「没界面」：{msg}");
        assert!(!msg.contains("已打开"), "不能说自己打开了：{msg}");
    }

    /// 界面那边返回错误 ⇒ **原样转达**，⛔ 不能吞掉换成「已打开」。
    #[tokio::test]
    async fn presenter_failure_is_reported_verbatim() {
        let p = FakePresenter::failing("窗口还没起来");
        let tool = LegionShowTool::with_shower(&LegionScope::bare("/tmp"), |path| {
            Ok(embedded_shown(path))
        })
        .with_presenter(p as Arc<dyn document::DocPresenter>);

        let v = call(&tool, r#"{"path":"/tmp/report.html"}"#).await;

        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("窗口还没起来"), "原文要带上：{msg}");
        // ⚠️ 判据不能写成 `!msg.contains("已打开")` —— 那段文案里本来就有
        //    「**别说已打开**」这句叮嘱，子串断言会把它判成失败（我第一次就写错成这样）。
        //    要钉的是「没有**宣称**已打开」 ⇒ 断言具体的宣称句式。
        assert!(!msg.contains("已打开在右栏"), "失败了不能说已打开：{msg}");
        assert!(msg.contains("没能打开"), "要说清失败：{msg}");
    }

    /// ⚠️ **外部模式（PDF/MD）不走 present** —— 那条路浏览器窗口已经开了，
    /// 再让界面去开一次就是「同一个动作做两遍」（右栏会冒出一份用户没要的文档）。
    #[tokio::test]
    async fn external_mode_does_not_touch_the_ui() {
        let p = FakePresenter::ok();
        let tool = LegionShowTool::with_shower(&LegionScope::bare("/tmp"), |path| {
            Ok(fake_shown(path)) // mode = External
        })
        .with_presenter(p.clone() as Arc<dyn document::DocPresenter>);

        let v = call(&tool, r#"{"path":"/tmp/a.pdf"}"#).await;

        assert!(
            p.calls.lock().unwrap().is_empty(),
            "外部模式不该再叫一遍界面"
        );
        assert_eq!(v["status"]["mode"], serde_json::json!("external"));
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
