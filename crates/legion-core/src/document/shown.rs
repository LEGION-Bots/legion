//! ⭐ **当前展示的文档**（`legion_show` 的状态）—— 以及它对应的**编辑副本**。
//!
//! ## 为什么状态住在 Rust
//!
//! AGENTS.md：**读平台状态的一方必须在进程内**。
//! agent 在 Rust 侧调 `legion_show()`，它取不到前端的 `documentStore`。
//! ⇒ 真相在 Rust，前端**订阅**着呈现。
//!
//! ## ⭐ 为什么一律开副本（2026-10-17 煊拍）
//!
//! > 「一律开副本就好了。最多我们 viewer 的 save 按钮一律是 save as 行为，
//! >  让用户自己存……他想覆盖就覆盖想存新副本就新副本，不用替他决策。」
//!
//! 三条实测依据：
//!
//! 1. **Edge 里画标注不自动落盘**（实测：原文件 mtime/md5 都没变，标注只在内存）
//!    ⇒ 用户以为"我在改这份文件"，其实没有。
//! 2. **agent 标注会积累** ⇒ 直接改原件 = 污染用户的文件。
//! 3. 副本让**原件永远干净** ⇒ 不需要"清除 agent 标注"这种界面动作。
//!
//! ⇒ 判据一句话：**谁要写，谁拿副本。**（这里「写」包括 agent 标、也包括用户在界面上标）
//!
//! ## ⭐ 副本复用策略（为什么不每次新建）
//!
//! | | 每次新建 | **按原路径 hash 复用** |
//! |---|---|---|
//! | agent 第二次进来 | 拿到一个新路径，上次标的**凭空消失** | 路径稳定，上次标的还在 |
//! | agent 记住的路径 | 失效 | 一直有效 |
//!
//! **但复用有个必须防的坑**：原件被重新导出（内容变了）而副本还是旧的
//! ⇒ agent 读到**过期内容**，比丢标注危险得多。
//!
//! ⇒ 规则：**路径按 hash 稳定，但每次 show 比对原件 `mtime + size`，变了就重复制。**
//!
//! ## 清理时机
//!
//! **退出时清掉整个 `/tmp/legion-docs`**（煊定）。
//! 不保留 N 天 —— 保留的话 agent 还得在 tmp 里翻才知道哪个是哪个，还不一定翻对。
//!
//! ⚠️ `/tmp` 本身也有系统清理（macOS：`com.apple.tmp_cleaner` 删 3 天没动的），
//! 但那是"3 天"，不是"退出"。我们自己的清理要**精确到退出**。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use super::viewers::ViewerId;
use super::ShowMode;

/// 副本根目录（`legion_show` 的所有副本住这里）。
pub const COPY_ROOT: &str = "/tmp/legion-docs";

/// ⭐ 这个路径是不是**我们自己开的副本**（住在 [`COPY_ROOT`] 下）。
///
/// ## 为什么需要这个判据
///
/// `serve_view` 要对 PDF 开副本，然后把副本路径交给前端；前端用 302 绕一圈
/// 回来时**必须知道"已经开过了"**，否则无限开副本。
///
/// 判据有两条路可选：
///
/// | 判据 | 能不能被伪造 |
/// |---|---|
/// | URL 里带个 `&copy=1` 标记 | ✅ 客户端随便加 |
/// | **路径本身在 `COPY_ROOT` 下** | ❌ 路径不会撒谎 |
///
/// 选后者。能改 URL 的人本来就能直接改文件，但我们**不给他一个"让服务端
/// 跳过保护"的开关** —— 那种开关迟早会被一次误传参打开。
///
/// ⚠️ 用 `starts_with` 而不是"父目录 == COPY_ROOT"：副本是
/// `<root>/<fingerprint>/<name>`，多一层指纹目录。
pub fn is_managed_copy(path: &str) -> bool {
    Path::new(path).starts_with(COPY_ROOT)
}

/// 当前展示的文档。
///
/// ## ⚠️ 为什么 `editing` / `pages` 是 `Option`（2026-11-23，issue #910 发现 2）
///
/// 「现在展示的是哪份」**不等于「一定有一份副本」**：
///
/// | 怎么展示的 | 有副本？ | `editing` 给谁用 |
/// |---|---|---|
/// | [`ShowMode::Inline`]（PDF：开副本 + 标注） | ✅ | agent 读写标注走它 |
/// | [`ShowMode::Embedded`]（HTML：右栏） | ❌ 我们**不碰**用户文件 | — |
/// | [`ShowMode::External`]（md / 别的：外部窗口） | ❌ | — |
///
/// 以前这个 struct 是「一定有一份副本」的形状，于是 HTML / 外部那条路
/// **干脆一个字都不记** ⇒ 空参调 `legion_show()` 永远说「没有在展示」
/// （issue #910 发现 2 就是这条）。
///
/// ⇒ 换成「**必有 mode + 可有副本**」：没副本就如实 `None`，
///   **不编一个假路径**（编了就是第二份真相）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownDoc {
    /// 用户的原件（**永不被我们修改**）
    pub original: String,
    /// ⭐ **agent 该读写的那份**（副本）。只有 `Inline` 有；用户要留，自己另存。
    pub editing: Option<String>,
    /// 页数（只有 `Inline` 知道）
    pub pages: Option<u32>,
    /// ⭐ 怎么展示的 —— 读回时照这个还原 `ShowResult.mode`。
    ///
    /// ⚠️ 少了这一格就会「读回一律说 inline」—— 那是**错的事实**，
    ///    比没有读回更糟（agent 会去读一个不存在的副本）。
    pub mode: ShowMode,
    /// ⭐ **当时是哪个 viewer** —— 读回时原样还回去，**不重新算**。
    ///
    /// 为什么必须记、不能读回时 `resolve(original)` 再算一遍：
    /// 有些情况「算出来的」跟「当时用的」不一样 ——
    /// 一份后缀是 `.pdf` 但解析失败的文件，当时退回的是 `Unsupported`，
    /// 而按后缀重新算会得到 `Pdf` ⇒ agent 读回后会以为它能标注，
    /// 实际前端挂的却是「看不了」页。（#914 加这一格时发现的）
    pub kind: ViewerId,
}

/// 复制/比对时用的原件指纹。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fingerprint {
    size: u64,
    /// 修改时间（纳秒）。⚠️ 用纳秒不用秒 —— 同一秒内改两次要能分辨。
    mtime_nanos: u128,
}

fn fingerprint(p: &Path) -> std::io::Result<Fingerprint> {
    let m = std::fs::metadata(p)?;
    let mtime_nanos = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Ok(Fingerprint {
        size: m.len(),
        mtime_nanos,
    })
}

/// 原路径 → 副本所在目录（`<root>/<hash>`）。
///
/// 用 `DefaultHasher` 而不是引入新依赖：目的是**同一个原路径稳定得到同一个目录**，
/// 不需要抗碰撞（真撞了也只是两个文件共用目录，名字里还有原文件名）。
fn copy_dir_for(original: &str, root: &Path) -> PathBuf {
    let mut h = DefaultHasher::new();
    original.hash(&mut h);
    root.join(format!("{:016x}", h.finish()))
}

/// ⭐ 给一份原件准备**编辑副本**，返回副本路径。
///
/// 三条规则：
/// 1. 路径按**原路径 hash** 稳定 ⇒ agent 第二次进来看得到上次标的
/// 2. 原件 `mtime + size` 变了 ⇒ **重新复制**（绝不读到过期内容）
/// 3. 没变 ⇒ **复用**（保住 agent 和用户上次的标注）
pub fn copy_for_edit(original: &str, root: &Path) -> Result<PathBuf, String> {
    let src = Path::new(original);
    if !src.exists() {
        return Err(format!("原件不存在：{original}"));
    }
    if src.is_dir() {
        return Err(format!("这是一个目录，不是文件：{original}"));
    }
    let fp = fingerprint(src).map_err(|e| format!("读不到原件信息：{e}"))?;

    let dir = copy_dir_for(original, root);
    std::fs::create_dir_all(&dir).map_err(|e| format!("建副本目录失败：{e}"))?;

    let name = src
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document.pdf".to_string());
    let dst = dir.join(name);

    // 指纹记在旁边（`.meta`），跟副本同名的隐藏邻居
    let meta_path = dir.join(".fingerprint");

    let same = dst.exists()
        && std::fs::read_to_string(&meta_path)
            .ok()
            .map(|s| s.trim().to_string())
            .map(|s| s == fp_key(fp))
            .unwrap_or(false);

    if !same {
        std::fs::copy(src, &dst).map_err(|e| format!("复制失败：{e}"))?;
        std::fs::write(&meta_path, fp_key(fp)).map_err(|e| format!("写指纹失败：{e}"))?;
    }

    Ok(dst)
}

fn fp_key(fp: Fingerprint) -> String {
    format!("{}:{}", fp.size, fp.mtime_nanos)
}

// ─────────────────────── 进程内状态 ───────────────────────

fn slot() -> &'static Mutex<Option<ShownDoc>> {
    static S: OnceLock<Mutex<Option<ShownDoc>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

/// 记下「现在展示的是这份」。
pub fn set_shown(doc: ShownDoc) {
    *slot().lock().expect("shown 锁中毒") = Some(doc);
}

/// 现在展示的是哪份（`None` = 没在展示）。
pub fn current() -> Option<ShownDoc> {
    slot().lock().expect("shown 锁中毒").clone()
}

/// 关掉（清掉状态）。
pub fn clear() {
    *slot().lock().expect("shown 锁中毒") = None;
}

/// 退出时清掉整个副本根目录。
///
/// ⚠️ 只删**我们自己建的** `COPY_ROOT`，不碰别的 tmp。
/// 删不掉也不该让退出失败（比如文件被占用）⇒ 返回错误让调用方决定。
pub fn cleanup_copies(root: &Path) -> std::io::Result<()> {
    if root.exists() {
        std::fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用临时目录 —— 见 [`crate::test_support::TestDir`]（issue #339）。
    ///
    /// 原来自己拼 `{pid}-{tag}` + `remove_dir_all`：唯一性靠人记得起不重名的 tag，
    /// 而且从不清理（`%TEMP%` 里会一直堆）。
    ///
    /// ⚠️ `TestDir` 实现 `Deref<Target = Path>` ⇒ 调用点写法不变。
    fn tmp_root(tag: &str) -> crate::test_support::TestDir {
        crate::test_support::TestDir::new(&format!("legion-shown-{tag}-"))
    }

    #[test]
    fn copy_lands_under_hash_dir_and_keeps_name() {
        let root = tmp_root("copy");
        let src = root.join("src.txt");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&src, b"hello").unwrap();

        let dst = copy_for_edit(src.to_str().unwrap(), &root.join("copies")).unwrap();
        assert!(dst.exists());
        assert_eq!(dst.file_name().unwrap(), "src.txt");
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "hello");

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn same_original_same_path_twice() {
        let root = tmp_root("stable");
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("a.txt");
        std::fs::write(&src, b"v1").unwrap();

        let copies = root.join("copies");
        let p1 = copy_for_edit(src.to_str().unwrap(), &copies).unwrap();
        let p2 = copy_for_edit(src.to_str().unwrap(), &copies).unwrap();
        assert_eq!(p1, p2, "同一原件的副本路径必须稳定（agent 会记住它）");

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn editing_copy_preserved_when_original_unchanged() {
        let root = tmp_root("preserve");
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("b.txt");
        std::fs::write(&src, b"orig").unwrap();

        let copies = root.join("copies");
        let dst = copy_for_edit(src.to_str().unwrap(), &copies).unwrap();

        // 模拟 agent 在副本上标注
        std::fs::write(&dst, b"orig + annotations").unwrap();

        // 原件没变 ⇒ 再 show 一次，副本上的标注必须还在
        let again = copy_for_edit(src.to_str().unwrap(), &copies).unwrap();
        assert_eq!(again, dst);
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "orig + annotations");

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn copy_is_refreshed_when_original_changes() {
        let root = tmp_root("refresh");
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("c.txt");
        std::fs::write(&src, b"version-1").unwrap();

        let copies = root.join("copies");
        let dst = copy_for_edit(src.to_str().unwrap(), &copies).unwrap();
        std::fs::write(&dst, b"stale annotations").unwrap();

        // 原件变了（内容 + 大小 + mtime 都会变）
        std::thread::sleep(std::time::Duration::from_millis(12));
        std::fs::write(&src, b"version-2-longer").unwrap();

        let dst2 = copy_for_edit(src.to_str().unwrap(), &copies).unwrap();
        assert_eq!(dst2, dst, "路径仍稳定（agent 的引用不失效）");
        assert_eq!(
            std::fs::read_to_string(&dst).unwrap(),
            "version-2-longer",
            "原件变了就必须重复制 —— 绝不能读到过期内容"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn missing_original_errors() {
        let root = tmp_root("missing");
        let r = copy_for_edit(
            root.join("nope.txt").to_str().unwrap(),
            &root.join("copies"),
        );
        assert!(r.is_err());
        std::fs::remove_dir_all(&root).ok();
    }
}
