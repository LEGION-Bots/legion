//! CDP 的 WebSocket 客户端 —— agent 驱动浏览器的「发命令」这半边。
//!
//! # 为什么是同步 tungstenite
//!
//! 见 [`super`] 模块顶部：core 的契约纯同步、故意不引 tokio。
//! `legion_show` 已经证明「起浏览器」是同步的（`document::show`），
//! CDP 命令同样是「发一条、等一条」的请求-响应，同步 API 足够；
//! ides 侧要走异步，包一层 `spawn_blocking` 即可（跟 `document::show` 同款）。
//!
//! # CDP 消息的两类（⚠️ 必须分清楚）
//!
//! | 形状 | 是什么 | 处理 |
//! |---|---|---|
//! | `{id, result}` / `{id, error}` | 对**某条命令**的响应 | 配对后返回 |
//! | `{method, params}`（**没有 id**） | 浏览器主动推的**事件** | 跳过 |
//!
//! 同一个连接里两类混着来，所以 [`CdpClient::call`] 要**循环读**，
//! 跳过事件和别的 id 的响应，直到读到匹配自己 id 的那条。

use std::net::TcpStream;
use std::time::Duration;

use tungstenite::{client, Message, WebSocket};

use super::{BrowserError, BrowserResult};

/// CDP 读超时（页面卡死时不能永远阻塞）。
const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// 连到**一个** target（一个 page / worker）的 CDP 客户端。
///
/// ⚠️ 一次连一个 target。多 target 各连各的（`CdpTarget.web_socket_debugger_url`
/// 每个 target 都不一样）。
pub struct CdpClient {
    socket: WebSocket<TcpStream>,
    next_id: u64,
}

impl CdpClient {
    /// 连到 `webSocketDebuggerUrl`（形如 `ws://127.0.0.1:9333/devtools/page/<id>`）。
    pub fn connect(ws_url: &str) -> BrowserResult<Self> {
        // ⭐ 手动建 TcpStream，才能在握手前设读超时 —— tungstenite 的
        //    `connect()` 自己建 stream，我们拿不到中间态去 `set_read_timeout`。
        let addr = host_port(ws_url)?;
        let stream = TcpStream::connect(addr)
            .map_err(|e| BrowserError::Cdp(format!("CDP 连不上 {addr}：{e}")))?;
        // 读超时：CDP 偶尔不回（页面卡死 / 命令错了），不能永远阻塞。
        stream
            .set_read_timeout(Some(READ_TIMEOUT))
            .map_err(|e| BrowserError::Cdp(format!("设 CDP 读超时失败：{e}")))?;

        let (socket, _resp) = client(ws_url, stream)
            .map_err(|e| BrowserError::Cdp(format!("CDP 握手失败 {ws_url}：{e}")))?;
        Ok(Self { socket, next_id: 1 })
    }

    /// 发一条命令，等它的响应，返回 `result`。
    ///
    /// ⚠️ 只认「id 匹配」的那条；事件（没 id）和别的 id 的响应一路跳过。
    /// ⚠️ CDP 的 `error` 字段会如实报出来，不吞。
    pub fn call(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> BrowserResult<serde_json::Value> {
        let id = self.next_id;
        self.next_id += 1;

        let req = serde_json::json!({ "id": id, "method": method, "params": params });
        self.socket
            .send(Message::Text(req.to_string().into()))
            .map_err(|e| BrowserError::Cdp(format!("CDP 发 {method} 失败：{e}")))?;

        loop {
            let msg = self.socket.read().map_err(|e| {
                BrowserError::Cdp(format!("CDP 等 {method}（id={id}）响应超时/断连：{e}"))
            })?;
            let text = msg
                .to_text()
                .map_err(|e| BrowserError::Cdp(format!("CDP 回的不是文本（{method}）：{e}")))?;
            let v: serde_json::Value = serde_json::from_str(text)
                .map_err(|e| BrowserError::Cdp(format!("CDP 回了坏 JSON（{method}）：{e}")))?;

            // 不是给我们的（事件 / 别的命令的响应）⇒ 继续等
            if v.get("id").and_then(|i| i.as_u64()) != Some(id) {
                continue;
            }

            // ⭐ CDP 错误：{id, error: {code, message}} —— 如实报，不吞
            if let Some(err) = v.get("error") {
                return Err(BrowserError::Cdp(format!("{method} 报错：{err}")));
            }
            return Ok(v.get("result").cloned().unwrap_or(serde_json::Value::Null));
        }
    }
}

/// `ws://127.0.0.1:9333/devtools/page/xxx` → `127.0.0.1:9333`。
///
/// ⚠️ CDP 的本地端点一定是 IPv4 的 `127.0.0.1`，不会有 IPv6 的 `[::1]:port`，
///    所以「截到第一个 `/`」这个简单解析在这里是够的。
fn host_port(ws_url: &str) -> BrowserResult<&str> {
    let rest = ws_url
        .strip_prefix("ws://")
        .ok_or_else(|| BrowserError::Cdp(format!("不是 ws:// 开头：{ws_url}")))?;
    let end = rest.find('/').unwrap_or(rest.len());
    Ok(&rest[..end])
}

/// 把 CDP `Page.captureScreenshot` 返回的 base64 PNG 写成文件。
///
/// # 为什么放 core 而不是 ides
///
/// base64 解码需要依赖，而这个依赖已经在 core（`vision.rs` 用了）。
/// 「截图 → 文件」是浏览器能力的一部分，ides 只管**决定存哪**、然后调这个。
///
/// 返回写了多少字节。
pub fn save_screenshot_png(base64_data: &str, path: &std::path::Path) -> BrowserResult<u64> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64_data.trim())
        .map_err(|e| BrowserError::Cdp(format!("截图 base64 解码失败：{e}")))?;
    std::fs::write(path, &bytes)
        .map_err(|e| BrowserError::Cdp(format!("截图写文件失败 {}：{e}", path.display())))?;
    Ok(bytes.len() as u64)
}
