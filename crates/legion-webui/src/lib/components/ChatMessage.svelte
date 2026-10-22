<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";
  import { renderBubbleMarkdown } from "$lib/markdown/render-bubble";
  import {
    attachImageFallback,
    attachFileCards,
    attachCardClick,
  } from "$lib/markdown/img-fallback";
  import { attachCardPreview } from "$lib/markdown/card-preview";
  import { ipc } from "$lib/ipc";
  // ⭐ md 渲染样式层（唯一事实源）—— 想改气泡里 md 的样子只改这个文件
  import "$lib/markdown/bubble.css";

  let {
    message,
    /** 对方（assistant）的头像文字；缺省 "AI" */
    peerAvatar = "AI",
  }: { message: ChatMessage; peerAvatar?: string } = $props();

  /** 自己（user）靠右，对方（assistant）靠左 */
  const isUser = $derived(message.role === "user");

  /** 正在吐字（这条消息每帧都在变） */
  const isStreaming = $derived(message.status === "streaming");

  /**
   * ⭐⭐ 性能：**流式期间不渲染 markdown**（2026-10-22 实测数据驱动）。
   *
   * ## 为什么（实测，不是猜）
   *
   * | 操作 ×60 帧 | 耗时 |
   * |---|---|
   * | `{@html}` 全量替换（1638 字符 DOM） | **12.9 ms** |
   * | `textContent` 全量 | 0.4 ms |
   * | → **32 倍差距** |
   *
   * 而 `marked.parse` 本身只占 0.32 ms/帧（860 字），**不是瓶颈**。
   * 真正的成本在 `{@html}`：content 每变一次，整棵子树就**销毁重建**一遍
   * （还要连带 CSS 重算 + 布局重排 + 图片重新解码）。
   *
   * ⇒ **流式期间用纯文本**（走 textContent，绕开 DOM 重建），
   *   **定稿后**（`status = "done"`）才渲染一次 markdown。
   *
   * ## 为什么把判据放进 `$derived` 里而不是渲染时的 `{#if}`
   *
   * `$derived` 是**惰性**的：流式期间这个表达式求值为 `""`，
   * `renderBubbleMarkdown` **根本不会被调用** ⇒ 连 marked 的那 0.3ms 也省掉。
   * 放进 `{#if}` 里就晚了 —— 那是先算再有条件地用。
   *
   * 同源结论：ides 那边「流式跳过 highlight.js」是同一个思路（skill #1229 记过）。
   *
   * ⚠️ 代价：流式期间用户看到的是**原始 md 源码**（`**粗体**` 带星号）。
   *    这是「正在生成」的短暂状态，定稿立刻变正常。
   *    但 `\` + 换行必须处理掉 —— 那是**看不见的语法**，见 `streamText`。
   */
  const bodyHtml = $derived(
    isStreaming || !message.content ? "" : renderBubbleMarkdown(message.content)
  );

  /**
   * 流式期间显示的纯文本。
   *
   * ⚠️ 只处理一件 md 语法：**硬换行**（`\` + 换行 → 换行）。
   *
   * 理由：`\` 是 CommonMark 的换行标记，它**不该被看见**（用户会当成打错了字）；
   * 而 `**`、`` ` `` 这些是**自解释**的 —— 人一眼能认出"这是 md 语法，还没渲染完"。
   * ⇒ 只抹掉「会让人困惑的」那一个，不做半吊子渲染（半吊子渲染比不渲染更容易出错）。
   */
  const streamText = $derived(message.content ? message.content.replace(/\\\n/g, "\n") : "");

  /**
   * Svelte action：给渲染出来的 md 容器挂「图片失效自动换占位」。
   *
   * 用 action 而不是 `$effect` + `bind:this`：这段逻辑要跟着**元素的生命周期**走
   * （元素在 `{:else}` 分支里，流式→定稿时会重建），action 的 `destroy` 天然对齐。
   */
  /**
   * Svelte action：md 渲染后的**两处增强**（都在 DOM 挂载后做）。
   *
   *  ⚠️ 顺序**不能颠倒**：
   *   1. `attachFileCards` —— 把 `<span data-file-card>` 占位换成真卡片
   *   2. `attachImageFallback` —— 给 `<img>` 挂失效兜底（卡片里没有 img，互不干扰，
   *      但先换卡片能少扫一遍，也避免将来卡片里真放了 img 时顺序出错）
   */
  function enhanceBubble(node: HTMLElement, _html: string) {
    /**
     * ⚠️ 监听**只挂一次**（这次 action 的生命周期内）。
     *
     * 不要在 `update` 里重新调 `attachImageFallback` —— 每次调用都创建**新闭包**，
     * 函数引用不同 ⇒ 浏览器**不会去重** ⇒ 监听越积越多（每更新一次多一个）。
     */
    const imgFallback = attachImageFallback(node, () => ({
      label: t().editor.imgBroken,
      title: t().editor.imgFailed,
    }));

    /**
     * 点卡片 ⇒ 用**系统默认程序**打开。
     *
     * ⚠️ 打开失败必须让用户看见 —— 点了没反应会被当成「卡了」。
     * （路径不存在时 Rust 侧会返回错误，这里把它冒出来）
     */
    const cardClick = attachCardClick(node, async (path) => {
      try {
        await ipc.call("openWithDefault", { path });
      } catch (e) {
        console.error("[openWithDefault]", e);
        // 用原生 alert 是**下策**，但比静默失败好；
        // 等平台的 toast 组件就位后换成它（这里先保证"看得见"）
        alert(`${t().editor.openFailed}\n\n${path}`);
      }
    });

    /** 悬停图片卡片 ⇒ 弹大图预览 */
    const cardPreview = attachCardPreview(node);

    const run = () => {
      attachFileCards(node);
      imgFallback.sweep(); // 新渲染出来的图还没被检查过
    };
    run();

    /**
     * ⚠️ **必须实现 update**（2026-10-22 想到才补的）。
     *
     * `{@html}` 更新时 Svelte 会**换掉 innerHTML 但复用同一个元素** ——
     * 而 action 的 `update` **只在参数变化时**才调用。
     * 不给参数的话，新渲染出的 `[data-file-card]` 占位永远不会被换成卡片
     * （现象：「有的消息有卡片，后来更新过的消息没有」，极难查）。
     *
     * ⇒ 把 bodyHtml 当参数传进来，内容一变 update 就重跑。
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

<!-- 左右分流：自己（user）靠右，对方（assistant）靠左 -->
<div class="row" data-role={message.role} data-status={message.status}>
  <span class="av" aria-hidden="true">{isUser ? t().chat.me : peerAvatar}</span>

  <div class="bubble">
    <!-- ⚠️ 变量名避开 `t` —— 别遮蔽 i18n 的 `t`（曾经踩过：`as t` 后 `t()` 就炸了）-->
    {#each message.toolCalls as tc (tc.name + tc.args)}
      <div class="tool" data-tool-status={tc.status}>
        <span class="tool-name">⚙ {tc.name}</span>
        <code class="tool-args">{tc.args}</code>
        {#if tc.result}
          <span class="tool-result">→ {tc.result}</span>
        {:else}
          <span class="tool-running">{t().chat.toolRunning}</span>
        {/if}
      </div>
    {/each}

    {#if message.content}
      <!--
        ⭐ 流式 / 定稿分两路渲染（性能，见 script 里 `bodyHtml` 的实测数据）：
          · streaming ⇒ 纯文本（textContent 更新，绕开 DOM 重建，便宜 32 倍）
          · done      ⇒ markdown（每帧不再变，只渲染这一次）

        ⚠️ 定稿那路用 `{@html}` —— 内容经过 `renderBubbleMarkdown`
           （丢原始 HTML + 过滤危险协议）。assistant 的内容是**不可信输入**
           （agent 可能读过网页 / 别人的 README），见那个文件的头部注释。
      -->
      {#if isStreaming}
        <div class="body stream-body">{streamText}<span class="caret"></span></div>
      {:else}
        <!-- `use:` 的参数传 bodyHtml —— 内容变化时 action 的 update 才会跑（见脚本注释） -->
        <div class="body md-body" use:enhanceBubble={bodyHtml}>{@html bodyHtml}</div>
      {/if}
    {:else if message.status === "streaming" && message.toolCalls.length === 0}
      <p class="body pending"><span class="caret"></span></p>
    {/if}

    {#if message.status === "error"}
      <p class="err">✕ {message.error}</p>
    {/if}
  </div>
</div>

<style>
  /* ---- 行：左右分流 ---- */
  .row {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    width: 100%;
  }

  /* 自己：靠右（头像也跟着翻到右边） */
  .row[data-role="user"] {
    flex-direction: row-reverse;
  }

  /* ---- 头像 ---- */
  .av {
    flex: 0 0 var(--sz-avatar-sm);
    width: var(--sz-avatar-sm);
    height: var(--sz-avatar-sm);
    border-radius: 8px;
    display: grid;
    place-items: center;
    font-size: var(--fs-meta);
    background: var(--hover);
    color: var(--text-2);
    user-select: none;
  }

  .row[data-role="user"] .av {
    background: var(--accent-hi);
    color: var(--accent);
  }

  /* ---- 气泡 ---- */
  .bubble {
    max-width: 76%;
    padding: 8px 12px;
    border-radius: var(--r-bubble);
    font-size: var(--fs-body);
    line-height: var(--lh-body);
    overflow-wrap: anywhere;
    /* 对方：深底，左上角切平 */
    background: var(--pane-2);
    border: 1px solid var(--border-soft);
    border-top-left-radius: 5px;
    color: var(--text-1);
  }

  .row[data-role="user"] .bubble {
    /* 自己：暖色浅底，右上角切平 */
    background: var(--accent-soft);
    border-color: var(--accent-line);
    border-top-left-radius: var(--r-bubble);
    border-top-right-radius: 5px;
    color: var(--accent-text);
  }

  .row[data-status="error"] .bubble {
    background: var(--danger-bg);
    border-color: var(--danger-line);
    color: var(--danger);
  }

  .body {
    margin: 0;
    min-width: 0;
  }

  /**
   * 流式那路是**纯文本** ⇒ 必须 pre-wrap，用户看到的换行才保得住。
   *
   * ⚠️ 只给这一路 —— 渲染成 md 之后（`.md-body`）必须 `normal`，
   * 否则 marked 输出里段落间的 `\n` 会被当换行渲染，段落间隙翻倍（实测踩过）。
   * （`.md-body` 的规则在 `$lib/markdown/bubble.css`）
   */
  .stream-body {
    white-space: pre-wrap;
  }

  /**
   * ⚠️ `md-body` 的样式**搬到 `$lib/markdown/bubble.css`** 了（唯一事实源）。
   *
   * 原因：Svelte 的 scoped CSS 管不到 `{@html}` 注入的节点，只能用 `:global()`；
   * 攒在组件里既难读也**没法给别处复用**（笔记预览、文档都会要）。
   * 抽成独立 css 后：一处定义、前缀 `.md-body` 限定范围、想改只改那一个文件。
   */

  .pending {
    min-height: 1.2em;
  }

  /* 流式光标：纯 CSS 动画（终态不带，只有 streaming 才闪） */
  .caret {
    display: inline-block;
    width: 0.5em;
    height: 1em;
    margin-left: 2px;
    vertical-align: text-bottom;
    background: var(--ok);
    animation: blink 1s steps(2) infinite;
  }

  @keyframes blink {
    50% {
      opacity: 0;
    }
  }

  /* ---- 工具调用块 ---- */
  .tool {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: baseline;
    margin-bottom: 6px;
    padding: 5px 8px;
    background: var(--tool-bg);
    border: 1px solid var(--border-soft);
    border-radius: var(--r-sm);
    font-size: var(--fs-meta);
    line-height: var(--lh-tight);
  }

  .tool-name {
    color: var(--accent-text);
    font-weight: var(--fw-medium);
  }

  .tool-args {
    color: var(--text-3);
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
  }

  .tool-result {
    color: var(--ok);
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
  }

  .tool-running {
    color: var(--text-4);
  }

  .err {
    margin: 5px 0 0;
    color: var(--danger);
    font-size: var(--fs-meta);
  }
</style>
