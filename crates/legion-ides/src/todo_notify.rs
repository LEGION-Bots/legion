//! 待办的**派活通知** —— 一次写入之后，把「变了什么」递给该知道的人。
//!
//! # 它跟 `todo_notifier` 是两件事，别合并
//!
//! | | `todo_tool::TodoNotifier` | 这里 |
//! |---|---|---|
//! | 通知谁 | **开着的界面**（本机、当前会话） | **具体的人**（别的 agent / 用户本人） |
//! | 靠什么 | 一条 Tauri 事件（`domain:changed`） | 传呼中心的一封信 |
//! | agent 不在会话里 | 收不到（事件是窗内的） | **会收到**（信会叫醒它） |
//!
//! 后者才是阶段四补的那一半。`#1355` 解决的是「A 改了、**A 的用户**看得见」；
//! 这里解决的是「A 把活派给了 B，**B 得知道**」。
//!
//! # 判据全在 core，这里只做四件事
//!
//! ```text
//! core::todo::notify_enabled  →  总闸：用户关了通知就一个字都不发（省 token）
//!        ↓
//! core::todo::notice_for      →  该通知谁 + 变了什么（全仓唯一判据）
//!        ↓
//! 这里                         ① 身份串 → 地址
//!                              ② 渲染 subject / body
//!                              ③ 调 post()
//! ```
//!
//! ⚠️ **不在这里判「该不该发」**。那件事一旦两处都判，agent 那条路和用户那条路
//! 迟早分叉 —— 而那正是「同一件事两个真相」的经典形状。
//! ⓪ 那道总闸也不在这里判：开没开是 core 仓储里读出来的一个 bool，这里只照着
//! 做。开关是全局偏好（省 token），不是「这次变化值不值得发」的业务判据。
//!
//! # 失败不抛
//!
//! 跟 [`crate::todo_tool::TodoNotifier`] 同一条判据：数据**已经**在库里了，
//! 通知是副作用；这里返回错误只会让 agent 得出「我的操作失败了」这个**错**结论。
//! 但也别吞得无声无息 —— 每一处失败都 `eprintln!`。
//!
//! # ⚠️ 这条路上的 hop 链是断的
//!
//! 发信一律用 [`PostOrigin::Fresh`]（链根）。理由：todo 执行体手里**没有**
//! 本轮的 `turn_origin`（它根本不在 `TodoCtx` 里）。
//!
//! 后果：A 被叫醒 → 改了 todo 派给 B → B 被叫醒 → … 这条链在 `hop` 上
//! 看起来永远是一封新信。**防回声震荡的 hop 硬门在这条路上不成立。**
//!
//! 要真接上得给 `TodoCtx` 加 `turn_origin`，是另一单的活。现在这条缺口
//! 写在 `docs/design.md` 十七-4.1「还挡不住什么」那张表里。

use legion_core::db::Db;
use legion_core::domain::todo::{
    assignee_agent_name, notice_for, ChangedField, TodoItem, ASSIGNEE_USER,
};
use legion_mail::address::{Address, Channel};
use legion_mail::outbound::OutboundPolicy;
use legion_mail::post::{
    post, BodyStorage, Direction, NewMessage, NewRecipient, PostError, PostOrigin,
};

/// subject 里放得下多少字。
///
/// 40 是**字符**不是字节（`chars().count()`）—— 中文内容按字节截会截在
/// 一个字的中间，`String::from_utf8` 直接炸（这里不会炸，因为用的是
/// `chars()`，但 memset 一个「按字节截」的实现就会）。
pub const SUBJECT_MAX_CHARS: usize = 40;

/// subject 的前缀 —— **只有一种事件语义**。
///
/// 煊 2026-12-04 拍：「标题含事件语义，比如 `[变更]`，**一个变更就够了，
/// 不用划分各种语义**」。
///
/// 所以「派活」不另起一个 `[派活]` —— 它本来就是 `changed` 里
/// `assignee: null → agent:t1` 这一条，落在同一个形状里。
pub const SUBJECT_PREFIX: &str = "[变更]";

/// 身份串 → 投递地址。算不出来 = `None`（不猜）。
///
/// | 身份 | 地址 |
/// |---|---|
/// | `"user"` | `user@legion.local` |
/// | `"agent:t1"` | `t1@legion.local` |
/// | `"agent:"` / `"阿呆"` / `""` | `None` |
///
/// ⚠️ 用户那个是**保留地址**（[`Channel::USER_LOCAL_PART`]）——
/// 它背后没有 profile 目录，泵投不到它，但它的信落库即送达。
pub fn address_of(identity: &str) -> Option<Address> {
    let local = if identity == ASSIGNEE_USER {
        Channel::USER_LOCAL_PART.to_string()
    } else {
        let name = assignee_agent_name(identity)?;
        // ⚠️ `agent:` 后面是空的 ⇒ 拼出来是 `@legion.local`，`Address::parse`
        //    会报 EmptyLocalPart。先拦住，别让解析器报一个看着像「地址写坏了」的错。
        if name.is_empty() {
            return None;
        }
        name.to_string()
    };
    Address::parse(&format!("{local}@{}", Channel::LEGION_DOMAIN)).ok()
}

/// `[变更] <标题前 40 字>`
pub fn render_subject(item: &TodoItem) -> String {
    let head: String = item.content.chars().take(SUBJECT_MAX_CHARS).collect();
    let truncated = item.content.chars().count() > SUBJECT_MAX_CHARS;
    format!(
        "{SUBJECT_PREFIX} {head}{}",
        if truncated { "…" } else { "" }
    )
}

/// 一个 `Value` 怎么给 agent 看。
///
/// ⚠️ **不能一律 `as_str()`**：`changed` 里 `notes` 报的是**条数**（数字）、
/// `content` 报字符串、`tags` 报数组。同一封信里同一个字段两种类型 ——
/// 一律 `as_str()` 会把数字和数组变成 `None`，然后正文里出现一片空白。
fn render_value(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "空".to_string(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Array(a) => {
            if a.is_empty() {
                "[]".to_string()
            } else {
                a.iter().map(render_value).collect::<Vec<_>>().join(", ")
            }
        }
        other => other.to_string(),
    }
}

/// 正文 —— **只报什么变了，不抄 notes 正文**。
///
/// 煊 2026-12-04：「信件只投标题、摘要；notes 不需要 —— 这玩意儿就是纯通知，
/// 让 agent 自己去查 todo 正文，**渐进式披露**。」
///
/// 所以最后那行「去 XX 看正文」不是客套话，它是这个设计的落点：
/// 信只负责让人**知道有变化**，细节留在源头。
pub fn render_body(item: &TodoItem, changed: &[ChangedField]) -> String {
    let mut out = format!("todo {} 有变化：\n", item.id);
    for c in changed {
        out.push_str(&format!(
            "· {}: {} → {}\n",
            c.field,
            render_value(&c.from),
            render_value(&c.to)
        ));
    }
    out.push_str("\n去 `legion_todo_my` 或 `legion_todo_list` 看正文。");
    out
}

/// 出站闸 —— 跟 `send_msg` 同一把（域内在册校验，#1182）。
///
/// # 为什么这里也要过闸
///
/// 收件人来自 `todo_item.assignee`，那个列只经过**格式**校验
/// （`agent:` 前缀对不对），不保证那个人存在。`agent:adia`（打错一个字母）
/// 能落库，然后这封信会落到一个永远投不出去的地址上，
/// 每分钟重试一次直到 attempts 上限 —— 而发信这一侧什么都看不见。
///
/// ⚠️ `user@legion.local` 会被放行（保留地址），那是
/// [`Address::is_human`] + `OutboundPolicy::check_local_roster` 一起守的。
fn policy() -> OutboundPolicy {
    OutboundPolicy::safe_default().with_local_roster(crate::mail_tool::default_local_roster())
}

/// 发一封信。**所有失败都返回 `Err`，由 [`notify`] 吞掉并留痕。**
pub fn send(
    db: &Db,
    from: &Address,
    to: &[Address],
    subject: String,
    body: String,
) -> Result<(), PostError> {
    let mut msg = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        from.clone(),
        subject,
    );
    // 出站 ⇒ 我们自己就是源头 ⇒ 正文必须 inline（`post::validate` 会兜底）
    msg.direction = Direction::Out;
    msg.body_text = Some(body);
    msg.body_storage = BodyStorage::Inline;
    // ⭐ 知会，不是请求 —— 收件人不欠这封信一个回复
    msg.expects_reply = false;
    // ⚠️ 见文件头「hop 链是断的」
    msg.origin = PostOrigin::Fresh;
    msg.recipients = to.iter().map(|a| NewRecipient::to(a.clone())).collect();

    post(db, msg).map(|_| ())
}

/// ⭐ **用户主动摇铃：叫这条 todo 的 assignee 来看**（#1474）。
///
/// 跟 [`notify`] 的区别 —— 两者都发信，但语义完全不同：
///
/// | | `notify`（自动） | `ring`（主动） |
/// |---|---|---|
/// | 触发 | 字段变化 | 用户在详情面板点铃铛 |
/// | 判据 | `notice_for` + 总闸 | **不看总闸、不看变化** |
/// | 收件人 | 判据算出的（author/assignee） | **只有 assignee** |
///
/// ## 为什么不看总闸
///
/// 12-04 那道 `notify_enabled` 省 token 开关管的是「字段变了自动发」。
/// 铃铛是用户**此刻显式点的**——他已经决定要叫人，就别让一个关自动通知的
/// 偏好把他这次主动动作吞掉。两件事，不共用开关。
///
/// ## 收件人只有 assignee
///
/// 煊 2026-12-11 拍：改需求 / 反馈是给**干活的人**（assignee），不是给 author。
/// `user` / 未指派都不发（前端会置灰，这里也兜底，防绕过界面直接调 command）。
///
/// ## 失败**要返回**
///
/// 跟 [`notify`] 的「失败不抛」相反：用户点了铃铛在等结果，发不出去得让他知道。
/// 这是「对人画的」路径（跟 `send_msg` 同类），不是静默副作用。
/// 纯判据：这条 todo 该不该摇铃、发给谁、subject/body 是什么。
///
/// ⚠️ 不碰 policy、不碰 DB —— 所以测试能直接验（不用在测试里造 agent profile）。
/// 「不在册要拦」由 `ring` 里的出站闸负责，那把闸自己的测试在 `legion-mail`。
fn compose_ring(
    item: &TodoItem,
    actor: &str,
) -> Result<(Address, Address, String, String), String> {
    let assignee = item.assignee.as_deref().unwrap_or("");
    // 只通知 agent:xxx；user / 空 / 打错的都挡在这（跟前端置灰一致）。
    let Some(name) = assignee_agent_name(assignee) else {
        return Err("这条 todo 没有指派给伙伴，没法通知".to_string());
    };
    if name.is_empty() {
        return Err("这条 todo 的指派人是空的，没法通知".to_string());
    }
    let to = address_of(assignee).ok_or_else(|| format!("指派人 {assignee:?} 换算不出地址"))?;
    let from = address_of(actor).ok_or_else(|| format!("发件人身份 {actor:?} 换算不出地址"))?;
    let subject = format!("[来看] {}", {
        let head: String = item.content.chars().take(SUBJECT_MAX_CHARS).collect();
        let truncated = item.content.chars().count() > SUBJECT_MAX_CHARS;
        format!("{head}{}", if truncated { "…" } else { "" })
    });
    // 只报定位（哪条 todo），不抄 notes —— 守 12-04 渐进式披露。
    let body = format!(
        "用户请你来看这条 todo：{}（{}）\n\n去 `legion_todo_my` 或 `legion_todo_list` 看正文。",
        item.content, item.id
    );
    Ok((from, to, subject, body))
}

pub fn ring(db: &Db, item: &TodoItem, actor: &str) -> Result<(), String> {
    ring_with_policy(db, item, actor, policy())
}

/// 可注入 policy 的内部版 —— 给测试造固定 roster（不读磁盘 profile，判据稳定）。
/// 跟 `LegionSendMsgTool::with_local_roster` 同一条理由：
/// 别让测试依赖「这台机器上恰好有没有 adai 这个 profile」这种环境事实。
fn ring_with_policy(
    db: &Db,
    item: &TodoItem,
    actor: &str,
    pol: OutboundPolicy,
) -> Result<(), String> {
    let (from, to, subject, body) = compose_ring(item, actor)?;
    // 出站闸：防止 `agent:adia` 这种打错的落到投不出去的地址。
    pol.check(&to).map_err(|e| format!("通知发不出去：{e}"))?;
    send(db, &from, &[to], subject, body).map_err(|e| e.to_string())
}

/// ⭐ **一次写入之后该做的全部通知动作。**
///
/// 调用点（5 条写工具 + 3 个前端 IPC 命令）只需要这一行，判据不重复。
///
/// 它永远不 panic、永远不返回错误 —— 见文件头「失败不抛」。
pub fn notify(db: &Db, before: Option<&TodoItem>, after: &TodoItem, actor: &str) {
    // ⓪ 总闸：用户为了省 token 关了自动通知 ⇒ 一个字都不发，连判据都不跑。
    //    ⚠️ 关的是**传呼中心发信**（叫醒人 / agent），不是本机面板刷新的
    //    `TodoNotifier` —— 那个停了用户自己改完待办界面不动，是添堵不是省 token。
    //    `notify_enabled` 读不到 = 开（fail-open），老库升级不改变行为。
    if !legion_core::todo::notify_enabled(db) {
        return;
    }

    // ① 该不该发、发给谁 —— 判据在 core
    let Some(notice) = notice_for(before, after, actor) else {
        return;
    };

    // ② 发件人：算不出来就没法发（不该发生 —— actor 来自 scope 或写死的 "user"）
    let Some(from) = address_of(actor) else {
        eprintln!("[todo] 通知没发出去：发件人身份 {actor:?} 换算不出地址（这不该发生）");
        return;
    };

    // ③ 过闸。⚠️ **过滤而不是整封拒** ——
    //
    //    跟 `send_msg` 的判据不一样，那是对**人**画的：发信人看得见报错，
    //    整封拒才不会被误当成「发成功了」。
    //    这里是系统自动发，没人在等报错 ⇒ 让能收的人收到，让收不到的那个留下痕。
    let pol = policy();
    let mut kept: Vec<Address> = Vec::new();
    for who in &notice.recipients {
        let Some(addr) = address_of(who) else {
            eprintln!("[todo] 通知漏掉 {who:?}：身份换算不出地址（库里那列形态不对）");
            continue;
        };
        match pol.check(&addr) {
            Ok(()) => kept.push(addr),
            Err(e) => {
                eprintln!("[todo] 通知漏掉 {addr}：{e}（名字写错 / 那个人已经不在了）");
            }
        }
    }
    if kept.is_empty() {
        return;
    }

    // ④ 发
    let subject = render_subject(after);
    let body = render_body(after, &notice.changed);
    if let Err(e) = send(db, &from, &kept, subject, body) {
        // ⚠️ 这条**不能**让工具的调用失败（数据已经写进库了）。
        //    但要留痕：这是「派活通知没发出去」的唯一线索。
        eprintln!("[todo] 通知落库失败（数据没丢，只是这封信没发出去）：{e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::todo::{TodoNote, TodoStatus, ASSIGNEE_USER};
    use legion_mail::outbound::OutboundPolicy;
    use legion_mail::schema::migrate;
    use std::collections::BTreeSet;
    use std::sync::Arc;

    fn fresh() -> Arc<Db> {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        // 通知总闸要读 todo_setting 表（todo module 的迁移账本，跟 mail 各自记版本）
        legion_core::todo::migrate(&db).unwrap();
        Arc::new(db)
    }

    fn item(assignee: Option<&str>, created_by: &str) -> TodoItem {
        TodoItem {
            id: "t18edbc".into(),
            list_id: None,
            content: "写文档".into(),
            notes: vec![],
            tags: vec![],
            status: TodoStatus::Pending,
            starred: false,
            assignee: assignee.map(str::to_string),
            due_at: None,
            my_day_at: None,
            completed_at: None,
            approved_at: None,
            created_by: created_by.into(),
            created_at: "2026-12-04T00:00:00Z".into(),
            updated_at: "2026-12-04T00:00:00Z".into(),
            sort_order: 0,
            list_name: None,
            group_name: None,
        }
    }

    fn count(db: &Db, sql: &str) -> i64 {
        db.with(|c| Ok(c.query_row(sql, [], |r| r.get(0))?))
            .unwrap()
    }

    /// 造一份固定名单（不读磁盘），让端到端发信测试的判据不依赖环境。
    fn policy_with_roster(names: &[&str]) -> OutboundPolicy {
        let set: BTreeSet<String> = names.iter().map(|s| s.to_string()).collect();
        OutboundPolicy::safe_default().with_local_roster(Arc::new(move || Ok(set.clone())))
    }

    /// ⭐ 身份 → 地址那张表。
    #[test]
    fn identity_maps_to_the_expected_address() {
        assert_eq!(
            address_of(ASSIGNEE_USER).unwrap().to_string(),
            "user@legion.local"
        );
        assert_eq!(
            address_of("agent:adai").unwrap().to_string(),
            "adai@legion.local"
        );

        for bad in ["", "阿呆", "agent:", "agent"] {
            assert!(address_of(bad).is_none(), "{bad:?} 不该换算出一个地址");
        }
    }

    /// 用户那个是**保留地址**，不是普通 agent。
    ///
    /// 这条盯的是「`address_of` 跟 `is_human` 别各写一份」：
    /// 换算出来的地址必须自己认得自己是个人。
    #[test]
    fn the_user_address_knows_it_is_a_human() {
        let a = address_of(ASSIGNEE_USER).unwrap();
        assert!(a.is_human(), "user@legion.local 必须是保留地址");
        assert!(!address_of("agent:adai").unwrap().is_human());
    }

    /// subject：截断按**字符**算，不是字节。
    #[test]
    fn subject_is_truncated_by_chars_not_bytes() {
        let mut it = item(None, "user");
        it.content = "一".repeat(SUBJECT_MAX_CHARS + 10);
        let s = render_subject(&it);
        assert!(s.starts_with(SUBJECT_PREFIX));
        assert!(s.ends_with('…'), "超长了要有省略号：{s}");
        // 前缀 + 空格 + 40 字 + 省略号
        assert_eq!(
            s.chars().count(),
            SUBJECT_PREFIX.chars().count() + 1 + SUBJECT_MAX_CHARS + 1
        );

        // 刚好 40 不该有省略号 —— 边界上「多一个字」和「正好用完」要能分开
        it.content = "一".repeat(SUBJECT_MAX_CHARS);
        assert!(!render_subject(&it).ends_with('…'));
    }

    /// ⚠️ 正文渲染要能吃下**同一个信封里不同的类型**。
    ///
    /// `notes` 报数字、`content` 报字符串、`tags` 报数组。
    /// 一律 `as_str()` 的实现会把后两种变成空白 —— 而空白在界面/正文里
    /// 跟「没变」长得一样。
    #[test]
    fn body_renders_numbers_strings_and_arrays() {
        let it = item(Some("agent:t1"), "user");
        let changed = vec![
            ChangedField {
                field: "notes".into(),
                from: serde_json::json!(1),
                to: serde_json::json!(2),
            },
            ChangedField {
                field: "content".into(),
                from: serde_json::json!("旧"),
                to: serde_json::json!("新"),
            },
            ChangedField {
                field: "assignee".into(),
                from: serde_json::Value::Null,
                to: serde_json::json!("agent:t1"),
            },
            ChangedField {
                field: "tags".into(),
                from: serde_json::json!([]),
                to: serde_json::json!(["上线", "验证"]),
            },
        ];
        let body = render_body(&it, &changed);

        assert!(body.contains("notes: 1 → 2"), "数字要原样出现：{body}");
        assert!(
            body.contains("content: 旧 → 新"),
            "字符串要原样出现：{body}"
        );
        assert!(
            body.contains("assignee: 空 → agent:t1"),
            "null 要显式说「空」，不是留白：{body}"
        );
        assert!(body.contains("[] → 上线, 验证"), "数组要展开：{body}");
        assert!(
            body.contains("legion_todo_my"),
            "必须告诉 agent 正文去哪看 —— 渐进式披露的落点：{body}"
        );
    }

    /// ⭐⭐ 端到端：agent 把活派给人 → 库里真有一封信，收件人是那个人。
    #[test]
    fn assigning_to_a_user_lands_a_real_letter() {
        let db = fresh();
        let before = item(None, "agent:adai");
        let mut after = item(Some(ASSIGNEE_USER), "agent:adai");
        after.status = TodoStatus::Doing;

        notify(&db, Some(&before), &after, "agent:adai");

        assert_eq!(
            count(&db, "SELECT count(*) FROM mail_message"),
            1,
            "应该有一封信"
        );
        assert_eq!(count(&db, "SELECT count(*) FROM mail_recipient"), 1);

        // 收件人是 user，而且是**终态**（人不需要被泵叫醒）
        db.with(|c| {
            let (addr, state): (String, String) =
                c.query_row("SELECT addr, state FROM mail_recipient", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            assert_eq!(addr, "user@legion.local");
            assert_eq!(state, "delivered", "人的信落库即终态");
            Ok(())
        })
        .unwrap();

        // 发件人是派活的那个 agent
        db.with(|c| {
            let from: String =
                c.query_row("SELECT from_addr FROM mail_message", [], |r| r.get(0))?;
            assert_eq!(from, "adai@legion.local");
            Ok(())
        })
        .unwrap();
    }

    /// ⭐⭐ **总闸关了 ⇒ 原本会发信的改动也一封信都不发**（省 token 的那道开关）。
    ///
    /// 这条钉的是「关了之后**用户和 agent 两条路都不发**」里 agent 那条：
    /// `notify()` 是所有写入口的汇合点，总闸拦在这一层，两个入口一起停。
    #[test]
    fn notify_off_sends_nothing_even_for_a_real_change() {
        let db = fresh();
        // 先把总闸关掉。
        legion_core::todo::set_notify_enabled(&db, false).unwrap();

        // 这个改动在总闸开着时**一定会发信**（派给用户、actor 是 agent）
        let before = item(None, "agent:adai");
        let mut after = item(Some(ASSIGNEE_USER), "agent:adai");
        after.status = TodoStatus::Doing;
        notify(&db, Some(&before), &after, "agent:adai");

        assert_eq!(
            count(&db, "SELECT count(*) FROM mail_message"),
            0,
            "总闸关了 ⇒ 一个字都不发"
        );
    }

    /// 总闸重开后恢复发信 —— 关/开这一对不能只做了一半（关了再也开不回来）。
    #[test]
    fn notify_on_again_restores_sending() {
        let db = fresh();
        legion_core::todo::set_notify_enabled(&db, false).unwrap();
        legion_core::todo::set_notify_enabled(&db, true).unwrap();

        let before = item(None, "agent:adai");
        let mut after = item(Some(ASSIGNEE_USER), "agent:adai");
        after.status = TodoStatus::Doing;
        notify(&db, Some(&before), &after, "agent:adai");

        assert_eq!(count(&db, "SELECT count(*) FROM mail_message"), 1);
    }

    /// ⚠️ **自己改自己名的活 ⇒ 一封信都不发。**
    ///
    /// 这条守的是「不吵」：agent 干活时改待办是高频动作，
    /// 每次给自己发一封信等于把传呼中心变成一个日志表。
    #[test]
    fn acting_on_your_own_item_sends_nothing() {
        let db = fresh();
        let before = item(Some("agent:adai"), "agent:adai");
        let mut after = before.clone();
        after.status = TodoStatus::Done;

        notify(&db, Some(&before), &after, "agent:adai");

        assert_eq!(
            count(&db, "SELECT count(*) FROM mail_message"),
            0,
            "自己改自己的不该发信"
        );
    }

    /// ⚠️ **幂等写入（什么都没变）也不发。**
    ///
    /// `claim` 有一条「已经是你在做」的幂等成功路径 —— 它返回 `Updated`，
    /// 但 `changed` 是空数组。按 `changed` 判而不是按「调用成功」判，
    /// 才不会在那条路径上凭空造一封信。
    #[test]
    fn idempotent_write_sends_nothing() {
        let db = fresh();
        let it = item(Some("agent:t1"), "user");
        notify(&db, Some(&it), &it, "agent:adai");
        assert_eq!(count(&db, "SELECT count(*) FROM mail_message"), 0);
    }

    /// ⚠️ **不在册的收件人被漏掉，但别人照收，而且留痕。**
    ///
    /// `agent:adia_not_a_real_profile`（打错名字 / 那个 agent 已经不在了）
    /// 能落库（格式合法），但泵投不到它 —— 发出去就是一封永远投不出去的信。
    ///
    /// 判据：**不整封拒**（那样 user 也收不到），而是漏掉这一个。
    /// 另一半 —— 「漏掉这件事要留痕」 —— 只能靠日志，测试验不了 `eprintln!`，
    /// 所以这里钉的是「信发了、收件人只有 user」。
    ///
    /// ⚠️ **`actor` 必须是 adai，不能是 user** —— 写成 `user` 的话
    /// `created_by` 也是 `user`，user 会被「不通知自己」那一条正确排除掉，
    /// 这条测试就变成了在验「一封信都没发」（第一版就是这么错的）。
    #[test]
    fn a_nonexistent_agent_is_dropped_while_the_human_still_gets_it() {
        let db = fresh();
        let mut before = item(None, "user");
        before.content = "旧".into();
        let mut after = item(Some("agent:adia_not_a_real_profile"), "user");
        after.content = "新".into();

        // adai 动手改了一条 user 记的活，并把它派给一个不存在的名字
        notify(&db, Some(&before), &after, "agent:adai");

        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM mail_recipient WHERE addr = 'user@legion.local'"
            ),
            1,
            "user 该收到：他建的活被别人动了"
        );
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM mail_recipient WHERE addr LIKE 'adia%'"
            ),
            0,
            "不存在的 agent 不该落一封永远投不出去的信"
        );
    }

    // ────────────── ring（用户主动摇铃，#1474）──────────────

    /// 摇铃发给 assignee，发件人是用户，subject 带 [来看]、不抄 notes。
    /// 用纯判据验（不依赖测试机上有 adai 这个 profile —— 那是环境事实，不是判据）。
    #[test]
    fn ring_notifies_the_assignee_from_the_user() {
        let mut it = item(Some("agent:adai"), "user");
        it.content = "合页总图改了".into();
        it.notes = vec![TodoNote {
            id: "n1".into(),
            item_id: it.id.clone(),
            body: "这是一段绝不能出现在信里的笔记正文".into(),
            author: "user".into(),
            created_at: "2026-12-11T00:00:00Z".into(),
            sort_order: 0,
        }];

        let (from, to, subject, body) = compose_ring(&it, ASSIGNEE_USER).unwrap();
        assert_eq!(
            from.to_string(),
            "user@legion.local",
            "用户点的铃铛，发件人是用户"
        );
        assert_eq!(to.to_string(), "adai@legion.local", "收件人是 assignee");
        assert_eq!(subject, "[来看] 合页总图改了");
        assert!(body.contains("合页总图改了"), "带标题定位");
        assert!(!body.contains("绝不能出现"), "不抄 notes 正文");
    }

    /// 未指派 / 指派给 user / 空 assignee —— 都不组信（前端置灰，这里兜底防绕过）。
    #[test]
    fn ring_refuses_non_agent_assignees() {
        for assignee in [None, Some(ASSIGNEE_USER), Some("agent:")] {
            let it = item(assignee, "user");
            assert!(
                compose_ring(&it, ASSIGNEE_USER).is_err(),
                "{assignee:?} 不该组出信"
            );
        }
    }

    /// 端到端：在册的 assignee 真落一封信（用固定 roster，不读磁盘 profile）。
    #[test]
    fn ring_sends_a_real_letter_to_a_roster_agent() {
        let db = fresh();
        let it = item(Some("agent:adai"), "user");
        ring_with_policy(&db, &it, ASSIGNEE_USER, policy_with_roster(&["adai"])).unwrap();

        assert_eq!(count(&db, "SELECT count(*) FROM mail_message"), 1);
        db.with(|c| {
            let addr: String = c.query_row("SELECT addr FROM mail_recipient", [], |r| r.get(0))?;
            assert_eq!(addr, "adai@legion.local");
            Ok(())
        })
        .unwrap();
    }

    /// 不在册的 assignee —— 出站闸挡住，返回 Err（对人画的，要让点铃铛的人看见）。
    #[test]
    fn ring_refuses_a_nonexistent_agent() {
        let db = fresh();
        let it = item(Some("agent:adia"), "user");
        // 名单里没有 adai ⇒ 闸拦，整封拒（跟自动通知的「过滤」不同）
        assert!(ring_with_policy(&db, &it, ASSIGNEE_USER, policy_with_roster(&[])).is_err());
        assert_eq!(count(&db, "SELECT count(*) FROM mail_message"), 0);
    }

    /// ⭐ 铃铛组信不看总闸、不看变化 —— 主动动作不依赖任何偏好状态。
    ///
    /// 判据：`compose_ring` 的签名里根本没有 db，结构上就不可能读到 notify_enabled；
    /// 这条测试钉的是「同一条 todo 怎么组都得到同一封信」，不随开关变。
    #[test]
    fn ring_compose_ignores_the_notify_master_switch() {
        let it = item(Some("agent:adai"), "user");
        let (_, _, subject, body) = compose_ring(&it, ASSIGNEE_USER).unwrap();
        // 没有 db 参数 ⇒ 无从读开关。重复调用结果恒定，正是「不看外部状态」的证据。
        let again = compose_ring(&it, ASSIGNEE_USER).unwrap();
        assert_eq!((subject, body), (again.2, again.3));
    }
}
