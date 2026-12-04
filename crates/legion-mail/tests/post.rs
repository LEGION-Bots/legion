//! 0-4a 落信的验收。
//!
//! 这些测试走的是**adapter 将来真会用的那条公开 API**（`post()`），
//! 不是绕过它直接写 SQL —— 否则测的是「表建对了」，不是「落信对了」。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::post::{
    post, AttachStorage, BodyStorage, Direction, NewAttachment, NewMessage, NewRecipient,
    PostError, Role,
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

/// 内部消息的最小形态：`legion` 通道 + 一个 to 收件人。
fn basic(from: &str, to: &str, subject: &str) -> NewMessage {
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a(from),
        subject,
    );
    m.body_text = Some("正文".to_string());
    m.recipients = vec![NewRecipient::to(a(to))];
    m
}

fn count(db: &Db, sql: &str) -> i64 {
    db.with(|c| Ok(c.query_row(sql, [], |r| r.get(0))?))
        .unwrap()
}

// ─────────────────── 基本落信 ───────────────────

#[test]
fn post_lands_thread_message_and_recipients() {
    let db = fresh();
    let out = post(
        &db,
        basic("xiaoyue@legion.local", "ade@legion.local", "在吗"),
    )
    .unwrap();

    assert!(out.inserted);
    assert!(out.thread_created);
    assert_eq!(count(&db, "SELECT count(*) FROM mail_thread"), 1);
    assert_eq!(count(&db, "SELECT count(*) FROM mail_message"), 1);
    assert_eq!(count(&db, "SELECT count(*) FROM mail_recipient"), 1);

    // 串结完账：msg_count = 1，last_at 已被更新
    db.with(|c| {
        let (n, last): (i64, String) = c.query_row(
            "SELECT msg_count, last_at FROM mail_thread WHERE id = ?1",
            [&out.thread_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(n, 1);
        assert!(last.ends_with('Z'), "时间戳不是 UTC：{last}");
        Ok(())
    })
    .unwrap();
}

#[test]
fn addresses_are_stored_normalised() {
    let db = fresh();
    post(
        &db,
        basic("Xiaoyue@Legion.local", "ADE@legion.local", "大小写"),
    )
    .unwrap();
    db.with(|c| {
        let (from, to): (String, String) = c.query_row(
            "SELECT m.from_addr, r.addr FROM mail_message m
               JOIN mail_recipient r ON r.message_id = m.id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(from, "xiaoyue@legion.local");
        assert_eq!(to, "ade@legion.local");
        Ok(())
    })
    .unwrap();
}

#[test]
fn size_bytes_is_computed_not_trusted() {
    let db = fresh();
    let mut m = basic("xiaoyue@legion.local", "ade@legion.local", "长度");
    m.body_text = Some("12345".to_string()); // 5 字节
    m.body_html = Some("<p>ab</p>".to_string()); // 9 字节
    let out = post(&db, m).unwrap();

    db.with(|c| {
        let n: i64 = c.query_row(
            "SELECT size_bytes FROM mail_message WHERE id = ?1",
            [&out.message_id],
            |r| r.get(0),
        )?;
        assert_eq!(n, 14);
        Ok(())
    })
    .unwrap();
}

// ─────────────────── 幂等 ───────────────────

#[test]
fn same_external_id_is_idempotent_not_an_error() {
    let db = fresh();
    let mut m = basic("ci@gitea.local", "xiaoyue@legion.local", "issue 817 有更新");
    m.channel = Channel::Local("gitea".to_string());
    m.external_id = Some("issue:817:comment:1".to_string());

    let first = post(&db, m.clone()).unwrap();
    assert!(first.inserted);

    let second = post(&db, m).unwrap();
    assert!(!second.inserted, "第二次应该判成幂等命中");
    assert_eq!(
        second.message_id, first.message_id,
        "幂等命中必须指回原来那封"
    );
    assert_eq!(second.thread_id, first.thread_id);
    assert_eq!(count(&db, "SELECT count(*) FROM mail_message"), 1);
    assert_eq!(count(&db, "SELECT count(*) FROM mail_recipient"), 1);
    // 幂等命中不该把串的计数又加一次
    assert_eq!(
        count(&db, "SELECT msg_count FROM mail_thread"),
        1,
        "重复落信把 msg_count 加多了"
    );
}

#[test]
fn same_external_id_on_different_channel_is_a_different_message() {
    let db = fresh();
    let mut g = basic("ci@gitea.local", "xiaoyue@legion.local", "同一串 id 不同源");
    g.channel = Channel::Local("gitea".to_string());
    g.external_id = Some("id:1".to_string());

    let mut w = basic(
        "xuan@weixin.local",
        "xiaoyue@legion.local",
        "同一串 id 不同源",
    );
    w.channel = Channel::Local("weixin".to_string());
    w.external_id = Some("id:1".to_string());

    assert!(post(&db, g).unwrap().inserted);
    assert!(post(&db, w).unwrap().inserted);
    assert_eq!(count(&db, "SELECT count(*) FROM mail_message"), 2);
}

// ─────────────────── 归串 ───────────────────

#[test]
fn external_key_groups_messages_into_one_thread() {
    let db = fresh();
    let mut m1 = basic("ci@gitea.local", "xiaoyue@legion.local", "issue 817");
    m1.channel = Channel::Local("gitea".to_string());
    m1.external_key = Some("gitea:issue:817".to_string());
    m1.external_id = Some("issue:817:opened".to_string());

    let mut m2 = m1.clone();
    m2.external_id = Some("issue:817:comment:2".to_string());
    m2.subject = "Re: issue 817".to_string(); // 标题变了，还是同一件事

    let o1 = post(&db, m1).unwrap();
    let o2 = post(&db, m2).unwrap();

    assert!(o1.thread_created);
    assert!(!o2.thread_created, "同一 external_key 不该新开串");
    assert_eq!(o1.thread_id, o2.thread_id);
    assert_eq!(count(&db, "SELECT count(*) FROM mail_thread"), 1);
    assert_eq!(count(&db, "SELECT msg_count FROM mail_thread"), 2);
}

#[test]
fn reply_joins_parent_thread() {
    let db = fresh();
    let parent = post(
        &db,
        basic("ade@legion.local", "xiaoyue@legion.local", "问你件事"),
    )
    .unwrap();

    let mut reply = basic("xiaoyue@legion.local", "ade@legion.local", "Re: 问你件事");
    reply.direction = Direction::Out;
    reply.in_reply_to = Some(parent.message_id.clone());

    let r = post(&db, reply).unwrap();
    assert!(!r.thread_created);
    assert_eq!(r.thread_id, parent.thread_id, "回信没并进父信的串");
    assert_eq!(count(&db, "SELECT count(*) FROM mail_thread"), 1);
}

/// ⚠️ **这条是 0-4a 的核心负向验证**：串断了必须报错，不能静默新开一条串。
#[test]
fn unknown_parent_is_an_error_not_a_new_thread() {
    let db = fresh();
    let mut m = basic(
        "xiaoyue@legion.local",
        "ade@legion.local",
        "Re: 我没见过的那封",
    );
    m.in_reply_to = Some("m_并不存在".to_string());

    let e = post(&db, m).expect_err("父信不存在必须报错");
    assert!(
        matches!(e, PostError::UnknownParent(_)),
        "错误类型不对：{e}"
    );
    // 关键：不许留下半条串
    assert_eq!(
        count(&db, "SELECT count(*) FROM mail_thread"),
        0,
        "报错之后留下了空串 —— 事务没回滚"
    );
    assert_eq!(count(&db, "SELECT count(*) FROM mail_message"), 0);
}

/// ⚠️ 钉住「不靠 subject 归串」：两条同名的信必须是两条串。
///
/// 这条如果红了，说明有人加了「同 subject 合并」的启发式 ——
/// 那会把两个不同的人说的「我觉得可以」并成一个对话。
#[test]
fn same_subject_stays_in_separate_threads() {
    let db = fresh();
    let o1 = post(
        &db,
        basic("ade@legion.local", "xiaoyue@legion.local", "进度"),
    )
    .unwrap();
    let o2 = post(
        &db,
        basic("er@legion.local", "xiaoyue@legion.local", "进度"),
    )
    .unwrap();

    assert!(o2.thread_created, "同 subject 被并成了一条串");
    assert_ne!(o1.thread_id, o2.thread_id);
    assert_eq!(count(&db, "SELECT count(*) FROM mail_thread"), 2);
}

/// ⚠️ **事务原子性**：中途失败（这里是触发器人为报错）必须把**已经插进去的串**一起回滚。
///
/// 为什么需要单独一条：`unknown_parent_is_an_error_not_a_new_thread` 里
/// 报错发生在插串**之前**，所以那条测试**测不到事务**。
/// 这条把失败点挪到插串之后、提交之前 —— 没有事务的话会留下一条空串，
/// 而空串的症状是「下一次同一件事的信并进一个什么都没有的对话」，看起来正常。
#[test]
fn failure_midway_rolls_back_the_thread_too() {
    let db = fresh();
    // 人为让信的插入失败
    db.with(|c| {
        c.execute_batch(
            "CREATE TRIGGER boom BEFORE INSERT ON mail_message
             BEGIN SELECT RAISE(ABORT, 'boom'); END;",
        )?;
        Ok(())
    })
    .unwrap();

    let mut m = basic("ci@gitea.local", "xiaoyue@legion.local", "会中途炸");
    m.channel = Channel::Local("gitea".to_string());
    m.external_key = Some("gitea:issue:999".to_string());

    assert!(post(&db, m).is_err(), "触发器应该让落信失败");
    assert_eq!(
        count(&db, "SELECT count(*) FROM mail_thread"),
        0,
        "中途失败留下了空串 —— 事务没回滚"
    );
}

// ─────────────────── 收件人 ───────────────────

#[test]
fn recipient_roles_are_one_row_each() {
    let db = fresh();
    let mut m = basic("xuan@qq.com", "xiaoyue@legion.local", "群发");
    m.recipients = vec![
        NewRecipient::to(a("xiaoyue@legion.local")),
        NewRecipient::cc(a("ade@legion.local")),
        NewRecipient::bcc(a("er@legion.local")),
    ];
    let out = post(&db, m).unwrap();

    db.with(|c| {
        let mut st =
            c.prepare("SELECT addr, role FROM mail_recipient WHERE message_id = ?1 ORDER BY role")?;
        let rows: Vec<(String, String)> = st
            .query_map([&out.message_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(
            rows,
            vec![
                ("er@legion.local".to_string(), "bcc".to_string()),
                ("ade@legion.local".to_string(), "cc".to_string()),
                ("xiaoyue@legion.local".to_string(), "to".to_string()),
            ]
        );
        Ok(())
    })
    .unwrap();
}

/// ⚠️ 密送不能是 `mail_message` 上的字段 —— 这里钉住「它只以行的形式存在」。
#[test]
fn bcc_is_not_a_column_on_the_message() {
    let db = fresh();
    db.with(|c| {
        let n: i64 = c.query_row(
            "SELECT count(*) FROM pragma_table_info('mail_message') WHERE name LIKE '%bcc%'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(n, 0, "mail_message 上出现了 bcc 列 —— 密送会当场穿帮");
        Ok(())
    })
    .unwrap();
}

#[test]
fn duplicate_recipient_is_caught_by_normalised_key() {
    let db = fresh();
    let mut m = basic("xuan@qq.com", "xiaoyue@legion.local", "重复收件人");
    m.recipients = vec![
        NewRecipient::to(a("ade@legion.local")),
        NewRecipient::cc(a("ADE@legion.local")), // 大小写不同，同一个人
    ];
    let e = post(&db, m).expect_err("同一个人收两次必须被拦住");
    assert!(
        matches!(e, PostError::DuplicateRecipient(ref k) if k == "ade@legion.local"),
        "错误类型不对：{e}"
    );
}

#[test]
fn message_without_recipient_is_rejected() {
    let db = fresh();
    let mut m = basic("xuan@qq.com", "xiaoyue@legion.local", "没写收件人");
    m.recipients.clear();
    assert!(matches!(
        post(&db, m).expect_err("零收件人必须被拦"),
        PostError::NoRecipient
    ));
}

// ─────────────────── 正文三态 ───────────────────

#[test]
fn inline_without_body_is_rejected() {
    let db = fresh();
    let mut m = basic("xuan@qq.com", "xiaoyue@legion.local", "空");
    m.body_text = None;
    assert!(matches!(
        post(&db, m).expect_err("inline 没正文必须被拦"),
        PostError::InlineWithoutBody
    ));
}

#[test]
fn ref_without_pointer_is_rejected() {
    let db = fresh();
    let mut m = basic("xuan@qq.com", "xiaoyue@legion.local", "指针");
    m.body_text = None;
    m.body_storage = BodyStorage::Ref;
    assert!(matches!(
        post(&db, m).expect_err("ref 没指针必须被拦"),
        PostError::RefWithoutPointer
    ));
}

#[test]
fn ref_with_body_is_rejected() {
    let db = fresh();
    let mut m = basic("xuan@qq.com", "xiaoyue@legion.local", "又存指针又存正文");
    m.body_storage = BodyStorage::Ref;
    m.body_ref = Some("imap:42".to_string());
    assert!(matches!(
        post(&db, m).expect_err("两个真相必须被拦"),
        PostError::RefWithBody
    ));
}

#[test]
fn gone_with_content_is_rejected() {
    let db = fresh();
    let mut m = basic("xuan@qq.com", "xiaoyue@legion.local", "gone 还有正文");
    m.body_storage = BodyStorage::Gone;
    assert!(matches!(
        post(&db, m).expect_err("gone 还带正文必须被拦"),
        PostError::GoneWithContent
    ));
}

#[test]
fn inbound_ref_message_lands() {
    let db = fresh();
    let mut m = basic("xuan@qq.com", "xiaoyue@legion.local", "邮件入站");
    m.channel = Channel::Email;
    m.body_text = None;
    m.body_storage = BodyStorage::Ref;
    m.body_ref = Some("imap:uid:99".to_string());
    m.external_id = Some("<abc@qq.com>".to_string());
    let out = post(&db, m).unwrap();

    db.with(|c| {
        let (s, r): (String, Option<String>) = c.query_row(
            "SELECT body_storage, body_ref FROM mail_message WHERE id = ?1",
            [&out.message_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(s, "ref");
        assert_eq!(r.as_deref(), Some("imap:uid:99"));
        Ok(())
    })
    .unwrap();
}

/// ⭐ **出站必须 inline**：发出去之后手里这份是唯一一份。
#[test]
fn outbound_cannot_store_only_a_pointer() {
    let db = fresh();
    let mut m = basic("xiaoyue@legion.local", "xuan@qq.com", "回信");
    m.channel = Channel::Email;
    m.direction = Direction::Out;
    m.body_text = None;
    m.body_storage = BodyStorage::Ref;
    m.body_ref = Some("smtp:sent".to_string());
    assert!(matches!(
        post(&db, m).expect_err("出站走 ref 必须被拦"),
        PostError::OutboundMustBeInline
    ));
}

// ─────────────────── 附件 ───────────────────

#[test]
fn attachments_land_with_four_storages() {
    let db = fresh();
    let mut m = basic("xuan@qq.com", "xiaoyue@legion.local", "带附件");
    m.attachments = vec![
        NewAttachment {
            filename: Some("看这个.png".to_string()),
            mime: Some("image/png".to_string()),
            storage: AttachStorage::Ref {
                uri: "https://gitea/attachments/1".to_string(),
            },
        },
        NewAttachment {
            filename: Some("大文件.zip".to_string()),
            mime: None,
            storage: AttachStorage::Blob {
                path: "/var/legion/blob/ab/cd".to_string(),
                size: 4096,
            },
        },
        NewAttachment {
            filename: None,
            mime: None,
            storage: AttachStorage::Inline {
                data: vec![1, 2, 3, 4],
            },
        },
        NewAttachment {
            filename: Some("过期了.jpg".to_string()),
            mime: Some("image/jpeg".to_string()),
            storage: AttachStorage::Gone,
        },
    ];
    let out = post(&db, m).unwrap();

    db.with(|c| {
        let mut st = c.prepare(
            "SELECT storage, size_bytes, mime FROM mail_attachment
              WHERE message_id = ?1 ORDER BY storage",
        )?;
        let rows: Vec<(String, i64, String)> = st
            .query_map([&out.message_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(
            rows,
            vec![
                (
                    "blob".to_string(),
                    4096,
                    "application/octet-stream".to_string()
                ),
                ("gone".to_string(), 0, "image/jpeg".to_string()),
                (
                    "inline".to_string(),
                    4,
                    "application/octet-stream".to_string()
                ),
                ("ref".to_string(), 0, "image/png".to_string()),
            ],
            "附件四态没按预期落表（mime 默认值、size 自算）"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn deleting_message_cascades_to_recipients_and_attachments() {
    let db = fresh();
    let mut m = basic("xuan@qq.com", "xiaoyue@legion.local", "删了就都没");
    m.recipients.push(NewRecipient::cc(a("ade@legion.local")));
    m.attachments = vec![NewAttachment {
        filename: None,
        mime: None,
        storage: AttachStorage::Inline { data: vec![9] },
    }];
    let out = post(&db, m).unwrap();

    db.with(|c| {
        c.execute("DELETE FROM mail_message WHERE id = ?1", [&out.message_id])?;
        let left: i64 = c.query_row(
            "SELECT (SELECT count(*) FROM mail_recipient)
                  + (SELECT count(*) FROM mail_attachment)",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(left, 0, "删信留下了孤儿收件记录/附件");
        Ok(())
    })
    .unwrap();
}

// ─────────────────── headers / refs ───────────────────

#[test]
fn headers_and_refs_round_trip_as_json() {
    let db = fresh();
    let mut m = basic("ci@gitea.local", "xiaoyue@legion.local", "带私货");
    m.refs = vec!["m_aaa".to_string(), "m_bbb".to_string()];
    m.headers = serde_json::json!({ "gitea_label": "P1", "issue_number": 817 });
    let out = post(&db, m).unwrap();

    db.with(|c| {
        let (refs, headers): (String, String) = c.query_row(
            "SELECT refs, headers FROM mail_message WHERE id = ?1",
            [&out.message_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let refs: Vec<String> = serde_json::from_str(&refs).unwrap();
        assert_eq!(refs, vec!["m_aaa".to_string(), "m_bbb".to_string()]);
        let headers: serde_json::Value = serde_json::from_str(&headers).unwrap();
        assert_eq!(headers["issue_number"], 817);
        Ok(())
    })
    .unwrap();
}

// ─────────────────── 枚举串跟 schema 对齐 ───────────────────

/// `Role::To/Cc/Bcc` 的字符串必须跟 schema 的 CHECK 一致。
/// 改枚举忘了改 DDL（或反过来）会在这里先红，而不是等到运行时写库失败。
#[test]
fn enum_strings_match_schema_check() {
    assert_eq!(Role::To.as_str(), "to");
    assert_eq!(Role::Cc.as_str(), "cc");
    assert_eq!(Role::Bcc.as_str(), "bcc");
    assert_eq!(BodyStorage::Inline.as_str(), "inline");
    assert_eq!(BodyStorage::Ref.as_str(), "ref");
    assert_eq!(BodyStorage::Gone.as_str(), "gone");
    assert_eq!(Direction::In.as_str(), "in");
    assert_eq!(Direction::Out.as_str(), "out");
}

// ═══════════════════════════════════════════════════════════════════════
// 唯一索引是幂等的**最后一道防线** —— 应用层「先查后插」挡不住的并发
// ═══════════════════════════════════════════════════════════════════════
//
// ⚠️ 这两条测试是补上的：期 0 原文要求「删掉唯一索引 ⇒ 重发测试红」，
//    而实测把 `ux_mail_message_ext` 从 UNIQUE 降成普通索引，`post` 那 24 条
//    **一条都不红** —— 因为 `same_external_id_is_idempotent_not_an_error`
//    验的是 `post()` 里「先查后插」，不是索引。
//
//    也就是说：索引这条防线此前没有任何闸门。它错过的样子不是「重复落信」，
//    是**两个 legion 进程同时投同一条外部消息时**才重复 —— 而那种失败在
//    单进程的测试里永远不会出现，也不会报错。

fn insert_raw(db: &Db, id: &str, external_id: &str) -> Result<(), legion_core::db::DbError> {
    db.with(|c| {
        c.execute(
            "INSERT INTO mail_thread (id, channel, created_at, last_at)
             VALUES ('th_raw', 'gitea', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')
             ON CONFLICT DO NOTHING",
            [],
        )?;
        c.execute(
            "INSERT INTO mail_message
                 (id, thread_id, channel, external_id, from_addr, created_at)
             VALUES (?1, 'th_raw', 'gitea', ?2, 'ade@legion.local', '2026-01-01T00:00:00Z')",
            [id, external_id],
        )?;
        Ok(())
    })
}

/// 绕开 `post()` 的先查后插，直接插两次同一个 `(channel, external_id)`。
/// 第二次必须被**数据库**拒 —— 这是并发下唯一还站得住的防线。
#[test]
fn external_id_unique_index_rejects_duplicate_outside_post() {
    let db = fresh();
    insert_raw(&db, "m_a", "issue:817:comment:1").unwrap();
    let second = insert_raw(&db, "m_b", "issue:817:comment:1");

    assert!(
        second.is_err(),
        "第二个同 (channel, external_id) 的行必须被唯一索引拒，实际插成功了"
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM mail_message WHERE external_id = 'issue:817:comment:1'"
        ),
        1
    );
}

/// 结构闸门：直接读 `PRAGMA`，确认那个索引**声明的就是 UNIQUE**。
/// 跟行为闸门成对 —— 行为闸门红了不会告诉你是哪个索引掉了唯一性。
#[test]
fn external_id_index_is_declared_unique() {
    let db = fresh();
    let unique: i64 = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT \"unique\" FROM pragma_index_list('mail_message')
                  WHERE name = 'ux_mail_message_ext'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();

    assert_eq!(
        unique, 1,
        "ux_mail_message_ext 必须声明为 UNIQUE —— 它是并发的最后一道防线"
    );
}

// ═════════════════ 保留地址：user@legion.local（阶段四）═════════════════

/// 读一个收件人的 `(state, delivered_at)`。
fn recipient_state(db: &Db, addr: &str) -> (String, Option<String>) {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT state, delivered_at FROM mail_recipient WHERE addr = ?1",
            [addr],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .unwrap()
}

/// ⭐⭐ **人的信落库即终态，agent 的信仍然是 `queued`（等泵投）。**
///
/// # 这条守的到底是什么
///
/// 不是「`state` 那个字符串写对了」，是**「泵不会把 `user@legion.local` 当成一个 agent 去投」**。
///
/// 收件行默认 `state='queued'` ⇒ `who_has_mail` 把它拎出来 ⇒
/// `HostDeliverer::submit` 里 `agent_id_of` 拿到 `Ok("user")`、`agents` 表里没有 ⇒
/// `Err("没有这个 agent：user")` ⇒ `mark_failed` + 退避 ⇒ **每 60 秒失败一次，永远**。
///
/// ⚠️ 那是**静默**的：不报错、不 panic、界面上什么都没有，
/// 只在 `mail_recipient.last_error` 里躺着，而没人会去翻那一列。
///
/// # 为什么一封混合收件人的信才是有力的判据
///
/// 只测「发给 user 的信是 delivered」的话，一个「所有收件行都写 delivered」的
/// 实现照样绿 —— 而那会把**所有 agent 的信一起变成不投**。
/// 同一封信里一个 `user`、一个 `agent`，两个收件行必须一终态一待投。
#[test]
fn human_recipient_is_final_at_post_time_while_agent_stays_queued() {
    let db = fresh();
    let mut m = basic("adai@legion.local", "user@legion.local", "[变更] 写文档");
    m.recipients = vec![
        NewRecipient::to(a("user@legion.local")),
        NewRecipient::to(a("t1@legion.local")),
    ];
    post(&db, m).unwrap();

    let (user_state, user_at) = recipient_state(&db, "user@legion.local");
    assert_eq!(
        user_state, "delivered",
        "人的信落库就该是终态 —— 否则泵会拿它去投一个不存在的人，每 60 秒失败一次"
    );
    assert!(
        user_at.is_some(),
        "终态要有时刻：`delivered_at` 为空的话，通知中心分不出『刚发生』和『很久以前』"
    );

    // ── 对照组：同一条信里的 agent 收件行必须是 queued ──
    let (agent_state, agent_at) = recipient_state(&db, "t1@legion.local");
    assert_eq!(
        agent_state, "queued",
        "agent 的信还是要泵去投 —— 写死 delivered 就等于所有 agent 的信都不投了"
    );
    assert!(agent_at.is_none(), "还没投，不该有 delivered_at");
}

/// 大写形态落库后归一 —— 而 `is_human()` 必须跟着归一。
///
/// 不归一的后果同样静默：同一封 `User@legion.local` 在 `post()` 里判 false
/// （写成 `queued`），落库成小写后 `read` 里判 true —— 两副面孔。
#[test]
fn uppercase_reserved_address_still_lands_as_delivered() {
    let db = fresh();
    post(
        &db,
        basic("adai@legion.local", "User@legion.local", "[变更] 写文档"),
    )
    .unwrap();

    let (state, _) = recipient_state(&db, "user@legion.local");
    assert_eq!(state, "delivered", "大小写不该改变「这是个人」这个事实");
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM mail_recipient WHERE addr = 'user@legion.local'"
        ),
        1,
        "键要归一（`key()`）—— 大写形态落库会造出第二个收件人"
    );
}

/// ⭐ 泵的那一侧：`user@legion.local` **永远不出现在 `who_has_mail` 里**。
///
/// 上面两条证明「落库时是终态」，这条证明「泵真的看不见它」—— 两条合起来才
/// 等于「不会每 60 秒失败一次」。只测前者的话，一个把 `who_has_mail`
/// 改成 `state != 'failed'` 的实现照样绿，而那把 `queued` 一起放进来。
#[test]
fn pump_never_sees_the_human_address() {
    use legion_mail::deliver::who_has_mail;

    let db = fresh();
    let mut m = basic("adai@legion.local", "user@legion.local", "[变更] 写文档");
    m.recipients = vec![
        NewRecipient::to(a("user@legion.local")),
        NewRecipient::to(a("t1@legion.local")),
    ];
    post(&db, m).unwrap();

    let at = legion_mail::id::rfc3339(legion_mail::id::epoch_now());
    let seen: Vec<String> = who_has_mail(&db, &at)
        .unwrap()
        .iter()
        .map(|x| x.key())
        .collect();

    assert!(
        !seen.iter().any(|k| k == "user@legion.local"),
        "泵把用户本人当成待投的 agent 了 ⇒ 每 60 秒失败一次：{seen:?}"
    );
    assert!(
        seen.iter().any(|k| k == "t1@legion.local"),
        "对照组必须出现，否则这条测试可能只是空跑：{seen:?}"
    );
}
