<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import type { AgentStreamEvent } from "$lib/ipc";
  import { createShellStore } from "$lib/shell/shell.svelte";
  import { createChatStore } from "$lib/chat/chatStore.svelte";
  import { turnsToChatMessages } from "$lib/chat/history";
  import { perf, afterFirstPaint } from "$lib/perf";
  import { createWorkbenchStore } from "$lib/workbench/store.svelte";
  import { initManagers } from "$lib/managers/managers.svelte";
  import { getWorkbenchRuntimes } from "$lib/workbench/runtimes.svelte";
  import { registerDemoServers } from "$lib/workbench/demo-servers";
  import { getBus, eventLog, eventStats, clearEventLog } from "$lib/events/bus.svelte";
  import { wireEvents } from "$lib/events/wire";
  import { wireDomainChanges } from "$lib/platform/change-wire";
  import { todoStore } from "$lib/todo/store.svelte";
  import { setupTelemetry } from "$lib/telemetry";
  import { initHotkeys, getHotkeyStore } from "$lib/hotkeys/index.svelte";
  import { probe, probeSwitch } from "$lib/dev/focus-probe";
  import { getSubmitModeStore } from "$lib/editor/submit-mode.svelte";
  import { installHotkeyDispatcher } from "$lib/hotkeys/dispatcher";
  import { scenes } from "$lib/chat/fixtures";

  import AppShell from "$lib/components/AppShell.svelte";
  import Sidebar from "$lib/components/Sidebar.svelte";
  import { getLayoutStore } from "$lib/layout/layout.svelte";
  import {
    rightLimits,
    clampRightWidth,
    nextTierOfWindow,
    tierOfWindow,
    GUTTER,
    MIN_LEFT,
    type Tier,
  } from "$lib/layout/columns";
  import ChatPane from "$lib/components/ChatPane.svelte";
  import WorkbenchPane from "$lib/components/WorkbenchPane.svelte";
  import StateWall from "$lib/components/StateWall.svelte";
  import ManagersPanel from "$lib/components/ManagersPanel.svelte";
  import SettingsPanel from "$lib/components/SettingsPanel.svelte";
  import { documentStore } from "$lib/document/store.svelte";
  import { getAccountStore } from "$lib/account/store.svelte";
  import { DEV_MODE } from "$lib/shell/shell.svelte";
  import { moduleFor } from "$lib/platform/registry";

  const shell = createShellStore();
  const chat = createChatStore();
  const wb = createWorkbenchStore();

  /**
   * ⭐ **平台级 managers —— 全 App 唯一一份**（#354）。
   *
   * ## 为什么住在这儿
   *
   * 以前 `createManagers(...)` 只在 `ManagersPanel`（仅开发面板）里调，
   * ⇒ manager 是局部实例 ⇒ 别的模块拿不到 ⇒ **每个模块自己找 agent 信息**
   * （todo 从 items 反推、Sidebar 从 store 读、伙伴 tab 又读一遍）
   * ⇒ 这就是「真相源散落」的实质。
   *
   * 挂在 App 根 = **一处装配**，`todo` / 侧栏 / 伙伴 tab 都向它要。
   *
   * ⚠️ 依赖 `wb`（它持有唯一一份真实 profiles + 各 agent 的 tabs），
   *    所以必须在 `wb` 之后创建。
   */
  const managers = initManagers(wb);

  // ══════════════════════════════════════════════════════════════
  //  对话加载的批大小 —— **所有「一次拉几轮」都在这里定，别处只许引用**
  // ══════════════════════════════════════════════════════════════
  //
  // ⚠️ **不要在其他地方写死这几个数**（包括注释里描述的「现在是多少」）——
  //    数值只在这两行变，注释一律引用常量名。
  //    理由：写死在注释里的数字**不会跟着改**，一改常量就变成假文档；
  //    而假文档比没文档更坏（读的人会信它）。

  /**
   * 首屏/重置时拉几轮。
   *
   * 砍掉虚拟列表之后首屏是**真 DOM**，没必要一次铺太多 ——
   * 用户先看最近的，往上翻是主动行为，那时候再加载（`OLDER_TURNS`）。
   */
  const INITIAL_TURNS = 10;

  /**
   * 往上翻时每次补几轮。
   *
   * 现在跟 `INITIAL_TURNS` 数值相同，但**语义不同，别合并成一个常量**：
   * - `INITIAL_TURNS`：首屏要「一眼看到够」，是**第一印象**
   * - `OLDER_TURNS`：往上翻是**主动意愿**，小批量更跟手
   *
   * 将来觉得首屏该多一点、或者增量该更小，直接改各自的数就行。
   */
  const OLDER_TURNS = 10;

  /**
   * ⭐ **事件总线**（D13）—— 本组件不再"直接调用各域"，只发事件。
   *
   * 判据：**自上而下用调用，自下而上用信号**。
   * 这里发的都是"发生了什么"，**谁来处理不在这层决定**（接线板 `events/wire.ts` 决定）。
   */
  const bus = getBus();

  /* ══════════════════════════════════════════════════════════
     ⭐ 三栏宽度（issue 297）—— 右栏主导，聊天区吃剩余
  
     ⚠️ **只有右栏是被拖的那个**，聊天区是补集（flex: 1 自动算）。
        左栏固定 236，**没有 split bar**。
     ══════════════════════════════════════════════════════════ */
  const layout = getLayoutStore();
  
  /**
   * ⭐ 三栏可用总宽 —— 由 `.stage` 的 **ResizeObserver** 量出来。
   *
   * ⚠️ **不能用 `window.innerWidth`**：外层壳有 padding，实测两者差 20px
   *    （1192 视口 → stage 只有 936，差 20 是 AppShell 的边距）。
   *    用 innerWidth 算会让聊天区被多压 20px，正好卡在 375 下面 ——
   *    "最小值没保住"而且很难看出为什么。
   */
  let stageW = $state(0);
  let stageEl = $state<HTMLElement | null>(null);

  /**
   * ⭐ **窗口宽** —— 只给「档位判定」用，不要拿去算栏宽。
   *
   * ⚠️ 跟 `stageW` 是两个不同的量，**不能混用**：
   * - `stageW`（= `.stage` 的实测宽）→ 算右栏/聊天宽，因为那是真的可用宽度
   * - `winW`（= `window.innerWidth`）→ 判档位，因为它**不随档位变化**
   *
   * 混用会造成反馈环：`stageW` 里含左栏宽，而左栏宽由档位决定 ⇒
   * 判档 → 左栏变 → stageW 变 → 判档…（实测在 600px 窗口反复横跳）。
   * 详见 `columns.ts` 里 `tierOfWindow` 上面那段。
   */
  let winW = $state(0);

  $effect(() => {
    const update = () => {
      winW = window.innerWidth;
    };
    update();
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  });
  
  /** 拖拽中（null = 没在拖） */
  let dragging = $state(false);
  let dragStartX = 0;
  let dragStartW = 0;
  
  /**
   * 响应式档位（v17 / #321）。
   *
   * ⚠️ **必须带记忆**（`nextTier(prev, w)` 不是 `tierOf(w)`）：
   *    窗口停在门槛上时，鼠标一丝抖动就会让工作台在「栏 ↔ 浮层」之间
   *    反复跳 —— 浮层会闪。死区 ±8px 见 `columns.ts`。
   *
   * ⚠️ 初值 `null` = 「还不知道」（`stageW` 第一帧是 0）。
   *    渲染时用 `tierOf(stageW)` 兜底，等 `ResizeObserver` 报数后就锁定。
   */
  let tier = $state<Tier | null>(null);

  $effect(() => {
    const w = winW;
    if (w <= 0) return;                       // 还没量到，别下结论
    const prev = untrack(() => tier);
    const next = nextTierOfWindow(prev, w);
    if (next !== prev) tier = next;
  });

  /** 渲染用档位：还没量到时按「大档」画（第一帧不会闪成小档） */
  const activeTier = $derived<Tier>(tier ?? (winW > 0 ? tierOfWindow(winW) : "large"));

  /**
   * 中/小档 ⇒ 工作台不占栏位，改成**抽屉**（盖在聊天上的浮层）。
   *
   * ⚠️⚠️ **但必须默认收起**（煊 2026-11-10 验收时纠正）：
   *
   * > 「中档的有时候应该主动隐藏右侧栏，然后靠用户主动点击来点开抽屉。
   * >  现在的行为是中档的时候直接右侧栏抽屉展开挡住了聊天。」
   *
   * 第一版两个错：
   * 1. **中档也用浮层**（其实这条是对的，中档确实放不下栏）
   * 2. ⭐ **但默认是展开的** —— `wbOpen` 初值 `true`，所以窗口一进中档，
   *    抽屉立刻盖住聊天，用户还没点任何东西就丢了半屏
   *
   * ⇒ 判据：**抽屉是「用户要的」，不是「默认给的」。**
   *    降档到中/小档时**主动收起一次**，把「打开」这个动作留给用户点。
   *
   * ⚠️ 这里**不是**「换一个容器去渲染」—— 是同一个 `WorkbenchPane` 实例
   *    换 CSS 定位。理由见组件里 `.wb-as-overlay` 的注释（MCP iframe 不能重建）。
   */
  const wbOverlay = $derived(activeTier !== "large");

  /**
   * **降档时自动收起工作台**（只在大→中/小那一瞬间做一次）。
   *
   * 为什么要有「只做一次」这个限制：
   * - 用户在中档**主动点开**抽屉后，再拖窄到小档，**不该把它收起来**
   *   —— 那是用户刚要的东西
   * - 只有「从大档掉下来」这个动作才意味着「空间没了，先收起来」
   *
   * ⚠️ 用 `untrack` 读上一档，否则 effect 会把 `prevTier` 也当依赖，
   *    在它变化时重新触发，形成自己触发自己的环。
   */
  let prevTier = $state<Tier | null>(null);

  // ⚠️ 这个 effect 用到了 `view`，而 `view` 在本文件靠后声明（`const view = $derived(wb.view)`）——
  //    放这里会报 "used before its declaration"。见 `const view` 后面那段同名 effect。

  /**
   * **只有大档才展开左栏**；中/小档一律收成图标栏。
   *
   * ⚠️ v18 改的（煊 2026-11-10 在 4K 屏上用 v18 预演台定）：
   * 原来是 `activeTier === "small"`，即 medium（641~1015）左栏还全展开 236。
   * 后果：窗口 900 时聊天只剩 644，而 Windows 那套能给到 **824** ——
   * 那 180px 全被左栏吃掉了，这正是「小档非常小」的真因之一。
   *
   * 对齐 Windows 11 NavigationView：`ExpandedModeThresholdWidth = 1008` 以下就是图标栏。
   * 判据想改回去的话，改 `LEFT_RAIL_BELOW` 一个常量即可（columns.ts）。
   */
  const sidebarRail = $derived(activeTier !== "large");

  // ⚠️ `lim` / `rightW` 依赖 `view`，而 `view` 在本文件更靠后的位置声明
  //    （它由 `wb.view` 派生）—— 放这里会报 "used before its declaration"。
  //    已挪到 `const view = ...` 后面，见下。
  
  function onDragStart(e: MouseEvent) {
    e.preventDefault();
    dragging = true;
    dragStartX = e.clientX;
    dragStartW = rightW || layout.rightW;
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";
}
  
  function onDragMove(e: MouseEvent) {
    if (!dragging) return;
    // 往左拖 = 右栏变宽
    layout.setRightWidth(stageW, dragStartW - (e.clientX - dragStartX));
}
  
  function onDragEnd() {
    if (!dragging) return;
    dragging = false;
    document.body.style.cursor = "";
    document.body.style.userSelect = "";
}

  /** ⭐ 量 `.stage` 真实宽度（三栏可用总宽）—— 不用 innerWidth，理由见上 */
  $effect(() => {
    if (!stageEl) return;
    const ro = new ResizeObserver((entries) => {
      stageW = entries[0]?.contentRect.width ?? 0;
    });
    ro.observe(stageEl);
    return () => ro.disconnect();
});

  /** toast 文案（纯视图状态） */
  let toast = $state("");
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  function say(msg: string) {
    toast = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = ""), 2400);
  }

  /**
   * ⭐ 文档域的状态（"已在 Edge 里打开" / 打开失败 / 写入失败）**抬到 app 级**
   * 显示成 toast。
   *
   * 为什么：这块反馈原来住在 `DocViewer` 的顶部栏里，但主界面**不再挂 viewer** 了
   * （2026-10-18）⇒ 不抬上来，点「打开文档」就**什么反应都没有** ——
   * 用户会以为按钮坏了（静默失败）。
   */
  $effect(() => {
    const s = documentStore.status;
    if (s) say(s.text);
  });

  // ---- 开发面板（状态墙 + 事件流回放 + 事件日志）----
  let sceneKey = $state<keyof typeof scenes>("plain");
  let pushed = $state<AgentStreamEvent[]>([]);
  let playing = $state(false);
  let timer: ReturnType<typeof setInterval> | null = null;
  const frames = $derived(scenes[sceneKey].frames);
  const atEnd = $derived(pushed.length >= frames.length);

  let unwire: (() => void) | null = null;
  let unwireTelemetry: (() => void) | null = null;
  /** 快捷键全局派发的解绑函数（见 `lib/hotkeys/dispatcher.ts`） */
  let unwireHotkeys: (() => void) | null = null;
  /**
   * 「平台模块数据变了 → 界面刷新」的订阅句柄。
   *
   * ⚠️ 它是**跨进程**的（Rust emit → 前端 listen），跟上面 `wireEvents`
   * 那条**进程内**总线不是一回事（详见 `lib/platform/change-wire.ts`）。
   */
  let unwireChanges: (() => void) | null = null;

  /**
   * ⚠️ 「加载更老」的游标 / `hasOlder` **已经挪进 `chatStore`**（2026-11-04）。
   *
   * 为什么：它们是**每个 agent 各一份**的。留在这里当全局单值，
   * 切会话时会被新 agent 覆盖 —— 而「切回不重新拉库」（#156）之后，
   * 那个被覆盖的游标会让 t1 的「加载更老」去翻 **t2 的历史**。
   * ⇒ 状态跟着它所属的 agent 走（`chat.oldestCursor` / `chat.hasOlder`）。
   */

  /**
   * **加载更老**（虚拟列表滚到顶时调用）。
   *
   * 返回插入了几条 + 锚点信息 —— 位置补偿由 `ChatView` 做（它才有 offsets）。
   *
   * ⚠️ 为什么锚点在这里取：只有这一层知道「插进去的是什么」。
   *    `ChatView` 只知道 `messages` 变长了。
   */
  async function loadOlder(): Promise<{ inserted: number } | null> {
    const agentId = chat.agentId;
    // ⚠️ 游标从 store 读（每个 agent 各一份，见文件头的说明）
    const cursor = chat.oldestCursor;
    if (!agentId || cursor === undefined || !chat.hasOlder) return null;

    // ⚠️ 位置补偿**不在这里做了**（2026-11-08 砍虚拟列表时删的）。
    //
    // 原来这里要记「视口里第一条的 id + 偏移」，因为虚拟列表换窗口后
    // 位置会乱；而那个锚点信息传上去之后**也没人用**（ChatView 自己又算了一遍）。
    //
    // 现在全量渲染 ⇒ 新内容插进 DOM 后，ChatView 用
    // `scrollTop += (新 scrollHeight - 旧 scrollHeight)` 精确补偿 ——
    // 它就在滚动容器旁边，比这里隔着组件边界抓 DOM 更靠谱。
    //
    // ⭐ 判据：**谁维护 DOM，谁负责补偿位置。** 跨组件抓 DOM 是备选，不是首选。

    // 批大小见文件顶部的 `OLDER_TURNS`
    const turns = await ipc.call("agentGetRecentTurns", {
      agentId,
      limit: OLDER_TURNS,
      beforeSeq: cursor,
    });
    if (turns.length === 0) {
      // 到头了 —— 让 store 记住（否则切回来按钮又出现）
      chat.prepend(agentId, [], { hasOlder: false });
      return null;
    }

    const older = turnsToChatMessages([...turns].reverse());
    chat.prepend(agentId, older, {
      oldestCursor: turns[turns.length - 1].cursor,
      // ⚠️ 判据是「这次拿满了没」，不是「非空」—— 拿满说明后面可能还有
      hasOlder: turns.length >= OLDER_TURNS,
    });

    return { inserted: older.length };
  }

  async function loadMessages(agentId: string) {
    // ⚠️ 按 agentId 取（不是 sessionId）—— 一个 agent 就是一段对话
    //
    // ⭐ 同时告诉 chat store「这段对话属于谁」：
    //    `agentSendMessage` 必须带 agentId（后端要按 agent 找 runtime），
    //    而那个 id 的唯一来源是这里（切换会话时定的）。
    chat.setAgent(agentId);

    // ⭐⭐ **切 agent = 重置**（煊 2026-11-08 定，修正 2026-11-04 #156 的做法）
    //
    // ## 语义
    //
    // > 每次切 agent 聊天都只显示 10 轮，相当于做了一次重置 ——
    // > 不会把之前 load 的 120 条也赖在 DOM 里不走。
    //
    // ## 但有个必须保护的例外：#156 的「半截」
    //
    // 切走期间 `agent:stream` 还在往那份 state 里喂（全局订阅，不分当前会话）。
    // 而库里**没有半截** —— 落盘要等一轮结束才完整。
    // ⇒ 有半截时重新拉库 = **把正在吐的那段抹掉**（那正是 #156 的原始症状）。
    //
    // ## 所以分两种情况
    //
    // | 切回来时 | 做什么 |
    // |---|---|
    // | **有半截在流**（`hasLiveStream`） | 保住内存那份，**不拉库**（#156 的理由成立） |
    // | **没有半截** | **重置**：重新拉最近 10 轮，整体替换（用户要的） |
    //
    // ⭐⭐ **重置是内存回收，不是每次切换都必须发生的语义**（煊 2026-11-08）——
    //    ⇒ 「有半截时历史会留着」不是缺陷，是**故意不做**：
    //      内存回收看「什么时候合适」，漏掉一次不积累债务（下次切换照样收）；
    //      而保住半截恰好是**成本更低**的那一侧（重拉库要付 IPC + 重建 DOM，
    //      历史多留一会儿几乎零成本）。
    //    ⚠️ 真相见 `hasLiveStream` 的注释 —— 别把它当 bug 修掉。
    //
    // ⚠️ 重置用 `loadFresh`（整体替换）而不是 `load`（合并 + 去重）：
    //    合并那套是为「切回来不重新拉库」写的，现在要丢掉历史，合并恰好是反的。
    if (chat.isHydrated(agentId) && chat.hasLiveStream(agentId)) {
      // i18n-exempt: 打点标签，只进 console 不上屏
      perf.mark("跳过拉库（有半截在流，保住内存态）", { agentId });
      return;
    }
    const isReset = chat.isHydrated(agentId);

    // ⭐ 性能打点（2026-10-31）：回答「打开对话卡在哪一层」。
    //    ⚠️ 必须测到**首帧画完** —— 只测到 `chat.load()` 会得出「一点都不慢」
    //    的错误结论（那时 DOM 还没建）。判据见 `perf.ts` 的注释。
    // i18n-exempt: 打点标签，只进 console 不上屏
    perf.begin("打开对话", { agentId });

    // ⭐ **一次拿回最近 N 轮正文**（2026-10-28 改，issue #117）。
    //
    // 原来这里是 **N+1**：
    //
    // ```text
    // agentGetMessages(agentId)                → 最近 50 轮**摘要**   （1 次）
    // Promise.all(50 × agentGetTurn)           → 逐轮拉**正文**     （50 次）
    // ```
    //
    // ⇒ 换成 `agentGetRecentTurns` 之后是 **1 次**。
    //
    // ⚠️ 体积（真库实测）：15 轮 ≈ 302 KB，单轮最大 49.7 KB。
    //    **别开太大** —— 500 轮 ≈ 10 MB，首屏会卡。
    //
    // 批大小见文件顶部的 `INITIAL_TURNS`
    const turns = await ipc.call("agentGetRecentTurns", {
      agentId,
      limit: INITIAL_TURNS,
    });
    // i18n-exempt: 打点标签，只进 console 不上屏
    perf.mark(`① IPC 取 ${INITIAL_TURNS} 轮`, { turns: turns.length });

    // ⚠️ 库里是 `seq` 倒序（新的在前），渲染要「老的在上」。
    //    这一步**必须在前端做** —— 两个接口顺序不一致才是坑，
    //    所以后端统一给倒序，谁是「从上往下」由渲染侧决定。
    const ordered = [...turns].reverse();
    // i18n-exempt: 打点标签，只进 console 不上屏
    perf.mark("② reverse");

    const msgs = turnsToChatMessages(ordered);
    // i18n-exempt: 打点标签，只进 console 不上屏
    perf.mark("③ 组装", { messages: msgs.length });

    // ⚠️ **业务先做完，再做打点的等待** —— `chat.load` 一次把消息和分页元数据都写进去。
    //    （原来 `hasOlder` 是等打完点才写；现在它跟消息同一次写，不会更早/更晚。）
    // ⚠️ 目标 agent **显式传**（不是「当前」）—— 这期间用户可能已经切走了，
    //    那这份历史仍然属于 `agentId`，不能写进他后来打开的那个会话。
    const meta = {
      // 记住最早那一轮的游标 —— 「加载更老」要从它往前翻
      oldestCursor: turns.length > 0 ? turns[turns.length - 1].cursor : undefined,
      // ⚠️ 判据是「这次拿满了没」，必须用**同一个常量** ——
      //    写死 30 的话改了首屏大小就会误判「没有更老」（或者反之）。
      hasOlder: turns.length >= INITIAL_TURNS,
    };

    // ⭐⭐ **重置 vs 首次装载，用两个不同的动作**
    //
    // | 场景 | 用哪个 | 为什么 |
    // |---|---|---|
    // | 第一次打开（没对齐过） | `load()` 合并 | 内存里可能有「刚发出去、还没落盘」的那条 |
    // | **切回来（已对齐、没有半截）** | `loadFresh()` **整体替换** | 就是要丢掉往上翻出来的那批历史 |
    //
    // ⚠️ 切回来时用 `load()` 是错的：它的「合并 + 按 id 去重」是**为保留历史设计的**，
    //    而这里恰恰要丢历史 —— 被合并进来的正是要丢掉的那批。
    //
    // ⚠️ 但**有半截在流时根本走不到这里**（上面已经 `return` 了）——
    //    所以这里可以放心整体替换。
    if (isReset) {
      chat.loadFresh(agentId, msgs, meta);
    } else {
      chat.load(agentId, msgs, meta);
    }
    // i18n-exempt: 打点标签，只进 console 不上屏
    perf.mark(isReset ? "④ 写状态（chat.loadFresh · 重置）" : "④ 写状态（chat.load）", {
      reset: isReset,
    });

    // ⚠️⚠️ 这两段是**卡顿真正发生的地方** —— 别在 ④ 就收工。
    //
    // ⚠️ 整个包在 `if (perf.enabled)` 里：关掉打点时**不能多等两帧**。
    //    那 16-32ms 在正常路径上是白付的成本（打点不该改变被测量对象的性能）。
    if (perf.enabled) {
      await tick(); // Svelte 把 DOM 建出来（JS 时间）
      // i18n-exempt: 打点标签，只进 console 不上屏
      perf.mark("⑤ DOM 建完（tick）");

      await afterFirstPaint(); // 浏览器布局 + 绘制（排版时间）
      const view = document.querySelector("[data-testid='chat-view']");
      // ⚠️ **必须是 `:scope > .row`**（只数 ChatView 自己的行）。
      //
      //   `.row` 是**嵌套**的 —— 每个 ChatView 行里还包着一个 ChatMessage，
      //   而 ChatMessage 的根也带 `.row`。直接用 `.row` 会数到两倍
      //   （2026-11-01 实测：16 条消息数出 32 行），
      //   以后看这个数字的人会误判窗口大小。
      const rowEls = view ? [...view.querySelectorAll(":scope > .row")] : [];
      // i18n-exempt: 打点标签，只进 console 不上屏
      perf.mark("⑥ 首帧画完", {
        // 实际建了多少条消息 —— 对照虚拟列表的窗口大小（≈ 一屏 + 2×BUFFER_ROWS）
        rows: rowEls.length,
        nodes: view?.querySelectorAll("*").length ?? 0,
        // ⭐ 最重的那一条占多少节点 —— 用来分辨热点在**条数**还是**单条复杂度**。
        //   实测（2026-11-01）：16 条 1038 节点，但最重的一条就 572 个（55%），
        //   即「62% 的节点集中在 2 条消息里」⇒ 热点是单条内部，不是条数。
        //   这个比例高，说明调窗口大小治不了，得治折叠内容的渲染。
        maxRowNodes: rowEls.reduce(
          (m, r) => Math.max(m, r.querySelectorAll("*").length),
          0,
        ),
      });

      perf.done();
    }
  }

  // ⚠️ **不能把 onMount 的回调写成 async**（2026-10-18 修）：
  //    async 函数永远返回 Promise，而 Svelte 的 onMount 靠「返回值是不是函数」
  //    判断有没有清理函数 ⇒ 异步回调里 return 的清理函数会被 Promise 包住、
  //    **永远不被调用**（等于没清理），TS 也报 "No overload matches this call"。
  //    正确写法：回调**同步** + 里面用 async IIFE 干异步活。
  onMount(() => {
    void (async () => {
      // ══════════════════════════════════════════════════════════════
      // ① 旁路初始化 —— **不依赖 agent，必须在任何 `return` 之前**
      // ══════════════════════════════════════════════════════════════
      //
      // ⚠️⚠️ 为什么单独一块（issue #69）
      //
      // 这一块原先混在下面「业务初始化」里，于是被 `if (!first) return` 一起拦掉了。
      // 后果：**新用户第一次启动（还没有 agent）时，埋点完全不通** ——
      // `app_started` / 首次启动事件全丢，而那恰恰是拉新和首次留存最值钱的数据。
      //
      // 旧版本更糟：即使**有** agent，也要等 `loadAgents` + `wireDomainChanges`
      // 全部 await 完才挂上总线 —— 启动头几百毫秒的事件同样丢。
      //
      // 判据：**旁路的东西不该被主路径的早退拦住。**
      // 埋点（`attach.ts` 明写「只看不改状态」）和 dev 调试句柄都属于旁路。

      // ⭐ 埋点：只依赖 `bus`（上面第 40 行就建好了），**不依赖 agent**。
      //   ⚠️ 用 `.then` 而不是 await：让它和下面的业务初始化**并行**跑，
      //      既不阻塞启动，也不受后面 `return` 影响。
      //   （`setupTelemetry` 内部对 IPC 失败做了降级，不会 reject。）
      void setupTelemetry(bus).then((telemetry) => {
        unwireTelemetry = telemetry.detach;
        if (import.meta.env.DEV) {
          (window as unknown as { __TELEMETRY__?: unknown }).__TELEMETRY__ = telemetry;
        }

        // ⭐ 生命周期：**启动就报，不管有没有 agent**（issue #69）
        //
        // 这两条是 `docs/telemetry.md` §5.2-A/B 定义的：
        //   `app_started` —— DAU 的分母
        //   `first_run`   —— 新手漏斗的**起点**（靠本地标记判首次）
        //
        // ⚠️ 之前**一条都没实现**（全仓 grep 只有注释），所以即使修好初始化，
        //    启动事件照样发不出去 —— 而「新用户第一次启动」恰恰是漏斗最值钱的
        //    那一步（`default_agent_created` / `first_message_sent` 都排在它后面）。
        //
        // ⚠️ 位置就在 `setupTelemetry` 成功之后：**绑定上就立刻报**，
        //    不等业务初始化（那些要 agent，而启动事件不需要）。
        telemetry.reporter.report("app_started");
        // `once` = 本地有标记就静默跳过（`report.ts` 的 storage 机制），
        // 所以多次启动只会有第一条 `first_run`。
        telemetry.reporter.report("first_run", {}, { once: "first_run" });
      });

      // ⭐ 快捷键（#304）—— 属于**旁路**：不依赖 agent，没有 agent 时也该能按
      //   （「打开设置」在空状态下同样有用）。
      //   ⚠️ 用 `.then` 不 await：读配置要走 IPC，不该阻塞启动。
      //   `initHotkeys` 内部对失败降级（读不到就用默认键位）。
      /*
       * ⭐ 回车发送档位（#308 收编）—— 也属于**旁路**：输入框行为不依赖 agent。
       *
       * ⚠️ `load()` 里含**迁移**：把老 localStorage 值写进 `~/.legion/preferences.json`。
       *   #305 已上线，用户可能改过 —— 不能让他们重新设一遍。
       */
      void getSubmitModeStore().load();

      void initHotkeys().then(() => {
        unwireHotkeys = installHotkeyDispatcher();
        /*
         * ⭐ 执行体注册 —— ⚠️ **跟 ChatPane 的 onStop 走同一条路**
         *   （`bus.emit({type:"chat/stop"})`），不另写一套。
         *   判据：快捷键是「另一个入口」，不是「另一份实现」。
         */
        getHotkeyStore().registerHandler("chat.abort", () => {
          bus.emit({ type: "chat/stop" });
        });
        /*
         * 打开设置 —— ⚠️ 走 `shell.selectNav`，**不另写一个开关状态**。
         * 判据：设置的开合已经在 `shell.activeNav` 里了（见 `<SettingsPanel open={...}>`），
         * 再建一个布尔 = 两份事实，必然漂移（「快捷键打开了但左栏没高亮」）。
         */
        getHotkeyStore().registerHandler("settings.open", () => {
          shell.selectNav("settings");
        });
      });

      // dev 调试句柄（CDP 断言用）—— 同一类问题：没有 agent 时也该能调试。
      if (import.meta.env.DEV) {
        (window as unknown as { __BUS__?: unknown }).__BUS__ = bus;
        (window as unknown as { __WB__?: unknown }).__WB__ = wb;
        // ⭐ todo store：CDP 里要断言「refresh 会不会打断 UI」——
        //    ⚠️ **必须用这同一个实例**。`import('/src/lib/todo/store.svelte.ts')`
        //    拿到的是**另一个模块实例**（Vite HMR 版本不同），
        //    用它做验证会得出假阳性（改的是另一份数据，组件根本没动）。
        (window as unknown as { __TODO__?: unknown }).__TODO__ = todoStore;
        // ⭐ chat store：CDP 里要断言「切走再切回，半截还在吗」（issue #156）。
        //    ⚠️ 同 `__TODO__` 的理由 —— 必须用这同一个实例。
        (window as unknown as { __CHAT__?: unknown }).__CHAT__ = chat;
      }

      // ══════════════════════════════════════════════════════════════
      // ② 业务初始化 —— 需要 agent
      // ══════════════════════════════════════════════════════════════

      // ⭐⭐ **第一件事：真扫 profiles 目录**（2026-10-24 改）
      //
      // ⚠️ 这跟「关键状态别挂在非关键路径后面」是同一条判据的**两次应用**：
      //     上一次（同一天早些）是为了不让 `registerDemoServers` 挡住 agentId；
      //     这次是**agentId 的来源本身变成了异步** —— 列表要靠扫目录才知道。
      //
      // 所以正确的顺序是：**先拿到 agent，再设 agentId**。
      // `loadAgents` 内部自己吞错误（记在 `wb.agentsError`），不会抛。
      await wb.loadAgents();
      // ⚠️ 扫出来是空的（profiles 目录没东西）⇒ 没有 agent 可设，如实留空。
      //    界面会显示空态（Sidebar），主体区给「没有伙伴」提示。
      const first = wb.view.agent;
      if (first) chat.setAgent(first.id);

      // ⚠️ 没有 agent 时，下面这些**没意义**（聊天没有对话对象、demo server 无所谓）。
      //    直接 return —— 不是"跳过就算"，是"这个状态下不该做"。
      if (!first) {
        console.warn(
          "[legion] 没有扫到任何 agent（profiles 目录是空的？）—— 跳过聊天初始化",
        );
        return;
      }

      // ⭐⭐ **注册 MCP server —— 必须在预创建 agent 之前**（2026-11-02）
      //
      // ## 为什么顺序这么死
      //
      // `AgentSpec.workbenches` 是**建 agent 那一刻**装配的，而 `create` 幂等
      // （建过就复用）。agent 先建好 ⇒ toolset 里**永远没有**工作台工具，
      // 而且**不报错** —— agent 只是「看不见那些工具」，最难查的一类。
      //
      // ## 为什么能挪到这么前
      //
      // 这段现在是**纯内存操作**：`register` 只往 HashMap 塞配置，不连网；
      // 内置 server（秒表）走进程内，毫秒级。外部 server（HTTP / npx）
      // **不在这里 start**（见 `demo-servers.ts`）—— 它们慢，且没有这个时序要求。
      //
      // ## 为什么又不能更前
      //
      // 必须在 `chat.setAgent()` **之后** —— 那是关键状态，不能被任何附加初始化挡住
      // （同一天早些踩过：`registerDemoServers` 挡了 agentId，首屏没有对话对象）。
      //
      // ⇒ 正确位置是这两个约束的交集：**setAgent 之后，prewarm 之前**。
      try {
        await registerDemoServers();
      } catch (e) {
        // ⚠️ 失败不致命 —— 一个「附加功能」不该让「主功能」起不来
        //    （2026-10-24 踩过：这里失败把 chat.connect 全干掉了）。
        //    但错误必须留在日志里，不是静默吞掉。
        console.warn(
          "[legion] MCP server 注册失败（不影响聊天；见 issue #24）：",
          e,
        );
      }

      // ⭐⭐ **预创建全部 agent**（2026-10-29 煊定，issue #131）
      //
      // ## 治什么
      //
      // 实测：`create` 里唯一的重活是 `open_memory` —— 130-350ms，
      // 且**与记忆库大小无关**（41KB 的库要 284ms，708KB 的要 345ms；
      // 全新空库首开也要 177ms）。这是 redb 的冷启动地板价，优化不了。
      //
      // ⚠️ 问题不是它慢，是**它慢在用户点发送那一刻**：
      // legion 是「用到才建 agent」⇒ 启动后第一次 `agent_submit_message`
      // 才触发 `ensure_created` ⇒ 那 300ms+ 挡在投递前面
      // ⇒ **实测症状：第一句话 enter 了要等 1 秒。**
      //
      // ## 为什么是「全部」而不是「当前选中的」
      //
      // `open()` 内部含 `maintain_disk`（purge + compact）。
      // **不预创建的 agent，记忆库永远不压缩，会一直膨胀**（煊的判断）。
      // ⇒ 全部预创建 = 每个 agent 每次启动都被整理一次，不用额外加定时任务。
      //
      // ## 三个「为什么这么写」
      //
      // - `tick()` 先让出：**首屏先渲染**，用户先看见界面，再开始这几百毫秒的活
      // - **不 await 整体**：等它就白搭了（这正是要挪走的那段时间）
      // - **串行** for：多个 compact 并行会抢磁盘，反而更慢
      //
      // ⚠️ **失败不致命**：`agent_submit_message` 里还有一次 `ensure_created`
      //    （幂等），走现状路径照样能建起来 —— 只是回到「点发送要等」的旧行为。
      void tick().then(async () => {
        for (const a of wb.agents) {
          try {
            await ipc.call("agentPrewarm", { agentId: a.id });
          } catch (e) {
            console.warn(`[legion] 预创建 ${a.id} 失败（不致命）：`, e);
          }
        }
      });

      // ⭐ 接线：事件 → 各域（**唯一**一处知道"谁关心什么**）
      const runtimes = getWorkbenchRuntimes();
      unwire = wireEvents({ bus, chat, wb, say, loadMessages, runtimes });

      // ⭐ 平台模块的数据变更（Rust → 前端）：agent 改完数据，面板要自己刷。
      //   ⚠️ 必须 await —— `listen` 是异步注册的，不 await 就可能在
      //      第一条事件到达时还没挂上监听（丢事件）。
      unwireChanges = await wireDomainChanges();

      // 埋点与 dev 句柄已在 ① 块里启动（issue #69）——
      // 它们不依赖 agent，所以不在这里，也就不会被上面的 `return` 拦住。

      // ⚠️ MCP server 的注册**已经挪到上面**（prewarm 之前）——
      //    见那里「为什么顺序这么死」。这里不能再注册一遍：
      //    虽然 `registerDemoServers` 是幂等的，但**两处调用点早晚会漂移**。

      await chat.connect();
      // ⚠️ 重新读一次 view（上面那些 await 可能已经改过 activeAgentId）
      const cur = wb.view.agent;
      if (cur) await loadMessages(cur.id);

      // ---- 工作台来的信号 → 转成领域事件（宿主只 emit，不认识任何 store）----
      //
      // ⭐ `ref` 就是**实例标识**（会话 + 工作台）—— host 知道它给谁挂了 View，
      // 所以"这句话该落哪个会话"是**结构上唯一的**，不是猜的（D12 §6）。
      getWorkbenchRuntimes().setHostEventHandler(({ agentId, workbenchId }, e) => {
        if (e.type === "message") {
          // ① ui/message：**自下而上的信号** —— 落点由接线板判定（= 那个会话）
          bus.emit({ type: "workbench/say", agentId, workbenchId, text: e.text });
        } else if (e.type === "context") {
          // ② update-model-context：快照（覆盖）；同样先转成事件，接线板决定去向
          bus.emit({ type: "workbench/context", agentId, workbenchId, text: e.text });
        }
      });

      // ⭐ 读一次账户信息（侧栏那个条目 + 设置里的账户节都读它）。
      // ⚠️ 失败不阻塞启动：store 里会记 `error`，界面如实显示"读不到"。
      void getAccountStore().load();
    })();

    return () => {
      unwire?.();
      unwireTelemetry?.();
      unwireHotkeys?.();
      unwireChanges?.();
      chat.disconnect();
      if (timer) clearInterval(timer);
      if (toastTimer) clearTimeout(toastTimer);
    };
  });

  // ---- 事件流回放（mock，非事件总线）----
  function step() {
    const e = frames[pushed.length];
    if (!e) return;
    pushed = [...pushed, e];
    chat.feed(e);
  }
  function play() {
    if (timer) return;
    playing = true;
    timer = setInterval(() => {
      const e = frames[pushed.length];
      if (!e) return pause();
      pushed = [...pushed, e];
      chat.feed(e);
    }, 60);
  }
  function pause() {
    if (timer) clearInterval(timer);
    timer = null;
    playing = false;
  }
  function pickScene(k: keyof typeof scenes) {
    pause();
    sceneKey = k;
    pushed = [];
    chat.reset();
  }

  const view = $derived(wb.view);

  /*
   * 🔬 **失焦探针：盯住「ChatPane 重挂」的两个前因**（2026-11-11，dev only）。
   *
   * 模板里 `{#if !view.agent} … {:else} <ChatPane/>` —— 只要 `view.agent` 闪一下
   * `null`，整个 ChatPane（含输入框）就被销毁重建 ⇒ 新 DOM 节点 ⇒ **焦点必丢**。
   *
   * 而 `deriveView` 里 `agent = byId(agents, activeAgentId) ?? agents[0] ?? null`：
   * 真机上能让它变 null 的只有一条路 —— **`agents` 数组变空**
   * （`activeAgentId` 找不到会回落 `agents[0]`，只有数组空才 null）。
   * `agents` 只由 `loadAgents()` 填（"先赋值再派生"，中间不会经过空数组），
   * 但**两个 `$state` 赋值之间仍有中间态** —— 这就是要拿日志确认的东西。
   *
   * ⚠️ 这两个 effect 只读不写，不会造成自触发循环。
   */
  $effect(() => {
    probe("agents changed", {
      count: wb.agents.length,
      ids: wb.agents.map((a) => a.id),
      activeAgentId: wb.view.agent?.id ?? null,
      loaded: wb.agentsLoaded,
      error: wb.agentsError || null,
    });
  });

  $effect(() => {
    probe("view.agent", { agentId: wb.view.agent?.id ?? null, tier: activeTier, collapsed: view.collapsed });
  });

  /**
   * **降档时自动收起工作台** —— 只在大档掉到中/小档的那一瞬间做一次。
   *
   * ⚠️ 为什么必须「只做一次」：
   * - 用户在中档**主动点开**抽屉后，再拖窄到小档，**不该把它收起来**（那是用户刚要的）
   * - 只有「从大档掉下来」才意味着「空间没了，先收起来，等用户点」
   *
   * ⚠️ `untrack` 读 `prevTier` 和 `view.collapsed`：否则 effect 会把这些也当依赖，
   *    自己改自己，形成环。
   *
   * ⚠️ 位置必须在 `const view` **之后**（它依赖 view）——
   *    放前面会报 "used before its declaration"，而且 `tsc` 不报、`vite` 也不报，
   *    只有 `svelte-check` 报（这个坑本轮已经踩过一次）。
   */
  $effect(() => {
    const now = activeTier;
    const was = untrack(() => prevTier);
    if (was === "large" && now !== "large" && !untrack(() => view.collapsed)) {
      wb.hidePane();
    }
    if (now !== was) prevTier = now;
  });

  /** 右栏的动态上下限（跟着窗口宽变） */
  const lim = $derived(rightLimits(stageW, !view.collapsed));

  /**
   * 右栏实际宽度：夹过的值（放不下时归 0）。
   *
   * ⚠️ 浮层形态下**必须归 0** —— 否则它还是按 flex 占着栏位，
   *    聊天区照样被压窄（那就是 v16「收窄」的老 bug）。
   */
  const rightW = $derived(
    !view.collapsed && !wbOverlay && lim.upper > 0
      ? clampRightWidth(stageW, layout.rightW)
      : 0
  );

  /**
   * ⭐ 当前要渲染的**平台模块**（v9 规范）。
   *
   * 判据：**查表，不写 if 树** —— 加第七个模块只改 `platform/registry.ts`。
   *
   * ⚠️ `null` 的含义是「这个 nav id 不是模块」：
   * - `""`（没选）→ 回 stage（聊天 + 工作台）
   * - `"settings"` / `"dev"` → 它们由别的分支处理（覆盖层 / 调试面板）
   * - 还没做的模块（日程 / 资料库 / …）→ 也回 stage（**点了不会出现空白面板**）
   */
  const activeModule = $derived(shell.activeNav ? moduleFor(shell.activeNav) : null);

  /**
   * ⭐ 设置面板打开时落在**哪一节**（2026-10-18）。
   *
   * 两个入口落点不同，这是产品判断不是实现细节：
   *
   * | 从哪进来 | 落哪 | 为什么 |
   * |---|---|---|
   * | 侧栏那个账户条目（头像+名字+额度） | **账户** | 用户点的是"我"，不是"设置" |
   * | 侧栏「设置」按钮 | **外观** | 大多数时候开设置是想改界面 |
   *
   * ⚠️ 默认值必须是 `appearance`（不是 undefined）—— 否则第一次点「设置」
   * 会继承面板内部的上次状态，出现"我只点了设置，怎么跳到账户去了"。
   */
  let settingsSection = $state<"account" | "appearance" | "tools" | "partners">("appearance");

  /** 点侧栏账户条目：落到账户节 */
  function openAccountSettings() {
    settingsSection = "account";
    shell.selectNav("settings");
  }

  /**
   * 点主界面伙伴列表右上角的 `＋`：**直接打开 settings/伙伴**（2026-10-25 煊定）。
   *
   * ⭐ 为什么不在这里弹「新建」对话框：创建表单需要工牌实时预览 + 二次确认，
   * 那是一整块界面（入职申请表）。在主界面弹一个简化版 = **两套创建流程**，
   * 迟早漂移。⇒ 把用户送到**唯一的那一处**去建。
   */
  function openPartnerSettings() {
    settingsSection = "partners";
    shell.selectNav("settings");
  }

  /** 点侧栏其它 nav：设置按钮一律回默认落点，避免继承上次的账户节 */
  function onSelectNav(item: { id: string }) {
    if (item.id === "settings") settingsSection = "appearance";
    shell.selectNav(item.id);
  }
</script>

<svelte:window
  onmousemove={onDragMove}
  onmouseup={onDragEnd}
/>

<AppShell>
  <Sidebar
    agents={wb.agents}
    activeId={view.agent?.id ?? null}
    loaded={wb.agentsLoaded}
    error={wb.agentsError}
    onSelect={(id) => bus.emit({ type: "agent/select", agentId: id })}
    badgesOf={wb.badgesOf}
    activeNav={shell.activeNav}
    onSelectNav={onSelectNav}
    onOpenAccount={openAccountSettings}
    onNewPartner={openPartnerSettings}
    rail={sidebarRail}
  />

  <!-- ⭐ 调试界面 —— **只在 dev 构建里存在**（生产包连这块代码都不进）
       2026-10-17 煊定：settings 那栏专放「平台工具的设置」；
       日常操作入口放这里；生产模式把调试界面整个藏掉。 -->
  {#if DEV_MODE && shell.isDev}
    <section class="pane dev scroll">
      <h2>
        Managers <small>平台管理界面的工具面 · 骨架（只有"查"）</small>
      </h2>
      <ManagersPanel {managers} />

      <h2>状态墙 <small>所有状态一次展现</small></h2>
      <StateWall />

      <!-- ⭐ 事件日志：一处看全链路（D13 说要有的那个 hook 点）-->
      <h2>
        事件日志 <small>全部事件都过这一个出口 · {eventLog().length} 条</small>
        <button class="mini-btn" onclick={() => clearEventLog()}>清空</button>
      </h2>
      <div class="stats">
        {#each eventStats() as s (s.type)}
          <span class="stat-chip">{s.type} <b>{s.n}</b></span>
        {/each}
        {#if eventStats().length === 0}
          <span class="empty">（还没事件 —— 去左侧点几下）</span>
        {/if}
      </div>
      <div class="logbox">
        {#each [...eventLog()].reverse().slice(0, 40) as e (e.seq)}
          <div class="logline">
            <span class="seq">#{e.seq}</span>
            <span class="etype">{e.type}</span>
            <span class="edata">{JSON.stringify(e.data)}</span>
          </div>
        {/each}
      </div>

      <h2>事件流回放 <small>帧序列 + 显式 step，确定性</small></h2>
      <div class="controls">
        {#each Object.entries(scenes) as [key, s] (key)}
          <button class:active={key === sceneKey} onclick={() => pickScene(key as keyof typeof scenes)}
            >{s.label}</button
          >
        {/each}
        <span class="spacer"></span>
        <button onclick={step} disabled={atEnd}>▶ 推一帧</button>
        <button onclick={play} disabled={atEnd || playing}>⏩ 播放</button>
        <button onclick={pause} disabled={!playing}>⏸ 暂停</button>
        <button onclick={() => pickScene(sceneKey)}>↺ 重置</button>
        <code class="progress">{pushed.length} / {frames.length}</code>
      </div>
      <div class="stage-mini">
        {#each chat.messages as m (m.id)}
          <!--
            调试面板的迷你回显：**按 part 顺序**列出来，让「顺序错乱」一眼可见。
            （旧版只打 content，交错顺序坏了在这个面板上完全看不出来 —— 那正是要防的）

            ⭐ 加了 iter 分隔符 `│`：这是**唯一能一眼看出「跑了几轮」的调试视图** ——
            时间线那条竖线是给人看的，这个才是给我自己核对结构的。
          -->
          <div class="mini" data-status={m.kind === "user" ? "done" : m.status}>
            <b>{m.kind}</b>
            {#if m.kind === "user"}
              {m.text}
            {:else}
              {#each m.iters as it (it.index)}
                {#if it !== m.iters[0]}<span class="mini-iter">│</span>{/if}
                {#each it.parts as p}
                  {#if p.kind === "tool"}
                    <span class="mini-tool">⚙{p.name}</span>
                  {:else if p.kind === "thinking"}
                    <span class="mini-think">💭</span>
                  {:else}
                    {p.text}
                  {/if}
                {/each}
                {#if it.endReason}<span class="mini-reason">{it.endReason}</span>{/if}
              {/each}
              {#if m.status === "streaming"}▍{/if}
            {/if}
          </div>
        {/each}
        {#if chat.messages.length === 0}
          <span class="empty">（空）</span>
        {/if}
      </div>
    </section>
  {:else if activeModule}
    {@const Mod = activeModule}
    <!-- ⭐⭐ 平台模块：**整个 stage 被替换**（v9 规范）
         - 侧栏不动（agent 列表还在、点一下就回聊天）
         - 只渲染一个模块（多 tab 是工作台的模型，别混）
         ⚠️ 判断顺序：设置（覆盖层）/ dev（上面两个分支）→ 模块 → stage（下面 else） -->
    <div class="stage" data-testid="stage">
      <Mod />
    </div>
  {:else}
    <!-- ⭐⭐ 右侧：**一张浮起的 card**，内部左右两栏（聊天 + 工作台） -->
    <!-- `data-tier` 让 CSS 能按档位改尺寸（工作台抽屉宽度 / 左栏 rail 由各自组件读档位）。
         `--wb-overlay-w` 由 CSS 按 `data-tier` 给（见下方 `<style>`），不在这里内联 ——
         ⚠️ v18 起这个值是**百分比**：中档 90%（留一条缝，看得见背后的聊天），
            小档 100%（堆叠界面，靠返回按钮退出）。
         原先中档写死 420px，实测在 644 的 stage 里占 65%、在 759 里占 55%，
         **同一档内占比漂 10 个百分点** —— 这就是「固定宽有点坑」的来源。 -->
    <div
      class="stage"
      class:collapsed={view.collapsed}
      class:wb-overlay-open={wbOverlay && !view.collapsed}
      data-testid="stage"
      data-tier={activeTier}
      bind:this={stageEl}
    >
      <!-- ⚠️ 没有 agent（profiles 目录空 / 扫失败）⇒ **不渲染聊天区**。
           编一个假 agent 让界面「看起来完整」是最坏的选择：
           用户会对着一个不存在的伙伴说话。 -->
      {#if !view.agent}
        <div class="no-agent" data-testid="no-agent">
          {#if wb.agentsError}
            <p class="na-title">{t().partners.loadFailed}</p>
            <p class="na-hint">{wb.agentsError}</p>
          {:else if !wb.agentsLoaded}
            <p class="na-title">{t().partners.loading}</p>
          {:else}
            <p class="na-title">{t().partners.empty}</p>
            <p class="na-hint">
              {t().partners.emptyHint}
              {#if wb.profilesRoot}<code>{wb.profilesRoot}</code>{/if}
            </p>
          {/if}
        </div>
      {:else}
      <!-- Svelte 5 的模板里，类型收窄**不跨嵌套 `{#if}`** ——
           后面 `{#if !view.collapsed}` 里的 `view.agent.id` 仍然会被判定为可能 null。
           `{@const}` 把它固定成非空值，一次收窄管到底。 -->
      {@const agent = view.agent}
      <ChatPane
        agent={agent}
        messages={chat.messages}
        onSend={(text) => bus.emit({ type: "chat/send", text, source: "user" })}
        onStop={() => bus.emit({ type: "chat/stop" })}
        onContinue={() => {
          /*
           * ⭐ 点「继续」（#276）—— 发一条 **system** 输入驱动新一轮。
           *
           * ⚠️ **不重发上一条 user 消息**：上游中断是「保留半截 turn +
           *    落盘 raw」⇒ 内容已在上下文里，重发会让同一份输入出现两次。
           *
           * ⚠️ 走 `system` 不是 `user`：这是**人点的按钮，不是人打的字**
           *    ⇒ 上游 `Origin::Injected` ⇒ 前端**不画用户气泡**。
           *    发成 user 会凭空多出一条用户没打过的气泡（#18 报障同款）。
           *
           * @returns `false` = 拿不到 agentId（不值得静默失败）
           */
          const agentId = agent?.id;
          if (!agentId) {
            console.error("[chat] 继续被点了但没有 agent —— 没有投递");
            return false;
          }
          /*
           * 措辞让 agent 知道**来源是人** —— 上游 `Input::System` 的注释是
           * 「系统通知（记忆提炼完成、外部事件等）」，而这个是按钮。
           * 只发「继续」两个字，agent 可能以为是系统自己要求它继续。
           */
          chat.submitContinue(agentId, "用户点击了「继续」，请接着往下做。");
          return true;
        }}
        panelOpen={!view.collapsed}
        onTogglePanel={() => bus.emit({ type: "workbench/toggle" })}
        {loadOlder}
        hasOlder={chat.hasOlder}
        turnStartOf={chat.turnStartOf}
      />

      <!-- ⭐ 分割条（只有右侧这一条 —— 右栏是主导，左栏固定不可拖）
           往左拖 = 右栏变宽（聊天区让位）；往右拖 = 右栏变窄（聊天区扩张） -->
      {#if !view.collapsed && rightW > 0}
        <div
          class="gutter"
          class:dragging
          data-testid="gutter-right"
          role="separator"
          aria-orientation="vertical"
          aria-label={t().layout.resizeWorkbench}
          onmousedown={onDragStart}
        ></div>
      {/if}

      <!--
        ⭐ 工作台：**一份实例，两种画法**（v17 / #321）

        - 大档（`wbOverlay=false`）→ 内联栏，宽度 `rightW`，gutter 可拖
        - 中/小档（`wbOverlay=true`）→ `position:absolute` 盖在聊天上 + 遮罩

        ⚠️⚠️ **只能用「一个 `{#if}` + 切 class」**，绝不能写成
              `{#if large} <WorkbenchPane/> {:else} <Drawer><WorkbenchPane/></Drawer> {/if}`
              —— 那样两个分支是不同的挂载点，切档会销毁重建组件，
              里面的 MCP App iframe 重载 ⇒ 用户在工作台里打了一半的字全没。
              煊拍板「抽屉可以临时操作一下」就是要求这个不丢。

        ⚠️ 遮罩点一下就关 = 收起工作台（跟栏形态点 `[|]` 同一个动作），
           走 `workbench/toggle` 事件，不新增状态。
      -->
      {#if !view.collapsed && (wbOverlay || rightW > 0)}
        {#if wbOverlay}
          <!--
            遮罩：盖住聊天区，点它关闭（模态契约）。

            ⚠️ `svelte-ignore` 的理由（同 `TodoDrawer` 的遮罩）：它**故意不可聚焦** ——
               焦点应该被 `modalTrap` 关在浮层里，遮罩要是能 Tab 到，
               键盘用户会在一个「按 Enter 就关掉」的东西上停一下，纯属陷阱。
               所以不给 `role="button"` / `tabindex`，只做鼠标的礼貌退出口。
          -->
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            class="wb-scrim"
            data-testid="wb-scrim"
            role="presentation"
            onclick={() => bus.emit({ type: "workbench/toggle" })}
          ></div>
        {/if}
        <WorkbenchPane
          width={rightW || undefined}
          overlay={wbOverlay}
          onCloseOverlay={() => bus.emit({ type: "workbench/toggle" })}
          agentId={agent.id}
          tabs={view.tabs}
          active={view.active}
          pinnedIds={view.pinnedIds}
          blank={view.blank}
          candidates={wb.candidates}
          onOpenTab={(id) => bus.emit({ type: "workbench/open", workbenchId: id })}
          onCloseTab={(id) => bus.emit({ type: "workbench/close", workbenchId: id })}
          onActivateTab={(id) => bus.emit({ type: "workbench/activate", workbenchId: id })}
          onTogglePin={(id) => bus.emit({ type: "workbench/pin", workbenchId: id })}
          onAsk={(text) =>
            bus.emit({
              type: "workbench/say",
              agentId: agent.id,
              workbenchId: view.active?.id ?? "",
              text,
            })}
        />
      {/if}
      {/if}
    </div>
  {/if}

  <!-- ⭐ 设置 —— **覆盖层**（平台界面，不是工作台；v7 定稿）。
       盖在会话/工作台之上，**主区域不变** ⇒ 关掉还在原处（煊拍的理由：
       主区域切走会让用户"不知道跑哪去了"）。
       ⚠️ 打开状态**复用 shell.activeNav**：点「设置」= 左栏高亮 + 打开覆盖层，
       关掉 = 取消高亮 ⇒ 一处状态，不会两边不同步。 -->
  <SettingsPanel
    open={shell.activeNav === "settings"}
    onClose={() => shell.selectNav("")}
    section={settingsSection}
    {wb}
  />

  <!-- ⭐ 这里**故意没有文档查看器**（2026-10-18 煊定）。
       viewer 只活在**外部浏览器窗口**里（`ViewerApp.svelte`，一份 UI 两种宿主），
       主界面不再挂它 —— 文档不该占着 legion 的窗口，看文档和用 legion 要能并排。
       判据 / 代价 → `skill load browser-and-doc-viewer` §3.1。 -->

  {#if toast}
    <div class="toast" data-testid="toast">{toast}</div>
  {/if}
</AppShell>

<style>
  /* ⭐⭐ 右侧 stage —— **一张浮起的 card**（v6 的视觉语言：左栏平 / 右侧浮）。
     内部左右两栏（聊天 + 工作台）共用这一个背景 + 圆角 + 阴影，
     只靠一条分隔线分栏 ⇒ 看起来是**同一张 card**。 */
  /**
   * ⚠️ **没有伙伴**时的整块空态（profiles 目录空 / 扫失败）。
   *
   * 刻意不做成"看起来像聊天界面"的样子 —— 那会让人以为可以发消息。
   * 就是一块**说明**：为什么这里没有东西、该去哪看。
   */
  .no-agent {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 32px;
    text-align: center;
    color: var(--text-5);
  }

  .no-agent .na-title {
    margin: 0;
    font-size: var(--fs-body);
    color: var(--text-4);
  }

  .no-agent .na-hint {
    margin: 0;
    font-size: var(--fs-meta);
    line-height: 1.6;
    max-width: 42ch;
  }

  .no-agent code {
    font-family: var(--font-mono, monospace);
    font-size: var(--fs-meta);
    opacity: 0.85;
  }

  .stage {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    background: var(--pane);
    border-radius: var(--r-pane);
    /* 投影 + 一圈很淡的高光边（深色下只靠阴影浮不起来） */
    box-shadow:
      var(--shadow-card),
      0 0 0 1px var(--border),
      0 1px 0 var(--card-hi) inset;
    overflow: hidden;
    /* ⭐ 工作台抽屉（v17）的定位基准 —— absolute 子元素挂在这上面。
       没有它，抽屉会跑到整个窗口右边（含左栏），盖错位置。 */
    position: relative;
    /* 大档不用抽屉（工作台在栏里），给个兜底值防「忘记设」时宽度塌成 auto */
    --wb-overlay-w: 420px;
  }

  /**
   * ⭐ **抽屉宽度按档位给，用百分比不用 px**（v18）。
   *
   * | 档 | 宽度 | 理由 |
   * |---|---|---|
   * | `medium` | **90%** | 留一条 ~50px 的缝，看得见背后的聊天还在（煊实测手感最好） |
   * | `small`  | **100%** | 堆叠界面 —— 空间本来就小，留缝只剩一条没用的，靠返回按钮退出 |
   *
   * ⚠️ 为什么不用固定 420px（v17 的写法）：
   * 同一档内占比会漂 —— 实测 stage 644 时占 65%、759 时占 55%，**差 10 个百分点**。
   * 用户在 medium 档里拖窗口，抽屉的相对大小会一直变，手感不稳定。
   */
  .stage[data-tier="medium"] {
    --wb-overlay-w: 90%;
  }

  .stage[data-tier="small"] {
    --wb-overlay-w: 100%;
  }

  /**
   * 工作台浮层（v17 / #321）—— 中/小档时盖住聊天区的后半边。
   *
   * ⚠️ 遮罩用**完整**的 `--scrim`，不是 `--scrim-soft`：
   *    抽屉里能真实操作（按了秒表要真跑），不是纯浏览，
   *    所以背后必须不可误点。对比：`TodoDrawer` 用 `--scrim-soft`
   *    （「看得见列表还在那儿，但知道自己不在操作它」）。
   *    判据：**能操作的用重遮罩，只看一眼的用轻遮罩。**
   */
  .wb-scrim {
    position: absolute;
    inset: 0;
    z-index: 1;
    background: var(--scrim);
    animation: wb-scrim-in 0.18s ease;
  }

  @keyframes wb-scrim-in {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .wb-scrim {
      animation: none;
    }
  }
  /**
   * ⭐ 分割条（issue 297）—— 只有右侧一条。
   *
   * ⚠️ 左栏**没有** gutter：右栏是主导，左栏固定 236 不可拖。
   *    踩过：第一版给左边也挂了一条，一拖它就去改右栏宽度。
   *
   * 用负 margin 让它压在边界上（不额外占宽），hover 才显形 ——
   * 平时是一条安静的细线，不制造视觉噪音。
   */
  .gutter {
    flex: 0 0 5px;
    cursor: col-resize;
    position: relative;
    background: transparent;
    z-index: 5;
  }
  .gutter::before {
    content: "";
    position: absolute;
    inset: 0 2px;
    background: transparent;
    transition: background 120ms;
  }
  .gutter:hover::before,
  .gutter.dragging::before {
    background: var(--accent);
  }


  .dev {
    flex: 1;
    min-width: 0;
    padding: 20px 24px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .dev h2 {
    font-size: var(--fs-body);
    font-weight: var(--fw-medium);
    color: var(--text-2);
    margin-top: 8px;
  }

  .dev h2 small {
    font-weight: var(--fw-normal);
    color: var(--text-5);
    margin-left: 6px;
    font-size: var(--fs-meta);
  }

  .mini-btn {
    margin-left: 10px;
    padding: 2px 9px;
    border: 1px solid var(--border-strong);
    border-radius: 5px;
    background: var(--pane);
    color: var(--text-3);
    font-size: var(--fs-meta);
    cursor: pointer;
  }

  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .stat-chip {
    font-size: var(--fs-meta);
    padding: 3px 9px;
    border-radius: 6px;
    background: var(--pane);
    border: 1px solid var(--border-strong);
    color: var(--text-2);
  }

  .stat-chip b {
    color: var(--accent);
    margin-left: 3px;
  }

  .logbox {
    max-height: 220px;
    overflow: auto;
    padding: 10px 12px;
    border: 1px solid var(--border-soft);
    border-radius: 8px;
    background: var(--sunken-2);
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    line-height: var(--lh-loose);
  }

  .logline {
    display: flex;
    gap: 10px;
    white-space: nowrap;
  }

  .logline .seq {
    color: var(--text-5);
    min-width: 30px;
  }

  .logline .etype {
    color: var(--info);
    min-width: 150px;
  }

  .logline .edata {
    color: var(--ok);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .controls {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
  }

  .controls button {
    padding: 5px 11px;
    border: 1px solid var(--border-strong);
    border-radius: 6px;
    background: var(--pane);
    color: var(--text-2);
    font-size: var(--fs-name);
    cursor: pointer;
  }

  .controls button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .controls button.active {
    border-color: var(--accent-line);
    color: var(--accent-text);
  }

  .controls .spacer {
    flex: 1;
  }

  .progress {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .stage-mini {
    padding: 12px;
    border: 1px solid var(--border-soft);
    border-radius: 8px;
    background: var(--sunken-2);
    min-height: 6rem;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .mini {
    font-size: var(--fs-body);
    color: var(--text-1);
  }

  .mini[data-status="error"] {
    color: var(--danger);
  }

  .mini b {
    color: var(--text-4);
    margin-right: 6px;
    font-weight: var(--fw-medium);
  }

  /* 调试面板里的 tool / thinking 标记 —— 只为「看见顺序」，不追视觉 */
  .mini-tool,
  .mini-think,
  .mini-reason {
    margin: 0 var(--sp-1);
    padding: 0 var(--sp-1);
    border-radius: var(--r-sm);
    background: var(--tool-bg);
    font-size: var(--fs-meta);
  }

  /* iter 分隔符：一眼看出「跑了几轮」 */
  .mini-iter {
    margin: 0 var(--sp-1);
    color: var(--text-4);
  }

  .empty {
    color: var(--text-5);
    font-size: var(--fs-name);
  }

  /* dev 面板：平台工具执行条（只在 dev 出现） */
  .dev-msg {
    margin-top: 6px;
    font-size: 11.5px;
    color: var(--ok);
  }
  .dev-msg.err {
    color: var(--danger);
  }
  .doc-open {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 14px;
  }
  .doc-open input {
    flex: 1;
    max-width: 420px;
    padding: 5px 9px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--sunken);
    color: var(--text-1);
    font-family: var(--font-mono, ui-monospace, monospace);
    font-size: 12px;
  }
  .doc-open .muted {
    color: var(--text-3);
    font-size: 11.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 340px;
  }

  /* 提示条：挂在 app 级 —— 右栏收起时也要看得见 */
  .toast {
    position: absolute;
    left: 50%;
    top: 12px;
    transform: translateX(-50%);
    max-width: 520px;
    height: 30px;
    display: flex;
    align-items: center;
    padding: 0 13px;
    border-radius: 15px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    background: var(--hover);
    border: 1px solid var(--border-hi);
    color: var(--text-1);
    font-size: var(--fs-name);
    box-shadow: var(--shadow-pop);
    z-index: 20;
    pointer-events: none;
  }
</style>
