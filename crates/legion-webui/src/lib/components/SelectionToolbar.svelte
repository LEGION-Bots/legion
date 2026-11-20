<script lang="ts">
  /**
   * **划词工具栏** —— 在消息区选中文本后浮出来（#716）。
   *
   * ## 为什么只有两个动作
   *
   * 煊 2026-11-19 定的形态：**引用 / 复制**。
   * 截图里那串「搜索 / 翻译 / 朗读 / 问元宝」是外部插件的划词菜单，不是 legion 的 ——
   * 这次只做这两个真能用的。
   *
   * ## ⚠️ 它**不承诺**把 `> ` 变成渲染出来的引用框
   *
   * 输入框的原则是「md 语法一概不转」（`plain-text-only.ts`），所以插进去的
   * `> xxx` 在编辑器里就是字面字符，发出去 agent 收到的也是字面量（还可能带
   * 反斜杠转义）。这个动作的价值是**帮用户省掉逐行手敲 `> `**，
   * 不是「让 agent 理解这是引用」。煊 2026-11-20 明确过这个定位。
   *
   * ⇒ 别在这里加「自动降级成代码块」「发送前反转义」之类的隐形变换。
   *
   * ## ⚠️ 按钮必须 `pointerdown` 就 `preventDefault`
   *
   * 否则焦点转移 ⇒ `getSelection()` 被清空 ⇒ 引用插进去的是空串。
   * 选中文本本身由父组件在 `pointerup` 时缓存好，这里**只管画和回调**。
   */
  import { t } from "$lib/i18n/index.svelte";

  let {
    /** 相对 `.msgs-wrap` 的横坐标（工具栏**水平中心**） */
    x,
    /** 相对 `.msgs-wrap` 的纵坐标（`above` = 选区顶边，`below` = 选区底边） */
    y,
    /** 上方放不下就翻到下方 —— 由父组件量完再决定 */
    below = false,
    onQuote,
    onCopy,
    /**
     * 复制反馈。⚠️ 失败必须能表达 —— 静默假装成功比不做更糟
     * （`clipboard.ts` 头部坑 2 的原话）。
     */
    feedback = null,
  }: {
    x: number;
    y: number;
    below?: boolean;
    onQuote: () => void;
    onCopy: () => void;
    feedback?: "copied" | "copyFailed" | null;
  } = $props();
</script>

<!--
  ⚠️ `pointerdown` 拦在容器上（不是按钮上）：两个按钮同一次点击都要保住选区，
      写在容器上少一处漏。
-->
<div
  class="sel-toolbar"
  class:below
  style="left:{x}px; top:{y}px"
  data-testid="selection-toolbar"
  role="toolbar"
  tabindex="-1"
  aria-label={t().chat.quote}
  onpointerdown={(e) => e.preventDefault()}
>
  <button type="button" class="sel-btn" data-testid="sel-quote" onclick={onQuote}>
    {t().chat.quote}
  </button>
  <span class="sel-divider" aria-hidden="true"></span>
  <button
    type="button"
    class="sel-btn"
    class:failed={feedback === "copyFailed"}
    data-testid="sel-copy"
    onclick={onCopy}
  >
    {#if feedback === "copied"}
      {t().chat.copied}
    {:else if feedback === "copyFailed"}
      {t().chat.copyFailed}
    {:else}
      {t().chat.copy}
    {/if}
  </button>
</div>

<style>
  /*
   * ⚠️ `absolute` 相对 `.msgs-wrap`（ChatPane 里 `position: relative` 且**不滚动**）。
   *    挂进 `.msgs`（`overflow: auto`）会跟着内容滚走 —— 那个坑 ChatPane 的
   *    `.msgs-wrap` 注释里写死过（浮层要贴谁，就 relative 到谁）。
   */
  .sel-toolbar {
    position: absolute;
    z-index: 20;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 999px;
    background: var(--popover, #fff);
    border: 1px solid var(--border, rgb(0 0 0 / 0.1));
    box-shadow: var(--shadow-pop, 0 4px 12px rgb(0 0 0 / 0.12));
    /* 横向居中锚在 `x` 上；纵向默认贴在选区上方 8px */
    transform: translate(-50%, calc(-100% - 8px));
    /* 别让工具栏本身挡住拖选结束的那一下 */
    user-select: none;
  }

  .sel-toolbar.below {
    transform: translate(-50%, 8px);
  }

  .sel-btn {
    appearance: none;
    border: 0;
    background: transparent;
    color: var(--foreground, #1f2328);
    font-size: 12px;
    line-height: 1.6;
    padding: 2px 10px;
    border-radius: 999px;
    cursor: pointer;
    white-space: nowrap;
  }

  .sel-btn:hover {
    background: var(--accent, rgb(0 0 0 / 0.06));
  }

  /* 复制失败 —— 用警示色说清楚，不靠一句「失败」含糊过去 */
  .sel-btn.failed {
    color: var(--destructive, #c0392b);
  }

  .sel-divider {
    width: 1px;
    align-self: stretch;
    margin: 4px 0;
    background: var(--border, rgb(0 0 0 / 0.12));
  }
</style>
