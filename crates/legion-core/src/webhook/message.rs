//! HTTP 请求 → 一封传呼（**纯函数**，不碰网络、不碰库）。
//!
//! ## 契约（`POST /api/webhook`）
//!
//! 请求体可以是**两种**，按有没有写 `subject` / `body` 自动分：
//!
//! ### ① 直接信（推荐 —— CI 最后一步用这个）
//!
//! ```json
//! {
//!   "to": ["zg@legion.local"],
//!   "subject": "门禁红了: legion / main",
//!   "body": "cargo test 失败 3 条 —— <run 链接>",
//!   "expectsReply": false
//! }
//! ```
//!
//! | 字段 | 必填 | 说明 |
//! |---|---|---|
//! | `to` | — | 字符串或数组；`zg` 与 `zg@legion.local` 都收（也认 URL 的 `?to=`）。**payload 事件可以不写 ⇒ 按 payload 路由**（见 ②）；直接信必须写 |
//! | `subject` | — | 缺了就按 ② 从 payload 里推 |
//! | `body` | — | 同上 |
//! | `expectsReply` | — | 缺省 `false`（外部来源没声明过「要人回」） |
//! | `sender` | — | 触发者（登录名）。命中的收件人会被跳过 —— 防自激（见下）；**CI 事件除外** |
//! | `externalKey` | — | 串键（同一条串的几封信放一起） |
//!
//! ### ② Gitea / GitHub 自己的 webhook payload
//!
//! 没写 `subject` / `body` 时，按 `X-Gitea-Event` / `X-GitHub-Event` + payload
//! 生成一封摘要。
//!
//! **收件人**：写了 `to` / `?to=` 就照写的（**显式优先** —— 手测、特殊投递用）；
//! **没写 ⇒ 按 payload 路由**（2026-12-21 煊定：全局一条 webhook 当入口，
//! 路由在 legion 里做，不给每个 agent 配一条）：
//!
//! | 事件 | 收件人 |
//! |---|---|
//! | `issues` / `issue_*` / `issue_comment` | `issue.assignee(s)` → 没有就 `issue.user`（发帖人）→ 再没有 `sender` |
//! | `pull_request` / `pull_request_*` | `pull_request.assignee(s)` → 没有就 `pull_request.user` → `sender` |
//! | `workflow_run` | `workflow_run.actor`（谁触发谁收）→ `sender` |
//! | `workflow_job` / `push` / 其它 | `sender`（`push` 先看 `pusher`） |
//!
//! 路由出来的 login 归一成 `<login>@legion.local`；**在不在册**由落信那一步的
//! roster 闸判（不在册 ⇒ `skipped` 里 `reason: "blocked: …"`）。
//! 一个都路由不出来（比如没人领的 issue）⇒ **200** +
//! `skipped: [{"reason":"no-recipient"}]` —— **不是 400**：回 400 Gitea 会把它
//! 记成投递失败、重试。
//!
//! ⚠️ 为什么不按 email：Gitea payload 里 `assignee.email` / `sender.email` 是
//! 隐私模板 `<uid>+<login>@noreply.localhost`（2026-12-21 er 从 hook_task 实证），
//! **不是** `user.email` ⇒ 只有 login 能用。
//!
//! ## ⚠️ CI 事件只放行「跑完了的」
//!
//! 一次 CI 会吐好几封（`requested` / `queued` / `in_progress` / `completed`）——
//! 中间态在 [`filter_recipients`] 里**整封跳过**（`reason: "ci-not-completed"`），
//! 只在跑完之后投一封（各 conclusion 都投）。
//!
//! ## ⚠️ 为什么 `sender` 命中就跳过（自激闸）
//!
//! 推代码 → webhook 叫醒自己 → 自己又推 → … 这个环一旦出现，烧的是 token
//! 和轮次。所以**写死一条**（不是设置项）：收件人的 local part 跟 payload
//! 里的 `sender` 相同 ⇒ 跳过，`reason: "self-trigger"`。
//!
//! ⚠️ **CI 事件（`workflow_run` / `workflow_job`）不过这道闸**（2026-12-21 煊定）：
//! CI 也是自己触发的（push / PR 跑起来的结果），但结果就是要通知自己看的 ——
//! 不问自激，直接投。
//!
//! ⚠️ 只对「名字对得上」的情况生效：路由出来的 login 要跟 legion 的 agent id
//! 逐字一致（2026-12-21 逐条核过：ade / er / … / zg 都一致）—— 对不上就落不到位
//! （roster 闸拦）。Gitea 上叫 `achen` 的那位现在登录名是 `zg`。
//!
//! ## ⚠️ 幂等
//!
//! `X-Gitea-Delivery` / `X-GitHub-Delivery`（或 JSON 里的 `deliveryId`）
//! 原样当 `external_id` 交给邮局 ⇒ 同一个 delivery 重复送只会有**一封**。

use std::collections::HashMap;

use serde_json::Value;

use super::config::normalize_target;

/// 请求体上限（64 KiB）。
///
/// 一个 webhook 的 payload 远小于这个（Gitea push 最大也不到 30 KB）。
/// 上限是给「有人往这儿灌 100 MB」兜底的 —— 超了回 413，不去读。
pub const MAX_BODY_BYTES: usize = 64 * 1024;

/// 解析好的一封待投信。
#[derive(Debug, Clone, PartialEq)]
pub struct Inbound {
    /// 归一后的收件地址（`local@legion.local`，小写，去重，保序）。
    pub to: Vec<String>,
    pub subject: String,
    pub body: String,
    pub expects_reply: bool,
    /// 触发者（Gitea 的 `sender.login` 之类）。给自激闸用。
    pub sender: Option<String>,
    /// 事件名（`X-Gitea-Event` / `X-GitHub-Event`）。给自激闸分辨 CI 事件用。
    pub event: Option<String>,
    /// CI 事件跑完了没有：`Some(true)` = 跑完了（`status: completed` / 有 conclusion），
    /// `Some(false)` = 还在跑（requested / queued / in_progress），`None` = 不是 CI 事件。
    /// `Some(false)` 的整封不投（见 [`filter_recipients`]）。
    pub ci_done: Option<bool>,
    /// 幂等键（同一个 delivery 重复送只有一封）。
    pub external_id: Option<String>,
    /// 串键（把同一件事的几封信放同一条串里）。
    pub external_key: Option<String>,
}

/// 解析 **一次** webhook 请求。
///
/// - `query`：URL query（`?to=…`）—— 用 `local_server::router::parse_query` 的形状
/// - `headers`：**名字小写**的 `(name, value)` 列表
/// - `body`：原始请求体
pub fn parse(
    query: &HashMap<String, String>,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<Inbound, String> {
    let payload: Option<Value> = if body.is_empty() {
        None
    } else {
        match serde_json::from_slice::<Value>(body) {
            Ok(v) => Some(v),
            Err(e) => return Err(format!("请求体不是合法 JSON：{e}")),
        }
    };
    // 只有对象才有「字段」可读；数组/标量当它只是一个 payload。
    let obj = payload.as_ref().and_then(|v| v.as_object());

    let mut raw_to: Vec<String> = Vec::new();
    if let Some(q) = query.get("to") {
        raw_to.extend(q.split(',').map(|s| s.to_string()));
    }
    if let Some(o) = obj {
        match o.get("to") {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => raw_to.extend(s.split(',').map(|x| x.to_string())),
            Some(Value::Array(items)) => {
                for it in items {
                    match it.as_str() {
                        Some(s) => raw_to.push(s.to_string()),
                        None => return Err(format!("`to` 数组里只能是地址字符串，收到 {it}")),
                    }
                }
            }
            Some(other) => return Err(format!("`to` 应该是字符串或字符串数组，收到 {other}")),
        }
    }

    let mut to: Vec<String> = Vec::new();
    for raw in &raw_to {
        if raw.trim().is_empty() {
            continue;
        }
        let a = normalize_target(raw)?;
        if !to.contains(&a) {
            to.push(a);
        }
    }
    let event = header(headers, "x-gitea-event").or_else(|| header(headers, "x-github-event"));

    // 没写收件人 ⇒ 按 payload 路由（写了 `to` / `?to=` 就是显式优先，不走这里）。
    // 路由不出来 + 又没有事件头（= 直接信）⇒ 还是 400，让人把 `to` 补上；
    // 有事件头 ⇒ `to` 留空，server 回 200 + `skipped: no-recipient`（不是 400 ——
    // 回 400 Gitea 会记成投递失败、重试）。
    if to.is_empty() {
        if let Some(v) = payload.as_ref() {
            for login in route_logins(event.as_deref(), v) {
                if let Ok(a) = normalize_target(&login) {
                    if !to.contains(&a) {
                        to.push(a);
                    }
                }
            }
        }
        if to.is_empty() && event.is_none() {
            return Err(
                "没写收件人 —— 在 JSON 的 `to` 字段或 URL 的 `?to=` 里写明（`zg@legion.local`，也可以只写 `zg`）"
                    .to_string(),
            );
        }
    }
    let (derived_subject, derived_body) = match payload.as_ref() {
        Some(v) => summarize(event.as_deref(), v),
        None => (
            format!(
                "[webhook] {}",
                event.clone().unwrap_or_else(|| "ping".into())
            ),
            String::new(),
        ),
    };

    let subject = obj
        .and_then(|o| o.get("subject"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 160))
        .unwrap_or(derived_subject);

    let body_text = obj
        .and_then(|o| o.get("body"))
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Null => None,
            other => Some(other.to_string()),
        })
        .unwrap_or(derived_body);

    let expects_reply = obj
        .and_then(|o| o.get("expectsReply").or_else(|| o.get("expects_reply")))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let sender = obj
        .and_then(|o| o.get("sender"))
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Object(_) => v
                .get("login")
                .or_else(|| v.get("username"))
                .and_then(|x| x.as_str())
                .map(str::to_string),
            _ => None,
        })
        .or_else(|| {
            obj.and_then(|o| o.get("pusher"))
                .and_then(|p| p.get("login").or_else(|| p.get("name")))
                .and_then(|x| x.as_str())
                .map(str::to_string)
        })
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let external_id = header(headers, "x-gitea-delivery")
        .or_else(|| header(headers, "x-github-delivery"))
        .or_else(|| {
            obj.and_then(|o| o.get("deliveryId"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
        });

    let external_key = obj
        .and_then(|o| o.get("externalKey").or_else(|| o.get("external_key")))
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let ci_done = if is_ci_event(event.as_deref()) {
        Some(payload.as_ref().map(ci_is_done).unwrap_or(false))
    } else {
        None
    };

    Ok(Inbound {
        to,
        subject,
        body: body_text,
        expects_reply,
        sender,
        event,
        ci_done,
        external_id,
        external_key,
    })
}

/// CI 事件：它本来就是「自己触发的」（push / PR 跑起来的结果），
/// 但要通知给自己看 ⇒ 不过自激闸。
fn is_ci_event(event: Option<&str>) -> bool {
    matches!(event, Some("workflow_run") | Some("workflow_job"))
}

/// CI 事件是不是跑完了（`status: completed` / 有 conclusion / `action: completed`）。
///
/// 中间态（`requested` / `queued` / `in_progress`）不算 —— 一次 CI 会吐好几封，
/// 只在跑完时通知一声。
fn ci_is_done(v: &Value) -> bool {
    let status = str_of(v, "/workflow_run/status").or_else(|| str_of(v, "/workflow_job/status"));
    let conclusion =
        str_of(v, "/workflow_run/conclusion").or_else(|| str_of(v, "/workflow_job/conclusion"));
    status == Some("completed") || conclusion.is_some() || str_of(v, "/action") == Some("completed")
}

/// payload → 该收信的 login（小写、去重、保序）。
///
/// 规则（2026-12-21 煊定）：一个全局 webhook 当入口，路由在 legion 里做。
///
/// - `issues` / `issue_*` / `issue_comment`：`issue.assignee` + `issue.assignees[]`
///   → 没有就 `issue.user`（发帖人）→ 再没有 `sender`
/// - `pull_request` / `pull_request_*`：`pull_request.assignee(s)` → `pull_request.user` → `sender`
/// - `workflow_run`：`workflow_run.actor`（谁触发谁收）→ `sender`
/// - `push`：`pusher` → `sender`
/// - 其它：`sender`
///
/// ⚠️ 只认 login —— Gitea payload 里的 `email` 是 `<uid>+<login>@noreply.localhost`
/// 的隐私模板，不是 `user.email`（实证）。
fn route_logins(event: Option<&str>, v: &Value) -> Vec<String> {
    let ev = event.unwrap_or("");
    let mut out: Vec<String> = Vec::new();

    // ① 分配类：分给了谁就归谁；没人领就归帖子作者。
    let base = if ev == "issues" || ev.starts_with("issue_") {
        Some("/issue")
    } else if ev.starts_with("pull_request") {
        Some("/pull_request")
    } else {
        None
    };
    if let Some(b) = base {
        push_login(&mut out, str_of(v, &format!("{b}/assignee/login")));
        if let Some(arr) = v
            .pointer(&format!("{b}/assignees"))
            .and_then(|a| a.as_array())
        {
            for a in arr {
                push_login(&mut out, a.get("login").and_then(|x| x.as_str()));
            }
        }
        if out.is_empty() {
            push_login(&mut out, str_of(v, &format!("{b}/user/login")));
        }
    }

    // ② CI / push：谁触发谁收。
    if ev == "workflow_run" {
        push_login(&mut out, str_of(v, "/workflow_run/actor/login"));
    }
    if ev == "push" {
        push_login(
            &mut out,
            str_of(v, "/pusher/login").or_else(|| str_of(v, "/pusher/name")),
        );
    }

    // ③ 兜底：上面一条都没路由出来才看 payload 的 sender（触发者）。
    if out.is_empty() {
        push_login(&mut out, str_of(v, "/sender/login"));
    }
    out
}

/// 收一个 login（小写、非空、去重）。
fn push_login(out: &mut Vec<String>, s: Option<&str>) {
    if let Some(s) = s {
        let s = s.trim().to_ascii_lowercase();
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
}

/// 投递前的两道过滤 —— 返回 `(要投的, 跳过的)`，跳过带原因。
///
/// | 原因 | 谁 | |
/// |---|---|---|
/// | `muted` | 设置里的静音名单 | 用户配的 |
/// | `self-trigger` | 收件人 local part == payload 的 sender | **写死**的（防自激）；CI 事件不过闸 |
pub fn filter_recipients(
    inbound: &Inbound,
    muted_keys: &[String],
) -> (Vec<String>, Vec<(String, String)>) {
    let mut keep = Vec::new();
    let mut skipped = Vec::new();
    let ci = is_ci_event(inbound.event.as_deref());
    if inbound.ci_done == Some(false) {
        // CI 还在跑（requested / queued / in_progress）—— 整封不投，等跑完那一封
        for to in &inbound.to {
            skipped.push((to.clone(), "ci-not-completed".to_string()));
        }
        return (keep, skipped);
    }
    for to in &inbound.to {
        if muted_keys.iter().any(|m| m == to) {
            skipped.push((to.clone(), "muted".to_string()));
            continue;
        }
        if ci {
            keep.push(to.clone());
            continue;
        }
        if let Some(sender) = inbound.sender.as_deref() {
            let local = to.split_once('@').map(|(l, _)| l).unwrap_or(to);
            if local.eq_ignore_ascii_case(sender) {
                skipped.push((to.clone(), "self-trigger".to_string()));
                continue;
            }
        }
        keep.push(to.clone());
    }
    (keep, skipped)
}

fn header(headers: &[(String, String)], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// 按字符（不是字节）截断 —— 中文按字节截会截在字中间。
fn truncate_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let cut: String = s.chars().take(n.saturating_sub(1)).collect();
    format!("{cut}…")
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("").trim()
}

fn str_of<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr)
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
}

fn repo_of(v: &Value) -> String {
    str_of(v, "/repository/full_name")
        .or_else(|| str_of(v, "/repository/name"))
        .unwrap_or("?")
        .to_string()
}

/// 评论正文在通知里最多留多少字 —— 通知是叫醒人用的，不是搬运评论的；
/// 全文看 `comment.html_url`。
const COMMENT_BODY_CHARS: usize = 400;

/// 认不得的事件走兜底时，JSON 原文最多留多少字。
/// 本来是 4000（一整份 pretty JSON）—— 一封通知就是上千 token，太贵。
const FALLBACK_JSON_CHARS: usize = 800;

/// Gitea / GitHub payload → 一封摘要信。
///
/// 认得 `push` / `pull_request` / `issues` / `issue_comment` / `workflow_run` / `workflow_job` 六种；
/// 别的走通用兜底：`[<event>] <repo>` + 截断的 JSON 原文（只留一小口 ——
/// 通知是叫醒人用的，不是搬运 payload 的）。
fn summarize(event: Option<&str>, v: &Value) -> (String, String) {
    let repo = repo_of(v);
    let ev = event.unwrap_or("webhook");
    let mut lines: Vec<String> = Vec::new();

    let subject = match ev {
        "push" => {
            let branch = str_of(v, "/ref")
                .map(|r| r.strip_prefix("refs/heads/").unwrap_or(r))
                .unwrap_or("?");
            let commits = v
                .get("commits")
                .and_then(|c| c.as_array())
                .cloned()
                .unwrap_or_default();
            let n = commits.len();
            let top = commits
                .first()
                .and_then(|c| c.get("message"))
                .and_then(|m| m.as_str())
                .map(first_line)
                .unwrap_or("");
            let pusher = str_of(v, "/pusher/login")
                .or_else(|| str_of(v, "/pusher/name"))
                .or_else(|| str_of(v, "/sender/login"))
                .unwrap_or("?");
            lines.push(format!("仓库: {repo}"));
            lines.push(format!("分支: {branch}"));
            lines.push(format!("推送者: {pusher}"));
            lines.push(format!("提交 ({n}):"));
            for c in commits.iter().take(10) {
                let sha = c.get("id").and_then(|x| x.as_str()).unwrap_or("");
                let sha = &sha[..sha.len().min(7)];
                let msg = c
                    .get("message")
                    .and_then(|m| m.as_str())
                    .map(first_line)
                    .unwrap_or("");
                let author = c
                    .pointer("/author/name")
                    .or_else(|| c.pointer("/author/login"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("");
                lines.push(format!("  - {sha} {msg} — {author}"));
            }
            if let Some(u) = str_of(v, "/compare_url").or_else(|| str_of(v, "/repository/html_url"))
            {
                lines.push(u.to_string());
            }
            if !top.is_empty() {
                format!("[push] {repo}@{branch}: {top}")
            } else {
                format!("[push] {repo}@{branch} ({n} commits)")
            }
        }
        "pull_request" => {
            let action = str_of(v, "/action").unwrap_or("?");
            let num = v
                .pointer("/pull_request/number")
                .or_else(|| v.get("number"))
                .and_then(|x| x.as_u64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "?".into());
            let title = str_of(v, "/pull_request/title").unwrap_or("");
            let who = str_of(v, "/pull_request/user/login")
                .or_else(|| str_of(v, "/sender/login"))
                .unwrap_or("?");
            lines.push(format!("仓库: {repo}"));
            lines.push(format!("PR: #{num} · {action} · {who}"));
            lines.push(format!("标题: {title}"));
            if let Some(u) = str_of(v, "/pull_request/html_url") {
                lines.push(u.to_string());
            }
            format!("[pr] {repo} #{num} {action}: {title}")
        }
        "issues" => {
            let action = str_of(v, "/action").unwrap_or("?");
            let num = v
                .pointer("/issue/number")
                .and_then(|x| x.as_u64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "?".into());
            let title = str_of(v, "/issue/title").unwrap_or("");
            let who = str_of(v, "/sender/login").unwrap_or("?");
            lines.push(format!("仓库: {repo}"));
            lines.push(format!("issue: #{num} · {action} · {who}"));
            lines.push(format!("标题: {title}"));
            if let Some(u) = str_of(v, "/issue/html_url") {
                lines.push(u.to_string());
            }
            format!("[issue] {repo} #{num} {action}: {title}")
        }
        "issue_comment" => {
            let action = str_of(v, "/action").unwrap_or("?");
            let is_pr = v
                .pointer("/issue/pull_request")
                .map(|x| !x.is_null())
                .unwrap_or(false);
            let kind = if is_pr { "PR" } else { "issue" };
            let num = v
                .pointer("/issue/number")
                .and_then(|x| x.as_u64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "?".into());
            let title = str_of(v, "/issue/title").unwrap_or("");
            let who = str_of(v, "/comment/user/login")
                .or_else(|| str_of(v, "/sender/login"))
                .unwrap_or("?");
            let text = str_of(v, "/comment/body").map(str::trim).unwrap_or("");
            lines.push(format!("仓库: {repo}"));
            lines.push(format!("{kind}: #{num} · {action} · {who}"));
            lines.push(format!("标题: {title}"));
            if !text.is_empty() {
                lines.push(truncate_chars(text, COMMENT_BODY_CHARS));
            }
            if let Some(u) = str_of(v, "/comment/html_url").or_else(|| str_of(v, "/issue/html_url"))
            {
                lines.push(u.to_string());
            }
            format!("[comment] {repo} #{num}: {title}")
        }
        "workflow_run" => {
            // Gitea 的 workflow_run payload：`workflow_run.name` 没有（0/58），
            // 工作流名在顶层 `workflow.name`；标题在 `display_title`。
            let num = v
                .pointer("/workflow_run/run_number")
                .and_then(|x| x.as_u64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "?".into());
            let wf = str_of(v, "/workflow/name").unwrap_or("?");
            let state = str_of(v, "/workflow_run/conclusion")
                .or_else(|| str_of(v, "/workflow_run/status"))
                .unwrap_or("?");
            let title = str_of(v, "/workflow_run/display_title").unwrap_or("");
            let who = str_of(v, "/workflow_run/actor/login").or_else(|| str_of(v, "/sender/login"));
            lines.push(format!("仓库: {repo}"));
            match who {
                Some(w) => lines.push(format!("工作流: {wf} #{num} · {state} · {w}")),
                None => lines.push(format!("工作流: {wf} #{num} · {state}")),
            }
            if !title.is_empty() {
                lines.push(format!("标题: {title}"));
            }
            if let Some(u) = str_of(v, "/workflow_run/html_url") {
                lines.push(u.to_string());
            }
            if title.is_empty() {
                format!("[ci] {repo} #{num} {wf} {state}")
            } else {
                format!("[ci] {repo} #{num} {wf} {state}: {title}")
            }
        }
        "workflow_job" => {
            // job 事件没有 workflow 对象（0/36），也没有 run_number / actor；
            // 只有 job 名（`windows / clippy` 这种）+ 状态 + run_id。
            let job = str_of(v, "/workflow_job/name").unwrap_or("?");
            let state = str_of(v, "/workflow_job/conclusion")
                .or_else(|| str_of(v, "/workflow_job/status"))
                .unwrap_or("?");
            let run_id = v
                .pointer("/workflow_job/run_id")
                .and_then(|x| x.as_u64())
                .map(|n| n.to_string());
            lines.push(format!("仓库: {repo}"));
            lines.push(format!("job: {job} · {state}"));
            if let Some(r) = &run_id {
                lines.push(format!("run: {r}"));
            }
            if let Some(u) = str_of(v, "/workflow_job/html_url") {
                lines.push(u.to_string());
            }
            match &run_id {
                Some(r) => format!("[ci-job] {repo} {job} {state} (run {r})"),
                None => format!("[ci-job] {repo} {job} {state}"),
            }
        }
        other => {
            lines.push(format!("事件: {other}"));
            lines.push(format!("仓库: {repo}"));
            let pretty = serde_json::to_string_pretty(v).unwrap_or_default();
            lines.push(truncate_chars(&pretty, FALLBACK_JSON_CHARS));
            format!("[{other}] {repo}")
        }
    };

    (truncate_chars(&subject, 160), lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn q(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn direct_message_parses() {
        let body = json!({
            "to": ["zg@legion.local"],
            "subject": "门禁红了: legion",
            "body": "cargo test 失败 3 条",
        })
        .to_string();
        let m = parse(&HashMap::new(), &h(&[]), body.as_bytes()).unwrap();
        assert_eq!(m.to, vec!["zg@legion.local"]);
        assert_eq!(m.subject, "门禁红了: legion");
        assert_eq!(m.body, "cargo test 失败 3 条");
        assert!(!m.expects_reply, "没写就是 false");
        assert!(m.external_id.is_none());
    }

    #[test]
    fn to_can_be_bare_id_string_or_query() {
        // JSON 里写裸 id
        let body = json!({"to": "ZG", "subject": "s", "body": "b"}).to_string();
        let m = parse(&HashMap::new(), &h(&[]), body.as_bytes()).unwrap();
        assert_eq!(m.to, vec!["zg@legion.local"]);

        // 只在 query 里写
        let m = parse(&q(&[("to", "ade, zg@legion.local")]), &h(&[]), b"").unwrap();
        assert_eq!(
            m.to,
            vec!["ade@legion.local", "zg@legion.local"],
            "去重+保序"
        );
    }

    #[test]
    fn query_and_body_to_are_merged_and_deduped() {
        let body = json!({"to": ["zg@legion.local"], "subject": "s", "body": "b"}).to_string();
        let m = parse(&q(&[("to", "ade")]), &h(&[]), body.as_bytes()).unwrap();
        assert_eq!(m.to, vec!["ade@legion.local", "zg@legion.local"]);
    }

    #[test]
    fn missing_to_is_an_error() {
        let body = json!({"subject": "s", "body": "b"}).to_string();
        let e = parse(&HashMap::new(), &h(&[]), body.as_bytes()).unwrap_err();
        assert!(e.contains("没写收件人"), "{e}");
    }

    #[test]
    fn bad_json_is_an_error() {
        let e = parse(&HashMap::new(), &h(&[]), b"{oops").unwrap_err();
        assert!(e.contains("JSON"), "{e}");
    }

    #[test]
    fn non_legion_domain_is_rejected() {
        let body = json!({"to": "a@qq.com", "subject": "s", "body": "b"}).to_string();
        let e = parse(&HashMap::new(), &h(&[]), body.as_bytes()).unwrap_err();
        assert!(e.contains("legion.local"), "{e}");
    }

    #[test]
    fn expects_reply_and_sender_and_delivery_are_read() {
        let body = json!({
            "to": "zg",
            "subject": "s",
            "body": "b",
            "expectsReply": true,
            "sender": "SomeOne",
            "externalKey": "gitea:issue:42",
        })
        .to_string();
        let m = parse(
            &HashMap::new(),
            &h(&[("x-gitea-delivery", "d-123")]),
            body.as_bytes(),
        )
        .unwrap();
        assert!(m.expects_reply);
        assert_eq!(m.sender.as_deref(), Some("someone"));
        assert_eq!(m.external_id.as_deref(), Some("d-123"));
        assert_eq!(m.external_key.as_deref(), Some("gitea:issue:42"));
    }

    #[test]
    fn gitea_push_payload_gets_a_summary_subject() {
        let body = json!({
            "ref": "refs/heads/main",
            "repository": {"full_name": "tachikoma-big-family/legion"},
            "pusher": {"login": "achen"},
            "commits": [
                {"id": "abcdef1234567", "message": "feat: x\n\nbody", "author": {"name": "achen"}},
                {"id": "1234567890abc", "message": "fix: y", "author": {"name": "achen"}}
            ],
            "compare_url": "http://gitea/t/tachikoma-big-family/legion/compare/abc...def"
        })
        .to_string();
        let m = parse(
            &q(&[("to", "zg")]),
            &h(&[("x-gitea-event", "push")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(
            m.subject,
            "[push] tachikoma-big-family/legion@main: feat: x"
        );
        assert!(m.body.contains("推送者: achen"), "{}", m.body);
        assert!(m.body.contains("- abcdef1 feat: x — achen"), "{}", m.body);
        assert!(m.body.contains("提交 (2)"), "{}", m.body);
        assert_eq!(m.sender.as_deref(), Some("achen"));
    }

    #[test]
    fn gitea_pull_request_payload_gets_a_summary_subject() {
        let body = json!({
            "action": "opened",
            "number": 1534,
            "repository": {"full_name": "tachikoma-big-family/legion"},
            "pull_request": {"number": 1534, "title": "feat: webhook", "user": {"login": "achen"}, "html_url": "http://x/pr/1534"},
            "sender": {"login": "achen"}
        })
        .to_string();
        let m = parse(
            &q(&[("to", "zg")]),
            &h(&[("x-gitea-event", "pull_request")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(
            m.subject,
            "[pr] tachikoma-big-family/legion #1534 opened: feat: webhook"
        );
        assert!(m.body.contains("http://x/pr/1534"));
    }

    #[test]
    fn explicit_subject_wins_over_summary() {
        let body = json!({
            "to": "zg",
            "subject": "我要这个",
            "repository": {"full_name": "x/y"},
            "sender": {"login": "achen"}
        })
        .to_string();
        let m = parse(
            &HashMap::new(),
            &h(&[("x-gitea-event", "push")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.subject, "我要这个");
    }

    #[test]
    fn unknown_event_falls_back_to_json_dump() {
        let body = json!({"repository": {"full_name": "x/y"}, "foo": "bar"}).to_string();
        let m = parse(
            &q(&[("to", "zg")]),
            &h(&[("x-gitea-event", "release")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.subject, "[release] x/y");
        assert!(m.body.contains("\"foo\": \"bar\""), "{}", m.body);
        assert!(
            m.body.chars().count() <= FALLBACK_JSON_CHARS + 100,
            "兜底 JSON 也要有一口上限，实际 {} 字",
            m.body.chars().count()
        );
    }

    #[test]
    fn gitea_issue_comment_gets_a_compact_summary() {
        let body = json!({
            "action": "created",
            "issue": {
                "number": 1703,
                "title": "测试webhook 给阿沉",
                "html_url": "http://gitea/tachikoma-big-family/legion/issues/1703",
                "pull_request": null
            },
            "comment": {
                "body": "收到了吗？这是跑通测试 to=zg",
                "html_url": "http://gitea/tachikoma-big-family/legion/issues/1703#issuecomment-26102",
                "user": {"login": "dengxuan"}
            },
            "repository": {"full_name": "tachikoma-big-family/legion"},
            "sender": {"login": "dengxuan"},
            "padding": "x".repeat(6000)
        })
        .to_string();
        let m = parse(
            &q(&[("to", "zg")]),
            &h(&[("x-gitea-event", "issue_comment")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(
            m.subject,
            "[comment] tachikoma-big-family/legion #1703: 测试webhook 给阿沉"
        );
        assert!(
            m.body.contains("issue: #1703 · created · dengxuan"),
            "{}",
            m.body
        );
        assert!(m.body.contains("标题: 测试webhook 给阿沉"), "{}", m.body);
        assert!(
            m.body.contains("收到了吗？这是跑通测试 to=zg"),
            "{}",
            m.body
        );
        assert!(m.body.contains("#issuecomment-26102"), "{}", m.body);
        assert!(
            m.body.chars().count() < 600,
            "摘要信要小，实际 {} 字",
            m.body.chars().count()
        );
    }

    #[test]
    fn issue_comment_body_is_truncated_and_keeps_the_link() {
        let body = json!({
            "action": "created",
            "issue": {"number": 7, "title": "t", "html_url": "http://gitea/r/issues/7"},
            "comment": {
                "body": "长".repeat(3000),
                "html_url": "http://gitea/r/issues/7#issuecomment-1",
                "user": {"login": "achen"}
            },
            "repository": {"full_name": "r/x"}
        })
        .to_string();
        let m = parse(
            &q(&[("to", "zg")]),
            &h(&[("x-gitea-event", "issue_comment")]),
            body.as_bytes(),
        )
        .unwrap();
        assert!(m.body.contains('…'), "被截了要留个 …");
        assert!(m.body.contains("#issuecomment-1"), "全文靠链接回去看");
        assert!(
            m.body.chars().count() < COMMENT_BODY_CHARS + 300,
            "实际 {} 字",
            m.body.chars().count()
        );
    }

    #[test]
    fn pull_request_comment_is_labelled_pr() {
        let body = json!({
            "action": "created",
            "issue": {
                "number": 9,
                "title": "feat: x",
                "pull_request": {"url": "http://gitea/api/v1/repos/r/x/pulls/9"}
            },
            "comment": {"body": "LGTM", "user": {"login": "xiaoyue"}},
            "repository": {"full_name": "r/x"}
        })
        .to_string();
        let m = parse(
            &q(&[("to", "zg")]),
            &h(&[("x-gitea-event", "issue_comment")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.subject, "[comment] r/x #9: feat: x");
        assert!(m.body.contains("PR: #9 · created · xiaoyue"), "{}", m.body);
    }

    #[test]
    fn gitea_workflow_run_gets_a_compact_summary() {
        // 字段名字照 er 从 hook_task 里拉的实解（hook_id=9，58 条）：
        // workflow_run 没有 name，工作流名在顶层 workflow.name，标题在 display_title
        let body = json!({
            "action": "completed",
            "workflow": {"name": "ci", "path": ".gitea/workflows/ci.yml"},
            "workflow_run": {
                "id": 13691,
                "run_number": 10760,
                "display_title": "feat(webhook): issue_comment 走短摘要…(Closes #1704)",
                "status": "completed",
                "conclusion": "success",
                "event": "pull_request",
                "head_sha": "d5bb2e21",
                "actor": {"login": "zg"},
                "html_url": "http://gitea/tachikoma-big-family/legion/actions/runs/13691"
            },
            "repository": {"full_name": "tachikoma-big-family/legion"},
            "sender": {"login": "zg"},
            "organization": {"login": "tachikoma-big-family"},
            "padding": "x".repeat(6000)
        })
        .to_string();
        let m = parse(
            &q(&[("to", "zg")]),
            &h(&[("x-gitea-event", "workflow_run")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(
            m.subject,
            "[ci] tachikoma-big-family/legion #10760 ci success: feat(webhook): issue_comment 走短摘要…(Closes #1704)"
        );
        assert!(
            m.body.contains("工作流: ci #10760 · success · zg"),
            "{}",
            m.body
        );
        assert!(
            m.body
                .contains("http://gitea/tachikoma-big-family/legion/actions/runs/13691"),
            "{}",
            m.body
        );
        assert!(
            m.body.chars().count() < 400,
            "摘要信要小，实际 {} 字",
            m.body.chars().count()
        );
    }

    #[test]
    fn workflow_run_without_conclusion_shows_status() {
        // action=requested 时没有 conclusion，只有 status=queued
        let body = json!({
            "action": "requested",
            "workflow": {"name": "ci"},
            "workflow_run": {
                "run_number": 10760,
                "display_title": "feat: x",
                "status": "queued",
                "html_url": "http://gitea/r/actions/runs/1",
                "actor": {"login": "zg"}
            },
            "repository": {"full_name": "r/x"}
        })
        .to_string();
        let m = parse(
            &q(&[("to", "zg")]),
            &h(&[("x-gitea-event", "workflow_run")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.subject, "[ci] r/x #10760 ci queued: feat: x");
    }

    #[test]
    fn gitea_workflow_job_gets_a_compact_summary() {
        // job 事件没有 workflow 对象、没有 run_number / actor（0/36）
        let body = json!({
            "action": "completed",
            "workflow_job": {
                "id": 22851,
                "name": "windows / clippy",
                "status": "completed",
                "conclusion": "success",
                "run_id": 13691,
                "head_sha": "d5bb2e21",
                "html_url": "http://gitea/tachikoma-big-family/legion/actions/runs/13691/jobs/22851"
            },
            "repository": {"full_name": "tachikoma-big-family/legion"},
            "sender": {"login": "zg"},
            "padding": "x".repeat(6000)
        })
        .to_string();
        let m = parse(
            &q(&[("to", "zg")]),
            &h(&[("x-gitea-event", "workflow_job")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(
            m.subject,
            "[ci-job] tachikoma-big-family/legion windows / clippy success (run 13691)"
        );
        assert!(
            m.body.contains("job: windows / clippy · success"),
            "{}",
            m.body
        );
        assert!(m.body.contains("run: 13691"), "{}", m.body);
        assert!(
            m.body.chars().count() < 400,
            "摘要信要小，实际 {} 字",
            m.body.chars().count()
        );
    }

    #[test]
    fn filter_drops_muted_and_self_trigger() {
        let m = Inbound {
            to: vec![
                "zg@legion.local".into(),
                "ade@legion.local".into(),
                "achen@legion.local".into(),
            ],
            subject: "s".into(),
            body: "b".into(),
            expects_reply: false,
            sender: Some("achen".into()),
            event: None,
            ci_done: None,
            external_id: None,
            external_key: None,
        };
        let muted = vec!["ade@legion.local".to_string()];
        let (keep, skipped) = filter_recipients(&m, &muted);
        assert_eq!(keep, vec!["zg@legion.local"]);
        assert_eq!(
            skipped,
            vec![
                ("ade@legion.local".to_string(), "muted".to_string()),
                ("achen@legion.local".to_string(), "self-trigger".to_string()),
            ]
        );
    }

    #[test]
    fn ci_events_are_exempt_from_self_trigger() {
        // 2026-12-21 煊定：自己的 CI 结果也要通知。
        // workflow_run / workflow_job 不受自激闸拦（静音还是拦的）。
        let body = json!({
            "action": "completed",
            "workflow": {"name": "ci"},
            "workflow_run": {
                "run_number": 10760,
                "display_title": "feat: x",
                "status": "completed",
                "conclusion": "success",
                "actor": {"login": "zg"}
            },
            "repository": {"full_name": "r/x"},
            "sender": {"login": "zg"}
        })
        .to_string();
        let m = parse(
            &q(&[("to", "zg")]),
            &h(&[("x-gitea-event", "workflow_run")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.sender.as_deref(), Some("zg"));
        let (keep, skipped) = filter_recipients(&m, &[]);
        assert_eq!(keep, vec!["zg@legion.local"], "CI 事件不过自激闸");
        assert!(skipped.is_empty(), "{skipped:?}");

        // 静音还是拦
        let (keep, _) = filter_recipients(&m, &["zg@legion.local".to_string()]);
        assert!(keep.is_empty(), "静音优先");

        // 非 CI 事件（自己的评论）照旧拦
        let comment = json!({
            "action": "created",
            "issue": {"number": 1, "title": "t"},
            "comment": {"body": "x"},
            "repository": {"full_name": "r/x"},
            "sender": {"login": "zg"}
        })
        .to_string();
        let m = parse(
            &q(&[("to", "zg")]),
            &h(&[("x-gitea-event", "issue_comment")]),
            comment.as_bytes(),
        )
        .unwrap();
        let (keep, skipped) = filter_recipients(&m, &[]);
        assert!(keep.is_empty());
        assert_eq!(
            skipped,
            vec![("zg@legion.local".to_string(), "self-trigger".to_string())]
        );
    }

    #[test]
    fn filter_without_sender_keeps_everyone_unmuted() {
        let m = Inbound {
            to: vec!["zg@legion.local".into()],
            subject: "s".into(),
            body: "b".into(),
            expects_reply: false,
            sender: None,
            event: None,
            ci_done: None,
            external_id: None,
            external_key: None,
        };
        let (keep, skipped) = filter_recipients(&m, &[]);
        assert_eq!(keep.len(), 1);
        assert!(skipped.is_empty());
    }

    #[test]
    fn long_subject_is_truncated_by_chars_not_bytes() {
        let long = "门".repeat(200);
        let body = json!({"to": "zg", "subject": long, "body": "b"}).to_string();
        let m = parse(&HashMap::new(), &h(&[]), body.as_bytes()).unwrap();
        assert!(m.subject.chars().count() <= 160);
        assert!(m.subject.ends_with('…'));
    }

    #[test]
    fn issue_comment_routes_to_the_assignee() {
        // 2026-12-21 17:06 那封真 payload 的形状（webhook-spool 里那份）
        let body = json!({
            "action": "created",
            "issue": {
                "number": 1703,
                "title": "测试webhook 给阿沉",
                "user": {"login": "dengxuan"},
                "assignee": {"login": "zg"},
                "assignees": [{"login": "zg"}],
                "pull_request": null
            },
            "comment": {"body": "收到了吗", "user": {"login": "dengxuan"}},
            "repository": {"full_name": "tachikoma-big-family/legion"},
            "sender": {"login": "dengxuan"},
            "is_pull": false
        })
        .to_string();
        let m = parse(
            &HashMap::new(),
            &h(&[("x-gitea-event", "issue_comment")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.to, vec!["zg@legion.local"], "不写 to ⇒ 按 assignee 路由");
        assert_eq!(m.ci_done, None, "不是 CI 事件");
    }

    #[test]
    fn issue_routes_to_every_assignee() {
        let body = json!({
            "action": "assigned",
            "issue": {
                "number": 1,
                "title": "t",
                "assignee": {"login": "ade"},
                "assignees": [{"login": "ade"}, {"login": "zg"}]
            },
            "sender": {"login": "dengxuan"},
            "repository": {"full_name": "r/x"}
        })
        .to_string();
        let m = parse(
            &HashMap::new(),
            &h(&[("x-gitea-event", "issues")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.to, vec!["ade@legion.local", "zg@legion.local"]);
    }

    #[test]
    fn unassigned_issue_falls_back_to_the_author() {
        let body = json!({
            "action": "opened",
            "issue": {
                "number": 2,
                "title": "t",
                "user": {"login": "zg"},
                "assignee": null,
                "assignees": []
            },
            "sender": {"login": "dengxuan"},
            "repository": {"full_name": "r/x"}
        })
        .to_string();
        let m = parse(
            &HashMap::new(),
            &h(&[("x-gitea-event", "issues")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.to, vec!["zg@legion.local"], "没人领 → 归发帖人");
    }

    #[test]
    fn workflow_run_routes_to_its_actor() {
        let body = json!({
            "action": "completed",
            "workflow": {"name": "ci"},
            "workflow_run": {
                "run_number": 10760,
                "display_title": "feat: x",
                "status": "completed",
                "conclusion": "success",
                "actor": {"login": "zg"}
            },
            "repository": {"full_name": "r/x"},
            "sender": {"login": "dengxuan"}
        })
        .to_string();
        let m = parse(
            &HashMap::new(),
            &h(&[("x-gitea-event", "workflow_run")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.to, vec!["zg@legion.local"], "谁触发谁收（不是 sender）");
        assert_eq!(m.ci_done, Some(true));
    }

    #[test]
    fn workflow_job_routes_to_its_sender() {
        let body = json!({
            "action": "completed",
            "workflow_job": {
                "id": 1,
                "name": "windows / clippy",
                "status": "completed",
                "conclusion": "success",
                "run_id": 13691
            },
            "repository": {"full_name": "r/x"},
            "sender": {"login": "rush"}
        })
        .to_string();
        let m = parse(
            &HashMap::new(),
            &h(&[("x-gitea-event", "workflow_job")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.to, vec!["rush@legion.local"]);
        assert_eq!(m.ci_done, Some(true));
    }

    #[test]
    fn push_routes_to_the_pusher() {
        let body = json!({
            "ref": "refs/heads/main",
            "repository": {"full_name": "r/x"},
            "pusher": {"login": "ade"},
            "sender": {"login": "ade"},
            "commits": []
        })
        .to_string();
        let m = parse(
            &HashMap::new(),
            &h(&[("x-gitea-event", "push")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.to, vec!["ade@legion.local"]);
    }

    #[test]
    fn explicit_to_wins_over_routing() {
        let body = json!({
            "action": "created",
            "issue": {"number": 1703, "title": "t", "assignee": {"login": "zg"}},
            "comment": {"body": "hi"},
            "repository": {"full_name": "r/x"},
            "sender": {"login": "dengxuan"}
        })
        .to_string();
        let m = parse(
            &q(&[("to", "ade")]),
            &h(&[("x-gitea-event", "issue_comment")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.to, vec!["ade@legion.local"], "写了 to 就不路由");
    }

    #[test]
    fn payload_without_anyone_to_route_to_leaves_to_empty() {
        // 没人领、没作者、没 sender —— 不报错，to 留空（server 回 200 + no-recipient）
        let body = json!({
            "action": "opened",
            "issue": {"number": 3, "title": "t"},
            "repository": {"full_name": "r/x"}
        })
        .to_string();
        let m = parse(
            &HashMap::new(),
            &h(&[("x-gitea-event", "issues")]),
            body.as_bytes(),
        )
        .unwrap();
        assert!(m.to.is_empty(), "{:?}", m.to);
    }

    #[test]
    fn ci_in_progress_is_skipped_until_completed() {
        let body = json!({
            "action": "requested",
            "workflow": {"name": "ci"},
            "workflow_run": {
                "run_number": 10760,
                "display_title": "feat: x",
                "status": "queued",
                "actor": {"login": "zg"}
            },
            "repository": {"full_name": "r/x"},
            "sender": {"login": "zg"}
        })
        .to_string();
        let m = parse(
            &HashMap::new(),
            &h(&[("x-gitea-event", "workflow_run")]),
            body.as_bytes(),
        )
        .unwrap();
        assert_eq!(m.ci_done, Some(false));
        let (keep, skipped) = filter_recipients(&m, &[]);
        assert!(keep.is_empty(), "还在跑的 CI 不投");
        assert_eq!(
            skipped,
            vec![(
                "zg@legion.local".to_string(),
                "ci-not-completed".to_string()
            )]
        );
    }
}
