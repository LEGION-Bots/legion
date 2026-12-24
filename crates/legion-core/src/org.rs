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
//! ```
//!
//! ## ⚠️ 2026-12-24：`[sections]` 退役了（#1746 部门白板）
//!
//! 原来这里还有一张 `[sections]`（部门 → 成员）。它**搬进了 `legion.db`**
//! （`board_section` / `board_section_member`，见 [`crate::board`]）——
//! 名字当 key、没有 id 的那一套会一改名就让帖子全成孤儿。
//! 现在 `org.toml` **只留 `chief_of_staff`**。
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

/// 一张**分工图** —— 目前只有一样东西：谁是总管。
///
/// ⚠️ 2026-12-24：原来的 `sections`（部门 → 成员）**退役**了（#1746）。
/// 部门进了 `legion.db`（[`crate::board`]），`org.toml` 只留 `chief_of_staff`。
/// 为什么搬：名字当 key、没有 id，帖子只能存名字 ⇒ 一改名全表孤儿；
/// 而且 `org.toml` 是用户可手改的文件，SQLite 管不到它。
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
}

impl OrgChart {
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

    /// ⭐ **这个人没了** —— 如果是总管就顺手清空。
    ///
    /// ## ⚠️ 为什么清总管要跟着「人没了」这个事件
    ///
    /// 删 agent 的调用方（壳 / 将来的 CLI）很容易忘了清总管，
    /// 结果 `org.toml` 里留一个指向死人的 `chief_of_staff` —— 读回来是
    /// [`ChiefLookup::Stale`]，而那时**已经没有任何人负责收尾了**。
    ///
    /// （部门成员不在这里 —— 部门已经搬进 DB，见 [`crate::board`]。）
    ///
    /// ## 返回值
    ///
    /// 是否**顺手清掉了总管** —— 壳拿它写 log（「删的这个人是总管，总管位已空」）。
    pub fn forget_agent(&mut self, agent_id: &str) -> bool {
        if self.chief_of_staff.as_deref() == Some(agent_id) {
            self.chief_of_staff = None;
            return true;
        }
        false
    }

    /// 整个组织是不是空的（没有总管）。
    ///
    /// ⚠️ 空组织是**正常状态**（刚装的 legion、单 agent），不是错误。
    pub fn is_empty(&self) -> bool {
        self.chief_of_staff.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart() -> OrgChart {
        OrgChart {
            chief_of_staff: Some("adai".into()),
        }
    }

    #[test]
    fn 默认没有总管() {
        let c = OrgChart::default();
        assert!(c.chief_of_staff.is_none());
        assert!(c.is_empty());
    }

    #[test]
    fn 有总管就不是空组织() {
        let c = chart();
        assert!(!c.is_empty());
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
    }
}
