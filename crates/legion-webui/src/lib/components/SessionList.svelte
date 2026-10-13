<script lang="ts">
  import type { Session } from "$lib/ipc";

  let {
    sessions,
    activeId,
    onSelect,
  }: {
    sessions: Session[];
    activeId: string | null;
    onSelect: (id: string) => void;
  } = $props();
</script>

<aside class="pane sessions">
  <div class="pane-head">
    <div class="t">会话</div>
    <button class="plus" aria-label="新建会话">＋</button>
  </div>

  <div class="sess-list scroll">
    {#each sessions as s (s.id)}
      <button
        class="session"
        class:active={s.id === activeId}
        data-session={s.id}
        onclick={() => onSelect(s.id)}
      >
        <span class="av">{s.avatar}</span>
        <span class="sess-meta">
          <span class="sess-name">
            {s.name}
            {#if s.online}<i class="dot" title="在线"></i>{/if}
          </span>
          <span class="sess-prev">{s.preview}</span>
        </span>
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
</style>
