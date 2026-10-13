<script lang="ts">
  import {
    navBottom,
    navMain,
    navWorkbenches,
    type NavItem,
  } from "$lib/shell/nav";

  let {
    active,
    onSelect,
  }: { active: string; onSelect: (item: NavItem) => void } = $props();
</script>

{#snippet railBtn(item: NavItem)}
  <button
    class="rail-btn"
    class:active={active === item.id}
    data-label={item.label}
    data-nav={item.id}
    onclick={() => onSelect(item)}
    aria-label={item.label}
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
    {@render railBtn(item)}
  {/each}

  <div class="rail-sep"></div>

  {#each navWorkbenches as item (item.id)}
    {@render railBtn(item)}
  {/each}

  <div class="rail-spacer"></div>

  <div class="rail-sep"></div>
  {#each navBottom as item (item.id)}
    {@render railBtn(item)}
  {/each}
</aside>

<style>
  .rail {
    width: 76px;
    flex: 0 0 76px;
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 18px 0 14px;
    gap: 8px;
    background: #131318;
  }

  .rail-btn {
    position: relative;
    width: 48px;
    height: 48px;
    border-radius: var(--r-pane);
    border: 1px solid transparent;
    background: transparent;
    color: #8b8b96;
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
    background: #1e1e26;
    color: #c9c9d2;
  }

  .rail-btn.active {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent);
  }

  .rail-sep {
    width: 32px;
    height: 1px;
    background: #2a2a32;
    margin: 6px 0;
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
    background: #26262f;
    border: 1px solid #3a3a45;
    border-radius: var(--r-sm);
    color: #e4e4ec;
    font-size: 12.5px;
    font-weight: 500;
    letter-spacing: 0.2px;
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.55);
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
    background: #26262f;
    border-left: 1px solid #3a3a45;
    border-bottom: 1px solid #3a3a45;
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
