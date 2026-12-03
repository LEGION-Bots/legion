//! 投递网关（#817 §2.9）的验收：**谁被叫醒**。
//!
//! # 这个文件以前叫 `disposition.rs`
//!
//! 它原来守的是「无线电原语落在字段上」那一套：`reply` / `ack` / `over` / `out`
//! 四个值决定叫不叫醒、关不关串。那套规则在 #1031 被判定为**错的** ——
//! 要不要唤醒是邮局的事，不是信里一个字段说了算。字段本身在 #1032 删掉了。
//!
//! 删掉的是那些**没有对象**的判据（`ack` 推导、`over` 不关串、`out` 关串、
//! 落进已关的串、脏 `disposition` 报错）。留下的是**真的在起作用**的那些：
//!
//! | 判据 | 错了会怎样 |
//! |---|---|
//! | 首发只 `cc` 也要叫醒 | 一封 cc 给多人的通知谁都不醒（静默丢信号） |
//! | 只 `cc` 的回信也要叫醒、也要进包 | 「抄送知会」= 静默丢掉，对方永远不知道 |
//! | 外通道地址不进泵名单 | 泵每 60 秒失败一次、永远失败，日志像「投不出去」 |
//! | 外通道的信照样落库 | 闸门不该把信弄丢 |
//!
//! ⚠️ 别名：删掉 `disposition` 之后，**「不叫醒」这个选项不存在了**。
//! 想表达「不用回我」，用 `expects_reply: false`（那个字段只管声明，不管投递）。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::post::{post, BodyStorage, Direction, NewMessage, NewRecipient, PostError, Role};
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

// ─────────────────── 结构（agent 什么都不用做） ───────────────────

#[test]
fn first_contact_with_only_cc_still_wakes() {
    // ⚠️ 一封 `cc` 给两个人的**首发**通知，语义是「我找你们有事」——
    //    `cc` 只是「顺便告诉你」。要是按回信的直觉判成「抄送、别叫人」，
    //    谁都不被叫醒，而这件事**两个方向都看不见**。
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

    assert!(out.thread_created);

    let woken = legion_mail::deliver::who_has_mail(&db, "2026-11-25T00:00:00Z").unwrap();
    for who in ["ade@legion.local", "er@legion.local"] {
        assert!(
            woken.iter().any(|x| x.key() == who),
            "首发只 cc 也必须叫醒 {who}，实际醒了：{woken:?}"
        );
    }
}

#[test]
fn reply_with_to_wakes() {
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();

    post(
        &db,
        reply_to(
            "xiaoyue@legion.local",
            vec![NewRecipient::to(a("ade@legion.local"))],
            &parent.message_id,
        ),
    )
    .unwrap();

    let woken = legion_mail::deliver::who_has_mail(&db, "2026-11-25T00:00:00Z").unwrap();
    assert!(woken.iter().any(|x| x.key() == "ade@legion.local"));
}

#[test]
fn reply_still_needs_inline_body() {
    // 顺手确认这一刀没把既有判据撞坏（出站必须 inline 那条）。
    let db = fresh();
    let mut m = one_to("xiaoyue@legion.local", "ade@legion.local");
    m.body_storage = BodyStorage::Ref;
    m.body_text = None;
    m.body_ref = Some("gitea:issue:1".to_string());
    m.direction = Direction::Out;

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

// ─────────────── 泵必须真的叫醒／打包「所有」信 ───────────────
//
// ⚠️ 2026-11-25：下面这几条**反过来了**。
//    上一版验的是「`disposition` 能拦住投递」（那时它就是网关）；
//    现在验的是「没有任何东西能拦住投递」。
//    #1032 之后连那个字段都没有了 —— 判据还在，只是「拦它的东西」从
//    「一个值为 ack 的字段」变成了「不再存在这样的字段」。
//
//    别把这几条当「蹲着实现改测试」：它们验的是一条**新的事实**
//    —— `who_has_mail` / `pack` 里现在一个 `disposition` 字面量都没有。

use legion_mail::deliver::{mark_delivered_at, pack, who_has_mail};

const T0: &str = "2026-11-25T00:00:00Z";

#[test]
fn cc_only_reply_wakes_its_recipient_too() {
    // 只 `cc` 的回信照样叫醒人 —— 没有「抄送 = 不叫人」这条路了。
    let db = fresh();
    let parent = post(&db, one_to("ade@legion.local", "xiaoyue@legion.local")).unwrap();

    // 先把父信投掉，免得它把「有信」这件事算进结果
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

    let woken = who_has_mail(&db, T0).unwrap();
    assert!(
        woken.iter().any(|x| x.key() == "ade@legion.local"),
        "只 cc 的回信也必须进唤醒名单，实际醒了：{woken:?}"
    );
}

#[test]
fn cc_only_reply_is_packed_too() {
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
    assert_eq!(p.items.len(), 1, "只 cc 的回信也必须进包");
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
