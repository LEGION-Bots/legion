//! webhook 原文落盘 —— 通知正文里只放摘要 + 一行 `原文: <path>`，要细节的
//! agent 自己 `read` 那个文件（**全文一字不截**）。
//!
//! ## 为什么落盘而不是把 payload 塞进正文
//!
//! 一条 `issue_comment` 的 payload 格式化后 8–9 KB。信是叫醒人用的，不是搬运
//! payload 的 —— 塞进正文就是每次叫醒都付这些 token。摘要已经给了来源 / 编号 /
//! 标题；其余字段（labels、avatar_url、assignees ……）留在盘上，谁要谁去读。
//!
//! ## 位置与寿命
//!
//! 根是 [`crate::paths::webhook_spool_root`]（`~/.legion/webhook-spool/`）。
//! **这是临时文件**：落盘时顺手修剪到 [`MAX_SPOOL_FILES`] 个，老的那个随时
//! 会被后来的顶掉。要永久留档的东西别指望它。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 落盘目录里最多留几个文件。
///
/// 超了删最老的 —— 文件名以毫秒时间戳打头，字典序就是时间序。
/// 300 个 ≈ 几天的量（Gitea 全局 webhook 一天几十条），一次请求写一个文件。
pub const MAX_SPOOL_FILES: usize = 300;

/// 文件名的前缀。修剪只认自己写的文件 —— 目录里混进别的（人手放的）不碰。
pub const FILE_PREFIX: &str = "webhook-";

/// 把一次 webhook 的请求体**原样**写进 `root`，回文件路径。
///
/// ⚠️ 文件名 = 毫秒 + 进程内自增序号 + 正文哈希（跟 `fetch_tool` 的落盘同一套）：
/// ① 只用毫秒 ⇒ 同一毫秒内两次请求直接撞；② 毫秒 + 正文哈希 ⇒ 同一毫秒里
/// 两份一样的 payload 照样撞（同一个文件名）。加一个进程内序号，
/// **同进程内结构上不可能重复**。跨进程时可能撞上，但那时正文哈希也相同
/// ⇒ 覆盖的是同一份内容，无害。
pub fn write(root: &Path, body: &[u8]) -> Result<PathBuf, String> {
    static SEQ: AtomicUsize = AtomicUsize::new(0);

    std::fs::create_dir_all(root).map_err(|e| format!("建目录 {} 失败：{e}", root.display()))?;

    let mut hasher = DefaultHasher::new();
    body.hash(&mut hasher);
    let tag = hasher.finish();
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = root.join(format!("{FILE_PREFIX}{ms}-{seq:04}-{tag:016x}.json"));

    std::fs::write(&path, body).map_err(|e| format!("写 {} 失败：{e}", path.display()))?;
    prune(root);
    Ok(path)
}

/// 超过 [`MAX_SPOOL_FILES`] 就把最老的删到上限。
///
/// ⚠️ 修剪失败一律吞掉（删不掉：被占用 / 没权限）：这一步是**顺手**做的，
/// **落盘本身已经成功了** —— 不能让一次删不掉把「原文写好了」变成 Err。
fn prune(root: &Path) {
    prune_to(root, MAX_SPOOL_FILES);
}

/// [`prune`] 的本体 —— 上限做成参数，测试不用真造 300 个文件。
fn prune_to(root: &Path, max: usize) {
    let Ok(rd) = std::fs::read_dir(root) else {
        return;
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with(FILE_PREFIX) && n.ends_with(".json"))
        .collect();
    if names.len() <= max {
        return;
    }
    names.sort();
    let excess = names.len() - max;
    for n in names.iter().take(excess) {
        let _ = std::fs::remove_file(root.join(n));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个测试一个独有目录（不碰数据根）。
    fn tmpdir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "legion-webhook-spool-test-{}-{tag}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        p
    }

    /// 落盘的是**原样的字节**（不是重新序列化的 JSON）。
    #[test]
    fn writes_the_exact_bytes_and_returns_the_path() {
        let dir = tmpdir("exact");
        let body = br#"{"to":"zg","say":"hello \u4e16\u754c","n":1}"#;

        let p = write(&dir, body).unwrap();

        assert!(p.starts_with(&dir), "{}", p.display());
        assert!(p.to_string_lossy().ends_with(".json"), "{}", p.display());
        assert_eq!(
            std::fs::read(&p).unwrap(),
            body,
            "落盘要原样，不许改一个字节"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 同一毫秒里两次一样的 payload 也不能撞成同一个文件。
    #[test]
    fn two_writes_in_one_millisecond_do_not_collide() {
        let dir = tmpdir("collide");
        let body = br#"{"to":"zg","same":"payload"}"#;

        let a = write(&dir, body).unwrap();
        let b = write(&dir, body).unwrap();

        assert_ne!(a, b, "两次落盘撞了同一个文件名");
        assert_eq!(std::fs::read(&a).unwrap(), body);
        assert_eq!(std::fs::read(&b).unwrap(), body);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 超过上限就删最老的那几个，少的正是 `len - MAX` 个。
    #[test]
    fn prune_drops_the_oldest_ones_over_the_cap() {
        let dir = tmpdir("prune");
        std::fs::create_dir_all(&dir).unwrap();
        // 手工造 10 个名字（毫秒递增）；把上限临时当 3 —— 不造 300 个文件。
        for i in 0..10u128 {
            let name = format!(
                "{FILE_PREFIX}{:013}-{:04}-{:016x}.json",
                1_700_000_000_000u128 + i,
                0,
                i
            );
            std::fs::write(dir.join(name), b"{}").unwrap();
        }

        super::prune_to(&dir, 3);

        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left.len(), 3, "{left:?}");
        // 留下的必须是最后 3 个（时间戳最大的）
        assert!(left[0].contains("1700000000007"), "{left:?}");
        assert!(left[2].contains("1700000000009"), "{left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 目录里不是我们写的文件（不叫 `webhook-*.json`）不动。
    #[test]
    fn prune_leaves_foreign_files_alone() {
        let dir = tmpdir("foreign");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.txt"), b"keep me").unwrap();
        std::fs::write(dir.join("manual.json"), b"{}").unwrap();
        for i in 0..5u128 {
            let name = format!(
                "{FILE_PREFIX}{:013}-0000-{:016x}.json",
                1_700_000_000_000u128 + i,
                i
            );
            std::fs::write(dir.join(name), b"{}").unwrap();
        }

        super::prune_to(&dir, 1);

        assert!(dir.join("notes.txt").exists(), "别人的文件不该被删");
        assert!(
            dir.join("manual.json").exists(),
            "不叫 webhook-*.json 的不认"
        );
        let rest = std::fs::read_dir(&dir)
            .unwrap()
            .filter(|e| {
                let n = e.as_ref().unwrap().file_name().into_string().unwrap();
                n.starts_with(FILE_PREFIX) && n.ends_with(".json")
            })
            .count();
        assert_eq!(rest, 1, "我们写的只该留 1 个");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
