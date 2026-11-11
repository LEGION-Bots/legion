<script lang="ts">
  /**
   * ⭐ ChatMessage2 —— 用 shadcn `Message` / `Bubble` 渲染**一条消息**
   *
   * ## 跟原版 `ChatMessage.svelte`（1046 行）的关系
   *
   * 这不是它的复制品，是**砍到只留渲染核心**的版本：
   *
   * | 原版有 | 这里有 | 说明 |
   * |---|---|---|
   * | `.bubble.user` 手搓 | `Bubble` + `Bubble.Content` | ← 这次换的核心 |
   * | `.turn` + `.trace` 嵌套 | 直接放正文（不套 Bubble） | 见下 |
   * | 轨迹折叠 / 计时器 | **先砍掉** | 看形状先，确认了再补 |
   * | 复制 / 下载 / 继续按钮 | **先砍掉** | 同上 |
   * | 478 行 scoped CSS | **0 行** | 全靠 `cn-*` |
   *
   * ## ⚠️ 两个 variant 的用法（照官方示例，2026-11-11 踩过）
   *
   * ### 用户气泡用 `variant="muted"`，不是 `default`
   *
   * 官方示例（`registry/examples/create/bubble`）：
   * ```svelte
   * <Bubble.Root align="end" variant="muted">
   * ```
   *
   * `default` 是 `bg-primary` —— 在 shadcn 的 neutral 主题里 `--primary`
   * 是 `oklch(0.205 0 0)`（近黑）⇒ **黑底白字**，看着像另一个产品。
   * `muted` 是 `bg-muted`（浅灰），这才是官方聊天界面的样子。
   *
   * ### assistant **完全不套 Bubble**
   *
   * 官方示例里 assistant 那一侧是：
   * ```svelte
   * <Message.Content class="gap-2">
   *   <Markdown content={reply} />
   *   <Message.Footer class="px-0">...
   * ```
   *
   * **没有 `Bubble`** —— 因为 assistant 的输出不是「气泡」，是正文。
   * 我第一版用 `variant="ghost"` 硬套（虽然视觉上接近，因为 ghost 是
   * `rounded-none bg-transparent p-0`），但结构上多了两层没用的 div，
   * 而且 `Message.Footer` 的 `px` 对齐也跟着错。
   *
   * ⇒ 有 Bubble = 用户在说话；没 Bubble = agent 在写东西。这个区分是对的。
   */
  import * as Message from "$lib/components/ui/message/index.js";
  import * as Bubble from "$lib/components/ui/bubble/index.js";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import { textOf } from "$lib/chat/reducer";
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";

  let {
    message,
    peerAvatar = "AI",
  }: {
    message: ChatMessage;
    peerAvatar?: string;
  } = $props();

  const isUser = $derived(message.kind === "user");
  const assistant = $derived(message.kind === "assistant" ? message : null);
  const body = $derived(textOf(message));
  const streaming = $derived(assistant?.status === "streaming");
</script>

<Message.Root align={isUser ? "end" : "start"}>
  <Message.Avatar>
    <Avatar.Root class="size-8">
      <Avatar.Fallback class="text-xs">
        {isUser ? t().chat.me : peerAvatar}
      </Avatar.Fallback>
    </Avatar.Root>
  </Message.Avatar>

  <Message.Content>
    {#if isUser}
      <!-- 用户：气泡（`muted` = 浅灰底，不是 `default` 的黑底） -->
      <Bubble.Root variant="muted" align="end">
        <Bubble.Content>
          <MarkdownBody source={body} />
        </Bubble.Content>
      </Bubble.Root>
    {:else}
      <!-- assistant：不套 Bubble —— 它写的是正文，不是「说了一句话」 -->
      <div class="prose-sm min-w-0">
        <MarkdownBody source={body} {streaming} />
        {#if assistant?.status === "error"}
          <p class="text-destructive mt-2 text-xs">✕ {assistant.error}</p>
        {/if}
      </div>
    {/if}
  </Message.Content>
</Message.Root>
