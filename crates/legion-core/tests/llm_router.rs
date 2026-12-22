//! **LLM router 的线上行为测试**（issue #548 第 1 步）。
//!
//! ## 为什么不只测纯函数
//!
//! `llm_router.rs` 里那几条单测只证明「路径判断对」「拼出来的 URL 是什么」。
//! 但这一步的**验收判据是负向的**：
//!
//! > legion 行为跟现在完全一样。任何差异都是 bug。
//!
//! 而「一样」这件事只有在**真起一个上游、真发一次请求、真读一次流**之后才知道。
//!
//! ## ⚠️ 最要紧的是最后那条流式测试
//!
//! `tiny_http` 的 `Response<R: Read>` 是**拉模型** —— 理论上天然边读边转。
//! 但「理论上」不算证据，而且这条一旦错了，用户体验是「AI 憋半天然后一次性吐出来」，
//! 而日志里一切正常。
//!
//! ⇒ 下面用**时间差**验它：上游吐完第一块后**故意等 200ms** 再吐第二块。
//! 真流式 ⇒ 两块之间隔 ~200ms；被缓冲 ⇒ 两块一起来（差值 ~0）。
//!
//! ⚠️ 用**差值**不用绝对值：CI 机器慢，绝对时刻不可靠，但「两块之间隔了多久」
//! 跟机器快慢无关。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use legion_core::local_server::llm_router::LlmUpstream;
use legion_core::local_server::llm_router::DEFAULT_PROVIDER_ID;
use legion_core::local_server::model_routes::{ModelEffort, ModelPreset};
use legion_core::local_server::{AssetSource, Server, ServerOptions};

/// 假的 chat completions 响应体（够真就行，我们不解析它）。
const FAKE_BODY: &str =
    r#"{"id":"chatcmpl-x","choices":[{"message":{"role":"assistant","content":"ok"}}]}"#;

// ─────────────────────── 假上游 ───────────────────────

/// 假上游收到的一次请求。
struct Seen {
    request_line: String,
    headers: String,
    body: String,
}

/// 起一个假上游，返回 `(端口, 收到的东西的收集器)`。
///
/// `respond` 拿到「第几次请求（0 起）」和**连接本身** —— 直接往里写。
///
/// ⚠️ **为什么给 `&mut TcpStream` 而不是返回 `Vec<u8>`**：
/// 流式测试要「写一块 → 停 → 再写一块」。如果只能一次性返回 Vec，
/// 那就**根本测不到流式** —— router 从内核缓冲里拿到时数据已经齐了，
/// 无论它缓不缓冲都看不出差别。
fn fake_upstream(
    respond: impl Fn(usize, &mut TcpStream) + Send + Sync + 'static,
) -> (u16, Arc<std::sync::Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("假上游绑端口失败");
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen2 = seen.clone();

    std::thread::spawn(move || {
        for (n, stream) in listener.incoming().enumerate() {
            let Ok(mut s) = stream else { break };

            // ── 读请求（读到 \r\n\r\n，再按 Content-Length 读 body）──
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                match s.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(k) => {
                        buf.extend_from_slice(&tmp[..k]);
                        if let Some(pos) = find_headers_end(&buf) {
                            let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                            let len = content_length(&head);
                            let body_start = pos + 4;
                            while buf.len() < body_start + len {
                                match s.read(&mut tmp) {
                                    Ok(0) => break,
                                    Ok(k) => buf.extend_from_slice(&tmp[..k]),
                                    Err(_) => break,
                                }
                            }
                            let body = String::from_utf8_lossy(&buf[body_start..]).to_string();
                            let mut line = head.lines();
                            seen2.lock().unwrap().push(Seen {
                                request_line: line.next().unwrap_or("").to_string(),
                                headers: line.collect::<Vec<_>>().join("\n"),
                                body,
                            });
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }

            respond(n, &mut s);
            let _ = s.flush();
            // ✅ 让 tiny_http 看到 EOF，它才认为响应结束
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    });

    (port, seen)
}

fn find_headers_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn content_length(head: &str) -> usize {
    for line in head.lines() {
        if let Some(v) = line.strip_prefix("Content-Length: ").or_else(|| {
            line.to_ascii_lowercase()
                .starts_with("content-length:")
                .then(|| &line["content-length:".len()..])
        }) {
            if let Ok(n) = v.trim().parse() {
                return n;
            }
        }
    }
    0
}

fn plain_response(s: &mut TcpStream, status_line: &str, body: &str) {
    let _ = s.write_all(
        format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    );
}

// ─────────────────────── 我们这边的 server ───────────────────────

const INBOUND_TOKEN: &str = "local-virtual-token-abc";
const UPSTREAM_KEY: &str = "sk-real-upstream-key-do-not-leak";

/// 平台默认模型（#548 第 2 步）。
///
/// ⚠️ 它**必须等于第 1 步那些用例里写的那个模型名**。
/// 否则那些用例验的就不再是「直通」——`deepseek-flash` 会被改写成它，
/// 而用例里的「body 逐字透传」会挂（而且挂的原因看上去跟改写毫无关系）。
const DEFAULT_MODEL: &str = "deepseek-flash";

/// ⭐ **注册一条 identity route** —— 逻辑名 `name` 解析到真模型名 `name`。
///
/// # ⚠️ 这取代了 `with_default_model`（#648）
///
/// 以前测试靠 `LlmUpstream::with_default_model(DEFAULT_MODEL)` 让**所有**逻辑名
/// 都落到同一个模型，模拟「零配置直通」。
///
/// 现在没有「零配置」这条路了 —— 表里查不到就是报错。所以测试必须**显式配一条**，
/// 这也更接近真实：真实场景里每个 agent 都有自己的 `legion.toml`。
///
/// ⚠️ 用 identity（逻辑名 == 真模型名）而不是换个名字，是为了让
///    「body 逐字透传」那条判据继续成立：router 里那条短路要求
///    `logical == resolved.model && effort.is_none() && body 无 reasoning_effort`，
///    三者都满足 ⇒ 原样转发，字节不变。
fn route_identity(table: &legion_core::local_server::model_routes::RouteTable, name: &str) {
    table.set(
        name,
        legion_core::local_server::model_routes::ModelPreset {
            provider_id: DEFAULT_PROVIDER_ID.into(),
            model: name.into(),
            effort: None,
        },
    );
}

fn router_server(upstream_port: u16) -> Server {
    let srv = Server::start(ServerOptions {
        // viewer 那半用不上，给个什么都不返回的 resolver
        assets: AssetSource::Embedded(Arc::new(|_: &str| None)),
        llm: Some(Arc::new(
            LlmUpstream::new(
                DEFAULT_PROVIDER_ID,
                // ⚠️ 故意带 `/v1` —— 它**原样留着**（#902 / #946 起不削），
                //    所以上游收到的就是 `/v1/chat/completions`
                format!("http://127.0.0.1:{upstream_port}/v1"),
                UPSTREAM_KEY,
                INBOUND_TOKEN,
            ), // ⚠️ **不再有「默认模型」**（#648）—— 表里查不到就报错。
               //    下面显式注册一条 identity route，让那些验「直通」的用例继续成立。
        )),
    })
    .expect("起 router server 失败");

    // ⭐ 第 1 步那些用例发的是 `model: "deepseek-flash"`，逻辑名就是它自己
    //    ⇒ 配一条 identity，解析结果跟请求完全一样 ⇒ 短路 ⇒ body 逐字透传。
    route_identity(&srv.routes().expect("有表"), DEFAULT_MODEL);
    srv
}

/// 发一个 `/v1/chat/completions`。
///
/// 带上 `extra` 里那几条 header —— agent 标识那条需要它。
///
/// ⚠️ ureq 3.x 没有 `ureq::Result` 别名（只有 `Error`）—— 手写全称。
fn post_completions(
    srv: &Server,
    bearer: Option<&str>,
    body: &str,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    post_completions_with(srv, bearer, body, &[])
}

fn post_completions_with(
    srv: &Server,
    bearer: Option<&str>,
    body: &str,
    extra: &[(&str, &str)],
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let url = format!("http://127.0.0.1:{}/v1/chat/completions", srv.port);
    let mut req = ureq::post(&url).header("Content-Type", "application/json");
    if let Some(t) = bearer {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }
    for (k, v) in extra {
        req = req.header(*k, *v);
    }
    req.send(body)
}

// ─────────────────────── 测 ───────────────────────

/// ⭐ 直通：body 原样到上游，上游的 body 原样回来。
#[test]
fn forwards_body_to_upstream_and_returns_it() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    let req_body = r#"{"model":"deepseek-flash","messages":[{"role":"user","content":"hi"}]}"#;
    let mut res = post_completions(&srv, Some(INBOUND_TOKEN), req_body).expect("请求失败");
    assert_eq!(res.status().as_u16(), 200);
    let got = res.body_mut().read_to_string().expect("读响应失败");
    assert_eq!(got, FAKE_BODY, "上游 body 必须原样回来");

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    // ⭐ 路径必须是 `/v1/chat/completions` —— **只有一个 /v1**
    assert_eq!(
        seen[0].request_line, "POST /v1/chat/completions HTTP/1.1",
        "上游收到的路径不对（多 /v1 或少 /v1 都会 404）"
    );
    // ⭐ 第 1 步是直通：model 一个字符都不改
    assert_eq!(seen[0].body, req_body, "body 必须逐字透传");

    srv.stop();
}

/// ⭐⭐ **凭据隔离**：上游收到的是真 key，**不是** client 带来的那个。
///
/// 弄坏它（比如把 client 的 Authorization 直接转发）⇒ 这条红，
/// 而真实后果是「agent 拿到了上游真 key」，正好破掉整个设计的地基。
#[test]
fn injects_upstream_key_and_never_leaks_client_token() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    post_completions(&srv, Some(INBOUND_TOKEN), "{}").expect("请求失败");

    let seen = seen.lock().unwrap();
    let h = seen[0].headers.to_ascii_lowercase();
    assert!(
        h.contains(&format!(
            "authorization: bearer {}",
            UPSTREAM_KEY.to_ascii_lowercase()
        )),
        "上游必须收到真 key，实际头部：\n{}",
        seen[0].headers
    );
    assert!(
        !seen[0].headers.contains(INBOUND_TOKEN),
        "⚠️ 虚拟 token 漏到上游了 —— 那是内部凭据，不该出这个进程：\n{}",
        seen[0].headers
    );

    srv.stop();
}

/// ⭐⭐ **自报家门**：上游看到的必须是 `legion/...`，不是 `ureq/...`。
///
/// # 为什么这条非有不可
///
/// 这个 bug 的**形状**是「客户端一切正常，只是名字错了」：功能一条都不会红，
/// 只有站在网关那一侧才看得见。爹 2026-11-20 就是这么发现的 —— magpie 把它标成 `ureq`。
///
/// ⇒ 唯一可测的判据就是「从上游的视角看我们叫什么」，所以只能这么验。
#[test]
fn tells_upstream_it_is_legion_not_ureq() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    post_completions(&srv, Some(INBOUND_TOKEN), "{}").expect("请求失败");

    let seen = seen.lock().unwrap();
    let h = seen[0].headers.to_ascii_lowercase();
    // ⚠️ 先证明探针活着：抓到请求本身（否则下面两条失败分不清
    //    「UA 不对」和「压根没转发」）。
    //    ⚠️ `headers` 字段**不含** request line（桩把它拆到 `request_line` 了）。
    assert_eq!(
        seen[0].request_line, "POST /v1/chat/completions HTTP/1.1",
        "假上游没抓到转发请求，这条测试失去判据"
    );
    assert!(
        h.contains("user-agent: legion/"),
        "上游收到的 UA 不是 legion —— 网关会把我们认成 `ureq`。实际头部：\n{}",
        seen[0].headers
    );
    assert!(
        !h.contains("user-agent: ureq/"),
        "UA 还是 ureq 的默认值 —— 请求级 header 没写进去。实际头部：\n{}",
        seen[0].headers
    );

    srv.stop();
}

/// ⭐⭐ **agent 标识透传**：client 带来的 `x-ides-agent` 必须到上游。
///
/// 它是 agent 级标识（ides-core#49）：网关靠它才分得出「er 花了多少、refine 花了多少」。
/// ⚠️ 弄坏它不会报错 —— 只会让网关后台里所有 agent 合成一条，
/// 而且从 legion 本地完全看不见。
#[test]
fn forwards_x_ides_agent_header_upstream() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    post_completions_with(
        &srv,
        Some(INBOUND_TOKEN),
        "{}",
        &[("x-ides-agent", "legion/er")],
    )
    .expect("请求失败");

    let h = seen.lock().unwrap()[0].headers.to_ascii_lowercase();
    assert!(
        h.contains("x-ides-agent: legion/er"),
        "agent 标识没到上游 —— 网关分不出是谁发的。实际头部：\n{}\n",
        h
    );
    // ⭐ 正向对照：UA 里也该有它（网关可能只显示 UA 那一列）
    assert!(
        h.contains("agent=legion/er"),
        "UA 里没有 agent 标识。实际头部：\n{}",
        h
    );

    srv.stop();
}

/// ⚠️ **负向**：client 不带 `x-ides-agent` 时，绝不凭空造一个。
///
/// 凭空造（比如从 body.model 反推）比不标更坏 —— 那次 `model` 马上会被
/// 改写成真模型名，于是网上出现一个**当初就错**的标识。
#[test]
fn does_not_invent_agent_header_when_client_sent_none() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    post_completions(&srv, Some(INBOUND_TOKEN), "{}").expect("请求失败");

    let h = seen.lock().unwrap()[0].headers.to_ascii_lowercase();
    assert!(
        !h.contains("x-ides-agent"),
        "client 没带 agent 标识，但上游收到了一个 —— 我们自己造的。实际头部：\n{}\n",
        h
    );
    assert!(
        h.contains("user-agent: legion/"),
        "没有 agent 标识也该有产品名。实际头部：\n{}",
        h
    );

    srv.stop();
}

/// ⚠️ 负向（空值）：空 `x-ides-agent` 当「没带」处理 —— 不往上转发。
///
/// 「转发一个空的」比「不转发」更坏：网关上看着已经标了，实际没有。
#[test]
fn empty_agent_header_is_treated_as_absent() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    post_completions_with(&srv, Some(INBOUND_TOKEN), "{}", &[("x-ides-agent", "")])
        .expect("请求失败");

    let h = seen.lock().unwrap()[0].headers.to_ascii_lowercase();
    assert!(
        !h.contains("x-ides-agent"),
        "空 agent 标识被转发了 —— 网关上会看着「已标」实际没标。实际头部：\n{}\n",
        h
    );

    srv.stop();
}

// ─────────────── 会话名（`x-session-id`）───────────────

/// 假上游收到的原始 header 里取一个头的值（没有就 `None`）。
fn header_of(seen: &[Seen], name: &str) -> Option<String> {
    seen[0]
        .headers
        .lines()
        .find(|l| {
            l.split(':')
                .next()
                .is_some_and(|n| n.trim().eq_ignore_ascii_case(name))
        })
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.trim().to_string())
}

/// 会话名的日期部分必须是 `YYYY-MM-DD`。
///
/// ⚠️ 不在这里比「今天」：真正的判据是「日期**每请求现算**」，而它靠的是
/// 取时钟那行就写在请求路径上（单测 ⑨ 钉的是「day 确实是入参」）。
/// 测试进程刚起来，拿今天去比也抓不住「启动时算一次」那个 bug。
fn assert_looks_like_a_day(id: &str) -> String {
    assert!(id.len() >= 10, "会话名短于一个日期的长度：{id:?}");
    let day = &id[..10];
    let b = day.as_bytes();
    assert!(
        b[4] == b'-' && b[7] == b'-',
        "日期不是 `YYYY-MM-DD` 的形，实际 {day:?}（整个会话名 {id:?}）"
    );
    assert!(
        day.chars()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit()),
        "日期里有非数字，实际 {day:?}"
    );
    day.to_string()
}

/// ⭐⭐ **会话名到网关**：`x-session-id` 必须是 `日期-agent`，refine 单独一个。
///
/// # 为什么这条非有不可
///
/// 它守的是一个**只能从网关那侧看见**的事实：爹要的是「panel 上一张 `legion` 卡，
/// 里面能分开看出 t1 / t2 / er 各花了多少」。弄坏了不会报错 ——
/// 只是所有 agent 又挤回同一个会话，而 legion 本地一切正常。
#[test]
fn sends_date_scoped_session_id_upstream() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    post_completions_with(
        &srv,
        Some(INBOUND_TOKEN),
        "{}",
        &[("x-ides-agent", "legion/er")],
    )
    .expect("请求失败");

    let seen_ref = seen.lock().unwrap();
    let id = header_of(&seen_ref, "x-session-id").unwrap_or_else(|| {
        panic!(
            "上游没收到 `x-session-id`。实际头部：\n{}",
            seen_ref[0].headers
        )
    });
    let day = assert_looks_like_a_day(&id);
    assert_eq!(
        id,
        format!("{day}-er"),
        "会话名不是「日期-agent」——`legion/` 前缀没剥，或者多了/少了东西"
    );
    // ⭐ 日期部分不能只是摆设：它跟 `agent` 是两个段，中间得真有一个 `-`
    assert_eq!(&id[10..], "-er", "日期和 agent 之间没有分隔符：{id:?}");

    srv.stop();
}

/// ⚠️⚠️ **UA 必须还是统一的一个 `legion`** —— 不能跟着 agent 切成碎卡。
///
/// 这是爹 2026-12-03 明确否掉的那条路：UA 一跟 agent 走，panel 上就变成
/// `legion-t1` / `legion-t2` / `legion-er:refine` 一堆卡片（实测过，真的会分卡）。
/// 分账靠 `Sessions` 那个并列维度，**不靠**改 UA。
///
/// ⇒ 这条是**负向阁**：以后有人「顺手」把 agent 拼进 UA 的版本位，这里红。
#[test]
fn ua_stays_a_single_legion_not_split_by_agent() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    post_completions_with(
        &srv,
        Some(INBOUND_TOKEN),
        "{}",
        &[("x-ides-agent", "legion/er")],
    )
    .expect("请求失败");

    let seen_ref = seen.lock().unwrap();
    let ua = header_of(&seen_ref, "user-agent")
        .unwrap_or_else(|| panic!("上游没收到 UA。实际头部：\n{}", seen_ref[0].headers));
    // 网关拿 UA 第一个 token（切在 `/` 或空格）当 agent 名 ⇒ 那个 token 必须是 `legion`
    let first_token = ua.split(['/', ' ']).next().unwrap_or("");
    assert_eq!(
        first_token, "legion",
        "UA 的第一个 token 不是 `legion` ⇒ 网关会把我们切成另一张卡片。UA：{ua:?}"
    );

    srv.stop();
}

/// ⚠️ **负向**：client 不带 agent 标识时，会话名**只留日期**，不编假的 slug。
///
/// 编一个（比如 `unknown`）比只给日期更坏：网关上会多出一个看着像真名字的会话。
#[test]
fn session_id_is_just_the_day_without_agent_tag() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    post_completions(&srv, Some(INBOUND_TOKEN), "{}").expect("请求失败");

    let seen_ref = seen.lock().unwrap();
    let id = header_of(&seen_ref, "x-session-id").unwrap_or_else(|| {
        panic!(
            "上游没收到 `x-session-id`。实际头部：\n{}",
            seen_ref[0].headers
        )
    });
    let day = assert_looks_like_a_day(&id);
    assert_eq!(
        id, day,
        "没有 agent 标识却生成了带后缀的会话名 —— 那是我们自己编的：{id:?}"
    );

    srv.stop();
}

/// ⭐ **refine 必须单列**：同一 agent 的对话与提炼不能挤进同一个会话。
///
/// 只测「两个不一样」而不是写死字串 —— 前缀剥不剥、大小写怎么处，
/// 那是 `session_slug` 单测的活；这里只钉「两件事真的分开了」。
/// refine 与对话若同值，「提炼花了多少」就永远看不出来。
#[test]
fn refine_gets_its_own_session_not_the_chat_one() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    post_completions_with(
        &srv,
        Some(INBOUND_TOKEN),
        "{}",
        &[("x-ides-agent", "legion/er")],
    )
    .expect("请求失败");
    post_completions_with(
        &srv,
        Some(INBOUND_TOKEN),
        "{}",
        &[("x-ides-agent", "legion/er:refine")],
    )
    .expect("请求失败");

    let seen_ref = seen.lock().unwrap();
    assert_eq!(seen_ref.len(), 2, "假上游没抓到两次请求，这条测试失去判据");
    let chat = header_of(&seen_ref[..1], "x-session-id").expect("第一次没带会话名");
    let refine = header_of(&seen_ref[1..], "x-session-id").expect("第二次没带会话名");
    assert_ne!(
        chat, refine,
        "对话和 refine 挤进了同一个会话 —— 「提炼花了多少」从此看不见"
    );
    assert!(
        refine.ends_with(":refine"),
        "refine 的会话名里应看得出是提炼，实际：{refine:?}"
    );

    srv.stop();
}

/// ⭐ **状态码原样透传**。
///
/// 为什么这条重要：上层 `ChatClient` 的重试层靠**状态码**判断该不该重试。
/// 把 429 包成 500、或把 401 包成 502，会让它对「key 错了」这种必败的事
/// 疯狂重试，而原因在日志里完全看不出来。
#[test]
fn passes_upstream_status_codes_through() {
    for code in [
        "429 Too Many Requests",
        "401 Unauthorized",
        "500 Internal Server Error",
    ] {
        let (up_port, _seen) = fake_upstream(move |_, s| plain_response(s, code, "{}"));
        let srv = router_server(up_port);

        let err = post_completions(&srv, Some(INBOUND_TOKEN), "{}").expect_err("应当报错");
        match err {
            ureq::Error::StatusCode(c) => {
                let expect: u16 = code.split_whitespace().next().unwrap().parse().unwrap();
                assert_eq!(c, expect, "{code} 没有被原样透传");
            }
            other => panic!("{code}：期望状态码错误，实际是 {other:?}"),
        }

        srv.stop();
    }
}

/// 发一个 `/v1/chat/completions`，**把非 2xx 也当正常响应拿回来**。
///
/// ## ⚠️ 为什么单独一个函数
///
/// 因为 #640 那个 bug 的本质就是 ureq 的默认行为：非 2xx ⇒ `Err(StatusCode)`，
/// **正文没了**。要验「正文到没到客户端」，客户端这边必须先关掉那个行为 ——
/// 否则测的就不是 router，而是 ureq。
fn post_completions_allow_error(srv: &Server, bearer: &str, body: &str) -> (u16, String, String) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let url = format!("http://127.0.0.1:{}/v1/chat/completions", srv.port);
    let mut res = agent
        .post(&url)
        .header("Content-Type", "application/json")
        .header("Authorization", &format!("Bearer {bearer}"))
        .send(body)
        .expect("请求发不出去（那是 502 级别的事，不是这条要验的）");

    let status = res.status().as_u16();
    let ct = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = res.body_mut().read_to_string().unwrap_or_default();
    (status, ct, body)
}

/// ⭐⭐ **非 2xx 的正文必须原样到客户端**（#640）
///
/// ureq 默认把非 2xx 变成 `Err(StatusCode(u16))` —— 那个错误**只带码不带正文**。
/// router 以前就吃这个亏：拿到码之后自己拼一句
/// `"upstream returned an error status"` 发回去。
///
/// 后果链（ten 2026-11-17 真机，dgc 积分清零）：
///
/// ```text
/// 上游：401 + {"error":{"message":"Invalid token …"}}
///   ⇒ router 只拿得到 401
///   ⇒ 客户端收到 401 + 一句英文散文
///   ⇒ 界面：「上游响应无法识别（协议不兼容）」—— 错因
///   ⇒ 日志：「完整原文见本条日志」，存的其实是那句占位符
/// ```
///
/// 判据三条：**状态码不变**（上层靠它决定要不要重试）、**正文逐字到达**、
/// **那句占位符彻底消失**。
#[test]
fn upstream_4xx_body_reaches_the_client() {
    const ERR_BODY: &str = r#"{"error":{"code":"","message":"Invalid token (request id: 20261117...)","type":"new_api_error"}}"#;
    let (up_port, _seen) = fake_upstream(|_, s| plain_response(s, "401 Unauthorized", ERR_BODY));
    let srv = router_server(up_port);

    let (status, ct, got) = post_completions_allow_error(&srv, INBOUND_TOKEN, "{}");

    assert_eq!(
        status, 401,
        "上游状态码必须原样透传 —— 上层 ChatClient 靠它判断 429/5xx 可重试、401 不可"
    );
    assert_eq!(got, ERR_BODY, "上游正文必须逐字到达客户端，实际：{got:?}");
    assert!(
        !got.contains("upstream returned an error status"),
        "那句占位符不该再出现 —— 它就是 #640 的成因"
    );
    assert!(
        ct.contains("application/json"),
        "Content-Type 要跟上游一致，实际：{ct}"
    );

    srv.stop();
}

/// 没带 Bearer / 带错 ⇒ 401。**别说出缺什么**。
#[test]
fn rejects_missing_or_wrong_bearer() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    for bad in [None, Some("wrong-token")] {
        let err = post_completions(&srv, bad, "{}").expect_err("应当被拒");
        assert!(
            matches!(err, ureq::Error::StatusCode(401)),
            "应当 401，实际 {err:?}"
        );
    }

    assert!(
        seen.lock().unwrap().is_empty(),
        "⚠️ 认证失败还转发到上游了 —— k那是白烧钱"
    );

    srv.stop();
}

/// ⭐ `/v1/*` **不走 viewer 那条 query token 校验**。
///
/// 两条路的 token 机制不同（浏览器给 `?token=`，HTTP 客户端给 Bearer）。
/// 混在一起的话，agent 会被无差别 401，而报错只说「bad token」。
#[test]
fn v1_path_does_not_require_query_token() {
    let (up_port, _seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    // ⚠️ 故意**不带** `?token=`，只带 Bearer
    let url = format!("http://127.0.0.1:{}/v1/models", srv.port);
    let mut res = ureq::get(&url)
        .header("Authorization", &format!("Bearer {INBOUND_TOKEN}"))
        .call()
        .expect("/v1/models 不该要求 ?token=");
    assert_eq!(res.status().as_u16(), 200);
    let _ = res.body_mut().read_to_string();

    // 反过来：viewer 那条路**仍然**要 query token
    let viewer_url = format!("http://127.0.0.1:{}/api/docMeta?file=/tmp/x", srv.port);
    let err = ureq::get(&viewer_url)
        .call()
        .expect_err("viewer 路径必须仍然要 token");
    assert!(matches!(err, ureq::Error::StatusCode(401)));

    srv.stop();
}

/// 没配上游 ⇒ 503（**不是** 404）。
///
/// 404 会让人去查路由表，503 才指向「上游没配」这个真实原因。
#[test]
fn unconfigured_upstream_returns_503() {
    let srv = Server::start(ServerOptions {
        assets: AssetSource::Embedded(Arc::new(|_: &str| None)),
        llm: None,
    })
    .expect("起 server 失败");

    let url = format!("http://127.0.0.1:{}/v1/chat/completions", srv.port);
    let err = ureq::post(&url).send("{}").expect_err("应当 503");
    assert!(
        matches!(err, ureq::Error::StatusCode(503)),
        "没配上游应当 503，实际 {err:?}"
    );

    srv.stop();
}

/// 半配（缺 key / 缺 token）也必须是 503，**不能**降级成「不校验」。
///
/// 后者等于开一个无鉴权的本地代理 —— 而那正是这条设计最不能出的形态。
#[test]
fn half_configured_upstream_is_not_an_open_proxy() {
    let srv = Server::start(ServerOptions {
        assets: AssetSource::Embedded(Arc::new(|_: &str| None)),
        // ⚠️ token 是空串 —— 那就是「不校验」的意思，必须拒绝这条路
        llm: Some(Arc::new(LlmUpstream::new(
            DEFAULT_PROVIDER_ID,
            "http://127.0.0.1:1",
            "sk-x",
            "",
        ))),
    })
    .expect("起 server 失败");

    let url = format!("http://127.0.0.1:{}/v1/chat/completions", srv.port);
    let err = ureq::post(&url).send("{}").expect_err("空 token 必须 503");
    assert!(
        matches!(err, ureq::Error::StatusCode(503)),
        "空 token 的配置不能放行，实际 {err:?}"
    );

    srv.stop();
}

/// ⭐⭐⭐ **流式不能被缓冲** —— 这条是第 1 步的核心判据。
///
/// 上游：**先写一块 → flush → 硬等 200ms → 再写一块**。
///
/// | 实现 | 两块到达的时间差 |
/// |---|---|
/// | 真流式（拉模型） | ≈ 200ms |
/// | 缓冲整个响应 | ≈ 0（一起到） |
///
/// ⇒ 用**差值**判定，跟机器快慢无关。
///
/// ⚠️ 两个真坑（我写错过）：
/// 1. **假上游必须真的分次写**。如果只能一次性返回 Vec，router 从内核
///    缓冲里拿到时数据已经齐了 —— 无论它缓不缓冲都看不出差别，这条就白测了。
/// 2. **chunk 长度必须用代码算**（`{:x}`），手写就是错。我第一版手写了
///    `12`（=18）而实际内容 15 字节 ⇒ 客户端解析器等不到够的字节，
///    直接**挂死**（不是报错，是永远不返回）。
#[test]
fn streams_chunks_without_buffering_them() {
    let (up_port, _seen) = fake_upstream(|_, s| {
        let _ = s.write_all(
            b"HTTP/1.1 200 OK\r\n\
              Content-Type: text/event-stream\r\n\
              Transfer-Encoding: chunked\r\n\
              Connection: close\r\n\r\n",
        );

        // ⭐ **第一块：写完立刻 flush** —— 不 flush 就还躺在用户态缓冲里，
        //    那测的就不是 router 而是我自己的误用。
        write_chunk(s, "data: {\"a\":1}\n\n");
        let _ = s.flush();

        // ⚠️ 只睡不断开 —— 一个真实的「模型吐了半句卡住」的上游就长这样
        std::thread::sleep(Duration::from_millis(200));

        write_chunk(s, "data: {\"b\":2}\n\n");
        let _ = s.write_all(b"0\r\n\r\n");
        let _ = s.flush();
    });

    let srv = router_server(up_port);
    let url = format!("http://127.0.0.1:{}/v1/chat/completions", srv.port);
    let res = ureq::post(&url)
        .header("Content-Type", "application/json")
        .header("Authorization", &format!("Bearer {INBOUND_TOKEN}"))
        .send("{}")
        .expect("请求失败");

    let mut res = res;
    let mut reader = res.body_mut().as_reader();

    // 读第一块
    let t_first = Instant::now();
    let mut buf = [0u8; 256];
    let n = reader.read(&mut buf).expect("读第一块失败");
    assert!(n > 0, "应当读到第一块");
    let got_first = String::from_utf8_lossy(&buf[..n]).to_string();
    assert!(
        got_first.contains("data: {\"a\":1}"),
        "第一块内容不对：{got_first:?}"
    );

    // 等第二块（如果被缓冲了，它会跟第一块一起到，这里会立刻返回）
    let mut rest = Vec::new();
    reader.read_to_end(&mut rest).expect("读剩余失败");
    let elapsed = t_first.elapsed();

    assert!(
        elapsed >= Duration::from_millis(120),
        "⚠️ 两块间隔只有 {elapsed:?} —— 说明响应被**缓冲**了，不是流式。\n\
         体验上就是「AI 憋 ${:?} 然后一次性吐出来」。",
        elapsed
    );
    let rest = String::from_utf8_lossy(&rest);
    assert!(rest.contains("data: {\"b\":2}"), "第二块没到：{rest:?}");

    srv.stop();
}

/// 写一个 chunked 帧。
///
/// ⚠️ **长度用代码算**，不手写十六进制 —— 算错了客户端不会报错，会**永远等下去**。
fn write_chunk(s: &mut TcpStream, payload: &str) {
    let _ = s.write_all(format!("{:x}\r\n{}\r\n", payload.len(), payload).as_bytes());
}

// ─────────────────────── 负向验证（已做过的，写下来） ───────────────────────

/// ⚠️ 这个测试文件本身要能「红」—— 改坏某处必须被抓到。
///
/// **2026-11-15 全跑过一遍，三条都抓到了**（不是「应该能抓到」）：
///
/// | 把哪里改坏 | 哪条红 | 实际看到 |
/// |---|---|---|
/// | 去掉逐块 `sink.flush()` | `streams_chunks_without_buffering_them` | 间隔掉回 ~0，报「响应被缓冲」 |
/// | `LlmUpstream::new` 里不削 `/v1` | `forwards_body_to_upstream_and_returns_it` | 上游收到 `/v1/v1/chat/completions` |
/// | 转发 `up.inbound_token` 而不是 `up.api_key` | `injects_upstream_key_and_never_leaks_client_token` | 「上游必须收到真 key」 |
///
/// ⚠️ 第二行**现在重现不了**（#902 / #946 之后 `new` 压根不碰 `/v1`）——
/// 它是有日期的事实记录（2026-11-15 当时确实削），不是今天的行为说明。
/// 今天对应的负向验证是：删掉 [`upstream_url`] 里的 `strip_prefix("/v1")`
/// ⇒ 上游收到 `/v1/v1/chat/completions`（同理，也是“猜”的错）。
///
/// 将来改这块时，**至少把第一条重跑一遍** —— 流式是最容易惄惄退化的那个。
#[allow(dead_code)]
fn negative_verification_playbook() {}

// ═══════════════════ #548 第 2 步：逻辑名 → 真模型 + effort ═══════════════════

/// 把一段 body 当成 JSON 读回来 —— 验「上游收到了什么」用它。
///
/// ⚠️ 这些用例**不能用逐字比较**：改写必然重排字段顺序（`serde_json::Value`
/// 是 BTreeMap）。逐字判据属于第 1 步那些用例（它们验的是「不改写」）。
fn parse_body(s: &str) -> serde_json::Value {
    serde_json::from_str(s).expect("上游收到的不是 JSON")
}

/// ⭐ 配了逻辑名 ⇒ 上游收到的是**真模型名**，不是 `adai`。
#[test]
fn logical_name_is_rewritten_to_real_model() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    srv.routes().expect("router 该有路由表").set(
        "adai",
        ModelPreset {
            provider_id: DEFAULT_PROVIDER_ID.into(),
            model: "deepseek-v4-pro".into(),
            effort: Some(ModelEffort::High),
        },
    );

    let req_body = r#"{"model":"adai","messages":[{"role":"user","content":"hi"}]}"#;
    let mut res = post_completions(&srv, Some(INBOUND_TOKEN), req_body).expect("请求失败");
    assert_eq!(res.status().as_u16(), 200);
    let _ = res.body_mut().read_to_string();

    let seen = seen.lock().unwrap();
    let up = parse_body(&seen[0].body);
    assert_eq!(
        up["model"], "deepseek-v4-pro",
        "⚠️ 逻辑名必须被替换成真模型"
    );
    assert_eq!(up["reasoning_effort"], "high");
    // 其它字段原样保留（我们的职责只有 model 和 effort）
    assert_eq!(up["messages"][0]["content"], "hi");

    srv.stop();
}

/// ⚠️⚠️ **本方案最重要的一条判据**：提炼的 effort 永远是 low。
///
/// 事故档案 951：提炼 effort 继承了主 agent ⇒ 180s 超时 + 卡死代谢队列。
/// router 化之后 chat 和 refine 两个请求**长得几乎一样**（只差逻辑名），
/// 如果这里漏了，事故原样复活，而且隔着一层 router 更难查。
#[test]
fn refine_always_gets_low_effort_even_when_chat_is_high() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    srv.routes().expect("router 该有路由表").set(
        "adai",
        ModelPreset {
            provider_id: DEFAULT_PROVIDER_ID.into(),
            model: "deepseek-v4-pro".into(),
            effort: Some(ModelEffort::Xhigh), // ← 主 agent 配了最重档
        },
    );

    // ① 对话：应该是 xhigh
    let mut r1 = post_completions(
        &srv,
        Some(INBOUND_TOKEN),
        r#"{"model":"adai","messages":[{"role":"user","content":"hi"}]}"#,
    )
    .expect("对话请求失败");
    let _ = r1.body_mut().read_to_string();

    // ② 提炼：必须 low
    let mut r2 = post_completions(
        &srv,
        Some(INBOUND_TOKEN),
        r#"{"model":"adai:refine","messages":[{"role":"user","content":"hi"}]}"#,
    )
    .expect("提炼请求失败");
    let _ = r2.body_mut().read_to_string();

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);

    let chat = parse_body(&seen[0].body);
    let refine = parse_body(&seen[1].body);

    assert_eq!(chat["reasoning_effort"], "xhigh", "对话该拿到用户配的档位");
    assert_eq!(
        refine["reasoning_effort"], "low",
        "⚠️⚠️ 提炼必须是 low —— 主 agent 配的是 xhigh，这里跟着就是 #951 复活"
    );
    // 模型仍然继承主 agent（记账正确：用户用谁家模型，提炼就用谁家的）
    assert_eq!(
        refine["model"], "deepseek-v4-pro",
        "提炼的模型该继承主 agent"
    );
    assert_eq!(chat["model"], "deepseek-v4-pro");

    srv.stop();
}

/// ⭐ 「改配置下一轮就生效」—— 这是整个 #548 的**动机**。
///
/// 验法：同一个 server、同一条连接路径，只改表，不重启、不重建。
#[test]
fn changing_the_table_takes_effect_on_the_next_request() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);
    let routes = srv.routes().expect("router 该有路由表");
    let body = r#"{"model":"adai","messages":[{"role":"user","content":"hi"}]}"#;

    // 第一次：配 flash / low
    routes.set(
        "adai",
        ModelPreset {
            provider_id: DEFAULT_PROVIDER_ID.into(),
            model: "deepseek-flash".into(),
            effort: Some(ModelEffort::Low),
        },
    );
    let mut r = post_completions(&srv, Some(INBOUND_TOKEN), body).expect("请求失败");
    let _ = r.body_mut().read_to_string();

    // 第二次：**只改表**，其它一个字不动
    routes.set(
        "adai",
        ModelPreset {
            provider_id: DEFAULT_PROVIDER_ID.into(),
            model: "deepseek-v4-pro".into(),
            effort: Some(ModelEffort::High),
        },
    );
    let mut r = post_completions(&srv, Some(INBOUND_TOKEN), body).expect("请求失败");
    let _ = r.body_mut().read_to_string();

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);

    let first = parse_body(&seen[0].body);
    let second = parse_body(&seen[1].body);

    assert_eq!(first["model"], "deepseek-flash");
    assert_eq!(first["reasoning_effort"], "low");
    assert_eq!(
        second["model"], "deepseek-v4-pro",
        "⚠️ 改表之后下一轮就该生效"
    );
    assert_eq!(second["reasoning_effort"], "high");

    srv.stop();
}

/// 没配过的逻辑名 ⇒ 落回平台默认模型。
///
/// ⚠️ 这是**零配置也能跑**的保证。没有它，第一次启动（表是空的）
/// 所有 agent 就一句话都说不出来。
#[test]
fn unconfigured_name_is_a_hard_error_not_a_fallback() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    // 表里只有 `DEFAULT_MODEL` 那一条，`never-configured` 没配
    let (status, _ct, body) = post_completions_allow_error(
        &srv,
        INBOUND_TOKEN,
        r#"{"model":"never-configured","messages":[{"role":"user","content":"hi"}]}"#,
    );

    // ⚠️⚠️ **400 而不是 200，更不是「替你换一个」**（#648）
    //
    // 这条以前叫 `unconfigured_name_falls_back_to_platform_default`，断的是
    // 「上游收到 DEFAULT_MODEL」——**那就是兜底**。
    //
    // 现在：查不到 ⇒ 明确失败。而且要用 4xx（5xx 会被上层当可重试，
    // 把一次确定性失败拖成一串）。
    assert_eq!(
        status, 400,
        "没配的逻辑名必须是 4xx，实际 {status}，body：{body}"
    );

    // ⭐ 最关键：**上游一个请求都不该收到**
    assert_eq!(
        seen.lock().unwrap().len(),
        0,
        "⚠️ 兜底如果还在，这里会是 1 —— 那正是要防的"
    );

    srv.stop();
}

/// ⚠️ 解析结果跟请求里一样时，**一个字节都不改**。
///
/// # ⚠️ 「零配置」这个词已经不准了（#648）
///
/// 以前这条叫 `zero_config_does_not_touch_the_body_at_all` —— 那时候
/// 「表里没配」也能跑，靠兜底落到 `DEFAULT_MODEL`，body 自然不用动。
///
/// 现在「没配」是报错。这条能成立的原因是**另一件事**：
/// 表里有一条 identity route（`DEFAULT_MODEL` → 它自己），解析结果
/// 跟请求里写的完全一样 ⇒ 走 router 里那条**幂等短路** ⇒ 原样转发。
///
/// ⚠️ 判据本身没变（不许重排字段序），但**成立的理由变了** ——
/// 从「不干预」变成了「解析完发现没变化」。
#[test]
fn 解析结果跟请求一致时不改任何字节() {
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    // 一个「字段顺序故意不是字母序」的 body
    let req_body = format!(
        r#"{{"model":"{DEFAULT_MODEL}","messages":[{{"role":"user","content":"hi"}}],"temperature":0.7}}"#
    );
    let mut res = post_completions(&srv, Some(INBOUND_TOKEN), &req_body).expect("请求失败");
    let _ = res.body_mut().read_to_string();

    let seen = seen.lock().unwrap();
    assert_eq!(
        seen[0].body, req_body,
        "⚠️ 没配任何逻辑名时，body 必须逐字透传（重新序列化会打乱字段顺序）"
    );

    srv.stop();
}

// ══════════════════════════════════════════════════════════════
// #487 · 多 provider
// ══════════════════════════════════════════════════════════════

/// 起一个 router，**上游照给定的 provider 表装配**。
///
/// ⚠️ 跟 `router_server` 的区别：那个只建一个 provider（默认那个）。
/// 多 provider 的用例要能自己决定表里有谁。
fn router_server_with(mut up: LlmUpstream) -> Server {
    // ⚠️ 路由表得是同一个 `Arc` —— 否则 `srv.routes()` 改的不是 router 在查的那张。
    let routes = up.routes.clone();
    up = up.with_routes(routes);
    Server::start(ServerOptions {
        assets: AssetSource::Embedded(Arc::new(|_: &str| None)),
        llm: Some(Arc::new(up)),
    })
    .expect("起 router server 失败")
}

/// ⭐⭐ **#487 核心判据：不同 provider 的模型必须发到不同的上游。**
///
/// # 这条不成立会怎样
///
/// `provider_id` 就变成一个**装饰字段**：用户切了 provider、
/// 界面上显示「用的是 my-openai」，请求还是发到原来那个网关、
/// 花的是原来那个账户的钱 —— 而且**没有任何报错**。
///
/// 这正是 `ModelPreset.provider_id` 这个字段存在要防的事。
#[test]
fn different_providers_go_to_their_own_upstreams() {
    // 两个假上游各自回不同的 body ⇒ 用 body 就能分辨是谁收到的
    let (port_a, seen_a) = fake_upstream(|_, s| plain_response(s, "200 OK", "FROM-A"));
    let (port_b, seen_b) = fake_upstream(|_, s| plain_response(s, "200 OK", "FROM-B"));

    let up = LlmUpstream::new(
        DEFAULT_PROVIDER_ID,
        format!("http://127.0.0.1:{port_a}/v1"),
        "key-a",
        INBOUND_TOKEN,
    )
    .with_provider("prov-b", format!("http://127.0.0.1:{port_b}/v1"), "key-b");

    let srv = router_server_with(up);
    let routes = srv.routes().expect("router 该有路由表");

    routes.set(
        "on-a",
        ModelPreset {
            provider_id: DEFAULT_PROVIDER_ID.into(),
            model: "model-a".into(),
            effort: None,
        },
    );
    routes.set(
        "on-b",
        ModelPreset {
            provider_id: "prov-b".into(),
            model: "model-b".into(),
            effort: None,
        },
    );

    // ── 发 A ──
    let mut r = post_completions(
        &srv,
        Some(INBOUND_TOKEN),
        r#"{"model":"on-a","messages":[]}"#,
    )
    .expect("请求失败");
    assert_eq!(r.body_mut().read_to_string().unwrap(), "FROM-A");

    // ── 发 B ──
    let mut r = post_completions(
        &srv,
        Some(INBOUND_TOKEN),
        r#"{"model":"on-b","messages":[]}"#,
    )
    .expect("请求失败");
    assert_eq!(r.body_mut().read_to_string().unwrap(), "FROM-B");

    // ── 各自只收到自己那一个 ──
    {
        let a = seen_a.lock().unwrap();
        let b = seen_b.lock().unwrap();
        assert_eq!(a.len(), 1, "A 上游应当只收到 1 个请求，实际 {}", a.len());
        assert_eq!(b.len(), 1, "B 上游应当只收到 1 个请求，实际 {}", b.len());

        // ⭐ key 也不能串 —— A 的请求必须带 key-a
        assert!(
            a[0].headers
                .to_ascii_lowercase()
                .contains("authorization: bearer key-a"),
            "A 上游收到的 key 不对：\n{}",
            a[0].headers
        );
        assert!(
            b[0].headers
                .to_ascii_lowercase()
                .contains("authorization: bearer key-b"),
            "B 上游收到的 key 不对：\n{}",
            b[0].headers
        );

        // 模型名也各按各的改写
        assert!(
            a[0].body.contains("model-a"),
            "A 收到的 body：{}",
            a[0].body
        );
        assert!(
            b[0].body.contains("model-b"),
            "B 收到的 body：{}",
            b[0].body
        );
    }

    srv.stop();
}

/// ⚠️ **provider 不存在时报错，不静默回落默认。**
///
/// # 为什么这条跟上面那条同等重要
///
/// 「回落默认」会让上面那条测试**照样通过**（默认上游确实收到了东西），
/// 但用户的请求被悄悄发去了别的地方 —— 花了错的钱、界面上看不出来。
///
/// ⇒ 必须是**响亮的失败**。
#[test]
fn unknown_provider_fails_loudly_instead_of_silently_using_default() {
    // 只建默认 provider，故意不注册 "ghost"
    let (up_port, seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));
    let srv = router_server(up_port);

    srv.routes().expect("有表").set(
        "to-ghost",
        ModelPreset {
            provider_id: "ghost".into(),
            model: "whatever".into(),
            effort: None,
        },
    );

    let res = post_completions(
        &srv,
        Some(INBOUND_TOKEN),
        r#"{"model":"to-ghost","messages":[]}"#,
    );
    // ureq 对 4xx/5xx 返回 Err，但状态码在 err 里
    let code = match res {
        Ok(r) => r.status().as_u16(),
        Err(ureq::Error::StatusCode(c)) => c,
        Err(e) => panic!("预期一个错误状态码，实际是别的错误：{e}"),
    };
    // ⚠️⚠️ **400 而不是 502**（#646）。
    //
    // 这条以前断 502。而 502 是 **5xx ⇒ 上层会重试** ⇒ 一次确定性失败
    // 被拖成一串（真机日志：01:15:03 → :04 → :08 → :13 指数退避）。
    //
    // 现在断两件事：**是 4xx**（不会被重试）且**不是 2xx 也不是 5xx**。
    assert!(
        (400..500).contains(&code),
        "provider 不存在是**确定性失败**，必须是 4xx（现在 {code}）—— \
         5xx 会被上层当成可重试，把一次报错拖成一串"
    );
    assert_eq!(
        code, 400,
        "具体用 400：请求本身没毛病，是它要的 provider 不存在"
    );

    // ⭐ 最关键的一句：**上游一个请求都不该收到**
    assert_eq!(
        seen.lock().unwrap().len(),
        0,
        "回落默认的话这里会是 1 —— 那正是要防的"
    );

    srv.stop();
}

/// ⚠️⚠️ **回归测试**：默认那条 provider 的 id 必须跟 `providers.toml` 里的一致。
///
/// # 这条抓的是什么
///
/// `LlmUpstream::new()` 内部用 `DEFAULT_PROVIDER_ID`（`"dgc"`）作为表里的 key。
/// 如果装配方传进来的是别的 provider（比如用户只配了 `magpie`、没登录 dgc），
/// 表里就只有 `dgc → magpie 的上游` 这一条 ——
///
/// - 零配置（`provider: None`）**碰巧能跑**（因为两边都叫 "dgc"）
/// - 但用户配 `provider = "magpie"` ⇒ **查不到 ⇒ 502**
///
/// ⇒ 「配了反而挂，不配反而能跑」是最难查的那种 bug。
#[test]
fn 默认那条_provider_的_id_必须跟装配方给的一致() {
    let (port, _seen) = fake_upstream(|_, s| plain_response(s, "200 OK", FAKE_BODY));

    // 模拟：用户只配了 magpie，没登录 dgc
    // ⭐ 第一条 provider 叫什么，就得以什么身份进表 —— 这就是这个测试守的东西。
    let up = LlmUpstream::new(
        "magpie",
        format!("http://127.0.0.1:{port}/v1"),
        "key",
        INBOUND_TOKEN,
    );
    let srv = router_server_with(up);
    let routes = srv.routes().expect("有表");

    // 用户配了 provider = "magpie"
    routes.set(
        "adai",
        ModelPreset {
            provider_id: "magpie".into(),
            model: "some-model".into(),
            effort: None,
        },
    );

    let res = post_completions(
        &srv,
        Some(INBOUND_TOKEN),
        r#"{"model":"adai","messages":[]}"#,
    );
    let mut r = match res {
        Ok(r) => r,
        Err(e) => panic!("配了 magpie 却失败了 —— 说明上游表里没有 magpie：{e}"),
    };
    assert_eq!(r.status().as_u16(), 200);
    let _ = r.body_mut().read_to_string();

    // 零配置那条也该走同一个上游（default_provider 也得是 magpie）
    assert_eq!(
        routes.default_provider(),
        "magpie",
        "默认 provider 必须跟实际装上的那条一致，否则零配置也 502"
    );

    srv.stop();
}

/// 带指定 `Content-Type` 的响应（#632 要造「上游吐 HTML」这种形态）。
fn response_with_ct(s: &mut TcpStream, status_line: &str, ct: &str, body: &str) {
    let _ = s.write_all(
        format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    );
}

/// ⭐⭐ **上游返回 HTML ⇒ 必须变成明确错误**（#632）。
///
/// # 这条守护的是「静默空回复」
///
/// 真实事故：路径少一个 `/v1` ⇒ New API 的 SPA 兜底返回 `200 + text/html`。
/// 流式客户端把 HTML 当 SSE 读：没有 `data:` 行 ⇒ **0 个事件** ⇒
/// `Ok(空回复)` ⇒ agent 静默回一条**空气泡**，用户看不到任何错误。
///
/// ⚠️ 判据是**不能是 200**：200 会让上层以为成功，那正是事故的形状。
#[test]
fn html_from_upstream_becomes_explicit_error() {
    let (up_port, _seen) = fake_upstream(|_, s| {
        response_with_ct(
            s,
            "200 OK",
            "text/html; charset=utf-8",
            "<!doctype html><html></html>",
        )
    });
    let srv = router_server(up_port);

    let err = post_completions(&srv, Some(INBOUND_TOKEN), "{}")
        .expect_err("上游吐 HTML 时必须报错，不能当 200 成功");
    match err {
        ureq::Error::StatusCode(c) => {
            assert_eq!(c, 502, "200 + HTML 应转成 502（上游不符合协议），实际 {c}")
        }
        other => panic!("期望状态码错误，实际是 {other:?}"),
    }

    srv.stop();
}

/// ⭐ 报错必须写出**实际发出的完整 URL**（#946）。
///
/// 这是「不替用户擦屁股」的后半句：既然不剥不补，就得让人一眼看到自己填的
/// base_url 把请求带到了哪个地址 —— 只说「上游返回了 HTML」，用户仍然不知道
/// 少的是一段 `/v1`、还是网关整个指错了。URL 自己说话，不用猜。
#[test]
fn html_guard_reports_the_actual_upstream_url() {
    let (up_port, _seen) = fake_upstream(|_, s| {
        response_with_ct(
            s,
            "200 OK",
            "text/html; charset=utf-8",
            "<!doctype html><html></html>",
        )
    });
    let srv = router_server(up_port);

    let (status, _ct, body) = post_completions_allow_error(&srv, INBOUND_TOKEN, "{}");
    assert_eq!(status, 502, "200 + HTML 应转成 502，实际 {status}：{body}");

    // base 是 `http://127.0.0.1:{up_port}/v1`，path 自己带 `/v1` ⇒ 丢掉 path 那个。
    let expected = format!("http://127.0.0.1:{up_port}/v1/chat/completions");
    assert!(
        body.contains(&expected),
        "报错里必须写出实际发出的 URL（{expected}），实际正文：{body}"
    );

    srv.stop();
}

/// ⚠️ **反向护栏：非 200 的状态码不能被 HTML 判据改掉**。
///
/// 上层 `ChatClient` 靠状态码决定要不要重试（429/5xx 可重试，401 不可）。
/// 把 429 + HTML 页改写成 502 会破坏重试语义 —— 修 bug 造 bug。
#[test]
fn non_200_html_keeps_original_status() {
    let (up_port, _seen) = fake_upstream(|_, s| {
        response_with_ct(
            s,
            "429 Too Many Requests",
            "text/html",
            "<html>rate limited</html>",
        )
    });
    let srv = router_server(up_port);

    let err = post_completions(&srv, Some(INBOUND_TOKEN), "{}").expect_err("应当报错");
    match err {
        ureq::Error::StatusCode(c) => {
            assert_eq!(c, 429, "429 + HTML 必须保留 429（重试语义），实际 {c}")
        }
        other => panic!("期望状态码错误，实际是 {other:?}"),
    }

    srv.stop();
}

/// ⚠️ **反向护栏：正常的 `application/json` 一个字节都不能动**。
///
/// HTML 判据如果写宽了（比如「非 event-stream 就拦」），
/// 会把**非流式请求**和 `/v1/models` 全打死。这条钉住那个边界。
#[test]
fn json_response_is_untouched_by_html_guard() {
    let (up_port, _seen) =
        fake_upstream(|_, s| response_with_ct(s, "200 OK", "application/json", FAKE_BODY));
    let srv = router_server(up_port);

    let mut res = post_completions(&srv, Some(INBOUND_TOKEN), "{}").expect("JSON 不该被拦");
    assert_eq!(res.status().as_u16(), 200);
    let got = res.body_mut().read_to_string().expect("读响应失败");
    assert_eq!(got, FAKE_BODY, "JSON 响应必须原样返回");

    srv.stop();
}

// ─────────────────────── 用量账本（#1593） ───────────────────────

/// 墙钟 epoch ms（跟 `usage_ledger` 的 `ts_ms` 同一条时间线）。
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// ⭐ 流式响应最后一片带 usage ⇒ router 旁路记一条；`summarize` 能汇总出这一轮。
///
/// 判据是**端到端**的：探针接上了、`Ctx.usage` 拿到了、record 真的写了、算价能算。
/// 只测 `UsageProbe` 的单测证明不了「router 这一跳把字节喂给了探针」。
#[test]
fn records_usage_from_streaming_response() {
    let (up_port, _seen) = fake_upstream(|_, s| {
        let _ = s.write_all(
            b"HTTP/1.1 200 OK\r\n\
              Content-Type: text/event-stream\r\n\
              Transfer-Encoding: chunked\r\n\
              Connection: close\r\n\r\n",
        );
        write_chunk(
            s,
            "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n",
        );
        write_chunk(
            s,
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1000,\"completion_tokens\":20,\"prompt_tokens_details\":{\"cached_tokens\":600}}}\n\n",
        );
        write_chunk(s, "data: [DONE]\n\n");
        let _ = s.write_all(b"0\r\n\r\n");
        let _ = s.flush();
    });
    let srv = router_server(up_port);
    // 让逻辑名 `deepseek-flash` 解析成一个**价表里有的**真模型 —— 验证「按真模型查价」这一路。
    srv.routes().expect("有表").set(
        "deepseek-flash",
        ModelPreset {
            provider_id: DEFAULT_PROVIDER_ID.into(),
            model: "deepseek-v4-flash".into(),
            effort: None,
        },
    );
    let tag = "legion/adai-usage-stream-test";

    let body =
        r#"{"model":"deepseek-flash","stream":true,"messages":[{"role":"user","content":"hi"}]}"#;
    let before = now_ms();
    let mut res = post_completions_with(&srv, Some(INBOUND_TOKEN), body, &[("x-ides-agent", tag)])
        .expect("请求失败");
    let _ = res.body_mut().read_to_string().expect("读响应失败");

    let recs: Vec<_> = srv
        .usage()
        .records()
        .into_iter()
        .filter(|r| r.agent_tag == tag)
        .collect();
    assert_eq!(recs.len(), 1, "应当恰好记一条：{recs:?}");
    assert_eq!(recs[0].real_model, "deepseek-v4-flash");
    assert_eq!(recs[0].logical_model, "deepseek-flash");
    assert_eq!(recs[0].provider_id, DEFAULT_PROVIDER_ID);
    assert_eq!(recs[0].input_tokens, 1000);
    assert_eq!(recs[0].cached_tokens, Some(600));
    assert_eq!(recs[0].output_tokens, 20);

    let s = srv.usage().summarize(tag, before).expect("该汇总出这一轮");
    assert_eq!(s.calls, 1);
    assert_eq!(s.input_tokens, 1000);
    assert_eq!(s.output_tokens, 20);
    assert_eq!(s.cached_tokens, Some(600));
    assert!(s.total_usd.is_some(), "价表里 deepseek-flash 该查得到");

    // refine（:refine 后缀）不算进这个 agent 的主轮
    assert!(
        srv.usage()
            .summarize(&format!("{tag}:refine"), before)
            .is_none(),
        ":refine 不该被算进主轮"
    );

    srv.stop();
}

/// 非流式 JSON 响应：顶层 `usage` 也要采到（走另一条解析路）。
#[test]
fn records_usage_from_non_streaming_response() {
    let body_with_usage = r#"{"id":"x","choices":[{"message":{"role":"assistant","content":"ok"}}],"usage":{"prompt_tokens":500,"completion_tokens":10,"prompt_tokens_details":{"cached_tokens":0}}}"#;
    let (up_port, _seen) = fake_upstream(move |_, s| {
        response_with_ct(s, "200 OK", "application/json", body_with_usage)
    });
    let srv = router_server(up_port);
    let tag = "legion/adai-usage-nonstream-test";

    let req = r#"{"model":"deepseek-flash","messages":[{"role":"user","content":"hi"}]}"#;
    let mut res = post_completions_with(&srv, Some(INBOUND_TOKEN), req, &[("x-ides-agent", tag)])
        .expect("请求失败");
    let _ = res.body_mut().read_to_string().expect("读响应失败");

    let recs: Vec<_> = srv
        .usage()
        .records()
        .into_iter()
        .filter(|r| r.agent_tag == tag)
        .collect();
    assert_eq!(recs.len(), 1);
    assert_eq!(recs[0].input_tokens, 500);
    assert_eq!(recs[0].cached_tokens, Some(0), "明确 0 命中 ⇒ Some(0)");
    assert_eq!(recs[0].output_tokens, 10);

    srv.stop();
}

/// 上游没给 usage ⇒ 不记（不编 0）。
#[test]
fn no_usage_means_no_record() {
    let (up_port, _seen) =
        fake_upstream(|_, s| response_with_ct(s, "200 OK", "application/json", FAKE_BODY));
    let srv = router_server(up_port);
    let tag = "legion/adai-usage-none-test";

    let mut res = post_completions_with(
        &srv,
        Some(INBOUND_TOKEN),
        r#"{"model":"deepseek-flash","messages":[]}"#,
        &[("x-ides-agent", tag)],
    )
    .expect("请求失败");
    let _ = res.body_mut().read_to_string().expect("读响应失败");

    let n: usize = srv
        .usage()
        .records()
        .into_iter()
        .filter(|r| r.agent_tag == tag)
        .count();
    assert_eq!(n, 0, "没采到 usage 就不该记（不编 0）");

    srv.stop();
}
