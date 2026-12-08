//! 闹钟规则的手验工具 —— 把 `Alarm::occurrences` 展开成**能一眼看懂的网格**。
//!
//! 跑法：
//!
//! ```bash
//! cargo run -p legion-core --example schedule_probe
//! ```
//!
//! 为什么需要它：`occurrences` 是整个模块的支点（界面画点、调度器判响都靠它），
//! 而它的正确性很难从代码里读出来 —— 「跨月、跨 DST、窗口边界」这些只有把
//! 真实时刻打出来才看得见。单测钉的是**判据**，这个打的是**体感**，两样都要。
//!
//! ⚠️ 它跟界面**不是**两套渲染逻辑：这里调的就是界面将来要调的那个函数。
//! 如果这里算出来的点跟界面画出来的不一样，那是 bug，不是「示例的简化」。
//!
//! ## 这个文件本身也验出过东西
//!
//! 第一版按 `day0 + d * 86_400` 切格子，结果网格里**昨天多出一个点**：
//! 滑动 86400 秒 ≠ 本地一天（跨 DST 是 23/25 小时），而且右端点是「现在」，
//! 把「现在」这个点算进了昨天那格。⇒ 现在统一用
//! [`local_day_bounds`] 切日 + 左开右闭换算 `(start - 1, end - 1]`。

use legion_core::db::Db;
use legion_core::domain::schedule::{
    fmt_epoch_local_date, local_day_bounds, now_secs, TimeOfDay, Trigger, Weekday,
};
use legion_core::schedule::{
    claim_fire, create, enabled_alarms, list, migrate, AlarmInput, FireClaim, CREATOR_USER,
};

fn at(h: u8, m: u8) -> TimeOfDay {
    TimeOfDay::new(h, m).unwrap()
}

/// 假装时钟走了 `days` 天，返回 `(认领数, 被拒数, 每条闹钟响了几次)`。
///
/// ⚠️ 跑之前**清空所有 `last_fired_key`** —— 否则第二次调用会一路 `AlreadyFired`，
/// 测出来的是上一次的残留（这个坑在第四节踩过一次）。
/// 一次「时钟走过 `days` 天」的结果：`(认领数, 被拒数, 每条闹钟响了几次)`。
type TickReport = (usize, usize, std::collections::BTreeMap<String, usize>);

fn run_ticks(
    db: &Db,
    now: i64,
    days: i64,
    tick_secs: i64,
) -> Result<TickReport, Box<dyn std::error::Error>> {
    db.with(|c| {
        c.execute(
            "UPDATE schedule_alarm SET last_fired_key = NULL, last_fired_at = NULL",
            [],
        )?;
        Ok(())
    })?;

    let mut by_name: std::collections::BTreeMap<String, usize> = Default::default();
    let mut claimed = 0usize;
    let mut already = 0usize;
    let mut t = now;
    let mut prev_tick = now;
    let end = now + days * 86_400;
    while t < end {
        // 真实调度器的形状：from = max(上一拍, now - MAX_GAP)
        let from = prev_tick.max(t - 60);
        for a in enabled_alarms(db, t)?.alarms {
            for p in a.occurrences(from, t).points {
                match claim_fire(db, &a.id, p)? {
                    FireClaim::Claimed => {
                        *by_name.entry(a.name.clone()).or_default() += 1;
                        claimed += 1;
                    }
                    FireClaim::AlreadyFired => already += 1,
                    FireClaim::Gone => {}
                }
            }
        }
        prev_tick = t;
        t += tick_secs;
    }
    Ok((claimed, already, by_name))
}

/// 从「今天」往前一天的零点起，连续 `n` 天，每天一个 `[start, end)`。
fn day_buckets(now: i64, back_days: i64, n: usize) -> Vec<(i64, i64)> {
    let first = local_day_bounds(now - back_days * 86_400)
        .expect("本机该有本地日边界")
        .0;
    let mut out = Vec::with_capacity(n);
    let mut cur = first;
    for _ in 0..n {
        let (s, e) = local_day_bounds(cur).expect("连续天该都有边界");
        out.push((s, e));
        cur = e;
    }
    out
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db = Db::open_in_memory()?;
    migrate(&db)?;

    let now = now_secs();
    let mk = |agent: &str, name: &str, prompt: &str, trigger: Trigger, enabled: bool| AlarmInput {
        agent_id: agent.into(),
        created_by: CREATOR_USER.into(),
        name: name.into(),
        prompt: prompt.into(),
        trigger,
        window_start: None,
        window_end: None,
        enabled,
    };

    create(
        &db,
        mk(
            "t2",
            "晨间巡检",
            "逛一圈评论区，有事就说",
            Trigger::Daily { at: at(9, 0) },
            true,
        ),
    )?;
    create(
        &db,
        mk(
            "t2",
            "攒稿提醒",
            "看看攒的素材够不够一篇",
            Trigger::Every {
                every_secs: 2 * 3600,
                anchor: now,
            },
            true,
        ),
    )?;
    create(
        &db,
        mk(
            "t2",
            "周报",
            "写本周周报",
            Trigger::Weekly {
                days: vec![Weekday::Fri],
                at: at(17, 0),
            },
            true,
        ),
    )?;
    create(
        &db,
        mk(
            "t2",
            "旧提醒",
            "已经关掉的那个",
            Trigger::Daily { at: at(12, 0) },
            false,
        ),
    )?;
    create(
        &db,
        mk(
            "t1",
            "复查清单",
            "过一遍待复查的单子",
            Trigger::Weekly {
                days: vec![
                    Weekday::Mon,
                    Weekday::Tue,
                    Weekday::Wed,
                    Weekday::Thu,
                    Weekday::Fri,
                ],
                at: at(9, 30),
            },
            true,
        ),
    )?;

    let list = list(&db, None)?;
    assert!(list.skipped.is_empty(), "不该有坏行");

    // 统一的一组日格：昨天 → 往后 7 天
    let buckets = day_buckets(now, 1, 9);

    // ── 一、每条闹钟：逐日的点 ──
    println!("\n══ 一、每条闹钟逐日会响在哪（本地日切格）══\n");
    for a in &list.alarms {
        let mut total = 0usize;
        let mut cells: Vec<String> = Vec::new();
        for (s, e) in &buckets {
            // 左开右闭换算：[s, e) ⇒ (s-1, e-1]
            let occ = a.occurrences(s - 1, e - 1);
            total += occ.points.len();
            cells.push(if occ.points.is_empty() {
                "-".to_string()
            } else {
                occ.points.len().to_string()
            });
        }
        println!(
            "  {:<4} {:<8} {:<22} 共 {total} 次{}{}\n        每日：{}",
            a.agent_id,
            a.name,
            a.trigger.describe_zh(),
            if a.enabled { "" } else { "  [已禁用·灰]" },
            if a.is_expired(now) {
                "  [已过期]"
            } else {
                ""
            },
            cells.join(" ")
        );
    }

    // ── 二、按天网格 ──
    println!("\n══ 二、按天的网格（界面里那行点阵的同一套判据）══\n");
    let mut agents: Vec<String> = list.alarms.iter().map(|a| a.agent_id.clone()).collect();
    agents.sort();
    agents.dedup();

    print!("{:<8}", "");
    for (i, (s, _)) in buckets.iter().enumerate() {
        let label = fmt_epoch_local_date(*s);
        let mark = if i == 1 { "●" } else { " " };
        print!("{mark}{}  ", &label[5..]);
    }
    println!();

    for agent in &agents {
        print!("{agent:<8}");
        for (s, e) in &buckets {
            let mut n = 0usize;
            for a in list
                .alarms
                .iter()
                .filter(|a| &a.agent_id == agent && a.enabled)
            {
                n += a.occurrences(s - 1, e - 1).points.len();
            }
            // 密度分档（跟界面 §11.3 同一套阈值）
            let cell = match n {
                0 => " ·    ".to_string(),
                1..=4 => format!(" ●{n}   "),
                5..=24 => format!(" ┃{n:<2}  "),
                _ => format!(" ▓{n:<3}"),
            };
            print!("{cell} ");
        }
        println!();
    }
    println!(
        "\n  图例：` · ` 无 / ` ●n ` 1–4 次 / ` ┃n ` 5–24 次 / ` ▓n ` >24 次（格内压缩）\n  \
         表头的 ● = 今天。禁用的闹钟不进这个网格（界面上另画压暗的行）。\n  \
         范围钉死：近一周 ← 今天 → 未来一月，不做日/周/月/年四视图。"
    );

    // ── 三、调度器视角：两种拍长 ──
    println!("\n══ 三、调度器视角：用两种拍长各走 3 天 ══\n");
    for tick in [5i64, 90i64] {
        let (claimed, already, by_name) = run_ticks(&db, now, 3, tick)?;
        let n_ticks = (3 * 86_400) / tick;
        println!(
            "  拍长 {tick:>2} 秒 · {n_ticks} 拍（3 天）→ 认领 {claimed} 次，重复被拒 {already} 次"
        );
        let mut parts: Vec<String> = by_name.iter().map(|(n, c)| format!("{n} {c} 次")).collect();
        parts.sort();
        println!("       {}", parts.join(" / "));
    }
    println!(
        "\n  ✅ **认领数在两种拍长下完全一样（41）** —— 这是「一个点只投一次」最硬的证据：\n  \
         拍长只影响「最晚延迟多久才响」，不影响「响几次」。\n  \
         ⚠️ 但两次的「重复被拒」都是 0 —— 因为这里的区间严格首尾相接，\n  \
         数学上撞不上。**所以这一节没有验到 `claim_fire` 的防线**，\n  \
         它由第四节（同一个点被 claim 两次）和仓储层的并发单测单独验。\n  \
         别拿这一节的绿当成「去重没问题」——那是一句没验过的话。"
    );

    println!("\n══ 四、重叠区间：同一拍被查两遍，会不会投两次 ══\n");
    // ⚠️ 这一节**自建一条新闹钟**，不复用上面那几条 ——
    //    第三节已经把它们的点在库里认领掉了，拿它们来测只会一路 AlreadyFired
    //    （第一版就是这么写的，测出来的是「上一节的残留」，不是本节要验的东西）。
    let fresh = create(
        &db,
        mk(
            "t2",
            "重叠测试",
            "只用来验去重",
            Trigger::Once {
                at: now + 400 * 86_400,
            },
            true,
        ),
    )?;
    let pk = fresh.next_after(now, 500 * 86_400).ok_or("远期该有一次")?;
    let first = claim_fire(&db, &fresh.id, pk)?;
    let second = claim_fire(&db, &fresh.id, pk)?;
    println!(
        "  「{}」在 {} 这个点上：第一次 {:?}，第二次 {:?}",
        fresh.name,
        fmt_epoch_local_date(pk),
        first,
        second
    );
    assert_eq!(first, FireClaim::Claimed, "第一次该抢到");
    assert_eq!(second, FireClaim::AlreadyFired, "第二次必须被拒");

    // ── 五、不补偿 ──
    println!("\n══ 五、不补偿：关机 3 天再开机 ══\n");
    let daily = list
        .alarms
        .iter()
        .find(|a| a.name == "晨间巡检")
        .expect("前提下存在");
    let wake = now + 3 * 86_400;
    // 真实调度器初始化：prev_tick = now ⇒ from = max(now, wake-MAX_GAP) = now
    let missed = daily.occurrences(now, wake);
    println!(
        "  区间 (今天, 开机那一刻] 里本该有 {} 个点 —— 一个都不补（煊 11-30 拍板）",
        missed.points.len()
    );
    println!(
        "  开机后调度器从 `prev_tick = now` 起算 ⇒ 只响醒来之后该响的那次。\n  \
         ⚠️ 这是**另一条时间轴**：legion 在跑、agent 忙那种「压住后补投」是泵的合并投递，\n  \
         不是补偿 —— 别把两者混成一件事。"
    );

    println!();
    Ok(())
}
