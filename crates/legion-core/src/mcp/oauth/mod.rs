//! **MCP 的 OAuth：发现链 + 客户端注册 + PKCE + 授权 URL**（#1058 阶段 1/2 的无状态那一半）。
//!
//! # 这一模块到哪为止（**没做的别当成做了**）
//!
//! 输入是一个**已经拿到的** PRM 地址（`401` 的 `WWW-Authenticate` 里读出来的，
//! 见 [`super::transport`] 里读挑战头那一段），
//! 输出是一个**可以让人去点的授权 URL**。
//!
//! | 做 | 不做 |
//! |---|---|
//! | 取 PRM 文档（RFC 9728） | **不起** loopback 监听 |
//! | 取授权服务器元数据（RFC 8414 / OIDC） | **不收**回调、**不换** token |
//! | DCR 现场注册 client（RFC 7591） | **不落盘**任何凭据 |
//! | PKCE S256（RFC 7636） | 不弹浏览器（那是 UI 层的事） |
//! | 拼授权 URL（含 RFC 8707 的 `resource`） | 不刷新 token |
//!
//! ⇒ 这一层的产物是**积木**，全程无端口、无状态机、无落盘 ⇒ 判据可以离线跑。
//! 「起监听 → 开浏览器 → 收 code → 换 token」是下一单（阶段 2 的另一半），
//! 它调的就是这里的 [`discovery::discover`] / [`registration::dynamic_register`] /
//! [`auth_url::build`]。
//!
//! # 为什么不放在 `legion-ides`
//!
//! 判据跟 `mcp/mod.rs` 顶部那条一样：**机制在 core，策略在边界**。
//! 这里没有一处需要知道「谁是当前 agent」「UI 长什么样」——
//! 它只把 URL 翻译成 URL。UI 侧只负责「把哪个字符串交给系统浏览器」。
//!
//! # 三条会让人踩的约定
//!
//! 1. **不猜**。PRM 里没有 `authorization_servers` ⇒ 报错，不拿 MCP server 的
//!    origin 充当 issuer（那是旧版客户端的做法，猜错了会在别人的域名上要授权）。
//! 2. **不降级**。授权服务器声明了 `code_challenge_methods_supported` 但不含
//!    `S256` ⇒ 直接失败。**缺失**是另一回事（RFC 8414 说这个字段可选）——
//!    缺失时按 S256 发，发错了让对方报错，而不是我们静默用 `plain`。
//! 3. **每个请求自己的超时**。发现链上的每次 GET 都不挂在
//!    [`super::transport::HTTP_TIMEOUT_GLOBAL`] 上 —— 那个值是「一次工具调用」的
//!    预算（120s），拿它去等一个元数据文档会让「对方不答」拖成两分钟。

pub mod auth_url;
pub mod discovery;
pub mod error;
pub mod exchange;
pub mod flow;
pub mod http;
pub mod loopback;
pub mod pkce;
pub mod registration;
pub mod session;
pub mod store;

pub use auth_url::{build, AuthRequest};
pub use discovery::{discover, AuthServer, DiscoverySource};
pub use error::OAuthError;
pub use exchange::{exchange_code, refresh, TokenSet};
pub use flow::{begin, PendingAuth};
pub use http::OauthHttp;
pub use loopback::{Callback, LoopbackListener};
pub use pkce::Pkce;
pub use registration::dynamic_register;
pub use store::TokenRecord;

/// 授权服务器地址允许的形态（判据 J6）。
///
/// 为什么必须查：授权 URL 里最终会带 **authorization code**，把 code 送到
/// 攻击者服务器 = 把登录态交出去。而这条链上的地址来自**对方的文档**
/// （PRM → `authorization_servers` → AS 元数据的 `authorization_endpoint`），
/// 每一跳都是别人写的字符串。
///
/// 放行的两类（RFC 8252 §7.3 / OAuth 2.1）：
///
/// - `https://…` —— 正常；
/// - `http://127.0.0.1:{port}` / `http://[::1]:{port}` —— 本机回环，
///   **只用于测试**（本地开发用的 AS 没有 TLS 是常态，而回环不出机器）。
///
/// ⚠️ 刻意**不**放行 `http://localhost` —— 它要先解析，解析结果由
/// `/etc/hosts` 和 DNS 决定，等于把「是不是本机」交给一个可改的文件。
/// 参考实现也只认 `https:` 或字面量回环。
pub fn is_allowed_auth_endpoint(url: &str) -> bool {
    let Some((scheme, after)) = url.split_once("://") else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("https") {
        // 空主机（`https://`）算无效 —— 但那是解析的事，这里只管协议。
        return !after.is_empty();
    }
    if !scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    // 只认**字面量**回环地址，不认主机名。
    let host_port = after.split('/').next().unwrap_or("");
    host_port.starts_with("127.0.0.1:") || host_port.starts_with("[::1]:")
}

#[cfg(test)]
mod tests {
    use super::is_allowed_auth_endpoint;

    #[test]
    fn https_放行() {
        assert!(is_allowed_auth_endpoint("https://as.example.com/authorize"));
        assert!(is_allowed_auth_endpoint("HTTPS://AS.EXAMPLE.COM/x"));
    }

    #[test]
    fn 字面量回环的_http_放行() {
        assert!(is_allowed_auth_endpoint("http://127.0.0.1:8080/authorize"));
        assert!(is_allowed_auth_endpoint("http://[::1]:8080/authorize"));
    }

    /// 判据 J6 的**反向控制**：没有这一条，「什么都放行」也是绿的。
    #[test]
    fn 明文_http_到非回环一律拒绝() {
        for bad in [
            "http://as.example.com/authorize",
            "http://192.168.1.10:8080/authorize",
            // ⚠️ `localhost` 不在白名单里 —— 它是主机名，解析结果可被 /etc/hosts 改。
            "http://localhost:8080/authorize",
        ] {
            assert!(!is_allowed_auth_endpoint(bad), "不该放行：{bad}");
        }
    }

    #[test]
    fn 非_http_协议拒绝() {
        for bad in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "ftp://as.example.com/authorize",
            "//as.example.com/authorize",
            "",
        ] {
            assert!(!is_allowed_auth_endpoint(bad), "不该放行：{bad}");
        }
    }
}
