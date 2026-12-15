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

// ───────────────────────── 报错上报（#1557 → #1228） ─────────────────────────

/// 前端报上来的 `install_id`（`props.install_id`）—— 供 **Rust panic 上报**带上。
///
/// 前端是它的单一事实源（localStorage）；Rust 只拿一份拷贝 —— 不自己再生成一个。
static INSTALL_ID: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// 前端启动后把 install_id 同步过来（`telemetry/index.ts` 在 `setupTelemetry` 里调一次）。
///
/// 为什么需要它：Rust panic 的报错没法读 localStorage，而 `install_id` 是
/// 「哪台机器在崩」的唯一锚点。
#[tauri::command]
pub fn telemetry_set_install_id(install_id: String) {
    if let Ok(mut g) = INSTALL_ID.lock() {
        *g = Some(install_id);
    }
}

fn install_id_snapshot() -> Option<String> {
    INSTALL_ID.lock().ok().and_then(|g| g.clone())
}

/// panic 的分类串：`panic at <文件名>:<行>`。
///
/// ## ⚠️ 红线：**只取文件名**，目录一律不带
///
/// 源码目录里可能带着用户名 / 家目录（依赖的 panic 会给出
/// `~/.cargo/registry/src/.../serde-1.0/src/de.rs` 这种路径）⇒ 只留最后一段。
/// panic **原文**永远不进上报（`docs/telemetry.md` §2）—— 它只在本地 crash 日志里。
pub fn panic_site(file: Option<&str>, line: Option<u32>) -> String {
    let base = file
        .and_then(|f| std::path::Path::new(f).file_name())
        .and_then(|n| n.to_str());
    match (base, line) {
        (Some(f), Some(l)) => format!("panic at {f}:{l}"),
        (Some(f), None) => format!("panic at {f}"),
        _ => "panic".to_string(),
    }
}

/// 拼一条 `/api/v0/errors` 的 body（纯函数，可测）。
///
/// 字段形状照 #1557 §2：`severity: "fatal"`（panic 用 fatal）、`errorType: "panic"`。
pub fn panic_payload(
    session: &str,
    site: &str,
    thread: &str,
    install_id: Option<&str>,
) -> serde_json::Value {
    let mut props = serde_json::Map::new();
    props.insert("where".into(), serde_json::json!("rust"));
    props.insert("thread".into(), serde_json::json!(thread));
    // ⚠️ 没有就**不写这个键**（不写 null）：null 和「未知」在分析时含义不同
    if let Some(id) = install_id {
        props.insert("install_id".into(), serde_json::json!(id));
    }

    serde_json::json!({
        "timestamp": legion_core::logging::now_iso8601(),
        "sessionId": session,
        "severity": "fatal",
        "errorType": "panic",
        "message": site,
        "systemProps": {
            "osName": std::env::consts::OS,
            "appVersion": env!("CARGO_PKG_VERSION"),
            "isDebug": cfg!(dev),
        },
        "props": serde_json::Value::Object(props),
    })
}

/// ⭐ **从 Rust panic hook 报一条**（`logging_bridge::install_panic_hook` 调）。
///
/// ## ⚠️ 为什么另起线程、且 `Builder::spawn` 的 `Result` 丢掉
///
/// - 这是在 **panic hook 里** —— 绝不能阻塞 panic 线程（最多 10 秒的 HTTP），
///   更不能**再 panic**（`std::thread::spawn` 失败时是 panic ⇒ 双重 panic = abort）。
///   `Builder::spawn` 返回 `Result`，发不出去就丢 —— 本地 crash 日志才是权威。
/// - `panic = "unwind"`（workspace 的 `[profile.release]`）⇒ 进程通常还活着，
///   这个线程有时间把 10 秒的超时跑完。
pub fn report_panic(session: &str, file: Option<&str>, line: Option<u32>, thread: &str) {
    let site = panic_site(file, line);
    let payload = panic_payload(session, &site, thread, install_id_snapshot().as_deref());
    let _ = std::thread::Builder::new()
        .name("telemetry-panic".into())
        .spawn(move || {
            let _ = post("errors", &payload);
        });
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
    ///
    /// ## ⚠️ 必须把请求体读全再回
    ///
    /// 不读全就回（然后 drop 连接）的话，ureq 还在写 body 时会撞上
    /// `os error 10054`（远程主机强迫关闭连接）—— **测试自身 flaky**（
    /// 2026-12-15 在本机真的挂过一次）。判据是「服务端收到的字节」，
    /// 那就得让它把字节收完。
    fn one_shot_server(
        status_line: &'static str,
        body: &'static str,
    ) -> (String, std::thread::JoinHandle<String>) {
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
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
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
        let (base, server) = one_shot_server("200 OK", r#"{"accepted":1,"skipped":0}"#);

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
        let (base, server) =
            one_shot_server("401 Unauthorized", r#"{"detail":"缺少 App-Key 请求头"}"#);

        let reply = post_to(&base, "errors", &serde_json::json!({})).expect("4xx 应当走 Ok");
        assert_eq!(reply.status, 401);
        assert!(
            reply.body.contains("缺少 App-Key 请求头"),
            "正文丢了：{}",
            reply.body
        );
        server.join().unwrap();
    }

    /// 红线：panic 的定位串**只留文件名**，目录（可能带用户名 / 家目录）不带。
    #[test]
    fn panic_site_keeps_only_the_basename() {
        assert_eq!(
            panic_site(
                Some("crates/legion-webui/src-tauri/src/main.rs"),
                Some(1234)
            ),
            "panic at main.rs:1234"
        );
        // 依赖的 panic 路径会带家目录 / 用户名（~/.cargo/registry/...）—— 同样只留文件名
        assert_eq!(
            panic_site(
                Some("/Users/kalul/.cargo/registry/src/index.crates.io-xxx/serde-1.0/src/de.rs"),
                Some(42)
            ),
            "panic at de.rs:42"
        );
        // Windows 的路径分隔符是反斜杠 ⇒ `Path::file_name` 按**本机平台**分。
        // ⚠️ 用 `cfg` 钉住：这一条只在 Windows 上成立（反斜杠在 Unix 上不是分隔符）。
        #[cfg(windows)]
        assert_eq!(
            panic_site(Some("C:\\Users\\kalul\\x\\main.rs"), Some(7)),
            "panic at main.rs:7"
        );
        assert_eq!(panic_site(None, None), "panic");
        assert_eq!(panic_site(Some("main.rs"), None), "panic at main.rs");
    }

    /// 上报的 body 字段齐（#1557 §2）+ 没有 install_id 时就不写那个键。
    #[test]
    fn panic_payload_shape() {
        let v = panic_payload("pid-1", "panic at main.rs:7", "main", Some("inst-abc"));
        assert_eq!(v["severity"], serde_json::json!("fatal"));
        assert_eq!(v["errorType"], serde_json::json!("panic"));
        assert_eq!(v["message"], serde_json::json!("panic at main.rs:7"));
        assert_eq!(v["props"]["where"], serde_json::json!("rust"));
        assert_eq!(v["props"]["install_id"], serde_json::json!("inst-abc"));
        assert!(v["timestamp"].as_str().unwrap().ends_with('Z'));
        assert_eq!(v["systemProps"]["appVersion"], env!("CARGO_PKG_VERSION"));

        // 没同步过 install_id ⇒ 这个键**不存在**（不是 null）
        let w = panic_payload("pid-1", "panic", "main", None);
        assert!(w["props"].get("install_id").is_none());
    }
}
