//! **协议 2025-11-25**（#315）—— 新字段接线 + icon 安全闸。
//!
//! # 这个 issue 的目的不是协议洁癖
//!
//! HUD 以前只能显示名字：`mcp: stopwatch (3 tools, 0 attach)` ——
//! **agent 不知道 `stopwatch` 是干嘛的**，自然不会去 attach。
//!
//! `2025-11-25` 给 `serverInfo` 加了 `description` / `icons` / `websiteUrl`
//! （全是**可选**，老 server 不受影响）。
//!
//! # ⚠️ 安全（本文件一半的测试都在守这条）
//!
//! `icons[].src` 是 **server 自报的 URI** —— 不可信输入，会走到渲染路径。
//! 规范要求只接受 `https:` / `data:`，**必须拒绝 `javascript:` / `file:` / `ftp:` / `ws:`**。
//!
//! 判据：**必须在解析层挡住，不能等渲染时过滤。**

use legion_core::domain::mcp::Icon;
use serde_json::json;

fn icon_src(src: &str) -> Option<String> {
    Icon::parse(&json!({"src": src})).map(|i| i.src().to_string())
}

// ─────────────────── 安全闸：放行的 ───────────────────

#[test]
fn https_图标放行() {
    assert_eq!(
        icon_src("https://example.com/icon.png").as_deref(),
        Some("https://example.com/icon.png")
    );
}

#[test]
fn data_图片放行() {
    assert!(icon_src("data:image/png;base64,iVBORw0KGgo=").is_some());
}

#[test]
fn 大小写不敏感也能认出安全协议() {
    assert!(icon_src("HTTPS://example.com/a.png").is_some());
    assert!(icon_src("DaTa:image/svg+xml,<svg/>").is_some());
}

// ─────────────────── 安全闸：必须拒绝的 ───────────────────

/// ⭐⭐ **这组是安全边界** —— 一条漏了就有一个洞。
#[test]
fn 危险协议全部拒绝() {
    let bad = [
        // 脚本注入
        "javascript:alert(1)",
        "JavaScript:alert(1)",
        "JAVASCRIPT:alert(1)",
        "vbscript:msgbox(1)",
        // 本地文件读取
        "file:///etc/passwd",
        "FILE:///C:/Windows/win.ini",
        // 其他协议
        "ftp://example.com/x.png",
        "ws://example.com/x",
        "wss://example.com/x",
        "http://example.com/x.png", // ⚠️ 明文 http 也不放行
        // 相对路径 / 空
        "/etc/passwd",
        "icon.png",
        "",
        "   ",
    ];
    for src in bad {
        assert!(icon_src(src).is_none(), "必须拒绝这个 src：{:?}", src);
    }
}

/// ⭐ **带凭证的 URL 也要拒** —— 那是把密钥塞进图标地址。
#[test]
fn 带凭证的_url_拒绝() {
    assert!(icon_src("https://user:pass@example.com/icon.png").is_none());
    assert!(icon_src("https://token@example.com/icon.png").is_none());
    // 正常的不受影响
    assert!(icon_src("https://example.com/icon.png").is_some());
}

/// ⭐ `data:text/html` 放进去就是执行环境 ⇒ 只接受 `data:image/`。
#[test]
fn data_只放行图片类型() {
    assert!(icon_src("data:image/png;base64,xxx").is_some());
    assert!(icon_src("data:image/svg+xml,<svg/>").is_some());
    // ⚠️ 这些不是图片
    assert!(icon_src("data:text/html,<script>alert(1)</script>").is_none());
    assert!(icon_src("data:application/javascript,alert(1)").is_none());
}

// ─────────────────── 反序列化同样过闸 ───────────────────

/// ⭐⭐ **`Deserialize` 是另一个不可信入口** —— 它也必须过同一道闸。
///
/// 如果 `Icon` derive 了 `Deserialize`，`serde_json::from_value` 就能绕开
/// `Icon::parse` 直接造出 `src: "javascript:..."` ⇒ 安全闸形同虚设。
#[test]
fn 反序列化也挡危险协议() {
    let bad: Result<Icon, _> = serde_json::from_value(json!({"src": "javascript:alert(1)"}));
    assert!(bad.is_err(), "反序列化必须同样拒绝 javascript:");

    let ok: Result<Icon, _> = serde_json::from_value(json!({"src": "https://example.com/a.png"}));
    assert!(ok.is_ok());
    assert_eq!(ok.unwrap().src(), "https://example.com/a.png");
}

// ─────────────────── parse_all：坏的丢掉、好的留下 ───────────────────

/// 一个坏 icon **不该让整个 server 连不上**，也不该被兜底成假图标。
#[test]
fn 坏图标丢掉_好图标留下() {
    let raw = json!([
        {"src": "javascript:alert(1)"},
        {"src": "https://example.com/good.png", "mimeType": "image/png"},
        {"src": "file:///etc/passwd"},
    ]);
    let (icons, dropped) = Icon::parse_all(Some(&raw));

    assert_eq!(icons.len(), 1, "只该留下一个合法的");
    assert_eq!(icons[0].src(), "https://example.com/good.png");
    assert_eq!(icons[0].mime_type(), Some("image/png"));
    assert_eq!(dropped, 2, "被丢掉几个要能报出来（那是安全信号）");
}

#[test]
fn 没有_icons_字段不算错() {
    let (icons, dropped) = Icon::parse_all(None);
    assert!(icons.is_empty());
    assert_eq!(dropped, 0);
}

// ─────────────────── 字段解析 ───────────────────

#[test]
fn icon_解析全部可选字段() {
    let icon = Icon::parse(&json!({
        "src": "https://example.com/a.png",
        "mimeType": "image/png",
        "sizes": ["16x16", "32x32"],
        "theme": "dark"
    }))
    .expect("应该解析成功");

    assert_eq!(icon.src(), "https://example.com/a.png");
    assert_eq!(icon.mime_type(), Some("image/png"));
    assert_eq!(icon.sizes(), &["16x16".to_string(), "32x32".to_string()]);
    assert_eq!(icon.theme(), Some("dark"));
}

#[test]
fn 缺_src_的图标直接丢掉() {
    // 没有 src ⇒ 这个 icon 本身没意义
    assert!(Icon::parse(&json!({"mimeType": "image/png"})).is_none());
    // src 不是字符串也不行
    assert!(Icon::parse(&json!({"src": 42})).is_none());
}
