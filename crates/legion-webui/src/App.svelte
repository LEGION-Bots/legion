<script lang="ts">
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import type { AgentStreamEvent } from "$lib/ipc";
  import { createShellStore } from "$lib/shell/shell.svelte";
  import { createChatStore } from "$lib/chat/chatStore.svelte";
  import { createWorkbenchStore } from "$lib/workbench/store.svelte";
  import { getWorkbenchRuntimes } from "$lib/workbench/runtimes.svelte";
  import { registerDemoServers } from "$lib/workbench/demo-servers";
  import { getBus, eventLog, eventStats, clearEventLog } from "$lib/events/bus.svelte";
  import { wireEvents } from "$lib/events/wire";
  import { setupTelemetry } from "$lib/telemetry";
  import { scenes } from "$lib/chat/fixtures";

  import AppShell from "$lib/components/AppShell.svelte";
  import Sidebar from "$lib/components/Sidebar.svelte";
  import ChatPane from "$lib/components/ChatPane.svelte";
  import WorkbenchPane from "$lib/components/WorkbenchPane.svelte";
  import StateWall from "$lib/components/StateWall.svelte";
  import ManagersPanel from "$lib/components/ManagersPanel.svelte";
  import SettingsPanel from "$lib/components/SettingsPanel.svelte";
  import DocViewer from "$lib/components/DocViewer.svelte";
  import { documentStore as docStoreForDev } from "$lib/document/store.svelte";
  import { DEV_MODE } from "$lib/shell/shell.svelte";
  import { getThemeStore } from "$lib/theme/theme.svelte";
  import { THEME_MODES } from "$lib/theme/mode";
  // alias：App 里用 documentStore，避免跟局部命名冲突
  const documentStore = docStoreForDev;
  /** 主题 store（dev 面板里模拟 agent 调 `legion_theme` 要用） */
  const theme = getThemeStore();

  const shell = createShellStore();
  const chat = createChatStore();
  const wb = createWorkbenchStore();

  /**
   * ⭐ **事件总线**（D13）—— 本组件不再"直接调用各域"，只发事件。
   *
   * 判据：**自上而下用调用，自下而上用信号**。
   * 这里发的都是"发生了什么"，**谁来处理不在这层决定**（接线板 `events/wire.ts` 决定）。
   */
  const bus = getBus();

  /** toast 文案（纯视图状态） */
  let toast = $state("");
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  /**
   * dev 面板里「文档查看器」的入口（**只在 dev 出现**）。
   *
   * ⚠️ 为什么需要它：`legion_show` 真正的调用者是 agent，
   * 但 agent→tool 的执行体还没接（`legion-ides` 适配器不存在）。
   * 慢通道手测时得有个能触发的地方 —— 这就是那个地方。
   * 等 tool 执行体接上，这个入口就可以删了。
   */
  let docPath = $state("/tmp/docviewer-test.pdf");
  function openDoc() {
    const p = docPath.trim();
    if (p) void documentStore.show(p);
  }

  /** `legion_theme` 的模拟调用结果（纯视图状态，只在 dev 用）。 */
  let simulateSaid = $state("");

  /**
   * 模拟 agent 调 `legion_theme` —— 从设置面板搬来的（2026-10-17）。
   *
   * 它表达的是**语义**：agent 调的和人点的是**同一个实现**（`theme.set`）。
   * ⚠️ 现在直接调 store 是因为执行通路还没接；等 agent 接上，换成
   * 「agent → 平台 → 前端生效」的通路，**动作本身不变**。
   */
  function simulateThemeCall() {
    const next = THEME_MODES[(THEME_MODES.indexOf(theme.mode) + 1) % THEME_MODES.length];
    theme.set(next);
    const name =
      next === "auto"
        ? t().settings.themeAuto
        : next === "light"
          ? t().settings.themeLight
          : t().settings.themeDark;
    simulateSaid = t().settings.agentSaid(name);
  }

  function say(msg: string) {
    toast = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = ""), 2400);
  }

  // ---- 开发面板（状态墙 + 事件流回放 + 事件日志）----
  let sceneKey = $state<keyof typeof scenes>("plain");
  let pushed = $state<AgentStreamEvent[]>([]);
  let playing = $state(false);
  let timer: ReturnType<typeof setInterval> | null = null;
  const frames = $derived(scenes[sceneKey].frames);
  const atEnd = $derived(pushed.length >= frames.length);

  let unwire: (() => void) | null = null;
  let unwireTelemetry: (() => void) | null = null;

  async function loadMessages(agentId: string) {
    // ⚠️ 按 agentId 取（不是 sessionId）—— 一个 agent 就是一段对话
    const msgs = await ipc.call("getMessages", { agentId });
    chat.load(msgs);
  }

  onMount(async () => {
    // ⭐ 接线：事件 → 各域（**唯一**一处知道"谁关心什么"）
    const runtimes = getWorkbenchRuntimes();
    unwire = wireEvents({ bus, chat, wb, say, loadMessages, runtimes });

    // ⭐ 埋点接线（**旁路**：只看不改状态 —— 见 telemetry/attach.ts）
    const telemetry = setupTelemetry(bus);
    unwireTelemetry = telemetry.detach;

    // 开发期把总线 / 埋点挂到 window（调试/CDP 断言用；**仅 dev**）
    if (import.meta.env.DEV) {
      (window as unknown as { __BUS__?: unknown }).__BUS__ = bus;
      (window as unknown as { __WB__?: unknown }).__WB__ = wb;
      (window as unknown as { __TELEMETRY__?: unknown }).__TELEMETRY__ = telemetry;
    }

    // ⭐ 把"要连哪些 MCP server"灌给 **Rust**（配置的临时落点，见 demo-servers.ts）。
    //    ⚠️ **要 await** —— 不然用户点开工作台时，Rust 还不知道有这个 server。
    await registerDemoServers();

    await chat.connect();
    await loadMessages(wb.view.agent.id);

    // ---- 工作台来的信号 → 转成领域事件（宿主只 emit，不认识任何 store）----
    //
    // ⭐ `ref` 就是**实例标识**（会话 + 工作台）—— host 知道它给谁挂了 View，
    // 所以"这句话该落哪个会话"是**结构上唯一的**，不是猜的（D12 §6）。
    getWorkbenchRuntimes().setHostEventHandler(({ agentId, workbenchId }, e) => {
      if (e.type === "message") {
        // ① ui/message：**自下而上的信号** —— 落点由接线板判定（= 那个会话）
        bus.emit({ type: "workbench/say", agentId, workbenchId, text: e.text });
      } else if (e.type === "context") {
        // ② update-model-context：快照（覆盖）；同样先转成事件，接线板决定去向
        bus.emit({ type: "workbench/context", agentId, workbenchId, text: e.text });
      }
    });

    return () => {
      unwire?.();
      unwireTelemetry?.();
      chat.disconnect();
      if (timer) clearInterval(timer);
      if (toastTimer) clearTimeout(toastTimer);
    };
  });

  // ---- 事件流回放（mock，非事件总线）----
  function step() {
    const e = frames[pushed.length];
    if (!e) return;
    pushed = [...pushed, e];
    chat.feed(e);
  }
  function play() {
    if (timer) return;
    playing = true;
    timer = setInterval(() => {
      const e = frames[pushed.length];
      if (!e) return pause();
      pushed = [...pushed, e];
      chat.feed(e);
    }, 60);
  }
  function pause() {
    if (timer) clearInterval(timer);
    timer = null;
    playing = false;
  }
  function pickScene(k: keyof typeof scenes) {
    pause();
    sceneKey = k;
    pushed = [];
    chat.reset();
  }

  const view = $derived(wb.view);
</script>

<AppShell>
  <Sidebar
    agents={wb.agents}
    activeId={view.agent.id}
    onSelect={(id) => bus.emit({ type: "agent/select", agentId: id })}
    badgesOf={wb.badgesOf}
    activeNav={shell.activeNav}
    onSelectNav={(item) => shell.selectNav(item.id)}
  />

  <!-- ⭐ 调试界面 —— **只在 dev 构建里存在**（生产包连这块代码都不进）
       2026-10-17 煊定：settings 那栏专放「平台工具的设置」；
       日常操作入口放这里；生产模式把调试界面整个藏掉。 -->
  {#if DEV_MODE && shell.isDev}
    <section class="pane dev scroll">
      <h2>
        Managers <small>平台管理界面的工具面 · 骨架（只有"查"）</small>
      </h2>
      <ManagersPanel />

      <h2>
        平台工具 · 执行 <small>操作入口（设置里只放配置，不放操作）</small>
      </h2>

      <!-- ⭐ `legion_theme` 的模拟调用 —— 从设置面板搬来的（2026-10-17）。
           表达的是**语义**：agent 调的 `legion_theme(mode)` 和人点的，是同一个实现。
           ⚠️ 等平台工具集有了真正的执行通路（agent 接上），这块就该删。 -->
      <div class="doc-open">
        <button class="mini-btn" onclick={simulateThemeCall}>▶ legion_theme（切换主题）</button>
        <span class="muted">{simulateSaid || "agent 调用的是一条命令，不是另写一套逻辑"}</span>
      </div>
      <div class="doc-open">
        <input
          bind:value={docPath}
          placeholder="/path/to/document.pdf"
          onkeydown={(e) => e.key === "Enter" && openDoc()}
        />
        <button class="mini-btn" onclick={openDoc} disabled={documentStore.busy}>
          ▶ 打开文档
        </button>
        {#if documentStore.editing}
          <span class="muted" title={documentStore.editing}>
            editing → {documentStore.editing}
          </span>
        {/if}
      </div>
      {#if documentStore.status}
        <div class="dev-msg" class:err={documentStore.status.error}>
          {documentStore.status.text}
        </div>
      {/if}

      <h2>状态墙 <small>所有状态一次展现</small></h2>
      <StateWall />

      <!-- ⭐ 事件日志：一处看全链路（D13 说要有的那个 hook 点）-->
      <h2>
        事件日志 <small>全部事件都过这一个出口 · {eventLog().length} 条</small>
        <button class="mini-btn" onclick={() => clearEventLog()}>清空</button>
      </h2>
      <div class="stats">
        {#each eventStats() as s (s.type)}
          <span class="stat-chip">{s.type} <b>{s.n}</b></span>
        {/each}
        {#if eventStats().length === 0}
          <span class="empty">（还没事件 —— 去左侧点几下）</span>
        {/if}
      </div>
      <div class="logbox">
        {#each [...eventLog()].reverse().slice(0, 40) as e (e.seq)}
          <div class="logline">
            <span class="seq">#{e.seq}</span>
            <span class="etype">{e.type}</span>
            <span class="edata">{JSON.stringify(e.data)}</span>
          </div>
        {/each}
      </div>

      <h2>事件流回放 <small>帧序列 + 显式 step，确定性</small></h2>
      <div class="controls">
        {#each Object.entries(scenes) as [key, s] (key)}
          <button class:active={key === sceneKey} onclick={() => pickScene(key as keyof typeof scenes)}
            >{s.label}</button
          >
        {/each}
        <span class="spacer"></span>
        <button onclick={step} disabled={atEnd}>▶ 推一帧</button>
        <button onclick={play} disabled={atEnd || playing}>⏩ 播放</button>
        <button onclick={pause} disabled={!playing}>⏸ 暂停</button>
        <button onclick={() => pickScene(sceneKey)}>↺ 重置</button>
        <code class="progress">{pushed.length} / {frames.length}</code>
      </div>
      <div class="stage-mini">
        {#each chat.messages as m (m.id)}
          <div class="mini" data-status={m.status}>
            <b>{m.role}</b> {m.content}{#if m.status === "streaming"}▍{/if}
          </div>
        {/each}
        {#if chat.messages.length === 0}
          <span class="empty">（空）</span>
        {/if}
      </div>
    </section>
  {:else}
    <!-- ⭐⭐ 右侧：**一张浮起的 card**，内部左右两栏（聊天 + 工作台） -->
    <div class="stage" class:collapsed={view.collapsed} data-testid="stage">
      <ChatPane
        agent={view.agent}
        messages={chat.messages}
        onSend={(text) => bus.emit({ type: "chat/send", text, source: "user" })}
        panelOpen={!view.collapsed}
        onTogglePanel={() => bus.emit({ type: "workbench/toggle" })}
      />

      <!-- 收起 = 不渲染（聊天区自然撑满） -->
      {#if !view.collapsed}
        <WorkbenchPane
          agentId={view.agent.id}
          tabs={view.tabs}
          active={view.active}
          pinnedIds={view.pinnedIds}
          blank={view.blank}
          candidates={wb.candidates}
          onOpenTab={(id) => bus.emit({ type: "workbench/open", workbenchId: id })}
          onCloseTab={(id) => bus.emit({ type: "workbench/close", workbenchId: id })}
          onActivateTab={(id) => bus.emit({ type: "workbench/activate", workbenchId: id })}
          onTogglePin={(id) => bus.emit({ type: "workbench/pin", workbenchId: id })}
          onAsk={(text) =>
            bus.emit({
              type: "workbench/say",
              agentId: view.agent.id,
              workbenchId: view.active?.id ?? "",
              text,
            })}
        />
      {/if}
    </div>
  {/if}

  <!-- ⭐ 设置 —— **覆盖层**（平台界面，不是工作台；v7 定稿）。
       盖在会话/工作台之上，**主区域不变** ⇒ 关掉还在原处（煊拍的理由：
       主区域切走会让用户"不知道跑哪去了"）。
       ⚠️ 打开状态**复用 shell.activeNav**：点「设置」= 左栏高亮 + 打开覆盖层，
       关掉 = 取消高亮 ⇒ 一处状态，不会两边不同步。 -->
  <SettingsPanel
    open={shell.activeNav === "settings"}
    onClose={() => shell.selectNav("")}
  />

  <!-- ⭐ 文档查看器 —— `legion_show` 的界面这一面。
       它**不是工作台**（判据：能不能按会话路由 = 是不是工作台；
       文档不按会话隔离 ⇒ 平台通用能力，跟设置面板同构的覆盖层）。
       ⚠️ 它盖在**最上层**（z-index 高于设置）：看图时别被别的面板挡着。 -->
  <DocViewer />

  {#if toast}
    <div class="toast" data-testid="toast">{toast}</div>
  {/if}
</AppShell>

<style>
  /* ⭐⭐ 右侧 stage —— **一张浮起的 card**（v6 的视觉语言：左栏平 / 右侧浮）。
     内部左右两栏（聊天 + 工作台）共用这一个背景 + 圆角 + 阴影，
     只靠一条分隔线分栏 ⇒ 看起来是**同一张 card**。 */
  .stage {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    background: var(--pane);
    border-radius: var(--r-pane);
    /* 投影 + 一圈很淡的高光边（深色下只靠阴影浮不起来） */
    box-shadow:
      var(--shadow-card),
      0 0 0 1px var(--border),
      0 1px 0 var(--card-hi) inset;
    overflow: hidden;
  }

  .dev {
    flex: 1;
    min-width: 0;
    padding: 20px 24px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .dev h2 {
    font-size: var(--fs-body);
    font-weight: var(--fw-medium);
    color: var(--text-2);
    margin-top: 8px;
  }

  .dev h2 small {
    font-weight: var(--fw-normal);
    color: var(--text-5);
    margin-left: 6px;
    font-size: var(--fs-meta);
  }

  .mini-btn {
    margin-left: 10px;
    padding: 2px 9px;
    border: 1px solid var(--border-strong);
    border-radius: 5px;
    background: var(--pane);
    color: var(--text-3);
    font-size: var(--fs-meta);
    cursor: pointer;
  }

  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .stat-chip {
    font-size: var(--fs-meta);
    padding: 3px 9px;
    border-radius: 6px;
    background: var(--pane);
    border: 1px solid var(--border-strong);
    color: var(--text-2);
  }

  .stat-chip b {
    color: var(--accent);
    margin-left: 3px;
  }

  .logbox {
    max-height: 220px;
    overflow: auto;
    padding: 10px 12px;
    border: 1px solid var(--border-soft);
    border-radius: 8px;
    background: var(--sunken-2);
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    line-height: var(--lh-loose);
  }

  .logline {
    display: flex;
    gap: 10px;
    white-space: nowrap;
  }

  .logline .seq {
    color: var(--text-5);
    min-width: 30px;
  }

  .logline .etype {
    color: var(--info);
    min-width: 150px;
  }

  .logline .edata {
    color: var(--ok);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .controls {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
  }

  .controls button {
    padding: 5px 11px;
    border: 1px solid var(--border-strong);
    border-radius: 6px;
    background: var(--pane);
    color: var(--text-2);
    font-size: var(--fs-name);
    cursor: pointer;
  }

  .controls button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .controls button.active {
    border-color: var(--accent-line);
    color: var(--accent-text);
  }

  .controls .spacer {
    flex: 1;
  }

  .progress {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .stage-mini {
    padding: 12px;
    border: 1px solid var(--border-soft);
    border-radius: 8px;
    background: var(--sunken-2);
    min-height: 6rem;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .mini {
    font-size: var(--fs-body);
    color: var(--text-1);
  }

  .mini[data-status="error"] {
    color: var(--danger);
  }

  .mini b {
    color: var(--text-4);
    margin-right: 6px;
    font-weight: var(--fw-medium);
  }

  .empty {
    color: var(--text-5);
    font-size: var(--fs-name);
  }

  /* dev 面板：平台工具执行条（只在 dev 出现） */
  .dev-msg {
    margin-top: 6px;
    font-size: 11.5px;
    color: var(--ok);
  }
  .dev-msg.err {
    color: var(--danger);
  }
  .doc-open {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 14px;
  }
  .doc-open input {
    flex: 1;
    max-width: 420px;
    padding: 5px 9px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--sunken);
    color: var(--text-1);
    font-family: var(--font-mono, ui-monospace, monospace);
    font-size: 12px;
  }
  .doc-open .muted {
    color: var(--text-3);
    font-size: 11.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 340px;
  }

  /* 提示条：挂在 app 级 —— 右栏收起时也要看得见 */
  .toast {
    position: absolute;
    left: 50%;
    top: 12px;
    transform: translateX(-50%);
    max-width: 520px;
    height: 30px;
    display: flex;
    align-items: center;
    padding: 0 13px;
    border-radius: 15px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    background: var(--hover);
    border: 1px solid var(--border-hi);
    color: var(--text-1);
    font-size: var(--fs-name);
    box-shadow: var(--shadow-pop);
    z-index: 20;
    pointer-events: none;
  }
</style>
