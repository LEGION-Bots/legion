//! **「保存文本到用户选的位置」** —— 系统「另存为」对话框 + 落盘（issue #334）。
//!
//! ══════════════════════════════════════════════════════════════
//! 前端为什么做不到
//! ══════════════════════════════════════════════════════════════
//! 浏览器的 `Blob + <a download>` 能**下载**，但下到哪由**浏览器**决定
//! （系统下载目录 + 它自己的命名策略），用户无法选路径。
//! `showSaveFilePicker()` 是 Web API，但 Chromium 在 **webview 里没实现**
//! （Tauri 的 WebView2 / WKWebView 都不给）⇒ 只能过壳。
//!
//! # 为什么落在 `src-tauri`，不落 `legion-core`
//!
//! AGENTS §2：「`src-tauri/` 只放窗口 + IPC 转发，不写业务逻辑」。
//! 这条恰好在边界上 —— 判断依据是 **能力在谁手上**：
//!
//! | 环节 | 谁提供 | 能放 core 吗 |
//! |---|---|---|
//! | 弹出系统「另存为」对话框 | **Tauri 插件** | ❌ core 绝不依赖 tauri |
//! | 把一段字节写到那个路径 | 标准库 `fs::write` | 技术上能，但 core 里没有对应领域模型 |
//!
//! 为一个 `fs::write` 在 core 建 port + trait + 装配，是把「转发」涨成「架构」
//! （而 `pick_files` 也在同一侧，见 `clipboard_cmds.rs`）。⇒ 留在这儿。
//!
//! # 三种结局，三种语义（前端必须能分开）
//!
//! | 结局 | 返回 | 前端该做什么 |
//! |---|---|---|
//! | 用户选了路径、写成功 | `Ok(Some(path))` | 反馈「已保存」 |
//! | 用户点了取消 / 按 Esc | `Ok(None)` | **什么都不做** —— 不是失败 |
//! | 选了只读 / 无权限路径 | `Err(原因)` | 反馈「保存失败」+ 原因 |
//!
//! ⚠️ 「取消」和「写失败」**必须是两种返回值**，不能都折成 `Ok(())` 或都折成 `Err`：
//! - 都当成功 ⇒ 用户取消后界面说「已保存」，**说谎**
//! - 都当失败 ⇒ 用户正常取消被弹「保存失败」，**惊扰**
//!
//! 判据同 `pick_files` 的取消语义，只是这里多了第三条「真失败」。
//!
//! # 编码：UTF-8 无 BOM —— 跟 ① 那条路逐字节一致
//!
//! `fs::write` 写 `&str` 就是 UTF-8 且**不加 BOM**，与前端
//! `new Blob([text], { type: "text/markdown;charset=utf-8" })` 落到盘上的字节相同。
//! ⇒ #334 判据「内容与 ① 完全一致」才有资格成立。
//! ⚠️ 别「顺手加个 BOM 让记事本认」—— 那会让两条出口的内容**不再相同**。

/// 把文本写到 `path`。
///
/// 单独抽出来（而不是内联在命令里）只有一个理由：**这段能单测**。
/// 对话框弹不出来（CI 没有 GUI），但「写不进去要报错」这条必须被守住。
fn write_text(path: &std::path::Path, content: &str) -> Result<(), String> {
    std::fs::write(path, content).map_err(|e| {
        // ⚠️ 带上路径 —— 否则用户只会看到「拒绝访问」，不知道是哪个文件
        format!("写入失败（{}）：{e}", path.display())
    })
}

/// **弹系统「另存为」对话框，把 `content` 写到用户选的路径**。
///
/// ## 为什么 `spawn_blocking`
///
/// `blocking_save_file()` **会阻塞当前线程**直到用户关掉对话框。
/// 本命令是 `async` 的，直接在 async 上下文里阻塞会**把 IPC 线程池占死**
/// （对话框开着的时候，别的命令全排队）—— 同 `pick_files` 的理由。
///
/// ## 默认文件名由前端给
///
/// `legion-turn-<ISO8601>.md` 的规则住在前端（`chat/turn-footer.ts` 的
/// `downloadFileName`）—— 那是「一条事实、两个出口」里的**同一个事实**，
/// 不能在这儿再实现一遍（两处必然漂移）。
#[tauri::command]
pub async fn save_text_file(
    app: tauri::AppHandle,
    content: String,
    suggested_name: String,
    filters: Option<Vec<crate::clipboard_cmds::FileFilter>>,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;

    let picked = tauri::async_runtime::spawn_blocking(move || {
        // ⚠️ 两行不能合成一行：`app.dialog()` 返回的是**临时值**，
        //    `.file()` 借它 —— 合成一行时临时值在语句末就 drop 了，借不到。
        let dialog = app.dialog();
        let mut builder = dialog
            .file()
            .set_title("保存 markdown")
            .set_file_name(suggested_name);
        for f in filters.unwrap_or_default() {
            let exts: Vec<&str> = f.extensions.iter().map(|s| s.as_str()).collect();
            builder = builder.add_filter(&f.name, &exts);
        }
        builder.blocking_save_file()
    })
    .await
    .map_err(|e| format!("保存对话框异常：{e}"))?;

    let Some(file_path) = picked else {
        return Ok(None); // 用户取消 —— 正常操作，不是错误
    };

    let path = file_path
        .into_path()
        .map_err(|e| format!("路径不可用：{e}"))?;

    write_text(&path, &content)?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// 判据 A1：内容原样落盘（含中文、换行、front-matter）。
    #[test]
    fn writes_content_verbatim() {
        let dir = std::env::temp_dir().join(format!("legion-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("turn.md");

        let content = "---\ncreated: 2026-11-15T14:00:00Z\n---\n\n正文。\n第二行。\n";
        write_text(&path, content).expect("应当写入成功");

        let back = std::fs::read_to_string(&path).unwrap();
        assert_eq!(back, content, "落盘内容必须一字不差（判据 A4 的前提）");
        // ⚠️ 无 BOM —— 有 BOM 的话首 3 字节是 EF BB BF，跟 ① 那条路就不一致了
        let bytes = std::fs::read(&path).unwrap();
        assert_ne!(
            &bytes[..3.min(bytes.len())],
            &[0xEF, 0xBB, 0xBF],
            "不许加 BOM"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 判据 A3：写不进去必须 **Err**，不能静默成功。
    ///
    /// 用「父目录不存在」而不是「只读目录」：后者在 Windows 上要靠
    /// 改文件属性、在 root 下还会失效 —— 那是一条会在别的机器上假绿的测试。
    #[test]
    fn missing_parent_is_an_error() {
        let path = Path::new("no-such-dir-legion-334")
            .join("deep")
            .join("a.md");
        let err = write_text(&path, "x").expect_err("父目录不存在必须报错");
        assert!(err.contains("写入失败"), "错误信息要能给人看：{err}");
    }

    /// 判据 A3 第二形态：目标是**目录**时也不能装作写成功。
    #[test]
    fn writing_to_a_directory_is_an_error() {
        let dir = std::env::temp_dir().join(format!("legion-save-dir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(write_text(&dir, "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
