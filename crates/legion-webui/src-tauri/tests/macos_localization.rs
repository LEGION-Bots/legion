//! macOS 系统提供的 UI 的**本地化配置守卫**（WKWebView 原生右键菜单 / 原生对话框）。
//!
//! ## 为什么需要这个测试
//!
//! macOS 决定「app 用哪种语言」看的是 app bundle 的本地化声明
//! （`CFBundleLocalizations` / `CFBundleDevelopmentRegion`），不是系统语言本身。
//! tauri bundler 的 macOS `create_info_plist` 默认只写
//! `CFBundleDevelopmentRegion = "English"`、**不写** `CFBundleLocalizations`
//! ⇒ macOS 把 app 当成单语英语，中文系统下 Cut / Copy / Paste 这类
//! WKWebView 原生右键菜单照样是英文（同族：tauri-apps/plugins-workspace#2556；
//! Tauri 应用 cc-switch#4557 同根因同修法）。
//!
//! 这是**只有打包成 .app 的 macOS 真机才看得见**的配置：CI 在 Linux/Windows 上
//! 不会有任何红 —— 所以用一条读 Info.plist 的静态守卫把声明钉死。
//!
//! ## 守什么、不守什么
//!
//! 守：`Info.plist` 声明了 `CFBundleLocalizations`（含 zh-Hans 与 en，跟 legion
//! 前端 i18n 的两套语言一致）和 `CFBundleDevelopmentRegion = en`（非中文回退英语）。
//! 不守：plist 的 XML 语义、macOS 真机上的菜单语言（唯一判据是打包后在 mac 上看）。

const INFO_PLIST: &str = include_str!("../Info.plist");

fn section_after(key: &str) -> &'static str {
    INFO_PLIST
        .split(&format!("<key>{key}</key>"))
        .nth(1)
        .unwrap_or_else(|| panic!("Info.plist 缺 {key}"))
}

#[test]
fn info_plist_declares_bundle_localizations() {
    let tail = section_after("CFBundleLocalizations");
    let arr = tail
        .split("<array>")
        .nth(1)
        .expect("CFBundleLocalizations 后面没有 <array>")
        .split("</array>")
        .next()
        .expect("<array> 没闭合");
    for lang in ["<string>zh-Hans</string>", "<string>en</string>"] {
        assert!(arr.contains(lang), "CFBundleLocalizations 缺 {lang}");
    }
}

#[test]
fn info_plist_declares_development_region_en() {
    let tail = section_after("CFBundleDevelopmentRegion");
    assert!(
        tail.trim_start().starts_with("<string>en</string>"),
        "CFBundleDevelopmentRegion 必须是 en（非中文系统回退英语）"
    );
}
