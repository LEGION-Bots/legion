<script lang="ts">
  /**
   * ⭐ **HTML 报告** —— 沙箱 iframe + 划词引用（`sandboxedHtml` 档的 viewer）。
   *
   * ## 从 `DocApp.svelte` 搬出来的（#918 第 3 步）
   *
   * 以前它是 `DocApp` 内部的 `{#if kind === "sandboxedHtml"}` 分支 —— 也就是说
   * 「HTML 走哪条」是右栏那一处 **`if`** 决定的，而其它档走注册表。
   * 两种路由并存 = 加一档时容易只改一边（SandboxedHtml 自己就因此一直没能进表）。
   *
   * 现在它跟 pdf / markdown / image 一样是**表里的一行**：`DocApp` 只查表、
   * 只渲染，一行 `if` 都没有。
   *
   * ## ⚠️⚠️ 报告跑在 `sandbox="allow-scripts allow-forms"` 的 iframe 里
   *
   * **不给 `allow-same-origin`**：给了它，报告里的脚本就能读 legion 的 DOM 和
   * localStorage（里面有偏好、有缓存的 token），等于没隔离。代价是父窗口读不到
   * iframe 里的 `getSelection()` ⇒ 靠注入的桥脚本 `postMessage` 上来
   * （判据在 `$lib/document/html.ts`，那边有一整套单测）。
   *
   * ## ⚠️ 这里**测不到**的东西
   *
   * 单测覆盖面在 `document/html.test.ts`（注入 / 解析 / 浮层落点 / sandbox 红线）。
   * 「真 iframe 里拖选一段，工具栏真弹出来、点引用真进了输入框」只有真浏览器能验 ——
   * PR 里贴读数，**别声称验过没验的东西**。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import {
    DOC_IFRAME_SANDBOX,
    injectSelectionBridge,
    parseBridgeMessage,
    toolbarAt,
  } from "$lib/document/html";
  import { quoteIntoInput } from "$lib/chat/insert";
  import { copyText } from "$lib/ui/clipboard";
  import SelectionToolbar from "$lib/components/SelectionToolbar.svelte";

  let { html, title = "" }: { html: string; title?: string } = $props();

  let frame = $state<HTMLIFrameElement | null>(null);
  let stageEl = $state<HTMLDivElement | null>(null);
  /** 舞台宽度（浮层横向夹边界要用）。0 = 还没量到。 */
  let stageW = $state(0);

  /** 当前选区 + 工具栏落点（`null` = 不显示工具栏）。 */
  let sel = $state<{ text: string; x: number; y: number; below: boolean } | null>(null);
  let feedback = $state<"copied" | "copyFailed" | null>(null);
  let feedbackTimer: ReturnType<typeof setTimeout> | undefined;
  /** 引用没进输入框（把原因说到界面上，别让按钮看起来「点了没用」）。 */
  let noInput = $state(false);

  const srcdoc = $derived(injectSelectionBridge(html));

  onMount(() => {
    const el = stageEl;
    if (!el) return;
    const ro = new ResizeObserver(() => {
      stageW = el.clientWidth;
    });
    ro.observe(el);
    stageW = el.clientWidth;
    return () => ro.disconnect();
  });

  /**
   * 选区桥的消息。
   *
   * ⚠️ `e.source !== frame.contentWindow` 这关**必须有** —— 页面里还有别的
   * 窗口能 `postMessage`（MCP App 的 iframe、外部打开的页面）。
   * 只认「我们自己那个 iframe 发来的」。
   */
  $effect(() => {
    const el = frame;
    if (!el) return;

    const onMessage = (e: MessageEvent) => {
      if (e.source !== el.contentWindow) return;
      const m = parseBridgeMessage(e.data);
      if (!m) return;
      // 空文本 = 用户取消了选区 ⇒ 收起工具栏（判据见 `parseBridgeMessage` 的注释）
      sel = m.text ? { text: m.text, ...toolbarAt(m.rect, stageW) } : null;
      feedback = null;
    };

    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  });

  /** 引用进输入框。**没插进去就说为什么**，别让按钮看起来「点了没用」。 */
  function quote(): void {
    const s = sel;
    if (!s) return;
    if (quoteIntoInput(s.text)) {
      sel = null;
      noInput = false;
      return;
    }
    noInput = true;
  }

  async function copy(): Promise<void> {
    const s = sel;
    if (!s) return;
    const r = await copyText(s.text);
    feedback = r.ok ? "copied" : "copyFailed";
    clearTimeout(feedbackTimer);
    feedbackTimer = setTimeout(() => (feedback = null), 1500);
  }
</script>

<div class="stage" bind:this={stageEl}>
  <!--
    ⚠️ `srcdoc` 而不是 blob URL：blob 的源是父窗口自己的
    （`tauri://localhost`），等于把报告放进我们的源里；`srcdoc` + sandbox
    没有 `allow-same-origin` ⇒ 不透明源，结构上碰不到父窗口。
  -->
  <iframe
    bind:this={frame}
    {title}
    class="frame"
    sandbox={DOC_IFRAME_SANDBOX}
    {srcdoc}
  ></iframe>

  {#if sel}
    <SelectionToolbar
      x={sel.x}
      y={sel.y}
      below={sel.below}
      onQuote={quote}
      onCopy={copy}
      {feedback}
    />
  {/if}
</div>

{#if noInput}
  <!-- 引用了但输入框不在（必须说，否则像按钮坏了） -->
  <p class="status" data-testid="html-report-no-input">{t().dock.docApp.noInput}</p>
{/if}

<style>
  /* 浮层（划词工具栏）要相对这里定位 */
  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .frame {
    flex: 1;
    min-height: 0;
    width: 100%;
    border: 0;
    /* token-exempt: 报告的**纸底色**。它不随主题变 —— 报告自己是按白纸
       排版的（黑字白底），深色主题下给个深底会把没写背景的报告变成黑字黑底。 */
    background: #fff;
  }

  .status {
    margin: 0;
    padding: var(--sp-1) var(--sp-3);
    font-size: var(--fs-meta);
    color: var(--text-4);
    border-top: 1px solid var(--border-soft);
  }
</style>
