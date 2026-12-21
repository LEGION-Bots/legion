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
use legion_mail::outbound_attachments::{
    prepare_outbound_attachment, OutboundRoots, PreparedAttachment,
};
use legion_mail::post::{
    post, AttachStorage, BodyStorage, Direction, NewAttachment, NewMessage, NewRecipient,
    PostOrigin,
};
use legion_mail::read::{
    inbox, queued_count, rejected, rejected_count, undelivered, InboxQuery, Mine, RejectedRow,
    UndeliveredKind, VisibleAttachment, VisibleMessage,
};
use legion_mail::HOP_MAX;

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

/// 必填的布尔 —— **没有缺省**。
///
/// # ⚠️ 为什么这个必须表态（必填）
///
/// 写成 `Option` 会引诱人写 `None`，而默认成「不必回」的后果是**静默丢失**：
/// 事情悬着没人回，而两边看着都正常。
///
/// 而且「必填」的收益不只是填对了 —— 它**把决策定在写信那一刻**：
/// 模型先拿到一个「缺 `expects_reply`」的报错，被迫想一下要不要人回，
/// 而不是事后再想起来。
///
/// ⚠️ 报错文案写成**决定句**，不写成**校验句** ——
/// 「你要不要对方回信？」比「`expects_reply` 是必填项」快得多。
fn req_bool(v: &serde_json::Value, key: &str) -> Result<bool> {
    match v.get(key) {
        Some(serde_json::Value::Bool(b)) => Ok(*b),
        // ⚠️ 字符串 `"true"` / `"false"` 也收：模型经常这么写，
        //    为形状报错等于罚一个合理的直觉。但**不认识的词报错**，
        //    不默认成 false —— 那正是静默丢失那条路。
        Some(serde_json::Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            other => anyhow::bail!(
                "`{key}` 只能是 true 或 false，收到 {other:?}。\n\
                 问自己一句：**我需要对方回信吗？**\n\
                 · true  —— 我在等他回答（他会在 inbox 里看到 expects_reply=true）\n\
                 · false —— 知会一下，他读过就行（expects_reply=false）"
            ),
        },
        Some(other) => anyhow::bail!("`{key}` 应该是 true / false，收到 {other}"),
        None => anyhow::bail!(
            "缺 `{key}`（必填）。\n\
             问自己一句：**我需要对方回信吗？**\n\
             · true  —— 我在等他回答（他会在 inbox 里看到 expects_reply=true）\n\
             · false —— 知会一下，他读过就行（expects_reply=false）\n\
             ⚠️ 这一项没有缺省值：忘填了就得重新想一下。"
        ),
    }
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

/// `attachments` 参数里的一条（#1336 阶段 F）。
struct AttachmentArg {
    path: String,
    filename: Option<String>,
    mime: Option<String>,
}

/// 解析 `attachments`。
///
/// 形状：每项是一个路径字符串，或 `{path, filename?, mime?}`；单个（不是数组）也收 ——
/// 跟 `addr_list` 同一条判据（模型经常把「一个」写成裸值）。
///
/// ⚠️ **空串报错**，不当「没附件」—— 「没给 path 就是没有附件」和「给了一个空路径」
/// 必须是两回事（§六⑨ 末条）。
fn attachment_args(v: &serde_json::Value) -> Result<Vec<AttachmentArg>> {
    let Some(node) = v.get("attachments") else {
        return Ok(Vec::new());
    };
    if node.is_null() {
        return Ok(Vec::new());
    }
    let items: Vec<&serde_json::Value> = match node {
        serde_json::Value::Array(a) => a.iter().collect(),
        serde_json::Value::String(_) | serde_json::Value::Object(_) => vec![node],
        other => anyhow::bail!(
            "`attachments` 应该是数组（每项是路径字符串或 {{path, filename?, mime?}}），收到 {other}"
        ),
    };
    let mut out = Vec::new();
    for it in items {
        match it {
            serde_json::Value::String(s) => {
                let p = s.trim();
                if p.is_empty() {
                    anyhow::bail!(
                        "`attachments` 里有一条**空路径** —— 不给 attachments 才是「没有附件」；\
                         要发就得写清文件路径。"
                    );
                }
                out.push(AttachmentArg {
                    path: p.to_string(),
                    filename: None,
                    mime: None,
                });
            }
            serde_json::Value::Object(_) => {
                let p = it
                    .get("path")
                    .and_then(|x| x.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        anyhow::anyhow!("`attachments` 里有一条缺 `path`（或它是空串）")
                    })?;
                out.push(AttachmentArg {
                    path: p.to_string(),
                    filename: opt_str(it, "filename"),
                    mime: opt_str(it, "mime"),
                });
            }
            other => anyhow::bail!(
                "`attachments` 里的每项应该是路径字符串或 {{path, filename?, mime?}}，收到 {other}"
            ),
        }
    }
    Ok(out)
}

/// 域内在册名单的**生产来源**：`~/.legion/profiles/` 下每个目录 = 一个 agent。
///
/// ## 为什么是闭包而不是一份快照
///
/// 建 agent / 删 agent 之后**不用重启进程** —— 每次 `check` 现读一遍。
/// `FsProfileStore::list()` 就是一次 `read_dir` + 列目录名，不是热路径。
///
/// ## ⚠️ 读不到 = `Err`，**不返回空集合**
///
/// 空集合的含义是「这台机器上一个 agent 都没有」，跟「目录读不出来」是两件事。
/// 混成一个值会让闸从「拒」变成「放」—— 那就又回到了 #1182 的病：
/// 写错的名字能落库、然后空转到天荒地老。
///
/// ## 名字小写化
///
/// 跟 `Address::key()` 同一个口径（闸那侧也会小写化再比）。
/// 目录名在生产里就是小写，但**不拿「应该是小写」当前提** —— 那是两个判据。
pub(crate) fn default_local_roster() -> legion_mail::outbound::LocalRoster {
    std::sync::Arc::new(|| {
        let roots = legion_core::paths::Roots::try_detect().map_err(|e| e.to_string())?;
        let store = legion_core::FsProfileStore::new(roots.profiles());
        let profiles = legion_core::ProfileStore::list(&store).map_err(|e| e.to_string())?;
        Ok(profiles
            .into_iter()
            .map(|p| p.id.to_ascii_lowercase())
            .collect())
    })
}

/// `send_msg` —— 把一封信放进邮局。
pub struct LegionSendMsgTool {
    db: std::sync::Arc<Db>,
    /// 发件人 —— **平台填**。
    ///
    /// ⚠️ 不让 agent 传 `from`：伪造发件人在邮局里**不可追溯** ——
    /// 回信会回到一个不存在的地址，而收件人那边看不出任何异常。
    me: Address,
    policy: OutboundPolicy,
    /// ⭐ **本轮起点**（`turn_origin.rs`）—— `None` = 没接上（测试 / 探针）。
    ///
    /// 读法只有一种：`self.turn_origin.as_ref().and_then(|rt| rt.current())`。
    /// `None` 说的是「不知道这一轮是谁起的」，**不是**「人起的」。
    turn_origin: Option<std::sync::Arc<crate::turn_origin::TurnOriginRuntime>>,
    /// 这个 agent 的家 —— `attachments` 里**相对路径**的基准，也是 §六⑨ 的一条免检根。
    ///
    /// ⚠️ 走 `FsScope::resolve`（跟 `read` / `write` 同一个口径），不自己写第二份。
    fs: crate::fs_tools::FsScope,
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
            // ⭐ 域内在册校验（#1182）—— **必须接**。
            //   不接的话 `t1@legion.local` 这类写错的名字能过闸、落库、然后每分钟重试一次。
            policy: OutboundPolicy::safe_default().with_local_roster(default_local_roster()),
            turn_origin: None,
            fs: scope.fs(),
        })
    }

    /// ⭐ 换掉「域内在册」名单的来源 —— **给测试注入用**。
    ///
    /// # 为什么必须有这个口子（2026-11-28 CI 实测，不是预防性设计）
    ///
    /// 闸 3 的三条测试原来靠「`t1` 不在真实 `profiles/` 目录里」当**否定**判据。
    /// 那是个**不确定的判据**：CI 的 `LEGION_HOME` 是整个
    /// `cargo test --workspace` **所有测试二进制共享**的一份
    /// （`.gitea/workflows/windows.yaml`：`legion-home-<run_id>-<attempt>`），
    /// 只要**任何一个**别的测试造出了 `profiles/t1/`，我这三条就集体放行。
    ///
    /// 实测就是这么红的：**同一份代码本地 30 passed、CI 27 passed / 3 failed**，
    /// 而失败的样子恰恰是「信发出去了」。
    ///
    /// ⇒ 判据不能建立在「别的测试没造这个名字」上。
    /// 测试要判「不在册」，就自己给一份**只含它认识的人**的名单 ——
    /// 判据自己造，不跟别人抢同一份全局状态。
    pub fn with_local_roster(mut self, roster: legion_mail::outbound::LocalRoster) -> Self {
        let policy = std::mem::replace(&mut self.policy, OutboundPolicy::safe_default());
        self.policy = policy.with_local_roster(roster);
        self
    }

    /// 闸 3 到底接没接上 —— **结构判据**，跟行为判据分开。
    ///
    /// 给装配点测试用：`from_scope()` 哪天把 `with_local_roster` 掉了，
    /// 这条直接变红，不用等某封信真的发错地方。
    pub fn has_local_roster(&self) -> bool {
        self.policy.has_local_roster()
    }

    /// ⭐ 接上「本轮起点」—— 装配点传的是跟两个 hook **同一个** `Arc`。
    pub fn with_turn_origin(
        mut self,
        runtime: std::sync::Arc<crate::turn_origin::TurnOriginRuntime>,
    ) -> Self {
        self.turn_origin = Some(runtime);
        self
    }

    /// 这一轮是怎么起的，渲染成返回里那个字串。
    ///
    /// | 值 | 含义 |
    /// |---|---|
    /// | `"fresh"` | 本轮有人说过话，或者起这一轮的是别的引擎注入 ⇒ 不是传呼链的延续 |
    /// | `"woken:pack-xxx"` | 泵叫醒的，后面是那一批的 `pack_id` |
    /// | `null` | **不知道**（没接上 / 当前没有轮在跑）|
    ///
    /// ⚠️ `null` 不能回落成 `"fresh"` —— 那是把「不知道」写成「没有」。
    fn turn_origin_value(&self) -> serde_json::Value {
        use crate::turn_origin::TurnOrigin;
        match self.turn_origin.as_ref().and_then(|rt| rt.current()) {
            Some(TurnOrigin::Fresh) => serde_json::json!("fresh"),
            Some(TurnOrigin::Woken(w)) => serde_json::json!(format!("woken:{}", w.pack_id)),
            None => serde_json::Value::Null,
        }
    }

    /// 这一封落库时写进 `mail_message.hop` 的起点，**以及这个起点可不可信**。
    ///
    /// 跟 [`Self::turn_origin_value`] 读的是**同一个值**，但用途不同：
    /// 那个是回给发信人看的，这个是交给 `post()` 算深度的。两处分开写是故意的 ——
    /// 把「回显」和「判据」收进一个函数，迟早有人拿显示格式去判东西。
    ///
    /// # ⚠️ `None` 那一支是**漏接**，不是事实
    ///
    /// `ToolDeps::turn_origin` 是 `Option`：测试 / 探针环境本来就是 `None`。
    /// 生产装配里**不该**是 `None` —— 那由 `tests/workbench_wiring.rs`
    /// 那条「两条装配路径都接上了本轮起点」守着（数装配点，不看行为）。
    ///
    /// # ⭐ 第二项：`true` = **不知道这一轮是谁起的**
    ///
    /// 「不知道」在 `PostOrigin` 上没有变体（`Fresh` / `Woken` / `External` 全是
    /// **事实**，见 `legion_mail::post::PostOrigin` 的注释），所以 `post()` 只能
    /// 按链根算（`hop = 0`）。而 `0` 是**合法值** —— 于是「漏接了 hook」和
    /// 「人起的头」在库里长得一模一样，谁都看不出区别。
    ///
    /// ⇒ 这个「不知道」必须自己走出去。它走的是**返回值**，不是日志：
    /// `~/.legion/logs/` 按 `paths.rs:39` 自己写着是「垃圾（可删）」——
    /// 痕迹不长命，而此刻正在发信的那个 agent 才是要看的人。
    fn post_origin(&self) -> (PostOrigin, bool) {
        use crate::turn_origin::TurnOrigin;
        match self.turn_origin.as_ref().and_then(|rt| rt.current()) {
            Some(TurnOrigin::Woken(w)) => (
                PostOrigin::Woken {
                    message_ids: w.message_ids,
                },
                false,
            ),
            // 人说话 / 引擎的其他注入 ⇒ 链根。这个 `Fresh` 是**事实**。
            Some(TurnOrigin::Fresh) => (PostOrigin::Fresh, false),
            // ⚠️ **不知道**（没接上 / 当前没有轮在跑）—— 见方法文档，不是「Fresh」这个事实
            None => (PostOrigin::Fresh, true),
        }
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
        // ⭐ 必填，**没有缺省**。
        let expects_reply = req_bool(&args, legion_core::EXPECTS_REPLY_KEY)?;
        let in_reply_to = opt_str(&args, "in_reply_to");

        // ── 出站三道闸：**整封拒**，不静默丢掉某个收件人 ──
        //
        // ⚠️ 「丢掉一个收件人」是最坏的形状：发件人看到「发送成功」，
        //    那一个人永远收不到，而两边日志都是干净的。
        //
        // 闸 1 自发自收（#1444）：`to`/`cc`/`bcc` 里出现发件人自己 ⇒ 整封拒。
        // 自己发给自己转手又投回自己，全文只是上一轮写过的结论 —— 自我回声、
        // 无谓叫醒、纯空转，邮局的 actor 去重 / 回声防护在 from==to 时全失效。
        //
        // ⚠️ 为什么这道闸**只能在工具层**，不能挪进 `post()` / `policy.check`：
        // `post()` 还有别的调用方 —— 闹钟（`schedule_runner`）和待办通知
        // （`todo_notify`）也从它发信，而「自己给自己设的闹钟」from==to 是**合法**的
        // 正常投递（`send_alert` 的 to=被叫醒者、from=建者，同一个人时相等）。
        // 挪下去会误杀所有自发闹钟和通知。只有 `send_msg` 是 agent 主动写信，
        // 这里 from==to 才是笔误。
        let me_key = self.me.key();
        for (role, list) in [("to", &to), ("cc", &cc), ("bcc", &bcc)] {
            for addr in list {
                // ⚠️ 比 key()（local part 小写归一），别字符串直比 ——
                // `Adai@legion.local` 跟 `adai@legion.local` 是同一个人。
                if addr.key() == me_key {
                    anyhow::bail!(
                        "{role} 里的 {addr} 是发件人自己 —— 传呼不允许发给自己（自我回声、空转）。\n\
                         ⚠️ 整封都没发 —— 不会只丢这一个收件人。"
                    );
                }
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
        // ⭐ 发信人的声明，原样落库。它**不参与**投递判断（见 `schema::V3`）
        msg.expects_reply = expects_reply;
        // ⭐ 这一轮是怎么起的 —— 决定这封信的 `hop`（`schema::V4`）。
        //   ⚠️ 必须在这里（`post()` 之前）读：`post()` 跑完再读是**另一个时刻**，
        //     而且那时已经晚了（`mail_message.hop` 只能落一次）。
        // ⚠️ 第二项是「不知道本轮谁起的」——`post()` 只能按链根算，
        //    所以这里得把它带出去（见 `post_origin()` 的文档）。
        let (origin, origin_unknown) = self.post_origin();
        msg.origin = origin;
        msg.recipients = to_u
            .iter()
            .map(|a| NewRecipient::to(a.clone()))
            .chain(cc_u.iter().map(|a| NewRecipient::cc(a.clone())))
            .chain(bcc_u.iter().map(|a| NewRecipient::bcc(a.clone())))
            .collect();

        // ── 附件（#1336 阶段 F）──
        //
        // 每条：路径守卫（§六⑨，跟出站循环同一份 `guard_outbound_path`）→
        // 「已在附件根下 ⇒ 引用不拷贝（§六⑪）／否则拷进附件根成新 blob」。
        // ⚠️ **整封拒**：任何一条过不了就整封不发（不留孤儿文件、不丢条）；
        //    prepare 中途 / post 失败时把**本次新拷的**文件删掉（引用的不动）。
        let att_args = attachment_args(&args)?;
        let mut prepared: Vec<PreparedAttachment> = Vec::new();
        let mut new_blob_files: Vec<std::path::PathBuf> = Vec::new();
        if !att_args.is_empty() {
            let roots = legion_core::paths::Roots::try_detect()
                .map_err(|e| anyhow::anyhow!("拿不到附件根（{e}）—— 带附件的信发不出去"))?;
            let att_root = roots.attachments();
            let ob_roots = OutboundRoots {
                attachments: att_root.clone(),
                agent_home: self.fs.root().to_path_buf(),
            };
            for a in &att_args {
                let p = self.fs.resolve(&a.path);
                match prepare_outbound_attachment(&p, &ob_roots) {
                    Ok(prep) => {
                        if prep.created_new_file {
                            new_blob_files.push(att_root.join(&prep.blob_path));
                        }
                        prepared.push(prep);
                    }
                    Err(e) => {
                        for f in &new_blob_files {
                            let _ = std::fs::remove_file(f);
                        }
                        anyhow::bail!(
                            "附件 `{}` 发不出去：{e}\n\
                             ⚠️ 整封都没发 —— 不会只丢这一个附件。",
                            a.path
                        );
                    }
                }
            }
            for (a, p) in att_args.iter().zip(prepared.iter()) {
                msg.attachments.push(NewAttachment {
                    filename: a.filename.clone().or_else(|| {
                        std::path::Path::new(&a.path)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                    }),
                    // ⚠️ mime 不给就 `None` —— 不猜（§六⑩）
                    mime: a.mime.clone(),
                    storage: AttachStorage::Blob {
                        path: p.blob_path.clone(),
                        size: p.size as i64,
                    },
                });
            }
        }

        // ⚠️ SQLite 是阻塞的 ⇒ 别卡在 async 线程上
        let db = self.db.clone();
        let posted = tokio::task::spawn_blocking(move || post(&db, msg)).await;
        let outcome = match posted {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => {
                // post 没落成 ⇒ 本次新拷的 blob 删掉（不留孤儿）；引用的不动
                for f in &new_blob_files {
                    let _ = std::fs::remove_file(f);
                }
                return Err(e.into());
            }
            Err(e) => {
                for f in &new_blob_files {
                    let _ = std::fs::remove_file(f);
                }
                return Err(anyhow::anyhow!("投递任务崩了：{e}"));
            }
        };

        // ⚠️ 2026-11-25：「叫不叫醒」**不再由信里的字段决定** —— 所有信都会被叫醒。
        //    2026-12-03（#1032）：连那个字段本身也删了。这里只剩一句话。
        let wake_note =
            "⚠️ 还没送到 —— 对方空闲时才会收到摘要。要等回音，别在这一轮里空等。".to_string();

        // ⭐ 踩在上限上的那一封要**说出来** —— 它发得出去，但下一跳就会被拒。
        //
        // ⚠️ 这是 #1091 里真实发生过的形状：一天里三封被拒、两封永久消失，
        //    而**最有价值的那封正好是最后一封**（带真样本的反驳）。
        //    他不知道只剩这一封 —— 等对方回了、要补一句，整封被拒。
        //
        // ⚠️ 文案里给的是**动作**（一次性说全），不是又一个数字：
        //    被拦的时候人只读第一句，报数报得再准也没用。
        let hop_note = if outcome.at_hop_limit {
            format!(
                "\n⚠️ 这一封踩在被拒的上限上（第 {} 跳，上限 {HOP_MAX}）—— \
                 他回你之后，你再发就发不出去了。要一次性说全。",
                outcome.hop
            )
        } else {
            String::new()
        };

        // ⭐ 把**刚声明的那句话**回显给发信人 —— 填错时当场看得见。
        //
        // ⚠️ 这跟 `wake_note` 是两个维度：
        //    wake_note 说「他会不会被叫醒」（现在恒是），reply_note 说「他欠不欠你回信」。
        //    两个维度仍然独立：叫醒你，但你不欠我回 —— 这个组合天天在发生。
        let reply_note = if outcome.expects_reply {
            "\n⭐ 已声明「我在等你回信」—— 对方在 inbox 里会看到 expects_reply=true。"
        } else {
            "\n⭐ 已声明「不必回」—— 对方在 inbox 里会看到 expects_reply=false，读过就行。\n\
             （如果你其实在等他答话，就是这里写错了。）"
        };

        // ⭐ 「不知道这一轮谁起的」要**说出来** —— 否则它静默变成 hop 0。
        //
        // ⚠️ 这是 #1238 那一格的另一半：`post()` 只认 `PostOrigin`，而「不知道」
        //    在类型上只能落成 `Fresh`（链根）。`0` 是合法值，所以「漏接了 hook」
        //    和「人起的头」在库里长得一模一样。
        //
        // 第一道防线是 `workbench_wiring.rs` 的装配点计数（结构判据：源码里有几个
        // `Assembled {` 就必须有几处 `with_turn_origin`）。这条是**第二道** ——
        // 万一有人新加一条装配路径忘了接，发第一封信时当场看见，
        // 不用等到「闸门永远不触发」才发现。
        //
        // ⚠️ 不进日志：`~/.legion/logs/` 按 `paths.rs:39` 是「垃圾（可删）」。
        let origin_note = if origin_unknown {
            "\n⚠️ 不知道这一轮是谁起的（本轮起点没接上 / 当前没有轮在跑）—— \
             这一封按「链根」算（hop 0）。如果它其实是被传呼叫醒的，\
             这条链的深度闸不会触发。探针/测试环境正常，生产里该是接线漏了。"
        } else {
            ""
        };

        let att_note = if prepared.is_empty() {
            String::new()
        } else {
            let total: u64 = prepared.iter().map(|p| p.size).sum();
            format!(
                "\n⭐ 已带 {} 个附件（共 {total} 字节）—— 落成 mail_attachment 的 blob 行。",
                prepared.len()
            )
        };

        Ok(serde_json::json!({
            "item": null,
            "status": { "available": true },
            "changed": [outcome.message_id],
            "message": format!(
                "已放进邮局：{count} 个收件人，串 {}。\n{wake_note}{reply_note}{hop_note}{origin_note}{att_note}",
                outcome.thread_id
            ),
            "message_id": outcome.message_id,
            "thread_id": outcome.thread_id,
            "recipients": count,
            // ⚠️ 写重了要**说出来**，不静默合并 —— 否则「我写了 3 个人，
            //    怎么只到 2 个」就成了没处查的谜
            "deduplicated": deduped,
            // ⭐ 带出去的附件（#1336 阶段 F）—— 落库后的真实样子：
            //   `referenced: true` = 引用已有 blob（没拷贝），false = 这次新拷进附件根。
            "attachments": prepared
                .iter()
                .map(|p| {
                    serde_json::json!({
                        "blob_path": p.blob_path,
                        "size_bytes": p.size,
                        "referenced": !p.created_new_file,
                    })
                })
                .collect::<Vec<_>>(),
            "thread_created": outcome.thread_created,
            // ⚠️ 恒 `true`，不再从任何字段算：所有信都会叫醒收件人。
            "wakes_recipient": true,
            // ⭐ 发信人声明的那一句（落库后的真实值，幂等命中时是库里原值）
            "expects_reply": outcome.expects_reply,
            // ⭐ 这一封的**跳深度**（`0` = 链根）。落库的值，幂等命中时是库里原值。
            //   ⚠️ 它**不影响投递**：到顶的信根本落不进来（`post` 返回 `HopExceeded`）。
            "hop": outcome.hop,
            // ⭐ 这一封正好踩在上限上（发得出去，下一跳就被拒）。
            //   给的是结构化字段，不只靠 `message` 里那句中文 ——
            //   渲染层改文案时不至于把「还剩几跳」这个事实一起改没。
            "at_hop_limit": outcome.at_hop_limit,
            // ⭐ **这一轮是谁起的**（`turn_origin.rs`）。
            //
            // 现在只是一条记录（发信人回读自己处在哪一种轮次里）；
            // 下一步 hop 计数读的就是它。⚠️ `null` = 不知道，不是「fresh」。
            "turn_origin": self.turn_origin_value(),
            // ⭐ 上面那个 `null` 的**后果**：这一封的 `hop` 是兜底算出来的
            //    （`post_origin()` 的第二项）。给结构化字段，不只靠 `message`
            //    里那句中文 —— 渲染层改文案时不至于把这个事实一起改没。
            "origin_known": !origin_unknown,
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
    // `blob_path` 在库里是**相对附件根**的路径（`<日期>/legion-mail-…`，#1336 §七.5）——
    // 给 agent 之前拼成绝对路径，否则它照着这个串去 `read` 打不开。
    // ⚠️ `gone` 行一律**不吐** `blob_path`（哪怕库里还留着一个）——
    //    那条路径指向的文件已经没了，吐给 agent 就是一条走不通的路径（§五.4）。
    let blob_path = if at.storage == "gone" {
        None
    } else {
        at.blob_path.as_deref().map(|rel| {
            legion_core::paths::Roots::try_detect()
                .map(|r| r.attachments().join(rel).to_string_lossy().into_owned())
                .unwrap_or_else(|_| rel.to_string())
        })
    };
    // `upstream_refs` 库里是 JSON 串（上游的可重放引用原样搬）—— 能解析就还原成对象。
    let upstream_refs = at.upstream_refs.as_deref().map(|s| {
        serde_json::from_str::<serde_json::Value>(s).unwrap_or_else(|_| serde_json::json!(s))
    });
    // `gone` ⇒ 一句人话（跟正文那边 `body_note` 同一个纪律）：
    // 「曾经有过」不是「本来就没有」。不清 `blob_path` 就是一句指向 / 不存在的路径，
    // 所以这里对 gone 一律不吐 `blob_path`（清扫器那边也已经把它置 NULL）。
    let note = (at.storage == "gone").then_some(
        "附件存过，但已经被清掉了（超过保留期限）。\
         这是「曾经有过」，不是「本来就没有」。",
    );
    serde_json::json!({
        "filename": at.filename,
        // ⚠️ 只给元数据，不给字节 —— 一封带 10 MB 附件的信混进 turn 上下文时
        //    看起来就像一次正常调用。要字节走单独接口。
        "mime": at.mime,
        "size_bytes": at.size_bytes,
        "storage": at.storage,
        "uri": at.uri,
        "blob_path": blob_path,
        "note": note,
        // `unavailable` 时才有：为什么没拿到 + 上游可重放引用（其余格子是 null）
        "unavailable_reason": at.unavailable_reason,
        "upstream_refs": upstream_refs,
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

    let mut out = serde_json::json!({
        "id": v.id,
        "thread_id": v.thread_id,
        "channel": v.channel,
        "direction": v.direction.as_str(),
        "from": v.from.to_string(),
        "from_name": v.from_name,
        "subject": v.subject,
        "created_at": v.created_at,
        "mine": mine_str(v.mine),
        // ⭐ 收件人视角的一句话：发信人说他要不要我回。
        //
        // ⚠️ **原样转述，不做推导。** 这里错过两次：
        //    第一版用「信里那个 disposition 字段要不要叫醒」去回答声明；
        //    第二版按 `mine` 分三档（`to` 算欠回、`cc`/`bcc` 不算）——
        //    那是替发信人做决定。`cc` 的人看到 true 之后回不回，是他的判断。
        // ⚠️ 这个名字必须跟发信人写的那个**一模一样**，包括拼写。
        //    第一版这里叫 `needs_reply`：值转了、名字没转 —— 阿德第一次实测
        //    就发现了（「`expects_reply` 这个键在 inbox 返回里根本不出现」）。
        //    现在键名来自 `legion_core::EXPECTS_REPLY_KEY`（在结构体外面插入）。
        "to": v.to.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
        "cc": v.cc.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
        // ⚠️ 已经按 viewer 重算过 —— 见 `read` 模块文档那张表
        "bcc": v.bcc.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
        "body": body,
        "body_html": body_html,
        "body_ref": body_ref,
        "body_note": body_note,
        "attachments": v.attachments.iter().map(render_attachment).collect::<Vec<_>>(),
    });

    // ⭐ 发信人写的是哪个键，收件人读到的就是哪个键 —— **同一个常量**。
    //
    // ⚠️ `json!` 的键只能是字面量（宏限制），所以这一项单独插。
    //    这不是多余的一步：它把「改名」逼成一个**只有一处**的动作。
    out[legion_core::EXPECTS_REPLY_KEY] = serde_json::json!(v.expects_reply);
    out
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
        let (items, queued, rejected_n) = tokio::task::spawn_blocking(move || {
            let items = inbox(&db, &q)?;
            let queued = queued_count(&db, &me)?;
            // ⭐ 第三个状态：既不是「已投」也不是「排队中」——
            //    那些信在门口就被拒了，**永远不会来**（#1091 §三 1）。
            let rejected_n = rejected_count(&db, &me)?;
            Ok::<_, legion_mail::read::ReadError>((items, queued, rejected_n))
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

        // ⭐ **第三态，不是第四种「没送到」。**
        //
        // ⚠️ 不能拼进上面任何一个分支 —— 被拒的信跟「排队中」的关键区别是
        //    **它永远不会来**。拼进去，人会一直等一封不会到的信（#1091 §三 5）。
        //    它也跟「没人找你」无关：收信人那边看到的正是「他没回我」，
        //    而实际上他回了、被拦在门口。
        let message = if rejected_n > 0 {
            format!(
                "{message}\n\n⚠️ 你有 **{rejected_n} 封没发出去**（在门口就被拒了，对方**永远不会**收到）\
                 —— 取回全文用 `delivery_status(rejected=true)`。\n\
                 这些信没进投递队列，所以它们**不会**在「排队中」里出现。"
            )
        } else {
            message
        };

        Ok(serde_json::json!({
            "item": null,
            "status": { "available": true },
            "changed": [],
            "message": message,
            "count": n,
            "queued_not_delivered": queued,
            // ⭐ 第三态单独一个字段。拼进 `queued_not_delivered` 会被当作
            //    「等一会儿就到」，而它们永远不会到。
            "rejected_not_sent": rejected_n,
            "messages": rendered,
        })
        .to_string())
    }
}

// ═══════════════════ delivery_status（#1207） ═══════════════════

/// `delivery_status` 的执行体 —— 「**我发出去的信**，哪些还没送到」。
///
/// # 三个传呼工具的时间视角
///
/// | 工具 | 回答的时刻 | 问的是 |
/// |---|---|---|
/// | `send_msg` | 现在 | 「我把它放进邮局了」 |
/// | `inbox` | 现在 | 「哪些信已经到我手上了」 |
/// | `delivery_status` | **过去 → 现在** | 「我放进去的那些，到底送到了没」 |
///
/// # ⚠️ 它不修任何东西
///
/// 只读：不重投、不碰 `attempts`、不清 `last_error`。
/// 「failed 的那封要不要重发」和「stuck 的那条腿怎么接」都是人的判断，
/// 不是一次查询该顺手做的事。
///
/// # ⚠️ 默认只看自己发的
///
/// 一个 agent 关心的是「我发出去的信送到没」，不是「整个邮局卡了几封」。
/// 后者是排障视角，用 `all=true` 显式要。
pub struct LegionDeliveryStatusTool {
    db: std::sync::Arc<Db>,
    me: Address,
}

impl LegionDeliveryStatusTool {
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

/// 一次最多列几行（封顶）。跟 `inbox` 同一个理由：
/// 一次拉一万行会把 turn 上下文直接撑爆，而那在调用点看着就是一次成功调用。
const MAX_DELIVERY_ROWS: usize = 200;
const DEFAULT_DELIVERY_ROWS: usize = 50;

/// 「我没发出去的信」—— 在门口就被拒、**永远不会到对方手上**的那些（#1091 §三 1）。
///
/// # 跟默认视图的区别不是过滤条件，是**数据来源**
///
/// | | 默认 | `rejected=true` |
/// |---|---|---|
/// | 查哪张表 | `mail_recipient` | `mail_rejected` |
/// | 会自己好吗 | 会（退避重试） | **不会** |
/// | 该做什么 | 等 / 修路由 | 换个起点重发 |
///
/// 合成一个结果集，人就会对着一封永远不会到的信等下去。
async fn rejected_view(
    db: &std::sync::Arc<Db>,
    me: &Address,
    args: &serde_json::Value,
) -> Result<String> {
    let limit = args
        .get("limit")
        .and_then(|x| x.as_u64())
        .map(|n| (n as usize).clamp(1, MAX_DELIVERY_ROWS))
        .unwrap_or(DEFAULT_DELIVERY_ROWS);

    let db = db.clone();
    let me = me.clone();
    let rows: Vec<RejectedRow> = tokio::task::spawn_blocking(move || rejected(&db, &me, limit))
        .await
        .context("查被拒信的任务崩了")??;

    let total = rows.len();
    // ⭐ 「没有」和「没查成」必须分开 —— 上面 `??` 已经 `?` 出去了，
    //    走到这里一定是真查过。
    if total == 0 {
        return Ok(serde_json::json!({
            "count": 0,
            "items": [],
            "message": "你**没有**发不出去的信。（这是真查过：表在，只是空。）",
        })
        .to_string());
    }

    let mut lines = Vec::with_capacity(total + 3);
    lines.push(format!(
        "你有 **{total} 封没发出去**（在门口就被拒了，对方永远不会收到）。"
    ));
    for (i, r) in rows.iter().enumerate() {
        // ⚠️ 收件人按 `role` 分开写：`cc` 的人在「重发」时不该被当成主收件人。
        let to: Vec<String> = r
            .recipients
            .iter()
            .map(|(a, role)| format!("{a}（{role}）"))
            .collect();
        lines.push(format!(
            "\n{}. 「{}」 · 给 {} · 第 {} 跳（上限 {}）· {}",
            i + 1,
            r.subject,
            to.join("、"),
            r.hop,
            r.max_hop,
            r.created_at
        ));
        // ⚠️ 正文原样贴回去 —— 这是这张表存在的核心理由：
        //    单子那两封「永久消失」丢的是内容，重发时不用重写一遍。
        if let Some(body) = &r.body_text {
            lines.push(format!("   正文：{body}"));
        }
    }
    lines.push(
        "\n\n要重发：这些信**停在原地不会自己好**。得换个起点\
         （人叫你 / 外部事件 = fresh = hop 0），在这条链上再发一次还会被拒。"
            .to_string(),
    );

    let items: Vec<_> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "subject": r.subject,
                "body": r.body_text,
                "recipients": r.recipients.iter().map(|(a, role)| {
                    serde_json::json!({ "addr": a, "role": role })
                }).collect::<Vec<_>>(),
                "hop": r.hop,
                "max_hop": r.max_hop,
                "reason": r.reason,
                "created_at": r.created_at,
            })
        })
        .collect();

    Ok(serde_json::json!({
        "count": total,
        "items": items,
        "message": lines.join("\n"),
    })
    .to_string())
}

#[async_trait]
impl Tool for LegionDeliveryStatusTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("delivery_status")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        // ⭐ `rejected=true` 走另一条完全不同的路（#1091 §三 1）
        //
        // ⚠️ 它不是「多一个过滤器」，是**换一类东西**：
        //    下面那段查的是「进了投递队列、但没送到」（有行、会退避重试），
        //    而这里查的是「在门口就被拒、**从来没进过队列**」。
        //    用 `all=true` 之类去凑会让两个口径混成一个结果集。
        if args
            .get("rejected")
            .and_then(|x| x.as_bool())
            .unwrap_or(false)
        {
            return rejected_view(&self.db, &self.me, &args).await;
        }

        let stuck_secs = args
            .get("stuck_secs")
            .and_then(|x| x.as_i64())
            .unwrap_or(180);
        // ⚠️ 负阈值会让**所有** queued 行都算 stuck（age >= 0 恒 > -1）——
        //    那不是「更严格」，是把「有没有卡住的」这个判断变成恒真。
        //    拒绝，不静默夹到 0：夹了之后调用方会以为自己传的是一个有效阈值。
        if stuck_secs < 0 {
            anyhow::bail!(
                "stuck_secs 不能是负数（收到 {stuck_secs}）—— 负阈值会让所有排队中的信都算卡住，\
                 让「有没有卡住的」变成恒真"
            );
        }
        let all = args.get("all").and_then(|x| x.as_bool()).unwrap_or(false);
        let limit = args
            .get("limit")
            .and_then(|x| x.as_u64())
            .map(|n| (n as usize).clamp(1, MAX_DELIVERY_ROWS))
            .unwrap_or(DEFAULT_DELIVERY_ROWS);

        // ⚠️ `at` 由**这里**取，不由 agent 传 —— agent 不知道现在几点，
        //    让它编一个「现在」只会得到一次静默的错判。
        //    时钟可注入的那一半在库层（`undelivered(db, at, …)`，给测试用）。
        let at = legion_mail::now();
        let db = self.db.clone();
        let at_for_query = at.clone();
        let rows = tokio::task::spawn_blocking(move || undelivered(&db, &at_for_query, stuck_secs))
            .await
            .context("查投递状态的任务崩了")??;

        // ── 默认只看自己发的 ──
        // ⚠️ 比的是 `key()`（local part 小写归一）—— 库里 `from_addr` 存的
        //    就是这个形态（`post` 写的是 `msg.from.key()`）。
        //    拿 `to_string()` 比会永远命中 0 条，而「0 条」和「没有异常」长得一样。
        let my_key = self.me.key();
        let rows: Vec<_> = if all {
            rows
        } else {
            rows.into_iter().filter(|r| r.from_addr == my_key).collect()
        };

        let failed = rows
            .iter()
            .filter(|r| r.kind == UndeliveredKind::Failed)
            .count();
        let stuck = rows
            .iter()
            .filter(|r| r.kind == UndeliveredKind::Stuck)
            .count();
        let total = rows.len();
        let shown: Vec<_> = rows.iter().take(limit).collect();
        let hidden = total.saturating_sub(shown.len());

        let rendered: Vec<_> = shown
            .iter()
            .map(|r| {
                serde_json::json!({
                    "kind": r.kind.as_str(),
                    "addr": r.addr,
                    "from": r.from_addr,
                    "subject": r.subject,
                    "state": r.state,
                    "attempts": r.attempts,
                    "last_error": r.last_error,
                    "age_secs": r.age_secs,
                    // 人读得懂的年龄，省得调用方自己除
                    "age_human": human_age(r.age_secs),
                })
            })
            .collect();

        // ⭐ 「没有」和「没查成」必须分开。
        //    查不成的话上面已经 `?` 出去了 —— 走到这里一定是「真查过」。
        let scope = if all { "全邮局" } else { "你发出的" };
        let message = if total == 0 {
            format!(
                "{scope}信里**没有投递异常的**。\n\
                 ⚠️ 这是「查了、真的没有」—— 查询失败会报错，不会返回这个空结果。"
            )
        } else {
            let mut parts: Vec<String> = Vec::new();
            if failed > 0 {
                parts.push(format!(
                    "**{failed} 封投递失败**（看 `last_error` 说为什么）"
                ));
            }
            if stuck > 0 {
                parts.push(format!(
                    "**{stuck} 封卡在排队**（`attempts` 可能是 0、`last_error` 可能是空 —— \
                     那是「从来没人碰过它」，不是「重试失败」）"
                ));
            }
            let mut m = format!("{scope}信里：{}。", parts.join("；"));
            if hidden > 0 {
                m.push_str(&format!(
                    "\n⚠️ 另有 {hidden} 行没列出来（limit={limit}）—— 不是说没有。"
                ));
            }
            m
        };

        Ok(serde_json::json!({
            "item": null,
            "status": { "available": true },
            "changed": [],
            "message": message,
            "at": at,
            "stuck_secs": stuck_secs,
            "scope": if all { "all" } else { "mine" },
            "counts": { "failed": failed, "stuck": stuck, "total": total },
            "shown": shown.len(),
            "hidden": hidden,
            "rows": rendered,
        })
        .to_string())
    }
}

/// 秒数 → 一句人话（`3h 20m` / `2d 4h` / `45s`）。
///
/// ⚠️ 只给「多久以前」，不给「哪一刻」—— 后者要时区，而这里只要量级。
fn human_age(secs: i64) -> String {
    if secs < 0 {
        // `at` 早于落库时刻（测试会造）—— 如实说，不夹成 0
        return format!("{secs}s（参照时刻早于落信）");
    }
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3600;
    let m = (secs % 3600) / 60;
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m {}s", secs % 60)
    } else {
        format!("{secs}s")
    }
}

// ═══════════════════ mail_contacts（#1283） ═══════════════════

/// `mail_contacts` 的执行体 —— 「授信名单上都有谁」（**只读**）。
///
/// # 它是投影，不是一张要人填的表
///
/// 名单 = 邮局见过的外部地址（入站发件人 ∪ 出站收件人，按 `Address::key()` 去重），
/// 再加上用户打过的标。跟设置 → 授信名单读的是**同一份**
/// `legion_mail::trust::seen_addresses` —— 两处各算一遍迟早漂（#1062 判据 4）。
///
/// # ⚠️ 只读（v1 没有写入口）
///
/// `mail_contact` 是**整机一份**（不分 agent）；而「登记」的根据是**用户**在界面上
/// 亲手点的。要开放写，得另存一栏带 `by` 的「agent 自己的判断」——另开单。
///
/// # ⚠️ 不回 `raw` 原文
///
/// 要原件（微信 openid 的大小写）从 `inbox` 出来的地址里拄 —— 这张表只给 `addr`（key）。
///
/// # ⚠️ 查不了要报错，不能装成空名单
///
/// `seen_addresses` 失败（表不在 / 库坏了）直接 `?` 上去 —— 「查不了」和
/// 「一个人都没见过」对 agent 是两件事。
pub struct LegionMailContactsTool {
    db: std::sync::Arc<Db>,
}

impl LegionMailContactsTool {
    pub fn from_scope(scope: &LegionScope) -> Option<Self> {
        let target = scope.audit_target()?;
        // ⚠️ 跟 send_msg / inbox / delivery_status 同一条：没身份就不装
        //   （装一个一调就报错的空壳比不装更糟）。
        scope.agent_id()?;
        Some(Self {
            db: target.db().clone(),
        })
    }
}

#[async_trait]
impl Tool for LegionMailContactsTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("mail_contacts")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        // 没参数（资源型：空参 = 读）—— 但非空参数也不拒：解一下看是不是合法 JSON
        let _ = parse_args(arguments)?;

        let db = self.db.clone();
        let rows = tokio::task::spawn_blocking(move || legion_mail::trust::seen_addresses(&db))
            .await
            .context("查授信名单的任务崩了")??;

        if rows.is_empty() {
            return Ok(serde_json::json!({
                "count": 0,
                "items": [],
                "message": "还没有见过任何外部地址。（这是真查过：表在，只是空。）",
            })
            .to_string());
        }

        let mut lines = Vec::with_capacity(rows.len() + 3);
        lines.push(format!(
            "授信名单上有 **{}** 个外部地址（只标不拦 —— 未登记 ≠ 坏人，也不影响收信 / 叫醒 / 发信）。",
            rows.len()
        ));
        for (i, r) in rows.iter().enumerate() {
            // ⚠️ `FromTrust::label()` 是给人看的那句：`登记：老婆` / `未登记`
            lines.push(format!(
                "\n{}. {} · {} · 收到 {} 封 · 发出 {} 封 · 最后 {}",
                i + 1,
                r.trust.label(),
                r.addr,
                r.received,
                r.sent,
                r.last_at.as_deref().unwrap_or("—"),
            ));
        }
        lines.push(
            "\n\n⚠️ `登记：名字` 里的名字是**用户**起的，不是发信人自称的 `from_name`。\n\
             要给他打标只能在「设置 → 授信名单」里点 —— 这个工具只读。"
                .to_string(),
        );

        let items: Vec<_> = rows
            .iter()
            .map(|r| {
                let (state, label) = match &r.trust {
                    legion_mail::trust::FromTrust::Registered { label } => {
                        ("registered", Some(label.clone()))
                    }
                    _ => ("unknown", None),
                };
                serde_json::json!({
                    "addr": r.addr,
                    "state": state,
                    "label": label,
                    "received": r.received,
                    "sent": r.sent,
                    "channel": r.channel,
                    "last_at": r.last_at,
                })
            })
            .collect();

        Ok(serde_json::json!({
            "count": rows.len(),
            "items": items,
            "message": lines.join("\n"),
        })
        .to_string())
    }
}
