<script lang="ts">
  import type { Session } from "$lib/ipc";
  import type { ChatMessage } from "$lib/chat/reducer";
  import ChatView from "./ChatView.svelte";

  let {
    session,
    messages,
    onSend,
  }: {
    session: Session | null;
    messages: ChatMessage[];
    onSend: (text: string) => void;
  } = $props();

  let draft = $state("");

  function submit() {
    const t = draft.trim();
    if (!t) return;
    onSend(t);
    draft = "";
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      submit();
    }
  }
</script>

<main class="pane chat">
  <div class="chat-head">
    {#if session}
      <span class="av-sm">{session.avatar}</span>
      <span class="chat-title">{session.name}</span>
      <span class="chat-sub">{session.online ? "在线" : "离线"}</span>
    {:else}
      <span class="chat-title muted">未选择会话</span>
    {/if}
    <span class="dots">···</span>
  </div>

  <div class="msgs scroll">
    {#if messages.length === 0}
      <p class="empty">还没有消息</p>
    {:else}
      <ChatView {messages} peerAvatar={session?.avatar ?? "AI"} />
    {/if}
  </div>

  <div class="composer">
    <textarea
      class="input"
      bind:value={draft}
      onkeydown={onKeydown}
      placeholder="说点什么…"
      rows="4"
      disabled={!session}
    ></textarea>
    <div class="composer-bar">
      <button class="round" aria-label="附件">＋</button>
      <span class="bar-spacer"></span>
      <button class="round send" aria-label="发送" onclick={submit} disabled={!session}
        >↑</button
      >
    </div>
  </div>
</main>

<style>
  .chat {
    flex: 1 1 auto;
    min-width: 0;
    background: var(--sunken);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .chat-head {
    height: 56px;
    flex: 0 0 56px;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 18px;
    border-bottom: 1px solid var(--border-soft);
  }

  .av-sm {
    width: 30px;
    height: 30px;
    border-radius: 9px;
    background: rgba(245, 165, 36, 0.15);
    color: var(--accent);
    display: grid;
    place-items: center;
    font-size: 13px;
  }

  .chat-title {
    font-size: 14px;
    color: var(--text-1);
    font-weight: 600;
  }

  .chat-title.muted {
    color: var(--text-4);
    font-weight: 400;
  }

  .chat-sub {
    font-size: 11.5px;
    color: #6b6b75;
  }

  .chat-head .dots {
    margin-left: auto;
    color: #6b6b75;
    font-size: 16px;
    letter-spacing: 1px;
  }

  .msgs {
    flex: 1;
    min-height: 0;
    padding: 28px 30px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .empty {
    color: var(--text-4);
    font-size: 13px;
    font-style: italic;
  }

  .composer {
    flex: 0 0 auto;
    height: 168px;
    margin: 0 22px 22px;
    padding: 14px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-pane);
    background: #15151b;
    display: flex;
    flex-direction: column;
  }

  .input {
    flex: 1;
    background: transparent;
    border: 0;
    resize: none;
    color: var(--text-1);
    font: inherit;
    font-size: 14px;
    outline: none;
  }

  .input::placeholder {
    color: var(--text-4);
  }

  .composer-bar {
    margin-top: auto;
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .round {
    width: 34px;
    height: 34px;
    border-radius: 50%;
    border: 1px solid #2f2f39;
    background: #1d1d25;
    color: #98989f;
    font-size: 15px;
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .round.send {
    margin-left: auto;
    background: rgba(245, 165, 36, 0.16);
    border-color: var(--accent-line);
    color: var(--accent);
  }

  .round:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .bar-spacer {
    flex: 1;
  }
</style>
