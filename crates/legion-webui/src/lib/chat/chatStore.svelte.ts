import { ipc, type AgentStreamEvent, type UnlistenFn } from "$lib/ipc";
import {
  applyEvent,
  appendUser,
  emptyState,
  type AssistantTurn,
  type ChatMessage,
  type ChatState,
} from "./reducer";

/**
 * **一个 agent 的内存对话态**（切走不丢，见 `byAgent`）。
 *
 * ⚠️ `oldestCursor` / `hasOlder` 为什么也住在这里，而不是组件里：
 * 「加载更老」的游标是**每个 agent 各一份**的。原来它俩是 `App.svelte`
 * 的两个 `$state`（全局单值）—— 切会话时被新 agent 覆盖。
 * 那时候没暴露，因为每次切回都会重新 `loadMessages`（游标跟着重设）；
 * **一旦「切回不重新拉库」（本次改动），留着全局单值就会让 t1 的
 * 「加载更老」去翻 t2 的游标** —— 拉回别人的历史。
 * ⇒ 状态跟着它所属的 agent 走，不留在组件里。
 */
type AgentChat = {
  state: ChatState;
  /**
   * 这一份 state 是否已经跟库里对齐过（首次打开 ⇒ 拉库 ⇒ true）。
   *
   * ⚠️ **不能用 `state.messages.length > 0` 代替**：空对话（新 agent）
   * 也是「对齐过」—— 否则每次切回都会白拉一次库，而且空态会闪。
   */
  hydrated: boolean;
  /** 「加载更老」的游标（当前最老那一轮）；`undefined` = 没有更老的了 */
  oldestCursor?: number;
  /** 库里是否还有更老的轮次（决定「加载更老」按钮出不出现） */
  hasOlder: boolean;
};

const blankChat = (): AgentChat => ({
  state: emptyState,
  hydrated: false,
  oldestCursor: undefined,
  hasOlder: false,
});

/**
 * 聊天 store —— 业务状态的**唯一入口**。
 *
 * 职责只有一件事：把 reducer（纯逻辑）接到 runes（$state）上，
 * 并订阅后端事件流。**不含任何业务规则**——规则都在 reducer 里。
 *
 * 放 `.svelte.ts` 是因为 runes 在普通 .ts 里无效（Svelte 5 硬约束）。
 *
 * # ⚠️⚠️ 为什么是「每个 agent 一份 state」（2026-11-04 改，issue #156）
 *
 * 原来是**单实例**：`state` 一个变量，切会话靠 `load()` 整体替换。
 * 于是切走那一刻，t1 的半截 state **直接被扔掉** —— 切回来时库里没有半截
 * （落盘是在一轮**结束后**），事件流又不知道该归谁 ⇒ **那半截永远消失**。
 *
 * 现在：
 *
 * | 谁 | 怎么走 |
 * |---|---|
 * | 事件 | 按 `e.agentId` 路由到**它自己的**那份 state |
 * | 切走 | 什么都不做（那份 state 继续被事件喂着） |
 * | 切回 | **重置**成首屏那批（没有半截时）/ 保住内存（有半截时）—— 见 `hasLiveStream` |
 *
 * ⚠️ **只缓存「用户打开过」的 agent**：从没打开过的 agent 即使有事件也丢弃
 * （切过去会从库里加载）。不这么限制，后台跑着的 agent 会悄悄吃内存。
 * 目前**没有 LRU 上限** —— 每个 agent ≈ **首屏那批 + 实时增量**
 * （实测单轮最大 49.7 KB），十几个 agent 是 MB 级，先不做回收。
 * 真到要回收时，回收点应该在「切走且 `done` 且非当前」上。
 *
 * ⚠️ 「首屏那批」是多少轮**不在这里定义** —— 那是 `App.svelte` 顶部的
 * `INITIAL_TURNS`，改那儿。这里刻意不写数字：写死会变成假文档。
 */
export function createChatStore() {
  /**
   * `agentId → 它的对话态`。
   *
   * ⚠️ 用**不可变替换**（`byAgent = { ...byAgent, [id]: next }`）而不是原地改：
   * 跟 reducer 保持同一种风格，Svelte 5 的更新判定也最不容易出意外。
   */
  let byAgent = $state<Record<string, AgentChat>>({});
  let unlisten: UnlistenFn | null = null;

  // ══════════════════════════════════════════════════════════════════
  // ⭐⭐ 流式增量的**渲染合帧**（2026-11-22，煊真机报「切回来很卡」）
  // ══════════════════════════════════════════════════════════════════
  //
  // ## 病的形状
  //
  // 每个 `delta` 都来自一次独立的 `app.emit` ⇒ **各自一个宏任务**。
  // 而在 `MarkdownBody.svelte` 那条路上，state 一变就跑一次：
  //
  //     marked.parse(全文)  →  {@html} 全量换 innerHTML  →  整段 DOM 子树销毁重建
  //
  // 也就是说：**一条增量一次全量重渲染**，成本随正文字数线性涨
  // （实测：123 KB 的 DOM 重建 20 ms / 次）。正文越长，越接近满载。
  //
  // ⚠️ `render-bubble.ts` 的文件头从 2026-10-29 起就写着
  //    「流式期间**每帧一次**（由调用方的 rAF 节流保证）」——
  //    **那个节流全仓不存在**。承诺挂了一个月，本块就是把它补上。
  //
  // ## 攒什么、不攒什么
  //
  // | 事件 | 进队列？ | 为什么 |
  // |---|---|---|
  // | `delta` / `thinkingDelta` | ✅ | 高频、纯追加，**晚一帧应用不改变结果** |
  // | 其余全部（`turnStart`/`iterStart`/`toolCall`/`toolResult`/`done`/`error`） | ❌ 立即 | 它们改变**结构**，顺序必须精确 |
  //
  // ⚠️ 结构事件到达时**先 flush 再应用**，不是「应用完再 flush」——
  //    否则 `done` 会跑到它前面那批增量之前，正文顺序错、末尾内容丢。

  /**
   * 一批增量**最早隔多久**才提交一次（毫秒）。
   *
   * ## 为什么不「合并到下一帧」就够
   *
   * 合帧只把上限锁在 60 次/秒。而单次全量重建已经要 8~20 ms，
   * 60 次/秒 = **480~1200 ms/s**，照样满载 —— 合帧治不了「正文长」。
   * 真正的闸门是**这个间隔**。
   *
   * ## ⚠️ 这个数是量出来的，不是猜的
   *
   * 见 PR 正文的对照表（同一台机器、同一份 4000 节点现场）：
   * 间隔从 0 → 60 → 120 ms，帧间隔 p95 和 longtask 总时长怎么变。
   * **改它之前先重跑那张表** —— 它不是「保险值」，是当前正文尺度下的最优点。
   */
  const FLUSH_MIN_INTERVAL_MS = 60;

  /**
   * 待提交的增量**上限**（条）。
   *
   * ⚠️ 必须有：`requestAnimationFrame` 在**窗口隐藏时一次都不跑**
   * （实测：最小化 60 秒 = 0 帧）。没有这个上限，切走几分钟再回来，
   * 第一帧要一次付清几千条 `applyEvent` ⇒ **把「卡」从「一直在卡」变成「回来炸一下」**。
   *
   * 64 条 ≈ 这一档速率下 2 秒的量 —— 足够小到恢复时不疼，
   * 足够大到隐藏期间不会白跑渲染。
   */
  const MAX_PENDING = 64;

  /** 待提交的增量（**已含归属**，因为 `route` 之后就不再有 `agentId` 信息了） */
  let pending: { owner: string; event: AgentStreamEvent }[] = [];
  /** 已排队的那一帧；`null` = 没排队 */
  let frameId: number | null = null;
  /** 上次真正提交的时刻（`FLUSH_MIN_INTERVAL_MS` 的基准） */
  let lastFlushAt = 0;

  /**
   * 当前**显示**的是哪个 agent 的对话。
   *
   * ⚠️ 「一个 agent = 一段对话」⇒ chat store 必须知道 agentId，
   * 否则 `agentSendMessage` 没法路由（后端要按 agent 找 runtime）。
   * 由 `App.svelte` 在切换 agent 时设置。
   */
  let agentId = $state<string>("");

  /**
   * 每一轮的开始时刻（`turnId` → `performance.now()`）。
   *
   * ⚠️ **为什么这个时钟住在这里，而不是 reducer 或 Rust**：
   *
   * | 放哪 | 问题 |
   * |---|---|
   * | reducer（纯函数） | 它就不纯了 —— 测试没法「给定时钟断言结果」 |
   * | Rust / Emitter | 一个值两个事实源（core 掐的和 UI 掐的会差几毫秒，冲突时不知信谁） |
   * | **store（不纯的边界）** | ⭐ 对 —— store 本来就负责把纯逻辑接到现实世界上 |
   *
   * 所以：**store 掐表，塞进 `done` 事件，reducer 只负责存**。
   *
   * ⚠️ 这里掐的只是**实时**那一条。历史消息的耗时来自库
   * （`chat_turn.elapsed_ms`，适配器在 TurnStart→TurnEnd 之间测），
   * 走 `history.ts` 的组装，**不经过这里**。
   *
   * 两个数语义不同（前端含 IPC/渲染排队，适配器只算 agent 在跑的时间），
   * 各自诚实，**不是重复事实源**。
   *
   * ⚠️ 2026-10-27 变更：原来这里写「历史消息不显示任何时间信息」——
   * 那时确实没数据。现在存下来了（#29），历史也显示。
   *
   * ⚠️ 键是 `turnId`（= `{agent}#{turn}`），**含 agent 前缀** ⇒
   * 多个 agent 的计时不会互相覆盖（`legion-ides/host.rs` 拼的前缀）。
   */
  const turnStartedAt = new Map<string, number>();

  /** 当前 agent 的那份内存态（没有就返回一个空壳，**不建条目**） */
  function current(): AgentChat | undefined {
    return byAgent[agentId];
  }

  async function connect() {
    if (unlisten) return;
    unlisten = await ipc.listen("agent:stream", (e) => route(e));
  }

  /**
   * ⭐ **事件路由的唯一入口** —— 按归属分发到对应 agent 的那份 state。
   *
   * ## ⚠️⚠️ 缺 `agentId` 就**丢弃**，绝不「猜它是当前 agent」
   *
   * 「猜」正是串台的来源：用户在看 t2，而 t1 刚好开始新一轮
   * ⇒ `turnStart` 无条件 append ⇒ **t2 的界面里冒出一条不属于它的消息**
   * （`reducer.ts` 的 `turnStart` 分支是无条件 push，找不到就新建）。
   *
   * ⇒ 契约破了的正确反应是**说出来 + 丢掉**，不是找个地方塞进去。
   */
  /**
   * 事件是不是「高频、纯追加」那一类 —— **只有它们进延迟队列**。
   *
   * ⚠️ 判据是 `reducer.ts` 的**分支语义**，不是「名字里有没有 delta」：
   * 这两个分支只调 `appendDelta`（往当前 part 末尾拼字符串，**不读结构**），
   * 所以晚一帧应用，结果逐字节相同。
   * 其余分支都会 `mapIter` / 新建 turn / 改 status —— 顺序错了就是错的内容。
   */
  function isBulk(e: AgentStreamEvent): boolean {
    return e.type === "delta" || e.type === "thinkingDelta";
  }

  /**
   * 一次**批量提交** —— N 条增量合成 **1 次** `$state` 替换。
   *
   * ⚠️ 不是「循环里每条都 `byAgent = {...}`」：那样 N 条就是 N 次失效通知，
   *    等于白合。改的是**同一个 `next`**，最后只赋一次。
   *
   * ⚠️ 同时把排队中的那一帧取消：内容已经跟着这次走了，留着会空跑一帧。
   */
  function flush(): void {
    if (frameId !== null) {
      if (typeof cancelAnimationFrame === "function") cancelAnimationFrame(frameId);
      frameId = null;
    }
    if (pending.length === 0) return;

    const batch = pending;
    pending = [];
    const next = { ...byAgent };
    for (const { owner, event } of batch) {
      const entry = next[owner];
      if (!entry) continue;
      next[owner] = { ...entry, state: applyEvent(entry.state, event) };
    }
    byAgent = next;
    lastFlushAt = performance.now();
  }

  /**
   * 排一次提交。
   *
   * ## ⚠️ 没有 `requestAnimationFrame` ⇒ **当场提交**（node 单测环境）
   *
   * 那个降级不是为了「让测试好写」：**没有帧就没有节拍基准**。
   * `setTimeout(cb, 16)` 在 Node 里是异步的，会让「emit 完立刻断言」
   * 这条用了两年的测试姿势全部变成 flaky。
   * 同步提交 = **行为与改动前逐字节相同**，现有测试一行不用改。
   */
  function scheduleFlush(): void {
    if (typeof requestAnimationFrame !== "function") {
      flush();
      return;
    }
    if (frameId !== null) return;
    frameId = requestAnimationFrame(onFrame);
  }

  /** 帧到了：够间隔就提交，不够就再等一帧 */
  function onFrame(): void {
    frameId = null;
    // ⚠️ 用「再来一帧」而不是 `setTimeout(剩余时间)`：两套时钟会漂，
    //    而且 rAF 在隐藏时本来就不跑 —— 混进一个定时器等于给隐藏开了后门。
    if (performance.now() - lastFlushAt < FLUSH_MIN_INTERVAL_MS) {
      scheduleFlush();
      return;
    }
    flush();
  }

  /** 把一个事件直接应用到某个 agent 的 state 上（**一次**替换） */
  function applyNow(owner: string, event: AgentStreamEvent): void {
    const entry = byAgent[owner];
    if (!entry) return;
    byAgent = {
      ...byAgent,
      [owner]: { ...entry, state: applyEvent(entry.state, event) },
    };
  }

  /** 进延迟队列（高频路径的唯一入口） */
  function enqueueBulk(owner: string, event: AgentStreamEvent): void {
    pending.push({ owner, event });
    // 有界：窗口隐藏时 rAF 一次都不跑，没这道闸 pending 会一直涨
    if (pending.length >= MAX_PENDING) flush();
    else scheduleFlush();
  }

  function route(e: AgentStreamEvent) {
    const owner = e.agentId;
    if (!owner) {
      console.error(
        "[chat] agent:stream 事件缺 agentId，已丢弃（契约破了？）",
        e.type,
      );
      return;
    }
    // ⭐ 从没打开过这个 agent ⇒ **也建一份 state 收事件**（#1373 重做）。
    //
    // 被传呼 / 后台任务唤醒的 agent 在后台起一轮，用户没打开过它 ⇒ 旧代码在这里
    // 整批丢事件（含 turnStart）⇒ 切过去时内存没骨架、库里也没这一轮（落库在
    // TurnEnd 才发生）⇒ 聊天区空着。#1375 用一条「正在运行」胶囊糊这个洞，
    // 但那是另一条路径 —— 用户要的是「跟发消息一样」的正常 assistant 消息块。
    // 现在让事件照常进 reducer：turnStart 建骨架 / delta 吐正文 / done 收口 ⇒
    // 切过去就是正常消息块，streaming 时走同一条 stop 总线，能被中断。
    //
    // ⚠️ 标 `hydrated: true` 是让它跟「用户发过消息的会话」同形（send 前必然
    //    loadMessages → hydrated=true）：还在流 ⇒ loadMessages 的
    //    `isHydrated && hasLiveStream` 保住内存，不拉库抹半截；跑完了 ⇒
    //    isReset=true → loadFresh 整体替换成库里的完整轮，**不留实时残影**。
    //    标 false 会让后者走 load()，而库 id 是 `hist:{agent}#{run}#{turn}#mN`、
    //    实时 id 是 `{agent}#{turn}`，两套 id 不撞 ⇒ 同一轮显示两遍。
    if (!byAgent[owner]) {
      byAgent = { ...byAgent, [owner]: { ...blankChat(), hydrated: true } };
    }

    // ⚠️⚠️ `enrich` 必须在**到达时**就跑，不能拖到提交时：
    //    `turnStart` 记起点 / `done` 算耗时 / `toolCall` 记 `startedAt` ——
    //    拖一帧就是「耗时少算一帧」，而这三个数正是给用户看「跑了多久」的。
    const owned = enrich(e);

    if (isBulk(owned)) {
      enqueueBulk(owner, owned);
      return;
    }

    // 结构事件：**先把手上的增量结算掉，再应用自己** —— 顺序不能反。
    // 反了就是 `done` 跑到它前面那批增量之前 ⇒ 正文末尾丢字。
    flush();
    applyNow(owner, owned);
  }

  /**
   * 给事件补上「前端才知道」的时间信息。
   *
   * ⚠️ 用 `performance.now()` 而不是 `Date.now()`：后者会被系统时钟调整影响，
   * 算出来可能是负数（真事）。`performance.now()` 是单调递增的。
   *
   * ## 为什么副作用住在这里而不是 reducer
   *
   * `reducer.ts` 是**纯函数**（它自己顶部写着「零依赖，可直接单测」）。
   * 一旦在里面调 `performance.now()`，「同一个 state + 同一个事件 ⇒ 同一个结果」
   * 就不成立了，那一整层测试就验不了东西。
   *
   * ⇒ **不确定性留在本层（IO/副作用层），reducer 只搬运。**
   */
  function enrich(e: AgentStreamEvent): AgentStreamEvent {
    if (e.type === "turnStart") {
      turnStartedAt.set(e.turnId, performance.now());
      /**
       * ⭐ 同一个事件上挂**两种时钟**，不是重复：
       *
       * | 字段 | 时钟 | 用来干吗 |
       * |---|---|---|
       * | `turnStartedAt`（内部 Map） | `performance.now()` 单调 | 算耗时（不能被系统改时间干扰） |
       * | `at`（跟着事件走） | `Date.toISOString()` 墙钟 | 定「这是哪一天」（要有日历含义） |
       *
       * 两者互换都不行：墙钟算耗时会出负数（真事）；单调时钟没有日历含义，
       * 算不出「这是本地 11 月 18 号」。
       */
      return { ...e, at: new Date().toISOString() };
    }
    /**
     * ⭐ #583：给 `toolCall` 补上「它什么时候开始跑的」。
     *
     * 没有这个，running 期间界面上只有「运行中…」，
     * 用户**无法区分**「跑了 3 秒」和「卡了 3 分钟」—— 而这两种情况的反应完全相反。
     *
     * ⚠️ 不需要单独的 Map：`toolResult` 到达时 `elapsedMs` 已经是**上游算好
     * 的真值**，`startedAt` 当场作废，不清理也不会泄漏（它只是躺在事件/part 上）。
     */
    if (e.type === "toolCall") {
      return { ...e, startedAt: performance.now() };
    }
    if (e.type === "done") {
      const t0 = turnStartedAt.get(e.turnId);
      turnStartedAt.delete(e.turnId);
      // 没记到起点（比如中途重连）⇒ 不编一个数，让它缺席
      if (t0 === undefined) return e;
      return { ...e, elapsedMs: Math.round(performance.now() - t0) };
    }
    /*
     * ⚠️ `error` 也是终点 —— 必须同样清理起点（2026-11-09 补）
     *
     * 原来只清了 `done`。一轮以 error 结束 ⇒ `turnStartedAt` 里那个 key
     * **永远残留**（同一个 Map 泄漏，一两轮看不出来，跑一天就是几千条）。
     *
     * ⚠️ **不清就顺手算出耗时**：错误轮次同样该显示"跑了多久"，
     * 而且这样「执行中 → 出错」的切换跟「执行中 → 完成」是同一条路径，
     * 不用为错误态单独写一套。
     */
    if (e.type === "error") {
      const t0 = turnStartedAt.get(e.turnId);
      turnStartedAt.delete(e.turnId);
      if (t0 === undefined) return e;
      return { ...e, elapsedMs: Math.round(performance.now() - t0) };
    }
    return e;
  }

  /**
   * 这一轮**开始于什么时候**（`performance.now()` 基准，`turnStart` 那一刻）。
   *
   * 给 `<ElapsedTicker>` 用：执行中靠它算「已经跑了多久」。
   * 没有就返回 `undefined` —— 让调用方**不显示**，而不是编一个 0。
   *
   * ⚠️ **不要把起点塞进消息对象**：那个对象会进历史/缓存路径，
   *    多一个「只对实时消息有意义」的字段，早晚有人拿它当持久数据用。
   *    走这个取值函数，语义边界就钉死在「运行时私有状态」上。
   *
   * ⚠️ 这个 Map **不是 `$state`** ⇒ 它本身不触发重渲染。
   *    但 `turnStart` 会推动 reducer 更新消息 ⇒ 组件重渲染时会重新读它。
   *    顺序有保证：`enrich()` 先 `set`，之后才 `applyEvent`。
   */
  function turnStartOf(turnId: string): number | undefined {
    return turnStartedAt.get(turnId);
  }

  function disconnect() {
    unlisten?.();
    unlisten = null;
    // ⚠️ **提交而不是丢弃**：手上那批增量是真实内容，丢掉就是正文少一截。
    flush();
  }

  function send(text: string) {
    // ⭐ **气泡先生成**（2026-10-24 煊定）：用户点发送那一刻界面就要有反应。
    //    后端 `submit` 只是投进队列，runtime 什么时候真的跑那一轮不归前端管
    //    （它有土狼时间合并连续输入）—— 所以不能等 `start` 事件才画气泡。
    const entry = current();
    if (entry) {
      byAgent = {
        ...byAgent,
        [agentId]: {
          ...entry,
          state: appendUser(entry.state, text, `u-${Date.now()}`),
        },
      };
    } else {
      // 没有条目 = 还没进过任何会话。消息照样要投递（下面会报 agentId 缺失）
      console.error("[chat] send 时当前 agent 没有对话态 —— 气泡不会显示");
    }

    if (!agentId) {
      // ⚠️ 没有 agent 就没有对话对象 —— 说出来，别静默丢弃。
      //    （静默丢弃 = 用户以为发了，实际啥也没发生）
      console.error("[chat] send 被调用但没有 agentId —— 消息没有投递");
      return;
    }
    // 真后端会以事件流回应；mock 下事件由播放器显式推
    void ipc.call("agentSubmitMessage", { agentId, text });
  }

  /**
   * ⭐ **点「继续」** —— 发一条 **`system`** 输入驱动新一轮（#276）。
   *
   * ## ⚠️ 为什么不复用 `send()`
   *
   * `send()` 会 **appendUser**（在界面上加一条用户气泡）。而「继续」是
   * **人点的按钮，不是人打的字** —— 它不该在聊天记录里长成一个用户气泡，
   * 否则用户会看到一句自己从没说过的话，而且下次翻记录时无法分辨。
   *
   * ⇒ 这里**刻意不碰 UI 状态**：气泡由后端事件流决定（`origin === "injected"`
   * 的那条不会被画成用户气泡）。前端不自作主张先加一个。
   *
   * ## 为什么不重发上一条 user 消息
   *
   * 上游中断的语义是「保留吐到一半的 turn + 强行闭合 + 落盘 raw」——
   * 干到一半的东西**早就在上下文里了**。重发会让同一份输入出现两次。
   *
   * ⇒ 这个按钮的语义是「**接着说**」，不是「重新来一次」。
   *
   * @param agentId 目标 agent
   * @param text 要说的话。缺省由调用方给（当前是「用户点击了「继续」，请接着往下做。」）
   */
  function submitContinue(agentId: string, text: string): void {
    if (!agentId) {
      console.error("[chat] submitContinue 被调用但没有 agentId —— 没有投递");
      return;
    }
    // ⚠️ `origin: "system"` 是本函数的**全部要点**：
    //    上游 `Input::System` ⇒ `Origin::Injected` ⇒ 前端不画用户气泡。
    //    只打长度不打正文（隐私，跟 Rust 侧日志一个口径）。
    console.info(`[chat] 继续（agentId=${agentId}, ${text.length} 字, origin=system）`);
    void ipc.call("agentSubmitMessage", { agentId, text, origin: "system" });
  }

  /**
   * 用户按 STOP —— **只发请求，不改状态**。
   *
   * ⚠️ 改状态是 `done` 事件的事：
   *    内核在**下一个检查点**才发现这个请求，那期间还可能有增量涌进来。
   *    这里要是顺手把 `status` 置成 `done`，就会出现「界面说停了，字还在冒」。
   *
   * 判据：**状态由事件驱动，不由本地动作驱动。**
   */
  function stop() {
    if (!agentId) {
      console.error("[chat] stop 被调用但没有 agentId —— 停止请求没有投递");
      return;
    }
    // 当前没在跑时按也算成功（正常竞态），所以不用先查 agentIsBusy
    void ipc.call("agentAbort", { agentId });
  }

  /**
   * 切换 agent（App 在会话切换时调）。
   *
   * ⚠️ **不碰已有条目** —— 这就是「切走不丢」的全部实现：
   * 那份 state 留在 `byAgent` 里继续被事件喂着，切回来直接拿。
   */
  function setAgent(id: string) {
    agentId = id;
    if (!byAgent[id]) {
      byAgent = { ...byAgent, [id]: blankChat() };
    }
  }

  /**
   * 从事件流直接吃一个事件（mock 回放 / 测试用）。
   *
   * ⚠️ 跟 `route()` 的区别：这里**没有归属**可依（夹具只描述一个 agent 的剧本），
   * 所以补上当前 agent。真链路走 `route()`，那里缺 `agentId` 是要丢弃的。
   */
  function feed(e: AgentStreamEvent) {
    if (!current()) return;
    const owned = enrich(e.agentId ? e : { ...e, agentId });
    if (isBulk(owned)) {
      enqueueBulk(agentId, owned);
      return;
    }
    // ⚠️ 跟 `route` 同一条纪律：结构事件先结算手上的增量
    flush();
    applyNow(agentId, owned);
  }

  /** 清空**当前 agent** 的对话态（开发场景墙 / 重放用） */
  function reset() {
    if (!agentId) return;
    // ⚠️ 必须先结算：不则会变成「清空之后又把旧增量追回空 state」
    flush();
    byAgent = { ...byAgent, [agentId]: blankChat() };
    turnStartedAt.clear();
  }

  /**
   * 用历史消息对齐**当前 agent**（首次打开 / 显式刷新时用）。
   *
   * ## ⚠️ 不是「整体替换」—— 会**保留库里还没有的那部分**
   *
   * 首次打开一个**正在跑**的 agent 时，`agentGetRecentTurns` 那几百毫秒里
   * 事件已经在流了（`turnStart` 已到）。直接替换会把那半截抹掉。
   *
   * 判据：库里的 id 是 `hist:{turn.id}#m{i}`，实时的是 `{agent}#{turn}`
   * （见 `history.ts` 的 id 来历）—— **两套 id 空间天然不撞**，
   * 所以「按 id 差集」就是「库里还没有的」。
   *
   * ⚠️ **已知边界**：如果那一轮在切走期间**跑完并落盘**了，库里会有它
   * （`hist:` 前缀），而缓存里也有（实时 id）⇒ 这里会**重复显示**。
   * ⇒ 所以 `App.svelte` 的 `loadMessages` 在「已 `hydrated`」时**根本不调这里**
   * （切回来直接用内存态）。这条注释是那个决定的前提，别只改一边。
   */
  function load(
    target: string,
    messages: ChatMessage[],
    meta: { oldestCursor?: number; hasOlder: boolean },
  ) {
    // ⚠️ 先结算：下面那行「保留库里没有的 live」读的就是 state，
    //    手上没提交的增量不算进去 ⇒ 会把那半截当成「库里也没有」而丢掉。
    flush();
    // ⚠️⚠️ **`target` 是显式参数，不是「当前 agent」**（2026-11-04 修）。
    //
    // `loadMessages` 是异步的（`agentGetRecentTurns` 几百毫秒）。那期间
    // 用户完全可以切走 —— 如果用「当前 agentId」写，**t1 的历史会写进 t2**。
    // （实测过：CDP 里造完这个场景，切回 adai 看到的是 3 条历史 + 半截消失，
    //   因为启动时那次 load 落到了别的 agent 头上。）
    //
    // 判据：**数据是给谁拉的，就写进谁** —— 跟「当前在看谁」是两件事。
    const entry = byAgent[target] ?? blankChat();
    const inDb = new Set(messages.map((m) => m.id));
    const live = entry.state.messages.filter((m) => !inDb.has(m.id));
    byAgent = {
      ...byAgent,
      [target]: {
        state: { messages: [...messages, ...live] },
        hydrated: true,
        oldestCursor: meta.oldestCursor,
        hasOlder: meta.hasOlder,
      },
    };
  }

  /**
   * 把更老的消息**插到前面**（虚拟列表「加载更老」用）。
   *
   * ⚠️ 不能直接用 `load([...older, ...messages])` 之外的写法：
   * **必须换新数组**，Svelte 5 才认得出变了（原地 unshift 不触发更新）。
   */
  function prepend(
    target: string,
    older: ChatMessage[],
    meta: { oldestCursor?: number; hasOlder: boolean },
  ) {
    // ⚠️ 同 `load`：待提交的增量得先落到 state，否则「插到前面」的基准是旧的
    flush();
    // ⚠️ 同 `load`：`target` 显式给 —— 翻页期间切走，插的必须是原来那个 agent。
    const entry = byAgent[target];
    if (!entry) return;
    byAgent = {
      ...byAgent,
      [target]: {
        ...entry,
        // ⚠️ `older` 为空也要更新 meta —— 「翻到头了」这个事实得记住，
        //    否则切回来按钮又出现，点一次白跑一次 IPC。
        state:
          older.length === 0
            ? entry.state
            : { messages: [...older, ...entry.state.messages] },
        oldestCursor: meta.oldestCursor,
        hasOlder: meta.hasOlder,
      },
    };
  }

  /**
   * 这个 agent 的对话态**是否已经从库里对齐过**。
   *
   * `App.loadMessages` 用它决定「要不要拉库」—— 已对齐时**通常**直接用内存那份
   * （那才是最全的：切走期间它一直在收事件）。见 `hasLiveStream` 的例外。
   */
  function isHydrated(id: string): boolean {
    return byAgent[id]?.hydrated === true;
  }

  /**
   * 这个 agent **此刻有没有正在吐的半截**。
   *
   * # 为什么要问这个
   *
   * `App.loadMessages` 在「已 hydrated」时通常不重新拉库 —— 因为**库里没有半截**
   * （落盘在**一轮结束后**才完整）。重新拉库会把正在吐的那段抹掉（#156 原始症状）。
   *
   * ⚠️ 但那是**流式期间**才成立的例外，不是「永远不重置」的理由。
   *    煊 2026-11-08 定的语义是：
   *
   * > 每次切 agent 聊天都只显示 30 轮，相当于做了一次重置 ——
   * > 不会把之前 load 的 120 条也赖在 DOM 里不走。
   *
   * ⇒ 分工：**有半截 ⇒ 保住内存（这条）；没半截 ⇒ 允许重置（返 `false`）**。
   *
   * # ⭐⭐ 判据：**重置是内存回收，不是每次切换都必须发生的语义**
   *
   * 煊 2026-11-08 补的这句话，把「有半截时历史会留着」从**缺陷**重新定性为**正确行为**：
   *
   * > 重置本来就是一种内存回收，不需要高频，实际合适的时候触发就行。
   *
   * 两层含义，都很重要：
   *
   * 1. **不用执着于「每次切都必须干净」** —— 内存回收看的是「什么时候合适」，
   *    不是「有没有漏掉一次」。漏掉一次不积累任何债务：下次切换照样会收。
   * 2. **保住半截恰好也是成本更低的那个选择** —— 重拉库要付 IPC，
   *    还可能重建 DOM；而历史多留一会儿几乎零成本。
   *
   * ⚠️ 所以**别把「有半截时历史还在」当 bug 修掉**。
   *    它不是没做到，是**故意不做** —— 为了不丢正在吐的内容。
   *    谁要改，先回答：重拉库时那半截从哪来？（答案是：哪都来不了）
   */
  function hasLiveStream(id: string): boolean {
    const msgs = byAgent[id]?.state.messages;
    if (!msgs) return false;
    return msgs.some((m) => m.kind === "assistant" && m.status === "streaming");
  }

  /**
   * ⭐ **这个 agent 最后一个 assistant 轮次**（不管在跑还是早跑完了）。
   *
   * ## 为什么需要它（`hasLiveStream` 不够了）
   *
   * 头像状态机（`$lib/avatar/phase.ts`）要从 `iters[].parts[].status`
   * 判断「在推理」还是「在跑工具」—— 一个布尔回答不了。
   *
   * ## 为什么返回最后一个，而不是「只看在跑的」
   *
   * 判据是纯函数的事：`livePhaseOf` 遇到 `status !== "streaming"` 返回 `idle`。
   * 这里多一刀过滤会**丢掉「刚结束」的那个人是谁** ——
   * 而「刚结束」正是边沿检测要的（`endedWith` 要读它的 `status`）。
   *
   * ⚠️ 找不到就是 `null`，**别兜底造一个空 turn** ——
   *    `null` 的含义是「没有这一轮」，空 turn 的含义是「跑了一轮但什么都没说」，
   *    两者在 `endedWith` 里会给出不同的答案（`null` vs `ok`）。
   */
  function lastAssistant(id: string): AssistantTurn | null {
    const msgs = byAgent[id]?.state.messages;
    if (!msgs) return null;
    for (let i = msgs.length - 1; i >= 0; i--) {
      const m = msgs[i];
      if (m.kind === "assistant") return m;
    }
    return null;
  }

  /**
   * ⭐ **重置**成给定的一批消息（**整体替换**，不跟内存合并）。
   *
   * ## 跟 `load()` 的区别（这不是重复函数，语义不同）
   *
   * | | `load()` | `loadFresh()` |
   * |---|---|---|
   * | 内存里已有的消息 | **保留**（库里没有的 `live` 那部分） | **丢弃** |
   * | 用途 | 首次打开 / 从没对齐过 | **切回来时重置**（煊 2026-11-08） |
   *
   * ⚠️ `load()` 那套「合并 + 按 id 去重」是为「切回来不重新拉库」写的；
   *    现在要的是**重置**，合并反而是错的 —— 被合并进来的正是要丢掉的历史。
   *
   * ⚠️ 调用方**必须先确认没有半截**（`hasLiveStream === false`），
   *    否则会把正在吐的那段丢掉。这个前提不在函数里强制，
   *    是因为 store 不该替调用方决定「什么情况算安全」。
   */
  function loadFresh(
    target: string,
    messages: ChatMessage[],
    meta: { oldestCursor?: number; hasOlder: boolean },
  ) {
    // ⚠️ 先结算：否则「整体替换」之后旧增量再追进来，而下一轮 `turnStart`
    //    早就在它前面了 ⇒ 正文跑到别的轮次上。
    flush();
    byAgent = {
      ...byAgent,
      [target]: {
        state: { messages },
        hydrated: true,
        oldestCursor: meta.oldestCursor,
        hasOlder: meta.hasOlder,
      },
    };
  }

  return {
    get agentId() {
      return agentId;
    },
    setAgent,
    get messages() {
      return (current()?.state.messages ?? emptyState.messages);
    },
    /** 当前 agent 有没有更老的轮次（「加载更老」按钮） */
    get hasOlder() {
      return current()?.hasOlder ?? false;
    },
    /** 当前 agent「加载更老」的游标 */
    get oldestCursor() {
      return current()?.oldestCursor;
    },
    /**
     * 这一轮开始于什么时候（`performance.now()` 基准）。
     *
     * 给 `<ElapsedTicker>` 算「执行中已经跑了多久」。没有就 `undefined`
     * （历史消息 / 中途重连都可能是这个情况）⇒ 调用方不显示，不编数。
     */
    turnStartOf,
    isHydrated,
    hasLiveStream,
    lastAssistant,
    connect,
    disconnect,
    send,
    /** ⭐ 点「继续」—— 发 system 输入驱动新一轮（#276）。不加用户气泡。 */
    submitContinue,
    stop,
    feed,
    reset,
    load,
    loadFresh,
    prepend,
  };
}
