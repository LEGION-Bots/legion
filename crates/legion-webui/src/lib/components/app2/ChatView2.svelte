<script lang="ts">
  /**
   * ⭐ ChatView2 —— 消息列表（App2 私有，用 shadcn `Message.Group`）
   *
   * ## 跟原版 `ChatView.svelte`（739 行）的关系
   *
   * 原版那 739 行里**大部分是滚动逻辑**，不是渲染：
   *
   * | 原版有 | 这里有 | 理由 |
   * |---|---|---|
   * | 虚拟滚动 / 贴底检测 | ❌ 先砍 | 假数据只有 4 条，看不出差别 |
   * | 加载更老的遮罩 | ❌ 先砍 | 需要真分页 |
   * | 日期分割线 | ❌ 先砍 | 假数据都是同一天 |
   * | 位置补偿（插入老消息不跳） | ❌ 先砍 | 同上 |
   * | 110 行 scoped CSS | **0 行** | 用 Tailwind |
   *
   * ⇒ 现在这个只管「把消息排出来」。滚动逻辑等接真数据时再补，
   *    那时候才知道到底要补哪些（原版那些大部分是为分页服务的）。
   */
  import * as Message from "$lib/components/ui/message/index.js";
  import ChatMessage2 from "./ChatMessage2.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";

  let {
    messages,
    peerAvatar = "AI",
  }: {
    messages: ChatMessage[];
    peerAvatar?: string;
  } = $props();
</script>

<div class="flex flex-col gap-4 px-4 py-6" data-testid="chat-view2">
  {#if messages.length === 0}
    <p class="text-muted-foreground py-10 text-center text-sm">{t().chat.empty}</p>
  {:else}
    <Message.Group>
      {#each messages as m (m.id)}
        <ChatMessage2 message={m} {peerAvatar} />
      {/each}
    </Message.Group>
  {/if}
</div>
