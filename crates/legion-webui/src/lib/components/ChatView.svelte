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
  }: {
    messages: ChatMessage[];
    peerAvatar?: string;
    scrollEl?: HTMLElement | null;
    onLoadOlder?: () => Promise<{ inserted: number; anchorId: string; anchorTop: number } | null>;
    hasOlder?: boolean;
    dayLabel?: (key: string) => string;
  } = $props();

  /** 每条消息之间的间距（跟原 `.chat { gap }` 一致，现在算进每条的高度里） */
  const GAP = 16;
  /** 视口上下各多渲染多少像素 */
  const OVERSCAN = 300;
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
  let atBottom = $state(true);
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
            OVERSCAN,
            messages.length,
          );
    range = r;
    const sp = spacerHeights(offsets, r);
    topH = sp.top;
    bottomH = sp.bottom;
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

  // 消息变了 → 重算并渲染；本来就该在底部就顺带落位
  $effect(() => {
    // 主动读 messages.length / 内容，建立依赖
    void messages.length;
    void messages[messages.length - 1]?.id;

    render();
    if (pinnedToBottom) void snapToBottom();
    // 渲染完测量真实高度，回填（下一次偏移就准了）
    if (measure()) {
      render();
      // ⭐ 全部测量到了 ⇒ 预热完成，之后开始虚拟化
      if (!warmedUp && messages.length > 0 && heights.size >= messages.length) {
        warmedUp = true;
        // 预热完立刻重新按虚拟化渲染（此刻 offsets 已经全是真实高度）
        render();
        if (pinnedToBottom) void snapToBottom();
      }
    }
  });

  // 滚动 → 重渲染 + 触顶加载
  $effect(() => {
    const el = scrollEl;
    if (!el) return;

    const onScroll = () => {
      render();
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
    return () => {
      el.removeEventListener("scroll", onScroll);
      for (const ev of ["wheel", "touchstart", "pointerdown", "keydown"]) {
        el.removeEventListener(ev, onUserInput);
      }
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

  /** 「回到最底」—— **瞬移，不做动画**（煊 2026-10-28 定） */
  export function jumpToBottom() {
    pinnedToBottom = true;
    void snapToBottom();
  }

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

{#if scrollEl && !atBottom}
  <!-- ⭐ 回到最底：**瞬移**，不滚动画。位置在输入框上方，不压输入框 -->
  <button class="jumpdown" onclick={jumpToBottom} title={t().chat.jumpToLatest}>
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path
        d="M8 3.2 V12.4 M3.8 8.2 L8 12.4 L12.2 8.2"
        fill="none"
        stroke="currentColor"
        stroke-width="1.7"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </svg>
  </button>
{/if}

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
