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
  import ServerDetail from "./views/ServerDetail.svelte";
  import InstalledView from "./views/InstalledView.svelte";
  import SubsView from "./views/SubsView.svelte";
  import InstallDialog from "./InstallDialog.svelte";
  import RemoveDialog from "./RemoveDialog.svelte";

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
     *
     * ## ⚠️ 2026-11-15 补：#524 的对账就跑在这个命令里
     *
     * `list_mcp_servers` 现在会先 `sync_from_disk` ⇒ **只有调它才会对账**。
     * 所以“只在 onMount 拉” 就意味着“只有重新挂载面板才会对账”：
     *
     * | 改完 toml 之后 | 结果 |
     * |---|---|
     * | 关掉面板再打开（重挂载） | ✅ 生效 |
     * | 只切了个 tab | ❌ 旧值 |
     *
     * 那是真的踩到过（煊 18:42 那次）。
     * ⇒ 切到「已安装」tab 时**再拉一次** —— 那正是最可能刚改完文件的时刻。
     * 代价是一次 IPC（服务端只扫 8 个小 toml），比“看到旧值”便宜得多。
     */
    void mcpStore.loadInstalled();

    /*
     * ⭐ **agent 身份也在这里拉一次**（#473，分组头的头像 + 名字）。
     *
     * 跟 `loadInstalled` 同一个时机：一次 IPC，换来分组头有头像。
     * 不跟着 tab 切重拉 —— 头像是很少变的东西，改名/换头像后
     * 重新打开面板就自然刷新了。
     */
    void mcpStore.loadAgents();

    /*
     * ⭐⭐ **「在飞」那一列要每秒重拉**（#858）—— 逻辑在 store 里，这里只负责
     * 「面板活着的时候才转」。
     *
     * ## 为什么不是就地写 `setInterval`（#925 原来就是这么写的）
     *
     * 原来那个版本把门槛写成「已经有东西在飞才拉」—— 而 `inFlight` 正是
     * 拉回来才知道的，于是**没在飞就永远不拉**，新起的调用永远看不见。
     * 抽到 store 里是真有一个成本的：这样它能被 `store-polling.test.ts`
     * 拿假定时器钉住（组件里的定时器这仓库没有测试基建能跑）。
     *
     * ⚠️ 定时器必须**在这里**起、用返回值清：面板切走后组件卸载，
     * 不 `clearInterval` 就是一个每秒醒一次、永远不死的定时器。
     *
     * ⚠️ 别改成 `$effect` —— 这个文件上面那段注释记了实测：
     * effect 里调 `loadInstalled()` 会自激（读 `installedLoading` 又写它），
     * 129% CPU、点一下整页卡死。**定时器是时间驱动的，不依赖状态。**
     */
    const stopInFlight = mcpStore.startInFlightPolling();

    /*
     * ⭐ **授权状态也轮询**（#1058 阶段 3a-2）——
     * 用户点了「连接」之后，地址是后台线程稍后算出来的，
     * 界面必须自己来问（后端没有 MCP 的事件通道）。
     *
     * ⚠️ 两个定时器都要用返回值清 —— 少清一个就是「面板关了还在每秒醒」。
     * ⚠️ 它跟 inFlight 那条共用「面板活着才转」的纪律，但**分开两个定时器**：
     * inFlight 是每秒拉全表，auth 只拉在飞的那几个，混在一起会让
     * 「列表重拉」和「票查询」的节奏绑死（将来想给任意一个调频率就得拆）。
     */
    const stopAuth = mcpStore.startAuthPolling();
    return () => {
      stopInFlight();
      stopAuth();
    };
  });

  /*
   * ⚠️ 这里曾经有一个 `$effect`，用来「切到已安装时重拉」。
   *
   * 它会自激：effect 里同步调 `loadInstalled()`，而它读 `installedLoading`
   * （防重入护栏）并写回去 ⇒ 自己把自己标脏。dev 里那是微任务死循环，
   * 点「已安装」整页卡死（实测 129% CPU）。
   *
   * 已移到 `store.setView()` —— 发命令的时机是用户动作，不是状态变化。
   */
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
          <!--
            ⚠️ **这里以前调的是 `loadHub()`** —— 已安装页的刷新按钮拉的是发现页的数据。
            点下去看起来“刷了”（转圈、按钮变灰），但已安装列表本身**没更新**。

            2026-11-15 真机踩出来的：#524 的对账发生在 `listMcpServers` 里，
            而这个按钮没调那个命令 ⇒ 「点刷新也不生效」。
          -->
          <button class="btn ghost" onclick={() => mcpStore.loadInstalled()}>
            {t().mcp.recheck}
          </button>
        {/if}
      </div>
    </div>

    <!-- ── 内容区 ── -->
    <div class="cbody">
      {#if mcpStore.view === "hub"}
        {#if mcpStore.detailTarget}
          <!-- 产品页：点发现页卡片下钻进来的独立页，不是对话框 -->
          <ServerDetail />
        {:else}
          <HubView />
        {/if}
      {:else if mcpStore.view === "installed"}
        <InstalledView />
      {:else}
        <SubsView />
      {/if}
    </div>
  </div>
</PlatformPanel>

<!--
  ⭐⭐ **安装对话框**（#798）—— 挂在平台面板外。

  为什么放在 `</PlatformPanel>` 之后而不是里面：它是个**走 `DialogContent` 的弹层**
  （自己有自己的遮罩层、焦点陷阱），塞进面板的 `overflow` 容器里会被裁掉 ——
  而且发现页那张卡点击后**视图可能已经不在发现页**了。

  ⚠️ 它自己读 `mcpStore.installTarget` 决定开不开 —— 这里只负责“存在”。
  不传 prop 是故意的：传了就有两份真值（prop 和 store）。
-->
<InstallDialog />
<RemoveDialog />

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
    font-size: var(--fs-meta);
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
    font-size: var(--fs-meta);
    padding: var(--sp-1) var(--sp-3);
    border-radius: var(--r-sm);
    cursor: pointer;
    transition: 0.14s;
  }

  .btn:hover {
    border-color: var(--border-hi);
    color: var(--text-1);
  }

  .btn.ghost {
    border-color: transparent;
    color: var(--text-3);
  }

  .btn.ghost:hover {
    background: var(--accent);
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
