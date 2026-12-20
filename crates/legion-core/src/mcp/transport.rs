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

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::credentials::{BearerSource, CredentialError};
use crate::domain::mcp::{McpError, McpTransport};

/// 读线程往上送的一条东西（#857）。
///
/// ⚠️ `Eof` 必须和「空行」分开：协议里空行要**跳过**，而 EOF 是「进程没了」——
/// 混成一个信号会让其中一边判错。线程也没法直接返错，只能把 `io::Error` 传上来。
enum ReadEvent {
    Line(String),
    Eof,
    ReadErr(std::io::Error),
}

/// 把预算写成人话（`120s` / `400ms`）。
fn fmt_budget(d: Duration) -> String {
    if d.as_secs() >= 1 {
        format!("{}s", d.as_secs())
    } else {
        format!("{}ms", d.as_millis())
    }
}

/// 退出状态 → 人话（「退出码 3」/「被信号 9 杀掉」）。
///
/// ⚠️ 必须分这两种：`code()` 返回 `None` **不等于**「没退出」——它是
/// 「被信号终止所以没有退出码」（unix）。混成一句「异常退出」就把
/// 「自己 exit(3)」和「被 SIGKILL」又说成同一件事了。
fn describe_exit(status: std::process::ExitStatus) -> String {
    if let Some(code) = status.code() {
        return format!("退出码 {code}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return format!("被信号 {sig} 杀掉（没有退出码）");
        }
    }
    "异常终止（没有退出码）".to_string()
}

/// 子进程 stderr 的尾巴留多少 —— 死因可见（2026-11-26）。
///
/// 子进程的 stderr **必须被收着**（原来是 `inherit`，打包版没有终端 ⇒ 直接丢），
/// 但**不能全收**：一个 chatty server 能吐几百 MB，攒下来等于把内存交给它决定。
///
/// ## 为什么是 2 KB
///
/// 判据不是「多少字节好看」，而是**它够不够回答一次失败**。实测的形状
/// （见 `attach失败_证据链_20261126.md`）：uvx / uv 把失败原因打成**最后几行**
/// （`No solution found when resolving dependencies` / `error: failed to download`
/// / Python traceback 的末帧），每行几十到一百多字节 —— 2 KB 装得下 15~20 行，
/// 而真正的「末帧」几乎总在那里面。
///
/// 真正的错误（uv 打的）历史上一个字都没进日志，所以不存在「以前够用」这个标准。
const STDERR_TAIL_BYTES: usize = 2048;

/// 子进程「我会往 stderr 写多少字节」的**声明**通道（#1127）。
///
/// ## 解的是什么
///
/// [`StdioTransport::timeout_scene`] 报的是「`stderr` 已收 **N** 字节」。
/// 在**测试里** `N == 0` 有两个相反成因、现场长得一模一样：
///
/// | 真因 | 读数 | 该怪谁 |
/// |---|---|---|
/// | drain 线程没读（本仓最怕的） | `0` | 产品 |
/// | 夹具根本没写（python 打印失败 / 分支走错） | `0` | 装置 |
///
/// ⇒ 一个数**没有分母就是没有判据**。夹具通过这个环境变量声明它**打算写多少**，
/// 父进程拿同一个值当分母，`0` 才第一次变得可读。
///
/// ## 为什么是「父进程传下去」而不是「子进程报上来」
///
/// 子进程报上来要么靠 stderr（那正是我们怀疑断掉的那根管），要么走额外协议。
/// 而这条 `env` 切片**本来就是父进程交给子进程的那一份**——
/// 父进程读它、子进程也读它，**只有一处写死的值**，两边不会漂。
///
/// ## 生产路径**不受影响**
///
/// 没人设这个变量 ⇒ `None` ⇒ 文案与 #1127 之前**逐字相同**。
/// 这条约束有专门用例钉住（`没有声明时文案与_1127_之前逐字相同`）：
/// 一个改动不许顺手把生产可观测性也改掉。
pub const EXPECT_STDERR_BYTES_ENV: &str = "LEGION_EXPECT_STDERR_BYTES";

/// 进程**已退出**时，最多等 stderr 读线程多久读完剩下的字节。
///
/// ## 为什么需要等
///
/// 子进程「写完 stderr 就退」是最常见的死法：父进程可能先看到 **stdout** 的
/// EOF、立刻来取尾巴 —— 那时 stderr 读线程可能才读了一半，
/// **最有用的最后几行**（`error: ...` / traceback 末帧）反而丢了。
///
/// ## 值怎么定的
///
/// - **下界**：进程已退 ⇒ stderr 的写端已关 ⇒ 读完剩下的是**纯内存/管道搬运**，
///   2KB 级别是微秒级。300ms 是三个数量级的余量。
/// - **上界**：这条只在「已经失败」的路径上付出，用户此刻在等一条错误消息 ——
///   超过半秒就会被感知成「卡了一下」。远小于任何握手预算（30s / 120s）。
///
/// ⚠️ 它等的是**事件**，不是「等这么久看看有没有」，而且**一个预算管两件事**：
///   - 等进程被**回收**（见 `eof_error` ①）—— 「关 stdout」和「被回收」之间
///     有一小段路，落在那里就会把崩溃报成「还活着」；
///   - 已退之后再等 stderr 读线程读到 **EOF**（写端已关，必然发生）。
///     第二件事用**剩下的**预算，不叠加 —— 一条失败文案的总代价就是这个常量。
const STDERR_TAIL_WAIT: Duration = Duration::from_millis(300);

/// 子进程 stderr 的**末尾 N 字节**。
///
/// ## 为什么自己写而不是 `Vec` + 满后 `drain`
///
/// `drain(0..n)` 每次都要搬剩下的字节。一个 chatty server 一次能写几千行，
/// 搬字节的代价跟它的输出量成正比 —— 而那个量是**它**决定的，不是我。
/// `VecDeque` 从尾部塞、从头部吐，每字节两下常数工夫。
struct TailBuf {
    buf: std::collections::VecDeque<u8>,
    /// 累计**收到过**多少字节（不是「留下的」多少）。
    ///
    /// ⭐ 超时文案要用它来分病，**分的是「有没有人读」**：
    /// `0` ⇒ 一个字节都没读走（数据全堆在**管道**里）；涨到夹具该写的量
    /// ⇒ 读线程在工作，慢的是别处。
    ///
    /// ⚠️ **它不是「管道里堆了多少」** —— 这个字段唯一的数据来源是
    /// [`Self::push`]，而 `push` 只被 spawn 里那个 drain 线程调
    /// （[`StdioTransport::spawn_with_timeout`]）。drain 不读 ⇒ 这里恒 `0`，
    /// 哪怕管子里正好堵着 64KB。把「管道容量」当成累计量的指纹是错的
    /// （第一版表就这么写错，2026-11-27 alex 在 #1123 上抓出来）。
    total: u64,
}

impl TailBuf {
    fn new() -> Self {
        Self {
            buf: std::collections::VecDeque::with_capacity(STDERR_TAIL_BYTES),
            total: 0,
        }
    }

    /// 追加一段，只保留末尾 [`STDERR_TAIL_BYTES`] 字节。
    fn push(&mut self, chunk: &[u8]) {
        // ⚠️ 累计量在**裁剪之前**加 —— 它数的是「读线程收到过多少」，
        //    不是「缓冲里还剩多少」。
        self.total = self.total.saturating_add(chunk.len() as u64);
        // 先砍掉自己这段里注定留不下的部分 —— chatty server 一次写 64KB 时，
        // 逐字节挤出去等于白干 99%。
        let skip = chunk.len().saturating_sub(STDERR_TAIL_BYTES);
        for &b in &chunk[skip..] {
            if self.buf.len() == STDERR_TAIL_BYTES {
                self.buf.pop_front();
            }
            self.buf.push_back(b);
        }
    }

    /// 当成一行文本取出来。
    ///
    /// ⚠️ **两件必做的事**：
    ///
    /// 1. **从一个字符的起点开始** —— 环形缓冲按字节切，第一字节很可能是个
    ///    UTF-8 续字节（`0b10xxxxxx`）。不从边界起，中文日志的开头就是乱码。
    ///    丢一个字符比 `from_utf8_lossy` 插一个 `�` 好：那是真的少掉半截，
    ///    这是字面上「缓冲从中间开始」。
    /// 2. **压成一行** —— 这串要进错误文案（会被喂回模型）和 jsonl 日志，
    ///    多行在里面既难读也会被转义成 `\n`。` | ` 保留分段感。
    fn text(&self) -> String {
        let bytes: Vec<u8> = self.buf.iter().copied().collect();
        let start = bytes
            .iter()
            .position(|&b| !(0x80..0xC0).contains(&b))
            .unwrap_or(bytes.len());
        let s = String::from_utf8_lossy(&bytes[start..]);
        s.lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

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
    /// ⚠️ 默认 `None`：HTTP 没有子进程可杀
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
    /// - `None` = 没有子进程可杀（HTTP），超时只能放弃等待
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
    /// ⭐ **读线程送上来的行**（#857）。
    ///
    /// 为什么不是直接的 `BufReader`：管道上的 `read_line` **不可取消**，
    /// 同步调它就是「server 不回包 ⇒ 永远不返回」。把它挪到线程里，
    /// 这边就能 `recv_timeout`。线程的退出条件见 [`StdioTransport::spawn_with_timeout`]。
    lines: Receiver<ReadEvent>,
    /// 读线程句柄 —— `Drop` 里 join（只在「进程真收干净了」时）。
    reader_thread: Option<std::thread::JoinHandle<()>>,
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

    /// 一次 `request`（写 + 读）最多等多久 —— **#857 的保险丝**。
    ///
    /// 生产路径恒为 [`STDIO_CALL_TIMEOUT`]；测试可以传小的（`spawn_with_timeout`）。
    /// 语义与「HTTP 的 `timeout_global`」同源：**一次工具调用的上限**。
    call_timeout: std::time::Duration,

    /// 子进程 stderr 的**末尾**（环形缓冲，上限 [`STDERR_TAIL_BYTES`]）。
    ///
    /// 读线程写、[`Self::eof_error`] 读，所以要 `Arc<Mutex<_>>`。
    stderr_tail: std::sync::Arc<std::sync::Mutex<TailBuf>>,

    /// stderr 读线程**读到 EOF** 时发一次。
    ///
    /// 为什么需要它：进程刚写完 stderr 就退时，父进程可能先看到 **stdout** 的
    /// EOF、立刻来取尾巴 —— 那时 stderr 线程还没读完全部字节，
    /// 最有用的**最后几行**反而丢了。这里等的是「读完了」这个**事件**。
    stderr_eof: Receiver<()>,
    stderr_thread: Option<std::thread::JoinHandle<()>>,

    /// 子进程声明的「我打算往 stderr 写多少字节」（#1127）。
    ///
    /// `None` = 没声明（**生产路径就是这样**）—— 此时超时文案不自作主张，
    /// 保持 #1127 之前那句。语义与为什么用 `env` 传见 [`EXPECT_STDERR_BYTES_ENV`]。
    expect_stderr_bytes: Option<u64>,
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

/// 一次 stdio `tools/call` 最多等多久（#857）。
///
/// ## 为什么必须有
///
/// `read_line` 在管道上**没有任何时限**。一个能握手、能 `tools/list`、
/// 但 `tools/call` 永不回包的 server，会让这次调用**永远不返回**
/// （而 `legion_mcp list` 照样 2ms 回、界面一片绿）。
///
/// ## 为什么取这个数
///
/// **跟 [`HTTP_TIMEOUT_GLOBAL`] 同值** —— 不是巧合，是构造性的：
/// 「一次工具调用的上限」应该只有**一个**答案，否则同一个工具换个 transport
/// 就有两套耐心。数值的来源与实测见那个常量的注释。
///
/// ⚠️ 它管的是「**这一次我不等了**」，不是「这个 server 死了」——
/// 超时**不杀进程**（慢 ≠ 死）。迟到的响应靠 JSON-RPC 的 id 配对跳过。
pub const STDIO_CALL_TIMEOUT: std::time::Duration = HTTP_TIMEOUT_GLOBAL;

/// 从**交给子进程的那份** `env` 里读出它声明的 stderr 写入量（#1127）。
///
/// ⚠️ **写错不是 `None`**。一个写坏的声明（`LEGION_EXPECT_STDERR_BYTES=512KB`）
/// 如果静默地当成「没声明」，就恰好重演本单要杀的那个静默失效：
/// 设了、以为生效了、文案里却没有分母，而**没有任何东西报错**。
/// 所以：**没设** ⇒ `None`（合法，生产就是这样）；**设了但读不懂** ⇒ 错误。
fn expected_stderr_bytes(env: &[(String, String)]) -> Result<Option<u64>, McpError> {
    let Some((_, raw)) = env.iter().find(|(k, _)| k == EXPECT_STDERR_BYTES_ENV) else {
        return Ok(None);
    };
    raw.trim().parse::<u64>().map(Some).map_err(|e| {
        McpError::Spawn(format!(
            "{EXPECT_STDERR_BYTES_ENV}={raw:?} 读不懂（{e}）—— 要么写成纯数字，要么整条删掉"
        ))
    })
}

/// 拼超时现场文案（["Self::timeout_scene"] 的纯函数芯）。
///
/// 抽成纯函数**就是为了能被单测直接咬**：真实路径要起子进程、还要让它超时，
/// 把「文案长什么样」跟「怎么撞到超时」绑在一起，就只能测到前者的一小部分。
///
/// ## 两个分支的承诺
///
/// - `expect == None`（**生产**）⇒ 与 #1127 之前**逐字相同**。这是硬约束：
///   这单只给测试加分母，不允许影响生产可观测性。
/// - `expect == Some(n)` ⇒ 带上分母，并**只给能确定的那一句**：
///   `0` 时**不说是产品错**（夹具没写也一样是 `0`），收全了才敢说「慢的是别处」。
fn render_timeout_scene(elapsed_secs: f64, bytes: u64, expect: Option<u64>, how: &str) -> String {
    let Some(expect) = expect else {
        return format!("实等 {elapsed_secs:.3}s；stderr 已收 {bytes} 字节；{how}");
    };
    let verdict = if bytes >= expect {
        "收到的量已不低于声明值 ⇒ 数据收全了，慢的是别处（不是 stderr 管道堵）"
    } else if bytes == 0 {
        "一个字都没进 TailBuf ⇒ 读线程没消费（产品）或夹具没写（装置），两种都还没排除"
    } else {
        "收到了一部分但没到声明值 ⇒ 可能还在灌，也可能中途停了；此刻不下结论"
    };
    format!("实等 {elapsed_secs:.3}s；stderr 已收 {bytes} / 期望 {expect} 字节；{how}；{verdict}")
}

impl StdioTransport {
    /// ⭐ **死因的唯一出口**（2026-11-26）。
    ///
    /// ## 为什么是一个出口
    ///
    /// 原来 `Disconnected` 和 `Eof` 两条读失败的路各自 `?` 出一模一样的一句
    /// `server 关掉了 stdout（进程退了？）`。那两句里有一个**从没被回答过的问号**：
    /// 代码既没查过进程死没死，也没取过退出码，更没读过 stderr。
    ///
    /// 实测（`attach失败_证据链_20261126.md`）那一句能盖住**四种完全不同的病**
    /// —— `uvx` 找不到包 / 下载失败 / 进程自己崩 / 依赖冲突，
    /// 而四种的下一步动作各不相同 ⇒ 一句话盖住四种，等于四种都没说。
    ///
    /// 规则只留一个出口：两条路都走这里，以后改文案只改一处。
    ///
    /// ## 它回答的三件事
    ///
    /// 1. **进程死没死** —— `try_wait()` 是三态的（退出 / 还在 / 查不到），
    ///    「还在但关了 stdout」和「已退出」的下一步动作完全不同，不能混。
    /// 2. **怎么死的** —— 退出码，或者被哪个信号杀的。
    /// 3. **它自己说了什么** —— stderr 尾部（原来这里是彻底的空白）。
    fn eof_error(&mut self) -> McpError {
        // 整条失败文案允许花的总预算（**一个**常量，不叠第二个）。
        let deadline = Instant::now() + STDERR_TAIL_WAIT;

        // ① stdout 关了 ≠ 进程退了。要退的进程在「关 stdout」和「被回收」之间
        //    有一小段路要走，此刻 `try_wait()` 还会说 `Ok(None)` ——
        //    实测满载（91% user）下 20 次里有 5 次正好落在这个窗口里，
        //    于是「进程已崩溃（退出码 3）」被报成「进程还在」，又是两种病说成一种。
        //    ⇒ 等「它被回收」这个**事件**，上界仍是同一个预算。
        //    ⚠️ 轮询不是为了「等够时间」：判据是 `try_wait()` 这个内核事实，
        //       轮询只是 std 没有 `wait_timeout` 的替代。
        let mut status = self.child.try_wait();
        while matches!(status, Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
            status = self.child.try_wait();
        }

        // ② 已退 ⇒ 等 stderr 读线程**读完**（写端已关是必然的，只是可能还差最后几 KB）。
        //    同一条预算的**剩余部分**，不叠加。
        if matches!(status, Ok(Some(_))) {
            let _ = self
                .stderr_eof
                .recv_timeout(deadline.saturating_duration_since(Instant::now()));
        }

        let tail = match self.stderr_tail.lock() {
            Ok(t) => t.text(),
            Err(e) => e.into_inner().text(), // 锁中毒也照样读，别把死因再丢一次
        };

        let how = match status {
            Ok(Some(st)) => format!("进程已退出（{}）", describe_exit(st)),
            Ok(None) => "进程还在（只是 stdout 被关了，它没退出）".to_string(),
            Err(e) => format!("查不到进程状态（{e}）"),
        };

        let msg = if tail.is_empty() {
            format!("server 关掉了 stdout；{how}；stderr 没有输出")
        } else {
            format!("server 关掉了 stdout；{how}；stderr 尾部：{tail}")
        };

        // ③ 日志再落一份 —— 用户看的是日志文件，不是这条错误文案。
        //    （错误文案会喂回模型；日志才是人排查时的入口。）
        tracing::warn!(
            target: "legion::mcp",
            label = %self.label,
            pid = self.child.id(),
            died = %how,
            stderr_tail_bytes = tail.len(),
            "MCP server 的 stdout 关了 —— 死因见上一条字段"
        );

        McpError::Handshake(msg)
    }

    /// 超时那一刻的现场，拼成一段人话（[`Self::read_response`] 的超时文案用它）。
    ///
    /// ## 为什么这三项值得进错误文案
    ///
    /// 「超时了」至少是三种**不同**的病，改之前它们在日志里长得一模一样 ——
    /// 2026-11-27 alex 为了把前两种分开，翻了 4 个 CI run：
    ///
    /// | 病 | 现场长什么样 | 为什么 |
    /// |---|---|---|
    /// | 机器忙 / 冷启动慢 | 累计字节**涨到夹具该写的量**（甚至更多），进程还在 | 读线程读得动，只是慢 |
    /// | drain 线程没读（本仓最怕的那个）| 累计 **`0` 字节**，进程还在 | 数据**从没进过** `TailBuf`，全堆在管道里 —— 管道容量（64KB）是**另一个**量，这个字段看不到 |
    /// | 子进程死了没回包 | **大多数时候到不了这条文案** | 进程死 ⇒ stdout EOF ⇒ `ReadEvent::Eof`／`Disconnected` ⇒ 走 [`Self::eof_error`]（那里有退出码 + stderr 尾部）。只有「它死了但 stdout 还被别人（孙进程）攥着」这种边角才会带着 `Ok(Some(_))` 落到这里 |
    ///
    /// ⚠️ **生产上 `0 字节` 是两种意思**：「没 drain」或「这 server 本来就不打日志」。
    ///    没有基线时分不开 —— 也就是说这张表在生产**只能分「写了很多 vs 没写」**，
    ///    分不了「没写是因为堵了还是本来就安静」。测试里能分，因为夹具已知要写 512KB。
    ///    别把它的价值说得比实际强。
    ///
    /// # #1127：「测试里能分」得先把分母送到父进程手里
    ///
    /// 上面那句「测试里能分」以前是**假的**：夹具知道自己要写 512KB，
    /// 但这个数只写在它自己打的 stderr 文本里，父进程手里只有一个 `total`。
    /// 夹具一旦真的没写（打印失败 / 分支走错），读数也是 `0`——
    /// 与「drain 线程没读」**完全同形**。一个数没有分母就是没有判据。
    ///
    /// ⇒ 子进程通过 [`EXPECT_STDERR_BYTES_ENV`] 声明写入量，这里带上分母，
    ///    并把 `0` 展开成「两种可能都还没排除」，而不是暗示产品坏了。
    ///    没声明的 server（**生产路径**）文案与 #1127 之前逐字相同。
    ///
    /// ⚠️ 只报**累计字节**，不报尾部内容 —— 尾部（2KB）留给 [`Self::eof_error`]。
    ///    这条文案会进模型上下文，超时的时候有用的不是「它说了什么」，
    ///    是「它走到了哪一步」。
    fn timeout_scene(&mut self, started: Instant) -> String {
        let bytes = match self.stderr_tail.lock() {
            Ok(t) => t.total,
            Err(e) => e.into_inner().total, // 锁中毒也别把现场再丢一次
        };
        let how = match self.child.try_wait() {
            Ok(None) => "进程还在".to_string(),
            Ok(Some(st)) => format!("进程已退出（{}）", describe_exit(st)),
            Err(e) => format!("查不到进程状态（{e}）"),
        };
        render_timeout_scene(
            started.elapsed().as_secs_f64(),
            bytes,
            self.expect_stderr_bytes,
            &how,
        )
    }

    /// spawn 一个 server 进程，拿到它的 stdin/stdout。
    ///
    /// ⚠️ `stderr` 的处置见 `spawn_with_timeout`：**收着末尾 2KB + 照旧透传**。
    /// 早先是裸 `inherit`，打包版（没有终端）等于丢掉死因 —— 2026-11-26 改的。
    pub fn spawn(
        command: &str,
        args: &[String],
        env: &[(String, String)],
    ) -> Result<Self, McpError> {
        Self::spawn_with_timeout(command, args, env, STDIO_CALL_TIMEOUT)
    }

    /// 同 [`Self::spawn`]，但**换掉一次调用最多等多久**（测试用）。
    ///
    /// ⚠️ 只有「等多久」可换 —— 进程、进程组、stdin/stdout 的所有权逻辑完全同一份。
    pub fn spawn_with_timeout(
        command: &str,
        args: &[String],
        env: &[(String, String)],
        call_timeout: std::time::Duration,
    ) -> Result<Self, McpError> {
        // ⚠️ #1609：Windows 上 `Command::new("npx")` 走 CreateProcess，只找 `npx.exe`，
        // 不读 PATHEXT ⇒ 只有 `.cmd` 入口的（npx / pnpm / yarn）全是 `program not found`。
        // 先过一道 [`crate::platform::resolve_spawn_command`]：裸名 → PATH 里按
        // `.exe` → `.cmd` → `.bat` 找绝对路径；解析不到原样返回（报错文案不变）。
        // 非 Windows 原样返回，行为不变。
        let program = crate::platform::resolve_spawn_command(command);
        let mut cmd = Command::new(&program);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }

        // ⚠️ #1127：**声明必须在 spawn 之前读**，不是随手放到结构体末尾。
        //
        // 读不懂时要报错（见 [`expected_stderr_bytes`]）。如果那个 `?` 在
        // `cmd.spawn()` 后面，报错时子进程已经起来了 —— 而 `std::process::Child`
        // 的 `Drop` **不杀进程**，于是留下一个没人收的孤儿（两个读线程也一并漏）。
        // 先验后启，错的时候现场干净。
        let expect_stderr_bytes = expected_stderr_bytes(env)?;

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

        // ⭐⭐ **收着 stderr，但不全收**（2026-11-26「死因可见」）
        //
        // 原来是 `Stdio::inherit()`：子进程日志直接进 legion 自己的 stderr。
        // 终端里跑 `npm run dev` 时看得见，**但打包版没有终端** ——
        // ⇒ 用户报「server 起不来」时，uv / node 打的那句原因**一个字都没留下**
        //   （证据：`attach失败_证据链_20261126.md`）。
        //
        // 现在：piped + 一个读线程，只留末尾 [`STDERR_TAIL_BYTES`] 字节；
        // **同时照旧透传**到 legion 的 stderr —— 不把「终端里能看见」改掉。
        //
        // ⚠️ 读线程**必须有**。改成 piped 却没有读线程，管道（64KB）写满之后
        //    子进程会阻塞在 write 上 ⇒ 一个本来能握手的 server 变成永远握不上手，
        //    **比原来的 bug 更糟**。判据：`tests/mcp_death_cause.rs` 里
        //    `往_stderr_灌巨量数据不能把握手堵死`（512KB）那条。
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| McpError::Spawn("拿不到 stderr".into()))?;
        let stderr_tail = std::sync::Arc::new(std::sync::Mutex::new(TailBuf::new()));
        let (stderr_eof_tx, stderr_eof) = std::sync::mpsc::channel::<()>();
        let tail_for_thread = std::sync::Arc::clone(&stderr_tail);
        let stderr_thread = std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut chunk = [0u8; 4096];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => break, // 写端全关了
                    Ok(n) => {
                        if let Ok(mut t) = tail_for_thread.lock() {
                            t.push(&chunk[..n]);
                        }
                        // 照旧让它可见（等价于原来的 inherit）
                        let _ = std::io::stderr().write_all(&chunk[..n]);
                    }
                    Err(_) => break,
                }
            }
            let _ = stderr_eof_tx.send(());
        });

        // ⭐⭐ **把读取挪到自己的线程**（#857）
        //
        // 原来的写法是同步 `read_line`，那是**不可取消**的：
        // server 不回包 ⇒ 这次调用永远不返回，而 `list` 照样 2ms 回（界面一片绿）。
        //
        // 现在：读线程只管把行往上送，**等多久是调用方的事**（`recv_timeout`）。
        // ⇒ 超时既不杀进程（慢 ≠ 死），也不把连接搞废：
        //   迟到的响应还在 channel 里，下一轮按 id 跳过。
        //
        // ⚠️ 线程在两种情况下退出：
        //   1. stdout EOF / 读出错（进程死了）
        //   2. `send` 失败（`Receiver` 被 drop ⇒ 我们这边已经不要了）
        //   第 2 条保证 `Drop` 之后线程不会不死不活地守着一个没人要的管道。
        let (tx, lines) = std::sync::mpsc::channel();
        let reader_thread = std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) => {
                        let _ = tx.send(ReadEvent::Eof);
                        break;
                    }
                    Ok(_) => {
                        if tx.send(ReadEvent::Line(line)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(ReadEvent::ReadErr(e));
                        break;
                    }
                }
            }
        });

        Ok(Self {
            child,
            stdin,
            lines,
            reader_thread: Some(reader_thread),
            label: format!("{command} {}", args.join(" ")),
            group,
            call_timeout,
            stderr_tail,
            stderr_eof,
            stderr_thread: Some(stderr_thread),
            expect_stderr_bytes,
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

    /// 读一条 **id 匹配**的响应；路过的其它消息（notification）**不当响应**。
    ///
    /// ## ⭐ #857：这里**有界**
    ///
    /// 读取发生在**独立线程**里（见 [`Self::spawn_with_timeout`]），本函数只是
    /// `recv_timeout`。超时就返回错误 —— **不杀进程**（慢 ≠ 死），
    /// server 之后送来的那条响应还在 channel 里，下一轮按 id 跳过。
    ///
    /// ⚠️ 预算盖的是**整次** `read_response`（含中途跳过的 notification），
    /// 不是「每读一行重新计时」—— 否则一个每秒推一条通知的 server 能让它永不超时。
    fn read_response(&mut self, want_id: i64) -> Result<Value, McpError> {
        let started = std::time::Instant::now();
        let deadline = started + self.call_timeout;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let ev = match self.lines.recv_timeout(left) {
                Ok(ev) => ev,
                Err(RecvTimeoutError::Timeout) => {
                    // ⭐ 现场三项（实等多久 / stderr 收到多少 / 进程还在不在）。
                    //   没有它们时「机器慢」和「drain 线程没读」在日志里同一句话，
                    //   判的人只能去翻 run（2026-11-27 真翻了 4 个）。
                    let scene = self.timeout_scene(started);
                    tracing::warn!(
                        target: "legion::mcp",
                        label = %self.label,
                        pid = self.child.id(),
                        budget = %fmt_budget(self.call_timeout),
                        scene = %scene,
                        "MCP stdio 一次往返超时 —— 现场见 scene 字段"
                    );
                    return Err(McpError::Timeout {
                        detail: format!(
                            "stdio server 在 {} 内没有回应（{scene}；这次不等了；进程没被杀，下次调用照常发）",
                            fmt_budget(self.call_timeout)
                        ),
                        // 传输层只管一次往返 —— 连了几次它不知道，由 manager 那一个出口补（#1005）
                        streak: None,
                    });
                }
                // 读线程没了 ⇒ 它把 stdout 关了 / 自己退了 —— 死因走出口问
                Err(RecvTimeoutError::Disconnected) => return Err(self.eof_error()),
            };
            let line = match ev {
                ReadEvent::Line(l) => l,
                ReadEvent::Eof => return Err(self.eof_error()),
                ReadEvent::ReadErr(e) => {
                    return Err(McpError::Transport(format!("读管道失败：{e}")))
                }
            };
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
            //    或**上一轮超时放弃后迟到的那条响应**。都不消费，继续等我们的那条。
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

        // ⭐ #857：读线程的收尾。
        //
        // 正常路径：进程被收了 ⇒ stdout 关了 ⇒ 线程读到 EOF 自己退 ⇒ join 立刻返回。
        // ⚠️ **异常路径不能 join**：`StillRunning` 意味着进程没收干净、stdout 可能还开着，
        //    那时线程还阻塞在 `read_line` 里，join 会把这个 `Drop` **永久卡住** ——
        //    那比原来的 bug 更糟（原来卡的只是调用方，现在连卸都卸不掉）。
        //    所以那边直接 detach：`self.lines` 随后被 drop ⇒ 线程下次 `send` 失败就退。
        if outcome != crate::spawn::ReapOutcome::StillRunning {
            if let Some(h) = self.reader_thread.take() {
                let _ = h.join();
            }
            // stderr 读线程同理：进程收干净了 ⇒ 写端全关 ⇒ 它必然读到 EOF 自己退。
            // `StillRunning` 时它可能还阻塞在 read 上，join 会把 Drop 卡死 ——
            // 那和上面 reader_thread 是同一个理由，不是两套规则。
            if let Some(h) = self.stderr_thread.take() {
                let _ = h.join();
            }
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
/// ## 这个数是怎么定的（实测，不是拍的）
///
/// 判据只有一条：**真实最长的那些工具调用要多久**。2026-11-27 真跑（#832；
/// 两侧都量过：经 magpie 网关 / 直连 deepseek，墙钟，不是服务端自报）：
///
/// | 量 | 值 |
/// |---|---|
/// | 现有最慢的一类工具（`scan_website` 真去抓网站）| 5.9s / 10.2s（2026-11-22）|
/// | gitea 的读写类工具 | 亚秒 ~ 几秒 |
/// | `deepseek_ocr`：200 页扫件（42 MB）**直连** | 35.9s |
/// | `deepseek_ocr`：200 页密集标注图（33 MB）**直连** | 39.2s |
/// | `deepseek_ocr`：160 页密集标注图（41 MB）**直连** | **46.5s** |
/// | `deepseek_ocr`：600 页文字版 PDF（7.1 MB）**直连** | 44.2s |
///
/// ⇒ 最慢的真样本是 **46.5s**（一份 160 页的密集标注 PDF）。120s 是它的 **2.6 倍**。
///
/// ## ⚠️ 两条墙不在本仓库里，别把它们的账记到这个常量上（2026-11-27 实测）
///
/// 1. 经 magpie 网关那条路，**50.005s** 就被 magpie 掐断（文案是它自己写的：
///    「it didn't answer in 50s」）。走那条路的 OCR **永远轮不到**我们这个预算。
///    ⚠️ 只核到「**配置面没有旋钮**」这一层：`library.json` / `mcp-hub-servers.json` /
///    `settings.json` 里都找不到这个数的出处。**「找不到旋钮」≠「确认不可配」** ——
///    它可能是内置常量、也可能写死在某个插件里（`plugin-host/host-*.js` 也没有）。
///    要在那条路上说话，得去 magpie 那边查；或者把这个 server 直连装进 legion
///    （实测直连比经网关快约 3 倍）。
/// 2. DeepSeek 网关对上传体积有上限（42.3 MB 过 / 65.1 MB `413 Request Entity
///    Too Large`），实测吞吐 ≈ 0.86–1.18 MB/s ⇒ **图片型 PDF 一次最多一分钟**。
///
/// ## ⚠️⚠️ 「没改成 300」≠「OCR 没问题了」—— 问题换了地方，不是消失了
///
/// 原来的担忧是「120 < OCR 的 180s ⇒ 大 PDF 会被掐断」。那个 **180s 没有人量过**：
/// 它最早出现在 #812 判据 1 的括号里（adai 写的，他自己在 #812 也划了界说没核实），
/// #832 引它时写成了「#756 报告」，而 #756 本体是《MCP-Tasks 接入评估》——
/// 两头都没有一手来源。不是「转述了三手」，是**一开始就没人量过**。
/// 2026-11-27 量完：这类活儿在我们能构造的输入里最慢 46.5s（见上表）。
///
/// 但 **今天的大 PDF OCR 仍然会断**，断在：
///
///   - **magpie 的 50s**（走网关那条路）—— 见下面第 1 条墙；
///   - **DeepSeek 网关的 413**（约 50 MB 以上）—— 见第 2 条墙。
///
/// 两条都不在 legion 里，也都不是这个常量能修的。⇒ 谁要回答「OCR 到底通不通」，
/// 先看**它走哪条路、文件多大**，别来看这个数。
///
/// 谁要重新回答「这个值够不够」，跑 `tests/mcp_real_long_call.rs`
/// （真机、`#[ignore]`，文件头有命令），拿一份真文件量一次 —— 一分钟出结论。
///
/// 而且这个值变大不是没代价：一个**僵死**的 server 进程还活着，调用会一直耗到预算
/// 才把错误报上来（#1005 之后错误里带「连续第几次」）。#831 拆锁之后它只占它自己
/// （`list` 照常 2ms），但**这一次调用的调用方**是实打实多等。
///
/// ⚠️ **stdio 也用它**（#857 之后）：`STDIO_CALL_TIMEOUT` 直接取这个值。
/// 不是巧合，是「一次工具调用的上限」只该有**一个**答案 —— 否则同一个工具换个
/// transport 就有两套耐心。
///
/// 但 **stdio 的实现手段完全不同**：HTTP 是 per-request 覆盖 `ureq` 的超时，
/// 请求还能被真的取消；stdio 的管道 `read_line` 阻塞且不可取消，
/// 所以那边把**读**挪进独立线程、主线程 `recv_timeout` ——
/// 超时只是「这次我不等了」，**进程照跑、迟到的响应按 id 跳过**。
/// 详见 [`STDIO_CALL_TIMEOUT`]。
pub const HTTP_TIMEOUT_GLOBAL: Duration = Duration::from_secs(120);

/// 建连（TCP + TLS 握手）的上限。
///
/// 单独设的理由：**连接失败该快**。没有它的话，一个连不上的地址要等 OS 的
/// TCP 超时或上面那个 120s 才报错，而且报出来是「超时」——
/// 用户会以为「server 慢」，实际是「根本连不上」。
/// 两者下一步动作不同：前者等，后者查地址/网络。
pub const HTTP_TIMEOUT_CONNECT: Duration = Duration::from_secs(10);

/// DNS 解析的上限。
///
/// 单独设的理由：DNS 是**建连的第一步**，可它卡住时的症状和「server 慢」
/// 长得一模一样 —— 用户会去**等**，而该做的是**改地址**。这正是 #812 要修的那件事。
///
/// 不设的话（2026-11-23 实测）解析会一路吃到 `timeout_global`：
/// 报出来是「请求超时：…server 没回完响应（卡在「global」）」——
/// 而那一刻**根本没连上任何 server**。
///
/// 10s 的理由：公共 DNS（含 DoH 回退）最慢的一次实测远不到它，
/// 而它又远小于 120s —— 卡住的解析不会拖住那把全局 MCP 锁。
pub const HTTP_TIMEOUT_RESOLVE: Duration = Duration::from_secs(10);

/// dgc 自营 MCP 的自定义鉴权头名（#1657，煊拍板定值，issue 评论 25589）。
///
/// ⚠️ 这是**跨版本契约**：已装客户端都发这个名字，dgc 侧 `get_principal` 读它，
/// 改名要改所有已装客户端。匹配时按 HTTP 头名大小写不敏感（`eq_ignore_ascii_case`），
/// 但源码 / 文档里写出来的字面量**只此一处**。
pub const DGC_CREDENTIAL_HEADER: &str = "X-DGC-Credential";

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
    /// ⭐ OAuth 的活 token（#1058 阶段 2）—— `None` = 这个 server 不走 OAuth。
    ///
    /// ⚠️ **不能把 token 拼进 `headers`**：那份是构造时拷的定值，而 OAuth 的
    /// token 会在**一次连接期间**变（刷新）。拼进去的后果是「刷新成功了，
    /// 但这条连接还在用旧的那把」—— 日志上写着刷新成功，行为上一直 401。
    /// ⇒ 存**句柄**，每次发请求现读（[`Self::apply_headers`]）。
    auth: Option<Arc<crate::mcp::oauth::session::OAuthSession>>,
    /// ⭐ dgc 自营 MCP 的现取凭据（#1657）。走 `X-DGC-Credential`，跟 `auth` 那条
    /// OAuth 的 `Authorization` **互不相干** —— `post()` 里 401→refresh→重发 的专属
    /// 逻辑保持原样，dgc 这条独立注入。`None` = 这个 server 不用 dgc 凭据。
    ///
    /// 同样是**句柄现读**：dgc 的 access_token 会在一次连接期间刷新，不能拼进
    /// 构造时的 `headers`（那是定值，刷新后这条连接会一直用旧票）。
    credential: Option<Arc<dyn BearerSource>>,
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
        Self::with_resolver(
            url,
            headers,
            timeout,
            ureq::unversioned::resolver::DefaultResolver::default(),
        )
    }

    /// 同 [`Self::with_timeout`]，但**换掉 DNS 解析器**。
    ///
    /// 存在的理由只有一个：让「DNS 慢」成为**可确定性复现**的事。
    /// 真 DNS 在容器里偶尔慢过 800ms（2026-11-23，CI 红了一次），
    /// 靠它来验「慢解析会报什么」等于**每次都在赌运气**；
    /// 注入一个会卡住的 resolver，这条路径就变成毫秒级、零网络的必跑用例。
    ///
    /// ⚠️ 用的是 `ureq::unversioned::*` —— 上游明说这些类型不保证 semver
    /// （minor 版本可能破坏）。只在测试路径与这里用，`cargo test` 会在升级时当场报错。
    fn with_resolver(
        url: &str,
        headers: Vec<(String, String)>,
        timeout: Option<Duration>,
        resolver: impl ureq::unversioned::resolver::Resolver,
    ) -> Self {
        // ⚠️ 三个预算的关系（#888）：
        //
        //    resolve **严格**小于 global —— 不是「差不多」：
        //      ureq 的 `next_timeout` 在多个 deadline 下取**最早到期**的，相等时取候选序列
        //      里的**第一个**，而序列是 `[Resolve, Global, PerCall]`（`ureq/timings.rs` 的
        //      `timeouts_to_check`）。2026-11-23 实测过：把这里改成 `min(10s, t)`（相等）
        //      测试也是绿的 —— 也就是说当前版本下相等碰巧也走 Resolve。
        //      但这是**上游实现细节**，不是文档承诺；`t / 2` 让它不必赌。
        //    connect = min(10s, t) —— 建连超时不能比端到端还长（否则短超时被突破）。
        //    `None`（永不超时）时三个都不设。
        let connect = timeout.map(|t| HTTP_TIMEOUT_CONNECT.min(t));
        let resolve = timeout.map(|t| HTTP_TIMEOUT_RESOLVE.min(t / 2));
        let agent: ureq::Agent = ureq::Agent::with_parts(
            ureq::Agent::config_builder()
                .timeout_global(timeout)
                .timeout_connect(connect)
                .timeout_resolve(resolve)
                // ⚠️ **必须关掉**（#1058 阶段 0）：默认 `true` 时非 2xx 直接变成
                //    `ureq::Error::StatusCode(code)`，而那个错误**不带任何响应头** ⇒
                //    读不到 `WWW-Authenticate`，也就永远分不清「要登录」和「header 填错」。
                //    关掉之后状态码由 `post()` 自己判（见那里的说明）。
                .http_status_as_error(false)
                .build(),
            ureq::unversioned::transport::DefaultConnector::default(),
            resolver,
        );
        Self {
            url: url.to_string(),
            headers,
            session: None,
            agent,
            timeout,
            auth: None,
            credential: None,
        }
    }

    /// 挂上 OAuth 会话（builder）—— 让这条连接能带 Bearer、并在 401 时刷新一次。
    pub fn with_auth(
        mut self,
        auth: Option<Arc<crate::mcp::oauth::session::OAuthSession>>,
    ) -> Self {
        self.auth = auth;
        self
    }

    /// 挂上 dgc 现取凭据（builder）—— 让这条连接用 [`DGC_CREDENTIAL_HEADER`] 注入 fresh token。
    ///
    /// ⚠️ 跟 [`Self::with_auth`] 是两条独立的头：OAuth 仍走 `Authorization`，dgc 走自定义头。
    pub fn with_credential(mut self, credential: Option<Arc<dyn BearerSource>>) -> Self {
        self.credential = credential;
        self
    }

    /// 发给 server 的公共头。
    ///
    /// ⚠️ `Accept` **两个都要写**（实测：只写 `application/json` 会被拒）——
    /// 协议允许 server 用 SSE 回，所以客户端得说"我都接"。
    ///
    /// 泛型 `B`：`ureq` 的 `RequestBuilder` 是 typestate 的
    /// （`post()` 给 `RequestBuilder<WithBody>`）；`header()` 返回 `Self` ⇒ 泛型能穿过去。
    ///
    /// # ⚠️ 返回 `Result`（#1657 ①）
    ///
    /// dgc 凭据取不到时**必须在这里失败**，绝不能退化成「不带头照发」——
    /// 那会变成匿名请求 ⇒ 服务端 401 ⇒ 用户一头雾水（他明明登录了）。
    /// 调用方 [`Self::post_once`] 拿到 `Err` 后**一次都不发**。
    fn apply_headers<B>(
        &self,
        req: ureq::RequestBuilder<B>,
    ) -> Result<ureq::RequestBuilder<B>, McpError> {
        let mut req = req
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");

        // ── OAuth：现读 Bearer（#1058 专属逻辑，一字不改）──
        // 同时挡住一条隐蔽的错：配置里手写了 `Authorization`，这里再叠一个 ⇒ 两个头。
        // 判据用「这次**确实注入了**」（见下面 for 循环），不是「有源」—— Exactly
        // leevirs ④：有源但 bearer 拿不到时不该把手写头也吞掉。
        let oauth_injected = if let Some(token) = self.auth.as_ref().and_then(|a| a.bearer()) {
            req = req.header("Authorization", &format!("Bearer {token}"));
            true
        } else {
            false
        };

        // ── dgc：现读 X-DGC-Credential（#1657，跟 OAuth 两条头互不相干）──
        let dgc_injected = match self.credential.as_ref() {
            Some(source) => match source.bearer() {
                // 三态之一：拿到票 ⇒ 注入头，这次确实注入了。
                Ok(Some(token)) => {
                    req = req.header(DGC_CREDENTIAL_HEADER, &token);
                    true
                }
                // 三态之二：源主动选择匿名 ⇒ 不注入，也不吞掉配置里手写的同名头。
                Ok(None) => false,
                // 三态之三：取票失败 ⇒ **发请求前**失败（文案见 credential_failure）。
                Err(e) => return Err(Self::credential_failure(&e)),
            },
            None => false,
        };

        for (k, v) in &self.headers {
            // ⭐ 判据是「这次确实注入了这个头」，不是「有源」
            //    （leevirs 评审信第 ④ 条 / issue 评论 25585「还有几件小的」那条）。
            //    头名字符串只留一处：OAuth 的字面量还是 "authorization"（那是 OAuth 的，
            //    不归本 issue 改），dgc 的走常量。
            if oauth_injected && k.eq_ignore_ascii_case("authorization") {
                continue;
            }
            if dgc_injected && k.eq_ignore_ascii_case(DGC_CREDENTIAL_HEADER) {
                continue;
            }
            req = req.header(k, v);
        }
        if let Some(s) = &self.session {
            req = req.header("mcp-session-id", s);
        }
        Ok(req)
    }

    /// 取 dgc 凭据失败的定稿文案（#1657 待定死那条，cet 定稿）。
    ///
    /// 判据（leevirs 25585 ② + 煊）：让用户看懂「请重新登录」这层意思，且**绝不说成
    /// 「请连 OAuth」**——用 [`McpError::Transport`] 而不是 `NeedsAuth`，否则面板会画
    /// 一个不存在的 OAuth「连接」按钮（③）。同时明确「请求没发出」，免得用户以为是
    /// server 挂了。`CredentialError` 的两种变体文案都带上去，不丢原始原因。
    fn credential_failure(e: &CredentialError) -> McpError {
        McpError::Transport(format!(
            "这个 MCP 需要 DGC 登录凭据，但现在取不到：{e}。请求没有发出（不是匿名 401）。\
             请到设置页重新登录 DGC 账号后重试；确认已登录仍报则是服务/网络问题，稍后再试。"
        ))
    }

    /// 「全局凭据槽没装」的文案（#1657，leevirs 25599 留的尾巴）。
    ///
    /// ⚠️ **不能复用 [`Self::credential_failure`]**：那条是「源在、这一次取票失败」，
    /// 「到设置页重新登录」是正解；这条是「这个构建压根没装配 DGC 凭据源」——
    /// 最常见的原因是开发/测试构建没有 `DGC_BASE_URL` ⇒ `DgcAccount::from_env()` 失败
    /// ⇒ 槽从头没装（见 `main.rs` 的账户装配块）。把他指去「设置页重新登录」等于
    /// 指去登录一个这个构建里根本不存在的 DGC 账号。
    ///
    /// 仍用 [`McpError::Transport`]（不是 `NeedsAuth`）：不画那个不存在的 OAuth 按钮。
    fn credential_slot_missing() -> McpError {
        McpError::Transport(
            "这个 MCP 需要 DGC 登录凭据，但这个构建没有装配 DGC 凭据源（没接上 DGC 账号），\
             请求没有发出（不是匿名 401）。多为开发/测试构建（没有 DGC_BASE_URL）——\
             换用正式安装版并登录 DGC 账号后再连；正式版仍报请看启动日志里 [account] 那行。"
                .to_string(),
        )
    }

    /// dgc 连接被服务端 401 拒了的文案（#1657 ③）。
    ///
    /// 用 [`McpError::Transport`] 而非 `NeedsAuth`：告诉用户「登录态可能对不上了，
    /// 去重新登录 DGC」，而不是把他引去点那个不存在的 OAuth「连接」按钮。
    fn dgc_rejected_message(code: u16) -> McpError {
        McpError::Transport(format!(
            "HTTP {code}：DGC 凭据被这个 MCP server 拒绝了。多半是登录态失效了——\
             请到设置页重新登录 DGC 账号后重试（这不是 OAuth 授权入口）。"
        ))
    }

    /// 发一次，**带一层 OAuth 刷新**（#1058 阶段 2）。
    ///
    /// # ⚠️ 只重试**一次**，且只认 401
    ///
    /// 写成循环的后果很具体：一个总回 401 的 server（token 被吊销、或它压根
    /// 不认 OAuth）会变成**每次调用都刷一次 token、再 401 一次** ——
    /// 对授权服务器是一串无效刷新，对我们是从不返回。
    ///
    /// ⇒ `retried` 不存在，因为这里**根本不复用这条路**：刷新之后直接调
    /// [`Self::post_once`]，它再 401 就把那个 401 原样交上去。
    ///
    /// # ⚠️ 刷新失败要说清「刷新失败」，不能报回原来那个 401
    ///
    /// 两者下一步动作不同：401 ⇒ 重新授权；刷新失败（网络 / AS 挂了）⇒ 等一下再试。
    /// 报成 401 会让人去重新点登录，而真正的问题是连不上授权服务器。
    fn post(&mut self, body: &Value) -> Result<(Option<String>, String), McpError> {
        let (code, err) = match self.post_once(body, false) {
            Ok(v) => return Ok(v),
            Err((code, err)) => (code, err),
        };
        // ⚠️ **触发条件是「401 且我们手里有授权记录」，不是「错误是 NeedsAuth」**。
        //
        //    第一版写成认 `NeedsAuth` 变体，于是漏掉了一整类真 server：
        //    阶段 0 定的口径是「挑战头没带 `resource_metadata` ⇒ 不算登录挑战」
        //    （有道理：说「要登录」却拿不出入口，等于把人推去找一个不存在的按钮）。
        //    但一条 token 过期的 401 完全可能只回 `Bearer error="invalid_token"` ——
        //    那时我们**本来就知道**自己在走 OAuth 流程、手里有 refresh token，
        //    却因为它在错误类型上落到了 `Transport` 而不去刷新。
        //    症状：token 一过期就永远 401，用户被要求「重新登录」。
        let Some(auth) = self.auth.clone().filter(|_| code == 401) else {
            return Err(err);
        };

        match auth.refresh_now() {
            // 刷新成功 ⇒ 重发**一次**。它再 401 就把那个 401 原样交上去（不再递归）。
            Ok(()) => self.post_once(body, true).map_err(|(_, e)| e),
            Err(e) => Err(McpError::NeedsAuth {
                resource_metadata: String::new(),
                detail: format!(
                    "{err}\n\n（我们手里有授权记录，试着刷新它，但刷新失败了：{e}。\
                     这是**刷新**这一路的问题，不是「你还没登录」——{}）",
                    e.advice()
                ),
            }),
        }
    }

    /// 真发那一次请求（不刷新、不重试）。
    ///
    /// 错误额外带上**状态码** —— 因为「要不要刷新」只看 401 这一次判断，
    /// 而错误类型里「401 但是挑战头没入口」会退化成 `Transport`（不是 `NeedsAuth`）。
    /// 用类型表达不了「真的是 401」，那就把码带出来。
    ///
    /// # ⭐ `after_refresh` 是审计用的（#1237 ①）
    ///
    /// `false` = 本次调用里的**第一次**尝试；`true` = 刷新之后的**重发**。
    /// 两者在日志里必须能分开 —— 把「正常的刷新前奏」和「刷新过了还是不认」
    /// 压成同一条，读日志的人就会把前者当成后者（而它们下一步动作相反）。
    /// 它**不参与任何控制流**：只传±日志。
    fn post_once(
        &mut self,
        body: &Value,
        after_refresh: bool,
    ) -> Result<(Option<String>, String), (u16, McpError)> {
        // ⚠️ `self.agent.post()`，不是 `ureq::post()` —— 后者走全局默认 agent，
        //    配不了 timeout（#812）。
        // ⚠️ 凭据取不到 ⇒ 这里就返回，**一次请求都不发**（#1657 ①）。
        //    code=0 表示「没走到 HTTP」——post() 的 401 刷新分支不会误触发。
        let req = self
            .apply_headers(self.agent.post(&self.url))
            .map_err(|e| (0, e))?;
        let mut res = req
            .send(body.to_string().as_str())
            .map_err(|e| (0, self.classify(e)))?;

        // 非 2xx：原来由 `ureq` 抛 `Error::StatusCode(code)`，但那个错误里
        // **没有响应头**，`WWW-Authenticate` 就到不了我们手上（#1058）。
        // ⇒ 关掉 `http_status_as_error` 后在这里自己判，错误文案一字不改地
        //   交给 `status_error`（它只在认得出登录挑战时才换说法）。
        //
        // ⚠️ 这条分支**不读 body**：一个 401 的 body 完全可能永不结束，
        //    读它会把「要登录」拖成「请求超时」—— 又是归错因。
        let code = res.status().as_u16();
        if !(200..300).contains(&code) {
            let www = res
                .headers()
                .get("www-authenticate")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);

            // ⭐ 审计：**只对 401 记**。这是鉴权那本账；500 / 403 有自己的错误链，
            //    混进来会让「这条日志说明登录有问题」这个读法失效。
            //
            // ⚠️ 审计只属于 OAuth（#1237 ①）—— dgc 这条连接没有 OAuth 会话，
            //    `audit_rejected` 内部会自己 `return`（见那里的 `let Some(auth) else`）。
            if code == 401 {
                self.audit_rejected(www.as_deref(), code, after_refresh);
            }

            // ⭐⭐ #1657 ③：dgc 注入的连接收到 401 时，**即使挑战头带 resource_metadata
            //    也不许落 NeedsAuth** —— 那会让面板画「连接」按钮走 OAuth 授权，
            //    而 dgc 自营 MCP 根本没有那条 OAuth 入口（不存在的按钮）。
            //    分叉按「这条路挂了 dgc 凭据」判定，不碰 OAuth 那条 status_error。
            //    （ten 侧约定 dgc 401 不回 resource_metadata；这条是 transport 侧双保险。）
            if code == 401 && self.credential.is_some() {
                return Err((code, Self::dgc_rejected_message(code)));
            }
            return Err((code, Self::status_error(code, www.as_deref())));
        }

        let sid = res
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let text = res
            .body_mut()
            .read_to_string()
            .map_err(|e| (0, self.classify(e)))?;
        Ok((sid, text))
    }

    /// 审计一条「带票的请求被 401 拒了」（#1237 ①）。
    ///
    /// ⚠️ **只从 [`Self::post_once`] 里调** —— 那里是唯一同时握着 `code`、
    /// `WWW-Authenticate` 和会话句柄的地方。若放到 [`Self::post`] 里，`www` 已经
    /// 被 `status_error` 吃掉了（那边只把「要登录」变成错误类型，不往外带货）。
    ///
    /// ⚠️ **没挂 OAuth 会话就不记**：那不是「登录出了问题」，是「这里压根没有登录这回事」
    /// （手填 token / 无鉴权的 server）。混进同一本账会让「有这条日志 ⇒ 得查登录」失效。
    fn audit_rejected(&self, www: Option<&str>, code: u16, after_refresh: bool) {
        use crate::mcp::oauth::audit::{self, Audit};

        let Some(auth) = self.auth.as_ref() else {
            return;
        };
        audit::emit(&Audit::Rejected {
            server: auth.server_id().to_string(),
            // ⚠️ 现读 `bearer()`：`apply_headers` 也是现读，两处读到的是同一把。
            //    若改成「构造时缓存一份」，「带了票与否」就会跟实际发出去的不一致。
            bearer: audit::mark_bearer(auth.bearer().as_deref()),
            client: audit::mark_client(Some(auth.client_id())),
            http: code,
            challenge: www.and_then(audit::challenge_error),
            after_refresh,
        });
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
            ureq::Error::Timeout(which) => McpError::Timeout {
                detail: format!(
                    "请求超时：{} 内 server 没回完响应（卡在「{}」）—— \n\
                     它接受了连接但不回包，或者这个工具本身就跑了这么久。\n\
                     ⚠️ 超时 ≠ 它没执行：写操作请先确认结果再重试",
                    self.timeout_desc(),
                    which
                ),
                // 同上：HTTP 传输层也不持有「连续几次」
                streak: None,
            },

            // ——— 「server 回了，但是个错」———
            //
            // ⚠️ 走正常路径时**这里到不了**：`http_status_as_error(false)` 之后
            //    状态码由 `post()` 自己判（#1058 阶段 0，因为它要读响应头）。
            //    留着是防有人把那行配置改回去 —— 那时候 4xx/5xx 会掉进下面
            //    「发不出去 / 连不上」的兜底，文案就错了。
            ureq::Error::StatusCode(code) => McpError::Transport(Self::plain_status_message(code)),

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

    /// 「server 回了个错状态码」的**基准文案** —— 认不出登录挑战时就是说这句。
    ///
    /// 单独抽出来是因为它现在有两个出口（`post()` 与 `classify`），
    /// 两处各写一份迟早漂。
    fn plain_status_message(code: u16) -> String {
        format!("HTTP {code}：地址通了，server 拒了这个请求（这个码不是超时，是它回的）")
    }

    /// 把一个非 2xx 响应翻成**能决定下一步动作**的话（#1058 阶段 0）。
    ///
    /// ## 它解决的那个坑
    ///
    /// 401 原来只有一句话，而它其实是**四种不同的处境**：
    ///
    /// | 真实原因 | 该做什么 |
    /// |---|---|
    /// | 从没登录过（这 server 走 OAuth） | 去登录 |
    /// | 登录过期了 | 重新登录 |
    /// | header 名写错 | 改 header |
    /// | header 值写错 | 换值 |
    ///
    /// 协议把「该去哪登录」写在 `WWW-Authenticate` 里（RFC 9728 的
    /// `Bearer resource_metadata="…"`）。读到它 ⇒ 这是登录挑战，说「需要登录」
    /// 并把那个地址带出来；**读不到/认不出 ⇒ 老实退回基准文案**，不猜。
    ///
    /// ⚠️ 只有「Bearer **且** 带 resource_metadata」才改说法。见测试
    /// `http_401_挑战头里没有资源元数据_也退回原文案`：`Bearer realm="x"` 不是登录挑战。
    ///
    /// ⚠️ **阶段 0.5 起返回 [`McpError::NeedsAuth`]，不再是 `Transport`** ——
    /// 文案一字不改（还是下面那段），但带着 `resource_metadata` 这个**数据**
    /// 一起走，让上层能 `matches!` 而不是 `contains("需要登录")`。
    fn status_error(code: u16, www_authenticate: Option<&str>) -> McpError {
        if code == 401 {
            if let Some(prm) = www_authenticate.and_then(prm_url_from_www_authenticate) {
                // ⚠️ 文案要**能照着做**：说清楚是什么问题（登录）、入口在哪（prm）、
                //    以及**现在该怎么办** —— 三件缺一件，用户就得自己猜。
                //
                // ⚠️ 这里以前写的是「legion 还没接 OAuth，只能手动去拿 token 填进
                //    headers」—— **2026-11-29 起那是错的**（3a-1/3a-2 合了，界面
                //    上已经有「连接」按钮）。而错的方向很贵：它会把人引到
                //    手拼 token 那条路，而手拼的票**会过期、没人能刷新**。
                let mut msg = String::from(
                    "HTTP 401：这个 server **需要登录**才能用（它自己在 WWW-Authenticate 里这么说的）",
                );
                msg.push_str(&format!("\n登录入口（RFC 9728 受保护资源元数据）：{prm}"));
                msg.push_str("\n所以不是「地址写错了」。多半是从没登录过，或者登录过期了。");
                msg.push_str(
                    "\n→ 在 legion 的 MCP 面板里点「连接」，用系统浏览器走一次 OAuth 就行。\
                     \n  **不要手拼 token 塞进 headers** —— 会过期，而且我们没办法帮你刷新。",
                );
                return McpError::NeedsAuth {
                    resource_metadata: prm,
                    detail: msg,
                };
            }
        }
        McpError::Transport(Self::plain_status_message(code))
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

/// 从 `WWW-Authenticate` 里抠出 RFC 9728 的受保护资源元数据地址（#1058）。
///
/// 认的形状（大小写不敏感，值可带引号可不带 —— RFC 7235 的 auth-param 两种都合法）：
///
/// ```text
/// Bearer resource_metadata="https://example.com/.well-known/oauth-protected-resource"
/// bearer resource_metadata=https://example.com/.well-known/oauth-protected-resource
/// ```
///
/// **认不出就返回 `None`**，绝不猜：
/// - `Basic realm="x"` —— 不是 OAuth 那次挑战
/// - `Bearer realm="x"` —— 是 Bearer，但没给登录入口（老实现可能这样），
///   说「需要登录」却拿不出地址，等于把人推去自己找
///
/// ⚠️ 只取第一个 `resource_metadata`；多个挑战（按逗号分隔的多段）里
/// 后面那段不认 —— 真实 server 的 401 都只发一个 Bearer 挑战，
/// 认多了反而会挑一个错的地址给用户。
fn prm_url_from_www_authenticate(h: &str) -> Option<String> {
    // `to_ascii_lowercase` 只改 ASCII 字节、不改变长度 ⇒ 拿它的下标去切原文是安全的。
    let lower = h.to_ascii_lowercase();
    if !lower.trim_start().starts_with("bearer") {
        return None;
    }
    const KEY: &str = "resource_metadata";
    let idx = lower.find(KEY)?;
    let rest = h[idx + KEY.len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let val = if let Some(q) = rest.strip_prefix('"') {
        q.split('"').next()?
    } else {
        rest.split(|c: char| c == ',' || c.is_whitespace()).next()?
    };
    let val = val.trim();
    (!val.is_empty()).then(|| val.to_string())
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
        //
        // ⚠️ 202 是 2xx，`post()` 现在**正常返回 `Ok`**，所以这里不必再特判。
        //    （#1058 阶段 0 之前这里有一句 `Err(w) if w.contains("202") => Ok(())`，
        //     那是 `ureq` 把 202 当错误抛出来的补丁。关掉 `http_status_as_error`
        //     之后它永远进不来，却仍然会把「**任何**文案里带 202 的真错误」当成成功 ——
        //     一个只在别处出错时才隐身的假绿灯。摘掉，由
        //     `notify_收到_202_没有_body_也算成功` 守着 202 这条路。）
        self.post(&body).map(|_| ())
    }

    fn describe(&self) -> String {
        format!("http({})", self.url)
    }
}

/// 从配置建一条传输。
pub fn from_config(cfg: &McpTransport) -> Result<Box<dyn Transport>, McpError> {
    from_config_with_timeout(cfg, STDIO_CALL_TIMEOUT)
}

/// 从一个 **server 配置**建传输 —— 比 [`from_config`] 多一件事：把 OAuth 会话挂上去。
///
/// # 为什么需要单独一个函数（而不是给 `from_config` 加参数）
///
/// `from_config` 收的是 [`McpTransport`]（"怎么连"），而 OAuth 的 token 归属
/// 取决于 [`McpServerConfig::id`] 和 `owner` —— 那两个字段在上层。
/// 硬塞进 `McpTransport` 等于把「这个 server 是谁的」搬进传输层，层次就乱了。
///
/// # ⚠️ 凭据文件坏了要**报错**，不能当成「没有 OAuth」
///
/// 退化成 `None` 的后果：不带 Bearer ⇒ 401 ⇒ 界面说「要登录」⇒ 用户重新授权，
/// 而真相（文件被截断 / 权限不对）一次都没说出来。
pub fn from_server_config(
    server: &crate::domain::mcp::McpServerConfig,
    stdio_call_timeout: Duration,
) -> Result<Box<dyn Transport>, McpError> {
    from_server_config_with_roots(server, &crate::paths::Roots::detect(), stdio_call_timeout)
}

/// 同 [`from_server_config`]，但**数据根由外面给**。
///
/// ⚠️ 存在的理由跟 `secrets::resolve_with_roots` 一模一样：
/// **测试不该读用户真实的 `~/.legion`** —— 否则「你机器上有没有那个文件」
/// 会决定一条判据红不红，而且会往真实目录里写东西。
pub fn from_server_config_with_roots(
    server: &crate::domain::mcp::McpServerConfig,
    roots: &crate::paths::Roots,
    stdio_call_timeout: Duration,
) -> Result<Box<dyn Transport>, McpError> {
    let auth = crate::mcp::oauth::session::OAuthSession::load(roots, server).map_err(|e| {
        McpError::Transport(format!(
            "server「{}」的 OAuth 凭据读不出来（{}）：{e}",
            server.id,
            e.advice()
        ))
    })?;

    match &server.transport {
        McpTransport::Http { url, headers } => {
            let mut t = HttpTransport::new(url, headers.clone()).with_auth(auth);
            // ⭐⭐ #1657 ④：只有标了 dgc 的 server 才去槽里取凭据。
            //    不是「槽里有东西就发」—— 用户装个第三方 http MCP 也装了 dgc 槽时，
            //    绝不能把登录凭据发给它（leevirs 25590 ②）。
            if server.dgc_credential {
                // 槽没装 ⇒ 发请求前就失败，绝不退化成匿名 401（③）。
                // ⚠️ 走「槽没装」自己的文案，不是「取票失败」那条（#1657 尾巴，leevirs 25599）。
                let src = crate::credentials::current_bearer_source()
                    .ok_or_else(HttpTransport::credential_slot_missing)?;
                t = t.with_credential(Some(src));
            }
            Ok(Box::new(t))
        }
        // 其余传输类型跟 OAuth / dgc 凭据都无关 —— 原样走老路。
        other => from_config_with_timeout(other, stdio_call_timeout),
    }
}

/// 同 [`from_config`]，但换掉 **stdio 的一次调用预算**（只给测试用）。
///
/// ⚠️ HTTP **不读**这个参数 —— 它自己的 `timeout_global` 在 `HttpTransport` 里。
///    所以短预算测试只能对 stdio 生效；这不是遗漏，是有意的（两边的预算来源不同）。
pub fn from_config_with_timeout(
    cfg: &McpTransport,
    stdio_call_timeout: Duration,
) -> Result<Box<dyn Transport>, McpError> {
    Ok(match cfg {
        McpTransport::Stdio { command, args, env } => Box::new(StdioTransport::spawn_with_timeout(
            command,
            args,
            env,
            stdio_call_timeout,
        )?),
        McpTransport::Http { url, headers } => Box::new(HttpTransport::new(url, headers.clone())),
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
    // #1127：超时文案里的**分母**
    // ═══════════════════════════════════════════════════════════
    //
    // 这组测的是 [`render_timeout_scene`] 和 [`expected_stderr_bytes`] 两个
    // 纯函数。真起进程那半在 `tests/mcp_death_cause.rs`。

    /// 🔴 硬约束：**没声明时文案与 #1127 之前逐字相同**。
    ///
    /// 这单只是给测试加分母，不许顺手把生产可观测性也改了。
    /// 所以这里不写「包含某几个字样」，而是把那个格式串**原样拄过来**比对：
    /// 断言写成 `contains("stderr 已收")` 的话，以后谁把结尾的分号改成句号都会照样绿。
    #[test]
    fn 没有声明时文案与_1127_之前逐字相同() {
        let got = render_timeout_scene(2.5, 0, None, "进程还在");
        assert_eq!(got, "实等 2.500s；stderr 已收 0 字节；进程还在");

        let got = render_timeout_scene(1.0, 4096, None, "进程已退出（exit 3）");
        assert_eq!(
            got,
            "实等 1.000s；stderr 已收 4096 字节；进程已退出（exit 3）"
        );
    }

    /// 声明了但一个字节都没收到 ⇒ 文案必须**同时给出两个成因**。
    ///
    /// ⚠️ 这里不能断言「提到了产品」就算数 —— 关键恰恰是**不能只提产品**。
    /// 若文案只说「读线程没消费」，夹具没写的情况就会被误当成产品 bug。
    #[test]
    fn 声明了且收到_0_字节时两个成因都要在场() {
        let got = render_timeout_scene(10.0, 0, Some(524_288), "进程还在");

        assert!(
            got.contains("stderr 已收 0 / 期望 524288 字节"),
            "分母没出现或写错了，实际：{got}"
        );
        assert!(got.contains("读线程没消费"), "漏了产品侧成因：{got}");
        assert!(got.contains("夹具没写"), "漏了装置侧成因：{got}");
    }

    /// 收到的不低于声明值 ⇒ 才能说「慢的是别处」。
    #[test]
    fn 声明了且收全时指向别处而非管道() {
        let got = render_timeout_scene(10.0, 524_288, Some(524_288), "进程还在");
        assert!(got.contains("524288 / 期望 524288"), "实际：{got}");
        assert!(got.contains("慢的是别处"), "实际：{got}");
        assert!(
            !got.contains("读线程没消费"),
            "收全了还提「没消费」会把人带错方向：{got}"
        );
    }

    /// 收到一部分 ⇒ **不许下结论**（两种成因都还活着）。
    #[test]
    fn 声明了但只收到一部分时不下结论() {
        let got = render_timeout_scene(10.0, 1024, Some(524_288), "进程还在");
        assert!(got.contains("1024 / 期望 524288"), "实际：{got}");
        assert!(got.contains("此刻不下结论"), "实际：{got}");
    }

    /// 声明为 `0` 不能被当成「什么都没收到」—— 它是「本来就不该收到」。
    ///
    /// 这是边界：`bytes >= expect` 先判，`bytes == 0` 后判。顺序反了就会把
    /// 一个安静的 server 报成「读线程没消费」。
    #[test]
    fn 声明为零字节时收到零算收全() {
        let got = render_timeout_scene(10.0, 0, Some(0), "进程还在");
        assert!(got.contains("慢的是别处"), "实际：{got}");
        assert!(!got.contains("读线程没消费"), "实际：{got}");
    }

    // ── expected_stderr_bytes：读不懂不许静默当 None ──

    fn env1(k: &str, v: &str) -> Vec<(String, String)> {
        vec![(k.to_string(), v.to_string())]
    }

    /// 没设 ⇒ `None`（生产路径）。这不是错误。
    #[test]
    fn 未声明返回_none() {
        assert_eq!(expected_stderr_bytes(&[]).unwrap(), None);
        assert_eq!(
            expected_stderr_bytes(&env1("LEGION_FIXTURE_DEATH", "chatty")).unwrap(),
            None
        );
    }

    /// 设了纯数字 ⇒ 读得到。
    #[test]
    fn 声明了纯数字就读得到() {
        let e = env1(EXPECT_STDERR_BYTES_ENV, "524288");
        assert_eq!(expected_stderr_bytes(&e).unwrap(), Some(524_288));

        let e = env1(EXPECT_STDERR_BYTES_ENV, " 1024 ");
        assert_eq!(expected_stderr_bytes(&e).unwrap(), Some(1024));
    }

    /// 🔴 **设了但读不懂 ⇒ 报错，不能静默当 `None`**。
    ///
    /// 这条是本单的灵魂：静默失效比报错更糟。写个 `512KB` 上去、
    /// 以为分母生效了、实际上文案里根本没有 —— 跟本单要杀的那个 bug 同形。
    #[test]
    fn 声明了但读不懂要报错() {
        for bad in ["512KB", "abc", "", "-1", "1.5"] {
            let e = env1(EXPECT_STDERR_BYTES_ENV, bad);
            let got = expected_stderr_bytes(&e);

            assert!(
                got.is_err(),
                "{bad:?} 应当报错（不能静默当没声明），实际：{got:?}"
            );
            // 报错文案要把变量名和原值都带上 —— 否则用户不知道改哪一行。
            let msg = got.unwrap_err().to_string();
            assert!(
                msg.contains(EXPECT_STDERR_BYTES_ENV),
                "报错文案漏了变量名：{msg}"
            );
        }
    }

    // ══════════════════════════════════════════════
    // 死因可见：stderr 尾部的环形缓冲
    // ══════════════════════════════════════════════
    //
    // 这组测的是**纯逻辑**（不进进程）。端到端那半在
    // `tests/mcp_death_cause.rs`。

    /// 超出预算时只留**末尾** —— 而且真的只留末尾。
    ///
    /// ⚠️ 两个断言缺一不可：「末尾在」不能区分「环形缓冲生效」和「全存了」。
    #[test]
    fn tail_buf_只保留末尾() {
        let mut t = TailBuf::new();
        t.push(b"BEGIN-MARK\n");
        t.push(&vec![b'z'; 10_000]);
        t.push(b"\nEND-MARK\n");

        let s = t.text();
        assert!(
            s.contains("END-MARK"),
            "末尾丢了：{}",
            &s[..s.len().min(120)]
        );
        assert!(!s.contains("BEGIN-MARK"), "开头还在 —— 缓冲没有上限");
        assert_eq!(t.buf.len(), STDERR_TAIL_BYTES, "缓冲区应当正好是上限");
    }

    /// 一次塞超大 chunk 时，`skip` 那条快路径必须仍然只留末尾。
    ///
    /// （这是 `push` 里唯一一处「跳过前 N 字节」的优化 —— 写错就是
    /// 留了**开头** 2KB 而不是末尾，而「开头那份」看起来同样像一段日志。）
    #[test]
    fn tail_buf_超大_chunk_也只留末尾() {
        let mut t = TailBuf::new();
        let mut big = vec![b'a'; 65536];
        let n = big.len();
        big[n - 6..].copy_from_slice(b"TAIL!!");
        t.push(&big);

        assert_eq!(t.buf.len(), STDERR_TAIL_BYTES);
        assert!(t.text().ends_with("TAIL!!"), "留下的不是末尾：{}", t.text());
    }

    /// ⭐ 累计字节数的是「**收到过**多少」，不是「留下的多少」。
    ///
    /// 少了它，「一个字节都没读走（`0`）」和「读到了 512KB（读线程在工作，慢在别处）」
    /// 在超时文案里就是同一个数（2048）—— 而分开这两种
    /// 正是这条信息**唯一**的理由（2026-11-27 为了分开它翻了 4 个 CI run）。
    ///
    /// ⚠️ 别把 `0` 念成「管道里也空」：不是。`0` 只说明**没人读走**，
    ///    管子里那时可能正好堵着 64KB。
    ///
    /// ⚠️ 坏实现长什么样：把增量改成 `self.buf.len()`（裁剪之后的长度），
    ///    或者 `total` 直接返回 `buf.len()` —— 两种都让文案永远说 2048，
    ///    而且**别的用例一条都不会红**。这条就是为那种改法准备的。
    #[test]
    fn tail_buf_累计字节_数的是收到过多少() {
        let mut t = TailBuf::new();
        let chunk = vec![b'x'; 4096];
        for _ in 0..128 {
            t.push(&chunk); // 512 KB
        }
        assert_eq!(
            t.total,
            512 * 1024,
            "累计量被缓冲上限压住了 —— 超时文案从此分不出「被堵住」和「写得慢」"
        );
        assert_eq!(t.buf.len(), STDERR_TAIL_BYTES, "尾部仍然只有上限那么多");
    }

    /// ⭐ 截断之后**不能从半个字符开始**。
    ///
    /// 环形缓冲按字节切，起点很可能是个 UTF-8 续字节（`0b10xxxxxx`）。
    /// 不从字符边界起，任何中文日志的**第一行**都是乱码 ——
    /// 而这一串正是要给人看的那一段。
    #[test]
    fn tail_buf_从_utf8_字符边界开始() {
        let mut t = TailBuf::new();
        // 2047 个 ASCII + 683 个「中」= 2047 + 683*3 = 4096 字节
        // ⇒ 丢掉开头 2048 字节 = 那 2047 个 A + **「中」的第 1 个字节**，
        //    于是留在最前面的是「中」的第 2 个字节（`0xB8`，续字节）。
        t.push(&vec![b'A'; 2047]);
        for _ in 0..683 {
            t.push("中".as_bytes());
        }
        assert_eq!(t.buf.len(), STDERR_TAIL_BYTES);
        assert_eq!(
            t.buf.front().copied(),
            Some(0xB8),
            "构造没落在续字节上，这条测不到想测的东西"
        );

        let s = t.text();
        assert!(
            !s.contains('\u{FFFD}'),
            "从半个字符开始了：{}",
            &s[..40.min(s.len())]
        );
        assert!(s.ends_with('中'), "末尾那个完整字符丢了");
    }

    /// 多行压成一行 —— 这串要进错误文案（喂回模型）和 jsonl。
    #[test]
    fn tail_buf_压成一行() {
        let mut t = TailBuf::new();
        t.push(b"line one\nline two\n\n  line three  \n");
        let s = t.text();
        assert!(!s.contains('\n'), "还有换行：{s:?}");
        // ⚠️ 行首缩进**要留着**：traceback 的 `  File "..."` 靠它表示层级，
        // 抹掉就把最有用的那一段读成平的了。只去行尾空白和全空行。
        assert_eq!(s, "line one | line two |   line three");
    }

    /// 空缓冲 = 空串（不是 panic，也不是 "null"）。
    #[test]
    fn tail_buf_空的时候是空串() {
        assert_eq!(TailBuf::new().text(), "");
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
    /// 真实 ureq 路径由 `times_out_*`（真 TCP server）看着 —— DNS 那侧不碰真网络，
    /// 换成了注入 resolver 的替身（见下面 #888 那组，以及被删掉那条的说明）。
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

    // ═══════════════════════════════════════════════════════════
    // #1058 阶段 0：401 说真话
    // ═══════════════════════════════════════════════════════════
    //
    // 现在 401 被压成一句「地址通了，server 拒了这个请求」。**四种原因同一句话**：
    // token 过期 / 从没登录过 / header 名写错 / header 值写错。
    // 前两种该做的是「去登录」，后两种该做的是「改 header」—— 现在全靠猜。
    //
    // 协议把「该去哪登录」写在 `WWW-Authenticate` 里（RFC 9728）。**我们一个字都没读。**
    // 下面这组判据走的是**完整调用路径**（`request()` → `post()` → 真 TCP server），
    // 不是只砸 `classify`：`classify` 拿到的 `ureq::Error::StatusCode(code)` 里
    // **根本没有响应头** —— 光测它永远测不到「我们读没读 header」。

    /// 一个**真的回一个状态码 + 指定响应头**的 server（写完就关）。
    ///
    /// 用真 TCP 而不是 mock：判据要证明的是「我们真的从响应里读到了
    /// `WWW-Authenticate`」，mock 一个 Response 只能证明解析函数写得对。
    fn responding_server(status_line: &str, headers: &[(&str, &str)]) -> u16 {
        responding_server_with_body(status_line, headers, "{}")
    }

    /// 同 [`responding_server`]，但**指定 body**。
    ///
    /// 存在的理由：真实的 `202 Accepted` **没有 body**，而"没有 body"正是
    /// `notify()` 那条路的判据 —— 夹具要是偷偷塞一个 `{}`，
    /// 「把通知当请求解析」这种错法就永远撞不出来（绿得毫无意义）。
    /// 把一个 HTTP 请求**读到完整为止**（头 + `Content-Length` 指定的 body）。
    ///
    /// 为什么需要它：见 `responding_server_with_body` 里那段 Windows 10054 的注释。
    /// 「读一次就算读过」在 Windows 上会以 RST 的形式惩罚我们，而症状看起来像
    /// **我们的实现连不上** —— 一个把夹具 bug 伪装成产品 bug 的坑。
    fn read_full_request(s: &mut std::net::TcpStream) {
        use std::io::Read as _;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        // ① 读到 header 结束
        loop {
            match s.read(&mut tmp) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        // ② 按 Content-Length 把剩下的 body 读干净
                        let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
                        let want = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        let mut have = buf.len() - (pos + 4);
                        while have < want {
                            match s.read(&mut tmp) {
                                Ok(0) | Err(_) => return,
                                Ok(n) => have += n,
                            }
                        }
                        return;
                    }
                }
            }
        }
    }

    fn responding_server_with_body(status_line: &str, headers: &[(&str, &str)], body: &str) -> u16 {
        use std::io::{Read as _, Write as _};
        let l = TcpListener::bind("127.0.0.1:0").expect("bind 失败");
        let port = l.local_addr().unwrap().port();
        let status_line = status_line.to_string();
        let headers: Vec<(String, String)> = headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let body = body.to_string();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                // ⚠️ **必须把整个请求（含 body）读完再回包**。
                //
                // 第一版只 `read()` 一次就把响应写回去然后 drop —— macOS/Linux 绿，
                // **Windows 红**（PR #1175 的 9276 那个 run）：
                //
                //     连接失败：发不出去 / 连不上（不是超时）—— io:
                //     远程主机强迫关闭了一个现有的连接。 (os error 10054)
                //
                // 根因：请求体还没被读走就 `closesocket`，Windows 会发 **RST**
                // 而不是 FIN ⇒ 对端手上那份**已经写好的响应**被连接重置吃掉，
                // 于是报「连不上」。一次 `read()` 拿到的可能只有请求头
                // （请求体和头常在不同 TCP 段里），那个窗口就是这条 RST。
                //
                // ⇒ 读到 `\r\n\r\n` 之后按 `Content-Length` 把 body 也读干净，
                //    回包后再 `shutdown(Write)` + 排空到 EOF，让对端先见到 FIN。
                read_full_request(&mut s);

                let mut resp = format!("HTTP/1.1 {status_line}\r\n");
                for (k, v) in &headers {
                    resp.push_str(&format!("{k}: {v}\r\n"));
                }
                resp.push_str(&format!("Content-Length: {}\r\n", body.len()));
                // 回完就关，明说一声 —— 不给对端「这条连接还能复用」的错觉。
                resp.push_str("Content-Type: application/json\r\nConnection: close\r\n\r\n");
                resp.push_str(&body);
                let _ = s.write_all(resp.as_bytes());
                let _ = s.flush();
                let _ = s.shutdown(std::net::Shutdown::Write);
                // 排空：带上限，别为一个不关连接的对端把线程挂死。
                let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
                let mut sink = [0u8; 512];
                while let Ok(n) = s.read(&mut sink) {
                    if n == 0 {
                        break;
                    }
                }
            }
        });
        port
    }

    /// 这几个用例的报错文案 —— **带诊断方向的**。
    ///
    /// 一个夹具问题（夹具提前 `close`、端口被抢、防火墙拦 loopback）在
    /// `HttpTransport` 眼里和「产品连不上」是**同一句话**：`连接失败：…`。
    /// PR #1175 的 Windows job 就这么红过一次（os error 10054），当时第一反应
    /// 是去查产品代码 —— 而真凶是夹具没读完请求体就 close。
    ///
    /// 所以断言失败时多带一句：看到「连接失败」先怀疑夹具/平台，别去改实现。
    fn describe_failure(msg: &str) -> String {
        let mut s = msg.to_string();
        if msg.contains("连接失败") {
            s.push_str(
                "\n⚠️ 这条是「连接失败」—— 先怀疑**夹具/平台**（夹具没读完请求体就 close、\n\
                 端口被抢、防火墙拦了 127.0.0.1），别急着改实现。见 `read_full_request`。",
            );
        }
        s
    }

    const PRM_URL: &str = "https://mcp.example.com/.well-known/oauth-protected-resource";

    /// 判据 J1（正向）：401 + `WWW-Authenticate: Bearer resource_metadata="…"`
    /// ⇒ 文案必须说**要登录**，并且把「去哪登录」的那个地址带出来。
    ///
    /// ⚠️ 断言里必须有 PRM 地址（不只是「提到登录」）：只断言一句话
    /// 会很容易被「随手加一句‘也可能需要登录’」满足，而那是把四种原因
    /// 又压成一句 —— 判据就白写了。
    #[test]
    fn http_401_带_资源元数据_就要说需要登录() {
        let challenge = format!("Bearer resource_metadata=\"{PRM_URL}\"");
        let port = responding_server("401 Unauthorized", &[("WWW-Authenticate", &challenge)]);
        let mut t = HttpTransport::with_timeout(&url_of(port), vec![], Some(TEST_TIMEOUT));

        let msg = t
            .request(1, "tools/call", json!({}))
            .expect_err("401 不该成功")
            .to_string();

        assert!(
            msg.contains("需要登录"),
            "401 带 resource_metadata 应说「需要登录」，实际：{}",
            describe_failure(&msg)
        );
        assert!(
            msg.contains(PRM_URL),
            "必须把「去哪登录」的地址带出来（用户下一步就靠它），实际：{}",
            describe_failure(&msg)
        );
        assert!(
            !msg.contains("拒了这个请求"),
            "这就是被压成一句话的那条文案 —— 说明没认出这是登录挑战：{}",
            describe_failure(&msg)
        );
    }

    /// 判据 J1（**反向控制**）：同样 401，但**不带** `WWW-Authenticate`
    /// ⇒ 文案必须还是老那句（header 可能填错了）。
    ///
    /// 没有这一条，正向那条可以被「凡是 401 都说要登录」满足 ——
    /// 那是把猜错了方向：token 填错的人会被推去点一个根本不存在的登录按钮。
    #[test]
    fn http_401_没有挑战头_仍是原来那句() {
        let port = responding_server("401 Unauthorized", &[]);
        let mut t = HttpTransport::with_timeout(&url_of(port), vec![], Some(TEST_TIMEOUT));

        let msg = t
            .request(1, "tools/call", json!({}))
            .expect_err("401 不该成功")
            .to_string();

        assert!(
            msg.contains("拒了这个请求"),
            "认不出挑战时应保留原文案，实际：{}",
            describe_failure(&msg)
        );
        assert!(
            !msg.contains("需要登录"),
            "没有挑战头却说「需要登录」—— 这是猜的，会把人推去找一个不存在的按钮：{}",
            describe_failure(&msg)
        );
    }

    /// 判据 J1（边界）：**有** `WWW-Authenticate`，但里面没有 `resource_metadata`
    /// （比如只有 `Bearer realm="x"`）⇒ 也退回原文案。
    ///
    /// 只有「Bearer + resource_metadata」才是 RFC 9728 说的登录挑战；
    /// 认成别的什么都会给出错的下一步动作。
    #[test]
    fn http_401_挑战头里没有资源元数据_也退回原文案() {
        let port = responding_server(
            "401 Unauthorized",
            &[("WWW-Authenticate", "Bearer realm=\"example\"")],
        );
        let mut t = HttpTransport::with_timeout(&url_of(port), vec![], Some(TEST_TIMEOUT));

        let msg = t
            .request(1, "tools/call", json!({}))
            .expect_err("401 不该成功")
            .to_string();

        assert!(
            msg.contains("拒了这个请求"),
            "应退回原文案，实际：{}",
            describe_failure(&msg)
        );
        assert!(
            !msg.contains("需要登录"),
            "不该说「需要登录」：{}",
            describe_failure(&msg)
        );
    }

    /// 回归：为了读响应头而关掉 `http_status_as_error` 之后，
    /// **别的非 2xx 不许变成成功**（否则 500 会被当成一次正常的空响应，
    /// 上层报「响应里找不到 JSON」—— 又是一个归错因）。
    #[test]
    fn http_500_仍然是错误_且不说需要登录() {
        let port = responding_server("500 Internal Server Error", &[]);
        let mut t = HttpTransport::with_timeout(&url_of(port), vec![], Some(TEST_TIMEOUT));

        let msg = t
            .request(1, "tools/call", json!({}))
            .expect_err("500 不该成功")
            .to_string();

        assert!(
            msg.contains("HTTP 500"),
            "应带上状态码：{}",
            describe_failure(&msg)
        );
        assert!(
            !msg.contains("需要登录"),
            "500 不是登录问题：{}",
            describe_failure(&msg)
        );
        assert!(
            !msg.contains("找不到 JSON"),
            "500 被当成正常回包了：{}",
            describe_failure(&msg)
        );
    }

    /// 判据 J1（边界）：**非 401** 即使带了同样的挑战头，也不算「需要登录」。
    ///
    /// RFC 9728 的登录挑战是**401** 那一次。500 上夹一个 `Bearer resource_metadata`
    /// 是真有的坏 server（反代把认证头的模板抄到错误页上）。把它说成「需要登录」，
    /// 人就跑去登录了 —— 而真正坏的是那个 server。
    ///
    /// 没有这条，`status_error` 里那句 `code == 401` 就没有任何东西守着。
    #[test]
    fn http_非401_带挑战头也不算需要登录() {
        let challenge = format!("Bearer resource_metadata=\"{PRM_URL}\"");
        let port = responding_server(
            "500 Internal Server Error",
            &[("WWW-Authenticate", &challenge)],
        );
        let mut t = HttpTransport::with_timeout(&url_of(port), vec![], Some(TEST_TIMEOUT));

        let msg = t
            .request(1, "tools/call", json!({}))
            .expect_err("500 不该成功")
            .to_string();

        assert!(
            msg.contains("HTTP 500"),
            "应带上状态码：{}",
            describe_failure(&msg)
        );
        assert!(
            !msg.contains("需要登录"),
            "500 上的挑战头不该被当成登录入口（真正坏的是那个 server）：{}",
            describe_failure(&msg)
        );
    }

    /// 通知只回 `202 Accepted`（无 JSON body）也算发成功了。
    ///
    /// 这条守的是 `notify()` 那条路：`request()` 会把 body 当 JSON 抠（`sse_data`），
    /// 而通知的 202 里**没有** JSON —— 走错分支就会把「已经送到了」报成「找不到 JSON」。
    #[test]
    fn notify_收到_202_没有_body_也算成功() {
        let port = responding_server_with_body("202 Accepted", &[], "");
        let mut t = HttpTransport::with_timeout(&url_of(port), vec![], Some(TEST_TIMEOUT));
        t.notify("notifications/initialized", json!({}))
            .expect("202 是成功，不是错误");
    }

    /// `describe_failure` 自己也要有判据 —— 否则它可能是个恒定的空操作，
    /// 而「诊断提示没生效」和「诊断提示生效但没触发」在失败时长得一样。
    ///
    /// 两侧都断言：连接类错误**要**带提示，别的错误**不许**带
    /// （否则每次红都多一段噪音，人就不读了）。
    #[test]
    fn describe_failure_只给连接类错误加提示() {
        let conn = describe_failure("传输错：连接失败：发不出去 / 连不上（不是超时）—— io: x");
        assert!(
            conn.contains("先怀疑"),
            "连接类错误应带「先怀疑夹具」的提示：{conn}"
        );

        let plain = describe_failure("传输错：HTTP 401：这个 server **需要登录**");
        assert_eq!(
            plain, "传输错：HTTP 401：这个 server **需要登录**",
            "非连接类错误不该被加戏"
        );
    }

    /// 解析器本身：大小写、引号（RFC 7235 允许 token 形式不带引号）、
    /// 多个逗号分隔参数都要认。
    ///
    /// ⚠️ 这组是**纯函数**测试，只能证明「解析写得对」；
    /// 「调用点有没有接上」由上面那几条真 TCP 的用例守。
    #[test]
    fn prm_url_解析() {
        let cases: [(&str, Option<&str>); 6] = [
            (
                "Bearer resource_metadata=\"https://a.example/prm\"",
                Some("https://a.example/prm"),
            ),
            (
                "bearer resource_metadata=\"https://a.example/prm\"",
                Some("https://a.example/prm"),
            ),
            (
                "Bearer resource_metadata=https://a.example/prm",
                Some("https://a.example/prm"),
            ),
            ("Bearer realm=\"x\"", None),
            ("Basic realm=\"x\"", None),
            // ⭐ 守住「只认 Bearer 那一段」这道闸：Basic 挑战里就算夹了
            //    resource_metadata，也不是 OAuth 的登录入口（RFC 9728 的挑战是 Bearer 的）。
            ("Basic resource_metadata=\"https://a.example/prm\"", None),
        ];
        for (h, want) in cases {
            assert_eq!(
                prm_url_from_www_authenticate(h),
                want.map(str::to_string),
                "解析 {h:?}"
            );
        }
    }

    // ── 这里原本有一条 `unresolvable_host_is_reported_as_connection_failure` ──
    //
    // 它拿 `.invalid` 真域名赌「DNS 一定解析不到」。2026-11-24 实测：这个前提在
    // **跑着 fake-ip 代理的机器上不成立** —— Clash/Surge 一类会把 `.invalid`
    // 解析成 `198.18.x.x`（RFC 2544 测试网段）的假 IP，于是 TCP「连上」了一个
    // 不存在的对端，走的是「连上了但没回包」⇒ 报「请求超时」⇒ 红。
    // 同一个 commit 隔 6 分钟重跑又绿：**它测的是这台机器的 DNS 心情，不是代码。**
    //
    // 语义没有净损失，三条替身都不碰真 DNS、毫秒级、必跑：
    //   · 解析不到 → 连接失败   `resolver_that_cannot_resolve_*`（注入 HostNotFound）
    //   · 解析卡住 → 连接失败   `hanging_dns_*`（注入会睡满预算的 resolver）
    //   · Resolve 超时的文案    `resolve_timeout_says_lookup_timed_out`（纯 classify）
    //
    // ⚠️ 想加回「真 DNS」的测试之前先读 #788：那不是覆盖，是赌运气。

    // ───────────────────────────────────────────────────────────
    // #888：DNS **慢**的时候，报「请求超时」是错的文案
    // ───────────────────────────────────────────────────────────
    //
    // 2026-11-23：CI 上上面那条红过一次（120 个 run 里 1 次）：
    //
    //   应说「连接失败」，实际：请求超时：800ms 内 server 没回完响应（卡在「global」）
    //
    // 机制（逐层读 `ureq 3.4.2` 源码确认，不是猜）：
    //
    //   1. `resolver.rs` 的 `resolve()` 用 `recv_timeout(到最近 deadline 的剩余时间)` 等 DNS，
    //      超时后吐 `Error::Timeout(reason)`；
    //   2. `reason` 由 `timings.next_timeout(Resolve)` 在候选 `[Resolve, Global, PerCall]`
    //      里挑**最早到期**的那个；
    //   3. 没配 `timeout_resolve` 时 Resolve 根本不在候选里 ⇒ 只剩 Global；
    //      ⇒ 容器里 DNS 一慢过 800ms，reason 就是 Global；
    //   4. `classify` 走 `Timeout(which) => 请求超时 … 卡在「{which}」`。
    //
    // ⇒ **根本没连上任何 server，却告诉用户「server 没回完响应」**。
    //   用户会去「等」，而该做的是「改地址」—— 正是 #812 想修的那件事。
    //
    // 所以这组测的不是「别 flaky」，是**报错文案对不对**。
    // 下面三条都不靠真 DNS：分别钉住「卡住」「解析不到」「分类分支」三件事。

    /// 一个**卡住不返回**的 resolver —— 把「DNS 慢」变成确定性事件。
    ///
    /// 真 DNS 什么时候慢取决于容器里的 resolver，控制不了；
    /// 这个假 resolver 一定睡满 ureq 分给它的预算，然后像真的一样吐超时。
    ///
    /// ⚠️ 它**原样回抛** ureq 给它的 `reason` —— 所以下面那条测的正是
    /// 「ureq 认为这是 Resolve 超时、还是 Global 超时」，不是我替它选。
    #[derive(Debug)]
    struct HangingResolver;

    impl ureq::unversioned::resolver::Resolver for HangingResolver {
        fn resolve(
            &self,
            _uri: &ureq::http::Uri,
            _config: &ureq::config::Config,
            timeout: ureq::unversioned::transport::NextTimeout,
        ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
            // 睡过它给的预算 = 「解析卡住了」。多睡 100ms 保证是 ureq 那边先到期。
            let budget = if timeout.after.is_not_happening() {
                Duration::from_millis(300) // 理论上到不了（没配超时才 NotHappening）
            } else {
                *timeout.after + Duration::from_millis(100)
            };
            std::thread::sleep(budget);
            Err(ureq::Error::Timeout(timeout.reason))
        }
    }

    /// 判据：**DNS 卡住时不能报「请求超时」** —— 客户端的锅不能说成 server 的。
    ///
    /// 这条把 2026-11-23 那次 CI 抖动变成**每次必跑的确定性用例**。
    /// 它验的产品语义：地址打错 / 解析卡住时，用户看到的是
    /// 「连接失败：域名解析超时（查一下这个主机名对不对）」，
    /// 而不是「请求超时：…server 没回完响应」—— 后者让人**去等一个永远不会来的回包**。
    #[test]
    fn hanging_dns_is_reported_as_connection_failure_not_as_timeout() {
        let mut t = HttpTransport::with_resolver(
            "http://this-host-does-not-exist-888.invalid/mcp",
            vec![],
            Some(TEST_TIMEOUT),
            HangingResolver,
        );

        let started = Instant::now();
        let msg = t
            .request(1, "tools/call", json!({}))
            .expect_err("解析卡住不该成功")
            .to_string();
        let took = started.elapsed();

        assert!(
            took < SHOULD_HAVE_RETURNED,
            "解析超时没在预算内收敛：等了 {took:?}（配置 {TEST_TIMEOUT:?}）"
        );
        assert!(
            msg.contains("连接失败"),
            "DNS 卡住应归「连接失败」，实际：{msg}"
        );
        assert!(
            msg.contains("域名解析超时"),
            "应明说卡在**解析**（用户才知道该去改地址），实际：{msg}"
        );
        assert!(
            !msg.contains("请求超时") && !msg.contains("没回完响应"),
            "❌ 把「解析卡住」说成「server 没回包」了 —— 用户会去等一个永远不会来的回包：{msg}"
        );
    }

    /// 判据：解析器**明确说解析不到**（`HostNotFound`）也是「连接失败」。
    /// 这条完全不碰网络 —— 假 resolver 直接给答案。
    #[test]
    fn resolver_that_cannot_resolve_is_reported_as_connection_failure() {
        #[derive(Debug)]
        struct NotFoundResolver;

        impl ureq::unversioned::resolver::Resolver for NotFoundResolver {
            fn resolve(
                &self,
                _uri: &ureq::http::Uri,
                _config: &ureq::config::Config,
                _timeout: ureq::unversioned::transport::NextTimeout,
            ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
                Err(ureq::Error::HostNotFound)
            }
        }

        let mut t = HttpTransport::with_resolver(
            "http://nope.invalid/mcp",
            vec![],
            Some(TEST_TIMEOUT),
            NotFoundResolver,
        );
        let msg = t
            .request(1, "tools/call", json!({}))
            .expect_err("解析不到不该成功")
            .to_string();

        assert!(msg.contains("连接失败"), "应说「连接失败」，实际：{msg}");
        assert!(!msg.contains("请求超时"), "DNS 失败被报成「超时」了：{msg}");
    }

    /// 「解析超时」这一支的文案 —— 纯 `classify`，零网络零时序。
    ///
    /// 上面那条钉「ureq 会报成 Resolve 超时」，这条钉「Resolve 超时时怎么说人话」。
    /// 两条合起来才挡住「有人把 `timeout_resolve` 删了」这种回归。
    #[test]
    fn resolve_timeout_says_lookup_timed_out() {
        let msg = classify_of(ureq::Error::Timeout(ureq::Timeout::Resolve));
        assert!(msg.contains("连接失败"), "应说「连接失败」，实际：{msg}");
        assert!(msg.contains("域名解析超时"), "应指明是解析超时：{msg}");
        assert!(
            !msg.contains("请求超时"),
            "解析超时被报成「请求超时」了：{msg}"
        );
    }

    /// 把「三个预算的关系」钉成**可执行的契约**（不只是一句注释）。
    ///
    /// 上面三条验的是「行为」，这条验的是「配置本身」—— 两者的失效方式不同：
    /// 行为那条靠注入 resolver，而这条在**没网络、没 resolver** 的情况下就能红。
    /// 谁把 `t / 2` 改回 `t`、或把常量改成 `>= global`，这条立刻红。
    #[test]
    fn resolve_budget_is_strictly_below_the_global_one() {
        for t in [TEST_TIMEOUT, Duration::from_secs(3), HTTP_TIMEOUT_GLOBAL] {
            let tr = HttpTransport::with_timeout("http://x.invalid/mcp", vec![], Some(t));
            let to = tr.agent.config().timeouts();
            let global = to.global.expect("global 应该设了");
            let resolve = to.resolve.expect("resolve 应该设了");
            assert!(
                resolve < global,
                "resolve 必须**严格**小于 global（传入 {t:?}）：resolve={resolve:?}，global={global:?} \
                 —— 相等时谁先到期就交给 ureq 的实现细节了"
            );
        }

        // 生产路径：120s 的端到端里，DNS 只拿 `HTTP_TIMEOUT_RESOLVE`（10s）。
        let prod = HttpTransport::new("http://x.invalid/mcp", vec![]);
        assert_eq!(
            prod.agent.config().timeouts().resolve,
            Some(HTTP_TIMEOUT_RESOLVE),
            "生产路径的 DNS 预算应该就是 `HTTP_TIMEOUT_RESOLVE`（10s）"
        );

        // `None`（永不超时）三个都不设 —— 这个语义不能顺手改掉
        let never = HttpTransport::with_timeout("http://x.invalid/mcp", vec![], None);
        let to = never.agent.config().timeouts();
        assert!(
            to.global.is_none() && to.resolve.is_none() && to.connect.is_none(),
            "None 应该三个都不设，实际：{to:?}"
        );
    }

    /// 把「预算要盖得住**真实最长的那次调用**」钉成**可执行的契约**。
    ///
    /// # 为什么要单独一条
    ///
    /// 这个常量跟别处不一样：**把它调小，一条用例都不会红** —— 所有测试都传小预算
    /// （800ms / 2s），只有真机才走生产值。于是它是最容易被谁「顺手调小、
    /// 让挂住的 server 早点把 turn 还给我」的地方。
    ///
    /// 而代价要等到某个真·长任务被掐断时才显形，那时没人会想到是这个数
    /// （#832 就是从这个形状来的：一条 issue 里一个数被转述了三手）。
    ///
    /// # 所以把它绑在一次**实测**上
    ///
    /// 常量与真机判据（`tests/mcp_real_long_call.rs`）是一对：
    /// 那个量、这个守。谁要改小，就得先重新量一次、把新证据写进这里。
    ///
    /// # 它红过（2026-11-27，变异跑的）
    ///
    /// 只绿过、没红过的判据，跟没有判据是一回事 —— 它可能根本红不了。
    /// 把 `HTTP_TIMEOUT_GLOBAL` 临时改成 **40s**，这条当场红（纯单测、零成本）：
    ///
    /// ```text
    /// 🐛 预算是 40s，比实测最长的一次真调用（47s）还短 —— 那份 160 页的 PDF
    ///    会被**我们自己**在它答完之前掐断（#832 实测 46.5s）。
    /// test result: FAILED. 0 passed; 1 failed; …
    /// ```
    ///
    /// ⇒ 所谓「棘轮」在这里是逐字的：常量往回缩，它就响。
    #[test]
    fn timeout_budget_covers_the_longest_measured_real_call() {
        /// 2026-11-27 实测（#832）：`deepseek_ocr` 打一份 **160 页密集标注 PDF**
        /// （41 MB，`rich_layout_recognition`，直连 deepseek）的客户端墙钟 = 46.5s。
        /// 表里第二慢的是 600 页文字版 PDF（44.2s）。
        const LONGEST_REAL_CALL: Duration = Duration::from_secs(47);

        assert!(
            HTTP_TIMEOUT_GLOBAL > LONGEST_REAL_CALL,
            "🐛 预算是 {HTTP_TIMEOUT_GLOBAL:?}，比实测最长的一次真调用（{LONGEST_REAL_CALL:?}）还短 —— \
             那份 160 页的 PDF 会被**我们自己**在它答完之前掐断（#832 实测 46.5s）。\n\
             改小它之前先重新跑一次真机判据：\n\
             cargo test -p legion-core --test mcp_real_long_call -- --ignored --nocapture\n\
             （用法/输入见那个文件头）"
        );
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

    // ═══════════════════════════════════════════════════════════
    // 🐛 #857：stdio 的 tools/call 必须**有界**
    // ═══════════════════════════════════════════════════════════
    //
    // ## 那个 bug（2026-11-24 实测，夹具在 `tests/fixtures/hang_mcp_server.py`）
    //
    // 一个能握手、能 `tools/list`、但 `tools/call` 永不回包的 stdio server：
    //
    //     initialize  => Ok        （所以它进得了 Ready）
    //     tools/list  => Ok        （所以界面上有工具、一片绿）
    //     tools/call  => **8 秒了还没返回**，全链零兜底
    //
    // 根因：`read_line` 在管道上阻塞且**不可取消**。唯一能打断它的是杀进程组，
    // 可那会把「慢」变成「死」（有状态的 server 重建 = 清库）。
    //
    // ⇒ 修法不是杀进程，是**把读取挪到自己的线程**：主线程只 `recv_timeout`。
    //    超时了这次就不等，而 server 照旧活着、连接照旧能用。
    //
    // ## 判据的形状（五条，各挡一种错法）
    //
    // 1. **有界**   —— silent server + 400ms 预算 ⇒ 报错，不许挂着
    // 2. **不误伤** —— 正常回包的调用一分不多等
    // 3. **慢≠死** —— 超时后进程还活着、连接还能用（挡「拿 kill 实现超时」）
    // 4. **不串台** —— 迟到的响应不许被当成本次的答案
    // 5. **反向控制** —— 预算设成 1 小时 ⇒ 它就该继续挂着
    //    （否则「返回了」可能根本不是 timeout 的功劳）

    /// 探针 = 仓里现成的 `tests/fixtures/hang_mcp_server.py`（`echo` 快回、`hang` 挂住）。
    ///
    /// ⚠️ 用它而不是新写一个，是因为它带 `LEGION_FIXTURE_MARK`：
    /// 测试能证明「hang **真的进去了**」，而不是靠「没回包」**推断**它卡住了。
    /// （#812 那条测试踩过：不造出条件就量，绿了也是假绿。）
    ///
    /// ⚠️ **返回时探针一定已经启动完**（内部等 `start` 标记）。所以调用方给的
    /// `budget` 只需覆盖「收到请求之后」，不必替解释器冷启动留余量 —— 也不能靠
    /// 留余量蒙混：那会把「启动慢」和「server 不回包」混成同一个数。
    fn hang_probe(
        hang_secs: u32,
        budget: Duration,
        tag: &str,
    ) -> (
        StdioTransport,
        crate::test_support::TestDir,
        std::path::PathBuf,
    ) {
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hang_mcp_server.py");
        // ⚠️ 唯一性**不能靠时钟**（#958）：同一 test binary 里的测试跑在**同一个进程**里，
        //    `process::id()` 恒定；`SystemTime::now()` 高频取样会重复。
        //    原来靠「每个测试传入不同的 tag」保证不撞 —— 那是靠人记得，不是靠结构。
        //    现在 tag 只用来给人和日志看，唯一性由 `TestDir` 的随机后缀保证。
        //
        // ⚠️ `TestDir` 必须随返回值一起交出去 —— 它一 drop 目录就没了。
        let dir = crate::test_support::TestDir::new(&format!("legion-857-{tag}-"));
        let mark = dir.join("fixture.mark");
        let env = vec![
            (
                "LEGION_FIXTURE_MARK".to_string(),
                mark.to_string_lossy().into_owned(),
            ),
            (
                "LEGION_FIXTURE_HANG_SECS".to_string(),
                hang_secs.to_string(),
            ),
        ];
        let t = StdioTransport::spawn_with_timeout(
            "python3",
            &[script.to_string_lossy().into_owned()],
            &env,
            budget,
        )
        .expect("spawn 探针失败");

        // ⭐⭐ **就绪屏障：等解释器真起来，再让测试开始计时**（2026-11-24 CI 撞的）
        //
        // `call_timeout` 的截止时刻是 `request()` 里现算的
        // ⇒ **python3 的冷启动时间也落在那份预算里**。本机解释器 ~20ms 起得来，
        //    所以 400ms 预算看着很宽；CI 上 1000+ 用例并行抢 CPU，冷启动能到秒级，
        //    于是「server 不吭声」测出来的其实是「解释器还没起好」。
        //    CI 实况：`fast_stdio_call_is_not_affected` 在 400ms 上报超时，而它调的是 **echo**。
        //
        // 夹具 `main()` 第一句就写 `start <pid>`，早于读 stdin ⇒ 等到它 = 探针已经在读循环上。
        // 这样预算量的只剩「server 收到请求之后多久回包」，也就是这条测试想验的那件事。
        assert!(
            wait_for_mark(&mark, "start ", Duration::from_secs(60)),
            "探针 60s 内没起来 ⇒ 这条测试没造出条件，不算数"
        );
        (t, dir, mark)
    }

    /// 等标记文件里出现某个词（最多 `within`）。
    fn wait_for_mark(mark: &std::path::Path, what: &str, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            if let Ok(s) = std::fs::read_to_string(mark) {
                if s.contains(what) {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn silent_stdio_call_is_bounded() {
        // 预算 800ms vs hang 30s ⇒ 差 37 倍，不存在「谁先到」的含糊
        let (mut t, _d, mark) = hang_probe(30, Duration::from_millis(800), "bounded");
        let started = Instant::now();
        let err = t
            .request(1, "tools/call", json!({"name": "hang", "arguments": {}}))
            .expect_err("#857 复发了：调用没返回错误，说明它又挂住了");
        let took = started.elapsed();

        // ⭐ 命门：那个调用**真的**卡住了（不是探针压根没进去）
        assert!(
            wait_for_mark(&mark, "hang-entered", Duration::from_secs(15)),
            "hang 没真的进去 ⇒ 这条测试不算数"
        );
        assert!(
            took < Duration::from_secs(5),
            "应该 ~800ms 就放弃，实际等了 {took:?}"
        );
        let msg = err.to_string();
        assert!(
            msg.contains("没有回应"),
            "错误得说清是「不回应」，不是笼统的传输错：{msg}"
        );
        // ⚠️ 必须是 `Timeout` 而不是 `Protocol` —— 后者在
        //    `decide_after_failure` 里会被当成「server 说了话」直接上抛，不走保活。
        // ⚠️ 也不能只是「反正不是 Protocol」：`Transport` 里的写失败也是非 Protocol。
        //    #960 要靠 `is_timeout()` 数「连续超时」，这里钉住类型。
        assert!(
            err.is_timeout(),
            "错误分类不对（#960 计数会静默失效）：{err:?}"
        );
    }

    /// 负控：正常回包的调用**一分不多等**。
    ///
    /// 预算放到 5s（对 echo 是 1000 倍余量），断言「3s 内返回、内容正确」。
    /// 这样两边都不靠卡时间：真挂了 ⇒ 5s 才返回 > 3s 判据，红；正常 ⇒ 毫秒级，绿。
    #[test]
    fn fast_stdio_call_is_not_affected() {
        let (mut t, _d, _mark) = hang_probe(30, Duration::from_secs(5), "fast");
        let started = Instant::now();
        let r = t
            .request(
                1,
                "tools/call",
                json!({"name": "echo", "arguments": {"text": "hi"}}),
            )
            .expect("正常回包不该超时");
        assert_eq!(r["result"]["content"][0]["text"], "echo: hi");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "echo 不该等这么久：{:?}",
            started.elapsed()
        );
    }

    /// ⭐ **慢≠死** —— 这条挡住「用 kill 进程组来实现超时」那种写法。
    ///
    /// 杀掉一个只是慢的 server，会把它会成功的调用说成失败、还会丢掉它的状态
    /// （有状态的 server 重建 = 清库）。超时只该意味着「**这一次我不等了**」。
    #[test]
    fn timeout_does_not_kill_the_server() {
        // 3s 回包 vs 1s 预算 ⇒ 第一次必超时（差 3 倍，不是挤在一起的两个毫秒数）
        let (mut t, _d, mark) = hang_probe(3, Duration::from_secs(1), "alive");
        assert!(
            t.request(1, "tools/call", json!({"name": "hang", "arguments": {}}))
                .is_err(),
            "3s > 1s，第一次必须超时"
        );
        assert!(
            wait_for_mark(&mark, "hang-entered", Duration::from_secs(15)),
            "hang 没真的进去 ⇒ 这条测试不算数"
        );
        assert!(t.is_alive(), "超时不该杀掉进程 —— 慢 ≠ 死");

        // 等它把那次慢调用做完（hang_secs=3）—— 响应会迟到，但迟到不能把连接搞废
        assert!(
            wait_for_mark(&mark, "hang-leaving", Duration::from_secs(20)),
            "探针没走完 hang"
        );
        let after = t.request(
            2,
            "tools/call",
            json!({"name": "echo", "arguments": {"text": "after"}}),
        );
        assert!(
            after.is_ok(),
            "超时之后连接应该还能用：{:?}",
            after.err().map(|e| e.to_string())
        );
    }

    /// ⭐ **不串台** —— 超时放弃了，但 server 后来把响应送来了。
    ///
    /// 那条迟到的响应绝不能当成下一个请求的答案（否则调 A 工具拿到 B 工具的结果）。
    #[test]
    fn late_response_does_not_poison_the_next_call() {
        let (mut t, _d, mark) = hang_probe(3, Duration::from_secs(1), "late");
        // 1 号超时（探针还在睡）
        assert!(t
            .request(1, "tools/call", json!({"name": "hang", "arguments": {}}))
            .is_err());
        // 等 1 号的响应真的送达 —— 此刻它在读线程手里是「没人要的旧包」
        assert!(
            wait_for_mark(&mark, "hang-leaving", Duration::from_secs(20)),
            "1 号的响应还没回来 ⇒ 测不到「迟到」"
        );

        let r = t
            .request(
                2,
                "tools/call",
                json!({"name": "echo", "arguments": {"text": "after"}}),
            )
            .expect("2 号应该成功");
        assert_eq!(r["id"], 2, "拿到的是别人的响应（串台了）：{r}");
        assert_eq!(r["result"]["content"][0]["text"], "echo: after");
    }

    /// ⭐ 反向控制：**没有预算就真的会一直等**。
    ///
    /// 上面几条的「返回了」必须证明是 `call_timeout` 的功劳 —— 否则可能是
    /// 别的东西（探针自己崩了、管道断了）让它提前返回。
    #[test]
    fn without_a_budget_it_keeps_waiting() {
        let (mut t, _d, _mark) = hang_probe(5, Duration::from_secs(3600), "nobudget");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(
                t.request(1, "tools/call", json!({"name": "hang", "arguments": {}}))
                    .is_ok(),
            );
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(400)).is_err(),
            "预算 1 小时却在 400ms 内返回了 —— 那不是 timeout 在起作用"
        );
    }
}
