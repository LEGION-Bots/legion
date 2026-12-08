//! `legion_schedule_list` 的执行体。
//!
//! 一条读工具，但**不是裸查表**：它把「下次何时响」算出来（`nextAt`）——
//! 那是 agent 和用户都真正想问的那个问题，而它**不能自己算**（没有钟）。

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::{json, Value};

use legion_core::domain::schedule::{now_secs, Alarm};
use legion_core::schedule;

use crate::tools::platform_spec;

use super::{opt_str, parse_args, ScheduleCtx};

/// `nextAt` 的视野 —— **一年**。
///
/// ## 为什么不取 60 天（更省）
///
/// `None` 的语义是「不会再响了」。60 天视野下，一条「明年 3 月 1 日」的 once
/// 会返回 `null` ⇒ agent 回用户「它不会响了」—— **是错的，而且看起来很有把握**。
/// 一年覆盖所有人会手建的日期范围；再远的人会用更近的闹钟。
const NEXT_HORIZON_SECS: i64 = 366 * 86_400;

/// 读闹钟。
pub struct LegionScheduleListTool {
    ctx: ScheduleCtx,
}

impl LegionScheduleListTool {
    pub(crate) fn new(ctx: ScheduleCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionScheduleListTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_schedule_list")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        // 空参 = 读全部（资源型正当用法，不是错）
        let args = if arguments.trim().is_empty() {
            json!({})
        } else {
            parse_args(arguments)?
        };

        // ⚠️ 空串 / 全空白 = **没传**，不是「查一条叫空的泳道」。
        //    当成「某个 agent」会查出一空结果，agent 就会回用户「你没有闹钟」——
        //    而它其实只是没把 agentId 填清。
        let agent = opt_str(&args, "agentId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        // ⭐ **一次全查，内存里筛** —— 不调两次仓储。
        //
        // 判据：`matched` 和 `libraryTotal` 必须来自**同一次读**。
        // 查两次的后果：两次之间有人加了一条 ⇒ 「筛出 0 条、库里有 1 条」，
        // agent 会以为「他有一条被筛掉了」，而实际上那条是刚建的。
        let all = schedule::list(&self.ctx.db, None)
            .map_err(|e| anyhow::anyhow!("读闹钟失败：{e}"))?;
        let library_total = all.alarms.len();

        let picked: Vec<&Alarm> = match &agent {
            Some(want) => all.alarms.iter().filter(|a| &a.agent_id == want).collect(),
            None => all.alarms.iter().collect(),
        };

        let now = now_secs();

        let items: Vec<Value> = picked
            .iter()
            .map(|a| {
                let next = a.next_after(now, NEXT_HORIZON_SECS);
                json!({
                    "id": a.id,
                    "name": a.name,
                    "agentId": a.agent_id,
                    "createdBy": a.created_by,
                    "enabled": a.enabled,
                    "describe": schedule::describe(a),
                    "prompt": a.prompt,
                    "trigger": a.trigger,
                    "window": a.window,
                    "createdAt": a.created_at,
                    "createdAtLocal": schedule::fmt_time(a.created_at),
                    // 「上次何时响过」—— 从没响过给 null（不是 0：那是 1970 年）
                    "lastFiredAt": a.last_fired_at,
                    "lastFiredAtLocal": a.last_fired_at.map(schedule::fmt_time),
                    // ⭐ 下次何时响。null = 一年内不会再响（已过期 / 窗口关了）
                    "nextAt": next,
                    "nextAtLocal": next.map(schedule::fmt_time),
                    // 状态是**三个来源合成的**一个结论：用户开关 · 窗口 · once 过期
                    "state": state_of(a, now),
                })
            })
            .collect();

        // ⚠️ `skipped` 非空 = 库里有坏数据。**必须让 agent 知道**：
        //    装作不存在 ⇒ 用户以为自己删错了，会重建一条一模一样的。
        let skipped: Vec<Value> = all
            .skipped
            .iter()
            .map(|s| json!({ "id": s.id, "error": s.error }))
            .collect();

        Ok(json!({
            "items": items,
            "skipped": skipped,
            "status": {
                "matched": items.len(),
                // 筛之前的全库条数 —— `matched: 0` 且它 > 0 ⇒ **条件筛窄了**，
                // 别回「你没有闹钟」
                "libraryTotal": library_total,
                "enabled": picked.iter().filter(|a| a.enabled).count(),
                "skipped": all.skipped.len(),
                // 这一刻是几号 —— agent 没有钟，「nextAt 是明天还是下周」它推不出来
                "now": now,
                "nowLocal": schedule::fmt_time(now),
            },
            "changed": [],
        })
        .to_string())
    }
}

/// 一条闹钟此刻的状态 —— 三个来源合成一个结论。
///
/// ⚠️ 为什么不让 agent 自己按 `enabled` + 窗口 + trigger 推：
/// **它会推错**，而且要推三个字段的交叉。这里给一个词，它直接转述。
fn state_of(a: &Alarm, now: i64) -> &'static str {
    if !a.enabled {
        return "disabled";
    }
    if a.is_expired(now) {
        return "expired";
    }
    if now < a.window.start_at {
        return "outOfWindow";
    }
    if a.window.end_at.is_some_and(|e| now > e) {
        return "outOfWindow";
    }
    "active"
}
