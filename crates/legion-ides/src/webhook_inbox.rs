//! webhook → 传呼（#1534）的**落信那一步** —— 把 [`legion_core::webhook::Inbound`]
//! 变成 `legion_mail::post::post` 的一次落信。
//!
//! ## 为什么它住在 `legion-ides` 而不是 `legion-core`
//!
//! 依赖方向是 **mail → core**（`legion-core` 不许认识 `legion-mail`）。
//! `legion-core::webhook` 只做 HTTP 那一半（鉴权 / 解析 / 过滤），
//! 落信这一半在两个 crate 都看得见的地方 —— 就是这里。
//!
//! 壳（`src-tauri`）把 [`deliver`] 包成 `legion_core::webhook::Deliverer` 交给
//! listener；`legion-ides` 的测试也能直接调它（内存库 + 注入 roster，不碰磁盘）。
//!
//! ## 一次投递的形状
//!
//! ```text
//! Inbound { to: [zg@legion.local, ade@legion.local], subject, body, external_id }
//!    │
//!    ├─ ① 过出站闸（OutboundPolicy::safe_default + 在册名单）
//!    │     过不了的 ⇒ RecResult::Skipped { reason: "blocked: …" }
//!    ├─ ② 剩下的收件人**一封**信（`to` 里几个人就几个人）
//!    │      channel = "webhook"   direction = In   hop = 0（PostOrigin::External）
//!    │      external_id = 原样 → 同一个 delivery 重复送只落一封
//!    └─ ③ 逐个收件人回 RecResult::Delivered { message_id, inserted }
//! ```
//!
//! ## ⚠️ `from` 用 `webhook@gitea.local`，不是 `@legion.local`
//!
//! 三条理由：
//!
//! 1. **`legion.local` 的地址意味着「家里人」** —— 渲染层 `from.channel().is_legion()`
//!    会把它归到「内部来信、明确说了不用回」（`Ask::Declined`），
//!    而 webhook 是外部来源：那边的人**没机会**声明「要不要回」
//!    （→ 渲染成 `Ask::Undeclared`，agent 得自己看正文里有没有事要办）。
//! 2. **回信会被出站闸拦住** —— `gitea.local` 没有活着的 adapter，
//!    `OutboundPolicy::check` 回 `ChannelNotInstalled`。给「回不了」一个明确的样子，
//!    好过让 agent 写一封回给 `webhook@legion.local`（查无此人）的信。
//! 3. 跟 `legion-mail` 里已有的样本一致（`ci@gitea.local`）。

use std::sync::Arc;

use legion_core::db::Db;
use legion_core::webhook::{Inbound, RecResult};
use legion_mail::address::{Address, Channel};
use legion_mail::outbound::{LocalRoster, OutboundPolicy};
use legion_mail::post::{post, BodyStorage, Direction, NewMessage, NewRecipient, PostOrigin};

/// `channel` 列写什么（库里 `mail_message.channel`）。
///
/// ⚠️ 这是「这封信从哪条路来」的**事实**，不是地址后缀推出来的东西
/// （见 `legion-mail/src/read.rs` 的 `PendingItem::channel`）。
pub const CHANNEL: &str = "webhook";

/// 发信人地址 —— 外部来源的固定身份（理由见模块文档）。
///
/// 用 `parser` 造：`Address::parse` 是唯一解析路径，不自己拼 struct。
pub fn sender_address() -> Address {
    Address::parse(&format!("webhook@{GITEA_DOMAIN}")).expect("`webhook@gitea.local` 一定合法")
}

/// `webhook@gitea.local` 的域。
pub const GITEA_DOMAIN: &str = "gitea.local";

/// 落信（注入 roster 的版本 —— 给测试）。
///
/// 返回的 Vec **跟 `inbound.to` 一一对齐**：第 i 个结果就是第 i 个收件人。
pub fn deliver_with_roster(
    db: &Db,
    inbound: &Inbound,
    roster: LocalRoster,
) -> Result<Vec<RecResult>, String> {
    let policy = OutboundPolicy::safe_default().with_local_roster(roster);

    // ① 过闸：同一个人可能写重了 —— 但那在 `message::parse` 里已经去过重了。
    let mut allowed: Vec<Address> = Vec::new();
    // index（inbound.to 的下标） → 是被拦了还是加入了
    let mut blocked_at: Vec<Option<String>> = vec![None; inbound.to.len()];
    for (i, raw) in inbound.to.iter().enumerate() {
        let addr = match Address::parse(raw) {
            Ok(a) => a,
            Err(e) => {
                blocked_at[i] = Some(format!("bad-address: {e}"));
                continue;
            }
        };
        match policy.check(&addr) {
            Ok(()) => allowed.push(addr),
            Err(e) => blocked_at[i] = Some(format!("blocked: {e}")),
        }
    }

    if allowed.is_empty() {
        return Ok(blocked_at
            .into_iter()
            .map(|b| RecResult::Skipped {
                reason: b.unwrap_or_else(|| "blocked".to_string()),
            })
            .collect());
    }

    // ② 组一封
    let mut msg = NewMessage::internal_in(
        Channel::Local(CHANNEL.to_string()),
        sender_address(),
        inbound.subject.clone(),
    );
    // 方向：**入站**（外部 → 我们）。`internal_in` 给的正是 In。
    msg.direction = Direction::In;
    msg.body_text = Some(inbound.body.clone());
    msg.body_storage = BodyStorage::Inline;
    // 外部来源没走过我们的协议 ⇒ 原样用 inbound 的值（缺省 false）
    msg.expects_reply = inbound.expects_reply;
    // 链根（外部来的信）：hop = 0
    msg.origin = PostOrigin::External;
    msg.external_id = inbound.external_id.clone();
    msg.external_key = inbound.external_key.clone();
    if let Some(s) = inbound.sender.as_deref() {
        msg.from_name = Some(s.to_string());
        msg.headers = serde_json::json!({ "webhook": { "sender": s } });
    }
    msg.recipients = allowed
        .iter()
        .map(|a| NewRecipient::to(a.clone()))
        .collect();

    // ③ 落信
    let outcome = match post(db, msg) {
        Ok(o) => o,
        Err(e) => return Err(format!("落信失败：{e}")),
    };

    // ④ 逐个收件人对齐回结果（`blocked_at` 跟 `inbound.to` 一一对齐）
    let out: Vec<RecResult> = blocked_at
        .into_iter()
        .map(|slot| match slot {
            Some(reason) => RecResult::Skipped { reason },
            None => RecResult::Delivered {
                message_id: outcome.message_id.clone(),
                inserted: outcome.inserted,
            },
        })
        .collect();
    Ok(out)
}

/// 落信（生产版）：roster 从盘上的 `profiles/` 目录名现读。
pub fn deliver(db: &Db, inbound: &Inbound) -> Result<Vec<RecResult>, String> {
    deliver_with_roster(db, inbound, roster_from_profiles())
}

/// 在册名单 = `~/.legion/profiles/` 下的目录名（跟 `send_msg` / `todo_notify` 同一把口径）。
///
/// ⚠️ 读不到 = `Err`，**不是空集合** —— 空集合的含义是「这台机器上一个人都没有」。
fn roster_from_profiles() -> LocalRoster {
    Arc::new(|| {
        let roots = legion_core::paths::Roots::try_detect().map_err(|e| e.to_string())?;
        let store = legion_core::FsProfileStore::new(roots.profiles());
        let profiles = legion_core::ProfileStore::list(&store).map_err(|e| e.to_string())?;
        Ok(profiles
            .into_iter()
            .map(|p| p.id.to_ascii_lowercase())
            .collect())
    })
}

/// 把 [`deliver`] 包成 `legion_core::webhook::Deliverer`（壳那边直接用这个）。
pub fn deliverer(db: Arc<Db>) -> legion_core::webhook::Deliverer {
    Arc::new(move |inbound: &Inbound| deliver(&db, inbound))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn fresh() -> Db {
        let db = Db::open_in_memory().unwrap();
        legion_mail::schema::migrate(&db).unwrap();
        db
    }

    fn roster(names: &[&str]) -> LocalRoster {
        let set: BTreeSet<String> = names.iter().map(|s| s.to_ascii_lowercase()).collect();
        Arc::new(move || Ok(set.clone()))
    }

    fn inbound(to: &[&str], ext: Option<&str>) -> Inbound {
        Inbound {
            to: to.iter().map(|s| s.to_string()).collect(),
            subject: "门禁红了: legion / main".into(),
            body: "cargo test 失败 3 条".into(),
            expects_reply: false,
            sender: Some("achen".into()),
            event: None,
            ci_done: None,
            external_id: ext.map(|s| s.to_string()),
            external_key: None,
        }
    }

    fn count(db: &Db) -> i64 {
        db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
            .unwrap()
    }

    #[test]
    fn posts_one_message_with_all_allowed_recipients() {
        let db = fresh();
        let out = deliver_with_roster(
            &db,
            &inbound(&["zg@legion.local", "ade@legion.local"], Some("d-1")),
            roster(&["zg", "ade"]),
        )
        .unwrap();
        assert_eq!(out.len(), 2);
        for r in &out {
            match r {
                RecResult::Delivered { inserted, .. } => assert!(*inserted),
                other => panic!("应该是 Delivered，收到 {other:?}"),
            }
        }
        assert_eq!(count(&db), 1, "两个收件人是一封信，不是两封");
        // 两个收件人都落进去了
        let n: i64 = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM mail_recipient WHERE message_id = ?1",
                    [match &out[0] {
                        RecResult::Delivered { message_id, .. } => message_id.clone(),
                        _ => unreachable!(),
                    }],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn same_delivery_id_is_idempotent() {
        let db = fresh();
        let i = inbound(&["zg@legion.local"], Some("d-1"));
        let a = deliver_with_roster(&db, &i, roster(&["zg"])).unwrap();
        let b = deliver_with_roster(&db, &i, roster(&["zg"])).unwrap();
        assert_eq!(count(&db), 1, "同一个 delivery 只落一封");
        let (
            RecResult::Delivered { inserted: true, .. },
            RecResult::Delivered {
                inserted: false,
                message_id: mb,
            },
        ) = (&a[0], &b[0])
        else {
            panic!("第一次 inserted 应为 true，第二次 false");
        };
        // 同一个 message_id
        let RecResult::Delivered { message_id: ma, .. } = &a[0] else {
            unreachable!()
        };
        assert_eq!(ma, mb);
    }

    #[test]
    fn unknown_agent_is_blocked_by_roster_gate() {
        let db = fresh();
        let out = deliver_with_roster(
            &db,
            &inbound(&["nosuch@legion.local"], Some("d-2")),
            roster(&["zg"]),
        )
        .unwrap();
        assert_eq!(out.len(), 1);
        match &out[0] {
            RecResult::Skipped { reason } => assert!(reason.starts_with("blocked:"), "{reason}"),
            other => panic!("该被闸拦下，收到 {other:?}"),
        }
        assert_eq!(count(&db), 0, "被拦下的不该落库");
    }

    #[test]
    fn mixed_recipients_blocked_one_still_delivered() {
        let db = fresh();
        let out = deliver_with_roster(
            &db,
            &inbound(&["nosuch@legion.local", "zg@legion.local"], Some("d-3")),
            roster(&["zg"]),
        )
        .unwrap();
        assert_eq!(out.len(), 2);
        assert!(matches!(out[0], RecResult::Skipped { .. }));
        assert!(matches!(out[1], RecResult::Delivered { .. }));
        assert_eq!(count(&db), 1);
    }

    #[test]
    fn all_blocked_posts_nothing() {
        let db = fresh();
        let out = deliver_with_roster(
            &db,
            &inbound(&["nosuch@legion.local"], Some("d-4")),
            roster(&["zg"]),
        )
        .unwrap();
        assert!(matches!(out[0], RecResult::Skipped { .. }));
        assert_eq!(count(&db), 0);
    }

    #[test]
    fn message_column_and_origin_are_as_documented() {
        let db = fresh();
        let out = deliver_with_roster(
            &db,
            &inbound(&["zg@legion.local"], Some("d-5")),
            roster(&["zg"]),
        )
        .unwrap();
        let RecResult::Delivered { message_id, .. } = &out[0] else {
            unreachable!()
        };
        let (channel, from, direction, hop, expects, ext): (String, String, String, i64, i64, Option<String>) = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT channel, from_addr, direction, hop, expects_reply, external_id FROM mail_message WHERE id = ?1",
                    [message_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                )?)
            })
            .unwrap();
        assert_eq!(channel, "webhook");
        assert_eq!(from, "webhook@gitea.local");
        assert_eq!(direction, "in");
        assert_eq!(hop, 0, "外部来的信是链根");
        assert_eq!(expects, 0);
        assert_eq!(ext.as_deref(), Some("d-5"));
    }

    #[test]
    fn sender_address_channel_is_not_legion() {
        // 渲染层按 `from.channel().is_legion()` 分「家里人 / 外部」——
        // webhook 必须是外部那一支（Undeclared），不是 Declined。
        let a = sender_address();
        assert!(!a.channel().is_legion());
        assert_eq!(a.to_string(), "webhook@gitea.local");
    }

    #[test]
    fn expects_reply_is_carried_through() {
        let db = fresh();
        let mut i = inbound(&["zg@legion.local"], Some("d-6"));
        i.expects_reply = true;
        let out = deliver_with_roster(&db, &i, roster(&["zg"])).unwrap();
        let RecResult::Delivered { message_id, .. } = &out[0] else {
            unreachable!()
        };
        let flag: i64 = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT expects_reply FROM mail_message WHERE id = ?1",
                    [message_id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(flag, 1);
    }
}
