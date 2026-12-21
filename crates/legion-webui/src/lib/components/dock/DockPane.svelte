<script lang="ts">
  /**
   * ⭐⭐ **右栏 dock 容器**（#239 第二步）。
   *
   * ## 它是什么
   *
   * 一个 **tab 容器**（跟浏览器 / VS Code 的 dock 同构）：
   *
   * ```
   * ┌─ tab 条（高 = 聊天头 42px） ──────────────┬─ ＋ ─┐
   * │ [新标签页]  [自媒体工作台]  [股票 📌]     │      │
   * ├───────────────────────────────────────────┴──────┤
   * │                                                    │
   * │   内容区：启动台 / 住户                            │
   * │                                                    │
   * └────────────────────────────────────────────────────┘
   * ```
   *
   * ## ⚠️⚠️ 一票否决：容器**不许**持有 tab 状态
   *
   * 判据（#239 §三）：本目录里 `grep -n "tabs\["` 和 `grep -n "= \[\\.\\.\\.tabs"`
   * 必须 **0 命中**。只许读 props、只许调传进来的回调。
   *
   * 为什么这么硬：`store.svelte.ts` 的 `commitTabs(after, syncAppIds)` 一次干三件事
   * （排序 / active 落位 / **MCP detach 的引用计数**）。容器自己改 `tabs`，
   * 双 tab 场景下关一个会把另一个的 iframe 断掉，而所有测试仍然是绿的 ——
   * 因为测试测的是 store，不是容器。
   *
   * ## ⚠️ 内容分派：三分支 → 两支，**别写成 `active === null`**
   *
   * | `active` | `activeApp` | 画什么 |
   * |---|---|---|
   * | `null`（0 tab） | `null` | 启动台 |
   * | blank tab | `null` | **启动台**（不是空白！） |
   * | 有 app | 那个 app | 住户 |
   *
   * ⭐ 模板里写的是 `{#if activeApp}`，**不是** `{#if active}` —— 这一条
   * 是「点 ＋ 开出来的新标签页画成一片白」那个 bug 的唯一防线。
   *
   * ⚠️ 别为了「让判据有个名字」再抽一层 `contentKindOf(view)`：
   *    抽了就会变成**两处判据**（函数算一个 kind，模板再 `&& activeApp` 一次），
   *    互相兜住 ⇒ 注入「把分派改回 active === null」时测试**不会红**。
   *    这是本文件真撞过一次的事，不是假想。
   *
   * ## ⚠️ 关闭态**不在这里**判断
   *
   * `collapsed` 由 `App.svelte` 的 `{#if !view.collapsed}` 决定是否挂载本组件。
   * 两个理由：
   * ① 收起时连 DOM 都不该有（不是 `display:none`）——
   *    「看不见但存在」的容器仍然会吃到点击和滚动；
   * ② 那样每次展开都会重新 `onMount`，宽度重新量一次 ——
   *    窗口在收起期间被拉窄了，展开时能立刻夹正确。
   *
   * ## 宽屏一栏 / 窄屏抽屉（v18 拍板）
   *
   * | `presentation` | 什么时候 | 怎么画 |
   * |---|---|---|
   * | `"column"` | 窗口 ≥ 1008 | 内联一栏，`--dock-w` 宽，带拖拽条 |
   * | `"drawer"` | 窗口 < 1008 | **`position:absolute` 浮在聊天上**（中档 90%、小档全宽），无拖拽条 |
   *
   * ⚠️⚠️ **两种画法是同一个组件实例，只切 CSS。**
   * 写成 `{#if large}<DockPane/>{:else}<Drawer><DockPane/></Drawer>{/if}`
   * 是两个不同挂载点，切档会销毁重建 ⇒ 里面的 MCP App iframe 重载
   * ⇒ 用户在工作台里做了一半的全没。这是 v17 就踩过、写在 `columns.ts` 里的约束。
   *
   * ⚠️ 档位判定归 `App.svelte`（它才是唯一知道 `window.innerWidth` 的地方），
   * 本组件只接收结论 —— 不自己量窗口，否则又多一处判据。
   *
   * ## 宽度：四个零件别重写
   *
   * | 零件 | 在哪 |
   * |---|---|
   * | 动态上下限 | `rightLimits(areaW, wbOpen)` |
   * | 「怎么拉都被限位」 | `clampRightWidth(areaW, desired)` |
   * | 没量到宽时的兜底 | `dockWidth(areaW, desired)` |
   * | 松手时该存什么 | `persistRightWidth(areaW, desired)` —— 放不下时返回 `null` = **别写** |
   *
   * ⚠️ `areaW` 是**三栏可用总宽**（父容器 `clientWidth`），**不是 `window.innerWidth`**
   * —— 外层壳有 padding，实测差 20px，用 innerWidth 会把聊天区多压 20px。
   */
  import { onMount } from "svelte";
  import type { Tab, TabId, Workbench } from "$lib/workbench/model";
  import type { ToolLauncherGroup } from "$lib/workbench/catalog";
  import type { DockPresentation } from "$lib/layout/columns";
  import {
    DEFAULT_RIGHT_WIDTH,
    GUTTER,
    RIGHT_WIDTH_KEY,
    dockWidth,
    parseRightWidth,
    persistRightWidth,
  } from "$lib/layout/columns";
  import { t } from "$lib/i18n/index.svelte";
  import DockTabBar from "./DockTabBar.svelte";
  import DockResident from "./DockResident.svelte";
  import LaunchPad from "./LaunchPad.svelte";
  import PendingDocsBar from "./PendingDocsBar.svelte";
  import type { PendingDoc } from "$lib/document/pending";
  import type { PendingDocsStore } from "$lib/document/pending.svelte";

  interface Props {
    tabs: Tab[];
    active: Tab | null;
    activeApp: Workbench | null;
    /** 启动台入口（`wb.launcherApps`）—— 启动台要展示「能开什么」（只算入口） */
    apps: Workbench[];
    /**
     * ⭐ **工具启动器**（#1701）—— 没有 entrypoints、但 agent 调得动的 UI 工具（按 server 归组）。
     *
     * 点一张卡 ⇒ 弹 dialog 选 tool ⇒ 发 `chat/send` 让伙伴去调（不产生 tab）。
     * 省略 = 空（单测 / 无 MCP 时）。
     */
    toolLaunchers?: ToolLauncherGroup[];
    /**
     * 当前会话的 agent id —— **住户挂 iframe 要它**。
     *
     * `runtimes` 的实例是 (会话, 工作台) 各一份，所以 `sync()` 必须知道是谁在看。
     * `null` = 还没选中 agent ⇒ 住户只能显示「还没选中会话」，不能编一个 id。
     */
    agentId: string | null;
    onActivate: (tabId: TabId) => void;
    onClose: (tabId: TabId) => void;
    onAddBlank: () => void;
    onPickApp: (appId: string) => void;
    /** 内联一栏还是浮层抽屉（由 `App.svelte` 按窗口档位算） */
    presentation: DockPresentation;
    /** 抽屉形态下「返回聊天」/ 点遮罩 —— 收起抽屉（内联形态不用） */
    onCloseOverlay: () => void;
    /**
     * ⭐ **「待看」队列**（#1116）—— 用户不在那些会话时 agent 展示的文档。
     *
     * ⚠️ 传**整个 store** 而不是算好的数组：`grouped` 是 getter，
     *    在父组件里求值再传下来就是那一刻的快照 —— 响应性丢了。
     */
    pending: PendingDocsStore;
    /** 用户点了某一份待看（切会话 + 打开，职责在 `App.svelte`） */
    onOpenPending: (doc: PendingDoc) => void;
    /** agentId → 名字（待看列表里要显示「这是谁展的」） */
    agentName: (id: string) => string;
    /** agentId → 头像主色（待看那条的色点；`undefined` = 没设过 ⇒ 用默认色） */
    agentColor?: (id: string) => string | undefined;
    /**
     * ⭐ **展开预热**（#1716）—— 每次右栏展开（`onMount`）调一次。
     *
     * 为什么需要它：工作台目录只认 `status === "ready"` 的 server，而启动那次
     * `loadInstalled()` 跑在 server 连到 ready **之前** ⇒ `installed` 是旧快照；
     * server 从 connecting→ready **不发事件** ⇒ 不打开 MCP hub 就再也没人重拉，
     * 启动台一直空。这里补一次重拉兜底（跟 `domain:changed` 那次互补）。
     * 省略 = 空操作（单测 / 无调用方的旧用法）。
     */
    onWarmup?: () => void;
  }

  let {
    tabs,
    active,
    activeApp,
    apps,
    toolLaunchers = [],
    agentId,
    onActivate,
    onClose,
    onAddBlank,
    onPickApp,
    presentation,
    onCloseOverlay,
    pending,
    onOpenPending,
    agentName,
    agentColor,
    onWarmup = () => {},
  }: Props = $props();

  const isDrawer = $derived(presentation === "drawer");

  let rootEl = $state<HTMLDivElement | null>(null);
  /** 父容器宽度（三栏可用总宽）。0 = 还没量到（首帧 / SSR）。 */
  let areaW = $state(0);
  /** 用户想要的宽度（内存里的意图；松手才落盘） */
  let desired = $state(DEFAULT_RIGHT_WIDTH);

  const width = $derived(dockWidth(areaW, desired));

  onMount(() => {
    // ⭐ 展开预热（#1716）：先于下面 `if (!area) return` 的早退，保证每次展开都调。
    //    收起时本组件被 `{#if !view.collapsed}` 销毁 ⇒ 每次展开重新 onMount ⇒ 这里重拉一次。
    //    留在回调 prop 里（不 import mcpStore），遵守本文件「只读 props / 只调回调」的纪律。
    onWarmup();

    // ⚠️ 先读持久化值再挂 observer —— 顺序反了会先按默认值画一帧再跳变
    desired = parseRightWidth(localStorage.getItem(RIGHT_WIDTH_KEY));

    const area = rootEl?.parentElement ?? null;
    if (!area) return;

    const ro = new ResizeObserver(() => {
      areaW = area.clientWidth;
    });
    ro.observe(area);
    areaW = area.clientWidth;
    return () => ro.disconnect();
  });

  /**
   * 拖拽调宽。
   *
   * ⚠️ 用 `pointermove` 挂在 `window` 上，不挂在拖拽条自己身上 ——
   *    鼠标移动比拖拽条快得多，挂在自己身上时指针一出边界就丢事件。
   * ⚠️ 每次 move 都过一遍 `dockWidth()`：`desired` 不存越界值，
   *    否则松手后再拉回来会有一段"死行程"。
   */
  function startDrag(e: PointerEvent) {
    e.preventDefault();
    const startX = e.clientX;
    const startW = width;

    // i18n-exempt: 拖拽过程不产生任何用户可见文案
    const onMove = (ev: PointerEvent) => {
      // 往左拖 = 更宽
      desired = dockWidth(areaW, startW + (startX - ev.clientX));
    };

    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      /*
       * ⚠️ 走 `persistRightWidth()`，不裸写 `String(Math.round(desired))`：
       *    否则「放不下时存个 0 进去」会盖掉用户上次的真实意图
       *    （`parseRightWidth("0")` 会归默认 620，用户拖到 500 的记忆就没了）。
       *    夹完再存 / 放不下不写这两条判据只在那个函数里有一份，见 #851。
       */
      const next = persistRightWidth(areaW, desired);
      if (next !== null) localStorage.setItem(RIGHT_WIDTH_KEY, next);
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  }

</script>

<div
  class="dock"
  class:drawer={isDrawer}
  bind:this={rootEl}
  style="--dock-w: {width}px"
  data-testid="dock-pane"
  data-presentation={presentation}
>
  <!--
    ⚠️ 拖拽条是无文字的，靠 `aria-label` 给读屏一个名字。
       `role="separator"` + `aria-orientation` 是 ARIA 里这类控件的标准写法。

    ⚠️ 抽屉形态**不渲染它**：浮层的宽度由 CSS 给（中档 90% / 小档全宽），
       拖它没有任何意义 —— 拖了也不会变，那比没有更坏。
  -->
  {#if !isDrawer}
    <div
      class="gutter"
      role="separator"
      aria-orientation="vertical"
      aria-label={t().dock.resize}
      data-gutter
      onpointerdown={startDrag}
    >
      <span class="grip"></span>
    </div>
  {/if}

  <section class="panel">
    <DockTabBar
      {tabs}
      activeId={active?.id ?? null}
      {apps}
      {onActivate}
      {onClose}
      {onAddBlank}
      onBackToChat={isDrawer ? onCloseOverlay : undefined}
    />

    <!--
      ⭐ 「有 N 份待看」（#1116）—— 挂在 tab 条**下面**、内容区上面。

      ⚠️ 为什么在 tab 条下面而不是右边：右栏默认只有 620 宽，tab 条本来就挤；
         而且这条是**偶尔出现**的，挤在 tab 里会把常驻的 tab 推来推去。

      ⚠️ 0 份时组件自己整个不渲染（不是 display:none）—— 见那个组件的文件头。
    -->
    <PendingDocsBar {pending} {agentName} {agentColor} onOpen={onOpenPending} />

    <div class="body">
      {#if activeApp}
        <DockResident
          app={activeApp}
          {agentId}
          doc={active?.target.kind === "doc" ? active.target : null}
        />
      {:else}
        <!--
          ⚠️ 0 个 tab 和 1 个 blank tab **都走这里** —— 同一个组件、同一份布局。
             把它俩画成两个样子，人会以为「关光 = 出错了」。
        -->
        <LaunchPad apps={apps} {toolLaunchers} onPick={onPickApp} />
      {/if}
    </div>
  </section>
</div>

<style>
  .dock {
    flex: 0 0 auto;
    /* 面板 + 两侧 gutter 的视觉留白（`rightLimits` 口径里的 `GUTTER × 2`） */
    width: calc(var(--dock-w) + var(--sp-2));
    display: flex;
    align-items: stretch;
    min-height: 0;
    margin-left: var(--sp-1);
  }

  /*
   * 抽屉形态：浮在聊天上，不占布局空间（`position:absolute`）。
   *
   * ⚠️ `inset: 0 0 0 auto` = 贴右边、上下撑满，左边由 `width` 决定。
   * ⚠️ 宽度用**百分比**，不是固定 px：
   *    中档 90%（留一条缝，看得见背后是聊天），小档 100%（靠「返回聊天」退出）。
   *    固宽 420 实测在 644 的区里占 65%、759 里占 55% —— 同一档内占比漂 10 个点。
   */
  .dock.drawer {
    position: absolute;
    inset: 0 0 0 auto;
    z-index: 30;
    width: var(--wb-overlay-w, 90%);
    margin-left: 0;
    padding: var(--sp-1);
  }

  .dock.drawer .panel {
    /* `--shadow-side` 就是「从侧面滑入」那个阴影（见 app.css 注释），不是 --shadow-card */
    box-shadow: var(--shadow-side);
  }

  .gutter {
    flex: 0 0 var(--sp-1);
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: col-resize;
    /* 触摸设备上别把拖拽变成滚动 */
    touch-action: none;
  }

  /* 只有悬停 / 拖拽时露出来的抓手 —— 平时保持安静 */
  .grip {
    width: 2px;
    height: var(--sp-6);
    border-radius: 999px;
    background: transparent;
  }

  .gutter:hover .grip {
    background: var(--border-soft);
  }

  .panel {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    /*
     * ⚠️ 右栏比聊天区**低一层底色** —— 它是「另一个东西」，不是聊天的延长线。
     *    （v19 稿里的判断；跟 v6「融合成一张 card」相反，因为 tab 容器
     *     得有边界才知道自己是容器。）
     */
    background: var(--sunken);
    border: 1px solid var(--border-soft);
    border-radius: var(--radius-md);
  }

  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
</style>
