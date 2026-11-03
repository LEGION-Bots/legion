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
    /// ⭐ **这个子进程的进程组 id**（unix）—— 用来在 Drop 时**收掉整棵树**。
    ///
    /// spawn 时 `process_group(0)` ⇒ 子进程是新组的组长 ⇒ `pgid == 子进程 pid`。
    ///
    /// ## 为什么需要（2026-11-03 实测）
    ///
    /// `Child::kill()` 只杀直接子进程。而 MCP server 常是
    /// `npx xxx` / `uvx xxx` 起的 —— **真正的 server 是孙进程**：
    ///
    /// ```text
    /// legion → npx（直接子进程）→ node（真正的 server）
    ///              ↑ kill 这个        ↑ 变孤儿，继续跑
    /// ```
    ///
    /// ⇒ 「卸载了但进程还在」，且配置已删 ⇒ 重启后是彻底的无主孤儿。
    ///
    /// `None` = 这个平台不支持进程组（Windows）⇒ 退回只杀直接子进程。
    pgid: Option<i32>,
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

        // ⭐⭐ **让子进程独立成一个进程组**（2026-11-03 修，t1 在慢通道发现的）
        //
        // ## 为什么必须
        //
        // `Child::kill()` 只杀**直接子进程**。而 MCP server 通常是这么起的：
        //
        // ```text
        // legion ──spawn──> uvx / npx（直接子进程）  ← kill 这个
        //                     └──spawn──> python/node（真正的 server）  ← 变孤儿！
        // ```
        //
        // 实测（2026-11-03，最小验证）：
        //
        // ```text
        // 41470  bash -c 'sleep 300'      ← wrapper
        // ---- kill wrapper ----
        // 41471  41473  41474             ← 孙进程还活着
        // ```
        //
        // ⇒ 现象是「卸载了，但进程还在跑」—— 而且磁盘上配置也没了，
        //   重启之后它就是彻底的孤儿（谁也不知道它是什么）。
        //
        // ## 怎么修
        //
        // `process_group(0)` ⇒ 子进程成为**新进程组的组长**（pgid = 它的 pid）
        // ⇒ Drop 时 `kill(-pgid)` 一条命令收掉**整棵树**。
        //
        // ⚠️ Windows 没有进程组这个概念（要 Job Object），
        //    这里先只修 unix；Windows 的孤儿问题仍在，见 `pgid` 字段的注释。
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            cmd.process_group(0);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| McpError::Spawn(format!("{command}: {e}")))?;

        // ⚠️ 只有 unix 才记 pgid：`process_group(0)` 之后 pgid == child pid，
        //    Drop 时用它杀整组。Windows 记 None ⇒ 退回「只杀直接子进程」。
        #[cfg(unix)]
        let pgid = Some(child.id() as i32);
        #[cfg(not(unix))]
        let pgid = None;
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
            pgid,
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
        //
        // ## ⚠️⚠️ 顺序：先杀**整个进程组**，再 child.kill 兜底
        //
        // 只 `child.kill()` 是**不够**的（2026-11-03 实测）：
        // 它杀的只是直接子进程（`npx` / `uvx`），真正的 server 是孙进程，
        // 会继续活着变孤儿 —— 现象就是「卸载了但进程还在跑」。
        //
        // `kill(-pgid, SIGTERM)` 是「**发给整个进程组**」（负号是关键），
        // 一条命令收掉 wrapper + 它 spawn 的所有后代。
        #[cfg(unix)]
        if let Some(pgid) = self.pgid {
            // SAFETY: `pgid` 是 spawn 时 `process_group(0)` 设出来的、
            // 我们自己的子进程组（pgid == child pid）。kill 一个整数没有任何
            // 内存安全含义；杀错了也就是返回 ESRCH。
            unsafe {
                libc::kill(-pgid, libc::SIGTERM);
            }
        }

        // 兜底：SIGTERM 被忽略的（或者 Windows 没有进程组）靠这个。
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

    // ═══════════════════════════════════════════════════════════
    // 🐛 回归：Drop 必须收掉**整棵进程树**，不只是直接子进程
    // ═══════════════════════════════════════════════════════════
    //
    // ## 那个 bug（2026-11-03，t1 在慢通道发现的）
    //
    //     现象：「卸载了，但 MCP 进程还在跑」
    //
    // 根因：`Child::kill()` 只杀直接子进程。而 MCP server 常是
    // `npx xxx` / `uvx xxx` 起的 —— **真正的 server 是孙进程**：
    //
    //     legion → npx（直接子进程）→ node（真正的 server）
    //                  ↑ kill 这个        ↑ 变孤儿，继续跑
    //
    // 修法：spawn 时 `process_group(0)`（子进程当新组组长），
    //       Drop 时 `kill(-pgid)` 收整组。
    //
    // ⚠️ 这条测试**必须真起进程**（不能 mock）—— 它验的就是真实的进程语义。

    #[cfg(unix)]
    #[test]
    fn drop_kills_the_whole_process_tree() {
        use std::process::Command;
        use std::time::{Duration, Instant};

        // 一个「wrapper 起两个孙进程」的结构，模拟 npx/uvx → 真正的 server。
        //
        // ⚠️ 用 `exec` 不行（那就没有孙进程了）；要让 shell 真的 fork 出孩子。
        let t = StdioTransport::spawn(
            "bash",
            &["-c".to_string(), "sleep 300 & sleep 300 & wait".to_string()],
            &[],
        )
        .expect("spawn 失败");

        // 等 fork 完成（bash 起子进程是异步的）
        std::thread::sleep(Duration::from_millis(500));

        let pgid = t.pgid.expect("unix 上应该有 pgid");
        // `ps -o pid,pgid` 找出这个进程组里的所有进程 —— **包括孙进程**
        let out = Command::new("ps")
            .args(["-o", "pid=,pgid=", "-A"])
            .output()
            .expect("ps 失败");
        let members: Vec<i32> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                let pid: i32 = it.next()?.parse().ok()?;
                let g: i32 = it.next()?.parse().ok()?;
                (g == pgid).then_some(pid)
            })
            .collect();

        assert!(
            members.len() >= 3,
            "前提没成立：进程组 {pgid} 里只有 {} 个进程（该有 wrapper + 2 个 sleep）。\
             这条测试要在「真有孙进程」时才验证得了东西。members={members:?}",
            members.len()
        );

        // ── 关键时刻：drop（= McpManager 的 shutdown / 卸载）──
        drop(t);

        // 给 SIGTERM 一点时间生效
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut alive = members.clone();
        while Instant::now() < deadline {
            alive = members
                .iter()
                .copied()
                .filter(|&pid| {
                    // SIGTERM 发出去后进程可能还没被回收（变僵尸）——
                    // 用 kill -0 判断「还活着」会误判僵尸，所以看 ps 的状态列
                    Command::new("ps")
                        .args(["-o", "stat=", "-p", &pid.to_string()])
                        .output()
                        .map(|o| {
                            let s = String::from_utf8_lossy(&o.stdout);
                            let s = s.trim();
                            // 空 = 进程没了；Z = 僵尸（已死，等着被收）
                            !s.is_empty() && !s.starts_with('Z')
                        })
                        .unwrap_or(false)
                })
                .collect();
            if alive.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        assert!(
            alive.is_empty(),
            "🐛 drop 之后进程树里还有活着的：{alive:?}（整组 {members:?}）—— \
             就是「卸载了但进程还在跑」那个 bug。\
             ⚠️ 只有直接子进程被杀了 ⇒ pgid / killpg 那段没生效。"
        );
    }
}
