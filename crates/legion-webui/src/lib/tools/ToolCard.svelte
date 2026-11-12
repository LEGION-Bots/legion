<script lang="ts">
  /**
   * ⭐ **ToolCard —— 一个平台工具 = 一行**（2026-11-12 重做，#410 第 3 节）。
   *
   * ## 改了什么：从「一张卡」变成「一行」
   *
   * 原来每个工具是一张独立的卡（`border` + `padding: 13px 15px` +
   * `margin-bottom: 10px`）。15 个工具就是 15 张卡 ——
   * 实测单张 73px + 34px 间隔（那 34px 是**三层间距叠出来**的：
   * 内容区 `gap-4` 16px + section `gap-6` 24px + 这张卡自己的 `margin-bottom` 10px）。
   *
   * ⇒ 15 项估算 **1606px**；改成行之后三组卡片实测 **913px**（-43%）。
   *
   * ## 但这个文件的三件事**一件没改**（这是它存在的理由）
   *
   * | 责任 | 为什么还归这里 |
   * |---|---|
   * | `{#if DEV_MODE}` **只写这一处** | tool 作者写 `debugPanel` 时压根不用想 dev/prod |
   * | `setting` 槽 | 这个工具**自己的配置控件**（可选；现在几乎没有真配置） |
   * | `debugPanel` 槽 | 这个工具**自己的调试操作**（可选；只在 dev 渲染） |
   *
   * ## 摘要从哪来（⚠️ 这里有个语义转换）
   *
   * 显示的是 **`t().settings.toolSummary[tool.name]`** —— 一句**给人读**的话，
   * **不是** `tool.description`。
   *
   * 后者是写给 agent 的（「这是你的眼睛」「你上次接了没做完」），
   * 直接放在给人看的设置页里，读者错位。
   * 没登记摘要的工具才 fallback 回 `toolSummary(description)`（还是能用，只是语气不对）。
   */
  import { DEV_MODE } from "$lib/shell/shell.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { toolSummary } from "$lib/managers/tools";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import type { Snippet } from "svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import DbgRow from "./DbgRow.svelte";

  let {
    tool,
    setting,
    debugPanel,
    onDone,
  }: {
    tool: ToolDescriptor;
    /**
     * 这个工具**自己的配置控件**（可选）。
     *
     * ⚠️ 在 dev 展开区里渲染 —— 正式态的「一行」里放不下控件，
     *    而且现在真正有配置项的工具有 0 个。
     */
    setting?: Snippet;
    /**
     * 这个工具**自己的调试操作**（可选）。
     *
     * ⚠️ **只在 dev 构建里渲染** —— 你在 tool 组件里写它时不用管这件事，
     * 这个文件负责（`{#if DEV_MODE}` 只写一处）。
     */
    debugPanel?: Snippet;
    /** 干完一件事要关面板时调（例如打开文档后关掉设置） */
    onDone?: () => void;
  } = $props();

  /** dev 态：这一行的调试区展开了没有。正式态永远是 false（没有按钮能点它）。 */
  let open = $state(false);

  /** 有槽才给「调试」按钮 —— 什么都没接的工具不该有一个点了没反应的按钮。 */
  const hasDebug = $derived(!!debugPanel || !!setting);

  /** ⭐ 给人读的那一句：先查 i18n 表，没有才 fallback 到 agent 的 description。 */
  const summary = $derived(
    t().settings.toolSummary[tool.name] ??
      (tool.description ? toolSummary(tool.description) : ""),
  );
</script>

<div
  class="hover:bg-muted -mx-2.5 flex items-start gap-3 rounded-lg px-2.5 py-2"
  data-testid="platform-tool"
  data-tool={tool.name}
>
  <span class="w-44 shrink-0 font-mono text-xs break-all">{tool.name}</span>

  <!-- 完整 description 挂在 title 上 —— 想看它给 agent 的原文，悬停就有 -->
  <span class="text-muted-foreground min-w-0 flex-1 text-[0.8125rem] leading-snug" title={tool.description ?? ""}>
    {summary}
  </span>

  <!-- ⭐ dev 调试区 —— **整个仓库里只有这一个地方判断 DEV_MODE** -->
  {#if DEV_MODE && hasDebug}
    <Button
      variant="ghost"
      size="xs"
      class="text-muted-foreground shrink-0"
      aria-expanded={open}
      onclick={() => (open = !open)}
    >
      {open ? t().settings.toolDebugCollapse : t().settings.toolDebug}
    </Button>
  {/if}
</div>

{#if DEV_MODE && open}
  <DbgRow class="ml-46.5 mr-0 mb-1">
    {#if setting}
      {@render setting()}
    {/if}
    {#if debugPanel}
      {@render debugPanel()}
    {:else if !setting}
      <span class="text-muted-foreground text-xs">{t().settings.noDebugYet}</span>
    {/if}
  </DbgRow>
{/if}
