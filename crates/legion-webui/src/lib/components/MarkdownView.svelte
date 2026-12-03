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
 *    ⚠️ **2026-11-27 这个方向又反了一次**（#1023 纸面）：面板不再是 `--sunken`，
 *    纸变成了最亮那一档 ⇒ `pre` / `th` 改回**下沉**到 `--sunken`。
 *    不跟着改的话就是 0/255（纸和 `--pane-2` 同值）—— 同一类病隔一天踩第二次。
 *    具体色差读数写在 `<style>` 里 `.md :global(code)` 上方那段。
 *
 * ④ 划词引用 / 复制 —— md 是**普通 DOM**，不用走 html 那条 iframe `postMessage`
 *    桥，`window.getSelection()` 直接接。组件和插入路径都跟聊天 / html 报告同一份。
 *
 * ⚠️ **版心已从 820 收到 640**（2026-11-27，issue 1023 第 2 步做掉了）。
 *    820 是照英文文档尺度定的，中文 14px 下是 **55 字/行**（注释以前写 58，
 *    那是拿版心宽直接除 14、**漏减了 padding**）。640 ⇒ 42 字/行。
 *    同时纸面也铺了（`--doc-sheet`）—— 两件事同一个 PR，因为行宽和纸面
 *    本来就是同一件事（「这一页多宽」）。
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
  import { attachCodeCopy } from "$lib/markdown/code-copy";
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

  /**
   * @param source markdown 正文
   * @param baseDir 这份 md **所在的目录** —— 给相对路径图片当参照系。
   *
   * ⚠️ `""` = 没参照系 ⇒ 相对路径保持旧行为（不显示）。
   *    右栏 / 外部 viewer 都从 `viewer-registry` 那格传进来（那里有原件路径）。
   */
  let { source, baseDir = "" }: { source: string; baseDir?: string } = $props();

  const figurePrefs = getFigurePrefs();

  /**
   * 渲染结果。
   *
   * ⚠️ `askButtons: false` —— 文档里**不出选项按钮**：这里没有输入框，
   * 点了发不出去。文案仍然完整显示，只是不再是个按钮。
   *
   * ⚠️ `collapseInjected: false` —— **文档阅读器不折注入块**（issue #1318）。
   *
   * 折的是「模型把注入上下文续写进气泡」这个**输出故障**；而这里展示的是
   * **文件内容** —— 有人把一段注入原文引用进报告里（shi 查 #1318 时就写过
   * 11 段），那是**证据**，是用户主动要读的东西。同一份渲染器服务两个面，
   * 所以这个面必须显式关。「为了修故障顺手改了文档展示」不是小事，
   * 它会把别人报告里的证据吃掉。
   */
  const html = $derived(
    !source
      ? ""
      : renderBubbleMarkdown(source, {
          withHighlight: true,
          askButtons: false,
          collapseInjected: false,
          baseDir,
        }),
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

    /**
     * ⭐ 代码块右上角的复制按钮（2026-11-30）—— 跟气泡侧**同一个实现**。
     *
     * ⚠️ 这里是 http / viewer 环境（非安全上下文）⇒ `navigator.clipboard` 不可用，
     *    真正干活的是 `copyText` 里的 `execCommand` 兜底那一层。
     *    直接调 `navigator.clipboard.writeText` 在这个页面会**静默无效**。
     */
    const codeCopy = attachCodeCopy(node, () => ({
      copy: t().chat.copy,
      copied: t().chat.copied,
      copyFailed: t().chat.copyFailed,
    }));

    const run = () => {
      /**
       * ⚠️ `false` = 卡片**不可点**（这个页面没有 ipc 能去打开文件）。
       * 判据跟 `MarkdownBody` 一样：「能不能点」和「挂了没挂点击处理」必须是
       * **同一个**布尔值，否则就是「看着能点但点不动」。
       */
      attachFileCards(node, false);
      imgFallback.sweep();
      /** 补按钮文案（节点是渲染期生成的；`{@html}` 更新会把已设的属性冲掉） */
      codeCopy.sweep();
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
        codeCopy.dispose();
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
  · `.md`     = 文档尺度的排版（本组件 `<style>` 里：640px 版心 + 纸面 / 大标题 / 32px 边距）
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
    /*
     * ⭐ **纸宽跟容器走 + 一张纸**（2026-11-27 #1023 → 同日改）
     *
     * ## 曾经是固定版心 640，为什么取消
     *
     * 640 是按中文行宽算的（内容 592 ⇒ 42 字/行，落在舒适区），等于把
     * 「默认右栏 620 下的观感」定成上限。窄栏里没问题 —— **但宽栏里它把纸定死了**：
     * 右栏拖到 900 时纸仍是 640 居中，两侧各留 130 的空底，屏幕上是一张又窄又飘的
     * 纸，而不是一页文档。
     *
     * 用户 2026-11-27 的验收意见（原话）：「md这个页面宽度被定死了。。。
     * 我建议改成 外边距」—— 把「用固定宽度制造留白」换成「用固定外边距、宽度自适应」。
     *
     * ## 现在的形状
     *
     * 纸宽 = 容器宽 − 横向固定边距。**边距只有一处**：`DocApp.svelte` 里
     * `.stage[data-paper="1"]` 的 padding（`var(--sp-4)`）；纸自己不再有 max-width。
     * 别在这条规则里再写一份边距 —— 两个地方各管一半，调一个另一个不跟。
     *
     * ⚠️ 代价（用户已知并接受）：超宽右栏下一行字数会变多。要窄就把右栏拖窄 ——
     * 那是用户手里的宽度，不该由这里替他钉死。
     *
     * ## ⚠️ 纸用 `--doc-sheet`，不用 `--doc-paper`
     *
     * 后者是 PDF 画布的纸（深色下 #f2f2f5 偏白），而这里的字是 DOM 文本、
     * 吃 `--text-1`（深色下 #e6e6ec）⇒ **白纸白字**。两类纸的分工写在
     * `app.css` 里 `--doc-sheet` 上方。
     *
     * 纸面只有 `background` + `box-shadow` 两条 —— 跟 pdf 的 `.page`
     * （`DocViewer.svelte`）**同一个形状**：图像内容的纸和文本内容的纸长得一样，
     * 只是跟着各自的约束选颜色。
     */
    /*
     * ⚠️ **纸外不留 margin**（2026-11-27）：纸到栏边的距离**只有一处来源** ——
     * `DocApp.svelte` 里 `.stage[data-paper="1"]` 的 padding。
     *
     * 这里原来写的是 `margin: var(--sp-4) 0`（上下 16、左右 0），是个**第二份来源**：
     * 它只往上下加，所以没人注意，直到用户量出「上下比左右粗一倍多」（实测
     * 32/16/48）。上面那段注释自己写着「边距只有一处，别在这条规则里再写一份」
     * —— 而这份 margin 就是违反它的那个。
     *
     * 纸内边距跟 `PlainTextView` 的 `.wrap pre` 取同一个值（`--sp-5`）：两档都是
     * 「一页文本」，用户看到的边距该一样。
     */
    margin: 0;
    padding: var(--sp-5);
    background: var(--doc-sheet);
    box-shadow: 0 4px 18px var(--doc-shadow);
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
   * ⚠️⚠️ **纸横之后，底色方向反了**（2026-11-27 #1023）。
   *
   * 下面这条注释 11-26 写的理由是「面板底是 `--sunken`，块不能也用 `--sunken`」。
   * 现在面板不再是 `--sunken`，纸是 `--doc-sheet`（浅 #ffffff / 深 #1c1c23），
   * 那个理由**不成立** —— 而且反过来了：
   *
   * | 块 | 11-26（面板 `--sunken`） | 现在（纸 `--doc-sheet`） |
   * |---|---|---|
   * | `pre` / `th` | `--pane-2`（白，**浮起**） | `--sunken`（灰，**下沉**） |
   * | 行内 code | `--sunken-2`（沉） | `--sunken-2`（沉，反而更明显了） |
   *
   * ⚠️ 不改就是 **0/255**：纸和 `--pane-2` 同值（浅色都是 #ffffff，深色都是 #1c1c23）
   * —— 代码块和表格直接隐形，而且**不报错、不掉样式表**。
   * 这是同一类病的第三次：「样式丢了先怀疑同色消失，而不是没加载」。
   *
   * 方向为什么改成「下沉」：纸已经是**最亮**那一档（浅色 #ffffff），没有比它更亮的
   * 可浮。跟 PDF 阅读器一个道理 —— 纸上的代码块是**印上去的**，不是浮起来的卡片。
   */
  .md :global(code) {
    font-family: ui-monospace, Menlo, monospace;
    font-size: 13px;
    /*
     * ⚠️ **行内 code 不能直接抄聊天那行**（`--sunken` 底 + `--border-soft` 边）：
     * 那个组合只在聊天的消息区里成立（卡片浮在 `--sunken` 上方）。
     *
     * 现在底是纸 #ffffff（浅色）/ #1c1c23（深色），`--sunken-2` 就是**下沉**：
     *   浅色 #ebebee 对 #ffffff ⇒ 差 **20/255**；深色 #0d0d11 对 #1c1c23 ⇒ 差 **15/255**。
     * 描边仍用默认档 `--border`（浅色差 24、深色差 7）。
     * ⇒ 纸横后这档**反而变明显了**（原来对 `--sunken` 面板只差 5）—— 没动它，
     *   因为行内 code 的语义就是「嵌在正文里、不属于纸本身」。
     * （行内 code 不“浮起”：嵌在正文里浮起会变成一堆小白块，比看不见还碎。）
     */
    background: var(--sunken-2);
    border: 1px solid var(--border);
    padding: 2px 5px;
    border-radius: 4px;
  }
  .md :global(pre) {
    /* 纸上浮不起来（纸已是最亮）⇒ 下沉一档；理由见上面那段 */
    background: var(--sunken);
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
   * ⚠️ 表格跟 `pre` 同一个病、同一个方向（纸横后重新算过）：表头 `--sunken` 下沉一档、
   * 格线 `--border` 对纸 #ffffff 差 24/255（浅色）/ 7/255（深色）。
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
    background: var(--sunken);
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
