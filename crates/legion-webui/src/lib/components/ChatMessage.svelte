<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";

  let {
    message,
    /** 对方（assistant）的头像文字；缺省 "AI" */
    peerAvatar = "AI",
  }: { message: ChatMessage; peerAvatar?: string } = $props();

  /** 自己（user）靠右，对方（assistant）靠左 */
  const isUser = $derived(message.role === "user");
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
      <p class="body">{message.content}{#if message.status === "streaming"}<span
            class="caret"
          ></span>{/if}</p>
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
