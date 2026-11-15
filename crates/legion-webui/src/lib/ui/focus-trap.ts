/**
 * 模态浮层的**焦点陷阱内核** —— 纯 DOM 函数，不依赖 Svelte。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么从 `modal-trap.ts` 拆出来（2026-11-15）
 * ══════════════════════════════════════════════════════════════
 *
 * `lib/ui/modal-trap.ts` 是 **Svelte action** —— 它要 `use:modalTrap` 挂在组件节点上。
 * 而 lightbox（`lib/ui/lightbox.ts`）是**命令式构造**的：`document.createElement`
 * 建出来的那棵树，Svelte 根本不认识，`use:` 无处可用。
 *
 * ⚠️ 不是"再抄一份"：抄一份就是双胞胎，判据必然漂移（`AGENTS.md` 开篇那条）。
 * 所以把**核心逻辑**搬到这里（三件事：Tab 循环 / Esc / 归还焦点），
 * `modal-trap.ts` 退化成一层薄包装。
 *
 * ══════════════════════════════════════════════════════════════
 * 三条契约
 * ══════════════════════════════════════════════════════════════
 *
 * ① **Tab 循环在浮层内** —— 键盘用户不可能 Tab 到背后去点别的
 * ② **打开落焦点** —— 否则第一个 Tab 从页首开始走
 * ③ **关闭回原焦点** —— 不还的话焦点掉到 `<body>`，键盘用户按 Tab
 *    是从页面最开头重新走，等于迷路
 *
 * ⚠️ 这三条**鼠标用户永远发现不了**（点遮罩就关了），所以只能靠实现保证。
 */

export type FocusTrapOptions = {
  /** Esc 被按下（只在 active 时触发） */
  onEscape?: () => void;
  /** 激活后先落焦点到哪。缺省 = 第一个可聚焦元素，再退化成节点本身。 */
  initialFocus?: () => HTMLElement | null;
  /**
   * 是否还焦点给激活前的元素。
   * 缺省 `true`；某些场景（比如是被程序自动打开的）可以关掉。
   */
  restoreFocus?: boolean;
};

export type FocusTrapHandle = {
  /**
   * 开始拦截。**每次激活都可以传新的 opts** —— 文案 / 回调可能变了
   * （比如切语言后 Esc 的副标题要变、要关的目标浮层可能换了一个）。
   */
  activate(opts?: FocusTrapOptions): void;
  /** 停掉拦截并归还焦点（幂等） */
  deactivate(): void;
  /** 组件/节点销毁时调 —— **也必须归还焦点**，见下面的注释 */
  destroy(): void;
  /** 当前是否在拦截 */
  readonly active: boolean;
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
 * 给一个节点装上焦点陷阱。
 *
 * 用法（命令式）：
 * ```ts
 * const trap = createFocusTrap(root);
 * trap.activate({ onEscape: close });
 * // …关闭时
 * trap.deactivate();
 * ```
 *
 * 用法（Svelte action 包装）：见 `modal-trap.ts`。
 */
export function createFocusTrap(node: HTMLElement): FocusTrapHandle {
  let active = false;
  let opts: FocusTrapOptions = {};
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

  function activate(next: FocusTrapOptions = {}) {
    opts = next;
    if (active) return; // 已经激活：只换 opts，不动监听
    active = true;
    prevFocus = (document.activeElement as HTMLElement | null) ?? null;

    node.addEventListener("keydown", onKeydown);

    const target = opts.initialFocus?.() ?? focusablesIn(node)[0] ?? node;
    // 等 DOM 更新完再落焦点（浮层可能刚显示）
    queueMicrotask(() => {
      if (active) target?.focus?.();
    });
  }

  function deactivate() {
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

  return {
    activate,
    deactivate,
    /**
     * ⚠️⚠️ **节点被销毁时也要还焦点** —— 这是实测踩出来的一个真 bug（原 `modal-trap.ts`）。
     *
     * 第一版只在这里 `removeEventListener`，以为「关闭」都会走 `deactivate`。
     * 但工作台是 `{#if !view.collapsed}` 渲染的：按 Esc 关掉 ⇒ **整块被销毁** ⇒
     * 走的是 `destroy()` 而**不是** `deactivate()`。
     * 结果：焦点掉到 `<body>`，键盘用户按 Tab 从页面最开头重走 = 迷路。
     *
     * 症状很有欺骗性：listener 明明在（Esc 能关），但焦点就是不回来。
     * 诊断靠打点才发现日志里只有 `activate`、**没有 `deactivate`**。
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
    get active() {
      return active;
    },
  };
}
