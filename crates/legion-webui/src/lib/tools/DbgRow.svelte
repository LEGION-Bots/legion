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
   *   <Input ... />
   *   <Button>▶ 打开文档</Button>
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
   *
   * ## 2026-11-12：零 scoped CSS
   *
   * 原来这套 `.st-dbg` 用老 token（`--border` / `--sunken` / `--fs-meta` /
   * `--r-sm`）。现在全 Tailwind —— 跟设置页其它 section 一致。
   */
  import type { Snippet } from "svelte";
  import { cn } from "$lib/utils.js";

  let {
    children,
    hint,
    class: className,
  }: {
    /** 调试内容（不给就看 `hint`） */
    children?: Snippet;
    /** 没有内容时显示的一句话 */
    hint?: string;
    /** 外部补的布局类（调用方要控制位置时用） */
    class?: string;
  } = $props();
</script>

<div
  class={cn(
    "border-border bg-muted/40 mt-1 flex flex-wrap items-center gap-2.5 rounded-lg border border-dashed px-3 py-2.5",
    className,
  )}
  data-testid="tool-debug"
>
  <span
    class="text-muted-foreground border-border rounded-sm border px-1.5 py-px text-[10px] uppercase tracking-wider"
  >
    dev
  </span>
  {#if children}
    {@render children()}
  {:else if hint}
    <span class="text-muted-foreground text-xs">{hint}</span>
  {/if}
</div>
