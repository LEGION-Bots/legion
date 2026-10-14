<script lang="ts">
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
  <span class="av" aria-hidden="true">{isUser ? "我" : peerAvatar}</span>

  <div class="bubble">
    {#each message.toolCalls as t (t.name + t.args)}
      <div class="tool" data-tool-status={t.status}>
        <span class="tool-name">⚙ {t.name}</span>
        <code class="tool-args">{t.args}</code>
        {#if t.result}
          <span class="tool-result">→ {t.result}</span>
        {:else}
          <span class="tool-running">运行中…</span>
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
    font-size: 11px;
    background: #22222b;
    color: var(--text-2);
    user-select: none;
  }

  .row[data-role="user"] .av {
    background: rgba(245, 165, 36, 0.16);
    color: var(--accent);
  }

  /* ---- 气泡 ---- */
  .bubble {
    max-width: 76%;
    padding: 8px 12px;
    border-radius: var(--r-bubble);
    font-size: var(--fs-body);
    line-height: 1.6;
    overflow-wrap: anywhere;
    /* 对方：深底，左上角切平 */
    background: var(--pane-2);
    border: 1px solid var(--border-soft);
    border-top-left-radius: 5px;
    color: var(--text-1);
  }

  .row[data-role="user"] .bubble {
    /* 自己：暖色浅底，右上角切平 */
    background: rgba(245, 165, 36, 0.13);
    border-color: rgba(245, 165, 36, 0.3);
    border-top-left-radius: var(--r-bubble);
    border-top-right-radius: 5px;
    color: var(--accent-text);
  }

  .row[data-status="error"] .bubble {
    background: #1c1416;
    border-color: rgba(224, 108, 117, 0.4);
    color: #e8b7bb;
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
    background: rgba(0, 0, 0, 0.28);
    border: 1px solid var(--border-soft);
    border-radius: var(--r-sm);
    font-size: 11px;
    line-height: 1.5;
  }

  .tool-name {
    color: #d8a657;
    font-weight: 500;
  }

  .tool-args {
    color: var(--text-3);
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 10.5px;
  }

  .tool-result {
    color: var(--ok);
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 10.5px;
  }

  .tool-running {
    color: var(--text-4);
  }

  .err {
    margin: 5px 0 0;
    color: var(--danger);
    font-size: 11.5px;
  }
</style>
