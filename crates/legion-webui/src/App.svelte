<script lang="ts">
  import { onMount } from "svelte";
  import { ipc, type Session } from "$lib/ipc";
  import { createShellStore } from "$lib/shell/shell.svelte";
  import { createChatStore } from "$lib/chat/chatStore.svelte";
  import type { AgentStreamEvent } from "$lib/ipc";
  import { scenes } from "$lib/chat/fixtures";

  import AppShell from "$lib/components/AppShell.svelte";
  import Rail from "$lib/components/Rail.svelte";
  import SessionList from "$lib/components/SessionList.svelte";
  import ChatPane from "$lib/components/ChatPane.svelte";
  import WorkbenchPane from "$lib/components/WorkbenchPane.svelte";
  import StateWall from "$lib/components/StateWall.svelte";

  const shell = createShellStore();
  const chat = createChatStore();

  let sessions = $state<Session[]>([]);

  // ---- 开发面板（状态墙 + 事件流回放），仅在 rail 点「开发面板」时显示 ----
  let sceneKey = $state<keyof typeof scenes>("plain");
  let pushed = $state<AgentStreamEvent[]>([]);
  /** 纯视图状态：是否正在自动播放（timer 本体不是响应式的，用这个布尔驱动 UI） */
  let playing = $state(false);
  let timer: ReturnType<typeof setInterval> | null = null;
  const frames = $derived(scenes[sceneKey].frames);
  const atEnd = $derived(pushed.length >= frames.length);

  onMount(async () => {
    await chat.connect();
    sessions = await ipc.call("listSessions", {});
    if (sessions[0]) await selectSession(sessions[0].id);
    return () => {
      chat.disconnect();
      if (timer) clearInterval(timer);
    };
  });

  /** 切换会话：拉该会话的历史消息 */
  async function selectSession(id: string) {
    shell.selectSession(id);
    const msgs = await ipc.call("getMessages", { sessionId: id });
    chat.load(msgs);
  }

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
</script>

<AppShell>
  <Rail active={shell.activeNav} onSelect={shell.selectNav} />

  {#if shell.activeNav === "dev"}
    <!-- 开发面板（毛胚期用，不参与正式界面） -->
    <section class="pane dev scroll">
      <h2>状态墙 <small>所有状态一次展现</small></h2>
      <StateWall />

      <h2>事件流回放 <small>帧序列 + 显式 step，确定性</small></h2>
      <div class="controls">
        {#each Object.entries(scenes) as [key, s] (key)}
          <button
            class:active={key === sceneKey}
            onclick={() => pickScene(key as keyof typeof scenes)}>{s.label}</button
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
    <SessionList
      {sessions}
      activeId={shell.activeSessionId}
      onSelect={selectSession}
    />

    <ChatPane
      session={sessions.find((s) => s.id === shell.activeSessionId) ?? null}
      messages={chat.messages}
      onSend={(t) => chat.send(t)}
    />

    <WorkbenchPane
      tabs={shell.tabs}
      activeTabId={shell.activeTabId}
      onSelect={shell.setActiveTab}
      onClose={shell.closeTab}
    />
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
</style>
