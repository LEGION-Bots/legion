//! **日志** —— 前后端统一 JSONL，崩溃也留证据。
//!
//! ## 它解决什么
//!
//! ides 的教训（煊的原话：**「被杀了、崩溃了，找不到地方留日志」**）：
//!
//! | ides 的病 | 本模块的对策 |
//! |---|---|
//! | Release 写死 `Level::ERROR`，正常运行一个字节都不写 | dev 打 DEBUG / prod 打 WARN，**留环境变量逃生通道** |
//! | `non_blocking` 的 channel 缓冲，强杀就丢 | **同步直写**，用户态零缓冲 |
//! | 日志分散，前后端时间轴对不上 | **单一写入者**（Rust），`ts` 统一由 Rust 打点 |
//! | 崩溃后不知道上次是怎么死的 | **session 哨兵**：有 start 无 end ⇒ 上次异常退出 |
//! | 崩场日志**写不进去就没有了**（Windows 发布版没有 stderr ⇒ 静默） | **两级落点**：主目录失败退到 `%TEMP%/legion-crash`，并把失败原因写进那条记录 |
//! | 只记「崩了」，不知道崩在哪一行 | panic hook **强制采 backtrace**（不看 `RUST_BACKTRACE` —— 用户机器上那变量不存在）|
//!
//! ## ⭐ 核心判据（2026-10-19 实测，见 issue #6）
//!
//! **`fsync` 不重要，用户态缓冲才是杀手。**
//!
//! `TerminateProcess`（`taskkill /F`、Defender 杀进程）只杀进程，
//! **不动内核 page cache** —— 数据只要 `write()` 出去，进程死不死它都在。
//!
//! 实测（写 100 条后强杀）：
//!
//! | 写法 | 存活 |
//! |---|---|
//! | 直接 `File::write_all` | **100 / 100** |
//! | `BufWriter` 不 flush | 0 / 100 |
//! | channel + 后台线程（慢） | 4 / 100 |
//!
//! ⇒ 本模块**只用 `File` 直写**，`File` 没有用户态缓冲，所以不需要（也不该）加 `flush`。
//! ⛔ **绝对不要给这里套 `BufWriter` 或 `tracing_appender::non_blocking`** ——
//! 那会让「崩溃时留不下日志」这个病原样复现。反向测试见 `tests::` 末尾。
//!
//! ## ⭐ 打什么：总判据
//!
//! **用户报 bug 时，这条日志能帮我定位吗？不能就别打。**
//!
//! 只打四类：
//!
//! | ✅ 打 | 为什么 |
//! |---|---|
//! | 失败 / 降级 / 重试（**带上下文**） | 「failed」不算日志 —— 没有上下文的错误等于没打 |
//! | 危险操作（删除 / 覆盖 / 起进程 / 改配置） | 出事时得知道「他干了什么」 |
//! | 用户可感知的状态变化 | 用户会说「刚才卡了一下」，得能对上 |
//! | 分支决策的理由（为什么走 A 不走 B） | 事后没法从结果反推 |
//!
//! ⚠️ **循环里打摘要，不打逐条** —— 10 万行只需一条。高频心跳同理。
//! ⚠️ **不碰敏感信息**（路径 / token / 记忆内容）—— 日志会被贴进 issue。
//!
//! ## 轮转与保留（照 logrotate 的四维度，桌面版没有 cron）
//!
//! | 维度 | 值 | 为什么 |
//! |---|---|---|
//! | 什么时候切 | **按天 + 单日超 10MB 也切** | 按天保住「出事那天」的完整上下文 |
//! | TTL | 7 天 | 照 logrotate 的 `maxage` |
//! | 硬上限 | 总量 50MB，超了删最旧 | ⭐ **这才是「怕刷爆」的保命项** |
//! | crash 单独留 | 30 天，不吃普通 TTL | **日志价值分布极不均匀**：99% 是噪音，1% 是崩溃现场 |
//!
//! ⚠️ **桌面应用没有 cron** ⇒ TTL 清理只能在**启动时**做，这是唯一自然的时机。
//!
//! ## 三个来源，一个文件
//!
//! | `src` | 谁在打 | 怎么进来的 |
//! |---|---|---|
//! | `rust` | legion 自己的 Rust | 直接 `write(LogRecord)` |
//! | `webui` | 前端 JS | `logWrite` IPC → [`crate::logging::LogWriter::write`] |
//! | `upstream` | `ides-*` 的 `tracing::*!` | [`tracing_bridge::LegionLayer`] |
//!
//! ⚠️ **`upstream` 那条是本模块的一部分，不是第二套日志系统** ——
//! 同一把锁、同一个文件、同一套轮转和保留策略。
//! （issue #31：没有 subscriber 时，上游专门为定位写的日志**整条消失**，
//! 连「我丢了一条」都不会说。）
//!
//! ## 一条纪律：这层不认识「agent」
//!
//! 跟 [`crate::paths`] 一样，只认传进来的目录。加一个 agent，这层一行都不用改。

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// ⭐ **上游 tracing 桥**（issue #31）—— 把 `ides-*` 的 `tracing` 事件写进本模块的 JSONL。
///
/// ⚠️ 它**复用**本模块的写入器（同步直写、轮转、级别过滤全都一样），
/// 只是多了一个 `LogSource::Upstream` 的入口 —— **不是第二套日志系统**。
pub mod tracing_bridge;

// ───────────────────────── 级别 ─────────────────────────

/// 日志级别（序数越大越啰嗦）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Error = 0,
    Warn = 1,
    Info = 2,
    Debug = 3,
    Trace = 4,
}

impl LogLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "error" => Some(Self::Error),
            "warn" | "warning" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            "trace" => Some(Self::Trace),
            _ => None,
        }
    }

    /// ⭐ **默认级别：dev 打 DEBUG，prod 打 WARN。**
    ///
    /// ⚠️ 这里**故意不是 ERROR** —— ides 就是写死 ERROR（`bootstrap.rs:381`），
    /// 结果正常运行一个字节都不写。WARN 记的是「**可能要出事**」（降级/重试/参数缺失），
    /// ERROR 只记「**已经出事了**」，光有后者等于只有尸体没有病史。
    ///
    /// ⚠️ prod 打 WARN 是**软控制**（控制写入量）；**防刷爆靠 [`LogConfig::max_total_bytes`] 那个硬上限**。
    /// 两件事别混：级别调音量，保留策略兜底。
    pub fn default_for_build() -> Self {
        if cfg!(debug_assertions) {
            Self::Debug
        } else {
            Self::Warn
        }
    }

    /// 解析最终生效的级别：**环境变量 `LEGION_LOG` 优先**（逃生通道，不用改代码重编译）。
    pub fn resolve() -> Self {
        std::env::var("LEGION_LOG")
            .ok()
            .and_then(|v| Self::parse(&v))
            .unwrap_or_else(Self::default_for_build)
    }
}

// ───────────────────────── 记录 ─────────────────────────

/// 日志来源 —— 前后端进**同一个文件**，靠这个字段分。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogSource {
    /// legion 自己的 Rust 代码
    Rust,
    /// 前端 JS（经 `logWrite` IPC 转发）
    Webui,
    /// ⭐ 上游 crate 的 `tracing` 事件（当前实测只有 `ides-gnm` 在用：
    /// `695308c` 上 8 处 `warn!/info!`）—— 由 [`tracing_bridge`] 的 Layer 桥进来（issue #31）。
    ///
    /// ⚠️ **不按 `target` 拆成多个 source**：那会让 `LogSource` 随上游模块增长，
    /// 而「是不是上游」才是排障时第一层要分的东西；具体哪条 crate 看 `fields.target`。
    Upstream,
}

impl LogSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Webui => "webui",
            Self::Upstream => "upstream",
        }
    }
}

/// 一条日志 —— **就是一行 JSON**。
///
/// ⚠️ `ts` 由 **Rust 统一打点**（`LogWriter::write` 里填），前端**不许自带时间戳** ——
/// 两个时钟一定对不上，混在一起的时间轴不如没有。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogRecord {
    /// ISO 8601 UTC，毫秒精度
    pub ts: String,
    pub src: LogSource,
    pub level: LogLevel,
    pub msg: String,
    /// 会话 id —— 崩溃检测（哨兵）靠它把 start / end / 中间的日志串起来
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// 结构化字段（命令名、耗时、错误码…）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<serde_json::Value>,
}

impl LogRecord {
    pub fn new(src: LogSource, level: LogLevel, msg: impl Into<String>) -> Self {
        Self {
            ts: String::new(), // 由 writer 填
            src,
            level,
            msg: msg.into(),
            session: None,
            fields: None,
        }
    }

    pub fn with_session(mut self, session: impl Into<String>) -> Self {
        self.session = Some(session.into());
        self
    }

    pub fn with_fields(mut self, fields: serde_json::Value) -> Self {
        self.fields = Some(fields);
        self
    }
}

// ───────────────────────── 配置 ─────────────────────────

/// 日志配置 —— 值都是实测/调研定的（见模块文档）。
#[derive(Debug, Clone)]
pub struct LogConfig {
    /// 日志目录（`~/.legion/logs`，**不进 OneDrive**）
    pub dir: PathBuf,
    /// ⭐ **crash 日志的第二落点**（默认 `%TEMP%/legion-crash`）。
    ///
    /// ## 为什么必须有（2026-11-29）
    ///
    /// 主目录写失败，在 macOS 上只是「少一个文件」—— stderr 还在，人还看得见。
    /// Windows 发布版不一样：`windows_subsystem = "windows"`（没有 stderr）、
    /// panic hook 又只能吞掉错误 ⇒ 目录不可写 / 杀软拦 / 家目录解析错时
    /// **百分之百静默**：没文件、没输出、没线索。那正是「Windows 那边 crash 日志丢了」。
    ///
    /// ## 为什么是临时目录
    ///
    /// 主目录失败通常是**它自己或它的父目录**不可写；同一个父目录下的兄弟目录
    /// （`logs-fallback` 之类）会一起失败。临时目录是唯一「另一个所有者 / 另一套 ACL」的地方。
    ///
    /// ⚠️ 代价说清：`%TEMP%` 会被系统 / 清理工具回收 ⇒ 它是**救急落点，不是正常落点**。
    /// ⚠️ 可配不是为了给人配，是为了测试能有一个干净的兜底目录（见 `tests::cfg`）。
    pub fallback_dir: PathBuf,
    /// 低于这个级别不写
    pub level: LogLevel,
    /// 单文件上限（超了就切下一个序号）
    pub max_file_bytes: u64,
    /// 普通日志保留天数（启动时清理）
    pub keep_days: u64,
    /// 崩溃日志保留天数（独立 TTL —— 那是 1% 最值钱的）
    pub crash_keep_days: u64,
    /// ⭐ **总量硬上限**（跨所有文件），超了删最旧
    pub max_total_bytes: u64,
}

impl LogConfig {
    /// 默认值（10MB / 7 天 / 30 天 / 50MB / `%TEMP%/legion-crash`）。
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            fallback_dir: crash_fallback_dir(),
            level: LogLevel::resolve(),
            max_file_bytes: 10 * 1024 * 1024,
            keep_days: 7,
            crash_keep_days: 30,
            max_total_bytes: 50 * 1024 * 1024,
        }
    }
}

// ───────────────────────── 文件名 ─────────────────────────

const LEGION_PREFIX: &str = "legion-";
const CRASH_PREFIX: &str = "crash-";

/// `legion-2026-10-19.jsonl` / `legion-2026-10-19.1.jsonl`
fn legion_file_name(day: &str, seq: u32) -> String {
    if seq == 0 {
        format!("{LEGION_PREFIX}{day}.jsonl")
    } else {
        format!("{LEGION_PREFIX}{day}.{seq}.jsonl")
    }
}

/// 兜底的 crash 目录（`%TEMP%/legion-crash`）—— 见 [`LogConfig::fallback_dir`]。
///
/// ⚠️ 目录名带 `legion-` 前缀：临时目录是公共的，出问题时得一眼看出「这是我们的文件」；
/// 清理也只动这个目录里的 `crash-*.jsonl`（`date_of` 认不出来的一律不碰）。
pub fn crash_fallback_dir() -> PathBuf {
    std::env::temp_dir().join("legion-crash")
}

/// `crash-2026-10-19T11-30-00.jsonl`（`:` 换成 `-`，Windows 文件名不允许冒号）
pub fn crash_file_name(ts: &str) -> String {
    // clippy::collapsible_str_replace —— 一次 replace 传字符集合，少一次中间 String 分配
    let safe = ts.replace([':', '.'], "-");
    format!("{CRASH_PREFIX}{safe}.jsonl")
}

/// 从文件名里抠出日期部分（`legion-2026-10-19.1.jsonl` → `2026-10-19`）。
///
/// 抠不出来（不是我们的文件）返回 `None` ⇒ 清理时**不碰**。
fn date_of(file_name: &str) -> Option<String> {
    let stem = file_name.strip_suffix(".jsonl")?;
    if let Some(rest) = stem.strip_prefix(LEGION_PREFIX) {
        // 2026-10-19 或 2026-10-19.1
        return Some(rest.split('.').next()?.to_string());
    }
    if let Some(rest) = stem.strip_prefix(CRASH_PREFIX) {
        // 2026-10-19T11-30-00
        return Some(rest.split('T').next()?.to_string());
    }
    None
}

// ─────────────────────── panic 现场 ────────────────────────────

/// crash 记录里最多留多少行 backtrace。
///
/// ⚠️ 栈是**从内往外**排的：前几帧永远是 `std::backtrace` 自己的框架、
/// 真正有用的是中段（我们的代码）⇒ **截尾不截头**，宁可丢最外层的 runtime 起始帧。
pub const CRASH_BACKTRACE_MAX_LINES: usize = 100;

/// 采一份 backtrace —— **强制采集**，不看 `RUST_BACKTRACE`。
///
/// ## 为什么必须 `force_capture`（2026-11-29）
///
/// `Backtrace::capture()` 尊重 `RUST_BACKTRACE`：用户机器上那个变量**不存在**
/// ⇒ 它返回 `disabled`，一条帧都没有。而「用户机器上崩了」正是唯一需要它的场景 ——
/// 让它依赖一个没人会设的环境变量，等于这个字段永远为空。
///
/// ## 发布版会掉符号（本函数在那种情况下**主动声明**，不冒充有栈）
///
/// `[profile.release] strip = true` ⇒ 符号表被剥掉。实测（同一份源码 `rustc -O -C strip=…`
/// 三次编译，2026-11-29）：
///
/// | strip | 帧名 | 帧数 |
/// |---|---|---|
/// | `none` | 正常（含内联帧） | 24 |
/// | `debuginfo` | 正常（**无**内联帧） | 13 |
/// | `symbols`（= 我们的 release） | **12 / 13 是 `__mh_execute_header`** | 13 |
///
/// ⇒ 这里先数一下未解析帧，把「这份栈没用」写在**第一行**。
///
/// ⚠️ 以上是 `-O` 构建的结论：**dev 构建（无优化）能出 `函数名 + 文件:行`**，
/// 实测探针里能看到 `crash_probe::deep at ...:8:9`。
pub fn capture_backtrace() -> String {
    let text = std::backtrace::Backtrace::force_capture().to_string();
    if text.trim().is_empty() {
        return "<unavailable>".to_string();
    }

    let unresolved = text
        .lines()
        .filter(|l| l.trim_end().ends_with("__mh_execute_header"))
        .count();

    let mut out = String::new();
    if unresolved > 0 {
        out.push_str(&format!(
            "⚠️ {unresolved} 帧无符号（release 剥了符号表，只剩地址）—— \
             要能读请用 dev 包，或重新考虑 `[profile.release] strip`\n"
        ));
    }
    for (i, line) in text.lines().enumerate() {
        if i >= CRASH_BACKTRACE_MAX_LINES {
            out.push_str("... <截断，要完整栈调大 CRASH_BACKTRACE_MAX_LINES>\n");
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

// ───────────────────────── 写入器 ─────────────────────────

struct State {
    file: Option<File>,
    day: String,
    seq: u32,
    /// 当前文件已写字节数
    bytes: u64,
}

/// 日志写入器。
///
/// ⚠️ **内部用 `Mutex` 保护 `File`**，但**不用任何用户态缓冲** ——
/// 每次 `write` 都直接落进内核。锁只保证「不交错」，不攒数据。
pub struct LogWriter {
    cfg: LogConfig,
    state: Mutex<State>,
    /// `(UTC 秒, 本地相对 UTC 的偏移秒)` —— 单测把「现在」钉成一个固定时刻用；
    /// 生产恒为 `None`（走真实时钟）。
    fixed_clock: Option<(u64, i32)>,
}

impl LogWriter {
    pub fn new(cfg: LogConfig) -> Self {
        Self::with_clock(cfg, None)
    }

    fn with_clock(cfg: LogConfig, fixed_clock: Option<(u64, i32)>) -> Self {
        Self {
            cfg,
            state: Mutex::new(State {
                file: None,
                day: String::new(),
                seq: 0,
                bytes: 0,
            }),
            fixed_clock,
        }
    }

    /// 单测用：把「现在」钉成 `utc_secs`（本地偏移 `local_offset_secs`）。
    ///
    /// ⚠️ #1767 的凌晨边界（本地 00:30 / 07:59 / 08:01）要能验**实际写出的文件名** ——
    /// 拿真实时钟跑测试等于「看跑测试那会儿几点了」，白天恒绿。
    #[cfg(test)]
    fn new_at(cfg: LogConfig, utc_secs: u64, local_offset_secs: i32) -> Self {
        Self::with_clock(cfg, Some((utc_secs, local_offset_secs)))
    }

    pub fn config(&self) -> &LogConfig {
        &self.cfg
    }

    /// 低于阈值的级别直接丢（不序列化、不碰锁）。
    pub fn enabled(&self, level: LogLevel) -> bool {
        level <= self.cfg.level
    }

    /// ⭐ **写一条 —— 同步直写，写完就落进内核。**
    ///
    /// 返回的 `io::Result` **不要吞**：磁盘满 / 权限错时调用方要知道
    /// （但日志失败**不能**让业务崩，调用方自行决定忽略）。
    pub fn write(&self, mut record: LogRecord) -> std::io::Result<()> {
        if !self.enabled(record.level) {
            return Ok(());
        }

        // 「现在是哪一刻」：生产取真实时钟；单测可以把它钉死（`new_at`）。
        let (secs, offset, millis) = match self.fixed_clock {
            Some((secs, offset)) => (secs, offset, 0),
            None => {
                let t = chrono::Local::now();
                (
                    t.timestamp() as u64,
                    t.offset().local_minus_utc(),
                    t.timestamp_subsec_millis(),
                )
            }
        };
        let now = format_iso8601(secs, millis);
        // ⚠️ `ts` 保持 UTC（存储统一），但「今天是哪一天」这个 key 走**本地日历日**（#1767）：
        //    原来用 UTC 日期 ⇒ 东八区下换日发生在本地 08:00，本地 00:00–08:00 写的日志
        //    会落进前一天的文件（真盘实测：`legion-2026-12-23.jsonl` 里装着本地 12-24 凌晨的日志）。
        let day = local_day_from_unix(secs, offset);
        record.ts = now;

        let mut line = serde_json::to_string(&record)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        line.push('\n');
        let line_bytes = line.as_bytes();

        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());

        // ① 跨天了 或 ② 单文件超限 ⇒ 切下一个文件
        let need_rotate = st.file.is_none()
            || st.day != day
            || st.bytes + line_bytes.len() as u64 > self.cfg.max_file_bytes;

        if need_rotate {
            let (next_day, next_seq) = if st.day == day && st.file.is_some() {
                (day.clone(), st.seq + 1)
            } else {
                (day.clone(), 0)
            };
            let path = self.cfg.dir.join(legion_file_name(&next_day, next_seq));
            std::fs::create_dir_all(&self.cfg.dir)?;
            // Append：即使同名文件已存在也不覆盖（多进程/重启场景）
            let f = OpenOptions::new().create(true).append(true).open(&path)?;
            st.bytes = f.metadata().map(|m| m.len()).unwrap_or(0);
            st.file = Some(f);
            st.day = next_day;
            st.seq = next_seq;
        }

        if let Some(f) = st.file.as_mut() {
            // ⭐ 这里就是全部：直接 write 进内核。
            //    File 没有用户态缓冲 ⇒ 不需要 flush，也不该包 BufWriter。
            f.write_all(line_bytes)?;
            st.bytes += line_bytes.len() as u64;
        }
        Ok(())
    }

    /// 写一条 **crash 日志**（独立文件名 + 独立 TTL，不吃普通轮转）。
    ///
    /// 用在 panic hook / 前端致命的错误现场 —— 那条记录值得单独留 30 天。
    ///
    /// ## 两级落点（2026-11-29）：**写不进去不是结束**
    ///
    /// ① `cfg.dir` → ② `cfg.fallback_dir`（临时目录）。
    /// 主目录失败时把原因写进那条记录（`legionCrashWriteError` +
    /// `legionCrashPrimaryDir`）再退到兜底目录 ⇒ 「为什么这份在 temp 里」当场可答。
    ///
    /// 返回的 `PathBuf` 是**实际**落盘的路径，不是「我们以为它会去的那个」。
    /// 两级都失败才返回 `Err`，且错误里带两边的原因。
    pub fn write_crash(&self, record: LogRecord) -> std::io::Result<PathBuf> {
        let now = now_iso8601();
        match write_crash_into(&self.cfg.dir, &record, &now) {
            Ok(path) => Ok(path),
            Err(primary) => {
                let mut rec = record;
                rec.fields = Some(merge_fields(
                    rec.fields.take(),
                    serde_json::json!({
                        "legionCrashWriteError": primary.to_string(),
                        "legionCrashPrimaryDir": self.cfg.dir.to_string_lossy(),
                    }),
                ));
                write_crash_into(&self.cfg.fallback_dir, &rec, &now).map_err(|secondary| {
                    std::io::Error::new(
                        secondary.kind(),
                        format!(
                            "crash 日志无路可写：{} 失败（{primary}），兜底 {} 也失败（{secondary}）",
                            self.cfg.dir.display(),
                            self.cfg.fallback_dir.display(),
                        ),
                    )
                })
            }
        }
    }

    /// ⭐ **启动时清理**（桌面没有 cron，这是唯一自然的时机）。
    ///
    /// 三步：① 普通日志超 TTL 删 ② crash 超自己的 TTL 删 ③ 总量超硬上限，删最旧。
    ///
    /// 返回删掉的文件数（测试与观测用）。
    pub fn cleanup(&self) -> std::io::Result<usize> {
        cleanup_dir(&self.cfg)
    }
}

/// 清理实现 —— 拆成自由函数，好单测（不需要先构造 writer）。
///
/// ⚠️ **两个目录各清各的**（主目录 + 兜底目录，2026-11-29）：兜底目录里的
/// crash 文件也是我们写的，不扫它就成了「临时目录里慢慢攒垃圾，谁也不知道」。
/// 各目录**各自算**自己的总量上限（不合并计数）—— 两个目录的预算本来就该分开。
pub fn cleanup_dir(cfg: &LogConfig) -> std::io::Result<usize> {
    // ⚠️ 两个目录都要**尝试**：主目录读不了（权限/被文件挡住）时直接 `?` 返回，
    //    会连兜底目录一起放弃 —— 那就成了「静默不清理」。
    //    所以这里两边都跑，成功的先算上，错误最后合并报。
    let mut removed = 0usize;
    let mut errs: Vec<String> = Vec::new();
    let mut dirs: Vec<&std::path::Path> = vec![&cfg.dir];
    // 同一个目录别清两遍
    if cfg.fallback_dir != cfg.dir {
        dirs.push(&cfg.fallback_dir);
    }
    for dir in dirs {
        match cleanup_one(dir, cfg) {
            Ok(n) => removed += n,
            Err(e) => errs.push(format!("{}（{e}）", dir.display())),
        }
    }
    if errs.is_empty() {
        Ok(removed)
    } else {
        Err(std::io::Error::other(format!(
            "日志清理失败：{}",
            errs.join("；")
        )))
    }
}

/// 清一个目录：三步 ① 普通日志超 TTL 删 ② crash 超自己的 TTL 删 ③ 总量超硬上限，删最旧。
fn cleanup_one(dir: &Path, cfg: &LogConfig) -> std::io::Result<usize> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };

    let today = local_today();
    let mut files: Vec<(PathBuf, String, u64, bool)> = Vec::new(); // (path, date, size, is_crash)

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(date) = date_of(&name) else {
            continue; // 不是我们的文件，不碰
        };
        let is_crash = name.starts_with(CRASH_PREFIX);
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        files.push((entry.path(), date, size, is_crash));
    }

    let mut removed = 0usize;

    // ① / ② 按各自 TTL 删
    for (path, date, _, is_crash) in &files {
        let keep = if *is_crash {
            cfg.crash_keep_days
        } else {
            cfg.keep_days
        };
        // ⚠️ 方向：days_between(earlier, later) = later - earlier。
        //    要算「文件多久以前」= today - file_date ⇒ 参数顺序是 (date, today)。
        // 短路语义与原来一致：只有超了 TTL 才去删文件
        if days_between(date, &today) > keep && std::fs::remove_file(path).is_ok() {
            removed += 1;
        }
    }

    // ③ 总量硬上限：按日期从旧到新删（优先删普通日志，crash 最后动）
    let mut survivors: Vec<&(PathBuf, String, u64, bool)> =
        files.iter().filter(|(p, _, _, _)| p.exists()).collect();
    let mut total: u64 = survivors.iter().map(|(_, _, s, _)| *s).sum();

    if total > cfg.max_total_bytes {
        survivors.sort_by(|a, b| {
            // crash 排后面（更晚被删）；同类型按日期旧的先删
            a.3.cmp(&b.3).then_with(|| a.1.cmp(&b.1))
        });
        for (path, _, size, _) in survivors {
            if total <= cfg.max_total_bytes {
                break;
            }
            if std::fs::remove_file(path).is_ok() {
                total = total.saturating_sub(*size);
                removed += 1;
            }
        }
    }

    Ok(removed)
}

/// 往指定目录写一份 crash 记录，返回**实际**路径。
///
/// ⚠️ 这里不吞错：`write_crash` 靠 `Err` 判断要不要退到兜底目录。
fn write_crash_into(dir: &Path, record: &LogRecord, now: &str) -> std::io::Result<PathBuf> {
    let mut rec = record.clone();
    rec.ts = now.to_string();
    let mut line = serde_json::to_string(&rec)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push('\n');

    std::fs::create_dir_all(dir)?;
    let path = dir.join(crash_file_name(now));
    let mut f = OpenOptions::new().create(true).append(true).open(&path)?;
    f.write_all(line.as_bytes())?;
    Ok(path)
}

/// 把 `extra` 合进已有 fields（不丢原本的东西）。
///
/// ⚠️ 已有 fields **不是对象**时（前端可能塞字符串 / 数组）不能直接盖掉 ——
/// 包成 `originalFields` 一起留着。丢报错信息比没有字段更坏。
fn merge_fields(
    existing: Option<serde_json::Value>,
    extra: serde_json::Value,
) -> serde_json::Value {
    let mut out = match existing {
        Some(serde_json::Value::Object(m)) => m,
        Some(other) => {
            let mut m = serde_json::Map::new();
            m.insert("originalFields".to_string(), other);
            m
        }
        None => serde_json::Map::new(),
    };
    if let serde_json::Value::Object(e) = extra {
        for (k, v) in e {
            out.insert(k, v);
        }
    }
    serde_json::Value::Object(out)
}

// ───────────────────────── session 哨兵 ─────────────────────────

/// 上次启动留下的「有 start 无 end」的会话 = **上次异常退出**。
///
/// ⭐ **这是本模块最重要的一条设计**：进程被强杀时**没有机会写"我要死了"**，
/// 所以反过来 —— **下次启动时才判定**。
///
/// 结构性保证：**不需要死前的代码能执行，只需要死前的数据已落盘。**
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashedSession {
    pub session: String,
    /// 该 session 最后一条日志的 ts（= 我们能看到的最接近「死」的时刻）
    pub last_seen: String,
}

/// 扫最近 `lookback_days` 天的日志，找出没写 end 的 session。
pub fn find_crashed_sessions(dir: &Path, lookback_days: u64) -> Vec<CrashedSession> {
    let today = local_today();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };

    let mut started: Vec<String> = Vec::new();
    let mut ended: Vec<String> = Vec::new();
    // session → 该 session 最后一条日志的 ts（能定位到「死在什么时刻」）
    let mut last_seen: std::collections::HashMap<String, String> = std::collections::HashMap::new();

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(date) = date_of(&name) else { continue };
        // 方向：days_between(earlier, later) = later - earlier ⇒ (date, today)
        if days_between(&date, &today) > lookback_days {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        for line in text.lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let Some(session) = v.get("session").and_then(|s| s.as_str()) else {
                continue;
            };
            let msg = v.get("msg").and_then(|s| s.as_str()).unwrap_or("");
            let ts = v
                .get("ts")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            // ⚠️ **跳过「崩溃报告」自己写的那一行**（issue #204）。
            //
            // # 为什么必须跳过
            //
            // 历史上这条警告是 `.with_session(crashed.session)` 写的 ——
            // 于是「任何带 session 的行都推进 last_seen」把它算成了**崩溃会话的日志**，
            // `last_seen` 从「最接近死的时刻」被抹成「上次启动的时刻」，
            // **恰好把崩溃检测最想要的那个信息毁掉**。
            //
            // 实测（2026-11-05）：19 个未闭合 session 的 last_seen 全是同一时刻
            // `04:47:13`，而那一刻写入的 19 条正是这些警告本身。
            //
            // # 为什么写入侧改了还要在这儿兜底
            //
            // 写入侧已改成带**当前** session（见 `logging_bridge`），新数据不再污染。
            // 但**旧日志已经污染了**，只改写入侧治不了历史文件 ⇒ 读侧按 msg 跳过。
            if msg == SESSION_CRASHED_NOTICE {
                continue;
            }

            // 任何带 session 的行都推进 last_seen（取 ts 最大的那条）
            let entry_ts = last_seen.entry(session.to_string()).or_default();
            if ts > *entry_ts {
                *entry_ts = ts;
            }

            match msg {
                SESSION_START => started.push(session.to_string()),
                SESSION_END => ended.push(session.to_string()),
                _ => {}
            }
        }
    }

    let mut out: Vec<CrashedSession> = started
        .into_iter()
        .filter(|s| !ended.contains(s))
        .map(|session| {
            let seen = last_seen.get(&session).cloned().unwrap_or_default();
            CrashedSession {
                session,
                last_seen: seen,
            }
        })
        .collect();
    out.sort_by(|a, b| a.last_seen.cmp(&b.last_seen));
    out
}

/// 哨兵消息 —— **消息文本就是协议**，别改字面量（旧日志还要能认）。
pub const SESSION_START: &str = "session_start";
pub const SESSION_END: &str = "session_end";

/// 「上次会话异常退出」这条崩溃报告的 msg 字面量（issue #204）。
///
/// ⚠️ **读写两侧共用这一份**：
/// - **写**：`logging_bridge::init` 报告崩溃时用它
/// - **读**：`find_crashed_sessions` 靠它**跳过**这些行
///
/// 两边必须一致 —— 否则扫描会把报告行算成崩溃会话自己的日志，
/// 把 `last_seen` 污染成「上次启动的时刻」（就是 #204 那个 bug）。
///
/// 和上面两个哨兵一样，**字面量不能改**（旧日志里已经是这个串）。
pub const SESSION_CRASHED_NOTICE: &str = "上次会话异常退出（有 start 无 end）";

// ───────────────────────── 时间（纯函数，可单测）─────────────────────────

/// 当前 UTC 时间，ISO 8601 毫秒精度（`2026-10-19T03:30:00.123Z`）。
pub fn now_iso8601() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format_iso8601(d.as_secs(), d.subsec_millis())
}

/// 从 Unix 秒算 ISO 8601 —— **纯函数，不依赖 chrono**（好测）。
fn format_iso8601(secs: u64, millis: u32) -> String {
    let (y, mo, d, h, mi, s) = civil_from_unix(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{millis:03}Z")
}

/// ISO 8601 → 日期部分（`2026-10-19`）。
///
/// ⚠️ 这是 **UTC 的日期部分** —— `ts` 字段用。文件名 / 切日 / TTL / crash 扫描
/// 用的是 [`local_today`]，别拿这个去当「今天」（#1767）。
/// 生产代码里已经没人该调它了（只剩测试当负对照）⇒ `#[cfg(test)]`。
#[cfg(test)]
fn today_from_iso(iso: &str) -> String {
    iso.split('T').next().unwrap_or(iso).to_string()
}

/// 本地时区的「今天」（`YYYY-MM-DD`）—— 文件名 / 跨天轮转 / TTL / crash 扫描共用这一个 key。
///
/// ⚠️ **不要**换成 `expect_local_today()`（UTC 日期）：
/// 东八区下那等于「本地 08:00 才换日」，本地凌晨的日志会写进前一天的文件。
fn local_today() -> String {
    let now = chrono::Local::now();
    local_day_from_unix(now.timestamp() as u64, now.offset().local_minus_utc())
}

/// 给定 UTC 秒 + 本地相对 UTC 的偏移秒数 → 该时刻的**本地日历日**（`YYYY-MM-DD`）。
///
/// 纯函数（偏移当参数传）：单测能注入「本地 00:30 / 07:59 / 08:01」三个点，
/// 不用依赖跑测那台机器的时区。
fn local_day_from_unix(secs: u64, offset_secs: i32) -> String {
    let shifted = secs as i64 + offset_secs as i64;
    let (y, m, d) = civil_from_days(shifted.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Unix 秒 → (年, 月, 日, 时, 分, 秒)，UTC。
///
/// 算法：Howard Hinnant 的 `civil_from_days`（无闰年表、无循环）。
fn civil_from_unix(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, mo, d) = civil_from_days(days);
    (
        y,
        mo,
        d,
        (rem / 3600) as u32,
        ((rem % 3600) / 60) as u32,
        (rem % 60) as u32,
    )
}

///
/// ⚠️ `pub(crate)`：感知层（[`crate::sensing`]）也要算日期 —— **同一份算法只留一处**，
/// 不要让第二个人再写一遍（写错了不会有人发现，因为两边都能"看起来正常"）。
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 两个 `YYYY-MM-DD` 相差几天（后者比前者晚多少天）。
///
/// 只支持格里高利历 1970 之后的日期；解析失败返回 0（**保守**：不删）。
fn days_between(earlier: &str, later: &str) -> u64 {
    let (Some(a), Some(b)) = (parse_date(earlier), parse_date(later)) else {
        return 0;
    };
    (b - a).max(0) as u64
}

fn parse_date(s: &str) -> Option<i64> {
    let mut it = s.split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    let d: i64 = it.next()?.parse().ok()?;
    Some(days_from_civil(y, m as u32, d as u32))
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

// ───────────────────────── 测试 ─────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的「今天」—— 用 chrono 的本地日期分量算，**不调被测的 `local_today()`**
    /// （同义反复的断言证明不了任何事）。
    fn expect_local_today() -> String {
        chrono::Local::now().format("%Y-%m-%d").to_string()
    }

    fn cfg(dir: &Path) -> LogConfig {
        LogConfig {
            dir: dir.to_path_buf(),
            // ⚠️ 兜底目录**必须**指进临时目录树里：默认值是真实的 `%TEMP%/legion-crash`，
            //    测试往里写（或调 cleanup）就是污染真机数据 —— 而 cleanup 会真的删文件。
            fallback_dir: dir.join("fallback"),
            level: LogLevel::Trace,
            max_file_bytes: 1024,
            keep_days: 7,
            crash_keep_days: 30,
            max_total_bytes: 1_000_000,
        }
    }

    #[test]
    fn iso8601_epoch_is_1970() {
        assert_eq!(format_iso8601(0, 0), "1970-01-01T00:00:00.000Z");
    }

    #[test]
    fn iso8601_known_timestamps() {
        // 2026-10-19T03:30:00Z  —— 用两条已知点校验，防止闰年算错
        assert_eq!(format_iso8601(1_761_000_000, 0), "2025-10-20T22:40:00.000Z");
        assert_eq!(
            format_iso8601(1_761_000_000, 123),
            "2025-10-20T22:40:00.123Z"
        );
        // 闰日
        assert_eq!(format_iso8601(1_582_934_400, 0), "2020-02-29T00:00:00.000Z");
    }

    #[test]
    fn date_roundtrip() {
        for iso in [
            "2026-10-19T03:30:00.000Z",
            "1970-01-01T00:00:00.000Z",
            "2024-02-29T12:00:00.000Z",
        ] {
            let day = today_from_iso(iso);
            assert_eq!(days_between(&day, &day), 0, "{iso} 自己跟自己应该是 0 天");
        }
    }

    /// ⭐ #1767：日志按**本地零点**切日，不是 UTC 零点。
    ///
    /// 东八区下：本地 00:30 / 07:59（UTC 还在前一天）→ 算新的一天；
    /// 本地 08:01（UTC 也刚过零点）→ 同一天。
    #[test]
    fn local_day_switches_at_local_midnight_not_utc() {
        const CST: i32 = 8 * 3600;
        let secs = |iso: &str| {
            chrono::DateTime::parse_from_rfc3339(iso)
                .unwrap()
                .timestamp() as u64
        };

        // 本地 12-23 23:59 = UTC 12-23 15:59 ⇒ 12-23
        assert_eq!(
            local_day_from_unix(secs("2026-12-23T15:59:00Z"), CST),
            "2026-12-23"
        );
        // 本地 12-24 00:30 = UTC 12-23 16:30 ⇒ 12-24
        assert_eq!(
            local_day_from_unix(secs("2026-12-23T16:30:00Z"), CST),
            "2026-12-24"
        );
        // 本地 12-24 07:59 = UTC 12-23 23:59 ⇒ 12-24
        assert_eq!(
            local_day_from_unix(secs("2026-12-23T23:59:00Z"), CST),
            "2026-12-24"
        );
        // 本地 12-24 08:01 = UTC 12-24 00:01 ⇒ 12-24
        assert_eq!(
            local_day_from_unix(secs("2026-12-24T00:01:00Z"), CST),
            "2026-12-24"
        );

        // ⚠️ 负对照：UTC 判日在同一时刻给的是**前一天** —— 那就是修之前的行为
        assert_eq!(today_from_iso("2026-12-23T16:30:00.000Z"), "2026-12-23");
    }

    /// ⭐ #1767：**实际写出的文件名**按本地零点切 —— 把「现在」钉死在三个边界点上验。
    ///
    /// 用 `new_at` 注入固定时刻（不靠跑测试那会儿几点了）；偏移传东八区。
    #[test]
    fn write_names_file_by_local_day() {
        const CST: i32 = 8 * 3600;
        let secs = |iso: &str| {
            chrono::DateTime::parse_from_rfc3339(iso)
                .unwrap()
                .timestamp() as u64
        };

        for (iso, expect_file) in [
            // 本地 12-23 23:59 → 还是 12-23
            ("2026-12-23T15:59:00Z", "legion-2026-12-23.jsonl"),
            // 本地 12-24 00:30（UTC 还在 12-23）→ 新的一天
            ("2026-12-23T16:30:00Z", "legion-2026-12-24.jsonl"),
            // 本地 12-24 07:59（UTC 还在 12-23）→ 还是 12-24
            ("2026-12-23T23:59:00Z", "legion-2026-12-24.jsonl"),
            // 本地 12-24 08:01（UTC 刚过零点）→ 12-24
            ("2026-12-24T00:01:00Z", "legion-2026-12-24.jsonl"),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let w = LogWriter::new_at(cfg(tmp.path()), secs(iso), CST);
            w.write(LogRecord::new(LogSource::Rust, LogLevel::Info, "hi"))
                .unwrap();

            let names: Vec<String> = std::fs::read_dir(tmp.path())
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect();
            assert_eq!(names, vec![expect_file.to_string()], "时刻 {iso}");

            // `ts` 字段仍然是 UTC（只改文件名/切日的 key，存储口径不动）
            let text = std::fs::read_to_string(tmp.path().join(expect_file)).unwrap();
            let v: serde_json::Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
            assert!(
                v["ts"].as_str().unwrap().ends_with('Z'),
                "ts 要留 UTC：{}",
                v["ts"]
            );
        }
    }

    #[test]
    fn days_between_counts_forward() {
        assert_eq!(days_between("2026-10-19", "2026-10-20"), 1);
        assert_eq!(days_between("2026-10-19", "2026-10-26"), 7);
        assert_eq!(days_between("2026-02-28", "2026-03-01"), 1); // 2026 非闰年
        assert_eq!(days_between("2024-02-28", "2024-03-01"), 2); // 2024 闰年
    }

    #[test]
    fn days_between_is_conservative_on_bad_input() {
        // 解析不出来 ⇒ 0 ⇒ 清理逻辑不会误删
        assert_eq!(days_between("garbage", "2026-10-19"), 0);
        assert_eq!(days_between("2026-10-19", "nope"), 0);
    }

    #[test]
    fn level_filtering_respects_threshold() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = cfg(tmp.path());
        c.level = LogLevel::Warn;
        let w = LogWriter::new(c);

        assert!(w.enabled(LogLevel::Error));
        assert!(w.enabled(LogLevel::Warn));
        assert!(!w.enabled(LogLevel::Info)); // ← prod 默认就是这个行为
        assert!(!w.enabled(LogLevel::Trace));
    }

    #[test]
    fn writes_one_json_line_per_record() {
        let tmp = tempfile::tempdir().unwrap();
        let w = LogWriter::new(cfg(tmp.path()));

        w.write(LogRecord::new(LogSource::Rust, LogLevel::Info, "hello"))
            .unwrap();
        w.write(
            LogRecord::new(LogSource::Webui, LogLevel::Error, "boom")
                .with_session("s1")
                .with_fields(serde_json::json!({"cmd": "greet"})),
        )
        .unwrap();

        let text =
            std::fs::read_to_string(w.cfg.dir.join(legion_file_name(&expect_local_today(), 0)))
                .unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);

        let first: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(first["src"], "rust");
        assert_eq!(first["level"], "info");
        assert_eq!(first["msg"], "hello");
        assert!(first["ts"].as_str().unwrap().ends_with('Z'));

        let second: serde_json::Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(second["src"], "webui");
        assert_eq!(second["session"], "s1");
        assert_eq!(second["fields"]["cmd"], "greet");
    }

    /// ⭐ **反向验证的核心**：写完立刻能被另一个句柄读到 = 数据已经不在本进程里。
    ///
    /// 如果谁把 `write` 改成 `BufWriter`，这条会挂 —— 那正是我们要的。
    #[test]
    fn data_is_visible_to_other_handles_immediately() {
        let tmp = tempfile::tempdir().unwrap();
        let w = LogWriter::new(cfg(tmp.path()));
        w.write(LogRecord::new(LogSource::Rust, LogLevel::Info, "visible"))
            .unwrap();

        // 不 drop writer、不 flush，直接另开句柄读
        let path = w.cfg.dir.join(legion_file_name(&expect_local_today(), 0));
        let text = std::fs::read_to_string(&path).expect("数据应该已经在盘上了（进了内核）");
        assert!(text.contains("visible"));
    }

    #[test]
    fn rotates_when_file_exceeds_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = cfg(tmp.path());
        c.max_file_bytes = 200; // 很小，逼它切
        let w = LogWriter::new(c);

        for i in 0..20 {
            w.write(LogRecord::new(
                LogSource::Rust,
                LogLevel::Info,
                format!("line {i}"),
            ))
            .unwrap();
        }

        let day = expect_local_today();
        assert!(w.cfg.dir.join(legion_file_name(&day, 0)).exists());
        assert!(
            w.cfg.dir.join(legion_file_name(&day, 1)).exists(),
            "超限后应该切出 .1 文件"
        );
    }

    #[test]
    fn crash_log_goes_to_its_own_file() {
        let tmp = tempfile::tempdir().unwrap();
        let w = LogWriter::new(cfg(tmp.path()));
        w.write_crash(LogRecord::new(LogSource::Rust, LogLevel::Error, "panic!"))
            .unwrap();

        let names: Vec<String> = std::fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names.len(), 1);
        assert!(names[0].starts_with(CRASH_PREFIX), "got {:?}", names);
    }

    // ─────────── 兜底落点（2026-11-29）───────────

    /// ⭐⭐⭐ **主目录写不进去时，crash 日志必须退到兜底目录。**
    ///
    /// ## 为什么这条最要紧
    ///
    /// Windows 发布版没有 stderr（`windows_subsystem = "windows"`），而 hook 里写失败
    /// 只能吞掉 ⇒ 崩场**百分之百消失**。「Windows 那边 crash 日志丢了」的候选解释里，
    /// 这条最难从现场反推：少一个文件，看不出是「没崩」「崩了但没机会写」还是
    /// 「写了但写不进去」。
    /// 读一个 crash 文件里的**所有**记录。
    ///
    /// ⚠️ 不能直接把整个文件当一个 JSON 解：文件名是**毫秒**精度，
    /// 同一毫秒内的两次 panic 会 append 进**同一个文件**（这正是本函数存在的原因 ——
    /// 第一版测试就是这么挂的：读到两行、`from_str` 整文件直接报错）。
    fn read_crash_records(path: &Path) -> Vec<serde_json::Value> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    /// 只取 `msg` 对得上的那条（同毫秒多条时用来定位）。
    fn read_crash_by_msg(path: &Path, msg: &str) -> serde_json::Value {
        read_crash_records(path)
            .into_iter()
            .find(|v| v["msg"] == msg)
            .unwrap_or_else(|| panic!("文件 {path:?} 里没有 msg={msg} 的记录"))
    }

    #[test]
    fn crash_log_falls_back_when_primary_dir_fails() {
        let tmp = tempfile::tempdir().unwrap();
        // 让主目录「建不出来」：路径上挡一个**同名文件** ⇒ `create_dir_all` 报错。
        //
        // ⚠️ 不用 chmod 000：Windows 上它不生效（也不是管理员就全通），
        //    那种测试会**静默地变成「其实什么都没验」** —— 绿得毫无意义。
        let blocked = tmp.path().join("blocked");
        std::fs::write(&blocked, "i am a file, not a dir").unwrap();

        let mut c = cfg(&blocked);
        c.fallback_dir = tmp.path().join("fallback");
        let w = LogWriter::new(c);

        let path = w
            .write_crash(LogRecord::new(LogSource::Rust, LogLevel::Error, "panic!"))
            .expect("主目录失败不该让崩场整个丢掉");

        let fb = tmp.path().join("fallback");
        assert!(path.starts_with(&fb), "必须落在兜底目录，实际 {path:?}");

        let recs = read_crash_records(&path);
        assert_eq!(recs.len(), 1, "一次 panic 只该一条记录");
        let v = &recs[0];
        assert_eq!(v["msg"], "panic!");
        assert!(
            v["fields"]["legionCrashWriteError"].is_string(),
            "必须记下主目录为什么失败（否则「为什么这份在 temp 里」永远查不出来）：{v}"
        );
        assert_eq!(
            v["fields"]["legionCrashPrimaryDir"],
            blocked.to_string_lossy().as_ref(),
            "得知道它本来想写去哪"
        );
    }

    /// 退到兜底目录时，**原本的 fields 一个不能丢**。
    ///
    /// ⚠️ `merge_fields` 里那段「原 fields 不是对象就包成 originalFields」
    /// 看着多余 —— 正好用这条钉死：宁可多一层，不能盖掉崩场自带的信息。
    #[test]
    fn fallback_record_keeps_original_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let blocked = tmp.path().join("blocked");
        std::fs::write(&blocked, "file").unwrap();
        let mut c = cfg(&blocked);
        c.fallback_dir = tmp.path().join("fallback");
        let w = LogWriter::new(c);

        // ① 对象型 fields
        let p1 = w
            .write_crash(
                LogRecord::new(LogSource::Rust, LogLevel::Error, "obj")
                    .with_fields(serde_json::json!({"thread": "tokio-1"})),
            )
            .unwrap();
        let v1 = read_crash_by_msg(&p1, "obj");
        assert_eq!(v1["fields"]["thread"], "tokio-1", "原字段丢了：{v1}");
        assert!(v1["fields"]["legionCrashWriteError"].is_string());

        // ② 非对象型 fields（前端可能传字符串）也不能丢
        let p2 = w
            .write_crash(
                LogRecord::new(LogSource::Rust, LogLevel::Error, "str")
                    .with_fields(serde_json::json!("原始字符串")),
            )
            .unwrap();
        let v2 = read_crash_by_msg(&p2, "str");
        assert_eq!(v2["fields"]["originalFields"], "原始字符串");
        assert!(v2["fields"]["legionCrashWriteError"].is_string());
    }

    /// 同一毫秒内两次崩溃 —— 文件名一样，**两条都得在**（append，不覆盖）。
    ///
    /// ⚠️ 这条是写上面那个 helper 时发现的真形状：文件名只到毫秒，
    /// 「一次 panic 一个文件」只在跨毫秒时成立。
    #[test]
    fn same_millisecond_crashes_append_to_one_file() {
        let tmp = tempfile::tempdir().unwrap();
        let w = LogWriter::new(cfg(tmp.path()));

        let mut paths = std::collections::HashSet::new();
        for i in 0..3 {
            let p = w
                .write_crash(LogRecord::new(
                    LogSource::Rust,
                    LogLevel::Error,
                    format!("p{i}"),
                ))
                .unwrap();
            paths.insert(p);
        }

        let total: usize = paths.iter().map(|p| read_crash_records(p).len()).sum();
        assert_eq!(total, 3, "三条记录必须都在（文件数 {}）", paths.len());
    }

    /// 两级都写不进去 —— 必须报错，且**两边的路径与原因都在错误里**。
    ///
    /// 静默返回 `Ok` 就是最坏的那种失败：调用方以为留住了现场。
    #[test]
    fn crash_log_reports_both_sinks_when_none_works() {
        let tmp = tempfile::tempdir().unwrap();
        let blocked = tmp.path().join("blocked");
        let also_blocked = tmp.path().join("also-blocked");
        std::fs::write(&blocked, "file").unwrap();
        std::fs::write(&also_blocked, "file").unwrap();

        let mut c = cfg(&blocked);
        c.fallback_dir = also_blocked.clone();
        let w = LogWriter::new(c);

        let err = w
            .write_crash(LogRecord::new(LogSource::Rust, LogLevel::Error, "panic!"))
            .expect_err("两级都失败必须报错，不能静默")
            .to_string();
        let b = blocked.to_string_lossy().to_string();
        let ab = also_blocked.to_string_lossy().to_string();
        assert!(err.contains(&b), "错误里要有主目录：{err}");
        assert!(err.contains(&ab), "错误里也要有兜底目录：{err}");
    }

    /// 兜底目录里的 crash 日志也要按 TTL 清 —— 否则「退到 temp」= 慢慢攒垃圾。
    #[test]
    fn cleanup_expires_crash_logs_in_fallback_dir() {
        let tmp = tempfile::tempdir().unwrap();
        // 主目录不存在（= 启动时目录还没建）也不能让清理失败
        let mut c = cfg(&tmp.path().join("main"));
        let fb = tmp.path().join("fallback");
        c.fallback_dir = fb.clone();
        std::fs::create_dir_all(&fb).unwrap();

        // ⚠️ 相对 `today` 往前推，**不写死日期**（写死日期是定时炸弹，见上面那条测试）
        let today = expect_local_today();
        let days = parse_date(&today).expect("today 必须能解析") - 40;
        let (y, m, d) = civil_from_days(days);
        let old = format!("{y:04}-{m:02}-{d:02}");
        let expired = fb.join(format!("crash-{old}T10-00-00.jsonl"));
        std::fs::write(&expired, "{}").unwrap();
        // 临时目录是公共的 —— 别人的文件绝不能碰
        let stranger = fb.join("not-ours.txt");
        std::fs::write(&stranger, "keep me").unwrap();

        cleanup_dir(&c).unwrap();

        assert!(
            !expired.exists(),
            "兜底目录里过期的 crash（40 天 > 30）要清"
        );
        assert!(stranger.exists(), "不是我们的文件绝不能碰");
    }

    /// 主目录**读不了**时，兜底目录仍然要被清 —— 不能因为主目录报错就两边都不管。
    ///
    /// ⚠️ 失败构造用「同名文件挡目录」而不是 `chmod 000`：后者在 Windows 上不生效，
    /// 那种测试会静默变成「什么都没验」。
    #[test]
    fn cleanup_still_cleans_fallback_when_primary_unreadable() {
        let tmp = tempfile::tempdir().unwrap();
        let blocked = tmp.path().join("blocked");
        std::fs::write(&blocked, "file").unwrap(); // 主目录是个文件 ⇒ read_dir 报错
        let fb = tmp.path().join("fallback");
        std::fs::create_dir_all(&fb).unwrap();
        let mut c = cfg(&blocked);
        c.fallback_dir = fb.clone();

        let today = expect_local_today();
        let days = parse_date(&today).expect("today 必须能解析") - 40;
        let (y, m, d) = civil_from_days(days);
        let old = format!("{y:04}-{m:02}-{d:02}");
        let expired = fb.join(format!("crash-{old}T10-00-00.jsonl"));
        std::fs::write(&expired, "{}").unwrap();

        let err = cleanup_dir(&c).expect_err("主目录读不了必须报错，不能静默当成功");
        assert!(
            err.to_string().contains("blocked"),
            "错误里要说清是哪个目录：{err}"
        );
        assert!(
            !expired.exists(),
            "主目录报错不能连累兜底目录 —— 它的过期文件照样得清"
        );
    }

    // ─────────── backtrace ───────────

    /// backtrace 必须**强制采集** —— 不能依赖 `RUST_BACKTRACE`。
    ///
    /// ## 这条测试的分辨力有限，认了
    ///
    /// 若 CI 恰好设了 `RUST_BACKTRACE=1`，`capture()` 也能过这里。
    /// 真正的保险是代码那一行（`force_capture`）+ CI 不设它。
    /// 但「返回 disabled」这个失败形状仍能被 `contains("disabled")` 抓住 ——
    /// 而它正是用户机器上的真实形状（那里没人设环境变量）。
    #[test]
    fn backtrace_is_captured_forcibly() {
        let bt = capture_backtrace();
        assert!(!bt.trim().is_empty());
        assert_ne!(bt.trim(), "<unavailable>");
        assert!(
            !bt.contains("disabled"),
            "栈被 RUST_BACKTRACE 掐成了 disabled —— 用错 API（capture 而不是 force_capture）？\n{bt}"
        );
        assert!(bt.lines().count() > 1, "至少要有一帧：{bt}");
    }

    /// 截断上限生效 —— 栈不能把一条 crash 记录撑成几百 KB。
    #[test]
    fn backtrace_is_capped() {
        let bt = capture_backtrace();
        assert!(
            bt.lines().count() <= CRASH_BACKTRACE_MAX_LINES + 1,
            "超过上限了（+1 给可能的无符号提示）：{} 行",
            bt.lines().count()
        );
    }

    #[test]
    fn cleanup_removes_only_expired_legion_logs() {
        let tmp = tempfile::tempdir().unwrap();
        let c = cfg(tmp.path());

        // 今天的（留）、40 天前的（删）
        std::fs::write(c.dir.join("legion-2026-10-19.jsonl"), "{}").unwrap();
        std::fs::write(c.dir.join("legion-2026-09-01.jsonl"), "{}").unwrap();
        // 不是我们的文件（不许碰）
        std::fs::write(c.dir.join("unrelated.txt"), "keep me").unwrap();

        // ⚠️ 这条测试依赖「今天」——用真日期写文件名才稳
        let today = expect_local_today();
        std::fs::remove_file(c.dir.join("legion-2026-10-19.jsonl")).unwrap();
        std::fs::write(c.dir.join(format!("legion-{today}.jsonl")), "{}").unwrap();

        cleanup_dir(&c).unwrap();

        assert!(
            c.dir.join(format!("legion-{today}.jsonl")).exists(),
            "今天的要留"
        );
        assert!(
            !c.dir.join("legion-2026-09-01.jsonl").exists(),
            "40 天前的要删"
        );
        assert!(
            c.dir.join("unrelated.txt").exists(),
            "不是我们的文件绝不能碰"
        );
    }

    #[test]
    fn cleanup_keeps_crash_logs_longer_than_normal() {
        let tmp = tempfile::tempdir().unwrap();
        let c = cfg(tmp.path());

        // 40 天前：普通日志该删，crash 该留（30 天阈值…40>30 也该删）
        // 用 20 天前：普通删（>7）、crash 留（<=30）
        let today = expect_local_today();
        let old = {
            // ⚠️⚠️ **必须相对 `today` 往前推，绝不能写死某个日期**（2026-10-31 修）。
            //
            // 原来写的是 `days_from_civil(2026, 10, 19) - 20` —— 那是「以 2026-10-19
            // 为今天」的意思，只有**当天**成立。之后每过一天，「20 天前」就变成
            // 「21 天前、22 天前…」，一旦越过 crash 的 30 天保留线，
            // crash 就被删掉 ⇒ 断言炸。
            //
            // 实测失效点：2026-10-30 起（2026-09-29 距今天 31 天 > 30）。
            // main 最后一次 CI 是 10-29 跑的（正好 30 天，`> 30` 不成立，险过）。
            //
            // 判据：**测试里凡是「N 天前 / N 天后」都必须从 `now` 推，
            // 写死的日期就是一个定时炸弹。** 它炸的时候离你写下它已经很远了。
            let days = parse_date(&today).expect("today 必须能解析成日期") - 20;
            let (y, m, d) = civil_from_days(days);
            format!("{y:04}-{m:02}-{d:02}")
        };
        std::fs::write(c.dir.join(format!("legion-{old}.jsonl")), "{}").unwrap();
        std::fs::write(c.dir.join(format!("crash-{old}T10-00-00.jsonl")), "{}").unwrap();
        std::fs::write(c.dir.join(format!("legion-{today}.jsonl")), "{}").unwrap();

        cleanup_dir(&c).unwrap();

        assert!(
            !c.dir.join(format!("legion-{old}.jsonl")).exists(),
            "20 天前的普通日志要删"
        );
        assert!(
            c.dir.join(format!("crash-{old}T10-00-00.jsonl")).exists(),
            "20 天前的 crash 日志要留（价值分布不均，那 1% 最值钱）"
        );
    }

    #[test]
    fn cleanup_enforces_total_size_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = cfg(tmp.path());
        // ⚠️ 上限必须**大于单个文件**，否则两个都被删就测不出「删旧留新」。
        //    两个 200 字节文件 = 400；上限 300 ⇒ 只能删掉一个。
        c.max_total_bytes = 300;

        let today = expect_local_today();
        // ⚠️ **相对日期，不许写死**（#150）。两条理由，都是实测出来的：
        //
        // ① 写死日期是定时炸弹 —— 同一条测试里另一个写死的日期 2026-10-30 就炸过。
        // ② **必须落在 TTL 之内**。原来写的是「13 天前」，而 `keep_days = 7`，
        //    于是 TTL 那一轮（`cleanup_dir` 的 ①② 段）先把老人家删了；进到容量检查时
        //    总量已经在上限内，`if total > max_total_bytes` **永远为假**。
        //    ⇒ 这条测试测的其实是 TTL，不是容量。验法：在那支里插 `panic!` 都不炸。
        //
        // 1 天前：TTL 不碰它，总量 400 > 300 ⇒ 容量逻辑**必须自己删一个**，
        // 这才叫 `enforces_total_size_cap`。
        let old = {
            let days = parse_date(&today).unwrap() - 1;
            let (y, m, d) = civil_from_days(days);
            format!("{y:04}-{m:02}-{d:02}")
        };
        let big = "x".repeat(200);
        std::fs::write(c.dir.join(format!("legion-{old}.jsonl")), &big).unwrap();
        std::fs::write(c.dir.join(format!("legion-{today}.jsonl")), &big).unwrap();

        cleanup_dir(&c).unwrap();

        let remaining: u64 = std::fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .map(|e| e.metadata().map(|m| m.len()).unwrap_or(0))
            .sum();
        assert!(
            remaining <= c.max_total_bytes,
            "总量必须压到上限内，实际 {remaining}"
        );
        assert!(
            c.dir.join(format!("legion-{today}.jsonl")).exists(),
            "删旧留新"
        );
    }

    #[test]
    fn sentinel_detects_session_without_end() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path()).unwrap();
        let today = expect_local_today();
        let path = tmp.path().join(format!("legion-{today}.jsonl"));

        let lines = [
            format!(
                r#"{{"ts":"2026-10-19T03:00:00.000Z","src":"rust","level":"info","msg":"{SESSION_START}","session":"crashed-one"}}"#
            ),
            // 无占位符 ⇒ 别用 format!（clippy::useless_format）；注意此时**不再是**
            // format 模板，花括号必须是单个的，否则 JSON 里会多出一层 `{{`。
            String::from(
                r#"{"ts":"2026-10-19T03:00:01.000Z","src":"rust","level":"info","msg":"doing work","session":"crashed-one"}"#,
            ),
            format!(
                r#"{{"ts":"2026-10-19T04:00:00.000Z","src":"rust","level":"info","msg":"{SESSION_START}","session":"clean-one"}}"#
            ),
            format!(
                r#"{{"ts":"2026-10-19T04:00:05.000Z","src":"rust","level":"info","msg":"{SESSION_END}","session":"clean-one"}}"#
            ),
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();

        let crashed = find_crashed_sessions(tmp.path(), 7);
        assert_eq!(crashed.len(), 1, "只有没写 end 的那个算崩");
        assert_eq!(crashed[0].session, "crashed-one");
        assert_eq!(crashed[0].last_seen, "2026-10-19T03:00:01.000Z");
    }

    /// ⭐ **回归测试（issue #204）**：崩溃报告不能污染它报告的那个会话。
    ///
    /// # 踩过的坑
    ///
    /// 旧代码写警告时用 `.with_session(crashed.session)`，而扫描时
    /// 「任何带 session 的行都推进 last_seen」⇒ **报告行被当成了崩溃会话的日志**，
    /// `last_seen` 从「最接近死的时刻」被抹成「上次启动的时刻」。
    ///
    /// 实测现场：19 个未闭合 session 的 last_seen 全是同一时刻（= 上次启动那一刻），
    /// 而那一刻写入的 19 条正是这些警告本身。
    ///
    /// # 这份日志是**旧格式**（警告带 crashed.session）
    ///
    /// 故意的 —— 写入侧已经改成带当前 session，但**历史日志已经被污染了**，
    /// 读侧必须能跳过它们。用新格式测，反而测不到这条兜底。
    #[test]
    fn crash_report_does_not_pollute_last_seen() {
        let tmp = tempfile::tempdir().unwrap();
        let today = expect_local_today();
        let path = tmp.path().join(format!("legion-{today}.jsonl"));

        let lines = [
            format!(
                r#"{{"ts":"2026-11-05T03:00:00.000Z","src":"rust","level":"info","msg":"{SESSION_START}","session":"crashed-one"}}"#
            ),
            String::from(
                r#"{"ts":"2026-11-05T03:00:01.000Z","src":"rust","level":"info","msg":"doing work","session":"crashed-one"}"#,
            ),
            // ⬇️ 污染源：**旧格式**的崩溃报告，session 写的是被报告的那个
            format!(
                r#"{{"ts":"2026-11-05T04:47:13.000Z","src":"rust","level":"warn","msg":"{SESSION_CRASHED_NOTICE}","session":"crashed-one"}}"#
            ),
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();

        let crashed = find_crashed_sessions(tmp.path(), 7);
        assert_eq!(crashed.len(), 1);
        assert_eq!(
            crashed[0].last_seen, "2026-11-05T03:00:01.000Z",
            "last_seen 必须是崩溃会话**自己**写的最后一条日志，\
             不能被崩溃报告那行（04:47:13）覆盖 —— 否则崩溃检测最想要的信息就没了"
        );
    }

    /// 新格式的崩溃报告（带**当前** session）也不该影响判定。
    ///
    /// 写入侧改成 `.with_session(当前session)` 之后，报告行的 session 是活着的那个 ——
    /// 它既不该让 crash 会话复活，也不该把当前会话误判成崩溃。
    #[test]
    fn crash_report_with_current_session_is_harmless() {
        let tmp = tempfile::tempdir().unwrap();
        let today = expect_local_today();
        let path = tmp.path().join(format!("legion-{today}.jsonl"));

        let lines = [
            format!(
                r#"{{"ts":"2026-11-05T03:00:00.000Z","src":"rust","level":"info","msg":"{SESSION_START}","session":"crashed-one"}}"#
            ),
            // 新格式：报告写给**当前**会话（此时当前会话还没写 start，模拟“启动最早期”）
            format!(
                r#"{{"ts":"2026-11-05T04:47:13.000Z","src":"rust","level":"warn","msg":"{SESSION_CRASHED_NOTICE}","session":"current-one"}}"#
            ),
            format!(
                r#"{{"ts":"2026-11-05T04:47:14.000Z","src":"rust","level":"info","msg":"{SESSION_START}","session":"current-one"}}"#
            ),
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();

        let crashed = find_crashed_sessions(tmp.path(), 7);
        // crashed-one 没写 end ⇒ 仍算崩；current-one 有 start 没 end 也算崩（这是正常语义）
        let names: Vec<&str> = crashed.iter().map(|c| c.session.as_str()).collect();
        assert!(names.contains(&"crashed-one"), "崩的那个仍要被报出来");
        // 关键：报告行（04:47:13）不该顶替 crashed-one 的 last_seen
        let c = crashed.iter().find(|c| c.session == "crashed-one").unwrap();
        assert_eq!(c.last_seen, "2026-11-05T03:00:00.000Z");
    }

    #[test]
    fn sentinel_ignores_malformed_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let today = expect_local_today();
        std::fs::write(
            tmp.path().join(format!("legion-{today}.jsonl")),
            "这不是 json\n{\"broken\":\n",
        )
        .unwrap();
        assert!(find_crashed_sessions(tmp.path(), 7).is_empty());
    }

    #[test]
    fn date_of_recognises_our_files_only() {
        assert_eq!(
            date_of("legion-2026-10-19.jsonl").as_deref(),
            Some("2026-10-19")
        );
        assert_eq!(
            date_of("legion-2026-10-19.3.jsonl").as_deref(),
            Some("2026-10-19")
        );
        assert_eq!(
            date_of("crash-2026-10-19T11-30-00.jsonl").as_deref(),
            Some("2026-10-19")
        );
        assert_eq!(date_of("notes.txt"), None);
        assert_eq!(date_of("legion-oops.jsonl").as_deref(), Some("oops")); // 保守：交给 days_between 返回 0
    }
}
