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

/// ⭐ **PDF / MD 不走这条路** —— 它们仍是外部窗口（要标注 / 浏览器渲染比我们好）。
///
/// ⚠️ 断言走的是 `show_mode_for`（纯函数、**不开窗口**）：
/// 直接调 `show_in("x.pdf")` 会真的起浏览器，测试机上既看不见又要等超时。
#[test]
fn non_html_still_external() {
    for p in ["/tmp/x.pdf", "/tmp/x.md", "/tmp/x.markdown", "/tmp/x.png"] {
        assert_eq!(
            document::show_mode_for(p),
            document::ShowMode::External,
            "{p} 不该被当成 HTML"
        );
    }
    assert_eq!(
        document::show_mode_for("/tmp/报告.html"),
        document::ShowMode::Embedded
    );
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
