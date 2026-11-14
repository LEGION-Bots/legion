<script lang="ts">
  /**
   * ⭐ **MCP 管理** —— 平台模块（issue #355）。
   *
   * ## 三个视图
   *
   * | 视图 | 回答什么 | 对应哪层真值 |
   * |---|---|---|
   * | 发现 | 有什么可装的、它是干嘛的 | Hub（⚠️ 不可信） |
   * | 已安装 | 我装的怎么样、要花多少 | Installed + Runtime（真值） |
   * | 订阅 | 这些「可装的」从哪来 | Hub 的来源管理 |
   *
   * ## ⚠️ tab 放内容区头部，不放面板标题栏
   *
   * `PlatformPanel` 的 `actions` 是**标题栏右侧**（被 `flex:1` 推到底）。
   * 三个视图切换跟「待办」里的「列表 / 看板」是同一层 ——
   * 按 `platform-module-dev` §2「两层头部分工」，它属于**内容区头部**。
   *
   * ## ⚠️ 数据是临时的
   *
   * 前端 IPC 还没有 mcp 命令。发现用 `FakeHubSource`（换真源时前端一行不用改），
   * 已安装走真 IPC（`McpServerView`），不再有 mock。
   */
  import { onMount } from "svelte";

  import PlatformPanel from "$lib/components/PlatformPanel.svelte";
  import { t } from "$lib/i18n/index.svelte";

  import { mcpStore, MCP_VIEWS } from "./store.svelte";
  import type { McpView } from "./store.svelte";
  import HubView from "./views/HubView.svelte";
  import InstalledView from "./views/InstalledView.svelte";
  import SubsView from "./views/SubsView.svelte";

  /** 视图 id → 显示名（走 i18n，不许硬编码） */
  function viewLabel(v: McpView): string {
    const m = t().mcp;
    if (v === "hub") return m.viewHub;
    if (v === "installed") return m.viewInstalled;
    return m.viewSubs;
  }

  /** tab 上的计数 —— ⚠️ 只给「有意义的」两栏加，发现那栏计数会一直变（搜索/筛选） */
  function viewCount(v: McpView): number | null {
    // ⚠️ 用 `installedVisible` 不是 `installed` —— 后者含内置的（stopwatch / demo），
    //    那些不出现在列表里，计数带它们就是「说 10 个只显示 8 个」。
    if (v === "installed") return mcpStore.installedVisible.length;
    // ⚠️ 真源数，不是 `FAKE_SOURCES.length`（那是写死的 3 —— 截图里那个假「订阅 3」）
    if (v === "subs") return mcpStore.registries.length;
    return null;
  }

  /**
   * 首次打开拉一次发现数据。
   *
   * ⚠️ 别放 `$effect` —— 那样每次视图切换都会重拉。
   * 只在挂载时拉，用户点「刷新」才重拉。
   */
  onMount(() => {
    if (mcpStore.hubEntries.length === 0) {
      void mcpStore.loadHub();
    }
    /*
     * ⭐ **已安装也要在挂载时拉**（#473 / S3）。
     *
     * ⚠️ 这一步我之前漏了 —— `loadInstalled()` 写好了、没人调，
     * 界面就一直是「已安装 0」（初始值是空数组）。
     * **「函数存在」≠「它会被调」** —— 跟前面几次撞的“代码有、数据没到”同一个形状。
     *
     * 为什么不放在「切到已安装 tab 时」再拉：
     * tab 上的数字（`已安装 N`）也得是真数 —— 否则就是现在那个假的 「3」。
     */
    void mcpStore.loadInstalled();
  });
</script>

<PlatformPanel title={t().mcp.title}>
  <div class="wrap">
    <!-- ── 内容区头部：三视图切换 + 操作 ── -->
    <div class="chead">
      <div class="seg">
        {#each MCP_VIEWS as v (v)}
          <button
            class="tab"
            class:on={mcpStore.view === v}
            onclick={() => mcpStore.setView(v)}
          >
            {viewLabel(v)}
            {#if viewCount(v) !== null}
              <span class="n">{viewCount(v)}</span>
            {/if}
          </button>
        {/each}
      </div>

      <div class="rt">
        {#if mcpStore.view === "hub"}
          <button class="btn ghost" onclick={() => mcpStore.loadHub()}>
            {t().mcp.recheck}
          </button>
        {:else if mcpStore.view === "installed"}
          <button class="btn ghost" onclick={() => mcpStore.loadHub()}>
            {t().mcp.recheck}
          </button>
        {/if}
      </div>
    </div>

    <!-- ── 内容区 ── -->
    <div class="cbody">
      {#if mcpStore.view === "hub"}
        <HubView />
      {:else if mcpStore.view === "installed"}
        <InstalledView />
      {:else}
        <SubsView />
      {/if}
    </div>
  </div>
</PlatformPanel>

<style>
  /**
   * ⚠️ `flex: 1; min-height: 0` 必须给 —— `PlatformPanel` 的 `.panel-body` 是 flex 容器，
   * 内容根元素不加这两条就只按自身高度长，底部留一大片空白（实测踩过）。
   */
  .wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  /* ── 内容区头部 ── */
  .chead {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    /* spacing-exempt: 18px 是 PlatformPanel 的硬约束（跟标题文字对齐），不是间距刻度 */
    padding: var(--sp-2) var(--sp-4) var(--sp-2) var(--sp-4);
    border-bottom: 1px solid var(--border-soft);
  }

  .seg {
    display: flex;
    gap: var(--sp-1);
    background: var(--sunken);
    padding: var(--sp-1);
    border-radius: var(--r-sm);
  }

  .tab {
    border: 0;
    background: transparent;
    color: var(--text-3);
    font: inherit;
    font-size: var(--fs-body);
    padding: var(--sp-1) var(--sp-3);
    border-radius: 6px;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    transition: color 0.14s;
  }

  .tab:hover {
    color: var(--text-1);
  }

  .tab.on {
    background: var(--pane);
    color: var(--text-1);
    box-shadow: var(--shadow-sm);
  }

  .tab .n {
    font-size: var(--fs-caption);
    color: var(--text-4);
  }

  .tab.on .n {
    color: var(--text-3);
  }

  .rt {
    margin-left: auto;
    display: flex;
    gap: var(--sp-1);
  }

  .btn {
    border: 1px solid var(--border-strong);
    background: var(--pane);
    color: var(--text-2);
    font: inherit;
    font-size: var(--fs-caption);
    padding: var(--sp-1) var(--sp-3);
    border-radius: var(--r-sm);
    cursor: pointer;
    transition: 0.14s;
  }

  .btn:hover {
    border-color: var(--border-2);
    color: var(--text-1);
  }

  .btn.ghost {
    border-color: transparent;
    color: var(--text-3);
  }

  .btn.ghost:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  /* ── 内容区：自己滚 ── */
  .cbody {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    /* spacing-exempt: 18px 对齐标题（PlatformPanel 硬约束） */
    padding: var(--sp-3) var(--sp-4) var(--sp-4);
  }
</style>
