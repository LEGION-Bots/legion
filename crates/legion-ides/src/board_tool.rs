//! **`legion_board_*` 五个工具的执行体**（#1748 / P2 + P4 —— 部门白板）。
//!
//! | 工具 | 干什么 |
//! |---|---|
//! | [`LegionBoardListTool`] | 看**本部门**的板：章程 / 公告 / 最近 propose |
//! | [`LegionBoardReadTool`] | 一条帖全文 + 回复（并按 kind 推对应水位） |
//! | [`LegionBoardPostTool`] | 发 charter / notice / propose |
//! | [`LegionBoardReplyTool`] | 回一条 propose（@ 谁只叫醒谁） |
//! | [`LegionBoardDecideTool`] | 给一条 propose 拍板（accepted 自动建待办；谁都能拍） |
//!
//! # 三条贯穿全部 4 条工具的规矩
//!
//! ## ① 身份**从装配点拿**，不是参数
//!
//! `Author::agent(agent_id)` 由 [`BoardCtx`] 在构造时从 [`LegionScope`] 读一次；
//! 「我在哪个部门」也由它推（[`legion_core::board::section_of_agent`]）——
//! **两个都不是参数**。做成参数就等于让 agent 自己挑一个部门去读 / 写
//! （V10 的部门隔离当场失效），或者冒名 `user` 发 charter（V5′ 的出处也失效）。
//!
//! ## ② 返回值是**统一信封**（跟 todo 那 9 条同一个形状）
//!
//! ```jsonc
//! { "items": ..., "status": { ... }, "changed": [ ... ] }
//! ```
//!
//! 失败也是信封：`{ error, message, hint, status, changed: [] }`。
//! 只有**内部错误**（库挂了、参数不是 JSON）才 `Err`。
//!
//! ## ③ 通知**只发 1:1 那三条例外**（设计稿 v5.1 §5）
//!
//! | 事件 | 谁被叫醒 |
//! |---|---|
//! | `propose` 发出去 | **只有 `ask` 那一个人**（1 封，`expects_reply=false`） |
//! | `reply` 正文里 `@<成员 id>` | **只有被 @ 的人**（每人 1 封） |
//! | `notice` 且 `urgent = true` | **本部门每个成员**（除作者本人，每人 1 封，V4） |
//! | 其他（charter / 普通 notice / 不带 @ 的 reply） | **谁都不叫醒** |
//!
//! ⚠️ 发信逻辑不在本文件 —— 在 [`crate::board_notify`]（`pub`）：P3 的 Tauri command 层
//! 写 notice / propose 走同一份，不另抄一份叫醒规则。
//!
//! ⚠️ **发不出去不拖垮业务**：帖子已经在库里了 —— 失败写进返回的 `status.notify`
//! （`sent: false` + `why`），让 agent 看到并自己转达，而不是整条写失败。

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::{json, Value};

use crate::board_notify::BoardNotify;
use crate::scope::LegionScope;
use crate::tools::platform_spec;
use legion_core::board::{self, BoardError};
use legion_core::db::Db;
use legion_core::domain::board::{
    Author, AuthorKind, BoardPost, BoardPostInput, Evidence, PostKind, PostState, Section,
};

/// `legion_board_list` 的 `limit` 默认 / 上限（跟 `legion_todo_list` 同一套数）。
pub(crate) const DEFAULT_LIMIT: usize = 20;
pub(crate) const MAX_LIMIT: usize = 200;

// ───────────────────────── 上下文 ─────────────────────────

/// 4 个工具共用的「我是谁 + 我读写哪个库 + 出站闸用什么名册」。
///
/// ⚠️ 身份只在装配点读一次（[`BoardCtx::from_scope`]），之后不可变。
#[derive(Clone)]
pub(crate) struct BoardCtx {
    pub(crate) db: Arc<Db>,
    /// agent id（不是 `agent:xxx` 那个编码 —— `Author::agent` 会自己包）。
    pub(crate) agent_id: String,
    /// 出站闸的在册名册（`agent@legion.local` 的 local part 必须在里面）。
    ///
    /// 生产：`mail_tool::default_local_roster()`（读 profiles 目录）。
    /// 测试：固定名单（不依赖本机恰好装了哪些 profile）。
    roster: legion_mail::outbound::LocalRoster,
}

impl BoardCtx {
    /// 从装配点拿「身份 + 库」；缺任何一样就 `None` ⇒ **不装这 4 个工具**。
    ///
    /// ⚠️ 不装空壳（同 todo / send_msg 的判据）：装一个一调就报「你没身份」的工具，
    /// agent 会以为工具坏了去排查，而不是当成「我这里没这个能力」。
    pub(crate) fn from_scope(scope: &LegionScope) -> Option<Self> {
        let target = scope.audit_target()?;
        let agent_id = scope.agent_id()?;
        Some(Self {
            db: target.db().clone(),
            agent_id: agent_id.to_string(),
            roster: crate::mail_tool::default_local_roster(),
        })
    }

    /// 出站通知 —— 工具与 P3 的 Tauri command 共用 `board_notify` 那一份（含同一份名册）。
    fn notifier(&self) -> BoardNotify {
        BoardNotify::new(Arc::clone(&self.db)).with_roster(Arc::clone(&self.roster))
    }

    /// 测试用：直接给库 + 身份。名册默认是空的（谁都不在册 ⇒ 发信会被出站闸拦下，
    /// 并在 `status.notify` 里如实写出 `sent: false`）；要发信就 `with_roster`。
    #[cfg(test)]
    pub(crate) fn with_identity(db: Arc<Db>, agent_id: &str) -> Self {
        Self {
            db,
            agent_id: agent_id.to_string(),
            roster: Arc::new(|| Ok(std::collections::BTreeSet::new())),
        }
    }

    /// 测试用：固定一份在册名单。
    #[cfg(test)]
    pub(crate) fn with_roster(mut self, ids: &[&str]) -> Self {
        let set: std::collections::BTreeSet<String> = ids.iter().map(|s| s.to_string()).collect();
        self.roster = Arc::new(move || Ok(set.clone()));
        self
    }
}

// ───────────────────────── 参数 / 信封 ─────────────────────────

fn parse_args(arguments: &str) -> Result<Value> {
    if arguments.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(arguments)
        .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))
}

/// 取一个可选字符串参数：缺 / null / 不是字符串 ⇒ `None`。
fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(|v| v.as_str()).map(str::to_string)
}

/// 失败信封 —— 跟成功同一个形状，`changed` 一定空。
fn fail(error: &str, message: impl Into<String>, hint: impl Into<String>, status: Value) -> Value {
    json!({
        "error": error,
        "message": message.into(),
        "hint": hint.into(),
        "status": status,
        "changed": [],
    })
}

fn bad_arg(
    ctx: &BoardCtx,
    error: &str,
    message: impl Into<String>,
    hint: impl Into<String>,
) -> Value {
    fail(error, message, hint, json!({ "agentId": ctx.agent_id }))
}

/// 必填的 id 字符串：缺 / 空串 ⇒ 当场拒（不猜「最近那条」）。
fn req_id(args: &Value, ctx: &BoardCtx) -> Result<String, Value> {
    match args.get("id").and_then(|v| v.as_str()).map(str::trim) {
        Some(s) if !s.is_empty() => Ok(s.to_string()),
        _ => Err(bad_arg(
            ctx,
            "board_missing_id",
            "缺 `id`：要读 / 回哪一条？",
            "先用 `legion_board_list` 拿本部门的帖子 id（别猜）—— 那串来自总结里提示的 id 也行。",
        )),
    }
}

/// 必填的非空字符串。
fn req_text(args: &Value, key: &str, ctx: &BoardCtx) -> Result<String, Value> {
    match args.get(key).and_then(|v| v.as_str()).map(str::trim) {
        Some(s) if !s.is_empty() => Ok(s.to_string()),
        _ => Err(bad_arg(
            ctx,
            "board_missing_arg",
            format!("`{key}` 必填，且不能是空串。"),
            "按 input_schema 补齐必填字段再来 —— 缺了它的帖子没有意义，库也不会替你编。",
        )),
    }
}

/// `limit`：默认 20，上限 200；超限**报错**（不静默截断）。
fn arg_limit(args: &Value, ctx: &BoardCtx) -> Result<usize, Value> {
    let Some(raw) = args.get("limit") else {
        return Ok(DEFAULT_LIMIT);
    };
    let Some(n) = raw.as_u64() else {
        return Err(bad_arg(
            ctx,
            "board_bad_limit",
            "`limit` 要是正整数。",
            format!("不传就用默认 {DEFAULT_LIMIT}。"),
        ));
    };
    let n = n as usize;
    if n == 0 || n > MAX_LIMIT {
        return Err(bad_arg(
            ctx,
            "board_limit_exceeded",
            format!("`limit` 只能是 1..={MAX_LIMIT}，收到 {n}。"),
            "要全貌就自己分页，别一次拉太多 —— 看总数用 status.proposeTotal。",
        ));
    }
    Ok(n)
}

/// 我在哪个部门。
///
/// ⚠️ 不是参数 —— 身份由装配点给（V10）。
fn my_section(ctx: &BoardCtx) -> Result<Section, Value> {
    match board::section_of_agent(&ctx.db, &ctx.agent_id) {
        Ok(Some(s)) => Ok(s),
        Ok(None) => Err(fail(
            "board_no_section",
            format!("你（{}）现在不在任何部门白板里。", ctx.agent_id),
            "部门白板是按部门分的 —— 让用户把你加进一个部门（侧栏「部门白板」）。\
             ⚠️ 这不是工具坏了，也别去试别的部门的板。",
            json!({ "agentId": ctx.agent_id }),
        )),
        Err(e) => Err(fail(
            "board_db_error",
            format!("读库失败：{e}"),
            "稍后再试。",
            json!({}),
        )),
    }
}

fn post_not_found(ctx: &BoardCtx, id: &str) -> Value {
    fail(
        "board_post_not_found",
        format!("这条帖不在你部门的白板上（或不存在）：{id}"),
        "⚠️ 别的部门的帖子 id 拿不到 —— 部门之间互不可见。\
         用 `legion_board_list` 拿本部门真实的 id（别猜 id）。",
        json!({ "agentId": ctx.agent_id, "id": id }),
    )
}

fn board_err(ctx: &BoardCtx, e: BoardError) -> Value {
    match e {
        BoardError::Invalid(m) => fail(
            "board_invalid",
            m,
            "按返回的 message 改参数再来 —— schema 里写清了每个字段的形状 / 必填。",
            json!({ "agentId": ctx.agent_id }),
        ),
        BoardError::NotFound(m) => fail(
            "board_post_not_found",
            m,
            "⚠️ 拿别的部门的 id 来读 / 回都拿不到。用 `legion_board_list` 拿本部门真实的 id。",
            json!({ "agentId": ctx.agent_id }),
        ),
        BoardError::Db(e) => fail(
            "board_db_error",
            format!("读库失败：{e}"),
            "稍后再试。",
            json!({}),
        ),
    }
}

fn status_post_total(ctx: &BoardCtx, sec: &Section) -> Value {
    match board::hint_counts(&ctx.db, &sec.id, &ctx.agent_id) {
        Ok(h) => json!({
            "myOpenProposes": h.my_open_proposes,
            "repliedToMine": h.replied_to_mine,
            "newProposes": h.new_proposes,
        }),
        // 读失败不给假 0 —— 给 null（「不知道」不是 0）
        Err(_) => Value::Null,
    }
}

// ══════════════════════════════ 读 ══════════════════════════════

/// `legion_board_list` —— 看本部门的板。
pub struct LegionBoardListTool {
    ctx: BoardCtx,
}

impl LegionBoardListTool {
    pub(crate) fn new(ctx: BoardCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionBoardListTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_board_list")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let sec = match my_section(&self.ctx) {
            Ok(s) => s,
            Err(v) => return Ok(v.to_string()),
        };
        let limit = match arg_limit(&args, &self.ctx) {
            Ok(n) => n,
            Err(v) => return Ok(v.to_string()),
        };
        let view = match board::board(&self.ctx.db, &sec.id) {
            Ok(v) => v,
            Err(e) => return Ok(board_err(&self.ctx, e).to_string()),
        };
        let total = view.proposes.len();
        let has_more = total > limit;
        let proposes: Vec<BoardPost> = view.proposes.into_iter().take(limit).collect();
        let cursor = board::cursor(&self.ctx.db, &sec.id, &self.ctx.agent_id).ok();

        Ok(json!({
            "section": view.section,
            "charters": view.charters,
            "notices": view.notices,
            "proposes": proposes,
            "status": {
                "proposeTotal": total,
                "hasMore": has_more,
                "limit": limit,
                "cursor": cursor,
                "counts": status_post_total(&self.ctx, &sec),
            },
            "changed": [],
        })
        .to_string())
    }
}

/// `legion_board_read` —— 一条帖全文 + 回复，并推对应水位。
pub struct LegionBoardReadTool {
    ctx: BoardCtx,
}

impl LegionBoardReadTool {
    pub(crate) fn new(ctx: BoardCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionBoardReadTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_board_read")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let id = match req_id(&args, &self.ctx) {
            Ok(id) => id,
            Err(v) => return Ok(v.to_string()),
        };
        let sec = match my_section(&self.ctx) {
            Ok(s) => s,
            Err(v) => return Ok(v.to_string()),
        };
        let Some(post) = (match board::post(&self.ctx.db, &sec.id, &id) {
            Ok(p) => p,
            Err(e) => return Ok(board_err(&self.ctx, e).to_string()),
        }) else {
            return Ok(post_not_found(&self.ctx, &id).to_string());
        };

        // 回的是 reply ⇒ 把它的父 propose 和整串回复一起带回来（否则读回复看不到上下文）。
        let (root, replies): (Option<BoardPost>, Vec<BoardPost>) = match post.kind {
            PostKind::Reply => {
                let root_id = post.reply_to.clone().unwrap_or_default();
                match board::read_post(&self.ctx.db, &sec.id, &root_id) {
                    Ok(Some(t)) => (Some(t.post), t.replies),
                    _ => (None, Vec::new()),
                }
            }
            PostKind::Propose => {
                let replies = board::read_post(&self.ctx.db, &sec.id, &id)
                    .ok()
                    .flatten()
                    .map(|t| t.replies)
                    .unwrap_or_default();
                (None, replies)
            }
            _ => (None, Vec::new()),
        };

        // ⚠️ 水位推进（v5.1 拆两列）：
        //   · 读一条 propose ⇒ 只推 `last_propose_seq`
        //   · 读一条挂在我 propose 下的 reply ⇒ 只推 `last_reply_seq`
        //   · 读别的 reply / charter / notice ⇒ 什么都不推
        let mut advanced: Option<&str> = None;
        match post.kind {
            PostKind::Propose => {
                if let Err(e) = board::advance_propose_cursor(
                    &self.ctx.db,
                    &sec.id,
                    &self.ctx.agent_id,
                    post.seq,
                ) {
                    return Ok(fail(
                        "board_db_error",
                        format!("推读水位失败：{e}"),
                        "帖读到了，只是水位没推上 —— 下次再读一次就好。",
                        json!({ "agentId": self.ctx.agent_id }),
                    )
                    .to_string());
                }
                advanced = Some("propose");
            }
            PostKind::Reply => {
                if let Some(r) = &root {
                    if r.author_kind == AuthorKind::Agent && r.author_id == self.ctx.agent_id {
                        if let Err(e) = board::advance_reply_cursor(
                            &self.ctx.db,
                            &sec.id,
                            &self.ctx.agent_id,
                            post.seq,
                        ) {
                            return Ok(fail(
                                "board_db_error",
                                format!("推读水位失败：{e}"),
                                "帖读到了，只是水位没推上 —— 下次再读一次就好。",
                                json!({ "agentId": self.ctx.agent_id }),
                            )
                            .to_string());
                        }
                        advanced = Some("reply");
                    }
                }
            }
            _ => {}
        }

        let cursor = board::cursor(&self.ctx.db, &sec.id, &self.ctx.agent_id).ok();
        Ok(json!({
            "post": post,
            "propose": root,
            "replies": replies,
            "status": {
                "cursor": cursor,
                "cursorAdvanced": advanced,
                "counts": status_post_total(&self.ctx, &sec),
            },
            "changed": [],
        })
        .to_string())
    }
}

// ══════════════════════════════ 写 ══════════════════════════════

/// `legion_board_post` —— 发 charter / notice / propose。
pub struct LegionBoardPostTool {
    ctx: BoardCtx,
}

impl LegionBoardPostTool {
    pub(crate) fn new(ctx: BoardCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionBoardPostTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_board_post")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let kind_s = match req_text(&args, "kind", &self.ctx) {
            Ok(s) => s,
            Err(v) => return Ok(v.to_string()),
        };
        let kind = match PostKind::parse(&kind_s) {
            Some(PostKind::Reply) => {
                return Ok(bad_arg(
                    &self.ctx,
                    "board_use_reply_tool",
                    "回一条 propose 用 `legion_board_reply`，不是 `legion_board_post`。",
                    "kind=reply 只走 legion_board_reply（那里才有 @ 叫醒的规矩）。",
                )
                .to_string())
            }
            Some(k) => k,
            None => {
                return Ok(bad_arg(
                    &self.ctx,
                    "board_bad_kind",
                    format!("kind 只能是 charter / notice / propose，收到 `{kind_s}`。"),
                    "charter=章程（置顶块）· notice=公告 · propose=请人拍板的提议。",
                )
                .to_string())
            }
        };

        let title = match req_text(&args, "title", &self.ctx) {
            Ok(s) => s,
            Err(v) => return Ok(v.to_string()),
        };
        let body = match req_text(&args, "body", &self.ctx) {
            Ok(s) => s,
            Err(v) => return Ok(v.to_string()),
        };

        let evidence = match opt_str(&args, "evidence") {
            None => None,
            Some(s) => match Evidence::parse(s.trim()) {
                Some(e) => Some(e),
                None => {
                    return Ok(bad_arg(
                        &self.ctx,
                        "board_bad_evidence",
                        format!("evidence 只认 verified / inferred / unverified（存码，不写中文），收到 `{s}`。"),
                        "三档：verified 核过 · inferred 推演 · unverified 未核。",
                    )
                    .to_string())
                }
            },
        };

        let refs: Vec<String> = match args.get("refs") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.to_string())
                .collect(),
            Some(_) => {
                return Ok(bad_arg(
                    &self.ctx,
                    "board_bad_refs",
                    "`refs` 要是字符串数组（自由文本，可选）。",
                    "例：[\"某条出处\"]。",
                )
                .to_string())
            }
        };

        // `ask` 允许写 `agent:cet`（assignee 那套编码）—— 统一成裸 id 存。
        let ask = opt_str(&args, "ask")
            .map(|s| s.trim().trim_start_matches("agent:").to_string())
            .filter(|s| !s.is_empty());

        let sec = match my_section(&self.ctx) {
            Ok(s) => s,
            Err(v) => return Ok(v.to_string()),
        };

        let input = BoardPostInput {
            section_id: sec.id.clone(),
            kind,
            title,
            body,
            wish: opt_str(&args, "wish"),
            why: opt_str(&args, "why"),
            evidence,
            scope: opt_str(&args, "scope"),
            ask,
            cost: opt_str(&args, "cost"),
            refs,
            urgent: args.get("urgent").and_then(Value::as_bool).unwrap_or(false),
            valid_until: opt_str(&args, "validUntil"),
            review_by: opt_str(&args, "reviewBy"),
            supersedes: opt_str(&args, "supersedes"),
            reply_to: None,
        };

        let author = Author::agent(&self.ctx.agent_id);
        let post = match board::create_post(&self.ctx.db, &input, &author) {
            Ok(p) => p,
            Err(e) => return Ok(board_err(&self.ctx, e).to_string()),
        };

        // ⭐ 叫醒规则只一份（`board_notify::notify_post`）：propose → ask；urgent notice → 全员。
        let notify = self.ctx.notifier().notify_post(&author, &post);

        Ok(json!({
            "post": post,
            "status": {
                "section": sec.name,
                "notify": notify,
                "counts": status_post_total(&self.ctx, &sec),
            },
            "changed": [post.id],
        })
        .to_string())
    }
}

/// `legion_board_reply` —— 回一条 propose（@ 谁只叫醒谁）。
pub struct LegionBoardReplyTool {
    ctx: BoardCtx,
}

impl LegionBoardReplyTool {
    pub(crate) fn new(ctx: BoardCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionBoardReplyTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_board_reply")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let id = match req_id(&args, &self.ctx) {
            Ok(id) => id,
            Err(v) => return Ok(v.to_string()),
        };
        let body = match req_text(&args, "body", &self.ctx) {
            Ok(s) => s,
            Err(v) => return Ok(v.to_string()),
        };
        let sec = match my_section(&self.ctx) {
            Ok(s) => s,
            Err(v) => return Ok(v.to_string()),
        };

        let author = Author::agent(&self.ctx.agent_id);
        let post = match board::reply(&self.ctx.db, &sec.id, &id, &body, &author) {
            Ok(p) => p,
            Err(e) => return Ok(board_err(&self.ctx, e).to_string()),
        };

        // 父 propose + 成员名单 + @ 解析 —— 全在 `board_notify::notify_reply`（界面那条路也调它）。
        let (mentions, notify) =
            self.ctx
                .notifier()
                .notify_reply(&author, &post, &self.ctx.agent_id);

        Ok(json!({
            "post": post,
            "status": {
                "section": sec.name,
                "mentioned": mentions,
                "notify": notify,
                "counts": status_post_total(&self.ctx, &sec),
            },
            "changed": [post.id],
        })
        .to_string())
    }
}

/// `legion_board_decide` —— 给本部门一条 propose 拍板（**谁都能拍**，没有权限门）。
pub struct LegionBoardDecideTool {
    ctx: BoardCtx,
}

impl LegionBoardDecideTool {
    pub(crate) fn new(ctx: BoardCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionBoardDecideTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_board_decide")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let id = match req_id(&args, &self.ctx) {
            Ok(id) => id,
            Err(v) => return Ok(v.to_string()),
        };
        let state_s = args
            .get("state")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let state = match PostState::parse(state_s) {
            Some(s) if s != PostState::Open => s,
            _ => {
                return Ok(bad_arg(
                    &self.ctx,
                    "board_bad_state",
                    format!("state 只能是 accepted / rejected / withdrawn，收到 `{state_s}`。"),
                    "accepted 采纳（自动建待办）/ rejected 拒绝（带 reason）/ withdrawn 撤回。",
                )
                .to_string())
            }
        };
        let outcome = opt_str(&args, "outcome");
        let reason = opt_str(&args, "reason");
        let sec = match my_section(&self.ctx) {
            Ok(s) => s,
            Err(v) => return Ok(v.to_string()),
        };
        let decided_by = format!("agent:{}", self.ctx.agent_id);
        // 拍板回复的标签（中文常量）；界面那边走 i18n
        let label = match state {
            PostState::Accepted => "采纳",
            PostState::Rejected => "驳回",
            PostState::Withdrawn => "撤回",
            PostState::Open => unreachable!("上面已经拒了 open"),
        };
        let post = match board::decide(
            &self.ctx.db,
            &sec.id,
            &id,
            board::Decision {
                state,
                outcome: outcome.as_deref(),
                reason: reason.as_deref(),
                decided_by: &decided_by,
                label,
            },
        ) {
            Ok(p) => p,
            Err(e) => return Ok(board_err(&self.ctx, e).to_string()),
        };

        Ok(json!({
            "post": post,
            "status": {
                "section": sec.name,
                "counts": status_post_total(&self.ctx, &sec),
            },
            "changed": [post.id],
        })
        .to_string())
    }
}

// ══════════════════════════════════ 测试 ══════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board_notify::mentioned_members;

    fn fresh() -> Arc<Db> {
        let db = Db::open_in_memory().unwrap();
        legion_core::todo::migrate(&db).unwrap();
        board::migrate(&db).unwrap();
        legion_mail::schema::migrate(&db).unwrap();
        Arc::new(db)
    }

    /// 固定一份名册（不读磁盘）—— 测试的成败不能取决于这台机器装了什么 profile。
    fn ctx(db: &Arc<Db>, agent: &str) -> BoardCtx {
        BoardCtx::with_identity(Arc::clone(db), agent).with_roster(&["cet", "er", "xiao"])
    }

    async fn call(tool: &dyn Tool, args: Value) -> Value {
        let s = tool.call(&args.to_string()).await.unwrap();
        serde_json::from_str(&s).unwrap()
    }

    fn scalar(db: &Db, sql: &str) -> i64 {
        db.with(|c| {
            let n: i64 = c.query_row(sql, [], |r| r.get(0))?;
            Ok(n)
        })
        .unwrap()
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

    fn mail_total(db: &Db) -> i64 {
        scalar(db, "SELECT count(*) FROM mail_message")
    }

    fn propose_args(title: &str) -> Value {
        json!({
            "kind": "propose",
            "title": title,
            "body": "展开说清",
            "wish": "我希望这样",
            "why": "因为查过",
            "evidence": "verified"
        })
    }

    fn mk(db: &Arc<Db>, members: &[&str], lead: Option<&str>) {
        board::create_section(
            db,
            "开发",
            &members.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            lead,
        )
        .unwrap();
    }

    // ─────────────────── V5′：agent 也能写 charter / notice，作者是它自己 ───────────────────

    #[tokio::test]
    async fn v5_prime_agent_能写_charter_and_notice_作者平台填() {
        let db = fresh();
        mk(&db, &["cet", "er"], Some("er"));
        let tool = LegionBoardPostTool::new(ctx(&db, "cet"));

        // 就算 agent 想冒充 user（参数是自由 JSON）也不认 —— 作者从装配点来
        let out = call(
            &tool,
            json!({
                "kind": "charter",
                "title": "目标",
                "body": "把白板做出来",
                "authorKind": "user",
                "authorId": "user"
            }),
        )
        .await;
        assert_eq!(out["post"]["kind"], "charter");
        assert_eq!(out["post"]["authorKind"], "agent");
        assert_eq!(out["post"]["authorId"], "cet");
        assert_eq!(out["post"]["version"], 1);
        assert_eq!(out["changed"][0], out["post"]["id"]);

        let out = call(
            &tool,
            json!({ "kind": "notice", "title": "公告", "body": "下月目标" }),
        )
        .await;
        assert_eq!(out["post"]["kind"], "notice");
        assert_eq!(out["post"]["authorKind"], "agent");
        assert_eq!(out["post"]["authorId"], "cet");

        assert_eq!(mail_total(&db), 0, "charter / notice 不叫醒谁（0 封）");
    }

    // ─────────────────── V6：propose 只给 ask 那一个人 1 封 ───────────────────

    #[tokio::test]
    async fn v6_propose_没领队_只给_user_发恰好_1_封() {
        let db = fresh();
        mk(&db, &["cet", "er", "xiao"], None);
        let tool = LegionBoardPostTool::new(ctx(&db, "cet"));

        let out = call(&tool, propose_args("加一条白板")).await;
        assert_eq!(out["post"]["ask"], "user", "没领队 ⇒ 缺省落 user（V12′）");
        assert_eq!(out["post"]["evidence"], "verified", "evidence 存码");
        assert_eq!(out["status"]["notify"]["sent"], true);
        assert_eq!(mail_total(&db), 1, "V6：恰好 1 封");
        assert_eq!(
            recipients(&db),
            vec!["user@legion.local".to_string()],
            "V6：同部门其他成员 0 封"
        );
        assert_eq!(
            scalar(&db, "SELECT expects_reply FROM mail_message"),
            0,
            "expects_reply=false（不必回）"
        );
    }

    #[tokio::test]
    async fn v6_propose_有领队_缺省_ask_落领队_且只它收到() {
        let db = fresh();
        mk(&db, &["cet", "er", "xiao"], Some("er"));
        let tool = LegionBoardPostTool::new(ctx(&db, "cet"));
        let out = call(&tool, propose_args("领队拍板")).await;
        assert_eq!(out["post"]["ask"], "er");
        assert_eq!(mail_total(&db), 1);
        assert_eq!(recipients(&db), vec!["er@legion.local".to_string()]);
        // 邮件里要点出这条 propose 的 id（能回去读）
        let pid = out["post"]["id"].as_str().unwrap();
        let body: String = db
            .with(|c| {
                let b: String =
                    c.query_row("SELECT body_text FROM mail_message", [], |r| r.get(0))?;
                Ok(b)
            })
            .unwrap();
        assert!(body.contains(pid), "传呼正文带 propose id：{body}");
        assert!(body.contains("领队拍板"));
    }

    #[tokio::test]
    async fn propose_ask_传_agent_前缀会归一_ask_是自己的时候不发信() {
        let db = fresh();
        mk(&db, &["cet", "er"], None);
        let tool = LegionBoardPostTool::new(ctx(&db, "cet"));

        let mut a = propose_args("请 er 看");
        a["ask"] = json!("agent:er");
        let out = call(&tool, a).await;
        assert_eq!(out["post"]["ask"], "er", "agent: 前缀归一成裸 id");
        assert_eq!(recipients(&db), vec!["er@legion.local".to_string()]);

        let before = mail_total(&db);
        let mut a = propose_args("自己拍板");
        a["ask"] = json!("cet");
        let out = call(&tool, a).await;
        assert_eq!(out["status"]["notify"]["sent"], false, "不给自己发传呼");
        assert_eq!(mail_total(&db), before, "一封都没多发");
    }

    #[tokio::test]
    async fn ask_不在名册上_帖子照样落库_但如实报_notify_失败() {
        let db = fresh();
        mk(&db, &["cet", "er"], None);
        let tool = LegionBoardPostTool::new(ctx(&db, "cet"));
        let mut a = propose_args("打错的 ask");
        a["ask"] = json!("没这个人");
        let out = call(&tool, a).await;
        assert!(
            out["post"]["id"].is_string(),
            "帖已经落库了 —— 不因为通知失败回滚"
        );
        assert_eq!(out["status"]["notify"]["sent"], false);
        assert!(out["status"]["notify"]["why"]
            .as_str()
            .unwrap()
            .contains("出站闸"));
        assert_eq!(mail_total(&db), 0);
    }

    // ─────────────────── V7：charter / notice 不可回，propose 可回 ───────────────────

    #[tokio::test]
    async fn v7_charter_和_notice_不能回_propose_可以回() {
        let db = fresh();
        mk(&db, &["cet", "er"], None);
        let poster = LegionBoardPostTool::new(ctx(&db, "cet"));
        let charter = call(
            &poster,
            json!({ "kind": "charter", "title": "目标", "body": "正文" }),
        )
        .await;
        let notice = call(
            &poster,
            json!({ "kind": "notice", "title": "公告", "body": "正文" }),
        )
        .await;

        let replier = LegionBoardReplyTool::new(ctx(&db, "er"));
        for target in [&charter, &notice] {
            let out = call(
                &replier,
                json!({ "id": target["post"]["id"], "body": "插一句" }),
            )
            .await;
            assert_eq!(out["error"], "board_invalid", "V7：不能回：{out}");
            assert!(out["changed"].as_array().unwrap().is_empty());
        }

        let propose = call(&poster, propose_args("可以回的")).await;
        let out = call(
            &replier,
            json!({ "id": propose["post"]["id"], "body": "我觉得行" }),
        )
        .await;
        assert_eq!(out["post"]["kind"], "reply");
        assert_eq!(out["post"]["authorKind"], "agent");
        assert_eq!(out["post"]["authorId"], "er");
        assert_eq!(out["post"]["replyTo"], propose["post"]["id"]);
    }

    #[tokio::test]
    async fn kind_reply_要走_legion_board_reply() {
        let db = fresh();
        mk(&db, &["cet"], None);
        let tool = LegionBoardPostTool::new(ctx(&db, "cet"));
        let out = call(&tool, json!({ "kind": "reply", "title": "t", "body": "b" })).await;
        assert_eq!(out["error"], "board_use_reply_tool");
    }

    #[tokio::test]
    async fn propose_缺必填_被拒_evidence_写了中文也拒() {
        let db = fresh();
        mk(&db, &["cet"], None);
        let tool = LegionBoardPostTool::new(ctx(&db, "cet"));

        let mut a = propose_args("缺 wish");
        a.as_object_mut().unwrap().remove("wish");
        let out = call(&tool, a).await;
        assert_eq!(out["error"], "board_invalid");

        let mut a = propose_args("中文 evidence");
        a["evidence"] = json!("核过");
        let out = call(&tool, a).await;
        assert_eq!(out["error"], "board_bad_evidence");

        assert_eq!(mail_total(&db), 0, "被拒的帖不发通知");
    }

    // ─────────────────── V10：部门隔离（工具侧） ───────────────────

    #[tokio::test]
    async fn v10_别的部门的_post_id_读不到也回不了_列表只看自己部门() {
        let db = fresh();
        board::create_section(&db, "开发", &["cet".to_string()], None).unwrap();
        board::create_section(&db, "设计", &["er".to_string()], None).unwrap();

        // cet 在「开发」发一条 propose
        let poster = LegionBoardPostTool::new(ctx(&db, "cet"));
        let p = call(&poster, propose_args("开发的提议")).await;
        let pid = p["post"]["id"].as_str().unwrap().to_string();

        // er 在「设计」：读不到
        let out = call(
            &LegionBoardReadTool::new(ctx(&db, "er")),
            json!({ "id": pid }),
        )
        .await;
        assert_eq!(out["error"], "board_post_not_found");
        // er 也回不了（别的部门的 propose ⇒ 一律拒）
        let out = call(
            &LegionBoardReplyTool::new(ctx(&db, "er")),
            json!({ "id": pid, "body": "越界回复" }),
        )
        .await;
        assert_eq!(out["error"], "board_post_not_found");

        // er 的 list 只看得到「设计」的板（不带别的部门）
        let out = call(&LegionBoardListTool::new(ctx(&db, "er")), json!({})).await;
        assert_eq!(out["section"]["name"], "设计");
        assert!(out["proposes"].as_array().unwrap().is_empty());
        assert!(out["charters"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn 不在任何部门_四条工具都是_board_no_section() {
        let db = fresh();
        let out = call(&LegionBoardListTool::new(ctx(&db, "cet")), json!({})).await;
        assert_eq!(out["error"], "board_no_section");
        let out = call(
            &LegionBoardReadTool::new(ctx(&db, "cet")),
            json!({ "id": "whatever" }),
        )
        .await;
        assert_eq!(out["error"], "board_no_section");
        let out = call(
            &LegionBoardPostTool::new(ctx(&db, "cet")),
            json!({ "kind": "notice", "title": "t", "body": "b" }),
        )
        .await;
        assert_eq!(out["error"], "board_no_section");
        let out = call(
            &LegionBoardReplyTool::new(ctx(&db, "cet")),
            json!({ "id": "x", "body": "b" }),
        )
        .await;
        assert_eq!(out["error"], "board_no_section");
    }

    // ─────────────────── 水位（v5.1 两条分开） ───────────────────

    #[tokio::test]
    async fn 读_propose_推_propose_水位_读我_propose_下的_reply_推_reply_水位() {
        let db = fresh();
        mk(&db, &["cet", "er"], None);
        let cet = ctx(&db, "cet");
        let er = ctx(&db, "er");

        let p1 = call(
            &LegionBoardPostTool::new(cet.clone()),
            propose_args("我的提议"),
        )
        .await;
        let p1id = p1["post"]["id"].as_str().unwrap().to_string();
        let r1 = call(
            &LegionBoardReplyTool::new(er.clone()),
            json!({ "id": p1id, "body": "回一句" }),
        )
        .await;
        let r1id = r1["post"]["id"].as_str().unwrap().to_string();
        let p2 = call(
            &LegionBoardPostTool::new(er.clone()),
            propose_args("别人的提议"),
        )
        .await;
        let p2id = p2["post"]["id"].as_str().unwrap().to_string();

        // cet 读别人的 propose ⇒ 只推 lastProposeSeq；repliedToMine 还在（没读那条回复）
        let out = call(
            &LegionBoardReadTool::new(cet.clone()),
            json!({ "id": p2id }),
        )
        .await;
        assert_eq!(out["status"]["cursorAdvanced"], "propose");
        assert_eq!(out["status"]["cursor"]["lastProposeSeq"], p2["post"]["seq"]);
        assert_eq!(out["status"]["counts"]["newProposes"], 0);
        assert_eq!(out["status"]["counts"]["repliedToMine"], 1);

        // cet 读我 propose 下的 reply ⇒ 只推 lastReplySeq；带回父 propose
        let out = call(
            &LegionBoardReadTool::new(cet.clone()),
            json!({ "id": r1id }),
        )
        .await;
        assert_eq!(out["status"]["cursorAdvanced"], "reply");
        assert_eq!(out["status"]["cursor"]["lastReplySeq"], r1["post"]["seq"]);
        assert_eq!(
            out["status"]["cursor"]["lastProposeSeq"], p2["post"]["seq"],
            "读 reply 不动 propose 水位"
        );
        assert_eq!(out["status"]["counts"]["repliedToMine"], 0);
        assert_eq!(out["propose"]["id"], p1id);
        assert_eq!(out["replies"].as_array().unwrap().len(), 1);

        // er 读别人 propose 下的 reply ⇒ 什么都不推
        let out = call(&LegionBoardReadTool::new(er.clone()), json!({ "id": r1id })).await;
        assert_eq!(out["status"]["cursorAdvanced"], Value::Null);
        assert_eq!(out["status"]["cursor"]["lastReplySeq"], 0);

        // 读 charter / notice ⇒ 也不推水位
        let c = call(
            &LegionBoardPostTool::new(cet.clone()),
            json!({ "kind": "charter", "title": "目标", "body": "正文" }),
        )
        .await;
        let out = call(
            &LegionBoardReadTool::new(cet.clone()),
            json!({ "id": c["post"]["id"] }),
        )
        .await;
        assert_eq!(out["status"]["cursorAdvanced"], Value::Null);
    }

    // ─────────────────── reply 里 @ 谁只叫醒谁 ───────────────────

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

    #[tokio::test]
    async fn reply_里_at_成员_只叫醒被_at_的人_不_at_就谁都不叫() {
        let db = fresh();
        mk(&db, &["cet", "er", "xiao"], None);
        let cet = ctx(&db, "cet");
        let p = call(&LegionBoardPostTool::new(cet.clone()), propose_args("提议")).await;
        let pid = p["post"]["id"].as_str().unwrap().to_string();
        let before = mail_total(&db);

        // 不 @ ⇒ 0 封
        let out = call(
            &LegionBoardReplyTool::new(cet.clone()),
            json!({ "id": pid, "body": "补充一句" }),
        )
        .await;
        assert_eq!(out["status"]["mentioned"], json!([]));
        assert_eq!(mail_total(&db), before, "不 @ 谁也不叫醒");

        // @er（还顺手 @ 了自己）⇒ 只 er 一封
        let out = call(
            &LegionBoardReplyTool::new(cet.clone()),
            json!({ "id": pid, "body": "@er 你来看下；@cet 我自己备注" }),
        )
        .await;
        assert_eq!(out["status"]["mentioned"], json!(["er"]));
        assert_eq!(mail_total(&db), before + 1, "@ 一个成员 ⇒ 恰好 1 封");
        let all = recipients(&db);
        assert_eq!(
            all.iter()
                .filter(|a| a.as_str() == "er@legion.local")
                .count(),
            1,
            "er 收到 1 封"
        );
        assert_eq!(
            all.iter()
                .filter(|a| a.as_str() == "xiao@legion.local")
                .count(),
            0,
            "没被 @ 的 xiao 0 封"
        );
        assert_eq!(
            all.iter()
                .filter(|a| a.as_str() == "cet@legion.local")
                .count(),
            0,
            "自己 0 封"
        );
        assert_eq!(
            out["status"]["notify"][0]["sent"], true,
            "通知成功：{}",
            out["status"]["notify"]
        );
    }

    // ─────────────────── 列表 / 读取的形状 ───────────────────

    #[tokio::test]
    async fn list_给章程_公告_propose_limit_截断_has_more() {
        let db = fresh();
        mk(&db, &["cet"], None);
        let tool = LegionBoardPostTool::new(ctx(&db, "cet"));
        let _ = call(
            &tool,
            json!({ "kind": "charter", "title": "目标", "body": "正文" }),
        )
        .await;
        for i in 0..3 {
            let _ = call(&tool, propose_args(&format!("提议{i}"))).await;
        }

        let list = LegionBoardListTool::new(ctx(&db, "cet"));
        let out = call(&list, json!({})).await;
        assert_eq!(out["section"]["name"], "开发");
        assert_eq!(out["charters"].as_array().unwrap().len(), 1);
        assert_eq!(out["proposes"].as_array().unwrap().len(), 3);
        assert_eq!(out["status"]["proposeTotal"], 3);
        assert_eq!(out["status"]["hasMore"], false);
        assert_eq!(out["proposes"][0]["title"], "提议2", "最新在上（seq 降序）");

        let out = call(&list, json!({ "limit": 2 })).await;
        assert_eq!(out["proposes"].as_array().unwrap().len(), 2);
        assert_eq!(out["status"]["hasMore"], true);
        assert_eq!(out["status"]["proposeTotal"], 3);

        let out = call(&list, json!({ "limit": 0 })).await;
        assert_eq!(out["error"], "board_limit_exceeded", "超限报错，不静默截");
    }

    #[tokio::test]
    async fn read_缺_id_或_不存在的_id_都如实拒() {
        let db = fresh();
        mk(&db, &["cet"], None);
        let read = LegionBoardReadTool::new(ctx(&db, "cet"));
        let out = call(&read, json!({})).await;
        assert_eq!(out["error"], "board_missing_id");
        let out = call(&read, json!({ "id": "  " })).await;
        assert_eq!(out["error"], "board_missing_id");
        let out = call(&read, json!({ "id": "不存在的id" })).await;
        assert_eq!(out["error"], "board_post_not_found");
    }
    // ─────────────────── V4：urgent notice 叫醒全员 ───────────────────

    #[tokio::test]
    async fn v4_urgent_notice_本部门每成员恰好_1_封_作者除外_非成员_0_封() {
        let db = fresh();
        mk(&db, &["cet", "er", "xiao"], None);
        board::create_section(&db, "设计", &["outsider".to_string()], None).unwrap();
        let tool = LegionBoardPostTool::new(ctx(&db, "cet"));

        let out = call(
            &tool,
            json!({
                "kind": "notice",
                "title": "紧急：全员停手",
                "body": "先别动 main",
                "urgent": true
            }),
        )
        .await;
        assert_eq!(out["post"]["urgent"], true, "urgent flag 落库");
        assert_eq!(
            recipients(&db),
            vec![
                "er@legion.local".to_string(),
                "xiao@legion.local".to_string()
            ],
            "V4：er + xiao 各 1 封（作者 cet 除外；非成员 0 封）"
        );
        assert_eq!(mail_total(&db), 2, "恰好成员数 − 1 封");
        let n = out["status"]["notify"].as_array().expect("逐成员报的数组");
        assert_eq!(n.len(), 2);
        assert!(n.iter().all(|x| x["sent"] == true), "{n:?}");
        assert_eq!(
            scalar(&db, "SELECT expects_reply FROM mail_message LIMIT 1"),
            0,
            "urgent notice 也是知会（expects_reply=false）"
        );
        let body: String = db
            .with(|c| {
                let b: String =
                    c.query_row("SELECT body_text FROM mail_message LIMIT 1", [], |r| {
                        r.get(0)
                    })?;
                Ok(b)
            })
            .unwrap();
        assert!(body.contains("agent:cet"), "公告正文带作者（V15）：{body}");
        assert!(body.contains("紧急：全员停手"));
        assert!(body.contains("先别动 main"));
    }

    #[tokio::test]
    async fn v4_普通_notice_urgent_false_不发信() {
        let db = fresh();
        mk(&db, &["cet", "er", "xiao"], None);
        let tool = LegionBoardPostTool::new(ctx(&db, "cet"));
        let out = call(
            &tool,
            json!({ "kind": "notice", "title": "公告", "body": "正文" }),
        )
        .await;
        assert_eq!(out["post"]["urgent"], false);
        assert_eq!(out["status"]["notify"], Value::Null);
        assert_eq!(mail_total(&db), 0, "普通公告不叫醒谁");
    }

    #[tokio::test]
    async fn v4_charter_和_propose_标_urgent_不生效_也不发全员() {
        let db = fresh();
        mk(&db, &["cet", "er", "xiao"], None);
        let tool = LegionBoardPostTool::new(ctx(&db, "cet"));

        let out = call(
            &tool,
            json!({ "kind": "charter", "title": "章程", "body": "正文", "urgent": true }),
        )
        .await;
        assert_eq!(
            out["post"]["urgent"], false,
            "charter 上 urgent 不生效（flag 存 0）"
        );
        assert_eq!(mail_total(&db), 0);

        let mut a = propose_args("提议");
        a["urgent"] = json!(true);
        let out = call(&tool, a).await;
        assert_eq!(out["post"]["urgent"], false, "propose 上 urgent 不生效");
        assert_eq!(
            mail_total(&db),
            1,
            "propose 仍只给 ask 一个人 1 封（不是全员）"
        );
        assert_eq!(recipients(&db), vec!["user@legion.local".to_string()]);
    }

    #[tokio::test]
    async fn v4_用户写的_urgent_notice_同一份通知_全员都收到() {
        use crate::board_notify::BoardNotify;
        use std::collections::BTreeSet;
        let db = fresh();
        let sec = board::create_section(&db, "开发", &["cet".to_string(), "er".to_string()], None)
            .unwrap();
        let input = BoardPostInput {
            section_id: sec.section.id.clone(),
            kind: PostKind::Notice,
            title: "公告".into(),
            body: "正文".into(),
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
        // P3 的 Tauri command 走 Author::user() + 同一个 BoardNotify（规则只有一份）
        let post = board::create_post(&db, &input, &Author::user()).unwrap();
        assert!(post.urgent);
        let set: BTreeSet<String> = ["cet", "er"].iter().map(|s| s.to_string()).collect();
        let n = BoardNotify::new(db.clone()).with_roster(Arc::new(move || Ok(set.clone())));
        let out = n.notify_urgent_notice(&Author::user(), &sec.section, &sec.members, &post);
        assert_eq!(
            out.len(),
            2,
            "用户写的没有「除作者本人」这一格（作者不是成员）"
        );
        assert!(out.iter().all(|v| v["sent"] == true), "{out:?}");
        assert_eq!(
            recipients(&db),
            vec![
                "cet@legion.local".to_string(),
                "er@legion.local".to_string()
            ]
        );
    }

    #[tokio::test]
    async fn p4_决定工具_谁都能拍_采纳自动建待办() {
        let db = fresh();
        mk(&db, &["cet", "er"], None);
        let poster = LegionBoardPostTool::new(ctx(&db, "cet"));
        let out = call(&poster, propose_args("拿个主意")).await;
        let pid = out["post"]["id"].as_str().unwrap().to_string();

        // er 不是作者也能拍（v5：没有权限门）
        let decider = LegionBoardDecideTool::new(ctx(&db, "er"));
        let out = call(&decider, json!({ "id": pid, "state": "accepted" })).await;
        assert_eq!(out["post"]["state"], "accepted", "{out}");
        assert_eq!(out["post"]["decidedBy"], "agent:er");
        assert!(
            out["post"]["outcome"].is_null(),
            "outcome 列不再写 —— 产出说明在回复里：{out}"
        );
        let todo_id: String = db
            .with(|c| {
                Ok::<_, legion_core::db::DbError>(c.query_row(
                    "SELECT id FROM todo_item LIMIT 1",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        let n: i64 = scalar(
            &db,
            &format!(
                "SELECT COUNT(*) FROM todo_item WHERE id = '{todo_id}' AND status = 'pending' AND assignee IS NULL"
            ),
        );
        assert_eq!(n, 1, "采纳自动建一条 pending、不指派的待办");
        // 拍板落成一条回复：`[采纳]`，作者 = 拍板人（agent er）
        let reply: (String, String, String) = db
            .with(|c| {
                Ok::<_, legion_core::db::DbError>(c.query_row(
                    "SELECT body, author_kind, author_id FROM board_post WHERE reply_to = ?1 AND kind = 'reply'",
                    [&pid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .unwrap();
        assert_eq!(reply.0, "[采纳]");
        assert_eq!(reply.1, "agent");
        assert_eq!(reply.2, "er");
    }
}
