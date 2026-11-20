/**
 * ⭐ **中断按钮的安全闸**（issue #739）—— 纯函数层，可测。
 *
 * ```
 * 点一下        → arm（环转一圈，1s 的确认窗口）
 * 1s 内再点一下  → fire（真的中断）
 * 超时再点       → 重新 arm（**不是** fire）
 * ```
 *
 * ## ⚠️⚠️ 判据必须是**时间戳**，不能用 `setTimeout`
 *
 * 直觉写法是「点一下开个 1s 的 timer，timer 里把 armed 清掉」。
 * 那在**后台窗口上是错的**：浏览器的 timer 节流会把 1s 拖成几秒甚至暂停，
 * 于是「3 秒后的第二次点击」会被当成确认 —— 正是这道闸要防的那种误中断。
 *
 * ⇒ 唯一判据是 `now - armedAt <= ABORT_GATE_MS`。
 * 视觉层（环）可以靠 CSS 动画自己走完，那是**表现**，不参与判定。
 *
 * ## 为什么 `enabled` 是参数而不是内部状态
 *
 * 「现在有没有东西可停」这件事属于 chat store（`streaming`），不属于闸。
 * 闸只回答「这一次点击该 arm 还是该 fire」；能不能停由调用方告诉我。
 * 这样这个文件不需要知道任何 store，纯函数，测起来不要 DOM 也不用 mock。
 */

/**
 * 确认窗口（毫秒）—— **固定常量，不进设置**（2026-11-20 拍板）。
 *
 * ⚠️ 这个数有两个消费者，必须只有一处来源：
 *
 * | 谁 | 怎么用 |
 * |---|---|
 * | 本文件（判定） | `now - armedAt <= ABORT_GATE_MS` |
 * | `ChatPane.svelte`（环的动画时长） | `style="--gate-ms: {ABORT_GATE_MS}ms"` |
 *
 * **CSS 里不许出现时长字面量**。写死 `animation: … 1s` 的话，改常量会忘 CSS：
 * 环转完了闸还开着（用户看到环没了，再点一下却还在 arm），
 * 或者环没转完就能中断。这是「同一个数存在两个地方」的老毛病。
 *
 * 验收判据：把这个常量改成 3000、**只改这一个文件**，环必须跟着变 3s。
 */
export const ABORT_GATE_MS = 1000;

/** 闸的状态。只有这一个字段 —— 多一个都可能是没想清楚。 */
export type GateState = {
  /** 上一次 arm 的时刻（`performance.now()` 基准）；`null` = 不在确认窗口里 */
  readonly armedAt: number | null;
};

/** 初始态：没 arm 过 */
export const IDLE_GATE: GateState = { armedAt: null };

/**
 * 一次「用户想中断」的结果。
 *
 * | 值 | 含义 | 调用方该做什么 |
 * |---|---|---|
 * | `armed` | 第一下，环开始转 | 什么都不做（**别**中断） |
 * | `fired` | 第二下，确认了 | 真去中断 |
 * | `ignored` | 没东西可停 | 什么都不做 |
 */
export type GateOutcome = "armed" | "fired" | "ignored";

/**
 * 闸的核心：吃一次「用户按了中断」，吐出该做什么 + 新状态。
 *
 * ⚠️ **纯函数**：不读时钟、不碰 DOM、不改入参。`now` 由调用方给 ——
 * 这样测试不需要 fake timer，也留了「将来要可配就换常量来源」的后门。
 *
 * @param state 上一次的闸状态
 * @param now   这次动作的时刻（毫秒，同 `performance.now()` 基准）
 * @param enabled 现在有没有东西可停（`streaming`）。`false` ⇒ 直接 `ignored`
 */
export function gateTrigger(
  state: GateState,
  now: number,
  enabled: boolean,
): { state: GateState; outcome: GateOutcome } {
  /*
   * ⚠️ 没东西可停时**同时清掉 armed**。
   *
   * 不清的话会出现这种残留：arm 之后流自己结束了（`streaming` → false），
   * 下一轮开始后用户点一下 —— 落在上一轮那个 armedAt 的 1s 窗口里 ⇒ **直接 fire**，
   * 第一下就把新一轮打断了。而用户以为自己在按「第一下」。
   *
   * 这正是「armed 的四个复位时机」里最容易漏的一个。
   */
  if (!enabled) return { state: IDLE_GATE, outcome: "ignored" };

  // 第一下：开窗
  if (state.armedAt === null) {
    return { state: { armedAt: now }, outcome: "armed" };
  }

  /*
   * 窗口内 ⇒ 确认。
   *
   * ⚠️ 边界用 `<=`：正好 1000ms 算在窗口内（用户说的是「1s 内」）。
   *
   * ⚠️ `now < armedAt`（时钟回退 / 测试传反）会得到负数 ⇒ 也判 fire。
   *    这是**安全侧**：用户明确按了第二下，意图是确认；因为时钟怪就不确认
   *    会让人以为「按了没反应」。而误 fire 的代价只是中断了一个正在跑的流
   *    （可重发），比「闸失灵」轻。
   */
  if (now - state.armedAt <= ABORT_GATE_MS) {
    return { state: IDLE_GATE, outcome: "fired" };
  }

  // 超时：这不是「确认」，是**新的一次第一下** —— 重新开窗，别 fire
  return { state: { armedAt: now }, outcome: "armed" };
}
