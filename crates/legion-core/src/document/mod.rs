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

// ══════════════════════════════════════════════════════════════
// ⭐ `legion_show` 的**语义层** —— tool 执行体调这里，界面也调这里
// ══════════════════════════════════════════════════════════════
//
// 为什么单独一层：`legion_show` 不是"打开一个文件"那么简单，它有三条规矩
// （一律开副本 / 状态住进程内 / 读回要现读文件），把这三条写在一个函数里，
// **agent 和界面走同一条路** —— 不会出现"界面读的是副本、agent 读的是原件"。

/// `legion_show({path})` 的结果 —— 也直接是 tool 的返回形状。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShowResult {
    /// 用户的原件（**我们永不动它**）
    pub original: String,
    /// ⭐ **该读写的那份**（副本）。用户要留，自己另存为。
    pub editing: String,
    pub pages: u32,
    /// 这份副本上现有的标注（含用户之前标的、agent 之前标的）
    pub annotations: Vec<DocAnnotation>,
}

/// ⭐ **打开一份文档给用户看**（`legion_show({path})`）。
///
/// 三条规矩都在这里落地：
/// 1. **一律开副本**（原件永不被改）
/// 2. **记进进程内状态**（agent 之后 `legion_show()` 读得到）
/// 3. 标注从**副本**上现读（不是缓存）
pub fn show(original_path: &str) -> DocResult<ShowResult> {
    show_in(original_path, std::path::Path::new(shown::COPY_ROOT))
}

/// 同上，但**副本根目录可注入**（测试用 —— 不往真的 `/tmp/legion-docs` 写）。
pub fn show_in(original_path: &str, copy_root: &std::path::Path) -> DocResult<ShowResult> {
    let info = annotations::info(original_path)?;
    let editing = shown::copy_for_edit(original_path, copy_root).map_err(DocError::Io)?;
    let editing_str = editing.to_string_lossy().to_string();

    let annots = annotations::read(&editing_str)?;

    shown::set_shown(shown::ShownDoc {
        original: info.path.clone(),
        editing: editing_str.clone(),
        pages: info.pages,
    });

    Ok(ShowResult {
        original: info.path,
        editing: editing_str,
        pages: info.pages,
        annotations: annots,
    })
}

/// 这个文件该用**哪种方式**展示给用户。
///
/// ## 为什么按类型分（不是瞎猜，是"两种文件只有一种可行做法"）
///
/// | 类型 | 走哪 | 为什么 |
/// |---|---|---|
/// | **PDF** | 内置 viewer（Svelte + pdf.js） | 要**标注**：我们控制写入时机，用户标完立刻落盘。<br>⚠️ 实测：Edge 里画的标注**不自动保存**（原文件 mtime/md5 都不变，只在内存） |
/// | **HTML** | 外部 `--app` 窗口 | 报告的价值就在样式（KPI 卡片、并排表格、提示框）。<br>塞进 iframe 要处理隔离/脚本/CSP，而且显示不出它该有的样子 |
///
/// 其余类型（md / txt / 未知）⇒ 外部窗口：交给浏览器，它比我们会渲染。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShowMode {
    /// 内置 viewer（能标注）
    Inline,
    /// 外部浏览器窗口（`--app`，干净无边框）
    External,
}

/// 根据路径判断展示方式（纯函数，可单测）。
pub fn show_mode_for(path: &str) -> ShowMode {
    if path.to_ascii_lowercase().ends_with(".pdf") {
        ShowMode::Inline
    } else {
        ShowMode::External
    }
}

/// ⭐ **读回当前展示的文档**（`legion_show()` 空参数）。
///
/// ⚠️ **必须现读文件，不能缓存**：用户可能在别的阅读器里改过标注，
/// 缓存就是第二份真相（违反「文件本身是真相」）。
/// 实测读一次 28MB 文件的标注约 20ms —— 成本可接受。
///
/// 返回 `None` = 当前没有在展示文档（agent 该如实说"没有"，别瞎编）。
pub fn read_current() -> DocResult<Option<ShowResult>> {
    let Some(cur) = shown::current() else {
        return Ok(None);
    };
    let annots = annotations::read(&cur.editing)?;
    Ok(Some(ShowResult {
        original: cur.original,
        editing: cur.editing,
        pages: cur.pages,
        annotations: annots,
    }))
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
    /// 页码（**1 起**）
    pub page: u32,
    pub kind: AnnotationKind,
    /// 外接矩形 `[x0, y0, x1, y1]`（左上原点）
    pub rect: [f32; 4],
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
    /// 页数
    pub pages: u32,
    /// 字节数
    pub size: u64,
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
    BadPage { page: u32, pages: u32 },
    /// 没有任何有效矩形
    NoRects,
}

impl std::fmt::Display for DocError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(s) => write!(f, "文件读写失败：{s}"),
            Self::Open(s) => write!(f, "打不开 PDF：{s}"),
            Self::BadPage { page, pages } => write!(f, "页码 {page} 越界（共 {pages} 页）"),
            Self::NoRects => write!(f, "没有有效的矩形（选区为空？）"),
        }
    }
}

impl std::error::Error for DocError {}

pub type DocResult<T> = Result<T, DocError>;
