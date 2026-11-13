/**
 * ⭐ **等级曲线**（issue #443）—— 纯函数，可单测。
 *
 * ## 为什么曲线住在这里，不散在组件里
 *
 * 三个地方要用同一个数：`AgentName` 显示 Lv、详情页画经验条、将来可能的成就系统。
 * 如果每处各算一遍，迟早出现「名字后面 Lv.3、详情页 Lv.4」——
 * 那种不一致比没有等级更糟（用户不知道信哪个）。
 *
 * ## 曲线形状：`门槛(n) = COEFFICIENT × n²`
 *
 * 等价于「递增阈值」（1 级差 30、2 级差 50、3 级差 70…）但**不用维护阈值表**——
 * 改一个常数就换手感。
 *
 * | Lv | 门槛 | 比上一级多 |
 * |---|---|---|
 * | 1 | 10 | — |
 * | 2 | 40 | +30 |
 * | 3 | 90 | +50 |
 * | 4 | 160 | +70 |
 * | 5 | 250 | +90 |
 * | 10 | 1000 | +190 |
 *
 * ## 为什么系数是 10
 *
 * 实测现有的 4 个 agent 在 **100~300 条**量级（t3 = 136）。系数取 10 时，
 * 它们在 **Lv.2 ~ Lv.4** 之间 —— 有区分度、又都还在成长曲线上半段，
 * 不会「一出生就 Lv.20」也不会「永远 Lv.1」。
 *
 * ⚠️ 换系数会改所有人的等级，属于**手感决定**，不是随便调的实现细节。
 *    5 = 成长快（136 条 → Lv.5）；20 = 很慢（136 条 → Lv.2）。
 */

/** 门槛 = COEFFICIENT × n²。第 1 级需要 10 条，第 3 级需要 90 条，第 10 级需要 1000 条。 */
export const LEVEL_COEFFICIENT = 10;

/** 第 `n` 级需要多少条记忆（`n` 从 1 开始）。 */
export function thresholdForLevel(level: number): number {
  if (level < 1) return 0;
  return LEVEL_COEFFICIENT * level * level;
}

export interface LevelInfo {
  /** 当前等级（0 = 还没到 Lv.1） */
  level: number;
  /** 当前等级的门槛（已达标的那条线） */
  currentFloor: number;
  /** 下一级的门槛 */
  nextFloor: number;
  /** 0~1 的进度 */
  progress: number;
  /** 还差多少条升级 */
  remaining: number;
}

/**
 * 条数 → 等级信息。
 *
 * ## ⚠️ 「不知道」不能让这个函数编
 *
 * `count === undefined`（agent 还没 create / 读失败）**不该**进这里 ——
 * 调用方要自己区分「不知道」（不显示等级）和「确实是 0 条」（显示 Lv.0，这是诚实的）。
 * 所以参数是 `number` 不是 `number | undefined`，让类型替我们守这条。
 */
export function levelFromCount(count: number): LevelInfo {
  const safe = Math.max(0, Math.floor(count));

  // 连 Lv.1 都没到
  if (safe < thresholdForLevel(1)) {
    const next = thresholdForLevel(1);
    return {
      level: 0,
      currentFloor: 0,
      nextFloor: next,
      progress: next > 0 ? safe / next : 0,
      remaining: next - safe,
    };
  }

  // 找最大的 n 使 threshold(n) <= count。
  // ⚠️ 先用闭式解再校正边界（浮点误差），避免线性循环 —— count 很大时也是 O(1)
  let level = Math.floor(Math.sqrt(safe / LEVEL_COEFFICIENT));
  if (level < 1) level = 1;
  while (thresholdForLevel(level + 1) <= safe) level++;
  while (level > 1 && thresholdForLevel(level) > safe) level--;

  const currentFloor = thresholdForLevel(level);
  const nextFloor = thresholdForLevel(level + 1);
  const span = nextFloor - currentFloor;
  return {
    level,
    currentFloor,
    nextFloor,
    progress: span > 0 ? (safe - currentFloor) / span : 0,
    remaining: nextFloor - safe,
  };
}
