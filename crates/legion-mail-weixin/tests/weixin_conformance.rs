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
use legion_mail::adapter::{
    poll_into, AdapterError, MailAdapter, Need, OutboundAttachment, OutboundItem, PollError,
};
use legion_mail::{Address, Cursor};
use legion_mail_weixin::{WeixinAdapter, WeixinConfig, DEFAULT_BASE_URL};
use serde_json::{json, Value};
use wechat_ilink::protocol::GetUpdatesResponse;
use wechat_ilink::types::{
    CDNMedia, ImageItem, MessageItemType, TextItem, WireMessage, WireMessageItem,
};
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

/// 附件落盘根 —— 测试进程里 `Roots::detect()` 隔离到临时家（`legion_core::paths`）。
fn att_root() -> std::path::PathBuf {
    legion_core::paths::Roots::detect().attachments()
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
        to_user_id: "0123456789ab@im.bot".to_string(),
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
    let token = b"0123456789ab@im.bot:000000c0ffeec0ffeec0ffeec0ffeec0ffeec0";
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
    /// 下载脚本（#1336 阶段 D）—— 没排就返 `no download scripted`
    downloads: Mutex<VecDeque<Result<Vec<u8>, WechatIlinkError>>>,
    download_calls: Mutex<usize>,
    /// 上传脚本（#1336 阶段 E）—— 没排就返 `no upload scripted`
    uploads: Mutex<VecDeque<Result<CDNMedia, WechatIlinkError>>>,
    upload_calls: Mutex<usize>,
    /// 发送脚本（#1675）—— 没排就 Ok（message_id 固定）
    send_scripts: Mutex<VecDeque<Result<Value, WechatIlinkError>>>,
    /// `send_message` 被叫了几次（包括失败的那次）
    send_calls: Mutex<usize>,
    /// 记下每次 upload 的 media_type（验两套枚举顺序不同）。
    upload_media_types: Mutex<Vec<i32>>,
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
                downloads: Mutex::new(VecDeque::new()),
                download_calls: Mutex::new(0),
                uploads: Mutex::new(VecDeque::new()),
                upload_calls: Mutex::new(0),
                send_scripts: Mutex::new(VecDeque::new()),
                send_calls: Mutex::new(0),
                upload_media_types: Mutex::new(Vec::new()),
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

    fn push_download(&self, r: Result<Vec<u8>, WechatIlinkError>) {
        self.inner.downloads.lock().unwrap().push_back(r);
    }

    fn download_calls(&self) -> usize {
        *self.inner.download_calls.lock().unwrap()
    }

    fn push_upload(&self, r: Result<CDNMedia, WechatIlinkError>) {
        self.inner.uploads.lock().unwrap().push_back(r);
    }

    fn upload_calls(&self) -> usize {
        *self.inner.upload_calls.lock().unwrap()
    }

    fn push_send(&self, r: Result<Value, WechatIlinkError>) {
        self.inner.send_scripts.lock().unwrap().push_back(r);
    }

    fn send_calls(&self) -> usize {
        *self.inner.send_calls.lock().unwrap()
    }

    fn upload_media_types(&self) -> Vec<i32> {
        self.inner.upload_media_types.lock().unwrap().clone()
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
        *self.inner.send_calls.lock().unwrap() += 1;
        let scripted = self.inner.send_scripts.lock().unwrap().pop_front();
        match scripted {
            Some(Err(e)) => Err(e),
            Some(Ok(v)) => {
                self.inner.sent.lock().unwrap().push(msg.clone());
                Ok(v)
            }
            None => {
                self.inner.sent.lock().unwrap().push(msg.clone());
                Ok(json!({ "message_id": 7_532_336_678_267_677_576i64 }))
            }
        }
    }

    fn download_media(
        &self,
        _media: &CDNMedia,
        _aes_key_override: Option<&str>,
    ) -> Result<Vec<u8>, WechatIlinkError> {
        *self.inner.download_calls.lock().unwrap() += 1;
        self.inner
            .downloads
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err(WechatIlinkError::Media("no download scripted".to_string())))
    }

    fn upload_media(
        &self,
        _base_url: &str,
        _token: &str,
        _data: &[u8],
        _to_user_id: &str,
        media_type: i32,
    ) -> Result<CDNMedia, WechatIlinkError> {
        *self.inner.upload_calls.lock().unwrap() += 1;
        self.inner
            .upload_media_types
            .lock()
            .unwrap()
            .push(media_type);
        self.inner
            .uploads
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err(WechatIlinkError::Media("no upload scripted".to_string())))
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

    let report = poll_into(&db, &mut a, &owner(), &att_root()).expect("应该落库成功");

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

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    force_cursor(&db, "weixin", ""); // 模拟游标没推上去
    let second = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    assert_eq!(second.inserted, 0, "第二遍不该落新信");
    assert_eq!(second.duplicated, 1, "应该被唯一索引吃掉");
    assert_eq!(message_count(&db), 1, "用户只能看到一条");
}

/// 造一条「实测形状」的图片消息（`type=2`、带 `image_item.media`）。
fn wire_image(message_id: i64, from: &str, mid_size: Option<i64>) -> WireMessage {
    let mut m = wire(message_id, from, "占位");
    m.item_list = vec![WireMessageItem {
        item_type: MessageItemType::Image,
        create_time_ms: None,
        update_time_ms: None,
        is_completed: None,
        msg_id: Some(format!("img-{message_id}")),
        text_item: None,
        image_item: Some(ImageItem {
            media: Some(CDNMedia {
                encrypt_query_param: Some("q-enc-1".to_string()),
                aes_key: Some("k-b64-1".to_string()),
                encrypt_type: None,
                full_url: None,
            }),
            thumb_media: None,
            aeskey: None,
            url: None,
            mid_size,
            thumb_size: None,
            thumb_width: None,
            thumb_height: None,
            hd_size: None,
        }),
        voice_item: None,
        file_item: None,
        video_item: None,
        ref_msg: None,
    }];
    m
}

fn body_of(db: &Db) -> String {
    db.with(|c| Ok(c.query_row("SELECT body_text FROM mail_message", [], |r| r.get(0))?))
        .unwrap()
}

/// 附件行（storage, blob_path, size, unavailable_reason）。
fn attachment_row(db: &Db) -> (String, Option<String>, i64, Option<String>) {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT storage, blob_path, size_bytes, unavailable_reason FROM mail_attachment",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?)
    })
    .unwrap()
}

/// 图片 item 但没有 media 引用 ⇒ 落成 `unavailable`（不是「没附件」，也不是说明信）。
#[test]
fn image_without_media_lands_as_unavailable_not_silently_dropped() {
    // #1336 阶段 D：这条以前是阶段 B 的「说明信」（`image ×1，内容未读取`）。
    // 现在 image 是可收的附件类型 —— 上游没给 media 引用 ⇒ `Unavailable { reason: "no_media" }`。
    // 「引用了但拿不到」和「没有附件」**不能长得一样**（§五.4）。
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

    let report = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

    assert_eq!(
        report.fetched, 1,
        "非文本必须进 batch，不再被 filter_map 滤掉"
    );
    assert_eq!(report.inserted, 1);
    assert_eq!(message_count(&db), 1);

    let (storage, blob_path, _, reason) = attachment_row(&db);
    assert_eq!(storage, "unavailable", "没拿到 ⇒ unavailable");
    assert_eq!(
        reason.as_deref(),
        Some("no_media"),
        "要说清为什么：{reason:?}"
    );
    assert!(
        blob_path.is_none(),
        "unavailable 不许编一个 path（§五.4）：{blob_path:?}"
    );
    let body = body_of(&db);
    assert_eq!(body, "[附件未取得] no_media", "正文要写出来，别静默");
}

/// 图片带 media、下载拿到字节 ⇒ 落成 blob 文件 + `mail_attachment` 真行 + 正文有绝对路径。
#[test]
fn image_bytes_land_as_blob_file_and_row() {
    let db = db();
    let t = FakeTransport::new();
    t.push(Ok(ok_updates(
        vec![wire_image(4001, "wxid_abc", Some(4))],
        &cursor_with_credential(),
    )));
    let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0];
    t.push_download(Ok(jpeg.clone()));
    let (mut a, h) = adapter_with(t);

    let report = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    assert_eq!(report.inserted, 1, "带附件的信也要落库");
    assert_eq!(h.download_calls(), 1, "真的去下了一次");

    let (storage, blob_path, size, reason) = attachment_row(&db);
    assert_eq!(storage, "blob");
    assert!(reason.is_none());
    assert_eq!(size, 4, "size_bytes 要跟真字节对上");
    let rel = blob_path.expect("blob 必须有 blob_path");
    assert!(
        !std::path::Path::new(&rel).is_absolute(),
        "blob_path 存的是**相对附件根**的路径（§七.5）：{rel}"
    );
    assert!(rel.contains("legion-mail-"), "前缀要对：{rel}");
    assert!(rel.ends_with(".jpg"), "按魔数认到 jpg 后缀：{rel}");

    // ⚠️ 字节要**真比**（§五.2）——不是「下载成功」这个返回值
    let abs = att_root().join(&rel);
    assert_eq!(std::fs::read(&abs).unwrap(), jpeg, "盘上字节要跟拿到的一致");

    // 正文有绝对路径（agent 直接能 read）
    let body = body_of(&db);
    assert!(body.starts_with("[附件] "), "{body}");
    assert!(
        body.contains(&abs.to_string_lossy().to_string()),
        "正文里要是绝对路径：{body} / abs={:?}",
        abs
    );
}

/// 下载 404（永久拿不到）⇒ `Unavailable` 落库，不是整批重试、也不是没附件。
#[test]
fn download_404_lands_as_unavailable_with_reason() {
    let db = db();
    let t = FakeTransport::new();
    t.push(Ok(ok_updates(
        vec![wire_image(4002, "wxid_abc", Some(4))],
        &cursor_with_credential(),
    )));
    t.push_download(Err(WechatIlinkError::Media(
        "CDN download failed: HTTP 404".to_string(),
    )));
    let (mut a, _h) = adapter_with(t);

    let report = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    assert_eq!(report.inserted, 1);

    let (storage, blob_path, size, reason) = attachment_row(&db);
    assert_eq!(storage, "unavailable");
    assert!(blob_path.is_none(), "不许编 path：{blob_path:?}");
    assert_eq!(size, 0);
    let reason = reason.expect("要有 reason");
    assert!(reason.contains("404"), "reason 要带原话：{reason}");
    assert!(
        body_of(&db).starts_with("[附件未取得] "),
        "{}",
        body_of(&db)
    );
}

/// 网络类失败（可重试）⇒ 整批 `Err`、游标不动、一封都不落。
///
/// 不许把一次网络抖动写成 `Unavailable`（那会把「永久没拿到」钉死）。
#[test]
fn retryable_download_error_holds_the_cursor() {
    let db = db();
    let t = FakeTransport::new();
    t.push(Ok(ok_updates(
        vec![wire_image(4003, "wxid_abc", Some(4))],
        &cursor_with_credential(),
    )));
    t.push_download(Err(WechatIlinkError::Io(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "timed out",
    ))));
    let (mut a, _h) = adapter_with(t);

    let err = poll_into(&db, &mut a, &owner(), &att_root()).unwrap_err();
    match err {
        PollError::Adapter(AdapterError::Retryable { detail }) => {
            assert!(detail.contains("附件下载失败"), "{detail}");
        }
        other => panic!("可重试的下载失败要报 Retryable，实际：{other:?}"),
    }
    assert_eq!(message_count(&db), 0, "整批不落");
    assert_eq!(stored_cursor(&db, "weixin"), None, "游标一步不动");
}

/// 上游自己说了超 25 MiB ⇒ 根本不去下载，直接 `Unavailable too_large`。
#[test]
fn too_large_hint_skips_the_download() {
    let db = db();
    let t = FakeTransport::new();
    let over = 25 * 1024 * 1024 + 1;
    t.push(Ok(ok_updates(
        vec![wire_image(4004, "wxid_abc", Some(over))],
        &cursor_with_credential(),
    )));
    let (mut a, h) = adapter_with(t);

    let report = poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    assert_eq!(report.inserted, 1);
    assert_eq!(h.download_calls(), 0, "明说超了就不该去下");

    let (storage, _, _, reason) = attachment_row(&db);
    assert_eq!(storage, "unavailable");
    assert_eq!(reason.as_deref(), Some("too_large(26214400)"));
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

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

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

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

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

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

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

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
    let first = stored_cursor(&db, "weixin").unwrap();
    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();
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

    let err = poll_into(&db, &mut a, &owner(), &att_root()).unwrap_err();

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

    let err = poll_into(&db, &mut a, &owner(), &att_root()).unwrap_err();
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

    let err = poll_into(&db, &mut a, &owner(), &att_root()).unwrap_err();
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
        attachments: Vec::new(),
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
        fn download_media(
            &self,
            _: &CDNMedia,
            _: Option<&str>,
        ) -> Result<Vec<u8>, WechatIlinkError> {
            unreachable!()
        }
        fn upload_media(
            &self,
            _: &str,
            _: &str,
            _: &[u8],
            _: &str,
            _: i32,
        ) -> Result<CDNMedia, WechatIlinkError> {
            unreachable!()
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

    poll_into(&db, &mut a, &owner(), &att_root()).unwrap();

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

// ─────────────────────── 一个账号、两个实例（入站 + 出站） ───────────────────────

/// `share_state()` 造的是**同一份状态**，不是副本。
///
/// ## 这条守的是什么
///
/// 入站是 18.2 秒的长轮询（2026-11-29 实测 18.54s / 18.12s），出站是毫秒级
/// —— 两者必须能同时活着。方案不是 `Arc<Mutex<dyn MailAdapter>>`：出站等锁时
/// 无法区分「再等 200ms」和「永远抽不到」，而那种失败是**静默的**（信留在
/// `queued`，日志全绿）。而是两个实例共享一份 `AdapterState`。
/// 这条测的就是「真的共享了」。
///
/// ## 判据为什么是「入站再发一遍」
///
/// `known_contexts()` 只能证明 context 缓存共享。`sent`（幂等记录）那半更关键：
/// 出站实例发过的信，入站实例必须也认得 —— 否则重投会真发第二次，用户在
/// 微信里收到两条一模一样的话。
///
/// 所以：出站发一次（上游收到 1 条），**入站拿同一个 `message_id` 再发**，
/// 上游计数必须还是 1。如果 `share_state` 被改成深拷贝，入站那份 `sent` 会是
/// 空的 ⇒ 它真发第二次 ⇒ 计数 2 ⇒ 这条红。
#[test]
fn share_state_is_one_state_not_a_copy() {
    let t = FakeTransport::new();
    t.push(Ok(ok_updates(
        vec![wire(2001, "wxid_abc", "在吗")],
        "buf-2",
    )));
    let (mut inbound, h) = adapter_with(t);

    // 入站拉一轮：攒下 wxid_abc 的 context_token
    inbound.poll(&Cursor::initial()).expect("poll 该成功");
    assert_eq!(inbound.known_contexts(), 1, "入站自己攒到了");

    // 出站实例：同一个账号的第二个门
    let mut outbound = inbound.share_state();
    assert_eq!(
        outbound.known_contexts(),
        1,
        "share_state 必须共享 context，不是拷贝"
    );

    let item = OutboundItem {
        message_id: "m_shared_1".into(),
        to: Address::parse("wxid_abc@weixin.local").unwrap(),
        subject: String::new(),
        text: "在的".into(),
        reply_to_ext: None,
        attachments: Vec::new(),
    };

    outbound.send(&item).expect("出站该发成功");
    assert_eq!(h.sent_count(), 1);

    // ⭐ 关键一行：入站也认得这条幂等键（同一份 `sent`）
    inbound.send(&item).expect("入站该命中幂等，直接返回回执");
    assert_eq!(
        h.sent_count(),
        1,
        "入站看得见出站发过的那条 —— 没真发第二遍（深拷贝会变成 2）"
    );

    // 健康状态也共享：两头看到的是同一个值
    assert_eq!(
        outbound.status().detail,
        inbound.status().detail,
        "health 是同一份"
    );
}

// ─────────────────────── 阶段 E：出站发附件 ───────────────────────

fn out_with_attachment(
    message_id: &str,
    to: &str,
    mime: &str,
) -> (OutboundItem, tempfile::TempDir) {
    // 真文件落唯一临时目录（adapter 是「读文件那一侧」，会真 fs::read）。
    // TempDir 交给调用方保持存活 —— 一 drop 文件就没了。
    let dir = tempfile::Builder::new()
        .prefix("legion-e-wx-")
        .tempdir()
        .expect("建唯一临时目录");
    let f = dir.path().join("payload.png");
    std::fs::write(&f, b"\x89PNG\r\n\x1a\noutbound-bytes").unwrap();
    let item = OutboundItem {
        message_id: message_id.to_string(),
        to: Address::parse(to).unwrap(),
        subject: String::new(),
        text: "收到啦".to_string(),
        reply_to_ext: None,
        attachments: vec![OutboundAttachment {
            path: f.to_string_lossy().into_owned(),
            filename: Some("照片.png".to_string()),
            mime: Some(mime.to_string()),
        }],
    };
    (item, dir)
}

fn uploaded_media() -> CDNMedia {
    CDNMedia {
        encrypt_query_param: Some("encrypted_query_param=abc".to_string()),
        aes_key: Some("a2V5".to_string()),
        encrypt_type: Some(1),
        full_url: None,
    }
}

/// 带附件的 send ⇒ **分段发**（#1675）：正文一条 text message，附件一条 media message。
///
/// ⚠️ 2026-12-20 真机：iLink 拒收「text item 和 media item 同封」的 item_list
/// （`{"ret":-2,"errmsg":"invalid arguments"}`，跟 msg_id 撞不撞车无关）。
#[test]
fn send_with_attachment_splits_caption_and_media_into_two_messages() {
    let (item, _f) = out_with_attachment("m_e01", "wxid_abc@weixin.local", "image/png");
    let (mut a, h) = adapter_with(FakeTransport::new());
    h.push_upload(Ok(uploaded_media()));
    a.send(&item).expect("带附件的 send 该成功");

    assert_eq!(h.upload_calls(), 1, "真上传了一次");
    assert_eq!(h.sent_count(), 2, "正文一条 + 附件一条（不能同封）");
    let payloads = h.sent_payloads();

    // ① 正文段：只有 text_item
    assert_eq!(
        payloads[0]["client_id"],
        json!("m_e01-text"),
        "正文段的 client_id"
    );
    let t_items = payloads[0]["item_list"].as_array().unwrap();
    assert_eq!(t_items.len(), 1, "正文段只有 text_item 一个 item");
    assert_eq!(t_items[0]["type"], json!(1));
    assert_eq!(
        t_items[0]["text_item"]["text"],
        json!("收到啦"),
        "正文原样带"
    );

    // ② 附件段：只有 image_item
    assert_eq!(
        payloads[1]["client_id"],
        json!("m_e01-att0"),
        "附件段的 client_id"
    );
    let m_items = payloads[1]["item_list"].as_array().unwrap();
    assert_eq!(m_items.len(), 1, "media 段只有它一个 item");
    let img = &m_items[0];
    assert_eq!(img["type"], json!(2), "image item type 应是 2");
    assert!(
        img["image_item"]["media"].is_object(),
        "image_item 带 media 引用"
    );
    assert_eq!(
        img["image_item"]["media"]["encrypt_query_param"],
        json!("encrypted_query_param=abc")
    );

    // 回归栅栏：**任何一条** payload 的 item_list 都不许同时含 text item 和 media item。
    for p in &payloads {
        let items = p["item_list"].as_array().unwrap();
        let has_text = items.iter().any(|it| it["type"] == 1);
        let has_media = items.iter().any(|it| it["type"] != 1);
        assert!(
            !(has_text && has_media),
            "iLink 拒收 text item 和 media item 混着的 item_list（#1675）：{p}"
        );
    }
}

/// mime 粗分：image/png 用 upload media_type=1（不是 item type=2）——
/// A 闸门 wire 事实里两套枚举顺序不同，别复用常量。
#[test]
fn upload_media_type_differs_from_item_type() {
    for (mime, want_upload, want_item) in [
        ("image/png", 1, 2),
        ("audio/silk", 4, 3),
        ("video/mp4", 2, 5),
        ("application/pdf", 3, 4),
    ] {
        let (item, _f) = out_with_attachment("m_e02", "wxid_abc@weixin.local", mime);
        let (mut a, h) = adapter_with(FakeTransport::new());
        h.push_upload(Ok(uploaded_media()));
        a.send(&item).unwrap();
        let payloads = h.sent_payloads();
        let media = payloads
            .iter()
            .flat_map(|p| p["item_list"].as_array().unwrap().iter())
            .find(|it| it["type"] == want_item)
            .unwrap_or_else(|| panic!("{mime} 该出 item type {want_item}"));
        assert!(
            media.as_object().unwrap().values().any(|v| v.is_object()),
            "{mime} 的 item 里有媒体对象"
        );
        assert_eq!(
            h.upload_media_types(),
            vec![want_upload],
            "{mime} 的 upload media_type 该是 {want_upload}（跟 item type {want_item} 不同序）"
        );
    }
}

/// 上传失败不许静默当纯文本发出去 —— 必须返回错误，且不 send。
#[test]
fn upload_failure_is_error_not_silent_text_fallback() {
    let (item, _f) = out_with_attachment("m_e03", "wxid_abc@weixin.local", "image/png");
    let (mut a, h) = adapter_with(FakeTransport::new());
    h.push_upload(Err(WechatIlinkError::Media("cdn 500".to_string())));
    let err = a.send(&item).unwrap_err();
    assert!(
        matches!(err, AdapterError::Retryable { .. }),
        "上传失败该是可重试错误，得到 {err:?}"
    );
    assert_eq!(
        h.sent_count(),
        0,
        "上传失败时不许发出任何 payload（尤其不许退回纯文本）"
    );
}

/// 幂等对 media 分支同样生效：同 message_id 重投，上游只发一次、只上传一次。
#[test]
fn media_send_is_idempotent_on_message_id() {
    let (item, _f) = out_with_attachment("m_e04", "wxid_abc@weixin.local", "image/png");
    let (mut a, h) = adapter_with(FakeTransport::new());
    h.push_upload(Ok(uploaded_media()));
    a.send(&item).unwrap();
    h.push_upload(Ok(uploaded_media()));
    a.send(&item).expect("重投该命中幂等，直接返回回执");
    assert_eq!(
        h.sent_count(),
        2,
        "同 message_id 只真发一次（正文一条 + 附件一条）"
    );
    assert_eq!(h.upload_calls(), 1, "重投不该再传一遍");
}

/// 文件不存在 ⇒ Fatal（不是静默跳过，也不是 Retryable）。
#[test]
fn missing_attachment_file_is_fatal_not_silent() {
    let (mut item, dir) = out_with_attachment("m_e05", "wxid_abc@weixin.local", "image/png");
    item.attachments[0].path = dir
        .path()
        .join("does-not-exist.bin")
        .to_string_lossy()
        .into_owned();
    let (mut a, h) = adapter_with(FakeTransport::new());
    let err = a.send(&item).unwrap_err();
    assert!(
        matches!(err, AdapterError::Fatal { .. }),
        "读不到文件该 Fatal，得到 {err:?}"
    );
    assert_eq!(h.sent_count(), 0, "不许发出去");
    assert_eq!(h.upload_calls(), 0, "读都没读到就不该上传");
}

/// 正文为空（或全是空白）⇒ 不发 text 段，只发附件那一条 media message。
#[test]
fn attachment_with_empty_text_sends_only_one_media_message() {
    let (mut item, _f) = out_with_attachment("m_e06", "wxid_abc@weixin.local", "image/png");
    item.text = "   ".to_string();
    let (mut a, h) = adapter_with(FakeTransport::new());
    h.push_upload(Ok(uploaded_media()));
    a.send(&item).unwrap();

    assert_eq!(h.sent_count(), 1, "没正文就不发 text 段");
    let payloads = h.sent_payloads();
    assert_eq!(payloads[0]["client_id"], json!("m_e06-att0"));
    assert_eq!(payloads[0]["item_list"].as_array().unwrap().len(), 1);
}

/// 两个附件 ⇒ 三段：正文一条 + 每条附件各一条（`item_list` 各一个 item）。
#[test]
fn two_attachments_go_as_two_media_messages() {
    let (mut item, _f) = out_with_attachment("m_e07", "wxid_abc@weixin.local", "image/png");
    let second = item.attachments[0].clone();
    item.attachments.push(second);
    let (mut a, h) = adapter_with(FakeTransport::new());
    h.push_upload(Ok(uploaded_media()));
    h.push_upload(Ok(uploaded_media()));
    a.send(&item).unwrap();

    assert_eq!(h.upload_calls(), 2, "每条附件各上传一次");
    assert_eq!(h.sent_count(), 3, "1 条正文 + 2 条附件");
    let payloads = h.sent_payloads();
    assert_eq!(payloads[0]["client_id"], json!("m_e07-text"));
    assert_eq!(payloads[1]["client_id"], json!("m_e07-att0"));
    assert_eq!(payloads[2]["client_id"], json!("m_e07-att1"));
    for p in &payloads[1..] {
        assert_eq!(
            p["item_list"].as_array().unwrap().len(),
            1,
            "每条附件各一封"
        );
    }
}

/// 分段途中失败 ⇒ 重投**从断点续**：已发出去的段不重发（否则 caption 会被刷到 20 条）。
#[test]
fn partial_send_failure_resumes_without_resending_sent_parts() {
    let (item, _f) = out_with_attachment("m_e08", "wxid_abc@weixin.local", "image/png");
    let (mut a, h) = adapter_with(FakeTransport::new());
    h.push_upload(Ok(uploaded_media()));
    h.push_send(Ok(json!({ "message_id": 111i64 }))); // 正文段成功
    h.push_send(Err(WechatIlinkError::Media("boom".to_string()))); // 附件段挂
    let err = a.send(&item).unwrap_err();
    assert!(
        matches!(err, AdapterError::Retryable { .. }),
        "附件段失败该是 Retryable，得到 {err:?}"
    );
    assert_eq!(h.send_calls(), 2, "第一次：正文 + 附件各试了一次");
    assert_eq!(h.sent_count(), 1, "只有正文段成功");

    // 重投：只补发附件段
    h.push_upload(Ok(uploaded_media()));
    h.push_send(Ok(json!({ "message_id": 222i64 })));
    let receipt = a.send(&item).expect("重投该从断点续成功");
    assert_eq!(h.send_calls(), 3, "第二次只发了一段（不重发正文）");
    assert_eq!(h.sent_count(), 2, "成功发出两条：正文 + 附件，各一次");
    let payloads = h.sent_payloads();
    assert_eq!(
        payloads[1]["client_id"],
        json!("m_e08-att0"),
        "补发的是附件段"
    );
    assert_eq!(
        receipt.external_id, "222",
        "external_id = 最后一段的 message_id"
    );
}

/// 断点续**不重传已发出去的附件**（#1676 复核 ①）：2 附件，text + att0 发成功、
/// att1 挂 ⇒ 重投只上传 att1（upload_calls 只 +1，不回到第 0 条重来）。
#[test]
fn resume_does_not_reupload_already_sent_attachment() {
    let (mut item, _f) = out_with_attachment("m_e09", "wxid_abc@weixin.local", "image/png");
    let second = item.attachments[0].clone();
    item.attachments.push(second);
    let (mut a, h) = adapter_with(FakeTransport::new());
    h.push_upload(Ok(uploaded_media())); // att0 上传
    h.push_upload(Ok(uploaded_media())); // att1 上传
    h.push_send(Ok(json!({ "message_id": 111i64 }))); // text 成功
    h.push_send(Ok(json!({ "message_id": 112i64 }))); // att0 成功
    h.push_send(Err(WechatIlinkError::Media("boom".to_string()))); // att1 挂
    let err = a.send(&item).unwrap_err();
    assert!(matches!(err, AdapterError::Retryable { .. }), "{err:?}");
    assert_eq!(h.upload_calls(), 2, "第一次：两条附件各传一次");
    assert_eq!(h.sent_count(), 2, "text + att0 已发出去");

    // 重投：只补 att1 —— 只上传 att1 一次，不重传 att0
    h.push_upload(Ok(uploaded_media()));
    h.push_send(Ok(json!({ "message_id": 222i64 })));
    a.send(&item).expect("重投该从断点续成功");
    assert_eq!(h.upload_calls(), 3, "重投只传 att1（不重传已发出的 att0）");
    assert_eq!(h.send_calls(), 4, "第一次 3 次 send + 重投 1 次 send");
    assert_eq!(h.sent_count(), 3, "text + att0 + att1，各一次");
    let payloads = h.sent_payloads();
    assert_eq!(payloads[2]["client_id"], json!("m_e09-att1"));
}

/// 2 个附件：第 2 个 upload 失败 ⇒ **一条都不发**（上传在发任何消息之前）。
/// （#1676 复核 ③：这条顺序保证之前只有 1 个附件的用例在钉。）
#[test]
fn second_upload_failure_sends_nothing() {
    let (mut item, _f) = out_with_attachment("m_e10", "wxid_abc@weixin.local", "image/png");
    let second = item.attachments[0].clone();
    item.attachments.push(second);
    let (mut a, h) = adapter_with(FakeTransport::new());
    h.push_upload(Ok(uploaded_media())); // att0 上传成功
    h.push_upload(Err(WechatIlinkError::Media("cdn 500".to_string()))); // att1 挂
    let err = a.send(&item).unwrap_err();
    assert!(
        matches!(err, AdapterError::Retryable { .. }),
        "上传失败该退避重试（retryable），得到 {err:?}"
    );
    assert_eq!(h.upload_calls(), 2, "两条都试过上传");
    assert_eq!(
        h.send_calls(),
        0,
        "第 2 个附件传不上去 ⇒ 一条消息都不发（否走不到文字）"
    );
    assert_eq!(h.sent_count(), 0);
}
