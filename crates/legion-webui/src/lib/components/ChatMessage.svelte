<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { AssistantTurn, ChatMessage, Iter } from "$lib/chat/reducer";
  import { buildTrace, formatToolElapsed, type TraceEvent, type TraceTool } from "$lib/chat/trace";
  import MarkdownBody from "./MarkdownBody.svelte";

  let {
    message,
    /** 对方（assistant）的头像文字；缺省 "AI" */
    peerAvatar = "AI",
  }: { message: ChatMessage; peerAvatar?: string } = $props();

  /** 自己（user）靠右，对方（assistant）靠左 */
  const isUser = $derived(message.kind === "user");

  /**
   * ⭐⭐ **轨迹模型** —— 过程装窗里，汇报露外面。
   *
   * 判据与坑都在 `lib/chat/trace.ts` 的模块文档里（一份事实源，不在这儿抄）。
   */
  const trace = $derived(
    message.kind === "assistant" ? buildTrace(message) : undefined,
  );

  /**
   * ⭐⭐ **判据 ②：汇报边界冻结判定**（2026-11-08）
   *
   * ## 问题
   *
   * `buildTrace` 说「汇报 = 最后一个 iter 的 text，且那个 iter 没有工具」。
   * 但**流式时「最后一个 iter」一直在变** —— 新 iter 一开始，
   * 刚才露在外面的那段汇报就不再「最后」了 ⇒ `report` 变回 `undefined`
   * ⇒ 用户眼前的正文**被吸回窗里**，视觉上弹一下。
   *
   * ## 修法：一旦是汇报，就永远是汇报
   *
   * 记「这条消息已经认过的汇报」。只有 `message.id` 变了（换成另一条消息）
   * 才重置 —— 同一条消息流式过程中，认过的东西不反悔。
   *
   * ⚠️ 宁可偶尔多留一段在外面（如果判早了），也不要来回弹。
   */
  /**
   * ⚠️⚠️ 这个**故意不是 `$state`** —— 它是「记忆」，不是「渲染输入」。
   *
   * 踩过的坑（2026-11-08）：第一版写成 `$state` + 在 `$effect` 里读写它，
   * 结果 effect **依赖自己**（读 `memo.id` 又写 `memo`）⇒ 自触发死循环
   * ⇒ 整棵组件树渲染挂掉，页面显示「还没有消息」（messages 其实有数据）。
   *
   * 判据：**「记住上一帧的值」这类逻辑，不该进响应式系统。**
   */
  let memo: { id: string; iterIndex: number | undefined } = { id: "", iterIndex: undefined };

  /**
   * 露在窗外的正文 —— 判据 ②：**冻结判定**。
   *
   * 同一条消息里，`report` 只允许「从无到有」；一旦认过就不再反悔。
   * 只有 `message.id` 变了（换成另一条消息）才重新开始认。
   *
   * ⭐ 用 `$derived.by` 而不是 `$effect`：求值期间改非响应式变量是安全的，
   * 不会触发循环。
   */
  // ⭐⭐ 冻结的是「**哪个 iter 是汇报**」，不是「汇报的文字」
  const frozenReportIter = $derived.by(() => {
    if (message.kind !== "assistant") return undefined;
    const now = trace?.reportIterIndex;

    if (memo.id !== message.id) {
      // 换消息了：重新开始认
      memo = { id: message.id, iterIndex: now };
      return now;
    }
    // 同一条消息：只接受「从无到有」（认过就不反悔）
    if (memo.iterIndex === undefined && now !== undefined) {
      memo = { id: message.id, iterIndex: now };
      return now;
    }
    return memo.iterIndex;
  });

  /**
   * 汇报正文 —— **实时读**那个 iter 的 text。
   *
   * ⚠️⚠️ 这里必须实时读，不能存起来（2026-11-08 真机 bug）：
   *
   * 第一版把 report 字符串存进 memo，结果**流式时冻住了**：
   *
   * ```text
   * t=0.5s   report = "晚"         → memo.text = "晚"
   * t=3s     report = "晚上好。PR #247 已经合了…"
   *          reportText 仍然返回 "晚"    ← 页面只显示「晚上」两个字
   * ```
   *
   * 用户得切走 agent 再切回来（组件重建、memo 清零）才刷出来。
   *
   * ⇒ 冻结的应该是**判定**（哪个 iter 是汇报），内容必须跟着流式长。
   */
  const reportText = $derived.by(() => {
    if (message.kind !== "assistant") return undefined;
    const idx = frozenReportIter;
    if (idx === undefined) return undefined;

    const it = message.iters.find((i) => i.index === idx);
    if (!it) return trace?.report;

    const text = it.parts
      .filter((p) => p.kind === "text")
      .map((p) => (p.kind === "text" ? p.text : ""))
      .join("");
    return text === "" ? undefined : text;
  });

  /**
   * ⭐⭐ **折叠态 murmur 的位置** —— 停在哪一行。
   *
   * ## 正确行为（煊 2026-11-08 定）
   *
   * > 应该有新行那就快速翻到最新…没新行就停在那。
   *
   * ## 为什么不能是无条件动画
   *
   * 第一版是 `animation: mq-scroll 18s linear infinite` —— **永远在滚**。
   * 后果：**历史消息（早就结束的轮次）也在滚个不停，看着像还活着**。
   *
   * ⇒ 位置由这里算：
   *   - 有 N 行 ⇒ 顶到第 N 行（最后一行）
   *   - 行数不变 ⇒ translateY 不变 ⇒ **CSS transition 也不会动**
   *   - 新行来了 ⇒ 目标位移变大 ⇒ 滑一下
   *
   * 这就自然满足了「有新行才滚，没新行就停」——不需要额外的 timer 或状态。
   */
  const MQ_LINE_H = 16;

  /**
   * 只显示最后一行 ⇒ translateY(-(n-1) × 行高)。
   *
   * ⚠️ 用 `-100%` 不行：那是「整个列表高度」，多行时会滑出可视区。
   *    必须按**行数 × 行高**算，才能精确停在最后一行。
   */
  const mqTransform = $derived.by(() => {
    const n = trace?.murmurs.length ?? 0;
    if (n <= 1) return "translateY(0)";
    return "translateY(-" + (n - 1) * MQ_LINE_H + "px)";
  });

  /**
   * ⭐ **这条消息有没有被用户打断**（`aborted`）—— 消息级判断。
   *
   * ## 为什么必须消息级，不能逐个 iter 判（2026-10-31 真机反馈）
   *
   * `abort` 是 **turn 级**的事实（用户点「停止」= 整轮停掉），
   * 但它在 iter 上的落点只有**最后那一个**（不知道是第几个断的）。
   *
   * ⇒ 一个 turn 有 3 个 iter 时，前两个的 `endReason` 是 `undefined`。
   * 逐 iter 判的话：只有最后一个折叠，**前面几个思维链照旧摊开着** ——
   * 真机上就是这样，看起来像"修了一半"。
   *
   * ⚠️ 别改成「给每个 iter 都填 `endReason`」—— 那个字段还兼着
   * 显示「你打断了你」标记的职责（见下面 `{#if it.endReason}`），
   * 每个 iter 都填会让标记重复出现 N 次。
   */
  const isAborted = $derived(
    message.kind === "assistant" && message.iters.some((it) => it.endReason === "aborted"),
  );

  /**
   * 折叠态 / 展开态 —— **纯前端状态，不落库**。
   *
   * ⭐ 为什么可以不落库（2026-11-08 有明确答案了）：
   * 切 agent = 重置（#251），切回来会重新拉最近 10 轮并**整体替换**，
   * 所以「记住折叠状态」没有意义 —— 状态跟内容一起被重置了。
   */
  let open = $state(false);

  /** 用户点过 trace 头以后，就不再吃「默认展开」的自动行为 */
  let userToggled = $state(false);


  /**
   * **turn 总耗时**：`820ms` / `X秒` / `X分Y秒`。
   *
   * ⚠️ **缺席就不画** —— 历史消息从库里读回来可能没有这个数（`None` = 没测到），
   *    不给兜底、不编一个（宁可空着）。见 `showTotal`。
   *
   * ## ⚠️ 为什么有 `< 1s` 这一档（2026-10-27 修）
   *
   * 原来这里没有毫秒档，于是 0.4 秒会被四舍五入成**「0秒」** ——
   * **一个显示为 0 的真实数据**，用户会以为没花时间（或者是假的）。
   *
   * 当时的处理是「< 60s 整块不显示」把问题藏起来 —— 但那是
   * **为了遮一个格式化缺陷而丢掉真数据**，煊 2026-10-27 拍板去掉：
   * 「不用留门槛，画蛇添足」。
   *
   * ⇒ 现在补毫秒档，`< 1s` 显示 `820ms`，问题从根上没了，
   * 也就不需要门槛。
   *
   * ⚠️ 别拿它显示工具耗时 —— 见 `formatToolElapsed`（那个是毫秒级、不要「分」）。
   */
  function formatElapsed(ms: number): string {
    // < 1 秒：直接给毫秒，不四舍五入成「0秒」
    if (ms < 1000) return `${Math.round(ms)}ms`;
    const total = Math.round(ms / 1000);
    const m = Math.floor(total / 60);
    const s = total % 60;
    // ⚠️ 单位和语序都从文案表来（`{m}分{s}秒` / `{m}m {s}s`），不在代码里拼
    const c = t().chat;
    const fill = (tpl: string, vars: Record<string, number>) =>
      tpl.replace(/\{(\w+)\}/g, (_, k: string) => String(vars[k] ?? ""));
    if (m === 0) return fill(c.elapsedSec, { s });
    if (s === 0) return fill(c.elapsedMin, { m });
    return fill(c.elapsedMinSec, { m, s });
  }


  /**
   * 有耗时数据就显示 —— **没有门槛**。
   *
   * ⚠️ 唯一的条件是 `elapsedMs !== undefined`：
   *    - `undefined` = **没测到**（历史消息从库里读回来可能是 `null`）
   *    - `0` = 真的是 0 毫秒（不可能，但语义上该显示）
   *
   * 2026-10-27 之前这里是 `>= 60_000`，理由是「< 60s 没啥意义」。
   * 实际效果是**大部分轮次都不显示**，信息和没做一样；
   * 而且它遮的是一个格式化缺陷（< 1s 会显示「0秒」），
   * 那个缺陷现在在 `formatElapsed` 里修掉了 ⇒ 门槛没有存在理由。
   */
  const showTotal = $derived(
    message.kind === "assistant" && message.elapsedMs !== undefined,
  );

  /** IterDone.reason 的文案（Normal 不出现 ⇒ 不显示） */
  const reasonText: Record<NonNullable<Iter["endReason"]>, string> = {
    aborted: t().chat.reasonAborted,
    max_iterations: t().chat.reasonMaxIterations,
    failed: t().chat.reasonFailed,
  };
</script>

<!-- 左右分流：自己（user）靠右，对方（assistant）靠左 -->
<!-- ⚠️ 用 `message.kind === "assistant"` 直接判，不要用 `isUser` ——
     Svelte 的类型收窄只认直接的类型判据，`isUser`（$derived 布尔）收窄不了 -->
<div
  class="row"
  data-kind={message.kind}
  data-status={message.kind === "assistant" ? message.status : "done"}
>
  <span class="av" aria-hidden="true">{isUser ? t().chat.me : peerAvatar}</span>

  <div class="col">
    {#if message.kind === "user"}
      <!-- ⚠️ user 消息**也必须走 markdown 渲染**（#98）。
           这里原来是纯文本插值 `{message.text}`，2026-10-26 的 turn/iter 重构
           （`652c649`）把 `9336a0b` 修好的渲染又退回成纯文本 ⇒
           用户打的 `![名](路径)` 原样漏进气泡 = 「发附件给别人看」在 user 侧全坏。

           ⚠️ 别用 `streaming={false}` 以外的写法：user 消息**没有流式态**
           （`kind === "user"` 时 status 恒 done），不传 `streaming` 就走定稿渲染。
           ⚠️ 也别在这里传 `class="body"` —— 那会把 Svelte 静态分析搞糊涂
           （传给子组件的 class 它看不见，见 `.body` 那段注释），
           间距/行高都由 `.md-body`（`lib/markdown/bubble.css`）承担。 -->
      <div class="bubble user">
        <MarkdownBody source={message.text} />
      </div>
    {:else}
      <div class="turn">
        <!-- ══════════════════════════════════════════════════════
             ① 轨迹（过程）—— 判据 ①：没有工具也没有思维 ⇒ 整块不画
             ══════════════════════════════════════════════════════ -->
        {#if trace?.hasTrace}
          <div class="trace" class:open>
            <button
              class="trace-head"
              type="button"
              aria-expanded={open}
              onclick={() => {
                open = !open;
                userToggled = true;
              }}
            >
              <span class="trace-arrow" aria-hidden="true">▶</span>

              <!-- 判据 ⑤：折叠态**只轮播 murmur**（toolcall 是机器签名，不进这一行） -->
              {#if !open && trace.murmurs.length > 0}
                <span class="marquee">
                  <span class="mq-track" style:transform="{mqTransform}">
                    {#each trace.murmurs as m, i (i)}
                      <span class="mq-line">{m}</span>
                    {/each}
                  </span>
                </span>
              {:else if !open}
                <span class="marquee"><span class="mq-line" /></span>
              {/if}

              <span class="trace-meta">
                <span>{t().chat.traceSteps.replace("{n}", String(trace.toolCount))}</span>
                {#if trace.failedCount > 0}
                  <span class="dot" aria-hidden="true"></span>
                  <span class="failed"
                    >{t().chat.traceFailed.replace("{n}", String(trace.failedCount))}</span
                  >
                {/if}
                {#if trace.elapsedMs !== undefined}
                  <span class="dot" aria-hidden="true"></span>
                  <span>{formatToolElapsed(trace.elapsedMs)}</span>
                {/if}
              </span>
            </button>

            <!-- 展开态：固定高度的窗（判据 ④：窗内不显示 iter 标签） -->
            <div class="trace-body">
              <div class="ev-scroll">
                {#each trace.events as ev, i (i)}
                  {#if ev.kind === "murmur"}
                    <!-- 判据 ⑥：murmur **独立一行**，不跟第一个 tool 合并 -->
                    <div class="ev murmur-row"><span class="nm">{ev.text}</span></div>
                  {:else}
                    <!-- 判据 ⑥：每 tool 一行，**都带** ↳（没有例外，天然对齐） -->
                    <div class="ev" data-status={ev.status}>
                      <span class="murmur-cont" aria-hidden="true">↳</span>
                      <!-- ⭐ 三态标志（旧组件的 ✓/●/✕ 不能丢）：running 在跑 / done 成功 / error 失败 -->
                      <span class="ico" data-state={ev.status}>{ev.status === "error" ? "✕" : ev.status === "running" ? "●" : "✓"}</span>
                      <span class="nm">{ev.name}</span>
                      <span class="args">{ev.sig}</span>
                      {#if ev.elapsedMs !== undefined}
                        <span class="ms">{formatToolElapsed(ev.elapsedMs)}</span>
                      {:else if ev.status === "running"}
                        <span class="ms">{t().chat.toolRunning}</span>
                      {/if}
                    </div>
                  {/if}
                {/each}
              </div>

              <!--
                判据 ③：**失败项始终可见**。
                ⚠️ 脱离滚动流，单独占一条 —— `position: sticky` 做不到：
                   它只能把元素粘在「原本位置」附近，元素滚到上方后不会跟下来。
              -->
              {#if trace.firstFailed}
                <div class="failbar">
                  <span class="murmur-cont" aria-hidden="true"></span>
                  <span class="ico">✕</span>
                  <span class="nm">{trace.firstFailed.name}</span>
                  <span class="args">{trace.firstFailed.sig}</span>
                  {#if trace.firstFailed.elapsedMs !== undefined}
                    <span class="ms">{formatToolElapsed(trace.firstFailed.elapsedMs)}</span>
                  {/if}
                </div>
              {/if}
            </div>
          </div>
        {/if}

        <!-- ══════════════════════════════════════════════════════
             ② 汇报（正文）—— 一直在外面，永远可见
             ══════════════════════════════════════════════════════ -->
        {#if reportText !== undefined && reportText !== ""}
          <MarkdownBody
            source={reportText}
            streaming={message.status === "streaming" && trace?.report === undefined}
            class="body"
          >
            {#snippet tail()}
              <span class="caret"></span>
            {/snippet}
          </MarkdownBody>
        {/if}

        <!-- 刚 turn_start、什么都还没来 -->
        {#if message.status === "streaming" && !trace?.hasTrace && reportText === undefined}
          <p class="pending"><span class="caret"></span></p>
        {/if}

        {#if isAborted}
          <div class="reason" data-reason="aborted">{reasonText.aborted}</div>
        {/if}

        {#each message.iters as it (it.index)}
          {#if it.endReason && it.endReason !== "aborted"}
            <div class="reason" data-reason={it.endReason}>{reasonText[it.endReason]}</div>
          {/if}
        {/each}
      </div>

      {#if showTotal && message.elapsedMs !== undefined}
        <div class="turn-total">{t().chat.totalElapsed} {formatElapsed(message.elapsedMs)}</div>
      {/if}

      {#if message.status === "error"}
        <p class="err">✕ {message.error}</p>
      {/if}
    {/if}
  </div>
</div>

<style>
  /* ---- 行：左右分流 ---- */
  .row {
    /* 用户气泡的纵向内边距 —— **头像对齐公式依赖它**（见 `.av` 的注释）。
       放 .row 上是为了让 `.av` / `.bubble` 都能读到同一个值。 */
    --bubble-pad-y: 8px;

    display: flex;
    gap: 8px;
    align-items: flex-start;
    width: 100%;
  }

  .row[data-kind="user"] {
    flex-direction: row-reverse;
  }

  /* ---- 头像 ----
   *
   * ⭐ 2026-10-26 修：头像必须对齐**内容首行文字的中心**，
   *    而不是「和容器顶部对齐」。
   *
   * # 为什么原来会「高低错开」（煊人肉发现的）
   *
   * `.row { align-items: flex-start }` ⇒ 头像和内容**顶边都对到 0**，
   * 但两边的「首行文字」离顶部不一样远：
   *
   * | 侧 | 首行中心（相对容器顶） | 头像中心 | 偏差 |
   * |---|---|---|---|
   * | 用户（气泡 padding-top 8） | 8 + 20.8/2 = **18.4** | 13 | **−5.4** |
   * | 助手（正文 padding 0） | 0 + 20.8/2 = **10.4** | 13 | **+2.6** |
   *
   * ⇒ **两边方向相反**，所以整列看起来高低错落。
   *    （实测修前：用户 −5.4 / 助手 +5.2，因为助手当时行高还是 normal）
   *
   * 而且更根本的一处：`.body` 原来**没设 line-height**（用 `normal` ≈ 15.6px），
   * 而 `.bubble` 是 20.8px ⇒ **同一个聊天里两种行高**。一并修了。
   *
   * # 修法
   *
   * 用公式算「首行中心 − 头像半高」，不写魔法数：
   *   首行中心 = line-height / 2 = `--lh-body × --fs-body ÷ 2`
   *   要移的距离 = 首行中心 − 头像半高
   *
   * 用户侧再多加气泡的 `padding-top`（变量 `--bubble-pad-y`，
   * **和 `.bubble` 用同一个源**，改一处两边同步，不会再跑偏）。
   *
   * 实测：修前 −5.4 / +5.2 / +5.2 / −5.4 / +5.2，修后**全部 0**。
   */
  .av {
    flex: 0 0 var(--sz-avatar-sm);
    width: var(--sz-avatar-sm);
    height: var(--sz-avatar-sm);
    border-radius: 8px;
    display: grid;
    place-items: center;
    font-size: var(--fs-meta);
    background: var(--hover);
    color: var(--text-2);
    user-select: none;
    margin-top: calc(var(--lh-body) * var(--fs-body) / 2 - var(--sz-avatar-sm) / 2);
  }

  .row[data-kind="user"] .av {
    background: var(--accent-hi);
    color: var(--accent);
    /* 用户侧内容在气泡里，气泡有 padding-top ⇒ 首行比容器顶更低 */
    margin-top: calc(
      var(--lh-body) * var(--fs-body) / 2 - var(--sz-avatar-sm) / 2 + var(--bubble-pad-y)
    );
  }

  .col {
    min-width: 0;
    flex: 1;
  }

  .row[data-kind="user"] .col {
    display: flex;
    justify-content: flex-end;
  }

  /* ---- 用户气泡（沿用现有产品，一个字没动） ---- */
  .bubble {
    max-width: 76%;
    /* ⚠️ 纵向 padding 用变量 —— **头像的对齐公式引用了它**（见 `.av` 那段注释）。
       改这里必须走变量，否则头像会重新跑偏，而且不会有任何报错。 */
    padding: var(--bubble-pad-y) 12px;
    border-radius: var(--r-bubble);
    font-size: var(--fs-body);
    line-height: var(--lh-body);
    overflow-wrap: anywhere;
  }

  .bubble.user {
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
    border-top-right-radius: 5px;
    color: var(--accent-text);
  }

  /* ---- turn ⊃ iter ⊃ parts 时间线 ---- */
  .turn {
    display: flex;
    flex-direction: column;
  }

  /* ⚠️ 2026-10-26：这里原来有一段 `.body { margin: 0; min-width: 0 }`，
     **从来没生效过** —— `class="body"` 是传给子组件 `MarkdownBody` 的 prop，
     Svelte 静态分析看不到，一直报 `Unused CSS selector` 并把规则删掉。

     它的两条语义已经由 `.md-body`（`lib/markdown/bubble.css`）承担：
     `min-width: 0` 和 `p { margin: 0 }`。**行高也在那边**（新增）。
     ⇒ 别再往这里加 `.body` 的规则，加了也不会生效，只会得到一条 warning。 */

  .pending {
    margin: 0;
    min-height: 1.2em;
  }

  /* 流式光标 */
  .caret {
    display: inline-block;
    width: 0.5em;
    height: 1em;
    margin-left: 2px;
    vertical-align: text-bottom;
    background: var(--ok);
    animation: blink 1s steps(2) infinite;
  }

  @keyframes blink {
    50% {
      opacity: 0;
    }
  }

  /* ══════════════════════════════════════════════════════════════
     轨迹（trace）—— 过程装在这一个窗里，汇报在窗外面
     ══════════════════════════════════════════════════════════════

     设计稿：docs/design/feature/chat-trace/v4-fixed-window-rules.html

     判据与「为什么不做走马灯 / 为什么只轮播 murmur」在
     lib/chat/trace.ts 的模块文档里（一份事实源，不在这儿抄）。
     */

  .trace {
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--pane-2);
    overflow: hidden;
    margin-bottom: var(--sp-3);
  }

  /* ── 折叠态：一行（32px） ── */
  .trace-head {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    height: 32px;
    padding: 0 var(--sp-3);
    border: none;
    background: transparent;
    font: inherit;
    font-size: var(--fs-meta);
    color: var(--text-3);
    text-align: left;
    cursor: pointer;
    user-select: none;
  }
  .trace-head:hover {
    background: var(--hover);
  }

  .trace-arrow {
    flex: none;
    width: 9px;
    font-size: 8px;
    color: var(--text-4);
    transition: transform 0.12s;
  }
  .trace.open .trace-arrow {
    transform: rotate(90deg);
  }

  /*
   * murmur 轮播（判据 ⑤：折叠态**只滚 murmur**，不含 toolcall）
   *
   * ⚠️ 轮播为什么成立：murmur 是**每组的标题**，流式期间不断有新的一组出现，
   *    所以列表一直在变长 —— 不像「左栏静止、右栏自己滚」那个病。
   *
   * ⚠️ **原来是无限循环动画，那是错的**（煊 2026-11-08 指出）：
   *    「历史消息已经结束了，走马灯也在滚个不停，好像还活着一样」
   *    ⇒ 正确行为：**有新行才滑到最新，没新行就停在最后一行。**
   *    所以位置由 JS 算（`mqTransform`），CSS 只负责过渡。
   */
  .marquee {
    flex: 1;
    min-width: 0;
    height: 16px;
    overflow: hidden;
    position: relative;
  }
  .mq-track {
    display: flex;
    flex-direction: column;
    /* ⭐ 由 JS 控制位置（见 mqTransform）：**有新行才滑到最新，没新行就静止**。
       ⚠️ 原来这里是 `animation: mq-scroll 18s linear infinite` ——
          无条件无限循环，导致**历史消息（早就结束了）也在滚个不停**，
          看着像还活着（煊 2026-11-08 指出）。 */
    transition: transform 0.32s cubic-bezier(0.22, 1, 0.36, 1);
    will-change: transform;
  }
  .mq-line {
    height: 16px;
    line-height: 16px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--text-2);
    font-size: 12px;
  }
  /* 偏好减少动画的人：直接跳到最新，不要滑动过程 */
  @media (prefers-reduced-motion: reduce) {
    .mq-track {
      transition: none;
    }
  }

  .trace-meta {
    flex: none;
    display: flex;
    align-items: center;
    gap: 5px;
    font-size: var(--fs-meta);
    color: var(--text-4);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .trace-meta .dot {
    width: 3px;
    height: 3px;
    border-radius: 50%;
    background: var(--border-hi);
  }
  .trace-meta .failed {
    color: var(--danger);
    font-weight: 500;
  }

  /* ── 展开态：固定高度的窗 ── */
  .trace-body {
    display: none;
  }
  .trace.open .trace-body {
    /* ⭐ 窗高固定 ⇒ **聊天流总高度不随过程增长**（这是整个方案的地基） */
    height: 180px;
    border-top: 1px solid var(--border-soft);
    display: flex;
    flex-direction: column;
    /* ⚠️ 必须 hidden：内容溢出会把下面的汇报盖住（实测踩过） */
    overflow: hidden;
  }

  /*
   * 真正滚动的是这一层（不是 .trace-body）——
   * 因为失败条要**脱离滚动流**钉在窗底。
   */
  .ev-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--sp-2) var(--sp-3);
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    /* 上下边缘渐隐：滚到底时顶部会被硬裁半行，看着像「断了」 */
    /* token-exempt: #000 是 mask 的 alpha 值（只取 alpha 通道），不是颜色 */
    mask-image: linear-gradient(
      to bottom,
      transparent 0,
      #000 10px,
      #000 calc(100% - 10px),
      transparent 100%
    );
  }

  /* ── 事件行 ── */
  .ev {
    display: flex;
    align-items: baseline;
    /* 行内元素（折角 / 图标 / 名字 / 签名 / 耗时）靠紧一点才像一行 */
    gap: var(--sp-1);
    flex: none;
    font-size: var(--fs-meta);
    line-height: 1.5;
    font-family: var(--mono);
    color: var(--text-3);
  }
  /* murmur 行：人话，独立一行（判据 ⑥），不加冒号 */
  .ev.murmur-row {
    font-family: inherit;
    font-size: 12px;
    color: var(--text-1);
  }
  /* 组与组之间拉开一档（同组内的工具行则贴紧） */
  .ev.murmur-row + .ev.murmur-row {
    margin-top: var(--sp-2);
  }
  /* 折角 ↳ —— 用正文字体（等宽下 ↳ 会被渲染得像 ∟，跟后面的 › 挤成 ∟ >） */
  .ev .murmur-cont {
    flex: none;
    width: 11px;
    font-family: inherit;
    font-size: 10px;
    color: var(--text-5);
    transform: translateY(1px);
  }
  .ev .ico {
    flex: none;
    width: 11px;
    text-align: center;
  }
  .ev .nm {
    flex: none;
    color: var(--text-2);
  }
  .ev .args {
    flex: 1;
    min-width: 0;
    color: var(--text-4);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ev .ms {
    flex: none;
    color: var(--text-5);
    font-variant-numeric: tabular-nums;
  }
  /* ⭐ 图标三态颜色（跟旧组件一致：✓ 绿 / ● 进行中 / ✕ 红）——
     光有形状不够，颜色是最快的那一眼。 */
  .ev .ico[data-state="done"] {
    color: var(--ok);
  }
  .ev .ico[data-state="running"] {
    color: var(--accent);
  }
  .ev .ico[data-state="error"] {
    color: var(--danger);
  }

  /* 失败行：在滚动区里**原位**显示（让你知道它发生在第几步） */
  .ev[data-status="error"] .nm {
    color: var(--danger);
  }

  /*
   * 失败条 —— **脱离滚动流**，永远钉在窗底（判据 ③）
   *
   * ⚠️ position: sticky 做不到：sticky 只能把元素粘在**原本位置**附近，
   *    元素滚到上方后它不会跟下来（实测：滚到底时失败行跑出窗外）。
   *    ⇒ 只能让它脱离滚动流，单独占一条。
   */
  .failbar {
    flex: none;
    display: flex;
    align-items: baseline;
    gap: var(--sp-1);
    padding: var(--sp-1) var(--sp-3);
    border-top: 1px solid var(--danger-line);
    background: var(--danger-soft);
    font-size: var(--fs-meta);
    font-family: var(--mono);
    color: var(--danger);
  }
  .failbar .murmur-cont {
    flex: none;
    width: 11px;
    font-family: inherit;
    font-size: 10px;
  }
  .failbar .ico {
    flex: none;
    /* ⚠️ 宽度必须跟 .ev .ico 一样，否则后面的工具名错位（实测差 4px） */
    width: 11px;
    text-align: center;
  }
  .failbar .nm {
    flex: none;
    font-weight: 600;
  }
  .failbar .args {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    opacity: 0.75;
  }
  .failbar .ms {
    flex: none;
    opacity: 0.75;
    font-variant-numeric: tabular-nums;
  }

  .reason {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  /* ⚠️ MaxIterations 必须显眼 —— 否则用户以为它还在想，其实已经放弃了 */
  .reason[data-reason="max_iterations"] {
    color: var(--accent-text);
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
    border-radius: var(--r-sm);
    padding: var(--sp-1) var(--sp-2);
  }

  .reason[data-reason="failed"] {
    color: var(--danger);
    background: var(--danger-bg);
    border: 1px solid var(--danger-line);
    border-radius: var(--r-sm);
    padding: var(--sp-1) var(--sp-2);
  }

  /* ---- turn 总耗时（≥60s 才渲染；历史消息没有就不画） ---- */
  .turn-total {
    margin-top: var(--sp-2);
    padding-left: var(--sp-4);
    font-size: var(--fs-meta);
    color: var(--text-4);
    font-variant-numeric: tabular-nums;
  }

  .turn-total::before {
    content: "· ";
  }

  .err {
    margin: var(--sp-1) 0 0;
    color: var(--danger);
    font-size: var(--fs-meta);
  }
</style>
