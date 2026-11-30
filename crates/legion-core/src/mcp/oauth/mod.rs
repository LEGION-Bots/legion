//! **MCP 的 OAuth：从「401」一路到「盘上有 token」**（#1058 阶段 1 / 2 / 3a-1）。
//!
//! # 三层，各回答一件事（**没做的那层别当成做了**）
//!
//! | 层 | 模块 | 输入 → 输出 | 有状态吗 |
//! |---|---|---|---|
//! | ① 积木 | [`discovery`] / [`registration`] / [`pkce`] / [`auth_url`] | PRM 地址 → 能点的授权 URL | 无 |
//! | ② 一次授权的全过程 | [`flow`]（`begin` + `complete`）/ [`loopback`] / [`exchange`] / [`store`] | 并发起 → token 落盘 | 有（端口、pending） |
//! | ③ 能被界面轮询的状态机 | [`connect`] | server id → 「现在到哪了」 | 有（一张按 id 的表） |
//! | 横切：事后能查 | [`audit`] | 被拒 / 刷新 / 断开 → 一行结构化日志 | 无 |
//!
//! ## ✅ 现在真的能点了（2026-11-30 订正）
//!
//! 下面那段「包里还点不出登录」是 **2026-11-29 之前的状态，已过期**。
//! #1058 关闭时在真机上验过：点「连接」→ 系统浏览器 → 回来连上 **77 个工具**；
//! 断开真的调了对方的撤销端点（断开前 `initialize` 回 200，断开后回 401 `invalid_token`，
//! 而 `expires_at` 还剩 57 分钟 —— 是秒销不是过期）。
//!
//! ⚠️ 留着下面那段是为了让人知道**当初缺什么**（IPC / 四态 / 弹浏览器 / 轮询），
//! 那四件分别在阶段 3a-1 / 3a-2 / 3a-3 补上了。
//!
//! ## ⚠️ 补上之前的状态（历史，勿作现状依据）
//!
//! | 有 | 还没有 |
//! |---|---|
//! | 发现链、DCR、PKCE、回环回调、换 token、刷新、落盘 | **IPC 命令**（界面上那个按钮）|
//! | 401 → 刷新 → 重试一次（[`super::client`] / [`super::transport`]）| **界面四态**（连接 / 授权中 / 已连接 / 断开）|
//! | 按 id 的状态机（[`connect`]）| **打开系统浏览器**（`open_with_default`，在 `src-tauri`）|
//!
//! ⇒ 用户真正看见「浏览器弹出来让我登录」要等阶段 3a-2。在那之前，
//! 界面上只有一句「要登录」（#1198 修的 `list`/`install` 那个出口）。
//!
//! ## 为什么 agent 不能替人点「同意」
//!
//! 浏览器里那个同意页要的是**用户自己的登录态**，agent 没有、也不该有。
//! 所以 `install` 只报 `needs_auth` + 入口地址，**不弹浏览器、不阻塞** ——
//! 那不是省事，是结构必然。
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

/// ⭐ #1237 ①：被拒 / 刷新 / 断开三条路**共用一个出口**的审计日志。
pub mod audit;
pub mod auth_url;
/// ⭐ 阶段 3a-1：把 `begin` / `complete` 装成**能被界面轮询的状态机**。
pub mod connect;
pub mod discovery;
pub mod error;
pub mod exchange;
pub mod flow;
pub mod http;
pub mod loopback;
pub mod pkce;
pub mod registration;
pub mod revoke;
pub mod session;
pub mod store;

pub use audit::{Audit, BearerMark, ClientMark};
pub use auth_url::{build, AuthRequest};
pub use connect::{AuthCoordinator, AuthState, CancelOutcome, DisconnectOutcome, Stage};
pub use discovery::{discover, AuthServer, DiscoverySource};
pub use error::OAuthError;
pub use exchange::{exchange_code, refresh, TokenSet};
pub use flow::{begin, PendingAuth};
pub use http::OauthHttp;
pub use loopback::{Callback, CancelSignal, LoopbackListener};
pub use pkce::Pkce;
pub use registration::dynamic_register;
pub use revoke::Revocation;
pub use store::{ClientRecord, TokenRecord};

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
