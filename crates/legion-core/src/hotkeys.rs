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
    let path = root.join(FILE_NAME);

    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读 {} 失败：{e}", path.display())),
    };

    // 空文件当成「没配过」（手误清空内容不该让界面报错）
    if text.trim().is_empty() {
        return Ok(None);
    }

    let parsed: Bindings = serde_json::from_str(&text)
        .map_err(|e| format!("{} 不是合法 JSON：{e}", path.display()))?;

    Ok(Some(parsed))
}

/// 写配置（**原子写**）。
///
/// ## 为什么原子写
///
/// 直接 `write` 到目标文件时，如果进程在写一半被杀（关窗口 / 崩溃 / 断电），
/// 用户拿到的就是一个**截断的 JSON** ⇒ 下次启动配置全丢。
/// 快捷键配置小但改得频繁（用户会连点几下试键位），这个窗口是真实存在的。
///
/// 做法：先写 `hotkeys.json.tmp`，再 `rename` —— 同一文件系统内的 rename 是原子的。
///
/// ## 为什么要 `create_dir_all`
///
/// 全新安装时 `~/.legion` 可能还不存在（首次改键比首次启动晚）。
pub fn save(root: &Path, bindings: &Bindings) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| format!("建目录 {} 失败：{e}", root.display()))?;

    let path = root.join(FILE_NAME);
    let tmp = tmp_path(&path);

    // 格式化输出（不是压成一行）—— 用户可能手改，diff 也要能看懂
    let text = serde_json::to_string_pretty(bindings).map_err(|e| format!("序列化失败：{e}"))?;

    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;

    std::fs::rename(&tmp, &path).map_err(|e| {
        // 失败了留下垃圾 tmp 不好，尽力清理（清不掉也不影响主要错误信息）
        let _ = std::fs::remove_file(&tmp);
        format!("替换 {} 失败：{e}", path.display())
    })?;

    Ok(())
}

/// 临时文件路径：`hotkeys.json` → `hotkeys.json.tmp`
fn tmp_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(".tmp");
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个测试用独立临时目录 —— ⚠️ 绝不能碰真实的 `~/.legion`
    fn tmp_root(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("legion-hotkeys-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("建测试目录");
        d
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
        let root = tmp_root("mkdir").join("nested").join("deeper");
        assert!(!root.exists());
        save(&root, &sample()).unwrap();
        assert_eq!(load(&root), Ok(Some(sample())));
    }

    #[test]
    fn 保存后不留_tmp_垃圾() {
        let root = tmp_root("no-tmp");
        save(&root, &sample()).unwrap();
        assert!(
            !tmp_path(&root.join(FILE_NAME)).exists(),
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
