//! 入站循环 —— 把**外部通道**上的信真的拉进邮局。
//!
//! 在这之前，`poll_into` 和 `chief_inbox_owner` 两个函数在生产代码里**调用方为零**
//! （`git grep` 实测）。邮局有入海口、有闸门、有翻译层，全都有测试，
//! 就是没人拧开水龙头 —— 所以「微信上来一封信」这件事，直到本模块落地前
//! 在真环境里一次都没发生过。
//!
//! ## ⚠️ 一个 token 只能有一个轮询者（#1231）
//!
//! 本模块是 `poll_into` 的唯一生产调用点。两个 legion 进程各自扫到同一个 token
//! ⇒ 两个 poll 循环争 `mail_adapter_state` 那一行游标 ⇒ **同一批信被推两次、
//! 中间那批永久丢，而两条线各自的日志都是绿的**。
//!
//! 所以 [`start`] 必须先拿到一把**进程级排他锁**（[`crate::mail_lock`]），
//! 拿不到就 `Err` —— 拒绝启动并说出是谁占着。锁跟着 [`IngressHandle`] 活。
//!
//! ## 它不认识微信
//!
//! 本模块只认 [`MailAdapter`] 契约。`WeixinAdapter` 由装配层造好递进来 ——
//! 这样 `legion-ides` 不用把 `wechat-ilink` / `reqwest` / `aes` 拖进依赖树
//! （那套东西只在用到它的那个二进制里背一次）。
//!
//! 反过来也不对：**adapter 不认识 legion 的 agent**，所以「这批信投给谁」
//! 是外面递进来的闭包，每轮现算一次。
//!
//! ## ⚠️ 为什么收件人**每轮现算**，而不是启动时算一次
//!
//! `org.toml` 里的总管是会换的（用户点一下皇冠）。启动时算死的话，
//! 换了总管之后信继续投给**前一个**总管，而且不报错、不告警 ——
//! 那是「静默投错人」，比不投更坏：收件人以为自己在处理新消息，
//! 真正的总管不知道有信来过。
//!
//! 每轮读一次 `org.toml`（几 KB）换掉这个失效模式，划算。
//!
//! ## ⚠️ 为什么它**不能**并进传呼泵
//!
//! 泵是 2 秒 tick；`poll()` 一轮要阻塞到长轮询返回（iLink 实测 18.2 秒，
//! SDK 内层超时 45 秒）。并进去 = 每一轮投递被卡 18 秒 =
//! 「agent 干完活 8 秒冷却后该收到信」变成「最多 26 秒之后才收到」。
//!
//! 两个循环、两条线程、两个节拍。
//!
//! ## ⚠️ 停：立旗子**不 join**
//!
//! [`IngressHandle::stop`] 只立旗子、立刻返回。理由是 `poll()` 正卡在
//! HTTP 里时，join 会卡住调用方最多一个 `poll()` 周期（45 秒）——
//! 关闭应用卡 45 秒，用户以为死机。
//!
//! 代价：停之后线程还活一个 `poll()` 周期。这期间它**不会再拉新的一轮**
//! （醒来第一件事看旗子），而且 `Arc<Db>` 让库在它退出前不会析构。
//! 真要等它真退出的地方（测试）用 [`IngressHandle::join`]。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use legion_core::db::Db;
use legion_mail::adapter::{poll_into, MailAdapter, PollError};
use legion_mail::address::Address;

use crate::mail_lock::{ExclusiveLock, LockHeld};
use crate::mail_pump::sleep_unless_stopped;

// ─────────────────────── 节拍 ───────────────────────

/// 一轮**成功**之后睡多久。
///
/// 1 秒是刻意的短：`poll()` 自己就会阻塞一个长轮询周期（有消息 0.3 秒 /
/// 没消息 18.2 秒），所以「拉下一轮」的真空率主要不在这个数上。
/// 给 0 会让「上游立刻回空」的那种情况下热循环打 HTTP。
pub const IDLE_AFTER_SUCCESS: Duration = Duration::from_secs(1);

/// **未就绪**（等扫码 / 等改配置）时多久问一次。
///
/// 这个状态里 `poll_into` 只调 `status()`，**一个网络请求都不发** ——
/// 所以问得勤不花任何代价。20 秒的意义是：用户扫码 / 写好 token 之后，
/// 最多 20 秒通道自己活过来，不用重启 legion。
///
/// ⚠️ 但它**不会**自动重造 adapter（见模块文档「第一版的已知限制」）——
/// 这一版里 token 是装配时读的，改了要重启。
pub const IDLE_AFTER_NOT_READY: Duration = Duration::from_secs(20);

/// 可重试失败（网络抖 / 5xx / 被限流）的**指数退避起点**。
pub const BACKOFF_MIN: Duration = Duration::from_secs(1);

/// 指数退避上限。到顶之后就一直按这个节奏试，不再往上涨。
///
/// 60 秒：比长轮询本身（18.2 秒）长，比「用户会觉得坏了」短。
pub const BACKOFF_MAX: Duration = Duration::from_secs(60);

/// **卡住**了（不可重试的错 / 我们自己的库坏了 / 有人冒名）之后多久再看一眼。
///
/// 这几种都是「要人去看」的状态，退避到 60 秒就够；再慢会让
/// 「其实已经好了」多等。它们**必须打日志**，不然就是个永远的静默卡死。
pub const IDLE_AFTER_STUCK: Duration = Duration::from_secs(60);

// ─────────────────────── 配置 ───────────────────────

/// 入站循环的四个节拍。默认值见各常量。
#[derive(Debug, Clone)]
pub struct IngressConfig {
    pub idle_after_success: Duration,
    pub idle_after_not_ready: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    pub idle_after_stuck: Duration,
}

impl Default for IngressConfig {
    fn default() -> Self {
        Self {
            idle_after_success: IDLE_AFTER_SUCCESS,
            idle_after_not_ready: IDLE_AFTER_NOT_READY,
            backoff_min: BACKOFF_MIN,
            backoff_max: BACKOFF_MAX,
            idle_after_stuck: IDLE_AFTER_STUCK,
        }
    }
}

/// 「这一批信投给谁」—— 每轮现算一次。
///
/// `Err(String)` 里的那句话是**给人看的**，会原样进日志。调用方（装配层）
/// 用 `legion_mail::adapter::route` 那一组错误拼它 —— 但本模块不认识
/// `RouteError`，理由跟它不认识微信一样：策略留在外面。
///
/// ⚠️ 返回 `Err` 时这一轮**什么都不拉**：拉了也没处放，而拉完不落库
/// 会让游标和库脱节（`poll_into` 是先拉后落，游标推在最后）。
pub type OwnerSource = Arc<dyn Fn() -> Result<Address, String> + Send + Sync>;

// ─────────────────────── 循环 ───────────────────────

/// 循环里**上一轮**处于哪种状态 —— 只用来「状态变了才打日志」。
///
/// 不打这一层的话，一条卡住的通道会每 60 秒刷一行，一周一万行；
/// 刷屏的日志等于没日志，而真出问题时人只会去翻最近的那几行。
#[derive(Debug, Clone, PartialEq, Eq)]
enum LastState {
    /// 刚起来，下一轮的状态不管是什么都值得说一句
    Fresh,
    /// 正在正常拉
    Flowing,
    /// 未就绪，卡在 `need` 那一步
    NotReady(String),
    /// 可重试失败，退避到 `next`
    BackingOff(String),
    /// 卡住了，要人看
    Stuck(String),
}

struct LoopState {
    adapter: Box<dyn MailAdapter + Send>,
    db: Arc<Db>,
    owner: OwnerSource,
    /// 入站附件的落盘根（`~/.legion/attachments/`）—— 由 [`start`] 现算一次传进来
    /// （#1336 阶段 D）。`poll_into` 会把附件写到这棵树下面、库里记相对路径。
    attachments_root: PathBuf,
    cfg: IngressConfig,
    stop: Arc<AtomicBool>,
    last: LastState,
    backoff: Duration,
}

impl LoopState {
    /// 睡一会儿，但按 100 ms 切片醒来检查旗子。
    fn sleep(&self, d: Duration) {
        sleep_unless_stopped(&self.stop, d);
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// 跑一轮。返回「这一轮之后该睡多久」。
    ///
    /// 所有分支都必须返回一个时长 —— 有一条返回 `None` 而调用方忘了处理，
    /// 就是热循环打上游。
    fn tick(&mut self) -> Duration {
        let channel = self.adapter.channel();

        // ── ① 收件人。没有总管 = 这一轮不拉 ──
        //
        // ⚠️ 顺序是刻意的：**先问收件人、再问 adapter**。
        //    反过来的话，一条没配总管的楼会每 20 秒打一次 iLink 的长轮询，
        //    拉回来一整批、然后一条都落不下去 —— 上游白等 18 秒，
        //    我们这边日志里只有「没有总管」，看不出还有人在打网络。
        let owner = match (self.owner)() {
            Ok(a) => a,
            Err(why) => {
                let key = format!("no_owner: {why}");
                if self.last != LastState::Stuck(key.clone()) {
                    tracing::warn!(
                        channel = %channel,
                        why = %why,
                        "入站没有收件人 —— 这一轮不拉（配一个总管，或者修 org.toml）"
                    );
                    self.last = LastState::Stuck(key);
                }
                return self.cfg.idle_after_stuck;
            }
        };

        // ── ② 拉一轮并落库 ──
        match poll_into(&self.db, &mut *self.adapter, &owner, &self.attachments_root) {
            Ok(report) => {
                // 状态变化才说 —— 不然每 19 秒一条，日志就没法看了
                if self.last != LastState::Flowing {
                    tracing::info!(
                        channel = %channel,
                        to = %owner,
                        cursor_after = %report.cursor_after,
                        "入站通道通了（上一状态：{:?}）",
                        self.last
                    );
                    self.last = LastState::Flowing;
                }
                // 真收到信才说一句 —— 「拉了一轮、0 条」是常态，不值得占一行
                if report.inserted > 0 || report.duplicated > 0 {
                    tracing::info!(
                        channel = %channel,
                        to = %owner,
                        fetched = report.fetched,
                        inserted = report.inserted,
                        duplicated = report.duplicated,
                        "外部来信已落库"
                    );
                }
                self.backoff = self.cfg.backoff_min;
                self.cfg.idle_after_success
            }

            // ── ③ 未就绪：不是失败，等 ──
            Err(PollError::NotReady { need, detail }) => {
                let key = format!("{need:?}");
                if self.last != LastState::NotReady(key.clone()) {
                    tracing::info!(
                        channel = %channel,
                        need = ?need,
                        detail = %detail,
                        "入站通道未就绪（等人的动作，不是故障）"
                    );
                    self.last = LastState::NotReady(key);
                }
                self.cfg.idle_after_not_ready
            }

            // ── ④ adapter 报错 ──
            Err(PollError::Adapter(e)) => {
                if e.is_retryable() {
                    let d = self.backoff;
                    let in_ms = d.as_millis();
                    if self.last != LastState::BackingOff(e.kind().to_string()) {
                        tracing::warn!(
                            channel = %channel,
                            kind = e.kind(),
                            detail = %e,
                            retry_in_ms = in_ms,
                            "入站失败（可重试）—— 指数退避"
                        );
                        self.last = LastState::BackingOff(e.kind().to_string());
                    }
                    // 翻倍，封顶
                    self.backoff = (self.backoff * 2).min(self.cfg.backoff_max);
                    return d;
                }

                // NotReady 已经在 poll_into 那层被拦下来了（它先问 status），
                // 走到这里的 Fatal 多半是「上游明确拒收」—— 重试没用，但也不能停线程
                let key = format!("{}-{e}", e.kind());
                if self.last != LastState::Stuck(key.clone()) {
                    tracing::warn!(
                        channel = %channel,
                        kind = e.kind(),
                        detail = %e,
                        "入站失败（不可重试）—— 这一轮之后不再重试同一批，先歇着；要人看一眼"
                    );
                    self.last = LastState::Stuck(key);
                }
                self.cfg.idle_after_stuck
            }

            // ── ⑤ 我们这边坏了 / 有人冒名 ──
            //
            // ⚠️ 这两类都**不推游标**（`poll_into` 保证），所以它们会一直卡在
            //    同一批上。这是对的（宁可停也不放假的进来、也不丢信），
            //    但它们必须响 —— 静默卡死是这套系统里最坏的失败形态。
            Err(e) => {
                let key = match &e {
                    PollError::Internal { what, .. } => format!("internal:{what}"),
                    PollError::Impersonation { from, .. } => format!("impersonation:{from}"),
                    _ => format!("{e:?}"),
                };
                if self.last != LastState::Stuck(key.clone()) {
                    tracing::error!(
                        channel = %channel,
                        detail = %e,
                        "入站卡住了 —— 游标不推进，这一批会一直被重拉。要人看"
                    );
                    self.last = LastState::Stuck(key);
                }
                self.cfg.idle_after_stuck
            }
        }
    }
}

// ─────────────────────── 装配 ───────────────────────

/// 起一个入站循环，返回把手。
///
/// ## ⚠️ 调用方必须**持有**返回值
///
/// 跟 [`crate::mail_pump::PumpHandle`] 同一条账：`Drop` 只立旗子不 join。
/// `start(...);` 这样丢掉返回值 = 线程在下一轮醒来时自己退，
/// 而表面上什么都正常 —— 通道在、信在等、就是没人拉。
///
/// ## ⚠️ `db` 必须是**信要落进去的那个库**
///
/// 传另一个库不会报错：`poll_into` 会往那个库里写游标和消息，
/// 而泵从原来的库投递 —— 于是信永远躺在没人看的那一边。
///
/// ## ⚠️ `lock_path` 是必填的，不是 `Option`
///
/// 一个 token 只能有一个轮询者（#1231）。拿不到锁就 `Err`：**拒绝启动，带 pid
/// 说出来**，不是静默跳过。
///
/// 写成 `Option<PathBuf>` 的话，「没传」和「不想加锁」长得一模一样，
/// 而忘传的那个调用点会静默地变成「无锁运行」—— 正是 #1231 要关的缺口。
/// 必填参数把这种祸变成编译错误（跟 `PostOrigin` 必填 / `expects_reply` 必填同形）。
///
/// 锁文件该按 **token 归属的那个 profile** 分（`profiles/<agent>/ilink.lock`）：
/// 两个不同 agent 各绑各的微信，本来就该各跑一个轮询者。
pub fn start(
    db: Arc<Db>,
    adapter: Box<dyn MailAdapter + Send>,
    owner: OwnerSource,
    cfg: IngressConfig,
    lock_path: PathBuf,
) -> Result<IngressHandle, LockHeld> {
    // ⚠️ 锁在**任何副作用之前**拿 —— 包括 adapter 建连、线程起、日志刷。
    //    反过来的话，第二个实例会先把 adapter 建起来（微信 adapter 会连网），
    //    再发现拿不到锁，其间已经动过上游了。
    let lock = ExclusiveLock::acquire(&lock_path)?;

    // ⚠️ 起来之前先问一句 adapter 叫什么 —— channel 名会进游标表的分行键，
    //    装配层万一递错了一个 adapter，日志里至少能看到是哪个通道在跑。
    let channel = adapter.channel();
    if channel.is_legion() {
        // `legion.local` 是进程内投递（`post()`），不需要 adapter。
        // 真递进来一个的话，`poll_into` 的冒名闸门会把每一批都拒掉，
        // 而现象是「通道一直卡着」—— 在这里就说清楚。
        tracing::warn!(
            "入站被塞了一个 `legion` 通道的 adapter —— 内部投递不需要 adapter，它会一直被冒名闸门拦住"
        );
    }

    let stop = Arc::new(AtomicBool::new(false));
    // 附件的落盘根（#1336 阶段 D）。现算一次 —— 它跟别的数据根同一个来源
    // （`Roots::detect()`），测试里会被隔离到临时目录。
    let attachments_root = legion_core::paths::Roots::detect().attachments();
    let state = LoopState {
        adapter,
        db,
        owner,
        attachments_root,
        cfg,
        stop: Arc::clone(&stop),
        last: LastState::Fresh,
        backoff: BACKOFF_MIN,
    };
    Ok(IngressHandle::spawn(
        channel.as_str().to_string(),
        state,
        lock,
    ))
}

/// 入站循环的把手。
///
/// ⚠️ **`Drop` 不 join**（只立旗子），理由见模块文档。显式 [`Self::stop`]。
///
/// 同时它是**排他锁的持有人**（#1231）：锁跟着它活，`handle` 一被丢掉就是
/// 句柄关闭 ⇒ 内核释放锁 ⇒ 下一个实例能起来。生产路径里它是被 `Some(handle)`
/// 存进 `AppState.mail_ingress` 的那个值，所以「入站在跑」和「锁在我手上」
/// 是同一个事实，不会出现「进程还在但锁没了」。
pub struct IngressHandle {
    channel: String,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    /// 字段从不下划线 —— 它的价值全在 `Drop`（关句柄 = 放锁）。
    /// 写 `_lock` 会让下一个读代码的人以为它是个 unused 占位，然后好心删掉。
    #[allow(dead_code)]
    lock: ExclusiveLock,
}

impl IngressHandle {
    fn spawn(channel: String, mut st: LoopState, lock: ExclusiveLock) -> Self {
        let stop = Arc::clone(&st.stop);
        let thread_channel = channel.clone();
        let join = std::thread::Builder::new()
            .name(format!("legion-mail-ingress-{channel}"))
            .spawn(move || {
                while !st.stopped() {
                    let nap = st.tick();
                    if st.stopped() {
                        break;
                    }
                    st.sleep(nap);
                }
                tracing::info!(channel = %thread_channel, "入站循环退出");
            })
            .expect("起不了 legion-mail-ingress 线程");

        Self {
            channel,
            stop,
            join: Some(join),
            lock,
        }
    }

    /// 它服务的通道名（`weixin` 之类）。
    pub fn channel(&self) -> &str {
        &self.channel
    }

    /// 立旗子，**立刻返回**。
    ///
    /// 最坏情况线程还卡在一个 `poll()` 里（iLink 实测 18.2 秒、内层超时 45 秒），
    /// 它醒来才会退。这期间它不会拉新的一轮。
    ///
    /// 幂等。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// 等线程**真的**退出。
    ///
    /// 停在 `poll()` 里时要等到那一轮结束 —— 这就是为什么 [`Self::stop`]
    /// 不替你 join。生产路径（关应用）只调 `stop`；测试要确定性才调这个。
    ///
    /// 线程已经自己退过（或从没起过）⇒ 立刻返回。
    pub fn join(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.join.take() {
            // ⚠️ join 失败（线程 panic）不该炸调用方 —— 能走到这儿说明已经在收尾了
            let _ = h.join();
        }
    }

    /// 停了没有（立了旗子就算停，哪怕线程还在收尾）。
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

impl Drop for IngressHandle {
    fn drop(&mut self) {
        // 只立旗子，**不 join** —— join 会把一个 `poll()` 周期（最长 45 秒）
        // 变成 Drop 的隐藏耗时，而 `Drop` 出现在哪里是人控制不了的。
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_mail::adapter::FakeAdapter;
    use legion_mail::address::Channel;
    use legion_mail::schema::migrate;

    fn empty_db() -> Arc<Db> {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        Arc::new(db)
    }

    /// 一个**每个用例都不重样**的锁文件路径。
    ///
    /// ## 为什么不能写死一个名字
    ///
    /// `cargo test` 默认多线程跑。写死 `temp/ingress.lock` 的话，两个用例会
    /// 争同一把锁 —— 先拿到的那个人绿，后一个拿到 `LockHeld` 并在
    /// `.expect()` 上炸。**而 “后一个用例炸了” 看起来像代码坏了。**
    ///
    /// `process::id()` 分不开同一进程里的用例（那正是重点），所以还得加一个
    /// 进程内递增号；纳秒只是买一层双保险（防止两份测试二进制同时跑）。
    fn unique_lock_path() -> PathBuf {
        use std::sync::atomic::AtomicU64;
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "legion-ides-ingress-test-{}-{}-{}.lock",
            std::process::id(),
            n,
            nanos
        ))
    }

    /// 测试里的 `start` —— 锁路径自动唯一，拿到锁是必然的。
    ///
    /// ⚠️ 调用点里不写 `.expect("不该撞锁")` 是因为它会把「锁坏了」报成
    ///    「测试夹具坏了」。这里直接 pan，错误信息自带路径。
    fn start_for_test(
        db: Arc<Db>,
        adapter: Box<dyn MailAdapter + Send>,
        owner: OwnerSource,
        cfg: IngressConfig,
    ) -> IngressHandle {
        let p = unique_lock_path();
        match start(db, adapter, owner, cfg, p.clone()) {
            Ok(h) => h,
            Err(e) => panic!("测试里拉不到自己的锁（{}）：{e}", p.display()),
        }
    }

    fn owner() -> OwnerSource {
        Arc::new(|| {
            Address::parse("leevirs@legion.local").map_err(|e| format!("总管地址拼不出来：{e}"))
        })
    }

    fn fast_cfg() -> IngressConfig {
        IngressConfig {
            idle_after_success: Duration::from_millis(10),
            idle_after_not_ready: Duration::from_millis(10),
            backoff_min: Duration::from_millis(5),
            backoff_max: Duration::from_millis(20),
            idle_after_stuck: Duration::from_millis(10),
        }
    }

    fn wait_until(f: impl Fn() -> bool, timeout: Duration) -> bool {
        let t0 = std::time::Instant::now();
        while t0.elapsed() < timeout {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        f()
    }

    fn msg(id: &str) -> legion_mail::adapter::InboundItem {
        legion_mail::adapter::InboundItem::new(
            id,
            Address::parse("someone@weixin.local").unwrap(),
            "你好",
        )
    }

    fn mail_count(db: &Db) -> i64 {
        db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
            .unwrap()
    }

    fn recipient_of_first(db: &Db) -> String {
        db.with(|c| {
            Ok(
                c.query_row("SELECT addr FROM mail_recipient LIMIT 1", [], |r| {
                    r.get::<_, String>(0)
                })?,
            )
        })
        .unwrap()
    }

    /// ⭐ 生产路径：锁被占着时 `start` **返回 `Err`** —— 不 panic、不静默无锁启动。
    ///
    /// ## 为什么这条必须要（`mail_lock_process` 那两条测不到它）
    ///
    /// 那边测的是 `ExclusiveLock` **本身**：第二份拿不到、错误里带 pid。
    /// 而生产上真正被调用的是 `start`，它有两件事会绕过那把锁：
    ///
    /// | 走偏的样子 | 长什么样 |
    /// |---|---|
    /// | 吞掉 `Err`，照常起线程 | 编译过、日志里一句「微信起来了」，**两个轮询者** |
    /// | `.expect()` / `panic!` | 进程崩，用户看不到「是谁占着」那句话 |
    ///
    /// 这两种都让本单的目标（拒绝启动**并说出来**）落空，而锁自己的测试全绿。
    ///
    /// 顺带守住次序：锁在任何副作用**之前**拿 —— 被拒时库里一条信都不该多。
    #[test]
    fn start_在锁被占着时返回_err_并说出是谁占着() {
        let db = empty_db();
        let p = unique_lock_path();
        // 自己先占住这把锁。同进程第二个**写**句柄也拿不到（见模块头那张表），
        // 所以这足以造出「被别人占着」的现场，不用起子进程。
        let _held = ExclusiveLock::acquire(&p).expect("第一次拿锁不该失败");

        let a = FakeAdapter::new().with_channel(Channel::Local(Channel::WEIXIN.to_string()));
        let held = match start(Arc::clone(&db), Box::new(a), owner(), fast_cfg(), p.clone()) {
            Ok(_) => panic!("锁被占着，`start` 却成功返回了 ⇒ 会有两个轮询者一起 poll"),
            Err(e) => e,
        };

        // 判据 1 的后半句：**说出来（带 pid）**。只断言「被拒」不够 ——
        // 那跟「路径写错了」长得一模一样。
        assert_eq!(
            held.pid,
            Some(std::process::id()),
            "错误里应当带上占着锁的那个进程 id"
        );
        let said = held.to_string();
        assert!(
            said.contains("pid=") && said.contains(&p.display().to_string()),
            "这句话是给用户看的，得能照着去关进程：{said}"
        );

        // 副作用次序：被拒之后**一条信都不该被拉进来**。
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(mail_count(&db), 0, "被判据拒掉之后不该有任何信落库");
    }

    /// 判据 1 的**前半句**：第二份被拒之后，第一份继续跑。
    ///
    /// ## 为什么单独立一条
    ///
    /// 上一条只验了「第二份被拒 + 带 pid」。判据原文是
    /// 「**第一份继续跑**，第二份拒绝启动并说出来」—— 前半句有它自己的
    /// 失效模式，而且全都是静默的：
    ///
    /// | 走偏的样子 | 长什么样 |
    /// |---|---|
    /// | 拿不到锁时连第一份一起停 | 报「另一个进程占着」，**其实自己就是那个进程** |
    /// | 被拒时顺手把锁放掉 | 第二份的失败替第一份解了锁，第三个实例就进来了 |
    /// | 被拒时先 poll 了一轮再判 | 同一批信被推两次 —— 正是本单要防的那件事 |
    #[test]
    fn 第二份被拒之后第一份继续拉信() {
        let db = empty_db();
        let p = unique_lock_path();

        // 第一份：真起。手上先有一封，证明它**确实在干活**（不是「起来了但空转」）。
        let first = start(
            Arc::clone(&db),
            Box::new(
                FakeAdapter::new()
                    .with_channel(Channel::Local(Channel::WEIXIN.to_string()))
                    .with_messages(vec![msg("first")]),
            ),
            owner(),
            fast_cfg(),
            p.clone(),
        )
        .expect("第一份该起来");
        assert!(
            wait_until(|| mail_count(&db) == 1, Duration::from_secs(5)),
            "第一份第一轮就该把那封信拉进库"
        );

        // 第二份：同一条 `lock_path`（生产上就是同一个 token ⇒ 同一个 profile 目录）。
        let held = match start(
            Arc::clone(&db),
            Box::new(FakeAdapter::new().with_channel(Channel::Local(Channel::WEIXIN.to_string()))),
            owner(),
            fast_cfg(),
            p.clone(),
        ) {
            Ok(_) => panic!("第二份拿到了锁 ⇒ 一个 token 会有两个轮询者"),
            Err(e) => e,
        };
        assert_eq!(held.pid, Some(std::process::id()), "被拒时该说出是谁占着");

        // 前半句的三个可观测事实，缺一条这句话就是空的。
        assert!(!first.is_stopped(), "第二份的失败把第一份带停了");
        assert!(
            ExclusiveLock::acquire(&p).is_err(),
            "第二份失败顺手把第一份的锁放掉了 ⇒ 第三个实例就进来了"
        );
        assert_eq!(
            mail_count(&db),
            1,
            "第二份在被拒之前 poll 了一轮 ⇒ 同一封信被推了两次"
        );
    }

    /// 主路径：一轮就把信拉进库，并且**投给 owner 说的那个人**。
    #[test]
    fn one_tick_lands_the_mail_for_the_owner() {
        let db = empty_db();
        let a = FakeAdapter::new()
            .with_channel(Channel::Local(Channel::WEIXIN.to_string()))
            .with_messages(vec![msg("m1")]);

        let mut h = start_for_test(Arc::clone(&db), Box::new(a), owner(), fast_cfg());

        assert!(
            wait_until(|| mail_count(&db) == 1, Duration::from_secs(3)),
            "一轮都没落库"
        );
        h.join();

        assert_eq!(mail_count(&db), 1);
        // ⚠️ 这条是「owner 真的被用上了」：只断言条数的话，
        //    一个写死收件人的实现也能过。
        assert_eq!(recipient_of_first(&db), "leevirs@legion.local");
    }

    /// 没有总管 ⇒ **一条都不拉**（游标不动、库不动）。
    ///
    /// 反过来说：这条红了意味着有人在「没有收件人」时也去打了上游。
    #[test]
    fn no_owner_means_no_poll_at_all() {
        let db = empty_db();
        let a = FakeAdapter::new()
            .with_channel(Channel::Local(Channel::WEIXIN.to_string()))
            .with_messages(vec![msg("m1")]);
        let no_owner: OwnerSource = Arc::new(|| Err("楼里没有总管".to_string()));

        let mut h = start_for_test(Arc::clone(&db), Box::new(a), no_owner, fast_cfg());
        std::thread::sleep(Duration::from_millis(120));
        h.join();

        assert_eq!(mail_count(&db), 0, "没有收件人却落库了");
        // ⚠️ 断「游标还是 NULL」而不是「表里没这行」：`record_attempt`
        //    也会建行（它写 last_poll_at），所以行在不在不是判据，
        //    **cursor 有没有被推进**才是。
        let advanced: i64 = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM mail_adapter_state WHERE channel = ?1 AND cursor IS NOT NULL",
                    ["weixin"],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(advanced, 0, "没有收件人却推进了游标");
    }

    /// 未就绪 ⇒ 不落库、不推游标，而且**线程活着**（不是退出）。
    #[test]
    fn not_ready_does_not_land_anything() {
        let db = empty_db();
        let a = FakeAdapter::new()
            .with_channel(Channel::Local(Channel::WEIXIN.to_string()))
            .not_ready(legion_mail::adapter::Need::Login)
            .with_messages(vec![msg("m1")]);

        let mut h = start_for_test(Arc::clone(&db), Box::new(a), owner(), fast_cfg());
        std::thread::sleep(Duration::from_millis(120));
        assert!(!h.is_stopped());
        h.join();

        assert_eq!(mail_count(&db), 0);
    }

    /// ⚠️ 一条通道**卡住之后线程不能死** —— 死了就是「之后谁都不再拉」，
    /// 而表面上一切正常（最坏的那类失败）。
    ///
    /// 判据：先让它报一次不可重试的错，**再让它好**，信必须进来。
    #[test]
    fn a_stuck_round_does_not_kill_the_loop() {
        let db = empty_db();
        // 第一次 poll 报 Fatal，之后就正常 —— FakeAdapter 的 fail_next_poll 只报一次
        let a = FakeAdapter::new()
            .with_channel(Channel::Local(Channel::WEIXIN.to_string()))
            .fail_next_poll(legion_mail::adapter::AdapterError::Fatal {
                detail: "上游拒收".to_string(),
            })
            .with_messages(vec![msg("m1")]);

        let mut h = start_for_test(Arc::clone(&db), Box::new(a), owner(), fast_cfg());

        assert!(
            wait_until(|| mail_count(&db) == 1, Duration::from_secs(3)),
            "卡了一轮之后线程死了，信再也没进来"
        );
        h.join();
    }

    /// 停要快：`stop()` 不许等到下一轮 poll 结束。
    #[test]
    fn stop_returns_immediately() {
        let db = empty_db();
        let a = FakeAdapter::new().with_channel(Channel::Local(Channel::WEIXIN.to_string()));
        let mut h = start_for_test(
            db,
            Box::new(a),
            owner(),
            // 节拍拉到 5 秒 —— 如果 stop 是 join 的，这里会等 5 秒
            IngressConfig {
                idle_after_success: Duration::from_secs(5),
                ..fast_cfg()
            },
        );
        std::thread::sleep(Duration::from_millis(60));

        let t0 = std::time::Instant::now();
        h.stop();
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "stop 卡了 {:?}",
            t0.elapsed()
        );
        assert!(h.is_stopped());
        // 幂等
        h.stop();
    }

    /// 丢句柄 ⇒ 循环自己退。
    ///
    /// 这条测的不是循环，是**调用方容易犯的那个错**：`start(...);` 丢掉返回值。
    ///
    /// ⚠️ 这里必须用「能数调用次数」的 adapter，不能用 FakeAdapter：
    ///    FakeAdapter 被 move 进线程之后外面就拿不到了，而这条要断的
    ///    正是「它还在不在被叫」—— 数不到就只能靠「库里有信没信」间接猜，
    ///    而那句断言会跟「线程恰好在 Drop 前跑完了一轮」混在一起，变成 flaky。
    #[test]
    fn dropping_the_handle_stops_the_loop() {
        let db = empty_db();
        let polls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let a = CountingAdapter {
            polls: Arc::clone(&polls),
        };

        let h = start_for_test(Arc::clone(&db), Box::new(a), owner(), fast_cfg());
        drop(h);

        // 给它足够时间「如果还在跑就会多跑几轮」。
        // ⚠️ 先记一下 Drop 那一刻的次数，再等 —— 线程可能正在一轮中间。
        let at_drop = polls.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(300));
        let after = polls.load(Ordering::SeqCst);

        assert!(
            after <= at_drop + 1,
            "句柄丢了循环还在转：Drop 时 {at_drop} 轮，300ms 后 {after} 轮"
        );
    }

    /// ⚠️ **真正的判据在这**：`poll()` 正卡在 HTTP 里时，`stop()` 也不能
    /// 卡住调用方。
    ///
    /// iLink 的长轮询实测 18.2 秒、SDK 内层超时 45 秒。关闭应用时 join 一个
    /// 卡在里面的线程 = 用户看着窗口没反应。所以 `stop()` 只立旗子。
    ///
    /// 这里用 800 ms 代替 18 秒（测试不能真慢），判据相同：
    /// `stop()` 的耗时要远小于一次 `poll()`。
    #[test]
    fn stop_does_not_wait_for_a_blocking_poll() {
        let db = empty_db();
        let a = SlowAdapter {
            poll_takes: Duration::from_millis(800),
        };
        let mut h = start_for_test(db, Box::new(a), owner(), fast_cfg());
        // 等它进到 poll 里面去
        std::thread::sleep(Duration::from_millis(150));

        let t0 = std::time::Instant::now();
        h.stop();
        let took = t0.elapsed();
        assert!(
            took < Duration::from_millis(300),
            "stop 等了一次 poll：{took:?}"
        );

        // 要等线程真退出（收尾用）就显式 join —— 那是另一个动作
        h.join();
    }

    /// `poll()` 里阻塞一会儿。用来把「卡在 HTTP 里」这个现场搬进测试。
    struct SlowAdapter {
        poll_takes: Duration,
    }

    impl MailAdapter for SlowAdapter {
        fn channel(&self) -> Channel {
            Channel::Local(Channel::WEIXIN.to_string())
        }
        fn status(&mut self) -> legion_mail::adapter::AdapterStatus {
            legion_mail::adapter::AdapterStatus::ready("slow")
        }
        fn poll(
            &mut self,
            _cursor: &legion_mail::adapter::Cursor,
        ) -> Result<legion_mail::adapter::PollBatch, legion_mail::adapter::AdapterError> {
            std::thread::sleep(self.poll_takes);
            Ok(legion_mail::adapter::PollBatch {
                items: Vec::new(),
                next_cursor: legion_mail::adapter::Cursor::new("0"),
            })
        }
        fn send(
            &mut self,
            _item: &legion_mail::adapter::OutboundItem,
        ) -> Result<legion_mail::adapter::SendReceipt, legion_mail::adapter::AdapterError> {
            unreachable!("入站循环不发送")
        }
    }

    /// 只数自己被打了几次。消息恒为空 —— 这条测试不看信，只看「还有没有人叫我」。
    struct CountingAdapter {
        polls: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl MailAdapter for CountingAdapter {
        fn channel(&self) -> Channel {
            Channel::Local(Channel::WEIXIN.to_string())
        }
        fn status(&mut self) -> legion_mail::adapter::AdapterStatus {
            legion_mail::adapter::AdapterStatus::ready("counting")
        }
        fn poll(
            &mut self,
            _cursor: &legion_mail::adapter::Cursor,
        ) -> Result<legion_mail::adapter::PollBatch, legion_mail::adapter::AdapterError> {
            self.polls.fetch_add(1, Ordering::SeqCst);
            Ok(legion_mail::adapter::PollBatch {
                items: Vec::new(),
                next_cursor: legion_mail::adapter::Cursor::new("0"),
            })
        }
        fn send(
            &mut self,
            _item: &legion_mail::adapter::OutboundItem,
        ) -> Result<legion_mail::adapter::SendReceipt, legion_mail::adapter::AdapterError> {
            unreachable!("入站循环不发送")
        }
    }
}
