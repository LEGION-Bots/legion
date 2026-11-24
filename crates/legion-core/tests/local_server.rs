//! `local_server` 的**线上行为**测试（真起 server、真发 HTTP）。
//!
//! ## 为什么不只测纯函数
//!
//! `auth.rs` 的 token/Host/Origin 判断都有单测，但**「谁是同源」「预检怎么答」**
//! 这类问题的答案在**浏览器**手里，不在我们的函数里 —— 只有发真请求才看得见。
//!
//! ⚠️ 这几条是 2026-10-18 的实测踩坑换来的（外部 viewer 里加标注报 `Failed to fetch`）：
//!
//! | 现象 | 根因 |
//! |---|---|
//! | 读标注正常、**加标注 `Failed to fetch`** | `POST + application/json` 会先发 `OPTIONS`，没人答 ⇒ 真 POST 根本没发出去 |
//! | 同源请求被 403 | 白名单只放了 vite 的 origin，没放**我们自己的** origin（同源 POST 也带 `Origin` 头） |

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;

use legion_core::local_server::{AssetSource, Server, ServerOptions};

/// 一次请求的原始结果：状态码 + 头部原文 + body 原文。
struct Resp {
    code: u16,
    headers: String,
    body: String,
}

fn request(port: u16, raw: &str) -> Resp {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("连不上 server");
    s.write_all(raw.as_bytes()).expect("写请求失败");
    s.flush().ok();
    let mut buf = String::new();
    s.read_to_string(&mut buf).expect("读响应失败");
    let (head, body) = buf.split_once("\r\n\r\n").unwrap_or((buf.as_str(), ""));
    let code = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    Resp {
        code,
        headers: head.to_ascii_lowercase(),
        body: body.to_string(),
    }
}

fn get(port: u16, path: &str, origin: Option<&str>) -> Resp {
    let mut raw = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    if let Some(o) = origin {
        raw.push_str(&format!("Origin: {o}\r\n"));
    }
    raw.push_str("Connection: close\r\n\r\n");
    request(port, &raw)
}

fn preflight(port: u16, path: &str, origin: &str) -> Resp {
    let raw = format!(
        "OPTIONS {path} HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Origin: {origin}\r\n\
         Access-Control-Request-Method: POST\r\n\
         Access-Control-Request-Headers: content-type\r\n\
         Connection: close\r\n\r\n"
    );
    request(port, &raw)
}

fn post_json(port: u16, path: &str, origin: &str, body: &str) -> Resp {
    let raw = format!(
        "POST {path} HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Origin: {origin}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    request(port, &raw)
}

/// 造一个自包含的 markdown 文件（不依赖仓库外的东西）。
fn fixture() -> (tempdir::Dir, PathBuf) {
    let dir = tempdir::Dir::new();
    let path = dir.path.join("a.md");
    std::fs::write(&path, "# 标题\n\n正文\n").expect("写夹具失败");
    (dir, path)
}

/// 极简临时目录（用完 drop 就删）—— 不引 tempfile crate。
mod tempdir {
    use std::path::PathBuf;

    pub struct Dir {
        pub path: PathBuf,
    }

    impl Dir {
        pub fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "legion-ls-test-{}-{:x}",
                std::process::id(),
                rand_suffix()
            ));
            std::fs::create_dir_all(&path).expect("建临时目录失败");
            Self { path }
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn rand_suffix() -> u64 {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
    }
}

fn vite_server() -> Server {
    Server::start(ServerOptions {
        assets: AssetSource::Vite {
            origin: "http://localhost:1420".to_string(),
        },
        // ⚠️ viewer 测试不起真 LLM 上游 ⇒ `/v1/*` 会 503，这是预期
        llm: None,
    })
    .expect("起 server 失败")
}

#[test]
fn preflight_is_answered_for_allowed_origin() {
    let (_d, _f) = fixture();
    let s = vite_server();

    let r = preflight(
        s.port,
        &format!("/api/highlight?token={}", s.token),
        "http://localhost:1420",
    );

    assert_eq!(r.code, 204, "预检应当 204（body: {}）", r.body);
    assert!(
        r.headers
            .contains("access-control-allow-origin: http://localhost:1420"),
        "预检必须带 Allow-Origin，否则浏览器不放行真 POST：{}",
        r.headers
    );
    assert!(
        r.headers.contains("access-control-allow-methods") && r.headers.contains("post"),
        "预检必须允许 POST：{}",
        r.headers
    );
    assert!(
        r.headers.contains("access-control-allow-headers") && r.headers.contains("content-type"),
        "预检必须允许 content-type（我们发的就是这个）：{}",
        r.headers
    );
    s.stop();
}

#[test]
fn preflight_from_foreign_origin_is_rejected() {
    let (_d, _f) = fixture();
    let s = vite_server();

    let r = preflight(
        s.port,
        &format!("/api/highlight?token={}", s.token),
        "http://evil.example.com",
    );

    assert_eq!(r.code, 403, "别家 origin 的预检必须被挡");
    assert!(
        !r.headers.contains("access-control-allow-origin"),
        "被挡的预检绝不能回 Allow-Origin：{}",
        r.headers
    );
    s.stop();
}

#[test]
fn read_endpoint_carries_cors_for_vite_origin() {
    let (_d, f) = fixture();
    let s = vite_server();

    let r = get(
        s.port,
        &format!("/api/docMeta?file={}&token={}", f.display(), s.token),
        Some("http://localhost:1420"),
    );

    assert_eq!(r.code, 200, "body: {}", r.body);
    assert!(
        r.headers
            .contains("access-control-allow-origin: http://localhost:1420"),
        "跨源 GET 要带 Allow-Origin，否则前端读不到响应：{}",
        r.headers
    );
    assert!(r.headers.contains("referrer-policy: no-referrer"));
    s.stop();
}

/// ⭐ 同源 POST 也要能过 —— 否则 **prod 里加标注永远 403**。
///
/// 浏览器规定：非 GET/HEAD 的请求**即使同源**也带 `Origin` 头。
/// 我们这里用 server 自己的 origin 模拟（prod 就是这个形状）。
#[test]
fn same_origin_post_is_not_rejected_by_origin_check() {
    let (_d, f) = fixture();
    let s = vite_server();
    let own_origin = format!("http://127.0.0.1:{}", s.port);

    // body 故意不合法 ⇒ 期望 400（JSON 不对），**不能是 403**（origin 被拒）
    let r = post_json(
        s.port,
        &format!("/api/highlight?token={}", s.token),
        &own_origin,
        "{not json}",
    );

    assert_ne!(
        r.code, 403,
        "同源请求被判成\"别的网页\"了 —— 白名单里少了我们自己的 origin"
    );
    assert_eq!(r.code, 400, "JSON 不合法应当是 400：{}", r.body);
    let _ = f;
    s.stop();
}

#[test]
fn missing_token_still_wins_over_preflight() {
    let (_d, _f) = fixture();
    let s = vite_server();

    // 不带 token 的预检：先过安全闸（401），不能因为"它是 OPTIONS"就放行
    let r = preflight(s.port, "/api/highlight", "http://localhost:1420");
    assert_eq!(r.code, 401, "安全闸顺序不能因为预检而松动");
    s.stop();
}

// ══════════════════════════════════════════════════════════════
//  静态资源的 token 豁免（2026-11-05 真机踩到）
// ══════════════════════════════════════════════════════════════
//
// 事故链（用户看到的是一张白屏 + 控制台一堆 401）：
//
// ```text
// ① GET /doc?file=…&token=…  ⇒ 200，返回真 index.html
// ② index.html 里是：
//      <script src="/assets/index-xxx.js">
//      <link  href="/assets/index-xxx.css">
// ③ 浏览器加载这两个资源时**不带 token**（相对路径不继承父页面 query）
// ④ 服务器的 token 校验把静态资源也拦了 ⇒ 401
// ⑤ JS/CSS 全拿不到 ⇒ 白屏
// ```
//
// ⚠️ 我第一版验证是**假绿**：我用 curl 手动拼了 `?token=`，而浏览器不会这么做。
//    ⇒ 判据必须是「**跟浏览器的请求形状一样**」（不带 token 的裸路径）。

/// 造一个 Embedded 模式的 server，资源的 getter 返回固定内容。
///
/// ⚠️ 这里**不能用 Vite 模式** —— 那样 `/assets/*` 根本不走我们的 token 闸
/// （它是后面 match 的 catch-all 到 `serve_asset`），永远测不到这个 bug。
fn embedded_server() -> Server {
    let getter: legion_core::local_server::AssetGetter =
        std::sync::Arc::new(|path: &str| match path {
            "/index.html" => Some((
                br#"<html><script src="/assets/index-x.js"></script>
                     <link rel="stylesheet" href="/assets/index-x.css"></html>"#
                    .to_vec(),
                "text/html".to_string(),
            )),
            "/assets/index-x.js" => {
                Some((b"console.log(1)".to_vec(), "text/javascript".to_string()))
            }
            "/assets/index-x.css" => Some((b"body{}".to_vec(), "text/css".to_string())),
            _ => None,
        });
    Server::start(ServerOptions {
        assets: AssetSource::Embedded(getter),
        llm: None,
    })
    .expect("起 server 失败")
}

/// ⭐ 核心：浏览器加载 `<script src="/assets/…">` 时**不带 token**，必须放行。
///
/// 弄坏它：去掉 `is_static` 豁免 ⇒ 这条红，而页面就是白屏。
#[test]
fn asset_loads_without_token() {
    let (_d, _f) = fixture();
    let s = embedded_server();

    // ⚠️ 跟浏览器一模一样的请求形状：裸路径，**没有 ?token=**
    let js = get(s.port, "/assets/index-x.js", None);
    assert_eq!(
        js.code, 200,
        "JS 必须能不带 token 加载（body: {}）",
        js.body
    );
    assert_eq!(js.body, "console.log(1)");

    let css = get(s.port, "/assets/index-x.css", None);
    assert_eq!(
        css.code, 200,
        "CSS 必须能不带 token 加载（body: {}）",
        css.body
    );
    assert_eq!(css.body, "body{}");
}

/// ⭐ 必须有正确的 MIME —— 否则浏览器拒绝应用样式。
///
/// 事故现场原文：
/// `Refused to apply style ... because its MIME type ('text/plain') is not a
///  supported stylesheet MIME type`
///
/// （那个 text/plain 是 401 错误页的 MIME，不是资源的。）
#[test]
fn asset_keeps_its_own_mime_type() {
    let (_d, _f) = fixture();
    let s = embedded_server();

    let css = get(s.port, "/assets/index-x.css", None);
    assert_eq!(css.code, 200);
    assert!(
        css.headers.contains("content-type: text/css"),
        "CSS 的 MIME 必须是 text/css，否则浏览器拒绝应用：{}",
        css.headers
    );

    let js = get(s.port, "/assets/index-x.js", None);
    assert!(
        js.headers.contains("content-type: text/javascript"),
        "JS 的 MIME 不对：{}",
        js.headers
    );
}

/// 🔴 **最重要的反面判据**：放行静态资源**不能**顺带把敏感数据也放行。
///
/// 弄坏它：把豁免写成「非 /api 就放行」⇒ 这条里的 `/doc` 会变 200，
/// 那是**任何人都能拿别人的文件路径**。
#[test]
fn sensitive_paths_still_require_token() {
    let (_d, _f) = fixture();
    let s = embedded_server();

    for path in [
        "/doc?file=/etc/passwd",     // 文件路径 + 内容
        "/api/docBytes?file=/x.pdf", // 文件字节
        "/api/docMeta?file=/x.pdf",  // 文件元信息
        "/api/annotations?file=/x.pdf",
    ] {
        let r = get(s.port, path, None);
        assert_eq!(
            r.code, 401,
            "「{path}」不带 token 必须 401 —— 静态资源豁免不许漏到这里"
        );
    }
}

/// 豁免只认 `/assets/` 前缀，别的未知路径仍然要 token。
#[test]
fn unknown_paths_are_not_exempted() {
    let (_d, _f) = fixture();
    let s = embedded_server();

    // 一个既不是 /assets/ 也不是敏感 API 的路径 —— 它走 catch-all 到 serve_asset
    let r = get(s.port, "/whatever.txt", None);
    assert_eq!(r.code, 401, "未知路径不该被静态豁免带进来");
}

/// 带 token 请求静态资源照样能用（没有因为豁免而坏掉）。
#[test]
fn asset_with_token_still_works() {
    let (_d, _f) = fixture();
    let s = embedded_server();

    let r = get(
        s.port,
        &format!("/assets/index-x.js?token={}", s.token),
        None,
    );
    assert_eq!(r.code, 200);
    assert_eq!(r.body, "console.log(1)");
}

/// ⭐ `serve_view` 交给页面的到底是**原件**还是**副本** —— 走线上行为断言。
///
/// ## 为什么要有这条
///
/// `serve_view` 里有一行 `if needs_copy_before_view(raw) { copy_for_edit(…) }`。
/// 在把判断抽成函数之前，它**没有任何测试覆盖** —— 改成「只有图片要副本」
/// 或「所有文件都要副本」照样全绿。而「PDF 没开副本」的后果不是显示不对，
/// 是**标注会写进原件**（#918 第 1 步）。
///
/// 抽成纯函数 + 给纯函数写单测，只能证明「函数算得对」，
/// **证明不了 `serve_view` 真的调了它** —— 后半格只能靠这里的响应体。
///
/// ## 判据怎么读
///
/// dev（`AssetSource::Vite`）分支的跳板页会把最终的 `file` 原样写进 `next` URL，
/// 所以响应体里能看见服务端最终选的是哪个路径：
///
/// | 输入 | 响应体里该有 | 不该有 |
/// |---|---|---|
/// | `fake.pdf` | `legion-docs`（副本根） | — |
/// | `a.md` | `a.md` | `legion-docs` |
///
/// ⚠️ 判据用 `legion-docs` 这个词而不是完整路径 —— 路径会被 percent-encode，
/// 而这个词全是字母和连字符，编码不动它。
#[test]
fn pdf_view_serves_a_copy_while_markdown_keeps_the_original() {
    let (d, md) = fixture();
    let pdf = d.path.join("fake.pdf");
    // `copy_for_edit` 只复制字节、不解析 PDF ⇒ 假 PDF 够用
    std::fs::write(&pdf, b"%PDF-1.4\nfake body\n").expect("写 fake pdf 失败");

    let s = vite_server();
    let copy_root = legion_core::document::shown::COPY_ROOT;
    assert!(
        copy_root.contains("legion-docs"),
        "这条测试靠 `legion-docs` 这个词做判据 —— COPY_ROOT 改了要一起改：{copy_root}"
    );

    let r = get(
        s.port,
        &format!("/doc?file={}&token={}", pdf.display(), s.token),
        None,
    );
    assert_eq!(r.code, 200, "body: {}", r.body);
    assert!(
        r.body.contains("legion-docs"),
        "PDF 必须交给副本（{copy_root} 下）—— 否则标注会写进**原件**。响应体：{}",
        r.body
    );

    // ↓ 正对照：同一台 server、同一个端点，md 不该被复制。
    //   少了这一条，「所有文件都开副本」也能让上面那条绿。
    let r = get(
        s.port,
        &format!("/doc?file={}&token={}", md.display(), s.token),
        None,
    );
    assert_eq!(r.code, 200, "body: {}", r.body);
    assert!(
        r.body.contains("a.md"),
        "md 的路径该原样交给页面：{}",
        r.body
    );
    assert!(
        !r.body.contains("legion-docs"),
        "md 不该开副本 —— 我们不碰用户文件。响应体：{}",
        r.body
    );

    s.stop();
}

/// ⭐ **P0（#943）：打包版也必须把副本路径交给前端**。
///
/// ## 为什么这条必须单独写
///
/// 上面那条 `pdf_view_serves_a_copy_while_markdown_keeps_the_original` 用的是
/// `vite_server()`。Vite 分支返回的是**跳板页** —— 它自己把副本路径写进
/// `next` URL，所以那条绿。而打包版（`AssetSource::Embedded`）是**另一条分支**：
/// 直接回内嵌 `index.html`，**URL 还停在原件上**。
///
/// 后果不是显示不对，是 `editing` = 原件 ⇒ **标注写进用户原件**。
/// 煊打包装机验出来的就是这条（2026-11-24）：原件 666B → 894B，副本一动没动。
///
/// ⇒ **一条分支的测试覆盖不了另一条分支**。dev 永远测不出来。
///
/// ## 判据
///
/// | 请求 | 该有 | 为什么 |
/// |---|---|---|
/// | `GET /doc?file=<pdf>` | `302` + `Location: /doc?file=<副本>` | 副本路径必须交给前端 |
/// | `GET <那个 Location>` | `200` | 已经是副本 ⇒ 不再开、不再 302（否则死循环） |
/// | `GET /doc?file=<md>` | `200`（**不是** 302） | 正对照：md 不该开副本 |
///
/// ⚠️ 第二条是防「无限 302」的 —— 少了它，去掉 `is_managed_copy` 那道闸门
/// 也照样绿，而真机上就是浏览器卡在重定向循环里。
#[test]
fn embedded_view_hands_the_copy_path_to_the_frontend() {
    let (d, md) = fixture();
    let pdf = d.path.join("fake.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\nfake body\n").expect("写 fake pdf 失败");

    let s = embedded_server();

    // ① 打原件 → 必须 302 到副本
    let r = get(
        s.port,
        &format!("/doc?file={}&token={}", pdf.display(), s.token),
        None,
    );
    assert_eq!(
        r.code, 302,
        "打包版打开 PDF 必须 302 到副本；200 意味着前端拿到的是**原件**。\nheaders: {}\nbody: {}",
        r.headers, r.body
    );
    let loc = r
        .headers
        .lines()
        .find(|l| l.starts_with("location:"))
        .map(|l| l["location:".len()..].trim().to_string())
        .unwrap_or_default();
    assert!(
        loc.contains("legion-docs"),
        "302 的目标里必须有副本路径 —— 否则绕一圈还是原件。Location: {loc:?}"
    );
    assert!(
        loc.contains("token="),
        "302 的目标必须带 token —— 丢了它浏览器回来是 401。Location: {loc:?}"
    );

    // ② 跟着那个 Location 再来一次 → 200，且**不再** 302
    let r2 = get(s.port, &loc, None);
    assert_eq!(
        r2.code, 200,
        "已经是副本了就不该再 302（否则无限重定向）。headers: {}",
        r2.headers
    );
    assert!(
        !r2.headers.contains("location:"),
        "第二次请求不该再有 Location：{loc:?}"
    );

    // ③ 正对照：md 不开副本、也就不该 302
    let r3 = get(
        s.port,
        &format!("/doc?file={}&token={}", md.display(), s.token),
        None,
    );
    assert_eq!(
        r3.code, 200,
        "md 不该被 302（我们不动用户文件）：{}",
        r3.headers
    );
    assert!(
        !r3.headers.contains("location:") && !r3.body.contains("legion-docs"),
        "md 不该出现副本痕迹。headers: {} body: {}",
        r3.headers,
        r3.body
    );

    s.stop();
}
