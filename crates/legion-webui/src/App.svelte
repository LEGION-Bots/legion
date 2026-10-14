<script lang="ts">
  import { onMount } from "svelte";
  import { ipc } from "$lib/ipc";
  import type { AgentStreamEvent } from "$lib/ipc";
  import { createShellStore } from "$lib/shell/shell.svelte";
  import { createChatStore } from "$lib/chat/chatStore.svelte";
  import { createWorkbenchStore } from "$lib/workbench/store.svelte";
  import { scenes } from "$lib/chat/fixtures";

  import AppShell from "$lib/components/AppShell.svelte";
  import Rail from "$lib/components/Rail.svelte";
  import SessionList from "$lib/components/SessionList.svelte";
  import ChatPane from "$lib/components/ChatPane.svelte";
  import WorkbenchPane from "$lib/components/WorkbenchPane.svelte";
  import StateWall from "$lib/components/StateWall.svelte";

  const shell = createShellStore();
  const chat = createChatStore();
  const wb = createWorkbenchStore();

  /** toast 文案（纯视图状态） */
  let toast = $state("");
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  function say(msg: string) {
    toast = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = ""), 2400);
  }

  // ---- 开发面板（状态墙 + 事件流回放）----
  let sceneKey = $state<keyof typeof scenes>("plain");
  let pushed = $state<AgentStreamEvent[]>([]);
  let playing = $state(false);
  let timer: ReturnType<typeof setInterval> | null = null;
  const frames = $derived(scenes[sceneKey].frames);
  const atEnd = $derived(pushed.length >= frames.length);

  onMount(async () => {
    await chat.connect();
    await loadMessages(wb.view.agent.id);
    return () => {
      chat.disconnect();
      if (timer) clearInterval(timer);
      if (toastTimer) clearTimeout(toastTimer);
    };
  });

  async function loadMessages(agentId: string) {
    const msgs = await ipc.call("getMessages", { sessionId: agentId });
    chat.load(msgs);
  }

  /** 切会话（点会话行） */
  async function selectAgent(id: string) {
    if (id === wb.view.agent.id && wb.view.state !== "ownerless") return;
    wb.selectAgent(id);
    await loadMessages(id);
  }

  /**
   * 左栏工作台图标。
   * - 有主理人 → 切到它的主理人（1:1 ⇒ 选工作台 ≡ 选 agent）
   * - 无主理人 → 独立打开（全屏，不挂会话）
   */
  async function selectWorkbench(target: (typeof wb.workbenches)[number]) {
    const before = wb.view.agent.id;
    wb.selectWorkbench(target);
    const after = wb.view.agent.id;
    if (after !== before && wb.view.state !== "ownerless") {
      await loadMessages(after);
      say(`已切到「${target.name}」· 主理人 ${wb.nameOf(after)}`);
    } else if (wb.view.state === "ownerless") {
      say(`已打开「${target.name}」· 无主理人，不挂会话`);
    } else {
      say(`已展开「${target.name}」· 聊天区撑满`);
    }
  }

  /** 聊天头入口：显示 / 隐藏右栏 */
  function togglePane() {
    const before = wb.view.collapsed;
    const st = wb.view.state;
    wb.togglePane();
    const after = wb.view.collapsed;
    if (st === "no-wb") {
      say(after ? `${wb.view.agent.name}还没有工作台 · 点「＋ 挂一个工作台」` : "选一个工作台挂给" + wb.view.agent.name);
    } else if (after && !before) {
      say("工作台已收起 · 聊天区撑满");
    } else if (before && !after) {
      say(`工作台已展开 · ${wb.view.workbench?.name ?? ""}`);
    }
  }

  /** 右栏 ✕：一律「隐藏右栏」（位置与语义恒定） */
  function hidePane() {
    const st = wb.view.state;
    wb.hidePane();
    if (st === "ownerless") say(`已关闭工作台 · 回到 ${wb.view.agent.name}`);
    if (st === "no-wb" && wb.view.collapsed) say("工作台已收起 · 聊天区撑满");
  }

  /** 「求帮忙」= `ui/message`：以「你」的身份进对话（可见 = 可审计 = 天然 consent） */
  function ask(text: string) {
    chat.send(text);
    say("已以「你」的身份发进对话（ui/message）");
  }

  function pickWorkbench(id: string) {
    say(id === "__new" ? "打开市场，装一个新工作台 —— 待定" : wb.claimWorkbench(id, wb.view.agent.id));
  }

  // ---- 事件流回放 ----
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
          label: view.workbench ? view.workbench.name : "挂一个工作台",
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
    onSelectWorkbench={selectWorkbench}
    nameOf={wb.nameOf}
  />

  {#if shell.isDev}
    <section class="pane dev scroll">
      <h2>状态墙 <small>所有状态一次展现</small></h2>
      <StateWall />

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
    <SessionList
      agents={wb.agents}
      activeId={view.state === "ownerless" ? null : view.agent.id}
      onSelect={selectAgent}
      badgeOf={wb.badgeOf}
    />

    <!-- 聊天区（无主理人 = 独立式 ⇒ 让位，整个右侧归工作台） -->
    {#if view.state !== "ownerless"}
      <ChatPane
        agent={view.agent}
        messages={chat.messages}
        onSend={(t) => chat.send(t)}
        {entry}
        onToggleEntry={togglePane}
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
        onHide={hidePane}
        onClaim={() =>
          say("选一个 agent 来主理（1:1：已被占用的不可选）—— 待定")}
        onPick={pickWorkbench}
        onAsk={ask}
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
    font-size: 13px;
    font-weight: 500;
    color: #aaa;
    margin-top: 8px;
  }

  .dev h2 small {
    font-weight: 400;
    color: #555;
    margin-left: 6px;
    font-size: 11.5px;
  }

  .controls {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
  }

  .controls button {
    padding: 5px 11px;
    border: 1px solid #2a2a2e;
    border-radius: 6px;
    background: #161618;
    color: #bbb;
    font-size: 12px;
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
    font-size: 11.5px;
    color: #666;
  }

  .stage {
    padding: 12px;
    border: 1px solid #222;
    border-radius: 8px;
    background: #0e0e10;
    min-height: 6rem;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .mini {
    font-size: 13px;
    color: #ccc;
  }

  .mini[data-status="error"] {
    color: var(--danger);
  }

  .mini b {
    color: #777;
    margin-right: 6px;
    font-weight: 500;
  }

  .empty {
    color: #555;
    font-size: 12px;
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
    background: #23232b;
    border: 1px solid #3a3a45;
    color: #d8d8e0;
    font-size: 12px;
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.55);
    z-index: 20;
    pointer-events: none;
  }
</style>
