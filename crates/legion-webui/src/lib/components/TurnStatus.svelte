<script lang="ts">
  /**
   * **`<TurnStatus>`** —— 消息 footer 的**左半**：这一轮发生了什么。
   *
   * ## ⭐ 跟 `<MessageActions>` 的分工（#292，煊 2026-11-10 定性）
   *
   * | | `<TurnStatus>`（本组件） | `<MessageActions>` |
   * |---|---|---|
   * | 是什么 | 这一轮**发生了什么事** | 你能**对它做什么** |
   * | 数据 | `elapsedMs` / `usage` / `lastFinish` | 只有「done」这一个事实 |
   * | 显示 | **有数据才画** | **done 就画** |
   *
   * ⚠️ 拆开的**关键收益**：两者条件独立 ⇒ **历史消息没有耗时数据，
   * 但照样有复制/下载按钮**（合成一个组件时，一个门槛会吞掉整行）。
   *
   * ## 只画状态，不画交互
   *
   * 这里**没有任何按钮** —— 加动作去 `<MessageActions>`。
   * 判据：**两个东西变化的原因不同**（状态跟数据变，动作跟功能变），
   * 混在一个组件里就会「加个按钮要动状态逻辑」。
   */
  import { t } from "$lib/i18n/index.svelte";
  import type { AssistantTurn } from "$lib/ipc/contract";
  import { formatElapsed } from "$lib/chat/format";

  let { message, elapsedText }: {
    message: AssistantTurn;
    /**
     * 已经格式化好的耗时文案。
     *
     * ⚠️ 由调用方给（`ChatMessage.svelte` 本来就算好了，那里还要给
     * `<ElapsedTicker>` 用）—— **别在这儿再算一遍**，两处算就是两个事实源。
     */
    elapsedText?: string;
  } = $props();

  /**
   * 左段要不要画。
   *
   * 判据：**有数据才画**，没有就整块不占位（`null` 时父级 `{#if}` 直接不渲染）。
   *
   * ⚠️ 不能拿「消息是不是最新」判断 —— 历史消息也可能有耗时
   * （#29 之后库里存了 `elapsed_ms`）。
   */
  const hasAny = $derived(elapsedText !== undefined);
</script>

{#if hasAny}
  <div class="ts" data-testid="turn-status">
    {#if elapsedText !== undefined}
      <span class="item" data-pri="1">{t().chat.totalElapsed} {elapsedText}</span>
    {/if}
  </div>
{/if}

<style>
  /*
   * ⚠️ 字号 / 颜色都走 token：
   *   --text-3 不是 --text-4 —— 实测消息区底上 text-4 在浅色只有 3.01:1，
   *   11px 小字要 4.5:1，不合格（#292 实测表）。
   */
  .ts {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-width: 0;
    overflow: hidden;
    font-size: var(--fs-meta);
    color: var(--text-3);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .item {
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
