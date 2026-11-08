<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { shouldExpandThinking, type AssistantTurn, type ChatMessage, type Iter } from "$lib/chat/reducer";
  import MarkdownBody from "./MarkdownBody.svelte";

  let {
    message,
    /** 对方（assistant）的头像文字；缺省 "AI" */
    peerAvatar = "AI",
  }: { message: ChatMessage; peerAvatar?: string } = $props();

  /** 自己（user）靠右，对方（assistant）靠左 */
  const isUser = $derived(message.kind === "user");

  /**
   * 只渲染**有内容的** iter。
   *
   * ⚠️ 空 iter 不画圆点 —— 那会在竖线上留一个没有内容的节点，
   * 看起来像「这一轮什么都没干」，其实可能只是 `hasMessage=false` 的空轮
   * （上游说这类不该留气泡）。
   *
   * ⚠️ 但「只有 thinking」的 iter **不是空的** —— 它有内容，必须画。
   * （上游实测：只有 reasoning 的 abort 也算 `has_message=true`，删了用户什么都看不见）
   */
  const visibleIters = $derived(
    message.kind === "assistant" ? message.iters.filter((it) => it.parts.length > 0) : [],
  );

  /** 有没有正文 —— 决定 thinking 块默认展开还是折叠 */
  const hasText = $derived(
    message.kind === "assistant" &&
      message.iters.some((it) => it.parts.some((p) => p.kind === "text")),
  );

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
   * 真机上就是这样：一条被中断的消息里，第一个思考块展开（还巨长）、
   * 后两个折叠，看起来像"修了一半"。
   *
   * ⚠️ 别改成「给每个 iter 都填 `endReason`」—— 那个字段还兼着
   * 显示「你打断了你」标记的职责（见下面 `{#if it.endReason}`），
   * 每个 iter 都填会让标记重复出现 N 次。
   */
  const isAborted = $derived(
    message.kind === "assistant" && message.iters.some((it) => it.endReason === "aborted"),
  );

  /**
   * **用户亲手改过展开状态的思考块**（key = `iterIndex:partIndex`）。
   *
   * 没记过的走 `shouldExpandThinking()` 的默认值；记过的**永远听用户的**。
   *
   * ## 为什么必须有这一层（2026-11-08 真机 bug）
   *
   * `open={shouldExpandThinking(hasText, isAborted)}` 是**受控**写法，
   * 而 Svelte 把它和 `{p.text}` 编进同一个 `template_effect` ——
   * 流式每来一个 delta 就整个 effect 重跑，`open` 被无条件赋回默认值，
   * **用户手动展开的块下一帧就被收回去**。
   *
   * ⚠️ 别把它退回成"只绑默认值"：那不是样式问题，是**流式期间思考块打不开**。
   * ⚠️ 也别改成"记住所有块的当前状态"—— 只有值**偏离默认**时才说明是用户在操作。
   */
  let userThinkingOpen = $state<Record<string, boolean>>({});

  /** 是不是最后一个 iter（流式中给圆点加高亮） */
  function isActive(turn: AssistantTurn, it: Iter): boolean {
    return turn.status === "streaming" && visibleIters[visibleIters.length - 1] === it;
  }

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
   * **工具耗时**：`180ms` / `1.3s` 那套。
   *
   * ⚠️ **为什么不能复用 `formatElapsed`**（2026-10-26 实测踩到）：
   *
   * | 谁 | 关心什么 | 合适格式 |
   * |---|---|---|
   * | turn 总耗时 | 「这轮跑了多久」 | `X分X秒`（粗粒度，人脑读） |
   * | 单个工具 | 「这个快不快」 | `180ms` / `1.3s`（毫秒级） |
   *
   * 实测症状：工具跑了 0.4 秒，`formatElapsed` 四舍五入成**「0秒」** ——
   * **一个显示为 0 的真实数据**，用户会以为工具没花时间（或者是假的）。
   *
   * 格式照设计稿 `v2-message-timeline.html`：
   * `< 1s` → `{ms}ms`（整数）· `>= 1s` → `{秒}.{一位}s`
   * 单位 `ms` / `s` 是国际符号，不翻译（中英文都这么显示）。
   */
  function formatToolElapsed(ms: number): string {
    if (ms < 1000) return `${Math.round(ms)}ms`;
    return `${(ms / 1000).toFixed(1)}s`;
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
        {#each visibleIters as it (it.index)}
          <div class="iter" class:is-active={isActive(message, it)}>
            <div class="parts">
              {#each it.parts as p, i (i)}
                {#if p.kind === "tool"}
                  <!-- ⭐ 2026-10-26 对齐设计稿 `v2-message-timeline.html`：
                       原来是**平铺的 div**（args / result 全铺在一行），
                       设计稿是 `<details>`：**默认折叠**，摘要行
                       `▶ 名称 args提示 耗时 ✓`，展开才看 args / result 分块。

                       ⚠️ 为什么必须折叠而不是「反正内容不长」：
                       `read` 一个文件 result 几百行，平铺会把聊天整个冲掉。
                       设计稿定稿（煊 2026-10-26 过）就是为了挡这个。 -->
                  <details class="tool" data-tool-status={p.status}>
                    <summary class="tool-head">
                      <span class="tool-arrow">▶</span>
                      <span class="tool-name">{p.name}</span>
                      {#if p.args}
                        <span class="tool-args-hint">{p.args}</span>
                      {/if}
                      {#if p.elapsedMs !== undefined}
                        <span class="tool-elapsed">{formatToolElapsed(p.elapsedMs)}</span>
                      {:else if p.status === "running"}
                        <span class="tool-elapsed">{t().chat.toolRunning}</span>
                      {/if}
                      {#if p.status === "error"}
                        <span class="tool-state err">✕</span>
                      {:else if p.status === "running"}
                        <span class="tool-state running">●</span>
                      {:else}
                        <span class="tool-state ok">✓</span>
                      {/if}
                    </summary>

                    <div class="tool-body">
                      {#if p.args}
                        <div>
                          <div class="tool-section-label">{t().chat.toolArgs}</div>
                          <pre class="tool-code">{p.args}</pre>
                        </div>
                      {/if}
                      <div>
                        <div class="tool-section-label">
                          {p.status === "error" ? t().chat.toolFailed : t().chat.toolResult}
                        </div>
                        <pre class="tool-code" class:is-err={p.status === "error"}>{p.detail ||
                            p.result ||
                            (p.status === "running" ? t().chat.toolRunning : "—")}</pre>
                      </div>
                    </div>
                  </details>
                {:else if p.kind === "thinking"}
                  <!--
                    ⭐ 默认展开的两档（`!hasText` = 这一轮没有正文）：

                    | 场景 | 该展开吗 | 为什么 |
                    |---|---|---|
                    | 流式中，还没吐正文 | ✅ | 让用户看到进度 |
                    | 完成，模型只给了思维链没给正文 | ✅ | 否则就是个空白气泡 |
                    | ⚠️ **被 abort** | ❌ | **用户主动打断 = 他不想再看了** |

                    ⚠️ 第三档是 2026-10-31 的真机反馈补的：原来只有 `!hasText`，
                    于是**被 abort 的 turn 一直摊开着**思维链 —— 用户点了"停止"，
                    却得到一个展开的推理块，反直觉。

                    ⚠️ `hasText` 是**消息级**（整条消息里有没有 text part），
                    所以一个 turn 有多个 iter 时，只要任一 iter 有正文就全折叠。
                    这是**有意的**（不该逐 iter 判定"这条算不算空"），别改成 iter 级。

                    ══════════════════════════════════════════════════════
                    ⭐⭐ 为什么 `open` 不是直接绑 `shouldExpandThinking(...)`
                    ══════════════════════════════════════════════════════

                    **2026-11-08 真机反馈的 bug：思维链一展开就被收回去。**

                    根因（看 `curl localhost:1420/src/lib/components/ChatMessage.svelte`
                    的编译产物就明白）：

                    ```js
                    $.template_effect(($0, $1) => {
                      details_1.open = $0;                 // ← 无条件赋值，无脏检查
                      $.set_text(text_10, $.get(p).text);  // ← 这一行让 effect 依赖 p.text
                    }, [() => shouldExpandThinking(...), ...]);
                    ```

                    编译器把 `open` 和 `thinking-body` 的文本**合成同一个 effect**。
                    于是流式每来一个 delta（`p.text` 变）⇒ 整个 effect 重跑
                    ⇒ `details.open` 被**重新赋值**成默认值
                    ⇒ 用户手动展开的 DOM 状态被抹掉。

                    ⚠️ 这不是"偶尔闪一下"：**思考块在流式期间永远打不开**。
                    只有 tool 块没事（它的 effect 里没有 `.open =`，是纯原生 details）。

                    ## 修法：用户表态 > 默认值

                    `userThinkingOpen` 记**用户亲手改过**的那些块；没记过才用默认值。
                    ⇒ 流式再怎么写，只写 `p.text`，不会动用户的决定。

                    ⚠️ 为什么用 `ontoggle` 而不是 `onclick`：点击 → 默认动作 → toggle
                    的派发顺序依赖实现，toggle 是**状态已经变完**的事件，不用赌时序。

                    ⚠️ 为什么 toggle 里要先比一次 `d.open !== want`：
                    **程序化赋值 `d.open = $0` 也会触发 toggle 事件**。
                    不比的话，我们自己每帧的"纠正"会被当成用户操作记下来，
                    默认折叠的块就永远打不开了（把 bug 从 A 换成 B）。
                  -->
                  {@const thinkKey = `${it.index}:${i}`}
                  <details
                    class="thinking"
                    open={userThinkingOpen[thinkKey] ?? shouldExpandThinking(hasText, isAborted)}
                    ontoggle={(e) => {
                      const d = e.currentTarget;
                      // 程序和用户都走这里 —— 只有「用户点出来的状态」才值得记住
                      const want = userThinkingOpen[thinkKey] ?? shouldExpandThinking(hasText, isAborted);
                      if (d.open !== want) userThinkingOpen[thinkKey] = d.open;
                    }}
                  >
                    <summary class="thinking-head">{t().chat.thinking}</summary>
                    <div class="thinking-body">{p.text}</div>
                  </details>
                {:else}
                  <MarkdownBody source={p.text} streaming={p.status === "streaming"} class="body">
                    {#snippet tail()}
                      <span class="caret"></span>
                    {/snippet}
                  </MarkdownBody>
                {/if}
              {/each}

              {#if it.endReason}
                <div class="reason" data-reason={it.endReason}>
                  {reasonText[it.endReason]}
                </div>
              {/if}
            </div>
          </div>
        {/each}

        <!-- 刚 turn_start、一个 iter 都还没起来 -->
        {#if message.status === "streaming" && visibleIters.length === 0}
          <div class="iter is-active">
            <div class="parts"><p class="pending"><span class="caret"></span></p></div>
          </div>
        {/if}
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

  .iter {
    position: relative;
    padding-left: 18px;
    padding-bottom: var(--sp-3);
  }

  .iter:last-child {
    padding-bottom: 0;
  }

  /* 竖线：串起所有 iter 的圆点。
   *
   * ⚠️ **线宽和圆点大小都从 `--x-timeline`（中心线）推导**，不各写各的 `left`。
   *    踩过两次：8px 圆点配 `left:0` 正好对齐（4px=4px），
   *    改成 6px 后中心变 3px，线还在 4px ⇒ **立刻偏 1px**。
   *    「碰巧对上」不是对齐，**同源才算对齐**。
   *
   * ⭐ 2026-10-26 修「圆点悬空」（煊人肉画红框标出来的）
   *
   * 原来是 `top: 15px`（从**自己圆点下方**开始）+ `:last-child { display: none }`。
   * 后果：跨 iter 时，前一个 iter 的线画到它自己底部，下一个 iter 的圆点在 6px，
   * **中间 6px 是空的** —— 实测精确复现：每处相邻 iter 缺口 `6.00px`。
   * 最后一个圆点更惨：它是 `:last-child`，线全禁 ⇒ **完全孤立悬空**。
   *
   * 修法（三个选择子，各管一段）：
   *
   * | 选择子 | top | bottom | 效果 |
   * |---|---|---|---|
   * | 默认 | 0 | 0 | 从顶部贯到底，**穿过自己的圆点**（圆点背景 `--pane` 不透明，遮住中段 ⇒ 看起来挂在线上） |
   * | `:first-child` | 6px | 0 | 不往上伸（6px = 圆点顶） |
   * | `:last-child` | 0 | auto + height 8px | **只画到圆点**，不拖尾巴 |
   *
   * ⚠️ 设计稿（`v2-message-timeline.html`）里的 CSS **也有同样的 6px 缺口** ——
   *    稿子是示意，这张图要的是「圆点连成线」这个**意图**，
   *    缺口是 `top:15px` 这个实现的副作用，不是设计意图。
   *    ⇒ 实现在这里比稿子更正确；**改稿要开 v3，不能覆盖 v2**（design/README 的规矩）。
   *
   * ⚠️ 竖线颜色 `--border-hi` 在深色下约 1.9:1（偏淡）。**那是另一个问题**
   *    （视觉权重，要人拍板），别和这个缺口混在一起改。
   */
  .iter::before {
    content: "";
    position: absolute;
    /* 中心线 − 半线宽。`--bw-timeline-line` 改了线会自动跟着居中 */
    left: calc(var(--x-timeline-line) - var(--bw-timeline-line) / 2);
    top: 0;
    bottom: 0;
    width: var(--bw-timeline-line);
    background: var(--border-hi);
  }

  /* 第一个：不往上伸。起点 = 圆点顶（圆点不透明，会遮掉圆点中段） */
  .iter:first-child::before {
    top: var(--top-timeline-dot);
  }

  /* 最后一个：**只画到圆点底部**，不拖尾巴。
     ⚠️ 不能像原来那样 `display: none` —— 那样最后一个圆点上方就是空的，
        看起来孤立悬空（正是用户画红框标出来的那一处）。 */
  .iter:last-child::before {
    top: 0;
    bottom: auto;
    height: calc(var(--top-timeline-dot) + var(--sz-timeline-dot));
  }

  /* ⭐⭐ 只有一个 iter 的 turn：**完全不画线**。
   *
   * 上面的 `:first-child` 和 `:last-child` 会**同时命中**同一元素，
   * 后写的 `:last-child` 赢 ⇒ 线从 0 画到圆点底部，
   * 于是圆点**上方**露出一小截 6px 的线头（煊截图里那个悬空的短线）。
   *
   * ⚠️ 这条必须在两个单数选择子**之后**写，否则被它们覆盖。
   *    判据：单点时间线本来就不成「线」，画了只会像残留。 */
  .iter:first-child:last-child::before {
    display: none;
  }

  /* 节点圆点 */
  /* 圆点（iter 节点）
   *
   * ⭐ 2026-10-26 修「圆圈和线偏了」（煊人肉看出来的）
   *
   * ⚠️ **`* { box-sizing: border-box }` 匹配不到伪元素。**
   *    实测：真实元素 `border-box`，`::before` / `::after` 都是 **`content-box`**。
   *    （`*` 只匹配元素，伪元素走自己的初始值。）
   *
   *    后果：`width: 8px` + `border: 1.5px` ⇒ 实际外径 **11px**，
   *    而 `left: 0` ⇒ 中心在 **5.5px**；竖线中心在 **4px**
   *    ⇒ **圆圈比线偏右 1.5px**，肉眼可见的「没挂住」。
   *
   *    修法：**在伪元素上显式写 `box-sizing: border-box`**，
   *    让它和 `*` 覆盖的元素同一套盒模型 —— 8px 就是外径，中心 4px，跟线对齐。
   *
   *    ⇒ 判据：**任何依赖「尺寸 = 外径」的伪元素，都必须自己写 `box-sizing`。**
   *      这条踩过一次，别在别的伪元素上再踩。
   */
  .iter::after {
    content: "";
    position: absolute;
    /* 中心线 − 半个圆点 ⇒ 圆心落在线上（改大小也不会偏） */
    left: calc(var(--x-timeline-line) - var(--sz-timeline-dot) / 2);
    top: var(--top-timeline-dot);
    box-sizing: border-box;
    width: var(--sz-timeline-dot);
    height: var(--sz-timeline-dot);
    border-radius: 50%;
    /* ⚠️ 必须是**面板底色**（不是 transparent）—— 否则竖线会从圆点中间穿过去，
       看起来像「线穿圆圈」而不是「圆点盖住线」。token 名是 --pane，不是 --pane-1。 */
    background: var(--pane);
    border: var(--bw-timeline-dot) solid var(--border-hi);
  }

  .iter.is-active::after {
    border-color: var(--accent);
    background: var(--accent);
    box-shadow: 0 0 0 3px var(--accent-soft);
  }

  .parts {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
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

  /* ---- 思维链（虚线 = 「这不是结论，是过程」） ---- */
  .thinking {
    padding: var(--sp-1) var(--sp-2);
    border-radius: var(--r-sm);
    border: 1px dashed var(--border-soft);
    background: transparent;
    font-size: var(--fs-meta);
    line-height: var(--lh-tight);
  }

  .thinking-head {
    cursor: pointer;
    color: var(--text-3);
    user-select: none;
    list-style: none;
  }

  .thinking-head::before {
    content: "▸";
    display: inline-block;
    margin-right: var(--sp-1);
    transition: transform 0.12s;
  }

  .thinking[open] > .thinking-head::before {
    transform: rotate(90deg);
  }

  .thinking-body {
    margin-top: var(--sp-1);
    padding-left: var(--sp-3);
    color: var(--text-3);
    font-style: italic;
    white-space: pre-wrap;
    max-height: 240px;
    overflow-y: auto;
  }

  /* ---- 工具块 ----
   *
   * ⭐ 一律照 `docs/design/feature/timeline/v2-message-timeline.html`
   *    （煊 2026-10-26 过定稿）。逐条对过，别自己发明：
   *
   * | 设计稿 | 这里 |
   * |---|---|
   * | `<details class="tool">` | 同（**默认折叠**） |
   * | summary 一行：`▶ 名称 args提示 耗时 ✓` | 同 |
   * | `.tool-args-hint` max-width 40% 省略号 | 同 |
   * | `.tool-elapsed` `margin-left:auto` (右对齐) | 同 |
   * | `.tool-body` 展开后 args / result 分两块 | 同 |
   * | `.tool-code` 等宽 + max-height 120 滚动 | 同 |
   *
   * ⚠️ 原来是**平铺 div**（args/result 铺在一行）—— 那是没照稿子写的。
   *    症状在 `read` 大文件时最明显：result 几百行，把聊天整个冲掉。
   */
  .tool {
    border: 1px dashed var(--accent-line);
    border-radius: var(--r-sm);
    background: var(--accent-soft);
    overflow: hidden;
    font-size: var(--fs-meta);
  }

  .tool-head {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 9px;
    cursor: pointer;
    list-style: none;
    user-select: none;
    color: var(--accent);
    transition: background 0.1s;
  }

  /* 去掉浏览器默认的三角 —— 用自己那个 ▶（这样能跟着 [open] 转） */
  .tool-head::-webkit-details-marker {
    display: none;
  }

  .tool-head:hover {
    background: var(--accent-hi);
  }

  .tool-arrow {
    font-size: var(--fs-label);
    color: var(--accent);
    opacity: 0.7;
    flex-shrink: 0;
    transition: transform 0.15s;
  }

  .tool[open] .tool-arrow {
    transform: rotate(90deg);
  }

  .tool-name {
    color: var(--text-2);
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    flex-shrink: 0;
  }

  /* args 提示：**必须截断**。参数可能很长（一个 patch 就上千字），
     让它撑开摘要行会把耗时和状态挤出可视区。 */
  .tool-args-hint {
    font-family: var(--font-mono);
    font-size: var(--fs-label);
    color: var(--text-5);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 40%;
  }

  /* ⭐ 耗时：右对齐。真实数据（上游 elapsed_ms），演慢可以，编数不行 */
  .tool-elapsed {
    margin-left: auto;
    color: var(--text-4);
    font-family: var(--font-mono);
    font-size: var(--fs-label);
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
  }

  .tool-state {
    font-size: var(--fs-label);
    flex-shrink: 0;
  }

  .tool-state.ok {
    color: var(--ok);
  }

  .tool-state.err {
    color: var(--danger);
  }

  .tool-state.running {
    color: var(--accent);
  }

  .tool-body {
    border-top: 1px dashed var(--border-soft);
    padding: var(--sp-2) var(--sp-3) var(--sp-2);
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
  }

  .tool-section-label {
    font-size: var(--fs-label);
    color: var(--text-5);
    text-transform: uppercase;
    letter-spacing: 0.04em;
    margin-bottom: var(--sp-1);
  }

  .tool-code {
    margin: 0;
    background: var(--tool-bg);
    border-radius: 3px;
    padding: var(--sp-1) var(--sp-2);
    font-family: var(--font-mono);
    font-size: var(--fs-label);
    line-height: var(--lh-tight);
    color: var(--text-3);
    white-space: pre-wrap;
    word-break: break-word;
    /* ⭐ 上限 120px + 滚动：result 可能是几 MB，
       不设上限会让一个工具块占满整屏，聊天就没法看了 */
    max-height: 120px;
    overflow: auto;
  }

  .tool-code.is-err {
    color: var(--danger);
  }

  /* ---- iter 结束原因（Normal 不出现） ---- */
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
    padding-left: 18px;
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
