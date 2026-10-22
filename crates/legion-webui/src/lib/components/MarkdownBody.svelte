<script lang="ts">
  /**
   * ⭐ **Markdown 内容渲染（唯一出口）** —— 聊天气泡 / 笔记 / 将来任何「显示一段 md」的地方。
   *
   * ══════════════════════════════════════════════════════════════
   * 为什么要有这个组件（2026-10-22 煊指出）
   * ══════════════════════════════════════════════════════════════
   * 笔记原来用 `MarkdownView.svelte`（**文档查看器**）渲染，然后在 TodoDrawer 里
   * 写了一整套 `.note-item .nb :global(.md h1/h2/p/...)` 去把它压回便条尺度。
   *
   * 结果：同一个 md，两处长得不一样，而且笔记那侧**没有**聊天气泡刚做的那些增强：
   *   · 图片失效 ⇒ 浏览器破图图标（不是我们的失效占位）
   *   · 附件 ⇒ 破图，不是卡片
   *   · 点击打开 / 悬停预览 ⇒ 没有
   *
   * ⇒ 把「渲染 md 并增强」收成一处。**判据：同一个东西在两处就该长一个样。**
   *
   * 跟 `MarkdownView` 的分工（别混）：
   * | | 用谁 | 为什么 |
   * |---|---|---|
   * | 文档阅读（`legion_show` 的 md） | `MarkdownView` | 文档尺度（820px / 40px padding / 大标题） |
   * | 气泡 / 笔记（嵌在界面里的内容） | **本组件** | 内容尺度（紧凑、跟随容器） |
   *
   * ══════════════════════════════════════════════════════════════
   * 内置的三件事（调用方不用管）
   * ══════════════════════════════════════════════════════════════
   * 1. **渲染 + 安全**：走 `renderBubbleMarkdown`（丢原始 HTML token + 协议白名单）
   *    ⚠️ 别在这里绕过它直接 `marked.parse` —— 内容可能来自 agent（不可信输入）
   * 2. **DOM 增强**：附件占位换卡片 / 图片失效换占位 / 点卡片打开 / 悬停预览
   * 3. **流式性能**：`streaming` 时走纯文本（绕开 `{@html}` 的 DOM 重建，实测快 32 倍）
   *
   * 样式在 `$lib/markdown/bubble.css`（`.md-body` 前缀）—— 一处定义、处处可用。
   */
  import { renderBubbleMarkdown } from "$lib/markdown/render-bubble";
  import {
    attachImageFallback,
    attachFileCards,
    attachCardClick,
  } from "$lib/markdown/img-fallback";
  import { attachCardPreview } from "$lib/markdown/card-preview";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import "$lib/markdown/bubble.css";

  let {
    source,
    /**
     * 正在流式生成（内容每帧都在变）。
     *
     * ⭐ 这时**不渲染 markdown**，走纯文本 —— 实测依据：
     * | 操作 ×60 帧 | 耗时 |
     * |---|---|
     * | `{@html}` 全量替换（1638 字符 DOM） | 12.9 ms |
     * | `textContent` 全量 | 0.4 ms |
     * 主因不是 `marked.parse`（0.32ms/帧），是**DOM 子树销毁重建**。
     */
    streaming = false,
    /**
     * 附件卡片可交互（点击打开 / 悬停预览）。
     *
     * ⚠️ **输入框里必须是 false** —— 那里的卡片是**编辑对象**，
     * 点了要选中/移动光标，不能打开文件。本组件只给「已保存的内容」用，
     * 所以默认 true；但保留这个开关以备将来。
     */
    interactive = true,
    /** 额外的 class（调用方加自己的间距/字号调整） */
    class: klass = "",
    /**
     * 流式时的尾随内容（聊天气泡用它挂那个闪烁的光标）。
     * 不传就什么都不加（笔记等处不需要光标）。
     */
    tail,
  }: {
    source: string;
    streaming?: boolean;
    interactive?: boolean;
    class?: string;
    tail?: import("svelte").Snippet;
  } = $props();

  /**
   * 流式期间显示的纯文本。
   *
   * ⚠️ 只处理一件 md 语法：**硬换行**（`\` + 换行 → 换行）。
   * `\` 是 CommonMark 的换行标记，它**不该被看见**（用户会当成打错了字）；
   * 而 `**`、`` ` `` 这些是**自解释**的 —— 人一眼能认出"这是 md 语法，还没渲染完"。
   * ⇒ 只抹掉「会让人困惑的」那一个，不做半吊子渲染（半吊子比不渲染更容易出错）。
   */
  const streamText = $derived(source ? source.replace(/\\\n/g, "\n") : "");

  /**
   * 渲染结果。
   *
   * ⚠️ 判据放进 `$derived`（而不是渲染时才 `{#if}`）——
   * `$derived` 是**惰性**的：流式期间求值为 `""`，`renderBubbleMarkdown`
   * **根本不会被调用** ⇒ 连 marked 那 0.3ms 也省掉。
   */
  const bodyHtml = $derived(streaming || !source ? "" : renderBubbleMarkdown(source));

  /**
   * Svelte action：DOM 挂载后的增强。
   *
   * 用 action 而不是 `$effect` + `bind:this`：这段要跟着**元素生命周期**走
   * （流式→定稿时元素会重建），action 的 destroy 天然对齐。
   */
  function enhance(node: HTMLElement, _html: string) {
    /**
     * ⚠️ 监听**只挂一次**（这次 action 的生命周期内）。
     * 不要在 `update` 里重新调 —— 每次调用都创建**新闭包**，函数引用不同
     * ⇒ 浏览器**不去重** ⇒ 监听越积越多（每更新一次多一个）。
     */
    const imgFallback = attachImageFallback(node, () => ({
      label: t().editor.imgBroken,
      title: t().editor.imgFailed,
    }));

    // 交互增强（点卡片打开 / 悬停预览）—— 只有 interactive 才挂
    const cardClick = interactive
      ? attachCardClick(node, async (path) => {
          try {
            await ipc.call("openWithDefault", { path });
          } catch (e) {
            console.error("[openWithDefault]", e);
            // ⚠️ 打开失败必须让用户看见 —— 点了没反应会被当成「卡了」。
            //（原生 alert 是下策，等平台的 toast 就位后换掉）
            alert(`${t().editor.openFailed}\n\n${path}`);
          }
        })
      : { dispose: () => {} };

    const cardPreview = interactive ? attachCardPreview(node) : { dispose: () => {} };

    const run = () => {
      // 顺序：先换卡片，再扫图片失效（卡片里没有 img，互不干扰）
      attachFileCards(node);
      imgFallback.sweep();
    };
    run();

    /**
     * ⚠️ **必须实现 update**。
     *
     * `{@html}` 更新时 Svelte 换掉 innerHTML 但**复用同一个元素**，
     * 而 action 的 `update` **只在参数变化时**才调。
     * 不实现的话，新渲染出的 `[data-file-card]` 占位永远换不成卡片
     * （现象：「有的消息有卡片、后来更新过的没有」，极难查）。
     */
    return {
      update: run,
      destroy: () => {
        imgFallback.dispose();
        cardClick.dispose();
        cardPreview.dispose();
      },
    };
  }
</script>

{#if streaming}
  <!--
    流式：纯文本（`textContent` 更新，绕开 DOM 重建）
    ⚠️ `.stream-body` 必须 pre-wrap —— 换行才保得住。
       渲染成 md 之后（`.md-body`）相反必须 normal，否则段落间隙翻倍。
  -->
  <div class="md-stream {klass}">{streamText}{#if tail}{@render tail()}{/if}</div>
{:else}
  <!--
    定稿：渲染 markdown
    ⚠️ `{@html}` 的内容必须经 `renderBubbleMarkdown`（见脚本头部说明）
  -->
  <div class="md-body {klass}" use:enhance={bodyHtml}>{@html bodyHtml}</div>
{/if}

<style>
  /**
   * 流式那路的容器。
   *
   * ⚠️ `pre-wrap` 只在**这一路** —— `.md-body` 必须 `normal`
   * （marked 输出里段落间带 `\n`，pre-wrap 会把它当换行 ⇒ 段落间隙翻倍，实测踩过）。
   */
  .md-stream {
    white-space: pre-wrap;
    margin: 0;
    min-width: 0;
  }
</style>
