<script lang="ts">
  /**
   * ⭐ **PowerPoint** —— `pptx` 档的 viewer（2026-11-28，#1173）。
   *
   * ## 它是什么
   *
   * 把 `.pptx` 渲染成 **DOM**（不是 canvas、不是截图），文字是真实文字节点。
   * 走 `@aiden0z/pptx-renderer`，纯前端，不装 Office、不装 LibreOffice。
   *
   * ## 跟 docx 的根本区别：**幻灯片自带「页」**
   *
   * docx 里「页」是排版的结果（`docx-preview` 只认显式分页符，见 `DocxView`）。
   * pptx 里「页」是**容器的一等公民** —— 一个 slide 文件就是一页，没有回流、
   * 没有断点漂移。所以这里不用「降级定义」那一套，列表就是真页数。
   *
   * ## ⚠️ `fitMode` 必须是 `'none'`，绝不能用 `'contain'`（有实测）
   *
   * 库的 `contain` = 「铺满容器宽」，**它会长大**。实测：
   *
   * | 文件原生宽 | `contain` 渲染出 | `none` 渲染出 |
   * |---|---|---|
   * | 960px | 622px（缩，对） | 960px |
   * | **400px** | **622px（放大 1.555 倍！）** | 400px |
   *
   * 我们的判据是 **只缩不放**（跟 `page-fit.ts` 那条一致）：放大等于替用户
   * 做了一个他没要求的决定，字号突然变大、模糊、还浪费屏宽。
   *
   * 所以：`none` 让库按原生尺寸排，**缩放交给我们自己的 `zoom`**（同 docx）。
   *
   * ## ⚠️ 三道判据，缺一份都可能静默少内容（都有实测撑着）
   *
   * 这个库在 84 份真实文件上页数全对，但**失败时不一定出声**：
   *
   * | 症状 | 实测读数 | 库报了吗 |
   * |---|---|---|
   * | 整页丢失 | 登记 6 页，解析出 **4** 页 | ❌ |
   * | 坏页变空白纸 | 那页渲染成 540px 白纸、**0 个字**，`onSlideError` 一次没响 | ❌ |
   *
   * 0 页能看出来，**48 显示 36 看不出来**。⇒ 判据只能是**对账**，写在
   * `pptx-audit.ts`（纯函数，有单测）：
   *
   * 1. 整包解析抛异常 → 整份降级到 `UnsupportedView`
   * 2. **一页都解析不出来**（`parsed === 0`）→ 整份降级，不渲染空壳
   * 3. 丢页 / 坏页 → **不降级**，顶部一条提示说清「少在哪」
   *
   * ⚠️ 第 3 条为什么不整份降级：48 页里坏 1 页，让用户失去全部 48 页
   * 是更差的选择。能看的照看，缺的明说。
   *
   * ## 资源清理
   *
   * 库内部会起图表实例（echarts）和 ResizeObserver。`destroy()` 不调就是泄漏，
   * 换文件时尤其明显。所以 effect 的 cleanup 里必须调 —— 而且**迟到的渲染**
   * （`seq` 对不上）也要自己收掉，否则那份 viewer 的容器已经没人看了。
   */
  import { tick } from "svelte";
  import { buildPresentation, parseZip, PptxViewer } from "@aiden0z/pptx-renderer";
  import { t } from "$lib/i18n/index.svelte";
  import { fitScaleFor } from "$lib/document/page-fit";
  import {
    auditPptx,
    describeAudit,
    explainPptxError,
    probeWithDomParser,
  } from "$lib/document/pptx-audit";
  import UnsupportedView from "$lib/components/UnsupportedView.svelte";

  let {
    bytes,
    path,
    docked = false,
  }: { bytes: ArrayBuffer | null; path: string; docked?: boolean } = $props();

  /** 库的输出挂这儿。 */
  let hostEl = $state<HTMLDivElement | null>(null);
  /** 滚动容器 —— 量可用宽要靠它。 */
  let scrollEl = $state<HTMLDivElement | null>(null);

  /** 解析不出来（整份不可用）⇒ 整块换成 `UnsupportedView`。 */
  let failed = $state<string | null>(null);
  /**
   * 能看，但**不完整**（丢了页 / 有页坏了）⇒ 顶部一条提示。
   *
   * ⚠️ 跟 `failed` 不能合并：一个是不显示内容，一个是显示内容但说明缺什么。
   */
  let notice = $state<string | null>(null);

  /** 当前缩放（`1` = 幻灯片的原生 CSS 尺寸）。 */
  let scale = $state(1);
  /** 幻灯片原生宽（px，未缩放）。量不到 = `0`。 */
  let nativeW = $state(0);
  /** 一共几页（0 = 还没解析出来）。 */
  let pageCount = $state(0);
  /**
   * 提示条右边要不要再显示「共 N 页」。
   *
   * ⚠️ **有丢页时必须关掉**：这时左边已经说了「文件里一共 6 页」
   * （登记数），右边再说「共 4 页」（解析数）就是两个数字摆在一起。
   * 用户会问「到底几页」，而两个都对 —— 一个是作者的，一个是我们读出来的。
   */
  let showCount = $state(false);

  /**
   * 渲染序号 —— 丢掉「上一份文件迟到的渲染结果」。
   *
   * ⚠️ 光靠 effect cleanup 不够：`await` 之后拿到结果时，容器可能已经属于
   * 新的一份了（表现是「标题是 B、内容是 A」）。这个序号在**每个 await 之后**
   * 都要查一次。
   */
  let seq = 0;

  function errText(e: unknown): string {
    return e instanceof Error ? e.message : String(e);
  }

  /**
   * 把库的报错翻成用户能判断的一句话。
   *
   * ⚠️ **不能只显示原文**：`parseZip` 失败时抛的是 JSZip 的
   * `Can't find end of central directory : is this a zip file ?` ——
   * 用户在右栏里看到这句只会以为 legion 坏了。但**也不能只显示我们的话**：
   * 它得能拿去搜索、能贴给别人看。
   *
   * ⇒ 人话在前，原文在后。判据本体在 `pptx-audit.ts`（有单测）。
   */
  function explain(e: unknown): string {
    return explainPptxError(errText(e), t().docViewer.pptxNotZip);
  }

  $effect(() => {
    const el = hostEl;
    const buf = bytes;
    if (!el || !buf) return;

    const my = ++seq;
    let viewer: PptxViewer | null = null;
    let cancelled = false;

    failed = null;
    notice = null;
    pageCount = 0;
    showCount = false;

    /** 这次渲染已经被换掉了 —— 自己收尸，别等 cleanup。 */
    const stale = (): boolean => cancelled || my !== seq;

    void (async () => {
      try {
        const files = await parseZip(buf);
        if (stale()) return;

        const pres = buildPresentation(files);
        if (stale()) return;

        /**
         * ⚠️ **先对账再决定渲染不渲染** —— 顺序不能反。
         *
         * 一页都解析不出来时如果先渲染，用户会看到一块空白，然后我们再把它
         * 换成「读不出来」的文案：闪一下，而且那一瞬间像是坏了。
         */
        const audit = auditPptx(files.presentation, pres.slides.length, files.slides, (xml) =>
          probeWithDomParser(xml, t().docViewer.pptxXmlBroken),
        );

        if (pres.slides.length === 0) {
          // 整份降级：不说的话用户只看到一片空白
          failed = t().docViewer.pptxEmpty;
          return;
        }

        notice = describeAudit(audit, {
          missing: t().docViewer.pptxMissing,
          broken: t().docViewer.pptxBroken,
          andMore: t().docViewer.pptxAndMore,
        });
        pageCount = pres.slides.length;
        // 只有「没丢页」时总页数才是补信息；丢页时它会和左边的登记数打架
        showCount = audit.missing === 0;
        nativeW = pres.width;

        viewer = new PptxViewer(el, {
          /**
           * ⚠️ **必须 `none`** —— `contain` 会把小于容器的幻灯片放大
           * （实测 400 → 622，1.555 倍）。理由见文件头。
           */
          fitMode: "none",
          /**
           * 媒体按需解码：一份 20MB 的 deck 里大部分图一辈子不会被看到，
           * 全解出来是纯浪费（实测含大图的样本解析 127ms，开了它更快）。
           */
          lazyMedia: true,
        });
        viewer.load(pres);
        await viewer.renderList({
          /** 只挂视口附近的页 —— 48 页全挂 DOM 太重，而且没人从头滚到尾 */
          windowed: true,
          batchSize: 8,
        });
        if (stale()) {
          // 迟到的那次：容器已经归别人了，自己收掉（图表实例 + 观察器）
          viewer.destroy();
          return;
        }

        // 先让 DOM 落一次再量容器（`clientWidth` 在首帧可能是 0）
        await tick();
        if (stale()) {
          viewer.destroy();
          return;
        }

        const cw = scrollEl?.clientWidth ?? 0;
        scale = fitScaleFor(nativeW, cw, 1);
      } catch (e) {
        if (stale()) return;
        // ⚠️ 这里**不能**静默：一个空容器用户只会以为 legion 坏了
        failed = explain(e);
      }
    })();

    return () => {
      cancelled = true;
      viewer?.destroy();
      viewer = null;
    };
  });
</script>

<div class="wrap" data-testid="pptx-view">
  <!--
    ⚠️ 滚动容器**不能藏在 `{#if}` 里**（docx 那边踩过这个坑）：
    一旦失败一次 `hostEl` 变 `null`，`$effect` 首句 `if (!el) return`
    就永远不再渲染，右栏永久停在「打不开」。失败时只把滚动区 `display:none`。
  -->
  <div class="scroll" class:is-hidden={failed} bind:this={scrollEl}>
    {#if notice}
      <!--
        不完整但不是不能用：一条提示，**不挡内容**。
        页数写在右边 —— 「第 3 页读不了」和「一共 48 页」两个信息都要有，
        用户才能判断这份文件值不值得找原主再要一份。
      -->
      <p class="notice" data-testid="pptx-notice" role="status">
        {notice}
        {#if showCount && pageCount > 0}
          <span class="count">{t().docViewer.pptxSlideCount(pageCount)}</span>
        {/if}
      </p>
    {/if}

    <!--
      `zoom` 放在这一层：要同时作用于「页间距」和「每一页」，
      否则缩完之后页间距还是原尺寸，看起来像被挤扁的（同 docx）。
    -->
    <div class="sheet" style:zoom={scale} data-testid="pptx-sheet">
      <div class="pages" bind:this={hostEl}></div>
    </div>
  </div>

  {#if failed}
    <!-- ⭐ 复用 `unsupported` 档那个组件：出口（系统程序打开）已经解决了，不另写一份 -->
    <UnsupportedView {docked} {path} reason={failed} />
  {/if}
</div>

<style>
  .wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }

  /* 解析失败时藏起来但**留在 DOM 里**（理由见模板那段注释） */
  .scroll.is-hidden {
    display: none;
  }

  .notice {
    margin: 0;
    padding: var(--sp-2) var(--sp-3);
    /*
     * 提示条用 `--doc-bg` 而不是警告色：这不是错误，是「知道但不完美」。
     * 红色会让人以为要处理什么，而用户在这里**没什么可做的**。
     */
    background: var(--doc-bg);
    border-bottom: 1px solid var(--doc-shadow);
    color: var(--text-2);
    font-size: var(--fs-meta);
    display: flex;
    gap: var(--sp-2);
    align-items: baseline;
  }

  .count {
    margin-left: auto;
    opacity: 0.7;
    white-space: nowrap;
  }

  /*
   * 纸面台子：幻灯片浮在它上面（跟 docx 的 `.sheet`、PDF 的 `.pages` 同一个角色）。
   * `--doc-bg` 比纸暗一档，纸的边缘才托得出来。
   */
  .sheet {
    background: var(--doc-bg);
    min-height: 100%;
    padding: var(--sp-3) 0;
  }

  /*
   * ⚠️ 库里每一页自带 `margin: 0 auto 20px` 和
   * `box-shadow: rgba(0,0,0,.15) 0 2px 8px`，而且纸是纯白。
   *
   * 两层考虑：
   * - **纸保持纯白**（`--doc-paper`，深色下也偏白）—— 跟 docx 同一条理由：
   *   幻灯片里的文字常带自己的颜色（作者意图），铺在深色纸上会读不清。
   *   这一条 `doc-paper.test.ts` 有闸门钉着（那条闸门看的是 `--doc-paper`
   *   出现在纸面上）。
   * - 阴影换成我们的 token，深色下才不至于像一块硬边黑块。
   *
   * 这里的选择器要**压过库注入的内联 style**：库用的是行内 `style`，
   * 行内样式优先级高于类选择器 ⇒ 只能用 `!important`，或者不要去改它的内联值。
   * 我选后者 —— 只改**外层**（页间距），纸本身的背景/阴影留给它自己，
   * 因为实测它的白色正好就是我们要的白纸。
   */
  .sheet :global([data-slide-index]) {
    /* 页间距用我们的 token（它写死 20px，跟主题的呼吸不一致） */
    margin-bottom: var(--sp-3);
  }

  /* 最后一页下面不留空（否则滚到底还有一截空白） */
  .sheet :global([data-slide-index]:last-child) {
    margin-bottom: 0;
  }
</style>
