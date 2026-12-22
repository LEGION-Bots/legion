<!--
  ⭐⭐ 伙伴详情 · 「通信」tab —— 微信 iLink 的绑定入口（2026-11-29）

  # 为什么这个入口在伙伴身上，但真相不在伙伴身上

  用户的心智是「**这个**伙伴会发微信」，所以入口必须在这里（他要能在阿德的
  页面上把阿德接上微信）。但上游只认最后一把 token ⇒ **一个微信只能绑一个
  伙伴**，这是全楼共享的一件事。

  两者都要照顾到，于是有这张表（`contract.ts` 的 `weixinBindState` 也是这张）：

  | 磁盘 | `owner` | UI |
  |---|---|---|
  | 没有 token | `null` | 每个伙伴都显示「连接微信」 |
  | 恰好一个 | `"xiaoyue"` | **所有**伙伴都显示「已由小月绑定」 |
  | 多于一个 | `conflicts` 非空 | 红条报警 |

  ⚠️ 第二行是这个组件最容易做错的地方：**别人的页上那一行不能消失**。
     消失 = 用户以为「这个伙伴也能连」，点进去再被拒一次；
     或者更糟 —— 以为连上了，其实微信息全跑到小月那去。

  ⚠️ 第三行必须**报红**，不能显示「已连接」：那种状态下
     `start_weixin_loops` 直接拒起（多个 token 它不选），微信一条都不通。
     界面说绿、实际全断 —— 这是本次接入最难查的形状。
-->
<script lang="ts">
  import { ipc } from "$lib/ipc";
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import WeixinLoginDialog from "./WeixinLoginDialog.svelte";
  import { mcpStore } from "$lib/mcp/store.svelte";
  import { mailChannelsOf } from "$lib/mcp/mailChannels";
  import type { McpServerView } from "$lib/ipc/contract";
  import { onMount } from "svelte";

  let {
    agentId,
    agentName,
    /**
     * ⭐ 「设置」→ 打开这条 MCP server 的**编辑对话框**（#1229 ④）。
     *
     * 它调的是 `mcpStore.openEdit(server)`（MCP 面板里那条「设置」按钮的同一个入口），
     * 但 InstallDialog 挂在 McpPanel 里、只在 `activeNav === "mcp"` 时挂载 ⇒
     * 光调 `openEdit` 没人渲染它（静默无事发生）。所以由 App 把整串动作传下来：
     * `shell.closeSettings()` + `shell.selectNav("mcp")` + `mcpStore.setView("installed")`
     * + `mcpStore.openEdit(server)`。
     * 不传 = 按钮不做事（渲染测试里可以省）。
     */
    onOpenMcpSettings,
  }: {
    agentId: string;
    agentName: string;
    onOpenMcpSettings?: (s: McpServerView) => void;
  } = $props();

  /**
   * 绑定状态。`undefined` = 还没查；`null` = 查失败。
   *
   * ⚠️ 三者必须分开：拿 `undefined` 当「没绑」会让界面在加载瞬间闪一下
   *    「连接微信」按钮，用户手快点下去就是一个假的登录会话。
   */
  let bind = $state<
    | { owner: string | null; conflicts: string[]; customBaseUrl: boolean }
    | undefined
    | null
  >(undefined);
  let error = $state<string | null>(null);
  let loginOpen = $state(false);
  let disconnecting = $state(false);
  /**
   * 热重载（停旧循环 + 起新的）失败的原因。
   *
   * ⚠️ 为什么这里也要管：解绑后重载失败 = **文件没了但旧循环还活着**，
   *    正在拿着那把 token 收发 —— 界面上写「未连接」，微信息还在跑。
   *    这是「说了假话」，必须显式报出来。
   */
  let applyError = $state<string | null>(null);

  /** 绑着的那个伙伴的显示名。查不到就用 id（`owner` 是 id）。 */
  let ownerLabel = $derived(bind?.owner ?? "");

  /**
   * ⭐ **这个伙伴的 MCP 通道**（#1229 ④）—— 投影自 `mcpStore.installed`。
   *
   * 纯数据呈现：筛的判据在 `$lib/mcp/mailChannels`（有单测），这里只渲染。
   * ⚠️ 只列**此刻连上的**（`tools` 只在 ready 时有）；空态什么都不画 ——
   *    不写「你没装通道」（权威的「装没装」在 MCP 面板）。
   */
  let mcpRows = $derived(mailChannelsOf(mcpStore.installed, agentId));

  // ⚠️ 拉已安装列表挂 `onMount`，**不能放 `$effect`** —— `loadInstalled` 读又写
  //    `installedLoading`，effect 里调会自激（`store.svelte.ts` 的 `setView` 那段注释）。
  onMount(() => {
    void mcpStore.loadInstalled();
  });

  async function refresh() {
    error = null;
    try {
      bind = await ipc.call("weixinBindState", {} as never);
    } catch (e) {
      bind = null;
      error = e instanceof Error ? e.message : String(e);
    }
  }

  // ⚠️ 每次进这个 tab 都**现查盘**（后端的 `weixin_bind_state` 也是现扫的）。
  //    不缓存：另一个窗口可能刚绑完，缓存会让这里一直显示旧结论。
  $effect(() => {
    void refresh();
  });

  // 后端把新旧循环切完之后会发这个 —— 不管成没成都重查一次。
  //
  // ⚠️ `alive` 标志不是装饰：`ipc.listen` 是异步的，设好之前组件可能已经销毁，
  //    那样监听器会挂到后面的实例上（一个永远不会被摘的泄漏）。
  $effect(() => {
    let stop: (() => void) | null = null;
    let alive = true;
    void (async () => {
      const un = await ipc.listen("weixin:applied", (payload: unknown) => {
        const p = payload as { ok?: boolean; error?: string };
        applyError = p?.ok ? null : (p?.error ?? null);
        void refresh();
      });
      if (!alive) un();
      else stop = un;
    })();
    return () => {
      alive = false;
      stop?.();
    };
  });

  async function disconnect() {
    if (!confirm(t().settings.channelDisconnectConfirm)) return;
    disconnecting = true;
    try {
      await ipc.call("weixinUnbind", { agentId });
      await refresh();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      disconnecting = false;
    }
  }
</script>

<div class="flex flex-col gap-3" data-testid="channel-tab">
  <!-- ⚠️ 坏状态顶到最上面：多个 token 时微信**一条都不通** -->
  {#if applyError}
    <div
      class="border-destructive/40 bg-destructive/5 rounded-lg border px-3 py-2.5 text-[12.5px] leading-relaxed"
      data-testid="channel-apply-error"
    >
      {t().settings.channelApplyFailed(applyError)}
    </div>
  {/if}

  {#if bind && bind.conflicts.length > 0}
    <div
      class="border-destructive/40 bg-destructive/5 flex flex-col gap-1 rounded-lg border px-3 py-2.5"
      data-testid="channel-conflict"
    >
      <span class="text-destructive text-[13px] font-medium">
        {t().settings.channelConflictTitle}
      </span>
      <span class="text-muted-foreground text-[12.5px] leading-relaxed">
        {t().settings.channelConflictBody(bind.conflicts.join("、"))}
      </span>
    </div>
  {/if}

  {#if error}
    <div class="flex items-center gap-2">
      <span class="text-destructive text-[12.5px]">
        {t().settings.channelLoadFailed(error)}
      </span>
      <Button variant="ghost" size="sm" class="h-6 px-2 text-xs" onclick={() => void refresh()}>
        {t().settings.channelRetry}
      </Button>
    </div>  {:else if bind === undefined}
    <!-- 加载中：什么都不画（画「未连接」会让用户误点） -->
    <div class="text-muted-foreground text-[12.5px]">{t().settings.partnersLoading}</div>
  {:else if bind}
    <!-- 一行一个通道。现在只有微信；以后企微 / 飞书 / telegram 各一行 -->
    <div
      class="ring-border flex items-start justify-between gap-3 rounded-lg px-3 py-3 ring-1"
      data-testid="channel-weixin"
    >
      <div class="flex min-w-0 flex-col gap-0.5">
        <span class="flex items-center gap-1.5 text-[13.5px] font-medium">
          {t().settings.channelWeixin}
          {#if bind.customBaseUrl}
            <span class="text-muted-foreground text-[11px] font-normal">
              {t().settings.channelCustomEndpoint}
            </span>
          {/if}
        </span>
        <span class="text-muted-foreground text-[12px] leading-relaxed">
          {t().settings.channelWeixinDesc}
        </span>
        {#if bind.owner === agentId}
          <span class="text-[12px] font-medium" data-testid="channel-bound-self">
            {t().settings.channelBoundToSelf}
          </span>
        {:else if bind.owner}
          <!--
            ⚠️ 绑给别人时**不是空白**，也不是「连接」按钮：
               说清「被谁占了」+ 怎么改绑。空白等于「这里没有微信这回事」。
          -->
          <span class="text-[12px] font-medium" data-testid="channel-bound-other">
            {t().settings.channelBoundTo(ownerLabel)}
          </span>
          <span class="text-muted-foreground text-[11.5px] leading-relaxed">
            {t().settings.channelBoundToOtherHint(ownerLabel)}
          </span>
        {:else}
          <span class="text-muted-foreground text-[12px]" data-testid="channel-not-bound">
            {t().settings.channelNotBound}
          </span>
        {/if}
      </div>

      <div class="shrink-0">
        {#if bind.owner === agentId}
          <Button
            variant="ghost"
            size="sm"
            class="h-7 px-2 text-xs"
            data-testid="channel-disconnect"
            disabled={disconnecting}
            onclick={() => void disconnect()}
          >
            {t().settings.channelDisconnect}
          </Button>
        {:else if !bind.owner && bind.conflicts.length === 0}
          <Button
            size="sm"
            class="h-7 px-2.5 text-xs"
            data-testid="channel-connect"
            onclick={() => (loginOpen = true)}
          >
            {t().settings.channelConnect}
          </Button>
        {/if}
      </div>
    </div>
  {/if}

  <!--
    ⭐⭐ **MCP 通道**（#1229 ④，煊 2026-12-22）—— 投影，不是状态

    - 不问后端要新接口：读 `mcpStore.installed`，按三个工具名（mail_status /
      mail_poll / mail_send）筛这个伙伴的 server。
    - ⚠️ 命中 ≠ 装配成功（拿不到锁 / channel 撞名 / 公共装被拒都会命中）
      ⇒ 这行是**入口**，不写「已连接」。
    - ⚠️ 空态不画、不写「你没装通道」：server 挂了 tools 就是空的，
      按 tools 筛它会在挂掉那一刻消失 —— 「现在连上的」本来就列不出它。
  -->
  {#if mcpRows.length > 0 || mcpStore.installedError}
    <div class="flex flex-col gap-2" data-testid="channel-mcp">
      <span class="text-muted-foreground text-[11.5px] font-medium">
        {t().settings.channelMcpSection}
      </span>
      {#if mcpStore.installedError}
        <span class="text-destructive text-[12.5px]" data-testid="channel-mcp-error">
          {t().settings.channelMcpLoadFailed(mcpStore.installedError)}
        </span>
      {/if}
      {#each mcpRows as s (s.id)}
        <div
          class="ring-border flex items-start justify-between gap-3 rounded-lg px-3 py-3 ring-1"
          data-testid="channel-mcp-row"
        >
          <div class="flex min-w-0 flex-col gap-0.5">
            <span class="text-[13.5px] font-medium">{s.name}</span>
            {#if s.endpoint}
              <span class="text-muted-foreground truncate text-[12px] leading-relaxed">
                {s.endpoint}
              </span>
            {/if}
          </div>
          <div class="shrink-0">
            <!--
              ⭐ 「设置」打开的是 MCP 面板里那条 server 的编辑对话框（同一个入口：
              `mcpStore.openEdit`）。它是**入口**不是状态 —— 不写「已连接」。
            -->
            <Button
              variant="ghost"
              size="sm"
              class="h-7 px-2 text-xs"
              data-testid="channel-mcp-settings"
              onclick={() => onOpenMcpSettings?.(s)}
            >
              {t().mcp.settings}
            </Button>
          </div>
        </div>
      {/each}
    </div>
  {/if}
</div>

{#if loginOpen}
  <WeixinLoginDialog
    bind:open={loginOpen}
    {agentId}
    {agentName}
    onDone={() => void refresh()}
  />
{/if}
