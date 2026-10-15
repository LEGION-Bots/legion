<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";

  let {
    agentName,
    candidates,
    onPick,
  }: {
    agentName: string;
    candidates: { id: string; name: string; badge: string }[];
    onPick: (id: string) => void;
  } = $props();
</script>

<div class="wb-empty">
  <div class="ring">＋</div>
  <div class="title">{t().workbench.pickTitle(agentName)}</div>
  <div class="desc">
    {t().workbench.pickPitch1}<br />{t().workbench.pickPitch2}
  </div>

  <div class="pick-list">
    {#each candidates as c (c.id)}
      <button class="pick-item" data-pick={c.id} onclick={() => onPick(c.id)}>
        <span class="pick-ico">{c.badge}</span>
        <span class="pick-meta">
          <span class="pick-name">{c.name}</span>
          <span class="pick-sub">{t().workbench.pickUnclaimed(agentName)}</span>
        </span>
        <span class="pick-tag">{t().workbench.canMount}</span>
      </button>
    {/each}
    <button class="pick-item" data-pick="__new" onclick={() => onPick("__new")}>
      <span class="pick-ico">＋</span>
      <span class="pick-meta">
        <span class="pick-name">{t().workbench.installNew}</span>
        <span class="pick-sub">{t().workbench.installSub}</span>
      </span>
    </button>
  </div>
</div>

<style>
  .wb-empty {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 14px;
    padding: 40px;
    text-align: center;
    overflow: auto;
  }

  .ring {
    width: 64px;
    height: 64px;
    border-radius: 18px;
    border: 1.5px dashed var(--border-hi);
    color: var(--text-5);
    display: grid;
    place-items: center;
    font-size: 26px;
  }

  .title {
    font-size: 14.5px;
    color: var(--text-2);
    font-weight: var(--fw-strong);
  }

  .desc {
    font-size: var(--fs-name);
    color: var(--text-4);
    line-height: var(--lh-loose);
    max-width: 380px;
  }

  .pick-list {
    margin-top: 10px;
    width: 100%;
    max-width: 470px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .pick-item {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 11px 13px;
    border-radius: var(--r-item);
    border: 1px solid var(--border-strong);
    background: var(--pane);
    cursor: pointer;
    text-align: left;
    font-family: inherit;
    color: inherit;
    transition:
      background 0.15s,
      border-color 0.15s;
  }

  .pick-item:hover {
    background: var(--pane-2);
    border-color: var(--border-hi);
  }

  .pick-ico {
    width: 34px;
    height: 34px;
    flex: 0 0 34px;
    border-radius: 9px;
    background: var(--pane-2);
    border: 1px solid var(--border-strong);
    color: var(--text-3);
    display: grid;
    place-items: center;
    font-size: 14px;
  }

  .pick-meta {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .pick-name {
    font-size: var(--fs-body);
    color: var(--text-1);
    font-weight: var(--fw-strong);
  }

  .pick-sub {
    font-size: var(--fs-meta);
    color: var(--text-4);
    margin-top: 3px;
  }

  .pick-tag {
    font-size: var(--fs-meta);
    color: var(--text-4);
    border: 1px solid var(--border-strong);
    border-radius: 6px;
    padding: 2px 7px;
    white-space: nowrap;
  }
</style>
