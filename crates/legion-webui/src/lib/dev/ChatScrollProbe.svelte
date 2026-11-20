<script lang="ts">
  /**
   * 🔬 **切会话落位 probe**（issue #191）—— 最小挂载页。
   *
   * ## 为什么需要它
   *
   * #191 的毛病是「切到长会话后视口不在底部」。真机上 agent 看不见视口，
   * 而快通道（浏览器）里没有真数据 ⇒ 两头都够不着。
   *
   * ⇒ 把 **ChatView 原样**挂到一个真滚动容器里，喂**合成消息**，
   *   用 CDP 读几何。判据同 frontend-dev skill §「验证 UI 要写最小挂载页」：
   *   **引真组件、真样式，不手抄逻辑**。
   *
   * ## 它模拟的是什么（跟真链路的对应）
   *
   * 真链路（`App.svelte` → `chatStore`）切 agent 的顺序是：
   *
   * ```text
   * ① setAgent(id)      → agentId 变 ⇒ ChatView 的 resetKey 变、messages 变成该 agent 的缓存（通常是空）
   * ② loadMessages()    → 异步（几百 ms）⇒ messages 稍后才到
   * ```
   *
   * 本页 `switchTo()` 逐字复刻这个顺序（`?order=reset-first`，默认），
   * 另给 `?order=together`（两个一起变）做对照 —— 两种顺序可能对应不同的失败形态。
   *
   * ## ⭐⭐ 两个**必须**带的参数（不带就验不出东西）
   *
   * | 参数 | 为什么 |
   * |---|---|
   * | `?noanchor=1` | **关掉 scroll anchoring**。Chromium 有它，WebKit 没有 —— 不关的话 Blink 会替我们兜住，**bug 复现不出来**（假绿） |
   * | `?fixture=/dev-fixture-xxx.json` | **真数据**。合成消息的高度分布是假的，而这条 bug 的量级完全由「真实均值 − 120」决定 |
   *
   * ## 夹具怎么生成（⚠️ **用户数据，不入库**，`.gitignore` 已挡住）
   *
   * ```python
   * # 从 ~/.legion/legion.db 取某个 agent 最近 30 轮（= 前端 agentGetRecentTurns 的默认值），
   * # 拼成 StoredTurn[] JSON 存到 public/dev-fixture-<agent>.json
   * # 字段：id / agentId / startedAt / cursor / messages[{role,origin,content,parts,toolCalls,...}]
   * # ⚠️ 必须走真组装函数 turnsToChatMessages()，别在 Python 里自己拼 ChatMessage
   * ```
   */
  import ChatView from "$lib/components/ChatView.svelte";
  import type { ChatMessage, StoredTurn } from "$lib/ipc";
  import { turnsToChatMessages } from "$lib/chat/history";
  import { isStreaming } from "$lib/chat/reducer";

  let scrollEl = $state<HTMLElement | null>(null);
  let messages = $state<ChatMessage[]>([]);
  let resetKey = $state("");
  let atBottom = $state(true);
  let jumpToBottom = $state<() => void>(() => {});

  const order =
    typeof location !== "undefined"
      ? (new URLSearchParams(location.search).get("order") ?? "reset-first")
      : "reset-first";
  /** 消息到达的延迟（ms）—— 模拟 `agentGetRecentTurns` 那几百毫秒 */
  const arrivalMs =
    typeof location !== "undefined"
      ? Number(new URLSearchParams(location.search).get("arrival") ?? 60)
      : 60;

  // ── 合成消息：高度分布模仿真数据（多数短、少数很长） ──
  //
  // 判据：**要能造出「首屏均值 ≠ AVG_ROW_H(120)」**，否则 freezeFallback 不改变
  // fallback，spacer 不会二次膨胀，bug 就复现不出来。
  // ⚠️ **必须让首屏均值 > AVG_ROW_H(120)**：真实数据实测均值 242。
  //    第一版用了 [1..21] 的轻分布，实测均值 94 < 120 ⇒ spacer 反而**缩小**
  //    ⇒ 浏览器把 scrollTop 一钳位就还在底部 ⇒ **bug 复现不出来**（假绿）。
  //    （这正是「测试数据的形状只覆盖一条路径时绿灯是假的」。）
  const LINES = [2, 3, 4, 5, 6, 7, 8, 9, 11, 13, 16, 21, 30];
  function linesOf(i: number): number {
    // 确定性伪随机（LCG），同一 index 每次都一样 ⇒ 结果可复现
    let x = (i * 1103515245 + 12345) >>> 0;
    x = (x ^ (x >>> 13)) >>> 0;
    return LINES[x % LINES.length];
  }

  const TALL =
    typeof location !== "undefined" && new URLSearchParams(location.search).has("tall");

  const PARA =
    "这是一条合成消息，用来撑出真实的高度分布。虚拟列表按估算高度铺 spacer，" +
    "真实高度与估算的差额就是这次要量的东西。";

  function build(agentId: string, n: number): ChatMessage[] {
    const out: ChatMessage[] = [];
    for (let i = 0; i < n; i++) {
      const lines = linesOf(i);
      const text = Array.from({ length: lines }, (_, k) => `${PARA}（第 ${k + 1} 段）`).join("\n\n");
      if (i % 2 === 0) {
        out.push({ kind: "user", id: `${agentId}:u${i}`, text: text.slice(0, 40 + lines * 12) });
      } else {
        out.push({
          kind: "assistant",
          id: `${agentId}:a${i}`,
          iters: [{ index: 1, parts: [{ kind: "text", text, status: "done" }] }],
          status: "done",
        });
      }
    }

    /*
     * ⚠️⚠️ `?tall=1` —— **把最后一条 assistant 撑到比视口高**。
     *
     * ## 不加这个参数，`snapToTurnStart` 那一族**永远验不出来**（假绿）
     *
     * 实测（2026-11-20）：合成消息的最后一条只有 ~450px，而视口 785px
     * ⇒ 静止在底部时「本轮最后一条 user」**本来就在视口里**（delta=+338）
     * ⇒ `snapToTurnStart` 的**闸门 1**（滚过去装不满一屏就别滚）正确地拦掉。
     * ⇒ 量到的永远是 `gapToBottom=0`，看起来「修好了」，其实它压根没动手。
     *
     * 真实场景不是这样：agent 的总结动辄几千 px，本轮提问远在视口之上 ——
     * **那才是它会在真机上跳起来的前提**。
     */
    if (TALL) {
      const last = out[out.length - 1];
      if (last?.kind === "assistant") {
        const text = Array.from({ length: 120 }, (_, k) => `${PARA}（第 ${k + 1} 段）`).join("\n\n");
        out[out.length - 1] = {
          ...last,
          iters: [{ index: 1, parts: [{ kind: "text", text, status: "done" }] }],
        };
      }
    }
    return out;
  }

  const sessions = new Map<string, ChatMessage[]>();

  /**
   * ⭐ **真数据夹具**（`?fixture=/dev-fixture-t1.json`）。
   *
   * 合成消息只能验机制，验不了「真实高度分布下会不会触发」——
   * 而 #191 的整个判定都建立在真实高度上（spacer 膨胀量 = 条数 × (真实均值 − 120)）。
   * ⇒ 把 `~/.legion/legion.db` 里真会话的 `StoredTurn[]` 导出来，走**真组装函数**
   *   `turnsToChatMessages()`，跟真链路逐字同形。
   */
  let realTurns: ChatMessage[] | null = null;
  const fixtureUrl =
    typeof location !== "undefined"
      ? new URLSearchParams(location.search).get("fixture")
      : null;

  let fixtureState = $state<"idle" | "loading" | "ready" | "error">("idle");
  let fixtureError = $state("");

  /** 加载夹具（CDP 里 `await window.__probe.load()`；带 `?fixture=` 时也自动加载一次） */
  async function load(): Promise<{ state: string; count: number; error?: string }> {
    if (!fixtureUrl) return { state: "idle", count: 0 };
    if (fixtureState === "ready") return { state: fixtureState, count: realTurns?.length ?? 0 };
    fixtureState = "loading";
    try {
      const res = await fetch(fixtureUrl);
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const turns = (await res.json()) as StoredTurn[];
      realTurns = turnsToChatMessages(turns);
      fixtureState = "ready";
      return { state: fixtureState, count: realTurns.length };
    } catch (e) {
      fixtureState = "error";
      fixtureError = String(e);
      return { state: fixtureState, count: 0, error: fixtureError };
    }
  }

  /** 夹具属于哪个 agent（别的 agent 走合成数据，用来做「短会话」对照） */
  const FIXTURE_AGENT = "t1";

  async function session(agentId: string, n: number): Promise<ChatMessage[]> {
    if (fixtureUrl && agentId === FIXTURE_AGENT) {
      if (!realTurns) await load();
      if (realTurns) return realTurns;
    }
    if (!sessions.has(agentId)) sessions.set(agentId, build(agentId, n));
    return sessions.get(agentId)!;
  }

  // ── 对外 API（CDP 用） ──
  function measure() {
    const el = scrollEl;
    if (!el) return null;
    const spacers = el.querySelectorAll<HTMLElement>(".spacer");
    // ⚠️ 用 `> .chat > .row`：消息气泡内部也有 `.row`（工具块），
    //    写成后代选择器会把它们一起数进去（实测 31 条数出 62 个）。
    const rows = [...el.querySelectorAll<HTMLElement>(":scope > .chat > .row")];
    return {
      scrollH: Math.round(el.scrollHeight),
      scrollTop: Math.round(el.scrollTop),
      viewH: Math.round(el.clientHeight),
      /** 离底多少 px —— **> 0 且本该吸底 = bug** */
      gapToBottom: Math.round(el.scrollHeight - el.scrollTop - el.clientHeight),
      topSpacer: Math.round(spacers[0]?.getBoundingClientRect().height ?? 0),
      bottomSpacer: Math.round(spacers[1]?.getBoundingClientRect().height ?? 0),
      rows: rows.length,
      firstRow: rows[0]?.dataset.mid ?? null,
      lastRow: rows[rows.length - 1]?.dataset.mid ?? null,
      total: messages.length,
      resetKey,
      atBottom,
      /**
       * ⭐ 「这个会话是不是在流式」—— **量出来的，不是猜的**。
       *
       * 没有它就无法证明「对照组确实只差这一个变量」：
       * 看到一个 gapToBottom=0 时，你分不清是「修好了」还是「根本没在流」。
       */
      streaming: isStreaming(messages),
    };
  }

  /**
   * ⭐⭐ **关掉 scroll anchoring**（`?noanchor=1`）—— **模拟 WKWebView**。
   *
   * ## 为什么必须关
   *
   * 实测（2026-11-05）：同一份真数据，在 Edge/Chromium 里**复现不出** #191 ——
   * spacer 二次膨胀 +23,967px 时，Chromium 的 scroll anchoring 自动把
   * `scrollTop` 也推了 +23,967 ⇒ 始终贴底。
   *
   * **而 WebKit（macOS 的 WKWebView）根本没有实现 scroll anchoring**
   * （`overflow-anchor` 是 Blink 的特性）。真机上没人替我们兜，
   * `scrollTop` 停在原地 ⇒ 视口落在「窗口区内但偏上」的位置 ⇒ 看到旧消息。
   *
   * ⇒ 快通道是 Chromium，**结构上就看不到这个 bug**。关掉 anchoring 才是同形环境。
   * 判据同 skill：「查证环境必须跟真环境同形，否则验的是别的东西。」
   */
  const NO_ANCHOR =
    typeof location !== "undefined" && new URLSearchParams(location.search).has("noanchor");

  /** `?midscroll=1` —— 在高度定格前滚到中间，验「停在中途」不被甩走 */
  const MIDSCROLL =
    typeof location !== "undefined" && new URLSearchParams(location.search).has("midscroll");
  let midAnchorBefore: { id: string | null; offset: number } | null = null;

  $effect(() => {
    if (!scrollEl) return;
    scrollEl.style.overflowAnchor = NO_ANCHOR ? "none" : "";
  });

  /** 视口里**第一条可见消息**（id + 它离容器顶多少 px）—— 用来判「内容有没有跳」 */
  function firstVisible(): { id: string | null; offset: number } | null {
    const el = scrollEl;
    if (!el) return null;
    const top = el.getBoundingClientRect().top;
    for (const r of el.querySelectorAll<HTMLElement>(":scope > .chat > .row")) {
      const b = r.getBoundingClientRect();
      if (b.bottom - top > 1) {
        return { id: r.dataset.mid ?? null, offset: Math.round(b.top - top) };
      }
    }
    return null;
  }

  /** 等到「稳定」：连续两次 rAF 之间几何不再变（最多等 maxMs） */
  async function settle(maxMs = 1200): Promise<Record<string, unknown>> {
    const t0 = performance.now();
    let prev = JSON.stringify(measure());
    while (performance.now() - t0 < maxMs) {
      await new Promise((r) => requestAnimationFrame(() => r(null)));
      await new Promise((r) => requestAnimationFrame(() => r(null)));
      const cur = JSON.stringify(measure());
      if (cur === prev) break;
      prev = cur;
    }
    return measure()!;
  }

  /**
   * 切会话（复刻真链路顺序）。
   *
   * @param agentId 目标会话
   * @param n 该会话有多少条消息（首次调用时生成）
   */
  async function switchTo(agentId: string, n: number) {
    const target = await session(agentId, n);
    const log: Record<string, unknown>[] = [];

    if (order === "together") {
      messages = target;
      resetKey = agentId;
    } else {
      // ① resetKey 先变（真链路：setAgent），messages 变成「该 agent 的缓存」= 空
      messages = [];
      resetKey = agentId;
      await new Promise((r) => setTimeout(r, 0));
      log.push({ step: "resetOnly", ...measure() });
      // ② 历史异步到达
      await new Promise((r) => setTimeout(r, arrivalMs));
      messages = target;

      // ②' `?midscroll=1` —— 在「高度定格」之前把用户放到**中间**，
      //     验「停在中间看历史时冻结发生」不会把人甩走（也不会反向双移）。
      //     定格实测发生在 ~150ms（真数据 62 条），这里在 100ms 动手。
      if (MIDSCROLL) {
        await new Promise((r) => setTimeout(r, 100));
        if (scrollEl) scrollEl.scrollTop = Math.round((scrollEl.scrollHeight - scrollEl.clientHeight) * 0.3);
        midAnchorBefore = firstVisible();
      }
    }

    // ③ 到达后按时间轴采样 —— 看 scrollTop 跟不跟得上 scrollHeight
    const samples: { t: number; m: Record<string, unknown> }[] = [];
    const t0 = performance.now();
    for (const ms of [0, 16, 33, 66, 150, 400, 900]) {
      const wait = ms - (performance.now() - t0);
      if (wait > 0) await new Promise((r) => setTimeout(r, wait));
      samples.push({ t: ms, m: measure()! });
    }
    const settled = await settle();
    return {
      order,
      arrivalMs,
      log,
      samples,
      settled,
      // 只在 `?midscroll=1` 时有值：冻结前后「视口里第一条」是否还是同一条、位置有没有漂
      midAnchor: MIDSCROLL ? { before: midAnchorBefore, after: firstVisible() } : null,
    };
  }

  /**
   * ⭐⭐ **把当前会话摆成「正在流式」/ 摆回「已完成」** —— 复现 #717 用的。
   *
   * ## 为什么需要它
   *
   * #717 的对照组只有**一个变量**：源会话切走时是不是 streaming。
   * 而这个页面造的消息一律 `status: "done"` ⇒ 那个变量拨不动 ⇒ 那一族验不了。
   *
   * ⚠️ **只翻状态、不追加内容**：那条 bug 的触发点是 `isStreaming` 的**边沿**，
   * 不是「内容长高了」。内容长高那一路由 `roContent` 管，是另一条链路 ——
   * 把两件事掺在一起就分不清是谁的锅。
   *
   * ⚠️ 用**替换数组**而不是原地改：原地改不触发 Svelte 的 prop 更新，
   * 量到的会是「什么都没发生的绿」。
   *
   * ⚠️ 只改 `messages`、**不改 `sessions` 缓存** —— 所以切走再切回来会拿到
   * 干净的 done 版本。要重新造流式状态就再调一次。
   */
  async function setStreaming(on: boolean) {
    const next = messages.slice();
    for (let i = next.length - 1; i >= 0; i--) {
      const m = next[i];
      if (m.kind === "assistant") {
        next[i] = { ...m, status: on ? "streaming" : "done" };
        break;
      }
    }
    messages = next;
    await new Promise((r) => requestAnimationFrame(() => r(null)));
    return measure();
  }

  /**
   * ⭐⭐ **滚动挪窗口**探针 —— 量「窗口挪动时内容跳不跳」。
   *
   * ## 为什么要它
   *
   * 怀疑过「滚动挪窗口时没钉视口 ⇒ 内容跳 ⇒ 闪」。
   *
   * ⚠️ **两次测量的结论不一致，别拿它当定论**（2026-11-06）：
   *
   * | 时机 | 结论 | 记在哪 |
   * |---|---|---|
   * | **修之前**（`onScrollMove` 裸调 `applySpacers()`） | 有跳，−1531 / +2432 / −1666 px | `ChatView.svelte` 的实测表 |
   * | **修之后**（调 `reapplySpacersKeepingViewport`） | 不跳 | 本文件 |
   *
   * ⇒ 也就是「补丁有效」，不是「怀疑错了」。但**两次都是我自己的记录，
   * 没有第三方复现** —— 下次怀疑时直接跑 `scrollTest()` 当场量，别引这段文字。
   *
   * 保留这个探针是为了**下次怀疑时能当场复验**，不是因为它现在报红。
   *
   * ## 判据（精确，不靠肉眼）
   *
   * 盯住**一条固定 id 的消息**（不是「第 N 行」—— 窗口一挪位置就换人了），
   * 记它在**文档**里的位置和**视口**里的位置：
   *
   * ```text
   * 文档位置变化 = 0          ⇒ 布局连续，没跳
   * 视口位移 == 用户滚动量    ⇒ 用户看到的就是他滚的，没多移
   * ```
   *
   * ## ⚠️ 两个必须
   *
   * | 必须 | 为什么 |
   * |---|---|
   * | `?noanchor=1` | Chromium 有 scroll anchoring 会替我们兜住 ⇒ 假绿 |
   * | **冷缓存**（刚 `switchTo` 完就滚） | 缓存热了以后 spacer 全用实测值，布局天然连续，**bug 出不来** |
   *
   * @param step 每次往上滚多少 px
   * @param times 滚几次
   */
  async function scrollTest(step = 700, times = 60) {
    const el = scrollEl;
    if (!el) return { error: "没有滚动容器" };

    const rowsNow = () => [...el.querySelectorAll<HTMLElement>(":scope > .chat > .row")];
    const cTop = () => el.getBoundingClientRect().top;

    // ⭐ 固定 id：挑窗口**中间偏下**那条 —— 往上挪时它最后才被淘汰
    const rs0 = rowsNow();
    const watchId = rs0[Math.floor(rs0.length * 0.6)]?.dataset.mid ?? null;
    if (!watchId) return { error: "没有可跟踪的消息" };

    const snap = () => {
      const m = measure()!;
      const r = rowsNow().find((x) => x.dataset.mid === watchId) ?? null;
      return {
        scrollTop: Math.round(el.scrollTop),
        scrollH: m.scrollH,
        topSpacer: m.topSpacer,
        firstRow: m.firstRow,
        found: !!r,
        doc: r ? Math.round(r.getBoundingClientRect().top + el.scrollTop) : null,
        vp: r ? Math.round(r.getBoundingClientRect().top - cTop()) : null,
      };
    };

    const frames: Record<string, unknown>[] = [];
    let prev = snap();

    for (let i = 0; i < times; i++) {
      el.scrollTop = Math.max(0, el.scrollTop - step);
      // ⚠️ setTimeout 不用 rAF：窗口在后台时 rAF 被节流 ⇒ CDP 里会卡死（实测超时）
      await new Promise((r) => setTimeout(r, 70));
      const b = snap();
      const alive = prev.found && b.found;
      const scrollD = b.scrollTop - prev.scrollTop;
      frames.push({
        i,
        scrollD,
        scrollH_d: b.scrollH - prev.scrollH,
        topSpacer_d: b.topSpacer - prev.topSpacer,
        winMoved: b.firstRow !== prev.firstRow,
        alive,
        doc_d: alive ? b.doc! - prev.doc! : null,
        vp_d: alive ? b.vp! - prev.vp! : null,
        /** 期望 `vp_d === -scrollD`；差额就是用户多看到的位移 */
        jump: alive ? b.vp! - prev.vp! + scrollD : null,
      });
      prev = b;
      if (b.scrollTop <= 0) break;
    }

    const moved = frames.filter((f) => f.winMoved);
    const movedAlive = moved.filter((f) => f.alive);
    const jumps = movedAlive
      .map((f) => f.jump as number)
      .filter((j) => j !== 0);
    return {
      watchId,
      noAnchor: NO_ANCHOR,
      totalFrames: frames.length,
      windowMoves: moved.length,
      /** 窗口挪动**且**锚点幸存 —— 只有这些帧能判跳变 */
      movedAliveFrames: movedAlive,
      frames,
      /** 跳变清单（空 = 没跳） */
      jumps,
      /** 最大跳变（px）—— 0 才算对 */
      maxJump: jumps.length ? Math.max(...jumps.map(Math.abs)) : 0,
      /** 文档总高的最大漂移（px）—— 只影响滚动条，不影响内容 */
      maxScrollHdrift: Math.max(...frames.map((f) => Math.abs(f.scrollH_d as number))),
    };
  }

  $effect(() => {
    (window as unknown as { __probe?: unknown }).__probe = {
      switchTo,
      measure,
      settle,
      load,
      scrollTest,
      firstVisible,
      setStreaming,
      get fixture() {
        return { url: fixtureUrl, state: fixtureState, count: realTurns?.length ?? 0, error: fixtureError };
      },
      get order() {
        return order;
      },
    };
  });
</script>

<div class="probe-head">
  <b>#191 切会话落位 probe</b>
  <span>order={order} · arrival={arrivalMs}ms · total={messages.length} · key={resetKey || "(空)"}</span>
</div>

<!-- 真滚动容器：高度固定 800（≈ 真窗口消息区），ChatView 原样挂进去 -->
<div class="msgs scroll" bind:this={scrollEl}>
  <ChatView
    {messages}
    {resetKey}
    peerAvatar="AI"
    scrollEl={scrollEl}
    bind:atBottom
    bind:jumpToBottom
  />
</div>

<style>
  :global(body) {
    margin: 0;
    background: var(--sunken);
    color: var(--text-1);
    font: var(--fs-body) / 1.6 -apple-system, "PingFang SC", sans-serif;
  }
  .probe-head {
    padding: var(--sp-2) var(--sp-3);
    font-size: 11px;
    color: var(--text-3);
    border-bottom: 1px solid var(--border);
    display: flex;
    gap: var(--sp-2);
  }
  .probe-head b {
    color: var(--primary);
  }
  /* ⚠️ 必须 `overflow: auto` + 固定高度 —— 否则没有滚动容器，ChatView 退化成全量渲染 */
  .msgs {
    height: 800px;
    overflow-y: auto;
    padding: var(--sp-4);
  }
</style>
