<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { ViewState, Workbench } from "$lib/workbench/model";
  import { getWorkbenchRuntimes } from "$lib/workbench/runtimes.svelte";
  import type { WorkbenchTarget } from "$lib/workbench/runtimes.svelte";
  import WorkbenchPick from "./WorkbenchPick.svelte";

  let {
    kind,
    workbench,
    ownerLabel,
    nameOf,
    agentName,
    candidates,
    onHide,
    onClaim,
    onPick,
    onAsk,
  }: {
    /**
     * ⚠️ 别把这个 prop 叫 `state` —— 会和 `$state` rune 撞名，
     * Svelte 会把 `$state(...)` 解析成"对 `state` 的 store 订阅"，
     * 于是组件内的 `$state` 全部失效（实测：`frameEl` 不响应式）。
     */
    kind: ViewState;
    workbench: Workbench | null;
    ownerLabel: string;
    nameOf: (id: string) => string;
    agentName: string;
    candidates: { id: string; name: string; badge: string }[];
    onHide: () => void;
    onClaim: () => void;
    onPick: (id: string) => void;
    /** 工作台代用户说话（`ui/message`）；无主理人时无处可发 */
    onAsk: (text: string) => void;
  } = $props();

  /** 会话管理器 —— **模块级单例**（组件重挂不重建，否则连接会泄漏） */
  const sessions = getWorkbenchRuntimes();
  let frameEl = $state<HTMLIFrameElement>();

  const isMcp = $derived(!!workbench?.mcp);
  const ownerless = $derived(kind === "ownerless");

  /**
   * ⚠️ 唯一的 $effect —— 只做「把当前工作台 + iframe 同步给会话」。
   *
   * 铁律（踩过坑）：**这里绝不能读 `sessions` 的任何状态**。
   * 上一版在这读了 `logs` 又写 `logs` → 无限循环 → 页面卡死。
   */
  $effect(() => {
    const wb = workbench;
    const el = frameEl;
    if (!wb?.mcp || !el) return;
    const target: WorkbenchTarget = {
      id: wb.id,
      serverUrl: wb.mcp.serverUrl,
      tool: wb.mcp.tool,
    };
    sessions.sync(target, el);
  });

  /**
   * ⚠️ 隔离：iframe 的 sandbox。
   * 值取自 MCP Apps 官方 host 的实测（docs/design.md D11）。
   * 同源时 `allow-same-origin + allow-scripts` 会让 sandbox 形同虚设
   * （父页能读子页 DOM —— 实测过），所以 View 必须走**独立源**。
   */
  const SANDBOX =
    "allow-forms allow-popups allow-popups-to-escape-sandbox allow-same-origin allow-scripts";
</script>

<section class="pane workbench" data-testid="workbench" data-state={kind}>
  <header class="wb-head">
    {#if kind !== "no-wb" && workbench}
      <span class="wb-badge" class:dim={ownerless}>{workbench.badge}</span>
      <span class="wb-name">{workbench.name}</span>
      <span class="chip" class:ownerless>
        {ownerLabel}
        {#if ownerless}
          <button class="claim" data-testid="claim" onclick={onClaim}>＋ {t().workbench.claim}</button>
        {/if}
      </span>
    {:else}
      <span class="wb-name muted">{t().workbench.notMounted}</span>
    {/if}
    <span class="head-spacer"></span>
    <!-- ⭐ ✕ 任何状态都在，且位置恒定（锚在右栏右边缘 —— 不会随状态漂移） -->
    <button class="wb-close" data-testid="wb-close" title={t().workbench.hide} onclick={onHide}>✕</button>
  </header>

  <div class="src-bar">
    {#if kind !== "no-wb" && workbench}
      <span class="dot" class:ownerless></span>
      <span class="src-text">{workbench.src}</span>
      <span class="src-tag">MCP App</span>
    {:else}
      <span class="dot"></span>
      <span class="src-text">{t().workbench.notMounted}</span>
    {/if}
  </div>

  <div class="page">
    {#if kind === "no-wb"}
      <WorkbenchPick {agentName} {candidates} onPick={onPick} />
    {:else if workbench}
      {#if isMcp}
        <!-- 真 MCP App：由宿主（lib/workbench）连接 + 握手 + 喂数据 -->
        {#key workbench.id}
          <iframe
            bind:this={frameEl}
            class="frame"
            title={workbench.name}
            sandbox={SANDBOX}
          ></iframe>
        {/key}
        {#if sessions.get(workbench.id).status === "error"}
          <div class="overlay">
            <p>{t().workbench.mountFailed}</p>
            <code>{sessions.get(workbench.id).message}</code>
            <small>{t().workbench.serverHint}</small>
          </div>
        {/if}
      {:else if workbench.demo}
        <!-- i18n-exempt-start: `.pg` 是「模拟第三方工作台页面」——照自媒体工作台的样子画的，
             不是我们的 UI（含其中的演示说明）。同判据：模拟别人的界面，不国际化 -->
        <div class="pg scroll">
          <div class="pg-title">{workbench.name}</div>
          <div class="pg-sub">{workbench.demo.sub}</div>

          <div class="stat-row">
            {#each workbench.demo.stats as s (s.k)}
              <div class="stat">
                <div class="k">{s.k}</div>
                <div class="v">{s.v}</div>
              </div>
            {/each}
          </div>

          <div class="list-head">{workbench.demo.listHead}</div>
          {#each workbench.demo.rows as r, i (i)}
            <div class="row">
              <div class="thumb"></div>
              <div class="lines"><div class="l1"></div><div class="l2"></div></div>
              <div class="badge" class:up={r.tone === "up"} class:down={r.tone === "down"}>
                {r.badge}
              </div>
            </div>
          {/each}

          {#if workbench.demo.ask}
            <button class="ask-btn" data-testid="ask" onclick={() => onAsk(workbench!.demo!.ask!)}>
              <svg
                width="15"
                height="15"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                stroke-width="2"
                stroke-linecap="round"
                stroke-linejoin="round"
              >
                <path d="m22 2-7 20-4-9-9-4Z" /><path d="M22 2 11 13" />
              </svg>
              <span>{workbench.demo.ask}</span>
            </button>
            <div class="ask-hint">
              ↑ 点了它，这句话会<b>以「你」的身份</b>出现在左边对话里（<code>ui/message</code>）
            </div>
          {/if}

          {#if ownerless}
            <div class="no-owner-note">
              <b>这个工作台没有主理人。</b><br />
              所以它<b>不属于任何会话</b>，也<b>没有「求帮忙」的出口</b> ——
              <code>ui/message</code> 没有落点，无处可发（D12 §3）。<br />
              它是一个纯粹的界面：你自己看、自己点。
            </div>
          {/if}
        </div>
        <!-- i18n-exempt-end -->
      {/if}

      {#if isMcp && sessions.get(workbench.id).logs.length}
        <div class="logs scroll" data-dev-panel>
          {#each sessions.get(workbench.id).logs as l, i (i)}
            <div class="log-line">{l}</div>
          {/each}
        </div>
      {/if}
    {/if}
  </div>

  <!-- i18n-exempt-start: 假页面的底部导航（同样是模拟第三方界面）-->
  {#if kind !== "no-wb" && workbench && !isMcp}
    <nav class="navbar">
      <button class="nav-item active">
        <svg
          width="20"
          height="20"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8" /><path
            d="M3 10a2 2 0 0 1 .709-1.528l7-6a2 2 0 0 1 2.582 0l7 6A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"
          />
        </svg>
        <span>首页</span>
      </button>
      <button class="nav-item">
        <svg
          width="20"
          height="20"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M3 3v16a2 2 0 0 0 2 2h16" /><path d="M18 17V9" /><path d="M13 17V5" /><path
            d="M8 17v-3"
          />
        </svg>
        <span>数据</span>
      </button>
      <button class="nav-item">
        <svg
          width="20"
          height="20"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M12 20h9" /><path d="M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4Z" />
        </svg>
        <span>笔记</span>
      </button>
      <button class="nav-item">
        <svg
          width="20"
          height="20"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M17.925 20.056a6 6 0 0 0-11.851.001" /><circle cx="12" cy="11" r="4" /><circle
            cx="12"
            cy="12"
            r="10"
          />
        </svg>
        <span>我的</span>
      </button>
    </nav>
  {/if}
  <!-- i18n-exempt-end -->
</section>

<style>
  .workbench {
    /* 右栏与聊天区按固定比例分剩余空间（445 : 555 = 设计稿 683 : 850）。
       ⚠️ 不能写 `1 1 auto`（按内容分，宽度乱跳），
       也不能写 `0 0 44.5%`（百分比相对 app-body，会把 rail/sessions 也算进去）。 */
    flex: 445 1 0;
    min-width: 300px;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  /* 无主理人 = 独立式：聊天区让位 → 右栏吃满 */
  .workbench[data-state="ownerless"] {
    flex: 1 1 auto;
  }

  /* ---- 头部 ---- */
  .wb-head {
    height: var(--h-pane-head);
    flex: 0 0 var(--h-pane-head);
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 12px;
    border-bottom: 1px solid var(--border-soft);
  }

  .wb-badge {
    width: 22px;
    height: 22px;
    flex: 0 0 22px;
    border-radius: 6px;
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
    color: var(--accent);
    display: grid;
    place-items: center;
    font-size: var(--fs-meta);
  }

  .wb-badge.dim {
    background: var(--pane-2);
    border-color: var(--border-hi);
    color: var(--text-3);
  }

  .wb-name {
    font-size: var(--fs-name);
    color: var(--text-1);
    font-weight: var(--fw-strong);
  }

  .wb-name.muted {
    color: var(--text-3);
    font-weight: var(--fw-medium);
  }

  .chip {
    display: flex;
    align-items: center;
    gap: 5px;
    height: 20px;
    padding: 0 8px;
    border-radius: 10px;
    background: var(--pane-2);
    border: 1px solid var(--border-strong);
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  .chip.ownerless {
    border-style: dashed;
    border-color: var(--border-hi);
    color: var(--text-4);
  }

  .claim {
    height: 20px;
    padding: 0 8px;
    border-radius: 10px;
    border: 1px solid var(--accent-line);
    background: var(--accent-soft);
    color: var(--accent-text);
    font-family: inherit;
    font-size: var(--fs-meta);
    cursor: pointer;
  }

  .claim:hover {
    background: var(--accent-hi);
  }

  .head-spacer {
    flex: 1;
  }

  .wb-close {
    width: 22px;
    height: 22px;
    border-radius: 6px;
    border: 1px solid var(--border-strong);
    background: var(--pane-2);
    color: var(--text-3);
    font-size: var(--fs-name);
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .wb-close:hover {
    background: var(--hover);
    color: var(--text-1);
    border-color: var(--border-hi);
  }

  /* ---- 来源条 ---- */
  .src-bar {
    height: 26px;
    flex: 0 0 26px;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 12px;
    border-bottom: 1px solid var(--border-soft);
    font-size: var(--fs-meta);
    color: var(--text-4);
    letter-spacing: 0.2px;
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ok);
    flex: 0 0 6px;
  }

  .dot.ownerless {
    background: var(--text-4);
  }

  .src-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .src-tag {
    margin-left: auto;
    border: 1px solid var(--border-strong);
    border-radius: 6px;
    padding: 2px 7px;
    font-size: var(--fs-meta);
    color: var(--text-4);
    flex: 0 0 auto;
  }

  /* ---- 页面 ---- */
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
    /* token-exempt: iframe 的**默认底**（web 白）—— 表达的不是我们的主题色，
     * 而是「外部页面加载前的底色」。改它会改变现有行为，不在 token 化范围内。 */
    background: #fff;
  }

  .pg {
    padding: 26px 30px;
  }

  .pg-title {
    font-size: 16px;
    color: var(--text-1);
    font-weight: var(--fw-strong);
  }

  .pg-sub {
    font-size: var(--fs-meta);
    color: var(--text-4);
    margin-top: 5px;
  }

  .stat-row {
    display: flex;
    gap: 12px;
    margin-top: 20px;
  }

  .stat {
    flex: 1;
    height: 76px;
    border: 1px solid var(--border-soft);
    border-radius: var(--r-item);
    background: var(--pane);
    padding: 12px 14px;
  }

  .stat .k {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .stat .v {
    font-size: 22px;
    color: var(--text-2);
    margin-top: 6px;
    font-weight: var(--fw-strong);
  }

  .list-head {
    font-size: var(--fs-name);
    color: var(--text-4);
    margin: 26px 0 12px;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px;
    border-radius: var(--r-item);
    background: var(--sunken);
    border: 1px solid var(--border-soft);
    margin-bottom: 8px;
  }

  .thumb {
    width: 54px;
    height: 38px;
    flex: 0 0 54px;
    border-radius: 7px;
    background: var(--pane-2);
  }

  .lines {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .l1 {
    height: 9px;
    width: 42%;
    border-radius: 4px;
    background: var(--hover);
  }

  .l2 {
    height: 8px;
    width: 68%;
    border-radius: 4px;
    background: var(--pane-2);
  }

  .badge {
    font-size: var(--fs-meta);
    color: var(--text-4);
    border: 1px solid var(--border-strong);
    border-radius: 6px;
    padding: 3px 8px;
    white-space: nowrap;
  }

  .badge.up {
    color: var(--ok);
    border-color: var(--ok-line);
  }

  .badge.down {
    color: var(--danger);
    border-color: var(--danger-line);
  }

  .ask-btn {
    margin-top: 20px;
    height: 36px;
    padding: 0 16px;
    border-radius: 9px;
    border: 1px solid var(--accent-line);
    background: var(--accent-soft);
    color: var(--accent-text);
    font-family: inherit;
    font-size: var(--fs-body);
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 8px;
    width: fit-content;
  }

  .ask-btn:hover {
    background: var(--accent-hi);
  }

  .ask-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
    margin-top: 8px;
  }

  .ask-hint code,
  .no-owner-note code {
    color: var(--text-3);
    font-size: var(--fs-meta);
  }

  .no-owner-note {
    margin-top: 22px;
    padding: 14px 16px;
    border-radius: var(--r-item);
    border: 1px dashed var(--border-hi);
    background: var(--sunken);
    font-size: var(--fs-name);
    line-height: var(--lh-loose);
    color: var(--text-3);
    max-width: 560px;
  }

  .no-owner-note b {
    color: var(--text-2);
  }

  /* ---- 底部导航（工作台自己的 tabBar）---- */
  .navbar {
    flex: 0 0 64px;
    display: flex;
    align-items: stretch;
    border-top: 1px solid var(--border-soft);
    background: var(--sunken);
    padding: 0 8px;
  }

  .nav-item {
    flex: 1;
    margin: 6px 3px;
    border: 0;
    border-radius: var(--r-item);
    background: transparent;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 5px;
    color: var(--text-4);
    font-family: inherit;
    font-size: var(--fs-meta);
    letter-spacing: 0.3px;
    cursor: pointer;
    transition:
      color 0.15s,
      background 0.15s;
  }

  .nav-item:hover {
    color: var(--text-2);
    background: var(--pane-2);
  }

  .nav-item.active {
    color: var(--accent);
    background: var(--accent-soft);
  }

  /* ---- 真 MCP App 的失败态 + 宿主日志 ---- */
  .overlay {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    background: var(--overlay);
    color: var(--danger);
    font-size: var(--fs-body);
    text-align: center;
    padding: 20px;
  }

  .overlay code {
    color: var(--text-3);
    font-size: var(--fs-meta);
    max-width: 100%;
    overflow-wrap: anywhere;
  }

  .overlay small {
    color: var(--text-4);
    font-size: var(--fs-meta);
  }

  .logs {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    max-height: 104px;
    border-top: 1px solid var(--border-soft);
    background: var(--overlay);
    padding: 6px 12px;
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    line-height: var(--lh-body);
    color: var(--ok);
  }

  .log-line {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
</style>
