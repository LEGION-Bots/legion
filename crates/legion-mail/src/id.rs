//! id 生成 + 时间戳。
//!
//! ## 为什么用 `uuid`（v4），不手搓
//!
//! 2026-11-25 煊拍板：**可以引新依赖，手搓在多 agent 高频通信下太危险。**
//!
//! 我原来手搓了一个「时间戳 + 进程内原子序号 + xorshift」，当时的理由是
//! 「够用且零依赖」。那个判断错在**把判据锚在「够不够用」，而该锚在「撞了会怎样」**：
//!
//! - 手搓版本的随机量只有 **16 bit**（xorshift 结果取低 16 位）。
//!   同一纳秒撞靠原子序号兜住，**但序号是进程内的**。两个 legion 进程
//!   （本机 + 另一台机器，或者用户双开）在同一纳秒生成 id，
//!   序号都从 0 开始 ⇒ **碰撞是可以发生的，不是理论上不会。**
//! - 撞了的症状是**静默的**：`mail_message.id` 是主键，第二封会插入失败，
//!   而调用方看到的是一个 sqlite 错误 —— 或者更糟，如果哪天主键约束被放松，
//!   两封信变成一封。
//!
//! `Uuid::new_v4()` 是 **122 bit 密码学随机**。按每秒生成 10 亿个算，
//! 大约 100 年后累计碰撞概率才到 10⁻¹⁸ 量级。唯一性这件事不该自己造。
//!
//! ## ⚠️ v4 而不是 v7 —— 这是个有意的选择
//!
//! `uuid` 支持 v7（时间前缀 + 随机）。**这里不用**，因为 v7 会重新引入一个
//! 已经有正确答案的诱惑：**拿 id 排序**。
//!
//! v7 看起来能按时间排，但它的时间戳是**调用方的系统时钟**：
//! 时钟回拨、NTP 校正、跨机合并，都会让新 id 悄悄小于旧 id。
//! 症状是「消息顺序偶尔乱一下」，不报错、不复现、极难查。
//!
//! 我们的排序有显式列：串看 `mail_thread.last_at`、信看 `mail_message.created_at`。
//! **v4 在结构上就没法排序**，所以没人会误用 —— 用格式固化纪律，比写在文档里可靠。
//!
//! > 真要换成 v7：`Cargo.toml` 加 `features = ["v7"]`，这里改 `Uuid::now_v7()`。
//! > 但那时得先回答「`created_at` 还有什么用」，别让两套时间来源并存。
//!
//! ## ⚠️ 这条纪律不回溯到 todo
//!
//! `legion-core/src/domain/todo.rs` 的 `new_id` 是同一个问题（时间戳 + 16 bit 随机）。
//! 但 todo 是平台最早的试验样板，煊 11-25 明确：**等传呼中心稳定后那边重新评估**。
//! 本 crate 不碰它 —— 顺手改一个成熟模块的主键生成方式，风险和收益完全不成比例。

use std::time::{SystemTime, UNIX_EPOCH};

use uuid::Uuid;

/// 生成一个 id。`prefix` 用来一眼看出这是什么（`th_` / `m_` / `at_`）。
///
/// 形态：`<prefix><32 位小写十六进制>`，例如 `m_3f2a1b8c9d4e4f5a8b6c7d8e9f0a1b2c`。
///
/// ⚠️ **不要拿它排序**（v4 是纯随机，本来也排不了）。排序看显式的时间列。
pub fn new_id(prefix: &str) -> String {
    // `simple()` = 去掉连字符的小写十六进制，32 字符定长。
    // 前缀已经在前面，连字符纯属噪音，而且会让人手写 SQL 时容易抄错。
    format!("{prefix}{}", Uuid::new_v4().simple())
}

/// 现在 —— **UTC 的 RFC3339**（`...Z`），秒级精度。
///
/// ⚠️ 存储统一 UTC，显示时才转本地。混着存会在跨时区/夏令时炸。
/// 秒级够用：UI 上展示到分钟，而泵的冷却判据用的是 `last_busy_at` + 秒级差。
pub fn now() -> String {
    fmt_rfc3339(epoch_now())
}

/// 现在 —— epoch 秒。
///
/// 泵的冷却算的是「差几秒」，用整数秒比反复解字符串可靠；
/// 发给库里的那一串一律用 [`rfc3339`] 重算。
pub fn epoch_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 现在往后 `secs` 秒 —— UTC 的 RFC3339。
///
/// 给退避用（`next_try_at = after(60)`）。负数会被 `fmt_rfc3339` 正常算到过去，
/// 但调用方（[`crate::deliver::mark_failed`]）已经先夹到 0 了。
pub fn after(secs: i64) -> String {
    fmt_rfc3339(epoch_now() + secs)
}

/// 秒级时间戳 → RFC3339（UTC）。给需要固定时刻的调用方（泵 / 测试）用。
pub fn rfc3339(secs: i64) -> String {
    fmt_rfc3339(secs)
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
        // ⚠️ 循环而不是比较两次 —— 两次比较挡不住同毫秒批量生成
        let ids: std::collections::HashSet<String> = (0..10_000).map(|_| new_id("m_")).collect();
        assert_eq!(ids.len(), 10_000, "批量生成了重复 id");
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

    /// 定长：`前缀 + 32 位十六进制`。
    ///
    /// 钉住 `simple()` 这条 —— 换成 `Uuid::to_string()`（带 4 个连字符，36 字符）
    /// 会让所有已落库的 id 和新 id 格式不一致，而且不报错。
    #[test]
    fn id_length_is_stable() {
        let id = new_id("m_");
        assert_eq!(id.len(), 2 + 32, "id 长度变了：{id}");
        assert!(
            id[2..].chars().all(|c| c.is_ascii_hexdigit()),
            "id 里有非十六进制字符（是不是换成带连字符的写法了？）：{id}"
        );
        assert!(!id.contains('-'), "id 带了连字符 —— 应该用 simple()：{id}");
    }

    /// ⚠️ 版本位必须是 4。
    ///
    /// 这条是**防改变主意**的闸门：哪天有人把 `new_v4()` 换成 `now_v7()`，
    /// 这里先红，逼他先回答「那 `created_at` 还有什么用、两套时间来源怎么共存」。
    /// 不是反对 v7，是反对**静默**换成 v7。
    #[test]
    fn version_nibble_is_4() {
        // 去前缀后，第 13 个 hex 字符（0-based 12）是版本号
        let id = new_id("m_");
        let hex = &id[2..];
        assert_eq!(&hex[12..13], "4", "版本位不是 4 —— id 生成方式被改过？{id}");
        // variant 位（第 17 个 hex 字符）必须是 8/9/a/b（RFC 4122 变体）
        assert!(
            matches!(&hex[16..17], "8" | "9" | "a" | "b"),
            "variant 位不对，不是标准 UUID：{id}"
        );
    }

    /// ⚠️ **这里故意没有“证明 v4 是随机的”测试。**
    ///
    /// 我第一版写了「连续生成 10 个，至少有一个小于基准」—— 那是个**概率断言**，
    /// 单次失败率约 2⁻¹¹。听起来很小，但 CI 上千次就会挂一次，
    /// 而且挂的时候长得像“代码坏了”，实际什么也没坏。
    ///
    /// 「不要拿 id 排序」这条纪律由两处承担：
    /// 1. [`new_id`] 的文档（说清楚了 v4 排不了）
    /// 2. [`version_nibble_is_4`]（确定性断言：版本位不是 4 ⇒ 换成 v7 了 ⇒ 先红）
    ///
    /// 用随机断言去“证明随机性”，得到的是 flaky test，不是信心。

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
}
