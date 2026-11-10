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
 * 三条契约（照 `TodoDrawer` v13 定的六条里的③④，原文搬过来别重写）
 * ══════════════════════════════════════════════════════════════
 *
 * ① **Tab 循环在浮层内** —— 键盘用户不可能 Tab 到背后去点别的
 * ② **打开落焦点** —— 否则第一个 Tab 从页首开始走
 * ③ **关闭回原焦点** —— 不还的话焦点掉到 `<body>`，键盘用户按 Tab
 *    是从页面最开头重新走，等于迷路
 *
 * ⚠️ 这三条**鼠标用户永远发现不了**（点遮罩就关了），所以只能靠实现保证。
 */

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

/** 可聚焦元素的选择器（跟 `TodoDrawer` 一字不差 —— 同一套判据）。 */
const FOCUSABLE =
  'button, [href], input, select, textarea, [tabindex]:not([tabindex="-1"])';

function focusablesIn(node: HTMLElement): HTMLElement[] {
  return [...node.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(
    // `offsetParent === null` 是「渲染上不可见」的判断（display:none / 祖先隐藏）
    (el) => !el.hasAttribute("disabled") && el.offsetParent !== null,
  );
}

/**
 * 用法：
 *
 * ```svelte
 * <section use:modalTrap={{ enabled: overlay, onEscape: close }}>
 * ```
 */
export function modalTrap(node: HTMLElement, opts: ModalTrapOptions) {
  let active = false;
  let prevFocus: HTMLElement | null = null;

  function onKeydown(e: KeyboardEvent) {
    if (!active) return;

    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      opts.onEscape?.();
      return;
    }

    if (e.key !== "Tab") return;

    const items = focusablesIn(node);
    if (items.length === 0) {
      // 浮层里一个可聚焦元素都没有 —— 别让 Tab 跑掉
      e.preventDefault();
      return;
    }

    const first = items[0];
    const last = items[items.length - 1];
    const current = document.activeElement;

    // ⚠️ `!node.contains(current)` 这一条不能省：
    //    焦点从外面进来时（比如点在浮层上），Tab 应该落到 last（Shift）或 first，
    //    否则「焦点在浮层外」这个状态会一直溜下去。
    if (!e.shiftKey && current === last) {
      e.preventDefault();
      first.focus();
    } else if (e.shiftKey && (current === first || !node.contains(current))) {
      e.preventDefault();
      last.focus();
    }
  }

  function attach() {
    if (active) return;
    active = true;
    prevFocus = (document.activeElement as HTMLElement | null) ?? null;

    node.addEventListener("keydown", onKeydown);

    const target = opts.initialFocus?.() ?? focusablesIn(node)[0] ?? node;
    // 等 DOM 更新完再落焦点（浮层可能刚显示）
    queueMicrotask(() => {
      if (active) target?.focus?.();
    });
  }

  function detach() {
    if (!active) return;
    active = false;
    node.removeEventListener("keydown", onKeydown);

    if (opts.restoreFocus === false) {
      prevFocus = null;
      return;
    }
    const back = prevFocus;
    prevFocus = null;
    // 等浮层收起后还焦点（目标元素可能刚恢复可见）
    queueMicrotask(() => {
      if (back && back.isConnected) back.focus();
    });
  }

  if (opts.enabled) attach();

  return {
    update(next: ModalTrapOptions) {
      opts = next;
      if (next.enabled) attach();
      else detach();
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
     */
    destroy() {
      node.removeEventListener("keydown", onKeydown);
      if (!active) return;
      active = false;

      const back = prevFocus;
      prevFocus = null;
      if (opts.restoreFocus === false) return;
      // 等卸载完再还焦点（触发按钮可能刚恢复可见）
      queueMicrotask(() => {
        if (back && back.isConnected) back.focus();
      });
    },
  };
}
