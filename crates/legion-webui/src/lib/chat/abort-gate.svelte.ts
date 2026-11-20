/**
 * ⭐ **中断闸的模块级单例**（issue #739）—— 响应式层，薄。
 *
 * ```
 * abort-gate.ts        纯函数（判定）      ← 有单测
 * abort-gate.svelte.ts（本文件）  持状态 + 暴露给组件
 * ```
 *
 * ## ⚠️⚠️ 为什么必须是**模块级**单例，而不是每个入口各持一份
 *
 * 闸有两个入口：
 *
 * | 入口 | 在哪 |
 * |---|---|
 * | 鼠标 | `ChatPane.svelte` 的停止按钮 `onclick` |
 * | 键盘 | `chat.abort` 命令（`main.ts` 里 `registerHandler`） |
 *
 * 各自持一份 state 的话：鼠标 arm 一下 + 键盘按一下 ⇒ **两边都以为自己是第一下**
 * ⇒ 永不 fire。用户按了两下没反应，会以为整个功能坏了 —— 比没有闸更糟。
 *
 * ⇒ 状态只有这一份，两个入口都调 `triggerAbortGate()`。
 *
 * ## 判据仍然在纯函数里
 *
 * 本文件**不许出现任何判断逻辑** —— 所有 if 都在 `abort-gate.ts`，那样才测得出来。
 * 这里只做三件事：持 `$state`、调用纯函数、把结果写回去。
 */

import { gateTrigger, IDLE_GATE, ABORT_GATE_MS, type GateOutcome, type GateState } from "./abort-gate";

/** 闸当前状态（响应式 —— 环要从这里读「该不该显示」） */
let state = $state<GateState>(IDLE_GATE);

/**
 * 每次 **arm** 递增。给模板的 `{#key}` 用，让环的 CSS 动画**重新播放**。
 *
 * ⚠️ 为什么需要它：`armedAt` 从 `null` → 数字会重建元素，但「arm → 超时 →
 * 再 arm」时 `armedAt` 一直是数字（只是变了值），Svelte 不会重建 DOM，
 * 已经跑完的 CSS 动画不会自己重播 ⇒ 第二下的环**不转**，用户以为第一下没生效。
 */
let armSeq = $state(0);

/** 现在有没有东西可停 —— 由 `ChatPane` 按 `streaming` 写进来 */
let enabled = $state(false);

/**
 * ⚠️ **判定不许读 `performance.now()` 之外的东西**，且要允许外部替换。
 *
 * 这里不改默认行为，只是把它收成一个具名函数，方便测试传固定时刻。
 */
function clock(): number {
  return performance.now();
}

/**
 * 用户按了一下「中断」（鼠标或键盘）。
 *
 * @param now 可选，默认 `performance.now()`。**测试传固定值**用。
 * @returns `armed` 别中断 / `fired` 真中断 / `ignored` 没东西可停
 */
export function triggerAbortGate(now: number = clock()): GateOutcome {
  const next = gateTrigger(state, now, enabled);
  state = next.state;
  if (next.outcome === "armed") armSeq++;
  return next.outcome;
}

/**
 * 设置「现在有没有东西可停」。
 *
 * 传 `false` 会**顺手清掉 armed**（纯函数里也这么做了 —— 见 `gateTrigger` 的注释）。
 * 所以它同时是「复位」接口，覆盖 #739 列的四个复位时机里的三个：
 *
 * | 时机 | 谁触发 |
 * |---|---|
 * | streaming 结束 | `ChatPane` 的 `$effect`（streaming → false） |
 * | 切 agent | 同上（新 agent 没在跑 ⇒ streaming 是 false） |
 * | 组件销毁 | 同一个 `$effect` 的 cleanup |
 * | fire 之后 | 纯函数返回 `IDLE_GATE`，自己清 |
 */
export function setAbortGateEnabled(value: boolean): void {
  enabled = value;
  if (!value) state = IDLE_GATE;
}

/** 环该不该显示（`ChatPane` 模板里读） */
export function abortGateArmed(): boolean {
  return state.armedAt !== null;
}

/**
 * 动画重播的键（`ChatPane` 模板里 `{#key}` 用）。
 *
 * ⚠️ 返回**数字**而不是布尔：布尔从 false→true 只会重建一次，
 * 连续两次 arm（中间没 fire）时看不出变化。
 */
export function abortGateArmSeq(): number {
  return armSeq;
}

/**
 * 给环的动画时长用的字符串（`1s`）。
 *
 * ⚠️ **CSS 不许自己写时长** —— 模板里 `style="--gate-ms: {gateMs()}"`，
 * 值只有 `ABORT_GATE_MS` 一个来源。改常量，环跟着变。
 */
export function gateMs(): string {
  return `${ABORT_GATE_MS}ms`;
}
