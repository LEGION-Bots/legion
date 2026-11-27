//! `asset://` 协议 scope 的**结构守卫**（#1097 / P1）。
//!
//! ## 为什么需要这个测试
//!
//! 贴图落在 `<data>/attachments/`（`~/.legion/attachments/`），气泡里靠
//! `convertFileSrc()` → `asset://localhost/...` 显示。而能不能显示，取决于
//! `tauri.conf.json` 里 `assetProtocol.scope.allow` 有没有盖住那个目录。
//!
//! 盖不住时**不会报错**：`asset.rs:52` 回 403，前端 `img-fallback` 把它降级成
//! 「文件已失效」—— 跟「图过期被清掉」在界面上长得一模一样。所以这行配置
//! 悄悄丢掉，只在 mac 上表现为「图全瞎了」，而且会被误以为是保留期干的。
//!
//! ## 为什么 allow 里必须有一条点名 `.legion` 的字面 pattern
//!
//! `scope/fs.rs:215-224`：`require_literal_leading_dot` 在 **unix 缺省 true**、
//! windows 缺省 false。⇒ unix 上 `**` **吃不下** `.legion` 这种点段，
//! 裸 `["**"]` 在 mac 上对 `~/.legion/**` 一律 DENY。
//! （实测：`G:\hemo-probe\globdots` `bin/faithful`，glob 0.3.4 = Tauri 同版本，
//!  dot=true 下 `**` 对 `/Users/x/.legion/attachments/a.png` = false。）
//!
//! ## ⚠️ 一条被实测推翻的旧结论（2026-11-27 当场撤回）
//!
//! 本文件第一版断言「deny / allow 都**不许**用 `$HOME` 开头，因为 `is_allowed`
//! 会先 canonicalize，Windows 上真实文件是 `\\?\C:\...`，`C:\` 形态的 pattern
//! 匹配不到 ⇒ deny 被绕过」。
//!
//! **这是错的。** 漏了 `push_pattern` 里的 `canonicalize_parent`：它会把 pattern
//! 中**已存在的父目录** canonicalize 成 `\\?\C:\...` 形态再补一条。
//! 实测（`bin/faithful`，逐行复制 push_pattern + canonicalize_parent）：
//!
//! | deny 写法 | 挡住 `~/.legion/profiles/hemo/secrets/gitea_token` |
//! |---|---|
//! | `**/.legion/profiles/*/secrets/**` | 挡住 |
//! | `$HOME/.legion/profiles/*/secrets/**`（展开成 `C:\Users\x\.legion\...`） | **也挡住** |
//! | `~/.legion/profiles/*/secrets/**` | **漏**（`~` 不是 tauri 变量） |
//! | `%USERPROFILE%/.legion/...` | **漏** |
//!
//! 所以「必须 `**/` 开头」没有牙齿，只会把合法配置判红。本文件改为只拦
//! **实测会漏**的形状：无法解析的前缀。
//!
//! ## 本测试守什么、不守什么
//!
//! 守：配置里那几条还在、形状是实测有效的形状。
//! 不守：「pattern 匹配得上」本身 —— 那要用 `bin/faithful` 那种复刻探针，
//! 或者真机。真机唯一判据是「重启后在 mac 上贴一张图，看得见」。

use std::path::Path;

const CONF: &str = include_str!("../tauri.conf.json");

fn asset_scope() -> serde_json::Value {
    let v: serde_json::Value = serde_json::from_str(CONF).expect("tauri.conf.json 不是合法 JSON");
    v["app"]["security"]["assetProtocol"]["scope"].clone()
}

fn patterns(key: &str) -> Vec<String> {
    asset_scope()[key]
        .as_array()
        .unwrap_or_else(|| panic!("scope.{key} 不是数组"))
        .iter()
        .map(|p| p.as_str().expect("scope 里出现了非字符串").to_string())
        .collect()
}

/// 贴图目录能不能被 `asset://` 读到。目录名以 `Roots` 算出来的为准 ——
/// 改名了这条会红，提醒同步改配置。
#[test]
fn config_allows_attachment_dir() {
    let roots = legion_core::paths::Roots::from_home(Path::new("/home/probe"));
    let dir = roots
        .attachments()
        .file_name()
        .expect("attachments() 没有最后一段")
        .to_string_lossy()
        .to_string();

    // 该目录名的上一级是数据根（`~/.legion`），也是点段 —— 两个都得字面出现在 pattern 里。
    let data_dir = roots
        .attachments()
        .parent()
        .and_then(|p| p.file_name())
        .expect("attachments() 没有父目录名")
        .to_string_lossy()
        .to_string();

    let want = format!("**/{data_dir}/{dir}/**");
    let allow = patterns("allow");
    assert!(
        allow.iter().any(|p| p == &want),
        "assetProtocol.scope.allow 里缺 `{want}`（贴图目录改名/配置被删）。\n\
         实际 allow = {allow:?}\n\
         ⚠️ 少了这条 **不会报错**：unix 上 `require_literal_leading_dot=true`，\
         裸 `**` 盖不住 `.{data_dir}` 这种点段 ⇒ mac 上 asset:// 一律 403，\
         前端把 403 显示成「文件已失效」，看起来像图过期被清了。"
    );
}

/// 钥匙目录必须被 deny 挡住 —— 因为 allow 里的 `**` 等于 webview 能读全盘（纪律 1）。
#[test]
fn config_denies_secrets() {
    let deny = patterns("deny");
    assert!(
        !deny.is_empty(),
        "assetProtocol.scope.deny 是空的：`allow` 里的 `**` 意味着 webview 能读全盘，\
         包括 ~/.legion/profiles/*/secrets/ 里的钥匙（纪律 1）。"
    );

    let has_secrets = deny.iter().any(|p| p.contains("/secrets/"));
    assert!(
        has_secrets,
        "deny 里没有一条点名 `secrets`，实际 deny = {deny:?} —— 钥匙对 webview 是可读的。"
    );
}

/// scope 里的 pattern 只认 tauri 的 `$VAR` / 绝对路径 / 前导 `**`。
/// shell 的 `~`、`%USERPROFILE%` 会被当成字面量组件，**永远匹配不上**（实测会漏 deny）。
#[test]
fn config_scope_patterns_are_resolvable() {
    for key in ["allow", "deny"] {
        for p in patterns(key) {
            let bad_prefix = p.starts_with('~')
                || (p.starts_with('%') && p.contains('%') && p.find('%') != p.rfind('%'));
            assert!(
                !bad_prefix,
                "scope.{key} 条目 `{p}` 用了 tauri 解析不了的前缀。\n\
                 实测（G:\\hemo-probe\\globdots 的 bin/faithful）：`~/.legion/...` 和 \
                 `%USERPROFILE%/...` 对真实钥匙文件**放行**，等于 deny 没写。\n\
                 可用的写法：`**/.legion/...`（本条配置用的）、`$HOME/.legion/...`（也有效）。"
            );
        }
    }
}
