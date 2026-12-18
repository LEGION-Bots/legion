//! ⭐ **viewer 注册表** —— 「文件类型 → 用什么渲染」的**唯一一张表**（#918）。
//!
//! ## 为什么需要它
//!
//! 在这之前，同一个判断散在六处：
//!
//! | 位置 | 判什么 |
//! |---|---|
//! | `document/mod.rs` `is_html()` | `.html/.htm` |
//! | `document/mod.rs` `renderer_for()` | `.pdf/.md` → `OurViewer`，其余 `Browser` |
//! | `document/mod.rs` `show_mode_for()` | `is_html` → `Embedded`，其余 `External` |
//! | `document/mod.rs` `show_in()` | 再 `if is_html` 一次 |
//! | `DocApp.svelte` | 再一份 `isHtmlPath`（#918 第 3 步收） |
//! | `ViewerApp.svelte` | `kind === "md"` —— ✅ **已收**（第 2 步，改走 `viewerFor(id)`）|
//!
//! 加一个格式要同时改六处，忘一处就是**静默错**：不报错，只是行为不对。
//!
//! ## 进度（#918）
//!
//! - 第 0 步 ✅ `DocInfo.kind` 真返回（#919）
//! - 第 1 步 ✅ 立表、八处判据收成一处（#922）
//! - 第 2 步 ✅ `kind` 换成 viewer id + 前端 `VIEWERS[id]` 表（本文件 + `viewer-registry.ts`）
//! - 第 3 步 ⬜ 右栏 `DocApp` 按 id 分流（#914 的白页 / 图片 / 纯文本落在这一步）
//!
//! ## 形状（QuickLook 式插件策略的简化版）
//!
//! 系统不知道文件怎么显示，只知道「谁注册了这类文件」。我们不需要动态加载插件
//! （没有第三方生态，做出来纯是攻击面），要的只是**判据只有一处、加一行就够**。
//!
//! ⚠️ **一个格式只该有一个答案**。QuickLook 有多候选是因为它有插件生态，
//! 我们没有 —— 所以这里没有优先级竞争，表里命中哪行就是哪行。
//!
//! ## 两个「过渡列」，别当成设计
//!
//! `ViewerSpec::mode` 和 `ViewerSpec::renderer` 记的是**今天实际怎么展**：
//!
//! - `mode`：只有 HTML 是 `Embedded`（右栏），其余 `External`。#914 会把
//!   pdf / md 这两行改成 `Embedded` —— **改这一列，不是加 if**。
//! - `renderer`：`OurViewer` 的两个（pdf / md）意味着「我们有一个 viewer 页面
//!   渲染它」。#914 之后外部窗口只剩「用户点按钮」这一个入口，这列可能整列消失。
//!
//! 现在它们的价值是：**把散落的 if 收成一张可见的表**，行为零变化。

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{Renderer, ShowMode};

/// viewer 的唯一标识 —— ⭐ **跨语言契约点**。
///
/// 前端有一张 `VIEWERS[id] → 组件` 的第二层表（#918 第 2 步），靠这个字符串索引。
/// Rust 不认识 Svelte 组件，前端不认识后缀映射，`id` 是唯一的对接面。
///
/// ⭐ **`Unsupported` 不是「没有 viewer」，它就是一个 viewer** —— 它和 pdf、md
/// 走完全同一条路，没有特殊分支（没有特殊分支，就不会有「这条分支忘了改」）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ViewerId {
    /// 沙箱里的 HTML 报告（报告的价值在样式，不能降级成纯文本）
    SandboxedHtml,
    /// PDF —— 唯一能标注的
    Pdf,
    /// Markdown 源码（浏览器只显示源码不渲染，所以必须我们自己来）
    Markdown,
    /// 源码 / 配置（2026-11-28）—— 带行号 + 语法高亮，**不是** IDE：
    /// 只读一份文件，没有目录树、没有跳转、没有编辑。
    ///
    /// ⚠️ 「浏览一个仓库」这件事**定案不做**：那等于自己造 IDE。真需要看
    /// 跨文件差异时走 show diff（同一个组件，diff 就是一种带高亮的文本），
    /// 而不是长出一棵文件树。
    Code,
    /// Word 文档（2026-11-28）—— 纯前端 `docx-preview` 渲染成 DOM。
    ///
    /// ⚠️ **只认 `.docx`，不认 `.doc`**：后者是 OLE 复合二进制（Word 97-2003），
    /// 跟 `.docx` 的 OOXML 是两种完全不同的容器，`docx-preview` 读不了。
    /// 老 `.doc` 继续落 `Unsupported` —— 那是**诚实的边界**，不是漏了。
    Docx,
    /// PowerPoint（2026-11-28）—— `@aiden0z/pptx-renderer` 渲染成 DOM。
    ///
    /// ⚠️ **只认 `.pptx`，不认 `.ppt`**：后者是 OLE 复合二进制（PowerPoint 97-2003），
    /// 跟 `.pptx` 的 OOXML 是两种容器，`pptx-renderer` 读不了。
    /// `.ppsx`（放映版）/ `.pptm`（宏）也不在这里 —— 没验过就不能因为「看起来像」写进来。
    Pptx,
    /// Excel 表格（2026-11-28）—— 纯前端 `exceljs` 读成**网格**，不是纸面。
    ///
    /// ⚠️ **表格没有「页」这个概念**。硬给 xlsx 套纸张分页，做出来是错的 ——
    /// Excel 自己的「分页预览」是按打印设置切的，跟屏幕上看的表格没关系。
    /// 所以这一档**故意不用**纸面外壳（`--doc-surface`）和 `page-fit.ts`，
    /// 用的是网格 + 自己的横向滚动。这是设计，不是漏做。
    ///
    /// ⚠️ **只认 `.xlsx`，不认 `.xls`**：后者是 Excel 97-2003 的 OLE 复合二进制，
    /// `exceljs` 明确不支持。`.xlsm`（宏）/ `.xlsb`（二进制工作簿）/ `.csv`
    /// 也不在这里 —— csv 走 `PlainText`（它本来就是个文本文件）。
    Xlsx,
    /// 图片 —— 浏览器天生会显示
    Image,
    /// 视频文件（2026-12-16）—— 交给我们自己的 `MediaView`（`<video controls>`）。
    ///
    /// ⚠️ 只认「`<video>` 真能解的容器」（`VIDEO_EXTS`）。`.mov` / `.mkv` /
    /// `.avi` / `.wmv` / `.flv` 扩展名像视频，容器 Chromium 不解 —— 继续落
    /// `Unsupported`，卡片上给「用系统程序打开」的出口。
    Video,
    /// 音频文件（2026-12-16）—— 同 `Video` 一个组件，只是建 `<audio controls>`。
    Audio,
    /// 3D 模型（`.glb`，2026-12-19）—— 前端 `ModelView.svelte` 用 three.js 渲染。
    ///
    /// ⚠️ **只认 `.glb`**（glTF 的二进制单文件容器：网格 + 贴图都在一个 buffer 里）。
    /// `.gltf`（JSON + 外部 `.bin` / 贴图）、`.fbx` / `.obj` 都不在这里 ——
    /// 我们只读被 show 的那一份文件的字节，外部相对 URI 拉不到；
    /// 要展示 `.fbx` 的 agent 自己先转成 `.glb`（煊 2026-12-19 定的口径）。
    Model,
    /// 纯文本 —— `<pre>` 就够
    PlainText,
    /// legion 真看不了（docx / 二进制 / 未知）
    Unsupported,
}

impl ViewerId {
    /// 前端 `VIEWERS[id]` 用来索引的字符串。
    ///
    /// ⚠️ **改这个值等于改跨语言契约** —— 前端那张表会整行失配（然后静默落进
    /// `unsupported`，看起来「只是显示不出来」）。要改就两边一起改。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SandboxedHtml => "sandboxedHtml",
            Self::Pdf => "pdf",
            Self::Markdown => "markdown",
            Self::Code => "code",
            Self::Docx => "docx",
            Self::Pptx => "pptx",
            Self::Xlsx => "xlsx",
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Model => "model",
            Self::PlainText => "plainText",
            Self::Unsupported => "unsupported",
        }
    }
}

/// 所有 viewer id —— **给 serde 反序列化和测试遍历用**。
///
/// ⚠️ 这是**变体清单的第二份**（第一份是 [`ViewerId::as_str`] 的 match）。
/// 加变体时 `as_str` 的 match 会 non-exhaustive 编译报错提醒你，
/// 但这里的漏写**不会**报错 —— 所以 `serde_round_trips_via_as_str` 遍历它，
/// 再加一条 `registered_ids_are_all_known` 钉住「表里出现的 id 都在这张清单里」。
pub const ALL: &[ViewerId] = &[
    ViewerId::SandboxedHtml,
    ViewerId::Pdf,
    ViewerId::Markdown,
    ViewerId::Code,
    ViewerId::Docx,
    ViewerId::Pptx,
    ViewerId::Xlsx,
    ViewerId::Image,
    ViewerId::Video,
    ViewerId::Audio,
    ViewerId::Model,
    ViewerId::PlainText,
    ViewerId::Unsupported,
];

/// ⚠️ **序列化走 [`ViewerId::as_str`]，不 derive `rename_all`。**
///
/// 为什么：`#[serde(rename_all = "camelCase")]` 今天**恰好**能让
/// `SandboxedHtml → "sandboxedHtml"`、`PlainText → "plainText"` 全部对上 ——
/// 那是巧合，不是契约。哪天加一个变体对不上，就得两边各改一次，
/// 忘一处前端整行失配（而且静默落进 `unsupported`）。
///
/// 手写 impl 之后**只有 `as_str` 一个真相源**，测试钉着 serde 输出 == `as_str`。
impl Serialize for ViewerId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ViewerId {
    /// 认不出的字符串**报错，不兜底成 `unsupported`**。
    ///
    /// 兜底会让「契约漂了」表现为「这个文件显示不出来」，而报错会当场指出
    /// 是哪个值不认识 —— 静默半成功比明确失败贵得多。
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        ALL.iter()
            .copied()
            .find(|id| id.as_str() == raw)
            .ok_or_else(|| {
                serde::de::Error::custom(format!(
                    "未知 viewer id：{raw:?}（合法值：{}）",
                    ALL.iter()
                        .map(|i| i.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })
    }
}

/// 一行注册项：文件落到哪个 viewer + 今天怎么展。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewerSpec {
    pub id: ViewerId,
    /// ⚠️ **过渡列**：今天这份文件怎么展示（见模块注释）
    pub mode: ShowMode,
    /// ⚠️ **过渡列**：外部窗口打开哪种 URL（见模块注释）
    pub renderer: Renderer,
}

/// 图片后缀。
const IMAGE_EXTS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".svg", ".avif", ".heic", ".ico",
];

/// 源码 / 配置后缀 —— 走 [`ViewerId::Code`]（行号 + 语法高亮 + 不折行）。
///
/// ## ⚠️ 这里只管「是不是代码」，不管「认不认识它的语法」
///
/// 前端那张表（`src/lib/code/lang.ts`）决定用哪种语言着色。认不出 = **不着色
/// 但照样显示**（行号、等宽、不折行都在）—— 降级不是丢内容。
///
/// 为什么不在 Rust 侧按「hljs 认不认识」筛：那就等于让 core 认识 highlight.js，
/// 而且加一门语言要同时动两边。判据只有一条：**这是人写的、按行组织的文本**。
///
/// ⚠️ **不许出现在别行**（`.md` / `.html` / `.svg` 已经在前面几行）——
/// `no_duplicate_extension_across_rows` 守着：同一个后缀出现在两行，
/// 「命中哪行」就变成隐形的优先级。
///
/// ⚠️ 顺序**只是分组，不是优先级**（表里命中第一行就返回，而这一行本身是同一档）：
/// 语言 → 脚本 → 前端 → 样式/数据/配置 → 补丁。
/// （不写行内分类注释：`cargo fmt` 会把它们当成上一行的尾注释，读起来正好错位。）
const CODE_EXTS: &[&str] = &[
    ".rs", ".go", ".py", ".java", ".kt", ".kts", ".swift", ".c", ".h", ".cc", ".cpp", ".cxx",
    ".hpp", ".hxx", ".cs", ".rb", ".php", ".lua", ".dart", ".scala", ".m", ".mm", ".sh", ".bash",
    ".zsh", ".fish", ".ps1", ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs",
    ".svelte", ".vue", ".css", ".scss", ".less", ".sql", ".json", ".jsonc", ".json5", ".toml",
    ".yaml", ".yml", ".ini", ".conf", ".cfg", ".xml", ".plist", ".diff", ".patch",
];

/// Word 文档后缀 —— 走 [`ViewerId::Docx`]（`docx-preview` 在右栏渲染成 DOM）。
///
/// ⚠️ **只有 `.docx`**。`.doc`（Word 97-2003 的 OLE 复合文档）、`.docm`
/// （宏文档）、`.dotx`（模板）都**不在这里** —— 它们要么是另一种容器，
/// 要么没验过。没验过的后缀不能因为「看起来像」就写进来：写进来的后果是
/// 用户点开一份 `.doc` 得到一个空右栏，而不是一句「看不了」。
const DOCX_EXTS: &[&str] = &[".docx"];

/// PowerPoint 后缀 —— 走 [`ViewerId::Pptx`]（`@aiden0z/pptx-renderer` 在右栏渲染成 DOM）。
///
/// ⚠️ **只有 `.pptx`**。理由同 `DOCX_EXTS`：`.ppt` 是 OLE 复合二进制，
/// `.ppsx` / `.pptm` / `.potx` 没验过。没验过的后缀不写进来 ——
/// 写进来就是「点开得到空右栏」，而不是一句「看不了」。
const PPTX_EXTS: &[&str] = &[".pptx"];

/// Excel 后缀 —— 走 [`ViewerId::Xlsx`]（`exceljs` 读成 `<table>` 网格）。
///
/// ⚠️ **只有 `.xlsx`**。`.xls` 是 OLE 复合二进制，`exceljs` 不支持（会抛
/// 「不是一个 zip」），假装能读的后果是用户点开一份老表格得到一句 zip 术语。
/// `.xlsm` / `.xlsb` 同理没验过。`.csv` 不在这里 —— 它是纯文本，`TEXT_EXTS` 已经接了。
const XLSX_EXTS: &[&str] = &[".xlsx"];

/// 视频后缀 —— 走 [`ViewerId::Video`]（`<video controls>` 直接套 `assetUrl(path)`）。
///
/// ⚠️ 跟前端 `lib/markdown/video-file.ts` 的 `MEDIA_EXT` 是**两套判据**：
/// 那边判「聊天气泡里这个链接要不要变播放卡」，这边判「右栏交付产物交给哪个
/// viewer」。表要一致，但它们是两个入口 —— 改一边记得看另一边。
///
/// ⚠️ **只收 `<video>` 真能解的容器**。`.mov`（QuickTime）/ `.mkv`（Matroska）/
/// `.avi` / `.wmv` / `.flv` 扩展名像视频，Chromium 不解 ⇒ 一块黑框。没说
/// 出声的落 `Unsupported`（至少有一句实话 + 出口）。
const VIDEO_EXTS: &[&str] = &[".mp4", ".m4v", ".webm", ".ogv"];

/// 音频后缀 —— 走 [`ViewerId::Audio`]（`<audio controls>`）。
///
/// ⚠️ `.ogg` 是**音频**（Vorbis / Opus），`.ogv` 是**视频**（Theora）——
/// Ogg 容器两种都装，扩展名是唯一线索。同 `video-file.ts` 里那条分界。
///
/// ⚠️ `.wma` / `.amr` / `.ape` 不在表里：Chromium 不解。
const AUDIO_EXTS: &[&str] = &[
    ".mp3", ".m4a", ".aac", ".wav", ".flac", ".ogg", ".oga", ".opus",
];

/// 3D 模型后缀 —— 走 [`ViewerId::Model`]（`ModelView.svelte` 里 three.js 渲染）。
///
/// ⚠️ **只收 `.glb`**（2026-12-19 煊定）：glTF 的二进制单文件容器，网格 + 贴图
/// 都在同一个 buffer 里，读一份字节就齐了。`.gltf` 是 JSON + 外部 `.bin` /
/// 贴图（相对 URI），我们只读被 show 的那一份文件，外部资源拉不到 ⇒ 继续落
/// `Unsupported`。`.fbx` / `.obj` / `.stl` 同理不在这里 —— 要展示的 agent
/// 自己先转 `.glb`。
const MODEL_EXTS: &[&str] = &[".glb"];

/// 纯文本后缀。
///
/// ⚠️ 这里列的是「浏览器会当文本显示」的常见后缀。加格式就在这儿加。
/// 不在表里的（`.doc` / `.ppt` / `.xls` 这些 OLE 老格式、各种二进制）
/// 会落到兜底行 —— 那是**有意的**。
const TEXT_EXTS: &[&str] = &[".txt", ".text", ".log", ".csv", ".tsv"];

/// ⭐ **表**。加一个格式 = 这里加一行（#918 的唯一目的，有负向测试守着）。
///
/// ⚠️ **最后一行必须是兜底**（`exts` 为空 = 匹配一切）——
/// 测试 `table_ends_with_fallback` 钉着它。兜底行挪到中间会让后面的行永远不命中。
const TABLE: &[(&[&str], ViewerSpec)] = &[
    (
        &[".html", ".htm"],
        ViewerSpec {
            id: ViewerId::SandboxedHtml,
            mode: ShowMode::Embedded,
            renderer: Renderer::Browser,
        },
    ),
    (
        &[".pdf"],
        ViewerSpec {
            id: ViewerId::Pdf,
            // ⭐ 右栏，**且开副本**（`Inline` = 有副本、能标注）。
            // 2026-11-24 改：以前是 External（弹外部窗口）。
            mode: ShowMode::Inline,
            renderer: Renderer::OurViewer,
        },
    ),
    (
        &[".md", ".markdown"],
        ViewerSpec {
            id: ViewerId::Markdown,
            mode: ShowMode::Embedded,
            renderer: Renderer::OurViewer,
        },
    ),
    (
        CODE_EXTS,
        ViewerSpec {
            id: ViewerId::Code,
            // 右栏（能边看边聊）+ 不弹外部窗口
            mode: ShowMode::Embedded,
            // 「我们的 viewer 页面」只有 pdf / md 两档；代码走前端组件
            renderer: Renderer::Browser,
        },
    ),
    (
        DOCX_EXTS,
        ViewerSpec {
            id: ViewerId::Docx,
            // 右栏（能边看边聊）+ 不弹外部窗口
            mode: ShowMode::Embedded,
            // 我们自己的 viewer 页面只有 pdf / md；docx 走前端组件（同 code）
            renderer: Renderer::Browser,
        },
    ),
    (
        PPTX_EXTS,
        ViewerSpec {
            id: ViewerId::Pptx,
            // 右栏（能边看边聊）+ 不弹外部窗口
            mode: ShowMode::Embedded,
            // 同 docx / code：走前端组件，不是「我们的 viewer 页面」
            renderer: Renderer::Browser,
        },
    ),
    (
        XLSX_EXTS,
        ViewerSpec {
            id: ViewerId::Xlsx,
            // 右栏（能边看边聊）+ 不弹外部窗口
            mode: ShowMode::Embedded,
            // 同 docx / pptx / code：走前端组件，不是「我们的 viewer 页面」
            renderer: Renderer::Browser,
        },
    ),
    (
        IMAGE_EXTS,
        ViewerSpec {
            id: ViewerId::Image,
            mode: ShowMode::Embedded,
            renderer: Renderer::Browser,
        },
    ),
    (
        VIDEO_EXTS,
        ViewerSpec {
            id: ViewerId::Video,
            // 右栏（能边看边聊）+ 不弹外部窗口 —— 同 image / xlsx
            mode: ShowMode::Embedded,
            // 走前端 `MediaView` 组件，不是「我们的 viewer 页面」
            renderer: Renderer::Browser,
        },
    ),
    (
        AUDIO_EXTS,
        ViewerSpec {
            id: ViewerId::Audio,
            mode: ShowMode::Embedded,
            renderer: Renderer::Browser,
        },
    ),
    (
        MODEL_EXTS,
        ViewerSpec {
            id: ViewerId::Model,
            // 右栏（能边看边聊）+ 不弹外部窗口 —— 同 image / xlsx
            mode: ShowMode::Embedded,
            // 走前端 `ModelView` 组件，不是「我们的 viewer 页面」
            renderer: Renderer::Browser,
        },
    ),
    (
        TEXT_EXTS,
        ViewerSpec {
            id: ViewerId::PlainText,
            mode: ShowMode::Embedded,
            renderer: Renderer::Browser,
        },
    ),
    // ── 兜底：必须最后 ──
    (
        &[],
        ViewerSpec {
            id: ViewerId::Unsupported,
            mode: ShowMode::Embedded,
            renderer: Renderer::Browser,
        },
    ),
];

/// 这份文件归哪个 viewer（纯函数：**只看后缀，不读内容**）。
///
/// 大小写无关。命中第一行就返回 —— 所以**顺序有意义**，
/// 测试 `no_duplicate_extension_across_rows` 守着「同一个后缀不会出现在两行」。
pub fn resolve(path: &str) -> ViewerSpec {
    let lower = path.to_ascii_lowercase();
    for (exts, spec) in TABLE {
        // 空 exts = 兜底，匹配一切
        if exts.is_empty() || exts.iter().any(|e| lower.ends_with(e)) {
            return *spec;
        }
    }
    // ⚠️ 到不了：TABLE 最后一行是兜底。真到了说明有人把兜底删了 ——
    //    测试 `table_ends_with_fallback` 会先红，不用等到这里。
    TABLE
        .last()
        .expect("viewer 表不能为空：至少要有兜底那一行")
        .1
}

/// 表里出现的所有 viewer id（去重）—— 给前端对账测试用（#918 第 2 步）。
pub fn registered_ids() -> Vec<ViewerId> {
    let mut ids = Vec::new();
    for (_, spec) in TABLE {
        if !ids.contains(&spec.id) {
            ids.push(spec.id);
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ 兜底必须在最后一行，且 `exts` 为空。
    ///
    /// 挪到中间 ⇒ 后面的行永远不命中（静默）；删掉 ⇒ 未知格式无处可去。
    #[test]
    fn table_ends_with_fallback() {
        let (exts, spec) = TABLE.last().expect("表不能为空");
        assert!(exts.is_empty(), "最后一行必须是兜底（exts 空）");
        assert_eq!(spec.id, ViewerId::Unsupported);
    }

    /// 同一行里后缀唯一，且**都以点开头、全小写**。
    ///
    /// ⚠️ 大写后缀（`.PNG`）是死行 —— `resolve` 先 `to_ascii_lowercase`，永远匹配不到，
    /// 但表看起来「注册了」。这是最容易犯又最难发现的错。
    #[test]
    fn extensions_are_lowercase_and_dotted() {
        for (exts, _) in TABLE {
            for e in *exts {
                assert_eq!(*e, e.to_ascii_lowercase(), "后缀必须小写：{e}");
                assert!(e.starts_with('.'), "后缀必须以点开头：{e}");
                assert!(
                    !e.trim_start_matches('.').contains('.'),
                    "后缀不该带点：{e}"
                );
            }
        }
    }

    /// 一个后缀只能出现在一行 —— 否则「命中哪行」由顺序决定，是隐形的优先级。
    #[test]
    fn no_duplicate_extension_across_rows() {
        let mut seen = std::collections::BTreeSet::new();
        for (exts, spec) in TABLE {
            for e in *exts {
                assert!(
                    seen.insert(*e),
                    "后缀 {e} 出现在两行（第二行是 {:?}）",
                    spec.id
                );
            }
        }
    }

    /// 每个 id 只该有一份「今天怎么展」的定义 —— 同一个 id 出现在两行，
    /// 说明表里有两条互相矛盾的事实（第二份实现）。
    #[test]
    fn each_id_appears_once() {
        let mut seen = std::collections::BTreeSet::new();
        for (_, spec) in TABLE {
            assert!(seen.insert(spec.id), "{:?} 在表里出现了两次", spec.id);
        }
    }

    /// id 字符串唯一（前端靠它索引，撞了就是静默错配）。
    #[test]
    fn id_strings_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for id in registered_ids() {
            assert!(seen.insert(id.as_str()), "id 字符串撞了：{}", id.as_str());
        }
    }

    /// 序列化输出与 `as_str()` **一字不差**，且能往返。
    ///
    /// 为什么单拎一条：`/api/docInfo` 的 `kind` 字段走 serde，而 `router::kind_of`
    /// 走 `as_str()` —— 两边要是漂了，同一个文件在两条 API 上会报不同的类型
    /// （前端一张表对不上，又变成静默错）。
    ///
    /// ⚠️ 改这条测试前先想：它守的是「**只有一份真相**」，不是「serde 能跑」。
    #[test]
    fn serde_round_trips_via_as_str() {
        for id in ALL {
            let json = serde_json::to_string(id).unwrap();
            assert_eq!(
                json,
                format!("\"{}\"", id.as_str()),
                "{id:?} 两个真相源不一致"
            );
            let back: ViewerId = serde_json::from_str(&json).unwrap();
            assert_eq!(back, *id, "{id:?} 往返丢了");
        }
    }

    /// 表里出现的每个 id 都得在 [`ALL`] 里 —— 否则它序列化出去、反序列化不回来。
    ///
    /// （`ALL` 是变体清单的手写副本，`as_str` 的 match 有编译器守着，它没有。）
    #[test]
    fn registered_ids_are_all_known() {
        for id in registered_ids() {
            assert!(ALL.contains(&id), "{id:?} 在表里但不在 ALL 里");
        }
    }

    /// 不认识的字符串**报错**，不静默兜底成 `unsupported`。
    #[test]
    fn unknown_id_is_a_loud_error() {
        // 老契约的 "other" 现在必须炸 —— 前端要是没跟上，当场就知道
        let err = serde_json::from_str::<ViewerId>("\"other\"")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("未知 viewer id"),
            "错误信息得说清是什么：{err}"
        );
        assert!(err.contains("other"), "错误信息得带上那个坏值：{err}");
    }

    /// ⭐ 代码后缀落到 `code` 档，且**不影响**原来是别档的那几个。
    ///
    /// 第二条断言是重点：`.html` 还是「渲染成网页」、`.md` 还是 markdown ——
    /// 它们长得像源码，但用户期望的是**成品**。把 `.html` 塞进代码档是
    /// 「看起来更专业」的退步（报告类文件从此只剩源码可看）。
    #[test]
    fn code_extensions_resolve_to_code() {
        for p in [
            "/tmp/a.rs",
            "/tmp/A.RS",
            "/tmp/a.tsx",
            "/tmp/a.py",
            "/tmp/a.json",
            "/tmp/a.toml",
            "/tmp/a.yml",
            "/tmp/a.diff",
            "/tmp/带 空格/的 文件.go",
        ] {
            assert_eq!(resolve(p).id, ViewerId::Code, "{p}");
        }
        // 负向：这三种**不许**被代码档抢走
        assert_eq!(resolve("/tmp/a.html").id, ViewerId::SandboxedHtml);
        assert_eq!(resolve("/tmp/a.md").id, ViewerId::Markdown);
        assert_eq!(resolve("/tmp/a.txt").id, ViewerId::PlainText);
    }

    /// 未知后缀落兜底，不 panic。
    ///
    /// ⚠️ 2026-11-28：`.docx` 从这条里拿掉了（它现在是 `Docx` 档）。
    /// 换成 `.doc` —— **老 Word 格式仍然看不了**，这条现在钉的是一个更值钱的边界：
    /// `.doc`（OLE 复合二进制）跟 `.docx`（OOXML）不是一回事，
    /// `docx-preview` 读不了它。哪天有人把 `.doc` 也塞进 `DOCX_EXTS`，这里会红。
    ///
    /// 同一天 `.pptx` 升到 `Pptx` 档，`.ppt` / `.ppsx` / `.pptm` / `.potx`
    /// 一并钉在这里 —— 它们长得像，但没一个验过。
    ///
    /// 2026-11-28 再加一条：`.xlsx` 升到 `Xlsx` 档后，**`.xls` 仍在这里** ——
    /// 它是 OLE 复合二进制，`exceljs` 明确不支持（抛的是一句 zip 术语）。
    /// 哪天有人把 `.xls` 塞进 `XLSX_EXTS`，这里会红。
    #[test]
    fn unknown_falls_back_to_unsupported() {
        for p in [
            "/tmp/a.doc",
            "/tmp/a.docm",
            "/tmp/a.ppt",
            "/tmp/a.PPT",
            "/tmp/a.ppsx",
            "/tmp/a.pptm",
            "/tmp/a.potx",
            "/tmp/a.xls",
            "/tmp/a.XLS",
            "/tmp/a.xlsm",
            "/tmp/a.xlsb",
            "/tmp/a",
            "/tmp/a.xyz",
            "",
            "/tmp/报告",
        ] {
            assert_eq!(resolve(p).id, ViewerId::Unsupported, "{p}");
        }
    }

    /// Word 文档落 `docx` 档，而且**大小写无关**（`.DOCX` 也得认）。
    #[test]
    fn docx_resolves_to_docx() {
        for p in ["/tmp/a.docx", "/tmp/a.DOCX", "/tmp/带 空格/的 文件.docx"] {
            let spec = resolve(p);
            assert_eq!(spec.id, ViewerId::Docx, "{p}");
            // 右栏渲染：agent 调 show 进来也得是 embedded，不然人看不到
            assert_eq!(spec.mode, ShowMode::Embedded, "{p}");
        }
    }

    /// PowerPoint 落 `pptx` 档，大小写无关。
    ///
    /// ⚠️ 别以为 `.pptx` 会被代码档抢走 —— `.xml` 在 `CODE_EXTS` 里，
    /// 但 `.pptx` 不是 `.xml`，后缀匹配是 `ends_with` 整段比，不是包含。
    #[test]
    fn pptx_resolves_to_pptx() {
        for p in ["/tmp/a.pptx", "/tmp/a.PPTX", "/tmp/带 空格/的 演示.pptx"] {
            let spec = resolve(p);
            assert_eq!(spec.id, ViewerId::Pptx, "{p}");
            assert_eq!(spec.mode, ShowMode::Embedded, "{p}");
        }
    }

    /// Excel 表格落 `xlsx` 档，大小写无关。
    ///
    /// ⚠️ 同时钉两条**不该被它抢走**的：`.csv` 是纯文本（`PlainText`），
    /// `.xls` 是 OLE 二进制（`Unsupported`）—— 三个都带「x」，含义完全不同。
    #[test]
    fn xlsx_resolves_to_xlsx() {
        for p in ["/tmp/a.xlsx", "/tmp/a.XLSX", "/tmp/带 空格/的 表格.xlsx"] {
            let spec = resolve(p);
            assert_eq!(spec.id, ViewerId::Xlsx, "{p}");
            // 右栏渲染：agent 调 show 进来也得是 embedded，不然人看不到
            assert_eq!(spec.mode, ShowMode::Embedded, "{p}");
        }
        // 负向：这两个不许被 xlsx 档抢走
        assert_eq!(resolve("/tmp/a.csv").id, ViewerId::PlainText);
        assert_eq!(resolve("/tmp/a.xls").id, ViewerId::Unsupported);
    }

    /// 视频落 `video` 档，大小写无关；**`.mov` / `.mkv` 仍然落兜底**（Chromium 不解）。
    #[test]
    fn video_resolves_to_video() {
        for p in [
            "/tmp/a.mp4",
            "/tmp/A.MP4",
            "/tmp/a.m4v",
            "/tmp/a.webm",
            "/tmp/a.ogv",
        ] {
            let spec = resolve(p);
            assert_eq!(spec.id, ViewerId::Video, "{p}");
            assert_eq!(spec.mode, ShowMode::Embedded, "{p}");
        }
        // ⚠️ 扩展名像视频、容器不解的必须继续落兜底（不是「看起来像就写进来」）
        for p in [
            "/tmp/a.mov",
            "/tmp/a.MKV",
            "/tmp/a.avi",
            "/tmp/a.wmv",
            "/tmp/a.flv",
        ] {
            assert_eq!(resolve(p).id, ViewerId::Unsupported, "{p}");
        }
    }

    /// 音频落 `audio` 档，大小写无关；`.ogg` 是音频、`.ogv` 是视频（只差一个字母）。
    #[test]
    fn audio_resolves_to_audio() {
        for p in [
            "/tmp/a.mp3",
            "/tmp/A.MP3",
            "/tmp/a.m4a",
            "/tmp/a.aac",
            "/tmp/a.wav",
            "/tmp/a.flac",
            "/tmp/a.ogg",
            "/tmp/a.oga",
            "/tmp/a.opus",
            "/tmp/带 空格/的 录音.wav",
        ] {
            let spec = resolve(p);
            assert_eq!(spec.id, ViewerId::Audio, "{p}");
            assert_eq!(spec.mode, ShowMode::Embedded, "{p}");
        }
        // ⚠️ 只差一个字母的 `.ogv` 必须是视频那一档 —— 归错了点开就是一块空盒
        assert_eq!(resolve("/tmp/a.ogv").id, ViewerId::Video);
        // 负向：Chromium 不解的三种仍然看不了
        for p in ["/tmp/a.wma", "/tmp/a.amr", "/tmp/a.ape"] {
            assert_eq!(resolve(p).id, ViewerId::Unsupported, "{p}");
        }
    }

    /// 模型落 `model` 档，大小写无关；**`.gltf` / `.fbx` 仍然落兜底**
    /// （2026-12-19 定：只收 `.glb` 单文件）。
    #[test]
    fn model_resolves_to_model() {
        for p in ["/tmp/a.glb", "/tmp/A.GLB", "/tmp/带 空格/的 模型.glb"] {
            let spec = resolve(p);
            assert_eq!(spec.id, ViewerId::Model, "{p}");
            assert_eq!(spec.mode, ShowMode::Embedded, "{p}");
        }
        // ⚠️ 这些长得像 3D、但我们不拆单文件以外的资源 —— 必须继续落兜底
        for p in [
            "/tmp/a.gltf",
            "/tmp/a.fbx",
            "/tmp/a.obj",
            "/tmp/a.stl",
            "/tmp/a.usdz",
        ] {
            assert_eq!(resolve(p).id, ViewerId::Unsupported, "{p}");
        }
    }

    /// 表里每一行都真的能被命中（没有够不着的死行）。
    #[test]
    fn every_row_is_reachable() {
        for (exts, spec) in TABLE {
            match exts.first() {
                Some(e) => {
                    let probe = format!("/tmp/probe{e}");
                    assert_eq!(resolve(&probe).id, spec.id, "行 {:?} 命中不到", spec.id);
                }
                // 兜底行：拿一个谁都不认的后缀验
                None => {
                    assert_eq!(resolve("/tmp/zzz.qqq").id, spec.id);
                }
            }
        }
    }
}
