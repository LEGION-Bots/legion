//! **动态客户端注册**（RFC 7591）—— 让用户不必先去哪里申请一个 client_id。
//!
//! # 为什么它排在「预注册」后面（顺序是规格定的，不是我们挑的）
//!
//! | 方式 | 用户要做什么 | 我们的状态 |
//! |---|---|---|
//! | 预注册 | 去 provider 控制台点一次，把 client_id 抄进来 | **本模块不做**（那是配置，不是流程） |
//! | CIMD | 我们托管一份 HTTPS 上的 JSON | **做不了**（legion 是本机宿主，没有公网身份） |
//! | **DCR** | **什么都不用做** | ✅ 这里 |
//! | 问用户手填 | 同上，但更麻烦 | 兜底 |
//!
//! ⚠️ 2025-11-25 版的 MCP 授权规范把 CIMD 提到主力、DCR 降为 `MAY`，
//! draft 2026-07-28 里 DCR 标了 deprecated。**但这不影响现在做它**：
//!
//! - CIMD 要求一个公网 HTTPS 地址（`client_id` 就是那个 URL）——
//!   legion 是本机宿主，**没有**这个身份。不是「以后再说」，是结构上做不了。
//! - 预注册是唯一「永远可用」的路，但它要人动手 —— 那是 DCR 失败之后的兜底。
//!
//! ⇒ 三条路里，能自动化又不依赖公网身份的**只有 DCR**。
//!
//! # 一个刻意的转义：注册出来的 client 是**匿名**的
//!
//! `token_endpoint_auth_method: "none"`（公共客户端）。理由：我们是本机应用，
//! 没有安全的地方存 client_secret —— 写进配置文件等于让任何能读 profile 的
//! agent 拿到它。PKCE 就是替代方案（RFC 7636 §1 明说 S256 让 public client 安全）。
//!
//! ⚠️ 代价：注册表在 AS 那边会多一条匿名记录，且**我们不会去注销它**。
//! 这正是 CIMD 被推上台的原因（DCR 堆几千条匿名 client，AS 无法识别）。
//! 这条写在这里，是为了将来有人问「为什么我们的注册数只涨不跌」时有个答案。

use serde_json::{json, Value};

use super::discovery::AuthServer;
use super::error::OAuthError;
use super::http::OauthHttp;

/// 注册时用的客户端名字 —— 会显示在用户的授权页上（"legion 想访问你的账号"）。
pub const CLIENT_NAME: &str = "legion";

/// 到授权服务器现场注册一个 client，返回 `client_id`。
///
/// `redirect_uri` 必须**完全**是阶段 2 会去监听的那个地址（含端口）——
/// AS 会把它记下来，回调时逐字符比对。
pub fn dynamic_register(
    server: &AuthServer,
    redirect_uri: &str,
    http: &OauthHttp,
) -> Result<String, OAuthError> {
    let Some(endpoint) = server.registration_endpoint.as_deref() else {
        return Err(OAuthError::NoRegistration {
            issuer: server.issuer.clone(),
        });
    };

    let body = registration_body(redirect_uri);
    let doc = http.post_json(endpoint, &body)?;

    doc.get("client_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| OAuthError::BadDocument {
            url: endpoint.to_string(),
            detail: "注册成功了（2xx）但响应里没有 `client_id`".to_string(),
        })
}

/// 注册请求体（RFC 7591 §2 的客户端元数据）。
///
/// 单独抽出来是为了**能断整份 JSON**，而不是「发出去就算」——
/// 这单最容易错的地方是字段名（`redirect_uris` 是复数、
/// `token_endpoint_auth_method` 不是 `auth_method`），而错了对方也未必报错。
fn registration_body(redirect_uri: &str) -> Value {
    json!({
        "client_name": CLIENT_NAME,
        "redirect_uris": [redirect_uri],
        // 只要授权码。**不要** `implicit`（OAuth 2.1 已废弃）也不要 `password`。
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        // 公共客户端：没有 client_secret，安全性靠 PKCE。
        "token_endpoint_auth_method": "none",
    })
}

#[cfg(test)]
mod tests {
    use super::registration_body;

    #[test]
    fn 注册体逐字段对得上_rfc7591() {
        let v = registration_body("http://127.0.0.1:33418/callback");
        assert_eq!(v["client_name"], "legion");
        assert_eq!(v["redirect_uris"][0], "http://127.0.0.1:33418/callback");
        assert_eq!(v["grant_types"][0], "authorization_code");
        assert_eq!(v["grant_types"][1], "refresh_token");
        assert_eq!(v["response_types"][0], "code");
        // ⚠️ 这条是「公共客户端」的凭据策略：没有 secret，靠 PKCE。
        assert_eq!(v["token_endpoint_auth_method"], "none");
    }

    /// 反向控制：**不许**出现 secret 相关字段。
    ///
    /// 没有这条，「哪天有人好意加个 `client_secret` 字段」也是绿的，
    /// 而那等于把一份凭据塞进注册请求（还会被 AS 回显）。
    #[test]
    fn 注册体里没有_secret_字段() {
        let v = registration_body("http://127.0.0.1:1/c");
        let text = v.to_string();
        assert!(!text.contains("client_secret"), "{text}");
        assert!(!text.contains("password"), "{text}");
    }
}
