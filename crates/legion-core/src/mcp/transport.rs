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
use std::time::Duration;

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

    /// ⭐ **这条通道底下的进程还活着吗**（#314 批 2 保活重启用）。
    ///
    /// ## 为什么默认 `true`
    ///
    /// 判据：**「不知道」必须当成「活着」**。
    ///
    /// - HTTP 传输**没有子进程**可查，每次请求本来就是新连接 ——
    ///   「通道死了」这个概念对它不成立。默认 `true` ⇒ **不触发重启**，
    ///   这是保守那侧（错在「没救活」，不是「乱重启」）。
    /// - 反过来默认 `false` 就危险：每次 HTTP 调用都被当成「挂了」去重启，
    ///   而重启不可能成功，最后把本来是好的 `Ready` 打成 `Failed`。
    fn is_alive(&mut self) -> bool {
        true
    }

    /// ⭐ **这个通道底下子进程的 pid**（没有子进程 ⇒ `None`）。
    ///
    /// ## 为什么需要它（2026-11-13 实测撞的）
    ///
    /// `connect()` 是**阻塞**的（`read_line` 等 server 回应）。一个永远不回应
    /// 握手的 server（实测：`/bin/sh -c "sleep 600"`）会让
    /// [`super::manager::start_all`] 卡死 —— 而它用 `thread::scope`，
    /// **一个线程卡住 = 整批 server 都拿不到 `Ready`**。
    ///
    /// 症状极难查：所有 server 都显示 `tools: 0`，看起来像「全都坏了」，
    /// 实际只有一个是坏的。（实测 2026-11-13 17:03）
    ///
    /// ⇒ 超时后调用方需要**能杀掉那个进程**，卡住的 `read_line` 才会返回 EOF、
    ///   线程才会退出。拿不到 pid 就没法中止，**超时就是假的**。
    ///
    /// ⚠️ 默认 `None`：HTTP / InProcess 没有子进程可杀
    /// （HTTP 请求本来就有自己的超时语义）。
    fn pid(&self) -> Option<u32> {
        None
    }

    /// ⭐ **这个通道的进程组** —— 超时时靠它杀**整棵树**（issue #479）。
    ///
    /// ## 为什么不是 `pid()`
    ///
    /// 拿 pid 只能杀**直接子进程**。MCP server 常是 `npx` / `uvx` 起的，
    /// 真正干活的是孙进程 ⇒ 只杀壳会留孤儿（#385 那个"孤儿实例锁住 profile"）。
    ///
    /// 而且 pid 在 **Windows 上根本建不出 Job**（`ProcessGroup::from_child_id`
    /// 拿不到进程句柄）⇒ 用 pid 做超时回收，Windows 那条路**必然退化成空实现**。
    /// 这正是 #479 的成因：`Drop` 路径早改成了 `ProcessGroup`（#200），
    /// 超时路径还停在 pid 上，于是 Windows 上两边行为不一致。
    ///
    /// ## 契约
    ///
    /// - 返回的 group 必须**已经 attach 好**（`StdioTransport` 在 spawn 时做的）
    /// - `None` = 没有子进程可杀（HTTP / InProcess），超时只能放弃等待
    /// - 判断「能不能真杀」用 `is_supported()`，**别用 `is_some()`**：
    ///   Windows 上 attach 失败时 group 存在但没护栏，那时要如实说「没杀掉」。
    fn group(&self) -> Option<crate::spawn::ProcessGroup> {
        None
    }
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
    /// ⭐ **这个子进程的进程组**（语义在 [`crate::spawn::ProcessGroup`]）。
    ///
    /// spawn 时 `process_group(0)` ⇒ 子进程是新组的组长（pgid == 子进程 pid）。
    /// Drop 时用它收掉**整棵树**。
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
    /// ## 2026-11-05（#200）：从「自己存一个 `Option<i32>` 自己发信号」
    /// 收敛成拿 [`crate::spawn::ProcessGroup`]
    ///
    /// 之前这里是**单独一套** `SIGTERM` + 裸 `child.wait()`；
    /// 而 `fs_tools.rs` 另有一套 `SIGKILL` + 有界宽限。两套语义不一致，
    /// 而且是那个先踩过坑的（`fs_tools.rs`）反而更成熟。现在两处共用一套。
    group: crate::spawn::ProcessGroup,
}

/// Drop 里给 `SIGTERM` 多久。
///
/// ⚠️ **比 `fs_tools.rs` 的 2 秒短**，理由：
///
/// - `bash` 工具那里，用户**已经等过** `timeout_secs` 了，多给 2 秒换「干净退出」划算；
/// - 这里是 `Drop`，没人在等超时 —— 一次 `remove` 卡 2 秒是**用户能感知的卡顿**，
///   而且 `Drop` 发生在同步上下文，没有取消机制。
///
/// 总预算 = 300ms + KILL_GRACE(200ms) = **500ms 上限**，再顽固也不多等。
const DROP_TERM_GRACE: std::time::Duration = std::time::Duration::from_millis(300);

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
        // 语义与「为什么要这么做」→ [`crate::spawn::ProcessGroup`]。
        // 这里只调用，不重复解释（#200 收敛：规则只留一处）。
        crate::spawn::configure_process_group(&mut cmd);

        let mut child = cmd
            .spawn()
            .map_err(|e| McpError::Spawn(format!("{command}: {e}")))?;

        // ⭐⭐ 用 `attach` 不是 `from_child_id`（2026-11-08 修）。
        //
        // - unix：等价于 `from_child_id(child.id())`，前提仍是上面设了
        //   `process_group(0)`（不设 ⇒ pgid 等于父进程的组 ⇒ 回收时把 legion 自己杀掉）
        // - **windows：这是唯一能建出 Job Object 的入口** —— Job 要进程**句柄**，
        //   而 `from_child_id` 只有 pid（pid ≠ HANDLE），建不出来 ⇒ 没护栏。
        //
        // ⚠️ 必须**紧贴 spawn**：中间插任何活，都会给子进程留出
        //   「在 assign 之前就 spawn 孙进程」的窗口（详见 `ProcessGroup::attach`）。
        let group = crate::spawn::ProcessGroup::attach(&child);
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
            group,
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

    fn pid(&self) -> Option<u32> {
        Some(self.child.id())
    }

    fn group(&self) -> Option<crate::spawn::ProcessGroup> {
        // `clone()` 是共享同一个 job（`Arc<Mutex<_>>`）/ 同一个 pgid，不是复制一份状态。
        // ⇒ 超时路径 kill() 之后，`Drop` 里那次 reap 看到的是「已经没护栏」，
        //    不会重复杀、也不会 panic（`ProcessGroup::kill` 幂等）。
        Some(self.group.clone())
    }

    /// ⭐ **子进程还在吗** —— 这是「保活重启」的**唯一判据**（#314 批 2）。
    ///
    /// ## 为什么查进程，而不是看上次调用报了什么错
    ///
    /// 因为**错误类型分不出这件事**：
    ///
    /// | 现象 | 错误 | 进程活着吗 |
    /// |---|---|---|
    /// | 工具自己返回业务错 | `Protocol` | ✅ 活着 |
    /// | 管道断了 | `Transport` | ❌ 多半死了 |
    /// | stdout 关了 | `Handshake` | ❌ 多半死了 |
    ///
    /// 前两个一眼能分，但 `Handshake` 在**握手阶段**和**调用中途**是两个意思。
    /// 与其去猜错误该怎么归类，不如直接问一句「进程还在不在」—— 那是事实。
    ///
    /// ⚠️ `try_wait()` 会**顺手回收**已退出的子进程（返回 `Some(status)`），
    /// 这正是我们要的：僵尸进程也算死了。
    /// ⚠️ 返回 `Err` 时当成**活着**（拿不到状态 ≠ 知道它死了），保守那侧。
    fn is_alive(&mut self) -> bool {
        match self.child.try_wait() {
            Ok(None) => true,     // 还在跑
            Ok(Some(_)) => false, // 退出了（try_wait 顺手回收了）
            Err(_) => true,       // 查不出来 ⇒ 当活着（不乱重启）
        }
    }
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        // ⭐ "hold 住进程"的另一面：**不管它了就要收干净**。
        //
        // ## 2026-11-05 (#200)：这段改过，之前是个**真 bug**
        //
        // 原文：
        //
        // ```rust,ignore
        // unsafe { libc::kill(-pgid, libc::SIGTERM); }
        // let _ = self.child.kill();
        // let _ = self.child.wait();   // ← 同步阻塞，而且在 Drop 里
        // ```
        //
        // 三个问题（skill §10③ 就是讲这个）：
        //
        // 1. `SIGTERM` 可以被忽略（`trap '' TERM` / 很多 Python、Node server 会注册
        //    handler）⇒ `wait()` **一直等**；
        // 2. 同步阻塞，不是 async ⇒ 卡住调用者线程；
        // 3. 卡在 `Drop` 里 ⇒ 调用方**没法超时、没法跳过**。
        //
        // 现象：「remove 一个 MCP 有时会卡很久，有时秒回」—— 取决于那个 server
        // 收到 TERM 之后多久才肯退。没人能复现，因为它是**环境依赖**的。
        //
        // ## 现在
        //
        // 走 [`crate::spawn::reap`]：
        // TERM → 等 `DROP_TERM_GRACE` → KILL → 短等 → **放弃**。
        // 总耗时上限 500ms，跟 server 顽固不顽固无关。
        //
        // ⚠️ `StillRunning` 是**允许的结果**（Windows 上孙进程 / 极端卡死），
        //    不是「失败」—— 但它意味着**我们没收干净**，值得排查。
        //    `Drop` 里不能 panic，所以这里不能 `assert`。
        // `clone()` 是 `ProcessGroup` 从 `Copy` 改成 `Clone` 带来的（Windows 那侧
        // 要持有 `Arc<Mutex<Option<Job>>>`）。语义没变：clone 共享**同一个** job，
        // 谁调 `kill()` 都生效，且幂等。
        let outcome = crate::spawn::reap(&mut self.child, self.group.clone(), DROP_TERM_GRACE);
        if outcome == crate::spawn::ReapOutcome::StillRunning {
            // `Drop` 里**不能 panic**，也不能往外返错 ⇒ 只能留痕。
            // 这行日志就是将来排查「卸了但进程还在」的唯一线索。
            tracing::warn!(
                target: "legion::mcp",
                label = %self.label,
                pgid = ?self.group.raw(),
                "MCP server 回收后仍在运行（预算内没等到它退）"
            );
        }
    }
}

// ============ HTTP ============

/// 一次 HTTP 请求的**端到端**上限（连接 + 发送 + 收响应头 + 收响应体）。
///
/// ## 为什么必须有（#812）
///
/// `ureq 3.x` 的**所有** `timeout_*` 默认是 `None` = **永不超时**。
/// 而 MCP 那层只有一把全平台锁（`main.rs:39`）——
/// ⇒ 一个「接受连接但永不回包」的 server 能让**所有人的工具调用永久阻塞**。
/// 「慢」和「永远」不是一个病：本条要治的是后者。
///
/// ## 120s 是怎么定的（实测，不是拍的）
///
/// | 量 | 值 |
/// |---|---|
/// | 现有最慢的一类工具（`scan_website` 真去抓网站）| **5.9s / 10.2s**（2026-11-22 实测两次）|
/// | gitea 的读写类工具 | 亚秒 ~ 几秒 |
/// | DeepSeek OCR（#756 报告，**还没接**）| 180s 硬超时，届时**得调大** |
///
/// 120s ≈ 现有最慢工具的 **12 倍**余量：正常慢工具不会被误杀，
/// 而最坏情况从「永久」变成「锁 120s」。要改就是改这一个常量。
pub const HTTP_TIMEOUT_GLOBAL: Duration = Duration::from_secs(120);

/// 建连（TCP + TLS 握手）的上限。
///
/// 单独设的理由：**连接失败该快**。没有它的话，一个连不上的地址要等 OS 的
/// TCP 超时或上面那个 120s 才报错，而且报出来是「超时」——
/// 用户会以为「server 慢」，实际是「根本连不上」。
/// 两者下一步动作不同：前者等，后者查地址/网络。
pub const HTTP_TIMEOUT_CONNECT: Duration = Duration::from_secs(10);

/// 远程，走 Streamable HTTP。
///
/// ⚠️ **响应可能是 SSE** —— 实测官方参考 server 回的是
/// `text/event-stream` + `data: {...}`，不是纯 JSON。所以有 [`sse_data`] 这一步。
///
/// ⚠️ **持有 `Agent`，不用 `ureq::post()` 自由函数**（#812）。
/// 自由函数走 ureq 的**全局默认 agent**，那个配不了 timeout ——
/// 不是「加一行参数」，是「换一个句柄」。
pub struct HttpTransport {
    url: String,
    headers: Vec<(String, String)>,
    session: Option<String>,
    /// 带超时配置的 agent。**每个 transport 一个**（不是全局共享）。
    agent: ureq::Agent,
    /// 实际生效的端到端超时（`None` = 永不超时）。
    ///
    /// ⚠️ 留着它是为了**报错时说真话**：测试用 800ms、生产用 120s，
    /// 错误文案里不能永远写 120。
    timeout: Option<Duration>,
}

impl HttpTransport {
    pub fn new(url: &str, headers: Vec<(String, String)>) -> Self {
        Self::with_timeout(url, headers, Some(HTTP_TIMEOUT_GLOBAL))
    }

    /// 自定义超时。
    ///
    /// `None` 的语义是**永不超时**（= 修 #812 之前的老行为）。
    /// 那个分支**只给测试用**（负向验证：证明「没有超时就会一直等」）；
    /// 生产路径一律走 [`Self::new`]。
    pub fn with_timeout(
        url: &str,
        headers: Vec<(String, String)>,
        timeout: Option<Duration>,
    ) -> Self {
        // ⚠️ 建连超时**不能比端到端超时还长** —— 否则 `Some(800ms)` 这种短值会被
        //    10s 的建连超时突破（`timeout_global` 虽说是端到端，这里不赌它内部谁先判）。
        //    `None`（永不超时）就两个都不设。
        let connect = timeout.map(|t| HTTP_TIMEOUT_CONNECT.min(t));
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(timeout)
            .timeout_connect(connect)
            .build()
            .into();
        Self {
            url: url.to_string(),
            headers,
            session: None,
            agent,
            timeout,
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
        // ⚠️ `self.agent.post()`，不是 `ureq::post()` —— 后者走全局默认 agent，
        //    配不了 timeout（#812）。
        let req = self.apply_headers(self.agent.post(&self.url));
        let mut res = req
            .send(body.to_string().as_str())
            .map_err(|e| self.classify(e))?;
        let sid = res
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let text = res
            .body_mut()
            .read_to_string()
            .map_err(|e| self.classify(e))?;
        Ok((sid, text))
    }

    /// 把 ureq 的错误翻成**能据此决定下一步做什么**的话（#812 判据 3）。
    ///
    /// ## 为什么不能一句 `format!("HTTP 请求失败：{e}")` 了事
    ///
    /// ureq 自己的 Display 是英文简称（`timeout: receive response`）。
    /// 而「**连不上**」与「**连上了它不答**」对用户的下一步动作完全不同：
    ///
    /// | 情形 | 用户该做什么 |
    /// |---|---|
    /// | 连接失败（DNS / 端口 / TLS） | 查地址、查这个 server 在不在跑 |
    /// | 请求超时（连上了但不回包） | 等它恢复，或者换一个 server |
    ///
    /// ## ⚠️ 超时后**不能当「没发生」**
    ///
    /// 超时只说明「我们没等到回包」，**不说明 server 没干活** ——
    /// 一次 `create_issue` 超时后它可能已经建好了。重试前先确认。
    ///
    /// ## ⚠️ 为什么只分两类，不去枚举 ureq 的每一个变体（2026-11-22 踩两次）
    ///
    /// 第一版是「按变体名分」的，结果两个真实平台的错误都没落到我以为的变体上：
    ///
    /// | 情形 | 我以为走 | 实测走 |
    /// |---|---|---|
    /// | 连一个没人在听的端口 | `Error::ConnectionFailed` | **`Error::Io(ConnectionRefused)`** |
    /// | 域名解析失败 | `Error::HostNotFound` | **`Error::Io(failed to lookup address information)`** |
    ///
    /// 两个都是「看着像就填了」—— 枚举的是我以为的枚举。
    /// ⇒ 改成**按语义分类**：只有 `Timeout` 才是「等太久」，`StatusCode` 是 server 回的，
    /// **其余一切（Io / HostNotFound / ConnectionFailed / BadUri / TLS）都是「发不出去」**。
    /// 这也不是猜的：`ureq::Error` 的 `#[non_exhaustive]` 保证了还有我没枚举到的变体，
    /// 而它们全部应该归到「连不上」而不是掉进一个含混的「请求失败」。
    fn classify(&self, e: ureq::Error) -> McpError {
        match e {
            // ——— 「等太久」：只有这一类 ———
            ureq::Error::Timeout(ureq::Timeout::Connect) => McpError::Transport(format!(
                "连接失败：{} 内没建上连接（地址不通 / 端口没开 / TLS 没过）",
                Self::fmt_connect_timeout()
            )),
            ureq::Error::Timeout(ureq::Timeout::Resolve) => {
                McpError::Transport("连接失败：域名解析超时（查一下这个主机名对不对）".to_string())
            }
            ureq::Error::Timeout(which) => McpError::Transport(format!(
                "请求超时：{} 内 server 没回完响应（卡在「{}」）—— \n\
                 它接受了连接但不回包，或者这个工具本身就跑了这么久。\n\
                 ⚠️ 超时 ≠ 它没执行：写操作请先确认结果再重试",
                self.timeout_desc(),
                which
            )),

            // ——— 「server 回了，但是个错」———
            ureq::Error::StatusCode(code) => McpError::Transport(format!(
                "HTTP {code}：地址通了，server 拒了这个请求（这个码不是超时，是它回的）"
            )),

            // ——— 其余：发不出去 / 连不上 ———
            ureq::Error::ConnectionFailed => {
                McpError::Transport("连接失败：TCP 没建起来（不是超时，是直接拒了）".to_string())
            }
            ureq::Error::HostNotFound => {
                McpError::Transport("连接失败：主机名解析不到（DNS）".to_string())
            }
            other => {
                McpError::Transport(format!("连接失败：发不出去 / 连不上（不是超时）—— {other}"))
            }
        }
    }

    /// 错误文案里该写多少秒 —— **写实际配置的那个值**，不是常量。
    fn timeout_desc(&self) -> String {
        match self.timeout {
            Some(d) => format!("{d:?}"),
            None => "未设超时".to_string(),
        }
    }

    fn fmt_connect_timeout() -> String {
        format!("{:?}", HTTP_TIMEOUT_CONNECT)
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

    /// 进程组里的所有进程 —— **包括孙进程**。
    ///
    /// ⚠️ 这是测试自己的尺子（跟被测代码无关），所以照旧只靠 `ps`。
    #[cfg(unix)]
    fn group_members(pgid: i32) -> Vec<i32> {
        use std::process::Command;
        let out = Command::new("ps")
            .args(["-o", "pid=,pgid=", "-A"])
            .output()
            .expect("ps 失败");
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                let pid: i32 = it.next()?.parse().ok()?;
                let g: i32 = it.next()?.parse().ok()?;
                (g == pgid).then_some(pid)
            })
            .collect()
    }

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

        let pgid = t.group.raw().expect("unix 上应该有 pgid");

        // ⭐ 等「进程组里真有孙进程」，**不等固定 500ms**（issue #411）
        //
        // ## ⚠️ 为什么不能 `sleep(500ms)` 然后扫一次
        //
        // bash 起子进程是异步的。本机空载时 500ms 绰绰有余，但在 Linux 容器里
        // 跑 `cargo test`（几十个测试并行抢 CPU）时不够 —— 容器里实测：
        //
        // ```text
        // 前提没成立：进程组 2161 里只有 1 个进程（该有 wrapper + 2 个 sleep）。
        // members=[2161]
        // ```
        //
        // ⇒ 等条件成立（最多 5 秒）。**前提没成立时依旧 fail**，不是跳过：
        // 一条「前提不成立就什么也没验」的测试是假绿，它比不跑还坏。
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut members = group_members(pgid);
        while members.len() < 3 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            members = group_members(pgid);
        }

        assert!(
            members.len() >= 3,
            "前提没成立：5 秒内进程组 {pgid} 一直只有 {} 个进程（该有 wrapper + 2 个 sleep）。\n\
             这条测试要在「真有孙进程」时才验证得了东西。members={members:?}\n\
             ⚠️ 两种可能：容器慢（那就调大超时）/ 容器里 bash 或 sleep 起不来（看上面 stderr）。",
            members.len()
        );

        // ── 关键时刻：drop（= McpManager 的 shutdown / 卸载）──
        drop(t);

        // 给回收流程一点时间生效。
        //
        // ⚠️ 2026-11-05（#200）后 Drop 是**有界**的：
        //    TERM → 等 300ms → KILL → 等 200ms → 放弃（上限 500ms）。
        //    这里给 3 秒是测试自己的宽限，比机制预算宽松很多。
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

    // ═══════════════════════════════════════════════════════
    // 🐛 #812：HTTP 请求没有超时 ⇒ 一个不回包的 server 能永久阻塞
    // ═══════════════════════════════════════════════════════
    //
    // ⚠️ 这组测试**必须真起一个 TCP server**（不能 mock）——
    //    它验的就是「真的连上去、真的等不到回包」这件事。
    //    mock 一个「总不返回的 Transport」只能证明测试自己会睡。

    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::time::Instant;

    /// 期望「不到」的等待时长（给 CI 的慢机器留余地）。
    const SHOULD_HAVE_RETURNED: Duration = Duration::from_secs(5);

    /// 实测用的超时 —— 800ms，够短到测试跑得快，够长到不会被调度抖动误伤。
    const TEST_TIMEOUT: Duration = Duration::from_millis(800);

    fn url_of(port: u16) -> String {
        format!("http://127.0.0.1:{port}/mcp")
    }

    /// 一个**接受连接、但永不回包**的 server（而且不主动关）。
    ///
    /// 线程 5 秒后自己收工 —— 测试不会等那么久，但「无超时」那个对照组会。
    fn silent_server() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind 失败");
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            if let Ok((s, _)) = l.accept() {
                held.push(s); // 拿着，不回任何字节
            }
            std::thread::sleep(Duration::from_secs(5));
            drop(held);
        });
        port
    }

    /// 判据 1：对一个「接受了连接但永不回包」的 server，**在设定值内**返回明确错误。
    #[test]
    fn times_out_on_a_server_that_never_replies() {
        let mut t =
            HttpTransport::with_timeout(&url_of(silent_server()), vec![], Some(TEST_TIMEOUT));

        let started = Instant::now();
        let err = t
            .request(1, "tools/call", json!({}))
            .expect_err("永不回包的 server 不该成功");
        let took = started.elapsed();
        let msg = err.to_string();

        assert!(
            took < SHOULD_HAVE_RETURNED,
            "🐛 超时没生效：等了 {took:?}（配置 {TEST_TIMEOUT:?}）—— \
             就是 #812：一个不回包的 server 能永久阻塞"
        );
        assert!(
            msg.contains("请求超时"),
            "错误应明说「请求超时」，实际：{msg}"
        );
        assert!(
            msg.contains("800ms"),
            "文案要写**实际配置**的值（800ms），不是常量：{msg}"
        );
    }

    /// 负向验证：**同一台 server，只是不给超时 ⇒ 它就一直等**。
    ///
    /// 这条钉住「是 `timeout_global` 在起作用」，不是别的什么在兜底。
    /// （不真红不算 —— 去掉 `timeout_global` 这行，上面那条必红，这条必绿。）
    #[test]
    fn without_a_timeout_it_keeps_waiting() {
        let url = url_of(silent_server());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut t = HttpTransport::with_timeout(&url, vec![], None);
            let r = t.request(1, "tools/call", json!({}));
            let _ = tx.send(r.is_err());
        });

        // server 5 秒后才断开；这 1 秒内**不该有任何结果**
        assert!(
            rx.recv_timeout(Duration::from_millis(1000)).is_err(),
            "🐛 没配超时却返回了 —— 那说明有别的东西在兜底，这条负向验证就不成立了"
        );
    }

    /// 把合成好的 `ureq::Error` 砸进 `classify`，看看会说成人话的哪一种。
    fn classify_of(err: ureq::Error) -> String {
        let t = HttpTransport::with_timeout("http://127.0.0.1:1/mcp", vec![], Some(TEST_TIMEOUT));
        t.classify(err).to_string()
    }

    /// 判据 3：**连不上 ≠ 超时**。两者下一步动作不同。
    ///
    /// ## ⚠️ 这条为什么不用真端口（2026-11-22 被 Windows CI 教了两次）
    ///
    /// 第一版真的去连一个「刚 bind 完就 drop」的端口。macOS 绿，Windows 红：
    ///
    /// ```text
    /// 应说「连接失败」，实际：请求超时：800ms 内 server 没回完响应（卡在「global」）
    /// ```
    ///
    /// 报的是超时而不是拒连 ⇒ 它其实**连上了**：那个刚释放的空闲端口被同进程里并行
    /// 跑着的 `silent_server` 测试抢走，「连一个没人听的端口」变成了「连一个只听不回的端口」。
    ///
    /// 改成「边试边真连一次，确认拿到 ConnectionRefused 再用」之后，Windows **又红了**：
    ///
    /// ```text
    /// 这台机器上造不出「连接被拒」的条件（20 个端口全被抢）
    /// ```
    ///
    /// 20 次全失败 —— 这不是竞态（竞态会偶尔成），是 Windows 报拒连比 300ms 慢。
    ///
    /// ⇒ 结论不是「再加点重试」，而是**这个判据不该依赖操作系统倒底吐哪个变体**。
    /// 下面用构造出来的错误直接砸 `classify`：确定、跳平台、毫秒级。
    /// 真实 ureq 路径由 `unresolvable_host_*`（真 DNS 失败）和 `times_out_*`（真 TCP server）看着。
    #[test]
    fn connection_refused_is_not_reported_as_a_timeout() {
        // macOS 实测拒连走的是这个（**不是** `ConnectionFailed` 变体）
        let msg = classify_of(ureq::Error::Io(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "refused",
        )));
        assert!(msg.contains("连接失败"), "应说「连接失败」，实际：{msg}");
        assert!(
            !msg.contains("请求超时"),
            "「连不上」被报成「超时」了 —— 用户会去等一个永远不会来的回包：{msg}"
        );

        // 同一意思的其它写法必须归同一类 —— 这正是 `#[non_exhaustive]` 存在的理由：
        // 我枚举不全，所以设计上就不能靠枚举。
        for e in [
            ureq::Error::ConnectionFailed,
            ureq::Error::HostNotFound,
            ureq::Error::BadUri("nope".into()),
        ] {
            let msg = classify_of(e);
            assert!(msg.contains("连接失败"), "这个变体应归「连接失败」：{msg}");
            assert!(!msg.contains("请求超时"), "这个变体被报成「超时」了：{msg}");
        }
    }

    /// 反过来：**真的超时不能报成「连不上」**（否则用户会去改地址）。
    #[test]
    fn timeout_is_reported_as_timeout_not_as_connection_failure() {
        let msg = classify_of(ureq::Error::Timeout(ureq::Timeout::Global));
        assert!(msg.contains("请求超时"), "应说「请求超时」，实际：{msg}");
        assert!(!msg.contains("连接失败"), "超时被报成「连不上」了：{msg}");
        // 文案里的秒数必须是**实际配置的那个值**，不是常量
        assert!(
            msg.contains(&format!("{TEST_TIMEOUT:?}")),
            "文案里应写实配的 {:?}：{msg}",
            TEST_TIMEOUT
        );
        // ⚠️ 这句警告不能丢：超时 ≠ 没执行
        assert!(
            msg.contains("超时 ≠ 它没执行"),
            "丢了「写操作先确认」的警告：{msg}"
        );
    }

    /// 第三类：server 回了，但是个错 —— 既不是超时也不是连不上。
    #[test]
    fn http_status_error_is_reported_as_such() {
        let msg = classify_of(ureq::Error::StatusCode(404));
        assert!(msg.contains("HTTP 404"), "应带上状态码：{msg}");
        assert!(!msg.contains("请求超时"), "HTTP 404 不是超时：{msg}");
        assert!(!msg.contains("连接失败"), "HTTP 404 不是连不上：{msg}");
    }

    /// **域名解析不到**也是「连不上」——这条走真实 ureq，不走合成错误。
    ///
    /// `.invalid` 是 RFC 2606 保留 TLD，保证解析不到，不靠外网也不靠端口。
    /// 而且「地址打错」才是用户最常见的「连不上」—— 报「请求超时」会把人带到「等」而非「改地址」。
    #[test]
    fn unresolvable_host_is_reported_as_connection_failure() {
        let mut t = HttpTransport::with_timeout(
            "http://this-host-does-not-exist-812.invalid/mcp",
            vec![],
            Some(TEST_TIMEOUT),
        );
        let msg = t
            .request(1, "tools/call", json!({}))
            .expect_err("解析不到的域名不该成功")
            .to_string();

        assert!(msg.contains("连接失败"), "应说「连接失败」，实际：{msg}");
        assert!(!msg.contains("请求超时"), "DNS 失败被报成「超时」了：{msg}");
    }

    /// 响应体读到一半卡住 —— 头回来了、body 不结尾。
    ///
    /// 这一段走的是 `io::Error`，不是 `ureq::Error`，所以单独一条。
    #[test]
    fn body_that_never_ends_is_also_a_timeout() {
        use std::io::Write as _;
        let l = TcpListener::bind("127.0.0.1:0").expect("bind 失败");
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial");
                let _ = s.flush();
                std::thread::sleep(Duration::from_secs(5));
            }
        });

        let mut t = HttpTransport::with_timeout(&url_of(port), vec![], Some(TEST_TIMEOUT));
        let started = Instant::now();
        let msg = t
            .request(1, "tools/call", json!({}))
            .expect_err("body 不结尾不该成功")
            .to_string();
        let took = started.elapsed();

        assert!(took < SHOULD_HAVE_RETURNED, "body 阶段也会卡死：{took:?}");
        assert!(msg.contains("请求超时"), "应报「请求超时」，实际：{msg}");
    }
}
