//! 电脑操控活跃检测 —— 两个 deadline 的共享时间戳（#1688）。
//!
//! # 这是什么
//!
//! agent 用 `legion_desktop` 操控本机时，界面上要能看见「谁在操控」，用户动鼠标要能抢回来。
//! 机制是**两个 deadline 互相顶**（煊 2026-12-21 拍的模型），没有状态位、不读锁：
//!
//! ```text
//! agentDeadline = 最近一次 desktop 工具调用 + T
//! userDeadline  = 最近一次用户鼠标活动   + T
//!
//! 绿 = now < userDeadline
//! 蓝 = now < agentDeadline      （且不是绿）
//! 都不在 → 指示条消失
//! ```
//!
//! **丢一个事件 T 秒后自愈**（不像锁那样卡死）—— 这是这个模型白捡的好处。
//!
//! # 谁写、谁读
//!
//! | 事 | 在哪 |
//! |---|---|
//! | `note_agent_call` | `legion_ides::desktop_tool` 的 `call` 入口（每次 `legion_desktop` 调用） |
//! | `note_user_activity` | 壳的全局鼠标钩子（Windows `WH_MOUSE_LL`），**只在岛亮着时**调 |
//! | `set_ttl_secs` | 壳启动时 + 设置项改档位时（`set_desktop_activity_ttl_secs`）|
//! | `is_user_controlling` | `legion_desktop` 的**拒门**：绿期间直接拒，不碰桌面 |
//! | `snapshot` | 壳的 `desktop_activity_status` 命令（前端轮询画指示条） |
//!
//! # ⚠️ 这是进程内共享态（不是落盘态）
//!
//! 三个时间戳 + TTL 都是 `AtomicU64`（全局）。legion 的壳和 agent 执行体**同一个进程**
//! （`src-tauri` 直接链 `legion-ides`），所以一张表两边都看得见。
//! 重启后归零 = 一切都过期了，正是对的。
//!
//! ⚠️ 阈值是**内存里这一份**：壳启的时候从 `preferences` 读一次 + 改档位时再写，
//!    `desktop_tool` 不读盘（它只读这里的 `TTL_MS`）。
//!
//! ⚠️ 用 `SystemTime`（不是 `Instant`）：前端要拿 `remainingMs` 自己去跑动画，
//!    两边得是同一把钟。系统时间被改会乱 ⇒ 下次调用/鼠标事件自己把它顶回来。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// 默认阈值（秒）。跟前端 `DEFAULT_DESKTOP_ACTIVITY_TTL` 一致。
pub const DEFAULT_TTL_SECS: u64 = 30;

/// 合法档位（秒）—— 跟前端 `DESKTOP_ACTIVITY_TTL_OPTIONS` **一字不差**。
///
/// ⚠️ 跨语言没法共享字面量：加档位时两边一起改（`preferences` 的测试盯着这边，
///    `check:i18n` 不盯这个）。
pub const TTL_OPTIONS: [u64; 5] = [5, 10, 20, 30, 60];

static TTL_MS: AtomicU64 = AtomicU64::new(DEFAULT_TTL_SECS * 1000);
static AGENT_LAST_MS: AtomicU64 = AtomicU64::new(0);
static USER_LAST_MS: AtomicU64 = AtomicU64::new(0);
static AGENT_ID: Mutex<Option<String>> = Mutex::new(None);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 设阈值（秒）。壳在启动时读一次 `preferences` + 改档位时再调。
///
/// 不在 [`TTL_OPTIONS`] 里的值也照收（存进来的就是合法的了 —— 归一是
/// `preferences` 那边干的），只挡 `0`：那会让两个 deadline 立刻过期 ⇒ 条永远不亮。
pub fn set_ttl_secs(secs: u64) {
    let s = if TTL_OPTIONS.contains(&secs) {
        secs
    } else {
        DEFAULT_TTL_SECS
    };
    TTL_MS.store(s * 1000, Ordering::Relaxed);
}

/// 现在的阈值（秒）。
pub fn ttl_secs() -> u64 {
    TTL_MS.load(Ordering::Relaxed) / 1000
}

/// 记一次 `legion_desktop` 调用（续 `agentDeadline`）。
///
/// 返回 `true` ⇒ **此刻用户正在接管**（`now < userDeadline`）⇒ 调用方应当拒。
///
/// ⚠️ 即便被拒**也要先续上 agentDeadline**（煊定的表：「绿时 agent 还在调 desktop →
/// 被拒，但这次尝试照样续 agentDeadline」）—— agent 被拒说明它还在跑，它一停才该收条。
pub fn note_agent_call(agent_id: &str) -> bool {
    let now = now_ms();
    AGENT_LAST_MS.store(now, Ordering::Relaxed);
    if let Ok(mut g) = AGENT_ID.lock() {
        *g = Some(agent_id.to_string());
    }
    now < USER_LAST_MS.load(Ordering::Relaxed) + TTL_MS.load(Ordering::Relaxed)
}

/// 用户接管中？（拒门判据）
pub fn is_user_controlling() -> bool {
    let now = now_ms();
    now < USER_LAST_MS.load(Ordering::Relaxed) + TTL_MS.load(Ordering::Relaxed)
}

/// 用户动了一下鼠标（续 `userDeadline`）。
///
/// ⚠️ 调用方（壳的鼠标钩子）**只在岛亮着的时候调它** —— 平时鼠标一抖也算事的话，
///    会给空闲 agent 发一条「用户正在操控电脑」⇒ 起一个 turn 烧 token。
pub fn note_user_activity() {
    USER_LAST_MS.store(now_ms(), Ordering::Relaxed);
}

/// 鼠标钩子那一侧用的：**岛亮着（蓝或绿）才续 `userDeadline`**，没亮就什么都不做。
///
/// 返回 `true` = 这次算数（续了）。
///
/// 这是煊定的三条规矩之二：「只有蓝在显示时，用户动鼠标才算事」。
/// 绿的时候也要继续续 —— 「用户持续移动 → 绿保持」。
pub fn note_user_activity_if_lit() -> bool {
    let now = now_ms();
    let ttl = TTL_MS.load(Ordering::Relaxed);
    let lit = now < AGENT_LAST_MS.load(Ordering::Relaxed) + ttl
        || now < USER_LAST_MS.load(Ordering::Relaxed) + ttl;
    if lit {
        USER_LAST_MS.store(now, Ordering::Relaxed);
    }
    lit
}

/// 用户点了「继续」（recovery）：立刻把接管放掉 ⇒ 下个 tick 就回蓝。
pub fn clear_user_activity() {
    USER_LAST_MS.store(0, Ordering::Relaxed);
}

/// 用户点了 ×（取消控制）：两个都清 ⇒ 条立刻消失。
pub fn clear_all() {
    AGENT_LAST_MS.store(0, Ordering::Relaxed);
    USER_LAST_MS.store(0, Ordering::Relaxed);
}

/// 指示条要画的东西（`desktop_activity_status` 的返回，前端轮询）。
///
/// `agentRemainingMs` / `userRemainingMs` 是**还剩多少毫秒**（0 = 已过期）。
/// 前端拿 `ttlSecs` 当分母算进度 `--p`，然后在本地按 rAF 自己递减
/// （轮询 500ms 一次也够：进度靠本地时钟补）。
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActivitySnapshot {
    /// 谁在操控（最近一次调 desktop 的 agent id）。`None` = 还没有人调过。
    pub agent_id: Option<String>,
    /// 当前阈值（秒）—— 前端进度条的分母。
    pub ttl_secs: u64,
    /// 蓝条还剩多久（毫秒）。
    pub agent_remaining_ms: u64,
    /// 绿条还剩多久（毫秒）。> 0 ⇒ 用户接管中。
    pub user_remaining_ms: u64,
}

/// 读一眼现在的状态（不改任何时间戳）。
pub fn snapshot() -> ActivitySnapshot {
    let now = now_ms();
    let ttl = TTL_MS.load(Ordering::Relaxed);
    ActivitySnapshot {
        agent_id: AGENT_ID.lock().ok().and_then(|g| g.clone()),
        ttl_secs: ttl / 1000,
        agent_remaining_ms: (AGENT_LAST_MS.load(Ordering::Relaxed) + ttl).saturating_sub(now),
        user_remaining_ms: (USER_LAST_MS.load(Ordering::Relaxed) + ttl).saturating_sub(now),
    }
}

/// 测试用：把四个全局量复原（这个模块是进程内单例，测完不还原会串下一个测试）。
#[doc(hidden)]
pub fn reset_for_test() {
    TTL_MS.store(DEFAULT_TTL_SECS * 1000, Ordering::Relaxed);
    AGENT_LAST_MS.store(0, Ordering::Relaxed);
    USER_LAST_MS.store(0, Ordering::Relaxed);
    if let Ok(mut g) = AGENT_ID.lock() {
        *g = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⚠️ 全局单例 ⇒ 本模块的测试都走这一个 fn（免得并行跑互相改时间戳）。
    #[test]
    fn 时间戳模型() {
        reset_for_test();

        // 什么都没发生 ⇒ 两个都是 0
        let s = snapshot();
        assert_eq!(s.agent_remaining_ms, 0);
        assert_eq!(s.user_remaining_ms, 0);
        assert_eq!(s.ttl_secs, DEFAULT_TTL_SECS);
        assert!(s.agent_id.is_none());
        assert!(!is_user_controlling());

        // 岛没亮时，鼠标动了不算事（滑钩子的 `if_lit` 判据）
        assert!(!note_user_activity_if_lit(), "岛没亮不该续 userDeadline");
        assert_eq!(snapshot().user_remaining_ms, 0);

        // agent 调一次 ⇒ agentDeadline 起飞，而且此刻不是绿 ⇒ note 返回 false（不拒）
        assert!(!note_agent_call("yan"), "没人在接管时不该拒");
        let s = snapshot();
        assert!(s.agent_remaining_ms > 0 && s.agent_remaining_ms <= DEFAULT_TTL_SECS * 1000);
        assert_eq!(s.agent_id.as_deref(), Some("yan"));

        // 蓝亮着 ⇒ 鼠标动了算事
        assert!(note_user_activity_if_lit(), "蓝亮着 ⇒ 该续 userDeadline");
        assert!(is_user_controlling());
        assert!(snapshot().user_remaining_ms > 0);

        // 用户动一下 ⇒ 接管中；此后再调 agent ⇒ note 返回 true（拒）
        note_user_activity();
        assert!(is_user_controlling());
        assert!(snapshot().user_remaining_ms > 0);
        assert!(note_agent_call("yan"), "用户接管中，desktop 调用该被拒");

        // 点「继续」⇒ 立刻回蓝
        clear_user_activity();
        assert!(!is_user_controlling());
        assert_eq!(snapshot().user_remaining_ms, 0);
        assert!(
            snapshot().agent_remaining_ms > 0,
            "agentDeadline 还在 ⇒ 回蓝"
        );

        // × ⇒ 两个都清
        clear_all();
        let s = snapshot();
        assert_eq!(s.agent_remaining_ms, 0);
        assert_eq!(s.user_remaining_ms, 0);

        // 阈值：合法档位照收，垃圾值归默认（0 不能让它永远不亮）
        set_ttl_secs(5);
        assert_eq!(ttl_secs(), 5);
        set_ttl_secs(0);
        assert_eq!(ttl_secs(), DEFAULT_TTL_SECS);
        set_ttl_secs(999);
        assert_eq!(ttl_secs(), DEFAULT_TTL_SECS);

        reset_for_test();
    }
}
