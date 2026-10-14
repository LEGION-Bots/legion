<script lang="ts">
  import type { Agent } from "$lib/workbench/model";

  /**
   * 左侧那个列表。
   *
   * ⚠️ **UI 上叫"会话"，模型上是"agent"** —— 不矛盾：
   * 一个 agent = 永远同一个会话（像微信里你一直是跟同一个人在同一个聊天框里聊），
   * 所以"一项 = 一个 agent = 一段对话"。UI 文案沿用用户熟悉的"会话"。
   */
  let {
    agents,
    activeId,
    onSelect,
    badgeOf,
  }: {
    agents: Agent[];
    /** 当前选中的 agent（无主理人全屏时传 null —— 不选中任何一行） */
    activeId: string | null;
    onSelect: (id: string) => void;
    /** 会话行右侧角标：有工作台给它的字；没有给 null（渲染成虚线空框） */
    badgeOf: (a: Agent) => string | null;
  } = $props();
</script>

<aside class="pane sessions">
  <div class="pane-head">
    <div class="t">会话</div>
    <button class="plus" aria-label="新建会话">＋</button>
  </div>

  <div class="sess-list scroll">
    {#each agents as a (a.id)}
      <button
        class="session"
        class:active={a.id === activeId}
        data-session={a.id}
        onclick={() => onSelect(a.id)}
      >
        <span class="av">{a.avatar}</span>
        <span class="sess-meta">
          <span class="sess-name">
            {a.name}
            {#if a.online}<i class="dot" title="在线"></i>{/if}
          </span>
          <span class="sess-prev">{a.preview}</span>
        </span>
        <!-- ⭐ 1:1 的可视化：这一行 agent 绑的工作台 -->
        {#if badgeOf(a)}
          <span class="sess-wb" title="它绑的工作台">{badgeOf(a)}</span>
        {:else}
          <span class="sess-wb none" title="没有工作台">—</span>
        {/if}
      </button>
    {/each}
  </div>
</aside>

<style>
  .sessions {
    width: 268px;
    flex: 0 0 268px;
    display: flex;
    flex-direction: column;
    padding: 0 12px 12px;
    min-height: 0;
  }

  .pane-head {
    height: 52px;
    flex: 0 0 52px;
    display: flex;
    align-items: center;
    padding: 0 6px;
  }

  .pane-head .t {
    font-size: 12.5px;
    color: #7d7d87;
    letter-spacing: 0.5px;
  }

  .plus {
    margin-left: auto;
    width: 26px;
    height: 26px;
    border-radius: var(--r-sm);
    border: 1px solid #2b2b34;
    background: #1b1b22;
    color: #8f8f99;
    font-size: 15px;
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .plus:hover {
    background: #22222a;
    color: #c9c9d2;
  }

  .sess-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: 0;
  }

  .session {
    display: flex;
    gap: 11px;
    align-items: center;
    padding: 9px;
    border-radius: var(--r-item);
    border: 1px solid transparent;
    background: transparent;
    cursor: pointer;
    text-align: left;
    color: inherit;
    font: inherit;
    width: 100%;
  }

  .session.active {
    background: var(--pane-2);
    border-color: #2c2c35;
  }

  .av {
    width: 42px;
    height: 42px;
    flex: 0 0 42px;
    border-radius: var(--r-item);
    background: #21212a;
    color: #a5a5b1;
    display: grid;
    place-items: center;
    font-size: 15px;
  }

  .session.active .av {
    background: rgba(245, 165, 36, 0.15);
    color: var(--accent);
  }

  .sess-meta {
    min-width: 0;
    flex: 1;
    display: flex;
    flex-direction: column;
  }

  .sess-name {
    font-size: 13.5px;
    color: #e3e3ea;
    font-weight: 600;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ok);
    display: inline-block;
  }

  .sess-prev {
    font-size: 12px;
    color: #74747e;
    margin-top: 3px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* ---- 工作台角标（1:1 可视化）---- */
  .sess-wb {
    flex: 0 0 auto;
    width: 24px;
    height: 24px;
    border-radius: var(--r-sm);
    background: #1e1e26;
    border: 1px solid #2c2c35;
    color: #7d7d87;
    display: grid;
    place-items: center;
    font-size: 11.5px;
  }

  /* 没有工作台 → 虚线空框 */
  .sess-wb.none {
    border-style: dashed;
    border-color: #2a2a32;
    color: #4d4d57;
  }

  .session.active .sess-wb {
    color: var(--accent);
    border-color: var(--accent-line);
    background: var(--accent-soft);
  }

  .session.active .sess-wb.none {
    background: transparent;
    border-style: dashed;
    border-color: #3a3a45;
    color: #6b6b75;
  }
</style>
