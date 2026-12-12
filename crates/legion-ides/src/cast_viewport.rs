//! Phase3 · E 视口地基：把右栏面板的尺寸变成浏览器窗口的尺寸，让投屏帧比例恒等于面板比例。
//!
//! ## 为什么需要这一层
//!
//! 投屏是**只读 attach**：帧 = 浏览器真实视口。右栏是竖的、浏览器多半是横的，
//! `object-fit: contain` 只会把一条横带居中 —— 2026-12-11 实测：面板 577×922（0.63）
//! vs 帧 512×203（2.52），**方向相反、差 4 倍**，上下各空 386px。
//!
//! 这不是参数问题，`contain` / `cover` / 任何前端公式都救不了 —— 只有改浏览器。
//! 所以本模块做一件事：**面板 → 视口 → 窗口**，改真窗口（不改 DOM、不开 emulation，
//! 见 spec §2.6 阿呆 review 327 的签字口径）。
//!
//! ## 口径（煊 12-11 拍板：保底宽 + 缩小）
//!
//! - 面板宽 ≥ 最小视口宽：视口 = 面板，1:1。
//! - 面板宽 < 最小视口宽：视口按 `MIN_VIEWPORT_W / panelW` 放大，保住桌面布局，
//!   整体等比缩小显示，接受字变小。
//! - 面板本身比屏幕还大：缩到屏幕内（k < 1）。比例仍然严格相等，只是帧略小于面板。
//!
//! ## ⚠️ 三个真机实测打出来的坑（不是推测，2026-12-11）
//!
//! 1. **固定像素减量不是等比例缩放**（阿呆 review 327 打穿的）：窗口比例 == 面板比例
//!    推不出帧比例 == 面板比例，因为帧 = 窗口 − chrome。必须**以视口比例为目标反解**。
//! 2. **窗口超屏会被窗口管理器夹，夹完比例就坏了**。有头实测（2560×1440 @1.5，
//!    avail 2560×1392）：设 516×2099 ⇒ 实际 516×**1464**，视口 502×1369 ⇒
//!    比例 0.3667 vs 面板 0.25 ⇒ **黑边回来**。所以屏幕尺寸是硬约束，要夹 `k` 的上界。
//! 3. **无头 Chrome 的 `screen.availWidth/Height` 是虚拟 800×600**，不是真屏幕。
//!    ⇒ 屏幕尺寸**不能**从页面读，必须由前端（webview 的真实 screen）传进来。
//!
//! ## 谁提供什么
//!
//! | 值 | 来源 | 为什么 |
//! |---|---|---|
//! | 面板 w/h | 前端 `getBoundingClientRect`（投屏容器） | 只有前端知道布局 |
//! | 屏幕 w/h | 前端 `window.screen.availWidth/Height` | 无头页面报的是假屏幕（坑 3） |
//! | chrome 偏移 | 本模块**每次实测**（`窗口 − innerWidth`） | 无头 22×98、有头 15×94，硬编必错 |
//!
//! ## 不做的事
//!
//! - 不做高频跟随：前端 debounce 后调一次，拖动过程中不追（spec §2.5 未验那条）。
//! - 不碰 `Emulation.setDeviceMetricsOverride`（造假视口，阿呆 #1436 反对的那条）。
//! - 不 launch、不碰 profile：只 attach 到 agent 已经起好的浏览器。

use std::path::Path;

use chromiumoxide::cdp::browser_protocol::browser::{
    Bounds, GetWindowForTargetParams, SetWindowBoundsParams, WindowState,
};
use chromiumoxide::cdp::js_protocol::runtime::EvaluateParams;
use chromiumoxide::{Browser, Page};
use futures::StreamExt;

/// 视口宽下限（CSS px）。
///
/// 实测（2026-12-11）：无头 Chrome 视口窄不过 **512**、有头窄不过 **501**。
/// 取 512 这个上界 ⇒ 有头下也不会被硬夹（代价：有头最窄面板多保 11px，无害）。
const MIN_VIEWPORT_W: f64 = 512.0;

/// 设置窗口后等它生效再读回来的时间。窗口尺寸是异步应用的，
/// 立刻读会拿到旧值（实测 350–600ms 才稳定）。
const APPLY_SETTLE_MS: u64 = 250;

/// 面板尺寸（CSS px）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelSize {
    pub w: f64,
    pub h: f64,
}

/// 屏幕**可用**区域（CSS px）——前端 `window.screen.availWidth/availHeight`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenSize {
    pub w: f64,
    pub h: f64,
}

/// 窗口相对视口的固定偏移（窗口 = 视口 + insets）。**必须实测**，不能硬编。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChromeInsets {
    pub w: f64,
    pub h: f64,
}

/// 一次 fit 的计划。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitPlan {
    /// 视口相对面板的缩放系数。
    pub k: f64,
    /// 目标视口尺寸（= 投屏帧尺寸）。
    pub viewport: (f64, f64),
    /// 目标窗口尺寸（= 视口 + insets，取整前的值）。
    pub window: (f64, f64),
    pub note: FitNote,
}

/// 这次 fit 落在哪个口径分支上（日志/前端诊断用，三态不揉）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitNote {
    /// 面板 ≥ 最小视口宽：视口 = 面板，1:1。
    Exact,
    /// 面板窄于最小视口宽：视口放大保底宽，画面整体缩小。
    Enlarged,
    /// 保底宽与屏幕高不相交：窗口会被窗口管理器夹，**会留黑边**（煊已接受）。
    ScreenClamped,
    /// 面板本身比屏幕可用区还大：缩到屏幕内（k < 1），比例仍严格相等。
    Downscaled,
}

impl FitNote {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Enlarged => "enlarged",
            Self::ScreenClamped => "screen-clamped",
            Self::Downscaled => "downscaled",
        }
    }
}

/// 算一次 fit（**纯函数**，不碰 CDP —— 全部判据都能单测）。
///
/// 目标是**视口比例 == 面板比例**（因为帧 = 视口），再补 chrome 得到窗口。
/// 见文件头坑 1：以窗口比例为目标会留下正好是它声称要消灭的黑边。
pub fn plan_fit(panel: PanelSize, screen: ScreenSize, chrome: ChromeInsets) -> FitPlan {
    // 面板尺寸退化（面板还没布局、或读到 0）时没有「正确」答案，给一个安全的 1:1。
    let pw = if panel.w.is_finite() && panel.w >= 1.0 {
        panel.w
    } else {
        1.0
    };
    let ph = if panel.h.is_finite() && panel.h >= 1.0 {
        panel.h
    } else {
        1.0
    };

    // k 的下界：视口宽不得低于 Chrome 的最小视口宽（保底宽口径）。
    let k_low = (MIN_VIEWPORT_W / pw).max(1.0);

    // k 的上界：窗口必须落进屏幕可用区，否则会被夹、比例坏掉（坑 2）。
    let k_high_w = ((screen.w - chrome.w) / pw).max(0.0);
    let k_high_h = ((screen.h - chrome.h) / ph).max(0.0);
    let k_high = k_high_w.min(k_high_h);

    let (k, note) = if k_low <= k_high {
        // 正常区间：视口 = 面板（k=1）或按保底宽放大。
        let k = k_low;
        (
            k,
            if k > 1.0 {
                FitNote::Enlarged
            } else {
                FitNote::Exact
            },
        )
    } else if k_high >= 1.0 {
        // 窄面板：保底宽要求放大，但放大后窗口高会超屏 ⇒ **保底宽优先**，
        // 接受窗口管理器夹、接受黑边（煊 12-11 口径）。
        (k_low, FitNote::ScreenClamped)
    } else {
        // 面板本身比屏幕还大：缩小进屏幕，比例仍严格相等。
        (k_high, FitNote::Downscaled)
    };

    let viewport = (pw * k, ph * k);
    let window = (viewport.0 + chrome.w, viewport.1 + chrome.h);
    FitPlan {
        k,
        viewport,
        window,
        note,
    }
}

/// 一次 fit 的结果 —— 计划 + **实测回来的**值（用于判「有没有被夹」）。
#[derive(Debug, Clone, PartialEq)]
pub struct FitOutcome {
    pub plan: FitPlan,
    /// 设置后页面自己报的视口（= 真实的投屏帧尺寸）。
    pub actual: (f64, f64),
    /// 实测 chrome 偏移（这次 fit 用的）。有头/无头不同，只做记录。
    pub chrome: ChromeInsets,
    /// 目标视口与实测视口差 > 2px ⇒ 被窗口管理器夹过（比例可能不等）。
    pub clamped: bool,
    /// 这次**真的**改了窗口尺寸吗。
    ///
    /// `false` = 窗口本来就等于目标值，一个字没动 ⇒ 调用方**不该重建投屏会话**。
    /// 为什么这条要一路带出去：`setWindowBounds` 一改窗口，这一路 screencast
    /// 就会结束（帧泵 EOF，前端定格），所以改了就**必须重建**；
    /// 而 ResizeObserver 会在很多无关变化下触发（滚动条出现、字体加载、父容器动画）
    /// —— 每次都重建等于每次闪一下。
    pub changed: bool,
}

/// 从 per-agent profile 读 cdp-port、attach、读几何、设窗口、再读回来校验。
///
/// 错误一律带底层原话（spec §6 不静默失败）。
pub fn fit_window(
    profile: &Path,
    panel: PanelSize,
    screen: ScreenSize,
) -> Result<FitOutcome, String> {
    // 连谁只问 `browser_session`（单一入口，与 cast_control / cast_start 同源），
    // 它顺带 `list_targets` 探活，僵尸 port 文件会被挡在这一层。
    let debug_url = super::browser_session::attach_from_disk(profile)
        .map(|session| session.cdp_url)
        .ok_or_else(|| {
            "agent 还没打开浏览器（读不到 cdp-port，或进程已退出）—— 先让这个伙伴开一个浏览器"
                .to_string()
        })?;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("建 CDP runtime 失败：{e}"))?;

    let (browser, mut handler) = runtime
        .block_on(Browser::connect(&debug_url))
        .map_err(|e| format!("连不上 agent 浏览器（改窗口尺寸）：{e}"))?;

    // handler 必须在整个命令期间活着：它驱动 CDP 消息泵，drop 掉就再也收不到回复。
    runtime.spawn(async move { while handler.next().await.is_some() {} });

    runtime.block_on(async move { fit_with_browser(browser, panel, screen).await })
}

async fn fit_with_browser(
    mut browser: Browser,
    panel: PanelSize,
    screen: ScreenSize,
) -> Result<FitOutcome, String> {
    let page = resolve_single_page(&mut browser).await?;
    let page = &page;

    // ── 1. 实测 chrome 偏移：窗口 − 视口 ──────────────────────────
    let before = page_geometry(page).await?;
    let target = page.target_id().clone();
    let got = browser
        .execute(
            GetWindowForTargetParams::builder()
                .target_id(target)
                .build(),
        )
        .await
        .map_err(|e| format!("读浏览器窗口失败：{e}"))?;
    let win = got.result;
    let window_w = win.bounds.width.unwrap_or(0) as f64;
    let window_h = win.bounds.height.unwrap_or(0) as f64;
    if window_w <= 0.0 || window_h <= 0.0 {
        return Err("读浏览器窗口失败：CDP 没给窗口宽高".to_string());
    }
    let chrome = ChromeInsets {
        w: (window_w - before.0).max(0.0),
        h: (window_h - before.1).max(0.0),
    };

    let plan = plan_fit(panel, screen, chrome);

    // ── 1.5 尺寸没变 ⇒ 到此为止，一个字不动 ────────────────────────
    // 差 ≤ 2px 当作「已经到位」：设窗口会让这一路 screencast 结束（必须重建才
    // 恢复，见 `cast_tool` 模块头），而这点抖动不值得让画面闪一下。
    let unchanged =
        (window_w - plan.window.0).abs() <= 2.0 && (window_h - plan.window.1).abs() <= 2.0;
    if unchanged {
        tracing::debug!(
            window = ?(window_w, window_h),
            viewport = ?before,
            "窗口已是目标尺寸，跳过（不改窗口、不重建投屏）"
        );
        return Ok(FitOutcome {
            plan,
            actual: before,
            chrome,
            clamped: false,
            changed: false,
        });
    }

    // ── 2. 设窗口（带 windowState: normal，否则最大化状态下设不进尺寸）──
    let bounds = Bounds::builder()
        .width(plan.window.0.round() as i64)
        .height(plan.window.1.round() as i64)
        .window_state(WindowState::Normal)
        .build();
    browser
        .execute(SetWindowBoundsParams::new(win.window_id, bounds))
        .await
        .map_err(|e| format!("改浏览器窗口尺寸失败：{e}"))?;

    // ── 3. 等生效，再读回来判「有没有被夹」──────────────────────
    tokio::time::sleep(std::time::Duration::from_millis(APPLY_SETTLE_MS)).await;
    let actual = page_geometry(page).await?;

    let clamped =
        (actual.0 - plan.viewport.0).abs() > 2.0 || (actual.1 - plan.viewport.1).abs() > 2.0;
    if clamped {
        tracing::warn!(
            want = ?plan.viewport,
            actual = ?actual,
            note = plan.note.as_str(),
            "视口没达到目标尺寸（窗口被夹：比例可能不等于面板，会留黑边）"
        );
    } else {
        tracing::debug!(
            k = plan.k,
            viewport = ?actual,
            note = plan.note.as_str(),
            "视口已对齐面板比例"
        );
    }

    Ok(FitOutcome {
        plan,
        actual,
        chrome,
        clamped,
        changed: true,
    })
}

/// 取**唯一**的那个页面来改窗口尺寸。
///
/// ⚠️ 跟 `cast_tool` / `cast_control` 同一条口径：**多 tab 不猜**。
/// 投屏那边 `resolve_page` 也是这么判的 ⇒ 两边要么同一个页面，要么一起报错，
/// 不会出现「投屏看的是 A、改窗口动的是 B」。
///
/// ⚠️ 不能直接用 `browser.pages()`：真机实测它在新连接上会**返回空**（target 列表
/// 还没同步完），后面就直接报「没有页面」。照 computer-use `resolve_page` 的做法：
/// `fetch_targets` 过滤 type=page，再重试 `get_page` 直到 attach 上、且等到主 frame
/// （新 attach 的 target 会先有 session、后才有 main frame）。
async fn resolve_single_page(browser: &mut Browser) -> Result<Page, String> {
    let targets = browser
        .fetch_targets()
        .await
        .map_err(|e| format!("列页面失败：{e}"))?;
    let pages: Vec<_> = targets.into_iter().filter(|t| t.r#type == "page").collect();
    let target = match pages.len() {
        0 => return Err("agent 的浏览器里没有页面（改窗口尺寸需要先有页面）".to_string()),
        1 => pages[0].target_id.clone(),
        n => {
            return Err(format!(
                "浏览器里开着 {n} 个页面，不知道投的是哪一个 —— 先关到只剩一个再改窗口尺寸"
            ))
        }
    };

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match browser.get_page(target.clone()).await {
            Ok(page) => {
                // 新 attach 的 target：有 session 了，main frame 还没到。
                let frame_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                loop {
                    match page.mainframe().await {
                        Ok(Some(_)) => return Ok(page),
                        Ok(None) if std::time::Instant::now() < frame_deadline => {
                            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                        }
                        Ok(None) => {
                            return Err("页面没有主 frame（还没加载好）—— 等一下再试".to_string())
                        }
                        Err(_) if std::time::Instant::now() < frame_deadline => {
                            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                        }
                        Err(e) => return Err(format!("读页面主 frame 失败：{e}")),
                    }
                }
            }
            Err(e) => {
                if std::time::Instant::now() >= deadline {
                    return Err(format!("页面不可 attach（等 5s 仍失败）：{e}"));
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// 页面自己报的视口尺寸 `(innerWidth, innerHeight)`（CSS px）。
///
/// ⚠️ 不走 `page.url()` / layout metrics 的缓存（B 阶段踩过 target cache 的坑），
/// 直接让页面算一次。
async fn page_geometry(page: &Page) -> Result<(f64, f64), String> {
    let params = EvaluateParams::builder()
        .expression("JSON.stringify({w:innerWidth,h:innerHeight})")
        .return_by_value(true)
        .build()
        .map_err(|e| format!("构造 evaluate 参数失败：{e}"))?;
    let result = page
        .execute(params)
        .await
        .map_err(|e| format!("读页面视口尺寸失败：{e}"))?;
    if let Some(exception) = result.result.exception_details {
        return Err(format!(
            "读页面视口尺寸失败：页面抛异常 {:?}",
            exception.text
        ));
    }
    let raw = result
        .result
        .result
        .value
        .and_then(|v| v.as_str().map(str::to_string))
        .ok_or_else(|| "读页面视口尺寸失败：页面没返回字符串".to_string())?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("读页面视口尺寸失败：{e}"))?;
    let w = parsed.get("w").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let h = parsed.get("h").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if w <= 0.0 || h <= 0.0 {
        return Err(format!("读页面视口尺寸失败：拿到 {w}×{h}"));
    }
    Ok((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 有头实测的 chrome 偏移（2560×1440 @1.5，窗口 600×1020 → 视口 585×926）。
    const HEADED: ChromeInsets = ChromeInsets { w: 15.0, h: 94.0 };
    /// 无头实测的 chrome 偏移（22×98）。
    const HEADLESS: ChromeInsets = ChromeInsets { w: 22.0, h: 98.0 };

    fn screen_2560() -> ScreenSize {
        ScreenSize {
            w: 2560.0,
            h: 1392.0,
        }
    }

    /// 核心判据：**视口比例必须严格等于面板比例**（否则 contain 会留黑边）。
    fn assert_ratio_locked(plan: &FitPlan, panel: PanelSize) {
        let panel_ratio = panel.w / panel.h;
        let viewport_ratio = plan.viewport.0 / plan.viewport.1;
        assert!(
            (viewport_ratio - panel_ratio).abs() < 1e-9,
            "视口比例 {viewport_ratio} 必须等于面板比例 {panel_ratio}（plan={plan:?}）"
        );
    }

    /// 现网真实面板（2026-12-11 截图实测 577×922）⇒ 1:1，且窗口落进屏幕。
    #[test]
    fn real_panel_fits_one_to_one() {
        let panel = PanelSize { w: 577.0, h: 922.0 };
        let plan = plan_fit(panel, screen_2560(), HEADLESS);
        assert_eq!(plan.note, FitNote::Exact);
        assert_eq!(plan.k, 1.0);
        assert_eq!(plan.viewport, (577.0, 922.0));
        assert_eq!(plan.window, (599.0, 1020.0));
        assert_ratio_locked(&plan, panel);
    }

    /// 阿呆 review 327 的反例：面板 900×700、有头。
    /// 旧公式（让窗口比例贴面板）会留 42.21px 黑边；新公式必须比例严格相等。
    #[test]
    fn ade_counterexample_900x700_has_no_letterbox() {
        let panel = PanelSize { w: 900.0, h: 700.0 };
        let plan = plan_fit(panel, screen_2560(), HEADED);
        assert_eq!(plan.note, FitNote::Exact);
        assert_eq!(plan.viewport, (900.0, 700.0));
        assert_eq!(plan.window, (915.0, 794.0));
        assert_ratio_locked(&plan, panel);

        // 对照旧公式的错法：窗口 900×700 ⇒ 帧 885×606 ⇒ 比例 1.4604 ≠ 1.2857。
        let old_frame = (900.0 - HEADED.w, 700.0 - HEADED.h);
        let old_ratio = old_frame.0 / old_frame.1;
        assert!(
            (old_ratio - panel.w / panel.h).abs() > 0.1,
            "旧公式本来就该算出不等比例（这条是反面对照）"
        );
    }

    /// 窄面板（宽 < 512）：视口放大保底宽，比例仍相等。
    #[test]
    fn narrow_panel_enlarges_to_min_width() {
        let panel = PanelSize { w: 500.0, h: 400.0 };
        let plan = plan_fit(panel, screen_2560(), HEADED);
        assert_eq!(plan.note, FitNote::Enlarged);
        assert!((plan.k - 512.0 / 500.0).abs() < 1e-9);
        assert!((plan.viewport.0 - 512.0).abs() < 1e-9, "视口宽必须保底 512");
        assert_ratio_locked(&plan, panel);
    }

    /// 窄而高（面板 200×800，比例 0.25）：保底宽 ⇒ 窗口高 2098 必然超屏。
    /// 实测（坑 2）：会被夹到 1464、比例坏掉 ⇒ 必须提前标成 ScreenClamped。
    #[test]
    fn narrow_tall_panel_is_flagged_as_screen_clamped() {
        let panel = PanelSize { w: 200.0, h: 800.0 };
        let plan = plan_fit(panel, screen_2560(), HEADED);
        assert_eq!(plan.note, FitNote::ScreenClamped);
        assert!(
            plan.window.1 > screen_2560().h,
            "这个分支的前提就是窗口高超屏"
        );
        assert_ratio_locked(&plan, panel);
    }

    /// 面板本身比屏幕还大（2000×1300）⇒ 缩到屏幕内，比例仍相等。
    #[test]
    fn oversized_panel_is_downscaled_into_screen() {
        let panel = PanelSize {
            w: 2000.0,
            h: 1300.0,
        };
        let plan = plan_fit(panel, screen_2560(), HEADED);
        assert_eq!(plan.note, FitNote::Downscaled);
        assert!(plan.k < 1.0);
        assert!(plan.window.0 <= screen_2560().w + 0.5);
        assert!(plan.window.1 <= screen_2560().h + 0.5);
        assert_ratio_locked(&plan, panel);
    }

    /// 退化输入（面板还没布局 / 读到 0）不能算出 NaN 或负数窗口。
    #[test]
    fn degenerate_panel_does_not_produce_nan() {
        for panel in [
            PanelSize { w: 0.0, h: 0.0 },
            PanelSize {
                w: f64::NAN,
                h: f64::NAN,
            },
            PanelSize { w: -5.0, h: -5.0 },
        ] {
            let plan = plan_fit(panel, screen_2560(), HEADLESS);
            assert!(plan.window.0.is_finite() && plan.window.1.is_finite());
            assert!(plan.window.0 > 0.0 && plan.window.1 > 0.0);
        }
    }
}
