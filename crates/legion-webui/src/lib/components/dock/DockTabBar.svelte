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
  -->
  <Tabs.Root value={value} onValueChange={handleChange} class="min-w-0 flex-1">
    <!--
      ⚠️ 这层是**布局**（撑满 42px、内容宽、多了横向滚），所以走 utility 而不是 scoped CSS。
         scoped CSS 匹配不到：`class` 是传给 `Tabs.List` 子组件的，Svelte 静态分析
         看不到它被用（写 scoped 的话 svelte-check 直接报 unused selector，而且**真不生效**）。
      滚动条用 arbitrary variant 隐掉 —— tab 条上出现一条灰杠太吵。
    -->
    <Tabs.List
      variant="line"
      class="h-full items-stretch justify-start overflow-x-auto overflow-y-hidden [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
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
  /* 一个泊位 = Trigger（切） + ✕（关），两个并排的独立控件 */
  .tab {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    max-width: 220px;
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
</style>
