//! 0-4b 读信的验收 —— **重点是 `bcc` 不外泄**。
//!
//! 这些测试走公开 API（`post()` 落信 → `read_message()` / `inbox()` 读信），
//! 不绕过任何一层直接查表 —— 否则测的是「SQL 写对了」，不是「谁该看见什么」。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::post::{
    post, AttachStorage, BodyStorage, Direction, NewAttachment, NewMessage, NewRecipient, Role,
};
use legion_mail::read::{
    inbox, inbox_message, pending, queued_count, read_message, InboxQuery, Mine, ReadError,
    MAX_INBOX_LIMIT,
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

/// 一封「发件人 + to + cc + bcc 全都有」的信。
fn fanout(from: &str, to: &[&str], cc: &[&str], bcc: &[&str]) -> NewMessage {
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a(from),
        "群发测试",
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

/// 模拟泵：把某一行的状态推到 `delivered`。
///
/// ## ⚠️ 走**生产 API**，不手写 UPDATE
///
/// 初版这里是直接 `UPDATE mail_recipient SET state='delivered' ...`（那时泵还没写）。
/// 泵写完之后这就成了**静默漂**：`deliver::mark_delivered_tx` 除了改 `state`
/// 还干了三件 helper 没干的事 ——
///
/// | 生产多做的一件事 | 漏掉会怎样 |
/// |---|---|
/// | `attempts = attempts + 1` | 测试验的库跟生产不一样，`inbox` 若读 `attempts` 就验不到 |
/// | `last_error = NULL` | 上一条失败残留的错会带进「已投递」的行 |
/// | `AND state = 'queued'` 守卫 | 重复投递在生产会 `ClaimLost`，测试里却静默成功 |
///
/// ⇒ 测试验的世界比生产简单，绿了也不代表生产对。
///
/// ## 元数据从库里读真实值
///
/// `mark_delivered` 只用 `pack_id` / `message_id` / `addr`，其余字段在
/// `PendingItem` 里是死的 —— 但仍然从库查，不在 helper 里编造：
/// 若哪天它们参与了判断，假值会静默得出错误结论。
fn deliver(db: &Db, message_id: &str, addr: &str, pack_id: Option<&str>) {
    let to = a(addr);
    let item = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT thread_id, subject, from_addr, created_at, channel
                   FROM mail_message WHERE id = ?1",
                rusqlite::params![message_id],
                |r| {
                    let from =
                        Address::parse(&r.get::<_, String>(2)?).expect("库里的 from_addr 必须合法");
                    // ⚠️ 这里手造 PendingItem（不带登记表），只按域判 ——
                    //    跟 `trust::resolve` 第一步同一条判据。
                    let from_trust = if from.domain() == legion_mail::Channel::LEGION_DOMAIN {
                        legion_mail::FromTrust::Local {
                            agent: from.local_part().to_string(),
                        }
                    } else {
                        legion_mail::FromTrust::Unknown
                    };
                    Ok(legion_mail::read::PendingItem {
                        message_id: message_id.to_string(),
                        thread_id: r.get(0)?,
                        addr: to.clone(),
                        subject: r.get(1)?,
                        // ⚠️ 也从库里读，不在 helper 里编造 —— 它就是「这封信从哪来」
                        //    的事实；手填一个「地址推出来的值」会把 #1241 那类错盖住。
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

    let pack = legion_mail::deliver::DeliveryPack {
        pack_id: pack_id
            .map(str::to_string)
            .unwrap_or_else(|| legion_mail::new_id("p_")),
        addr: to,
        packed_at: legion_mail::now(),
        items: vec![item],
    };
    legion_mail::deliver::mark_delivered(db, &pack).expect("标记投递失败");
}

/// 把 `created_at` 改成指定时刻（只有排序测试需要造时间差）。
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

fn keys(addrs: &[Address]) -> Vec<String> {
    addrs.iter().map(|x| x.key()).collect()
}

// ═══════════════════ 可见性：bcc 只有发件人和她自己看得见 ═══════════════════

#[test]
fn sender_sees_full_bcc() {
    let db = fresh();
    let out = post(
        &db,
        fanout(
            "xiaoyue@legion.local",
            &["ade@legion.local"],
            &["cet@legion.local"],
            &["er@legion.local", "hemo@legion.local"],
        ),
    )
    .unwrap();

    let v = read_message(&db, &out.message_id, &a("xiaoyue@legion.local"))
        .unwrap()
        .expect("发件人应该读得到");

    assert_eq!(v.mine, Mine::Sender);
    assert_eq!(keys(&v.to), vec!["ade@legion.local"]);
    assert_eq!(keys(&v.cc), vec!["cet@legion.local"]);
    assert_eq!(
        keys(&v.bcc),
        vec!["er@legion.local", "hemo@legion.local"],
        "发件人看不到自己写的 bcc 就没法核对密送给了谁"
    );
}

#[test]
fn to_recipient_cannot_see_bcc() {
    let db = fresh();
    let out = post(
        &db,
        fanout(
            "xiaoyue@legion.local",
            &["ade@legion.local"],
            &["cet@legion.local"],
            &["er@legion.local"],
        ),
    )
    .unwrap();

    let v = read_message(&db, &out.message_id, &a("ade@legion.local"))
        .unwrap()
        .unwrap();

    assert_eq!(v.mine, Mine::Recipient(Role::To));
    assert_eq!(keys(&v.to), vec!["ade@legion.local"]);
    assert_eq!(
        keys(&v.cc),
        vec!["cet@legion.local"],
        "to 收件人看得到完整 cc"
    );
    assert!(
        v.bcc.is_empty(),
        "to 收件人看到了 bcc —— 密送当场穿帮：{:?}",
        keys(&v.bcc)
    );
}

#[test]
fn cc_recipient_cannot_see_bcc() {
    let db = fresh();
    let out = post(
        &db,
        fanout(
            "xiaoyue@legion.local",
            &["ade@legion.local"],
            &["cet@legion.local"],
            &["er@legion.local"],
        ),
    )
    .unwrap();

    let v = read_message(&db, &out.message_id, &a("cet@legion.local"))
        .unwrap()
        .unwrap();

    assert_eq!(v.mine, Mine::Recipient(Role::Cc));
    assert!(v.bcc.is_empty(), "cc 收件人看到了 bcc：{:?}", keys(&v.bcc));
}

#[test]
fn bcc_recipient_sees_only_themselves() {
    let db = fresh();
    let out = post(
        &db,
        fanout(
            "xiaoyue@legion.local",
            &["ade@legion.local"],
            &[],
            &["er@legion.local"],
        ),
    )
    .unwrap();

    let v = read_message(&db, &out.message_id, &a("er@legion.local"))
        .unwrap()
        .unwrap();

    assert_eq!(v.mine, Mine::Recipient(Role::Bcc));
    assert_eq!(
        keys(&v.bcc),
        vec!["er@legion.local"],
        "被密送的人应该只看到自己那一行（标准邮件语义：知道自己是密的，不知道还有谁）"
    );
}

#[test]
fn bcc_recipients_cannot_see_each_other() {
    let db = fresh();
    let out = post(
        &db,
        fanout(
            "xiaoyue@legion.local",
            &["ade@legion.local"],
            &[],
            &["er@legion.local", "hemo@legion.local"],
        ),
    )
    .unwrap();

    let er = read_message(&db, &out.message_id, &a("er@legion.local"))
        .unwrap()
        .unwrap();
    let hemo = read_message(&db, &out.message_id, &a("hemo@legion.local"))
        .unwrap()
        .unwrap();

    assert_eq!(keys(&er.bcc), vec!["er@legion.local"]);
    assert_eq!(keys(&hemo.bcc), vec!["hemo@legion.local"]);
    assert!(
        !keys(&er.bcc).contains(&"hemo@legion.local".to_string()),
        "两个 bcc 收件人互相看见了 —— 密送没有任何意义了"
    );
}

#[test]
fn self_addressed_message_reports_sender() {
    let db = fresh();
    // 自己给自己发：from == to。发件人身份优先 —— 自己写的信，当然知道密送给了谁。
    let out = post(
        &db,
        fanout(
            "xiaoyue@legion.local",
            &["xiaoyue@legion.local"],
            &[],
            &["er@legion.local"],
        ),
    )
    .unwrap();

    let v = read_message(&db, &out.message_id, &a("xiaoyue@legion.local"))
        .unwrap()
        .unwrap();

    assert_eq!(v.mine, Mine::Sender);
    assert_eq!(keys(&v.bcc), vec!["er@legion.local"]);
}

#[test]
fn stranger_cannot_read() {
    let db = fresh();
    let out = post(
        &db,
        fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]),
    )
    .unwrap();

    let err = read_message(&db, &out.message_id, &a("rush@legion.local"))
        .expect_err("既不是发件人也不是收件人，不该读得到");
    match err {
        ReadError::NotVisible(id) => assert_eq!(id, out.message_id),
        other => panic!("错误类型不对：{other}"),
    }
}

#[test]
fn missing_message_returns_none() {
    let db = fresh();
    // ⚠️ 「不存在」和「与你无关」必须分开：
    //    None = 没这封信；NotVisible = 有，但不是给你的。
    let got = read_message(&db, "m_nonexistent", &a("xiaoyue@legion.local")).unwrap();
    assert!(got.is_none());
}

#[test]
fn to_header_survives_case_difference() {
    let db = fresh();
    let out = post(
        &db,
        fanout("xiaoyue@legion.local", &["Ade@Legion.Local"], &[], &[]),
    )
    .unwrap();

    // 用小写查，应该认得是同一个人（存的是 `Ade@Legion.Local`，比的是 key()）
    let v = read_message(&db, &out.message_id, &a("ade@legion.local"))
        .unwrap()
        .expect("地址大小写不该影响可见性判断");

    assert_eq!(v.mine, Mine::Recipient(Role::To));
}

// ═══════════════════ inbox_message：详情跟 inbox 同一个视野 ═══════════════════

#[test]
fn inbox_message_reads_delivered_mail_for_the_user() {
    let db = fresh();
    // post 给人类收件人直接写 delivered（见 post.rs）—— 就是「你的消息」列表看到的那种
    let out = post(
        &db,
        fanout("adai@legion.local", &["user@legion.local"], &[], &[]),
    )
    .unwrap();

    let v = inbox_message(&db, &out.message_id, &a("user@legion.local"))
        .unwrap()
        .expect("已投递的收件箱里应该读得到");
    assert_eq!(v.id, out.message_id);
    assert_eq!(v.body_text.as_deref(), Some("正文"));
}

#[test]
fn inbox_message_hides_queued_mail() {
    let db = fresh();
    let out = post(
        &db,
        fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]),
    )
    .unwrap();

    // 还没投（agent 收件是 queued）⇒ 列表看不到它，详情也不能看得到
    assert!(
        inbox_message(&db, &out.message_id, &a("ade@legion.local"))
            .unwrap()
            .is_none(),
        "还没投递的信，详情不该读得到 —— 详情必须跟 inbox 同一个视野"
    );
    // ⚠️ 对照组：`read_message` 读得到（它只看「是发件人还是收件人」、不看投递状态）
    //    —— 两者差别就在这儿，别拿 read_message 当详情入口。
    assert!(read_message(&db, &out.message_id, &a("ade@legion.local"))
        .unwrap()
        .is_some());
}

#[test]
fn inbox_message_hides_other_peoples_delivered_mail() {
    let db = fresh();
    let out = post(
        &db,
        fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]),
    )
    .unwrap();
    deliver(&db, &out.message_id, "ade@legion.local", None);

    assert!(
        inbox_message(&db, &out.message_id, &a("cet@legion.local"))
            .unwrap()
            .is_none(),
        "别人的收件箱里的信，详情跑出来了"
    );
}

#[test]
fn inbox_message_hides_sent_mail_not_addressed_to_the_user() {
    // 用户自己发出去的信（发件人是 user）不在她的收件箱里 —— 详情不该返回
    // （read_message 会返回：它是 is_sender 可见）
    let db = fresh();
    let out = post(
        &db,
        fanout("user@legion.local", &["adai@legion.local"], &[], &[]),
    )
    .unwrap();

    assert!(
        inbox_message(&db, &out.message_id, &a("user@legion.local"))
            .unwrap()
            .is_none(),
        "发出去的信不在收件箱里，详情不该看得到"
    );
}

#[test]
fn inbox_message_missing_id_is_none() {
    let db = fresh();
    assert!(inbox_message(&db, "m_no_such", &a("user@legion.local"))
        .unwrap()
        .is_none());
}

// ═══════════════════ inbox：只读 delivered ═══════════════════

#[test]
fn inbox_excludes_queued_by_default() {
    let db = fresh();
    post(
        &db,
        fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]),
    )
    .unwrap();

    let got = inbox(&db, &InboxQuery::new(a("ade@legion.local"))).unwrap();
    assert!(
        got.is_empty(),
        "还在 queued 的信出现在 inbox 里了 —— agent 会看到泵还没送的东西"
    );

    // 送过之后才出现
    let msg_id = db
        .with(|c| Ok(c.query_row("SELECT id FROM mail_message", [], |r| r.get::<_, String>(0))?))
        .unwrap();
    deliver(&db, &msg_id, "ade@legion.local", None);

    let got = inbox(&db, &InboxQuery::new(a("ade@legion.local"))).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, msg_id);
}

#[test]
fn inbox_matches_by_normalised_address() {
    let db = fresh();
    let out = post(
        &db,
        fanout("xiaoyue@legion.local", &["Ade@Legion.Local"], &[], &[]),
    )
    .unwrap();
    deliver(&db, &out.message_id, "ade@legion.local", None);

    // ⚠️ 查询侧也故意用**大小写混乱**的地址：
    //    存进去的是 key()（小写），查的也得走 key()。
    //    这里如果只传全小写，`key()` 和原文恰好相等，这条测试就白验了一半。
    let got = inbox(&db, &InboxQuery::new(a("ADE@Legion.Local"))).unwrap();
    assert_eq!(got.len(), 1, "按规范化地址查应该查到（查询侧也得规范化）");
}

#[test]
fn inbox_excludes_other_peoples_mail() {
    let db = fresh();
    let out = post(
        &db,
        fanout(
            "xiaoyue@legion.local",
            &["ade@legion.local", "cet@legion.local"],
            &[],
            &[],
        ),
    )
    .unwrap();
    deliver(&db, &out.message_id, "ade@legion.local", None);
    deliver(&db, &out.message_id, "cet@legion.local", None);

    let ade = inbox(&db, &InboxQuery::new(a("ade@legion.local"))).unwrap();
    assert_eq!(ade.len(), 1);
    assert_eq!(ade[0].mine, Mine::Recipient(Role::To));

    let rush = inbox(&db, &InboxQuery::new(a("rush@legion.local"))).unwrap();
    assert!(rush.is_empty(), "别人的信跑进这个人的收件箱了");
}

#[test]
fn inbox_never_leaks_bcc() {
    let db = fresh();
    let out = post(
        &db,
        fanout(
            "xiaoyue@legion.local",
            &["ade@legion.local"],
            &[],
            &["er@legion.local"],
        ),
    )
    .unwrap();
    deliver(&db, &out.message_id, "ade@legion.local", None);

    let got = inbox(&db, &InboxQuery::new(a("ade@legion.local"))).unwrap();
    assert_eq!(got.len(), 1);
    assert!(
        got[0].bcc.is_empty(),
        "inbox 绕过了可见性重算 —— 这里有第二个 bcc 泄漏口"
    );
}

#[test]
fn inbox_filters_by_pack() {
    let db = fresh();
    let m1 = post(
        &db,
        fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]),
    )
    .unwrap();
    let m2 = post(
        &db,
        fanout("cet@legion.local", &["ade@legion.local"], &[], &[]),
    )
    .unwrap();

    deliver(&db, &m1.message_id, "ade@legion.local", Some("pk_1"));
    deliver(&db, &m2.message_id, "ade@legion.local", Some("pk_2"));

    let pack1 = inbox(&db, &InboxQuery::new(a("ade@legion.local")).pack("pk_1")).unwrap();
    assert_eq!(pack1.len(), 1);
    assert_eq!(pack1[0].id, m1.message_id);
}

#[test]
fn inbox_respects_since() {
    let db = fresh();
    let old = post(
        &db,
        fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]),
    )
    .unwrap();
    let new = post(
        &db,
        fanout("cet@legion.local", &["ade@legion.local"], &[], &[]),
    )
    .unwrap();
    backdate(&db, &old.message_id, "2020-01-01T00:00:00Z");
    backdate(&db, &new.message_id, "2026-06-01T00:00:00Z");
    deliver(&db, &old.message_id, "ade@legion.local", None);
    deliver(&db, &new.message_id, "ade@legion.local", None);

    let got = inbox(
        &db,
        &InboxQuery::new(a("ade@legion.local")).since("2025-01-01T00:00:00Z"),
    )
    .unwrap();
    assert_eq!(got.len(), 1, "since 没把旧信挡掉");
    assert_eq!(got[0].id, new.message_id);
}

#[test]
fn inbox_rejects_bad_since() {
    let db = fresh();
    let err = inbox(
        &db,
        // ⚠️ 字符串比较下，"2026" 小于任何 "2026-…" ⇒ 会静默返回**全部**
        &InboxQuery::new(a("ade@legion.local")).since("2026"),
    )
    .expect_err("格式不对的 since 必须报错，不能靠字典序凑答案");
    match err {
        ReadError::BadSince(s) => assert_eq!(s, "2026"),
        other => panic!("错误类型不对：{other}"),
    }
}

#[test]
fn inbox_orders_newest_first() {
    let db = fresh();
    let older = post(
        &db,
        fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]),
    )
    .unwrap();
    let newer = post(
        &db,
        fanout("cet@legion.local", &["ade@legion.local"], &[], &[]),
    )
    .unwrap();
    backdate(&db, &older.message_id, "2026-01-01T00:00:00Z");
    backdate(&db, &newer.message_id, "2026-06-01T00:00:00Z");
    deliver(&db, &older.message_id, "ade@legion.local", None);
    deliver(&db, &newer.message_id, "ade@legion.local", None);

    let got = inbox(&db, &InboxQuery::new(a("ade@legion.local"))).unwrap();
    assert_eq!(got[0].id, newer.message_id, "新的应该排前面");
    assert_eq!(got[1].id, older.message_id);
}

#[test]
fn inbox_limit_is_capped_not_rejected() {
    let db = fresh();
    for _ in 0..3 {
        let out = post(
            &db,
            fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]),
        )
        .unwrap();
        deliver(&db, &out.message_id, "ade@legion.local", None);
    }

    // 要一万条 ⇔ 实际拿到全部 3 条（不报错，但被压到上限之内）
    let got = inbox(&db, &InboxQuery::new(a("ade@legion.local")).limit(10_000)).unwrap();
    assert_eq!(got.len(), 3);
    assert!(MAX_INBOX_LIMIT >= got.len());

    let two = inbox(&db, &InboxQuery::new(a("ade@legion.local")).limit(2)).unwrap();
    assert_eq!(two.len(), 2, "正常 limit 应该生效");
}

// ═══════════════════ pending：泵的视野 ═══════════════════

#[test]
fn pending_lists_only_queued_for_that_address() {
    let db = fresh();
    let out = post(
        &db,
        fanout(
            "xiaoyue@legion.local",
            &["ade@legion.local", "cet@legion.local"],
            &[],
            &[],
        ),
    )
    .unwrap();
    deliver(&db, &out.message_id, "cet@legion.local", None);

    let p = pending(&db, &a("ade@legion.local"), 50).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].message_id, out.message_id);
    assert_eq!(p[0].attempts, 0);
    assert!(p[0].next_try_at.is_none());

    let p = pending(&db, &a("cet@legion.local"), 50).unwrap();
    assert!(p.is_empty(), "已经投出去的信还排在队列里 —— 泵会重复投");
}

/// ⭐⭐ **泵看到的通道名 = 库里那一列**，不是从 `from_addr` 推的（#1241）
///
/// 真机：微信来信的 `from_addr` 是 `o9cq…@im.wechat`，后缀不是 `.local`
/// ⇒ `Address::parse` 推成 `email`；而 `channel` 列是 weixin adapter 写的 `"weixin"`。
/// 两个值在这封信上是**不同的** —— 要是相等，这条测试就验不到东西。
#[test]
fn pending_reads_channel_from_the_column_not_from_address_suffix() {
    let db = fresh();
    let wx_from = "o9cq80yv5zbbqgsbubdsa0th88qe@im.wechat";
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::WEIXIN.to_string()),
        a(wx_from),
        "怎么样啦？",
    );
    m.recipients = vec![NewRecipient::to(a("ade@legion.local"))];
    m.body_text = Some("正文".to_string());
    let out = post(&db, m).unwrap();

    let p = pending(&db, &a("ade@legion.local"), 50).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].message_id, out.message_id);

    // 前提：同一个地址上，两种读法真的不一样
    assert_eq!(
        p[0].from.channel().as_str(),
        "email",
        "前提变了：后缀推断已经能认出 im.wechat ⇒ 这条测试不再证明任何东西"
    );

    // 判据：泵视野里的通道名是库里那一列
    assert_eq!(
        p[0].channel,
        Channel::WEIXIN,
        "泵看到的通道名得是库里那一列（weixin），不是地址推出来的 email"
    );
}

// ═══════════════════ 正文三态 / 附件 ═══════════════════

#[test]
fn gone_body_is_explicit_not_silently_empty() {
    let db = fresh();
    let mut m = fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]);
    m.body_text = None;
    m.body_storage = BodyStorage::Gone;
    let out = post(&db, m).unwrap();

    let v = read_message(&db, &out.message_id, &a("ade@legion.local"))
        .unwrap()
        .unwrap();

    assert_eq!(v.body_storage, BodyStorage::Gone);
    assert!(v.body_text.is_none());
    assert!(
        !v.body_available(),
        "gone 的信不该报「正文可读」——调用方要知道原文已经不在了，不是「这封信没内容」"
    );
}

#[test]
fn ref_body_points_at_source() {
    let db = fresh();
    let mut m = fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]);
    m.body_text = None;
    m.body_storage = BodyStorage::Ref;
    m.body_ref = Some("gitea:https://gitea/issue/817".to_string());
    let out = post(&db, m).unwrap();

    let v = read_message(&db, &out.message_id, &a("ade@legion.local"))
        .unwrap()
        .unwrap();

    assert_eq!(v.body_storage, BodyStorage::Ref);
    assert_eq!(v.body_ref.as_deref(), Some("gitea:https://gitea/issue/817"));
    assert!(v.body_available(), "ref 有指针 ⇒ 源头还在，可以去拉");
}

#[test]
fn attachment_metadata_comes_back_without_bytes() {
    let db = fresh();
    let mut m = fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]);
    m.attachments = vec![
        NewAttachment {
            filename: Some("截图.png".to_string()),
            mime: Some("image/png".to_string()),
            storage: AttachStorage::Inline {
                data: vec![0u8; 1234],
            },
        },
        NewAttachment {
            filename: Some("a.pdf".to_string()),
            mime: None,
            storage: AttachStorage::Ref {
                uri: "gitea:https://gitea/att/1".to_string(),
            },
        },
    ];
    let out = post(&db, m).unwrap();

    let v = read_message(&db, &out.message_id, &a("ade@legion.local"))
        .unwrap()
        .unwrap();

    assert_eq!(v.attachments.len(), 2);
    assert_eq!(v.attachments[0].filename.as_deref(), Some("截图.png"));
    assert_eq!(v.attachments[0].storage, "inline");
    assert_eq!(
        v.attachments[0].size_bytes, 1234,
        "inline 附件的大小要能看出来，否则「库要炸了没」没法判断"
    );
    assert_eq!(v.attachments[1].storage, "ref");
    assert_eq!(
        v.attachments[1].uri.as_deref(),
        Some("gitea:https://gitea/att/1")
    );
    assert_eq!(
        v.attachments[1].mime, "application/octet-stream",
        "没给 mime 时应该是兜底值"
    );
    // ⚠️ 类型上就拿不到 inline_data —— 这条注释就是那条保证。
}

#[test]
fn outbound_direction_survives_round_trip() {
    let db = fresh();
    let mut m = fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]);
    m.direction = Direction::Out;
    let out = post(&db, m).unwrap();

    let v = read_message(&db, &out.message_id, &a("xiaoyue@legion.local"))
        .unwrap()
        .unwrap();
    assert_eq!(v.direction, Direction::Out);
}

// ─────────────────── queued_count（inbox 报「还有几封没投」用）───────────────────

/// 落地就是 0 —— 「没人找你」和「读不到」必须能分开。
#[test]
fn queued_count_is_zero_when_nobody_wrote() {
    let db = fresh();
    assert_eq!(queued_count(&db, &a("ade@legion.local")).unwrap(), 0);
}

/// ⚠️ 这条守的是**静默丢失**：信已经进了邮局，但泵没投。
/// 如果 `inbox` 只说「空」，agent 会得出「没人找我」——而信就躺在那儿。
#[test]
fn queued_count_counts_what_inbox_cannot_see() {
    let db = fresh();
    let out = post(
        &db,
        fanout("xiaoyue@legion.local", &["ade@legion.local"], &[], &[]),
    )
    .unwrap();

    // 还没投 ⇒ inbox 空，但欠着一封
    assert!(inbox(&db, &InboxQuery::new(a("ade@legion.local")))
        .unwrap()
        .is_empty());
    assert_eq!(queued_count(&db, &a("ade@legion.local")).unwrap(), 1);

    // 投了就变成 0
    deliver(&db, &out.message_id, "ade@legion.local", Some("p_1"));
    assert_eq!(
        inbox(&db, &InboxQuery::new(a("ade@legion.local")))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(queued_count(&db, &a("ade@legion.local")).unwrap(), 0);
}

/// 只算自己的 —— 别人欠的不算在我头上。
#[test]
fn queued_count_is_per_address() {
    let db = fresh();
    post(
        &db,
        fanout(
            "xiaoyue@legion.local",
            &["ade@legion.local"],
            &[],
            &["er@legion.local"],
        ),
    )
    .unwrap();

    assert_eq!(queued_count(&db, &a("ade@legion.local")).unwrap(), 1);
    assert_eq!(
        queued_count(&db, &a("er@legion.local")).unwrap(),
        1,
        "bcc 也要算"
    );
    assert_eq!(queued_count(&db, &a("stranger@legion.local")).unwrap(), 0);
}

// ─────────────────── 读侧的 disposition ───────────────────// ⭐ #1032：这里曾有两条读侧测试（`inbox_returns_the_disposition_that_was_written` /
// `unknown_disposition_in_db_is_an_error_not_a_reply`）。字段删了，两条都没对象了。
// 它们守的「库里脏值不能默认成 reply」那条纪律 —— 现在整个字段不存在，脏值无从谈起。

// ─────────────── 授信态（#1062 / v6 的 `mail_contact`）───────────────

// ⚠️ 下面两条走**完整链路**：`post()` 落库 → 泵投递 → `inbox()` 读出。
//
// 只在 `trust.rs` 的单元测试里验 `resolve()` 不够（B1 的教训：
// 断言必须走 `inbox()`）—— 打标可能写在 `resolve` 里对，但
// **`build_visible` 忘了调它**，那时候单元测试全绿、agent 还是看不到标记。

/// 一封从指定地址来的信，投给 `ade`。
fn mail_from(db: &Db, from: &str) -> String {
    let out = post(db, fanout(from, &["ade@legion.local"], &[], &[])).expect("落信失败");
    deliver(db, &out.message_id, "ade@legion.local", None);
    out.message_id
}

/// ⭐ 授信态要真的从 `inbox()` 里出来。
///
/// # 三态各一条（同一批信）
///
/// | 发信人 | 期望 |
/// |---|---|
/// | `xiaoyue@legion.local` | `Local { agent: "xiaoyue" }` |
/// | `someone@qq.com` | `Unknown` |
/// | `xuan@weixin.local` | **`Unknown`** —— `Scope::Local` 但**不是**家里人 |
///
/// ⚠️ 最后一条是这条测试真正守的东西：拿 `is_local()` 当判据就会把它升成
/// `Local`（微信 adapter 的正常来信被当成自己人）。
#[test]
fn inbox_carries_from_trust_three_states() {
    let db = fresh();
    mail_from(&db, "xiaoyue@legion.local");
    mail_from(&db, "someone@qq.com");
    mail_from(&db, "xuan@weixin.local");

    let got = inbox(&db, &InboxQuery::new(a("ade@legion.local"))).unwrap();
    assert_eq!(got.len(), 3, "三封都该在收件箱里");

    // ⚠️ 按 from 找，不按顺序 —— 排序是按 created_at DESC，同一秒内不稳定
    let trust_of = |addr: &str| -> legion_mail::FromTrust {
        got.iter()
            .find(|m| m.from.key() == addr)
            .unwrap_or_else(|| panic!("收件箱里没有来自 {addr} 的信"))
            .from_trust
            .clone()
    };

    assert_eq!(
        trust_of("xiaoyue@legion.local"),
        legion_mail::FromTrust::Local {
            agent: "xiaoyue".to_string()
        },
        "家里人是 Local"
    );
    assert_eq!(
        trust_of("someone@qq.com"),
        legion_mail::FromTrust::Unknown,
        "没登记的公网地址是 Unknown"
    );
    assert_eq!(
        trust_of("xuan@weixin.local"),
        legion_mail::FromTrust::Unknown,
        "⚠️ weixin.local 不是家里人 —— 拿 is_local() 当判据会把它升成 Local"
    );
}

/// ⭐ 登记之后**同一封老信**改口成 `Registered` —— 「读取时算」的直接后果。
///
/// 这条同时钉住了 C1 的代价：**历史信显示的是现在的 label**，不是当时的。
/// 谁想要「当时的判断」，得另存快照（现在没做，见 `trust` 模块文档）。
#[test]
fn registering_someone_changes_existing_mail() {
    let db = fresh();
    mail_from(&db, "laopo@qq.com");

    let before = inbox(&db, &InboxQuery::new(a("ade@legion.local"))).unwrap();
    assert_eq!(before.len(), 1);
    assert_eq!(
        before[0].from_trust,
        legion_mail::FromTrust::Unknown,
        "还没登记时是陌生人"
    );

    // 用户登记她
    db.with(|c| {
        legion_mail::remember(c, &a("laopo@qq.com"), "老婆", None, "2026-11-27T00:00:00Z")?;
        Ok(())
    })
    .unwrap();

    let after = inbox(&db, &InboxQuery::new(a("ade@legion.local"))).unwrap();
    assert_eq!(after.len(), 1, "登记不该动老信");
    assert_eq!(
        after[0].from_trust,
        legion_mail::FromTrust::Registered {
            label: "老婆".to_string()
        },
        "登记后同一封老信改口成 Registered（读取时算，不是落库快照）"
    );
}

/// ⚠️ 登记表**不存在**时 `inbox()` 照旧能读，全员 `Unknown`。
///
/// 这是 #1062 的 E 条，而且是**最贵的那类回归**：读信不该
/// 因为一张新表没建好而整个挂掉。
#[test]
fn inbox_still_works_without_contact_table() {
    let db = fresh();
    // 造「表不在」的状态。两种造成它的事真实存在：
    //   ① 用户还没升级（只跑到 v5）② 库被嵌了别的工具改过
    // 从外面造不出「只跑到 v5」（`V1..V5` 是私有的），
    // 而 `migrate()` 是幂等的 —— 把表删了就是同一个故障面。
    db.with(|c| {
        c.execute("DROP TABLE mail_contact", [])?;
        Ok(())
    })
    .expect("drop 失败则这条测试等于没跑");

    let mid = mail_from(&db, "someone@qq.com");
    assert!(!mid.is_empty());

    let got =
        inbox(&db, &InboxQuery::new(a("ade@legion.local"))).expect("登记表不在时 inbox 不该失败");
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0].from_trust,
        legion_mail::FromTrust::Unknown,
        "表不在 ⇒ 全员 Unknown，不是 panic 也不是拒收"
    );
}
