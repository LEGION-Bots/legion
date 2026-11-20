<script lang="ts">
  /**
   * **`<MessageActions>`** —— 消息 footer 的**右半**：你能对它做什么。
   *
   * ## ⭐ 判据：静态功能，`done` 就画（#292，煊 2026-11-10）
   *
   * > 「右边的 buttons 属于静态功能 只要已经 done 的消息就要显示出来」
   *
   * ⇒ 这个组件的显示条件**只看 `status === "done"`**，
   * **跟有没有耗时数据完全无关** —— 这正是拆开两个组件的全部意义：
   * 历史消息（库里没有 `elapsed_ms`）照样能复制/下载。
   *
   * ## 三个动作，三种出现条件
   *
   * | 动作 | 出现条件 | 语义 |
   * |---|---|---|
   * | 复制 | 有正文（`reportText !== null`） | 贴给别人 |
   * | 下载 | 有正文 | 存档 |
   * | **继续** | **最新一条 + 异常终态** | 接着说（**不重发上一条**） |
   *
   * ⚠️「继续」的门控在调用方算好（`shouldShowContinue`），这里只负责画 ——
   * 组件不该知道「什么是最新」「什么算异常」，那些是业务判据。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { Copy, Download, RotateCcw } from "@lucide/svelte";

  let {
    /** 有没有可复制的正文 —— `false` 时复制/下载**禁用**（不做静默空复制） */
    hasReportText,
    /** 要不要画「继续」（由 `shouldShowContinue` 算好传进来） */
    canContinue,
    /** 复制按钮的回调（异步由调用方处理，这里只管状态反馈） */
    onCopy,
    onDownload,
    onContinue,
    /** 复制/下载的瞬时状态 —— 由调用方给，组件只渲染 */
    feedback = null,
  }: {
    hasReportText: boolean;
    canContinue: boolean;
    onCopy: () => void;
    onDownload: () => void;
    onContinue: () => void;
    /**
     * 瞬时反馈：`"copied"` / `"copyFailed"` / `"downloaded"` / `"downloadFailed"` / `"sent"`。
     *
     * ⚠️ **失败也要能表达**（`copyFailed` / `downloadFailed`）—— 静默假装成功比不做更糟。
     * ⚠️ 但「用户取消保存」**不是失败**，不给任何反馈（#334）—— 那一条在调用方就 return 了。
     */
    feedback?: "copied" | "copyFailed" | "downloaded" | "downloadFailed" | "sent" | null;
  } = $props();
</script>

<div class="acts" data-testid="message-actions">
  {#if canContinue}
    <!--
      ⭐「继续」= flat 图标按钮（refresh 弧箭头），**不带文字**（煊 2026-11-10 拍板）

      它是「下一步该做的事」而不是「随手可得的工具」⇒ 恒用 accent 色，
      但仍然 flat：无边框、无底色，hover 才给一层淡底。
    -->
    <button
      class="ico-btn"
      data-role="continue"
      data-sent={feedback === "sent" ? "" : undefined}
      title={t().chat.continueReply}
      aria-label={t().chat.continueReply}
      onclick={onContinue}
    >
      <RotateCcw class="size-3.5" aria-hidden="true" />
    </button>
  {/if}

  <!--
    复制：没有正文就 **disabled**（`hasReportText === false`）。
    ⚠️ 不隐藏而是禁用 —— 隐藏会让人以为「这个功能不存在」，
       禁用能表达「这条消息没有可复制的东西」。
  -->
  <button
    class="ico-btn"
    data-copy=""
    data-done={feedback === "copied" ? "" : undefined}
    data-failed={feedback === "copyFailed" ? "" : undefined}
    data-label={feedback === "copyFailed" ? t().chat.copyFailed : t().chat.copied}
    title={t().chat.copyReply}
    aria-label={t().chat.copyReply}
    disabled={!hasReportText}
    onclick={onCopy}
  >
    <Copy class="size-3.5" aria-hidden="true" />
  </button>

  <button
    class="ico-btn"
    data-role="download"
    data-done={feedback === "downloaded" ? "" : undefined}
    data-failed={feedback === "downloadFailed" ? "" : undefined}
    data-label={feedback === "downloadFailed" ? t().chat.downloadFailed : t().chat.downloaded}
    title={t().chat.downloadReply}
    aria-label={t().chat.downloadReply}
    disabled={!hasReportText}
    onclick={onDownload}
  >
    <Download class="size-3.5" aria-hidden="true" />
  </button>
</div>

<style>
  .acts {
    display: flex;
    align-items: center;
    /* ⚠️ project 最细档是 --sp-1 = 4px，没有 2px 档 —— 新代码必须走 token */
    gap: var(--sp-1);
    margin-left: auto;
    flex: none;
  }

  .ico-btn {
    width: 22px;
    height: 22px;
    flex: none;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 6px;
    background: transparent;
    /*
     * ⚠️ `--text-3` 不是 `--text-4` —— 实测消息区底上 text-4 浅色只有 3.01:1，
     *    卡在图形底线（图标 3:1 勉强，但它同时是 11px 文字的容器颜色基准，
     *    且 hover 前要能被看见）。见 #292 的实测表。
     */
    color: var(--text-3);
    cursor: pointer;
    transition: color 0.13s, background 0.13s, opacity 0.13s;
  }

  .ico-btn svg {
    width: 13px;
    height: 13px;
    stroke: currentColor;
    fill: none;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .ico-btn:hover {
    background: var(--accent);
    color: var(--text-1);
  }

  /* 键盘用户必须能看见焦点 —— 否则纯 Tab 操作时按钮永远是灰的 */
  .ico-btn:focus-visible {
    outline: 2px solid var(--brand-line);
    outline-offset: 1px;
    color: var(--text-1);
  }

  .ico-btn[disabled] {
    opacity: 0.38;
    cursor: not-allowed;
    background: transparent;
    color: var(--text-4);
  }

  /* ⭐「继续」恒 accent —— 三档对比度策略下都不变灰 */
  .ico-btn[data-role="continue"] {
    color: var(--primary);
  }

  .ico-btn[data-role="continue"]:hover {
    background: var(--brand-soft);
    color: var(--primary);
  }

  /* 点过之后变 ok 色（纯图标，不换文字） */
  .ico-btn[data-sent] {
    color: var(--ok) !important;
    cursor: default;
    background: transparent;
  }

  /* 复制/下载成功 */
  .ico-btn[data-done] {
    position: relative;
    color: var(--ok);
  }

  .ico-btn[data-done]::after {
    content: attr(data-label);
    position: absolute;
    left: 50%;
    transform: translate(-50%, -26px);
    font-size: 10.5px;
    color: var(--text-1);
    background: var(--pane-2);
    border: 1px solid var(--border-strong);
    padding: var(--sp-1) var(--sp-2);
    border-radius: 5px;
    white-space: nowrap;
    box-shadow: var(--shadow-pop);
    pointer-events: none;
  }

  /* ⚠️ 失败必须明说 —— 静默假装成功比不做更糟 */
  .ico-btn[data-failed] {
    position: relative;
    color: var(--danger);
  }

  .ico-btn[data-failed]::after {
    content: attr(data-label);
    position: absolute;
    left: 50%;
    transform: translate(-50%, -26px);
    font-size: 10.5px;
    color: var(--text-1);
    background: var(--pane-2);
    border: 1px solid var(--danger-line);
    padding: var(--sp-1) var(--sp-2);
    border-radius: 5px;
    white-space: nowrap;
    box-shadow: var(--shadow-pop);
    pointer-events: none;
  }
</style>
