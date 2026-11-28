//! 微信 adapter 的**集成**测试 —— 走 `poll_into` → SQLite 全链路。
//!
//! # 为什么不是把 `adapter_conformance.rs` 那 12 条复制一遍
//!
//! 那 12 条验的是**契约**（用 `FakeAdapter` 当载体）。这里验的是**这个 adapter
//! 的实现有没有把契约兑现**，尤其是只有 iLink 才有的那几个坑：
//!
//! | 坑 | 来源 | 这里的用例 |
//! |---|---|---|
//! | `get_updates_buf` 里嵌着 bot token | 2026-11-28 真 token 实测 | `cursor_*` |
//! | 45 秒超时被 SDK 吞成「空批次」 | 读 `protocol.rs:216-220` | `swallowed_*` |
//! | `context_token` 会随 raw 落库 | 同上（它逐条变化，是回复凭据） | `context_*` |
//! | 认证失败是 HTTP 200 + `errcode:-14` | 同日四组对照 | `session_expired_*` |
//!
//! ⚠️ 这些用例用的是 `FakeTransport`，它**只证明 adapter 自己的逻辑对**。
//!    真传输那半由 `wechat-ilink` 的 111 条测试 + 当天实测覆盖 ——
//!    这正是「FakeAdapter 只证明契约自洽」那条教训的延续：假货永远比真货乖。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use legion_core::Db;
use legion_mail::adapter::{poll_into, AdapterError, MailAdapter, Need, OutboundItem, PollError};
use legion_mail::{Address, Cursor};
use legion_mail_weixin::{WeixinAdapter, WeixinConfig, DEFAULT_BASE_URL};
use serde_json::{json, Value};
use wechat_ilink::protocol::GetUpdatesResponse;
use wechat_ilink::types::{MessageItemType, TextItem, WireMessage, WireMessageItem};
use wechat_ilink::WechatIlinkError;

// ─────────────────────── 底座 ───────────────────────

fn db() -> Db {
    let db = Db::open_in_memory().unwrap();
    legion_mail::schema::migrate(&db).unwrap();
    db
}

fn owner() -> Address {
    Address::parse("xiaoyue@legion.local").unwrap()
}

fn fake_cfg() -> WeixinConfig {
    WeixinConfig {
        base_url: DEFAULT_BASE_URL.to_string(),
        token: "test-token".to_string(),
    }
}

/// 一条真形状的上游消息（字段名/形状照 2026-11-28 实测那条抄）。
fn wire(message_id: i64, from: &str, text: &str) -> WireMessage {
    WireMessage {
        seq: Some(1),
        message_id: Some(message_id),
        from_user_id: from.to_string(),
        to_user_id: "78fe8a6aa06e@im.bot".to_string(),
        client_id: format!("mmassistant_bypmsg_inbox_deadbeef_118_{message_id}"),
        create_time_ms: 1_795_848_869_000,
        update_time_ms: None,
        delete_time_ms: None,
        session_id: None,
        group_id: None,
        message_type: Default::default(),
        message_state: Default::default(),
        context_token: "CTX-TOKEN-MUST-NOT-LEAK".to_string(),
        item_list: vec![WireMessageItem {
            item_type: MessageItemType::Text,
            create_time_ms: None,
            update_time_ms: None,
            is_completed: None,
            msg_id: Some(format!("item-{message_id}")),
            text_item: Some(TextItem {
                text: Some(text.to_string()),
            }),
            image_item: None,
            voice_item: None,
            file_item: None,
            video_item: None,
            ref_msg: None,
        }],
    }
}

fn ok_updates(msgs: Vec<WireMessage>, buf: &str) -> GetUpdatesResponse {
    GetUpdatesResponse {
        ret: 0,
        msgs,
        sync_buf: Some("CAAY8K2zh6I0".to_string()),
        get_updates_buf: buf.to_string(),
        longpolling_timeout_ms: None,
        errcode: None,
        errmsg: None,
    }
}

/// 造一条「实测里那种」`get_updates_buf`：base64 包着的两个 protobuf 字段，
/// field 2 原样嵌着 bot token。
fn cursor_with_credential() -> String {
    let mut bytes = vec![
        0x0a, 0x09, 0x08, 0x00, 0x18, 0xf0, 0xad, 0xb3, 0x87, 0xa2, 0x34,
    ];
    let token = b"78fe8a6aa06e@im.bot:060000af56d7c5b8117e140f682c3b3f6ac967";
    assert_eq!(token.len(), 58);
    bytes.push(0x12);
    bytes.push(0x3a);
    bytes.extend_from_slice(token);
    base64::engine::general_purpose::STANDARD.encode(&bytes)
}

// ─────────────────────── 假传输 ───────────────────────

/// 状态放在 `Arc` 里，于是「给 adapter 的那个」和「测试手里那个」看的是
/// 同一份数据 —— 不然 adapter 一装箱就拿不回来了（Drop 掉了）。
#[derive(Clone)]
struct FakeTransport {
    inner: Arc<Inner>,
}

struct Inner {
    updates: Mutex<VecDeque<Result<GetUpdatesResponse, WechatIlinkError>>>,
    sent: Mutex<Vec<Value>>,
    cursors_seen: Mutex<Vec<String>>,
    delay: Duration,
}

impl FakeTransport {
    fn new() -> Self {
        Self::with_delay(Duration::ZERO)
    }

    fn with_delay(delay: Duration) -> Self {
        Self {
            inner: Arc::new(Inner {
                updates: Mutex::new(VecDeque::new()),
                sent: Mutex::new(Vec::new()),
                cursors_seen: Mutex::new(Vec::new()),
                delay,
            }),
        }
    }

    fn push(&self, r: Result<GetUpdatesResponse, WechatIlinkError>) {
        self.inner.updates.lock().unwrap().push_back(r);
    }

    fn sent_count(&self) -> usize {
        self.inner.sent.lock().unwrap().len()
    }

    fn sent_payloads(&self) -> Vec<Value> {
        self.inner.sent.lock().unwrap().clone()
    }

    fn cursors_seen(&self) -> Vec<String> {
        self.inner.cursors_seen.lock().unwrap().clone()
    }
}

impl legion_mail_weixin::Transport for FakeTransport {
    fn get_updates(
        &self,
        _base_url: &str,
        _token: &str,
        cursor: &str,
    ) -> Result<GetUpdatesResponse, WechatIlinkError> {
        if !self.inner.delay.is_zero() {
            std::thread::sleep(self.inner.delay);
        }
        self.inner
            .cursors_seen
            .lock()
            .unwrap()
            .push(cursor.to_string());
        self.inner
            .updates
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(ok_updates(Vec::new(), cursor)))
    }

    fn send_message(
        &self,
        _base_url: &str,
        _token: &str,
        msg: &Value,
    ) -> Result<Value, WechatIlinkError> {
        self.inner.sent.lock().unwrap().push(msg.clone());
        Ok(json!({ "message_id": 7_532_336_678_267_677_576i64 }))
    }
}

/// 返回 (adapter, 同一份状态的句柄)。
fn adapter_with(t: FakeTransport) -> (WeixinAdapter, FakeTransport) {
    let handle = t.clone();
    (
        WeixinAdapter::with_transport(fake_cfg(), Box::new(t)),
        handle,
    )
}

fn message_count(db: &Db) -> i64 {
    db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap()
}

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

fn force_cursor(db: &Db, channel: &str, cursor: &str) {
    db.with(|c| {
        c.execute(
            "UPDATE mail_adapter_state SET cursor = ?2 WHERE channel = ?1",
            [channel, cursor],
        )?;
        Ok(())
    })
    .unwrap();
}

// ─────────────────────── 入站 ───────────────────────

#[test]
fn inbound_text_lands_in_the_post_office() {
    let db = db();
    let t = FakeTransport::new();
    t.push(Ok(ok_updates(
        vec![wire(1001, "wxid_abc", "我又发了一条了，小月收到吗")],
        &cursor_with_credential(),
    )));
    let (mut a, _h) = adapter_with(t);

    let report = poll_into(&db, &mut a, &owner()).expect("应该落库成功");

    assert_eq!(report.fetched, 1);
    assert_eq!(report.inserted, 1);
    assert_eq!(message_count(&db), 1);

    // 发信人必须落在 weixin.local —— 落进 legion.local 就成了冒名，
    // poll_into 的闸门会整批拒掉（而那看起来像「adapter 坏了」）。
    let from: String = db
        .with(|c| Ok(c.query_row("SELECT from_addr FROM mail_message", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(from, "wxid_abc@weixin.local");
}

#[test]
fn same_batch_twice_inserts_once() {
    // at-least-once 唯一要防的那个窗口：落库成功、推游标之前崩了。
    // 不 force_cursor 的话第二遍自然拉到空批次 —— 那条测试什么也没验。
    let db = db();
    let t = FakeTransport::new();
    let buf = cursor_with_credential();
    t.push(Ok(ok_updates(vec![wire(2001, "wxid_abc", "第一条")], &buf)));
    t.push(Ok(ok_updates(vec![wire(2001, "wxid_abc", "第一条")], &buf)));
    let (mut a, _h) = adapter_with(t);

    poll_into(&db, &mut a, &owner()).unwrap();
    force_cursor(&db, "weixin", ""); // 模拟游标没推上去
    let second = poll_into(&db, &mut a, &owner()).unwrap();

    assert_eq!(second.inserted, 0, "第二遍不该落新信");
    assert_eq!(second.duplicated, 1, "应该被唯一索引吃掉");
    assert_eq!(message_count(&db), 1, "用户只能看到一条");
}

#[test]
fn non_text_message_is_skipped_not_faked() {
    let db = db();
    let t = FakeTransport::new();
    let mut m = wire(3001, "wxid_abc", "占位");
    m.item_list = vec![WireMessageItem {
        item_type: MessageItemType::Image,
        create_time_ms: None,
        update_time_ms: None,
        is_completed: None,
        msg_id: Some("img-1".into()),
        text_item: None,
        image_item: None,
        voice_item: None,
        file_item: None,
        video_item: None,
        ref_msg: None,
    }];
    t.push(Ok(ok_updates(vec![m], &cursor_with_credential())));
    let (mut a, _h) = adapter_with(t);

    let report = poll_into(&db, &mut a, &owner()).unwrap();

    assert_eq!(report.fetched, 0, "没文本就不该造出一封空信");
    assert_eq!(message_count(&db), 0);
}

#[test]
fn context_token_never_reaches_headers() {
    // context_token 是逐条消息的回复凭据。它会随 InboundItem.raw 落进
    // mail_message.headers —— 跟「游标里嵌 bot token」是同一类问题。
    let db = db();
    let t = FakeTransport::new();
    t.push(Ok(ok_updates(
        vec![wire(4001, "wxid_abc", "hi")],
        &cursor_with_credential(),
    )));
    let (mut a, _h) = adapter_with(t);

    poll_into(&db, &mut a, &owner()).unwrap();

    let headers: String = db
        .with(|c| Ok(c.query_row("SELECT headers FROM mail_message", [], |r| r.get(0))?))
        .unwrap();
    assert!(
        !headers.contains("CTX-TOKEN-MUST-NOT-LEAK"),
        "context_token 落进了 headers：{headers}"
    );
    assert!(
        headers.contains("<redacted>"),
        "应该留「这里剥过东西」的痕迹"
    );
}

// ─────────────────────── 游标（这条最重要） ───────────────────────

#[test]
fn cursor_never_carries_the_bot_token() {
    // 判据：库里那一列（会写进 SQLite 文件）里不许出现 `@im.bot`。
    let db = db();
    let t = FakeTransport::new();
    t.push(Ok(ok_updates(
        vec![wire(5001, "wxid_abc", "hi")],
        &cursor_with_credential(),
    )));
    let (mut a, _h) = adapter_with(t);

    poll_into(&db, &mut a, &owner()).unwrap();

    let stored = stored_cursor(&db, "weixin").expect("应该已经推了游标");
    assert!(
        !stored.contains("@im.bot"),
        "bot token 落进了 mail_adapter_state.cursor：{stored}"
    );
    assert!(!stored.is_empty(), "不许把游标推成空串（那等于清零位置）");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&stored)
        .expect("剥完的游标仍是合法 base64");
    assert_eq!(bytes.len(), 11, "只剩 field 1：{bytes:?}");
}

#[test]
fn scrubbed_cursor_is_what_we_send_back_upstream() {
    // 剥过的游标要能当游标用（实测 B 组：只给时间戳就能重放）。
    let db = db();
    let t = FakeTransport::new();
    t.push(Ok(ok_updates(
        vec![wire(6001, "wxid_abc", "hi")],
        &cursor_with_credential(),
    )));
    t.push(Ok(ok_updates(Vec::new(), "SECOND-BUF")));
    let (mut a, handle) = adapter_with(t);

    poll_into(&db, &mut a, &owner()).unwrap();
    poll_into(&db, &mut a, &owner()).unwrap();

    let seen = handle.cursors_seen();
    assert_eq!(seen.len(), 2, "应该拉了两次");
    assert_eq!(seen[0], "", "第一次是 initial（空串）");
    assert!(
        !seen[1].contains("@im.bot"),
        "第二次回传给上游的游标仍含凭据：{}",
        seen[1]
    );
}

#[test]
fn upstream_empty_buf_does_not_reset_cursor() {
    // 「上游没给新游标」≠「位置是空的」。后者会把游标清零，下一轮从头拉全量。
    let db = db();
    let t = FakeTransport::new();
    let buf = cursor_with_credential();
    t.push(Ok(ok_updates(vec![wire(7001, "wxid_abc", "hi")], &buf)));
    t.push(Ok(ok_updates(Vec::new(), ""))); // 上游没给新 buf
    let (mut a, _h) = adapter_with(t);

    poll_into(&db, &mut a, &owner()).unwrap();
    let first = stored_cursor(&db, "weixin").unwrap();
    poll_into(&db, &mut a, &owner()).unwrap();
    let second = stored_cursor(&db, "weixin").unwrap();

    assert_eq!(first, second, "上游没给新 buf 时游标必须原地不动");
    assert!(!second.is_empty());
}

// ─────────────────────── 错误三态 ───────────────────────

#[test]
fn swallowed_timeout_is_reported_not_silently_empty() {
    // SDK 的 get_updates 在内层 45s 超时时返回 Ok(空批次)。
    // 「网断了」和「今天没人找我」在库里必须不同形。
    let db = db();
    let t = FakeTransport::with_delay(Duration::from_millis(80));
    t.push(Ok(ok_updates(Vec::new(), "")));
    let (a, _h) = adapter_with(t);
    let mut a = a.with_suspicious_elapsed(Duration::from_millis(20));

    let err = poll_into(&db, &mut a, &owner()).unwrap_err();

    match err {
        PollError::Adapter(e) => {
            assert!(e.is_retryable(), "超时应该可重试，不是 Fatal：{e}");
            assert!(
                e.to_string().contains("超时被吞"),
                "报错要说清是哪种情况：{e}"
            );
        }
        other => panic!("应该是 adapter 错误，得到 {other:?}"),
    }
    assert_eq!(message_count(&db), 0);
    assert!(stored_cursor(&db, "weixin").is_none(), "报错了就不许推游标");
}

#[test]
fn not_ready_rejects_poll_instead_of_empty_batch() {
    // conformance 第 6 条的形状，在这个 adapter 上验一遍。
    let db = db();
    let mut a = WeixinAdapter::with_transport(
        WeixinConfig {
            base_url: DEFAULT_BASE_URL.to_string(),
            token: String::new(), // 没登录
        },
        Box::new(FakeTransport::new()),
    );

    let err = poll_into(&db, &mut a, &owner()).unwrap_err();
    match err {
        PollError::NotReady { need, .. } => assert_eq!(need, Some(Need::Login)),
        other => panic!("未就绪应该是 NotReady，得到 {other:?}"),
    }
}

#[test]
fn session_expired_becomes_reauth_and_stops_polling() {
    // 实测：-14 带着 HTTP 200 回来。归错三态就会「一直重试、永远失败、日志全绿」。
    let db = db();
    let t = FakeTransport::new();
    t.push(Err(WechatIlinkError::Api {
        message: "session timeout".into(),
        http_status: 200,
        errcode: -14,
    }));
    let (mut a, _h) = adapter_with(t);

    let err = poll_into(&db, &mut a, &owner()).unwrap_err();
    match err {
        PollError::Adapter(e) => {
            assert_eq!(e, AdapterError::NotReady { need: Need::Reauth });
            assert!(!e.is_retryable(), "重新扫码不是重试能解决的");
        }
        other => panic!("应该是 adapter 错误，得到 {other:?}"),
    }

    // 而且状态要变成「未就绪」—— 下一轮连 poll 都不该调
    //（不然日志里天天 -14，真正的故障被淹掉）
    let s = a.status();
    assert!(!s.ready);
    assert_eq!(s.need, Some(Need::Reauth));
}

#[test]
fn empty_base_url_is_a_config_problem_not_a_retry_loop() {
    let mut a = WeixinAdapter::with_transport(
        WeixinConfig {
            base_url: String::new(),
            token: "t".to_string(),
        },
        Box::new(FakeTransport::new()),
    );
    let s = a.status();
    assert!(!s.ready);
    assert_eq!(s.need, Some(Need::Config));
}

// ─────────────────────── 出站 ───────────────────────

fn out(message_id: &str, to: &str) -> OutboundItem {
    OutboundItem {
        message_id: message_id.to_string(),
        to: Address::parse(to).unwrap(),
        subject: String::new(),
        text: "收到啦".to_string(),
        reply_to_ext: None,
    }
}

#[test]
fn send_is_idempotent_on_message_id() {
    // conformance 第 8 条：我们重投时不换 id，adapter 不认这个键 ⇒ 用户收到两遍。
    //
    // ⚠️ **这条单靠自己是假绿。** 负向验证里把幂等查存删掉（五号变异），
    //    它**没红** —— 因为假传输每次都返回同一个 `message_id`，
    //    两次调用返回值自然相等。它验的是「返回值一致」，不是「没重复发」。
    //
    //    真正抓到那个变异的是下面的 `send_really_only_hits_upstream_once`
    //    （数上游调用次数）。两条凑一起才是一张完整证书：
    //    一条管「对外看得到的东西不变」，一条管「对外做的动作只发生一次」。
    let t = FakeTransport::new();
    let (mut a, _h) = adapter_with(t);

    let r1 = a.send(&out("m_001", "wxid_abc@weixin.local")).unwrap();
    let r2 = a.send(&out("m_001", "wxid_abc@weixin.local")).unwrap();

    assert_eq!(r1, r2, "同一个 message_id 必须返回同一张回执");
    assert!(!r1.external_id.is_empty(), "回执的 external_id 不能空");
}

#[test]
fn send_really_only_hits_upstream_once() {
    let t = FakeTransport::new();
    let (mut a, handle) = adapter_with(t);

    a.send(&out("m_002", "wxid_abc@weixin.local")).unwrap();
    a.send(&out("m_002", "wxid_abc@weixin.local")).unwrap();
    a.send(&out("m_002", "wxid_abc@weixin.local")).unwrap();

    assert_eq!(handle.sent_count(), 1, "三次调用只许真发一次");
}

#[test]
fn send_payload_carries_our_client_id() {
    // 带上我们自己的幂等键：实测服务端不做 client_id 去重，不能指望它，
    // 但带上无害（万一以后认了）。这条守的是「别把它忘了传」。
    let t = FakeTransport::new();
    let (mut a, handle) = adapter_with(t);

    a.send(&out("m_003", "wxid_abc@weixin.local")).unwrap();

    let payload = handle.sent_payloads().remove(0);
    assert_eq!(payload["client_id"], "m_003");
    assert_eq!(payload["to_user_id"], "wxid_abc");
    assert_eq!(payload["item_list"][0]["text_item"]["text"], "收到啦");
}

#[test]
fn send_refuses_legion_addresses() {
    // is_local() 会放行 legion.local —— 用它当判据就是「谁都能从这个路过」。
    let t = FakeTransport::new();
    let (mut a, _h) = adapter_with(t);
    let err = a.send(&out("m_004", "xiaoyue@legion.local")).unwrap_err();
    assert!(matches!(err, AdapterError::Fatal { .. }));
}

#[test]
fn upstream_without_message_id_is_fatal_not_retried() {
    // 「返回成功但没有 message_id」= 消息很可能已发出去了。
    // 归成 Retryable 就会在真人群里刷屏。
    struct NoIdTransport;
    impl legion_mail_weixin::Transport for NoIdTransport {
        fn get_updates(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<GetUpdatesResponse, WechatIlinkError> {
            unreachable!()
        }
        fn send_message(&self, _: &str, _: &str, _: &Value) -> Result<Value, WechatIlinkError> {
            Ok(json!({})) // 成功但没有 message_id
        }
    }
    let mut a = WeixinAdapter::with_transport(fake_cfg(), Box::new(NoIdTransport));
    let err = a.send(&out("m_005", "wxid_abc@weixin.local")).unwrap_err();
    assert!(
        matches!(err, AdapterError::Fatal { .. }),
        "不许重试（会重复投递），得到 {err:?}"
    );
}

#[test]
fn adapter_channel_matches_what_poll_into_writes() {
    let db = db();
    let t = FakeTransport::new();
    t.push(Ok(ok_updates(Vec::new(), "")));
    let (mut a, _h) = adapter_with(t);

    poll_into(&db, &mut a, &owner()).unwrap();

    // poll_into 用 adapter.channel().as_str() 当游标表的键
    let row: String = db
        .with(|c| Ok(c.query_row("SELECT channel FROM mail_adapter_state", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(row, "weixin");
}

#[test]
fn initial_cursor_is_empty_string() {
    assert_eq!(Cursor::initial().as_str(), "");
}
