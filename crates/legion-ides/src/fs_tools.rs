//! `read` / `write` / `bash` 的**执行体**。
//!
//! 声明在 `legion_core::domain::fs_tools`（单一事实源），这里只管执行。
//!
//! # ⚠️ 三个工具共用一个 `FsScope`
//!
//! `Tool::call(&self, arguments)` **拿不到 turn 上下文** ⇒ scope 必须在
//! **构造时绑死**，每个 agent 一份实例：
//!
//! ```text
//! let scope = FsScope::new(paths.workspace(&spec.id));
//! set.add(Arc::new(ReadTool::new(scope.clone())));
//! set.add(Arc::new(WriteTool::new(scope.clone())));
//! set.add(Arc::new(BashTool::new(scope)));
//! ```
//!
//! ⇒ 这不是「全局工具」，是「绑了房间的工具」—— 所以给全体 agent 不构成跨房间。
//!
//! # ⚠️ 不拦
//!
//! 2026-10-26 煊拍的板：**默认给，不拦**。拦是另一层（`GuardedTool` wrap `call`），
//! 形状已经定好（`legion_core::domain::capability`），**实现还没接**。
//! ⇒ 别在这里加「先问用户」—— 那会把两层搅在一起。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::{json, Value};
use tokio::io::AsyncReadExt;

use crate::tools::platform_spec;

/// 文件系统的**作用域** —— 一个 agent 的家。
///
/// ⚠️ 用它做「相对路径的基准」和「bash 的 cwd」，**不是沙箱**：
/// 绝对路径仍然能出去（那是刻意的 —— 「默认给，不拦」）。
#[derive(Debug, Clone)]
pub struct FsScope {
    root: PathBuf,
}

impl FsScope {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 相对路径 ⇒ 以家为基准；绝对路径 ⇒ 原样（不拦）。
    fn resolve(&self, p: &str) -> PathBuf {
        let path = Path::new(p);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        }
    }
}

/// 解析工具参数（空串 = 空对象，**不当错误**）。
fn parse_args(arguments: &str) -> anyhow::Result<Value> {
    if arguments.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(arguments)
        .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))
}

/// 统一的失败信封。
///
/// ⚠️ **失败也要给结构**（判据见 `docs/tool-design.md` §0.5.4）：
/// agent 需要知道「为什么失败、下一步怎么办」，不是一坨字符串。
fn err_envelope(code: &str, message: &str, hint: &str) -> String {
    json!({
        "error": code,
        "message": message,
        "hint": hint,
        "changed": []
    })
    .to_string()
}

// ══════════════════════════════════════════════════════════════
//  read
// ══════════════════════════════════════════════════════════════

/// 默认最多读多少行 —— 2 千行对上下文来说是安全量级（约 6–8 万字符）。
const READ_DEFAULT_LIMIT: usize = 2000;
/// 二进制嗅探：开头这么多字节里有 `\0` 就当二进制。
const BINARY_SNIFF_BYTES: usize = 8192;

pub struct ReadTool {
    scope: FsScope,
}

impl ReadTool {
    pub fn new(scope: FsScope) -> Self {
        Self { scope }
    }
}

#[async_trait]
impl Tool for ReadTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("read")
    }

    async fn call(&self, arguments: &str) -> anyhow::Result<String> {
        let args = parse_args(arguments)?;
        let Some(path) = args.get("path").and_then(|v| v.as_str()) else {
            return Ok(err_envelope(
                "missing_path",
                "read 需要 path 参数",
                "传一个文件路径，例如 {\"path\":\"notes.md\"}",
            ));
        };
        let abs = self.scope.resolve(path);

        // ── 分页参数 ──
        let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(READ_DEFAULT_LIMIT);

        // ── 元信息 ──
        let meta = match tokio::fs::metadata(&abs).await {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(err_envelope(
                    "not_found",
                    &format!("文件不存在：{}", abs.display()),
                    "确认路径拼对了。要看目录内容请用 bash 的 ls。",
                ))
            }
            Err(e) => {
                return Ok(err_envelope(
                    "metadata_failed",
                    &format!("读不了元信息：{e}"),
                    "可能是权限问题，或者路径中间某一级不是目录。",
                ))
            }
        };

        if meta.is_dir() {
            return Ok(err_envelope(
                "is_a_directory",
                &format!("这是一个目录，不是文件：{}", abs.display()),
                "看目录请用 bash：ls / find / tree",
            ));
        }

        // ── 二进制嗅探 ──
        // ⚠️ 不嗅探的话，agent 会把一张 PNG 当文本读，得到一堆乱码，
        //    然后可能试图「理解」它 —— 那是纯粹的浪费。
        let head = match tokio::fs::read(&abs).await {
            Ok(bytes) => bytes,
            Err(e) => {
                return Ok(err_envelope(
                    "read_failed",
                    &format!("读不了文件：{e}"),
                    "可能是权限问题，或者文件被独占锁住了。",
                ))
            }
        };

        let snout = &head[..head.len().min(BINARY_SNIFF_BYTES)];
        if snout.contains(&0) {
            return Ok(json!({
                "path": abs.display().to_string(),
                "error": "binary",
                "message": "这是二进制文件（图片 / PDF / 可执行等），不是文本",
                "hint": "别当文本读。要展示给用户看请用 legion_show；要处理请用 bash 调专门工具。",
                "bytes": head.len(),
                "changed": []
            })
            .to_string());
        }

        let text = String::from_utf8_lossy(&head);
        let all_lines: Vec<&str> = text.lines().collect();
        let total = all_lines.len();

        // 越界 offset ⇒ 如实说「没有那么多行」，别静默返回空
        if offset >= total && total > 0 {
            return Ok(err_envelope(
                "offset_out_of_range",
                &format!("offset={offset} 超出范围（文件只有 {total} 行）"),
                &format!("offset 从 0 开始，最大是 {}", total.saturating_sub(1)),
            ));
        }

        let end = (offset + limit).min(total);
        let slice = &all_lines[offset.min(total)..end];

        // 带行号（cat -n 风格）—— agent 引用行号时不会数错
        let numbered: String = slice
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{:>6}\t{}", offset + i + 1, l))
            .collect::<Vec<_>>()
            .join("\n");

        Ok(json!({
            "path": abs.display().to_string(),
            "content": numbered,
            "lines": slice.len(),
            "totalLines": total,
            "truncated": end < total,
            "status": {
                "offset": offset,
                "limit": limit,
                "encoding": "utf-8",
                "bytes": head.len()
            },
            // 读操作没有 changed —— 给 `[]` 不省略（agent 不用猜「是没变还是没报」）
            "changed": []
        })
        .to_string())
    }
}

// ══════════════════════════════════════════════════════════════
//  write
// ══════════════════════════════════════════════════════════════

pub struct WriteTool {
    scope: FsScope,
}

impl WriteTool {
    pub fn new(scope: FsScope) -> Self {
        Self { scope }
    }
}

#[async_trait]
impl Tool for WriteTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("write")
    }

    async fn call(&self, arguments: &str) -> anyhow::Result<String> {
        let args = parse_args(arguments)?;
        let (Some(path), Some(content)) = (
            args.get("path").and_then(|v| v.as_str()),
            args.get("content").and_then(|v| v.as_str()),
        ) else {
            return Ok(err_envelope(
                "missing_params",
                "write 需要 path 和 content 两个参数",
                "例如 {\"path\":\"a.txt\",\"content\":\"hello\"}",
            ));
        };
        let abs = self.scope.resolve(path);

        // ── 目标已存在？→ 这次是**覆盖**，必须回显 ──
        // 判据：写操作必须回显 changed。光回 {ok:true}，
        // agent 还得再调一次 read 才能确认自己干了什么。
        let before = tokio::fs::metadata(&abs).await.ok();
        if let Some(m) = &before {
            if m.is_dir() {
                return Ok(err_envelope(
                    "is_a_directory",
                    &format!("目标是目录，不能写文件：{}", abs.display()),
                    "换一个文件路径。",
                ));
            }
        }
        let old_bytes = before.as_ref().map(|m| m.len()).unwrap_or(0);
        let overwritten = before.is_some();

        // ── 父目录必须存在（不替 agent 猜「要不要建目录」）──
        if let Some(parent) = abs.parent() {
            if !parent.exists() {
                return Ok(err_envelope(
                    "no_parent",
                    &format!("父目录不存在：{}", parent.display()),
                    "先用 bash 的 mkdir -p 建目录，再回来写文件。",
                ));
            }
        }

        if let Err(e) = tokio::fs::write(&abs, content.as_bytes()).await {
            return Ok(err_envelope(
                "write_failed",
                &format!("写不进去：{e}"),
                "可能是权限问题，或者磁盘满了。",
            ));
        }

        Ok(json!({
            "path": abs.display().to_string(),
            "bytes": content.len(),
            "created": !overwritten,
            // ⚠️ 这个字段很重要：agent 不该在不知情的情况下毁掉别人的文件
            "overwritten": overwritten,
            "status": { "totalBytes": content.len() },
            "changed": if overwritten {
                // 只报真变了的：长度没变也可能是内容变了，所以两个都报
                json!([{ "field": "content", "from": format!("<{old_bytes} 字节>"), "to": format!("<{} 字节>", content.len()) }])
            } else {
                json!([{ "field": "created", "from": null, "to": abs.display().to_string() }])
            }
        })
        .to_string())
    }
}

// ══════════════════════════════════════════════════════════════
//  bash
// ══════════════════════════════════════════════════════════════

/// 默认超时。长任务可以给更大，但**别给超大值**（卡住的命令会白占一整轮）。
const BASH_DEFAULT_TIMEOUT: u64 = 120;
/// stdout / stderr 各截断到多少字节。
const BASH_MAX_OUTPUT: usize = 32 * 1024;

pub struct BashTool {
    scope: FsScope,
}

impl BashTool {
    pub fn new(scope: FsScope) -> Self {
        Self { scope }
    }
}

/// 杀掉整个**进程组**（`sh` + 它派生的一切）。
///
/// ⚠️ 为什么不是 `child.kill()`：那只杀 `sh` 本身。
/// `sh -c 'echo a; sleep 20'` 里的 `sleep` 会变成孤儿继续跑 ——
/// 实测过（agent 在慢通道里抓到的：工具报 timeout，`sleep` 的 PID 还在跑）。
///
/// 前提是子进程用 `process_group(0)` 起成了新进程组的组长（pgid = pid）。
///
/// Windows 上没有 `killpg` 这个概念 —— 那里退化成只杀直接子进程
/// （⚠️ 已知不足：Windows 上的孙进程杀不掉。要彻底得用 Job Object，
///   那是系统层的事，不在本次范围）。
fn kill_process_group(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    #[cfg(unix)]
    unsafe {
        // 负 pid = 「发给这个进程组」
        libc::kill(-(pid as i32), libc::SIGKILL);
    }
    #[cfg(not(unix))]
    {
        // 兜底：只能靠 kill_on_drop 杀直接子进程
        let _ = pid;
    }
}

/// shell 退出后，给读任务多少宽限把已缓冲的输出读干净。
///
/// ⚠️ 这只是「排空」，**不是**「等输出结束」—— 见 `bash` 里那段长注释：
/// 后台进程会继承管道写端，等 EOF 会一直等到它死。
const PIPE_DRAIN_GRACE: Duration = Duration::from_millis(200);

/// 把一个管道**分块**送进 channel（不攒到最后）。
///
/// 为什么不 `read_to_end` 然后返回整块：那个函数只在 EOF 时返回，
/// 而我们要在「shell 退出但后台进程还持有管道」时 abort 它 ——
/// 数据如果只在任务局部变量里，abort 就丢了（实测 stdout 变空）。
async fn pump<R>(mut pipe: Option<R>, tx: tokio::sync::mpsc::UnboundedSender<Vec<u8>>)
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut buf = [0u8; 8192];
    if let Some(p) = pipe.as_mut() {
        loop {
            match p.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    }
}

/// 把 channel 里已经到达的块收成一个 Vec。
fn drain_chunks(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) -> Vec<u8> {
    let mut out = Vec::new();
    while let Ok(chunk) = rx.try_recv() {
        out.extend_from_slice(&chunk);
    }
    out
}

fn truncate_bytes(s: &str, max: usize) -> (String, bool) {
    if s.len() <= max {
        return (s.to_string(), false);
    }
    // ⚠️ 按字节切可能切在 UTF-8 中间 —— `from_utf8_lossy` 兜住
    let cut = &s.as_bytes()[..max];
    (String::from_utf8_lossy(cut).to_string(), true)
}

#[async_trait]
impl Tool for BashTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("bash")
    }

    async fn call(&self, arguments: &str) -> anyhow::Result<String> {
        let args = parse_args(arguments)?;
        let Some(command) = args.get("command").and_then(|v| v.as_str()) else {
            return Ok(err_envelope(
                "missing_command",
                "bash 需要 command 参数",
                "例如 {\"command\":\"ls -la\"}",
            ));
        };
        let timeout_secs = args
            .get("timeout_secs")
            .and_then(|v| v.as_u64())
            .unwrap_or(BASH_DEFAULT_TIMEOUT);

        // ⭐ cwd 绑到 agent 自己的家 —— **不是沙箱**，是挡「最常见的一次事故」：
        //    `rm -rf *` / `git clean -fdx` / `npm init` 应该打在**家**里，
        //    不是打在 legion 源码根目录（进程启动目录）。
        //    agent 仍然能 `cd /` 跑掉 —— 那是刻意的（不拦）。
        let cwd = self.scope.root().to_path_buf();
        if !cwd.is_dir() {
            return Ok(json!({
                "error": "no_cwd",
                "message": format!("家目录不存在：{}", cwd.display()),
                "hint": "这是平台侧的问题（创建 agent 时该建好家），不是你的错 —— 告诉用户。",
                "changed": []
            })
            .to_string());
        }

        let started = Instant::now();

        // ⭐⭐ **超时必须真的把进程杀掉**（2026-10-26 慢通道发现的缺陷）
        //
        // 原来的写法是 `timeout(dur, cmd.output())` —— 那只是**放弃等待**，
        // 子进程照样跑。实测证据（agent 自己验的）：
        //
        //   > `sleep 20` 仍在运行（PID 45984，状态 `S+`，已运行 2 秒）。
        //   > 工具已经「超时放弃」了，但进程根本没有停
        //
        // `tokio` 的文档也明说：
        //   > a spawned process will, by default, **continue to execute
        //   > even after the `Child` handle has been dropped**
        //
        // 而且**光 `kill_on_drop` 不够**：`sh -c 'echo a; sleep 20'` 里
        // `sleep` 是 `sh` 的**子进程**，杀掉 `sh` 之后 `sleep` 会变孤儿。
        //
        // ⇒ 两步：
        //   ① `process_group(0)`：让 sh 成为**新进程组**的组长（pgid = pid）
        //   ② 超时时 `killpg(-pid)`：把**整组**杀掉（sh + 它派生的一切）
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c")
            .arg(command)
            .current_dir(&cwd)
            .kill_on_drop(true) // 兜底：万一下面那条路没走到
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(unix)]
        cmd.process_group(0); // 独立进程组 ⇒ 能整组杀

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                return Ok(err_envelope(
                    "spawn_failed",
                    &format!("起不了进程：{e}"),
                    "可能是 sh 不在 PATH，或者 cwd 不可访问。",
                ))
            }
        };
        // 先记下 pid —— 后面 killpg 要用
        let pid = child.id();

        // ⚠️⚠️ **不能用 `wait_with_output()`**（2026-10-26 CI 抓到的真 bug）
        //
        // 它**消费** `child`。超时的时候，future 被 drop ⇒ `child` 被 drop
        // ⇒ `kill_on_drop(true)` 先把 `sh` 杀了**并回收 pid** ⇒ 等轮到
        // `killpg(-pid)` 时，那个进程组已经失效了。
        //
        // 在 macOS 上碰巧赶上了（时序不同），**Linux CI 上没赶上** ——
        // 测试直接报「孙进程还活着」。
        //
        // ⇒ 改用 `child.wait()`（借 `&mut self`，**不消费**），
        //   这样 killpg 执行时 child 仍然活着，进程组一定有效。
        //
        // 代价：输出管道要**并发读**，否则子进程写满管道缓冲会卡死。
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        // ⚠️ 读任务**分块读 + channel 送出来**，不要 `read_to_end` 后返回整块。
        //
        // 因为：`read_to_end` 会一直读到 EOF，而**后台进程持有管道写端**时
        // EOF 永远不来 ⇒ 我们必须在 shell 退出后 abort 它。
        // 但如果数据在任务的局部变量里，abort 就**丢了**（实测：stdout 变空）。
        //
        // ⇒ 分块送 channel：abort 只是「不再等」，**已经读到的块还在**。
        let (tx_out, mut rx_out) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let (tx_err, mut rx_err) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();

        let mut read_out = tokio::spawn(pump(stdout_pipe, tx_out));
        let mut read_err = tokio::spawn(pump(stderr_pipe, tx_err));

        let wait = tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait()).await;

        let out = match wait {
            Ok(Ok(status)) => {
                // ⚠️⚠️ **不能 `read_out.await` 等 EOF**（2026-10-26 慢通道抓到的 bug）
                //
                // 现象（agent 报的）：`timeout_secs: 10`，命令体是后台起 daemon
                // + 立刻 echo，但工具跑了 **60027ms**，而且 `exitCode: 0`、没超时。
                //
                // 根因：**`sh` 退出 ≠ 输出结束**。
                //   `cd /tmp && nohup sleep 60 & echo hi`
                //   `&` 作用于整个 `cd … && …` 列表 ⇒ 会开一个**子 shell**
                //   ⇒ 子 shell **继承了 stdout 管道** ⇒ 它哪怕一个字都不写，
                //     也**持有写端** ⇒ `read_to_end` 等不到 EOF ⇒ 一直等到它死。
                //
                // 实测（同一台机器，`sleep 2` 做对照）：
                //   `sleep 2 >/dev/null & echo hi`              → 0.01s ✅
                //   `cd /tmp && sleep 2 >/dev/null & echo hi`   → 2.02s ❌
                //   `nohup sleep 2 >/dev/null & echo hi`        → 0.01s ✅
                //   `cd /tmp && nohup sleep 2 … & echo hi`      → 2.02s ❌（截图原样）
                //
                // ⇒ 语义应该是：**shell 退出 = 命令结束**。
                //   管道里剩下的东西读**一小段宽限**就够（shell 退出时它写的输出
                //   一定已经在管道缓冲里），读不完就 abort —— 绝不等 daemon 死。
                //
                // ⚠️ 为什么宽限是安全的：输出超过管道缓冲（64KB）时，shell 写会阻塞，
                //    而我们在并发读 ⇒ shell 退出时管道里剩的必然 ≤ 64KB，读完是毫秒级。
                // ⚠️⚠️ **不能无条件 `sleep(宽限)`**（2026-10-26 自查抓到）
                //
                // 第一版是 `sleep(PIPE_DRAIN_GRACE)` 然后 abort —— 能修好
                // 「等 daemon」的 bug，但代价是**每条命令都白等 200ms**：
                // 实测 `echo hi` 从几毫秒变成 **206ms**。
                //
                // ⇒ 正确语义：**读任务结束了就不等了**；只有它还在等（后台进程
                //   还持有管道）才用宽限兜底。
                //
                //   普通命令：shell 退出 + 管道 EOF ⇒ 读任务立刻结束 ⇒ 零等待
                //   有 daemon：shell 退出但管道没 EOF ⇒ 读任务挂着 ⇒ 宽限后 abort
                for task in [&mut read_out, &mut read_err] {
                    if tokio::time::timeout(PIPE_DRAIN_GRACE, &mut *task)
                        .await
                        .is_err()
                    {
                        task.abort();
                    }
                }
                std::process::Output {
                    status,
                    stdout: drain_chunks(&mut rx_out),
                    stderr: drain_chunks(&mut rx_err),
                }
            }
            Ok(Err(e)) => {
                read_out.abort();
                read_err.abort();
                return Ok(err_envelope(
                    "wait_failed",
                    &format!("等进程结束时出错：{e}"),
                    "进程可能被外部杀掉了。",
                ));
            }
            Err(_) => {
                // ⭐ 杀**整个进程组**（不是只杀 sh）—— 此刻 child 还活着，pgid 有效
                kill_process_group(pid);

                // ⚠️ 回收僵尸，但**绝不能无限等**。
                //
                // 原来的写法是裸 `child.wait().await` —— 如果 killpg 因为任何
                // 原因没生效（权限 / 平台差异 / pgid 失效），sh 会一直跑到命令
                // 自己结束（例：`sleep 30` 就等 30 秒）。
                // ⇒ 「超时」变成了「等更久」，比不超时还糟。
                //
                // 实测证据（2026-10-26 负向验证）：拿掉 killpg 后那条测试
                // **仍然通过**，但从 1.3 秒变成 **30.33 秒** —— 它就是等到
                // sleep 自然结束才去检查进程状态，自然「看不到活着的进程」。
                //
                // ⇒ 只给 2 秒：够 SIGKILL 生效，不够任何长命令自然跑完。
                let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;

                // 管道会在进程组死后 EOF，读任务自然结束
                read_out.abort();
                read_err.abort();

                // ⚠️ 超时**不是命令失败**，是「它跑太久了，我把它停了」——
                //    要说清楚「已终止」，否则 agent 会以为有个东西还在后台跑。
                return Ok(json!({
                    "error": "timeout",
                    "message": format!(
                        "命令超过 {timeout_secs} 秒还没结束，**已终止该进程组**"
                    ),
                    "hint": "换个更快的做法，或者把 timeout_secs 给大一点。                             ⚠️ 别盲目重试同样的命令 —— 它会再超时一次。",
                    "cwd": cwd.display().to_string(),
                    "status": { "killed": true, "timeoutSecs": timeout_secs },
                    "changed": []
                })
                .to_string());
            }
        };

        let duration_ms = started.elapsed().as_millis() as u64;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let (stdout_t, cut_out) = truncate_bytes(&stdout, BASH_MAX_OUTPUT);
        let (stderr_t, cut_err) = truncate_bytes(&stderr, BASH_MAX_OUTPUT);

        // ⚠️ 退出码非 0 **不算工具失败**（`grep` 没匹配到就是 1）。
        //    工具失败只有：超时 / 起不了进程 / cwd 不存在。
        Ok(json!({
            "exitCode": out.status.code(),
            "stdout": stdout_t,
            "stderr": stderr_t,
            "cwd": cwd.display().to_string(),
            "durationMs": duration_ms,
            "status": {
                "truncatedStdout": cut_out,
                "truncatedStderr": cut_err,
                "signaled": out.status.code().is_none()
            },
            "changed": []
        })
        .to_string())
    }
}

/// 造**绑了 scope** 的三个工具（read / write / bash）。
///
/// ⚠️ 每个 agent 调一次 —— 家不同，实例就不同。
/// 它们不是「全局工具」，所以给全体 agent 不构成跨房间。
pub fn scoped_tools(scope: FsScope) -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(ReadTool::new(scope.clone())),
        Arc::new(WriteTool::new(scope.clone())),
        Arc::new(BashTool::new(scope)),
    ]
}
