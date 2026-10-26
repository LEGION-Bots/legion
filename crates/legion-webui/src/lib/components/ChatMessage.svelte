<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { AssistantTurn, ChatMessage, Iter } from "$lib/chat/reducer";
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

  /** 是不是最后一个 iter（流式中给圆点加高亮） */
  function isActive(turn: AssistantTurn, it: Iter): boolean {
    return turn.status === "streaming" && visibleIters[visibleIters.length - 1] === it;
  }

  /**
   * 总耗时格式化。
   *
   * ⭐ 煊 2026-10-26：**< 60s 不显示**（没啥意义）。
   * ⚠️ 而且**缺席就不画** —— 历史消息从库里读回来没有这个数，
   *    不给兜底、不算一个猜的（宁可空着）。
   */
  function formatElapsed(ms: number): string {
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

  const showTotal = $derived(
    message.kind === "assistant" &&
      message.elapsedMs !== undefined &&
      message.elapsedMs >= 60_000,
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
      <div class="bubble user">{message.text}</div>
    {:else}
      <div class="turn">
        {#each visibleIters as it (it.index)}
          <div class="iter" class:is-active={isActive(message, it)}>
            <div class="parts">
              {#each it.parts as p, i (i)}
                {#if p.kind === "tool"}
                  <div class="tool" data-tool-status={p.status}>
                    <span class="tool-name">⚙ {p.name}</span>
                    <code class="tool-args">{p.args}</code>
                    {#if p.status === "running"}
                      <span class="tool-running">{t().chat.toolRunning}</span>
                    {:else if p.status === "error"}
                      <span class="tool-error">✕ {p.detail || t().chat.toolFailed}</span>
                    {:else if p.result}
                      <span class="tool-result">→ {p.result}</span>
                    {/if}
                    {#if p.elapsedMs !== undefined}
                      <span class="tool-elapsed">{formatElapsed(p.elapsedMs)}</span>
                    {/if}
                  </div>
                {:else if p.kind === "thinking"}
                  <details class="thinking" open={!hasText}>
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

  /* 竖线：从节点延伸到下一个 iter。最后一个不画（避免悬空线） */
  .iter::before {
    content: "";
    position: absolute;
    left: 3.5px;
    top: 15px;
    bottom: 0;
    width: 1px;
    background: var(--border-hi);
  }

  .iter:last-child::before {
    display: none;
  }

  /* 节点圆点 */
  .iter::after {
    content: "";
    position: absolute;
    left: 0;
    top: 6px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    /* ⚠️ 必须是**面板底色**（不是 transparent）—— 否则竖线会从圆点中间穿过去，
       看起来像「线穿圆圈」而不是「圆点盖住线」。token 名是 --pane，不是 --pane-1。 */
    background: var(--pane);
    border: 1.5px solid var(--border-hi);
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

  /* ---- 工具块 ---- */
  .tool {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: baseline;
    padding: 5px 8px;
    background: var(--accent-soft);
    border: 1px dashed var(--accent-line);
    border-radius: var(--r-sm);
    font-size: var(--fs-meta);
    line-height: var(--lh-tight);
  }

  .tool-name {
    color: var(--accent);
    font-weight: var(--fw-medium);
  }

  .tool-args {
    color: var(--text-3);
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
  }

  .tool-result {
    color: var(--ok);
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
  }

  .tool-running {
    color: var(--text-4);
  }

  .tool-error {
    color: var(--danger);
  }

  /* ⭐ 耗时：右对齐。真实数据（上游 elapsed_ms），演慢可以，编数不行 */
  .tool-elapsed {
    margin-left: auto;
    color: var(--text-4);
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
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
