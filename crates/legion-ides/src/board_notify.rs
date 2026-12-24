//! **部门白板的出站通知**（1:1 传呼）—— P2 工具与 P3 壳 command 层**共用这一份**。
//!
//! # 只有三条会叫醒人（设计稿 v5.1 §5）
//!
//! | 事件 | 收件人 | 封数 |
//! |---|---|---|
//! | agent 发 `propose` | **只有 `ask` 那一个**（缺省由 core 落领队 / `user`） | 1 |
//! | `reply` 正文 `@<成员 id>` | 被 @ 的成员（每人 1 封） | N |
//! | `notice` 且 `urgent = true` | 本部门**每个成员**（**除作者本人**，V4） | 成员数 − 1 |
//! | charter / 普通 notice / 不带 @ 的 reply | 无 | 0 |
//!
//! # 为什么单独一个 `pub` 模块（不留在 `board_tool.rs` 私有）
//!
//! P3 的界面（Tauri command）也要发 notice / propose —— 那是**人**在界面上写，
//! 走的是 `legion-webui/src-tauri/src/board_cmds.rs`，不是 agent 工具。
//! 叫醒规则只该有一份：抄第二份的那天，界面发的 urgent notice 不叫醒人（或者叫醒错人），
//! 而两条路各自看着都正常。⇒ 抽成这里，工具与 command 都调它。
//!
//! # 三条纪律
//!
//! 1. **失败不拖垮业务**：帖子已经落库了 —— 发不出去写进返回的
//!    `{ to, sent: false, why }`，不返回 `Err`、不 panic（同 `todo_notify::send` 的判据）。
//! 2. **不给自己发**（`from == to`）⇒ `sent: false` + `why`：给自己发只是回声。
//! 3. **出站闸照过**（`OutboundPolicy` + 在册名册）：`ask` 写成不存在的 id ⇒ 拦下并如实报。
//!
//! ⚠️ **参数里没有 `author_kind` / `author_id`**：作者是 [`Author`]（入口注入）。

use std::sync::Arc;

use serde_json::{json, Value};

use legion_core::board;
use legion_core::db::Db;
use legion_core::domain::board::{Author, AuthorKind, BoardPost, Evidence, PostKind, Section};
use legion_mail::address::Address;
use legion_mail::outbound::OutboundPolicy;

use crate::todo_notify;

/// 传呼标题里标题被截到多长（太长会被 ad-hoc 截，这里先截好加 `…`）。
const SUBJECT_MAX_CHARS: usize = 60;

/// `ask` 的取值 → 收件地址：`user` 是保留地址，其余当 agent id。
///
/// ⚠️ 允许 `agent:<id>` 前缀（assignee 那套编码）—— 统一成裸 id 再拼地址。
fn ask_address(ask: &str) -> Option<Address> {
    let a = ask.trim();
    if a.is_empty() {
        return None;
    }
    let plain = a.strip_prefix("agent:").unwrap_or(a);
    if plain.is_empty() {
        return None;
    }
    todo_notify::address_of(&format!("agent:{plain}"))
}

/// 作者 → 发件地址（`user@legion.local` / `<agent id>@legion.local`）。
pub fn address_of_author(author: &Author) -> Option<Address> {
    match author.kind {
        AuthorKind::User => todo_notify::address_of("user"),
        AuthorKind::Agent => todo_notify::address_of(&format!("agent:{}", author.id)),
    }
}

/// 作者标签：`user` / `agent:<id>`（标题 / 正文里带出处 —— V15）。
fn author_label(author: &Author) -> String {
    match author.kind {
        AuthorKind::User => "user".to_string(),
        AuthorKind::Agent => format!("agent:{}", author.id),
    }
}

fn evidence_label(e: Evidence) -> &'static str {
    match e {
        Evidence::Verified => "verified / 核过",
        Evidence::Inferred => "inferred / 推演",
        Evidence::Unverified => "unverified / 未核",
    }
}

fn subject_with_title(prefix: &str, title: &str) -> String {
    let head: String = title.chars().take(SUBJECT_MAX_CHARS).collect();
    let cut = title.chars().count() > SUBJECT_MAX_CHARS;
    format!("{prefix}{head}{}", if cut { "…" } else { "" })
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'
}

/// 从回复正文里找出被 `@` 的**本部门成员**（排除自己）。
///
/// 判据：`@` 前面不是 id 字符 / `@`（否则是邮箱 `a@cet`），后面紧跟成员 id 且
/// id 之后那个字符不是 id 字符（`@cet请看` 命中，`@cet2` 不命中 `cet`）。
/// 只认**成员 id** —— 写在正文里的其他名字不叫醒谁。
///
/// **纯函数**（供 P3 的 command 层也用同一份解析）。
pub fn mentioned_members(body: &str, members: &[String], me: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, ch) in body.char_indices() {
        if ch != '@' {
            continue;
        }
        if let Some(prev) = body[..i].chars().next_back() {
            if is_id_char(prev) || prev == '@' {
                continue;
            }
        }
        let rest = &body[i + 1..];
        for m in members {
            if m.is_empty() || m == me {
                continue;
            }
            if !rest.starts_with(m.as_str()) {
                continue;
            }
            let after = rest[m.len()..].chars().next();
            if after.map(is_id_char).unwrap_or(false) {
                continue;
            }
            if !out.iter().any(|x| x == m) {
                out.push(m.clone());
            }
        }
    }
    out
}

/// 发传呼的那套「库 + 出站名册」。
///
/// 生产 [`BoardNotify::new`]（名册读 profiles 目录）；工具 / command 共用自己那份。
#[derive(Clone)]
pub struct BoardNotify {
    db: Arc<Db>,
    roster: legion_mail::outbound::LocalRoster,
}

impl BoardNotify {
    /// 生产构造：出站闸认本机 profiles 目录里的在册 agent。
    pub fn new(db: Arc<Db>) -> Self {
        Self {
            db,
            roster: crate::mail_tool::default_local_roster(),
        }
    }

    /// 换一份在册名册（测试用固定名单；不依赖这台机器装了什么 profile）。
    pub fn with_roster(mut self, roster: legion_mail::outbound::LocalRoster) -> Self {
        self.roster = roster;
        self
    }

    fn policy(&self) -> OutboundPolicy {
        OutboundPolicy::safe_default().with_local_roster(Arc::clone(&self.roster))
    }

    /// 发一封 1:1 传呼（`expects_reply = false`）—— **失败不抛**，写进返回值。
    ///
    /// ⚠️ 不给自己发（`from == to`）：发出去只是回声、白叫醒一次。
    fn send_one(&self, from: &Address, to: &Address, subject: String, body: String) -> Value {
        if from.key() == to.key() {
            return json!({
                "to": to.to_string(),
                "sent": false,
                "why": "收件人是自己 —— 不给自己发传呼",
            });
        }
        if let Err(e) = self.policy().check(to) {
            return json!({
                "to": to.to_string(),
                "sent": false,
                "why": format!("出站闸不让发：{e}"),
            });
        }
        match todo_notify::send(&self.db, from, std::slice::from_ref(to), subject, body) {
            Ok(()) => json!({ "to": to.to_string(), "sent": true }),
            Err(e) => json!({
                "to": to.to_string(),
                "sent": false,
                "why": format!("投信失败：{e}"),
            }),
        }
    }

    /// `propose` 发出去之后那**一封**（只给 `ask` 那个人，V6）。
    ///
    /// ⚠️ 全部门其他人 **0 封**。
    pub fn notify_propose(&self, author: &Author, section: &Section, post: &BoardPost) -> Value {
        let Some(from) = address_of_author(author) else {
            return json!({ "to": null, "sent": false, "why": "作者换算不出合法地址" });
        };
        let ask = post.ask.clone().unwrap_or_else(|| "user".to_string());
        let Some(to) = ask_address(&ask) else {
            return json!({ "to": ask, "sent": false, "why": "ask 换算不出合法地址" });
        };
        let subject = subject_with_title(
            &format!("[部门白板·{}] 请你拍板：", section.name),
            &post.title,
        );
        let mut body = String::new();
        body.push_str(&format!(
            "{} 在部门白板「{}」发了一条 propose（{}）：\n\n{}\n\n",
            author_label(author),
            section.name,
            post.id,
            post.title
        ));
        if let Some(w) = &post.wish {
            body.push_str(&format!("我希望：{w}\n"));
        }
        if let Some(w) = &post.why {
            body.push_str(&format!("依据：{w}\n"));
        }
        if let Some(e) = post.evidence {
            body.push_str(&format!("证据：{}\n", evidence_label(e)));
        }
        if let Some(s) = &post.scope {
            body.push_str(&format!("影响：{s}\n"));
        }
        if let Some(c) = &post.cost {
            body.push_str(&format!("代价：{c}\n"));
        }
        if !post.refs.is_empty() {
            body.push_str(&format!("引用：{}\n", post.refs.join(" · ")));
        }
        body.push_str(&format!(
            "\n看全文和回复：`legion_board_read` id={} 。这条请你拍板（同意 / 拒绝）—— 拍板在界面上做。",
            post.id
        ));
        self.send_one(&from, &to, subject, body)
    }

    /// `reply` 里 @ 了谁 ⇒ 每人 1 封（**只叫醒被 @ 的人**）。
    pub fn notify_mentions(
        &self,
        author: &Author,
        section: &Section,
        propose: Option<&BoardPost>,
        reply: &BoardPost,
        mentions: &[String],
    ) -> Vec<Value> {
        let Some(from) = address_of_author(author) else {
            return mentions
                .iter()
                .map(|who| json!({ "to": who, "sent": false, "why": "作者换算不出合法地址" }))
                .collect();
        };
        let propose_title = propose.map(|p| p.title.as_str()).unwrap_or("（propose）");
        let propose_id = propose.map(|p| p.id.as_str()).unwrap_or("");
        mentions
            .iter()
            .map(|who| {
                let Some(to) = ask_address(who) else {
                    return json!({ "to": who, "sent": false, "why": "被 @ 的人换算不出合法地址" });
                };
                let subject = subject_with_title(
                    &format!(
                        "[部门白板·{}] {} 在 propose 下 @ 了你：",
                        section.name,
                        author_label(author)
                    ),
                    propose_title,
                );
                let body = format!(
                    "{} 在部门白板「{}」的一条 propose 下回复并 @ 了你。\n\n\
                     propose：{}（{}）\n\n回复：{}\n\n\
                     去看全文和上下文：`legion_board_read` id={} 。",
                    author_label(author),
                    section.name,
                    propose_title,
                    propose_id,
                    reply.body,
                    propose_id
                );
                self.send_one(&from, &to, subject, body)
            })
            .collect()
    }

    /// `notice` 且 `urgent = true` ⇒ **本部门每个成员**各 1 封（V4）。
    ///
    /// ⚠️ **除作者本人**（agent 写 urgent notice 不给自己发回声）；
    /// 非成员不在这里（`members` 来自 `board::get_section` 的成员表）。
    /// 返回是逐成员的 `[{ to, sent, why? }]` —— 跟 `notify_mentions` 同一个形状。
    pub fn notify_urgent_notice(
        &self,
        author: &Author,
        section: &Section,
        members: &[String],
        post: &BoardPost,
    ) -> Vec<Value> {
        let Some(from) = address_of_author(author) else {
            return members
                .iter()
                .map(|who| json!({ "to": who, "sent": false, "why": "作者换算不出合法地址" }))
                .collect();
        };
        let subject = subject_with_title(
            &format!("[部门白板·{}] 紧急公告：", section.name),
            &post.title,
        );
        let mut body = format!(
            "{} 在部门白板「{}」发了一条 **urgent 公告**（{}）：\n\n{}\n\n{}\n",
            author_label(author),
            section.name,
            post.id,
            post.title,
            post.body
        );
        if let Some(v) = &post.valid_until {
            body.push_str(&format!("\n有效期到：{v}\n"));
        }
        if let Some(r) = &post.review_by {
            body.push_str(&format!("该复看：{r}\n"));
        }
        body.push_str(
            "\nurgent = 现在就叫你来看这件事。全文：`legion_board_list`（或部门白板界面）。",
        );
        members
            .iter()
            .filter(|m| !(author.kind == AuthorKind::Agent && *m == &author.id))
            .map(|who| {
                let Some(to) = ask_address(who) else {
                    return json!({ "to": who, "sent": false, "why": "成员 id 换算不出合法地址" });
                };
                self.send_one(&from, &to, subject.clone(), body.clone())
            })
            .collect()
    }

    /// 一条**新发**帖的出站通知（按 kind 只做那两条例外）：
    /// `propose` → 只给 `ask` 那一个；`notice` 且 `urgent` → 本部门全员除作者；
    /// 其它（charter / 普通 notice）：`null`，不发任何信。
    ///
    /// 工具与 Tauri command（界面）**共用这一份** —— 不在调用方各自写 match。
    pub fn notify_post(&self, author: &Author, post: &BoardPost) -> Value {
        if post.kind != PostKind::Propose && !(post.kind == PostKind::Notice && post.urgent) {
            return Value::Null;
        }
        let Some(sv) = board::get_section(&self.db, &post.section_id)
            .ok()
            .flatten()
        else {
            return Value::Null;
        };
        match post.kind {
            PostKind::Propose => self.notify_propose(author, &sv.section, post),
            PostKind::Notice if post.urgent => {
                json!(self.notify_urgent_notice(author, &sv.section, &sv.members, post))
            }
            _ => Value::Null,
        }
    }

    /// 一条 reply 的 `@` 通知 —— 返回 `(被 @ 的成员, 逐人结果)`。
    /// `me` 用来排除自己（不回自己）。
    pub fn notify_reply(
        &self,
        author: &Author,
        reply: &BoardPost,
        me: &str,
    ) -> (Vec<String>, Vec<Value>) {
        let Some(sv) = board::get_section(&self.db, &reply.section_id)
            .ok()
            .flatten()
        else {
            return (Vec::new(), Vec::new());
        };
        let mentions = mentioned_members(&reply.body, &sv.members, me);
        if mentions.is_empty() {
            return (mentions, Vec::new());
        }
        let propose = reply
            .reply_to
            .as_deref()
            .and_then(|pid| board::post(&self.db, &reply.section_id, pid).ok().flatten());
        let out = self.notify_mentions(author, &sv.section, propose.as_ref(), reply, &mentions);
        (mentions, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::board::BoardPostInput;

    #[test]
    fn mention_解析_只认成员_id_和边界() {
        let members: Vec<String> = ["cet", "er", "erin"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let m = |body: &str| mentioned_members(body, &members, "cet");
        assert_eq!(m("@er 你来看下"), vec!["er"]);
        assert_eq!(m("@erin 看下 @er"), vec!["erin", "er"]);
        assert!(m("@er2 看下").is_empty(), "@er2 不能命中 er");
        assert!(m("发给 a@er 的信").is_empty(), "邮箱样 a@er 不算");
        assert!(m("@cet 我自己").is_empty(), "自己 @ 自己不算");
        assert_eq!(m("@er @er"), vec!["er"], "重复 @ 只叫一次");
        assert_eq!(m("@er请看"), vec!["er"], "中文紧跟 id 仍命中");
        assert!(m("没有 @ 谁").is_empty());
    }

    #[test]
    fn ask_地址换算() {
        assert_eq!(
            ask_address("user").unwrap().to_string(),
            "user@legion.local"
        );
        assert_eq!(ask_address("cet").unwrap().to_string(), "cet@legion.local");
        assert_eq!(
            ask_address("agent:er").unwrap().to_string(),
            "er@legion.local"
        );
        assert!(ask_address("").is_none());
        assert!(ask_address("agent:").is_none());
    }

    fn fresh_db() -> Arc<Db> {
        let db = Db::open_in_memory().unwrap();
        legion_core::todo::migrate(&db).unwrap();
        legion_core::board::migrate(&db).unwrap();
        legion_mail::schema::migrate(&db).unwrap();
        Arc::new(db)
    }

    fn roster_notifier(db: &Arc<Db>, ids: &[&str]) -> BoardNotify {
        let set: std::collections::BTreeSet<String> = ids.iter().map(|s| s.to_string()).collect();
        BoardNotify::new(db.clone()).with_roster(Arc::new(move || Ok(set.clone())))
    }

    fn recipients(db: &Db) -> Vec<String> {
        db.with(|c| {
            let mut st = c.prepare("SELECT addr FROM mail_recipient ORDER BY addr")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .unwrap()
    }

    #[test]
    fn notify_post_用户发urgent公告_同一份规则_全员都收到() {
        let db = fresh_db();
        let sec = board::create_section(&db, "开发", &["cet".to_string(), "er".to_string()], None)
            .unwrap();
        let input = BoardPostInput {
            section_id: sec.section.id.clone(),
            kind: PostKind::Notice,
            title: "紧急".into(),
            body: "看这里".into(),
            wish: None,
            why: None,
            evidence: None,
            scope: None,
            ask: None,
            cost: None,
            refs: vec![],
            urgent: true,
            valid_until: None,
            review_by: None,
            supersedes: None,
            reply_to: None,
        };
        let post = board::create_post(&db, &input, &Author::user()).unwrap();
        let n = roster_notifier(&db, &["cet", "er"]);
        let out = n.notify_post(&Author::user(), &post);
        assert_eq!(
            out.as_array().unwrap().len(),
            2,
            "用户发的 urgent 公告全员各 1 封"
        );
        assert_eq!(
            recipients(&db),
            vec![
                "cet@legion.local".to_string(),
                "er@legion.local".to_string()
            ]
        );
    }

    #[test]
    fn notify_post_普通公告不出信() {
        let db = fresh_db();
        let sec = board::create_section(&db, "开发", &["cet".to_string()], None).unwrap();
        let input = BoardPostInput {
            section_id: sec.section.id.clone(),
            kind: PostKind::Notice,
            title: "普通".into(),
            body: "不叫醒".into(),
            wish: None,
            why: None,
            evidence: None,
            scope: None,
            ask: None,
            cost: None,
            refs: vec![],
            urgent: false,
            valid_until: None,
            review_by: None,
            supersedes: None,
            reply_to: None,
        };
        let post = board::create_post(&db, &input, &Author::user()).unwrap();
        let out = roster_notifier(&db, &["cet"]).notify_post(&Author::user(), &post);
        assert!(out.is_null(), "普通公告不发信");
        assert!(recipients(&db).is_empty());
    }

    #[test]
    fn notify_post_编辑后的_urgent_公告_v2_同样发全员() {
        let db = fresh_db();
        let sec = board::create_section(&db, "开发", &["cet".to_string(), "er".to_string()], None)
            .unwrap();
        let input = BoardPostInput {
            section_id: sec.section.id.clone(),
            kind: PostKind::Notice,
            title: "普通".into(),
            body: "一开始不叫醒".into(),
            wish: None,
            why: None,
            evidence: None,
            scope: None,
            ask: None,
            cost: None,
            refs: vec![],
            urgent: false,
            valid_until: None,
            review_by: None,
            supersedes: None,
            reply_to: None,
        };
        let post = board::create_post(&db, &input, &Author::user()).unwrap();
        assert!(recipients(&db).is_empty(), "新建时没勾紧急 ⇒ 不发");

        // 编辑时勾上「紧急」⇒ version +1 + 同一份 notify_post 发全员（除作者）
        let edited = board::edit_notice(
            &db,
            &sec.section.id,
            &post.id,
            &legion_core::domain::board::NoticeEditInput {
                title: "紧急".into(),
                body: "改一版".into(),
                urgent: true,
                valid_until: None,
                review_by: None,
            },
        )
        .unwrap();
        assert_eq!(edited.version, 2, "编辑后升版本");
        let out = roster_notifier(&db, &["cet", "er"]).notify_post(&Author::user(), &edited);
        assert_eq!(
            out.as_array().unwrap().len(),
            2,
            "编辑时勾了紧急 ⇒ 全员各 1 封"
        );
        assert_eq!(
            recipients(&db),
            vec![
                "cet@legion.local".to_string(),
                "er@legion.local".to_string()
            ]
        );

        // 再编辑一次、取消「紧急」⇒ 不发（入口层不会调 notify_post；就算调也不出信）
        let quiet = board::edit_notice(
            &db,
            &sec.section.id,
            &post.id,
            &legion_core::domain::board::NoticeEditInput {
                title: "不紧急了".into(),
                body: "改二版".into(),
                urgent: false,
                valid_until: None,
                review_by: None,
            },
        )
        .unwrap();
        assert_eq!(quiet.version, 3);
        let out = roster_notifier(&db, &["cet", "er"]).notify_post(&Author::user(), &quiet);
        assert!(out.is_null(), "没勾紧急 ⇒ 不发");
    }

    #[test]
    fn notify_reply_用户回复_at_成员_只叫醒被_at_的人() {
        let db = fresh_db();
        let sec = board::create_section(&db, "开发", &["cet".to_string(), "er".to_string()], None)
            .unwrap();
        let input = BoardPostInput {
            section_id: sec.section.id.clone(),
            kind: PostKind::Propose,
            title: "提议".into(),
            body: "正文".into(),
            wish: Some("我想要".into()),
            why: Some("因为".into()),
            evidence: Some(Evidence::Verified),
            scope: None,
            ask: Some("user".into()),
            cost: None,
            refs: vec![],
            urgent: false,
            valid_until: None,
            review_by: None,
            supersedes: None,
            reply_to: None,
        };
        let p = board::create_post(&db, &input, &Author::agent("er")).unwrap();
        let reply =
            board::reply(&db, &sec.section.id, &p.id, "@cet 你看下", &Author::user()).unwrap();
        let (mentions, out) =
            roster_notifier(&db, &["cet", "er"]).notify_reply(&Author::user(), &reply, "user");
        assert_eq!(mentions, vec!["cet".to_string()]);
        assert_eq!(out.len(), 1);
        assert_eq!(recipients(&db), vec!["cet@legion.local".to_string()]);
    }
}
