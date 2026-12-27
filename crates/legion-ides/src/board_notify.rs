//! **部门白板的出站通知**（1:1 传呼）—— P2 工具与 P3 壳 command 层**共用这一份**。
//!
//! # 只有一条叫醒规则（2026-12-27 贴吧化）
//!
//! **正文里 `@` 到谁就叫醒谁** —— 发帖、回复、改公告同一套，**不分 kind**
//! （charter / notice / propose 一样）：
//!
//! | 正文里写了 | 收件人 | 封数 |
//! |---|---|---|
//! | `@<成员 id>` | 被 @ 的成员（每人 1 封） | N |
//! | `@all` | 本部门**每个成员**（**除作者本人**，V4） | 成员数 − 1 |
//! | `@user` | `user@legion.local`（成员表里全是 agent id —— 这是唯一能叫醒煊的口） | 1 |
//! | 一个 `@` 都没有 | 无 | 0 |
//!
//! ⚠️ `@all` 判定**优先于**成员 id 匹配（先验它；就算有个成员恰好叫 `all` 也走全员）。
//! ⚠️ `urgent` 字段已下线 —— 叫醒全员改正文 `@all`。
//!
//! # 为什么单独一个 `pub` 模块（不留在 `board_tool.rs` 私有）
//!
//! P3 的界面（Tauri command）也要发帖 / 回复 —— 那是**人**在界面上写，
//! 走的是 `legion-webui/src-tauri/src/board_cmds.rs`，不是 agent 工具。
//! 叫醒规则只该有一份：抄第二份的那天，界面发的 @ 不叫醒人（或者叫醒错人），
//! 而两条路各自看着都正常。⇒ 抽成这里，工具与 command 都调它。
//!
//! # 三条纪律
//!
//! 1. **失败不拖垮业务**：帖子已经落库了 —— 发不出去写进返回的
//!    `{ to, sent: false, why }`，不返回 `Err`、不 panic（同 `todo_notify::send` 的判据）。
//! 2. **不给自己发**（`from == to`）⇒ `sent: false` + `why`：给自己发只是回声。
//! 3. **出站闸照过**（`OutboundPolicy` + 在册名册）：@ 写成不存在的 id ⇒ 拦下并如实报。
//!
//! ⚠️ **参数里没有 `author_kind` / `author_id`**：作者是 [`Author`]（入口注入）。

use std::sync::Arc;

use serde_json::{json, Value};

use legion_core::board;
use legion_core::db::Db;
use legion_core::domain::board::{Author, AuthorKind, BoardPost, Section, SectionView};
use legion_mail::address::Address;
use legion_mail::outbound::OutboundPolicy;

use crate::todo_notify;

/// 传呼标题里标题被截到多长（太长会被 ad-hoc 截，这里先截好加 `…`）。
const SUBJECT_MAX_CHARS: usize = 60;

/// 一个收件人 → 收件地址：`user` 是保留地址，其余当 agent id。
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

/// 作者自己的 id 口径（跟 `mentioned_members` 的 `me` 对得上：user / agent id）。
fn me_of(author: &Author) -> &str {
    match author.kind {
        AuthorKind::Agent => author.id.as_str(),
        AuthorKind::User => "user",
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

fn push_unique(out: &mut Vec<String>, who: &str) {
    if !out.iter().any(|x| x == who) {
        out.push(who.to_string());
    }
}

/// 从正文里找出被 `@` 到的人（**排除自己**）。
///
/// 判据：`@` 前面不是 id 字符 / `@`（否则是邮箱 `a@cet`），后面紧跟
/// 保留词或成员 id，且之后那个字符不是 id 字符（`@cet请看` 命中，`@cet2` 不命中 `cet`）。
///
/// | 写法 | 结果 |
/// |---|---|
/// | `@<成员 id>` | 那个成员（只认成员 id —— 写在正文里的其他名字不叫醒谁） |
/// | `@all` | 本部门**全体成员**（除自己）—— ⭐ **优先于成员 id 匹配** |
/// | `@user` | `"user"`（`user@legion.local` 的保留地址） |
///
/// **纯函数**（工具 / command 两条路共用同一份解析）。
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
        // ⭐ `@all` 判定优先于成员 id 匹配（先验它；有个成员恰好叫 all 也走全员）
        if let Some(after) = rest.strip_prefix("all") {
            if !after.chars().next().map(is_id_char).unwrap_or(false) {
                for m in members {
                    if !m.is_empty() && m != me {
                        push_unique(&mut out, m);
                    }
                }
                continue;
            }
        }
        // `@user` → user@legion.local（成员表里全是 agent id —— 这是唯一叫醒煊的口）
        if let Some(after) = rest.strip_prefix("user") {
            if !after.chars().next().map(is_id_char).unwrap_or(false) {
                if me != "user" {
                    push_unique(&mut out, "user");
                }
                continue;
            }
        }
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
            push_unique(&mut out, m);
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

    fn section_of(&self, post: &BoardPost) -> Option<SectionView> {
        board::get_section(&self.db, &post.section_id)
            .ok()
            .flatten()
    }

    /// 给这条回复的**父帖**（顶层帖自己 ⇒ `None`）—— 通知里抬出来当上下文。
    fn root_of(&self, post: &BoardPost) -> Option<BoardPost> {
        let pid = post.reply_to.as_deref()?;
        board::post(&self.db, &post.section_id, pid).ok().flatten()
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

    /// 逐人发「有人 @ 了你」。`targets` 里的每个值交给 [`ask_address`] 换算地址。
    fn send_mentions(
        &self,
        author: &Author,
        section: &Section,
        post: &BoardPost,
        targets: &[String],
    ) -> Vec<Value> {
        let Some(from) = address_of_author(author) else {
            return targets
                .iter()
                .map(|who| json!({ "to": who, "sent": false, "why": "作者换算不出合法地址" }))
                .collect();
        };
        let root = self.root_of(post);
        let (subject, body) = self.mention_message(author, section, post, root.as_ref());
        targets
            .iter()
            .map(|who| {
                let Some(to) = ask_address(who) else {
                    return json!({ "to": who, "sent": false, "why": "被 @ 的人换算不出合法地址" });
                };
                self.send_one(&from, &to, subject.clone(), body.clone())
            })
            .collect()
    }

    /// 通知标题 + 正文：顶层帖说「发帖 @ 了你」；回复抬出父帖说「回复并 @ 了你」。
    fn mention_message(
        &self,
        author: &Author,
        section: &Section,
        post: &BoardPost,
        root: Option<&BoardPost>,
    ) -> (String, String) {
        let label = author_label(author);
        match root {
            Some(r) => {
                let subject = subject_with_title(
                    &format!("[部门白板·{}] {} 回复并 @ 了你：", section.name, label),
                    &r.title,
                );
                let body = format!(
                    "{} 在部门白板「{}」的帖「{}」（{}）下回复并 @ 了你。\n\n\
                     回复：{}\n\n\
                     去看全文和上下文：`legion_board_read` id={} 。",
                    label, section.name, r.title, r.id, post.body, r.id
                );
                (subject, body)
            }
            None => {
                let subject = subject_with_title(
                    &format!("[部门白板·{}] {} 发帖并 @ 了你：", section.name, label),
                    &post.title,
                );
                let body = format!(
                    "{} 在部门白板「{}」发了一条帖并 @ 了你。\n\n\
                     帖：{}（{}）\n\n{}\n\n\
                     去看全文和回复：`legion_board_read` id={} 。",
                    label, section.name, post.title, post.id, post.body, post.id
                );
                (subject, body)
            }
        }
    }

    /// 一条**新发**帖的 `@` 通知 —— 返回逐人的 `[{ to, sent, why? }]`；
    /// 正文里一个 `@` 都没有 ⇒ `Null`（不叫醒谁）。
    ///
    /// 工具与 Tauri command（界面）**共用这一份** —— **不分 kind**
    /// （charter / notice / propose 正文里 @ 一样生效）。
    pub fn notify_post(&self, author: &Author, post: &BoardPost) -> Value {
        let Some(sv) = self.section_of(post) else {
            return Value::Null;
        };
        let targets = mentioned_members(&post.body, &sv.members, me_of(author));
        if targets.is_empty() {
            return Value::Null;
        }
        json!(self.send_mentions(author, &sv.section, post, &targets))
    }

    /// 一条 reply 的 `@` 通知 —— 返回 `(被 @ 到的人, 逐人结果)`。
    pub fn notify_reply(&self, author: &Author, reply: &BoardPost) -> (Vec<String>, Vec<Value>) {
        let Some(sv) = self.section_of(reply) else {
            return (Vec::new(), Vec::new());
        };
        let targets = mentioned_members(&reply.body, &sv.members, me_of(author));
        if targets.is_empty() {
            return (targets, Vec::new());
        }
        let out = self.send_mentions(author, &sv.section, reply, &targets);
        (targets, out)
    }

    /// 编辑一条公告之后：只叫醒**新加进来**的 `@`（老正文里已经有过的 @ 不再吵一遍）。
    ///
    /// 返回逐人结果；没有新的 @ ⇒ `Null`。
    pub fn notify_post_edit(&self, author: &Author, old_body: &str, post: &BoardPost) -> Value {
        let Some(sv) = self.section_of(post) else {
            return Value::Null;
        };
        let me = me_of(author);
        let old = mentioned_members(old_body, &sv.members, me);
        let fresh: Vec<String> = mentioned_members(&post.body, &sv.members, me)
            .into_iter()
            .filter(|t| !old.contains(t))
            .collect();
        if fresh.is_empty() {
            return Value::Null;
        }
        json!(self.send_mentions(author, &sv.section, post, &fresh))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::board::{BoardPostInput, PostKind};

    fn members_of(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn mention_解析_只认成员_id_和边界() {
        let members = members_of(&["cet", "er", "erin"]);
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
    fn mention_at_all_展开成全体成员_除自己() {
        let members = members_of(&["cet", "er", "xiao"]);
        let m = |body: &str| mentioned_members(body, &members, "cet");
        assert_eq!(m("@all 开会"), vec!["er", "xiao"], "全员除自己");
        assert_eq!(
            m("@all @er"),
            vec!["er", "xiao"],
            "去重：@er 已包含在全员里"
        );
        assert!(m("@all 我自己").contains(&"xiao".to_string()));
        assert!(m("@all2 不算").is_empty(), "@all2 不算");
        // 作者是 user 时「自己」= user（@all 不会把 user 加进来）
        assert_eq!(
            mentioned_members("@all 看下", &members, "user"),
            vec!["cet", "er", "xiao"]
        );
    }

    #[test]
    fn mention_at_user_给_user_保留地址() {
        let members = members_of(&["cet", "er"]);
        assert_eq!(
            mentioned_members("@user 请拍板", &members, "cet"),
            vec!["user"]
        );
        assert_eq!(
            mentioned_members("@user 看下 @er", &members, "cet"),
            vec!["user", "er"]
        );
        assert!(
            mentioned_members("@user 我自己", &members, "user").is_empty(),
            "user 自己 @ 自己不算"
        );
        assert!(mentioned_members("@user2 不算", &members, "cet").is_empty());
        assert_eq!(
            ask_address("user").unwrap().to_string(),
            "user@legion.local",
            "@user 走的就是这个保留地址"
        );
    }

    #[test]
    fn mention_at_all_优先于成员_id_all() {
        // 就算真有个成员恰好叫 all：@all 仍按「全员」展开，不是只叫醒他
        let members = members_of(&["all", "cet", "er"]);
        let got = mentioned_members("@all 看下", &members, "cet");
        assert_eq!(got, vec!["all", "er"], "全员（除 cet），不是只 all");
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

    fn input(sid: &str, kind: PostKind, title: &str, body: &str) -> BoardPostInput {
        BoardPostInput {
            section_id: sid.to_string(),
            kind,
            title: title.to_string(),
            body: body.to_string(),
            valid_until: None,
            review_by: None,
            supersedes: None,
            reply_to: None,
        }
    }

    #[test]
    fn notify_post_公告正文_at_all_全员都收到_不分_kind() {
        let db = fresh_db();
        let sec = board::create_section(&db, "开发", &members_of(&["cet", "er"]), None).unwrap();
        let post = board::create_post(
            &db,
            &input(&sec.section.id, PostKind::Notice, "紧急", "@all 看这里"),
            &Author::user(),
        )
        .unwrap();
        let n = roster_notifier(&db, &["cet", "er"]);
        let out = n.notify_post(&Author::user(), &post);
        assert_eq!(
            out.as_array().unwrap().len(),
            2,
            "公告正文 @all ⇒ 全员各 1 封"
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
    fn notify_post_agent_发帖_at_all_除作者本人() {
        let db = fresh_db();
        let sec =
            board::create_section(&db, "开发", &members_of(&["cet", "er", "xiao"]), None).unwrap();
        let post = board::create_post(
            &db,
            &input(&sec.section.id, PostKind::Propose, "帖", "@all 看下"),
            &Author::agent("cet"),
        )
        .unwrap();
        let n = roster_notifier(&db, &["cet", "er", "xiao"]);
        let out = n.notify_post(&Author::agent("cet"), &post);
        assert_eq!(out.as_array().unwrap().len(), 2, "成员数 − 1");
        assert_eq!(
            recipients(&db),
            vec![
                "er@legion.local".to_string(),
                "xiao@legion.local".to_string()
            ],
            "作者 cet 除外"
        );
    }

    #[test]
    fn notify_post_正文没写_at_就不出信() {
        let db = fresh_db();
        let sec = board::create_section(&db, "开发", &members_of(&["cet"]), None).unwrap();
        let post = board::create_post(
            &db,
            &input(&sec.section.id, PostKind::Notice, "普通", "不叫醒"),
            &Author::user(),
        )
        .unwrap();
        let out = roster_notifier(&db, &["cet"]).notify_post(&Author::user(), &post);
        assert!(out.is_null(), "没有 @ ⇒ 不发信");
        assert!(recipients(&db).is_empty());
    }

    #[test]
    fn notify_post_章程正文_at_也生效() {
        let db = fresh_db();
        let sec = board::create_section(&db, "开发", &members_of(&["cet", "er"]), None).unwrap();
        let post = board::create_post(
            &db,
            &input(&sec.section.id, PostKind::Charter, "章程", "@er 你负责这章"),
            &Author::user(),
        )
        .unwrap();
        let out = roster_notifier(&db, &["cet", "er"]).notify_post(&Author::user(), &post);
        assert_eq!(out.as_array().unwrap().len(), 1, "charter 正文 @ 也生效");
        assert_eq!(recipients(&db), vec!["er@legion.local".to_string()]);
    }

    #[test]
    fn notify_post_edit_只叫醒新加进来的_at() {
        let db = fresh_db();
        let sec = board::create_section(&db, "开发", &members_of(&["cet", "er"]), None).unwrap();
        let post = board::create_post(
            &db,
            &input(&sec.section.id, PostKind::Notice, "公告", "@cet 先看一眼"),
            &Author::user(),
        )
        .unwrap();
        let n = roster_notifier(&db, &["cet", "er"]);
        // 老正文里 @ 过 cet，改版还是只 @ cet ⇒ 不再吵 cet 一遍
        let out = n.notify_post_edit(&Author::user(), &post.body, &post);
        assert!(out.is_null(), "没有新的 @ ⇒ 不发");
        assert!(recipients(&db).is_empty());

        // 新加了一个 @er ⇒ 只叫醒 er
        let edited = board::edit_notice(
            &db,
            &sec.section.id,
            &post.id,
            &legion_core::domain::board::NoticeEditInput {
                title: "公告".into(),
                body: "@cet @er 你们都看下".into(),
                valid_until: None,
                review_by: None,
            },
        )
        .unwrap();
        let out = n.notify_post_edit(&Author::user(), &post.body, &edited);
        assert_eq!(out.as_array().unwrap().len(), 1, "只叫醒新加的 er");
        assert_eq!(recipients(&db), vec!["er@legion.local".to_string()]);
    }

    #[test]
    fn notify_reply_用户回复_at_成员_只叫醒被_at_的人() {
        let db = fresh_db();
        let sec = board::create_section(&db, "开发", &members_of(&["cet", "er"]), None).unwrap();
        let p = board::create_post(
            &db,
            &input(&sec.section.id, PostKind::Propose, "帖", "正文"),
            &Author::agent("er"),
        )
        .unwrap();
        let reply =
            board::reply(&db, &sec.section.id, &p.id, "@cet 你看下", &Author::user()).unwrap();
        let (mentions, out) =
            roster_notifier(&db, &["cet", "er"]).notify_reply(&Author::user(), &reply);
        assert_eq!(mentions, vec!["cet".to_string()]);
        assert_eq!(out.len(), 1);
        assert_eq!(recipients(&db), vec!["cet@legion.local".to_string()]);
    }

    #[test]
    fn notify_reply_回复_at_all_也展开全员且带父帖上下文() {
        let db = fresh_db();
        let sec =
            board::create_section(&db, "开发", &members_of(&["cet", "er", "xiao"]), None).unwrap();
        let p = board::create_post(
            &db,
            &input(&sec.section.id, PostKind::Propose, "原帖标题", "正文"),
            &Author::agent("er"),
        )
        .unwrap();
        let reply = board::reply(
            &db,
            &sec.section.id,
            &p.id,
            "@all 都来评一句",
            &Author::agent("cet"),
        )
        .unwrap();
        let n = roster_notifier(&db, &["cet", "er", "xiao"]);
        let (mentions, out) = n.notify_reply(&Author::agent("cet"), &reply);
        assert_eq!(mentions, vec!["er".to_string(), "xiao".to_string()]);
        assert_eq!(out.len(), 2);
        assert_eq!(
            recipients(&db),
            vec![
                "er@legion.local".to_string(),
                "xiao@legion.local".to_string()
            ]
        );
        // 传呼正文抬出父帖标题 + id（能回去读上下文）
        let body: String = db
            .with(|c| {
                let b: String =
                    c.query_row("SELECT body_text FROM mail_message LIMIT 1", [], |r| {
                        r.get(0)
                    })?;
                Ok(b)
            })
            .unwrap();
        assert!(body.contains("原帖标题"), "{body}");
        assert!(body.contains(&p.id), "{body}");
    }

    #[test]
    fn notify_reply_回复_at_user_叫醒_user() {
        let db = fresh_db();
        let sec = board::create_section(&db, "开发", &members_of(&["cet", "er"]), None).unwrap();
        let p = board::create_post(
            &db,
            &input(&sec.section.id, PostKind::Propose, "帖", "正文"),
            &Author::agent("cet"),
        )
        .unwrap();
        let reply = board::reply(
            &db,
            &sec.section.id,
            &p.id,
            "@user 请拍板",
            &Author::agent("cet"),
        )
        .unwrap();
        let (mentions, out) =
            roster_notifier(&db, &["cet", "er"]).notify_reply(&Author::agent("cet"), &reply);
        assert_eq!(mentions, vec!["user".to_string()]);
        assert_eq!(out.len(), 1);
        assert_eq!(recipients(&db), vec!["user@legion.local".to_string()]);
    }
}
