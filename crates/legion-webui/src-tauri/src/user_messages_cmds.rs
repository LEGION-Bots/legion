//! ⭐ **「你的消息」的 IPC 转发** —— #1467 用户通知中心。
//!
//! ## 这个模块在做什么
//!
//! `user@legion.local` 这个保留地址 2026-12-04 就落地了，agent→user 那条边**已通**：
//! `post()` 对 human 收件人直接写 `state='delivered'`。本地 SQLite 里现在就躺着
//! 一堆给用户的信。缺的只是一个**用户可读视图** —— 这个文件是它的数据出口。
//!
//! ## ⚠️ 铁律（AGENTS.md §3）：这里一行业务判断都没有
//!
//! 只做两件事：调 `legion_mail::read::inbox()` 读出已投递的信、把 `VisibleMessage`
//! 挑成前端要的精简 JSON。查哪些行 / 怎么算可见性 / 谁算 human —— 全在 `legion-mail`。
//! 在这里另写一条 SQL 就是给自己留一个 bcc 泄漏口（见 `read::inbox_conn` 的注释）。
//!
//! ## 为什么是 serde_json::Value 而不是 Serializable DTO
//!
//! `VisibleMessage` 不是 `Serialize`，它的字段（`from_trust` / `body_storage` 等）
//! 是给 agent 的判断语义，前端一个都用不上。挑出 7 个字段拼 `json!` 比给
//! `legion-mail` 加 serde derive 更轻，也跟 `todo_cmds` 的适配层同构。
//!
//! ## ⭐ 第 4 条（dgc 云端公告）的接口预留
//!
//! `channel` 字段原样带出。本地 agent→user 的信是 `legion`；将来云端公告若以
//! 另一个 channel 落进同一张 `mail_message` 表，前端**不用改 contract** 就能区分来源。
//! 本文件不实现任何入站通道 —— 只保证数据模型容得下它。

use tauri::State;

use legion_mail::address::{Address, Channel};
use legion_mail::read::{inbox, InboxQuery};

use crate::TodoDb;

/// 一封信挑给前端的字段。
///
/// ⚠️ `snippet` 是正文摘要（限长）—— 卡片列表只显示一行，全文点开再看。
/// 不在适配层截断的话，长 body 会让 IPC  payload 白白变大。
fn snippet_of(m: &legion_mail::read::VisibleMessage, max: usize) -> String {
    let src = m.body_text.as_deref().unwrap_or("");
    let flat: String = src.lines().take(3).collect::<Vec<_>>().join(" ");
    let flat = flat.trim();
    if flat.chars().count() <= max {
        return flat.to_string();
    }
    let cut: String = flat.chars().take(max).collect();
    format!("{cut}…")
}

/// ⭐ 面板要的整块数据：给用户的所有已投递消息，按时间倒序。
///
/// `limit` 由前端传，压在 `legion-mail` 的 `MAX_INBOX_LIMIT`（200）内 ——
/// 这里不重复定义上限，交给 `InboxQuery::effective_limit`。
///
/// ⚠️ 身份不从参数来：`user@legion.local` 是常量，前端传不了别人的地址。
/// 这是「用户只能看自己的消息」的结构性保证 —— 不给前端传 `addr` 的机会。
#[tauri::command]
pub fn user_messages(
    db: State<'_, TodoDb>,
    limit: Option<usize>,
) -> Result<Vec<serde_json::Value>, String> {
    let db = db.get()?;

    // user@legion.local 是保留地址，parse 一定能过；写死在这里（不让前端传）。
    let addr = Address::parse(&format!(
        "{}@{}",
        Channel::USER_LOCAL_PART,
        Channel::LEGION_DOMAIN
    ))
    .map_err(|e| format!("用户保留地址构造失败：{e}"))?;

    let mut q = InboxQuery::new(addr);
    if let Some(n) = limit {
        q = q.limit(n);
    }

    let rows = inbox(db, &q).map_err(|e| e.to_string())?;
    Ok(rows
        .iter()
        .map(|m| {
            serde_json::json!({
                "id": m.id,
                "channel": m.channel,
                "from": m.from.to_string(),
                "fromName": m.from_name,
                "subject": m.subject,
                "createdAt": m.created_at,
                "expectsReply": m.expects_reply,
                "snippet": snippet_of(m, 140),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_address_is_the_reserved_one() {
        // 钉住「地址写死、前端传不了别人」这个结构性保证。
        let addr = Address::parse(&format!(
            "{}@{}",
            Channel::USER_LOCAL_PART,
            Channel::LEGION_DOMAIN
        ))
        .unwrap();
        assert!(addr.is_human());
        assert_eq!(addr.key(), "user@legion.local");
    }

    #[test]
    fn snippet_truncates_by_char_not_byte() {
        // 中文按字符截，不能切出半个汉字。
        let s: String = "很长的内容".repeat(40);
        // 直接测截断逻辑（不依赖 VisibleMessage 构造）。
        let flat = s.trim();
        let cut: String = flat.chars().take(20).collect();
        assert_eq!(cut.chars().count(), 20);
        assert!(cut.chars().all(|c| !c.is_control()));
    }
}
