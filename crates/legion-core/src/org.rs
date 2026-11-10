//! **组织关系** —— 一张「分工图」，**不是人的属性**。
//!
//! ## 为什么单独一个文件、单独一个存储（煊 2026-11-10）
//!
//! > 关系其实应该独自配置。**profile 代表的是这个人本身。
//! > 组织关系是定义组织和那些人在组织里。**
//!
//! > 我们的 org 组织管理其实很轻量的。就是一个 map 而已
//! > `sections = [members]`，好像就没啥了。
//!
//! ⇒ 这就是本模块的全部内容：
//!
//! ```text
//! ~/.legion/org.toml
//!   chief_of_staff = "adai"        ← 谁是总管（全局唯一）
//!
//!   [sections]                     ← 部门 → 成员（一个 agent 只能在一个部门）
//!   开发 = ["adai", "er"]
//!   QA   = ["xiaoyue"]
//! ```
//!
//! ## ⭐ 为什么**不**放在 `legion.toml`
//!
//! | 放哪 | 装什么 | 判据 |
//! |---|---|---|
//! | `profiles/<id>/legion.toml` | 昵称 / 个性 | **这个人本身** |
//! | `~/.legion/org.toml` | 部门 / 总管 | **关系** |
//!
//! 而且有个结构上的理由：**「总管全局唯一」是一条跨人的约束**。
//! 如果写成每个 `legion.toml` 里一个 `chief_of_staff = true`，
//! 那么「两个房间都写 true」在磁盘上是**合法的**，只能靠代码去维持一致性
//! （遍历全部目录清理 ⇒ 跨文件、不在同一事务、中途失败会出现两个总管或零个）。
//! 放进一个文件，**「只有一个」在结构上就不可能违反**。
//!
//! ## ⚠️ 刻意**没有**的东西（都是「过度设计」的候选）
//!
//! | 没有 | 为什么 |
//! |---|---|
//! | `managed_sections`（总管管多个部门） | 煊：「一个 agent 只能在一个部门」。多维身份是伪需求 |
//! | `reports_to`（汇报给谁） | 煊：「汇报 to 这个确实没卵用。因为传呼中心依托邮箱机制 + todo，汇报给谁是天然的」—— **邮件本身就是汇报关系的载体**，谁发件谁收件谁被 @ 都在消息里，比在配置里抄一份更真实（抄了还会过期） |
//! | `role`（角色枚举） | 煊：「role 大概不需要。agent 是什么职位，由 profile `legion.toml` 里面的人格标签、昵称决定」 |
//!
//! ⇒ **扁平化的合租房**：一群人住一栋楼，各自有房间（profile），公共区是合租的。
//! 部门是墙上贴的标签，**不构成层级**。

use std::collections::BTreeMap;

/// 一张**分工图** —— 谁在哪个部门、谁是总管。
///
/// ## ⚠️ 为什么 `sections` 用 `BTreeMap` 而不是 `HashMap`
///
/// 同 `sensing` 那条：**顺序必须稳定**。这张图会被渲染进 agent 的 HUD，
/// 而 prompt caching 是**前缀匹配** —— 每次遍历顺序不同会让整块感知每轮都变，
/// 那**比不注入还糟**。`BTreeMap` 按 key 排序，天然稳定。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrgChart {
    /// 总管的 agent id —— `None` = **没有总管**（默认状态）。
    ///
    /// ⚠️ 我们**不自动指定**总管。单 agent 的楼里没有「管理」这回事，
    /// 硬塞一个总管等于给 agent 一个它不需要的身份。
    pub chief_of_staff: Option<String>,

    /// 部门 → 成员 id 列表。
    ///
    /// ⚠️ **成员列表的顺序由调用方保证（按 id 排序）**，见 [`Self::section_of`]
    /// 和 `OrgStore` 的写入路径。
    pub sections: BTreeMap<String, Vec<String>>,
}

impl OrgChart {
    /// 这个 agent 在哪个部门（**反向查找**）。
    ///
    /// ## ⚠️ 一个 agent 只能在一个部门
    ///
    /// 磁盘上的数据**可能**违反这条（手改 `org.toml`、或者写了一半崩了）。
    /// 这时候取**第一个**（`BTreeMap` 按部门名排序 ⇒ 结果确定，不是随机的），
    /// 并**留痕**给上层。
    ///
    /// 不 panic、不报错 —— 读配置失败不该让 agent 起不来。
    /// 但**必须让调用方知道数据有问题**，否则就是静默吞掉。
    pub fn section_of(&self, agent_id: &str) -> Option<&str> {
        let mut found: Option<&str> = None;
        for (name, members) in &self.sections {
            if members.iter().any(|m| m == agent_id) {
                if found.is_some() {
                    // ⚠️ 违反「一个 agent 只能在一个部门」⇒ 留痕，取第一个
                    tracing::warn!(
                        target: "legion::org",
                        agent = %agent_id,
                        "这个 agent 出现在多个部门里 —— 数据违反「一人一部」约定，取按名字排序的第一个"
                    );
                } else {
                    found = Some(name.as_str());
                }
            }
        }
        found
    }

    /// 这个 agent 是不是总管。
    pub fn is_chief_of_staff(&self, agent_id: &str) -> bool {
        self.chief_of_staff.as_deref() == Some(agent_id)
    }

    /// 整个组织是不是空的（没有任何部门、也没有总管）。
    ///
    /// ⚠️ 空组织是**正常状态**（刚装的 legion、单 agent），不是错误。
    pub fn is_empty(&self) -> bool {
        self.chief_of_staff.is_none() && self.sections.is_empty()
    }

    /// 把某个 agent 从所有部门里摘掉（换部门 / 移除成员时用）。
    ///
    /// ⚠️ 这是**保证「一人一部」的唯一入口** —— 先摘干净再插新的，
    /// 就不会出现「同时属于两个部门」。
    pub fn remove_member(&mut self, agent_id: &str) {
        for members in self.sections.values_mut() {
            members.retain(|m| m != agent_id);
        }
        // 摘空了的部门保留还是删掉？
        // ⚠️ **保留** —— 空的部门也是组织的一部分（「我们有个 QA 组，现在没人」），
        // 删掉会让用户辛苦建的部门莫名消失。
    }

    /// 把某个 agent 放进指定部门（**会先把它从别的部门摘掉**）。
    pub fn put_member(&mut self, section: &str, agent_id: &str) {
        self.remove_member(agent_id);
        let members = self.sections.entry(section.to_string()).or_default();
        members.push(agent_id.to_string());
        // ⚠️ 成员按 id 排序 —— 保证渲染顺序稳定（prompt cache）
        members.sort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart() -> OrgChart {
        let mut c = OrgChart::default();
        c.put_member("开发", "adai");
        c.put_member("开发", "er");
        c.put_member("QA", "xiaoyue");
        c.chief_of_staff = Some("adai".into());
        c
    }

    #[test]
    fn section_of_能反查到部门() {
        let c = chart();
        assert_eq!(c.section_of("adai"), Some("开发"));
        assert_eq!(c.section_of("xiaoyue"), Some("QA"));
        assert_eq!(c.section_of("不存在"), None);
    }

    #[test]
    fn is_chief_of_staff_只对那一个人为真() {
        let c = chart();
        assert!(c.is_chief_of_staff("adai"));
        assert!(!c.is_chief_of_staff("er"));
    }

    #[test]
    fn 默认没有总管() {
        let c = OrgChart::default();
        assert!(c.chief_of_staff.is_none());
        assert!(c.is_empty());
    }

    #[test]
    fn put_member_会把_agent_从原部门摘掉_保证一人一部() {
        let mut c = chart();
        assert_eq!(c.section_of("adai"), Some("开发"));
        c.put_member("QA", "adai");
        assert_eq!(c.section_of("adai"), Some("QA"), "换部门后只在新部门");
        // 原部门里不该还有它
        assert!(!c.sections["开发"].contains(&"adai".to_string()));
    }

    #[test]
    fn put_member_成员按_id_排序_渲染顺序稳定() {
        let mut c = OrgChart::default();
        c.put_member("开发", "zzz");
        c.put_member("开发", "aaa");
        c.put_member("开发", "mmm");
        assert_eq!(c.sections["开发"], vec!["aaa", "mmm", "zzz"]);
    }

    #[test]
    fn remove_member_摘空部门_但部门本身保留() {
        let mut c = chart();
        c.remove_member("xiaoyue");
        assert!(c.sections.contains_key("QA"), "空部门要留着（用户建的）");
        assert!(c.sections["QA"].is_empty());
    }

    #[test]
    fn 一人出现在两个部门时取排序第一个_不_panic() {
        // 磁盘上的脏数据（手改 org.toml）
        let mut c = OrgChart::default();
        c.sections.insert("B部门".into(), vec!["adai".into()]);
        c.sections.insert("A部门".into(), vec!["adai".into()]);
        // BTreeMap 按 key 排 ⇒ A部门 在前 ⇒ 取它（结果确定，不是随机的）
        assert_eq!(c.section_of("adai"), Some("A部门"));
    }

    #[test]
    fn sections_遍历顺序稳定_btree_map_按名字排() {
        let mut c = OrgChart::default();
        c.put_member("Z", "z1");
        c.put_member("A", "a1");
        c.put_member("M", "m1");
        let names: Vec<&String> = c.sections.keys().collect();
        assert_eq!(names, vec!["A", "M", "Z"]);
    }
}
