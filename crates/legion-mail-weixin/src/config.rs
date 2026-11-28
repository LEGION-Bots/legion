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
        let cfg = WeixinConfig::new("78fe8a6aa06e@im.bot:060000deadbeef");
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
}
