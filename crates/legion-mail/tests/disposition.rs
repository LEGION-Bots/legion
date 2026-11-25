//! 投递网关（#817 §2.9）的验收：无线电原语落在**字段**上，不靠 agent 记得说。
//!
//! 这一刀要钉死的只有一件事：**谁被叫醒**。
//!
//! | 判据 | 错了会怎样 |
//! |---|---|
//! | 首发 ⇒ `reply` | 一封 cc 给多人的通知谁都不醒（静默丢信号） |
//! | 回信只 cc ⇒ `ack` | 一个「抄送知会」把所有人叫醒（噪音 + 账单） |
//! | `over` 不关串 | `over` 和 `out` 混用 ⇒ 对话被提前掐死 |
//! | `out` 关串 | 关了还能继续叫人 ⇒ `out` 形同虚设 |
//! | 落进已关的串要**看得见** | 人以为信发了，实际没人被叫醒 |

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::post::{
    post, BodyStorage, Disposition, NewMessage, NewRecipient, PostError, Role,
};
use legion_mail::schema::migrate;

fn fresh() -> Db {
    let db = Db::open_in_memory().unwrap();
    migrate(&db).unwrap();
    db
}

fn a(s: &str) -> Address {
    Address::parse(s).expect("测试里的地址必须合法")
}

fn msg(from: &str, recipients: Vec<NewRecipient>) -> NewMessage {
    let mut m =
        NewMessage::internal_in(Channel::Local(Channel::LEGION.to_string()), a(from), "标题");
    m.body_text = Some("正文".to_string());
    m.recipients = recipients;
    m
}

fn one_to(from: &str, to: &str) -> NewMessage {
    msg(from, vec![NewRecipient::to(a(to))])
}

/// 回信：`in_reply_to` 指向父信。
fn reply_to(from: &str, recipients: Vec<NewRecipient>, parent: &str) -> NewMessage {
    let mut m = msg(from, recipients);
    m.in_reply_to = Some(parent.to_string());
    m
}

fn state_of(db: &Db, thread_id: &str) -> (String, bool) {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT state, closed_at IS NOT NULL FROM mail_thread WHERE id = ?1",
            [thread_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .unwrap()
}

// ─────────────────── 结构推导（agent 什么都不用做） ───────────────────

#[test]
fn first_contact_wakes_even_if_only_cc() {
    // ⚠️ 这一条是「首发 ⇒ reply」的存在理由。
    //    没有它，一封 cc 给五个人的通知会被判成 ack，谁都不被叫醒。
    let db = fresh();
    let out = post(
        &db,
        msg(
            "xiaoyue@legion.local",
            vec![
                NewRecipient::cc(a("ade@legion.local")),
                NewRecipient::cc(a("er@legion.local")),
            ],
        ),
    )
    .unwrap();

    assert_eq!(out.disposition, Disposition::Reply);
    assert!(out.disposition.wakes_recipient());
    assert!(out.thread_created);
}

#[test]
fn reply_with_to_wakes() {
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();

    let out = post(
        &db,
        reply_to(
            "xiaoyue@legion.local",
            vec![NewRecipient::to(a("ade@legion.local"))],
            &parent.message_id,
        ),
    )
    .unwrap();

    assert_eq!(out.disposition, Disposition::Reply);
}

#[test]
fn reply_with_only_cc_is_ack() {
    // 「抄送知会」—— 落库、不叫人。这是 ack 唯一的存在理由。
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();

    let out = post(
        &db,
        reply_to(
            "xiaoyue@legion.local",
            vec![NewRecipient::cc(a("ade@legion.local"))],
            &parent.message_id,
        ),
    )
    .unwrap();

    assert_eq!(out.disposition, Disposition::Ack);
    assert!(!out.disposition.wakes_recipient());
}

#[test]
fn reply_with_only_bcc_is_ack_too() {
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();

    let out = post(
        &db,
        reply_to(
            "xiaoyue@legion.local",
            vec![NewRecipient::bcc(a("ade@legion.local"))],
            &parent.message_id,
        ),
    )
    .unwrap();

    assert_eq!(out.disposition, Disposition::Ack);
}

// ─────────────────── 显式字段覆盖推导 ───────────────────

#[test]
fn explicit_ack_on_first_contact_is_respected() {
    // agent 自己说了 ack，就按它说的 —— 推导只是缺省值，不是裁决。
    let db = fresh();
    let mut m = one_to("xiaoyue@legion.local", "ade@legion.local");
    m.disposition = Some(Disposition::Ack);

    let out = post(&db, m).unwrap();
    assert_eq!(out.disposition, Disposition::Ack);
}

#[test]
fn explicit_over_wins_over_derivation() {
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();

    let mut m = reply_to(
        "xiaoyue@legion.local",
        vec![NewRecipient::to(a("ade@legion.local"))],
        &parent.message_id,
    );
    // 推导本来会算出 reply（有 to），显式 over 覆盖它
    m.disposition = Some(Disposition::Over);

    let out = post(&db, m).unwrap();
    assert_eq!(out.disposition, Disposition::Over);
    assert!(!out.disposition.wakes_recipient());
}

// ─────────────────── over vs out：混用即通信事故 ───────────────────

#[test]
fn over_does_not_close_the_thread() {
    // ⚠️ over = 交还话筒，对话还在。关了串就是「对话被提前掐死」。
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();

    let mut m = reply_to(
        "xiaoyue@legion.local",
        vec![NewRecipient::to(a("ade@legion.local"))],
        &parent.message_id,
    );
    m.disposition = Some(Disposition::Over);
    let out = post(&db, m).unwrap();

    assert!(!out.closed_thread_now);
    let (state, _) = state_of(&db, &out.thread_id);
    assert_eq!(state, "open", "over 不该关串");
}

#[test]
fn out_closes_the_thread() {
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();

    let mut m = reply_to(
        "xiaoyue@legion.local",
        vec![NewRecipient::to(a("ade@legion.local"))],
        &parent.message_id,
    );
    m.disposition = Some(Disposition::Out);
    let out = post(&db, m).unwrap();

    assert!(out.closed_thread_now);
    let (state, has_closed_at) = state_of(&db, &out.thread_id);
    assert_eq!(state, "closed");
    assert!(has_closed_at, "关了串必须记下 closed_at");
}

#[test]
fn over_without_parent_is_rejected() {
    // 没有父信就没有话筒可交还 —— 允许它等于允许一个凭空的「我说完了」。
    let db = fresh();
    let mut m = one_to("xiaoyue@legion.local", "ade@legion.local");
    m.disposition = Some(Disposition::Over);

    match post(&db, m) {
        Err(PostError::OverWithoutParent) => {}
        other => panic!("期望 OverWithoutParent，实际 {other:?}"),
    }
    // 而且什么都没落库
    assert_eq!(
        db.with(
            |c| Ok(c.query_row("SELECT count(*) FROM mail_message", [], |r| r
                .get::<_, i64>(0))?)
        )
        .unwrap(),
        0
    );
}

#[test]
fn out_without_parent_is_allowed() {
    // out 不限制：我可以主动把一条刚开的线关掉（比如发现发错了）。
    let db = fresh();
    let mut m = one_to("xiaoyue@legion.local", "ade@legion.local");
    m.disposition = Some(Disposition::Out);

    let out = post(&db, m).unwrap();
    assert!(out.closed_thread_now);
    let (state, _) = state_of(&db, &out.thread_id);
    assert_eq!(state, "closed");
}

// ─────────────────── 落进已关的串 ───────────────────

#[test]
fn message_into_closed_thread_lands_but_is_flagged() {
    // ⚠️ 不报错（adapter 拉来的信必须落库，报错就是丢信），
    //    但必须**看得见** —— 否则「以为发了、实际没人被叫醒」是静默的。
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();

    let mut close = reply_to(
        "xiaoyue@legion.local",
        vec![NewRecipient::to(a("ade@legion.local"))],
        &parent.message_id,
    );
    close.disposition = Some(Disposition::Out);
    let closed = post(&db, close).unwrap();
    assert!(closed.closed_thread_now);

    // 再来一封回信，落进同一条已经关掉的串
    let late = post(
        &db,
        reply_to(
            "ade@legion.local",
            vec![NewRecipient::to(a("xiaoyue@legion.local"))],
            &parent.message_id,
        ),
    )
    .unwrap();

    assert!(late.inserted, "信必须落库，不能丢");
    assert!(late.landed_in_closed_thread, "落进已关的串必须报出来");
    assert_eq!(late.thread_id, closed.thread_id);
    // 串不会被这封信重新打开
    let (state, _) = state_of(&db, &late.thread_id);
    assert_eq!(state, "closed", "不许自动重开 —— 重开等于 out 从来没生效");
}

#[test]
fn normal_thread_is_not_flagged_as_closed() {
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();
    let out = post(
        &db,
        reply_to(
            "xiaoyue@legion.local",
            vec![NewRecipient::to(a("ade@legion.local"))],
            &parent.message_id,
        ),
    )
    .unwrap();

    assert!(!out.landed_in_closed_thread);
    assert!(!out.closed_thread_now);
}

// ─────────────────── 幂等：读库不重推 ───────────────────

#[test]
fn idempotent_hit_reports_the_stored_disposition_not_a_fresh_guess() {
    // ⚠️ 幂等命中时若「重新推导」，同一封信两次返回可能不一致 —— 两套结果迟早漂。
    let db = fresh();
    let mut m = one_to("xiaoyue@legion.local", "ade@legion.local");
    m.external_id = Some("ext-1".to_string());
    m.disposition = Some(Disposition::Ack);
    let first = post(&db, m).unwrap();
    assert_eq!(first.disposition, Disposition::Ack);

    // 同 external_id 再来一次，这次显式说要 reply —— 也不该改事实
    let mut again = one_to("xiaoyue@legion.local", "ade@legion.local");
    again.external_id = Some("ext-1".to_string());
    again.disposition = Some(Disposition::Reply);
    let second = post(&db, again).unwrap();

    assert!(!second.inserted, "幂等命中");
    assert_eq!(
        second.disposition,
        Disposition::Ack,
        "幂等命中要报库里的事实，不是这一次的输入"
    );
    assert_eq!(second.message_id, first.message_id);
}

// ─────────────────── 枚举自身的语义 ───────────────────

#[test]
fn only_reply_wakes_and_only_out_closes() {
    assert!(Disposition::Reply.wakes_recipient());
    assert!(!Disposition::Ack.wakes_recipient());
    assert!(!Disposition::Over.wakes_recipient());
    assert!(!Disposition::Out.wakes_recipient());

    assert!(!Disposition::Reply.closes_thread());
    assert!(!Disposition::Ack.closes_thread());
    assert!(!Disposition::Over.closes_thread());
    assert!(Disposition::Out.closes_thread());
}

#[test]
fn unknown_disposition_in_db_is_an_error_not_a_default() {
    // 脏数据不能自动开闸。
    assert_eq!(Disposition::parse("reply"), Some(Disposition::Reply));
    assert_eq!(Disposition::parse("nonsense"), None);
    assert_eq!(Disposition::parse(""), None);
}

#[test]
fn reply_still_needs_inline_body() {
    // 顺手确认这一刀没把既有判据撞坏（出站必须 inline 那条）。
    let db = fresh();
    let mut m = one_to("xiaoyue@legion.local", "ade@legion.local");
    m.body_storage = BodyStorage::Ref;
    m.body_text = None;
    m.body_ref = Some("gitea:issue:1".to_string());
    m.direction = legion_mail::post::Direction::Out;

    match post(&db, m) {
        Err(PostError::OutboundMustBeInline) => {}
        other => panic!("期望 OutboundMustBeInline，实际 {other:?}"),
    }
}

// 让 Role 的引用不被编译器当成未使用（构造器用的是 to/cc/bcc 快捷方法）
#[test]
fn role_shortcuts_match_their_role() {
    assert_eq!(NewRecipient::to(a("x@legion.local")).role, Role::To);
    assert_eq!(NewRecipient::cc(a("x@legion.local")).role, Role::Cc);
    assert_eq!(NewRecipient::bcc(a("x@legion.local")).role, Role::Bcc);
}

// ─────────────── 泵必须真的读这个字段 ───────────────
//
// ⚠️ 光把 disposition 落库不算投递网关 ——「字段有了、测试绿了、行为没变」
//    正是我们一直在防的假成功。下面四条验的是**泵的入口**。

use legion_mail::deliver::{mark_delivered_at, pack, who_has_mail};

const T0: &str = "2026-11-25T00:00:00Z";

#[test]
fn ack_mail_does_not_wake_its_recipient() {
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();

    // 先把父信投掉，免得它把「有信」这件事算进结果
    let p = pack(&db, &a("xiaoyue@legion.local"), T0, 10).unwrap();
    mark_delivered_at(&db, &p, 0).unwrap();

    // 回信只 cc ⇒ ack
    let out = post(
        &db,
        reply_to(
            "xiaoyue@legion.local",
            vec![NewRecipient::cc(a("ade@legion.local"))],
            &parent.message_id,
        ),
    )
    .unwrap();
    assert_eq!(out.disposition, Disposition::Ack);

    let woken = who_has_mail(&db, T0).unwrap();
    assert!(
        !woken.iter().any(|x| x.key() == "ade@legion.local"),
        "ack 不该把人叫醒，实际醒了：{woken:?}"
    );
}

#[test]
fn ack_mail_is_never_packed() {
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();
    let p = pack(&db, &a("xiaoyue@legion.local"), T0, 10).unwrap();
    mark_delivered_at(&db, &p, 0).unwrap();

    post(
        &db,
        reply_to(
            "xiaoyue@legion.local",
            vec![NewRecipient::cc(a("ade@legion.local"))],
            &parent.message_id,
        ),
    )
    .unwrap();

    let p = pack(&db, &a("ade@legion.local"), T0, 10).unwrap();
    assert!(
        p.items.is_empty(),
        "ack 的信不该进包，实际 {}",
        p.items.len()
    );
}

#[test]
fn closing_a_thread_stops_waking_everyone_in_it() {
    // out 之后，同一条串里再来一封 reply 也不唤醒 —— 否则 out 形同虚设。
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();
    let p = pack(&db, &a("xiaoyue@legion.local"), T0, 10).unwrap();
    mark_delivered_at(&db, &p, 0).unwrap();

    let mut close = reply_to(
        "xiaoyue@legion.local",
        vec![NewRecipient::to(a("ade@legion.local"))],
        &parent.message_id,
    );
    close.disposition = Some(Disposition::Out);
    post(&db, close).unwrap();

    let late = post(
        &db,
        reply_to(
            "ade@legion.local",
            vec![NewRecipient::to(a("xiaoyue@legion.local"))],
            &parent.message_id,
        ),
    )
    .unwrap();
    assert_eq!(late.disposition, Disposition::Reply, "这封自己算 reply");
    assert!(late.landed_in_closed_thread, "但它落进了关掉的串");

    let woken = who_has_mail(&db, T0).unwrap();
    assert!(
        !woken.iter().any(|x| x.key() == "xiaoyue@legion.local"),
        "串关了就不该再叫醒里面的人"
    );
    let p = pack(&db, &a("xiaoyue@legion.local"), T0, 10).unwrap();
    assert!(p.items.is_empty(), "关掉的串里的信不该进包");
}

#[test]
fn reply_mail_still_wakes_and_packs() {
    // 反向确认：别把闸门焊死了。
    let db = fresh();
    post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();
    let woken = who_has_mail(&db, T0).unwrap();
    assert!(woken.iter().any(|x| x.key() == "xiaoyue@legion.local"));
    let p = pack(&db, &a("xiaoyue@legion.local"), T0, 10).unwrap();
    assert_eq!(p.items.len(), 1);
}

#[test]
fn public_addresses_never_enter_the_pump_roster() {
    // ⚠️ 给 shiguan@qq.com 发一封信，那行也是 queued —— 但它该由 email adapter 投。
    //    泵去碰它只会每 60 秒失败一次、永远失败，而日志里看起来像「这封信投不出去」。
    let db = fresh();
    post(&db, one_to("xiaoyue@legion.local", "shiguan@qq.com")).unwrap();
    post(&db, one_to("xiaoyue@legion.local", "er@weixin.local")).unwrap();

    let woken = who_has_mail(&db, T0).unwrap();
    assert!(
        woken.is_empty(),
        "外通道地址不该进泵名单，实际：{:?}",
        woken.iter().map(|x| x.key()).collect::<Vec<_>>()
    );
}

#[test]
fn public_mail_still_lands_in_the_db() {
    // 闸门只影响「谁被叫醒」，不影响「信落没落库」——别把信弄丢了。
    let db = fresh();
    post(&db, one_to("xiaoyue@legion.local", "shiguan@qq.com")).unwrap();
    let n: i64 = db
        .with(|c| Ok(c.query_row("SELECT count(*) FROM mail_recipient", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 1);
}
