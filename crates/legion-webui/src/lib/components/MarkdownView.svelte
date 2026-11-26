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
</script>

<!--
  ⚠️ `.scroll` 是**唯一的滚动容器**（见脚本头部 ①）：`article` 让它长到全高，
     多出来的由这一层滚。不加它 = 内容被 `.docapp` 的 `overflow:hidden` 剪掉。
  ⚠️ 两个 class 各有分工：
  · `.md`     = 文档尺度的排版（本组件 `<style>` 里：820px / 大标题 / 40px 边距）
  · `.md-doc` = 让 `bubble.css` 里的 `.hljs-*` 着色认得出这里
                （那边写的是 `:is(.md-body, .md-doc) .hljs-keyword`）
  ⚠️ `{@html}` 的内容必须经 `renderBubbleMarkdown`（见脚本头部「安全」）。
-->
<div class="scroll" data-testid="markdown-scroll">
  <article class="md md-doc" use:enhance={html}>{@html html}</article>
</div>

<style>
  /*
   * ⭐ 滚动容器（2026-11-26）。`min-height: 0` 不能省 —— flex 子项的默认
   * `min-height: auto` 会让它撑到内容高度，滚动条永远不出现（「加了 overflow 却没反应」）。
   */
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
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

  .md :global(code) {
    font-family: ui-monospace, Menlo, monospace;
    font-size: 13px;
    background: var(--sunken);
    padding: 2px 5px;
    border-radius: 4px;
  }
  .md :global(pre) {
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
    font-size: 12.5px;
    line-height: 1.6;
  }

  .md :global(blockquote) {
    margin: 0 0 14px;
    padding: 2px 0 2px 16px;
    border-left: 3px solid var(--border-strong);
    color: var(--text-2);
  }

  .md :global(table) {
    border-collapse: collapse;
    margin: 0 0 16px;
    font-size: 13.5px;
  }
  .md :global(th),
  .md :global(td) {
    border: 1px solid var(--border-soft);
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
