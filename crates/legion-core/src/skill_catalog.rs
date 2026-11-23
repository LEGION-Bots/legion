//! `/` 技能补全面板的**清单形状**（#4 阶段 2）。
//!
//! 住在这里（而不是壳 `src-tauri`）的两个理由：
//!
//! 1. **壳归壳**（`AGENTS.md` §3）—— 壳里不许写业务逻辑。这里做的
//!    「扫、排序、把目录名拼成路径」三件事全是逻辑，壳只该是
//!    `Ok(catalog_at(&roots.skills()))` 一行。
//! 2. **能单测、能跑 example 探针** —— 住在 bin crate 里的代码
//!    `cargo test --example` 拿不到，也没法用真 43 本 skill 跑一遍。
//!
//! ## ⚠️ 数据源是**感知块那一份**
//!
//! 走 [`crate::sensing::FsSkillSource`] —— 跟 prompt 里那份 skill 清单**同一个实现**。
//! 前端不许自己 `read_dir`，这里也不许再写第二个扫描器：两份扫描器的典型下场是
//! 「面板里有、agent 那边没有」（或反过来），而**没有任何报错**。
//!
//! ## ⚠️ 为什么带 `path`（感知块的条目不带）
//!
//! | 消费者 | 要不要路径 |
//! |---|---|
//! | 感知块 | ❌ 根只在标题写一次（每行写一遍 = 每轮白付 ~2000 字符）|
//! | 补全面板 | ✅ **要** —— 选中后要插附件卡，前端拼不出来 |
//!
//! ⚠️ 路径用**目录名**拼，不是 `entry.name`：`name` 来自 frontmatter，
//! 缺省才回落目录名，两者**可以不一致**。用 `name` 拼出来的路径指向空气，
//! 而它看起来完全正常（卡片插进去、agent 去 `read` 时才算账）。

use crate::sensing::{sort_skills, FsSkillSource, ScannedSkill};
use serde::Serialize;
use std::path::Path;

/// 清单里的一条 —— **给前端的形状**。
///
/// ⚠️ 跟 [`crate::sensing::SkillEntry`] 不是同一个类型：那个是感知块的形状
/// （只有 name + summary）。两个消费者、两种形状、**一份数据源**。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRow {
    /// 技能名（= frontmatter 的 `name`，缺省回落目录名）。
    pub name: String,
    /// 首句。**空串 = 作者没写 description**（仍然列出 —— 见 `FsSkillSource`）。
    pub summary: String,
    /// `SKILL.md` 的**绝对路径**。选中后插进输入框的就是它。
    pub path: String,
}

/// 清单本体。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillCatalog {
    /// 按 `name` 升序 —— **顺序稳定**（面板里同分项的顺序一抖，用户就按错回车）。
    pub skills: Vec<SkillRow>,
    /// 技能根（绝对路径）。一本都没有时**也返回** —— 用户能去那个目录看一眼。
    pub root: String,
}

/// 扫一个根，拼成清单形状。**不碰 tauri、可单测、能拿 example 跑真目录**。
///
/// ⚠️ 排序走 [`sort_skills`]，跟感知块**同一个函数** ——
/// 面板里第 3 项和 prompt 里第 3 项永远是同一本。
pub fn catalog_at(root: &Path) -> SkillCatalog {
    let mut scanned: Vec<ScannedSkill> = FsSkillSource::new(root).scan_entries();

    // ⚠️ 排序必须在**成对的时候**做（在 `ScannedSkill` 上做）——
    // 先拆成两个 Vec 再各排一遍，路径就跟条目配不上了。
    sort_skills(&mut scanned);

    let skills: Vec<SkillRow> = scanned
        .into_iter()
        .map(|s| SkillRow {
            name: s.entry.name,
            summary: s.entry.summary,
            // ⚠️ **不是** `root.join(&entry.name)` —— 见模块注释。
            // `s.path` 是「我们刚刚真的读到内容的那个文件」，一定存在。
            path: s.path.to_string_lossy().into_owned(),
        })
        .collect();

    SkillCatalog {
        skills,
        root: root.to_string_lossy().into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一个 `SKILL.md` 的标准 frontmatter。
    fn md(name: &str, desc: &str) -> String {
        format!("---\nname: {name}\ndescription: {desc}\n---\n\n正文（不该出现在面板里）\n")
    }

    fn root_of(files: &[(&str, String)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (dir, body) in files {
            let p = d.path().join(dir);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("SKILL.md"), body).unwrap();
        }
        d
    }

    /// ⭐⭐ **主验收**：`path` 指向的是**真实存在的文件**。
    ///
    /// 这条是整个 IPC 存在的理由 —— 前端拿这个路径去插附件卡。
    /// 路径错了的表现是「卡片插进去了、看着正常、agent 去 read 时才算账」，
    /// 属于最难查的那种（用户会以为是自己打错了）。
    #[test]
    fn path_points_at_a_real_file() {
        let d = root_of(&[
            ("alpha", md("alpha", "干第一件事")),
            ("beta-skill", md("beta", "干第二件事")),
        ]);
        let c = catalog_at(d.path());

        assert_eq!(c.skills.len(), 2, "{:?}", c.skills);
        for row in &c.skills {
            let p = Path::new(&row.path);
            assert!(p.is_file(), "path 指向的文件不存在：{}", row.path);
            assert_eq!(
                p.file_name().unwrap().to_string_lossy(),
                "SKILL.md",
                "插进输入框的必须是 SKILL.md 本身，不是目录"
            );
        }
    }

    /// ⚠️ **名字 ≠ 目录名时，路径必须跟着目录走。**
    ///
    /// `name` 来自 frontmatter，缺省才回落目录名 —— 结构上两者可以不一致
    /// （43 本实测 0 本，但别依赖那个事实）。
    /// 这条钉的是：路径**不许**用 `entry.name` 拼。
    #[test]
    fn path_follows_dir_name_not_frontmatter_name() {
        let d = root_of(&[("dir-on-disk", md("名字不一样", "说明"))]);
        let c = catalog_at(d.path());

        assert_eq!(c.skills.len(), 1);
        let row = &c.skills[0];
        assert_eq!(row.name, "名字不一样", "面板显示的是 frontmatter 的 name");
        assert!(
            row.path.contains("dir-on-disk"),
            "路径必须用目录名拼 —— 实际：{}",
            row.path
        );
        assert!(
            Path::new(&row.path).is_file(),
            "用 name 拼的路径会指向空气：{}",
            row.path
        );
    }

    /// ⭐ 顺序按 `name` 升序 —— 面板里同分项的顺序不能抖。
    ///
    /// ⚠️⚠️ **目录名的首字母必须与 name 的顺序相反**（这条测试反转过一次）。
    ///
    /// 第一版铺的是 `zeta-dir`(zeta) / `mid-dir`(mid) / `alpha-dir`(alpha) ——
    /// 目录序与期望结果**同向**，而 NTFS 的 `read_dir` 恰好按名返回
    /// ⇒ 删掉 `sort_skills` 照样绿。那条测试量的是**文件系统**，不是代码（恒等式）。
    ///
    /// 现在 `a-dir` 里放 `zzz`、`z-dir` 里放 `aaa` —— 不排序就是反的。
    #[test]
    fn rows_are_sorted_by_name() {
        let d = root_of(&[
            ("a-dir", md("zzz", "z")),
            ("m-dir", md("mmm", "m")),
            ("z-dir", md("aaa", "a")),
        ]);
        let c = catalog_at(d.path());
        let names: Vec<&str> = c.skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["aaa", "mmm", "zzz"], "{:?}", names);
    }

    /// 空根 / 根不存在 ⇒ 空清单 + 根照给（**不是错误**）。
    ///
    /// ⚠️ 报错的话前端会显示成「坏了」；而「一本都没装」是新机器的**常态**。
    #[test]
    fn missing_root_is_an_empty_catalog_not_an_error() {
        let d = tempfile::tempdir().unwrap();
        let missing = d.path().join("nope");
        let c = catalog_at(&missing);
        assert!(c.skills.is_empty());
        assert!(
            c.root.ends_with("nope"),
            "根还是要给 —— 用户能去那个目录看一眼：{}",
            c.root
        );
    }

    /// 目录里放别的东西（没有 SKILL.md）⇒ 静默跳过，不拖垮别的。
    #[test]
    fn dir_without_skill_md_is_skipped() {
        let d = root_of(&[("good", md("good", "好的那本"))]);
        std::fs::create_dir_all(d.path().join("not-a-skill")).unwrap();
        std::fs::write(d.path().join("README.md"), "这是根目录的说明").unwrap();

        let c = catalog_at(d.path());
        assert_eq!(c.skills.len(), 1);
        assert_eq!(c.skills[0].name, "good");
    }

    /// ⚠️ **同一份数据源** —— 面板列出的本数必须等于感知块列出的本数。
    ///
    /// 这条守的是「两份扫描器」那个病。它们现在共用 `FsSkillSource`，
    /// 但将来谁改动一处忘了另一处（比如有人给面板加个自己的过滤）就会红。
    #[test]
    fn same_source_as_sensing() {
        use crate::sensing::{Sensor, SkillSensor};
        use std::sync::Arc;

        let d = root_of(&[
            ("a", md("a", "甲")),
            // 藏的这本：感知块不列，面板也**不该**列
            // （否则用户能选一本 agent 根本不知道的）
            (
                "hidden-one",
                "---\nname: hidden-one\ndescription: 藏起来的\nuser-invocable: false\n---\n"
                    .to_string(),
            ),
        ]);

        let c = catalog_at(d.path());
        let sensor = SkillSensor::new(Arc::new(FsSkillSource::new(d.path())), "根");
        let readings = sensor.read();

        assert_eq!(
            c.skills.len(),
            1,
            "藏起来的那本面板也不该有：{:?}",
            c.skills
        );
        assert_eq!(readings.len(), 1, "{readings:?}");
        assert!(
            readings[0].0.contains("1 本"),
            "感知块本数跟面板对不上：{readings:?}"
        );
    }

    /// 序列化给前端时是 **camelCase**（TS 契约那边是 camelCase）。
    #[test]
    fn serializes_as_camel_case() {
        let d = root_of(&[("x", md("x", "说明"))]);
        let json = serde_json::to_string(&catalog_at(d.path())).unwrap();
        assert!(json.contains("\"skills\""), "{json}");
        assert!(json.contains("\"root\""), "{json}");
        // 单字段名都不该出现 snake_case 变体
        assert!(!json.contains("\"skill_row\""), "{json}");
    }
}
