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

use legion_mail::adapter::InboundItem;
use legion_mail::Address;
use serde_json::{json, Value};
use wechat_ilink::types::{MessageItemType, WireMessage};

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

/// 翻译一条上游消息。`None` = 这条不该变成一封信（不是故障）。
///
/// 两种 `None`，各自留了 `warn!`（静默跳过是这里最危险的形态）：
/// - 没发信人 ⇒ 拼不出地址
/// - 没有可用幂等键 ⇒ 落库会变成两条
///
/// ⚠️ **没有可用文本不再是 `None`**（#1336 阶段 B · #1651）。
/// 以前 `let text = text_of(m)?;` 对非文本消息返回 `None`，`filter_map` 整条滤掉 ——
/// 用户发了张图，邮局里一行都没有。现在落一封**说明信**（[`unsupported_notice`]）：
/// 只说「这是什么类型的 item」，**不编内容**。
pub fn inbound(m: &WireMessage) -> Option<InboundItem> {
    let external_id = external_id_of(m)?;
    let from = address_of(m)?;
    let text = match text_of(m) {
        Some(t) => match extra_unsupported_note(m) {
            Some(note) => format!("{t}{note}"),
            None => t,
        },
        None => {
            tracing::warn!(
                target: "legion_mail_weixin::translate",
                seq = m.seq,
                items = m.item_list.len(),
                "这条消息里没有可用文本 —— 落一封说明信（阶段 B 止血；内容未读取）"
            );
            unsupported_notice(m)
        }
    };

    Some(InboundItem {
        external_id,
        from,
        // iLink 的 WireMessage 里没有「昵称」字段（实测 JSON 里就没有）。
        // 不是我们没取 —— 是这个协议不提供。留 `None`，将来有字段再填。
        from_name: None,
        // 微信没有 subject 这个概念，契约里也写了「微信没有 ⇒ 空串」
        subject: String::new(),
        text,
        timestamp: rfc3339_from_ms(m.create_time_ms),
        reply_to: reply_target_of(m),
        // ⚠️ 阶段 C（#1336）：契约里已经有 `attachments` 这个位置了 ——
        // 「把字节换出来、落盘」是阶段 D 的活。在那之前这里交不出附件，
        // 所以是空 vec（= 没有附件），而不是编的内容。
        attachments: Vec::new(),
        raw: redacted_raw(m),
    })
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
fn extra_unsupported_note(m: &WireMessage) -> Option<String> {
    let summary = kinds_summary(
        m.item_list
            .iter()
            .filter(|it| it.item_type != MessageItemType::Text)
            .map(|it| it.item_type),
    )?;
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
    use wechat_ilink::types::{FileItem, TextItem, VoiceItem, WireMessageItem};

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
    fn non_text_message_becomes_a_notice_not_silently_dropped() {
        // #1336 阶段 B · #1651：以前非文本 ⇒ `None` ⇒ filter_map 整条滤掉。
        // 现在落一封说明信 —— 只说 item 类型，**不编内容**；原文照旧进 raw。
        let m = msg_with_items("wxid", vec![item_of(MessageItemType::Image)]);
        let it = inbound(&m).expect("非文本不再整条丢 —— 要落成说明信");
        assert_eq!(
            it.text,
            "[说明信] 对方发来一条本通道还不支持的消息：image ×1 —— 内容未读取。"
        );
        // 原文（item 类型）必须原样进 raw → headers
        assert_eq!(it.raw["item_list"][0]["type"], json!(2));
    }

    #[test]
    fn every_item_kind_is_named_in_the_notice() {
        // 穷举 MessageItemType：一个都不能回到「没文本 ⇒ 丢」。
        for (t, name) in [
            (MessageItemType::Image, "image"),
            (MessageItemType::Voice, "voice"),
            (MessageItemType::File, "file"),
            (MessageItemType::Video, "video"),
            (MessageItemType::None, "unknown"),
        ] {
            let m = msg_with_items("wxid", vec![item_of(t)]);
            let it = inbound(&m).expect("每种 item 都要有说明信");
            assert!(
                it.text.contains(name),
                "{t:?} 的说明信里要有 {name}：{}",
                it.text
            );
            assert!(it.text.contains("内容未读取"), "{}", it.text);
        }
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
    fn notice_names_the_kind_but_never_guesses_the_content() {
        // file item 带着真文件名 / 大小 —— 说明信只准报类型，**不许把文件名当内容讲**。
        let mut it = item_of(MessageItemType::File);
        it.file_item = Some(FileItem {
            media: None,
            file_name: Some("合同.pdf".to_string()),
            md5: Some("deadbeef".to_string()),
            len: Some("12345".to_string()),
        });
        let m = msg_with_items("wxid", vec![it]);
        let got = inbound(&m).unwrap();
        assert!(got.text.contains("file"), "{}", got.text);
        assert!(
            !got.text.contains("合同.pdf"),
            "说明信只报类型：{}",
            got.text
        );
        assert!(!got.text.contains("12345"), "说明信不报大小：{}", got.text);
        // 但原文没丢 —— 文件名仍在 raw（→ headers）里
        assert!(
            got.raw.to_string().contains("合同.pdf"),
            "原文应原样进 raw：{}",
            got.raw
        );
    }

    #[test]
    fn voice_asr_text_is_not_echoed_in_the_notice() {
        // #1336 §不做什么：不做转写。VoiceItem.text 就算有，也不读。
        let mut it = item_of(MessageItemType::Voice);
        it.voice_item = Some(VoiceItem {
            media: None,
            encode_type: None,
            bits_per_sample: None,
            sample_rate: None,
            text: Some("这是语音转写".to_string()),
            playtime: Some(3),
        });
        let m = msg_with_items("wxid", vec![it]);
        let got = inbound(&m).unwrap();
        assert!(got.text.contains("voice"), "{}", got.text);
        assert!(
            !got.text.contains("语音转写"),
            "VoiceItem.text 不许被读进正文：{}",
            got.text
        );
    }

    #[test]
    fn text_with_an_extra_image_keeps_the_text_and_adds_a_note() {
        // 混合消息：原文原样保留，另补一行说明 —— 图片也不能静默消失。
        let mut m = msg_with(Some(42), "wxid", Some("看这张图"));
        m.item_list.push(item_of(MessageItemType::Image));
        let it = inbound(&m).unwrap();
        assert!(it.text.starts_with("看这张图"), "原文要在开头：{}", it.text);
        assert!(it.text.contains("image ×1"), "{}", it.text);
    }

    #[test]
    fn multiple_items_are_counted_in_a_stable_order() {
        let m = msg_with_items(
            "wxid",
            vec![
                item_of(MessageItemType::Video),
                item_of(MessageItemType::Image),
                item_of(MessageItemType::Image),
            ],
        );
        let it = inbound(&m).unwrap();
        assert!(
            it.text.contains("image ×2、video ×1"),
            "计数与顺序都要稳定：{}",
            it.text
        );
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
}
