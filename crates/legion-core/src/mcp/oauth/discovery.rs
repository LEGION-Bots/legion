//! **发现链**：从一个 PRM 地址走到授权服务器的元数据（#1058 阶段 1）。
//!
//! ```text
//! 401 的 WWW-Authenticate
//!   └─ resource_metadata="https://mcp.example.com/.well-known/oauth-protected-resource"
//!        └─ GET 它（RFC 9728 受保护资源元数据）→ authorization_servers[0]
//!             └─ GET 授权服务器元数据（RFC 8414，OIDC 兜底）→ authorization_endpoint
//! ```
//!
//! # 两次文档、四个会失败的地方
//!
//! | 失败点 | 报什么 | 谁的锅 |
//! |---|---|---|
//! | PRM 取不到 | [`OAuthError::Network`] / [`OAuthError::Timeout`] / [`OAuthError::Http`] | 网络或对方 |
//! | PRM 里 `authorization_servers` 是空的 | [`OAuthError::BadDocument`] | **对方**（**不猜** origin） |
//! | AS 元数据哪个位置都没有 | [`OAuthError::Http`] `status: 404` | 对方没发布 |
//! | AS 元数据缺 `authorization_endpoint` | [`OAuthError::BadDocument`] | 对方 |
//!
//! # ⚠️ 一条刻意不做的事：不拿 MCP server 的 origin 当 issuer
//!
//! 参考实现有这条兜底（旧版 MCP 客户端的做法：没有 `resource_metadata` 时，
//! 假定 MCP server 自己就是授权服务器）。我们**不做**，理由有两条：
//!
//! 1. 我们的入口就是 `resource_metadata`（阶段 0 从挑战头里读出来的）——
//!    没有它我们根本不知道有这回事，也就不会走到这里。
//! 2. 猜错了的代价不对称：多试一个地址是省一次失败，猜错了是**去别人的域名上
//!    要授权**。参考实现自己也把这种情况标成 `source: "origin"`，
//!    明确区分「文档说的」和「我们猜的」—— 我们选择不猜，就没有这个歧义。

use std::collections::BTreeSet;

use serde_json::Value;

use super::error::OAuthError;
use super::http::OauthHttp;
use super::is_allowed_auth_endpoint;

/// 授权服务器的元数据（只留我们真用得上的字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthServer {
    /// 元数据里的 `issuer`（RFC 8414 要求必须有）。
    pub issuer: String,
    /// 用户要去点的那一页。
    pub authorization_endpoint: String,
    /// 换 token 用（阶段 2 的另一半用；这里只负责读出来）。
    pub token_endpoint: Option<String>,
    /// 动态注册端点（RFC 7591）。`None` ⇒ 只能走预注册。
    pub registration_endpoint: Option<String>,
    /// 撤销端点（RFC 7009）。`None` ⇒ 对方没声明，断开时撤不掉授权。
    ///
    /// ## ⚠️ 不能从 `token_endpoint` 推
    ///
    /// RFC 7009 §2 定义为**另一个**端点；但真实世界里两者可能是同一地址
    /// （2026-11-29 实测 Sentry：`revocation_endpoint` 就等于它的 `token_endpoint`）。
    /// 那看似冗余，但**那是它自己说的** —— 我们从元数据里读，不按「应该不一样」
    /// 去猜一个地址出来（那会让请求打到一个没人处理的路径上）。
    pub revocation_endpoint: Option<String>,
    /// 对方**声明**支持的 PKCE 方法。
    ///
    /// ⚠️ **空 = 没声明，不是不支持**（RFC 8414 §2 说这个字段是 OPTIONAL）。
    /// 「声明了但不含 S256」在 [`discover`] 里就直接失败了，走不到这里。
    pub code_challenge_methods: Vec<String>,
    /// 对方声明支持的 scope（PRM 与 AS 元数据的并集，去掉空串）。
    ///
    /// 为什么取并集：两层都可能声明（RFC 9728 的 PRM 有 `scopes_supported`，
    /// RFC 8414 的 AS 元数据也有）。授权时要带的那一串以 **PRM** 为准
    /// （它说的是「这个资源要什么」），但 AS 元数据里多出来的也要能看见。
    pub scopes_supported: Vec<String>,
    /// 这份元数据是**从哪个 URL 读到的** —— 诊断用，也是「别猜」这条原则的物证。
    pub source: DiscoverySource,
    /// ⭐ **受保护资源的标识符**（RFC 8707 的 `resource`）。
    ///
    /// 它决定授权服务器签出来的 token **是给谁的**。必须出现在两处，且值一样：
    /// 授权请求的 `resource` 参数、换 token / 刷新的 form。
    ///
    /// ## 为什么放在这里、而不让调用方传
    ///
    /// 唯一正确的来源是 **PRM 文档里的 `resource`**（RFC 9728 §2 列为 REQUIRED）。
    /// 调用方手里只有 PRM 的**地址** —— 不 GET 就不知道这个值。
    /// 上一版让它做参数，结果是「存在但无法正确填写」：传 MCP server 的 URL
    /// 能编译、传空串也能编译，**两种都错**（2026-11-29 实测：Linear 对
    /// `resource=Linear` 回 HTTP 200，正文却是“must be a valid absolute URI”）。
    pub resource: String,
}

/// 元数据的来源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoverySource {
    /// RFC 8414 的 well-known 位置。
    AuthorizationServerMetadata { url: String },
    /// OIDC 的 `/.well-known/openid-configuration`（老一些的 AS 只有这个）。
    OpenIdConfiguration { url: String },
}

impl DiscoverySource {
    pub fn url(&self) -> &str {
        match self {
            Self::AuthorizationServerMetadata { url } | Self::OpenIdConfiguration { url } => url,
        }
    }
}

/// 从 PRM 地址做完整发现。
///
/// `prm_url` 是**数据**（阶段 0 从 `WWW-Authenticate` 里读出来的），
/// 不是我们拼的 —— 拼出来的地址不在本函数的职责里。
pub fn discover(prm_url: &str, http: &OauthHttp) -> Result<AuthServer, OAuthError> {
    let prm = http.get_json(prm_url)?;

    let issuers = string_array(&prm, "authorization_servers");
    let Some(issuer) = issuers.first().cloned() else {
        return Err(OAuthError::BadDocument {
            url: prm_url.to_string(),
            detail: "`authorization_servers` 不存在或者是空的 —— 我们不拿 MCP server 的 \
                     origin 去猜授权服务器（猜错了会在别人的域名上要授权）"
                .to_string(),
        });
    };

    let prm_scopes = string_array(&prm, "scopes_supported");

    // ⭐ `resource` 只能来自这里（RFC 9728 §2 列为 REQUIRED）。
    //
    // ⚠️ 缺了**不猜**：没有任何依据能从这里推出一个正确的值 —— 猜一个
    //    「大概是 MCP server 的地址吧」在对方启用了 audience restriction 时
    //    会签出一把不被目标 server 认的票，界面上表现成「登了但用不了」，
    //    而这种错要查很久。
    let resource = prm_resource(&prm, prm_url)?;

    // 逐个位置试。**404 才算「这里没有」**，其它错误立刻返回 ——
    // 一个 500 或连不上，说明这个 origin 本身有问题，换路径也一样。
    let candidates = metadata_urls(&issuer);
    if candidates.is_empty() {
        return Err(OAuthError::BadDocument {
            url: prm_url.to_string(),
            detail: format!("`authorization_servers[0]` 不是合法地址：{issuer}"),
        });
    }

    let mut tried: Vec<String> = Vec::new();
    let mut last_404: Option<String> = None;
    for (url, kind) in candidates {
        tried.push(url.clone());
        match http.get_json(&url) {
            Ok(doc) => {
                let source = match kind {
                    Kind::As => DiscoverySource::AuthorizationServerMetadata { url: url.clone() },
                    Kind::Oidc => DiscoverySource::OpenIdConfiguration { url: url.clone() },
                };
                let mut s = build_auth_server(&issuer, &url, doc, source, &prm_scopes)?;
                s.resource = resource.clone();
                return Ok(s);
            }
            Err(OAuthError::Http { status: 404, .. }) => {
                last_404 = Some(url);
            }
            Err(e) => return Err(e),
        }
    }

    // 全 404：把「试过哪些」列出来 —— 否则人只知道「没找到」，不知道我们找过哪。
    Err(OAuthError::Http {
        url: last_404.unwrap_or_else(|| issuers.join(", ")),
        status: 404,
        detail: format!("试过这些位置，都是 404：{}", tried.join(" · ")),
    })
}

/// RFC 8414 §3.1 的位置，按「最可能」到「兜底」排。
///
/// issuer 带路径时（`https://as.example.com/tenant1`）有两个位置要试：
///
/// ```text
/// https://as.example.com/.well-known/oauth-authorization-server/tenant1
/// https://as.example.com/tenant1/.well-known/oauth-authorization-server
/// ```
///
/// 不带路径时这两个是同一个 URL ⇒ 去重。
///
/// ⚠️ 第三条（OIDC）不是 RFC 8414 的，但它救得了一批「只实现了 OIDC discovery」
/// 的老 AS —— 而 OIDC 的元数据里同样有 `authorization_endpoint`。
fn metadata_urls(issuer: &str) -> Vec<(String, Kind)> {
    let Some(o) = split_origin(issuer) else {
        return Vec::new();
    };
    let path = o.path; // "" 或 "/xxx"，已去尾斜杠
    let mut out: Vec<(String, Kind)> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    // ① RFC 8414 的「well-known 在前、路径在后」
    let a = format!(
        "{}://{}/.well-known/oauth-authorization-server{}",
        o.scheme, o.authority, path
    );
    if seen.insert(a.clone()) {
        out.push((a, Kind::As));
    }
    // ② RFC 8414 的「路径在前」
    let b = format!(
        "{}://{}{}/.well-known/oauth-authorization-server",
        o.scheme, o.authority, path
    );
    if seen.insert(b.clone()) {
        out.push((b, Kind::As));
    }
    // ③ OIDC discovery（兜底）
    let c = format!(
        "{}://{}{}/.well-known/openid-configuration",
        o.scheme, o.authority, path
    );
    if seen.insert(c.clone()) {
        out.push((c, Kind::Oidc));
    }
    out
}

#[derive(Clone, Copy)]
enum Kind {
    As,
    Oidc,
}

fn build_auth_server(
    issuer_hint: &str,
    url: &str,
    doc: Value,
    source: DiscoverySource,
    prm_scopes: &[String],
) -> Result<AuthServer, OAuthError> {
    // ⚠️ 元数据里的 `issuer` 优先于 PRM 里那个 —— 前者是授权服务器**自己说的**。
    let issuer = doc
        .get("issuer")
        .and_then(Value::as_str)
        .unwrap_or(issuer_hint)
        .to_string();

    let bad = |detail: &str| OAuthError::BadDocument {
        url: url.to_string(),
        detail: detail.to_string(),
    };

    let authorization_endpoint = doc
        .get("authorization_endpoint")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| bad("缺 `authorization_endpoint` —— 没有它就没有可以去点的授权页"))?;

    // 判据 J6：地址来自对方的文档，每一跳都是别人写的字符串。
    if !is_allowed_auth_endpoint(&authorization_endpoint) {
        return Err(OAuthError::DisallowedUrl {
            url: authorization_endpoint,
            why: "授权页面的地址既不是 https，也不是本机回环".to_string(),
        });
    }

    let code_challenge_methods = string_array(&doc, "code_challenge_methods_supported");

    // ⚠️ **只有「声明了但不含 S256」才是失败**。
    //
    // 空 vec 有两种可能：字段不存在（RFC 8414 说 OPTIONAL）或者字段是空数组。
    // 前者是「不知道」，后者是「一个都不支持」—— 但两者都**不足以否决**：
    // 我们的下一步动作相同（照 S256 发），区别只是失败时谁报错。
    // 把它当成「不支持」会误杀一批只是没声明这个可选字段的 AS。
    if !code_challenge_methods.is_empty() && !code_challenge_methods.iter().any(|m| m == "S256") {
        return Err(OAuthError::UnsupportedPkce {
            issuer,
            offered: code_challenge_methods,
        });
    }

    let token_endpoint = doc
        .get("token_endpoint")
        .and_then(Value::as_str)
        .map(str::to_string);
    let registration_endpoint = doc
        .get("registration_endpoint")
        .and_then(Value::as_str)
        .map(str::to_string);
    // ⚠️ 只读、不推。缺了就是 `None` —— 断开时如实报「对方没提供撤销端点」，
    //    而不是拿 `token_endpoint` 顶上（那是猜，而且失败时文案会指向错的地方）。
    let revocation_endpoint = doc
        .get("revocation_endpoint")
        .and_then(Value::as_str)
        .map(str::to_string);

    let mut scopes: Vec<String> = prm_scopes.to_vec();
    for s in string_array(&doc, "scopes_supported") {
        if !scopes.contains(&s) {
            scopes.push(s);
        }
    }

    Ok(AuthServer {
        issuer,
        authorization_endpoint,
        token_endpoint,
        registration_endpoint,
        revocation_endpoint,
        code_challenge_methods,
        scopes_supported: scopes,
        source,
        // 真实的 `resource` 由 [`discover`] 从 PRM 填 —— 这个默认值只是让
        // 构造点少一个必填字段的噪音；**没人读它**（`discover` 一定覆盖）。
        resource: String::new(),
    })
}

/// 从 PRM 文档里取 `resource`，**不猜**。
///
/// 两个失败分开报，因为它们对「该找谁」的指向不同：都没有是该 server 的实现
/// 缺字段，值不合法是它填错了 —— 都属于「报给它那边」，但文案要能让人
/// 一眼看出是哪一种。
fn prm_resource(prm: &Value, prm_url: &str) -> Result<String, OAuthError> {
    let bad = |detail: String| OAuthError::BadDocument {
        url: prm_url.to_string(),
        detail,
    };

    match prm.get("resource").and_then(Value::as_str) {
        None => Err(bad(
            "`resource` 不存在（RFC 9728 §2 要求它必须有）—— 它是授权时告诉授权服务器\
             “这张票是给谁的”的唯一依据，我们不拿别的值去猜"
                .to_string(),
        )),
        Some(v) if !is_absolute_uri(v) => Err(bad(format!(
            "`resource` 不是绝对 URI：{v}（RFC 8707 要求 `scheme://host[/path]`）\
             —— 原样发出去对方会拒绝签票，或者签出一把不被目标 server 认的票"
        ))),
        Some(v) => Ok(v.to_string()),
    }
}

/// `scheme://authority` 形状就够 —— 这里**不**限定 https。
///
/// 为什么不复用 [`super::is_allowed_auth_endpoint`]：那条守的是「授权码会被送到
/// 哪里」，所以必须 https 或字面量回环；`resource` 只是一个**标识符**，
/// 对方怎么写是它的事（RFC 8707 §2 只要求绝对 URI）。把两条判据合并会让
/// 两条各自的意图都模糊掉。
fn is_absolute_uri(s: &str) -> bool {
    let Some((scheme, rest)) = s.split_once("://") else {
        return false;
    };
    if scheme.is_empty() || rest.is_empty() {
        return false;
    }
    // scheme 只允许 RFC 3986 的字符集，且不能以数字开头
    if !scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
    {
        return false;
    }
    if !scheme
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return false;
    }
    // authority 不能是空的（`https:///x` 这种）
    !rest.starts_with('/')
}

/// 读一个「字符串数组」字段。
///
/// ⚠️ 不是数组、或者元素里有非字符串 ⇒ **只跳过坏元素，不整个失败**。
/// 理由：这类字段是可选信息，一个 AS 在 `scopes_supported` 里混个 `null`
/// 不该让整个登录链断掉 —— 该硬失败的是 `authorization_endpoint` 那种必需品。
fn string_array(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 把一个 URL 拆成 `scheme` / `authority` / `path`（path 已去尾斜杠，根路径为空串）。
struct OriginParts<'a> {
    scheme: &'a str,
    authority: &'a str,
    path: &'a str,
}

fn split_origin(url: &str) -> Option<OriginParts<'_>> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme.is_empty() || rest.is_empty() {
        return None;
    }
    // authority 到第一个 `/`、`?`、`#` 为止。
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.is_empty() {
        return None;
    }
    // path 到 `?` / `#` 为止，去掉尾斜杠（根路径 ⇒ ""）。
    let path_end = tail.find(['?', '#']).unwrap_or(tail.len());
    let path = tail[..path_end].trim_end_matches('/');
    Some(OriginParts {
        scheme,
        authority,
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::{metadata_urls, split_origin, Kind};

    #[test]
    fn 拆出_scheme_authority_path() {
        let o = split_origin("https://as.example.com/tenant1").unwrap();
        assert_eq!(o.scheme, "https");
        assert_eq!(o.authority, "as.example.com");
        assert_eq!(o.path, "/tenant1");
    }

    #[test]
    fn 根路径算空串_尾斜杠去掉() {
        assert_eq!(split_origin("https://a.com").unwrap().path, "");
        assert_eq!(split_origin("https://a.com/").unwrap().path, "");
        assert_eq!(split_origin("https://a.com/x/").unwrap().path, "/x");
    }

    #[test]
    fn 非法地址返回_none() {
        assert!(split_origin("as.example.com").is_none());
        assert!(split_origin("https://").is_none());
        assert!(split_origin("").is_none());
    }

    /// 带路径的 issuer 要试**两个** RFC 8414 位置 + OIDC，共 3 个。
    #[test]
    fn 带路径的_issuer_有三个候选且顺序固定() {
        let v = metadata_urls("https://as.example.com/tenant1");
        let urls: Vec<&str> = v.iter().map(|(u, _)| u.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://as.example.com/.well-known/oauth-authorization-server/tenant1",
                "https://as.example.com/tenant1/.well-known/oauth-authorization-server",
                "https://as.example.com/tenant1/.well-known/openid-configuration",
            ]
        );
        assert!(matches!(v[2].1, Kind::Oidc));
    }

    /// 不带路径时前两个是同一个 URL ⇒ **必须去重**（否则多打一次无谓的请求，
    /// 而且 404 的「试过哪些」里会出现两遍同一个地址，看起来像我们搞错了）。
    #[test]
    fn 无路径的_issuer_只有两个候选() {
        let v = metadata_urls("https://as.example.com");
        let urls: Vec<&str> = v.iter().map(|(u, _)| u.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://as.example.com/.well-known/oauth-authorization-server",
                "https://as.example.com/.well-known/openid-configuration",
            ]
        );
    }
}
