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

  /**
   * ⚠️ 格子的**帧数必须正好停在想展示的那个状态**，多一帧少一帧就是别的状态。
   *
   * 曾经写 `upTo(scenes.tool, 4)` 想要「工具调用中」，但那 4 帧只是
   * `start` + 3 个正文字 —— **根本没到 tool_call**，格子里看不到工具。
   * （这种错不会报错，只会让人以为「工具块没做出来」）
   * ⇒ 现在用 `interleaved` 的帧数，写在下面就地标注。
   */
  const samples: { label: string; user: string; events: AgentStreamEvent[] }[] = [
    { label: "普通对话", user: scenes.plain.userText, events: scenes.plain.frames },
    { label: "流式吐一半", user: scenes.plain.userText, events: upTo(scenes.plain, 4) },
    { label: "超长文本", user: scenes.long.userText, events: scenes.long.frames },
    // interleaved 前 11 帧 = turn_start + iter_start + 8 字正文 + tool_call
    { label: "工具调用中", user: scenes.interleaved.userText, events: upTo(scenes.interleaved, 11) },
    { label: "工具调用完", user: scenes.tool.userText, events: scenes.tool.frames },
    // ⭐ 这格是 `parts[]` 的**验收格子**：五段交错，老形状渲染不出这个顺序
    {
      label: "交错（正文/工具/正文）",
      user: scenes.interleaved.userText,
      events: scenes.interleaved.frames,
    },
    // ⭐⭐ 这格是**时间线（①）的验收格子**：3 个 iter + 竖线圆点 + 总耗时
    {
      label: "多迭代（3 轮 + 总耗时）",
      user: scenes.multiIter.userText,
      events: scenes.multiIter.frames,
    },
    // ⭐ 只有思考、没有正文 —— 「碰到空不显示」，不该出现空气泡
    {
      label: "只有思考",
      user: scenes.thinkingOnly.userText,
      events: scenes.thinkingOnly.frames,
    },
    // ⚠️ 三档异常结束 —— MaxIterations 必须显眼（不然用户以为它还在想）
    { label: "被打断", user: scenes.aborted.userText, events: scenes.aborted.frames },
    {
      label: "迭代到上限",
      user: scenes.maxIterations.userText,
      events: scenes.maxIterations.frames,
    },
    { label: "报错态", user: scenes.error.userText, events: scenes.error.frames },
    // ⭐ 两个事实**同时成立**：跑满迭代（循环层）+ 回复被截断（调用层）。
    // 相邻放这两格，改坏了当场能对比出来。
    {
      label: "跑满 + 被截断（两个都要说）",
      user: scenes.truncated.userText,
      events: scenes.truncated.frames,
    },
    // ⚠️ 反例场：数据层两个事实都在，展示层**只给一个**
    {
      label: "打断压倒截断（只显示打断）",
      user: scenes.abortedWithLength.userText,
      events: scenes.abortedWithLength.frames,
    },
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
