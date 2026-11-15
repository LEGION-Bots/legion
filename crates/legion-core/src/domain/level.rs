//! ⭐ **等级曲线**（issue #443 开、#528 搬到 core）—— 纯函数，可单测。
//!
//! ## 为什么曲线住在 core，不散在组件里
//!
//! 三个地方要用同一个数：设置页画经验条、`AgentName` 显示 Lv、**感知块告诉
//! agent 自己几级**（#528）。如果每处各算一遍，迟早出现「名字后面 Lv.3、
//! 详情页 Lv.4」—— 那种不一致比没有等级更糟（用户不知道信哪个）。
//!
//! 2026-11-15 之前这份曲线住在前端 `legion-webui/src/lib/agent/level.ts`，
//! 而后端要注入「自己的等级」时说不了 TS —— 于是「同一件事在两个语言里
//! 各算一遍」的漂移风险变成了真的。**搬到 core = 唯一真源**：
//! 前端也不再自己算，直接吃 IPC 给的 [`GrowthInfo`]（`agent_growth`）。
//!
//! ## 曲线形状：`门槛(n) = COEFFICIENT × n²`
//!
//! 等价于「递增阈值」（1 级差 30、2 级差 50、3 级差 70…）但**不用维护阈值表** ——
//! 改一个常数就换手感。
//!
//! | Lv | 门槛 | 比上一级多 |
//! |---|---|---|
//! | 1 | 10 | — |
//! | 2 | 40 | +30 |
//! | 3 | 90 | +50 |
//! | 4 | 160 | +70 |
//! | 5 | 250 | +90 |
//! | 10 | 1000 | +190 |
//!
//! ## ⚠️⚠️ 为什么系数是 10（**产品参数，不是实现细节**）
//!
//! 实测 2026-11-14 那 4 个 agent 都在 **100~300 条**量级（t3 = 136）。
//! 系数取 10 时，它们在 **Lv.2 ~ Lv.4** 之间 —— 有区分度、又都还在成长曲线
//! 上半段，不会「一出生就 Lv.20」也不会「永远 Lv.1」。
//!
//! ⚠️ **换系数会改所有人的等级**，属于**手感决定**（煊拍过）。
//!    5 = 成长快（136 条 → Lv.5）；20 = 很慢（136 条 → Lv.2）。
//!
//! 这段来历是从前端的 `level.ts` 原样搬来的 —— **别删**。
//! 丢了以后下一个人看到这个魔法数只敢绕开走。
//!
//! ## ⚠️ 等级是**工龄**，不是**判断力**
//!
//! `Lv` 是记忆条数的函数。条数多只说明**活得久、被记住的多**，
//! 不说明**更对**。所以这份数据只允许给自己看，**绝不进同事通讯录**
//! （见 `sensing.rs` 里 [`AgentLevelSensor`] 的注释）。

use serde::{Deserialize, Serialize};

/// 门槛 = `COEFFICIENT × n²`。第 1 级需要 10 条，第 3 级需要 90 条，第 10 级需要 1000 条。
///
/// ⚠️ **不许随手改** —— 它是产品手感（见模块文档）。
pub const LEVEL_COEFFICIENT: usize = 10;

/// 第 `level` 级需要多少条记忆（`level` 从 1 开始；0 级门槛是 0）。
pub fn threshold_for_level(level: u32) -> usize {
    if level < 1 {
        return 0;
    }
    let n = level as usize;
    LEVEL_COEFFICIENT * n * n
}

/// 一个 agent 的成长状态。
///
/// ⚠️ **必须带 `count`**：裸给一个 `Lv.4` 会被读成一句**评价**，
/// 带上「160 / 250 条」才立刻是**事实**。这两者的心理效果完全不同。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrowthInfo {
    /// 当前攒了多少条记忆（这个值本身是诚实的，永远给）
    pub count: usize,
    /// 当前等级（0 = 还没到 Lv.1）
    pub level: u32,
    /// 当前等级的门槛（已达标的那条线）
    pub current_floor: usize,
    /// 下一级的门槛
    pub next_floor: usize,
    /// 0~1 的进度
    pub progress: f32,
    /// 还差多少条升级
    pub remaining: usize,
}

/// 条数 → 成长信息。
///
/// ## ⚠️ 「不知道」不能让这个函数编
///
/// `count` 一定是 `usize` 而不是 `Option<usize>` —— 由**类型**替我们守这条：
/// 「读不出来」是 `None`，在调用方那一层就短路掉了，根本到不了这里。
/// （「还没记忆」和「读不出来」是两件事：前者是真实状态，后者是错误。）
pub fn growth_from_count(count: usize) -> GrowthInfo {
    // 连 Lv.1 都没到
    if count < threshold_for_level(1) {
        let next = threshold_for_level(1);
        return GrowthInfo {
            count,
            level: 0,
            current_floor: 0,
            next_floor: next,
            progress: if next > 0 {
                count as f32 / next as f32
            } else {
                0.0
            },
            remaining: next.saturating_sub(count),
        };
    }

    // 找最大的 n 使 threshold(n) <= count。
    // ⚠️ 先用闭式解再校正边界（浮点误差），避免线性循环 —— count 很大时也是 O(1)。
    let mut level = ((count as f64 / LEVEL_COEFFICIENT as f64).sqrt().floor()) as u32;
    if level < 1 {
        level = 1;
    }
    while threshold_for_level(level + 1) <= count {
        level += 1;
    }
    while level > 1 && threshold_for_level(level) > count {
        level -= 1;
    }

    let current_floor = threshold_for_level(level);
    let next_floor = threshold_for_level(level + 1);
    let span = next_floor - current_floor;
    GrowthInfo {
        count,
        level,
        current_floor,
        next_floor,
        progress: if span > 0 {
            (count - current_floor) as f32 / span as f32
        } else {
            0.0
        },
        remaining: next_floor.saturating_sub(count),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 从 `level.test.ts` 搬来的判据（前端那份已随本 issue 删除）。
    #[test]
    fn threshold_follows_square_curve() {
        assert_eq!(threshold_for_level(0), 0, "0 级门槛是 0");
        assert_eq!(threshold_for_level(1), 10);
        assert_eq!(threshold_for_level(2), 40);
        assert_eq!(threshold_for_level(3), 90);
        assert_eq!(threshold_for_level(4), 160);
        assert_eq!(threshold_for_level(5), 250);
        assert_eq!(threshold_for_level(10), 1000);
    }

    #[test]
    fn zero_count_is_level_zero() {
        let g = growth_from_count(0);
        assert_eq!(g.level, 0);
        assert_eq!(g.current_floor, 0);
        assert_eq!(g.next_floor, 10);
        assert_eq!(g.remaining, 10);
        assert!(g.progress.abs() < f32::EPSILON);
    }

    /// ⚠️ 边界：差一条 / 正好达标，两个方向都测。
    #[test]
    fn level_boundaries_are_exact() {
        // 9 条 → Lv.0，还差 1
        let g = growth_from_count(9);
        assert_eq!(g.level, 0);
        assert_eq!(g.remaining, 1);

        // 10 条 → 正好 Lv.1（门槛含等号）
        let g = growth_from_count(10);
        assert_eq!(g.level, 1);
        assert_eq!(g.current_floor, 10);
        assert_eq!(g.next_floor, 40);

        // 39 条 → 还是 Lv.1
        assert_eq!(growth_from_count(39).level, 1);
        // 40 条 → Lv.2
        assert_eq!(growth_from_count(40).level, 2);
        // 159 / 160
        assert_eq!(growth_from_count(159).level, 3);
        assert_eq!(growth_from_count(160).level, 4);
    }

    /// ⭐ 现在这 4 个 agent 的实测条数（#528 表格）—— 钉住「曲线对真实数据有区分度」。
    #[test]
    fn real_world_counts_land_on_expected_levels() {
        assert_eq!(growth_from_count(3664).level, 19, "阿呆");
        assert_eq!(growth_from_count(640).level, 8, "t1");
        assert_eq!(growth_from_count(160).level, 4, "t3 现在");
        assert_eq!(growth_from_count(136).level, 3, "t3 旧值（issue 写的那天）");
    }

    #[test]
    fn progress_and_remaining_are_consistent() {
        let g = growth_from_count(100); // Lv.3，地板 90，天花板 160
        assert_eq!(g.level, 3);
        assert_eq!(g.current_floor, 90);
        assert_eq!(g.next_floor, 160);
        assert_eq!(g.remaining, 60);
        assert!((g.progress - 10.0 / 70.0).abs() < 1e-6);
        // 不变量：地板 + 进度跨度 = 条数
        assert_eq!(
            g.current_floor + ((g.next_floor - g.current_floor) as f32 * g.progress) as usize,
            g.count
        );
    }

    /// ⚠️ 大数不溢出、不退化成线性循环。
    #[test]
    fn huge_count_is_fine() {
        let g = growth_from_count(usize::MAX / 2);
        assert!(g.level > 1000);
        assert!(g.next_floor > g.count);
    }

    /// 序列化形状 —— **前端要吃它**，字段名错了前端静默拿到 undefined。
    #[test]
    fn serde_is_camel_case() {
        let g = growth_from_count(160);
        let json = serde_json::to_string(&g).unwrap();
        assert!(json.contains("\"currentFloor\""), "实际：{json}");
        assert!(json.contains("\"nextFloor\""), "实际：{json}");
        assert!(json.contains("\"level\""), "实际：{json}");
        assert!(json.contains("\"count\":160"), "实际：{json}");
    }

    // ── 以下是 level.test.ts 里我第一遍搬漏的判据（2026-11-15 补回）──

    /// ⚠️ 门槛**严格递增** —— 否则会出现「等级升了门槛反而低」。
    #[test]
    fn thresholds_strictly_increase() {
        for level in 1..200u32 {
            assert!(
                threshold_for_level(level) < threshold_for_level(level + 1),
                "Lv.{level} 的门槛不该 >= Lv.{} 的",
                level + 1
            );
        }
    }

    /// ⚠️ 进度永远在 `[0, 1]` —— 不能出现 105% 那种条。
    #[test]
    fn progress_always_within_unit_range() {
        // 扫过所有门槛附近的点（那里最容易因浮点误差跑到 1 以外）
        for level in 0..120u32 {
            let floor = threshold_for_level(level);
            let next = threshold_for_level(level + 1);
            for count in [
                floor.saturating_sub(1),
                floor,
                floor + 1,
                next.saturating_sub(1),
                next,
            ] {
                let g = growth_from_count(count);
                assert!(
                    (0.0..=1.0).contains(&g.progress),
                    "count={count} 的进度跑出 [0,1]：{}",
                    g.progress
                );
            }
        }
    }

    /// ⚠️⚠️ **系数是 10 是产品决定**，不是随便调的实现细节。
    ///
    /// 改它等于改所有人的等级（5 = 成长快，20 = 很慢）。
    /// 这条测试的作用不是「验证算法」，而是**拦住顺手改常数的人**：
    /// 想改就得先把这条改成红的，那一刻会看到这段注释。
    #[test]
    fn coefficient_is_10_is_a_product_decision() {
        assert_eq!(LEVEL_COEFFICIENT, 10);
        // 附带的真实手感校验：136 条 → Lv.3
        assert_eq!(growth_from_count(136).level, 3);
    }

    /// 136 条 = Lv.3 的 66%（前端测试里那条真实数字校验）。
    #[test]
    fn real_progress_for_136() {
        let g = growth_from_count(136);
        assert_eq!(g.level, 3);
        assert!(
            (g.progress - 0.657).abs() < 0.01,
            "136 条应在 Lv.3 的 66% 附近，实际 {}",
            g.progress
        );
    }
}
