//! **发现链走真 HTTP**（#1058 阶段 1 的判据）。
//!
//! # 为什么不在单测里 mock 一个文档对象
//!
//! 单测能证明「给定一份 JSON，解析得对」。它证明不了这一单真正容易错的三个地方：
//!
//! 1. **地址是拼出来的**。「带路径的 issuer 要试 RFC 8414 的两个位置」——
//!    拼错了，mock 里看不出来，真机上是 404。
//! 2. **404 的语义**。第一个位置 404 要继续试下一个，不是当场失败。
//! 3. **错误分类**。同一次失败，`Network` / `Timeout` / `Http{404}` 的下一步动作
//!    完全不同。压成一句「发现失败」，界面上就又回到阶段 0 修掉的那个毛病。
//!
//! ⇒ 这里起**真 TCP server**，`OauthHttp` 走完整的 ureq 路径。
//!
//! ⚠️ 夹具的两条硬要求（PR #1175 在 Windows 上红过，`os error 10054`）：
//!
//! - **必须把整个请求（含 body）读完再回包**，否则 Windows 发 RST 而不是 FIN，
//!   对端手上写好的响应被连接重置吃掉 —— 症状是「产品连不上」，真凶是夹具。
//! - 回包后 `shutdown(Write)` + 限时排空到 EOF，让对端先见到 FIN。

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use legion_core::mcp::oauth::auth_url::{build, AuthRequest};
use legion_core::mcp::oauth::discovery::{discover, DiscoverySource};
use legion_core::mcp::oauth::error::OAuthError;
use legion_core::mcp::oauth::http::OauthHttp;
use legion_core::mcp::oauth::registration::dynamic_register;

const PRM_PATH: &str = "/.well-known/oauth-protected-resource";
const AS_PATH: &str = "/.well-known/oauth-authorization-server";
/// 在 body 里代表「这个假 server 自己的地址」的占位符。
///
/// 为什么需要它：发现链里的 `issuer` 必须**等于**假 server 自己的地址，
/// 否则 `discover` 会去连一个真实域名。而端口是 `bind :0` 之后才知道的 ——
/// 所以 body 先在写的时候留占位符，`start` 拿到端口再替换。
const BASE: &str = "__BASE__";

// ==================== 夹具 ====================

/// 一个按**路径**路由的假 OAuth 服务器。
struct FakeServer {
    base: String,
    /// 收到过的请求路径（按到达顺序）—— 判据要断「试过哪些位置、试了几个」。
    hits: Arc<Mutex<Vec<String>>>,
}

impl FakeServer {
    fn base(&self) -> &str {
        &self.base
    }

    fn hits(&self) -> Vec<String> {
        self.hits.lock().unwrap().clone()
    }

    fn prm_url(&self) -> String {
        format!("{}{}", self.base, PRM_PATH)
    }
}

/// 起一个假 server。`routes` 是 `(路径, 状态码, body)`；body 里的 [`BASE`] 会被替换。
///
/// 没有匹配的路径 ⇒ 404（这就是「对方没发布这份文档」）。
fn start(routes: &[(&str, u16, &str)]) -> FakeServer {
    let l = TcpListener::bind("127.0.0.1:0").expect("bind 失败");
    let port = l.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");
    let table: HashMap<String, (u16, String)> = routes
        .iter()
        .map(|(p, s, b)| (p.to_string(), (*s, b.replace(BASE, &base))))
        .collect();
    let hits = Arc::new(Mutex::new(Vec::new()));
    let h2 = Arc::clone(&hits);

    std::thread::spawn(move || {
        for stream in l.incoming() {
            let Ok(mut s) = stream else { break };
            let req = read_full_request(&mut s);
            let path = request_path(&req);
            h2.lock().unwrap().push(path.clone());
            let (status, body) = table
                .get(&path)
                .cloned()
                .unwrap_or_else(|| (404, "{\"error\":\"not found\"}".to_string()));
            write_response(&mut s, status, &body);
        }
    });

    FakeServer { base, hits }
}

/// 读到**完整**请求（头 + `Content-Length` 指定的 body）为止。见文件头那两条硬要求。
fn read_full_request(s: &mut std::net::TcpStream) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        match s.read(&mut tmp) {
            Ok(0) | Err(_) => return buf,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
                    let want = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    let mut have = buf.len() - (pos + 4);
                    while have < want {
                        match s.read(&mut tmp) {
                            Ok(0) | Err(_) => return buf,
                            Ok(n) => {
                                buf.extend_from_slice(&tmp[..n]);
                                have += n;
                            }
                        }
                    }
                    return buf;
                }
            }
        }
    }
}

/// 请求行里的路径（`GET /a/b?x=1 HTTP/1.1` ⇒ `/a/b`）。
fn request_path(req: &[u8]) -> String {
    let head = String::from_utf8_lossy(req);
    let first = head.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let _method = parts.next();
    let target = parts.next().unwrap_or("/");
    target.split('?').next().unwrap_or("/").to_string()
}

fn write_response(s: &mut std::net::TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Unknown",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Length: {}\r\n\
         Content-Type: application/json\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(resp.as_bytes());
    let _ = s.flush();
    let _ = s.shutdown(std::net::Shutdown::Write);
    // 排空：带上限，别为一个不关连接的对端把线程挂死。
    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
    let mut sink = [0u8; 512];
    while let Ok(n) = s.read(&mut sink) {
        if n == 0 {
            break;
        }
    }
}

fn http() -> OauthHttp {
    // 测试里把超时压短：`Timeout` 那条判据要毫秒级复现，不能等 10 秒。
    OauthHttp::with_timeout(Duration::from_millis(500))
}

/// 一份标准形状的 PRM（RFC 9728）。`issuer` 传 [`BASE`]。
fn prm_body(issuer: &str) -> String {
    format!(
        r#"{{"resource":"https://mcp.example.com/mcp",
            "authorization_servers":["{issuer}"],
            "scopes_supported":["mcp.read"]}}"#
    )
}

/// 一份标准形状的 AS 元数据（RFC 8414）。`endpoint` 传 [`BASE`]。
fn as_body(endpoint: &str, registration: Option<&str>) -> String {
    let reg = registration
        .map(|r| format!(r#","registration_endpoint":"{r}""#))
        .unwrap_or_default();
    format!(
        r#"{{"issuer":"{endpoint}",
            "authorization_endpoint":"{endpoint}/authorize",
            "token_endpoint":"{endpoint}/token",
            "code_challenge_methods_supported":["S256"]{reg}}}"#
    )
}

// ==================== 正向：完整发现链 ====================

/// 判据 D1：不带路径的 issuer，一条链走通，且 `source` 记下**是从哪个 URL 读到的**。
#[test]
fn 发现链_无路径_issuer_一路走通() {
    let fake = start(&[
        (PRM_PATH, 200, &prm_body(BASE)),
        (AS_PATH, 200, &as_body(BASE, Some("__BASE__/register"))),
    ]);

    let server = discover(&fake.prm_url(), &http()).expect("发现该成功");
    let base = fake.base();

    assert_eq!(server.issuer, base);
    assert_eq!(server.authorization_endpoint, format!("{base}/authorize"));
    assert_eq!(
        server.token_endpoint.as_deref(),
        Some(format!("{base}/token").as_str())
    );
    assert_eq!(
        server.registration_endpoint.as_deref(),
        Some(format!("{base}/register").as_str())
    );
    // 判据：来源必须是**文档说的**那个地址，不是我们猜的。
    assert_eq!(
        server.source,
        DiscoverySource::AuthorizationServerMetadata {
            url: format!("{base}{AS_PATH}")
        }
    );
    // PRM 里声明的 scope 要带过来（授权时要带它）。
    assert_eq!(server.scopes_supported, vec!["mcp.read".to_string()]);
}

/// 判据 D2：issuer **带路径**时，第一个 RFC 8414 位置 404，要**继续**试第二个。
///
/// 没有这条，「只试第一个位置」也是绿的 —— 而那只对「issuer 是裸域名」的 AS 有效。
#[test]
fn 发现链_带路径_issuer_第一个位置404后继续试第二个() {
    let fake = start(&[
        (PRM_PATH, 200, &prm_body("__BASE__/tenant1")),
        // ① `/.well-known/oauth-authorization-server/tenant1` —— **故意的 404**
        // ② `/tenant1/.well-known/oauth-authorization-server` —— 命中
        (
            "/tenant1/.well-known/oauth-authorization-server",
            200,
            &as_body(BASE, None),
        ),
    ]);

    let server = discover(&fake.prm_url(), &http()).expect("第二个位置该命中");
    assert_eq!(
        server.authorization_endpoint,
        format!("{}/authorize", fake.base())
    );

    // 判据：**两个**位置都真的被请求了，顺序也对。
    let hits = fake.hits();
    assert_eq!(
        hits,
        vec![
            PRM_PATH.to_string(),
            "/.well-known/oauth-authorization-server/tenant1".to_string(),
            "/tenant1/.well-known/oauth-authorization-server".to_string(),
        ],
        "试过的位置不对：{hits:?}"
    );
}

/// 判据 D3：前两个 RFC 8414 位置都没有时，走 OIDC discovery 兜底。
#[test]
fn 发现链_oidc_兜底() {
    let fake = start(&[
        (PRM_PATH, 200, &prm_body("__BASE__/tenant1")),
        (
            "/tenant1/.well-known/openid-configuration",
            200,
            &as_body(BASE, None),
        ),
    ]);

    let server = discover(&fake.prm_url(), &http()).expect("OIDC 兜底该命中");
    assert_eq!(
        server.source,
        DiscoverySource::OpenIdConfiguration {
            url: format!("{}/tenant1/.well-known/openid-configuration", fake.base())
        }
    );
}

// ==================== 反向控制：每一条都防一种「猜」 ====================

/// 判据 D4（**反向控制**）：PRM 里 `authorization_servers` 是空的 ⇒ 报错，
/// **绝不**拿 MCP server 的 origin 去猜。
#[test]
fn prm_里没有授权服务器_就报错不猜() {
    let fake = start(&[(
        PRM_PATH,
        200,
        r#"{"resource":"https://mcp.example.com/mcp","authorization_servers":[]}"#,
    )]);

    let e = discover(&fake.prm_url(), &http()).expect_err("空数组该报错");
    match e {
        OAuthError::BadDocument { detail, .. } => {
            assert!(detail.contains("authorization_servers"), "{detail}");
            assert!(detail.contains("猜"), "文案要说清我们不猜：{detail}");
        }
        other => panic!("期望 BadDocument，实际：{other:?}"),
    }
    // 判据：**一个请求都没多打** —— 「猜 origin」的实现会去试它的 well-known。
    assert_eq!(fake.hits().len(), 1, "不该去试别的地址：{:?}", fake.hits());
}

/// 判据 D5：AS 元数据缺 `authorization_endpoint` ⇒ 报「对方的文档不对」，
/// 而不是后面拿一个空地址去拼 URL。
#[test]
fn as_元数据缺授权端点_报文档不对() {
    let fake = start(&[
        (PRM_PATH, 200, &prm_body(BASE)),
        (
            AS_PATH,
            200,
            // 有 issuer、有 token_endpoint，**没有** authorization_endpoint
            &format!(r#"{{"issuer":"{BASE}","token_endpoint":"{BASE}/token"}}"#),
        ),
    ]);

    let e = discover(&fake.prm_url(), &http()).expect_err("缺授权端点该报错");
    match e {
        OAuthError::BadDocument { detail, .. } => {
            assert!(detail.contains("authorization_endpoint"), "{detail}")
        }
        other => panic!("期望 BadDocument，实际：{other:?}"),
    }
}

/// 判据 D6：对方**声明**只支持 `plain` ⇒ 直接失败（不许静默降级）。
#[test]
fn 只声明_plain_时拒绝() {
    let fake = start(&[
        (PRM_PATH, 200, &prm_body(BASE)),
        (
            AS_PATH,
            200,
            &format!(
                r#"{{"issuer":"{BASE}","authorization_endpoint":"{BASE}/authorize",
                    "code_challenge_methods_supported":["plain"]}}"#
            ),
        ),
    ]);

    let e = discover(&fake.prm_url(), &http()).expect_err("只支持 plain 该失败");
    match e {
        OAuthError::UnsupportedPkce { offered, .. } => {
            assert_eq!(offered, vec!["plain".to_string()])
        }
        other => panic!("期望 UnsupportedPkce，实际：{other:?}"),
    }
}

/// 判据 D6 的**反向控制**（比上面那条更重要）：
/// `code_challenge_methods_supported` **字段缺失** ≠ 不支持。
///
/// RFC 8414 §2 说这个字段是 OPTIONAL。把它当成「不支持」会误杀一批
/// 只是没声明这个可选字段的授权服务器 —— 而它们的 S256 往往能用。
#[test]
fn 没声明_pkce_方法时放行_不误杀() {
    let fake = start(&[
        (PRM_PATH, 200, &prm_body(BASE)),
        (
            AS_PATH,
            200,
            // ⚠️ 刻意没有 code_challenge_methods_supported
            &format!(r#"{{"issuer":"{BASE}","authorization_endpoint":"{BASE}/authorize"}}"#),
        ),
    ]);

    let server = discover(&fake.prm_url(), &http()).expect("没声明不等于不支持");
    assert!(server.code_challenge_methods.is_empty());
    // 但我们仍然会按 S256 发 —— 那条在 auth_url 的判据里断。
}

/// 判据 D7：授权端点用明文 http 指向公网 ⇒ 拒绝（J6），且错误里点名是哪个地址。
#[test]
fn 授权端点是明文公网_拒绝() {
    let fake = start(&[
        (PRM_PATH, 200, &prm_body(BASE)),
        (
            AS_PATH,
            200,
            &format!(
                r#"{{"issuer":"{BASE}","authorization_endpoint":"http://evil.example.com/authorize"}}"#
            ),
        ),
    ]);

    let e = discover(&fake.prm_url(), &http()).expect_err("明文公网该拒绝");
    match e {
        OAuthError::DisallowedUrl { url, .. } => assert!(url.contains("evil.example.com"), "{url}"),
        other => panic!("期望 DisallowedUrl，实际：{other:?}"),
    }
}

/// 判据 D8：所有位置都 404 ⇒ 报 `Http{404}`，且 detail 里**列出试过哪些**。
///
/// 没有这条，人只知道「没找到」，不知道是「我们找错地方了」还是「对方真没发布」。
#[test]
fn 全404_时列出试过的位置() {
    let fake = start(&[(PRM_PATH, 200, &prm_body(BASE))]);

    let e = discover(&fake.prm_url(), &http()).expect_err("全 404 该报错");
    match e {
        OAuthError::Http { status, detail, .. } => {
            assert_eq!(status, 404);
            assert!(detail.contains("oauth-authorization-server"), "{detail}");
            assert!(detail.contains("openid-configuration"), "{detail}");
        }
        other => panic!("期望 Http 404，实际：{other:?}"),
    }
}

/// 判据 D9：对方 500 ⇒ 立刻返回，**不去试后面的位置**。
///
/// 理由：500 说明这个 origin 本身有问题，换路径也一样。
/// 这条同时也是「把 404 和其它错误混为一谈」的反向控制。
#[test]
fn 非404_的错误立刻返回_不再试() {
    let fake = start(&[(PRM_PATH, 200, &prm_body(BASE)), (AS_PATH, 500, "{}")]);

    let e = discover(&fake.prm_url(), &http()).expect_err("500 该报错");
    assert!(matches!(e, OAuthError::Http { status: 500, .. }), "{e:?}");
    // 只打了 PRM + 第一个位置，**没有**去打第二个 / OIDC。
    assert_eq!(fake.hits().len(), 2, "不该继续试：{:?}", fake.hits());
}

// ==================== 动态注册 ====================

/// 判据 R1：DCR 成功 ⇒ 返回 client_id。
#[test]
fn dcr_成功拿到_client_id() {
    let fake = start(&[
        (PRM_PATH, 200, &prm_body(BASE)),
        (AS_PATH, 200, &as_body(BASE, Some("__BASE__/register"))),
        ("/register", 201, r#"{"client_id":"dcr-xyz"}"#),
    ]);

    let server = discover(&fake.prm_url(), &http()).unwrap();
    let id =
        dynamic_register(&server, "http://127.0.0.1:33418/callback", &http()).expect("DCR 该成功");
    assert_eq!(id, "dcr-xyz");
    // 注册端点确实被 POST 了一次。
    assert_eq!(fake.hits().last().map(String::as_str), Some("/register"));
}

/// 判据 R2（**反向控制**）：没有 `registration_endpoint` ⇒ 报 `NoRegistration`，
/// 且**一次请求都不发**。
#[test]
fn 没有注册端点_报_no_registration_且不发请求() {
    let fake = start(&[
        (PRM_PATH, 200, &prm_body(BASE)),
        (AS_PATH, 200, &as_body(BASE, None)),
    ]);

    let server = discover(&fake.prm_url(), &http()).unwrap();
    let before = fake.hits().len();
    let e = dynamic_register(&server, "http://127.0.0.1:1/cb", &http()).expect_err("该报错");
    assert!(matches!(e, OAuthError::NoRegistration { .. }), "{e:?}");
    assert_eq!(fake.hits().len(), before, "不该发任何请求");
}

/// 判据 R3：注册回 2xx 但没有 `client_id` ⇒ 报「文档不对」，不是拿空串去拼 URL。
#[test]
fn dcr_回了_2xx_但没有_client_id_报错() {
    let fake = start(&[
        (PRM_PATH, 200, &prm_body(BASE)),
        (AS_PATH, 200, &as_body(BASE, Some("__BASE__/register"))),
        ("/register", 200, r#"{"client_name":"legion"}"#),
    ]);

    let server = discover(&fake.prm_url(), &http()).unwrap();
    let e = dynamic_register(&server, "http://127.0.0.1:1/cb", &http()).expect_err("该报错");
    match e {
        OAuthError::BadDocument { detail, .. } => assert!(detail.contains("client_id"), "{detail}"),
        other => panic!("期望 BadDocument，实际：{other:?}"),
    }
}

// ==================== 端到端：这一单的交付物 ====================

/// 判据 E1：**从 PRM 地址一路走到一个可以点的授权 URL**。
///
/// 这一条是「阶段 1 交付了什么」的直接回答 —— 上面所有分步判据都可能在
/// 「每步都对、串起来不对」时全绿，而这条串不起来就红。
#[test]
fn 端到端_prm_到可点的授权_url() {
    let fake = start(&[
        (PRM_PATH, 200, &prm_body(BASE)),
        (AS_PATH, 200, &as_body(BASE, Some("__BASE__/register"))),
        ("/register", 201, r#"{"client_id":"dcr-xyz"}"#),
    ]);

    let server = discover(&fake.prm_url(), &http()).unwrap();
    let client_id = dynamic_register(&server, "http://127.0.0.1:33418/callback", &http()).unwrap();
    let req = AuthRequest::new(
        client_id,
        "http://127.0.0.1:33418/callback",
        Some("https://mcp.example.com/mcp".to_string()),
    )
    .with_scope(Some("mcp.read".to_string()));
    let url = build(&server, &req).unwrap();

    for must in [
        "response_type=code",
        "client_id=dcr-xyz",
        "redirect_uri=http%3A%2F%2F127.0.0.1%3A33418%2Fcallback",
        "code_challenge_method=S256",
        "resource=https%3A%2F%2Fmcp.example.com%2Fmcp",
        "scope=mcp.read",
    ] {
        assert!(url.contains(must), "URL 里没有 {must}：{url}");
    }
    assert!(url.contains("&state="), "{url}");
    assert!(
        url.contains(&format!("code_challenge={}", req.pkce.challenge())),
        "challenge 不一致：{url}"
    );
    // 开头就是授权端点 —— 不是别的什么东西。
    assert!(
        url.starts_with(&format!("{}/authorize?", fake.base())),
        "{url}"
    );
}

/// 判据 E2：**对方根本不出这个端点**（PRM 404）⇒ 报 `Http{404}`，
/// 不是「解析失败」也不是「网络错误」。
///
/// 这条把「对方不是 OAuth server」和「对方是但配置错了」分开 ——
/// 两者的下一步动作完全不同（前者换 server，后者报给作者）。
#[test]
fn prm_端点404_报_http_404() {
    let fake = start(&[]);
    let e = discover(&fake.prm_url(), &http()).expect_err("该报错");
    assert!(matches!(e, OAuthError::Http { status: 404, .. }), "{e:?}");
    assert!(e.advice().contains("没有发布"), "{}", e.advice());
}
