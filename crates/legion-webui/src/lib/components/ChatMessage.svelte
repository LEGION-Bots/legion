<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";
  // ⭐ md 渲染 + 增强的唯一出口（跟笔记共用）—— 见 MarkdownBody.svelte 的头部注释
  import MarkdownBody from "./MarkdownBody.svelte";

  let {
    message,
    /** 对方（assistant）的头像文字；缺省 "AI" */
    peerAvatar = "AI",
  }: { message: ChatMessage; peerAvatar?: string } = $props();

  /** 自己（user）靠右，对方（assistant）靠左 */
  const isUser = $derived(message.role === "user");

  /**
   * 这条消息里**有没有正文**。
   *
   * 用途只有一个：决定 thinking 块要不要折叠。
   * （煊 2026-10-22：「有正文 ⇒ 可折叠省空间；没正文 ⇒ 必须展开，它就是内容」）
   */
  const hasText = $derived(message.parts.some((p) => p.kind === "text"));

  /*
   * 渲染 / 增强 / 流式性能**全部交给 `MarkdownBody`** —— 那是唯一出口。
   * 这里只管「一段一段怎么排」（气泡外壳、头像、part 之间怎么放）。
   *
   * ⚠️ 别在这个组件里重新实现渲染逻辑：笔记那边用的是同一个 `MarkdownBody`，
   *    一旦分叉就是「同一个东西两处长得不一样」（2026-10-22 已经踩过一次）。
   *
   * ⭐ **按 `parts[]` 顺序渲染**，不要按 kind 分组：
   *    分组会把「正文 → 工具 → 正文」压成「工具 → 正文正文」，
   *    顺序一错，用户看到的因果链就是假的。
   */
</script>

<!-- 左右分流：自己（user）靠右，对方（assistant）靠左 -->
<div class="row" data-role={message.role} data-status={message.status}>
  <span class="av" aria-hidden="true">{isUser ? t().chat.me : peerAvatar}</span>

  <div class="bubble">
    {#each message.parts as p, i (i)}
      {#if p.kind === "tool"}
        <!--
          ⚠️ 变量名避开 `t` —— 别遮蔽 i18n 的 `t`（曾经踩过：`as t` 后 `t()` 就炸了）
          key 用 callId：同名同参数的两个并发调用，name+args 会撞
        -->
        <div class="tool" data-tool-status={p.status}>
          <span class="tool-name">⚙ {p.name}</span>
          <code class="tool-args">{p.args}</code>
          {#if p.status === "running"}
            <span class="tool-running">{t().chat.toolRunning}</span>
          {:else if p.status === "error"}
            <span class="tool-error">✕ {p.detail || t().chat.toolFailed}</span>
          {:else if p.result}
            <span class="tool-result">→ {p.result}</span>
          {/if}
        </div>
      {:else if p.kind === "thinking"}
        <!--
          思维链：灰、斜、可折叠。
          ⭐ 用原生 `<details>` 而不是自己写开关 —— `open` 只在**挂载时**生效，
             正好就是「初始状态」语义：流式挂载（hasText 还是 false）⇒ 展开；
             历史消息挂载（已有正文）⇒ 折叠。不需要额外状态。
          ⚠️ 别把它折进正文里当附属：LLM 只思考不回答是常态，
             那种情况下这个块**就是全部内容**，折了等于什么都不显示。
        -->
        <details class="thinking" open={!hasText}>
          <summary class="thinking-head">{t().chat.thinking}</summary>
          <div class="thinking-body">{p.text}</div>
        </details>
      {:else}
        <!--
          ⭐ 渲染全交给 `MarkdownBody`（跟笔记同一个组件）：
            · 流式 ⇒ 纯文本（绕开 DOM 重建，实测便宜 32 倍）
            · 定稿 ⇒ markdown + 附件卡片化 + 图片失效占位
            · 安全 ⇒ 丢原始 HTML + 协议白名单（assistant 内容是不可信输入）

          ⚠️ `streaming` 用 **part 自己的 status**，不是消息的 ——
             一条消息里前一段早写完了、后一段还在流，用消息级别的会两段都当流式。
        -->
        <MarkdownBody source={p.text} streaming={p.status === "streaming"} class="body">
          {#snippet tail()}
            <span class="caret"></span>
          {/snippet}
        </MarkdownBody>
      {/if}
    {/each}

    {#if message.status === "streaming" && message.parts.length === 0}
      <!-- 空消息占位：还没有任何 part（刚 start、一个字都没吐）-->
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

  /* 气泡这层只管间距 —— 渲染细节（md 排版 / 卡片 / 失效占位 / 流式 pre-wrap）
     全在 `MarkdownBody.svelte` + `$lib/markdown/bubble.css`，这里一概不碰。 */
  .body {
    margin: 0;
    min-width: 0;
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

  /* ---- 思维链块 ---- */
  .thinking {
    margin-bottom: var(--sp-2);
    padding: var(--sp-1) var(--sp-2);
    border-radius: var(--r-sm);
    /* 虚线 = 「这不是结论，是过程」；跟工具的实线分开 */
    border: 1px dashed var(--border-soft);
    background: transparent;
    font-size: var(--fs-meta);
    line-height: var(--lh-tight);
  }

  .thinking-head {
    cursor: pointer;
    color: var(--text-3);
    user-select: none;
    list-style: none;
  }

  /* 自己画箭头（原生 marker 在不同浏览器里长得不一样） */
  .thinking-head::before {
    content: "▸";
    display: inline-block;
    margin-right: var(--sp-1);
    transition: transform 0.12s;
  }

  .thinking[open] > .thinking-head::before {
    transform: rotate(90deg);
  }

  .thinking-body {
    margin-top: var(--sp-1);
    padding-left: var(--sp-3);
    color: var(--text-3);
    font-style: italic;
    white-space: pre-wrap;
    /* 长思维链会很长 —— 给个上限，别把整屏撑爆 */
    max-height: 240px;
    overflow-y: auto;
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

  .tool-error {
    color: var(--danger);
  }

  /* ⚠️ part 之间的间距**由每个块自己带**（.tool / .thinking 各有 margin-bottom），
     不再加一条 `.bubble > * { margin-bottom }` —— 两条会叠起来，
     而且「谁带间距」有两个事实源，改一处就错位。 */

  .err {
    margin: 5px 0 0;
    color: var(--danger);
    font-size: var(--fs-meta);
  }
</style>
