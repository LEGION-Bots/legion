//! 投递状态只读口（#1207）的验收 —— **failed 和 stuck-queued 是两种病**。
//!
//! 这些测试走公开 API（`post()` 落信 → `mark_delivered` / `mark_failed` 推状态
//! → `undelivered()` 读），不绕过被测的那一层。
//!
//! 唯一「手改」的地方是 [`backdate`] 改 `mail_message.created_at` ——
//! 那是**造数据**（模拟一封很久以前落的信），不是绕过被测逻辑：
//! `undelivered` 对 `created_at` 的读法、对 age 的算法、对阈值的判法都没被绕。
//!
//! # 这份测试存在的理由
//!
//! `WHERE last_error IS NOT NULL` 那样的写法能通过「有错的说得出来」，
//! 而 #1206 实测的那一行是 `queued / attempts=0 / last_error=NULL` ——
//! **从来没有人碰过它**。它跟「一切正常」在库里长得一模一样。
//! 所以本文件的重点不是「找到失败的」，是**「找到那个连失败都没发生的」**。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::deliver::{mark_delivered, mark_failed, DeliveryPack, RetryPolicy};
use legion_mail::post::{post, BodyStorage, NewMessage, NewRecipient};
use legion_mail::read::{undelivered, PendingItem, ReadError, UndeliveredKind, UndeliveredRow};
use legion_mail::schema::migrate;

/// 参照时刻 —— **固定值**，不是 `now()`。
///
/// 判据 4「不靠睡」：时钟推进靠造数据，靠这个常量跟 `backdate` 的相对差。
const NOW: &str = "2026-11-29T12:00:00Z";

/// 参照时刻对应的 epoch 秒（跟 `NOW` 必须是同一个时刻 —— 有测试钉住）。
const NOW_SECS: i64 = 1_795_953_600;

/// 默认阈值：180 秒（跟工具层的缺省一致）。
const STUCK: i64 = 180;

fn fresh() -> Db {
    let db = Db::open_in_memory().unwrap();
    migrate(&db).unwrap();
    db
}

fn a(s: &str) -> Address {
    Address::parse(s).expect("测试里的地址必须合法")
}

/// 落一封给 `to` 的信，返回 `message_id`。
fn send(db: &Db, from: &str, to: &str, subject: &str) -> String {
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a(from),
        subject,
    );
    m.body_text = Some("正文".to_string());
    m.body_storage = BodyStorage::Inline;
    m.expects_reply = false;
    m.recipients = vec![NewRecipient::to(a(to))];
    post(db, m).expect("落信失败").message_id
}

/// 把 `created_at` 改成指定时刻（造「很久以前落的信」）。
fn backdate(db: &Db, message_id: &str, ts: &str) {
    db.with(|c| {
        c.execute(
            "UPDATE mail_message SET created_at = ?1 WHERE id = ?2",
            rusqlite::params![ts, message_id],
        )?;
        Ok(())
    })
    .unwrap()
}

/// 造一个只含这一行的 `DeliveryPack` —— 元数据从库里读真实值，不编造。
fn pack_for(db: &Db, message_id: &str, addr: &str) -> DeliveryPack {
    let to = a(addr);
    let item = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT thread_id, subject, from_addr, created_at, channel
                   FROM mail_message WHERE id = ?1",
                rusqlite::params![message_id],
                |r| {
                    let from_raw: String = r.get(2)?;
                    let from = Address::parse(&from_raw).expect("库里的 from_addr 必须合法");
                    let from_trust = if from.domain() == Channel::LEGION_DOMAIN {
                        legion_mail::FromTrust::Local {
                            agent: from.local_part().to_string(),
                        }
                    } else {
                        legion_mail::FromTrust::Unknown
                    };
                    Ok(PendingItem {
                        message_id: message_id.to_string(),
                        thread_id: r.get(0)?,
                        addr: to.clone(),
                        subject: r.get(1)?,
                        // ⚠️ 从库里读，不拿地址推 —— 两者在 `@im.wechat` 上不一样（#1241）
                        channel: r.get(4)?,
                        from,
                        from_trust,
                        created_at: r.get(3)?,
                        attempts: 0,
                        next_try_at: None,
                        last_error: None,
                        expects_reply: false,
                    })
                },
            )?)
        })
        .unwrap();

    DeliveryPack {
        pack_id: legion_mail::new_id("p_"),
        addr: to,
        packed_at: legion_mail::now(),
        items: vec![item],
    }
}

/// 走**生产路径**把这行推成 `delivered`。
fn deliver(db: &Db, message_id: &str, addr: &str) {
    mark_delivered(db, &pack_for(db, message_id, addr)).expect("标记投递失败");
}

/// 走**生产路径**把这行推成 `failed`。
///
/// `max_attempts: 1` ⇒ 第一次失败就到顶、直接转 `failed`（不用真的失败 20 次）。
fn fail(db: &Db, message_id: &str, addr: &str, err: &str) {
    let policy = RetryPolicy {
        max_attempts: 1,
        ..RetryPolicy::default()
    };
    mark_failed(db, &pack_for(db, message_id, addr), err, &policy).expect("标记失败失败");
}

/// 库里那一行的原文（`state / attempts / last_error`）—— 用来证明测试造的形状**真**是
/// #1206 那个形状，而不是我以为的形状。
fn raw_row(db: &Db, message_id: &str, addr: &str) -> (String, i64, Option<String>) {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT state, attempts, last_error FROM mail_recipient
              WHERE message_id = ?1 AND addr = ?2",
            rusqlite::params![message_id, a(addr).key()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    })
    .unwrap()
}

/// 把结果按 `(addr, kind)` 排序，方便断言。
fn shape(rows: &[UndeliveredRow]) -> Vec<(String, &'static str)> {
    let mut v: Vec<(String, &'static str)> = rows
        .iter()
        .map(|r| (r.addr.clone(), r.kind.as_str()))
        .collect();
    v.sort();
    v
}

// ═══════════════ 0. 前提：常量自洽（先证明标尺是直的） ═══════════════

/// `NOW` 和 `NOW_SECS` 必须是**同一个时刻**。
///
/// 不钉这条的话，后面所有「age 应该是 200」的断言都可能靠一个错常量
/// 和另一处错常量互相抵消 —— 而它们是从同一个方向错的。
#[test]
fn the_reference_instant_is_one_instant() {
    assert_eq!(
        legion_mail::read::parse_rfc3339_secs(NOW),
        Some(NOW_SECS),
        "NOW 和 NOW_SECS 不是同一个时刻 —— 后面所有 age 断言都失去标尺"
    );
}

// ═══════════════ 1. 正向三联（同时证明「不漏」和「不多」） ═══════════════

/// **判据 1**：一次造 4 行（delivered / failed / stuck-queued / fresh-queued），
/// 断言返回**恰好 2 行**，`kind` 各一。
///
/// 「恰好」是关键：只断言「failed 和 stuck 在」会漏掉「delivered 也在」，
/// 而那正是「它不是列出所有收件人」这条负向要挡的。
#[test]
fn four_rows_in_two_pains_out() {
    let db = fresh();

    // ① 已送达，而且很老 —— 老不是病，送到就是送到了
    let delivered = send(&db, "er@legion.local", "hemo@legion.local", "已送达的");
    backdate(&db, &delivered, "2026-11-01T00:00:00Z");
    deliver(&db, &delivered, "hemo@legion.local");

    // ② 投过、失败
    let failed = send(&db, "er@legion.local", "ade@legion.local", "失败的");
    backdate(&db, &failed, "2026-11-20T00:00:00Z");
    fail(&db, &failed, "ade@legion.local", "connection refused");

    // ③ 排太久了，而且**从来没人碰过**（attempts=0 / last_error=NULL）
    let stuck = send(
        &db,
        "er@legion.local",
        "wxid_abc@weixin.local",
        "没人碰过的",
    );
    backdate(&db, &stuck, "2026-11-29T11:00:00Z"); // age = 3600s > 180

    // ④ 刚发出去，还在正常排队
    let fresh_one = send(&db, "er@legion.local", "xiaoyue@legion.local", "刚发出去的");
    backdate(&db, &fresh_one, "2026-11-29T11:59:30Z"); // age = 30s <= 180

    // ── 先证明造的形状**真**是那个形状（不是我以为的形状）──
    assert_eq!(
        raw_row(&db, &stuck, "wxid_abc@weixin.local"),
        ("queued".to_string(), 0, None),
        "③ 应该是 #1206 那个形状：queued / attempts=0 / last_error=NULL"
    );
    assert_eq!(raw_row(&db, &delivered, "hemo@legion.local").0, "delivered");
    assert_eq!(raw_row(&db, &failed, "ade@legion.local").0, "failed");
    assert_eq!(raw_row(&db, &fresh_one, "xiaoyue@legion.local").0, "queued");

    let rows = undelivered(&db, NOW, STUCK).expect("查询不该失败");
    assert_eq!(
        shape(&rows),
        vec![
            ("ade@legion.local".to_string(), "failed"),
            ("wxid_abc@weixin.local".to_string(), "stuck"),
        ],
        "应当**恰好**两行：failed 与 stuck；delivered 和刚发的不许出现"
    );

    // ── 字段都带出来了（调用方要能自己判断，不是只有一 category）──
    let failed_row = rows
        .iter()
        .find(|r| r.kind == UndeliveredKind::Failed)
        .unwrap();
    assert_eq!(failed_row.state, "failed");
    assert_eq!(failed_row.last_error.as_deref(), Some("connection refused"));
    assert_eq!(failed_row.subject, "失败的");

    let stuck_row = rows
        .iter()
        .find(|r| r.kind == UndeliveredKind::Stuck)
        .unwrap();
    assert_eq!(stuck_row.state, "queued", "stuck 行的 state 仍是 queued");
    assert_eq!(stuck_row.attempts, 0);
    assert_eq!(
        stuck_row.last_error, None,
        "它没失败过 —— last_error 就该是空的"
    );
    assert_eq!(stuck_row.age_secs, 3600);
}

// ═══════════════ 2. 负向 1：stuck 不看 last_error ═══════════════

/// **判据 2**：`attempts=0 / last_error=NULL` 的那一行**必须**被认成 `Stuck`。
///
/// 这条测试就是「把 stuck 判定改成 `last_error IS NOT NULL` 之后必红」的载体 ——
/// 改坏之后它会红，因为那一行整格消失了。
///
/// 对照组是同一次调用里一个 `attempts=3 / last_error=Some` 的 stuck 行：
/// **两条都要出现** —— 有错的和没错的都是「没投出去」，都得看得见。
#[test]
fn stuck_does_not_require_a_prior_error() {
    let db = fresh();

    // 从来没人碰过（#1206 的形状）
    let never = send(
        &db,
        "er@legion.local",
        "wxid_never@weixin.local",
        "没人碰过",
    );
    backdate(&db, &never, "2026-11-29T10:00:00Z"); // age = 7200

    // 试过几次都失败，但还没到 give up，所以还留在 queued
    let tried = send(&db, "er@legion.local", "wxid_tried@weixin.local", "试过");
    backdate(&db, &tried, "2026-11-29T10:00:00Z");
    let policy = RetryPolicy::default(); // max_attempts=20 ⇒ 第一次失败仍留 queued
    mark_failed(
        &db,
        &pack_for(&db, &tried, "wxid_tried@weixin.local"),
        "timeout",
        &policy,
    )
    .expect("标记失败");

    let raw = raw_row(&db, &tried, "wxid_tried@weixin.local");
    assert_eq!(
        raw.0, "queued",
        "试过但没到上限，应该还在 queued（真正退避）"
    );
    assert!(raw.2.is_some(), "这一行 last_error 应该有值");

    let rows = undelivered(&db, NOW, STUCK).expect("查询不该失败");
    assert_eq!(
        shape(&rows),
        vec![
            ("wxid_never@weixin.local".to_string(), "stuck"),
            ("wxid_tried@weixin.local".to_string(), "stuck"),
        ],
        "两张都是 stuck：一张从未被碰过，一张试过失败 —— \
         只写 last_error IS NOT NULL 会让第一张整格消失"
    );
}

// ═══════════════ 3. 负向 2：阈值真的在起作用 ═══════════════

/// **判据 3**：`stuck_secs` 传得很大（10 年），stuck 那行必须**不出现**。
///
/// 证的是「阈值在作用」，不是常量写死。同一批数据换个阈值换结果 —— 这是
/// 「参数真的被读了」的唯一可靠证据。
#[test]
fn threshold_is_live_not_hardcoded() {
    let db = fresh();
    let m = send(
        &db,
        "er@legion.local",
        "wxid_abc@weixin.local",
        "排了一小时",
    );
    backdate(&db, &m, "2026-11-29T11:00:00Z"); // age = 3600

    // 默认阈值：出现
    let tight = undelivered(&db, NOW, STUCK).expect("查询不该失败");
    assert_eq!(tight.len(), 1, "3600 > 180 ⇒ 该出现");
    assert_eq!(tight[0].kind, UndeliveredKind::Stuck);

    // 十年阈值：不出现
    const TEN_YEARS: i64 = 10 * 365 * 24 * 3600;
    let loose = undelivered(&db, NOW, TEN_YEARS).expect("查询不该失败");
    assert!(
        loose.is_empty(),
        "阈值传到十年，排了一小时的信不该算异常；拿到 {} 行 ⇒ 阈值没被读",
        loose.len()
    );
}

/// 阈值的**边界**：`age == stuck_secs` 不算 stuck，`age == stuck_secs + 1` 算。
///
/// 「>」和「>=」差一格，只测两个远离阈值的点看不出来。
#[test]
fn threshold_boundary_is_strictly_greater() {
    let db = fresh();
    let m = send(&db, "er@legion.local", "wxid_abc@weixin.local", "正好卡线");
    backdate(&db, &m, "2026-11-29T11:00:00Z"); // age 精确 = 3600

    assert!(
        undelivered(&db, NOW, 3600)
            .expect("查询不该失败")
            .is_empty(),
        "age == stuck_secs 不算 stuck（判据是严格大于）"
    );
    assert_eq!(
        undelivered(&db, NOW, 3599).expect("查询不该失败").len(),
        1,
        "age 比阈值大 1 秒就该报警"
    );
}

// ═══════════════ 4. failed 不受阈值影响（阈值没落在错的对象上） ═══════════════

/// **我加的判据（单里没有）**：`stuck_secs` 传十年，**failed 行仍然必须出现**。
///
/// 为什么必须单列：很容易把两点写成
/// `WHERE (state='failed' OR state='queued') AND age > stuck_secs` ——
/// 那样一封三个月前失败的信就消失了，而它恰恰**还在欠投**（终态不会自己好）。
///
/// 判据 3 和这条是一对：3 证明「阈值作用在 queued 上」，这条证明
/// 「阈值**没有**作用在 failed 上」。只跑 3 的话，一个把阈值套到全部行的实现
/// 仍然全绿 —— 因为那批数据里没有老的 failed 行。
#[test]
fn failed_rows_ignore_the_stuck_threshold() {
    let db = fresh();
    let m = send(
        &db,
        "er@legion.local",
        "ade@legion.local",
        "三个月前就失败了",
    );
    backdate(&db, &m, "2026-08-01T00:00:00Z"); // age ≈ 10368000s
    fail(&db, &m, "ade@legion.local", "no such user");

    assert_eq!(raw_row(&db, &m, "ade@legion.local").0, "failed");

    const TEN_YEARS: i64 = 10 * 365 * 24 * 3600;
    let rows = undelivered(&db, NOW, TEN_YEARS).expect("查询不该失败");
    assert_eq!(
        rows.len(),
        1,
        "阈值只判 queued；failed 是终态，多老都还在欠投"
    );
    assert_eq!(rows[0].kind, UndeliveredKind::Failed);
    assert!(rows[0].age_secs > 3_000_000, "age 应该是三个月量级");
}

// ═══════════════ 5. 两类能分开读（判据 5） ═══════════════

/// **判据 5**：`failed` 与 `stuck` 在返回结构里必须**分得开**。
///
/// 它们是两种病，处置方式完全不同（前者看 `last_error`，后者那条腿根本没人接）。
/// 合成一句「有 N 封没投出去」就等于把第二种藏进第一种里。
#[test]
fn the_two_kinds_never_collapse_into_one() {
    let db = fresh();
    let f = send(&db, "er@legion.local", "ade@legion.local", "失败的");
    fail(&db, &f, "ade@legion.local", "boom");
    let s = send(&db, "er@legion.local", "wxid_abc@weixin.local", "没人碰的");
    backdate(&db, &s, "2026-11-29T10:00:00Z");

    let rows = undelivered(&db, NOW, STUCK).expect("查询不该失败");
    assert_eq!(rows.len(), 2);

    // 字符串口径分开
    assert_eq!(UndeliveredKind::Failed.as_str(), "failed");
    assert_eq!(UndeliveredKind::Stuck.as_str(), "stuck");
    assert_ne!(
        UndeliveredKind::Failed.as_str(),
        UndeliveredKind::Stuck.as_str(),
        "两种病的名字不许相同"
    );

    // 结构口径分开：kind 是区分位，不是靠 state 的字面值猜
    let mut kinds: Vec<&str> = rows.iter().map(|r| r.kind.as_str()).collect();
    kinds.sort();
    assert_eq!(kinds, vec!["failed", "stuck"]);
}

// ═══════════════ 6. 不许按域过滤（本单存在的理由的镜像） ═══════════════

/// **我加的判据（单里没有）**：外通道地址（`@weixin.local`）的 stuck 行
/// **必须**出现。
///
/// 理由：`deliver::who_has_mail` 里那道 `addr LIKE '%@legion.local'` 是对的
/// 保护（别让本地泵去投外通道），但**这道查询的目的正相反** ——
/// 它要让人看见「外通道那封信根本没人投」。#1206 位置 2 实测的形状就是
/// `wxid_abc@weixin.local` 烂在库里。谁哪天「顺手对齐」加上域过滤，
/// 就把本单存在的理由那一格删掉了 —— 这条测试会在那时红。
#[test]
fn foreign_channel_rows_are_not_filtered_out() {
    let db = fresh();
    // 外通道，从来没被碰过
    let wx = send(
        &db,
        "er@legion.local",
        "wxid_abc@weixin.local",
        "微信没人投",
    );
    backdate(&db, &wx, "2026-11-29T10:00:00Z");

    let rows = undelivered(&db, NOW, STUCK).expect("查询不该失败");
    assert_eq!(
        rows.len(),
        1,
        "外通道的 stuck 行是本查询最重要的客户 —— 不许按域过滤掉"
    );
    assert_eq!(rows[0].addr, "wxid_abc@weixin.local");
}

// ═══════════════ 7. 坏输入要响（fail loud） ═══════════════

/// `at` 格式不对 ⇒ `BadAt`，不是「返回空」。
///
/// 返回空会让调用方读成「一切正常」—— 而它真正的问题是自己传错了参数。
#[test]
fn bad_at_is_an_error_not_an_empty_list() {
    let db = fresh();
    for bad in [
        "2026-11-29 12:00:00",
        "2026-11-29T12:00:00+08:00",
        "2026",
        "",
    ] {
        match undelivered(&db, bad, STUCK) {
            Err(ReadError::BadAt(got)) => assert_eq!(got, bad),
            other => panic!("{bad:?} 应该报 BadAt，实际是 {other:?}"),
        }
    }
}

/// 库里 `created_at` 是垃圾 ⇒ `BadCreatedAt`，**不许当 age=0 跳过**。
///
/// 这是「看见 0 和没看见长得一样」那一类里最贵的一格：一行算不出年龄的
/// queued 信若被静默当成「刚发出去」，它就从 Stuck 里消失了 ——
/// 而它恰恰最可疑（手改库 / 迁移写坏了时间列）。
#[test]
fn unparsable_created_at_fails_loud() {
    let db = fresh();
    let m = send(
        &db,
        "er@legion.local",
        "wxid_abc@weixin.local",
        "时间列写坏了",
    );
    backdate(&db, &m, "not-a-time");

    match undelivered(&db, NOW, STUCK) {
        Err(ReadError::BadCreatedAt(got)) => assert_eq!(got, "not-a-time"),
        other => panic!("应该报 BadCreatedAt，实际是 {other:?}"),
    }
}

/// **边界**：库里 `created_at` 是「形状对但那天不存在」（`2026-02-30`）⇒ 也报错。
///
/// 只查形状的实现会让它算成 3 月 2 日然后静默通过。
#[test]
fn february_30_is_not_a_day() {
    let db = fresh();
    let m = send(
        &db,
        "er@legion.local",
        "wxid_abc@weixin.local",
        "2 月 30 日",
    );
    backdate(&db, &m, "2026-02-30T00:00:00Z");

    assert!(
        matches!(
            undelivered(&db, NOW, STUCK),
            Err(ReadError::BadCreatedAt(_))
        ),
        "2026-02-30 不是一天 —— 不许算成 3 月 2 日"
    );
}

// ═══════════════ 8. 空库 / 全健康 ═══════════════

/// 空库 ⇒ 空结果。这不是「全绿」，只是「没东西要报」——
/// 工具层负责把这句话说清楚（见 `delivery_status` 的返回串）。
#[test]
fn empty_db_yields_nothing() {
    let db = fresh();
    assert!(undelivered(&db, NOW, STUCK)
        .expect("查询不该失败")
        .is_empty());
}

/// 全部已送达 ⇒ 空结果（「不多」的极端形状）。
#[test]
fn all_delivered_yields_nothing() {
    let db = fresh();
    for to in ["hemo@legion.local", "ade@legion.local"] {
        let m = send(&db, "er@legion.local", to, "都送到了");
        deliver(&db, &m, to);
    }
    assert!(
        undelivered(&db, NOW, STUCK)
            .expect("查询不该失败")
            .is_empty(),
        "全都投出去了就不该报任何异常"
    );
}

/// 只读性：连跑两次，库里的行**一个字节都不变**。
///
/// 「只读查询」如果偷偷改了什么（比如顺手清 `last_error`、或者碰 `attempts`），
/// 这条会红。
#[test]
fn it_really_does_not_write() {
    let db = fresh();
    let f = send(&db, "er@legion.local", "ade@legion.local", "失败");
    fail(&db, &f, "ade@legion.local", "boom");
    let s = send(&db, "er@legion.local", "wxid_abc@weixin.local", "没人碰");
    backdate(&db, &s, "2026-11-29T10:00:00Z");

    let before = (
        raw_row(&db, &f, "ade@legion.local"),
        raw_row(&db, &s, "wxid_abc@weixin.local"),
    );
    let _ = undelivered(&db, NOW, STUCK).expect("查询不该失败");
    let _ = undelivered(&db, NOW, STUCK).expect("查询不该失败");
    let after = (
        raw_row(&db, &f, "ade@legion.local"),
        raw_row(&db, &s, "wxid_abc@weixin.local"),
    );
    assert_eq!(before, after, "undelivered 是只读的 —— 库里的行不该变");
}
