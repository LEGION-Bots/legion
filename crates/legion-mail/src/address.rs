//! **地址原语** —— `<local-part>@<domain>`。
//!
//! ## 为什么地址是骨架，不是一个字段
//!
//! 传呼中心要同时接四路消息源（legion 内部 / 微信 / Gitea / 邮件）。
//! 如果每路各自带一个「收件人」字段，就是四套寻址逻辑、四套可能不一致的写法。
//! 统一成一种形态之后：
//!
//! | 谁 | 地址 |
//! |---|---|
//! | agent ↔ agent | `xiaoyue@legion.local` |
//! | 微信 | `xuan@weixin.local` |
//! | 邮件 | `xuan@qq.com` |
//!
//! agent 只需要认**一种**形态 —— 这才是「原语复用」的真实含义：
//! 复用的不是代码，是**心智模型**。
//!
//! ## ⚠️ 上面那张表里，微信那一行是**旧格式**，不是真机形态
//!
//! 2026-11-29 实测：iLink 给的 `from_user_id` 是
//! `o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat` —— 它**不以 `.local` 结尾**，
//! 下面那条规则会把它判成 [`Scope::Public`] + [`Channel::Email`]。
//!
//! ⇒ 本模块的 `channel` 是**后缀推断**，不是「这封信从哪来」。真相在别处，
//!   而它们不是同一个量：
//!
//! | 问题 | 答案在哪 | 性质 |
//! |---|---|---|
//! | 这封信**从哪来**（历史） | 库里 `mail_message.channel` 列 | 入站 adapter 写的**事实** |
//! | 回信**该走哪条路**（当下） | [`crate::outbound::channel_for_domain`] | adapter 起成功后登记 |
//! | 这串字的**形状**归哪类 | 本模块的 `channel` | 语法推断，只在 `.local` 准 |
//!
//! 渲染摘要必须读第一行；出站闸必须读第二行。拿它们任何一个替本模块的
//! `channel` 或者反过来，都是静默分叉（#1241 / #1206）。
//!
//! ## 判定规则：`domain` 的后缀决定一切
//!
//! | `domain` 形态 | scope | channel | 谁投递 |
//! |---|---|---|---|
//! | `*.local` | [`Scope::Local`] | [`Channel::Local`]（= 去掉 `.local` 那段） | 对应的本地 adapter |
//! | 其它（含真域名） | [`Scope::Public`] | [`Channel::Email`] | email adapter |
//!
//! ⚠️ **`.local` 是 mDNS 的保留域，天然联不到外网** ——
//! 这就是选它当内部分界线的理由：判错了不会真发出去。
//!
//! ## ⚠️ 一个本模块**故意不解决**的洞
//!
//! 拼错的本地通道（`xuan@weixin.lcoal`）后缀不是 `.local` ⇒ 落进 [`Scope::Public`]，
//! **语法上跟真域名无法区分**（`lcoal` 就是个合法 TLD 的形状）。
//! 所以「不许真发出去」这件事**不能靠解析器变聪明**，
//! 只能由**出站白名单**兜住（`Channel` 注册表 + 通讯录，见切片 0-3）。
//!
//! 本模块的职责只有一条：**保证它被如实归到 `Public`，不静默吞掉**。
//! 测试 [`tests::typoed_local_suffix_falls_to_public`] 钉住这条。

use std::fmt;

/// 地址的**作用域** —— 由 `domain` 的后缀推出来，**不由调用方传**。
///
/// 判据：作用域是地址的**属性**，不是调用方的**参数**。
/// 让它可传 ⇒ 同一个地址在两条调用路径上能得出两个作用域，那是静默分叉。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    /// `*.local` —— 本机的 legion 内部通道（mDNS 保留域，联不到外网）
    Local,
    /// 其它 —— 公网地址，只能走 email adapter
    Public,
}

/// 投递通道。
///
/// ⚠️ `Local` 装的是**名字**不是枚举变体 —— 因为 adapter 是**可卸载的消耗品**，
/// 「装了哪些通道」是运行时状态，不是编译期常量。
/// （把 legion / weixin 写成枚举变体 ⇒ 加一个通道要改这个 crate，
/// 而设计上「加 adapter」不该碰邮局本体。）
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Channel {
    /// 公网邮件（SMTP/IMAP）
    Email,
    /// 本地通道，名字 = `domain` 去掉 `.local`
    Local(String),
}

impl Channel {
    /// `legion.local` 的通道名 —— agent ↔ agent
    pub const LEGION: &'static str = "legion";
    /// `legion` 通道的**完整域** —— 拼地址用（`<id>@legion.local`）。
    ///
    /// ⚠️ 存在的理由只有一个：别让「拼地址」的地方各写一份字面量。
    /// 它跟 [`Self::LEGION`] 必须满足 `LEGION_DOMAIN == LEGION + ".local"` ——
    /// 下面 `legion_domain_matches_channel_name` 盯着。
    pub const LEGION_DOMAIN: &'static str = "legion.local";
    /// `weixin.local` 的通道名
    pub const WEIXIN: &'static str = "weixin";
    /// ⭐ **用户本人**的保留 local part —— `user@legion.local`（2026-12-04 阶段四）。
    ///
    /// 它跟 `postmaster` 一个地位：**语法上合法的本机地址，但背后没有人格** ——
    /// 没有 profile 目录、没有 runtime、泵投不到它。
    ///
    /// # 为什么它必须是一个常量而不是各处写 `"user"`
    ///
    /// 这个串同时出现在**四个不同的层**，各自写一份字面量就一定会漂：
    ///
    /// | 层 | 用它干什么 |
    /// |---|---|
    /// | 地址（[`Address::is_human`]） | 判断「这封信送不到轮次，但落到库里就算送达」 |
    /// | 出站闸（`OutboundPolicy::check_local_roster`） | 放行 —— 它不在 `profiles/` 里是**故意的** |
    /// | 落信（`post`） | 收件行直接写 `state='delivered'` |
    /// | todo 通知（`legion-ides::todo_notify`） | `assignee = "user"` 换算成这个地址 |
    ///
    /// 一处错了，症状是「信落库了但永远投不出去」，而且**不报错**。
    pub const USER_LOCAL_PART: &'static str = "user";

    /// 存库 / 打日志用的名字（`"email"` / `"legion"` / `"weixin"`）
    pub fn as_str(&self) -> &str {
        match self {
            Self::Email => "email",
            Self::Local(name) => name,
        }
    }

    /// 是不是本机内部通道
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local(_))
    }

    /// 是不是 agent ↔ agent 那条边
    pub fn is_legion(&self) -> bool {
        matches!(self, Self::Local(name) if name == Self::LEGION)
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 一个已**校验并规范化**的地址。
///
/// 构造只能走 [`Address::parse`] —— 没有 `pub` 字段，没有别的构造器。
/// 判据：**类型里装着的东西必须已经通过了校验**，否则每次用都要重新怀疑它。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Address {
    /// `@` 左边。⚠️ **保留原样**（不做小写化）—— RFC 5321 里 local part 大小写敏感，
    /// 而且 `.local` 那半边它就是 legion 的 agent id，大小写写错了就该报错不该纠正。
    local_part: String,
    /// `@` 右边，**已 ASCII 小写化**（域名大小写不敏感，这是 RFC 1035 的规矩）
    domain: String,
    channel: Channel,
    scope: Scope,
}

impl Address {
    /// 解析一个地址。**纯函数，零 IO**。
    ///
    /// ## 会报错的情况（每一条都是「宁可报错也不猜」）
    ///
    /// | 输入 | 结果 | 为什么不能兜 |
    /// |---|---|---|
    /// | `xiaoyue` | [`AddressError::MissingAt`] | 没 `@` 就不知道走哪条通道 |
    /// | `a@b@c.com` | [`AddressError::MultipleAt`] | 取最后一个 @ = 猜 |
    /// | `@legion.local` | [`AddressError::EmptyLocalPart`] | 投给谁？ |
    /// | `xiaoyue@` | [`AddressError::EmptyDomain`] | 走哪条通道？ |
    /// | `xiaoyue@.local` | [`AddressError::EmptyChannel`] | `.local` 前面是空的 |
    /// | `a@b.c.local` | [`AddressError::NestedChannel`] | 本地通道不带子域 |
    /// | `a@b` | [`AddressError::DotlessDomain`] | 单段公网域（`localhost` 不属于投递范围） |
    /// | `a b@qq.com` | [`AddressError::BadLocalPart`] | 空白几乎必然是复制粘贴带进来的 |
    pub fn parse(raw: &str) -> Result<Self, AddressError> {
        // 按**第一个** `@` 切。local part 里再出现 `@` ⇒ 报错，
        // 不取最后一个（`a@b@c.com` 到底是谁？取哪个都是猜）。
        let Some((local_part, domain)) = raw.split_once('@') else {
            return Err(AddressError::MissingAt);
        };
        if domain.contains('@') {
            return Err(AddressError::MultipleAt);
        }

        if local_part.is_empty() {
            return Err(AddressError::EmptyLocalPart);
        }
        if local_part
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(AddressError::BadLocalPart(local_part.to_string()));
        }

        let domain = domain.to_ascii_lowercase();
        if domain.is_empty() {
            return Err(AddressError::EmptyDomain);
        }

        // ── 本机内部通道：`*.local` ──
        //
        // ⚠️ 用 `strip_suffix` 而不是按字节长度切 —— 域名可能有非 ASCII（IDN），
        //    按 `len() - 6` 切会落在字符中间，panic。
        if let Some(name) = domain.strip_suffix(".local") {
            if name.is_empty() {
                return Err(AddressError::EmptyChannel);
            }
            // `a@b.c.local` —— 本地通道只有一层（`legion.local` / `weixin.local`），
            // 带子域说明写错了或者别的东西混进来了
            if name.contains('.') {
                return Err(AddressError::NestedChannel(domain));
            }
            if name.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(AddressError::BadDomain(domain));
            }
            let channel = Channel::Local(name.to_string());
            return Ok(Self {
                local_part: local_part.to_string(),
                domain,
                channel,
                scope: Scope::Local,
            });
        }

        // ── 公网：认不出 `.local` ⇒ 一律 email adapter ──
        //
        // ⚠️ 这里**故意宽松**（任何「看起来像域名」的都放行），
        //    因为收紧它需要一份 TLD 表，而 TLD 每天在变 ⇒ 表会过期。
        //    「不许真发出去」由出站白名单负责，不在这里。
        if !domain.contains('.') {
            return Err(AddressError::DotlessDomain(domain));
        }
        if domain.starts_with('.') || domain.ends_with('.') || domain.contains("..") {
            return Err(AddressError::BadDomain(domain));
        }

        Ok(Self {
            local_part: local_part.to_string(),
            domain,
            channel: Channel::Email,
            scope: Scope::Public,
        })
    }

    /// `@` 左边（原样，可能含大写）
    pub fn local_part(&self) -> &str {
        &self.local_part
    }

    /// `@` 右边（**已小写化**）
    pub fn domain(&self) -> &str {
        &self.domain
    }

    /// 该由哪个通道投递
    ///
    /// ⚠️ **这是后缀推断，不是投递真相。** `.local` 那半边准（`legion.local` 就是
    /// legion 那条边），公网那半边只能猜成 [`Channel::Email`] —— 而微信真机地址
    /// `o9cq…@im.wechat` 正是公网形状。
    ///
    /// | 你要回答的 | 用哪个 |
    /// |---|---|
    /// | 这封信从哪来 | 库里 `mail_message.channel` 列（见 `read::PendingItem::channel`）|
    /// | 回信该走哪条路 | [`crate::outbound::channel_for_domain`] |
    /// | 这串字的形状归哪类 | **本方法** |
    ///
    /// ⚠️ 一个例外是真的：`is_legion()` —— 它问「是不是 agent ↔ agent 那条边」，
    /// 而那条边的定义域就是 `@legion.local`，后缀推断在这里是**精确的**。
    /// 所以 `render::Ask::of` 用它是对的，别跟着改成读列。
    pub fn channel(&self) -> &Channel {
        &self.channel
    }

    /// 本机内部 / 公网
    pub fn scope(&self) -> Scope {
        self.scope
    }

    /// 本机内部通道？
    pub fn is_local(&self) -> bool {
        self.scope == Scope::Local
    }

    /// ⭐ 是不是**用户本人**（`user@legion.local` 这个保留地址）。
    ///
    /// **纯语法判断，零 IO。** 背后没有人格 —— 见 [`Channel::USER_LOCAL_PART`]。
    ///
    /// # 为什么它决定「怎么算送达」
    ///
    /// | 收件人 | 送达 = 什么 | 谁干 |
    /// |---|---|---|
    /// | `agent:x` | 塞进她的轮次 | 泵（`who_has_mail` → `submit` → `mark_delivered`） |
    /// | `user` | **落进库**（通知中心查得到就是送达） | `post()` 落库那一刻就是终态 |
    ///
    /// 不区分的话，泵会把 `user@legion.local` 当成一个 agent 去投，
    /// `agent_id_of` 拿到 `Ok("user")`、`agents` 表里没有 ⇒ `Err("没有这个 agent：user")`
    /// ⇒ `mark_failed` + 退避 ⇒ **每 60 秒失败一次，永远**。
    /// 那不是报错，是「用户的信永远投不出去、日志里看起来只像一封投递失败的信」。
    ///
    /// # ⚠️ 大小写：为什么用 `eq_ignore_ascii_case` 而不是 `==`
    ///
    /// `local_part` 保留原样（RFC 5321），而落库路走 [`Self::key`] 会**小写归一**。
    /// 于是 `User@legion.local` 落库成 `user@legion.local`，而落库**之前**
    /// 这个方法的入参还是带大写的那个串。
    ///
    /// 用 `==` 的话：同一封信在 `post()` 里判 false（写完还是 `queued`）、
    /// 在 `read` 里判 true（读回来是小写）—— 两副面孔，而且两边看起来都对。
    /// 归一在这里是**必须有**的，不是宽松。
    pub fn is_human(&self) -> bool {
        self.channel.is_legion()
            && self
                .local_part
                .eq_ignore_ascii_case(Channel::USER_LOCAL_PART)
    }

    /// ⭐ **比较与入库都用它** —— 大小写归一后的形态。
    ///
    /// ⚠️ 别拿 `to_string()` 当键：它保留 local part 的大写，
    /// 于是 `Xuan@weixin.local` 和 `xuan@weixin.local` 会变成两个收件人，
    /// 两个 inbox —— 而它们在你眼里是同一个人。
    pub fn key(&self) -> String {
        format!("{}@{}", self.local_part.to_ascii_lowercase(), self.domain)
    }
}

impl fmt::Display for Address {
    /// 原样还原 —— **回信靠它**。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.local_part, self.domain)
    }
}

/// 解析失败。每个变体都对应一种「猜了也会错」的输入。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressError {
    /// 没有 `@`
    MissingAt,
    /// 多于一个 `@`
    MultipleAt,
    /// `@` 左边是空的
    EmptyLocalPart,
    /// `@` 左边含空白或控制字符（附原文）
    BadLocalPart(String),
    /// `@` 右边是空的
    EmptyDomain,
    /// `@` 右边形态坏了（附原文）
    BadDomain(String),
    /// 公网域只有一段（没有点）
    DotlessDomain(String),
    /// `.local` 前面是空的
    EmptyChannel,
    /// 本地通道带了子域（`a@b.c.local`）
    NestedChannel(String),
}

impl fmt::Display for AddressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingAt => write!(f, "地址里没有 @，认不出通道"),
            Self::MultipleAt => write!(f, "地址里有多个 @，认不出哪个是分隔符"),
            Self::EmptyLocalPart => write!(f, "@ 左边是空的，不知道投给谁"),
            Self::BadLocalPart(s) => write!(f, "@ 左边含空白或控制字符：{s:?}"),
            Self::EmptyDomain => write!(f, "@ 右边是空的，不知道走哪条通道"),
            Self::BadDomain(s) => write!(f, "域名形态不对：{s:?}"),
            Self::DotlessDomain(s) => write!(
                f,
                "公网域只有一段（{s:?}）—— 不是可投递的地址；内部地址要写 .local 后缀"
            ),
            Self::EmptyChannel => write!(f, ".local 前面是空的，认不出是哪个通道"),
            Self::NestedChannel(s) => write!(
                f,
                "本地通道不支持子域：{s:?}（只认 legion.local / weixin.local 这种一层）"
            ),
        }
    }
}

impl std::error::Error for AddressError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(name: &str) -> Channel {
        Channel::Local(name.to_string())
    }

    // ───────────────── 正常路径 ─────────────────

    /// `LEGION_DOMAIN` 与 `LEGION` 不能漂。
    ///
    /// ⚠️ `send_msg` 拿它拼自己的发件人地址：拼错的话「我发出去的信，
    /// 回信回到一个不存在的地址」—— 而两边都看不出异常。
    #[test]
    fn legion_domain_matches_channel_name() {
        assert_eq!(
            Channel::LEGION_DOMAIN,
            format!("{}.local", Channel::LEGION),
            "两个常量漂了 —— 拼出来的地址就不是 legion 通道"
        );
        let a = Address::parse(&format!("x@{}", Channel::LEGION_DOMAIN)).unwrap();
        assert_eq!(a.channel(), &ch(Channel::LEGION));
    }

    #[test]
    fn parses_legion_address() {
        let a = Address::parse("xiaoyue@legion.local").unwrap();
        assert_eq!(a.local_part(), "xiaoyue");
        assert_eq!(a.domain(), "legion.local");
        assert_eq!(a.channel(), &ch(Channel::LEGION));
        assert_eq!(a.scope(), Scope::Local);
        assert!(a.is_local());
        assert!(a.channel().is_legion());
    }

    #[test]
    fn parses_weixin_address() {
        let a = Address::parse("xuan@weixin.local").unwrap();
        assert_eq!(a.channel(), &ch(Channel::WEIXIN));
        assert_eq!(a.scope(), Scope::Local);
        // ⚠️ 这条是「原语复用」的验收点：两种源长得一模一样，
        //    agent 不需要学第二套写法
        assert_eq!(a.to_string(), "xuan@weixin.local");
    }

    #[test]
    fn parses_public_email() {
        let a = Address::parse("xuan@qq.com").unwrap();
        assert_eq!(a.local_part(), "xuan");
        assert_eq!(a.domain(), "qq.com");
        assert_eq!(a.channel(), &Channel::Email);
        assert_eq!(a.scope(), Scope::Public);
        assert!(!a.is_local());
    }

    #[test]
    fn domain_is_lowercased_but_local_part_is_not() {
        let a = Address::parse("Xuan@QQ.COM").unwrap();
        assert_eq!(a.domain(), "qq.com");
        // local part 原样 —— 报错/纠正都是猜，不如保留让调用方看见
        assert_eq!(a.local_part(), "Xuan");
    }

    #[test]
    fn local_suffix_is_case_insensitive() {
        let a = Address::parse("xuan@Weixin.LOCAL").unwrap();
        assert_eq!(a.channel(), &ch(Channel::WEIXIN));
        assert_eq!(a.scope(), Scope::Local);
    }

    #[test]
    fn display_round_trips() {
        for raw in [
            "xiaoyue@legion.local",
            "xuan@weixin.local",
            "xuan@qq.com",
            "a.b-c_d@weixin.local",
        ] {
            let a = Address::parse(raw).unwrap();
            let again = Address::parse(&a.to_string()).unwrap();
            assert_eq!(a, again, "Display 没还原原文：{raw}");
        }
    }

    #[test]
    fn key_normalises_local_part_case() {
        // ⚠️ 这两个必须是同一个键：否则会变成两个收件人、两个 inbox
        let a = Address::parse("Xuan@weixin.local").unwrap();
        let b = Address::parse("xuan@weixin.local").unwrap();
        assert_ne!(a, b, "结构上仍是两个（local part 原样）");
        assert_eq!(a.key(), b.key(), "但入库比较必须归一到同一个");
    }

    // ───────────────── 负向：必须报错的输入 ─────────────────

    #[test]
    fn missing_at_is_rejected() {
        assert_eq!(
            Address::parse("xiaoyue").unwrap_err(),
            AddressError::MissingAt
        );
    }

    #[test]
    fn multiple_at_is_rejected_not_guessed() {
        // ⚠️ 取第一个或最后一个 @ 都是猜 —— 宁可报错
        assert_eq!(
            Address::parse("a@b@c.com").unwrap_err(),
            AddressError::MultipleAt
        );
    }

    #[test]
    fn empty_local_part_is_rejected() {
        assert_eq!(
            Address::parse("@legion.local").unwrap_err(),
            AddressError::EmptyLocalPart
        );
    }

    #[test]
    fn empty_domain_is_rejected() {
        assert_eq!(
            Address::parse("xiaoyue@").unwrap_err(),
            AddressError::EmptyDomain
        );
    }

    #[test]
    fn empty_channel_is_rejected() {
        assert_eq!(
            Address::parse("xiaoyue@.local").unwrap_err(),
            AddressError::EmptyChannel
        );
    }

    #[test]
    fn nested_local_channel_is_rejected() {
        // 本地通道只有一层 —— `b.c.local` 说明有别的东西混进来了
        let err = Address::parse("a@b.c.local").unwrap_err();
        assert!(matches!(err, AddressError::NestedChannel(_)), "got {err:?}");
    }

    #[test]
    fn dotless_public_domain_is_rejected() {
        assert_eq!(
            Address::parse("a@b").unwrap_err(),
            AddressError::DotlessDomain("b".to_string())
        );
    }

    #[test]
    fn whitespace_in_local_part_is_rejected() {
        let err = Address::parse("a b@qq.com").unwrap_err();
        assert!(matches!(err, AddressError::BadLocalPart(_)), "got {err:?}");
    }

    #[test]
    fn malformed_public_domain_is_rejected() {
        for bad in ["a@qq..com", "a@.qq.com", "a@qq.com."] {
            let err = Address::parse(bad).unwrap_err();
            assert!(matches!(err, AddressError::BadDomain(_)), "{bad} → {err:?}");
        }
    }

    // ───────────────── ⚠️ 这条钉住设计里那个已知的洞 ─────────────────

    /// **拼错的 `.local` 会被归到公网** —— 这是**如实的**，不是 bug。
    ///
    /// 解析器无法区分 `weixin.lcoal` 和真域名（`lcoal` 是个合法 TLD 的形状）。
    /// 所以「不许真发出去」必须由出站白名单兜住（切片 0-3）。
    ///
    /// ⚠️ 这条测试的作用不是「证明我们有救」，是**钉住当前行为**：
    /// 哪天有人想「让解析器聪明点」，会先撞到这里，被迫想清楚代价。
    #[test]
    fn typoed_local_suffix_falls_to_public() {
        let a = Address::parse("xuan@weixin.lcoal").unwrap();
        assert_eq!(a.scope(), Scope::Public, "后缀不是 .local，就是公网");
        assert_eq!(a.channel(), &Channel::Email);
        // ⇒ 出站白名单必须挡住它，否则真发出去且不可撤销
    }

    // ───────────────── 保留地址：user@legion.local（阶段四）─────────────────

    /// ⭐ 两条保留性质：`is_human()` 认它，且它**不是一个 agent**。
    ///
    /// 这两件事分开验：只验 `is_human()` 的话，一个把 `adia@legion.local`
    /// 也判成人的实现照样绿。
    #[test]
    fn only_the_reserved_user_address_is_human() {
        assert!(Address::parse("user@legion.local").unwrap().is_human());

        for not_human in [
            "adai@legion.local",  // 真 agent
            "user@weixin.local",  // 同名，但不是 legion 那条边
            "user@qq.com",        // 公网
            "users@legion.local", // 前缀近似
        ] {
            assert!(
                !Address::parse(not_human).unwrap().is_human(),
                "{not_human} 不是用户本人"
            );
        }
    }

    /// ⚠️ **大小写：这条守的是「同一封信不应有两副面孔」。**
    ///
    /// `local_part` 保留原样，而落库路走 `key()` 会小写归一：
    /// 同一封 `User@legion.local` 在 `post()` 里（大写形态）与 `read` 里
    /// （小写形态）都必须判成同一个人。
    /// 实现里写 `==` 而不是 `eq_ignore_ascii_case` 的话，
    /// `post()` 把它写成 `queued`、泵拿去投一个不存在的人 —— 每天 1440 次失败。
    #[test]
    fn human_check_is_case_insensitive_because_storage_normalizes() {
        let upper = Address::parse("User@legion.local").unwrap();
        assert_eq!(upper.local_part(), "User", "local_part 应该保留原样");
        assert_eq!(upper.key(), "user@legion.local", "落库形态是小写");
        assert!(upper.is_human(), "但判据必须认它 —— 不然落库前后不一致");
    }
}
