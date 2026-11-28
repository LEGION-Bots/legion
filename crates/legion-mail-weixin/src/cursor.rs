//! 游标脱敏 —— 把 iLink 的 `get_updates_buf` 里的**凭据段**剥掉。
//!
//! # 为什么需要这个模块
//!
//! `PollBatch.next_cursor` 会被邮局原样写进 `mail_adapter_state.cursor`
//! （见 `legion_mail::adapter::state::CursorState::record_ok`）。而 iLink 给的
//! `get_updates_buf` 是 base64 包着的 protobuf，里面**原样嵌着 bot token**。
//!
//! 实测（2026-11-28，真 token，base64 解码后 71 字节）：
//!
//! ```text
//! 0a 09  08 00 18 f0 ad b3 87 a2 34         ← field 1：一个内嵌小消息（位置）
//! 12 3a  37 38 66 65 38 61 36 61 ...        ← field 2：58 字节 ASCII —
//!                                              "78fe8a6aa06e@im.bot:060000af56d7c5..."
//! ```
//!
//! ⇒ 「游标归邮局」= bot token 明文落进 SQLite。三条连带后果：
//!   库文件泄露即 token 泄露 / retention 不能清这一列 / 日志绝不能打游标。
//!
//! # 凭什么敢剥（实测依据）
//!
//! 同一天用真 token 做了四组对照（一个待收消息在库，197 秒后拉）：
//!
//! | 组 | 喂进去的游标 | 结果 |
//! |---|---|---|
//! | A1 | 原始 buf，一字节没改 | ✅ 302ms 拿到那 1 条 |
//! | **B** | **只留 field 1，token 段整个删掉** | ✅ **228ms 拿到那 1 条** |
//! | C | 同时间戳重建 + 真 token | ✅ 257ms 拿到 |
//! | D | 把 `sync_buf` 当游标 | ❌ 18.2s 空 |
//! | E | 同时间戳 + 58 字节**垃圾** token | ❌ 18.2s 空 |
//!
//! B 成立 ⇒ **token 段不承重，删掉照常工作。**
//! E 不成立 ⇒ **不能留假 token**，必须整段删除（留个占位会让整条游标作废，
//!             而且退化形态是「一次正常的空轮询」—— 看起来像没人找你）。
//!
//! # ⚠️ 这个模块的边界（必须知道的三件事）
//!
//! 1. **这是 vendor 私有格式处理，不是通用协议。** 上游改一次 protobuf 形状，
//!    这里的假设就废了。所以解析失败**不许 panic、不许返回空游标**，
//!    一律退化成「原样保留」并 `tracing::warn!` —— 宁可 token 进库，
//!    也不能丢消息（丢消息是静默的，token 进库是会被人看见的）。
//!
//! 2. **B 组只测过一次**（一个样本）。这个模块的强度上限就是这一条观测。
//!    真出问题的表现是「消息停在某处不再进来」，而日志全绿 —— 所以下面
//!    `contains_credential()` 也用于在 poll 里做一次自检断言。
//!
//! 3. **剥完的游标只在本模块里生成、只往上游传。** 不许拿它当「位置」比较大小 ——
//!    它里面的时间戳是 varint，不是可排序的数。

use base64::Engine;

/// 把 `get_updates_buf` 里的凭据段剥掉。
///
/// - 输入空串 ⇒ 返回空串（第一次 poll 的 `Cursor::initial()`）。
/// - 解析不出来 ⇒ 原样返回 + warn（见模块文档第 1 条）。
/// - 剥完为空 ⇒ 原样返回 + warn（说明 field 1 的形状变了，不该信）。
pub fn scrub(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let bytes = match base64::engine::general_purpose::STANDARD.decode(raw) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(
                target: "legion_mail_weixin::cursor",
                "游标不是合法 base64（{e}）—— 原样保留，凭据段不会被剥离"
            );
            return raw.to_string();
        }
    };
    match strip_credential_field(&bytes) {
        Some(kept) if !kept.is_empty() => base64::engine::general_purpose::STANDARD.encode(&kept),
        Some(_) => {
            tracing::warn!(
                target: "legion_mail_weixin::cursor",
                "游标里没有可保留的字段（形状可能变了）—— 原样保留"
            );
            raw.to_string()
        }
        None => {
            tracing::warn!(
                target: "legion_mail_weixin::cursor",
                "游标 protobuf 解析失败 —— 原样保留，凭据段不会被剥离"
            );
            raw.to_string()
        }
    }
}

/// 这个游标里**还带着凭据**吗？（自检用，不参与业务判断）
///
/// 判据：解码后的字节里出现 `@im.bot` 这个子串。iLink 的 bot 账号形如
/// `<十六进制>@im.bot`，它出现在凭据段里。本函数只用来在测试和
/// `poll` 的自检里断言「剥干净了」，**不是**安全边界。
pub fn contains_credential(raw: &str) -> bool {
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(raw) else {
        return false;
    };
    bytes.windows(BOT_SUFFIX.len()).any(|w| w == BOT_SUFFIX)
}

const BOT_SUFFIX: &[u8] = b"@im.bot";

/// 只保留 field 1，其余顶层字段全丢。
///
/// 只处理「顶层 length-delimited / varint」，够用 —— 实测的 buf 就两个字段。
/// 遇到不认识的 wire type 一律 `None`（＝退化成原样保留），不去猜。
fn strip_credential_field(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut kept = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let field_start = i;
        let (tag, n) = read_varint(&bytes[i..])?;
        i += n;
        let field_no = tag >> 3;
        let wire_type = tag & 0x07;
        match wire_type {
            0 => {
                // varint
                let (_, n) = read_varint(&bytes[i..])?;
                i += n;
            }
            1 => {
                // 64-bit
                i = i.checked_add(8)?;
            }
            2 => {
                // length-delimited
                let (len, n) = read_varint(&bytes[i..])?;
                i += n;
                let len = usize::try_from(len).ok()?;
                i = i.checked_add(len)?;
            }
            5 => {
                // 32-bit
                i = i.checked_add(4)?;
            }
            _ => return None,
        }
        if i > bytes.len() {
            return None;
        }
        if field_no == 1 {
            kept.extend_from_slice(&bytes[field_start..i]);
        }
    }
    Some(kept)
}

/// protobuf 的 varint（小端 7 位一组，最高位是继续位）。
fn read_varint(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0u64;
    let mut shift = 0u32;
    for (idx, byte) in bytes.iter().enumerate() {
        // 超过 10 字节 = 不是 varint（u64 最多 10 字节）
        if idx >= 10 {
            return None;
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some((value, idx + 1));
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 实测拿到的那条（token 已换成假值，形状/长度一致）。
    fn real_shaped_buf() -> String {
        // field1: 0a 09 08 00 18 <6 字节 varint>
        // field2: 12 3a <58 字节 token>
        let mut bytes = vec![
            0x0a, 0x09, 0x08, 0x00, 0x18, 0xf0, 0xad, 0xb3, 0x87, 0xa2, 0x34,
        ];
        let token = b"deadbeefcafe@im.bot:060000af56d7c5b8117e140f682c3b3f6ac967";
        assert_eq!(token.len(), 58, "测试样本的长度必须跟实测一致");
        bytes.push(0x12);
        bytes.push(0x3a);
        bytes.extend_from_slice(token);
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    }

    #[test]
    fn scrub_removes_credential_field() {
        let raw = real_shaped_buf();
        assert!(contains_credential(&raw), "前置条件：样本里确实有凭据");

        let clean = scrub(&raw);

        assert!(
            !contains_credential(&clean),
            "剥完之后不该再有 @im.bot：{clean}"
        );
        // 精确到字节：只剩 field 1 那 11 个字节，base64 后是 16 个字符
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&clean)
            .expect("剥完的游标仍是合法 base64");
        assert_eq!(
            bytes,
            vec![0x0a, 0x09, 0x08, 0x00, 0x18, 0xf0, 0xad, 0xb3, 0x87, 0xa2, 0x34],
            "必须逐字节等于 field 1 原样（B 组实测喂的就是这串）"
        );
    }

    #[test]
    fn scrub_is_idempotent() {
        // ⚠️ 这条不是洁癖：poll 会把剥过的游标传回上游，上游再回一个 buf。
        //    如果 scrub 不幂等，游标会一轮轮变形，而变形不报错。
        let once = scrub(&real_shaped_buf());
        let twice = scrub(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn empty_cursor_stays_empty() {
        // Cursor::initial() 走这条路。绝不能在这里凭空造一个游标出来。
        assert_eq!(scrub(""), "");
    }

    #[test]
    fn garbage_is_kept_as_is_not_dropped() {
        // 退化方向必须是「宁可留 token，也不丢消息」。
        let garbage = "这不是 base64！！";
        assert_eq!(scrub(garbage), garbage);
    }

    #[test]
    fn unknown_shape_is_kept_as_is() {
        // field 2 是唯一的字段（没有 field 1）⇒ 剥完为空 ⇒ 不许返回空游标。
        let mut bytes = vec![0x12, 0x04];
        bytes.extend_from_slice(b"@im.");
        let raw = base64::engine::general_purpose::STANDARD.encode(&bytes);

        assert_eq!(
            scrub(&raw),
            raw,
            "剥完为空时必须原样保留 —— 返回空游标等于把位置清零"
        );
    }

    #[test]
    fn read_varint_basics() {
        assert_eq!(read_varint(&[0x00]), Some((0, 1)));
        assert_eq!(read_varint(&[0x7f]), Some((127, 1)));
        assert_eq!(read_varint(&[0x80, 0x01]), Some((128, 2)));
        // 截断的 varint（最后一位还带着继续位）必须报 None，不许当 0
        assert_eq!(read_varint(&[0x80]), None);
        assert_eq!(read_varint(&[]), None);
    }
}
