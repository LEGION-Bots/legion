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

#[test]
fn pdf_goes_inline() {
    assert_eq!(document::show_mode_for("/tmp/a.pdf"), ShowMode::Inline);
    assert_eq!(document::show_mode_for("/tmp/A.PDF"), ShowMode::Inline);
    assert_eq!(document::show_mode_for("/tmp/x.y.pdf"), ShowMode::Inline);
}

#[test]
fn html_goes_external() {
    assert_eq!(document::show_mode_for("/tmp/report.html"), ShowMode::External);
    assert_eq!(document::show_mode_for("/tmp/R.HTML"), ShowMode::External);
    assert_eq!(document::show_mode_for("/tmp/r.htm"), ShowMode::External);
}

#[test]
fn other_types_go_external() {
    // 其余类型交给浏览器（它比我们会渲染）
    for p in ["/tmp/a.md", "/tmp/a.txt", "/tmp/a.png", "/tmp/a"] {
        assert_eq!(
            document::show_mode_for(p),
            ShowMode::External,
            "{p} 应该走外部窗口"
        );
    }
}

#[test]
fn mode_is_serialized_lowercase() {
    // ⚠️ 前端契约写的是 `"inline" | "external"`（小写）。
    //    serde 那边是 rename_all = "lowercase"，这条守住它别漂。
    let inline = serde_json::to_string(&ShowMode::Inline).unwrap();
    let external = serde_json::to_string(&ShowMode::External).unwrap();
    assert_eq!(inline, "\"inline\"");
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
    let r = document::show_in(pdf.to_str().unwrap(), &copies).unwrap();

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
    let r = document::show_in("/tmp/definitely-not-here-xyz.pdf", std::path::Path::new("/tmp/x"));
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
