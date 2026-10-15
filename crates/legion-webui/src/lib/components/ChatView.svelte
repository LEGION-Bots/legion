<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";
  import ChatMessageView from "./ChatMessage.svelte";

  let {
    messages,
    /** 对方（assistant）的头像文字，透传给每条消息 */
    peerAvatar = "AI",
  }: { messages: ChatMessage[]; peerAvatar?: string } = $props();
</script>

<div class="chat">
  {#if messages.length === 0}
    <p class="empty">{t().chat.empty}</p>
  {:else}
    {#each messages as m (m.id)}
      <ChatMessageView message={m} {peerAvatar} />
    {/each}
  {/if}
</div>

<style>
  .chat {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .empty {
    color: var(--text-5);
    font-size: 0.8rem;
    font-style: italic;
  }
</style>
