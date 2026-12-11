//! 视口对齐之后**画面还在动吗** —— 这条判据是 2026-12-11 那次线上回归的直接产物。
//!
//! ```text
//! cargo test -p legion-ides --test cast_restart_live -- --ignored --nocapture
//! ```
//!
//! ⚠️ 默认 `#[ignore]`：要真 Chrome。跳过 ≠ 通过，交付说明里要明写「本机真机跑过」。
//!
//! ## 为什么单独一条（不改 `cast_viewport_live`）
//!
//! `cast_viewport_live` 判的是**数字**：窗口尺寸、视口尺寸、比例、有没有被夹。
//! 那些判据全绿，用户看到的却是**一张定格的旧画面** —— 因为
//! `Browser.setWindowBounds` 会把已开的 screencast 静默冻死：
//! 会话仍 active、不报任何错、改回原尺寸也不恢复。
//!
//! 于是「窗口跟了、比例也对了」和「用户看到画面在动」是两件事，
//! 数字判据**结构上抓不到**后者。这个文件专门补后者：
//!
//! 1. 基线：会话真在出帧（否则后面「resize 后 0 帧」是假绿）。
//! 2. `fit_window` 改完窗口 ⇒ 旧会话**帧数掉到 0**（复现根因；这条要是红了，
//!    说明 Chrome 行为变了，修法和 spec 都得跟着改）。
//! 3. 关旧会话 + 新建一路 ⇒ **帧回来了**，且帧报的 CSS 视口 ≈ fit 的目标视口
//!    （证明新流看的是改完之后的窗口，不是旧画面）。
//! 4. 再 resize 一次、再重建 ⇒ 还是能出帧（可重复，不是一次性运气）。

use std::path::Path;
use std::time::{Duration, Instant};

use computer_use::browser::cast::{CastEvent, CastSession, ScreencastConfig, Size};
use computer_use::browser::{BrowserCommand, BrowserOptions};
use legion_ides::cast_viewport::{fit_window, PanelSize, ScreenSize};

/// 本机真实屏幕可用区（跟 `cast_viewport_live` 同一口径）。
fn screen() -> ScreenSize {
    ScreenSize {
        w: 2560.0,
        h: 1392.0,
    }
}

struct ManagedBrowser {
    session: String,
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
        .expect("起浏览器失败 —— 这个测试要求系统里装了 Chrome");
    let session = launched
        .get("session")
        .and_then(|v| v.as_str())
        .expect("launch 没返回 session")
        .to_string();
    ManagedBrowser { session }
}

fn debug_url(profile: &Path) -> String {
    let (port, _) = legion_core::browser::portfile::read_port_file(profile)
        .expect("读不到 cdp-port —— launch 之后它应该在 profile 目录里");
    format!("http://127.0.0.1:{port}")
}

/// 投屏配置：**不让 Chrome 缩帧**。
///
/// `ScreencastConfig::for_panel` 是给「喂模型看图」那套用的（按 picture budget 缩到
/// 1280×1568 / 1.2MP 内）。这里判的是「帧还在不在动」，缩放只会引入 `shapes_agree`
/// 的第二类噪声 —— 所以 max 给到不缩的值，帧 = 视口（少一个变量）。
fn cast_config() -> ScreencastConfig {
    let viewport = Size::new(1920, 1920);
    ScreencastConfig {
        viewport,
        max: viewport,
        quality: 70,
    }
}

fn cast_options(url: String) -> BrowserOptions {
    BrowserOptions {
        debug_url: Some(url),
        no_command_cap: true,
        ..Default::default()
    }
}

/// 让页面持续重绘 —— 静止页不产帧，会把「冻死」和「本来就没画面」混成一件事。
///
/// 用 `requestAnimationFrame` 改背景色：只要标签页可见（无头不最小化即可），
/// 每帧都会触发一次合成 ⇒ 有东西可截。
fn start_repainting(profile: &Path) {
    let opts = BrowserOptions {
        debug_url: Some(debug_url(profile)),
        ..Default::default()
    };
    let script = "(function(){let i=0;function f(){document.body.style.background=\
                  'hsl('+((i+=7)%360)+',90%,50%)';requestAnimationFrame(f)}f();return 'ok'})()";
    let mut last = String::new();
    // 新连接偶发 session 失效（B 阶段实测 ~10%），纯读重试一次。
    for attempt in 0..2 {
        match computer_use::browser::run(
            BrowserCommand::Eval {
                target: None,
                script: script.to_string(),
                timeout_ms: Some(10_000),
                await_promise: false,
            },
            &opts,
        ) {
            Ok(_) => return,
            Err(e) => last = e.to_string(),
        }
        eprintln!("起重绘第 {} 次失败：{last}", attempt + 1);
    }
    panic!("起重绘失败：{last}");
}

/// 收一段时间的帧，返回（帧数，最后一帧报的 CSS 视口，会话结束原因）。
///
/// ⚠️ 会话「意外结束」不在这里 panic：那正是要看的东西之一（冻死 / 被掐断都不该
/// 静默当成「0 帧」）。由调用方按判据决定算不算失败，并把原话打出来。
fn collect(cast: &CastSession, window: Duration) -> (usize, Option<(f64, f64)>, Option<String>) {
    let deadline = Instant::now() + window;
    let mut frames = 0usize;
    let mut css = None;
    let mut ended = None;
    while Instant::now() < deadline {
        match cast.next(Duration::from_millis(200)) {
            Some(CastEvent::Frame(frame)) => {
                frames += 1;
                css = Some((frame.css.width as f64, frame.css.height as f64));
            }
            Some(CastEvent::Ended { error }) => {
                ended = error;
                break;
            }
            // None = 这一段没帧（静止页的正常情况），继续等满窗口。
            None => {}
        }
    }
    (frames, css, ended)
}

#[ignore = "要真浏览器：cargo test -p legion-ides --test cast_restart_live -- --ignored"]
#[test]
fn screencast_survives_a_window_resize_by_being_rebuilt() {
    let dir = tempfile::tempdir().expect("建临时 profile 失败");
    let profile = dir.path();
    let _browser = launch_headless(profile);
    start_repainting(profile);

    let opts = cast_options(debug_url(profile));
    let panel = PanelSize { w: 577.0, h: 922.0 };

    // ── 1. 基线：旧会话真的在出帧 ────────────────────────────────
    let first = CastSession::start(&opts, None, cast_config()).expect("建第一路投屏失败");
    let (base_frames, base_css, base_ended) = collect(&first, Duration::from_millis(1500));
    eprintln!("基线：{base_frames} 帧，css={base_css:?}，ended={base_ended:?}");
    assert!(
        base_frames > 0,
        "基线 1.5s 一帧都没有 —— 后面「resize 后 0 帧」就证明不了任何事（页面没在重绘？）"
    );

    // ── 2. 改窗口：旧会话必须掉到 0 帧（复现根因）────────────────
    let out = fit_window(profile, panel, screen()).expect("fit_window 失败");
    assert!(out.changed, "第一轮 fit 应该真改了窗口");
    let (after_resize, _, after_ended) = collect(&first, Duration::from_millis(2000));
    eprintln!("resize 后：{after_resize} 帧，ended={after_ended:?}");
    // 真实现象（2026-12-11 实测）：resize 之后这一路流**必死**，只是怎么死的有两种：
    // - 浏览器压根不再推帧（原始 CDP 探针看到的就是这个）
    // - 推一帧尺寸跟视口对不上的帧，被 computer-use 的 `shapes_agree` 判死
    //   （Rust 侧看到的是这个，Frame 302×482 vs 视口 758×482 ⇒ 会话 Ended）
    // 两种都等于「用户眼前那张画面不动了」。
    assert!(
        after_ended.is_some() || after_resize == 0,
        "resize 之后旧会话居然还在正常出帧（{after_resize} 帧、没有结束）—— 根因变了：\
         先改这个测试的结论与 spec，再看 cast_tool 里的重建是不是还必要"
    );

    // ── 3. 重建：帧必须回来，且看的是新窗口 ─────────────────────
    assert!(
        first.close(Duration::from_millis(1500)),
        "关旧会话超时 —— 旧连接不断开，浏览器那边 screencast 还占着，新会话会拿不到帧"
    );
    let second = CastSession::start(&opts, None, cast_config())
        .expect("重建投屏失败（很可能旧连接没断干净）");
    let (rebuilt_frames, css, rebuilt_ended) = collect(&second, Duration::from_millis(2000));
    eprintln!("重建后：{rebuilt_frames} 帧，css={css:?}，ended={rebuilt_ended:?}");
    assert!(
        rebuilt_frames > 0,
        "重建之后 2s 仍然 0 帧 —— 画面会定格在用户眼前（这就是 2026-12-11 的线上故障）"
    );
    let (cw, ch) = css.expect("有帧就一定有 css 尺寸");
    assert!(
        (cw - out.plan.viewport.0).abs() <= 2.0 && (ch - out.plan.viewport.1).abs() <= 2.0,
        "新流的 CSS 视口 {cw}x{ch} 跟 fit 的目标 {:?} 不符 —— 新会话看的是旧窗口？",
        out.plan.viewport
    );

    // ── 4. 再来一轮：这不是一次性运气 ────────────────────────────
    let wide = PanelSize {
        w: 1000.0,
        h: 600.0,
    };
    let out2 = fit_window(profile, wide, screen()).expect("第二轮 fit_window 失败");
    assert!(out2.changed, "第二轮换了面板尺寸，应该再改一次窗口");
    let (still_running, _, still_ended) = collect(&second, Duration::from_millis(1500));
    eprintln!("第二轮 resize 后：{still_running} 帧，ended={still_ended:?}");
    assert!(
        still_ended.is_some() || still_running == 0,
        "第二次 resize 之后旧会话还活着 —— 跟第一次不一致，得查清楚再往下走"
    );
    assert!(second.close(Duration::from_millis(1500)), "关第二路超时");
    let third = CastSession::start(&opts, None, cast_config()).expect("第二次重建失败");
    let (third_frames, _, third_ended) = collect(&third, Duration::from_millis(2000));
    eprintln!("第二次重建后：{third_frames} 帧，ended={third_ended:?}");
    assert!(third_frames > 0, "第二次重建之后又没帧了 —— 重建不可重复");
    let _ = third.close(Duration::from_millis(1500));
}
