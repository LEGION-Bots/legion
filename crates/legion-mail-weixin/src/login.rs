//! 扫码登录 —— 「配置 + 认证」里那个**认证**。
//!
//! # 它为什么不能塞进 adapter
//!
//! [`crate::WeixinAdapter`] 的全部前提是「已经有一把 token」。而登录做的事
//! 恰恰是**去拿这把 token** —— 时序在它之前，判据也不同（adapter 失败该重试，
//! 登录失败该让人重扫）。混在一起的代价是 adapter 里出现「没有 token 时特殊流程」，
//! 而那条路径每条分支都不可测（真机上只能靠一个人举着手机）。
//!
//! 所以这里是**一个独立的小东西**：三个同步方法，一个 runtime 桥，不碰邮局。
//!
//! # ⚠️ 它跟 SDK 的 `Bot::login_qr()` 什么关系
//!
//! **不用那一个。** 理由不是它不好，是它已经把「重扫 / 验证码 / 重定向」
//! 全包成了事件流，而我们的 UI 需要的是**能中断、能显示哪一步**的东西 ——
//! 事件流中间没有「用户关掉了对话框」这个退出点。这里退回 `ILinkClient`
//! 的三个原始端点，每一步都能被调用方决定要不要继续。
//!
//! 代价：重定向（`scaned_but_redirect`）和验证码要我们自己接。现在**没接**
//! （见下面 `PollOutcome::NeedVerifyCode` 的注释），真机上遇到再说 ——
//! 但它是**显式返回给调用方**的，不是静默卡住。
//!
//! # 实测出来的形态（2026-11-29，真请求）
//!
//! ```text
//! POST /ilink/bot/get_bot_qrcode?bot_type=3   body: {"local_token_list":[]}
//! → {"qrcode":"ce0896…4444",
//!    "qrcode_img_content":"https://liteapp.weixin.qq.com/q/7GiQu1?qrcode=ce0896…4444&bot_type=3",
//!    "ret":0}
//! ```
//!
//! ⚠️ **`qrcode_img_content` 名字带 img，内容是 URL，不是图片。**
//!    直接塞进 `<img src>` 会渲染成坏图（而且不报错，就是一片空白）。
//!    要显示得先把它编码成二维码图 —— 那是前端的事（见 `WeixinLoginDialog`）。

use std::time::Duration;

use wechat_ilink::protocol::ILinkClient;

/// 二维码端点固定在这个域名上 —— **跟登录成功后用的 `base_url` 是两件事**。
///
/// 依据：SDK `bot.rs:404` 的 `FIXED_QR_BASE_URL`，它自己在登录流程里也用这个
/// 常量而不是 `self.base_url`。判据是「登录之前根本还没有 base_url 可用」。
pub const QR_BASE_URL: &str = "https://ilinkai.weixin.qq.com";

/// 一张待扫的二维码。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrTicket {
    /// 轮询用的一次性 code。**不是凭据**，几十秒就过期，泄了也没用。
    /// 但也不要往日志里打 —— 它的作用域是「这次登录」，打出来只是噪音。
    pub qrcode: String,
    /// 手机要打开的东西。⚠️ **URL 不是图片**（见模块文档）。
    pub content: String,
}

/// 一次轮询的结局。
///
/// ⚠️ 这几个分支**必须分开**，不能合成「还没好 / 好了」：
/// `Expired` 要提示用户重扫，`AlreadyBound` 要告诉他号在别处，
/// `Confirmed` 要立刻落盘。合成两个状态的代价是用户对着一个
/// 「正在等待…」的转圈等到失去耐心。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollOutcome {
    /// `wait` —— 还没人扫。
    Waiting,
    /// `scaned` —— 扫了，等他在手机上点确认。
    Scanned,
    /// `expired` —— 二维码过期，得换一张。
    Expired,
    /// `binded_redirect` —— 这个号已经绑在别处了。
    AlreadyBound,
    /// `need_verifycode` / `verify_code_blocked` —— 微信要一个数字验证码。
    ///
    /// ⚠️ **本模块不处理它**，原样交给调用方。UI 现在没做输入框 ⇒ 用户会
    /// 看到一句「微信要求输入验证码」然后无路可走。这是**已知的缺口**，
    /// 不是静默失败 —— 至少他知道发生了什么。
    NeedVerifyCode,
    /// `confirmed` —— 成了。凭据在这里。
    Confirmed(LoginCredentials),
    /// 上游给了个我们不认识的状态。
    ///
    /// ⚠️ 不吞（不折算成 `Waiting`）—— 「状态多了一个」是有信息量的，
    /// 吞掉之后就变成「扫了没反应」，而那是本次接入最常见的抱怨形状。
    Unknown(String),
}

/// 登录成功后要落盘的东西。
///
/// ⚠️ `token` 是**凭据级**：不进日志、不进 `Debug`。
#[derive(Clone, PartialEq, Eq)]
pub struct LoginCredentials {
    /// `ilink_bot_tokens` 里那一把。**空串 = 上游没给 = 这次登录不算成功。**
    pub token: String,
    /// 上游说「以后打这个地址」。`None` / 空 = 用 [`crate::DEFAULT_BASE_URL`]。
    ///
    /// ⚠️ 今天**不落盘给消费方用**的是 `bot_id` / `user_id`，但 `base_url`
    /// 会落（`config.rs` 的消费侧已经接好了）。见 `write_credentials`。
    pub base_url: Option<String>,
    /// `ilink_bot_id`。现在只落进内存给 UI 显示「绑的是哪个机器人」。
    pub bot_id: Option<String>,
    /// `ilink_user_id`。就是之后来信的 `from_user_id`（大小写敏感的那个）。
    pub user_id: Option<String>,
}

impl std::fmt::Debug for LoginCredentials {
    /// ⚠️ 手写而不是 derive：`derive` 会把 token 原样打进任何 `{:?}`，
    /// 而 `{:?}` 会出现在 `eprintln!` 里、也会出现在 panic 消息里。
    /// 同 `WeixinConfig` 的 `Debug`（`config.rs`）同一个理由。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginCredentials")
            .field(
                "token",
                &if self.token.is_empty() {
                    "<空>"
                } else {
                    "<已设置>"
                },
            )
            .field("base_url", &self.base_url)
            .field("bot_id", &self.bot_id)
            .field("user_id", &self.user_id)
            .finish()
    }
}

/// 登录流程的同步门面。
///
/// 跟 [`crate::ILinkTransport`] 同一个形状：**同步契约在外，runtime 在里**。
/// 理由也一样 —— 这个 crate 的调用方（Tauri 命令 / 装配层）不想背 async。
pub struct LoginClient {
    rt: tokio::runtime::Runtime,
    client: ILinkClient,
}

impl LoginClient {
    pub fn new() -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|e| format!("建 tokio runtime 失败：{e}"))?;
        Ok(Self {
            rt,
            client: ILinkClient::new(),
        })
    }

    /// 要一张新二维码。
    ///
    /// ⚠️ **每次调都是一张新的**，旧的那张不会失效但也没人再轮询它 ——
    /// 上游那边过期就自己灭了。前端「刷新二维码」就是再调一次。
    pub fn fetch_qr(&self) -> Result<QrTicket, String> {
        let r = self
            .rt
            .block_on(self.client.get_qr_code(QR_BASE_URL))
            .map_err(|e| format!("要二维码失败：{e}"))?;
        if r.qrcode.trim().is_empty() {
            return Err("上游给了空 qrcode —— 这次登录没法继续".to_string());
        }
        Ok(QrTicket {
            qrcode: r.qrcode,
            content: r.qrcode_img_content,
        })
    }

    /// 问一次「扫了没」。
    ///
    /// # ⚠️ 这个调用会**阻塞**
    ///
    /// 上游是长轮询：状态没变化时它 hold 住不返回，SDK 内层超时 35 秒
    /// （`protocol.rs:196`），超时后 SDK 自己折成 `wait` 返回。
    /// 所以正常范围是「秒回」到「35 秒」—— 调用方不能当成快操作。
    pub fn poll(&self, qrcode: &str) -> Result<PollOutcome, String> {
        let r = self
            .rt
            .block_on(self.client.poll_qr_status(QR_BASE_URL, qrcode))
            .map_err(|e| format!("问登录状态失败：{e}"))?;

        let outcome = classify(&r.status);
        if let PollOutcome::Confirmed(_) = outcome {
            // ⚠️ 只有 confirmed 才读凭据字段。`bot_token` 是 `Option`，
            //   上游在某些状态下会给空串 —— 空 token 落盘会变成
            //   「登录成功了但发不出信」，那是最难查的一种。
            let token = r.bot_token.unwrap_or_default();
            if token.trim().is_empty() {
                return Err("上游说 confirmed 但没给 bot_token —— 不落盘".to_string());
            }
            return Ok(PollOutcome::Confirmed(LoginCredentials {
                token: token.trim().to_string(),
                base_url: r.baseurl.filter(|u| !u.trim().is_empty()),
                bot_id: r.ilink_bot_id.filter(|s| !s.trim().is_empty()),
                user_id: r.ilink_user_id.filter(|s| !s.trim().is_empty()),
            }));
        }
        Ok(outcome)
    }

    /// 轮询之间该等多久。
    ///
    /// 之所以要这个常量而不是各处写 `sleep(1s)`：SDK 自己的循环用 1 秒
    /// （`bot.rs:490`），而它只在 `wait` 上等 —— 也就是说**状态一变就立刻
    /// 下一轮**。我们保持一致，免得同一个协议两种节奏。
    pub const POLL_GAP: Duration = Duration::from_secs(1);
}

/// 把上游的 `status` 字符串翻成枚举。
///
/// 抽成纯函数是为了能测 —— 网络那半分测不了，这个分全部能测。
/// 取值来自 SDK `bot.rs:465-478` 那串 match，**不是猜的**。
pub fn classify(status: &str) -> PollOutcome {
    match status {
        "wait" => PollOutcome::Waiting,
        "scaned" => PollOutcome::Scanned,
        "expired" => PollOutcome::Expired,
        "binded_redirect" => PollOutcome::AlreadyBound,
        "need_verifycode" | "verify_code_blocked" => PollOutcome::NeedVerifyCode,
        // ⚠️ `confirmed` 也走这里 —— 真正的凭据由 `LoginClient::poll` 填。
        //    `classify` 拿不到响应结构体，只拿得到状态串。
        "confirmed" => PollOutcome::Confirmed(LoginCredentials {
            token: String::new(),
            base_url: None,
            bot_id: None,
            user_id: None,
        }),
        other => PollOutcome::Unknown(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 上游真实给过的每一个状态串都认。
    ///
    /// 取值来源：SDK `bot.rs:465-478` 的 match 分支。
    /// ⚠️ 这里**不测网络** —— 测的是「翻译表齐不齐」。
    #[test]
    fn every_status_the_sdk_knows_is_classified() {
        assert_eq!(classify("wait"), PollOutcome::Waiting);
        assert_eq!(classify("scaned"), PollOutcome::Scanned);
        assert_eq!(classify("expired"), PollOutcome::Expired);
        assert_eq!(classify("binded_redirect"), PollOutcome::AlreadyBound);
        assert_eq!(classify("need_verifycode"), PollOutcome::NeedVerifyCode);
        assert_eq!(classify("verify_code_blocked"), PollOutcome::NeedVerifyCode);
        assert!(matches!(classify("confirmed"), PollOutcome::Confirmed(_)));
    }

    /// 不认识的状态**不许被吞成 `Waiting`**。
    ///
    /// 这条是负向判据：吞掉的症状是「用户扫了没反应」，而那是我们本次接入
    /// 最容易踩的坑（上游加一个状态，我们一直转圈）。
    #[test]
    fn unknown_status_is_reported_not_swallowed_as_waiting() {
        assert_eq!(
            classify("some_new_status_2027"),
            PollOutcome::Unknown("some_new_status_2027".to_string())
        );
        assert_ne!(classify("some_new_status_2027"), PollOutcome::Waiting);
    }

    /// `classify("confirmed")` 给的凭据是**空的** —— 真凭据由 `poll` 填。
    ///
    /// 这条钉住「状态翻译」和「读凭据」是两步，免得以后有人把读凭据
    /// 塞进 `classify` 里（那样 `classify` 就不再是纯函数，也就测不了了）。
    #[test]
    fn classify_confirmed_carries_no_credentials() {
        match classify("confirmed") {
            PollOutcome::Confirmed(c) => {
                assert!(c.token.is_empty(), "classify 不该带 token");
            }
            other => panic!("应判 Confirmed，实际 {other:?}"),
        }
    }

    /// `Debug` 里**不能出现 token 原文**。
    ///
    /// 判据：拿一个特征串当 token，格式化出来搜不到它。
    #[test]
    fn debug_never_prints_the_token() {
        let c = LoginCredentials {
            token: "TOKEN-SHOULD-NEVER-APPEAR".to_string(),
            base_url: Some("https://x".to_string()),
            bot_id: Some("b".to_string()),
            user_id: Some("u".to_string()),
        };
        let s = format!("{c:?}");
        assert!(
            !s.contains("TOKEN-SHOULD-NEVER-APPEAR"),
            "Debug 漏了 token：{s}"
        );
        assert!(s.contains("<已设置>"), "应该只说有没有，{s}");
    }

    /// 二维码端点跟登录后的接入点是**两个常量**，不许合并。
    ///
    /// 这条钉的是一个真会犯的错：把 `QR_BASE_URL` 写成「从 config 读」，
    /// 而登录之前根本没有 config。
    #[test]
    fn qr_base_url_is_the_fixed_one() {
        assert_eq!(QR_BASE_URL, "https://ilinkai.weixin.qq.com");
    }
}
