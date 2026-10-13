<script lang="ts">
  import type { WorkbenchTab } from "$lib/shell/shell.svelte";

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

  /**
   * ⚠️ 隔离：iframe 用 sandbox 属性锁住。
   *
   * 这些值取自 MCP Apps 官方 host 的实测（见 docs/design.md D11）：
   *   sandbox="allow-forms allow-popups allow-popups-to-escape-sandbox
   *            allow-same-origin allow-scripts"
   *
   * ⚠️ 注意：allow-same-origin + allow-scripts 同时给，sandbox 的隔离会被削弱
   * （页面可以用 JS 拿到自己的 origin）。官方 host 这么用是因为它走 sandbox-proxy
   * 做了跨 origin 隔离；**legion 是 desktop host 直接渲染（见 D11），
   * 所以第一版先照抄，等接真工作台时再收紧**。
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
    <div class="url">{active ? active.url : "ides://workbench"}</div>
  </div>

  <div class="page">
    {#if active}
      <!-- 工作台页面：将来是 MCP Apps 的 ui:// 资源 -->
      <iframe
        class="frame"
        title={active.title}
        src={active.url}
        sandbox={SANDBOX}
      ></iframe>
    {:else}
      <p class="blank">没有打开的工作台<br /><small>点左侧工作台图标</small></p>
    {/if}
  </div>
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
    gap: 14px;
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
    background: var(--sunken-2);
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
</style>
