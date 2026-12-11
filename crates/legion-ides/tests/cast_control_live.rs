//! 真机判据 —— `cast_nav` 打的是**真浏览器 + 真 CDP**，不是 mock。
//!
//! ## 为什么要这个文件，而不是只留单测
//!
//! `cast_control.rs` 里的单测只证明**解析**对（`back` 认得出、地址补 scheme 对）。
//! 「命令真能把页面导航过去」这一半，单测原理上证明不了 —— 它要一个能跑的
//! Chromium。B 阶段的验收判据（spec §5 B）写的就是「**真浏览器上点导航，URL 与
//! 页面真变化**；断连时命令明确报错」，所以它必须在这里被跑一次。
//!
//! ## 怎么跑
//!
//! ```text
//! cargo test -p legion-ides --test cast_control_live -- --ignored --nocapture
//! ```
//!
//! ⚠️ **默认 `#[ignore]`**：CI 机器不保证装了 Chrome。这不是「跳过等于通过」——
//! 跳过会在输出里留一行 `ignored`，而验收要求里会明写「本机真机跑过」。
//! 把它设成默认跑，会在没浏览器的机器上红成一片，然后大家学会无视它。
//!
//! ## 判据清单（每条都**真断言**，不是打印看看）
//!
//! 1. `navigate` 到 A → 返回 URL 是 A，且页面 `document.title` 真是 A 的
//! 2. `navigate` 到 B → URL 与 title 都是 B（证明真的换页了，不是复用旧值）
//! 3. `back` → 回到 A
//! 4. `forward` → 再到 B
//! 5. `reload` → 仍在 B（刷新不改变地址）
//! 6. **5 页历史逐个后退，每次只退一步**（见下）
//! 7. 浏览器被关掉之后 → 命令**报错**，不返回成功
//!
//! ### 第 6 条为什么单独立一条
//!
//! `cast_control::run_once_with_retry` 会在「session 失效」时重试一次。对纯读
//! （`location.href`）重试无害，对 `back` 就必须证明**不会多退一步**——
//! 否则「重试」就成了「把用户的历史吃掉一格」。
//!
//! 实测依据：30 次连续短连接稳定失败 3 次（10%），所以这条判据在多页历史上
//! 每跑一轮都有很高概率真的踩到重试路径 —— 它不是纸面推演。
//!
//! ### 第 7 条是不静默失败的硬证据
//!
//! 若哪天 `cast_nav` 改成吞掉连接错误、返回空 URL 当成功，它会红。

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;

use legion_ides::cast_control::{cast_nav, NavAction};

/// 起一个只服务 `/p1` … `/p5` 的小 HTTP 服务，返回监听地址。
///
/// ## ⚠️ 为什么不用 `file://`
///
/// 第一次写这个测试用的就是 `file://`，结果是：
/// ```text
/// 导航失败：timeout: the navigation did not start within 2000 ms:
///           the page is still the document it was before, at "about:blank"
/// ```
/// 不是 `cast_nav` 的 bug —— 是 **Chrome 不许从 `about:blank` 的 opaque origin
/// 跳到 `file://`**（"Not allowed to load local resource"）。`computer-use` 把这种
/// 情况叫 “refused URL”，并通过 2 秒「导航到底没开始」的提示报出来。
/// 真机上用户也会碰到同一件事：在地址栏输 `file://` 会被浏览器拒。
///
/// 既然投屏看的本来就是 http 页面，测试就用真 HTTP —— 少一条环境差异。
fn spawn_fixture_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑不到测试端口");
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            // GET /p3 HTTP/1.1 —— 只要路径，别的都吃不完（我们只回 200 + close）
            let path = request_line.split_whitespace().nth(1).unwrap_or("/");
            let page = path.trim_start_matches('/').to_string();
            let title = format!("PAGE-{page}");
            let html = format!("<!doctype html><title>{title}</title><h1>{page}</h1>");
            // no-store：`reload` 必须真回一个新 document，不能吃缓存
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
                 Cache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                html.len(),
                html
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    format!("http://127.0.0.1:{}", addr.port())
}

/// 起一个真浏览器并保证测试怎么退出都会收掉它（panic 也收）。
struct ManagedBrowser {
    session: String,
}

impl ManagedBrowser {
    /// 杀掉浏览器进程但**保留 profile 目录**（含 `cdp-port` 文件）。
    ///
    /// 这是真实故障的样子：浏览器崩了 / 被任务管理器干掉 / 被别的程序杀了 ——
    /// profile 资产还在，只是没人应答。比「连 profile 都删了」严得多：
    /// 后者在 `debug_url_from_profile` 那一步就返回了，根本进不了 CDP。
    fn kill_keeping_profile(mut self) {
        let _ = computer_use::browser::launch::quit(Some(&self.session), false);
        self.session.clear(); // 别让 Drop 再 quit 一次
    }
}

impl Drop for ManagedBrowser {
    fn drop(&mut self) {
        if self.session.is_empty() {
            return;
        }
        // ⚠️ 带 session 名 quit：`None` 会取「最近一条」，可能误杀旁边跑着的浏览器。
        let _ = computer_use::browser::launch::quit(Some(&self.session), true);
    }
}

fn launch_headless(profile: &Path) -> ManagedBrowser {
    let launched =
        computer_use::browser::launch::launch(computer_use::browser::launch::LaunchRequest {
            headless: true,
            profile: profile.to_str(),
            ..Default::default()
        })
        .expect("起浏览器失败 —— 这个测试要求系统里装了 Chrome（Windows 默认路径或 PATH）");

    let session = launched
        .get("session")
        .and_then(|v| v.as_str())
        .expect("launch 没返回 session —— 后面没法精确 quit")
        .to_string();
    ManagedBrowser { session }
}

fn debug_url(profile: &Path) -> String {
    let (port, _) = legion_core::browser::portfile::read_port_file(profile)
        .expect("读不到 cdp-port —— launch 之后它应该已经在 profile 目录里");
    format!("http://127.0.0.1:{port}")
}

/// 页面标题 —— 用 CDP `Eval` 读，证明 **DOM 真变了**而不只是 URL 字符串变了。
///
/// ⚠️ 这里自己再包一层重试，理由同 `run_once_with_retry`：裸 `run` 有 10% 的
/// session 失效。测试要测的是「导航对不对」，不该被这个已知噪声干扰成假红。
fn page_title(profile: &Path) -> String {
    let opts = computer_use::browser::BrowserOptions {
        debug_url: Some(debug_url(profile)),
        ..Default::default()
    };
    let eval = || {
        computer_use::browser::run(
            computer_use::browser::BrowserCommand::Eval {
                target: None,
                script: "document.title".to_string(),
                timeout_ms: Some(10_000),
                await_promise: false,
            },
            &opts,
        )
    };
    let value = match eval() {
        Ok(v) => v,
        Err(first) => {
            eprintln!("读 title 第一次失败（已知 10% session 失效），重试：{first}");
            eval().expect("读 title 重试也失败 —— 这不是已知噪声")
        }
    };
    value
        .get("result")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}

fn nav(profile: &Path, action: NavAction) -> String {
    cast_nav(profile, action)
        .unwrap_or_else(|e| panic!("导航失败：{e}"))
        .url
}

#[test]
#[ignore = "要真浏览器：cargo test -p legion-ides --test cast_control_live -- --ignored"]
fn nav_drives_a_real_browser_and_fails_loudly_when_it_dies() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("profile");
    std::fs::create_dir_all(&profile).unwrap();

    let base = spawn_fixture_server();
    let url = |page: &str| format!("{base}/{page}");

    let browser = launch_headless(&profile);

    // ── 1. navigate → p1 ──
    let got = nav(&profile, NavAction::Navigate(url("p1")));
    assert_eq!(got, url("p1"), "navigate 应返回页面自己报的地址");
    assert_eq!(
        page_title(&profile),
        "PAGE-p1",
        "页面标题没变成 p1 —— 导航没真发生"
    );

    // ── 2. navigate → p2（换页，不是复用旧值）──
    let got = nav(&profile, NavAction::Navigate(url("p2")));
    assert_eq!(got, url("p2"), "第二次导航的地址不对");
    assert_eq!(page_title(&profile), "PAGE-p2", "第二次导航没生效");

    // ── 3. back → p1 ──
    let got = nav(&profile, NavAction::Back);
    assert_eq!(got, url("p1"), "后退应回到 p1");
    assert_eq!(page_title(&profile), "PAGE-p1", "后退没真的换页");

    // ── 4. forward → p2 ──
    let got = nav(&profile, NavAction::Forward);
    assert_eq!(got, url("p2"), "前进应回到 p2");
    assert_eq!(page_title(&profile), "PAGE-p2", "前进没真的换页");

    // ── 5. reload → 仍在 p2 ──
    let got = nav(&profile, NavAction::Reload);
    assert_eq!(got, url("p2"), "刷新不该改变地址");

    // ── 6. 5 页历史，逐个后退**只退一步** ──
    //
    // 这一条盯着 `run_once_with_retry` 的重试：如果「session 失效 ⇒ 重试」把
    // 一条已经执行过的 back 又发了一次，这里就会少一格（p5 → p3 而不是 p4）。
    for page in ["p3", "p4", "p5"] {
        let got = nav(&profile, NavAction::Navigate(url(page)));
        assert_eq!(got, url(page), "导航到 {page} 失败");
    }
    // 历史现在是：p1 → p2 → p3 → p4 → p5
    for expected in ["p4", "p3", "p2", "p1"] {
        let got = nav(&profile, NavAction::Back);
        assert_eq!(
            got,
            url(expected),
            "逐个后退应每次只退一步（重试不许吃掉历史）"
        );
    }

    // ── 7. 浏览器没了 ⇒ 必须报错 ──
    //
    // ⚠️ 为什么要手动写回 port 文件：`quit` 在 Windows 上走 `terminate_tree`
    //    分支，会**顺手删掉** `cdp-port`。不写回去，错误就只停在
    //    「读不到 cdp-port」那句 —— 那只证明了文件系统判断，没证明
    //    「CDP 连不上时会不会静默」。写回去，失败才发生在真正的连接那一步。
    let profile_for_check = profile.clone();
    let port_before = legion_core::browser::portfile::read_port_file(&profile_for_check)
        .expect("前置：关掉浏览器前应该能读到 cdp-port")
        .0;
    browser.kill_keeping_profile();
    std::fs::write(
        profile_for_check.join("cdp-port"),
        format!("{port_before}\nstale-browser\n"),
    )
    .expect("写回 cdp-port 失败");

    let dead = cast_nav(&profile_for_check, NavAction::Back);
    let err = dead.expect_err("浏览器已关，导航却没报错 —— 静默成功是最坏的失败");
    eprintln!("浏览器关掉后的报错原文：{err}");
    assert!(
        !err.contains("读不到 cdp-port"),
        "失败应该发生在 CDP 连接那一步，不是 port 文件判断：{err}"
    );
}
