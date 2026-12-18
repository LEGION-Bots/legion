//! `legion_show` 的**语义层**测试：一律开副本 / 状态住进程内 / 读回现读文件。

use std::sync::Mutex;

use legion_core::document::{self, NewHighlight};

/// ⚠️ `shown` 是**进程内全局状态**（这是设计，不是缺陷：agent 要读得到）。
/// 所以涉及它的测试必须**串行**，否则会互相把 `current` 清掉。
static SERIAL: Mutex<()> = Mutex::new(());

fn tmp_root(tag: &str) -> std::path::PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("legion-show-test-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// 造一份 2 页 PDF（自包含，不依赖仓库外文件）。
fn make_pdf(path: &std::path::Path) {
    use lopdf::content::Content;
    use lopdf::{dictionary, Dictionary, Document, Object, Stream};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids: Vec<Object> = Vec::new();

    for _ in 0..2 {
        let content = Content { operations: vec![] };
        let stream = Stream::new(Dictionary::new(), content.encode().unwrap());
        let cid = doc.add_object(stream);
        let pid = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => cid,
        });
        kids.push(pid.into());
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => kids, "Count" => 2i64,
        }),
    );
    let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cat);
    doc.save(path).unwrap();
}

#[test]
fn show_opens_a_copy_and_never_touches_the_original() {
    let _g = SERIAL.lock().unwrap();
    let root = tmp_root("show");
    let copies = root.join("copies");
    let orig = root.join("orig.pdf");
    make_pdf(&orig);

    let before = std::fs::read(&orig).unwrap();

    let r = document::show_inline(orig.to_str().unwrap(), &copies).unwrap();
    assert_eq!(r.original, orig.to_str().unwrap());
    let editing = r.editing.clone().expect("inline 模式必须有 editing");
    assert_ne!(editing, r.original, "必须开副本，不能是原件");
    assert!(std::path::Path::new(&editing).exists());
    assert_eq!(r.pages, Some(2));

    // ⭐ 原件必须**字节级不变**
    assert_eq!(std::fs::read(&orig).unwrap(), before, "原件被动了！");

    document::shown::clear();
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn agent_annotation_lands_in_copy_not_original() {
    let _g = SERIAL.lock().unwrap();
    let root = tmp_root("annot");
    let copies = root.join("copies");
    let orig = root.join("orig.pdf");
    make_pdf(&orig);

    let before = std::fs::read(&orig).unwrap();
    let r = document::show_inline(orig.to_str().unwrap(), &copies).unwrap();

    // agent 往**副本**上标
    let hl = NewHighlight {
        page: 1,
        rects: vec![[72.0, 100.0, 300.0, 120.0]],
        text: "agent 的批注".into(),
        author: "legion:agent".into(),
    };
    let editing = r.editing.clone().unwrap();
    document::annotations::add_highlight(&editing, &hl).unwrap();

    // 副本上有
    let on_copy = document::annotations::read(&editing).unwrap();
    assert_eq!(on_copy.len(), 1);
    assert_eq!(on_copy[0].content, "agent 的批注");

    // ⭐ 原件上**没有**（字节都没变）
    assert_eq!(std::fs::read(&orig).unwrap(), before);
    let on_orig = document::annotations::read(orig.to_str().unwrap()).unwrap();
    assert!(on_orig.is_empty(), "agent 的标注漏进原件了");

    document::shown::clear();
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn read_current_returns_none_when_nothing_shown() {
    let _g = SERIAL.lock().unwrap();
    document::shown::clear();
    assert!(document::read_current().unwrap().is_none());
}

#[test]
fn read_current_reads_fresh_from_disk() {
    let _g = SERIAL.lock().unwrap();
    let root = tmp_root("fresh");
    let copies = root.join("copies");
    let orig = root.join("orig.pdf");
    make_pdf(&orig);

    document::show_inline(orig.to_str().unwrap(), &copies).unwrap();

    // 第一次读：没有标注
    let a = document::read_current().unwrap().unwrap();
    assert!(a.annotations.is_empty());

    // 有人在副本上标（模拟用户 / 别的工具）
    let cur_editing = a.editing.clone().unwrap();
    document::annotations::add_highlight(
        &cur_editing,
        &NewHighlight {
            page: 2,
            rects: vec![[50.0, 60.0, 200.0, 78.0]],
            text: "用户后加的".into(),
            author: String::new(),
        },
    )
    .unwrap();

    // ⭐ 第二次读必须看到它 —— 证明是**现读文件**，不是缓存
    let b = document::read_current().unwrap().unwrap();
    assert_eq!(b.annotations.len(), 1);
    assert_eq!(b.annotations[0].content, "用户后加的");

    document::shown::clear();
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn re_show_keeps_path_and_annotations() {
    let _g = SERIAL.lock().unwrap();
    let root = tmp_root("reshow");
    let copies = root.join("copies");
    let orig = root.join("orig.pdf");
    make_pdf(&orig);

    let first = document::show_inline(orig.to_str().unwrap(), &copies).unwrap();
    document::annotations::add_highlight(
        first.editing.as_ref().unwrap(),
        &NewHighlight {
            page: 1,
            rects: vec![[10.0, 10.0, 100.0, 30.0]],
            text: "第一次标的".into(),
            author: "legion:agent".into(),
        },
    )
    .unwrap();

    // 再 show 同一份原件（agent 第二次进来）
    let second = document::show_inline(orig.to_str().unwrap(), &copies).unwrap();
    assert_eq!(second.editing, first.editing, "副本路径必须稳定");
    assert_eq!(
        second.annotations.len(),
        1,
        "上次标的必须还在（否则 agent 会以为自己标的东西丢了）"
    );

    document::shown::clear();
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn cleanup_removes_copy_root() {
    let _g = SERIAL.lock().unwrap();
    let root = tmp_root("cleanup");
    let copies = root.join("copies");
    let orig = root.join("orig.pdf");
    make_pdf(&orig);

    document::show_inline(orig.to_str().unwrap(), &copies).unwrap();
    assert!(copies.exists());

    document::shown::cleanup_copies(&copies).unwrap();
    assert!(!copies.exists(), "退出时副本必须清干净");

    document::shown::clear();
    std::fs::remove_dir_all(&root).ok();
}

// ══════════════════════════════════════════════════════════════
// ⭐ HTML ⇒ 右栏（`ShowMode::Embedded`）—— 2026-11-23
// ══════════════════════════════════════════════════════════════
//
// ⚠️ 这一组**必须在真文件上跑**：`show_in` 会先掘 `is_file()`（不存在就报错，
// 而不是「假装展示了一份不存在的文件」）。

/// 在 `tmp_root` 下写一份 HTML 文件，返回路径字符串。
fn write_html(root: &std::path::Path, name: &str, body: &str) -> String {
    let p = root.join(name);
    std::fs::write(&p, body).unwrap();
    p.to_string_lossy().to_string()
}

/// ⭐ **HTML 走右栏**：`mode = embedded`、**不开任何窗口**（`external` 是 `None`）。
#[test]
fn html_goes_embedded_and_opens_no_window() {
    // ⚠️ 从 2026-11-23 起 `show_embedded` 会**写 `shown` 状态**（issue #910 发现 2）
    //    ⇒ 这条测试也算「碰全局状态」，必须跟其他碰它的测试串行。
    let _g = SERIAL.lock().unwrap();
    document::shown::clear();
    let root = tmp_root("html-embedded");
    let p = write_html(&root, "报告.html", "<h1>hi</h1>");

    let got = document::show_in(&p, &root).expect("展示不该失败");

    assert_eq!(got.mode, document::ShowMode::Embedded);
    assert_eq!(got.original, p);
    // ⚠️ 这三条是「没有偷偷开浏览器 / 没有偷偷开副本」的证据
    assert!(
        got.external.is_none(),
        "embedded 模式不该起浏览器窗口（那会把用户踢出 legion）"
    );
    assert!(got.editing.is_none(), "HTML 不改文件 ⇒ 不该有副本");
    assert!(got.annotations.is_empty(), "HTML 没有标注那条线");
}

/// 后缀大小写、`.htm` 都算 HTML（macOS 上 `REPORT.HTML` 是常见的）。
#[test]
fn html_suffix_variants_all_go_embedded() {
    let _g = SERIAL.lock().unwrap();
    document::shown::clear();
    let root = tmp_root("html-suffix");
    for name in ["a.html", "b.HTML", "c.htm", "d.Htm"] {
        let p = write_html(&root, name, "<p>x</p>");
        let got = document::show_in(&p, &root).expect("展示不该失败");
        assert_eq!(got.mode, document::ShowMode::Embedded, "{name} 应当走右栏");
    }
}

/// ⚠️ **文件不存在 ⇒ 明确报错**，不是「返回一个 embedded 然后界面读不到」。
///
/// 这条守的判据：界面那边只能显示「读不到」而 agent 会以为自己展示成功了
/// —— 那种静默半成功比报错贵得多。
#[test]
fn html_not_found_is_an_error() {
    let root = tmp_root("html-missing");
    let missing = root.join("nope.html");
    let err = document::show_in(&missing.to_string_lossy(), &root).expect_err("文件不存在必须报错");
    assert!(
        err.to_string().contains("文件不存在"),
        "要说清是文件不存在：{err}"
    );
}

/// ⚠️ **PDF 那条路的同一道闸**（2026-11-24 补，#956）。
///
/// 为什么现在才补：`html_not_found_is_an_error` 只守了 `Embedded` 那条路，
/// 而 PDF 走的是 `show_inline` —— 它原来没有这道检查，靠 `annotations::info` 的
/// 裸 IO 错误兜着：agent 看到的是「文件读写失败：No such file or directory」，
/// **少的就是「文件不存在」那四个字**，而那正是它去改路径的依据。
///
/// 以前没露出来是因为 PDF 走 `show_external`，那份拷贝正好替它挡了。
/// 抓到它的是 `legion-ides` 的 `show_tool_e2e::missing_file_is_reported_to_the_agent`
/// （真装配链）—— 但那个测试要起整个 host，慢。这里补个快的，别让它只能靠 e2e 守。
#[test]
fn pdf_not_found_is_an_error() {
    let root = tmp_root("pdf-missing");
    let missing = root.join("nope.pdf");
    let err = document::show_in(&missing.to_string_lossy(), &root).expect_err("文件不存在必须报错");
    assert!(
        err.to_string().contains("文件不存在"),
        "要说清是文件不存在：{err}"
    );
}

/// ⭐ **表里没有任何一档走外部窗口了**（#914 ①，煊 2026-11-24：「我不想留外部模式了」）。
///
/// ## 这条测试的前身是反过来的
///
/// 原来叫 `non_html_still_external`，断言 pdf / md / png **都是** `External`。
/// #914 ① 把表改完之后，那个断言会红 —— 而它红的地方**正是需求本身**。
/// 所以不是删掉它，是把它翻过来：从「哪些走外部」变成「一个都不走」。
///
/// 这样下次有人想给某个类型加回 `External`，这条会红。
///
/// ⚠️ 断言走 `show_mode_for`（纯函数、**不开窗口**）：
/// 直接调 `show_in("x.pdf")` 会真的起浏览器 + 开副本。
#[test]
fn no_type_goes_external_anymore() {
    // PDF 是唯一 `Inline`：它要**开副本 + 读写标注**（碰文件的只有它）
    assert_eq!(
        document::show_mode_for("/tmp/x.pdf"),
        document::ShowMode::Inline,
        "PDF 要副本、要标注 ⇒ Inline"
    );
    // 其余全部右栏、且不碰文件
    for p in [
        "/tmp/x.md",
        "/tmp/x.markdown",
        "/tmp/x.png",
        "/tmp/x.jpg",
        "/tmp/a.txt",
        "/tmp/a.docx",
        "/tmp/报告.html",
    ] {
        assert_eq!(
            document::show_mode_for(p),
            document::ShowMode::Embedded,
            "{p} 该进右栏 —— 表里不该再有 External"
        );
    }
}

/// `is_html` 只看**结尾**：`report.html.bak` 不是 HTML（别把备份文件当报告展出去）。
#[test]
fn is_html_is_suffix_only() {
    assert!(document::is_html("a.html"));
    assert!(document::is_html("A.HTM"));
    assert!(!document::is_html("a.html.bak"));
    assert!(!document::is_html("html"));
    assert!(!document::is_html("xhtml"));
}

// ══════════════════════════════════════════════════════════════
// ⭐ 展示完**读得回来**（issue #910 发现 2）—— 2026-11-23
// ══════════════════════════════════════════════════════════════
//
// 以前 `shown::current()` 只有 `show_inline`（PDF）会写 ⇒ 展示完 HTML 再空参调
// `legion_show()` 永远得到「没有在展示」，而工具 desc 明写着「不传 = 读回当前那份」。

/// ⭐ **HTML 展示之后读得回来**。
///
/// ⚠️ 判据刻意**不看 UI**：右栏开没开是界面的事（用户可能自己关了），
/// 这里钉的是**进程内状态**：agent 问「现在展示的是哪份」必须答得出来。
#[test]
fn html_show_is_readable_back() {
    let _g = SERIAL.lock().unwrap();
    document::shown::clear();
    let root = tmp_root("html-readback");
    let p = write_html(&root, "报告.html", "<h1>hi</h1>");

    document::show_in(&p, &root).expect("展示不该失败");

    let back = document::read_current()
        .expect("读回不该失败")
        .expect("刚展示过，必须读得回来");
    assert_eq!(back.mode, document::ShowMode::Embedded);
    assert_eq!(back.original, p, "读回的必须是刚才那份");
    // ⚠️ HTML 没有副本、没有标注 —— 两格都该是空的，**不能编一个假副本路径**
    assert!(back.editing.is_none(), "HTML 不该有副本路径");
    assert!(back.annotations.is_empty());

    document::shown::clear();
}

/// ⭐ **外部窗口那条（md / 其他）也读得回来**，而且 `mode` 不能报成 `inline`。
///
/// ⚠️ 这条**不能靠真 `show_external` 测**（那会真弹浏览器、要等 CDP）。
/// 所以从 `set_shown` 直调，钉的是 `read_current` 在 `External` 下的行为；
/// 「`show_external` 开窗**成功后**会记」那一行目前**没有测试覆盖**——
/// 它的旁证是同形的 `show_embedded` 有上面那条端到端测。
#[test]
fn read_current_understands_external_mode() {
    let _g = SERIAL.lock().unwrap();
    document::shown::set_shown(document::shown::ShownDoc {
        original: "/tmp/笔记.md".into(),
        editing: None,
        pages: None,
        mode: document::ShowMode::External,
        kind: document::viewers::ViewerId::Markdown,
    });

    let back = document::read_current().unwrap().unwrap();
    assert_eq!(
        back.mode,
        document::ShowMode::External,
        "不能一律说 inline —— agent 会去读一个不存在的副本"
    );
    assert!(back.editing.is_none());
    assert_eq!(back.original, "/tmp/笔记.md");

    document::shown::clear();
}

// ══════════════════════════════════════════════════════════════
// ⭐ #914 ①：`show_in` 现在**自己分流**（一律右栏）
// ══════════════════════════════════════════════════════════════
//
// 以前 `show_in(md)` 会**真弹一个浏览器窗口** ⇒ 这条端到端根本没法测
// （只能测纯函数 `show_mode_for`）。现在 md 走 `show_embedded`、PDF 走
// `show_inline`，两条都**不开窗口** ⇒ 终于能测「分流之后真实返回什么」。
//
// 为什么这组比纯函数测试值钱：纯函数只证明「表算得对」，
// **证明不了 `show_in` 真的按表走了**。改回 `show_external` 那句，
// `show_mode_for` 的测试全绿，而这条会红。

/// ⭐ **PDF 走右栏时必须给出副本路径**（否则标注写进原件 —— #943 那个 P0）。
///
/// 这条守的是 #914 ① 最贵的那个失误：`mode` 改成右栏了，
/// 但 `show_in` 没跟着开副本 ⇒ 前端拿到原件、`editing` = 原件。
#[test]
fn pdf_goes_dock_and_gets_an_editing_copy() {
    let _g = SERIAL.lock().unwrap();
    let root = tmp_root("914-pdf-dock");
    let src = root.join("报告.pdf");
    make_pdf(&src);

    let before = std::fs::read(&src).expect("读原件");

    let r = document::show_in(&src.to_string_lossy(), &root).expect("show_in(pdf) 不该失败");

    assert_eq!(r.mode, document::ShowMode::Inline, "PDF 是唯一有副本的");
    assert_eq!(r.kind, document::viewers::ViewerId::Pdf);

    let editing = r
        .editing
        .as_deref()
        .expect("PDF 必须给出该读写的那份（副本）");
    assert_ne!(
        editing,
        src.to_string_lossy(),
        "editing 不能等于原件！那是标注写进原件的直接原因"
    );
    // ⚠️ 断言「在**传进去的** copy_root 下」，不是全局 `COPY_ROOT` ——
    //    这条测试传的是自己的 tmp 根做隔离。我第一次就写成了全局那个，
    //    红得很有欺骗性（看着像代码错，其实是尺子错）。
    assert!(
        std::path::Path::new(editing).starts_with(&root),
        "副本该住在传进去的 copy_root 下，实得 {editing}"
    );

    // 副本内容 == 原件内容（复制而不是清空）
    let copied = std::fs::read(editing).expect("读副本");
    assert_eq!(copied, before, "副本内容该跟原件一致");

    // 原件一个字节没动
    assert_eq!(std::fs::read(&src).unwrap(), before, "展示动作不该改原件");

    document::shown::clear();
}

/// ⭐ **md / 图片 / docx / 看不了 一律右栏、且不给副本**。
///
/// 正对照：同一台机器、同一个 `show_in`，PDF 给副本、md 不给。
/// 少了这条，「所有类型都开副本」也能让上面那条绿。
#[test]
fn non_pdf_goes_dock_without_a_copy() {
    let _g = SERIAL.lock().unwrap();
    let root = tmp_root("914-nonpdf-dock");
    let md = root.join("笔记.md");
    std::fs::write(&md, "# 标题\n\n正文\n").unwrap();
    let png = root.join("图.png");
    std::fs::write(&png, b"\x89PNG\r\n\x1a\n").unwrap();
    let docx = root.join("报告.docx");
    std::fs::write(&docx, b"PK\x03\x04").unwrap();
    // `.doc` 仍然看不了 —— 留着它，这条测试才继续覆盖 Unsupported 那一档
    // （#1022 之后 `.docx` 已经是 `Docx` 档，不能再拿它当「看不了」的例子）
    let doc = root.join("老报告.doc");
    std::fs::write(&doc, b"\xd0\xcf\x11\xe0").unwrap();
    // 音视频交付产物（2026-12-16）：右栏、不给副本 —— 跟 md / png 同一条路
    let mp4 = root.join("录屏.mp4");
    std::fs::write(&mp4, b"\x00\x00\x00\x18ftypmp42").unwrap();
    let mp3 = root.join("录音.mp3");
    std::fs::write(&mp3, b"ID3").unwrap();
    // 3D 模型（2026-12-19）：右栏、不给副本 —— 跟 md / png 同一条路
    let glb = root.join("模型.glb");
    std::fs::write(&glb, b"glTF\x02\x00\x00\x00").unwrap();

    for (path, want_kind) in [
        (&md, document::viewers::ViewerId::Markdown),
        (&png, document::viewers::ViewerId::Image),
        (&docx, document::viewers::ViewerId::Docx),
        (&mp4, document::viewers::ViewerId::Video),
        (&mp3, document::viewers::ViewerId::Audio),
        (&glb, document::viewers::ViewerId::Model),
        (&doc, document::viewers::ViewerId::Unsupported),
    ] {
        let r = document::show_in(&path.to_string_lossy(), &root)
            .unwrap_or_else(|e| panic!("{} 不该失败：{e}", path.display()));
        assert_eq!(
            r.mode,
            document::ShowMode::Embedded,
            "{} 该进右栏",
            path.display()
        );
        assert_eq!(r.kind, want_kind, "{}", path.display());
        assert!(
            r.editing.is_none(),
            "{} **不该**有副本 —— 我们不动用户文件。实得 {:?}",
            path.display(),
            r.editing
        );
    }

    document::shown::clear();
}

/// ⭐ **读回的 kind 必须跟当时一致**（不是按后缀重算一遍）。
///
/// 场景：一份后缀是 `.pdf` 但解析不了的文件 —— 当时退回 `Unsupported`。
/// 读回时若按后缀重算会得到 `Pdf` ⇒ agent 以为能标注，前端却挂「看不了」页。
///
/// ⚠️ 这条**只能靠 `set_shown` 直调**：真造一份「后缀 pdf 但解析失败」的文件
/// 也行，但那条路依赖 lopdf 的具体报错分类（`is_parse_failure`），
/// 换个 lopdf 版本可能就不是 `DocError::Open` 了 —— 那样这条会因为**夹具**红，
/// 而不是因为被测逻辑红。所以分开测：解析失败的分支由下面那条单独钉。
#[test]
fn read_current_keeps_the_kind_it_was_shown_as() {
    let _g = SERIAL.lock().unwrap();
    document::shown::set_shown(document::shown::ShownDoc {
        original: "/tmp/看着像pdf.pdf".into(),
        editing: None,
        pages: None,
        mode: document::ShowMode::Embedded,
        kind: document::viewers::ViewerId::Unsupported,
    });

    let back = document::read_current().unwrap().expect("该读得回来");
    assert_eq!(
        back.kind,
        document::viewers::ViewerId::Unsupported,
        "读回要原样还回去 —— 按后缀重算会得到 Pdf，那会让 agent 以为能标注"
    );

    document::shown::clear();
}
