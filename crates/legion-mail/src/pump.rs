//! **泵** —— 把「已经落到邮局里」的信，等 agent 空闲冷却后打包投给她。
//!
//! ## 它只做四件判断，而且每一件都必须能单独验
//!
//! ```text
//! ⓪ 到期的正文该烧了没   没配天数 ⇒ 连 SQL 都不发（见 `crate::retention`）
//! ① 忙不忙      忙 ⇒ 什么都不做，只记一笔「她刚才还在干活」
//! ② 冷却到没到   刚干完活 ⇒ 再等一会儿（别在她一停就噎一封新信）
//! ③ 有没有信     没信 ⇒ 连 submit 都不调
//! ```
//!
//! 三条都过了，才 `pack → submit → mark`。
//!
//! ## 为什么 [`Deliverer`] 是 trait
//!
//! **不是为了「能跑起来」，是为了「能测出来」。**
//!
//! 泵的核心判据是「agent 忙的时候信被压住」和「交失败要退避」——
//! 这两条如果只能靠真起一个 agent、真跑一轮 turn 才能验，
//! 那它们基本上永远不会被验（太慢、太贵、依赖网络）。
//!
//! 抽一个 `Deliverer` 之后，`FakeDeliverer` 一行 `is_busy → true` 就把第一条测完了。
//! 实现方（`legion-ides::IdesDeliverer`）只是把这三个方法接到 `AgentHost` 上，没有逻辑。
//!
//! ## ⚠️ 冷却状态是**内存态**，不在库里
//!
//! `last_busy_at` 只活在 [`Pump`] 这个结构里。legion 重启 ⇒ 冷却清零 ⇒
//! 第一轮 tick 会把积压的信立刻投出去。
//!
//! 这是**故意的**：重启之后 agent 本来就没在干活，没有「刚干完」这回事。
//! 把冷却时间落库反而会让重启后的第一封信无谓地等 8 秒。
//!
//! ## ⚠️ 这条泵**不负责**发现有哪些 agent
//!
//! 地址列表由调用方给（`legion-ides` 从 profile 目录推）。
//! 泵不知道 `.local` 之外的东西，也不知道谁是阿德 ——
//! 它只认「有人给我一串地址，我挨个问忙不忙」。

use std::collections::HashMap;

use legion_core::db::Db;

use crate::address::Address;
use crate::deliver::{
    mark_delivered_at, mark_failed_at, pack, who_has_mail, DeliverError, DeliveryPack, RetryPolicy,
    DEFAULT_PACK_LIMIT,
};
use crate::id::{epoch_now, rfc3339};
use crate::retention::{BurnReport, RetentionConfig, Sweeper};

/// 泵的参数。
#[derive(Debug, Clone)]
pub struct PumpConfig {
    /// 她刚干完活之后，至少等多少秒再投下一封。
    ///
    /// 8 秒是煊哥 2026-11-25 拍的，不是算出来的。真实约束是
    /// 「这台机器愿意给一个 agent 多久喘气时间」—— 调这个数就是在调那个。
    pub cooldown_secs: i64,
    /// 一次最多带几封（见 [`DEFAULT_PACK_LIMIT`]）
    pub pack_limit: usize,
    /// 交失败之后怎么重试：退避曲线 + 到第几次放弃。
    ///
    /// ⚠️ 它管的是**一封具体失败的信**，不是整轮 tick ——
    /// 同一个包里有的刚失败一次、有的已经失败二十次，各走各的曲线。
    pub retry: RetryPolicy,
    /// 保留期（到期焚正文）—— **缺省不焚**，见 [`crate::retention`]。
    pub retention: RetentionConfig,
}

impl Default for PumpConfig {
    fn default() -> Self {
        Self {
            cooldown_secs: 8,
            pack_limit: DEFAULT_PACK_LIMIT,
            retry: RetryPolicy::default(),
            retention: RetentionConfig::default(),
        }
    }
}

// ─────────────────────── 出口 ───────────────────────

/// 泵伸出手去碰宿主的那唯一两个动作。
///
/// 实现方**不写任何 if** —— 只做翻译（地址 → agent id、投递包 → 一段 prompt）。
pub trait Deliverer {
    /// 她现在忙吗。
    ///
    /// ⚠️ 实现方对「没有这个 agent」要返回 `false` 还是报错，是**实现方自己的判断**
    /// （`AgentHost::is_busy` 的既有语义是「没有 ⇒ 不忙」）。
    /// 泵拿到 `false` 会照常打包，然后 `submit` 报错 → 走退避。
    /// 这个兜底是刻意的：泵不该为了「这个人还在不在册」再加一道判断。
    fn is_busy(&self, who: &Address) -> bool;

    /// 把这一批交出去。**成功就代表她已经收到（turn 会被起起来）。**
    ///
    /// 返回 `Err(原因)` 表示没交成 —— 泵会把它记成一次失败并退避。
    fn submit(&self, who: &Address, pack: &DeliveryPack) -> Result<(), String>;
}

// ─────────────────────── 报告 ───────────────────────

#[derive(Debug, Clone)]
pub struct Delivered {
    pub who: Address,
    pub pack_id: String,
    pub count: usize,
}

#[derive(Debug, Clone)]
pub struct Failed {
    pub who: Address,
    pub pack_id: String,
    pub reason: String,
}

/// 一轮 tick 干了什么。**给日志和测试用，不是给调用方做判断用的。**
#[derive(Debug, Default, Clone)]
pub struct TickReport {
    pub delivered: Vec<Delivered>,
    pub failed: Vec<Failed>,
    /// 有几人在忙（被压住）
    pub skipped_busy: usize,
    /// 有几个刚干完活、还在冷却
    pub skipped_cooling: usize,
    /// 有信、但包空了 —— 几乎只可能是「同时有两个泵在跑，信被另一个抢走了」。
    ///
    /// ⚠️ 这个数**不应该**再被读作「这个人没信」：没信的人压根不会进名单
    /// （名单是 [`who_has_mail`] 问库要的）。它现在是个异常信号。
    pub skipped_idle: usize,
    /// 这一轮扫了保留期没有。
    ///
    /// `None` = **没扫**（没配天数，或者没到间隔）—— 跟
    /// `Some(空报告)`（扫了、一行没烧）是两件事，别合成一个。
    pub burned: Option<BurnReport>,
    /// 清扫失败的原因（`Some` = 这一轮没烧成）。
    ///
    /// ⚠️ **清扫失败不影响投递** —— 它是家务，不是主路。
    /// 但也不能静默吞：烧不掉就是把“别人的话”多留一天，这件事得看得见。
    /// 所以它落在这个字段上，由调用方写日志。
    pub burn_error: Option<String>,
}

impl TickReport {
    pub fn delivered_count(&self) -> usize {
        self.delivered.iter().map(|d| d.count).sum()
    }
}

// ─────────────────────── 泵 ───────────────────────

#[derive(Debug, Default, Clone)]
struct Seen {
    /// 上一次**看到她在忙**是什么时候（epoch 秒）
    last_busy_at: Option<i64>,
}

/// 泵本体。**一个有状态的循环，没有自己的线程** ——
/// 谁来驱动由调用方决定（`legion-ides` 用 `tokio::time::interval`）。
pub struct Pump {
    cfg: PumpConfig,
    seen: HashMap<String, Seen>,
    sweeper: Sweeper,
}

impl Pump {
    pub fn new(cfg: PumpConfig) -> Self {
        let sweeper = Sweeper::new(cfg.retention.clone());
        Self {
            cfg,
            seen: HashMap::new(),
            sweeper,
        }
    }

    pub fn config(&self) -> &PumpConfig {
        &self.cfg
    }

    /// 清扫器（测试想看它扫过没有）
    pub fn sweeper(&self) -> &Sweeper {
        &self.sweeper
    }

    /// 清扫器的**可变**引用 —— 现读偏好后改 TTL 用的那条路（#1678 C2）。
    ///
    /// ⚠️ 只该拿它调 [`Sweeper::set_attach_ttl_secs`]（只改 cfg、不碰 `last_sweep_at`）。
    /// 别用 `Sweeper::new(..)` 重造一个 —— 那会把"第一次一定扫"的节流钟一起清掉。
    pub fn sweeper_mut(&mut self) -> &mut Sweeper {
        &mut self.sweeper
    }

    /// 跑一轮。
    ///
    /// `now_secs` 由调用方给 —— 测试要能问「8 秒后这一轮该投什么」而不靠睡。
    ///
    /// # ⚠️ 没有 `addrs` 参数（2026-11-25 改）
    ///
    /// 上一版由调用方传「投给谁」，而那件事调用方只能猜：遍历所有 profile 会把
    /// 没信的人一起叫醒，只投「开着的」则要求用户手动切窗口 —— 那就把传呼中心
    /// 退化成了传话筒。名单改为**问库要**（[`who_has_mail`]）：有多少封信、醒多少人。
    ///
    /// 单个 agent 交失败**不会**中断整轮：记进 `report.failed` 接着下一个。
    /// 一个坏掉的 adapter / 一个不存在的 agent 不该把别人的信一起堵住。
    pub fn tick(
        &mut self,
        db: &Db,
        deliverer: &dyn Deliverer,
        now_secs: i64,
    ) -> Result<TickReport, DeliverError> {
        let cfg = self.cfg.clone();
        let at = rfc3339(now_secs);

        // ⓪-a 静默送达 —— 2026-11-25 起**没有了**。
        //
        // 上一版：`ack` / `over` / 串已关的信不进唤醒名单，由 `deliver::settle_silent`
        // 直接标 `delivered`。现在「要不要叫醒」不再由信里的字段决定 ——
        // `disposition` 降级成纯记录，所有 `queued` 的信一律走下面 ⓪-b 被叫醒、被投。
        //
        // ⚠️ 别把这条路径加回来（宁可什么都不做、看得见，也不要它偷偷丢信、看不见）：
        //    它会静默吞掉本该叫醒的信，而且不报错。那个空壳与它的调用点已在 #1032 删干净。
        let mut report = TickReport::default();

        // ⓪-0 到期的正文该烧了没（2026-11-26 加，见 `crate::retention`）
        //
        // 放在投递**之前**：清扫失败不能让这一轮的信投不出去，所以它是一个
        // 自行消化的错误（落进 `burn_error`），不往上抛。
        //
        // ⚠️ 方向判定：烧不掉 ⇒ **正文留着**。fail-open 在这边是对的 ——
        //    反过来的话，一个坏掉的清扫器会变成「邮件全不投」。
        match self.sweeper.maybe_sweep(db, now_secs) {
            Ok(r) => report.burned = r,
            Err(e) => report.burn_error = Some(e.to_string()),
        }

        // ⓪-b 谁有信 —— **问库，不问调用方**（理由见 `who_has_mail` 的文档）
        let addrs = who_has_mail(db, &at)?;

        for who in &addrs {
            let key = who.key();

            // ① 忙 ⇒ 只记一笔，别的什么都不做
            if deliverer.is_busy(who) {
                self.seen.entry(key).or_default().last_busy_at = Some(now_secs);
                report.skipped_busy += 1;
                continue;
            }

            // ② 刚干完活 ⇒ 再等一会儿
            //
            // ⚠️ 判据用「上一次看到她忙」而不是「上一次投递」：
            //    投出去之后她立刻会忙起来，用投递时刻计算会把这 8 秒
            //    算成「她干活的时间」，冷却就失效了。
            if let Some(t) = self.seen.get(&key).and_then(|s| s.last_busy_at) {
                if now_secs - t < cfg.cooldown_secs {
                    report.skipped_cooling += 1;
                    continue;
                }
            }

            // ③ 有没有信
            let p = pack(db, who, &at, cfg.pack_limit)?;
            if p.is_empty() {
                report.skipped_idle += 1;
                continue;
            }

            match deliverer.submit(who, &p) {
                Ok(()) => {
                    let count = mark_delivered_at(db, &p, now_secs)?;
                    report.delivered.push(Delivered {
                        who: who.clone(),
                        pack_id: p.pack_id,
                        count,
                    });
                }
                Err(reason) => {
                    // ⚠️ 必须先 mark_failed 再记报告：反过来会让人以为
                    //    「这次失败被记住了」，其实库里下一次 tick 会立刻重投。
                    mark_failed_at(db, &p, now_secs, &reason, &cfg.retry)?;
                    report.failed.push(Failed {
                        who: who.clone(),
                        pack_id: p.pack_id,
                        reason,
                    });
                }
            }
        }

        Ok(report)
    }
}

/// 驱动泵的间隔 —— 调用方 sleep 这么久的倍数。
///
/// ⚠️ 比冷却短：等于冷却时长的话，冷却实际会变成 2×~3×（取样点抖动）。
pub const TICK_SECS: u64 = 2;

/// 现在（epoch 秒）—— 调用方懒得自己取时用。
pub fn now_secs() -> i64 {
    epoch_now()
}
