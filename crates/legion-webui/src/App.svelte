<script lang="ts">
  import { onMount } from "svelte";
  import { ipc } from "$lib/ipc";
  import { scenes } from "$lib/chat/fixtures";
  import { createChatStore } from "$lib/chat/chatStore.svelte";
  import type { AgentStreamEvent } from "$lib/ipc";
  import StateWall from "$lib/components/StateWall.svelte";
  import ChatView from "$lib/components/ChatView.svelte";

  const store = createChatStore();

  let sceneKey = $state<keyof typeof scenes>("plain");
  let pushed = $state<AgentStreamEvent[]>([]);
  let timer: ReturnType<typeof setInterval> | null = null;

  const frames = $derived(scenes[sceneKey].frames);
  const progress = $derived(`${pushed.length} / ${frames.length}`);
  const atEnd = $derived(pushed.length >= frames.length);

  onMount(() => {
    void store.connect();
    return () => {
      store.disconnect();
      if (timer) clearInterval(timer);
    };
  });

  function pickScene(k: keyof typeof scenes) {
    pause();
    sceneKey = k;
    pushed = [];
    store.reset();
  }

  function step() {
    const e = frames[pushed.length];
    if (!e) return;
    pushed = [...pushed, e];
    store.feed(e);
  }

  // ⚠️ 自动播放仅「人肉看动画」用（显式触发，默认静止）。
  // 测试/断言一律用 step() —— 不用 timer，要确定性（AGENTS.md §2.1）。
  function play() {
    if (timer) return;
    timer = setInterval(() => {
      const e = frames[pushed.length];
      if (!e) return pause();
      pushed = [...pushed, e];
      store.feed(e);
    }, 60);
  }

  function pause() {
    if (timer) clearInterval(timer);
    timer = null;
  }
</script>

<header>
  <h1>legion</h1>
  <span class="mode" data-mode={ipc.mode}>IPC: {ipc.mode}</span>
</header>

<main>
  <section>
    <h2>状态墙 <small>所有状态一次展现 · 不用点不用等</small></h2>
    <StateWall />
  </section>

  <section>
    <h2>
      事件流回放
      <small>帧序列 + 显式 step，确定性</small>
    </h2>

    <div class="controls">
      {#each Object.entries(scenes) as [key, s] (key)}
        <button
          class:active={key === sceneKey}
          onclick={() => pickScene(key as keyof typeof scenes)}
        >
          {s.label}
        </button>
      {/each}
      <span class="spacer"></span>
      <button onclick={step} disabled={atEnd}>▶ 推一帧</button>
      <button onclick={play} disabled={atEnd || !!timer}>⏩ 播放</button>
      <button onclick={pause} disabled={!timer}>⏸ 暂停</button>
      <button onclick={() => pickScene(sceneKey)}>↺ 重置</button>
      <code class="progress">{progress}</code>
    </div>

    <div class="stage">
      <ChatView messages={store.messages} />
    </div>
  </section>
</main>

<style>
  header {
    display: flex;
    align-items: baseline;
    gap: 0.75rem;
    padding: 1rem 1.5rem;
    border-bottom: 1px solid #1c1c1f;
  }

  h1 {
    font-size: 1rem;
    letter-spacing: 0.15em;
    text-transform: lowercase;
  }

  .mode {
    font-size: 0.7rem;
    padding: 0.1rem 0.4rem;
    border-radius: 4px;
    background: #1d1d20;
    color: #888;
  }

  .mode[data-mode="mock"] {
    color: #d8a657;
  }

  .mode[data-mode="tauri"] {
    color: #7dd87d;
  }

  main {
    padding: 1.5rem;
    display: flex;
    flex-direction: column;
    gap: 2rem;
    max-width: 1100px;
  }

  h2 {
    font-size: 0.85rem;
    font-weight: 500;
    color: #aaa;
    margin-bottom: 0.75rem;
  }

  h2 small {
    font-weight: 400;
    color: #555;
    margin-left: 0.5rem;
    font-size: 0.72rem;
  }

  .controls {
    display: flex;
    flex-wrap: wrap;
    gap: 0.4rem;
    align-items: center;
    margin-bottom: 0.75rem;
  }

  .spacer {
    flex: 1;
  }

  .controls button {
    padding: 0.35rem 0.7rem;
    border: 1px solid #2a2a2e;
    border-radius: 5px;
    background: #161618;
    color: #bbb;
    font-size: 0.75rem;
    cursor: pointer;
  }

  .controls button:hover:not(:disabled) {
    background: #222226;
  }

  .controls button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .controls button.active {
    border-color: #4a6fa5;
    color: #cfe0f5;
  }

  .progress {
    font-size: 0.72rem;
    color: #666;
  }

  .stage {
    padding: 0.75rem;
    border: 1px solid #222;
    border-radius: 8px;
    background: #0e0e10;
    min-height: 8rem;
  }
</style>
