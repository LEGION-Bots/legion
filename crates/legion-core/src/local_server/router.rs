//! 路由表：一个请求进来，决定给什么。
//!
//! ## 只有 4 个端点（刻意小）
//!
//! | 路径 | 干什么 |
//! |---|---|
//! | `GET /doc?file=…` | viewer 页面（**注意是 `/doc`，不是 `/view`** —— `view.html` 已被 MCP 试验台占用） |
//! | `GET /api/docMeta?file=…` | 文件信息（类型/大小）—— viewer 据此选渲染器 |
//! | `GET /api/docBytes?file=…` | 文件字节（pdf.js / markdown 都要） |
//! | `GET /assets/…` | 静态资源（**仅 prod**；dev 归 vite） |
//! | `POST /v1/chat/completions` | ⭐ **LLM router**（#548）—— 转到上游网关，见 [`super::llm_router`] |
//! | `GET /v1/models` | 同上 |
//!
//! ⚠️ **没有通用文件服务** —— `docBytes` 只读"被 show 的那个文件"，
//! 不是"任意路径都能读"。这是刻意的（否则 server 就成了文件系统的洞）。

use std::collections::HashMap;
use std::sync::Arc;

use tiny_http::{Header, Method, Request, Response, StatusCode};

use super::{auth, cast, AssetSource, DocMeta};

pub struct Ctx {
    pub token: String,
    pub assets: AssetSource,
    /// Phase2 · MJPEG 投屏帧源注册表（与 Server 共享同一份 Arc-backed 表）。
    pub cast: cast::CastRegistry,
    /// 实际监听端口（校验 Host header 要用；`tiny_http::Request` 拿不到）
    pub port: u16,
    /// ⭐ **LLM router 的上游**（#548）。
    ///
    /// `None` ⇒ `/v1/*` 整条路 503。
    ///
    /// ⚠️ **这不是「可选功能」那种 None**：viewer 用不上它（测试里也不起真上游），
    /// 但一旦有人以为「不配也能跑」就会得到一堆 503。
    /// 所以装配方漏传时要 **warn**（见 `mod.rs::init` 的兄弟函数）。
    pub llm: Option<Arc<super::llm_router::LlmUpstream>>,
    /// ⭐ 用量账本（#1593）—— router 转发时旁路记一条；`Server` 和宿主 Done 汇总共用同一个。
    pub usage: Arc<super::usage_ledger::UsageLedger>,
}

pub(crate) type Q = HashMap<String, String>;

/// 处理一个请求（**永不 panic** —— 错误都变成 HTTP 响应）。
pub fn handle(req: Request, ctx: &Arc<Ctx>) {
    // ── 安全三层（顺序有讲究）──

    // ① Host —— 防 DNS rebinding。不看这个，后面全是白搭。
    let host = header(&req, "Host");
    if !auth::host_ok(host.as_deref(), ctx.port) {
        return reply(req, 400, "text/plain", b"bad host".to_vec(), None);
    }

    // ② Origin —— 防"别的网页跨源调我们的 API"
    //
    // ⚠️ 白名单里**必须有我们自己的 origin**：浏览器规定非 GET/HEAD（比如加标注那次 POST）
    //    即使**同源**也会带 `Origin` 头。只放 vite 的话 prod 会 403
    //    （同源请求反被判成"别的网页"）—— 2026-10-18 推理补的，见下面的预检注释。
    let mut allowed: Vec<String> = vec![
        format!("http://127.0.0.1:{}", ctx.port),
        format!("http://localhost:{}", ctx.port),
    ];
    if let AssetSource::Vite { origin } = &ctx.assets {
        allowed.push(origin.clone()); // dev：页面在 vite 上
    }
    let origin = header(&req, "Origin");
    let cors = origin
        .as_deref()
        .filter(|o| allowed.iter().any(|a| a == o))
        .map(|o| o.to_string());
    if !auth::origin_ok(origin.as_deref(), &allowed) {
        return reply(req, 403, "text/plain", b"bad origin".to_vec(), cors);
    }

    // ③ token —— 挡浏览器盲扫端口
    //
    // ## ⚠️ 静态资源豁免（2026-11-05 真机踩到）
    //
    // **不能让静态资源也校验 token。** 原因不是「偷懒」，是浏览器做**不到**：
    //
    // ```html
    // <script type="module" crossorigin src="/assets/index-xxx.js"></script>
    // ```
    //
    // 这是 `vite build` 产出的相对路径，它**不会继承父页面的 `?token=`**。
    // 而我们的 HTML 是从 `/doc?file=…&token=…` 返回的 —— 于是：
    //
    // | 请求 | 带 token？ | 结果 |
    // |---|---|---|
    // | `GET /doc?file=…&token=…`（HTML） | ✅ 页面自己带的 | 200 |
    // | `GET /assets/index-xxx.js`（HTML 里引的） | ❌ **不带** | **401** |
    // | `GET /assets/index-xxx.css` | ❌ **不带** | **401**（且 MIME 成了 text/plain）|
    //
    // ⇒ 浏览器拿不到 JS/CSS，页面白屏。控制台报的是一堆
    //    `401 Unauthorized` 和 `Refused to apply style ... MIME type ('text/plain')`。
    //
    // ### 为什么这个洞一直没被发现
    //
    // 之前 debug 包一直走 [`AssetSource::Vite`]（页面在 1420，资源归 vite 供），
    // **从来没真正走到 Embedded 这条路**。2026-11-05 加了「vite 不可达就降级 Embedded」
    // 之后才第一次走到 —— 于是暴露了这个一直藏着的问题。
    //
    // ### 为什么不担心安全
    //
    // 放行的**只有 `/assets/` 前缀**，那里面是**打包进 app 的前端代码**：
    // 任何人拿到 `/Applications/legion.app` 本来就能读到它们。不是用户数据。
    //
    // ⚠️ **真正的敏感数据（`/api/*` 的文件内容 / 标注、`/doc` 的文件路径）
    //    必须继续校验 token** —— 见下面的测试。
    let url = req.url().to_string();
    let (path, query) = split_url(&url);
    let q = parse_query(query);

    // ── ④ LLM router（#548）—— 放在 token 那条之前 ──
    //
    // ⚠️ **顺序有讲究**：它用 `Authorization: Bearer`，不是 `?token=`。
    //    放进下面那条 query token 校验里会被无差别 401。
    //
    // ⚠️ 但 Host / Origin 两层（上面 ①②）**必须已经过完** ——
    //    router 那边只管自己的 Bearer，不重复做 rebinding / 跨源检查。
    if super::llm_router::owns(path) {
        return super::llm_router::handle(req, ctx, path);
    }

    // ⚠️ **只能放行 `/assets/` 前缀**，不能用 catch-all 放行。
    //    下面的 `match` 有个 catch-all 分支 `p => serve_asset(...)`，
    //    若在这里放宽成「非 /api 就放行」，会把未知路径也一并放进来。
    let is_static = path.starts_with("/assets/") || path == "/favicon.ico";
    if !is_static && !auth::token_ok(&ctx.token, q.get("token").map(|s| s.as_str())) {
        return reply(req, 401, "text/plain", b"bad token".to_vec(), cors);
    }

    // ③.5 CORS 预检 —— dev 里加标注必经的一关
    //
    // 浏览器对「`POST` + `Content-Type: application/json`」会先发一个 `OPTIONS`，
    // 不答它 ⇒ 真正的 POST 根本不发出去，前端只看到 `Failed to fetch`
    // （**看起来像网络断了**，其实是被同源策略拦的）。
    //
    // ⚠️ 2026-10-18 实测踩到：**读标注一路正常，只有加标注失败** ——
    //    GET 是"简单请求"不预检，POST+JSON 才预检 ⇒ 这个坑只在写的时候露头。
    if req.method() == &Method::Options {
        return reply_preflight(req, cors);
    }

    // 只有加标注是 POST，其余一律 GET
    let is_post_ok = path == "/api/highlight" && req.method() == &Method::Post;
    if req.method() != &Method::Get && !is_post_ok {
        return reply(req, 405, "text/plain", b"method not allowed".to_vec(), cors);
    }

    match path {
        "/" | "/doc" | "/index.html" => serve_view(req, ctx, &q, cors),
        "/api/docMeta" => serve_meta(req, &q, cors),
        "/api/docBytes" => serve_bytes(req, &q, cors),
        "/api/annotations" => serve_annotations(req, &q, cors),
        "/api/highlight" => serve_highlight(req, cors),
        "/api/cast" => serve_cast(req, ctx, &q, cors),
        p => serve_asset(req, ctx, p, cors),
    }
}

// ─────────────────────── 各端点 ───────────────────────

fn serve_view(req: Request, ctx: &Arc<Ctx>, q: &Q, cors: Option<String>) {
    let Some(raw) = q.get("file") else {
        return reply(req, 400, "text/plain", b"missing ?file=".to_vec(), cors);
    };

    // ⭐ **PDF 一律先开副本，再让前端去读副本**。
    //
    // 为什么在服务端做而不是前端：
    // 前端要是能选"读原件还是副本"，就一定有人（或被改的代码）去写原件。
    // 放在这里 ⇒ **viewer 拿到的路径永远是副本，原件结构上不可能被改**。
    //
    // ⚠️ 每次打开都开一份新副本（旧的在 /tmp 里，系统会清）。
    //    这是「用户可能在别处改过原文件」的代价 —— 缓存副本才是第二份真相。
    // ⚠️ 判据在 `viewers` 的表里 —— 这里只问「要不要副本」那一个事实。
    //
    // ⭐ **已经是副本就不再开**（issue #943）。
    //
    // `Embedded`（打包版）下面会把前端 302 到带副本路径的 URL，浏览器回来时
    // 这条 `file` 已经是副本了。不开这条闸门就是**无限开副本 + 无限 302**。
    // 判据只看路径（`is_managed_copy`），不信客户端传的任何标记。
    let made_copy = needs_copy_before_view(raw) && !crate::document::shown::is_managed_copy(raw);
    let file = if made_copy {
        match crate::document::shown::copy_for_edit(
            raw,
            std::path::Path::new(crate::document::shown::COPY_ROOT),
        ) {
            Ok(p) => p.to_string_lossy().to_string(),
            Err(e) => {
                return reply(
                    req,
                    500,
                    "text/plain",
                    format!("开副本失败：{e}").into_bytes(),
                    cors,
                )
            }
        }
    } else {
        raw.clone()
    };
    let q = {
        let mut m = q.clone();
        m.insert("file".to_string(), file);
        m
    };

    match &ctx.assets {
        // dev：页面在 vite 上 —— 直接给 index.html 的**同一份**内容不现实
        // （vite 的 index.html 要经过它的 transform）。所以给一个极小的跳板页，
        // 它把 token 带到 vite 的 /doc 上（vite 的 dev server 也认这个路径）。
        //
        // ⚠️ 为什么要跳板而不是 302？
        //    302 也能做，但跳板页能顺手把 token 存进 sessionStorage，
        //    后面 API 调用就不用一直挂在 URL 上了。
        AssetSource::Vite { origin } => {
            let file = q.get("file").cloned().unwrap_or_default();
            // ⚠️ **必须带 `api`** —— 页面在 1420，API 在我们这个端口，
            //    前端靠它知道该 fetch 谁（否则会打到 vite 上，拿到 index.html）。
            let next = format!(
                "{origin}/doc?file={}&token={}&api=http://127.0.0.1:{}",
                encode(&file),
                encode(&ctx.token),
                ctx.port
            );
            let html = format!(
                r#"<!doctype html><meta charset="utf-8">
<title>legion</title>
<script>
  // token 存起来（后续 API 调用从这里取，不用挂在 URL 上）
  sessionStorage.setItem("legion.token", {token_json});
  location.replace({next_json});
</script>
<noscript>需要 JavaScript</noscript>"#,
                token_json = serde_json::to_string(&ctx.token).unwrap_or_default(),
                next_json = serde_json::to_string(&next).unwrap_or_default(),
            );
            reply(
                req,
                200,
                "text/html; charset=utf-8",
                html.into_bytes(),
                cors,
            )
        }
        // prod：给内嵌的 index.html
        //
        // ⭐ **开了副本就必须把副本路径交给前端**（issue #943，会写坏用户文件的 P0）。
        //
        // 曾经的 bug：副本开了、`q` 里的 `file` 也换成了副本，然后这里
        // 直接把内嵌 `index.html` 发回去 —— **URL 还停在原件上**。
        // 前端从 URL 读 `file` ⇒ 拿到原件 ⇒ `editing` = 原件 ⇒ 标注写进原件。
        //
        // 为什么 dev 一直没暴露：`Vite` 分支是**跳板页**，它自己把副本路径
        // 写进 `next` URL。两条分支形状不同，而只有 dev 那条有测试。
        //
        // 修法：302 到带副本路径的同一个 `/doc`（不能换新路径 ——
        // `main.ts` 里 `isViewer` 的判据就是 `pathname === "/doc"`）。
        // 浏览器回来后 `file` 已经在 `COPY_ROOT` 下 ⇒ 上面的 `made_copy` 为假
        // ⇒ 不再开副本、不再 302。
        AssetSource::Embedded(get) => {
            if made_copy {
                // 副本路径从 `q` 读 —— `file` 已经被 move 进去了，
                // 再留一份变量就是同一个事实两个名字。
                let copied = q.get("file").map(String::as_str).unwrap_or_default();
                let loc = format!("/doc?file={}&token={}", encode(copied), encode(&ctx.token));
                return redirect(req, &loc, cors);
            }
            match get("/index.html") {
                Some((bytes, _)) => reply(req, 200, "text/html; charset=utf-8", bytes, cors),
                None => reply(
                    req,
                    500,
                    "text/plain",
                    b"no embedded index.html".to_vec(),
                    cors,
                ),
            }
        }
    }
}

fn serve_meta(req: Request, q: &Q, cors: Option<String>) {
    let Some(file) = q.get("file") else {
        return reply(
            req,
            400,
            "application/json",
            br#"{"error":"missing file"}"#.to_vec(),
            cors,
        );
    };

    let p = std::path::Path::new(file);
    let meta = match std::fs::metadata(p) {
        Ok(m) if m.is_file() => DocMeta {
            path: file.clone(),
            name: p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default(),
            kind: kind_of(file).to_string(),
            pages: crate::document::annotations::info(file)
                .map(|i| i.pages)
                .unwrap_or(0),
            size: m.len(),
        },
        _ => {
            return reply(
                req,
                404,
                "application/json",
                br#"{"error":"file not found"}"#.to_vec(),
                cors,
            )
        }
    };

    let body = serde_json::to_vec(&meta).unwrap_or_default();
    reply(req, 200, "application/json; charset=utf-8", body, cors);
}

fn serve_bytes(req: Request, q: &Q, cors: Option<String>) {
    let Some(file) = q.get("file") else {
        return reply(req, 400, "text/plain", b"missing file".to_vec(), cors);
    };
    let (code, mime, body) = match std::fs::read(file) {
        Ok(bytes) => (200, "application/octet-stream", bytes),
        Err(e) => (
            404,
            "text/plain",
            format!("读不到 {file}：{e}").into_bytes(),
        ),
    };
    reply(req, code, mime, body, cors);
}

fn serve_annotations(req: Request, q: &Q, cors: Option<String>) {
    let Some(file) = q.get("file") else {
        return reply(
            req,
            400,
            "application/json",
            br#"{"error":"missing file"}"#.to_vec(),
            cors,
        );
    };
    match crate::document::annotations::read(file) {
        Ok(list) => reply(
            req,
            200,
            "application/json; charset=utf-8",
            serde_json::to_vec(&list).unwrap_or_default(),
            cors,
        ),
        Err(e) => reply(
            req,
            400,
            "application/json",
            format!(
                r#"{{"error":{}}}"#,
                serde_json::to_string(&e.to_string()).unwrap_or_default()
            )
            .into_bytes(),
            cors,
        ),
    }
}

/// 加一条高亮（**会改文件** —— 但改的是副本，`serve_view` 已经保证）。
fn serve_highlight(mut req: Request, cors: Option<String>) {
    let mut body = String::new();
    if req.as_reader().read_to_string(&mut body).is_err() {
        return reply(
            req,
            400,
            "application/json",
            r#"{"error":"读不到请求体"}"#.as_bytes().to_vec(),
            cors,
        );
    }

    #[derive(serde::Deserialize)]
    struct In {
        file: String,
        highlight: crate::document::NewHighlight,
    }

    let Ok(input) = serde_json::from_str::<In>(&body) else {
        return reply(
            req,
            400,
            "application/json",
            r#"{"error":"JSON 格式不对"}"#.as_bytes().to_vec(),
            cors,
        );
    };

    match crate::document::annotations::add_highlight(&input.file, &input.highlight) {
        Ok(list) => reply(
            req,
            200,
            "application/json; charset=utf-8",
            serde_json::to_vec(&list).unwrap_or_default(),
            cors,
        ),
        Err(e) => reply(
            req,
            400,
            "application/json",
            format!(
                r#"{{"error":{}}}"#,
                serde_json::to_string(&e.to_string()).unwrap_or_default()
            )
            .into_bytes(),
            cors,
        ),
    }
}

/// Phase2 · MJPEG 投屏流。
///
/// ⚠️ 帧字节**不进 IPC**：ides 把 CastSession 注册成帧源，这里只按 session 取出来，
/// 包成 `MjpegStream`（一个 `Read`），交给 tiny_http 以 chunked 边产边发。
///
/// - token 已在 `handle` 的公共闸校验过（非 static 端点），这里不重复。
/// - session 未注册 → 404（不是 200 空流，也不 401 —— 让 agent 分清「没开播」和「没权限」）。
/// - 帧泵跑在本请求线程，`permit` 活到 `respond` 返回；流一停线程退、名额归还。
fn serve_cast(req: Request, ctx: &Arc<Ctx>, q: &Q, cors: Option<String>) {
    let Some(session) = q.get("session") else {
        return reply(req, 400, "text/plain", b"missing session".to_vec(), cors);
    };
    let Some(entry) = ctx.cast.entry_for(session) else {
        return reply(
            req,
            404,
            "text/plain",
            b"no such cast session".to_vec(),
            cors,
        );
    };

    let content_type = format!("multipart/x-mixed-replace; boundary={}", cast::BOUNDARY);
    let headers = vec![
        Header::from_bytes(b"Content-Type".as_slice(), content_type.as_bytes()),
        // 别让浏览器/代理缓存一帧当整张图
        Header::from_bytes(b"Cache-Control".as_slice(), b"no-store".as_slice()),
    ]
    .into_iter()
    .flatten()
    .collect();

    // data_length=None ⇒ tiny_http 走 chunked（亲验 response.rs:169-177）⇒ 流式吐帧。
    let resp = Response::new(
        StatusCode(200),
        headers,
        cast::MjpegStream::new(entry),
        None,
        None,
    );
    let resp = finish(resp, cors);
    let _ = req.respond(resp);
}

fn serve_asset(req: Request, ctx: &Arc<Ctx>, path: &str, cors: Option<String>) {
    match &ctx.assets {
        AssetSource::Embedded(get) => match get(path) {
            Some((bytes, mime)) => reply(req, 200, &mime, bytes, cors),
            None => reply(req, 404, "text/plain", b"not found".to_vec(), cors),
        },
        // dev 里静态资源归 vite，我们不该收到这些请求
        AssetSource::Vite { .. } => reply(req, 404, "text/plain", b"not found".to_vec(), cors),
    }
}

// ─────────────────────── 响应 ───────────────────────

fn reply(req: Request, code: u16, mime: &str, body: Vec<u8>, cors: Option<String>) {
    let mut resp = finish(
        Response::from_data(body).with_status_code(StatusCode(code)),
        cors,
    );
    if let Ok(h) = Header::from_bytes(b"Content-Type", mime.as_bytes()) {
        resp = resp.with_header(h);
    }
    let _ = req.respond(resp);
}

/// 302 到 `location`。
///
/// ⚠️ 用 **302（临时）不是 301**：URL 里的副本路径每次打开都可能不一样
/// （`copy_for_edit` 按指纹建目录），301 会被浏览器永久缓存 ⇒ 下次直接读旧副本，
/// 那就是第二份真相。
///
/// ⚠️ 跟 [`reply`] 共用 [`finish`] —— 安全头两份实现早会有一边漏
/// `Referrer-Policy`（那条挡的是 token 经 Referer 漏给第三方）。
fn redirect(req: Request, location: &str, cors: Option<String>) {
    let mut resp = finish(Response::empty(StatusCode(302)), cors);
    if let Ok(h) = Header::from_bytes(b"Location", location.as_bytes()) {
        resp = resp.with_header(h);
    }
    let _ = req.respond(resp);
}

/// ⭐ 每条响应都要带的头 —— **只此一份**。
///
/// `reply` / `redirect` 都走它。写两份的代价是：新的那条路漏一个头，
/// 而漏的那一个恰好是挡 token 泄露的那个。
///
/// ⚠️ 泛型而不是写死 `Cursor<Vec<u8>>`：`Response::empty()` 给的是
/// `Response<Empty>` —— 写死类型会逼所有人绕一道 `from_data(vec![])`。
fn finish<B: std::io::Read>(mut resp: Response<B>, cors: Option<String>) -> Response<B> {
    for (k, v) in [
        // ⚠️ 挡 token 经 Referer 漏给第三方。
        //    实测：默认策略 `strict-origin-when-cross-origin` 已经只发 origin
        //    （不带 path/query）⇒ 这条是**零成本保险**，不依赖浏览器默认值。
        ("Referrer-Policy", "no-referrer"),
        ("X-Content-Type-Options", "nosniff"),
        // viewer 不需要被别的站嵌入
        ("X-Frame-Options", "DENY"),
        // viewer 是一次性的：缓存只会让人看到旧页面
        ("Cache-Control", "no-store"),
    ] {
        if let Ok(h) = Header::from_bytes(k.as_bytes(), v.as_bytes()) {
            resp = resp.with_header(h);
        }
    }
    if let Some(o) = cors {
        if let Ok(h) = Header::from_bytes(b"Access-Control-Allow-Origin", o.as_bytes()) {
            resp = resp.with_header(h);
        }
    }
    resp
}

/// CORS 预检的应答（`OPTIONS`）。
///
/// 只答"允许什么"，不答任何数据（规范要求预检不带 body）。
/// ⚠️ 允许的源**只有** `cors` 里那一个 —— 跟其他响应用的是同一份白名单，
/// 不在这里另开一套判据（两套判据必然漂）。
fn reply_preflight(req: Request, cors: Option<String>) {
    let mut resp = Response::empty(StatusCode(204));
    for (k, v) in [
        ("Access-Control-Allow-Methods", "GET, POST, OPTIONS"),
        // 我们唯一会带的非简单头
        ("Access-Control-Allow-Headers", "content-type"),
        // 预检结果缓存 10 分钟：每次加标注都预检一次太浪费
        ("Access-Control-Max-Age", "600"),
        ("Vary", "Origin"),
        ("Cache-Control", "no-store"),
    ] {
        if let Ok(h) = Header::from_bytes(k.as_bytes(), v.as_bytes()) {
            resp = resp.with_header(h);
        }
    }
    if let Some(o) = cors {
        if let Ok(h) = Header::from_bytes(b"Access-Control-Allow-Origin", o.as_bytes()) {
            resp = resp.with_header(h);
        }
    }
    let _ = req.respond(resp);
}

// ─────────────────────── 小工具 ───────────────────────

fn header(req: &Request, name: &str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().to_string())
}

pub(crate) fn split_url(url: &str) -> (&str, &str) {
    match url.split_once('?') {
        Some((p, q)) => (p, q),
        None => (url, ""),
    }
}

/// 文件类型（viewer 据此选渲染器）。
///
/// ⚠️ **判据不在这里** —— 在 [`crate::document::kind_of`]（最终来自 `viewers` 的那张表）。
/// 这里只是把 `ViewerId` 转成字符串。之前在这是**一份完整的 `ends_with` 副本**，
/// 跟 `document::kind_of` 各算各的（#918 收掉）。
///
/// 返回的就是 [`crate::document::viewers::ViewerId::as_str`] ——
/// 跟 `DocInfo.kind` 的序列化值**同一个真相源**（`serde_round_trips_via_as_str` 守着）。
pub fn kind_of(path: &str) -> &'static str {
    crate::document::kind_of(path).as_str()
}

/// 给 `/doc` 页面的文件**要不要先开一份副本**再交出去。
///
/// 只有 PDF 要：标注会写进给前端的那个路径，**那个路径必须是副本**，
/// 原件在结构上就不可能被改（“谁要写，谁拿副本”）。
///
/// ⚠️ 单抽成函数是为了**能测**：这个判断原本长在 `serve_view` 里，
/// 没有任何测试覆盖 —— 写成“只有图片要副本”也一样绿。
pub fn needs_copy_before_view(path: &str) -> bool {
    crate::document::viewers::resolve(path).id == crate::document::viewers::ViewerId::Pdf
}

pub(crate) fn parse_query(q: &str) -> Q {
    let mut m = Q::new();
    for pair in q.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        m.insert(urldecode(k), urldecode(v));
    }
    m
}

fn urldecode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b[i]);
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `/api/docMeta` 的 `kind` 值域 —— **七档全集**。
    ///
    /// ⚠️ 期望值写**字面量**，不写 `ViewerId::Pdf.as_str()`：那样是自证
    /// （期望值跟被测值同源，改了表也不会红）。这里是**跨语言契约**，
    /// 前端 `VIEWER_IDS`（`contract.ts`）也是字面量，两边各自钉住同一个值域。
    ///
    /// 历史：它曾经只有四行、值域是 `pdf | md | other`（#919）。#918 第 2 步
    /// 把 `md → markdown`、`other` 拆成四档之后，这里**当场红了** ——
    /// 那正是它存在的意义：契约改了，钉契约的测试必须跟着动，而不是静默漂过去。
    #[test]
    fn kind_detection() {
        // 大小写无关
        assert_eq!(kind_of("/tmp/a.pdf"), "pdf");
        assert_eq!(kind_of("/tmp/A.PDF"), "pdf");
        assert_eq!(kind_of("/tmp/A.MD"), "markdown");
        // 八档全集，一档不少
        assert_eq!(kind_of("/tmp/a.md"), "markdown");
        assert_eq!(kind_of("/tmp/a.markdown"), "markdown");
        assert_eq!(kind_of("/tmp/a.rs"), "code");
        assert_eq!(kind_of("/tmp/a.json"), "code");
        // ✗ 代码档**不许**把「渲染成网页 / 成排版」的两种抢走
        assert_eq!(kind_of("/tmp/a.html"), "sandboxedHtml");
        assert_eq!(kind_of("/tmp/a.htm"), "sandboxedHtml");
        assert_eq!(kind_of("/tmp/a.png"), "image");
        assert_eq!(kind_of("/tmp/a.txt"), "plainText");
        assert_eq!(kind_of("/tmp/a.docx"), "docx");
        assert_eq!(kind_of("/tmp/A.DOCX"), "docx");
        // 交付产物里的音视频（2026-12-16）：两个新档，值跟 Rust `as_str` 一字不差
        assert_eq!(kind_of("/tmp/a.mp4"), "video");
        assert_eq!(kind_of("/tmp/A.MP4"), "video");
        assert_eq!(kind_of("/tmp/a.ogv"), "video");
        assert_eq!(kind_of("/tmp/a.wav"), "audio");
        assert_eq!(kind_of("/tmp/A.WAV"), "audio");
        assert_eq!(kind_of("/tmp/a.ogg"), "audio");
        // ✗ `.mov` / `.mkv` 落不了 `<video>` ⇒ 仍然看不了（不能算成 video）
        assert_eq!(kind_of("/tmp/a.mov"), "unsupported");
        assert_eq!(kind_of("/tmp/a.mkv"), "unsupported");
        // ✗ `.doc` 是老 OLE 格式，docx 档**不许**把它抢走（那会得到一个空右栏）
        assert_eq!(kind_of("/tmp/a.doc"), "unsupported");
        assert_eq!(kind_of("/tmp/无后缀"), "unsupported");
    }

    /// ⭐ **接线断言**：`/doc` 只给 PDF 开副本。
    ///
    /// 这个判断原来直接写在 `serve_view` 里，没有任何测试覆盖 ——
    /// 改成“只有图片要副本”也全绿，而那个错会让 PDF 标注写进**原件**。
    ///
    /// ⚠️ 剩下半格的缺口如实说：本函数抽出来了且能测，但 **`serve_view`
    /// 到底调没调它**仍然只能靠读代码 —— 真钉死得给 `serve_view` 造
    /// `Request` / `Ctx` 夹具，那套夹具不存在。没造，记在 #918。
    #[test]
    fn only_pdf_needs_a_copy() {
        for p in ["/tmp/a.pdf", "/tmp/A.PDF"] {
            assert!(
                needs_copy_before_view(p),
                "{p} 必须开副本（标注只许写副本）"
            );
        }
        for p in [
            "/tmp/a.md",
            "/tmp/a.html",
            "/tmp/a.png",
            "/tmp/a.txt",
            "/tmp/a.docx",
            "/tmp/noext",
        ] {
            assert!(!needs_copy_before_view(p), "{p} 不该开副本");
        }
    }

    #[test]
    fn query_parsing_handles_encoding() {
        let q = parse_query("file=%2Ftmp%2Fa.pdf&token=abc");
        assert_eq!(q.get("file").unwrap(), "/tmp/a.pdf");
        assert_eq!(q.get("token").unwrap(), "abc");
    }

    #[test]
    fn url_roundtrip() {
        let original = "/tmp/中文 文件.pdf";
        let enc = encode(original);
        assert_eq!(urldecode(&enc), original);
    }
}
