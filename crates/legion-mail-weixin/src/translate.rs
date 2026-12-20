//! 上游形状 → 邮局语言。
//!
//! 这一层是 adapter 存在的全部理由：`WireMessage` 是「iLink 说了什么」，
//! `InboundItem` 是「这封信是什么」。中间这几步翻译**只有本通道知道怎么做**，
//! 换个通道全不一样 —— 所以它在 adapter 里，不在邮局里。
//!
//! 实测依据（2026-11-28，真 token，一条真消息）：
//!
//! ```text
//! { "seq": 1, "message_id": <i64>, "from_user_id": "...", "to_user_id": "...",
//!   "client_id": "mmassistant_bypmsg_inbox_...", "create_time_ms": <i64>,
//!   "context_token": "...", "item_list": [ { "type": 1,
//!      "text_item": { "text": "我又发了一条了，小月收到吗" } } ] }
//! ```
//!
//! ⚠️ 文本在 **`item_list[].text_item.text`**，不在消息对象上。我第一版探针
//! 读的是 `msg.text_item`，打出 `<no-text>` —— 那是读法错，不是接口没有文本。

use std::collections::BTreeMap;

use legion_mail::adapter::{AttachmentBytes, InboundAttachment, InboundItem};
use legion_mail::Address;
use serde_json::{json, Value};
use wechat_ilink::types::{CDNMedia, MessageItemType, WireMessage};
use wechat_ilink::WechatIlinkError;

/// 本通道「老格式」的地址后缀。跟 `legion_mail::Channel::WEIXIN` 是同一个名字
/// （`WEIXIN + ".local"`），下面有一条测试盯着它俩不漂。
///
/// ⚠️ **新收到的消息不走它** —— 见 [`UPSTREAM_DOMAIN`]。
/// 留着是因为历史库里已经有 `@weixin.local` 的行，出站还得认。
pub const WEIXIN_DOMAIN: &str = "weixin.local";

/// 上游**自己的**地址域名。
///
/// iLink 的 `from_user_id` 实测长这样（2026-11-29 真机）：
///
/// ```text
/// o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat
/// ```
///
/// ⇒ 它**已经是一条完整地址**，local part 是 openid、域是 `im.wechat`。
///
/// ## 为什么不拼成 `<id>@weixin.local`（旧做法）
///
/// 旧做法 `format!("{from_user_id}@{WEIXIN_DOMAIN}")` 在真机上直接炸：
/// 拼出来是 `…@im.wechat@weixin.local`，`Address::parse` 报「多个 `@`」，
/// **整条消息被跳过**（2026-11-29 14:49:56 实测，用户发的那句就这么丢的）。
///
/// 而且就算能拼，把上游的 id 塞进我们的命名空间也是错的：
/// `.local` 是 mDNS 保留域、是**本地通道专用**的标记，上游的 openid 不是本地人。
///
/// ⚠️ 它**不是** `*.local` ⇒ 解析后落 `Scope::Public`。
///    这不是 bug：这个地址本来就要发到外面去。可达性由出站白名单的
///    「域名 → 通道」路由管（`legion_mail::outbound::register_domain_route`），
///    不靠「它叫什么后缀」猜。
pub const UPSTREAM_DOMAIN: &str = "im.wechat";

/// 入站附件的大小上限（#1336 §六⑨）—— 跟出站共用同一条**我方线**。
///
/// ⚠️ 这个数是我们自己定的可预测上限，**不是上游的线**（上游其实允许多少还不知道，
/// 见 #1336 §七.3）。撞上它 ⇒ `Unavailable { reason: "too_large(26214400)" }`，
/// 不是整条丢 —— 「超限拒绝了」和「没有附件」不能长得一样（§五.4）。
pub const INBOUND_MAX_BYTES: i64 = 25 * 1024 * 1024; // 26214400

/// 下载一条媒体用的注入点 —— 由 `poll` 传进来（真货是 `CdnClient::download`）。
pub type MediaFetch<'a> =
    &'a mut dyn FnMut(&CDNMedia, Option<&str>) -> Result<Vec<u8>, WechatIlinkError>;

/// 翻译一条上游消息。`None` = 这条不该变成一封信（不是故障）。
///
/// 两种 `None`，各自留了 `warn!`（静默跳过是这里最危险的形态）：
/// - 没发信人 ⇒ 拼不出地址
/// - 没有可用幂等键 ⇒ 落库会变成两条
///
/// ⚠️ **没有可用文本不再是 `None`**（#1336 阶段 B · #1651）。没有文本、也没有
/// 可取的附件（`unknown` / 空 `item_list`）⇒ 落一封**说明信**（[`unsupported_notice`]）：
/// 只说「这是什么类型的 item」，**不编内容**。
///
/// ⚠️ 这个函数**不带下载器** —— 附件一律 `Unavailable`（只有老测试 / 没接 CDN 的
/// 调用方走它）。真路径是 [`inbound_with`]。
pub fn inbound(m: &WireMessage) -> Option<InboundItem> {
    inbound_with(m, &mut |_, _| {
        Err(WechatIlinkError::Media("no media fetcher".to_string()))
    })
    .ok()
    .flatten()
}

/// 带下载器的翻译（#1336 阶段 D）。
///
/// `Err(String)` = **可重试**的下载失败（网络 / 5xx / 限流）—— 整批重拉，
/// 不把它写成 `Unavailable` 把一次网络抖动钉成「永久没拿到」。
/// `Ok(None)` = 这条不该变成信（没幂等键 / 没发信人）。
///
/// 附件（`image` / `voice` / `file` / `video`）逐条换成 [`InboundAttachment`]：
/// - 拿到字节 ⇒ `Bytes`
/// - 拿不到（没引用 / 解密失败 / 404 / 超 25 MiB）⇒ `Unavailable { reason, upstream }`
/// - 上游给的引用**原样**放进 `upstream`（可重放，§六⑩）
pub fn inbound_with(m: &WireMessage, fetch: MediaFetch<'_>) -> Result<Option<InboundItem>, String> {
    let Some(external_id) = external_id_of(m) else {
        return Ok(None);
    };
    let Some(from) = address_of(m) else {
        return Ok(None);
    };

    let mut attachments: Vec<InboundAttachment> = Vec::new();
    // 非文本、又不是可下载的四种 item（即 `MessageItemType::None`）⇒ 仍走说明信。
    let mut unsupported: Vec<MessageItemType> = Vec::new();

    for item in &m.item_list {
        match item.item_type {
            MessageItemType::Text => {}
            MessageItemType::Image => {
                let img = item.image_item.as_ref();
                attachments.push(fetch_one(
                    fetch,
                    img.and_then(|i| i.media.as_ref()),
                    img.and_then(|i| i.aeskey.as_deref()),
                    img.and_then(|i| i.mid_size),
                    None,
                    None,
                    None,
                )?);
            }
            MessageItemType::Voice => {
                let v = item.voice_item.as_ref();
                // #1660：`VoiceItem.text` 是上游**白给**的转写 —— 收进 `transcript`，
                // 只搬不转写（不解 SILK、不跑 ASR，§六⑩）。
                // 空 / 纯空白 ≡ 没给（正文要跟改前逐字一致）。
                let transcript = v
                    .and_then(|v| v.text.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                attachments.push(fetch_one(
                    fetch,
                    v.and_then(|v| v.media.as_ref()),
                    None,
                    None,
                    None,
                    None,
                    transcript,
                )?);
            }
            MessageItemType::File => {
                let f = item.file_item.as_ref();
                attachments.push(fetch_one(
                    fetch,
                    f.and_then(|f| f.media.as_ref()),
                    None,
                    f.and_then(|f| f.len.as_deref())
                        .and_then(|s| s.parse::<i64>().ok()),
                    f.and_then(|f| f.file_name.clone()),
                    None,
                    None,
                )?);
            }
            MessageItemType::Video => {
                let v = item.video_item.as_ref();
                attachments.push(fetch_one(
                    fetch,
                    v.and_then(|v| v.media.as_ref()),
                    None,
                    v.and_then(|v| v.video_size),
                    None,
                    None,
                    None,
                )?);
            }
            MessageItemType::None => unsupported.push(item.item_type),
        }
    }

    // 正文怎么拼：
    // - 有文本 ⇒ 原样（同一条里夹着 `unknown` 时补一行说明）
    // - 没文本、有附件 ⇒ **留空**：邮局落盘之后会补 `[附件] <路径>` 行（§六⑤）
    // - 没文本、也没附件 ⇒ 阶段 B 的说明信
    let text = match text_of(m) {
        Some(t) => match extra_unsupported_note(&unsupported) {
            Some(note) => format!("{t}{note}"),
            None => t,
        },
        None if !attachments.is_empty() => String::new(),
        None => unsupported_notice(m),
    };

    Ok(Some(InboundItem {
        external_id,
        from,
        from_name: None,
        subject: String::new(),
        text,
        timestamp: rfc3339_from_ms(m.create_time_ms),
        reply_to: reply_target_of(m),
        attachments,
        raw: redacted_raw(m),
    }))
}

/// 上游给的可重放引用**原样**装成键值对（adapter 原样搬、不解释，§六⑩）。
fn upstream_of(media: &CDNMedia) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    if let Some(v) = &media.encrypt_query_param {
        m.insert("encrypt_query_param".to_string(), v.clone());
    }
    if let Some(v) = &media.aes_key {
        m.insert("aes_key".to_string(), v.clone());
    }
    if let Some(v) = &media.full_url {
        m.insert("full_url".to_string(), v.clone());
    }
    if let Some(v) = &media.encrypt_type {
        m.insert("encrypt_type".to_string(), v.to_string());
    }
    m
}

/// 下载失败是不是「再试一次可能就好了」。
///
/// 只有可重试的那一类才把整批推回 `Err`（游标不动、下一轮重拉）；
/// 其余一律 `Unavailable` —— 别让一个永久坏掉的引用把整条通道卡死。
///
/// ⚠️ `Media` 里的 HTTP 状态码只能从字符串里认（SDK 没把 status 结构化成字段）。
/// 这是**没有办法的将就**：认错方向的代价是「多试一轮」或「一次就判死」，
/// 两种都看得见（`Unavailable` 有 reason）。SDK 哪天把它结构化了就换掉。
fn is_retryable_download(e: &WechatIlinkError) -> bool {
    match e {
        WechatIlinkError::Transport(_) | WechatIlinkError::Io(_) => true,
        WechatIlinkError::RateLimited { .. } => true,
        WechatIlinkError::Media(msg) => msg.contains("HTTP 5") || msg.contains("HTTP 429"),
        WechatIlinkError::Api { http_status, .. } => *http_status >= 500,
        _ => false,
    }
}

/// 一条 item 的字节 → [`InboundAttachment`]（`Err` = 可重试，整批重拉）。
fn fetch_one(
    fetch: MediaFetch<'_>,
    media: Option<&CDNMedia>,
    aes_key_override: Option<&str>,
    size_hint: Option<i64>,
    filename: Option<String>,
    mime: Option<String>,
    transcript: Option<String>,
) -> Result<InboundAttachment, String> {
    let Some(media) = media else {
        // 上游给了这个 item 类型、却没给 media 引用 —— 想取也取不了。
        // 这不是「没有附件」：一条 `Unavailable` 照样落库（§五.4）。
        return Ok(InboundAttachment {
            external_ref: String::new(),
            bytes: AttachmentBytes::Unavailable {
                reason: "no_media".to_string(),
                upstream: BTreeMap::new(),
            },
            filename,
            mime,
            transcript,
        });
    };
    let upstream = upstream_of(media);
    let external_ref = media
        .encrypt_query_param
        .clone()
        .or_else(|| media.full_url.clone())
        .unwrap_or_default();

    // 上游自己说了大小、而且超了我们的线 ⇒ **根本不去下**（省一战流量）。
    if let Some(h) = size_hint {
        if h > INBOUND_MAX_BYTES {
            return Ok(InboundAttachment {
                external_ref,
                bytes: AttachmentBytes::Unavailable {
                    reason: format!("too_large({INBOUND_MAX_BYTES})"),
                    upstream,
                },
                filename,
                mime,
                transcript,
            });
        }
    }

    match fetch(media, aes_key_override) {
        Ok(bytes) => {
            if bytes.len() as i64 > INBOUND_MAX_BYTES {
                return Ok(InboundAttachment {
                    external_ref,
                    bytes: AttachmentBytes::Unavailable {
                        reason: format!("too_large({INBOUND_MAX_BYTES})"),
                        upstream,
                    },
                    filename,
                    mime,
                    transcript,
                });
            }
            Ok(InboundAttachment {
                external_ref,
                bytes: AttachmentBytes::Bytes(bytes),
                filename,
                mime,
                transcript,
            })
        }
        Err(e) if is_retryable_download(&e) => Err(format!(
            "附件下载失败（可重试，external_ref={external_ref}）：{e}"
        )),
        Err(e) => Ok(InboundAttachment {
            external_ref,
            bytes: AttachmentBytes::Unavailable {
                reason: format!("download_failed: {e}"),
                upstream,
            },
            filename,
            mime,
            transcript,
        }),
    }
}

/// 幂等键。**这是整条通道唯一防重复的支点**，所以优先级写死在这里：
///
/// `message_id`（服务端给，稳定）> `client_id`（发送端生成，稳定）> `seq`
/// （**批内序号，重投会变** —— 用它只能保证「不会更糟」，不能保证不重）。
///
/// ⚠️ 实测的 `client_id` 形如 `mmassistant_bypmsg_inbox_<hex>_118_1795848869`，
///    里面带发送端时间；`message_id` 是纯数字 i64。
fn external_id_of(m: &WireMessage) -> Option<String> {
    if let Some(id) = m.message_id {
        return Some(id.to_string());
    }
    if !m.client_id.is_empty() {
        return Some(m.client_id.clone());
    }
    if let Some(seq) = m.seq {
        tracing::warn!(
            target: "legion_mail_weixin::translate",
            seq,
            "消息既没有 message_id 也没有 client_id —— 退化成用批内序号 seq 当幂等键。\
             重投时这条可能落成第二封信。"
        );
        return Some(format!("seq:{seq}"));
    }
    tracing::warn!(
        target: "legion_mail_weixin::translate",
        "消息没有任何可用幂等键（message_id / client_id / seq 全空）—— 跳过，\
         否则重投时会落成两封信"
    );
    None
}

/// `from_user_id` → 一条合法地址。
///
/// ## 判据：**含 `@` 就是完整地址，原样用**
///
/// 上游给的是 `<openid>@im.wechat`（完整地址）。**不猜、不拼后缀、不编码** ——
/// 它是什么就用什么。裸 id（历史形态 / 别的上游实现）才补 `@weixin.local`。
///
/// ⚠️ 走 `Address::parse`（**跟生产同一条解析路径**），不是自己拼个 struct：
///    地址里装的东西必须已经过校验，否则邮局每一处用到它的地方都要重新怀疑。
fn address_of(m: &WireMessage) -> Option<Address> {
    if m.from_user_id.is_empty() {
        tracing::warn!(
            target: "legion_mail_weixin::translate",
            seq = m.seq,
            "消息没有 from_user_id —— 拼不出合法地址，跳过"
        );
        return None;
    }
    // 含 `@` ⇒ 上游已经给了完整地址。再拼一次后缀就会得到「多个 @」而整条丢掉。
    let raw = if m.from_user_id.contains('@') {
        m.from_user_id.clone()
    } else {
        format!("{}@{}", m.from_user_id, WEIXIN_DOMAIN)
    };
    match Address::parse(&raw) {
        Ok(a) => Some(a),
        Err(e) => {
            // 上游给的 id 里带了 `@`、空白或控制字符 —— 我们不许猜它到底是谁
            tracing::warn!(
                target: "legion_mail_weixin::translate",
                raw = %raw,
                error = %e,
                "from_user_id 拼不出合法地址 —— 跳过（不猜身份）"
            );
            None
        }
    }
}

/// 上游 `from_user_id` → 邮局里那条地址的 [`Address::key`] 形态（local part 小写）。
///
/// 入站记原始形态、出站还原，两边都用这个当键 —— **一处来源**。
/// 两边各写一份的话，只会在「裸 id 补不补后缀」这种细节上分叉，
/// 而分叉的表现是「发到了一个不存在的号」，不是报错。
pub(crate) fn canonical_key_of(user_id: &str) -> String {
    let full = if user_id.contains('@') {
        user_id.to_string()
    } else {
        format!("{}@{}", user_id, WEIXIN_DOMAIN)
    };
    full.to_ascii_lowercase()
}

/// 取文本：`item_list` 里第一个 `type == Text` 且 `text` 非空的。
///
/// 拿不到 ⇒ `None`。**调用方不许因此整条丢** —— 会落到 [`unsupported_notice`] 上。
fn text_of(m: &WireMessage) -> Option<String> {
    for item in &m.item_list {
        if item.item_type == MessageItemType::Text {
            if let Some(t) = item.text_item.as_ref().and_then(|t| t.text.as_ref()) {
                if !t.trim().is_empty() {
                    return Some(t.clone());
                }
            }
        }
    }
    None
}

/// item 类型名 —— 说明信只报**类型**，不带上游内容（文件名 / 尺寸 / 语音转写都不带）。
fn kind_name(t: MessageItemType) -> &'static str {
    match t {
        MessageItemType::Text => "text(空)",
        MessageItemType::Image => "image",
        MessageItemType::Voice => "voice",
        MessageItemType::File => "file",
        MessageItemType::Video => "video",
        MessageItemType::None => "unknown",
    }
}

/// 按类型计数 → `image ×1、file ×2`（`BTreeMap` ⇒ 顺序稳定，落库字面量可断言）。
fn kinds_summary(kinds: impl Iterator<Item = MessageItemType>) -> Option<String> {
    let mut counts: std::collections::BTreeMap<&'static str, usize> =
        std::collections::BTreeMap::new();
    for t in kinds {
        *counts.entry(kind_name(t)).or_default() += 1;
    }
    if counts.is_empty() {
        return None;
    }
    Some(
        counts
            .iter()
            .map(|(k, n)| format!("{k} ×{n}"))
            .collect::<Vec<_>>()
            .join("、"),
    )
}

/// 说明信正文 —— 整条消息没有可用文本时用它顶上。
///
/// #1336 §五.5：**不许编内容**（不许说「这是一张风景照」）。
/// 只准说「对方发来一条本通道还不支持的 `image` 消息」；原文照旧进 `raw` → `headers`。
fn unsupported_notice(m: &WireMessage) -> String {
    match kinds_summary(m.item_list.iter().map(|it| it.item_type)) {
        Some(summary) => {
            format!("[说明信] 对方发来一条本通道还不支持的消息：{summary} —— 内容未读取。")
        }
        None => {
            "[说明信] 对方发来一条消息，但这封里没有内容项（item_list 为空）—— 没有可读的内容。"
                .to_string()
        }
    }
}

/// 有正文、但同一条里还夹着非文本 item ⇒ 正文原样保留 + 末尾补一行说明。
///
/// 不补的话「文本 + 图片」这种消息里的图片仍然静默消失 —— 跟整条丢是同一个病。
fn extra_unsupported_note(unsupported: &[MessageItemType]) -> Option<String> {
    let summary = kinds_summary(unsupported.iter().copied())?;
    Some(format!(
        "\n\n[说明信] 同一封里另有本通道还不支持的 item：{summary} —— 内容未读取。"
    ))
}

/// 「在回哪一条」。取第一个带 `message_id` 的 `ref_msg`。
fn reply_target_of(m: &WireMessage) -> Option<String> {
    m.item_list.iter().find_map(|item| {
        item.ref_msg
            .as_ref()
            .and_then(|r| r.message_id.map(|id| id.to_string()))
    })
}

/// 落 `mail_message.headers` 的那份原样 JSON。
///
/// ⚠️ **必须剥 `context_token`。** 它是逐条消息的回复凭据（官方文档里
///    「出站必须回传」的那个字段）—— 跟游标里嵌 bot token 是同一类问题：
///    这列会进 SQLite，凭据不该跟着进去。排障要的是「上游说了什么形状」，
///    不是那串凭据本身。
fn redacted_raw(m: &WireMessage) -> Value {
    let mut v = match serde_json::to_value(m) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(
                target: "legion_mail_weixin::translate",
                error = %e,
                "WireMessage 序列化失败 —— raw 退化成空对象（不影响落库）"
            );
            return json!({});
        }
    };
    if let Value::Object(map) = &mut v {
        if map.contains_key("context_token") {
            map.insert("context_token".to_string(), json!("<redacted>"));
        }
    }
    v
}

/// 毫秒 epoch → RFC3339（UTC，带毫秒）。
///
/// 不引 chrono：只要这一个函数，而 chrono 会为一行格式化拖进整个时区库。
/// 算法是 Howard Hinnant 的 `civil_from_days`（公历，无闰秒 —— 跟
/// `mail_message.created_at` 那边的取舍一致）。
///
/// `create_time_ms <= 0` ⇒ 空串（契约里空串的意思是「上游没给」）。
fn rfc3339_from_ms(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, mo, d) = civil_from_days(days);
    let (h, mi, s) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{millis:03}Z")
}

/// 1970-01-01 起的天数 → (年, 月, 日)。Howard Hinnant, `civil_from_days`。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wechat_ilink::types::{
        CDNMedia, FileItem, ImageItem, TextItem, VoiceItem, WireMessageItem,
    };

    fn msg_with(message_id: Option<i64>, from: &str, text: Option<&str>) -> WireMessage {
        WireMessage {
            seq: Some(1),
            message_id,
            from_user_id: from.to_string(),
            to_user_id: "bot".to_string(),
            client_id: "mmassistant_bypmsg_inbox_deadbeef_118_1795848869".to_string(),
            create_time_ms: 1_795_848_869_000,
            update_time_ms: None,
            delete_time_ms: None,
            session_id: None,
            group_id: None,
            message_type: Default::default(),
            message_state: Default::default(),
            context_token: "CTX-TOKEN-MUST-NOT-LEAK".to_string(),
            item_list: text
                .map(|t| {
                    vec![wechat_ilink::types::WireMessageItem {
                        item_type: MessageItemType::Text,
                        create_time_ms: None,
                        update_time_ms: None,
                        is_completed: None,
                        msg_id: Some("item-1".to_string()),
                        text_item: Some(TextItem {
                            text: Some(t.to_string()),
                        }),
                        image_item: None,
                        voice_item: None,
                        file_item: None,
                        video_item: None,
                        ref_msg: None,
                    }]
                })
                .unwrap_or_default(),
        }
    }

    fn msg_with_items(from: &str, items: Vec<WireMessageItem>) -> WireMessage {
        let mut m = msg_with(Some(42), from, None);
        m.item_list = items;
        m
    }

    /// 一个只有类型、没有载荷的 item（真机上 type 先到、payload 可以空）。
    fn item_of(item_type: MessageItemType) -> WireMessageItem {
        WireMessageItem {
            item_type,
            create_time_ms: None,
            update_time_ms: None,
            is_completed: None,
            msg_id: Some("item-x".to_string()),
            text_item: None,
            image_item: None,
            voice_item: None,
            file_item: None,
            video_item: None,
            ref_msg: None,
        }
    }

    #[test]
    fn text_is_read_from_item_list() {
        // 这条守的是我自己踩过的坑：第一版读 `msg.text_item`，永远拿不到。
        let m = msg_with(Some(42), "wxid_abc", Some("我又发了一条了，小月收到吗"));
        let it = inbound(&m).expect("应该能翻译出来");
        assert_eq!(it.text, "我又发了一条了，小月收到吗");
    }

    #[test]
    fn address_lands_in_weixin_domain() {
        let m = msg_with(Some(42), "wxid_abc", Some("hi"));
        let it = inbound(&m).expect("应该能翻译出来");
        assert_eq!(it.from.to_string(), "wxid_abc@weixin.local");
        // ⚠️ 判据是精确等于 weixin.local，**不是** is_local()：
        //    is_local() 认整个 *.local，写错了会让 poll_into 的冒名闸门
        //    把每一条正常来信都当冒名（见 adapter/state.rs ③.5 的注释）
        assert_eq!(it.from.domain(), WEIXIN_DOMAIN);
        assert_ne!(
            it.from.domain(),
            legion_mail::Channel::LEGION_DOMAIN,
            "绝不能落进 legion.local —— 那是冒名"
        );
    }

    #[test]
    fn real_upstream_id_with_at_sign_is_used_as_is() {
        // 2026-11-29 14:49:56 真机：iLink 给的 `from_user_id` 已经是一条完整地址
        // `o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat`。
        //
        // 旧代码无条件拼 `@weixin.local` ⇒ `…@im.wechat@weixin.local` ⇒
        // `Address::parse` 报「多个 @」⇒ **整条消息被丢掉**（日志里确实有 warn，
        // 但信就是没了，用户那边一句都没收到）。
        let m = msg_with(
            Some(42),
            "o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat",
            Some("小月在吗"),
        );
        let it = inbound(&m).expect("真机形态必须能翻译出来");
        assert_eq!(
            it.from.to_string(),
            "o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat",
            "上游给什么就是什么 —— 不拼后缀、不编码、不改大小写"
        );
        assert_eq!(it.from.domain(), UPSTREAM_DOMAIN);
        assert_eq!(it.from.local_part(), "o9cq80yv5ZBbqGSbubDsA0Th88QE");
    }

    #[test]
    fn bare_id_still_gets_the_legacy_suffix() {
        // 裸 id（历史形态 / 别的上游实现）不能因为上面那一改而挂掉。
        let m = msg_with(Some(42), "wxid_abc", Some("hi"));
        assert_eq!(
            inbound(&m).unwrap().from.to_string(),
            "wxid_abc@weixin.local"
        );
    }

    #[test]
    fn external_id_prefers_message_id() {
        let m = msg_with(Some(7_532_336_678_267_677_576), "wxid", Some("hi"));
        assert_eq!(
            inbound(&m).unwrap().external_id,
            "7532336678267677576",
            "有 message_id 就必须用它，不许用 client_id / seq"
        );
    }

    #[test]
    fn external_id_falls_back_to_client_id() {
        let m = msg_with(None, "wxid", Some("hi"));
        assert_eq!(
            inbound(&m).unwrap().external_id,
            "mmassistant_bypmsg_inbox_deadbeef_118_1795848869"
        );
    }

    #[test]
    fn context_token_never_reaches_raw() {
        // context_token 会随 raw 落进 mail_message.headers（SQLite）。
        // 这跟「游标里嵌 bot token」是同一类问题。
        let m = msg_with(Some(42), "wxid", Some("hi"));
        let it = inbound(&m).unwrap();
        let raw = it.raw.to_string();
        assert!(
            !raw.contains("CTX-TOKEN-MUST-NOT-LEAK"),
            "context_token 泄露进了 raw：{raw}"
        );
        assert!(raw.contains("<redacted>"), "应该留下「这里剥过东西」的痕迹");
    }

    #[test]
    fn image_item_becomes_an_attachment_not_a_notice() {
        // #1336 阶段 D：image 是可收的附件类型 —— 不再落「说明信」。
        // 这条没给 media 引用 ⇒ Unavailable { reason: "no_media" }（不是「没附件」）。
        let m = msg_with_items("wxid", vec![item_of(MessageItemType::Image)]);
        let it = inbound(&m).expect("非文本不再整条丢 —— 要变成附件");
        assert_eq!(it.attachments.len(), 1);
        match &it.attachments[0].bytes {
            AttachmentBytes::Unavailable { reason, .. } => assert_eq!(reason, "no_media"),
            other => panic!("没给 media 引用只能是 Unavailable：{other:?}"),
        }
        assert_eq!(it.text, "", "有附件时正文留空 —— 邮局落盘后补 [附件] 行");
        // 原文（item 类型）必须原样进 raw → headers
        assert_eq!(it.raw["item_list"][0]["type"], json!(2));
    }

    #[test]
    fn every_attachment_kind_yields_one_attachment() {
        // 穷举可下载的四种 item：每种都要变成一条 attachment（不能回到「丢」）。
        for t in [
            MessageItemType::Image,
            MessageItemType::Voice,
            MessageItemType::File,
            MessageItemType::Video,
        ] {
            let m = msg_with_items("wxid", vec![item_of(t)]);
            let it = inbound(&m).expect("每种都要有附件");
            assert_eq!(it.attachments.len(), 1, "{t:?}");
        }
    }

    #[test]
    fn unknown_item_still_lands_as_a_notice() {
        // 既不是文本、也不是可下载的四种 ⇒ 阶段 B 的说明信（没东西可收）。
        let m = msg_with_items("wxid", vec![item_of(MessageItemType::None)]);
        let it = inbound(&m).expect("unknown 也不许静默丢");
        assert!(it.text.contains("unknown"), "{}", it.text);
        assert!(it.attachments.is_empty());
    }

    #[test]
    fn blank_text_message_becomes_a_notice() {
        let m = msg_with(Some(42), "wxid", Some("   "));
        let it = inbound(&m).expect("空文本也不许整条丢");
        assert!(
            it.text.contains("text(空) ×1"),
            "空文本要说清是 text 空：{}",
            it.text
        );
        assert!(it.attachments.is_empty());
    }

    #[test]
    fn empty_item_list_becomes_a_notice() {
        let m = msg_with(Some(42), "wxid", None); // item_list 为空
        let it = inbound(&m).expect("item_list 为空也不许静默丢");
        assert!(
            it.text.contains("item_list 为空"),
            "要分开说「没有内容项」：{}",
            it.text
        );
    }

    #[test]
    fn file_item_keeps_its_filename_as_metadata_but_not_as_body() {
        // 文件名是上游给的元数据 —— 挂在 attachment 上（不改名、不进正文）。
        let mut it = item_of(MessageItemType::File);
        it.file_item = Some(FileItem {
            media: None,
            file_name: Some("合同.pdf".to_string()),
            md5: Some("deadbeef".to_string()),
            len: Some("12345".to_string()),
        });
        let m = msg_with_items("wxid", vec![it]);
        let got = inbound(&m).unwrap();
        assert_eq!(got.attachments.len(), 1);
        assert_eq!(
            got.attachments[0].filename.as_deref(),
            Some("合同.pdf"),
            "上游给的文件名照搬（不改名）"
        );
        assert!(
            got.attachments[0].mime.is_none(),
            "上游没给 mime ⇒ None（不猜）"
        );
        assert_eq!(got.text, "", "正文留空：文件名/大小不写进正文");
        // 但原文没丢 —— 文件名仍在 raw（→ headers）里
        assert!(
            got.raw.to_string().contains("合同.pdf"),
            "原文应原样进 raw：{}",
            got.raw
        );
    }

    #[test]
    fn voice_upstream_text_lands_in_transcript_not_in_body() {
        // #1660：上游白给的转写收进 `transcript`；正文由邮局那一层拼（带 `[语音转写·上游]` 标注）。
        let mut it = item_of(MessageItemType::Voice);
        it.voice_item = Some(VoiceItem {
            media: None,
            encode_type: None,
            bits_per_sample: None,
            sample_rate: None,
            text: Some("我发了一条语音给你，你好吗，李维斯".to_string()),
            playtime: Some(7817),
        });
        let m = msg_with_items("wxid", vec![it]);
        let got = inbound(&m).unwrap();
        assert_eq!(got.attachments.len(), 1);
        assert_eq!(
            got.attachments[0].transcript.as_deref(),
            Some("我发了一条语音给你，你好吗，李维斯"),
            "上游给的转写要原样搬进 transcript"
        );
        assert_eq!(
            got.text, "",
            "转写不许裸拼进正文 —— 拼在邮局那一层、带来源标注：{}",
            got.text
        );
        // 原文没丢：转写仍在 raw（→ headers）里
        assert!(
            got.raw.to_string().contains("我发了一条语音给你"),
            "原文应原样进 raw：{}",
            got.raw
        );
    }

    #[test]
    fn voice_without_text_or_blank_text_has_no_transcript() {
        // #1660：`None` / 空串 / 纯空白 ≡ 没给 —— 正文与改前逐字一致（只有 `[附件]` 行）。
        for t in [None, Some(""), Some("   \n\t ")] {
            let mut it = item_of(MessageItemType::Voice);
            it.voice_item = Some(VoiceItem {
                media: None,
                encode_type: None,
                bits_per_sample: None,
                sample_rate: None,
                text: t.map(str::to_string),
                playtime: Some(3),
            });
            let m = msg_with_items("wxid", vec![it]);
            let got = inbound(&m).unwrap();
            assert_eq!(got.attachments.len(), 1);
            assert!(
                got.attachments[0].transcript.is_none(),
                "{t:?} 不许拼出 transcript：{:?}",
                got.attachments[0].transcript
            );
            assert_eq!(got.text, "", "{t:?}");
        }
    }

    #[test]
    fn transcript_only_trims_edges_never_rewrites_content() {
        let mut it = item_of(MessageItemType::Voice);
        it.voice_item = Some(VoiceItem {
            media: None,
            encode_type: None,
            bits_per_sample: None,
            sample_rate: None,
            text: Some("  我发了一条语音  ".to_string()),
            playtime: Some(3),
        });
        let m = msg_with_items("wxid", vec![it]);
        let got = inbound(&m).unwrap();
        assert_eq!(
            got.attachments[0].transcript.as_deref(),
            Some("我发了一条语音")
        );
    }

    #[test]
    fn non_voice_items_never_carry_a_transcript() {
        for t in [
            MessageItemType::Image,
            MessageItemType::File,
            MessageItemType::Video,
        ] {
            let m = msg_with_items("wxid", vec![item_of(t)]);
            let got = inbound(&m).unwrap();
            assert_eq!(got.attachments.len(), 1, "{t:?}");
            assert!(
                got.attachments[0].transcript.is_none(),
                "只有语音才有上游转写：{t:?}"
            );
        }
    }

    #[test]
    fn text_with_an_extra_image_keeps_the_text_and_carries_the_attachment() {
        // 混合消息：原文原样保留；图片变成附件（不再是一句「不支持」的说明）。
        let mut m = msg_with(Some(42), "wxid", Some("看这张图"));
        m.item_list.push(item_of(MessageItemType::Image));
        let it = inbound(&m).unwrap();
        assert_eq!(it.text, "看这张图", "原文原样、不补说明：{}", it.text);
        assert_eq!(it.attachments.len(), 1);
    }

    #[test]
    fn multiple_items_yield_multiple_attachments_in_order() {
        let m = msg_with_items(
            "wxid",
            vec![
                item_of(MessageItemType::Video),
                item_of(MessageItemType::Image),
                item_of(MessageItemType::Image),
            ],
        );
        let it = inbound(&m).unwrap();
        assert_eq!(
            it.attachments.len(),
            3,
            "一条 item 一条 attachment，顺序照 item_list"
        );
        assert_eq!(it.text, "");
    }

    // ── 带下载器的翻译（#1336 阶段 D 的主体） ──

    fn image_msg(media: Option<CDNMedia>, mid_size: Option<i64>) -> WireMessage {
        let mut it = item_of(MessageItemType::Image);
        it.image_item = Some(ImageItem {
            media,
            thumb_media: None,
            aeskey: None,
            url: None,
            mid_size,
            thumb_size: None,
            thumb_width: None,
            thumb_height: None,
            hd_size: None,
        });
        msg_with_items("wxid", vec![it])
    }

    fn media() -> CDNMedia {
        CDNMedia {
            encrypt_query_param: Some("q-enc-1".to_string()),
            aes_key: Some("k-b64-1".to_string()),
            encrypt_type: None,
            full_url: None,
        }
    }

    #[test]
    fn downloaded_bytes_are_carried_as_bytes() {
        let m = image_msg(Some(media()), Some(4));
        let payload = vec![0xFFu8, 0xD8, 0xFF, 0xE0];
        let mut got_media: Option<String> = None;
        let got = inbound_with(&m, &mut |md, key| {
            got_media = md.encrypt_query_param.clone();
            assert!(key.is_none(), "没给 aeskey override 就该走 media.aes_key");
            Ok(payload.clone())
        })
        .unwrap()
        .unwrap();
        assert_eq!(got_media.as_deref(), Some("q-enc-1"));
        assert_eq!(got.attachments.len(), 1);
        match &got.attachments[0].bytes {
            AttachmentBytes::Bytes(b) => assert_eq!(b, &payload),
            other => panic!("{other:?}"),
        }
        assert_eq!(got.attachments[0].external_ref, "q-enc-1");
    }

    #[test]
    fn unavailable_carries_reason_and_upstream_refs() {
        // 404 ⇒ 永久拿不到 ⇒ Unavailable（不是 Err、也不是「没附件」）。
        let m = image_msg(Some(media()), Some(4));
        let got = inbound_with(&m, &mut |_, _| {
            Err(WechatIlinkError::Media(
                "CDN download failed: HTTP 404".to_string(),
            ))
        })
        .unwrap()
        .unwrap();
        match &got.attachments[0].bytes {
            AttachmentBytes::Unavailable { reason, upstream } => {
                assert!(reason.contains("404"), "{reason}");
                assert_eq!(
                    upstream.get("encrypt_query_param").map(String::as_str),
                    Some("q-enc-1"),
                    "上游引用原样带上（可重放）：{upstream:?}"
                );
                assert_eq!(upstream.get("aes_key").map(String::as_str), Some("k-b64-1"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn retryable_download_error_bubbles_as_err() {
        // 网络类失败 ⇒ Err(String)，由 poll 变成 `AdapterError::Retryable` 整批重拉。
        let m = image_msg(Some(media()), Some(4));
        let e = inbound_with(&m, &mut |_, _| {
            Err(WechatIlinkError::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out",
            )))
        })
        .unwrap_err();
        assert!(e.contains("附件下载失败"), "{e}");
    }

    #[test]
    fn too_large_hint_never_calls_the_fetcher() {
        let m = image_msg(Some(media()), Some(25 * 1024 * 1024 + 1));
        let got = inbound_with(&m, &mut |_, _| panic!("说了超上限就不该去下"))
            .unwrap()
            .unwrap();
        match &got.attachments[0].bytes {
            AttachmentBytes::Unavailable { reason, .. } => {
                assert_eq!(reason, "too_large(26214400)")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn oversized_payload_after_download_is_too_large() {
        let m = image_msg(Some(media()), None); // 上游没说大小
        let got = inbound_with(&m, &mut |_, _| Ok(vec![0u8; 25 * 1024 * 1024 + 1]))
            .unwrap()
            .unwrap();
        match &got.attachments[0].bytes {
            AttachmentBytes::Unavailable { reason, .. } => {
                assert_eq!(reason, "too_large(26214400)")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn image_aeskey_from_item_is_passed_as_override() {
        // 实测（A 闸门）：image_item.aeskey 是 hex32，media.aes_key 是 base64(hex32)。
        // 这里把 item 上的 aeskey 当 override 传下去（SDK 的 CdnClient 按它解）。
        let mut it = item_of(MessageItemType::Image);
        it.image_item = Some(ImageItem {
            media: Some(media()),
            thumb_media: None,
            aeskey: Some("b196b17bd778e6bab23c0d40e42c2eec".to_string()),
            url: None,
            mid_size: None,
            thumb_size: None,
            thumb_width: None,
            thumb_height: None,
            hd_size: None,
        });
        let m = msg_with_items("wxid", vec![it]);
        let mut seen: Option<String> = None;
        inbound_with(&m, &mut |_, key| {
            seen = key.map(str::to_string);
            Ok(vec![1u8])
        })
        .unwrap()
        .unwrap();
        assert_eq!(seen.as_deref(), Some("b196b17bd778e6bab23c0d40e42c2eec"));
    }

    #[test]
    fn missing_sender_is_skipped() {
        let m = msg_with(Some(42), "", Some("hi"));
        assert!(inbound(&m).is_none(), "拼不出地址就不许猜");
    }

    #[test]
    fn timestamp_is_rfc3339() {
        // 1795848869000 ms = 2026-11-28T06:54:29Z
        // ⚠️ 这个期望值是用系统时间库核过的（`[DateTimeOffset]::FromUnixTimeMilliseconds`），
        //    不是我自己算的 —— 第一版我凭手写写成了 07:14，实跑直接红了。
        assert_eq!(
            rfc3339_from_ms(1_795_848_869_000),
            "2026-11-28T06:54:29.000Z"
        );
        assert_eq!(rfc3339_from_ms(0), "", "上游没给就是空串，不是 1970");
        assert_eq!(rfc3339_from_ms(-1), "");
    }

    #[test]
    fn civil_from_days_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        // 闰日
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }

    #[test]
    fn domain_matches_channel_constant() {
        // Channel::WEIXIN = "weixin"，完整域是 "weixin.local"。
        // 这两处各写一份字面量就会漂 —— 这条测试盯着。
        assert_eq!(
            format!("{}.local", legion_mail::Channel::WEIXIN),
            WEIXIN_DOMAIN
        );
    }

    /// #1660 判据：2026-12-20 真机那条语音（`m_f8cc5a7c…`，external_id 7540331508448498824）
    /// 的 `WireMessage` 原文 —— 从 `mail_message.headers` 抄下来的。
    ///
    /// ⚠️ 两处脱敏（leevirs 复核 #1661 提的）：`context_token` 落库时已被 `redacted_raw`
    /// 打成 `"<redacted>"`；`voice_item.media` 的三处凭据（`aes_key` / `encrypt_query_param` /
    /// `full_url`）换成**等长占位串** —— 那是这条语音的下载密钥/地址。
    /// 判据只用 `text` / `playtime` / `sample_rate` 与结构，与这三处无关。
    #[test]
    fn real_voice_sample_from_1660_yields_upstream_transcript() {
        let raw = r#"{"client_id":"mmassistant_bypmsg_inbox_aea1cddd29f0831e497e440fd77e9c61_178_1797755120","context_token":"<redacted>","create_time_ms":1797755123509,"delete_time_ms":0,"from_user_id":"o9cq80yv5ZBbqGSbubDsA0Th88QE@im.wechat","group_id":"","item_list":[{"create_time_ms":1797755123509,"is_completed":true,"msg_id":"v1:14767838159195886014","type":3,"update_time_ms":1797755123509,"voice_item":{"bits_per_sample":16,"encode_type":4,"media":{"aes_key":"RkVERkVERkVERkVERkVERkVERkVERkVERkVERkVERkVE","encrypt_query_param":"RUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVE","full_url":"https://novac2c.cdn.weixin.qq.com/c2c/download?encrypted_query_param=RUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVERUVE&taskid=deadbeefdeadbeefdeadbeefdeadbeef"},"playtime":7817,"sample_rate":16000,"text":"我发了一条语音给你，你好吗，李维斯"}}],"message_id":7540331508448498824,"message_state":2,"message_type":1,"seq":21,"session_id":"","to_user_id":"8ab62bff4595@im.bot","update_time_ms":1797755124241}"#;
        let m: WireMessage = serde_json::from_str(raw).expect("真样本要能反序列化回 WireMessage");
        let got = inbound(&m).expect("语音要翻成一封信（不是整条丢）");
        assert_eq!(got.attachments.len(), 1);
        assert_eq!(
            got.attachments[0].transcript.as_deref(),
            Some("我发了一条语音给你，你好吗，李维斯"),
            "上游白给的转写要因子落地"
        );
        // 没有下载器 ⇒ 字节那条是 Unavailable（不是「没附件」），转写照样在
        assert!(
            matches!(
                got.attachments[0].bytes,
                AttachmentBytes::Unavailable { .. }
            ),
            "没下载器要落 Unavailable，不是「没附件」"
        );
        assert_eq!(got.text, "", "转写不许裸拼进正文");
    }
}
