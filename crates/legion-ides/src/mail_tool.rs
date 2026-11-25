//! `send_msg` / `inbox` 的**执行体** —— 传呼中心（#817）的工具面。
//!
//! # 它们是两个薄壳，逻辑全在 `legion-mail`
//!
//! | 这一层干的 | 不干的 |
//! |---|---|
//! | JSON 参数 → Rust 类型 | 归串（`post` 管） |
//! | `<agent_id>@legion.local` 换算 | 可见性重算（`read` 管） |
//! | 出站两道闸（`OutboundPolicy`） | 投递（`pump` 管） |
//!
//! ⚠️ **这里不碰唤醒。** `send_msg` 只把信放进邮局，它既不知道对方忙不忙，
//! 也不管对方什么时候醒。那条边界写在工具描述里 —— 否则 agent 会以为
//! 「send_msg 返回成功」等于「对方已经看到了」，然后在聊天里等回音。
//!
//! # ⚠️ `agent_id → 地址` 这一步会静默出错
//!
//! `ade@legion.local` 里的 `ade` 就是 profile 目录名，而目录名是**用户随便起的**
//! （中文、空格、点号都可能）。地址的 local part 不许有空白 —— 所以这类 id
//! 拼出来是**非法地址**。
//!
//! ⇒ 换算失败必须**显式报错**，不能「跳过这一条收件人、把剩下的照发」。
//! 跳过的话症状是「我明明写给了她，她说没收到」，而两边日志都干净。

use anyhow::{Context, Result};
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};

use legion_core::db::Db;
use legion_mail::address::{Address, Channel};
use legion_mail::outbound::OutboundPolicy;
use legion_mail::post::{post, BodyStorage, Direction, Disposition, NewMessage, NewRecipient};
use legion_mail::read::{inbox, queued_count, InboxQuery, Mine, VisibleAttachment, VisibleMessage};

use crate::scope::LegionScope;
use crate::tools::platform_spec;

// ─────────────────────── 共用小工具 ───────────────────────

fn parse_args(arguments: &str) -> Result<serde_json::Value> {
    if arguments.trim().is_empty() {
        return Ok(serde_json::json!({}));
    }
    serde_json::from_str(arguments)
        .with_context(|| format!("参数不是合法 JSON（收到：{arguments}）"))
}

fn req_str(v: &serde_json::Value, key: &str) -> Result<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("缺 `{key}`（必填，且不能是空串）"))
}

fn opt_str(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// 收一串地址（`to` / `cc` / `bcc`）—— 允许单字符串或数组。
///
/// ⚠️ 单字符串也收：模型经常把「一个收件人」写成 `"to": "ade@legion.local"`
/// 而不是数组。为这个形状报错，等于用参数校验去惩罚一个合理的直觉。
/// 解析 `disposition` —— 缺省交给邮局按结构推导。
///
/// ⚠️ 不认识的值**报错**，不默认成 `reply`。拼错（`over` 写成 `overs`）
/// 当 `reply` 处理的话，症状是「我以为我说完了，对方又回了一封」，
/// 而两边看着都正常。
///
/// 空串当没填（走推导）：模型把可选参数写成 `""` 是常见形状，
/// 为这个报错等于用参数校验去惩罚一个合理的直觉。
fn opt_disposition(v: &serde_json::Value, key: &str) -> Result<Option<Disposition>> {
    let Some(raw) = opt_str(v, key) else {
        return Ok(None);
    };
    Disposition::parse(&raw).map(Some).ok_or_else(|| {
        anyhow::anyhow!(
            "`{key}` 只能是 reply / ack / over / out，收到 {raw:?}。\n\
             · reply —— 我等你回（会叫醒对方）\n\
             · ack   —— 抄收，不用回\n\
             · over  —— 我说完了，话筒还你（必须有 in_reply_to）\n\
             · out   —— 这条串到此结，谁都不用再回"
        )
    })
}

fn addr_list(v: &serde_json::Value, key: &str) -> Result<Vec<Address>> {
    let Some(node) = v.get(key) else {
        return Ok(Vec::new());
    };
    let raws: Vec<String> = match node {
        serde_json::Value::Null => return Ok(Vec::new()),
        serde_json::Value::String(s) => vec![s.clone()],
        serde_json::Value::Array(items) => items
            .iter()
            .map(|it| {
                it.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| anyhow::anyhow!("`{key}` 里只能放地址字符串，收到 {it}"))
            })
            .collect::<Result<Vec<_>>>()?,
        other => anyhow::bail!("`{key}` 应该是字符串或字符串数组，收到 {other}"),
    };

    let mut out = Vec::new();
    for raw in raws {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let addr = Address::parse(raw).map_err(|e| {
            anyhow::anyhow!(
                "`{key}` 里的地址不合法：{raw:?} —— {e}\n\
                 ⚠️ 本机 agent 的写法是 `<id>@legion.local`（如 `ade@legion.local`）。"
            )
        })?;
        out.push(addr);
    }
    Ok(out)
}

/// `<agent_id>@<legion 域>`
///
/// 失败时说的话必须能让 agent **自己动手**（改 profile 目录名不是它的事，
/// 但它能换个收件人，或者去问用户）—— 所以要说清「为什么这个 id 不行」。
fn self_address(agent_id: &str) -> Result<Address> {
    let raw = format!("{agent_id}@{}", Channel::LEGION_DOMAIN);
    Address::parse(&raw).map_err(|e| {
        anyhow::anyhow!(
            "我自己的地址拼不出来：`{agent_id}` 不是合法的邮箱 local part（{e}）。\n\
             ⚠️ 这不是你写错了 —— 是这个 agent 的 profile 目录名带了地址不接受的字符，\n\
             传呼中心暂时没法用它当收件人。"
        )
    })
}

/// 按 `key()` 去重，**先到先得**；被丢掉的那个记进 `dropped`（要告诉 agent）。
fn dedupe(
    list: Vec<Address>,
    seen: &mut std::collections::BTreeSet<String>,
    dropped: &mut Vec<String>,
) -> Vec<Address> {
    list.into_iter()
        .filter(|a| {
            let fresh = seen.insert(a.key());
            if !fresh {
                dropped.push(a.to_string());
            }
            fresh
        })
        .collect()
}

// ─────────────────────── send_msg ───────────────────────

/// `send_msg` —— 把一封信放进邮局。
pub struct LegionSendMsgTool {
    db: std::sync::Arc<Db>,
    /// 发件人 —— **平台填**。
    ///
    /// ⚠️ 不让 agent 传 `from`：伪造发件人在邮局里**不可追溯** ——
    /// 回信会回到一个不存在的地址，而收件人那边看不出任何异常。
    me: Address,
    policy: OutboundPolicy,
}

impl LegionSendMsgTool {
    /// 从装配点拿不到身份 / 库时返回 `None` ⇒ **不装这个工具**。
    ///
    /// ⚠️ 不装空壳：装一个「一调就报没身份」的工具，等于让 agent 先试一次
    /// 才知道自己发不了信 —— 而它会把那当成「工具坏了」去排查。
    pub fn from_scope(scope: &LegionScope) -> Option<Self> {
        let target = scope.audit_target()?;
        let agent_id = scope.agent_id()?;
        let me = self_address(agent_id).ok()?;
        Some(Self {
            db: target.db().clone(),
            me,
            policy: OutboundPolicy::safe_default(),
        })
    }
}

#[async_trait]
impl Tool for LegionSendMsgTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("send_msg")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        let to = addr_list(&args, "to")?;
        let cc = addr_list(&args, "cc")?;
        let bcc = addr_list(&args, "bcc")?;
        if to.is_empty() {
            anyhow::bail!(
                "`to` 是空的 —— 得说清写给谁。\n\
                 ⚠️ 只给 `cc` / `bcc` 也不行：抄送不是投递。"
            );
        }

        let subject = req_str(&args, "subject")?;
        let body = req_str(&args, "body")?;
        let in_reply_to = opt_str(&args, "in_reply_to");
        let disposition = opt_disposition(&args, "disposition")?;

        // ── 出站两道闸：**整封拒**，不静默丢掉某个收件人 ──
        //
        // ⚠️ 「丢掉一个收件人」是最坏的形状：发件人看到「发送成功」，
        //    那一个人永远收不到，而两边日志都是干净的。
        for (role, list) in [("to", &to), ("cc", &cc), ("bcc", &bcc)] {
            for addr in list {
                if let Err(e) = self.policy.check(addr) {
                    anyhow::bail!(
                        "{role} 里的 {addr} 发不出去：{e}\n\
                         ⚠️ 整封都没发 —— 不会只丢这一个收件人。"
                    );
                }
            }
        }

        // ── 去重：按 key()（同 `post` 的重不得口径），**先到先得** ──
        //
        // ⚠️ `post` 碰到重复收件人是 **报错**（`DuplicateRecipient`），不是静默去重 ——
        //    那是对的（不替调用方做主）。但在工具层，重复是**笔误**：
        //    `to` 里一个、`cc` 里又一个（想让他「也看到」），或者大小写不一致。
        //
        // 报错会让 agent 反复试 —— 而它没法「猜到自己写重了」。
        // 所以这一层收下并**说出来**（返回里的 `deduplicated`），不静默。
        //
        // 角色优先级：`to` > `cc` > `bcc` —— 先到先得，因为他真的要看这封信。
        let mut seen = std::collections::BTreeSet::new();
        let mut deduped: Vec<String> = Vec::new();
        let to_u = dedupe(to, &mut seen, &mut deduped);
        let cc_u = dedupe(cc, &mut seen, &mut deduped);
        let bcc_u = dedupe(bcc, &mut seen, &mut deduped);
        let count = seen.len();

        // ── 组信 ──
        let mut msg = NewMessage::internal_in(
            Channel::Local(Channel::LEGION.to_string()),
            self.me.clone(),
            subject,
        );
        // ⭐ 出站 ⇒ 我们自己就是源头 ⇒ 正文必须 inline（`post::validate` 会兜底）
        msg.direction = Direction::Out;
        msg.body_text = Some(body);
        msg.body_storage = BodyStorage::Inline;
        msg.in_reply_to = in_reply_to;
        // ⚠️ `None` = 交给邮局按结构推导（首发 ⇒ reply；回信只 cc ⇒ ack）。
        //    写成「一律 reply」的话，一封只抄送五人的回信会把五人全叫醒。
        //    `over` 无父信的情况由 `post::validate` 报 `OverWithoutParent`。
        msg.disposition = disposition;
        msg.recipients = to_u
            .iter()
            .map(|a| NewRecipient::to(a.clone()))
            .chain(cc_u.iter().map(|a| NewRecipient::cc(a.clone())))
            .chain(bcc_u.iter().map(|a| NewRecipient::bcc(a.clone())))
            .collect();

        // ⚠️ SQLite 是阻塞的 ⇒ 别卡在 async 线程上
        let db = self.db.clone();
        let outcome = tokio::task::spawn_blocking(move || post(&db, msg))
            .await
            .context("投递任务崩了")??;

        // ⚠️ 文案必须按**实际生效的** disposition 分支 —— 否则就是假成功：
        //    `ack` / `over` / `out` 的信永远不会叫醒对方，写成「对方空闲时会收到」
        //    等于让 agent 真去等一个不会来的回音。
        //
        // `outcome.disposition` 是**落库后真实的值**（显式给的或推导出的），
        // 不是我们传进去的那个 `Option` —— 推导结果也得说出来。
        let wake_note = if outcome.landed_in_closed_thread {
            "⚠️ 这条串已经关了 —— 信落进库里了，但**不会叫醒任何人**（不是投递失败）。".to_string()
        } else if outcome.disposition.wakes_recipient() {
            "⚠️ 还没送到 —— 对方空闲时才会收到摘要。要等回音，别在这一轮里空等。".to_string()
        } else {
            format!(
                "⚠️ 这封**不会叫醒对方**（disposition={}）—— 信落在库里，\
                 对方下次自己调 inbox 才看得到。别指望它主动回。",
                outcome.disposition.as_str()
            )
        };

        let closed_note = if outcome.closed_thread_now {
            "\n⭐ 这条串到此关闭：之后的回信仍会落库，但不再叫醒任何人。"
        } else {
            ""
        };

        Ok(serde_json::json!({
            "item": null,
            "status": { "available": true },
            "changed": [outcome.message_id],
            "message": format!(
                "已放进邮局：{count} 个收件人，串 {}。\n{wake_note}{closed_note}",
                outcome.thread_id
            ),
            "message_id": outcome.message_id,
            "thread_id": outcome.thread_id,
            "recipients": count,
            // ⚠️ 写重了要**说出来**，不静默合并 —— 否则「我写了 3 个人，
            //    怎么只到 2 个」就成了没处查的谜
            "deduplicated": deduped,
            "thread_created": outcome.thread_created,
            // ⭐ **实际生效的** disposition（含推导结果）+ 它让人做什么。
            //    agent 写错了/不写时能从这里看出「我这封到底算哪一种」。
            "disposition": outcome.disposition.as_str(),
            "wakes_recipient": outcome.disposition.wakes_recipient(),
            "closed_thread_now": outcome.closed_thread_now,
            "landed_in_closed_thread": outcome.landed_in_closed_thread,
        })
        .to_string())
    }
}

// ─────────────────────── inbox ───────────────────────

/// `inbox` —— 读**已经投到我手上**的信。
pub struct LegionInboxTool {
    db: std::sync::Arc<Db>,
    me: Address,
}

impl LegionInboxTool {
    pub fn from_scope(scope: &LegionScope) -> Option<Self> {
        let target = scope.audit_target()?;
        let agent_id = scope.agent_id()?;
        let me = self_address(agent_id).ok()?;
        Some(Self {
            db: target.db().clone(),
            me,
        })
    }
}

fn mine_str(m: Mine) -> &'static str {
    match m {
        Mine::Sender => "sender",
        Mine::Recipient(r) => match r {
            legion_mail::post::Role::To => "to",
            legion_mail::post::Role::Cc => "cc",
            legion_mail::post::Role::Bcc => "bcc",
        },
    }
}

fn render_attachment(at: &VisibleAttachment) -> serde_json::Value {
    serde_json::json!({
        "filename": at.filename,
        // ⚠️ 只给元数据，不给字节 —— 一封带 10 MB 附件的信混进 turn 上下文时
        //    看起来就像一次正常调用。要字节走单独接口。
        "mime": at.mime,
        "size_bytes": at.size_bytes,
        "storage": at.storage,
        "uri": at.uri,
        "blob_path": at.blob_path,
    })
}

/// 正文三态**分开说** —— 混成一个空串，「这功能退化了」和「本来就没正文」
/// 就永远分不清。
fn render_one(v: &VisibleMessage) -> serde_json::Value {
    let (body, body_html, body_ref, body_note) = match v.body_storage {
        BodyStorage::Inline => (v.body_text.clone(), v.body_html.clone(), None, None),
        BodyStorage::Ref => (
            None,
            None,
            v.body_ref.clone(),
            Some(
                "正文不在这里 —— 源头有这份原文，按 body_ref 去拉。\
                 别把「读不到」说成「没正文」。",
            ),
        ),
        BodyStorage::Gone => (
            None,
            None,
            None,
            Some(
                "正文存过，但已经被清掉了（TTL 到期 / 源头没了）。\
                 这是「曾经有过」，不是「本来就没有」。",
            ),
        ),
    };

    serde_json::json!({
        "id": v.id,
        "thread_id": v.thread_id,
        "channel": v.channel,
        "direction": v.direction.as_str(),
        "from": v.from.to_string(),
        "from_name": v.from_name,
        "subject": v.subject,
        "created_at": v.created_at,
        "mine": mine_str(v.mine),
        // ⭐ 写侧能填 `ack`/`over`/`out`，读侧必须给出来 ——
        //    否则「他说完了」这件事收件人看不到，照样再回一封，闸门白装。
        "disposition": v.disposition.as_str(),
        // 收件人视角的一句话：这封要不要我回？
        // `reply` = 发件人声称在等我；`ack`/`over` = 抄收 / 说完了；`out` = 串关了。
        "needs_reply": v.disposition.wakes_recipient(),
        "to": v.to.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
        "cc": v.cc.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
        // ⚠️ 已经按 viewer 重算过 —— 见 `read` 模块文档那张表
        "bcc": v.bcc.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
        "body": body,
        "body_html": body_html,
        "body_ref": body_ref,
        "body_note": body_note,
        "attachments": v.attachments.iter().map(render_attachment).collect::<Vec<_>>(),
    })
}

#[async_trait]
impl Tool for LegionInboxTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("inbox")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        let limit = args
            .get("limit")
            .and_then(|x| x.as_u64())
            .map(|n| n as usize)
            .unwrap_or(20);

        let mut q = InboxQuery::new(self.me.clone());
        q.pack_id = opt_str(&args, "pack_id");
        q.since = opt_str(&args, "since");
        q.limit = limit;

        // ⚠️ 阻塞 SQLite ⇒ spawn_blocking
        let db = self.db.clone();
        let me = self.me.clone();
        let (items, queued) = tokio::task::spawn_blocking(move || {
            let items = inbox(&db, &q)?;
            let queued = queued_count(&db, &me)?;
            Ok::<_, legion_mail::read::ReadError>((items, queued))
        })
        .await
        .context("读信任务崩了")??;

        let n = items.len();
        let rendered: Vec<_> = items.iter().map(render_one).collect();

        // ⭐ 空的时候必须分清「没人找你」和「有信但还没投到你手上」。
        //
        // ⚠️ 这是**静默丢失**那一类：泵没接上、或者正在退避时，`inbox` 返回
        //    空列表长得跟「今天没人找你」一模一样 —— agent 会据此说「没信」。
        let message = if n > 0 && queued > 0 {
            format!("{n} 封已投到你手上；还有 {queued} 封在排队，还没送过来。")
        } else if n > 0 {
            format!("{n} 封。")
        } else if queued > 0 {
            format!(
                "已经投到你手上的是 0 封，但**还有 {queued} 封在邮局排队没送过来**。\n\
                 ⚠️ 这不是「没人找你」—— 传呼中心还没把它们投进来。\
                 别说成「没收到信」。"
            )
        } else {
            "没有信。".to_string()
        };

        Ok(serde_json::json!({
            "item": null,
            "status": { "available": true },
            "changed": [],
            "message": message,
            "count": n,
            "queued_not_delivered": queued,
            "messages": rendered,
        })
        .to_string())
    }
}
