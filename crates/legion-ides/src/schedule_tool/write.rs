//! 三条写工具：`create` / `update` / `delete`。
//!
//! # ⚠️ 这一层最容易写错的地方：**口的形状**
//!
//! 参数是「人写的形状」（`kind` + `09:00` + `[mon, fri]`），库里是「机器形状」
//! （带 tag 的 enum + epoch 秒）。中间那次转换就是本文件，而它**只该有一份** ——
//! 界面那条口（Tauri IPC）传的是结构化 JSON，不需要这层；但凡是「人写字符串」
//! 进来的地方都走这里同一个 `trigger_from_args`。

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::{json, Value};

use legion_core::domain::schedule::{
    now_secs, parse_local_datetime, parse_time_of_day, parse_weekdays, Alarm, TimeOfDay, Trigger,
    Window,
};
use legion_core::schedule::{self, AlarmInput, AlarmPatch, ScheduleError, WriteOutcome};

use crate::tools::platform_spec;

use super::{fail, opt_bool, opt_str, parse_args, required_id, ScheduleCtx};

/// 把信封（`Value`）变成工具返回值（`String`）。
///
/// ⚠️ 收口成一个函数，因为 `Tool::call` 的签名是 `Result<String>` ——
/// 散在各处写 `.to_string()` 迟早漏一个，而漏的那个是**编译错误**（还算好）
/// 还是**形状不一致**（更糟）取决于上下文。
fn emit(v: Value) -> Result<String> {
    Ok(v.to_string())
}

/// 缺字段时的提示 —— **指向真正能给答案的那个工具**。
fn missing_hint(kind: &str) -> String {
    match kind {
        "once" => {
            "`once` 要给 `at`，如 `at: \"2026-12-15 10:00\"`（本地时间，也可只写日期 = 当天 00:00）"
                .into()
        }
        "daily" => "`daily` 要给 `time`，如 `time: \"09:00\"`".into(),
        "weekly" => {
            "`weekly` 要给 `days` + `time`，如 `days: [\"mon\",\"wed\",\"fri\"], time: \"09:00\"`"
                .into()
        }
        "every" => "`every` 要给 `everyMinutes`，如 `everyMinutes: 90`（最细 1 分钟）".into(),
        _ => {
            "`kind` 只能是 once / daily / weekly / every。要看现有的怎么写：`legion_schedule_list`"
                .into()
        }
    }
}

/// 时间格式错时给的那句话（**同一个坑说同一句话**，不要在四处写四个版本）。
const TIME_HINT: &str =
    "时间用 `2026-12-15 10:00`（本地时间），钟点用 `09:00`。agent 算不了 epoch，别自己换算。";

/// 把「口的形状」拼成 [`Trigger`]。
///
/// `anchor` 是 `every` 起算点的缺省 —— 判据（煊 2026-12-08）：
/// start-at 是最确定的，因为闹钟不可能早于被创建。
pub(crate) fn trigger_from_args(args: &Value, anchor: i64) -> Result<Trigger, String> {
    let kind = opt_str(args, "kind").unwrap_or_default();
    let kind = kind.trim();

    let time = |kind: &str| -> Result<TimeOfDay, String> {
        let raw = opt_str(args, "time").ok_or_else(|| missing_hint(kind))?;
        parse_time_of_day(&raw)
    };

    Ok(match kind {
        "once" => {
            let raw = opt_str(args, "at").ok_or_else(|| missing_hint("once"))?;
            Trigger::Once {
                at: parse_local_datetime(&raw)?,
            }
        }
        "daily" => Trigger::Daily { at: time("daily")? },
        "weekly" => {
            let days = opt_weekdays(args).ok_or_else(|| missing_hint("weekly"))?;
            Trigger::Weekly {
                days: parse_weekdays(&days)?,
                at: time("weekly")?,
            }
        }
        "every" => {
            let minutes = args
                .get("everyMinutes")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| missing_hint("every"))?;
            if minutes < 1 {
                return Err(format!(
                    "`everyMinutes` 至少 1 分钟（收到 {minutes}）—— 比这更细的是 watchdog 的活，不是闹钟"
                ));
            }
            Trigger::Every {
                every_secs: minutes.saturating_mul(60),
                anchor,
            }
        }
        _ => return Err(missing_hint("")),
    })
}

fn opt_weekdays(args: &Value) -> Option<Vec<String>> {
    let arr = args.get("days")?.as_array()?;
    let v: Vec<String> = arr
        .iter()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect();
    if v.is_empty() {
        return None;
    }
    Some(v)
}

/// 时间串参数 → epoch。**空串当没传**（`opt_str` 会给 `Some("")`）。
fn opt_time(args: &Value, key: &str) -> Result<Option<i64>, String> {
    match opt_str(args, key) {
        Some(s) if s.trim().is_empty() => Ok(None),
        Some(s) => parse_local_datetime(&s).map(Some),
        None => Ok(None),
    }
}

/// `opt_time` 的「失败就回信封」版本 —— 时间格式错是 agent 能自救的。
macro_rules! time_or_fail {
    ($args:expr, $key:expr, $ctx:expr) => {
        match opt_time(&$args, $key) {
            Ok(v) => v,
            Err(msg) => {
                return emit(fail(
                    "schedule_bad_time",
                    format!("`{}`：{msg}", $key),
                    TIME_HINT,
                    $ctx.brief_status(),
                ))
            }
        }
    };
}

/// `ScheduleError` → 返回值。
///
/// `Invalid` 是 agent 能自救的（时间写错、字段缺失）⇒ 信封。
/// `Db` 是内部错误 ⇒ `Err`（那不是 agent 能自救的事）。
fn respond_err(e: ScheduleError, ctx: &ScheduleCtx) -> Result<String> {
    match e {
        ScheduleError::Invalid(msg) => emit(fail(
            "schedule_invalid",
            msg,
            "时间用 `2026-12-15 10:00` / 钟点用 `09:00`；改了节奏要给整套 kind + 对应的字段。",
            ctx.brief_status(),
        )),
        other => Err(anyhow::anyhow!("写闹钟失败：{other}")),
    }
}

/// 把一条闹钟渲染成工具返回里的样子（**跟 `list` 里那一份同形状**）。
fn alarm_value(a: &Alarm, now: i64) -> Value {
    let next = a.next_after(now, 366 * 86_400);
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
        "lastFiredAt": a.last_fired_at,
        "lastFiredAtLocal": a.last_fired_at.map(schedule::fmt_time),
        "nextAt": next,
        "nextAtLocal": next.map(schedule::fmt_time),
    })
}

// ══════════════════════════════ create ══════════════════════════════

/// 建一条闹钟。
pub struct LegionScheduleCreateTool {
    ctx: ScheduleCtx,
}

impl LegionScheduleCreateTool {
    pub(crate) fn new(ctx: ScheduleCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionScheduleCreateTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_schedule_create")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let ctx = &self.ctx;

        let name = opt_str(&args, "name").unwrap_or_default();
        let name = name.trim().to_string();
        if name.is_empty() {
            return emit(fail(
                "schedule_missing_name",
                "闹钟要有名字 —— 界面上每行都靠它认",
                "给一句短话，如 `name: \"晨间巡检\"`",
                ctx.brief_status(),
            ));
        }
        let prompt = opt_str(&args, "prompt").unwrap_or_default();
        if prompt.trim().is_empty() {
            return emit(fail(
                "schedule_missing_prompt",
                "闹钟要有「到点做什么」—— 那是它叫醒 agent 时唯一能给的信息",
                "把你希望被叫醒后做的事写清楚（原文会交给 agent，不摘要）",
                ctx.brief_status(),
            ));
        }

        // ⚠️ 窗口先算，因为 `every` 的 anchor 缺省要用它（「从什么时候起每隔 6 小时」）
        let window_start = time_or_fail!(args, "startAt", ctx);
        let window_end = time_or_fail!(args, "endAt", ctx);
        let anchor = window_start.unwrap_or_else(now_secs);

        let trigger =
            match trigger_from_args(&args, anchor) {
                Ok(t) => t,
                Err(msg) => return emit(fail(
                    "schedule_bad_trigger",
                    msg,
                    "四种节奏：`once` + `at` / `daily` + `time` / `weekly` + `days` + `time` / \
                     `every` + `everyMinutes`",
                    ctx.brief_status(),
                )),
            };

        // `agentId` 缺省 = 自己（煊 2026-12-08：默认建立给自己）。
        let agent_id = opt_str(&args, "agentId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ctx.agent_id.clone());

        let input = AlarmInput {
            agent_id: agent_id.clone(),
            // ⚠️ 平台注入，**不是参数** —— 能自己填就能冒名，`may_write` 当场失效
            created_by: ctx.actor.clone(),
            name,
            prompt,
            trigger,
            window_start,
            window_end,
            enabled: opt_bool(&args, "enabled").unwrap_or(true),
        };

        let alarm = match schedule::create(&ctx.db, input) {
            Ok(a) => a,
            Err(e) => return respond_err(e, ctx),
        };

        // ⭐ 落库之后才通知（在失败分支上叫会让界面白刷一遍）
        ctx.notify_changed();

        let now = now_secs();
        emit(json!({
            "items": [alarm_value(&alarm, now)],
            "status": {
                "now": now,
                "nowLocal": schedule::fmt_time(now),
            },
            "changed": [
                { "field": "created", "from": null, "to": alarm.id },
                // ⭐ 挂在别人泳道上要说出来 —— 否则 agent 以为它只是给自己设的
                { "field": "agentId", "from": null, "to": agent_id },
            ],
        }))
    }
}

// ══════════════════════════════ update ══════════════════════════════

/// 改一条闹钟（字段级 patch）。
pub struct LegionScheduleUpdateTool {
    ctx: ScheduleCtx,
}

impl LegionScheduleUpdateTool {
    pub(crate) fn new(ctx: ScheduleCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionScheduleUpdateTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_schedule_update")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let ctx = &self.ctx;

        let id = match required_id(&args) {
            Ok(id) => id,
            Err(envelope) => return emit(envelope),
        };

        let current = match schedule::get(&ctx.db, &id) {
            Ok(Some(a)) => a,
            Ok(None) => {
                return emit(fail(
                    "schedule_not_found",
                    format!("没有 id 为 `{id}` 的闹钟"),
                    "用 `legion_schedule_list` 拿正确的 id；可能是别人刚删的。",
                    ctx.brief_status(),
                ))
            }
            Err(e) => return Err(anyhow::anyhow!("读闹钟失败：{e}")),
        };

        // ⚠️ 窗口先算：改了 `startAt` 又换 `kind=every` 时，anchor 要跟着新起点走。
        let wants_window = args.get("startAt").is_some() || args.get("endAt").is_some();
        let window: Option<Window> = if wants_window {
            let start_at = time_or_fail!(args, "startAt", ctx).unwrap_or(current.window.start_at);
            let end_at = match opt_str(&args, "endAt") {
                // ⚠️ 空串 = **清掉终点**（永不结束），跟「没传」是两件事
                Some(s) if s.trim().is_empty() => None,
                Some(s) => match parse_local_datetime(&s) {
                    Ok(t) => Some(t),
                    Err(msg) => {
                        return emit(fail(
                            "schedule_bad_time",
                            format!("`endAt`：{msg}"),
                            TIME_HINT,
                            ctx.brief_status(),
                        ))
                    }
                },
                None => current.window.end_at,
            };
            let w = Window { start_at, end_at };
            if let Err(msg) = w.validate() {
                return emit(fail(
                    "schedule_bad_window",
                    msg,
                    "窗口终点不能早于起点。想过期就停用它（enabled:false），不用把终点设到过去。",
                    ctx.brief_status(),
                ));
            }
            Some(w)
        } else {
            None
        };

        // ⚠️ 只有给了 `kind` 才动节奏 —— 判断依据是**有没有 kind**，
        //    不是「有没有 time」（`daily` 改成 `weekly` 时 time 可能没变）
        let trigger = if opt_str(&args, "kind").is_some() {
            let anchor = window
                .map(|w| w.start_at)
                .unwrap_or(current.window.start_at);
            match trigger_from_args(&args, anchor) {
                Ok(t) => Some(t),
                Err(msg) => {
                    return emit(fail(
                        "schedule_bad_trigger",
                        msg,
                        "改节奏要**整套给**：kind + 对应的 time/at/days/everyMinutes。\
                         只想停用它 ⇒ `enabled: false`。",
                        ctx.brief_status(),
                    ))
                }
            }
        } else {
            None
        };

        let patch = AlarmPatch {
            name: opt_str(&args, "name").map(|s| s.trim().to_string()),
            prompt: opt_str(&args, "prompt"),
            trigger,
            window,
            enabled: opt_bool(&args, "enabled"),
        };

        match schedule::update(&ctx.db, &id, patch, &ctx.actor) {
            Ok(WriteOutcome::Ok(next)) => {
                ctx.notify_changed();
                let now = now_secs();
                let changed = diff(&current, &next);
                emit(json!({
                    "items": [alarm_value(&next, now)],
                    "status": {
                        "now": now,
                        "nowLocal": schedule::fmt_time(now),
                    },
                    // ⚠️ 没真变就给 `[]`（幂等写也是这个规矩）
                    "changed": changed,
                }))
            }
            Ok(WriteOutcome::NotFound) => emit(fail(
                "schedule_not_found",
                format!("没找到 id 为 `{id}` 的闹钟"),
                "用 `legion_schedule_list` 拿正确的 id；可能是别人刚删的。",
                ctx.brief_status(),
            )),
            Ok(WriteOutcome::NotOwner { created_by }) => emit(fail(
                "schedule_not_owner",
                format!("`{id}` 是 `{created_by}` 建的，你不是它的建者"),
                "只有建者能改。要一条你自己的 ⇒ 用 `legion_schedule_create` 另建（`agentId` 填你自己）。",
                ctx.brief_status(),
            )),
            Err(e) => respond_err(e, ctx),
        }
    }
}

/// 真变了哪些字段 —— **只报真变了的**。
fn diff(before: &Alarm, after: &Alarm) -> Value {
    let mut out = Vec::new();
    let mut push = |field: &str, from: Value, to: Value| {
        if from != to {
            out.push(json!({ "field": field, "from": from, "to": to }));
        }
    };
    push("name", json!(before.name), json!(after.name));
    push("prompt", json!(before.prompt), json!(after.prompt));
    push("enabled", json!(before.enabled), json!(after.enabled));
    push("trigger", json!(before.trigger), json!(after.trigger));
    push("window", json!(before.window), json!(after.window));
    json!(out)
}

// ══════════════════════════════ delete ══════════════════════════════

/// 删一条闹钟（物理删）。
pub struct LegionScheduleDeleteTool {
    ctx: ScheduleCtx,
}

impl LegionScheduleDeleteTool {
    pub(crate) fn new(ctx: ScheduleCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionScheduleDeleteTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_schedule_delete")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let ctx = &self.ctx;

        let id = match required_id(&args) {
            Ok(id) => id,
            Err(envelope) => return emit(envelope),
        };

        match schedule::delete(&ctx.db, &id, &ctx.actor) {
            Ok(WriteOutcome::Ok(before)) => {
                ctx.notify_changed();
                emit(json!({
                    "items": [{
                        "id": before.id,
                        "name": before.name,
                        "agentId": before.agent_id,
                    }],
                    "status": ctx.brief_status(),
                    "changed": [{ "field": "deleted", "from": before.id, "to": null }],
                }))
            }
            Ok(WriteOutcome::NotFound) => emit(fail(
                "schedule_not_found",
                format!("没找到 id 为 `{id}` 的闹钟"),
                "用 `legion_schedule_list` 拿正确的 id；可能已经删掉了。",
                ctx.brief_status(),
            )),
            Ok(WriteOutcome::NotOwner { created_by }) => emit(fail(
                "schedule_not_owner",
                format!("`{id}` 是 `{created_by}` 建的，你不是它的建者，删不了"),
                "只有建者能删。只是想让它别响 ⇒ `legion_schedule_update` 带 `enabled: false`。",
                ctx.brief_status(),
            )),
            Err(e) => respond_err(e, ctx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: u8, m: u8) -> TimeOfDay {
        TimeOfDay::new(h, m).unwrap()
    }

    /// 四种节奏都能从「口的形状」拼出来。
    #[test]
    fn 四种节奏都能解析() {
        let t = trigger_from_args(&json!({"kind": "daily", "time": "09:00"}), 1000).unwrap();
        assert_eq!(t, Trigger::Daily { at: at(9, 0) });

        let t = trigger_from_args(
            &json!({"kind": "weekly", "days": ["fri", "mon"], "time": "17:30"}),
            1000,
        )
        .unwrap();
        assert_eq!(
            t,
            Trigger::Weekly {
                days: vec![
                    legion_core::domain::schedule::Weekday::Mon,
                    legion_core::domain::schedule::Weekday::Fri,
                ],
                at: at(17, 30)
            },
            "按周次排序：周一在前，不是字符串序"
        );

        let t = trigger_from_args(&json!({"kind": "every", "everyMinutes": 90}), 555).unwrap();
        assert_eq!(
            t,
            Trigger::Every {
                every_secs: 5400,
                anchor: 555
            }
        );

        let t =
            trigger_from_args(&json!({"kind": "once", "at": "2026-12-15 10:00"}), 1000).unwrap();
        assert!(matches!(t, Trigger::Once { .. }));
    }

    /// 缺字段要给**能照着做**的提示，不是「参数错误」。
    #[test]
    fn 缺字段的提示要指路() {
        let e = trigger_from_args(&json!({"kind": "weekly", "time": "09:00"}), 0).unwrap_err();
        assert!(e.contains("days"), "提示要说明缺哪个字段：{e}");

        let e = trigger_from_args(&json!({"kind": "what"}), 0).unwrap_err();
        assert!(e.contains("once"), "四种节奏都要列出来：{e}");
    }

    /// 最细 1 分钟 —— 这条是**闹钟 vs watchdog 的分界**，不是随手定的数。
    #[test]
    fn 太细的间隔被拒且说清为什么() {
        let e = trigger_from_args(&json!({"kind": "every", "everyMinutes": 0}), 0).unwrap_err();
        assert!(e.contains("watchdog"), "要说明「更细的归 watchdog」：{e}");
    }

    /// 空串的 `startAt` / `endAt` 都当「没传」（不是「解析一个空时间」）。
    #[test]
    fn 空串时间当没传() {
        assert_eq!(opt_time(&json!({"startAt": ""}), "startAt").unwrap(), None);
        assert_eq!(
            opt_time(&json!({"startAt": "  "}), "startAt").unwrap(),
            None
        );
        assert_eq!(opt_time(&json!({}), "startAt").unwrap(), None);
        assert!(opt_time(&json!({"startAt": "明天"}), "startAt").is_err());
    }
}
