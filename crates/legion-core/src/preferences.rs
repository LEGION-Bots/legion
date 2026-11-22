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

    /// ⭐ **联网搜索开关**（#855）—— 输入框左下角那个胶囊按钮。
    ///
    /// # ⚠️ 形状是「每个 agent 一个 bool」，不是全局一个
    ///
    /// ```json
    /// { "webSearch": { "t2": true, "cet": false } }
    /// ```
    ///
    /// ## 为什么不是全局一个 bool（这条改过一版，改的理由值得留着）
    ///
    /// 第一版写成 `Option<bool>`，理由是「`TurnStart` 只有 `turn_id`，
    /// 拿不到会话标识 ⇒ 只能全局」。
    ///
    /// **那个理由的前半截成立、结论错了**（cet 2026-11-22 指出，我核过）：
    ///
    /// | 我当时的假设 | 实际 |
    /// |---|---|
    /// | 「会话」在 webui 的 `chat_turn` 表 | `chat_turn` 的列是 `seq / id / agent_id / started_at / elapsed_ms / end_reason / error` —— **没有会话标识** |
    /// | 会话概念在 core 之外 | 索引就是 `idx_chat_turn_agent_seq ON chat_turn(agent_id, seq DESC)`，注释写「某个 agent 的历史」 |
    /// | — | webui 全仓搜 `conversation`：只有 2 处 i18n 文案，不是类型、不是表 |
    ///
    /// ⇒ **legion 里没有 conversation 这个维度**。一个 agent 就是一条对话流，
    /// 会话标识**就是** `agent_id`。所以「per-conversation」= **per-agent**，
    /// 而 `agent_id` 在 hook 构造时就绑死了（`Hook::apply` 拿不到身份，
    /// 见 `assembly.rs` 的 `ChatLogTarget` 注释）。
    ///
    /// 全局 bool 的实际后果（不是理论问题）：**A 打开开关，B 的 schema 也跟着变**
    /// —— 两个 agent 同时在跑时会互相改对方的工具集。分桶之后 A 只改 A 的。
    ///
    /// ## 为什么是 `Option<BTreeMap>` 而不是 `BTreeMap`
    ///
    /// `None` = **用户从没动过任何 agent 的开关**（老用户、新装、文件里没这个键）。
    /// 跟头像那五个开关同一条判据：`None` 要能跟「空 map」分开。
    ///
    /// ⚠️ `BTreeMap` 而不是 `HashMap`：落盘要**稳定顺序**（同一个配置反复读写不该
    /// 让 diff 抖）。这个文件是人可能手改的。
    ///
    /// ## ⚠️ **默认是关**（缺 key ⇒ 不开）
    ///
    /// 它控制的是「花不花用户的钱」，没法免费提供 ⇒ 默认开 = 默认花用户的钱。
    ///
    /// ## ⚠️ 它被两边读
    ///
    /// | 谁 | 怎么读 |
    /// |---|---|
    /// | 前端 | `readPreferences` 拿整份，按**当前 agent id** 取自己那一格 |
    /// | Rust（turn 边界的 hook） | [`load`] 直接读文件，按 `self.agent_id` 取 |
    ///
    /// 两边读的是**同一个文件**，没有内存副本 —— 所以「前端改了、后端没看见」不可能发生。
    #[serde(default, rename = "webSearch", skip_serializing_if = "Option::is_none")]
    pub web_search: Option<BTreeMap<String, bool>>,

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

    /// 测试用的临时根目录 —— **每次调用都是全新且唯一的一个**，`TempDir` drop 时自动删。
    ///
    /// ⚠️ **为什么这个 `tag` 现在只是「标签」而不是「唯一性来源」**（#319）：
    /// 改之前格式串是 `legion-prefs-test-{tag}-{pid}`，唯一性**全靠人起不重名的 tag** ——
    /// 而本文件和 `prefs.rs` 的格式串一字不差，tag 又有
    /// `missing` / `roundtrip` / `broken` 三个重名 ⇒ 并行跑时互相 `remove_dir_all`，
    /// 实测 `cargo test -p legion-core --lib` 三次有两次红。
    ///
    /// 现在唯一性由 `TempDir` 的**随机后缀**保证（结构保证），tag 只留下做可读性 ——
    /// 将来有人新加测试又起了重名的 tag，**也不会再撞**。
    ///
    /// 顺带：`remove_dir_all` 那一步本来就没意义（目录是 `create_dir_all` 刚建的），
    /// 却制造了一个「删完到再用之间」可以被别人踩的时间窗口 —— 现在整段消失。
    fn tmp_root(tag: &str) -> tempfile::TempDir {
        // ⚠️ 不要写成 `&format!(…)` —— clippy 的 `needless_borrows_for_generic_args`
        //    会报（`with_prefix` 收 `impl AsRef<Path>`，`String` 直接就能用）。
        tempfile::TempDir::with_prefix(format!("legion-prefs-{tag}-")).expect("建测试目录")
    }

    #[test]
    fn 没有文件时返回_none() {
        assert_eq!(load(tmp_root("missing").path()), Ok(None));
    }

    #[test]
    fn submit_mode_往返() {
        let dir = tmp_root("roundtrip");
        let root = dir.path();
        let p = Preferences {
            submit_mode: Some("double-enter".into()),
            ..Default::default()
        };
        save(root, &p).unwrap();
        assert_eq!(
            load(root).unwrap().unwrap().submit_mode.as_deref(),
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
        let dir = tmp_root("unknown");
        let root = dir.path();
        // 模拟「新版本写了一个本模块不认识的偏好」
        std::fs::write(
            path(root),
            r#"{"submitMode":"send","futurePref":"whatever","nested":{"a":1}}"#,
        )
        .unwrap();

        let mut p = load(root).unwrap().unwrap();
        assert_eq!(p.submit_mode.as_deref(), Some("send"));
        assert_eq!(p.unknown.len(), 2, "未知字段要留下来");

        // 写回 —— 未知字段必须还在
        p.submit_mode = Some("newline".into());
        save(root, &p).unwrap();

        let text = std::fs::read_to_string(path(root)).unwrap();
        assert!(
            text.contains("futurePref"),
            "写回时把未知字段弄丢了 = 用户设置被静默删除"
        );
        assert!(text.contains("nested"));
        assert!(text.contains("newline"));
    }

    #[test]
    fn 缺字段时用默认_而不是报错() {
        let dir = tmp_root("missing-field");
        let root = dir.path();
        std::fs::write(path(root), r#"{"futurePref":1}"#).unwrap();
        let p = load(root).unwrap().unwrap();
        assert_eq!(p.submit_mode, None, "没有 submitMode ⇒ None ⇒ 前端用默认");
    }

    #[test]
    fn 坏_json_如实报错() {
        let dir = tmp_root("broken");
        let root = dir.path();
        std::fs::write(path(root), "{ bad").unwrap();
        assert!(load(root).is_err());
    }

    #[test]
    fn 跟_hotkeys_是两个文件_互不覆盖() {
        let dir = tmp_root("separate");
        let root = dir.path();
        // hotkeys 自己的文件
        let mut hk = std::collections::BTreeMap::new();
        hk.insert("chat.abort".to_string(), Some("Mod+.".to_string()));
        crate::hotkeys::save(root, &hk).unwrap();

        // preferences 自己的文件
        save(
            root,
            &Preferences {
                submit_mode: Some("send".into()),
                ..Default::default()
            },
        )
        .unwrap();

        assert!(root.join("hotkeys.json").exists());
        assert!(root.join(FILE_NAME).exists());
        // 两个都能读回来
        assert!(crate::hotkeys::load(root).unwrap().is_some());
        assert!(load(root).unwrap().is_some());
    }
}
