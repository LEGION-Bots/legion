<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { navBottom, navMain, WB_ICON, type NavItem } from "$lib/shell/nav";
  import type { Workbench } from "$lib/workbench/model";

  let {
    activeNav,
    onSelectNav,
    workbenches,
    activeWorkbenchId,
    onSelectWorkbench,
    nameOf,
  }: {
    activeNav: string;
    onSelectNav: (item: NavItem) => void;
    workbenches: Workbench[];
    activeWorkbenchId: string | null;
    onSelectWorkbench: (wb: Workbench) => void;
    nameOf: (id: string) => string;
  } = $props();

  const tipOf = (wb: Workbench) =>
    wb.owner
      ? t().workbench.tipOwned(wb.name, nameOf(wb.owner))
      : t().workbench.tipOwnerless(wb.name);
</script>

{#snippet navBtn(item: NavItem)}
  {@const label = t().nav[item.id]}
  <button
    class="rail-btn"
    class:active={activeNav === item.id}
    data-label={label}
    data-nav={item.id}
    onclick={() => onSelectNav(item)}
    aria-label={label}
  >
    <svg
      width="22"
      height="22"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.8"
      stroke-linecap="round"
      stroke-linejoin="round">{@html item.svg}</svg>
  </button>
{/snippet}

<aside class="pane rail">
  {#each navMain as item (item.id)}
    {@render navBtn(item)}
  {/each}

  <div class="rail-sep"></div>
  <div class="rail-label">{t().workbench.title}</div>

  {#each workbenches as wb (wb.id)}
    <!-- ⭐ 两种框：实线 = 有主理人（有"人"，随会话走）/ 虚线 = 无主理人（空位） -->
    <button
      class="rail-btn"
      class:active={activeWorkbenchId === wb.id}
      class:ownerless={wb.owner === null}
      data-label={tipOf(wb)}
      data-wb={wb.id}
      onclick={() => onSelectWorkbench(wb)}
      aria-label={wb.name}
    >
      <svg
        width="22"
        height="22"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        stroke-width="1.8"
        stroke-linecap="round"
        stroke-linejoin="round">{@html WB_ICON[wb.id] ?? ""}</svg>
    </button>
  {/each}

  <div class="rail-spacer"></div>

  <div class="rail-sep"></div>
  {#each navBottom as item (item.id)}
    {@render navBtn(item)}
  {/each}
</aside>

<style>
  .rail {
    width: var(--w-rail);
    flex: 0 0 var(--w-rail);
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 12px 0 10px;
    gap: 6px;
    background: var(--pane);
  }

  .rail-label {
    height: 12px;
    line-height: 12px;
    font-size: var(--fs-label);
    color: var(--text-5);
    letter-spacing: 0.6px;
    margin-bottom: 1px;
  }

  .rail-btn {
    position: relative;
    width: var(--sz-railbtn);
    height: var(--sz-railbtn);
    border-radius: var(--r-pane);
    border: 1px solid transparent;
    background: transparent;
    color: var(--text-3);
    display: grid;
    place-items: center;
    cursor: pointer;
    transition:
      background 0.15s,
      color 0.15s,
      border-color 0.15s;
  }

  .rail-btn :global(svg) {
    display: block;
  }

  .rail-btn:hover {
    background: var(--pane-2);
    color: var(--text-1);
  }

  .rail-btn.active {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent);
  }

  /* 无主理人 = 虚线框（"空位"的视觉） */
  .rail-btn.ownerless {
    border-color: var(--border-hi);
    border-style: dashed;
  }

  .rail-btn.active.ownerless {
    border-style: solid;
    border-color: var(--accent-line);
  }

  .rail-sep {
    width: 28px;
    height: 1px;
    background: var(--hover);
    margin: 4px 0;
    flex: 0 0 1px;
  }

  .rail-spacer {
    flex: 1;
  }

  /* ---- tooltip（悬停显示全名）---- */
  .rail-btn::after {
    content: attr(data-label);
    position: absolute;
    left: calc(100% + 12px);
    top: 50%;
    transform: translateY(-50%) translateX(-4px);
    height: 28px;
    display: flex;
    align-items: center;
    padding: 0 11px;
    white-space: nowrap;
    background: var(--hover);
    border: 1px solid var(--border-hi);
    border-radius: var(--r-sm);
    color: var(--text-1);
    font-size: var(--fs-name);
    font-weight: var(--fw-medium);
    letter-spacing: 0.2px;
    box-shadow: var(--shadow-pop);
    opacity: 0;
    pointer-events: none;
    z-index: 30;
    transition:
      opacity 0.13s ease,
      transform 0.13s ease;
  }

  .rail-btn::before {
    content: "";
    position: absolute;
    left: calc(100% + 6px);
    top: 50%;
    margin-top: -4px;
    width: 8px;
    height: 8px;
    background: var(--hover);
    border-left: 1px solid var(--border-hi);
    border-bottom: 1px solid var(--border-hi);
    transform: rotate(45deg) scale(0.6);
    transform-origin: center;
    opacity: 0;
    pointer-events: none;
    z-index: 30;
    transition:
      opacity 0.13s ease,
      transform 0.13s ease;
  }

  .rail-btn:hover::after {
    opacity: 1;
    transform: translateY(-50%) translateX(0);
  }

  .rail-btn:hover::before {
    opacity: 1;
    transform: rotate(45deg) scale(1);
  }
</style>
