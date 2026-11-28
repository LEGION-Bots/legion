<script lang="ts">
  /**
   * **工具调用详情抽屉**。
   *
   * 判据（同 `TodoDrawer`）：**一条的详情是「局部」，不是「一部分布局」**
   * ⇒ 盖子，不是柱子。Esc / 遮罩 / ✕ 三种都能关。
   *
   * ## ⚠️ 两级返回：列表给摘要，这里给全文
   *
   * `agentGetToolCalls` 给 `argsPreview`（摘要 + `argsSize` 让你知道丢了多少），
   * `agentGetToolCall` 才给 `arguments` 全文。
   *
   * 判据：一个 agent 攒几千条记录之后，一次 IPC 传所有参数全文会卡。
   *
   * ## ⚠️ 结果正文：三种「没有」不是一回事（#387）
   *
   * 这个抽屉以前的文案是「结果 N B —— 内容没有落库」，而那是**三件事被拧成了一句**：
   *
   * | 真相 | 该说的话 |
   * |---|---|
   * | 轮次还在跑，`chat_message` 还没写 | 「这一轮还没写完」 |
   * | 轮次收尾了，正文却不在 | 「结果丢了」 |
   * | 有正文，只是很大 | 给头 ± 尾，并说清掐掉了多少 |
   *
   * 实测（2026-11-24 真库）：「无正文」238 条里 **232 条是第一类**（还没写），
   * **6 条**是真丢。所以那句旧文案把绝大概率的情况说错了，
   * 而它描述的那种情况才是少数。
   *
   * 区分逻辑全在 `./result-view.ts`（纯函数，`result-view.test.ts` 守住）。
   */
  import { ipc } from "$lib/ipc";
  import type { ToolCallDetail } from "$lib/ipc/contract";
  import { t } from "$lib/i18n/index.svelte";
  // 键盘契约（Tab 陷阱 / Esc / 焦点归还）—— 与 TurnDrawer、工作台浮层共用同一份实现
  import { modalTrap } from "$lib/ui/modal-trap";
  import { fmtDuration, localTime, SLOW_MS } from "./date";
  import { presentResult } from "./result-view";

  let { agentId, seq, onClose }: {
    agentId: string;
    seq: number;
    onClose: () => void;
  } = $props();

  let detail = $state<ToolCallDetail | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);

  $effect(() => {
    let alive = true;
    loading = true;
    error = null;
    ipc
      .call("agentGetToolCall", { agentId, seq })
      .then((d) => {
        if (!alive) return;
        detail = d;
      })
      .catch((e) => {
        if (!alive) return;
        error = String(e);
      })
      .finally(() => {
        if (alive) loading = false;
      });
    return () => {
      alive = false;
    };
  });

</script>

<div class="tw-scrim" onclick={onClose} role="presentation"></div>

<div
  class="tw-drawer"
  role="dialog"
  aria-modal="true"
  aria-label={t().records.toolDetail}
  tabindex="-1"
  use:modalTrap={{ enabled: true, onEscape: onClose }}
  data-testid="tool-drawer"
>
  <div class="tw-head">
    {#if detail}
      <span class="tw-tname" data-tool={detail.name}>{detail.name}</span>
      <span class="tw-time">{localTime(detail.startedAt)}</span>
    {:else}
      <span class="tw-time">{t().records.loading}</span>
    {/if}
    <span class="tw-spacer"></span>
    <button type="button" class="tw-icon" onclick={onClose} aria-label={t().records.close}>
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M4.2 4.2 L11.8 11.8 M11.8 4.2 L4.2 11.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
      </svg>
    </button>
  </div>

  <div class="tw-body">
    {#if error}
      <div class="tw-error">{t().records.loadFailed}{error}</div>
    {:else if loading}
      <div class="tw-loading">{t().records.loading}</div>
    {:else if detail}
      <dl class="tw-meta">
        <dt>{t().records.resultLabel}</dt>
        <dd data-ok={detail.ok === true ? "1" : detail.ok === false ? "0" : "n"}>
          {#if detail.ok === true}
            {t().records.succeeded}
          {:else if detail.ok === false}
            {t().records.failed}
          {:else}
            <!-- ⚠️ 「没结果」不是失败 —— 它是「请求了但没回来」 -->
            {t().records.pending}
          {/if}
        </dd>
        <dt>{t().records.elapsed}</dt>
        <dd class:slow={(detail.elapsedMs ?? 0) >= SLOW_MS}>{fmtDuration(detail.elapsedMs)}</dd>
        <dt>{t().records.resultSize}</dt>
        <dd>{detail.resultSize === undefined ? "—" : `${detail.resultSize} B`}</dd>
        <dt>seq</dt>
        <dd>{detail.seq}</dd>
        <dt>turn</dt>
        <dd>{detail.turnId} · iter {detail.iter}</dd>
        <dt>call id</dt>
        <dd>{detail.callId}</dd>
      </dl>

      <p class="tw-sec">{t().records.argsFull}</p>
      <pre class="tw-code">{detail.arguments}</pre>

      <!--
        ⚠️ A5：最该看原因的地方（详情）以前反而没画 ——
        列表上有红字（RecordsDialog 的 .rd-detail），点进来就没了。
        只在 detail 有值时才出现：36～37 条里才有，成功时不占空间。
      -->
      {#if detail.detail}
        <p class="tw-sec tw-fail-sec">{t().records.failReason}</p>
        <pre class="tw-code tw-fail">{detail.detail}</pre>
      {/if}

      {@const rv = presentResult({
        result: detail.result,
        turnEnded: detail.turnEnded,
        declaredBytes: detail.resultSize,
      })}

      <p class="tw-sec">{t().records.resultField}</p>
      {#if rv.kind === "unfinished"}
        <p class="tw-hint">{t().records.resultUnfinished}</p>
      {:else if rv.kind === "lost"}
        <p class="tw-hint tw-lost">
          {rv.declaredBytes === undefined
            ? t().records.resultLost
            : t().records.resultLostSized.replace("{n}", String(rv.declaredBytes))}
        </p>
      {:else}
        {#if rv.writeTruncated}
          <p class="tw-hint tw-warn">{t().records.resultWriteTruncated}</p>
          {#if rv.filePath}
            <p class="tw-hint tw-path">
              {t().records.resultFileHint.replace("{p}", rv.filePath)}
            </p>
          {/if}
        {/if}

        {#if rv.kind === "whole"}
          <!-- A1：默认全显示，不加展开/收起 -->
          <pre class="tw-code">{rv.text}</pre>
        {:else}
          <!-- A2：头 ± 尾；A3：中间那句必须说清掉了多少 -->
          <pre class="tw-code">{rv.head}</pre>
          <p class="tw-fold">
            {t().records.resultFolded
              .replace("{n}", String(rv.omittedBytes))
              .replace("{total}", String(rv.bytes))}
          </p>
          <pre class="tw-code">{rv.tail}</pre>
        {/if}
      {/if}
    {/if}
  </div>
</div>

<style>
  .tw-scrim {
    position: absolute;
    inset: 0;
    z-index: 60;
    background: var(--scrim);
  }
  .tw-drawer {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    z-index: 61;
    width: 78%;
    display: flex;
    flex-direction: column;
    background: var(--pane-2);
    border-left: 1px solid var(--border);
    box-shadow: var(--shadow-side);
    /*
     * ⭐ `outline: none` 故意的（#1160 B2）：容器是 `role="dialog" tabindex="-1"`（`:75-80`），
     *   只被 `modalTrap` 程序聚焦，Tab 到不了它 ⇒ 不画环。框内控件各自有环。
     */
    outline: none;
  }

  .tw-head {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-3);
    border-bottom: 1px solid var(--border-soft);
    flex: 0 0 auto;
    flex-wrap: wrap;
  }
  .tw-spacer {
    flex: 1;
  }
  .tw-tname {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 var(--sp-2);
    border-radius: 4px;
    font-family: var(--font-mono);
    font-size: var(--fs-label);
    font-weight: 600;
    background: var(--sunken);
    color: var(--text-2);
    border: 1px solid var(--border);
  }
  .tw-time {
    font-family: var(--font-mono);
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text-1);
  }
  .tw-icon {
    width: 26px;
    height: 26px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text-3);
    cursor: pointer;
    display: grid;
    place-items: center;
  }
  .tw-icon:hover {
    background: var(--accent);
    color: var(--text-1);
  }
  .tw-icon svg {
    width: 15px;
    height: 15px;
  }

  .tw-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--sp-3);
    overscroll-behavior: contain;
  }

  .tw-meta {
    display: grid;
    grid-template-columns: 84px 1fr;
    gap: var(--sp-2) var(--sp-3);
    margin: 0 0 var(--sp-4);
  }
  .tw-meta dt {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
  .tw-meta dd {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-2);
    font-family: var(--font-mono);
    word-break: break-all;
  }
  .tw-meta dd[data-ok="1"] {
    color: var(--ok);
  }
  .tw-meta dd[data-ok="0"] {
    color: var(--danger);
  }
  /* ⚠️ 「没结果」是灰的，不是红的 */
  .tw-meta dd[data-ok="n"] {
    color: var(--text-5);
  }
  .tw-meta dd.slow {
    color: var(--primary);
  }

  .tw-sec {
    margin: 0 0 var(--sp-2);
    font-size: var(--fs-meta);
    font-weight: 600;
    color: var(--text-3);
  }
  .tw-code {
    margin: 0 0 var(--sp-4);
    padding: var(--sp-3);
    max-height: 260px;
    overflow-y: auto;
    background: var(--sunken);
    border: 1px solid var(--border-soft);
    border-radius: var(--r-sm);
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.65;
    color: var(--text-2);
    white-space: pre-wrap;
    word-break: break-word;
  }

  /* ⚠️ 失败原因：列表上有红字，详情里以前反而没有（#387 §1.2 倒挂） */
  .tw-fail-sec {
    color: var(--danger);
  }
  .tw-fail {
    color: var(--danger);
    background: var(--danger-bg);
    border-color: var(--danger-line);
  }

  .tw-hint {
    margin: 0 0 var(--sp-4);
    font-size: var(--fs-meta);
    line-height: 1.65;
    color: var(--text-3);
  }
  /* 「还没写完」是灰的 —— 它不是错误 */
  .tw-hint.tw-lost {
    color: var(--danger);
  }
  /* 「写入时就被截了」要说出来，但也不是错——是产物本身的形状（A7） */
  .tw-hint.tw-warn {
    color: var(--primary);
  }
  .tw-hint.tw-path {
    font-family: var(--font-mono);
    font-size: 11.5px;
    color: var(--text-4);
    word-break: break-all;
  }

  /* A3：折叠处那句「省略了多少」——居中的一道缝，不抢戏也不藏 */
  .tw-fold {
    margin: 0 0 var(--sp-2);
    text-align: center;
    font-family: var(--font-mono);
    font-size: 11.5px;
    color: var(--text-4);
    user-select: none;
  }

  .tw-loading,
  .tw-error {
    padding: var(--sp-5);
    text-align: center;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
  .tw-error {
    color: var(--danger);
  }
</style>
