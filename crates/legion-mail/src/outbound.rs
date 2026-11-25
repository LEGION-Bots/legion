//! **出站白名单 + 通道注册表** —— 信写进库之前的两道闸。
//!
//! ## 为什么必须有这一层（真实事故的形状）
//!
//! 有人把 `xuan@weixin.local` 打成了 `xuan@weixin.lcoal`（`lcoal`）。
//!
//! 后缀不是 `.local` ⇒ 解析器如实归到 [`Scope::Public`] ⇒ email adapter。
//! **这封信会被真发出去，且不可撤销。**
//!
//! ⚠️ 解析器**救不了**这件事：`lcoal` 是个合法 TLD 的形状，
//! 语法上跟真域名无法区分。想让解析器「聪明点」只有两条路，
//! 两条都更糟：查 TLD 表（每天在变，表会过期）/
//! 猜「看着像 local 的拼错」（猜错的方向是把真邮件拦下）。
//!
//! 所以闸门只能在这里 —— **公网默认拒绝，显式登记才放行。**
//!
//! ## 两道闸是两件事，不能混成一个「拒绝」
//!
//! | 闸 | 问什么 | 失败含义 |
//! |---|---|---|
//! | **授权**（[`AllowRule`] 白名单） | 这个人我认不认 | 配置漏了 / 有人乱发 |
//! | **可达**（[`ChannelRegistry`]） | 这条路通不通 | adapter 没装 |
//!
//! 混成一个 `Denied` 之后，warn 日志里两种完全不同的故障长得一样：
//! 「白名单没配」要去改配置，「email adapter 没装」要去装 adapter。
//! 查不到和拒绝必须是两个值 —— 这是踩过很多次的老账。
//!
//! ## 域内为什么默认放行
//!
//! ⚠️ **依据不是「内部可信」，是「不存在那条路」。**
//!
//! `.local` 地址在本实现里**没有任何代码路径**能把它交给 SMTP ——
//! 它只能被某个本地 adapter 投递。安全来自「那条边压根没接」，
//! **不是**来自 mDNS 解析（DNS 层管不了我们自己会不会去发）。
//!
//! 所以这条例外有个前提：**只对 `.local` 后缀成立**。
//! 哪天出现一个「内部但不用 `.local`」的域，这条例外不自动继承。
//!
//! ## 白名单只收公网地址
//!
//! 往公网白名单里登记 `xiaoyue@legion.local` 会**报错**（[`PolicyError::NotPublic`]）。
//! 判据：域内本来就放行，把它登记进来只会让日志分不清哪些是真授权 ——
//! 半年后翻配置，看到一堆「已授权」的域内地址，
//! 会以为域内是靠白名单放行的，于是不敢删，也不敢改那条例外。

use std::collections::BTreeSet;

use crate::address::{Address, Channel, Scope};

/// 本机**装了哪些 adapter** —— 运行时状态，不是编译期常量。
///
/// ⚠️ adapter 是可卸载的消耗品（见 [`Channel::Local`] 的注释）：
/// 微信 adapter 没装的时候，`xuan@weixin.local` 语法完全合法、人也确实存在，
/// **但信投不出去**。这个事实只能由注册表表达，不能写进类型。
///
/// 用 `BTreeSet` 是因为它要进 warn 日志 —— 顺序稳定的日志才能被 diff。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelRegistry {
    installed: BTreeSet<String>,
}

impl ChannelRegistry {
    /// 一个都没装。⚠️ 连 `legion` 都没有 —— 想让 `legion` 可用要显式 [`install`](Self::install)。
    ///
    /// 判据：**隐式放开一条边比多写一行代码贵得多。**
    pub fn new() -> Self {
        Self::default()
    }

    /// 只装 `legion`（进程内投递）—— 期 0 的形状。
    ///
    /// `legion` 不算「一个 adapter」也说得通（它是邮局本体的投递边），
    /// 但**仍然要显式装**：这样「邮局能不能投给自己人」这件事
    /// 在白名单和注册表里都看得见，而不是藏在某个 `if` 里。
    pub fn with_builtins() -> Self {
        let mut r = Self::new();
        r.install(Channel::LEGION);
        r
    }

    /// 挂上一个通道（adapter 启动时调）。
    pub fn install(&mut self, name: &str) {
        self.installed.insert(name.to_string());
    }

    /// 摘掉一个通道（adapter 卸载时调）。返回它之前在不在。
    pub fn uninstall(&mut self, name: &str) -> bool {
        self.installed.remove(name)
    }

    /// 这个通道通不通
    pub fn is_installed(&self, name: &str) -> bool {
        self.installed.contains(name)
    }

    /// 已装通道名（字典序，可直接进日志）
    pub fn installed(&self) -> Vec<&str> {
        self.installed.iter().map(String::as_str).collect()
    }
}

/// 一条放行规则。
///
/// ⚠️ **只用于公网**。域内地址不走白名单（见模块注释）。
#[derive(Debug, Clone, PartialEq, Eq)]
enum AllowRule {
    /// 精确到一个人。存的是 [`Address::key`] 归一后的形态。
    Exact(String),
    /// 一个域。⚠️ **不含子域** —— `qq.com` 放行不等于 `mail.qq.com` 放行。
    Domain(String),
}

/// 出站策略 = 通道注册表 + 公网白名单。
///
/// ```text
/// let mut p = OutboundPolicy::safe_default();      // legion 通，公网全拒
/// p.channels_mut().install(Channel::WEIXIN);       // 装上微信 adapter
/// p.allow_address(&Address::parse("xuan@qq.com")?)?;  // 显式授权一个人
/// p.check(&Address::parse("xiaoyue@legion.local")?)?; // ✅ 域内默认通
/// p.check(&Address::parse("xuan@weixin.lcoal")?)?;    // ❌ PublicNotAllowed
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundPolicy {
    channels: ChannelRegistry,
    public_rules: Vec<AllowRule>,
}

impl OutboundPolicy {
    /// 指定注册表，公网白名单为空（= 公网全拒）。
    pub fn new(channels: ChannelRegistry) -> Self {
        Self {
            channels,
            public_rules: Vec::new(),
        }
    }

    /// **安全默认** —— `legion` 通道通着，公网一个人都不放。
    ///
    /// 期 0 用它：agent ↔ agent 能跑，全部外发被挡住。
    pub fn safe_default() -> Self {
        Self::new(ChannelRegistry::with_builtins())
    }

    /// 注册表（读）
    pub fn channels(&self) -> &ChannelRegistry {
        &self.channels
    }

    /// 注册表（写）—— adapter 启动 / 卸载时调
    pub fn channels_mut(&mut self) -> &mut ChannelRegistry {
        &mut self.channels
    }

    /// 放行一条公网规则：**一个人**。
    ///
    /// 拒绝 [`Scope::Local`] 的地址（[`PolicyError::NotPublic`]）—— 它本来就通。
    /// 重复登记是幂等的（不会堆重复规则）。
    pub fn allow_address(&mut self, addr: &Address) -> Result<(), PolicyError> {
        if addr.scope() != Scope::Public {
            return Err(PolicyError::NotPublic(addr.to_string()));
        }
        let key = addr.key();
        let already = self
            .public_rules
            .iter()
            .any(|r| matches!(r, AllowRule::Exact(k) if k == &key));
        if !already {
            self.public_rules.push(AllowRule::Exact(key));
        }
        Ok(())
    }

    /// 放行一条公网规则：**一个域**。
    ///
    /// 域形态的校验**复用 [`Address::parse`]**，不在这里重写一遍域名规则 ——
    /// 两份规则必然漂。代价是造一个假 local part（`probe@`），
    /// 但那比维护第二份域名校验便宜。
    pub fn allow_domain(&mut self, domain: &str) -> Result<(), PolicyError> {
        let probe = format!("probe@{domain}");
        let addr = Address::parse(&probe).map_err(|e| PolicyError::BadDomain {
            domain: domain.to_string(),
            reason: e.to_string(),
        })?;
        if addr.scope() != Scope::Public {
            return Err(PolicyError::NotPublic(domain.to_string()));
        }
        let normalized = addr.domain().to_string();
        let already = self
            .public_rules
            .iter()
            .any(|r| matches!(r, AllowRule::Domain(d) if d == &normalized));
        if !already {
            self.public_rules.push(AllowRule::Domain(normalized));
        }
        Ok(())
    }

    /// 现有公网规则数（日志 / 自检用）
    pub fn public_rule_count(&self) -> usize {
        self.public_rules.len()
    }

    /// ⭐ **出站校验** —— 信写进库之前调它。
    ///
    /// 顺序是**授权 → 可达**：
    ///
    /// | 顺序 | 问题 | 失败变体 |
    /// |---|---|---|
    /// | 1 | 公网地址在不在白名单 | [`OutboundError::PublicNotAllowed`] |
    /// | 2 | 该通道装没装 | [`OutboundError::ChannelNotInstalled`] |
    ///
    /// 先问授权：一个从没授权的公网地址，报「通道没装」是误导 ——
    /// 装上了也照样不该发。
    pub fn check(&self, to: &Address) -> Result<(), OutboundError> {
        // ── 闸 1：授权（只对公网）──
        //
        // ⚠️ `.local` 跳过这一闸，见模块注释：没有代码路径能把 `*.local`
        //    交给 SMTP，那条边根本没接。
        if to.scope() == Scope::Public && !self.is_public_allowed(to) {
            return Err(OutboundError::PublicNotAllowed(to.key()));
        }

        // ── 闸 2：可达 ──
        let name = to.channel().as_str();
        if !self.channels.is_installed(name) {
            return Err(OutboundError::ChannelNotInstalled {
                channel: name.to_string(),
                installed: self
                    .channels
                    .installed()
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
            });
        }

        Ok(())
    }

    fn is_public_allowed(&self, addr: &Address) -> bool {
        let key = addr.key();
        self.public_rules.iter().any(|rule| match rule {
            AllowRule::Exact(k) => k == &key,
            // ⚠️ 精确相等，不做「后缀包含」—— `qq.com` 不覆盖 `mail.qq.com`。
            //    写成 `domain().ends_with(d)` 会把 `notqq.com` 也放过去。
            AllowRule::Domain(d) => addr.domain() == d,
        })
    }
}

/// 往公网白名单里登记失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    /// 想把域内地址 / 域登记进**公网**白名单 —— 域内本来就通，登记只会让日志失真
    NotPublic(String),
    /// 域形态坏了（附带解析器给的原因，不自己重写一套规则）
    BadDomain { domain: String, reason: String },
}

impl std::fmt::Display for PolicyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotPublic(s) => write!(
                f,
                "{s:?} 是域内地址（.local），本来就放行 —— 别登记进公网白名单，\
                 否则日志里分不清哪些是真授权"
            ),
            Self::BadDomain { domain, reason } => {
                write!(f, "域形态不对：{domain:?}（{reason}）")
            }
        }
    }
}

impl std::error::Error for PolicyError {}

/// 出站被拦。⚠️ **两种变体含义完全不同，别在调用方合并。**
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutboundError {
    /// 公网地址不在白名单 —— **配置问题**（要么漏配，要么真不该发）
    PublicNotAllowed(String),
    /// 通道没装 —— **部署问题**（adapter 没起来）
    ChannelNotInstalled {
        channel: String,
        /// 已装的是哪些。⚠️ 带上它是因为 warn 日志不给上下文的话，
        /// 排查时还得自己去翻配置 —— 而那一刻通常不是本人。
        installed: Vec<String>,
    },
}

impl std::fmt::Display for OutboundError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PublicNotAllowed(key) => write!(
                f,
                "出站被拒：{key} 不在公网白名单（公网默认拒绝；\
                 拼错 .local 后缀的地址会落在这里）"
            ),
            Self::ChannelNotInstalled { channel, installed } => {
                let have = if installed.is_empty() {
                    "一个都没装".to_string()
                } else {
                    installed.join(" / ")
                };
                write!(f, "出站被拒：通道 {channel:?} 没装（已装：{have}）")
            }
        }
    }
}

impl std::error::Error for OutboundError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(raw: &str) -> Address {
        Address::parse(raw).unwrap()
    }

    fn policy_with_weixin() -> OutboundPolicy {
        let mut p = OutboundPolicy::safe_default();
        p.channels_mut().install(Channel::WEIXIN);
        p
    }

    // ───────────────── 闸 1：域内默认放行 ─────────────────

    #[test]
    fn legion_address_passes_by_default() {
        // 期 0 的验收点：agent ↔ agent 必须开箱能跑
        assert_eq!(
            OutboundPolicy::safe_default().check(&p("xiaoyue@legion.local")),
            Ok(())
        );
    }

    #[test]
    fn local_address_passes_without_any_allowlist_rule() {
        // ⚠️ 域内豁免的前提：没有代码路径能把 *.local 交给 SMTP
        let policy = policy_with_weixin();
        assert_eq!(policy.public_rule_count(), 0, "前提：白名单是空的");
        assert_eq!(policy.check(&p("xuan@weixin.local")), Ok(()));
    }

    // ───────────────── 闸 2：通道可达 ─────────────────

    #[test]
    fn uninstalled_local_channel_is_rejected() {
        // 微信 adapter 没装 ⇒ 人存在、地址合法、但信投不出去
        let mut policy = OutboundPolicy::safe_default();
        policy.channels_mut().install(Channel::WEIXIN);
        let err = policy.check(&p("xuan@gitea.local")).unwrap_err();
        assert!(
            matches!(err, OutboundError::ChannelNotInstalled { .. }),
            "got {err:?}"
        );
    }

    #[test]
    fn channel_not_installed_error_lists_what_is_installed() {
        // 日志要能自解释：不报「没装」，而报「没装，已装的是 legion/weixin」
        let policy = policy_with_weixin();
        let err = policy.check(&p("xuan@gitea.local")).unwrap_err();
        let OutboundError::ChannelNotInstalled { channel, installed } = err else {
            panic!("变体不对");
        };
        assert_eq!(channel, "gitea");
        assert_eq!(installed, vec!["legion".to_string(), "weixin".to_string()]);
    }

    #[test]
    fn uninstall_closes_the_edge() {
        let mut policy = policy_with_weixin();
        assert_eq!(policy.check(&p("xuan@weixin.local")), Ok(()));
        assert!(policy.channels_mut().uninstall(Channel::WEIXIN));
        assert!(matches!(
            policy.check(&p("xuan@weixin.local")).unwrap_err(),
            OutboundError::ChannelNotInstalled { .. }
        ));
        // 再摘一次 → false（幂等，别静默成功）
        assert!(!policy.channels_mut().uninstall(Channel::WEIXIN));
    }

    // ───────────────── 闸 1：公网默认拒绝 ⭐ 核心 ─────────────────

    #[test]
    fn public_address_is_rejected_by_default() {
        let mut policy = OutboundPolicy::safe_default();
        policy.channels_mut().install("email");
        let err = policy.check(&p("xuan@qq.com")).unwrap_err();
        assert_eq!(
            err,
            OutboundError::PublicNotAllowed("xuan@qq.com".to_string())
        );
    }

    /// ⭐ **0-3 存在的理由** —— `lcoal` 那次的回归测试。
    ///
    /// 拼错一个字母 ⇒ 后缀不是 `.local` ⇒ 归到 Public ⇒ 默认拒绝。
    #[test]
    fn typoed_local_suffix_is_rejected_by_default() {
        let mut policy = OutboundPolicy::safe_default();
        policy.channels_mut().install("email");
        // 解析器如实把它归到公网（见 address.rs 的同名测试）
        let typo = p("xuan@weixin.lcoal");
        assert_eq!(typo.scope(), Scope::Public, "前提：解析器认不出它");
        // 白名单兜住它 ⇒ 不会真发出去
        assert_eq!(
            policy.check(&typo).unwrap_err(),
            OutboundError::PublicNotAllowed("xuan@weixin.lcoal".to_string())
        );
    }

    // ───────────────── 白名单：精确地址 ─────────────────

    #[test]
    fn allowed_address_passes() {
        let mut policy = OutboundPolicy::safe_default();
        policy.channels_mut().install("email");
        policy.allow_address(&p("xuan@qq.com")).unwrap();
        assert_eq!(policy.check(&p("xuan@qq.com")), Ok(()));
    }

    #[test]
    fn allowed_address_does_not_allow_neighbours() {
        // 精确到人 —— 放行一个不连坐一域
        let mut policy = OutboundPolicy::safe_default();
        policy.channels_mut().install("email");
        policy.allow_address(&p("xuan@qq.com")).unwrap();
        assert!(matches!(
            policy.check(&p("someone@qq.com")).unwrap_err(),
            OutboundError::PublicNotAllowed(_)
        ));
    }

    #[test]
    fn allowlist_is_case_insensitive_on_local_part() {
        // ⚠️ 登记 Xuan@QQ.com，查 xuan@qq.com 必须命中 ——
        //    否则「同一个人在名单上却发不出去」
        let mut policy = OutboundPolicy::safe_default();
        policy.channels_mut().install("email");
        policy.allow_address(&p("Xuan@QQ.com")).unwrap();
        assert_eq!(policy.check(&p("xuan@qq.com")), Ok(()));
    }

    #[test]
    fn allowing_the_same_address_twice_is_idempotent() {
        let mut policy = OutboundPolicy::safe_default();
        policy.allow_address(&p("xuan@qq.com")).unwrap();
        policy.allow_address(&p("xuan@qq.com")).unwrap();
        policy.allow_address(&p("XUAN@QQ.COM")).unwrap();
        assert_eq!(policy.public_rule_count(), 1);
    }

    // ───────────────── 白名单：整域 ─────────────────

    #[test]
    fn domain_rule_covers_the_whole_domain() {
        let mut policy = OutboundPolicy::safe_default();
        policy.channels_mut().install("email");
        policy.allow_domain("qq.com").unwrap();
        assert_eq!(policy.check(&p("xuan@qq.com")), Ok(()));
        assert_eq!(policy.check(&p("anyone@qq.com")), Ok(()));
    }

    #[test]
    fn domain_rule_does_not_cover_subdomains() {
        // ⚠️ 精确相等，不是 ends_with。
        //    ends_with 会把 `notqq.com` 也放过去 —— 那是注入面。
        let mut policy = OutboundPolicy::safe_default();
        policy.channels_mut().install("email");
        policy.allow_domain("qq.com").unwrap();
        for bad in ["xuan@mail.qq.com", "xuan@notqq.com", "xuan@qq.com.evil.com"] {
            assert!(
                matches!(
                    policy.check(&p(bad)).unwrap_err(),
                    OutboundError::PublicNotAllowed(_)
                ),
                "{bad} 不该被 qq.com 规则放行"
            );
        }
    }

    #[test]
    fn domain_rule_normalises_case() {
        let mut policy = OutboundPolicy::safe_default();
        policy.channels_mut().install("email");
        policy.allow_domain("QQ.COM").unwrap();
        policy.allow_domain("qq.com").unwrap();
        assert_eq!(policy.public_rule_count(), 1, "大小写不该算两条规则");
        assert_eq!(policy.check(&p("xuan@qq.com")), Ok(()));
    }

    // ───────────────── 两道闸不能合并 ─────────────────

    #[test]
    fn authorized_but_unreachable_is_a_different_error() {
        // 白名单批了，但 email adapter 没装 ⇒ 报「通道没装」，不报「没授权」
        let mut policy = OutboundPolicy::safe_default();
        policy.allow_address(&p("xuan@qq.com")).unwrap();
        let err = policy.check(&p("xuan@qq.com")).unwrap_err();
        assert!(
            matches!(err, OutboundError::ChannelNotInstalled { ref channel, .. } if channel == "email"),
            "got {err:?}"
        );
    }

    #[test]
    fn unauthorized_reports_authorization_not_reachability() {
        // 反过来：email 装着，但人没授权 ⇒ 报「没授权」，别拿「通道没装」误导
        let mut policy = OutboundPolicy::safe_default();
        policy.channels_mut().install("email");
        let err = policy.check(&p("xuan@qq.com")).unwrap_err();
        assert!(
            matches!(err, OutboundError::PublicNotAllowed(_)),
            "got {err:?}"
        );
    }

    // ───────────────── 登记域内地址要报错 ─────────────────

    #[test]
    fn cannot_register_local_address_into_public_allowlist() {
        // 域内本来就放行；登记进来只会让日志分不清哪些是真授权
        let mut policy = OutboundPolicy::safe_default();
        let err = policy
            .allow_address(&p("xiaoyue@legion.local"))
            .unwrap_err();
        assert_eq!(
            err,
            PolicyError::NotPublic("xiaoyue@legion.local".to_string())
        );
        assert_eq!(policy.public_rule_count(), 0, "拒绝时不能留下半条规则");
    }

    #[test]
    fn cannot_register_local_domain_into_public_allowlist() {
        let mut policy = OutboundPolicy::safe_default();
        let err = policy.allow_domain("weixin.local").unwrap_err();
        assert_eq!(err, PolicyError::NotPublic("weixin.local".to_string()));
        assert_eq!(policy.public_rule_count(), 0);
    }

    #[test]
    fn bad_domain_is_rejected_with_reason() {
        let mut policy = OutboundPolicy::safe_default();
        for bad in ["qq..com", ".qq.com", "qq.com.", "qqcom"] {
            let err = policy.allow_domain(bad).unwrap_err();
            assert!(
                matches!(err, PolicyError::BadDomain { .. }),
                "{bad} → {err:?}"
            );
        }
        assert_eq!(policy.public_rule_count(), 0);
    }

    // ───────────────── 默认值 ─────────────────

    #[test]
    fn safe_default_has_legion_only() {
        let policy = OutboundPolicy::safe_default();
        assert_eq!(policy.channels().installed(), vec!["legion"]);
        assert_eq!(policy.public_rule_count(), 0);
    }

    #[test]
    fn bare_registry_installs_nothing_implicitly() {
        // ⚠️ 连 legion 都要显式装 —— 隐式放开一条边比多写一行贵
        let policy = OutboundPolicy::new(ChannelRegistry::new());
        assert!(policy.channels().installed().is_empty());
        assert!(matches!(
            policy.check(&p("xiaoyue@legion.local")).unwrap_err(),
            OutboundError::ChannelNotInstalled { .. }
        ));
    }
}
