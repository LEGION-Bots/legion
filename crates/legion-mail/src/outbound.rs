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

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{OnceLock, RwLock};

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

// ─────────────── 运行时「域名 → 通道」路由 ───────────────

/// 上游自己带的域名 → 本机哪个通道能投。**进程级、运行时可写。**
///
/// ## 为什么不能从后缀推
///
/// [`Address::parse`] 的**唯一**判据是「后缀是不是 `.local`」：
///
/// | 地址 | scope | channel |
/// |---|---|---|
/// | `x@weixin.local` | Local | `Local("weixin")` |
/// | `x@im.wechat` | **Public** | **`Email`** |
///
/// iLink 真机给的 `from_user_id` 是 `o9cq…@im.wechat`（2026-11-29 实测）——
/// 它落进「公网邮件」那一格。于是两道闸全错：
///
/// - 闸 1 拿它当公网邮件拦（`PublicNotAllowed`）
/// - 闸 2 去白名单找 `"email"`，永远找不到（实际是 `"weixin"`）
///
/// ⇒ **后缀不是通道身份**。哪条路能投，只有 adapter 自己知道，
///   所以由 adapter 起成功后登记，见 [`register_domain_route`]。
///
/// ⚠️ **fail-closed**：没登记的域名走原来的后缀推断，不自动放行。
static DOMAIN_ROUTES: OnceLock<RwLock<BTreeMap<String, String>>> = OnceLock::new();

fn domain_routes() -> &'static RwLock<BTreeMap<String, String>> {
    DOMAIN_ROUTES.get_or_init(|| RwLock::new(BTreeMap::new()))
}

/// adapter 起成功后调：**这个域名归我投**。
///
/// 判据是「adapter 真的起来了」，不是配置文件里手写一行 install ——
/// 手写会有「登记了但没人投」的状态：闸放行、信落库、然后永远躺在 `queued`，
/// 而日志里一个字都没有（就是 #1206 撞上的那一格）。
///
/// 企业微信 / 飞书 / telegram 以后就是这里多一行，不改地址解析。
pub fn register_domain_route(domain: &str, channel: &str) {
    let mut w = domain_routes().write().unwrap_or_else(|e| e.into_inner());
    w.insert(domain.trim().to_ascii_lowercase(), channel.to_string());
}

/// adapter 放下时调。返回它之前登记的是什么。
pub fn unregister_domain_route(domain: &str) -> Option<String> {
    let mut w = domain_routes().write().unwrap_or_else(|e| e.into_inner());
    w.remove(&domain.trim().to_ascii_lowercase())
}

/// 这个域名的信该交给哪个通道。没登记 ⇒ `None`（调用方退回后缀推断）。
pub fn channel_for_domain(domain: &str) -> Option<String> {
    let r = domain_routes().read().unwrap_or_else(|e| e.into_inner());
    r.get(&domain.trim().to_ascii_lowercase()).cloned()
}

/// 一个收件地址**该由哪条通道投** —— 跟 [`OutboundPolicy::check`] 闸 2 同一个判据。
///
/// 两条路：运行时的域名路由（`im.wechat` → `weixin`）优先；没登记就退回后缀推断
/// （`x@weixin.local` → `weixin`、`x@telegram.local` → `telegram`）。
///
/// ## 谁在用
///
/// 出站循环按它筛「哪些地址归我这条 adapter」—— 多通道并存时每条循环只碰自己的
/// 地址（#1229）。以前只有一条 weixin 循环，「不管地址是谁的一起发」侥幸没出事；
/// 加第二条的那一刻就会**两边都抢所有信**（同一封被两条循环各发一遍）。
///
/// ⚠️ 别拿 `Address::channel()` 顶替它：`o9cq…@im.wechat` 按后缀是 `Email`，
/// 实际投它的是 `weixin`（`channel_for_domain` 的文档就是讲这条）。
pub fn channel_of_address(to: &Address) -> String {
    channel_for_domain(to.domain()).unwrap_or_else(|| to.channel().as_str().to_string())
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

/// 域内收件人的**在册名单来源**。
///
/// ⚠️ **每次 `check` 现调一次，不是快照。** 建 agent / 删 agent 之后不用重启进程。
///
/// 用闭包不用 `Arc<dyn ProfileStore>`：`ProfileStore` 不满足 `Send + Sync`
/// （它服务单线程装配路径），而这里只需要「列一下名字」一个能力。
/// 同一个判据在 `legion-ides::sensing_sources` 已经立过。
///
/// ## 它答的是「**房间在**」，不是「**人在**」
///
/// 名单的生产来源是 `~/.legion/profiles/` 下的**目录名**。
/// `fs_profile_store.rs:269` 写死了：「目录名 = agent 标识（**不解析 config.toml**）」，
/// 只跳过 `.` 开头的目录。
///
/// ⇒ 一个**空的 / 坏的 / 废弃的**目录照样算在册。
///
/// 这不妨碍本闸的目的（建一个空目录比发一封信费劲），
/// 但**别拿它当 agent 存活检查** —— 那会变成又一个「看起来在检查其实没检查」。
/// 要判「人在不在」得去读 `config.toml`，是另一件事、另一张单。
///
/// 返回 `Err` 的含义是**读不到**，不是**没有人** —— 两者必须分开，
/// 见 [`OutboundError::RosterUnavailable`]。
pub type LocalRoster = std::sync::Arc<dyn Fn() -> Result<BTreeSet<String>, String> + Send + Sync>;

/// 出站策略 = 通道注册表 + 公网白名单 + 域内在册名单。
///
/// ```text
/// let mut p = OutboundPolicy::safe_default();      // legion 通，公网全拒
/// p.channels_mut().install(Channel::WEIXIN);       // 装上微信 adapter
/// p.allow_address(&Address::parse("xuan@qq.com")?)?;  // 显式授权一个人
/// p.check(&Address::parse("xiaoyue@legion.local")?)?; // ✅ 域内默认通
/// p.check(&Address::parse("xuan@weixin.lcoal")?)?;    // ❌ PublicNotAllowed
/// ```
pub struct OutboundPolicy {
    channels: ChannelRegistry,
    public_rules: Vec<AllowRule>,
    /// ⚠️ **`None` = 域内收件人不校在册**（fail-open）。
    ///
    /// 只有拿不到 profiles 的地方才允许这样（纯单测 / 探针）。
    /// 生产装配点必须 [`with_local_roster`](Self::with_local_roster)，
    /// 否则 `t1@legion.local` 这种写错的名字照样能落库、然后空转到天荒地老（#1182）。
    ///
    /// `None` 时的每一次 `check` 都会 `warn!` —— 让 fail-open 有声响，不静默。
    local_roster: Option<LocalRoster>,
}

impl std::fmt::Debug for OutboundPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // ⚠️ 手写不用 derive：`LocalRoster` 是 `Arc<dyn Fn>`，没有 `Debug`。
        f.debug_struct("OutboundPolicy")
            .field("channels", &self.channels)
            .field("public_rules", &self.public_rules)
            .field(
                "local_roster",
                &if self.local_roster.is_some() {
                    "Some(<fn>)"
                } else {
                    "None (域内不校在册)"
                },
            )
            .finish()
    }
}

// ⚠️ 只 `Clone`，**不 `PartialEq`** —— 两个 `Arc<dyn Fn>` 相不相等没有意义，
//    写一个永远返回 true/false 的 `PartialEq` 只会让人误以为它在比较策略。
//    clone 要它是真的：`LegionSendMsgTool` 会把它搬进工具实例。
impl Clone for OutboundPolicy {
    fn clone(&self) -> Self {
        Self {
            channels: self.channels.clone(),
            public_rules: self.public_rules.clone(),
            local_roster: self.local_roster.clone(),
        }
    }
}

impl OutboundPolicy {
    /// 指定注册表，公网白名单为空（= 公网全拒）。
    pub fn new(channels: ChannelRegistry) -> Self {
        Self {
            channels,
            public_rules: Vec::new(),
            local_roster: None,
        }
    }

    /// **安全默认** —— `legion` 通道通着，公网一个人都不放。
    ///
    /// 期 0 用它：agent ↔ agent 能跑，全部外发被挡住。
    ///
    /// ⚠️ **它不校域内在册名单**（`local_roster` 是 `None`）。
    /// 生产装配点必须再接 [`with_local_roster`](Self::with_local_roster)，
    /// 否则写错名字的域内地址会静默落库 —— 见 `local_roster` 字段注释与 #1182。
    pub fn safe_default() -> Self {
        Self::new(ChannelRegistry::with_builtins())
    }

    /// 接上**域内在册名单** —— 第三个参数，`legion.local` 的 `local_part` 必须在里面。
    ///
    /// 没接时（[`safe_default`](Self::safe_default)）：`t1@legion.local`
    /// 这种名字能通过两道闸、落库、然后每分钟重试一次、无穷无尽（#1182）。
    pub fn with_local_roster(mut self, roster: LocalRoster) -> Self {
        self.local_roster = Some(roster);
        self
    }

    /// 现在接上在册名单了吗（给守护测试与诊断用）
    pub fn has_local_roster(&self) -> bool {
        self.local_roster.is_some()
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
        // 这个域名有没有**活着的 adapter** 认领它。`None` ⇒ 退回后缀推断。
        //
        // ⚠️ 它比 `to.channel()` 准：`x@im.wechat` 被后缀判成 `Channel::Email`，
        //    而实际投它的是 weixin adapter。后缀只是语法，不是通道身份。
        let routed = channel_for_domain(to.domain());

        // ── 闸 1：授权（只对公网）──
        //
        // ⚠️ `.local` 跳过这一闸，见模块注释：没有代码路径能把 `*.local`
        //    交给 SMTP，那条边根本没接。
        //
        // ⚠️ **有 adapter 认领的域名也跳过**。白名单拦的是「往任意外部邮箱发信」，
        //    而 `x@im.wechat` 不是邮箱 —— 它是 adapter 的地址空间，发给谁是
        //    adapter 的事。它的可达性由闸 2 管（adapter 在不在），不是由白名单管。
        if to.scope() == Scope::Public && routed.is_none() && !self.is_public_allowed(to) {
            return Err(OutboundError::PublicNotAllowed(to.key()));
        }

        // ── 闸 2：可达 ──
        //
        // 两条通路合起来才算「可达」：
        //   ① 白名单里显式 install 过（配置层）
        //   ② 有活着的 adapter 登记了这个域（运行时事实）
        //
        // ② 不能省：`register_domain_route` 的语义就是「我起来了、这个域归我」，
        // 那时白名单里没有它才是正常的（没人手写 install 过）。
        let name = channel_of_address(to);
        if !self.channels.is_installed(&name) && routed.is_none() {
            let mut installed: Vec<String> = self
                .channels
                .installed()
                .iter()
                .map(|s| s.to_string())
                .collect();
            if let Some(r) = &routed {
                if !installed.contains(r) {
                    installed.push(r.clone());
                }
            }
            return Err(OutboundError::ChannelNotInstalled {
                channel: name,
                installed,
            });
        }

        // ── 闸 3：域内有没有这个人 ──
        //
        // ⚠️ 必须在前两道之后：名字写错也得好通道已经装对了才能判断。
        self.check_local_roster(to)?;

        Ok(())
    }

    /// 域内那扇门：`legion.local` 的 `local_part` 必须在册。
    ///
    /// ## 前两道是**策略**，这道是**事实**
    ///
    /// | 闸 | 问什么 | 类型 |
    /// |---|---|---|
    /// | 闸 1 授权 | 这个人我认不认 | 策略（配置）|
    /// | 闸 2 可达 | 这条路通不通 | 策略（装没装）|
    /// | **闸 3 在册** | **磁盘上有没有这个房间** | **事实** |
    ///
    /// 塞在同一个 `check()` 里没问题，但**它们失效后的动作完全不同**，
    /// 所以不合并成一个 `Denied`（同模块注释「两道闸是两件事」那条家族病）。
    ///
    /// ## 为什么不和闸 2 混成一闸
    ///
    /// 闸 2 问「这条路通不通」，本闸问「这个人有没有」。失效后的动作完全不同：
    /// 前者去装 adapter，后者去查名字写错了还是 agent 真没了。
    ///
    /// ## 只盖 `legion.local`
    ///
    /// 其他通道（`xxx@weixin.local`）本地无法知道那个人存不存在，只能等投递失败。
    /// 那半边靠 attempts 上限兜（#1182）。
    ///
    /// ## 大小写 —— **跟 `key()` 走，不跟 `local_part()` 走**
    ///
    /// `Address::local_part` 保留原样（它的注释说「大小写写错了就该报错不该纠正」），
    /// 但**那一条在本路径上已经被下游绕开了**：
    ///
    /// ```text
    /// post.rs:820   params![message_id, r.addr.key(), r.role.as_str()]
    ///               ⇒ mail_recipient.addr 存的是**小写归一后的形态**
    /// ```
    ///
    /// ⇒ `ADE@legion.local` 落库后变成 `ade@legion.local`，
    /// `agent_id_of` 拿到的是小写，**它能投出去**。
    /// 闸如果比它更严，就是拦了一封本来能到的信 —— 严也严错了方向。
    ///
    /// ⚠️ 这是一条**已有的不一致**（`local_part` 说原样，落库路却归一），
    /// 不在本单修，但要标出来。
    fn check_local_roster(&self, to: &Address) -> Result<(), OutboundError> {
        if !to.channel().is_legion() {
            return Ok(()); // `legion` 以外的本地通道不归这道门管
        }

        // ⭐ **用户本人是保留地址，放行（阶段四）。**
        //
        // 这道闸问的是「磁盘上有没有这个房间」（见方法注释：闸 3 是**事实**）。
        // `user@legion.local` 背后确实没有任何一个 profile 目录 —— 但那不是
        // 「这个人没了」，而是「这个人从来就不是 agent」。
        //
        // 不放行的话，症状是：todo 派活通知永远发不出去，而错在哪里看不出来
        // （闸只报 NotInRoster，而「user 本来就不该在册」这个事实在日志里没有位置）。
        //
        // ⚠️ **只放行这一个串**。不能因为「user 不在册也放行」就顺手把闸画宽 ——
        //    `adia@legion.local`（打错一个字母）仍然必须被拦，
        //    那正是 `#1182` 要防的事。两条判据分得很清：
        //    前者是**保留地址**，后者是**名字写错**。
        if to.is_human() {
            return Ok(());
        }

        let Some(roster_fn) = &self.local_roster else {
            // ⚠️ fail-open，但**不静默**：每个进程只喊一次，不刷屏。
            //    喊的理由：这种状态下写错名字会重演 #1182（落库 + 空转）。
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| {
                tracing::warn!(
                    target: "legion::mail::outbound",
                    "域内收件人**没有在册校验**（OutboundPolicy::local_roster 为 None）。\
                     写错一个名字就能落库并无限重试（#1182）。\
                     生产装配点请接 OutboundPolicy::with_local_roster。"
                );
            });
            return Ok(());
        };

        // ⭐⭐ **`list()` 失败 ⇒ fail-closed，往"响"的那边倒。**
        //
        // 两个方向都错，但错法不等价：
        //
        // | 方向 | 后果 |
        // |---|---|
        // | fail-open（读不到就放行）| **又一个永远的绿** —— 跟没这道闸一样，而且看不出 |
        // | fail-closed（读不到就拒发）| 邮局静不下来，但**发件人当场看得见** |
        //
        // 往前者倒，闸可以靠「让名单读失败」绕过；往后者倒，代价是本机读目录坏了时
        // 发不了内部信 —— 而那本来就是个罕见事件，且路的是 `bail!`，
        // 不像投递失败那样静默躺在 `last_error` 里。
        //
        // 同一根判据：**失败要往"响"的那边倒，不往"静"的那边倒。**
        let roster = roster_fn().map_err(|reason| OutboundError::RosterUnavailable { reason })?;
        // ⭐ 跟 `Address::key()` 同一个口径（见方法注释「大小写」）
        if roster.contains(&to.local_part().to_ascii_lowercase()) {
            return Ok(());
        }

        // ⚠️ 把名单带出去。跟 `ChannelNotInstalled.installed` 同一个理由：
        //    warn 日志不给上下文的话，排查时还得自己去翻 profiles 目录 —— 而那一刻不是本人。
        Err(OutboundError::NotInRoster {
            key: to.to_string(),
            roster: roster.into_iter().collect(),
        })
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
    /// 域内收件人**不在册** —— 名字写错了，或者那个 agent 已经不在了
    ///
    /// ⚠️ 跟 [`ChannelNotInstalled`](Self::ChannelNotInstalled) 必须分开：
    /// 那个是「路没接」，这个是「人没有」。混成一个值之后日志里分不清。
    NotInRoster {
        /// 被拒的地址（原样，含大小写 —— 大小写也可能是错因）
        key: String,
        /// 在册的都有谁（字典序）。同上：让日志自己说清
        roster: Vec<String>,
    },
    /// 在册名单**读不到** —— 磁盘坏了 / 目录权限不对
    ///
    /// ⚠️ 宁可报错也不放行。放行等于闸可以靠「让名单读失败」绕过；
    /// 而真到这一步，下游 `submit` 也一定交不出去（找不到 agent），
    /// 早报清楚比落库后空转好。
    RosterUnavailable { reason: String },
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
            Self::NotInRoster { key, roster } => {
                // ⚠️ 把名字框出来：`t1@legion.local` 和 `ti@legion.local`（字母 i vs 数字 1）
                //    肉眼几乎看不出——而它是这张单里事故的真实形状。
                let have = if roster.is_empty() {
                    "一个 agent 都没有".to_string()
                } else {
                    roster.join(" / ")
                };
                write!(
                    f,
                    "出站被拒：{key} 不在册（这台机器上没有这个 agent）。\
                     在册的是：{have}"
                )
            }
            Self::RosterUnavailable { reason } => write!(
                f,
                "出站被拒：域内在册名单**读不到**（{reason}）—— \
                 不是「没有这个人」，是名单本身读不出来。去查 profiles 目录"
            ),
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

    /// #1062 判据 4 的另一半：**授信名单 ≠ 发信许可**。
    ///
    /// 原文那条「没登记的外部地址仍被 `PublicNotAllowed` 拒」已经被上面
    /// `public_address_is_rejected_by_default` 覆盖了。这一条守的是更危险的那半边：
    /// **登记了也发不出去**。
    ///
    /// 为什么值得单独守：`mail_contact`（这个人我认识）和出站白名单（这个地址可以发）
    /// 长得像同一件事。后来者把 `trust::resolve` 接进 `check` 当放行条件，
    /// 会让「登记过的人」自动变成「能往外发」—— 那是个静默的扩容，
    /// 而既有测试一条都不会红。
    ///
    /// 结构上它现在是恒真的（`check` 的签名里就没有连接池），所以这条是**防回归**，
    /// 不是负向验证过的判据 —— 红条件是「有人把 trust 表接进出站闸」。
    #[test]
    fn registration_never_grants_outbound_permission() {
        let addr = p("laopo@qq.com");
        let db = legion_core::db::Db::open_in_memory().unwrap();
        crate::schema::migrate(&db).unwrap();
        db.with(|c| {
            crate::trust::remember(c, &addr, "老婆", None, "2026-11-30T00:00:00Z").unwrap();
            // 前置：她**确实**被登记了。没有这一句，这条测试可能在测空气
            // ——「登记了照样拒」和「压根没登记所以拒」在断言上长得一样。
            assert_eq!(
                crate::trust::resolve(c, &addr),
                crate::trust::FromTrust::Registered {
                    label: "老婆".to_string()
                }
            );
            Ok(())
        })
        .unwrap();

        let mut policy = OutboundPolicy::safe_default();
        policy.channels_mut().install("email");
        assert_eq!(
            policy.check(&addr).unwrap_err(),
            OutboundError::PublicNotAllowed("laopo@qq.com".to_string()),
            "登记进通讯录不等于获得发信许可"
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
    fn adapter_domain_route_decides_reachability_not_suffix() {
        // 判据：**哪条路能投只有 adapter 自己知道**，不该从后缀推。
        //
        // 用只在本测试出现的域名 —— `DOMAIN_ROUTES` 是进程级的，
        // 拿 `im.wechat` 测会污染别的测试（cargo test 同进程并行）。
        const D: &str = "route-test.example";
        let addr = Address::parse(&format!("o9cq80yv5ZBbqGSbubDsA0Th88QE@{D}")).unwrap();

        // 前置条件：后缀推断给的是「公网邮件」，两道闸都按它判。
        assert_eq!(addr.scope(), Scope::Public);
        assert_eq!(addr.channel(), &Channel::Email);

        let policy = OutboundPolicy::safe_default();

        // 没登记 ⇒ 白名单先拦（先问授权，后问可达）。
        assert!(
            matches!(policy.check(&addr), Err(OutboundError::PublicNotAllowed(_))),
            "没登记的域必须 fail-closed"
        );

        // adapter 起来之后登记 ⇒ **同一份 policy 立刻放行**。
        // 这条是关键：判据读的是登记表的当前值，不是构造时的快照。
        register_domain_route(D, Channel::WEIXIN);
        assert_eq!(policy.check(&addr), Ok(()), "adapter 认领之后必须放行");

        // 收回 ⇒ 重新拦。
        assert_eq!(
            unregister_domain_route(D),
            Some(Channel::WEIXIN.to_string())
        );
        assert!(policy.check(&addr).is_err(), "收回之后必须重新拦");
    }

    #[test]
    fn domain_route_is_case_insensitive_and_trimmed() {
        // 上游给的域大小写不确定（`im.wechat` 小写，但不能指望）。
        register_domain_route("  Route-Case.Example  ", Channel::WEIXIN);
        assert_eq!(
            channel_for_domain("route-case.example"),
            Some(Channel::WEIXIN.to_string())
        );
        assert_eq!(
            channel_for_domain("ROUTE-CASE.EXAMPLE"),
            Some(Channel::WEIXIN.to_string())
        );
        unregister_domain_route("route-case.example");
        assert_eq!(channel_for_domain("route-case.example"), None);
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

    // ───────────────── 闸 3：域内在册（#1182）─────────────────

    /// 造一个固定的名单（不读盘）
    fn roster_of(names: &[&str]) -> crate::outbound::LocalRoster {
        let set: std::collections::BTreeSet<String> = names.iter().map(|s| s.to_string()).collect();
        std::sync::Arc::new(move || Ok(set.clone()))
    }

    /// 名单读不出来
    fn broken_roster(reason: &'static str) -> crate::outbound::LocalRoster {
        std::sync::Arc::new(move || Err(reason.to_string()))
    }

    fn policy_with_roster(names: &[&str]) -> OutboundPolicy {
        OutboundPolicy::safe_default().with_local_roster(roster_of(names))
    }

    #[test]
    fn in_roster_passes() {
        let policy = policy_with_roster(&["xiaoyue", "ade"]);
        assert_eq!(policy.check(&p("xiaoyue@legion.local")), Ok(()));
        assert_eq!(policy.check(&p("ade@legion.local")), Ok(()));
    }

    /// ⭐ **保留地址必须放行，而放行它不能连带放行错名字。**
    ///
    /// 两半写在一个测试里是因为它们是**同一条修改的两面**：
    /// 只要有人把闸图宽成「不在册也放」，后半条当场红；
    /// 只要有人把 `is_human()` 那个提前返回删了，前半条当场红。
    ///
    /// ⚠️ 前半条不能靠「`user` 恰好不在名单里但没报错」验 —— 那样一个
    /// 闸全开的实现也绿。所以名单里**明确不给** `user`，且断言 `Ok(())`。
    #[test]
    fn reserved_user_passes_while_typos_still_fail() {
        let policy = policy_with_roster(&["xiaoyue", "ade"]);

        // ① `user` 从来不在 profiles 目录里 —— 但它是保留地址，不是写错名字
        assert_eq!(
            policy.check(&p("user@legion.local")),
            Ok(()),
            "用户本人的地址不能因为『不在册』被挡 —— 它本来就不该在册"
        );

        // ② 只差一个字母的真错名字，仍然必须被拦（#1182）
        for typo in [
            "adia@legion.local",
            "users@legion.local",
            "use@legion.local",
        ] {
            assert!(
                matches!(
                    policy.check(&p(typo)),
                    Err(OutboundError::NotInRoster { .. })
                ),
                "{typo} 不在册，应该被拦"
            );
        }

        // ③ 大写形态也得放行 —— 落库路会归一，两道口径必须一致
        assert_eq!(policy.check(&p("User@legion.local")), Ok(()));
    }

    #[test]
    fn not_in_roster_is_rejected_with_the_list() {
        // ⭐ #1182 的真实形状：`t1` 不是这台机器上的 agent
        let policy = policy_with_roster(&["xiaoyue", "ade"]);
        let err = policy.check(&p("t1@legion.local")).unwrap_err();
        match &err {
            OutboundError::NotInRoster { key, roster } => {
                assert_eq!(key, "t1@legion.local");
                assert_eq!(roster, &vec!["ade".to_string(), "xiaoyue".to_string()]);
            }
            other => panic!("应该是 NotInRoster，实际：{other:?}"),
        }
        // 报错文案必须把「在册的有谁」带出去 —— 否则排查时还得自己翻目录
        let msg = err.to_string();
        assert!(msg.contains("不在册"), "{msg}");
        assert!(msg.contains("xiaoyue"), "{msg}");
    }

    #[test]
    fn roster_is_read_on_every_check_not_snapshotted() {
        // ⚠️ 建 agent / 删 agent 之后不该要重启进程
        use std::sync::atomic::{AtomicBool, Ordering};
        let has_new = std::sync::Arc::new(AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&has_new);
        let roster: crate::outbound::LocalRoster = std::sync::Arc::new(move || {
            let mut s = std::collections::BTreeSet::new();
            s.insert("xiaoyue".to_string());
            if flag.load(Ordering::SeqCst) {
                s.insert("brand_new".to_string());
            }
            Ok(s)
        });
        let policy = OutboundPolicy::safe_default().with_local_roster(roster);

        assert!(matches!(
            policy.check(&p("brand_new@legion.local")).unwrap_err(),
            OutboundError::NotInRoster { .. }
        ));
        has_new.store(true, Ordering::SeqCst);
        assert_eq!(policy.check(&p("brand_new@legion.local")), Ok(()));
    }

    #[test]
    fn broken_roster_is_an_error_not_a_pass() {
        // ⚠️ 关键一格：名单读不到 ≠ 没有人。
        //    放行的话，闸可以靠「让名单读失败」绕过 —— 那就回到 #1182 了。
        let policy = OutboundPolicy::safe_default().with_local_roster(broken_roster("盘坏了"));
        let err = policy.check(&p("xiaoyue@legion.local")).unwrap_err();
        assert!(
            matches!(&err, OutboundError::RosterUnavailable { reason } if reason == "盘坏了"),
            "{err:?}"
        );
        assert!(err.to_string().contains("读不到"), "{err}");
    }

    #[test]
    fn empty_roster_rejects_everyone_but_reports_it_honestly() {
        // 空集合 = 「这台机器上一个 agent 都没有」—— 跟「读不到」是两件事
        let policy = policy_with_roster(&[]);
        let err = policy.check(&p("xiaoyue@legion.local")).unwrap_err();
        assert!(matches!(err, OutboundError::NotInRoster { .. }));
        assert!(err.to_string().contains("一个 agent 都没有"), "{err}");
    }

    #[test]
    fn roster_gate_does_not_touch_other_channels() {
        // `legion` 以外的本地通道：本地无法知道那个人存不存在，这道闸不接
        let mut policy = policy_with_roster(&["xiaoyue"]);
        policy.channels_mut().install(Channel::WEIXIN);
        // weixin 装了 ⇒ 名字不在域内名单里也放行（同一格：闸 3 不越界）
        assert_eq!(policy.check(&p("xuan@weixin.local")), Ok(()));
        // gitea 没装 ⇒ 报的必须是**通道**，不是名单
        //   ⚠️ 这两条错混成一个值就分不清「路没接」和「人没有」
        assert!(matches!(
            policy.check(&p("xiaoyue@gitea.local")).unwrap_err(),
            OutboundError::ChannelNotInstalled { .. }
        ));
    }

    #[test]
    fn roster_gate_follows_key_normalisation_not_local_part() {
        // ⚠️ 这一条是施工时**自己扛出来**的：第一版闸用的是 `local_part()`（保留大小写），
        //    结果 `ADE@legion.local` 被拦 —— 而它其实能到：
        //    `post.rs:820` 入库用 `addr.key()`（小写归一），下游拿到的就是 `ade`。
        //
        //    闸比下游更严 = 拦了一封本来能到的信，严也严错了方向。
        let policy = policy_with_roster(&["xiaoyue"]);
        assert_eq!(
            policy.check(&p("Xiaoyue@legion.local")),
            Ok(()),
            "`key()` 归一小写 —— 闸该跟落库路同一个口径"
        );
    }

    #[test]
    fn safe_default_does_not_check_the_roster() {
        // ⚠️ 把这个 fail-open **固定成已知事实**，而不是靠记性。
        //    哪天 `safe_default` 真接上了名单，这条会红，提醒改掉它。
        let policy = OutboundPolicy::safe_default();
        assert!(!policy.has_local_roster());
        assert_eq!(policy.check(&p("t1@legion.local")), Ok(()));
    }

    #[test]
    fn with_local_roster_flips_has_local_roster() {
        // 给装配层的守护测试提供一个可靠的判据（`from_scope` 必须让它变 true）
        assert!(!OutboundPolicy::safe_default().has_local_roster());
        assert!(policy_with_roster(&["xiaoyue"]).has_local_roster());
    }

    #[test]
    fn clone_keeps_the_roster_connected() {
        // ⚠️ 工具实例是 clone 出来的 —— clone 掉链子等于闸静默失效
        let policy = policy_with_roster(&["xiaoyue"]);
        let cloned = policy.clone();
        assert!(cloned.has_local_roster());
        assert!(matches!(
            cloned.check(&p("t1@legion.local")).unwrap_err(),
            OutboundError::NotInRoster { .. }
        ));
    }
}
