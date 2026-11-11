<script lang="ts">
  /**
   * 设置 · 平台工具 —— 从 `SettingsPanel.svelte` 抽出来的（2026-11-11，#386）。
   *
   * ⭐ **工具清单从平台读，不是前端写死的**（2026-10-16，provider 第一跳）。
   *    判据：工具的定义权在平台（`legion-core` 的 `PlatformToolset`），
   *    前端只是消费者 ⇒ 加一条平台工具，这个界面**一行不用改**就多出一张卡。
   *
   * ⚠️ 本组件**不认识任何 tool 的名字**：查注册表，有专属组件用它，没有就走 GenericTool。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import { toolComponentFor } from "$lib/tools/registry";
  import GenericTool from "$lib/tools/GenericTool.svelte";

  let { onDone }: { onDone: () => void } = $props();

  let platformTools = $state<ToolDescriptor[]>([]);

  onMount(async () => {
    try {
      const r = await ipc.call("listPlatformTools", {});
      platformTools = r.tools;
    } catch {
      // 拿不到就当没有 —— 设置界面不该因为一条 IPC 失败而整页崩
      platformTools = [];
    }
  });
</script>

<section class="flex flex-col gap-6">
  <header class="flex flex-col gap-1">
    <h2 class="text-base font-semibold">{t().settings.navTools}</h2>
    <p class="text-muted-foreground text-sm">{t().settings.toolsSub}</p>
  </header>

  <!-- ⭐ 平台工具清单：**从平台读**（不是前端写死的） -->
  {#each platformTools as tool (tool.name)}
    <!-- ⭐ 一张 tool 卡 —— **这里不认识任何 tool 的名字**。
         查注册表：有专属组件用它，没有就走 GenericTool。
         dev 调试区由 `ToolCard` 内部决定（`{#if DEV_MODE}` 只写在那里）。
         ⇒ 加平台工具 = 加一条 core +（可选）登记一行 registry，这里一行不动。

         ⚠️ `Entry` 组件**还是老的**（`GenericTool` / 各 tools/*.svelte 有自己的
            scoped CSS 和老 token）。#386 下一步：它们内部也换成 shadcn。 -->
    {@const Entry = toolComponentFor(tool.name) ?? GenericTool}
    <Entry {tool} {onDone} />
  {/each}
</section>
