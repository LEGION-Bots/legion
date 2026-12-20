//! 微信 iLink 通道 —— [`MailAdapter`] 的第一个**真**实现。
//!
//! 在这之前全仓只有一个 `FakeAdapter`。而「一个由契约作者写的 Fake 必然通过」
//! —— 那证明的是契约自洽，不是契约够用。这个 crate 是第一个拿外部世界
//! 来撞契约的东西。
//!
//! # 它是什么、不是什么
//!
//! ```text
//!   微信服务端
//!       │  HTTP 长轮询（实测：有消息 0.3s 秒回 / 没消息 18.2s 自己返回）
//!       ▼
//!   wechat-ilink::protocol::ILinkClient    ← 第三方，会讲协议（无状态单次请求）
//!       │  GetUpdatesResponse { ret, errcode, msgs, get_updates_buf, .. }
//!       ▼
//!   WeixinAdapter（本文件）                 ← 会翻译：错误分类 / 抽文本 / 拼地址 /
//!       │                                     去重 / 剥凭据 / 给游标
//!       ▼
//!   MailAdapter::poll → PollBatch          ← 邮局的语言
//! ```
//!
//! **client 在内层，不在外层之上**：不是 client 转发给 adapter，而是 adapter
//! 内部调用 client。`ILinkClient` 只会说协议，一个 `InboundItem` 都不认识。
//!
//! # 同步契约 × 异步传输（这个 crate 存在的主要理由）
//!
//! `MailAdapter` 是**纯同步**的（`legion-core` 故意不引 tokio），而 iLink 是
//! 异步 HTTP。解法照抄 `legion-ides` 同一个模式：**自带一个 runtime 做桥**
//! （见 `legion-ides/Cargo.toml:28-30`）。桥放在 [`ILinkTransport`] 里，
//! 不放在 `WeixinAdapter` 里 —— 那样测试就能换成假传输，不用真起 HTTP。
//!
//! ⚠️ 代价必须说清楚：`poll()` 会**阻塞最长约 45 秒**（服务端实测 18.2 秒
//!    一轮，SDK 内层超时 45 秒）。调用它的 tick 循环在这期间做不了别的事。
//!    这不是疏漏 —— 契约就是同步的，要改得先改契约。
//!
//! # 实测出来的六条硬约束（2026-11-28，真 token / 真消息）
//!
//! | # | 事实 | 落在哪 |
//! |---|---|---|
//! | 1 | 认证失败是 **HTTP 200** + `errcode:-14`，`raise_for_status` 不触发 | [`ILinkTransport`] 靠 SDK 的 `api_post`（它同时查 `errcode`/`ret`），[`WeixinAdapter::classify`] 认 `-14` |
//! | 2 | 两个端点两种成功字段：qrcode 用 `ret`、getupdates/sendmessage 用 `errcode` | SDK 已处理；本文件不自己解 JSON |
//! | 3 | 长轮询**有消息 0.3s 秒回，没消息 18.2s 自己返回**（4+2 个样本 18.2±0.1s） | [`SUSPICIOUS_ELAPSED`] |
//! | 4 | 游标是**纯 cursor 不是 pop**，给旧游标能重放 ⇒ 服务端无 ack，重试安全 | `poll` 的重拉语义 |
//! | 5 | `get_updates_buf` 里**原样嵌着 bot token**（base64 包 protobuf） | [`cursor::scrub`] |
//! | 6 | 损坏的游标**静默退化成一次正常空轮询**（`200` + 18.2s + 0 条） | `poll` 的脱敏自检 |
//!
//! # 已知的 fail-open（写在明处，不是漏了）
//!
//! `wechat-ilink` 的 `get_updates` 在**内层 45 秒超时时返回 `Ok(空批次)`**
//! （`protocol.rs:216-220`）。也就是说「网断了」会长得跟「今天没人找我」一样。
//! 本文件用**耗时**把这格补回来：空批次但耗时 ≥ [`SUSPICIOUS_ELAPSED`]
//! ⇒ 判 `Retryable` 而不是「没消息」。这是启发式，不是硬判据 ——
//! 它只能分开「18 秒的正常空轮询」和「45 秒的超时」，分不开「服务端某天
//! 真的 hold 了 40 秒」。

mod config;
mod cursor;
mod login;
mod translate;

pub use config::{
    parse_base_url, WeixinConfig, BASE_URL_FILE_NAME, DEFAULT_BASE_URL, TOKEN_FILE_NAME,
};
pub use cursor::{contains_credential, scrub};
pub use login::{classify, LoginClient, LoginCredentials, PollOutcome, QrTicket, QR_BASE_URL};
pub use translate::{inbound, inbound_with, UPSTREAM_DOMAIN, WEIXIN_DOMAIN};

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use legion_mail::adapter::{
    AdapterError, AdapterStatus, Cursor, InboundItem, MailAdapter, Need, OutboundItem, PollBatch,
    SendReceipt,
};
use legion_mail::{Address, Channel};
use md5::Digest;
use rand::Rng;
use serde_json::Value;
use wechat_ilink::cdn::CdnClient;
use wechat_ilink::crypto;
use wechat_ilink::protocol::{
    build_cdn_upload_url, build_text_message_with_client_id, GetUpdatesResponse,
    GetUploadUrlParams, ILinkClient, CDN_BASE_URL,
};
use wechat_ilink::types::CDNMedia;
use wechat_ilink::WechatIlinkError;

/// 一次 `poll` 里最多收多少条。
///
/// **定得很大是有意的**：截断的代价是丢信（契约要求「给的是这一批末尾的位置」，
/// 而上游只给一个 `get_updates_buf`，截断后拿不到「第 N 条之后」的位置）。
/// iLink 是私聊通道，一次真给上万条说明游标坏了 —— 那时候该看日志，
/// 而不是静默截断。
const MAX_ITEMS_PER_BATCH: usize = 10_000;

/// 空批次 + 耗时超过这个值 ⇒ 判可疑，报 `Retryable`。
///
/// 依据：正常空轮询实测 18.2 秒（4+2 个样本，18.17–18.30），SDK 内层超时 45 秒。
/// 取 40 秒留了 2 倍余量，又不至于把 45 秒的超时放过去。
const SUSPICIOUS_ELAPSED: Duration = Duration::from_secs(40);

/// `context_token` 缓存的容量上限。
///
/// 只活在内存里（不落库 —— 凭据级的东西不进 SQLite）。超出就整体清空重攒，
/// 比实现 LRU 简单，代价是极偶发地「要多收一条消息才能回复某人」。
const CONTEXT_CACHE_CAP: usize = 256;

// ─────────────────────── 传输层（可替换） ───────────────────────

/// adapter 需要的那两项传输能力。
///
/// 抽这一层不是为了「可测试」这个泛泛的理由，是因为一个具体的教训：
/// **`FakeAdapter` 只证明契约自洽，不证明契约够用。** 而如果把 adapter 直接
/// 焊死在 `ILinkClient` 上，那 adapter 自己的逻辑（错误分类、游标剥离、
/// 去重、截断）就只能靠真网测 —— 而那些分支里有几条（超时被吞、4xx、
/// 限流）在真网上**造不出来**。
///
/// ⚠️ 但它仍然只是**更靠近真实现的假货**，不是真实现。真实现那半由
///    `wechat-ilink` 自己的 111 条测试 + 2026-11-28 的实测覆盖。
pub trait Transport: Send + Sync {
    fn get_updates(
        &self,
        base_url: &str,
        token: &str,
        cursor: &str,
    ) -> Result<GetUpdatesResponse, WechatIlinkError>;

    fn send_message(
        &self,
        base_url: &str,
        token: &str,
        msg: &Value,
    ) -> Result<Value, WechatIlinkError>;

    /// 下载 + 解密一条 CDN 媒体（#1336 阶段 D）。
    ///
    /// ⚠️ 这是 **adapter 内部**的注入点（测试用假货替掉网络）——
    /// `MailAdapter` 那个契约**没加方法**（#1336 §三末：「没有新方法，就没有地方能忘了实现」）。
    fn download_media(
        &self,
        media: &CDNMedia,
        aes_key_override: Option<&str>,
    ) -> Result<Vec<u8>, WechatIlinkError>;

    /// 上传一条出站媒体，返回可放进 item 的 CDNMedia 引用（#1336 阶段 E）。
    ///
    /// ⚠️ 整条链（随机 aes key → AES-128-ECB 加密 → md5 → getuploadurl →
    ///    CDN POST → 取 x-encrypted-param）**封装在这里**，是 adapter **内部**注入点。
    ///    测试用假货替掉，`MailAdapter` 契约不加方法（#1336 §三末）。
    ///    真实现复刻 `wechat-ilink` 的 `bot::cdn_upload`（协议层，不是 bot 的游标状态机）。
    ///
    /// `media_type` 用 proto 的 i32（1 Image / 3 File / 4 Voice / 2 Video）——
    /// ⚠️ 跟消息 item 的 `type` **顺序不同**，别复用（A 闸门 wire 事实）。
    fn upload_media(
        &self,
        base_url: &str,
        token: &str,
        data: &[u8],
        to_user_id: &str,
        media_type: i32,
    ) -> Result<CDNMedia, WechatIlinkError>;
}

/// 真传输：`wechat-ilink` 的 `protocol::ILinkClient` + 一个自带 runtime。
///
/// ⚠️ **只用它的 `protocol` 层**（无状态单次请求），不用 `bot::WechatIlinkClient`。
///    后者的 `bot.rs:767` 拿到 `get_updates_buf` 就立刻推进内层游标，而契约要求
///    「`next_cursor` 返回后还没生效，邮局落库成功才写库，中途崩了要能重拉」。
///    缝起来就是静默丢信：库里游标没动、它内部已经跑到前面了，日志全绿。
pub struct ILinkTransport {
    rt: tokio::runtime::Runtime,
    client: ILinkClient,
    /// 下载媒体用的低层客户端（#1336 阶段 D）—— `CdnClient` 是 SDK 给的
    /// 「你自己驱动 get_updates 时按需下载某一条」的那块（它自己的文档说的）。
    cdn: CdnClient,
}

impl ILinkTransport {
    pub fn new() -> Result<Self, AdapterError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("legion-mail-weixin")
            .build()
            .map_err(|e| AdapterError::Fatal {
                detail: format!("建 tokio runtime 失败：{e}"),
            })?;
        Ok(Self {
            rt,
            client: ILinkClient::new(),
            cdn: CdnClient::new(),
        })
    }
}

impl Transport for ILinkTransport {
    fn get_updates(
        &self,
        base_url: &str,
        token: &str,
        cursor: &str,
    ) -> Result<GetUpdatesResponse, WechatIlinkError> {
        self.rt
            .block_on(self.client.get_updates(base_url, token, cursor))
    }

    fn send_message(
        &self,
        base_url: &str,
        token: &str,
        msg: &Value,
    ) -> Result<Value, WechatIlinkError> {
        self.rt
            .block_on(self.client.send_message(base_url, token, msg))
    }

    fn download_media(
        &self,
        media: &CDNMedia,
        aes_key_override: Option<&str>,
    ) -> Result<Vec<u8>, WechatIlinkError> {
        self.rt.block_on(self.cdn.download(media, aes_key_override))
    }

    fn upload_media(
        &self,
        base_url: &str,
        token: &str,
        data: &[u8],
        to_user_id: &str,
        media_type: i32,
    ) -> Result<CDNMedia, WechatIlinkError> {
        // 复刻 `wechat-ilink::bot::cdn_upload`（协议层，不碰 bot 的游标状态机）。
        let aes_key = crypto::generate_aes_key();
        let ciphertext = crypto::encrypt_aes_ecb(data, &aes_key);

        let mut filekey_buf = [0u8; 16];
        rand::rng().fill_bytes(&mut filekey_buf);
        let filekey = hex::encode(filekey_buf);
        let raw_md5 = hex::encode(md5::Md5::digest(data));

        let params = GetUploadUrlParams {
            filekey: filekey.clone(),
            media_type,
            to_user_id: to_user_id.to_string(),
            rawsize: data.len(),
            rawfilemd5: raw_md5,
            filesize: ciphertext.len(),
            thumb_rawsize: None,
            thumb_rawfilemd5: None,
            thumb_filesize: None,
            no_need_thumb: true,
            aeskey: crypto::encode_aes_key_hex(&aes_key),
        };

        let upload_resp = self
            .rt
            .block_on(self.client.get_upload_url(base_url, token, &params))?;
        let upload_url = upload_resp
            .upload_full_url
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(str::to_string)
            .or_else(|| {
                upload_resp
                    .upload_param
                    .as_deref()
                    .filter(|v| !v.is_empty())
                    .map(|p| build_cdn_upload_url(CDN_BASE_URL, p, &filekey))
            })
            .ok_or_else(|| {
                WechatIlinkError::Media(
                    "getuploadurl 既没给 upload_full_url 也没给 upload_param".into(),
                )
            })?;

        let encrypt_query_param = self
            .rt
            .block_on(self.client.upload_to_cdn(&upload_url, &ciphertext))?;

        Ok(CDNMedia {
            encrypt_query_param: Some(encrypt_query_param),
            aes_key: Some(crypto::encode_aes_key_base64(&aes_key)),
            encrypt_type: Some(1),
            full_url: None,
        })
    }
}

// ─────────────────────── 健康 ───────────────────────

/// adapter 自己对自己健康的判断。**只在 `poll`/`send` 之后更新** ——
/// `status()` 不许发起网络请求（它是被高频调用的状态查询）。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Health {
    /// 从没成功过、也没有确定的坏消息。
    Untested,
    Ready,
    NeedLogin {
        detail: String,
    },
    NeedReauth {
        detail: String,
    },
    Broken {
        detail: String,
    },
}

impl Health {
    fn detail(&self) -> &str {
        match self {
            Health::Untested => "尚未成功拉取过（配置看起来齐全）",
            Health::Ready => "已连上",
            Health::NeedLogin { detail }
            | Health::NeedReauth { detail }
            | Health::Broken { detail } => detail,
        }
    }
}

// ─────────────────────── adapter ───────────────────────

/// adapter 的**可变**部分。
///
/// 入站与出站是两个 [`WeixinAdapter`] 实例，底下是**同一份** `AdapterState`
/// —— 见 [`WeixinAdapter::share_state`]。
///
/// ## 为什么非得拆出来
///
/// `poll` 的 `getupdates` 一次要占 18.2 秒（2026-11-29 实测，两轮 18.54s / 18.12s），
/// 而 `send` 是毫秒级的 HTTP。两个动作挤在同一个 `&mut self` 后面 ⇒
/// 出站不是「慢」，是**可能永远抢不到锁**：入站长轮询一轮接一轮，中间
/// 没有一段「保证会放锁」的窗口，公平性不成立。
///
/// 所以锁只包住**读改这几行内存**，绝不包住网络调用。
struct AdapterState {
    health: Health,
    /// `OutboundItem.message_id` → 已经发成功的那张回执。
    ///
    /// ⚠️ **进程内**。重启就空 —— 契约要求的是「重投不重发」，而重投发生在
    /// 同一个进程的泵里（落库成功、推队列失败那种窗口）。跨进程去重由
    /// 邮局自己的 `mail_message` 状态机负责，不是 adapter 的责任。
    sent: HashMap<String, SendReceipt>,
    /// `OutboundItem.message_id` → （已发出去几段，最后那段的 `message_id`）。
    ///
    /// 分段发（#1675）才用得上：有附件时一封会拆成「正文一条 text message +
    /// 每条附件一条 media message」（iLink 拒收 text item 和 media item 混着的
    /// `item_list`）。中途失败后重投**从断点续** —— 不把已经发出去的段重发一遍
    /// （否则一句 caption 会被刷成 20 条）。
    ///
    /// ⚠️ 跟 `sent` 一样是**进程内**的；全部段落发完 ⇒ 写 `sent` + 删这里。
    sent_parts: HashMap<String, (usize, String)>,
    /// `from_user_id` → 最近一条消息的 `context_token`。出站要用它
    /// （官方文档：回复必须回传）。实测裸发也能到，所以是「有就带」。
    context: HashMap<String, String>,
    /// **小写归一后的地址 → 上游给的原始形态**。
    ///
    /// ## 为什么非得记这一张表
    ///
    /// 邮局落库用 `Address::key()`（`address.rs:233`），它把 local part
    /// **无条件小写化**：`o9cq80yv5ZBbqGSbubDsA0Th88QE` 落库后变成
    /// `o9cq80yv5zbbbqgsbubdsa0th88qe`。
    ///
    /// 而微信的 openid 是 **大小写敏感** 的（它是 base64 类编码，
    /// `Z`/`G`/`S` 这些字母都是信息）。出站时若拿库里的小写去发，
    /// 运气不好就是「发给了一个不存在的号」—— 或更糟，发给了另一个人。
    ///
    /// ⇒ **入站时把原始形态记下来，出站时还原**。这是唯一一个不碰邮局
    ///   落库语义、也不给上游 id 编码的做法。
    ///
    /// ⚠️ 进程内缓存，重启就空。空的时候出站用库里的小写形态
    ///    （并留一条 `warn`）—— 那个情况下真发失败了上游会报错，不会静默。
    known_ids: HashMap<String, String>,
}

pub struct WeixinAdapter {
    transport: Arc<dyn Transport>,
    cfg: WeixinConfig,
    state: Arc<Mutex<AdapterState>>,
    /// 「空批次但耗时超过这个值 ⇒ 判可疑」的阈值。
    ///
    /// 生产恒为 [`SUSPICIOUS_ELAPSED`]（40s）。**可写不是因为可配，是因为**
    /// 那个分支（SDK 把 45s 超时吞成空批次）在测试里没法真等 40 秒 ——
    /// 不可测的分支等于没有分支。
    ///
    /// ⚠️ 它不进 `AdapterState`：它是构造参数，运行期只读，没有共享的需求。
    suspicious_elapsed: Duration,
}

impl WeixinAdapter {
    /// 生产构造：真的会连网。
    pub fn new(cfg: WeixinConfig) -> Result<Self, AdapterError> {
        let transport = ILinkTransport::new()?;
        Ok(Self::with_transport(cfg, Box::new(transport)))
    }

    /// 注入传输（测试注入点）。
    ///
    /// ⚠️ 装配层**不该**用它 —— 那是测试和「将来接别的传输」用的口子。
    pub fn with_transport(cfg: WeixinConfig, transport: Box<dyn Transport>) -> Self {
        // token 空 = 没登录过。这是**状态**不是失败（扫码是人在环的常态）。
        let health = if cfg.token.trim().is_empty() {
            Health::NeedLogin {
                detail: format!(
                    "没有 bot token —— 需要扫码登录后写进 {}",
                    config::TOKEN_FILE_NAME
                ),
            }
        } else if cfg.base_url.trim().is_empty() {
            // 契约里 `Need::Config` 的场景：改配置，不是重试能好的。
            // 走 `Retryable` 会变成「一直重试、永远失败、日志全是网络错」。
            Health::Broken {
                detail: "base_url 是空的 —— 先修配置，重试无用".to_string(),
            }
        } else {
            Health::Untested
        };
        Self {
            transport: Arc::from(transport),
            cfg,
            state: Arc::new(Mutex::new(AdapterState {
                health,
                sent: HashMap::new(),
                sent_parts: HashMap::new(),
                context: HashMap::new(),
                known_ids: HashMap::new(),
            })),
            suspicious_elapsed: SUSPICIOUS_ELAPSED,
        }
    }

    /// 造第二个实例，跟 `self` **共享传输与全部可变状态**（健康 / 幂等记录 / context 缓存）。
    ///
    /// ## 干什么用的
    ///
    /// 入站循环持一个、出站循环持一个。两个的 `&mut self` 各管各的引用，
    /// 底下是同一份 [`AdapterState`] —— 这才是「一个账号一个 adapter」的落地形态：
    /// 账号级单例不是「一个对象」，是**一份状态**。
    ///
    /// ## 为什么不直接 `Arc<Mutex<dyn MailAdapter>>`
    ///
    /// `MailAdapter` 的文档自己提议过这条路（「哪天真要并发，外面套
    /// `Arc<Mutex<dyn MailAdapter>>`，不改 trait」）。**对短调用它成立，
    /// 对长轮询不成立**：`poll` 一次占 18.2 秒，出站等锁时无法区分
    /// 「再等 200ms」和「永远抽不到」。
    ///
    /// 而错就错在于：那个失败**看不起来** —— 用户的信就留在 `queued`，
    /// 日志全绿。
    pub fn share_state(&self) -> Self {
        Self {
            transport: Arc::clone(&self.transport),
            cfg: self.cfg.clone(),
            state: Arc::clone(&self.state),
            suspicious_elapsed: self.suspicious_elapsed,
        }
    }

    /// 锁一下。
    ///
    /// ⚠️ **不因 poison 而 panic**：另一个线程在临界区里 panic 不该让整条通道
    ///    从此什么都干不了 —— 它拿到的可能是半改的状态，但那是可恢复的
    ///    （每轮 poll 会用上游返回值重写 `health`；`sent` / `context` 最坏是
    ///    多发一条 / 少带一个 context）。而一个毒掉的通道是永久停机。
    fn st(&self) -> MutexGuard<'_, AdapterState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 只给测试用：把「超时被吞」的阈值调小，好让那条分支能在毫秒里跑到。
    #[doc(hidden)]
    pub fn with_suspicious_elapsed(mut self, d: Duration) -> Self {
        self.suspicious_elapsed = d;
        self
    }

    /// 现在缓存了几个发信人的 `context_token`（诊断用）。
    pub fn known_contexts(&self) -> usize {
        self.st().context.len()
    }

    fn reject_if_not_ready(&self) -> Option<AdapterError> {
        match &self.st().health {
            Health::NeedLogin { .. } => Some(AdapterError::NotReady { need: Need::Login }),
            Health::NeedReauth { .. } => Some(AdapterError::NotReady { need: Need::Reauth }),
            Health::Broken { .. } => Some(AdapterError::NotReady { need: Need::Config }),
            Health::Untested | Health::Ready => None,
        }
    }

    /// 上游错误 → (健康判断, 契约错误)。`None` = 健康状态不动。
    ///
    /// 三态的判据来自实测，不是猜：
    /// - `-14`（session timeout）= **要人重新授权**，不是网络抖动。
    ///   实测它带着 `HTTP 200` 回来 —— 靠 HTTP 状态码永远看不见它。
    /// - `-2`（rate limit）= 上游自己说「等 90 秒」，可重试，且不是坏了。
    /// - 其余 ⇒ 看 http_status：4xx 是参数/权限（重试无用），其余可重试。
    fn classify(e: &WechatIlinkError) -> (Option<Health>, AdapterError) {
        if e.is_session_expired() {
            let detail = format!("bot token 已失效（errcode -14）：{e} —— 需要重新扫码");
            return (
                Some(Health::NeedReauth {
                    detail: detail.clone(),
                }),
                AdapterError::NotReady { need: Need::Reauth },
            );
        }
        if e.is_rate_limited() {
            return (
                None,
                AdapterError::Retryable {
                    detail: format!("被 iLink 限流：{e}"),
                },
            );
        }
        match e {
            WechatIlinkError::Api { http_status, .. } if (400..500).contains(http_status) => (
                None,
                AdapterError::Fatal {
                    detail: format!("上游拒收（不再重试）：{e}"),
                },
            ),
            _ => (
                None,
                AdapterError::Retryable {
                    detail: e.to_string(),
                },
            ),
        }
    }
}

// ─────────────── 出站媒体：形状判定与 payload 构造（#1336 阶段 E） ───────────────

/// 邮局只给 `path` + 可缺的 `filename`/`mime`，adapter 按 mime 粗分媒体形状。
///
/// ⚠️ **不做格式理解**（§六⑩）：只看上游给的 mime 字符串前缀，不读魔数、不转码、
/// 不猜。认不出就当 File —— 那是最保守的「确实不知道」，不是编一个类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaKind {
    Image,
    Voice,
    Video,
    File,
}

impl MediaKind {
    fn from_mime(mime: Option<&str>) -> Self {
        match mime.map(|m| m.to_ascii_lowercase()) {
            Some(m) if m.starts_with("image/") => MediaKind::Image,
            Some(m) if m.starts_with("audio/") => MediaKind::Voice,
            Some(m) if m.starts_with("video/") => MediaKind::Video,
            _ => MediaKind::File,
        }
    }

    /// getuploadurl 的 `media_type`（⚠️ 跟消息 item 的 type 顺序不同！）。
    /// 1 Image / 2 Video / 3 File / 4 Voice —— A 闸门 wire 事实。
    fn upload_media_type(self) -> i32 {
        match self {
            MediaKind::Image => 1,
            MediaKind::Video => 2,
            MediaKind::File => 3,
            MediaKind::Voice => 4,
        }
    }

    /// 消息 item 的 `type`（2 image / 3 voice / 4 file / 5 video）。
    fn item_type(self) -> i32 {
        match self {
            MediaKind::Image => 2,
            MediaKind::Voice => 3,
            MediaKind::File => 4,
            MediaKind::Video => 5,
        }
    }

    /// 把一个已上传的 CDNMedia 拼成 item_list 里的一条。
    fn build_item(
        self,
        media: &CDNMedia,
        att: &legion_mail::adapter::OutboundAttachment,
        raw_len: usize,
    ) -> Value {
        let media_val = serde_json::to_value(media).expect("CDNMedia 一定可序列化");
        let inner = match self {
            MediaKind::Image => serde_json::json!({
                "media": media_val,
                "mid_size": raw_len as i64,
            }),
            MediaKind::File => serde_json::json!({
                "media": media_val,
                "file_name": att.filename,
                "len": raw_len.to_string(),
            }),
            // voice / video 也用各自的 item 键；media 引用是共用的那份。
            MediaKind::Voice => serde_json::json!({
                "media": media_val,
            }),
            MediaKind::Video => serde_json::json!({
                "media": media_val,
            }),
        };
        let key = match self {
            MediaKind::Image => "image_item",
            MediaKind::Voice => "voice_item",
            MediaKind::File => "file_item",
            MediaKind::Video => "video_item",
        };
        serde_json::json!({ "type": self.item_type(), key: inner })
    }
}

fn media_kind(att: &legion_mail::adapter::OutboundAttachment) -> MediaKind {
    MediaKind::from_mime(att.mime.as_deref())
}

/// 读文件失败 → 结构化 Fatal（不是 Retryable：重试读同一个不存在的文件没用）。
fn adapter_error_for_io(
    att: &legion_mail::adapter::OutboundAttachment,
    e: std::io::Error,
) -> AdapterError {
    AdapterError::Fatal {
        detail: format!("读出站附件 {} 失败：{e}", att.path),
    }
}

/// 上传失败 → Retryable（CDN 5xx / 网络抖动重试可能好；4xx 的细分在 SDK 里已定）。
/// 无论哪档，都**不是** Ok —— 绝不静默当纯文本发。
fn adapter_error_for_upload(
    att: &legion_mail::adapter::OutboundAttachment,
    e: WechatIlinkError,
) -> AdapterError {
    AdapterError::Retryable {
        detail: format!("出站附件 {} 上传失败：{e}", att.path),
    }
}

impl MailAdapter for WeixinAdapter {
    fn channel(&self) -> Channel {
        // ⚠️ 走 `Channel::WEIXIN` 常量而不是字面量 —— 地址空间的判据在邮局
        //    那边（`address.rs:76`），adapter 只引用不重定义。
        Channel::Local(Channel::WEIXIN.to_string())
    }

    /// 微信这份身份 = **token 里的 bot id**。
    ///
    /// 重扫码换来的是一个**新的 bot**（实测：旧 `78fe8a6aa06e` → 新 `735a7cad61e3`），
    /// 不是「给同一个 bot 换了一张票」。所以旧游标对新 bot 毫无意义 —— 邮局
    /// 拿这个值比对，不等就当脏的作废。
    ///
    /// ⚠️ 从 `cfg` 现算，不缓存：token 是可以换的（重绑 / 手改文件），
    /// 缓存一份就等于把「换了账号」这件事藏在一个忘刷新的字段里。
    fn identity(&self) -> Option<String> {
        self.cfg.bot_id()
    }

    fn status(&mut self) -> AdapterStatus {
        let st = self.st();
        let detail = st.health.detail().to_string();
        match &st.health {
            Health::Ready | Health::Untested => AdapterStatus::ready(detail),
            Health::NeedLogin { .. } => AdapterStatus::blocked(Need::Login, detail),
            Health::NeedReauth { .. } => AdapterStatus::blocked(Need::Reauth, detail),
            Health::Broken { .. } => AdapterStatus::blocked(Need::Config, detail),
        }
    }

    fn poll(&mut self, cursor: &Cursor) -> Result<PollBatch, AdapterError> {
        // ① 未就绪就不发请求。`poll_into` 也会先问 status()，这是双保险的一半。
        if let Some(err) = self.reject_if_not_ready() {
            return Err(err);
        }

        // ② 拉。内层超时 45s；正常空轮询 18.2s 自己返回。
        let started = Instant::now();
        let resp = self
            .transport
            .get_updates(&self.cfg.base_url, &self.cfg.token, cursor.as_str());
        let elapsed = started.elapsed();

        let resp = match resp {
            Ok(r) => r,
            Err(e) => {
                if let (Some(health), err) = Self::classify(&e) {
                    self.st().health = health;
                    return Err(err);
                }
                // 限流 / 4xx / 网络：健康状态不动，但错误照样上报
                return Err(Self::classify(&e).1);
            }
        };

        // ③ **补 SDK 的 fail-open**：它把 45 秒超时吞成了 `Ok(空批次)`。
        //    「拉超时」和「没人找我」在库和日志里必须不同形。
        if resp.msgs.is_empty() && elapsed >= self.suspicious_elapsed {
            return Err(AdapterError::Retryable {
                detail: format!(
                    "getupdates 空返回但耗时 {:.1}s（≥{}s）—— 判为超时被吞，不是「没消息」",
                    elapsed.as_secs_f64(),
                    self.suspicious_elapsed.as_secs()
                ),
            });
        }
        self.st().health = Health::Ready;

        // ④ 顺带攒 context_token（出站要用）。**不进 raw、不进库。**
        //
        // ⚠️ 整段持锁：它只碰内存，不碰网。逐条拿锁的写法会让
        //    「满了就 clear」那个判断在并发下失效（两轮同时判到 255）。
        //
        // ⚠️ **`known_ids` 不受 `context_token` 条件约束** —— 它记的是「上游
        //    这个人叫什么」（大小写敏感），而不是「能不能带回上下文」。一棵
        //    没带 context_token 的消息，它的发起人依然得被记住，否则出站就
        //    得拿库里那个被小写过的 openid 去发。
        {
            let mut st = self.st();
            for m in &resp.msgs {
                if m.from_user_id.is_empty() {
                    continue;
                }
                st.known_ids.insert(
                    translate::canonical_key_of(&m.from_user_id),
                    m.from_user_id.clone(),
                );
                if m.context_token.is_empty() {
                    continue;
                }
                if st.context.len() >= CONTEXT_CACHE_CAP {
                    tracing::warn!(
                        target: "legion_mail_weixin",
                        cap = CONTEXT_CACHE_CAP,
                        "context_token 缓存满了 —— 整体清空重攒（旧的那批回复时会缺上下文）"
                    );
                    st.context.clear();
                }
                st.context
                    .insert(m.from_user_id.clone(), m.context_token.clone());
            }
        }

        // ⑤ 翻译（#1336 阶段 D）：非文本 item 在这一步把 CDN 引用换成字节。
        //
        // ⚠️ 下载器借 `self.transport`（`Arc::clone` 出来，**不持锁**）。
        //    可重试的下载失败（网络 / 5xx / 限流）⇒ 整批 `Err(Retryable)`：
        //    游标不动、下一轮重拉 —— 不许把一次网络抖动写成 `Unavailable`。
        //    永久拿不到（解密失败 / 404 / 没引用 / 超 25 MiB）⇒ `Unavailable` 落库。
        let mut items: Vec<InboundItem> = Vec::new();
        {
            let t = Arc::clone(&self.transport);
            let mut fetch = |media: &CDNMedia, key: Option<&str>| t.download_media(media, key);
            for m in &resp.msgs {
                match translate::inbound_with(m, &mut fetch) {
                    Ok(Some(it)) => items.push(it),
                    Ok(None) => {}
                    Err(detail) => return Err(AdapterError::Retryable { detail }),
                }
            }
        }

        // ⑥ 截断（见 MAX_ITEMS_PER_BATCH：这条路径正常不走）。
        if items.len() > MAX_ITEMS_PER_BATCH {
            let dropped = items.len() - MAX_ITEMS_PER_BATCH;
            tracing::warn!(
                target: "legion_mail_weixin",
                dropped,
                "一批超过上限，截断 —— 有 {dropped} 条会被游标跳过（不是静默，是明确报出来的丢）"
            );
            items.truncate(MAX_ITEMS_PER_BATCH);
        }

        // ⑦ 游标。三条不许动的规矩：
        //  a. **上游没给就别动** —— 空串意味着「位置没变」，写进去等于把游标清零。
        //  b. **绝不返回空游标**（除非本来就是空的）—— 服务端对空游标的解释
        //     实测自相矛盾（两次观测打架），不赌。
        //  c. **剥掉凭据段** —— 它会原样落进 `mail_adapter_state.cursor`。
        let raw_next = if resp.get_updates_buf.is_empty() {
            cursor.as_str().to_string()
        } else {
            resp.get_updates_buf.clone()
        };
        let clean = scrub(&raw_next);

        // ⑧ 自检：剥完还带凭据 ⇒ scrub 退化了（形状变了）。留痕但不拦。
        if contains_credential(&clean) {
            tracing::warn!(
                target: "legion_mail_weixin",
                "游标脱敏退化：这条游标里仍含 `@im.bot` 凭据段，它会被写进 \
                 mail_adapter_state。不是故障，但库文件从此是凭据级资产。"
            );
        }

        Ok(PollBatch {
            items,
            next_cursor: Cursor::new(clean),
        })
    }

    fn send(&mut self, item: &OutboundItem) -> Result<SendReceipt, AdapterError> {
        // ① 未就绪 ⇒ 自己拒。**不能返回「成功」** —— 那会让状态机记成已投递。
        if let Some(err) = self.reject_if_not_ready() {
            return Err(err);
        }

        // ② 幂等：同一个 `message_id` 只真发一次（conformance 第 8 条）。
        //
        // ⚠️ 锁只包住这一行。**不能把 guard 一直拿到 ⑥ 的 insert** ——
        //    中间隔着一次网络调用，那样入站/出站又会互相饿死。
        //    代价是两个线程同时发同一个 `message_id` 时可能双发；今天只有一个
        //    出站循环（单线程），这个窗口是空的。真要多线程先加「在发」标记。
        if let Some(receipt) = self.st().sent.get(&item.message_id).cloned() {
            return Ok(receipt);
        }
        if item.message_id.trim().is_empty() {
            // conformance 第 11 条：空串算错。没有幂等键就不该发。
            return Err(AdapterError::Fatal {
                detail: "OutboundItem.message_id 是空的 —— 没有幂等键，拒绝发送".to_string(),
            });
        }

        // ③ 地址 → 上游 user_id。
        let Some(user_id) = self.upstream_user_id(&item.to) else {
            return Err(AdapterError::Fatal {
                detail: format!(
                    "收件人 {} 不在 weixin 通道上 —— 这个 adapter 只发微信",
                    item.to
                ),
            });
        };
        let user_id = user_id.to_string();

        // ④ context_token：有就带（官方要求），没有也发（实测裸发能到）但留痕。
        let context = self.st().context.get(&user_id).cloned().unwrap_or_default();
        if context.is_empty() {
            tracing::warn!(
                target: "legion_mail_weixin",
                user_id,
                "没有这个人的 context_token（还没收到过他的消息）—— 裸发。\
                 实测能到，但官方文档要求回传，这条可能在某天后失效。"
            );
        }

        // ⑤ 发。`client_id` 用我们自己的幂等键 —— 实测服务端不做 client_id 去重，
        //    所以不能指望它，但带上无害（万一以后认了）。
        //
        // ⚠️ **有附件 ⇒ 分段发**（#1675，2026-12-20 真机）：iLink 拒收同一封里
        //    text item 和 media item 混着的 `item_list` —— 回
        //    `{"ret":-2,"errmsg":"invalid arguments"}`（两种 item 同封、msg_id
        //    各不相同照样拒 ⇒ 不是 msg_id 撞车）。所以跟 SDK 的 caption 同形：
        //    正文（非空）单独一条 text message；**每条附件各一条** media message
        //    （`item_list` 里只有它一个）。每段一个 client_id：
        //    `{message_id}-text` / `{message_id}-att{i}`。
        if item.attachments.is_empty() {
            let msg =
                build_text_message_with_client_id(&user_id, &context, &item.text, &item.message_id);
            let receipt = SendReceipt {
                external_id: self.send_one_message(&msg)?,
                sent_at: legion_mail::now(),
            };
            self.st()
                .sent
                .insert(item.message_id.clone(), receipt.clone());
            return Ok(receipt);
        }

        // 断点续：`sent_parts` 记「发到第几段 + 最后一段的 message_id」。
        // 段序：正文（非空才算一段）在前，附件按原顺序在后。
        //
        // ⚠️ 已经发出去的附件**不再重读、不再重传**（#1676 复核 ①）：只从 `done`
        //    记的附件位置往后算 —— 否则多一次上传不算，已发那段的重传失败还会
        //    挡住还没发的段。
        let has_text = !item.text.trim().is_empty();
        let (mut done, mut last_id) = self
            .st()
            .sent_parts
            .get(&item.message_id)
            .cloned()
            .unwrap_or((0, String::new()));
        let att_done = done
            .saturating_sub(usize::from(has_text))
            .min(item.attachments.len());

        // 先把**还没发出去的**附件读出来、传上去 —— 读不到 / 超限 / 上传失败
        // **在发任何新消息之前**报错（第一次尝试时手机上一条都不会出现，
        // 不会「只有文字没图」）。
        // 全程不静默：绝不退回纯文本发（那会让「我发的是不是我发的」无法回答）。
        let mut media_msgs: Vec<Value> = Vec::with_capacity(item.attachments.len() - att_done);
        for (i, att) in item.attachments.iter().enumerate().skip(att_done) {
            let bytes = std::fs::read(&att.path).map_err(|e| adapter_error_for_io(att, e))?;
            // defense in depth：邮局侧已按 §六⑨ 守过，这里再守一次大小 ——
            // adapter 是「读文件那一侧」，不能假设调用方一定守了。
            if bytes.len() as u64 > legion_mail::outbound_attachments::MAX_OUTBOUND_BYTES {
                return Err(AdapterError::Fatal {
                    detail: format!(
                        "附件 {} 有 {} 字节，超过出站上限 {}（§六⑨ R6）",
                        att.path,
                        bytes.len(),
                        legion_mail::outbound_attachments::MAX_OUTBOUND_BYTES
                    ),
                });
            }
            let kind = media_kind(att);
            let media = self
                .transport
                .upload_media(
                    &self.cfg.base_url,
                    &self.cfg.token,
                    &bytes,
                    &user_id,
                    kind.upload_media_type(),
                )
                .map_err(|e| adapter_error_for_upload(att, e))?;
            media_msgs.push(wechat_ilink::protocol::build_media_message_with_client_id(
                &user_id,
                &context,
                vec![kind.build_item(&media, att, bytes.len())],
                &format!("{}-att{}", item.message_id, i),
            ));
        }

        // 正文段：只有 `done == 0` 时才还没发。
        if has_text && done == 0 {
            let msg = build_text_message_with_client_id(
                &user_id,
                &context,
                &item.text,
                &format!("{}-text", item.message_id),
            );
            last_id = self.send_one_message(&msg)?;
            done = 1;
            self.st()
                .sent_parts
                .insert(item.message_id.clone(), (done, last_id.clone()));
        }

        // 附件段：`media_msgs[k]` 的段号是 `has_text + att_done + k`。
        let base = usize::from(has_text) + att_done;
        for (k, msg) in media_msgs.iter().enumerate() {
            let seg = base + k;
            if seg < done {
                continue;
            }
            last_id = self.send_one_message(msg)?;
            done = seg + 1;
            self.st()
                .sent_parts
                .insert(item.message_id.clone(), (done, last_id.clone()));
        }

        // ⑥ 全部段落都发出去了 ⇒ 落回执（external_id = 最后一段的 message_id）。
        let receipt = SendReceipt {
            external_id: last_id,
            sent_at: legion_mail::now(),
        };
        {
            let mut st = self.st();
            st.sent.insert(item.message_id.clone(), receipt.clone());
            st.sent_parts.remove(&item.message_id);
        }
        Ok(receipt)
    }
}

impl WeixinAdapter {
    /// 发**一条** `sendmessage`，返回上游给的 `message_id`。
    ///
    /// ⚠️ 上游说成功却没有 `message_id` ⇒ `Fatal`，**不是** Retryable：
    /// 消息很可能已经发出去了，重试就是在真人群里刷屏。
    ///
    /// 「返回了 message_id」只等于**已提交**，不等于**已送达**（腾讯云社区有对照实验：
    /// sendmessage 返回 ret=0，消息从未到手机，换号立刻正常 —— 账号级绑定残留 bug）。
    /// 契约里 `SendReceipt` 的语义就是「事后能对上账的凭据」，不是送达证明。
    fn send_one_message(&self, msg: &Value) -> Result<String, AdapterError> {
        let resp = match self
            .transport
            .send_message(&self.cfg.base_url, &self.cfg.token, msg)
        {
            Ok(v) => v,
            Err(e) => {
                let (health, err) = Self::classify(&e);
                if let Some(h) = health {
                    self.st().health = h;
                }
                return Err(err);
            }
        };
        match resp.get("message_id") {
            Some(Value::Number(n)) => Ok(n.to_string()),
            Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
            _ => Err(AdapterError::Fatal {
                detail: format!(
                    "上游返回成功但没有 message_id（响应：{resp}）—— 查不到这条，\
                     不重试（重试会重复投递）"
                ),
            }),
        }
    }

    /// 收件人地址 → 上游要的 `user_id`。别的一律 `None`（只发本通道）。
    ///
    /// ## 两种域都得认
    ///
    /// | 域 | 上游 user_id | 来历 |
    /// |---|---|---|
    /// | [`UPSTREAM_DOMAIN`]（`im.wechat`）| 整条地址 | 真机收到的格式 |
    /// | [`WEIXIN_DOMAIN`]（`weixin.local`）| 只要 local part | 历史行 / 测试 |
    ///
    /// ## 大小写
    ///
    /// 邮局落库用 `Address::key()`，local part **已小写**；而上游的 openid
    /// 是大小写敏感的。所以这里先看入站攒的 [`AdapterState::known_ids`]：
    /// 有原始形态就用它，没有就用库里那个（并留一条 `debug`）。
    ///
    /// ⚠️ 锁**只包查表那一行**，绝不拿进下面的网络调用。
    fn upstream_user_id(&self, addr: &Address) -> Option<String> {
        let as_sent = if addr.domain() == UPSTREAM_DOMAIN {
            format!("{}@{}", addr.local_part(), addr.domain())
        } else if addr.domain() == WEIXIN_DOMAIN {
            addr.local_part().to_string()
        } else {
            return None;
        };

        let key = translate::canonical_key_of(&as_sent);
        let restored = self.st().known_ids.get(&key).cloned();
        if restored.is_none() {
            tracing::debug!(
                target: "legion_mail_weixin",
                user_id = %as_sent,
                "没有这个人的原始形态（入站没收到过他的消息）—— 用库里的形态发\
                 （已经过 key() 小写归一，上游若区分大小写可能发不到）"
            );
        }
        Some(restored.unwrap_or(as_sent))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(token: &str) -> WeixinConfig {
        WeixinConfig {
            base_url: DEFAULT_BASE_URL.to_string(),
            token: token.to_string(),
        }
    }

    /// 只用来构造 adapter，不做任何调用。
    struct NoopTransport;
    impl Transport for NoopTransport {
        fn get_updates(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<GetUpdatesResponse, WechatIlinkError> {
            unreachable!("这些用例不该真的拉")
        }
        fn send_message(&self, _: &str, _: &str, _: &Value) -> Result<Value, WechatIlinkError> {
            unreachable!("这些用例不该真的发")
        }
        fn download_media(
            &self,
            _: &CDNMedia,
            _: Option<&str>,
        ) -> Result<Vec<u8>, WechatIlinkError> {
            unreachable!("这些用例不该真的下载")
        }
        fn upload_media(
            &self,
            _: &str,
            _: &str,
            _: &[u8],
            _: &str,
            _: i32,
        ) -> Result<CDNMedia, WechatIlinkError> {
            unreachable!("这些用例不该真的上传")
        }
    }

    fn adapter(token: &str) -> WeixinAdapter {
        WeixinAdapter::with_transport(cfg(token), Box::new(NoopTransport))
    }

    #[test]
    fn channel_is_weixin_and_not_legion() {
        let a = adapter("t");
        assert_eq!(a.channel(), Channel::Local("weixin".to_string()));
        assert_eq!(a.channel().as_str(), Channel::WEIXIN);
        assert_ne!(a.channel().as_str(), Channel::LEGION);
    }

    #[test]
    fn no_token_is_not_ready_for_login() {
        // 「没登录」是状态不是故障 —— 扫码是人在环的常态。
        let mut a = adapter("  ");
        let s = a.status();
        assert!(!s.ready);
        assert_eq!(s.need, Some(Need::Login));
        assert!(
            s.detail.contains("token"),
            "detail 要说清缺什么：{}",
            s.detail
        );
    }

    #[test]
    fn no_token_rejects_poll_and_send() {
        // conformance 第 6/7 条的形状：未就绪 ⇒ Err，**不是** 空批次。
        let mut a = adapter("");
        assert_eq!(
            a.poll(&Cursor::initial()).unwrap_err(),
            AdapterError::NotReady { need: Need::Login }
        );
        let out = OutboundItem {
            message_id: "m_1".into(),
            to: Address::parse("wxid@weixin.local").unwrap(),
            subject: String::new(),
            text: "hi".into(),
            reply_to_ext: None,
            attachments: Vec::new(),
        };
        assert_eq!(
            a.send(&out).unwrap_err(),
            AdapterError::NotReady { need: Need::Login }
        );
    }

    #[test]
    fn session_expired_maps_to_reauth_not_retryable() {
        // 这条是整个错误分类的支点：-14 带着 HTTP 200 回来，
        // 归错三态就会「一直重试、永远失败、日志全绿」。
        let (health, err) = WeixinAdapter::classify(&WechatIlinkError::Api {
            message: "session timeout".into(),
            http_status: 200,
            errcode: -14,
        });
        assert!(matches!(health, Some(Health::NeedReauth { .. })));
        assert_eq!(err, AdapterError::NotReady { need: Need::Reauth });
        assert!(!err.is_retryable(), "重新扫码不是重试能解决的");
    }

    #[test]
    fn rate_limit_is_retryable_and_keeps_health() {
        let (health, err) = WeixinAdapter::classify(&WechatIlinkError::RateLimited {
            retry_after: Duration::from_secs(90),
            message: "rate".into(),
            http_status: 200,
            errcode: -2,
        });
        assert!(health.is_none(), "限流不是坏，健康状态不该动");
        assert!(err.is_retryable());
    }

    #[test]
    fn upstream_4xx_is_fatal_not_retryable() {
        let (_, err) = WeixinAdapter::classify(&WechatIlinkError::Api {
            message: "bad param".into(),
            http_status: 400,
            errcode: -1,
        });
        assert!(matches!(err, AdapterError::Fatal { .. }), "4xx 重试无用");
    }

    #[test]
    fn upstream_user_id_only_accepts_this_channel_domains() {
        let a = adapter("t");

        // 真机格式：整条地址就是 user_id。
        let im = Address::parse("o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat").unwrap();
        assert_eq!(
            a.upstream_user_id(&im),
            Some("o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat".to_string()),
            "大小写必须原样带回去 —— openid 是大小写敏感的，而库里那条已被 key() 小写"
        );

        // 历史格式：只要 local part。
        let ok = Address::parse("wxid_abc@weixin.local").unwrap();
        assert_eq!(a.upstream_user_id(&ok), Some("wxid_abc".to_string()));

        // ⚠️ 这条守的是「is_local() 当判据」那个家族病：
        //    legion.local 也是 Local，但它不该从这个 adapter 出去。
        let legion = Address::parse("xiaoyue@legion.local").unwrap();
        assert!(legion.is_local(), "前置条件：legion.local 确实是 Local");
        assert_eq!(
            a.upstream_user_id(&legion),
            None,
            "但绝不能从这个 adapter 出去"
        );

        // 公网邮件也不归它。⚠️ 跟 `im.wechat` 一样是 `Scope::Public`、
        // 一样被归到 `Channel::Email` —— 区别只在**域名注册表**里有没有它。
        // 所以判据不能是 `channel()` / `scope()`。
        let email = Address::parse("a@b.com").unwrap();
        assert_eq!(a.upstream_user_id(&email), None);
    }

    #[test]
    fn known_ids_restore_original_case_on_send() {
        // 库里那条地址是 key() 小写过的形态（`post.rs:820`），
        // 而入站记下的原始 openid 带大写。出站必须用后者。
        let a = adapter("t");
        a.st().known_ids.insert(
            "o9cq80yv5zbbbqgsbubdsa0th88qe@im.wechat".to_string(),
            "o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat".to_string(),
        );

        let from_db = Address::parse("o9cq80yv5zbbbqgsbubdsa0th88qe@im.wechat").unwrap();
        assert_eq!(
            a.upstream_user_id(&from_db),
            Some("o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat".to_string()),
            "必须还原成入站时的原始大小写"
        );

        // 没收到过他的消息 ⇒ 只能用库里那个，但不能报错（裸发是允许的）。
        let never_seen = Address::parse("someoneelse@im.wechat").unwrap();
        assert_eq!(
            a.upstream_user_id(&never_seen),
            Some("someoneelse@im.wechat".to_string())
        );
    }

    #[test]
    fn empty_message_id_is_refused() {
        // conformance 第 11 条：空串算错。
        let mut a = adapter("t");
        let out = OutboundItem {
            message_id: "   ".into(),
            to: Address::parse("wxid@weixin.local").unwrap(),
            subject: String::new(),
            text: "hi".into(),
            reply_to_ext: None,
            attachments: Vec::new(),
        };
        assert!(matches!(
            a.send(&out).unwrap_err(),
            AdapterError::Fatal { .. }
        ));
    }

    #[test]
    fn send_to_non_weixin_address_is_fatal() {
        let mut a = adapter("t");
        let out = OutboundItem {
            message_id: "m_1".into(),
            to: Address::parse("xiaoyue@legion.local").unwrap(),
            subject: String::new(),
            text: "hi".into(),
            reply_to_ext: None,
            attachments: Vec::new(),
        };
        assert!(matches!(
            a.send(&out).unwrap_err(),
            AdapterError::Fatal { .. }
        ));
    }
}
