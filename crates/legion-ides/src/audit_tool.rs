//! `legion_audit` / `legion_audit_detail` 的**执行体**。
//!
//! 查的是「这个 agent 自己干过什么」（`chat_tool_call` 表）。
//!
//! # ⚠️ 为什么是两个工具，不是一个带 `detail: true`
//!
//! | 方案 | 好处 | 坏处 |
//! |---|---|---|
//! | 一个 tool + `detail` 布尔 | toolset 不膨胀 | ⚠️「空参读什么」歧义爆炸（流水账没有「当前值」）；而且 `detail` 是个布尔开关 —— 正是 §9.2 要戒的形状 |
//! | **两个 tool**（本实现） | description 各自干净，agent 不易用错 | toolset 多一个 |
//!
//! 判据来自 `docs/tool-design.md` §9.5：**列表瘦 / 详情胖**，
//! 体积问题用**两级**解，不用**截断**解。
//!
//! # ⚠️⚠️ 四条边界（写进 description，也是实现纪律）
//!
//! 1. **只读** —— 不能删、不能清空。清库是**人的动作**（`delete_agent_history` 不是工具）
//! 2. **只看自己** —— `agent_id` 在构造时绑死，结构上够不到别人的流水
//! 3. **`ok` ≠ 业务成功** —— 上游 `ok = detail.is_none()`，`read` 一个不存在的文件也 `ok=true`
//! 4. **没有库时如实说看不到** —— 不是「0 条」（0 和「不知道」是两件事）

use anyhow::{Context, Result};
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};

use legion_core::chat_log::{self, AUDIT_MAX_PAGE_SIZE};
use legion_core::domain::chat::{OkFilter, ToolCallQuery};

use crate::scope::{AuditTarget, LegionScope};
use crate::tools::platform_spec;

/// 拼一个「没有库」的返回 —— 必须**明说看不到**，不能说 0 条。
fn no_library(reason: &str) -> String {
    serde_json::json!({
        "items": [],
        "status": {
            "matched": null,
            "scanned": null,
            "returned": 0,
            "hasMore": false,
            "available": false,
        },
        "changed": [],
        "message": format!(
            "看不到工具流水：{reason}。\n\
             ⚠️ 这不是「0 条」—— 是**读不到**。别据此说「你没调用过工具」。"
        ),
    })
    .to_string()
}

/// 把字符串参数取出来（空串当没给）。
fn opt_str(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn parse_args(arguments: &str) -> Result<serde_json::Value> {
    if arguments.trim().is_empty() {
        // ⚠️ 空参数是**正当用法**（空参 = 看最近几条）
        return Ok(serde_json::json!({}));
    }
    serde_json::from_str(arguments)
        .with_context(|| format!("参数不是合法 JSON（收到：{arguments}）"))
}

// ───────────────────────── 列表 ─────────────────────────

pub struct LegionAuditTool {
    audit: Option<AuditTarget>,
}

impl LegionAuditTool {
    pub fn new(scope: &LegionScope) -> Self {
        Self {
            audit: scope.audit_target().cloned(),
        }
    }
}

#[async_trait]
impl Tool for LegionAuditTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_audit")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        let Some(target) = &self.audit else {
            // ⚠️ 没有库 ⇒ 如实说看不到（不是 0 条）
            return Ok(no_library("这个环境没有接聊天记录库"));
        };

        // `ok` 三态 —— 认不出来的值**报错不猜**（猜错会让 agent 以为筛过了）
        let ok = match opt_str(&args, "ok") {
            None => None,
            Some(s) => Some(OkFilter::parse(&s).ok_or_else(|| {
                anyhow::anyhow!("`ok` 只能是 \"succeeded\" / \"failed\" / \"pending\"，收到 {s:?}")
            })?),
        };

        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize);
        let cursor = args.get("cursor").and_then(|v| v.as_i64());

        let q = ToolCallQuery {
            name: opt_str(&args, "name"),
            ok,
            q: opt_str(&args, "q"),
            from: opt_str(&args, "from"),
            to: opt_str(&args, "to"),
            limit,
            cursor,
        };

        // ⚠️ 必须 clone Arc 进 spawn_blocking —— 借 `&self` 的引用活不到任务里
        let db = target.db().clone();
        let agent = target.agent_id().to_owned();
        // ⚠️ SQLite 是阻塞的 ⇒ 别卡在 async 线程上
        let page = tokio::task::spawn_blocking(move || chat_log::list_tool_calls(&db, &agent, &q))
            .await
            .context("审计查询任务挂了")??;

        // ── 统一信封（docs/tool-design.md §0.5.4）：根 / status / changed ──
        //
        // ⚠️⚠️ `available` **两种路径都必须有**。
        //    第一版只在「没有库」时给 `available: false`，正常返回里没这个键 ——
        //    于是 agent 读 `status.available` 拿到 `undefined`，
        //    而 `if (status.available)` 对 `undefined` 是 **falsy** ⇒
        //    **把「能查到」误判成「看不到」**。
        //
        // ⇒ 判据：**同一个字段，两条路都得有值**。只在一条分支给，
        //   等于让另一条分支产生「缺省即否定」的歧义。
        let mut status = serde_json::to_value(&page.status).unwrap_or_default();
        status["available"] = serde_json::json!(true);

        let mut out = serde_json::json!({
            "items": page.items,
            "status": status,
            "changed": [],   // ⭐ 读操作给 []，不是省略
            "nextCursor": page.next_cursor,
        });

        // ⚠️ limit 被夹了必须说 —— 不许让 agent 以为它看见了全部
        if page.status.limit_clamped() {
            out["message"] = serde_json::json!(format!(
                "⚠️ 你要 {} 条，一次最多给 {} 条（已按 {} 条返回）。用 nextCursor 翻页。",
                page.status.limit_requested.unwrap_or(0),
                AUDIT_MAX_PAGE_SIZE,
                page.status.limit_applied,
            ));
        }

        Ok(out.to_string())
    }
}

// ───────────────────────── 详情 ─────────────────────────

pub struct LegionAuditDetailTool {
    audit: Option<AuditTarget>,
}

impl LegionAuditDetailTool {
    pub fn new(scope: &LegionScope) -> Self {
        Self {
            audit: scope.audit_target().cloned(),
        }
    }
}

#[async_trait]
impl Tool for LegionAuditDetailTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_audit_detail")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        let Some(target) = &self.audit else {
            return Ok(no_library("这个环境没有接聊天记录库"));
        };

        // ⚠️ `id` 必填 —— 详情没有「当前值」这个概念（流水账不是资源型）
        let id = args.get("id").and_then(|v| v.as_i64()).ok_or_else(|| {
            anyhow::anyhow!(
                "`id` 必填（就是列表里的 `seq`）。\n\
                     详情没有「当前值」可读 —— 先用 legion_audit 拿到 seq。"
            )
        })?;

        // ⚠️ 必须 clone Arc 进 spawn_blocking —— 借 `&self` 的引用活不到任务里
        let db = target.db().clone();
        let agent = target.agent_id().to_owned();
        let got = tokio::task::spawn_blocking(move || chat_log::get_tool_call(&db, &agent, id))
            .await
            .context("审计详情任务挂了")??;

        match got {
            Some(rec) => Ok(serde_json::json!({
                "item": rec,
                "changed": [],
            })
            .to_string()),
            None => Ok(serde_json::json!({
                "item": null,
                "changed": [],
                "status": { "available": true, "found": false },
                "message": format!(
                    "没有 seq = {id} 的记录。\n\
                     ⚠️ 两种可能：① 这个 id 不存在 ② 它属于别的 agent（你只能看自己的）"
                ),
            })
            .to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::chat::ToolCallRecord;
    use std::sync::Arc;

    fn db() -> Arc<legion_core::db::Db> {
        let db = legion_core::db::Db::open_in_memory().unwrap();
        chat_log::migrate(&db).unwrap();
        Arc::new(db)
    }

    fn seed(db: &legion_core::db::Db, agent: &str) {
        chat_log::record_tool_start(
            db,
            &ToolCallRecord {
                agent_id: agent.into(),
                turn_id: format!("{agent}#1"),
                call_id: "c1".into(),
                iter: 1,
                name: "read".into(),
                arguments: r#"{"path":"a.rs"}"#.into(),
                ok: None,
                elapsed_ms: None,
                detail: None,
                result_size: None,
                started_at: "2026-10-28T01:00:00Z".into(),
            },
        )
        .unwrap();
    }

    async fn call(tool: &LegionAuditTool, args: &str) -> serde_json::Value {
        serde_json::from_str(&tool.call(args).await.unwrap()).unwrap()
    }

    /// ⭐⭐ `available` 两条路都得有 —— 只在一条分支给，
    /// 另一条读出来是 `undefined`，而 `if (undefined)` 是 falsy ⇒ 误判成「看不到」。
    #[tokio::test]
    async fn available_is_present_on_both_paths() {
        // ① 有库
        let d = db();
        seed(&d, "t1");
        let ok = call(
            &LegionAuditTool::new(&LegionScope::with_audit("/tmp", d, "t1")),
            "",
        )
        .await;
        assert_eq!(
            ok["status"]["available"],
            serde_json::json!(true),
            "能查到时必须显式 available=true（不能靠缺省）"
        );

        // ② 没库
        let none = call(&LegionAuditTool::new(&LegionScope::bare("/tmp")), "").await;
        assert_eq!(none["status"]["available"], serde_json::json!(false));
    }

    /// 没库时**不能崩**，而且必须说「看不到」而不是「0 条」。
    #[tokio::test]
    async fn no_library_says_cannot_see_not_zero() {
        let v = call(&LegionAuditTool::new(&LegionScope::bare("/tmp")), "").await;
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("看不到"), "要说「看不到」，实际：{msg}");
        assert!(
            msg.contains("不是「0 条」"),
            "要明确否认「0 条」的解读，实际：{msg}"
        );
        // matched/scanned 是 null，不是 0 —— 0 会被读成「确实没有」
        assert!(v["status"]["matched"].is_null(), "未知必须是 null，不是 0");
        assert!(v["status"]["scanned"].is_null());
    }

    /// `ok` 只认三个值，认不出来的**报错不猜**。
    ///
    /// ⚠️ 猜（比如把 `onlyFailed` 当成 `failed`）会让 agent 以为筛过了。
    #[tokio::test]
    async fn unknown_ok_value_is_an_error_not_a_guess() {
        let d = db();
        let tool = LegionAuditTool::new(&LegionScope::with_audit("/tmp", d, "t1"));
        let err = tool.call(r#"{"ok":"onlyFailed"}"#).await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("succeeded"), "报错要说清合法值：{msg}");
        assert!(msg.contains("pending"));
    }

    /// 详情 **必须**给 `id` —— 流水账没有「当前值」可读。
    #[tokio::test]
    async fn detail_requires_id() {
        let d = db();
        let tool = LegionAuditDetailTool::new(&LegionScope::with_audit("/tmp", d, "t1"));
        let err = tool.call("{}").await.unwrap_err();
        assert!(err.to_string().contains("id"));
    }

    /// 详情读不到时返回 `null` + 解释，**不报错**。
    ///
    /// ⚠️ 「不存在」和「越权」是两种可能，消息里都要提 ——
    /// 否则 agent 会以为「这条记录没了」。
    #[tokio::test]
    async fn detail_missing_returns_null_with_explanation() {
        let d = db();
        let tool = LegionAuditDetailTool::new(&LegionScope::with_audit("/tmp", d, "t1"));
        let v: serde_json::Value =
            serde_json::from_str(&tool.call(r#"{"id":999}"#).await.unwrap()).unwrap();
        assert!(v["item"].is_null());
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("不存在"), "{msg}");
        assert!(msg.contains("别的 agent"), "要提「可能是别人的」：{msg}");
    }

    /// 空参数串是**正当用法**（= 看最近几条），不是错误。
    #[tokio::test]
    async fn empty_arguments_is_valid() {
        let d = db();
        seed(&d, "t1");
        let v = call(
            &LegionAuditTool::new(&LegionScope::with_audit("/tmp", d, "t1")),
            "",
        )
        .await;
        assert_eq!(v["status"]["matched"], serde_json::json!(1));
    }
}
