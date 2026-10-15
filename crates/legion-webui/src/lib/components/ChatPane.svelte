<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";
  import type { Agent } from "$lib/workbench/model";
  import ChatView from "./ChatView.svelte";

  let {
    agent,
    messages,
    onSend,
    entry,
    onToggleEntry,
  }: {
    agent: Agent | null;
    messages: ChatMessage[];
    onSend: (text: string) => void;
    /** 聊天头的工作台入口：有工作台给它的名字；没有给 null（渲染成「＋ 挂一个工作台」） */
    entry: { label: string; on: boolean; empty: boolean } | null;
    onToggleEntry: () => void;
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

<main class="pane chat" data-testid="chat">
  <div class="chat-head">
    {#if agent}
      <span class="av-sm">{agent.avatar}</span>
      <span class="chat-title">{agent.name}</span>
      <span class="chat-sub">{agent.online ? t().agent.online : t().agent.offline}</span>
    {:else}
      <span class="chat-title muted">{t().chat.noSelection}</span>
    {/if}

    <!-- ⭐ 工作台入口 —— 类比：微信私聊某人 → 点开他的视频号 -->
    {#if entry && agent}
      <button
        class="wb-entry"
        class:on={entry.on}
        class:empty={entry.empty}
        data-testid="wb-entry"
        title={entry.empty ? t().chat.attachWorkbench : t().chat.toggleWorkbench}
        onclick={onToggleEntry}
      >
        <svg
          width="14"
          height="14"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          {#if entry.empty}
            <path d="M12 5v14" /><path d="M5 12h14" />
          {:else}
            <rect width="18" height="18" x="3" y="3" rx="2" /><path d="M3 9h18" /><path
              d="M9 21V9"
            />
          {/if}
        </svg>
        <span>{entry.label}</span>
      </button>
    {/if}

    <span class="dots">···</span>
  </div>

  <div class="msgs scroll" data-testid="msgs">
    {#if messages.length === 0}
      <p class="empty">{t().chat.empty}</p>
    {:else}
      <ChatView {messages} peerAvatar={agent?.avatar ?? "AI"} />
    {/if}
  </div>

  <div class="composer">
    <textarea
      class="input"
      bind:value={draft}
      onkeydown={onKeydown}
      placeholder={t().chat.placeholder}
      rows="4"
      disabled={!agent}
    ></textarea>
    <div class="composer-bar">
      <button class="round" aria-label={t().chat.attach}>＋</button>
      <span class="bar-spacer"></span>
      <button class="round send" aria-label={t().chat.send} onclick={submit} disabled={!agent}>↑</button>
    </div>
  </div>
</main>

<style>
  .chat {
    /* flex-basis 0：宽度只由"剩余空间"决定，**不受内容影响**。
       （踩过：chat 与右栏都写 `1 1 auto` → 按内容分 → 切会话时聊天区宽度乱跳）
       grow 555 : 445（= 设计稿 850 : 683）—— 用**比例**而不是百分比：
       百分比是相对 app-body（含 rail + 会话列表）算的，比例才是相对"剩余空间"。 */
    flex: 555 1 0;
    min-width: 0;
    background: var(--sunken);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .chat-head {
    height: var(--h-chathead);
    flex: 0 0 var(--h-chathead);
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 12px;
    border-bottom: 1px solid var(--border-soft);
  }

  .av-sm {
    width: var(--sz-avatar-sm);
    height: var(--sz-avatar-sm);
    border-radius: 8px;
    background: var(--accent-hi);
    color: var(--accent);
    display: grid;
    place-items: center;
    font-size: var(--fs-name);
  }

  .chat-title {
    font-size: var(--fs-body);
    color: var(--text-1);
    font-weight: var(--fw-strong);
  }

  .chat-title.muted {
    color: var(--text-4);
    font-weight: var(--fw-normal);
  }

  .chat-sub {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  /* ---- 工作台入口 ---- */
  .wb-entry {
    margin-left: auto;
    height: 26px;
    padding: 0 9px;
    border-radius: var(--r-sm);
    border: 1px solid var(--border-strong);
    background: var(--pane-2);
    color: var(--text-2);
    font-family: inherit;
    font-size: var(--fs-meta);
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 6px;
    transition:
      background 0.15s,
      color 0.15s,
      border-color 0.15s;
  }

  .wb-entry:hover {
    background: var(--hover);
    color: var(--text-1);
    border-color: var(--border-hi);
  }

  .wb-entry.on {
    border-color: var(--accent-line);
    background: var(--accent-soft);
    color: var(--accent);
  }

  /* 没有工作台 → 虚线 + 加号（提示"这是添加动作"，不是状态标签） */
  .wb-entry.empty {
    border-style: dashed;
    color: var(--text-3);
  }

  .dots {
    color: var(--text-4);
    font-size: 14px;
    letter-spacing: 1px;
    margin-left: 5px;
  }

  .msgs {
    flex: 1;
    min-height: 0;
    padding: var(--sp-msgs);
    display: flex;
    flex-direction: column;
    gap: var(--gap-msgs);
  }

  .empty {
    color: var(--text-4);
    font-size: var(--fs-body);
    font-style: italic;
  }

  .composer {
    flex: 0 0 auto;
    height: var(--h-composer);
    margin: 0 12px 12px;
    padding: 10px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-pane);
    background: var(--pane);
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
    font-size: var(--fs-body);
    outline: none;
  }

  .input::placeholder {
    color: var(--text-4);
  }

  .composer-bar {
    margin-top: auto;
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .round {
    width: var(--sz-round);
    height: var(--sz-round);
    border-radius: 50%;
    border: 1px solid var(--border-strong);
    background: var(--pane-2);
    color: var(--text-3);
    font-size: var(--fs-body);
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .round.send {
    margin-left: auto;
    background: var(--accent-hi);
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
