//! **感知层** —— agent 的 HUD（issue #145）。
//!
//! ## ⚠️ 先说命名：HUD 只是比喻，代码里的名字一个都不改
//!
//! 「HUD」= 抬头显示器：`Sensor` + `SensingHook` + prompt 上的感知块，**合起来这一整套**。
//!
//! ⚠️ **但代码里的名字全部照旧**：没 `hud.rs`，没 `HudSensor`，`sensing` / `perception` 继续用。
//! 改名换不来任何东西，只会让引用断。
//!
//! ⚠️⚠️ **`SECTION_NAME = "perception"` 是渲染进 prompt 的标签名** ——
//! 改它属于**可观测行为变化**（模型看到的东西变了），不是重命名。
//! 别顺手改。
//!
//! ## 它回答什么
//!
//! 「agent 现在处在什么环境里」—— 时间、平台、主机名、**用户是不是在看它**。
//!
//! ⚠️ **不管路径** —— 那是身份锚（`host.rs::whereabouts`）的活，见下「谁已经说过这件事」。
//!
//! 注入点在 `legion-ides` 的 `SensingHook`：`TurnStart` 时把所有 sensor 读一遍，
//! 拼成纯内容后按**块名 `perception`** 注入 system prompt
//! （标签由 ides-core 自动生成，见 [`compose`] 的说明）。
//!
//! ## 为什么是「查询函数」而不是「事件」
//!
//! 因为**不需要记住任何事** —— 时间、平台、主机名都是「此刻的事实」，
//! 每轮重新问一遍就行（μs 级）。
//!
//! ⚠️ 反过来说，**需要记住的**（谁在跑、上次对话多久前）也要走 sensor，
//! 只是它内部持有一个状态源 —— 而不是变成另一套机制。
//!
//! ## ⭐ 三类 sensor（判据：能不能「直接读」）
//!
//! | 类 | 特征 | 实现 | 例子 |
//! |---|---|---|---|
//! | **① 纯查询** | 同步、μs、无状态 | 直接返回 | 时间、平台 |
//! | **② 要缓存** | 慢 / 会失败 / 一辈子不变 | `OnceLock` | hostname（起子进程） |
//! | **③ 外来数据** | 不是「读」，是**别人往里写** | **store + 通道** | 用户注意力（[`ActiveAgentSource`]） |
//!
//! ## ⚠️ 失败怎么办：**跳过 + 留痕**，不是静默，也不是中断
//!
//! 一个 sensor 读失败（比如拿不到时区）**不该让整块感知消失**，
//! 也不该编一个看起来合理的值。
//!
//! ⇒ 那个 key 直接不出现。⚠️ 但**必须 log**（`tracing::warn!`）——
//! 「用户以为它在，其实没有」比「它不在」更糟。
//!
//! ## ⚠️⚠️ 「不知道」和「不在」是两件事 —— 在类型层面先分开
//!
//! [`SessionFocus::Unknown`]（前端还没同步）和 [`SessionFocus::Elsewhere`]
//! （用户在别的 agent 那边）**行为后果完全相反**：
//!
//! | 实际 | 若被当成 Elsewhere |
//! |---|---|
//! | 用户在跟我聊，只是状态没同步 | agent **以为没人在看，就不跟用户说话了** ← 灾难 |
//!
//! ⇒ 判据（老账）：**值层面区分不了的，就在类型层面先分开。**
//!
//! ## ⚠️⚠️ 加 sensor 之前先问：**这件事是不是已经有人说过了？**
//!
//! 2026-10-31 t1 真机实测踩出来的（当时有个 `PathSensor`，报 `$HOME` 和进程 `cwd`）。
//!
//! | 感知给的 | 身份锚给的（`host.rs::whereabouts`） | 后果 |
//! |---|---|---|
//! | `cwd: .../legion`（**进程**从哪启动） | 「你的家」= `spec.workspace`，**bash 的 cwd** | **同名，值完全不同** |
//! | `home: /Users/xxx`（**系统用户**的家） | 「你的本体」= agent profile 目录 | 同名不同义 |
//!
//! ⚠️ 第一条不只是「困惑」，是**安全隐患**：`cwd` 是所有工具的默认目标
//! （`AGENTS.md` §5：`rm -rf *` / `git clean -fdx` 全打在这）。
//! agent 若相信感知里的 cwd，会在**源码目录**里干活。
//!
//! ⭐ 判据：**重复的事实源一定会冲突，而冲突的表现是「agent 行为怪」，很难回溯到这。**
//! 所以要加新 sensor 时，先去看身份锚 / 别的 section 是不是已经说过。
//!
//! ## ⚠️ 顺序即语义：稳定的放前面
//!
//! prompt caching 是**前缀匹配**。哪一行变了，它**之后的全都要重算**。
//!
//! ⇒ 装配顺序 = 输出顺序，**稳定项在前、易变项在后**（见 [`Sensor`] 的说明）。
//! 这里刻意**不做自动排序** —— 那是加机制；顺序由装配方显式决定，一眼看得见。

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use crate::domain::board::HintCounts;
use crate::domain::level::{growth_from_count, GrowthInfo};
use crate::domain::mcp::McpServerStatus;
use crate::domain::todo::TodoListBrief;

/// 一条感知读数：`(key, value)`。
///
/// ⚠️ 为什么是 `Vec<(String, String)>` 而不是一整段 `String`：
///
/// 1. **按行稳定** —— 哪个 sensor 变，只有那几行变（利于缓存）
/// 2. **能按 sensor 粒度开关** —— 将来「这个 agent 不要某类感知」可按 key 过滤
/// 3. **好测** —— 断言 `value == "macos"`，不用 `contains` 猜
pub type Reading = (String, String);

/// 一个感知器。
///
/// ⭐ **实现它通常就是一个查询函数** —— 不要为「感知」发明新概念。
pub trait Sensor: Send + Sync {
    /// 名字 —— 日志 / 测试断言 / 将来按名字开关都用它。
    ///
    /// ⚠️ **必须唯一**（同类判据见 `Hooks::add` 按名字静默覆盖那个坑）。
    fn name(&self) -> &str;

    /// 读一次。
    ///
    /// ⚠️ **不许 panic、不许阻塞太久**。读不到就返回空（调用方会跳过并留痕）。
    fn read(&self) -> Vec<Reading>;
}

// ─────────────────────────── ③ 外来数据：状态源 ───────────────────────────

/// 「用户注意力现在在哪」的**权威状态源**。
///
/// ## 为什么是 trait，不是直接读前端
///
/// 真正的权威在**平台**（Rust）——前端只是显示层。
/// 但这个 crate 不碰 IPC（更不能碰 Tauri），所以只认 trait：
///
/// ```text
/// 前端 selectAgent(id) ──IPC──> 平台写入 ──> impl ActiveAgentSource
///                                                  │
///                                        SessionFocusSensor 读它
/// ```
///
/// ⚠️ **第一步只有内存实现**（[`MemoryActiveAgent`]），IPC 布线是下一轮的事。
/// 这不影响 sensor 的形状 —— 换实现不改契约。
pub trait ActiveAgentSource: Send + Sync {
    /// 当前用户正在看的 agent id。
    ///
    /// ⚠️ **`None` 表示「不知道」，不是「没有」** —— 调用方必须映射成
    /// [`SessionFocus::Unknown`]，绝不能当成「用户不在」。
    fn active_agent_id(&self) -> Option<String>;
}

/// 内存版状态源（第一步用）。
///
/// ⚠️ 生产接线时由 IPC 写入；现在只给测试和将来的壳用。
#[derive(Debug, Default)]
pub struct MemoryActiveAgent {
    inner: RwLock<Option<String>>,
}

impl MemoryActiveAgent {
    pub fn new() -> Self {
        Self::default()
    }

    /// 写「用户现在在看谁」。`None` = 又不知道了（比如窗口失去焦点）。
    pub fn set(&self, agent_id: Option<impl Into<String>>) {
        if let Ok(mut g) = self.inner.write() {
            *g = agent_id.map(Into::into);
        }
    }
}

impl ActiveAgentSource for MemoryActiveAgent {
    fn active_agent_id(&self) -> Option<String> {
        self.inner.read().ok().and_then(|g| g.clone())
    }
}

/// 用户注意力在不在**这个** agent 的会话里。
///
/// ⚠️ 三态，不是布尔。理由见模块文档「不知道 ≠ 不在」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionFocus {
    /// 用户正在看这个 agent 的会话 —— **默认常态**。
    Mine,
    /// 用户在别的 agent 那边 —— ⭐ 这是唯一需要改变行为的。
    Elsewhere,
    /// 不知道（状态源没同步 / 这一版还没布线）。
    Unknown,
}

/// 用户注意力 sensor。
///
/// ## ⭐ 只在 [`SessionFocus::Elsewhere`] 时产出内容
///
/// `Mine` 是**默认常态** —— 对 agent 来说没有信息量，注入只会占 token、还破坏缓存。
///
/// 而 `Elsewhere` 才是「不告诉它就会做错事」的那种：
/// t2 收到邮件时会**对空气输出一堆**，甚至问用户要怎么决策。
///
/// `Unknown` 也**不产出** —— 拿不准的时候不要替 agent 做判断
/// （它按默认行事，也就是正常对话）。
pub struct SessionFocusSensor {
    agent_id: String,
    source: Arc<dyn ActiveAgentSource>,
}

impl SessionFocusSensor {
    pub fn new(agent_id: impl Into<String>, source: Arc<dyn ActiveAgentSource>) -> Self {
        Self {
            agent_id: agent_id.into(),
            source,
        }
    }

    /// 算当前焦点。⚠️ 这是**纯判断**，与 IO 分开 ⇒ 好测。
    pub fn focus(&self) -> SessionFocus {
        match self.source.active_agent_id() {
            // ⚠️⚠️ None 是「不知道」，绝不能落到 Elsewhere
            None => SessionFocus::Unknown,
            Some(id) if id == self.agent_id => SessionFocus::Mine,
            Some(_) => SessionFocus::Elsewhere,
        }
    }
}

impl Sensor for SessionFocusSensor {
    fn name(&self) -> &str {
        "session-focus"
    }

    fn read(&self) -> Vec<Reading> {
        match self.focus() {
            // 常态，不占 token
            SessionFocus::Mine => vec![],
            // 拿不准不替它判断
            SessionFocus::Unknown => vec![],
            SessionFocus::Elsewhere => vec![(
                "session_focus".to_string(),
                // ⚠️⚠️ **只给动作，不给原因**（煊 2026-11-08 拍板，issue #248）。
                //
                // 原文是 `user is in another agent's session (not this one) — ...`。
                // 那句泄露了**平台结构**：「有多个会话 / 用户在房间之间移动」。
                // t1 读了之后长出了存在焦虑（每次干完活都写交接卡）——
                // 因为环境告诉它「有个东西叫 session，用户会在里面走」，
                // 却从没说过「session 结束时你还在不在」。
                //
                // ⭐ 判据：**agent 需要的是「我该做什么」，不是「为什么是这个状态」。**
                // 用户去吃饭 / 看邮件 / 跟别的 agent 聊 —— 动作完全一样：
                // 别提问、干完发通知。既然动作一样，「为什么没在看」就是多余世界观，
                // 而多余的世界观会被拿去建模自己的处境。
                //
                // ⚠️ 这条是 2026-10-31「**不说是谁**」的自然延伸：
                //    既然「别的 agent 是谁」不说，「有别的会话」也不该说 ——
                //    两者是同一类东西（跨房间语义）。
                "user is not watching this conversation right now — don't ask them \
                 questions; finish the work and report via a notification instead."
                    .to_string(),
            )],
        }
    }
}

// ────────────────── ③ 外来数据：用户在场（issue #155）──────────────────
//
// ⚠️⚠️ **与 [`SessionFocus`] 是两根正交的轴，不是一件事的两个精度。**
//
// | 轴 | 回答 | 状态 | 传感器 |
// |---|---|---|---|
// | 在**谁的**会话 | 「用户在我这儿，还是在别的 agent 那边」 | `Mine`/`Elsewhere`/`Unknown` | [`SessionFocusSensor`]（#145） |
// | 在**不在**场 | 「用户还在电脑前吗」 | `Present`/`Away`/`Unknown` | [`UserPresenceSensor`]（#155） |
//
// 用户原话（2026-11-26）：「离开这个状态，目前的作用只有告知 agent 用户 afk 了
// —— 不是在跟别的 agent 聊，而是真的不在场。」**正是这句话把两轴分开的。**
//
// ⇒ 四格都在（在我这儿 + 在场 / 在我这儿 + 走了 / 在别处 + 在场 / 在别处 + 走了），
//    且**每一格都能发生**。合成一个枚举就是把两个自由度压成一个，必然丢信息。
//
// ## ⭐⭐ 一个信号只驱动一个传感器（否则两条路会互相打脸）
//
// 窗口失焦这个事件，**两个传感器都想要**：`SessionFocus` 想把它读成「不知道在看谁」，
// `UserPresence` 想把它读成「人走了」。若两边都接：
//
// ```text
// 用户 Alt-Tab 看一眼浏览器
//   ⇒ session_focus: user is not watching this conversation（#248 那条祈使句）
//   ⇒ user_presence: away
// ```
//
// ⇒ agent 收到**两句话说的是同一件事**，其中一句还让它闭嘴。同一逻辑两个入口必然漂。
//
// **规则（2026-11-26 定）：窗口焦点/可见性只喂 `UserPresence`，
// `set_active_agent(None)` 保持现状不用** —— 失焦时前端不调它，
// `SessionFocus` 继续停在 `Mine`。这样「你在跟我聊、只是眼睛瞟了一眼浏览器」
// 不会被判成「你不知道在看谁」。

/// **用户在场状态**（#155）。
///
/// ⚠️ **三态，不是布尔** —— 同 [`SessionFocus`] 的老账：
/// 「不知道」和「不在」后果相反。拿不准时 agent 该按默认行事（正常对话），
/// 若塌缩成「不在」，一个正在跟用户聊天的人会被它当成空气。
///
/// ⚠️ **也不给 `Idle` 之类的细分**（设计过 `Active`/`Idle` 四态，2026-11-26 砍掉）：
/// 对 agent 来说「在看但没动」和「在看也动了」**动作完全一样**（都别自作主张），
/// 多一个态就多一份要解释的世界观。真正的差别在 `since` 那个时长里，不在状态名里。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserPresence {
    /// 用户在场。⭐ 这是**默认常态** —— 不注入（同 `SessionFocus::Mine` 的理由）。
    Present,
    /// 用户离开了。⭐ 这是唯一需要改变行为的。
    Away,
    /// 不知道（还没同步过 / 通道断）。⚠️ **不是「不在」**，不注入。
    Unknown,
}

/// 一次在场判断的**完整结果** —— 不只是三态，还带着「凭什么」。
///
/// ## 为什么必须带 `manual`（这条是给 agent 的可信度信号）
///
/// 「大概走了」和「用户明确告诉我他走了」**可信度差一个档**，
/// 而这个状态是**拿去做决定的**（用户原话：agent 可以自行决定一些自己能拍板的事）
/// ⇒ 可信度必须可见，否则 agent 无从判断该不该押注。
///
/// 落地就是感知里差一个词：`away (idle 23m)` vs `away (set manually)`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresenceSnapshot {
    pub presence: UserPresence,
    /// 离开是怎么来的（只在 `Away` 时有意义）。
    pub manual: bool,
    /// 距最后一次交互多久（只在 `Away` 推断出来的时有值）。
    ///
    /// ⚠️ 手动离开时是 `None` —— 手动设的「离开」**没有起点**，
    /// 编一个「多久」出来就是撒谎。
    pub since: Option<std::time::Duration>,
}

impl PresenceSnapshot {
    fn present() -> Self {
        Self {
            presence: UserPresence::Present,
            manual: false,
            since: None,
        }
    }
    fn unknown() -> Self {
        Self {
            presence: UserPresence::Unknown,
            manual: false,
            since: None,
        }
    }
}

/// 「用户在场状态」的**权威状态源**。
///
/// 形状同 [`ActiveAgentSource`]（③ 类：不是「读」，是别人往里写），
/// 但**接口宽得多** —— 因为它要回答的不是一个 id，而是一个**带时长的判断**。
///
/// ⚠️ 判断（多少算久）留在 core（[`evaluate_presence`]，纯函数好测），
/// 实现只管**存事实**（时间戳、可见性、手动标记）。
pub trait UserPresenceSource: Send + Sync {
    /// 此刻的在场判断。
    fn snapshot(&self) -> PresenceSnapshot;
}

/// ⭐ **纯判断**：把「事实」换算成「结论」。
///
/// ## 为什么单独抽成自由函数
///
/// 这样 12 条规则可以**不设时钟、不碰锁**就测掉（传 `now` 进来）。
/// 放进 impl 就只能 `MemoryUserPresence::new()` + `sleep` 着测 —— 那种测试会 flaky，
/// 而且测的其实是「机器快不快」。
///
/// ## 规则（顺序即优先级）
///
/// | # | 条件 | 结论 | 为什么这个优先级 |
/// |---|---|---|---|
/// | 1 | `manual_away` | `Away{manual}` | 人的明说 > 一切推断 |
/// | 2 | `visible == Some(false)` | `Away{inferred}` | 看不见就是走了，**不用等超时** |
/// | 3 | `last_activity == None` | `Unknown` | 还没收到过信号 ⇒ 不知道，**绝不能当 Away** |
/// | 4 | `now - last >= threshold` | `Away{inferred, since}` | 正常的超时推断 |
/// | 5 | 其他 | `Present` | 默认常态 |
///
/// ⚠️ 第 2 条的 `since` 若拿不到 `last_activity` 就是 `None` —— 如实的「不知道多久」。
pub fn evaluate_presence(
    now: std::time::Instant,
    last_activity: Option<std::time::Instant>,
    visible: Option<bool>,
    manual_away: bool,
    threshold: std::time::Duration,
) -> PresenceSnapshot {
    // 1. 人明说的，最权威。
    if manual_away {
        return PresenceSnapshot {
            presence: UserPresence::Away,
            manual: true,
            since: None,
        };
    }

    let idle = last_activity.map(|t| now.saturating_duration_since(t));

    // 2. 窗口不可见 ⇒ 立刻 Away，不等阈值。
    //    ⚠️ 用 `idle` 而不是编一个 0 —— 刚切走那一刻 `since` 就该是真实的空转时长。
    if visible == Some(false) {
        return PresenceSnapshot {
            presence: UserPresence::Away,
            manual: false,
            since: idle,
        };
    }

    // 3. 一次信号都没收到过 ⇒ 不知道。
    //    ⚠️⚠️ 这条必须排在 4 前面：`None` 若落到超时判断里，
    //    `now - None` 只能编，编出来就是假的「离开」。
    let Some(idle) = idle else {
        return PresenceSnapshot::unknown();
    };

    // 4. 超时推断。
    if idle >= threshold {
        return PresenceSnapshot {
            presence: UserPresence::Away,
            manual: false,
            since: Some(idle),
        };
    }

    // 5. 默认常态。
    PresenceSnapshot::present()
}

/// 内存版状态源 —— **生产就用它**（同 [`MemoryActiveAgent`]，这里没有第二版）。
///
/// ## 三格状态，一格都不许省
///
/// | 字段 | `None` 的意思 | 谁写 |
/// |---|---|---|
/// | `last_activity` | 还没收到过任何交互 | 前端 DOM 事件（节流后 `report_activity`） |
/// | `visible` | 不知道（前端还没报过可见性） | 前端 `visibilitychange` |
/// | `manual_away` | 用户没设过（≠ 设成了「在场」） | 左下角菜单 |
///
/// ⚠️ **`visible` 为什么是 `Option<bool>` 而不是 `bool`**：
/// 默认 `true` 是猜（没证据），默认 `false` 会让刚启动的 app 一上来就「用户不在」。
/// 不知道就存 `None`，由 `evaluate_presence` 落到 `Unknown`。
#[derive(Debug)]
pub struct MemoryUserPresence {
    inner: RwLock<PresenceState>,
}

#[derive(Debug)]
struct PresenceState {
    last_activity: Option<std::time::Instant>,
    visible: Option<bool>,
    manual_away: bool,
    threshold: std::time::Duration,
}

/// 默认阈值：10 分钟。
///
/// ⭐ 取 10 分钟的理由**不是**「跟 Slack 一样」（那是事后找的同类项），
/// 是**错的代价不对称**：
///
/// | 错法 | 后果 | 代价 |
/// |---|---|---|
/// | 误判「不在」（人其实在） | agent 自作主张，做了用户不想做的事 | **高** |
/// | 漏判「不在」（人真走了） | agent 白等一轮，多问一句 | **低** |
///
/// ⇒ 阈值该往长里取。2 分钟能过、但会频繁误伤「读长文/看代码」这种真实场景。
pub const DEFAULT_IDLE_THRESHOLD_SECS: u64 = 600;

/// 阈值的硬边界 —— 设置页滑块的上下限。
///
/// ⚠️ **下限 10 秒不是为了用户体验，是为了能验**：默认 600 秒的话，
/// 要看到「离开」得干等十分钟，验收根本走不动（2026-11-26 煊：「不然我前端没法验收」）。
pub const MIN_IDLE_THRESHOLD_SECS: u64 = 10;
/// 上限 30 分钟：再长就等于关掉这个功能，不如让它可关（
/// 但「关」是另一个功能，这版不给）。
pub const MAX_IDLE_THRESHOLD_SECS: u64 = 1800;

impl Default for MemoryUserPresence {
    fn default() -> Self {
        Self {
            inner: RwLock::new(PresenceState {
                last_activity: None,
                visible: None,
                manual_away: false,
                threshold: std::time::Duration::from_secs(DEFAULT_IDLE_THRESHOLD_SECS),
            }),
        }
    }
}

impl MemoryUserPresence {
    pub fn new() -> Self {
        Self::default()
    }

    /// 前端报「用户刚有真实交互」⇒ 刷新时间戳。
    ///
    /// ⚠️ **不动 `manual_away`**（2026-11-26 煊拍板：手动离开要「按 Slack 那样」留着，
    /// 直到用户自己切回「在场」）。
    ///
    /// ## 这条跟我自己的建议相反，记在这里免得下一个人「修」回去
    ///
    /// 我当时的理由是：「legion 的收件人是 agent，agent 不会来问你到底在不在，
    /// 挂着跟事实相反的状态会让它拿错信息去决策，比没有更坏」⇒ 建议交互时自动撤销。
    ///
    /// **煊否了，按 Slack 的语义**：手动状态是人的明说，不该被系统猜回去。
    /// 这个否决有道理 —— 我漏了一种真实场景：用户设「离开」之后**用鼠标滚屏看日志**，
    /// 那也是交互，若自动撤销就会把「我走了」这句话悄悄收回，而用户根本没打算回来。
    ///
    /// ⚠️ 所以：**要改成自动撤销，先问煊**，别当 bug 修。
    pub fn report_activity(&self) {
        if let Ok(mut g) = self.inner.write() {
            g.last_activity = Some(std::time::Instant::now());
        }
    }

    /// 前端报窗口可见性。
    ///
    /// ⚠️ `None` = 「又说不上来了」（比如 webview 重建），不是 `false`。
    pub fn set_visible(&self, visible: Option<bool>) {
        if let Ok(mut g) = self.inner.write() {
            g.visible = visible;
        }
    }

    /// 用户从菜单里选「离开 / 在场」。
    ///
    /// ⚠️ 传 `true` **同时**把 `last_activity` 清成 `None`？**不。**
    /// 清掉会让「切回在场」之后立刻变成 `Unknown` 而不是 `Present`，
    /// 用户会看到一个刚点完就「不知道」的怪界面。保留时间戳即可，
    /// 因为 `manual_away` 优先级更高，压得住它。
    pub fn set_manual_away(&self, away: bool) {
        if let Ok(mut g) = self.inner.write() {
            g.manual_away = away;
        }
    }

    /// 改阈值（设置页滑块）。**已经是钳制过的值**（见 [`clamp_threshold_secs`]）。
    pub fn set_threshold_secs(&self, secs: u64) {
        if let Ok(mut g) = self.inner.write() {
            g.threshold = std::time::Duration::from_secs(secs);
        }
    }

    /// 此刻的阈值（设置页显示「当前」用）。
    pub fn threshold_secs(&self) -> u64 {
        self.inner
            .read()
            .map(|g| g.threshold.as_secs())
            .unwrap_or(DEFAULT_IDLE_THRESHOLD_SECS)
    }

    /// 手动标记（左下角菜单要画勾）。
    pub fn manual_away(&self) -> bool {
        self.inner.read().map(|g| g.manual_away).unwrap_or(false)
    }
}

/// ⭐ **阈值钳制**（纯函数）：垃圾值归默认，不报错。
///
/// 同 [`crate::preferences::normalize_submit_mode`] 的判据：
/// **设置读不到就用默认，别让界面因此打不开**。
/// 但这里多一条：**超出上下限的钳到边界**，而不是归默认 ——
/// 用户把滑块拖到底想要的就是「尽快」，不是「回到 10 分钟」。
pub fn clamp_threshold_secs(raw: u64) -> u64 {
    raw.clamp(MIN_IDLE_THRESHOLD_SECS, MAX_IDLE_THRESHOLD_SECS)
}

impl UserPresenceSource for MemoryUserPresence {
    fn snapshot(&self) -> PresenceSnapshot {
        match self.inner.read() {
            Ok(g) => evaluate_presence(
                std::time::Instant::now(),
                g.last_activity,
                g.visible,
                g.manual_away,
                g.threshold,
            ),
            // ⚠️ 锁中毒 ⇒ 「不知道」，不是「不在」。同 SessionFocus 那条老账。
            Err(_) => PresenceSnapshot::unknown(),
        }
    }
}

/// 用户在场 sensor。
///
/// ## ⭐ 只在**确定离开**时产出内容
///
/// 同 [`SessionFocusSensor`] 的铁律：`Present` 是常态（不注入）、`Unknown` 拿不准（不注入）。
/// ⇒ **零 token 成本**：用户一直在的时候，感知块里一个字都不多。
///
/// ## ⚠️⚠️ 口吻跟 [`SessionFocusSensor`] 不同，这是故意的
///
/// `SessionFocus` 注入的是**祈使句**（`don't ask them questions; finish the work and
/// report via a notification instead` —— #248 煊拍板）。
///
/// 这条注入的是**陈述句 + 原始时长**（`user: away (idle 23m)`），不写「所以你该干什么」。
///
/// 理由（2026-11-26 煊）：「我们目前只做状态感知，不做『用户离开后 agent 可以做什么』这个规矩。
/// **规矩是一个单独的功能**，用来给用户定义类似 AGENTS.md 的东西。」
///
/// ⇒ 规矩若写死在 sensor 里，它会变成一条**藏起来的、用户改不了的**规则 ——
/// 而那正是将来那个功能的活。这里只给事实。
pub struct UserPresenceSensor {
    source: Arc<dyn UserPresenceSource>,
}

impl UserPresenceSensor {
    pub fn new(source: Arc<dyn UserPresenceSource>) -> Self {
        Self { source }
    }

    pub fn snapshot(&self) -> PresenceSnapshot {
        self.source.snapshot()
    }
}

/// ⭐ 时长分档（纯函数）—— `away (idle 23m)` 里的那个 `23m`。
///
/// ## 为什么分档而不是报精确秒数
///
/// 1. **信息量**：「23 分 41 秒」和「23 分」对 agent 的决策**毫无差别**（都是「走了」）。
/// 2. **稳定性**：精确数每秒都在变 —— 虽然 tail 不破坏 system 缓存（见 `sensing_hook` 文档），
///    但让 agent 看到一个小数一直在跳，会诱使它把注意力放到「时间」上。
///
/// 档位取粗粒度：`<1m` / `1-5m` / `5-30m` / `>30m`。**跨档才变**，一轮之内恒稳定。
pub fn format_idle(d: std::time::Duration) -> String {
    let secs = d.as_secs();
    if secs < 60 {
        "<1m".to_string()
    } else if secs < 300 {
        "1-5m".to_string()
    } else if secs < 1800 {
        "5-30m".to_string()
    } else {
        ">30m".to_string()
    }
}

impl Sensor for UserPresenceSensor {
    fn name(&self) -> &str {
        "user-presence"
    }

    fn read(&self) -> Vec<Reading> {
        let snap = self.snapshot();
        match snap.presence {
            // 常态 / 拿不准 —— 都不占 token
            UserPresence::Present | UserPresence::Unknown => vec![],
            UserPresence::Away => {
                let value = if snap.manual {
                    // 人明说的 —— 不给时长（手动离开没有起点，编了就是撒谎）
                    "away (set manually)".to_string()
                } else {
                    match snap.since {
                        Some(d) => format!("away (idle {})", format_idle(d)),
                        // 可见性丢了但不知道多久 —— 如实只说「走了」
                        None => "away".to_string(),
                    }
                };
                vec![("user_presence".to_string(), value)]
            }
        }
    }
}

// ─────────────────── ③ 外来数据：MCP 清单（issue #173）───────────────────

/// 「这个 agent 拥有哪些 MCP server、各自什么状态」的**权威来源**。
///
/// ## 为什么是 trait（同 [`ActiveAgentSource`] 的理由）
///
/// 注册表 `McpRegistry` 和启动器 `McpManager` 分别住在 **`legion-ides`**（适配层）
/// 和本 crate，而这个 sensor 想放在 core 好单测 —— 但 core **不许反向依赖 ides**
/// （方向反了就废）。
///
/// ⇒ core 只认 trait，ides 提供实现：
///
/// ```text
/// legion-ides: McpRegistry + McpManager ──impl──> McpInventorySource
///                                                        │
///                                          McpSensor 读它（core，好单测）
/// ```
pub trait McpInventorySource: Send + Sync {
    /// 这个 agent **拥有**哪些 server（id + 状态）。
    ///
    /// ⚠️ **顺序必须稳定**（按 id 排序）。prompt caching 是前缀匹配，
    /// 每次顺序不同会让整块感知每轮都变 —— 那比不注入还糟。
    fn inventory(&self, agent_id: &str) -> Vec<McpEntry>;

    /// ⚠️ 默认实现返回空 + 不 log —— 让它能当测试替身用而不刷屏。
    fn name(&self) -> &str {
        "mcp-inventory"
    }
}

/// 一个 server 在 HUD 里的样子 —— **只够渲染，不含能力面**。
///
/// ⚠️ 为什么不直接传 [`McpServerStatus`]：`Ready` 带着整个 `ServerCapability`
/// （含 `Vec<ToolDescriptor>`），拷到感知层是纯浪费 —— HUD 只要「几个工具」这个数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpEntry {
    /// server id（= 注册表里的 key，也是将来的文件名）
    pub id: String,
    pub state: McpState,
    /// ⭐ 这个 server 的工具有**几个在“我”身上**（0 = 没挂）。
    ///
    /// ## 为什么 HUD 必须带这个数
    ///
    /// 只有 `state` 时，`stopped` 会被读成「**这东西不能用**」——
    /// 实际语义是「还没人让它跑」。实测代价：一整天 13 个工具零使用，
    /// 全程绕道去 bash + curl。
    ///
    /// 带上 `attach` 之后，同一行变成
    /// `gitea (ready, 13 tools, 0 attach)` ——
    /// **“不是不能用，是你没挂”**，两个意思彻底分开。
    ///
    /// ⚠️ 将来 `attach` 支持工具级 glob 后，这个数就不再是 0 或全量，
    ///    而是“挂了几项”——所以一开始就存**数目**，不存 `bool`。
    pub attached: usize,

    /// ⭐ **这个 server 是干嘛的**（`serverInfo.description`，2025-11-25 起可选）。
    ///
    /// ## 为什么 HUD 必须带它（#315 的全部目的）
    ///
    /// 只有 id 时 agent 看到 `stopwatch (3 tools, 0 attach)` ——
    /// **它不知道 `stopwatch` 是干嘛的**，自然不会去 attach。
    ///
    /// 带上：`stopwatch "秒表：开始/停止/读秒" (3 tools, 0 attach)` ⇒ 一眼知道该不该用。
    ///
    /// ⚠️ **不可信输入**（server 自己说的）：只用于显示，绝不进决策。
    /// ⚠️ 只有 `Ready` 时才有（没握手拿不到 `serverInfo`）—— 这是如实，不是失败。
    pub description: Option<String>,

    /// ⭐ **server 自报的短标题**（`serverInfo.title`，2025-11-25）。
    ///
    /// ## 为什么单独存，不在投影时合并进 `description`
    ///
    /// 两者是**不同字段说的不同话**：
    /// - `description` = 一篇介绍（stopwatch：33 字符）
    /// - `title` = 名字的副标题（magpie：`"Magpie MCP hub"`，14 字符）
    ///
    /// 2026-11-10 t1 实测：**真实生态里 `title` 填得比 `description` 多**
    /// （magpie 有 title、无 description；gitea 两个都没）。
    ///
    /// ⇒ `McpEntry` **如实**分开存（这里不加工），
    ///    fallback 的取值优先序是**显示层**的事，在 `McpSensor::read` 里做。
    pub title: Option<String>,

    /// ⭐⭐ **归属层**：这个 server 是谁的（#444 阶段 4 的态势部分）。
    ///
    /// ```text
    /// None        → 公共（客厅），谁都能挂
    /// Some("t1")  → t1 的私人 server，别人挂不上
    /// ```
    ///
    /// # ⚠️ 为什么态势里必须有它
    ///
    /// id 有了不等于不混乱。假设 t1 看到三行：
    ///
    /// ```text
    /// - gitea           (公共?)      ← 分不清
    /// - t1.gitea-mcp    (我的?)      ← 分不清
    /// - t2.gitea-mcp    (别人的?)    ← 看不出我挂不上
    /// ```
    ///
    /// **id 能看见了，但「谁的」看不见** ⇒ 还是要靠前缀猜。
    ///
    /// ⭐ 而 `list` 已经分了 `public` / `mine` / `others` 三段 ——
    /// **态势不能跟它不一致**，否则同一件事两个出口两个说法。
    ///
    /// # ⚠️ 显示时机（HUD 每轮付钱）
    ///
    /// **只在非公共时显示**。公共是常态，给它加「(公共)」等于每轮白付两个字符 ×
    /// 每个公共 server × 每一轮。
    pub owner: Option<String>,

    /// ⭐⭐ **这个 server 有哪些工具**（名字 + 一行说明），只用于**小 server 在感知里直达**。
    ///
    /// ## 为什么 HUD 要带工具名（#563）
    ///
    /// 只有 server 名时，agent 看到 `ade.volcengine-search (1 tool, 1 attach)` ——
    /// 它知道「这里有个东西」，但**不知道该调什么**。于是：
    ///
    /// ```text
    /// 需要网页搜索 → 感知里只说「有 1 tool」→ 不知道叫 web_search
    ///              → 只能 attach 或 action=list 再问一次（多一段）
    ///              → 或者干脆绕道 bash / curl（实测就是这么绕的）
    /// ```
    ///
    /// 带上工具名之后，**感知本身就是索引** ⇒ 不需要 discovery，
    /// 也不需要先 attach 才能知道调什么。这是「感知即索引」那条设计的落点。
    ///
    /// ## ⚠️ 只给小 server 带（见 [`MAX_TOOLS_INLINE`]）
    ///
    /// 工具多的时候（gitea 54 个）列全了就变成噪音，反而把真信号淹了。
    /// 那时只报数量，需要时走 `legion_mcp action=list`。
    ///
    /// ## ⚠️ 不可信输入
    ///
    /// 名字和说明都是 server 自己报的（同 `description` / `title`）——
    /// 只用于显示，绝不进决策。
    pub tools: Vec<ToolBrief>,
}

/// **一个工具的简要信息**（#563）—— 只够「让人知道该调什么」，不带 schema。
///
/// ## ⚠️ 为什么不直接用 [`crate::domain::agent::ToolDescriptor`]
///
/// 那个带着 `input_schema: Option<serde_json::Value>`（完整 JSON Schema）
/// 和 `icons` / `ui` 等一堆显示用字段。拷进感知层是纯浪费 ——
/// 感知**每轮都要付 token**，而这里只要两样：「叫什么」和「干嘛的」。
///
/// ⚠️ schema 到底占多少，**不要去猜** —— legion 已经能量了：
/// `domain::mcp::McpCost::probe` 会逐工具算出 name / description / schema
/// 三段的 `*_tokens_est`（挂在 `ServerCapability` 上）。要数字就去读它，
/// 别在注释里写一个没量过的值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolBrief {
    /// 工具名（要能直接写进 tool call，**逐字原样**，不改大小写）。
    pub name: String,
    /// 一行用途（server 自报的 `description`，会被压成一行并截断）。
    pub description: Option<String>,
}

/// **感知里最多列几个工具名**（超过就只报数量）。
///
/// ## 这个数怎么定的
///
/// 没有实测数据，是按**可算的字符预算**定的，不假装量过：
///
/// | 工具数 | 每工具约 | 合计约 |
/// |---|---|---|
/// | 1~3 | 名字 ~20 字符 + 说明 ~80 字符 | 100~300 字符 |
/// | 5 | 同上 | ~500 字符 |
/// | 54（gitea） | 同上 | ~5400 字符 |
///
/// ⇒ 5 个大概是「一屏里还能看完、又不会淹没后面的行」的拐点。
/// 往上一档（一个 server 几十个工具）继续列就变成噪音了。
///
/// ⚠️ 这只是**上限**，不是目标：工具多的 server（gitea 54 个）仍然只报数量。
/// ⚠️ 真要知道 token，就用 `McpCost::probe` 算 —— 别信任何拍出来的数。
pub const MAX_TOOLS_INLINE: usize = 5;

/// **未挂载时的提醒** —— 抽成常量，不写死在 `read` 里。
///
/// ## 为什么要抽出来
///
/// 它出现在列表输出的尾部，**测试会断言它**（“必须说同轮生效”）。
/// 写死两处就意味着：以后改措辞时，测试会一次假红（措辞变了）——
/// 而测试真正该守的是「**有没有说同轮生效**」这件事，不是字面。
/// 常量一道，改措辞就只改这一行，测试继续守着语义。
const UNMOUNTED_HINT: &str = "\n\nTools need `legion-mcp action=attach` first \
     — attaching takes effect immediately, in this same turn.";

/// server 的连接状态 —— ⚠️ 这是 [`McpServerStatus`] 的**投影**，不是第二个事实源。
///
/// [`McpState::from_status`] 是**唯一映射点**，而且 `match` 是穷尽的：
/// `McpServerStatus` 将来加新变体时，这里**编译不过** —— 结构挡错，
/// 不靠「记得改」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpState {
    /// 起来了、握手完了。`tools` = 这个 server 贡献了几个工具。
    Ready { tools: usize },
    /// 注册了但没起（还没 `start`，或已经 `shutdown`）。
    Stopped,
    /// 起不来 / 中途挂了。`why` 是 server 给的原话，**不加工**。
    ///
    /// ⚠️ `auth` 是同一件事实的**结构化那一半**，与 [`McpServerStatus::Failed`]
    ///    的 `auth` 是**同一句真话的两个出口**（那个类型丢过，这里不许再丢）。
    Failed {
        why: String,
        /// 挂了的原因里是不是「要登录」、入口在哪。
        ///
        /// ⚠️ 文案仍然是 `failed: {why}`（这单不改措辞），但 agent 能靠
        ///    类型判「要登录」而不是 `why.contains("登录")`。
        auth: Option<crate::domain::mcp::AuthChallenge>,
    },
}

impl McpState {
    /// 从连接状态投影。⚠️ **唯一映射点**（见类型文档）。
    pub fn from_status(status: &McpServerStatus) -> Self {
        match status {
            McpServerStatus::Stopped => Self::Stopped,
            McpServerStatus::Ready(cap) => Self::Ready {
                tools: cap.tools.len(),
            },
            McpServerStatus::Failed { why, auth } => Self::Failed {
                why: why.clone(),
                auth: auth.clone(),
            },
        }
    }

    /// 挂了的时候，**实际挂上去几个工具** = server 的工具数。
    ///
    /// 没起 / 起不来 ⇒ 0（一个也没拿到，不是“挂了就能用”）。
    ///
    /// ⚠️ 这是个**纯函数**，刻意放在 core：`McpManager` 没有办法从
    /// 外部注入 `Ready` 状态，放在 `legion-ides` 里这条分支就测不到。
    pub fn attached_count(&self) -> usize {
        match self {
            Self::Ready { tools } => *tools,
            _ => 0,
        }
    }

    /// 渲染成 HUD 里的那串（**英文** —— HUD 是纯数据仪表盘）。
    ///
    /// `attached` = 这个 server 的工具有几个在我身上（见 [`McpEntry::attached`]）。
    ///
    /// ## ⚠️⭐ **不报任何「状态」**（2026-11-09 晚，煊定）
    ///
    /// > 「stopped 多余，suspend 也多余。mcp server 本身就不吃多少内存，
    /// > 平时也不会空转。agent 其实懂这套原语的，他们但是被 stopped 劝退了。
    /// > 去掉这个 status 可能更好，不用告诉 agent 状态了。
    /// > **因为状态不是 agent 要考虑的，而是 mcp-manager / legion 要考虑的。**」
    ///
    /// ⇒ 「进程在不在 / 健不健康 / 要不要重启」是**平台域**的事（#314 §2.2）。
    /// agent 只需要知道两件：
    ///
    /// 1. **这 server 有几个工具**（值不值得 attach）
    /// 2. **我挂了几个**（我现在有没有）
    ///
    /// 实测支撑：`gitea-mcp` 11.8 MB、火山 `uvx` 36.9 MB，CPU 都是 0% ——
    /// 为了省这点东西造 suspend/restore 状态机，不划算。
    ///
    /// ## ⚠️ 但 `failed` 保留
    ///
    /// 它不是「状态」，是「**这个 server 现在拿不到工具，因为……**」。
    /// 去掉它，agent 看到 `(0 tools)` 会以为是空 server，而不是坏了。
    /// 那就是又一次「你以为有、其实没有」。
    ///
    /// 见 #314 §2.1 / §5.5。
    fn render(&self, attached: usize) -> String {
        match self {
            Self::Ready { tools } => {
                let unit = if *tools == 1 { "tool" } else { "tools" };
                format!("{tools} {unit}, {attached} attach")
            }
            // ⚠️ 没起来时**不知道**有几个工具（不 hold 就没有 `tools/list`），
            //    所以不报数字 —— 编一个比不报更坑。
            //    ⚠️ 但也**不报「停了」** —— 那是平台域的事。
            Self::Stopped => format!("{attached} attach"),
            // ⚠️ `auth` 暂不进这条文案 —— 改措辞会改动 agent 看到的文本，
            //    那是另一件事。但 `why` 里那段人话会随 `transport.rs` 一起修正
            //    （不再说「只能手动填 headers」）。
            Self::Failed { why, .. } => format!("failed: {why}"),
        }
    }
}

/// MCP 挂载态势（issue #173）——「我身上挂了哪些 MCP、它们现在什么状态」。
///
/// ## ⚠️ 这**不是** `tools` 数组的重复
///
/// agent 数一下 schema 就知道自己有哪些工具。但它**看不见**这三件事：
///
/// | 看不见什么 | 这里体现 |
/// |---|---|
/// | 有哪些 server **存在** | 清单本身（schema 里没有「不存在的工具」） |
/// | 单个 server 贡献了**几个**工具 | `ready, 13 tools` |
/// | **这些工具有几个在我身上** | `…, 0 attach` |
/// | 注册了但**起不来** | `failed: <why>` |
///
/// ⭐ 第四条最要紧：**agent 不知道自己缺什么，就不会去要。**
///
/// ⭐⭐ 第三条是 2026-11-09 补的（煊）：没有它，`stopped` 会被读成
/// 「这东西不能用」，而实际语义是「还没人让它跑」——实测代价是一整天
/// 13 个工具零使用，全程绕道 bash + curl。`0 attach` 把两个意思分开了。
///
/// ## ⚠️ 一个 MCP 都没有 ⇒ 不注入
///
/// 跟 [`SessionFocus::Mine`] 同一个判据：**默认常态对 agent 没有信息量**，
/// 注入只会占 token、还破坏缓存。
/// ⭐ **把 server 自报的 description 压成「HUD 里能安全显示的一行」**。
///
/// # 为什么必须处理，不能直接塞
///
/// 三条都是**真的会坏事**的：
///
/// | 情况 | 不处理的后果 |
/// |---|---|
/// | 里面有换行 | 一条 server 变成多行 ⇒ **HUD 的行结构被破坏** |
/// | 超长（几百字） | 一条 description 吃掉整个 HUD 的 token 预算 |
/// | 特殊字符（`\n` `\t` 转义） | 同上，看起来还行实际把排版搞乱 |
///
/// ⚠️ **行结构不是审美问题**：HUD 的整个设计就是「按行稳定 ⇒ prompt cache
/// 只重算变化的那几行」。让不可信文本插进换行，等于把缓存命中率交给 server 决定。
///
/// 截断长度取 **80 字符**：够表达「我是干嘛的」，又不至于把别的行挤掉。
/// 超了用 `…` 收尾（**明确显示被截断了**，而不是悄悄砍掉让人以为原文就那样）。
fn sanitize_for_hud(raw: &str) -> String {
    sanitize_one_line(raw, 80)
}

/// 工具说明压成一行 —— **比 server 说明更短**。
///
/// server 说明一条一行，80 字符不痛；工具说明可能一行里挤 5 个，
/// 再给 80 字符就把「叫什么」这个真信号淹了。
fn sanitize_tool_desc(raw: &str) -> String {
    sanitize_one_line(raw, 60)
}

/// 把任意 server 自报的文本压成「一行 + 最长 `max` 字符」。
fn sanitize_one_line(raw: &str, max: usize) -> String {
    // 先把所有空白（含换行 / tab）压成单个空格 —— 保证它**一定是一行**
    let one_line: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= max {
        return one_line;
    }
    let head: String = one_line.chars().take(max).collect();
    format!("{head}…")
}

/// 把任意文本压成**一行**但**不截断**。
///
/// ## ⚠️⚠️ 别拿 `sanitize_for_hud` 替代
///
/// 它就是 `sanitize_one_line(raw, 80)` —— **自带 80 字符上限**。
/// 2026-11-22 我第一版就是那么写的，而煊拍板的是「不截断」（原话：「吃不了多少」）。
/// 实测 43 本里首句超 80 字的 **8 本**，最长的 `gitea-pr-loop` 是 **322 字符**
/// —— 用 `sanitize_for_hud` 会静静砍掉 75%。
///
/// ## 为什么不设上限
///
/// 「按字数硬截断会切出断头句」这条已经实测过（截 60 字省 27%，换一堆残句）。
/// 43 本全量渲染总共 4237 字符，不值得为它加一条会悄悄吃掉内容的规则。
///
/// ⚠️ 风险要说清：装一本首句极长的 skill，这一行就会很长。
/// 但那是**看得见**的长（agent 读到全部、用户也看得见），
/// 比**看不见的截断**好 —— 后者会让 agent 以为那本就是讲到这里为止。
fn collapse_to_one_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 把一个 server 的工具列成感知里的续行（**小 server 才列**）。
///
/// 返回空 `Vec` 表示「不列」—— 两种原因，都是故意的：
///
/// | 情况 | 为什么不列 |
/// |---|---|
/// | `tools` 为空 | 没握手 / 拿不到 `tools/list` ⇒ **编一个比不报更坑** |
/// | 超过 [`MAX_TOOLS_INLINE`] | 列全就成噪音（gitea 54 个）⇒ 只报数量 |
///
/// ⚠️ **抽成纯函数**是为了能单独测「什么情况下不列」—— 那个分支比值格式重要得多。
fn tool_lines(tools: &[ToolBrief]) -> Vec<String> {
    if tools.is_empty() || tools.len() > MAX_TOOLS_INLINE {
        return Vec::new();
    }
    tools
        .iter()
        .map(|t| {
            let desc = t
                .description
                .as_deref()
                .map(sanitize_tool_desc)
                .filter(|d| !d.is_empty())
                .map(|d| format!("「{d}」"))
                .unwrap_or_default();
            // ⚠️ 名字**逐字原样**，不 sanitize —— 它要能直接写进 tool call，
            //    大小写和分隔符改一个字符就是另一个工具（或不存在）。
            format!("\n      · {}{}", t.name, desc)
        })
        .collect()
}

pub struct McpSensor {
    agent_id: String,
    source: Arc<dyn McpInventorySource>,
}

impl McpSensor {
    pub fn new(agent_id: impl Into<String>, source: Arc<dyn McpInventorySource>) -> Self {
        Self {
            agent_id: agent_id.into(),
            source,
        }
    }
}

impl Sensor for McpSensor {
    fn name(&self) -> &str {
        "mcp"
    }

    fn read(&self) -> Vec<Reading> {
        let entries = self.source.inventory(&self.agent_id);

        // 常态：一个都没有 ⇒ 一个字都不注入
        if entries.is_empty() {
            return vec![];
        }

        // 每 server 一行：`  - id "用途" (3 tools, 0 attach)`
        let mut body = String::new();
        for e in &entries {
            // ⭐ 取值优先序：**description → title → 什么都不显示**
            //
            // ⚠️ 为什么不是「只用 description」：2026-11-10 实测真实 server ——
            //    magpie 填了 `serverInfo.title` 但 `description` 是空的。
            //    只认 description = 丢掉那个更容易拿到的字段（见 `McpEntry::title`）。
            //
            // ⚠️ `sanitize_for_hud` 可能把整段压成空串（全是空白）⇒ 也退到下一个。
            let desc = [e.description.as_deref(), e.title.as_deref()]
                .into_iter()
                .flatten()
                .map(sanitize_for_hud)
                .find(|d| !d.is_empty())
                .map(|d| format!(" \"{d}\""))
                .unwrap_or_default();
            // ⭐ **归属标记**（#444）—— 只在**非公共**时加
            //
            // ## 为什么必须加
            //
            // `list` 已经分了 public / mine / others 三段，但态势只有 id：
            //
            // ```text
            // - gitea          ← 公共？还是别人的？
            // - t1.gitea-mcp   ← 我的？还是我挂不上的？
            // ```
            //
            // **id 能看见了，但「谁的」看不见** ⇒ 还是要靠前缀猜。
            // 而「靠名字猜归属」正是 2026-11-13 那起覆盖事故的成因。
            //
            // ## 为什么只给非公共的加
            //
            // HUD **每轮都付钱**。公共是常态（大多数 server 都是公共的），
            // 给它加「(公共)」= 每轮白付 4 个字符 × N 个 server × 轮数。
            // ⇒ **沉默的才是默认值**：不标 = 公共，标了 = 某人的。
            //
            // ## 两种读法
            //
            // | 谁在看 | 这行的意思 |
            // |---|---|
            // | **别人** | 「这是 t2 的，我挂不上」 |
            // | **本人** | 「这是我的」 |
            //
            // ⇒ 措辞不带人称代词（不是「你的」也不是「别人的」），
            //   因为同一行会被两个 agent 看到，而它俩的理解不同。
            let owner_tag = match e.owner.as_deref() {
                None => String::new(),
                Some(o) => format!(" [{o}]"),
            };
            body.push_str(&format!(
                "\n  - {}{}{} ({})",
                e.id,
                owner_tag,
                desc,
                e.state.render(e.attached)
            ));
            // ⭐ 小 server 直接把工具名录在后面（感知即索引，见 `McpEntry::tools`）
            //
            // ⚠️ 放在 server 行的**下一行**、缩进 6 格，而不是拼在同一行：
            //    一行里既放 server 又放工具，server 名一长就换行错位了。
            for line in tool_lines(&e.tools) {
                body.push_str(&line);
            }
        }

        // ⚠️ **只有存在「没挂的」才给那句提示** ——
        //    全挂上了就没人需要它（省 token，也少一处每轮都变的内容）。
        // ⚠️ 这句必须说「**挂了就能用、同轮生效**」（#563）：
        //    早先只说 "use list / attach"，没交代后果 ⇒ agent 把 `0 attach`
        //    读成「这条路这一轮走不通」，绕道 bash / curl（实测代价见 `McpEntry::attached`）。
        if entries.iter().any(|e| e.attached == 0) {
            body.push_str(UNMOUNTED_HINT);
        }

        // ⚠️ 单 key、多行值。**不拆成每 server 一个 key**：
        //    那会让 key 集合随 MCP 数量变，将来「按 key 过滤」反而更难（要按前缀匹配）。
        vec![("mcp manager".to_string(), body)]
    }
}

// ═══════════════════════════════════════════════════════════════════
//  skills：装进来的工具书清单（#765，2026-11-22 煊从简拍板）
// ═══════════════════════════════════════════════════════════════════
//
// ## 这东西是什么
//
// `~/.legion/skills/<名字>/SKILL.md` 里躺着 43 本「怎么干一件事」的工具书；
// 旁边还有 `~/.agents/skills`（`npx skills -g` 装的，18 本，**可以嵌套一层**，#4）。
// agent 干活前需要知道**有哪些**、**哪本该看** —— 仅此而已。
//
// 所以感知块只给两样：**名字 + 首句**。正文不进上下文，要读的时候自己 `read`。
//
// ## 被砍掉的三块（别再捡回来）
//
// | 砍掉的 | 为什么 |
// |---|---|
// | `install` / `remove` / `skills-lock.json` | 没有需求驱动 —— 装 skill 就是「把目录拷进去」 |
// | 远程源（git / well-known） | agent 自己搜、自己下载，比一个安装器快 |
// | 「已加载本轮」标记 | 一个 turn 用完就没了，下个 turn 靠记忆接续 |
//
// ⇒ 剩下的东西是**纯只读目录视图**：扫一遍、渲染、结束。

/// 一本 skill 的元信息 —— **只从 `SKILL.md` 的 frontmatter 来**。
///
/// ## 为什么只有两个字段
///
/// 感知块每轮都付钱，所以名字以外的每个字段都要回答「它值不值」。
///
/// | 字段 | 值不值 |
/// |---|---|
/// | 路径 | ❌ 根只写一次就够了（每本都写 = 每行多 40 字符 × 43 本 ≈ 每轮 2000 字符） |
/// | 脚本清单 | ❌ 正文里作者自己会写 |
/// | 版本号 | ❌ agent 不按版本选装备 |
/// | **首句** | ✅ **唯一有判别价值的** —— 它决定 agent 要不要去 `read` 那本 |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillEntry {
    /// 名字 = **相对根的目录路径**（多层用 `/` 分隔，如 `daisyui/usage`）。
    ///
    /// ## ⚠️ 为什么不是 frontmatter 的 `name`（#4 生态架，2026-11-23 改）
    ///
    /// 标题里那句 `read <根>/<名字>/SKILL.md` 必须**对每一行都成立**。
    /// frontmatter 的 `name` 跟真实目录名**结构上可以不一致** —— 实测
    /// `~/.agents/skills/daisyui/usage/SKILL.md` 的 `name:` 写的是
    /// `daisyui-usage` ⇒ 用 `name` 当名字，agent 拼出来的路径就是
    /// `<根>/daisyui-usage/SKILL.md`，**不存在**，而它看起来完全正常
    /// （卡片插得进去、agent 去 read 时才算账）。
    ///
    /// 取「目录路径」之后，名字与路径**构造上就一致**，那一整类 bug 没了。
    /// 代价只有一个：`name:` 字段不再参与显示。实测 43 本 legion skill 里
    /// name 与目录名不一致的 **0 本**，生态架里 4 本（`daisyui-usage` →
    /// `daisyui/usage`，层级关系反而更清楚）。
    pub name: String,
    /// 首句。**空串 = 作者没写 description**（仍会列出，见 [`Sensor for SkillSensor`]）。
    pub summary: String,
}

/// skill 清单的**数据源**。
///
/// ## ⚠️ 为什么是「每轮扫目录」而不是「内存态 + install 时更新」
///
/// #765 原设计写的是后者（数据源住 manager 内存态）。**2026-11-22 煊把它推翻**：
/// install / remove 全砍，manager 退化成纯只读视图 —— 既然没有安装动作，
/// 就没有「谁去更新内存态」这个问题。
///
/// 而 agent 会「自己搜完、下载、放进目录」（ides 时代的用法），
/// **跑着的进程不可能知道**刚才多了个文件 ⇒ 内存态方案必然过期。
/// 过期的表现是「新装的 skill 不出现」—— 作者会以为自己写错了，最难查的那种。
///
/// ## ⚠️ 为什么不缓存（对比 [`HostnameSensor`] 的 `OnceLock`）
///
/// 本文件的规矩是「慢的那类必须缓存」，但那条规矩的**前提是数据不变**：
/// hostname 一辈子一个值，缓存永远正确。
///
/// `skills/` 是**变量** —— 用户随时可能装一本。缓存它等于让
/// 「改了 description 不生效」变成一个静默 bug；而且 `read_dir` 的 mtime
/// 只在**增删子项**时变，改某个 `SKILL.md` 的**内容**不会改父目录 mtime
/// ⇒ 想拿 mtime 当失效信号也做不到。
///
/// 实测代价（2026-11-22，43 本真实 skill / 每本只读前 8KB / Windows NTFS / **Rust 侧量**）：
///
/// | build | 中位 | p95 |
/// |---|---|---|
/// | debug | **1.78 ms** | 2.14 ms |
/// | release | **1.31 ms** | 3.22 ms |
///
/// 一次 LLM 请求几百 ms 起 ⇒ 占千分之几。
///
/// ⚠️ **口径提醒**：早先我用 Node 探针量到 1.6 ms 就写进了注释 —— 那是
/// **另一个实现**的数。两者接近是巧合，不能互相引用。
/// 一个 skill **根** —— 「从哪扫」+「扫多深」（#4 生态架）。
///
/// ## ⚠️ 深度是必须的，不是「顺手支持一下」
///
/// `~/.agents/skills` 里 daisyui 是嵌套结构：`daisyui/SKILL.md` +
/// `daisyui/usage|colors|config|install/SKILL.md`。
///
/// 实测（2026-11-23，本机）：只扫一层拿 **14** 本，扫两层 **18** 本 ——
/// 漏的 4 本**不会报错**，表现是「npx 明明装了，面板里就是少几本」。
///
/// ⚠️ 两棵根**都**用 2：`~/.legion/skills` 今天实测没有嵌套（43 本全在顶层），
/// 但用一个值而不是两套规则 —— 将来谁往里分了一层也不用改代码。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRoot {
    /// 渲染进感知块标题：`skills ecosystem（18 本…）`。
    /// **空串 = 主根** —— 标题就是 `skills（…）`（与 #765 的格式逐字一致）。
    pub label: String,
    /// 扫哪个目录。不存在是常态（新机器）—— 静默返回空。
    pub path: std::path::PathBuf,
    /// 往下扫几层目录。`1` = 只看 `<根>/*/SKILL.md`；`2` = 再多一层。
    pub max_depth: u8,
}

impl SkillRoot {
    /// 主根（`~/.legion/skills`）—— 无标签、扫两层。
    pub fn primary(path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            label: String::new(),
            path: path.into(),
            max_depth: 2,
        }
    }

    /// 生态根（`~/.agents/skills`，`npx skills -g` 装的）—— 标题带 `ecosystem`。
    pub fn ecosystem(path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            label: crate::skill_shelf::ECOSYSTEM_LABEL.to_string(),
            path: path.into(),
            max_depth: 2,
        }
    }

    /// 内置根（随安装包附赠，`<resource_dir>/skills`）—— 标题带 `builtin`。
    ///
    /// ⚠️ 跟生态根同一个深度（2）：内置那批是顶层平铺的
    /// （`skills/how-to-use-legion/SKILL.md`），但用一个值而不是两套规则 ——
    /// 将来谁往里分了一层也不用改代码。
    pub fn builtin(path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            label: crate::skill_shelf::BUILTIN_LABEL.to_string(),
            path: path.into(),
            max_depth: 2,
        }
    }
}

/// 一个根扫出来的**一组** —— 感知块按组渲染（各写自己的根）。
///
/// ⚠️ 为什么必须分组：两个根之后，agent 拿到 `animate` 得知道去
/// `~/.agents/skills` 还是 `~/.legion/skills` 读。每行都写完整路径要
/// 多付 ~2500 字符/轮；**每条根写一次**则几乎免费。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillGroup {
    /// 空串 = 主根。
    pub label: String,
    /// 渲染用的根。**空串 = 让渲染层回落到 `SkillSensor::root_hint`**
    /// （测试替身走这条路：它们只实现 `scan`，没有根的概念）。
    pub root: String,
    /// **未排序** —— 排序由渲染层做，理由同 [`SkillSource::scan`]。
    pub entries: Vec<SkillEntry>,
}

pub trait SkillSource: Send + Sync {
    /// 扫一遍。**顺序不保证** —— 排序由渲染层做（见 [`SkillSensor`]）。
    ///
    /// ⚠️ 为什么把排序放在渲染层而不是这里：那样**任何**实现（包括测试替身、
    /// 将来的别的扫描器）都被兜住。放数据源的话，忘一次就破一次。（代价：反向验证驱动）
    fn scan(&self) -> Vec<SkillEntry>;

    /// 分组扫（#4 生态架）。
    ///
    /// ## ⚠️ 默认实现 = 「一组、无标签」
    ///
    /// 测试替身只需要实现 [`Self::scan`] —— 编译不破，**而且走的是同一条
    /// 渲染路径**。否则「分组渲染」这一段就只有真实现策到，假 source 测不到。
    fn scan_groups(&self) -> Vec<SkillGroup> {
        vec![SkillGroup {
            label: String::new(),
            root: String::new(),
            entries: self.scan(),
        }]
    }
}

/// 只读 `SKILL.md` 的前多少字节。
///
/// 8KB 的根据：43 本里最长的 description 458 字符，frontmatter 远不到这个量。
/// 读全文件也行，但一本 toolbook 动辄 50KB，没必要为了 frontmatter 付那个 IO。
const SKILL_HEAD_BYTES: u64 = 8192;

/// 扫到的**一本** skill：感知块要的条目 + 它的 `SKILL.md` **绝对路径**。
///
/// ## ⚠️ 为什么要有 `path`（`SkillEntry` 里故意没有）
///
/// | 消费者 | 要不要路径 |
/// |---|---|
/// | 感知块（`SkillSensor`） | ❌ 根只在标题写一次（每行写一遍 = 每轮白付 ~2000 字符）|
/// | `/` 补全面板（IPC `list_skills`） | ✅ **要** —— 选中后要插附件卡，前端拼不出来 |
///
/// ## ⚠️⚠️ 路径必须是**这一步真的读到内容的那一个**
///
/// 不能事后用 `根.join(名字)` 重拼：
///
/// | 情形 | `根.join(名字)` 拼出来 | 真实位置 |
/// |---|---|---|
/// | `~/.legion/skills/foo` | ✅ `…/foo/SKILL.md` | 一样 |
/// | `~/.agents/skills/daisyui/usage`（定名 `daisyui/usage`） | 一样 | 一样 |
/// | 若定名改用 frontmatter 的 `daisyui-usage` | `…/daisyui-usage/SKILL.md` | ❌ 不存在 |
///
/// ⇒ 现在名字就是目录路径，两边**构造上一致**；`path` 仍然存着，
/// 因为它是「已证实存在」的那一个（扫到时刚 `read_head` 成功过）。
pub struct ScannedSkill {
    pub entry: SkillEntry,
    /// 这一步保证**存在的**那个文件的绝对路径（`<根>/<相对目录>/SKILL.md`）。
    pub path: std::path::PathBuf,
}

/// 从磁盘扫 skill 根（一个或多个）。
///
/// 单根用 [`Self::new`]，多根用 [`Self::shelf`]。两种形状共用同一套扫描代码 ——
/// 写两份的话，「面板里有、感知块里没有」这种漂移迟早发生。
pub struct FsSkillSource {
    roots: Vec<SkillRoot>,
}

impl FsSkillSource {
    /// 单根 —— 形状跟 #765 一致（主根、无标签、扫两层）。
    pub fn new(root: impl Into<std::path::PathBuf>) -> Self {
        Self::shelf(vec![SkillRoot::primary(root)])
    }

    /// 多根 —— 感知块按根分组渲染。
    pub fn shelf(roots: Vec<SkillRoot>) -> Self {
        Self { roots }
    }

    /// 配置了哪些根（壳 / 探针用来打印，不参与逻辑）。
    pub fn roots(&self) -> &[SkillRoot] {
        &self.roots
    }

    /// 扫一遍，**带上每本的 `SKILL.md` 绝对路径**。多个根合并（面板用）。
    ///
    /// ⚠️ 这是唯一扫描实现 —— [`SkillSource::scan`] 和
    /// [`SkillSource::scan_groups`] 都是它的投影。
    pub fn scan_entries(&self) -> Vec<ScannedSkill> {
        let mut out = Vec::new();
        for r in &self.roots {
            // 目录不存在是**常态**（新机器一本都没装）—— 不 warn、不报错。
            self.walk(&r.path, "", r.max_depth, &mut out);
        }
        out
    }

    /// 递归扫一层目录。
    ///
    /// `prefix` = 已走过的相对路径（`daisyui`），`levels_left` = 还能往下几层。
    ///
    /// ## ⚠️ 「没 SKILL.md 也往下走」是有意的
    ///
    /// `daisyui/` 既自己有 `SKILL.md`，又装着 4 个子 skill。
    /// 如果「有 `SKILL.md` 就不往下」或「没 `SKILL.md` 就不往下」，都会漏 ——
    /// 前者漏 4 本，后者在「分类目录只分组不写 SKILL.md」时漏整组。
    fn walk(
        &self,
        dir: &std::path::Path,
        prefix: &str,
        levels_left: u8,
        out: &mut Vec<ScannedSkill>,
    ) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };

        for e in rd.flatten() {
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let dir_name = e.file_name().to_string_lossy().into_owned();

            // 跳过 `.git` / `.next` 这类：它们的子目录里不会有 SKILL.md，
            // 往下走只是白付 IO（两个根 × 每次请求）。
            if dir_name.starts_with('.') {
                continue;
            }

            // ⚠️ `name` = **相对根的目录路径**，不是 frontmatter 的 `name`
            // —— 理由见 [`SkillEntry::name`]。
            let rel = if prefix.is_empty() {
                dir_name
            } else {
                format!("{prefix}/{dir_name}")
            };

            let md_path = e.path().join("SKILL.md");
            if let Some(sk) = read_skill(&md_path, &rel) {
                out.push(sk);
            }

            if levels_left > 1 {
                self.walk(&e.path(), &rel, levels_left - 1, out);
            }
        }
    }
}

/// 读一本 `SKILL.md` → [`ScannedSkill`]。`None` = 这层不是一本（或是一本藏起来的）skill。
///
/// 抽成自由函数是为了让「怎么认一本 skill」只有一处：递归扫描和将来的任何入口
/// （比如单个路径的校验）都调它。
fn read_skill(md_path: &std::path::Path, rel: &str) -> Option<ScannedSkill> {
    let Ok(text) = read_head(md_path, SKILL_HEAD_BYTES) else {
        // 没有 SKILL.md（或读不动）⇒ 这根本不是一本 skill。静默跳过是对的：
        // 用户可能在这层放别的东西，为它喊一声只会刷屏。
        return None;
    };

    let Some(fm) = strip_frontmatter(&text) else {
        tracing::warn!(
            target: "legion::sensing",
            skill = %rel,
            "SKILL.md 没有 `---` frontmatter 块 —— 这本不会出现在感知块里"
        );
        return None;
    };

    // ── 用户/模型看不该看的：藏起来 ──
    //
    // 两种写法都认（#765）：Claude 那套 `user-invocable: false`，
    // 生态那套 `metadata.internal: true`。**缺省 = 可见** ——
    // 没声明说明作者没想过要藏，否则新加的 skill 默认消失。
    //
    // ⚠️ 43 本实测**零个**声明这两个键（2026-11-22），所以今天这两行是纯为生态 skill 备的。
    let hidden = frontmatter_field(fm, "user-invocable")
        .map(|v| v.eq_ignore_ascii_case("false"))
        .unwrap_or(false)
        || nested_flag_true(fm, "metadata", "internal");
    if hidden {
        return None;
    }

    // ── 首句 ──
    let summary = match frontmatter_field(fm, "description") {
        Some(d) => first_sentence(&d).to_string(),
        None => {
            // ⚠️ **仍然列出**，只给名字。
            //
            // 「跳过」的后果是这本装备彻底看不见；「列出来但标注」至少让用户
            // 看见「我装了本没写用途的」。标准要求 description 必填，
            // 缺了是作者的问题 —— 但不该是 agent 瞎掉的理由。
            tracing::warn!(
                target: "legion::sensing",
                skill = %rel,
                "SKILL.md 的 frontmatter 里没有 description —— 清单里只会出现名字"
            );
            String::new()
        }
    };

    Some(ScannedSkill {
        entry: SkillEntry {
            name: rel.to_string(),
            summary,
        },
        path: md_path.to_path_buf(),
    })
}

impl SkillSource for FsSkillSource {
    fn scan(&self) -> Vec<SkillEntry> {
        // 投影，不是第二份实现 —— 见 [`FsSkillSource::scan_entries`]。
        self.scan_entries().into_iter().map(|s| s.entry).collect()
    }

    fn scan_groups(&self) -> Vec<SkillGroup> {
        self.roots
            .iter()
            .map(|r| {
                let mut scanned = Vec::new();
                self.walk(&r.path, "", r.max_depth, &mut scanned);
                SkillGroup {
                    label: r.label.clone(),
                    root: r.path.to_string_lossy().into_owned(),
                    entries: scanned.into_iter().map(|s| s.entry).collect(),
                }
            })
            .collect()
    }
}

/// 「有条目名字」的两种形状 —— 排序要用，见 [`sort_skills`]。
pub trait SkillNamed {
    fn skill_name(&self) -> &str;
}

impl SkillNamed for SkillEntry {
    fn skill_name(&self) -> &str {
        &self.name
    }
}

impl SkillNamed for ScannedSkill {
    fn skill_name(&self) -> &str {
        &self.entry.name
    }
}

/// 把 skill 清单按名字排序 —— **渲染层与 IPC 共用的单一实现**。
///
/// ## ⚠️ 为什么抽成自由函数
///
/// 两个消费者（感知块 / `/` 补全面板）都要同一个顺序，而且理由完全相同：
/// `read_dir` 顺序**跨文件系统不保证**。各写一遍 `sort_by` 的代价不是多几行，
/// 是**判据两处维护** —— 一处改了另一处不知道，面板和感知块给出不同顺序。
///
/// ⚠️ 对面板来说「顺序稳定」比「顺序好看」重要：同分项顺序一抖，用户就按错回车。
///
/// 泛型是为了同时服务 [`SkillEntry`]（感知块）和 [`ScannedSkill`]（IPC 带路径）
/// —— 后者是 `(entry, path)` 成对的，拆开排就配不上路径了。
pub fn sort_skills<T: SkillNamed>(items: &mut [T]) {
    items.sort_by(|a, b| a.skill_name().cmp(b.skill_name()));
}

/// 感知块里的 skill 清单（#765）。
///
/// ## 为什么排在 `mcp` **前面**
///
/// 本文件头的判据是「**顺序即语义：稳定的放前面**」，因为 prompt caching 是前缀匹配。
///
/// | sensor | 多久变一次 |
/// |---|---|
/// | `platform` / `hostname` | 一辈子不变 |
/// | **`skills`** | **装一本才变**（天级） |
/// | `mcp` | 开 / 关 tab 变（小时级） |
/// | `time` | 每分钟 |
///
/// ⇒ skills 比 mcp 稳，必须插在它前面。详 [`super::sensing_hook`]……
/// 清单顶部的**全局 guidance**（2026-11-25）。
///
/// ## 为什么需要它
///
/// 标题那句 `read <根>/<名字>/SKILL.md` 只回答了「**去哪**读」，没回答
/// 「**什么时候**读」。`docs/skill-spec.md` §3 把「命中」这一格写成
/// 「agent 自己判断要不要读」—— 但实测 43 本里**只有 3 本**的首句讲了
/// 「什么时候用」，剩下 40 本全是「是什么」。**判断依据不存在，这句就是空话。**
///
/// ## 对标（2026-11-25 逐家实测，一手来源见 PR）
///
/// | 谁 | 全局 guidance | 靠什么路由 |
/// |---|---|---|
/// | claude.ai | ✅ 很硬（"required first step before writing any code"）| 5 本，每本 description 写满触发场景 |
/// | Claude Code | ❌ 没有 | `description` + 专用 `when_to_use` 字段 |
/// | Codex CLI | ❌ 没有 | `description` 独扛（官方："Include all when-to-use information here — Not in the body"）|
/// | legion（本行之前）| ❌ 没有 | 40 本描述里没有「什么时候」 |
///
/// ⇒ **别家的「不写 guidance」是配套齐全下的选择，我们不是。** 抄后半截不抄前半截，
/// 就是让 agent 每次去翻一本写不清的书、然后挑错 —— 比不查更贵。
///
/// ## 成本
///
/// 一行 ≈ 43 字符 ≈ 15 token/轮，是清单本身（≈2400 token）的 **1/160**。
/// 省 token 不是不写的理由。
///
/// ## ⚠️ 放 body 不放 title
///
/// title 有逐字断言锁着（[`SkillSensor`] 的测试 + #765 的格式约定），
/// 而且改它等于给全平台换一次 prompt cache 前缀。body 首行不影响任何已有断言。
const SKILLS_GUIDANCE: &str =
    "\n  ⚠️ 开工前先扫一遍这份清单：对得上主题就先 read 再动手，别凭经验直接写。";

pub struct SkillSensor {
    source: Arc<dyn SkillSource>,
    /// 只用于渲染标题（告诉 agent 去哪读）。**不参与任何逻辑**。
    root_hint: String,
}

impl SkillSensor {
    pub fn new(source: Arc<dyn SkillSource>, root_hint: impl Into<String>) -> Self {
        Self {
            source,
            root_hint: root_hint.into(),
        }
    }
}

impl Sensor for SkillSensor {
    fn name(&self) -> &str {
        "skills"
    }

    fn read(&self) -> Vec<Reading> {
        let mut out: Vec<Reading> = Vec::new();

        // 一个根一段（#4 生态架）。
        //
        // ⚠️ **顺序 = `scan_groups()` 给的顺序**（= 装根的顺序）：主根在前、生态根在后。
        // 不在这里重排 —— 排序的判据只有一个地方，而这里是「组之间」，
        // 不是「组内」。
        // ⭐ guidance 只发一次 —— 第一个非空组（主根）。生态根不重复，
        // 它说的是「这份清单」，发两遍等于每轮白付一次（见 [`SKILLS_GUIDANCE`]）。
        let mut guidance_emitted = false;

        for group in self.source.scan_groups() {
            let mut entries = group.entries;

            // 常态（这一组一本都没有）：**这一组一个字都不注入** —— 同 `mcp` 的空清单分支。
            //
            // ⚠️ 是「这组空就跳过这组」，**不是「全空才跳过」**：新机器上
            // `~/.agents/skills` 不存在，不该因此多出个 `skills ecosystem（0 本）` 标题。
            if entries.is_empty() {
                continue;
            }

            // ⭐⭐ **必须排序** —— prompt cache 前缀稳定性的必要条件。
            //
            // `read_dir` 顺序**跨文件系统 / 跨平台都不保证一致**（NTFS 恰好按名返回，
            // 别的就不一定）—— 感知块里这一段的字符序列一变，**从 skills 开始
            // 往后的全部前缀失效**。这个 bug 的特征：**功能完全正确，只是账单悄悄变贵**。
            //
            // ⚠️ 排序放在渲染层（不是数据源）—— 见 [`SkillSource::scan`]。
            sort_skills(&mut entries);

            let mut body = String::new();
            if !guidance_emitted {
                body.push_str(SKILLS_GUIDANCE);
                guidance_emitted = true;
            }
            for e in &entries {
                if e.summary.is_empty() {
                    body.push_str(&format!("\n  - {} —（SKILL.md 没写 description）", e.name));
                } else {
                    body.push_str(&format!(
                        "\n  - {} — {}",
                        e.name,
                        collapse_to_one_line(&e.summary)
                    ));
                }
            }

            // ⚠️ **单 key、多行值**，同 `mcp manager` 的形状。
            // 根路径只写在这一行里 —— 每行都写等于每轮白付 2000 字符（见 [`SkillEntry`]）。
            //
            // ⚠️ 主根（`label` 空）的标题**必须跟 #765 逐字一致** —— 改了它等于
            // 给所有用户的 prompt 前缀换一次（`skills（43 本…）` 后面整段重算）。
            // 生态根才带标签：`skills ecosystem（18 本…）`。
            let root = if group.root.is_empty() {
                self.root_hint.as_str()
            } else {
                group.root.as_str()
            };
            let title = if group.label.is_empty() {
                format!(
                    "skills（{} 本，根 {}，`read <根>/<名字>/SKILL.md`）",
                    entries.len(),
                    root
                )
            } else {
                format!(
                    "skills {}（{} 本，根 {}，`read <根>/<名字>/SKILL.md`）",
                    group.label,
                    entries.len(),
                    root
                )
            };
            out.push((title, body));
        }

        out
    }
}

/// 感知里这一行的 key。
///
/// ⚠️ **不叫 `language`**（#859 评审）。判据是「**感知里唯一一个值不是事实、而是默认值**的字段」：
/// `platform: windows` / `now_local: +08:00` / `agents busy:` 都可以直接当真；
/// `language` 不能 —— 它是「上下文没给出语言证据时，用这个」。
///
/// 同一个 key 名下藏这两种语义，模型只能靠常识区分，而那正是 `timezone` 那个坑的形状
/// （#95/#100：让它心算，它不认，直接退回 UTC）。key 名自己说清，比 doc 里写十行强。
///
/// ⚠️ 跟 [`Sensor::name`] 不一样（那里是 `"language"`）—— 不是笔误：
/// `name` 是**内部标识**（排序定位 / 日志），key 是**给模型看的**。
/// 先例：`McpSensor::name()` 是 `"mcp"`，而它渲染出来的 key 是 `mcp manager`。
pub const LANGUAGE_KEY: &str = "language_fallback";

/// 用户语言偏好的**数据源**（#859）。
///
/// ## 为什么要 trait（跟 [`SkillSource`] 同一个理由）
///
/// 单测直接读真系统语言 ⇒ **整套测试的成败取决于跑测机**。
/// 前端已经在 `i18n/index.svelte.ts` 上踩过一次（CI 8 条红：`en-US` 的机器上模块
/// import 期读到 `en` 就跟本地 zh-CN 的断言不符）。
///
/// ⚠️ 那次是**测试读到**系统语言；这次更容易长回来 —— 因为读语言是**被测代码**的活。
/// ⇒ 形状必须留一个假 source。
pub trait LanguageSource: Send + Sync {
    /// 解析后的**基语言**（`zh` / `en`）。
    ///
    /// `None` = 拿不到（读不到系统语言 / 值是垃圾）⇒ 调用方**不注入那一行**，不 panic。
    ///
    /// ⚠️ **契约是「已解析、已裁成基语言」**，不是原始标签。但 [`LanguageSensor`]
    /// 不假设实现守约 —— 见那里的信任边界注释。
    fn resolved(&self) -> Option<String>;
}

/// 把**任意 BCP-47 标签裁成基语言**，顺手挡掉不是语言的垃圾值。
///
/// ## ⚠️ 为什么大小写要归一
///
/// `sys_locale` **原样保留环境变量的大小写**（实测它自己的测试里就有 `EN-US` / `fR-Fr`）。
/// `LANG=EN_US` 的机器会拿到 `EN-US` —— 不归一会让 `zh` / `ZH` 变成感知里两个不同的
/// 事实，而模型读到的是「这台机器的语言改过」。
///
/// ## ⚠️ 挡的是什么（两件不同的事，别混）
///
/// | 值 | 被挡的理由 |
/// |---|---|
/// | `C` | 基语言只有 1 位 |
/// | `POSIX` | 基语言 5 位（也在大小写 / 长度两道） |
///
/// 后一个来源是 `sys_locale` 的一个已知缺口：它的 `posix_to_bcp47` **不特殊处理**
/// `C` / `POSIX`（`LANG=C` 的容器会原样吐出来）。
///
/// ⚠️ **这是我们唯一的防线** —— [`crate::preferences::normalize_language`] 刻意不做
/// 支持语言白名单（那会把「支持哪些语言」复制成第二个真相源），后面没有语言表兜底。
/// 所以将来要放宽长度校验时，`sensing::base_language_rejects_c_locale` 会红 —— 那是故意的。
pub fn base_language(tag: &str) -> Option<String> {
    let base = tag.trim().split('-').next()?;
    if base.is_empty() {
        return None;
    }
    // ⚠️ 非 ASCII 在这一步就死（「中文」的 bytes 不是 ascii_lowercase）。
    let base = base.to_ascii_lowercase();
    if !(2..=3).contains(&base.len()) || !base.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    Some(base)
}

/// 「跟随系统」+「裁基语言」的**全部逻辑** —— 纯函数，不碰环境。
///
/// ## ⚠️ 为什么非得是纯函数
///
/// `sys_locale::get_locale()` 直接读进程环境、**不可注入**。
/// 如果这段逻辑住在 `FsLanguageSource::resolved()` 里面，那「跟随系统」这个功能的
/// **全部实现**就没有一条能变红的测试 —— 在那个形状下，把 `== "system"` 那个分支
/// 整段删掉，所有测试照样绿。
///
/// ⇒ 逻辑全搬到这里，`resolved()` 只剩一行胶水（`resolve_language(pref, sys_locale)`）。
/// **胶水那一行不测，判据全落在这上面。**
///
/// ## 语义：`pref == None` 等于 `"system"`
///
/// 三条都归「跟随系统」：`preferences.json` 不存在、文件里没这个字段、值是垃圾、
/// 以及显式写着 `"system"`。
/// 判据是 `preferences::normalize_language` 已经定下的：**垃圾值归 None（= 用默认）**。
/// 而这里的「默认」就是跟随系统 —— 用户从没表达过偏好。
///
/// ⚠️ **不是「不发那一行」**。感知该报事实，而「这台机器的语言是 zh」在用户没设过
/// 偏好时也是事实。反过来（不发）的后果是：同一台机器同一种行为，输出却取决于
/// 「有没有点过设置页」—— 新装的机器上没有这一行，进设置点一下才出现。那不像事实层。
///
/// ## ⚠️ 为什么**不**给 `"system"` 单开一条分支
///
/// 写过一版 `Some(v) if v == LANGUAGE_SYSTEM => from_sys()`，删了：
/// `base_language("system")` 本来就是 `None` ⇒ 它无条件走下面那条 `or_else`，
/// 结果**完全相同**。单开一条同终点的分支 = 看着有第二层防线，实际没有，
/// 而且**拆掉它测试也不会红**（那就是假闸门）。
///
/// 代价：这里有个**隐含前提** —— [`crate::preferences::LANGUAGE_SYSTEM`]
/// 不能长成合法 BCP-47 形态。它由
/// `tests::language_system_constant_is_not_a_valid_bcp47` 钉住（改常量就红）。
pub fn resolve_language(pref: Option<&str>, sys: Option<&str>) -> Option<String> {
    let from_sys = || sys.and_then(base_language);
    match pref {
        // 没设过 ⇒ 用系统值。
        None => from_sys(),
        // 设过 ⇒ 用户赢（系统值只是个 dump）。
        // `"system"` / 垃圾值在这里天然落空（`base_language` 返 `None`）⇒ 回落系统。
        Some(v) => base_language(v).or_else(from_sys),
    }
}

/// 从磁盘读 `preferences.json` 里的 `language`，配 `sys_locale` 解析（#859）。
///
/// ## ⚠️ 每轮现读，不缓存
///
/// 缓存了用户切语言要等重启。`SkillSensor` 已经为同一类理由立过先例
/// （“过期的表现是新装的 skill 不出现”—— 最难查的那种）。
///
/// 附带好处：不用管失效信号。`preferences.json` 是**文件**，改了不会通知任何人。
pub struct FsLanguageSource {
    /// `preferences.json` 所在的目录（`~/.legion`）。
    ///
    /// ⚠️ 是**目录**不是文件路径 —— 走 [`crate::preferences::load`]，不自己拼文件名。
    prefs_root: std::path::PathBuf,
}

impl FsLanguageSource {
    pub fn new(prefs_root: impl Into<std::path::PathBuf>) -> Self {
        Self {
            prefs_root: prefs_root.into(),
        }
    }
}

impl LanguageSource for FsLanguageSource {
    fn resolved(&self) -> Option<String> {
        // ⚠️ 读失败（文件坏 / 权限）**不 warn 不报错** —— 回落跟随系统，
        //    用户那一边看不出任何异常。`load` 已经区分了「不存在」和「读坏了」。
        let pref = crate::preferences::load(&self.prefs_root)
            .ok()
            .flatten()
            .and_then(|p| p.language);

        resolve_language(pref.as_deref(), sys_locale::get_locale().as_deref())
    }
}

/// 用户语言偏好（#859）—— 一条 `language_fallback: <基语言>`。
pub struct LanguageSensor {
    source: Arc<dyn LanguageSource>,
}

impl LanguageSensor {
    pub fn new(source: Arc<dyn LanguageSource>) -> Self {
        Self { source }
    }
}

impl Sensor for LanguageSensor {
    fn name(&self) -> &str {
        "language"
    }

    fn read(&self) -> Vec<Reading> {
        // ## ⚠️ 这里是**信任边界**，不假设 source 守约
        //
        // `resolved()` 的契约是「返回基语言」，但实现写错的表现是
        // **把 `system` / `zh-Hans-CN` 原样写进 prompt** —— 模型会把
        // `language_fallback: system` 当成一个真实语言，**不会报错**。
        //
        // `base_language` 幂等（`base_language("zh") == Some("zh")`）⇒ 再裁一次零成本。
        let Some(v) = self.source.resolved() else {
            return vec![];
        };
        match base_language(&v) {
            Some(base) => vec![(LANGUAGE_KEY.to_string(), base)],
            // 档不下来的（`system` / `C` / 空串）⇒ **一个字都不注入**，
            // 同 `skills` 的空清单分支。宁可没有这一行，也不注入一个假语言。
            None => vec![],
        }
    }
}

// ────────────────── ④ 用户自报：工作签名（2026-12-26）──────────────────

/// 工作签名在感知里的键名：`user_signature: 生病难受中`。
pub const USER_SIGNATURE_KEY: &str = "user_signature";

/// 工作签名的**只读来源** —— 抽成 trait 是为了能用假 source 单测（同 `LanguageSource`）。
pub trait WorkSignatureSource: Send + Sync {
    /// 当前签名（原样，不保证已归一）。`None` = 没设。
    fn current(&self) -> Option<String>;
}

/// 从磁盘 `preferences.json` 的 `workSignature` 读 —— **每轮现读，不缓存**。
///
/// 理由同 `FsLanguageSource`：缓存了用户改签名要等重启；
/// 而 `preferences.json` 是文件，改了不会通知任何人。
pub struct FsWorkSignatureSource {
    /// `preferences.json` 所在的目录（`~/.legion`）—— 走 [`crate::preferences::load`]，
    /// 不自己拼文件名。
    prefs_root: std::path::PathBuf,
}

impl FsWorkSignatureSource {
    pub fn new(prefs_root: impl Into<std::path::PathBuf>) -> Self {
        Self {
            prefs_root: prefs_root.into(),
        }
    }
}

impl WorkSignatureSource for FsWorkSignatureSource {
    fn current(&self) -> Option<String> {
        crate::preferences::load(&self.prefs_root)
            .ok()
            .flatten()
            .and_then(|p| p.work_signature)
    }
}

/// **工作签名**（2026-12-26）—— 用户自己写的一句话，一条 `user_signature: <签名>`。
///
/// ## ⚠️ 跟 `user_presence` 是两根正交的轴（别混）
///
/// | 传感器 | 说什么 | 来源 |
/// |---|---|---|
/// | `UserPresenceSensor` | 「人在不在电脑前」 | **推断**（idle / 可见性）+ 手动 |
/// | **`WorkSignatureSensor`** | 「这个人现在是什么状态」 | 用户**自己写的一句话** |
///
/// ⇒ 两行可以同时出现、互不覆盖：设签名不改在场状态，切在场/离开也不清签名。
/// **非空就注入**（present 也注入）—— 签名是用户的明说，没有「默认常态不占 token」那回事。
///
/// ⚠️ **空 / 没设 ⇒ 一个字都不注入**（同 `skills` 空清单、`UserPresence::Present`）。
/// ⚠️ **只报事实，不写祈使句**（同 `SessionFocusSensor` #248 的判据）——
///    「所以该怎么做」由读到它的 agent 自己定。
pub struct WorkSignatureSensor {
    source: Arc<dyn WorkSignatureSource>,
}

impl WorkSignatureSensor {
    pub fn new(source: Arc<dyn WorkSignatureSource>) -> Self {
        Self { source }
    }
}

impl Sensor for WorkSignatureSensor {
    fn name(&self) -> &str {
        "work-signature"
    }

    fn read(&self) -> Vec<Reading> {
        // ⚠️ 信任边界：source 可能给回带换行 / 超长的原文（手改 preferences、旧版本写过）
        //    ⇒ 再归一一次。那个换行会把 HUD 的行结构破掉，不能直接信 source。
        let Some(v) = self.source.current() else {
            return vec![];
        };
        match crate::preferences::normalize_work_signature(&v) {
            Some(sig) => vec![(USER_SIGNATURE_KEY.to_string(), sig)],
            None => vec![],
        }
    }
}

/// 读文件头前 `limit` 字节。
fn read_head(path: &std::path::Path, limit: u64) -> std::io::Result<String> {
    use std::io::Read;
    let f = std::fs::File::open(path)?;
    let mut buf = Vec::with_capacity(limit as usize);
    f.take(limit).read_to_end(&mut buf)?;
    // ⚠️ 可能切在多字节字符中间 ⇒ lossy。frontmatter 在前部，末尾那半个字不影响解析。
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// 剥出 `---` … `---` 之间的 frontmatter 正文。
///
/// 容错：BOM、CRLF。第一个 `---` 必须是**行首**（不是 `---x`）。
fn strip_frontmatter(text: &str) -> Option<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let start = first.len();
    let mut end = start;
    for line in lines {
        if line.trim_end() == "---" {
            return Some(&text[start..end]);
        }
        end += line.len();
    }
    None // 没闭合 ⇒ 当没有 frontmatter
}

/// 取一个**顶层**标量字段。支持内联、`|` / `>` 块标量。
///
/// ## ⚠️ 为什么不引 `serde_yaml`
///
/// 我们只要两个字符串键 + 一个布尔。引一个 YAML 解析器换这个是亏的
/// （本仓对「零新增下载」很在意，见 `Cargo.toml` 里 toml_edit 那段注释）。
///
/// 不处理的：流式序列 `[a, b]`、锚点 `&x` / `*x`、多文档 `---`。
/// Agent Skills 的 frontmatter 用不到这些；真遇到就退化成「读不出这个键」。
fn frontmatter_field(fm: &str, key: &str) -> Option<String> {
    let lines: Vec<&str> = fm.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        // 顶层键：行首不能有空白
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        let Some(after_colon) = rest.strip_prefix(':') else {
            continue;
        };
        let val = after_colon.trim();

        // 块标量：`key: |` / `key: >`（含 `-` / `+` 修饰符）
        if matches!(val, "|" | ">" | "|-" | ">-" | "|+" | ">+") {
            let joiner = if val.starts_with('>') { " " } else { "\n" };
            let mut buf: Vec<&str> = Vec::new();
            for l in lines.iter().skip(i + 1) {
                if l.trim().is_empty() {
                    buf.push("");
                    continue;
                }
                if l.starts_with(' ') || l.starts_with('\t') {
                    buf.push(l.trim());
                } else {
                    break;
                }
            }
            let joined = buf.join(joiner);
            let joined = joined.trim();
            return if joined.is_empty() {
                None
            } else {
                Some(joined.to_string())
            };
        }

        let v = unquote(val);
        return if v.is_empty() { None } else { Some(v) };
    }
    None
}

/// 剥掉成对的引号（`"x"` / `'x'`）。
fn unquote(s: &str) -> String {
    let s = s.trim();
    for q in ['"', '\''] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            return s[1..s.len() - 1].to_string();
        }
    }
    s.to_string()
}

/// 缩进一层的布尔：`metadata:\n  internal: true`。
fn nested_flag_true(fm: &str, section: &str, key: &str) -> bool {
    let mut inside = false;
    for line in fm.lines() {
        if !inside {
            if let Some(rest) = line.strip_prefix(section) {
                if rest.trim_start().starts_with(':') {
                    inside = true;
                }
            }
            continue;
        }
        // 退回到顶层 ⇒ 这一节结束了
        if !line.trim().is_empty() && !line.starts_with(' ') && !line.starts_with('\t') {
            inside = false;
            continue;
        }
        let t = line.trim();
        if let Some(rest) = t.strip_prefix(key) {
            if let Some(v) = rest.strip_prefix(':') {
                return v.trim().eq_ignore_ascii_case("true");
            }
        }
    }
    false
}

/// 取首句。
///
/// ## ⚠️ 为什么是「取首句」而不是「截 N 字」
///
/// 按字数硬截断会切在「含：」这种地方，产出
/// `……升级成一个自托管的只读 MCP server——agen` 这种断头句，agent 读着会误判。
/// （2026-11-22 实测：截 60 字省 27% 字符，换一堆残句，不划算。）
///
/// 句号是**作者自己划的语义边界**，跟着它切不会出错。
fn first_sentence(s: &str) -> &str {
    let s = s.trim();
    for (i, c) in s.char_indices() {
        if matches!(c, '。' | '；' | '！' | '？') {
            return s[..i].trim();
        }
        // 英文句末：`. ` 后面还有内容（`1.5` 这种不跟空格，不会误切）
        if c == '.' && s[i + 1..].starts_with(' ') {
            return s[..i].trim();
        }
    }
    s
}

// ═══════════════════════════════════════════════════════════════════
//  ⑨ 同事：**两个 sensor**（#354，煊 2026-11-10 拍板拆分）
// ═══════════════════════════════════════════════════════════════════
//
// ## 为什么是**两个**而不是一个
//
// 煊：
// > agent sensor 我们拆成两个 sensor：
// > 1. 通讯录 / 组织架构，用来看有哪些同事 —— 这个放**稳定块**
// > 2. 同事在干嘛，态势感知 —— 这个放**不稳定块**
//
// 这正好是模块文档那条「稳定项在前、易变项在后」的直接应用：
// **通讯录几乎不变（可缓存），态势每轮都在变（必然破坏缓存）**。
// 合成一个 sensor 就意味着「有人忙起来 ⇒ 整个通讯录的缓存也作废」。
//
// ⚠️ **装配顺序必须是 `agent-info` 在前、`agent-status` 在后** ——
//    反过来会让每轮都变的态势挡在稳定的通讯录前面，
//    等于**主动放弃**通讯录的缓存收益。
//
// ## ⚠️⚠️ 一条旧决定的变更（必须写清楚）
//
// `SessionFocusSensor` 那里有一条 2026-11-08 的决定（issue #248）：
//
// > 只给动作，不给原因……「user is in another agent's session」泄露了平台结构，
// > t1 读了之后长出了**存在焦虑**（每次干完活都写交接卡）。
// > 这是「**不说是谁**」的自然延伸。
//
// **本节等于把那条撤销了** —— 现在明确告诉 agent「有哪些同事、谁在忙」。
//
// 为什么这不是「改错了」：
// - 那条决定的前提是「**没有组织概念**」—— 一个房间一个 agent，互不相干，
//   说了只是塞多余世界观，代价是真实出现过的焦虑。
// - 现在要做 **group / leader 这类组织能力**（#354），**不告诉 agent 有谁，
//   它就永远没法协作** —— 前提变了，结论就得跟着变。
//
// ⚠️ 但代价是**真实存在**的，不是「以前想多了」：
//    知道有同事 ⇒ 可能长出比较、焦虑、多余的社会行为。
//    ⇒ 所以这里**克制**（见下「只列非 idle」），不把能拿到的一切都倒进去。
//
// ## 数据从哪来（AGENTS.md §1.1）
//
// - **是谁**（id / 昵称 / 组 / 角色）⇒ 磁盘 `legion.toml`，但**走 roster 抽象**
//   （将来接 IPC / 扫描都只是换实现）
// - **在不在忙** ⇒ **进程内 host** —— 状态一致性要求「读平台状态的一方必须进程内」，
//   不做跨进程读

/// **同事名册**的权威源。
///
/// ## 实现方注意
///
/// - ⚠️ **必须返回全部 agent（含自己）** —— 筛选是 sensor 的事，不是数据源的事
///   （数据源筛了，sensor 就分不清「没有同事」和「数据源漏了」）
/// - ⚠️ **顺序必须稳定（按 id 排序）** —— 同 [`McpInventorySource`] 那条：
///   prompt caching 是前缀匹配，顺序每次不同会让整块感知每轮都变
pub trait AgentRoster: Send + Sync {
    fn peers(&self) -> Vec<PeerEntry>;

    /// ⚠️ 默认实现返回空 + 不 log —— 让它能当测试替身用而不刷屏。
    fn name(&self) -> &str {
        "agent-roster"
    }
}

/// 一个同事在 HUD 里的样子 —— **只够渲染**。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerEntry {
    /// agent id（= 目录名，**不可改**）
    pub id: String,
    /// 显示名（昵称，**随便改**）
    pub name: String,
    /// **部门** —— 它在哪个组（`legion.db` 的 `board_section` / `board_section_member`；
    /// 2026-12-24 之前是 `~/.legion/org.toml` 的 `[sections]`，已退役，#1746）。
    ///
    /// ⚠️ `None` = **没有被分到任何部门**（默认状态，不是错误）。
    /// 别回填成「未分组」之类的假值 —— 那是 UI 的词，不是数据。
    ///
    /// ⚠️ **部门只回答「他是谁」，不回答「能不能联系他」**（煊 2026-11-29，#1203）：
    /// 可达性的唯一判据是 profile 名册。**别拿这个字段去筛收件人** ——
    /// 「只发给同部门」那种过滤会把一条干净的名册查询变成一条带组织偏见的。
    pub section: Option<String>,
    /// **是不是总管** —— 由**三态**解出来的（`OrgChart::resolve_chief`）。
    ///
    /// ⚠️ 这个 `bool` 只能回答「是不是这一个」。**它分不出「空位」和「配了个死人」** ——
    /// 两种情况都长成「没人带标」。#1203 的做法是：
    /// - 界面 / 邮局走三态，看得见区别（`org_cmds` 早就是）；
    /// - 感知层只能靠警告日志（`legion::sensing` 那边 Stale 会 warn）。
    ///
    /// ⭐ 用 `bool` 不用角色枚举（煊 2026-11-10）：
    /// > role 大概不需要。agent 是什么职位，由 profile `legion.toml`
    /// > 里面的人格标签、昵称决定。
    ///
    /// 而且「只有一个总管」是**全局约束**，靠 [`crate::org::OrgChart`] 保证 ——
    /// 这里只需要回答「是不是那一个」。
    pub chief_of_staff: bool,
    /// **发信地址**（`<id>@legion.local`）—— 照着它发信就行，不用再拼。
    ///
    /// ⚠️ `None` = 这个 id 拼不出**合法地址**（目录名可能带空白 / 控制字符，
    /// 目录名是用户随便起的）。不硬拼一个非法地址出来 —— 那会让 agent 以为能发，
    /// 而 `send_msg` 那边当场报错，白跑一轮。
    ///
    /// ⚠️ 为什么是**外面算好的**字段、不在这里现拼：判「合不合法」的规则只有
    /// `legion-mail::address` 知道，而 `legion-core` **依赖不了它**（是 mail 依赖 core）。
    /// 在 core 里手写一份 local part 校验 = 第二份事实源，两份必然漂。
    pub address: Option<String>,
}

impl PeerEntry {
    /// 压成一行；空串 ⇒ `None`（不渲染成 `()` 那样空组）。
    ///
    /// ⚠️ **不截断**（用 [`collapse_to_one_line`]，不是 `sanitize_for_hud`）：
    /// 截断的 id / 地址会拼出一个**错误地址**，而发错地址是**静默**的
    /// （`deliver.rs` 只查 `queued` 收件人，不校验 profile 是否存在）。
    fn one_line(v: &str) -> Option<String> {
        let v = collapse_to_one_line(v);
        if v.is_empty() {
            None
        } else {
            Some(v)
        }
    }

    /// id 压成一行 —— 两个用处：**没有合法地址时兜底**（见 [`Self::address`]），
    /// 以及 busy 栏（那儿只需要「谁」，不需要地址）。
    fn id_for_hud(&self) -> Option<String> {
        Self::one_line(&self.id)
    }

    /// 渲染成 HUD 里的一行内容（**英文** —— HUD 是纯数据仪表盘）。
    ///
    /// `- adai (self, chief, 开发, adai@legion.local)` /
    /// `- er (开发, er@legion.local)` / `- xiaoyue (xiaoyue@legion.local)`
    ///
    /// ## 每行都带地址（2026-11-29 煊拍板 —— #1203）
    ///
    /// 「知不知道家里有谁可以通信」有两层：**有谁**（名单）和**怎么联系**（地址）。
    /// 以前只回答前者 —— 域是 `legion-mail` 里的编译期常量，感知里一个字都不出。
    /// 而正确写法**只出现在拼错时的报错文案里**：正确路径不留痕、错误路径才留痕。
    ///
    /// 地址的 local part 就是 id，所以**出了地址就不再单独出 id**（同一件事说两遍）。
    /// 拼不出合法地址时退回裸 id（见 [`Self::address`]）。
    ///
    /// ⚠️ 自己那行**也带**（#1203）：自己的地址也得知道 —— `mail_tool` 里的
    /// `self_address()` 就是专门拼它的。以前跳过自己的理由是「给自己发信没意义」，
    /// 那不成立：知道自己的地址不只是为了给自己发。
    ///
    /// ⚠️ 昵称 / 部门名是**用户数据**，必须 `sanitize_for_hud`
    /// （可能带换行，会把「一行一同事」的结构搞乱）。
    ///
    /// ⚠️ 括号里**只放有的东西** —— 没部门、不是总管 ⇒ 不出那两项，
    /// 不写「(member)」「(未分组)」那种占位。空的属性说出来只是噪音。
    ///
    /// ## 为什么 id 必须出（2026-11-25 煊拍板 —— #1025）
    ///
    /// id **同时是发信地址的 local part**，而昵称跟 id **不是机械映射**
    /// （本机实拍 11 个：李维斯 = `leevirs`、小月 = `xiaoyue`、史官 = `shi`）。
    /// 不给 id，agent 要发信就得**猜**，而猜错是静默的：
    /// `send_msg` 只看 outbound policy（域内默认放行），投递侧不校验 profile
    /// ⇒ 「发送成功」+ 永远 `queued` + 没人被叫醒，两边日志都干净。
    fn render(&self, is_self: bool) -> String {
        let mut bits: Vec<String> = Vec::new();
        if is_self {
            bits.push("self".to_string());
        }
        if self.chief_of_staff {
            bits.push("chief".to_string());
        }
        if let Some(sec) = self.section.as_deref().map(sanitize_for_hud) {
            if !sec.is_empty() {
                bits.push(sec);
            }
        }
        // 地址优先（自己那行也一样）；拼不出合法地址才退回裸 id。
        if let Some(who) = self
            .address
            .as_deref()
            .and_then(Self::one_line)
            .or_else(|| self.id_for_hud())
        {
            bits.push(who);
        }

        let name = sanitize_for_hud(&self.name);
        if bits.is_empty() {
            name
        } else {
            format!("{name} ({})", bits.join(", "))
        }
    }
}

/// **通讯录 sensor** —— 「有哪些同事、怎么联系」（**稳定块**）。
///
/// 每行 = `昵称 (self / chief / 部门 / 发信地址)` —— 只出有的那几项。
/// 地址是 `2026-11-29 / #1203` 加的：以前只回答「有谁」，不回答「怎么发」。
///
/// ## ⚠️ 常态不注入
///
/// 只有自己一个人时返回空（`vec![]`）——
/// 「没有同事」这件事不需要告诉它，那正是从前的默认状态。
///
/// ⇒ 单 agent 用户**一个字都不会多**（零回归，零 token）。
pub struct AgentInfoSensor {
    agent_id: String,
    roster: Arc<dyn AgentRoster>,
}

impl AgentInfoSensor {
    pub fn new(agent_id: impl Into<String>, roster: Arc<dyn AgentRoster>) -> Self {
        Self {
            agent_id: agent_id.into(),
            roster,
        }
    }
}

impl Sensor for AgentInfoSensor {
    fn name(&self) -> &str {
        "agent-info"
    }

    fn read(&self) -> Vec<Reading> {
        let mut peers = self.roster.peers();

        // 一个人都没有（或只有自己）⇒ 没有「同事」这个概念，一个字都不注入
        if peers.len() <= 1 {
            return vec![];
        }

        // ⚠️ 顺序稳定：按 id 排（数据源该排好，这里再兜一层 —— 便宜的保险）
        peers.sort_by(|a, b| a.id.cmp(&b.id));

        let mut body = String::new();
        for p in &peers {
            let is_self = p.id == self.agent_id;
            body.push_str(&format!("\n  - {}", p.render(is_self)));
        }

        // ⚠️ 单 key、多行值 —— 跟 McpSensor 同一个理由：
        //    拆成每 agent 一个 key 会让 key 集合随人数变，将来按 key 过滤更难。
        vec![("agents".to_string(), body)]
    }
}

/// 一个同事**现在在干嘛**。
///
/// ⚠️ 只有两档 —— 「谁闲着」对决策没用（见 [`AgentStatusSensor`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentActivity {
    /// 没在跑（空闲）
    Idle,
    /// 正在跑（处理一轮对话 / 工具）
    Busy,
}

impl AgentActivity {
    fn render(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Busy => "busy",
        }
    }
}

/// **同事态势**的权威源（进程内 host 提供）。
pub trait AgentActivitySource: Send + Sync {
    /// 某个 agent 现在在不在忙。
    ///
    /// ⚠️ 拿不到（agent 不存在 / 还没起）时返回 [`AgentActivity::Idle`] ——
    /// 当作空闲是安全的：最多是「没告诉它有人在忙」，不会误判成「别去打扰」。
    fn activity_of(&self, agent_id: &str) -> AgentActivity;

    fn name(&self) -> &str {
        "agent-activity"
    }
}

/// ⭐ **等级数据源**（#528）—— 「这个 agent 攒了多少条记忆」。
///
/// ## ⚠️⚠️ 只给**单点查询**，**没有**「列出所有人」
///
/// 这不是简化，是**刻意的**：
///
/// 如果签名是 `fn counts(&self) -> Vec<(String, usize)>`，那下一个写代码的人
/// 会顺手在 HUD 里列一下「大家各几级」—— 而那正是坑①（权威梯度）。
/// 一个不需要遍历同事的接口，让那个错误**写起来就很别扭**。
///
/// 等级是**工龄**，不是**判断力**：[`AgentLevelSensor`] 只注入**自己**那一行。
/// 将来若真要显示别人的等级，得单开 issue 重新讨论（见 #528 第七节）。
///
/// ## 为什么返回值是 `Option<usize>` 而不是 `usize`
///
/// `None` = **不知道**（这个 agent 还没 create，或者读挂了）。
///
/// ⚠️ 不能把 `None` 开成 0 —— 「新 agent 还没记忆」和「读不出来」是两件事。
/// 编成 0 会让 agent 以为自己 Lv.0，而实际上可能是个几百条的老 agent 读挂了。
pub trait AgentMemorySource: Send + Sync {
    /// 某个 agent 攒了多少条记忆。`None` = 不知道（不是 0）。
    fn rem_count_of(&self, agent_id: &str) -> Option<usize>;

    /// ⚠️ 默认实现返回空 + 不 log —— 让它能当测试替身用而不刷屏。
    fn name(&self) -> &str {
        "agent-memory"
    }
}

/// ⭐⭐ **自己的等级**（#528）—— 「我陪用户多久了」。
///
/// 输出一行：
///
/// ```text
/// level: Lv.4 (160 / 250 条，还差 90 条升级)
/// ```
///
/// ## ⚠️⚠️ 只给自己，**绝不碰 `agents:` 那一栏**
///
/// `Lv` 是记忆条数的函数 —— 阿呆 Lv.19 是因为他活了 489 个 commit、攒了
/// 3664 条记忆，那是**他活得久**，不是**他更对**。
///
/// 一旦通讯录里出现「阿呆 Lv.19」，一个低等级 agent 会有很自然的反应：
/// **在 Lv.19 的地盘上更不敢说「你错了」**。而 legion 最需要的能力恰恰是
/// 反方向的 —— 「被更准的说法按住当场改口」。等级梯度会压制它。
///
/// ⇒ 这个 sensor 只读**自己那一个 id**，接口（[`AgentMemorySource`]）
///    本身就没有「列出所有人」的能力。两重保险。
///
/// ## ⚠️ 为什么要带精确条数（阿呆 2026-11-15 拍的）
///
/// 裸给一个 `Lv.4` 会被读成一句**评价**；带上「160 / 250 条」才立刻是**事实**。
/// 所以即使它让这一行更容易变，也值。
///
/// ## ⚠️⚠️ 它“多久变一次”的**正确**说法
///
/// **不是**「几十条才变一次」——**带精确条数就不成立了**：
/// `160/250` 这个数在**有 REM 被提炼的那一轮**就变，prompt cache 的前缀照样断。
///
/// 正确的说法是：**只在有记忆被提炼的那轮变 —— 比 `time` 的每分钟一次稀疏。**
///
/// 写错理由的后果：下一个人看到这行每轮都变，会当成 bug 去「修」。
/// （这句是阿呆提醒的，见 #528 评论。）
///
/// ⇒ 仍然要排 `time` 之前（`insert_before_time`），但理由要说准。
pub struct AgentLevelSensor {
    agent_id: String,
    source: Arc<dyn AgentMemorySource>,
}

impl AgentLevelSensor {
    pub fn new(agent_id: impl Into<String>, source: Arc<dyn AgentMemorySource>) -> Self {
        Self {
            agent_id: agent_id.into(),
            source,
        }
    }
}

impl Sensor for AgentLevelSensor {
    fn name(&self) -> &str {
        "agent-level"
    }

    fn read(&self) -> Vec<Reading> {
        /// 一行人话。
        ///
        /// ⚠️ 读不出来（`None`）时**一个字都不注入** —— 见 [`AgentMemorySource`]。
        fn render(g: &GrowthInfo) -> String {
            if g.level == 0 {
                format!(
                    "Lv.0 ({} / {} 条，还差 {} 条升级)",
                    g.count, g.next_floor, g.remaining
                )
            } else {
                format!(
                    "Lv.{} ({} / {} 条，还差 {} 条升级)",
                    g.level, g.count, g.next_floor, g.remaining
                )
            }
        }

        // ⚠️ 读不出来 ⇒ 空 Vec ⇒ `compose` 返回 None ⇒ 一个字都不注入。
        //    绝不能退化成 Lv.0。
        let Some(count) = self.source.rem_count_of(&self.agent_id) else {
            return Vec::new();
        };

        vec![("level".to_string(), render(&growth_from_count(count)))]
    }
}

/// **态势 sensor** —— 「同事在干嘛」（**不稳定块**）。
///
/// ## ⭐⭐ 只列非 idle 的（煊 2026-11-10 拍板）
///
/// 我提议、煊拍了「可以先这么弄」：
///
/// > 只列非 idle 的 —— 因为「谁闲着」对 agent 决策没用，
/// > 「谁在忙」才有用（避免同时抓两个 agent 干同一件事）。
/// > 而且**空块对缓存最友好**。
///
/// 两个后果都是好的：
/// 1. **行数不随 agent 总数增长** —— 3 个 agent 各忙各的也只有 3 行，
///    而且大多数轮通常是 **0-2 行**。
/// 2. **大多数轮整块为空** ⇒ 返回 `vec![]` ⇒ **一个字都不注入** ⇒
///    这个不稳定块对 prompt cache 的实际影响接近于零。
///
/// ## ⚠️ 不含自己
///
/// 它自己忙不忙它知道（正在处理这一轮就是忙）。告诉它「你 busy」是废话，
/// 而且自己那条**每轮都变**，对缓存最伤。
pub struct AgentStatusSensor {
    agent_id: String,
    roster: Arc<dyn AgentRoster>,
    source: Arc<dyn AgentActivitySource>,
}

impl AgentStatusSensor {
    pub fn new(
        agent_id: impl Into<String>,
        roster: Arc<dyn AgentRoster>,
        source: Arc<dyn AgentActivitySource>,
    ) -> Self {
        Self {
            agent_id: agent_id.into(),
            roster,
            source,
        }
    }
}

impl Sensor for AgentStatusSensor {
    fn name(&self) -> &str {
        "agent-status"
    }

    fn read(&self) -> Vec<Reading> {
        let mut peers = self.roster.peers();
        // 顺序稳定（同 agent-info）
        peers.sort_by(|a, b| a.id.cmp(&b.id));

        let mut body = String::new();
        for p in &peers {
            if p.id == self.agent_id {
                continue; // 不含自己
            }
            let act = self.source.activity_of(&p.id);
            if act == AgentActivity::Idle {
                continue; // ⭐ 只列非 idle
            }
            // ⭐ 带 id（同一根因 #1025）：这一栏是决定「要不要打扰他」的地方，
            //    而打扰就是发信 ⇒ 地址必须就在手边，否则还得猜。
            let bits = match p.id_for_hud() {
                Some(id) => format!("{}, {id}", act.render()),
                None => act.render().to_string(),
            };
            body.push_str(&format!("\n  - {} ({bits})", sanitize_for_hud(&p.name)));
        }

        // ⭐ 常态：没人在忙 ⇒ 一个字都不注入（对缓存最友好）
        if body.is_empty() {
            return vec![];
        }

        vec![("agents busy".to_string(), body)]
    }
}

// ─────────────────────────── ① 纯查询 sensor ───────────────────────────

/// 时间 + 时区。
///
/// ## ⚠️ 为什么精确到**分钟**，不是毫秒
///
/// prompt caching 是前缀匹配 —— 毫秒级时间戳**每轮都变** ⇒ 它之后的所有内容
/// 全部重新计费。而 agent 用时间只需要知道「现在几点」，分钟完全够。
///
/// ⇒ 一分钟内同一份感知是**逐字节相同**的，缓存能命中。
///
/// ## ⭐⭐ 为什么现在给 `now_local`（#521）
///
/// 以前只给 `now_utc` + 尽力而为的 `timezone` 名，设计的隐含假设是
/// **agent 会自己按 `Asia/Shanghai` 心算** —— 这个假设是错的。
///
/// IDES 时代就踩过：让模型自己换算时区，它不认、直接退回 UTC（#95 / #100）。
///
/// 而更要命的是 Windows：`local_timezone_name()` 靠读 `/etc/localtime` 符号链接，
/// **Windows 上没有这个链接** ⇒ 连名字都没有 ⇒ agent 手上只剩一个 UTC 串。
///
/// 后果不是「不好看」：本地 00:00–08:00 时 UTC 落在前一天，感知说「今天是 14 日」
/// 而记忆里已有「15 日 01:50」—— agent 会以为那条记忆来自未来。
///
/// ⇒ **直接把算好的本地时间给它**，不让它心算。UTC 留作参考：
///
/// | key | 例 | 谁用 |
/// |---|---|---|
/// | `now_local` | `2026-11-14T19:57+08:00` | **主** —— agent 直接用这个 |
/// | `now_utc` | `2026-11-14T11:57Z` | 跳机器对账 / 日志对时 |
/// | `timezone` | `Asia/Shanghai` | 尽力而为；“今天”这种词靠它 |
///
/// ⚠️ `now_local` **自带偏移**（`+08:00`）⇒ 就算时区名拿不到，也不会理解错。
pub struct TimeSensor;

impl Sensor for TimeSensor {
    fn name(&self) -> &str {
        "time"
    }

    fn read(&self) -> Vec<Reading> {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        // ⭐ `now_local` 放第一个 —— 它是主信号。
        //    ⚠️ 拿不到系统时区时**退回 UTC 串**（带 Z），而不是省略 ——
        //    「不知道几点」比「退一层」更坏；而 `+00:00` 和 `Z` 语义都是诚实的。
        let now_local = format_minute_local(secs).unwrap_or_else(|| format_minute_utc(secs));
        let mut out = vec![
            ("now_local".to_string(), now_local),
            ("now_utc".to_string(), format_minute_utc(secs)),
        ];

        // ⚠️ 拿不到时区**名**就不出现这个 key（不编 "UTC" 冒充）
        if let Some(tz) = local_timezone_name() {
            out.push(("timezone".to_string(), tz));
        } else {
            // ⚠️ 措辞已经变了（#521）：以前说「agent 只能按 UTC 理解时间」——
            //    现在 `now_local` 一定在，**偏移是准的**，缺的只是名字。
            tracing::warn!(
                target: "legion::sensing",
                "拿不到系统时区的 IANA 名 —— 感知里仍有 now_local（带偏移），但没有 timezone 名"
            );
        }
        out
    }
}

/// 当前 UTC 时间，**分钟精度**（`2026-10-31T09:20Z`）。
///
/// 纯函数（入参是秒），好测。
fn format_minute_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, mo, d) = crate::logging::civil_from_days(days);
    format!(
        "{y:04}-{mo:02}-{d:02}T{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// 当前**本地**时间，分钟精度（`2026-11-14T19:57:00+08:00`）。
///
/// ## 为什么带偏移
///
/// `2026-11-14T19:57:00+08:00` 是**自解释**的：即使时区名没拿到、
/// 即使 agent 不知道服务器在哪，这个串也能被正确理解成「那个地方的 19:57」。
///
/// ⚠️ 不写成 `2026-11-14T19:57`（不带偏移）—— 那就变成了一个
/// **无法回算成绝对时间**的浮空字符串，agent 拿它和 `now_utc` 对不上账。
///
/// ## ⚠️ 为什么带秒（尽管精度是分钟）
///
/// 不带秒的 `2026-11-14T19:57+08:00` 是合法 ISO 8601，但**不是合法 RFC3339**
/// （RFC3339 要求 `:SS` 必须在）。
///
/// 实测撞到：`chrono::DateTime::parse_from_rfc3339` 对省秒的串直接报
/// `input contains invalid characters`。
///
/// 多给一个 `:00` 换「任何标准解析器都能吃」—— 这笔买买值得：
/// agent 要拿它和 `now_utc` 对账，不能多一个「你能不能解析我」的坑。
/// 秒恒为 `00` ⇒ 不影响 prompt caching。
///
/// ## 为什么返回 `Option`
///
/// 系统时区在极少数环境下真取不到（容器 / 嵌久系统）。
/// 这时调用方退回 UTC 串，而不是漏掉这个 key（#521）。
///
/// ## ⚠️ 夏令时（DST）
///
/// `timestamp_opt` 在 DST 回拨的那个重复小时会返回 `Ambiguous`。
/// 用 `.earliest()` 取第一个 —— 这与 ides-core 的 `bucket_by_day`
/// 选同一天的起点的逻辑一致（宁可往前取，不要漏掉）。
fn format_minute_local(secs: u64) -> Option<String> {
    use chrono::TimeZone;

    // 秒归零 ⇒ 同一分钟内逐字节相同（prompt caching）
    let trunc = secs - secs % 60;
    let dt = chrono::Local.timestamp_opt(trunc as i64, 0).earliest()?;

    // `%:z` = 带冒号的偏移（`+08:00`）；`:00` 秒为了符合 RFC3339
    Some(dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string())
}

/// 本地时区的 IANA 名（`Asia/Shanghai`）。
///
/// ## 三条路，按轻→重
///
/// | # | 依据 | 适用 | 代价 |
/// |---|---|---|---|
/// | ① | 环境变量 `TZ` | 用户 / 容器显式覆盖 | 一次 `getenv` |
/// | ② | `/etc/localtime` 符号链接 | macOS / Linux | 一次 `readlink` |
/// | ③ | `iana-time-zone` | **Windows**、以及前两条都失败的场合 | 一次系统 API 调用 |
///
/// ## ⚠️ 为什么必须加第 ③ 条（#521）
///
/// 前两条在 Windows 上**一条都不成立**：没有 `/etc/localtime`，
/// 而用户一般也不会设 `TZ` ⇒ 永远返回 `None`。
///
/// 真实现场：2026-11-14 本机日志里那条「拿不到本地时区」一天打了 **49 次**。
///
/// `iana-time-zone` 在 Windows 上走 `GetDynamicTimeZoneInformation`，
/// 能直接返回 `Asia/Shanghai` —— 而且它已经是 `chrono` 的传递依赖，
/// **零新增下载**。
///
/// ⚠️ 前两条**保留**：Unix 上它们比系统 API 调用更轻，且是既有行为，
/// 没理由为了统一而退化。
///
/// ⇒ **拿不到就说拿不到**，不编一个 "UTC" 冒充本地时间。
fn local_timezone_name() -> Option<String> {
    // ① 显式 TZ 优先（用户/容器常用它覆盖）
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim().trim_start_matches(':');
        if !tz.is_empty() && tz != "UTC" {
            return Some(tz.to_string());
        }
    }

    // ② 读 /etc/localtime 符号链接（macOS / Linux）
    if let Ok(target) = std::fs::read_link("/etc/localtime") {
        let s = target.to_string_lossy();
        // 取 zoneinfo/ 之后的部分（兼容 macOS 的 /var/db/timezone/zoneinfo/）
        if let Some(idx) = s.find("zoneinfo/") {
            let name = &s[idx + "zoneinfo/".len()..];
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }

    // ③ 系统 API 兜底 —— **Windows 上唯一能拿到名字的路**（#521）
    iana_time_zone::get_timezone()
        .ok()
        .filter(|s| !s.is_empty())
}

/// legion 自己的版本号（`0.3.0`）—— #283。
///
/// ## ⚠️ key 为什么叫 `legion` 而不叫 `version`
///
/// agent 唯一见过的 `version` 是 **IDES 启动通知**里那个 `v0.8.15`（底下的引擎，
/// 一次性推送）。感知里写 `version: 0.3.0`，它必然认成 IDES 的版本 ——
/// 这正是模块文档里 `PathSensor` 踩过的**同名不同义**。
///
/// `legion` 跟现有的 `platform` / `hostname` 一个语气：都是名词。
///
/// ## 数据源：编译期常量，**不是**运行时环境变量
///
/// `env!("CARGO_PKG_VERSION")` 取的是**当前 crate** 的版本。三个 crate 全写
/// `version.workspace = true` ⇒ 一路通到根 `Cargo.toml` 的
/// `[workspace.package] version`；`[workspace.metadata.release]` 里
/// `shared-version = true` 保证 bump 时一起动。
///
/// ⚠️ 但 `env!` 只认「我这一个 crate」—— 哪天有人给某个 crate 单独定 version，
/// 它就会取到那个分叉值。⇒ **这个 sensor 必须待在 `legion-core`**
/// （版本语义最正的那个 crate）。
///
/// ⚠️ 跟 `mcp::client::CLIENT_INFO` 是同一句话的两个消费者：同一个事实
/// 只有一个来源，都在 `Cargo.toml`，不在感知层再发明一套。
pub struct LegionSensor;

impl Sensor for LegionSensor {
    fn name(&self) -> &str {
        "legion"
    }

    fn read(&self) -> Vec<Reading> {
        vec![("legion".to_string(), env!("CARGO_PKG_VERSION").to_string())]
    }
}

/// 构建身份（#963）：**这份二进制**是哪个 commit、什么时候编出来的。
///
/// ## 为什么版本号顶不上（2026-11-24 真机踩的）
///
/// 那天同一个 `0.5.1` 打了**两个**包。要判断「这个包里含不含刚合的 PR」，
/// 版本号一条判据都没帮上忙（详见 `build.rs` 文件头）。
///
/// ⇒ 这一行存在的唯一理由，是让下面这条命令能成立：
///
/// ```text
/// git merge-base --is-ancestor <某 PR 的 merge commit> <build 里的 sha>
/// ```
///
/// ## ⚠️ 为什么 `env!` 不用 `option_env!`
///
/// `option_env!` 在「值没注入」时**静默**变成 `None` —— 表现是感知里少一行，
/// 而「少一行」跟「这一版就是没这个功能」长得一模一样，没人会发现。
/// `env!` 直接把构建打红 ⇒ **漏注入是编译错，不是少一行**。
///
/// 判据同 `SensingTarget` 那几个 `Option` 字段：**能静默漏掉的东西，
/// 要么做成必填，要么在漏掉的地方喊一声**。这里选前者 —— 它真的没有合法缺省。
///
/// ## ⚠️ 时间那一半为什么是「构建脚本跑的那一刻」
///
/// 它要区分的是「**同一个 commit 打的两个包**」—— 那正是 `sha` 区分不了的。
/// 重跑时机与实测代价见 `build.rs` 文件头。
pub struct BuildSensor;

impl Sensor for BuildSensor {
    fn name(&self) -> &str {
        "build"
    }

    fn read(&self) -> Vec<Reading> {
        vec![("build".to_string(), BUILD_ID.to_string())]
    }
}

/// 感知里 `build:` 那一行的值 —— `<sha> · <时间>`，**编译期常量、唯一来源**。
///
/// ⚠️ 两个半截都来自 `build.rs` 的 `cargo:rustc-env`；这里只做拼接。
/// **不许在运行时读 git** —— 那是「现在」的仓库，不是「编这份二进制时」的仓库，
/// 两个事实源、而且后者才是 agent 想知道的。
pub const BUILD_ID: &str = concat!(env!("LEGION_BUILD_SHA"), " · ", env!("LEGION_BUILD_AT"));

/// 平台（os / arch）。
///
/// ⭐ 直接复用 [`crate::platform::os_info`] —— **同一个事实只有一个来源**，
/// 不要在感知层再探测一遍。
pub struct PlatformSensor;

impl Sensor for PlatformSensor {
    fn name(&self) -> &str {
        "platform"
    }

    fn read(&self) -> Vec<Reading> {
        let info = crate::platform::os_info();
        vec![
            ("platform".to_string(), info.os_name),
            ("arch".to_string(), info.arch),
        ]
    }
}

// ⚠️⚠️ 这里**故意没有**「路径」sensor —— 踩过，见下。
//
// 曾经有过 `PathSensor`，报 `home`（`$HOME`）和 `cwd`（`std::env::current_dir()`）。
// 2026-10-31 由 **t1 真机实测**暴露：两条都跟身份锚打架。
//
// | 感知给的 | 身份锚给的（`host.rs::whereabouts`） | 后果 |
// |---|---|---|
// | `cwd: .../legion`（**进程**从哪启动） | 「你的家」= `spec.workspace`，**bash 的 cwd** | **同名，值完全不同** |
// | `home: /Users/xxx`（**系统用户**的家） | 「你的本体」= agent profile 目录 | 同名不同义 |
//
// ⚠️ 第一条不只是「困惑」，是**安全隐患**：`cwd` 是所有工具的默认目标
// （`AGENTS.md` §5：`rm -rf *` / `git clean -fdx` 全打在这）。
// agent 若相信感知里的 cwd，会在**源码目录**里干活。
//
// ⇒ 结论：**路径这件事身份锚已经说过，而且说得更对**
//   （agent 视角：我的家 / 我的本体 / 资料库 / 平台根 —— 而不是进程视角）。
//   感知只管「身份锚给不了的」：时间、时区、平台、主机名、用户注意力。
//
// ⭐ 可复用判据：**加 sensor 之前先问「这件事是不是已经有人说过了」。**
//    重复的事实源一定会冲突，而冲突的表现是「agent 行为怪」，很难回溯到这。

/// 主机名。
///
/// ## ⚠️ 为什么需要缓存（唯一一个 ② 类）
///
/// `std` 里**没有** hostname。唯一省事的路是起子进程 `hostname` ——
/// 实测 **5ms**，比其它 sensor 慢三个数量级（其它是 μs）。
///
/// 而主机名**一辈子不变** ⇒ 读一次就够。[`OnceLock`] 挡在中间，
/// 之后每轮都是零成本。
///
/// ⚠️ 注意这里缓存的是 `Option<String>` —— **「读失败」也缓存**。
/// 否则一个没有 `hostname` 命令的环境会**每轮**都付 5ms 去失败一次。
pub struct HostnameSensor;

impl Sensor for HostnameSensor {
    fn name(&self) -> &str {
        "hostname"
    }

    fn read(&self) -> Vec<Reading> {
        static CACHE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        let host = CACHE.get_or_init(|| {
            let out = std::process::Command::new("hostname").output().ok();
            match out {
                Some(o) if o.status.success() => {
                    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    if s.is_empty() {
                        None
                    } else {
                        Some(s)
                    }
                }
                _ => None,
            }
        });

        match host {
            Some(h) => vec![("hostname".to_string(), h.clone())],
            None => {
                tracing::warn!(
                    target: "legion::sensing",
                    "拿不到 hostname（hostname 命令不可用？）—— 感知里不会有它"
                );
                vec![]
            }
        }
    }
}

// ─────────────────────────── 拼装（纯函数）───────────────────────────

// ═══════════════════════════════════════════════════════════════════
//  todo：压在我头上的活 + 我建的活（2026-12-06，煊逐轮拍板）
// ═══════════════════════════════════════════════════════════════════
//
// ## 回答两个问题
//
// | 问题 | 桶 | 形态 |
// |---|---|---|
// | 什么事压在我头上 | A：`assignee == agent:<我>` 且未结 | 逐条列 + 状态（待接单 / 在做） |
// | 我建了什么、不压我头上 | B：`created_by == agent:<我>` 且非 A | 只报数（未结 / 累计） |
//
// ## ⚠️ 两桶按 assignee 切开，互斥
//
// `created_by` 与 `assignee` 是**正交**的：我建的活可能派给我、派给别人、或是便条。
// 「压不压在头上」只由 assignee 决定。我建的又派给我的 ⇒ 进 A，不进 B。
// 否则同一条会在两块各出现一次，读到的人会问「未结」和「我头上的」什么关系。
//
// ## ⚠️ 身份编码是 `agent:<name>`，不是裸 id
//
// sensor 手里是裸 `agent_id`（如 `adai`），库里 `assignee` / `created_by` 存的是
// `agent:adai`。分桶前**必须拼前缀**——拿裸 id 去比会得到 0，而那个 0 是假的。
//
// ## ⚠️ 纪律文字放这里，不放 AGENTS.md（煊 2026-12-06 拍板）
//
// 「开始处理改 doing，做完改 done」是 **legion 内部纪律**（每个 agent 每轮
// 都要被提醒），不是某个项目的纪律。AGENTS.md 那种常驻 prompt 一次就够，
// 适合项目约定；这条要的是「刚醒来的 agent 每轮都看见」，所以进感知块。

/// 感知视图下的一条 todo —— 只取分桶用得到的字段。
///
/// ⚠️ 从 [`crate::domain::todo::TodoItem`] 收窄而来：正文不进感知（省 token，
/// 要看自己查），notes / tags / 时间戳 / 审批字段一概不要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoBrief {
    /// 条目的 id（#1442）—— 桶 A 渲染成 `#id`，agent 拿它精确 note / update / delete
    pub id: String,
    pub content: String,
    pub status: crate::domain::todo::TodoStatus,
    pub assignee: Option<String>,
    pub created_by: String,
}

/// 「我的 todo」的权威数据源。
///
/// ⚠️ 形状同其他 `XxxSource`：`legion-core` 只认 trait，ides 提供实现。
/// core 不碰 IPC / 不碰具体 db，因此这里只要求「给我这些条目」。
pub trait TodoSource: Send + Sync {
    /// 返回**与我相关**的条目全集：派给我的 或 我建的。
    ///
    /// ⚠️ 含 `done` / `cancelled` —— 桶 B 的「累计创建」要数它们，
    /// 分桶 / 过滤由 core 纯函数做（见 [`render_todo_block`]）。
    /// ⚠️ 读失败由实现方 log + 返回空，**不许 panic**（Sensor 契约）。
    fn related(&self, agent_id: &str) -> Vec<TodoBrief>;

    /// 系统里的**全量列表目录**（#1442）—— 让 agent 开局就知道有哪些 list 可选、id 是什么、哪个空着。
    ///
    /// ⚠️ 默认实现返回空：**两个 test fake 不必改**，只有真实现（`DbTodoSource`）覆盖。
    /// 空 vec ⇒ `TodoSensor` 不产出 `todo_lists` 块（省 token，没有可选列表就别占地方）。
    ///
    /// ⚠️ 读失败由实现方 log + 返回空，不许 panic（Sensor 契约，同 `related`）。
    fn lists(&self) -> Vec<TodoListBrief> {
        Vec::new()
    }

    fn name(&self) -> &str;
}

/// todo 感知器。
///
/// ⚠️ **总是注入**（哪怕没活）—— 纪律文字每轮都要提醒，且桶 B 的「累计创建」
/// 是稳定事实。这跟 `mcp` / `agent-info`「常态为空就不注入」不同，是刻意的：
/// 那些是「没有就别占 token」，这里是「没有活也要提醒纪律」。
pub struct TodoSensor {
    agent_id: String,
    source: Arc<dyn TodoSource>,
}

impl TodoSensor {
    pub fn new(agent_id: impl Into<String>, source: Arc<dyn TodoSource>) -> Self {
        Self {
            agent_id: agent_id.into(),
            source,
        }
    }
}

impl Sensor for TodoSensor {
    fn name(&self) -> &str {
        "todo"
    }

    fn read(&self) -> Vec<Reading> {
        let related = self.source.related(&self.agent_id);
        let lists = self.source.lists();
        let me = format!("agent:{}", self.agent_id);
        let mut out = vec![("todo".to_string(), render_todo_block(&related, &me))];
        // ⚠️ 没有可选列表就不产出这个块（省 token）—— 真实现里用户一个 list 都没建时如此。
        if !lists.is_empty() {
            out.push(("todo_lists".to_string(), render_todo_lists_block(&lists)));
        }
        out
    }
}

/// 护栏：我头上的活超过这个数就只列前 N，其余报个数。
/// 感知块每轮都注入，不能让一条 todo 就长一截。
const TODO_LIST_CAP: usize = 10;

/// 分桶 + 渲染 —— **纯函数**，入参决定输出，好单测。
///
/// `me` 是带前缀的身份串（`agent:xxx`），不是裸 id。
fn render_todo_block(related: &[TodoBrief], me: &str) -> String {
    use crate::domain::todo::TodoStatus as S;

    let is_open = |s: S| matches!(s, S::Pending | S::Doing);

    // 桶 A：派给我、未结。逐条列。
    let mut mine: Vec<&TodoBrief> = related
        .iter()
        .filter(|i| i.assignee.as_deref() == Some(me) && is_open(i.status))
        .collect();
    // query_items 已按 created_at DESC 排好；分桶保持这个顺序，别再排（少一个维度）。
    let mine_total = mine.len();
    let truncated = mine_total > TODO_LIST_CAP;
    if truncated {
        mine.truncate(TODO_LIST_CAP);
    }

    // 桶 B：我建的、但不压我头上。含 done/cancelled（累计要数它们）。
    let created_not_mine: Vec<&TodoBrief> = related
        .iter()
        .filter(|i| i.created_by == me && i.assignee.as_deref() != Some(me))
        .collect();
    // ⭐ 未结的逐条列（#1531）：agent 开局就要看见自己建了哪些活、派给谁、什么状态。
    //    跟桶 A 一样按 created_at DESC（filter 保持原序），同样受 TODO_LIST_CAP 护栏。
    let mut created_open_items: Vec<&TodoBrief> = created_not_mine
        .iter()
        .copied()
        .filter(|i| is_open(i.status))
        .collect();
    let created_open = created_open_items.len();
    let created_truncated = created_open > TODO_LIST_CAP;
    if created_truncated {
        created_open_items.truncate(TODO_LIST_CAP);
    }
    let dispatched = created_not_mine
        .iter()
        .filter(|i| is_open(i.status) && i.assignee.is_some())
        .count();
    let notes = created_open - dispatched;
    let created_total = created_not_mine.len();

    let mut body = String::new();
    body.push_str("⚠️ 流程纪律：开始处理改 doing，做完改 done");

    body.push_str("\n  我头上的");
    if truncated {
        body.push_str(&format!("（{mine_total}，只列前 {TODO_LIST_CAP}）:"));
    } else {
        body.push_str(&format!("（{mine_total}）:"));
    }
    if mine.is_empty() {
        body.push_str(" 0 条");
    } else {
        for i in &mine {
            let label = if i.status == S::Doing {
                "在做"
            } else {
                "待接单"
            };
            body.push_str(&format!("\n    - [{label}] {} #{}", i.content, i.id));
        }
        if truncated {
            body.push_str(&format!("\n    …还有 {} 条", mine_total - TODO_LIST_CAP));
        }
    }

    // 桶 B 汇总行 —— 保留「派出去 / 便条 / 累计」三个数，去掉「详情自己查」（下面已列）。
    body.push_str(&format!(
        "\n  我建的、不压我头上: 未结 {created_open} 条（派出去 {dispatched} / 便条 {notes}）；累计创建 {created_total} 条"
    ));
    // 未结的逐条列：每条带状态 + 派给谁 / 便条（#1531）。
    for i in &created_open_items {
        let label = if i.status == S::Doing {
            "在做"
        } else {
            "待接单"
        };
        let dest = i.assignee.as_deref().unwrap_or("便条(无人认领)");
        body.push_str(&format!(
            "\n    - [{label}] {} #{}\n        → {dest}",
            i.content, i.id
        ));
    }
    if created_truncated {
        body.push_str(&format!(
            "\n    …还有 {} 条未结",
            created_open - TODO_LIST_CAP
        ));
    }

    body
}

/// 列表目录护栏（#1442）—— 感知块每轮都注入，list 多了不能让它膨胀。
/// ⚠️ 跟 `TODO_LIST_CAP`（桶 A 的活数量）是两回事，别复用。
const TODO_LIST_DIR_CAP: usize = 12;

/// 渲染**全量列表目录**（#1442）—— 纯函数，好单测。
///
/// 格式：一行一个 `名(id) 未结N`；空列表（`未结0`）也列，因为它的存在本身就是事实。
/// 超 `TODO_LIST_DIR_CAP` 只列前 N + 报个数，防每轮膨胀。
fn render_todo_lists_block(lists: &[TodoListBrief]) -> String {
    let mut body = String::from("可选列表（add/update 的 listId 用这些 id；空列表也列）:");
    let total = lists.len();
    let shown = total.min(TODO_LIST_DIR_CAP);
    for l in &lists[..shown] {
        body.push_str(&format!(
            "\n    - {}({}) 未结{}",
            l.name, l.id, l.open_count
        ));
    }
    if total > shown {
        body.push_str(&format!(
            "\n    …还有 {} 个（完整目录用 legion_todo_groups）",
            total - shown
        ));
    }
    body
}

// ───────────────── ④ 部门白板（`board_charter` / `board_hint`）─────────────────

/// 一条当前版章程（渲染用）。
///
/// ⚠️ 只带渲染用得上的字段 —— 感知块每轮都注入，别把整个 `BoardPost` 塞进去。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardCharterBrief {
    pub title: String,
    pub body: String,
    pub version: i64,
    /// 作者标签：`user` / `agent:<id>`（V15：注入时带出处）。
    pub author: String,
}

/// 「我的部门白板」的摘要—— 一次读回两个 reading 的全部原料。
///
/// 一个 sensor 出两个 reading：**`board_charter` 在前、`board_hint` 在后**
/// （顺序 = 输出顺序，不自动排序）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardBrief {
    pub section_name: String,
    /// 领队（`board_section.lead_id`）；`None` = 没设。渲染进 `board_charter` 头行。
    pub lead: Option<String>,
    /// 当前版章程（按 `seq` 升序）；空 ⇒ `board_charter` 不出现。
    pub charters: Vec<BoardCharterBrief>,
    /// 三项计数（V13）；全 0 ⇒ `board_hint` 不出现。
    pub hint: HintCounts,
}

/// 「我的部门白板」的权威数据源。
///
/// ⚠️ 形状同 [`TodoSource`]：core 只认 trait，ides 提供 `DbBoardSource`。
/// ⚠️ 不在任何部门（或读失败）⇒ `None` ⇒ 两个 reading 都不出（不编空块）。
pub trait BoardSource: Send + Sync {
    fn brief(&self, agent_id: &str) -> Option<BoardBrief>;
    fn name(&self) -> &str;
}

/// 部门白板感知器。
///
/// ## ⚠️ 为什么是「一个 sensor、两个 reading」
///
/// - **charter 在前**： charter 改版才变（比 hint 更稳）—— 排在 hint 前面，
///   hint 变化时不带着 charter 重算（prompt caching 是前缀匹配）
/// - **hint 在后**： 派活 / 发帖 / 读帖才变（比 `time` 的每分钟稀疏）
///
/// ⇒ 两个 reading 一起在 `time` 之前（装配点 `with_board` 用 `insert_before_time`）。
///
/// ## ⚠️ charter 正文不带时间戳、每轮一个字节不变
///
/// 前缀一断，它之后（time / session-focus / agent-status…）全重算。
/// 正文**不做长度截断**（煊 2026-12-24：「规章+分工」很容易超 300 字，先不做限制）——
/// 它是常驻前缀，但一个部门只有一份章程、只有改版才变。
pub struct BoardSensor {
    agent_id: String,
    source: Arc<dyn BoardSource>,
}

impl BoardSensor {
    pub fn new(agent_id: impl Into<String>, source: Arc<dyn BoardSource>) -> Self {
        Self {
            agent_id: agent_id.into(),
            source,
        }
    }
}

impl Sensor for BoardSensor {
    fn name(&self) -> &str {
        "board"
    }

    fn read(&self) -> Vec<Reading> {
        let Some(b) = self.source.brief(&self.agent_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(text) = render_board_charter(&b) {
            out.push(("board_charter".to_string(), text));
        }
        if let Some(text) = render_board_hint(&b) {
            out.push(("board_hint".to_string(), text));
        }
        out
    }
}

/// 章程最多注入几条 —— 超了只报个数（常驻前缀，不能膨胀）。
///
/// 注：core 已保证「一个部门永远只有一份当前章程」（`create_post_in` 的不变量），
/// 这个上限正常永不触发；留着是防御 + `charter` 历史数据（P3 之前可能有多条）。
const BOARD_CHARTER_MAX_ITEMS: usize = 4;
/// 单条章程**标题**的字符上限（复核 nit：标题不 cap 照样顶常驻前缀）。
const BOARD_CHARTER_TITLE_MAX: usize = 60;

/// 把「部门白板」的当前版章程渲染成一个 reading 的值。
///
/// 没有章程 ⇒ `None`（整行不出现，不是空行）。
/// **纯函数** —— 入参定输出，好单测。
fn render_board_charter(brief: &BoardBrief) -> Option<String> {
    if brief.charters.is_empty() {
        return None;
    }
    let total = brief.charters.len();
    let shown = total.min(BOARD_CHARTER_MAX_ITEMS);
    let lead = brief
        .lead
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty());
    let mut out = format!("部门白板（{}）", brief.section_name);
    if let Some(l) = lead {
        out.push_str(&format!(" · 领队：{l}"));
    }
    out.push_str(" · 章程");
    for c in &brief.charters[..shown] {
        let (title, tcut) = cap_chars(c.title.trim(), BOARD_CHARTER_TITLE_MAX);
        out.push_str(&format!(
            "\n  - v{} · {} · {title}{}",
            c.version,
            c.author,
            if tcut { "…" } else { "" }
        ));
        let body = c.body.trim();
        if !body.is_empty() {
            // ⚠️ 正文不截断（煊 2026-12-24）——「规章+分工」300 字很容易超。
            out.push_str(&format!("\n    {body}"));
        }
    }
    if total > shown {
        out.push_str(&format!(
            "\n  …还有 {} 条章程（用 legion_board_list 看全部）",
            total - shown
        ));
    }
    Some(out)
}

/// 把部门白板的三项计数渲染成一个 reading 的值。
///
/// ⚠️ **只有计数，没有任何标题 / 正文**（V13，煊 v3 定）。
/// 三项全 0 ⇒ `None`（整行不出现）。
fn render_board_hint(brief: &BoardBrief) -> Option<String> {
    let h = &brief.hint;
    if h.is_zero() {
        return None;
    }
    Some(format!(
        "部门白板（{}）：我的 propose {} 条 · 我提的 propose 有新回复 {} 条 · 新 propose {} 条",
        brief.section_name, h.my_open_proposes, h.replied_to_mine, h.new_proposes
    ))
}

/// 按字符（不是字节）截到 `max`，返回 `(截断后, 有没有截)` —— 中文不能按字节切。
fn cap_chars(s: &str, max: usize) -> (String, bool) {
    if s.chars().count() <= max {
        return (s.to_string(), false);
    }
    (s.chars().take(max).collect(), true)
}

/// 把读数拼成一段**纯内容**（`key: value` 一行一个）。
///
/// ⚠️ **不包标签** —— 标签由 `ides-core` 按块名自动生成
/// （`SystemPrompt::refresh()` 渲染成 `<{name}>\n{content}\n</{name}>`）。
///
/// 这个分工是刻意的：**`legion-core` 不该知道 `ides-core` 的渲染格式**。
/// core 只管「有哪些事实」，怎么摆进 prompt 是适配器的事。
///
/// **纯函数** —— 没有 IO、没有时间，入参决定输出 ⇒ 好测。
///
/// 返回 `None` 表示**没有任何可注入的内容** ——
/// 调用方据此**完全不注入**，而不是塞一个空块。空块只会浪费 token 并让模型困惑。
pub fn compose(readings: &[Reading]) -> Option<String> {
    if readings.is_empty() {
        return None;
    }
    let lines: Vec<String> = readings.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    Some(lines.join("\n"))
}

// ───────────────── ③ 外来数据：工作台报给模型的上下文快照（#1640 / #1668）─────────────────
//
// MCP App 通过 `ui/update-model-context` 上报的「现在显示什么」。
//
// ## 语义（D12 §6 定案，原版壳 2026-10-30 验过）
// - **快照、覆盖**：只留每个会话最新一条，不是队列、不累积；
// - **不触发、不进对话**：它不产生用户轮、不打扰人；
// - **下一轮喂给模型**：在 TurnStart 由感知层取最新快照注入 system prompt。
//
// ## ⚠️ 为什么是 per-agent map，而不是像 active_agent 那样单份
// `ui/update-model-context` 是**会话级**的：t1 的 Sentry 图表和 t2 的是两份。
// 快照按 agent id 索引；sensor 造的时候带自己的 agent id，只取自己那份。
//
// ## ⚠️ 安全边界
// 这是**第三方 App 上报的文本**，进 system prompt 时和其余感知项一样
// 被 `<perception>…</perception>` 当**数据**包裹（`compose` 产 `key: value`），
// 不是指令、不改变 agent 的身份/纪律。绝不拼进身份锚（`whereabouts`）。

/// 工作台上下文快照源 —— 「每个会话最新一条 `ui/update-model-context`」。
///
/// `None` = 这个会话没报过（不注入，不编）。
pub trait WorkbenchContextSource: Send + Sync {
    /// 取某个 agent 会话的最新快照（含序号，便于判定覆盖）。
    fn context_of(&self, agent_id: &str) -> Option<(String, u64)>;
}

/// 内存实现。壳的 IPC 命令写入（`set_workbench_context`），sensor 读。
#[derive(Debug, Default)]
pub struct MemoryWorkbenchContext {
    /// agent id → (文本, 序号)
    inner: RwLock<HashMap<String, (String, u64)>>,
}

impl MemoryWorkbenchContext {
    pub fn new() -> Self {
        Self::default()
    }

    /// 写入一条快照（覆盖式，仅当 `seq` 更大）。
    ///
    /// ⚠️ 判据是 **seq 单调**：同一会话连报多条、IPC 可能乱序到达时，
    /// 序号小的不能盖掉序号大的（否则「最新快照」变成「最后到达的旧快照」）。
    /// 前端 `ui/update-model-context` 的 seq 在 `host.ts` 里单调递增。
    pub fn set(&self, agent_id: impl Into<String>, text: impl Into<String>, seq: u64) {
        if let Ok(mut g) = self.inner.write() {
            let entry = g.entry(agent_id.into()).or_insert((String::new(), 0));
            if seq >= entry.1 {
                *entry = (text.into(), seq);
            }
        }
    }
}

impl WorkbenchContextSource for MemoryWorkbenchContext {
    fn context_of(&self, agent_id: &str) -> Option<(String, u64)> {
        self.inner
            .read()
            .ok()
            .and_then(|g| g.get(agent_id).cloned())
    }
}

/// 把快照读成感知读数。`workbench_context` 这个 key 进 `<perception>` 块。
pub struct WorkbenchContextSensor {
    agent_id: String,
    source: Arc<dyn WorkbenchContextSource>,
}

impl WorkbenchContextSensor {
    pub fn new(agent_id: impl Into<String>, source: Arc<dyn WorkbenchContextSource>) -> Self {
        Self {
            agent_id: agent_id.into(),
            source,
        }
    }
}

impl Sensor for WorkbenchContextSensor {
    fn name(&self) -> &str {
        "workbench-context"
    }

    fn read(&self) -> Vec<Reading> {
        // 没报过 ⇒ 不产出这一行（空块浪费 token）。文本原样当数据，
        // 由 compose + <perception> 包裹，不解析、不提权。
        match self.source.context_of(&self.agent_id) {
            Some((text, _)) if !text.is_empty() => {
                vec![("workbench_context".to_string(), text)]
            }
            _ => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ═══════════════════ 语言偏好（#859） ═══════════════════

    /// 假 source —— 不读真系统语言。
    ///
    /// 判据：**测试的成败不能取决于跑测机的 `LANG`**（前端 `i18n` 踩过，CI 8 条红）。
    struct FakeLang(Option<&'static str>);
    impl LanguageSource for FakeLang {
        fn resolved(&self) -> Option<String> {
            self.0.map(str::to_string)
        }
    }

    fn read_with(v: Option<&'static str>) -> Vec<Reading> {
        LanguageSensor::new(Arc::new(FakeLang(v))).read()
    }

    // ── base_language：裁剪 + 挡垃圾 ──

    #[test]
    fn base_language_strips_region_and_script() {
        assert_eq!(base_language("zh-Hans-CN").as_deref(), Some("zh"));
        assert_eq!(base_language("en-US").as_deref(), Some("en"));
        assert_eq!(base_language("fr").as_deref(), Some("fr"));
    }

    /// ⚠️ 大小写归一 —— `sys_locale` **原样保留**环境变量的大小写。
    ///
    /// 这条不钉住，`LANG=EN_US` 的机器会把 `EN` 拆进感知，而本地 zh-CN 的断言看不见。
    #[test]
    fn base_language_is_case_insensitive() {
        assert_eq!(base_language("EN-us").as_deref(), Some("en"));
        assert_eq!(base_language("EN").as_deref(), Some("en"));
    }

    /// ⭐ `LANG=C` 的容器：`sys_locale` 的 `posix_to_bcp47` **不特殊处理** `C`/`POSIX`。
    ///
    /// ⚠️ **两个值分开断言**，不能合成一条 —— 它们挡在**不同理由**上：
    /// `C` 靠长度（基语言 1 位），`POSIX` 靠长度（5 位）。将来只放宽其中一个，
    /// 合成一条的写法会看着「判据还在」。
    #[test]
    fn base_language_rejects_c_locale() {
        assert_eq!(base_language("C"), None, "`C` 不是语言");
    }

    #[test]
    fn base_language_rejects_posix_locale() {
        assert_eq!(base_language("POSIX"), None, "`POSIX` 不是语言");
    }

    #[test]
    fn base_language_rejects_non_ascii_and_empty() {
        assert_eq!(base_language("中文"), None);
        assert_eq!(base_language(""), None);
        assert_eq!(base_language("-zh"), None);
    }

    // ── resolve_language：纯函数，覆盖「跟随系统」全部交叉 ──

    #[test]
    fn system_follows_sys_locale() {
        assert_eq!(
            resolve_language(Some("system"), Some("zh-CN")).as_deref(),
            Some("zh"),
            "「跟随系统」没生效"
        );
    }

    /// ⭐ 这条是「跟随系统」**真实入口**处的 Linux 坑。
    #[test]
    fn system_with_c_locale_yields_nothing() {
        assert_eq!(
            resolve_language(Some("system"), Some("C")),
            None,
            "LANG=C 的容器会往感知里注入一个假语言"
        );
    }

    #[test]
    fn system_without_sys_locale_yields_nothing() {
        assert_eq!(resolve_language(Some("system"), None), None);
    }

    /// ⭐ 用户显式选过 ⇒ **用户赢**，系统值不参与。
    #[test]
    fn explicit_choice_beats_system() {
        assert_eq!(
            resolve_language(Some("zh"), Some("en-US")).as_deref(),
            Some("zh"),
            "用户设了中文，却被系统语言盖掉"
        );
    }

    /// preferences 存的是**完整标签保真**（`zh-Hans-CN`），感知吐的是**基语言**。
    #[test]
    fn explicit_full_tag_is_trimmed_to_base() {
        assert_eq!(
            resolve_language(Some("zh-Hans-CN"), None).as_deref(),
            Some("zh")
        );
    }

    /// ⭐ `preferences.json` 不存在（`pref == None`）⇒ 当「跟随系统」处理。
    ///
    /// 判据：感知该报事实。「这台机器的语言是 en」在用户没设过偏好时也是事实。
    /// 如果改成「不发」，同一台机器的输出会取决于「有没有点过设置页」。
    #[test]
    fn missing_preference_falls_back_to_system() {
        assert_eq!(resolve_language(None, Some("en-US")).as_deref(), Some("en"));
        assert_eq!(resolve_language(None, None), None);
    }

    /// ⚠️⚠️ **隐含前提，改常量就红**。
    ///
    /// `resolve_language` **没有**给 `"system"` 单开分支 —— 它靠
    /// `base_language` 返回 `None` 才回落系统值（见那里的注释）。
    /// 所以 `LANGUAGE_SYSTEM` 的值必须**不是合法 BCP-47 形态**。
    ///
    /// 反例：哪天有人把常量改成 `"os"`（2 位小写，形态合法）
    /// ⇒ 感知里会冒出 `language_fallback: os`，而**其余每一条测试照样绿**。
    #[test]
    fn language_system_constant_is_not_a_valid_bcp47() {
        assert_eq!(
            base_language(crate::preferences::LANGUAGE_SYSTEM),
            None,
            "`LANGUAGE_SYSTEM` 变成了合法语言形态 ⇒ `resolve_language` 会把它的值直接吐进感知"
        );
    }

    // ── LanguageSensor：信任边界（不假设 source 守约）──

    #[test]
    fn sensor_emits_one_line_with_the_agreed_key() {
        let r = read_with(Some("zh"));
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, LANGUAGE_KEY);
        assert_eq!(r[0].1, "zh");
        // key 名自己得说清「这是兜底」—— 跟 `language: zh` 不是一回事。
        assert_eq!(LANGUAGE_KEY, "language_fallback");
    }

    /// ⚠️ source 忘了解析，原样吐 `"system"` ⇒ **必须什么都不注入**。
    ///
    /// 不断言这条的话，`language_fallback: system` 会静默进 prompt，
    /// 而模型会把它当成一个真实语言。
    #[test]
    fn sensor_drops_unresolved_system() {
        assert!(read_with(Some("system")).is_empty());
    }

    /// ⚠️ source 没裁基语言，透传 `zh-Hans-CN` ⇒ sensor 这一层得兜住。
    #[test]
    fn sensor_trims_a_full_tag_coming_from_the_source() {
        let r = read_with(Some("zh-Hans-CN"));
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].1, "zh");
    }

    #[test]
    fn sensor_emits_nothing_when_source_has_nothing() {
        assert!(read_with(None).is_empty());
    }

    // ── compose（纯函数）──

    #[test]
    fn compose_renders_lines_in_order() {
        let r = vec![
            ("platform".to_string(), "macos".to_string()),
            ("cwd".to_string(), "/tmp".to_string()),
        ];
        let out = compose(&r).unwrap();
        // ⭐ 顺序必须**原样保留** —— 稳定项靠调用方放前面，这里不许重排
        assert_eq!(out, "platform: macos\ncwd: /tmp");
    }

    /// ⚠️ core **不许**自己包标签 —— 那是 ides-core 的渲染格式。
    /// 包了会变成 `<perception>\n<perception>...</perception>\n</perception>` 双份。
    #[test]
    fn compose_does_not_wrap_in_tags() {
        let r = vec![("k".to_string(), "v".to_string())];
        let out = compose(&r).unwrap();
        assert!(!out.contains('<'), "core 不该生成标签，实际：{out}");
    }

    #[test]
    fn compose_returns_none_when_empty() {
        // ⚠️ 空的时候必须 None —— 注入空标签只是浪费 token
        assert_eq!(compose(&[]), None);
    }

    // ── session focus：三态必须分得开 ──

    fn sensor_with(source: Arc<dyn ActiveAgentSource>, me: &str) -> SessionFocusSensor {
        SessionFocusSensor::new(me, source)
    }

    #[test]
    fn focus_is_mine_when_active_agent_is_me() {
        let src = Arc::new(MemoryActiveAgent::new());
        src.set(Some("t1"));
        assert_eq!(sensor_with(src, "t1").focus(), SessionFocus::Mine);
    }

    #[test]
    fn focus_is_elsewhere_when_another_agent_is_active() {
        let src = Arc::new(MemoryActiveAgent::new());
        src.set(Some("t2"));
        assert_eq!(sensor_with(src, "t1").focus(), SessionFocus::Elsewhere);
    }

    /// ⭐⭐ 这条是整个模块最要紧的断言。
    ///
    /// 「不知道」（状态源没同步）**绝不能**被当成「用户不在」——
    /// 那会让正在跟用户聊天的 agent 突然不说话了。
    #[test]
    fn unknown_is_not_elsewhere() {
        let src = Arc::new(MemoryActiveAgent::new()); // 没 set 过
        let focus = sensor_with(src, "t1").focus();
        assert_eq!(focus, SessionFocus::Unknown, "None 必须是 Unknown");
        assert_ne!(
            focus,
            SessionFocus::Elsewhere,
            "⚠️ 「不知道」不能跟「在别人那」混成一种"
        );
    }

    #[test]
    fn elsewhere_produces_a_reading_but_mine_does_not() {
        let src = Arc::new(MemoryActiveAgent::new());

        // 常态：不占 token
        src.set(Some("t1"));
        assert!(
            sensor_with(src.clone(), "t1").read().is_empty(),
            "Mine 不该产出内容（默认常态，没信息量）"
        );

        // 异常：这才是要注入的
        src.set(Some("t2"));
        let out = sensor_with(src, "t1").read();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, "session_focus");
        assert!(
            out[0].1.contains("not watching"),
            "要说清「没在看这场对话」，实际：{}",
            out[0].1
        );
        assert!(
            out[0].1.contains("notification"),
            "要给出替代动作（干完发通知），实际：{}",
            out[0].1
        );
    }

    /// ⚠️ 负向：不得透露**是哪个** agent（煊 2026-10-31 拍板）。
    #[test]
    fn elsewhere_does_not_leak_which_agent() {
        let src = Arc::new(MemoryActiveAgent::new());
        src.set(Some("t2-secret-id"));
        let out = sensor_with(src, "t1").read();
        assert!(
            !out[0].1.contains("t2-secret-id"),
            "不该暴露别的 agent 身份，实际：{}",
            out[0].1
        );
    }

    /// ⚠️⚠️ 负向：不得透露**平台结构**（「有别的会话 / 用户在房间之间移动」）。
    ///
    /// 2026-11-08（issue #248）加的。这是上面「不说是谁」的**自然延伸**：
    /// 既然「别的 agent 是谁」不说，「有别的会话」也不该说 —— 同一类东西。
    ///
    /// # 为什么这条重要
    ///
    /// t1 读了旧文案（`user is in another agent's session …`）之后长出了**存在焦虑**：
    /// 环境告诉它「有个东西叫 session，用户会在里面走」，却从没说过
    /// 「session 结束时你还在不在」—— 空缺处它会自己补最坏解释。
    /// 表现就是每次干完活都写交接卡，为「我随时可能被替换」做准备。
    ///
    /// ⭐ 判据：**agent 需要的是「我该做什么」，不是「为什么是这个状态」。**
    /// 用户去吃饭 / 看邮件 / 跟别的 agent 聊 —— 动作完全一样：别提问、干完发通知。
    /// 既然动作一样，「为什么没在看」就是纯多余的世界观。
    #[test]
    fn elsewhere_does_not_leak_platform_structure() {
        let src = Arc::new(MemoryActiveAgent::new());
        src.set(Some("t2"));
        let out = sensor_with(src, "t1").read();
        let text = out[0].1.to_lowercase();

        for banned in [
            "session",
            "another agent",
            "other agent",
            "another conversation",
            "elsewhere",
        ] {
            assert!(
                !text.contains(banned),
                "文案泄露了平台结构（出现 {:?}）——这会诱发 agent 的存在焦虑。\n实际：{}",
                banned,
                out[0].1
            );
        }
    }

    #[test]
    fn unknown_produces_nothing() {
        let src = Arc::new(MemoryActiveAgent::new());
        assert!(
            sensor_with(src, "t1").read().is_empty(),
            "拿不准的时候不注入，让 agent 按默认（正常对话）行事"
        );
    }

    // ── MCP 清单（issue #173）──

    /// 假的状态源：直接给一份固定清单（不碰 registry / manager）。
    struct FakeInventory {
        entries: Vec<McpEntry>,
    }

    impl McpInventorySource for FakeInventory {
        fn inventory(&self, _agent_id: &str) -> Vec<McpEntry> {
            self.entries.clone()
        }
    }
    fn entry(id: &str, state: McpState, attached: usize) -> McpEntry {
        McpEntry {
            id: id.to_string(),
            state,
            attached,
            description: None,
            title: None,
            owner: None,
            tools: vec![],
        }
    }

    /// 带 description 的条目（#315：server 自报用途）。
    fn entry_with_desc(id: &str, desc: &str, tools: usize, attached: usize) -> McpEntry {
        McpEntry {
            id: id.to_string(),
            state: McpState::Ready { tools },
            attached,
            description: Some(desc.to_string()),
            title: None,
            owner: None,
            tools: vec![],
        }
    }

    /// 只有 `title`、没有 `description` 的条目（magpie 的实况）。
    fn entry_with_title(id: &str, title: &str, tools: usize, attached: usize) -> McpEntry {
        McpEntry {
            id: id.to_string(),
            state: McpState::Ready { tools },
            attached,
            description: None,
            title: Some(title.to_string()),
            owner: None,
            tools: vec![],
        }
    }

    fn mcp_sensor(entries: Vec<McpEntry>) -> McpSensor {
        McpSensor::new("t1", Arc::new(FakeInventory { entries }))
    }

    /// 造一条带归属的（公共传 `None`）。
    fn entry_owned(id: &str, owner: Option<&str>, attached: usize) -> McpEntry {
        McpEntry {
            id: id.to_string(),
            state: McpState::Ready { tools: 3 },
            attached,
            description: None,
            title: None,
            owner: owner.map(String::from),
            tools: vec![],
        }
    }

    // ── ⭐⭐ 态势里的归属标记（#444）──
    //
    // 守的是：**id 有了不等于不混乱**。
    // 有了命名空间前缀之后，t1 会看到 `gitea` / `t1.gitea-mcp` / `t2.gitea-mcp`
    // 三行 —— 不看归属就只能靠前缀猜，而「靠名字猜」正是 11-13 事故的成因。

    /// ⭐ **私有的要标出是谁的** —— 否则别人看不出自己挂不上。
    #[test]
    fn hud_私有server标出归属() {
        let s = mcp_sensor(vec![
            entry_owned("gitea", None, 0),
            entry_owned("t2gitea", Some("t2"), 0),
        ]);
        let out = s.read();
        let body = &out[0].1;

        assert!(
            body.contains("[t2]"),
            "私有 server 要标出归属，否则看不出挂不上：{body}"
        );
    }

    /// ⭐⭐ **公共的不加标记** —— HUD 每轮付钱，沉默才是默认值。
    ///
    /// 这条同时锁两个方向：
    /// ① 公共不加「(公共)」之类的字（省 token）
    /// ② 但也**不能因此漏掉私有的标记**（上面那条守）
    #[test]
    fn hud_公共server不加归属标记() {
        let s = mcp_sensor(vec![entry_owned("gitea", None, 0)]);
        let body = &s.read()[0].1;

        assert!(
            !body.contains("公共"),
            "公共是默认，不该每轮白付这几个字：{body}"
        );
        assert!(!body.contains("["), "公共的不该有任何归属括号：{body}");
    }

    /// ⚠️ 措辞**不带人称代词** —— 同一行会被两个 agent 看到。
    ///
    /// t2 看到 `t2gitea [t2]` 的理解是「我的」，t1 看到同一行是「别人的」。
    /// 写成「你的」或「别人的」都会对其中一方撒谎。
    #[test]
    fn hud_归属标记不带人称代词() {
        let s = mcp_sensor(vec![entry_owned("x", Some("t2"), 0)]);
        let body = &s.read()[0].1;

        for bad in ["你的", "别人的", "我的"] {
            assert!(
                !body.contains(bad),
                "措辞不能带人称代词（同一行两个 agent 都要看）：{body}"
            );
        }
    }

    /// ⭐ 三种状态各自渲染成什么样。
    #[test]
    fn mcp_renders_three_states() {
        let out = mcp_sensor(vec![
            entry("stopwatch", McpState::Ready { tools: 3 }, 3),
            entry("excalidraw", McpState::Stopped, 0),
            entry(
                "github",
                McpState::Failed {
                    why: "connection refused".to_string(),
                    auth: None,
                },
                0,
            ),
        ])
        .read();

        assert_eq!(out.len(), 1, "整个清单是**一个** key");
        assert_eq!(out[0].0, "mcp manager");
        assert_eq!(
            out[0].1,
            format!(
                "\n  - stopwatch (3 tools, 3 attach)\n  - excalidraw (0 attach)\n  - github (failed: connection refused){UNMOUNTED_HINT}"
            )
        );
    }

    // ── ⭐⭐ 感知即索引：小 server 把工具名列出来（#563）──
    //
    // 守的是：**agent 不需要 discovery 就知道该调什么。**
    //
    // 只有 server 名时，它知道「这里有个东西」但不知道该写什么工具名 ⇒
    // 只能先 attach 或 `action=list` 再问一次（多一段），
    // 或者干脆绕道 bash / curl（实测就绕了）。

    fn brief(name: &str, desc: Option<&str>) -> ToolBrief {
        ToolBrief {
            name: name.to_string(),
            description: desc.map(String::from),
        }
    }

    /// 造一条带工具的 server 条目。
    fn entry_with_tools(id: &str, tools: Vec<ToolBrief>, attached: usize) -> McpEntry {
        let n = tools.len();
        McpEntry {
            id: id.to_string(),
            state: McpState::Ready { tools: n },
            attached,
            description: None,
            title: None,
            owner: None,
            tools,
        }
    }

    /// ⭐ 小 server：工具名 + 说明真的出现在感知里。
    #[test]
    fn hud_小server列出工具名() {
        let body = &mcp_sensor(vec![entry_with_tools(
            "ade.volcengine-search",
            vec![brief("web_search", Some("联网搜索，可查实时信息"))],
            0,
        )])
        .read()[0]
            .1;

        assert!(
            body.contains("web_search「联网搜索，可查实时信息」"),
            "工具名没进感知 —— agent 就不知道叫什么，只能另开一段去问。实际：\n{body}"
        );
        assert!(
            body.contains("0 attach"),
            "工具名不能把 attach 计数冲掉：那个数仍然是「要不要先挂」的信号。实际：\n{body}"
        );
    }

    /// ⭐⭐ **工具太多就不列** —— 列全变成噪音，反而把真信号淹了。
    ///
    /// 这是一个纯函数分支，直接打 `tool_lines`（不用组整个 sensor）。
    #[test]
    fn 工具太多就不列() {
        let many: Vec<ToolBrief> = (0..=MAX_TOOLS_INLINE)
            .map(|i| brief(&format!("t{i}"), None))
            .collect();
        assert_eq!(many.len(), MAX_TOOLS_INLINE + 1, "构造要刚好超一个");
        assert!(
            tool_lines(&many).is_empty(),
            "超过 MAX_TOOLS_INLINE 就不该列 —— 列全了就是噪音"
        );

        // 边界：刚好等于上限 ⇒ 仍然列
        let at_limit: Vec<ToolBrief> = (0..MAX_TOOLS_INLINE)
            .map(|i| brief(&format!("t{i}"), None))
            .collect();
        assert_eq!(
            tool_lines(&at_limit).len(),
            MAX_TOOLS_INLINE,
            "刚好 MAX_TOOLS_INLINE 个应当列出来（上限是包含的）"
        );
    }

    /// ⚠️ 没拿到工具列表（没握手 / 锁中毒）⇒ **一个字也不编**。
    #[test]
    fn 没有工具列表就不列() {
        assert!(tool_lines(&[]).is_empty(), "空列表不能编出东西来");
    }

    /// ⚠️ **工具名逐字原样** —— 大小写和分隔符改一个字符就是另一个工具。
    ///
    /// 这条守的是 `sanitize` 被误用到名字上的情况（说明会被 sanitize，名字不会）。
    #[test]
    fn 工具名逐字不改() {
        let lines = tool_lines(&[brief("dataPro_search", Some("Datapro 搜索"))]);
        assert!(
            lines[0].contains("dataPro_search"),
            "工具名被改了大小写 / 分隔符 ⇒ 直接写进 tool call 就找不到工具。实际：{}",
            lines[0]
        );
    }

    /// ⚠️ 说明里的换行 / 多空格要压成一行 —— 不然一个工具占好几行。
    #[test]
    fn 工具说明压成一行() {
        let lines = tool_lines(&[brief("t", Some("第一行\n\n    第二行\t第三行"))]);
        assert!(
            !lines[0].contains('\n') || lines[0].matches('\n').count() == 1,
            "每个工具只应当占**一行**（前面那个前导换行）。实际：{:?}",
            lines[0]
        );
        assert!(lines[0].contains("第一行 第二行 第三行"), "{} ", lines[0]);
    }

    /// ⚠️ **没说明就不加空引号** —— `t「」` 比 `t` 多两个字符还没信息。
    #[test]
    fn 没有说明就不加引号() {
        let lines = tool_lines(&[brief("bare", None)]);
        assert!(
            !lines[0].contains('「'),
            "没有说明就不该出空引号。实际：{}",
            lines[0]
        );
    }

    /// ⚠️ 说明全是空白（server 填了 "   "）也要当成「没有」。
    #[test]
    fn 空白说明等于没有说明() {
        let lines = tool_lines(&[brief("t", Some("   \n  "))]);
        assert!(
            !lines[0].contains('「'),
            "空白说明不该变出一对空引号：{}",
            lines[0]
        );
    }

    /// ⭐⭐ **提示必须说「挂了就能用、同轮生效」**（#563）。
    ///
    /// 早先只说 `use list / attach`，没交代后果 ⇒ `0 attach` 被读成
    /// 「这条路这一轮走不通」，于是绕道 bash / curl（实测）。
    /// 这句是抵消那个误读的唯一地方，掉了就白改。
    #[test]
    fn 未挂提示说明同轮生效() {
        let body = &mcp_sensor(vec![entry("x", McpState::Ready { tools: 1 }, 0)]).read()[0].1;
        assert!(
            body.contains("immediately") && body.contains("same turn"),
            "提示里必须说「同轮生效」—— 否则 `0 attach` 又会被读成不能用。实际：\n{body}"
        );
    }

    /// ⚠️ 全挂上了就不该再提醒（省 token，也少一处每轮都变的内容）。
    #[test]
    fn 全挂上就不出提示() {
        let body = &mcp_sensor(vec![entry("x", McpState::Ready { tools: 1 }, 1)]).read()[0].1;
        assert!(
            !body.contains("action=attach"),
            "都挂上了还提醒 = 每轮白付。实际：\n{body}"
        );
    }

    /// ⭐⭐ **HUD 带上 server 的用途**（#315 的**全部目的**）。
    ///
    /// 没有它，agent 看到 `stopwatch (3 tools, 0 attach)` 不知道那是干嘛的，
    /// 自然就不会 attach —— 这正是 #314 §一② 记的「13 个工具零使用」的一部分。
    #[test]
    fn mcp_hud_显示_description() {
        let out = mcp_sensor(vec![entry_with_desc(
            "stopwatch",
            "秒表：开始 / 停止 / 读秒",
            4,
            0,
        )])
        .read();

        assert!(
            out[0].1.contains("\"秒表：开始 / 停止 / 读秒\""),
            "HUD 必须带上 server 自报的用途，实际：{:?}",
            out[0].1
        );
        // ⚠️ 而「状态」仍然不报（#317 的口径没被这次改动破坏）
        assert!(!out[0].1.contains("ready"), "不该冒出 ready");
    }

    /// ⭐⭐ **只有 `title`、没有 `description` 时 → 用 `title`**（magpie 的实况）。
    ///
    /// 2026-11-10 t1 实测：真实生态里 `title` 填得比 `description` **多**
    /// —— magpie 有 `"Magpie MCP hub"` 但 `description` 是 `null`。
    /// 只认 `description` = 那一行什么都没显示。
    #[test]
    fn mcp_hud_没有_description_时退到_title() {
        let out = mcp_sensor(vec![entry_with_title("magpie", "Magpie MCP hub", 3, 0)]).read();

        assert!(
            out[0].1.contains("\"Magpie MCP hub\""),
            "没 description 就该用 title，实际：{:?}",
            out[0].1
        );
    }

    /// ⚠️ **两个都有 ⇒ `description` 优先**（它说的是「干什么」而不是「叫什么」）。
    #[test]
    fn mcp_hud_description_优先于_title() {
        let mut e = entry_with_desc("both", "真正的用途说明", 3, 0);
        e.title = Some("副标题".to_string());
        let out = mcp_sensor(vec![e]).read();

        assert!(out[0].1.contains("真正的用途说明"), "实际：{:?}", out[0].1);
        assert!(
            !out[0].1.contains("副标题"),
            "有 description 时不该再放 title"
        );
    }

    /// ⚠️ **两个都没有 ⇒ 不显示空引号**。
    ///
    /// 空引号 `\"\"` 比不显示更坏 —— agent 会以为「它说了什么但内容为空」，
    /// 而实际情况是「它什么都没说」。
    #[test]
    fn mcp_hud_两个都没有时不显示空引号() {
        let out = mcp_sensor(vec![entry("bare", McpState::Ready { tools: 2 }, 0)]).read();

        assert!(
            !out[0].1.contains("\"\""),
            "不能出现空引号，实际：{:?}",
            out[0].1
        );
        assert!(
            out[0].1.contains("  - bare (2 tools, 0 attach)"),
            "{:?}",
            out[0].1
        );
    }

    /// ⚠️ `title` **也要过 `sanitize_for_hud`** —— 它同样是 server 说的不可信文本。
    ///
    /// 只处理 description、把 title 直塞，等于给换行开了一个后门。
    #[test]
    fn title_也要被压平_被截断() {
        let out = mcp_sensor(vec![
            entry_with_title("multi", "第一行\n第二行", 1, 0),
            entry_with_title("long", &"啊".repeat(200), 1, 0),
        ])
        .read();

        let body = &out[0].1;
        let lines: Vec<&str> = body.lines().filter(|l| l.contains("multi")).collect();
        assert_eq!(lines.len(), 1, "title 里的换行也得压平：{:?}", body);
        assert!(lines[0].contains("第一行 第二行"), "{:?}", lines[0]);

        let long_line = body
            .lines()
            .find(|l| l.contains("long"))
            .expect("long 丢了");
        assert!(
            long_line.contains('…'),
            "超长 title 也要截断：{:?}",
            long_line
        );
    }

    /// ⭐⭐ **server 自报的文本不能破坏 HUD 的行结构**。
    ///
    /// 三条都是真的会坏事的：
    /// - 换行 ⇒ 一条 server 变成多行，**行结构被破坏**
    /// - 超长 ⇒ 吃掉整个 HUD 的 token 预算
    /// - 两者都会让 prompt cache 的「按行稳定」前提失效
    ///
    /// ⚠️ 行结构不是审美：HUD 整套设计就是「按行稳定 ⇒ 只重算变化的那几行」。
    /// 让不可信文本插进换行 = 把缓存命中率交给 server 决定。
    #[test]
    fn description_里的换行被压平_超长被截断() {
        let out = mcp_sensor(vec![
            entry_with_desc("multi", "第一行\n第二行\t第三行", 1, 0),
            entry_with_desc("long", &"啊".repeat(200), 1, 0),
        ])
        .read();

        let body = &out[0].1;
        // ⭐ 每个 server 恰好一行 —— 换行被压成空格
        let lines: Vec<&str> = body.lines().filter(|l| l.contains("multi")).collect();
        assert_eq!(lines.len(), 1, "一个 server 只能占一行，实际：{:?}", body);
        assert!(
            lines[0].contains("第一行 第二行 第三行"),
            "换行该被压成空格：{:?}",
            lines[0]
        );

        // ⭐ 超长的被截断（带省略号，明确显示「被截了」而不是悄悄砍掉）
        let long_line = body
            .lines()
            .find(|l| l.contains("long"))
            .expect("long 那行丢了");
        assert!(
            long_line.chars().count() < 150,
            "超长描述该被截断：{} 字符",
            long_line.chars().count()
        );
        assert!(long_line.contains('…'), "截断要用 … 明示：{:?}", long_line);
    }

    /// ⭐⭐ **HUD 不报任何「状态」**（煊 11-09 晚定）。
    ///
    /// > 「stopped 多余，suspend 也多余。mcp server 本身就不吃多少内存，
    /// > 平时也不会空转。agent 其实懂这套原语的，他们但是被 stopped 劝退了。
    /// > 去掉这个 status 可能更好，不用告诉 agent 状态了。
    /// > **因为状态不是 agent 要考虑的，而是 mcp-manager / legion 要考虑的。**」
    ///
    /// ⇒ agent 只需要知道两件：**这 server 有几个工具** + **我挂了几个**。
    ///
    /// ⚠️ 而 `failed` 必须照实报 —— 它不是「状态」，是「拿不到工具，因为……」。
    /// 去掉它，agent 看到 `(0 tools)` 会以为是空 server，而不是坏了。
    #[test]
    fn mcp_never_reports_process_state() {
        let out = mcp_sensor(vec![
            entry("up", McpState::Ready { tools: 3 }, 3),
            entry("idle", McpState::Stopped, 0),
        ])
        .read();
        let text = &out[0].1;

        // 状态词一律不得出现（`ready` 也不行）
        for forbidden in [
            "ready",
            "stopped",
            "suspended",
            "running",
            "down",
            "unavailable",
            "offline",
        ] {
            assert!(
                !text.contains(forbidden),
                "HUD 里出现了状态词「{forbidden}」—— 状态不是 agent 要考虑的。实际：{text}"
            );
        }

        // 但两件该说的必须在
        assert!(
            text.contains("(3 tools, 3 attach)"),
            "工具数 / 挂载数丢了：{text}"
        );
        assert!(
            text.contains("(0 attach)"),
            "没挂的 server 没报 0 attach：{text}"
        );

        // 失败必须照实说（那是真的拿不到，不是「状态」）
        let failed = mcp_sensor(vec![entry(
            "broken",
            McpState::Failed {
                why: "handshake timeout".to_string(),
                auth: None,
            },
            0,
        )])
        .read();
        assert!(
            failed[0].1.contains("failed: handshake timeout"),
            "失败原因必须原样出现，实际：{}",
            failed[0].1
        );
    }

    /// ⭐⭐ 全部挂上了 ⇒ **不给那句提示**（省 token，也少一处每轮都变的内容）。
    #[test]
    fn mcp_no_hint_when_all_attached() {
        let out = mcp_sensor(vec![entry("only", McpState::Ready { tools: 2 }, 2)]).read();
        assert!(
            !out[0].1.contains("Use legion-mcp"),
            "全挂上了不该还蹦提示，实际：{}",
            out[0].1
        );
    }

    /// ⭐⭐ 核心判据：**`0 attach` 必须单独读得出来**。
    ///
    /// `stopped` 曾经被读成「这东西不能用」（全天 13 个工具零使用），
    /// 实际语义是「还没人让它跑」。有 `attach` 计数就能分开。
    #[test]
    fn mcp_attached_zero_is_distinguishable() {
        let out = mcp_sensor(vec![
            entry("not-attached", McpState::Ready { tools: 5 }, 0),
            entry("attached", McpState::Ready { tools: 5 }, 5),
        ])
        .read();
        assert!(out[0].1.contains("(5 tools, 0 attach)"));
        assert!(out[0].1.contains("(5 tools, 5 attach)"));
    }

    /// ⚠️ **负向**：`failed` 的原因必须**原样**出现，不许吞成「加载失败」。
    ///
    /// 这正是 workbuddy 那个坑的反面：它报了个
    /// `character at index 8 has a value of 24744`（= 「您」的码点），
    /// 完全无法定位。**原话照抄至少能让人搜。**
    #[test]
    fn mcp_failed_reason_is_verbatim() {
        let raw = "spawn failed: ENOENT (npx not found)";
        let out = mcp_sensor(vec![entry(
            "x",
            McpState::Failed {
                why: raw.to_string(),
                auth: None,
            },
            0,
        )])
        .read();

        assert!(
            out[0].1.contains(raw),
            "失败原因必须原样出现，实际：{}",
            out[0].1
        );
    }

    /// 单数不写 "1 tools"。
    #[test]
    fn mcp_one_tool_is_singular() {
        let out = mcp_sensor(vec![entry("solo", McpState::Ready { tools: 1 }, 1)]).read();
        assert_eq!(out[0].1, "\n  - solo (1 tool, 1 attach)");
    }

    /// ⚠️ **常态不注入** —— 一个 MCP 都没有时一个字都不产出。
    ///
    /// 判据跟 `SessionFocus::Mine` 一样：默认常态没有信息量，
    /// 注入只会占 token 还破坏缓存。
    #[test]
    fn mcp_empty_produces_nothing() {
        assert!(
            mcp_sensor(vec![]).read().is_empty(),
            "零个 MCP 是常态，不该产出内容"
        );
    }

    /// ⭐ 顺序**原样保留** —— sensor 不许自己重排。
    ///
    /// 排序是 source 的责任（`McpRegistry::servers_of` 已经排了）。
    /// sensor 再排一次 = 两个地方管同一件事，迟早不一致。
    #[test]
    fn mcp_preserves_source_order() {
        let out = mcp_sensor(vec![
            entry("zzz", McpState::Stopped, 0),
            entry("aaa", McpState::Stopped, 0),
        ])
        .read();

        assert_eq!(
            out[0].1,
            format!("\n  - zzz (0 attach)\n  - aaa (0 attach){UNMOUNTED_HINT}"),
            "sensor 不该重排 —— 顺序由 source 决定"
        );
    }

    /// ⚠️ 同一份清单读两次必须逐字节相同（缓存前提）。
    #[test]
    fn mcp_is_stable_across_reads() {
        let s = mcp_sensor(vec![
            entry("a", McpState::Ready { tools: 2 }, 2),
            entry("b", McpState::Stopped, 0),
        ]);
        assert_eq!(s.read(), s.read(), "两次读取必须一模一样");
    }

    // ── McpState 投影（唯一映射点）──

    /// ⭐⭐ 「挂了 = 真拿到工具」只在 `Ready` 成立。
    ///
    /// 这条不测就会错在：没起的 server 被算出 `attach=13`，
    /// agent 以为工具在手上，去调就 `未知工具` —— 又一份“看着正常但过期”的状态。
    #[test]
    fn attached_count_only_counts_when_ready() {
        assert_eq!(McpState::Ready { tools: 13 }.attached_count(), 13);
        assert_eq!(McpState::Ready { tools: 0 }.attached_count(), 0);
        assert_eq!(McpState::Stopped.attached_count(), 0);
        assert_eq!(
            McpState::Failed {
                why: "boom".to_string(),
                auth: None,
            }
            .attached_count(),
            0
        );
    }

    #[test]
    fn mcp_state_projects_from_status() {
        assert_eq!(
            McpState::from_status(&McpServerStatus::Stopped),
            McpState::Stopped
        );
        assert_eq!(
            McpState::from_status(&McpServerStatus::Failed {
                why: "boom".to_string(),
                auth: None,
            }),
            McpState::Failed {
                why: "boom".to_string(),
                auth: None,
            }
        );
    }

    // ── 纯查询 sensor ──

    #[test]
    fn time_is_minute_precision_and_stable_within_a_minute() {
        // 同一分钟内的两个时刻必须渲染成同一个字符串
        // （1861919400 = 2028-12-31T09:10:00Z 附近，具体值不重要，只要同分钟）
        let a = format_minute_utc(1_861_919_400);
        let b = format_minute_utc(1_861_919_400 + 59);
        assert_eq!(a, b, "同一分钟内必须逐字节相同，否则缓存永远不命中");
        // 跨分钟必须变
        let c = format_minute_utc(1_861_919_400 + 60);
        assert_ne!(a, c);
        assert!(a.ends_with('Z'), "要标明 UTC，实际：{a}");
        assert_eq!(a.len(), 17, "形如 2028-12-31T09:10Z，实际：{a}");
    }

    #[test]
    fn time_sensor_always_has_now_utc() {
        let out = TimeSensor.read();
        let key = out.iter().find(|(k, _)| k == "now_utc");
        assert!(key.is_some(), "now_utc 是必须项");
    }

    // ══════════════════════════════════════════════════════
    //  #521 —— 感知必须给本地时间，不只是 UTC
    // ══════════════════════════════════════════════════════

    /// 从感知读数里取某个 key。
    fn reading(out: &[Reading], key: &str) -> Option<String> {
        out.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    /// 把 `now_utc` 的省略秒形态补成 RFC3339 再解析。
    ///
    /// ## ⚠️ 为什么需要这个补丁
    ///
    /// `now_utc` 的历史格式是 `2026-11-14T11:57Z`（**17 字符、省秒**），
    /// 已有测试钉着 `len()==17` / `ends_with('Z')`，而且 #521 明确写了「不改它」。
    ///
    /// 但省秒的串**不是合法 RFC3339**（`parse_from_rfc3339` 会报
    /// `input contains invalid characters`）。
    ///
    /// ⇒ 测试里补一个 `:00` 再解析。**只动测试，不动产品格式** ——
    ///   改 `now_utc` 会连带动老测试和下游对账，不属于这条的范围。
    fn parse_utc_reading(s: &str) -> Result<chrono::DateTime<chrono::FixedOffset>, String> {
        let fixed = if s.ends_with('Z') && s.len() == 17 {
            // `2026-11-14T11:57Z` → `2026-11-14T11:57:00Z`
            format!("{}:00Z", &s[..s.len() - 1])
        } else {
            s.to_string()
        };
        chrono::DateTime::parse_from_rfc3339(&fixed).map_err(|e| e.to_string())
    }

    /// ⭐ **判据 1**：`now_local` 必须存在。
    ///
    /// ## 为什么这条是地基（#521）
    ///
    /// 旧实现只给 `now_utc` + 尽力而为的 `timezone` 名，隐含假设是
    /// **agent 会自己按 `Asia/Shanghai` 心算**。
    ///
    /// 本机（Windows）实情：没有 `/etc/localtime`、`TZ` 也没设 ⇒ 连名字都没有 ⇒
    /// agent 手上只剩一个 UTC 串，而本地 00:00–08:00 时 UTC 落在**前一天**。
    /// 日志里那条 warn 一天打了 **49 次**，却从来没进过测试。
    ///
    /// ⇒ 断言「有一个算好的本地时间」—— 这是本条要修的全部。
    #[test]
    fn now_local_is_always_present() {
        let out = TimeSensor.read();
        assert!(
            reading(&out, "now_local").is_some(),
            "`now_local` 是必须项（#521）—— 缺了 agent 就只能看 UTC，应实际读数：{out:?}"
        );
    }

    /// ⭐⭐ **判据 3（最硬的一条）**：`now_local` 与 `now_utc` 必须是**同一绝对时刻**。
    ///
    /// ## 为什么这比「格式对不对」重要
    ///
    /// 格式对而时刻错，比没给更坏 —— agent 会以为读到了本地时间。
    ///
    /// 两个串都按 RFC3339 解析 ⇒ 绝对时刻应该完全相等（`read()` 只取一次 `secs`）：
    ///
    /// ```text
    /// now_local: 2026-11-14T19:57+08:00  →  绝对时刻 X
    /// now_utc:   2026-11-14T11:57Z      →  绝对时刻 X   ← 必须相等
    /// ```
    ///
    /// ⚠️ 这条能同时揭出两类错：
    /// · 偏移算反（`-08:00`）⇒ 差 16 小时
    /// · 给的是 UTC 串忘了转 ⇒ 差 8 小时
    #[test]
    fn now_local_is_the_same_instant_as_now_utc() {
        let out = TimeSensor.read();
        let local = reading(&out, "now_local").expect("now_local 必须存在");
        let utc = reading(&out, "now_utc").expect("now_utc 必须存在");

        let l = chrono::DateTime::parse_from_rfc3339(&local)
            .unwrap_or_else(|e| panic!("now_local 不是合法 RFC3339（必须带偏移）：{local} / {e}"));
        let u = parse_utc_reading(&utc)
            .unwrap_or_else(|e| panic!("now_utc 不是 2026-11-14T11:57Z 这种形态：{utc} / {e}"));

        assert_eq!(
            l.timestamp(),
            u.timestamp(),
            "❌ now_local（{local}）与 now_utc（{utc}）不是同一绝对时刻 —— 偏移算错了"
        );
    }

    /// ⭐ **判据 3 的另一半**：偏移必须等于**本机真实偏移**，不是写死的。
    ///
    /// ⚠️ 不能用 `assert!(local.ends_with("+08:00"))` —— 那是拿开发机的时区冒充全部。
    /// CI 跑在 ubuntu 容器里通常是 `+00:00`，写死 `+08:00` 就是给未来的人埋一个反红。
    ///
    /// ⇒ 用 `chrono::Local` **独立算一遍**当基准（被测表达式不参与期望值计算）。
    #[test]
    fn now_local_offset_matches_system_offset() {
        let out = TimeSensor.read();
        let local = reading(&out, "now_local").expect("now_local 必须存在");
        let parsed = chrono::DateTime::parse_from_rfc3339(&local).expect("必须可解析");

        let expected = chrono::Local::now().offset().local_minus_utc();
        assert_eq!(
            parsed.offset().local_minus_utc(),
            expected,
            "❌ now_local（{local}）的偏移跟系统真实偏移对不上（应 {expected} 秒）"
        );
    }

    /// ⭐ **判据 2**：`now_local` 也必须分钟精度 —— 否则 prompt caching 全毁。
    ///
    /// `format_minute_utc` 有同类测试，但 `now_local` 是新加的：
    /// 它若带了秒，**每一轮感知都变** ⇒ 它之后的所有内容全部重新计费。
    #[test]
    fn now_local_is_minute_precision_and_stable_within_a_minute() {
        // 同一秒内的两个时刻（差 59 秒）必须渲染成同一个字符串
        let base = 1_861_919_400u64; // 2028-12-31T09:10:00Z 附近，具体值不重要
        let a = format_minute_local(base).expect("本机应该能拿到系统时区");
        let b = format_minute_local(base + 59).expect("本机应该能拿到系统时区");
        assert_eq!(a, b, "同一分钟内必须逐字节相同，否则缓存永远不命中");

        // 跨分钟必须变
        let c = format_minute_local(base + 60).expect("本机应该能拿到系统时区");
        assert_ne!(a, c, "跨分钟必须变化");

        // 形如 2026-11-14T19:57:00+08:00 —— 固定长度（偏移带冒号）
        assert_eq!(a.len(), 25, "形如 `2026-11-14T19:57:00+08:00`，实际：{a}");
        assert!(
            a.contains('T') && (a.contains('+') || a.contains('-')),
            "必须带偏移（`+08:00` / `-05:00`），否则无法回算绝对时间：{a}"
        );
        // ⚠️ 必须能被标准 RFC3339 解析器吃 —— 这是给 agent 对账用的前提
        assert!(
            chrono::DateTime::parse_from_rfc3339(&a).is_ok(),
            "必须是合法 RFC3339（省秒就不合法，实测 `input contains invalid characters`）：{a}"
        );
    }

    /// **判据 4**：本机能拿到时区的 IANA 名（Windows 靠 `iana-time-zone` 兜底）。
    ///
    /// ## ⚠️ 为什么不断言具体名字
    ///
    /// 开发机是 `Asia/Shanghai`，CI 容器可能是 `UTC` / `Etc/UTC` / 完全没有。
    /// 断言具体名字 = 给别的环境埋反红。
    ///
    /// ⇒ 只断言「**拿得到的话，它是个像样的 IANA 名**」。
    /// 真正的判据 4（Windows 上有 `timezone` 行）靠 PR 里的本机实跑截图 + 日志对账，
    /// 单测不应该越界去断言一台机器的具体配置。
    #[test]
    fn local_timezone_name_looks_like_iana_when_available() {
        if let Some(tz) = local_timezone_name() {
            assert!(!tz.is_empty(), "拿到了名字就不该是空串");
            assert!(!tz.contains("zoneinfo"), "不该把路径当名字返回：{tz}");
            assert!(!tz.contains('\\'), "IANA 名用 `/` 不用 `\\`：{tz}");
        }
        // ⚠️ 拿不到时不红：那是环境的诚实状态，不是代码错。
        //    （本机 Windows 实测能拿到 `Asia/Shanghai` —— 见 #521 的 PR 说明。）
    }

    /// #283：感知里的版本号必须等于**根 `Cargo.toml` 的 workspace 版本**。
    ///
    /// ⚠️ 期望值从 `Cargo.toml` 解析，**不许**写成 `env!("CARGO_PKG_VERSION")` ——
    /// 拿被测表达式当期望值，改了什么它都绿（#271 踩过这个坑）。
    #[test]
    fn legion_sensor_reports_workspace_version() {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
        let src = std::fs::read_to_string(&manifest)
            .unwrap_or_else(|e| panic!("读不到 {}：{e}", manifest.display()));

        let mut in_pkg = false;
        let mut expected: Option<String> = None;
        for line in src.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                in_pkg = l == "[workspace.package]";
                continue;
            }
            if in_pkg {
                if let Some(v) = l.strip_prefix("version") {
                    if let Some(v) = v.trim_start().strip_prefix('=') {
                        expected = Some(v.trim().trim_matches('"').to_string());
                        break;
                    }
                }
            }
        }
        let expected = expected.expect("[workspace.package] 里没解析到 version");

        let out = LegionSensor.read();
        assert_eq!(out.len(), 1, "一个 sensor 只报一条：{out:?}");
        assert_eq!(out[0].0, "legion");
        assert_eq!(
            out[0].1, expected,
            "感知里的版本跟 Cargo.toml 的 workspace 版本不一致 —— \
             有人给某个 crate 单独定了 version？"
        );
    }

    /// #963：`build:` 行得**真的**能拿去判事，不是「有一行就行」。
    ///
    /// ⚠️ 不断言具体值（每次构建都变）—— 断言的是**能用的形状**：
    /// 前半是 7 位以上 hex（或 `unknown`），后半是本地时间 `YYYY-MM-DD HH:MM:SS`。
    /// 形状不对 = 没法直接喂给 `git merge-base --is-ancestor`，那这行就白写。
    #[test]
    fn build_sensor_reports_a_usable_sha_and_time() {
        let out = BuildSensor.read();
        assert_eq!(out.len(), 1, "一个 sensor 报一条：{out:?}");
        assert_eq!(out[0].0, "build");

        let (sha, at) = out[0]
            .1
            .split_once(" · ")
            .unwrap_or_else(|| panic!("build 行少了 ` · ` 分隔：{:?}", out[0].1));

        // `--short=7` 默认 7 位，冲突时会自动变长 ⇒ 只要求「不短于 7」
        let bare = sha.trim_end_matches("-dirty");
        assert!(
            sha == "unknown" || (bare.len() >= 7 && bare.chars().all(|c| c.is_ascii_hexdigit())),
            "sha 既不是「7 位以上 hex」也不是 `unknown`：{sha:?} —— \
             这一行要能直接拿去 `git merge-base --is-ancestor`"
        );

        // 本地时间：`YYYY-MM-DD HH:MM:SS`（19 字符）。
        // ⚠️ 只卡形状，不卡值 —— 卡值就只能卡住「今天」，明天就红了。
        assert_eq!(
            at.len(),
            19,
            "构建时间不是 `YYYY-MM-DD HH:MM:SS`：{at:?}\n\
             用户对着 Finder 看的是本地时钟，故意用本地时间不用 UTC"
        );
        let b = at.as_bytes();
        assert!(
            b[4] == b'-' && b[7] == b'-' && b[10] == b' ' && b[13] == b':' && b[16] == b':',
            "构建时间分隔符不对：{at:?}"
        );
        assert!(
            b.iter()
                .enumerate()
                .all(|(i, c)| matches!(i, 4 | 7 | 10 | 13 | 16) || c.is_ascii_digit()),
            "构建时间里除了分隔符不该有别的字符：{at:?}"
        );
    }

    #[test]
    fn platform_sensor_reports_os_and_arch() {
        let out = PlatformSensor.read();
        let keys: Vec<&str> = out.iter().map(|(k, _)| k.as_str()).collect();
        assert!(keys.contains(&"platform"));
        assert!(keys.contains(&"arch"));
        // 不能是空串
        assert!(out.iter().all(|(_, v)| !v.is_empty()));
    }

    /// ⚠️⚠️ **哨兵：感知里不许出现路径**（t1 真机实测出来的坑，见模块文档）。
    ///
    /// 身份锚（`host.rs::whereabouts`）已经给了「你的家 / 本体 / 资料库 / 平台根」，
    /// 而且给的是 **agent 视角**。感知若再报 `cwd`（进程从哪启动）/ `home`（系统用户的家），
    /// 就是**同名的第二个事实源** —— 冲突后果是 agent 在源码目录里干活。
    ///
    /// 将来谁想「顺手加个路径 sensor」，这条会红。
    #[test]
    fn no_path_facts_in_perception() {
        let src: Arc<dyn ActiveAgentSource> = Arc::new(MemoryActiveAgent::new());
        let all: Vec<Box<dyn Sensor>> = vec![
            Box::new(LegionSensor),
            Box::new(BuildSensor),
            Box::new(TimeSensor),
            Box::new(PlatformSensor),
            Box::new(HostnameSensor),
            Box::new(SessionFocusSensor::new("t1", src)),
        ];
        let keys: Vec<String> = all.iter().flat_map(|s| s.read()).map(|(k, _)| k).collect();

        for forbidden in ["cwd", "home", "path", "workspace"] {
            assert!(
                !keys.iter().any(|k| k == forbidden),
                "感知里出现了 {forbidden:?} —— 身份锚已经说过这件事，\
                 再来一份会跟它打架（见 sensing.rs 模块文档）。实际 keys: {keys:?}"
            );
        }
    }

    #[test]
    fn sensor_names_are_unique() {
        let src: Arc<dyn ActiveAgentSource> = Arc::new(MemoryActiveAgent::new());
        let all: Vec<Box<dyn Sensor>> = vec![
            Box::new(LegionSensor),
            Box::new(BuildSensor),
            Box::new(TimeSensor),
            Box::new(PlatformSensor),
            Box::new(HostnameSensor),
            Box::new(SessionFocusSensor::new("t1", src)),
        ];
        let mut names: Vec<&str> = all.iter().map(|s| s.name()).collect();
        let n = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(
            names.len(),
            n,
            "sensor 名字必须唯一（按名字开关/日志都靠它）"
        );
    }

    // ══════════════════════════════════════════════════════════
    //  #354：agent-info（稳定块）+ agent-status（不稳定块）
    // ══════════════════════════════════════════════════════════
    //
    // ⚠️ 这组用例挡的是**判据本身**，不是「跑通」：
    //    - 单 agent 时不许注入（零回归）
    //    - 顺序必须稳定（否则 prompt cache 每轮作废）
    //    - status 只列非 idle（空块对缓存友好，这是拍板的核心理由）
    //    - 不含自己（自己忙不忙它知道，且自己那条每轮都变）

    /// 可控的名册替身
    struct FakeRoster(Vec<PeerEntry>);

    impl AgentRoster for FakeRoster {
        fn peers(&self) -> Vec<PeerEntry> {
            self.0.clone()
        }
    }

    /// 可控的态势替身（没列到的 = Idle）
    struct FakeActivity(Vec<(&'static str, AgentActivity)>);

    impl AgentActivitySource for FakeActivity {
        fn activity_of(&self, agent_id: &str) -> AgentActivity {
            self.0
                .iter()
                .find(|(id, _)| *id == agent_id)
                .map(|(_, a)| *a)
                .unwrap_or(AgentActivity::Idle)
        }
    }

    /// 测试里用的域。
    ///
    /// ⚠️ 真源是 `legion-mail` 的 `Channel::LEGION_DOMAIN`，但 `legion-core`
    /// **依赖不了它**（是 mail 依赖 core）⇒ 这里只能是个字面量。
    /// 「拼出来的地址真能发」由 `legion-ides` 那边（走 `Address::parse`）钉住。
    const TEST_DOMAIN: &str = "legion.local";

    /// 造一个同事。`section` = 部门，`chief` = 是不是总管（地址由 id 推）。
    fn peer(id: &str, name: &str, section: Option<&str>, chief: bool) -> PeerEntry {
        PeerEntry {
            id: id.into(),
            name: name.into(),
            section: section.map(Into::into),
            chief_of_staff: chief,
            address: Some(format!("{id}@{TEST_DOMAIN}")),
        }
    }

    /// 同 [`peer`]，但这个 id **拼不出合法地址**（目录名带空白）。
    fn peer_no_address(id: &str, name: &str, section: Option<&str>, chief: bool) -> PeerEntry {
        PeerEntry {
            address: None,
            ..peer(id, name, section, chief)
        }
    }

    fn info_of(agent_id: &str, peers: Vec<PeerEntry>) -> Vec<Reading> {
        AgentInfoSensor::new(agent_id, Arc::new(FakeRoster(peers))).read()
    }

    // ── agent-info ──

    #[test]
    fn info_列出一个同事一行() {
        let r = info_of(
            "adai",
            vec![
                peer("adai", "阿呆", Some("开发"), false),
                peer("er", "er", None, false),
            ],
        );
        assert_eq!(r.len(), 1, "单 key、多行值（同 McpSensor）");
        assert_eq!(r[0].0, "agents");
        let body = &r[0].1;
        assert!(
            body.contains("- 阿呆 (self, 开发, adai@legion.local)"),
            "实际：{body}"
        );
        // ⭐ 非自己带地址（#1203）—— er 没有部门/不是总管，括号里就是地址
        assert!(body.contains("- er (er@legion.local)"), "实际：{body}");
    }

    #[test]
    fn info_每行都带发信地址() {
        let r = info_of(
            "adai",
            vec![
                peer("adai", "阿呆", None, false),
                peer("er", "er", Some("开发"), false),
            ],
        );
        let body = &r[0].1;
        // 别人：部门 + 地址
        assert!(
            body.contains("- er (开发, er@legion.local)"),
            "实际：{body}"
        );
        // ⚠️ 自己那行也带（#1203）—— 把自己的地址藏起来没有道理
        assert!(
            body.contains("- 阿呆 (self, adai@legion.local)"),
            "实际：{body}"
        );
    }

    #[test]
    fn info_拼不出合法地址时退回裸_id_不硬拼() {
        // 目录名是用户随便起的，可能带空白 ⇒ `小 月@legion.local` 不是合法地址。
        // 硬拼出来会让 agent 以为能发，而 send_msg 当场报错 —— 不如退回裸 id。
        let r = info_of(
            "adai",
            vec![
                peer("adai", "阿呆", None, false),
                peer_no_address("小 月", "小月", None, false),
            ],
        );
        let body = &r[0].1;
        assert!(body.contains("- 小月 (小 月)"), "实际：{body}");
        assert!(!body.contains("小 月@"), "不许硬拼一个非法地址：{body}");
    }

    #[test]
    fn info_只有自己时一个字都不注入() {
        // 单 agent 用户的常态 —— 必须零回归
        let r = info_of("adai", vec![peer("adai", "阿呆", None, false)]);
        assert!(r.is_empty(), "没有同事 ⇒ 不注入，实际：{r:?}");
    }

    #[test]
    fn info_顺序按_id_稳定_跟输入顺序无关() {
        let a = info_of(
            "adai",
            vec![
                peer("zzz", "Z", None, false),
                peer("adai", "阿呆", None, false),
                peer("bbb", "B", None, false),
            ],
        );
        let b = info_of(
            "adai",
            vec![
                peer("bbb", "B", None, false),
                peer("zzz", "Z", None, false),
                peer("adai", "阿呆", None, false),
            ],
        );
        assert_eq!(a, b, "⭐ 输入顺序不同，输出必须一样（prompt cache 靠这个）");

        // 而且确实是按 id 升序
        let body = &a[0].1;
        let pos_bbb = body.find("- B").unwrap();
        let pos_zzz = body.find("- Z").unwrap();
        assert!(pos_bbb < pos_zzz, "按 id 排：bbb 在 zzz 前");
    }

    #[test]
    fn info_自己那条带_self_标记() {
        let r = info_of(
            "adai",
            vec![
                peer("adai", "阿呆", None, false),
                peer("er", "er", None, false),
            ],
        );
        let body = &r[0].1;
        assert!(body.contains("阿呆 (self"), "实际：{body}");
        assert!(!body.contains("er (self"), "别人不该有 self，实际：{body}");
        assert!(
            !body.starts_with("  - er (self"),
            "别人不该有 self，实际：{body}"
        );
        // 别人的括号里**只剩地址**（不是空括号、也不是 self）
        assert!(body.contains("  - er (er@legion.local)"), "实际：{body}");
    }

    #[test]
    fn info_地址里带着_id_所以昵称猜不出也能联系() {
        // ⭐ #1025：昵称 → id **不是机械映射**（实拍：李维斯=leevirs / 小月=xiaoyue /
        //    史官=shi）。不把 id 写出来，agent 要发信就只能猜 —— 而猜错是**静默**的：
        //    `send_msg` 只看 outbound policy（域内默认放行），投递侧不校验 profile
        //    ⇒ 「发送成功」+ 永远 queued + 没人被叫醒。
        //
        // #1203 把这个保证**往前推了一步**：不再给裸 id，直接给能用的地址。
        // 判据还是同一个 —— 「昵称猜不出联系地址」这件事必须被堵上。
        let r = info_of(
            "ade",
            vec![
                peer("ade", "阿德", None, false),
                peer("xiaoyue", "小月", None, false),
                peer("leevirs", "李维斯", Some("开发"), false),
            ],
        );
        let body = &r[0].1;
        assert!(
            body.contains("  - 小月 (xiaoyue@legion.local)"),
            "实际：{body}"
        );
        assert!(
            body.contains("  - 李维斯 (开发, leevirs@legion.local)"),
            "有部门时地址排在后面，实际：{body}"
        );
        assert!(
            body.contains("  - 阿德 (self, ade@legion.local)"),
            "自己那行也带地址，实际：{body}"
        );
    }

    #[test]
    fn info_id_里的空白压成一行_不会破坏一人一行() {
        // id 来自 `profiles/` 目录名（用户可控）—— 真带空白时不能把结构搞乱。
        //
        // ⚠️ 这种 id **拼不出合法地址**（local part 不许有空白），所以生产路径上
        //    它走的是「无地址 ⇒ 退回裸 id」那条分支 —— 夹具必须一样，
        //    否则测的是一个真实世界不存在的行。
        let r = info_of(
            "adai",
            vec![
                peer("adai", "阿呆", None, false),
                peer_no_address("a  b", "X", None, false),
            ],
        );
        let body = &r[0].1;
        assert!(body.contains("(a b)"), "空白压成一个空格，实际：{body}");
        assert_eq!(body.matches('\n').count(), 2, "仍然是两行，实际：{body}");
    }

    #[test]
    fn info_id_太长也不截断_截了的_id_会拼出错误地址() {
        // ⚠️ 这里**不能**用 `sanitize_for_hud`（自带 80 字符上限 + `…`）——
        //    截断的 id 拼出来的地址是**错的且不报错**的。
        //    （id 是 `profiles/` 目录名，长中文名 + 后缀真能超 80。）
        let long_id = "a".repeat(120);
        let r = info_of(
            "adai",
            vec![
                peer("adai", "阿呆", None, false),
                peer(&long_id, "X", None, false),
            ],
        );
        let body = &r[0].1;
        assert!(body.contains(&long_id), "id 必须逐字完整，实际：{body}");
        assert!(!body.contains('…'), "绝不能出现截断标记，实际：{body}");
    }

    #[test]
    fn info_没有部门就不显示部门占位() {
        let r = info_of(
            "adai",
            vec![
                peer("adai", "阿呆", None, false),
                peer("er", "er", None, false),
            ],
        );
        let body = &r[0].1;
        assert!(!body.contains("(-"), "不该有空组占位，实际：{body}");
        assert!(body.contains("- er"), "实际：{body}");
    }

    #[test]
    fn info_昵称里的换行被打平_不会破坏一行一同事() {
        // ⚠️ 昵称是用户数据，可能带换行 —— 那会把「一人一行」的结构搞乱
        let r = info_of(
            "adai",
            vec![
                peer("adai", "阿呆", None, false),
                peer("bad", "带\n换行的\n名字", None, false),
            ],
        );
        let body = &r[0].1;
        // 除了开头的分隔换行，行数应该正好 = 2 条
        let lines: Vec<&str> = body
            .trim()
            .lines()
            .filter(|l| l.trim().starts_with('-'))
            .collect();
        assert_eq!(lines.len(), 2, "两条同事必须正好两行，实际：{body}");
    }

    #[test]
    fn info_总管渲染成_chief() {
        let r = info_of(
            "adai",
            vec![
                peer("adai", "阿呆", None, false),
                peer("boss", "总管", None, true),
            ],
        );
        // ⭐ 非自己带地址（#1203，接 #1025）—— chief 后面跟地址
        assert!(
            r[0].1.contains("- 总管 (chief, boss@legion.local)"),
            "实际：{}",
            r[0].1
        );
    }

    /// 总管自己那一行带不带 `chief`（煊 2026-11-28：「总调度是不是不知道自己是总调度？」）
    ///
    /// ⚠️ 这条以前**没人测过**。`render()` 里 `is_self` 和 `chief` 是两个**并列**的 if，
    /// 但之前只有「别人是总管」那一种受覆盖：
    /// 如果哪天有人把 `chief` 分支挪到 `if !is_self` 下面，测试全绿、
    /// 而**总管自己那份感知里就再也看不到自己是总管** —— 静默、不报错。
    #[test]
    fn info_自己是总管也带_chief() {
        let r = info_of(
            "boss",
            vec![
                peer("boss", "总管", None, true),
                peer("adai", "阿呆", None, false),
            ],
        );
        // self 后面还跟着地址，但 chief 必须在
        assert!(
            r[0].1.contains("- 总管 (self, chief, boss@legion.local)"),
            "实际：{}",
            r[0].1
        );
    }

    #[test]
    fn info_name_是唯一名字() {
        let s = AgentInfoSensor::new("a", Arc::new(FakeRoster(vec![])));
        assert_eq!(s.name(), "agent-info");
    }

    // ── agent-status ──

    fn status_of(
        agent_id: &str,
        peers: Vec<PeerEntry>,
        acts: Vec<(&'static str, AgentActivity)>,
    ) -> Vec<Reading> {
        AgentStatusSensor::new(
            agent_id,
            Arc::new(FakeRoster(peers)),
            Arc::new(FakeActivity(acts)),
        )
        .read()
    }

    #[test]
    fn status_只列非_idle_的() {
        let r = status_of(
            "adai",
            vec![
                peer("adai", "阿呆", None, false),
                peer("er", "er", None, false),
                peer("ten", "ten", None, false),
            ],
            vec![
                ("er", AgentActivity::Busy),
                ("ten", AgentActivity::Idle), // 闲着的不列
            ],
        );
        let body = &r[0].1;
        // ⭐ busy 栏也带 id（同一根因 #1025）—— 这一栏是决定「要不要打扰他」的地方，
        //    而打扰就是发信。
        assert!(body.contains("- er (busy, er)"), "实际：{body}");
        assert!(!body.contains("ten"), "⭐ idle 的必须不出现，实际：{body}");
    }

    #[test]
    fn status_没人在忙时返回空_一个字都不注入() {
        // 这是「空块对缓存最友好」的**实现保证** —— 常态就该是空
        let r = status_of(
            "adai",
            vec![
                peer("adai", "阿呆", None, false),
                peer("er", "er", None, false),
            ],
            vec![("er", AgentActivity::Idle)],
        );
        assert!(r.is_empty(), "全 idle ⇒ 不注入，实际：{r:?}");
    }

    #[test]
    fn status_不含自己() {
        let r = status_of(
            "adai",
            vec![
                peer("adai", "阿呆", None, false),
                peer("er", "er", None, false),
            ],
            vec![
                ("adai", AgentActivity::Busy), // 自己忙（正在跑这一轮）
                ("er", AgentActivity::Busy),
            ],
        );
        let body = &r[0].1;
        assert!(body.contains("er"), "实际：{body}");
        assert!(!body.contains("阿呆"), "⭐ 自己不该出现，实际：{body}");
    }

    #[test]
    fn status_顺序按_id_稳定() {
        let mk = |order: [&'static str; 2]| {
            status_of(
                "adai",
                vec![
                    peer("adai", "阿呆", None, false),
                    peer("bbb", "B", None, false),
                    peer("zzz", "Z", None, false),
                ],
                vec![
                    (order[0], AgentActivity::Busy),
                    (order[1], AgentActivity::Busy),
                ],
            )
        };
        assert_eq!(mk(["zzz", "bbb"]), mk(["bbb", "zzz"]), "输入顺序不影响输出");
    }

    #[test]
    fn status_key_跟_info_不同_不会在_prompt_里撞名() {
        let peers = vec![
            peer("adai", "阿呆", None, false),
            peer("er", "er", None, false),
        ];
        let info = info_of("adai", peers.clone());
        let st = status_of("adai", peers, vec![("er", AgentActivity::Busy)]);
        assert_ne!(info[0].0, st[0].0, "两个 sensor 的 key 必须不同");
        assert_eq!(info[0].0, "agents");
        assert_eq!(st[0].0, "agents busy");
    }

    #[test]
    fn status_name_是唯一名字() {
        let s = AgentStatusSensor::new(
            "a",
            Arc::new(FakeRoster(vec![])),
            Arc::new(FakeActivity(vec![])),
        );
        assert_eq!(s.name(), "agent-status");
    }

    // 两个 sensor 的名字不能撞（HUD 按名字开关）
    #[test]
    fn 两个新_sensor_名字互不相同() {
        let a = AgentInfoSensor::new("x", Arc::new(FakeRoster(vec![])));
        let b = AgentStatusSensor::new(
            "x",
            Arc::new(FakeRoster(vec![])),
            Arc::new(FakeActivity(vec![])),
        );
        assert_ne!(a.name(), b.name());
    }

    // ── 状态源 ──

    #[test]
    fn memory_source_round_trips() {
        let src = MemoryActiveAgent::new();
        assert_eq!(src.active_agent_id(), None);
        src.set(Some("t1"));
        assert_eq!(src.active_agent_id().as_deref(), Some("t1"));
        src.set(None::<String>);
        assert_eq!(src.active_agent_id(), None, "清空后回到「不知道」");
    }

    // ── 自己的等级（#528）──

    /// 假数据源：给 `t3` 160 条，其他一律「不知道」。
    struct FakeMemory(Vec<(&'static str, Option<usize>)>);

    impl AgentMemorySource for FakeMemory {
        fn rem_count_of(&self, agent_id: &str) -> Option<usize> {
            self.0
                .iter()
                .find(|(id, _)| *id == agent_id)
                .and_then(|(_, n)| *n)
        }
    }

    fn level_sensor(rows: Vec<(&'static str, Option<usize>)>) -> AgentLevelSensor {
        AgentLevelSensor::new("t3", Arc::new(FakeMemory(rows)))
    }

    /// ⭐ 核心：读到自己的条数 ⇒ 输出一行「Lv + 条数 + 还差」。
    #[test]
    fn renders_own_level_with_count() {
        let out = level_sensor(vec![("t3", Some(160))]).read();
        assert_eq!(out.len(), 1, "只输出一行：{out:?}");
        assert_eq!(out[0].0, "level");
        assert_eq!(out[0].1, "Lv.4 (160 / 250 条，还差 90 条升级)");
    }

    /// ⭐⭐ 负向：读不出来 ⇒ **一个字都不注入**，绝不编成 Lv.0。
    ///
    /// 这是 issue #528 验收第 4 条。「还没记忆」和「读不出来」是两件事：
    /// 编成 0 会让一个几百条的老 agent 以为自己是新的。
    #[test]
    fn unknown_count_injects_nothing() {
        let out = level_sensor(vec![("t3", None)]).read();
        assert!(out.is_empty(), "读不出来必须空，实际：{out:?}");

        // 数据源完全不认识这个 id（没 create）—— 也是空
        let out = level_sensor(vec![("t1", Some(999))]).read();
        assert!(out.is_empty(), "没有自己那一条必须是空，实际：{out:?}");
    }

    /// ⭐⭐ 只给**自己**：同事的条数在数据源里也不能被念出来。
    ///
    /// 坑①（权威梯度）的机制级保险 —— 就算有人给了「所有人」的数据，
    /// 这个 sensor 也只会挑自己那一个 id。
    #[test]
    fn never_renders_peers() {
        let out = level_sensor(vec![
            ("t3", Some(160)),
            ("阿呆", Some(3664)),
            ("t1", Some(640)),
        ])
        .read();
        let joined = out
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("160"), "自己的条数要在：{joined}");
        assert!(!joined.contains("3664"), "阿呆的条数绝不能出现：{joined}");
        assert!(!joined.contains("640"), "t1 的条数绝不能出现：{joined}");
        assert!(!joined.contains("阿呆"), "同事名字也不能出现：{joined}");
        assert!(!joined.contains("t1"), "同事名字也不能出现：{joined}");
    }

    /// 未满 Lv.1（< 10 条）⇒ 显示 Lv.0，但仍然是**真实的 0 附近**，不是编的。
    #[test]
    fn below_first_level_shows_level_zero() {
        let out = level_sensor(vec![("t3", Some(3))]).read();
        assert_eq!(out[0].1, "Lv.0 (3 / 10 条，还差 7 条升级)");
    }

    /// ⚠️ 名字是契约：`insert_before_time` 靠 `"time"`，而这个要靠 `"agent-level"`
    /// 做存在性断言（测试里会 find 它）。改了名字会让顺序测试静默失效。
    #[test]
    fn sensor_name_is_stable() {
        assert_eq!(level_sensor(vec![]).name(), "agent-level");
    }

    // ══════════════════════ skills（#765）═════════════════════

    /// 一个 `SKILL.md` 的标准 frontmatter。
    fn md(name: &str, desc: &str) -> String {
        format!("---\nname: {name}\ndescription: {desc}\n---\n\n正文（不该进感知块）\n")
    }

    /// `md()` 的变体：frontmatter 里多塞几行（可见性开关的样本用）。
    ///
    /// `extra` 要自带结尾换行 —— 它直接插在 `---` 之前。
    fn md_fm(name: &str, desc: &str, extra: &str) -> String {
        format!("---\nname: {name}\ndescription: {desc}\n{extra}---\n\n正文（不该进感知块）\n")
    }

    /// 造一个临时 skills 根。**铺的顺序就是 `read_dir` 会看到的顺序**（多数文件系统）。
    fn skill_root(files: &[(&str, String)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (dir, body) in files {
            let p = d.path().join(dir);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("SKILL.md"), body).unwrap();
        }
        d
    }

    fn skill_sensor(root: &std::path::Path) -> SkillSensor {
        SkillSensor::new(Arc::new(FsSkillSource::new(root)), "~/.legion/skills")
    }

    /// 这本 skill 有没有被列进感知块 —— **按行首精确匹配那一段**。
    ///
    /// ⚠️ 不许用 `body.contains(name)`：子串匹配是假绿和假红的高发区。
    /// 比如 `contains("no")` 会命中 `no-name-here`、也会命中正文里的任何一个
    /// `no`（`missing_name_field_still_lists_by_dir_path` 那本就叫 `no-name-here`）。
    /// 渲染形状是 `- <名字> — <首句>`，所以用 `- <名字> ` 卡行首。
    ///
    /// ## ⚠️ 必须 `trim_start()` —— 多行值是缩进的
    ///
    /// 感知块是一行一个 key、下面是缩进的多行值：
    ///
    /// ```text
    /// skills（1 本，根 ……）：
    ///   - ctl-visible — 对照组：什么都没声明
    /// ```
    ///
    /// 第一版没 trim，三条新测试全红在「对照组没出现」—— 红的是**这个辅助函数**，
    /// 不是被测行为。假红比假绿安全，但它同样会让别人以为发现了 bug。
    fn listed_in(body: &str, name: &str) -> bool {
        let needle = format!("- {name} ");
        body.lines().any(|l| l.trim_start().starts_with(&needle))
    }

    #[test]
    fn skill_sensor_name_is_stable() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(skill_sensor(d.path()).name(), "skills");
    }

    /// 渲染形状：**单 key 多行值**，根只写一次，只取首句。
    /// ⭐⭐ **契约：清单顶部必须有一行全局 guidance**（2026-11-25）。
    ///
    /// ## 为什么这条测试必须有
    ///
    /// 改之前标题只写了 `read <根>/<名字>/SKILL.md` —— 回答的是「**去哪**读」，
    /// 没回答「**什么时候**读」。`docs/skill-spec.md` §3 把「命中」那格写成
    /// 「agent 自己判断要不要读」，而实测 43 本里**只有 3 本**首句讲了
    /// 「什么时候用」，剩下 40 本全是「是什么」。**判断依据不存在，那句就是空话。**
    ///
    /// ## 反向验证（必做）
    ///
    /// 把 `body.push_str(SKILLS_GUIDANCE)` 那一行删掉 → 本测试必须红。
    /// 实测：删掉后 `cargo test -p legion-core --lib skills_list_carries` 失败。
    #[test]
    fn skills_list_carries_global_guidance() {
        let d = skill_root(&[("alpha", md("alpha", "干第一件事"))]);
        let out = skill_sensor(d.path()).read();
        let (key, body) = &out[0];

        assert!(body.contains("开工前先扫一遍"), "清单缺 guidance：{body}");
        assert!(
            body.starts_with("\n  ⚠️"),
            "guidance 必须在 body **首行**（在清单之前，不是之后）：{body:?}"
        );

        // ⚠️ title 不许动 —— 它有逐字断言锁着（#765 的格式约定 + 上面那条
        // `skills_render_name_and_first_sentence`），而且改它等于给全平台
        // 换一次 prompt cache 前缀。
        assert!(!key.contains("开工前"), "guidance 不许进 title：{key}");
    }

    /// ⚠️ **guidance 只发一次**（多组场景）。
    ///
    /// 主根 + 生态根两本清单：guidance 说的是「这份清单」，
    /// 发两遍 = 每轮白付一次。金额小（~45 字符），但它是**每轮**，
    /// 而且重复行在 prompt 前缀里是无意义噪音。
    #[test]
    fn guidance_is_emitted_only_once_across_groups() {
        struct TwoGroups;
        impl SkillSource for TwoGroups {
            fn scan(&self) -> Vec<SkillEntry> {
                vec![SkillEntry {
                    name: "alpha".into(),
                    summary: "a".into(),
                }]
            }
            fn scan_groups(&self) -> Vec<SkillGroup> {
                vec![
                    SkillGroup {
                        label: String::new(),
                        root: "~/.legion/skills".into(),
                        entries: self.scan(),
                    },
                    SkillGroup {
                        label: "ecosystem".into(),
                        root: "~/.agents/skills".into(),
                        entries: vec![SkillEntry {
                            name: "beta".into(),
                            summary: "b".into(),
                        }],
                    },
                ]
            }
        }

        let out = SkillSensor::new(Arc::new(TwoGroups), "~/.legion/skills").read();
        assert_eq!(out.len(), 2, "两个非空组 ⇒ 两个 key");

        let total: usize = out
            .iter()
            .map(|(_, b)| b.matches("开工前先扫一遍").count())
            .sum();
        assert_eq!(total, 1, "guidance 只能出现一次（实测 {total} 次）");
        assert!(
            out[0].1.contains("开工前先扫一遍"),
            "主根那组要有：{}",
            out[0].1
        );
        assert!(
            !out[1].1.contains("开工前先扫一遍"),
            "生态根不该重复：{}",
            out[1].1
        );
    }

    /// ⚠️ **空组不许「吃掉」那一次 guidance**。
    ///
    /// 实现里 `entries.is_empty() => continue` 在 guidance **之前**。
    /// 如果顺序写反（先发 guidance 再判空），主根空的时候 guidance 就发进了
    /// 一个被丢弃的组，生态根反而一个字都没有。
    /// **新机器上 `~/.legion/skills` 完全可能是空的。**
    #[test]
    fn empty_main_group_does_not_swallow_guidance() {
        struct EmptyMain;
        impl SkillSource for EmptyMain {
            fn scan(&self) -> Vec<SkillEntry> {
                vec![]
            }
            fn scan_groups(&self) -> Vec<SkillGroup> {
                vec![
                    SkillGroup {
                        label: String::new(),
                        root: "~/.legion/skills".into(),
                        entries: vec![],
                    },
                    SkillGroup {
                        label: "ecosystem".into(),
                        root: "~/.agents/skills".into(),
                        entries: vec![SkillEntry {
                            name: "beta".into(),
                            summary: "b".into(),
                        }],
                    },
                ]
            }
        }

        let out = SkillSensor::new(Arc::new(EmptyMain), "~/.legion/skills").read();
        assert_eq!(out.len(), 1, "空组不注入，只剩生态根");
        assert!(out[0].0.contains("ecosystem"), "{}", out[0].0);
        assert!(
            out[0].1.contains("开工前先扫一遍"),
            "唯一非空的那组必须带上 guidance：{}",
            out[0].1
        );
    }

    #[test]
    fn skills_render_name_and_first_sentence() {
        let d = skill_root(&[
            ("alpha", md("alpha", "干第一件事。第二句不该出现。")),
            ("beta", md("beta", "干第二件事")),
        ]);
        let out = skill_sensor(d.path()).read();
        let root = d.path().to_string_lossy().into_owned();

        assert_eq!(out.len(), 1, "单 key 多行值 —— 不许一个 skill 一个 key");
        let (key, body) = &out[0];
        assert!(key.contains("2 本"), "标题要带数量：{key}");
        assert!(
            key.contains(&root),
            "标题要给根 —— 不给根 agent 不知道去哪 read：{key}"
        );
        assert!(body.contains("- alpha — 干第一件事"), "{body}");
        assert!(!body.contains("第二句不该出现"), "只取首句：{body}");
        assert!(body.contains("- beta — 干第二件事"), "{body}");

        // ⚠️ 每行不再写路径：根已经在标题里了。重复等于每轮白付 2000 字符。
        assert_eq!(body.matches(&root).count(), 0, "每行别再写路径：{body}");
    }

    /// ⭐⭐ **契约：首句不截断。**
    ///
    /// 拍板原话（2026-11-22 煊）：「不截断，吃不了多少」。
    ///
    /// ## ⚠️ 这条是被真 bug 逼出来的
    ///
    /// 我第一版用的是现成的 `sanitize_for_hud` —— 它就是
    /// `sanitize_one_line(raw, 80)`，**自带 80 字符上限**。
    /// 而当时所有测试样本的 summary 都短于 80 字，全程绿。
    /// **判据的样本太理想，就测不出真实输入。**
    #[test]
    fn long_summary_is_not_truncated() {
        // 实测最长的那本（`gitea-pr-loop`）的首句是 322 字符，这里造个同量级的
        let long = "从 issue 到合并的完整交付闭环".repeat(22);
        assert!(long.chars().count() > 200, "样本得够长才测得出来");

        let d = skill_root(&[("long-one", md("long-one", &long))]);
        let body = &skill_sensor(d.path()).read()[0].1;

        assert!(
            body.contains(&long),
            "首句必须完整保留（拍板：不截断），实际长度 {}：{body}",
            body.lines().last().map(|l| l.chars().count()).unwrap_or(0)
        );
        assert!(
            !body.contains('…'),
            "出现省略号 = 被截了 —— `sanitize_for_hud` 的 80 上限：{body}"
        );
    }

    /// ⭐ **排序**：`read_dir` 顺序不保证，而它是 prompt cache 的命门。
    ///
    /// ## ⚠️⚠️ 必须用 fake source，**不能拿真目录测**
    ///
    /// 反向验证实测（2026-11-22）：把 `sort_by` 删掉后，用真目录写的版本
    /// **照样绿** —— 因为 NTFS 的 `read_dir` 本来就按名字返回。
    /// 那版本量的是**文件系统的行为**，不是我的排序代码，是恒等式。
    #[test]
    fn skills_are_sorted_by_name_not_by_source_order() {
        struct Fake(Vec<SkillEntry>);
        impl SkillSource for Fake {
            fn scan(&self) -> Vec<SkillEntry> {
                self.0.clone()
            }
        }

        let sensor = SkillSensor::new(
            Arc::new(Fake(vec![
                SkillEntry {
                    name: "zeta".into(),
                    summary: "z".into(),
                },
                SkillEntry {
                    name: "alpha".into(),
                    summary: "a".into(),
                },
                SkillEntry {
                    name: "mike".into(),
                    summary: "m".into(),
                },
            ])),
            "~/.legion/skills",
        );
        let body = &sensor.read()[0].1;

        let pos = |needle: &str| body.find(needle).unwrap_or(usize::MAX);
        assert!(
            pos("- alpha") < pos("- mike") && pos("- mike") < pos("- zeta"),
            "必须按 name 升序 —— 顺序一变，skills 之后的整段前缀全失效：{body}"
        );
    }

    /// 缺 `name` 字段 ⇒ 照样列（名字 = 目录路径，本来就不依赖它）。**不许消失**。
    ///
    /// ⚠️ #4 之前这条是「回落目录名」。现在名字**总是**目录路径，所以这条
    /// 从「回落」变成了「不读 `name`」—— 但它守的东西没变：43 本里 9 本没写
    /// `name:`，跳过就是 21% 的装备隐身。
    #[test]
    fn missing_name_field_still_lists_by_dir_path() {
        let d = skill_root(&[(
            "no-name-here",
            "---\ndescription: 只有描述\n---\n".to_string(),
        )]);
        let body = &skill_sensor(d.path()).read()[0].1;
        assert!(
            body.contains("- no-name-here — 只有描述"),
            "缺 name 要回落目录名 —— 43 本里 9 本这样，跳过就是 21% 的装备隐身：{body}"
        );
    }

    /// 缺 `description` ⇒ **仍然列出**（只给名字 + 标注）。
    #[test]
    fn missing_description_is_still_listed() {
        let d = skill_root(&[("bare", "---\nname: bare\n---\n".to_string())]);
        let body = &skill_sensor(d.path()).read()[0].1;
        assert!(
            body.contains("- bare —（SKILL.md 没写 description）"),
            "看得见比看不见强 —— 不许静默吞：{body}"
        );
    }

    /// 两种「藏起来」的写法都认。
    #[test]
    fn hidden_skills_are_omitted() {
        let d = skill_root(&[
            ("visible", md("visible", "看得见")),
            (
                "noinvoke",
                "---\nname: noinvoke\ndescription: 用户不许手动调\nuser-invocable: false\n---\n"
                    .to_string(),
            ),
            (
                "internal",
                "---\nname: internal\ndescription: 内部件\nmetadata:\n  internal: true\n---\n"
                    .to_string(),
            ),
        ]);
        let body = &skill_sensor(d.path()).read()[0].1;

        assert!(body.contains("- visible"), "{body}");
        assert!(
            !body.contains("noinvoke"),
            "`user-invocable: false` 要藏：{body}"
        );
        assert!(
            !body.contains("internal"),
            "`metadata.internal: true` 要藏：{body}"
        );
    }

    /// 缺省 = 可见。否则新加的 skill 默认消失，作者会以为自己写错了。
    #[test]
    fn undeclared_visibility_means_visible() {
        let d = skill_root(&[("plain", md("plain", "什么都没声明"))]);
        let body = &skill_sensor(d.path()).read()[0].1;
        assert!(body.contains("- plain"), "{body}");
    }

    /// ⭐⭐ **契约：`user-invocable` 只认字面量 `false` 这个词。**
    ///
    /// ## ⚠️ 这条守的不是「实现对」，是「实现不许偷偷变聪明」
    ///
    /// 判定只有一句（见 `hidden` 那段）：
    ///
    /// ```text
    /// frontmatter_field(fm, "user-invocable").map(|v| v.eq_ignore_ascii_case("false"))
    /// ```
    ///
    /// 于是 `no` / `0` / `off` —— YAML 里都是合法的假值、写的人真会这么写 ——
    /// **不算隐藏**，那本 skill 照样出现在 prompt 里。失败还是静默的：
    /// 文件在、目录在、`ls` 看得见，作者只会以为自己藏好了。
    ///
    /// 哪天有人「顺手改进」成 YAML 布尔解析（这个念头很自然），
    /// `no` / `0` / `off` 这三条会立刻红 —— **那不是回归，是提醒
    /// `docs/skill-spec.md` §8 那张表得跟着改，否则 spec 在骗人。**
    ///
    /// ## 反向验证（造过的假实现，实测过的）
    ///
    /// `.map(|v| v.eq_ignore_ascii_case("false"))` 改成
    /// `.map(|v| matches!(v, "false" | "no" | "off" | "0"))`（往 YAML 布尔靠）
    /// ⇒ 下面 `no` / `0` / `off` 三条直接红。
    ///
    /// ⚠️ 别拿 `starts_with('f')` 做这个验证 —— 那个假实现**不会让这条测试红**
    /// （`no` / `off` 压根不以 `f` 开头），只会得出「测试没问题」的假结论。
    #[test]
    fn user_invocable_accepts_only_literal_false() {
        let d = skill_root(&[
            ("ctl-visible", md("ctl-visible", "对照组：什么都没声明")),
            (
                "uf-lower",
                md_fm("uf-lower", "字面 false", "user-invocable: false\n"),
            ),
            (
                "uf-title",
                md_fm("uf-title", "首字母大写", "user-invocable: False\n"),
            ),
            (
                "uf-upper",
                md_fm("uf-upper", "全大写", "user-invocable: FALSE\n"),
            ),
            (
                "uf-quoted",
                md_fm("uf-quoted", "带引号", "user-invocable: \"false\"\n"),
            ),
            (
                "nv-no",
                md_fm("nv-no", "YAML 假值 no", "user-invocable: no\n"),
            ),
            (
                "nv-zero",
                md_fm("nv-zero", "YAML 假值 0", "user-invocable: 0\n"),
            ),
            (
                "nv-off",
                md_fm("nv-off", "YAML 假值 off", "user-invocable: off\n"),
            ),
            ("nv-true", md_fm("nv-true", "真", "user-invocable: true\n")),
        ]);
        let body = &skill_sensor(d.path()).read()[0].1;

        // ⚠️ 先立「这个函数会列人」。少了这一行，一个「全藏」的实现也能把
        // 下面八条断言全变成绿的 —— 那就成了空转。
        assert!(
            listed_in(body, "ctl-visible"),
            "对照组没出现，下面几条都是空转：{body}"
        );

        for n in ["uf-lower", "uf-title", "uf-upper", "uf-quoted"] {
            assert!(
                !listed_in(body, n),
                "`{n}` 写的是字面 false（大小写 / 引号变体），必须藏：{body}"
            );
        }
        for n in ["nv-no", "nv-zero", "nv-off"] {
            assert!(
                listed_in(body, n),
                "`{n}` 不是 `false` 这个词 ⇒ spec §8 说它可见。要是它被藏了，说明判定变宽了，\
                 spec 得跟着改：{body}"
            );
        }
        // `true` 本来就不藏。它在这里是「另一面」的锚：判定一旦写成
        // 「找不到 false 就藏」，只有它和 ctl-visible 会活下来，一眼看出改了哪。
        assert!(listed_in(body, "nv-true"), "`true` 当然可见：{body}");
    }

    /// ⭐ **契约：流式写法 `metadata: {internal: true}` 不被认。**
    ///
    /// `nested_flag_true` 是逐行缩进解析（`metadata:` 单独一行，下一行缩进里找
    /// `internal:`），所以 YAML 里很常见的流式写法**不生效**。
    ///
    /// ⚠️ 这条断言的方向是「**不许**认」—— 看着别扭，但它守的是：哪天有人给
    /// `nested_flag_true` 加一条流式正则，这条会红，提醒他 §8 那张表和
    /// 「静默的坑」那段得一起改（流式一旦被认，某些原本可见的 skill 会突然消失）。
    #[test]
    fn metadata_flow_style_is_not_recognized() {
        let d = skill_root(&[
            ("ctl-visible", md("ctl-visible", "对照组：什么都没声明")),
            (
                "ctl-block",
                md_fm(
                    "ctl-block",
                    "块内写法（认）",
                    "metadata:\n  internal: true\n",
                ),
            ),
            (
                "flow-style",
                md_fm(
                    "flow-style",
                    "流式写法（不认）",
                    "metadata: {internal: true}\n",
                ),
            ),
        ]);
        let body = &skill_sensor(d.path()).read()[0].1;

        assert!(listed_in(body, "ctl-visible"), "对照组：{body}");
        assert!(
            !listed_in(body, "ctl-block"),
            "块内写法必须藏（`metadata:` 换行 + 缩进的 `internal: true`）：{body}"
        );
        assert!(
            listed_in(body, "flow-style"),
            "流式写法**不认** ⇒ 可见。它被藏了，说明解析变宽了，§8 那张表要改：{body}"
        );
    }

    /// ⭐ **契约：点号扁平写法 `metadata.internal: true` 不被认。**
    ///
    /// 同上的另一面。`nested_flag_true` 只认「`metadata:` 单独一行 + 缩进子键」，
    /// 点号把两层压成一行，`strip_prefix("metadata")` 拿到的是 `.internal: true`，
    /// 不以 `:` 开头 ⇒ 这一节根本没进入。
    #[test]
    fn metadata_dotted_key_is_not_recognized() {
        let d = skill_root(&[
            ("ctl-visible", md("ctl-visible", "对照组：什么都没声明")),
            (
                "ctl-block",
                md_fm(
                    "ctl-block",
                    "块内写法（认）",
                    "metadata:\n  internal: true\n",
                ),
            ),
            (
                "dotted",
                md_fm("dotted", "点号扁平（不认）", "metadata.internal: true\n"),
            ),
        ]);
        let body = &skill_sensor(d.path()).read()[0].1;

        assert!(listed_in(body, "ctl-visible"), "对照组：{body}");
        assert!(!listed_in(body, "ctl-block"), "块内写法必须藏：{body}");
        assert!(
            listed_in(body, "dotted"),
            "点号写法**不认** ⇒ 可见。它被藏了，说明解析变宽了，§8 那张表要改：{body}"
        );
    }

    /// 一本都没装 ⇒ **一个字都不注入**（同 `mcp` 的空清单分支）。
    #[test]
    fn empty_root_injects_nothing() {
        let d = tempfile::tempdir().unwrap();
        assert!(skill_sensor(d.path()).read().is_empty());
    }

    // ══════════════ 多根 / 嵌套（#4 生态架，2026-11-23）══════════════

    fn shelf_sensor(roots: Vec<SkillRoot>) -> SkillSensor {
        SkillSensor::new(Arc::new(FsSkillSource::shelf(roots)), "~/.legion/skills")
    }

    /// ⭐⭐ **主验收：两个根 ⇒ 两段，各自写自己的根。**
    ///
    /// 为什么要分开写：agent 拿到 `animate` 得知道去 `~/.agents/skills` 读。
    /// 只写一个根的后果是「看着有、去读却是 ENOENT」—— 而且它长得跟真的一样。
    #[test]
    fn two_roots_render_two_sections_each_with_its_own_root() {
        let a = skill_root(&[("legion-one", md("legion-one", "甲"))]);
        let b = skill_root(&[("eco-one", md("eco-one", "乙"))]);

        let out = shelf_sensor(vec![
            SkillRoot::primary(a.path()),
            SkillRoot::ecosystem(b.path()),
        ])
        .read();

        assert_eq!(out.len(), 2, "两个根就该两段：{out:?}");

        // 主根：标题**逐字**跟 #765 一致（换它就是给所有用户的 prompt 前缀换一次）
        assert!(
            out[0].0.starts_with("skills（1 本，根 "),
            "主根标题必须保持原格式：{}",
            out[0].0
        );
        assert!(
            out[0].0.contains(&*a.path().to_string_lossy()),
            "{}",
            out[0].0
        );
        assert!(out[0].1.contains("- legion-one"), "{}", out[0].1);

        // 生态根：带标签、写自己的根
        assert!(
            out[1].0.starts_with("skills ecosystem（1 本，根 "),
            "生态根标题要带标签：{}",
            out[1].0
        );
        assert!(
            out[1].0.contains(&*b.path().to_string_lossy()),
            "生态根要写自己的根（写错根 = agent 去 ENOENT）：{}",
            out[1].0
        );
        assert!(out[1].1.contains("- eco-one"), "{}", out[1].1);

        // ⚠️ 每行都不写路径（根在标题里）
        assert!(!out[1].1.contains("eco-one/SKILL.md"), "{}", out[1].1);
    }

    /// ⚠️ 生态根不存在（新机器）⇒ **不许多出一段** `skills ecosystem（0 本）`。
    #[test]
    fn missing_second_root_adds_no_section() {
        let a = skill_root(&[("only-one", md("only-one", "甲"))]);
        let ghost = a.path().join("nope");

        let out = shelf_sensor(vec![
            SkillRoot::primary(a.path()),
            SkillRoot::ecosystem(&ghost),
        ])
        .read();
        assert_eq!(out.len(), 1, "一个空根不该多出一段：{out:?}");
    }

    /// ⭐⭐ **嵌套：名字 = 相对目录路径，而且能扫到（两层）。**
    ///
    /// 这就是 `~/.agents/skills/daisyui/usage` 那个形状 —— 实测本机 18 本
    /// 里有 4 本在这种位置。
    #[test]
    fn nested_skill_is_found_and_named_by_relative_dir_path() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("daisyui/usage")).unwrap();
        std::fs::write(d.path().join("daisyui/SKILL.md"), md("daisyui", "父")).unwrap();
        std::fs::write(
            d.path().join("daisyui/usage/SKILL.md"),
            // ⚠️ frontmatter 的 name 故意写成不对应目录的值
            md("daisyui-usage", "子"),
        )
        .unwrap();

        let body = &skill_sensor(d.path()).read()[0].1;
        assert!(body.contains("- daisyui — 父"), "{body}");
        assert!(
            body.contains("- daisyui/usage — 子"),
            "嵌套那本要用相对目录路径定名（frontmatter 的 name 拼不成路径）：{body}"
        );
    }

    /// ⚠️ **反向验证的引信**：深度 1 ⇒ 嵌套那本真的扫不到。
    ///
    /// 这条不为了「深度 1 是对的」，而是让「递归被删了」这件事**一定会红**：
    /// 如果 `walk` 哪天丢了递归，上面那条测试会红，而这条会绿 —— 两条一起
    /// 才能把「深度真的在起作用」钉死。
    #[test]
    fn depth_one_does_not_see_nested_skills() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("daisyui/usage")).unwrap();
        std::fs::write(d.path().join("daisyui/SKILL.md"), md("daisyui", "父")).unwrap();
        std::fs::write(d.path().join("daisyui/usage/SKILL.md"), md("u", "子")).unwrap();

        let shallow = SkillRoot {
            label: String::new(),
            path: d.path().to_path_buf(),
            max_depth: 1,
        };
        let body = &shelf_sensor(vec![shallow]).read()[0].1;
        assert!(body.contains("- daisyui — 父"), "{body}");
        assert!(!body.contains("daisyui/usage"), "{body}");
    }

    /// 空目录（分类目录只分组、自己不是 skill）⇒ **也要往下找**。
    ///
    /// `daisyui/` 是「既是 skill 又是分类目录」，这个测试盖的是另一种：
    /// 纯分类目录（自己没有 SKILL.md）。
    #[test]
    fn grouping_dir_without_skill_md_still_descends() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("group/child")).unwrap();
        std::fs::write(d.path().join("group/child/SKILL.md"), md("c", "子")).unwrap();

        let body = &skill_sensor(d.path()).read()[0].1;
        assert!(body.contains("- group/child — 子"), "{body}");
    }

    /// `.git` / `.next` 这类点目录不往下走（白付 IO，而且里面不可能有技能）。
    #[test]
    fn dot_directories_are_ignored() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".git/objects")).unwrap();
        std::fs::write(d.path().join(".git/objects/SKILL.md"), md("fake", "假的")).unwrap();

        assert!(skill_sensor(d.path()).read().is_empty());
    }

    /// 根目录不存在是**常态**（新机器）—— 不许 panic、不许刷屏。
    #[test]
    fn missing_root_is_silent() {
        let d = tempfile::tempdir().unwrap();
        let nope = d.path().join("does-not-exist");
        assert!(skill_sensor(&nope).read().is_empty());
    }

    /// 没 `SKILL.md` 的子目录跳过，但**不能连累正常的那本**。
    #[test]
    fn dir_without_skill_md_is_skipped_without_taking_others_down() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("stray")).unwrap();
        assert!(
            skill_sensor(d.path()).read().is_empty(),
            "只有个空目录 ⇒ 什么都不列"
        );

        std::fs::create_dir_all(d.path().join("real")).unwrap();
        std::fs::write(d.path().join("real/SKILL.md"), md("real", "正常的")).unwrap();

        let body = &skill_sensor(d.path()).read()[0].1;
        assert!(body.contains("- real"), "{body}");
        assert!(!body.contains("stray"), "{body}");
    }

    #[test]
    fn file_without_frontmatter_is_skipped() {
        let d = skill_root(&[("nofm", "没有 frontmatter 的裸 markdown\n".to_string())]);
        assert!(skill_sensor(d.path()).read().is_empty());
    }

    /// 块标量（`|` 字面 / `>` 折叠）都要能读。
    #[test]
    fn block_scalar_description_is_parsed() {
        let d = skill_root(&[
            (
                "literal",
                "---\nname: literal\ndescription: |\n  第一行。\n  第二行\n---\n".to_string(),
            ),
            (
                "folded",
                "---\nname: folded\ndescription: >\n  折叠第一行\n  折叠第二行\n---\n".to_string(),
            ),
        ]);
        let body = &skill_sensor(d.path()).read()[0].1;
        assert!(body.contains("- literal — 第一行"), "{body}");
        assert!(
            body.contains("- folded — 折叠第一行 折叠第二行"),
            "折叠标量要拼成一行：{body}"
        );
    }

    /// ⭐⭐ **契约：新装一本，下一次 read 必须看见 —— 不许缓存。**
    ///
    /// 这条防的就是 #765 原设计的「内存态」。缓存一加进来这个测试就红，
    /// 而不是等到某天 agent 发现「我装的 skill 不出现」且查不出来。
    #[test]
    fn newly_added_skill_shows_up_without_restart() {
        let d = tempfile::tempdir().unwrap();
        let s = skill_sensor(d.path());
        assert!(s.read().is_empty());

        std::fs::create_dir_all(d.path().join("fresh")).unwrap();
        std::fs::write(d.path().join("fresh/SKILL.md"), md("fresh", "刚装的")).unwrap();

        let out = s.read();
        assert!(
            !out.is_empty(),
            "新装的 skill 必须立刻可见（不缓存、不重启）"
        );
        assert!(out[0].1.contains("- fresh — 刚装的"), "{:?}", out[0].1);
    }

    /// ⭐⭐ **契约：改了 description 立刻生效。**
    ///
    /// 这条比上一条更阴：**即使用「父目录 mtime」做失效信号也过不了** ——
    /// 改 `SKILL.md` 的**内容**不会改父目录的 mtime。
    #[test]
    fn edited_description_takes_effect_immediately() {
        let d = skill_root(&[("x", md("x", "旧的"))]);
        let s = skill_sensor(d.path());
        assert!(s.read()[0].1.contains("旧的"));

        std::fs::write(d.path().join("x/SKILL.md"), md("x", "新的")).unwrap();
        assert!(
            s.read()[0].1.contains("新的"),
            "改内容也要立刻生效（父目录 mtime 抓不到这个）"
        );
    }

    // ── 纯函数：首句 / frontmatter ──

    #[test]
    fn first_sentence_stops_at_author_boundary() {
        assert_eq!(first_sentence("干这个。后面不要"), "干这个");
        assert_eq!(first_sentence("干这个；后面不要"), "干这个");
        assert_eq!(first_sentence("Do this. Not that"), "Do this");
        // ⚠️ 小数点不该切
        assert_eq!(first_sentence("支持 1.5 倍缩放"), "支持 1.5 倍缩放");
        // 没有边界 ⇒ 全长。**不许按字数硬截**（截出来是断头句）
        let long = "很长的一句话没有任何句号";
        assert_eq!(first_sentence(long), long);
    }

    #[test]
    fn strip_frontmatter_handles_bom_crlf_and_unclosed() {
        assert_eq!(
            strip_frontmatter("---\nname: a\n---\nbody"),
            Some("name: a\n")
        );
        assert_eq!(
            strip_frontmatter("\u{feff}---\r\nname: a\r\n---\r\nbody"),
            Some("name: a\r\n"),
            "BOM + CRLF 都要能读"
        );
        assert_eq!(strip_frontmatter("没有 frontmatter"), None);
        assert_eq!(strip_frontmatter("---\nname: a\n"), None, "没闭合 ⇒ 当没有");
        assert_eq!(
            strip_frontmatter("---x\nname: a\n---\n"),
            None,
            "第一行必须是纯 `---`，`---x` 不算"
        );
    }

    #[test]
    fn frontmatter_field_ignores_prefixed_keys() {
        // `names: x` 不能被当成 `name`
        let fm = "names: 干扰\nname: 真的\n";
        assert_eq!(frontmatter_field(fm, "name").as_deref(), Some("真的"));
        // 内联引号要剥掉
        assert_eq!(
            frontmatter_field("name: \"quoted\"\n", "name").as_deref(),
            Some("quoted")
        );
        // 不存在的键
        assert_eq!(frontmatter_field("name: a\n", "description"), None);
    }

    #[test]
    fn nested_flag_only_reads_inside_its_section() {
        assert!(nested_flag_true(
            "metadata:\n  internal: true\n",
            "metadata",
            "internal"
        ));
        // 退回到顶层之后就不认了
        assert!(!nested_flag_true(
            "metadata:\n  other: 1\ninternal: true\n",
            "metadata",
            "internal"
        ));
        assert!(!nested_flag_true(
            "metadata:\n  internal: false\n",
            "metadata",
            "internal"
        ));
        assert!(!nested_flag_true("", "metadata", "internal"));
    }

    // ═══════════════════ 用户在场（#155） ═══════════════════

    use std::time::{Duration, Instant};

    fn eval(
        idle_secs: Option<u64>,
        visible: Option<bool>,
        manual: bool,
        threshold_secs: u64,
    ) -> PresenceSnapshot {
        let now = Instant::now();
        evaluate_presence(
            now,
            idle_secs.map(|s| now - Duration::from_secs(s)),
            visible,
            manual,
            Duration::from_secs(threshold_secs),
        )
    }

    // ── 规则 1：手动最权威 ──

    #[test]
    fn manual_away_beats_everything() {
        // 就算刚有交互（idle=0）、窗口可见，手动的「离开」也压得住
        let s = eval(Some(0), Some(true), true, 600);
        assert_eq!(s.presence, UserPresence::Away);
        assert!(s.manual, "必须标记成手动 —— agent 要据此调可信度");
        assert_eq!(s.since, None, "手动离开没有起点，编一个「多久」就是撒谎");
    }

    // ── 规则 2：不可见立刻 Away，不等阈值 ──

    #[test]
    fn invisible_is_away_immediately_even_below_threshold() {
        // idle 只有 1 秒，远没到 600 秒阈值 —— 但窗口看不见了
        let s = eval(Some(1), Some(false), false, 600);
        assert_eq!(s.presence, UserPresence::Away);
        assert!(!s.manual, "这是推断出来的，不是人说的");
        assert_eq!(s.since, Some(Duration::from_secs(1)));
    }

    #[test]
    fn invisible_without_activity_reports_away_without_duration() {
        // 从没收到过交互 + 不可见 ⇒ 走了，但「多久」不知道
        let s = eval(None, Some(false), false, 600);
        assert_eq!(s.presence, UserPresence::Away);
        assert_eq!(s.since, None);
    }

    // ── 规则 3：从没信号 ⇒ Unknown（这条最容易写错）──

    #[test]
    fn no_signal_ever_is_unknown_not_away() {
        // ⚠️⚠️ 这是本单最重要的判据：`None` 若落进超时判断，
        // 只能编一个「离开」，而真相是「还没同步过」。
        let s = eval(None, None, false, 600);
        assert_eq!(s.presence, UserPresence::Unknown);
        assert_ne!(s.presence, UserPresence::Away);
    }

    #[test]
    fn no_activity_but_visible_is_still_unknown() {
        // 只看得到「窗口可见」也不够 —— 不知道多久没交互
        let s = eval(None, Some(true), false, 600);
        assert_eq!(s.presence, UserPresence::Unknown);
    }

    // ── 规则 4：超时 ──

    #[test]
    fn idle_over_threshold_is_away() {
        let s = eval(Some(601), Some(true), false, 600);
        assert_eq!(s.presence, UserPresence::Away);
        assert_eq!(s.since, Some(Duration::from_secs(601)));
    }

    #[test]
    fn exactly_at_threshold_is_away() {
        // 边界取「大于等于」—— 阈值的语义是「到这个数就算走了」
        let s = eval(Some(600), Some(true), false, 600);
        assert_eq!(s.presence, UserPresence::Away);
    }

    // ── 规则 5：默认常态 ──

    #[test]
    fn recent_activity_while_visible_is_present() {
        let s = eval(Some(5), Some(true), false, 600);
        assert_eq!(s.presence, UserPresence::Present);
        assert_eq!(s.since, None);
    }

    #[test]
    fn just_below_threshold_is_present() {
        let s = eval(Some(599), Some(true), false, 600);
        assert_eq!(s.presence, UserPresence::Present);
    }

    // ── sensor：只有 Away 才产出 ──

    fn read_presence(source: MemoryUserPresence) -> Vec<Reading> {
        UserPresenceSensor::new(Arc::new(source)).read()
    }

    #[test]
    fn sensor_silent_when_present() {
        let m = MemoryUserPresence::new();
        m.report_activity();
        assert_eq!(read_presence(m), vec![], "常态不注入 —— 零 token");
    }

    #[test]
    fn sensor_silent_when_unknown() {
        assert_eq!(
            read_presence(MemoryUserPresence::new()),
            vec![],
            "拿不准就不说 —— 绝不能把 Unknown 渲染成 away"
        );
    }

    #[test]
    fn sensor_reports_manual_away_without_duration() {
        let m = MemoryUserPresence::new();
        m.report_activity();
        m.set_manual_away(true);
        assert_eq!(
            read_presence(m),
            vec![(
                "user_presence".to_string(),
                "away (set manually)".to_string()
            )]
        );
    }

    #[test]
    fn sensor_reports_inferred_away_with_bucket() {
        // 直接用假的 source，避免跟真实时钟赛跑
        struct Fake(PresenceSnapshot);
        impl UserPresenceSource for Fake {
            fn snapshot(&self) -> PresenceSnapshot {
                self.0
            }
        }
        let sensor = UserPresenceSensor::new(Arc::new(Fake(PresenceSnapshot {
            presence: UserPresence::Away,
            manual: false,
            since: Some(Duration::from_secs(23 * 60)),
        })));
        assert_eq!(
            sensor.read(),
            vec![("user_presence".to_string(), "away (idle 5-30m)".to_string())]
        );
    }

    #[test]
    fn user_presence_sensor_name_is_stable() {
        // ⚠️ `Hooks::add` 按名字静默覆盖 —— 改名等于改契约
        let s = UserPresenceSensor::new(Arc::new(MemoryUserPresence::new()));
        assert_eq!(s.name(), "user-presence");
    }

    // ── 时长分档 ──

    #[test]
    fn idle_buckets() {
        assert_eq!(format_idle(Duration::from_secs(0)), "<1m");
        assert_eq!(format_idle(Duration::from_secs(59)), "<1m");
        assert_eq!(format_idle(Duration::from_secs(60)), "1-5m");
        assert_eq!(format_idle(Duration::from_secs(299)), "1-5m");
        assert_eq!(format_idle(Duration::from_secs(300)), "5-30m");
        assert_eq!(format_idle(Duration::from_secs(1799)), "5-30m");
        assert_eq!(format_idle(Duration::from_secs(1800)), ">30m");
        assert_eq!(format_idle(Duration::from_secs(99_999)), ">30m");
    }

    // ── 阈值钳制 ──

    #[test]
    fn threshold_clamps_to_bounds_not_to_default() {
        assert_eq!(clamp_threshold_secs(0), MIN_IDLE_THRESHOLD_SECS);
        assert_eq!(clamp_threshold_secs(5), 10);
        assert_eq!(clamp_threshold_secs(600), 600);
        assert_eq!(clamp_threshold_secs(u64::MAX), MAX_IDLE_THRESHOLD_SECS);
    }

    // ── 状态源的读写语义 ──

    #[test]
    fn report_activity_does_not_clear_manual_away() {
        // ⚠️ 2026-11-26 煊拍板：手动「离开」要按 Slack 那样留着，
        // 交互不自动撤销。这条测试是那条决定的守门人。
        let m = MemoryUserPresence::new();
        m.set_manual_away(true);
        m.report_activity();
        assert!(m.manual_away());
        assert_eq!(
            UserPresenceSource::snapshot(&m).presence,
            UserPresence::Away
        );
    }

    #[test]
    fn clearing_manual_away_returns_to_present() {
        let m = MemoryUserPresence::new();
        m.report_activity();
        m.set_manual_away(true);
        m.set_manual_away(false);
        assert_eq!(
            UserPresenceSource::snapshot(&m).presence,
            UserPresence::Present
        );
    }

    #[test]
    fn threshold_is_stored_and_readable() {
        let m = MemoryUserPresence::new();
        assert_eq!(m.threshold_secs(), DEFAULT_IDLE_THRESHOLD_SECS);
        m.set_threshold_secs(10);
        assert_eq!(m.threshold_secs(), 10);
    }

    #[test]
    fn default_threshold_is_ten_minutes() {
        assert_eq!(DEFAULT_IDLE_THRESHOLD_SECS, 600);
    }

    // ═══════════════════ todo 感知（2026-12-06）═══════════════════

    use crate::domain::todo::TodoStatus as TS;

    fn mk_todo(content: &str, status: TS, assignee: Option<&str>, created_by: &str) -> TodoBrief {
        TodoBrief {
            id: format!("t_{content}"),
            content: content.into(),
            status,
            assignee: assignee.map(str::to_string),
            created_by: created_by.into(),
        }
    }

    struct FakeTodo(Vec<TodoBrief>);
    impl TodoSource for FakeTodo {
        fn related(&self, _agent_id: &str) -> Vec<TodoBrief> {
            self.0.clone()
        }
        fn name(&self) -> &str {
            "fake-todo"
        }
    }

    fn todo_read(items: Vec<TodoBrief>) -> String {
        let sensor = TodoSensor::new("adai", Arc::new(FakeTodo(items)));
        let readings = sensor.read();
        assert_eq!(readings.len(), 1, "todo sensor 单 key");
        assert_eq!(readings[0].0, "todo");
        readings[0].1.clone()
    }

    #[test]
    fn todo_分桶互斥_我建的又派给我只进我头上的() {
        let body = todo_read(vec![
            // 我建的、又派给我 ⇒ 只进 A，不进 B
            mk_todo("自己的活", TS::Pending, Some("agent:adai"), "agent:adai"),
        ]);
        assert!(body.contains("- [待接单] 自己的活"), "进 A");
        assert!(
            body.contains("累计创建 0 条"),
            "不进 B：我建但不压我头上的应为 0"
        );
    }

    #[test]
    fn todo_pending_待接单_doing_在做() {
        let body = todo_read(vec![
            mk_todo("待办活", TS::Pending, Some("agent:adai"), "user"),
            mk_todo("手上的活", TS::Doing, Some("agent:adai"), "user"),
        ]);
        assert!(body.contains("- [待接单] 待办活"));
        assert!(body.contains("- [在做] 手上的活"));
    }

    #[test]
    fn todo_done_和_cancelled_不进我头上的() {
        let body = todo_read(vec![
            mk_todo("做完的", TS::Done, Some("agent:adai"), "user"),
            mk_todo("取消的", TS::Cancelled, Some("agent:adai"), "user"),
        ]);
        assert!(body.contains("我头上的（0）:"), "已结的不压头上");
        assert!(!body.contains("做完的"));
        assert!(!body.contains("取消的"));
    }

    #[test]
    fn todo_桶b_派出去和便条分开数_含已结累计() {
        let body = todo_read(vec![
            mk_todo("派给小拓", TS::Pending, Some("agent:t3"), "agent:adai"),
            mk_todo("随手记的一句", TS::Doing, None, "agent:adai"),
            // 已结：不进未结，但进累计
            mk_todo("早就做完", TS::Done, Some("agent:t1"), "agent:adai"),
        ]);
        assert!(body.contains("未结 2 条（派出去 1 / 便条 1）"));
        assert!(body.contains("累计创建 3 条"), "累计含 done");
        // #1531：桶 B 未结的逐条列，每条带状态 + 派给谁 / 便条
        assert!(
            body.contains("- [待接单] 派给小拓"),
            "未结的派出去条目要列出、带状态"
        );
        assert!(body.contains("→ agent:t3"), "派出去的要显示派给谁");
        assert!(
            body.contains("- [在做] 随手记的一句"),
            "便条也要列出、doing 显示在做"
        );
        assert!(body.contains("→ 便条(无人认领)"), "无人认领的要标明便条");
        // 已结的不进逐条列（只在累计里）
        assert!(!body.contains("早就做完"), "已结的不逐条列");
        // 汇总行不再有「详情自己查」
        assert!(!body.contains("详情自己查"));
    }

    #[test]
    fn todo_身份必须拼前缀_裸id匹配不到() {
        // 库里存 agent:adai；sensor 拿裸 id "adai"，内部拼前缀后应命中
        let body = todo_read(vec![mk_todo(
            "我的活",
            TS::Pending,
            Some("agent:adai"),
            "user",
        )]);
        assert!(body.contains("- [待接单] 我的活"), "拼前缀后命中");

        // 反过来：若库里是裸 "adai"（不该出现），拼前缀匹配不到 ⇒ 不进 A
        let body = todo_read(vec![mk_todo("裸id的活", TS::Pending, Some("adai"), "user")]);
        assert!(body.contains("我头上的（0）:"), "裸 id 不命中");
    }

    #[test]
    fn todo_超过十条只列前十_其余报数() {
        let items: Vec<TodoBrief> = (0..12)
            .map(|i| mk_todo(&format!("活{i}"), TS::Pending, Some("agent:adai"), "user"))
            .collect();
        let body = todo_read(items);
        assert!(body.contains("我头上的（12，只列前 10）:"));
        assert!(body.contains("…还有 2 条"));
        assert!(!body.contains("活10"), "第 11 条不列");
        assert!(!body.contains("活11"), "第 12 条不列");
    }

    #[test]
    fn todo_没活也注入_带纪律文字() {
        let body = todo_read(vec![]);
        assert!(body.contains("开始处理改 doing，做完改 done"));
        assert!(body.contains("我头上的（0）:"));
        assert!(body.contains("累计创建 0 条"));
    }

    #[test]
    fn todo_source_读失败返回空_不panic() {
        // Sensor 契约：读不到不 panic。FakeTodo 返回空即模拟读失败后的空。
        let body = todo_read(vec![]);
        assert!(!body.is_empty(), "空也应产出纪律文字，而不是 panic");
    }

    // ═══════════════ 列表目录 hint（#1442）═══════════════

    /// 带 list 目录的 fake —— 覆盖 `lists()`。
    struct FakeTodoWithLists(Vec<TodoListBrief>);
    impl TodoSource for FakeTodoWithLists {
        fn related(&self, _agent_id: &str) -> Vec<TodoBrief> {
            vec![]
        }
        fn lists(&self) -> Vec<TodoListBrief> {
            self.0.clone()
        }
        fn name(&self) -> &str {
            "fake-with-lists"
        }
    }

    fn list_brief(id: &str, name: &str, open: i64) -> TodoListBrief {
        TodoListBrief {
            id: id.into(),
            name: name.into(),
            open_count: open,
        }
    }

    #[test]
    fn todo_桶a每条带id() {
        let body = todo_read(vec![mk_todo(
            "精确活",
            TS::Pending,
            Some("agent:adai"),
            "user",
        )]);
        assert!(
            body.contains("- [待接单] 精确活 #t_精确活"),
            "id 要进桶 A，note/update/delete 才引用得到"
        );
    }

    #[test]
    fn todo_列表目录_空列表也列_格式名id未结() {
        let body =
            render_todo_lists_block(&[list_brief("l1", "工作", 3), list_brief("l2", "空列表", 0)]);
        assert!(body.contains("工作(l1) 未结3"));
        assert!(body.contains("空列表(l2) 未结0"), "空列表也必须列");
    }

    #[test]
    fn todo_列表目录_超护栏只列前n加报数() {
        let lists: Vec<TodoListBrief> = (0..15)
            .map(|i| list_brief(&format!("l{i}"), &format!("列表{i}"), i))
            .collect();
        let body = render_todo_lists_block(&lists);
        assert!(body.contains("列表0(l0) 未结0"));
        assert!(
            !body.contains("列表12(l12)"),
            "第 13 个（index 12）不该列，护栏是 12"
        );
        assert!(body.contains("…还有 3 个"));
    }

    #[test]
    fn todo_有lists产两块_无lists只一块() {
        // 有 lists ⇒ 额外产出 todo_lists 块
        let sensor = TodoSensor::new(
            "adai",
            Arc::new(FakeTodoWithLists(vec![list_brief("l1", "工作", 2)])),
        );
        let readings = sensor.read();
        assert_eq!(readings.len(), 2, "有可选列表 ⇒ todo + todo_lists 两块");
        assert_eq!(readings[1].0, "todo_lists");
        assert!(readings[1].1.contains("工作(l1) 未结2"));

        // 默认 lists() 空 ⇒ 只有 todo 块（FakeTodo 没覆盖）
        let sensor = TodoSensor::new("adai", Arc::new(FakeTodo(vec![])));
        let readings = sensor.read();
        assert_eq!(readings.len(), 1, "没有可选列表 ⇒ 不产空块，省 token");
        assert_eq!(readings[0].0, "todo");
    }

    // ═══════════════ 工作台上下文快照（#1668）═══════════════

    #[test]
    fn workbench_context_覆盖语义_seq单调() {
        let store = MemoryWorkbenchContext::new();
        store.set("t1", "24h 视图", 3);
        store.set("t1", "7d 视图", 5);
        // 迟到的旧 seq 不能盖掉更新的（防 IPC 乱序）
        store.set("t1", "1h 视图（迟到）", 2);
        assert_eq!(
            store.context_of("t1"),
            Some(("7d 视图".to_string(), 5)),
            "只留 seq 最大的那条"
        );
    }

    #[test]
    fn workbench_context_per_agent_隔离() {
        let store = MemoryWorkbenchContext::new();
        store.set("t1", "t1 的图表", 1);
        store.set("t2", "t2 的图表", 1);
        let s1 =
            WorkbenchContextSensor::new("t1", Arc::new(store) as Arc<dyn WorkbenchContextSource>);
        assert_eq!(
            s1.read(),
            vec![("workbench_context".to_string(), "t1 的图表".to_string())]
        );
        // 没报过的 agent 不产 reading（不编）
        let s3 = WorkbenchContextSensor::new("t3", Arc::new(MemoryWorkbenchContext::new()));
        assert!(s3.read().is_empty());
    }

    #[test]
    fn workbench_context_空文本不注入() {
        let store = MemoryWorkbenchContext::new();
        store.set("t1", "", 1);
        let sensor = WorkbenchContextSensor::new("t1", Arc::new(store));
        assert!(sensor.read().is_empty(), "空快照不占 token");
    }

    #[test]
    fn workbench_context_sensor_name_稳定() {
        let sensor = WorkbenchContextSensor::new("t1", Arc::new(MemoryWorkbenchContext::new()));
        assert_eq!(sensor.name(), "workbench-context");
    }

    // ═══════════════════ 部门白板（#1748）：board_charter / board_hint ═══════════════════

    struct FakeBoard(Option<BoardBrief>);
    impl BoardSource for FakeBoard {
        fn brief(&self, _agent_id: &str) -> Option<BoardBrief> {
            self.0.clone()
        }
        fn name(&self) -> &str {
            "fake-board"
        }
    }

    fn board_charter(title: &str, body: &str, version: i64, author: &str) -> BoardCharterBrief {
        BoardCharterBrief {
            title: title.into(),
            body: body.into(),
            version,
            author: author.into(),
        }
    }

    fn board_brief(charters: Vec<BoardCharterBrief>, hint: HintCounts) -> BoardBrief {
        BoardBrief {
            section_name: "开发".into(),
            lead: None,
            charters,
            hint,
        }
    }

    #[test]
    fn board_sensor_两个_reading_顺序是_charter_在前_hint_在后() {
        let s = BoardSensor::new(
            "cet",
            Arc::new(FakeBoard(Some(board_brief(
                vec![board_charter("目标", "把白板做出来", 2, "user")],
                HintCounts {
                    my_open_proposes: 2,
                    replied_to_mine: 1,
                    new_proposes: 3,
                },
            )))),
        );
        let r = s.read();
        assert_eq!(r.len(), 2, "一个 sensor 出两个 reading");
        assert_eq!(r[0].0, "board_charter", "章程在前（更稳）");
        assert_eq!(r[1].0, "board_hint", "计数在后（更易变）");
        // V13：一行三段，格式照设计稿
        assert_eq!(
            r[1].1,
            "部门白板（开发）：我的 propose 2 条 · 我提的 propose 有新回复 1 条 · 新 propose 3 条"
        );
        assert!(!r[1].1.contains("目标"), "V13：hint 里不能出现任何标题");
        // V15：charter 带版本 + 作者
        assert!(r[0].1.contains("v2 · user · 目标"), "实际：{}", r[0].1);
        assert!(r[0].1.contains("把白板做出来"));
    }

    #[test]
    fn board_sensor_全_0_就不出_hint_没章程就不出_charter() {
        let s = BoardSensor::new(
            "cet",
            Arc::new(FakeBoard(Some(board_brief(vec![], HintCounts::default())))),
        );
        assert!(s.read().is_empty(), "三项全 0 + 没章程 ⇒ 一个字都不出");

        // 只有 hint
        let s = BoardSensor::new(
            "cet",
            Arc::new(FakeBoard(Some(board_brief(
                vec![],
                HintCounts {
                    my_open_proposes: 1,
                    ..Default::default()
                },
            )))),
        );
        let r = s.read();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, "board_hint");

        // 只有章程
        let s = BoardSensor::new(
            "cet",
            Arc::new(FakeBoard(Some(board_brief(
                vec![board_charter("目标", "正文", 1, "user")],
                HintCounts::default(),
            )))),
        );
        let r = s.read();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, "board_charter");
    }

    #[test]
    fn board_sensor_不在任何部门_一个_reading_都不出() {
        let s = BoardSensor::new("cet", Arc::new(FakeBoard(None)));
        assert!(s.read().is_empty(), "不在部门里 ⇒ 不注入、也不编空块");
        assert!(compose(&s.read()).is_none());
    }

    #[test]
    fn board_charter_头行带领队() {
        let mut b = board_brief(
            vec![board_charter("目标", "正文", 1, "user")],
            HintCounts::default(),
        );
        b.lead = Some("er".into());
        let text = render_board_charter(&b).unwrap();
        assert!(
            text.starts_with("部门白板（开发） · 领队：er · 章程"),
            "领队要 hint 进 board_charter 头行：{text}"
        );
    }

    #[test]
    fn board_charter_正文不截断_带作者() {
        // 煊 2026-12-24：章程正文先不做长度限制 —— 长正文要原样全出，不截、不加 …
        let long = "字".repeat(2000);
        let b = board_brief(
            vec![board_charter("长章程", &long, 1, "agent:ade")],
            HintCounts::default(),
        );
        let text = render_board_charter(&b).unwrap();
        assert!(!text.contains('…'), "不截断就不该有 …：{text}");
        assert!(
            text.contains("v1 · agent:ade · 长章程"),
            "agent 写的也带作者（V15）：{text}"
        );
        let body_line = text.lines().nth(2).unwrap().trim();
        assert_eq!(
            body_line.chars().count(),
            2000,
            "正文原样全量（不按 300 字截）"
        );
    }

    #[test]
    fn board_charter_条数有上限() {
        let many: Vec<_> = (0..6)
            .map(|i| board_charter(&format!("章{i}"), "正文", 1, "user"))
            .collect();
        let b = board_brief(many, HintCounts::default());
        let text = render_board_charter(&b).unwrap();
        assert!(text.contains("章0") && text.contains("章3"));
        assert!(!text.contains("章4"), "超过 4 条不展开：{text}");
        assert!(text.contains("…还有 2 条章程"), "但要说还剩几条：{text}");
    }

    #[test]
    fn board_sensor_name_稳定() {
        let s = BoardSensor::new("cet", Arc::new(FakeBoard(None)));
        assert_eq!(s.name(), "board");
    }
    #[test]
    fn board_charter_标题也有上限_按字符截() {
        let long = "标".repeat(BOARD_CHARTER_TITLE_MAX + 20);
        let b = board_brief(
            vec![board_charter(&long, "正文", 1, "user")],
            HintCounts::default(),
        );
        let text = render_board_charter(&b).unwrap();
        let title_line = text.lines().nth(1).unwrap();
        assert!(
            title_line.ends_with('…'),
            "长标题要截到上限 + …：{title_line}"
        );
        // `  - v1 · user · ` 前缀之后的标题部分 = 60 + 1 个字符
        let shown = title_line.split(" · ").nth(2).unwrap();
        assert_eq!(shown.chars().count(), BOARD_CHARTER_TITLE_MAX + 1);
    }

    // ═══════════════════ 工作签名（2026-12-26） ═══════════════════

    struct FakeSignature(Option<String>);

    impl WorkSignatureSource for FakeSignature {
        fn current(&self) -> Option<String> {
            self.0.clone()
        }
    }

    #[test]
    fn work_signature_sensor_name_is_stable() {
        // ⚠️ `Hooks::add` 按名字静默覆盖 —— 改名等于改契约
        let s = WorkSignatureSensor::new(Arc::new(FakeSignature(None)));
        assert_eq!(s.name(), "work-signature");
    }

    #[test]
    fn work_signature_sensor_injects_one_reading_when_set() {
        let s = WorkSignatureSensor::new(Arc::new(FakeSignature(Some("生病难受中".into()))));
        assert_eq!(
            s.read(),
            vec![("user_signature".to_string(), "生病难受中".to_string())]
        );
    }

    /// 没设 / 全是空白 ⇒ **一个字都不注入**（同 `skills` 空清单、`Present`）。
    #[test]
    fn work_signature_sensor_silent_when_unset_or_blank() {
        for raw in [None, Some(String::new()), Some("  \n ".to_string())] {
            let s = WorkSignatureSensor::new(Arc::new(FakeSignature(raw)));
            assert!(s.read().is_empty());
        }
    }

    /// 信任边界：source 给回带换行的原文 ⇒ 传感器再归一一次（HUD 一行不能破）。
    #[test]
    fn work_signature_sensor_sanitizes_newlines() {
        let s = WorkSignatureSensor::new(Arc::new(FakeSignature(Some("吃饭\n有事call".into()))));
        assert_eq!(
            s.read(),
            vec![("user_signature".to_string(), "吃饭 有事call".to_string())]
        );
    }

    /// 真路径：从 `preferences.json` 读 → 落盘到感知的往返。
    #[test]
    fn fs_work_signature_source_reads_preferences_and_sensor_says_it() {
        let dir = tempfile::TempDir::with_prefix("legion-sig-").unwrap();
        let s = WorkSignatureSensor::new(Arc::new(FsWorkSignatureSource::new(dir.path())));
        assert!(s.read().is_empty(), "没设过 ⇒ 不注入");

        let p = crate::preferences::Preferences {
            work_signature: Some("生病难受中".into()),
            ..Default::default()
        };
        crate::preferences::save(dir.path(), &p).unwrap();
        assert_eq!(
            s.read(),
            vec![("user_signature".to_string(), "生病难受中".to_string())]
        );
    }
}
