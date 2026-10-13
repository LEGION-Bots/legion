<script lang="ts">
  import type { ChatMessage } from "$lib/chat/reducer";
  import ChatMessageView from "./ChatMessage.svelte";

  let { messages }: { messages: ChatMessage[] } = $props();
</script>

<div class="chat">
  {#if messages.length === 0}
    <p class="empty">还没有消息</p>
  {:else}
    {#each messages as m (m.id)}
      <ChatMessageView message={m} />
    {/each}
  {/if}
</div>

<style>
  .chat {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }

  .empty {
    color: #555;
    font-size: 0.8rem;
    font-style: italic;
  }
</style>
