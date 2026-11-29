//! v8 `mail_message.from_raw`：**入站时把发件人的原文存下来，冷启动也发得出去。**
//!
//! # v7 为什么没解决（真机撞出来的，不是想出来的）
//!
//! v7 加了 `mail_recipient.addr_raw`，测试全绿 —— 但真机上 `addr_raw` 写进去
//! 和小写一模一样。原因是**测试里的形状和真机不一样**：
//!
//! | | 发件人 | 收件人 |
//! |---|---|---|
//! | v7 测试（`addr_raw.rs::weixin_msg`） | `OPENID` | **`OPENID`**（同一个人） |
//! | 真机 | `OPENID` | `xiaoyue@legion.local` |
//!
//! 测试里 from == to，于是 `known_raw_for` 查不到历史原文时会回落到
//! `addr.to_string()` —— 而那个串碰巧就是原文，测试就绿了。
//! 真机上收件人是本机 agent，微信那个 key 只作为**发件人**存在，
//! `mail_recipient` 里根本没有它的行，于是回落到 agent 从 inbox 抄来的
//! 小写形态 ⇒ `addr_raw` = 小写 ⇒ 这一列等于没加。
//!
//! 所以本文件的构造原则：**发件人和收件人必须是不同的人**。
//!
//! 真机实测（v7 那个包）：`addr_raw` 与 `addr` 逐字节相同，能发出去靠的是
//! adapter 进程内的 `known_ids` 缓存 —— 进程重启就空了。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::deliver::who_has_outbound;
use legion_mail::post::{post, Direction, NewMessage, NewRecipient};
use legion_mail::schema::migrate;

/// 上游真机给的那个 openid，逐字抄的 —— 大小写就是信息本身。
const OPENID: &str = "o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat";
/// 库里存的小写形态（`Address::key()`）。
const OPENID_KEY: &str = "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat";
/// 本机 agent —— 真机上收件人就是它。
const ME: &str = "xiaoyue@legion.local";

fn fresh() -> Db {
    let db = Db::open_in_memory().unwrap();
    migrate(&db).unwrap();
    db
}

fn a(s: &str) -> Address {
    Address::parse(s).expect("测试里的地址必须合法")
}

/// **真机形状**：微信那个人是发件人，收件人是本机 agent。
fn inbound_from_weixin(subject: &str) -> NewMessage {
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::WEIXIN.to_string()),
        a(OPENID),
        subject,
    );
    m.body_text = Some("正文".to_string());
    m.recipients = vec![NewRecipient::to(a(ME))];
    m
}

/// **agent 回信的真实形状**：`from` 是我，`to` 是从 inbox 抄下来的小写。
fn reply_with_lowercase_to(subject: &str) -> NewMessage {
    let mut m =
        NewMessage::internal_in(Channel::Local(Channel::WEIXIN.to_string()), a(ME), subject);
    m.direction = Direction::Out;
    m.body_text = Some("回你".to_string());
    m.recipients = vec![NewRecipient::to(a(OPENID_KEY))];
    m
}

fn from_raw_of(db: &Db, subject: &str) -> Option<String> {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT from_raw FROM mail_message WHERE subject = ?1",
            [subject],
            |r| r.get::<_, Option<String>>(0),
        )?)
    })
    .unwrap()
}

fn addr_raw_of(db: &Db, key: &str) -> Option<String> {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT addr_raw FROM mail_recipient WHERE addr = ?1 ORDER BY rowid DESC LIMIT 1",
            [key],
            |r| r.get::<_, Option<String>>(0),
        )?)
    })
    .unwrap()
}

fn raw_of_outbound(db: &Db) -> Vec<String> {
    who_has_outbound(db, "2099-01-01T00:00:00Z")
        .unwrap()
        .into_iter()
        .map(|x| x.to_string())
        .collect()
}

// ─────────────────── ① 写侧：入站把发件人原文落库 ───────────────────

#[test]
fn inbound_keeps_the_sender_original_in_from_raw() {
    let db = fresh();
    post(&db, inbound_from_weixin("在吗")).unwrap();

    assert_eq!(
        from_raw_of(&db, "在吗").as_deref(),
        Some(OPENID),
        "发件人原文必须落库 —— 这是原文不随进程重启消失的唯一落点"
    );
}

// ─────────────────── ② 回信：原文从库里取，不从内存取 ───────────────────

/// **这条是 v7 漏掉的那一格，也是真机上失败的那一格。**
///
/// 回信的 `to` 是小写（inbox 抄的），而 `mail_recipient` 里没有这个 key 的
/// 历史行（入站那封信的收件人是 `xiaoyue`）—— 原文只能来自
/// `mail_message.from_raw`。
#[test]
fn reply_to_a_sender_takes_the_original_from_the_message_table() {
    let db = fresh();
    post(&db, inbound_from_weixin("你好")).unwrap();
    post(&db, reply_with_lowercase_to("re: 你好")).unwrap();

    assert_eq!(
        addr_raw_of(&db, OPENID_KEY).as_deref(),
        Some(OPENID),
        "回信那行必须是大写原文，实际取到的是小写就说明 from_raw 没接上"
    );
    assert_eq!(
        raw_of_outbound(&db),
        vec![OPENID.to_string()],
        "出站拿到的必须是原文，小写会被上游 ret=-3 拒掉"
    );
}

// ─────────────────── ③ 冷启动：完全没有 addr_raw 也能取到原文 ───────────────────

/// 「新进程」「库里有历史」「从没写过 recipient 原文」—— 三个条件同时成立。
///
/// 把 `addr_raw` 全清成 NULL 来模拟这个状态（真机上它是小写，但效果一样：
/// 那一列不是原文）。原文必须还能从 `from_raw` 找回来。
#[test]
fn cold_start_finds_the_original_without_any_addr_raw() {
    let db = fresh();
    post(&db, inbound_from_weixin("在吗")).unwrap();
    post(&db, reply_with_lowercase_to("re: 在吗")).unwrap();

    // 模拟「v7 及以前落的行」：收件人行的原文没了/是小写
    db.with(|c| Ok(c.execute("UPDATE mail_recipient SET addr_raw = NULL", [])?))
        .unwrap();

    assert_eq!(
        raw_of_outbound(&db),
        vec![OPENID.to_string()],
        "收件人行的原文丢了，也必须能从发件人原文找回来 —— 这就是冷启动能发的判据"
    );
}

// ─────────────────── ④ 两处都没有：回落 key()，不假装有原文 ───────────────────

/// 历史行（`from_raw` / `addr_raw` 双双为 NULL）没有原文了。
/// 它们必须**回落 `addr`**（小写），不是报错、也不是消失 ——
/// 发不到会退避到 `failed`，在 `undelivered()` 里看得见。
#[test]
fn historical_rows_without_any_raw_fall_back_to_the_key() {
    let db = fresh();
    post(&db, inbound_from_weixin("老信")).unwrap();
    post(&db, reply_with_lowercase_to("re: 老信")).unwrap();

    db.with(|c| {
        c.execute("UPDATE mail_message SET from_raw = NULL", [])?;
        c.execute("UPDATE mail_recipient SET addr_raw = NULL", [])?;
        Ok(())
    })
    .unwrap();

    assert_eq!(
        raw_of_outbound(&db),
        vec![OPENID_KEY.to_string()],
        "没有原文就回落 addr，不能把这一行丢掉"
    );
}

// ─────────────────── ⑤ 比较口径没被带歪 ───────────────────

/// `from_raw` 是原文，但 `from_addr` **仍然是 `key()`**。
/// 这条列一加，最容易出的事故是「顺手把 from_addr 也存原文」——
/// 那会让 inbox / 去重 / 未读全部按两种口径各算一遍。
#[test]
fn from_addr_stays_a_key_even_though_from_raw_is_original() {
    let db = fresh();
    post(&db, inbound_from_weixin("在吗")).unwrap();

    let (from_addr, from_raw): (String, Option<String>) = db
        .with(|c| {
            Ok(
                c.query_row("SELECT from_addr, from_raw FROM mail_message", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?,
            )
        })
        .unwrap();

    assert_eq!(from_addr, OPENID_KEY, "比较口径必须还是 key()");
    assert_eq!(from_raw.as_deref(), Some(OPENID), "原文只放在 from_raw");
    assert_ne!(from_addr, from_raw.unwrap(), "两列不能是同一个串");
}

// ───── ⑥ v7 的脏行不得冒充原文（v8 在真机上就是死在这一格） ─────

/// **真机现场**（2026-11-29 16:44，v8 那个包）：
///
/// ```text
/// rowid 269  addr=小写openid  addr_raw=小写openid  ← v7 那个包落的（当时没有原文）
/// rowid 271  addr=小写openid  addr_raw=小写openid  ← v8 回信时写的，还是小写
/// m_98f1…    from_raw=大写openid                    ← v8 写侧完全正常
/// ```
///
/// 写侧是对的，但 `known_raw_for` 的来源 1 先命中了 rowid 269 那行：
/// `addr_raw IS NOT NULL` 为真 ⇒ 直接 return 小写 ⇒ **永远走不到 `from_raw`**。
///
/// 同样地，读侧 `who_has_outbound` 的 COALESCE 第一个子查询也先命中它。
/// 那句「库里 `from_raw` 明明是大写，发出去还是小写」就是这一条。
#[test]
fn a_v7_leftover_row_must_not_shadow_the_real_original() {
    let db = fresh();

    // ① v7 时代的形状：先主动发一封（那时没有来源可查，`addr_raw` 抄了 key）
    post(&db, reply_with_lowercase_to("v7 时代发的一封")).unwrap();
    let dirty = addr_raw_of(&db, OPENID_KEY);
    assert_eq!(
        dirty.as_deref(),
        Some(OPENID_KEY),
        "前提：这一步必须产出「`addr_raw` == `addr`」的脏行，否则这条测试没测到东西"
    );

    // ② v8 入站：原文终于落库了
    post(&db, inbound_from_weixin("在吗")).unwrap();
    assert_eq!(from_raw_of(&db, "在吗").as_deref(), Some(OPENID));

    // ③ 回信：脏行在库里、真原文也在库里
    post(&db, reply_with_lowercase_to("re: 在吗")).unwrap();

    assert_eq!(
        addr_raw_of(&db, OPENID_KEY).as_deref(),
        Some(OPENID),
        "那行脏数据不能把 `from_raw` 挡住 —— 否则症状是「写侧明明对的，发出去还是小写」"
    );
    assert_eq!(
        raw_of_outbound(&db),
        vec![OPENID.to_string()],
        "出站这条路径（COALESCE）同样不能被脏行挡住"
    );
}

// ───── ⑦ 原文恰好等于 key 时，行为与以前完全一致（不要误伤 email） ─────

/// email 域本来就该小写归一，「原文」与 `key()` 是同一个串。
/// 修复后这类行会被当成「不携带额外信息」而跳过 —— 回落结果必须仍然是它自己。
#[test]
fn an_address_whose_original_equals_its_key_is_untouched() {
    let db = fresh();

    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::WEIXIN.to_string()),
        a(ME),
        "发给小写地址",
    );
    m.direction = Direction::Out;
    m.body_text = Some("测试".to_string());
    // 一个「原文就是全小写」的地址（email 的常态）
    m.recipients = vec![NewRecipient::to(a("someone@example.com"))];
    post(&db, m).unwrap();

    assert_eq!(
        raw_of_outbound(&db),
        vec!["someone@example.com".to_string()],
        "原文 == key 的地址不能被跳过掉，必须照旧拿它自己"
    );
}
