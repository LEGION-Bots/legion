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
    let _ = writer.write(
        LogRecord::new(LogSource::Rust, LogLevel::Info, SESSION_START)
            .with_session(session)
            .with_fields(fields),
    );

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
        default_hook(info);
    }));
}

/// 正常退出时写 `session_end` —— **没有这条，下次启动就会把它当崩溃**。
pub fn write_session_end(log: &LogWriter, session: &str) {
    let _ = log
        .write(LogRecord::new(LogSource::Rust, LogLevel::Info, SESSION_END).with_session(session));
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
