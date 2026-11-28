//! `docInfo` 契约：**文件类型（`kind`）** 与「非 PDF 怎么办」。
//!
//! 为什么单开一个文件（#918 第 0 步）：
//! 快通道（`mock-adapter.ts`）一直会返回 `kind`，真实现
//! （Tauri `doc_info` → [`legion_core::document::annotations::info`]）从来没返回过；
//! 而 `info` 不判后缀就把文件丢给 lopdf ⇒ 对 `.md` 直接 `Err`
//! ⇒ 前端 `ipc.call("docInfo")` 抛 ⇒ 右栏打开 md 整页失败。
//!
//! mock 绿、生产缺 —— 「测了没人走的那条路」。这组测试钉的正是真实现。

use legion_core::document::{self, viewers::ViewerId};

fn tmp(name: &str, content: &[u8]) -> std::path::PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("legion-kind-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_file(&p);
    std::fs::write(&p, content).unwrap();
    p
}

/// 造一份最小 N 页 PDF（跟 `tests/document.rs` 同一套做法，自包含）。
fn make_pdf(path: &std::path::Path, pages: u32) {
    use lopdf::content::Content;
    use lopdf::{dictionary, Dictionary, Document, Object, Stream};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids: Vec<Object> = Vec::new();

    for _ in 0..pages {
        let content = Content { operations: vec![] };
        let stream = Stream::new(Dictionary::new(), content.encode().unwrap());
        let content_id = doc.add_object(stream);
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => content_id,
        });
        kids.push(page_id.into());
    }

    let pages_dict = dictionary! {
        "Type" => "Pages",
        "Kids" => kids,
        "Count" => pages as i64,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages_dict));
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).unwrap();
}

/// ⭐ 主判据：md 的 `docInfo` 必须**成功**，`kind=md`、`pages=0`。
#[test]
fn info_of_markdown_succeeds_with_kind_markdown() {
    let p = tmp("a.md", b"# title\n\nhello\n");

    let info = document::annotations::info(p.to_str().unwrap()).expect("md 不该打不开");
    assert_eq!(info.kind, ViewerId::Markdown);
    assert_eq!(info.pages, 0, "md 没有页 —— 不能谎报页数");
    assert!(info.size > 0);
    assert!(info.name.ends_with(".md"));

    std::fs::remove_file(&p).ok();
}

/// 后缀判据大小写无关（用户从 Finder / 别处拖进来的文件名什么都有）。
#[test]
fn kind_ignores_case() {
    let p = tmp("B.MD", b"# upper\n");
    let info = document::annotations::info(p.to_str().unwrap()).unwrap();
    assert_eq!(info.kind, ViewerId::Markdown);
    std::fs::remove_file(&p).ok();
}

/// `.markdown` 也是 markdown —— 跟 `renderer_for` 的老判据保持一致。
#[test]
fn long_markdown_extension_is_markdown_too() {
    let p = tmp("c.markdown", b"# long\n");
    let info = document::annotations::info(p.to_str().unwrap()).unwrap();
    assert_eq!(info.kind, ViewerId::Markdown);
    std::fs::remove_file(&p).ok();
}

/// 真看不了的格式（`.doc` 老 Word / 二进制 …）⇒ `other`，同样不许因为「不是 PDF」就报错。
/// 报错会让前端只能说「打开失败」，而它其实该说「这个格式看不了」。
///
/// ⚠️ 2026-11-28（#1022）：样本从 `.docx` 换成 `.doc`。`.docx` 现在是 `Docx` 档，
/// 继续拿它当「看不了」的例子，这里会红 —— 红的地方**正是需求本身**。
/// 换成 `.doc` 之后钉的是一个更值钱的边界：OLE 复合二进制 ≠ OOXML，
/// `docx-preview` 读不了它；哪天有人把 `.doc` 塞进 `DOCX_EXTS`，这里会红。
#[test]
fn unviewable_extension_is_unsupported_not_error() {
    let p = tmp("d.doc", b"\xd0\xcf\x11\xe0 not really a doc");
    let info = document::annotations::info(p.to_str().unwrap()).expect("不该报错");
    assert_eq!(info.kind, ViewerId::Unsupported);
    assert_eq!(info.pages, 0);
    std::fs::remove_file(&p).ok();
}

/// PDF 仍然要真读页数（不能被上面两条「非 PDF 不 load」顺手带坏）。
#[test]
fn pdf_still_reads_pages() {
    let mut p = std::env::temp_dir();
    p.push(format!("legion-kind-test-{}-e.pdf", std::process::id()));
    let _ = std::fs::remove_file(&p);
    make_pdf(&p, 3);

    let info = document::annotations::info(p.to_str().unwrap()).unwrap();
    assert_eq!(info.kind, ViewerId::Pdf);
    assert_eq!(info.pages, 3);

    std::fs::remove_file(&p).ok();
}
