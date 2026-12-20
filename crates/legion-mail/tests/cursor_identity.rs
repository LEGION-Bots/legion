//! **游标必须绑上游账号** —— 2026-11-29 真机撞出来的那个静默失败。
//!
//! # 现场
//!
//! 微信重新扫码注册的是**一个新的 bot**（token 里 bot id 从 `78fe8a6aa06e`
//! 变成 `735a7cad61e3`），而 `mail_adapter_state` 里留着上一个 bot 的游标。
//! 拿旧游标去问新 bot，上游的回应是：
//!
//! ```text
//! HTTP 200 · ret=0 · errcode 空 · 18 秒正常超时 · 0 条 · last_ok_at 照常刷新
//! ```
//!
//! 库、日志、界面**每一处都说「好着」**，只有消息永远不来。这不是「偶尔丢信」，
//! 是整条入站永久静默，而且自证健康 —— 最坏的失败形态。
//!
//! # 这些用例在验什么
//!
//! 判据只能自己造：问 adapter「你现在代表谁」，跟库里记的比。
//! 每条用例都是**单变量** —— 只改「身份对不对得上」，看游标有没有被递出去。
//!
//! ⚠️ 跑法：`cargo test -p legion-mail --test cursor_identity`

use legion_core::db::Db;
use legion_mail::adapter::{
    fake_address, poll_into, Cursor, CursorState, FakeAdapter, InboundItem,
};
use legion_mail::address::{Address, Channel};

// ─────────────────────── 底座 ───────────────────────

fn db() -> Db {
    let db = Db::open_in_memory().unwrap();
    legion_mail::schema::migrate(&db).unwrap();
    db
}

fn weixin() -> Channel {
    Channel::Local(Channel::WEIXIN.to_string())
}

fn owner() -> Address {
    Address::parse("leevirs@legion.local").unwrap()
}

/// 附件落盘根 —— 测试进程里 `Roots::detect()` 会隔离到临时家（见 `legion_core::paths`）。
/// `poll_into` 会把入站附件的字节写到这棵树下面（#1336 阶段 D）。
fn att_root() -> std::path::PathBuf {
    legion_core::paths::Roots::detect().attachments()
}

fn five_messages() -> Vec<InboundItem> {
    (1..=5)
        .map(|i| InboundItem::new(format!("m-{i}"), fake_address("xuan"), format!("第 {i} 条")))
        .collect()
}

/// 造一条「上次拉过」的现场：游标 + 它属于谁。
fn seed(db: &Db, cursor: Option<&str>, identity: Option<&str>) {
    db.with(|c| {
        c.execute(
            "INSERT INTO mail_adapter_state (channel, cursor, last_poll_at, last_ok_at, last_error, identity)
             VALUES ('weixin', ?1, '2026-11-29T09:00:00Z', '2026-11-29T09:00:00Z', NULL, ?2)
             ON CONFLICT(channel) DO UPDATE SET cursor = ?1, identity = ?2",
            rusqlite::params![cursor, identity],
        )?;
        Ok(())
    })
    .unwrap();
}

fn state(db: &Db) -> CursorState {
    CursorState::load(db, &weixin()).unwrap()
}

fn message_count(db: &Db) -> i64 {
    db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap()
}

// ─────────────────────── 必须保持的行为 ───────────────────────

/// 同一个账号：游标照旧递进去，不许因为「加了闸门」就重置。
///
/// 这是**反向**的那一半：闸门如果太激进，正常用户的游标每轮被清一次，
/// 就是每轮重放一整批 —— 比原 bug 更吵。
#[test]
fn same_account_keeps_the_cursor() {
    let db = db();
    seed(&db, Some("3"), Some("735a7cad61e3"));

    let mut a = FakeAdapter::new()
        .with_channel(weixin())
        .with_identity("735a7cad61e3")
        .with_messages(five_messages());

    let report = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    assert_eq!(
        a.poll_calls(),
        &[Cursor::new("3")],
        "同一个人，游标必须原样递进去"
    );
    assert_eq!(report.fetched, 2, "从位置 3 之后只剩 2 条");
    assert_eq!(report.inserted, 2);
    assert_eq!(state(&db).cursor.as_ref().unwrap().as_str(), "5");
    assert_eq!(
        state(&db).identity.as_deref(),
        Some("735a7cad61e3"),
        "成功一轮之后身份要被记住"
    );
}

/// **本 PR 的核心用例**：换了账号 ⇒ 旧游标作废，从空游标重拉。
///
/// 单变量：唯一的变化是 adapter 报的身份和库里记的不一样。
#[test]
fn switched_account_drops_the_stale_cursor() {
    let db = db();
    // 旧 bot 跑出来的位置
    seed(&db, Some("3"), Some("78fe8a6aa06e"));

    // 新 bot（今天真机上的那一对 id）
    let mut a = FakeAdapter::new()
        .with_channel(weixin())
        .with_identity("735a7cad61e3")
        .with_messages(five_messages());

    let report = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    assert_eq!(
        a.poll_calls(),
        &[Cursor::initial()],
        "换了账号就必须拿空游标去问 —— 旧位置对新 bot 毫无意义"
    );
    assert_eq!(report.fetched, 5, "空游标 ⇒ 从头拉，5 条都在");
    assert_eq!(report.inserted, 5);
    assert_eq!(state(&db).cursor.as_ref().unwrap().as_str(), "5");
    assert_eq!(
        state(&db).identity.as_deref(),
        Some("735a7cad61e3"),
        "身份要更新成新 bot"
    );
}

/// 老库（v9 之前）升上来：游标在、身份 **NULL**。
///
/// 判为「不知道是谁的」⇒ 作废重拉一次。
///
/// 代价明写着：会重放上游还留着的那一批（幂等键 `message_id` 挡掉已落库的）。
/// 收益：不把一个可能是脏的游标永久认领成「自己的」。**往响的那边倒。**
#[test]
fn legacy_row_without_identity_is_treated_as_stale() {
    let db = db();
    seed(&db, Some("3"), None);

    let mut a = FakeAdapter::new()
        .with_channel(weixin())
        .with_identity("735a7cad61e3")
        .with_messages(five_messages());

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    assert_eq!(
        a.poll_calls(),
        &[Cursor::initial()],
        "身份未知 + 游标在 ⇒ 必须当脏的作废（宁可重放，不可静默收不到）"
    );
}

/// adapter **不声明身份** ⇒ 邮局不比对、不清游标。
///
/// 这条保护的是「加了闸门之后别的通道不能变差」：email 这类只靠地址定位的
/// 实现一行不改也照旧工作。代价写在 trait 文档里：它享受不到这道闸门。
#[test]
fn adapter_without_identity_is_never_judged() {
    let db = db();
    seed(&db, Some("3"), Some("某个别的账号"));

    // 没有 with_identity ⇒ identity() 返回 None
    let mut a = FakeAdapter::new()
        .with_channel(weixin())
        .with_messages(five_messages());

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    assert_eq!(
        a.poll_calls(),
        &[Cursor::new("3")],
        "不声明身份 ⇒ 不许擅自清游标"
    );
    assert_eq!(
        state(&db).identity.as_deref(),
        Some("某个别的账号"),
        "这一轮没带身份，不能把库里已记好的抹掉"
    );
}

/// 从来没有游标（第一次跑）⇒ 直接用空游标，不算「换了账号」。
#[test]
fn no_cursor_at_all_is_just_the_first_poll() {
    let db = db();
    seed(&db, None, None);

    let mut a = FakeAdapter::new()
        .with_channel(weixin())
        .with_identity("735a7cad61e3")
        .with_messages(five_messages());

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    assert_eq!(a.poll_calls(), &[Cursor::initial()]);
    assert_eq!(
        state(&db).identity.as_deref(),
        Some("735a7cad61e3"),
        "第一次成功就要把身份记下来，下一轮才比得了"
    );
    assert_eq!(message_count(&db), 5);
}

/// 绑定动作调的那个「清游标」：**两列一起清**。
///
/// 只清 cursor 不清 identity 是最危险的组合：下一轮会读到
/// 「游标 NULL + 身份 A」⇒ 判为没换账号 ⇒ 用空游标重拉一次之后
/// 把身份写回 A，而实际可能已经是 B 了 —— 闸门从此判不出来。
#[test]
fn reset_cursor_clears_the_identity_too() {
    let db = db();
    seed(&db, Some("9"), Some("735a7cad61e3"));

    CursorState::reset_cursor(&db, &weixin()).unwrap();

    let st = state(&db);
    assert_eq!(st.cursor, None, "游标要清掉");
    assert_eq!(
        st.identity, None,
        "身份也要清掉 —— 留着一个和陈旧游标配对的旧身份会骗过下一轮闸门"
    );
}

/// 清一个**不存在**的通道不报错（绑定动作可能先于任何一次 poll）。
#[test]
fn reset_cursor_on_an_absent_row_is_a_noop() {
    let db = db();
    CursorState::reset_cursor(&db, &weixin()).unwrap();
    assert_eq!(state(&db).cursor, None);
}

/// 端到端：旧 bot 的游标 → 换绑 → 重拉 → 之后每一轮都稳定在同一账号上。
///
/// 跑三轮，验「作废只发生一次」：第二轮开始不许再重置（那会变成每轮重放）。
#[test]
fn the_reset_happens_once_not_every_round() {
    let db = db();
    seed(&db, Some("3"), Some("78fe8a6aa06e"));

    let mut first = FakeAdapter::new()
        .with_channel(weixin())
        .with_identity("735a7cad61e3")
        .with_messages(five_messages());
    poll_into(&db, &mut first, &owner(), &att_root()).unwrap();
    assert_eq!(first.poll_calls(), &[Cursor::initial()], "第一轮作废");

    let mut second = FakeAdapter::new()
        .with_channel(weixin())
        .with_identity("735a7cad61e3")
        .with_messages(five_messages());
    poll_into(&db, &mut second, &owner(), &att_root()).unwrap();
    assert_eq!(
        second.poll_calls(),
        &[Cursor::new("5")],
        "第二轮必须接着上一轮的位置，不许再重置"
    );

    // 幂等：消息没有翻倍
    assert_eq!(
        message_count(&db),
        5,
        "重放同一批靠 message_id 幂等吃掉，库里的条数不能涨"
    );
}
