//! **上游 tracing → legion 日志文件**（issue #31）。
//!
//! ## 它解决什么
//!
//! 上游用的是 `tracing`（实测 `695308c`：`ides-gnm` 里 8 处 `warn!/info!`；
//! `ides-core` / `ides-llm-chat` 目前 0 处），而那些宏在**没有 subscriber 时是 no-op**
//! —— 连「我丢了一条」都不会说。
//!
//! ⚠️ **本 Layer 接的是全局 subscriber，不针对某个 crate**：将来上游哪个 crate
//! 开始用 `tracing`，都自动接住，legion 这边一行不用改。
//! legion 之前正是这个状态：上游专门为定位写的日志**整条消失**
//! （实例：`ides-gnm/src/loop_.rs:253` 的「REM 提炼失败 —— 哪条 raw / 什么错」）。
//!
//! 本模块提供一个 [`Layer`]，把上游事件**写进 legion 自己的 JSONL**，
//! 与前端日志（`LogSource::Webui`）、legion 自己的日志（`LogSource::Rust`）
//! **同一个文件**，靠 `src: "upstream"` 区分。
//!
//! ## 三条硬约束（为什么这么写）
//!
//! | 约束 | 为什么 |
//! |---|---|
//! | ⛔ **同步直写**，只用 [`LogWriter::write`] | `logging.rs` 模块注释的判据：`BufWriter` / `non_blocking` 会让「崩溃时留不下日志」原样复现（#6 实测 0/100） |
//! | ⛔ **Layer 内部绝不调 `tracing::` 宏** | 会无限递归（Layer 打日志 → Layer 被调 → …）。**只用 std / serde_json** |
//! | ⭐ **先判级别再转换** | 低于阈值直接 return：省掉字段格式化和锁竞争（上游 `debug!` 可能带巨大 payload） |
//!
//! ## 边界（刻意不做的事）
//!
//! - **只接 `event`，不接 `span`**：本 Layer 在 [`Registry`] 上没有 `on_new_span` 的存储，
//!   `#[instrument]` 挂在 span 上的字段**采集不到**（但事件本身照样记）。
//!   ⇒ 上游用 span 传上下文的日志，会缺那部分字段。
//! - **不做 stderr 输出**（方案 A 已否决）：打包 app 从 Finder 起没有 stderr 接收方，
//!   用户出事时等于没打。
//!
//! [`Registry`]: tracing_subscriber::registry::Registry

use std::sync::Arc;

use serde_json::{Map, Value};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

use super::{LogLevel, LogRecord, LogSource, LogWriter};

/// 单个字段值的字节上限（上游 `debug!` 经常带整个 payload）。
const MAX_FIELD_BYTES: usize = 2 * 1024;

/// 消息正文的字节上限。
const MAX_MESSAGE_BYTES: usize = 8 * 1024;

/// 事件里「正文」那个字段的名字（`tracing` 的约定）。
const MESSAGE_FIELD: &str = "message";

/// 记进 `fields.target` 的键名 —— 从它看出是哪条上游 crate / 模块打的。
const TARGET_KEY: &str = "target";

// ───────────────────────── Layer ─────────────────────────

/// 把 `tracing` 事件写进 legion 日志文件的 Layer。
///
/// ⚠️ 一个进程里**只需要一个**（`set_global_default` 只能成功一次）。
pub struct LegionLayer {
    writer: Arc<LogWriter>,
    /// 会话 id（串进崩溃哨兵时间轴）。空串 ⇒ 不写 `session` 字段。
    session: String,
}

impl LegionLayer {
    pub fn new(writer: Arc<LogWriter>, session: impl Into<String>) -> Self {
        Self {
            writer,
            session: session.into(),
        }
    }
}

impl<S: Subscriber> Layer<S> for LegionLayer {
    /// ⭐ **先判级别**：低于阈值的事件连字段都不收（省序列化、不碰锁）。
    fn enabled(&self, metadata: &Metadata<'_>, _ctx: Context<'_, S>) -> bool {
        self.writer.enabled(level_of(*metadata.level()))
    }

    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let metadata = event.metadata();
        let level = level_of(*metadata.level());

        // ⚠️ 再判一次：`enabled` 是宏层的前置闸门，但直接拿到 `Event` 的调用路径
        //    （比如别的 subscriber 转发）不一定走过它。`LogWriter::write` 内部也会再判一次，
        //    这里是「不白做序列化」的那道。
        if !self.writer.enabled(level) {
            return;
        }

        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);

        let mut fields: Map<String, Value> = visitor.fields;
        fields.insert(
            TARGET_KEY.to_string(),
            Value::String(truncate(metadata.target(), MAX_FIELD_BYTES)),
        );

        let msg = visitor.message.unwrap_or_default();
        let mut record =
            LogRecord::new(LogSource::Upstream, level, msg).with_fields(Value::Object(fields));
        if !self.session.is_empty() {
            record = record.with_session(self.session.clone());
        }

        // ⚠️ 日志写失败不能让调用方崩（上游打日志的地方不该因为磁盘满而 pani）
        //    —— 但也**不许**在这里打 tracing（递归）。`let _ =` 吞掉是唯一选择。
        let _ = self.writer.write(record);
    }
}

// ───────────────────────── 装配 ─────────────────────────

/// 装全局 subscriber：`Registry` + [`LegionLayer`]。
///
/// 返回**是否装成功**。⚠️ 失败**不 panic** —— 日志不该是单点故障：
/// 测试里装过一次、或者将来有人先装了别的 subscriber，都只是「这条通道没接上」，
/// app 必须照常起（跟 `logging_bridge::init` 的容错风格一致）。
pub fn install(writer: Arc<LogWriter>, session: impl Into<String>) -> bool {
    use tracing_subscriber::layer::SubscriberExt;

    let subscriber = tracing_subscriber::registry().with(LegionLayer::new(writer, session));
    match tracing::subscriber::set_global_default(subscriber) {
        Ok(()) => true,
        Err(e) => {
            // ⚠️ 这里只能 eprintln：tracing 宏在 Layer 里会递归，而且此时 subscriber 就是坏的那个。
            eprintln!("[legion] tracing subscriber 安装失败（上游日志将不落盘）：{e}");
            false
        }
    }
}

// ───────────────────────── 级别映射 ─────────────────────────

/// `tracing::Level` → [`LogLevel`]（两边五档一一对应，没有信息损失）。
fn level_of(level: Level) -> LogLevel {
    if level == Level::ERROR {
        LogLevel::Error
    } else if level == Level::WARN {
        LogLevel::Warn
    } else if level == Level::INFO {
        LogLevel::Info
    } else if level == Level::DEBUG {
        LogLevel::Debug
    } else {
        LogLevel::Trace
    }
}

// ───────────────────────── 字段采集 ─────────────────────────

/// 把 `tracing` 的字段收成 JSON。
///
/// ⚠️ **这是 Layer 里唯一碰数据的地方** —— 只用 std / serde_json，
/// 绝不调 `tracing::` 宏（递归）。
#[derive(Default)]
struct FieldVisitor {
    /// `message` 字段单独拎出来当 `msg`（不塞进 `fields`）
    message: Option<String>,
    fields: Map<String, Value>,
}

impl FieldVisitor {
    fn put(&mut self, field: &Field, value: Value) {
        // `message` 是 tracing 的约定名（`warn!("…")` 的第一个参数）
        if field.name() == MESSAGE_FIELD {
            let text = value
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| value.to_string());
            // ⚠️ 正文单独一个更宽的上限（8KB）：一条 `warn!` 不该能写掉几 MB
            self.message = Some(truncate(&text, MAX_MESSAGE_BYTES));
            return;
        }
        self.fields.insert(field.name().to_string(), value);
    }
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, Value::String(truncate(value, MAX_FIELD_BYTES)));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, Value::from(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, Value::from(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        // ⚠️ NaN / Inf 不能进 JSON（serde_json 会序列化成 null）
        //    —— 上游算耗时之类偶尔会算出 NaN，宁可 null 也不要整条日志序列化失败。
        self.put(
            field,
            serde_json::Number::from_f64(value).map_or(Value::Null, Value::from),
        );
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, Value::Bool(value));
    }

    /// `%x`（DisplayValue）/ `?x`（DebugValue）/ `error = &e as &dyn Error`
    /// 以及所有没特化的类型都走这里。
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        // `message` 是 `format_args!`，它的 `Debug` 输出 = 正文本身（不带引号）
        let text = truncate(&format!("{value:?}"), MAX_FIELD_BYTES);
        self.put(field, Value::String(text));
    }
}

/// 按**字节**截断，但**不切开多字节字符**（切开会 panic 在 `&s[..n]` 上）。
///
/// 截断后追加 `…[truncated N bytes]`，所以结果略大于 `max`（有界，不会失控）。
fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…[truncated {} bytes]", &s[..end], s.len() - end)
}

// ───────────────────────── 测试 ─────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logging::LogConfig;
    use tracing_subscriber::layer::SubscriberExt;

    /// 测试用 writer：级别 `Trace`（除非覆盖），小文件上限随便给。
    fn writer(dir: &std::path::Path, level: LogLevel) -> Arc<LogWriter> {
        Arc::new(LogWriter::new(LogConfig {
            dir: dir.to_path_buf(),
            // ⚠️ 兜底目录不能落到真实的 `%TEMP%/legion-crash`（那是真机数据）
            fallback_dir: dir.join("fallback"),
            level,
            max_file_bytes: 10 * 1024 * 1024,
            keep_days: 7,
            crash_keep_days: 30,
            max_total_bytes: 50 * 1024 * 1024,
        }))
    }

    /// 把日志目录里所有 `legion-*.jsonl` 的行解析出来。
    fn read_records(dir: &std::path::Path) -> Vec<Value> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return out;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("legion-") || !name.ends_with(".jsonl") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            for line in text.lines() {
                if let Ok(v) = serde_json::from_str::<Value>(line) {
                    out.push(v);
                }
            }
        }
        out
    }

    /// ⭐ **端到端**：真跑一次 `tracing::warn!`，然后**读文件**断言。
    #[test]
    fn event_lands_in_jsonl_end_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        let w = writer(tmp.path(), LogLevel::Trace);
        let subscriber = tracing_subscriber::registry().with(LegionLayer::new(w.clone(), "s-test"));

        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(raw_id = 42, at_ms = 1_700_000_000_000_i64, "测试事件");
        });

        let records = read_records(tmp.path());
        assert_eq!(records.len(), 1, "应该正好落一条，实际 {records:#?}");

        let rec = &records[0];
        assert_eq!(rec["src"], "upstream");
        assert_eq!(rec["level"], "warn");
        assert_eq!(rec["msg"], "测试事件");
        assert_eq!(rec["session"], "s-test");
        assert_eq!(rec["fields"]["raw_id"], 42);
        assert_eq!(rec["fields"]["at_ms"], 1_700_000_000_000_i64);
        // 能看出是谁打的
        assert_eq!(rec["fields"]["target"], module_path!());
        // message 不该重复出现在 fields 里
        assert!(rec["fields"].get("message").is_none());
        assert!(rec["ts"].as_str().unwrap().ends_with('Z'));
    }

    /// 装上 Layer 之后同一条链路就能落盘。
    ///
    /// ⚠️ **负向对照（「不装就真丢了」）不在这里** —— `tracing::dispatcher::has_been_set()`
    /// 是进程级的，本文件里其他测试都调过 `with_default`，前提无法保证。
    /// 它在独立进程里跑：`tests/tracing_negative_control.rs`。
    #[test]
    fn same_call_writes_once_subscriber_is_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let w = writer(tmp.path(), LogLevel::Trace);

        assert!(read_records(tmp.path()).is_empty(), "起点必须是空的");

        let subscriber = tracing_subscriber::registry().with(LegionLayer::new(w, ""));
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(raw_id = 42, "测试事件");
        });

        assert_eq!(read_records(tmp.path()).len(), 1, "装上之后必须落一条");
    }

    /// 级别过滤：config 是 WARN ⇒ `info!` 不落盘、`warn!` 落盘。
    #[test]
    fn level_filter_drops_info_keeps_warn() {
        let tmp = tempfile::tempdir().unwrap();
        let w = writer(tmp.path(), LogLevel::Warn);
        let subscriber = tracing_subscriber::registry().with(LegionLayer::new(w, ""));

        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("这条不该落盘");
            tracing::warn!("这条该落盘");
            tracing::debug!("这条也不该落盘");
            tracing::error!("这条该落盘");
        });

        let records = read_records(tmp.path());
        let msgs: Vec<&str> = records
            .iter()
            .map(|r| r["msg"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(msgs, vec!["这条该落盘", "这条该落盘"], "实际 {records:#?}");
        assert_eq!(records[0]["level"], "warn");
        assert_eq!(records[1]["level"], "error");
    }

    /// ⭐⭐ **级别闸门在「字段表达式求值之前」** —— 拿副作用测的，不是读源码推的。
    ///
    /// ⚠️ **副作用必须放在字段表达式里，不能放在 `Debug::fmt` 里**：
    /// 我第一版写成 `?Counted(&c)`（fmt 里计数），**变异实验证明它测不出东西**
    /// —— 把 `Layer::enabled` 整个删掉，它照样绿。原因：`?expr` 的构造发生在
    /// 宏展开处的 `if enabled { … }` 里面，而 `fmt` 又晚一层，`on_event` 里那句
    /// 「级别不到就 return」也把 `record` 挡在门外 —— 两条防线都能让 fmt 不跑。
    ///
    /// 现在 `probe_value()` 在**表达式求值**时就计数，这才真正区分
    /// 「`enabled` 在宏层短路」和「事件进来了再丢弃」：
    /// config = WARN ⇒ `info!` 那一行**连表达式都不该被求值**（计数不动）。
    #[test]
    fn level_gate_runs_before_fields_are_evaluated() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        static EVALS: AtomicUsize = AtomicUsize::new(0);
        /// 一旦被求值就 +1，并返回一个可 Debug 的值。
        fn probe_value() -> i32 {
            EVALS.fetch_add(1, Ordering::SeqCst);
            7
        }

        let tmp = tempfile::tempdir().unwrap();
        let w = writer(tmp.path(), LogLevel::Warn);
        let subscriber = tracing_subscriber::registry().with(LegionLayer::new(w, ""));

        EVALS.store(0, Ordering::SeqCst);
        tracing::subscriber::with_default(subscriber, || {
            // 低于阈值：表达式**不该被求值**
            tracing::info!(probe = probe_value(), "不该发生");
            assert_eq!(
                EVALS.load(Ordering::SeqCst),
                0,
                "info! 低于 WARN 阈值，字段表达式不该被求值 —— 级别闸门跑晚了"
            );

            // 达到阈值：必须被求值（否则上一条可能只是「探针没接上」）
            tracing::warn!(probe = probe_value(), "该发生");
            assert_eq!(
                EVALS.load(Ordering::SeqCst),
                1,
                "warn! 达到阈值，表达式必须被求值（否则是探针坏了，不是省了活）"
            );
        });

        let records = read_records(tmp.path());
        assert_eq!(records.len(), 1, "只有 warn 那条落盘");
        assert_eq!(records[0]["fields"]["probe"], 7, "字段值要真的是求值结果");
    }

    /// ⭐ 字段类型覆盖：str / i64 / u64 / f64 / bool / Display / Debug / Error。
    #[test]
    fn field_types_are_preserved() {
        let tmp = tempfile::tempdir().unwrap();
        let w = writer(tmp.path(), LogLevel::Trace);
        let subscriber = tracing_subscriber::registry().with(LegionLayer::new(w, ""));

        let err = std::io::Error::new(std::io::ErrorKind::TimedOut, "上游超时");
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(
                s = "文字",
                i = -7_i64,
                u = 42_u64,
                f = 1.5_f64,
                b = true,
                d = %"display值",
                x = ?vec![1, 2],
                error = &err as &dyn std::error::Error,
                "字段类型"
            );
        });

        let records = read_records(tmp.path());
        assert_eq!(records.len(), 1);
        let f = &records[0]["fields"];
        assert_eq!(f["s"], "文字");
        assert_eq!(f["i"], -7);
        assert_eq!(f["u"], 42);
        assert_eq!(f["f"], 1.5);
        assert_eq!(f["b"], true);
        assert_eq!(f["d"], "display值", "`%x` 不该带引号");
        assert_eq!(f["x"], "[1, 2]");
        assert_eq!(f["error"], "上游超时", "`error = &e` 要落成人话");
    }

    /// ⭐ 截断：20KB 的字段不许原样进文件（防上游打爆磁盘）。
    #[test]
    fn huge_field_is_truncated() {
        let tmp = tempfile::tempdir().unwrap();
        let w = writer(tmp.path(), LogLevel::Trace);
        let subscriber = tracing_subscriber::registry().with(LegionLayer::new(w, ""));

        let payload = "x".repeat(20 * 1024);
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!(blob = %payload, "巨大 payload");
        });

        let records = read_records(tmp.path());
        assert_eq!(records.len(), 1);
        let blob = records[0]["fields"]["blob"].as_str().unwrap();
        assert!(
            blob.len() < MAX_FIELD_BYTES + 64,
            "字段该被截断到 ~{MAX_FIELD_BYTES} 字节，实际 {} 字节",
            blob.len()
        );
        assert!(
            blob.contains("[truncated"),
            "要标出截断，别让人以为原文就这么短"
        );
    }

    /// 截断不能切开多字节字符（否则 `&s[..n]` 直接 panic）。
    #[test]
    fn truncate_never_splits_utf8() {
        // 每个汉字 3 字节 ⇒ 上限 4 会落在字中间
        let s = "汉".repeat(100);
        let out = truncate(&s, 4);
        assert!(out.starts_with('汉'), "got {out:?}");
        assert!(out.contains("[truncated"));
        // 边界处的极限值都不许 panic
        for max in 0..=7 {
            let _ = truncate(&s, max);
        }
    }

    /// 超长 msg 也要截断（不然一条 `warn!` 就能写掉几 MB）。
    #[test]
    fn huge_message_is_truncated() {
        let tmp = tempfile::tempdir().unwrap();
        let w = writer(tmp.path(), LogLevel::Trace);
        let subscriber = tracing_subscriber::registry().with(LegionLayer::new(w, ""));

        let payload = "y".repeat(20 * 1024);
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!("{payload}");
        });

        let records = read_records(tmp.path());
        let msg = records[0]["msg"].as_str().unwrap();
        assert!(
            msg.len() < MAX_MESSAGE_BYTES + 64,
            "msg 该被截断到 ~{MAX_MESSAGE_BYTES} 字节，实际 {} 字节",
            msg.len()
        );
    }

    /// 上游日志跟 legion 自己的日志**进同一个文件**，靠 `src` 分。
    #[test]
    fn upstream_shares_the_same_file_as_rust() {
        let tmp = tempfile::tempdir().unwrap();
        let w = writer(tmp.path(), LogLevel::Trace);
        w.write(LogRecord::new(
            LogSource::Rust,
            LogLevel::Info,
            "legion 自己的",
        ))
        .unwrap();

        let subscriber = tracing_subscriber::registry().with(LegionLayer::new(w, ""));
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!("上游的");
        });

        let files: Vec<String> = std::fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(
            files.len(),
            1,
            "两条通道必须是同一个文件（现在切过 = 写到两个文件了），实际 {files:?}"
        );

        let srcs: Vec<String> = read_records(tmp.path())
            .iter()
            .map(|r| r["src"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(srcs, vec!["rust", "upstream"]);
    }

    /// 级别映射一一对应（`tracing` 五档 ↔ `LogLevel` 五档，没有信息损失）。
    ///
    /// ⚠️ 「`install` 装失败不能 panic」那条测试**不在这里** —— 它会占掉本进程的
    /// 全局 subscriber，必须单文件单测试跑：`tests/tracing_bridge_install.rs`。
    #[test]
    fn level_mapping_is_one_to_one() {
        assert_eq!(level_of(Level::ERROR), LogLevel::Error);
        assert_eq!(level_of(Level::WARN), LogLevel::Warn);
        assert_eq!(level_of(Level::INFO), LogLevel::Info);
        assert_eq!(level_of(Level::DEBUG), LogLevel::Debug);
        assert_eq!(level_of(Level::TRACE), LogLevel::Trace);
    }
}
