//! **日志装配** —— 把 `legion_core::logging` 接到 Tauri 运行时上。
//!
//! ⚠️ 这里**只做装配**（谁在什么时候调哪个函数），**不含业务判断**。
//! 日志怎么写、怎么轮转、怎么清理，全在 `legion_core::logging`（可单测）。
//!
//! ## 四件事
//!
//! 1. **启动**：建 writer → **装 tracing subscriber**（接住上游日志）→ 清理过期日志
//!    → 报告上次崩溃 → 写 `session_start`
//! 2. **panic**：hook 里写一条 **crash 日志**（独立文件，留 30 天）
//! 3. **IPC**：前端把 console 的 error/warn 发过来，由这里落盘（**单一写入者**）
//! 4. **上游**：`ides-*` 的 `tracing` 事件由 Layer 桥接下来，写进同一个文件（`src: "upstream"`）
//!
//! ## ⭐ 为什么现在引 tracing（issue #31，2026-10-25 修订）
//!
//! **原来那条判据：**「legion 自己几乎不用 tracing ⇒ 依赖没解决我们自己解决不了的问题就不加。」
//!
//! **它错了，错在只看了自己。** 上游 `ides-gnm` **本来就用 `tracing` 打日志**
//! （实测 `695308c`：8 处 `warn!/info!`；`ides-core` / `ides-llm-chat` 目前 0 处，
//! 但 Layer 接的是全局 subscriber，将来谁开始用都自动接住），
//! 而 `tracing::warn!` 在**没有 subscriber 时是 no-op** —— 连「我丢了一条」都不会说。
//!
//! 实测代价（2026-10-24，t1 出生那天）：`ides-gnm/src/loop_.rs:253` 那条
//! 「REM 提炼失败 —— 哪条 raw / 什么错」的 `warn!` **整条消失**，
//! 我们只知道「有 N 条失败」（计数器），不知道是网络、超时还是解析。
//! 而那条日志是上游**专门为了定位**写的（@tckm.shi 的判据级注释：「卡住得被看见」）。
//!
//! ⇒ 这不是「写日志方便不方便」的问题，是**宿主有没有把上游的可定位信息接进来**的问题。
//! 宿主该适配上游，不该让上游迁就宿主（issue #31 里方案 C 已被否决）。
//!
//! ## 边界在哪（引了依赖，但只引一小块）
//!
//! | 做 | 不做 |
//! |---|---|
//! | `registry` + 自己的 Layer（[`legion_core::logging::tracing_bridge`]）| ❌ `fmt` / `ansi` / `json` / `env-filter` feature（那是打印到终端用的，我们落文件） |
//! | 上游日志写进**同一个** JSONL（`src: "upstream"`）| ❌ 另起一套日志系统 / 第二个文件 |
//! | 同步直写（复用 `LogWriter`）| ❌ `tracing_appender::non_blocking`（`logging.rs` 明令禁止，#6 实测强杀后 0/100） |
//! | 只接 `event` | ❌ span 上的字段（本 Layer 不存 span，`#[instrument]` 的字段采不到） |
//!
//! ⚠️ **legion 自己的代码要不要改用 `tracing`？不用。** `LogWriter::write` +
//! `LogSource::Rust` 那条路照旧 —— 它比 `tracing` 少了「没有 subscriber 就静默丢」这个坑。
//! `tracing` 这条通道是**给上游的**，不是给我们的。

use std::sync::Arc;

use legion_core::logging::{
    find_crashed_sessions, LogConfig, LogLevel, LogRecord, LogSource, LogWriter, SESSION_END,
    SESSION_START,
};
use legion_core::Roots;

/// ⭐ 会话哨兵的级别**只能是 Warn**（#1307）—— 从类型上堵死 Info。
///
/// 这两条不是「诊断信息」，是**协议**：`find_crashed_sessions` 靠它们的存在判定
/// 上次是否异常退出。协议必须保证落盘，而 release 下 `LogLevel::default_for_build()`
/// 是 Warn，`enabled(Info)` 为假 —— 哨兵挂 Info ⇒ release 包里永远 0 条 ⇒ 崩溃检测全瞎。
///
/// # 为什么是个枚举而不是 `LogLevel` 参数
///
/// 如果这里收 `LogLevel`，谁把调用点改成 `Info`，编译照过、测试照绿（测试自己传 level），
/// 而 release 里又变成 0 条 —— 正是 #1095 踩过的形状。收一个只含两个值、内部写死 Warn
/// 的枚举，调用点**传不进 Info**（同族解法见 `main.rs::StartupLevel`，#1095 已合入 main）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sentinel {
    Start,
    End,
}

impl Sentinel {
    /// 消息文本就是协议（`find_crashed_sessions` 认它），别改字面量。
    fn msg(self) -> &'static str {
        match self {
            Self::Start => SESSION_START,
            Self::End => SESSION_END,
        }
    }
}

/// 写一条会话哨兵 —— **级别写死 Warn**，调用方无法指定（见 [`Sentinel`]）。
///
/// 返回 `io::Result` 由调用方决定怎么处理：启动路径忽略（日志不是单点故障），
/// 测试里 `.expect()` 以暴露写盘失败。
fn write_sentinel(
    log: &LogWriter,
    session: &str,
    sentinel: Sentinel,
    fields: Option<serde_json::Value>,
) -> std::io::Result<()> {
    let mut rec = LogRecord::new(LogSource::Rust, LogLevel::Warn, sentinel.msg())
        .with_session(session.to_string());
    if let Some(f) = fields {
        rec = rec.with_fields(f);
    }
    log.write(rec)
}

/// 全局日志句柄（Tauri `manage` 进去，IPC 命令里取用）。
pub struct AppLog(pub Arc<LogWriter>);

/// 本次启动的会话 id —— 崩溃检测靠它把 start / end / 中间日志串起来。
///
/// 用 `pid + 启动时刻` 就够：同一进程内唯一、跨进程可区分、不需要额外依赖。
pub fn new_session_id() -> String {
    let pid = std::process::id();
    // 距 Unix 纪元的毫秒数 —— 单调、可比、不用引 rand
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{pid}-{ms}")
}

/// `session_start` 要带的**环境事实**。
///
/// # ⚠️ 为什么数据根必须进日志文件，而不是只 `eprintln!`（2026-11-04 修）
///
/// 打 v0.2.0 的 dmg 时装验发现：`main.rs` 里那句
/// `eprintln!("[legion] 数据根 = ...")` **只到 stderr** ——
/// 打包版从 Finder / Launchpad 双击启动时 **stderr 没人接**，
/// 于是「这次跑的是哪个库」在打包版里**根本看不到**。
///
/// 而它恰恰是用户报「记忆不对 / 聊天记录没了」时**第一个要回答的问题**：
/// 是不是 `LEGION_HOME` 还开着？是不是 dev 和 app 抢了同一把锁？
///
/// ⇒ 判据：**排查线索必须落在用户能拿到的地方**（jsonl 文件），
/// 不能只落在只有开发者从终端启动时才存在的通道（stderr）上。
///
/// ⚠️ 当时的错误是「用 dev 验了这条，就以为打包版也有」——
/// 拿「我这边的现状」当「系统的实际」。
///
/// # 为什么塞进 `session_start` 的 fields，而不是单独写一条
///
/// 它本来就是「**这次会话在什么环境里跑**」的一部分，跟 session 天然绑定；
/// 单独一条只是多一行噪音，而且还要额外维护「怎么跟 session 关联」。
///
/// ⚠️ **只记路径，不记「默认 / 覆盖」** —— 那个判断 `Roots::detect()` 里已经做过
/// （相对路径会被忽略并报警），这里再判一次就是第二个事实源，早晚会漂。
/// 路径本身已经说明一切：是 `~/.legion` 就是默认，不是就是被覆盖了。
fn startup_fields(roots: &Roots) -> serde_json::Value {
    serde_json::json!({
        "pid": std::process::id(),
        "version": env!("CARGO_PKG_VERSION"),
        // ⭐ 身份树（记忆 / 人格 / 聊天记录 / MCP 配置）—— 报「记忆不对」先看这个
        "dataRoot": roots.data().to_string_lossy(),
        // ⭐ 产出区（工作区 / 资料库）—— 它跟数据根**可以不是同一个地方**
        //    （设了 LEGION_HOME 时），只说一个会让人以为它们还在一起
        "output": roots.output().to_string_lossy(),
    })
}

/// 初始化日志：装 subscriber → 清理 → 报上次崩溃 → 写本次 start。
///
/// ⭐ **即使这里全失败，也不能让 app 起不来**（日志不该是单点故障）。
pub fn init(roots: &Roots, session: &str) -> Arc<LogWriter> {
    let cfg = LogConfig::new(roots.logs());
    let writer = Arc::new(LogWriter::new(cfg));

    // ⓪ ⭐ **装 tracing subscriber，把上游日志接进来**（issue #31）。
    //
    // 为什么排第一：上游 agent 一启动就可能打日志（加载 profile / 扫 MCP / 连 LLM），
    // 装晚一步就丢一段。**它是"尽早"而不是"顺便"** —— 这里丢的是启动期那段最值得看的东西。
    //
    // ⚠️ 失败不 panic：日志不该是单点故障（`install` 内部已 eprintln，返回值只是给调用方知情）。
    if !legion_core::logging::tracing_bridge::install(writer.clone(), session) {
        eprintln!("[legion] 上游 tracing 日志未接入（其余日志照常）");
    }

    // ① 启动时清理（桌面没有 cron，这是唯一自然的时机）
    match writer.cleanup() {
        Ok(0) => {}
        Ok(n) => eprintln!("[legion] 日志清理：删掉 {n} 个过期文件"),
        Err(e) => eprintln!("[legion] 日志清理失败（不影响启动）：{e}"),
    }

    // ② 报上次异常退出的会话
    //
    // ⭐ 这是「崩溃检测」的全部秘密：**进程被强杀时没有机会写"我要死了"**，
    //    所以反过来 —— 下次启动时才判定。不需要死前的代码能执行，
    //    只需要死前的数据已经落盘（而 core 的 writer 是同步直写，保证这一点）。
    for crashed in find_crashed_sessions(&roots.logs(), 7) {
        let _ = writer.write(
            LogRecord::new(
                LogSource::Rust,
                LogLevel::Warn,
                legion_core::logging::SESSION_CRASHED_NOTICE,
            )
            // ⚠️ **当前** session，不是 `crashed.session`（issue #204）。
            //
            // 这条日志是「我（当前会话）观察到上次崩溃了」，不是那个会话写的。
            // 写成别人的 session ⇒ 下一轮扫描会把它算成那个会话的最后一条日志
            // ⇒ `last_seen` 从「最接近死的时刻」被抹成「上次启动的时刻」。
            //
            // 被观察的对象放 fields，别抢 session 字段。
            .with_session(session)
            .with_fields(serde_json::json!({
                "crashedSession": crashed.session,
                "lastSeen": crashed.last_seen,
            })),
        );
    }

    // ③ 本次 start
    //
    // ⭐ fields 里带**数据根 / 产出区**（见 `startup_fields` 的说明）：
    //    打包版没有 stderr，这里是「这次跑的是哪个库」唯一的落点。
    let mut fields = startup_fields(roots);
    if let Some(obj) = fields.as_object_mut() {
        obj.insert(
            "level".to_string(),
            serde_json::Value::String(writer.config().level.as_str().to_string()),
        );
    }
    // ⭐ #1307：哨兵必须落盘 —— 走 write_sentinel（级别写死 Warn，见上）。
    //    原来这里是 LogLevel::Info，release 下 enabled(Info) 为假 ⇒ 一条都不落。
    let _ = write_sentinel(&writer, session, Sentinel::Start, Some(fields));

    writer
}

/// 装 panic hook：崩溃现场写一条 **crash 日志**（独立文件，独立 TTL）。
///
/// ## 记什么（2026-11-29 补）
///
/// | 字段 | 为什么 |
/// |---|---|
/// | `msg` = `panic: {info}` | **原有格式，没动** —— 现有的排查习惯按它 grep |
/// | `fields.thread` | 崩在哪个线程（tokio worker 与主线程区别很大） |
/// | `fields.panicLocation` | 源码位置（`信息` 里也有，但那条是给人看的，这个是给机器看的） |
/// | `fields.backtrace` | **强制采集**的栈（口径见 `capture_backtrace`）|
///
/// ⚠️ hook 里**绝不能再 panic**（磁盘满 / 权限错）⇒ 所有落盘操作都不用 `?`、不 `unwrap`。
/// ⚠️ 但「吞掉错」不等于「不留痕」：两级落点都失败时 `eprintln!` 兑最后一句。
///    Windows 发布版没有 stderr（`windows_subsystem = "windows"`）⇒ 那只是**第三级**，
///    不指望它 —— 但它至少不会把错吞进黑洞。
pub fn install_panic_hook(log: Arc<LogWriter>, session: String) {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // ⚠️ 先把栈采集完、把记录组好，再动文件 —— 落盘失败也别丢现场。
        let rec = LogRecord::new(LogSource::Rust, LogLevel::Error, format!("panic: {info}"))
            .with_session(session.clone())
            .with_fields(serde_json::json!({
                "thread": std::thread::current().name().unwrap_or("<unnamed>"),
                "panicLocation": info
                    .location()
                    .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())),
                "backtrace": legion_core::logging::capture_backtrace(),
            }));

        if let Err(e) = log.write_crash(rec) {
            eprintln!("[legion] crash 日志无路可写（主目录与临时目录都失败）：{e}");
        }

        /*
         * ⭐ 上报 dgc `POST /api/v0/errors`（#1557 / #1228）。
         *
         * ⚠️ 红线：**只送分类** —— `report_panic` 里只拿**文件名 + 行号**
         *（目录不带），panic 原文与栈只活在本地 crash 日志里。
         *
         * ⚠️ 它自己是异步的（另起线程，不阻塞 panic 线程、不再 panic）——
         * 发不出去就丢，**本地那条 crash 记录才是权威**。
         */
        crate::telemetry_cmds::report_panic(
            &session,
            info.location().map(|l| l.file()),
            info.location().map(|l| l.line()),
            std::thread::current().name().unwrap_or("<unnamed>"),
        );

        default_hook(info);
    }));
}

/// 正常退出时写 `session_end` —— **没有这条，下次启动就会把它当崩溃**。
///
/// ⚠️ #1307：原来这条是 `LogLevel::Info`，release 下**也**落不了盘 ⇒ 每个正常退出的
/// 会话都被当成崩溃（比「漏报」更难查的静默误报）。和 `session_start` 一样走
/// `write_sentinel`（级别写死 Warn）。
pub fn write_session_end(log: &LogWriter, session: &str) {
    let _ = write_sentinel(log, session, Sentinel::End, None);
}

// ───────────────────────── IPC ─────────────────────────

/// 前端日志入口 —— **单一写入者**（前端不自己写文件）。
///
/// | 参数 | 说明 |
/// |---|---|
/// | `level` | `error` / `warn` / `info` / `debug` / `trace` |
/// | `msg` | 已经序列化好的文本（⚠️ `Error` 对象前端必须先展开成字符串，见 webui 侧） |
/// | `fields` | 可选结构化字段（命令名、耗时…） |
///
/// ⚠️ `session` **不由前端传** —— 由 Rust 统一注入，避免两条时间轴对不上。
///
/// ⚠️ 日志写失败**不能**让前端调用报错（否则记日志反而把业务搞挂）——
/// 所以这里永远 `Ok`，失败只打到 stderr。
#[tauri::command]
pub fn log_write(
    level: String,
    msg: String,
    fields: Option<serde_json::Value>,
    session: tauri::State<'_, SessionId>,
    log: tauri::State<'_, AppLog>,
) -> Result<(), String> {
    let lv = LogLevel::parse(&level).unwrap_or(LogLevel::Info);
    let mut rec = LogRecord::new(LogSource::Webui, lv, msg).with_session(session.0.clone());
    if let Some(f) = fields {
        rec = rec.with_fields(f);
    }
    if let Err(e) = log.0.write(rec) {
        eprintln!("[legion] 前端日志写盘失败：{e}");
    }
    Ok(())
}

/// 把一条诊断信息**同时**写进日志文件（不只 stderr）。
///
/// # ⚠️ 为什么需要它：打包版的 stderr 是 `/dev/null`
///
/// 实测（2026-11-13）：打包版 legion 进程 `lsof -p <pid>` 显示
/// `1u /dev/null`、`2u /dev/null` —— **stdout 和 stderr 全丢了**。
///
/// ⇒ 任何只 `eprintln!` 的诊断信息，**在用户机器上等于不存在**。
///
/// 🐛 具体事故：一个 MCP 配置加载失败，日志里 `grep` 命中 0 次，
/// 只能靠「它没出现在 list 里」反推。那是查起来最费劲的形态 ——
/// **不是报错说错了，是根本没报。**
///
/// 🐛 第二次事故（#640）：界面上原本直接显示 `AgentEvent::Error` 的原文，
/// 所以「原文在界面」就算有交代。后来 release 版要把原文换成兜底文案 ——
/// **那一改就会把用户机器上唯一的副本干掉**（stderr 是 /dev/null）。
/// ⇒ 先把日志接上，再简化界面。顺序反了就是自断排查链。
///
/// ⚠️ 反过来也别只写文件不 eprintln：开发时（`cargo tauri dev`）
/// 终端里能立刻看见更顺手。两个都给。
pub fn write_log(log: &LogWriter, session: &str, level: LogLevel, msg: &str) {
    let rec = LogRecord::new(LogSource::Rust, level, msg).with_session(session.to_string());
    if let Err(e) = log.write(rec) {
        // ⚠️ 这里只能 eprintln（日志本身坏了，没有别的通道）
        eprintln!("[legion] 日志写盘失败：{e}（原消息：{msg}）");
    }
}

/// 当前会话 id（前端可能需要展示 / 关联）。
#[derive(Clone)]
pub struct SessionId(pub String);

#[tauri::command]
pub fn log_session_id(session: tauri::State<'_, SessionId>) -> String {
    session.0.clone()
}

/// 日志文件在哪（设置界面「打开日志目录」用）。
#[tauri::command]
pub fn log_dir(log: tauri::State<'_, AppLog>) -> String {
    log.0.config().dir.display().to_string()
}

#[cfg(test)]
mod startup_fields_tests {
    use super::*;
    use std::path::Path;

    /// 假装的 home —— **两边平台都用同一个字面量**，因为这里只关心「怎么拼」，
    /// 不关心「具体在哪」。
    fn home() -> &'static Path {
        Path::new("/home/tester")
    }

    /// ⚠️ **期望值必须由 `Path::join` 算出来，不能手写字符串**（issue #282）
    ///
    /// 原来这里是：
    ///
    /// ```rust,ignore
    /// assert_eq!(f["dataRoot"], serde_json::json!("/home/tester/.legion"));
    /// ```
    ///
    /// 在 Linux 上恰好对；**在 Windows 上必红**：
    ///
    /// ```text
    /// left : "/home/tester\\.legion"      ← 产品 join 出来的（Windows 分隔符）
    /// right: "/home/tester/.legion"       ← 测试手写的（POSIX 分隔符）
    /// ```
    ///
    /// ⇒ 病根是**同一份逻辑写了两份**：产品用 `Path::join`（对），
    ///    测试用手写字符串（硬编码了分隔符）。判据：**路径别用字符串拼，让 `Path` 算。**
    fn as_json(p: &Path) -> serde_json::Value {
        serde_json::json!(p.display().to_string())
    }

    /// ⭐ `session_start` 必须带**数据根**。
    ///
    /// 这条守的是「打包版没有 stderr」那个坑（2026-11-04 dmg 装验撞出来的）：
    /// 排查线索只落在 stderr 上 = 打包版里不存在。
    #[test]
    fn carries_data_root() {
        let roots = Roots::from_home(home());
        let f = startup_fields(&roots);

        assert_eq!(f["dataRoot"], as_json(&home().join(".legion")));
    }

    /// ⭐ 也要带**产出区** —— 它跟数据根可以不是同一个地方。
    ///
    /// 只说一个会让人以为它们还在一起（设了 `LEGION_HOME` 时就不是了）。
    #[test]
    fn carries_output_too() {
        let roots = Roots::from_home(home());
        let f = startup_fields(&roots);

        assert_eq!(
            f["output"],
            as_json(&home().join("Documents").join("legion_home"))
        );
    }

    /// 设了 `LEGION_HOME` ⇒ 日志里能看出**数据根搬家了、产出区没动**。
    ///
    /// 这是「身份 vs 产出」这条判据在日志里的样子 —— 出问题时一眼能分清
    /// 「这次是隔离跑的」还是「跟真库共用的」。
    #[test]
    fn override_is_visible_in_the_log() {
        // LEGION_HOME 覆盖用的路径也走 `Path`，理由同上（别手写分隔符）
        let overridden = Path::new("/tmp/legion-dev");
        let roots = Roots::from_home_with_data(home(), Some(overridden));
        let f = startup_fields(&roots);

        assert_eq!(f["dataRoot"], as_json(overridden));
        assert_eq!(
            f["output"],
            as_json(&home().join("Documents").join("legion_home")),
            "产出区不该跟着搬家"
        );
    }

    /// 原有字段一个都不能丢（pid / version 是排障的基础）。
    #[test]
    fn keeps_pid_and_version() {
        let roots = Roots::from_home(Path::new("/home/tester"));
        let f = startup_fields(&roots);

        assert_eq!(f["pid"], serde_json::json!(std::process::id()));
        assert_eq!(f["version"], serde_json::json!(env!("CARGO_PKG_VERSION")));
    }
}

/// #1307 的判据本体 —— **release 的级别下，会话哨兵必须真落盘**。
#[cfg(test)]
mod session_sentinel_tests {
    use super::*;
    use legion_core::logging::{find_crashed_sessions, LogConfig};

    /// 复刻 release：`LogLevel::default_for_build()` 在 release 就是 `Warn`。
    fn writer_at(dir: &std::path::Path, level: LogLevel) -> LogWriter {
        let mut cfg = LogConfig::new(dir);
        cfg.level = level;
        LogWriter::new(cfg)
    }

    fn read_jsonl(dir: &std::path::Path) -> String {
        let mut out = String::new();
        for e in std::fs::read_dir(dir).expect("列日志目录") {
            let p = e.expect("目录项").path();
            if p.extension().and_then(|s| s.to_str()) == Some("jsonl") {
                out.push_str(&std::fs::read_to_string(&p).expect("读日志"));
            }
        }
        out
    }

    /// ⭐ 正负对照在同一份日志里（同 `say_startup_tests` #1095 的形状）。
    ///
    /// 正：`session_start` / `session_end` 两个哨兵都必须落盘（release 下唯一能看见的形式），
    ///     session、fields 跟着走。
    /// 负：同一个 writer、同一个目录，直接塞一条 `Info` —— **必须被丢掉**。
    ///
    /// 负向那半格验的是 #1307 的**机制**（`default_for_build()` 在 release 是 Warn ⇒
    /// Info 级静默丢弃）。没有它，「Warn 能写」在 debug 构建里也绿，而 release 里 0 条
    /// —— 正是这单原来的形状。`write_sentinel` 不接 level（级别写死 Warn），所以这里
    /// 绕过它直接 `log.write` 验闸门本身。
    #[test]
    fn sentinels_land_at_release_level_but_not_at_info() {
        let tmp = tempfile::tempdir().expect("临时目录");
        let log = writer_at(tmp.path(), LogLevel::Warn);

        // 正：两个哨兵（带 fields 的 start + 无 fields 的 end）
        write_sentinel(
            &log,
            "s-1",
            Sentinel::Start,
            Some(serde_json::json!({ "pid": 42 })),
        )
        .expect("session_start 写盘不该失败");
        write_sentinel(&log, "s-1", Sentinel::End, None).expect("session_end 写盘不该失败");

        // 负：同一个 writer 下的 Info —— 必须落不了盘
        log.write(LogRecord::new(
            LogSource::Rust,
            LogLevel::Info,
            "这一条不该出现".to_string(),
        ))
        .expect("write 本身不该报错");

        let body = read_jsonl(tmp.path());

        // —— 正对照：两个哨兵都在，msg / session / fields 跟着走
        assert!(
            body.contains(&format!("\"msg\":\"{SESSION_START}\"")),
            "session_start 没落盘：{body}"
        );
        assert!(
            body.contains(&format!("\"msg\":\"{SESSION_END}\"")),
            "session_end 没落盘：{body}"
        );
        assert!(
            body.contains("\"session\":\"s-1\""),
            "session 没写进去：{body}"
        );
        assert!(body.contains("\"pid\":42"), "start 的 fields 丢了：{body}");
        assert_eq!(
            body.lines().count(),
            2,
            "应该恰好 2 行哨兵（start + end），实际：{body}"
        );

        // —— 负对照：Info 必须被闸门丢掉（这就是 #1307 的机制）
        assert!(
            !body.contains("这一条不该出现"),
            "Warn writer 竟然落了 Info —— 级别闸门失效：{body}"
        );
    }

    /// ⭐ 端到端判据：`find_crashed_sessions` 在 release 级别下真能工作。
    ///
    /// - 一对 start/end 的 session ⇒ **不是**崩溃（end 落盘了才不会误报）。
    /// - 只有 start 的 session ⇒ 被报成崩溃（start 落盘了才发现得了）。
    ///
    /// 这两格直接钉 issue 的两个危害：「正常退出被误判崩溃」+「真崩溃发现不了」。
    /// 哨兵挂 Info 时两条都落不了盘 ⇒ 本测试在 release 级别下必红。
    #[test]
    fn crash_detection_works_at_release_level() {
        let tmp = tempfile::tempdir().expect("临时目录");
        let log = writer_at(tmp.path(), LogLevel::Warn);

        // 正常退出的会话：有 start 也有 end
        write_sentinel(&log, "clean-1", Sentinel::Start, None).expect("写 start");
        write_sentinel(&log, "clean-1", Sentinel::End, None).expect("写 end");
        // 崩溃的会话：只有 start，没来得及写 end
        write_sentinel(&log, "crashed-1", Sentinel::Start, None).expect("写 start");

        let crashed = find_crashed_sessions(tmp.path(), 7);
        let ids: Vec<&str> = crashed.iter().map(|c| c.session.as_str()).collect();

        assert!(
            !ids.contains(&"clean-1"),
            "正常退出的会话被误判成崩溃（end 没落盘？）：{crashed:?}"
        );
        assert!(
            ids.contains(&"crashed-1"),
            "真崩溃的会话没被发现（start 没落盘？）：{crashed:?}"
        );
        assert_eq!(ids.len(), 1, "应该恰好 1 个崩溃会话：{crashed:?}");
    }
}
