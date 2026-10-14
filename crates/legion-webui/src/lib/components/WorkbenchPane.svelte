<script lang="ts">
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
      viewUrl: wb.mcp.viewUrl,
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
          <button class="claim" data-testid="claim" onclick={onClaim}>＋ 指定主理人</button>
        {/if}
      </span>
    {:else}
      <span class="wb-name muted">未挂载工作台</span>
    {/if}
    <span class="head-spacer"></span>
    <!-- ⭐ ✕ 任何状态都在，且位置恒定（锚在右栏右边缘 —— 不会随状态漂移） -->
    <button class="wb-close" data-testid="wb-close" title="隐藏工作台" onclick={onHide}>✕</button>
  </header>

  <div class="src-bar">
    {#if kind !== "no-wb" && workbench}
      <span class="dot" class:ownerless></span>
      <span class="src-text">{workbench.src}</span>
      <span class="src-tag">MCP App</span>
    {:else}
      <span class="dot"></span>
      <span class="src-text">未挂载工作台</span>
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
            <p>工作台挂载失败</p>
            <code>{sessions.get(workbench.id).message}</code>
            <small>server（:3001）/ View（:8089）都起着吗？</small>
          </div>
        {/if}
      {:else if workbench.demo}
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
    height: 52px;
    flex: 0 0 52px;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 14px;
    border-bottom: 1px solid var(--border-soft);
  }

  .wb-badge {
    width: 26px;
    height: 26px;
    flex: 0 0 26px;
    border-radius: var(--r-sm);
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
    color: var(--accent);
    display: grid;
    place-items: center;
    font-size: 12px;
  }

  .wb-badge.dim {
    background: #1c1c22;
    border-color: #33333d;
    color: #7d7d87;
  }

  .wb-name {
    font-size: 13.5px;
    color: var(--text-1);
    font-weight: 600;
  }

  .wb-name.muted {
    color: var(--text-3);
    font-weight: 500;
  }

  .chip {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 9px;
    border-radius: 12px;
    background: #1a1a21;
    border: 1px solid #2a2a33;
    font-size: 11.5px;
    color: #8d8d98;
  }

  .chip.ownerless {
    border-style: dashed;
    border-color: #3a3a45;
    color: #6b6b75;
  }

  .claim {
    height: 20px;
    padding: 0 8px;
    border-radius: 10px;
    border: 1px solid rgba(245, 165, 36, 0.4);
    background: rgba(245, 165, 36, 0.1);
    color: #f0b862;
    font-family: inherit;
    font-size: 11px;
    cursor: pointer;
  }

  .claim:hover {
    background: rgba(245, 165, 36, 0.18);
  }

  .head-spacer {
    flex: 1;
  }

  .wb-close {
    width: 26px;
    height: 26px;
    border-radius: var(--r-sm);
    border: 1px solid #2b2b34;
    background: #1a1a21;
    color: #8f8f99;
    font-size: 14px;
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .wb-close:hover {
    background: #23232b;
    color: var(--text-1);
    border-color: #3a3a45;
  }

  /* ---- 来源条 ---- */
  .src-bar {
    height: 30px;
    flex: 0 0 30px;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 14px;
    border-bottom: 1px solid #1c1c22;
    font-size: 11.5px;
    color: #5f5f69;
    letter-spacing: 0.2px;
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: #4a9d6e;
    flex: 0 0 6px;
  }

  .dot.ownerless {
    background: #6b6b75;
  }

  .src-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .src-tag {
    margin-left: auto;
    border: 1px solid #26262f;
    border-radius: 6px;
    padding: 2px 7px;
    font-size: 10.5px;
    color: #6b6b75;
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
    background: #fff;
  }

  .pg {
    padding: 26px 30px;
  }

  .pg-title {
    font-size: 16px;
    color: #c9c9d2;
    font-weight: 600;
  }

  .pg-sub {
    font-size: 11.5px;
    color: #5f5f69;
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
    border: 1px solid #212128;
    border-radius: var(--r-item);
    background: #14141a;
    padding: 12px 14px;
  }

  .stat .k {
    font-size: 11.5px;
    color: #6b6b75;
  }

  .stat .v {
    font-size: 22px;
    color: #a8a8b3;
    margin-top: 6px;
    font-weight: 600;
  }

  .list-head {
    font-size: 12.5px;
    color: #7b7b85;
    margin: 26px 0 12px;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px;
    border-radius: var(--r-item);
    background: #121217;
    border: 1px solid #1e1e25;
    margin-bottom: 8px;
  }

  .thumb {
    width: 54px;
    height: 38px;
    flex: 0 0 54px;
    border-radius: 7px;
    background: #1d1d25;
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
    background: #26262f;
  }

  .l2 {
    height: 8px;
    width: 68%;
    border-radius: 4px;
    background: #1d1d25;
  }

  .badge {
    font-size: 11px;
    color: #6f6f79;
    border: 1px solid #26262f;
    border-radius: 6px;
    padding: 3px 8px;
    white-space: nowrap;
  }

  .badge.up {
    color: #6fae86;
    border-color: #2b4536;
  }

  .badge.down {
    color: #b57878;
    border-color: #452b2b;
  }

  .ask-btn {
    margin-top: 20px;
    height: 36px;
    padding: 0 16px;
    border-radius: 9px;
    border: 1px solid var(--accent-line);
    background: rgba(245, 165, 36, 0.12);
    color: #f0b862;
    font-family: inherit;
    font-size: 13px;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 8px;
    width: fit-content;
  }

  .ask-btn:hover {
    background: rgba(245, 165, 36, 0.18);
  }

  .ask-hint {
    font-size: 11.5px;
    color: #5f5f69;
    margin-top: 8px;
  }

  .ask-hint code,
  .no-owner-note code {
    color: #8d8d98;
    font-size: 11px;
  }

  .no-owner-note {
    margin-top: 22px;
    padding: 14px 16px;
    border-radius: var(--r-item);
    border: 1px dashed #3a3a45;
    background: #121217;
    font-size: 12.5px;
    line-height: 1.75;
    color: #7d7d87;
    max-width: 560px;
  }

  .no-owner-note b {
    color: #a9a9b4;
  }

  /* ---- 底部导航（工作台自己的 tabBar）---- */
  .navbar {
    flex: 0 0 64px;
    display: flex;
    align-items: stretch;
    border-top: 1px solid var(--border-soft);
    background: #111116;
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
    color: #6e6e78;
    font-family: inherit;
    font-size: 11px;
    letter-spacing: 0.3px;
    cursor: pointer;
    transition:
      color 0.15s,
      background 0.15s;
  }

  .nav-item:hover {
    color: #a9a9b4;
    background: #191920;
  }

  .nav-item.active {
    color: var(--accent);
    background: rgba(245, 165, 36, 0.09);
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

  .logs {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    max-height: 104px;
    border-top: 1px solid var(--border-soft);
    background: rgba(12, 12, 16, 0.92);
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
