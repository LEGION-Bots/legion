<script lang="ts">
  /**
   * ⭐ **文档查看器**（`legion_show` 的界面这一面）。
   *
   * ## 它不是工作台（2026-10-17 定）
   *
   * 判据（AGENTS.md）：**能不能按会话路由 = 是不是工作台**。
   * 文档不按会话隔离（所有 agent 共用一套）⇒ 属于**平台域**，
   * 跟设置面板同构（覆盖层），而不是会话内的工作台 tab。
   *
   * ## 一个 tool 两个面
   *
   * | 调用方 | 走哪 |
   * |---|---|
   * | 人 | 在这个界面里拖选 → 点「标记这段」 |
   * | agent | `legion_show({path})` 打开 / `legion_show()` 读回标注 |
   *
   * 两边读写的是**同一个东西**：PDF 文件里的标准标注。
   *
   * ## 分层（AGENTS.md §2.3）
   *
   * 坐标换算是纯函数（`document/geometry.ts`，vitest 覆盖）；
   * 这个组件**只管渲染 + 事件接线**。
   */
  // ⚠️ **必须用 legacy build，不是默认 build**（2026-10-17 慢通道实测）。
  //
  // pdf.js 6.4 用了 `Map.prototype.getOrInsertComputed`（TC39 新提案，ES2025）。
  // Chromium 有 ⇒ 快通道一切正常；**WKWebView 的 JavaScriptCore 没有**
  // ⇒ 渲染时抛 `getOrInsertComputed is not a function`，页面**静默空白**。
  //
  // 排查过程（记下来免得重踩）：
  //   1. 副本文件有效（PyMuPDF 读得出 3 页中文）⇒ 不是数据问题
  //   2. 页码显示 1/3 ⇒ pdf.js 解析成功，只是画不出来
  //   3. 前端异常不进 `tauri dev` 的 stdout，也连不上 WKWebView console
  //      ⇒ 临时把错误显示在界面顶部栏，截图才看到真实报错
  //
  // `legacy/build/` 自带 core-js 风格的 polyfill（含这个 API），专为老引擎准备。
  //
  // ⚠️ **第二个坑：`ReadableStream` 缺 async iterator**（2026-10-17，DevTools 里看到）。
  //    pdf.js 的 `getTextContent()` 用 `for await (const v of stream)`，
  //    WKWebView 的 JavaScriptCore 没实现这个 ⇒ `undefined is not a function`。
  //    legacy build **也没管**（它不是语法降级能解决的，是运行时 API）
  //    ⇒ 自己补（`$lib/polyfills`）。
  import { installWebPolyfills } from "$lib/polyfills";
  import * as pdfjsLib from "pdfjs-dist/legacy/build/pdf.mjs";
  import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";
  import { onDestroy, onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { documentStore } from "$lib/document/store.svelte";
  import {
    clientRectToDocRect,
    docPointToViewport,
    docRectToViewport,
    mergeRectsOnSameLine,
    type Rect,
  } from "$lib/document/geometry";

  // ⚠️ 在**用 pdf.js 之前**装好 polyfill（import 会被提升，但 pdf.js
  //    只在 getDocument/getTextContent 时才碰这些 API ⇒ 模块顶层调用就够）。
  installWebPolyfills();

  pdfjsLib.GlobalWorkerOptions.workerSrc = workerUrl;

  /**
   * ⭐ **CMap / 标准字体目录** —— 中文 PDF 的命门。
   *
   * 中日韩 PDF 大量用 CMap 编码（`UniGB-UCS2-H` 之类），而且**往往不嵌字体**
   * （依赖阅读器内置字体）。pdf.js 必须去这个目录取 `.bcmap`，否则：
   *
   * ```
   * Warning: Error during font loading: Ensure that the `cMapUrl` API parameter is provided.
   * ```
   * ⇒ **整页空白**（图形画得出来，字画不出来）。
   *
   * 文件由 `scripts/sync-pdfjs-assets.mjs` 从 node_modules 同步到 `public/pdfjs/`
   * （`npm run dev` / `build` 会自动跑），所以生产包里也有。
   */
  const CMAP_URL = "/pdfjs/cmaps/";
  const STANDARD_FONTS_URL = "/pdfjs/standard_fonts/";

  /** 一页的渲染状态。 */
  type PageView = {
    no: number;
    el: HTMLDivElement;
    rendered: boolean;
    page?: Awaited<ReturnType<typeof pdfjsLib.getDocument>["promise"]>["numPages"] extends never
      ? never
      : any;
    viewport?: any;
    /** PDF 页面高度（pt）—— 坐标换算要用 */
    pageHeight: number;
    canvas?: HTMLCanvasElement;
    textLayer?: HTMLDivElement;
    annotLayer?: HTMLDivElement;
  };

  /**
   * ⭐ **在哪儿渲染** —— 同一个组件两种宿主。
   *
   * | 值 | 宿主 | 定位 |
   * |---|---|---|
   * | `overlay`（默认） | 外部 viewer 窗口（`ViewerApp`） | `position: fixed` 铺满整页 |
   * | `docked` | 右栏 app 容器（`DocApp`） | `position: absolute` 铺满**那个格子** |
   *
   * ⚠️ 这不是「两套渲染逻辑」—— JS 一个字没变（翻页 / 缩放 / 标注 / 选区
   * 全走原来那些函数），只是外层盒子的包含块不同。
   * 唯一跟着变的是 `mark-tip` 的落点（见 `tipPosition()`）。
   */
  let { variant = "overlay" }: { variant?: "overlay" | "docked" } = $props();
  const docked = $derived(variant === "docked");

  /** 根元素 —— 只用来给 `docked` 形态算相对坐标（见 `tipPos`）。 */
  let rootEl = $state<HTMLDivElement>();
  let pagesEl: HTMLDivElement;
  let pageViews = $state<PageView[]>([]);
  let pdfDoc: any = null;
  let scale = $state(1.25);
  const BASE_SCALE = 1.25;
  let currentPage = $state(1);
  let observer: IntersectionObserver | null = null;

  /** 选区 → 待标记（null = 没有） */
  let pending = $state<{ page: number; rects: Rect[]; text: string } | null>(null);
  let tipPos = $state({ x: 0, y: 0 });

  // ─────────────────── 加载 ───────────────────

  /**
   * 重新搭页面骨架 + 挂懒加载观察器。
   *
   * ⚠️ 只在「文档变了 / 缩放变了」时调 —— 不要在标注变化时调（会丢滚动位置）。
   */
  async function buildPages() {
    if (!documentStore.bytes) return;
    observer?.disconnect();
    pagesEl.innerHTML = "";
    pageViews = [];

    pdfDoc = await pdfjsLib.getDocument({
      data: documentStore.bytes.slice(0),
      // ⭐ 中文 PDF 必须这两个（见上面 CMAP_URL 的注释）——
      //    不给 ⇒ 字体加载失败 ⇒ 整页空白，而且**只在控制台有 warning**。
      cMapUrl: CMAP_URL,
      cMapPacked: true,
      standardFontDataUrl: STANDARD_FONTS_URL,
    }).promise;

    for (let n = 1; n <= pdfDoc.numPages; n++) {
      const el = document.createElement("div");
      el.className = "page";
      el.dataset.page = String(n);
      el.style.width = `${Math.round(612 * scale)}px`;
      el.style.height = `${Math.round(792 * scale)}px`;
      pagesEl.appendChild(el);
      pageViews.push({ no: n, el, rendered: false, pageHeight: 792 });
    }

    // ⚠️ 观察器只负责**触发渲染**，**不负责页码**。
    //    它们的目标不一样：预渲染要看"快进来了"，页码要报"用户正在看哪页"。
    //    （第一版把两件事混在一起，结果页显示成 2/3 而用户在看第 1 页 —— 实测发现的）
    observer = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          if (!e.isIntersecting) continue;
          void renderPage(Number((e.target as HTMLElement).dataset.page));
        }
      },
      { root: pagesEl, rootMargin: "800px 0px" },
    );
    for (const pv of pageViews) observer.observe(pv.el);

    updateCurrentPage();
  }

  /**
   * 更新「正在看第几页」。
   *
   * 判据：**页面中心离视口上方 1/3 处最近**的那页 ——
   * 这比"滚动了多少像素"稳（缩放变了也不会飘）。
   */
  function updateCurrentPage() {
    if (!pagesEl || !pageViews.length) return;
    const anchor = pagesEl.scrollTop + pagesEl.clientHeight * 0.33;
    let best = 1;
    let bestDist = Infinity;
    for (const pv of pageViews) {
      const center = pv.el.offsetTop + pv.el.offsetHeight / 2;
      const d = Math.abs(center - anchor);
      if (d < bestDist) {
        bestDist = d;
        best = pv.no;
      }
    }
    currentPage = best;
  }

  async function renderPage(no: number) {
    const pv = pageViews[no - 1];
    if (!pv || pv.rendered) return;
    pv.rendered = true;

    const page = await pdfDoc.getPage(no);
    const viewport = page.getViewport({ scale });
    pv.page = page;
    pv.viewport = viewport;
    // PDF 页面高度（pt）= viewBox 高度差
    pv.pageHeight = viewport.viewBox[3] - viewport.viewBox[1];

    const dpr = window.devicePixelRatio || 1;
    const canvas = document.createElement("canvas");
    canvas.width = Math.floor(viewport.width * dpr);
    canvas.height = Math.floor(viewport.height * dpr);
    canvas.style.width = `${Math.floor(viewport.width)}px`;
    canvas.style.height = `${Math.floor(viewport.height)}px`;
    pv.el.style.width = `${Math.floor(viewport.width)}px`;
    pv.el.style.height = `${Math.floor(viewport.height)}px`;
    pv.el.appendChild(canvas);
    pv.canvas = canvas;

    // ⚠️ **pdf.js 6 要求传 `canvas`，不是 `canvasContext`**。
    //
    // 实测（2026-10-17，慢通道）：传 `canvasContext` 会**静默渲染出空白页** ——
    // 不报错、canvas 尺寸正常、就是没有内容。快通道看不出来（mock 那个 PDF 也白）。
    // 类型定义里写得很清楚：`canvas` 是必需的，`canvasContext` 只是向后兼容；
    // 而且「若必须用 context，canvas 必须传 null」。
    await page.render({
      canvas,
      viewport,
      // HiDPI：canvas 物理像素放大，transform 把绘制坐标按 dpr 缩放
      transform: dpr !== 1 ? [dpr, 0, 0, dpr, 0, 0] : undefined,
    }).promise;

    // 文字层（供选中）
    const tl = document.createElement("div");
    tl.className = "textLayer";
    pv.el.appendChild(tl);
    pv.textLayer = tl;
    try {
      const textContent = await page.getTextContent();
      const layer = new (pdfjsLib as any).TextLayer({
        textContentSource: textContent,
        container: tl,
        viewport,
      });
      await layer.render();
    } catch (e) {
      // 文字层失败不该让整页不可用
      console.warn("textLayer failed", e);
    }

    // 标注层
    const al = document.createElement("div");
    al.className = "annotLayer";
    pv.el.appendChild(al);
    pv.annotLayer = al;
    drawAnnots();
  }

  // ─────────────────── 画标注 ───────────────────

  /**
   * 把标注画到各自的页上。
   *
   * ⚠️ 每页的 `annotLayer` 先清空再重画 —— 标注是**整体重画**，
   * 不做增量（一次几十条，重画成本远低于维护增量状态的复杂度）。
   */
  function drawAnnots() {
    for (const pv of pageViews) {
      const layer = pv.annotLayer;
      if (!layer || !pv.viewport) continue;
      layer.innerHTML = "";

      const mine = documentStore.annotations.filter((a) => a.page === pv.no);
      if (!mine.length) continue;

      let svg: SVGSVGElement | null = null;

      for (const a of mine) {
        const isInk = a.kind === "ink" && a.strokes.length > 0;

        if (isInk) {
          if (!svg) {
            svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
            svg.setAttribute("width", String(Math.ceil(pv.viewport.width)));
            svg.setAttribute("height", String(Math.ceil(pv.viewport.height)));
            layer.appendChild(svg);
          }
          for (const stroke of a.strokes) {
            const pts = stroke.map((p) => docPointToViewport(p, pv.viewport, pv.pageHeight));
            const poly = document.createElementNS("http://www.w3.org/2000/svg", "polyline");
            poly.setAttribute("points", pts.map((p) => `${p[0]},${p[1]}`).join(" "));
            poly.setAttribute("fill", "none");
            poly.setAttribute("stroke", "var(--doc-ink)");
            poly.setAttribute("stroke-width", "2.2");
            poly.setAttribute("stroke-linecap", "round");
            poly.setAttribute("stroke-linejoin", "round");
            svg.appendChild(poly);
          }
          continue;
        }

        // 高亮 / 下划线 / 方框 —— **每个矩形画一个**（跨行选区有多个，
        // 逐个画才贴合文字；画外接框会把行间空隙一起涂上）。
        for (const r of a.rects) {
          const [left, top, w, h] = docRectToViewport(r, pv.viewport, pv.pageHeight);
          const d = document.createElement("div");
          d.className = `mark mark-${a.kind}`;
          d.style.left = `${left}px`;
          d.style.top = `${top}px`;
          d.style.width = `${w}px`;
          d.style.height = `${h}px`;
          if (a.author) d.dataset.agent = "1";
          d.dataset.annotId = a.id;
          layer.appendChild(d);
        }
      }
    }
  }

  // ─────────────────── 选区 → 标记 ───────────────────

  function onMouseUp() {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || !sel.toString().trim()) {
      pending = null;
      return;
    }

    // 找选区落在哪一页
    let node: Node | null = sel.anchorNode;
    let pageEl: HTMLElement | null = null;
    while (node) {
      if (node instanceof HTMLElement && node.classList.contains("page")) {
        pageEl = node;
        break;
      }
      node = node.parentNode;
    }
    if (!pageEl) {
      pending = null;
      return;
    }

    const no = Number(pageEl.dataset.page);
    const pv = pageViews[no - 1];
    if (!pv?.viewport) {
      pending = null;
      return;
    }

    const box = pageEl.getBoundingClientRect();
    const rects: Rect[] = [];
    for (const r of sel.getRangeAt(0).getClientRects()) {
      const doc = clientRectToDocRect(r, box.left, box.top, pv.viewport, pv.pageHeight);
      if (doc) rects.push(doc);
    }
    if (!rects.length) {
      pending = null;
      return;
    }

    pending = { page: no, rects: mergeRectsOnSameLine(rects), text: sel.toString().trim() };

    // 浮出按钮：靠近选区右上
    const rr = sel.getRangeAt(0).getBoundingClientRect();
    /**
     * ⚠️ 两种形态的**包含块不同**，坐标必须跟着换：
     *
     * | 形态 | 包含块 | 边界 |
     * |---|---|---|
     * | `overlay`（`position: fixed`） | 视口 | `window.innerWidth` |
     * | `docked`（`position: absolute`） | `.docviewer` 自己的盒子 | 那个盒子的宽 |
     *
     * 用同一个算式但取 `window.innerWidth` 的话，右栏窄、浮层会被夹到
     * 右栏外面去（`min()` 取的是视口宽，比容器宽大得多）。
     */
    // ⚠️ `rootEl` 用 `$state` 是为了消掉 Svelte 的 non_reactive_update 警告；
    //    它的初值确实可能是 `undefined`（首帧还没 mount），所以这里要判。
    const host = docked && rootEl ? rootEl.getBoundingClientRect() : null;
    const limitW = host ? host.width : window.innerWidth;
    const dx = host ? host.left : 0;
    const dy = host ? host.top : 0;
    tipPos = {
      x: Math.min(limitW - 130, rr.right - dx + 8),
      y: Math.max(host ? 8 : 60, rr.top - dy - 4),
    };
  }

  async function markSelection() {
    const p = pending;
    if (!p) return;
    pending = null;
    const ok = await documentStore.addHighlight({
      page: p.page,
      rects: p.rects,
      text: p.text,
      author: "",
    });
    if (ok) {
      window.getSelection()?.removeAllRanges();
      drawAnnots();
    }
  }

  // ─────────────────── 缩放 ───────────────────

  async function applyZoom(delta: number) {
    scale = Math.max(0.6, Math.min(3, Number((scale + delta).toFixed(2))));
    await buildPages();
  }

  // ─────────────────── 生命周期 ───────────────────

  let lastPath = $state<string | null>(null);

  // 文档换了 ⇒ 重搭；标注变了 ⇒ 只重画
  $effect(() => {
    const path = documentStore.info?.path ?? null;
    if (!path) {
      lastPath = null;
      if (pagesEl) pagesEl.innerHTML = "";
      pageViews = [];
      return;
    }
    if (path !== lastPath && documentStore.bytes) {
      lastPath = path;
      currentPage = 1;
      void buildPages();
    }
  });

  $effect(() => {
    // 依赖标注数组（读了它就会重跑）
    void documentStore.annotations.length;
    drawAnnots();
  });

  onMount(() => {
    document.addEventListener("mouseup", onMouseUp);
  });

  onDestroy(() => {
    document.removeEventListener("mouseup", onMouseUp);
    observer?.disconnect();
  });

  /** 侧栏开关（纯视图状态，按 §2.3 留在组件里） */
  let showPanel = $state(true);

  const zoomPct = $derived(Math.round((scale / BASE_SCALE) * 100));
</script>

{#if documentStore.visible && documentStore.info}
  <div
    bind:this={rootEl}
    class="docviewer"
    class:docked
    role={docked ? "region" : "dialog"}
    aria-label={documentStore.info.name}
  >
    <!-- ── 顶部：文档栏 ── -->
    <header>
      <span class="name" title={documentStore.info.path}>{documentStore.info.name}</span>
      <span class="badge">legion_show</span>
      <span class="sep"></span>
      <span class="muted">
        {t().docViewer.pageOf(currentPage, documentStore.info.pages)}
      </span>
      <span class="sep"></span>
      <button onclick={() => applyZoom(-0.25)} aria-label="zoom out">−</button>
      <span class="muted zoom">{t().docViewer.zoom(zoomPct)}</span>
      <button onclick={() => applyZoom(0.25)} aria-label="zoom in">+</button>
      <span class="spacer"></span>
      {#if documentStore.status}
        <span class="status" class:err={documentStore.status.error}>
          {documentStore.status.text}
        </span>
      {/if}
      <button class="panel-btn" onclick={() => (showPanel = !showPanel)}>
        {t().docViewer.annotationsWithCount(documentStore.annotations.length)}
      </button>
      <button onclick={() => documentStore.close()} aria-label={t().docViewer.close}>✕</button>
    </header>

    <!-- ── 中部：页面 + 侧栏 ── -->
    <div class="body">
      <div class="pages" bind:this={pagesEl} onscroll={updateCurrentPage}></div>

      {#if showPanel}
        <aside>
          <h3>{t().docViewer.listTitle}</h3>
          <div class="hint">{t().docViewer.listHint}</div>
          <div class="list">
            {#each documentStore.annotations as a (a.id)}
              <div class="item">
                <div class="kind">
                  <span>p{a.page} · {a.kind}</span>
                  <span class="who" class:agent={!!a.author}>
                    {a.author ? t().docViewer.authorAgent : t().docViewer.authorUser}
                  </span>
                </div>
                <div class="text">
                  {a.content || (a.kind === "ink" ? t().docViewer.inkNoText : "")}
                </div>
              </div>
            {:else}
              <div class="item empty">{t().docViewer.empty}</div>
            {/each}
          </div>
        </aside>
      {/if}
    </div>

    <!-- ── 选区浮出的「标记这段」 ── -->
    {#if pending}
      <button
        class="mark-tip"
        style:left={`${tipPos.x}px`}
        style:top={`${tipPos.y}px`}
        onclick={markSelection}
        disabled={documentStore.busy}
      >
        {t().docViewer.markSelection}
      </button>
    {/if}
  </div>
{/if}

<style>
  /*
   * ⚠️ 颜色一律走 token（§2.4）。这里新增两个文档专用的：
   *    --doc-ink    手绘墨迹的蓝（跟 Edge 的默认蓝接近）
   *    --doc-mark   高亮的黄
   * 定义在 app.css（单一事实源）。组件里只引用，不写色值。
   */
  .docviewer {
    position: fixed;
    inset: 0;
    z-index: 500;
    display: grid;
    grid-template-rows: auto 1fr;
    background: var(--bg);
    color: var(--text-1);
  }

  /**
   * 右栏里：铺满**那个格子**，不是整个窗口。
   *
   * ⚠️ `z-index: auto` 是必须的 —— 留着 500 会盖在右栏自己的 tab 条
   * 和聊天区上面（`position: absolute` 的堆叠上下文跟着走）。
   */
  .docviewer.docked {
    position: absolute;
    inset: 0;
    z-index: auto;
  }

  header {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 46px;
    padding: 0 14px;
    background: var(--pane);
    border-bottom: 1px solid var(--border);
    flex: 0 0 auto;
  }
  header .name {
    font-weight: 600;
    font-size: 13.5px;
    max-width: 320px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  header .badge {
    font-size: 10.5px;
    padding: 2px 6px;
    border-radius: 5px;
    background: var(--doc-badge-bg);
    color: var(--primary);
    letter-spacing: 0.02em;
  }
  header .sep {
    width: 1px;
    height: 18px;
    background: var(--border);
  }
  header .muted {
    color: var(--text-3);
    font-size: 12.5px;
    white-space: nowrap;
  }
  header .zoom {
    min-width: 44px;
    text-align: center;
  }
  header .spacer {
    flex: 1;
  }
  header .status {
    font-size: 12px;
    color: var(--ok);
    white-space: nowrap;
  }
  header .status.err {
    color: var(--danger);
  }
  header button {
    background: transparent;
    color: var(--text-1);
    border: 1px solid var(--border);
    border-radius: 7px;
    padding: 4px 10px;
    font-size: 12.5px;
    cursor: pointer;
    font-family: inherit;
  }
  header button:hover {
    background: var(--accent);
  }
  header .panel-btn {
    min-width: 84px;
  }

  .body {
    display: grid;
    grid-template-columns: 1fr auto;
    overflow: hidden;
  }

  .pages {
    overflow-y: auto;
    padding: 20px 0 90px;
    background: var(--doc-bg);
    scroll-behavior: auto;
  }

  /* 页面容器（画布 + 文字层 + 标注层都绝对叠在这里面） */
  .pages :global(.page) {
    position: relative;
    margin: 0 auto 16px;
    background: var(--doc-paper);
    box-shadow: 0 4px 18px var(--doc-shadow);
  }
  .pages :global(.page canvas) {
    display: block;
  }

  /* 文字层：透明文字，只为能被选中 */
  .pages :global(.textLayer) {
    position: absolute;
    inset: 0;
    overflow: hidden;
    line-height: 1;
    text-size-adjust: none;
    forced-color-adjust: none;
    transform-origin: 0 0;
  }
  .pages :global(.textLayer span),
  .pages :global(.textLayer br) {
    color: transparent;
    position: absolute;
    white-space: pre;
    cursor: text;
    transform-origin: 0% 0%;
  }
  .pages :global(.textLayer ::selection) {
    background: var(--doc-selection);
  }

  /* 标注层：不吃鼠标事件（否则选不中字） */
  .pages :global(.annotLayer) {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  .pages :global(.annotLayer svg) {
    position: absolute;
    inset: 0;
    overflow: visible;
  }
  .pages :global(.mark) {
    position: absolute;
    border-radius: 2px;
  }
  .pages :global(.mark-highlight) {
    background: var(--doc-mark);
  }
  .pages :global(.mark-underline) {
    border-bottom: 2px solid var(--doc-ink);
  }
  .pages :global(.mark-square) {
    border: 1.5px solid var(--doc-ink);
  }
  /* agent 标的：换个色调，让人一眼看出"这不是我标的" */
  .pages :global(.mark[data-agent="1"].mark-highlight) {
    background: var(--doc-mark-agent);
  }

  aside {
    width: 300px;
    border-left: 1px solid var(--border);
    background: var(--pane);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  aside h3 {
    margin: 0;
    padding: 13px 16px 2px;
    font-size: 11px;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-3);
    font-weight: 600;
  }
  aside .hint {
    padding: 0 16px 10px;
    font-size: 11.5px;
    color: var(--text-3);
    border-bottom: 1px solid var(--border);
  }
  aside .list {
    flex: 1;
    overflow-y: auto;
    padding: 8px 10px;
  }
  .item {
    padding: 9px 11px;
    margin-bottom: 6px;
    border-radius: 8px;
    background: var(--doc-item-bg);
    border: 1px solid var(--border);
    font-size: 12.5px;
  }
  .item .kind {
    display: flex;
    gap: 6px;
    font-size: 11px;
    color: var(--primary);
    margin-bottom: 3px;
  }
  .item .who {
    margin-left: auto;
    color: var(--text-3);
  }
  .item .who.agent {
    color: var(--doc-ink);
  }
  .item .text {
    line-height: 1.45;
    word-break: break-word;
  }
  .item.empty {
    color: var(--text-3);
  }

  /**
   * ⚠️ 覆盖层形态下 `fixed` 是对的（相对视口）；右栏里必须 `absolute`
   * （相对 `.docviewer`），否则浮层会飘到右栏外面去。
   * 落点由 `tipPosition()` 按同一个包含块算 —— 两处必须一致。
   */
  .docviewer.docked .mark-tip {
    position: absolute;
  }

  .mark-tip {
    position: fixed;
    z-index: 600;
    background: var(--primary);
    color: var(--brand-text);
    border: 0;
    border-radius: 7px;
    padding: 7px 13px;
    font-size: 12.5px;
    font-family: inherit;
    cursor: pointer;
    box-shadow: 0 6px 20px var(--doc-shadow);
  }
  .mark-tip:disabled {
    opacity: 0.6;
    cursor: default;
  }
</style>
