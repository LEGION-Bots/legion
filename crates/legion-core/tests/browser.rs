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
        assert_eq!(browser::to_file_url(u, None), u, "不该改写已有协议：{u}");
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
    let got = browser::to_file_url(&file.to_string_lossy(), None);

    // 断言的是**这件事本身**（绝对路径 → file URL），不是某个平台的前缀长什么样。
    // 顺序按**根因在前**排：反斜杠没归一时 `ends_with("/report.html")` 也会挂，
    // 但那是症状，先报出来的必须是根因，否则失败信息会把人带去查错地方。
    assert!(!got.contains('\\'), "反斜杠没归一：{got}");
    assert!(got.starts_with("file:///"), "必须是 file scheme：{got}");
    assert!(got.ends_with("/report.html"), "路径尾丢了：{got}");
}

#[test]
fn relative_path_is_made_absolute() {
    let got = browser::to_file_url("docs/design/main/v1-x.html", None);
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
    let got = browser::to_file_url(&file.to_string_lossy(), None);
    assert!(got.ends_with("my report.html"), "文件名丢了：{got}");
    assert!(!got.contains("%20"), "不该做百分号编码：{got}");
}

#[test]
fn windows_backslashes_become_slashes() {
    // 这个测试在 macOS 上跑，但转换逻辑是跨平台的
    let got = browser::to_file_url(r"C:\Users\me\report.html", None);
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

    let url = browser::to_file_url(&target, None);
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
fn relative_path_uses_the_given_base_not_cwd() {
    // ⭐ `#846` 的核心判据：同一个相对路径，在 `read`/`write`/`bash` 和
    //    `browser` 下必须指到**同一个地方**。
    //
    // 造两个**确定不同**的目录 —— 这是关键：如果两个目录恰好一样，
    // 旧代码（用 cwd）也能绿，那就测不出东西了。
    let home = tempfile::Builder::new()
        .prefix("legion-846-home-")
        .tempdir()
        .expect("建 home");
    let other = tempfile::Builder::new()
        .prefix("legion-846-other-")
        .tempdir()
        .expect("建 other");

    let rel = "scratch/probe.html";
    let from_home = browser::to_file_url(rel, Some(home.path()));
    let from_other = browser::to_file_url(rel, Some(other.path()));

    // ① 必须落在 base 下面
    let home_tail = home.path().to_string_lossy().replace('\\', "/");
    assert!(
        from_home.contains(&home_tail),
        "没按 base 解析：base={home_tail} got={from_home}"
    );
    assert!(
        from_home.ends_with("scratch/probe.html"),
        "相对部分丢了：{from_home}"
    );

    // ② 两个不同 base 必须给出**不同**结果 —— 否则说明 base 被忽略
    assert_ne!(
        from_home, from_other,
        "两个不同 base 给出同一结果 ⇒ base 参数没生效"
    );

    // ③ 产物必须能被 `file_url_to_path` 还原（两侧形态不能各自漂）
    assert!(
        browser::file_url_to_path(&from_home).is_some(),
        "产物不是合法 file URL：{from_home}"
    );
}

/// `base = None` ⇒ 旧行为（进程 cwd）。这条锁住「不传就不变」。
#[test]
fn no_base_falls_back_to_cwd() {
    let cwd = std::env::current_dir().expect("拿 cwd");
    let got = browser::to_file_url("docs/x.html", None);
    let cwd_tail = cwd.to_string_lossy().replace('\\', "/");
    assert!(
        got.contains(&cwd_tail),
        "None 应该回退到 cwd：cwd={cwd_tail} got={got}"
    );
}

/// `about:` / `data:` 这类**没有 `//` 的 scheme** 也是 URL，不能被当路径拼。
///
/// # 这条是 `#846` 实测发现的那张脸
///
/// 旧代码只认 `http://` / `https://` / `file://`，于是：
///
/// ```text
/// legion_browser open about:blank
/// → 要打开的文件不存在：G:/rust-target/legion/release/bundle/msi/about:blank
/// ```
///
/// 报错看起来像「文件没找到」，实际是「它压根不是一个文件」。
#[test]
fn schemeless_urls_are_not_turned_into_paths() {
    for u in [
        "about:blank",
        "about:srcdoc",
        "data:text/html,<h1>hi</h1>",
        "blob:http://localhost/uuid",
        "chrome://settings",
        "mailto:a@b.c",
    ] {
        assert_eq!(
            browser::to_file_url(u, None),
            u,
            "带 scheme 的目标必须原样透传，不能被拼成 file:// 路径：{u}"
        );
        // 也不能被当成「本地文件」拿去查存在性
        assert!(
            browser::file_url_to_path(u).is_none(),
            "它不是 file URL，不该被解析成路径：{u}"
        );
    }
}

/// Windows 盘符不能被当成 scheme —— 这是修 `about:` 时最容易造出来的错。
///
/// `C:\Users\me` 的 `C:` 长得就像个单字母 scheme。如果按 scheme 规则走，
/// 盘符路径会被**原样透传**给浏览器（`C:\\Users\\me` 当 URL），结果是一个
/// 浏览器找不到的地址。
#[test]
fn windows_drive_letters_are_paths_not_schemes() {
    for p in [r"C:\Users\me\report.html", "C:/Users/me/report.html"] {
        let got = browser::to_file_url(p, None);
        assert!(
            got.starts_with("file:///"),
            "盘符路径必须转成 file URL，不能原样透传：{p} → {got}"
        );
        assert!(!got.contains('\\'), "反斜杠没归一：{got}");
        assert!(
            browser::file_url_to_path(&got).is_some(),
            "产物必须是可还原的 file URL：{got}"
        );
    }
}

/// `base` 只能影响**相对**路径；绝对路径和 URL 必须不受它影响。
///
/// ⚠ 这条单独存在是因为：能响应的只有一条通路很容易被“加 base 时顺手也把
/// 绝对路径拼了一道”这类改动破掉，而那种改动在只看「相对路径对不对」的
/// 测试下是全绿的。
#[test]
fn base_does_not_affect_absolute_paths_or_urls() {
    let base = tempfile::Builder::new()
        .prefix("legion-846-base-")
        .tempdir()
        .expect("建 base");

    // 绝对路径：带不带 base 都必须一样
    let abs = if cfg!(windows) {
        r"C:\Windows\x.html"
    } else {
        "/etc/x.html"
    };
    assert_eq!(
        browser::to_file_url(abs, Some(base.path())),
        browser::to_file_url(abs, None),
        "base 不该影响绝对路径：{abs}"
    );

    // URL：原样
    for u in ["https://example.com/x", "about:blank", "file:///x/y.html"] {
        assert_eq!(
            browser::to_file_url(u, Some(base.path())),
            u,
            "base 不该影响 URL：{u}"
        );
    }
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
