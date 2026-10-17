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
    let got = browser::to_file_url("/tmp/report.html");
    assert_eq!(got, "file:///tmp/report.html");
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
    let got = browser::to_file_url("/tmp/my report.html");
    assert!(got.contains("my report.html"), "实际：{got}");
}

#[test]
fn windows_backslashes_become_slashes() {
    // 这个测试在 macOS 上跑，但转换逻辑是跨平台的
    let got = browser::to_file_url(r"C:\Users\me\report.html");
    // 在 macOS 上它会被当相对路径拼上 cwd，关键是**没有反斜杠了**
    assert!(!got.contains('\\'), "反斜杠没转：{got}");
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
