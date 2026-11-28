//! 0-5a 投递的验收 —— **重点是「交出去」和「记上账」能分开**。
//!
//! 这些测试只碰 `legion-mail` 的公开 API，**不起 legion、不认识任何宿主**。
//! 那正是「邮局能独立测」这条判据的落点：泵怎么叫醒 agent 不在这里验，
//! 这里只验「这一批该投谁、投完账对不对」。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::deliver::{mark_delivered, mark_failed, pack, DeliverError, RetryPolicy};
use legion_mail::post::{post, NewMessage, NewRecipient};
use legion_mail::read::{inbox, pending, pending_at, InboxQuery};
use legion_mail::schema::migrate;
use rusqlite::params;

fn fresh() -> Db {
    let db = Db::open_in_memory().unwrap();
    migrate(&db).unwrap();
    db
}

fn a(s: &str) -> Address {
    Address::parse(s).expect("测试里的地址必须合法")
}

fn fanout(from: &str, to: &[&str], cc: &[&str], bcc: &[&str]) -> NewMessage {
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a(from),
        "投递测试",
    );
    m.body_text = Some("正文".to_string());
    m.recipients = to
        .iter()
        .map(|s| NewRecipient::to(a(s)))
        .chain(cc.iter().map(|s| NewRecipient::cc(a(s))))
        .chain(bcc.iter().map(|s| NewRecipient::bcc(a(s))))
        .collect();
    m
}

/// 某一行的记账字段：`(state, attempts, pack_id, next_try_at, last_error)`
type Row = (String, i64, Option<String>, Option<String>, Option<String>);

fn row(db: &Db, message_id: &str, addr: &str) -> Row {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT state, attempts, pack_id, next_try_at, last_error
               FROM mail_recipient WHERE message_id = ?1 AND addr = ?2",
            params![message_id, a(addr).key()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?)
    })
    .unwrap()
}

fn one_msg(db: &Db, to: &str) -> String {
    let m = fanout("xiaoyue@legion.local", &[to], &[], &[]);
    post(db, m).unwrap().message_id
}

// ─────────────────── pack：只看，不动 ───────────────────

#[test]
fn pack_does_not_touch_any_row() {
    let db = fresh();
    let mid = one_msg(&db, "ade@legion.local");

    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    assert_eq!(p.len(), 1);
    assert!(!p.is_empty());

    // ⚠️ 这是这一组最重要的断言：打包**不是认领**。
    //    如果 pack 顺手把行标成 delivered，那么「交出去失败」时就再也回不来了。
    let (state, attempts, pack_id, _, _) = row(&db, &mid, "ade@legion.local");
    assert_eq!(state, "queued", "pack() 不该改状态");
    assert_eq!(attempts, 0, "pack() 不该记一次尝试 —— 还没试呢");
    assert!(pack_id.is_none(), "pack() 不该打 pack_id");

    // 还没投，所以 inbox 看不见
    let ib = inbox(&db, &InboxQuery::new(a("ade@legion.local"))).unwrap();
    assert!(ib.is_empty(), "没 mark_delivered 之前 inbox 必须是空的");
}

#[test]
fn pack_is_per_recipient() {
    let db = fresh();
    let m = fanout(
        "xiaoyue@legion.local",
        &["ade@legion.local"],
        &["er@legion.local"],
        &["shiguan@legion.local"],
    );
    post(&db, m).unwrap();

    // ⚠️ bcc 收件人也算收件人 —— 密送**必须**被投出去，这正是 bcc 的意义。
    for who in [
        "ade@legion.local",
        "er@legion.local",
        "shiguan@legion.local",
    ] {
        let p = pack(&db, &a(who), &legion_mail::now(), 10).unwrap();
        assert_eq!(p.len(), 1, "{who} 应该有一封待投的信");
        assert_eq!(p.items[0].addr.key(), a(who).key());
    }

    // 没有待投的人拿到空包 —— 不是错误
    let p = pack(&db, &a("ten@legion.local"), &legion_mail::now(), 10).unwrap();
    assert!(p.is_empty());
}

#[test]
fn pack_limit_is_clamped() {
    let db = fresh();
    for _ in 0..3 {
        one_msg(&db, "ade@legion.local");
    }
    // 0 → 夹到 1，不是「不限」
    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 0).unwrap();
    assert_eq!(p.len(), 1, "limit=0 必须夹到 1，不能变成不限量");

    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 2).unwrap();
    assert_eq!(p.len(), 2);
}

#[test]
fn two_packs_get_different_ids() {
    let db = fresh();
    one_msg(&db, "ade@legion.local");
    let p1 = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    let p2 = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    assert_ne!(p1.pack_id, p2.pack_id);
}

// ─────────────────── mark_delivered ───────────────────

#[test]
fn mark_delivered_moves_it_into_inbox() {
    let db = fresh();
    let mid = one_msg(&db, "ade@legion.local");

    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    assert_eq!(mark_delivered(&db, &p).unwrap(), 1);

    let (state, attempts, pack_id, _, _) = row(&db, &mid, "ade@legion.local");
    assert_eq!(state, "delivered");
    assert_eq!(attempts, 1, "成功也是一次尝试");
    assert_eq!(pack_id.as_deref(), Some(p.pack_id.as_str()));

    let ib = inbox(&db, &InboxQuery::new(a("ade@legion.local"))).unwrap();
    assert_eq!(ib.len(), 1);
    assert_eq!(ib[0].id, mid);
}

#[test]
fn inbox_can_read_exactly_one_pack() {
    let db = fresh();
    let m1 = one_msg(&db, "ade@legion.local");
    let p1 = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    mark_delivered(&db, &p1).unwrap();

    let m2 = one_msg(&db, "ade@legion.local");
    let p2 = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    mark_delivered(&db, &p2).unwrap();

    // ⚠️ 泵叫醒 agent 时靠 pack_id 精确读「这次带进来的那几封」。
    //    没这个能力，agent 每轮都得重读整个收件箱，且分不清新旧。
    let only_p1 = inbox(
        &db,
        &InboxQuery::new(a("ade@legion.local")).pack(p1.pack_id.clone()),
    )
    .unwrap();
    assert_eq!(only_p1.len(), 1);
    assert_eq!(only_p1[0].id, m1);

    let only_p2 = inbox(
        &db,
        &InboxQuery::new(a("ade@legion.local")).pack(p2.pack_id.clone()),
    )
    .unwrap();
    assert_eq!(only_p2[0].id, m2);
}

#[test]
fn mark_delivered_twice_is_claim_lost() {
    let db = fresh();
    one_msg(&db, "ade@legion.local");
    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    mark_delivered(&db, &p).unwrap();

    // ⚠️ 第二次必须报错，不能静默成功。
    //    静默成功的样子是：legion 双开时两个泵都以为「我投了」，
    //    而实际只有一次，另一封被静默吞掉。
    match mark_delivered(&db, &p) {
        Err(DeliverError::ClaimLost(_)) => {}
        other => panic!("第二次标记应当 ClaimLost，实际 {other:?}"),
    }
}

#[test]
fn mark_empty_pack_is_a_noop() {
    let db = fresh();
    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    assert!(p.is_empty());
    assert_eq!(mark_delivered(&db, &p).unwrap(), 0);
    assert_eq!(
        mark_failed(&db, &p, "不该发生", &RetryPolicy::default()).unwrap(),
        0
    );
}

// ─────────────────── mark_failed + 退避 ───────────────────

#[test]
fn mark_failed_keeps_it_queued_and_sets_backoff() {
    let db = fresh();
    let mid = one_msg(&db, "ade@legion.local");

    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    assert_eq!(
        mark_failed(&db, &p, "宿主没接住", &RetryPolicy::default()).unwrap(),
        1
    );

    let (state, attempts, pack_id, next_try, err) = row(&db, &mid, "ade@legion.local");
    assert_eq!(
        state, "queued",
        "失败要留在队列里，不能变成 failed 就再也不投"
    );
    assert_eq!(attempts, 1);
    assert!(pack_id.is_none(), "没投成功就不该打 pack_id");
    assert!(next_try.is_some(), "必须写退避时刻");
    assert_eq!(err.as_deref(), Some("宿主没接住"));

    // 现在这一刻：退避中 ⇒ 挑不出来
    assert!(
        pending(&db, &a("ade@legion.local"), 10).unwrap().is_empty(),
        "退避期内的信不能被立刻重挑"
    );
    // 退避到点之后：又能挑出来
    let later = legion_mail::id::after(120);
    assert_eq!(
        pending_at(&db, &a("ade@legion.local"), &later, 10)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn attempts_counts_successes_too_and_clears_last_error() {
    let db = fresh();
    let mid = one_msg(&db, "ade@legion.local");

    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    // 0 秒退避 = 可以立刻重试
    let no_wait = RetryPolicy {
        base_secs: 0,
        ..Default::default()
    };
    mark_failed(&db, &p, "第一次没接住", &no_wait).unwrap();

    let p2 = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    assert_eq!(p2.len(), 1, "退避 0 秒后应该能立刻重挑");
    mark_delivered(&db, &p2).unwrap();

    let (state, attempts, _, next_try, err) = row(&db, &mid, "ade@legion.local");
    assert_eq!(state, "delivered");
    // ⚠️ 失败一次 + 成功一次 = 2。只数失败会丢掉「投了几次才成」这个信息。
    assert_eq!(attempts, 2);
    assert!(
        next_try.is_none() || err.is_none(),
        "投成功后不该还挂着上次的错误"
    );
    assert!(err.is_none(), "投成功后必须清掉 last_error");
}

#[test]
fn mark_failed_after_delivered_is_claim_lost() {
    let db = fresh();
    one_msg(&db, "ade@legion.local");
    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    mark_delivered(&db, &p).unwrap();

    // 另一个泵报「失败」时，不能把已经投出去的信重新变成可重投 —— 那会重复投递。
    match mark_failed(&db, &p, "另一个泵的失败", &RetryPolicy::default()) {
        Err(DeliverError::ClaimLost(_)) => {}
        other => panic!("已投出的信再报失败应当 ClaimLost，实际 {other:?}"),
    }
}

#[test]
fn negative_retry_after_is_clamped_to_now() {
    let db = fresh();
    one_msg(&db, "ade@legion.local");
    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    // 负数会让 next_try_at 落到过去 ⇒ 退避静默失效。夹到 0。
    let negative = RetryPolicy {
        base_secs: -3600,
        ..Default::default()
    };
    mark_failed(&db, &p, "负退避", &negative).unwrap();
    assert_eq!(
        pending(&db, &a("ade@legion.local"), 10).unwrap().len(),
        1,
        "负退避必须等价于「立刻可重试」，而不是写一个过去的时刻"
    );
}

// ─────────────── 死信到顶要自己停下来（#1189） ───────────────

/// 把这一行的 `attempts` 直接改成 `n`（造「已经失败过 n 次」这个现场）。
///
/// ⚠️ 为什么不走真实路径跑 20 轮：每一轮都要等退避，测试会变成
///    「靠时钟骗自己」——要么很慢，要么 fake 一个时钟把退避绕开，
///    而那样就验不到退避了。`attempts` 是记账字段，直接改它是**造现场**，
///    被测的 `mark_failed` 仍然走完整的 SQL 与判定。
fn set_attempts(db: &Db, mid: &str, addr: &str, n: i64) {
    db.with(|c| {
        c.execute(
            "UPDATE mail_recipient SET attempts = ?1 WHERE message_id = ?2 AND addr = ?3",
            params![n, mid, a(addr).key()],
        )?;
        Ok(())
    })
    .unwrap();
}

/// 把这一行的 `state` / `next_try_at` 直接改成给定值（造「线上长什么样」这个现场）。
///
/// 用在 `failed_row_with_empty_next_try_is_still_not_picked` 里：那条测的不是
/// 「我们怎么写这两列」（那是 `mark_failed` 的事），而是「`pending_at` 怎么读它们」。
fn set_state_and_next_try(db: &Db, mid: &str, addr: &str, state: &str, next_try: &str) {
    db.with(|c| {
        c.execute(
            "UPDATE mail_recipient SET state = ?1, next_try_at = ?2
              WHERE message_id = ?3 AND addr = ?4",
            params![state, next_try, mid, a(addr).key()],
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn failure_at_the_cap_turns_the_row_into_failed() {
    let db = fresh();
    let mid = one_msg(&db, "ade@legion.local");
    let policy = RetryPolicy {
        max_attempts: 3,
        ..Default::default()
    };

    // 已经失败过 2 次（attempts=2），这一次是第 3 次 ⇒ 到顶
    set_attempts(&db, &mid, "ade@legion.local", 2);
    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(mark_failed(&db, &p, "第 3 次还不行", &policy).unwrap(), 1);

    let (state, attempts, _, next_try, err) = row(&db, &mid, "ade@legion.local");
    assert_eq!(state, "failed", "到上限必须转 failed，不能继续 queued");
    assert_eq!(attempts, 3);
    assert!(
        next_try.is_none(),
        "放弃了就该是 NULL —— `Some(\"\")` 说明写成了空串；`Option` 骗不过去"
    );
    assert_eq!(err.as_deref(), Some("第 3 次还不行"), "放弃的原因要留着");
}

#[test]
fn failure_just_below_the_cap_stays_queued() {
    // ⚠️ 这条是上一条的反面：证明不是「每次失败都转 failed」。
    //    少了它，把 `max_attempts` 写成 1 也能让上一条绿。
    let db = fresh();
    let mid = one_msg(&db, "ade@legion.local");
    let policy = RetryPolicy {
        max_attempts: 3,
        ..Default::default()
    };

    set_attempts(&db, &mid, "ade@legion.local", 1); // 这次是第 2 次
    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    assert_eq!(mark_failed(&db, &p, "第 2 次", &policy).unwrap(), 1);

    let (state, attempts, _, next_try, _) = row(&db, &mid, "ade@legion.local");
    assert_eq!(state, "queued", "没到上限就该继续重试");
    assert_eq!(attempts, 2);
    assert!(next_try.is_some(), "没到上限就必须排下一次");
}

#[test]
fn failed_row_with_empty_next_try_is_still_not_picked() {
    // ⚠️ 这条钉的是 `pending_at` 里 `state = 'queued'` **那一道守卫**。
    //
    //    空串的算术是真的：`'' <= now` 恒真（下面第二半实测它）。但挡住它的是
    //    `state`，**不是 NULL** —— 别把「NULL vs 空串」挂在这条头上，那件事由
    //    `failure_at_the_cap_turns_the_row_into_failed` 的 `next_try.is_none()` 钉。
    //
    //    分两半，互为对照：
    //      第一半 state='failed' ⇒ 同样的空串也挑不出来（这是 state 守卫的回归闸：
    //              哪天有人拿掉那行 WHERE，它就会红）
    //      第二半 state='queued' ⇒ 同样的空串立刻挑得出来（证明「空串恒真」是真的，
    //              也证明第一半的绿不是因为空串无害）
    let db = fresh();
    let mid = one_msg(&db, "ade@legion.local");
    let now = legion_mail::now();

    // 第一半：failed + 空串 ⇒ 挑不出来
    set_state_and_next_try(&db, &mid, "ade@legion.local", "failed", "");
    assert!(
        pending_at(&db, &a("ade@legion.local"), &now, 10)
            .unwrap()
            .is_empty(),
        "failed 的行就算 next_try_at 是空串也不该被挑出来 —— 挡住它的是 state"
    );

    // 第二半（对照）：queued + 同样的空串 ⇒ 立刻可投
    set_state_and_next_try(&db, &mid, "ade@legion.local", "queued", "");
    assert_eq!(
        pending_at(&db, &a("ade@legion.local"), &now, 10)
            .unwrap()
            .len(),
        1,
        "queued + 空串 ⇒ 立刻可投（`'' <= now` 恒真）—— 这就是 state 挡住的那个形状"
    );
}

#[test]
fn failed_row_is_never_picked_again() {
    // 闭环：转成 failed 之后，泵再也挑不出来 —— 这就是「不再空转」本身。
    let db = fresh();
    let mid = one_msg(&db, "ade@legion.local");
    let policy = RetryPolicy {
        max_attempts: 1,
        ..Default::default()
    };

    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    mark_failed(&db, &p, "一次就放弃", &policy).unwrap();
    assert_eq!(row(&db, &mid, "ade@legion.local").0, "failed");

    // 哪怕退避期早就过去了（10 天后），也不该再被挑出来。
    //
    // ⚠️ 这条钉的是 `pending_at` 里 `state = 'queued'` **那一道守卫**，
    //    不是 `next_try_at` 的取值 —— state 排在 next_try_at 前面。
    //    （2026-11-28 实测：把 `next_try` 改成 `Some("")` 后这条仍然绿。
    //      别把「NULL vs 空串」挂在这条头上，那件事由
    //      `failure_at_the_cap_turns_the_row_into_failed` 钉。）
    let far = legion_mail::id::after(10 * 86_400);
    assert!(
        pending_at(&db, &a("ade@legion.local"), &far, 10)
            .unwrap()
            .is_empty(),
        "failed 的行不能再进待投队列"
    );
}

#[test]
fn backoff_doubles_with_each_failure() {
    let policy = RetryPolicy::default();
    // 第 1 次失败就是 60 秒 —— 改指数退避不能把瞬时故障的恢复时间拖长。
    assert_eq!(policy.delay_secs(1), 60);
    assert_eq!(policy.delay_secs(2), 120);
    assert_eq!(policy.delay_secs(3), 240);
    assert_eq!(policy.delay_secs(4), 480);
}

#[test]
fn backoff_stops_at_the_cap() {
    let policy = RetryPolicy {
        base_secs: 60,
        cap_secs: 300,
        max_attempts: 20,
    };
    // 60 → 120 → 240 → 300（到顶不再涨）
    assert_eq!(policy.delay_secs(1), 60);
    assert_eq!(policy.delay_secs(2), 120);
    assert_eq!(policy.delay_secs(3), 240);
    assert_eq!(policy.delay_secs(4), 300);
    assert_eq!(policy.delay_secs(19), 300);
    // 极端值不能溢出成负数（负数会让 next_try_at 落到过去 ⇒ 退避静默失效）
    assert_eq!(policy.delay_secs(i64::MAX), 300);
}

#[test]
fn next_try_at_follows_the_policy_curve() {
    // ⚠️ 这条与 `backoff_doubles_with_each_failure` 的分工：
    //    那条验算术，这条验「SQL 里真的用上了那个算术」。
    let db = fresh();
    let mid = one_msg(&db, "ade@legion.local");

    // ⚠️ 顺序不能反：`pack()` 把 `attempts` **快照**进 `PendingItem`，
    //    `mark_failed` 用的是快照里的值。先 pack 再改库 ⇒ 它看到的还是 0，
    //    这条就会按「第 1 次失败」去算 60 秒而假绿/假红。
    set_attempts(&db, &mid, "ade@legion.local", 3); // 这次是第 4 次 ⇒ 480 秒
    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    assert_eq!(p.items[0].attempts, 3, "快照里应该是 3");
    mark_failed(&db, &p, "第 4 次", &RetryPolicy::default()).unwrap();

    let at = |secs: i64| legion_mail::id::after(secs);
    assert!(
        pending_at(&db, &a("ade@legion.local"), &at(470), 10)
            .unwrap()
            .is_empty(),
        "第 4 次失败该等 480 秒，470 秒时还没到点"
    );
    assert_eq!(
        pending_at(&db, &a("ade@legion.local"), &at(490), 10)
            .unwrap()
            .len(),
        1,
        "480 秒过后必须能重新挑出来"
    );
}
