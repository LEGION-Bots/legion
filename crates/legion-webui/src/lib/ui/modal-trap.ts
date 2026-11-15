/**
 * 模态浮层的**键盘契约** —— 一个 action，不做 DOM 结构。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么是 action 而不是组件
 * ══════════════════════════════════════════════════════════════
 *
 * 因为两种用法长得不一样：
 *
 * - **工作台**（#321）：DOM 不动，只在「栏」和「浮层」之间改定位。
 *   ⚠️ 不能换容器 —— 里面是 MCP App 的 iframe，重建就丢状态。
 *   所以它需要一个「挂在我这个已有节点上」的东西。
 *
 * - **ToolCall / Turn 抽屉**（#324）：独立的遮罩 + 抽屉结构。
 *
 * ⇒ 组件解决不了第一种。**action 能同时服务两种**，而焦点陷阱/Esc/归还
 *   这三件事对两者是**一字不差**的。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 核心逻辑**不在这里**（2026-11-15 拆出去）
 * ══════════════════════════════════════════════════════════════
 *
 * 那个「一字不差」正是问题：lightbox 是**命令式构造**的 DOM
 * （`document.createElement` 建出来的树，Svelte 不认识），`use:` 无处可用。
 *
 * 抄一份核心逻辑就是双胞胎，判据必然漂移。
 * ⇒ 核心搬到 `lib/ui/focus-trap.ts`（纯 DOM 函数），本文件只剩一层薄包装：
 *   **把 action 的 `enabled` / `update` 生命周期翻译成 `activate` / `deactivate`**。
 *
 * 三条契约（Tab 循环 / 打开落焦点 / 关闭回原焦点）的说明在 `focus-trap.ts` 里，
 * 那才是单一事实源，别在这里复制。
 */

import { createFocusTrap } from "./focus-trap";

export type ModalTrapOptions = {
  /**
   * 是否生效。切成 `false` 时会**自动还焦点**。
   *
   * 为什么不干脆用 `{#if}` 挂载/卸载：工作台是「同一份 DOM 换定位」，
   * 节点始终在，只能靠这个开关控制。
   */
  enabled: boolean;
  /** Esc 被按下（只在 enabled 时触发） */
  onEscape?: () => void;
  /** 打开后先落焦点到哪。缺省 = 第一个可聚焦元素，再退化成节点本身。 */
  initialFocus?: () => HTMLElement | null;
  /**
   * 是否还焦点给打开前的元素。
   * 缺省 `true`；某些场景（比如是被程序自动打开的）可以关掉。
   */
  restoreFocus?: boolean;
};

/**
 * 用法：
 *
 * ```svelte
 * <section use:modalTrap={{ enabled: overlay, onEscape: close }}>
 * ```
 */
export function modalTrap(node: HTMLElement, opts: ModalTrapOptions) {
  const trap = createFocusTrap(node);

  /** `enabled` 时的 opts（`activate` 只在真正激活那一刻读一次） */
  const pass = () => ({
    onEscape: () => opts.onEscape?.(),
    initialFocus: opts.initialFocus,
    restoreFocus: opts.restoreFocus,
  });

  if (opts.enabled) trap.activate(pass());

  return {
    update(next: ModalTrapOptions) {
      opts = next;
      /**
       * ⚠️ 已经激活时**也要再 activate 一次** —— 它不重挂监听，只换 opts。
       * 不传的话，切语言后 Esc 的回调 / 落焦点目标会一直留在第一次那个闭包上。
       */
      if (next.enabled) trap.activate(pass());
      else trap.deactivate();
    },
    /**
     * ⚠️⚠️ **组件被卸载时也要还焦点** —— 这是实测踩出来的一个真 bug。
     *
     * 第一版只在这里 `removeEventListener`，以为「关闭」都会走 `update({enabled:false})`。
     * 但工作台是 `{#if !view.collapsed}` 渲染的：按 Esc 关掉 ⇒ **整块被销毁** ⇒
     * 走的是 `destroy()` 而**不是** `update()`。
     * 结果：焦点掉到 `<body>`，键盘用户按 Tab 从页面最开头重走 = 迷路。
     *
     * 症状很有欺骗性：listener 明明在（Esc 能关），但焦点就是不回来。
     * 诊断靠打点才发现日志里只有 `attach`、**没有 `detach`**。
     *
     * ⚠️ 这里**只转发**，实现（含这段判据的来龙去脉）在 `focus-trap.ts` 的 `destroy`。
     */
    destroy() {
      trap.destroy();
    },
  };
}
