//! **日志装配** —— 把 `legion_core::logging` 接到 Tauri 运行时上。
//!
//! ⚠️ 这里**只做装配**（谁在什么时候调哪个函数），**不含业务判断**。
//! 日志怎么写、怎么轮转、怎么清理，全在 `legion_core::logging`（可单测）。
//!
//! ## 三件事
//!
//! 1. **启动**：建 writer → 清理过期日志 → 报告上次崩溃 → 写 `session_start`
//! 2. **panic**：hook 里写一条 **crash 日志**（独立文件，留 30 天）
//! 3. **IPC**：前端把 console 的 error/warn 发过来，由这里落盘（**单一写入者**）
//!
//! ## ⚠️ 为什么不引 tracing
//!
//! legion 现在 Rust 侧几乎没有业务日志，引 `tracing` + `tracing-subscriber`
//! 是为了「写日志方便」，但**核心诉求是崩溃留痕** —— 那靠 panic hook + 哨兵 + 前端日志就够了。
//!
//! 判据（KISS）：**依赖没解决我们自己解决不了的问题就不加。**
//! 将来 Rust 侧日志多起来再引，那时是**加实现，不是改契约**（`LogWriter::write` 的形状不变）。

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

/// 初始化日志：清理 → 报上次崩溃 → 写本次 start。
///
/// ⭐ **即使这里全失败，也不能让 app 起不来**（日志不该是单点故障）。
pub fn init(roots: &Roots, session: &str) -> Arc<LogWriter> {
    let cfg = LogConfig::new(roots.logs());
    let writer = Arc::new(LogWriter::new(cfg));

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
                "上次会话异常退出（有 start 无 end）",
            )
            .with_session(crashed.session)
            .with_fields(serde_json::json!({ "lastSeen": crashed.last_seen })),
        );
    }

    // ③ 本次 start
    let _ = writer.write(
        LogRecord::new(LogSource::Rust, LogLevel::Info, SESSION_START)
            .with_session(session)
            .with_fields(serde_json::json!({
                "pid": std::process::id(),
                "version": env!("CARGO_PKG_VERSION"),
                "level": writer.config().level.as_str(),
            })),
    );

    writer
}

/// 装 panic hook：崩溃现场写一条 **crash 日志**（独立文件，独立 TTL）。
///
/// ⚠️ hook 里**绝不能再 panic**（磁盘满 / 权限错）⇒ 所有操作都用 `let _ =` 吞掉。
pub fn install_panic_hook(log: Arc<LogWriter>, session: String) {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = log.write_crash(
            LogRecord::new(LogSource::Rust, LogLevel::Error, format!("panic: {info}"))
                .with_session(session.clone()),
        );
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
