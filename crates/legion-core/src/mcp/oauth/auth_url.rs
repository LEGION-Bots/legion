//! **拼授权 URL** —— 这条链的最终产物，也是唯一会交给浏览器的字符串。
//!
//! # 这个字符串里有什么（每一个都不是可选的）
//!
//! | 参数 | 来源 | 少了会怎样 |
//! |---|---|---|
//! | `response_type=code` | 固定 | 授权服务器直接拒绝 |
//! | `client_id` | 预注册或 DCR | 同上 |
//! | `redirect_uri` | 阶段 2 会去监听的那个地址（含端口） | 同上；且必须与注册时**逐字符**一致 |
//! | `state` | [`super::pkce::random_token`] | 回调没法跟这次发起对上 ⇒ 回调可以被注入 |
//! | `code_challenge` | [`super::pkce::Pkce`] | 授权码谁拦到谁都能换 token |
//! | `code_challenge_method=S256` | 固定 | 有的 AS 会默认按 `plain` 处理 |
//! | `resource` | 这个 MCP server 的地址（RFC 8707） | token 的受众不明 ⇒ 换个 server 也能用 |
//! | `scope` | PRM / AS 元数据声明的那串 | 拿到的 token 权限可能不够 |
//!
//! # 为什么参数顺序要固定
//!
//! 不是规范要求（顺序无关），是为了**判据能断整串**。断整串的判据
//! 抓得住「参数名写错」「多了一个参数」「编码漏了一处」，
//! 而 `url.contains("code_challenge=")` 这种只抓得住「完全没写」。
//!
//! ⇒ 顺序就是上表那个顺序，改它就得改测试 —— 那是有意的摩擦。

use super::discovery::AuthServer;
use super::error::OAuthError;
use super::is_allowed_auth_endpoint;
use super::pkce::{random_token, Pkce};

/// 发起一次授权要带的东西。
#[derive(Debug, Clone)]
pub struct AuthRequest {
    pub client_id: String,
    /// ⚠️ 必须与注册时那个 `redirect_uris[0]` **逐字符相同**（含端口、含尾部斜杠）。
    pub redirect_uri: String,
    pub state: String,
    pub pkce: Pkce,
    /// RFC 8707 的 `resource` —— 这个 token 是发给**哪个** MCP server 用的。
    ///
    /// MCP 的授权规范要求客户端**必须**带它。不带的话，一个授权服务器签出的
    /// token 在它下面所有资源上都通用 —— 那正是 RFC 8707 要治的病。
    pub resource: Option<String>,
    pub scope: Option<String>,
}

impl AuthRequest {
    /// 造一个新的（自动生成 `state` 和 PKCE 对）。
    ///
    /// `resource` 传 MCP server 的地址（不是 PRM 的地址 —— PRM 是元数据，
    /// 资源是那个要调工具的地方）。
    pub fn new(
        client_id: impl Into<String>,
        redirect_uri: impl Into<String>,
        resource: Option<String>,
    ) -> Self {
        Self {
            client_id: client_id.into(),
            redirect_uri: redirect_uri.into(),
            state: random_token(),
            pkce: Pkce::generate(),
            resource,
            scope: None,
        }
    }

    pub fn with_scope(mut self, scope: Option<String>) -> Self {
        self.scope = scope.filter(|s| !s.trim().is_empty());
        self
    }
}

/// 拼出来。**返回值就是可以直接交给系统浏览器的那一串**。
pub fn build(server: &AuthServer, req: &AuthRequest) -> Result<String, OAuthError> {
    // ⚠️ 最后一道门（判据 J6）。`discover` 已经校过一次，但这里是**出口**：
    //    将来任何新调用方（比如阶段 2 从缓存里读出的 server 元数据）都从这里过。
    if !is_allowed_auth_endpoint(&server.authorization_endpoint) {
        return Err(OAuthError::DisallowedUrl {
            url: server.authorization_endpoint.clone(),
            why: "授权页面的地址既不是 https，也不是本机回环".to_string(),
        });
    }

    let mut pairs: Vec<(&str, String)> = vec![
        ("response_type", "code".to_string()),
        ("client_id", req.client_id.clone()),
        ("redirect_uri", req.redirect_uri.clone()),
        ("state", req.state.clone()),
        ("code_challenge", req.pkce.challenge().to_string()),
        // ⚠️ 必须显式写。有的 AS 在 `code_challenge_methods_supported` 里
        //    同时列了 `plain` 和 `S256`，不写就按第一项（`plain`）处理。
        ("code_challenge_method", "S256".to_string()),
    ];
    // RFC 8707。MCP 的规范要求必带；这里留 `Option` 是因为测试要能构造「不带」的情形。
    if let Some(r) = req.resource.as_deref().filter(|s| !s.is_empty()) {
        pairs.push(("resource", r.to_string()));
    }
    if let Some(s) = req.scope.as_deref().filter(|s| !s.trim().is_empty()) {
        pairs.push(("scope", s.to_string()));
    }

    let query = pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", form_encode(v)))
        .collect::<Vec<_>>()
        .join("&");

    // 授权端点本身**可能已经带 query**（少见但合法）。带的话用 `&` 接。
    let sep = if server.authorization_endpoint.contains('?') {
        '&'
    } else {
        '?'
    };
    Ok(format!("{}{sep}{query}", server.authorization_endpoint))
}

/// `application/x-www-form-urlencoded` 的百分号编码。
///
/// # 两条与「差不多」有关的约定
///
/// 1. **空格编成 `%20`，不是 `+`**。`+` 是 `application/x-www-form-urlencoded`
///    对**表单提交**的约定；OAuth 的 query 用 RFC 3986 的规则，
///    而 `+` 在 query 里是字面量的加号 ⇒ 编成 `+` 的 URI 里如果真出现空格会被解错。
/// 2. **`unreserved` 一个都不编**（`ALPHA / DIGIT / - . _ ~`）。
///    `~` 尤其容易漏：RFC 3986 说它是不保留字符，但老的 `escape()` 会编成 `%7E`。
///
/// 逐**字节**处理（不是逐字符）：UTF-8 的每个字节单独编，这也是规范要求。
fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{build, form_encode, AuthRequest};
    use crate::mcp::oauth::discovery::{AuthServer, DiscoverySource};
    use crate::mcp::oauth::error::OAuthError;
    use crate::mcp::oauth::pkce::Pkce;

    fn server(endpoint: &str) -> AuthServer {
        AuthServer {
            issuer: "https://as.example.com".into(),
            authorization_endpoint: endpoint.into(),
            token_endpoint: Some("https://as.example.com/token".into()),
            registration_endpoint: None,
            revocation_endpoint: None,
            code_challenge_methods: vec!["S256".into()],
            scopes_supported: vec![],
            source: DiscoverySource::AuthorizationServerMetadata {
                url: "https://as.example.com/.well-known/oauth-authorization-server".into(),
            },
            resource: "https://as.example.com/mcp".into(),
        }
    }

    fn req() -> AuthRequest {
        AuthRequest {
            client_id: "client-123".into(),
            redirect_uri: "http://127.0.0.1:33418/callback".into(),
            state: "st-abc".into(),
            // 用固定 verifier 让整串可断
            pkce: Pkce::from_verifier("fixed-verifier-for-test-0123456789abcdefghij"),
            resource: Some("https://mcp.example.com/mcp".into()),
            scope: None,
        }
    }

    #[test]
    fn 空格编成百分号二十_不是加号() {
        assert_eq!(form_encode("a b"), "a%20b");
    }

    #[test]
    fn 保留字符逐字节编码() {
        assert_eq!(
            form_encode("http://127.0.0.1:33418/callback"),
            "http%3A%2F%2F127.0.0.1%3A33418%2Fcallback"
        );
    }

    #[test]
    fn unreserved_一个都不编_含波浪号() {
        assert_eq!(form_encode("AZaz09-._~"), "AZaz09-._~");
    }

    #[test]
    fn 中文按_utf8_字节编() {
        // "中" = E4 B8 AD
        assert_eq!(form_encode("中"), "%E4%B8%AD");
    }

    /// 判据 J-URL（正向）：断**整串**，不是 contains。
    #[test]
    fn 拼出来的整串逐字符对得上() {
        let url = build(&server("https://as.example.com/authorize"), &req()).unwrap();
        let expected = format!(
            "https://as.example.com/authorize\
             ?response_type=code\
             &client_id=client-123\
             &redirect_uri=http%3A%2F%2F127.0.0.1%3A33418%2Fcallback\
             &state=st-abc\
             &code_challenge={}\
             &code_challenge_method=S256\
             &resource=https%3A%2F%2Fmcp.example.com%2Fmcp",
            req().pkce.challenge()
        );
        assert_eq!(url, expected);
    }

    /// `scope` 有才带；空白串当没传（不是带一个空的 `scope=`）。
    #[test]
    fn scope_为空时不带这个参数() {
        let no_scope = build(&server("https://as/x"), &req()).unwrap();
        assert!(!no_scope.contains("scope="), "{no_scope}");

        let blank = build(
            &server("https://as/x"),
            &req().with_scope(Some("   ".into())),
        )
        .unwrap();
        assert!(!blank.contains("scope="), "空白 scope 不该带：{blank}");

        let with = build(
            &server("https://as/x"),
            &req().with_scope(Some("read write".into())),
        )
        .unwrap();
        assert!(with.ends_with("&scope=read%20write"), "{with}");
    }

    /// ⚠️ `resource` 是这个 token 的**受众**。少了它，Token 在 AS 下所有资源通用
    /// —— 那正是 RFC 8707 要治的病。这条守的是「别为了少一个参数把它省掉」。
    #[test]
    fn resource_在_url_里() {
        let url = build(&server("https://as/x"), &req()).unwrap();
        assert!(
            url.contains("&resource=https%3A%2F%2Fmcp.example.com%2Fmcp"),
            "{url}"
        );
    }

    /// 授权端点自带 query 时用 `&` 接，不能拼出两个 `?`。
    #[test]
    fn 端点自带_query_时用_amp_接() {
        let url = build(&server("https://as/authorize?tenant=1"), &req()).unwrap();
        assert!(
            url.starts_with("https://as/authorize?tenant=1&response_type=code"),
            "{url}"
        );
        assert_eq!(url.matches('?').count(), 1);
    }

    /// 判据 J6：出口再校一次。`discover` 校过不代表这条路上没有别的来源。
    #[test]
    fn 明文公网地址拒绝拼_url() {
        let e = build(&server("http://as.example.com/authorize"), &req()).unwrap_err();
        assert!(matches!(e, OAuthError::DisallowedUrl { .. }), "{e:?}");
    }

    #[test]
    fn 回环地址放行() {
        assert!(build(&server("http://127.0.0.1:9000/authorize"), &req()).is_ok());
    }

    /// `AuthRequest::new` 每次给不同的 state / PKCE —— 没有这条，
    /// 「每次都用同一个 state」也是绿的（而那正是回调注入的入口）。
    #[test]
    fn 新建请求的_state_和_pkce_每次不同() {
        let a = AuthRequest::new("c", "http://127.0.0.1:1/cb", None);
        let b = AuthRequest::new("c", "http://127.0.0.1:1/cb", None);
        assert_ne!(a.state, b.state);
        assert_ne!(a.pkce.verifier(), b.pkce.verifier());
    }
}
