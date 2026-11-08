<script lang="ts">
  /**
   * **聊天消息流（虚拟列表 · 按条数开窗）**
   *
   * ## 一句话
   *
   * 估一屏能放 `N` 条 ⇒ 窗口 = 上 `N` + 视口 `N` + 下 `N` = `3N` 条真实消息。
   * **超出 3N 才销毁**，没超出就让它存在。
   *
   * ```
   * ┌─ 上面缓冲（已渲染，滚出去了）─┐   ← 仍然存在
   * ├─────── 视口（用户看到的）─────┤
   * └─ 下面缓冲（预先渲染好）───────┘   ← 不是留空！
   * ```
   *
   * ## ⚠️ 第一版是按**像素**做的（已经删了），为什么不行
   *
   * ```
   * scrollTop ± overscan → 二分查找 → 依赖精确 offsets → 依赖精确 heights
   * ```
   *
   * 误差沿整条链累积：估算高度偏低 ⇒ offsets 偏小 ⇒ spacer 虚矮
   * ⇒ 底部撑出一大块空白 / 「加载更老」补偿量算不出来。
   *
   * **按条数就完全够了** —— 只需要知道「大概在第几条」。
   * 估算差 30%，可见区域仍然被 3 倍大的窗口完全覆盖。
   *
   * ⭐ 判据（煊 2026-10-28）：**虚拟列表的作用只有一个 —— 避免性能问题。**
   * 不是为了「渲染得越少越好」，也不是为了「精确」。
   *
   * ## 判断「要不要动窗口」不用知道每条多高
   *
   * ```
   * 窗口在文档里的位置 = [topSpacerH, topSpacerH + windowRealH]   ← 真实 DOM 位置
   * 视口的位置         = [scrollTop, scrollTop + viewH]
   *
   * 盖得住 ⇒ 什么都不做（绝大多数时候）
   * 盖不住 ⇒ 按估算移动条数
   * ```
   */
  // `untrack`：在 effect 里「读某个 state 但不把它当依赖」。
  // 用途见下面 `win` 那几处 —— 读了要写的 state 就会触发
  // `effect_update_depth_exceeded`（2026-10-29 实测，切 agent 必报）。
  import { tick, untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";
  import { localDayKey } from "$lib/records/date";
  import {
    estimateRowsPerScreen,
    initialWindow,
    overflowDirection,
    prependShift,
    shiftWindow,
    spacerHeightsByIds,
    windowSize,
    type WindowOpts,
    type WindowState,
  } from "$lib/chat/window";
  import { RowHeightCache } from "$lib/chat/rowHeight";
  import ChatMessageView from "./ChatMessage.svelte";

  let {
    messages,
    peerAvatar = "AI",
    /**
     * 滚动容器（由 `ChatPane` 提供）—— 窗口机制要读它的 `scrollTop` /
     * `clientHeight`，并往里写 spacer 高度。
     *
     * ⚠️ 不传 = 退化成全量渲染（`StateWall` 那种小场景用不着虚拟化）。
     */
    scrollEl = null,
    /** 要更老的内容（滚到接近顶部时调用） */
    onLoadOlder,
    /** 还有没有更老的 */
    hasOlder = false,
    /** 日期文案（`{y}年{m}月{d}日`），由调用方从 `t()` 拿 */
    dayLabel = (key: string) => key,
    /**
     * ⭐ 会话身份（`agent.id`）。变了就重置 + **瞬移到底**。
     *
     * 判据：**切会话是「打开一段对话」，不是「恢复现场」** ——
     * 用户要看的是最新消息，不是上次滚到的位置。
     */
    resetKey = "",
    /** 是不是在底部（`$bindable`）—— 父组件据此显示「回到最底」按钮 */
    atBottom = $bindable(true),
    /** 「回到最底」的实现（`$bindable`）—— 在父组件调用 */
    jumpToBottom = $bindable(() => {}),
  }: {
    messages: ChatMessage[];
    peerAvatar?: string;
    scrollEl?: HTMLElement | null;
    onLoadOlder?: () => Promise<{ inserted: number } | null>;
    hasOlder?: boolean;
    dayLabel?: (key: string) => string;
    resetKey?: string;
    atBottom?: boolean;
    jumpToBottom?: () => void;
  } = $props();

  /**
   * 视口上下各缓冲几条。
   *
   * ## 为什么是 12（= 30 条窗口，2026-11-01 从 5 退回）
   *
   * 窗口 = `rowsPerScreen(实测≈5~6) + 2×12` ≈ **29~30 条**。
   *
   * ### 退回来的理由：省下的那点毫秒，不值得用「闪」去换
   *
   * 2026-10-31 曾从 10 砍到 5（窗口 26 → 16 条），依据是这张表
   * （Chrome，`?windowRows=N` 强制窗口，同一份数据）：
   *
   * | 窗口 | DOM 节点 | ⑤ DOM 建 | ⑥ 首帧 | 总计 |
   * |---|---|---|---|---|
   * | 6 条 | 305 | 46.5ms | 15.6ms | 68ms |
   * | 15 条 | 1050 | 65.6ms | 18.5ms | **91ms** |
   * | 26 条（原值） | 1410 | 76.3ms | 22.4ms | **105ms** |
   * | 60 条（全渲染） | 3181 | 115.8ms | 24.3ms | 146ms |
   *
   * ⇒ 26 → 15 只省 **14ms（13%）**。
   *
   * **但砍小之后滚动开始跳变/闪烁**（issue #160）。而微信对照实验证明：
   * 「切到长会话卡一下」是这类 UI 的固有代价（**认**），
   * 「滚动闪烁」是我们自己的实现细节（**该修**）。
   *
   * ⭐ **判据：卡是固有代价，闪是 bug。用 14ms 换一次闪，是亏的。**
   *
   * ### ⚠️ 这仍然不是解药，别指望它治卡顿
   *
   * 曲线很平（6→60 条只涨 2.1 倍），因为**成本≈线性于节点数**；
   * 而真正的耗时集中在**单条消息内部**，不是条数 —— 2026-11-01 实测：
   *
   * ```text
   * 16 条消息 / 1038 节点 / 43ms
   *   ├─ 第 5 条   572 节点（40 个 tool 块 + 81 个 <pre>）← 占 55%
   *   ├─ 第 11 条  208 节点                                  ← 占 20%
   *   └─ 其余 14 条 6~35 节点                                 ← 占 25%
   * ```
   *
   * **62% 的节点在 2 条消息里。** 那些 tool 块/思维链**折叠着也照样建 DOM**。
   * ⇒ 真要治，得治「折叠内容的渲染」（呈现层），调窗口大小治不了。
   *
   * ### 覆盖判据（仍然成立）
   *
   * 原设计判据：「就算估算差 30%，可见区域仍然被 3 倍大小的窗口完全覆盖」。
   * 30 条 × 120px 估算 = 3600px ≈ **5.8 倍视口**（621px），比 5 时的 3.1 倍更宽。
   * 真实行高远大于 120（实测平均 233~885px），实际覆盖只会更宽。
   *
   * ⚠️ 代价：窗口移动频率变**低**（`overflowDirection` 更晚判「盖不住」）
   * ⇒ 跨边界跳动次数减少，这正是闪烁减少的机制（见 issue #160 候选原因②）。
   */
  const BUFFER_ROWS = 12;
  /** 距顶多少像素触发「加载更老」 */
  const LOAD_THRESHOLD = 200;
  /** 距底多少像素以上才显示「回到最底」 */
  const JUMP_THRESHOLD = 200;
  /**
   * 距底多少像素算「**真的**到底」—— 用于**恢复吸底**。
   *
   * ⚠️⚠️ **必须比 `JUMP_THRESHOLD` 严格得多，这两个不是一回事**（2026-11-08 真机反馈）：
   *
   * | 常量 | 语义 | 谁用 |
   * |---|---|---|
   * | `JUMP_THRESHOLD` 200px | 「够不够近，可以不显示 [↓] 按钮」 | UI 显隐 |
   * | `BOTTOM_EPS` 8px | 「用户是不是**真**到底了」 | 恢复吸底 |
   *
   * ## 用错会怎样（真机上就是这个病）
   *
   * ```text
   * 用户滚轮往上滚 → wheel ⇒ pinned = false
   *               → scroll ⇒ 距底仍 < 200px ⇒ atBottom = true
   *               → 恢复逻辑把 pinned 设回 true
   *               → snapToBottom 又拉回底部
   * ⇒ 在底部 200px 范围内**滚不出去**，只能拖滚动条（一次位移够大才能逃逸）
   * ```
   *
   * 判据：**「恢复吸底」看的是用户真的到底了，不是「还在容差范围内」。**
   * 容差是给人眼的（按钮不必闪烁），不是给意图的。
   */
  const BOTTOM_EPS = 8;
  /** 至少按几条算一屏（视口很矮时防止窗口过小） */
  const MIN_ROWS = 3;

  let viewEl = $state<HTMLDivElement | null>(null);
  let win = $state({ start: 0, end: 0 });
  let topH = $state(0);
  let bottomH = $state(0);
  let pinnedToBottom = $state(true);
  /**
   * 正在加载更老的内容（**驱动遮罩显示**）。
   *
   * ⚠️ 必须是 `$state` —— 第一版写成了普通 `let`，模板里的 `{#if loadingOlder}`
   * 永远不更新 ⇒ **遮罩从来不显示**（实测 `maskVisible` 一直 false，
   * 但数据其实加载成功了）。
   */
  let loadingOlder = $state(false);

  /**
   * 平均每条多高 —— **只用估算，不追求精确**。
   *
   * 两个用途：
   * 1. 估「一屏能放几条」→ 决定窗口大小
   * 2. 估「差了几条」→ 决定滚多远
   *
   * ⚠️ 它**不参与**「窗口盖不盖得住视口」的判断（那用真实 DOM 位置）。
   *    所以估得不准只会让窗口大小/移动量差一点，**不会露白**。
   */
  const AVG_ROW_H = 120;

  /**
   * ⭐ **每条消息的实测高度缓存**（issue #160 根治）。
   *
   * spacer 不再用「一个全局均值 × 条数」，而是「把每条的真实高度加起来」。
   *
   * ⚠️ **必须是普通对象，不能是 `$state`** ——
   * `record()` 是在 ResizeObserver 里被高频调用的，一旦它进响应式系统，
   * 就会「写缓存 → 触发 effect → 又量 → 又写」自己转起来（这个文件里
   * 已经因为「读写同一块 state」卡死过一次，见 `geometry()` 的注释）。
   *
   * 缓存与窗口位置无关 ⇒ 窗口怎么挪，同一条消息的高度都是同一个数 ⇒ 不会漂。
   * 详见 `$lib/chat/rowHeight.ts` 文件头。
   */
  const rowHeights = new RowHeightCache(AVG_ROW_H);

  /**
   * 🔬 **测量专用**：`?windowRows=<n>` 强制窗口大小 / `?fullRender=1` 渲染全部。
   *
   * ⚠️ 只用于回答「去掉虚拟化要多久」这类问题，**不是产品行为**。
   * 默认（不带参数）走正常逻辑，行为完全不变。
   */
  const MEASURE_ROWS =
    typeof location !== "undefined"
      ? Number(new URLSearchParams(location.search).get("windowRows") ?? NaN)
      : NaN;
  const FULL_RENDER =
    typeof location !== "undefined" &&
    new URLSearchParams(location.search).has("fullRender");

  const windowOpts = $derived<WindowOpts>({
    rowsPerScreen: FULL_RENDER
      ? 1e6 // 窗口 = 全部消息
      : Number.isFinite(MEASURE_ROWS) && MEASURE_ROWS > 0
        ? MEASURE_ROWS
        : Math.max(
            MIN_ROWS,
            estimateRowsPerScreen(
              scrollEl?.clientHeight ?? 600,
              AVG_ROW_H,
              MIN_ROWS,
            ),
          ),
    bufferRows: FULL_RENDER || Number.isFinite(MEASURE_ROWS) ? 0 : BUFFER_ROWS,
  });

  /**
   * 🔍 调试面板（`?vdebug=1`）—— 真窗口里出问题时看数字，比猜快十倍。
   */
  const DEBUG =
    typeof location !== "undefined" &&
    new URLSearchParams(location.search).has("vdebug");
  let debugInfo = $state<Record<string, unknown> | null>(null);

  /** 跨天分割：哪几条前面要插分割线 */
  const dayBreaks = $derived.by(() => {
    const out = new Map<number, string>();
    let prev = "";
    messages.forEach((m, i) => {
      const key = localDayKey(m.at ?? "");
      if (key && key !== prev) {
        out.set(i, key);
        prev = key;
      }
    });
    return out;
  });

  const visible = $derived(messages.slice(win.start, win.end));

  /**
   * 视口 + 窗口的**真实几何**。
   *
   * ⚠️⚠️ **只量 DOM，绝不读 `topH` / `bottomH` 这两个 `$state`。**
   *
   * 踩过的坑（卡住浏览器）：`geometry()` 读了 `topH`/`bottomH`，
   * 而 `onScrollMove()` 又会**写**它们 —— 于是在 `$effect` 里调用
   * `onScrollMove()` 就变成「读了又写同一个 state」⇒ **无限循环** ⇒ 页面卡死。
   *
   * 判据：**`$effect` 的同步段里出现的每个 `$state`，都要问一句
   * 「我会不会在这一轮里写它」。**
   *
   * 直接量 DOM 既准确（那是真值）又不会建立响应式依赖。
   */
  function geometry() {
    if (!scrollEl || !viewEl) return null;
    const spacers = viewEl.querySelectorAll<HTMLElement>(":scope > .spacer");
    const topSpacer = spacers[0]?.getBoundingClientRect().height ?? 0;
    const bottomSpacer = spacers[1]?.getBoundingClientRect().height ?? 0;
    const windowRealH =
      viewEl.getBoundingClientRect().height - topSpacer - bottomSpacer;
    return {
      scrollTop: scrollEl.scrollTop,
      viewH: scrollEl.clientHeight,
      topSpacer,
      windowRealH,
    };
  }

  /**
   * 把 spacer 高度算出来（`$state` 变了模板会自动更新，这里只算数）。
   *
   * ⚠️⚠️ **`w` 是参数，不是直接读全局 `win`**（2026-10-29 修，见下）。
   *
   * # 为什么必须参数化
   *
   * 调用点几乎都在 `$effect` 的**同步段**里，而那些 effect 同时也会**写** `win`：
   *
   * ```js
   * $effect(() => {
   *   win = initialWindow(...);   // ← 写 win
   *   applySpacers();             // ← 若这里读 win ⇒ 「读写同一块 state」
   * });
   * ```
   *
   * Svelte 5 对此直接抛 **`effect_update_depth_exceeded`**
   * （"an effect reads and writes the same piece of state"），
   * 并且**跳过后续更新** —— 表现就是界面卡住、刷屏报错。
   *
   * 实测触发条件（2026-10-29）：**切 agent**。切走时消息数骤减
   * （40 → 4、4 → 0），`win.end` 必然越界 ⇒ 必然写 `win` ⇒ 必然报。
   * 而一直聊同一个 agent 时消息只增、不越界，所以很少报 ——
   * 这正是「一直在 t1 不觉得，一换 agent 就爆」的原因。
   *
   * ⇒ 传参 = 只读参数、不碰 `$state` ⇒ 不再把这个 effect 绑到 `win` 上。
   */
  function applySpacers(w: WindowState = win) {
    // ⭐ 按每条消息的**实测高度**求和（issue #160 根治）。
    //
    // 原来是 `spacerHeightsByCount(w, total, AVG_ROW_H)` —— 单一均值 × 条数。
    // 实测真实高度跨度近 90 倍（44px ~ 3884px），任何常量都会在部分位置错得
    // 离谱，实测 `scrollHeight` 在滚动中漂 1435px ⇒ 滚动条跳 ⇒ 用户看到「闪」。
    //
    // 没量过的消息用 fallback（= 已缓存值的均值，早期 = AVG_ROW_H）。
    const ids = messages.map((m) => m.id);
    const s = spacerHeightsByIds(w, ids, (id) => rowHeights.get(id) ?? rowHeights.fallbackHeight());
    topH = s.top;
    bottomH = s.bottom;
  }

  /**
   * ⭐⭐ **重算 spacer，并把视口钉回原处**（issue #191）。
   *
   * ## 不钉会怎样（2026-11-05 实测：Edge 关掉 anchoring 模拟 WebKit）
   *
   * 切到长会话的完整链条：
   *
   * ```text
   * ① 高度缓存被清空（换会话必须清，见 reset effect）
   * ② 用估算 120/条 铺 spacer → 落位到底          topSpacer 3,720
   * ③ 首屏渲染 → 量到真高 → fallback 定格成实测均值
   * ④ 重算 spacer                                topSpacer 27,687
   * ⑤ ⚠️ 没人管 scrollTop ⇒ 离底被撑开 23,968px，滚动条 55%，看到旧消息
   * ```
   *
   * ⚠️ **为什么在 Chromium 上从来复现不出来**：Blink 有 scroll anchoring，
   * 会替我们把 `scrollTop` 推同样的差额。**WebKit 没有这个特性**
   * （`overflow-anchor` 是 Blink 的），macOS 的 WKWebView 就裸着。
   * ⇒ **快通道（Chromium）结构上就看不到这个 bug**，别在那儿验
   * （`chat-scroll-probe.html?noanchor=1` 才是同形环境）。
   *
   * ⚠️ 「WebKit 没有 scroll anchoring」是查资料 + 症状对上的结论，
   * **没有在真机 WKWebView 上逐帧量过**（macOS 慢通道 agent 进不去）。
   *
   * ## 为什么是「按差额补」而不是「再 snap 一次」
   *
   * 补偿是**通用**的：用户停在中间看历史时，上方内容变高同样会把他正在看的
   * 内容推走 —— 那也要补。`snapToBottom()` 只服务「贴底」，而且它会重设
   * `win` + 再触发一轮量测，容易跟 RO 形成环。
   *
   * 判据：**谁改了视口上方的内容高度，谁就负责把视口钉回去。**
   *
   * @param beforeTop 重算**之前**的 `topH`（调用方在 apply 前读，不能在这里读）
   */
  async function reapplySpacersKeepingViewport(beforeTop: number) {
    applySpacers();

    // ⚠️⚠️ **必须等一次 DOM flush 再补**（2026-11-05 实测踩过）
    //
    // `applySpacers()` 只是写 `$state`（`topH`），DOM 的新高度要等 Svelte 刷新
    // 才生效。若紧接着 `scrollTop += delta`，此刻 `scrollHeight` 还是**旧值**
    // ⇒ 加法被**旧最大值钳位** ⇒ 白加。表现是「代码看着对、数字一动不动」。
    //
    // `tick()` 在微任务里 resolve（同一帧内、paint 之前）⇒ 补完不多一帧闪烁。
    await tick();

    const delta = topH - beforeTop;
    if (delta !== 0 && scrollEl) {
      scrollEl.scrollTop += delta;
      // 位置变了 ⇒「在不在底部」要重判（否则吸底态 true 却不在底）
      syncAtBottom();
    }
    if (DEBUG) debugInfo = snapshot();
  }

  /** 更新「在不在底部」（**不进 render** —— 窗口可能不用动，但位置变了） */
  function syncAtBottom() {
    if (!scrollEl) {
      atBottom = true;
      return;
    }
    atBottom = distanceToBottom() <= JUMP_THRESHOLD;
  }

  /** 距底多少像素（滚到底时是 0） */
  function distanceToBottom(): number {
    if (!scrollEl) return 0;
    return scrollEl.scrollHeight - scrollEl.scrollTop - scrollEl.clientHeight;
  }

  /**
   * **是不是真的到底了** —— 恢复吸底用它，不用 `atBottom`。
   *
   * ⚠️ 两者差别见 `BOTTOM_EPS` 的注释：`atBottom` 有 200px 容差（给按钮用），
   *    拿它判断「要不要恢复吸底」会让用户在底部附近**滚不出去**。
   */
  function isReallyAtBottom(): boolean {
    return distanceToBottom() <= BOTTOM_EPS;
  }

  function snapshot() {
    return {
      viewH: scrollEl?.clientHeight ?? 0,
      scrollH: scrollEl?.scrollHeight ?? 0,
      scrollTop: Math.round(scrollEl?.scrollTop ?? 0),
      win: `${win.start}~${win.end}`,
      winSize: win.end - win.start,
      rowsPerScreen: windowOpts.rowsPerScreen,
      rendered: visible.length,
      topSpacer: Math.round(topH),
      bottomSpacer: Math.round(bottomH),
      total: messages.length,
      pinned: pinnedToBottom,
      atBottom,
    };
  }

  /**
   * **滚动了：判断窗口还盖不盖得住视口，盖不住就挪。**
   *
   * 绝大多数时候 `dir === 0`，什么都不做 —— 这是设计意图，不是遗漏。
   */
  function onScrollMove() {
    // ⭐⭐ **加载更老期间，整个滚动回调冻结**（2026-11-08 定，方案 B）
    //
    // 原来是「只挡窗口滑动」（下面那个 `!loadingOlder`），但后面还留着
    // `syncAtBottom()` 和加载判据在跑 —— 等于加载过程中还在读几何、还能触发新动作。
    //
    // 现在**承认有缝**：加载期间遮罩盖着，用户也看不到，干脆什么都不做。
    // 好处是三个坑一次堵死：
    //   ① 不动窗口 ⇒ 不会二次挪动（原来 `doLoadOlder` 和这里会打架）
    //   ② 不读判据 ⇒ 不可能连环加载（自触发的前提被掐了）
    //   ③ 不改 pinned/atBottom ⇒ 位置中间态不会污染用户意图
    //
    // ⚠️ 必须在这里 return 而不是只在下面加条件：
    //    下面那些「读取 + 判断」本身就会因为中间态得出错误结论。
    // ⚠️ `doLoadOlder` 末尾**不要**调它（会立刻被这个 return 吃掉，
    //    位置全靠 `scrollTop = topH` 精确落位，不需要它来纠正）。
    if (loadingOlder) return;

    const g = geometry();
    if (!g) return;

    const dir = overflowDirection(g.scrollTop, g.viewH, g.topSpacer, g.windowRealH);
    // ⚠️ 加载更老期间**不动窗口** —— `doLoadOlder` 会自己把窗口按 inserted 挪。
    //    两边都挪 = 挪两次，锚点直接被甩出去（实测 GONE）。
    if (dir !== 0 && !loadingOlder) {
      // ⚠️ **先读旧 topH**（`applySpacers` 之后就成新值了 ⇒ 差额恒为 0 ⇒ 补偿静默失效）
      const beforeTop = topH;
      win = shiftWindow(
        win,
        dir,
        AVG_ROW_H,
        g.scrollTop,
        g.viewH,
        g.topSpacer,
        g.windowRealH,
        messages.length,
        windowOpts,
      );
      // ⭐⭐ **必须钉视口**（实测，2026-11-06）—— 原来是裸的 `applySpacers()`。
      //
      // 窗口往上挪时，**新渲染的那些行从「估算高度」换成「实测高度」**
      // ⇒ `topSpacer` 跟着变 ⇒ 文档里所有内容整体位移 ⇒ **用户眼前的内容跳**。
      //
      // 实测（`chat-scroll-probe.html?noanchor=1`，62 条真数据，冷缓存）：
      //
      // | 用户滚 | ΔscrollHeight | ΔtopSpacer | 内容跳变 |
      // |---|---|---|---|
      // | −700 | −1532 | −2679 | **−1531** |
      // | −700 | +2398 | −3573 | **+2432** |
      // | −700 | −1666 | −3572 | **−1666** |
      //
      // 视口只有 800px ⇒ 一次跳 **3 个屏**。
      // ⚠️ **缓存热了就不跳**（`doc_d = 0`）⇒ 这是它「时有时无」的原因，
      //    也是「加缓冲就不闪」的真相：缓冲只是让「冷缓存的那一段」变少。
      //
      // 判据跟 #191 是同一条：**谁改了视口上方的内容高度，谁就负责把视口钉回去。**
      // 所以直接复用那个函数，不要再写第二份补偿逻辑。
      void reapplySpacersKeepingViewport(beforeTop);
    }

    syncAtBottom();

    // ⭐⭐ **用户自己滚回底部 ⇒ 恢复吸底**（2026-11-08 真机反馈）
    //
    // 原来 `pinnedToBottom` 是个**单向开关**：用户一动手（wheel/pointerdown/keydown）
    // 就设 false，然后**只有点 [↓] 按钮或切会话**才会设回 true。
    // ⇒ 用户自己滚到底，新消息来了**不跟底**，必须点一下 [↓] 才行。
    //
    // 判据：**「动手」取消吸底是对的，但「滚回底部」就是重新表态「我要看最新的」**。
    // 位置在这里可以用，因为这是**滚动事件里**的位置（用户/内容真的动了），
    // 不是 `onUserInput` 那个「还没滚、先别锁」的时刻。
    //
    // ⚠️ 只在 `onScrollMove` 里做，不在 `syncAtBottom()` 里做：
    //    `snapToBottom()` / `doLoadOlder()` / `ResizeObserver` 也会调 `syncAtBottom()`，
    //    在那些地方恢复吸底 = 让程序自己的滚动反过来改用户意图（会打架）。
    //
    // ⚠️⚠️ **判据必须是 `isReallyAtBottom()`，不是 `atBottom`**（2026-11-08 真机修）：
    //
    // `atBottom` 带 200px 容差（给 [↓] 按钮显隐用的）。拿它恢复吸底会这样：
    //
    // ```text
    // 用户滚轮往上滚一点（比如 100px）
    //   → wheel ⇒ pinned = false           ← 用户表达了「我想往上看」
    //   → scroll ⇒ 距底 100px < 200px ⇒ atBottom = true
    //   → 这行把它设回 pinned = true        ← 把用户的表达抹掉了
    //   → 流式/RO 触发 snapToBottom ⇒ 拉回底部
    // ⇒ 底部 200px 内滚不出去，只能拖滚动条（一次位移才够大）
    // ```
    //
    // 用户的期望是「跟底是一次跟随，不是把视口锁死」——
    // 所以**只有真到底（≤ `BOTTOM_EPS`）才算重新表态**。
    if (!pinnedToBottom && isReallyAtBottom() && !loadingOlder) pinnedToBottom = true;

    // ── 触顶加载更老（只有用户动手后才可能不是 pinned） ──
    //
    // ⚠️⚠️ **必须加 `win.start === 0` 这个硬前提**（2026-11-08 实测）
    //
    // 原来只看 `scrollTop < LOAD_THRESHOLD`，而这个判据会被**自己的补偿逻辑骗**：
    //
    // ```
    // 窗口上移 ⇒ topSpacer 收缩 ⇒ reapplySpacersKeepingViewport 补一个负 delta
    // ⇒ scrollTop + (负值) < 0 ⇒ 浏览器钳成 0
    // ⇒ scrollTop < 200 成立 ⇒ 立刻再加载 ⇒ 再补 ⇒ 再钳 0 ⇒ 死循环
    // ```
    //
    // 实测（`?seedReal=120`，一次滚到顶）：**60 条 → 244 条**，连加载 6 批，
    // 一直滚到最旧的消息。用户看到的就是「一路刷到底」。
    //
    // `win.start === 0` 的意思是「**窗口已经贴到数组开头了**」——
    // 这才是「真触顶」，它不依赖 `scrollTop` 那个随时会被补偿改写的数字。
    // 窗口还在 30~60 时用户滚到 scrollTop=0，只是「滚到了窗口开头」，
    // 该做的是 shiftWindow 把窗口往上挪，**不是加载**。
    //
    // ⚠️ 两个条件都留：`scrollTop` 判「用户真的滚到头了」，
    //    `win.start` 判「窗口也到头了」。缺一个都会误触发。
    if (
      hasOlder &&
      !loadingOlder &&
      onLoadOlder &&
      !pinnedToBottom &&
      win.start === 0 &&
      g.scrollTop < LOAD_THRESHOLD
    ) {
      void doLoadOlder();
    }

    if (DEBUG) debugInfo = snapshot();
  }

  /**
   * **瞬移到底** —— 不做动画（煊 2026-10-28 定）。
   *
   * 判据：**「滚」是给用户看的过程，「跳」是状态切换。**
   * 打开会话 / 点回底 / 切会话，全是状态切换，直接落位。
   *
   * ⚠️ 先同步落位再精修 —— 第一帧就该到底，不能等 `tick()`。
   */
  async function snapToBottom() {
    if (!scrollEl) return;

    // ① 先把窗口挪到末尾（这时 spacer 已经是最小）
    //
    // ⚠️ **用局部变量，写完再把同一份传给 `applySpacers`**
    //    （2026-10-29）：如果写成 `win = ...; applySpacers()`，
    //    后者会**读**刚写的 `win` ⇒ effect 里就是「读写同一块 state」
    //    ⇒ `effect_update_depth_exceeded`。
    const next = initialWindow(messages.length, windowOpts);
    win = next;
    applySpacers(next);

    // ② 同步落位（用当前 scrollHeight，可能还不准）
    scrollEl.scrollTop = scrollEl.scrollHeight;

    // ③ 等 DOM 更新后再修一次
    await tick();
    scrollEl.scrollTop = scrollEl.scrollHeight;

    // ④ 只更新「在不在底部」—— 不调 `onScrollMove()`
    //    （它会读几何又写 spacer，在这个调用链里会形成环）
    syncAtBottom();
  }

  /**
   * ⭐⭐ **加载更老** —— 位置补偿
   *
   * 按条数窗口里这件事简单多了：新插入的部分都在**上方 spacer** 里
   * （它们还没被渲染），所以只需要保证「原来看着的那条还在原位」。
   *
   * 做法：记一个锚点元素的**视口位置**，插入后重新渲染，再把它补回去。
   */
  /**
   * ⭐⭐ **加载更老** —— 用「加载遮罩」盖住位置跳变。
   *
   * ## 为什么不再死磕精确补偿（煊点破的）
   *
   * > 「加个 loading 遮个丑延迟刷进去就完事了不是么？一般都这么做。」
   *
   * 对。这正是我**设计稿里画过**的那个「正在加载更早的消息…」横条 ——
   * 落到实现时反而去卷精确补偿，把最简单的一招丢了。
   *
   * 位置补偿不可能做到 100% 准（没渲染的部分只有估算），
   * 而用户**根本不关心**「加载的瞬间位置动了几十像素」——
   * 只要告诉他「在加载」，动一下他不会看见。
   *
   * ⇒ 顺序：**显示遮罩 → 拉数据 + 换内容（跳变发生在这时，被盖住）→ 收起遮罩**
   *
   * ## 最小显示时长
   *
   * 数据来得太快（本机 SQLite 几毫秒）⇒ 遮罩一闪而过反而像闪屏。
   * 铺一个下限（`MIN_MS`），让「加载→出现」这个过渡看起来是**一件事**。
   */
  const LOAD_MASK_MIN_MS = 350;

  async function doLoadOlder() {
    if (!scrollEl || !onLoadOlder || loadingOlder) return;
    loadingOlder = true;
    const t0 = performance.now();
    try {
      // ① 先拉数据（遮罩已经在显示了）
      const res = await onLoadOlder();
      if (!res || res.inserted <= 0) return;

      await tick();

      // ② **换内容** —— 位置在这里会动，但遮罩盖着，用户看不见。
      //
      //    窗口跟着内容后移同样的条数 ⇒「显示的还是同一批消息」。
      //    ⚠️ 在 `onScrollMove` 之外做（那边加载期间已锁住不动窗口），
      //       否则两边都挪 = 挪两次。
      const newStart = Math.max(0, Math.min(messages.length - 1, win.start + res.inserted));
      const newEnd = Math.min(messages.length, win.end + res.inserted);
      win = { start: newStart, end: Math.max(newStart + 1, newEnd) };
      applySpacers();

      // ③ 落位：把上方 spacer 的**实测**高度补进 scrollTop。
      //
      // ⚠️⚠️ 为什么不再用 `res.inserted * AVG_ROW_H`（2026-11-08 实测推翻）
      //
      // 原来补偿用「条数 × 均值 120」，可 `applySpacers()` 的 spacer 是
      // **按每条实测高度求和**的。两个高度来源不一致 ⇒ 补偿必然不足：
      //
      // ```
      // 这份数据实测 201px/条（12065 ÷ 60 条）
      // 补偿只给了 30 × 120 = 3600  （实际需要 30 × 201 ≈ 6030）
      // ⇒ scrollTop(7200) < topSpacer(12065)
      // ⇒ 视口 666px 整块落在 topSpacer 内部 ⇒ **一片空白**
      // ```
      //
      // 用户看到的是「聊天记录全没了」，其实消息一条没少 —— 是**视口悬在 spacer 里**。
      //
      // 修法：落位直接用 `topH`（spacer 的真实高度），跟 spacer 同源，
      // 不存在「两个尺子量同一段内容」的问题。
      //
      // ⚠️ 必须 `await tick()` 之后再读 `topH` —— `applySpacers()` 刚写完 state，
      //    `$derived` 还没重算，同步读到的是旧值（踩过，数字纹丝不动）。
      await tick();
      scrollEl.scrollTop = topH;

      await tick();
      syncAtBottom();

      // ④ 撑够最小显示时长（数据太快的话遮罩会一闪而过）
      const elapsed = performance.now() - t0;
      if (elapsed < LOAD_MASK_MIN_MS) {
        await new Promise<void>((r) => setTimeout(r, LOAD_MASK_MIN_MS - elapsed));
      }
    } finally {
      loadingOlder = false;
    }
  }

  function doJumpToBottom() {
    pinnedToBottom = true;
    void snapToBottom();
  }

  $effect(() => {
    jumpToBottom = doJumpToBottom;
  });

  // ── 消息变了 → 重算窗口 ──
  $effect(() => {
    void messages.length;
    void messages[messages.length - 1]?.id;
    void windowOpts.rowsPerScreen;

    if (!scrollEl) {
      // 没有滚动容器 ⇒ 全量渲染
      win = { start: 0, end: messages.length };
      topH = 0;
      bottomH = 0;
      atBottom = true;
      return;
    }

    // 窗口越界了就修正（消息变多/变少）
    //
    // ⚠️ **读 win 用 `untrack`**（2026-10-29）：
    //
    // 这个 effect 的**依赖应该只有 `messages.length`**（上面几行已经声明了）。
    // 把 `win` 也当依赖是错的 —— `win` 主要由**用户滚动**改，
    // 若它成了依赖，滚一下就会触发"重算窗口"，那不是本意。
    //
    // 更要命的是：读完 `win` 后这里还会**写** `win`（越界修正），
    // Svelte 5 直接判「effect 读写同一块 state」⇒
    // `effect_update_depth_exceeded` ⇒ **跳过后续更新，界面卡住**。
    //
    // 判据：**effect 里要读自己要写的 state，就必须 `untrack`**
    //      （读它但不建立依赖）。
    const cur = untrack(() => win);
    let next = cur;
    if (cur.end > messages.length || cur.start > messages.length) {
      next = initialWindow(messages.length, windowOpts);
      win = next;
    }
    applySpacers(next);

    // ⚠️ 这里**只**处理「吸底」，不调 `onScrollMove()`
    //    —— 那个会读几何又写 spacer，跟本 effect 形成环（卡死过）。
    //    「窗口盖不盖得住」由用户滚动去触发修正，不在这儿补。
    if (pinnedToBottom) void snapToBottom();
  });

  // ── 换会话 → 全部重置 + 瞬移到底 ──
  let lastResetKey = "";
  $effect(() => {
    if (resetKey === lastResetKey) return;
    lastResetKey = resetKey;
    pinnedToBottom = true;

    // ⚠️ 高度缓存**必须跟着会话清空** —— 消息 id 只是「这个 agent 里的第几条」，
    //    换个 agent 会有同名 id 但完全不同的高度。留着 = 用上一个会话的尺子
    //    量这个会话，spacer 会错得离谱（而错得「看起来像对的」最难查）。
    rowHeights.clear();

    // ⚠️ **只写一次 win，用完就地传下去**（2026-10-29）
    //
    // 原写法：`win = initialWindow(...); applySpacers(); void snapToBottom();`
    // 三个调用各自读写 `win` ⇒ 同一个 effect 内「读写同一块 state」
    // ⇒ `effect_update_depth_exceeded`。
    //
    // 实测：**切 agent 必报**（resetKey 变 = 这个 effect 跑 = 必然越界写 win），
    // 一直聊同一个 agent 时 resetKey 不变、这个 effect 根本不跑 ⇒ 不报。
    //
    // `snapToBottom()` 内部仍然会写一次 win（它要落位到底），
    // 但那是 `await` 之后的异步段，且它自己用局部变量传给 applySpacers。
    const next = initialWindow(messages.length, windowOpts);
    win = next;
    applySpacers(next);
    void snapToBottom();
  });

  // ── 量每条消息的真实高度（issue #160 根治的输入） ──
  //
  // ⚠️⚠️ **这里只写缓存，绝不重算 spacer。**
  //
  //   如果量完就去 `applySpacers()`：改 spacer 高度 ⇒ 布局变 ⇒ ResizeObserver 再触发
  //   ⇒ 再量 ⇒ 再改 …… 正是 `window.ts` 那条注释警告的环。
  //   本 effect 只做「记账」；真正用上这些数字的时机是**窗口移动**（滚到边界才发生）。
  //
  //   代价：刚渲染的一批消息，其高度要等**下一次窗口移动**才反映到 spacer 上。
  //   可接受 —— 那时才会有一段「未渲染区域」需要这些数字。
  $effect(() => {
    const view = viewEl;
    if (!view) return;
    // 建立响应式依赖：窗口内容变了要重新 observe 新出现的那批行
    void visible.length;

    const ro = new ResizeObserver((entries) => {
      for (const e of entries) {
        const rowEl = e.target as HTMLElement;
        const mid = rowEl.dataset.mid;
        if (!mid) continue;
        // `record()` 自己会丢弃 0 / 负数 / NaN（隐藏或未布局时量出 0 很常见）
        rowHeights.record(mid, rowEl.getBoundingClientRect().height);
      }

      // ⭐ 首次量到东西了 ⇒ 把实测均值定格成 fallback。
      //
      // ⚠️ 为什么在这儿而不是 `tick().then(...)`：
      //    `ResizeObserver` 的回调是**异步**的，`await tick()` 之后它可能还没跑，
      //    那时缓存是空的 ⇒ 定格会早退，永远定格不上（实测踩过：topH 一直是 30×120）。
      //    这里才是有数据的第一现场。
      //
      // ⚠️ 重算 spacer 推到 rAF：直接在 RO 回调里写 `topH/bottomH` 会
      //    「改布局 → RO 再触发 → 再改」转起来（本文件被这个环卡死过一次）。
      if (!rowHeights.isFrozen && rowHeights.size > 0) {
        const before = rowHeights.fallbackHeight();
        const after = rowHeights.freezeFallbackFromCache();
        if (after !== before) {
          // ⚠️ **在 RO 回调里**读 beforeTop = 还没 apply 的旧值。
          //    放进 rAF 里读就成了新值，差额恒为 0 ⇒ 补偿静默失效。
          const beforeTop = topH;
          requestAnimationFrame(() => void reapplySpacersKeepingViewport(beforeTop));
        }
      }

      if (DEBUG) debugInfo = snapshot();
    });

    for (const r of view.querySelectorAll<HTMLElement>(":scope > .row")) {
      ro.observe(r);
    }
    return () => ro.disconnect();
  });

  // ── 滚动 / 用户意图 / 尺寸变化 ──
  $effect(() => {
    const el = scrollEl;
    if (!el) return;

    el.addEventListener("scroll", onScrollMove, { passive: true });

    // ⭐ 用户**一动手**就取消吸底 —— 判据：「想不想看历史」看的是「有没有动手」，
    //    不是「位置在哪」（位置判定会被吸底自己干扰）
    const onUserInput = () => {
      pinnedToBottom = false;
    };
    for (const ev of ["wheel", "touchstart", "pointerdown", "keydown"]) {
      el.addEventListener(ev, onUserInput, { passive: true });
    }

    // ⚠️ 尺寸变化要重算窗口：
    //    - 高度变 ⇒ 一屏能放几条变了 ⇒ 窗口大小变
    //    - 宽度变 ⇒ **每条高度变了**，但按条数方案里这不影响正确性
    //      （spacer 用估算，窗口盖不盖得住用真实 DOM 位置判断）
    //      ⇒ 只需要重算窗口 + 如果本来就该在底部就重新贴底
    const ro = new ResizeObserver(() => {
      // ⚠️ 只做「吸底」/「更新在不在底部」，不调 `onScrollMove()`
      //    （读几何 + 写 spacer = 跟这个回调形成环，卡死过）
      if (pinnedToBottom) void snapToBottom();
      else syncAtBottom();
      if (DEBUG) debugInfo = snapshot();
    });
    ro.observe(el);

    return () => {
      el.removeEventListener("scroll", onScrollMove);
      for (const ev of ["wheel", "touchstart", "pointerdown", "keydown"]) {
        el.removeEventListener(ev, onUserInput);
      }
      ro.disconnect();
    };
  });

  // 初始：贴末尾（聊天默认停在最新）
  $effect(() => {
    if (!scrollEl) return;
    // ⚠️ 读 win 用 untrack（2026-10-29，同上面几处）：
    //    这个 effect 的依赖是 `messages.length`，`win.end === 0` 只是个守卫。
    //    直接读会让 `win` 成为依赖，然后下面又写 `win` ⇒ 读写同一块 state ⇒ 报错。
    const cur = untrack(() => win);
    if (cur.end === 0 && messages.length > 0) {
      const next = initialWindow(messages.length, windowOpts);
      win = next;
      applySpacers(next);
      void snapToBottom();
    }
  });
</script>

<div class="chat" bind:this={viewEl} data-testid="chat-view">
  <!--
    ⭐ **加载更老的遮罩** —— 盖住「插入内容 + 位置调整」那一下的跳变。

    ## 这一版改了形态（2026-11-08 煊定稿，见 `docs/design/feature/chat-scroll/v2-load-mask.html`）

    **一行横幅（32px）+ 下方渐变（52px）**，两者同色直接衔接、**无分隔线** ——
    横幅和渐变要连成一体，是从实到虚的过渡，不是两个拼起来的东西。

    ## 为什么放弃「加载无缝」

    位置补偿不可能做到 100% 准（没渲染的部分只有估算），
    而无缝要求它**像素级精确** —— 一像素不齐就白屏/跳/连环加载。
    **承认有缝**：露一条横幅，用户看得懂「在加载」，于是补偿差几十像素**被允许**。

    ⚠️ 但「两把尺子」仍然存在（补偿用估算 `AVG_ROW_H`、spacer 用实测高度），
       **只是被遮住了**。将来谁想改回无缝，**必须先把尺子统一**，
       否则 2026-11-08 那三个 bug 会原样回来。

    ## 定位：absolute 相对 `.msgs-wrap`（不是 `.chat`）

    `.chat` 是**滚动容器内部**的元素，在里面 absolute 会跟着内容滚走。
    `.msgs-wrap`（ChatPane 里）是 `position: relative` 且**不滚动**，
    所以 absolute 相对它 —— 贴在消息区顶部、**不随滚动移动**、**不占文档流**。

    ⚠️ 原来用 `sticky + 负边距`：那个**参与文档流**，高度会被 spacer 算进去。
       加渐变之后这个高度不可忽略，必须换掉（不然 spacer 会多算 84px）。
  -->
  {#if loadingOlder}
    <div class="loadmask" aria-live="polite">
      <div class="loadmask-bar">
        <span class="spin"></span>
        <span>{t().chat.loadingOlder}</span>
      </div>
      <!-- 渐变层：把「上面还在加载」这件事实化开，别硬切一刀 -->
      <div class="loadmask-fade"></div>
    </div>
  {/if}

  <!-- 上面 spacer：表示「还没渲染的那些」（估算高度，不追求精确） -->
  <div class="spacer" style="height:{topH}px" aria-hidden="true"></div>

  {#each visible as m, i (m.id)}
    {@const idx = win.start + i}
    {#if dayBreaks.has(idx)}
      <!-- ⭐ 每日分割线（煊定稿：左右横线 + 居中日期） -->
      <div class="daysep"><span>{dayLabel(dayBreaks.get(idx)!)}</span></div>
    {/if}
    <div class="row" data-mid={m.id}>
      <ChatMessageView message={m} {peerAvatar} />
    </div>
  {/each}

  <!-- 下面 spacer：末尾时必须是 0 -->
  <div class="spacer" style="height:{bottomH}px" aria-hidden="true"></div>

  {#if messages.length === 0}
    <p class="empty">{t().chat.empty}</p>
  {/if}

  {#if DEBUG}
    <!-- 🔍 `?vdebug=1` —— 虚拟列表的毛病全是「数字算错了」 -->
    <div class="vdebug">
      {#each Object.entries(debugInfo ?? snapshot()) as [k, v]}
        <div><span>{k}</span><b>{String(v)}</b></div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .chat {
    display: flex;
    flex-direction: column;
    /* ⚠️ 不用 gap —— 间距在每条上（spacer 计算才一致） */
  }

  .spacer {
    flex: 0 0 auto;
    pointer-events: none;
  }

  /* ── 加载更老的遮罩（贴消息区顶部，**不占文档流**）──
     ⚠️ `absolute` 相对 `.msgs-wrap`（ChatPane 里那个 position:relative 的 wrapper）。
        不能用 `sticky`：那个参与文档流，会把 84px 高度算进 spacer。
        也不能相对 `.chat`：那是滚动容器**内部**，会跟着内容滚走。
     ⚠️ `pointer-events: none` —— 遮罩只是视觉，别把底下的点击吞掉。 */
  .loadmask {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    z-index: 15;
    display: flex;
    flex-direction: column;
    pointer-events: none;
  }

  /* ① 横幅本体：标准一行，跟真实工具栏同高（32px）。
     ⚠️ **没有 border-bottom**（煊 2026-11-08 定）：它和下面的渐变要连成一体。
        加了分隔线视觉上就变成「两个东西」，去掉才是「一个从实到虚的过渡」。 */
  .loadmask-bar {
    height: 32px;
    flex: none;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--sp-2);
    background: var(--pane);
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  /* ② 渐变层：把「上面还在加载」化开，别硬切。
     ⚠️ 起始色**必须**和 `.loadmask-bar` 同色（都用 `--pane`）——
        差一个像素的色偏就会露出一条缝，比原来的边框还难看。
     ⚠️ 高度按**固定值**算（52px），不按行高算 —— 不引入行高不确定性。 */
  .loadmask-fade {
    height: 52px;
    flex: none;
    background: linear-gradient(to bottom, var(--pane) 0%, transparent 100%);
  }

  .loadmask .spin {
    width: 11px;
    height: 11px;
    border-radius: 50%;
    border: 1.5px solid var(--border-hi);
    border-top-color: var(--accent);
    animation: spin 0.7s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .row {
    padding-bottom: 16px;
  }

  /* ── 每日分割线（左右横线 + 居中日期）── */
  .daysep {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-3) 0 var(--sp-2);
  }
  .daysep::before,
  .daysep::after {
    content: "";
    flex: 1;
    height: 1px;
    background: var(--border-soft);
  }
  .daysep span {
    font-size: var(--fs-label);
    color: var(--text-5);
    letter-spacing: 0.3px;
    white-space: nowrap;
  }

  .empty {
    margin: 0;
    padding: var(--sp-6) var(--sp-4);
    text-align: center;
    color: var(--text-4);
    font-size: var(--fs-meta);
  }

  /* 🔍 调试面板
     ⚠️ 必须 `fixed`，不能 `sticky` —— sticky 仍然**占据文档流空间**，
        会把 view 的内容高度撑大（实测多出 220px），
        然后我会把它误当成「底部空白 bug」去查（真的查了）。 */
  .vdebug {
    position: fixed;
    right: var(--sp-4);
    bottom: var(--sp-4);
    padding: var(--sp-2) var(--sp-3);
    /* token-exempt: 半透明浮层底（要能透出下面的消息，token 是不透明的） */
    background: light-dark(rgba(255, 255, 255, 0.96), rgba(16, 16, 22, 0.96));
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    font-family: var(--mono);
    font-size: 10.5px;
    line-height: 1.5;
    color: var(--text-3);
    z-index: 30;
    pointer-events: none;
  }
  .vdebug div {
    display: flex;
    justify-content: space-between;
    gap: var(--sp-3);
  }
  .vdebug b {
    color: var(--accent);
    font-weight: 700;
  }
</style>
