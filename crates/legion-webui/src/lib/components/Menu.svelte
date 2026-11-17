<script lang="ts">
  /**
   * **通用下拉菜单** —— 点一个按钮，弹出一列动作。
   *
   * ## 为什么单独一个组件
   *
   * 项目里之前**没有** menu / popover（`grep menu|popover` 在 `lib/components/` 下是空的）。
   * 聊天标题栏那个 `…` 一直是个**假按钮**（有 `aria-label` 但没 `onclick`）。
   *
   * 这东西迟早要复用（agent 右键菜单、tab 右键、消息右键）⇒ 值得做成通用件。
   *
   * ## ⚠️ 四条硬要求（不是加分项）
   *
   * | # | 要求 | 不做会怎样 |
   * |---|---|---|
   * | ① | `Esc` 能关 | 键盘用户卡死在里面 |
   * | ② | 点外面能关 | 鼠标用户得再点一次按钮猜它关没关 |
   * | ③ | `↑` `↓` 移动、`Enter` 确认 | 键盘用户根本选不了 |
   * | ④ | 打开时焦点进第一项 | 焦点还在按钮上，方向键没反应 |
   *
   * ## 用法
   *
   * ```svelte
   * <Menu items={[{ id: "records", label: "记录查询", icon: "log", onSelect }]}>
   *   {#snippet trigger(open, toggle)}…{/snippet}
   * </Menu>
   * ```
   */
  import type { Snippet } from "svelte";
  // ⚠️ 图标用 lucide，**不手写 `<svg>`**（`check:icons` 闸门，2026-11-12 煊定）
  import { Check } from "@lucide/svelte";

  export type MenuItem = {
    /** 稳定 id（测试和 `data-*` 用） */
    id: string;
    label: string;
    /**
     * 图标 symbol id（`<use href="#i-xxx">` 那套）。
     * ⚠️ 用 SVG，不用 emoji（设计稿 v3 起定的）。
     */
    icon?: string;
    onSelect: () => void;
    /** 危险动作（删除之类）标红 */
    danger?: boolean;
    /**
     * ⭐ 当前选中项（#619）—— 右侧一个勾。
     *
     * ⚠️ 是「选中」不是「可点击」：菜单关掉再开时，用户靠这个知道
     * 现在生效的是哪个。没它的话「当前值」只能写在触发按钮上，
     * 而触发按钮可能被裁短（模型名很长）。
     */
    checked?: boolean;
    /**
     * ⭐ 右侧的次要信息（#619）—— 上下文大小 / 「不能看图」这类。
     *
     * ⚠️ 它是**附加信息**，不是标签：长的时候要能截断（`text-overflow`），
     * 不能把 `label` 挤走（`label` 才是用户找的那个东西）。
     */
    hint?: string;
  };

  let {
    items,
    trigger,
    /** 菜单对齐：靠按钮左沿还是右沿 */
    align = "right",
    /**
     * ⭐ 弹出方向（#619）。
     *
     * ⚠️ 聊天输入框在**窗口最底部** —— 那里开一个向下的菜单会直接被
     *    窗口边缘截掉。所以那边必须传 `above`。
     *
     * 默认 `below` = 原行为（聊天标题栏的 `⋯` 等已有调用点不变）。
     */
    placement = "below",
    /** 覆盖默认最小宽度（模型名 + 提示词比 168px 宽） */
    minWidth,
  }: {
    items: MenuItem[];
    trigger: Snippet<[boolean, () => void]>;
    align?: "left" | "right";
    placement?: "below" | "above";
    minWidth?: string;
  } = $props();

  let open = $state(false);
  let activeIndex = $state(0);
  let menuEl = $state<HTMLDivElement | null>(null);
  let wrapEl = $state<HTMLDivElement | null>(null);

  function toggle() {
    open = !open;
    if (open) {
      activeIndex = 0;
      // 等 DOM 出现再挪焦点
      queueMicrotask(() => focusItem(0));
    }
  }

  function close(returnFocus = false) {
    if (!open) return;
    open = false;
    if (returnFocus) {
      // 焦点回触发按钮 —— 不然键盘用户会从页面开头重新 Tab
      wrapEl?.querySelector<HTMLElement>("button")?.focus();
    }
  }

  function focusItem(i: number) {
    const btns = menuEl?.querySelectorAll<HTMLElement>("[data-menu-item]");
    if (!btns || btns.length === 0) return;
    const idx = Math.max(0, Math.min(i, btns.length - 1));
    activeIndex = idx;
    btns[idx]?.focus();
  }

  function select(item: MenuItem) {
    close();
    // ⚠️ 先关再执行 —— 动作可能打开弹窗，菜单留着会盖在上面
    item.onSelect();
  }

  function onKeydown(e: KeyboardEvent) {
    if (!open) return;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close(true);
      return;
    }
    if (e.key === "ArrowDown") {
      e.preventDefault();
      focusItem(activeIndex + 1);
      return;
    }
    if (e.key === "ArrowUp") {
      e.preventDefault();
      focusItem(activeIndex - 1);
      return;
    }
    if (e.key === "Home") {
      e.preventDefault();
      focusItem(0);
      return;
    }
    if (e.key === "End") {
      e.preventDefault();
      focusItem(items.length - 1);
      return;
    }
    if (e.key === "Tab") {
      // 焦点陷阱：Tab 也在菜单里循环，别跑到页面别处
      e.preventDefault();
      focusItem(activeIndex + (e.shiftKey ? -1 : 1));
    }
  }

  /**
   * 点外面关。
   *
   * ⚠️ 挂 `window` 的 `pointerdown`（不是 `click`）——
   * `click` 要等 mouseup，用户按住不放时菜单还留着，看着像没关。
   */
  $effect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent) => {
      if (!wrapEl?.contains(e.target as Node)) close();
    };
    window.addEventListener("pointerdown", onDown, true);
    return () => window.removeEventListener("pointerdown", onDown, true);
  });
</script>

<div class="menu-wrap" bind:this={wrapEl}>
  {@render trigger(open, toggle)}

  {#if open}
    <div
      class="menu"
      class:left={align === "left"}
      class:above={placement === "above"}
      style={minWidth ? `min-width:${minWidth}` : undefined}
      role="menu"
      tabindex="-1"
      bind:this={menuEl}
      onkeydown={onKeydown}
      data-testid="menu"
    >
      {#each items as item (item.id)}
        <button
          type="button"
          class="menu-item"
          class:danger={item.danger}
          class:checked={item.checked}
          role="menuitem"
          aria-checked={item.checked === undefined ? undefined : item.checked}
          data-menu-item
          data-menu-id={item.id}
          tabindex="-1"
          onclick={() => select(item)}
        >
          {#if item.icon}
            <svg class="mi-icon" viewBox="0 0 16 16" aria-hidden="true">
              <use href="#{item.icon}" />
            </svg>
          {/if}
          <span class="mi-label">{item.label}</span>
          {#if item.hint}
            <span class="mi-hint">{item.hint}</span>
          {/if}
          {#if item.checked}
            <Check class="mi-check" size={13} aria-hidden="true" />
          {/if}
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .menu-wrap {
    position: relative;
    display: inline-flex;
  }

  .menu {
    position: absolute;
    top: calc(100% + 6px);
    right: 0;
    z-index: 40;
    min-width: 168px;
    padding: var(--sp-1);
    background: var(--pane-2);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);

    /* ⚠️ 这里的阴影是个例外（没走 token）：
       项目 token 里没有阴影层，而菜单**必须**浮起来 ——
       不然它跟下面的内容糊在一起，看不出是「浮在上面的」。 */
    box-shadow: var(--shadow-pop);
  }
  .menu.left {
    right: auto;
    left: 0;
  }
  /* ⭐ 向上开（#619）—— 输入框在窗口底部，向下开会掉出可视区 */
  .menu.above {
    top: auto;
    bottom: calc(100% + 6px);
  }

  .menu-item {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    width: 100%;
    height: 33px;
    padding: 0 var(--sp-2);
    background: transparent;
    border: 0;
    border-radius: 5px;
    font: inherit;
    font-size: 12.5px;
    color: var(--text-2);
    cursor: pointer;
    text-align: left;
  }
  .menu-item:hover,
  .menu-item:focus-visible {
    background: var(--hover);
    color: var(--text-1);
    outline: none;
  }
  .menu-item.danger {
    color: var(--danger);
  }
  .menu-item.danger:hover,
  .menu-item.danger:focus-visible {
    background: var(--danger-bg);
  }

  .mi-icon {
    width: 14px;
    height: 14px;
    flex: 0 0 auto;
    color: var(--text-4);
  }
  .menu-item:hover .mi-icon,
  .menu-item:focus-visible .mi-icon {
    color: var(--text-2);
  }
  .menu-item.danger .mi-icon {
    color: var(--danger);
  }

  .mi-label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* ⭐ 右侧次要信息（上下文大小 / 「不能看图」）—— #619 */
  .mi-hint {
    flex: 0 0 auto;
    font-size: 11.5px;
    color: var(--text-4);
    font-variant-numeric: tabular-nums;
  }

  /* ⭐ 当前选中项的勾 */
  .mi-check {
    flex: 0 0 auto;
    color: var(--accent, currentColor);
  }
  .menu-item.checked .mi-label {
    color: var(--text-1);
  }
</style>
