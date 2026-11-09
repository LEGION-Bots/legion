//! ⭐ **偏好设置**（`~/.legion/preferences.json`）—— 目前只有「回车发送方式」。
//!
//! ## 为什么跟 hotkeys 分文件
//!
//! | 文件 | 装什么 | 语义 |
//! |---|---|---|
//! | `hotkeys.json` | `命令 id → 组合键` | **键位映射**，参与全局派发匹配 |
//! | `preferences.json`（本模块） | `submitMode: "double-enter"` | **行为偏好**，不参与任何匹配 |
//!
//! ⚠️ **绝不能把 submitMode 塞进 hotkeys 表**：
//!
//! - 四档里 `double-enter` **根本不是键位**（它是「连点 Enter」的语义）
//! - 塞进去会逼着 `enter.ts` 的语义跟命令派发系统耦合
//! - 判据：**一份事实放进错的抽屉，将来要搬就得改所有读它的地方**
//!
//! ## 为什么从 localStorage 搬过来
//!
//! `submitMode` 原本存 `localStorage["legion.submitMode"]`（阿呆 #305）。
//! 搬家的硬理由跟 hotkeys 一致：**`LEGION_HOME` 隔离会失灵** ——
//! 破坏性测试靠环境变量换数据根，但 localStorage 在 WebView 自己的用户目录，不跟着走。
//!
//! ## ⚠️ 迁移：不能让用户重新设一遍
//!
//! #305 已经合并上线，用户**可能已经改过**。所以：
//! 前端读到 localStorage 有值 → 写进 Rust → 清掉 localStorage 键。
//! 详见 `crates/legion-webui/src/lib/editor/submit-mode.svelte.ts` 的迁移注释。

use crate::prefs;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 偏好设置文件名（跟 `hotkeys.json` 同级，都住 `~/.legion`）。
pub const FILE_NAME: &str = "preferences.json";

/// 「回车发送方式」的四个合法档位 —— **必须跟前端 `SUBMIT_MODE_ORDER` 一字不差**。
///
/// ⚠️ 跨语言没法共享字面量，只能靠注释纪律 + 这个测试盯着。
/// 这里的顺序也跟前端一致（从易误发到不易误发），但 Rust 侧**不依赖顺序**，
/// 只做合法性校验。
pub const SUBMIT_MODES: [&str; 4] = ["send", "cmd-enter", "double-enter", "newline"];

/// 默认档位 —— 跟前端 `DEFAULT_SUBMIT_MODE` 一致。
pub const DEFAULT_SUBMIT_MODE: &str = "send";

/// 偏好设置的**整体形状**。
///
/// ⚠️ 用 `#[serde(default)]` + `BTreeMap` 装未识别的字段：
/// 将来加新偏好时，**旧版本读到新文件不会把它删掉**（写回时原样带着）。
/// 判据：用户可能在两个版本间来回切（例如回滚），不能因为一次读写就丢设置。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Preferences {
    /// 回车发送方式。⚠️ 落盘前一定经过 [`normalize_submit_mode`] 校验
    ///
    /// ⚠️ `rename` 是必须的：落盘用 camelCase（`submitMode`），保持跟 JS 侧
    /// 和 localStorage 老键（`legion.submitMode`）一致的风格。
    /// 漏了这条 ⇒ 读回来的永远是 `None`（**实测踩过**：字段名对不上，
    /// serde 静默当「字段缺失」处理，因为有 `default`）。
    #[serde(
        default,
        rename = "submitMode",
        skip_serializing_if = "Option::is_none"
    )]
    pub submit_mode: Option<String>,

    /// 本模块不认识的字段 —— 原样保留，写回时带出去。
    ///
    /// ⚠️ 这是「向前兼容」的关键：新版本加的偏好，旧版本不会静默删掉。
    #[serde(flatten)]
    pub unknown: BTreeMap<String, serde_json::Value>,
}

/// 校验并规范化 submitMode。
///
/// 判据：**垃圾值归 `None`（= 用默认），不报错** ——
/// 设置文件可能被手改、被旧版本写过。一个坏字符串不该让输入框打不出字。
/// （同前端的 `parseSubmitMode`）
pub fn normalize_submit_mode(raw: &str) -> Option<String> {
    let v = raw.trim();
    if SUBMIT_MODES.contains(&v) {
        Some(v.to_string())
    } else {
        None
    }
}

/// `preferences.json` 的完整路径。
pub fn path(root: &Path) -> PathBuf {
    root.join(FILE_NAME)
}

/// 读偏好。`Ok(None)` = 文件不存在 / 空 ⇒ 全用默认。
pub fn load(root: &Path) -> Result<Option<Preferences>, String> {
    prefs::load_json(&path(root))
}

/// 写偏好（原子写）。
pub fn save(root: &Path, prefs_value: &Preferences) -> Result<(), String> {
    prefs::save_json(&path(root), prefs_value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("legion-prefs-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("建测试目录");
        d
    }

    #[test]
    fn 没有文件时返回_none() {
        assert_eq!(load(&tmp_root("missing")), Ok(None));
    }

    #[test]
    fn submit_mode_往返() {
        let root = tmp_root("roundtrip");
        let p = Preferences {
            submit_mode: Some("double-enter".into()),
            ..Default::default()
        };
        save(&root, &p).unwrap();
        assert_eq!(
            load(&root).unwrap().unwrap().submit_mode.as_deref(),
            Some("double-enter")
        );
    }

    #[test]
    fn 四档全部合法() {
        for m in SUBMIT_MODES {
            assert_eq!(normalize_submit_mode(m).as_deref(), Some(m));
        }
    }

    #[test]
    fn 垃圾值归_none_不报错() {
        // 存储可能被手改 / 被旧版本写过 / 被别的分支污染
        assert_eq!(normalize_submit_mode("nonsense"), None);
        assert_eq!(normalize_submit_mode(""), None);
        assert_eq!(
            normalize_submit_mode("Send"),
            None,
            "大小写敏感 —— 档位是内部标识不是文案"
        );
    }

    #[test]
    fn 首尾空白会被裁掉() {
        assert_eq!(normalize_submit_mode("  send  ").as_deref(), Some("send"));
    }

    #[test]
    fn 未知字段必须原样保留_否则版本回滚会丢设置() {
        let root = tmp_root("unknown");
        // 模拟「新版本写了一个本模块不认识的偏好」
        std::fs::write(
            path(&root),
            r#"{"submitMode":"send","futurePref":"whatever","nested":{"a":1}}"#,
        )
        .unwrap();

        let mut p = load(&root).unwrap().unwrap();
        assert_eq!(p.submit_mode.as_deref(), Some("send"));
        assert_eq!(p.unknown.len(), 2, "未知字段要留下来");

        // 写回 —— 未知字段必须还在
        p.submit_mode = Some("newline".into());
        save(&root, &p).unwrap();

        let text = std::fs::read_to_string(path(&root)).unwrap();
        assert!(
            text.contains("futurePref"),
            "写回时把未知字段弄丢了 = 用户设置被静默删除"
        );
        assert!(text.contains("nested"));
        assert!(text.contains("newline"));
    }

    #[test]
    fn 缺字段时用默认_而不是报错() {
        let root = tmp_root("missing-field");
        std::fs::write(path(&root), r#"{"futurePref":1}"#).unwrap();
        let p = load(&root).unwrap().unwrap();
        assert_eq!(p.submit_mode, None, "没有 submitMode ⇒ None ⇒ 前端用默认");
    }

    #[test]
    fn 坏_json_如实报错() {
        let root = tmp_root("broken");
        std::fs::write(path(&root), "{ bad").unwrap();
        assert!(load(&root).is_err());
    }

    #[test]
    fn 跟_hotkeys_是两个文件_互不覆盖() {
        let root = tmp_root("separate");
        // hotkeys 自己的文件
        let mut hk = std::collections::BTreeMap::new();
        hk.insert("chat.abort".to_string(), Some("Mod+.".to_string()));
        crate::hotkeys::save(&root, &hk).unwrap();

        // preferences 自己的文件
        save(
            &root,
            &Preferences {
                submit_mode: Some("send".into()),
                ..Default::default()
            },
        )
        .unwrap();

        assert!(root.join("hotkeys.json").exists());
        assert!(root.join(FILE_NAME).exists());
        // 两个都能读回来
        assert!(crate::hotkeys::load(&root).unwrap().is_some());
        assert!(load(&root).unwrap().is_some());
    }
}
