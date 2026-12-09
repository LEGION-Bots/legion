//! **闹钟** —— 到点唤醒常驻 agent 本体的规则（issue #1277）。
//!
//! 这个文件是**纯算术**：给定一条规则、一个时间区间，算出「这段区间里它会响哪几次」。
//! 零 IO、不认识 SQLite、不认识 Tauri。所有能钉死的东西都在这里的单测里。
//!
//! ## ⭐ 两个正交维度，不是三种模式
//!
//! | 维度 | 回答什么 | 类型 |
//! |---|---|---|
//! | 节奏 | **什么时候响** | [`Trigger`] |
//! | 活性窗口 | **什么时期内允许响** | [`Window`] |
//!
//! 为什么必须正交：`repeat` 也需要窗口（「12 月每天 9 点」），`once` 也需要。
//! 如果把窗口做成第三种 `Trigger` 变体，`repeat + 窗口` 这个最常见的组合就没处放。
//!
//! ## ⭐⭐ [`Alarm::occurrences`] 是整个模块的支点
//!
//! 它**一份实现喂两个消费者**：
//!
//! - 界面：按天调，拿到点阵去画
//! - 调度器：按拍调，拿到「这一拍该不该响、响哪几次」
//!
//! ⚠️ **这两个绝不能各写一份**。各写一份必现一种查不出来的病：
//! **界面上看着早该响了，实际从来没响**（或者反过来），而两边都不报错。
//!
//! ## ⚠️ 三条刻意的取舍
//!
//! 1. **时间用 epoch 秒（`i64`），不用 RFC3339 字符串** —— 跟 `todo` 相反。
//!    `todo` 的时间是**给人看的**（「今天」「明天」），这里的时间是**给机器算的**
//!    （`(from, to]` 区间比较）。存成串就得每拍解析一遍，还会因格式变体
//!    （带不带 `Z`、带不带秒）埋坑。判据是**谁消费**，不是「仓库里别人怎么存」。
//! 2. **时区用系统本地时区，不存 `tz` 字段** —— 存任意 IANA 名就要 `chrono-tz`
//!    （几百 KB 的时区表）。而用户在自己机器上设「每天 9 点」，要的就是**这台机器的** 9 点。
//!    代价：用户飞到另一个时区，闹钟跟着走 —— 这正是酒店叫醒服务的语义。
//! 3. **[`Alarm::occurrences`] 不看 `enabled`** —— `enabled` 是「用户开关」，
//!    不是算术的一部分。界面要画禁用行的点（压暗、空心），所以它必须能算得出来。

use chrono::{Datelike, Local, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

/// 一次 `occurrences` 调用最多返回多少个点。
///
/// 撞上它就是**截断**，不是「只有这么多」——[`OccWindow::truncated`] 会明说。
///
/// 为什么需要这道闸：`Every { every_secs: 60 }` 查一整天就是 1440 个点，
/// 查一个月是 44640。不设上限，界面一卡就是几十秒，而且**看起来像死了**。
/// 实际的两个消费者都不会撞到它（调度器区间只有几十秒、界面按天查）。
const MAX_OCCURRENCES: usize = 2000;

/// `Every` 的最小间隔 —— **1 分钟**。
///
/// 判据：闹钟的语义粒度是分钟（`Daily` / `Weekly` 都是整分）。
/// 比分钟更细的「盯着某件事」不是闹钟，是 watchdog 的活 ——
/// 那边由条件触发、零 LLM，不该拿这里每拍跑一个完整 turn。
pub const MIN_EVERY_SECS: i64 = 60;

/// 现在 —— epoch 秒。
pub fn now_secs() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 新闹钟的 id。形如 `s1a2b3c4d5e6f`。
///
/// 前缀 `s` 跟 `todo` 的 `t` 分开 —— 一眼能看出这是哪个模块的 id，
/// 排查时不用去查表才知道。
pub fn new_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // 简单 xorshift 拿点随机性（不引 rand：这里不需要密码学强度）
    let mut x = nanos as u64 ^ (std::process::id() as u64) << 32;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    format!("s{nanos:x}{:04x}", (x & 0xffff) as u16)
}

// ─────────────────────── 时刻 ───────────────────────

/// **一天里的某个钟点**（本地墙钟，不含日期）。
///
/// ⚠️ 这是「墙钟锚定」的一半 —— 另一半是「用系统本地时区」这个决定（见模块文档）。
/// `Daily { at: 09:00 }` 换到另一个时区还是 9 点，因为 9 点是**本地**概念。
///
/// 跟 `Every` 的 `anchor`（绝对时间戳）是**两种锚定**，混成一个「下次时刻」字段
/// 会互相污染：跨夏令时那天 `Every 90 分钟` 会多跑或少跑。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeOfDay {
    /// 0–23
    pub hour: u8,
    /// 0–59
    pub minute: u8,
}

impl TimeOfDay {
    pub fn new(hour: u8, minute: u8) -> Result<Self, String> {
        if hour > 23 {
            return Err(format!("小时要在 0–23 之间，收到 {hour}"));
        }
        if minute > 59 {
            return Err(format!("分钟要在 0–59 之间，收到 {minute}"));
        }
        Ok(Self { hour, minute })
    }

    /// 转成 `chrono` 的时刻（非法值 ⇒ `None`，不 panic）。
    fn to_naive(self) -> Option<NaiveTime> {
        NaiveTime::from_hms_opt(self.hour as u32, self.minute as u32, 0)
    }

    /// 给人看 `09:05`。**信里用这个**（见 [`Trigger::describe_zh`]）。
    pub fn hhmm(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

/// 星期。自己定义而不是直接用 `chrono::Weekday`：`chrono` 没开 `serde` feature
/// （见 `Cargo.toml` 里那段注释），而且库里存的字符串要是**稳定**的 ——
/// 上游哪天给 `Weekday` 换个序列化形状，库里的数据就对不上了。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Weekday {
    fn from_chrono(w: chrono::Weekday) -> Self {
        use chrono::Weekday as W;
        match w {
            W::Mon => Self::Mon,
            W::Tue => Self::Tue,
            W::Wed => Self::Wed,
            W::Thu => Self::Thu,
            W::Fri => Self::Fri,
            W::Sat => Self::Sat,
            W::Sun => Self::Sun,
        }
    }

    /// 周内的次序（周一 = 0 … 周日 = 6）。
    ///
    /// ⚠️ **排序必须用它，不能按字符串排** —— 中文「一、三、二、五、四」的
    /// 字典序不是周次序，`sort()` 会排出个反人类的顺序（这条真发生过：
    /// describe 一度吐「每周一、三、二、五、四」）。
    pub fn order(self) -> u8 {
        match self {
            Self::Mon => 0,
            Self::Tue => 1,
            Self::Wed => 2,
            Self::Thu => 3,
            Self::Fri => 4,
            Self::Sat => 5,
            Self::Sun => 6,
        }
    }

    /// 中文一字简称（信里用：「每周一、三、五」）。
    fn zh(self) -> &'static str {
        match self {
            Self::Mon => "一",
            Self::Tue => "二",
            Self::Wed => "三",
            Self::Thu => "四",
            Self::Fri => "五",
            Self::Sat => "六",
            Self::Sun => "日",
        }
    }
}

// ─────────────────────── 节奏 ───────────────────────

/// **什么时候响**。
///
/// ## ⚠️ 为什么是 sealed enum 而不是 `Box<dyn TriggerRule>`
///
/// 「策略模式」的扩展性是要的，但在这个位置上 enum 更合适，理由是两件具体的事：
///
/// | | `sealed enum` | `Box<dyn Trait>` |
/// |---|---|---|
/// | 落库 | ✅ serde 直接序列化变体 | ❌ 反序列化回不到具体类型，得自己搞 tag + downcast |
/// | 加第 5 个变体 | ✅ `match` 穷举 ⇒ **编译器把所有要改的地方全指出来** | ❌ 运行期才炸，或静默走 default |
///
/// 扩展成本一样低，只是换一个**能在编译期担保它**的机制。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Trigger {
    /// 响一次。（窗口内、那个时刻）
    Once {
        /// epoch 秒
        at: i64,
    },
    /// 每天的这个钟点。
    Daily { at: TimeOfDay },
    /// 每周这几天的这个钟点。`days = [Mon..Fri]` 就是「工作日」，不需要额外类型。
    Weekly { days: Vec<Weekday>, at: TimeOfDay },
    /// 每隔 `every_secs`（从 `anchor` 起算）。
    ///
    /// ⚠️ `anchor` 是**绝对时间戳**，不是「本地时刻」—— 跟 `Daily` 是两种锚定。
    Every {
        /// ⚠️⚠️ **`rename` 不能省**（这条测试自己抓到的，2026-12-08）：
        /// 枚举上的 `rename_all = "camelCase"` 只改**变体名**，
        /// **不改变体里的字段名**。少了这一行，序列化出来的是 `every_secs`，
        /// 而前端 TS 里写的是 `everySecs` —— 两边静静不一致
        /// （TS 只在编译期把关、mock 不走 serde，两道门都拦不住）。
        /// `trigger_serializes_with_kind_tag_and_camel_case_fields` 打的就是它。
        #[serde(rename = "everySecs")]
        every_secs: i64,
        /// 起点 —— 缺省取创建时刻（见 [`Window::start_at`] 的同一条判据）。
        anchor: i64,
    },
}

impl Trigger {
    /// 校验（建 / 改的时候调）。**不合法就不让落库**，别等运行时才发现。
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Once { .. } => Ok(()),
            Self::Daily { at } => at.validate(),
            Self::Weekly { days, at } => {
                at.validate()?;
                if days.is_empty() {
                    return Err("「每周几」至少要选一天".into());
                }
                // 去重 + 排序：库里存的形状只该有一种，
                // 否则「周一三五」和「周一三五一」是两条不同的记录却语义相同。
                let mut seen = Vec::new();
                for d in days {
                    if seen.contains(d) {
                        return Err("「每周几」里有重复的星期".into());
                    }
                    seen.push(*d);
                }
                Ok(())
            }
            Self::Every { every_secs, .. } => {
                if *every_secs < MIN_EVERY_SECS {
                    return Err(format!(
                        "「每隔多久」最少 {MIN_EVERY_SECS} 秒（1 分钟）—— 比这更细的是 watchdog 的活"
                    ));
                }
                Ok(())
            }
        }
    }

    /// 给人（和 agent）看的一句话描述。**信里用这个**。
    ///
    /// ## ⚠️ 为什么界面不用这份
    ///
    /// 界面有自己的 i18n（要能切英文）。这两份**故意不合并**：
    ///
    /// | | 谁读 | 什么时候生成 | 该不该跟着语言变 |
    /// |---|---|---|---|
    /// | 这个方法 | agent（读信） | 发送那一刻，**冻结** | ❌ 不能 —— 历史信件不该变 |
    /// | 前端 `describe()` | 人（看界面） | 每次渲染 | ✅ 必须 |
    ///
    /// 这不是「各写一份」那个病（那个病的判据是**同一个人同时读两份**）。
    pub fn describe_zh(&self) -> String {
        match self {
            Self::Once { at } => format!("一次性 · {}", fmt_epoch_local(*at)),
            Self::Daily { at } => format!("每天 {}", at.hhmm()),
            Self::Weekly { days, at } => {
                // ⚠️ 按**周次**排（`order()`），不是按字符串排
                let mut ds: Vec<&Weekday> = days.iter().collect();
                ds.sort_by_key(|d| d.order());
                let names: Vec<&str> = ds.iter().map(|d| d.zh()).collect();
                format!("每周{} {}", names.join("、"), at.hhmm())
            }
            Self::Every { every_secs, .. } => {
                let m = every_secs / 60;
                if m % 60 == 0 {
                    format!("每 {} 小时", m / 60)
                } else if m >= 1 {
                    format!("每 {m} 分钟")
                } else {
                    format!("每 {every_secs} 秒")
                }
            }
        }
    }
}

impl TimeOfDay {
    fn validate(&self) -> Result<(), String> {
        Self::new(self.hour, self.minute).map(|_| ())
    }
}

/// epoch 秒 → 本地 `2026-12-08 09:00`。给人看的（信里 / 界面提示）。
pub fn fmt_epoch_local(ts: i64) -> String {
    match Local.timestamp_opt(ts, 0).earliest() {
        Some(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
        None => format!("{ts}"),
    }
}

/// ⭐⭐ **本地日的边界**：给定时刻 → `(当天 00:00, 次日 00:00)` 的 epoch 秒。
///
/// ## ⚠️ 为什么不能自己算
///
/// 最顺手的写法是 `ts - ts % 86_400`，两处都错：
///
/// | 错法 | 后果 |
/// |---|---|
/// | `ts % 86400` | 那是 **UTC** 日的边界。UTC+8 的用户会看到「今天的闹钟」被分到昨天那格 |
/// | 固定 `86_400` 秒当一天 | **跨 DST 那天是 23 或 25 小时**，格子会越错越多，一年后歪出去一整天 |
///
/// 界面按天分桶**必须**用这个（§11.3 的格内密度压缩是按天算的）。
/// 判据：**只要涉及「哪一天」，就得问时区**，不能拿秒数除。
///
/// `None` = 那个时区的本地 00:00 不存在（有极少数时区在 00:00 切换夏令时）。
/// 调用方（界面）就别画那天的格子 —— 比编一个边界诚实。
pub fn local_day_bounds(ts: i64) -> Option<(i64, i64)> {
    let date = Local.timestamp_opt(ts, 0).earliest()?.date_naive();
    let start = Local
        .from_local_datetime(&NaiveDateTime::new(date, NaiveTime::MIN))
        .earliest()?
        .timestamp();
    let end = Local
        .from_local_datetime(&NaiveDateTime::new(date.succ_opt()?, NaiveTime::MIN))
        .earliest()?
        .timestamp();
    Some((start, end))
}

/// 本地日 → **距本周一几天**（周一 = 0 … 周日 = 6）。
///
/// ⚠️ 必须走 `Local` 的日期，**不能** `(ts.div_euclid(86400) + 3) % 7`：
/// 后者算的是 **UTC** 的天序，在 UTC+8 的凌晨零点到早上八点之间会差一天 ——
/// 那时「本周」会整块偏一天，而界面上看起来完全正常（列都在，只是错了一天）。
///
/// 调用方拿它定「本周从哪天开始」，再逐日用 [`local_day_bounds`] 退到周一。
pub fn days_since_monday(ts: i64) -> Option<u32> {
    Some(
        Local
            .timestamp_opt(ts, 0)
            .earliest()?
            .date_naive()
            .weekday()
            .num_days_from_monday(),
    )
}

/// epoch 秒 → 本地 `2026-12-08`。
pub fn fmt_epoch_local_date(ts: i64) -> String {
    match Local.timestamp_opt(ts, 0).earliest() {
        Some(dt) => dt.format("%Y-%m-%d").to_string(),
        None => format!("{ts}"),
    }
}

// ─────────────────────── 窗口 ───────────────────────

/// **活性窗口** —— 什么时期内允许响。跟 `enabled` 是**同构的两个开关**：
/// 一个是「用户手动关」，一个是「时间到了自然关」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    /// 起点（含）。**缺省 = 创建时刻** —— 判据（煊 2026-12-08）：
    /// 「start-at 默认值是最确定的，因为不可能早于闹钟被创建」。
    ///
    /// ⚠️ 它同时是 `Every` 的 `anchor` 缺省来源。两处用同一个值的理由是
    /// 「用户建闹钟时说的『从现在起』只有一个意思」。
    pub start_at: i64,
    /// 终点（含）。`None` = 永不结束。
    pub end_at: Option<i64>,
}

impl Window {
    /// 此刻允许响吗（单点判定，界面用）。
    pub fn allows(&self, t: i64) -> bool {
        t >= self.start_at && self.end_at.is_none_or(|e| t <= e)
    }

    /// 校验：终点不能早于起点。
    pub fn validate(&self) -> Result<(), String> {
        if let Some(e) = self.end_at {
            if e < self.start_at {
                return Err("结束时间早于开始时间".into());
            }
        }
        Ok(())
    }
}

// ─────────────────────── 结果 ───────────────────────

/// 一次 [`Alarm::occurrences`] 的结果。
///
/// ⚠️ **不是裸 `Vec`**：带上 `truncated` 是为了「静默截断」这个病 ——
/// 一个只返回 `Vec` 的签名，截断和「只有这么多」在调用方看来一模一样。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OccWindow {
    /// 触发时刻（epoch 秒），**升序**。
    pub points: Vec<i64>,
    /// 还有更多点被 [`MAX_OCCURRENCES`] 截掉了。
    pub truncated: bool,
}

impl OccWindow {
    fn empty() -> Self {
        Self {
            points: Vec::new(),
            truncated: false,
        }
    }
}

// ─────────────────────── 闹钟 ───────────────────────

/// 一条闹钟。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Alarm {
    pub id: String,
    /// **泳道** —— 被唤醒谁（agent id，如 `"t2"`）。
    pub agent_id: String,
    /// **谁建的** —— `"user"` 或 `"agent:<name>"`。平台注入，不可伪造。
    ///
    /// ⚠️ 跟 `agent_id` 是**两层**，可以不同：总管替用户给阿证挂闹钟 ⇒
    /// `created_by = "agent:chief"`、`agent_id = "t1"`。
    pub created_by: String,
    pub name: String,
    /// 到点要让 agent 做什么。**原文，不改写、不摘要** ——
    /// 它本身就是全部信息（agent 没地方去「查正文」，摘要等于把指令弄丢一半）。
    pub prompt: String,
    /// 用户开关。⚠️ **不参与 [`Self::occurrences`] 的算术**（见模块文档第 3 条）。
    pub enabled: bool,
    pub trigger: Trigger,
    pub window: Window,
    pub created_at: i64,
    /// **事实**：上次真响了是何时。界面显示「上次何时响过」+ once 过期判定。
    ///
    /// ⚠️ 它**不是水位线** —— 判「这一拍该不该响」不用它。
    pub last_fired_at: Option<i64>,
    /// 最近一次响的 **occurrence 时刻**。调度器用它防重复投递。
    ///
    /// ## 为什么它跟 `last_fired_at` 是两个字段
    ///
    /// 场景：agent 忙、信在泵里压了 3 分钟。这期间调度器每拍都会看到
    /// 「那个点已经过了」⇒ 没有它就会**每拍投一次**。
    ///
    /// 判据是：`last_fired_at` 记「我认为的现在」，`last_fired_key` 记
    /// 「这个点我处理过了」——**前者是时间，后者是身份**，混成一个就会在
    /// 「处理得比现在慢」时算错。
    pub last_fired_key: Option<i64>,
}

impl Alarm {
    /// 校验（建 / 改时调）。
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("闹钟要有名字".into());
        }
        if self.prompt.trim().is_empty() {
            return Err("闹钟要有「到点做什么」".into());
        }
        if self.agent_id.trim().is_empty() {
            return Err("闹钟要挂在某个 agent 上".into());
        }
        self.trigger.validate()?;
        self.window.validate()?;
        Ok(())
    }

    /// ⭐⭐ **这条规则在 `(from, to]` 区间里会响哪几次。**
    ///
    /// ## 区间语义：左开右闭
    ///
    /// `from` **不含**、`to` **含**。理由是调用方（调度器）拿「上一拍的时刻」当 `from`：
    /// 上一拍处理过的那个点不能再算一次，而假设「现在这一刻」的点要算进去。
    /// ⇒ `(..., 现在]` 这个形状算一次就够，不需要额外的去重判断。
    ///
    /// ## 窗口是夹紧，不是过滤
    ///
    /// 先把区间夹进窗口，再让 trigger 在里面展开。这样 `Every` 不会因为窗口
    /// 起点在半路而错位（它按 `anchor` 走，不按窗口起点走）。
    ///
    /// ## 夏令时（DST）
    ///
    /// | 情况 | 处理 | 为什么 |
    /// |---|---|---|
    /// | 本地时刻**不存在**（春季跳过的那一小时） | 跳过，那天不响 | 那个时刻真的没发生过 |
    /// | 本地时刻**重复**（秋季出现两次） | 取**最早**那一次 | 取两次就是同一天响两遍 |
    ///
    /// 两条都有测试钉着。
    pub fn occurrences(&self, from_excl: i64, to_incl: i64) -> OccWindow {
        if to_incl <= from_excl {
            return OccWindow::empty();
        }

        // ① 夹进窗口。
        //    `start_at - 1` 是为了让 `start_at` 本身落在 `(lo, hi]` 里
        //    （左开右闭 ⇒ 想包含 t，lo 得是 t-1）。
        let lo = from_excl.max(self.window.start_at.saturating_sub(1));
        let hi = match self.window.end_at {
            Some(e) => to_incl.min(e),
            None => to_incl,
        };
        if hi <= lo {
            return OccWindow::empty();
        }

        match &self.trigger {
            Trigger::Once { at } => {
                if *at > lo && *at <= hi {
                    OccWindow {
                        points: vec![*at],
                        truncated: false,
                    }
                } else {
                    OccWindow::empty()
                }
            }
            Trigger::Every { every_secs, anchor } => every_points(*every_secs, *anchor, lo, hi),
            Trigger::Daily { at } => daily_points(None, *at, lo, hi),
            Trigger::Weekly { days, at } => daily_points(Some(days), *at, lo, hi),
        }
    }

    /// 界面用：这条规则下一次会响在什么时候（从 `now` 起，最多往后找 `horizon_secs`）。
    pub fn next_after(&self, now: i64, horizon_secs: i64) -> Option<i64> {
        self.occurrences(now - 1, now.saturating_add(horizon_secs))
            .points
            .into_iter()
            .find(|t| *t > now)
    }

    /// 界面用：这条闹钟是不是已经过期了（once 且那个点已经过去）。
    ///
    /// ⚠️ **不承担正确性** —— 过期的点天然不会再触发（煊指出的）。
    /// 它只为界面卫生：别让三个月前的过期闹钟还亮在列表里。
    pub fn is_expired(&self, now: i64) -> bool {
        match &self.trigger {
            Trigger::Once { at } => *at < now,
            _ => false,
        }
    }

    /// ⭐ **这一条在某个本地日里会响哪几次** —— 给界面画点用的。
    ///
    /// ## 为什么不直接让调用方传 `(day_start, day_end)` 给 [`Self::occurrences`]
    ///
    /// 因为那样就会多出两个「谁算日边界」的错处，而它们**不会报错**：
    ///
    /// | 错法 | 症状 |
    /// |---|---|
    /// | 拿 `ts - ts % 86400` | UTC 日界 ⇒ UTC+8 看到「今天的闹钟」在昨天那格 |
    /// | 拿 `start + 86400` 当次日 | 跳夏令时那天是 23 或 25 小时 ⇒ 一年后歪出去一整天 |
    ///
    /// 而 `occurrences` 的区间是**左开右闭**：直接喂 `(day_start, day_end)`
    /// 会把「正好在日界那一秒」的点判错（差 1 秒的东西看起来完全正常）。
    /// ⇒ 边界、开闭、窗口夹紧这三件事全在同一位上处理掉。
    ///
    /// 返回 `None` = 那个本地日的 00:00 不存在（极少见），调用方就别画那格。
    pub fn points_on(&self, day_anchor: i64) -> Option<(Vec<i64>, bool)> {
        let (start, end) = local_day_bounds(day_anchor)?;
        // `start - 1`：左开右闭 ⇒ 想让 `day_start` 本身算进来，`from` 得减 1。
        let occ = self.occurrences(start.saturating_sub(1), end);
        Some((occ.points, occ.truncated))
    }
}

// ─────────────────────── 展开算术 ───────────────────────

/// `Every` 的展开。
fn every_points(every_secs: i64, anchor: i64, lo: i64, hi: i64) -> OccWindow {
    let mut points = Vec::new();
    let mut truncated = false;
    if every_secs <= 0 {
        return OccWindow { points, truncated };
    }

    // 最小的 k ≥ 0 使 `anchor + k*every > lo`
    let k0: i64 = if anchor > lo {
        0
    } else {
        let diff = lo.saturating_sub(anchor); // >= 0
        diff / every_secs + 1
    };

    let mut k = k0;
    // `None` = 乘法/加法溢出 ⇒ 已经越过了任何现实的时间点，停
    while let Some(t) = k
        .checked_mul(every_secs)
        .and_then(|v| v.checked_add(anchor))
    {
        if t > hi {
            break;
        }
        points.push(t);
        if points.len() >= MAX_OCCURRENCES {
            truncated = true;
            break;
        }
        k = match k.checked_add(1) {
            Some(n) => n,
            None => break,
        };
    }

    OccWindow { points, truncated }
}

/// `Daily` / `Weekly` 的共同展开：逐日枚举本地日期，取那个钟点。
fn daily_points(days: Option<&[Weekday]>, at: TimeOfDay, lo: i64, hi: i64) -> OccWindow {
    let mut points = Vec::new();
    let mut truncated = false;

    let tod = match at.to_naive() {
        Some(t) => t,
        None => {
            // 非法的钟点（比如有人直接改库写进 hour=99）⇒ 算不出点，安全失败
            return OccWindow { points, truncated };
        }
    };

    // ⚠️ 放宽一头一尾各一天：`lo` 和 `hi` 换算成本地日期时会跨日，
    //    不放宽就会漏掉边界那天。真正的边界由下面 `t > lo && t <= hi` 把关。
    let lo_date = match Local.timestamp_opt(lo.saturating_sub(86_400), 0).earliest() {
        Some(dt) => dt.date_naive(),
        None => return OccWindow { points, truncated },
    };
    let hi_date = match Local.timestamp_opt(hi.saturating_add(86_400), 0).earliest() {
        Some(dt) => dt.date_naive(),
        None => return OccWindow { points, truncated },
    };

    let mut d: NaiveDate = lo_date;
    // 硬上限：防止「hi 比 lo 大一百年」时把 CPU 烧掉（正常调用不可能到这，
    // 但 `occurrences` 的入参是外部给的，不该假设它合理）
    let mut guard = 0usize;
    while d <= hi_date {
        guard += 1;
        if guard > 40_000 {
            truncated = true;
            break;
        }

        let hit = match days {
            None => true,
            Some(ds) => ds.contains(&Weekday::from_chrono(d.weekday())),
        };

        if hit {
            if let Some(t) = local_to_epoch(d, tod) {
                if t > lo && t <= hi {
                    points.push(t);
                    if points.len() >= MAX_OCCURRENCES {
                        truncated = true;
                        break;
                    }
                }
            }
        }

        d = match d.succ_opt() {
            Some(n) => n,
            None => break,
        };
    }

    OccWindow { points, truncated }
}

/// 本地（日期 + 钟点）→ epoch 秒。**DST 的两种毛病在这里处理掉。**
fn local_to_epoch(date: NaiveDate, tod: NaiveTime) -> Option<i64> {
    let ndt = NaiveDateTime::new(date, tod);
    match Local.from_local_datetime(&ndt) {
        LocalResult::Single(dt) => Some(dt.timestamp()),
        // 秋季重复两次 ⇒ 取最早那次（否则同一天响两遍）
        LocalResult::Ambiguous(first, _second) => Some(first.timestamp()),
        // 春季那个本地时刻根本不存在 ⇒ 那天不响（那个时刻真的没发生过）
        LocalResult::None => None,
    }
}

// ─────────────────────── 口的解析（工具 / 界面共用）───────────────────────

/// 人 / agent 写的时间串 → epoch 秒（**本地时区**）。
///
/// ## 为什么口的形状不是 epoch 秒
///
/// 存的形状和口的形状**不是一回事**，判据是谁来写：
///
/// | 谁 | 写什么 |
/// |---|---|
/// | 存的（`trigger_json` / 两列窗口） | epoch 秒 —— 机器做区间比较，每秒一顿 |
/// | 口的（工具参数 / 界面输入框） | `2026-12-08 09:00` —— 人和 agent 都不可能手算 epoch |
///
/// ⚠️ 让 agent 自己算 epoch 是**必错**的：它得知道现在几点、时区偏移多少，
/// 而它没有钟。实测过的同类错误：让 agent 填 `dueAt` 的 RFC3339（todo 那条）。
///
/// 接受四种写法：
/// * `2026-12-08 09:00`
/// * `2026-12-08 09:00:30`
/// * `2026-12-08T09:00`（ISO 那种 `T` 分隔 —— agent 很爱写它）
/// * `2026-12-08`（= 当天 00:00）
pub fn parse_local_datetime(s: &str) -> Result<i64, String> {
    let raw = s.trim();
    if raw.is_empty() {
        return Err("时间是空的".into());
    }
    // `T` 当空格处理（不引 RFC3339 解析器：那会连时区偏移一起吃掉，
    // 而这里要的恰恰是「本地」，带了 `+08:00` 反而两套语义打架）
    let norm = raw.replace('T', " ");

    let naive = ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(&norm, f).ok())
        .or_else(|| {
            NaiveDate::parse_from_str(&norm, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        });

    let naive = naive.ok_or_else(|| {
        format!("认不出时间「{raw}」—— 用 `YYYY-MM-DD HH:MM`（本地时间）或 `YYYY-MM-DD`")
    })?;

    match Local.from_local_datetime(&naive) {
        LocalResult::Single(t) => Ok(t.timestamp()),
        // 歧义（夏令时回拨那一小时出现两次）⇒ 取**前一个**。
        // 跟 `fmt_epoch_local` / `local_day_bounds` 用同一个口径（都 `.earliest()`），
        // 三处不一致的话「显示的时间」和「解析同一串得到的时间」会差一小时。
        LocalResult::Ambiguous(a, _) => Ok(a.timestamp()),
        // ⚠️ 夏令时**跳过**的那一小时里不存在的本地时刻。
        // 编一个出来（往后挪一小时）就是替用户改了他的意思 —— 让他自己换个钟点。
        LocalResult::None => Err(format!(
            "本地时间「{raw}」不存在 —— 那天夏令时把这一小时跳过了，换个钟点"
        )),
    }
}

/// `09:00` / `9:00` → [`TimeOfDay`]。
pub fn parse_time_of_day(s: &str) -> Result<TimeOfDay, String> {
    let raw = s.trim();
    let (h, m) = raw
        .split_once(':')
        .ok_or_else(|| format!("认不出钟点「{raw}」—— 用 `HH:MM`，如 `09:00`"))?;
    let hour: u8 = h
        .trim()
        .parse()
        .map_err(|_| format!("钟点「{raw}」的小时不数字"))?;
    let minute: u8 = m
        .trim()
        .parse()
        .map_err(|_| format!("钟点「{raw}」的分钟不是数字"))?;
    TimeOfDay::new(hour, minute)
}

/// 星期几 —— 认 `mon` / `monday` / `周一` / `星期一` / `一`。
fn parse_weekday(s: &str) -> Result<Weekday, String> {
    let t = s.trim().to_lowercase();
    Ok(match t.as_str() {
        "mon" | "monday" | "周一" | "星期一" | "一" => Weekday::Mon,
        "tue" | "tuesday" | "周二" | "星期二" | "二" => Weekday::Tue,
        "wed" | "wednesday" | "周三" | "星期三" | "三" => Weekday::Wed,
        "thu" | "thursday" | "周四" | "星期四" | "四" => Weekday::Thu,
        "fri" | "friday" | "周五" | "星期五" | "五" => Weekday::Fri,
        "sat" | "saturday" | "周六" | "星期六" | "六" => Weekday::Sat,
        "sun" | "sunday" | "周日" | "星期日" | "周天" | "星期天" | "日" | "天" => {
            Weekday::Sun
        }
        _ => {
            return Err(format!(
                "认不出「{s}」是星期几 —— 用 mon / tue / wed / thu / fri / sat / sun"
            ))
        }
    })
}

/// 一组星期 → **规范形状**（去重 + 按周次排序）。
///
/// ## 为什么解析时就去重排序，而不是报错
///
/// `Trigger::validate` 会拒重复（「库里存的形状只该有一种」）。但那是**落库前**的闸。
/// 在口上，`[\"mon\",\"mon\"]` 跟 `[\"mon\"]` 是**同一个意思** —— 报错只会让 agent
/// 重试一次，而且它看不出错在哪（它觉得自己说得没错）。
/// ⇒ 口径：**不改意思的宽容**（去重 / 排序都改不了意思）；改意思的（不存在的星期）才报错。
pub fn parse_weekdays(raw: &[String]) -> Result<Vec<Weekday>, String> {
    let mut out: Vec<Weekday> = Vec::new();
    for s in raw {
        let w = parse_weekday(s)?;
        if !out.contains(&w) {
            out.push(w);
        }
    }
    if out.is_empty() {
        return Err("「每周几」至少要选一天".into());
    }
    out.sort_by_key(|w| w.order());
    Ok(out)
}

// ─────────────────────── 测试 ───────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-08 09:00 本地 —— 测试基准（跟着机器时区走，所以断言都写成相对量）。
    fn at(h: u8, m: u8) -> TimeOfDay {
        TimeOfDay::new(h, m).unwrap()
    }

    fn local_epoch(date: &str, h: u8, m: u8) -> i64 {
        let d = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
        local_to_epoch(d, NaiveTime::from_hms_opt(h as u32, m as u32, 0).unwrap()).unwrap()
    }

    fn alarm(trigger: Trigger) -> Alarm {
        let start = local_epoch("2026-12-01", 0, 0);
        Alarm {
            id: "s_test".into(),
            agent_id: "t2".into(),
            created_by: "user".into(),
            name: "巡检".into(),
            prompt: "看一眼评论区".into(),
            enabled: true,
            trigger,
            window: Window {
                start_at: start,
                end_at: None,
            },
            created_at: start,
            last_fired_at: None,
            last_fired_key: None,
        }
    }

    // ── TimeOfDay ──

    #[test]
    fn time_of_day_rejects_impossible_values() {
        assert!(TimeOfDay::new(24, 0).is_err(), "24 点不存在");
        assert!(TimeOfDay::new(0, 60).is_err(), "60 分不存在");
        assert!(TimeOfDay::new(23, 59).is_ok());
        assert_eq!(at(9, 5).hhmm(), "09:05");
    }

    // ── 区间语义：左开右闭 ──

    #[test]
    fn once_is_left_open_right_closed() {
        let t = local_epoch("2026-12-08", 9, 0);
        let a = alarm(Trigger::Once { at: t });

        assert!(
            a.occurrences(t - 1, t).points == vec![t],
            "左开右闭：(t-1, t] 必须含 t"
        );
        assert!(
            a.occurrences(t, t + 1).points.is_empty(),
            "左开右闭：(t, t+1] 不含 t —— 上一拍处理过的点不能算第二次"
        );
        assert!(
            a.occurrences(t - 100, t - 1).points.is_empty(),
            "完全在区间之前 ⇒ 不响"
        );
    }

    #[test]
    fn empty_or_backwards_range_yields_nothing() {
        let t = local_epoch("2026-12-08", 9, 0);
        let a = alarm(Trigger::Once { at: t });
        assert!(a.occurrences(t, t).points.is_empty(), "空区间");
        assert!(a.occurrences(t + 10, t).points.is_empty(), "反区间");
    }

    // ── Daily ──

    #[test]
    fn daily_fires_once_per_day_at_the_wall_clock() {
        let a = alarm(Trigger::Daily { at: at(9, 0) });
        let from = local_epoch("2026-12-08", 0, 0);
        let to = local_epoch("2026-12-11", 0, 0);

        let got = a.occurrences(from - 1, to).points;
        let want: Vec<i64> = ["2026-12-08", "2026-12-09", "2026-12-10"]
            .iter()
            .map(|d| local_epoch(d, 9, 0))
            .collect();
        assert_eq!(got, want, "三天 ⇒ 三个 09:00，不多不少");
    }

    #[test]
    fn daily_is_wall_clock_anchored_not_interval_anchored() {
        // 关键判据：09:00 是**本地钟点**。所以「从 09:30 问到次日 09:00」
        // 只会拿到次日那个 09:00 —— 不会因为「隔了 23.5 小时」就算一次。
        let a = alarm(Trigger::Daily { at: at(9, 0) });
        let from = local_epoch("2026-12-08", 9, 30);
        let to = local_epoch("2026-12-09", 9, 0);
        let got = a.occurrences(from, to).points;
        assert_eq!(got, vec![local_epoch("2026-12-09", 9, 0)]);
    }

    // ── Weekly ──

    #[test]
    fn weekly_only_hits_selected_weekdays() {
        // 2026-12-08 是周二。选「周二」⇒ 只有 12-08 和 12-15。
        let a = alarm(Trigger::Weekly {
            days: vec![Weekday::Tue],
            at: at(9, 30),
        });
        let from = local_epoch("2026-12-07", 0, 0);
        let to = local_epoch("2026-12-16", 0, 0);
        let got = a.occurrences(from, to).points;
        let want = vec![
            local_epoch("2026-12-08", 9, 30),
            local_epoch("2026-12-15", 9, 30),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn weekly_workdays_is_just_multiple_days() {
        // 「工作日」不需要额外类型 —— 就是 days = [一..五]
        let a = alarm(Trigger::Weekly {
            days: vec![
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
            ],
            at: at(9, 0),
        });
        // 12-07(周一) .. 12-11(周五)
        let from = local_epoch("2026-12-06", 12, 0);
        let to = local_epoch("2026-12-11", 12, 0);
        assert_eq!(a.occurrences(from, to).points.len(), 5);

        // 周末两天不响
        let from = local_epoch("2026-12-11", 12, 0); // 周五中午
        let to = local_epoch("2026-12-13", 12, 0); // 周日中午
        assert!(
            a.occurrences(from, to).points.is_empty(),
            "周六周日不响，周一 9 点还没到"
        );
    }

    // ── Every ──

    #[test]
    fn every_steps_from_the_anchor_not_from_the_window() {
        let anchor = local_epoch("2026-12-08", 0, 0);
        let a = alarm(Trigger::Every {
            every_secs: 3600, // 每小时
            anchor,
        });
        let got = a.occurrences(anchor - 1, anchor + 3600 * 3).points;
        assert_eq!(
            got,
            vec![anchor, anchor + 3600, anchor + 7200, anchor + 10800],
            "从 anchor 起每小时一个，含 anchor 本身"
        );
    }

    #[test]
    fn every_starts_strictly_after_from() {
        let anchor = 1_000_000;
        let got = every_points(60, anchor, anchor - 1, anchor + 60).points;
        assert_eq!(got, vec![anchor, anchor + 60]);

        // from 正好等于某个点 ⇒ 那个点不算（左开）
        let got = every_points(60, anchor, anchor, anchor + 60).points;
        assert_eq!(got, vec![anchor + 60]);
    }

    #[test]
    fn every_rejects_sub_minute_intervals() {
        let t = Trigger::Every {
            every_secs: 30,
            anchor: 0,
        };
        assert!(t.validate().is_err(), "30 秒太细 —— 那是 watchdog 的活");
        assert!(Trigger::Every {
            every_secs: 60,
            anchor: 0
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn every_does_not_overflow_on_huge_k() {
        // anchor 远在过去 + 区间在远处 ⇒ k 极大。不能 panic、不能溢出。
        let got = every_points(1, 0, i64::MAX / 2, i64::MAX / 2 + 10).points;
        assert_eq!(got.len(), 10, "只该返回区间里那 10 个，且不许溢出");
    }

    // ── 窗口 ──

    #[test]
    fn window_clamps_both_ends() {
        let start = local_epoch("2026-12-08", 0, 0);
        let end = local_epoch("2026-12-10", 23, 59);
        let mut a = alarm(Trigger::Daily { at: at(9, 0) });
        a.window = Window {
            start_at: start,
            end_at: Some(end),
        };

        // 区间比窗口大得多 ⇒ 只拿到窗口内的
        let got = a
            .occurrences(
                local_epoch("2026-12-01", 0, 0),
                local_epoch("2026-12-20", 0, 0),
            )
            .points;
        let want: Vec<i64> = ["2026-12-08", "2026-12-09", "2026-12-10"]
            .iter()
            .map(|d| local_epoch(d, 9, 0))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn window_start_is_inclusive() {
        // 窗口起点正好是那个响的时刻 ⇒ 必须算一次
        let t = local_epoch("2026-12-08", 9, 0);
        let mut a = alarm(Trigger::Once { at: t });
        a.window = Window {
            start_at: t,
            end_at: None,
        };
        assert_eq!(
            a.occurrences(t - 100, t + 100).points,
            vec![t],
            "窗口起点那一刻是允许的，不能被 `start_at - 1` 的夹紧逻辑挤掉"
        );
    }

    #[test]
    fn window_end_before_start_is_rejected() {
        let w = Window {
            start_at: 100,
            end_at: Some(99),
        };
        assert!(w.validate().is_err());
        assert!(Window {
            start_at: 100,
            end_at: Some(100)
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn window_allows_is_inclusive_on_both_ends() {
        let w = Window {
            start_at: 100,
            end_at: Some(200),
        };
        assert!(!w.allows(99));
        assert!(w.allows(100), "起点含");
        assert!(w.allows(200), "终点含");
        assert!(!w.allows(201));
        assert!(Window {
            start_at: 100,
            end_at: None
        }
        .allows(i64::MAX));
    }

    // ── enabled 不参与算术 ──

    #[test]
    fn occurrences_ignores_enabled() {
        // 界面要画禁用行的点（压暗、空心）⇒ 算得出来才有东西可画
        let t = local_epoch("2026-12-08", 9, 0);
        let mut a = alarm(Trigger::Once { at: t });
        a.enabled = false;
        assert_eq!(a.occurrences(t - 1, t).points, vec![t]);
    }

    // ── 截断要能被看见 ──

    #[test]
    fn truncation_is_reported_not_silent() {
        let a = alarm(Trigger::Every {
            every_secs: 60,
            anchor: local_epoch("2026-12-01", 0, 0),
        });
        // 一年 × 每分钟 ≫ MAX_OCCURRENCES
        let from = local_epoch("2026-12-01", 0, 0);
        let to = local_epoch("2027-12-01", 0, 0);
        let got = a.occurrences(from, to);
        assert!(got.truncated, "超上限必须明说，不能装作只有这么多");
        assert_eq!(got.points.len(), MAX_OCCURRENCES);
    }

    // ── 序列化形状（前端 TS 是 camelCase，命令名以外不能自己转） ──

    #[test]
    fn trigger_serializes_with_kind_tag_and_camel_case_fields() {
        let once = Trigger::Once { at: 1 };
        let v = serde_json::to_value(&once).unwrap();
        assert_eq!(v["kind"], "once", "变体名小写");
        assert!(v.get("at").is_some(), "字段名要小写（单字段无驼峰）");

        let weekly = Trigger::Weekly {
            days: vec![Weekday::Mon],
            at: at(9, 30),
        };
        let v = serde_json::to_value(&weekly).unwrap();
        assert_eq!(v["kind"], "weekly");
        assert_eq!(v["at"]["hour"], 9);
        assert_eq!(v["at"]["minute"], 30);

        let every = Trigger::Every {
            every_secs: 60,
            anchor: 5,
        };
        let v = serde_json::to_value(&every).unwrap();
        assert_eq!(v["kind"], "every");
        assert!(
            v.get("everySecs").is_some(),
            "多词字段必须是 camelCase —— 前端 TS 里写的是 everySecs，\
             少这一层转换两边会静静不一致（TS 只在编译期把关）"
        );

        // 回环：反序列化回来必须等价（落库就是走这条）
        let back: Trigger = serde_json::from_value(v).unwrap();
        assert_eq!(back, every);
    }

    #[test]
    fn alarm_round_trips_through_json() {
        let a = alarm(Trigger::Daily { at: at(9, 0) });
        let s = serde_json::to_string(&a).unwrap();
        let back: Alarm = serde_json::from_str(&s).unwrap();
        assert_eq!(back, a);
        assert!(s.contains("\"agentId\""), "agent_id 要序列化成 agentId");
        assert!(s.contains("\"createdBy\""));
    }

    // ── next_after / is_expired ──

    #[test]
    fn next_after_finds_the_next_one() {
        let a = alarm(Trigger::Daily { at: at(9, 0) });
        let now = local_epoch("2026-12-08", 10, 0); // 今天 9 点已过
        let next = a.next_after(now, 86400 * 2).unwrap();
        assert_eq!(next, local_epoch("2026-12-09", 9, 0));
    }

    #[test]
    fn once_expires_but_repeat_does_not() {
        let t = local_epoch("2026-12-08", 9, 0);
        let once = alarm(Trigger::Once { at: t });
        assert!(!once.is_expired(t - 1));
        assert!(once.is_expired(t + 1));

        let daily = alarm(Trigger::Daily { at: at(9, 0) });
        assert!(
            !daily.is_expired(i64::MAX / 2),
            "repeat 永不过期 —— 它是虚拟的 n 个点"
        );
    }

    // ── 校验 ──

    #[test]
    fn validate_catches_empty_name_and_prompt() {
        let mut a = alarm(Trigger::Daily { at: at(9, 0) });
        assert!(a.validate().is_ok());
        a.name = "  ".into();
        assert!(a.validate().is_err(), "空名字");
        a.name = "x".into();
        a.prompt = "".into();
        assert!(a.validate().is_err(), "空 prompt");
    }

    #[test]
    fn weekly_rejects_empty_and_duplicate_days() {
        assert!(Trigger::Weekly {
            days: vec![],
            at: at(9, 0)
        }
        .validate()
        .is_err());
        assert!(Trigger::Weekly {
            days: vec![Weekday::Mon, Weekday::Mon],
            at: at(9, 0)
        }
        .validate()
        .is_err());
    }

    // ── 本地日边界 ──

    #[test]
    fn local_day_bounds_sits_on_local_midnight() {
        let noon = local_epoch("2026-12-08", 12, 0);
        let (start, end) = local_day_bounds(noon).unwrap();
        assert_eq!(start, local_epoch("2026-12-08", 0, 0), "起点是本地零点");
        assert_eq!(end, local_epoch("2026-12-09", 0, 0), "终点是次日本地零点");
        assert!(start <= noon && noon < end, "正午要落在这格里");
    }

    #[test]
    fn local_day_bounds_is_not_a_utc_bucket() {
        // ⚠️ 关键判据：不能是 `ts - ts%86400`（那是 UTC 边界）。
        // 本机不是 UTC 时，两者必须不同 —— 若相同，说明实现退回成按秒数除了。
        let noon = local_epoch("2026-12-08", 12, 0);
        let (start, _) = local_day_bounds(noon).unwrap();
        let utc_bucket = noon - noon.rem_euclid(86_400);
        if Local
            .timestamp_opt(noon, 0)
            .earliest()
            .unwrap()
            .offset()
            .local_minus_utc()
            != 0
        {
            assert_ne!(
                start, utc_bucket,
                "本机不是 UTC 时，本地零点绝不能等于按秒数除出来的那个值"
            );
        }
    }

    #[test]
    fn local_day_bounds_covers_exactly_one_local_day() {
        let ts = local_epoch("2026-06-15", 7, 30);
        let (start, end) = local_day_bounds(ts).unwrap();
        let span = end - start;
        // 一天只能是这三种长度：平常 / 春季少一小时 / 秋季多一小时
        assert!(
            span == 86_400 || span == 82_800 || span == 90_000,
            "一天只能是 86400 / 82800（春季跳）/ 90000（秋季退），实测 {span}"
        );
    }

    #[test]
    fn consecutive_day_buckets_tile_without_gaps_or_overlaps() {
        // 通用不变量：连续 400 天，每格 [start,end) 必须首尾相接、不重不漏
        let begin = local_epoch("2027-12-01", 0, 0);
        let mut t = begin;
        for i in 0..400 {
            let (start, end) = local_day_bounds(t).expect("每天该有边界");
            assert_eq!(start, t, "第 {i} 天的起点要接上上一格的终点（无缝无叠）");
            assert!(end > start, "第 {i} 天长度为负？");
            t = end;
        }
        assert!(t > begin, "400 天后必须往后走");
    }

    // ── describe（信里的那句话） ──

    #[test]
    fn describe_is_stable_human_text() {
        assert_eq!(Trigger::Daily { at: at(9, 0) }.describe_zh(), "每天 09:00");
        assert_eq!(
            Trigger::Every {
                every_secs: 7200,
                anchor: 0
            }
            .describe_zh(),
            "每 2 小时"
        );
        assert_eq!(
            Trigger::Weekly {
                days: vec![Weekday::Mon, Weekday::Wed],
                at: at(7, 5)
            }
            .describe_zh(),
            "每周一、三 07:05"
        );

        // ⚠️ 乱序输入也必须吐出周次序 —— 曾经按字符串排，
        //    中文「一、三、二、五、四」的字典序不是周次序
        assert_eq!(
            Trigger::Weekly {
                days: vec![
                    Weekday::Fri,
                    Weekday::Mon,
                    Weekday::Thu,
                    Weekday::Tue,
                    Weekday::Wed
                ],
                at: at(9, 30)
            }
            .describe_zh(),
            "每周一、二、三、四、五 09:30",
            "排序判据是周次（order()），不是字符串"
        );
    }

    // ── DST（跟着机器时区跑；在没有夏令时的机器上这两条是空转的，不是假绿） ──

    #[test]
    fn dst_skipped_local_time_does_not_fire() {
        // 找出本机时区里所有「本地时刻不存在」的日子（春季跳 1 小时）
        //
        // ⚠️⚠️ 第一版这里写的是 `day in 1..=28` —— **永远碰不到 3 月的
        // 最后一个周日（29–31 号）**，于是这条测试在有夏令时的时区下也空转，
        // 绿得毫无意义。这条教训值得单独记：
        // **「测试跑了」不等于「样本碰到了要验的那个分支」** ——
        // 判据是它能不能报出「我验到了 N 个」，N=0 时必须看得见。
        let mut found = 0;
        for year in [2025, 2026, 2027] {
            for month in 1..=12u32 {
                for day in 1..=31u32 {
                    let d = match NaiveDate::from_ymd_opt(year, month, day) {
                        Some(d) => d,
                        None => continue, // 2 月 30 号这种
                    };
                    let t = NaiveTime::from_hms_opt(2, 30, 0).unwrap();
                    if local_to_epoch(d, t).is_none() {
                        found += 1;
                        // 那天 02:30 不存在 ⇒ 不响，而不是 panic 或编一个时刻
                        let day_start =
                            local_to_epoch(d, NaiveTime::from_hms_opt(0, 0, 0).unwrap()).unwrap();
                        let a = Alarm {
                            window: Window {
                                start_at: day_start,
                                end_at: None,
                            },
                            ..alarm(Trigger::Daily { at: at(2, 30) })
                        };
                        assert!(
                            a.occurrences(day_start - 1, day_start + 86_400)
                                .points
                                .is_empty(),
                            "本地 02:30 不存在的那天（{d}）不该有触发点"
                        );
                    }
                }
            }
        }
        // ⚠️ 这里**故意不断言 `found > 0`**：Asia/Shanghai 没有夏令时，
        //    断言它就会变成「正常也红」的假红。但也**不能静默** ——
        //    打到 stderr，让 `-- --nocapture` 时看得见到底验到了几个。
        eprintln!("DST 跳过时刻：本机时区命中 {found} 天（0 = 这台机器没有夏令时，本测试空转）");
    }

    #[test]
    fn no_point_is_ever_emitted_twice() {
        // 通用不变量：同一个区间里，返回的点必须严格升序且无重复。
        // 这条盯的是「DST 重复时刻取两次」那个病。
        let a = Alarm {
            window: Window {
                start_at: 0,
                end_at: None,
            },
            ..alarm(Trigger::Daily { at: at(1, 30) })
        };
        let from = local_epoch("2026-01-01", 0, 0);
        let to = local_epoch("2026-12-31", 0, 0);
        let pts = a.occurrences(from, to).points;
        assert!(pts.len() >= 300, "一年至少三百多天，前提没成立");
        for w in pts.windows(2) {
            assert!(
                w[0] < w[1],
                "必须严格升序：{} 后面跟着 {}（重复或倒序都说明 DST 处理错了）",
                w[0],
                w[1]
            );
        }
    }

    // ─────────── 口的解析 ───────────

    /// 四种写法落到同一个时刻 —— **特别是 `T` 分隔的那种**（agent 最爱写）。
    #[test]
    fn 时间的四种写法落到同一个时刻() {
        let a = parse_local_datetime("2026-12-08 09:00").unwrap();
        assert_eq!(parse_local_datetime("2026-12-08T09:00").unwrap(), a);
        assert_eq!(parse_local_datetime("2026-12-08 09:00:00").unwrap(), a);
        assert_eq!(parse_local_datetime("  2026-12-08 09:00 ").unwrap(), a);
        // 只有日期 = 当天 00:00
        assert_eq!(
            parse_local_datetime("2026-12-08").unwrap(),
            local_epoch("2026-12-08", 0, 0)
        );
        // 而 09:00 必须真的比 00:00 晚 9 小时
        assert_eq!(a - local_epoch("2026-12-08", 0, 0), 9 * 3600);
    }

    /// 认不出来就报错，**不猜**。
    ///
    /// 判据：编一个时间出来（比如“那就明天吧”）比报错糟得多 ——
    /// 用户会得到一个自己没设过的闹钟，而它长得很正常。
    #[test]
    fn 认不出的时间要报错而不是猜() {
        for bad in [
            "",
            "   ",
            "明天早上",
            "09:00",
            "2026-13-01 09:00",
            "2026/12/08",
        ] {
            assert!(
                parse_local_datetime(bad).is_err(),
                "「{bad}」应该被拒，但它被接受了"
            );
        }
    }

    /// 钟点：`9:00` 和 `09:00` 等价；越界要报错。
    #[test]
    fn 钟点解析() {
        assert_eq!(parse_time_of_day("9:00").unwrap(), at(9, 0));
        assert_eq!(parse_time_of_day("09:00").unwrap(), at(9, 0));
        assert_eq!(parse_time_of_day(" 23:59 ").unwrap(), at(23, 59));
        assert!(parse_time_of_day("24:00").is_err(), "24 点不存在");
        assert!(parse_time_of_day("09:60").is_err(), "60 分不存在");
        assert!(parse_time_of_day("9点").is_err());
    }

    /// 星期：英文 / 中文都要认，且**按周次排序、去重**。
    ///
    /// ⚠️ 这条打的是真踩过的那个坑：`describe` 一度吐「每周一、三、二、五、四」——
    /// 因为按**字符串**排了。
    #[test]
    fn 星期解析去重且按周次排序() {
        let got = parse_weekdays(&[
            "fri".into(),
            "周三".into(),
            "monday".into(),
            "一".into(), // 重复
            "三".into(),
        ])
        .unwrap();
        assert_eq!(
            got,
            vec![Weekday::Mon, Weekday::Wed, Weekday::Fri],
            "去重 + 按周次，不是按字符串"
        );

        // 空 / 全不认识 ⇒ 必须报错（不能静默变成“每天”）
        assert!(parse_weekdays(&[]).is_err());
        assert!(parse_weekdays(&["周末".into()]).is_err());
    }

    /// ⭐⭐ **夏令时跳过的那个本地时刻必须报错，不能编一个出来。**
    ///
    /// 这条只在**有时区表且那天真切换**的环境里真跑到 `LocalResult::None` 分支。
    /// 在 Asia/Shanghai 上它是**空转**的 —— 所以测试自己报告“我没验到”，
    /// 不假装绿。
    ///
    /// 手动验法（这一条已真跑过，见提交说明）：
    /// ```text
    /// TZ=America/New_York cargo test -p legion-core --lib 时间的夏令时空洞
    /// ```
    #[test]
    fn 时间的夏令时空洞() {
        // 2026-03-08 02:30 在 New York 不存在（02:00 → 03:00）。
        // 在别的时区这行是合法时间 —— 所以只在那里断言“拒”。
        let probe = "2026-03-08 02:30";
        let r = parse_local_datetime(probe);
        let tz = std::env::var("TZ").unwrap_or_default();
        if tz.contains("New_York") {
            assert!(
                r.is_err(),
                "{probe} 在 New_York 那天的本地时刻不存在，应该拒"
            );
        } else {
            eprintln!(
                "⚠️ TZ={tz:?}：{probe} 在这个时区不切换夏令时 —— 这条测试本轮**未走到** None 分支（不假装绿）"
            );
            assert!(r.is_ok(), "这个时区不切换 ⇒ 它是合法时刻");
        }
    }
}
