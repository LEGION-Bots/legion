//! 0-5a 投递的验收 —— **重点是「交出去」和「记上账」能分开**。
//!
//! 这些测试只碰 `legion-mail` 的公开 API，**不起 legion、不认识任何宿主**。
//! 那正是「邮局能独立测」这条判据的落点：泵怎么叫醒 agent 不在这里验，
//! 这里只验「这一批该投谁、投完账对不对」。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::deliver::{mark_delivered, mark_failed, pack, DeliverError};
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
    assert_eq!(mark_failed(&db, &p, "不该发生", 60).unwrap(), 0);
}

// ─────────────────── mark_failed + 退避 ───────────────────

#[test]
fn mark_failed_keeps_it_queued_and_sets_backoff() {
    let db = fresh();
    let mid = one_msg(&db, "ade@legion.local");

    let p = pack(&db, &a("ade@legion.local"), &legion_mail::now(), 10).unwrap();
    assert_eq!(mark_failed(&db, &p, "宿主没接住", 60).unwrap(), 1);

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
    mark_failed(&db, &p, "第一次没接住", 0).unwrap(); // 0 秒退避 = 可以立刻重试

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
    match mark_failed(&db, &p, "另一个泵的失败", 60) {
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
    mark_failed(&db, &p, "负退避", -3600).unwrap();
    assert_eq!(
        pending(&db, &a("ade@legion.local"), 10).unwrap().len(),
        1,
        "负退避必须等价于「立刻可重试」，而不是写一个过去的时刻"
    );
}
