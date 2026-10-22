<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";
  import { renderBubbleMarkdown } from "$lib/markdown/render-bubble";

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
        <div class="body md-body">{@html bodyHtml}</div>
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
    white-space: pre-wrap;
    margin: 0;
    min-width: 0;
  }

  /**
   * ⚠️ 渲染成 md 之后要关掉 `pre-wrap`。
   *
   * 原因：marked 输出的 HTML 里段落之间带 `\n`，`pre-wrap` 会把它**当换行渲染**
   * ⇒ 段落之间多出一倍空隙（实测踩到：看着像行距莫名其妙变大了）。
   * 纯文本那路（`.stream-body`）相反 —— **必须** pre-wrap，换行才保得住。
   */
  .md-body {
    white-space: normal;
  }

  /**
   * 气泡里的 markdown —— **比文档级 markdown 紧凑得多**。
   *
   * 为什么不复用 `MarkdownView.svelte`：那是文档查看器，
   * 有 `max-width: 820px` + `padding: 40px 32px 120px` + 26px 的 h1 ——
   * 塞进气泡会撑爆。这里只要「换行 / 代码 / 列表 / 链接」这几样排版能力。
   *
   * ⚠️ `:global()` 是因为这些节点由 `{@html}` 注入，不是 Svelte 编译的。
   */
  .md-body :global(p) {
    margin: 0;
  }
  .md-body :global(p + p) {
    margin-top: 6px;
  }
  .md-body :global(br) {
    line-height: 1;
  }
  .md-body :global(ul),
  .md-body :global(ol) {
    margin: 4px 0;
    padding-left: 20px;
  }
  .md-body :global(li) {
    margin: 2px 0;
  }
  .md-body :global(code) {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: calc(var(--fs-body) - 1px);
    background: var(--sunken);
    padding: 1px 4px;
    border-radius: 4px;
  }
  .md-body :global(pre) {
    background: var(--sunken);
    border: 1px solid var(--border-subtle);
    border-radius: 6px;
    padding: 8px 10px;
    margin: 6px 0;
    overflow-x: auto;
  }
  .md-body :global(pre code) {
    background: none;
    padding: 0;
  }
  .md-body :global(blockquote) {
    margin: 6px 0;
    padding-left: 10px;
    border-left: 2px solid var(--border-strong);
    color: var(--text-2);
  }
  .md-body :global(a) {
    color: var(--accent);
    text-decoration: none;
  }
  .md-body :global(a:hover) {
    text-decoration: underline;
  }
  /* 图片（内联附件是 `![]()`）—— 气泡里矮一点，别撑爆 */
  .md-body :global(img) {
    max-width: 100%;
    height: 58px;
    vertical-align: middle;
    border-radius: 5px;
    object-fit: cover;
  }
  .md-body :global(img.lg-img-failed) {
    border: 1px dashed var(--border-strong);
  }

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
