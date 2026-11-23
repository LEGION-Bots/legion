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

use crate::sensing::{sort_skills, FsSkillSource, ScannedSkill, SkillRoot};
use serde::Serialize;
use std::path::Path;

/// 清单里的一条 —— **给前端的形状**。
///
/// ⚠️ 跟 [`crate::sensing::SkillEntry`] 不是同一个类型：那个是感知块的形状
/// （只有 name + summary）。两个消费者、两种形状、**一份数据源**。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRow {
    /// 技能名 = **相对根的目录路径**（`daisyui/usage` 这种）。
    ///
    /// ⚠️ 不是 frontmatter 的 `name` —— 理由见 [`crate::sensing::SkillEntry::name`]：
    /// 标题里的 `read <根>/<名字>/SKILL.md` 必须对每一行成立。
    pub name: String,
    /// 首句。**空串 = 作者没写 description**（仍然列出 —— 见 `FsSkillSource`）。
    pub summary: String,
    /// `SKILL.md` 的**绝对路径**。选中后插进输入框的就是它。
    pub path: String,
}

/// 一个根的信息（给 UI 看「我去哪找」）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRootRow {
    /// 空串 = 主根（`~/.legion/skills`）。
    pub label: String,
    /// 绝对路径。
    pub path: String,
}

/// 清单本体。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillCatalog {
    /// 按 `name` 升序 —— **顺序稳定**（面板里同分项的顺序一抖，用户就按错回车）。
    ///
    /// ⚠️ 多个根的条目**合并后**统一排序（不是一组排完接下一组）：
    /// 面板是扁平列表，分组排序会让 `daisyui` 后面紧跟一堆 `d` 开头的
    /// `remotion-*`，搜索起来反而乱。
    pub skills: Vec<SkillRow>,
    /// 扫了哪几个根（按装根顺序：主根在前）。
    /// 一本都没有时**也返回** —— 用户能去那几个目录看一眼。
    pub roots: Vec<SkillRootRow>,
}

/// 扫**一个**根，拼成清单形状。（等价于 `catalog_of(vec![SkillRoot::primary(root)])`）
pub fn catalog_at(root: &Path) -> SkillCatalog {
    catalog_of(vec![SkillRoot::primary(root)])
}

/// 扫**多个**根（#4 生态架）。**不碰 tauri、可单测、能拿 example 跑真目录**。
///
/// ⚠️ 排序走 [`sort_skills`]，跟感知块**同一个函数** ——
/// 面板里第 3 项和 prompt 里第 3 项永远是同一本。
pub fn catalog_of(roots: Vec<SkillRoot>) -> SkillCatalog {
    let root_rows: Vec<SkillRootRow> = roots
        .iter()
        .map(|r| SkillRootRow {
            label: r.label.clone(),
            path: r.path.to_string_lossy().into_owned(),
        })
        .collect();

    let mut scanned: Vec<ScannedSkill> = FsSkillSource::shelf(roots).scan_entries();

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
        roots: root_rows,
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

    /// ⚠️ **名字 = 目录路径，frontmatter 的 `name` 不参与显示。**
    ///
    /// 这条钉的是 `read <根>/<名字>/SKILL.md` **对每一行都成立**。
    /// 旧行为（name 从 frontmatter 来）在两者不一致时会让那句话变成谎话。
    #[test]
    fn name_is_the_dir_path_not_the_frontmatter_name() {
        let d = root_of(&[("dir-on-disk", md("名字不一样", "说明"))]);
        let c = catalog_at(d.path());

        assert_eq!(c.skills.len(), 1);
        let row = &c.skills[0];
        assert_eq!(
            row.name, "dir-on-disk",
            "名字必须是目录路径 —— 否则标题里的 read 路径拼不出来"
        );
        assert!(
            Path::new(&row.path).is_file(),
            "path 必须指向真文件：{}",
            row.path
        );
        assert!(
            row.path.contains("dir-on-disk"),
            "路径跟名字必须同源：{}",
            row.path
        );
    }

    /// ⭐ 顺序按 `name` 升序 —— 面板里同分项的顺序不能抖。
    ///
    /// ## ⚠️⚠️ 为什么不能用**单根真目录**测（这条已经变过两次）
    ///
    /// 旧版靠「目录名与 frontmatter name 反向」绕开文件系统顺序：
    /// `a-dir` 里放 `zzz`、`z-dir` 里放 `aaa`。
    ///
    /// **#4 之后名字 = 目录路径**，那个绕法没了 —— 而 NTFS 的 `read_dir`
    /// 本来就按名字返回 ⇒ 「扫出来的顺序」和「排好序的顺序」一样，
    /// 删掉 `sort_skills` 照样绿（**恒等式**，量的是文件系统不是代码）。
    ///
    /// ⇒ 改用**两个根**：扫描顺序 = 根的配置顺序，排序顺序 = 名字升序，
    /// 两者故意相反（先扫的根里是 `zeta`，后扫的根里是 `alpha`）。
    #[test]
    fn merged_roots_are_sorted_by_name_not_by_root_order() {
        let first = root_of(&[("zeta", md("zeta", "z"))]);
        let second = root_of(&[("alpha", md("alpha", "a"))]);

        let c = catalog_of(vec![
            SkillRoot::primary(first.path()),
            SkillRoot::ecosystem(second.path()),
        ]);
        let names: Vec<&str> = c.skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["alpha", "zeta"],
            "必须按 name 升序，而不是按根的先后：{names:?}"
        );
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
        assert_eq!(c.roots.len(), 1);
        assert!(
            c.roots[0].path.ends_with("nope"),
            "根还是要给 —— 用户能去那个目录看一眼：{:?}",
            c.roots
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
        let a = root_of(&[("x", md("x", "说明"))]);
        let b = root_of(&[("y", md("y", "说明2"))]);
        let c = catalog_of(vec![
            SkillRoot::primary(a.path()),
            SkillRoot::ecosystem(b.path()),
        ]);
        let json = serde_json::to_string(&c).unwrap();

        // 单字段名都不该出现 snake_case 变体
        assert!(json.contains("\"skills\""), "{json}");
        assert!(json.contains("\"roots\""), "{json}");
        assert!(!json.contains("\"skill_row\""), "{json}");

        // ⚠️ 光看字符串不够 —— 前端写的是 `catalog.roots[i].label`，
        //    结构错了（比如变成 `[{path}]`）TS 契约会编译不过，但
        //    mock 能满足它 ⇒ 真 IPC 一跑就空。这里直接拿 JSON 结构钉。
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["roots"][0]["label"], "", "主根 label 是空串");
        assert_eq!(v["roots"][1]["label"], "ecosystem");
        assert_eq!(
            v["roots"][1]["path"].as_str().unwrap(),
            b.path().to_string_lossy(),
            "{json}"
        );
        assert!(v["skills"][0]["path"].is_string(), "{json}");
    }

    /// ⭐ 两个根：各自扫、合并后统一排序，名字是**相对各自根**的路径。
    ///
    /// 这条守的是「路径必须来自那本真正所在的根」—— 两边都用第一个根拼
    /// 也会得到一串看起来正常的路径，只是指向空气。
    #[test]
    fn two_roots_are_merged_with_per_root_paths() {
        let a = root_of(&[("legion-one", md("legion-one", "甲"))]);
        let b = root_of(&[("eco-two", md("eco-two", "乙"))]);
        let c = catalog_of(vec![
            SkillRoot::primary(a.path()),
            SkillRoot::ecosystem(b.path()),
        ]);

        let names: Vec<&str> = c.skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["eco-two", "legion-one"],
            "合并后统一升序：{names:?}"
        );

        assert!(
            c.skills[0].path.starts_with(&*b.path().to_string_lossy()),
            "eco-two 的路径得落在生态根下：{}",
            c.skills[0].path
        );
        assert!(
            c.skills[1].path.starts_with(&*a.path().to_string_lossy()),
            "legion-one 的路径得落在主根下：{}",
            c.skills[1].path
        );

        assert_eq!(c.roots.len(), 2);
        assert_eq!(c.roots[0].label, "", "主根不带标签");
        assert_eq!(c.roots[1].label, "ecosystem");
    }

    /// ⭐ 嵌套 skill：名字带 `/`，而路径**真实存在**。
    ///
    /// 这是 `daisyui/usage` 那个形状：frontmatter 写的是 `daisyui-usage`，
    /// 目录是 `daisyui/usage` —— 名字必须跟目录走，否则插进去的卡片指向空气。
    #[test]
    fn nested_skill_gets_a_slash_name_and_a_real_path() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("daisyui/usage")).unwrap();
        std::fs::write(d.path().join("daisyui/SKILL.md"), md("daisyui", "父")).unwrap();
        std::fs::write(
            d.path().join("daisyui/usage/SKILL.md"),
            md("daisyui-usage", "子"),
        )
        .unwrap();

        let c = catalog_at(d.path());
        let names: Vec<&str> = c.skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["daisyui", "daisyui/usage"], "{names:?}");
        for row in &c.skills {
            assert!(
                Path::new(&row.path).is_file(),
                "名字与路径必须同源：{} -> {}",
                row.name,
                row.path
            );
        }
    }
}
