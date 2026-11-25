//! id 生成 + 时间戳 —— 两个纯函数，**零依赖**。
//!
//! ## ⚠️ 为什么不直接 `use legion_core::todo::new_id`
//!
//! `legion-core` 里已经有同构的实现（`domain/todo.rs` 的 `new_id` / `now`），
//! 按理说该复用。**但那个模块叫 `todo`。**
//!
//! 传呼中心一旦从 `legion_core::todo` 引东西，依赖方向就变成
//! **「邮局依赖 todo 模块」** —— 而我们刚刚才定死相反的那条：
//! todo 在邮局外面，它只是调 `send_msg` 的一个调用方。
//!
//! 借两个纯函数看似无害，但依赖是一条会长出来的边：今天借 `now()`，
//! 明天就可能「顺手」借 `TodoItem`。**第一条边就该划在最便宜的地方。**
//!
//! 代价是抄了 15 行纯函数 —— 这里面没有业务规则，只有「时间戳 + 随机」，
//! 漂了也不会静默（两边各有自己的测试钉住前缀和唯一性）。
//!
//! > 将来若要消除重复，正确做法是把它提到 `legion-core::util` 这类中性模块，
//! > 让 todo 和 mail 都引它。那是独立一次重构，不塞进本 PR。
//!
//! ## 为什么不引 `ulid` / `uuid`
//!
//! 核过：`ulid` 在 legion **全仓零命中**，加它纯属新增依赖；
//! `uuid 1.28.0` 虽然在 `Cargo.lock` 里（传递依赖），但没有任何 workspace crate
//! 直接用它。而仓库已有的做法是手搓（另一个模块的注释原话：
//! 「用时间戳 + 随机，而不是引 uuid 依赖 —— 够用且零依赖」）。
//!
//! ⚠️ **这边不追求「id 可按时间排」**：串的先后看 `mail_thread.last_at`、
//! 信的先后看 `mail_message.created_at`。**显式的时间列比隐式的 id 前缀可靠** ——
//! 时钟回拨、跨机合并都不会让排序悄悄错。id 只负责唯一。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 同一进程内的计数器 —— 兜住「同一纳秒生成两个」这种真实存在的碰撞
/// （循环里批量造 id 时很容易撞）。
static SEQ: AtomicU64 = AtomicU64::new(0);

/// 生成一个 id。`prefix` 用来一眼看出这是什么（`th_` / `m_` / `at_`）。
///
/// ⚠️ **不用自增整数**：导出、同步、多台机器合并时会撞。
/// 这里用「时间戳 + 进程内序号 + 一点随机」，够用且零依赖。
pub fn new_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // 简单的 xorshift 拿点随机性（不引 rand：这里不需要密码学强度）
    let mut x = nanos as u64 ^ ((std::process::id() as u64) << 32);
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}{nanos:x}{seq:04x}{:04x}", (x & 0xffff) as u16)
}

/// 现在 —— **UTC 的 RFC3339**（`...Z`），秒级精度。
///
/// ⚠️ 存储统一 UTC，显示时才转本地。混着存会在跨时区/夏令时炸。
/// 秒级够用：UI 上展示到分钟，而泵的冷却判据用的是 `last_busy_at` + 秒级差。
pub fn now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    fmt_rfc3339(secs as i64)
}

/// 秒级时间戳 → RFC3339（UTC）。纯函数，可单测。
///
/// 手算公历（不引 chrono：这里只需要一个方向的转换）。
fn fmt_rfc3339(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (h, mi, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);

    // 1970-01-01 起的天数 → 年月日（Howard Hinnant 的算法）
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };

    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_in_a_tight_loop() {
        // ⚠️ 这条是**循环**，不是两次比较 —— 两次比较挡不住同纳秒碰撞
        let ids: std::collections::HashSet<String> = (0..2000).map(|_| new_id("m_")).collect();
        assert_eq!(ids.len(), 2000, "循环里生成了重复 id");
    }

    #[test]
    fn id_carries_its_prefix() {
        assert!(new_id("th_").starts_with("th_"));
        assert!(new_id("m_").starts_with("m_"));
        assert!(new_id("at_").starts_with("at_"));
    }

    /// ⚠️ 负向：空前缀也允许，但**必须**在测试里显式写下来 ——
    /// 哪天真要禁掉，改这里会让人先想一遍为什么当初允许。
    #[test]
    fn empty_prefix_is_allowed_but_documented() {
        assert!(!new_id("").is_empty());
    }

    #[test]
    fn now_is_utc_rfc3339() {
        let s = now();
        assert!(s.ends_with('Z'), "时间戳不是 UTC：{s}");
        assert_eq!(s.len(), 20, "RFC3339 长度不对：{s}");
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[10..11], "T");
    }

    #[test]
    fn rfc3339_epoch() {
        assert_eq!(fmt_rfc3339(0), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn rfc3339_known_time() {
        // 2026-10-18T22:49:00Z
        assert_eq!(fmt_rfc3339(1_792_363_740), "2026-10-18T22:49:00Z");
    }

    #[test]
    fn rfc3339_handles_leap_day() {
        // 2024-02-29T00:00:00Z —— 闰日是最容易算错的一天
        assert_eq!(fmt_rfc3339(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    /// ⚠️ 排序判据：同一秒内生成的字符串**不保证**按生成顺序排。
    /// 这条不是在抱怨，是把「别拿 id 排序」这个约定钉住。
    #[test]
    fn do_not_sort_by_id() {
        let a = new_id("m_");
        let b = new_id("m_");
        // 只能断言「不等」，不能断言 a < b —— 这正是重点
        assert_ne!(a, b);
    }
}
