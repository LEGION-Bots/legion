//! 文档域（PDF 标注读写）的测试。
//!
//! ⚠️ **自包含**：每个测试自己用 lopdf 造一份最小 PDF，不依赖仓库外的文件。

use legion_core::document::{self, AnnotationKind, NewHighlight};

/// 造一份**空白** N 页 PDF（612×792 pt，Letter）。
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

fn tmp(name: &str) -> std::path::PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("legion-doc-test-{}-{name}.pdf", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p
}

// ─────────────────────── 基础 ───────────────────────

#[test]
fn info_reads_pages_and_size() {
    let p = tmp("info");
    make_pdf(&p, 3);

    let info = document::annotations::info(p.to_str().unwrap()).unwrap();
    assert_eq!(info.pages, 3);
    assert!(info.size > 0);
    assert!(info.name.ends_with(".pdf"));

    std::fs::remove_file(&p).ok();
}

#[test]
fn new_pdf_has_no_annotations() {
    let p = tmp("empty");
    make_pdf(&p, 2);

    let anns = document::annotations::read(p.to_str().unwrap()).unwrap();
    assert!(anns.is_empty(), "空 PDF 不该有标注，实际 {}", anns.len());

    std::fs::remove_file(&p).ok();
}

#[test]
fn opening_a_non_pdf_fails_cleanly() {
    let p = tmp("notpdf");
    std::fs::write(&p, b"this is definitely not a pdf").unwrap();

    let r = document::annotations::read(p.to_str().unwrap());
    assert!(r.is_err(), "非 PDF 应当报错，而不是静默返回空");

    std::fs::remove_file(&p).ok();
}

// ─────────────────────── 写 + 读回 ───────────────────────

#[test]
fn highlight_roundtrips_with_exact_coordinates() {
    let p = tmp("rt");
    make_pdf(&p, 2);

    let hl = NewHighlight {
        page: 1,
        rects: vec![[72.0, 100.0, 300.0, 120.0]],
        text: "中国工商银行股份有限公司".into(),
        author: "legion:agent".into(),
    };
    let after = document::annotations::add_highlight(p.to_str().unwrap(), &hl).unwrap();
    assert_eq!(after.len(), 1);

    let a = &after[0];
    assert_eq!(a.page, 1);
    assert_eq!(a.kind, AnnotationKind::Highlight);
    // ⭐ 坐标必须原样返回（写进去是左上原点，读出来也该是）
    assert_eq!(a.rects.len(), 1, "单行选区只有一个矩形");
    let r = a.rects[0];
    assert!((r[0] - 72.0).abs() < 0.5, "x0 = {}", r[0]);
    assert!((r[1] - 100.0).abs() < 0.5, "y0 = {}", r[1]);
    assert!((r[2] - 300.0).abs() < 0.5, "x1 = {}", r[2]);
    assert!((r[3] - 120.0).abs() < 0.5, "y1 = {}", r[3]);
    // ⭐ 中文必须完好（UTF-16BE 编解码验证）
    assert_eq!(a.content, "中国工商银行股份有限公司");
    assert_eq!(a.author, "legion:agent");

    std::fs::remove_file(&p).ok();
}

/// ⭐ 跨行选区 = **一条**标注挂多个 QuadPoints（2026-10-18 定的语义）。
///
/// 用户做的**一次**标记动作就该是一条标注；以前每个矩形写一条独立 `/Highlight`，
/// 结果列表里出现 N 条一模一样的条目（用户看到会以为标重复了）。
#[test]
fn multi_line_selection_is_one_annotation_with_multiple_quads() {
    let p = tmp("multi");
    make_pdf(&p, 1);

    let hl = NewHighlight {
        page: 1,
        rects: vec![[72.0, 100.0, 400.0, 116.0], [72.0, 120.0, 260.0, 136.0]],
        text: "跨两行的选区".into(),
        author: String::new(),
    };
    let after = document::annotations::add_highlight(p.to_str().unwrap(), &hl).unwrap();
    assert_eq!(after.len(), 1, "跨行选区只该产生**一条**标注");

    let a = &after[0];
    assert_eq!(a.rects.len(), 2, "一条标注里有两个矩形（每行一个）");
    assert_eq!(a.content, "跨两行的选区");

    // 两行的坐标都要原样回来（顺序按写入顺序）
    let want = [[72.0, 100.0, 400.0, 116.0], [72.0, 120.0, 260.0, 136.0]];
    for (got, exp) in a.rects.iter().zip(want.iter()) {
        for i in 0..4 {
            assert!(
                (got[i] - exp[i]).abs() < 0.5,
                "第 {} 个矩形第 {} 个分量：{} != {}（rects={:?}）",
                a.rects.len(),
                i,
                got[i],
                exp[i],
                a.rects
            );
        }
    }

    // 外接框 = 两行的并集
    let b = a.bbox();
    assert!((b[0] - 72.0).abs() < 0.5 && (b[1] - 100.0).abs() < 0.5);
    assert!((b[2] - 400.0).abs() < 0.5 && (b[3] - 136.0).abs() < 0.5);

    std::fs::remove_file(&p).ok();
}

#[test]
fn degenerate_rects_are_rejected() {
    let p = tmp("degen");
    make_pdf(&p, 1);

    let hl = NewHighlight {
        page: 1,
        rects: vec![[10.0, 10.0, 10.0, 10.0]],
        text: "x".into(),
        author: String::new(),
    };
    let r = document::annotations::add_highlight(p.to_str().unwrap(), &hl);
    assert!(r.is_err(), "零面积矩形应当被拒");

    std::fs::remove_file(&p).ok();
}

#[test]
fn out_of_range_page_is_rejected() {
    let p = tmp("badpage");
    make_pdf(&p, 2);

    let hl = NewHighlight {
        page: 99,
        rects: vec![[10.0, 10.0, 100.0, 30.0]],
        text: "x".into(),
        author: String::new(),
    };
    match document::annotations::add_highlight(p.to_str().unwrap(), &hl) {
        Err(legion_core::document::DocError::BadPage { page, pages }) => {
            assert_eq!(page, 99);
            assert_eq!(pages, 2);
        }
        other => panic!("期望 BadPage，实际 {other:?}"),
    }

    std::fs::remove_file(&p).ok();
}

#[test]
fn annotations_accumulate_across_writes() {
    let p = tmp("accum");
    make_pdf(&p, 1);

    for i in 0..3 {
        let hl = NewHighlight {
            page: 1,
            rects: vec![[
                72.0,
                50.0 + i as f32 * 30.0,
                300.0,
                66.0 + i as f32 * 30.0,
            ]],
            text: format!("第 {i} 条"),
            author: String::new(),
        };
        document::annotations::add_highlight(p.to_str().unwrap(), &hl).unwrap();
    }

    let all = document::annotations::read(p.to_str().unwrap()).unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].content, "第 0 条");
    assert_eq!(all[2].content, "第 2 条");

    std::fs::remove_file(&p).ok();
}

// ─────────────────────── 编解码 ───────────────────────

#[test]
fn utf16be_roundtrip() {
    use legion_core::document::annotations::{decode_pdf_string, encode_pdf_string};

    for s in ["hello", "中文标注测试", "混合 mixed 内容 123"] {
        let bytes = encode_pdf_string(s);
        assert_eq!(decode_pdf_string(&bytes), s, "roundtrip 失败: {s}");
    }
}

#[test]
fn non_ascii_gets_utf16be_bom() {
    use legion_core::document::annotations::encode_pdf_string;

    let bytes = encode_pdf_string("中文");
    assert_eq!(
        &bytes[0..2],
        &[0xFE, 0xFF],
        "非 ASCII 必须写 UTF-16BE BOM（否则别的阅读器读成乱码）"
    );
}

#[test]
fn decodes_real_edge_output() {
    use legion_core::document::annotations::decode_pdf_string;

    // 实测样本：Edge 写出来的 /Contents 原始字节（2026-10-17）
    let raw: Vec<u8> = vec![
        0xFE, 0xFF, 0x4E, 0x2D, 0x56, 0xFD, 0x5D, 0xE5, 0x55, 0x46, 0x94, 0xF6, 0x88, 0x4C,
        0x80, 0xA1, 0x4E, 0xFD, 0x67, 0x09, 0x96, 0x50, 0x51, 0x6C, 0x53, 0xF8, 0x4E, 0x1C,
        0x83, 0x9E, 0x98, 0x86, 0x5C, 0x45, 0x65, 0x2F, 0x4E, 0x0B, 0x6C, 0xBB,
    ];
    let got = decode_pdf_string(&raw);
    assert!(got.starts_with("中国工商银行"), "实际解码: {got}");
    assert!(got.contains("东莞"), "实际解码: {got}");
}

// ─────────────────────── 容错 ───────────────────────

#[test]
fn unknown_subtypes_are_ignored_not_fatal() {
    use lopdf::{dictionary, Document, Object};

    let p = tmp("unknown");
    make_pdf(&p, 1);

    {
        let mut doc = Document::load(&p).unwrap();
        let page_id = *doc.get_pages().get(&1).unwrap();
        let stamp = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Stamp",
            "Rect" => vec![10.into(), 10.into(), 100.into(), 100.into()],
        });
        let page = doc.get_object_mut(page_id).unwrap().as_dict_mut().unwrap();
        page.set("Annots", Object::Array(vec![Object::Reference(stamp)]));
        doc.save(&p).unwrap();
    }

    let anns = document::annotations::read(p.to_str().unwrap()).unwrap();
    assert!(anns.is_empty(), "/Stamp 不在我们关心的类型里");

    std::fs::remove_file(&p).ok();
}
