//! [`McpAdapter`] —— 把一条 MCP server 上的四个约定工具翻译成 [`MailAdapter`]。
//!
//! 规范在 `docs/plans/1229-mcp-mail-channel.md`（四个工具名 · 入参 / 返回形状 · 四条义务）。
//! 这里是它的第一个实现，也是**唯一一个** legion 侧的 MCP 通道代码：以后接一个通道 =
//! 写一个 Python MCP server，legion 0 行改动。
//!
//! ## 为什么不是直接咬 `McpManager`
//!
//! `McpManager` 住在 `legion-core`，`legion-mail` 已经依赖它 —— 技术上可以。
//! 但这层中间隔一个 [`McpToolbox`]（一个方法：调一次 `tools/call`）有两个理由：
//!
//! - **测试**：契约的 12 条 conformance 要能对 `McpAdapter` 跑，而「让真 MCP
//!   server 恰好断网 / 恰好未就绪」造不出来（[`FakeAdapter`] 的模块文档是同一句话）。
//!   一个按脚本回话的 [`McpToolbox`] 就是那个「假 server」的最小形态。
//! - **调用路径**：生产走 `call_tool_shared`（短锁，不排别的 server，见 `manager.rs` 的
//!   那个长篇注释）；直接握 `&mut McpManager` 会把整把锁在两次往返之间攥着。
//!
//! ## 一次往返 = `content[0].text` 里的一段 JSON
//!
//! MCP 的 `tools/call` 返回的是 `{"content": [...], "isError": bool}` —— 协议本身
//! 不规定内容。我们的约定只认一件事：
//!
//! | | 认什么 | 认不出来怎么办 |
//! |---|---|---|
//! | 成功 | `content[0].text` 是一段 JSON（就是规范里那张表） | [`AdapterError::Fatal`] —— 不是 `Retryable` |
//! | 失败 | `isError: true` + `content[0].text` 是 `{"kind","detail","need"?}` | 同上 |
//!
//! ⚠️ **认不出来一律 `Fatal`，不是 `Retryable`**：重投一封不知道有没有发出去的信 =
//! 重复副作用。只在**传输层**出错（超时 / 断连）才 `Retryable`。
//!
//! ## `send` 的幂等不在这一层
//!
//! 契约第 1 条义务是 **server 的**（按 `message_id` 幂等）。adapter 这边没有内存
//! 幂等表 —— 内存表重启就没了，有它反而让人以为「重投不会发两遍」这个保证在 legion 侧。
//! 真发没发出去只有 server 知道，所以去重也在 server 那边。

use std::sync::{Arc, Mutex};

use base64::Engine as _;
use legion_core::{McpError, McpManager};
use serde_json::{json, Value};

use super::{
    AdapterError, AdapterStatus, AttachmentBytes, Cursor, InboundAttachment, InboundItem,
    MailAdapter, Need, OutboundAttachment, OutboundItem, PollBatch, SendReceipt,
};
use crate::address::{Address, Channel};

/// 契约里三个必需的工具名（`mail_identity` 可缺 —— 缺 = 不声明身份）。
pub const TOOL_STATUS: &str = "mail_status";
pub const TOOL_IDENTITY: &str = "mail_identity";
pub const TOOL_POLL: &str = "mail_poll";
pub const TOOL_SEND: &str = "mail_send";

/// 通道名校验的保留名。
///
/// `legion` 是 agent ↔ agent 那条边；`email` 是公网邮件；`weixin` 是内置 iLink
/// （`Channel::WEIXIN`）—— 撞上它 = 两条边写同一行游标表。
pub const RESERVED_CHANNELS: [&str; 3] = ["legion", "email", "weixin"];

/// 通道名约束：`^[a-z][a-z0-9_]{1,30}$` + 非保留名。
///
/// 返回 `Err(why)` —— `why` 是给人看的一句（写进装配层的错误信息）。
pub fn validate_channel_name(name: &str) -> Result<(), String> {
    let bytes = name.as_bytes();
    if bytes.is_empty() {
        return Err("channel 是空的".to_string());
    }
    if bytes.len() < 2 || bytes.len() > 31 {
        return Err(format!(
            "channel {name:?} 长度 {} 不在 2..=31（`^[a-z][a-z0-9_]{{1,30}}$`）",
            bytes.len()
        ));
    }
    if !bytes[0].is_ascii_lowercase() {
        return Err(format!("channel {name:?} 第一个字符必须是小写字母"));
    }
    for (i, b) in bytes.iter().enumerate().skip(1) {
        if !b.is_ascii_lowercase() && !b.is_ascii_digit() && *b != b'_' {
            return Err(format!(
                "channel {name:?} 第 {} 个字符 {:?} 不在 [a-z0-9_] 里",
                i + 1,
                *b as char
            ));
        }
    }
    if RESERVED_CHANNELS.contains(&name) {
        return Err(format!(
            "channel {name:?} 是保留名（{RESERVED_CHANNELS:?}）"
        ));
    }
    Ok(())
}

// ─────────────────────── 依赖口 ───────────────────────

/// 调一次 `tools/call` 的最小依赖。生产是 [`SharedMcpToolbox`]，测试是脚本化假 server。
///
/// `&self` 而不是 `&mut self`：`McpManager` 的短锁调用 `call_tool_shared` 拿的就是
/// `&Arc<Mutex<…>>`，而 [`MailAdapter::identity`] 拿的是 `&self` —— 要现问上游身份就得能
/// 在共享引用上打这一通。
pub trait McpToolbox {
    /// 返回的是 MCP `tools/call` 的**原始结果**（`{"content":[…],"isError":…}`）。
    fn call_tool(&self, tool: &str, args: Value) -> Result<Value, McpError>;
}

/// 生产实现：短锁拿句柄 → 锁外真调 → 死了救一次（全在 `call_tool_shared` 里）。
#[derive(Clone)]
pub struct SharedMcpToolbox {
    pub manager: Arc<Mutex<McpManager>>,
    pub server_id: String,
}

impl McpToolbox for SharedMcpToolbox {
    fn call_tool(&self, tool: &str, args: Value) -> Result<Value, McpError> {
        legion_core::mcp::manager::call_tool_shared(&self.manager, &self.server_id, tool, args)
    }
}

// ─────────────────────── 装配失败 ───────────────────────

/// [`McpAdapter::probe`] 失败的原因。装配层拿它决定「不装配 + 报出来」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpProbeError {
    /// `mail_status` 这一通没打成（传输 / 超时 / 要登录 …）
    Tool(McpError),
    /// `mail_status` 回了东西，但不是规范里那张表（`isError` / 不是 JSON / 缺 `channel`）
    Malformed(String),
    /// `channel` 不合约束（或撞保留名）
    BadChannel { value: String, why: String },
}

impl std::fmt::Display for McpProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            McpProbeError::Tool(e) => write!(f, "mail_status 调不通：{e}"),
            McpProbeError::Malformed(why) => write!(f, "mail_status 不合契约：{why}"),
            McpProbeError::BadChannel { value, why } => {
                write!(f, "channel {value:?} 不能用：{why}")
            }
        }
    }
}

impl std::error::Error for McpProbeError {}

// ─────────────────────── adapter ───────────────────────

/// 一条 MCP server 当通道时的 [`MailAdapter`]。
///
/// `channel` 在 [`probe`](Self::probe) 那一刻定死：`MailAdapter::channel(&self)` 不能
/// 打网络，而名字是 server 的属性（`mail_status.channel`）—— 所以只能装配时问一次。
/// 之后 server 改了 `channel` 会怎样？**不会怎样**（游标还写旧名那一行）——
/// 这是规范里为什么写「`channel` 是 server 的属性」：改名 = 换一条通道，
/// 得卸了重装，不是运行期能漂的东西。
pub struct McpAdapter<T: McpToolbox> {
    toolbox: T,
    channel: String,
}

impl<T: McpToolbox> McpAdapter<T> {
    /// 探一次 `mail_status`：校验 `channel` 名，定下这条 adapter 的通道名。
    ///
    /// ⚠️ 这一步**不看 `ready`** —— 「server 起着但还没登录」是一条合法的、装配得起来的
    /// 通道（微信扫码等十几分钟是常态，见 `adapter/mod.rs` 模块文档）。装配能不能
    /// 起线程是装配层的事（`ready=false` 时不该登记域名 / 不该投）。
    pub fn probe(toolbox: T) -> Result<Self, McpProbeError> {
        let payload = toolbox
            .call_tool(TOOL_STATUS, json!({}))
            .map_err(McpProbeError::Tool)?;
        let payload = decode_ok_payload(&payload).map_err(McpProbeError::Malformed)?;
        let channel = payload
            .get("channel")
            .and_then(Value::as_str)
            .ok_or_else(|| McpProbeError::Malformed("mail_status 缺 channel 字段".to_string()))?;
        validate_channel_name(channel).map_err(|why| McpProbeError::BadChannel {
            value: channel.to_string(),
            why,
        })?;
        Ok(Self {
            toolbox,
            channel: channel.to_string(),
        })
    }

    /// 这条 adapter 的通道名（= `mail_status.channel`）。
    pub fn channel_name(&self) -> &str {
        &self.channel
    }

    /// 再造一份**指向同一条 server / 同一个通道名**的 adapter（出站那份）。
    ///
    /// 入站和出站各要一个 `Box<dyn MailAdapter + Send>`。`McpAdapter` 没有共享状态
    /// （没有内存幂等表、没有 context_token —— 那些是内置 weixin adapter 才有的，
    /// 见 `mail_outbound::start` 的文档），所以「share」在这里只是 clone 一份 toolbox。
    pub fn fork(&self) -> Self
    where
        T: Clone,
    {
        Self {
            toolbox: self.toolbox.clone(),
            channel: self.channel.clone(),
        }
    }

    /// 调一个工具，把 `tools/call` 的结果翻译成「契约里的那段 JSON」或一个 [`AdapterError`]。
    fn call(&self, tool: &str, args: Value) -> Result<Value, AdapterError> {
        let raw = self.toolbox.call_tool(tool, args).map_err(map_mcp_error)?;
        decode_result(&raw)
    }
}

impl<T: McpToolbox> MailAdapter for McpAdapter<T> {
    fn channel(&self) -> Channel {
        Channel::Local(self.channel.clone())
    }

    /// 现问 `mail_identity`（不缓存 —— 换账号之后缓存下来的值不会变，票门就白设了）。
    ///
    /// 调不通 / server 没这个工具 / 回了 `null` ⇒ `None`（=「不声明身份」）。
    /// 规范里 `mail_identity` 可缺，所以这里的失败一律降级成 `None`，不报错。
    fn identity(&self) -> Option<String> {
        let raw = self.toolbox.call_tool(TOOL_IDENTITY, json!({})).ok()?;
        let payload = decode_result(&raw).ok()?;
        payload
            .get("identity")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    fn status(&mut self) -> AdapterStatus {
        // 传输层失败要如实报出来（不能报成「未就绪，需要配置」之外的东西 ——
        // `AdapterStatus` 没有「不知道」这一格，见 `adapter/mod.rs`）。
        let raw = match self.toolbox.call_tool(TOOL_STATUS, json!({})) {
            Ok(v) => v,
            Err(e) => {
                let need = match &e {
                    McpError::NeedsAuth { .. } => Need::Reauth,
                    _ => Need::Config,
                };
                return AdapterStatus::blocked(need, format!("MCP 调用 {TOOL_STATUS} 失败：{e}"));
            }
        };
        let payload = match decode_result(&raw) {
            Ok(p) => p,
            Err(e) => {
                let need = match &e {
                    AdapterError::NotReady { need } => *need,
                    _ => Need::Config,
                };
                return AdapterStatus::blocked(need, format!("{e}"));
            }
        };
        let ready = payload
            .get("ready")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let detail = payload
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if ready {
            AdapterStatus::ready(detail)
        } else {
            let need = payload
                .get("need")
                .and_then(Value::as_str)
                .map(parse_need)
                .unwrap_or(Need::Config);
            AdapterStatus::blocked(need, detail)
        }
    }

    fn poll(&mut self, cursor: &Cursor) -> Result<PollBatch, AdapterError> {
        // 不先问 `mail_status`：规范义务 2 就是「未就绪时 `mail_poll` 自己回 not_ready 的
        // isError」。每 tick 多打一次往返，换的只是「不信 server 守契约」—— 而守不守
        // 是合规性判据（c06 验的就是这一条），不该由 adapter 替它兜。
        let payload = self.call(TOOL_POLL, json!({ "cursor": cursor.as_str() }))?;
        let items_v = payload
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| malformed("mail_poll 返回缺 items 数组"))?;
        let mut items = Vec::with_capacity(items_v.len());
        for iv in items_v {
            items.push(parse_inbound_item(iv).map_err(|why| AdapterError::Fatal { detail: why })?);
        }
        let next = payload
            .get("next_cursor")
            .and_then(Value::as_str)
            .ok_or_else(|| malformed("mail_poll 返回缺 next_cursor 字符串"))?;
        Ok(PollBatch {
            items,
            next_cursor: Cursor::new(next),
        })
    }

    fn send(&mut self, item: &OutboundItem) -> Result<SendReceipt, AdapterError> {
        // 判据 11：空 message_id 是调用方的错，不能当成一条正常消息发出去。
        if item.message_id.is_empty() {
            return Err(AdapterError::Fatal {
                detail: "message_id 是空的 —— 没有幂等键就不许发".to_string(),
            });
        }
        let args = json!({
            "message_id": item.message_id,
            "to": item.to.to_string(),
            "subject": item.subject,
            "text": item.text,
            "reply_to_ext": item.reply_to_ext,
            "attachments": outbound_attachments_to_json(&item.attachments),
        });
        let payload = self.call(TOOL_SEND, args)?;
        let external_id = payload
            .get("external_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if external_id.is_empty() {
            // 判据 12：发出去了就得能对上账。
            return Err(AdapterError::Fatal {
                detail: "mail_send 回了空 external_id —— 发出去了查不到是哪条".to_string(),
            });
        }
        let sent_at = payload
            .get("sent_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Ok(SendReceipt {
            external_id,
            sent_at,
        })
    }
}

// ─────────────────────── 翻译 ───────────────────────

fn malformed(why: &str) -> AdapterError {
    AdapterError::Fatal {
        detail: format!("回复不合契约：{why}"),
    }
}

/// `kind` / `need` 字符串 → 枚举。认不出来给 `None`（调用方决定默认）。
fn parse_need(s: &str) -> Need {
    match s {
        "login" => Need::Login,
        "reauth" => Need::Reauth,
        _ => Need::Config,
    }
}

/// 传输层错误 → [`AdapterError`]。
///
/// | McpError | AdapterError |
/// |---|---|
/// | `NeedsAuth` | `NotReady { Reauth }`（要人再去登一次，不是网络抖） |
/// | `NoSuchServer` / `Unsupported` | `Fatal`（重试不会好） |
/// | 超时 / 传输 / 握手 / 协议 / 起不来 | `Retryable`（措辞里带原文） |
fn map_mcp_error(e: McpError) -> AdapterError {
    match e {
        McpError::NeedsAuth { .. } => AdapterError::NotReady { need: Need::Reauth },
        McpError::NoSuchServer(_) | McpError::Unsupported(_) => AdapterError::Fatal {
            detail: format!("MCP 调用不可恢复：{e}"),
        },
        McpError::Spawn(_)
        | McpError::Handshake(_)
        | McpError::Protocol(_)
        | McpError::Transport(_)
        | McpError::Timeout { .. } => AdapterError::Retryable {
            detail: format!("MCP 调用失败：{e}"),
        },
    }
}

/// `tools/call` 的原始结果 → 契约里那段 JSON / 一个 [`AdapterError`]。
fn decode_result(raw: &Value) -> Result<Value, AdapterError> {
    let is_error = raw.get("isError").and_then(Value::as_bool).unwrap_or(false);
    let text = raw
        .pointer("/content/0/text")
        .and_then(Value::as_str)
        .unwrap_or("");

    if is_error {
        // 先看是不是规范里那段 JSON：{"kind": "...", "need"?: "...", "detail": "..."}
        if let Ok(p) = serde_json::from_str::<Value>(text) {
            if let Some(kind) = p.get("kind").and_then(Value::as_str) {
                let detail = p
                    .get("detail")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(text)
                    .to_string();
                return Err(match kind {
                    "not_ready" => AdapterError::NotReady {
                        need: p
                            .get("need")
                            .and_then(Value::as_str)
                            .map(parse_need)
                            .unwrap_or(Need::Reauth),
                    },
                    "retryable" => AdapterError::Retryable { detail },
                    // 认不出来的 kind 按 fatal：重投不知道有没有副作用的信更贵。
                    _ => AdapterError::Fatal { detail },
                });
            }
        }
        let detail = if text.trim().is_empty() {
            "tools/call 回了 isError 但没给 text".to_string()
        } else {
            text.to_string()
        };
        return Err(AdapterError::Fatal { detail });
    }

    if text.is_empty() {
        return Err(malformed(
            "tools/call 成功但 content[0].text 是空的（契约：一段 JSON）",
        ));
    }
    serde_json::from_str::<Value>(text)
        .map_err(|e| malformed(&format!("content[0].text 不是 JSON：{e}")))
}

/// [`McpAdapter::probe`] 那个位置用：只要「成功的 payload」，失败给一句 `why`。
fn decode_ok_payload(raw: &Value) -> Result<Value, String> {
    decode_result(raw).map_err(|e| e.to_string())
}

fn parse_inbound_item(v: &Value) -> Result<InboundItem, String> {
    let obj = v.as_object().ok_or("item 不是对象")?;

    let external_id = obj
        .get("external_id")
        .and_then(Value::as_str)
        .ok_or("item 缺 external_id")?
        .to_string();
    if external_id.trim().is_empty() {
        return Err("item 的 external_id 是空的（幂等键不能为空）".to_string());
    }

    let from_raw = obj
        .get("from")
        .and_then(Value::as_str)
        .ok_or("item 缺 from")?;
    let from = Address::parse(from_raw)
        .map_err(|e| format!("item.from {from_raw:?} 不是合法地址：{e}"))?;
    if from.channel().is_legion() {
        // 契约义务：`@legion.local` 只有一条合法来源（进程内 post）—— 外面的 server 造出来的一定是编的。
        return Err(format!(
            "item.from {from_raw:?} 是 @legion.local —— 外部 adapter 不许产出 legion 地址"
        ));
    }

    // 这三个是「没有就写空串」的字段，但**必须出现**（缺字段 = 不合法 Item）。
    let require_str = |key: &str| -> Result<String, String> {
        obj.get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("item 缺 {key}"))
    };
    let subject = require_str("subject")?;
    let text = require_str("text")?;
    let timestamp = require_str("timestamp")?;

    let from_name = obj
        .get("from_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let reply_to = obj
        .get("reply_to")
        .and_then(Value::as_str)
        .map(str::to_string);

    // 判据（#1336 §五.8 的同一条）：`attachments` 必须出现。缺了就是「静默当没附件」。
    let atts_v = obj
        .get("attachments")
        .ok_or("item 缺 attachments 字段（没有附件也要写 []）")?;
    let attachments = parse_attachments(atts_v)?;

    let raw = obj.get("raw").cloned().unwrap_or(Value::Null);

    Ok(InboundItem {
        external_id,
        from,
        from_name,
        subject,
        text,
        timestamp,
        reply_to,
        attachments,
        raw,
    })
}

fn parse_attachments(v: &Value) -> Result<Vec<InboundAttachment>, String> {
    let arr = v.as_array().ok_or("attachments 不是数组")?;
    let mut out = Vec::with_capacity(arr.len());
    for a in arr {
        let external_ref = a
            .get("external_ref")
            .and_then(Value::as_str)
            .ok_or("attachment 缺 external_ref")?
            .to_string();
        let bytes_v = a.get("bytes").ok_or("attachment 缺 bytes")?;
        let kind = bytes_v
            .get("kind")
            .and_then(Value::as_str)
            .ok_or("attachment.bytes 缺 kind")?;
        let bytes = match kind {
            "base64" => {
                let data = bytes_v
                    .get("data")
                    .and_then(Value::as_str)
                    .ok_or("attachment.bytes(kind=base64) 缺 data")?;
                let raw = base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .map_err(|e| format!("attachment.bytes 的 base64 解不开：{e}"))?;
                AttachmentBytes::Bytes(raw)
            }
            "unavailable" => {
                let reason = bytes_v
                    .get("reason")
                    .and_then(Value::as_str)
                    .ok_or("attachment.bytes(kind=unavailable) 缺 reason")?
                    .to_string();
                let mut upstream = std::collections::BTreeMap::new();
                if let Some(m) = bytes_v.get("upstream").and_then(Value::as_object) {
                    for (k, val) in m {
                        if let Some(s) = val.as_str() {
                            upstream.insert(k.clone(), s.to_string());
                        }
                    }
                }
                AttachmentBytes::Unavailable { reason, upstream }
            }
            other => return Err(format!("attachment.bytes.kind {other:?} 不认识")),
        };
        let opt_str = |key: &str| -> Option<String> {
            a.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        out.push(InboundAttachment {
            external_ref,
            bytes,
            filename: opt_str("filename"),
            mime: opt_str("mime"),
            transcript: opt_str("transcript"),
        });
    }
    Ok(out)
}

fn outbound_attachments_to_json(atts: &[OutboundAttachment]) -> Value {
    Value::Array(
        atts.iter()
            .map(|a| {
                json!({
                    "name": a.filename.clone().unwrap_or_default(),
                    "path": a.path,
                    "mime": a.mime,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_name_accepts_lowercase_starts() {
        assert!(validate_channel_name("telegram").is_ok());
        assert!(validate_channel_name("qq_bot").is_ok());
        assert!(validate_channel_name("ab").is_ok());
    }

    #[test]
    fn channel_name_rejects_shapes_and_reserved() {
        for bad in [
            "",
            "a",
            "Telegram",
            "1abc",
            "ab-c",
            "a b",
            "legion",
            "email",
            "weixin",
            "abcdefghijklmnopqrstuvwxyz012345", // 32 chars
        ] {
            assert!(validate_channel_name(bad).is_err(), "{bad:?} 应该被拒");
        }
    }
}
