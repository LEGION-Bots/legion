<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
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
    <div class="t">{t().sessions.title}</div>
    <button class="plus" aria-label={t().sessions.newSession}>＋</button>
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
            {#if a.online}<i class="dot" title={t().agent.online}></i>{/if}
          </span>
          <span class="sess-prev">{a.preview}</span>
        </span>
        <!-- ⭐ 1:1 的可视化：这一行 agent 绑的工作台 -->
        {#if badgeOf(a)}
          <span class="sess-wb" title={t().agent.boundWorkbench}>{badgeOf(a)}</span>
        {:else}
          <span class="sess-wb none" title={t().agent.noWorkbench}>—</span>
        {/if}
      </button>
    {/each}
  </div>
</aside>

<style>
  .sessions {
    width: var(--w-sessions);
    flex: 0 0 var(--w-sessions);
    display: flex;
    flex-direction: column;
    padding: 0 var(--pad-app) var(--pad-app);
    min-height: 0;
  }

  .pane-head {
    height: var(--h-pane-head);
    flex: 0 0 var(--h-pane-head);
    display: flex;
    align-items: center;
    padding: 0 4px;
  }

  .pane-head .t {
    font-size: var(--fs-name);
    color: var(--text-3);
    letter-spacing: 0.5px;
  }

  .plus {
    margin-left: auto;
    width: 22px;
    height: 22px;
    border-radius: var(--r-sm);
    border: 1px solid var(--border-strong);
    background: var(--pane-2);
    color: var(--text-3);
    font-size: 15px;
    display: grid;
    place-items: center;
    cursor: pointer;
  }

  .plus:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  .sess-list {
    display: flex;
    flex-direction: column;
    gap: var(--gap-sess);
    min-height: 0;
  }

  .session {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: var(--pad-sess);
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
    border-color: var(--border-strong);
  }

  .av {
    width: var(--sz-avatar);
    height: var(--sz-avatar);
    flex: 0 0 var(--sz-avatar);
    border-radius: var(--r-item);
    background: var(--hover);
    color: var(--text-2);
    display: grid;
    place-items: center;
    font-size: var(--fs-body);
  }

  .session.active .av {
    background: var(--accent-hi);
    color: var(--accent);
  }

  .sess-meta {
    min-width: 0;
    flex: 1;
    display: flex;
    flex-direction: column;
  }

  .sess-name {
    font-size: var(--fs-name);
    color: var(--text-1);
    font-weight: var(--fw-strong);
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ok);
    display: inline-block;
  }

  .sess-prev {
    font-size: var(--fs-meta);
    color: var(--text-4);
    margin-top: 2px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* ---- 工作台角标（1:1 可视化）---- */
  .sess-wb {
    flex: 0 0 auto;
    width: 20px;
    height: 20px;
    border-radius: 6px;
    background: var(--pane-2);
    border: 1px solid var(--border-strong);
    color: var(--text-3);
    display: grid;
    place-items: center;
    font-size: var(--fs-meta);
  }

  /* 没有工作台 → 虚线空框 */
  .sess-wb.none {
    border-style: dashed;
    border-color: var(--border-strong);
    color: var(--text-5);
  }

  .session.active .sess-wb {
    color: var(--accent);
    border-color: var(--accent-line);
    background: var(--accent-soft);
  }

  .session.active .sess-wb.none {
    background: transparent;
    border-style: dashed;
    border-color: var(--border-hi);
    color: var(--text-4);
  }
</style>
