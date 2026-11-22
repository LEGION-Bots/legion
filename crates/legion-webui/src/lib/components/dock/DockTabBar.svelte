<script lang="ts">
  /**
   * ⭐ **tab 条** —— 右栏容器的顶部（#239 第二步）。
   *
   * ## 它是**纯展示 + 回调**：不认识 store，也不改状态
   *
   * 状态在 `lib/workbench/store.svelte.ts`，这里只画 `tabs` 并把人点了哪个
   * **泊位 id** 交给上层的回调。判据（一票否决）见 #239：
   *
   * > 容器里 `grep -n "tabs\["` 和 `grep -n "= \\[\\\\.\\\\.\\\\.tabs"` 必须 0 命中。
   *
   * ## 为什么不嵌套按钮
   *
   * tab 有**两个独立动作**（切过去 / 关掉它）。若把整个 tab 做成一个
   * `<button>`，里面的 ✕ 就成了 `<button>` 套 `<button>` —— HTML 非法，
   * 浏览器会把内层提到外面，点击行为变得不可预测。
   * ⇒ 外层是 `<div role="tab">`，里面**并排两个** Button 基元。
   *
   * ## ＋ 为什么在 0 tab 时置灰
   *
   * 煊 2026-11-22 拍：0 tab 时画面**已经是启动台**，再开一个 blank tab
   * 是同义反复。是 `disabled` 不是 `hidden`（位置不能跳），
   * 且必须带 `title` 说明 —— 否则它看起来就是个坏按钮。
   *
   * ## pin 的显示规则
   *
   * | 状态 | 显示 |
   * |---|---|
   * | `pinned` | 只有图钉（点它取消 pin）—— **没有 ✕**，防误关 |
   * | 未 pin | 淡图钉（点它 pin 住）+ ✕ |
   *
   * ⚠️ 未 pin 时给两个图标是**本步的判断**（`model.ts` 只说了 pinned 要藏 ✕，
   *    没说 pin 的入口在哪；不给入口就永远 pin 不了）。视觉上挤不挤要看真机，
   *    已在 PR 里标出来请煊看效果再订正。
   */
  import { Plus, Pin, X } from "@lucide/svelte";
  import type { Tab, TabId, Workbench } from "$lib/workbench/model";
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";

  interface Props {
    tabs: Tab[];
    /** 当前激活的泊位 id（`null` = 一个 tab 都没有） */
    activeId: TabId | null;
    /** 只用来把 `appId` 翻成人看的名字 —— 不参与任何状态判断 */
    apps: Workbench[];
    onActivate: (tabId: TabId) => void;
    onClose: (tabId: TabId) => void;
    onTogglePin: (tabId: TabId) => void;
    onAddBlank: () => void;
  }

  let { tabs, activeId, apps, onActivate, onClose, onTogglePin, onAddBlank }: Props = $props();

  /** tab 上显示的名字。blank 用「新标签页」；目录里找不到就老实显示 id。 */
  function labelOf(tab: Tab): string {
    // ⚠️ 先存局部变量：`tab.target` 在箭头函数里取，narrowing 不跨闭包
    const target = tab.target;
    if (target.kind === "blank") return t().dock.blankTab;
    const app = apps.find((a) => a.id === target.appId);
    // ⚠️ 不编一个名字：目录里没有（被卸载）就显示 id，那是真实的标识
    return app?.name ?? target.appId;
  }

  const addDisabled = $derived(tabs.length === 0);
  const addLabel = $derived(addDisabled ? t().dock.addTabDisabled : t().dock.addTab);
</script>

<div class="bar" role="tablist" data-testid="dock-tabbar">
  {#each tabs as tab (tab.id)}
    <div
      class="tab"
      role="presentation"
      data-active={tab.id === activeId ? "1" : undefined}
      data-tab={tab.id}
      data-kind={tab.target.kind}
    >
      <Button
        variant="ghost"
        size="sm"
        class="tab-name"
        role="tab"
        aria-selected={tab.id === activeId}
        onclick={() => onActivate(tab.id)}
      >
        <span class="label">{labelOf(tab)}</span>
      </Button>

      {#if tab.pinned}
        <Button
          variant="ghost"
          size="icon-sm"
          class="act"
          aria-label={t().workbench.unpin}
          data-pin
          onclick={() => onTogglePin(tab.id)}
        >
          <Pin class="size-3" />
        </Button>
      {:else}
        <Button
          variant="ghost"
          size="icon-sm"
          class="act dim"
          aria-label={t().workbench.pin}
          data-pin
          onclick={() => onTogglePin(tab.id)}
        >
          <Pin class="size-3" />
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          class="act"
          aria-label={t().dock.closeTab}
          data-close
          onclick={() => onClose(tab.id)}
        >
          <X class="size-3" />
        </Button>
      {/if}
    </div>
  {/each}

  <Button
    variant="ghost"
    size="icon-sm"
    class="add"
    aria-label={addLabel}
    title={addLabel}
    disabled={addDisabled}
    data-add
    onclick={onAddBlank}
  >
    <Plus class="size-4" />
  </Button>
</div>

<style>
  .bar {
    flex: 0 0 var(--h-chathead);
    height: var(--h-chathead);
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    padding: 0 var(--sp-2);
    border-bottom: 1px solid var(--border-soft);
    overflow-x: auto;
    overflow-y: hidden;
    /* 横向滚但不显示滚动条（tab 条上出现一条灰杠太吵） */
    scrollbar-width: none;
  }

  .bar::-webkit-scrollbar {
    display: none;
  }

  .tab {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    max-width: 220px;
    border-radius: var(--radius-sm);
    color: var(--text-3);
  }

  .tab[data-active="1"] {
    background: var(--accent);
    color: var(--text-1);
  }

  .tab :global(.tab-name) {
    min-width: 0;
    justify-content: flex-start;
    gap: var(--sp-1);
    padding: 0 var(--sp-2);
    color: inherit;
  }

  .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-meta);
  }

  /* 未 pin 的图钉：淡着，避免跟 ✕ 抢注意力 */
  .tab :global(.act) {
    flex: 0 0 auto;
    color: var(--text-4);
  }

  .tab :global(.act.dim) {
    color: var(--text-5);
    opacity: 0;
  }

  /* 悬停整个 tab 才把两个动作显出来 —— 常态保持安静 */
  .tab:hover :global(.act.dim) {
    opacity: 1;
  }

  .bar :global(.add) {
    flex: 0 0 auto;
    margin-left: var(--sp-1);
  }
</style>
