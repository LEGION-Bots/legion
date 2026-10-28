<script lang="ts">
  /**
   * **聊消息流（虚拟列表）** —— 只渲染视口附近的几条。
   *
   * ## 为什么这么写（判据来自 `docs/design/feature/chat-scroll/v1`）
   *
   * | 判据 | 这里怎么落 |
   * |---|---|
   * | 虚拟化 | 500 条只渲染 ~20 个 DOM 节点 |
   * | 加载更老**位置不跳** | 补偿在 `render` **之前**做，量用 `offsets[n]` |
   * | 初始/回底**瞬移** | `scrollTop = scrollHeight` 直接赋值，不做动画 |
   * | 每日分割线 | 跨天插一条，**按本地时区**分组 |
   *
   * ## ⚠️ 三条实测踩过的坑（别再犯）
   *
   * 1. **补偿必须在 render 之前** —— 放在之后的话，那次 render 用的是旧
   *    `scrollTop` 对应的范围，补完就错位（实测偏 27px）。
   * 2. **补偿量用 `offsets[n]`**，不用 `scrollHeight` 差 —— 后者混着
   *    spacer + 估算误差（实测偏 26px）。
   * 3. **锚点记 id 不记元素引用** —— `innerHTML`/`{#each}` 重建会换掉节点；
   *    而且锚点要选**视口中心**那条（最上面那条会被虚拟化掉）。
   *
   * ## ⚠️ 为什么滚动容器从外面传（`scrollEl`）
   *
   * `.msgs` 那个容器身上还挂着 `streaming` 的让位内边距（给 STOP 按钮让位置）、
   * `data-testid` 等一堆东西。把它挪进这个组件＝要把那些也搬过来（且容易漏）。
   *
   * ⇒ **滚动容器留在 `ChatPane`，这个组件只负责「往里放哪几条」。**
   */
  import { tick } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";
  import { localDayKey } from "$lib/records/date";
  import {
    anchorDrift,
    buildOffsets,
    computeRange,
    distanceToBottom,
    estimateHeight,
    indexAt,
    isAtBottom,
    prependCompensation,
    spacerHeights,
  } from "$lib/chat/virtual";
  import ChatMessageView from "./ChatMessage.svelte";

  let {
    messages,
    peerAvatar = "AI",
    /**
     * 滚动容器（由 `ChatPane` 提供）—— 虚拟化要读它的 `scrollTop` / `clientHeight`。
     *
     * ⚠️ **不传 = 退化成全量渲染**（StateWall 那种小场景用不着虚拟化）。
     * 虚拟化是优化，不该是「不用就渲染不出来」。
     */
    scrollEl = null,
    /** 要更老的内容（滚到接近顶部时调用）。返回**插到开头的那几条** */
    onLoadOlder,
    /** 还有没有更老的（false 就不再触发） */
    hasOlder = false,
    /** 这一轮的日期文案（`{y}年{m}月{d}日`），由调用方从 `t()` 拿 */
    dayLabel = (key: string) => key,
    /**
     * ⭐ **会话身份**（`agent.id`）。
     *
     * 变了就**全部重置**：高度缓存、预热标记、吸底状态 + **瞬移到底**。
     *
     * ⚠️ 不重置的后果（煊实测报的第 3 个问题）：
     * 切走再切回来，`pinnedToBottom` 还留着上次的 `false`
     * ⇒ **停在上次滚到的位置**，而不是最新消息。
     * 切会话是「打开一段对话」，不是「恢复现场」—— 用户要看的是最新。
     *
     * ⚠️ 再加上高度缓存不重置，不同会话的消息 id 混在一起，
     * spacer 会算错（滚动条长度不对）。
     */
    resetKey = "",
    atBottom = $bindable(true),
    jumpToBottom = $bindable(() => {}),
  }: {
    messages: ChatMessage[];
    peerAvatar?: string;
    scrollEl?: HTMLElement | null;
    resetKey?: string;
    onLoadOlder?: () => Promise<{ inserted: number; anchorId: string; anchorTop: number } | null>;
    hasOlder?: boolean;
    dayLabel?: (key: string) => string;
    /**
     * 是不是在底部（`$bindable`）—— 父组件据此显示「回到最底」按钮。
     *
     * ⚠️ 按钮**必须在父组件渲染**：它要是待在 `overflow: auto` 的滚动容器里，
     * `position: absolute` 会跟着内容一起滚走（DOM 里有、屏幕上看不见）。
     */
    atBottom?: boolean;
    /**
     * 「回到最底」的实现（`$bindable`）—— 父组件的按钮调它。
     *
     * 为什么不干脆让父组件自己 `scrollTop = scrollHeight`：
     * 那样 `pinnedToBottom`（吸底状态）不更新，之后来新消息不会自动跟。
     */
    jumpToBottom?: () => void;
  } = $props();

  /** 每条消息之间的间距（跟原 `.chat { gap }` 一致，现在算进每条的高度里） */
  const GAP = 16;
  /**
   * ⭐ 视口上下的**冗余带**（overscan）。
   *
   * ## 为什么不能是固定 300px（第一版就是，被煊指出来了）
   *
   * 视口 666px 时，上下各只多渲染 300px —— **一滚就露白 / 内容突然跳出来**。
   * 虚拟列表的作用只是**避免性能问题**，不是为了「渲染得越少越好」。
   *
   * ## 取「一屏高」
   *
   * ```
   * ┌─ 冗余（一屏）─┐   ← 这里才被隐藏/刷新
   * ├── 聊天视口 ───┤   ← 用户实际看得到的
   * └─ 冗余（一屏）─┘   ← 这里才被隐藏/刷新
   * ```
   *
   * 视口能显示 n 条 ⇒ 总共渲染 ~3n 条。**滚动时几乎不可能撞到边界**，
   * 视觉上和「全渲染」没区别，但 DOM 只有 1/3（甚至更少）。
   *
   * ⇒ 这是虚拟列表的常规做法：**用一屏的冗余换「永不在滚动中重算」**。
   */
  const OVERSCAN_RATIO = 1.0;   // 冗余带 = 视口高度 × 这个系数

  /** 当前生效的 overscan（视口高度变了要跟着变） */
  let overscan = $state(300);
  /** 距顶多少像素触发「加载更老」 */
  const LOAD_THRESHOLD = 200;
  /** 距底多少像素以上才显示「回到最底」 */
  const JUMP_THRESHOLD = 200;

  /** 已测量的真实高度（id → 高度，**含 GAP**） */
  const heights = new Map<string, number>();

  /**
   * ⭐⭐ **校准系数** —— 用已测量的数据反推「估算偏了多少」。
   *
   * ## 为什么必须有
   *
   * 虚拟列表里**没渲染的部分**只能靠估算撑 spacer。
   * 估算偏低时，spacer 就是「虚矮」的 —— 后果：
   *
   * - 滚动条长度不对
   * - **「加载更老」的补偿量算不出来**（实测：插入内容实际 6000px，
   *   而 spacer 只涨 3960px ⇒ 锚点被甩出视口 2100px）
   *
   * ## 做法
   *
   * 每次测量到真实高度，就跟「当时的估算值」比一下，累计比例。
   * 之后所有未测量的估算都乘这个比例。
   *
   * ⚠️ 这是**单一全局比例**（不分 user/assistant）—— 够用，且不会因为
   * 某一种消息样本少而剧烈抖动。真不够再按 kind 分开。
   */
  // ⚠️ 必须是 `$state` —— 普通变量改了 `$derived` 追不到（calibFactor 会永远停在 1）
  let estSum = $state(0);
  let realSum = $state(0);

  /** 每条消息「估算时用的值」—— 算比例要用 */
  const estOf = new Map<string, number>();

  const calibFactor = $derived(estSum > 0 ? Math.max(0.5, Math.min(4, realSum / estSum)) : 1);

  let range = $state({ start: 0, end: 0 });
  let topH = $state(0);
  let bottomH = $state(0);

  let loadingOlder = false;

  /**
   * ⭐ 用户**一动手**就取消「吸底」。
   *
   * ⚠️ 不能靠 scroll 事件里判 `dist > 40` —— render 的吸底和判定
   * 注册在同一个事件上时，render 先跑会把 scrollTop 吸回去 ⇒ 永远不取消。
   * 判据：**「用户想不想看历史」看的是「有没有动手」，不是「位置在哪」**。
   */
  let pinnedToBottom = $state(true);

  let viewEl = $state<HTMLDivElement | null>(null);

  /**
   * ⭐⭐ **预热：首次渲染时把已加载的消息**全渲染一遍**测量真实高度。
   *
   * ## 为什么必须这么做
   *
   * 虚拟列表里没渲染的部分只能**估算**高度。而实际高度跟估算差得很远
   * （实测 assistant：估 79px、实际 150px+）。后果：
   *
   * - 滚动条长度不对
   * - **「加载更老」的补偿量算不出来** —— 实测锚点被甩出视口 2100px
   *
   * 试过「校准系数」（用已测量的比例去缩放估算），但样本太少时比例不准，
   * 而且 `$derived` 追普通变量有坑。**全量测量一次最直白、最可靠。**
   *
   * ## 代价
   *
   * 首屏多渲染 ~60 个节点（一次性）。**上限 `WARMUP_MAX`** ——
   * 超过就不预热（那说明数据量本来就大，宁可滚动条略不准也不能卡首屏）。
   */
  const WARMUP_MAX = 200;
  let warmedUp = $state(false);

  /**
   * 上一次的容器宽度 —— 用来检测「折行变了」。
   *
   * ⚠️ 高度缓存 `heights` 只在**宽度不变**时有效（高度 = f(宽, 内容)）。
   * 宽度一变全部作废，必须重新测量。
   */
  let lastWidth = 0;

  /** 估算参数（改字号/宽度要跟着调） */
  const EST = { charsPerLine: 40, lineHeight: 21, gap: GAP };

  /** 原始估算（**未校准**）—— 校准时要用它当基准 */
  function rawEstimate(m: ChatMessage): number {
    const len = m.kind === "user" ? m.text.length : 120;
    return estimateHeight(len, EST) + (m.kind === "user" ? 16 : 0);
  }

  function heightOf(m: ChatMessage): number {
    const measured = heights.get(m.id);
    if (measured !== undefined) return measured;
    const raw = rawEstimate(m);
    estOf.set(m.id, raw);
    // ⚠️ 乘校准系数 —— 不然 spacer 会「虚矮」，补偿量全错
    return raw * calibFactor;
  }

  const offsets = $derived(buildOffsets(messages.map(heightOf)));
  const totalH = $derived(offsets[offsets.length - 1] ?? 0);

  /** 跨天分割：哪几条前面要插分割线（按下标） */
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

  /** 按 id 找消息再算原始估算（`measure` 里用） */
  function rawEstimateById(id: string): number {
    const m = messages.find((x) => x.id === id);
    return m ? rawEstimate(m) : 0;
  }

  /**
   * ⭐ **等 DOM 更新后测量，并判定预热是否完成。**
   *
   * ⚠️ 必须 `await tick()`：`render()` 只改 `range`（`$state`），DOM 是下一帧才变的。
   * 同步测量量到的是**上一次**的元素，`heights.size` 永远追不上 `messages.length`
   * ⇒ 预热永远完不成（实测一直全量渲染 60 条）。
   *
   * 抽成函数是因为**两个地方都要用**：
   * - 消息列表变了
   * - 容器宽度变了（高度全部作废，要重新预热）
   */
  async function measureAndWarm() {
    await tick();
    if (!measure()) return;
    render();
    await tick();
    if (!warmedUp && messages.length > 0 && heights.size >= messages.length) {
      warmedUp = true;
      render();
      if (pinnedToBottom) void snapToBottom();
    }
  }

  function measure() {
    if (!viewEl) return;
    let changed = false;
    for (const el of viewEl.querySelectorAll<HTMLElement>("[data-mid]")) {
      const id = el.dataset.mid;
      if (!id) continue;
      const h = el.getBoundingClientRect().height + GAP;
      const old = heights.get(id);
      if (old === undefined || Math.abs(old - h) > 1) {
        // 第一次测量：把「当时的估算」记进校准样本
        // （已经量过的就不重复计，否则同一批数据被反复加权）
        if (old === undefined) {
          const est = estOf.get(id) ?? rawEstimateById(id);
          if (est > 0) {
            estSum += est;
            realSum += h;
          }
        }
        heights.set(id, h);
        changed = true;
      }
    }
    return changed;
  }

  function render() {
    if (!scrollEl) {
      // 没有滚动容器 ⇒ 全量渲染（退化成普通列表）
      range = { start: 0, end: messages.length };
      topH = 0;
      bottomH = 0;
      atBottom = true;
      return;
    }
    // ⚠️ 未预热 ⇒ 全渲染（测量真实高度），预热过才虚拟化
    const r =
      !warmedUp && messages.length <= WARMUP_MAX
        ? { start: 0, end: messages.length }
        : computeRange(
            offsets,
            scrollEl.scrollTop,
            scrollEl.clientHeight,
            overscan,
            messages.length,
          );
    range = r;
    const sp = spacerHeights(offsets, r);
    topH = sp.top;
    bottomH = sp.bottom;
  }

  /**
   * ⭐ **单独更新「是不是在底部」**。
   *
   * ⚠️ 为什么不塞在 `render()` 里：`render()` 可能因为「渲染区间没变」而**什么都不做**
   *    （虚拟列表的常规优化），但滚动位置变了 ⇒ `atBottom` 必须跟着变。
   *    塞在一起会漏更新 —— 现象就是**滚上去之后「回到最底」按钮不出来**
   *    （煊实测报的第 2 个问题）。
   */
  function syncAtBottom() {
    if (!scrollEl) {
      atBottom = true;
      return;
    }
    atBottom = isAtBottom(scrollEl.scrollTop, scrollEl.scrollHeight, scrollEl.clientHeight);
  }

  /**
   * 把视口**瞬移**到底 —— 不做动画（煊 2026-10-28 定）。
   *
   * ⚠️⚠️ **必须 `await tick()` 等 DOM 更新**。
   *
   * 踩过的坑：`render()` 只是改了 `range`（`$state`），**DOM 还没变** ——
   * 这时读 `scrollHeight` 拿到的是**旧的**（只含上一次渲染的几条）。
   * 设了 `scrollTop = 旧 scrollHeight` ⇒ 停在半路（实测 `distToBottom: 3405`）。
   *
   * 顺序：设 range → 等 DOM → 量新高度 → 落位 → 再等 → 再落位
   * （第二次是因为测量回填会改估算高度）。
   */
  async function snapToBottom() {
    if (!scrollEl) return;

    // ⭐ ① **先同步落位** —— 用当前（可能还不准的）scrollHeight 直接设。
    //    判据：用户点「回到最底」的意图是「我要看最新的」，
    //    **第一帧就该到底**，不能等 tick。哪怕后面还要精修。
    scrollEl.scrollTop = scrollEl.scrollHeight;

    // ② 等 DOM 更新（render 改了 range，DOM 还没变）→ 再精修
    render();
    await tick();
    scrollEl.scrollTop = scrollEl.scrollHeight;

    // ③ 测量回填会改估算高度 → 最后一次修正
    render();
    await tick();
    scrollEl.scrollTop = scrollEl.scrollHeight;
    render();
  }

  /**
   * ⭐ **换会话就全部重置 + 瞬移到底**。
   *
   * 判据：**切会话是「打开一段对话」，不是「恢复现场」**——
   * 用户想看的是最新消息，不是上次滚到的位置。
   */
  let lastResetKey = "";
  $effect(() => {
    const key = resetKey;
    if (key === lastResetKey) return;
    lastResetKey = key;

    // 清掉上一个会话的所有缓存 —— 不清会让 spacer 算错
    heights.clear();
    estOf.clear();
    estSum = 0;
    realSum = 0;
    warmedUp = false;

    // 重新吸底（切过去要看最新）
    pinnedToBottom = true;
    void snapToBottom();
  });

  // 消息变了 → 重算并渲染；本来就该在底部就顺带落位
  $effect(() => {
    // 主动读 messages.length / 内容，建立依赖
    void messages.length;
    void messages[messages.length - 1]?.id;

    render();
    if (pinnedToBottom) void snapToBottom();
    void measureAndWarm();
  });

  // 滚动 → 重渲染 + 触顶加载
  $effect(() => {
    const el = scrollEl;
    if (!el) return;

    const onScroll = () => {
      render();
      // ⭐ 滚动后**单独**更新「在不在底部」—— render 可能提前返回
      syncAtBottom();
      if (
        hasOlder &&
        !loadingOlder &&
        onLoadOlder &&
        el.scrollTop < LOAD_THRESHOLD &&
        pinnedToBottom === false // 只有用户动手后才可能不是 pinned
      ) {
        void doLoadOlder();
      }
    };
    // ⭐ 用户一动手就取消吸底
    const onUserInput = () => {
      pinnedToBottom = false;
    };

    el.addEventListener("scroll", onScroll, { passive: true });
    for (const ev of ["wheel", "touchstart", "pointerdown", "keydown"]) {
      el.addEventListener(ev, onUserInput, { passive: true });
    }

    // ⭐ 冗余带跟着视口高度走（窗口拉伸 / 面板展开收起都要重算）
    const ro = new ResizeObserver(() => {
      overscan = Math.round(el.clientHeight * OVERSCAN_RATIO);

      // ⚠️⚠️ **宽度变了必须清高度缓存**。
      //
      // 踩过的坑（煊最大化窗口时打脸）：
      // 消息高度**取决于折行**，折行取决于宽度。窗口拉宽 ⇒ 每条都变矮，
      // 但 `heights` 里存的还是旧宽度下量的值 ⇒ `offsets` 总高偏大
      // ⇒ **底部 spacer 多撑出一大块空白**（红色框那个）。
      //
      // ⇒ 宽度变了就当「没测量过」，重新预热一遍。
      const w = el.clientWidth;
      if (lastWidth !== 0 && Math.abs(w - lastWidth) > 1) {
        heights.clear();
        estOf.clear();
        estSum = 0;
        realSum = 0;
        warmedUp = false;
      }
      lastWidth = w;

      render();
      // 宽度变了 ⇒ 刚清空了缓存 ⇒ 重新测量预热（否则 spacer 全是估算）
      void measureAndWarm();
    });
    ro.observe(el);
    overscan = Math.round(el.clientHeight * OVERSCAN_RATIO);
    lastWidth = el.clientWidth;

    return () => {
      el.removeEventListener("scroll", onScroll);
      for (const ev of ["wheel", "touchstart", "pointerdown", "keydown"]) {
        el.removeEventListener(ev, onUserInput);
      }
      ro.disconnect();
    };
  });

  /**
   * ⭐⭐ 加载更老 —— **位置补偿是这里最难的**
   *
   * 顺序必须是：**补偿 → render**（不能反过来）。
   */
  async function doLoadOlder() {
    if (!scrollEl || !onLoadOlder || loadingOlder) return;
    loadingOlder = true;
    try {
      // ⭐ ① 记锚点（**id + 它的 index + 视口里的位置**）
      //
      // ⚠️ 为什么要记 **index**：加载后用它从**新的 offsets** 反推 scrollTop。
      //    这样「插入部分有多高」这个估算误差**会自己抵消** ——
      //    因为 scrollTop 和 offsets[newIndex] 用的是同一套 offsets。
      const anchor = pickCenterAnchor();
      if (!anchor) return;

      // ⚠️ 加载**之前**记总高（DOM 更新后跟它比，差值就是插入的真实高度）
      const hBefore = scrollEl.scrollHeight;

      const res = await onLoadOlder();
      if (!res || res.inserted <= 0) return;

      // ② 等 prop 更新（否则 `messages` 还是旧的）
      await tick();
      render();
      await tick();

      // ③ ⭐⭐ **位置补偿：用浏览器算的真实高度差**
      //
      //    试过三种，只有这个稳：
      //
      //    | 做法 | 结果 |
      //    |---|---|
      //    | `scrollTop += offsets[inserted]` | ❌ 依赖「插入部分总高」的**估算**，锚点被甩出视口 1400px |
      //    | 按锚点新 index 反推 `offsets[newIndex] - anchor.top` | ❌ 同上，估算误差没抵消掉 |
      //    | **`scrollTop += (新 scrollHeight - 旧 scrollHeight)`** | ✅ 高度是浏览器算的 |
      //
      //    ⚠️ 前提是**在 DOM 更新之后**量（上面那两个 `tick` 就是干这个的）。
      const dh = scrollEl.scrollHeight - hBefore;
      if (dh > 0) scrollEl.scrollTop += dh;
      render();
      await tick();

      // ④ 精补：测量回填会再改高度 ⇒ 量锚点实际位置补差
      const box = scrollEl.getBoundingClientRect();
      for (let i = 0; i < 2; i++) {
        const el = viewEl?.querySelector<HTMLElement>(`[data-mid="${anchor.id}"]`);
        if (!el) break;
        const drift = anchorDrift(anchor.top, el.getBoundingClientRect().top - box.top);
        if (Math.abs(drift) < 1) break;
        scrollEl.scrollTop += drift;
        render();
        await tick();
      }
      render();
    } finally {
      loadingOlder = false;
    }
  }

  /**
   * 挑一个**视口中心附近**的已渲染元素当锚点。
   *
   * @returns id + 它相对滚动容器顶边的位置
   */
  function pickCenterAnchor(): { id: string; top: number; index: number } | null {
    if (!scrollEl || !viewEl) return null;
    const box = scrollEl.getBoundingClientRect();
    const midY = box.top + box.height / 2;
    for (const el of viewEl.querySelectorAll<HTMLElement>("[data-mid]")) {
      const r = el.getBoundingClientRect();
      if (r.top <= midY && r.bottom >= midY) {
        const id = el.dataset.mid ?? "";
        const index = messages.findIndex((m) => m.id === id);
        if (index < 0) continue;
        return { id, top: r.top - box.top, index };
      }
    }
    // 退路：第一条渲染元素
    const first = viewEl.querySelector<HTMLElement>("[data-mid]");
    if (!first) return null;
    const id = first.dataset.mid ?? "";
    const index = messages.findIndex((m) => m.id === id);
    if (index < 0) return null;
    return { id, top: first.getBoundingClientRect().top - box.top, index };
  }

  /**
   * 「回到最底」—— **瞬移，不做动画**（煊 2026-10-28 定）。
   *
   * ⚠️ 通过 `$bindable` 交给父组件 —— 因为**按钮要在父组件渲染**
   * （它不能待在滚动容器里，否则 `position: absolute` 会跟着内容滚走）。
   */
  function doJumpToBottom() {
    pinnedToBottom = true;
    void snapToBottom();
  }

  // 把实现挂到 bindable prop 上（父组件拿到的是这个函数）
  $effect(() => {
    jumpToBottom = doJumpToBottom;
  });

  const visible = $derived(messages.slice(range.start, range.end));
</script>

<div class="chat" bind:this={viewEl} data-testid="chat-view">
  <!-- 上方 spacer：撑出「还没渲染的那些」的高度 -->
  <div class="spacer" style="height:{topH}px" aria-hidden="true"></div>

  {#each visible as m, i (m.id)}
    {@const idx = range.start + i}
    {#if dayBreaks.has(idx)}
      <!-- ⭐ 每日分割线（煊定稿：左右横线 + 居中日期） -->
      <div class="daysep"><span>{dayLabel(dayBreaks.get(idx)!)}</span></div>
    {/if}
    <div class="row" data-mid={m.id}>
      <ChatMessageView message={m} {peerAvatar} />
    </div>
  {/each}

  <!-- 下方 spacer -->
  <div class="spacer" style="height:{bottomH}px" aria-hidden="true"></div>

  {#if messages.length === 0}
    <p class="empty">{t().chat.empty}</p>
  {/if}
</div>

<!-- ⚠️ 「回到最底」按钮**不在这里** —— 它挪到 `ChatPane` 了。
     原因：`position: absolute` 在 `overflow: auto` 的滚动容器里会
     **跟着内容一起滚走**（实测：DOM 里有、截图里看不见）。
     判据：**浮层不能挂在会滚的容器里。** -->

<style>
  .chat {
    display: flex;
    flex-direction: column;
    /* ⚠️ 不用 gap —— 间距算进每条的高度里（spacer 计算才能一致） */
  }

  .spacer {
    flex: 0 0 auto;
    /* 只占位，不接收事件 */
    pointer-events: none;
  }

  .row {
    /* ⚠️ 间距在这里（不是容器 gap）—— 测量高度时把它算进去 */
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

  /* ── 回到最底 ── */
  .jumpdown {
    /* ⚠️ 挂在滚动容器**外面**（ChatPane 的 .msgs 是 position:static），
       所以要 absolute 到聊天面板上 —— 由 ChatPane 提供定位上下文。 */
    position: absolute;
    right: var(--sp-4);
    /* 输入框高度 + 间距（不能压输入框 —— 点了会误触） */
    bottom: 74px;
    z-index: 20;
    width: 34px;
    height: 34px;
    border-radius: 50%;
    border: 1px solid var(--border);
    background: var(--pane-2);
    color: var(--text-2);
    box-shadow: var(--shadow-pop);
    cursor: pointer;
    display: grid;
    place-items: center;
  }
  .jumpdown:hover {
    background: var(--hover);
    color: var(--text-1);
  }
  .jumpdown svg {
    width: 15px;
    height: 15px;
  }
</style>
