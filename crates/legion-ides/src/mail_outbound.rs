//! **出站** —— 把库里「要发到外部世界」的信交出去。
//!
//! 跟 [`crate::mail_ingress`] 是一对：
//!
//! ```text
//! 入站：上游 → poll_into → 库        （外部世界的信落进来）
//! 出站：库 → adapter.send → 上游      （我们的信发出去）   ← 本模块
//! 泵  ：库 → submit → agent          （只投 @legion.local）
//! ```
//!
//! # 为什么不并进泵（`mail_pump`）
//!
//! 泵的三个判断 —— **忙不忙 / 冷却 / 打包给谁** —— 全是给 agent 的语义。
//! 一个微信地址没有「忙」，也不该等 agent 的 8 秒冷却。把它塞进泵的循环里，
//! 要么给 `Deliverer` 加一组方法再到处 `if`，要么就要接受「外发跟着 agent 的
//! 节奏走」这个错语义。
//!
//! 所以这里是一条**自己的循环**。它跟泵唯一的交汇点是 `mail_recipient` 表，
//! 而分工由 [`who_has_outbound`] 和 [`who_has_mail`] 这一对互补谓词保证全序 ——
//! 一封信只可能被一边捡走。
//!
//! # 记账复用 `deliver::`，不自己写一套
//!
//! `pack` / `mark_delivered_at` / `mark_failed_at` / `RetryPolicy` 全部照用。
//! 自己再写一套 `UPDATE mail_recipient SET state=...` 的话，两条路各有一份
//! 状态机，「这封信到底投没投」就有了两个答案。
//!
//! # ⚠️ 一条一包，不是一包多条
//!
//! `pack(db, addr, at, 1)` —— 每轮只取一封。理由：**部分失败时账算得清**。
//! 一个包三条、前两条发出去、第三条上游拒收，那整包该标 delivered 还是 failed？
//! 标 delivered 会让第三条静默丢；标 failed 会让前两条重发（adapter 的 `sent`
//! 只在同进程有效，重启就重发一遍）。一条一包没有这个两难。
//!
//! 代价是每封信多一次 SELECT。以今天的量（人跟 agent 聊天）不值一提。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use legion_core::db::Db;
use legion_mail::adapter::{AdapterError, MailAdapter, OutboundAttachment, OutboundItem};
use legion_mail::deliver::{
    mark_delivered_at, mark_failed_at, pack, who_has_outbound, RetryPolicy,
};
use legion_mail::id::{epoch_now, rfc3339};
use legion_mail::outbound_attachments::{guard_outbound_path, OutboundRoots, PathVerdict};
use legion_mail::post::BodyStorage;
use legion_mail::read::read_message;
use legion_mail::Address;

/// 库里没东西发时睡多久。
///
/// 跟泵的 `TICK_SECS`（2 秒）同一个量级：这就是「人跟 agent 聊天」的节奏。
pub const IDLE_WHEN_EMPTY: Duration = Duration::from_secs(2);

/// 出过错之后睡多久。
///
/// 比空转长一点，但**不能长到 60 秒**：一条坏掉的地址不该把别的地址一起拖慢。
/// 真正的长退避由 `mark_failed_at` 写进 `next_try_at`（那是**每条信**的），
/// 这个只是**这一轮**的呼吸。
pub const IDLE_AFTER_ERROR: Duration = Duration::from_secs(5);

/// 出站循环的参数。
#[derive(Debug, Clone)]
pub struct OutboundConfig {
    pub idle_when_empty: Duration,
    pub idle_after_error: Duration,
    /// 跟泵同一套曲线 —— 别人算出来的「几次放弃、退多久」不该有两个版本。
    pub retry: RetryPolicy,
    /// 出站附件路径守卫的两条免检根（#1336 §六⑨）。
    /// 装配层可用 `Roots::detect()` 精确设；默认给保守值（见 Default）。
    pub attachments_root: PathBuf,
    pub agent_home_root: PathBuf,
}

impl Default for OutboundConfig {
    fn default() -> Self {
        let roots = legion_core::paths::Roots::detect();
        Self {
            idle_when_empty: IDLE_WHEN_EMPTY,
            idle_after_error: IDLE_AFTER_ERROR,
            retry: RetryPolicy::default(),
            attachments_root: roots.attachments(),
            // 放宽到整个 output（`~/Documents/legion_home`）：宁可免检宽一点，
            // 也不能 fail-open 把 agent 自己的合法文件全拒掉。
            agent_home_root: roots.output().to_path_buf(),
        }
    }
}

/// 一轮 tick 干了什么。**给日志和测试用。**
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OutboundTick {
    /// 真发出去的条数
    pub sent: usize,
    /// 发失败、记了一笔退避的条数
    pub failed: usize,
    /// 因为 adapter 未就绪而**没发也没记账**的条数
    ///
    /// ⚠️ 它跟 `failed` 必须分开：`failed` 会推进 `attempts` 和 `next_try_at`
    /// （最终转 `failed` 终态），而「token 还没登录」期间的信**不该被烧掉**——
    /// 登录好了就该照常发出去。
    pub held: usize,
}

struct LoopState {
    adapter: Box<dyn MailAdapter + Send>,
    db: Arc<Db>,
    cfg: OutboundConfig,
    stop: Arc<AtomicBool>,
    /// 出站附件路径守卫的免检根（#1336 §六⑨）。
    outbound_roots: OutboundRoots,
}

impl LoopState {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// 这个地址归不归**我这条**通道发（#1229 多通道）。
    ///
    /// 判据：`legion_mail::outbound::channel_of_address`（域名路由 → 后缀推断，
    /// 跟出站闸 2 同一个）== 本 adapter 的通道名。
    ///
    /// ⚠️ 不比较时两条循环会各自把同一封抢着发一遍 —— 两边日志都是绿的。
    fn owns(&self, addr: &Address) -> bool {
        legion_mail::outbound::channel_of_address(addr) == self.adapter.channel().as_str()
    }

    /// 睡一会儿，但按 100 ms 切片醒来检查旗子。
    fn sleep(&self, d: Duration) {
        let deadline = std::time::Instant::now() + d;
        while std::time::Instant::now() < deadline {
            if self.stopped() {
                return;
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
    }

    fn tick(&mut self) -> (Duration, OutboundTick) {
        let at = rfc3339(epoch_now());
        let mut report = OutboundTick::default();

        let addrs = match who_has_outbound(&self.db, &at) {
            Ok(v) => v,
            Err(e) => {
                // ⚠️ 这一句是**唯一**能让「查库失败」被看见的地方。
                //    静默返回空列表的话，症状是「出站永远空转，日志全绿」。
                tracing::warn!(detail = %e, "出站：列不出待发地址，这一轮空转");
                return (self.cfg.idle_after_error, report);
            }
        };

        // ⚠️ 多通道并存（#1229）：`who_has_outbound` 给的是**所有**外通道地址。
        //    不过滤的话，两条循环（weixin + 一条 MCP 通道）会各自把同一封信都发一遍。
        //    判据跟闸 2 是同一个（`channel_of_address`），不是后缀推断。
        let mine: Vec<Address> = addrs.into_iter().filter(|a| self.owns(a)).collect();

        for addr in &mine {
            if self.stopped() {
                break;
            }
            self.drain(addr, &at, &mut report);
        }

        (self.cfg.idle_when_empty, report)
    }

    /// 把**一个**收件人名下的待发信排空。
    ///
    /// 三条出口：包空了 / 停了 / 发失败（记完退避就 break —— 退避期间再试
    /// 只会连打上游）。
    fn drain(&mut self, addr: &Address, at: &str, report: &mut OutboundTick) {
        loop {
            if self.stopped() {
                return;
            }

            let p = match pack(&self.db, addr, at, 1) {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!(to = %addr, detail = %e, "出站：打包失败");
                    return;
                }
            };
            if p.is_empty() {
                return;
            }

            let pending = &p.items[0];
            let now = epoch_now();

            match self.send_one(&pending.message_id, addr) {
                Ok(()) => match mark_delivered_at(&self.db, &p, now) {
                    Ok(_) => {
                        report.sent += 1;
                        tracing::info!(
                            to = %addr,
                            message_id = %pending.message_id,
                            "出站已发"
                        );
                    }
                    Err(e) => {
                        // 已经发出去了，但账没记上 —— 下次会重发。
                        // 这条必须响：它是「用户会收到两遍」的唯一线索。
                        tracing::warn!(
                            to = %addr,
                            message_id = %pending.message_id,
                            detail = %e,
                            "出站发出去了但没记上账 —— 下次可能重发"
                        );
                        return;
                    }
                },

                Err(SendFailure::NotReady(why)) => {
                    // 不记账：信留在 queued，登录好了照发。
                    report.held += 1;
                    tracing::info!(
                        to = %addr,
                        detail = %why,
                        "出站：adapter 未就绪，信先压着（不记失败）"
                    );
                    return;
                }

                Err(SendFailure::Rejected(why)) => {
                    match mark_failed_at(&self.db, &p, now, &why, &self.cfg.retry) {
                        Ok(_) => report.failed += 1,
                        Err(e) => tracing::warn!(
                            to = %addr,
                            detail = %e,
                            "出站失败，而且退避没记上 —— 下一轮会立刻重试"
                        ),
                    }
                    tracing::warn!(to = %addr, detail = %why, "出站失败，已记一笔退避");
                    return;
                }
            }
        }
    }

    /// 发**一条**。
    ///
    /// 正文要现读：`PendingItem` 故意不带正文（它给泵用的，泵不该知道信里写了什么）。
    fn send_one(&mut self, message_id: &str, to: &Address) -> Result<(), SendFailure> {
        let msg = read_message(&self.db, message_id, to)
            .map_err(|e| SendFailure::Rejected(format!("读不到这封信（{message_id}）：{e}")))?
            .ok_or_else(|| SendFailure::Rejected(format!("信 {message_id} 已经不在库里了")))?;

        // ⚠️ 阶段 E（#1336）：把库里的附件行转成出站附件。
        //    这一步同时是**路径安全门**（§六⑨）—— 出站附件是把字节交给外部人，
        //    判据不能跟本地 read 共用。canonicalize → 免检根（先）→ R1..R6。
        //
        //    只有 `blob` 有真字节可发。`unavailable`（没拿到）/ `ref`（源头在别处）/
        //    `gone`（按保留期烧了）**不许静默当成「没附件」** —— 那会让发件人
        //    以为图发了、收件人只看到正文，而库里记成「已发」（§五.4 同一个病）。
        //    这里直接拒，说清哪一条没字节。
        let mut outbound_atts: Vec<OutboundAttachment> = Vec::new();
        for att in &msg.attachments {
            match att.storage.as_str() {
                "blob" => {
                    let rel = att.blob_path.as_deref().ok_or_else(|| {
                        SendFailure::Rejected(format!(
                            "信 {message_id} 的附件 {} 标着 blob 却没有 blob_path —— 库不一致",
                            att.id
                        ))
                    })?;
                    let abs = self.cfg.attachments_root.join(rel);
                    match guard_outbound_path(
                        &abs,
                        &self.outbound_roots,
                        att.size_bytes.max(0) as u64,
                    ) {
                        PathVerdict::Allowed { canonical } => {
                            outbound_atts.push(OutboundAttachment {
                                path: canonical.to_string_lossy().into_owned(),
                                filename: att.filename.clone(),
                                mime: (!att.mime.is_empty()).then(|| att.mime.clone()),
                            });
                        }
                        PathVerdict::Rejected { rule, hint } => {
                            return Err(SendFailure::Rejected(format!(
                                "信 {message_id} 的附件 {} 被路径安全规则 {rule} 拒：{hint}",
                                att.id
                            )));
                        }
                        PathVerdict::Missing { hint } => {
                            return Err(SendFailure::Rejected(format!(
                                "信 {message_id} 的附件 {} 发不出去（路径问题，不是授权问题）：{hint}",
                                att.id
                            )));
                        }
                    }
                }
                other => {
                    return Err(SendFailure::Rejected(format!(
                        "信 {message_id} 的附件 {} 状态是 `{other}`（没有本地字节）—— \
                         不静默当纯文本发，先解决这个附件",
                        att.id
                    )));
                }
            }
        }

        // ⚠️ 正文三态必须分开判。混成 `body_text.unwrap_or_default()` 的话，
        //    `Ref`（正文在源头）和 `Gone`（按保留期烧了）都会变成「发一条空消息」——
        //    用户那边收到一个空的，而我们这边记成「已发」。
        let text = match msg.body_storage {
            BodyStorage::Inline => msg
                .body_text
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| msg.body_html.clone())
                .ok_or_else(|| {
                    SendFailure::Rejected(format!("信 {message_id} 有正文槽但是空的"))
                })?,
            BodyStorage::Ref => {
                return Err(SendFailure::Rejected(format!(
                    "信 {message_id} 的正文不在库里（ref={:?}）—— 外通道发送需要正文在内",
                    msg.body_ref
                )))
            }
            BodyStorage::Gone => {
                return Err(SendFailure::Rejected(format!(
                    "信 {message_id} 的正文已按保留期烧掉 —— 发不出去了"
                )))
            }
        };

        let item = OutboundItem {
            message_id: msg.id.clone(),
            to: to.clone(),
            subject: msg.subject.clone(),
            text,
            // 微信不需要「在回哪一条」，但结构上留着 —— 别的通道要用。
            reply_to_ext: None,
            // 出站附件（#1336 阶段 E）—— 上面已过路径守卫，交给 adapter 真发。
            attachments: outbound_atts,
        };

        match self.adapter.send(&item) {
            Ok(_receipt) => Ok(()),
            // ⚠️ `NotReady` 与 `Retryable` 的区分是刻意的：
            //    未就绪（没登录 / token 要重扫）是**人的动作没做**，
            //    重试不会好，而把信烧成 failed 更不对 —— 登录完就该发。
            Err(AdapterError::NotReady { need, .. }) => {
                Err(SendFailure::NotReady(format!("{need:?}")))
            }
            Err(e) => Err(SendFailure::Rejected(e.to_string())),
        }
    }
}

/// 一条发不出去的理由 —— 分两档，因为**记账方式不同**。
enum SendFailure {
    /// 人的动作没做（没登录 / 要重扫）。**不记账**，信留在 `queued`。
    NotReady(String),
    /// 这封真的发不出去（上游拒收 / 正文没了 / 地址不对）。记账并退避。
    Rejected(String),
}

/// 出站循环的把手。`Drop` 只立旗子不 join（跟 `IngressHandle` / `PumpHandle` 同一条账）。
pub struct OutboundHandle {
    channel: String,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl OutboundHandle {
    /// 标记：`start(...)` 的返回值必须被持有。
    ///
    /// 丢掉的后果跟入站一样 —— 线程在下一轮醒来时看到旗子立着就退了，
    /// 而表面上「通道在、信在等、就是没人发」。
    pub fn channel(&self) -> &str {
        &self.channel
    }

    /// 立旗子，立刻返回。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// 等线程真退出（测试要确定性时才用）。
    pub fn join(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

impl Drop for OutboundHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// 起一条出站循环。
///
/// ## ⚠️ `db` 必须是**信要发出去的那个库**
///
/// 传另一个库不会报错：查出来永远是空的，而信原封不动躺在原来那个库的
/// `queued` 里 —— 没有一行日志说哪里不对。
///
/// ## ⚠️ adapter 必须是**跟入站共享状态的那个**（`WeixinAdapter::share_state`）
///
/// 两个各造一个 adapter 的后果：出站看不见入站攒的 `context_token`（回复裸发），
/// 幂等记录两边各一份（重投会真发第二遍）。
pub fn start(
    db: Arc<Db>,
    adapter: Box<dyn MailAdapter + Send>,
    cfg: OutboundConfig,
) -> OutboundHandle {
    let channel = adapter.channel();
    if channel.is_legion() {
        // `legion.local` 是进程内投递，它那一半归泵。真递进来一个的话，
        // 每一封都会被 adapter 自己拒（"不在 xxx.local 通道上"），
        // 于是每封信退避到 failed —— 在这里就说清楚。
        tracing::warn!(
            "出站被塞了一个 `legion` 通道的 adapter —— 内部投递归泵，这个循环会把它全记成失败"
        );
    }

    let outbound_roots = OutboundRoots {
        attachments: cfg.attachments_root.clone(),
        agent_home: cfg.agent_home_root.clone(),
    };
    let stop = Arc::new(AtomicBool::new(false));
    let state = LoopState {
        adapter,
        db,
        cfg,
        stop: Arc::clone(&stop),
        outbound_roots,
    };

    let thread_channel = channel.as_str().to_string();
    let name = format!("legion-mail-outbound-{thread_channel}");
    let mut st = state;
    let join = std::thread::Builder::new()
        .name(name)
        .spawn(move || {
            while !st.stopped() {
                let (nap, report) = st.tick();
                if report.sent > 0 || report.failed > 0 || report.held > 0 {
                    tracing::debug!(
                        sent = report.sent,
                        failed = report.failed,
                        held = report.held,
                        "出站一轮"
                    );
                }
                if st.stopped() {
                    break;
                }
                st.sleep(nap);
            }
            tracing::info!(channel = %thread_channel, "出站循环退出");
        })
        .expect("起不了 legion-mail-outbound 线程");

    OutboundHandle {
        channel: channel.as_str().to_string(),
        stop,
        join: Some(join),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_mail::adapter::FakeAdapter;
    use legion_mail::post::{
        post, AttachStorage, Direction, NewAttachment, NewMessage, NewRecipient, PostOrigin,
    };
    use legion_mail::schema;
    use std::sync::atomic::AtomicUsize;

    fn empty_db() -> Arc<Db> {
        let db = Db::open_in_memory().expect("内存库");
        schema::migrate(&db).expect("建表");
        Arc::new(db)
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

    fn fast_cfg() -> OutboundConfig {
        OutboundConfig {
            idle_when_empty: Duration::from_millis(20),
            idle_after_error: Duration::from_millis(20),
            retry: RetryPolicy::default(),
            ..OutboundConfig::default()
        }
    }

    /// 一条「归 weixin 通道」的假 adapter。
    ///
    /// ⚠️ #1229 起出站循环**按通道筛地址**（`owns`）—— `FakeAdapter::new()` 的默认
    ///    通道是 `fake`，拿它发 `x@weixin.local` 会被筛掉（以前能捡起来纯属没筛）。
    fn weixin_adapter() -> FakeAdapter {
        FakeAdapter::new().with_channel(legion_mail::Channel::Local("weixin".to_string()))
    }

    /// 落一封「给外部世界」的信，返回 message_id。
    ///
    /// ⚠️ `channel` 是 **`legion`** 而不是 `weixin`：这封信是楼里发出的，
    ///    它属于 `legion` 通道；只是**收件人**在 `weixin.local` 上。
    ///    通道跟地址域是两个字段，别地把它们往一起揉。
    fn seed_outbound(db: &Db, to: &str, text: &str) -> String {
        seed_outbound_with(db, to, text, Vec::new())
    }

    /// 同上，但带附件 —— 验「出站附件未接线时不许按纯文本发出去」用。
    fn seed_outbound_with(
        db: &Db,
        to: &str,
        text: &str,
        attachments: Vec<NewAttachment>,
    ) -> String {
        let to_addr = Address::parse(to).expect("合法地址");
        let from = Address::parse("xiaoyue@legion.local").expect("合法地址");
        let msg = NewMessage {
            channel: legion_mail::Channel::Local(legion_mail::Channel::LEGION.to_string()),
            direction: Direction::Out,
            from,
            from_name: None,
            reply_to: None,
            subject: "回信".to_string(),
            body_text: Some(text.to_string()),
            body_html: None,
            body_ref: None,
            body_storage: BodyStorage::Inline,
            external_id: None,
            external_key: None,
            in_reply_to: None,
            expects_reply: false,
            origin: PostOrigin::Fresh,
            refs: Vec::new(),
            headers: serde_json::json!({}),
            recipients: vec![NewRecipient::to(to_addr)],
            attachments,
        };
        post(db, msg).expect("落库").message_id
    }

    // FakeAdapter 的 send 默认成功；这里要一个能「拒收」的。
    struct RefusingAdapter {
        inner: FakeAdapter,
    }

    impl MailAdapter for RefusingAdapter {
        fn channel(&self) -> legion_mail::Channel {
            self.inner.channel()
        }
        fn status(&mut self) -> legion_mail::adapter::AdapterStatus {
            self.inner.status()
        }
        fn poll(
            &mut self,
            cursor: &legion_mail::Cursor,
        ) -> Result<legion_mail::adapter::PollBatch, AdapterError> {
            self.inner.poll(cursor)
        }
        fn send(
            &mut self,
            _item: &OutboundItem,
        ) -> Result<legion_mail::adapter::SendReceipt, AdapterError> {
            Err(AdapterError::Fatal {
                detail: "上游拒收（测试）".to_string(),
            })
        }
    }

    fn recipient_state(db: &Db, message_id: &str) -> (String, i64) {
        db.with(|c| {
            Ok(c.query_row(
                "SELECT state, attempts FROM mail_recipient WHERE message_id = ?1",
                [message_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )?)
        })
        .expect("查收件人行")
    }

    /// 一条外通道信 → 循环真的把它发出去并记成 delivered。
    ///
    /// 这是本模块存在的理由：在这之前，`x@weixin.local` 的信躺在 `queued`
    /// 里，泵不认（`who_has_mail` 只取 `@legion.local`），没有任何东西碰它。
    #[test]
    fn one_tick_sends_the_outbound_mail() {
        let db = empty_db();
        let id = seed_outbound(&db, "wxid_abc@weixin.local", "在的");

        let a = weixin_adapter();
        let mut h = start(Arc::clone(&db), Box::new(a), fast_cfg());

        // 等它发出去（最多 2 秒）
        let ok = wait_until(
            || recipient_state(&db, &id).0 == "delivered",
            Duration::from_secs(2),
        );
        h.stop();
        h.join();

        assert!(ok, "外通道的信应该被发出去并记成 delivered");
        assert_eq!(recipient_state(&db, &id).1, 1, "attempts = 1（一次成功）");
    }

    /// 上游拒收 ⇒ **记账并退避**，不是绕圈子重试。
    ///
    /// ⚠️ 这里只断言「进了退避」而不断言「变成 failed」：`max_attempts` 是给
    ///    退避曲线的，第一次失败就转终态会让「上游抖一下」变成永久丢信。
    ///    真正到顶转 `failed` 那条由 `legion-mail` 自己的`gives_up_at` 测试盯。
    #[test]
    fn a_refused_send_is_recorded_not_silently_retried() {
        let db = empty_db();
        let id = seed_outbound(&db, "wxid_abc@weixin.local", "在的");
        let a = RefusingAdapter {
            inner: weixin_adapter(),
        };
        let mut h = start(Arc::clone(&db), Box::new(a), fast_cfg());

        let ok = wait_until(|| recipient_state(&db, &id).1 >= 1, Duration::from_secs(2));
        h.stop();
        h.join();

        assert!(ok, "拒收要记一笔（attempts 要涨）");
        let (state, attempts) = recipient_state(&db, &id);
        assert_eq!(state, "queued", "第一次失败还在退避中，不是终态");
        assert_eq!(attempts, 1, "一次失败 = attempts 1");

        // 退避时刻要写下来 —— 只写 attempts 不写 next_try_at 等于「退避不存在」
        let next: Option<String> = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT next_try_at FROM mail_recipient WHERE message_id = ?1",
                    [&id],
                    |r| r.get(0),
                )?)
            })
            .expect("查退避时刻");
        assert!(next.is_some(), "next_try_at 必须写下来，不然下一轮立刻重试");
    }

    /// 外发查询**不碰** `@legion.local` —— 那是泵的地盘，两边不能重叠。
    ///
    /// 这条守的是「按通道分工是**全序**的」：重叠的后果是同一封信被两个循环
    /// 同时领走，一个 `mark_delivered`、一个 `mark_failed`，而库里最后是哪个
    /// 取决于谁后写 —— 没人能从状态里看出出过这件事。
    #[test]
    fn outbound_query_ignores_local_addresses() {
        let db = empty_db();
        seed_outbound(&db, "xiaoyue@legion.local", "给自己的");
        seed_outbound(&db, "wxid_abc@weixin.local", "给微信的");

        let at = rfc3339(epoch_now());
        let addrs = who_has_outbound(&db, &at).expect("查得出来");

        assert_eq!(addrs.len(), 1, "只该有一个外通道地址，得到 {addrs:?}");
        assert_eq!(addrs[0].domain(), "weixin.local");
    }

    /// 数「send 被调了几次」+ 捕获最后一次的 OutboundItem —— 验「附件真递到了 adapter」。
    struct CountingAdapter {
        inner: FakeAdapter,
        sends: Arc<AtomicUsize>,
        captured: Arc<std::sync::Mutex<Option<OutboundItem>>>,
    }

    impl CountingAdapter {
        fn new(channel: &str) -> Self {
            Self {
                inner: FakeAdapter::new()
                    .with_channel(legion_mail::Channel::Local(channel.to_string())),
                sends: Arc::new(AtomicUsize::new(0)),
                captured: Arc::new(std::sync::Mutex::new(None)),
            }
        }
    }

    impl MailAdapter for CountingAdapter {
        fn channel(&self) -> legion_mail::Channel {
            self.inner.channel()
        }
        fn status(&mut self) -> legion_mail::adapter::AdapterStatus {
            self.inner.status()
        }
        fn poll(
            &mut self,
            cursor: &legion_mail::Cursor,
        ) -> Result<legion_mail::adapter::PollBatch, AdapterError> {
            self.inner.poll(cursor)
        }
        fn send(
            &mut self,
            item: &OutboundItem,
        ) -> Result<legion_mail::adapter::SendReceipt, AdapterError> {
            self.sends.fetch_add(1, Ordering::SeqCst);
            *self.captured.lock().unwrap() = Some(item.clone());
            self.inner.send(item)
        }
    }

    /// 阶段 C 的旧用例（「带附件不许按纯文本发」）在 E 已作废：
    /// 现在带真附件的信该被 adapter 真发出去，且 OutboundItem.attachments 非空。
    ///
    /// 这是阶段 C 的临时闸：`OutboundItem.attachments` 字段有了，接线在阶段 E。
    /// 临时附件根：放真文件、把守卫的两条免检根指过去。
    fn fresh_roots(tag: &str) -> (std::path::PathBuf, OutboundConfig) {
        let base = std::env::temp_dir().join(format!(
            "lg-e-out-{tag}-{}-{}",
            std::process::id(),
            epoch_now()
        ));
        let att = base.join("attachments");
        std::fs::create_dir_all(&att).unwrap();
        let mut cfg = fast_cfg();
        cfg.attachments_root = att.clone();
        cfg.agent_home_root = base.join("workspace");
        (att, cfg)
    }

    /// 阶段 E：带**真附件**（盘上有字节、在免检根下）的信该被 adapter 真发出去，
    /// 且 `OutboundItem.attachments` 非空、path 是绝对路径、filename/mime 原样带过去。
    #[test]
    fn letter_with_real_attachment_is_sent_with_attachment_to_adapter() {
        let (att_root, cfg) = fresh_roots("real");
        let rel = "2026-12-20/legion-mail-test.png";
        let abs = att_root.join(rel);
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::write(&abs, b"\x89PNG\r\n\x1a\n").unwrap();
        let db = empty_db();
        let id = seed_outbound_with(
            &db,
            "wxid_abc@weixin.local",
            "在的",
            vec![NewAttachment {
                filename: Some("照片.png".to_string()),
                mime: Some("image/png".to_string()),
                storage: AttachStorage::Blob {
                    path: rel.to_string(),
                    size: 8,
                },
            }],
        );

        let a = CountingAdapter::new("weixin");
        let sends = Arc::clone(&a.sends);
        let captured = Arc::clone(&a.captured);
        let mut h = start(Arc::clone(&db), Box::new(a), cfg);

        let ok = wait_until(
            || recipient_state(&db, &id).1 >= 1 && sends.load(Ordering::SeqCst) >= 1,
            Duration::from_secs(2),
        );
        h.stop();
        h.join();

        assert!(ok, "带真附件的信该被 adapter 发出去（send 调用数要涨）");
        let (state, _) = recipient_state(&db, &id);
        assert_eq!(state, "delivered", "真发出去后状态该是 delivered");
        assert_eq!(sends.load(Ordering::SeqCst), 1, "只发一次");
        let item = captured
            .lock()
            .unwrap()
            .clone()
            .expect("adapter 该收到 OutboundItem");
        assert_eq!(
            item.attachments.len(),
            1,
            "附件该真递给 adapter，不是被剪掉"
        );
        let got = &item.attachments[0];
        assert_eq!(
            std::path::Path::new(&got.path).canonicalize().unwrap(),
            abs.canonicalize().unwrap(),
            "path 该指向真文件"
        );
        assert_eq!(got.filename.as_deref(), Some("照片.png"), "filename 原样带");
        assert_eq!(got.mime.as_deref(), Some("image/png"), "mime 原样带");
    }

    /// `unavailable`（引用了但没拿到字节）不许静默当成「没附件」按纯文本发 ——
    /// 那会让发件人以为图发了、收件人只看到正文，而库里记成「已发」（§五.4）。
    #[test]
    fn unavailable_attachment_is_rejected_not_sent_as_text_only() {
        let (_att, cfg) = fresh_roots("unavail");
        let db = empty_db();
        let id = seed_outbound_with(
            &db,
            "wxid_abc@weixin.local",
            "在的",
            vec![NewAttachment {
                filename: None,
                mime: None,
                storage: AttachStorage::Unavailable {
                    reason: "too_large(26214400)".to_string(),
                    upstream: Default::default(),
                },
            }],
        );
        let a = CountingAdapter::new("weixin");
        let sends = Arc::clone(&a.sends);
        let mut h = start(Arc::clone(&db), Box::new(a), cfg);
        let ok = wait_until(|| recipient_state(&db, &id).1 >= 1, Duration::from_secs(2));
        h.stop();
        h.join();
        assert!(ok, "没字节的附件该被记一笔，不是静静压着");
        assert_eq!(sends.load(Ordering::SeqCst), 0, "不许按纯文本发出去");
        let err: Option<String> = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT last_error FROM mail_recipient WHERE message_id = ?1",
                    [&id],
                    |r| r.get(0),
                )?)
            })
            .expect("查 last_error");
        let err = err.expect("last_error 要写下来");
        assert!(
            err.contains("unavailable") || err.contains("没有本地字节"),
            "说清卡在附件：{err}"
        );
    }

    /// ⭐ 多通道并存（#1229）：一条通道的循环**只碰自己的地址**。
    ///
    /// 以前只有 weixin 一条循环，`who_has_outbound` 把**所有**外通道地址都给它也没事。
    /// 加第二条（一条 MCP 通道）的那一刻，两条循环会各自把同一封信抢着发一遍 ——
    /// 两边日志都绿、收件人收两遍。所以这里把它钉死：
    ///  ① 不对路的循环一次 `send` 都不该发，信原封不动留 `queued`；
    ///  ② 对路的循环才把它发出去，而且只发一次。
    #[test]
    fn a_loop_only_touches_addresses_of_its_own_channel() {
        let db = empty_db();
        let tg = seed_outbound(&db, "12345@telegram.local", "给 telegram 的");

        let a = CountingAdapter::new("weixin");
        let sends = Arc::clone(&a.sends);
        let mut h = start(Arc::clone(&db), Box::new(a), fast_cfg());
        std::thread::sleep(Duration::from_millis(200)); // 让 tick 转几轮
        h.stop();
        h.join();

        assert_eq!(
            sends.load(Ordering::SeqCst),
            0,
            "weixin 循环不该去发 telegram 地址的信"
        );
        assert_eq!(
            recipient_state(&db, &tg).0,
            "queued",
            "不归它发的信要原封不动留在 queued"
        );

        // 换一条 telegram 的循环 ⇒ 这封才被发出去。
        let a = CountingAdapter::new("telegram");
        let sends = Arc::clone(&a.sends);
        let mut h = start(Arc::clone(&db), Box::new(a), fast_cfg());
        let ok = wait_until(
            || recipient_state(&db, &tg).0 == "delivered",
            Duration::from_secs(2),
        );
        h.stop();
        h.join();
        assert!(ok, "归它的信该被发出去");
        assert_eq!(sends.load(Ordering::SeqCst), 1, "只发一次");
    }
}
