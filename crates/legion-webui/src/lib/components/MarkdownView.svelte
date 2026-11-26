<script lang="ts">
  /**
   * ⭐ **Markdown 渲染**（`legion_show` 的 md 那一支 —— viewer 页 / 右栏文档）。
   *
   * ## 为什么要我们自己渲染（2026-10-18 实测）
   *
   * `edge --app file:///x.md` ⇒ **Edge 显示原始 markdown 源码**
   * （`# 标题`、`**粗体**` 原样躺在等宽字体里）。
   * 浏览器只认它内置支持的类型，Markdown 不在其中。
   *
   * ## 2026-11-23：渲染器换成 `renderBubbleMarkdown`（#910 发现 3）
   *
   * 原来这里是**裸 `marked.parse(source)`**，代价是同一个 md 在聊天里和在文档里
   * 长得不一样：文档这边没有代码着色、没有 mermaid 图解、没有图片失效占位 ——
   * 而那些能力全都在 `renderBubbleMarkdown` 里，只因为「这是另一个渲染面」就没接上。
   * er 在 Windows 真机上量到的就是这条（报告页里 svg = 0）。
   *
   * 现在两个面**共用一份渲染 + 一套增强**：
   *
   * | 增强 | 从哪来 | 这里要不要 |
   * |---|---|---|
   * | 代码着色 / mermaid 占位 / 附件卡片占位 | `renderBubbleMarkdown` | ✅ |
   * | 图解卡片（异步渲染 svg）| `attachMermaidFigures` | ✅ |
   * | 附件卡片（占位 → 真卡片）| `attachFileCards(node, false)` | ✅（不可点）|
   * | 图片失效占位 | `attachImageFallback` | ✅ |
   * | 链接 / 卡片点击 ⇒ 系统 open | `attachLinkClick` / `attachCardClick` | ❌ 没有 ipc |
   * | `[选项](legion://ask)` ⇒ 按钮 | `askButtons: false` | ❌ 没有输入框 |
   *
   * ⚠️ **不挂要 ipc 的增强**：这个页面由 `local_server` 用 http 供、走
   * `http-adapter`，大部分命令**根本没有 HTTP 端点**（会 throw）。
   * 「点一下弹个「不支持」」比「点了没反应」好，但两个都不如**不挂**。
   *
   * ## ⭐ 2026-11-26：滚动容器 + 排版尺度对齐聊天
 *
 * 煊实测两条：**右栏里的 md 滚不动**、**字比聊天里大**。
 *
 * ① 滚不动 —— 量出来的根因是「缺一层」，不是「容器塌了」：
 *    真长 md（18KB，渲染 8357px）在右栏里，`article` 的 `scrollHeight == clientHeight
 *    == 8357`（自己长到全高）、`.stage` 是 `clientHeight 419 / scrollHeight 8357 /
 *    overflow visible`，而 `.docapp` 是 `overflow: hidden` ⇒ 多出来的被剪掉，
 *    **整条祖先链上没有任何一个 `overflow: auto`**。
 *    六档 viewer 里 `PlainTextView` / `ImageView` / `DocViewer` 都有自己的滚动容器，
 *    html 靠 iframe 自己滚 —— **markdown 是唯一没接的那一档**。
 *    正对照（同一 DOM、同一份内容、只加一行）：不加时 `scrollTop = 600` 仍是 0；
 *    临时加 `overflow-y: auto` 后 `scrollTop = 600`、滚到底 `7946 == max`。
 *    ⇒ 现在由 `.scroll` 承担滚动，**滚动条贴栏边**而不是贴 820px 版心边。
 *
 * ② 字大 —— 原来这里是**硬写的 15px / 1.78**，而聊天气泡用 `--fs-body`(14px) /
 *    `--lh-body`(1.6) ⇒ 每行高 19%。同一份内容在聊天里和在文档里不一样大，
 *    用户会以为「文档模式把字放大了」。现在两边**读同一对 token**，不再各写一份。
 *
 * ## ⭐ 2026-11-26（第二批）：代码块 / 表格「没样式」+ 划词工具
 *
 * ③ 样式没了 —— **不是掉样式表，是颜色撞在一起**。右栏文档 app 的面板本身就是
 *    `var(--sunken)`（`DockPane.svelte` 的 `.panel`），而 `pre` / `th` 的背景也是
 *    `var(--sunken)` ⇒ **底和块差 0**（真机 `getComputedStyle` 两边都是
 *    `rgb(240,240,243)`），只剩一根 1px 边框 —— 看起来就是「代码块糊进正文了」。
 *    表格更隐蔽：格线 `--border-soft`(#ededf0) 对面板 #f0f0f3，**差 3/255**。
 *    ⇒ 块浮起一档、格线用默认档，**口径全部拄到聊天那边**（不发明新色）。
 *    聊天为什么没这个问题：它的消息区是 `--sunken`、卡片是 `--pane-2`，方向正好相反。
 *
 * ④ 划词引用 / 复制 —— md 是**普通 DOM**，不用走 html 那条 iframe `postMessage`
 *    桥，`window.getSelection()` 直接接。组件和插入路径都跟聊天 / html 报告同一份。
 *
 * ⚠️ 版心 `820px` 是照英文文档尺度定的（约 80 字符）。中文按 14px 算一行约 58 字，
 *    偏长 —— 那是 **#1023 第 2 步**（中文行宽重算 + 纸面）要处理的，本 PR 不动。
 *
 * ## ⚠️ 安全（2026-11-23 变更）
   *
   * 原来这里**不清洗**（理由：渲染的是用户自己指定的本地文件）。
   * 现在走 `renderBubbleMarkdown`，它有**两道闸**（原始 HTML 一律转义 + 协议白名单），
   * 详见那个文件的头注释。代价：文档里嵌的原始 HTML（如 `<details>`）现在显示成文字
   * —— 煊 2026-11-23 拍板接受。
   */
  import { renderBubbleMarkdown } from "$lib/markdown/render-bubble";
  import { attachMermaidFigures } from "$lib/markdown/mermaid-figure";
  import { mermaidFigureLabels } from "$lib/markdown/figure-labels";
  import { attachFileCards, attachImageFallback, disposeFileCards } from "$lib/markdown/img-fallback";
  import { getFigurePrefs } from "$lib/appearance/figure-prefs.svelte";
  import { t } from "$lib/i18n/index.svelte";
  /**
   * ⚠️ 图卡片 / 失效占位的**样式**都在 `bubble.css`（`.lg-figure*` / `.lg-broken*`，
   * 以及 `.hljs-*` 的着色）—— 那些规则的作者是聊天气泡，但它们描述的是
   * 「一张图卡片长什么样」，跟放在哪个容器里无关。**不复制一份**（复制必然漂）。
   */
  import "$lib/markdown/bubble.css";
  import SelectionToolbar from "$lib/components/SelectionToolbar.svelte";
  import { quoteIntoInput } from "$lib/chat/insert";
  import { copyText } from "$lib/ui/clipboard";
  import { toolbarAt } from "$lib/document/html";

  let { source }: { source: string } = $props();

  const figurePrefs = getFigurePrefs();

  /**
   * 渲染结果。
   *
   * ⚠️ `askButtons: false` —— 文档里**不出选项按钮**：这里没有输入框，
   * 点了发不出去。文案仍然完整显示，只是不再是个按钮。
   */
  const html = $derived(
    !source ? "" : renderBubbleMarkdown(source, { withHighlight: true, askButtons: false }),
  );

  /**
   * Svelte action：`{@html}` 挂上之后的增强。
   *
   * ⚠️ **必须实现 `update`**：`{@html}` 更新时 Svelte 换掉 innerHTML 但**复用
   * 同一个元素**，而 `update` 只在参数变化时才调 —— 不实现的话，新渲染出来的
   * `[data-mermaid]` / `[data-file-card]` 占位永远换不成真东西
   * （症状：「先打开的那份有图，后来换的那份没有」，极难查）。
   */
  function enhance(node: HTMLElement, _html: string) {
    const imgFallback = attachImageFallback(node, () => ({
      label: t().editor.imgBroken,
      title: t().editor.imgFailed,
    }));

    /**
     * ⚠️ 图解的 `mode` 在**挂载时读一次**（同 `MarkdownBody`）：它只决定初始
     * 展开状态，之后用户单条展开 / 收起是那条内容自己的事，不回写偏好。
     *
     * ⚠️ 这里**不调** `figurePrefs.load()` —— 它走 `readPreferences`，而这个页面
     * 是 http 环境、那条命令没有端点（会 400）。`load()` 自己会 catch 并保留默认值，
     * 所以更没必要为了一次注定失败的请求去打一发。
     * ⇒ viewer 里永远是**默认模式**（expanded）；这是知道的取舍，不是漏接。
     */
    const figures = attachMermaidFigures(node, {
      mode: figurePrefs.value.figureMode,
      labels: mermaidFigureLabels(),
    });

    const run = () => {
      /**
       * ⚠️ `false` = 卡片**不可点**（这个页面没有 ipc 能去打开文件）。
       * 判据跟 `MarkdownBody` 一样：「能不能点」和「挂了没挂点击处理」必须是
       * **同一个**布尔值，否则就是「看着能点但点不动」。
       */
      attachFileCards(node, false);
      imgFallback.sweep();
      /**
       * 顺序跟 `MarkdownBody` 一致：先换卡片、再扫图片失效、图解最后
       * （它会把 `[data-mermaid]` 占位换成卡片）。每一步都幂等。
       */
      figures.sweep();
    };
    run();

    return {
      update: run,
      destroy: () => {
        imgFallback.dispose();
        /** 附件卡是 `mount()` 出来的，必须有人收尾（否则纯泄漏）。 */
        disposeFileCards(node);
        figures.dispose();
      },
    };
  }

  /* ══════════════════════════════════════════════════════════
     ⭐ 划词工具栏（引用 / 复制）—— 2026-11-26

     跟聊天（#716）、HTML 报告（#239）**同一个组件、同一条插入路径**：
     `SelectionToolbar` + `quoteIntoInput`。md 是普通 DOM，不用走 iframe 那条
     `postMessage` 桥（`document/html.ts`）—— 直接 `window.getSelection()`。
     ⇒ 全应用仍然只有一份「怎么插进输入框」的判据（`chat/insert.ts` 头部写着为什么）。

     ⚠️ **工具栏必须挂在 `.scroll` 外面**（`.md-wrap` 上），不能放进滚动容器：
     `position: absolute` 放进 `overflow: auto` 会跟着内容滚走。聊天那边
     `.msgs-wrap` 的注释里写死过同一个坑（浮层要贴谁，就 relative 到谁）。

     ⚠️ 落点算法**不在这里** —— 复用 `document/html.ts` 的 `toolbarAt()`
     （纯函数，`html.test.ts` 里 8 条盖着）：横向夹住、上方不够翻到下方、量不到贴顶。
     在这里再手写一份就是第二个真相源。
  */
  let wrapEl = $state<HTMLElement | null>(null);
  let scrollEl = $state<HTMLElement | null>(null);
  /** 选中的文本 + 工具栏落点（相对 `.md-wrap`）；`null` = 不显示 */
  let sel = $state<{ text: string; x: number; y: number; below: boolean } | null>(null);
  let feedback = $state<"copied" | "copyFailed" | null>(null);
  /**
   * 引用了但**输入框不在**（外部窗口 `ViewerApp` 没有聊天区 ⇒ 句柄为 `null`）。
   * ⚠️ 必须说出来 —— 点了「引用」什么都没发生，比按钮不存在更让人困惑。
   */
  let noInput = $state(false);
  let feedbackTimer: ReturnType<typeof setTimeout> | undefined;

  function resetSel(): void {
    sel = null;
    noInput = false;
  }

  /**
   * 松手时判一次「选中的是正文吗」。
   *
   * 三条判据跟聊天一致：选区**整个落在正文里**、有非空白文本、跟可视区有交集。
   * 第三条防的是「键盘 / 程序把选区扩到视口外」—— 那时工具栏会被推到边界外
   * 裁掉，宁可不弹也不浮一个半截的。
   */
  function onPointerUp(): void {
    const host = scrollEl;
    const wrap = wrapEl;
    if (!host || !wrap) return;
    const s = window.getSelection();
    if (!s || s.rangeCount === 0) return resetSel();
    const range = s.getRangeAt(0);
    if (!host.contains(range.commonAncestorContainer)) return resetSel();
    const text = s.toString();
    if (!text.trim()) return resetSel();

    const rect = range.getBoundingClientRect();
    const base = wrap.getBoundingClientRect();
    if (rect.bottom < base.top || rect.top > base.bottom) return resetSel();

    feedback = null;
    sel = {
      text,
      ...toolbarAt(
        {
          left: rect.left - base.left,
          top: rect.top - base.top,
          width: rect.width,
          height: rect.height,
        },
        base.width,
      ),
    };
  }

  /** 引用进输入框。**没插进去就说为什么**（`quoteIntoInput` 返回 `false` 的两种含义见 insert.ts）。 */
  function quote(): void {
    const s = sel;
    if (!s) return;
    if (quoteIntoInput(s.text)) {
      resetSel();
      return;
    }
    noInput = true;
  }

  /** 复制：走 `clipboard.ts` 的三层兜底，**成功才说成功**。 */
  async function copy(): Promise<void> {
    const s = sel;
    if (!s) return;
    const r = await copyText(s.text);
    feedback = r.ok ? "copied" : "copyFailed";
    clearTimeout(feedbackTimer);
    feedbackTimer = setTimeout(() => (feedback = null), 1500);
  }

  /** 点工具栏以外的地方 ⇒ 收起（工具栏自己靠 `closest` 排除） */
  function onWindowPointerDown(e: PointerEvent): void {
    if (!sel) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest?.('[data-testid="selection-toolbar"]')) return;
    resetSel();
  }

  /**
   * 正文区的两个监听器 + 全局那一个。
   *
   * ⚠️ 走 `addEventListener` 不用模板属性：`.scroll` 在这里只是**监听者**
   * （看孩子被选中），不是交互控件 —— 写成模板属性会招一条 a11y 警告
   * （"div with a handler must have a role"），给它捏个 `role` 反而是骗屏幕阅读器。
   */
  $effect(() => {
    const el = scrollEl;
    if (!el) return;
    const onScroll = () => resetSel();
    el.addEventListener("pointerup", onPointerUp);
    el.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("pointerdown", onWindowPointerDown);
    return () => {
      el.removeEventListener("pointerup", onPointerUp);
      el.removeEventListener("scroll", onScroll);
      window.removeEventListener("pointerdown", onWindowPointerDown);
      clearTimeout(feedbackTimer);
    };
  });
</script>

<!--
  ⚠️ `.scroll` 是**唯一的滚动容器**（见脚本头部 ①）：`article` 让它长到全高，
     多出来的由这一层滚。不加它 = 内容被 `.docapp` 的 `overflow:hidden` 剪掉。
  ⚠️ `.md-wrap` 是**划词工具栏的定位上下文**（2026-11-26）：`.scroll` 是
     `overflow: auto`，浮层放进去会跟着内容滚走 ⇒ 必须挂在外层。
  ⚠️ 两个 class 各有分工：
  · `.md`     = 文档尺度的排版（本组件 `<style>` 里：820px / 大标题 / 40px 边距）
  · `.md-doc` = 让 `bubble.css` 里的 `.hljs-*` 着色认得出这里
                （那边写的是 `:is(.md-body, .md-doc) .hljs-keyword`）
  ⚠️ `{@html}` 的内容必须经 `renderBubbleMarkdown`（见脚本头部「安全」）。
-->
<div class="md-wrap" bind:this={wrapEl}>
  <div class="scroll" bind:this={scrollEl} data-testid="markdown-scroll">
    <article class="md md-doc" use:enhance={html}>{@html html}</article>
  </div>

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

  {#if noInput}
    <!-- 引用了但输入框不在（必须说，否则像按钮坏了） -->
    <p class="status" data-testid="markdown-no-input">{t().dock.docApp.noInput}</p>
  {/if}
</div>

<style>
  /*
   * ⭐ 外层（2026-11-26 划词）：**工具栏的定位上下文**。
   *   `.scroll` 是 `overflow: auto`，`position: absolute` 的浮层放进去会跟着内容滚走
   *   —— 聊天那边 `.msgs-wrap` 踩过同一个坑（浮层要贴谁，就 relative 到谁）。
   */
  .md-wrap {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  /*
   * ⭐ 滚动容器（2026-11-26）。`min-height: 0` 不能省 —— flex 子项的默认
   * `min-height: auto` 会让它撑到内容高度，滚动条永远不出现（「加了 overflow 却没反应」）。
   */
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  /*
   * 「聊天输入框还没准备好」—— 引用了但没插进去。浮在底部，不占排版。
   */
  .status {
    position: absolute;
    left: 50%;
    bottom: var(--sp-3);
    transform: translateX(-50%);
    margin: 0;
    padding: var(--sp-1) var(--sp-3);
    border-radius: var(--r-sm);
    background: var(--popover);
    border: 1px solid var(--border);
    box-shadow: var(--shadow-pop);
    font-size: var(--fs-meta);
    color: var(--text-3);
    white-space: nowrap;
  }

  /* 前缀 md- 避免撞车；颜色走 token */
  .md {
    max-width: 820px;
    margin: 0 auto;
    padding: var(--sp-6) var(--sp-5) calc(var(--sp-6) * 2);
    color: var(--text-1);
    /* ⚠️ 跟聊天气泡读**同一对 token**（原来是硬写 15px / 1.78，比聊天高 19%） */
    font-size: var(--fs-body);
    line-height: var(--lh-body);
    word-wrap: break-word;
  }

  .md :global(h1) {
    font-size: 26px;
    font-weight: 650;
    margin: 32px 0 16px;
    padding-bottom: 8px;
    border-bottom: 1px solid var(--border-soft);
  }
  .md :global(h2) {
    font-size: 21px;
    font-weight: 620;
    margin: 28px 0 12px;
  }
  .md :global(h3) {
    font-size: 17px;
    font-weight: 600;
    margin: 22px 0 10px;
  }
  .md :global(h1:first-child),
  .md :global(h2:first-child) {
    margin-top: 0;
  }

  .md :global(p) {
    margin: 0 0 14px;
  }
  .md :global(ul),
  .md :global(ol) {
    margin: 0 0 14px;
    padding-left: 26px;
  }
  .md :global(li) {
    margin: 4px 0;
  }

  /*
   * ⚠️ **背景色不能用 `--sunken`**（2026-11-26 煊实测「代码块样式没了」）——
   * 右栏文档 app 的面板本身就是 `var(--sunken)`（`DockPane.svelte` 的 `.panel`），
   * 块也 `--sunken` ⇒ **底和块差 0**（实测两边都是 `rgb(240,240,243)`），
   * 只剩一根 1px 边框，看起来就是「没样式」。
   * 现在的口径跟聊天完全一致：`.md-body pre` 也是 `--pane-2`（浮起一档）。
   */
  .md :global(code) {
    font-family: ui-monospace, Menlo, monospace;
    font-size: 13px;
    /*
     * ⚠️ **行内 code 不能直接抄聊天那行**（`--sunken` 底 + `--border-soft` 边）：
     * 那个组合只在聊天的消息区里成立（卡片浮在 `--sunken` 上方）。文档面板本身
     * 就是 `--sunken` ⇒ 实测底色差 **0/255**、边框差 **3/255**，等于没样式。
     * ⇒ 下沉更深一档（`--sunken-2`）+ 描边用默认档（`--border`）：
     *   亮色底差 5、边差 14；暗色底差 3、边差 19 —— 暗色靠边、亮色靠边+底。
     * （行内 code 不“浮起”：嵌在正文里浮起会变成一堆小白块，比看不见还碎。）
     */
    background: var(--sunken-2);
    border: 1px solid var(--border);
    padding: 2px 5px;
    border-radius: 4px;
  }
  .md :global(pre) {
    background: var(--pane-2);
    border: 1px solid var(--border-soft);
    border-radius: 8px;
    padding: 14px 16px;
    overflow-x: auto;
    margin: 0 0 16px;
  }
  .md :global(pre code) {
    background: none;
    padding: 0;
    border: none;
    font-size: 12.5px;
    line-height: 1.6;
  }

  .md :global(blockquote) {
    margin: 0 0 14px;
    padding: 2px 0 2px 16px;
    border-left: 3px solid var(--border-strong);
    color: var(--text-2);
  }

  /*
   * ⚠️ 表格也踩了同一个色（原为 `--sunken` ⇒ 表头跟面板同色）：
   * 单元格线原为 `--border-soft`(#ededf0)，面板 #f0f0f3 ⇒ 差 3/255，看不见。
   * ⇒ 表头浮起一档（`--pane-2`），格线用**默认档** `--border`（四档里语义就是
   *   「默认描边」，`--border-soft` 是最弱档，用在这个底上等于没有）。
   */
  .md :global(table) {
    border-collapse: collapse;
    margin: 0 0 16px;
    font-size: 13.5px;
  }
  .md :global(th),
  .md :global(td) {
    border: 1px solid var(--border);
    padding: 7px 12px;
    text-align: left;
  }
  .md :global(th) {
    background: var(--pane-2);
    font-weight: 600;
  }

  .md :global(img) {
    max-width: 100%;
    border-radius: 6px;
  }

  .md :global(a) {
    color: var(--primary);
    text-decoration: none;
  }
  .md :global(a:hover) {
    text-decoration: underline;
  }

  .md :global(hr) {
    border: none;
    border-top: 1px solid var(--border-soft);
    margin: 28px 0;
  }
</style>
