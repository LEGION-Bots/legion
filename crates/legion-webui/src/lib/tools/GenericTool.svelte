<script lang="ts">
  /**
   * **通用 Tool** —— 没在注册表里登记的 tool 走这个。
   *
   * ⭐ 它存在是为了让「加一个平台工具 = 只写 core」成立：
   * 只要 `ToolDescriptor` 有 `name` + `description`，界面上就有一张能看的卡
   * （由 `ToolCard` 渲染名字 + 摘要 + 「还没有调试入口」）。
   *
   * 这里只做一件事：把 `tool` 转给 `ToolCard`，不填任何槽。
   */
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import ToolCard from "./ToolCard.svelte";

  let { tool, onDone }: { tool: ToolDescriptor; onDone: () => void } = $props();
</script>

<ToolCard {tool} {onDone} />
