<script lang="ts">
  /**
   * **聊天记录详情抽屉** —— 展开某一轮的完整内容。
   *
   * ## ⚠️⚠️ 渲染**必须复用** `ChatMessage.svelte`，不重写
   *
   * 抽屉渲染消息，跟主界面 `ChatView` 是两套代码。改一处忘另一处
   * ⇒ 同一条消息两个界面长得不一样（「第二份渲染必然漂移」）。
   *
   * ⇒ 通路固定：
   *
   * ```text
   * agentGetTurn(turnId)      →  StoredTurn
   * turnsToChatMessages([t])  →  ChatMessage[]      （已有函数）
   * <ChatMessage {message} />                       （已有组件）
   * ```
   *
   * **这个组件只负责排版（抽屉壳 + 头部概览），不碰消息长什么样。**
   *
   * ## ⚠️ 这跟「不做跳转」不冲突
   *
   * | 动作 | 需要什么 | 做不做 |
   * |---|---|---|
   * | 跳到聊天界面定位 | 虚拟列表 + 历史分页（issue #117） | ❌ 不做 |
   * | 弹窗内展开这一轮 | `agentGetTurn`（**已存在**） | ✅ 做 |
   *
   * `agentGetTurn` 本来就是为这个场景写的（`agent_cmds.rs:528`
   * 「前端在列表页点开某一轮时调」）。
   *
   * ## ⚠️ 只读
   *
   * 底部钉一条提示：这是**记录**，不能在这里继续对话。
   * 不加这条，用户看到完整对话会以为能接着聊。
   */
  import { ipc } from "$lib/ipc";
  import type { StoredTurn } from "$lib/ipc/contract";
  import { t } from "$lib/i18n/index.svelte";
  import { turnsToChatMessages } from "$lib/chat/history";
  import ChatMessage from "$lib/components/ChatMessage.svelte";
  // 键盘契约（Tab 陷阱 / Esc / 焦点归还）—— 与 ToolCallDrawer、工作台浮层共用同一份实现
  import { modalTrap } from "$lib/ui/modal-trap";
  import { fmtDuration, localTime } from "./date";

  let { agentId, turnId, peerAvatar = "AI", onClose }: {
    agentId: string;
    turnId: string;
    peerAvatar?: string;
    onClose: () => void;
  } = $props();

  let turn = $state<StoredTurn | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);

  $effect(() => {
    let alive = true;
    loading = true;
    error = null;
    ipc
      .call("agentGetTurn", { agentId, turnId })
      .then((t0) => {
        if (!alive) return;
        turn = t0;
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

  /** ⚠️ 复用现成函数 —— 别自己拼渲染形状 */
  const messages = $derived(turn ? turnsToChatMessages([turn]) : []);

  // 头部的「这一轮 X 秒」—— ⚠️ 从数据取，不硬编码
  const elapsedLabel = $derived(
    turn?.elapsedMs !== undefined
      ? t().records.thisTurn.replace("{d}", fmtDuration(turn.elapsedMs))
      : "",
  );

</script>

<div class="tr-scrim" onclick={onClose} role="presentation"></div>

<div
  class="tr-drawer"
  role="dialog"
  aria-modal="true"
  aria-label={t().records.turnDetail}
  tabindex="-1"
  use:modalTrap={{ enabled: true, onEscape: onClose }}
  data-testid="turn-drawer"
>
  <div class="tr-head">
    <span class="tr-title">{turn ? localTime(turn.startedAt) : t().records.loading}</span>
    <span class="tr-spacer"></span>
    <button type="button" class="tr-icon" onclick={onClose} aria-label={t().records.close}>
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M4.2 4.2 L11.8 11.8 M11.8 4.2 L4.2 11.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
      </svg>
    </button>
  </div>

  {#if turn}
    <div class="tr-meta">
      <span class="tr-when">{turn.startedAt}</span>
      <!-- ⚠️ 从数据取，不硬编码 —— 设计稿第一版写死「284s」，跟数据 92s 对不上 -->
      {#if elapsedLabel}
        <span class="tr-chip">{elapsedLabel}</span>
      {/if}
      {#if turn.endReason}
        <span class="tr-chip bad">{t().records.abnormalEnd}</span>
      {:else}
        <span class="tr-chip">{t().records.normalEnd}</span>
      {/if}
    </div>
  {/if}

  <div class="tr-body">
    {#if error}
      <div class="tr-error">{t().records.loadFailed}{error}</div>
    {:else if loading}
      <div class="tr-loading">{t().records.loading}</div>
    {:else if !turn}
      <div class="tr-loading">{t().records.turnNotFound}</div>
    {:else if messages.length === 0}
      <div class="tr-loading">{t().records.turnEmpty}</div>
    {:else}
      <div class="tr-stream">
        {#each messages as m (m.id)}
          <ChatMessage message={m} {peerAvatar} />
        {/each}
      </div>
    {/if}
  </div>

  <!-- ⚠️ 只读提示：不加这条，用户会以为能在抽屉里接着聊 -->
  <div class="tr-readonly">
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <rect x="3.4" y="6.8" width="9.2" height="7" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.4" />
      <path d="M5.6 6.8 V5.2 a2.4 2.4 0 0 1 4.8 0 V6.8" fill="none" stroke="currentColor" stroke-width="1.4" />
    </svg>
    <span>{t().records.readonlyNote}</span>
  </div>
</div>

<style>
  .tr-scrim {
    position: absolute;
    inset: 0;
    z-index: 60;
    background: var(--scrim);
  }
  .tr-drawer {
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
     * ⭐ `outline: none` 故意的（#1160 B2）：容器是 `role="dialog" tabindex="-1"`（`:90-96`），
     *   只被程序聚焦（开抽屉时收焦点），Tab 到不了它 ⇒ 不画环。
     */
    outline: none;
  }

  .tr-head {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-3);
    border-bottom: 1px solid var(--border-soft);
    flex: 0 0 auto;
  }
  .tr-title {
    font-size: 13px;
    font-weight: 600;
    color: var(--text-1);
  }
  .tr-spacer {
    flex: 1;
  }
  .tr-icon {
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
  .tr-icon:hover {
    background: var(--accent);
    color: var(--text-1);
  }
  .tr-icon svg {
    width: 15px;
    height: 15px;
  }

  .tr-meta {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    flex-wrap: wrap;
    padding: var(--sp-2) var(--sp-3);
    border-bottom: 1px solid var(--border-soft);
    background: var(--sunken);
    flex: 0 0 auto;
  }
  .tr-when {
    font-family: var(--font-mono);
    font-size: 11.5px;
    color: var(--text-2);
  }
  .tr-chip {
    font-size: var(--fs-label);
    padding: var(--sp-1) var(--sp-2);
    border-radius: 4px;
    background: var(--pane);
    border: 1px solid var(--border);
    color: var(--text-3);
    font-family: var(--font-mono);
  }
  .tr-chip.bad {
    background: var(--danger-bg);
    border-color: var(--danger-line);
    color: var(--danger);
  }

  .tr-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--sp-3);
    overscroll-behavior: contain;
  }

  /* ⚠️ 这里**不写消息样式** —— 全在 `ChatMessage.svelte` 里。
     这个类只管「竖排 + 间距」。 */
  .tr-stream {
    display: flex;
    flex-direction: column;
    gap: var(--sp-3);
  }

  .tr-readonly {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-2) var(--sp-3);
    border-top: 1px solid var(--border-soft);
    background: var(--sunken);
    font-size: 11px;
    color: var(--text-4);
  }
  .tr-readonly svg {
    width: 11px;
    height: 11px;
    flex: 0 0 auto;
    color: var(--text-5);
  }

  .tr-loading,
  .tr-error {
    padding: var(--sp-5);
    text-align: center;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
  .tr-error {
    color: var(--danger);
  }
</style>
