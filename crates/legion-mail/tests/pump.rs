//! 期 1 泵的验收 —— **用 `FakeDeliverer`，不起 legion、不跑 turn、不联网**。
//!
//! 这些测试钉的是四条判据：
//! 忙的时候压住 / 刚干完活再等一会儿 / 没信就别调 submit / 交失败要退避。
//!
//! 它们全部**靠调时刻**验，不靠 `sleep` —— 睡出来的测试在 CI 上会时而过时而挂，
//! 而且挂的时候长得像「代码坏了」。

use std::cell::RefCell;
use std::collections::HashSet;

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::deliver::{DeliveryPack, RetryPolicy};
use legion_mail::post::{post, Disposition, NewMessage, NewRecipient};
use legion_mail::pump::{Deliverer, Pump, PumpConfig};
use legion_mail::read::{inbox, InboxQuery};
use legion_mail::schema::migrate;
use rusqlite::params;

/// 一个什么都不做的宿主：忙闲由测试摆布，提交只记账（或按需报错）。
#[derive(Default)]
struct FakeDeliverer {
    busy: HashSet<String>,
    fail_with: Option<String>,
    submitted: RefCell<Vec<(String, String, usize)>>, // (who, pack_id, count)
    /// ⭐ 谁被**问过**「你忙吗」—— 泵的唤醒范围就是这份名单。
    ///
    /// 「只投该投的人」在外部只能这样验：不看投了几封，看**问了几个人**。
    asked: RefCell<Vec<String>>,
}

impl FakeDeliverer {
    fn busy_agents(mut self, who: &[&str]) -> Self {
        self.busy = who.iter().map(|s| a(s).key()).collect();
        self
    }

    fn failing(mut self, reason: &str) -> Self {
        self.fail_with = Some(reason.to_string());
        self
    }

    fn submitted(&self) -> Vec<(String, String, usize)> {
        self.submitted.borrow().clone()
    }

    /// 被问过「你忙吗」的地址（按询问顺序）
    fn asked(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }
}

impl Deliverer for FakeDeliverer {
    fn is_busy(&self, who: &Address) -> bool {
        self.asked.borrow_mut().push(who.key());
        self.busy.contains(&who.key())
    }

    fn submit(&self, who: &Address, pack: &DeliveryPack) -> Result<(), String> {
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        self.submitted
            .borrow_mut()
            .push((who.key(), pack.pack_id.clone(), pack.len()));
        Ok(())
    }
}

fn fresh() -> Db {
    let db = Db::open_in_memory().unwrap();
    migrate(&db).unwrap();
    db
}

fn a(s: &str) -> Address {
    Address::parse(s).expect("测试里的地址必须合法")
}

fn mail_to(db: &Db, to: &str, subject: &str) -> String {
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a("xiaoyue@legion.local"),
        subject,
    );
    m.body_text = Some("正文".to_string());
    m.recipients = vec![NewRecipient::to(a(to))];
    post(db, m).unwrap().message_id
}

/// 一封 `over`（说完了、交还话筒）的信。
fn over_mail_to(db: &Db, to: &str, subject: &str, parent: &str) -> String {
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a("xiaoyue@legion.local"),
        subject,
    );
    m.body_text = Some("正文".to_string());
    m.recipients = vec![NewRecipient::to(a(to))];
    m.in_reply_to = Some(parent.to_string());
    m.disposition = Some(Disposition::Over);
    post(db, m).unwrap().message_id
}

fn cfg() -> PumpConfig {
    PumpConfig {
        cooldown_secs: 8,
        pack_limit: 20,
        retry: legion_mail::deliver::RetryPolicy::default(),
        retention: legion_mail::retention::RetentionConfig::default(),
    }
}

fn row_state(db: &Db, addr: &str) -> (String, i64, Option<String>, Option<String>) {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT state, attempts, next_try_at, last_error FROM mail_recipient WHERE addr = ?1",
            params![a(addr).key()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?)
    })
    .unwrap()
}

/// 按**信件**查那一行 —— 同一 addr 可以有好多行，`WHERE addr = ?1` 返回哪行是未定义的。
///
/// ⚠️ 我第一版就是用 `row_state(addr)` 断的，结果它取到了另一封信的行，
/// 断言写成了 `state == "queued" || state == "delivered"`——两个值都行，
/// 等于什么都没验。弱判据比没判据更危险：它看起来是绿的。
fn row_of(db: &Db, message_id: &str) -> (String, Option<String>) {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT state, next_try_at FROM mail_recipient WHERE message_id = ?1",
            params![message_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .unwrap()
}

const T0: i64 = 1_800_000_000;

// ─────────────────── ① 忙就压住 ───────────────────

#[test]
fn busy_agent_gets_nothing() {
    let db = fresh();
    mail_to(&db, "ade@legion.local", "阿德，早");

    let fake = FakeDeliverer::default().busy_agents(&["ade@legion.local"]);
    let mut pump = Pump::new(cfg());
    let r = pump.tick(&db, &fake, T0).unwrap();

    assert_eq!(r.skipped_busy, 1);
    assert_eq!(r.delivered_count(), 0);
    // ⚠️ 这条是核心：忙的时候**连 submit 都不能调**。
    //    调了就等于「还是塞进去了」，只是账上写着没投。
    assert!(fake.submitted().is_empty(), "忙的时候不该调 submit");
    assert_eq!(row_state(&db, "ade@legion.local").0, "queued");
    assert!(inbox(&db, &InboxQuery::new(a("ade@legion.local")))
        .unwrap()
        .is_empty());
}

// ─────────────────── ② 冷却 ───────────────────

#[test]
fn cooldown_after_she_was_busy() {
    let db = fresh();
    mail_to(&db, "ade@legion.local", "阿德，早");
    let mut pump = Pump::new(cfg());

    // 第 1 轮：她还在忙 → 记下「看到她在忙」
    let busy = FakeDeliverer::default().busy_agents(&["ade@legion.local"]);
    pump.tick(&db, &busy, T0).unwrap();

    // 第 2 轮：T0+3，她停了，但只过了 3 秒 ⇒ 还在冷却
    let idle = FakeDeliverer::default();
    let r = pump.tick(&db, &idle, T0 + 3).unwrap();
    assert_eq!(r.skipped_cooling, 1, "刚停 3 秒不该立刻投");
    assert!(idle.submitted().is_empty());
    assert_eq!(row_state(&db, "ade@legion.local").0, "queued");

    // 第 3 轮：T0+8，冷却到点 ⇒ 投
    let r = pump.tick(&db, &idle, T0 + 8).unwrap();
    assert_eq!(r.delivered_count(), 1);
    assert_eq!(idle.submitted().len(), 1);
    assert_eq!(row_state(&db, "ade@legion.local").0, "delivered");
}

#[test]
fn first_ever_tick_does_not_wait_for_cooldown() {
    let db = fresh();
    mail_to(&db, "ade@legion.local", "阿德，早");

    // 从没见过她忙（刚启动）⇒ 没有「刚干完活」这回事，立刻投。
    // ⚠️ 如果冷却按「上次 tick」算，重启后第一封信会白等 8 秒。
    let fake = FakeDeliverer::default();
    let mut pump = Pump::new(cfg());
    let r = pump.tick(&db, &fake, T0).unwrap();
    assert_eq!(r.delivered_count(), 1);
}

// ─────────────────── ③ 没信就不叫醒任何人 ───────────────────

#[test]
fn no_mail_means_nobody_is_even_asked() {
    let db = fresh();
    let fake = FakeDeliverer::default();
    let mut pump = Pump::new(cfg());
    let r = pump.tick(&db, &fake, T0).unwrap();

    // ⚠️ 这条比「没调 submit」更硬：连 `is_busy` 都不该问。
    //    问一句就代表这个人进了唤醒范围 —— 而叫醒一个人 = 一次 LLM turn。
    assert!(
        fake.asked().is_empty(),
        "没信的人不该被叫醒，被问过的是：{:?}",
        fake.asked()
    );
    assert!(fake.submitted().is_empty());
    // 名单为空 ⇒ 压根没人被考虑，所以「包空了」也该是 0
    assert_eq!(r.skipped_idle, 0, "没人有信 ≠ 有人的包空了");
}

// ─────────────────── ④ 交失败要退避 ───────────────────

#[test]
fn submit_failure_sets_backoff_and_is_not_retried_next_tick() {
    let db = fresh();
    mail_to(&db, "ade@legion.local", "阿德，早");
    let mut pump = Pump::new(cfg());

    let fake = FakeDeliverer::default().failing("宿主拒了");
    let r = pump.tick(&db, &fake, T0).unwrap();
    assert_eq!(r.failed.len(), 1);
    assert_eq!(r.delivered_count(), 0);

    let (state, attempts, next_try, err) = row_state(&db, "ade@legion.local");
    assert_eq!(state, "queued", "交失败要留在队列里");
    assert_eq!(attempts, 1);
    assert!(next_try.is_some(), "必须写退避时刻");
    assert_eq!(err.as_deref(), Some("宿主拒了"));

    // 下一轮（2 秒后）：退避中 ⇒ 连名单都不该进（不问、不换）
    let r = pump.tick(&db, &fake, T0 + 2).unwrap();
    assert_eq!(
        fake.asked().len(),
        1,
        "退避中的人第二轮不该再被问一次（第一轮问了一次）"
    );
    assert_eq!(r.skipped_idle, 0, "不在名单里的人不会产生 skipped_idle");
    assert!(inbox(&db, &InboxQuery::new(a("ade@legion.local")))
        .unwrap()
        .is_empty());
}

#[test]
fn backoff_expires_and_then_it_goes_through() {
    let db = fresh();
    mail_to(&db, "ade@legion.local", "阿德，早");
    let mut pump = Pump::new(cfg());

    pump.tick(&db, &FakeDeliverer::default().failing("暂时不行"), T0)
        .unwrap();

    // 退避 60 秒后 ⇒ 可以重试，而且这次宿主接了
    let ok = FakeDeliverer::default();
    let r = pump.tick(&db, &ok, T0 + 61).unwrap();
    assert_eq!(r.delivered_count(), 1);
    // 失败一次 + 成功一次 = 2 次尝试
    assert_eq!(row_state(&db, "ade@legion.local").1, 2);
}

// ─────────────────── 多个 agent 互不影响 ───────────────────

#[test]
fn one_agent_failing_does_not_starve_the_others() {
    let db = fresh();
    mail_to(&db, "ade@legion.local", "给阿德");
    mail_to(&db, "er@legion.local", "给 er");

    // 阿德忙，er 空闲
    let fake = FakeDeliverer::default().busy_agents(&["ade@legion.local"]);
    let mut pump = Pump::new(cfg());
    let r = pump.tick(&db, &fake, T0).unwrap();

    assert_eq!(r.skipped_busy, 1);
    assert_eq!(r.delivered_count(), 1);
    let got = fake.submitted();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, a("er@legion.local").key());
}

// ─────────────────── 投出去的那批能被精确读回 ───────────────────

#[test]
fn delivered_pack_can_be_read_back_by_pack_id() {
    let db = fresh();
    mail_to(&db, "ade@legion.local", "第一封");
    mail_to(&db, "ade@legion.local", "第二封");

    let fake = FakeDeliverer::default();
    let mut pump = Pump::new(cfg());
    let r = pump.tick(&db, &fake, T0).unwrap();
    assert_eq!(r.delivered_count(), 2, "一次打包应该带两封");

    let pack_id = r.delivered[0].pack_id.clone();
    let ib = inbox(
        &db,
        &InboxQuery::new(a("ade@legion.local")).pack(pack_id.clone()),
    )
    .unwrap();
    assert_eq!(ib.len(), 2);

    // 宿主拿到的那份和库里的是同一个 pack_id（不然 agent 醒来对不上）
    assert_eq!(fake.submitted()[0].1, pack_id);
}

#[test]
fn pack_respects_the_limit() {
    let db = fresh();
    for i in 0..5 {
        mail_to(&db, "ade@legion.local", &format!("第 {i} 封"));
    }
    let c = PumpConfig {
        pack_limit: 2,
        ..cfg()
    };
    let mut pump = Pump::new(c);
    let fake = FakeDeliverer::default();
    let r = pump.tick(&db, &fake, T0).unwrap();
    assert_eq!(r.delivered_count(), 2);
    // 剩下的还在队列里，下一轮继续
    assert_eq!(fake.submitted()[0].2, 2);
}

// ────────────── 唤醒范围：只叫有信的人 ──────────────
//
// 这一节钉的是 2026-11-25 那次改动：tick 不再接调用方给的名单，
// 改为问库要（deliver::who_has_mail）。判据一句话：
// **叫醒一个人 = 一次 LLM turn**，所以「没信的人被问了一句」也是成本。

#[test]
fn wakes_only_who_has_mail() {
    let db = fresh();
    mail_to(&db, "ade@legion.local", "给阿德");
    mail_to(&db, "er@legion.local", "给 er");
    // shiguan 在册、但没人给他写信 —— 他不该被叫醒
    let fake = FakeDeliverer::default();
    let mut pump = Pump::new(cfg());
    let r = pump.tick(&db, &fake, T0).unwrap();

    assert_eq!(
        fake.asked(),
        vec![a("ade@legion.local").key(), a("er@legion.local").key()],
        "只有有信的人该被问「你忙吗」"
    );
    assert_eq!(r.delivered_count(), 2);
}

#[test]
fn delivered_mail_no_longer_wakes_anyone() {
    let db = fresh();
    mail_to(&db, "ade@legion.local", "给阿德");
    let fake = FakeDeliverer::default();
    let mut pump = Pump::new(cfg());

    // 第一轮：投出去（冷却 8 秒，所以第二轮要跳到冷却之外）
    let r = pump.tick(&db, &fake, T0).unwrap();
    assert_eq!(r.delivered_count(), 1);
    let asked_after_first = fake.asked().len();

    // 第二轮：已经 delivered ⇒ 不该再进名单
    let r = pump.tick(&db, &fake, T0 + 60).unwrap();
    assert_eq!(
        fake.asked().len(),
        asked_after_first,
        "投过的信不该再把人叫醒 —— 那是每 2 秒一次的空转"
    );
    assert_eq!(r.delivered_count(), 0);
}

#[test]
fn cc_and_to_on_the_same_letter_wake_once() {
    let db = fresh();
    // 同一封信：ade 是 to，er 是 cc ⇒ 两个人各叫一次
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a("xiaoyue@legion.local"),
        "群发",
    );
    m.body_text = Some("正文".to_string());
    m.recipients = vec![
        NewRecipient::to(a("ade@legion.local")),
        NewRecipient::cc(a("er@legion.local")),
    ];
    post(&db, m).unwrap();

    let fake = FakeDeliverer::default();
    let mut pump = Pump::new(cfg());
    pump.tick(&db, &fake, T0).unwrap();

    let asked = fake.asked();
    assert_eq!(asked.len(), 2, "两个收件人各叫一次，不多不少");
    assert_eq!(asked[0], a("ade@legion.local").key());
    assert_eq!(asked[1], a("er@legion.local").key());
}

// ─────────────────── ⓪ 不唤醒的送达 ───────────────────

/// `over` 的信：**不叫醒任何人，但必须送达**。
///
/// 这两件事必须分开，而我第一版把它们写成了一件：
/// `who_has_mail` 把 `over` 的收件人排除掉 ⇒ 泵根本不会处理那行
/// ⇒ 它永远停在 `queued`，而 `inbox` 只读 `delivered`
/// ⇒ **收件人永远看不到「他说完了」**，于是照常再回一封。
/// 闸门装了、白装。
#[test]
/// `over` 照样叫醒人 —— 它只是一条记录，不是投递开关。
///
/// ⚠️ 2026-11-25 改：上一版这条叫 `over_is_delivered_without_waking_anyone`。
/// 那时 `over` 走静默送达、不进唤醒名单 —— 后果是**正在等答案的发信人被静默丢弃**：
/// 他声明了「我在等你回」，对方用 `over` 答了，他永远不知道。
/// 现在「叫不叫醒」不由信里的字段决定，`over` 也照样起一轮 turn。
fn over_is_delivered_and_still_wakes_the_recipient() {
    let db = fresh();
    let parent = mail_to(&db, "ade@legion.local", "问");
    let mut pump = Pump::new(cfg());

    // 第 1 轮：把「问」投出去（这封会叫醒人）
    let fake = FakeDeliverer::default();
    let r = pump.tick(&db, &fake, T0).unwrap();
    assert_eq!(r.delivered_count(), 1);
    assert_eq!(fake.asked(), vec![a("ade@legion.local").key()]);

    // 写一封 over（同一个人）
    let over_id = over_mail_to(&db, "ade@legion.local", "回完了", &parent);

    // 第 2 轮：这封**照样起 turn**
    let fake2 = FakeDeliverer::default();
    let r = pump.tick(&db, &fake2, T0 + 100).unwrap();

    assert_eq!(r.delivered_count(), 1, "over 照样走货包：{r:?}");
    // ⚠️ 必须问「你忙吗」：问了才说明它进了唤醒名单
    assert_eq!(
        fake2.asked(),
        vec![a("ade@legion.local").key()],
        "over 的收件人**必须**进名单，实际：{:?}",
        fake2.asked()
    );
    assert_eq!(fake2.submitted().len(), 1, "而且真的交出去了");

    // `inbox` 两封都读得到，而且 `disposition` 值照记
    let got = inbox(&db, &InboxQuery::new(a("ade@legion.local"))).unwrap();
    assert_eq!(got.len(), 2, "两封都该送达：{got:?}");
    let over = got
        .iter()
        .find(|m| m.id == over_id)
        .expect("那封 over 应该在 inbox 里");
    assert_eq!(
        over.disposition,
        Disposition::Over,
        "记录还在 —— 只是不再影响投递"
    );
    assert_eq!(row_state(&db, "ade@legion.local").0, "delivered");
}

/// 退避中的行不会被 tick 洗成 `delivered`。
///
/// ⚠️ 退避中是「**交失败过**」，得按退避节奏重试。
/// 把它当「不用叫醒」直接标送达，等于把交失败洗成交成功 ——
/// 而那封信从头到尾没送到宿主手里。
///
/// ⭐ 这个洞的旧载体是 `deliver::settle_silent`（#1032 已删）。删之前先确认了
/// 判据不依赖它：下面三行断言查的是 `mail_recipient` 的 `state` 和 `next_try_at`，
/// 不是那个返回值。所以删函数不掉闸门。
#[test]
fn backed_off_rows_are_not_settled_by_a_tick() {
    let db = fresh();
    let parent = mail_to(&db, "ade@legion.local", "问");
    let over_id = over_mail_to(&db, "ade@legion.local", "回完了", &parent);

    // 手动把 over 那行的退避推到未来（模拟「上一轮交失败过」）
    let future = T0 + 3600;
    db.with(|c| {
        Ok(c.execute(
            "UPDATE mail_recipient SET next_try_at = ?1 WHERE message_id = ?2",
            params![legion_mail::id::rfc3339(future), over_id],
        )?)
    })
    .unwrap();

    let mut pump = Pump::new(cfg());
    pump.tick(&db, &FakeDeliverer::default(), T0).unwrap();

    // ⚠️ 必须按**那封信**查，不能按 addr（同一 addr 现在有两行）
    let (state, next_try) = row_of(&db, &over_id);
    assert_eq!(state, "queued", "退避中的 over 不该被改成 delivered");
    assert!(next_try.is_some(), "退避记录不该被抹掉");
}

// ─────────────────── ⓪ 保留期挂在这一轮 tick 上 ───────────────────

fn cfg_with_retention(ttl_days: i64) -> PumpConfig {
    PumpConfig {
        retention: legion_mail::retention::RetentionConfig {
            body_ttl_secs: Some(ttl_days * 86_400),
            // ⚠️ 0 = 不节流：测试要每一轮都真扫，不然「第二次 tick 扫没扫」验不了
            sweep_every_secs: 0,
            ..Default::default()
        },
        ..cfg()
    }
}

fn created_at(db: &Db, message_id: &str) -> String {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT created_at FROM mail_message WHERE id = ?1",
            params![message_id],
            |r| r.get::<_, String>(0),
        )?)
    })
    .unwrap()
}

/// 把信做旧到 T0 之前的某一天
fn age_to(db: &Db, message_id: &str, secs: i64) {
    db.with(|c| {
        Ok(c.execute(
            "UPDATE mail_message SET created_at = ?2 WHERE id = ?1",
            params![message_id, legion_mail::id::rfc3339(secs)],
        )?)
    })
    .unwrap();
}

fn mark_row_delivered(db: &Db, message_id: &str) {
    db.with(|c| {
        Ok(c.execute(
            "UPDATE mail_recipient SET state = 'delivered' WHERE message_id = ?1",
            params![message_id],
        )?)
    })
    .unwrap();
}

#[test]
fn tick_会把到期的正文烧掉() {
    let db = fresh();
    let id = mail_to(&db, "ade@legion.local", "一封很老的信");
    age_to(&db, &id, T0 - 400 * 86_400);
    mark_row_delivered(&db, &id);

    let mut pump = Pump::new(cfg_with_retention(30));
    let r = pump.tick(&db, &FakeDeliverer::default(), T0).unwrap();

    let burned = r.burned.clone().expect("配了天数 ⇒ 这一轮该扫");
    assert_eq!(burned.bodies_gone, 1, "{r:?}");
    assert_eq!(r.burn_error, None);
    // 「烧了」的判据看库，不看返回值
    let storage: String = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT body_storage FROM mail_message WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(storage, "gone");
}

#[test]
fn 没配保留期时_tick_连扫都不扫() {
    let db = fresh();
    let id = mail_to(&db, "ade@legion.local", "一封很老的信");
    age_to(&db, &id, T0 - 400 * 86_400);
    mark_row_delivered(&db, &id);

    // `cfg()` = 默认配置 ⇒ retention 全 None
    let mut pump = Pump::new(cfg());
    let r = pump.tick(&db, &FakeDeliverer::default(), T0).unwrap();

    assert_eq!(r.burned, None, "没配天数 ⇒ 连 SQL 都不该发");
    assert_eq!(r.burn_error, None);
    let (storage, text) = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT body_storage, body_text FROM mail_message WHERE id = ?1",
                params![id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(storage, "inline", "没配天数 ⇒ 一个字都不能烧");
    assert!(text.is_some());
    assert!(!created_at(&db, &id).is_empty(), "信还在");
}

/// ⚠️ **清扫失败不许挡住投递**。
///
/// 判断方向：烧不掉 ⇒ 正文留着，信照投。
/// 反过来的话，一个坏掉的清扫器会变成「邮局的信全不投」——
/// 家务活把主路堵住，是最不该发生的事。
#[test]
fn 清扫失败不挡住这一轮的投递() {
    let db = fresh();

    // 一封老的（可烧）
    let old = mail_to(&db, "ade@legion.local", "老信");
    age_to(&db, &old, T0 - 400 * 86_400);
    mark_row_delivered(&db, &old);

    // 一封新的（待投）
    let fresh_one = mail_to(&db, "ade@legion.local", "新信");

    // 外科手术式地让「更新 body_storage」必失败 —— 只坏清扫，不坏投递
    db.with(|c| {
        Ok(c.execute_batch(
            "CREATE TRIGGER no_burn BEFORE UPDATE OF body_storage ON mail_message
             BEGIN SELECT RAISE(ABORT, '清扫被测试挡住'); END;",
        )?)
    })
    .unwrap();

    let mut pump = Pump::new(cfg_with_retention(30));
    let r = pump.tick(&db, &FakeDeliverer::default(), T0).unwrap();

    assert!(r.burn_error.is_some(), "清扫失败要看得见：{r:?}");
    assert!(r.burned.is_none(), "没扫成就不该给一份「扫过了」的报告");
    assert_eq!(r.delivered_count(), 1, "⚠️ 这一轮的投递必须照常：{r:?}");
    assert_eq!(row_of(&db, &fresh_one).0, "delivered");
}

// ─────────────── 死信到顶要自己停下来（#1189） ───────────────

#[test]
fn pump_stops_retrying_after_max_attempts() {
    // ⚠️ 这条验的是**接线**：`PumpConfig.retry` 真的传到了 `mark_failed`。
    //    只验 `mark_failed` 自己（tests/deliver.rs）证明不了这件事 ——
    //    泵那边传错字段、或者干脆传默认值，那些测试照样全绿。
    let db = fresh();
    let mid = mail_to(&db, "ade@legion.local", "给阿德");
    let c = PumpConfig {
        retry: RetryPolicy {
            // 0 秒退避：每一轮都能立刻重挑。不为 0 的话第二轮还卡在退避里，
            // 这个循环就变成「等 60 秒 × 3」了。
            base_secs: 0,
            max_attempts: 3,
            ..Default::default()
        },
        ..cfg()
    };
    let mut pump = Pump::new(c);
    let fake = FakeDeliverer::default().failing("宿主拒了");

    for round in 1..=3 {
        let r = pump.tick(&db, &fake, T0).unwrap();
        assert_eq!(r.failed.len(), 1, "第 {round} 轮应该失败：{r:?}");
    }

    let (state, next_try) = row_of(&db, &mid);
    assert_eq!(state, "failed", "3 次失败之后必须停下来");
    assert!(next_try.is_none(), "停下来就不该再排下一次");

    // 第 4 轮：它已经不在「谁有信」的名单里了 —— 这就是不再空转本身。
    let r = pump.tick(&db, &fake, T0).unwrap();
    assert_eq!(r.failed.len(), 0, "failed 的行不该再被挑出来：{r:?}");
}
