//! v7 `addr_raw`：**出站时要原文，比较时用小写。**
//!
//! 真机背景（2026-11-29，同脚本 / 同 payload，只差大小写）：
//!
//! | `to_user_id` | 上游 |
//! |---|---|
//! | `o9cq80yv5ZBbqGSbubDsA0Th88QE` 原样 | `{"message_id":…}` ✅ |
//! | `o9cq80yv5zbbqgsbubdsa0th88qe` 小写 | `{"ret":-3,"errmsg":"invalid arguments"}` ❌ |
//!
//! 所以这两件事必须同时成立，缺一条就白改：
//!
//! 1. 交给 adapter 的地址是**原文**（否则上游拒收）
//! 2. 库里所有比较仍然按 `key()`（否则 inbox / 未读 / 去重全乱）
//!
//! 这些测试走 `post()` 和 `who_has_outbound()` 这两个公开口，不直接写 SQL
//! —— 否则测的是「列建对了」，不是「落出去的那串对了」。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::deliver::{pack, who_has_outbound};
use legion_mail::post::{post, NewMessage, NewRecipient};
use legion_mail::schema::migrate;

/// 上游真机给的那个 openid，逐字抄的 —— 大小写就是信息本身。
const OPENID: &str = "o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat";

fn fresh() -> Db {
    let db = Db::open_in_memory().unwrap();
    migrate(&db).unwrap();
    db
}

fn a(s: &str) -> Address {
    Address::parse(s).expect("测试里的地址必须合法")
}

fn weixin_msg(to: &str, subject: &str) -> NewMessage {
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::WEIXIN.to_string()),
        a(OPENID),
        subject,
    );
    m.body_text = Some("正文".to_string());
    m.recipients = vec![NewRecipient::to(a(to))];
    m
}

/// 库里那一行的 `(addr, addr_raw)`。
fn addr_pair(db: &Db) -> (String, Option<String>) {
    db.with(|c| {
        Ok(
            c.query_row("SELECT addr, addr_raw FROM mail_recipient", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?,
        )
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

// ─────────────────── ① 落库 ───────────────────

#[test]
fn posting_keeps_the_original_case_in_addr_raw() {
    let db = fresh();
    post(&db, weixin_msg(OPENID, "在吗")).unwrap();

    let (addr, raw) = addr_pair(&db);
    assert_eq!(
        addr, "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat",
        "`addr` 必须是 key()：比较口径，小写"
    );
    assert_eq!(
        raw.as_deref(),
        Some(OPENID),
        "`addr_raw` 必须是原文：出站要拿它去发"
    );
}

// ─────────────────── ② 出站取到原文 ───────────────────

#[test]
fn outbound_query_returns_the_original_not_the_key() {
    let db = fresh();
    post(&db, weixin_msg(OPENID, "在吗")).unwrap();

    assert_eq!(
        raw_of_outbound(&db),
        vec![OPENID.to_string()],
        "出站拿到的必须是原文，小写会被上游 ret=-3 拒掉"
    );
}

/// 取到原文之后，**还得匹配得上库里的行**。
///
/// ⚠️ 这一条是「两个要求同时成立」的接缝：`pack()` 内部拿 `addr.key()` 去查
/// `mail_recipient.addr`。如果哪天有人把匹配条件也改成 `addr_raw`，
/// 老行（NULL）就会一封都取不到 —— 那是「信在、出站说没货」的静默。
#[test]
fn original_form_still_packs_the_mail() {
    let db = fresh();
    post(&db, weixin_msg(OPENID, "在吗")).unwrap();

    let addrs = who_has_outbound(&db, "2099-01-01T00:00:00Z").unwrap();
    assert_eq!(addrs.len(), 1);
    assert_eq!(addrs[0].local_part(), "o9cq80yv5ZBbqGSbubDsA0Th88QE");

    let p = pack(&db, &addrs[0], "2099-01-01T00:00:00Z", 10).unwrap();
    assert_eq!(p.items.len(), 1, "拿着原文也要能取到那一封");
}

// ─────────────────── ③ 回信：小写 to 不能把原文覆盖回去 ───────────────────

/// **agent 回信的真实形状**：`to=` 是从 inbox 里抄的，而 inbox 的 `from_addr`
/// 是 `key()` 形态（小写）。只看本次入参的话，回信那一行会把原文覆盖成小写，
/// 于是「入站那次能回、回信这次发不出」—— 比全错更难查。
#[test]
fn a_reply_written_in_lowercase_inherits_the_known_original() {
    let db = fresh();
    // 入站：上游原文落库
    post(&db, weixin_msg(OPENID, "你好")).unwrap();

    // 回信：agent 抄 inbox 里的小写形态
    let mut reply = weixin_msg("o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat", "re: 你好");
    reply.direction = legion_mail::post::Direction::Out;
    post(&db, reply).unwrap();

    let raws: Vec<Option<String>> = db
        .with(|c| {
            let mut stmt = c.prepare("SELECT addr_raw FROM mail_recipient ORDER BY rowid")?;
            let v = stmt
                .query_map([], |r| r.get::<_, Option<String>>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(v)
        })
        .unwrap();

    assert_eq!(raws.len(), 2, "两封信两行收件人");
    assert!(
        raws.iter().all(|r| r.as_deref() == Some(OPENID)),
        "回信那行也必须是大写原文，实际 {raws:?}"
    );
}

// ─────────────────── ④ 老行：NULL 回落，不静默丢 ───────────────────

/// v6 及以前落的行没有原文（信息已经丢了）。它们必须**回落 `addr`**，
/// 不是报错、也不是消失 —— 出站失败会退避到 `failed`，在 `undelivered()` 里看得见。
///
/// ⚠️ **v8 之后这条的前提变了**：v6 老行的真实形状是「两处都没有原文」
/// （`mail_recipient.addr_raw` 与 `mail_message.from_raw` 双双 NULL）。
/// 只清 `addr_raw` 不再等于「没有原文」—— 那恰好是 v8 要解决的情况
/// （见 `v8_from_raw.rs::cold_start_finds_the_original_without_any_addr_raw`）。
#[test]
fn historical_rows_without_addr_raw_fall_back_to_the_key() {
    let db = fresh();
    post(&db, weixin_msg(OPENID, "老信")).unwrap();
    db.with(|c| {
        c.execute("UPDATE mail_recipient SET addr_raw = NULL", [])?;
        c.execute("UPDATE mail_message SET from_raw = NULL", [])?;
        Ok(())
    })
    .unwrap();

    assert_eq!(
        raw_of_outbound(&db),
        vec!["o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat".to_string()],
        "没有原文就回落 addr，不能把这一行丢掉"
    );
}

// ─────────────────── ⑤ 去重仍按 key ───────────────────

/// 同一把钥匙的两种写法是**同一个人**。出站名单里不能出现两次 ——
/// 出现两次的症状是泵判成「两个泵同时在跑」，排查方向完全错。
///
/// ⚠️ 这里故意把第二行的 `addr_raw` 改成小写（模拟写侧规则没生效 / 历史脏行）：
/// 读取侧必须自己撑得住 —— 按 `addr` 分组、从非 NULL 里取**最早**那条，
/// 而不是「字符串大的那条」（`'o' > 'O'`，大字会静默赢）。
#[test]
fn one_person_one_entry_even_with_two_spellings() {
    let db = fresh();
    post(&db, weixin_msg(OPENID, "第一封")).unwrap();
    post(
        &db,
        weixin_msg("o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat", "第二封"),
    )
    .unwrap();
    // 把**后**那一行弄成小写（`rowid` 更大）
    db.with(|c| {
        Ok(c.execute(
            "UPDATE mail_recipient SET addr_raw = 'o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat'
              WHERE rowid = (SELECT MAX(rowid) FROM mail_recipient)",
            [],
        )?)
    })
    .unwrap();

    let raws = raw_of_outbound(&db);
    assert_eq!(raws.len(), 1, "同一个人只该有一条，得到 {raws:?}");
    assert_eq!(raws[0], OPENID, "取最早那条非 NULL —— 不能是后来的小写");
}
