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
//! # `changed` 恒为 `[]` —— 这是对的，不是缺口
//!
//! 信封的第三格（`docs/tool-design.md` §0.5.4）报的是**态势变化**，
//! 也就是「这个动作改了什么」。`legion_show` **一个字节都不改**：
//! 它只是把某份文件摆到用户眼前（HTML 走右栏，PDF/md 走外部窗口）。
//!
//! ⇒ 跟读类工具一样 `changed: []`。编一个 `from: null` 反而像「之前没展示」
//! —— 那是撒谎（用户可能刚看过另一份）。
//!
//! ⭐ 「现在展示的是哪份」在**两处**：这次返回的根字段 `shown.original`，
//! 以及空参调 `legion_show()` 的读回（`shown::current()`，三种模式都记）。
//!
//! # ⭐ 相对路径以 **agent 的家** 为基准（2026-11-23，issue #910 发现 1）
//!
//! 跟 `read` / `write` / `bash` **完全同一条规则**（`fs_tools::FsScope::resolve`）。
//!
//! ⚠️ 这条以前是**两套语义**：fs 那套拼 agent 家，`document::show` 里那句
//! `is_file()` 拼的却是 legion 进程的 cwd ⇒ agent 刚用 `write` 写成功的
//! `tmp/报告.html`，转头 `legion_show("tmp/报告.html")` 报「文件不存在」。
//! 而 agent 的合理推断是**「文件没写成功」**（然后重写 / 换路径 / 报告失败 —— 三条全错）。
//!
//! ⇒ 现在在**这一层**解（它是唯一既知道 agent 家、又在 `document::show` 上游的地方），
//! 解完交给语义层的就是绝对路径 —— 跟 `main.rs::show_doc` 那条界面的路一样。

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};

use legion_core::document::{self, DocResult, ShowResult};

use crate::fs_tools::FsScope;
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
    /// **除了 `ShowMode::External`（core 自己开窗口）以外的每一档都要用它**：
    /// `Inline`（PDF，右栏 + 标注副本）和 `Embedded`（其余全部）core 都不开窗口，
    /// 用户能不能看见全看这里。⇒ `None` 时必须如实告诉 agent。
    presenter: Option<Arc<dyn document::DocPresenter>>,
    /// 谁在展（给界面判断「该不该动当前会话的右栏」）。`None` = 探针/测试。
    agent_id: Option<String>,
    /// ⭐ **相对路径的基准 —— agent 的家**（跟 `read` / `write` / `bash` 同一套语义）。
    ///
    /// ⚠️ 不能改成「进程 cwd」：那个东西 agent **无法预判**（它是壳启动的地方），
    ///    而 agent 能预判自己的家（`read` / `write` 就在那儿）。
    ///
    /// ⚠️ 存 [`FsScope`] 而不是 `PathBuf`：这样解路径走的是**同一个实现**
    ///    （`FsScope::resolve`），而不是我在旁边再写一遍 `root.join(p)`。
    ///    两份实现在 Windows 上会分叉成同一个文件的两种字符串 —— 见那边的注释。
    fs: FsScope,
}

impl LegionShowTool {
    /// 生产用：调真的 [`document::show`]。
    ///
    /// ⭐ **`scope` 现在真的用上了**（issue #910 发现 1）：相对路径要按
    /// `scope.workspace()`（agent 的家）解，跟 `read` / `write` 一致。
    pub fn new(scope: &LegionScope) -> Self {
        Self {
            shower: Arc::new(document::show),
            presenter: None,
            agent_id: scope.agent_id().map(str::to_owned),
            fs: scope.fs(),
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
        scope: &LegionScope,
        f: impl Fn(&str) -> DocResult<ShowResult> + Send + Sync + 'static,
    ) -> Self {
        Self {
            shower: Arc::new(f),
            presenter: None,
            agent_id: scope.agent_id().map(str::to_owned),
            fs: scope.fs(),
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
            Some(raw) => {
                // ⭐ **相对路径按 agent 家解**（跟 `read` / `write` / `bash` 同一条规则）——
                //    issue #910 发现 1：以前这里原样透传，下游那句 `is_file()`
                //    拼的是 legion 进程的 cwd，agent 根本无法预判。
                // ⚠️ 解**走 FsScope::resolve**（唯一实现），不在这里自己 join。
                //    `was_relative` 只用来决定「失败时要不要解释基准」。
                let was_relative = !Path::new(&raw).is_absolute();
                let target = self.fs.resolve(&raw).to_string_lossy().into_owned();
                let shower = self.shower.clone();
                let shown_target = target.clone();
                // ⚠️ 起浏览器 / 等 CDP 是秒级的，必须进 spawn_blocking
                let got = tokio::task::spawn_blocking(move || shower(&shown_target))
                    .await
                    .context("展示文档的任务挂了")?;

                match got {
                    Ok(shown) => {
                        // ⭐ **界面那一格**（2026-11-23 加，2026-11-24 放宽到 Inline）：
                        // core 的 `show_in` 对**除 External 以外的所有档**都**不开任何窗口**
                        // —— 用户能不能看见，全看这一下。
                        //
                        // | `mode` | core 做了什么 | 这里要做什么 |
                        // |---|---|---|
                        // | `Embedded`（md / html / 图 / 文本） | 只算出 `kind` | ⭐ 叫界面把右栏切过去 |
                        // | `Inline`（PDF） | 还开了副本（`editing`） | ⭐ 同上，**而且必须把副本路径一起交下去** |
                        // | `External` | 自己开了窗口 | 不用管 |
                        //
                        // ⚠️ `Inline` 漏掉的那段（#956）：PDF 以前走 `External`，
                        //    core 自己开窗口，所以“不叫界面”是对的；改成右栏之后
                        //    这里还只认 `Embedded` ⇒ agent 拿到「已开在用户能看见的地方」，
                        //    **而屏幕上什么都没发生** —— 静默半成功。
                        //
                        // ⚠️ 界面没接上时**必须说出来**：否则 agent 会对用户说
                        //    「报告已打开」，而屏幕上什么都没有。
                        let message = if shown.mode == document::ShowMode::External {
                            // 目前表里没有类型走这条（留着给「用户自己点按钮」那个入口）
                            "已开在用户能看见的地方。\n\
                             ⚠️ 这是**给用户看**的，你自己要读文件请用文件读取能力。"
                                .to_string()
                        } else {
                            match &self.presenter {
                                Some(p) => {
                                    match p.present(self.agent_id.as_deref().unwrap_or(""), &shown) {
                                        Ok(()) => format!(
                                            "已打开在右栏的「文档」app 里（{}）。\n\
                                             ⚠️ 这是**给用户看**的，你自己要读文件请用文件读取能力。",
                                            shown.original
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
                        };
                        Ok(envelope(shown, Some(message)))
                    }
                    // ⚠️ 打不开 = 这次调用**失败**（文件不存在 / server 没起来 / 没浏览器）。
                    //    用 `Err` 而不是信封 —— 它会进流水 `ok=false`，
                    //    agent 也更容易收敛到「改路径 / 报告环境问题」。
                    //
                    // ⭐ 相对路径失败时**必须说清按什么解的**（issue #910 判据 1 的负向对照）：
                    //    否则 agent 看到「文件不存在：/…/tmp/x.html」会以为文件没写成功。
                    Err(e) => {
                        let mut msg = format!("{e}");
                        if was_relative {
                            msg.push_str(&format!(
                                "\n（你给的是相对路径「{raw}」，已按**你的家目录**解成：{target}\n\
                                 跟 read / write / bash 同一条规则；要用别处的文件请直接给绝对路径。）"
                            ));
                        }
                        Err(anyhow::anyhow!(msg))
                    }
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
            // ⚠️ 这是**历史模式**的 fake：`mode: External` 在生产上已经不存在了
            //    （#914 把表里的 mode 全改成 Inline/Embedded）。留它是为了守
            //    「mode != Embedded 时不要叫 presenter」那条防御分支。
            mode: ShowMode::External,
            // `kind` 交给唯一真相源算，不手写 —— 手写就是第二份后缀判据。
            kind: document::viewers::resolve(path).id,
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

    // ─────────── 相对路径 ⇒ agent 家（2026-11-23，issue #910 发现 1）───────────

    /// ⭐ 相对路径按 **agent 家** 解（跟 `read` / `write` / `bash` 同一条规则）。
    ///
    /// 这条钉的是「两套路径语义」那个病：以前 `legion_show("tmp/x.html")`
    /// 拼的是 **legion 进程的 cwd** —— agent 根本无法预判，而它刚用 `write`
    /// （拼 agent 家）成功写过同一个路径。
    #[tokio::test]
    async fn relative_path_is_resolved_against_the_agent_home() {
        // ⚠️ 用运行时临时目录当「家」，不写死 `/home/...` —— 那个在 Windows 上
        //    不是绝对路径（`is_absolute()` 为假），会把这个测试变成跨平台陷阱。
        let home = std::env::temp_dir().join("legion-show-home");
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let rec = seen.clone();
        let tool = LegionShowTool::with_shower(&LegionScope::bare(&home), move |p| {
            rec.lock().unwrap().push(p.to_string());
            Ok(fake_shown(p))
        });

        let v = call(&tool, r#"{"path":"tmp/报告.html"}"#).await;

        // ⭐ **同源对照**：期望值必须由 `FsScope::resolve` 本身算出来。
        //
        //    这不是循环论证 —— 它钉的就是**接线**：`legion_show` 的相对路径
        //    必须跟 `read` / `write` / `bash` 走**同一个实现**。
        //
        //    ⚠️ 不要在这里手写 `home.join("tmp").join("报告.html")`：那是
        //    **两次 join**，Windows 上会把分隔符归成 `\`，而生产是一次 join
        //    一个带 `/` 的相对路径（保留 `/`）⇒ 同一个文件两个字符串。
        //    #912 的 windows/cargo test 就是这么红的。
        let want = FsScope::new(&home)
            .resolve("tmp/报告.html")
            .to_string_lossy()
            .to_string();
        let got = seen.lock().unwrap().clone();
        assert_eq!(
            got,
            vec![want.clone()],
            "相对路径要拼上 agent 家、且跟 FsScope::resolve 逐字节一致"
        );
        // ⭐ 回给 agent 的也必须是**绝对路径**（它下次要能直接拿去用）
        assert_eq!(v["shown"]["original"], want);
        // 顺带钉住「真拼上了家」—— 不能只拼一半
        assert!(
            want.starts_with(&home.to_string_lossy().to_string()),
            "解出来的路径该以 agent 的家开头：{want}"
        );
    }

    /// ⚠️ **绝对路径不许被动**（加前缀 / 改写 = 擅自改用户的意图）。
    #[tokio::test]
    async fn absolute_path_is_left_untouched() {
        // ⚠️ 用运行时临时目录，不写死 `/` 开头 —— 它在 Windows 上不是绝对路径
        let abs = std::env::temp_dir()
            .join("legion-show-abs.html")
            .to_string_lossy()
            .to_string();
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let rec = seen.clone();
        let tool = LegionShowTool::with_shower(&LegionScope::bare("/home/adai"), move |p| {
            rec.lock().unwrap().push(p.to_string());
            Ok(fake_shown(p))
        });

        let args = serde_json::json!({ "path": abs }).to_string();
        call(&tool, &args).await;

        assert_eq!(
            seen.lock().unwrap().as_slice(),
            [abs],
            "绝对路径不该被动一个字节"
        );
    }

    /// ⭐ **负向对照**：相对路径打不开时，报错必须说清「按什么解的」。
    ///
    /// 否则 agent 看到「文件不存在：/…/tmp/x.html」会以为**文件没写成功** ——
    /// 然后重写 / 换路径 / 报告写失败，三条都是错的方向，而且都不会自愈。
    #[tokio::test]
    async fn relative_path_failure_says_what_base_it_used() {
        let home = std::env::temp_dir().join("legion-show-home");
        let tool = LegionShowTool::with_shower(&LegionScope::bare(&home), |p| {
            Err(DocError::Io(format!("文件不存在：{p}")))
        });

        let err = tool
            .call(r#"{"path":"tmp/nope.html"}"#)
            .await
            .expect_err("打不开必须报错")
            .to_string();

        assert!(err.contains("相对路径"), "要说出这是相对路径：{err}");
        assert!(err.contains("家目录"), "要说出基准是家目录：{err}");
        let resolved = FsScope::new(&home)
            .resolve("tmp/nope.html")
            .to_string_lossy()
            .to_string();
        assert!(
            err.contains(&resolved),
            "要把解出来的绝对路径说出来（要包含 {resolved}）：{err}"
        );
    }

    /// ⚠️ 绝对路径失败时**不**加那段解释 —— 跟它无关，加了是噪音。
    #[tokio::test]
    async fn absolute_path_failure_has_no_base_explanation() {
        let abs = std::env::temp_dir()
            .join("legion-show-nope.html")
            .to_string_lossy()
            .to_string();
        let tool = LegionShowTool::with_shower(&LegionScope::bare("/home/adai"), |p| {
            Err(DocError::Io(format!("文件不存在：{p}")))
        });

        let args = serde_json::json!({ "path": abs }).to_string();
        let err = tool
            .call(&args)
            .await
            .expect_err("打不开必须报错")
            .to_string();

        assert!(!err.contains("相对路径"), "绝对路径不该提相对路径：{err}");
        assert!(!err.contains("家目录"), "绝对路径不该提家目录：{err}");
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
    ///
    /// 记的是 `(agent_id, 原件, 可写件)` —— 最后一格是 #943 那个 P0 的命门，
    /// 必须被断言看到，不能只看「叫了一次」。
    #[derive(Default)]
    struct FakePresenter {
        calls: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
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
        fn present(&self, agent_id: &str, shown: &ShowResult) -> Result<(), String> {
            self.calls.lock().unwrap().push((
                agent_id.to_string(),
                shown.original.clone(),
                shown.editing.clone(),
            ));
            match &self.fail_with {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            }
        }
    }

    fn embedded_shown(path: &str) -> ShowResult {
        ShowResult {
            mode: ShowMode::Embedded,
            kind: document::viewers::resolve(path).id,
            original: path.to_string(),
            editing: None,
            pages: None,
            annotations: Vec::new(),
            external: None,
        }
    }

    /// 造一份「PDF 打开了副本」的结果 —— `mode: Inline` + `editing: Some(副本)`。
    fn inline_shown(path: &str, copy: &str) -> ShowResult {
        ShowResult {
            mode: ShowMode::Inline,
            kind: document::viewers::ViewerId::Pdf,
            original: path.to_string(),
            editing: Some(copy.to_string()),
            pages: Some(3),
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
            [("t1".to_string(), "/tmp/report.html".to_string(), None)],
            "界面那边要收到（agent_id, 原件, 可写件）三个值"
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

    /// ⚠️ **外部模式不走 present** —— 那条路浏览器窗口已经开了，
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

    /// ⭐⭐ **PDF（`Inline`）也必须叫界面，而且要把副本路径带上**（#956）。
    ///
    /// 这条守的是两个**都已发生过**的错（它们是同一段代码的两半）：
    ///
    /// | 漏了什么 | 用户看到什么 |
    /// |---|---|
    /// | 只认 `Embedded`，`Inline` 不叫界面 | agent 说「已开在用户能看见的地方」，**屏幕上什么都没发生** |
    /// | 叫了，但只给一个路径 | 右栏拿**原件**当可写件 ⇒ 标注写进用户文件（#943 换条路重演）|
    ///
    /// ⚠️ 为么它会漏：PDF 以前走 `External`，core 自己开窗口，所以
    /// 「不叫界面」曾经是**对的**。改成右栏后那句话就变成了 bug ——
    /// 而测试当时只钉了 `Embedded`，谁也没去问「那 Inline 呢」。
    #[tokio::test]
    async fn inline_mode_presents_the_copy_path_too() {
        let p = FakePresenter::ok();
        let scope = LegionScope::bare("/tmp").with_agent("t1");
        let tool = LegionShowTool::with_shower(&scope, |path| {
            Ok(inline_shown(path, "/tmp/legion-docs/副本.pdf"))
        })
        .with_presenter(p.clone() as Arc<dyn document::DocPresenter>);

        let v = call(&tool, r#"{"path":"/tmp/a.pdf"}"#).await;

        assert_eq!(
            p.calls.lock().unwrap().as_slice(),
            [(
                "t1".to_string(),
                "/tmp/a.pdf".to_string(),
                Some("/tmp/legion-docs/副本.pdf".to_string())
            )],
            "PDF 要叫界面，且可写件必须是**副本**不是原件"
        );
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("右栏"), "要告诉 agent 它开在哪：{msg}");
        assert!(
            !msg.contains("已开在用户能看见的地方"),
            "不能再用外部那句含糊话：{msg}"
        );
    }

    /// ⚠️ **PDF 且没界面时**也要如实说「没界面」，不能说「已打开」。
    #[tokio::test]
    async fn inline_without_presenter_says_so_instead_of_lying() {
        let tool = LegionShowTool::with_shower(&LegionScope::bare("/tmp"), |path| {
            Ok(inline_shown(path, "/tmp/legion-docs/副本.pdf"))
        });

        let v = call(&tool, r#"{"path":"/tmp/a.pdf"}"#).await;

        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("没有界面"), "要说清「没界面」：{msg}");
        assert!(!msg.contains("已打开"), "不能说自己打开了：{msg}");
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
