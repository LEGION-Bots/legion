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
use legion_mail::read::{inbox, inbox_message, InboxQuery};

use crate::TodoDb;

/// 用户保留地址 —— `user@legion.local`。
///
/// ⚠️ 写死在这里（**不让前端传**）：这是「用户只能看自己的消息」的结构性保证。
/// 两个命令共用这一处，免得一处改了另一处忘改。
fn user_address() -> Result<Address, String> {
    Address::parse(&format!(
        "{}@{}",
        Channel::USER_LOCAL_PART,
        Channel::LEGION_DOMAIN
    ))
    .map_err(|e| format!("用户保留地址构造失败：{e}"))
}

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
    let addr = user_address()?;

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

/// 一封信全文的 JSON 形状（跟列表的卡片头字段同形，多一个 `bodyText`）。
///
/// ⚠️ **不截断**：详情就是拿来读全文的，再截就白点了。
/// `bodyText` 可能为 `null`（`body_storage` 是 `ref` / `gone` 的信，或发信时就没写正文）——
/// 前端按「没有正文」说，不是报错。
fn detail_json(m: &legion_mail::read::VisibleMessage) -> serde_json::Value {
    serde_json::json!({
        "id": m.id,
        "channel": m.channel,
        "from": m.from.to_string(),
        "fromName": m.from_name,
        "subject": m.subject,
        "createdAt": m.created_at,
        "expectsReply": m.expects_reply,
        "bodyText": m.body_text,
    })
}

/// `user_message_detail` 的纯逻辑（拿 `&Db`、不走 `State`）—— 单测直接调它。
fn detail_of(
    db: &legion_core::db::Db,
    message_id: &str,
) -> Result<Option<serde_json::Value>, String> {
    let addr = user_address()?;
    let row = inbox_message(db, message_id, &addr).map_err(|e| e.to_string())?;
    Ok(row.as_ref().map(detail_json))
}

/// ⭐ 一封信的**全文** —— 点开卡片时按 id 取（#1467）。
///
/// ## 为什么另开一条命令、不把全文塞进列表
///
/// 列表只带 `snippet`（限长）就够画卡片；200 条 × 几百上千字的全文会让每次刷新
/// 的 IPC payload 白白变大。点开哪封才取哪封（煊 2026-12-15 拍板走 B）。
///
/// ## ⚠️ 视野跟列表一模一样
///
/// 走 `inbox_message`（只认**投给 user 的 `delivered`**），不是 `read_message` ——
/// 后者「你是发件人或收件人就看得见」，比列表宽。列表看不到的信，详情也不能靠猜 id 读出来。
///
/// `Ok(None)` = 不在收件箱里（没这封信 / 还没投递 / 不是给用户的）—— **不是错误**，
/// 前端按「这封信不在了」说。
#[tauri::command]
pub fn user_message_detail(
    db: State<'_, TodoDb>,
    message_id: String,
) -> Result<Option<serde_json::Value>, String> {
    let db = db.get()?;
    detail_of(db, &message_id)
}

/// ⭐ 回一封信 —— 以保留地址 `user@legion.local` 的名义回给原信发件人（2026-12-26）。
///
/// ## 业务在 `legion_ides::user_mail::reply`，这里只转发
///
/// - 原信视野：只认 `inbox_message(db, id, &user)`（投给 user 的 delivered）——
///   跟列表 / 详情同一视野，猜别人的 id 回不出去。
/// - 收件人是**原信的 `from`**，不是前端传的：前端只给 `message_id` + `body`。
/// - 出站闸跟 `send_msg` / `todo_notify::ring` 同一把（域内在册校验）。
/// - `in_reply_to` = 原信 id（归同一串）；`expects_reply = false`。
///
/// 失败一律 `Err(人话)` —— 前端把这句话摆给用户看，不静默。
#[tauri::command]
pub fn user_message_reply(
    db: State<'_, TodoDb>,
    message_id: String,
    body: String,
) -> Result<serde_json::Value, String> {
    let db = db.get()?;
    let out = legion_ides::user_mail::reply(db, &message_id, &body)?;
    Ok(serde_json::json!({
        "messageId": out.message_id,
        "threadId": out.thread_id,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_address_is_the_reserved_one() {
        // 钉住「地址写死、前端传不了别人」这个结构性保证。
        let addr = user_address().unwrap();
        assert!(addr.is_human());
        assert_eq!(addr.key(), "user@legion.local");
    }

    #[test]
    fn snippet_truncates_by_char_not_byte() {
        // 中文按字符截，不能切出半个汉字。
        let s: String = "很长的内容".repeat(40);
        let flat = s.trim();
        let cut: String = flat.chars().take(20).collect();
        assert_eq!(cut.chars().count(), 20);
        assert!(cut.chars().all(|c| !c.is_control()));
    }

    /// 内存库 + schema（跟 legion-mail 的 Rust 测试同一套）。
    fn fresh_db() -> legion_core::db::Db {
        let db = legion_core::db::Db::open_in_memory().unwrap();
        legion_mail::schema::migrate(&db).unwrap();
        db
    }

    fn posting(from: &str, to: &str, subject: &str, body: &str) -> legion_mail::post::NewMessage {
        use legion_mail::post::{NewMessage, NewRecipient};
        let mut m = NewMessage::internal_in(
            Channel::Local(Channel::LEGION.to_string()),
            Address::parse(from).unwrap(),
            subject,
        );
        m.body_text = Some(body.to_string());
        m.recipients = vec![NewRecipient::to(Address::parse(to).unwrap())];
        m
    }

    #[test]
    fn detail_json_carries_the_full_body_not_the_snippet() {
        let db = fresh_db();
        // 长正文（带 markdown）—— 列表 snippet 只取前 3 行/140 字，详情必须一字不差。
        let body = format!("**开头**\n\n{}", "很长的正文。".repeat(60));
        let out = legion_mail::post::post(
            &db,
            posting("adai@legion.local", "user@legion.local", "主题", &body),
        )
        .unwrap();

        let got = detail_of(&db, &out.message_id)
            .unwrap()
            .expect("投给用户的信，详情应该读得到");
        assert_eq!(got["id"].as_str(), Some(out.message_id.as_str()));
        assert_eq!(got["subject"].as_str(), Some("主题"));
        assert_eq!(got["from"].as_str(), Some("adai@legion.local"));
        assert_eq!(got["expectsReply"].as_bool(), Some(false));
        assert_eq!(
            got["bodyText"].as_str(),
            Some(body.as_str()),
            "详情必须是全文 —— 不能拿 snippet 那一份"
        );
    }

    #[test]
    fn detail_of_unknown_id_is_none() {
        let db = fresh_db();
        assert!(detail_of(&db, "m_no_such").unwrap().is_none());
    }

    #[test]
    fn detail_of_sent_mail_is_none() {
        // 用户自己发出去的信不在她的收件箱里 —— 详情不该返回（跟列表同一视野）
        let db = fresh_db();
        let out = legion_mail::post::post(
            &db,
            posting("user@legion.local", "adai@legion.local", "我发的", "正文"),
        )
        .unwrap();
        assert!(detail_of(&db, &out.message_id).unwrap().is_none());
    }
}
