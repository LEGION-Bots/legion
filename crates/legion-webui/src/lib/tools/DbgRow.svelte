<script lang="ts">
  /**
   * **dev 调试区的外壳**（虚线框 + DEV 角标）。
   *
   * ⚠️ 每个工具的 debug 组件都用它包一层 —— 理由：
   * 虚线框/角标是**框架的视觉语言**，不是各工具的事。
   * 各写一遍必然有人写歪，而且改了样式要改 N 处。
   *
   * ⚠️ 这里**不判断 DEV_MODE** —— 那是 `ToolCard.svelte` 的事
   * （判断只写一处，别让每个工具各忘一次）。
   */
  import type { Snippet } from "svelte";

  let { children }: { children: Snippet } = $props();
</script>

<div class="st-dbg" data-testid="tool-debug">
  <span class="st-dbg-tag">dev</span>
  {@render children()}
</div>

<style>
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
</style>
