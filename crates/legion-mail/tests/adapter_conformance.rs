//! **adapter 契约的 conformance 套件**。
//!
//! 每条用例是一个「实现方必须满足的性质」，不是「FakeAdapter 的行为不错」。
//! **每个实现都该跑同一套** —— 包括将来的 `McpAdapter` / `NativeAdapter`。
//!
//! > 判据：如果只有 MCP 一条路，我们永远不知道契约里哪些部分是 MCP 强加的。
//! > 拿第二版实现去满足同一个 trait 时，**如果需要改 trait 才能实现**，
//! > 说明契约里藏了私货 —— 那才是要讨论的地方。
//!
//! 编号对齐 issue #1059 的 12 条。跑法：`cargo test -p legion-mail --test adapter_conformance`
//!
//! ## ⚠️ 全绿不等于在验东西
//!
//! 「12 条全过」这件事本身不说明任何问题 —— 一个什么都没实现的 adapter 也能
//! 让 12 条里一大半变绿（比如返回空批次）。所以这一版做了一次反向验证：
//! 故意写坏三处（先推游标 / 删掉 ready 门 / 去掉 send 的幂等），看对应条目是否变红。
//! 具体见 PR 描述。

use legion_core::db::Db;
use legion_mail::adapter::{
    fake_address, poll_into, AdapterError, AttachmentBytes, Cursor, FakeAdapter, InboundAttachment,
    InboundItem, MailAdapter, Need, OutboundItem, PollError,
};
use legion_mail::address::{Address, Channel};
use legion_mail::read::{inbox, InboxQuery};
use std::collections::BTreeMap;

// ─────────────────────── 底座 ───────────────────────

fn db() -> Db {
    let db = Db::open_in_memory().unwrap();
    legion_mail::schema::migrate(&db).unwrap();
    db
}

/// 外部消息落到谁的信箱 —— 真实装配里由用户策略决定。
fn owner() -> Address {
    Address::parse("xiaoyue@legion.local").unwrap()
}

/// 附件落盘根 —— 测试进程里 `Roots::detect()` 会隔离到临时家（见 `legion_core::paths`）。
/// `poll_into` 会把入站附件的字节写到这棵树下面（#1336 阶段 D）。
fn att_root() -> std::path::PathBuf {
    legion_core::paths::Roots::detect().attachments()
}

fn item(id: &str) -> InboundItem {
    InboundItem::new(id, fake_address("xuan"), format!("第 {id} 条"))
}

/// 造一条**指定发信人**的入站信 —— 冒名闸门的用例靠它。
///
/// ⚠️ 故意用 `Address::parse` 而不是 `fake_address`：闸门的判据建在
/// `Address` 的域字段上，测试必须走跟生产同一条解析路径，
/// 否则验的是「我自己拼的字符串」，不是「真实解析结果」。
fn from_addr(id: &str, raw: &str) -> InboundItem {
    InboundItem::new(
        id,
        Address::parse(raw).expect("测试地址必须能解析"),
        format!("第 {id} 条"),
    )
}

fn out(message_id: &str) -> OutboundItem {
    OutboundItem {
        message_id: message_id.to_string(),
        to: fake_address("xuan"),
        subject: "回信".to_string(),
        text: "收到".to_string(),
        reply_to_ext: None,
        attachments: Vec::new(),
    }
}

fn message_count(db: &Db) -> i64 {
    db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap()
}

/// `mail_attachment` 有几行 —— 「没附件」和「附件被静默丢了」得分得开。
fn attachment_count(db: &Db) -> i64 {
    db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_attachment", [], |r| r.get(0))?))
        .unwrap()
}

/// 直接读库里那一列 —— 验的是「翻译层有没有丢」，不是「投递之后才看得见」。
fn stored_from_name(db: &Db) -> Option<String> {
    db.with(|c| {
        Ok(c.query_row("SELECT from_name FROM mail_message", [], |r| {
            r.get::<_, Option<String>>(0)
        })?)
    })
    .unwrap()
}

/// 模拟泵把信投出去：把排队中的收件人标成已投出。
///
/// ⚠️ `inbox()` 只列 `mail_recipient.state = 'delivered'` 的收件人，而
/// `poll_into` 落库后收件人是 `queued`（投递是泵的活，不是 adapter 的）。
/// 所以「用户看得见」这条判据必须跳越投递这一步，否则验的是
/// 「信躺在库里」，不是「人读得到」。
fn deliver_all(db: &Db, addr: &Address) {
    db.with(|c| {
        c.execute(
            "UPDATE mail_recipient SET state = 'delivered' WHERE addr = ?1 AND state = 'queued'",
            [addr.key()],
        )?;
        Ok(())
    })
    .unwrap();
}

/// 库里已提交的游标。`None` = 没这一行 **或** 值是 NULL（本文件里两者同义）。
fn stored_cursor(db: &Db, channel: &str) -> Option<String> {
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
/// 这是 at-least-once 唯一要防的那个窗口。
fn force_cursor(db: &Db, channel: &str, cursor: &str) {
    db.with(|c| {
        c.execute(
            "UPDATE mail_adapter_state SET cursor = ?2 WHERE channel = ?1",
            [channel, cursor],
        )?;
        Ok(())
    })
    .unwrap()
}

// ─────────────────────── 12 条 ───────────────────────

/// 1. poll 拉回来的每条都必须有幂等键。
///
/// 没有 external_id ⇒ 重投时落成新信 ⇒ 用户看到两遍。
#[test]
fn c01_poll_items_all_have_external_id() {
    let mut a = FakeAdapter::new().with_messages(vec![item("w1"), item("w2"), item("w3")]);
    let batch = a.poll(&Cursor::initial()).unwrap();
    assert_eq!(batch.items.len(), 3);
    for it in &batch.items {
        assert!(
            !it.external_id.is_empty(),
            "拉回来的每条都必须有幂等键，否则重投会落成新信：{it:?}"
        );
    }
}

/// 2. 同一批拉两遍 ⇒ 邮局只落一份（at-least-once 的重复被唯一索引吃掉）。
///
/// 这里用 `force_cursor` 制造真实的崩溃窗口：**落库成功、游标没推**。
/// 不做这一步，第二遍自然拉到空批次 —— 那条测试什么也没验。
#[test]
fn c02_polling_same_batch_twice_inserts_once() {
    let db = db();
    let mut a = FakeAdapter::new().with_messages(vec![item("w1"), item("w2"), item("w3")]);

    let first = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    assert_eq!(first.inserted, 3);
    assert_eq!(first.duplicated, 0);
    assert_eq!(message_count(&db), 3);

    // 崩溃窗口：库里有信，游标还在原地
    force_cursor(&db, "fake", "");

    let second = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    assert_eq!(second.inserted, 0, "同一批重拉不该落新行");
    assert_eq!(second.duplicated, 3, "3 条都该被幂等吃掉");
    assert_eq!(message_count(&db), 3, "库里仍然是 3 行");
}

/// 3. 游标不动时 poll 返回空 —— 不是重拉全量。
///
/// 这条守的是「adapter 真的在看游标」，而不只是「每次都给全部」。
#[test]
fn c03_same_cursor_returns_empty() {
    let mut a = FakeAdapter::new().with_messages(vec![item("w1"), item("w2")]);
    let first = a.poll(&Cursor::initial()).unwrap();
    assert_eq!(first.items.len(), 2);

    let again = a.poll(&first.next_cursor).unwrap();
    assert!(
        again.items.is_empty(),
        "游标没动时不该重拉全量：{:?}",
        again.items
    );
    assert_eq!(again.next_cursor, first.next_cursor);
}

/// 4. poll 报 `Retryable` ⇒ 游标**不**前进。
///
/// 反了就是静默丢信：拉到了、没落库、游标已过。
#[test]
fn c04_retryable_poll_error_does_not_advance_cursor() {
    let db = db();
    let mut a = FakeAdapter::new().with_messages(vec![item("w1"), item("w2")]);
    let ok = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    assert_eq!(ok.cursor_after.as_str(), "2");
    assert_eq!(stored_cursor(&db, "fake").as_deref(), Some("2"));

    let mut a = a.fail_next_poll(AdapterError::Retryable {
        detail: "网络抖了".to_string(),
    });
    let err = poll_into(&db, &mut a, &owner(), &att_root()).unwrap_err();
    assert_eq!(err.kind(), "retryable");
    assert_eq!(
        stored_cursor(&db, "fake").as_deref(),
        Some("2"),
        "poll 报错时游标一步都不能动"
    );
}

/// 5. poll 报 `NotReady` ⇒ 游标不前进（同一条判据，另一种来路）。
#[test]
fn c05_not_ready_poll_error_does_not_advance_cursor() {
    let db = db();
    let mut a = FakeAdapter::new().with_messages(vec![item("w1")]);
    let _ = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    assert_eq!(stored_cursor(&db, "fake").as_deref(), Some("1"));

    // 掉线：status 仍是 ready（还没被问到），但 poll 自己发现要重新登录
    let mut a = a.fail_next_poll(AdapterError::NotReady { need: Need::Login });
    let err = poll_into(&db, &mut a, &owner(), &att_root()).unwrap_err();
    assert_eq!(err.kind(), "not_ready");
    assert_eq!(stored_cursor(&db, "fake").as_deref(), Some("1"));
}

/// 6. `ready=false` ⇒ poll 被**拒**（`Err`），不是返回空批次。
///
/// 这是整个契约里最贵的一条：「adapter 坏了」和「今天没人找我」
/// 一旦同形，后面所有排查都从这里开始歪。
#[test]
fn c06_not_ready_rejects_poll_instead_of_returning_empty() {
    let mut a = FakeAdapter::new()
        .not_ready(Need::Login)
        .with_messages(vec![item("w1")]);

    match a.poll(&Cursor::initial()) {
        Err(AdapterError::NotReady { need }) => assert_eq!(need, Need::Login),
        Ok(batch) => panic!(
            "未就绪必须报 Err(NotReady)，不能返回「空批次」—— 那就跟「没新消息」分不开了：{batch:?}"
        ),
        Err(other) => panic!("未就绪应该报 NotReady，实际是：{other}"),
    }
}

/// 7. `ready=false` ⇒ send 被拒。
///
/// 未登录时「发成功」是假的：消息进不了上游，而我们的状态机会记成已投递。
#[test]
fn c07_not_ready_rejects_send() {
    let mut a = FakeAdapter::new().not_ready(Need::Reauth);
    let err = a.send(&out("m_1")).unwrap_err();
    assert!(
        matches!(err, AdapterError::NotReady { need: Need::Reauth }),
        "未就绪时 send 必须被拒：{err}"
    );
    assert!(a.sends().is_empty(), "被拒的 send 不能算真发出去");
}

/// 8. 同一个 `message_id` 发两次 ⇒ adapter 侧只真发一次。
///
/// 我们重投时不换 id，adapter 不认这个键 ⇒ 微信用户收到两遍。
/// 我们库里有幂等键，adapter 那边没有，所以这个责任只能压在 adapter 身上。
#[test]
fn c08_send_is_idempotent_on_message_id() {
    let mut a = FakeAdapter::new();
    let r1 = a.send(&out("m_1")).unwrap();
    let r2 = a.send(&out("m_1")).unwrap();

    assert_eq!(a.sends().len(), 1, "同一个 message_id 重投不许真发第二遍");
    assert_eq!(r1, r2, "第二次必须返回第一次的回执，否则对不上账");
}

/// 9. send 报 `Retryable` ⇒ 允许重投，且失败**不能**污染幂等表。
///
/// 失败后把 id 记成「已发」是最难查的一类 bug：库里显示投递成功，
/// 用户那边永远没收到。
#[test]
fn c09_retryable_send_error_allows_redelivery() {
    let mut a = FakeAdapter::new().fail_next_send(AdapterError::Retryable {
        detail: "超时".to_string(),
    });

    let err = a.send(&out("m_1")).unwrap_err();
    assert!(err.is_retryable(), "网络抖了必须可重试：{err}");
    assert!(a.sends().is_empty(), "失败不算发出去");

    let receipt = a.send(&out("m_1")).expect("可重试失败之后，重投必须成功");
    assert!(!receipt.external_id.is_empty());
    assert_eq!(a.sends().len(), 1, "重投成功只该留下一条");
}

/// 10. send 报 `Fatal` ⇒ 不可重试。
///
/// ⚠️ 这条**只验错误分类**。「真的不再重投」是出站循环的行为，
/// 那个循环这一轮没写 —— 等它写出来，这条要升级成行为断言。
#[test]
fn c10_fatal_send_error_is_not_retryable() {
    let mut a = FakeAdapter::new().fail_next_send(AdapterError::Fatal {
        detail: "对方把我拉黑了".to_string(),
    });
    let err = a.send(&out("m_1")).unwrap_err();
    assert!(!err.is_retryable(), "「被拉黑」不是可重试的：{err}");
    assert_eq!(err.kind(), "fatal");
}

/// 11. `OutboundItem.message_id` 必带 —— **空串算错**。
///
/// 空串不是「没填」，是「填了但填错了」。允许它过去的后果：
/// 每一条空 id 的消息在 adapter 侧都是同一条 ⇒ 第二条起被当成重投吞掉。
#[test]
fn c11_empty_message_id_is_rejected() {
    let mut a = FakeAdapter::new();
    let err = a.send(&out("")).unwrap_err();
    assert!(
        matches!(err, AdapterError::Fatal { .. }),
        "空 message_id 是调用方的错，不能当成正常消息发出去：{err}"
    );
    assert!(a.sends().is_empty());
}

/// 12. send 成功 ⇒ 返回非空 `external_id`。
#[test]
fn c12_successful_send_returns_external_id() {
    let mut a = FakeAdapter::new();
    let receipt = a.send(&out("m_1")).unwrap();
    assert!(
        !receipt.external_id.is_empty(),
        "发出去了就得能对上账，空 external_id 等于查不到是哪条"
    );
    assert!(!receipt.sent_at.is_empty());
}

// ─────────────────────── poll_into 自己的行为 ───────────────────────
//
// 上面 12 条是 **trait 的**契约（每个实现都该满足）。
// 下面几条是 **邮局侧那半**（`poll_into`）的行为 —— 实现方不用管，但它是
// 「先落库后推游标」这条判据的另一半，缺了就是只验了一半。

/// 未就绪 ⇒ 连 poll 都不打 —— 别白跑一趟上游。
#[test]
fn poll_into_skips_poll_when_not_ready() {
    let db = db();
    let mut a = FakeAdapter::new()
        .not_ready(Need::Login)
        .with_messages(vec![item("w1")]);

    let err = poll_into(&db, &mut a, &owner(), &att_root()).unwrap_err();
    assert_eq!(err.kind(), "not_ready");
    assert!(
        a.poll_calls().is_empty(),
        "未就绪时不该去打 poll（省一次上游往返）：{:?}",
        a.poll_calls()
    );
    assert_eq!(stored_cursor(&db, "fake"), None, "不该写出一行游标");
}

/// 成功后 `last_error` 必须清空 —— 否则一周后翻表会看到三天前的错。
#[test]
fn poll_into_clears_last_error_after_success() {
    let db = db();
    let mut a = FakeAdapter::new().with_messages(vec![item("w1")]);

    let mut failing = FakeAdapter::new().fail_next_poll(AdapterError::Retryable {
        detail: "网络抖了".to_string(),
    });
    let _ = poll_into(&db, &mut failing, &owner(), &att_root()).unwrap_err();
    let row = legion_mail::adapter::CursorState::load(&db, &a.channel()).unwrap();
    assert!(row.last_error.is_some(), "失败要留痕");
    assert!(row.last_ok_at.is_none(), "从没成功过");

    let ok = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    assert_eq!(ok.inserted, 1);

    let row = legion_mail::adapter::CursorState::load(&db, &a.channel()).unwrap();
    assert!(
        row.last_error.is_none(),
        "成功之后必须把上一次的错清掉，否则这个字段永远显示坏的：{:?}",
        row.last_error
    );
    assert!(row.last_ok_at.is_some());
    assert_eq!(row.cursor.as_ref().map(|c| c.as_str()), Some("1"));
}

/// 落库失败 ⇒ 游标**一步都不能动**。
///
/// 这是「先落库后推游标」那条判据真正要防的窗口 —— 而不是「poll 报错」。
/// poll 报错天生就不会推游标（代码在 return 之后），所以在那里验等于什么都没验。
///
/// 造失败的办法是真把信表拿掉（`PostError::Db`）。真实世界里对应的是
/// 库满 / 被锁 / 磁盘坏 —— 那几件事会发生，而且恰好是「最不该丢信」的时候。
#[test]
fn poll_into_does_not_advance_cursor_when_post_fails() {
    let db = db();
    let mut a = FakeAdapter::new().with_messages(vec![item("w1"), item("w2")]);
    let channel = a.channel();

    // 把**收件人表**拿掉（外键先关，否则 DROP 被拒绝）——
    // ⚠️ 不拿 `mail_message`：它现在会被入站前的幂等查读到（`message_already_landed`），
    //    失败会先发生在那里，验的就不是「post 在事务里失败」了。
    db.with(|c| {
        c.execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE mail_recipient;")?;
        Ok(())
    })
    .unwrap();

    let err = poll_into(&db, &mut a, &owner(), &att_root()).unwrap_err();
    assert_eq!(
        err.kind(),
        "internal",
        "落库失败必须是自己这一侧的错，不是 adapter 的：{err}"
    );

    let row = legion_mail::adapter::CursorState::load(&db, &channel).unwrap();
    assert!(
        row.cursor.is_none(),
        "落库失败时游标必须还是 NULL（没推进过），实际：{:?}",
        row.cursor
    );
    assert!(
        row.last_error.as_deref().unwrap_or("").contains("落库失败"),
        "失败要留痕：{:?}",
        row.last_error
    );
}

/// 每轮都拿到的是**库里那个**游标 —— 不是 adapter 自己记的。
///
/// 这条是「游标归邮局」最直接的证据：把库里的值改掉，adapter 下一轮收到的
/// 就是改过之后的值。
#[test]
fn poll_into_feeds_adapter_the_cursor_from_db() {
    let db = db();
    let mut a = FakeAdapter::new().with_messages(vec![item("w1"), item("w2"), item("w3")]);

    let _ = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    let _ = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    // 库里回退一格 ⇒ adapter 下一轮必须从 2 开始（而不是它自己记的 3）
    force_cursor(&db, "fake", "2");
    let report = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    assert_eq!(report.cursor_before.as_ref().map(|c| c.as_str()), Some("2"));
    assert_eq!(report.fetched, 1, "从第 2 条之后只有一条");
    assert_eq!(report.duplicated, 1, "那一条之前收过");

    let last = a.poll_calls().last().cloned().unwrap();
    assert_eq!(last.as_str(), "2", "adapter 必须收到库里那个游标");
}

// ─────────────────────── 冒名闸门（#1062） ───────────────────────
//
// `@legion.local` 只有一条合法来源：**进程内的 `post()`**（`lib.rs`：
// 「`legion.local` 自身不需要 adapter」）。adapter 是外部消息源，
// 它吐出来的 `@legion.local` **一定是编的**。
//
// 下面四条分开验四件事，每一条对应闸门的一个独立判据：
//   1. 整批拒 + 游标不动 + 留痕（位置：冒名在**中间**）
//   2. **粒度**：`weixin.local` 也是 `Local`，但**不是**家里人 —— 不许误伤
//   3. **大小写**：`LEGION.LOCAL` 绕不过（验 `parse` 的归一真的存在）
//   4. **计数**：一批里两条冒名 ⇒ `count == 2`

/// adapter 交上来一条自称家里人的信 ⇒ **整批**拒、一条不落、游标不动。
///
/// ⚠️ 冒名那条刻意放在**中间**。如果实现是「在落库循环里逐条发现」，
/// 排在前面的 `w1` 已经落库了，这条测试会红 —— **位置本身就是判据的一部分**。
#[test]
fn poll_into_rejects_impersonation_as_a_whole_batch() {
    let db = db();
    let mut a = FakeAdapter::new().with_messages(vec![
        item("w1"),
        from_addr("w2", "laopo@legion.local"),
        item("w3"),
    ]);
    let channel = a.channel();

    let err = poll_into(&db, &mut a, &owner(), &att_root()).unwrap_err();

    assert_eq!(
        err.kind(),
        "impersonation",
        "adapter 好着、上游没出错、我们库也没坏 —— 这是第四种情况，不许塞进另外三个：{err}"
    );
    match &err {
        PollError::Impersonation {
            external_id,
            from,
            count,
        } => {
            assert_eq!(external_id.as_str(), "w2", "要能定位到是哪一条");
            assert_eq!(from.as_str(), "laopo@legion.local");
            assert_eq!(*count, 1);
        }
        other => panic!("应该是 Impersonation，实际：{other:?}"),
    }

    assert_eq!(
        message_count(&db),
        0,
        "整批拒意味着连排在前面的正常信也不落 —— 只验 kind() 抓不到「逐条发现」这种实现"
    );
    assert_eq!(stored_cursor(&db, "fake"), None, "游标一步都不能动");

    let row = legion_mail::adapter::CursorState::load(&db, &channel).unwrap();
    assert!(
        row.last_error.as_deref().unwrap_or("").contains("冒名"),
        "卡住了就必须留痕，否则这条通道会无声停摆、没人知道为什么：{:?}",
        row.last_error
    );
}

/// ⚠️ **判据粒度**：`xuan@weixin.local` 的 `scope` 也是 `Scope::Local`，
/// 但它**不是**家里人 —— 它就是个正常的外部来信。
///
/// 这条是反过来验的：闸门若拿 `is_local()` 当判据，微信 adapter 的
/// **每一条正常来信**都会被拒，整条通道当场瘫痪，而且看起来像「adapter 坏了」。
/// 这种错不会报错，只会静默挡错对象。
#[test]
fn poll_into_does_not_mistake_weixin_for_a_family_member() {
    let db = db();
    let mut a = FakeAdapter::new()
        .with_channel(Channel::Local("weixin".to_string()))
        .with_messages(vec![from_addr("wx1", "xuan@weixin.local")]);

    let report = poll_into(&db, &mut a, &owner(), &att_root()).expect("微信来信是正常来信，不许拒");
    assert_eq!(report.inserted, 1);
    assert_eq!(message_count(&db), 1);
}

/// 大小写绕不过 —— 闸门依赖的归一必须真的存在。
///
/// `Address::parse` 在解析时就把 domain 转小写了（`address.rs:153`）。
/// 这条把那个前提固定住：哪天有人把归一删了，冒名闸门会静默失效，
/// 而这条测试会先红。
#[test]
fn poll_into_rejects_uppercase_legion_domain() {
    let db = db();
    let mut a =
        FakeAdapter::new().with_messages(vec![item("w1"), from_addr("w2", "X@LEGION.LOCAL")]);

    let err = poll_into(&db, &mut a, &owner(), &att_root()).unwrap_err();
    assert_eq!(
        err.kind(),
        "impersonation",
        "大写是同一个域，不许绕过：{err}"
    );
    assert_eq!(message_count(&db), 0);
}

/// 一批里两条冒名 ⇒ `count` 要报准。
///
/// 只说「有一条」会让人修完一条又被下一条卡住 —— 报错要给全貌。
#[test]
fn poll_into_counts_every_impersonation() {
    let db = db();
    let mut a = FakeAdapter::new().with_messages(vec![
        from_addr("w1", "laopo@legion.local"),
        item("w2"),
        from_addr("w3", "xuan@legion.local"),
    ]);

    let err = poll_into(&db, &mut a, &owner(), &att_root()).unwrap_err();
    match &err {
        PollError::Impersonation {
            external_id, count, ..
        } => {
            assert_eq!(external_id.as_str(), "w1", "报第一条，方便定位");
            assert_eq!(*count, 2, "两条就是两条：{err}");
        }
        other => panic!("应该是 Impersonation，实际：{other:?}"),
    }
    assert_eq!(message_count(&db), 0);
}

// ─────────────────────── from_name：自称的名字不能丢 ───────────────────────

/// `InboundItem.from_name` 落库之后**读得出来**。
///
/// 这条守的不是「一个字段被赋值了」，是整条链路：
/// `InboundItem` → `NewMessage` → `mail_message.from_name` → `read::inbox`
/// → `VisibleMessage.from_name`。任何一个环节断了，用户就看不到发信人叫什么。
///
/// ⚠️ 断言必须走 `inbox()` 而不是直接 `SELECT from_name`：
/// 直接查库只能证明「列里有值」，证明不了「读路径把它带出来了」。
#[test]
fn poll_into_carries_adapter_reported_from_name() {
    let db = db();
    let mut it = item("w1");
    it.from_name = Some("张三".to_string());
    let mut a = FakeAdapter::new().with_messages(vec![it]);

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    // 分两段断言，是为了让红的时候能直接指出断在哪一段：
    // 第一段红了 = 翻译层丢掉（`inbound_message` 没赋）；
    // 第二段红了 = 库里有值但读路径没带出来。两者修法完全不同。
    assert_eq!(
        stored_from_name(&db).as_deref(),
        Some("张三"),
        "翻译层就丢了：adapter 报的名字没进 mail_message.from_name"
    );

    deliver_all(&db, &owner());
    let got = inbox(&db, &InboxQuery::new(owner())).unwrap();
    assert_eq!(got.len(), 1, "一封信没落下来");
    assert_eq!(
        got[0].from_name.as_deref(),
        Some("张三"),
        "adapter 报的名字丢了 —— 外面来封信署名「张三」，用户只能看到一个地址"
    );
}

/// adapter 没给名字 ⇒ 库里是 `NULL`，不是空串。
///
/// 「没给名字」和「名字是空」不是两件事，不该是两个值。
/// 存成两种值时，读的人只能猜到底哪个是真的。
#[test]
fn poll_into_leaves_from_name_null_when_adapter_gives_none() {
    let db = db();
    let mut a = FakeAdapter::new().with_messages(vec![item("w1")]);

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    deliver_all(&db, &owner());
    let got = inbox(&db, &InboxQuery::new(owner())).unwrap();
    assert_eq!(got.len(), 1);
    assert!(
        got[0].from_name.is_none(),
        "adapter 没给名字，写进去却变成了 {:?} —— 空串和「没名字」被混成了一个值",
        got[0].from_name
    );
}

/// 空串 / 纯空白 ⇒ 跟「没给」一样是 `NULL`。
///
/// 真实上游经常给空串（微信没设昵称 / 邮件只有 `<addr>` 没有显示名）。
/// 照搬下去的话，界面上一行「名字：」后面什么都没有，而实际是「没名字」。
#[test]
fn poll_into_normalizes_blank_from_name_to_null() {
    let db = db();
    let mut blank = item("w1");
    blank.from_name = Some(String::new());
    let mut spaces = item("w2");
    spaces.from_name = Some(" \t\n ".to_string());
    let mut a = FakeAdapter::new().with_messages(vec![blank, spaces]);

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    deliver_all(&db, &owner());
    let got = inbox(&db, &InboxQuery::new(owner())).unwrap();
    assert_eq!(got.len(), 2);
    for m in &got {
        assert!(
            m.from_name.is_none(),
            "空白名字该归为「没给名字」，实际落了 {:?}",
            m.from_name
        );
    }
}

/// 名字里的非空白字符一律原样搬，不静默改写。
///
/// 剥掉首尾空白是归一；除此之外改任何东西（截断、剔字、换编码）都是
/// 拿自己的猜测替换上游的事实。
#[test]
fn poll_into_keeps_from_name_bytes_except_outer_whitespace() {
    let db = db();
    let mut it = item("w1");
    // 内嵌空格、内部空白、标点、非 ASCII —— 一个都不该被动
    it.from_name = Some("  张三 丰 b\u{00e9}ta  ".to_string());
    let mut a = FakeAdapter::new().with_messages(vec![it]);

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    deliver_all(&db, &owner());
    let got = inbox(&db, &InboxQuery::new(owner())).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0].from_name.as_deref(),
        Some("张三 丰 b\u{00e9}ta"),
        "只剥外层空白，里面的字一个都不该动"
    );
}

// ─────────────────────── 附件：入站真收（#1336 阶段 D） ───────────────────────
//
// 阶段 C 在这里立过一道临时闸（adapter 填了附件 ⇒ `poll_into` 报错）。
// 阶段 D 把闸拆了 ⇒ 现在附件要**真的落成 `mail_attachment` 行 + 盘上文件**：
//   · `Bytes` ⇒ `storage='blob'`（`blob_path` 相对附件根）+ 字节真在盘上
//   · `Unavailable` ⇒ `storage='unavailable'` + reason + upstream（**不许**编 path）
//   · 重放（游标没推、同一批再来一遍）⇒ 不许多写一份文件
//   · 落盘失败 ⇒ 不推游标（库里有行、盘上没文件是 §五.4 禁止的形状）

/// 不给附件的正常信 ⇒ `mail_attachment` 一行都不该有。
#[test]
fn poll_into_writes_no_attachment_rows_for_a_plain_letter() {
    let db = db();
    let mut a = FakeAdapter::new().with_messages(vec![item("w1")]);

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    assert_eq!(message_count(&db), 1, "正常信该落下来");
    assert_eq!(
        attachment_count(&db),
        0,
        "空 attachments 不许变出一行 mail_attachment"
    );
}

/// 把一种字节态塞进一条入站信。
fn inbound_with(att: InboundAttachment) -> InboundItem {
    let mut it = item("w1");
    it.attachments.push(att);
    it
}

/// 读 `mail_attachment` 那一行（storage, blob_path, size, filename, mime, reason）。
fn attachment_row(
    db: &Db,
) -> (
    String,
    Option<String>,
    i64,
    Option<String>,
    String,
    Option<String>,
) {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT storage, blob_path, size_bytes, filename, mime, unavailable_reason
               FROM mail_attachment",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )?)
    })
    .unwrap()
}

fn body_text(db: &Db) -> String {
    db.with(|c| Ok(c.query_row("SELECT body_text FROM mail_message", [], |r| r.get(0))?))
        .unwrap()
}

/// 每次一个**独占**的附件根 —— 并行的测试各用各的，`mail_blob_files` 的数才是准的。
/// （`att_root()` 是全进程共用的隔离家：只读不数可以，数数会被兄弟测试干扰。）
fn fresh_att_root(tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!("legion-att-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    p
}

/// 附件根下有几个 `legion-mail-*` 文件（递归数）。
fn mail_blob_files(root: &std::path::Path) -> usize {
    let mut n = 0;
    let Ok(rd) = std::fs::read_dir(root) else {
        return 0;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            n += mail_blob_files(&p);
        } else if p
            .file_name()
            .map(|s| s.to_string_lossy().starts_with("legion-mail-"))
            .unwrap_or(false)
        {
            n += 1;
        }
    }
    n
}

/// `Bytes` ⇒ `storage='blob'`：行在、文件真在、字节真对（§五.2）、正文有绝对路径（§六⑤）。
#[test]
fn poll_into_lands_bytes_as_blob_file_and_row() {
    let db = db();
    let root = fresh_att_root("bytes");
    let payload = vec![0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut a = FakeAdapter::new().with_messages(vec![inbound_with(InboundAttachment {
        external_ref: "encrypt_query_param=abc".to_string(),
        bytes: AttachmentBytes::Bytes(payload.clone()),
        filename: Some("合同.pdf".to_string()),
        mime: Some("application/pdf".to_string()),
        transcript: None,
    })]);

    let report = poll_into(&db, &mut a, &owner(), &root).unwrap();
    assert_eq!(report.inserted, 1);
    assert_eq!(
        attachment_count(&db),
        1,
        "带附件的信要有一行 mail_attachment"
    );

    let (storage, blob_path, size, filename, mime, reason) = attachment_row(&db);
    assert_eq!(storage, "blob");
    assert_eq!(size, payload.len() as i64);
    assert_eq!(
        filename.as_deref(),
        Some("合同.pdf"),
        "文件名照搬（不改名）"
    );
    assert_eq!(mime, "application/pdf");
    assert!(reason.is_none(), "blob 没有 unavailable_reason");

    let rel = blob_path.expect("blob 必须有 blob_path");
    assert!(
        !std::path::Path::new(&rel).is_absolute(),
        "blob_path 是相对附件根的路径（§七.5）：{rel}"
    );
    assert!(
        rel.contains("legion-mail-"),
        "邮件附件要有自己的前缀（§六⑥）：{rel}"
    );
    assert!(rel.ends_with(".pdf"), "上游文件名带的后缀照用：{rel}");

    // ⚠️ 字节真比：盘上文件 == 进来的字节
    let abs = root.join(&rel);
    assert_eq!(
        std::fs::read(&abs).unwrap(),
        payload,
        "盘上字节要跟传进来的一致"
    );

    // 正文里有 [附件] 和绝对路径（agent 拿到就能 read）—— 原正文在前、补行在末尾
    let body = body_text(&db);
    assert!(body.starts_with("第 w1 条"), "原正文不许被动：{body}");
    assert!(body.contains("[附件] 合同.pdf → "), "{body}");
    assert!(
        body.contains(&abs.to_string_lossy().to_string()),
        "正文要带绝对路径：{body}"
    );
}

/// `Unavailable` ⇒ `storage='unavailable'`：跟「没有附件」不长一样，且不许编 path。
#[test]
fn poll_into_lands_unavailable_as_unavailable_row() {
    let db = db();
    let root = fresh_att_root("unavail");
    let mut a = FakeAdapter::new().with_messages(vec![inbound_with(InboundAttachment {
        external_ref: "file_id=xyz".to_string(),
        bytes: AttachmentBytes::Unavailable {
            reason: "expired".to_string(),
            upstream: BTreeMap::from([("file_id".to_string(), "xyz".to_string())]),
        },
        filename: None,
        mime: None,
        transcript: None,
    })]);

    let report = poll_into(&db, &mut a, &owner(), &root).unwrap();
    assert_eq!(report.inserted, 1);
    assert_eq!(
        attachment_count(&db),
        1,
        "「引用了但拿不到」也要有一行 —— 不能长得像「没有附件」"
    );

    let (storage, blob_path, size, _, _, reason) = attachment_row(&db);
    assert_eq!(storage, "unavailable");
    assert!(
        blob_path.is_none(),
        "不许为 unavailable 编一个 path：{blob_path:?}"
    );
    assert_eq!(size, 0);
    assert_eq!(reason.as_deref(), Some("expired"));

    // upstream 原样落进 upstream_refs（JSON）
    let upstream: Option<String> = db
        .with(|c| {
            Ok(
                c.query_row("SELECT upstream_refs FROM mail_attachment", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert!(
        upstream.as_deref().unwrap_or("").contains("file_id"),
        "上游引用要原样留下：{upstream:?}"
    );

    let body = body_text(&db);
    assert_eq!(body, "第 w1 条\n\n[附件未取得] expired", "{body}");
    assert_eq!(mail_blob_files(&root), 0, "unavailable 不许写任何文件");
}

/// 重放（游标没推 ⇒ 同一批再来一遍）⇒ 不许多写一份文件、也不许多一行。
#[test]
fn replay_does_not_write_a_second_blob_file() {
    let db = db();
    let root = fresh_att_root("replay");
    let before = mail_blob_files(&root);
    assert_eq!(before, 0, "独占根应当从空开始");

    let mk = || {
        FakeAdapter::new().with_messages(vec![inbound_with(InboundAttachment {
            external_ref: "encrypt_query_param=abc".to_string(),
            bytes: AttachmentBytes::Bytes(vec![1u8, 2, 3, 4]),
            filename: Some("a.jpg".to_string()),
            mime: None,
            transcript: None,
        })])
    };

    let mut first = mk();
    poll_into(&db, &mut first, &owner(), &root).unwrap();
    assert_eq!(mail_blob_files(&root), before + 1, "第一次落盘要有一份文件");
    assert_eq!(attachment_count(&db), 1);

    // 模拟「落库成功了，但推游标之前崩了」⇒ 游标打回去，同样一批重拉
    force_cursor(&db, "fake", "");

    let mut second = mk();
    let report = poll_into(&db, &mut second, &owner(), &root).unwrap();
    assert_eq!(report.duplicated, 1, "幂等命中，不是新信");
    assert_eq!(report.inserted, 0);
    assert_eq!(
        mail_blob_files(&root),
        before + 1,
        "重放不许多写一份文件（盘上不涨）"
    );
    assert_eq!(attachment_count(&db), 1, "也不许多一行 attachment");
}

/// 落盘失败 ⇒ 不推游标、一封都不落（库里有行、盘上没文件是 §五.4 禁止的形状）。
#[test]
fn blob_write_failure_holds_the_cursor() {
    let db = db();
    // 拿一个**文件**当附件根 ⇒ 建不了日期目录
    let blocker =
        std::env::temp_dir().join(format!("legion-att-root-blocker-{}", std::process::id()));
    std::fs::write(&blocker, b"i am a file").unwrap();

    let mut a = FakeAdapter::new().with_messages(vec![inbound_with(InboundAttachment {
        external_ref: "q".to_string(),
        bytes: AttachmentBytes::Bytes(vec![1u8, 2, 3, 4]),
        filename: None,
        mime: None,
        transcript: None,
    })]);

    let err = poll_into(&db, &mut a, &owner(), &blocker).unwrap_err();
    match &err {
        PollError::Internal { what, detail } => {
            assert_eq!(*what, "attachments", "{err:?}");
            assert!(detail.contains("external_id=w1"), "{detail}");
        }
        other => panic!("应该是 Internal，实际：{other:?}"),
    }
    assert_eq!(
        message_count(&db),
        0,
        "不许落一封没有附件的信（附件会静默丢）"
    );
    assert_eq!(attachment_count(&db), 0);
    assert_eq!(stored_cursor(&db, "fake"), None, "游标一步都不能动");

    let _ = std::fs::remove_file(&blocker);
}

/// 上游转写（#1660）⇒ 正文多一行 `[语音转写·上游]`，**紧跟这一条的 `[附件]` 行之后**，
/// 而且**必须带来源标注**（不标，agent 会当用户原话引用）。
#[test]
fn poll_into_renders_upstream_transcript_right_after_the_attachment_line() {
    let db = db();
    let root = fresh_att_root("transcript");
    let payload = vec![0x02u8, b'#', b'!', b'S', b'I', b'L', b'K'];
    let transcript = "我发了一条语音给你，你好吗，李维斯";
    let mut a = FakeAdapter::new().with_messages(vec![inbound_with(InboundAttachment {
        external_ref: "encrypt_query_param=abc".to_string(),
        bytes: AttachmentBytes::Bytes(payload),
        filename: None,
        mime: None,
        transcript: Some(transcript.to_string()),
    })]);

    poll_into(&db, &mut a, &owner(), &root).unwrap();

    let body = body_text(&db);
    let marker = format!("[语音转写·上游] {transcript}");
    let lines: Vec<&str> = body.lines().collect();

    let att_i = lines
        .iter()
        .position(|l| l.starts_with("[附件] "))
        .unwrap_or_else(|| panic!("要有 [附件] 行：{body}"));
    let tr_i = lines
        .iter()
        .position(|l| *l == marker)
        .unwrap_or_else(|| panic!("正文要有带来源标注的转写行：{body}"));
    assert_eq!(tr_i, att_i + 1, "转写行要紧跟 [附件] 行：{lines:?}");

    // 不许无标注裸拼：把带标注的那一行拿掉之后，正文里不该再有那串字
    let without_marked: String = lines
        .iter()
        .filter(|l| !l.starts_with("[语音转写·上游] "))
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !without_marked.contains(transcript),
        "去掉标注行后转写不许还在正文里（= 裸拼）：{without_marked}"
    );
    // 原正文仍在前
    assert!(body.starts_with("第 w1 条"), "原正文不许被动：{body}");
}

/// 空 / 纯空白 / None 的转写 ≡ 没给：正文**逐字一致**、一行都不多。
///
/// 用 `Unavailable` 那条（正文里没有带时间戳的 blob 路径）当基准 —— 这样「逐字」是真比得出来的。
#[test]
fn blank_transcript_leaves_the_body_byte_identical() {
    let render = |t: Option<String>| -> String {
        let db = db();
        let root = fresh_att_root("transcript-blank");
        let mut a = FakeAdapter::new().with_messages(vec![inbound_with(InboundAttachment {
            external_ref: "file_id=xyz".to_string(),
            bytes: AttachmentBytes::Unavailable {
                reason: "expired".to_string(),
                upstream: BTreeMap::new(),
            },
            filename: None,
            mime: None,
            transcript: t,
        })]);
        poll_into(&db, &mut a, &owner(), &root).unwrap();
        body_text(&db)
    };

    let baseline = "第 w1 条\n\n[附件未取得] expired";
    assert_eq!(
        render(None),
        baseline,
        "transcript=None 时正文与改前逐字一致"
    );
    assert_eq!(render(Some(String::new())), baseline, "空串不许拼出空行");
    assert_eq!(
        render(Some("   \n\t ".to_string())),
        baseline,
        "纯空白不许拼出空行"
    );
    assert_eq!(
        render(Some("嗯".to_string())),
        format!("{baseline}\n[语音转写·上游] 嗯"),
        "有字时那行紧跟在 [附件未取得] 之后、带标注"
    );
}

/// 转写里带换行 ⇒ 压成**一行**（标注只盖第一行，第二行起就看不出是上游转写）。
#[test]
fn multiline_transcript_is_flattened_onto_the_labelled_line() {
    let db = db();
    let root = fresh_att_root("transcript-multiline");
    let mut a = FakeAdapter::new().with_messages(vec![inbound_with(InboundAttachment {
        external_ref: "file_id=xyz".to_string(),
        bytes: AttachmentBytes::Unavailable {
            reason: "expired".to_string(),
            upstream: BTreeMap::new(),
        },
        filename: None,
        mime: None,
        transcript: Some("第一行\n第二行\r\n\r\n第三行".to_string()),
    })]);

    poll_into(&db, &mut a, &owner(), &root).unwrap();

    let body = body_text(&db);
    assert_eq!(
        body, "第 w1 条\n\n[附件未取得] expired\n[语音转写·上游] 第一行 第二行 第三行",
        "换行要压成一个空格、空行丢掉，整条转写只占一行"
    );
    // 逐行看：带标注的行只有一条，而且它是最后一行
    let lines: Vec<&str> = body.lines().collect();
    let labelled: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with("[语音转写·上游] "))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(labelled, vec![lines.len() - 1], "{lines:?}");
    // 没标注的行里不许还留着转写的碎片
    for l in &lines[..lines.len() - 1] {
        assert!(
            !l.contains("第一行") && !l.contains("第二行") && !l.contains("第三行"),
            "转写不许溢出到没标注的行：{l}"
        );
    }
}
