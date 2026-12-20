//! 泵的**驱动** —— 把 `legion-mail` 里的策略接到真实宿主上。
//!
//! `legion_mail::pump` 里全是纯逻辑（该叫谁 / 打包 / 退避 / 冷却），它对外
//! 只有一个出口：[`Deliverer`]。本模块提供那个出口的**真实实现**
//! （[`crate::host::HostDeliverer`]）和**循环**（[`MailPump::spawn`]）。
//!
//! ## ⚠️ 为什么循环不写在壳里
//!
//! `src-tauri/Cargo.toml` 顶上写着「壳里不许写业务逻辑 / 进程启动 / 后台线程」。
//! 所以那一层只该调一行 [`MailPump::spawn`]；循环、失败处理、优雅停止都在这一层。
//!
//! ⚠️ **本模块不假设谁调它。** 启动点（放壳里 / 另建业务层模块 / 期 1 单独立 PR）
//! 是 #817 的待拍项，没定之前这里只是「能起、能停、测得出来」。
//!
//! ## 三条纪律
//!
//! | 纪律 | 错了会怎样 |
//! |---|---|
//! | 一轮失败**不杀线程** | 线程死掉 = 之后谁都不再被叫，而表面上一切正常 |
//! | 停要能在**一秒内**响应 | 关闭应用时卡两秒，用户以为卡死 |
//! | 地址→agent 只认 `legion` 通道 | 把 `er@weixin.local` 投给名叫 `er` 的本地 agent = 投错人 |

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::deliver::DeliverError;
use legion_mail::id::epoch_now;
use legion_mail::pump::{Deliverer, Pump, PumpConfig, TickReport};
use legion_mail::retention::RetentionConfig;

use crate::host::HostDeliverer;

/// 一轮跑完之后睡多久。跟 `legion_mail::pump::TICK_SECS` 是同一个数。
pub const TICK: Duration = Duration::from_secs(legion_mail::pump::TICK_SECS);

/// 邮件附件（盘上 blob）保留多少天 —— **编译期缺省值，合入即开**（煊 2026-12-20 冒）。
///
/// #1678 C1：不读任何环境变量（「没人会去设它」）。用户的口子在
/// `preferences.json` 的 `mailAttachKeepDays`（C2），这里只是「没设时走什么」。
///
/// ⚠️ 改它 = 改**所有人的默认行为**（默认从「不烧」变成「烧」）—— 不是能随手拍的数。
pub const MAIL_ATTACH_KEEP_DAYS: i64 = 30;

/// 睡觉切片 —— 决定「按停之后多久真的停」。
///
/// ⚠️ 不能直接 `sleep(2s)`：那样关闭应用时最多白等两秒。
/// 100 ms 对 CPU 完全可忽略（一轮 tick 本身就是零点几毫秒的事）。
const SLEEP_SLICE: Duration = Duration::from_millis(100);

// ─────────────────────── 地址 → agent ───────────────────────

/// 这个地址不是本机的一个 agent。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotAnAgent {
    /// 别的通道（`weixin` / `email`）—— 那些地址要等对应 adapter 落地才有人接。
    ForeignChannel(String),
}

impl std::fmt::Display for NotAnAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ForeignChannel(ch) => write!(
                f,
                "通道 `{ch}` 的地址不是本机 agent（只有 `{}` 通道才是人）",
                Channel::LEGION
            ),
        }
    }
}

/// 从邮件地址推出本机的 agent id。
///
/// # ⚠️ 只认 `legion` 通道
///
/// `er@weixin.local` 的 `er` **不是**本机的 `er` 这个人 —— 那是微信 adapter
/// 那边的会话标识。按「local part 就是 agent id」一刀切会把信投给错的人，
/// 而且投得成、不报错。
///
/// # ⚠️ 大小写
///
/// 库里的地址是 `Address::key()`（local part 已小写），而 agent 的 home 目录
/// 大小写敏感。所以这条路**只支持小写 id** —— 一个叫 `Adam` 的 agent 收不到信。
///
/// 这是刻意的：宁可「这个名字收不到」也不要「两个名字被当成同一个」。
/// 真要有大写 id，得在注册时把地址一起写进去（期 1 之后的事）。
pub fn agent_id_of(addr: &Address) -> Result<String, NotAnAgent> {
    match addr.channel() {
        Channel::Local(name) if name == Channel::LEGION => Ok(addr.local_part().to_string()),
        other => Err(NotAnAgent::ForeignChannel(other.as_str().to_string())),
    }
}

// ─────────────────────── 循环 ───────────────────────

/// 泵 + 它要用的两样东西。
///
/// 泛型 `D` 而不是 `Arc<dyn Deliverer>`：`Arc<dyn Trait>` 不满足
/// `Send + 'static`（trait 没写 supertrait），搬不进线程。用泛型就不用为了
/// 「能起线程」去改 `legion-mail` 的公开 trait。
pub struct MailPump<D: Deliverer> {
    inner: Pump,
    db: Arc<Db>,
    deliverer: Arc<D>,
}

impl<D: Deliverer> MailPump<D> {
    pub fn new(db: Arc<Db>, deliverer: Arc<D>, cfg: PumpConfig) -> Self {
        Self {
            inner: Pump::new(cfg),
            db,
            deliverer,
        }
    }

    /// 跑一轮，用**当前时刻**。
    ///
    /// 测试想要确定的时刻就别调这个，直接拿 `legion_mail::pump::Pump::tick`。
    pub fn tick_once(&mut self) -> Result<TickReport, DeliverError> {
        self.inner.tick(&self.db, &*self.deliverer, epoch_now())
    }
}

impl<D: Deliverer + Send + Sync + 'static> MailPump<D> {
    /// 起一个后台线程，每隔 `interval` 跑一轮。
    ///
    /// 返回的句柄 `Drop` 时**不会**自动停 —— 显式 `stop()`。理由：隐式行为
    /// 在「忘记 stop」和「以为已经停了」这两种情况下都长得一样。见 [`PumpHandle`]。
    pub fn spawn(mut self, interval: Duration) -> PumpHandle {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);

        let join = std::thread::Builder::new()
            .name("legion-mail-pump".to_string())
            .spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    match self.tick_once() {
                        Ok(report) => {
                            // ⚠️ 只在真有事时说，不然每 2 秒一条 = 没人再看日志
                            if !report.failed.is_empty() {
                                for f in &report.failed {
                                    tracing::warn!(
                                        who = %f.who,
                                        pack = %f.pack_id,
                                        reason = %f.reason,
                                        "传呼投递失败（已退避，下一轮再试）"
                                    );
                                }
                            }
                            if report.skipped_idle > 0 {
                                // 有信、但包空了 ⇒ 几乎只可能是两个泵同时在跑
                                tracing::warn!(
                                    n = report.skipped_idle,
                                    "有人有信却没打包成功 —— 检查是否有第二个泵在跑"
                                );
                            }
                            // ⚠️ 保留期（默认关着）。烧掉的东西是**不可逆**的，
                            //    所以只在本轮真动了东西（或碰了壁/撞了上限）时说一句 —— 每小时一条
                            //    「扫了、什么都没发生」会把日志淹掉，而淹掉的日志等于没日志。
                            //
                            // ⚠️ 文案别写「烧到了」：`capped` 可以被**被拒的脏行单独点亮**
                            //    （batch 条全是越界行 ⇒ 什么也没动、各计数全 0），
                            //    「烧到了」会跟数字对不上（李维斯 25856）。
                            if let Some(b) = &report.burned {
                                if !b.is_noop() || b.capped {
                                    tracing::info!(
                                        bodies = b.bodies_gone,
                                        attachments = b.attachments_gone,
                                        blobs = b.blobs_gone,
                                        files_removed = b.files_removed,
                                        files_failed = b.files_failed,
                                        orphans = b.orphans_removed,
                                        rejected = b.blob_paths_rejected,
                                        skipped_no_root = b.blob_skipped_no_root,
                                        capped = b.capped,
                                        "保留期：清扫了一轮（数字见字段；capped = 还有下一轮）"
                                    );
                                }
                            }
                            // ⚠️ 清扫失败**不影响投递**（泵里已将它降级为字段），
                            //    但也不能静默：烧不掉 = 别人的话在库里多躺一天。
                            if let Some(e) = &report.burn_error {
                                tracing::warn!(err = %e, "保留期清扫失败（这一轮没烧成，下一轮再试）");
                            }
                        }
                        // ⚠️ **不 break**。线程死掉的话，之后谁都不再被叫，
                        //    而界面上完全看不出异常（这正是最坏的那类失败）。
                        Err(e) => tracing::warn!(err = %e, "泵的这一轮整体失败（下一轮再看）"),
                    }
                    sleep_unless_stopped(&flag, interval);
                }
            })
            .expect("起不了 legion-mail-pump 线程");

        PumpHandle {
            stop,
            join: Some(join),
        }
    }
}

// ─────────────────────── 装配（壳只调这一行）───────────────────────

/// 起传呼泵 —— **壳里那一行**。
///
/// 这就是「循环在 ides、启动点在壳」那条纪律的接口面：壳负责
/// 「造好 host 之后调一次、退出前 `stop()`」，不写循环、不碰策略、
/// 不认识 `DeliveryPack`。
///
/// ## ⚠️ 调用方必须**持有**返回值
///
/// [`PumpHandle`] 的 `Drop` 只立旗子、不 join（理由见那个类型）。
/// 所以 `start_mail_pump(..);` 这样丢掉返回值 = 泵在 100 ms 内自己退，
/// 而**表面上什么都正常**：工具在、信在排队、就是没人来叫。
///
/// 这也是为什么它不学 `legion_core::processes::set_notifier` 那种全局单例
/// —— 那个 setter 自己起线程、自己管生命周期，调用方想丢都丢不掉；
/// 这里返回把手，所有权是显式的。
///
/// ## ⚠️ `db` 必须是**信所在的那个库**
///
/// 传另一个库不会报错 —— 泵会每两秒安静地查到零封信。
pub fn start_mail_pump(db: Arc<Db>, deliverer: Arc<HostDeliverer>) -> PumpHandle {
    start_mail_pump_with(db, deliverer, production_pump_config(), TICK)
}

/// 生产用的泵策略 —— **只在这一处给**。
///
/// #1678 C1（煊 2026-12-20 冒）：**附件缺省 30 天，合入即开**。
///
/// | 项 | 生产的值 |
/// |---|---|
/// | `attach_ttl_secs` | `Some(30 * 86400)`（[`MAIL_ATTACH_KEEP_DAYS`]）|
/// | `body_ttl_secs` | `None` —— **另一条决定**，别顺手开 |
/// | `blob_root` | `Roots::try_detect().attachments()`；拿不到 ⇒ `None` ⇒ 本轮跳过 blob 清扫 |
///
/// ⚠️ **别改 `RetentionConfig::default()`**：库层「默认不焚」是既有语义，
/// 一堆测试拿它当夹具（`default_is_off`）。生产那一份在这里给。
///
/// ⚠️ 开了 `attach_ttl_secs` 会把 `ATTACHMENTS` 那条 inline SQL 也带着跑
/// （它看 `storage = 'inline'`）—— 真库 inline 0 行，眼下无害。
pub fn production_pump_config() -> PumpConfig {
    PumpConfig {
        retention: RetentionConfig {
            attach_ttl_secs: Some(MAIL_ATTACH_KEEP_DAYS * 86_400),
            blob_root: legion_core::paths::Roots::try_detect()
                .ok()
                .map(|r| r.attachments()),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// 同上，但节拍和策略可换。
///
/// ⚠️ 只给测试用：生产路径走 [`start_mail_pump`]。换成更短的 `interval`
/// 能让测试在毫秒级看到「真的投出去了」。
pub fn start_mail_pump_with(
    db: Arc<Db>,
    deliverer: Arc<HostDeliverer>,
    cfg: PumpConfig,
    interval: Duration,
) -> PumpHandle {
    MailPump::new(db, deliverer, cfg).spawn(interval)
}

/// 分片睡 —— 每 [`SLEEP_SLICE`] 醒来检查一次该不该停。
///
/// ⚠️ `pub(crate)`：`mail_ingress` 也用它。两边各写一份的话，「按停多久真停」
///    这条纪律就变成两个可以漂的数 —— 而漂了之后没有任何测试会红。
pub(crate) fn sleep_unless_stopped(stop: &AtomicBool, total: Duration) {
    let mut left = total;
    while !left.is_zero() && !stop.load(Ordering::Relaxed) {
        let chunk = left.min(SLEEP_SLICE);
        std::thread::sleep(chunk);
        left = left.saturating_sub(chunk);
    }
}

/// 泵的把手。
///
/// ⚠️ **`Drop` 不自动停。** 如果 Drop 里 join，那么「谁 drop 了它」这件事
/// 就变成了隐式语义：库内部 drop 一个临时值 = 泵悄悄停了，没人知道。
/// 显式 `stop()` 至少留一行调用点可查。
pub struct PumpHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl PumpHandle {
    /// 停。幂等（停两次不会 panic）。
    ///
    /// 最坏情况等到一轮 tick 结束 + 一个睡眠切片（100 ms 量级）。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.join.take() {
            // ⚠️ join 失败（线程 panic 了）不该把调用方一起炸掉 ——
            //    能走到这儿说明已经要关了，吞掉比 panic 好。
            let _ = h.join();
        }
    }

    /// 停了没有（给状态显示用）。
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

impl Drop for PumpHandle {
    fn drop(&mut self) {
        // 只把旗子立起来，**不 join** —— 理由见类型注释。
        // 不立旗子的话，句柄没了线程还在跑，那是更糟的泄漏。
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Mutex;

    use legion_mail::address::Channel;
    use legion_mail::deliver::DeliveryPack;
    use legion_mail::post::{post, Direction, NewMessage, NewRecipient};
    use legion_mail::schema::migrate;

    fn a(s: &str) -> Address {
        Address::parse(s).expect("测试地址必须合法")
    }

    // ───────── 地址 → agent ─────────

    #[test]
    fn legion_address_maps_to_local_part() {
        assert_eq!(agent_id_of(&a("ade@legion.local")).unwrap(), "ade");
        assert_eq!(agent_id_of(&a("xiaoyue@legion.local")).unwrap(), "xiaoyue");
    }

    #[test]
    fn other_channels_are_not_local_agents() {
        // ⚠️ er@weixin.local 的 `er` 不是本机那个 er。
        match agent_id_of(&a("er@weixin.local")) {
            Err(NotAnAgent::ForeignChannel(ch)) => assert_eq!(ch, "weixin"),
            other => panic!("weixin 地址不该被当成 agent：{other:?}"),
        }
        match agent_id_of(&a("someone@qq.com")) {
            Err(NotAnAgent::ForeignChannel(ch)) => assert_eq!(ch, "email"),
            other => panic!("公网地址不该被当成 agent：{other:?}"),
        }
    }

    #[test]
    fn foreign_channel_error_says_which_one() {
        // 错误里要说清是哪个通道 —— 「不是 agent」这种话排查时等于没说
        let e = agent_id_of(&a("er@weixin.local")).unwrap_err();
        let s = e.to_string();
        assert!(s.contains("weixin"), "错误里没提通道名：{s}");
        assert!(s.contains("legion"), "错误里没提只有哪个通道才是人：{s}");
    }

    // ───────── 睡眠切片 ─────────

    #[test]
    fn sleep_stops_early_when_flagged() {
        let flag = AtomicBool::new(true); // 一开始就是「该停了」
        let t0 = std::time::Instant::now();
        sleep_unless_stopped(&flag, Duration::from_secs(30));
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "已经立了旗子还在睡：{:?}",
            t0.elapsed()
        );
    }

    // ───────── 循环 ─────────

    /// 记下每批投给谁；可以指定某些人永远失败。
    struct Recorder {
        busy: AtomicBool,
        fail_for: Mutex<HashSet<String>>,
        seen: Mutex<Vec<String>>,
    }

    impl Recorder {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                busy: AtomicBool::new(false),
                fail_for: Mutex::new(HashSet::new()),
                seen: Mutex::new(Vec::new()),
            })
        }
        fn seen(&self) -> Vec<String> {
            self.seen.lock().unwrap().clone()
        }
        fn fail_for(&self, who: &str) {
            self.fail_for.lock().unwrap().insert(who.to_string());
        }
    }

    impl Deliverer for Recorder {
        fn is_busy(&self, _who: &Address) -> bool {
            self.busy.load(Ordering::Relaxed)
        }
        fn submit(&self, who: &Address, _pack: &DeliveryPack) -> Result<(), String> {
            let k = who.key();
            if self.fail_for.lock().unwrap().contains(&k) {
                return Err("模拟的投递失败".to_string());
            }
            self.seen.lock().unwrap().push(k);
            Ok(())
        }
    }

    fn empty_db() -> Arc<Db> {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        Arc::new(db)
    }

    fn mail_to(db: &Db, to: &str) {
        let mut m = NewMessage::internal_in(
            Channel::Local(Channel::LEGION.to_string()),
            a("xiaoyue@legion.local"),
            "在吗",
        );
        m.direction = Direction::Out;
        m.body_text = Some("正文".to_string());
        m.recipients = vec![NewRecipient::to(a(to))];
        post(db, m).unwrap();
    }

    fn db_with_mail(to: &str) -> Arc<Db> {
        let db = empty_db();
        mail_to(&db, to);
        db
    }

    fn wait_until(f: impl Fn() -> bool, timeout: Duration) -> bool {
        let t0 = std::time::Instant::now();
        while t0.elapsed() < timeout {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        f()
    }

    #[test]
    fn spawned_pump_delivers_and_marks_the_row() {
        let db = db_with_mail("ade@legion.local");
        let rec = Recorder::new();
        let mut h = MailPump::new(Arc::clone(&db), Arc::clone(&rec), PumpConfig::default())
            .spawn(Duration::from_millis(20));

        assert!(
            wait_until(|| !rec.seen().is_empty(), Duration::from_secs(3)),
            "泵起了 3 秒一封都没投出去"
        );
        h.stop();

        assert_eq!(rec.seen(), vec!["ade@legion.local".to_string()]);

        // 而且库里那行真的变成 delivered 了 —— 只投不记账 = 重投一遍
        let state: String = db
            .with(|c| Ok(c.query_row("SELECT state FROM mail_recipient", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(state, "delivered");
    }

    #[test]
    fn stop_returns_quickly() {
        // ⚠️ 直接 sleep(2s) 的写法会让关闭应用卡两秒。分片睡就是为了这条。
        let db = db_with_mail("ade@legion.local");
        let rec = Recorder::new();
        let mut h =
            MailPump::new(Arc::clone(&db), Arc::clone(&rec), PumpConfig::default()).spawn(TICK);
        std::thread::sleep(Duration::from_millis(50));

        let t0 = std::time::Instant::now();
        h.stop();
        assert!(
            t0.elapsed() < Duration::from_secs(1),
            "按停等了 {:?}",
            t0.elapsed()
        );
        assert!(h.is_stopped());
        // 幂等：再停一次不该炸
        h.stop();
    }

    #[test]
    fn one_bad_recipient_does_not_starve_the_others() {
        // 线程级的「单个失败不中断整轮」：ade 永远失败，er 必须被投到。
        let db = {
            let db = Db::open_in_memory().unwrap();
            migrate(&db).unwrap();
            for to in ["ade@legion.local", "er@legion.local"] {
                let mut m = NewMessage::internal_in(
                    Channel::Local(Channel::LEGION.to_string()),
                    a("xiaoyue@legion.local"),
                    "在吗",
                );
                m.direction = Direction::Out;
                m.body_text = Some("正文".to_string());
                m.recipients = vec![NewRecipient::to(a(to))];
                post(&db, m).unwrap();
            }
            Arc::new(db)
        };

        let rec = Recorder::new();
        rec.fail_for("ade@legion.local");
        let mut h = MailPump::new(Arc::clone(&db), Arc::clone(&rec), PumpConfig::default())
            .spawn(Duration::from_millis(20));

        assert!(
            wait_until(
                || rec.seen().iter().any(|x| x == "er@legion.local"),
                Duration::from_secs(3)
            ),
            "坏掉的收件人把别人堵住了：{:?}",
            rec.seen()
        );
        h.stop();
        assert!(!rec.seen().iter().any(|x| x == "ade@legion.local"));
    }

    #[test]
    fn a_busy_agent_is_never_woken() {
        let db = db_with_mail("ade@legion.local");
        let rec = Recorder::new();
        rec.busy.store(true, Ordering::Relaxed);
        let mut h = MailPump::new(Arc::clone(&db), Arc::clone(&rec), PumpConfig::default())
            .spawn(Duration::from_millis(20));

        std::thread::sleep(Duration::from_millis(200));
        h.stop();
        assert!(rec.seen().is_empty(), "在忙的 agent 被叫醒了");
    }

    /// ⚠️ **丢了句柄 = 泵会自己停。**
    ///
    /// 这条测的不是泵，是**调用方容易犯的那个错**：
    /// 壳里写 `start_mail_pump(..);` 而不用变量接住——
    /// 返回值立刻被 drop ⇒ 旗子立起来 ⇒ 泵在 100 ms 内自己退。
    ///
    /// 而那种状态**表面上一切正常**：工具在、信在排队、就是没人来叫。
    /// 最坏的一类失败（静默失效）就是这么长出来的。
    ///
    /// 所以断言的方向是「**不该**被投」：
    ///
    /// | Drop | 这封新信 | 该红吗 |
    /// |---|---|---|
    /// | 真的立了旗子 | 永远不被投 | 不红 ✅ |
    /// | 忘了立旗子 | 600 ms 内被投 | 红 ❌ |
    #[test]
    fn dropping_the_handle_stops_the_pump() {
        let db = empty_db();
        let rec = Recorder::new();
        let h = MailPump::new(Arc::clone(&db), Arc::clone(&rec), PumpConfig::default())
            .spawn(Duration::from_millis(20));
        drop(h);

        // 等线程真退出（最坏一轮 tick + 一个睡眠切片）。
        // ⚠️ 这里 sleep 是为了**让被测对象先停下来**，不是为了「等它干活」——
        //    所以慢一点只会让断言更不容易假红，不会引入 flaky。
        std::thread::sleep(Duration::from_millis(300));

        // 现在才有信 —— 句柄已经丢了，它不该被任何人碰
        mail_to(&db, "ade@legion.local");

        assert!(
            !wait_until(|| !rec.seen().is_empty(), Duration::from_millis(600)),
            "句柄都丢了泵还在投 —— `Drop` 没立旗子"
        );
    }

    // ───────── 生产策略（#1678 C1 / 判据 11）─────────

    /// ⭐ 生产**真的开着**附件 TTL（缺省 30 天），而正文 TTL 仍关。
    ///
    /// 反例：`start_mail_pump()` 换回 `PumpConfig::default()`（那就是全关 ——
    /// 「合进去了、但什么都没烧」）⇒ 这条红。
    #[test]
    fn production_pump_config_opens_attach_ttl_only() {
        let c = production_pump_config();
        assert_eq!(
            c.retention.attach_ttl_secs,
            Some(30 * 86_400),
            "附件缺省 30 天、合入即开"
        );
        assert_eq!(
            c.retention.attach_ttl_secs,
            Some(MAIL_ATTACH_KEEP_DAYS * 86_400),
            "常量与接线处必须同一个数"
        );
        assert_eq!(
            c.retention.body_ttl_secs, None,
            "⚠️ 正文 TTL 是另一条决定 —— 别顺手开"
        );
        assert!(c.retention.is_on(), "生产不该是「什么都没配」");
        // 库层的默认仍然是「不焚」（不能把生产那份写进 Default）
        assert!(!RetentionConfig::default().is_on());
    }

    /// ⭐ `start_mail_pump()` 必须**委派给** `production_pump_config()`。
    ///
    /// 它现在是**一行**委派（第三个参数是 `production_pump_config()`）——
    /// 换回 `PumpConfig::default()` 就红（那就是「合进去了、但什么都没烧」）。
    ///
    /// 为何不用行为断言：「泵用的是哪份 cfg」从 `PumpHandle` 上看不出来，
    /// 而跑一轮真 sweep 需要造库 + 倒时间。把那一行钉在源码上是同一件事的**直接**做法。
    ///
    /// ⚠️ 针是**拼出来的**：`include_str!` 连本测试的源码一起读进来 —— 写成字面量的话
    /// 它自己就算「命中了」，变异打不红。
    #[test]
    fn start_mail_pump_delegates_to_the_production_config() {
        const SRC: &str = include_str!("mail_pump.rs");
        let good = ["production_pump_config()", ",", " TICK)"].concat();
        let bad = ["PumpConfig::default()", ", TICK)"].concat();
        assert!(
            SRC.contains(&good),
            "⚠️ start_mail_pump 必须一行委派给 production_pump_config()"
        );
        assert!(
            !SRC.contains(&bad),
            "⚠️ start_mail_pump 不许退回 PumpConfig::default()"
        );
    }
}
