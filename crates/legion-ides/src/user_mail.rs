//! ⭐ 用户本人的**回信** —— 「你的消息」详情弹窗底部那个回复框的后端。
//!
//! ## 这一单做什么
//!
//! 「你的消息」（#1467）只读 `user@legion.local` 的收件箱（agent → user 那条边
//! 2026-12-04 就通了）。用户看完一封信想回一句 —— 回出去的信以**保留地址
//! `user@legion.local`** 的名义发，收件人是原信的 `from`，`in_reply_to` 挂原信 id
//! （归同一串）。
//!
//! ## 为什么放这里而不是 `user_messages_cmds.rs`
//!
//! webui 的 `user_messages_cmds` 是**纯只读转发**（一行业务判断都没有）。
//! 「回给谁、算不算一条合法出站信、闸过不过」是业务 —— 跟 `todo_notify::ring`
//! 同一层（`legion-ides`），webui 那条 command 只转发。
//!
//! ## 口径（煊 2026-12-26 拍）
//!
//! | 项 | 值 | 为什么 |
//! |---|---|---|
//! | 发件人 | `user@legion.local`（常量） | 收件箱读的是这个地址；前端**传不了** from |
//! | 收件人 | 原信 `from`（**不是**前端传的） | 前端只给 `message_id`，回给谁由原信决定 |
//! | `in_reply_to` | 原信 id | `post` 按它查 `thread_id` ⇒ 同一串 |
//! | `expects_reply` | `false` | 用户回了一句，**不欠**对方再回（防回声震荡） |
//! | `origin` | `Fresh` | 人显式点的动作 ⇒ 链根 |
//! | 主题 | `Re: 原主题` | 原主题已带 `Re:` 前缀就不叠第二层 |
//! | 出站闸 | `OutboundPolicy`（带在册名单） | 跟 `send_msg` / `todo_notify::ring` 同一把 |
//!
//! ⚠️ **只回放得进收件箱的那一封**：原信走 `inbox_message(db, id, &user)`
//! （只认「投给 user 的 delivered」）—— 跟列表 / 详情同一个视野。
//! 猜一个别人的 `message_id` 回不出去，也回不到自己头上。

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::outbound::OutboundPolicy;
use legion_mail::post::{
    post, BodyStorage, Direction, NewMessage, NewRecipient, PostOrigin, PostOutcome,
};
use legion_mail::read::inbox_message;

/// 用户保留地址 —— `user@legion.local`。
///
/// 跟 `legion-webui` 的 `user_messages_cmds::user_address` 同一个常量来源
/// （`Channel::USER_LOCAL_PART` + `Channel::LEGION_DOMAIN`），不写裸字面量。
fn user_address() -> Result<Address, String> {
    Address::parse(&format!(
        "{}@{}",
        Channel::USER_LOCAL_PART,
        Channel::LEGION_DOMAIN
    ))
    .map_err(|e| format!("用户保留地址构造失败：{e}"))
}

/// 出站闸 —— 跟 `send_msg` / `todo_notify::ring` 同一把（域内在册校验，#1182）。
fn policy() -> OutboundPolicy {
    OutboundPolicy::safe_default().with_local_roster(crate::mail_tool::default_local_roster())
}

/// 回复的主题：`Re: 原主题`。原主题已经带 `Re:` / `Re：` 前缀就不叠第二层。
pub fn reply_subject(orig: &str) -> String {
    let t = orig.trim();
    let head: String = t.chars().take(3).collect::<String>().to_lowercase();
    if head.starts_with("re:") || head.starts_with("re：") {
        t.to_string()
    } else if t.is_empty() {
        "Re:".to_string()
    } else {
        format!("Re: {t}")
    }
}

/// 回一封信。`message_id` 是收件箱里那封原信，`body` 是用户敲的正文（markdown 原样）。
///
/// 产出是 `PostOutcome`：`message_id` 是回出去那封新信的 id，`thread_id` 跟原信同串。
/// 所有失败都是 `Err(人话)` —— 前端把这句话摆给用户看（不静默）。
pub fn reply(db: &Db, message_id: &str, body: &str) -> Result<PostOutcome, String> {
    reply_with_policy(db, message_id, body, policy())
}

/// 可注入 `policy` 的内部版 —— 给测试造固定 roster，不依赖这台机器上「恰好有哪些 profile」。
pub fn reply_with_policy(
    db: &Db,
    message_id: &str,
    body: &str,
    pol: OutboundPolicy,
) -> Result<PostOutcome, String> {
    if body.trim().is_empty() {
        return Err("回复内容不能为空".to_string());
    }

    let me = user_address()?;
    let orig = inbox_message(db, message_id, &me)
        .map_err(|e| format!("读原信失败：{e}"))?
        .ok_or_else(|| "这封信已经不在你的收件箱里了".to_string())?;

    // ⚠️ 只回 legion 通道的信。将来云端公告若以别的 channel 落进同一张表，
    //    得先想清楚那条边怎么回，别拿 legion 的 post 去硬发。
    if orig.channel.as_str() != Channel::LEGION {
        return Err(format!(
            "暂时只支持回复 legion 通道的信（这一封的通道是 {}）",
            orig.channel
        ));
    }
    // 自己发给自己 = 自我回声（跟 send_msg 的自发自收闸同源）。
    if orig.from.key() == me.key() {
        return Err("这封信是你自己发的 —— 不能回给自己".to_string());
    }
    pol.check(&orig.from)
        .map_err(|e| format!("回给 {} 发不出去：{e}", orig.from))?;

    let mut msg = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        me,
        reply_subject(&orig.subject),
    );
    // 出站 ⇒ 我们自己就是源头 ⇒ 正文必须 inline（post::validate 会兜底）。
    msg.direction = Direction::Out;
    msg.body_text = Some(body.to_string());
    msg.body_storage = BodyStorage::Inline;
    msg.in_reply_to = Some(orig.id.clone());
    // 用户回一句，不欠对方再回。
    msg.expects_reply = false;
    // 人显式点的动作 ⇒ 链根（「本轮谁起的」在这里不适用）。
    msg.origin = PostOrigin::Fresh;
    msg.recipients = vec![NewRecipient::to(orig.from.clone())];

    post(db, msg).map_err(|e| format!("回复没发出去：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_mail::post::{post, NewMessage, NewRecipient};
    use legion_mail::read::read_message;

    fn fresh_db() -> Db {
        let db = Db::open_in_memory().unwrap();
        legion_mail::schema::migrate(&db).unwrap();
        db
    }

    /// 固定 roster 的闸 —— 不依赖本机 profiles 目录里恰好有谁。
    fn policy_with(names: &[&str]) -> OutboundPolicy {
        let roster: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        OutboundPolicy::safe_default().with_local_roster(std::sync::Arc::new(move || {
            Ok(roster.iter().cloned().collect())
        }))
    }

    /// 造一封 agent → 用户的信（投进 `user@legion.local` 的收件箱）。
    fn incoming(db: &Db, from: &str, subject: &str, body: &str) -> PostOutcome {
        let mut m = NewMessage::internal_in(
            Channel::Local(Channel::LEGION.to_string()),
            Address::parse(from).unwrap(),
            subject,
        );
        m.body_text = Some(body.to_string());
        m.recipients = vec![NewRecipient::to(user_address().unwrap())];
        post(db, m).unwrap()
    }

    #[test]
    fn reply_goes_to_the_original_sender_from_the_user_address() {
        let db = fresh_db();
        let inc = incoming(&db, "t3@legion.local", "主题原文", "正文");

        let out = reply_with_policy(&db, &inc.message_id, "收到，我来看看", policy_with(&["t3"]))
            .expect("回信应该能发出去");

        // 从原发信人（t3）的视角把回信读出来 —— 才算「真的到了对方那边」。
        // ⚠️ 用 `read_message` 不是 `inbox_message`：给 agent 的信是 `queued`（等 pump
        //    投递）不是 `delivered` —— `inbox_message` 只认 delivered，在这里必然 None。
        let got = read_message(
            &db,
            &out.message_id,
            &Address::parse("t3@legion.local").unwrap(),
        )
        .unwrap()
        .expect("原发信人（收件人）应该读得到这封回信");

        assert_eq!(
            got.from.key(),
            "user@legion.local",
            "以用户保留地址的名义发"
        );
        assert_eq!(got.subject, "Re: 主题原文");
        assert_eq!(got.body_text.as_deref(), Some("收到，我来看看"));
        assert_eq!(got.direction, Direction::Out);
        assert!(!got.expects_reply, "用户回信不欠对方再回");
        assert!(
            got.to.iter().any(|a| a.key() == "t3@legion.local"),
            "收件人是原信的 from"
        );
        // 归同一串：不是新开一条 thread。
        assert_eq!(out.thread_id, inc.thread_id);
        assert!(!out.thread_created);
    }

    #[test]
    fn reply_links_to_the_original_message() {
        let db = fresh_db();
        let inc = incoming(&db, "t3@legion.local", "主题", "正文");
        let out = reply_with_policy(&db, &inc.message_id, "嗯", policy_with(&["t3"])).unwrap();

        // in_reply_to 没在 VisibleMessage 上 —— 直接查库（来源就是那一列）。
        let parent: Option<String> = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT in_reply_to FROM mail_message WHERE id = ?1",
                    [&out.message_id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(parent.as_deref(), Some(inc.message_id.as_str()));
    }

    #[test]
    fn reply_refuses_empty_body() {
        let db = fresh_db();
        let inc = incoming(&db, "t3@legion.local", "主题", "正文");
        for body in ["", "   ", "\n\t "] {
            let err = reply_with_policy(&db, &inc.message_id, body, policy_with(&["t3"]))
                .expect_err("空正文必须报错");
            assert!(err.contains("不能为空"), "err = {err}");
        }
    }

    #[test]
    fn reply_to_unseen_or_sent_mail_fails() {
        let db = fresh_db();
        let pol = policy_with(&["t3"]);

        // 不存在的 id
        let err = reply_with_policy(&db, "m_no_such", "回一句", pol.clone()).unwrap_err();
        assert!(err.contains("不在你的收件箱"), "err = {err}");

        // 用户自己发出去的信（不是收件箱里的一封）—— 同一视野：回不出去
        let mut sent = NewMessage::internal_in(
            Channel::Local(Channel::LEGION.to_string()),
            user_address().unwrap(),
            "我发的",
        );
        sent.direction = Direction::Out;
        sent.body_text = Some("正文".to_string());
        sent.recipients = vec![NewRecipient::to(Address::parse("t3@legion.local").unwrap())];
        let out = post(&db, sent).unwrap();
        let err = reply_with_policy(&db, &out.message_id, "回一句", pol).unwrap_err();
        assert!(err.contains("不在你的收件箱"), "err = {err}");
    }

    #[test]
    fn reply_passes_the_outbound_roster_gate() {
        let db = fresh_db();
        let inc = incoming(&db, "adia@legion.local", "打错名字的人", "正文");
        // 闸：在册名单里没有 adia ⇒ 拒
        let err = reply_with_policy(&db, &inc.message_id, "回一句", policy_with(&["t3"]))
            .expect_err("不在册的收件人必须被出站闸拦住");
        assert!(err.contains("发不出去"), "err = {err}");
        // 同上，但 roster 里真有 adia ⇒ 过
        assert!(reply_with_policy(&db, &inc.message_id, "回一句", policy_with(&["adia"])).is_ok());
    }

    #[test]
    fn reply_subject_does_not_double_prefix() {
        assert_eq!(reply_subject("主题"), "Re: 主题");
        assert_eq!(reply_subject("Re: 主题"), "Re: 主题");
        assert_eq!(reply_subject("re:主题"), "re:主题");
        assert_eq!(reply_subject("RE：中文冒号"), "RE：中文冒号");
        assert_eq!(reply_subject("  环绕空白  "), "Re: 环绕空白");
        assert_eq!(reply_subject(""), "Re:");
    }
}
