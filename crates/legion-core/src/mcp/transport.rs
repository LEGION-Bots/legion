//! **传输层** —— 怎么跟一个 MCP server 说话（stdio / HTTP）。
//!
//! ## ⭐ 为什么它在 Rust（2026-10-16 实测定的）
//!
//! | 传输 | 前端（webview）能做到吗 |
//! |---|---|
//! | **HTTP** | ✅ 能（跨源实测过） |
//! | **stdio** | ❌ **物理不可能** —— 管道 fd 属于 **spawn 它的进程**，webview 是独立进程，够不到 |
//!
//! ⇒ **Rust 是超集**（两种都能），前端只能做一半。
//! ⇒ 传输层放这儿，**前端那一跳就变成纯渲染链路**（不再是 MCP 通信的一环）。
//!
//! ## 两种传输的形状差异（写代码时要记住）
//!
//! | | stdio | HTTP |
//! |---|---|---|
//! | 怎么发 | 一行 JSON 写进管道 | POST |
//! | 怎么收 | **读一行**（但 server 会主动推别的消息 ⚠️） | **响可能是 SSE**（`text/event-stream`） |
//! | 会话 | 进程就是会话 | **响应头给 `mcp-session-id`**，后续要带上 |
//! | 通知 | 发一行，没响应 | POST 回 `202`（没 body） |
//!
//! ⚠️ 上面两条"坑"都是实测撞出来的（见 `examples/mcp_*_probe.rs`），不是照文档猜的。

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

use crate::domain::mcp::{McpError, McpTransport};

/// 一条连上 server 的通道。
///
/// ⚠️ 它只做「**发一条、收一条**」—— 协议语义（initialize / tools/list…）在 [`super::client`]。
/// 分开的理由：**换传输不该动协议**，反之亦然。
/// ⚠️ `Send` 是**必须**的（不是顺手加的）：Tauri 的命令是 `async`，
/// 而 MCP 握手会阻塞几秒（起进程 / 下载），所以那段要 `spawn_blocking` 挪到线程池
/// ⇒ 传输得能跨线程带走。
/// （两种实现的成员都是 `Send`：stdio 是 `Child`/管道，http 是 String/Vec。）
pub trait Transport: Send {
    /// 发一条**请求**并等它的响应。
    ///
    /// ⭐ `id` 是**必须**的（不是 `Transport` 自己生成的）——
    /// 因为 stdio 上 server 会**主动推消息**，实现要**按 id 挑**才认得出哪个是响应。
    /// （实测坑：不能"读一行就当响应"。）
    fn request(&mut self, id: i64, method: &str, params: Value) -> Result<Value, McpError>;

    /// 发一条**通知**（不需要响应 —— 如 `notifications/initialized`）。
    fn notify(&mut self, method: &str, params: Value) -> Result<(), McpError>;

    /// 人话描述这个传输（日志/状态显示用）。
    fn describe(&self) -> String;
}

// ============ stdio ============

/// 本地子进程，走 stdin/stdout。
///
/// ⭐ **它 hold 住那个进程** —— 这正是 MCP manager 说的"启动器"：
/// 进程活着，通道就活着；本结构 drop 时**收拾干净**（关 stdin + kill + wait）。
pub struct StdioTransport {
    child: Child,
    stdin: ChildStdin,
    reader: BufReader<ChildStdout>,
    label: String,
}

impl StdioTransport {
    /// spawn 一个 server 进程，拿到它的 stdin/stdout。
    ///
    /// ⚠️ `stderr` **透传**（`inherit`）—— server 的日志走 stderr，
    /// **不污染协议**（协议只在 stdout）。
    pub fn spawn(
        command: &str,
        args: &[String],
        env: &[(String, String)],
    ) -> Result<Self, McpError> {
        let mut cmd = Command::new(command);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| McpError::Spawn(format!("{command}: {e}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| McpError::Spawn("拿不到 stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| McpError::Spawn("拿不到 stdout".into()))?;
        Ok(Self {
            child,
            stdin,
            reader: BufReader::new(stdout),
            label: format!("{command} {}", args.join(" ")),
        })
    }

    /// 子进程的 pid（状态显示 / 排查用）。
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn write_line(&mut self, v: &Value) -> Result<(), McpError> {
        let mut s = serde_json::to_string(v).map_err(|e| McpError::Transport(e.to_string()))?;
        s.push('\n');
        self.stdin
            .write_all(s.as_bytes())
            .map_err(|e| McpError::Transport(format!("写管道失败：{e}")))?;
        self.stdin
            .flush()
            .map_err(|e| McpError::Transport(format!("flush 失败：{e}")))
    }

    /// 读一条 **id 匹配**的响应；路过的其它消息（notification）**记下来但不当响应**。
    fn read_response(&mut self, want_id: i64) -> Result<Value, McpError> {
        loop {
            let mut line = String::new();
            let n = self
                .reader
                .read_line(&mut line)
                .map_err(|e| McpError::Transport(format!("读管道失败：{e}")))?;
            if n == 0 {
                return Err(McpError::Handshake(
                    "server 关掉了 stdout（进程退了？）".into(),
                ));
            }
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            let v: Value = match serde_json::from_str(t) {
                Ok(v) => v,
                // 协议外的输出（有的 server 会往 stdout 打日志）—— 跳过
                Err(_) => continue,
            };
            if v.get("id").and_then(Value::as_i64) == Some(want_id) {
                return Ok(v);
            }
            // ⭐ 其它消息：server 主动推的 notification（如 list_changed）、
            //    或别轮的响应。**不消费**，继续等我们的那条。
        }
    }
}

impl Transport for StdioTransport {
    fn request(&mut self, id: i64, method: &str, params: Value) -> Result<Value, McpError> {
        self.write_line(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        self.read_response(id)
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), McpError> {
        // ⚠️ `params` 为空时**不带这个字段** —— 协议里是有区别的
        // （`"params": null` ≠ 没有 params；有的 server 会较真）。
        let mut msg = json!({"jsonrpc":"2.0","method":method});
        if !params.is_null() {
            msg["params"] = params;
        }
        self.write_line(&msg)
    }

    fn describe(&self) -> String {
        format!("stdio({})", self.label)
    }
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        // ⭐ "hold 住进程"的另一面：**不管它了就要收干净**。
        // 关 stdin ⇒ server 读到 EOF 一般会自己退；再 kill 兜底。
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ============ HTTP ============

/// 远程，走 Streamable HTTP。
///
/// ⚠️ **响应可能是 SSE** —— 实测官方参考 server 回的是
/// `text/event-stream` + `data: {...}`，不是纯 JSON。所以有 [`sse_data`] 这一步。
pub struct HttpTransport {
    url: String,
    headers: Vec<(String, String)>,
    session: Option<String>,
}

impl HttpTransport {
    pub fn new(url: &str, headers: Vec<(String, String)>) -> Self {
        Self {
            url: url.to_string(),
            headers,
            session: None,
        }
    }

    /// 发给 server 的公共头。
    ///
    /// ⚠️ `Accept` **两个都要写**（实测：只写 `application/json` 会被拒）——
    /// 协议允许 server 用 SSE 回，所以客户端得说"我都接"。
    ///
    /// 泛型 `B`：`ureq` 的 `RequestBuilder` 是 typestate 的
    /// （`post()` 给 `RequestBuilder<WithBody>`）；`header()` 返回 `Self` ⇒ 泛型能穿过去。
    fn apply_headers<B>(&self, req: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        let mut req = req
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        for (k, v) in &self.headers {
            req = req.header(k, v);
        }
        if let Some(s) = &self.session {
            req = req.header("mcp-session-id", s);
        }
        req
    }

    fn post(&mut self, body: &Value) -> Result<(Option<String>, String), McpError> {
        let req = self.apply_headers(ureq::post(&self.url));
        let mut res = req
            .send(body.to_string().as_str())
            .map_err(|e| McpError::Transport(format!("HTTP 请求失败：{e}")))?;
        let sid = res
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let text = res
            .body_mut()
            .read_to_string()
            .map_err(|e| McpError::Transport(format!("读响应体失败：{e}")))?;
        Ok((sid, text))
    }
}

/// 从可能带 SSE 的响应体里抠出 JSON。
///
/// ⚠️ **不能假设是纯 JSON**（实测坑）。两条路都试：先当 SSE 找 `data:` 行，
/// 找不到再整体当 JSON 解析。
pub fn sse_data(body: &str) -> Result<Value, McpError> {
    for line in body.lines() {
        if let Some(rest) = line.strip_prefix("data:") {
            let t = rest.trim();
            if t.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(t) {
                return Ok(v);
            }
        }
    }
    if let Ok(v) = serde_json::from_str::<Value>(body.trim()) {
        return Ok(v);
    }
    Err(McpError::Transport(format!(
        "响应里找不到 JSON（原文前 200 字：{}）",
        &body[..body.len().min(200)]
    )))
}

impl Transport for HttpTransport {
    fn request(&mut self, id: i64, method: &str, params: Value) -> Result<Value, McpError> {
        let (sid, text) = self.post(&json!({
            "jsonrpc":"2.0","id":id,"method":method,"params":params
        }))?;
        if self.session.is_none() {
            self.session = sid; // ⭐ 第一次（initialize）响应头会给
        }
        sse_data(&text)
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), McpError> {
        let mut body = json!({"jsonrpc":"2.0","method":method});
        if !params.is_null() {
            body["params"] = params;
        }
        // 通知**不需要响应体** —— server 一般回 `202 Accepted`（`curl` 实测过 202）。
        // ⚠️ `ureq` 把 2xx 都算成功，所以正常路径是 `Ok`；
        //    万一它把空体的 202 当错报出来，也**不该因此判定"通知失败"**（它已经送到了）。
        match self.post(&body) {
            Ok(_) => Ok(()),
            Err(McpError::Transport(w)) if w.contains("202") => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn describe(&self) -> String {
        format!("http({})", self.url)
    }
}

/// 从配置建一条传输。
pub fn from_config(cfg: &McpTransport) -> Result<Box<dyn Transport>, McpError> {
    Ok(match cfg {
        McpTransport::Stdio { command, args, env } => {
            Box::new(StdioTransport::spawn(command, args, env)?)
        }
        McpTransport::Http { url, headers } => Box::new(HttpTransport::new(url, headers.clone())),

        // ⭐ 内置 server：不走子进程、不连网，查表拿到一个进程内 transport。
        //
        // ⚠️ 不认识的名字**必须报错**（`Spawn` 最贴近：「这个 server 起不来」）。
        // 静默给个空 transport 会让 `start()` 成功、`tools/list` 空、
        // agent 看到「0 个工具」—— 看起来正常但什么都没接上，最难查。
        McpTransport::InProcess { builtin } => {
            crate::builtin::transport_for(builtin).ok_or_else(|| {
                McpError::Spawn(format!(
                    "不认识的内置 server：{builtin}（认识的：{:?}）",
                    crate::builtin::NAMES
                ))
            })?
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐ 这是**实测踩过的坑**的回归测：官方参考 server 回的是 SSE，不是纯 JSON。
    /// 它要是坏了，HTTP 传输就全哑。
    #[test]
    fn parses_sse_response() {
        let body = "event: message\nid: abc-123\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ok\":true}}\n\n";
        let v = sse_data(body).unwrap();
        assert_eq!(v["result"]["ok"], true);
    }

    /// 有的 server / 有的路径回**纯 JSON** —— 也得认。
    #[test]
    fn parses_plain_json_response() {
        let v = sse_data("{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":42}").unwrap();
        assert_eq!(v["result"], 42);
    }

    /// 两边都不是 ⇒ **报错，别静默返回空**（否则上层会当成"server 返回 null"）。
    #[test]
    fn errors_on_garbage() {
        assert!(sse_data("<html>502 Bad Gateway</html>").is_err());
    }

    /// SSE 里混着空行 / 非 data 行时，仍要找到那条 data。
    #[test]
    fn skips_noise_lines() {
        let body = ": keep-alive\n\nevent: message\ndata: {\"a\":1}\n\n";
        assert_eq!(sse_data(body).unwrap()["a"], 1);
    }
}
