<script lang="ts">
  import {
    applyEvent,
    appendUser,
    emptyState,
    type ChatState,
  } from "$lib/chat/reducer";
  import { scenes, type Scene } from "$lib/chat/fixtures";
  import type { AgentStreamEvent } from "$lib/ipc";
  import ChatView from "./ChatView.svelte";

  /**
   * 状态墙（AGENTS.md §2.2）。
   *
   * ⚠️ 每个格子**不是硬编码的 HTML**，而是「一串事件 → 喂给 reducer」跑出来的。
   * 所以这面墙本身就在验证状态机：reducer 改坏了，格子里立刻显示异常。
   *
   * 而且一次全展现：不用点、不用等、不用运气。
   */

  function upTo(scene: Scene, n: number): AgentStreamEvent[] {
    return scene.frames.slice(0, n);
  }

  const samples: { label: string; user: string; events: AgentStreamEvent[] }[] = [
    { label: "普通对话", user: scenes.plain.userText, events: scenes.plain.frames },
    { label: "流式吐一半", user: scenes.plain.userText, events: upTo(scenes.plain, 4) },
    { label: "超长文本", user: scenes.long.userText, events: scenes.long.frames },
    { label: "工具调用中", user: scenes.tool.userText, events: upTo(scenes.tool, 4) },
    { label: "工具调用完", user: scenes.tool.userText, events: scenes.tool.frames },
    { label: "报错态", user: scenes.error.userText, events: scenes.error.frames },
    { label: "空态", user: "", events: [] },
  ];

  const cells = samples.map((s) => {
    // 先落用户那条（这样格子里也能看到左右分流），再喂事件流
    const withUser = s.user ? appendUser(emptyState, s.user, "u-fixture") : emptyState;
    return {
      label: s.label,
      messages: s.events.reduce<ChatState>(applyEvent, withUser).messages,
    };
  });
</script>

<section class="wall">
  {#each cells as cell (cell.label)}
    <div class="cell">
      <h3>{cell.label}</h3>
      <ChatView messages={cell.messages} />
    </div>
  {/each}
</section>

<style>
  .wall {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 0.75rem;
    align-items: start;
  }

  .cell {
    padding: 0.6rem;
    border: 1px solid var(--border-soft);
    border-radius: 8px;
    background: var(--sunken-2);
  }

  .cell h3 {
    font-size: 0.7rem;
    font-weight: var(--fw-medium);
    color: var(--text-4);
    letter-spacing: 0.08em;
    margin-bottom: 0.5rem;
  }
</style>
