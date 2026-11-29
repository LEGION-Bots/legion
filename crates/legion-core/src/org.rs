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

/// 「谁是总管」的查询结果 —— **三态，不是一个 `Option<String>`**（#1102）。
///
/// ## ⚠️ 为什么不能只是一个 `Option`
///
/// `org.toml` 是**用户可以手改的文件**，完全可能写着：
///
/// ```toml
/// chief_of_staff = "已经删掉的agent"
/// ```
///
/// 一个裸 `Option<String>` 会把「配了个死人」和「根本没配」压成同一个 `None`，
/// 而这两种在**消费侧**要做的事完全不同：
///
/// | 情况 | 语义 | 上层该怎么办 |
/// |---|---|---|
/// | [`ChiefLookup::Chief`] | 有总管，且这个人**确实在** | 正常用 |
/// | [`ChiefLookup::Vacant`] | 根本没有总管（刚装 / 单 agent / 文件不存在） | 静默回退 |
/// | [`ChiefLookup::Stale`] | 配了人，但**那个人已经不在了** | **冒泡 / 留痕**，别静默吞 |
///
/// ## ⚠️ 为什么这条区分是硬的（不是洁癖）
///
/// 判据出处 `ports.rs`：**「静默返回空会让『文件坏了』和『还没有组织』长得一模一样」**。
///
/// 具体后果：邮局 adapter 拿到一个死 id 去投递时，`deliver.rs` **不校验 profile 是否存在**
/// —— 结果是「发送成功 + 永远 queued + 没人被叫醒 + 两边日志都干净」，
/// 也就是 `sensing.rs` 那条注释里记过的**最静默的一种失败**。
///
/// ⇒ 把三态放进类型，让「没处理 Stale」变成**编译期就能发现**的事。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChiefLookup {
    /// 有效总管：配置里有，且这个人**确实在名单里**。
    Chief(String),

    /// 没有总管 —— **默认状态，不是错误**（刚装的 legion / 单 agent / `org.toml` 不存在）。
    Vacant,

    /// 配了人，但那个人**已经不在**了（删了 / 手改 toml 写了个不存在的 id）。
    ///
    /// ⚠️ 拿着它去投递 = 静默失败。要么留痕，要么先把 `org.toml` 修好。
    Stale(String),
}

impl ChiefLookup {
    /// 有效的总管 id（只有 [`Self::Chief`] 给 `Some`）。
    ///
    /// ⚠️ **`Stale` 返回 `None` 是有意的** —— 它不该被当成「有个总管叫这个名字」
    /// 传下去。要看那个死 id 用 [`Self::stale_id`]。
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Chief(id) => Some(id),
            Self::Vacant | Self::Stale(_) => None,
        }
    }

    /// 配了但那人不在了 ⇒ 拿得到那个死 id（用来提示「你设的总管不在了」）。
    pub fn stale_id(&self) -> Option<&str> {
        match self {
            Self::Stale(id) => Some(id),
            _ => None,
        }
    }

    /// 这个组织**是不是有一个能用的总管**。
    pub fn is_valid(&self) -> bool {
        matches!(self, Self::Chief(_))
    }
}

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
    /// ## ⚠️ 「不自动指定总管」这条判据 2026-11-27 被推翻了（#1102）
    ///
    /// 原文（煊 2026-11-10）：
    ///
    /// > 我们**不自动指定**总管。单 agent 的楼里没有「管理」这回事，
    /// > 硬塞一个总管等于给 agent 一个它不需要的身份。
    ///
    /// 那时候总管是个**装饰身份** —— 跟 #360 的 `group` / `role` 同一档，
    /// 「做完 = 能存能改能看，仅此而已」。
    ///
    /// 现在它有了**真实用途**：邮局 adapter 的默认收件人（煊 2026-11-27）。
    /// 判据从「没有收益的多余身份」变成「有消费方的必要配置」，所以：
    ///
    /// - **建第一个 agent 时自动成为总管**（组织没有总管 ⇒ 新 agent 顶上）
    /// - 删除总管时**顺手清空**（见 [`OrgChart::forget_agent`]），而不是留一个指向死人的 id
    ///
    /// ⚠️ 别读到旧判据就把自动指定删掉 —— 消费方在 `legion-mail` 那边。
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

    /// ⭐ **谁是总管** —— 唯一的查询入口，返回三态（#1102 / #1203）。
    ///
    /// | 输入 | 输出 | 谁用 |
    /// |---|---|---|
    /// | 不知道问谁 | [`ChiefLookup`] 三态 | 感知（遍历名单时给人打标记）、邮局（默认投给谁）、UI（默认打开谁） |
    ///
    /// ## ⚠️ 为什么**没有** `is_chief_of_staff(id) -> bool` 了（2026-11-29 / #1203）
    ///
    /// 那个 getter 的名字说「是不是总管」，实现却是拿配置裸比较
    /// （`chief_of_staff == Some(id)`）—— 它回答的是**「配置里写的是不是你」**。
    /// 拿一个已经不存在的 id 去问，它会答 `true`。
    ///
    /// 它没造成过事故（因为唯一的调用方传的 id 来自名册，两条路恰好同结果），
    /// 但那是一个**随时会出错的接口**：下一个人从配置 / 界面 / 邮局路由拿个 id
    /// 进来，它就撒谎。⇒ 删掉它，只留三态，**那个错法无处发生**。
    ///
    /// 代价：问「这个人是不是总管」要写成
    /// `matches!(resolve_chief(is_known), ChiefLookup::Chief(id) if id == 他)`。
    /// 代价是真的，但比一个会说谎的 getter 便宜。
    ///
    /// ## ⚠️ `is_known` 为什么是闭包而不是这里去查盘
    ///
    /// 这个函数在 `legion-core::org` —— 一个**纯领域模块**，它不知道 profile 存在哪、
    /// 也不知道怎么扫目录。让调用方把「这个人还在不在」递进来，好处：
    ///
    /// - 纯函数，单测不用碰文件系统
    /// - 没有第二份「profiles 在哪」的实现（那种重复必然会跟 `Roots::detect()` 走岔）
    ///
    /// ⚠️ 闭包必须是**严格判定**（`agents.iter().any(|a| a.id == id)`），
    /// 不能用「名字前缀能对上」之类的宽容匹配 —— 那会把别人的名字当成本人。
    pub fn resolve_chief(&self, is_known: impl Fn(&str) -> bool) -> ChiefLookup {
        match self.chief_of_staff.as_deref() {
            None => ChiefLookup::Vacant,
            Some(id) if is_known(id) => ChiefLookup::Chief(id.to_string()),
            Some(id) => ChiefLookup::Stale(id.to_string()),
        }
    }

    /// ⭐ **设 / 清总管** —— 写入侧的**唯一入口**，校验也在这里。
    ///
    /// ## ⚠️ 为什么「这个人必须存在」写在 core 而不是壳里
    ///
    /// 同 `create_agent` 那条判据（`main.rs`）：**校验规则的单一事实源在领域层**。
    /// 壳里写一遍、前端再写一遍、将来 CLI 再写一遍 ⇒ 三份规则慢慢漂移。
    ///
    /// ## 参差
    ///
    /// - `new_chief = Some(id)` ⇒ 设成这个人；**id 不在名单里就报错，不写**
    /// - `new_chief = None` ⇒ 清空（回到 [`ChiefLookup::Vacant`]）
    ///
    /// ⚠️ 校验失败时**不改动任何字段**（先检后写），不能出现「报错了但已经写脏了一半」。
    pub fn set_chief(
        &mut self,
        new_chief: Option<&str>,
        is_known: impl Fn(&str) -> bool,
    ) -> Result<(), crate::ProfileError> {
        if let Some(id) = new_chief {
            if !is_known(id) {
                // ⚠️ 不做「宽容回落」：把脏 id 写进 org.toml 就等于把一个
                //    静默失败埋进磁盘（读回来是 Stale，投递时没人接）。
                return Err(crate::ProfileError::NotFound(id.to_string()));
            }
        }
        self.chief_of_staff = new_chief.map(|s| s.to_string());
        Ok(())
    }

    /// ⭐ **这个人没了** —— 从所有部门里摘掉，**如果是总管就顺手清空**。
    ///
    /// ## ⚠️ 为什么这两件事要在一个方法里
    ///
    /// 删 agent 的调用方（壳 / 将来的 CLI）很容易只记得摘部门、忘了清总管，
    /// 结果 `org.toml` 里留一个指向死人的 `chief_of_staff` —— 读回来是
    /// [`ChiefLookup::Stale`]，而那时**已经没有任何人负责收尾了**。
    ///
    /// ⇒ 把「人没了」当成一个**事件**处理，而不是让调用方记得调两个方法。
    ///
    /// ## 返回值
    ///
    /// 是否**顺手清掉了总管** —— 壳拿它写 log（「删的这个人是总管，总管位已空」）。
    pub fn forget_agent(&mut self, agent_id: &str) -> bool {
        self.remove_member(agent_id);

        if self.chief_of_staff.as_deref() == Some(agent_id) {
            self.chief_of_staff = None;
            return true;
        }
        false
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

    // ===== #1102：总管的真相源 getter =====

    /// 名单里只有这几个人
    fn known(id: &str) -> bool {
        ["adai", "er", "xiaoyue"].contains(&id)
    }

    #[test]
    fn resolve_chief_有总管且在名单里_就是总管() {
        let c = chart();
        assert_eq!(
            c.resolve_chief(known),
            ChiefLookup::Chief("adai".into()),
            "配置里是 adai 且他确实在 ⇒ Chief"
        );
        assert_eq!(c.resolve_chief(known).id(), Some("adai"));
        assert!(c.resolve_chief(known).is_valid());
    }

    #[test]
    fn resolve_chief_根本没设_是空位() {
        let c = OrgChart::default();
        assert_eq!(
            c.resolve_chief(known),
            ChiefLookup::Vacant,
            "没设总管 = 默认状态，不是错误"
        );
        assert_eq!(c.resolve_chief(known).id(), None);
        assert!(!c.resolve_chief(known).is_valid());
    }

    #[test]
    fn resolve_chief_配了个死人_是陈旧_不是空位() {
        // ⚠️ 这是本 issue 存在的理由：手改 toml / 删了人之后留下的脏配置
        let mut c = chart();
        c.chief_of_staff = Some("已经删掉的".into());

        assert_eq!(
            c.resolve_chief(known),
            ChiefLookup::Stale("已经删掉的".into()),
            "⚠️ 不能压成 Vacant —— 那样就和「根本没配」长得一样了"
        );
        assert_eq!(c.resolve_chief(known).stale_id(), Some("已经删掉的"));
    }

    #[test]
    fn stale_不给_id_免得被当成有效总管传下去() {
        let stale = ChiefLookup::Stale("死人".into());
        assert_eq!(
            stale.id(),
            None,
            "⚠️ Stale 的 id() 必须返回 None —— 拿它去投递就是静默失败"
        );
        assert!(!stale.is_valid());
        // 想看那个死 id 走另一个口
        assert_eq!(stale.stale_id(), Some("死人"));
    }

    #[test]
    fn set_chief_拒绝不存在的_id_且不改动任何字段() {
        let mut c = chart();
        let before = c.clone();

        let r = c.set_chief(Some("查无此人"), known);

        assert!(r.is_err(), "⚠️ 脏 id 绝不能写进 org.toml");
        assert_eq!(c, before, "报错了就不能已经把字段改了一半");
    }

    #[test]
    fn set_chief_成功设置() {
        let mut c = chart();
        c.set_chief(Some("er"), known).expect("er 在名单里");
        assert_eq!(c.resolve_chief(known).id(), Some("er"));
        assert!(
            !matches!(c.resolve_chief(known), ChiefLookup::Chief(id) if id == "adai"),
            "旧总管得下台（全局唯一）"
        );
        assert_eq!(c.chief_of_staff.as_deref(), Some("er"), "落盘的只有一个人");
    }

    #[test]
    fn set_chief_传_none_就是清空() {
        let mut c = chart();
        c.set_chief(None, known).expect("清空不需要校验");
        assert!(c.chief_of_staff.is_none());
        assert_eq!(c.resolve_chief(known), ChiefLookup::Vacant);
    }

    #[test]
    fn forget_agent_删的是总管_总管位就空出来() {
        let mut c = chart();
        assert_eq!(c.resolve_chief(known).id(), Some("adai"));

        let cleaned = c.forget_agent("adai");

        assert!(cleaned, "返回值告诉壳「顺手清掉了总管」");
        assert_eq!(
            c.resolve_chief(known),
            ChiefLookup::Vacant,
            "不能留一个指向死人的 id"
        );
        assert_eq!(c.section_of("adai"), None, "部门里也得摘掉");
    }

    #[test]
    fn forget_agent_删的是别人_总管不动() {
        let mut c = chart();
        let cleaned = c.forget_agent("er");

        assert!(!cleaned);
        assert_eq!(
            c.resolve_chief(known).id(),
            Some("adai"),
            "删同事不该把总管撸了"
        );
        assert_eq!(c.section_of("er"), None);
    }
}
