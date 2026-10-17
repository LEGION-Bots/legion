//! PDF 标注的**具体实现**（lopdf）。
//!
//! 只做两件事：把文件读成 `DocAnnotation`、把 `NewHighlight` 写进文件。
//! 坐标转换（PDF 左下原点 ↔ 我们的左上原点）在这个文件里闭环 ——
//! **调用方永远只见左上原点**。

use std::collections::BTreeMap;
use std::path::Path;

use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};

use super::{
    AnnotationKind, DocAnnotation, DocError, DocInfo, DocResult, NewHighlight,
};

/// agent 写的标注在 PDF 里带的标记（`/Contents` 里加前缀，或用 `/NM`）。
///
/// ⚠️ 用 `/NM`（name）而不是塞进 `/Contents` —— `/Contents` 是给**人看的内容**，
/// 混进机器标记会污染 agent 读到的文字。
const AGENT_MARK: &str = "legion:agent";

// ─────────────────────────── 读 ───────────────────────────

/// 读文档的基本信息（页数 / 大小）。
pub fn info(path: &str) -> DocResult<DocInfo> {
    let p = Path::new(path);
    let meta = std::fs::metadata(p).map_err(|e| DocError::Io(e.to_string()))?;
    if meta.is_dir() {
        return Err(DocError::Open("这是一个目录，不是文件".into()));
    }
    let doc = load(path)?;
    Ok(DocInfo {
        path: path.to_string(),
        name: p
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string()),
        pages: doc.get_pages().len() as u32,
        size: meta.len(),
    })
}

/// 读出**所有**可识别的标注（`Ink` / `Highlight` / `Text` / …）。
///
/// ## ⚠️ 真实 PDF 里藏着读不出的标注
///
/// 实测（2026-10-17）：一份 61 页投标 PDF 自带 20 条 `/Stamp`（电子印章）+ `/Link`。
/// 它们**不需要**被我们理解，但**必须不导致整体失败** ⇒ 逐条容错，坏的跳过。
pub fn read(path: &str) -> DocResult<Vec<DocAnnotation>> {
    let doc = load(path)?;
    let pages = doc.get_pages();
    let mut out = Vec::new();

    for (pno, pid) in &pages {
        let page = match doc.get_object(*pid).and_then(|o| o.as_dict()) {
            Ok(d) => d,
            Err(_) => continue,
        };
        // 页高（PDF 单位）—— 用于 y 翻转
        let page_h = media_box_height(page).unwrap_or(842.0);

        let annots = match page.get(b"Annots").and_then(|o| o.as_array()) {
            Ok(a) => a.clone(),
            Err(_) => continue,
        };

        for a in annots {
            let aid = match a.as_reference() {
                Ok(r) => r,
                Err(_) => continue, // 内联字典很罕见，跳过
            };
            let ad = match doc.get_object(aid).and_then(|o| o.as_dict()) {
                Ok(d) => d,
                Err(_) => continue,
            };
            if let Some(ann) = parse_annot(ad, *pno, page_h) {
                out.push(ann);
            }
        }
    }

    // 按页 + 纵向位置排（界面上从上往下读更自然）
    out.sort_by(|a, b| {
        a.page
            .cmp(&b.page)
            .then(a.rect[1].partial_cmp(&b.rect[1]).unwrap_or(std::cmp::Ordering::Equal))
    });
    Ok(out)
}

fn parse_annot(d: &Dictionary, page: u32, page_h: f32) -> Option<DocAnnotation> {
    let subtype = d.get(b"Subtype").ok()?.as_name().ok()?;
    let kind = AnnotationKind::from_pdf_name(&String::from_utf8_lossy(subtype))?;

    // Rect 是 PDF 坐标（左下原点，y 向上）→ 翻成左上原点
    let raw = d.get(b"Rect").ok()?.as_array().ok()?;
    let v: Vec<f32> = raw.iter().filter_map(num_of).collect();
    if v.len() < 4 {
        return None;
    }
    let (x0, y0, x1, y1) = (v[0], v[1], v[2], v[3]);
    let rect = [
        x0.min(x1),
        page_h - y1.max(y0),
        x0.max(x1),
        page_h - y0.min(y1),
    ];

    let content = d
        .get(b"Contents")
        .ok()
        .and_then(|o| o.as_str().ok())
        .map(decode_pdf_string)
        .unwrap_or_default();

    // 手绘笔画
    let mut strokes = Vec::new();
    if let Ok(list) = d.get(b"InkList").and_then(|o| o.as_array()) {
        for stroke in list {
            if let Ok(pts) = stroke.as_array() {
                let nums: Vec<f32> = pts.iter().filter_map(num_of).collect();
                let mut one = Vec::with_capacity(nums.len() / 2);
                for c in nums.chunks_exact(2) {
                    one.push([c[0], page_h - c[1]]); // y 翻转
                }
                if !one.is_empty() {
                    strokes.push(one);
                }
            }
        }
    }

    // 谁标的
    let author = d
        .get(b"NM")
        .ok()
        .and_then(|o| o.as_str().ok())
        .map(decode_pdf_string)
        .filter(|s| s == AGENT_MARK)
        .unwrap_or_default();

    Some(DocAnnotation {
        page,
        kind,
        rect,
        content,
        strokes,
        author,
    })
}

// ─────────────────────────── 写 ───────────────────────────

/// 写入一条高亮（**会修改文件**）。
///
/// ## 为什么是「高亮」而不是「任意标注」
///
/// 用户产生结构化语义的最短路径是**选文字**，而选区 ⇔ 高亮。
/// 手绘圈（`Ink`）拿到的是笔画点，反推「圈住了谁」实测不可靠
/// （用户画的圈往往是开口的、还会绕 1.2 圈导致自相交）。
///
/// 返回写入后该文档的**全部**标注（前端可以直接刷新，不用再读一次）。
pub fn add_highlight(path: &str, hl: &NewHighlight) -> DocResult<Vec<DocAnnotation>> {
    let rects: Vec<[f32; 4]> = hl
        .rects
        .iter()
        .copied()
        .filter(|r| (r[2] - r[0]).abs() > 0.5 && (r[3] - r[1]).abs() > 0.5)
        .collect();
    if rects.is_empty() {
        return Err(DocError::NoRects);
    }

    let mut doc = load_mut(path)?;
    let pages = doc.get_pages();
    let total = pages.len() as u32;
    let pid = *pages
        .get(&hl.page)
        .ok_or(DocError::BadPage {
            page: hl.page,
            pages: total,
        })?;

    let page_h = doc
        .get_object(pid)
        .ok()
        .and_then(|o| o.as_dict().ok())
        .and_then(media_box_height)
        .unwrap_or(842.0);

    let mut new_ids: Vec<ObjectId> = Vec::new();
    for r in &rects {
        let id = add_one_highlight(&mut doc, pid, r, page_h, &hl.text, &hl.author);
        new_ids.push(id);
    }

    // ⚠️ 保存策略：**重写整个文件**。
    //    增量保存（incremental）会保留历史版本 ⇒ 文件越存越大，且某些阅读器对
    //    增量更新的兼容性不一致。文档一般几十 MB，重写可接受。
    doc.save(path).map_err(|e| DocError::Io(e.to_string()))?;

    // 写完重读一遍（保证返回的是"文件里真实的样子"，不是我们以为的样子）
    let _ = new_ids;
    read(path)
}

fn add_one_highlight(
    doc: &mut Document,
    page_id: ObjectId,
    r: &[f32; 4],
    page_h: f32,
    text: &str,
    author: &str,
) -> ObjectId {
    // 我们的左上原点 → PDF 左下原点
    let fx0 = r[0];
    let fx1 = r[2];
    let fy_top = page_h - r[1]; // 上边界
    let fy_bot = page_h - r[3]; // 下边界
    let (fy_lo, fy_hi) = (fy_bot.min(fy_top), fy_bot.max(fy_top));

    let mut ad = Dictionary::new();
    ad.set("Type", Object::Name(b"Annot".to_vec()));
    ad.set("Subtype", Object::Name(b"Highlight".to_vec()));
    ad.set(
        "Rect",
        Object::Array(vec![
            Object::Real(fx0),
            Object::Real(fy_lo),
            Object::Real(fx1),
            Object::Real(fy_hi),
        ]),
    );
    // QuadPoints 顺序（PDF 规范）：上左 / 上右 / 下左 / 下右
    ad.set(
        "QuadPoints",
        Object::Array(vec![
            Object::Real(fx0), Object::Real(fy_hi),
            Object::Real(fx1), Object::Real(fy_hi),
            Object::Real(fx0), Object::Real(fy_lo),
            Object::Real(fx1), Object::Real(fy_lo),
        ]),
    );
    ad.set(
        "C",
        Object::Array(vec![
            Object::Real(1.0),
            Object::Real(0.85),
            Object::Real(0.1),
        ]),
    );
    ad.set("F", Object::Integer(4)); // Print
    ad.set("CA", Object::Real(1.0));
    if !text.is_empty() {
        ad.set(
            "Contents",
            Object::String(encode_pdf_string(text), StringFormat::Literal),
        );
    }
    if !author.is_empty() {
        // ⚠️ 标记放 /NM（不是 /Contents）—— /Contents 是给人看的内容，别混机器标记
        ad.set(
            "NM",
            Object::String(encode_pdf_string(author), StringFormat::Literal),
        );
    }

    let aid = doc.add_object(Object::Dictionary(ad));

    let page = doc
        .get_object_mut(page_id)
        .expect("页面对象突然不存在")
        .as_dict_mut()
        .expect("页面不是字典");

    match page.get_mut(b"Annots").and_then(|o| o.as_array_mut()) {
        Ok(arr) => arr.push(Object::Reference(aid)),
        Err(_) => {
            page.set("Annots", Object::Array(vec![Object::Reference(aid)]));
        }
    }
    aid
}

// ─────────────────────────── 工具 ───────────────────────────

fn load(path: &str) -> DocResult<Document> {
    Document::load(path).map_err(|e| DocError::Open(e.to_string()))
}

fn load_mut(path: &str) -> DocResult<Document> {
    Document::load(path).map_err(|e| DocError::Open(e.to_string()))
}

/// 页面高度（PDF 单位）。`/MediaBox` 是 `[x0 y0 x1 y1]`。
fn media_box_height(page: &Dictionary) -> Option<f32> {
    let mb = page.get(b"MediaBox").ok()?.as_array().ok()?;
    let v: Vec<f32> = mb.iter().filter_map(num_of).collect();
    if v.len() >= 4 {
        Some((v[3] - v[1]).abs())
    } else {
        None
    }
}

fn num_of(o: &Object) -> Option<f32> {
    o.as_float()
        .ok()
        .or_else(|| o.as_i64().ok().map(|v| v as f32))
}

/// 解码 PDF 字符串。
///
/// ⚠️ **实测坑**：中文标注的 `/Contents` 是 `\xFE\xFF` 开头的 UTF-16BE。
/// 当 UTF-8 读会得到一堆乱码（`��N-V�]�UF…`），不报错但内容全废。
pub fn decode_pdf_string(b: &[u8]) -> String {
    if b.len() >= 2 && b[0] == 0xFE && b[1] == 0xFF {
        let units: Vec<u16> = b[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else if b.len() >= 2 && b[0] == 0xFF && b[1] == 0xFE {
        // 小端 UTF-16（少见，但规范允许）
        let units: Vec<u16> = b[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else if b.len() >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF {
        String::from_utf8_lossy(&b[3..]).to_string()
    } else {
        // PDFDocEncoding ≈ Latin-1（纯 ASCII 时完全一致）
        b.iter().map(|&c| c as char).collect()
    }
}

/// 编码成 PDF 字符串：非 ASCII 一律写 UTF-16BE + BOM。
pub fn encode_pdf_string(s: &str) -> Vec<u8> {
    if s.is_ascii() {
        s.as_bytes().to_vec()
    } else {
        let mut out = vec![0xFE, 0xFF];
        for u in s.encode_utf16() {
            out.extend_from_slice(&u.to_be_bytes());
        }
        out
    }
}

/// 辅助：某页的标注数（测试 / 调试用）。
pub fn count_on_page(path: &str, page: u32) -> DocResult<usize> {
    Ok(read(path)?.into_iter().filter(|a| a.page == page).count())
}

/// 辅助：列出所有页的页高（测试用）。
pub fn page_heights(path: &str) -> DocResult<BTreeMap<u32, f32>> {
    let doc = load(path)?;
    let mut out = BTreeMap::new();
    for (pno, pid) in doc.get_pages() {
        if let Ok(d) = doc.get_object(pid).and_then(|o| o.as_dict()) {
            if let Some(h) = media_box_height(d) {
                out.insert(pno, h);
            }
        }
    }
    Ok(out)
}
