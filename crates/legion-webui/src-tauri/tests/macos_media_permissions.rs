//! macOS 语音输入麦克风权限的**配置守卫**（#1490 语音输入的 macOS 缺口）。
//!
//! ## 为什么需要这个测试
//!
//! 语音输入走前端 `navigator.mediaDevices.getUserMedia({ audio: true })`
//! （`src/lib/voice/recorder.ts`），跑在 WebView 里。Windows 侧 WebView2 自己弹
//! `PermissionRequested` 授权框，不需要宿主声明；**macOS 的 WKWebView 要宿主 app
//! 自己在 bundle 里声明两样东西**，缺一样就静默失败：
//!
//! | 缺什么 | 症状 |
//! |---|---|
//! | `Info.plist` 的 `NSMicrophoneUsageDescription` | TCC 不弹授权框，系统设置里也不出现可授权项 |
//! | entitlements 的 `com.apple.security.device.audio-input` | Tauri 默认 `hardenedRuntime=true`，没有这条 entitlement 即使有用途说明也拿不到麦克风 |
//!
//! 两者都不在 `tauri.conf.json` / Rust 源码里，纯靠 bundle 资源文件 ⇒ 编译绿、
//! `cargo test` 绿、**只有打包成 .app 真机才红**。而且症状是「识别不到麦克风」
//! 这种静默失败，跟「硬件坏了」「用户没授权」长得一样，极难归因。
//!
//! ## 守什么、不守什么
//!
//! 守：三处声明都在、形状对、配置引用的文件名和磁盘上的文件一致。
//! 不守：plist 的 XML 语义（那是 `plutil -lint` 的活，见 PR 证据）、
//! 真机录音能否成功（唯一判据是打包后在 mac 上长按说话）。
//!
//! 用 `include_str!` 而非运行时读文件：文件被删/改名 → 编译期就红，
//! 不会像运行时路径那样在「文件不存在」时静默跳过。

const CONF: &str = include_str!("../tauri.conf.json");
const INFO_PLIST: &str = include_str!("../Info.plist");
const ENTITLEMENTS: &str = include_str!("../Entitlements.plist");

fn macos_bundle() -> serde_json::Value {
    let v: serde_json::Value =
        serde_json::from_str(CONF).expect("tauri.conf.json 不是合法 JSON");
    v["bundle"]["macOS"].clone()
}

fn field_str(v: &serde_json::Value, key: &str) -> String {
    v[key]
        .as_str()
        .unwrap_or_else(|| panic!("bundle.macOS.{key} 缺失或不是字符串"))
        .to_string()
}

/// 配置里必须声明两个 plist 文件，且文件名与磁盘上的一致。
/// 改了文件名忘了改配置（或反过来）→ 这里红。
#[test]
fn config_references_the_plist_files() {
    let m = macos_bundle();
    assert!(!m.is_null(), "tauri.conf.json 缺 bundle.macOS 段");
    assert_eq!(field_str(&m, "infoPlist"), "Info.plist");
    assert_eq!(field_str(&m, "entitlements"), "Entitlements.plist");
    assert_eq!(
        m["hardenedRuntime"].as_bool(),
        Some(true),
        "hardenedRuntime 必须显式为 true（Tauri 默认也是 true，显式写防止被改成 false 后麦克风即使有 entitlement 也不生效的假设漂移）"
    );
}

/// `NSMicrophoneUsageDescription` 必须在，且值非空 —— 空字符串跟没有一样，
/// TCC 会当成没有用途说明直接拒。
#[test]
fn info_plist_declares_microphone_usage() {
    assert!(
        INFO_PLIST.contains("<key>NSMicrophoneUsageDescription</key>"),
        "Info.plist 缺 NSMicrophoneUsageDescription"
    );
    // 取 <key> 之后的那段 <string>，确认不是空串
    let tail = INFO_PLIST
        .split("<key>NSMicrophoneUsageDescription</key>")
        .nth(1)
        .expect("key 后面没有内容");
    let value = tail
        .split("<string>")
        .nth(1)
        .expect("NSMicrophoneUsageDescription 没有 <string> 值")
        .split("</string>")
        .next()
        .expect("<string> 没闭合")
        .trim();
    assert!(
        !value.is_empty(),
        "NSMicrophoneUsageDescription 的值是空串，等于没写"
    );
}

/// Hardened Runtime 下真正授权麦克风的是 entitlement，不是用途说明。这条缺了，
/// 即使 Info.plist 写对，TCC 也根本不登记请求。
#[test]
fn entitlements_allow_audio_input() {
    assert!(
        ENTITLEMENTS.contains("<key>com.apple.security.device.audio-input</key>"),
        "Entitlements.plist 缺 com.apple.security.device.audio-input"
    );
    // 相机一起补（同一类问题，避免将来 getUserMedia({video}) 再踩）
    assert!(
        ENTITLEMENTS.contains("<key>com.apple.security.device.camera</key>"),
        "Entitlements.plist 缺 com.apple.security.device.camera"
    );
    // key 后面必须是 <true/>，不是 false
    for key in [
        "com.apple.security.device.audio-input",
        "com.apple.security.device.camera",
    ] {
        let tail = ENTITLEMENTS
            .split(&format!("<key>{key}</key>"))
            .nth(1)
            .expect("key 后面没有内容");
        // ⚠️ tail 已经是「这个 key 之后」的内容，trim_start 后就是它的值，直接判断。
        // 别画蛇添足再 split("</key>").nth(1) —— 那会跳过当前值、读到下一个 key 的值：
        // audio-input 是第一个 key，tail 里还有 camera 的 </key>，旧写法于是读到 camera
        // 的 <true/>，导致「audio-input 改成 false 也拦不住」。负向验证当场抓出过这个 bug。
        assert!(
            tail.trim_start().starts_with("<true/>"),
            "{key} 必须是 <true/>，实际是 {}",
            tail.trim_start().lines().next().unwrap_or("")
        );
    }
}
