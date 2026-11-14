//! ⭐ 快捷键配置的**持久化**（`~/.legion/hotkeys.json`）。
//!
//! ## 为什么这个模块在 core 而不是壳里
//!
//! `src-tauri/` 只做 IPC 转发（AGENTS.md §3 铁律）——
//! 「存哪、存什么形状、坏了怎么办」全是业务判断，住这里，且能单跑测试：
//! `cargo test -p legion-core hotkeys`。
//!
//! ## 为什么存 `~/.legion` 而不是 localStorage
//!
//! 判据：**这数据丢了，用户会不会心疼？**
//!
//! | localStorage | `~/.legion` |
//! |---|---|
//! | 主题 · 侧栏折叠 · 列宽 | 快捷键配置 · MCP 配置 |
//! | 丢了回默认，不算损失 | 用户花半小时配过，丢了要重配 |
//!
//! 三条快捷键专属理由（不是「统一好看」）：
//!
//! 1. ⚠️ **`LEGION_HOME` 隔离会失灵** —— 破坏性测试靠 `LEGION_HOME=/tmp/legion-dev`
//!    换数据根，但 localStorage 在 **WebView 自己的用户目录**，不跟着走
//!    ⇒ 测试里改的键会串进真实配置。
//! 2. 用户清缓存 / 重装前端，配置就没了 —— 那是**用户资产**。
//! 3. 将来要做导入导出 / 冲突校验，Rust 侧读不到 localStorage。
//!
//! ## 存储形状：**稀疏差异**，不是全量快照
//!
//! ```json
//! { "chat.abort": "Mod+Shift+X", "settings.open": null }
//! ```
//!
//! ⚠️ 只存跟默认不同的，理由有二：
//! - 将来调整默认键位时，**没改过的用户自动跟着变**（全量快照会把他们钉死在旧值）
//! - 用户在设置界面上看到的、和文件里写的，语义一致（都是「我动过什么」）
//!
//! ⚠️ `null` 是**有意义的**（用户主动清空这个键位），不是「没配过」——
//!    后者表现为**键不存在**。两者不能混。

use crate::prefs;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 用户配置 = `命令 id → 组合串 / null`。
///
/// 用 `BTreeMap` 而不是 `HashMap`：**落盘顺序稳定** ⇒ git diff / 人工看文件
/// 不会因为哈希顺序每次都变。
pub type Bindings = BTreeMap<String, Option<String>>;

/// 配置文件名（跟 MCP 配置同级，都住 `~/.legion`）。
pub const FILE_NAME: &str = "hotkeys.json";

/// 读配置。
///
/// # 返回
///
/// - `Ok(None)` —— 文件不存在 / 空文件 ⇒ **用户从没改过**，前端用默认值。
/// - `Ok(Some(map))` —— 读到了。
/// - `Err(e)` —— 真出错（权限 / JSON 坏了）。
///
/// ⚠️ **调用方（壳）遇错一律返回 `null`，不要往前端抛。**
/// 快捷键全废也比应用起不来好。这里如实报错是为了**测试能断言**，
/// 以及将来能在「设置」里显示「你的配置文件坏了，已忽略」。
pub fn load(root: &Path) -> Result<Option<Bindings>, String> {
    prefs::load_json(&path(root))
}

/// 写配置（**原子写** —— 实现见 [`crate::prefs::save_json`]）。
///
/// ## 为什么原子写
///
/// 直接 `write` 到目标文件时，如果进程在写一半被杀（关窗口 / 崩溃 / 断电），
/// 用户拿到的就是一个**截断的 JSON** ⇒ 下次启动配置全丢。
/// 快捷键配置小但改得频繁（用户会连点几下试键位），这个窗口是真实存在的。
pub fn save(root: &Path, bindings: &Bindings) -> Result<(), String> {
    prefs::save_json(&path(root), bindings)
}

/// `hotkeys.json` 的完整路径。
pub fn path(root: &Path) -> PathBuf {
    root.join(FILE_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个测试用独立临时目录 —— ⚠️ 绝不能碰真实的 `~/.legion`
    ///
    /// ## 为什么返回 `TempDir` 而不是 `PathBuf`（issue #339）
    ///
    /// 原来的写法：
    ///
    /// ```rust,ignore
    /// temp_dir().join(format!("legion-hotkeys-test-{tag}-{}", process::id()))
    /// // 然后 remove_dir_all + create_dir_all
    /// ```
    ///
    /// 唯一性靠 **`{tag}-{pid}`** ⇒ 全靠「人记得每次起不重名的 tag」。
    /// #319 就是两处**碰巧**用了同一个格式串撞出来的（#331 用 TempDir 修了那一处）。
    ///
    /// 而且 `remove_dir_all` 之后到 `create_dir_all` 之间有个**空窗**：
    /// 那一瞬间目录不存在，并行的另一个用同名目录的测试会在那儿翻车。
    ///
    /// ⇒ `TempDir` 一个动作解决三件事：**随机后缀（结构保证唯一）+ 立即建好（无空窗）+
    /// drop 自动删（不再堆 `%TEMP%`）**。
    ///
    /// ⚠️ 返回值 [`TestDir`] 实现了 `Deref<Target = Path>` ⇒ 调用点的
    /// `&root` / `root.join(..)` **写法完全不用改**。
    fn tmp_root(tag: &str) -> crate::test_support::TestDir {
        crate::test_support::TestDir::new(&format!("legion-hotkeys-{tag}-"))
    }

    fn sample() -> Bindings {
        let mut b = Bindings::new();
        b.insert("chat.abort".into(), Some("Mod+.".into()));
        b.insert("settings.open".into(), None); // 用户清空了
        b
    }

    #[test]
    fn 没有文件时返回_none_而不是报错() {
        let root = tmp_root("missing");
        assert_eq!(load(&root), Ok(None));
    }

    #[test]
    fn 存了能原样读回来() {
        let root = tmp_root("roundtrip");
        save(&root, &sample()).unwrap();
        assert_eq!(load(&root), Ok(Some(sample())));
    }

    #[test]
    fn 空文件当成没配过_不让界面报错() {
        let root = tmp_root("empty");
        std::fs::write(root.join(FILE_NAME), "   \n").unwrap();
        assert_eq!(load(&root), Ok(None));
    }

    #[test]
    fn 坏_json_如实报错_调用方负责吞() {
        let root = tmp_root("broken");
        std::fs::write(root.join(FILE_NAME), "{ not json").unwrap();
        let r = load(&root);
        assert!(
            r.is_err(),
            "坏 JSON 必须报错，否则「配置文件坏了」这件事无从发现"
        );
        assert!(r.unwrap_err().contains("不是合法 JSON"));
    }

    #[test]
    fn 目录不存在时保存会自己建() {
        // ⚠️ **必须先绑定 holder，不能写成 `tmp_root("mkdir").join(..)`**
        //
        // 那样的临时值在这条语句结束时就被 drop ⇒ 守卫过期 ⇒ 后面 `save()`
        // 自己 `create_dir_all` 重建出来的目录**没人管**，永远留在 `%TEMP%`。
        // 实测（2026-11-14）：改完 B 级 4 处后跑全量，`legion-hotkeys-*` 仍 +1。
        let holder = tmp_root("mkdir");
        let root = holder.join("nested").join("deeper");
        assert!(!root.exists());
        save(&root, &sample()).unwrap();
        assert_eq!(load(&root), Ok(Some(sample())));
    }

    #[test]
    fn 保存后不留_tmp_垃圾() {
        let root = tmp_root("no-tmp");
        save(&root, &sample()).unwrap();
        assert!(
            !{
                // 临时文件路径 = `<file>.tmp`（实现细节在 prefs，这里只拼出来断言）
                let mut s = root.join(FILE_NAME).as_os_str().to_os_string();
                s.push(".tmp");
                PathBuf::from(s)
            }
            .exists(),
            "原子写的临时文件必须被 rename 掉，不能留残留"
        );
    }

    #[test]
    fn 覆盖写不会读到半截内容() {
        let root = tmp_root("overwrite");
        let mut first = Bindings::new();
        first.insert("a".into(), Some("Mod+A".into()));
        save(&root, &first).unwrap();

        let mut second = Bindings::new();
        second.insert("b".into(), Some("Mod+B".into()));
        save(&root, &second).unwrap();

        // 读回来必须是完整的第二版，不是两个的混合
        assert_eq!(load(&root), Ok(Some(second)));
    }

    #[test]
    fn null_和缺失是两件事() {
        let root = tmp_root("null-vs-missing");
        let mut b = Bindings::new();
        b.insert("explicitly.cleared".into(), None); // 用户清空
                                                     // "never.touched" 压根不存在
        save(&root, &b).unwrap();

        let got = load(&root).unwrap().unwrap();
        assert!(
            got.contains_key("explicitly.cleared"),
            "null 必须落盘（用户主动清空）"
        );
        assert!(!got.contains_key("never.touched"), "没配过的不该出现");
        assert_eq!(got.get("explicitly.cleared"), Some(&None));
    }

    #[test]
    fn 落盘格式是给人看的_不是压成一行() {
        let root = tmp_root("pretty");
        save(&root, &sample()).unwrap();
        let text = std::fs::read_to_string(root.join(FILE_NAME)).unwrap();
        assert!(
            text.lines().count() > 1,
            "用户可能手改，压成一行没法看也没法 diff"
        );
    }
}
