<script lang="ts">
  /**
   * **通用 tool 卡** —— 没在注册表里登记专属卡的 tool 走这个。
   *
   * ⭐ 它的存在是为了让「加一个平台工具 = 只写 core」成立：
   * 只要 `ToolDescriptor` 有 `name` + `description`，界面上就有一张能看的卡。
   *
   * ⚠️ 这里**不渲染调试区** —— 调试区由框架按注册表决定（见 `ToolCard.svelte`）。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { toolSummary } from "$lib/managers/tools";
  import type { ToolDescriptor } from "$lib/ipc/contract";

  // ⚠️ `onDone` 是框架统一传的（debug 组件用来"干完就关面板"）；
  //    通用卡不需要它 —— 但**形状必须一致**，否则组件类型对不上。
  let { tool }: { tool: ToolDescriptor; onDone: () => void } = $props();
</script>

<div class="gc-head">
  <span class="gc-badge">{t().settings.toolBadge}</span>
  <span class="gc-name">{tool.name}</span>
</div>

{#if tool.description}
  <div class="gc-body" title={tool.description}>{toolSummary(tool.description)}</div>
{/if}

<style>
  .gc-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .gc-badge {
    font-size: var(--fs-meta);
    color: var(--text-4);
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 0 5px;
  }
  .gc-name {
    font-family: var(--font-mono, ui-monospace, monospace);
    font-size: var(--fs-meta);
    color: var(--text-2);
  }
  .gc-body {
    margin-top: 8px;
    font-size: var(--fs-meta);
    color: var(--text-3);
    line-height: 1.55;
  }
</style>
