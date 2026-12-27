<script lang="ts">
  /**
   * ⭐ **tab 条** —— 右栏容器的顶部（#239 第二步）。
   *
   * ## 它是**纯展示 + 回调**：不认识 store，也不改状态
   *
   * 状态在 `lib/workbench/store.svelte.ts`，这里只画 `tabs` 并把人点了哪个
   * **泊位 id** 交给上层的回调。判据（一票否决）见 #239：
   *
   * > 容器里 `grep -n "tabs\["` 和 `grep -n "= \[\.\.\.tabs"` 必须 0 命中。
   *
   * ## ⚠️⚠️ 2026-11-24 返工：原来这里是**手搓的** `div role="tablist"` + Button
   *
   * 煊当场纠正：「你这个 tab 样式不是 shadcn-svelte 的组件样式」。他是对的 ——
   * `AGENTS.md` §2.3 铁律 4 / shadcn-svelte skill 第 0 条：**有现成组件就必须用，
   * 禁止手搓控件**。仓库里 `ui/tabs`（含 `line` 变体）、`ui/badge` 一直都在，
   * 我却连查都没查。
   *
   * 代价很具体：手搓时「选中态」只能自己想办法（我先在下面叠了一条亮线），
   * 而 `Tabs.List variant="line"` **本来就有**那条线（`after:` 伪元素）。
   * 手搓的唯一产出就是多一份要维护的判据。
   *
   * ## 两层角色分得清
   *
   * | 层 | 谁 | 干什么 |
   * |---|---|---|
   * | `Tabs.Root` | bits-ui | 受控 `value`、roving tabindex、方向键、`aria-selected` |
   * | `Tabs.List variant="line"` | 本仓库皮 | `role="tablist"` + 那条底部亮线 |
   * | `Tabs.Trigger` | 本仓库皮 | 一个 tab 的**切换**动作 |
   * | `Button`（✕） | 本仓库皮 | 同一个泊位的**关闭**动作 |
   *
   * ## ⚠️ 为什么 ✕ 在 Trigger **外面**
   *
   * tab 有**两个独立动作**（切过去 / 关掉它）。`Tabs.Trigger` 渲染出来是
   * `<button role="tab">`；把 ✕ 塞进它里面就是 `<button>` 套 `<button>` ——
   * HTML 非法，浏览器会把内层提出来，点击行为不可预测。
   * ⇒ 每个 tab 包一层 `.tab`，**并排两个**控件。
   *
   * ⚠️ 这一层 `div` 不破坏 bits-ui 的键盘导航：Trigger 是自己向 context 注册的，
   * 不看 DOM 父子层级，注册顺序 = DOM 顺序。真机验过左右方向键。
   *
   * ## ⚠️⚠️ 2026-11-24 第二次返工：`overflow-x-auto` 是个**摆设**
   *
   * 煊贴了张 6 个 tab 的截图：「常见非常多的 tab 就溢出无法滚动了」。
   * 量到的真数字（7 个 tab、视口 748）：
   *
   * | | 应有 | 实测 |
   * |---|---|---|
   * | `bar` 左边界 | 80 | **15** ← 整个抽屉被撑宽 65px |
   * | `list` 宽 | ≤ 575（父容器） | **684**，溢出 109px |
   * | `scrollWidth` / `clientWidth` | 应该不等 | **684 / 684，相等** |
   * | `＋` 按钮 | x=707 | **x=642**，被 list 压在底下 |
   *
   * 根因：`tabs-list` 的 base 类里有 **`w-fit`**（`w-fit` = 宽度等于内容宽度）。
   * 元素自己长到 684px ⇒ **永远不产生溢出** ⇒ `overflow-x-auto` 一次都没生效过。
   * 我上一轮加的那个 class 从头到尾是个假的。
   *
   * ⇒ 必须显式覆盖：`w-full` + `min-w-0`。tailwind-merge 认这三个是同一组，后写的赢。
   *
   * ## ⚠️ × 的归属：DOM 上仍在外，但**视觉上在里**
   *
   * 煊第二条：「关闭按钮不在 tab 里面」。他说的是视觉归属 —— 这排 ✕ 和 tab 之间
   * 没有任何边界，看起来像一串独立小叉，分不清谁是谁的。
   *
   * 但 `<button>` 套 `<button>` 是非法 HTML（`Tabs.Trigger` 渲染的就是 button），
   * 所以 DOM 上**不能**把 ✕ 塞进 Trigger 里。
   * ⇒ `.tab` 这层 wrapper 承担 tab 的**视觉盒子**（圆角 + hover/active 背景 + 右边距），
   *    ✕ 绝对定位到盒子右端内侧。这样视觉上它在 tab 里，结构上仍是两个并列控件。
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
  import { badgeOfTab, iconOfTab, iconUrlOfTab, labelOfTab } from "$lib/workbench/model";
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import * as Tabs from "$lib/components/ui/tabs/index.js";
  import { scrollDelta, wheelScroll } from "./tabbar-scroll.js";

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

  /**
   * tab 上显示的名字 / Badge —— **判据在 `model.ts` 的纯函数里**（可单测）。
   *
   * ⚠️ 2026-11-25：加 doc tab 时把这两个从组件内部搬走了。
   * 原来这里自己 `apps.find(a => a.id === target.appId)` —— 第三种 kind 进来后
   * 它会**静默退回 appId**（三个 tab 都叫 `doc-viewer`），而组件内函数
   * 根本写不出单测去咬住它。
   */
  const labelOf = (tab: Tab) => labelOfTab(tab, apps, t().dock.blankTab);
  const badgeOf = (tab: Tab) => badgeOfTab(tab, apps);
  const iconOf = (tab: Tab) => iconOfTab(tab, apps);
  const iconUrlOf = (tab: Tab) => iconUrlOfTab(tab, apps);

  const addDisabled = $derived(tabs.length === 0);
  const addLabel = $derived(addDisabled ? t().dock.addTabDisabled : t().dock.addTab);

  /**
   * 受控 value：`null`（0 tab）时给空串 —— `Tabs.Root` 的 `value` 不接受 null。
   *
   * ⚠️ 回写时**只在真的换了个人**时才回调：bits-ui 在某些路径上会带着同一个值
   * 再喊一次，直接透传会让 `onActivate` 白跑一趟（store 那边会重排 active）。
   */
  const value = $derived(activeId ?? "");
  function handleChange(next: string) {
    if (next && next !== activeId) onActivate(next);
  }

  /*
   * ## 横向滚动：tab 多到装不下时，三种人能滚得动
   *
   * `overflow-x-auto` 本身只是“允许滚”，但实际用起来有三种情况会卡住：
   *
   * | 场景 | 不加下面这些的话 |
   * |---|---|
   * | 切到一个在视野外的 tab | 人看不到自己在哪 |
   * | 鼠标滚轮（只有 deltaY） | 竖滚被 `overflow-y-hidden` 吃掉，什么也不发生 |
   * | 触控板横向 | 本来就行，不用管 |
   */
  let listEl = $state<HTMLElement | null>(null);

  /*
   * 两端渐隐：告诉人「那边还有 tab」。
   *
   * 煊的原话是「溢出了但无法滚动」。滚动本身修好后，还有一个隐形的坑：
   * 如果右边什么都没变（看不到被切的 tab、也看不到任何提示），人会**以为已经到底了**
   * ——那就等于还是“不能滚”。
   *
   * ⇒ 只在**真有内容**的那个方向渐隐。两侧都能滚时两侧都有。
   */
  let canLeft = $state(false);
  let canRight = $state(false);

  function syncOverflow() {
    const el = listEl;
    if (!el) return;
    const max = el.scrollWidth - el.clientWidth;
    // ⚠️ 容差 1px：`scrollLeft` 在缩放 / 亚像素布局下不一定刚好等于 max
    canLeft = el.scrollLeft > 1;
    canRight = el.scrollLeft < max - 1;
  }

  // active 一变就把它蹭进视野（切到第 9 个 tab 时，人得看得见它）
  $effect(() => {
    const id = activeId;
    const el = listEl;
    if (!id || !el) return;
    const tab = el.querySelector<HTMLElement>(`[data-tab="${CSS.escape(id)}"]`);
    if (!tab) return;
    const d = scrollDelta(el.getBoundingClientRect(), tab.getBoundingClientRect());
    if (d !== 0) el.scrollLeft += d;
    syncOverflow();
  });

  // tab 数量变了（开关 tab）也要重算 —— 可能从“能滚”变成“不用滚”
  $effect(() => {
    tabs.length;
    listEl;
    syncOverflow();
  });

  function handleWheel(e: WheelEvent) {
    const el = listEl;
    if (!el) return;
    const next = wheelScroll(el, e);
    if (next === null) return;
    e.preventDefault();
    el.scrollLeft = next;
  }
</script>

<div class="bar" data-testid="dock-tabbar">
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
      <ChevronLeft data-icon="inline-start" />
    </Button>
  {/if}

  <!--
    ⚠️ `Tabs.Root` 只包 tab 条 —— 内容区在 `DockPane` 里按 `activeApp` 分派。
       不把内容包进 `Tabs.Content`：那个分派是「启动台 / 住户」两支，
       跟 tab 是两件事（blank tab 也画启动台）。包进来会造出第二处判据。

    ⚠️ 那个 `h-full` 也不是装饰：`bar` 是 `align-items:center`，flex 子项的默认高度
       只等于**内容高**，不是 42px。Root 不撞满的话，里面 `!h-full` 的 list
       和 `height:100%` 的 tab 块全跟着变小。实测链：Root 30 → list 30 → tab 块 24
       （跟 ✕ 的 24px 一样高，于是看起来“关闭按钮不在 tab 里”）。
  -->
  <Tabs.Root value={value} onValueChange={handleChange} class="h-full min-w-0 flex-1">
    <!--
      ⚠️ 这层是**布局**（撑满 42px、内容宽、多了横向滚），所以走 utility 而不是 scoped CSS。
         scoped CSS 匹配不到：`class` 是传给 `Tabs.List` 子组件的，Svelte 静态分析
         看不到它被用（写 scoped 的话 svelte-check 直接报 unused selector，而且**真不生效**）。
      滚动条用 arbitrary variant 隐掉 —— tab 条上出现一条灰杠太吵。

      ⚠️⚠️ `w-full` **不是可选的**：base 类里有 `w-fit`（=宽等于内容），
         不覆盖的话元素自己长到内容宽，`overflow-x-auto` 永远不触发 —— 我上一版就栽在这。
         `min-w-0` 同理：flex 子项默认 `min-width:auto` 不肯小于内容。

      ⚠️ `!h-full` 那个 `!` 也不是装饰：base 里有 `group-data-horizontal/tabs:h-8`（32px），
         带变体的规则在 tailwind 里排在后面，**光写 `h-full` 赢不了它**（实测 list 高 32px，
         条高 42px，tab 块只剩 18px）。加 `!` 强制成 42px。
    -->
    <Tabs.List
      variant="line"
      bind:ref={listEl}
      onwheel={handleWheel}
      onscroll={syncOverflow}
      data-can-left={canLeft}
      data-can-right={canRight}
      class="!h-full max-w-full min-w-0 items-stretch justify-start overflow-x-auto overflow-y-hidden [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
    >
      {#each tabs as tab (tab.id)}
        <!--
          ⭐⭐ `child` 是 bits-ui 的 asChild：Trigger 不再固定渲染成 `<button>`，
          而是把**它算好的全部属性**（`role="tab"` / `aria-selected` / `tabindex` /
          `data-state` / `onclick` / `onkeydown` / `id` / `aria-controls` …）
          交给一个 snippet，由我自己决定用什么元素。

          ⇒ 这一下解决了三件事：
          1. `✕` 真的能放进 tab 里了（外层是 `<div role="tab">`，不是 `<button>`，
             不再有 button 套 button）—— Chrome 的 tab 就是这么写的。
          2. 不再要 wrapper ⇒ 不再需要 `:has([aria-selected])` 反推选中的 wrapper
          3. **选中态和视觉块是同一个元素** ⇒ 不会出现「下划线只盖住文字、
             盖不到 ✕」那种两个宽度打架的事

          ⚠️ 第 3 条是回到 `line` 变体的前提，也是煊最初那条
          「下划线右边少一块」的**真修法**：当时下划线画在 Trigger 上、
          Trigger 不含 ✕ ⇒ 下划线到文字右端就断了。现在 Trigger（div）
          本身就含 ✕ ⇒ `after:inset-x-0` 自然盖满整个 tab。

          ⚠️ `{...props}` 里的 `class` 是 shadcn 那整套，必须**合并**不能丢。

          ⚠️ `props: any` 是这个边界的代价：bits-ui 没导出 mergedProps 的类型，
          而它是“按钮属性 ✕ aria ✕ data-"的混合体，自己拼一个 interface 只会
          谎报一半。`any` 在这里只用于 spread 到 div 上，不参与任何判断。
        -->
        {#snippet trigger({ props }: { props: any })}
          {@const mergedClass = `${props.class ?? ""} tab-name`}
          {@const TabIcon = iconOf(tab)}
          <div
            {...props}
            class={mergedClass}
            data-tab={tab.id}
            data-kind={tab.target.kind}
            aria-label={labelOf(tab)}
            title={labelOf(tab)}
          >
            <!--
              ⭐ 图标优先，字是降级（2026-11-29）。
              ⚠️ **doc tab 永远走 Badge**（`iconOfTab` 对它返回 null）——
                 五个 doc tab 都画同一个图标就等于没有标记，`PDF` / `MD` 才是信息。
            -->
            {#if TabIcon}
              <span class="tab-icon" aria-hidden="true"><TabIcon size={13} /></span>
            {:else if iconUrlOf(tab)}
              <span class="tab-icon" aria-hidden="true">
                <img class="tab-img" src={iconUrlOf(tab)} alt="" referrerpolicy="no-referrer" />
              </span>
            {:else if badgeOf(tab)}
              <Badge variant="secondary" class="tab-badge" data-tab-badge>{badgeOf(tab)}</Badge>
            {/if}
            <span class="label">{labelOf(tab)}</span>

            <!--
              ⚠️ `stopPropagation` 是必需的：这颗 ✕ 现在**在 tab 里面**，
                 click 会冒泡到 Trigger 的 onclick ⇒ 先切过去再关掉，白闪一下。
            -->
            <Button
              variant="ghost"
              size="icon-xs"
              class="act"
              aria-label={t().dock.closeTab}
              title={t().dock.closeTab}
              data-close
              onclick={(e) => {
                e.stopPropagation();
                onClose(tab.id);
              }}
            >
              <X data-icon="inline-start" />
            </Button>
          </div>
        {/snippet}

        <Tabs.Trigger value={tab.id} child={trigger} />
      {/each}
    </Tabs.List>
  </Tabs.Root>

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
    <Plus data-icon="inline-start" />
  </Button>
</div>

<style>
  /*
   * 条本身是**布局**：高度对齐聊天头、横向可滚、把三类东西（返回 / tabs / ＋）排开。
   * 颜色走 shadcn 的语义 token（`border-border`），不再自己点色值。
   */
  .bar {
    flex: 0 0 var(--h-chathead);
    height: var(--h-chathead);
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    padding: 0 var(--sp-2);
    border-bottom: 1px solid var(--border-soft);
    min-width: 0;
  }

  /*
   * ⚠️ `Tabs.List` 自带 `h-8` / `gap-1` / `p-[3px]` —— 布局覆盖在模板的 class 里（见上）。
   */

  /*
   * 一个 tab = **一个元素**（`<div role="tab">`）。
   *
   * 选中背景 / 圆角 / `aria-selected` / ✕ 全在它身上 —— 不再有 wrapper，
   * 所以不有「背景算 tab 块的、下划线算文字的」两个宽度打架。
   *
   * 这层只做**布局**，颜色全部交给 shadcn 的 `variant="line"`（那条下划线）。
   */
  .tab-name {
    position: relative;
    /* ⚠️ 覆盖基元的 `flex-1`：那是给「几个 tab 平分宽度」用的，
       而右栏要的是浏览器那套（内容多宽就多宽，多了横向滚）。 */
    flex: 0 0 auto;
    min-width: 0;
    max-width: 220px;
    height: 100%;
    justify-content: flex-start;
    gap: var(--sp-1);
    padding: 0 var(--sp-1) 0 var(--sp-2);
  }

  /*
   * tab 上的 app 标记。用 `Badge.variant="secondary"` 的形，压小一号 ——
   * 默认 `h-5 text-xs` 在 42px 的条里太占地方，而它只是「不读字也认得出」的线索。
   */
  .tab-name :global(.tab-badge) {
    height: auto;
    border-radius: var(--radius-sm);
    padding: 0 var(--sp-1);
    font-size: var(--fs-label);
    font-weight: var(--fw-strong);
    line-height: 1.4;
  }

  /* 图标版的同一位置标记 —— 尺寸对齐 Badge 的行高，不把 42px 的条撑高 */
  .tab-name :global(.tab-icon) {
    display: inline-flex;
    align-items: center;
    flex: 0 0 auto;
    color: var(--text-3);
    line-height: 1.4;
  }

  /* MCP App 的图片图标：跟 lucide 图标同 13px 槽位，不把 42px 的条撑高 */
  .tab-name :global(.tab-img) {
    display: block;
    width: 13px;
    height: 13px;
    object-fit: contain;
    border-radius: var(--radius-sm);
  }

  .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* ✕ 常态安静，不抢 label 的注意力；但**永远在**（没有悬停才露的动作） */
  .tab-name :global(.act) {
    flex: 0 0 auto;
    opacity: 0.6;
  }

  .tab-name:hover :global(.act),
  .tab-name :global(.act):focus-visible {
    opacity: 1;
  }

  .bar :global(.back) {
    flex: 0 0 auto;
    /* 抽屉形态里它和 tab 是两类东西（一个「离开这一栏」、一个「切 tab」）
       —— 靠一段间距分开，不要拿竖线（它会和圆角打架） */
    margin-right: var(--sp-1);
  }

  .bar :global(.add) {
    flex: 0 0 auto;
    margin-left: var(--sp-1);
  }

  /*
   * 两端渐隐 —— 只在**真有内容**的那个方向。
   *
   * `mask-image` 挂在滚动的 list 上，遮罩是相**容器**固定的（不随内容跑），
   * 正好就是「滚出视野的那一段渐隐」——这正是想要的。
   *
   * ⚠️ 必须先有 `data-can-left` / `data-can-right` 这个判据（见 script），
   *    CSS 自己无法知道“能不能滚”。
   */
  .bar :global([data-slot="tabs-list"][data-can-left="true"]) {
    mask-image: linear-gradient(to right, transparent, black var(--sp-5));
  }

  .bar :global([data-slot="tabs-list"][data-can-right="true"]) {
    mask-image: linear-gradient(to left, transparent, black var(--sp-5));
  }

  /* 两边都有内容 ⇒ 两份渐变拼起来（后写的盖前写的，所以单独一条） */
  .bar :global([data-slot="tabs-list"][data-can-left="true"][data-can-right="true"]) {
    mask-image: linear-gradient(
      to right,
      transparent,
      black var(--sp-5),
      black calc(100% - var(--sp-5)),
      transparent
    );
  }
</style>
