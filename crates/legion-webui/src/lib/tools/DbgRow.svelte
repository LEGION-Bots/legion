<script lang="ts">
  /**
   * **dev 调试区的外壳**（虚线框 + DEV 角标）。
   *
   * ## 这是个"槽"（Svelte 5 叫 snippet）
   *
   * 两种用法：
   *
   * ```svelte
   * <!-- 1. 带内容（各工具的调试组件用这个） -->
   * <DbgRow>
   *   <input ... />
   *   <button>▶ 打开文档</button>
   * </DbgRow>
   *
   * <!-- 2. 只有一句话（"还没接调试入口"用这个） -->
   * <DbgRow hint="（这个工具还没有调试入口）" />
   * ```
   *
   * ## 为什么外壳要做成一个组件
   *
   * 虚线框 / DEV 角标是**框架的视觉语言**，不是各工具的事。
   * 各写一遍必然有人写歪；而且 Svelte 的 scoped style 不跨组件共享，
   * 复制样式会出现"N 份几乎一样但细节不同的虚线框"。
   *
   * ⚠️ 这里**不判断 DEV_MODE** —— 那是 `ToolCard.svelte` 的事
   * （判断只写一处，别让每个工具各忘一次）。
   */
  import type { Snippet } from "svelte";

  let {
    children,
    hint,
  }: {
    /** 调试内容（不给就看 `hint`） */
    children?: Snippet;
    /** 没有内容时显示的一句话 */
    hint?: string;
  } = $props();
</script>

<div class="st-dbg" data-testid="tool-debug">
  <span class="st-dbg-tag">dev</span>
  {#if children}
    {@render children()}
  {:else if hint}
    <span class="st-dbg-hint">{hint}</span>
  {/if}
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
  .st-dbg-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
</style>
