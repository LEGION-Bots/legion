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

  /** 正在吐字（这条消息每帧都在变） */
  const isStreaming = $derived(message.status === "streaming");

  /*
   * 渲染 / 增强 / 流式性能**全部交给 `MarkdownBody`** —— 那是唯一出口。
   * 这里只管「气泡长什么样」（头像、左右分流、气泡底色）。
   *
   * ⚠️ 别在这个组件里重新实现渲染逻辑：笔记那边用的是同一个 `MarkdownBody`，
   *    一旦分叉就是「同一个东西两处长得不一样」（2026-10-22 已经踩过一次）。
   */
</script>

<!-- 左右分流：自己（user）靠右，对方（assistant）靠左 -->
<div class="row" data-role={message.role} data-status={message.status}>
  <span class="av" aria-hidden="true">{isUser ? t().chat.me : peerAvatar}</span>

  <div class="bubble">
    <!-- ⚠️ 变量名避开 `t` —— 别遮蔽 i18n 的 `t`（曾经踩过：`as t` 后 `t()` 就炸了）-->
    <!-- key 用 callId：同名同参数的两个并发调用，name+args 会撞（都是唯一凭据的替代品） -->
    {#each message.toolCalls as tc (tc.callId)}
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
        ⭐ 渲染全交给 `MarkdownBody`（跟笔记同一个组件）：
          · 流式 ⇒ 纯文本（绕开 DOM 重建，实测便宜 32 倍）
          · 定稿 ⇒ markdown + 附件卡片化 + 图片失效占位
          · 安全 ⇒ 丢原始 HTML + 协议白名单（assistant 内容是不可信输入）

        气泡这层只用 `class="body"` 给点间距，**渲染细节一概不碰**。
      -->
      <MarkdownBody source={message.content} streaming={isStreaming} class="body">
        {#snippet tail()}
          <span class="caret"></span>
        {/snippet}
      </MarkdownBody>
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
