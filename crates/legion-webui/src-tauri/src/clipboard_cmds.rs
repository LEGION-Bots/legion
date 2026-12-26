//! **附件获取的平台原语** —— 剪贴板（文件 / 图片 / 文本）+ 文件选择框。
//!
//! 三件事都是「拿到一个能写进 markdown 的**真实绝对路径**」，所以住同一个文件。
//!
//! ══════════════════════════════════════════════════════════════
//! 为什么必须走 Rust（前端做不到）
//! ══════════════════════════════════════════════════════════════
//! WKWebView 的 `paste` 事件**拿不到**剪贴板里的图片和文件绝对路径：
//!
//! · **文件** —— 浏览器安全模型刻意隐藏本地路径。Finder 复制文件粘贴时，
//!   `paste` 事件可能**连 `DataTransfer.files` 都不给**（桌面 webview 常见），
//!   就算给了也只有 `File` 对象、没有绝对路径。
//! · **图片** —— 截屏到剪贴板里**只有像素，没有路径**（macOS 物理事实：
//!   `«class PNGf»/TIFF/BMP…`，一个 URL 都没有）。`navigator.clipboard.read()`
//!   在 macOS WKWebView 上还不可靠（要授权气泡、经常被拒）。
//! · **文本** —— 同上，`navigator.clipboard.readText()` 在 WKWebView 里会被
//!   静默拒绝，导致 ⌘V 粘纯文本整个失效。
//!
//! ⇒ 三个都绕到 Rust 读原生 pasteboard。跟 hermes-rs-ides 的
//!   `read_clipboard_{files,image,text}` 同一套路（那边 #1086 / #1086b / #1032 踩出来的）。
//!
//! ══════════════════════════════════════════════════════════════
//! 为什么在壳里（不是 legion-core）
//! ══════════════════════════════════════════════════════════════
//! 这是**平台原语**，跟 `os_info` 同类 —— 它没有业务判断，只有「问 OS 要东西」。
//! AGENTS.md §3 的判据是「壳里不许写业务逻辑」，不是「壳里不许有代码」。
//!
//! ⚠️ 剪贴板是**进程级全局单例**（`ClipboardContext::new()` 抓的是系统 pasteboard），
//!    本来也不可能塞进 core 的领域模型里。
//!
//! ══════════════════════════════════════════════════════════════
//! ⚠️ 三个命令的「没东西」语义一律是**正常返回空**，不是报错
//! ══════════════════════════════════════════════════════════════
//! 前端是**三级分流**（文件 → 图片 → 文本），每一级「没有」都要能顺畅落到下一级。
//! 如果「没有」抛成 error，前端就得靠字符串匹配猜哪次失败是正常的 —— 那是脆的。
//! 所以：**`get_files()` 出错 ⇒ 返回空 vec**（hermes #1086 同款处理）。
//! `pick_files` 的「用户点了取消」同理：**空数组，不是错误**。

use clipboard_rs::common::RustImage;
use clipboard_rs::{Clipboard, ClipboardContext};

/// 读剪贴板里的**文件路径列表**（Finder 复制文件 / 拖拽）。
///
/// 跨平台由 `clipboard-rs` 兜住：
/// · macOS  → `NSFilenamesPboardType`
/// · Windows → `CF_HDROP`
/// · Linux  → `text/uri-list`
///
/// ⚠️ **无文件时 `get_files()` 会报错**（Windows 是 OSError 1168「找不到元素」，
/// macOS 是 "no files"）—— 这正是「没有文件」的信号，不是故障。
/// 降级成空 vec，前端判空后落到图片 / 文本分支。
#[tauri::command]
pub fn read_clipboard_files() -> Result<Vec<String>, String> {
    let ctx = ClipboardContext::new().map_err(|e| format!("剪贴板不可用：{e}"))?;
    match ctx.get_files() {
        Ok(files) => Ok(files),
        // 「没有文件」不是错误，是分流依据 —— 见模块注释。
        Err(_) => Ok(vec![]),
    }
}

/// 读剪贴板里的**图片**，落盘成附件文件，返回**绝对路径**。
///
/// 为什么要落盘：`attachment` 的哲学是「引用真实路径」（`attachment.ts` 明写
/// 「插进去的就是磁盘上的那个文件，不落盘不复制」）。但**截图在磁盘上不存在**
/// ⇒ 必须给它造一个可引用的文件，否则卡片没有 href 可存进 markdown。
///
/// ## 落哪儿、谁来清（#1097）
///
/// `~/.legion/attachments/<YYYY-MM-DD>/`，保留期见
/// [`legion_core::attachment_store`]（缺省 30 天，可用
/// `LEGION_ATTACHMENT_KEEP_DAYS` 改）。
///
/// 以前是 `tempfile` 落**系统临时目录** + 「交给 OS 自己清」。实测结果：
/// 103 个唯一贴图里 28 个在某个时点之后就不在了，而且**没人知道是哪一天、
/// 因为什么** —— 把清理权交给 OS 的代价不是「会被清」，是「不可预期、不可解释」。
///
/// ⚠️ 诚实的代价仍然存在：保留期到了之后，**历史消息里的粘贴图会失效**。
/// 这是有意取舍（贴图是缓存，不是用户资产），由渲染侧的
/// `img-fallback.ts`（`attachImageFallback`）兜底成「文件已失效」占位角标，
/// 属**优雅降级**而不是崩。
///
/// ⚠️ `.png` 后缀不能省：`agent` 侧的 vision 工具**按扩展名**认图片。
fn save_paste_png(img: &clipboard_rs::common::RustImageData) -> Result<String, String> {
    use legion_core::attachment_store;

    // ⚠️ 目录与名字都从 `attachment_store` 拿，**不在这里自己拼** ——
    //    日期格式是那边的判据（`is_date_dir_name` 认的形态），
    //    这里拼错一格（`2026_11_27`）就造出一个永远不被清理的目录，且全程不报错。
    let root = legion_core::paths::Roots::detect().attachments();
    let dir = attachment_store::ensure_today_dir(&root)
        .map_err(|e| format!("附件目录创建失败（{}）：{e}", root.display()))?;
    let path = dir.join(attachment_store::new_paste_file_name());
    let path_str = path.to_string_lossy().into_owned();
    // `save_to_path` 按扩展名编码 —— 截图可能是 PNG/JPEG/TIFF，统一落成 png。
    img.save_to_path(&path_str)
        .map_err(|e| format!("图片写盘失败（{path_str}）：{e}"))?;
    Ok(path_str)
}

#[tauri::command]
pub fn read_clipboard_image() -> Result<String, String> {
    let ctx = ClipboardContext::new().map_err(|e| format!("剪贴板不可用：{e}"))?;
    // macOS 侧 `clipboard-rs` 先读 `NSPasteboardTypePNG`，读不到退到
    // `NSImage.TIFFRepresentation` ⇒ 截屏 / 右键「复制图像」两种态都能拿到。
    let img = ctx
        .get_image()
        .map_err(|e| format!("剪贴板里没有图片：{e}"))?;
    save_paste_png(&img)
}

/// 读剪贴板里的**纯文本**。
///
/// ⚠️ **原样返回，不剥引号** —— 剥引号是前端 `asFilePath` 的事
/// （那是「这段文本像不像一个路径」的业务判断，不属于平台原语）。
#[tauri::command]
pub fn read_clipboard_text() -> Result<String, String> {
    let ctx = ClipboardContext::new().map_err(|e| format!("剪贴板不可用：{e}"))?;
    ctx.get_text().map_err(|e| format!("剪贴板里没有文本：{e}"))
}

/// 文件选择框的过滤项 —— 跟前端 `contract.ts` 的 `pickFiles.filters[]` 同形。
#[derive(serde::Deserialize)]
pub struct FileFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

/// 弹**系统文件选择框**，返回选中文件的**绝对路径**（输入框的「＋」按钮）。
///
/// ## 为什么不能走前端 `<input type="file">`
///
/// 它只给 `File` 对象、**不给完整路径**（浏览器安全模型）。
/// 附件卡的哲学是「插进去的就是那个真实文件的路径」（不落盘、不复制）——
/// 没路径这事就成立不了。
///
/// ## 为什么 `spawn_blocking`
///
/// `blocking_pick_files()` **会阻塞当前线程**直到用户关掉对话框。
/// 本命令是 `async` 的，直接在 async 上下文里阻塞会**把 IPC 线程池占死**
/// （对话框开着的时候，别的命令全排队）。
///
/// ## 「取消」= 空数组，不是错误
///
/// 用户点取消 / 按 Esc 时 `blocking_pick_files()` 返回 `None`。
/// 那是**正常操作** ⇒ `Ok(vec![])`。
/// 判据同 `read_clipboard_files`：前端的「没东西」靠判空，不靠 catch。
#[tauri::command]
pub async fn pick_files(
    app: tauri::AppHandle,
    multiple: Option<bool>,
    filters: Option<Vec<FileFilter>>,
) -> Result<Vec<String>, String> {
    use tauri_plugin_dialog::DialogExt;

    let multi = multiple.unwrap_or(true);
    let picked = tauri::async_runtime::spawn_blocking(move || {
        // ⚠️ 两行不能合成一行：`app.dialog()` 返回的是**临时值**，
        //    `.file()` 借它 —— 合成一行时临时值在语句末就 drop 了，借不到。
        let dialog = app.dialog();
        let mut builder = dialog.file().set_title(if multi {
            "选择文件（可多选）"
        } else {
            "选择文件"
        });
        for f in filters.unwrap_or_default() {
            let exts: Vec<&str> = f.extensions.iter().map(|s| s.as_str()).collect();
            builder = builder.add_filter(&f.name, &exts);
        }
        if multi {
            builder.blocking_pick_files()
        } else {
            builder.blocking_pick_file().map(|p| vec![p])
        }
    })
    .await
    .map_err(|e| format!("文件选择框异常：{e}"))?;

    let Some(paths) = picked else {
        return Ok(vec![]); // 取消
    };
    Ok(paths
        .into_iter()
        .filter_map(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect())
}

/// 弹**系统目录选择框**，返回选中目录的**绝对路径**（白板章程表单的「项目目录」）。
///
/// 判断跟 `pick_files` 同一条：`blocking_pick_folder(s)` 阻塞当前线程 ⇒
/// `spawn_blocking`；用户取消 / Esc ⇒ `None` ⇒ 返回 `Ok(vec![])`（正常操作，不是错）。
/// `multiple` 默认 true —— 同 `pick_files`（多选是能力，单选是它的特例）。
///
/// ⚠️ 只回路径文本，**不校验它们存在**；之后目录没了也不管（章程里它就是一段路径文字）。
#[tauri::command]
pub async fn pick_folder(
    app: tauri::AppHandle,
    multiple: Option<bool>,
) -> Result<Vec<String>, String> {
    use tauri_plugin_dialog::DialogExt;

    let multi = multiple.unwrap_or(true);
    let picked = tauri::async_runtime::spawn_blocking(move || {
        // ⚠️ 两行不能合成一行（同 `pick_files`）：`app.dialog()` 是临时值。
        let dialog = app.dialog();
        let builder = dialog.file().set_title(if multi {
            "选择目录（可多选）"
        } else {
            "选择目录"
        });
        if multi {
            builder.blocking_pick_folders()
        } else {
            builder.blocking_pick_folder().map(|p| vec![p])
        }
    })
    .await
    .map_err(|e| format!("目录选择框异常：{e}"))?;

    let Some(paths) = picked else {
        return Ok(vec![]); // 取消 —— 正常操作，不是错误
    };
    Ok(paths
        .into_iter()
        .filter_map(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect())
}
