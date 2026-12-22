//! **契约的 12 条** —— 只要一个实现能包成 [`Rig`]，这套断言就能对它跑。
//!
//! 从 `tests/adapter_conformance.rs` 提上来的：那 12 条断言原本直接写在 `FakeAdapter`
//! 的用例里，`McpAdapter` 来了之后如果照抄一份，两边就会漂（改一条忘一条）。
//!
//! ## 一个 `Rig` 是什么
//!
//! 契约有 3 条要求「造出真 adapter 造不出来的现场」（断网 / 未就绪 / 被拉黑）——
//! `Rig` 就是那 3 件事 + 观测点（真发出去几条）。**它的失败不能替 adapter 顶锅**：
//! 每条断言红在 `fn c0X` 里那一句 `assert!` 上，不红在 rig 自己的代码里。
//!
//! ⚠️ 游标格式**不进这套断言**：`c04` / `c05` 比的是「库里的游标 == 刚才那次成功
//! poll 交出来的 `cursor_after`」，不是字面量 `"2"` —— 游标是 adapter 的私事。

#![allow(dead_code)]

use legion_core::db::Db;
use legion_mail::adapter::{poll_into, AdapterError, Cursor, InboundItem, MailAdapter, Need};
use legion_mail::address::Address;

// ─────────────────────── rig ───────────────────────

/// 一套「能让 12 条断言跑起来」的最小现场。
pub trait Rig {
    fn adapter(&mut self) -> &mut dyn MailAdapter;
    /// 这条 adapter 的通道名（照库里的 `mail_adapter_state.channel`）。
    fn channel_name(&self) -> &str;
    /// 上游手上有这几条（按顺序）。
    fn set_messages(&mut self, messages: Vec<InboundItem>);
    /// 进入未就绪态（`status().ready == false` + poll/send 应自己拒）。
    fn make_not_ready(&mut self, need: Need);
    /// 让**下一次** poll 报这个错。
    fn fail_next_poll(&mut self, err: AdapterError);
    /// 让**下一次** send 报这个错。
    fn fail_next_send(&mut self, err: AdapterError);
    /// 上游**真收到几条**（不是「调了几次 send」）——
    /// 幂等那条断言看的是它。
    fn sent_count(&self) -> usize;
}

// ─────────────────────── 底座 ───────────────────────

pub fn db() -> Db {
    let db = Db::open_in_memory().unwrap();
    legion_mail::schema::migrate(&db).unwrap();
    db
}

pub fn owner() -> Address {
    Address::parse("xiaoyue@legion.local").unwrap()
}

pub fn att_root() -> std::path::PathBuf {
    legion_core::paths::Roots::detect().attachments()
}

/// 造一条入站信（发信人在 rig 的通道域里）。
pub fn item_for(channel: &str, id: &str) -> InboundItem {
    InboundItem::new(
        id,
        Address::parse(&format!("xuan@{channel}.local")).expect("测试地址必须能解析"),
        format!("第 {id} 条"),
    )
}

pub fn out_item() -> legion_mail::adapter::OutboundItem {
    legion_mail::adapter::OutboundItem {
        message_id: "m_1".to_string(),
        to: Address::parse("xuan@fake.local").unwrap(),
        subject: "回信".to_string(),
        text: "收到".to_string(),
        reply_to_ext: None,
        attachments: Vec::new(),
    }
}

pub fn message_count(db: &Db) -> i64 {
    db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap()
}

pub fn stored_cursor(db: &Db, channel: &str) -> Option<String> {
    db.with(|c| {
        let mut stmt = c.prepare("SELECT cursor FROM mail_adapter_state WHERE channel = ?1")?;
        let mut rows = stmt.query([channel])?;
        match rows.next()? {
            None => Ok(None),
            Some(r) => Ok(r.get::<_, Option<String>>(0)?),
        }
    })
    .unwrap()
}

/// 把游标打回去 —— 模拟「落库成功了，但推游标之前进程崩了」。
pub fn force_cursor(db: &Db, channel: &str, cursor: &str) {
    db.with(|c| {
        c.execute(
            "UPDATE mail_adapter_state SET cursor = ?1 WHERE channel = ?2",
            rusqlite::params![cursor, channel],
        )?;
        Ok(())
    })
    .unwrap();
}

// ─────────────────────── 12 条 ───────────────────────

/// 1. poll 拉回来的每条都必须有幂等键。
pub fn c01_poll_items_all_have_external_id(r: &mut dyn Rig) {
    let ch = r.channel_name().to_string();
    r.set_messages(vec![
        item_for(&ch, "w1"),
        item_for(&ch, "w2"),
        item_for(&ch, "w3"),
    ]);
    let batch = r.adapter().poll(&Cursor::initial()).unwrap();
    assert_eq!(batch.items.len(), 3);
    for it in &batch.items {
        assert!(
            !it.external_id.is_empty(),
            "拉回来的每条都必须有幂等键，否则重投会落成新信：{it:?}"
        );
    }
}

/// 2. 同一批拉两遍 ⇒ 邮局只落一份（at-least-once 的重复被唯一索引吃掉）。
pub fn c02_polling_same_batch_twice_inserts_once(r: &mut dyn Rig) {
    let db = db();
    let ch = r.channel_name().to_string();
    r.set_messages(vec![
        item_for(&ch, "w1"),
        item_for(&ch, "w2"),
        item_for(&ch, "w3"),
    ]);

    let first = poll_into(&db, r.adapter(), &owner(), &att_root()).unwrap();
    assert_eq!(first.inserted, 3);
    assert_eq!(first.duplicated, 0);
    assert_eq!(message_count(&db), 3);

    // 崩溃窗口：库里有信，游标还在原地
    force_cursor(&db, &ch, "");

    let second = poll_into(&db, r.adapter(), &owner(), &att_root()).unwrap();
    assert_eq!(second.inserted, 0, "同一批重拉不该落新行");
    assert_eq!(second.duplicated, 3, "3 条都该被幂等吃掉");
    assert_eq!(message_count(&db), 3, "库里仍然是 3 行");
}

/// 3. 游标不动时 poll 返回空 —— 不是重拉全量。
pub fn c03_same_cursor_returns_empty(r: &mut dyn Rig) {
    let ch = r.channel_name().to_string();
    r.set_messages(vec![item_for(&ch, "w1"), item_for(&ch, "w2")]);
    let first = r.adapter().poll(&Cursor::initial()).unwrap();
    assert_eq!(first.items.len(), 2);

    let again = r.adapter().poll(&first.next_cursor).unwrap();
    assert!(
        again.items.is_empty(),
        "游标没动时不该重拉全量：{:?}",
        again.items
    );
    assert_eq!(again.next_cursor, first.next_cursor);
}

/// 4. poll 报 `Retryable` ⇒ 游标**不**前进。
pub fn c04_retryable_poll_error_does_not_advance_cursor(r: &mut dyn Rig) {
    let db = db();
    let ch = r.channel_name().to_string();
    r.set_messages(vec![item_for(&ch, "w1"), item_for(&ch, "w2")]);
    let ok = poll_into(&db, r.adapter(), &owner(), &att_root()).unwrap();
    let after = ok.cursor_after.as_str().to_string();
    assert_eq!(stored_cursor(&db, &ch).as_deref(), Some(after.as_str()));

    r.fail_next_poll(AdapterError::Retryable {
        detail: "网络抖了".to_string(),
    });
    let err = poll_into(&db, r.adapter(), &owner(), &att_root()).unwrap_err();
    assert_eq!(err.kind(), "retryable");
    assert_eq!(
        stored_cursor(&db, &ch).as_deref(),
        Some(after.as_str()),
        "poll 报错时游标一步都不能动"
    );
}

/// 5. poll 报 `NotReady` ⇒ 游标不前进（同一条判据，另一种来路）。
pub fn c05_not_ready_poll_error_does_not_advance_cursor(r: &mut dyn Rig) {
    let db = db();
    let ch = r.channel_name().to_string();
    r.set_messages(vec![item_for(&ch, "w1")]);
    let ok = poll_into(&db, r.adapter(), &owner(), &att_root()).unwrap();
    let after = ok.cursor_after.as_str().to_string();
    assert_eq!(stored_cursor(&db, &ch).as_deref(), Some(after.as_str()));

    r.fail_next_poll(AdapterError::NotReady { need: Need::Login });
    let err = poll_into(&db, r.adapter(), &owner(), &att_root()).unwrap_err();
    // ⚠️ 失败也可能是「status 先拦下」（poll_into 会先问 status），两种来路都该是 NotReady
    //    —— 关键断言是游标没动。
    assert_eq!(
        err.kind(),
        "not_ready",
        "应该是 not_ready 而不是别的：{err}"
    );
    assert_eq!(stored_cursor(&db, &ch).as_deref(), Some(after.as_str()));
}

/// 6. `ready=false` ⇒ poll 被**拒**（`Err`），不是返回空批次。
pub fn c06_not_ready_rejects_poll_instead_of_returning_empty(r: &mut dyn Rig) {
    let ch = r.channel_name().to_string();
    r.set_messages(vec![item_for(&ch, "w1")]);
    r.make_not_ready(Need::Login);

    match r.adapter().poll(&Cursor::initial()) {
        Err(AdapterError::NotReady { need }) => assert_eq!(need, Need::Login),
        Ok(batch) => panic!(
            "未就绪必须报 Err(NotReady)，不能返回「空批次」—— 那就跟「没新消息」分不开了：{batch:?}"
        ),
        Err(other) => panic!("未就绪应该报 NotReady，实际是：{other}"),
    }
}

/// 7. `ready=false` ⇒ send 被拒。
pub fn c07_not_ready_rejects_send(r: &mut dyn Rig) {
    r.make_not_ready(Need::Reauth);
    let err = r.adapter().send(&out_item()).unwrap_err();
    assert!(
        matches!(err, AdapterError::NotReady { need: Need::Reauth }),
        "未就绪时 send 必须被拒：{err}"
    );
    assert_eq!(r.sent_count(), 0, "被拒的 send 不能算真发出去");
}

/// 8. 同一个 `message_id` 发两次 ⇒ 只真发一次，回执相同。
pub fn c08_send_is_idempotent_on_message_id(r: &mut dyn Rig) {
    let r1 = r.adapter().send(&out_item()).unwrap();
    let r2 = r.adapter().send(&out_item()).unwrap();

    assert_eq!(r.sent_count(), 1, "同一个 message_id 重投不许真发第二遍");
    assert_eq!(r1, r2, "第二次必须返回第一次的回执，否则对不上账");
}

/// 9. send 报 `Retryable` ⇒ 允许重投，且失败**不能**污染幂等表。
pub fn c09_retryable_send_error_allows_redelivery(r: &mut dyn Rig) {
    r.fail_next_send(AdapterError::Retryable {
        detail: "超时".to_string(),
    });

    let err = r.adapter().send(&out_item()).unwrap_err();
    assert!(err.is_retryable(), "网络抖了必须可重试：{err}");
    assert_eq!(r.sent_count(), 0, "失败不算发出去");

    let receipt = r
        .adapter()
        .send(&out_item())
        .expect("可重试失败之后，重投必须成功");
    assert!(!receipt.external_id.is_empty());
    assert_eq!(r.sent_count(), 1, "重投成功只该留下一条");
}

/// 10. send 报 `Fatal` ⇒ 不可重试。
pub fn c10_fatal_send_error_is_not_retryable(r: &mut dyn Rig) {
    r.fail_next_send(AdapterError::Fatal {
        detail: "对方把我拉黑了".to_string(),
    });
    let err = r.adapter().send(&out_item()).unwrap_err();
    assert!(!err.is_retryable(), "「被拉黑」不是可重试的：{err}");
    assert_eq!(err.kind(), "fatal");
}

/// 11. `OutboundItem.message_id` 必带 —— **空串算错**。
pub fn c11_empty_message_id_is_rejected(r: &mut dyn Rig) {
    let mut it = out_item();
    it.message_id = String::new();
    let err = r.adapter().send(&it).unwrap_err();
    assert!(
        matches!(err, AdapterError::Fatal { .. }),
        "空 message_id 是调用方的错，不能当成正常消息发出去：{err}"
    );
    assert_eq!(r.sent_count(), 0);
}

/// 12. send 成功 ⇒ 返回非空 `external_id`。
pub fn c12_successful_send_returns_external_id(r: &mut dyn Rig) {
    let receipt = r.adapter().send(&out_item()).unwrap();
    assert!(
        !receipt.external_id.is_empty(),
        "发出去了就得能对上账，空 external_id 等于查不到是哪条"
    );
    assert!(!receipt.sent_at.is_empty());
}
