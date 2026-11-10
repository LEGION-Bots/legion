//! ⭐ **偏好设置文件的通用读写** —— 原子写 / 坏数据降级 / 稀疏语义。
//!
//! ## 为什么抽这一层（2026-11-09 立）
//!
//! `hotkeys.rs` 先写好了这一套（原子写、空文件当没配过、坏 JSON 如实报错）。
//! 现在**第二个消费者出现了**（`preferences.rs` 的 submitMode），
//! 判据是「**第二个消费者出现才抽**」——
//!
//! 提前抽（只有一个用户时）的问题是：抽出来的接口是照着**想象**里的用法设计的，
//! 第二个真用户一来就会发现形状不对，还得再改一次。
//!
//! ⚠️ 但**不合并成一个文件**：`hotkeys.json` 与 `preferences.json` 路径分开。
//! 判据：文件名叫 hotkeys 就该只装 hotkeys —— 塞无关字段进去，
//! 将来谁改谁都得先读一遍全部内容才知道自己动了什么。
//!
//! ## 这一层不做什么
//!
//! - **不解释内容**（`T` 是调用方定义的，这里只管存取）
//! - **不做合并 / 默认值**（那是调用方的事，各模块语义不同）
//! - **不缓存**（每次真读盘 —— 配置小，且要保证「另一个进程改了能看见」）

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// 读一个 JSON 配置文件。
///
/// # 返回
///
/// - `Ok(None)` —— 文件不存在 / 空文件 ⇒ **用户从没配过**，调用方用默认值。
/// - `Ok(Some(v))` —— 读到了。
/// - `Err(e)` —— 真出错（权限 / JSON 坏了）。
///
/// ⚠️ **返回 `Err` 而不是静默归默认**，是为了让调用方能决定怎么处理：
/// 快捷键的选择是「吞掉 + 记日志」，别的模块可能想「在设置里显示配置文件坏了」。
/// 这个决定权不该被这一层拿走。
///
/// ⚠️ 空文件当成「没配过」—— 手误清空内容不该让界面报错。
pub fn load_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读 {} 失败：{e}", path.display())),
    };

    if text.trim().is_empty() {
        return Ok(None);
    }

    let parsed: T = serde_json::from_str(&text)
        .map_err(|e| format!("{} 不是合法 JSON：{e}", path.display()))?;

    Ok(Some(parsed))
}

/// 写一个 JSON 配置文件（**原子写**）。
///
/// ## 为什么原子写
///
/// 直接 `write` 到目标文件，如果进程在写一半被杀（关窗口 / 崩溃 / 断电），
/// 用户拿到的就是**截断的 JSON** ⇒ 下次启动配置全丢。
/// 这类配置小但改得频繁（用户会连点几下试键位 / 试档位），这个窗口是真实存在的。
///
/// 做法：先写 `<file>.tmp`，再 `rename` —— 同一文件系统内的 rename 是原子的。
///
/// ## 为什么 `create_dir_all`
///
/// 全新安装时 `~/.legion` 可能还不存在（首次改设置比首次启动晚）。
pub fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建目录 {} 失败：{e}", dir.display()))?;
    }

    let tmp = tmp_path(path);

    // 格式化输出（不是压成一行）—— 用户可能手改，diff 也要能看懂
    let text = serde_json::to_string_pretty(value).map_err(|e| format!("序列化失败：{e}"))?;

    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;

    std::fs::rename(&tmp, path).map_err(|e| {
        // 失败了留垃圾 tmp 不好，尽力清理（清不掉也不影响主要错误信息）
        let _ = std::fs::remove_file(&tmp);
        format!("替换 {} 失败：{e}", path.display())
    })?;

    Ok(())
}

/// 临时文件路径：`a.json` → `a.json.tmp`
fn tmp_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(".tmp");
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use std::collections::BTreeMap;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Sample {
        a: String,
        b: Option<String>,
    }

    /// 测试用的临时目录 —— **每次调用都是全新且唯一的一个**，`TempDir` drop 时自动删。
    ///
    /// ⚠️ **为什么这个 `tag` 现在只是「标签」而不是「唯一性来源」**（#319）：
    /// 改之前格式串是 `legion-prefs-test-{tag}-{pid}`，唯一性**全靠人起不重名的 tag** ——
    /// 而本文件和 `preferences.rs` 的格式串一字不差，tag 又有
    /// `missing` / `roundtrip` / `broken` 三个重名 ⇒ 并行跑时互相 `remove_dir_all`，
    /// 实测 `cargo test -p legion-core --lib` 三次有两次红。
    ///
    /// 现在唯一性由 `TempDir` 的**随机后缀**保证（结构保证），tag 只留下做可读性 ——
    /// 将来有人新加测试又起了重名的 tag，**也不会再撞**。
    ///
    /// 顺带：`remove_dir_all` 那一步本来就没意义（目录是 `create_dir_all` 刚建的），
    /// 却制造了一个「删完到再用之间」可以被别人踩的时间窗口 —— 现在整段消失。
    fn tmp_dir(tag: &str) -> tempfile::TempDir {
        // ⚠️ 不要写成 `&format!(…)` —— clippy 的 `needless_borrows_for_generic_args`
        //    会报（`with_prefix` 收 `impl AsRef<Path>`，`String` 直接就能用）。
        tempfile::TempDir::with_prefix(format!("legion-prefs-{tag}-")).expect("建测试目录")
    }

    fn sample() -> Sample {
        Sample {
            a: "x".into(),
            b: None,
        }
    }

    #[test]
    fn 文件不存在返回_none() {
        let base = tmp_dir("missing");
        let dir = base.path();
        let r: Result<Option<Sample>, _> = load_json(&dir.join("nope.json"));
        assert_eq!(r, Ok(None));
    }

    #[test]
    fn 存了能读回来() {
        let base = tmp_dir("roundtrip");
        let dir = base.path();
        let p = dir.join("a.json");
        save_json(&p, &sample()).unwrap();
        let got: Option<Sample> = load_json(&p).unwrap();
        assert_eq!(got, Some(sample()));
    }

    #[test]
    fn 空文件当成没配过() {
        let base = tmp_dir("empty");
        let dir = base.path();
        let p = dir.join("a.json");
        std::fs::write(&p, "  \n\t ").unwrap();
        let r: Result<Option<Sample>, _> = load_json(&p);
        assert_eq!(r, Ok(None));
    }

    #[test]
    fn 坏_json_如实报错_不静默吞() {
        let base = tmp_dir("broken");
        let dir = base.path();
        let p = dir.join("a.json");
        std::fs::write(&p, "{ not json").unwrap();
        let r: Result<Option<Sample>, _> = load_json(&p);
        assert!(r.is_err());
        assert!(r.unwrap_err().contains("不是合法 JSON"));
    }

    #[test]
    fn 目录不存在时保存会自己建() {
        let base = tmp_dir("mkdir");
        let dir = base.path().join("x").join("y");
        let p = dir.join("a.json");
        save_json(&p, &sample()).unwrap();
        assert!(p.exists());
    }

    #[test]
    fn 保存后不留_tmp() {
        let base = tmp_dir("no-tmp");
        let dir = base.path();
        let p = dir.join("a.json");
        save_json(&p, &sample()).unwrap();
        assert!(!tmp_path(&p).exists());
    }

    #[test]
    fn 落盘是格式化的_能看能_diff() {
        let base = tmp_dir("pretty");
        let dir = base.path();
        let p = dir.join("a.json");
        save_json(&p, &sample()).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.lines().count() > 1);
    }

    #[test]
    fn 泛型对_map_也成立() {
        let base = tmp_dir("map");
        let dir = base.path();
        let p = dir.join("m.json");
        let mut m: BTreeMap<String, String> = BTreeMap::new();
        m.insert("k".into(), "v".into());
        save_json(&p, &m).unwrap();
        let got: Option<BTreeMap<String, String>> = load_json(&p).unwrap();
        assert_eq!(got, Some(m));
    }

    #[test]
    fn 覆盖写不会读到混合内容() {
        let base = tmp_dir("overwrite");
        let dir = base.path();
        let p = dir.join("a.json");
        save_json(
            &p,
            &Sample {
                a: "1".into(),
                b: None,
            },
        )
        .unwrap();
        let second = Sample {
            a: "2".into(),
            b: Some("y".into()),
        };
        save_json(&p, &second).unwrap();
        let got: Option<Sample> = load_json(&p).unwrap();
        assert_eq!(got, Some(second));
    }
}
