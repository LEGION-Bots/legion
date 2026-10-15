<script lang="ts">
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import type { AgentStreamEvent } from "$lib/ipc";
  import { createShellStore } from "$lib/shell/shell.svelte";
  import { createChatStore } from "$lib/chat/chatStore.svelte";
  import { createWorkbenchStore } from "$lib/workbench/store.svelte";
  import { getWorkbenchRuntimes } from "$lib/workbench/runtimes.svelte";
  import { getBus, eventLog, eventStats, clearEventLog } from "$lib/events/bus.svelte";
  import { wireEvents } from "$lib/events/wire";
  import { scenes } from "$lib/chat/fixtures";

  import AppShell from "$lib/components/AppShell.svelte";
  import Rail from "$lib/components/Rail.svelte";
  import AgentList from "$lib/components/AgentList.svelte";
  import ChatPane from "$lib/components/ChatPane.svelte";
  import WorkbenchPane from "$lib/components/WorkbenchPane.svelte";
  import StateWall from "$lib/components/StateWall.svelte";
  import ManagersPanel from "$lib/components/ManagersPanel.svelte";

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

  async function loadMessages(agentId: string) {
    // ⚠️ 按 agentId 取（不是 sessionId）—— 一个 agent 就是一段对话
    const msgs = await ipc.call("getMessages", { agentId });
    chat.load(msgs);
  }

  onMount(async () => {
    // ⭐ 接线：事件 → 各域（**唯一**一处知道"谁关心什么"）
    unwire = wireEvents({ bus, chat, wb, say, loadMessages });

    // 开发期把总线挂到 window（调试/CDP 断言用；**仅 dev**）
    if (import.meta.env.DEV) {
      (window as unknown as { __BUS__?: unknown }).__BUS__ = bus;
    }

    await chat.connect();
    await loadMessages(wb.view.agent.id);

    // ---- 工作台来的信号 → 转成领域事件（宿主只 emit，不认识任何 store）----
    getWorkbenchRuntimes().setHostEventHandler((tabId, e) => {
      if (e.type === "message") {
        // ① ui/message：**自下而上的信号** —— 落到谁手里由接线板决定
        bus.emit({ type: "workbench/say", workbenchId: tabId, text: e.text });
      } else if (e.type === "context") {
        // ② update-model-context：快照（覆盖）；同样先转成事件，接线板决定去向
        bus.emit({ type: "workbench/context", workbenchId: tabId, text: e.text });
      }
    });

    return () => {
      unwire?.();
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
  const entry = $derived(
    view.state === "ownerless"
      ? null
      : {
          label: view.workbench ? view.workbench.name : t().chat.workbenchEntry,
          on: !view.collapsed,
          empty: view.state === "no-wb",
        },
  );
</script>

<AppShell>
  <Rail
    activeNav={shell.activeNav}
    onSelectNav={(item) => shell.selectNav(item.id)}
    workbenches={wb.workbenches}
    activeWorkbenchId={wb.activeWorkbenchId}
    onSelectWorkbench={(w) => bus.emit({ type: "workbench/open", workbenchId: w.id })}
    nameOf={wb.nameOf}
  />

  {#if shell.isDev}
    <section class="pane dev scroll">
      <h2>
        Managers <small>管家工作台的工具面 · 骨架（只有"查"）</small>
      </h2>
      <ManagersPanel />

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
      <div class="stage">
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
    <!-- 会话列表（无主理人全屏时：不选中任何一行） -->
    <AgentList
      agents={wb.agents}
      activeId={view.state === "ownerless" ? null : view.agent.id}
      onSelect={(id) => bus.emit({ type: "agent/select", agentId: id })}
      badgeOf={wb.badgeOf}
    />

    <!-- 聊天区（无主理人 = 独立式 ⇒ 让位，整个右侧归工作台） -->
    {#if view.state !== "ownerless"}
      <ChatPane
        agent={view.agent}
        messages={chat.messages}
        onSend={(t) => bus.emit({ type: "chat/send", text: t, source: "user" })}
        {entry}
        onToggleEntry={() => bus.emit({ type: "workbench/toggle" })}
      />
    {/if}

    <!-- 右栏：收起就不渲染（聊天区自然撑满） -->
    {#if !view.collapsed}
      <WorkbenchPane
        kind={view.state}
        workbench={view.workbench}
        ownerLabel={wb.ownerLabel}
        nameOf={wb.nameOf}
        agentName={view.agent.name}
        candidates={wb.candidates}
        onHide={() => bus.emit({ type: "workbench/hide" })}
        onClaim={() => say("选一个 agent 来主理（1:1：已被占用的不可选）—— 待定")}
        onPick={(id) =>
          id === "__new"
            ? say("打开市场，装一个新工作台 —— 待定")
            : say(wb.claimWorkbench(id, view.agent.id))}
        onAsk={(text) => bus.emit({ type: "chat/send", text, source: "workbench" })}
      />
    {/if}
  {/if}

  {#if toast}
    <div class="toast" data-testid="toast">{toast}</div>
  {/if}
</AppShell>

<style>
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

  .stage {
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
