<script lang="ts">
  /**
   * ⭐ ChatPane2 —— App2 的聊天栏（平行版，零业务）
   *
   * ## 跟原版 `ChatPane.svelte`（835 行）的关系
   *
   * | 原版有 | 这里有 | 理由 |
   * |---|---|---|
   * | `Menu`（记录查询入口） | ❌ 先砍 | 需要 records store |
   * | `RecordsDialog` | ❌ 先砍 | 同上 |
   * | 工作台开合按钮 `[|]` | ❌ 先砍 | 工作台搁置了（煊：要重新设计） |
   * | 拖拽调宽（`contentWidth`） | ❌ 先砍 | 骨架里内容宽度自适应 |
   * | 349 行 scoped CSS | **0 行** | 用 Tailwind |
   * | 消息列表 | ✅ `ChatView2` | ← 换了 shadcn `Message` / `Bubble` |
   * | 输入框 | ✅ `PromptInput` | ← 换了 shadcn `InputGroup` |
   *
   * ## 数据从哪来
   *
   * **全靠 props。** 这个组件不知道 chat store 存在 —— 它只负责画。
   * 假数据由 `App2` 喂（`fake-messages.ts`），转正后由 store 喂。
   *
   * 这样做的判据：组件层不碰全局状态，才能单独在快通道里看、单独测。
   */
  import ChatView2 from "./ChatView2.svelte";
  import PromptInput from "./PromptInput.svelte";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";

  let {
    /** 对话对象的名字 / 头像字（`null` = 没选） */
    agentName = null,
    agentAvatar = "AI",
    agentOnline,
    messages,
    onSend = () => {},
    onStop = () => {},
  }: {
    agentName?: string | null;
    agentAvatar?: string;
    /** ⚠️ 三态：`undefined` = 不知道（不显示），`true` / `false` = 在线 / 离线 */
    agentOnline?: boolean;
    messages: ChatMessage[];
    onSend?: (text: string) => void;
    onStop?: () => void;
  } = $props();

  /**
   * 正在流式 —— 最后一条是 assistant 且 `status === "streaming"`。
   *
   * ⚠️ 从消息列表推，不另存一个 `streaming` prop：
   *    两份状态会漂移（流结束了但标志忘了改 ⇒ 停止按钮一直在）。
   */
  const last = $derived(messages[messages.length - 1]);
  const streaming = $derived(last?.kind === "assistant" && last.status === "streaming");
</script>

<div class="flex h-full min-h-0 flex-col">
  <!-- ════════ 头部 ════════ -->
  <div class="flex h-12 shrink-0 items-center gap-2 border-b px-4">
    {#if agentName}
      <Avatar.Root class="size-6">
        <Avatar.Fallback class="text-xs">{agentAvatar}</Avatar.Fallback>
      </Avatar.Root>
      <span class="text-sm font-medium">{agentName}</span>
      <!-- ⚠️ 三态：`undefined` 时什么都不显示（编一个「离线」跟编「在线」一样是假的） -->
      {#if agentOnline !== undefined}
        <span class="text-muted-foreground text-xs">
          {agentOnline ? t().agent.online : t().agent.offline}
        </span>
      {/if}
    {:else}
      <span class="text-muted-foreground text-sm">{t().chat.noSelection}</span>
    {/if}
  </div>

  <!-- ════════ 消息区（唯一可滚动的）════════ -->
  <div class="min-h-0 flex-1 overflow-y-auto" data-testid="chat-scroll2">
    <ChatView2 {messages} peerAvatar={agentAvatar} />
  </div>

  <!-- ════════ 输入区 ════════ -->
  <PromptInput
    {onSend}
    {onStop}
    {streaming}
    placeholder={t().chat.placeholder}
  />
</div>
