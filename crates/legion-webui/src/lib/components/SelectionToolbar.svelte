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
   *
   * ## 为什么按钮走 shadcn `Button`（#737）
   *
   * 原来是两个裸 `<button>` + 手搓 `.sel-btn`，闸门 ④ 拦着（新代码必须用基元）。
   * `variant="ghost" size="xs"` + `rounded-full` 保住药丸形：`xs` 是
   * h-6 / px-2 / text-xs（12px），跟原来 `padding: 2px 10px` + `12px` 几乎一样。
   *
   * ⚠️ `hover:bg-accent` 必须**显式**传 —— ghost 默认是 `hover:bg-muted`，
   *    而 legion 的语义是「`--accent` = 悬停底」（#733 定的），不传就换了个灰。
   *
   * ## ⚠️ `var(--x, 兜底)` 里的兜底是**死代码**
   *
   * 原来每处都写了 fallback（`var(--popover, #fff)`），看着像保险。
   * 实测（真浏览器 + 真 app.css，light / dark 各跑一轮）：5 个 token **全部有值**，
   * 兜底一次都没生效过 ⇒ 删掉零视觉变化，而闸门 ① 一直把这些字面量算成债。
   *
   * 判据是**红哨兵**：`var(--popover, #ff0000)` 若算出红色，说明 token 是空的。
   * 实测一个都没落到红色。⇒ 删 fallback 前必须先量，不能凭「token 存在」就删。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";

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
  <Button
    type="button"
    variant="ghost"
    size="xs"
    class="rounded-full hover:bg-accent"
    data-testid="sel-quote"
    onclick={onQuote}
  >
    {t().chat.quote}
  </Button>
  <span class="sel-divider" aria-hidden="true"></span>
  <Button
    type="button"
    variant="ghost"
    size="xs"
    class={feedback === "copyFailed"
      ? "rounded-full hover:bg-accent text-destructive"
      : "rounded-full hover:bg-accent"}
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
  </Button>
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
    gap: var(--sp-hair);
    padding: var(--sp-hair);
    border-radius: 999px;
    background: var(--popover);
    border: 1px solid var(--border);
    box-shadow: var(--shadow-pop);
    /* 前景色定在容器上、两个按钮继承 —— 浮层用 popover 的字色 */
    color: var(--foreground);
    /* 横向居中锚在 `x` 上；纵向默认贴在选区上方 8px */
    transform: translate(-50%, calc(-100% - 8px));
    /* 别让工具栏本身挡住拖选结束的那一下 */
    user-select: none;
  }

  .sel-toolbar.below {
    transform: translate(-50%, 8px);
  }

  /*
   * 按钮本身的样式全交给 shadcn `Button`（ghost / xs / rounded-full）。
   * 只留分隔线 —— `<span>` 不在裸元素闸门的名单里，没必要为了它造基元。
   */
  .sel-divider {
    width: 1px;
    align-self: stretch;
    margin: var(--sp-1) 0;
    background: var(--border);
  }
</style>
