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
  import { cacheHitPct, formatTokens, formatUsd } from "$lib/chat/usage-format";

  let { message, elapsedText, stamp }: {
    message: AssistantTurn;
    /**
     * 已经格式化好的耗时文案。
     *
     * ⚠️ 由调用方给（`ChatMessage.svelte` 本来就算好了，那里还要给
     * `<ElapsedTicker>` 用）—— **别在这儿再算一遍**，两处算就是两个事实源。
     */
    elapsedText?: string;
    /**
     * 已经格式化好的 **turn 时间戳**（如 `11月21日09:48`），靠「总耗时」右边。
     *
     * 同理由调用方格式化（图案在 i18n 的 `chat.stamp`）——
     * 本组件只负责摆位置，不做日期运算。
     */
    stamp?: string;
  } = $props();

  /**
   * 左段要不要画。
   *
   * 判据：**有数据才画**，没有就整块不占位（`null` 时父级 `{#if}` 直接不渲染）。
   *
   * ⚠️ 不能拿「消息是不是最新」判断 —— 历史消息也可能有耗时
   * （#29 之后库里存了 `elapsed_ms`）。
   *
   * ⚠️ 2026-11-21 加时间戳后，判据从「有耗时」变成「**有耗时或有时间」**：
   * 老数据可能没 `elapsed_ms` 但有 `at` ⇒ 那时只画时间，不能因为
   * 没了耗时就把整块（连带时间）吞掉。
   */
  const usage = $derived(message.usage);

  /**
   * 输入 token 文案（格式化好的）。
   *
   * ⚠️ `inputTokens` **含**缓存命中（`prompt_tokens` 口径，见 `usage_ledger.rs`）——
   * 缓存数是它的**子集**，所以不能平铺成并列项（会被读成「输入+缓存+输出」）。
   * 有 `cachedTokens` 就写成「输入 15.2k（缓存 3.1k）」；`undefined` = 不知道 ⇒
   * 只有「输入 15.2k」，不补一个假 0（煊 2026-12-22 拍的 A 案）。
   */
  const usageIn = $derived(
    usage
      ? usage.cachedTokens === undefined
        ? t().chat.usageIn.replace("{n}", formatTokens(usage.inputTokens))
        : t()
            .chat.usageInCached.replace("{n}", formatTokens(usage.inputTokens))
            .replace("{c}", formatTokens(usage.cachedTokens))
      : undefined,
  );
  /** 输出 token 文案 */
  const usageOut = $derived(
    usage ? t().chat.usageOut.replace("{n}", formatTokens(usage.outputTokens)) : undefined,
  );
  /** 缓存命中率（不知道就不画）—— 只作输入项的 hover 提示，不单独占位 */
  const usageCacheHint = $derived(
    usage
      ? (() => {
          const pct = cacheHitPct(usage.inputTokens, usage.cachedTokens);
          return pct === undefined
            ? undefined
            : t().chat.usageCacheHint.replace("{n}", String(pct));
        })()
      : undefined,
  );
  /** 估算费用（未知模型 / 没采到价 ⇒ 不画，不填 0） */
  const usageCost = $derived(
    usage && usage.totalUsd !== undefined
      ? t().chat.usageCost.replace("{usd}", formatUsd(usage.totalUsd))
      : undefined,
  );
  /** hover 提示：价表哪天的 / 哪一档（旧价要能看出来） */
  const usageTitle = $derived(
    usage && usage.priceUpdatedAt !== undefined
      ? t()
          .chat.usageTitle.replace("{date}", usage.priceUpdatedAt)
          .replace("{source}", usage.priceSource ?? "")
      : undefined,
  );

  const hasAny = $derived(
    elapsedText !== undefined || stamp !== undefined || usage !== undefined,
  );
</script>

{#if hasAny}
  <div class="ts" data-testid="turn-status">
    {#if elapsedText !== undefined}
      <span class="item" data-pri="1">{t().chat.totalElapsed} {elapsedText}</span>
    {/if}
    <!-- ⭐ 这一轮发生在什么时候（煊 2026-11-21 要的）。
         数据是 `message.at` = `turn.startedAt`，跟同轮的 user 消息**同一个值**。 -->
    {#if stamp !== undefined}
      <span class="item" data-pri="2">{stamp}</span>
    {/if}
    <!-- ⭐ 本轮 token 用量 + 估算费用（#1593）—— 跟耗时/时间戳同一行。
         没有数据就不画（缺席 = 没采到，不编 0）。 -->
    {#if usage !== undefined}
      <span class="item" data-pri="3" title={usageCacheHint}>{usageIn}</span>
      <span class="item" data-pri="4">{usageOut}</span>
      {#if usageCost !== undefined}
        <span class="item" data-pri="5" title={usageTitle}>{usageCost}</span>
      {/if}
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

  /*
   * 两项之间的分隔点。
   *
   * ⚠️ 用 `.item + .item` 而不是给时间戳自己带 ``· ``：
   * 老数据没 `elapsed_ms` 时时间戳会变成**第一项** ——
   * 那时它前面不该孤零零吊一个「·」。相邻选择器天然处理了这个条件。
   */
  .item + .item::before {
    content: "·";
    margin-right: var(--sp-2);
  }
</style>
