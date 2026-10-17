<script lang="ts">
  /**
   * **一张 tool 卡** —— 框架层。`SettingsPanel` 只负责 `{#each}` + 用它。
   *
   * ## 它做的三件事（这样 `SettingsPanel` 就不用知道任何 tool 的名字）
   *
   * 1. 查注册表：`ui.card` 有就渲染，没有就 `GenericCard`
   * 2. `{#if DEV_MODE}`：**只在这里判断一次** ⇒ 生产包里整块被 tree-shake
   * 3. 调试区：`ui.debug` 有就渲染，没有就提示「还没有调试入口」
   *
   * ⚠️ 第 2 条是关键设计：如果让每个工具的 debug 组件自己判断 `DEV_MODE`，
   *    必然有人忘 —— 忘一次就等于**把调试入口漏进生产包**。
   *    判据：**能靠结构保证的，不靠自觉。**
   */
  import { DEV_MODE } from "$lib/shell/shell.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import { uiFor } from "./registry";
  import GenericCard from "./GenericCard.svelte";

  let { tool, onDone }: { tool: ToolDescriptor; onDone: () => void } = $props();

  const ui = $derived(uiFor(tool.name));
  const Card = $derived(ui.card ?? GenericCard);
</script>

<div class="tcard" data-testid="platform-tool" data-tool={tool.name}>
  <Card {tool} {onDone} />

  {#if DEV_MODE}
    {#if ui.debug}
      <ui.debug {tool} {onDone} />
    {:else}
      <div class="st-dbg" data-testid="tool-debug">
        <span class="st-dbg-tag">dev</span>
        <span class="st-dbg-hint">{t().settings.noDebugYet}</span>
      </div>
    {/if}
  {/if}
</div>

<style>
  .tcard {
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--pane);
    padding: 13px 15px;
    margin-bottom: 10px;
  }
  /* ⚠️ 这两个类是给「还没接调试入口」那个分支用的（有 debug 组件时由 DbgRow 提供） */
  .st-dbg {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
    margin-top: 12px;
    padding: 10px 12px;
    border: 1px dashed var(--border);
    border-radius: var(--r-sm);
    background: var(--sunken);
  }
  .st-dbg-tag {
    font-size: 10px;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-4);
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 1px 5px;
  }
  .st-dbg-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
</style>
