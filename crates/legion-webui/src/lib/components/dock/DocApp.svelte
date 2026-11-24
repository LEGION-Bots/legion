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
  import { documentStore } from "$lib/document/store.svelte";
  import { viewerFor } from "$lib/document/viewer-registry";
  import type { ViewerId } from "$lib/ipc/contract";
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
  /**
   * ⭐ **这一份归哪个 viewer** —— 由 `docInfo` 给（判据在 Rust 那张表里）。
   *
   * ⚠️ 前端**不自己算后缀**：加了格式要改两处，忘一处就是静默错
   * （#918 的全部动机）。这里只问一次。
   */
  let kind = $state<ViewerId | null>(null);
  /** 这一档在表里有没有组件（`null` = 还没问出来；`false` = 没接）。 */
  const entry = $derived(kind ? viewerFor(kind) : null);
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
    html = null;
    kind = null;
    busy = true;
    error = null;
    loadedPath = path;
    try {
      // ⭐ 先问「这份归谁」（判据在 Rust 的表里，前端不算后缀）
      const meta = await ipc.call("docInfo", { path });
      kind = meta.kind;

      if (meta.kind === "sandboxedHtml") {
        // HTML 报告：自己读文本、塞沙箱 iframe（这条路从 2026-11-23 就在跑）
        const raw = await ipc.call("readDocFile", { path });
        html = toUtf8Text(raw);
      } else if (viewerFor(meta.kind)) {
        // 其余已接的档：数据交给 documentStore（它管 bytes / markdown / 标注），
        // 组件自己从 store 取 —— 跟外部窗口那条路**同一份取数逻辑**。
        await documentStore.loadExternal(path, docApp.editing);
      }
      // 表里没接的档：不报错，模板里显示「这个格式在这个窗口里暂时看不了」
    } catch (e) {
      error = t().dock.docApp.openFailed(errText(e));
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
    {:else if !loadedPath}
      <p class="msg hint" data-testid="doc-app-empty">{t().dock.docApp.empty}</p>
    {:else if kind === "sandboxedHtml"}
      {#if html === null}
        <p class="msg hint">{t().dock.docApp.reading}</p>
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
    {:else if entry}
      <!--
        ⭐ 其余各档走**同一张表**（`viewerFor(kind)`）—— 跟外部窗口的
        `ViewerApp` 是同一份注册表、同一批组件。这里只是宿主不同。

        ⚠️ `<svelte:component>` 在 Svelte 5 里已废弃：直接用变量名当标签，
        首字母大写才会被当成组件（`entry.component` 拿到的就是这个）。
      -->
      <entry.component {...entry.props(true)} />
    {:else if kind}
      <!--
        表里**没接**这一档（`PENDING_VIEWERS`）—— 说真话，
        不是「文件坏了」。跟外部窗口那句是同一个意思、同一个 i18n key。
      -->
      <p class="msg" data-testid="doc-app-unsupported">{t().viewer.unsupported}</p>
    {:else}
      <!-- 还在问 `docInfo`（首帧）—— 别显示成「空态」，那是错的 -->
      <p class="msg hint">{t().dock.docApp.reading}</p>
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
    /* ⚠️ 这里**不能**用 `direction: rtl` 来「保后缀」。
     *
     * 早期写法是 `direction: rtl`（注释写「长路径截前面、保后缀」），但有两个问题：
     * 1. 注释的意图已经不成立 —— 这个元素渲染的是 `baseName()` 的结果，
     *    只有名字没有目录，没有「前面」可截。
     * 2. 它是反作用：rtl 不只改对齐，还会让 Unicode 双向算法重排**字序**。
     *    `956-smoke.png` 会被渲染成 `smoke.png-956`，
     *    `2026-11-24-报告.pdf` 变成 `报告.pdf-2026-11-24`（真机 Chromium 实测）。
     *
     * 要保后缀就 elide 中间，别动 bidi 方向。
     */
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
