//! `OrgStore` 的文件系统实现 —— 读写 `~/.legion/org.toml`。
//!
//! ## 布局
//!
//! ```text
//! ~/.legion/
//!   ├── org.toml          ← 本文件管的：组织关系（分工图）
//!   └── profiles/
//!         ├── adai/
//!         │   └── legion.toml   ← 那个人本身（昵称 / 个性）
//!         └── er/
//! ```
//!
//! ⚠️ **判据**：`legion.toml` 是**那个人**的，`org.toml` 是**关系**的。
//! 一个人的部门不属于他，属于组织。
//!
//! ## ⚠️ 为什么用 TOML 不用 JSON
//!
//! 跟 `legion.toml` 一致（用户可能手改，TOML 更可读）。
//! 但**原子写**复用 `prefs::save_json` 那套思路 ——
//! 这里自己写一份 TOML 版的（`save_toml`），因为 `prefs` 那个是 JSON 专用。

use std::path::PathBuf;

use crate::org::OrgChart;
use crate::ports::OrgStore;
use crate::ProfileError;

/// `org.toml` 的文件名（相对 `~/.legion/`）。
pub const ORG_TOML: &str = "org.toml";

/// `org.toml` 的**磁盘形状**。
///
/// ⚠️ 跟 [`OrgChart`] 分开：磁盘形状是**序列化契约**（字段名一改老文件就读不了），
/// 领域类型是**代码契约**。两者同形但不同居 —— 将来领域类型加个派生的方法、
/// 或者磁盘格式要兼容旧版本，都不该互相牵连。
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct OrgFile {
    /// 总管的 agent id。
    #[serde(skip_serializing_if = "Option::is_none", default)]
    chief_of_staff: Option<String>,
}

impl From<OrgFile> for OrgChart {
    fn from(f: OrgFile) -> Self {
        Self {
            chief_of_staff: f.chief_of_staff,
        }
    }
}

impl From<&OrgChart> for OrgFile {
    fn from(c: &OrgChart) -> Self {
        Self {
            chief_of_staff: c.chief_of_staff.clone(),
        }
    }
}

/// `~/.legion/org.toml` 的读写实现。
pub struct FsOrgStore {
    /// ⚠️ 存的是**完整文件路径**，不是根目录。
    ///
    /// 理由：`~/.legion` 的算法只有一个事实源（`paths::Roots::detect()`），
    /// 让调用方把整条路径递进来，这里就不用自己拼一遍
    /// （拼第二遍 = 又一个会跟 `LEGION_HOME` 走岔的实现）。
    path: PathBuf,
}

impl FsOrgStore {
    /// 指定 `org.toml` 的**完整路径**（**传进来，不写死** —— 好测、好换）。
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn path(&self) -> PathBuf {
        self.path.clone()
    }
}

impl OrgStore for FsOrgStore {
    fn read(&self) -> Result<OrgChart, ProfileError> {
        let path = self.path();

        // ⚠️ **文件不存在 = 空组织，不是错误**。
        //    刚装的 legion、单 agent 用户、还没建过部门 —— 都是正常状态。
        //    「没有组织」和「读组织失败」必须在类型上分开，否则启动会因为没有
        //    一个可选文件而报错。
        if !path.exists() {
            return Ok(OrgChart::default());
        }

        let text = std::fs::read_to_string(&path).map_err(ProfileError::Root)?;

        // ⚠️ 解析失败**不返回 Err** —— 而是留痕 + 退回空组织。
        //
        //    理由：org.toml 是**可选的组织信息**，它坏了不该让 agent 起不来
        //    （agent 的人格在 memory.redb + legion.toml，跟这个文件无关）。
        //    但**必须 log** —— 静默返回空会让「文件坏了」和「还没有组织」
        //    长得一模一样，而前者用户是能感知到的（「我设的部门没了」）。
        match toml::from_str::<OrgFile>(&text) {
            Ok(f) => Ok(f.into()),
            Err(e) => {
                tracing::warn!(
                    target: "legion::org",
                    path = %path.display(),
                    error = %e,
                    "org.toml 解析失败 —— 按「没有组织」处理。文件内容有问题时组织信息会全部丢失，\
                     但 agent 本身不受影响"
                );
                Ok(OrgChart::default())
            }
        }
    }

    fn write(&self, chart: &OrgChart) -> Result<(), ProfileError> {
        let path = self.path();

        // ---- 原子写：先写 .tmp 再 rename ----
        //
        // ⚠️ 直接写目标文件的话，进程在写一半被杀（关窗口 / 崩溃 / 断电）
        //    用户拿到的就是**截断的 TOML** ⇒ 组织关系全丢。
        //    同一文件系统内的 rename 是原子的。
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(ProfileError::Root)?;
        }

        let text = toml::to_string_pretty(&OrgFile::from(chart)).map_err(|e| {
            // 序列化失败本质是「写不出去」—— 归到 Write
            ProfileError::Write(std::io::Error::other(format!("序列化 org.toml 失败：{e}")))
        })?;

        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text.as_bytes()).map_err(ProfileError::Root)?;

        std::fs::rename(&tmp, &path).map_err(|e| {
            // 失败了留垃圾 tmp 不好，尽力清理
            let _ = std::fs::remove_file(&tmp);
            ProfileError::Root(e)
        })?;

        Ok(())
    }

    fn path_hint(&self) -> Option<PathBuf> {
        Some(self.path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 临时目录（drop 时自动删 —— `TestDir` 负责，不用手写 `remove_dir_all`）
    /// 返回 (临时目录, org.toml 完整路径)
    ///
    /// ## ⚠️ 唯一性**不能靠时钟**（#958）
    ///
    /// 原来是 `pid + 纳秒`，而且目录**永不删除**（无 `Drop`）。
    /// 两者叠起来更阴：不删 ⇒ 不互删，但两条测试会**共写同一个 `org.toml`** ——
    /// 那是比“文件没了”更难查的一种（看到了别人的数据，断言可能恰好碰对）。
    ///
    /// ⇒ 用 [`crate::test_support::TestDir`]：随机后缀（不靠时钟）+ drop 自动删。
    fn tmp_root() -> (crate::test_support::TestDir, PathBuf) {
        let dir = crate::test_support::TestDir::new("legion-org-test-");
        let f = dir.join(ORG_TOML);
        (dir, f)
    }

    #[test]
    fn 文件不存在时返回空组织_不报错() {
        let (dir, f) = tmp_root();
        let s = FsOrgStore::new(&f);
        let c = s.read().unwrap();
        assert!(c.is_empty());
        assert!(c.chief_of_staff.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 写进去再读出来一致() {
        let (dir, f) = tmp_root();
        let s = FsOrgStore::new(&f);

        let c = OrgChart {
            chief_of_staff: Some("adai".into()),
        };

        s.write(&c).unwrap();
        let back = s.read().unwrap();
        assert_eq!(back, c);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 落盘格式是人能读的_toml() {
        let (dir, f) = tmp_root();
        let s = FsOrgStore::new(&f);
        let c = OrgChart {
            chief_of_staff: Some("adai".into()),
        };
        s.write(&c).unwrap();

        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("chief_of_staff"), "实际：{text}");
        assert!(
            !text.contains("[sections]"),
            "[sections] 已退役，写回不该再写它：{text}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// V11：手改 `org.toml` 里写一个 `[sections]` —— **不再被任何地方读到**。
    ///
    /// 旧文件还在磁盘上（用户手写的）时：能正常读（不报错）、总管还是那个总管，
    /// **老板子里的部门已经搬进 DB 了**（`legion_core::board`）。
    #[test]
    fn v11_手写的_sections_不再被读到_也不报错() {
        let (dir, f) = tmp_root();
        let s = FsOrgStore::new(&f);
        std::fs::write(
            &f,
            "chief_of_staff = \"adai\"\n\n[sections]\n\"开发\" = [\"adai\", \"er\"]\n",
        )
        .unwrap();

        let c = s.read().expect("带 [sections] 的旧文件照样能读，不报错");
        assert_eq!(c.chief_of_staff.as_deref(), Some("adai"));

        // 再写回去：文件里不再有 [sections]
        s.write(&c).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(
            !text.contains("[sections]"),
            "写回之后 [sections] 没了：{text}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 坏文件不报错_退回空组织_但文件本身不被覆盖() {
        let (dir, f) = tmp_root();
        let s = FsOrgStore::new(&f);
        std::fs::write(&f, "这不是合法的 toml [[[").unwrap();

        let c = s.read().unwrap();
        assert!(c.is_empty(), "解析失败 ⇒ 空组织（agent 要能起来）");

        // ⚠️ 读不该有副作用 —— 文件还在（用户可能想修它）
        assert!(f.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 原子写不留_tmp_垃圾() {
        let (dir, f) = tmp_root();
        let s = FsOrgStore::new(&f);
        s.write(&OrgChart::default()).unwrap();

        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("tmp"))
            .collect();
        assert!(leftovers.is_empty(), "不该留 .tmp：{leftovers:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 空组织写出来再读还是空() {
        let (dir, f) = tmp_root();
        let s = FsOrgStore::new(&f);
        s.write(&OrgChart::default()).unwrap();
        assert!(s.read().unwrap().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}
