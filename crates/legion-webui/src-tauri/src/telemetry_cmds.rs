//! ⭐ dgc 遥测三端点的**壳侧出口**（issue #1557 —— #1292 ③ / #1228 / #1234 共用）。
//!
//! | 端点 | 路径 | 谁发 |
//! |---|---|---|
//! | 埋点（含心跳） | `POST /api/v0/events`（数组） | 前端 `telemetry/index.ts` 的 transport |
//! | 报错 | `POST /api/v0/errors` | 前端全局钩子 + Rust `panic` hook |
//! | 用户反馈 | `POST /api/v0/feedback` | 设置页「反馈」表单（#1234） |
//!
//! ## ⚠️ 为什么在 Rust 发，不在前端 `fetch`
//!
//! dgc 的 `/api/v0/*` 有 **CORS 白名单**。2026-12-15 实测（`OPTIONS` 预检）：
//!
//! ```text
//! Origin: http://tauri.localhost        → 400 {"detail":"Disallowed CORS origin"}   ← Windows 生产的 origin
//! Origin: tauri://localhost             → 200  access-control-allow-origin: tauri://localhost
//! Origin: http://localhost:1420         → 200  （dev）
//! Origin: https://www.digitego.cn       → 200
//! ```
//!
//! **Windows 生产**的 webview origin 是 `http://tauri.localhost`
//! （`crates/legion-webui/src-tauri/src/main.rs` 那处注释 + `docs/telemetry.md` L505）——
//! 不在白名单里 ⇒ 前端直接 `fetch` 会被 WebView2 拦掉。
//! 而埋点是「可丢」的（失败静默）⇒ **它会安静地 0 条，没人发现**。
//!
//! 再加上 Rust 的 `panic` 出口（`logging_bridge.rs` 的 `set_hook`）**也只能从 Rust 发**。
//! ⇒ 三个端点共用一个壳侧出口：前端走 IPC `telemetryPost`，Rust 内部直接调 [`post`]。
//!
//! ## 鉴权：App-Key 是**标识不是密钥**
//!
//! ten 在 #1557 明说：它随客户端分发、可被提取，**写进客户端没毛病**；
//! 防滥用靠限流（`events` / `errors` 120 次/分/IP，`feedback` 30 次/小时/IP）。
//! 所以这里写死常量不是「硬编码密钥」。
//!
//! ## 错误语义
//!
//! - **2xx / 4xx / 5xx 都走 `Ok(TelemetryReply)`**（状态码 + 正文原样交回）——
//!   「4xx 别重投、5xx 才重投」那条分流要由**调用方**判（它知道自己发的是哪类数据）。
//!   把 4xx 变成 `Err` 会把「数据错」和「网络断了」糊成同一件事（同 `dgc_account.rs` 的判据）。
//! - **只有发不出去（DNS / 连接 / 超时）才是 `Err`**。
//!
//! ## 超时
//!
//! 10 秒（`docs/telemetry.md` §4.2 给 `/api/v0/events` 定的值）。
//! 这参数是**埋点专用**的——别顺手让别的调用方共用（登录 / datapro 各有各的超时，见
//! `DgcRequest::timeout` 的注释）。

use serde::Serialize;

/// dgc 生产 Base —— ten 在 #1557 建议统一带 `www.`（不带也通，同一个 server 块）。
pub const BASE_URL: &str = "https://www.digitego.cn";

/// `legion-desktop` 的 App-Key（**标识不是密钥**，见文件头）。
pub const APP_KEY: &str = "A-SH-c417d1822a215ab63337c371acdfd489";

/// 一次上报的超时（10 秒）。
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// 响应体的读取上限 —— 我们只关心 `{"accepted":N,"skipped":M}` 这种小 JSON。
/// 真超了说明契约漂了，截断比把整页读进内存好。
const MAX_REPLY_BYTES: u64 = 64 * 1024;

/// 三个端点里**允许**用的那三个（前端传字符串，这里收口验）。
const ENDPOINTS: [&str; 3] = ["events", "errors", "feedback"];

/// 一次上报的回执：**状态码 + 正文**（不做任何判断，判断归调用方）。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TelemetryReply {
    /// HTTP 状态码（`200` / `400` / `401` / `429` / `5xx` …）
    pub status: u16,
    /// 响应正文（文本，已截到 [`MAX_REPLY_BYTES`]）
    pub body: String,
}

/// 端点名 → 完整 URL。名字不在白名单里 ⇒ `Err`（**不拼任意路径**）。
fn endpoint_url(base: &str, endpoint: &str) -> Result<String, String> {
    if !ENDPOINTS.contains(&endpoint) {
        return Err(format!(
            "未知的遥测端点 `{endpoint}`（只能是 {} 之一）",
            ENDPOINTS.join(" / ")
        ));
    }
    Ok(format!("{base}/api/v0/{endpoint}"))
}

/// ⭐ **发一条** —— 同步阻塞（调用方负责挪到线程池 / 后台线程）。
///
/// `base` 单独一个参数是为了**测试能指到本机回环**（不起真网络也能断言
/// 「App-Key 头带了没、body 原样到了没」）。生产调用点只传 [`BASE_URL`]。
pub fn post_to(
    base: &str,
    endpoint: &str,
    body: &serde_json::Value,
) -> Result<TelemetryReply, String> {
    let url = endpoint_url(base, endpoint)?;

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .user_agent(legion_core::USER_AGENT)
        // ⚠️ 4xx/5xx **不当作错误** —— 状态码 + 正文都要拿得到，分流交给调用方
        //    （同 `legion_ides::dgc_account::UreqTransport` 的那段注释）。
        .http_status_as_error(false)
        .build()
        .into();

    let payload = serde_json::to_string(body).map_err(|e| format!("遥测 body 序列化失败：{e}"))?;

    let mut resp = agent
        .post(&url)
        .header("Content-Type", "application/json")
        .header("App-Key", APP_KEY)
        .send(payload.as_str())
        // 到这儿 = 网络层没发出去（DNS / 连接 / 超时）——**不是**服务端说不行
        .map_err(|e| format!("遥测上报发不出去（网络）：{e}"))?;

    let status = resp.status().as_u16();

    // ⚠️ 读**字节**再 lossy：错误响应偶尔不是 UTF-8，`read_to_string` 会把它变成
    //    「网络失败」那种更难查的现象。
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_REPLY_BYTES)
        .read_to_vec()
        .map_err(|e| format!("遥测回执读取失败：{e}"))?;
    let body = String::from_utf8_lossy(&bytes).into_owned();

    Ok(TelemetryReply { status, body })
}

/// 生产入口（Base 写死 [`BASE_URL`]）。
pub fn post(endpoint: &str, body: &serde_json::Value) -> Result<TelemetryReply, String> {
    post_to(BASE_URL, endpoint, body)
}

/// ⭐ **IPC 命令**（前端 `contract.ts::telemetryPost`）。
///
/// 参数：`endpoint`（`events` / `errors` / `feedback`）+ `body`（已按 #1557 的契约拼好的 JSON）。
///
/// ⚠️ **异步 + `spawn_blocking`**：`ureq` 是阻塞客户端，直接在命令线程里跑会把
///    主线程卡住最多 10 秒（Tauri 的同步命令跑在主线程上）。
#[tauri::command]
pub async fn telemetry_post(
    endpoint: String,
    body: serde_json::Value,
) -> Result<TelemetryReply, String> {
    // 先校验端点再进线程池 —— 无效值不该占一个 blocking 线程
    endpoint_url(BASE_URL, &endpoint)?;

    match tauri::async_runtime::spawn_blocking(move || post(&endpoint, &body)).await {
        Ok(r) => r,
        Err(e) => Err(format!("遥测上报内部线程异常：{e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn endpoint_url_maps_the_three_known_names() {
        for name in ["events", "errors", "feedback"] {
            assert_eq!(
                endpoint_url("https://www.digitego.cn", name).unwrap(),
                format!("https://www.digitego.cn/api/v0/{name}")
            );
        }
    }

    #[test]
    fn endpoint_url_rejects_anything_else() {
        // 不拼任意路径 —— 传 `../../v1/auth/login` 也不行
        for bad in ["", "event", "../v1/audit/events", "EVENTS", "events/"] {
            assert!(
                endpoint_url("https://www.digitego.cn", bad).is_err(),
                "应拒绝 `{bad}`"
            );
        }
    }

    /// 起一个只收一次请求的本机 HTTP 服务器，把收到的请求原文回给测试线程。
    fn one_shot_server(body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定回环端口");
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // 读到 \r\n\r\n 之后再按 Content-Length 把 body 读全
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            loop {
                let n = stream.read(&mut tmp).unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                let text = String::from_utf8_lossy(&buf).into_owned();
                if let Some(pos) = text.find("\r\n\r\n") {
                    let head = &text[..pos];
                    let len: usize = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-length") {
                                v.trim().parse().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    if buf.len() >= pos + 4 + len {
                        break;
                    }
                }
            }
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(reply.as_bytes()).unwrap();
            stream.flush().unwrap();
            String::from_utf8_lossy(&buf).into_owned()
        });
        (format!("http://127.0.0.1:{}", addr.port()), handle)
    }

    /// ⭐ 判据落在**服务端收到的字节**上：App-Key 头在、body 原样到了。
    #[test]
    fn post_sends_app_key_header_and_body_verbatim() {
        let (base, server) = one_shot_server(r#"{"accepted":1,"skipped":0}"#);

        let body = serde_json::json!([{ "eventName": "app_started" }]);
        let reply = post_to(&base, "events", &body).expect("应当成功");

        assert_eq!(reply.status, 200);
        assert_eq!(reply.body, r#"{"accepted":1,"skipped":0}"#);

        let got = server.join().unwrap();
        let lower = got.to_ascii_lowercase();
        assert!(
            lower.contains("app-key: a-sh-c417d1822a215ab63337c371acdfd489"),
            "缺 App-Key 头：\n{got}"
        );
        assert!(
            lower.contains("content-type: application/json"),
            "缺 Content-Type：\n{got}"
        );
        assert!(got.contains("POST /api/v0/events "), "路径不对：\n{got}");
        assert!(
            got.ends_with(r#"[{"eventName":"app_started"}]"#),
            "body 不是原样：\n{got}"
        );
    }

    /// 4xx / 5xx **不当 Err** —— 状态码和正文都要交回调用方。
    #[test]
    fn non_2xx_comes_back_as_ok_reply_with_status() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut tmp = [0u8; 2048];
            let _ = stream.read(&mut tmp);
            let body = r#"{"detail":"缺少 App-Key 请求头"}"#;
            let reply = format!(
                "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(reply.as_bytes()).unwrap();
            let _ = stream.flush();
        });

        let base = format!("http://127.0.0.1:{}", addr.port());
        let reply = post_to(&base, "errors", &serde_json::json!({})).expect("4xx 应当走 Ok");
        assert_eq!(reply.status, 401);
        assert!(
            reply.body.contains("缺少 App-Key 请求头"),
            "正文丢了：{}",
            reply.body
        );
        server.join().unwrap();
    }
}
