<script lang="ts">
  /**
   * 设置 · 平台工具 —— **2026-11-12 重做（#410 第 3 节）**。
   *
   * ## 这一页到底是什么
   *
   * 它自己的副标题写着「全体 agent 默认继承，不需要装」——
   * **没什么可配的**，所以它不是「设置项清单」，是**能力清单**。
   * 判据就来自这句话：一叠设置卡的形态适合 3~5 项，15 项要的是目录。
   *
   * ## 改了什么
   *
   * | | 改前 | 改后 |
   * |---|---|---|
   * | 形态 | 15 张独立卡（34px 间隔） | **3 组 × 紧凑行** |
   * | 高度 | 实测估算 **1606px** | 实测 **913px**（-43%） |
   * | 摘要 | `toolSummary(description)` —— **写给 agent 的话** | `t().settings.toolSummary[name]` —— 给人读的一句 |
   * | 基元 | 老 token（`--pane` / `--text-3` / `--fs-meta`） | 零 scoped CSS，全 shadcn + Tailwind |
   * | 拿不到清单 | 渲染一片空白（看着像界面坏了） | 明说 + 重试 |
   *
   * ## ⚠️ 三个刻意的决定
   *
   * ① **组空就不渲染** —— 否则会出现「待办 · 0」这种怪东西。
   * ② **数量从数组算，不写死 15** —— 平台加一个工具，这里自动多一行。
   * ③ **分组表在 `$lib/tools/registry.ts`**，不在这个文件 —— 跟「tool → 组件」
   *    同一层（呈现层知识）。这里只负责「按组切片 + 渲染」。
   *
   * ## ⚠️ 本组件仍然**不认识任何 tool 的名字**
   *
   * 查注册表：有专属组件用它，没有就走 GenericTool。
   * 加一条平台工具 = 加一条 core +（可选）登记一行 registry，这里一行不动。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import { toolComponentFor, toolGroupFor, TOOL_GROUP_ORDER, type ToolGroup } from "$lib/tools/registry";
  import GenericTool from "$lib/tools/GenericTool.svelte";
  import * as Card from "$lib/components/ui/card/index.js";
  import { Button } from "$lib/components/ui/button/index.js";

  let { onDone }: { onDone: () => void } = $props();

  let platformTools = $state<ToolDescriptor[]>([]);
  /** IPC 失败了没有 —— 跟「清单是空的」要分开，前者该让人知道并重试 */
  let failed = $state(false);
  let loading = $state(true);

  async function load() {
    loading = true;
    failed = false;
    try {
      const r = await ipc.call("listPlatformTools", {});
      platformTools = r.tools;
    } catch {
      /*
       * ⚠️ 原来这里是 `platformTools = []` 然后照常渲染 —— 结果是一片空白
       *    加一个标题，用户会以为界面坏了。
       *    ⇒ 记下失败，界面上明说 + 给一个重试。
       */
      failed = true;
      platformTools = [];
    } finally {
      loading = false;
    }
  }

  onMount(load);

  /** 组名 / 副标题 —— 用 switch 而不是拼 key（拼 key 过不了类型检查）。 */
  function groupText(g: ToolGroup): { name: string; sub: string } {
    const s = t().settings;
    switch (g) {
      case "present":
        return { name: s.toolGroupPresent, sub: s.toolGroupPresentSub };
      case "self":
        return { name: s.toolGroupSelf, sub: s.toolGroupSelfSub };
      case "todo":
        return { name: s.toolGroupTodo, sub: s.toolGroupTodoSub };
      default:
        return { name: s.toolGroupOther, sub: s.toolGroupOtherSub };
    }
  }

  /**
   * 按组切片。**空组直接滤掉** —— 不渲染「某组 · 0」。
   *
   * ⚠️ 组的顺序由 `TOOL_GROUP_ORDER` 定（不是 alphabet / 不是出现顺序）：
   *    「呈现 → 自查 → 待办 → 其他」，其他永远吊在最后。
   */
  const groups = $derived(
    TOOL_GROUP_ORDER.map((id) => ({
      id,
      tools: platformTools.filter((tool) => toolGroupFor(tool.name) === id),
    })).filter((g) => g.tools.length > 0),
  );
</script>

<section class="flex flex-col gap-5">
  <header class="flex flex-col gap-1">
    <h2 class="text-base font-semibold">{t().settings.navTools}</h2>
    <p class="text-muted-foreground text-sm">{t().settings.toolsSub}</p>
  </header>

  {#if failed}
    <!--
      ⚠️ 失败态要**说清楚**。原来这里是「渲染一个空列表」——
         标题 + 空白，看着像这一页坏了，但其实是 IPC 挂了。
    -->
    <Card.Root class="[--card-spacing:--spacing(5)]">
      <Card.Content class="flex items-center gap-3">
        <span class="text-muted-foreground text-sm">{t().settings.toolsEmpty}</span>
        <Button variant="outline" size="sm" onclick={load}>{t().settings.toolsRetry}</Button>
      </Card.Content>
    </Card.Root>
  {:else if loading}
    <!-- 首帧：什么都不画（比画一个「0 个工具」的假状态诚实） -->
    <div class="h-2"></div>
  {:else}
    {#each groups as g (g.id)}
      <Card.Root class="[--card-spacing:--spacing(5)]">
        <Card.Content class="flex flex-col gap-0.5">
          <div class="mb-1.5 flex items-baseline gap-2">
            <span class="text-sm font-semibold">{groupText(g.id).name}</span>
            <span class="text-muted-foreground text-xs">{groupText(g.id).sub}</span>
            <span class="text-muted-foreground bg-muted ml-auto rounded-full px-2 py-px text-[11px]">
              {g.tools.length}
            </span>
          </div>

          {#each g.tools as tool (tool.name)}
            <!--
              ⭐ 一个工具一行 —— **这里不认识任何 tool 的名字**。
                 查注册表：有专属组件用它，没有就走 GenericTool。
                 dev 调试区由 `ToolCard` 内部决定（`{#if DEV_MODE}` 只写在那里）。
                 ⇒ 加平台工具 = 加一条 core +（可选）登记一行 registry，这里一行不动。
            -->
            {@const Entry = toolComponentFor(tool.name) ?? GenericTool}
            <Entry {tool} {onDone} />
          {/each}
        </Card.Content>
      </Card.Root>
    {/each}
  {/if}
</section>
