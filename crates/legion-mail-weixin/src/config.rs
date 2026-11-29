//! 配置 —— 只描述「这条通道连哪儿、拿什么凭据」，**不负责读凭据**。
//!
//! 读文件是装配层的事（它知道 `~/.legion/profiles/<agent>/secrets/` 在哪、
//! 也知道该给哪个 agent 用哪份）。adapter 拿到的是已经解析好的值 ——
//! 这样它才能在测试里指向 mock server，而不用真的去翻文件系统。

/// iLink 的默认接入点。**实测用的就是它**（2026-11-28 全部探针）。
///
/// ⚠️ 官方文档说「登录时返回的 `baseurl` 可能不是这个」—— 这里只当默认值，
///    装配层拿到登录响应之后应该覆盖它。
pub const DEFAULT_BASE_URL: &str = "https://ilinkai.weixin.qq.com";

/// 凭据文件名（相对 agent 的 `secrets/` 目录）。
///
/// 只用来说明「去哪儿找」，不读它。写进 `AdapterStatus.detail` 是为了让人
/// 看到报错就知道下一步该干什么 —— 一句「未就绪」等于什么都没说。
pub const TOKEN_FILE_NAME: &str = "secrets/ilink_bot_token";

/// 接入点覆盖文件名（相对 agent 的 `secrets/` 目录）。**可选** —— 文件不存在就是默认值。
///
/// 为什么它跟 token 分两个文件，而不是合并成一个 json：
///
/// - token 那一份已经在跑，格式一动就要迁移真库真盘上的东西；
/// - `ilink_bot_id` / `ilink_user_id` 现在没有任何消费方，合进去只是多两个没人读的字段。
///
/// 等真需要存那几个字段时再合并 —— 那时是一次「文件合并」，不是改协议。
pub const BASE_URL_FILE_NAME: &str = "secrets/ilink_base_url";

/// 解析 `BASE_URL_FILE_NAME` 的内容。
///
/// 三种结局，**调用方要能分开处理**：
///
/// | 返回 | 含义 | 装配层该做什么 |
/// |---|---|---|
/// | `Ok(None)` | 空文件 / 全空白 | 用 `DEFAULT_BASE_URL`。这是常态，不是错误 |
/// | `Ok(Some(url))` | 有值且合法 | 用它（尾斜杠已去掉） |
/// | `Err(why)` | 有内容但不合法 | **用默认值，但要把 `why` 说出来** |
///
/// # ⚠️ 为什么必须校验 scheme
///
/// `ILinkClient` 是 `format!("{base_url}{endpoint}")` 拼的。写文件的人很容易写成
/// `ilinkai.weixin.qq.com`（漏了 `https://`）—— 拼出来是
/// `ilinkai.weixin.qq.com/ilink/bot/getupdates`，那是个**相对路径**，reqwest 报的是
/// 「builder error」，长得完全不像「地址写错了」。
///
/// 静默接受它 = 把一次配置错误变成一条看不懂的网络错误。所以宁可拒掉并说话。
pub fn parse_base_url(raw: &str) -> Result<Option<String>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    // 多行 = 文件被写坏了（贴了带换行的东西）。`trim` 只去首尾，中间那个换行会
    // 跟着拼进 URL，拼出来的地址里带 `\n`。宁可拒。
    if t.lines().count() > 1 {
        return Err(format!("有 {} 行，只允许一行", t.lines().count()));
    }
    let lower = t.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(format!("不是 http(s) 地址：{t}"));
    }
    let stripped = t.trim_end_matches('/');
    if stripped.len() <= "https://".len() {
        return Err(format!("只有 scheme，没有主机：{t}"));
    }
    Ok(Some(stripped.to_string()))
}

#[derive(Clone, PartialEq, Eq)]
pub struct WeixinConfig {
    /// 不带尾斜杠。`ILinkClient` 内部是 `format!("{base_url}{endpoint}")` 拼的。
    pub base_url: String,
    /// bot token（扫码登录换来的）。空串 = 还没登录过。
    ///
    /// ⚠️ 凭据级。不许进日志、不许进 `Debug` 的默认输出。
    pub token: String,
}

impl WeixinConfig {
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_string(),
            token: token.into(),
        }
    }

    /// 换接入点（登录响应里给的 `baseurl` 跟默认值不一致时用）。
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        let b = base_url.into();
        // 尾斜杠会让拼出来的 URL 变成 `https://x//ilink/bot/...` ——
        // 有些网关对双斜杠直接 404，而且那 404 长得像「接口没了」。
        self.base_url = b.trim_end_matches('/').to_string();
        self
    }

    /// token 里的 **bot id** —— 这个 adapter 现在代表微信侧的哪个机器人。
    ///
    /// 它是 [`MailAdapter::identity`] 的返回值，也是「库里那个游标还能不能用」
    /// 的唯一判据。
    ///
    /// 实测形态（2026-11-29 真 token）：
    ///
    /// ```text
    /// 735a7cad61e3@im.bot:0600005481f7a0b4de7ea2e72c439e202b6c0
    /// └── bot id ──┘└──────────── 后半段是凭据，不能外传 ────────┘
    /// ```
    ///
    /// **只取 `@` 前那一段**：重扫码换的是整个 token，但 bot id 只在前半段 ——
    /// 把后半段带进库（`mail_adapter_state.identity`）就等于把凭据存了第二份。
    pub fn bot_id(&self) -> Option<String> {
        parse_bot_id(&self.token)
    }
}

/// 从 token 里抽出 bot id。解析不出来就是 `None`，**不猜**。
///
/// # 为什么宁可 `None` 也不“尽量抽一个”
///
/// 这个值拿去做「换了账号吗」的比对。拿一段瞎猜的字符串当身份，
/// 会把「换了」判成「没换」—— 那比不做这道闸门更糟（至少现在它不声称自己验过了）。
///
/// 要求 `@` 后以 `im.bot` 开头：这是实测见过的唯一形态。哪天上游换域名，
/// 这里会静默退化成「不声明身份」，闸门失效但不会误判。
pub fn parse_bot_id(token: &str) -> Option<String> {
    let (id, rest) = token.trim().split_once('@')?;
    let id = id.trim();
    if id.is_empty() || !rest.starts_with("im.bot") {
        return None;
    }
    Some(id.to_string())
}

impl std::fmt::Debug for WeixinConfig {
    /// 手写 `Debug` 只为一件事：**别让 `{:?}` 把 token 打进日志。**
    ///
    /// 这不是洁癖 —— 我自己在 2026-11-28 的探针里就因为「把含 token 的 buf
    /// 打进日志」差点留证据在磁盘上。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WeixinConfig")
            .field("base_url", &self.base_url)
            .field(
                "token",
                &if self.token.is_empty() {
                    "<未设置>".to_string()
                } else {
                    format!("<{} 字节，已隐去>", self.token.len())
                },
            )
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_prints_the_token() {
        let cfg = WeixinConfig::new("0123456789ab@im.bot:060000deadbeef");
        let printed = format!("{cfg:?}");
        assert!(
            !printed.contains("deadbeef"),
            "token 泄露进了 Debug 输出：{printed}"
        );
        assert!(printed.contains("已隐去"));
    }

    #[test]
    fn trailing_slash_is_stripped() {
        // 双斜杠拼出来的 URL 在某些网关上是 404 —— 而 404 长得像「接口没了」，
        // 排查会从完全错误的方向开始。
        let c = WeixinConfig::new("t").with_base_url("https://example.com/");
        assert_eq!(c.base_url, "https://example.com");
    }

    #[test]
    fn default_base_url_is_the_one_we_measured_against() {
        assert_eq!(DEFAULT_BASE_URL, "https://ilinkai.weixin.qq.com");
    }

    #[test]
    fn empty_file_means_use_the_default() {
        // 常态：绝大多数 agent 没有这个文件。它必须是「正常」，不是「配置错误」。
        assert_eq!(parse_base_url("").unwrap(), None);
        assert_eq!(parse_base_url("  \r\n\t ").unwrap(), None);
    }

    #[test]
    fn a_plain_url_is_accepted_and_deslashed() {
        assert_eq!(
            parse_base_url("https://other.example.com\r\n").unwrap(),
            Some("https://other.example.com".to_string())
        );
        assert_eq!(
            parse_base_url("  https://other.example.com///  ").unwrap(),
            Some("https://other.example.com".to_string())
        );
    }

    #[test]
    fn missing_scheme_is_rejected_not_silently_used() {
        // 这一条是整段最重要的：漏 scheme 拼出来是相对路径，报错长得像别的东西。
        let e = parse_base_url("ilinkai.weixin.qq.com").unwrap_err();
        assert!(e.contains("http"), "报错要说清缺 scheme：{e}");
    }

    #[test]
    fn multiline_is_rejected() {
        let e = parse_base_url("https://a.example.com\nhttps://b.example.com").unwrap_err();
        assert!(e.contains("2 行"), "报错要说出实际行数：{e}");
    }

    #[test]
    fn scheme_only_is_rejected() {
        assert!(parse_base_url("https://").is_err());
        assert!(parse_base_url("https:///").is_err());
    }

    /// 实测形态（真 token 前半段，后半段凭据已换成假值）。
    const REAL_SHAPED: &str = "735a7cad61e3@im.bot:0600005481f7a0b4de7ea2e72c439e202b6c0";

    #[test]
    fn bot_id_is_taken_from_the_real_shaped_token() {
        let c = WeixinConfig::new(REAL_SHAPED);
        assert_eq!(c.bot_id().as_deref(), Some("735a7cad61e3"));
    }

    #[test]
    fn bot_id_never_carries_the_credential_half() {
        // 这个值会落进 `mail_adapter_state.identity`（库里的明文）。
        // 把它后半段带进去 = 把凭据存了第二份。
        let id = WeixinConfig::new(REAL_SHAPED).bot_id().unwrap();
        assert!(
            !id.contains("0600005481f7a0b4"),
            "bot id 不能带凭据段：{id}"
        );
        assert!(!id.contains('@'), "bot id 不能带 @：{id}");
    }

    #[test]
    fn bot_id_is_none_when_the_token_does_not_fit_the_shape() {
        // 拿瞎抽的值去比「换了账号吗」，会把「换了」判成「没换」——
        // 那比不做这道闸门更糟。所以解析不出来就必须说不知道。
        for t in ["", "   ", "nodomain", "@im.bot:abc", "abc@other.bot:x"] {
            assert_eq!(
                WeixinConfig::new(t).bot_id(),
                None,
                "这个 token 不该抽出身份：{t:?}"
            );
        }
    }

    #[test]
    fn bot_id_survives_a_trailing_newline() {
        // secrets 文件是从磁盘读来的，行尾会带 `\r\n`。
        let c = WeixinConfig::new(format!("{REAL_SHAPED}\r\n"));
        assert_eq!(c.bot_id().as_deref(), Some("735a7cad61e3"));
    }

    #[test]
    fn the_two_bots_from_todays_drill_are_distinguishable() {
        // 今天现场的两把 token：旧 78fe8a6aa06e → 新 735a7cad61e3。
        // 游标作废的全部依据就是这两个值不相等。
        let old = WeixinConfig::new("78fe8a6aa06e@im.bot:060000af56d7c5b0000000000000000000");
        let new = WeixinConfig::new(REAL_SHAPED);
        assert_ne!(old.bot_id(), new.bot_id());
        assert_eq!(old.bot_id().as_deref(), Some("78fe8a6aa06e"));
    }
}
