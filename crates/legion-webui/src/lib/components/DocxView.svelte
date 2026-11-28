<script lang="ts">
  /**
   * ⭐ **Word 文档** —— `docx` 档的 viewer（2026-11-28，#1022）。
   *
   * ## 它是什么
   *
   * 把 `.docx` 渲染成 **DOM**（不是 canvas、不是 PDF），一行行真实的文字节点。
   * 走 `docx-preview`，纯前端，不依赖 LibreOffice。
   *
   * ## ⭐ 纸面：**白纸黑字，不跟主题走**（有实测撑着，别改）
   *
   * 这一条跟 md / txt 相反，理由不是审美，是**可读性**：
   *
   * | 方案 | 深色主题下的实测 |
   * |---|---|
   * | 纸面跟 `--doc-sheet`、字色跟 `--text-1` | ❌ **读不清**。见下 |
   * | 白纸（`--doc-paper`）+ 文档自己的黑字 | ✅ 对比永远够 |
   *
   * 为什么「跟主题走」那条不成立 —— 拿 `drawing.docx` 实测：
   * **112 个 `span` 里 20 个带内联 `color`，全是深色**（样本里有 `rgb(0, 0, 255)` 纯蓝）。
   *
   * 那些颜色来自文档自己的 `w:color`，是**作者的排版意图**，而且是内联样式，
   * 优先级高于任何主题选择器。把它们铺在深色纸上 ⇒ 深蓝字压深灰底，
   * 截图里那几段几乎是空的。
   *
   * ⇒ 纸面用 `--doc-paper`（跟 PDF 的纸**同一个** token，深色下也是偏白的
   *   `#f2f2f5`），字色**不覆盖**（`docx-preview` 自己写了 `.docx{color:black}`）。
   *   代价是深色界面里浮着一张亮纸 —— 那正是 PDF 页面视图的样子，同一个视觉家族。
   *
   * ⚠️ **别**「顺手」把 `.docx` 的 `color` 改成 `var(--text-1)`：那会让 20/112 的
   * span 在深色下消失，而**所有测试都会绿**（没有任何断言会挂）。
   * `doc-paper.test.ts` 里有一条闸门钉着这件事。
   *
   * ## 分页：只认文档里的显式分页符
   *
   * `docx-preview` 没有按高度回流的分页引擎 —— 它给的是**纸张的外观**，
   * 不是「跟 Word 逐页对齐」的语义。真实数据：
   *
   * | 样本 | Word 记录 | 我们出的 |
   * |---|---|---|
   * | `saut_page.docx`（2 个 `w:br type=page`） | 3 页 | **3 张纸** ✅ |
   * | `Bug51170.docx`（零分页信息） | 7 页 | ❌ 解析就报错（降级） |
   * | `drawing.docx` | 20 页 | 17 张纸 |
   *
   * ⇒ **不承诺逐页对齐**。无分页符的长文档就是**一张长纸**，滚动到底 ——
   *   这比伪造分页诚实。
   *
   * ## ⚠️ `ignoreLastRenderedPageBreak: false` 是必须传的
   *
   * 它的默认值是 `true`（**忽略** Word 写进 `w:lastRenderedPageBreak` 的分页点）。
   * 实测 `drawing.docx`：
   *
   * | 选项 | 结果 |
   * |---|---|
   * | 默认（`true`） | **1 张纸，高 24202px** —— 20 页的内容挤成一张 |
   * | `false` | **17 张纸** |
   *
   * 这是整个组件里最容易被漏掉的一行：不传也能跑、不报错、测试全绿，
   * 只是所有真 Word 文件都变成一张长纸。
   *
   * ## 缩放：按**实测纸宽**算，不写死
   *
   * 真样本的纸宽就不一样（A4 794px / Letter 708px / 719px），
   * 所以走 `fitScaleFor(paperW, ...)`，不写死一个数。
   *
   * 用 CSS `zoom` 而不是 `transform: scale` —— 后者不改布局高度，
   * 缩完下面会空出一大块。`zoom` 影响 reflow，高度自动对。
   *
   * ⚠️ **`zoom` 在老 Safari / WKWebView 上可能不生效** —— 慢通道要验。
   * 不生效时的表现是**纸保持原宽、横向滚动**，不是白屏（可接受的降级）。
   *
   * ## 解析失败 = 明确降级（不白屏、不静默）
   *
   * 实测 `Bug51170.docx`（真 Word 文件，2 张图）会抛
   * `Cannot read properties of null (reading 'childNodes')`。
   * 那种情况下复用 `UnsupportedView`，把真因显示出来 + 给「用系统程序打开」的出口。
   */
  import { tick } from "svelte";
  import { renderAsync } from "docx-preview";
  import { t } from "$lib/i18n/index.svelte";
  import { fitScaleFor } from "$lib/document/page-fit";
  import UnsupportedView from "$lib/components/UnsupportedView.svelte";

  let {
    bytes,
    path,
    docked = false,
  }: { bytes: ArrayBuffer | null; path: string; docked?: boolean } = $props();

  /**
   * ⚠️ **这两个选项都不是默认值**，理由见文件头。
   *
   * - `ignoreLastRenderedPageBreak: false` —— 认 Word 记录的分页点（默认是 `true`，
   *   会把 20 页挤成 1 张长纸）
   * - `inWrapper: true` —— 保留它的 wrapper（页间距 + 居中靠它）。纸面颜色由下面
   *   的 CSS 覆盖，见 `.scroll :global(...)` 那几条
   */
  const RENDER_OPTS = {
    ignoreLastRenderedPageBreak: false,
    inWrapper: true,
  } as const;

  /** docx-preview 的输出挂这儿。 */
  let hostEl = $state<HTMLDivElement | null>(null);
  /** 滚动容器 —— 量可用宽要靠它。 */
  let scrollEl = $state<HTMLDivElement | null>(null);

  /** 解析/渲染失败的原因。非空 ⇒ 整块换成 `UnsupportedView`。 */
  let failed = $state<string | null>(null);

  /** 当前缩放（`1` = 纸的原生 CSS 尺寸）。 */
  let scale = $state(1);
  /** 纸的**原生**宽（px，未缩放）。量不到 = `0`。 */
  let paperW = $state(0);

  /**
   * 渲染序号 —— 用来丢掉「上一份文件迟到的渲染结果」。
   *
   * ⚠️ 换文件时上一份的 `await` 可能还没回来，它回来之后会往**新容器**里写，
   * 表现是「标题是 B、内容是 A」。取消标志不够：`$effect` 的 cleanup 只在
   * 依赖变化时跑，而这里依赖的是 `bytes` 和 `hostEl` 两个，容易漏。
   */
  let seq = 0;

  function errText(e: unknown): string {
    return e instanceof Error ? e.message : String(e);
  }

  $effect(() => {
    const el = hostEl;
    const buf = bytes;
    if (!el || !buf) return;

    const my = ++seq;
    failed = null;

    void (async () => {
      try {
        /**
         * ⚠️ **渲染到离屏容器，完成后再整体搬进来** —— 不直接在 `el` 上渲染。
         *
         * ## 为什么不能直接在 `el` 上渲
         *
         * `renderAsync` 是异步的，中途会往容器里 append。如果它在 `await` 期间
         * 用户又开了一份文件，新的那次会先 `replaceChildren` 再渲染，而**旧的那次
         * 后完成** ⇒ 它把自己的内容追加到新内容后面 ⇒ 右栏里两份文档拼在一起。
         *
         * 光靠 `if (my !== seq) return` 拦不住：那个检查在 `await` **之后**，
         * 副作用（写 DOM）已经发生了。
         *
         * 离屏容器把副作用圈在局部：过期的那次只管把一个没人看的 stage 弄脏。
         */
        const stage = document.createElement("div");
        await renderAsync(buf, stage, stage, RENDER_OPTS);
        if (my !== seq) return;

        // 原子替换（`...` 展开成子节点，不留一层多余 div）
        el.replaceChildren(...Array.from(stage.childNodes));

        // ⚠️ 量宽要**除掉当前 zoom**：`getBoundingClientRect` 返回的是缩放后的值。
        //    不除的话第二次渲染会把「已经缩过的宽」再缩一遍，一份比一份小。
        const sec = el.querySelector<HTMLElement>("section.docx");
        const raw = sec ? sec.getBoundingClientRect().width : 0;
        paperW = scale > 0 ? raw / scale : raw;

        // 先让 DOM 落一次再量容器（`clientWidth` 在首帧可能是 0）
        await tick();
        if (my !== seq) return;

        const cw = scrollEl?.clientWidth ?? 0;
        scale = fitScaleFor(paperW, cw, 1);
      } catch (e) {
        if (my !== seq) return;
        // ⚠️ 这里**不能**静默：一个空容器用户只会以为 legion 坏了。
        failed = errText(e);
      }
    })();
  });
</script>

<div class="wrap" data-testid="docx-view">
  <!--
    ⚠️ **这份滚动容器不能藏在 `{#if}` 里**（2026-11-28 自验时改的）。

    原先写的是 `{#if failed}…{:else}<div bind:this={hostEl}>`。那样一旦失败一次，
    `hostEl` 就变成 `null`，而 `$effect` 第一句是 `if (!el) return` ⇒
    **再换一份好文件也永远不会渲染**，右栏永久停在「打不开」。

    现在两者都在 DOM 里，失败时把滚动区 `display:none`。
  -->
  <div class="scroll" class:is-hidden={failed} bind:this={scrollEl}>
    <!--
      `zoom` 放在这一层：它要同时作用于「wrapper 的 padding」和「每一张纸」，
      否则缩完之后页间距还是原尺寸，看起来像被挤扁的。
    -->
    <div class="sheet" style:zoom={scale} data-testid="docx-sheet">
      <div class="pages" bind:this={hostEl}></div>
    </div>
  </div>

  {#if failed}
    <!--
      ⭐ **复用 `unsupported` 档那个组件** —— 不另写一份。
      它已经解决了「用系统程序打开」这个出口（含外部窗口没有那个 IPC 的判据）。
      这里只多传一个 `reason`，让标题从「看不了这个格式」换成「这份文档打不开」。
    -->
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

  .sheet {
    /*
     * 纸面台子：文档浮在它上面（跟 PDF 的 `.pages`、md 的 `.scroll` 同一个角色）。
     * `--doc-bg` 比纸暗一档，纸的边缘才托得出来。
     */
    background: var(--doc-bg);
    min-height: 100%;
  }

  /*
   * ⚠️ 下面几条是**覆盖 docx-preview 自己注入的样式**，不是我们的设计。
   *
   * 它注入的三条（读 dist 源码确认）：
   *   .docx-wrapper        { background: gray; padding: 30px; ... }
   *   .docx-wrapper>section.docx { background: white; box-shadow: 0 0 10px rgba(0,0,0,.5); margin-bottom: 30px }
   *   .docx                { color: black; ... }
   *
   * 特异性必须**高于**它们（它们是 `.docx-wrapper` / `.docx-wrapper>section.docx`）。
   * 注入的 `<style>` 是运行时插到容器里的 ⇒ 加载顺序在后 ⇒ 同等特异性下它赢。
   * 所以这里每条都多带一层 `.scroll` / `.sheet` 前缀。
   */

  /* wrapper 的灰底换成台面色（`background: gray` 在深色下是一块刺眼的浅灰） */
  .sheet :global(.docx-wrapper) {
    background: transparent;
    /* 它原本 padding: 30px —— 右栏只有 622px，30px 太奢侈。纸宽靠 scale 适配，
       padding 只负责「纸不贴边」 */
    padding: var(--sp-3) 0;
    padding-bottom: 0;
  }

  /* 纸：白纸 + 柔和阴影（它原本是纯白 + 0 0 10px 硬阴影 + margin-bottom: 30px） */
  .sheet :global(.docx-wrapper > section.docx) {
    background: var(--doc-paper);
    box-shadow: 0 4px 18px var(--doc-shadow);
    margin-bottom: var(--sp-3);
  }

  /* 最后一张纸下面不留空（否则滚到底还有一截空白） */
  .sheet :global(.docx-wrapper > section.docx:last-child) {
    margin-bottom: 0;
  }
</style>
