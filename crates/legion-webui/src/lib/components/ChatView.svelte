<script lang="ts">
  /**
   * ⭐⭐ **消息区：全量渲染，不虚拟化**（2026-11-08 重构，煊拍板）
   *
   * # 为什么把虚拟列表整个砍了
   *
   * 一句话：**它带来的 bug 比它省下的开销贵得多。**
   *
   * ## 实测（t1 的**真实**对话，从 `~/.legion/legion.db` 导出，不是编的）
   *
   * | 轮数 | 渲染单元 | DOM 节点 | 内容高度 | 内存 | 滚动 p50 / p99 | 长帧 |
   * |---|---|---|---|---|---|---|
   * | 30 轮（产品默认） | 66 | 8,512 | 85,786px | — | 17 / **18 ms** | **0** |
   * | 80 轮（上限） | 175 | 26,218 | 249,368px | 152 MB | 17 / **18 ms** | **0** |
   *
   * ⇒ **全渲染稳定 60fps，一个长帧都没有。**
   *
   * ## 而虚拟列表付出了什么
   *
   * 已验证的 bug（全是「补丁超两轮」那一类）：
   *
   * | issue | 病 |
   * |---|---|
   * | #160 | 跨边界闪烁（两把尺子：补偿用估算、spacer 用实测） |
   * | #244 | 连环加载刷到最旧 / 补偿不足留空白 / 滚回底部不恢复吸底 |
   * | #250 | 吸底把视口锁死，用户在底部 200px 内滚不出去 |
   * | — | 滚到顶加载时「疯狂往上滚动」（滚 120px，实际跳 1527px） |
   *
   * 根子都是同一件事：**窗口移动时 `topSpacer` 的变化，和「渲染内容变多」
   * 是此消彼长的，而补偿逻辑分不清这两种变化。**
   *
   * 砍掉窗口 ⇒ 这个矛盾**不存在了**，那些 bug 不是被修好，是**失去存在的土壤**。
   *
   * ⭐ 判据：**复杂不是需求本身要求的，是挑了最贵的那档组合。**
   * 用户要的是「消息攒多了不爆」，不是「无缝」。无缝是我们自己加的。
   *
   * # 现在的行为（微信方案）
   *
   * - 切 agent ⇒ 重新加载最近 N 轮（**由 `App.svelte` 的 `limit` 控制**，不归这里管）
   *   ⇒ 等于做了一次重置，旧消息不会赖在 DOM 里
   * - 滚到顶 ⇒ 增量加载更老的一批（`onLoadOlder`）
   * - 全部真 DOM，**不估算、不补偿窗口、不做 spacer**
   *
   * # ⚠️ 三条守住就不容易退回去的纪律
   *
   * 1. **不要加回 spacer / 窗口** —— 见上，那是 bug 的产地
   * 2. **加载更老的补偿必须用真实 `scrollHeight` 差额** —— 全 DOM 时它是精确的，
   *    这就是过去「两把尺子」问题的解药
   * 3. **滚动容器必须 `overflow-anchor: none`** —— 见 `ChatPane.svelte` 的 `.msgs`，
   *    否则 Chromium 会自动 anchor，再叠我们的补偿 = **双重补偿 ⇒ 跳**
   */
  import { tick, untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { turnIdOf, isStreaming } from "$lib/chat/reducer";
  import { noteStreaming, type StreamBaseline } from "$lib/chat/stream-edge";
  import { scrollDiag, type ScrollSnapshot } from "$lib/chat/scroll-diag";
  import type { ChatMessage } from "$lib/chat/reducer";
  import { dayBreakIndices } from "$lib/records/date";
  import ChatMessageView from "./ChatMessage.svelte";
  import { getTtsModeStore } from "$lib/chat/tts-mode.svelte";
  import { planSpeak } from "$lib/chat/tts-plan";
  import { speakNow } from "$lib/chat/tts-speak";
  import { extractReportText } from "$lib/chat/turn-footer";

  let {
    messages,
    peerAvatar = "AI",
    peerAvatarSpec,
    /**
     * 滚动容器（由 `ChatPane` 提供）。
     *
     * ⚠️ 不传 = 也能渲染，只是没有吸底/加载更老（`StateWall` 那种小场景）。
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
    /**
     * ⭐⭐ `messages` 这份数据**属于谁**（`chat.agentId`）—— 流式边沿的归属闸门。
     *
     * ## 为什么需要（2026-12-11 煊真机，同一天 #717 换个形状又回来一次）
     *
     * 「当前会话」有**两个事实源**，而它们**不是同一帧更新**的：
     *
     * | 值 | 谁写 | 何时 | 决定 |
     * |---|---|---|---|
     * | `resetKey` | `selectAgent()` / 自动选中 | 同步，点下去就变 | 切会话 effect、诊断 `key` |
     * | 本 prop | `loadMessages()`（`async`） | **晚一帧** | `messages` 里是谁的话 |
     *
     * 切人那一帧：`resetKey` 已经是新的了，`messages` 还是旧会话的。
     * 那一刻「在不在流」量到的是**上一个人**的状态 —— 拿它写进新会话的流式基线，
     * 下一帧真数据一到就是一条**假边沿** ⇒ `snapToTurnStart()` 把视口顶走。
     *
     * ⚠️ 缺省（`undefined`）= **调用方保证 `resetKey` 就是 `messages` 的归属**（两者同源）。
     * 真链路是 `ChatPane` 传下来的；`StateWall` / probe 那些单会话小场景不传也对，
     * 它们根本没有「两个源」这个前提。**多会话、会切人的地方必须传**。
     */
    messagesOwner,
    /** 是不是在底部（`$bindable`）—— 父组件据此显示「回到最底」按钮 */
    atBottom = $bindable(true),
    /** 「回到最底」的实现（`$bindable`）—— 在父组件调用 */
    jumpToBottom = $bindable(() => {}),
    /**
     * 查「这一轮开始于什么时候」（`performance.now()` 基准）。
     *
     * ⭐ 由 `App` 从 store 传下来（`chat.turnStartOf`），给 `<ElapsedTicker>`
     * 算执行中的耗时。`undefined` = 拿不到（老消息 / 中途重连）⇒ 不显示。
     *
     * ⚠️ 走 props 而不是让组件自己 import store：store 是**工厂**
     * （`createChatStore`），没有模块级单例；而且传进来更好测。
     */
    turnStartOf,
    /**
     * 点「继续」—— 交给 `ChatPane`（它才知道当前 agentId 和 chat store）。
     *
     * ⚠️ `ChatView` 只是列表，它**不该知道**「继续」要发什么、
     *    发给谁。这里只负责把「哪条消息」报上去。
     *
     * @returns `false` = 父层拒绝了（拿不到 agentId）
     */
    onContinue,
    onAskChoice,
  }: {
    messages: ChatMessage[];
    peerAvatar?: string;
    peerAvatarSpec?: import("$lib/ipc/contract").AvatarSpec;
    scrollEl?: HTMLElement | null;
    onLoadOlder?: () => Promise<{ inserted: number } | null>;
    hasOlder?: boolean;
    dayLabel?: (key: string) => string;
    resetKey?: string;
    messagesOwner?: string;
    atBottom?: boolean;
    jumpToBottom?: () => void;
    turnStartOf?: (turnId: string) => number | undefined;
    onContinue?: (m: ChatMessage) => boolean;
    /**
     * ⭐ 点选项 ⇒ 发一条用户消息（#157）。
     *
     * 不传 = 选项按钮在、但点了没反应（笔记等场景）。
     */
    onAskChoice?: (text: string) => void;
  } = $props();

  /** 距顶多少像素触发「加载更老」 */
  const LOAD_THRESHOLD = 200;
  /**
   * 距底多少像素以上才显示「回到最底」。
   *
   * ⚠️ **它是给人眼的容差（按钮不必频繁闪），不是给「意图」的。**
   *    判断「用户是不是真到底了」必须另用 `BOTTOM_EPS` —— 混用会让用户滚不出去。
   */
  const JUMP_THRESHOLD = 200;
  /**
   * 距底多少像素算「**真的**到底」—— 用于**恢复吸底**。
   *
   * ## 为什么不能用 `JUMP_THRESHOLD`（2026-11-08 真机踩过）
   *
   * | 常量 | 语义 | 谁用 |
   * |---|---|---|
   * | `JUMP_THRESHOLD` 200px | 「够不够近，可以不显示 [↓]」 | **UI 显隐** |
   * | `BOTTOM_EPS` 8px | 「用户是不是**真**到底了」 | **恢复吸底** |
   *
   * 混用的后果（真机上就是这个病）：
   *
   * ```text
   * 用户滚轮往上滚 100px
   *   → wheel  ⇒ pinned = false        ← 用户表达了「我想往上看」
   *   → scroll ⇒ 距底 100px < 200px    ← 但还在「容差」内
   *            ⇒ 恢复逻辑把 pinned 设回 true
   *            ⇒ 流式一推 ⇒ 拉回底部
   * ⇒ 底部 200px 内**滚不出去**，只能拖滚动条（一次位移够大才能逃逸）
   * ```
   *
   * 判据：**「恢复吸底」看的是用户真的到底了，不是「还在容差范围内」。**
   * 容差是给人眼的（按钮不必闪烁），不是给意图的。
   */
  const BOTTOM_EPS = 8;

  /**
   * 正在加载更老的内容（**驱动遮罩显示**）。
   *
   * ⚠️ 必须是 `$state` —— 第一版写成了普通 `let`，模板里的 `{#if loadingOlder}`
   * 永远不更新 ⇒ **遮罩从来不显示**（实测 `maskVisible` 一直 false，
   * 但数据其实加载成功了）。这个坑在虚拟列表时代踩过一次，别再踩。
   */
  let loadingOlder = $state(false);

  /**
   * 吸底：新内容来了自动跟到最底。
   *
   * ⚠️ 它是个**双向开关**，不是单向锁：
   * 用户一动手（wheel / touch / 键盘）就 `false`，
   * 用户自己滚回**真底部**就 `true`。少了后半程 = 「必须点 [↓] 才跟底」。
   */
  let pinnedToBottom = $state(true);

  /** 内容容器（`.chat`）—— 用来监听「内容长高了」，见下面的 ResizeObserver */
  let contentEl = $state<HTMLElement | null>(null);

  /** 跨天分割：哪几条前面要插分割线（判据在 `records/date.ts`，可单测） */
  const dayBreaks = $derived(dayBreakIndices(messages));

  // ══════════════════════════════════════════════════════════════
  //  朗读（#1509）——「消息 done 的那一刻」自动念
  // ══════════════════════════════════════════════════════════════

  /** 全局三态 store（跟主题同款：模块级单例；每条消息 footer 上的按钮只是它的展示） */
  const ttsMode = getTtsModeStore();

  /**
   * 上一帧「还在 streaming」的 assistant 消息 id。
   *
   * ⚠️ 判据是**跃迁**（streaming → done），不是「现在是 done」：
   *    挂载时就已经 done 的历史消息、切会话后载入的历史消息**绝不能念**。
   *    煊 2026-12-14：「一定要用户在场在这个聊天里。不然不念不处理。
   *    简单的讲就是没渲染就不处理。」
   *    ⇒ 触发点就放在**被挂载着的 `ChatView`** 里（`App` 切到平台模块会销毁 `ChatPane`）；
   *    再加一道 `document.visibilityState`（窗口在后台也不念）。
   */
  let ttsPrevStreaming = new Set<string>();
  /** 上一帧这份 `messages` 属于谁（切会话那一帧不该被当成「刚结束」） */
  let ttsPrevOwner = "";

  $effect(() => {
    const owner = messagesOwner ?? resetKey;
    const streamingNow = new Set<string>();
    for (const m of messages) {
      if (m.kind === "assistant" && m.status === "streaming") streamingNow.add(m.id);
    }
    const prev = ttsPrevStreaming;
    const prevOwner = ttsPrevOwner;
    ttsPrevStreaming = streamingNow;
    ttsPrevOwner = owner;

    // 切会话 / 首帧 —— 这不是「刚刚结束」，不念
    if (owner !== prevOwner) return;

    for (const m of messages) {
      if (m.kind !== "assistant" || m.status !== "done") continue;
      if (!prev.has(m.id)) continue; // 上一帧还在 streaming ⇒ 这一帧刚变成 done

      // 用户在场：窗口在后台 / 最小化时不念（煊：不念不处理）
      if (typeof document !== "undefined" && document.visibilityState !== "visible") continue;

      const plan = planSpeak(extractReportText(m), ttsMode.mode);
      void speakNow(plan, owner);
    }
  });

  /** 距底多少像素（滚到底时是 0） */
  function distanceToBottom(): number {
    if (!scrollEl) return 0;
    return scrollEl.scrollHeight - scrollEl.scrollTop - scrollEl.clientHeight;
  }

  /**
   * 切会话落位诊断：抓一条完整现场（只读，不改行为）。
   *
   * ⚠️ 全程 `untrack` —— 这个快照会在多个 `$effect` 里调，
   *    若读 `messages` / `pinnedToBottom` 建了依赖，会把观测代码变成效应的触发源，
   *    既改变时序又可能自锁。日志绝不能污染被测物。
   */
  function diagSnap(overrides?: Partial<ScrollSnapshot>): ScrollSnapshot {
    return untrack(() => {
      const el = scrollEl;
      return {
        key: resetKey,
        // 缺省 = 同源（见 props 上 `messagesOwner` 的注释）
        owner: messagesOwner ?? resetKey,
        msgs: messages.length,
        streaming: isStreaming(messages),
        pinned: pinnedToBottom,
        gap: el ? Math.round(el.scrollHeight - el.scrollTop - el.clientHeight) : -1,
        top: el ? Math.round(el.scrollTop) : -1,
        height: el ? Math.round(el.scrollHeight) : -1,
        view: el ? Math.round(el.clientHeight) : -1,
        ...overrides,
      };
    });
  }

  /** 更新「在不在底部」（给父组件的 [↓] 按钮用） */
  function syncAtBottom() {
    atBottom = !scrollEl || distanceToBottom() <= JUMP_THRESHOLD;
  }

  /** 上一次看到的 `scrollTop` —— 用来区分「用户滚动」和「内容变高」 */
  let lastScrollTop = 0;

  /**
   * **瞬移到底** —— 不做动画（煊 2026-10-28 定）。
   *
   * 判据：**「滚」是给用户看的过程，「跳」是状态切换。**
   * 打开会话 / 点回底 / 切会话，全是状态切换，直接落位。
   *
   * ⚠️ 宁可**多落一次**（`tick` 前后各一次），也不做平滑动画：
   *    全量渲染时内容高度在同一帧里就定了，两次赋值很便宜；
   *    而漏掉一次 = 用户看到「差一点没到底」。
   *
   * ## ⭐⭐ 每次写完都要同步 `lastScrollTop`（2026-11-14 真机 bug）
   *
   * ## 病
   *
   * **「切 agent 后滚不到底，mermaid 图把内容撑下去」**。实测时序：
   *
   * ```text
   * t=16~68ms   snapToBottom 写了 10 次 scrollTop（写 scrollHeight=719，被钳到 401）
   * t=1471ms    scroll 事件才派发 ← 浏览器延迟了 1.4 秒！
   *             此时 mermaid 已渲染 2/3 张图，scrollHeight 涨到 1239
   *             ⇒ onScroll 看到 dist=520px
   * t≈1500ms    第 3 张图渲染，内容再涨到 1711
   * ```
   *
   * `onScroll` 的判据是「`scrollTop` 变了 = 用户真的滚了」：
   *
   * ```js
   * const userScrolled = st !== lastScrollTop;
   * if (userScrolled) pinnedToBottom = dist <= BOTTOM_EPS;
   * ```
   *
   * 那个**延迟 1.4 秒的 scroll 事件**是我们自己写 `scrollTop` 引起的，
   * 但 `lastScrollTop` 还停在旧值 ⇒ 被当成「用户滚了」⇒
   * `dist=520 > 8` ⇒ **`pinnedToBottom = false`** ⇒ 后续内容长高时
   * `roContent` 走 else 分支，**永远不跟底**。
   *
   * 结论：停在 401px，距底 992px，用户得自己拖到底。
   *
   * ## 为什么以前没露出来
   *
   * 以前消息是**同步渲染**的 —— 内容高度在 scroll 事件派发前就定死了，
   * 事件晚到也不影响 `dist`。mermaid 是**异步渲染**（动态 import + 布局），
   * 把这个潜伏的竞态暴露了出来。
   *
   * ## 修法
   *
   * 程序写完 `scrollTop` 立刻把 `lastScrollTop` 对齐 —— 这样延迟的 scroll
   * 事件到来时 `st === lastScrollTop` ⇒ `userScrolled=false` ⇒
   * **不动 `pinnedToBottom`**，保持吸底。
   *
   * ⚠️ 必须**读回实际值**（`scrollEl.scrollTop`），不能直接赋值 `scrollHeight` ——
   *    浏览器会把写入**钳到最大可滚值**，写 719 实际是 401。
   *
   * ⚠️ 两次写入后**都要同步**，不能只在函数末尾同步一次：
   *    `await tick()` 期间可能已经过了一个渲染步，scroll 事件会在
   *    第一次写之后、末尾赋值之前派发。
   */
  async function snapToBottom() {
    if (!scrollEl) return;
    scrollEl.scrollTop = scrollEl.scrollHeight;
    lastScrollTop = scrollEl.scrollTop;
    await tick();
    scrollEl.scrollTop = scrollEl.scrollHeight;
    lastScrollTop = scrollEl.scrollTop;
    syncAtBottom();
  }

  /**
   * ⭐⭐ **本轮的用户消息 id** —— 从末尾往前找最近的一条 `user`。
   *
   * ## 为什么是「往前找」而不是「取 turn 起点」
   *
   * 一个 turn 可能被插嘴切成多段（`t1` / `t1#s1` / `t1#s2`，见 `turnIdOf`）。
   * 插嘴时序列长这样：
   *
   * ```text
   * user u1
   * assistant t1      ← 第一段
   * user u2           ← 插嘴
   * assistant t1#s1   ← 第二段
   * ```
   *
   * 这时候「最靠近末尾的那条 user」就是 `u2` —— 正是触发**最后一段**的那条，
   * 也就是用户看完总结后最想从它开始重看的那条。
   *
   * 若按 turnId 去追第一条 user，会退到 `u1`，把整段插嘴历史都带出来。
   */
  function findTurnUserMid(): string | null {
    for (let i = messages.length - 1; i >= 0; i--) {
      if (messages[i].kind === "user") return messages[i].id;
    }
    return null;
  }

  /**
   * ⭐⭐ **把本轮的用户消息钉到视口顶部**（turn 结束时用）。
   *
   * ## 为什么要这个
   *
   * agent 的总结动辄几十行（带结论 / 前提 / 耗时表）。流式时一路跟底，
   * 输出完就**停在最后一行** —— 用户看到的是后半个总结，得自己往上拖，
   * 还经常拖过头把上一轮也带出来。
   *
   * ⇒ 滚到「本轮用户消息」的顶部：提问在最上面，总结从它下面完整展开。
   *
   * ## 三道闸门（少一道都会变得难用）
   *
   * 1. **内容够不够一屏** —— 不够就别滚。滚了也会被浏览器夹回底部，
   *    白跳一下；而且会出现「内容挤在顶部、下面一大片空白」。
   * 2. **已经在顶部了** —— 别动（阈值 2px，避免无谓的写入）。
   * 3. **用户自己滑过** —— 这道闸门不在函数里，在调用点（看 `pinnedToBottom`）。
   *    用户正在往上翻历史，turn 结束突然把他拽回去是灾难。
   *
   * ## 为什么不直接写 `el.scrollTop`
   *
   * 用 `scrollTop += (elTop - box)` —— 跟 `restoreAnchor()` 同一套算法。
   * 直接赋 `offsetTop` 会被最近的 positioned 祖先影响（`.chat` / 内层 wrapper
   * 都可能是），而 `getBoundingClientRect()` 差值**跟 DOM 层级无关**。
   *
   * ⚠️ 副作用：这次写入会触发 `scroll` 事件 ⇒ 若高度接近顶部，可能顺带触发
   *    `doLoadOlder()` 加载更老一批。这本身是合理行为（用户确实滚到顶了），
   *    但要知道它会发生。
   */
  async function snapToTurnStart() {
    if (!scrollEl) return;
    const mid = findTurnUserMid();
    if (!mid) return;

    // ⚠️ 等一帧 —— turn 结束时「总耗时 / 复制」那一行是**刚插进来的**，
    //    DOM 还没稳定就去量位置，会量到旧的高度。
    await tick();
    if (!scrollEl) return;

    const el = scrollEl.querySelector<HTMLElement>(`.row[data-mid="${CSS.escape(mid)}"]`);
    if (!el) return;

    const box = scrollEl.getBoundingClientRect().top;
    const delta = el.getBoundingClientRect().top - box;

    // 闸门 2：已经在顶部（±2px）
    if (Math.abs(delta) < 2) return;

    const target = scrollEl.scrollTop + delta;

    // 闸门 1：滚过去之后装不满一屏 ⇒ 不动
    if (target + scrollEl.clientHeight > scrollEl.scrollHeight) return;

    scrollEl.scrollTop = target;
    // ⚠️ 写完**立刻**对齐 `lastScrollTop` —— 跟 `snapToBottom` 同一条判据：
    //    **程序写的 `scrollTop` 不能被 `onScroll` 当成「用户滚了」。**
    //    这次写入会派发一个 scroll 事件；不同步的话 `onScroll` 会拿它当用户意图、
    //    按 `dist` 重算 `pinnedToBottom` —— 跳得离底部很近时（delta 几 px）
    //    会把它又翻回 true，跟下面那句显式的 false 打架。
    lastScrollTop = scrollEl.scrollTop;
    // ⭐ **主动离开底部** —— 这一句是**功能的一部分**，不是副作用清理。
    //
    // 跳完人就在看本轮的提问 + 总结开头，**不跟底**；后面再有内容长高
    // （footer 插进来 / 图渲染出来）不该把他拽回最后一行。
    //
    // ⚠️⚠️ **不能靠「不同步 `lastScrollTop`」来蹭出这个效果**（那正是修正前的状态）：
    //    那样确实也会把 `pinnedToBottom` 翻成 false，但走的是
    //    「延迟派发的 scroll 事件被当成用户滚动」这条路 ——
    //    时序一变（内容不再长高、浏览器不派发事件）就静默失效。
    //    实测（2026-11-20，真浏览器 + 探针）：
    //    - 只同步 `lastScrollTop`、不显式置 false ⇒ 跳完 gap=5872，**800ms 后被 roContent 拉回 0** ⇒「钉到顶部」被弄坏。
    //    - 显式置 false ⇒ 跳完 gap 稳定 5926，1.2s 后仍在。
    //    判据：**一个意图写一行，别让别的机制替你表达它。**
    pinnedToBottom = false;
    syncAtBottom();
    // 这是「没到最新」的直接嫌疑人：把视口从底部顶到本轮提问处。
    // 记下来才能区分「没跟上」和「被 turn-start 故意顶走」。
    scrollDiag("turn-start", diagSnap(), { mid, delta: Math.round(delta) });
  }

  /**
   * ⭐⭐ **加载更老** —— 用「加载遮罩」盖住位置调整那一下。
   *
   * ## 为什么补偿用「锚点」而不是「高度差」
   *
   * 最直觉的写法是：
   *
   * ```text
   * 插入前：scrollTop = S，scrollHeight = H
   * 插入后：scrollHeight = H'
   * 保持视觉位置 ⇒ scrollTop = S + (H' - H)
   * ```
   *
   * ⚠️ 全 DOM 时这个式子是**数学上精确**的，但它有一个致命前提：
   *   **`S` 在插入期间不变**。而现实中用户会继续滚（加载要 350ms，够滚好几屏）。
   *
   * 实测（2026-11-08，生产构建，`?realData=1`）：加载期间脚本继续滚，
   * 补偿用**过期的 S** 落位 ⇒ 视口往下跳 **+41725px**（几十屏）。
   *
   * 换成**锚点**就绕开了这个前提：
   *
   * ```text
   * 加载前：记下「视口顶部第一条消息是谁 + 它相对容器的偏移」
   * 加载后：找到同一条（全量渲染 ⇒ 它一定还在），把偏移还原
   * ```
   *
   * 它跟 `S` 无关 ⇒ 用户在加载期间怎么滚，落位都对着「加载开始时看着的那条」。
   *
   * ⭐ 判据跟 #160 同源：**判据要选用户真正感知的量** ——
   *    用户感知的是「同一条消息在屏幕上的位置」，不是 `scrollTop` 这个数字。
   *
   * ⚠️ 仍然用遮罩：图片/字体加载会让高度**异步**变一点，几十像素误差无法根治
   *    （所有聊天应用都有）。承认有缝，盖住它。
   *
   * ## 顺序
   *
   * **显示遮罩 → 拉数据 + 落位（跳变发生在这时，被盖住）→ 收起遮罩**
   */
  const LOAD_MASK_MIN_MS = 350;

  /** 视口锚点：视口顶部正在看的那条消息 + 它在容器内的偏移 */
  type ViewportAnchor = { mid: string; offset: number } | null;

  /**
   * 记下当前视口锚点。
   *
   * ⚠️ 偏移用 **`offsetTop` 相对滚动容器**，不用 `getBoundingClientRect().top` ——
   *    后者还含滚动量和窗口位置，换算容易错。
   */
  function captureAnchor(): ViewportAnchor {
    if (!scrollEl) return null;
    const box = scrollEl.getBoundingClientRect().top;
    for (const el of scrollEl.querySelectorAll<HTMLElement>(".row")) {
      if (el.getBoundingClientRect().bottom > box) {
        const mid = el.dataset.mid;
        if (!mid) return null;
        return { mid, offset: el.getBoundingClientRect().top - box };
      }
    }
    return null;
  }

  /** 按锚点把视口钉回去。返回 `true` = 钉成功了。 */
  function restoreAnchor(anchor: ViewportAnchor): boolean {
    if (!anchor || !scrollEl) return false;
    const el = scrollEl.querySelector<HTMLElement>(
      `.row[data-mid="${CSS.escape(anchor.mid)}"]`,
    );
    if (!el) return false;
    const box = scrollEl.getBoundingClientRect().top;
    const nowOffset = el.getBoundingClientRect().top - box;
    const diff = nowOffset - anchor.offset;
    if (Math.abs(diff) >= 1) scrollEl.scrollTop += diff;
    return true;
  }

  async function doLoadOlder() {
    if (!scrollEl || !onLoadOlder || loadingOlder) return;
    loadingOlder = true;

    /*
     * ⭐⭐ loading 期间**刹停惯性**（煊 2026-11-08 指出）
     *
     * ## 病
     *
     * 慢慢滚到顶 ⇒ 加载正常。
     * 但**快速一甩**带惯性触顶时：加载几毫秒就完了，
     * **惯性还在飞** —— 引擎在下一帧又把 `scrollTop` 写回去，
     * 把我们刚做的位置补偿**直接覆盖掉**，于是视口冲到顶/冲出去 ⇒ 白屏。
     *
     * 实测（合成惯性，每帧强制写 scrollTop 模拟引擎行为）：
     * ```
     * f50 forced=0 actual=0 rows=44   ← 加载刚要开始
     * f55 forced=0 actual=0 rows=88   ← 已经插进来了，但补偿被覆盖
     * f60 forced=0 actual=0 rows=88   ← 停在最顶（不是锚点位置）
     * ```
     *
     */
    const el = scrollEl;

    /*
     * ⚠️⚠️ **为什么不用 `preventDefault` 拦惯性**（2026-11-08 改）
     *
     * 第一版挂 non-passive 的 `wheel` + `preventDefault`。
     * 在 Chromium 里"看起来有效"（合成 wheel 事件测出 `defaultPrevented=true`），
     * 但**在 WKWebView 上完全无效**：
     *
     * - macOS 的惯性是**原生滚动视图**驱动的，事件到达 JS 时滚动已被原生层提交，
     *   `preventDefault` 只能取消"这一次事件的默认行为"，拦不住引擎继续推进。
     * - 我拿 `dispatchEvent(new WheelEvent(...))` 测出的 `defaultPrevented`
     *   只证明"监听器被调用了"，**完全不证明滚动被拦住** —— 那是假证据。
     *   （「测试替被测对象把答案写好」的又一个变种。）
     *
     * ⇒ 换成 `overflow: hidden`：**容器一旦不可滚，惯性就无处可去**。
     *    这是所有引擎都成立的事实，不依赖事件能否取消。
     *
     * 代价：切换 overflow 可能让 scrollTop 归零 ⇒ **保存 → 恢复后显式写回**。
     */
    const savedOverflow = el.style.overflow;
    let braking = true;
    el.style.overflow = "hidden";

    /** 解刹（幂等）：恢复 overflow，并把位置写回 `target` */
    const releaseBrake = (target?: number) => {
      if (!braking) return;
      braking = false;
      el.style.overflow = savedOverflow;
      // ⚠️ 必须在恢复 overflow **之后**写 —— 顺序反了会被钳制
      if (target !== undefined) el.scrollTop = target;
    };

    const t0 = performance.now();
    try {
      // ① 记锚点（**必须在 await 之前**，之后 DOM 就变了）
      const anchor = captureAnchor();
      const beforeH = scrollEl.scrollHeight;

      // ② 拉数据（遮罩已经在显示了）
      const res = await onLoadOlder();
      if (!res || res.inserted <= 0) return;

      // ③ 等内容真的进 DOM
      await tick();

      // ④ 按锚点落位；锚点找不到（几乎不可能，全量渲染不销毁节点）才退回高度差
      if (!restoreAnchor(anchor)) {
        scrollEl.scrollTop += scrollEl.scrollHeight - beforeH;
      }

      // ⭐ 强制一次同步布局（读 offsetHeight 会让引擎把 dirty layout 算完）
      void scrollEl.offsetHeight;


      syncAtBottom();

      // ⭐ 记下落位后的目标位置 —— 解刹时要把它写回去
      const target = scrollEl.scrollTop;

      /*
       * ⭐⭐ **强制重绘**（2026-11-08 真机白屏的兜底）
       *
       * 症状：DOM 里行都在（`rows=88`），但整片区域**不画**，
       * 要用户主动滚一下才刷出来 —— 那是合成器/raster 的缓存没失效，
       * 不是布局或数据问题。
       *
       * 手法：把这个容器**临时**提升成独立合成层再撤掉。
       * 这一进一出会强制 WKWebView 重新 raster 整块区域。
       *
       * ⚠️ 只在加载后调一次，**不能常驻**（常驻会吃层内存、还可能让文字发虚）。
       */
      const forceRepaint = (node: HTMLElement) => {
        const prev = node.style.transform;
        node.style.transform = "translateZ(0)";
        // 读一次布局，逼引擎立刻应用这个变更
        void node.offsetHeight;
        requestAnimationFrame(() => {
          node.style.transform = prev;
        });
      };
      forceRepaint(scrollEl);

      // ④.5 ⭐ **确认新内容真的画出来了，再撤遮罩**
      //
      // ⚠️ 踩过（煊 2026-11-08）：「loading 加载完后没有确保 DOM 把消息刷出来，
      //    结果白屏，要主动滚动一下才刷出来」。
      //
      //    DOM 里有 ≠ 画出来了。**必须等两帧**：
      //    第 1 帧 = 布局算完，第 2 帧 = 这次变更已经提交给合成器。
      //    只等 1 帧时 WKWebView 仍可能露空白（2026-11-08 真机复现）。
      await new Promise<void>((r) =>
        requestAnimationFrame(() => requestAnimationFrame(() => r())),
      );

      // ⭐ 补偿 + 绘制都完成了 —— **立刻解刹**，并把位置写回。
      //
      // 剩下的 350ms 只是「遮罩最短显示时长」（防闪屏），
      // 那段时间再锁着滚动就是白等。
      releaseBrake(target);

      // ⑤ 撑够最小显示时长（本机 SQLite 几毫秒，太快会像闪屏）
      const elapsed = performance.now() - t0;
      if (elapsed < LOAD_MASK_MIN_MS) {
        await new Promise<void>((r) => setTimeout(r, LOAD_MASK_MIN_MS - elapsed));
      }
    } finally {
      // 幂等：正常路径上面已经解过刹了（early return 时靠这里兜底）
      releaseBrake();
      loadingOlder = false;
    }
  }

  /** 滚动回调：只做三件事（判断到底 / 改吸底意图 / 触顶加载） */
  function onScroll() {
    if (!scrollEl) return;
    // ⚠️ 加载期间整个滚动回调冻结：此时 DOM 正在变（内容插进上方），
    //    任何基于位置的判断都会得出错误结论（尤其「又到顶了」⇒ 连环加载）。
    if (loadingOlder) return;

    const st = scrollEl.scrollTop;
    const dist = distanceToBottom();
    atBottom = dist <= JUMP_THRESHOLD;

    // ⭐⭐ **区分「用户滚」和「内容变高」**（2026-11-08 实测补的）
    //
    // 单看 `dist` 不够：流式新内容会把 `scrollHeight` 推大、`dist` 跟着变大，
    // 但**用户的意图没变**（他还在底部看最新的）。那种情况 `scrollTop` 不动。
    //
    // ⇒ 判据：**`scrollTop` 变了 = 用户真的滚了**；没变 = 内容长高了。
    const userScrolled = st !== lastScrollTop;
    lastScrollTop = st;

    if (userScrolled) {
      // 滚离底部 ⇒ 想看历史；真到底 ⇒ 重新表态「我要看最新的」。
      //
      // ⚠️ `BOTTOM_EPS`（8px）不是 `JUMP_THRESHOLD`（200px）——
      //    用 200px 会让用户在底部附近**滚不出去**（#250 那个病）。
      pinnedToBottom = dist <= BOTTOM_EPS;
    }

    // 触顶加载更老。
    //
    // ⚠️ **不能依赖 `pinnedToBottom`**（原来那样）：它是靠 `wheel` 事件取消的，
    //    而用户**拖滚动条**滚到顶时根本没有 wheel 事件 ⇒ 永远不加载。
    //    实测（2026-11-08，生产构建）：脚本直接改 `scrollTop` 滚到顶，一行都不加载。
    //
    //    现在靠 `lastScrollTop` 区分，任何滚动方式都覆盖到。
    // ⚠️ 用 `scrollTop < LOAD_THRESHOLD` 是安全的 —— 全 DOM 时它不会被任何
    //    「补偿」改写成 0（那是虚拟列表时代的病：补负值被钳到 0 ⇒ 死循环）。

    if (hasOlder && !pinnedToBottom && st < LOAD_THRESHOLD) {
      void doLoadOlder();
    }
  }

  function doJumpToBottom() {
    pinnedToBottom = true;
    void snapToBottom();
  }

  $effect(() => {
    jumpToBottom = doJumpToBottom;
  });

  // ── 新消息 → 该吸底的吸底 ──
  $effect(() => {
    // 依赖：消息条数 / 最后一条的身份（流式追加时 id 不变、内容变）
    void messages.length;
    void messages[messages.length - 1]?.id;
    void messages[messages.length - 1]?.at;

    if (!scrollEl) return;
    // ⚠️ 读 `pinnedToBottom` 用 `untrack`：它由用户滚动改，
    //    不该成为「重算」的触发源（否则滚一下就跑一次跟底）。
    if (untrack(() => pinnedToBottom)) void snapToBottom();
  });

  // ── 换会话 → 重置 + 瞬移到底 ──
  let lastResetKey = "";
  $effect(() => {
    if (resetKey === lastResetKey) return;
    // ⚠️ 在改 pinned 之前抓现场：这一刻 messages 可能还是旧会话的、或还没到，
    //    「切过去时在不在流、有几条消息」正是这次要查的东西。
    scrollDiag("switch", diagSnap(), { prevKey: lastResetKey });
    lastResetKey = resetKey;
    const switchedTo = resetKey;
    pinnedToBottom = true;
    void snapToBottom();
    // 延时抓「最终落位」—— 用户报的病是「没到最新」，最终 gap 才是判据。
    // 1.5s 覆盖 mermaid 异步渲染（实测 1.4s）；只读几何、不写 DOM，不改时序。
    // 若期间又切了会话（key 变了）就不记，避免把 A 的落位记到 B 头上。
    setTimeout(() => {
      if (lastResetKey !== switchedTo) return;
      scrollDiag("settle", diagSnap(), { afterMs: 1500 });
    }, 1500);
  });

  // ── 吸底意图翻转（集中记，覆盖所有改 pinned 的地方）──
  // 单独一个 $effect 监听 pinnedToBottom，比在每个赋值点插日志可靠：
  // 改 pinned 的地方有 5 处（切会话 / 用户轮 / onScroll / turn-start / jump），逐个插会漏。
  let lastPinned = true; // 与 pinnedToBottom 初值一致，避免启动瞬间记一条假翻转
  $effect(() => {
    const p = pinnedToBottom; // 唯一依赖：pinned 本身
    const prev = lastPinned;
    lastPinned = p; // 普通变量，不建依赖 ⇒ 不自锁
    if (prev === p) return;
    scrollDiag("pin-flip", diagSnap(), { from: prev, to: p });
  });

  // ── 滚动 / 用户意图 / 尺寸变化 ──
  $effect(() => {
    const el = scrollEl;
    if (!el) return;

    el.addEventListener("scroll", onScroll, { passive: true });

    // ⭐ 用户**一动手**就取消吸底 —— 判据：「想不想看历史」看的是「有没有动手」，
    //    不是「位置在哪」（位置判定会被吸底自己干扰）。
    //
    // ⚠️ 只留 `wheel` / `touchstart` / `keydown`，**不要 `pointerdown`** ——
    //    点消息区是为了选字/复制/展开，那不代表「我想往上翻」。
    const onUserInput = () => {
      pinnedToBottom = false;
    };
    for (const ev of ["wheel", "touchstart", "keydown"]) {
      el.addEventListener(ev, onUserInput, { passive: true });
    }

    // 尺寸变化（窗口缩放 / 侧栏开合）：
    // 吸底就跟着贴底；否则只更新「在不在底部」。
    const ro = new ResizeObserver(() => {
      if (pinnedToBottom) void snapToBottom();
      else syncAtBottom();
    });

    /*
     * ⭐⭐ **内容长高也要跟着滚**（2026-11-08 真机 bug）
     *
     * ## 病
     *
     * 上面那个 `ro` 观察的是 **`scrollEl`（视口）本身** —— 它的尺寸是固定的，
     * 内容变高它**不会触发**。而「新消息」那个 $effect 只依赖
     * `messages.length` / 最后一条的 `id` / `at` ——
     * **流式追加正文时这三样都不变**（同一条消息，id 一样）。
     *
     * ⇒ 结果：正文一段段长出来，容器高度一直涨，**但没人把它滚到底**。
     *   用户看到的是「汇报只显示了一部分」，切走再切回来（重新挂载 + 瞬移到底）
     *   才刷出来。
     *
     * ## 修法
     *
     * 观察**内容容器**（`.chat`）的高度。它一变，说明有东西长出来了：
     *   - 吸底中 ⇒ 跟到底
     *   - 用户接管了 ⇒ 只更新「在不在底部」，别抢他的滚动位置
     */
    const roContent = new ResizeObserver(() => {
      if (untrack(() => pinnedToBottom)) void snapToBottom();
      else syncAtBottom();
    });
    if (contentEl) roContent.observe(contentEl);
    ro.observe(el);

    return () => {
      el.removeEventListener("scroll", onScroll);
      for (const ev of ["wheel", "touchstart", "keydown"]) {
        el.removeEventListener(ev, onUserInput);
      }
      ro.disconnect();
      roContent.disconnect();
    };
  });

  // 初始：贴末尾（聊天默认停在最新）
  $effect(() => {
    if (!scrollEl || messages.length === 0) return;
    // ⚠️ 用 untrack 读自己会写的 state（否则 Svelte 5 判「读写同一块」⇒ 卡死）
    if (untrack(() => pinnedToBottom)) void snapToBottom();
  });

  /*
   * ⭐⭐ **turn 结束 ⇒ 把本轮的用户消息钉到顶部**（2026-11-11）
   *
   * ## 病
   *
   * 流式时一路跟底（`roContent` 每帧 `snapToBottom`），输出完就**停在最后一行**。
   * 而 agent 的总结动辄几十行 —— 用户看到的是后半个总结，
   * 得自己往上拖，还经常拖过头把上一轮也带出来。
   *
   * ## 判据：只用「边沿」，不用「状态」
   *
   * 看的是 `streaming: true → false` 这一下，不是「现在 streaming 为 false」。
   * 后者会在任何一次重算（比如窗口缩放）时又跑一次，把用户正在看的位置抢走。
   *
   * ## ⭐ 为什么基线用**普通变量**（非响应式 `Map`），不用 `$state`
   *
   * 它只在本 effect 里读写。做成 `$state` 的话，写它会让这个 effect 自己重跑
   * （读了它 ⇒ 建了依赖 ⇒ 写它 ⇒ 再跑）—— 就是自锁环。
   * 普通 `Map` 不参与响应式，当作「跨次调用的记忆」用刚好。
   *
   * ## ⭐⭐ 为什么必须**按会话**记（#717，2026-11-19 煊真机报）
   *
   * 原来是一个裸布尔 `wasStreaming`，跨会话共享：
   *
   * ```text
   * A 在流式 → 用户切到 B（B 不流）
   *   ⇒ 拿 A 留下的 true 去比 B 的 false ⇒ 造出一个不存在的边沿
   *   ⇒ snapToTurnStart 把 B 的本轮提问钉到顶部 ⇒ B 没有新内容 ⇒ 就停在那儿
   * ```
   *
   * 判据：**边沿必须是「同一会话内」的边沿。** 跨会话比较状态变化，
   * 量到的是「换了个人」，不是「这一轮跑完了」。
   *
   * ⇒ 基线按 `resetKey`（= agent id）分开存，判断逻辑在
   *   `$lib/chat/stream-edge.ts`（纯函数，带单测）。
   *
   * ⚠️ **不要**用「在 `resetKey` effect 里顺手把基线对齐」那种改法（#717 里的方案 A）：
   * 它靠两个 effect 的**声明顺序**才能成立，以后谁挪一下块子就静默坏了。
   * 按会话存则把「同一个 agent 才比」写进了数据结构本身。
   *
   * ## ⭐ 闸门 3：用户自己滑过就一个字不动
   *
   * `pinnedToBottom` 在用户 `wheel` / `touchstart` / `keydown` 时被置 false。
   * 用户正在往上翻历史，turn 结束突然把他拽回去是灾难 —— 宁可不动。
   *
   * ⚠️ 读它必须 `untrack`（跟上面那个 effect 同理）。
   */
  let streamBaseline: StreamBaseline = new Map();
  $effect(() => {
    // ⚠️ 这几个读都要在依赖里：`messages` 变了要重算，
    //    `resetKey`（切会话）变了也要重算，`messagesOwner`（数据换过来了）同理 ——
    //    不然新会话的基线永远建不起来。
    const key = resetKey;
    // ⭐⭐ 这一帧的观测属于谁。切人那一帧 `messages` 还是**上一个人**的（`loadMessages` 异步晚一帧），
    //    见 props 上 `messagesOwner` 的注释。缺省 = 同源（单会话小场景）。
    const owner = messagesOwner ?? key;
    const flowing = isStreaming(messages);
    // noteStreaming 会把基线更新成 flowing，所以先读出「上一帧是什么」再调。
    const wasFlowing = streamBaseline.get(key) ?? false;

    /*
     * ⭐⭐ 错配帧：观测属于别人 ⇒ **整帧丢弃，什么都不写**（2026-12-11 煊真机）。
     *
     * 现场（`legion-2026-12-11.jsonl`，本地 09:40:19）：
     *
     * ```text
     * switch      key=yan  msgs=16  strm=True   prevKey=paxc   ← 16 条是 paxc 的
     * stream-edge key=yan  msgs=16  from=False to=True         ← 拿 paxc 的「在流」给 yan 记了 true
     * stream-edge key=yan  msgs=23  strm=False from=True justEnded=True
     * turn-start  key=yan  gap=566                             ← 视口被顶走
     * ```
     *
     * 注意：这里不写基线、不造边沿、也不碰 `pinnedToBottom`。
     * 写 `false` 也是错的（会把「合法的历史」跟「帧 1 的垃圾」混成一样），
     * 不写才是对的 —— 帧 2 就是这个会话**第一次被观测**，天然无边沿。
     *
     * 记一条现场再走：不记的话下次排障又只能靠推理，而 `switch` 那条只在切人瞬间抓一次。
     */
    if (owner !== key) {
      scrollDiag("stream-edge", diagSnap(), {
        from: wasFlowing,
        to: flowing,
        justEnded: false,
        mismatched: true,
      });
      return;
    }

    const justEnded = noteStreaming(streamBaseline, key, owner, flowing);
    // 只在状态真正变化 / turn 结束时记 —— 流式持续期间 flowing 一直是 true，
    // 每帧记会刷屏且改变时序。这里记的是「边沿」，低频。
    if (flowing !== wasFlowing || justEnded) {
      scrollDiag("stream-edge", diagSnap(), { from: wasFlowing, to: flowing, justEnded });
    }

    if (!justEnded) return;
    if (!scrollEl) return;
    if (!untrack(() => pinnedToBottom)) return;

    void snapToTurnStart();
  });
  /**
   * ⭐ **最后一个 turn 的 id** —— 只有它里面的头像才播动画
   *    （issue #432，2026-11-12 晚）。
   *
   * > 聊天里的头像，只有最后一个 turn 的头像开动画。旧的都冻结不动。
   * > 避免太多动画导致卡。
   *
   * ## 为什么要做
   *
   * 消息流是**长历史**。一屏能滚出几十条 assistant 消息，每条旁边一个头像。
   * 如果全跑动画，那是几十个 rAF 订阅者。
   *
   * 虽然库有 `IntersectionObserver`（不可见时不画），但：
   * · 一屏内可见的那几个仍然在跑
   * · 而且它们**没有任何信息量** —— 几个月前那轮的呼吸动画，谁看
   *
   * ## ⚠️ 「冻结」用的是 `still` 模式
   *
   * 库的 `still` 输出**一张静态 SVG，never animate**（它的原话），
   * 完全不走 rAF。这是最彻底的「冻住」，不是「降帧」。
   */
  const lastTurnId = $derived.by(() => {
    for (let i = messages.length - 1; i >= 0; i--) {
      const m = messages[i];
      if (m.kind === "assistant") return turnIdOf(m.id);
    }
    return null;
  });

  /**
   * 这条消息的头像**要不要播动画**。
   *
   * ⚠️ 按 **turn** 判断，不是「最后一条消息」——
   *    一个 turn 可能被插嘴切成多段（`t1` / `t1#s1`），
   *    那几段都属于同一个 turn，都该动。
   */
  function isInLastTurn(m: ChatMessage): boolean {
    if (m.kind !== "assistant" || lastTurnId === null) return false;
    return turnIdOf(m.id) === lastTurnId;
  }

</script>

<!--
  ⚠️ `chat` 这个 **class 名必须留** —— ChatView 自己的滚动逻辑和测试用它定位。

  `flex-none` = `flex: 0 0 auto`，**不是** `flex-shrink-0`：
    · `flex-shrink-0` 只给 `flex-shrink: 0`，`flex-basis` 还是 `auto` 但 grow 是 1
    · 要的是「高度由内容决定 + 绝不收缩 + 不扩张」⇒ `flex: none`

  ⭐⭐ **这一条不能丢**（2026-11-08 真机白屏）——
  `.msgs`（ChatPane）是 `flex-direction:column` 的滚动容器，`.chat` 是它唯一的
  flex 子项，而 flex 子项默认 `flex-shrink: 1`。内容一多，`.chat` 会被压到容器
  高度：子元素 overflow 出来，但 `.msgs` 的 `scrollHeight` 只认 `.chat` 的高度
  ⇒ **超出了却滚不到，甚至整片不绘制 ⇒ 看起来就是白屏**。

  Chromium 有时能兜住这种 overflow（所以快通道看着正常），**WKWebView 更严格**，
  真机上才露出来。⚠️ 改这行要想到这一层。
-->
<div
  class="chat flex flex-none flex-col"
  data-testid="chat-view"
  bind:this={contentEl}
>
  <!--
    ⭐ **加载更老的遮罩** —— 盖住「插入内容 + 位置调整」那一下的跳变。

    ## 形态（2026-11-08 煊定稿，见 `docs/design/feature/chat-scroll/v2-load-mask.html`）

    **一行横幅（32px）+ 下方渐变（52px）**，两者同色直接衔接、**无分隔线** ——
    横幅和渐变要连成一体，是从实到虚的过渡，不是两个拼起来的东西。

    ## 定位：absolute 相对 `.msgs-wrap`（不是 `.chat`）

    `.chat` 是**滚动容器内部**的元素，在里面 absolute 会跟着内容滚走。
    `.msgs-wrap`（ChatPane 里）是 `position: relative` 且**不滚动**，
    所以 absolute 相对它 —— 贴在消息区顶部、**不随滚动移动**、**不占文档流**。

    ⚠️ 不能用 `sticky + 负边距`：那个**参与文档流**，高度会被算进内容里。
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

  {#each messages as m, idx (m.id)}
    {#if dayBreaks.has(idx)}
      <!-- ⭐ 每日分割线（煊定稿：左右横线 + 居中日期） -->
      <!--
        每日分割线：左右横线 + 居中日期。
        两侧横线用 `before:` / `after:` 伪元素画（原来是 `.daysep::before/::after`）——
        不额外加 DOM 节点，语义上这两条线不是内容。
      -->
      <div
        class="flex items-center gap-2 pt-3 pb-2
               before:h-px before:flex-1 before:bg-[var(--border-soft)] before:content-['']
               after:h-px after:flex-1 after:bg-[var(--border-soft)] after:content-['']"
      ><span
          class="text-[length:var(--fs-label)] tracking-[0.3px] whitespace-nowrap text-[color:var(--text-5)]"
        >{dayLabel(dayBreaks.get(idx)!)}</span
        ></div>
    {/if}
    <!-- ⚠️ `row` 类名留着 —— `querySelectorAll(".row")` / `.row[data-mid]` 做滚动锚点 -->
    <div class="row pb-4" data-mid={m.id}>
      <!--
        ⭐ 起点在这里算好再传下去（`turnIdOf` 剥掉段后缀）：
        组件层只负责渲染，不该各自知道「id 可能是段 id」这个格式细节。
      -->
      <ChatMessageView
        message={m}
        {peerAvatar}
        {peerAvatarSpec}
        startedAt={m.kind === "assistant" ? turnStartOf?.(turnIdOf(m.id)) : undefined}
        isLatest={idx === messages.length - 1}
        animate={isInLastTurn(m)}
        onContinue={onContinue ? () => onContinue(m) : undefined}
        ttsMode={ttsMode.mode}
        onTtsCycle={() => ttsMode.cycle()}
        {onAskChoice}
      />
    </div>
  {/each}

  {#if messages.length === 0}
    <p
      class="m-0 px-4 py-6 text-center text-[length:var(--fs-meta)] text-[color:var(--text-4)]"
    >{t().chat.empty}</p>
  {/if}
</div>

<style>
  /* ══════════════════════════════════════════════════════════════
     ⚠️ `.chat` / `.row` / `.daysep` / `.empty` 的样式 **2026-11-11 迁到
        utilities 了**（模板里写）。两个**类名**留着 —— 它们被运行时依赖：
        · `.chat` / `.row`：滚动锚点 `querySelectorAll(".row")`
        · `data-testid="chat-view"`：测试

     下面只剩 `loadmask` 系列 —— **故意没换**，见该块顶部的说明。
     ══════════════════════════════════════════════════════════════ */

  /* ── 加载更老的遮罩（贴消息区顶部，**不占文档流**）──
     ⚠️ `absolute` 相对 `.msgs-wrap`（ChatPane 里那个 position:relative 的 wrapper）。
        不能相对 `.chat`：那是滚动容器**内部**，会跟着内容滚走。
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
        差一个像素的色偏就会露出一条缝，比原来的边框还难看。 */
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
    border-top-color: var(--primary);
    animation: spin 0.7s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>