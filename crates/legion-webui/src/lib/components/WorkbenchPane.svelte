<script lang="ts">
  import type { WorkbenchTab } from "$lib/shell/shell.svelte";
  import { createWorkbenchSessions } from "$lib/workbench/sessions.svelte";
  import type { WorkbenchTarget } from "$lib/workbench/sessions.svelte";

  let {
    tabs,
    activeTabId,
    onSelect,
    onClose,
  }: {
    tabs: WorkbenchTab[];
    activeTabId: string | null;
    onSelect: (id: string) => void;
    onClose: (id: string) => void;
  } = $props();

  const active = $derived(tabs.find((t) => t.id === activeTabId) ?? null);

  /** 会话管理器（模块级单例：状态不住组件里） */
  const sessions = createWorkbenchSessions();

  let frameEl = $state<HTMLIFrameElement>();

  /**
   * ⚠️ 唯一的 $effect —— 只做「把当前 tab + iframe 同步给会话」。
   *
   * 铁律（踩过坑）：**这里绝不能读 `sessions` 的任何状态**。
   * 上一版在这读了 `logs` 又写 `logs` → 无限循环 → 页面卡死。
   */
  $effect(() => {
    const tab = active;
    const el = frameEl;
    if (!tab?.mcp || !el) return;
    const target: WorkbenchTarget = {
      id: tab.id,
      serverUrl: tab.mcp.serverUrl,
      tool: tab.mcp.tool,
      viewUrl: tab.url,
    };
    sessions.sync(target, el);
  });

  /**
   * ⚠️ 隔离：iframe 的 sandbox 属性。
   *
   * 值取自 MCP Apps 官方 host 的实测（docs/design.md D11）。
   * ⚠️ 同源时 `allow-same-origin + allow-scripts` 会让 sandbox 形同虚设
   * （父页能读子页 DOM —— 实测过）。所以 View 必须走**独立源**（这里是 :8089）。
   */
  const SANDBOX =
    "allow-forms allow-popups allow-popups-to-escape-sandbox allow-same-origin allow-scripts";
</script>

<section class="pane workbench">
  <div class="tabs">
    {#each tabs as t (t.id)}
      <div class="tab-wrap">
        <button
          class="tab"
          class:active={t.id === activeTabId}
          data-tab={t.id}
          onclick={() => onSelect(t.id)}
        >
          {t.title}
        </button>
        <button
          class="tab-x"
          aria-label="关闭"
          title="关闭"
          onclick={() => onClose(t.id)}
        >
          ✕
        </button>
      </div>
    {/each}
    <button class="tab-add" aria-label="打开工作台">＋</button>
  </div>

  <div class="toolbar">
    <span class="nav-btn">◀</span>
    <span class="nav-btn">▶</span>
    <span class="nav-btn">⟳</span>
    <div class="url">{active ? active.url : "legion://workbench"}</div>
    {#if active?.mcp}
      {@const st = sessions.get(active.id)}
      <span class="badge" data-status={st.status}>
        {#if st.status === "connecting"}连接中…
        {:else if st.status === "ready"}已点亮
        {:else if st.status === "error"}出错
        {:else}—{/if}
      </span>
    {/if}
  </div>

  <div class="page">
    {#if active}
      <!-- {#key}：切 tab 时重建 iframe，避免上一块 View 的 bridge 残留 -->
      {#key active.id}
        <iframe
          bind:this={frameEl}
          class="frame"
          title={active.title}
          sandbox={SANDBOX}
        ></iframe>
      {/key}

      {#if active.mcp && sessions.get(active.id).status === "error"}
        {@const st = sessions.get(active.id)}
        <div class="overlay">
          <p>工作台挂载失败</p>
          <code>{st.message}</code>
          <small>server（:3001）/ View（:8089）都起着吗？</small>
        </div>
      {/if}
    {:else}
      <p class="blank">没有打开的工作台<br /><small>点左侧工作台图标</small></p>
    {/if}
  </div>

  {#if active?.mcp && sessions.get(active.id).logs.length}
    <div class="logs scroll" data-dev-panel>
      {#each sessions.get(active.id).logs as l, i (i)}
        <div class="log-line">{l}</div>
      {/each}
    </div>
  {/if}
</section>

<style>
  .workbench {
    flex: 1 1 340px;
    min-width: 260px;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .tabs {
    height: 52px;
    flex: 0 0 52px;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 12px;
    border-bottom: 1px solid var(--border-soft);
    overflow-x: auto;
  }

  .tab-wrap {
    position: relative;
    display: flex;
    align-items: center;
    flex: 0 0 auto;
  }

  .tab {
    height: 32px;
    padding: 0 26px 0 15px;
    border-radius: 9px;
    border: 1px solid transparent;
    background: #191920;
    color: #83838d;
    font-size: 13px;
    white-space: nowrap;
    cursor: pointer;
  }

  .tab.active {
    background: rgba(245, 165, 36, 0.13);
    border-color: rgba(245, 165, 36, 0.4);
    color: #efb45c;
  }

  .tab-x {
    position: absolute;
    right: 6px;
    width: 18px;
    height: 18px;
    border: 0;
    background: transparent;
    color: inherit;
    opacity: 0.35;
    font-size: 10px;
    cursor: pointer;
    border-radius: 4px;
  }

  .tab-x:hover {
    opacity: 1;
    background: rgba(255, 255, 255, 0.06);
  }

  .tab-add {
    flex: 0 0 auto;
    width: 30px;
    height: 30px;
    border-radius: 9px;
    border: 0;
    background: transparent;
    color: #6e6e78;
    font-size: 16px;
    cursor: pointer;
  }

  .tab-add:hover {
    background: #191920;
    color: var(--text-2);
  }

  .toolbar {
    height: 38px;
    flex: 0 0 38px;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0 14px;
    border-bottom: 1px solid var(--border-soft);
    color: #6e6e78;
    font-size: 12.5px;
  }

  .nav-btn {
    opacity: 0.5;
    cursor: default;
  }

  .url {
    flex: 1;
    height: 25px;
    border-radius: 13px;
    background: #191920;
    border: 1px solid #24242c;
    display: flex;
    align-items: center;
    padding: 0 12px;
    font-size: 12px;
    color: #6d6d77;
    overflow: hidden;
    white-space: nowrap;
  }

  .badge {
    flex: 0 0 auto;
    font-size: 11px;
    padding: 3px 9px;
    border-radius: 10px;
    border: 1px solid #2a2a33;
    color: var(--text-3);
  }
  .badge[data-status="ready"] {
    border-color: rgba(125, 216, 125, 0.45);
    color: var(--ok);
  }
  .badge[data-status="error"] {
    border-color: rgba(224, 108, 117, 0.5);
    color: var(--danger);
  }

  .page {
    position: relative;
    flex: 1;
    min-height: 0;
    background: var(--sunken-2);
    overflow: hidden;
  }

  .frame {
    width: 100%;
    height: 100%;
    border: 0;
    display: block;
    background: #fff;
  }

  .overlay {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    background: rgba(8, 8, 10, 0.93);
    color: var(--danger);
    font-size: 13px;
    text-align: center;
    padding: 20px;
  }

  .overlay code {
    color: var(--text-3);
    font-size: 11.5px;
    max-width: 100%;
    overflow-wrap: anywhere;
  }

  .overlay small {
    color: var(--text-4);
    font-size: 11px;
  }

  .blank {
    color: var(--text-4);
    font-size: 13px;
    text-align: center;
    margin-top: 30%;
    line-height: 1.8;
  }

  .blank small {
    color: #44444c;
  }

  /* 预研期的宿主日志（握手 / 喂数据），验完可删 */
  .logs {
    flex: 0 0 104px;
    border-top: 1px solid var(--border-soft);
    background: #0c0c10;
    padding: 6px 12px;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 10.5px;
    line-height: 1.6;
    color: #6f8f6f;
  }

  .log-line {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
</style>
