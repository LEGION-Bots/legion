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
  import { onDestroy, onMount, untrack } from "svelte";
  import {
    PAGE_BASE_HEIGHT,
    PAGE_BASE_WIDTH,
    fitPageScale,
    shouldAutoFit,
  } from "$lib/document/page-fit";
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

  /**
   * ⭐ **右栏里把页宽压到容器宽**（只缩不放）。
   *
   * 页面按 `612 * scale` 排（US Letter 宽 612）。100% = 1.25 ⇒ 765px，
   * 而右栏量到的正文区是 620 上下 —— 不缩的话每一页都要横向滚动，
   * 用户看到的是「一条被裁掉的纸」。
   *
   * 判据是 `Math.min(BASE_SCALE, fit)`：**只缩不放**。
   * 外部窗口 1100px ⇒ fit ≈ 1.76，取 1.25 不变；右栏 620 ⇒ fit ≈ 0.97。
   * （放大到铺满也行，但那会让 zoomPct 显示 150% 起，用户以为哪里设错了。）
   *
   * ⚠️ 量不到宽（0）就原样返回 —— 首帧 / 还没布局时不能算出一个 0.6 的瞎值。
   */
  function fitScaleForDock(): number {
    // 判据全在 `document/page-fit.ts`（只缩不放 / 量不到不动 / 缩放下限）—— 那里能单测
    return fitPageScale(pagesEl?.clientWidth ?? 0, BASE_SCALE);
  }

  /**
   * 用户**手动**缩放过吗（点 `−` / `+`）。
   *
   * 一旦缩放过，自动 fit 就彻底让位 —— 自动覆盖用户操作是最气人的。
   * 换一份文档时重置（新文档该按新容器重算）。
   */
  let userZoomed = false;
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

    /*
     * ⭐ 右栏里第一次搭页面时先 fit 一次（之后用户自己缩放，我们不再插手）。
     *
     * 放在这里而不是 `$effect` 里：`pagesEl.clientWidth` 要等 DOM 真的排好，
     * 而 `buildPages` 本来就是这个组件里「唯一知道要不要重建页面」的地方。
     * 两处判据 = 迟早不一致。
     */
    /*
     * 建页之前先自动 fit 一次（判据在 `page-fit.ts` 的 `shouldAutoFit`）。
     * 宽量不到 / 用户手动缩放过 ⇒ 不动。
     */
    if (shouldAutoFit(userZoomed, docked, pagesEl?.clientWidth ?? 0)) {
      scale = fitPageScale(pagesEl!.clientWidth, BASE_SCALE);
    }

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
      el.style.width = `${Math.round(PAGE_BASE_WIDTH * scale)}px`;
      el.style.height = `${Math.round(PAGE_BASE_HEIGHT * scale)}px`;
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
    // ⭐ 手动缩放 ⇒ 从此不再自动 fit（见 `userZoomed` 的注释）
    userZoomed = true;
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
      // 换了一份 ⇒ 重新按容器宽 fit（上一份的缩放和「用户缩放过」都不该继承）
      userZoomed = false;
      void buildPages();
      observeFit();
    }
  });

  $effect(() => {
    // 依赖标注数组（读了它就会重跑）
    void documentStore.annotations.length;
    drawAnnots();
  });

  /**
   * ⭐ **容器宽变了就重新 fit**（一条 observer 兼管两种迟到）：
   *
   * | 什么变了 | 不处理会怎样 |
   * |---|---|
   * | 布局尚未完成（`clientWidth = 0`） | 一次没赶上 ⇒ 永远不 fit，PDF 横向滚 |
   * | 窗口拉窄（622 → 562，切到 drawer） | 页 743px 溢出容器，横向滚 |
   *
   * 后一种最容易漏：`DockPane` 在 1008px 上下切形态时**不会重新挂载**
   * （同一个实例只切 CSS），所以任何「算过一次就立旗」的写法都跟不住。
   *
   * ⚠️ 不会循环：`fitPageScale` 的结果跟当前 `scale` 不同才重建，
   * 而 fit 改的是 `.page` 的宽（在 `pagesEl` 内部），`pagesEl` 自己的宽不变。
   */
  let fitObserver: ResizeObserver | null = null;
  function observeFit() {
    const el = pagesEl;
    if (!el || !docked) return;
    fitObserver?.disconnect();
    fitObserver = new ResizeObserver(() => {
      if (!shouldAutoFit(userZoomed, docked, el.clientWidth)) return;
      const next = fitPageScale(el.clientWidth, BASE_SCALE);
      if (next === scale) return;
      scale = next;
      void buildPages();
    });
    fitObserver.observe(el);
  }

  onMount(() => {
    document.addEventListener("mouseup", onMouseUp);
    observeFit();
  });

  onDestroy(() => {
    document.removeEventListener("mouseup", onMouseUp);
    observer?.disconnect();
    fitObserver?.disconnect();
  });

  /**
   * 标注侧栏开不开（纯视图状态，按 §2.3 留在组件里）。
   *
   * ⭐ **右栏默认收起**。实测：右栏 622px 里 aside 固定 300px ⇒ PDF 只剩 322px，
   * 而页面按 100% 是 765px ⇒ 一进去就是「横向滚动的窄条」，等于没法看。
   * 外部窗口（`overlay`，1100px+）默认展开 —— 那里两侧都够。
   *
   * ⚠️ 收起不等于藏起来：header 上「标注（N）」那个按钮一直在，数字就是提示。
   */
  /**
   * ⚠️ `untrack` 不是仪式：这一格要的是**挂载那一刻**的形态，不是跟着 `docked` 变。
   * 裸写 `$state(!docked)` svelte-check 会报「只捕获了初值」，而它报得对 ——
   * 只是我们**确实只要初值**（`:docked` 在同一个实例里不会变：右栏那个实例
   * 一直是 docked，外部窗口那个一直不是）。用 `untrack` 把「只要初值」写清楚。
   */
  let showPanel = $state(untrack(() => !docked));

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
      <!--
        ⚠️ `docked`（右栏）**不显示文件名和来源 badge** —— 宿主 `DocApp` 顶上那条
        bar 已经写了「这份是什么」。两条 bar 各写一遍名字，实测就是同一份文件名
        在 40px 内出现两次，而且它吃掉的是 PDF 的纵向空间（87px 双顶栏 / 864px 面板）。

        分工：**宿主说「这是哪一份」，viewer 说「这份怎么看」**。
        外部窗口（`overlay`）没有宿主，所以那边照旧显示。
      -->
      {#if !docked}
        <span class="name" title={documentStore.info.path}>{documentStore.info.name}</span>
        <span class="badge">legion_show</span>
        <span class="sep"></span>
      {/if}
      <span class="muted">
        {t().docViewer.pageOf(currentPage, documentStore.info.pages)}
      </span>
      <span class="sep"></span>
      <button onclick={() => applyZoom(-0.25)} aria-label={t().docViewer.zoomOut}>−</button>
      <span class="muted zoom">{t().docViewer.zoom(zoomPct)}</span>
      <button onclick={() => applyZoom(0.25)} aria-label={t().docViewer.zoomIn}>+</button>
      <span class="spacer"></span>
      {#if documentStore.status}
        <span class="status" class:err={documentStore.status.error}>
          {documentStore.status.text}
        </span>
      {/if}
      <button class="panel-btn" onclick={() => (showPanel = !showPanel)}>
        {t().docViewer.annotationsWithCount(documentStore.annotations.length)}
      </button>
      <!--
        ⚠️ **右栏里不给这个 ✕。** 两个理由，都是实测出来的：

        ① **它是歧义**：tab 条上已经有一个关闭按钮（关 tab），这里再来一个
           「关掉文档」，两个 ✕ 在同一个角落，点错就换了个结果。
        ② **它是 bug**：`documentStore.close()` 只把 store 清空（`visible = false`、
           `info = null`），**没有清 `docApp.path`** ⇒ `DocApp` 仍然认为要显示这一份、
           `ready()` 又因为 `visible = false` 返回假 ⇒ 掉进最后那个兜底，屏幕上
           **永远停在「读取中…」**，而且没有任何东西会再触发一次 load。

        右栏想清空就关 tab（那是 tab 的事）。外部窗口（`overlay`）没有 tab 条，
        所以那边保留 ✕ —— `documentStore.close()` 现在只有它一个调用者。
      -->
      {#if !docked}
        <button onclick={() => documentStore.close()} aria-label={t().docViewer.close}>✕</button>
      {/if}
    </header>

    <!-- ── 中部：页面 + 侧栏 ── -->
    <div class="body">
      <div class="pages" bind:this={pagesEl} onscroll={updateCurrentPage}></div>

      {#if showPanel}
        <aside>
          <h3>{t().docViewer.listTitle}</h3>
          <!--
            ⚠️ 右栏里省掉这行说明：它占 40px 高，而右栏整条 aside 现在只有
            260px 宽 —— 一句「这些标注是 agent 读到的」比它旁边的一条标注还显眼。
            说明留给第一次用的人（外部窗口 / 宽屏），右栏靠标题「文件里的标注」就够。
          -->
          {#if !docked}
            <div class="hint">{t().docViewer.listHint}</div>
          {/if}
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

  /**
   * ⭐ **右栏里标注面板是浮层，不占列。**
   *
   * 实测（右栏 622px）：aside 固定 300px 占列 ⇒ PDF 只剩 **322px**，
   * 而页面 100% 是 765px ⇒ 一进去就是横向滚动的窄条。
   * 改成 `absolute` 之后 PDF 拿满 622，展开标注也不再把正文挤窄。
   *
   * ⚠️ 宽度收窄到 260：300 在 622 的容器里展开时正好盖掉近一半，
   *    260 能同时看到「左边一列正文 + 右边标注」，够判断标在哪。
   * ⚠️ `.body` 要 `position: relative` —— 不然 absolute 会往上找 `.docviewer`，
   *    浮层就盖住 header 了。
   */
  .docviewer.docked .body {
    position: relative;
  }
  .docviewer.docked aside {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    width: 260px;
    z-index: 2;
    box-shadow: var(--shadow-side);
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
