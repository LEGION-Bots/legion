//! 平台级 adapter 的**默认收件人** —— 「总管不存在」必须是一句话，不是一个空地址。
//!
//! ## 这一层解决的是什么
//!
//! 平台级 adapter（一个微信账号一个进程）收到一封信，**不知道该投给楼里哪个 agent**：
//! 账号是平台的，人是 legion 的，两者之间没有天然对应。
//!
//! 煊 2026-11-27 拍板的最小开局：
//!
//! > 默认投递给总管，总管不存在就直接回信「总管不存在」。就做这一个。
//!
//! 所以这一层只回答一个问题：**「总管是谁、他收不收得到」**。
//! 账号绑定 / `@` 路由 / 群转发都属于之后的事，不在本模块。
//!
//! ## 为什么在邮局，不在 adapter
//!
//! `poll_into` 的第三个参数 `inbox_owner` 注释写着「这是**用户的策略**，装配层决定」。
//! adapter 不认识 legion 的 agent，让它决定收件人等于把策略塞进消耗品里。
//!
//! 但「用户的策略」不等于「用户每次都得自己算一遍」。总管这件事有**唯一事实源**
//! （`org.toml`），把它翻译成地址这一步该由邮局提供实现，装配层调一行：
//!
//! ⚠️ 用 `text` 不是 `ignore`：这段是示意代码，不是测试。
//! 标 `ignore` 会让 rustdoc 收一个永远不跑的 doc-test，
//! `check-gate-coverage.py` 把它判成空壳闸门（永久豁免）。
//! ```text
//! let owner = chief_inbox_owner(&org, |id| agents.iter().any(|a| a.id == id))?;
//! poll_into(&db, &mut adapter, &owner)?;
//! ```
//!
//! ## ⚠️ 本模块把 `Vacant` 当错误 —— 这跟 `org.rs` 的档位不同，是有意的
//!
//! `ChiefLookup` 的文档写着 `Vacant` 是「**默认状态，不是错误**」，上层应「静默回退」。
//! 那条判据在**那个消费点**成立：UI 默认打开谁，没有总管就打开第一个，静默即可。
//!
//! 但这里是**投递**，没有可回退的东西 —— 一封信不投给总管，它就没有去处。
//! 「没地方去」必须说出来，静默回退等于把信吞掉，那正是 `ports.rs` 那条
//! 「静默返回空会让『文件坏了』和『还没有组织』长得一模一样」在防的形态。
//!
//! ⇒ 同一条事实（没有总管），在 UI 里是「默认值」，在投递里是「错误」。
//! **不是判据变了，是消费点变了。**

use legion_core::org::{ChiefLookup, OrgChart};

use crate::address::{Address, Channel};

/// 「这一批外部来信该投给谁」解析失败。
///
/// 三个变体对应用户要看到的**三句不同的话**，所以不能塌成一个
/// `NoChief { detail: String }` —— 那等于让人去读字符串才知道该修什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteError {
    /// 楼里没有总管（`org.toml` 不存在 / 从没设过 / 刚把那个人删了）。
    ///
    /// 修法：在界面里点某个 agent 的皇冠，把 `org.toml` 写出 `chief_of_staff`。
    NoChief,

    /// `org.toml` 配了总管，但**那个人已经不在了**。
    ///
    /// 修法：把 `org.toml` 里那个 id 改成在的人，或者干脆清空。
    /// ⚠️ 这一态**不能**跟 [`Self::NoChief`] 合并：一个是「没设」，一个是「设错了」，
    /// 后者用户往往记得自己设过，只告诉他「没有总管」会让他去找一个不存在的设置。
    StaleChief { id: String },

    /// 总管 id 拼不成地址（含 `@`、空白、控制字符，或空串）。
    ///
    /// 正常路径不该出现 —— `set_chief` 会校验 id 在名单里，而 agent id 本身
    /// 受创建时校验约束。真出现了说明 `org.toml` 被手改过。
    BadAddress { id: String, detail: String },
}

impl std::fmt::Display for RouteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // ⚠️ 这三行是**给用户看的原话**。煊拍板时说的「回信『总管不存在』」
            //    落到实处就是这一句 —— 出口（谁把它发出去）还没有，但话得先有。
            Self::NoChief => write!(
                f,
                "楼里没有总管，这封外部来信没有收件人（请在界面里给一个 agent 点皇冠）"
            ),
            Self::StaleChief { id } => write!(
                f,
                "总管配的是 `{id}`，但这个人已经不在楼里了 —— 这封外部来信没有收件人"
            ),
            Self::BadAddress { id, detail } => write!(
                f,
                "总管 id `{id}` 拼不成地址（{detail}）—— 多半是 org.toml 被手改过"
            ),
        }
    }
}

impl std::error::Error for RouteError {}

/// ⭐ 平台级 adapter 的默认收件人：**总管**。
///
/// 纯函数，零 IO —— `is_known` 由调用方递进来（同 [`OrgChart::resolve_chief`]，
/// 理由见那里的文档：这个模块不知道 profile 存在哪）。
///
/// ⚠️ `is_known` 必须是**严格判定**（`agents.iter().any(|a| a.id == id)`）。
/// 用前缀匹配之类的宽容写法会把别人认成总管，而投递错人是静默的。
pub fn chief_inbox_owner(
    org: &OrgChart,
    is_known: impl Fn(&str) -> bool,
) -> Result<Address, RouteError> {
    match org.resolve_chief(&is_known) {
        ChiefLookup::Chief(id) => {
            // ⚠️ 域用 `Channel::LEGION_DOMAIN`，不是字面量 "legion.local"：
            //    `address.rs` 有一条测试盯着这个常量跟 `Channel::LEGION` 不漂，
            //    这里再写一遍字面量就把那条保护绕过去了。
            let raw = format!("{id}@{}", Channel::LEGION_DOMAIN);
            Address::parse(&raw).map_err(|e| RouteError::BadAddress {
                id,
                detail: e.to_string(),
            })
        }
        ChiefLookup::Vacant => Err(RouteError::NoChief),
        ChiefLookup::Stale(id) => Err(RouteError::StaleChief { id }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::org::OrgChart;

    /// 造一个有总管的组织。`is_known` 只认 `members` 里的 id。
    fn org_with(chief: Option<&str>) -> OrgChart {
        OrgChart {
            chief_of_staff: chief.map(|s| s.to_string()),
            sections: Default::default(),
        }
    }

    /// 名单：这三个 id 算「在楼里」。
    fn known(id: &str) -> bool {
        matches!(id, "xiaoyue" | "adai" | "cet")
    }

    // ─────────────── 三态各自走对 ───────────────

    #[test]
    fn chief_becomes_legion_local_address() {
        let org = org_with(Some("adai"));
        let addr = chief_inbox_owner(&org, known).expect("有总管就该成功");
        assert_eq!(addr.local_part(), "adai");
        assert_eq!(addr.domain(), Channel::LEGION_DOMAIN);
        // ⚠️ 这两条是给「域写错了」用的：只比字符串会漏掉「本地域但走错通道」。
        assert_eq!(addr.channel(), &Channel::Local("legion".to_string()));
    }

    #[test]
    fn no_chief_is_an_error_not_an_empty_address() {
        let org = org_with(None);
        assert_eq!(chief_inbox_owner(&org, known), Err(RouteError::NoChief));
    }

    /// ⚠️ 这条是 `Vacant` / `Stale` **不能合并**的证据：
    /// 两者都是 `Err`，但变体不同 —— 塌成一个变体这条会红。
    #[test]
    fn stale_chief_carries_the_dead_id() {
        let org = org_with(Some("已经删掉的人"));
        match chief_inbox_owner(&org, known) {
            Err(RouteError::StaleChief { id }) => assert_eq!(id, "已经删掉的人"),
            other => panic!("期望 StaleChief，实际：{other:?}"),
        }
    }

    /// 对照：同一个人，在名单里就是 `Chief`，不在就是 `Stale`。
    ///
    /// 没有这条，`StaleChief` 可以靠「谁都算不在」通过 —— 那个实现会让
    /// **整个投递永远失败**，而上面那条测试照样是绿的。
    #[test]
    fn same_id_is_chief_or_stale_depending_on_roster() {
        let org = org_with(Some("adai"));
        assert!(chief_inbox_owner(&org, known).is_ok(), "adai 在名单里");

        // 换一份只认别人的名单 —— 同一个 org，结果必须翻面
        let only_xiaoyue = |id: &str| id == "xiaoyue";
        assert_eq!(
            chief_inbox_owner(&org, only_xiaoyue),
            Err(RouteError::StaleChief {
                id: "adai".to_string()
            })
        );
    }

    // ─────────────── 地址拼不出来 ───────────────

    /// `org.toml` 被手改成脏 id（含 `@`）⇒ 报 `BadAddress`，不是 panic、不是空地址。
    #[test]
    fn broken_id_is_reported_not_swallowed() {
        let org = org_with(Some("a@b"));
        match chief_inbox_owner(&org, |_| true) {
            Err(RouteError::BadAddress { id, .. }) => assert_eq!(id, "a@b"),
            other => panic!("期望 BadAddress，实际：{other:?}"),
        }
    }

    /// 空白 id 同理（`org.toml` 里写了 `chief_of_staff = " "`）。
    #[test]
    fn blank_id_is_reported() {
        let org = org_with(Some(" "));
        assert!(matches!(
            chief_inbox_owner(&org, |_| true),
            Err(RouteError::BadAddress { .. })
        ));
    }

    // ─────────────── 给人看的那三句话 ───────────────

    /// ⚠️ `Display` 不是装饰：煊拍板说的是「回信『总管不存在』」，
    /// 在出口还没有之前，这句话就是这一层交付的东西。三句必须互不相同 ——
    /// 都写成「没有总管」的话，`StaleChief` 那个变体就白分了。
    #[test]
    fn three_messages_are_distinguishable() {
        let a = RouteError::NoChief.to_string();
        let b = RouteError::StaleChief {
            id: "adai".to_string(),
        }
        .to_string();
        let c = RouteError::BadAddress {
            id: "a@b".to_string(),
            detail: "多个 @".to_string(),
        }
        .to_string();

        assert!(a.contains("没有总管"), "实际：{a}");
        assert!(b.contains("adai"), "死 id 要出现在话里，实际：{b}");
        assert!(c.contains("a@b"), "坏 id 要出现在话里，实际：{c}");

        // 两两不同
        assert_ne!(a, b);
        assert_ne!(b, c);
        assert_ne!(a, c);
    }
}
