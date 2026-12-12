//! 闹钟的**全链**端到端：调度器 → 落一封 [闹钟] 信 → 真泵 → **agent 真被叫醒**。
//!
//! # 为什么这条测试必须存在（它是整个模块唯一的「不信则不立」）
//!
//! 每一段单独看都是绿的：
//!
//! | 段 | 谁验的 | 漏了会怎样 |
//! |---|---|---|
//! | `occurrences` 算对 | `domain/schedule.rs` 单测 | 算错 |
//! | `claim_fire` 只响一次 | `schedule.rs` 单测 | 重复投递 |
//! | 信长得对 | `schedule_runner.rs` 单测 | subject/body 不对 |
//! | 泵能叫醒人 | `mail_pump_e2e.rs` | 没人被叫醒 |
//!
//! **但「调度器落的那封信，泵认不认」没有任何一条单测能覆盖** ——
//! 它跨三个 crate，中间断在哪一段都不报错：
//!
//! | 断点 | 症状 |
//! |---|---|
//! | `expects_reply` 写成 true | 每次响都欠一封回信 ⇒ 回声 |
//! | 收件人地址算错（裸 id 喂给 `address_of`） | 信落库、泵投不出去、**日志里什么都没有** |
//! | `direction` / `channel` 写错 | 泵的取件 SQL 看不见它 ⇒ 永远 queued |
//! | 出站闸拦了 | 只有一行 warn，看起来像「这次静默了」 |
//!
//! ⇒ 这条测试跑真 host + 真泵 + 真调度器，断言到「模型看到了什么」。
//!
//! # ⚠️ 这条也验了 #1277 里那格「未验」
//!
//! `submit(Input::System)` 到底会不会真起一个 turn —— 原先是**生产路径证据**
//! （泵、后台任务、跑太久三条路径都在用），不是最小复现。
//! 这里是：调度器落信 → 泵 `mark_then_deliver` → `submit(System)` → 模型真被调用。
//! **整条链一次跑通，才叫验过。**

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use legion_core::db::Db;
use legion_core::domain::agent::{AgentIdentity, AgentSpec};
use legion_core::domain::schedule::{TimeOfDay, Trigger};
use legion_core::AgentHost;
use legion_ides::IdesAgentHost;

mod common;

/// 一个只记「模型看到了什么」的模型 —— 跟 `mail_pump_e2e.rs` 同一个手法。
#[derive(Default)]
struct SpyLlm {
    /// 每次 `complete` 收到的全部 user 内容（拼起来找关键字）
    user_said: Mutex<Vec<String>>,
    /// 真跑了几轮（断言「同一封信只投一遍」）
    turns: std::sync::atomic::AtomicUsize,
}

impl SpyLlm {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn everything(&self) -> String {
        self.user_said
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .join("\n---\n")
    }

    fn turns(&self) -> usize {
        self.turns.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait]
impl ides_core::LlmClient for SpyLlm {
    async fn complete(
        &self,
        m: &[ides_core::Message],
        _t: &[ides_core::ToolSpec],
    ) -> anyhow::Result<ides_core::AssistantReply> {
        // ⚠️ `turns()` 能当「同一封信投了几遍」的判据，前提是**这个实例只服务一条路**。
        //    本测试按 `LlmRole` 拆成 chat_spy / refine_spy 两个实例：Chat 只收对话，
        //    Refine 只收 gnm 记忆提炼。若两边共用一个 Arc（#1479 的现场），
        //    提炼每 800ms 插一脚就会让 turns() 凭空 +1，慢容器里必红。
        let said: Vec<String> = m
            .iter()
            .filter(|x| matches!(x.role, ides_core::Role::User))
            .map(|x| x.content.clone())
            .collect();
        self.user_said
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(said);
        self.turns.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(ides_core::AssistantReply::text("收到，我去做。"))
    }
}

/// ⭐ **测试用的在册名单。**
///
/// 闹钟发信走的是跟 `send_msg` / `todo_notify` 同一把出站闸，而那个名单读的是
/// **这台机器上真有的 agent**（`~/.legion/profiles`）。测试里的 agent 是临时目录造的
/// ⇒ 不在册 ⇒ 信被拦（`出站被拒：ade@legion.local 不在册`）。
///
/// ## ⚠️ 第一版做错了，记在这里
///
/// 第一版是 `std::env::set_var("LEGION_HOME", …)` —— 被 `lint_test_env` 当场拦下。
/// **那道闸门是对的**：`LEGION_HOME` 生产代码真读（`paths::Roots::try_detect`），
/// 而 `std::env` 是**进程级**的，同 binary 里并行跑的别的用例会跟着漂
/// （那就是 #1015 的现场：一个测试改 `PATH`，另一个测试找不到 `sh`）。
///
/// ⇒ 改成正路：名单是 `run_tick_with_roster` 的一个显式参数，测试自己造一份。
/// 生产走 `run_tick`（名单来自真实 profile 目录）—— 两条路**除这一个参数外完全相同**。
fn test_roster() -> legion_mail::outbound::LocalRoster {
    std::sync::Arc::new(|| Ok(["ade", "t2", "t1"].into_iter().map(String::from).collect()))
}

/// ⚠️ 每个 agent 一个独立 home：home 里有 `memory.redb`，redb 有文件锁。
fn spec_at(root: &std::path::Path, id: &str) -> AgentSpec {
    let home = root.join(id);
    std::fs::create_dir_all(&home).unwrap();
    AgentSpec::new(
        AgentIdentity {
            id: id.into(),
            home: home.clone(),
            workspace: home.join("workspace"),
        },
        home.join("config.toml"),
        vec![],
        vec![],
        None,
    )
}

/// ⭐⭐ 调度器响一次 → 真泵把信投出去 → **agent 真的被叫醒，且看到的是闹钟**。
#[test]
fn a_fired_alarm_really_wakes_the_agent_through_the_pump() {
    let dir = tempfile::tempdir().unwrap();
    let chat_spy = SpyLlm::new();
    let refine_spy = SpyLlm::new();

    // ── ① 真 host + 一个真 agent ──
    // 按 role 拆两个实例：turns() 才只量「对话路被叫了几遍」，
    // 不被 gnm 记忆提炼（Refine 路）污染 —— 见 #1479。
    let cs = Arc::clone(&chat_spy);
    let rs = Arc::clone(&refine_spy);
    let host = IdesAgentHost::with_llm_factory(move |_spec, role| match role {
        legion_ides::LlmRole::Chat => Ok(cs.clone() as Arc<dyn ides_core::LlmClient>),
        legion_ides::LlmRole::Refine => Ok(rs.clone() as Arc<dyn ides_core::LlmClient>),
    })
    .expect("建 host");

    let sink = common::Recorder::new();
    host.create(&spec_at(dir.path(), "ade"), sink.clone())
        .expect("create ade");

    // ── ② 库里有一条「刚刚该响」的闹钟 ──
    let db = Arc::new(Db::open_in_memory().unwrap());
    legion_core::schedule::migrate(&db).expect("schedule 迁移");
    legion_mail::schema::migrate(&db).expect("mail 迁移");

    let now = legion_core::domain::schedule::now_secs();
    // 每天 09:00 —— 锚到「今天 09:00」上，然后把区间放在那一刻附近，
    // **不依赖现在几点**（否则这条测试只在上午跑得过：那是最典型的假绿）。
    let (today_start, _) = legion_core::domain::schedule::local_day_bounds(now).expect("本地日");
    let nine = today_start + 9 * 3600;

    let created = legion_core::schedule::create(
        &db,
        legion_core::schedule::AlarmInput {
            agent_id: "ade".into(),
            created_by: "agent:t2".into(),
            name: "晨间巡检".into(),
            prompt: "看一眼评论区有没有新反馈。".into(),
            trigger: Trigger::Daily {
                at: TimeOfDay::new(9, 0).unwrap(),
            },
            window_start: Some(today_start),
            window_end: None,
            enabled: true,
        },
    )
    .expect("建闹钟");

    // ── ③ 跑一拍（区间卡在 09:00 前后）──
    let report =
        legion_ides::schedule_runner::run_tick_with_roster(&db, nine - 1, nine + 1, test_roster())
            .expect("一拍");
    assert_eq!(report.fired.len(), 1, "该响一次：{report:?}");
    assert!(
        report.send_errors.is_empty(),
        "落信就失败了：{:?}",
        report.send_errors
    );

    // ── ④ 起真泵（真 HostDeliverer）──
    let mut pump = legion_ides::mail_pump::start_mail_pump_with(
        Arc::clone(&db),
        host.mail_deliverer(),
        legion_mail::pump::PumpConfig::default(),
        Duration::from_millis(30),
    );

    let woken = sink.wait(15);
    pump.stop();
    assert!(
        woken,
        "泵起了 15 秒，agent 一轮都没跑完 —— 闹钟的信没被投出去，或者投出去没人接"
    );

    // ── ⑤ 模型看到的是「被闹钟叫醒」，不是「用户在说话」──
    let seen = chat_spy.everything();
    assert!(
        seen.contains("[闹钟]"),
        "模型没看到 [闹钟] 前缀 —— 它会以为这是用户在催它。看到的是：\n{seen}"
    );
    assert!(
        seen.contains("晨间巡检"),
        "模型没看到闹钟名，它不知道自己被哪个闹钟叫醒的。看到的是：\n{seen}"
    );

    // ── ⑥ 那个点只该响一次（再跑一拍什么都不该发生）──
    let again =
        legion_ides::schedule_runner::run_tick_with_roster(&db, nine + 1, nine + 60, test_roster())
            .expect("第二拍");
    assert_eq!(
        again.fired.len(),
        0,
        "同一个点响了两次 —— agent 会被同一件事叫两遍：{again:?}"
    );

    // ── ⑦ 库里记了「这个 occurrence 处理过了」──
    let after = legion_core::schedule::get(&db, &created.id)
        .expect("读库")
        .expect("这条还在");
    assert_eq!(
        after.last_fired_key,
        Some(nine),
        "last_fired_key 该记那个 occurrence 时刻（不是「现在」）"
    );

    // ── ⑧ 只跑了一轮（泵没把同一封信投两遍）──
    assert_eq!(
        chat_spy.turns(),
        1,
        "对话路被调了 {} 次 —— 同一封闹钟信投了多遍（Refine 路的调用不计入）",
        chat_spy.turns()
    );
}

// ══════════════════════════════════════════════════════════════
// 反向：那封信到底长什么样（落库之后直接查，不经泵）
// ══════════════════════════════════════════════════════════════

/// ⭐ **收件人地址**：泳道里存的是**裸 id**（`"ade"`），不是身份编码（`"agent:ade"`）。
///
/// ## ⚠️ 这条守的是一个真踩过的坑
///
/// 第一版写成 `address_of(&alarm.agent_id)` —— 那个函数吃的是 `"agent:ade"` 这种
/// 身份编码，喂裸 id 进去它返回 `None` ⇒ 地址算不出来 ⇒ **闹钟到点不响**，
/// 而工具那边一切正常（建、改、列表都对）。
#[test]
fn the_letter_goes_to_the_bare_agent_id_on_the_lane() {
    // ⚠️ 这条要真发一封信 ⇒ 出站闸会查 roster。不设就会红在「不在册」，
    //    而那个红看起来像地址算错了（**误导**）。
    let db = Db::open_in_memory().unwrap();
    legion_core::schedule::migrate(&db).unwrap();
    legion_mail::schema::migrate(&db).unwrap();

    let now = legion_core::domain::schedule::now_secs();
    legion_core::schedule::create(
        &db,
        legion_core::schedule::AlarmInput {
            agent_id: "ade".into(),
            created_by: "user".into(),
            name: "巡检".into(),
            prompt: "看一眼".into(),
            trigger: Trigger::Once { at: now - 10 },
            window_start: Some(now - 100),
            window_end: None,
            enabled: true,
        },
    )
    .unwrap();

    let r = legion_ides::schedule_runner::run_tick_with_roster(&db, now - 20, now, test_roster())
        .unwrap();
    assert_eq!(r.fired.len(), 1, "{r:?}");

    let (to, expects, direction): (String, i64, String) = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT r.addr, m.expects_reply, m.direction FROM mail_message m \
                 JOIN mail_recipient r ON r.message_id = m.id LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();

    assert_eq!(to, "ade@legion.local", "投给泳道上的那个人（裸 id + 域）");
    assert_eq!(expects, 0, "⚠️ 闹钟信必须不欠回信，否则每响一次攒一封回声");
    assert_eq!(direction, "out", "出站信 —— 我们是源头，正文要永久留");
}

/// ⚠️ **反面对照**：窗口外的那一拍什么都不发。
///
/// 不设这条，「调度器会发信」和「调度器什么都发」长得一样。
#[test]
fn nothing_is_sent_outside_the_window() {
    let db = Db::open_in_memory().unwrap();
    legion_core::schedule::migrate(&db).unwrap();
    legion_mail::schema::migrate(&db).unwrap();

    let now = legion_core::domain::schedule::now_secs();
    legion_core::schedule::create(
        &db,
        legion_core::schedule::AlarmInput {
            agent_id: "ade".into(),
            created_by: "user".into(),
            name: "巡检".into(),
            prompt: "看一眼".into(),
            trigger: Trigger::Daily {
                at: TimeOfDay::new(9, 0).unwrap(),
            },
            window_start: Some(now - 100),
            // 窗口早就关了
            window_end: Some(now - 50),
            enabled: true,
        },
    )
    .unwrap();

    let r = legion_ides::schedule_runner::run_tick_with_roster(&db, now - 40, now, test_roster())
        .unwrap();
    assert_eq!(r.fired.len(), 0, "窗口已经关了还响：{r:?}");

    let n: i64 = db
        .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM mail_message", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 0, "一封都不该落库");
}

/// ⚠️ 禁用的闹钟不响 —— 而且是**真的不响**，不是「响了但没发」。
#[test]
fn a_disabled_alarm_does_not_fire() {
    let db = Db::open_in_memory().unwrap();
    legion_core::schedule::migrate(&db).unwrap();
    legion_mail::schema::migrate(&db).unwrap();

    let now = legion_core::domain::schedule::now_secs();
    legion_core::schedule::create(
        &db,
        legion_core::schedule::AlarmInput {
            agent_id: "ade".into(),
            created_by: "user".into(),
            name: "巡检".into(),
            prompt: "看一眼".into(),
            trigger: Trigger::Once { at: now - 10 },
            window_start: Some(now - 100),
            window_end: None,
            enabled: false,
        },
    )
    .unwrap();

    let r = legion_ides::schedule_runner::run_tick_with_roster(&db, now - 20, now, test_roster())
        .unwrap();
    assert_eq!(r.fired.len(), 0, "禁用着还响：{r:?}");
}

// ══════════════════════════════════════════════════════════════
// 「不补偿」—— 这条是整个设计的核心判据，值得单独一条
// ══════════════════════════════════════════════════════════════

/// ⭐ **睡一夜醒来：只响「醒来该响的那次」，不补跑中间那些**。
///
/// ## 判据的来源
///
/// 煊 2026-11-30 拍的「不做错过补偿」。落地方式**不是** misfire 表，
/// 而是 `clamp_from` 把区间起点按 `MAX_GAP_SECS` 截断 ——
/// 这一条同时验了「截断真的生效」和「不是靠运气没撞上」。
///
/// ⚠️ 反过来说：如果哪天有人为了「补一次漏掉的」把 `MAX_GAP` 调大，
/// 这条会红 —— 那正是该红的时候（一次合盖 8 小时会补出几十条闹钟）。
#[test]
fn sleeping_through_the_night_does_not_trigger_a_catch_up_storm() {
    let db = Db::open_in_memory().unwrap();
    legion_core::schedule::migrate(&db).unwrap();
    legion_mail::schema::migrate(&db).unwrap();

    let now = legion_core::domain::schedule::now_secs();
    // 每 15 分钟一条 —— 8 小时 = 32 个点
    legion_core::schedule::create(
        &db,
        legion_core::schedule::AlarmInput {
            agent_id: "ade".into(),
            created_by: "user".into(),
            name: "高频".into(),
            prompt: "看一眼".into(),
            trigger: Trigger::Every {
                every_secs: 900,
                anchor: now - 8 * 3600,
            },
            window_start: Some(now - 9 * 3600),
            window_end: None,
            enabled: true,
        },
    )
    .unwrap();

    // 进程「刚醒」：`prev` 是 8 小时前 —— 照 `clamp_from` 算区间
    let from = legion_ides::schedule_runner::clamp_from(now - 8 * 3600, now);
    assert_eq!(
        from,
        now - legion_ides::schedule_runner::MAX_GAP_SECS,
        "区间起点没被截断 —— 8 小时的点会全部补跑"
    );

    let r =
        legion_ides::schedule_runner::run_tick_with_roster(&db, from, now, test_roster()).unwrap();
    assert!(
        r.fired.len() <= 1,
        "醒来补跑了 {} 次闹钟（该只有 1 次）—— 用户会一次性收到一堆过期的提醒",
        r.fired.len()
    );
}
