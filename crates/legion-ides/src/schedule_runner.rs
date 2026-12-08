//! 闹钟的**调度器** —— 到点叫醒 agent 本体。
//!
//! # 它在整条链上的位置
//!
//! ```text
//! 这一层（每 5 秒一拍）          传呼中心（现成的）              宿主
//! ─────────────────            ──────────────────            ────────
//! 算这一拍该响哪些点            落一封 [闹钟] 信                泵投递 → submit
//!   ↓                             ↓                            ↓
//! claim_fire（原子认领）         expects_reply=false          System → turn 起来
//! ```
//!
//! ⭐ **「agent 忙怎么办」不是这一层的问题** —— 信落库就算送出去了，
//! 泵那边本来就是「忙则压住、空闲再投、上限 20 封打一包」。
//! 这一层只管一件事：**这个点该不该响，并且只响一次**。
//!
//! # 三条判据（改之前先读）
//!
//! ## ① 不补偿：靠**截断区间**，不靠 misfire 表
//!
//! `prev` 是进程内存态。启动时取 `now` ⇒ 关机期间的点全部落在 `(prev, now]` 之外，
//! **天然不会补跑**。再加一条 `now - MAX_GAP` 的截断，罩住「进程没死但系统睡了
//! 十小时」那种（那时 `prev` 还是十小时前）。
//!
//! ⇒ 不需要 `misfire` 表、不需要 `catch-up` 队列、不需要 grace 判定。
//! 那些都是系统 cron 才需要的东西（`0 3 * * *` 的那种精度要求）。
//!
//! ## ② 去重靠 `claim_fire` 的原子 UPDATE，不靠内存
//!
//! 内存里判「这个点处理过了」在**一次重启后**就失效了，而重启是常态。
//! core 那条条件是 `last_fired_key IS NULL OR last_fired_key < ?`，
//! 受影响行数为 0 = 有人抢在前面。
//!
//! ## ③ 这一层**不判**「值不值得叫醒它」
//!
//! 判断的依据全在库里（`enabled` / 窗口 / trigger）。这里照做，不另加过滤 ——
//! 多一处判断就是又多一份真相，而两份真相迟早分叉。
//!
//! # ⚠️ 线程死了会怎样
//!
//! 跟传呼泵同一条判据：**不 break**（一轮失败只是下一轮再看）。线程真死掉的话
//! 之后所有闹钟都不响，而界面上完全看不出异常 —— 那是最坏的那类失败。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use legion_core::db::Db;
use legion_core::domain::schedule::{fmt_epoch_local, now_secs, Alarm};
use legion_core::schedule::{self, FireClaim};
use legion_mail::address::{Address, Channel};
use legion_mail::outbound::OutboundPolicy;
use legion_mail::post::{post, BodyStorage, Direction, NewMessage, NewRecipient, PostOrigin};

/// 身份串 → 投递地址。
///
/// ⚠️ **故意复用 `todo_notify::address_of`**，不复制一份：这是「身份编码 ↔ 地址」
/// 的唯一映射，两处各写一份 ⇒ 一边改了另一边不知道，症状是「有的信投得到、
/// 有的投不到」，而两边都不报错。
use crate::todo_notify::address_of;

/// 一拍多长。
///
/// ## 为什么是 5 秒（传呼泵是 2 秒）
///
/// 闹钟的语义粒度是**分钟**（`MIN_EVERY_SECS = 60`，`Daily` / `Weekly` 都是整分）。
/// 5 秒意味着最坏延迟 5 秒，对「叫我 9 点起来」完全够。
/// 比这更密的拍只是在做无用的整数比较。
pub const TICK_SECS: u64 = 5;

/// 一次拍里最多往回看多远（秒）。
///
/// ## 它管的是哪一种情况
///
/// | 情况 | `now - prev` | 行为 |
/// |---|---|---|
/// | 正常 | ≈ 5 秒 | 照常推进，一个点都不丢 |
/// | 进程被调度卡了一下 | 几秒~几十秒 | 仍在窗口内 ⇒ 补上，不丢 |
/// | 系统睡眠 / 进程挂起 | 分钟~小时 | **截断** ⇒ 只响"醒来该响的那次" |
///
/// 取 120 秒的理由：**比它短的卡顿不该丢点**（用户看不见的延迟），
/// **比它长的就该认定"那段时间 legion 没在跑"**（跟关机同一个语义）。
pub const MAX_GAP_SECS: i64 = 120;

/// 本拍的起点 —— **「不补偿」就落在这一行**。
///
/// 抽成纯函数是为了能测：`clamp_from(now - 10 小时, now)` 必须等于 `now - 120`，
/// 否则「睡一夜醒来补跑 60 次」这种事会静悄悄发生。
pub fn clamp_from(prev: i64, now: i64) -> i64 {
    prev.max(now.saturating_sub(MAX_GAP_SECS))
}

/// 一拍的结果（测试和日志都读它）。
#[derive(Debug, Default, Clone)]
pub struct TickReport {
    /// 真响了的（已投信）
    pub fired: Vec<Fired>,
    /// 抢不到（上一拍 / 另一个调度器已经处理过）
    pub already: usize,
    /// 认领时闹钟已经被删了
    pub gone: usize,
    /// 读库时解析失败的行
    pub bad_rows: usize,
    /// 信没落库（业务照旧推进：那个点算处理过了，别无限重试它）
    pub send_failed: usize,
    /// 发信失败的原因。
    ///
    /// ⚠️ **不只是给日志的**：只数次数的话，测试里只能看到「0 封信」，
    /// 而看不出是「闸拦了」还是「表没建」还是「地址算错了」——
    /// 那三种的修法完全不同。
    pub send_errors: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Fired {
    pub alarm_id: String,
    pub agent_id: String,
    /// 这个 occurrence 的时刻（epoch 秒）
    pub at: i64,
}

/// **跑一拍。** `from` 不含、`to` 含（跟 `occurrences` 同一个区间语义）。
///
/// `pub` 是给测试用的 —— 生产路径由 [`start_schedule_runner`] 调，
/// 那里的 `from` 由 [`clamp_from`] 算出来。
pub fn run_tick(db: &Db, from: i64, to: i64) -> Result<TickReport, String> {
    run_tick_with_roster(db, from, to, crate::mail_tool::default_local_roster())
}

/// 同上，但**出站闸的在册名单由调用方给**。
///
/// ## ⚠️ 为什么这是一个 `pub` 的口子，而不是「测试专用后门」
///
/// 出站闸（`OutboundPolicy::safe_default().with_local_roster(..)`）读的是
/// **这台机器上真有的 agent**（`~/.legion/profiles`）。测试里的 agent 是临时目录
/// 造的 ⇒ 不在册 ⇒ 信被拦。
///
/// 第一版的做法是在测试里 `set_var("LEGION_HOME", ..)` —— 被
/// `lint_test_env` 那道闸门当场拦下（它是对的：`LEGION_HOME` 生产代码真读，
/// 而 `std::env` 是**进程级**的，同 binary 里并行跑的别的测试会跟着漂）。
///
/// ⇒ 改成正路：**把名单变成一个显式依赖**。生产调用方用
/// [`run_tick`]（名单来自真实 profile 目录），测试给一份自己造的。
/// 这比「加一个 `#[cfg(test)]` 分支」诚实 —— 后者会让「测试走的路」和
/// 「生产走的路」不是同一条，而这条链最贵的 bug 恰恰是两边不一样。
pub fn run_tick_with_roster(
    db: &Db,
    from: i64,
    to: i64,
    roster: legion_mail::outbound::LocalRoster,
) -> Result<TickReport, String> {
    let mut report = TickReport::default();

    // ⚠️ `enabled_alarms` 的窗口过滤放在 SQL 里（拆列白拿的好处）。
    //    但它**不筛** `window_start`（未来的闹钟要能被看见"还没开始"），
    //    那一段由 `occurrences` 的夹紧处理。
    let list = schedule::enabled_alarms(db, to).map_err(|e| e.to_string())?;
    report.bad_rows = list.skipped.len();
    for s in &list.skipped {
        // ⚠️ 坏行不能吞掉：那条闹钟永远不会响，而用户以为它在。
        tracing::warn!(id = %s.id, err = %s.error, "闹钟那一行读不出来（它不会响）");
    }

    for alarm in &list.alarms {
        let occ = alarm.occurrences(from, to);
        for at in occ.points {
            match schedule::claim_fire(db, &alarm.id, at) {
                Ok(FireClaim::Claimed) => {
                    // ⭐ 认领成功 ⇒ **这个点归我了**，信发不出去也不该再试
                    //    （重试同一封信会把「早该到的那次」再叫一遍，那比漏一次更糟）。
                    match send_alert(db, alarm, at, &roster) {
                        Ok(()) => {}
                        Err(e) => {
                            report.send_failed += 1;
                            report.send_errors.push(e.clone());
                            tracing::warn!(
                                alarm = %alarm.id,
                                at = at,
                                err = %e,
                                "闹钟信没落库（这个点算处理过了，不会重试）"
                            );
                        }
                    }
                    // once 响完自动关（只为界面卫生，不承担正确性）
                    if let Err(e) = schedule::disable_if_finished_once(db, &alarm.id) {
                        tracing::warn!(alarm = %alarm.id, err = %e, "一次性闹钟响完自动关失败");
                    }
                    report.fired.push(Fired {
                        alarm_id: alarm.id.clone(),
                        agent_id: alarm.agent_id.clone(),
                        at,
                    });
                }
                Ok(FireClaim::AlreadyFired) => report.already += 1,
                Ok(FireClaim::Gone) => report.gone += 1,
                // 认领本身失败（库挂了）⇒ 这个点不响，但**别让整拍死掉**
                Err(e) => {
                    tracing::warn!(alarm = %alarm.id, err = %e, "认领触发失败（这一拍跳过它）");
                }
            }
        }
    }

    Ok(report)
}

/// 信的形状 —— **跟 todo 那封同一个骨架**，只是语义换成「时间到了」。
///
/// | 项 | 值 | 为什么 |
/// |---|---|---|
/// | subject | `[闹钟] 每天 09:00 · 晨间巡检` | 一眼看出是哪个闹钟、多久一次 |
/// | `expects_reply` | **硬编码 `false`** | 每响一次就欠一封回信 ⇒ 回声会炸。闹钟比 todo 频率高得多 |
/// | `origin` | `Fresh` | 链根（不是谁在回谁） |
/// | body | 到点时刻 + **prompt 原文** | prompt 就是全部信息，摘要等于把指令弄丢一半 |
fn send_alert(
    db: &Db,
    alarm: &Alarm,
    at: i64,
    roster: &legion_mail::outbound::LocalRoster,
) -> Result<(), String> {
    let to = address_of_agent_id(&alarm.agent_id)
        .ok_or_else(|| format!("`{}` 换算不出地址（库里那列形态不对）", alarm.agent_id))?;

    // ⚠️ 发件人 = **建者**（「你设的闹钟」），算不出来就退到用户。
    //    不退到「跳过」的理由：建者可能早就被删了，而闹钟比他活得久是常态 ——
    //    那种时候闹钟不该哑掉。
    let from = address_of(&alarm.created_by)
        .or_else(|| address_of(legion_core::domain::todo::ASSIGNEE_USER))
        .expect("`user@legion.local` 是保留地址，一定能 parse");

    // 出站闸：跟 `send_msg` / `todo_notify` 同一把（域内在册校验）。
    // ⚠️ 到点了才被人删掉的那个 agent ⇒ 这里会拦下来并留痕，不会每分钟重试到天荒地老。
    let pol = OutboundPolicy::safe_default().with_local_roster(std::sync::Arc::clone(roster));
    pol.check(&to).map_err(|e| e.to_string())?;

    let subject = render_subject(alarm);
    let body = render_body(alarm, at);

    let mut msg =
        NewMessage::internal_in(Channel::Local(Channel::LEGION.to_string()), from, subject);
    msg.direction = Direction::Out;
    msg.body_text = Some(body);
    msg.body_storage = BodyStorage::Inline;
    // ⭐ **必须 false** —— 理由见 [`send_alert`] 的表格。
    msg.expects_reply = false;
    msg.origin = PostOrigin::Fresh;
    msg.recipients = vec![NewRecipient::to(to)];

    post(db, msg).map(|_| ()).map_err(|e| e.to_string())
}

/// subject 里放得下多少字（跟 `todo_notify::SUBJECT_MAX_CHARS` 同一个数）。
///
/// ⚠️ 是**字符**不是字节 —— 中文按字节截会截在一个字的中间。
const SUBJECT_MAX_CHARS: usize = 40;

/// ⭐ **泳道 id → 投递地址。**
///
/// ## ⚠️ 为什么不能直接用 [`address_of`]
///
/// 库里有两套**不同的**身份编码，混用不会报错、只会静默投不出去：
///
/// | 列 | 存什么 | 例子 |
/// |---|---|---|
/// | `schedule_alarm.agent_id` | **裸 id**（泳道） | `"t2"` |
/// | `schedule_alarm.created_by` | **身份编码** | `"user"` / `"agent:t2"` |
///
/// `address_of` 吃的是后者（它按 `agent:` 前缀剥）。把裸 id 喂给它 ⇒
/// `assignee_agent_name("t2")` 返回 `None` ⇒ 地址算不出来 ⇒ 闹钟到点不响，
/// 而工具那边一切正常。
///
/// 这条是**测试真抓到的**（第一版就写成了 `address_of(&alarm.agent_id)`）。
fn address_of_agent_id(agent_id: &str) -> Option<Address> {
    let id = agent_id.trim();
    if id.is_empty() {
        return None;
    }
    Address::parse(&format!("{id}@{}", Channel::LEGION_DOMAIN)).ok()
}

/// `[闹钟] 每天 09:00 · 晨间巡检`
pub fn render_subject(alarm: &Alarm) -> String {
    let head = format!("[闹钟] {} · {}", alarm.trigger.describe_zh(), alarm.name);
    let n = head.chars().count();
    if n <= SUBJECT_MAX_CHARS {
        return head;
    }
    let cut: String = head
        .chars()
        .take(SUBJECT_MAX_CHARS.saturating_sub(1))
        .collect();
    format!("{cut}…")
}

/// 正文。
///
/// ⭐ 最后那句「这不是用户在说话」不是客套：agent 收到一封信，它的默认假设是
/// **有人给它写信**。不说清，它会去「回这句」或者以为用户在催它 ——
/// 而 `expects_reply=false` 只表达「不欠回」，不表达「这不是人」。
pub fn render_body(alarm: &Alarm, at: i64) -> String {
    format!(
        "你被闹钟「{name}」唤醒（{desc}）。\n\
         到点时刻：{when}（本地时间）\n\
         \n\
         —— 要做的事 ——\n\
         {prompt}\n\
         \n\
         这封信由**时间**触发，不是用户在说话；它不欠回信。\n\
         闹钟 id：{id}",
        name = alarm.name,
        desc = alarm.trigger.describe_zh(),
        when = fmt_epoch_local(at),
        prompt = alarm.prompt,
        id = alarm.id,
    )
}

// ─────────────────────── 线程 ───────────────────────

/// 起一个后台线程，每 [`TICK_SECS`] 跑一拍。
///
/// ## ⚠️ 调用方必须**持有**返回值
///
/// [`RunnerHandle`] 的 `Drop` 只立旗子、不 join。所以
/// `start_schedule_runner(db);` 这样丢掉返回值 = 线程在下一个 tick 自己退，
/// 而**表面上什么都正常**：工具都在、库里有闹钟、就是永远不响。
pub fn start_schedule_runner(db: Arc<Db>) -> RunnerHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);

    // ⚠️ **启动时取 `now`** —— 关机期间的点全部落在 `(prev, now]` 之外。
    //    「不补偿」就是这一行 + `clamp_from`，没有别的地方在实现它。
    let mut prev = now_secs();

    let join = std::thread::Builder::new()
        .name("legion-schedule-runner".to_string())
        .spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                sleep_unless_stopped(&flag, Duration::from_secs(TICK_SECS));
                if flag.load(Ordering::Relaxed) {
                    break;
                }
                let now = now_secs();
                let from = clamp_from(prev, now);
                // ⚠️ 生产路径用 `run_tick`（名单来自真实 profile 目录）——
                //    测试那条 `tick` 只活在 `#[cfg(test)]` 里。
                match run_tick(&db, from, now) {
                    Ok(r) => {
                        // ⚠️ 只在真有事时说 —— 每 5 秒一条「什么都没发生」会把日志淹掉，
                        //    而淹掉的日志等于没日志。
                        if !r.fired.is_empty() || r.bad_rows > 0 || r.send_failed > 0 {
                            tracing::info!(
                                fired = r.fired.len(),
                                already = r.already,
                                gone = r.gone,
                                bad_rows = r.bad_rows,
                                send_failed = r.send_failed,
                                "闹钟这一拍"
                            );
                        }
                    }
                    // ⚠️ **不 break** —— 线程死掉之后所有闹钟都不响，
                    //    而界面上完全看不出异常。
                    Err(e) => tracing::warn!(err = %e, "闹钟这一拍整体失败（下一拍再看）"),
                }
                prev = now;
            }
        })
        .expect("起不了 legion-schedule-runner 线程");

    RunnerHandle {
        stop,
        join: Some(join),
    }
}

/// 醒着等一小段 —— 被 `stop()` 叫醒时立刻返回（不是等满 `d`）。
fn sleep_unless_stopped(flag: &AtomicBool, d: Duration) {
    let step = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    while waited < d {
        if flag.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(step);
        waited += step;
    }
}

/// 调度线程的句柄。
///
/// ⚠️ `Drop` **不 join** —— 跟 [`crate::mail_pump::PumpHandle`] 同一条账：
/// 显式 `stop()` 才停。隐式停会让「忘记 stop」和「以为已经停了」长得一样。
pub struct RunnerHandle {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl RunnerHandle {
    /// 停。**幂等**（停两次不 panic，也不报错）。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for RunnerHandle {
    fn drop(&mut self) {
        // 只立旗子，不 join（理由见类型文档）
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::schedule::{TimeOfDay, Trigger, Window};
    use legion_core::schedule::AlarmInput;
    use std::sync::Arc;

    /// 测试用的在册名单 —— **不碰真实 profile 目录，也不改环境变量**。
    ///
    /// ⚠️ 第一版干过两件错事，都记在这儿：
    ///
    /// | 错法 | 为什么错 |
    /// |---|---|
    /// | `create_dir_all(roots.profiles().join("t2"))` | 往**用户真实的** `~/.legion/profiles` 里写东西（跑一次测试脏一次） |
    /// | `set_var("LEGION_HOME", ..)` | 进程级污染，同 binary 里并行跑的用例会跟着漂（#1015 的现场），`lint_test_env` 当场拦下 |
    ///
    /// ⇒ 正路：名单是 [`run_tick_with_roster`] 的显式参数。
    fn roster() -> legion_mail::outbound::LocalRoster {
        std::sync::Arc::new(|| Ok(["t2"].into_iter().map(String::from).collect()))
    }

    /// 跑一拍（带测试名单）。测试里**只用这一个入口**，别再调 `run_tick`。
    fn tick(db: &Db, from: i64, to: i64) -> Result<TickReport, String> {
        run_tick_with_roster(db, from, to, roster())
    }

    fn fresh() -> Arc<Db> {
        // ⭐ 造一个「在册的 t2」—— 生产路径（`run_tick`）的出站闸要查它在不在册。
        //
        // ⚠️ 这**不会脏用户的 `~/.legion`**：测试进程的数据根已经被
        //    `paths::should_isolate_test_home` 自动隔离到临时目录了
        //    （跑测试时那行 `🧪 测试进程：数据根已隔离到 …` 就是它）。
        //    ⚠️ 别改成 `set_var("LEGION_HOME", ..)` —— 那是进程级污染，
        //    同 binary 并行跑的用例会跟着漂（#1015），`lint_test_env` 会拦。
        if let Ok(roots) = legion_core::paths::Roots::try_detect() {
            let _ = std::fs::create_dir_all(roots.profiles().join("t2"));
        }

        let db = Db::open_in_memory().unwrap();
        schedule::migrate(&db).unwrap();
        legion_mail::schema::migrate(&db).unwrap();
        Arc::new(db)
    }

    fn at(h: u8, m: u8) -> TimeOfDay {
        TimeOfDay::new(h, m).unwrap()
    }

    fn make(db: &Db, agent_id: &str, trigger: Trigger, start_at: i64) -> Alarm {
        schedule::create(
            db,
            AlarmInput {
                agent_id: agent_id.into(),
                created_by: "user".into(),
                name: "巡检".into(),
                prompt: "看一眼评论区".into(),
                trigger,
                window_start: Some(start_at),
                window_end: None,
                enabled: true,
            },
        )
        .unwrap()
    }

    fn mail_count(db: &Db) -> i64 {
        db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
            .unwrap()
    }

    /// ⭐⭐ **同一个点只响一次** —— 拍两次，信只有一封。
    ///
    /// 这条打的是最贵的那个 bug：投两次不是多一封通知，是
    /// **agent 被叫醒两次、干两遍同样的活**。
    #[test]
    fn 同一个点只响一次() {
        let db = fresh();
        let now = now_secs();
        let start = now - 3600;
        let _a = make(
            &db,
            "t2",
            Trigger::Every {
                every_secs: 3600,
                anchor: start,
            },
            start,
        );

        // 第一拍：从 start 到 start+1（把 anchor 那个点包含进去）
        let r1 = tick(&db, start - 1, start + 1).unwrap();
        assert_eq!(
            r1.fired.len(),
            1,
            "第一拍该响一次：{r1:?}（发信失败原因：{:?}）",
            r1.send_errors
        );
        assert_eq!(mail_count(&db), 1, "发信失败：{:?}", r1.send_errors);

        // 第二拍：同一个区间再来一次 ⇒ 已经响过
        let r2 = tick(&db, start - 1, start + 1).unwrap();
        assert_eq!(r2.fired.len(), 0, "同一个点不该再响：{r2:?}");
        assert_eq!(r2.already, 1);
        assert_eq!(mail_count(&db), 1, "信也不该多一封");
    }

    /// ⭐⭐ **「不补偿」= 区间被截断**，不是一张 misfire 表。
    ///
    /// 这条测的是纯函数：睡了一夜之后，往回看只允许看 [`MAX_GAP_SECS`]。
    #[test]
    fn 睡一夜醒来只回看两分钟() {
        let now = 1_800_000_000;
        assert_eq!(clamp_from(now - 10 * 3600, now), now - 120);
        assert_eq!(clamp_from(now - 1000, now), now - 120);
        // 正常推进（5 秒一拍）时**不截断** —— 一个点都不能丢
        assert_eq!(clamp_from(now - 5, now), now - 5);
        // 卡了 60 秒：仍在窗口内，补上（用户看不见的延迟）
        assert_eq!(clamp_from(now - 60, now), now - 60);
    }

    /// 区间截断之后，错过的那三次**真的不会补跑**。
    #[test]
    fn 关机期间的点不补跑() {
        let db = fresh();
        let now = now_secs();
        // ⚠️ 错开 37 秒：不错开的话 anchor + 3*3600 正好等于 `now`，
        //    那「现在这一刻」真有一个点 —— 测试会红，但**代码是对的**
        //    （对齐的点本来就该响，见「同一个点只响一次」）。
        let start = now - 3 * 3600 + 37;
        // 每 3600 秒 ⇒ 从 start 起一共 3 个点，最后一个在 now - 3563
        let _a = make(
            &db,
            "t2",
            Trigger::Every {
                every_secs: 3600,
                anchor: start,
            },
            start,
        );

        // 模拟「睡了一夜」：from 被截到 now-120
        let from = clamp_from(start, now);
        let r = tick(&db, from, now).unwrap();
        assert_eq!(r.fired.len(), 0, "最近两分钟里没有点 ⇒ 一个都不该响：{r:?}");
        assert_eq!(mail_count(&db), 0);
    }

    /// 禁用的不响 —— 而且**连认领都不该发生**（`enabled_alarms` 已经在 SQL 里筛了）。
    #[test]
    fn 禁用的不响() {
        let db = fresh();
        let now = now_secs();
        let start = now - 3600;
        let a = make(
            &db,
            "t2",
            Trigger::Every {
                every_secs: 3600,
                anchor: start,
            },
            start,
        );
        schedule::update(
            &db,
            &a.id,
            legion_core::schedule::AlarmPatch {
                enabled: Some(false),
                ..Default::default()
            },
            "user",
        )
        .unwrap();

        let r = tick(&db, start - 1, start + 1).unwrap();
        assert_eq!(r.fired.len(), 0);
        assert_eq!(mail_count(&db), 0);
    }

    /// 窗口结束之后不响（`enabled_alarms` 的 SQL 筛的是 `window_end`）。
    #[test]
    fn 窗口外的不响() {
        let db = fresh();
        let now = now_secs();
        let start = now - 7200;
        let a = make(
            &db,
            "t2",
            Trigger::Every {
                every_secs: 600,
                anchor: start,
            },
            start,
        );
        schedule::update(
            &db,
            &a.id,
            legion_core::schedule::AlarmPatch {
                window: Some(Window {
                    start_at: start,
                    end_at: Some(now - 3600),
                }),
                ..Default::default()
            },
            "user",
        )
        .unwrap();

        let r = tick(&db, now - 601, now).unwrap();
        assert_eq!(r.fired.len(), 0, "窗口早在一小时前就关了：{r:?}");
    }

    /// once 响完自动 `enabled=false`（只为界面卫生）—— 而且**只关一次**。
    #[test]
    fn 一次性闹钟响完自动关() {
        let db = fresh();
        let now = now_secs();
        let when = now - 60;
        let a = make(&db, "t2", Trigger::Once { at: when }, when);

        let r = tick(&db, when - 1, when + 1).unwrap();
        assert_eq!(r.fired.len(), 1);

        let after = schedule::get(&db, &a.id).unwrap().unwrap();
        assert!(!after.enabled, "响完的一次性闹钟该自动关掉");
        assert_eq!(after.last_fired_key, Some(when), "记的该是 occurrence 时刻");
    }

    /// 信的形状：subject 带闹钟名和频率，正文带 prompt 原文，**不欠回信**。
    #[test]
    fn 信里带得动全部信息() {
        let db = fresh();
        let now = now_secs();
        let start = now - 3600;
        // 不绑变量：这条测试断言的是「信长什么样」，闹钟本身只是输入。
        make(
            &db,
            "t2",
            Trigger::Every {
                every_secs: 3600,
                anchor: start,
            },
            start,
        );
        tick(&db, start - 1, start + 1).unwrap();

        db.with(|c| {
            let (subject, expects, to): (String, i64, String) = c.query_row(
                "SELECT m.subject, m.expects_reply, r.addr \
                 FROM mail_message m JOIN mail_recipient r ON r.message_id = m.id \
                 LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;

            assert!(
                subject.starts_with("[闹钟]"),
                "subject 要带语义前缀：{subject}"
            );
            assert!(subject.contains("巡检"), "subject 要带闹钟名：{subject}");
            assert_eq!(expects, 0, "⚠️ 闹钟信必须不欠回信，否则回声会炸");
            assert_eq!(to, "t2@legion.local", "投给泳道上的那个人");

            // body 里要有 prompt 原文和那句「这不是用户在说话」
            let body: String = c.query_row(
                "SELECT body_text FROM mail_message WHERE body_text IS NOT NULL LIMIT 1",
                [],
                |r| r.get(0),
            )?;
            assert!(
                body.contains("看一眼评论区"),
                "prompt 原文必须完整带上：{body}"
            );
            assert!(body.contains("不欠回信"), "要说清它不是用户在说话：{body}");
            Ok(())
        })
        .unwrap();
    }

    /// subject 超长要截断（40 **字符**，不是字节）—— 截在字中间会炸。
    #[test]
    fn subject_超长按字符截断() {
        let db = fresh();
        let now = now_secs();
        let mut a = make(
            &db,
            "t2",
            Trigger::Weekly {
                days: vec![
                    legion_core::domain::schedule::Weekday::Mon,
                    legion_core::domain::schedule::Weekday::Tue,
                    legion_core::domain::schedule::Weekday::Wed,
                    legion_core::domain::schedule::Weekday::Thu,
                    legion_core::domain::schedule::Weekday::Fri,
                ],
                at: at(23, 59),
            },
            now,
        );
        a.name = "一个非常非常长的闹钟名字用来把标题撑爆它应该被截断而不是整条丢掉".to_string();

        let s = render_subject(&a);
        assert!(
            s.chars().count() <= SUBJECT_MAX_CHARS,
            "截完还得超长：{} 字",
            s.chars().count()
        );
        assert!(
            s.ends_with('…'),
            "截断要有省略号，别让人以为名字就这么长：{s}"
        );
        // 关键：切点落在合法字符边界上（能构造出 String 本身就说明没切坏）
        assert!(s.starts_with("[闹钟] 每周一、二、三、四、五 23:59"));
    }

    /// 线程能起、能停，而且 `stop()` 之后不再跑了。
    ///
    /// ⚠️ 这条**不验**「到点真发信」—— 那要等真时间走过去，会把测试拖成 flaky。
    /// 发信那条路由上面几个 `run_tick` 的测试钉住。
    #[test]
    fn 线程能起能停() {
        let db = fresh();
        let mut h = start_schedule_runner(db);
        h.stop();
        h.stop(); // 幂等：停两次不该 panic
    }

    /// ⭐⭐ **线程真的会自己拍** —— 不是「起得来」，是「起得来而且在跑」。
    ///
    /// ## 为什么光有「起停」不够
    ///
    /// 线程体里第一件事是 `sleep_unless_stopped(..)`，然后才是 `run_tick`。
    /// 如果循环写成「睡完就退」（或者 `prev` 初值算错、或者 `run_tick` 被
    /// 一个 `break` 包住），**「起停」那条照样全绿** —— 因为它只验了
    /// 「没 panic」。
    ///
    /// ## ⚠️ 这条为什么不会 flaky
    ///
    /// 它**不断言时间**（不验「5 秒内一定响」那种），而是：
    /// 造一个「上一拍就该响」的点，等**最多 30 秒**看有没有信落地。
    /// `TICK_SECS = 5` ⇒ 正常几百毫秒内就成立，30 秒是给 CI 慢机的余量。
    /// 等不到就是真的没在跑（不是抖动）。
    #[test]
    fn 线程会自己把到点的闹钟发出去() {
        let db = fresh();
        // ⚠️ anchor 设在**两秒后**，`every_secs` 取最小值 60 ⇒
        //    最近的那个点就在 `now + 2`，起线程后第一拍（5 秒内）必撞上。
        //
        //    `Daily` 不行：它锚在「今天 09:00」，现在要是 08:00 就得等一小时
        //    （那是最典型的假绿/假红 —— 只在上午跑得过）。
        //    anchor 设在**过去**也不行：`clamp_from` 会把起点截到 `now - 120`，
        //    而刚起的线程 `prev ≈ now` ⇒ 过去那个点落在区间外，要等一整圈。
        let now = now_secs();
        make(
            &db,
            "t2",
            Trigger::Every {
                every_secs: 60,
                anchor: now + 2,
            },
            now - 1,
        );

        let mut h = start_schedule_runner(Arc::clone(&db));

        // 等信落地（最多 30 秒；正常几百毫秒）
        let mut waited_ms = 0;
        while mail_count(&db) == 0 && waited_ms < 30_000 {
            std::thread::sleep(Duration::from_millis(50));
            waited_ms += 50;
        }
        let n = mail_count(&db);
        h.stop();

        assert!(
            n > 0,
            "线程起了 30 秒，一封闹钟信都没落 —— 它在睡、但没在拍。\n\
             （`TICK_SECS={TICK_SECS}`；这不是抖动，往上查线程体里 `run_tick` 有没有被执行到）"
        );
    }
}
