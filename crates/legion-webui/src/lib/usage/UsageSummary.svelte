<script lang="ts">
  /**
   * 侧栏底部那两行（今日 tokens / 累计估算费用）—— 只画，不取数。
   *
   * 触发区（按钮 / 下拉）留在 App.svelte 里；本组件只管两行文字 + hover 明细。
   * 账号信息（姓名 / 邮箱 / 手机号）**不在这里出现** —— 见 `App.svelte` Sidebar.Footer。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { usageView, usageTooltip, type UsageStats } from "./model";

  let { stats }: { stats: UsageStats | null } = $props();

  const view = $derived(usageView(stats, t()));
  const tip = $derived(usageTooltip(stats, t()));
</script>

<div class="grid flex-1 text-start leading-tight" title={tip} data-testid="usage-summary">
  <span class="truncate text-sm font-medium" data-testid="usage-today">{view.todayText}</span>
  <span
    class="text-muted-foreground truncate text-xs"
    data-testid="usage-total"
    data-cost-kind={view.costKind}>{view.costText}</span
  >
</div>
