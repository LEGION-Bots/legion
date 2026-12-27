//! #1657 —— dgc 凭据注入的真实链路测试（fresh / 阴性 / 不撞车）
//!
//! # 为什么不打桩
//!
//! 跟 `oauth_wiring.rs` 同一个理由：「头带上了」不能靠读代码或调私有方法断言。
//! 这里真起一个 TCP server，**只认 `X-DGC-Credential` 的指定值**；带错、不带
//! 或重复都当场 401。于是「请求成功了」本身就证明注入链路是对的。
//!
//! 另外三个坑这里一并钉住（都是 leevirs 25585 的验收）：
//! - fresh：一条连接期间 token 从 A 换成 B，第二次请求必须发 B（不是构造时快照）。
//! - 阴性：凭据源报错 ⇒ 请求**一次都没发**，且文案带「请重新登录」、不是 NeedsAuth。
//! - 不撞车：配置里手写了同名头时，注入值覆盖它、且 server 只见到一个值
//!   （ureq 的 HeaderMap 是 append 语义，不跳过手写头就会有两个）。

use std::collections::HashMap;
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use legion_core::credentials::{
    clear_bearer_source, install_bearer_source, BearerSource, CredentialError,
};
use legion_core::domain::mcp::{McpError, McpServerConfig, McpTransport, ToolFilter};
use legion_core::mcp::transport::{
    from_server_config_with_roots, HttpTransport, Transport, DGC_CREDENTIAL_HEADER,
};
use legion_core::paths::Roots;
use serde_json::json;

mod support;
use support::read_full_request;

/// 一条请求解析出的全部头（小写键 → 该键的所有值；同名多值要能数出来）。
type Headers = HashMap<String, Vec<String>>;

/// 能收集每个请求头的假 MCP server。
///
/// `accept_n` 个连接后自己收工；每个请求把头解析进 `seen`。
/// `credential_required`：非空时，只认 `x-dgc-credential == 这个值`，否则 401。
struct HeaderSpy {
    url: String,
    /// 每次请求解析出的头（小写键）。
    seen: Arc<Mutex<Vec<Headers>>>,
    /// 实际收到（accept 到）的请求数。
    hits: Arc<AtomicUsize>,
}

impl HeaderSpy {
    fn start(accept_n: usize, require: Option<String>) -> Self {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind 假 MCP 失败");
        let port = l.local_addr().unwrap().port();
        let url = format!("http://127.0.0.1:{port}/mcp");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let hits = Arc::new(AtomicUsize::new(0));
        let seen2 = Arc::clone(&seen);
        let hits2 = Arc::clone(&hits);
        let require2 = require.clone();

        std::thread::spawn(move || {
            for _ in 0..accept_n {
                let Ok((mut s, _)) = l.accept() else { break };
                hits2.fetch_add(1, Ordering::SeqCst);
                let raw = read_full_request(&mut s);
                let text = String::from_utf8_lossy(&raw);
                let mut lines = text.split("\r\n");
                let _req = lines.next().unwrap_or("");
                let mut headers: HashMap<String, Vec<String>> = HashMap::new();
                for line in lines.take_while(|l| !l.is_empty()) {
                    if let Some((k, v)) = line.split_once(':') {
                        headers
                            .entry(k.trim().to_ascii_lowercase())
                            .or_default()
                            .push(v.trim().to_string());
                    }
                }
                // 先算 ok（借用 headers），再把 headers move 进 seen —— 顺序反了就是
                // E0382（Rust 不存在"先 move 后借"）。
                let ok = require2.as_ref().is_none_or(|want| {
                    headers
                        .get("x-dgc-credential")
                        .is_some_and(|vals| vals.len() == 1 && vals[0] == *want)
                });
                seen2.lock().unwrap().push(headers);
                let body = if ok {
                    r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#.to_string()
                } else {
                    "unauthorized".to_string()
                };
                let status = if ok { "200 OK" } else { "401 Unauthorized" };
                let mut extra = String::new();
                if !ok {
                    // 401 时给一个 RFC 9728 登录挑战 —— 专门验 dgc 连接不把它误判成
                    // NeedsAuth（③），而 OAuth 连接仍要认它（零回归）。
                    extra.push_str(
                        "WWW-Authenticate: Bearer resource_metadata=\"https://mcp.example/prm\"\r\n",
                    );
                }
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                use std::io::Write as _;
                let _ = s.write_all(resp.as_bytes());
                let _ = s.flush();
            }
        });

        Self { url, seen, hits }
    }

    fn transport(&self, headers: Vec<(String, String)>) -> HttpTransport {
        HttpTransport::with_timeout(&self.url, headers, Some(Duration::from_secs(3)))
    }
}

/// 可控的凭据源：每次 `bearer()` 现读 `state`，所以一条连接期间能换票 / 改成报错。
#[derive(Clone)]
struct FlipSource(Arc<Mutex<Result<Option<String>, String>>>);

impl FlipSource {
    fn of(token: &str) -> Self {
        Self(Arc::new(Mutex::new(Ok(Some(token.to_string())))))
    }
    fn set_token(&self, token: &str) {
        *self.0.lock().unwrap() = Ok(Some(token.to_string()));
    }
    fn set_err(&self, why: &str) {
        *self.0.lock().unwrap() = Err(why.to_string());
    }
    fn bearer_result(&self) -> Result<Option<String>, CredentialError> {
        match self.0.lock().unwrap().clone() {
            Ok(t) => Ok(t),
            Err(why) => Err(CredentialError::NotAvailable(why)),
        }
    }
}

impl BearerSource for FlipSource {
    fn bearer(&self) -> Result<Option<String>, CredentialError> {
        self.bearer_result()
    }
}

fn credential_values(headers: &Headers) -> Vec<String> {
    headers.get("x-dgc-credential").cloned().unwrap_or_default()
}

#[test]
fn fresh_一条连接期间_token_从_a_换成_b_第二次发的是_b() {
    // server 只认 AT-B：第一次用 AT-A 会 401，证明「换票 + 现读」真的发生了。
    let spy = HeaderSpy::start(2, Some("AT-B".to_string()));
    let src = FlipSource::of("AT-A");
    let mut t = spy
        .transport(vec![])
        .with_credential(Some(Arc::new(src.clone())));

    // 第一次：AT-A 被拒 —— 这正是我们要的（证明不是"随便带什么都能过"）。
    let first = t.request(1, "tools/call", json!({}));
    assert!(first.is_err(), "AT-A 不该被只认 AT-B 的 server 接受");
    assert_eq!(
        credential_values(&spy.seen.lock().unwrap()[0]),
        vec!["AT-A"]
    );

    // 换成 AT-B，同一条 transport，不发新连接、不改 headers。
    src.set_token("AT-B");
    let second = t.request(2, "tools/call", json!({}));
    assert!(second.is_ok(), "换票后应当成功，实际：{second:?}");
    assert_eq!(
        credential_values(&spy.seen.lock().unwrap()[1]),
        vec!["AT-B"]
    );
    assert_eq!(spy.hits.load(Ordering::SeqCst), 2);
}

#[test]
fn 阴性_取凭据失败时一次请求都不发且明确请重新登录() {
    // server 若收到任何请求就回 200 —— 用它来证明「一次都没发」。
    let spy = HeaderSpy::start(1, None);
    let src = FlipSource::of("AT-A");
    src.set_err("登录态已失效");
    let mut t = spy.transport(vec![]).with_credential(Some(Arc::new(src)));

    let err = t.request(1, "tools/call", json!({})).unwrap_err();
    // 判据 1：没发请求（阴性 —— 若退化成匿名请求，这里 server 会收到 1 个）。
    assert_eq!(
        spy.hits.load(Ordering::SeqCst),
        0,
        "凭据失败却仍发了请求 —— 已退化成匿名请求"
    );
    // 判据 2：不是 NeedsAuth（否则面板会画一个不存在的 OAuth 连接按钮）。
    assert!(
        !matches!(err, McpError::NeedsAuth { .. }),
        "dgc 凭据失败不能落 NeedsAuth：{err:?}"
    );
    // 判据 3：文案带「请重新登录」和「没有发出」，且带上原始原因。
    let msg = err.to_string();
    // 判据打在「意思」上：文案写的是「请到设置页重新登录」，不是连续的
    // 「请重新登录」—— 断言连续串会因中间的字假红。
    assert!(msg.contains("重新登录"), "文案要让人看懂重新登录：{msg}");
    assert!(msg.contains("设置页"), "文案要指出去哪重新登录：{msg}");
    assert!(msg.contains("没有发出"), "文案要说清请求没发出：{msg}");
    assert!(msg.contains("登录态已失效"), "原始原因不能丢：{msg}");
}

#[test]
fn 头名不撞车_手写同名头被注入值覆盖且不重复() {
    // require = 只认一个值且只有一个 —— 手写头没跳过就会有两个 -> 401。
    let spy = HeaderSpy::start(1, Some("FRESH".to_string()));
    let src = FlipSource::of("FRESH");
    // 大小写两种写法都塞进配置，验证 eq_ignore_ascii_case 那条判据。
    let headers = vec![
        ("X-DGC-Credential".to_string(), "HAND-WRITTEN".to_string()),
        (
            "x-dgc-credential".to_string(),
            "HAND-WRITTEN-LOWER".to_string(),
        ),
    ];
    let mut t = spy.transport(headers).with_credential(Some(Arc::new(src)));

    let res = t.request(1, "tools/call", json!({}));
    assert!(res.is_ok(), "注入值应覆盖手写同名头：{res:?}");
    let seen = spy.seen.lock().unwrap();
    assert_eq!(
        credential_values(&seen[0]),
        vec!["FRESH"],
        "server 只应见到一个注入头，手写的两个都要被跳过"
    );
}

#[test]
fn dgc连接收到带资源元数据的401也不落_needs_auth() {
    // server 只认 WANT，我们发 WRONG ⇒ 401 + Bearer resource_metadata 挑战头。
    // 判据（③）：dgc 连接不能把它当 OAuth 登录挑战 —— 那会画不存在的「连接」按钮。
    let spy = HeaderSpy::start(1, Some("WANT".to_string()));
    let src = FlipSource::of("WRONG");
    let mut t = spy.transport(vec![]).with_credential(Some(Arc::new(src)));

    let err = t.request(1, "tools/call", json!({})).unwrap_err();
    assert!(
        !matches!(err, McpError::NeedsAuth { .. }),
        "dgc 连接的 401 不能被判成 NeedsAuth（会画假 OAuth 入口）：{err:?}"
    );
    let msg = err.to_string();
    assert!(msg.contains("DGC"), "文案要指向 DGC 重新登录：{msg}");
    assert!(msg.contains("重新登录"), "文案要给出动作：{msg}");
}

/// 全局槽测试串行锁（照抄 domain/account.rs 的 TEST_LOCK）——
/// 槽是 static，装了 fake 源的测试会污染别人「没装源 = 匿名」的断言。
static TEST_LOCK: Mutex<()> = Mutex::new(());
fn lock() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn cfg(id: &str, url: &str, dgc_credential: bool) -> McpServerConfig {
    McpServerConfig {
        icon: None,
        id: id.to_string(),
        name: id.to_string(),
        enabled: true,
        tools_filter: ToolFilter::default(),
        owner: None,
        dgc_credential,
        transport: McpTransport::Http {
            url: url.to_string(),
            headers: vec![],
        },
    }
}

/// ⭐ leevirs 25590 ②：普通 http MCP 绝不能因为用户装了 dgc 槽就把凭据发出去。
/// 判据按「server 自己的 dgc_credential 标记」，不是「槽里有没有东西」。
#[test]
fn 槽已装但普通server不注dgc头() {
    let _g = lock();
    clear_bearer_source();
    install_bearer_source(Arc::new(FlipSource::of("DGC-SECRET")));

    // 普通 server：require=None 不校验头值，只记录；这里断言头里根本没有 dgc 那个键。
    let spy = HeaderSpy::start(1, None);
    let home = std::env::temp_dir().join(format!(
        "dgc-cred-gate-{}-{}",
        std::process::id(),
        spy.hits.load(Ordering::SeqCst)
    ));
    let roots = Roots::from_home(&home);
    let c = cfg("third-party", &spy.url, false);
    let mut t = from_server_config_with_roots(&c, &roots, Duration::from_secs(3))
        .expect("普通 server 建传输不该失败");

    let res = t.request(1, "tools/call", json!({}));
    assert!(res.is_ok(), "普通 server 不该被 dgc 标记影响：{res:?}");
    let seen = spy.seen.lock().unwrap();
    assert!(
        credential_values(&seen[0]).is_empty(),
        "普通 http server 不该收到 X-DGC-Credential（凭据泄露！）"
    );
    clear_bearer_source();
}

/// ⭐ leevirs 25590 ③：dgc server 但槽没装 ⇒ 建传输就报错，不退化成匿名请求。
///
/// 文案单独一句（leevirs 25599 留的尾巴）：说的是「这个构建没装配凭据源」，
/// **不**把人指去「设置页重新登录」（dev 构建里根本没有那个 DGC 账号）。
/// 对照：`阴性_取凭据失败时一次请求都不发且明确请重新登录` 钉的是另一条
/// （源在、这次取票失败）—— 那条仍该让人去重新登录。
#[test]
fn dgc_server槽没装就报错不是匿名() {
    let _g = lock();
    clear_bearer_source();

    let spy = HeaderSpy::start(1, None);
    let home = std::env::temp_dir().join(format!("dgc-cred-nosrc-{}", std::process::id()));
    let roots = Roots::from_home(&home);
    let c = cfg("dgc-mcp", &spy.url, true);
    // 不用 unwrap_err()：Ok 类型是 Box<dyn Transport>，它不实现 Debug。
    let err = match from_server_config_with_roots(&c, &roots, Duration::from_secs(3)) {
        Ok(_) => panic!("槽没装却建成了传输 —— 退化成匿名了"),
        Err(e) => e,
    };

    assert!(
        !matches!(err, McpError::NeedsAuth { .. }),
        "不该画假 OAuth 按钮：{err:?}"
    );
    let msg = err.to_string();
    // 判据 3：说清是「没装配凭据源」，且不把人指去「设置页重新登录」。
    assert!(
        msg.contains("没有装配 DGC 凭据源"),
        "文案要说出槽没装这件事：{msg}"
    );
    assert!(msg.contains("没有发出"), "文案要说清请求没发出：{msg}");
    assert!(
        !msg.contains("设置页") && !msg.contains("重新登录"),
        "槽没装不该把人指去重新登录一个不存在的账号：{msg}"
    );
    assert_eq!(spy.hits.load(Ordering::SeqCst), 0, "槽没装却还是发了请求");
}

#[test]
fn 头名字面量是定死的_x_dgc_credential() {
    // 跨版本契约（25589）：字面量写错一个字母，dgc 的 get_principal 就读不到。
    assert_eq!(DGC_CREDENTIAL_HEADER, "X-DGC-Credential");
}
