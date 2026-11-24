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
   * tab 上那个 Badge 里的字 —— 就是启动台卡片上的同一个 `app.badge`。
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
      class="!h-full w-full min-w-0 items-stretch justify-start overflow-x-auto overflow-y-hidden [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
    >
      {#each tabs as tab (tab.id)}
        <div class="tab" role="presentation" data-tab={tab.id} data-kind={tab.target.kind}>
          <Tabs.Trigger
            value={tab.id}
            class="tab-name"
            aria-label={labelOf(tab)}
            title={labelOf(tab)}
          >
            {#if badgeOf(tab)}
              <Badge variant="secondary" class="tab-badge" data-tab-badge>{badgeOf(tab)}</Badge>
            {/if}
            <span class="label">{labelOf(tab)}</span>
          </Tabs.Trigger>

          <!--
            ⚠️ 这颗 ✕ 必须在 Trigger **外面**（button 套 button 非法，见文件头）。
               data-active 也跟着挪到这里了 —— 原来挂在 `.tab` 上，现在
               `Tabs.Trigger` 自己带 `data-active`，外层这份只留给测试和样式。
          -->
          <Button
            variant="ghost"
            size="icon-xs"
            class="act"
            aria-label={t().dock.closeTab}
            title={t().dock.closeTab}
            data-close
            onclick={() => onClose(tab.id)}
          >
            <X data-icon="inline-start" />
          </Button>
        </div>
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
   * 一个泊位 = Trigger（切） + ✕（关），DOM 上两个并列控件 ——
   * 但 **.tab 这一层才是人看到的那个「tab」**（圆角 + 背景 + 间距），
   * ✕ 落在它右边内侧，所以看起来就在 tab 里。
   *
   * ⚠️ 不把背景挂在 Trigger 上：Trigger 是子组件，它的 `class` 会被
   *    variant 里那串 `group-data-[variant=line]/tabs-list:bg-transparent` 按住，
   *    而且 Svelte 的 scoped CSS 匹配不到子组件内部。挂 wrapper 是唯一两条都满足的做法。
   * ⚠️⚠️ `height: 100%` 装的是 list 的内容区（42 − 3×2 = 36px）。
   *    第一版写 `calc(100% - var(--sp-2))` = 18px，而里面那颗 ✕ 是 `icon-xs`
   *    = **24px** —— 按钮比 tab 块还高 6px，当然“不在 tab 里”。实测三个数：
   *    list 32px / tab 块 18px / ✕ 24px。
   */
  .tab {
    position: relative;
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    max-width: 220px;
    height: 100%;
    /* ⚠️ 这两个间距必须走 token（`check:tokens` 管 `margin`/`padding` 的字面量）：
       4px 的间隙既能分开两个 tab，又不至于把它们拆成一排孤岛。 */
    margin-right: var(--sp-1);
    padding-right: var(--sp-1);
    border-radius: var(--radius-sm);
    transition: background-color 120ms ease, box-shadow 120ms ease;
  }

  /* 悬停：出现一点块边界，人就知道「这一整块是一个 tab」 */
  .tab:hover {
    background: color-mix(in srgb, var(--accent) 55%, transparent);
  }

  /*
   * 选中的 tab：实底 + 一圈细边。
   *
   * ⚠️ 为什么必须有那个 `box-shadow` 描边：`--accent` 跟 `--pane` 在**浅色**主题下
   *    只差 11 个灰阶（#eef0f4 vs #f9f9fb），光靠底色几乎看不出来。描边是双保险。
   *
   *   而且描边必须用 `--border-hi`（浅 #b8b8c2 / 深 #3a3a45），**不能用 `--border`**：
   *   实测 `var(--border)` 在浅色下是 `oklch(0.922 0 0)`（浅灰）、深色下是白色 10%，
   *   压根不是 `app.css:60` 里定义的那个 `light-dark(#e2e2e7, #232329)`
   *   —— shadcn 的默认主题把它盖掉了。那两条在各自主题下都太弱，当不了描边。
   *   （这是仓库里既有的覆盖问题，不在本 PR 范围内改，只避开它。）
   *
   * ⚠️⚠️ 选对属性名：第一版写的是 `:has([data-active])`，**一次都没匹配上**。
   *    bits-ui 打的属性是 `data-state="active"`（实测 [data-active] 元素数 = 0）。
   *    而 svelte-check 当时已经报了 `Unused CSS selector`—— 我当成「跨组件的静态分析局限」，
   *    其实它是**对的**。这里用 `aria-selected`（ARIA 标准）而不是 `data-state`（实现细节）。
   *
   * ⚠️ `:global()` 不是绕过检查：Trigger 是子组件，Svelte 无法静态分析它内部渲染什么，
   *    不包 `:global()` 会一直报警（而警多了人就麻木了）。
   */
  .tab:has(:global([aria-selected="true"])) {
    background: var(--accent);
    box-shadow: inset 0 0 0 1px var(--border-hi);
  }

  /*
   * 靠左的那一条竖线：让人看清「tab 和 tab 的边界」在哪里。
   * 放在 `.tab + .tab` 上，最左边那个 tab 不画。
   */
  .tab + .tab::before {
    content: "";
    position: absolute;
    left: -1px;
    top: 50%;
    height: 14px;
    width: 1px;
    transform: translateY(-50%);
    background: var(--border-soft);
  }

  /* 悬停 / 选中时，右边那条分隔线也一起退下 —— 不然边不离边 */
  .tab:hover::before,
  .tab:has(:global([aria-selected="true"]))::before,
  .tab:hover + .tab::before,
  .tab:has(:global([aria-selected="true"])) + .tab::before {
    opacity: 0;
  }

  /*
   * ⚠️ 覆盖基元的 `flex-1`：那是给「几个 tab 平分宽度」用的，
   *   而右栏要的是浏览器那套（内容多宽就多宽，多了横向滚）。
   */
  .tab :global(.tab-name) {
    flex: 0 1 auto;
    min-width: 0;
    height: 100%;
    justify-content: flex-start;
    gap: var(--sp-1);
    padding: 0 var(--sp-1) 0 var(--sp-2);
  }

  /*
   * tab 上的 app 标记。用 `Badge.variant="secondary"` 的形，压小一号 ——
   * 默认 `h-5 text-xs` 在 42px 的条里太占地方，而它只是「不读字也认得出」的线索。
   */
  .tab :global(.tab-badge) {
    height: auto;
    border-radius: var(--radius-sm);
    padding: 0 var(--sp-1);
    font-size: var(--fs-label);
    font-weight: var(--fw-strong);
    line-height: 1.4;
  }

  .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* ✕ 常态安静，不抢 label 的注意力；但**永远在**（没有悬停才露的动作） */
  .tab :global(.act) {
    flex: 0 0 auto;
    opacity: 0.6;
  }

  .tab:hover :global(.act),
  .tab :global(.act):focus-visible {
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
