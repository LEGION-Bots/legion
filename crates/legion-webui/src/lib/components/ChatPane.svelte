<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";
  import type { Agent } from "$lib/workbench/model";
  import ChatView from "./ChatView.svelte";

  /**
   * 聊天栏 —— ⭐ 2026-10-16 起它是**右侧那张融合 card 的左半**。
   *
   * 头部：`[ 阿呆 ⋯ [|] ]`
   *   - 右边那个 `[|]` 是**经典侧边栏图标**（PanelLeft），用来**展开 / 收起工作台栏**
   *   - 它开着时高亮（`on`）—— 一眼看出右边那半还在不在
   *
   * ⚠️ 原来是「挂一个工作台」入口（`wb-entry`）—— 那个没了：
   * 工作台入口现在在**会话内**（右边的工作台栏 / blank 欢迎页）。
   */
  let {
    agent,
    messages,
    onSend,
    panelOpen,
    onTogglePanel,
  }: {
    agent: Agent | null;
    messages: ChatMessage[];
    onSend: (text: string) => void;
    /** 工作台栏是否展开（决定 `[|]` 按钮的高亮） */
    panelOpen: boolean;
    onTogglePanel: () => void;
  } = $props();

  let draft = $state("");

  function submit() {
    const text = draft.trim();
    if (!text) return;
    onSend(text);
    draft = "";
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      submit();
    }
  }
</script>

<main class="chat" data-testid="chat">
  <div class="chat-head">
    {#if agent}
      <span class="av-sm">{agent.avatar}</span>
      <span class="chat-title">{agent.name}</span>
      <span class="chat-sub">{agent.online ? t().agent.online : t().agent.offline}</span>
    {:else}
      <span class="chat-title muted">{t().chat.noSelection}</span>
    {/if}

    <span class="head-spacer"></span>

    <button class="ch-btn" aria-label={t().chat.more}>
      <svg
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        stroke-width="2"
        stroke-linecap="round"
        stroke-linejoin="round"
      >
        <circle cx="5" cy="12" r="1" /><circle cx="12" cy="12" r="1" /><circle
          cx="19"
          cy="12"
          r="1"
        />
      </svg>
    </button>

    <!-- ⭐ [|] 工作台栏开合（经典侧边栏图标） -->
    <button
      class="ch-btn panel"
      class:on={panelOpen}
      data-testid="panel-toggle"
      title={panelOpen ? t().chat.collapseWorkbench : t().chat.expandWorkbench}
      onclick={onTogglePanel}
    >
      <svg
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        stroke-width="2"
        stroke-linecap="round"
        stroke-linejoin="round"
      >
        <rect width="18" height="18" x="3" y="3" rx="2" /><path d="M9 3v18" />
      </svg>
    </button>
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
  /* ⚠️ 它是 stage（融合 card）的左半 —— 所以**不要**自己的背景/边框，
     只负责占满剩余宽度（右边的工作台栏是固定宽）。 */
  .chat {
    flex: 1 1 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .chat-head {
    height: var(--h-chathead);
    flex: 0 0 var(--h-chathead);
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0 8px 0 12px;
    border-bottom: 1px solid var(--border-soft);
  }

  .av-sm {
    width: var(--sz-avatar-sm);
    height: var(--sz-avatar-sm);
    flex: 0 0 var(--sz-avatar-sm);
    border-radius: 8px;
    background: var(--accent-hi);
    color: var(--accent);
    display: grid;
    place-items: center;
    font-size: var(--fs-name);
  }

  .chat-title {
    font-size: var(--fs-name);
    color: var(--text-1);
    font-weight: var(--fw-medium);
  }

  .chat-title.muted {
    color: var(--text-4);
    font-weight: var(--fw-normal);
  }

  .chat-sub {
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .head-spacer {
    flex: 1;
  }

  .ch-btn {
    width: 28px;
    height: 28px;
    border: 0;
    background: transparent;
    cursor: pointer;
    border-radius: var(--r-sm);
    color: var(--text-3);
    display: grid;
    place-items: center;
    transition:
      background 0.13s,
      color 0.13s;
  }

  .ch-btn :global(svg) {
    width: 16px;
    height: 16px;
  }

  .ch-btn:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  /* [|] 开着时 = 强调态 */
  .ch-btn.panel.on {
    color: var(--accent);
    background: var(--accent-soft);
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
    padding: 10px 12px 12px;
    border-top: 1px solid var(--border-soft);
  }

  .input {
    width: 100%;
    height: calc(var(--h-composer) - 46px);
    min-height: 40px;
    background: transparent;
    border: 0;
    resize: none;
    color: var(--text-1);
    font: inherit;
    font-size: var(--fs-body);
    outline: none;
  }

  .input::placeholder {
    color: var(--text-5);
  }

  .composer-bar {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 6px;
  }

  .round {
    width: var(--sz-round);
    height: var(--sz-round);
    border-radius: 50%;
    border: 1px solid var(--border);
    background: var(--sunken);
    color: var(--text-3);
    font-size: var(--fs-body);
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .round.send {
    margin-left: auto;
    background: var(--accent-soft);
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
