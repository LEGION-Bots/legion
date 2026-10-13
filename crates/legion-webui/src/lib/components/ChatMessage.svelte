<script lang="ts">
  import type { ChatMessage } from "$lib/chat/reducer";

  let { message }: { message: ChatMessage } = $props();
</script>

<div class="msg" data-role={message.role} data-status={message.status}>
  <span class="who">{message.role === "user" ? "我" : "legion"}</span>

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

<style>
  .msg {
    padding: 0.5rem 0.75rem;
    border-radius: 6px;
    background: #141416;
    border-left: 2px solid #2a2a2e;
    font-size: 0.85rem;
    max-width: 100%;
    overflow-wrap: anywhere;
  }

  .msg[data-role="user"] {
    border-left-color: #4a6fa5;
  }

  .msg[data-status="error"] {
    border-left-color: #e06c75;
    background: #1c1416;
  }

  .who {
    display: block;
    font-size: 0.7rem;
    color: #666;
    margin-bottom: 0.25rem;
    letter-spacing: 0.05em;
  }

  .body {
    white-space: pre-wrap;
    line-height: 1.5;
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
    background: #7dd87d;
    animation: blink 1s steps(2) infinite;
  }

  @keyframes blink {
    50% {
      opacity: 0;
    }
  }

  .tool {
    display: flex;
    flex-wrap: wrap;
    gap: 0.4rem;
    align-items: baseline;
    margin: 0.25rem 0;
    padding: 0.3rem 0.5rem;
    background: #0f0f11;
    border-radius: 4px;
    font-size: 0.75rem;
    color: #999;
  }

  .tool-name {
    color: #d8a657;
  }

  .tool-args {
    color: #777;
  }

  .tool-result {
    color: #7dd87d;
  }

  .tool-running {
    color: #666;
  }

  .err {
    margin-top: 0.3rem;
    color: #e06c75;
    font-size: 0.78rem;
  }
</style>
