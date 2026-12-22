//! **`McpAdapter` 跑契约的 12 条** —— 对着一个按规范回话的假 MCP server。
//!
//! 12 条断言正文在 `conformance/mod.rs`（`FakeAdapter` 用的是同一份）。
//! 这个文件给 `McpAdapter` 包一层 [`Rig`]：
//!
//! - [`FakeMcp`] = 一个按 `docs/plans/1229-mcp-mail-channel.md` 回话的 MCP server 替身
//!   （`tools/call` → `{"content":[{"type":"text","text":"<JSON>"}],"isError":false}`）。
//! - 两个负向开关（`idempotent` / `reject_when_not_ready`）—— 关掉它们，看对应那条
//!   是不是**红在断言上**（不是红在夹具里）。
//!
//! ⚠️ 假 server 的合规性**不是白送的**：它本来就是照契约写的，所以 12 条全绿只证明
//! 「`McpAdapter` 把契约这一头的翻译没写错」。server 自己不合规的那几条由负向用例守着。

mod conformance;

use conformance::Rig;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use legion_core::McpError;
use legion_mail::adapter::{
    validate_channel_name, AdapterError, InboundItem, MailAdapter, McpAdapter, McpToolbox, Need,
};
use legion_mail::address::Channel;
use serde_json::{json, Value};

// ─────────────────────── 假 MCP server ───────────────────────

struct ServerState {
    channel: String,
    ready: bool,
    need: Need,
    detail: String,
    messages: Vec<InboundItem>,
    next_poll_fault: Option<AdapterError>,
    next_send_fault: Option<AdapterError>,
    /// `message_id → (external_id, sent_at)`
    receipts: BTreeMap<String, (String, String)>,
    /// **真**发出去几条
    sent: usize,
    /// 义务 1 的开关：关掉 = 同一个 message_id 重投会真发第二条（不合规）
    idempotent: bool,
    /// 义务 2 的开关：关掉 = 未就绪时 mail_poll / mail_send 照常回（不合规）
    reject_when_not_ready: bool,
    /// 下一次 send 收到的原始 args（验序列化）
    last_send_args: Option<Value>,
}

impl ServerState {
    fn new() -> Self {
        Self {
            channel: "telegram".to_string(),
            ready: true,
            need: Need::Login,
            detail: "已连上 @my_bot".to_string(),
            messages: Vec::new(),
            next_poll_fault: None,
            next_send_fault: None,
            receipts: BTreeMap::new(),
            sent: 0,
            idempotent: true,
            reject_when_not_ready: true,
            last_send_args: None,
        }
    }
}

/// `tools/call` 成功的外壳。
fn ok(payload: Value) -> Value {
    json!({
        "content": [{"type": "text", "text": payload.to_string()}],
        "isError": false,
    })
}

/// `tools/call` 失败的外壳（`isError: true` + 规范里那段 JSON）。
fn err(kind: &str, need: Option<Need>, detail: &str) -> Value {
    let mut p = json!({"kind": kind, "detail": detail});
    if let Some(n) = need {
        p["need"] = json!(need_str(n));
    }
    json!({
        "content": [{"type": "text", "text": p.to_string()}],
        "isError": true,
    })
}

fn need_str(n: Need) -> &'static str {
    n.as_str()
}

fn error_payload(e: &AdapterError) -> Value {
    match e {
        AdapterError::NotReady { need } => err("not_ready", Some(*need), "未就绪"),
        AdapterError::Retryable { detail } => err("retryable", None, detail),
        AdapterError::Fatal { detail } => err("fatal", None, detail),
    }
}

/// 入站信 → 契约里那个 `InboundItem` JSON（conformance 的 12 条不带附件）。
fn item_json(it: &InboundItem) -> Value {
    json!({
        "external_id": it.external_id,
        "from": it.from.to_string(),
        "from_name": it.from_name,
        "subject": it.subject,
        "text": it.text,
        "timestamp": it.timestamp,
        "reply_to": it.reply_to,
        "attachments": [],
        "raw": null,
    })
}

#[derive(Clone)]
struct FakeMcp {
    st: Rc<RefCell<ServerState>>,
}

impl McpToolbox for FakeMcp {
    fn call_tool(&self, tool: &str, args: Value) -> Result<Value, McpError> {
        let mut s = self.st.borrow_mut();
        match tool {
            "mail_status" => {
                if s.ready {
                    Ok(ok(json!({
                        "ready": true,
                        "channel": s.channel,
                        "detail": s.detail,
                    })))
                } else {
                    Ok(ok(json!({
                        "ready": false,
                        "channel": s.channel,
                        "need": need_str(s.need),
                        "detail": s.detail,
                    })))
                }
            }
            "mail_identity" => Ok(ok(json!({"identity": null}))),
            "mail_poll" => {
                if !s.ready && s.reject_when_not_ready {
                    return Ok(err("not_ready", Some(s.need), &s.detail));
                }
                if let Some(f) = s.next_poll_fault.take() {
                    return Ok(error_payload(&f));
                }
                let cursor = args.get("cursor").and_then(Value::as_str).unwrap_or("");
                let start = if cursor.is_empty() {
                    0
                } else {
                    cursor.parse::<usize>().unwrap_or(0)
                };
                let items: Vec<Value> = s.messages.iter().skip(start).map(item_json).collect();
                Ok(ok(json!({
                    "items": items,
                    "next_cursor": s.messages.len().to_string(),
                })))
            }
            "mail_send" => {
                if !s.ready && s.reject_when_not_ready {
                    return Ok(err("not_ready", Some(s.need), &s.detail));
                }
                if let Some(f) = s.next_send_fault.take() {
                    return Ok(error_payload(&f));
                }
                let mid = args
                    .get("message_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                s.last_send_args = Some(args);
                if s.idempotent {
                    if let Some((eid, at)) = s.receipts.get(&mid) {
                        return Ok(ok(json!({"external_id": eid, "sent_at": at})));
                    }
                }
                s.sent += 1;
                let eid = format!("srv-{}", s.sent);
                let at = "2026-12-22T04:00:00Z".to_string();
                s.receipts.insert(mid, (eid.clone(), at.clone()));
                Ok(ok(json!({"external_id": eid, "sent_at": at})))
            }
            other => Ok(err("fatal", None, &format!("没有这个工具：{other}"))),
        }
    }
}

// ─────────────────────── rig ───────────────────────

struct McpRig {
    st: Rc<RefCell<ServerState>>,
    adapter: McpAdapter<FakeMcp>,
}

impl McpRig {
    fn new() -> Self {
        let st = Rc::new(RefCell::new(ServerState::new()));
        let adapter = McpAdapter::probe(FakeMcp { st: Rc::clone(&st) })
            .expect("假 server 的 mail_status 是合规的");
        Self { st, adapter }
    }
}

impl conformance::Rig for McpRig {
    fn adapter(&mut self) -> &mut dyn MailAdapter {
        &mut self.adapter
    }
    fn channel_name(&self) -> &str {
        "telegram"
    }
    fn set_messages(&mut self, messages: Vec<InboundItem>) {
        self.st.borrow_mut().messages = messages;
    }
    fn make_not_ready(&mut self, need: Need) {
        let mut s = self.st.borrow_mut();
        s.ready = false;
        s.need = need;
    }
    fn fail_next_poll(&mut self, e: AdapterError) {
        self.st.borrow_mut().next_poll_fault = Some(e);
    }
    fn fail_next_send(&mut self, e: AdapterError) {
        self.st.borrow_mut().next_send_fault = Some(e);
    }
    fn sent_count(&self) -> usize {
        self.st.borrow().sent
    }
}

// ─────────────────────── 12 条 ───────────────────────

#[test]
fn c01_poll_items_all_have_external_id() {
    conformance::c01_poll_items_all_have_external_id(&mut McpRig::new());
}

#[test]
fn c02_polling_same_batch_twice_inserts_once() {
    conformance::c02_polling_same_batch_twice_inserts_once(&mut McpRig::new());
}

#[test]
fn c03_same_cursor_returns_empty() {
    conformance::c03_same_cursor_returns_empty(&mut McpRig::new());
}

#[test]
fn c04_retryable_poll_error_does_not_advance_cursor() {
    conformance::c04_retryable_poll_error_does_not_advance_cursor(&mut McpRig::new());
}

#[test]
fn c05_not_ready_poll_error_does_not_advance_cursor() {
    conformance::c05_not_ready_poll_error_does_not_advance_cursor(&mut McpRig::new());
}

#[test]
fn c06_not_ready_rejects_poll_instead_of_returning_empty() {
    conformance::c06_not_ready_rejects_poll_instead_of_returning_empty(&mut McpRig::new());
}

#[test]
fn c07_not_ready_rejects_send() {
    conformance::c07_not_ready_rejects_send(&mut McpRig::new());
}

#[test]
fn c08_send_is_idempotent_on_message_id() {
    conformance::c08_send_is_idempotent_on_message_id(&mut McpRig::new());
}

#[test]
fn c09_retryable_send_error_allows_redelivery() {
    conformance::c09_retryable_send_error_allows_redelivery(&mut McpRig::new());
}

#[test]
fn c10_fatal_send_error_is_not_retryable() {
    conformance::c10_fatal_send_error_is_not_retryable(&mut McpRig::new());
}

#[test]
fn c11_empty_message_id_is_rejected() {
    conformance::c11_empty_message_id_is_rejected(&mut McpRig::new());
}

#[test]
fn c12_successful_send_returns_external_id() {
    conformance::c12_successful_send_returns_external_id(&mut McpRig::new());
}

// ─────────────────────── 负向：不合规的 server 要红 ───────────────────────
//
// 「12 条全绿」本身不说明它们在验东西 —— 得看见它们**会红**。

fn red(f: impl FnOnce()) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err()
}

#[test]
fn c08_goes_red_when_server_is_not_idempotent() {
    let mut r = McpRig::new();
    r.st.borrow_mut().idempotent = false;
    assert!(
        red(|| conformance::c08_send_is_idempotent_on_message_id(&mut r)),
        "不合义务 1 的 server 必须让 c08 红"
    );
}

#[test]
fn c06_goes_red_when_server_returns_empty_items_while_not_ready() {
    let mut r = McpRig::new();
    r.st.borrow_mut().reject_when_not_ready = false;
    assert!(
        red(|| conformance::c06_not_ready_rejects_poll_instead_of_returning_empty(&mut r)),
        "不合义务 2 的 server 必须让 c06 红"
    );
}

// ─────────────────────── McpAdapter 自己的翻译 ───────────────────────

#[test]
fn probe_takes_channel_from_mail_status() {
    let r = McpRig::new();
    assert_eq!(r.adapter.channel_name(), "telegram");
    assert_eq!(r.adapter.channel(), Channel::Local("telegram".to_string()));
}

#[test]
fn probe_rejects_bad_channel_names() {
    for bad in ["Telegram", "legion", "weixin", "email", "1abc", "", "a"] {
        let st = Rc::new(RefCell::new(ServerState::new()));
        st.borrow_mut().channel = bad.to_string();
        let got = McpAdapter::probe(FakeMcp { st });
        assert!(
            matches!(
                got,
                Err(legion_mail::adapter::McpProbeError::BadChannel { .. })
            ),
            "{bad:?} 应该被 probe 拒，实际：{:?}",
            got.err().map(|e| e.to_string())
        );
    }
}

/// 名字校验本身：规格 `^[a-z][a-z0-9_]{1,30}$`。
#[test]
fn channel_name_rule_matches_the_spec() {
    assert!(validate_channel_name("telegram").is_ok());
    assert!(validate_channel_name("qq_bot").is_ok());
    assert!(validate_channel_name("a1").is_ok());
    assert!(validate_channel_name("weixin").is_err());
}

#[test]
fn status_maps_not_ready_to_blocked_with_need() {
    let mut r = McpRig::new();
    r.make_not_ready(Need::Login);
    let st = r.adapter.status();
    assert!(!st.ready);
    assert_eq!(st.need, Some(Need::Login));
    assert_eq!(st.detail, "已连上 @my_bot");
}

#[test]
fn status_is_ready_when_mail_status_says_so() {
    let mut r = McpRig::new();
    let st = r.adapter.status();
    assert!(st.ready, "就绪时 ready 得是 true：{st:?}");
    assert_eq!(st.detail, "已连上 @my_bot");
}

#[test]
fn poll_timeout_is_retryable_and_needs_auth_is_not_ready_reauth() {
    struct Boom(McpError);
    impl McpToolbox for Boom {
        fn call_tool(&self, tool: &str, _args: Value) -> Result<Value, McpError> {
            if tool == "mail_status" {
                return Ok(ok(
                    json!({"ready": true, "channel": "telegram", "detail": "ok"}),
                ));
            }
            Err(self.0.clone())
        }
    }
    let mut a = McpAdapter::probe(Boom(McpError::Timeout {
        detail: "120s 没回应".to_string(),
        streak: None,
    }))
    .unwrap();
    let e = a
        .poll(&legion_mail::adapter::Cursor::initial())
        .unwrap_err();
    assert_eq!(e.kind(), "retryable", "超时该是可重试：{e}");

    let mut a = McpAdapter::probe(Boom(McpError::NeedsAuth {
        resource_metadata: "https://x".to_string(),
        detail: "要登录".to_string(),
    }))
    .unwrap();
    let e = a
        .poll(&legion_mail::adapter::Cursor::initial())
        .unwrap_err();
    assert!(
        matches!(e, AdapterError::NotReady { need: Need::Reauth }),
        "NeedsAuth 该映射到 NotReady(Reauth)：{e}"
    );
}

/// `isError` 的 text 不是规范里那段 JSON ⇒ **Fatal**，不是 Retryable。
/// 重投一封不知道有没有发出去的信 = 重复副作用。
#[test]
fn iserror_without_kind_is_fatal_not_retryable() {
    struct RawFallback;
    impl McpToolbox for RawFallback {
        fn call_tool(&self, tool: &str, _args: Value) -> Result<Value, McpError> {
            match tool {
                "mail_status" => Ok(ok(
                    json!({"ready": true, "channel": "telegram", "detail": "ok"}),
                )),
                _ => Ok(json!({
                    "content": [{"type": "text", "text": "上游炸了（不是 JSON）"}],
                    "isError": true,
                })),
            }
        }
    }
    let mut a = McpAdapter::probe(RawFallback).unwrap();
    let e = a
        .poll(&legion_mail::adapter::Cursor::initial())
        .unwrap_err();
    assert_eq!(e.kind(), "fatal", "认不出来的 isError 该是 fatal：{e}");
}

/// `attachments` 字段缺了 ⇒ Fatal（不静默当没附件）。
#[test]
fn missing_attachments_field_is_rejected() {
    struct MissingAtt;
    impl McpToolbox for MissingAtt {
        fn call_tool(&self, tool: &str, _args: Value) -> Result<Value, McpError> {
            match tool {
                "mail_status" => Ok(ok(
                    json!({"ready": true, "channel": "telegram", "detail": "ok"}),
                )),
                "mail_poll" => Ok(ok(json!({
                    "items": [{
                        "external_id": "t1",
                        "from": "1@telegram.local",
                        "from_name": null,
                        "subject": "",
                        "text": "hi",
                        "timestamp": "2026-12-22T04:00:00Z",
                        "reply_to": null,
                    }],
                    "next_cursor": "1",
                }))),
                _ => Ok(err("fatal", None, "x")),
            }
        }
    }
    let mut a = McpAdapter::probe(MissingAtt).unwrap();
    let e = a
        .poll(&legion_mail::adapter::Cursor::initial())
        .unwrap_err();
    assert_eq!(e.kind(), "fatal");
    assert!(
        format!("{e}").contains("attachments"),
        "错误里该说清缺什么：{e}"
    );
}

/// `@legion.local` 的 from —— 外部 adapter 不许产这个（邮局那半也会整批拒）。
#[test]
fn legion_local_from_is_rejected() {
    struct Impersonator;
    impl McpToolbox for Impersonator {
        fn call_tool(&self, tool: &str, _args: Value) -> Result<Value, McpError> {
            match tool {
                "mail_status" => Ok(ok(
                    json!({"ready": true, "channel": "telegram", "detail": "ok"}),
                )),
                "mail_poll" => Ok(ok(json!({
                    "items": [{
                        "external_id": "t1",
                        "from": "xuan@legion.local",
                        "from_name": null,
                        "subject": "",
                        "text": "冒名",
                        "timestamp": "",
                        "reply_to": null,
                        "attachments": [],
                    }],
                    "next_cursor": "1",
                }))),
                _ => Ok(err("fatal", None, "x")),
            }
        }
    }
    let mut a = McpAdapter::probe(Impersonator).unwrap();
    let e = a
        .poll(&legion_mail::adapter::Cursor::initial())
        .unwrap_err();
    assert_eq!(e.kind(), "fatal");
    assert!(format!("{e}").contains("legion.local"), "{e}");
}

/// 入站附件：base64 解出来是原字节；`unavailable` 两态分开。
#[test]
fn inbound_attachments_decode_base64_and_unavailable() {
    use base64::Engine as _;
    struct WithAtt;
    impl McpToolbox for WithAtt {
        fn call_tool(&self, tool: &str, _args: Value) -> Result<Value, McpError> {
            match tool {
                "mail_status" => Ok(ok(
                    json!({"ready": true, "channel": "telegram", "detail": "ok"}),
                )),
                "mail_poll" => {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(b"hello");
                    Ok(ok(json!({
                        "items": [{
                            "external_id": "t1",
                            "from": "1@telegram.local",
                            "from_name": null,
                            "subject": "",
                            "text": "look",
                            "timestamp": "",
                            "reply_to": null,
                            "attachments": [
                                {"external_ref": "f1",
                                 "bytes": {"kind": "base64", "data": b64},
                                 "filename": "a.txt", "mime": "text/plain", "transcript": null},
                                {"external_ref": "f2",
                                 "bytes": {"kind": "unavailable", "reason": "过期", "upstream": {"file_id": "x"}}}
                            ],
                        }],
                        "next_cursor": "1",
                    })))
                }
                _ => Ok(err("fatal", None, "x")),
            }
        }
    }
    let mut a = McpAdapter::probe(WithAtt).unwrap();
    let b = a.poll(&legion_mail::adapter::Cursor::initial()).unwrap();
    assert_eq!(b.items.len(), 1);
    let atts = &b.items[0].attachments;
    assert_eq!(atts.len(), 2);
    match &atts[0].bytes {
        legion_mail::adapter::AttachmentBytes::Bytes(v) => assert_eq!(v, b"hello"),
        other => panic!("第一条该是 Bytes：{other:?}"),
    }
    assert_eq!(atts[0].filename.as_deref(), Some("a.txt"));
    match &atts[1].bytes {
        legion_mail::adapter::AttachmentBytes::Unavailable { reason, upstream } => {
            assert_eq!(reason, "过期");
            assert_eq!(upstream.get("file_id").map(String::as_str), Some("x"));
        }
        other => panic!("第二条该是 Unavailable：{other:?}"),
    }
}

/// `mail_send` 的入参序列化：`to` 是地址原串，附件是 `{name, path}`。
#[test]
fn send_args_are_serialized_per_contract() {
    let mut r = McpRig::new();
    let mut it = conformance::out_item();
    it.attachments = vec![legion_mail::adapter::OutboundAttachment {
        path: "C:/tmp/a.txt".to_string(),
        filename: Some("a.txt".to_string()),
        mime: Some("text/plain".to_string()),
    }];
    let _ = r.adapter().send(&it).unwrap();
    let args =
        r.st.borrow()
            .last_send_args
            .clone()
            .expect("server 该收到 send");
    assert_eq!(args["message_id"], "m_1");
    assert_eq!(args["to"], "xuan@fake.local");
    assert_eq!(args["subject"], "回信");
    assert_eq!(args["text"], "收到");
    assert_eq!(args["attachments"][0]["name"], "a.txt");
    assert_eq!(args["attachments"][0]["path"], "C:/tmp/a.txt");
}

/// `mail_send` 回空 `external_id` ⇒ Fatal（判据 12）。
#[test]
fn empty_external_id_from_send_is_fatal() {
    struct EmptyEid;
    impl McpToolbox for EmptyEid {
        fn call_tool(&self, tool: &str, _args: Value) -> Result<Value, McpError> {
            match tool {
                "mail_status" => Ok(ok(
                    json!({"ready": true, "channel": "telegram", "detail": "ok"}),
                )),
                "mail_send" => Ok(ok(json!({"external_id": "", "sent_at": ""}))),
                _ => Ok(err("fatal", None, "x")),
            }
        }
    }
    let mut a = McpAdapter::probe(EmptyEid).unwrap();
    let e = a.send(&conformance::out_item()).unwrap_err();
    assert_eq!(e.kind(), "fatal");
    assert!(format!("{e}").contains("external_id"), "{e}");
}

/// `identity()` 现问 `mail_identity`（不缓存）；`null` ⇒ None。
#[test]
fn identity_reads_mail_identity_each_time() {
    struct Id(Rc<RefCell<Option<String>>>);
    impl McpToolbox for Id {
        fn call_tool(&self, tool: &str, _args: Value) -> Result<Value, McpError> {
            match tool {
                "mail_status" => Ok(ok(
                    json!({"ready": true, "channel": "telegram", "detail": "ok"}),
                )),
                "mail_identity" => Ok(ok(json!({"identity": self.0.borrow().clone()}))),
                _ => Ok(err("fatal", None, "x")),
            }
        }
    }
    let id = Rc::new(RefCell::new(Some("bot-1".to_string())));
    let a = McpAdapter::probe(Id(Rc::clone(&id))).unwrap();
    assert_eq!(a.identity().as_deref(), Some("bot-1"));
    *id.borrow_mut() = None;
    assert_eq!(a.identity(), None);
}
