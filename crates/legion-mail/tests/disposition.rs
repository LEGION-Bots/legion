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

/// ⚠️ 这条测试**曾经叫** `only_reply_wakes_and_only_out_closes`，
/// 守的是「只有 reply 叫醒」—— 那条规则已被删掉（所有信都叫醒）。
///
/// 拆开之后只留 `closes_thread()` 这半：串关闭**还真的在生效**
/// （`post.rs:726` 写 `mail_thread.state`）。
///
/// `wakes_recipient()` 连同它的断言一起删了，不是改名 ——
/// 断言 `assert!(!Disposition::Ack.wakes_recipient())` 留在仓库里，
/// 后来的读者会以为「ack 不叫醒」，而那已经是假话了。
#[test]
fn only_out_closes_the_thread() {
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
// ⚠️ 2026-11-25：下面这几条**反过来了**。
//    上一版验的是「`disposition` 能拦住投递」（那时它就是网关）；
//    现在验的是「`disposition` 拦不住投递，只剩记录」。同一条判据的两个方向，
//    都值得守：谁把过滤加回去（或偷偷删掉），这里就得红。
//
//    别把这几条当「蹲着实现改测试」：新断言验的是一条**新的**事实
//    —— `who_has_mail` / `pack` 里现在一个 `disposition` 字面量都没有。

use legion_mail::deliver::{mark_delivered_at, pack, who_has_mail};

const T0: &str = "2026-11-25T00:00:00Z";

#[test]
fn ack_mail_wakes_its_recipient_too() {
    // `ack` 照样叫醒人 —— `disposition` 只是一条记录，不是投递开关。
    //
    // ⚠️ 上一版这条叫 `ack_mail_does_not_wake_its_recipient`，守的是
    //    「ack 不进唤醒名单」。那条规则已经删了：叫不叫醒不是信里那个字段说了算。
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
    // ⭐ 值照记 —— 这条没变
    assert_eq!(out.disposition, Disposition::Ack, "`ack` 这个值还得写上");

    let woken = who_has_mail(&db, T0).unwrap();
    assert!(
        woken.iter().any(|x| x.key() == "ade@legion.local"),
        "ack 也必须进唤醒名单（叫不叫醒不由 disposition 决定），实际醒了：{woken:?}"
    );
}

#[test]
fn ack_mail_is_packed_too() {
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
    assert_eq!(p.items.len(), 1, "ack 的信也必须进包（不靠字段拦）");
}

#[test]
fn closing_a_thread_does_not_stop_waking() {
    // `out` 只把串标成「已结束」，**不再影响投递** —— 否则就是又一次
    // 让一个字段替收件人决定「你能不能被叫醒」。
    //
    // ⚠️ 上一版这条叫 `closing_a_thread_stops_waking_everyone_in_it`。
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
    // ⭐ 串状态照记 —— 这条没变
    assert!(
        late.landed_in_closed_thread,
        "但它落进了关掉的串（记录仍然写上）"
    );

    let woken = who_has_mail(&db, T0).unwrap();
    assert!(
        woken.iter().any(|x| x.key() == "xiaoyue@legion.local"),
        "关掉的串里**照样**要叫醒人：{woken:?}"
    );
    let p = pack(&db, &a("xiaoyue@legion.local"), T0, 10).unwrap();
    assert_eq!(p.items.len(), 1, "关掉的串里的信**照样**进包");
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
