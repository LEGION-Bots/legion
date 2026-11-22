<script lang="ts">
  /**
   * ⭐ **住户** —— tab 里那个 app 的界面。
   *
   * ## 2026-11-22：假数据退役，改走**真 host**
   *
   * 之前这里画的是 `fixtures.ts` 的 `demo`（sub / stats / rows 三个编出来的字段）。
   * 那批数据已经删了 —— 判据很简单：**画出来的东西背后要有真的 server**，
   * 否则它就是在替一个不存在的应用许愿。
   *
   * 现在只有两条路：
   *
   * | `app.mcp` | 画什么 |
   * |---|---|
   * | 有 | `<iframe>` + `runtimes.sync()` —— 真连接、真握手、真渲染 |
   * | 没有 | 一行实话：「这个工作台还没有对应的 MCP server」 |
   *
   * ## ⚠️ 这一层**不负责**「有哪些 app」
   *
   * tab 里的 app 从 `store` 的 `activeApp` 来，而 `store` 的目录是
   * `fixtures.ts` 的 `WORKBENCHES`。**目录从哪发现**（`tools/list` 扫 `ui://`）
   * 是另一件事 —— 它卡在「工作台形态」那个决定上（内置 / 本地 / 云端怎么区分、
   * 怎么注册），2026-11-15 `209b587` 把内置 server 的注册接线拆掉时说的就是这条。
   *
   * ⇒ 本组件只回答「给我一个 app，我怎么把它挂起来」，**不回答「目录该有谁」**。
   *
   * ## ⚠️ 为什么 `agentId` 必须有
   *
   * `runtimes` 的实例是 **(会话, 工作台)** 各一份（2026-10-16 定案：可能存在
   * agent token 区分身份 ⇒ 跨会话不共用）。所以 `sync()` 的 target 里必须带
   * `agentId`；没有它就只能显示「还没选中会话」，不能编一个。
   *
   * ## 这里**测不到**的东西（别假装覆盖了）
   *
   * `runtimes.sync()` 是在 `$effect` 里调的，而 `$effect` **不在 SSR 里跑**。
   * 所以 `dock.test.ts` 只能验 DOM 形状；「sync 真被调用、iframe 真拿到内容」
   * 走真浏览器验（PR 里贴了截图 + 面板读数）。
   */
  import type { Workbench } from "$lib/workbench/model";
  import { getWorkbenchRuntimes } from "$lib/workbench/runtimes.svelte";
  import { t } from "$lib/i18n/index.svelte";

  interface Props {
    app: Workbench;
    /** 实例所属会话。`null` = 还没选中 agent（新装 / profiles 目录空） */
    agentId: string | null;
  }

  let { app, agentId }: Props = $props();

  const runtimes = getWorkbenchRuntimes();

  /**
   * 挂载目标。没有 `mcp` 或没有 `agentId` ⇒ `null` ⇒ **不挂 iframe**。
   *
   * ⚠️ 抽成 `$derived` 而不是在 `$effect` 里现算：effect 只依赖它和 `frame`，
   * 依赖面收窄了，不会因为别处的状态变化重跑。
   */
  const target = $derived(
    app.mcp && agentId
      ? { agentId, id: app.id, serverId: app.mcp.serverId, tool: app.mcp.tool }
      : null,
  );

  /**
   * 运行态。
   *
   * ⚠️⚠️ **只在模板里读，别塞进 `$effect`** —— `sync()` 会写这份状态，
   * 在 effect 里读它就成环（`runtimes.svelte.ts` 文件头写着这条）。
   */
  const session = $derived(agentId ? runtimes.get(agentId, app.id) : null);

  /** iframe 元素 —— `sync()` 拿它去挂 View */
  let frame = $state<HTMLIFrameElement | null>(null);

  $effect(() => {
    if (target && frame) runtimes.sync(target, frame);
  });
</script>

<div
  class="rs"
  data-testid="dock-resident"
  data-app={app.id}
  data-status={app.mcp ? (session?.status ?? "idle") : "no-mcp"}
>
  <header class="rs-head">
    <span class="rs-badge" aria-hidden="true">{app.badge}</span>
    <span class="rs-name">{app.name}</span>
    {#if app.mcp}
      <span class="rs-src" title={app.mcp.serverId}>{app.mcp.serverId}</span>
    {/if}
  </header>

  {#if !app.mcp}
    <!--
      目录占位：这个 app 还没有对应的 MCP server。
      ⚠️ 别在这里补一段「示例内容」—— 那正是 2026-11-22 删掉的假数据。
    -->
    <p class="rs-needs" data-testid="dock-resident-no-mcp">{t().dock.needsMount}</p>
  {:else if !target}
    <p class="rs-needs" data-testid="dock-resident-no-agent">{t().dock.needsAgent}</p>
  {:else}
    <!--
      ⭐ iframe **从第一帧就存在**（`sync` 要拿它），内容由 host 填。
      状态不是 ready 时它有可能是空的 —— 那时上面盖一层说明，不盖就是一片白。
    -->
    <div class="rs-view">
      <iframe bind:this={frame} title={app.name} class="rs-frame"></iframe>
    </div>

    {#if session?.status !== "ready"}
      <div class="rs-status" data-testid="dock-resident-status">
        {#if session?.status === "error"}
          <p class="rs-err">{session.message}</p>
        {:else}
          <p class="rs-hint">{t().dock.connecting}</p>
        {/if}
      </div>
    {/if}
  {/if}
</div>

<style>
  .rs {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .rs-head {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-3) var(--sp-4) 0;
  }

  .rs-badge {
    display: grid;
    place-items: center;
    width: var(--sp-5);
    height: var(--sp-5);
    font-size: var(--fs-meta);
    font-weight: var(--fw-strong);
    color: var(--text-2);
    background: var(--sunken);
    border-radius: var(--radius-sm);
  }

  .rs-name {
    font-size: var(--fs-name);
    font-weight: var(--fw-strong);
    color: var(--text-1);
  }

  .rs-src {
    margin-left: auto;
    font-size: var(--fs-label);
    color: var(--text-5);
    background: var(--sunken);
    padding: 0 var(--sp-1);
    border-radius: var(--radius-sm);
  }

  .rs-view {
    flex: 1;
    min-height: 0;
    margin-top: var(--sp-2);
    display: flex;
  }

  .rs-frame {
    flex: 1;
    min-height: 0;
    width: 100%;
    border: 0;
    background: var(--pane);
  }

  /**
   * ⚠️ 浮在 iframe 上面（不是挤掉它）：`sync()` 已经在往里投内容了，
   * 挪走 iframe 会让这一帧的握手白做。
   */
  .rs-status {
    position: absolute;
    left: var(--sp-4);
    right: var(--sp-4);
    top: calc(var(--sp-3) + var(--sp-5) + var(--sp-2));
    padding: var(--sp-2);
    background: var(--pane);
    border: 1px solid var(--border-soft);
    border-radius: var(--radius-sm);
  }

  .rs-hint {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .rs-err {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--danger);
    white-space: pre-wrap;
  }

  .rs-needs {
    margin: 0;
    padding: var(--sp-3) var(--sp-4) var(--sp-4);
    font-size: var(--fs-meta);
    color: var(--text-5);
  }
</style>
