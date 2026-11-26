/**
 * **在场感知的纯格式化层**（issue #155）—— 只管「怎么显示」，不判断状态。
 *
 * ⚠️ 判据在 Rust（`evaluate_presence`）。这里连「多少算久」都不碰：
 * 传进来的 `seconds` 已经是**算好的事实**（Rust 给的 `idleSecs`）。
 *
 * ## ⚠️ 为什么单独一个文件
 *
 * 能写成纯函数的一律别放进组件 —— 放组件就只能点着看，写不出单测
 * （`frontend-dev` 的判据）。这里三条格式化都有边界值（59/60、1799/1800），
 * 靠肉眼点不出来。
 */

/**
 * 阈值档位（秒）—— 设置页那六颗按钮。
 *
 * ## ⚠️ 为什么是**离散档位**而不是滑块
 *
 * 1. 阈值这种「口味参数」没有精度需求：587 秒和 600 秒对用户毫无差别。
 * 2. 离散档位**自带合法性**（不可能拖出 3 秒或 99999 秒），
 *    钳制那条逻辑（`clamp_threshold_secs`）就只在后端兜底，正常路径走不到。
 * 3. ⭐ **能一眼看出来可选范围** —— 滑块要让用户自己探索边界，这里是四选一。
 *
 * ⚠️ 第一档 **10 秒**不是为了产品，是为了**验收**（煊 2026-11-26：
 * 「不然我前端没法验收」）—— 默认 600 秒的话，要看到「离开」得干等十分钟。
 */
export const THRESHOLD_PRESETS: readonly number[] = [10, 30, 60, 300, 600, 1800];

/** 当前值落在哪一档（对不上任何档 ⇒ `-1`，见 `thresholdIndex`）。 */
export function thresholdIndex(secs: number): number {
  return THRESHOLD_PRESETS.indexOf(secs);
}

/**
 * 把秒数说成人话（给设置页、自检行、badge tooltip 共用）。
 *
 * | 输入 | 输出（中文侧由 i18n 包装，这里只给**数值 + 单位**） |
 * |---|---|
 * | 10 | `10s` |
 * | 90 | `90s` |
 * | 600 | `10m` |
 * | 1800 | `30m` |
 *
 * ⚠️ **60 秒以上一律用分钟**（不显示 `90s`）—— 90 秒那种数在界面上读起来要换算，
 * 而且没有档位会产出它（档位是 60 / 300 / 600 / 1800）。
 * 但兜底仍要处理，因为 `idleSecs` 是任意值。
 *
 * ⚠️ 这里**只输出 ASCII 摘要**（`10m` / `90s`），给 i18n 用：
 * 中文要「10 分钟」、英文要「10 min」—— 单位词属于语言层，不属于这里。
 */
export function formatDuration(secs: number): { value: number; unit: "s" | "m" } {
  // ⚠️ 负数不该出现（Rust 侧 `saturating_duration_since` 兜住了），
  //    但传上来就钳到 0 —— 显示「-3 秒前」比显示「刚刚」更糟。
  const s = Math.max(0, Math.floor(secs));
  if (s < 60) return { value: s, unit: "s" };
  return { value: Math.floor(s / 60), unit: "m" };
}
