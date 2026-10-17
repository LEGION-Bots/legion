<script lang="ts">
  /**
   * ⭐ **ToolCard —— 统一的外壳（框架层）**。
   *
   * ## 设计（2026-10-17 煊）：**槽在 tool 自己的组件里填，不是在这里填**
   *
   * ```svelte
   * <!-- lib/tools/legion_show/Tool.svelte -->
   * <ToolCard {tool} {onDone}>
   *   {#snippet setting()}
   *     <input bind:value={path} />        ← 这个工具自己的配置控件
   *   {/snippet}
   *   {#snippet debugPanel()}
   *     <button>▶ 打开文档</button>         ← 这个工具自己的调试操作
   *   {/snippet}
   * </ToolCard>
   * ```
   *
   * ## 这个设计解决了什么（煊的话）
   *
   * > 这样每个具体 toolcard 就不用管怎么切 isDev 了。
   * > 而且他们还可以把自己的工具配置 setting 控件定义在这里。
   *
   * ⇒ 三条好处：
   * 1. **`{#if DEV_MODE}` 只写在这个文件里** —— tool 作者根本不用想 dev/prod
   * 2. **一个 tool 一个文件** —— 设置控件 + 调试操作写在同一个地方，看得全
   * 3. 通用部分（外框 / 名字 / 摘要 / DEV 角标）不用每个 tool 重写
   *
   * ## ⚠️ 为什么不把槽开在调用方（SettingsPanel）
   *
   * 那样填槽的代码就变成 `{#if tool.name === 'xxx'}` 的分派 ⇒
   * **知识从注册表退回调用方**（正是上一轮清掉的老路）。
   *
   * 判据：**「从 N 个里选一个」用注册表；「同一处填空」用槽。**
   * 这里槽填在 **tool 自己的组件内部**，分派仍然在注册表 ⇒ 两层各管各的。
   */
  import { DEV_MODE } from "$lib/shell/shell.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { toolSummary } from "$lib/managers/tools";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import type { Snippet } from "svelte";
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
     * 不给 ⇒ 只显示 `description` 的摘要（大多数工具这样就够了）。
     * 给 ⇒ 摘要在上，你的控件在下。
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
</script>

<div class="tcard" data-testid="platform-tool" data-tool={tool.name}>
  <div class="tc-head">
    <span class="tc-badge">{t().settings.toolBadge}</span>
    <span class="tc-name">{tool.name}</span>
  </div>

  <!-- 摘要**永远显示**（它是"这工具干什么"，所有工具都该有） -->
  {#if tool.description}
    <div class="tc-body" title={tool.description}>{toolSummary(tool.description)}</div>
  {/if}

  <!-- 这个工具自己的配置控件（可选） -->
  {#if setting}
    <div class="tc-setting">
      {@render setting()}
    </div>
  {/if}

  <!-- ⭐ dev 调试区 —— **整个仓库里只有这一个地方判断 DEV_MODE** -->
  {#if DEV_MODE}
    <DbgRow>
      {#if debugPanel}
        {@render debugPanel()}
      {:else}
        <span class="tc-hint">{t().settings.noDebugYet}</span>
      {/if}
    </DbgRow>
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
  .tc-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .tc-badge {
    font-size: var(--fs-meta);
    color: var(--text-4);
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 0 5px;
  }
  .tc-name {
    font-family: var(--font-mono, ui-monospace, monospace);
    font-size: var(--fs-meta);
    color: var(--text-2);
  }
  .tc-body {
    margin-top: 8px;
    font-size: var(--fs-meta);
    color: var(--text-3);
    line-height: 1.55;
  }
  .tc-setting {
    margin-top: 11px;
  }
  .tc-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
</style>
