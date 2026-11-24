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
   * ## pin 的界面 2026-11-22 摘掉了（煊拍）
   *
   * 摘之前：unpinned 的 tab 上并排两个图标（淡图钉 + ✕），pinned 的只有图钉。
   * 摘的理由是**这个功能没兑现它当初的承诺**：
   *
   * | 当初想用它做的事 | 代码事实 |
   * |---|---|
   * | pin 时 attach MCP App | ❌ 从来不是。attach 由 `commitTabs` 按 appId 引用计数驱动，pin 不在链上 |
   * | 重启后默认打开 pin 的 app | ❌ 不存在。`tabs` 根本不持久化（`store.svelte.ts` 内存对象） |
   * | 置顶 + 防误关 | ✅ 唯一真实的 —— 但误关只丢「下个 turn 的界面入口」 |
   *
   * ⇒ 界面上的图钉摘掉；`✕` 常驻（未 pin 时它本来就在，所以「关得掉」没变）。
   *   从此这个 tab 条**没有任何悬停才露的隐藏动作**。
   *
   * ⚠️ `Tab.pinned` / `togglePinById` / `workbench/pin` 事件那几层，2026-11-22 已由 #844 清干净了
   *   （界面这一层先落地：#843）。
   */
  import { ChevronLeft, Plus, X } from "@lucide/svelte";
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
    onAddBlank: () => void;
    /**
     * **抽屉形态专属**：点「返回聊天」= 收起抽屉（`undefined` = 内联栏形态，不渲染）。
     *
     * ⚠️ 中档有遮罩可点，小档抽屉是全宽的 —— 遮罩被完全盖住，
     * 没有这个按钮的话人会被关在抽屉里（只能靠 `Mod+.` 那条热键）。
     */
    onBackToChat?: () => void;
  }

  let { tabs, activeId, apps, onActivate, onClose, onAddBlank, onBackToChat }: Props = $props();

  /** tab 上显示的名字。blank 用「新标签页」；目录里找不到就老实显示 id。 */
  function labelOf(tab: Tab): string {
    // ⚠️ 先存局部变量：`tab.target` 在箭头函数里取，narrowing 不跨闭包
    const target = tab.target;
    if (target.kind === "blank") return t().dock.blankTab;
    const app = apps.find((a) => a.id === target.appId);
    // ⚠️ 不编一个名字：目录里没有（被卸载）就显示 id，那是真实的标识
    return app?.name ?? target.appId;
  }

  /**
   * tab 上那个小方块里的字 —— 就是启动台卡片上的同一个 `app.badge`。
   *
   * 有了它，人在 tab 条上一眼就能认出「这条是哪份东西」，不必读文字
   * （两个 tab 都叫「文档」时，文字本身也分不出区别）。
   *
   * ⚠️ blank tab **没有** app ⇒ 返回 `null`，不编一个占位字符。
   */
  function badgeOf(tab: Tab): string | null {
    const target = tab.target;
    if (target.kind === "blank") return null;
    return apps.find((a) => a.id === target.appId)?.badge ?? null;
  }

  const addDisabled = $derived(tabs.length === 0);
  const addLabel = $derived(addDisabled ? t().dock.addTabDisabled : t().dock.addTab);
</script>

<div class="bar" role="tablist" data-testid="dock-tabbar">
  {#if onBackToChat}
    <Button
      variant="ghost"
      size="icon-sm"
      class="back"
      aria-label={t().dock.backToChat}
      title={t().dock.backToChat}
      data-back
      onclick={onBackToChat}
    >
      <ChevronLeft class="size-4" />
    </Button>
  {/if}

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
        {#if badgeOf(tab)}
          <span class="badge" aria-hidden="true">{badgeOf(tab)}</span>
        {/if}
        <span class="label">{labelOf(tab)}</span>
      </Button>

      <!--
        ⚠️ 这里原来有两颗图钉（pinned / unpinned 各一颗），2026-11-22 摘掉。
        剩一个常驻的 `✕` —— 它本来就在，所以「关得掉」这件事没变。
      -->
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
    height: var(--sp-6);
    border-radius: var(--radius-sm);
    color: var(--text-3);
  }

  /*
   * ⚠️ 选中的那一格**不能只靠底色**。
   *
   * panel 底是 `--sunken`(深色 #101015)。`--accent`(#23232b) 对它的差
   * 在真机上看几乎不存在 —— 2026-11-24 装修前实测：一整条 tab 上分不出
   * 哪一个是当前那个。⇒ 叠一条底部亮线（`--text-2`），强度不依赖主题。
   */
  .tab[data-active="1"] {
    background: var(--accent);
    color: var(--text-1);
    box-shadow: inset 0 -2px 0 var(--text-2);
  }

  /*
   * tab 上的 app 小方块 —— 跟启动台卡片上那个是**同一个字**（`app.badge`）。
   * 它不参与任何状态判断，只是一个让人不读文字就能认出 tab 的标记。
   */
  .badge {
    flex: 0 0 auto;
    display: grid;
    place-items: center;
    width: var(--sp-4);
    height: var(--sp-4);
    font-size: var(--fs-label);
    font-weight: var(--fw-strong);
    color: var(--text-3);
    background: var(--sunken-2);
    border-radius: var(--sp-1);
  }

  .tab[data-active="1"] .badge {
    color: var(--text-2);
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

  /* tab 上唯一的图标动作（✕）—— 常态安静，不抢 label 的注意力 */
  .tab :global(.act) {
    flex: 0 0 auto;
    color: var(--text-5);
  }

  /* 选中的那个 tab 上，✕ 可以更清楚一点 —— 但不隐藏（没有悬停才露的动作） */
  .tab[data-active="1"] :global(.act) {
    color: var(--text-4);
  }

  .bar :global(.back) {
    flex: 0 0 auto;
    color: var(--text-3);
    /* 抽屉形态里它和 tab 是两类东西（一个「离开这一栏」、一个「切 tab」）
       —— 靠一段间距分开，不要拿竖线（它会和圆角打架） */
    margin-right: var(--sp-1);
  }

  .bar :global(.add) {
    flex: 0 0 auto;
    margin-left: var(--sp-1);
  }
</style>
