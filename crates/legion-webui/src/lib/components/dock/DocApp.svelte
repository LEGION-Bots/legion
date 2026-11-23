<script lang="ts">
  /**
   * ⭐ **文档 app** —— 右栏第一个**真住户**（2026-11-23）。
   *
   * ## 它是什么
   *
   * 把一份 **HTML 报告**嵌在右栏里看，选中一段可以**引用到聊天输入框**。
   * 不带标注、不回写文件 —— 这是煊 2026-11-23 拍板的档 1：
   *
   * > 「对用户来讲最有用最简单的东西就是打开文档 html 给用户 preview 和注解」
   * > 「1 就可以，不需要在上面加标注回流」
   *
   * ## ⚠️ 它跟 `DocViewer.svelte` 不是同一个东西（别合并）
   *
   * | | `DocViewer.svelte` | 本组件 |
   * |---|---|---|
   * | 管什么 | **PDF / markdown**，带标注读写 | **HTML** 预览，不写文件 |
   * | 形态 | 平台级覆盖层（跟设置面板同构） | 右栏 tab 里的住户 |
   * | 谁能标 | 人 + agent（PDF 标准标注） | 谁都不标 |
   *
   * DocViewer 的头部注释写着「它不是工作台，属于平台域」—— 那句话对它仍然成立。
   * 本组件是**另一件事**：一个内建 app，住在 dock 里。别因为名字像就搬过去。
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
  import { ipc } from "$lib/ipc";
  import { toUtf8Text } from "$lib/document/bytes";
  import { docApp } from "$lib/document/doc-app.svelte";
  import {
    DOC_IFRAME_SANDBOX,
    injectSelectionBridge,
    isHtmlPath,
    parseBridgeMessage,
    toolbarAt,
  } from "$lib/document/html";
  import { quoteIntoInput } from "$lib/chat/insert";
  import { copyText } from "$lib/ui/clipboard";
  import SelectionToolbar from "$lib/components/SelectionToolbar.svelte";
  import { Button } from "$lib/components/ui/button/index.js";

  /** 报告正文（`null` = 还没打开）。 */
  let html = $state<string | null>(null);
  /** 已经加载出来的那一份（跟 `docApp.path` 可能短暂不同 —— 正在读文件时）。 */
  let loadedPath = $state<string | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);
  /** 一句话反馈（引用没进输入框时说原因 —— 静默失败比不做更糟）。 */
  let status = $state<string | null>(null);

  let frame = $state<HTMLIFrameElement | null>(null);
  let stageEl = $state<HTMLDivElement | null>(null);
  /** 舞台宽度（浮层横向夹边界要用）。0 = 还没量到。 */
  let stageW = $state(0);

  /** 当前选区 + 工具栏落点（`null` = 不显示工具栏）。 */
  let sel = $state<{ text: string; x: number; y: number; below: boolean } | null>(null);
  let feedback = $state<"copied" | "copyFailed" | null>(null);
  let feedbackTimer: ReturnType<typeof setTimeout> | undefined;

  const srcdoc = $derived(html === null ? null : injectSelectionBridge(html));
  const fileName = $derived(loadedPath ? baseName(loadedPath) : "");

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

  /** `docApp` 说要看某一份 ⇒ 读进来。`seq` 而不是 `path` 当依赖（同一份也能重读）。 */
  $effect(() => {
    // ⚠️ 显式读一下 seq，让 effect 依赖它（`docApp.path` 单读会在「同一份重开」时不触发）
    void docApp.seq;
    const p = docApp.path;
    if (p) void load(p);
  });

  /**
   * 读一份 HTML 进来看。
   *
   * ⚠️ 类型不对时**先判、再说真话**，不要把 pdf / png 的字节硬解成文本
   * （解出来是一屏乱码，比一句「只支持 HTML」糟得多）。
   */
  async function load(path: string): Promise<void> {
    sel = null;
    status = null;
    if (!isHtmlPath(path)) {
      error = t().dock.docApp.notHtml;
      html = null;
      loadedPath = path;
      return;
    }
    busy = true;
    error = null;
    try {
      const raw = await ipc.call("readDocFile", { path });
      html = toUtf8Text(raw);
      loadedPath = path;
    } catch (e) {
      error = t().dock.docApp.openFailed(errText(e));
      html = null;
      loadedPath = path;
    } finally {
      busy = false;
    }
  }

  /** 点「打开…」：系统选择框。**取消是正常的**（空数组），什么都不做。 */
  async function pick(): Promise<void> {
    try {
      const paths = await ipc.call("pickFiles", {
        multiple: false,
        filters: [{ name: "HTML", extensions: ["html", "htm"] }],
      });
      const p = paths[0];
      if (!p) return;
      docApp.open(p);
    } catch (e) {
      error = t().dock.docApp.openFailed(errText(e));
    }
  }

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
      status = null;
      return;
    }
    // i18n-exempt 说明：走 i18n 表（`t().dock.docApp.noInput`）
    status = t().dock.docApp.noInput;
  }

  async function copy(): Promise<void> {
    const s = sel;
    if (!s) return;
    const r = await copyText(s.text);
    feedback = r.ok ? "copied" : "copyFailed";
    clearTimeout(feedbackTimer);
    feedbackTimer = setTimeout(() => (feedback = null), 1500);
  }

  /** 文件名（只显示名字，完整路径放 title —— 右栏窄）。 */
  function baseName(p: string): string {
    const parts = p.split(/[\\/]/);
    return parts[parts.length - 1] || p;
  }

  function errText(e: unknown): string {
    return e instanceof Error ? e.message : String(e);
  }
</script>

<div class="docapp" data-testid="dock-doc-app" data-has-doc={html === null ? "0" : "1"}>
  <div class="bar">
    <span class="name" title={loadedPath ?? ""}>
      {#if busy}
        {t().dock.docApp.reading}
      {:else if loadedPath}
        {fileName}
      {:else}
        {t().dock.docApp.noDoc}
      {/if}
    </span>
    {#if loadedPath}
      <Button
        size="xs"
        variant="ghost"
        data-testid="doc-app-reload"
        onclick={() => loadedPath && load(loadedPath)}
        disabled={busy}
      >
        {t().dock.docApp.reload}
      </Button>
    {/if}
    <Button size="xs" variant="outline" data-testid="doc-app-open" onclick={pick}>
      {t().dock.docApp.open}
    </Button>
  </div>

  <div class="stage" bind:this={stageEl}>
    {#if error}
      <p class="msg err" data-testid="doc-app-error">{error}</p>
    {:else if html === null}
      <p class="msg hint" data-testid="doc-app-empty">{t().dock.docApp.empty}</p>
    {:else}
      <!--
        ⚠️ `srcdoc` 而不是 blob URL：blob 的源是父窗口自己的
        （`tauri://localhost`），等于把报告放进我们的源里；`srcdoc` + sandbox
        没有 `allow-same-origin` ⇒ 不透明源，结构上碰不到父窗口。
      -->
      <iframe
        bind:this={frame}
        title={fileName}
        class="frame"
        sandbox={DOC_IFRAME_SANDBOX}
        {srcdoc}
      ></iframe>
    {/if}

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

  {#if status}
    <p class="status" data-testid="doc-app-status">{status}</p>
  {/if}
</div>

<style>
  .docapp {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .bar {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-2) var(--sp-3);
    border-bottom: 1px solid var(--border-soft);
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-name);
    font-weight: var(--fw-strong);
    color: var(--text-1);
    direction: rtl; /* 长路径截前面、保后缀（文件名比目录重要） */
    text-align: start;
  }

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

  .msg {
    margin: 0;
    padding: var(--sp-4);
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .msg.err {
    color: var(--danger);
    white-space: pre-wrap;
  }

  .status {
    margin: 0;
    padding: var(--sp-1) var(--sp-3);
    font-size: var(--fs-meta);
    color: var(--text-4);
    border-top: 1px solid var(--border-soft);
  }
</style>
