//! E 视口地基的**真机**判据：面板尺寸 → 真浏览器窗口 → 投屏帧比例锁死。
//!
//! ```text
//! cargo test -p legion-ides --test cast_viewport_live -- --ignored --nocapture
//! ```
//!
//! ⚠️ **默认 `#[ignore]`**：CI 机器不保证装了 Chrome。跳过 ≠ 通过 ——
//! 交付说明里要明写「本机真机跑过」。
//!
//! ## 这些判据为什么必须真机
//!
//! `plan_fit` 的算术在 `cast_viewport::tests` 里已经单测过了（含阿呆的反例）。
//! 这里要证的是另一半 —— **CDP 真的把窗口改成了那个尺寸，且帧真的跟着变**：
//!
//! 1. 改窗口之前帧比例**不等于**面板比例（否则后面那条「锁死」是假绿）。
//! 2. `fit_window` 之后帧比例**严格等于**面板比例 —— 这就是 `object-fit: contain`
//!    不再留黑边的充分条件。
//! 3. 两条独立路径（`fit_window` 自己读的 / `computer_use::run` 读的）拿到**同一个**
//!    视口尺寸 —— 防「模块自己说改好了，实际没改」。
//! 4. 浏览器死了要报**真 CDP 错误**，不许静默返回一个成功。

use std::path::Path;

use legion_ides::cast_viewport::{fit_window, FitNote, PanelSize, ScreenSize};

/// 本机真实屏幕（2560×1440 @1.5，任务栏 48 ⇒ avail 1392）。
///
/// ⚠️ 不能从页面读：**无头 Chrome 的 `screen.avail*` 是虚拟的 800×600**（实测），
/// 用它算 `k` 的上界会把所有面板都判成超屏。
fn screen() -> ScreenSize {
    ScreenSize {
        w: 2560.0,
        h: 1392.0,
    }
}

struct ManagedBrowser {
    session: String,
}

impl ManagedBrowser {
    fn kill_keeping_profile(mut self) {
        let _ = computer_use::browser::launch::quit(Some(&self.session), false);
        self.session.clear();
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
        .expect("起浏览器失败 —— 这个测试要求系统里装了 Chrome");
    let session = launched
        .get("session")
        .and_then(|v| v.as_str())
        .expect("launch 没返回 session")
        .to_string();
    ManagedBrowser { session }
}

/// 用**另一条通道**（computer_use 的短连接）读视口，作为交叉验证。
fn viewport_by_computer_use(profile: &Path) -> (f64, f64) {
    let (port, _) = legion_core::browser::portfile::read_port_file(profile)
        .expect("读不到 cdp-port —— launch 之后它应该在 profile 目录里");
    let opts = computer_use::browser::BrowserOptions {
        debug_url: Some(format!("http://127.0.0.1:{port}")),
        ..Default::default()
    };
    let read = || {
        computer_use::browser::run(
            computer_use::browser::BrowserCommand::Eval {
                target: None,
                script: "innerWidth + 'x' + innerHeight".to_string(),
                timeout_ms: Some(10_000),
                await_promise: false,
            },
            &opts,
        )
    };
    let value = match read() {
        Ok(v) => v,
        Err(first) => {
            eprintln!("读视口第一次失败（已知 10% session 失效），重试：{first}");
            read().expect("读视口重试也失败")
        }
    };
    let raw = value
        .get("result")
        .and_then(|v| v.as_str())
        .expect("没拿到 innerWidth 字符串");
    let (w, h) = raw.split_once('x').expect("解析 innerWidth x innerHeight 失败");
    (
        w.parse().expect("宽度不是数字"),
        h.parse().expect("高度不是数字"),
    )
}

#[ignore = "要真浏览器：cargo test -p legion-ides --test cast_viewport_live -- --ignored"]
#[test]
fn fit_window_locks_the_frame_ratio_to_the_panel() {
    let dir = tempfile::tempdir().expect("建临时 profile 失败");
    let profile = dir.path();
    let _browser = launch_headless(profile);

    // 真实现网的面板（2026-12-11 右栏截图实测 577×922）。
    let panel = PanelSize { w: 577.0, h: 922.0 };
    let panel_ratio = panel.w / panel.h;

    // ── 判据 1：改之前**不是**这个比例（否则后面锁死是假绿）─────────
    let (w0, h0) = viewport_by_computer_use(profile);
    let before_ratio = w0 / h0;
    println!("fit 之前：{w0}×{h0}（比例 {before_ratio:.4}），面板比例 {panel_ratio:.4}");
    assert!(
        (before_ratio - panel_ratio).abs() > 0.2,
        "前提不成立：起出来的浏览器就已经铺满了（{w0}×{h0}），这条测试证明不了任何事"
    );

    // ── 判据 2：fit 之后帧比例严格等于面板比例 ─────────────────────
    let outcome = fit_window(profile, panel, screen()).expect("fit_window 失败");
    println!(
        "fit 之后：计划 {:?}（note={}）/ 实测 {:?} / chrome={:?} / clamped={}",
        outcome.plan.viewport,
        outcome.plan.note.as_str(),
        outcome.actual,
        outcome.chrome,
        outcome.clamped
    );

    assert_eq!(outcome.plan.note, FitNote::Exact, "577×922 面板应该 1:1");
    assert!(!outcome.clamped, "无头下不该被夹，实测 {}", outcome.clamped);

    let actual_ratio = outcome.actual.0 / outcome.actual.1;
    assert!(
        (actual_ratio - panel_ratio).abs() < 0.01,
        "帧比例 {actual_ratio:.4} 必须等于面板比例 {panel_ratio:.4}"
    );

    // ── 判据 3：另一条通道读到同一个视口（防「自己说改好了」）─────────
    let (w1, h1) = viewport_by_computer_use(profile);
    println!("computer_use 通道读到：{w1}×{h1}");
    assert!(
        (w1 - outcome.actual.0).abs() <= 1.0 && (h1 - outcome.actual.1).abs() <= 1.0,
        "两条通道读数必须一致：fit 说 {:?}，computer_use 说 {w1}×{h1}",
        outcome.actual
    );
}

#[ignore = "要真浏览器：cargo test -p legion-ides --test cast_viewport_live -- --ignored"]
#[test]
fn narrow_panel_is_enlarged_to_the_minimum_viewport_width() {
    let dir = tempfile::tempdir().expect("建临时 profile 失败");
    let profile = dir.path();
    let _browser = launch_headless(profile);

    // 面板宽 500 < 最小视口宽 512 ⇒ 视口放大到 512 保桌面布局。
    let panel = PanelSize { w: 500.0, h: 400.0 };
    let outcome = fit_window(profile, panel, screen()).expect("fit_window 失败");
    println!(
        "窄面板：计划 {:?}（note={}）/ 实测 {:?}",
        outcome.plan.viewport,
        outcome.plan.note.as_str(),
        outcome.actual
    );

    assert_eq!(outcome.plan.note, FitNote::Enlarged);
    assert!(
        (outcome.actual.0 - 512.0).abs() <= 1.0,
        "视口宽必须保底 512，实测 {}",
        outcome.actual.0
    );
    let panel_ratio = panel.w / panel.h;
    let actual_ratio = outcome.actual.0 / outcome.actual.1;
    assert!(
        (actual_ratio - panel_ratio).abs() < 0.01,
        "放大之后比例仍必须相等：{actual_ratio:.4} vs {panel_ratio:.4}"
    );
}

#[ignore = "要真浏览器：cargo test -p legion-ides --test cast_viewport_live -- --ignored"]
#[test]
fn dead_browser_reports_a_real_cdp_error() {
    let dir = tempfile::tempdir().expect("建临时 profile 失败");
    let profile = dir.path();
    let browser = launch_headless(profile);

    // 真故障的样子：浏览器死了、profile 和 cdp-port 都还在（照 cast_control_live 的模板）。
    let (port, _) = legion_core::browser::portfile::read_port_file(profile)
        .expect("前置：关掉浏览器前应该能读到 cdp-port");
    browser.kill_keeping_profile();
    std::fs::write(
        profile.join("cdp-port"),
        format!("{port}\nstale-browser\n"),
    )
    .expect("写回 cdp-port 失败");

    let err = fit_window(profile, PanelSize { w: 577.0, h: 922.0 }, screen())
        .expect_err("浏览器已经死了，fit_window 不许返回成功");
    println!("死浏览器报错：{err}");
    assert!(
        err.contains("连不上 agent 浏览器") || err.contains("Connection"),
        "错误里要带底层原话，实际：{err}"
    );
}
