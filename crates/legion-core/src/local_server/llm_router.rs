//! **LLM router** —— `/v1/*` 的转发端点（issue #548）。
//!
//! ## 它解决什么
//!
//! `ChatClient` 的配置在 `create` 时**就烤死了**（`base_url` / `api_key` / `model` / `effort`
//! 全在同一个 `ChatConfig` 里）。于是「给某个 agent 换个模型」现在做不到，改完还得重启。
//!
//! 这个端点把那些字段变成**可以每请求现算**的：
//!
//! ```text
//! client 侧（烤死，但烤的都是不会变的值）       router 侧（每请求现算）
//! ─────────────────────────────────────       ──────────────────────
//! base_url = 127.0.0.1:PORT/v1          →     查表：逻辑名 → 真模型
//! api_key  = 本地虚拟 token              →     注入：真 key
//! model    = 逻辑名（adai / refine）      →     改写成真模型名
//! ```
//!
//! ## ⚠️ 第 1 步只做**直通**
//!
//! 这一步**不改写任何东西** —— `model` 原样传、key 用配置里那个。
//! 验收判据是**负向的**：legion 行为跟现在**完全一样**，任何差异都是 bug。
//!
//! 先证明「多一跳没问题」（尤其**流式**），第 2 步才敢往上加逻辑名和配置表。
//!
//! ## ⚠️ 认证跟 viewer 那条路**不是一套**
//!
//! viewer 用 `?token=xxx`（浏览器地址栏能带）。LLM client 是 HTTP 客户端，
//! 它带的是 `Authorization: Bearer ...`。
//!
//! ⇒ 两条路的 token 校验方式不同，**不能共用**。这里认 Bearer。
//!
//! 但 `Host` 和 `Origin` 两层在 `router::handle` 里**已经过了**
//! （`origin_ok(None, ..)` = true —— HTTP 客户端不发 Origin，那是正常情况）。
//!
//! ## ⚠️⚠️ 流式必须自己写 —— 不能用 `Response::new(..)`
//!
//! 这是 2026-11-15 **实测出来的**，不是猜的（#548 第七节说的「唯一可能推翻
//! 方案的技术风险」真的成立了）。
//!
//! 第一版用的是「官方姿势」：
//!
//! ```ignore
//! let reader = res.body_mut().as_reader();      // 惰性，看着很对
//! let resp = Response::new(status, .., reader, None, None);
//! req.respond(resp);                            // ❌ 全部攒完才吐
//! ```
//!
//! 实测（30 个 20 字节 delta，各隔 20ms）：
//!
//! | | 首字节 | 总耗时 |
//! |---|---|---|
//! | 直连上游 | **2.1ms** | 703ms |
//! | 经过第一版 router | **680.9ms** | 681ms |
//!
//! ## 根因（读 tiny_http 源码读出来的）
//!
//! `Response::write_back` 里是：
//!
//! ```ignore
//! let mut writer = Encoder::new(writer);
//! io::copy(&mut reader, &mut writer)?;   // ← 不 flush
//! ```
//!
//! 而 `writer` 底下是 `BufWriter::with_capacity(1024, ...)`（`client.rs:63`）。
//! ⇒ **凑不满 1024 字节就不落 socket**，而 SSE 的 delta 往往只有几十字节。
//! 短回答（< 1KB）会被**从头攒到尾**，用户看到的是「憋半天然后一次性吐出来」。
//!
//! ## 绕法：`into_writer()` + 自己 flush
//!
//! `Request::into_writer()` 给一个 `Box<dyn Write + Send>`，**自己控制 flush**：
//!
//! ```ignore
//! let mut w = req.into_writer();
//! w.write_all(head)?; w.flush()?;
//! loop { w.write_all(chunk_frame)?; w.flush()?; }   // ← 每块都 flush
//! ```
//!
//! 同样条件实测：**首字节 2.5ms**（跟直连一样）。
//!
//! ⚠️ 代价：不能再用 `Response`，要自己写 chunked 帧。但那就十几行，
//! 而且换来的是「跟现在一模一样」—— 这正是第 1 步的验收判据。

use std::io::Read;
use std::sync::Arc;

use tiny_http::{Header, Method, Request, Response, StatusCode};

use super::router::Ctx;

/// 上游网关的配置 —— **第 1 步只用前两个字段**。
///
/// ⚠️ 名字叫 `Upstream` 不叫 `Provider`：第 2 步会引入「模型 id → 凭据」的
/// 全量映射表（`auto/` 前缀 ≠ provider，见 #548 第十节），那时这里是
/// **一个 map**，不是单个结构。现在留最简单的形状，别提前抽象。
#[derive(Debug, Clone)]
pub struct LlmUpstream {
    /// 上游网关的**根地址，不带 `/v1`**。
    ///
    /// ## ⚠️⚠️ 为什么不带 `/v1`（一个字段不能背两种语义）
    ///
    /// `IDES_BASE_URL` 的约定是「API base」—— async-openai 在它后面拼
    /// `/chat/completions`（**不带** `/v1`）。所以环境里那个
    /// `http://127.0.0.1:3425/v1` 里的 `/v1` 是**它自己带的**。
    ///
    /// 而 client 指向我们时，`base_url = http://127.0.0.1:PORT/v1`，
    /// 拼出来请求路径是 `/v1/chat/completions` —— **也带 `/v1`**。
    ///
    /// ⇒ 如果这个字段再当一个「带 /v1 的 API base」用，就会拼出
    /// `/v1/v1/chat/completions`。
    ///
    /// ⇒ 统一成：**这里只存根**（`http://127.0.0.1:3425`），
    /// `path` 原样拼（它自带 `/v1`）。两边都带 `/v1` 而且只有一个 /v1。
    ///
    /// （构造时自动削尾部 `/v1` —— 见 [`LlmUpstream::new`]。不要指望
    ///  调用方记得削，那就又变成「需要别人记得」。）
    pub base_url: String,
    /// 上游的真 key。**只在这个进程里出现**，绝不交给 agent。
    pub api_key: String,
    /// 我们自己的虚拟 token —— agent 侧拿的是这个，不是真 key。
    ///
    /// ⚠️ **空串 = 不校验 = 谁都能用**。所以空串直接拒绝这条路
    /// （见 [`is_configured`]）—— 见 `new_token` 那条注释：
    /// 「本地没配 ⇒ 常量空 = 没 token」正是要避免的情形。
    pub inbound_token: String,
}

impl LlmUpstream {
    /// 构造，并**自动把尾部 `/v1` 削掉**。
    ///
    /// ⚠️ 这一步不是「顺手规范化」，是防一个真会发生的错误：
    /// 调用方手上拿到的是 `IDES_BASE_URL`（带 `/v1`），直接塞进来就 404。
    /// 让构造函数负责，比让每个调用方记得强。
    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        let mut base = base_url.into().trim().trim_end_matches('/').to_string();
        // ⚠️ 可能有多个尾部斜杠 / 大写 V1，循环削到不能削为止
        loop {
            let trimmed = base
                .trim_end_matches('/')
                .trim_end_matches("/v1")
                .trim_end_matches("/V1")
                .to_string();
            if trimmed == base {
                break;
            }
            base = trimmed;
        }
        Self {
            base_url: base,
            api_key: api_key.into(),
            inbound_token: token.into(),
        }
    }

    /// 配置完整吗？缺一样就不该开这条路。
    ///
    /// ⚠️ **不完整的配置不能静默降级成「不校验」** —— 那等于把
    /// router 变成一个开着门的代理。宁可整条路 503。
    pub fn is_configured(&self) -> bool {
        !self.base_url.trim().is_empty()
            && !self.api_key.trim().is_empty()
            && !self.inbound_token.trim().is_empty()
    }
}

/// 请求体上限。
///
/// chat completions 的请求会随对话变长 —— 长对话 + 大工具结果能到几 MB。
/// 但**不能无限**：这是个只绑 loopback 却仍要防「自己这边出 bug 把内存打爆」的端点。
///
/// ⚠️ 撞到上限要**明确报错**，不能截断后转发（截断的 JSON 会在上游炸出
/// 一个跟真实原因毫无关系的 400）。
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// 上游整体超时。
///
/// ⚠️ 流式对话可能跑很久（长工具链），但**不能无限** —— 否则一个卡住的上游
/// 会把这个线程永久占住（`tiny_http` 是每请求一线程的模型）。
///
/// 600s 的依据：比任何一次正常对话都长，又不至于让人以为「没反应」。
const UPSTREAM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// 这个路径归 llm_router 管吗。
pub fn owns(path: &str) -> bool {
    path.starts_with("/v1/")
}

/// 处理一个 `/v1/*` 请求（**永不 panic** —— 错误都变成 HTTP 响应）。
///
/// 调用方（`router::handle`）已经过了 Host / Origin 两层。
pub fn handle(mut req: Request, ctx: &Arc<Ctx>, path: &str) {
    let Some(up) = ctx.llm.as_deref().filter(|u| u.is_configured()) else {
        // ⚠️ 503 而不是 404：这条路径**存在**，只是没配好。
        //    404 会让人去查路由，503 才是「上游没配」这个真实原因。
        return reply_text(
            req,
            503,
            "LLM router 未配置上游（base_url / api_key / token 缺一）",
        );
    };

    // ── 认证：Bearer ──
    //
    // 校验失败一律 401 且**不说缺什么** —— 这个端点绑在 loopback 上，
    // 可能被浏览器里的恶意页面盲扫；告诉它「token 格式不对」等于帮忙。
    let got = header_value(&req, "Authorization")
        .and_then(|v| v.strip_prefix("Bearer ").map(|s| s.trim().to_string()));
    if !super::auth::token_ok(&up.inbound_token, got.as_deref()) {
        return reply_text(req, 401, "unauthorized");
    }

    // ── 方法：GET（/v1/models）和 POST（/v1/chat/completions）放行 ──
    let is_get = req.method() == &Method::Get;
    let is_post = req.method() == &Method::Post;
    if !is_get && !is_post {
        return reply_text(req, 405, "method not allowed");
    }

    // ── 读请求体（GET 没有）──
    let body = if is_post {
        match read_body(&mut req) {
            Ok(b) => b,
            Err(e) => return reply_text(req, e.0, e.1),
        }
    } else {
        Vec::new()
    };

    // ── 拼上游 URL ──
    //
    // ⚠️ `base_url` 尾部斜杠要削掉，否则 `https://x/v1//v1/chat/completions`。
    //    `path` 自带 `/v1/...`（client 的 `base_url` 是 `127.0.0.1:PORT/v1`，
    //    它拼出来就是 `/v1/chat/completions`），所以这里**不能**再补 `/v1`。
    let url = format!("{}{}", up.base_url.trim().trim_end_matches('/'), path);

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(UPSTREAM_TIMEOUT))
        .build()
        .into();

    // ⚠️⚠️ **从干净的 header 重建，不在原 header 上加**。
    //
    // 这是 #548 第七节坑② 的落地。`egg` 的实账：
    // 不同 provider 的 auth header 名不同（`x-api-key` vs `Authorization`），
    // 往**已经有旧 header 的 dict** 里注入新凭据**不会覆盖旧的** ——
    // 结果是「旧 key 和真 key 同时出现」，而上游可能认的是旧那个。
    //
    // ⇒ 这里只放三样：Content-Type / Accept / 我们自己的 Authorization。
    //    **其它一律不转发**（包括 client 带来的任何认证头、Cookie、Referer）。

    // ⚠️ ureq 的 `RequestBuilder` 是 **typestate**：`post()` 给
    //    `RequestBuilder<WithBody>`，`get()` 给 `RequestBuilder<WithoutBody>`。
    //    两者**不是一个类型**，不能塞进同一个 `if/else` 表达式。
    //    抽泛型函数也不行（`header` 在两种 typestate 上的签名不同）⇒ 手写两遍。
    let sent = if is_post {
        agent
            .post(&url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("Authorization", &format!("Bearer {}", up.api_key))
            .send(body.as_slice())
    } else {
        agent
            .get(&url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("Authorization", &format!("Bearer {}", up.api_key))
            .call()
    };

    let mut res = match sent {
        Ok(r) => r,
        // ⚠️ ureq 3.x 对 4xx/5xx 返回 Err，但**状态码是有的** ——
        //    必须原样透传，不能糊成 502。
        //
        //    为什么这条重要：上层 `ChatClient` 的重试层是靠**状态码**判断
        //    该不该重试（429 / 5xx 可重试，401 不可）。包成 500 会让它
        //    对「key 错了」这种必败的事疯狂重试。
        Err(ureq::Error::StatusCode(code)) => {
            return reply_text(req, code, "upstream returned an error status");
        }
        Err(e) => {
            return reply_text(req, 502, &format!("连不上上游：{e}"));
        }
    };

    let status = res.status().as_u16();
    let reason = res.status().canonical_reason().unwrap_or("OK").to_string();

    // ⚠️ 只搬 `Content-Type` —— 别的都**不搬**。
    //
    // 特别是 `Content-Length` / `Transfer-Encoding`：
    // 那是上游那一跳的编码决定，我们这一跳全走 chunked（见下）。
    // 照搬 Content-Length 会让客户端按错误的长度读。
    let content_type = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();

    // ⭐⭐ **从这里开始自己接管连接**（不再用 `Response`）。
    //
    // 为什么：`Response` 内部的 `io::copy` 不 flush，而底下的
    // `BufWriter` 是 1024 字节的 —— SSE 的 delta 几十字节一块，
    // 凑不满就一直不落 socket。实测首字节从 2ms 拖到 681ms。
    // 详见文件头那段。
    let mut sink = req.into_writer();

    // ⚠️ 写完头要**立刻 flush** —— 否则客户端连状态码都看不到。
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Transfer-Encoding: chunked\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n"
    );
    if sink
        .write_all(head.as_bytes())
        .and_then(|_| sink.flush())
        .is_err()
    {
        return; // 客户端已经断了，没什么可做的
    }

    // ── 边读上游边转，**每块 flush** ──
    //
    // ⚠️ 不攒批：上游吐多少就转多少。这是「行为跟现在完全一样」的全部含义。
    let mut upstream = res.body_mut().as_reader();
    let mut buf = [0u8; 8192];
    loop {
        let n = match upstream.read(&mut buf) {
            Ok(0) => break, // 上游吐完了
            Ok(n) => n,
            Err(_) => break, // 上游断了 —— 下面的 0 帧会告诉客户端「到此为止」
        };
        // chunked 帧：`<十六进制长度>\r\n<payload>\r\n`
        let frame = format!("{:x}\r\n", n);
        if sink.write_all(frame.as_bytes()).is_err()
            || sink.write_all(&buf[..n]).is_err()
            || sink.write_all(b"\r\n").is_err()
            || sink.flush().is_err()
        {
            // 客户端断开（用户切走了 / 关了）—— 直接停，不报错。
            // ⚠️ 这跟「上游出错」是两件事，别混淆成 502。
            return;
        }
    }

    // 结束帧
    let _ = sink.write_all(b"0\r\n\r\n");
    let _ = sink.flush();
}

// ─────────────────────── 小工具 ───────────────────────

/// 读 body，超上限明确报错。
fn read_body(req: &mut Request) -> Result<Vec<u8>, (u16, &'static str)> {
    let mut buf = Vec::new();
    // 多读 1 字节用来判断「是不是超了」——
    // 只读到 MAX 就停的话，分不清「刚好 MAX」和「超过 MAX」。
    let n = req
        .as_reader()
        .take(MAX_BODY_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|_| (400, "读请求体失败"))?;
    if n > MAX_BODY_BYTES {
        // ⚠️ 413 而不是 400：让上游/客户端知道是**大小**问题。
        //    截断后转发是最差的选择 —— 上游会报一个跟真实原因无关的 400。
        return Err((413, "请求体超过 16MB 上限"));
    }
    Ok(buf)
}

/// 取一个 header（同名多个时取第一个）。
///
/// ⚠️ 两个 tiny_http 的坑：
/// - `HeaderField::equiv` 要求 `&'static str`（它内部拿字面量做比较）——
///   所以参数是 `&'static str` 而不是 `&str`。字面量调用照写就行。
/// - `HeaderValue` 没有 `to_str()`；它 Deref 到 `AsciiStr`，而 `AsciiStr` 有 `Display`
///   ⇒ 直接 `to_string()`。
fn header_value(req: &Request, name: &'static str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.to_string())
}

fn reply_text(req: Request, code: u16, msg: &str) {
    let mut resp = Response::from_data(msg.as_bytes().to_vec()).with_status_code(StatusCode(code));
    if let Ok(h) = Header::from_bytes(b"Content-Type", b"text/plain; charset=utf-8") {
        resp.add_header(h);
    }
    let _ = req.respond(resp);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(base: &str, key: &str, token: &str) -> LlmUpstream {
        LlmUpstream::new(base, key, token)
    }

    #[test]
    fn new_strips_trailing_v1() {
        // ⚠️ 这条防的是一个真会发生的 404：调用方手上是 `IDES_BASE_URL`，
        //    它带 `/v1`；而我们拼 path 时 path 也自带 `/v1`。
        assert_eq!(
            up("http://127.0.0.1:3425/v1", "k", "t").base_url,
            "http://127.0.0.1:3425"
        );
        // 没 /v1 的不动
        assert_eq!(
            up("https://api.deepseek.com", "k", "t").base_url,
            "https://api.deepseek.com"
        );
        // 尾部斜杠
        assert_eq!(up("http://x:1/v1/", "k", "t").base_url, "http://x:1");
        assert_eq!(up("http://x:1/", "k", "t").base_url, "http://x:1");
        // 大写也削
        assert_eq!(up("http://x:1/V1", "k", "t").base_url, "http://x:1");
        // 中间有 v1 的**不能**动（否则把路径名削了）
        assert_eq!(
            up("http://x:1/v1/proxy", "k", "t").base_url,
            "http://x:1/v1/proxy"
        );
    }

    /// ⭐ 端到端拼 URL —— 两边都带 `/v1`，而且只能有一个。
    #[test]
    fn upstream_url_has_exactly_one_v1() {
        let u = up("http://127.0.0.1:3425/v1", "k", "t");
        // 这就是 client 发过来的 path 形状（它的 base_url 是 `.../v1`）
        let url = format!("{}{}", u.base_url, "/v1/chat/completions");
        assert_eq!(url, "http://127.0.0.1:3425/v1/chat/completions");
        assert_eq!(url.matches("/v1").count(), 1, "拼出了两个 /v1：{url}");
    }

    #[test]
    fn owns_only_v1_paths() {
        assert!(owns("/v1/chat/completions"));
        assert!(owns("/v1/models"));
        // ⚠️ 别把 viewer 那几条吃进去
        assert!(!owns("/doc"));
        assert!(!owns("/api/docMeta"));
        assert!(!owns("/assets/index.js"));
        // 相似前缀但不是
        assert!(!owns("/v1extra/x"));
    }

    #[test]
    fn configured_requires_all_three() {
        assert!(up("http://x", "sk-1", "tok").is_configured());
        // ⚠️ 空 token 必须判成「没配好」—— 否则就是一个开着门的代理
        assert!(!up("http://x", "sk-1", "").is_configured());
        assert!(!up("http://x", "", "tok").is_configured());
        assert!(!up("", "sk-1", "tok").is_configured());
        // 只有空白也不行
        assert!(!up("  ", "sk-1", "tok").is_configured());
    }
}
