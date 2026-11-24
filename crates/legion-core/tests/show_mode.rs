//! ⭐ **`show()` 的分流决策**测试。
//!
//! ## 为什么这组测试重要
//!
//! 分流（PDF→内置 / HTML→外部）**必须在 core** —— 因为 agent 调 tool
//! 不经过前端。如果决策写在前端，agent 那条路是断的：
//! 它会拿 HTML 去解析 PDF，然后报错。
//!
//! ⚠️ 这组测试**不真开浏览器**（那依赖本机装了什么）：
//! `show_mode_for` 是纯函数，直接测它；`show()` 的 external 路径由
//! `examples/browser.rs` 手验。

use legion_core::document::{self, ShowMode};

/// ⭐ **一律右栏**（#914 ①，2026-11-24）。
///
/// ## 这条改过两次，每次都是产品决定变了
///
/// | | 2026-10-18 | 2026-11-23 | **2026-11-24（现在）** |
/// |---|---|---|---|
/// | HTML | 外部 `--app` | 右栏 `Embedded` | 右栏 `Embedded` |
/// | PDF | 外部 | 外部 | ⭐ 右栏 **`Inline`**（开副本 + 标注） |
/// | MD / 图片 / 纯文本 / 看不了 | 外部 | 外部 | ⭐ 右栏 `Embedded` |
/// | 外部窗口 | 全部 | 除 HTML | **一个都不走**（只剩「用户自己点按钮」，#914 ②） |
///
/// ⇒ 判据从「HTML 之外一律 external」再收窄成「**一个 external 都没有**」。
///
/// 不是为了让测试变绿而改 —— 是**产品决定变了**（煊：「我不想留外部模式了」），
/// 判据跟着改。这条在这份文件里已经第三次了，每次都留下上表，别删。
#[test]
fn everything_goes_to_the_dock_now() {
    for p in ["/tmp/a.html", "/tmp/A.HTML", "/tmp/a.htm"] {
        assert_eq!(
            document::show_mode_for(p),
            ShowMode::Embedded,
            "{p} 走右栏（用户看报告时还要能聊天、能引句）"
        );
    }
    // ⭐ PDF 是唯一的 `Inline` —— 只有它要开副本、读标注
    assert_eq!(
        document::show_mode_for("/tmp/a.pdf"),
        ShowMode::Inline,
        "PDF 要副本（否则标注写进原件 —— #943 那个 P0）"
    );
    for p in ["/tmp/a.md", "/tmp/a.markdown", "/tmp/a.txt", "/tmp/a.png"] {
        assert_eq!(
            document::show_mode_for(p),
            ShowMode::Embedded,
            "{p} 也进右栏了 —— 表里不该再有 External"
        );
    }
}

/// 谁渲染 —— 决定外部窗口打开的是**我们的 viewer** 还是 `file://`。
#[test]
fn pdf_and_md_use_our_viewer() {
    for p in ["/tmp/a.pdf", "/tmp/A.PDF", "/tmp/a.md", "/tmp/a.markdown"] {
        assert_eq!(
            document::renderer_for(p),
            document::Renderer::OurViewer,
            "{p}"
        );
    }
}

/// ⚠️ 实测：Edge 把 `.md` 当纯文本显示源码 ⇒ 必须我们渲染。
#[test]
fn markdown_must_not_go_to_browser() {
    assert_eq!(
        document::renderer_for("/tmp/readme.md"),
        document::Renderer::OurViewer,
        "浏览器不渲染 markdown（实测只显示源码）"
    );
}

/// HTML 交给浏览器 —— 那是它的本职。
///
/// ⚠️ 2026-11-23 之后 **HTML 不再经过 `renderer_for`**：它走
/// `ShowMode::Embedded` 那条路（右栏），而 `renderer_for` 只服务
/// `show_external`（PDF / MD / 图片）。这条保留是因为它钉的是
/// **`renderer_for` 自身的判据**（谁对外部窗口负责渲染）—— 那个判断还在。
#[test]
fn html_uses_browser_native_rendering() {
    for p in [
        "/tmp/report.html",
        "/tmp/R.HTML",
        "/tmp/a.png",
        "/tmp/a.txt",
    ] {
        assert_eq!(
            document::renderer_for(p),
            document::Renderer::Browser,
            "{p}"
        );
    }
}

#[test]
fn mode_is_serialized_lowercase() {
    // ⚠️ 前端契约写的是 `"inline" | "external"`（小写）。
    //    serde 那边是 rename_all = "lowercase"，这条守住它别漂。
    let inline = serde_json::to_string(&ShowMode::Inline).unwrap();
    let embedded = serde_json::to_string(&ShowMode::Embedded).unwrap();
    let external = serde_json::to_string(&ShowMode::External).unwrap();
    assert_eq!(inline, "\"inline\"");
    assert_eq!(embedded, "\"embedded\"");
    assert_eq!(external, "\"external\"");
}

#[test]
fn inline_result_has_editing_and_no_external() {
    // 造一份最小 PDF（自包含）
    let dir = std::env::temp_dir().join(format!("legion-mode-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = dir.join("a.pdf");
    make_pdf(&pdf);

    let copies = dir.join("copies");
    // ⚠️ 测 `show_inline`（内置那条路）—— `show()` 现在一律走外部，要起 server。
    //    这里验的是「开副本 + 标注落副本」的核心逻辑，跟走哪条展示路径无关。
    let r = document::show_inline(pdf.to_str().unwrap(), &copies).unwrap();

    assert_eq!(r.mode, ShowMode::Inline);
    assert!(r.editing.is_some(), "inline 必须给 editing");
    assert!(r.pages.is_some(), "inline 必须给页数");
    assert!(r.external.is_none(), "inline 不该有 external");

    document::shown::clear();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn missing_file_is_a_real_error_not_a_silent_fallback() {
    // ⚠️ 「文件不存在」必须报错 —— 不能悄悄退回外部窗口
    //    （那样用户会看到一个空白浏览器，不知道怎么错的）
    // ⚠️ 这条测 `show()`（外部那条路）—— 文件不存在必须报错，
    //    而不是"开个空白浏览器窗口"。
    let r = document::show("/tmp/definitely-not-here-xyz.pdf");
    assert!(r.is_err(), "文件不存在必须报错");
}

fn make_pdf(path: &std::path::Path) {
    use lopdf::content::Content;
    use lopdf::{dictionary, Dictionary, Document, Object, Stream};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content = Content { operations: vec![] };
    let stream = Stream::new(Dictionary::new(), content.encode().unwrap());
    let cid = doc.add_object(stream);
    let pid = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Contents" => cid,
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => vec![pid.into()], "Count" => 1i64,
        }),
    );
    let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cat);
    doc.save(path).unwrap();
}
