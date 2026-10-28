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
   * ## ⚠️ 结果内容没有落库
   *
   * `chat_tool_call` 只存 `result_size`（字节数），**不存内容** ——
   * 工具结果可能几 MB，落库不划算。要看结果得回聊天记录里那一条。
   * **这一点必须如实说**，不能让用户以为「界面还没做完」。
   */
  import { ipc } from "$lib/ipc";
  import type { ToolCallDetail } from "$lib/ipc/contract";
  import { t } from "$lib/i18n/index.svelte";
  import { fmtDuration, localTime, SLOW_MS } from "./date";

  let { agentId, seq, onClose }: {
    agentId: string;
    seq: number;
    onClose: () => void;
  } = $props();

  let detail = $state<ToolCallDetail | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);
  let rootEl = $state<HTMLDivElement | null>(null);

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

  $effect(() => {
    rootEl?.focus();
  });

  function onKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    }
  }
</script>

<div class="tw-scrim" onclick={onClose} role="presentation"></div>

<div
  class="tw-drawer"
  role="dialog"
  aria-modal="true"
  aria-label={t().records.toolDetail}
  tabindex="-1"
  bind:this={rootEl}
  onkeydown={onKeydown}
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

      <p class="tw-sec">{t().records.resultField}</p>
      <pre class="tw-code">{detail.resultSize === undefined
          ? t().records.noResult
          : t().records.resultNotStored.replace("{n}", String(detail.resultSize))}</pre>

      <!-- ⚠️ 如实说：这是数据模型限制，不是界面没做完 -->
      <div class="tw-note">
        <strong>{t().records.resultNoteTitle}</strong>
        <p>{t().records.resultNoteBody}</p>
      </div>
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
    font-family: var(--mono);
    font-size: var(--fs-label);
    font-weight: 600;
    background: var(--sunken);
    color: var(--text-2);
    border: 1px solid var(--border);
  }
  .tw-time {
    font-family: var(--mono);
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
    background: var(--hover);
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
    font-family: var(--mono);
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
    color: var(--accent);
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
    font-family: var(--mono);
    font-size: 12px;
    line-height: 1.65;
    color: var(--text-2);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .tw-note {
    padding: var(--sp-2);
    background: var(--info-bg);
    border: 1px solid var(--info-line);
    border-radius: var(--r-sm);
    font-size: 11.5px;
    line-height: 1.65;
    color: var(--text-2);
  }
  .tw-note strong {
    display: block;
    margin-bottom: var(--sp-1);
    color: var(--info);
  }
  .tw-note p {
    margin: 0;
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
