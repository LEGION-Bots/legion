//! 被拒的信要留痕（`mail_rejected`，`schema::V10`）—— #1091 §三 1。
//!
//! # 这一组在守什么
//!
//! `post()` 在 `hop > HOP_MAX` 时**整封不落库**是对的（报错比静默降级好）。
//! 但它把「这件事发生过」的唯一证据丢在了那一次调用的返回值里 ——
//! 发信人隔一轮就忘了，收信人那边看到的是「他没回我」。
//!
//! 所以本 PR 加一张表记一笔。而加这个动作本身带三个风险，每个都要有判据：
//!
//! | 风险 | 判据 |
//! |---|---|
//! | 留痕失败把 `HopExceeded` 换成了别的错误 | `被拒之后返回的仍然是_hop_exceeded 而不是别的东西` |
//! | 「留痕」被做成「顺手落库」，反转了原设计 | `被拒的信不会出现在_mail_message_里` |
//! | 数错人（把别人被拒的算给我 / 把自己的漏掉） | `只数自己的_别人的被拒信看不见` |
//!
//! 另外「正常信不能出现在这张表里」是单子明写的负对照 —— 没有它，
//! 「有 1 封没发出去」和「有 3 封没发出去」在实现上分不开。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::post::{post, NewRecipient, PostError, PostOrigin, HOP_MAX, REJECT_HOP_EXCEEDED};
use legion_mail::read::{rejected, rejected_count, ReadError};
use legion_mail::schema::migrate;

fn fresh() -> Db {
    let db = Db::open_in_memory().unwrap();
    migrate(&db).unwrap();
    db
}

fn a(s: &str) -> Address {
    Address::parse(s).expect("测试里的地址必须合法")
}

fn msg(from: &str, to: &str, subject: &str, origin: PostOrigin) -> legion_mail::NewMessage {
    let mut m = legion_mail::NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a(from),
        subject,
    );
    m.body_text = Some(format!("{subject} 的正文"));
    m.recipients = vec![NewRecipient::to(a(to))];
    m.origin = origin;
    m
}

/// 造一条深度为 `depth` 的链，返回链尾那封信的 id。
///
/// `depth = 0` 用 `Fresh`（链根），之后每一跳都是 `Woken([上一封])`，
/// 所以 `depth` 就是那封信的 `hop`。
fn chain_to(db: &Db, depth: i64) -> String {
    let first = post(
        db,
        msg(
            "xiaoyue@legion.local",
            "ade@legion.local",
            "链根",
            PostOrigin::Fresh,
        ),
    )
    .unwrap();
    assert_eq!(first.hop, 0);
    let mut last = first.message_id;
    for i in 1..=depth {
        let out = post(
            db,
            msg(
                "ade@legion.local",
                "xiaoyue@legion.local",
                &format!("第 {i} 跳"),
                PostOrigin::Woken {
                    message_ids: vec![last.clone()],
                },
            ),
        )
        .unwrap();
        assert_eq!(out.hop, i, "第 {i} 跳的深度该是 {i}");
        last = out.message_id;
    }
    last
}

fn count(db: &Db, sql: &str) -> i64 {
    db.with(|c| Ok(c.query_row(sql, [], |r| r.get(0))?))
        .unwrap()
}

// ─────────────────── 正对照：被拒之后查得到 ───────────────────

#[test]
fn 被拒之后留了一行_且内容对得上() {
    let db = fresh();
    // 造到 HOP_MAX（这一封能发出去），再往下一跳就该被拒
    let tail = chain_to(&db, HOP_MAX);

    let too_deep = msg(
        "ade@legion.local",
        "xiaoyue@legion.local",
        "这一封发不出去",
        PostOrigin::Woken {
            message_ids: vec![tail],
        },
    );
    let err = post(&db, too_deep).expect_err("超过上限必须被拒");
    let (hop, max) = match err {
        PostError::HopExceeded { hop, max } => (hop, max),
        other => panic!("要的是 HopExceeded，拿到 {other:?}"),
    };
    assert_eq!(hop, HOP_MAX + 1, "被拒的那一跳该是 HOP_MAX + 1");
    assert_eq!(max, HOP_MAX);

    let rows = rejected(&db, &a("ade@legion.local"), 10).expect("查被拒的信不该失败");
    assert_eq!(rows.len(), 1, "被拒了一封就该只有一行");
    let r = &rows[0];
    assert_eq!(r.subject, "这一封发不出去");
    assert_eq!(
        r.body_text.as_deref(),
        Some("这一封发不出去 的正文"),
        "正文要存下来 —— 单子那两封「永久消失」丢的是内容，不是计数"
    );
    assert_eq!(r.hop, HOP_MAX + 1);
    assert_eq!(r.max_hop, HOP_MAX);
    // ⚠️ **必须写字面量，不能用 `REJECT_HOP_EXCEEDED` 常量。**
    //    第一版用的是常量，它写的人读的人都是同一个 —— 把常量的值改成
    //    "hop_exceeded_typo" 测试**仍然全绿**（变异 M2 实测）。
    //    这个串是对外契约（库里存的值、将来手写 SQL 查的人靠它），
    //    不是实现细节；拿被测常量做断言等于自己跟自己比。
    assert_eq!(r.reason, "hop_exceeded");
    assert_eq!(
        r.recipients,
        vec![("xiaoyue@legion.local".to_string(), "to".to_string())],
        "要记得住当初想发给谁，否则重发还得问一遍"
    );
}

#[test]
fn 被拒之后_count_是_1() {
    let db = fresh();
    let tail = chain_to(&db, HOP_MAX);
    let _ = post(
        &db,
        msg(
            "ade@legion.local",
            "xiaoyue@legion.local",
            "发不出去",
            PostOrigin::Woken {
                message_ids: vec![tail],
            },
        ),
    );
    assert_eq!(
        rejected_count(&db, &a("ade@legion.local")).unwrap(),
        1,
        "被拒一封，计数就是 1"
    );
}

// ─────────────────── 负对照：正常信不能进这张表 ───────────────────

#[test]
fn 正常发出的信不会出现在被拒里() {
    let db = fresh();
    // 先造一整条成功的链（hop 0..=HOP_MAX 都是正常发出去的）
    let tail = chain_to(&db, HOP_MAX);
    // 再让一封超限的被拒
    let _ = post(
        &db,
        msg(
            "ade@legion.local",
            "xiaoyue@legion.local",
            "只有这一封该被记",
            PostOrigin::Woken {
                message_ids: vec![tail],
            },
        ),
    );

    let rows = rejected(&db, &a("ade@legion.local"), 50).unwrap();
    assert_eq!(
        rows.len(),
        1,
        "链上那 {} 封正常信一封都不该进来；进来的只能是真被拒的那一封",
        HOP_MAX + 1
    );
    assert_eq!(rows[0].subject, "只有这一封该被记");
}

// ─────────────────── 防回归 1：主错误不许被吃掉 ───────────────────

#[test]
fn 被拒之后返回的仍然是_hop_exceeded_而不是别的东西() {
    let db = fresh();
    let tail = chain_to(&db, HOP_MAX);
    let err = post(
        &db,
        msg(
            "ade@legion.local",
            "xiaoyue@legion.local",
            "错误类型不许变",
            PostOrigin::Woken {
                message_ids: vec![tail],
            },
        ),
    )
    .expect_err("必须被拒");

    // ⚠️ 这条是本 PR 最容易做坏的地方：留痕要是返回 Result 并 `?` 上去，
    //    「超过上限」就会变成「库出错了」—— 信照样没发出去，而错误信息
    //    指向了一个错的地方。只断言 is_err() 抓不住这个，必须断到变体。
    assert!(
        matches!(err, PostError::HopExceeded { .. }),
        "被拒的错误必须还是 HopExceeded，拿到 {err:?}"
    );
}

// ─────────────────── 防回归 2：整封仍然不落库 ───────────────────

#[test]
fn 被拒的信不会出现在_mail_message_里() {
    let db = fresh();
    let tail = chain_to(&db, HOP_MAX);
    let before = count(&db, "SELECT COUNT(*) FROM mail_message");
    let before_threads = count(&db, "SELECT COUNT(*) FROM mail_thread");

    let _ = post(
        &db,
        msg(
            "ade@legion.local",
            "xiaoyue@legion.local",
            "不许落库",
            PostOrigin::Woken {
                message_ids: vec![tail],
            },
        ),
    );

    // ⚠️ 这是原设计的核心决定：深度判定放在归串**之前**，到顶时不留空 thread。
    //    「留痕」要是被理解成「顺便落库」，这条会红。
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM mail_message"),
        before,
        "被拒的信不能进 mail_message"
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM mail_thread"),
        before_threads,
        "也不能为它造一条空 thread"
    );
    // 但它确实被记下来了 —— 上面那两条「没落库」不是靠「什么都没做」通过的
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM mail_rejected"),
        1,
        "没落库 / 也没留痕 = 什么都没记，那是本 PR 之前的状态"
    );
}

// ─────────────────── 只数自己的 ───────────────────

#[test]
fn 只数自己的_别人的被拒信看不见() {
    let db = fresh();
    let tail = chain_to(&db, HOP_MAX);

    // ade 被拒一封
    let _ = post(
        &db,
        msg(
            "ade@legion.local",
            "xiaoyue@legion.local",
            "ade 的被拒信",
            PostOrigin::Woken {
                message_ids: vec![tail.clone()],
            },
        ),
    );
    // xiaoyue 也被拒一封（同一个父信，深度一样超）
    let _ = post(
        &db,
        msg(
            "xiaoyue@legion.local",
            "ade@legion.local",
            "xiaoyue 的被拒信",
            PostOrigin::Woken {
                message_ids: vec![tail],
            },
        ),
    );

    assert_eq!(
        rejected_count(&db, &a("ade@legion.local")).unwrap(),
        1,
        "ade 只该看见自己那一封"
    );
    assert_eq!(
        rejected_count(&db, &a("xiaoyue@legion.local")).unwrap(),
        1,
        "xiaoyue 只该看见自己那一封"
    );
    let rows = rejected(&db, &a("ade@legion.local"), 50).unwrap();
    assert_eq!(rows[0].subject, "ade 的被拒信");
}

// ─────────────────── 新库就是 v10，且表在 ───────────────────

#[test]
fn 迁移到最新版之后_被拒表存在且为空() {
    let db = fresh();
    assert_eq!(
        db.schema_version(legion_mail::schema::MODULE).unwrap(),
        legion_mail::schema::SCHEMA_VERSION
    );
    // ⚠️ 表存在这件事要真查一下，不能靠「迁移没报错」推 ——
    //    CREATE TABLE 写在 `execute_batch` 里，拼错一个标识符也可能不报。
    assert_eq!(count(&db, "SELECT COUNT(*) FROM mail_rejected"), 0);
}

#[test]
fn 常量兜的就是那个对外契约的串() {
    // ⭐ 这一条是从变异 M2 买回来的。
    //
    // 上面那条断言用的是字面量 `"hop_exceeded"`（契约）；写入用的是常量。
    // 两边都各自固定住了，但**它们之间**还没有东西看着：改常量不会让任何
    // 测试红（写入和读取都用常量），只有手写 SQL 查库的人会发现对不上。
    // 这一条把两者钉在一起。
    assert_eq!(
        REJECT_HOP_EXCEEDED, "hop_exceeded",
        "常量改名就要同步改这里和文档 —— 库里已经存在的老行不会跟着变"
    );
}

#[test]
fn 收件人_json_解析不了要报错而不是回到空数组() {
    // ⚠️ 用真实表把一个坏值塞进去，走 `rejected()` 的解析路径。
    //    断言在**错误变体**上：回落成空数组的话这里会 Ok 且 recipients 为空，
    //    而「收件人是空」和「收件人解析不出来」在调用点长得一样。
    let db = fresh();
    db.with(|c| {
        c.execute(
            "INSERT INTO mail_rejected
               (id, from_addr, recipients, subject, body_text, hop, max_hop, reason, created_at)
             VALUES ('r_bad','ade@legion.local','{不是 JSON','坏行',NULL,4,3,'hop_exceeded','2026-11-30T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    match rejected(&db, &a("ade@legion.local"), 10) {
        Err(ReadError::BadRejected(raw)) => {
            assert_eq!(raw, "{不是 JSON", "错误里要带上原来那个坏值，排障才有抓手")
        }
        other => panic!("要的是 BadRejected，拿到 {other:?}"),
    }
}
