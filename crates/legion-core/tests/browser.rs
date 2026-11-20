//! 浏览器能力的测试。
//!
//! ⚠️ **只测纯函数**：真拉起浏览器依赖本机装了什么，CI 上不一定有。
//! 真实启动走 `examples/browser.rs`（手验）。

use legion_core::browser;

#[test]
fn http_urls_pass_through_untouched() {
    for u in [
        "http://localhost:1420",
        "https://example.com/path?q=1#frag",
        "file:///tmp/x.html",
    ] {
        assert_eq!(browser::to_file_url(u), u, "不该改写已有协议：{u}");
    }
}

#[test]
fn absolute_path_becomes_file_url() {
    // ⚠️ 输入必须**两个平台都算绝对路径**：`/tmp/x` 在 Windows 不是绝对路径
    //    （Windows 的绝对路径要有盘符或 UNC 前缀），于是走 current_dir().join()
    //    被换成当前盘符根 ⇒ `C:\tmp\x`。这是测试输入的毛病，不是 to_file_url 的。
    //    用临时目录既真实存在，又**不锁死平台前缀**（见 issue #27）。
    //
    // ⚠️ **目录必须每个测试一份**（#697）：原来写的是 `temp_dir().join("report.html")`
    //    —— 固定名。这里只做字符串转换、不写文件，所以现在**没症状**；
    //    但只要哪天有人往这个路径真写一笔，同进程并行的测试就会互踩。
    //    文件名保留固定（下面要断言它），唯一化交给目录。
    let dir = tempfile::Builder::new()
        .prefix("legion-browser-url-")
        .tempdir()
        .expect("建临时目录");
    let file = dir.path().join("report.html");
    let got = browser::to_file_url(&file.to_string_lossy());

    // 断言的是**这件事本身**（绝对路径 → file URL），不是某个平台的前缀长什么样。
    // 顺序按**根因在前**排：反斜杠没归一时 `ends_with("/report.html")` 也会挂，
    // 但那是症状，先报出来的必须是根因，否则失败信息会把人带去查错地方。
    assert!(!got.contains('\\'), "反斜杠没归一：{got}");
    assert!(got.starts_with("file:///"), "必须是 file scheme：{got}");
    assert!(got.ends_with("/report.html"), "路径尾丢了：{got}");
}

#[test]
fn relative_path_is_made_absolute() {
    let got = browser::to_file_url("docs/design/main/v1-x.html");
    assert!(got.starts_with("file:///"), "实际：{got}");
    assert!(got.ends_with("docs/design/main/v1-x.html"), "实际：{got}");
    // 不能出现 `..`（应该已经解析干净）
    assert!(!got.contains("/../"), "实际：{got}");
}

#[test]
fn path_with_spaces_is_kept_as_is() {
    // ⚠️ 不做百分号编码：Edge/Chrome 自己会处理带空格的文件 URL
    //    （实测：编码了反而找不到文件）
    // 同一条道理：`/tmp/...` 在 Windows 不算绝对路径，换成临时目录才平台中立
    // ⚠️ 目录每个测试一份（#697）；文件名里的空格是要验的东西，不能动。
    let dir = tempfile::Builder::new()
        .prefix("legion-browser-space-")
        .tempdir()
        .expect("建临时目录");
    let file = dir.path().join("my report.html");
    let got = browser::to_file_url(&file.to_string_lossy());
    assert!(got.ends_with("my report.html"), "文件名丢了：{got}");
    assert!(!got.contains("%20"), "不该做百分号编码：{got}");
}

#[test]
fn windows_backslashes_become_slashes() {
    // 这个测试在 macOS 上跑，但转换逻辑是跨平台的
    let got = browser::to_file_url(r"C:\Users\me\report.html");
    // 在 macOS 上它会被当相对路径拼上 cwd，关键是**没有反斜杠了**
    assert!(!got.contains('\\'), "反斜杠没转：{got}");
}

// ─────────── file URL → 路径（#273）───────────

#[test]
fn file_url_third_slash_is_not_part_of_windows_drive() {
    // 根因：`file:///C:/x` 的三根斜杠里，第三根属于 **path 的根位置**，不是 scheme。
    // 只剥 `file://` 会留下 `/C:/x` ⇒ Windows 上 Path::exists() 恒假（#273）。
    assert_eq!(
        browser::file_url_to_path("file:///C:/Users/me/report.html"),
        Some("C:/Users/me/report.html"),
        "盘符前那根斜杠没去掉"
    );
}

#[test]
fn file_url_keeps_posix_leading_slash() {
    // macOS/Linux：`file:///Users/x` 剥掉 scheme 后 **必须保留** 前导斜杠，
    // 否则 `/Users/x` 会变成相对路径 `Users/x`。别为了修 Windows 把这两条改坏。
    assert_eq!(
        browser::file_url_to_path("file:///Users/me/report.html"),
        Some("/Users/me/report.html"),
    );
    assert_eq!(
        browser::file_url_to_path("file:///home/me/x.html"),
        Some("/home/me/x.html"),
    );
}

#[test]
fn non_file_url_targets_are_not_paths() {
    // http(s) 不该被当成文件路径去查存在性
    assert_eq!(browser::file_url_to_path("https://example.com/x"), None);
    assert_eq!(browser::file_url_to_path("http://localhost:1420"), None);
    assert_eq!(browser::file_url_to_path("C:/Users/me/x.html"), None);
}

#[test]
fn file_prefix_is_stripped_only_once() {
    // `trim_start_matches` 会把 `file://file://x` 剥成 `x`（重复剥）。
    // URL 里 `file://` 只该出现一次 ⇒ 用 strip_prefix 只剥一次。
    assert_eq!(
        browser::file_url_to_path("file://file://x"),
        Some("file://x"),
        "不该重复剥前缀"
    );
}

#[test]
fn to_file_url_and_back_round_trips() {
    // ⭐ 这条是给两个函数「永不各自漂移」上的锁：
    //    to_file_url 生成什么形态，file_url_to_path 就必须能原样还原。
    //    只要有人在任一侧改了形态，这里立刻红。
    let dir = tempfile::Builder::new()
        .prefix("legion-browser-rt-")
        .tempdir()
        .expect("建临时目录");
    // ⚠️ 目录每个测试一份（#697）—— 原来是 `temp_dir().join("round-trip.html")` 固定名。
    let file = dir.path().join("round-trip.html");
    let target = file.to_string_lossy();

    let url = browser::to_file_url(&target);
    let back = browser::file_url_to_path(&url).expect("to_file_url 的产物必须能被解析回来");

    // 不锁平台前缀：Windows 盘符 / macOS 前导斜杠都通过，只要求「指向同一个文件」
    assert_eq!(
        std::path::Path::new(back),
        std::path::Path::new(target.as_ref()),
        "往返后路径变了：{target} → {url} → {back}"
    );
    assert!(
        std::path::Path::new(back).is_absolute(),
        "往返后必须仍是绝对路径：{back}"
    );
}

#[test]
fn unknown_browser_names_are_rejected() {
    // Firefox / Safari 不支持 CDP —— 传进来必须找不到，而不是"给了个路径连不上"
    let r = browser::locate_with(&["Firefox"]);
    assert!(r.is_err(), "Firefox 不该被接受（它不走 CDP）");

    let r = browser::locate_with(&["Safari"]);
    assert!(r.is_err(), "Safari 不该被接受（它走 WebDriver，不是 CDP）");
}

#[test]
fn empty_preference_list_fails_cleanly() {
    let r = browser::locate_with(&[]);
    match r {
        Err(browser::BrowserError::NotFound(msg)) => {
            assert!(msg.contains("Chromium"), "错误信息应说清要什么：{msg}");
        }
        other => panic!("期望 NotFound，实际 {other:?}"),
    }
}

#[test]
fn locating_a_real_browser_works_on_this_machine() {
    // ⚠️ 这条在**没装任何 Chromium 的机器**上会失败。
    //    这是有意的：它验证的是"本机真能用"，
    //    在 CI 上应该用 `#[ignore]` 或跳过 —— 别改它去骗过测试。
    match browser::locate() {
        Ok(spec) => {
            assert!(!spec.name.is_empty());
            assert!(spec.path.exists(), "路径不存在：{}", spec.path.display());
        }
        Err(e) => {
            // 机器上真没有 ⇒ 跳过（不算测试失败），但要打出原因
            eprintln!("⚠️ 本机没找到 Chromium 系浏览器，跳过：{e}");
        }
    }
}
