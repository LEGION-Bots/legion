<script lang="ts">
  /**
   * **聊天记录详情抽屉** —— 展开某一轮的完整内容。
   *
   * ## ⚠️⚠️ 渲染**必须复用** `ChatMessage.svelte`，不重写
   *
   * 抽屉渲染消息，跟主界面 `ChatView` 是两套代码。改一处忘另一处
   * ⇒ 同一条消息两个界面长得不一样（「第二份渲染必然漂移」）。
   *
   * ⇒ 通路固定：
   *
   * ```text
   * agentGetTurn(turnId)      →  StoredTurn
   * turnsToChatMessages([t])  →  ChatMessage[]      （已有函数）
   * <ChatMessage {message} />                       （已有组件）
   * ```
   *
   * **这个组件只负责排版（抽屉壳 + 头部概览），不碰消息长什么样。**
   *
   * ## ⚠️ 这跟「不做跳转」不冲突
   *
   * | 动作 | 需要什么 | 做不做 |
   * |---|---|---|
   * | 跳到聊天界面定位 | 虚拟列表 + 历史分页（issue #117） | ❌ 不做 |
   * | 弹窗内展开这一轮 | `agentGetTurn`（**已存在**） | ✅ 做 |
   *
   * `agentGetTurn` 本来就是为这个场景写的（`agent_cmds.rs:528`
   * 「前端在列表页点开某一轮时调」）。
   *
   * ## ⚠️ 只读
   *
   * 底部钉一条提示：这是**记录**，不能在这里继续对话。
   * 不加这条，用户看到完整对话会以为能接着聊。
   *
   * ## 壳走 shadcn Sheet（#1807）
   *
   * 自绘的 `.tr-scrim` / `.tr-drawer` / `modalTrap` 换成 `Sheet`（焦点陷阱 / Esc /
   * 遮罩 / 焦点归还都是 bits-ui 自带；Esc 走它自己的层栈，叠在弹窗上时只关抽屉）。
   */
  import { ipc } from "$lib/ipc";
  import type { StoredTurn } from "$lib/ipc/contract";
  import { t } from "$lib/i18n/index.svelte";
  import { turnsToChatMessages } from "$lib/chat/history";
  import ChatMessage from "$lib/components/ChatMessage.svelte";
  import { fmtDuration, localTime } from "./date";
  import * as Sheet from "$lib/components/ui/sheet/index.js";
  import * as Empty from "$lib/components/ui/empty/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Skeleton } from "$lib/components/ui/skeleton/index.js";
  import LockIcon from "@lucide/svelte/icons/lock";

  let { agentId, turnId, peerAvatar = "AI", onClose }: {
    agentId: string;
    turnId: string;
    peerAvatar?: string;
    onClose: () => void;
  } = $props();

  /** `Sheet.Root` 恒开：父组件用 `{#if openedTurnId}` 挂载，关 = 卸载。 */
  let open = $state(true);

  let turn = $state<StoredTurn | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);

  $effect(() => {
    let alive = true;
    loading = true;
    error = null;
    ipc
      .call("agentGetTurn", { agentId, turnId })
      .then((t0) => {
        if (!alive) return;
        turn = t0;
      })
      .catch((e) => {
        if (!alive) return;
        error = String(e);
      })
      .finally(() => {
        if (alive) loading = false;
      });
    return () => {
      alive = false;
    };
  });

  /** ⚠️ 复用现成函数 —— 别自己拼渲染形状 */
  const messages = $derived(turn ? turnsToChatMessages([turn]) : []);

  // 头部的「这一轮 X 秒」—— ⚠️ 从数据取，不硬编码
  const elapsedLabel = $derived(
    turn?.elapsedMs !== undefined
      ? t().records.thisTurn.replace("{d}", fmtDuration(turn.elapsedMs))
      : "",
  );
</script>

<Sheet.Root bind:open onOpenChange={(v) => !v && onClose()}>
  <Sheet.Content
    side="right"
    class="data-[side=right]:w-[78%] data-[side=right]:sm:max-w-[608px] gap-0"
    data-testid="turn-drawer"
  >
    <Sheet.Header class="border-border flex-row flex-wrap items-center gap-2 border-b px-3 py-2.5 pr-12">
      <Sheet.Title>{turn ? localTime(turn.startedAt) : t().records.loading}</Sheet.Title>
    </Sheet.Header>

    {#if turn}
      <div class="border-border bg-muted/50 flex flex-none flex-wrap items-center gap-2 border-b px-3 py-2">
        <span class="font-mono text-xs">{turn.startedAt}</span>
        <!-- ⚠️ 从数据取，不硬编码 —— 设计稿第一版写死「284s」，跟数据 92s 对不上 -->
        {#if elapsedLabel}
          <Badge variant="secondary" class="font-mono">{elapsedLabel}</Badge>
        {/if}
        {#if turn.endReason}
          <Badge variant="destructive">{t().records.abnormalEnd}</Badge>
        {:else}
          <Badge variant="secondary">{t().records.normalEnd}</Badge>
        {/if}
      </div>
    {/if}

    <div class="min-h-0 flex-1 overflow-y-auto p-3 overscroll-contain">
      {#if error}
        <p class="text-destructive p-5 text-center text-xs">
          {t().records.loadFailed}{error}
        </p>
      {:else if loading}
        <div class="flex flex-col gap-3">
          <Skeleton class="h-12 w-full" />
          <Skeleton class="h-20 w-2/3" />
          <Skeleton class="h-12 w-5/6" />
        </div>
      {:else if !turn}
        <Empty.Root class="py-10">
          <Empty.Header>
            <Empty.Title>{t().records.turnNotFound}</Empty.Title>
          </Empty.Header>
        </Empty.Root>
      {:else if messages.length === 0}
        <Empty.Root class="py-10">
          <Empty.Header>
            <Empty.Title>{t().records.turnEmpty}</Empty.Title>
          </Empty.Header>
        </Empty.Root>
      {:else}
        <!-- ⚠️ 这里**不写消息样式** —— 全在 `ChatMessage.svelte` 里。
             这个类只管「竖排 + 间距」。 -->
        <div class="flex flex-col gap-3">
          {#each messages as m (m.id)}
            <ChatMessage message={m} {peerAvatar} />
          {/each}
        </div>
      {/if}
    </div>

    <!-- ⚠️ 只读提示：不加这条，用户会以为能在抽屉里接着聊 -->
    <div
      class="border-border bg-muted/50 text-muted-foreground flex flex-none items-center gap-2 border-t px-3 py-2 text-xs"
    >
      <LockIcon class="size-3" />
      <span>{t().records.readonlyNote}</span>
    </div>
  </Sheet.Content>
</Sheet.Root>
