//! **测试专用工具**（issue #339）。
//!
//! ⚠️ 只在 `#[cfg(test)]` 下编译 —— 不进产品二进制。
//!
//! # 为什么有这个模块
//!
//! 全仓的测试各自写了一份 `tmp_root` / `tmpdir`：
//!
//! ```rust,ignore
//! fn tmp_root(tag: &str) -> PathBuf {
//!     let d = std::env::temp_dir().join(format!("legion-xxx-{tag}-{}", process::id()));
//!     let _ = std::fs::remove_dir_all(&d);
//!     std::fs::create_dir_all(&d).expect("建测试目录");
//!     d
//! }
//! ```
//!
//! 同一份逻辑抄了 N 遍，而且每一遍都带着同一个缺陷：
//!
//! | 问题 | 后果 |
//! |---|---|
//! | 唯一性靠 `{tag}-{pid}` | 全靠「人记得起不重名的 tag」。#319 就是两处**碰巧**同格式串撞的 |
//! | `remove_dir_all` → `create_dir_all` 之间有空窗 | 那一刻目录不存在，并行的同名测试会翻车 |
//! | 从不清理 | 实测 `%TEMP%` 堆了 3614 个 `legion*` 条目 / 156 次测试跑 |
//!
//! ⇒ 收到一处，用 [`TestDir`]。
//!
//! # 用法
//!
//! ```rust,ignore
//! let dir = TestDir::new("my-test");   // 随机后缀，立即建好
//! let root: &Path = &dir;              // Deref 到 Path，当普通路径用
//! drop(dir);                           // 目录被删（作用域结束自动）
//! ```

use std::path::{Path, PathBuf};

/// 测试用临时目录：**随机后缀 + 立即建好 + drop 自动删**。
///
/// ## 为什么不是直接用 `tempfile::TempDir`
///
/// `TempDir` 只实现了 `AsRef<Path>`，**没有 `Deref<Target = Path>`**
/// （实测 tempfile 3.27.0）。于是 `dir.join("x")` 编译不过，每个调用点都得写
/// `dir.path().join("x")` —— 全仓 51 个调用点，纯噪声。
///
/// ⇒ 这个 wrapper 补上那一块：`Deref` 让调用点写法和原来的 `PathBuf` **完全一样**，
/// `Drop` 交给内部 `TempDir`。
///
/// ⚠️ **不要**给它加 `Clone` / `Copy` —— 复制会得到两个 owner，
/// 先 drop 的那个就把目录删了，另一个还在用（静默丢文件，最难查的一种）。
pub struct TestDir(tempfile::TempDir);

impl TestDir {
    /// 建一个带 `prefix` 前缀的临时目录（实际名字 = `prefix` + 随机后缀）。
    ///
    /// ⚠️ **`prefix` 只用来给人和日志看，不承担唯一性** —— 唯一性由随机后缀保证。
    /// 所以两个测试用同一个 prefix 也不会打架（这点和旧的 `{tag}-{pid}` 相反）。
    pub fn new(prefix: &str) -> Self {
        Self(
            tempfile::Builder::new()
                .prefix(prefix)
                .tempdir()
                .expect("建测试临时目录失败"),
        )
    }
}

impl std::ops::Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        self.0.path()
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        self.0.path()
    }
}

impl TestDir {
    /// 路径本体（`&Path`）。
    ///
    /// 和 `&*dir` / `dir.as_ref()` 等价 —— 给「想写得明白一点」的调用点用。
    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// `PathBuf` 形态，给**需要拥有**路径的场景（比如喂进一个要 `PathBuf` 的 API）。
    ///
    /// ⚠️ 拿到 `PathBuf` 之后**别丢掉 `self`** —— 那会立刻删目录，
    /// `PathBuf` 就指向一个不存在的地方。
    pub fn to_path_buf(&self) -> PathBuf {
        self.0.path().to_path_buf()
    }
}

impl std::fmt::Debug for TestDir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 手写 Debug：`.expect()` 的失败信息里要能看见路径，
        // 而 `TempDir` 的字段是私有的。
        f.debug_tuple("TestDir").field(&self.0.path()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ **同一个 prefix 两次 ⇒ 两个不同目录**。
    ///
    /// 这是本模块存在的**核心理由**（issue #339）：唯一性由随机后缀保证，
    /// `prefix` 只承担可读性。所以「两个测试碰巧起了同一个 tag」不会打架 ——
    /// 而旧的 `{tag}-{pid}` 模式在这种情况下**必撞**（#319 就是这么来的）。
    #[test]
    fn 同一个_prefix_不会撞() {
        let a = TestDir::new("same-prefix-");
        let b = TestDir::new("same-prefix-");
        assert_ne!(a.path(), b.path(), "两次应当拿到不同目录");
        assert!(a.exists() && b.exists());
    }

    /// ⭐ **drop 之后目录消失** —— 「不再堆 `%TEMP%`」这个收益就靠它。
    ///
    /// ⚠️ 这条不能靠「跑完去看 `%TEMP%`」验（那是外部观察，容易漏），
    /// 必须在测试里**直接断言**，否则将来有人把 Drop 去掉也没人拦得住。
    #[test]
    fn drop_之后目录被删掉() {
        let p = {
            let dir = TestDir::new("drop-check-");
            let p = dir.to_path_buf();
            assert!(p.exists(), "建出来就该在");
            p
        }; // `dir` 在这里 drop
        assert!(!p.exists(), "drop 之后目录该没了 —— 否则就是又堆起来了");
    }

    /// `Deref` 生效：能直接当 `Path` 用（这是「51 个调用点不用改」的前提）。
    #[test]
    fn deref_到_path() {
        let dir = TestDir::new("deref-check-");
        // `join` 来自 `Path`，不是 `TestDir` 自己的方法
        let child = dir.join("a").join("b");
        assert!(child.starts_with(dir.path()));
        // 传给要 `&Path` 的函数也行
        fn takes_path(_p: &Path) {}
        takes_path(&dir);
    }
}
