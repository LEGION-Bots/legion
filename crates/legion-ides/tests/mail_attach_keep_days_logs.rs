//! 保留期清扫的**日志判据**（#1678 C3）—— 为什么单开一个文件（一个二进制、一条测试）。
//!
//! # ⚠️⚠️ 为什么不能在 `src/mail_pump.rs` 的 `#[cfg(test)]` 里断言日志
//!
//! `tracing` 的宏有 **callsite interest 缓存**：某个 callsite 第一次被调到时若
//! **没有 subscriber**，会被缓存成「没人关心」，之后**装了 subscriber 也直接跳过**。
//! 库内单测是**同一个进程里 600 多条测试并行跑** —— 别的测试不带 subscriber 地
//! 撞上同一个 callsite，我这边的捕获就可能收到空列表。
//!
//! 这不是理论：2026-12-21 的变异跑了一轮，`first_sweep_logs_even_when_noop` 与
//! `never_clean_logs_off_once_even_if_pumped_ten_times` **一起**收到 `[]`（同一个
//! 进程，另 30 次连跑都绿）—— 一次真实发生过的假红。仓库里 `crates/legion-ides/Cargo.toml`
//! 也记着同一课（shi 踩的）：**断言日志的测试要放进独立二进制的集成测试才稳**。
//!
//! ⇒ 这里只有**一条** `#[test]`：单线程、装 subscriber 在前、没有任何并行测试抢
//!   callsite。别拆成多条 `#[test]`（拆了就又把并行抢回来了）。
//!
//! # 判据
//!
//! | 断言 | 守什么 |
//! |---|---|
//! | 首轮空转也**有**一条 `保留期：清扫了一轮` | 「跑了没活干」和「泵没起」分得开 |
//! | 第二轮空转**没有** | 不淹日志（每小时一条） |
//! | 永不清理档 10 tick **只 1 条** `永不清理` | 出口 b 存在 + 同值不重复打 |
//! | 30 天档**没有** `永不清理` | 别的值不误打 |

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use legion_core::db::Db;
use legion_core::preferences;
use legion_ides::mail_pump::MailPump;
use legion_mail::address::Address;
use legion_mail::deliver::DeliveryPack;
use legion_mail::pump::{Deliverer, PumpConfig};
use legion_mail::retention::RetentionConfig;
use legion_mail::schema::migrate;

/// 这个文件里的库都是空的 —— 投递器永远不会被叫到（签名要对得上）。
struct NopDeliverer;

impl Deliverer for NopDeliverer {
    fn is_busy(&self, _who: &Address) -> bool {
        false
    }
    fn submit(&self, _who: &Address, _pack: &DeliveryPack) -> Result<(), String> {
        Ok(())
    }
}

/// 把事件文案收起来的最小 layer（跟库内那版同一个形状）。
struct MsgSink(Arc<Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for MsgSink {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        struct V(String);
        impl tracing::field::Visit for V {
            fn record_debug(&mut self, _f: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.push_str(&format!("{value:?}"));
            }
        }
        let mut v = V(String::new());
        event.record(&mut v);
        self.0.lock().unwrap().push(v.0);
    }
}

fn with_log_capture<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    use tracing_subscriber::layer::SubscriberExt;
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let subscriber = tracing_subscriber::registry().with(MsgSink(Arc::clone(&seen)));
    let out = tracing::subscriber::with_default(subscriber, f);
    let lines = seen.lock().unwrap().clone();
    (out, lines)
}

fn empty_db() -> Arc<Db> {
    let db = Db::open_in_memory().unwrap();
    migrate(&db).unwrap();
    Arc::new(db)
}

/// 装好偏好文件 + 配置的泵。`blob_root` 一律装上（不装时 blob 那步会置
/// `blob_skipped_no_root = true` ⇒ `is_noop()` 是 **false** ⇒ 那条 info 靠的是
/// `!is_noop()` 而不是「首轮」—— 2026-12-21 的变异逮到过这一条假绿）。
fn pump_with_prefs(
    json: &str,
    sweep_every_secs: i64,
) -> (MailPump<NopDeliverer>, tempfile::TempDir) {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(preferences::path(d.path()), json).unwrap();
    let cfg = PumpConfig {
        retention: RetentionConfig {
            sweep_every_secs,
            blob_root: Some(PathBuf::from(d.path())),
            ..Default::default()
        },
        ..Default::default()
    };
    let p = MailPump::new(empty_db(), Arc::new(NopDeliverer), cfg)
        .with_prefs_root(Some(d.path().to_path_buf()));
    (p, d)
}

const SWEEP: &str = "保留期：清扫了一轮";
const OFF: &str = "永不清理";

#[test]
fn retention_logs_first_round_and_never_clean_once() {
    // ── ① 出口 a：首轮空转也有一条，第二轮空转没有 ──
    let (mut p, _d) = pump_with_prefs(r#"{"mailAttachKeepDays":30}"#, 3600);
    let (r, lines) = with_log_capture(|| p.tick_once_at(1_000_000).unwrap());
    let b = r.burned.as_ref().expect("首轮该扫一轮");
    assert!(
        b.is_noop(),
        "前提：这一轮必须是真空转（blob 根装上了吗？）：{b:?}"
    );
    let sweeps: Vec<&String> = lines.iter().filter(|l| l.contains(SWEEP)).collect();
    assert_eq!(sweeps.len(), 1, "首轮空转也要有一条 info：{lines:#?}");

    let (_, lines2) = with_log_capture(|| {
        p.tick_once_at(1_000_002).unwrap();
    });
    assert!(
        !lines2.iter().any(|l| l.contains(SWEEP)),
        "之后空转不该打（每小时一条会淹日志）：{lines2:#?}"
    );
    assert!(
        !lines.iter().any(|l| l.contains(OFF)),
        "30 天不该打「永不清理」：{lines:#?}"
    );

    // ── ② 出口 b：永不清理档 10 tick 只 1 条 ──
    let (mut p, _d) = pump_with_prefs(r#"{"mailAttachKeepDays":0}"#, 0);
    let (_, lines) = with_log_capture(|| {
        for i in 0..10 {
            p.tick_once_at(1_000_000 + i * 2).unwrap();
        }
    });
    let off: Vec<&String> = lines.iter().filter(|l| l.contains(OFF)).collect();
    assert_eq!(off.len(), 1, "永不清理：10 tick 只该 1 条：{lines:#?}");

    // ── ③ 缺键（= 30 天）不误打「永不清理」──
    let (mut p, _d) = pump_with_prefs("{}", 3600);
    let (_, lines) = with_log_capture(|| {
        p.tick_once_at(1_000_000).unwrap();
    });
    assert!(
        !lines.iter().any(|l| l.contains(OFF)),
        "缺键（= 30 天）不该打「永不清理」：{lines:#?}"
    );
}
