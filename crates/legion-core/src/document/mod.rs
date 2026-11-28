//! **文档域** —— PDF 标注的读与写（供 `legion_show` 使用）。
//!
//! ## ⭐ 为什么标注存「PDF 标准标注」而不是私有 JSON（2026-10-17 实测）
//!
//! | | 私有 JSON | PDF 标准标注 |
//! |---|---|---|
//! | 用户在 Edge / Acrobat 里标的 | ❌ 进不来 | ✅ 我们读得到 |
//! | 我们标的，别人打开 | ❌ 看不到 | ✅ 他们都看得到 |
//! | 真相在哪 | **两份**（文件 + 我们的 JSON，要对账） | **文件本身** |
//!
//! ⇒ 符合「**能推导的别存**」：标注已经是文件的一部分，再存一份就是第二份真相。
//!
//! ## ⚠️ 两个实测出来的坑（都是「不报错、只是结果不对」）
//!
//! 1. **`/Contents` 可能是 UTF-16BE 带 BOM**（`\xFE\xFF` 开头）。
//!    当 UTF-8 读会得到乱码 —— 中文标注全都要走这条解码路。
//! 2. **不需要写 `/AP` appearance stream** —— 渲染器（Edge / MuPDF）自己会合成高亮。
//!    （实测：只写 `/Rect` + `/QuadPoints` + `/C`，Edge 和 MuPDF 都能正常显示。）
//!
//! ## 为什么读写在 Rust 而不是前端
//!
//! 文件 IO 在这里一次做完，**只把标注 JSON 传给前端** ——
//! 28MB 的 PDF 来回过 IPC 是没必要的（渲染用 asset URL，不经过 IPC）。

pub mod annotations;
/// ⭐ **当前展示的文档** + 编辑副本管理。
///
/// 状态住 Rust（读平台状态的一方必须在进程内）；
/// 一律开副本（谁要写，谁拿副本）。
pub mod shown;
/// ⭐ **viewer 注册表** —— 「文件类型 → 用什么渲染」的**唯一一张表**（#918）。
///
/// 别在别处再写 `ends_with(".pdf")` —— 加格式只改 `viewers` 模块的表。
pub mod viewers;

// ══════════════════════════════════════════════════════════════
// ⭐ `legion_show` 的**语义层** —— tool 执行体调这里，界面也调这里
// ══════════════════════════════════════════════════════════════
//
// 为什么单独一层：`legion_show` 不是"打开一个文件"那么简单，它有三条规矩
// （一律开副本 / 状态住进程内 / 读回要现读文件），把这三条写在一个函数里，
// **agent 和界面走同一条路** —— 不会出现"界面读的是副本、agent 读的是原件"。

/// ⭐ `legion_show({path})` 的结果 —— 也直接是 tool 的返回形状。
///
/// ## ⚠️ 为什么是**一个结构体 + mode**，不是两个类型的枚举
///
/// 前端拿到的必须是**同一个形状**（它只按 `mode` 分支），否则 IPC 契约要写两遍。
/// 而且 agent 读起来也更省事：`pages` 也有、`external` 也有，
/// **空的那个字段表示"这次不适用"**，不是错误。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
// ⚠️ camelCase：前端契约用的就是 camelCase
#[serde(rename_all = "camelCase")]
pub struct ShowResult {
    /// 怎么呈现的：`inline` / `embedded`（右栏）/ `external`（外部浏览器窗口）
    pub mode: ShowMode,
    /// ⭐ **这份文件由哪个 viewer 渲染** —— 跨语言契约点（见 `viewers::ViewerId`）。
    ///
    /// 为什么放这里而不是让前端再问一次 `docInfo`：
    /// `show_in()` **已经算过一遍 `resolve()` 了**，再让前端算第二遍就是
    /// 两个真相源 —— 而且前端算不了（它不认识后缀表，判据在 Rust 侧）。
    pub kind: viewers::ViewerId,
    /// 用户的原件（**我们永不动它**）
    pub original: String,

    // ── mode == inline 时有值（PDF）──
    /// ⭐ **该读写的那份**（副本）。用户要留，自己另存为。
    ///
    /// `external` 模式下是 `None` —— HTML 不需要副本（我们不改它）。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub editing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub pages: Option<u32>,
    /// 副本上的标注（`external` 模式 = 空）
    #[serde(default)]
    pub annotations: Vec<DocAnnotation>,

    // ── mode == external 时有值（HTML 等）──
    /// 已经起来的浏览器窗口（CDP 端口等）
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub external: Option<crate::browser::OpenedBrowser>,
}

/// 哪种文档错误不该让 `show` 失败（换一条路还能展示）。
///
/// 判据：**"解析不了"是能力问题，"文件不存在"是用户问题** ——
/// 前者退回右栏的「看不了」，后者必须如实报错。
fn is_parse_failure(e: &DocError) -> bool {
    matches!(e, DocError::Open(_))
}

/// 「文件存不存在」的**唯一裁决点** —— 三条呈现路径进来都得先问它。
///
/// ⚠️ **为什么收成一个函数**（2026-11-24，#956）：
/// 这段检查原来在 `show_embedded` / `show_external` 里**各抄了一份**，
/// 而 `show_inline`（PDF）**没有** —— 它靠 `annotations::info` 的 IO 错误兜着。
/// 以前 PDF 走的是 `show_external`，那份拷贝正好替它挡了；
/// 现在 PDF 改走 `show_inline`，缺的那份立刻露出来：
/// agent 看到的是「文件读写失败：No such file or directory (os error 2)」，
/// 而不是「文件不存在：/path」—— 它不知道该去改路径。
///
/// 抓到它的是 `show_tool_e2e::missing_file_is_reported_to_the_agent`（真装配链）。
fn ensure_exists(path: &str) -> DocResult<()> {
    if !std::path::Path::new(path).is_file() {
        return Err(DocError::Io(format!("文件不存在：{path}")));
    }
    Ok(())
}

/// ⭐ **打开一份文件给用户看** —— `legion_show({path})` 的**唯一入口**。
///
/// ## ⭐ 分流决策在这里（不在前端、不在壳里）
///
/// | 类型 | 走哪 | 为什么 |
/// |---|---|---|
/// | **PDF** | `mode: inline`（内置 viewer）+ 开副本 | 要**标注**：我们控制写入时机。<br>⚠️ 实测：Edge 里画的标注**不自动保存**（原文件 md5 都不变，只在内存） |
/// | **其余全部**（html / md / 代码 / 图片 / 纯文本 / 未知） | `mode: embedded`（⭐ **右栏文档 app**） | 用户看的时候还要能聊天、能引句。<br>html 是真 Chromium 渲染（样式不漏），其余由前端按 `kind` 选组件 |
///
/// ⚠️ 这张表是从 `viewers` 模块的 `mode` 列抄过来的 —— **真相在那边**，
/// 这里只是让人不用跳文件就能看懂。改表时两边一起看。
///
/// ⚠️ **为什么这个决策必须在 core**：
/// agent 调 tool **不经过前端** —— 它直接调这个函数。
/// 如果决策写在前端（"先问 showMode 再决定调哪条命令"），
/// **agent 那条路就是断的**（它会拿 HTML 去解析 PDF，然后报错）。
///
/// 前端只做一件事：看 `mode`，决定把结果呈现成 viewer 还是"已在 XX 里打开"。
pub fn show(original_path: &str) -> DocResult<ShowResult> {
    show_in(original_path, std::path::Path::new(shown::COPY_ROOT))
}

/// 同上，但**副本根目录可注入**（测试用 —— 不往真的 `/tmp/legion-docs` 写）。
pub fn show_in(original_path: &str, copy_root: &std::path::Path) -> DocResult<ShowResult> {
    // ⭐ **一律右栏，不再弹外部窗口**（煊 2026-11-23：「我不想留外部模式了」）。
    //
    // 判据在 `viewers` 的表里 —— **这里是唯一的分流点**，不再散判。
    //
    // | 表的 `mode` | 走哪 | 为什么 |
    // |---|---|---|
    // | `Inline`（PDF） | [`show_inline`] | 要**开副本 + 读写标注**，唯一碰文件的类型 |
    // | `Embedded`（html / md / 图片 / 纯文本 / 看不了） | [`show_embedded`] | 只把路径交给界面，**不碰文件** |
    // | `External` | [`show_external`] | ⚠️ **表里已经没有类型走这条** —— 保留给「用户自己点按钮」那个入口（#914 ②）|
    //
    // ⚠️ 顺序依赖：`mode` 改成右栏和「PDF 开副本」**必须同一次改**。
    //    只改前者 ⇒ 右栏拿到原件、`editing` 也等于原件 ⇒ 标注写进原件
    //    （那是 #943 那个 P0 换条路重演）。
    match viewers::resolve(original_path).mode {
        ShowMode::Inline => show_inline(original_path, copy_root),
        ShowMode::Embedded => show_embedded(original_path),
        ShowMode::External => show_external(original_path),
    }
}

/// 这份文件是不是我们往里栖的 HTML（`.html` / `.htm`）。
///
/// ⚠️ 只看后缀、不读内容。判据在 `viewers` 模块的表 —— 这里只是**取名**（口径薄封装）。
pub fn is_html(path: &str) -> bool {
    viewers::resolve(path).id == viewers::ViewerId::SandboxedHtml
}

/// ⭐ **右栏文档 app 那条路** —— **不碰文件**，只把「给用户看这份」这件事交给宿主。
///
/// ## 为什么这里返回成功、而不是自己 emit 事件
///
/// core 不认识前端、不认识 Tauri。它只把结果说清（`mode: embedded`）；
/// 「怎么变成用户眼前的一个面板」由调用方（`legion_show` 工具）经
/// [`DocPresenter`] 交给宿主。
///
/// ⚠️ **为什么仍然先掘一次文件存不存在**：外面的 `present` 只能把路径递给界面，
/// 界面拿到一个不存在的路径会显示「读不到」，而 agent 以为自己展示成功了。
/// 那种「静默半成功」比直接报错贵得多。
pub fn show_embedded(original_path: &str) -> DocResult<ShowResult> {
    show_embedded_as(original_path, viewers::resolve(original_path).id)
}

/// [`show_embedded`] 的**指定 viewer** 版本。
///
/// 只有一个真实调用者：`show_inline` 解析失败时退回「看不了」页 ——
/// 那时后缀仍是 `.pdf`，照着后缀算会得到 `Pdf`，而前端会拿 pdf.js
/// 去读一份**解析不了**的文件。
///
/// ⚠️ 不为它写第二份实现：`show_embedded` 就是「kind 按后缀算」的那一个特例。
pub fn show_embedded_as(original_path: &str, kind: viewers::ViewerId) -> DocResult<ShowResult> {
    ensure_exists(original_path)?;
    // ⭐ **记下「现在展示的是这份」**（issue #910 发现 2）。
    //
    // 以前这里一个字不写 ⇒ 空参 `legion_show()` 永远说「没有在展示」，
    // 而工具 desc 明写着「不传 = 读回当前展示的是哪份」—— 承诺兼现不了。
    //
    // ⚠️ `editing` / `pages` 给 `None`：HTML 我们**不开副本、不读标注**，
    //    编一个副本路径就等于把“从来没有的东西”说成有（第二份真相）。
    shown::set_shown(shown::ShownDoc {
        original: original_path.to_string(),
        editing: None,
        pages: None,
        mode: ShowMode::Embedded,
        kind,
    });
    Ok(ShowResult {
        mode: ShowMode::Embedded,
        kind,
        original: original_path.to_string(),
        editing: None,
        pages: None,
        annotations: Vec::new(),
        external: None,
    })
}

/// ⭐ **宿主怎么把「给用户看一份文件」变成用户真能看见的东西**（2026-11-23）。
///
/// ## 为什么需要这一层（不直接让工具开浏览器）
///
/// `legion_show` 是 agent 调的工具，**它不经过前端**。要让用户"真看到"，
/// 必须有人在**用户的界面那边**把面板打开。工具层不知道宿主是什么（Tauri / 命令行 / 测试），
/// ⇒ 把这个动作收窄成一个 trait，由装配层注入。
///
/// ## ⚠️ 返回值不是形式主义
///
/// 界面没接上（无头测试 / 老的壳）时必须**说得出口**：
/// 否则工具会向 agent 报「已开在用户能看见的地方」，而用户什么都没看见 ——
/// 那是「静默半成功」，比报错贵得多。
///
/// ⚠️ **`agent_id` 要带上**：「哪个 agent 展的」决定了界面要不要切/开右栏
/// （用户正在看 t2 时，t1 展一份文档不该改 t2 的布局）。
pub trait DocPresenter: Send + Sync {
    /// 把这份文件展示给用户。
    ///
    /// - `Ok(())` = 界面已经接下了（**不保证渲染成功** —— 读文件是界面自己做的）
    /// - `Err(why)` = 界面没接上，`why` 是**给人看的一句话**
    ///
    /// ⚠️ **为什么交整个 `ShowResult` 而不只给一个路径**（2026-11-24，#956）：
    /// 界面要知道的不止「是哪份」，还有「**该往哪份上写**」（`editing` = PDF 的副本）。
    /// 那个副本是 core 在 `show_inline()` 里开的 —— 前端算不出，也不该算第二遍。
    /// 只给 `path` 的话界面只能拿原件当可写件，那就是 #943 那个 P0（标注写进用户文件）。
    fn present(&self, agent_id: &str, shown: &ShowResult) -> Result<(), String>;
}

/// ⭐ **内置 viewer 那条路**：开副本 + 读标注 + 记状态。
///
/// 谁是它唯一的生产调用者：`show_in` 里 `viewers` 表算出 `mode == Inline` 的那一档
/// （目前只有 PDF）。
pub fn show_inline(original_path: &str, copy_root: &std::path::Path) -> DocResult<ShowResult> {
    ensure_exists(original_path)?;

    let info = match annotations::info(original_path) {
        Ok(i) => i,
        // ⚠️ 解析失败（"这个我们解析不了"）⇒ **退回右栏的「看不了」**，别直接失败。
        //    例：一份加密 PDF / 一个伪装成 .pdf 的 HTML。
        //    但"文件不存在"不在此列 —— 那种必须如实报错。
        //
        // ⚠️ 2026-11-24 改：以前退回的是**外部窗口**（弹个浏览器给你看）——
        //    那正是这个 issue 要去掉的行为。现在退回右栏白页 + 「看不了」。
        //    而且 `kind` 要**强制**成 `Unsupported`：后缀仍是 `.pdf`，
        //    照着后缀会算出 `Pdf` ⇒ 前端挂 pdf.js 去读一份解析不了的文件。
        Err(e) if is_parse_failure(&e) => {
            return show_embedded_as(original_path, viewers::ViewerId::Unsupported)
        }
        Err(e) => return Err(e),
    };

    let editing = shown::copy_for_edit(original_path, copy_root).map_err(DocError::Io)?;
    let editing_str = editing.to_string_lossy().to_string();
    let annots = annotations::read(&editing_str)?;

    shown::set_shown(shown::ShownDoc {
        original: info.path.clone(),
        editing: Some(editing_str.clone()),
        pages: Some(info.pages),
        mode: ShowMode::Inline,
        kind: viewers::ViewerId::Pdf,
    });

    Ok(ShowResult {
        mode: ShowMode::Inline,
        kind: viewers::ViewerId::Pdf,
        original: info.path,
        editing: Some(editing_str),
        pages: Some(info.pages),
        annotations: annots,
        external: None,
    })
}

/// ⭐ **外部浏览器窗口那条路** —— **直通**，绕开展示决策。
///
/// ## 两个语义，两个调用者
///
/// | 调用者 | 含义 |
/// |---|---|
/// | `show_in` 的 `ShowMode::External` 分支 | ⚠️ 表里**已经没有类型走这里**（全部右栏） |
/// | **`open_in_browser` IPC 命令**（#914 ②） | 用户在右栏点「在浏览器打开」—— **他自己要的** |
///
/// 后者是**直通**：它不走 `show_in` 那个 `match resolve().mode`。
/// 走了的话 pdf/md 会被算成 `Inline`/`Embedded` ⇒ 又回到右栏 ⇒ 按钮点了「什么都不发生」。
/// 这正是 #914 ② 里「绕开 resolve 的展示决策」那句话的意思。
///
/// 两档 URL:
/// - `OurViewer`（pdf / md）⇒ `http://127.0.0.1:PORT/doc?file=…&token=…`（**我们的 viewer**，
///   md 才有渲染；`file://` 在浏览器里是源码）
/// - `Browser`（html / 图片 / 文本）⇒ `file://`（浏览器自己渲染）
///
/// 两种 URL：
/// | renderer | 打开什么 | 谁渲染 |
/// |---|---|---|
/// | `OurViewer`（pdf/md） | `http://127.0.0.1:PORT/doc?file=…&token=…` | 我们的 viewer |
///   （⚠️ 路由是 `/doc` 不是 `/view` —— 后者被根目录的 `view.html` 占了，见 `router.rs`）
/// | `Browser`（html/其他） | `file:///…` | 浏览器自己 |
pub fn show_external(original_path: &str) -> DocResult<ShowResult> {
    // 先把"文件不存在"挡掉 —— 否则浏览器会开一个空白页，比报错难查
    ensure_exists(original_path)?;

    let target = match renderer_for(original_path) {
        Renderer::OurViewer => crate::local_server::url_for(original_path).ok_or_else(|| {
            DocError::External(
                "本地 HTTP server 没起来（宿主还没 init）⇒ 打不开我们的 viewer。\n\
                 退回办法：这是集成问题，不是用户问题。"
                    .to_string(),
            )
        })?,
        Renderer::Browser => original_path.to_string(),
    };

    let opts = crate::browser::OpenOptions::url(target).window_size(1100, 950);
    let opened = crate::browser::open(opts).map_err(|e| match e {
        // 文件不存在 ⇒ 保留"是用户的问题"这个语义
        crate::browser::BrowserError::BadTarget(m) => DocError::Io(m),
        other => DocError::External(other.to_string()),
    })?;

    // ⭐ **开成功了才记**（issue #910 发现 2）—— 失败那次不该把状态改成它。
    //
    // 跟 `show_embedded` 同一条理：md / 其他类型也是「给用户看了某份」，
    // 空参读回必须说得出来。只是这一路**没有副本、没有标注**（`editing: None`）。
    shown::set_shown(shown::ShownDoc {
        original: original_path.to_string(),
        editing: None,
        pages: None,
        mode: ShowMode::External,
        kind: viewers::resolve(original_path).id,
    });

    Ok(ShowResult {
        mode: ShowMode::External,
        kind: viewers::resolve(original_path).id,
        original: original_path.to_string(),
        editing: None,
        pages: None,
        annotations: Vec::new(),
        external: Some(opened),
    })
}

/// 这个文件该用**哪种方式**展示给用户。
///
/// ## 为什么按类型分（不是瞎猜，是"两种文件只有一种可行做法"）
///
/// ⚠️ **真相在 `viewers::resolve()` 的 `mode` 列**，这段只是摘要：
///
/// | 类型 | 走哪 | 为什么 |
/// |---|---|---|
/// | **PDF** | `Inline`（内置 viewer + pdf.js） | 要**标注**：我们控制写入时机，用户标完立刻落盘。<br>⚠️ 实测：Edge 里画的标注**不自动保存**（原文件 mtime/md5 都不变，只在内存） |
/// | **其余全部** | `Embedded`（右栏） | HTML 的价值就在样式，而右栏那个 iframe 就是真 Chromium 渲染，样式一样不少，还不把用户踢出 legion；md / 代码 / 图片 / 纯文本由前端按 `kind` 选组件 |
/// | （无） | `External` | 没有类型走这条了 —— 留给 #914 ②「用户自己点按钮」那个入口 |
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShowMode {
    /// 内置 viewer（能标注）
    Inline,
    /// ⭐ **右栏的文档 app** —— **除 PDF 以外全走这条**（html / md / 代码 / 图片 / 纯文本 / 看不了）：
    /// 不弹浏览器窗口，用户在当前窗口的右栏里看，选中一段可以直接引用进输入框。
    ///
    /// ⚠️ 跟 [`Self::Inline`] 的区别不是「嵌不嵌」而是**标注**：
    /// `Inline` 会开副本、读写 PDF 标准标注；`Embedded` **不碰文件**。
    Embedded,
    /// 外部浏览器窗口（`--app`，干净无边框）
    External,
}

/// 这份文件该由**谁**渲染（纯函数，可单测）。
///
/// | 类型 | 谁渲染 | 为什么 |
/// |---|---|---|
/// | `.pdf` | **我们的 viewer** | pdf.js + 标注（Edge 自带的存不住标注） |
/// | `.md` | **我们的 viewer** | ⚠️ 实测：Edge 把 `.md` 当**纯文本**显示源码，不渲染 |
/// | `.html` / 其他 | **浏览器自己** | 浏览器渲染 HTML 是它的本职，我们别抢 |
///
/// ⚠️ 这张表**不决定"内置还是外部"** —— 那个判据在 `viewers` 表的 `mode` 列。
/// 它只决定**外部窗口打开的是哪种 URL**：
/// 我们的 viewer（`http://127.0.0.1:PORT/doc?file=…`）还是 `file://`。
///
/// ⚠️ 而且**目前没有任何类型的 `mode` 是 `External`** —— 所以这个函数眼下
/// 只服务「用户自己点按钮用系统程序打开」那个入口（#914 ②），不服务 `legion_show`。
pub fn renderer_for(path: &str) -> Renderer {
    // 判据在 `viewers` 模块的表 —— 这里只把表里那一列拿出来。
    viewers::resolve(path).renderer
}

/// 谁来渲染这份文件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renderer {
    /// 我们自己的 viewer 页面（PDF / Markdown）—— 经本地 HTTP server
    OurViewer,
    /// 浏览器原生渲染（HTML / 图片 / 其他）—— 直接 `file://`
    Browser,
}

/// ⚠️ 兼容旧名（`show_mode_for`）：`OurViewer` 走外部 viewer，`Browser` 也走外部浏览器。
///
/// 两种都返回 `External` —— 因为**内置 viewer 不再被 `legion_show` 使用**。
/// 保留 `ShowMode` 是因为 `ShowResult.mode` 还要表达"这次是怎么展示的"，
/// 将来若 server 起不来退回内置，`Inline` 仍然有用。
pub fn show_mode_for(path: &str) -> ShowMode {
    // 判据在 `viewers` 模块的表 的 `mode` 列（**过渡列**，见那个模块的注释）。
    viewers::resolve(path).mode
}

/// ⭐ **读回当前展示的文档**（`legion_show()` 空参数）。
///
/// ⚠️ **必须现读文件，不能缓存**：用户可能在别的阅读器里改过标注，
/// 缓存就是第二份真相（违反「文件本身是真相」）。
/// 实测读一次 28MB 文件的标注约 20ms —— 成本可接受。
///
/// 返回 `None` = 当前没有在展示文档（agent 该如实说"没有"，别瞎编）。
///
/// ⭐ **三种展示方式都记、都读得回来**（2026-11-23，issue #910 发现 2）：
///
/// | 记的 `mode` | 返回什么 | `annotations` |
/// |---|---|---|
/// | `Inline`（PDF） | 带副本路径 + 现读副本上的标注 | ✅ 真读 |
/// | `Embedded`（HTML） | 只有原件路径 | `[]` |
/// | `External`（md / 其他） | 只有原件路径 | `[]` |
///
/// ⚠️ 后两种返回的 `annotations: []` 意思是**「这个模式没有标注这个能力」**，
/// 不是「这份文件里一个标注都没有」（同 `legion_account` 的 0 vs 不知道）。
/// 要拿标注得走 `Inline` 那条（PDF）。
pub fn read_current() -> DocResult<Option<ShowResult>> {
    let Some(cur) = shown::current() else {
        return Ok(None);
    };
    let shown::ShownDoc {
        original,
        editing,
        pages,
        mode,
        kind,
    } = cur;
    match mode {
        ShowMode::Inline => {
            // ⚠️ 不编一个空串副本：`inline` 却没有副本路径 = 内部状态坏了，该说出来
            let editing = editing.ok_or_else(|| {
                DocError::Open("内部状态不一致：记的是 inline，却没有副本路径".to_string())
            })?;
            let annots = annotations::read(&editing)?;
            Ok(Some(ShowResult {
                mode: ShowMode::Inline,
                kind,
                original,
                editing: Some(editing),
                pages,
                annotations: annots,
                external: None,
            }))
        }
        // 右栏 HTML / 外部窗口：**没有副本、没有标注**，只有「是哪份」
        mode => Ok(Some(ShowResult {
            mode,
            kind,
            original,
            editing: None,
            pages,
            annotations: Vec::new(),
            external: None,
        })),
    }
}

use serde::{Deserialize, Serialize};

/// 标注类别（只列我们关心的；其余读完忽略）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnnotationKind {
    /// 高亮 —— **语义最精确**：`QuadPoints` 是按行分段的矩形
    Highlight,
    /// 下划线
    Underline,
    /// 删除线
    StrikeOut,
    /// 手绘墨迹 —— 只有笔画坐标，**「圈住了谁」只能猜**（实测不可靠）
    Ink,
    /// 便签批注（有纯文字内容，没有图形）
    Text,
    /// 方框 / 矩形
    Square,
    /// 自由文本
    FreeText,
}

impl DocAnnotation {
    /// 所有矩形**合并后的外接框** `[x0, y0, x1, y1]`（左上原点）。
    ///
    /// 供「按纵向位置排序」「判断点落在哪」这类只需要一个框的场合用。
    /// ⚠️ 画图/命中判定请用 `rects`（外接框会把跨行选区的中间空隙也框进去）。
    pub fn bbox(&self) -> [f32; 4] {
        bbox_of(&self.rects)
    }
}

/// 一组矩形 → 外接框。空集返回全零（调用方自己判空）。
pub fn bbox_of(rects: &[[f32; 4]]) -> [f32; 4] {
    if rects.is_empty() {
        return [0.0; 4];
    }
    let mut b = rects[0];
    for r in &rects[1..] {
        b[0] = b[0].min(r[0]);
        b[1] = b[1].min(r[1]);
        b[2] = b[2].max(r[2]);
        b[3] = b[3].max(r[3]);
    }
    b
}

impl AnnotationKind {
    /// PDF `/Subtype` → 我们的枚举。不认识的返回 `None`（⇒ 忽略）。
    pub fn from_pdf_name(name: &str) -> Option<Self> {
        match name {
            "Highlight" => Some(Self::Highlight),
            "Underline" => Some(Self::Underline),
            "StrikeOut" => Some(Self::StrikeOut),
            "Ink" => Some(Self::Ink),
            "Text" => Some(Self::Text),
            "Square" => Some(Self::Square),
            "FreeText" => Some(Self::FreeText),
            _ => None,
        }
    }

    pub fn as_pdf_name(self) -> &'static str {
        match self {
            Self::Highlight => "Highlight",
            Self::Underline => "Underline",
            Self::StrikeOut => "StrikeOut",
            Self::Ink => "Ink",
            Self::Text => "Text",
            Self::Square => "Square",
            Self::FreeText => "FreeText",
        }
    }
}

/// 一条标注（**坐标一律用「左上原点、y 向下」**，跟界面一致）。
///
/// ⚠️ PDF 原生坐标是**左下原点、y 向上** —— 转换在 `annotations` 里做（需要页高）。
/// 前端不该知道这件事（那是格式转换，不是业务）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocAnnotation {
    /// 在文件里的唯一标识（PDF 对象号），前端拿它当列表 key。
    /// ⚠️ 只在同一个文件版本内稳定（重写文件后新对象会重新编号）。
    #[serde(default)]
    pub id: String,
    /// 页码（**1 起**）
    pub page: u32,
    pub kind: AnnotationKind,
    /// ⭐ 几何：**一个标注可以有多个矩形**（`[x0, y0, x1, y1]`，左上原点）。
    ///
    /// 一段**跨行**的选区在 PDF 里是**一条** `/Highlight` 挂多个 `QuadPoints`，
    /// 每行一个矩形 —— 不是 N 条独立标注（那样列表里会出现 N 条一模一样的条目）。
    ///
    /// ⚠️ **没有 `rect`（外接框）字段**：它能从 `rects` 推出来（`bbox()`），
    ///    存了就多一份要对账的真相（判据见 AGENTS.md「能推导的别存」）。
    pub rects: Vec<[f32; 4]>,
    /// 标注里的文字 —— 用户的批注，或 agent 写进去的说明。
    /// 用户「选文字标记」时，这里存的就是**选中的那段文字**（⇒ agent 不用 OCR）。
    #[serde(default)]
    pub content: String,
    /// 手绘笔画（只有 `Ink` 有）：`[[[x,y],...], ...]` 每笔一层。
    #[serde(default)]
    pub strokes: Vec<Vec<[f32; 2]>>,
    /// 谁标的：`""` = 人（Edge/阅读器里手动画的），`"legion:agent"` = agent 写的。
    #[serde(default)]
    pub author: String,
}

/// 一份文档的基本信息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocInfo {
    /// 绝对路径
    pub path: String,
    /// 显示名（文件名）
    pub name: String,
    /// 页数（`md` / 非 PDF = 0）
    pub pages: u32,
    /// 字节数
    pub size: u64,
    /// 文件类型 —— ⭐ **viewer id**（`pdf` / `markdown` / `sandboxedHtml` /
    /// `image` / `plainText` / `unsupported`），**viewer 靠它选渲染器**。
    ///
    /// 值域就是 [`viewers::ViewerId::as_str`] —— 前端 `VIEWERS[id]` 那张表
    /// 拿这个字符串索引，`DocInfo.kind` 是**跨语言契约点**。
    ///
    /// ⚠️ 这个字段曾经只存在于前端契约和 mock 里（#918 第 0 步）：
    /// `contract.ts` 写着「Tauri 那条路不返回它 ⇒ 缺省按 pdf」、
    /// `mock-adapter.ts` 自己算了一个返回 —— mock 绿、真机缺，
    /// 结果 md 在真机上连 `docInfo` 都过不去。别再让它变成可选的。
    ///
    /// ⚠️ 它曾经是 `DocKind`（三档 `pdf|md|other`）。那个类型删了：
    /// 「other」分不出图片和 docx，前端没法分流（#918 第 2 步）。
    pub kind: viewers::ViewerId,
}

/// 这份文件归哪个 viewer（纯函数，只看后缀）。
///
/// ⚠️ **判据不在这里** —— 在 [`viewers::resolve`] 那张表。这里只做转发，
/// 留个名字是因为 `kind_of` 是契约字段的语义名（“这个文件是什么”）。
pub fn kind_of(path: &str) -> viewers::ViewerId {
    viewers::resolve(path).id
}

/// 要新增的一条高亮。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewHighlight {
    /// 页码（1 起）
    pub page: u32,
    /// 每行的矩形（左上原点）—— 一段跨行的选区会有多个
    pub rects: Vec<[f32; 4]>,
    /// 选中的文字（存进 `/Contents`，agent 直取，不用 OCR）
    pub text: String,
    /// 谁标的（agent 调用时传 `legion:agent`）
    #[serde(default)]
    pub author: String,
}

/// 文档域的错误。
#[derive(Debug)]
pub enum DocError {
    Io(String),
    /// 文件打不开 / 不是 PDF
    Open(String),
    /// 页码越界
    BadPage {
        page: u32,
        pages: u32,
    },
    /// 没有任何有效矩形
    NoRects,
    /// 外部浏览器窗口开不起来（找不到浏览器 / 启动失败 / CDP 超时）
    External(String),
}

impl std::fmt::Display for DocError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(s) => write!(f, "文件读写失败：{s}"),
            Self::Open(s) => write!(f, "打不开 PDF：{s}"),
            Self::BadPage { page, pages } => write!(f, "页码 {page} 越界（共 {pages} 页）"),
            Self::NoRects => write!(f, "没有有效的矩形（选区为空？）"),
            Self::External(s) => write!(f, "打不开外部窗口：{s}"),
        }
    }
}

impl std::error::Error for DocError {}

pub type DocResult<T> = Result<T, DocError>;
