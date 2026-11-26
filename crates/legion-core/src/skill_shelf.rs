//! skill 架子的**唯一真相源** —— 「有哪些根、按什么顺序、归谁维护」。
//!
//! ## ⚠️ 这个模块存在的原因：同一个 Vec 曾经被拼过四遍
//!
//! 加生态架（#4）那次，`vec![SkillRoot::primary(..)]` + `push(ecosystem)` 这个动作
//! 散落在四个地方：
//!
//! | 地方 | 消费者 |
//! |---|---|
//! | `legion-ides::assembly::install_sensing` | 感知块（prompt 里那份清单） |
//! | `legion-webui::skill_cmds::list_skills` | `/` 补全面板 |
//! | `legion-core::examples::skill_listing` | 探针 |
//! | `legion-core::examples::skill_visibility_probe` | 探针 |
//!
//! 每处都写对了一次，所以当时没出事。但**「加第三个根」这个动作在那套形状下
//! 要改四处**，而漏掉任何一处的后果是静默的：
//!
//! - 漏 `install_sensing` ⇒ agent 不知道自己有这本书（HUD 看起来完全正常）
//! - 漏 `list_skills`  ⇒ 面板里搜不到，用户以为没装
//!
//! `skill_cmds` 的注释当时写了一句「两边本数对不上就是 bug」—— 那是补的**话**，
//! 不是**结构**。注释拦不住下一次加根。
//!
//! ⇒ 现在只有 [`SkillShelf`] 知道「有哪些根」。消费者只问它。
//!
//! ## ⚠️ 三个根各是什么，以及为什么 `Option` 而不是 `Vec`
//!
//! | 根 | 谁铺的 | 不存在时 |
//! |---|---|---|
//! | 主根 `~/.legion/skills` | 用户自己 / agent 自己装 | **漏装**，要 warn |
//! | 内置 `resource_dir()/skills` | 随安装包附赠 | 正常（源码路径没有 resources） |
//! | 生态 `~/.agents/skills` | `npx skills -g` 装的别家工具 | 正常（没装 npx 是常态） |
//!
//! 三个槽分开存而不是合成 `Vec`：「装了但为空」和「根本没这个根」在渲染上
//! 一样（都不出那一段），但在**日志**上不一样 —— 只有主根该 warn。

use crate::sensing::{FsSkillSource, SkillRoot};
use crate::skill_catalog::{catalog_of, SkillCatalog};
use std::path::{Path, PathBuf};

/// 内置根的标签（渲染成 `skills builtin（…）`）。
pub const BUILTIN_LABEL: &str = "builtin";

/// 生态根的标签（渲染成 `skills ecosystem（…）`）。
pub const ECOSYSTEM_LABEL: &str = "ecosystem";

/// 一组 skill 根 —— **装配它的地方只有一处**（壳里），其他所有消费者
/// （感知块、`/` 面板、探针）都从这里取。
///
/// ## ⚠️ 顺序即渲染顺序
///
/// [`Self::roots`] 的返回顺序 = 感知块里各段的出现顺序。现在的顺序是：
///
/// ```text
/// 主根（用户自己装的） → 内置（随包附赠） → 生态（npx 装的）
/// ```
///
/// 按「谁维护」排：用户的东西在最前，随包说明书次之，外部工具的垫后。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillShelf {
    primary: Option<PathBuf>,
    builtin: Option<PathBuf>,
    ecosystem: Option<PathBuf>,
}

impl SkillShelf {
    /// 一个根都没有 —— **测试路径**的默认值。
    ///
    /// ⚠️ 跟「三个根都在但都是空目录」不是一回事：这个会让
    /// `install_sensing` 发 warn（认为漏装），照实表达「没人给我配」。
    pub fn empty() -> Self {
        Self::default()
    }

    /// 主根（`~/.legion/skills`）。
    pub fn new(primary: impl Into<PathBuf>) -> Self {
        Self {
            primary: Some(primary.into()),
            ..Self::default()
        }
    }

    /// 加上内置根（随安装包附赠的那批）。
    ///
    /// ⚠️ 传进来的目录**不存在也不报错** —— 源码路径（`cargo run` 之外的
    /// `cargo test`、CLI）根本没有 resources 目录，那是正常状态不是故障。
    /// 扫空目录的代价只有一次 `read_dir` 失败，表现为「那段不出现」。
    pub fn with_builtin(mut self, root: impl Into<PathBuf>) -> Self {
        self.builtin = Some(root.into());
        self
    }

    /// 加上生态根（`~/.agents/skills`）。
    pub fn with_ecosystem(mut self, root: impl Into<PathBuf>) -> Self {
        self.ecosystem = Some(root.into());
        self
    }

    /// 主根 + 自动发现生态根 —— 生产路径的常用形状。
    ///
    /// 生态根走 [`crate::paths::agents_skills_root`]：取不到家目录时它是 `None`，
    /// 这里就**不加**那个槽（不回落到相对路径，理由见那个函数）。
    ///
    /// ⚠️ 内置根**不在这里**：只有壳知道 `resource_dir()` 在哪，
    /// core 不许 import tauri。壳加完再递进来。
    pub fn from_home(primary: impl Into<PathBuf>) -> Self {
        let mut shelf = Self::new(primary);
        if let Some(eco) = crate::paths::agents_skills_root() {
            shelf = shelf.with_ecosystem(eco);
        }
        shelf
    }

    pub fn primary(&self) -> Option<&Path> {
        self.primary.as_deref()
    }

    pub fn builtin(&self) -> Option<&Path> {
        self.builtin.as_deref()
    }

    pub fn ecosystem(&self) -> Option<&Path> {
        self.ecosystem.as_deref()
    }

    /// 主根配了没有 —— `install_sensing` 的 warn 判据。
    pub fn has_primary(&self) -> bool {
        self.primary.is_some()
    }

    /// 展开成扫描器要的形状。**顺序即渲染顺序**（见类型文档）。
    pub fn roots(&self) -> Vec<SkillRoot> {
        let mut out = Vec::new();
        if let Some(p) = &self.primary {
            out.push(SkillRoot::primary(p.clone()));
        }
        if let Some(p) = &self.builtin {
            out.push(SkillRoot::builtin(p.clone()));
        }
        if let Some(p) = &self.ecosystem {
            out.push(SkillRoot::ecosystem(p.clone()));
        }
        out
    }

    /// 给感知块用的扫描器。
    pub fn source(&self) -> FsSkillSource {
        FsSkillSource::shelf(self.roots())
    }

    /// 给 `/` 补全面板用的清单（带每本的绝对路径）。
    pub fn catalog(&self) -> SkillCatalog {
        catalog_of(self.roots())
    }

    /// 主根的显示串 —— 渲染空组时的兜底标题用（`SkillSensor::new` 第二参）。
    ///
    /// ⚠️ 没有主根时返回**空串**，不是 `.` 或别的占位：渲染层拿到空串会
    /// 回落到它自己那套提示，编一个假路径反而让人去不存在的目录里找。
    pub fn primary_hint(&self) -> String {
        self.primary
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 空架子 ⇒ 一个根都不产生。
    ///
    /// ⚠️ 这条守的是「测试路径别去扫开发机上真实的 44 本」—— 返回空 Vec
    /// 就该是空 Vec，不能因为 `primary` 是 `None` 就去别处兜一个根回来。
    #[test]
    fn empty_shelf_yields_no_roots() {
        let shelf = SkillShelf::empty();
        assert!(shelf.roots().is_empty(), "空架子必须一个根都不给");
        assert!(!shelf.has_primary(), "空架子不该说自己有主根");
    }

    /// 三个根都配了 ⇒ 顺序是 主 / 内置 / 生态，且标签各就各位。
    ///
    /// ⚠️ 断言的是**整个序列**，不只是「三个都在」：顺序就是感知块各段的
    /// 出现顺序，`assert_eq!(roots.len(), 3)` 那种写法漏掉顺序也照样绿。
    #[test]
    fn roots_order_is_primary_builtin_ecosystem() {
        let shelf = SkillShelf::new("/a")
            .with_builtin("/b")
            .with_ecosystem("/c");
        let roots = shelf.roots();

        let got: Vec<(String, String)> = roots
            .iter()
            .map(|r| (r.label.clone(), r.path.display().to_string()))
            .collect();
        assert_eq!(
            got,
            vec![
                (String::new(), "/a".to_string()),
                (BUILTIN_LABEL.to_string(), "/b".to_string()),
                (ECOSYSTEM_LABEL.to_string(), "/c".to_string()),
            ],
            "根的顺序/标签都不对 —— 顺序即渲染顺序"
        );
    }

    /// 只配主根 ⇒ 只有一个根，且它无标签（渲染成 `skills（…）`）。
    #[test]
    fn primary_only_has_no_label() {
        let roots = SkillShelf::new("/a").roots();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].label, "", "主根的标签必须是空串");
    }

    /// 内置根独立存在（没有主根）也是合法的 —— 探针会这么用。
    #[test]
    fn builtin_without_primary_is_allowed() {
        let shelf = SkillShelf::empty().with_builtin("/b");
        assert_eq!(shelf.roots().len(), 1);
        assert!(!shelf.has_primary(), "只有内置根不算有主根");
        assert_eq!(shelf.roots()[0].label, BUILTIN_LABEL);
    }

    /// `primary_hint` 在主根缺失时是**空串**，不是编一个占位。
    #[test]
    fn primary_hint_is_empty_without_primary() {
        assert_eq!(SkillShelf::empty().primary_hint(), "");
        assert_eq!(
            SkillShelf::new("/a").primary_hint(),
            Path::new("/a").display().to_string()
        );
    }

    /// ⭐⭐ **闸门**：随安装包附赠那一批 skill 必须真能扫出来、且 frontmatter 能解析。
    ///
    /// ## ⚠️ 守的是三件静默失败的事
    ///
    /// | 坏法 | 症状 |
    /// |---|---|
    /// | `crates/legion-webui/skills/` 被 .gitignore / vite 吃掉 | 打包后**零本** |
    /// | 某本 frontmatter 写坏（裸换行缩进 / 全角冒号 / 键缩进）| 那一本 description 空，只剩名字 |
    /// | 目录被删空 | 同上，但一本都没有 |
    ///
    /// ## ⚠️ 这里**测不到**的
    ///
    /// `tauri.conf.json` 的 `resources` 映射写错（那么 `resource_dir()/skills`
    /// 不存在，`main.rs` 里 `.filter(is_dir)` 会静默跳过内置根）—— 那要真跑一次
    /// `tauri build` 才看得到。这条只守「仓库里那份是对的」。
    #[test]
    fn bundled_skills_dir_has_parseable_books() {
        use crate::sensing::SkillSource;

        // crates/legion-core → ../legion-webui/skills
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../legion-webui/skills");
        assert!(
            dir.is_dir(),
            "随包 skill 目录不存在：{} —— .gitignore / vite 把它吃了？",
            dir.display()
        );

        let scanned = FsSkillSource::new(&dir).scan();
        assert!(
            !scanned.is_empty(),
            "{} 里一本 skill 都扫不到（要么目录空了，要么都缺 SKILL.md）",
            dir.display()
        );

        for e in &scanned {
            assert!(
                !e.summary.is_empty(),
                "随包 skill `{}` 的 description 没解析出来 —— frontmatter 写坏了？\
                 （裸换行缩进 / 全角冒号 / 键被缩进都不报错，只是置空）",
                e.name
            );
        }
    }

    /// 面板侧和感知侧必须**看到同一批根**。
    ///
    /// ⚠️ 这条是这个模块存在的理由本身：`catalog()` 和 `source()` 都从
    /// [`SkillShelf::roots`] 派生，所以它们不可能漂移。断言直接用真目录跑，
    /// 两边的本数/名字必须逐字相同。
    #[test]
    fn catalog_and_source_agree_on_real_dirs() {
        let tmp = std::env::temp_dir().join(format!(
            "legion-shelf-agree-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let primary = tmp.join("primary");
        let builtin = tmp.join("builtin");
        for (dir, name) in [(&primary, "from-user"), (&builtin, "from-installer")] {
            let skill = dir.join(name);
            std::fs::create_dir_all(&skill).unwrap();
            std::fs::write(
                skill.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: 测试用\n---\n\n正文\n"),
            )
            .unwrap();
        }

        let shelf = SkillShelf::new(&primary).with_builtin(&builtin);

        let catalog_names: Vec<String> = shelf
            .catalog()
            .skills
            .iter()
            .map(|s| s.name.clone())
            .collect();
        assert_eq!(
            catalog_names,
            vec!["from-installer".to_string(), "from-user".to_string()],
            "面板侧没扫到两个根"
        );

        use crate::sensing::{Sensor, SkillSensor};
        use std::sync::Arc;
        let sensor = SkillSensor::new(Arc::new(shelf.source()), shelf.primary_hint());
        let groups = sensor.read();
        // 两段：主根一段、内置一段（都非空）。
        assert_eq!(
            groups.len(),
            2,
            "感知块侧的分组数与面板侧不一致 —— 两边没走同一个 shelf？实际：{groups:?}"
        );

        std::fs::remove_dir_all(&tmp).ok();
    }
}
