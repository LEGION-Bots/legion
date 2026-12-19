<script lang="ts">
  /**
   * **记录查询弹窗** —— 聊天记录 / 工具记录两个 tab。
   *
   * ## 为什么两个 tab 在同一个弹窗
   *
   * 判据（设计稿 v2）：**搜索意图相同**。你搜「AGENTS.md」时问的是同一件事 ——
   * 「关于这个文件发生过什么」：
   *
   * | tab | 回答 |
   * |---|---|
   * | 聊天记录 | 我说过「按 AGENTS.md 第八条」 |
   * | 工具记录 | 它 `read` 过、`edit` 过 |
   *
   * ⇒ **两个视角，同一个主语。** 拆成两个弹窗，用户得先猜该开哪个。
   *
   * ## ⚠️ 筛选栏**不共享**
   *
   * 消息没有三态（`ok` 是工具的），硬套会让人以为消息也能筛「成功/失败」。
   *
   * ## ⚠️⚠️ 明确不做：任何跳转
   *
   * 本地聊天记录和工具记录**只做查询，不做跳转**（煊 2026-10-28 定）。
   * 聊天界面还缺虚拟列表和历史分页（issue #117），
   * 现在接「跳到那条消息」= 接一个**不存在的能力**，
   * 点了要么无反应、要么把整个历史全量拉进来。
   *
   * ⇒ 两个 tab **各自查询各自的**，谁不依赖谁。
   * 详情抽屉用的是 `agentGetTurn` / `agentGetToolCall`（**都已经存在**），不涉及跳转。
   */
  import { ipc } from "$lib/ipc";
  import type { ToolCallBrief, TurnBrief } from "$lib/ipc/contract";
  import { t } from "$lib/i18n/index.svelte";
  import {
    dayRangeUtc,
    fmtDay,
    fmtDuration,
    groupByDay,
    localDayKey,
    localTime,
    SLOW_MS,
    tzOffsetMinutes,
  } from "./date";
  import DayPicker from "./DayPicker.svelte";
  import ToolCallDrawer from "./ToolCallDrawer.svelte";
  import TurnDrawer from "./TurnDrawer.svelte";
  import { CHAT_PAGE_SIZE, hasMoreChatPage, nextChatCursor } from "./paging";

  let { agentId, agentName, onClose }: {
    agentId: string;
    agentName: string;
    onClose: () => void;
  } = $props();

  type Tab = "chat" | "tool";
  let tab = $state<Tab>("chat");

  // ── 共用：日期筛选（默认不选 —— 煊定） ──
  let selDay = $state<string | undefined>(undefined);
  let showPicker = $state(false);
  let daysWithRecords = $state<ReadonlySet<string> | undefined>(undefined);
  let pickerMonth = $state(currentMonth());

  // ── 聊天记录 ──
  let chatQ = $state("");
  let chatItems = $state<TurnBrief[]>([]);
  let chatLoading = $state(false);
  let chatError = $state<string | null>(null);
  let chatCursor = $state<number | undefined>(undefined);
  let chatHasMore = $state(false);
  let openedTurnId = $state<string | null>(null);

  // ── 工具记录 ──
  let toolQ = $state("");
  let toolName = $state("");
  let toolOk = $state<"" | "succeeded" | "failed" | "pending">("");
  let toolItems = $state<ToolCallBrief[]>([]);
  let toolStatus = $state<{ matched: number; scanned: number; hasMore: boolean } | null>(null);
  let toolLoading = $state(false);
  let toolError = $state<string | null>(null);
  let toolCursor = $state<number | undefined>(undefined);
  let openedToolSeq = $state<number | null>(null);

  let rootEl = $state<HTMLDivElement | null>(null);
  let returnFocusTo: HTMLElement | null = null;

  $effect(() => {
    returnFocusTo = document.activeElement as HTMLElement | null;
    rootEl?.focus();
    return () => {
      queueMicrotask(() => returnFocusTo?.focus?.());
    };
  });

  // ⭐ 日期范围：把「本地某一天」换成 UTC 闭区间
  const range = $derived(selDay ? dayRangeUtc(selDay) : undefined);

  // ── 加载：聊天记录 ──
  $effect(() => {
    if (tab !== "chat") return;
    const q = chatQ.trim();
    const r = range;
    void loadChat(q, r);
  });

  // ── 加载：工具记录 ──
  $effect(() => {
    if (tab !== "tool") return;
    const q = toolQ.trim();
    const name = toolName;
    const ok = toolOk;
    const r = range;
    void loadTools(q, name, ok, r);
  });

  // ── 加载：哪些天有记录（日历置灰用） ──
  $effect(() => {
    void loadActiveDays(pickerMonth.year, pickerMonth.month);
  });

  async function loadChat(q: string, r: { from: string; to: string } | undefined) {
    chatLoading = true;
    chatError = null;
    chatCursor = undefined;
    try {
      const rows = await ipc.call("agentGetMessages", {
        agentId,
        limit: CHAT_PAGE_SIZE,
        ...(q ? { q } : {}),
        ...(r ? { from: r.from, to: r.to } : {}),
      });
      chatItems = rows;
      // ⭐ 翻页游标：下一页的 `beforeSeq` = 本页**最后一条**的 cursor（新的在前）
      //    以前这里漏了赋值 ⇒ `loadMoreChat` 第一行 `chatCursor === undefined` 直接返回
      chatCursor = nextChatCursor(rows);
      chatHasMore = hasMoreChatPage(rows);
    } catch (e) {
      // ⚠️ 失败要**如实说**，不能显示成「没有记录」
      chatError = String(e);
      chatItems = [];
    } finally {
      chatLoading = false;
    }
  }

  async function loadTools(
    q: string,
    name: string,
    ok: "" | "succeeded" | "failed" | "pending",
    r: { from: string; to: string } | undefined,
  ) {
    toolLoading = true;
    toolError = null;
    toolCursor = undefined;
    try {
      const page = await ipc.call("agentGetToolCalls", {
        agentId,
        limit: 50,
        ...(q ? { q } : {}),
        ...(name ? { name } : {}),
        ...(ok ? { ok } : {}),
        ...(r ? { from: r.from, to: r.to } : {}),
      });
      toolItems = page.items;
      toolStatus = page.status;
      toolCursor = page.nextCursor;
    } catch (e) {
      toolError = String(e);
      toolItems = [];
      toolStatus = null;
    } finally {
      toolLoading = false;
    }
  }

  async function loadActiveDays(year: number, month: number) {
    try {
      const days = await ipc.call("agentGetActiveDays", {
        agentId,
        year,
        month,
        tzOffsetMinutes: tzOffsetMinutes(),
      });
      daysWithRecords = new Set(days);
    } catch {
      // ⚠️ 拿不到就**留 undefined**（= 全部可点），不要当成空集合
      //    （空集合会全置灰 = 告诉用户「这天没有记录」，但实际是「不知道」）
      daysWithRecords = undefined;
    }
  }

  async function loadMoreChat() {
    // ⚠️ `chatLoading` 兼作**连点防线**：await 期间 chatCursor 还没推进，
    //    连点两次会把同一页塞两遍。
    if (chatCursor === undefined || chatLoading) return;
    chatLoading = true;
    const q = chatQ.trim();
    const r = range;
    try {
      const rows = await ipc.call("agentGetMessages", {
        agentId,
        beforeSeq: chatCursor,
        limit: CHAT_PAGE_SIZE,
        ...(q ? { q } : {}),
        ...(r ? { from: r.from, to: r.to } : {}),
      });
      chatItems = [...chatItems, ...rows];
      chatCursor = nextChatCursor(rows);
      chatHasMore = hasMoreChatPage(rows);
    } catch (e) {
      chatError = String(e);
    } finally {
      chatLoading = false;
    }
  }

  async function loadMoreTools() {
    if (toolCursor === undefined) return;
    const q = toolQ.trim();
    const r = range;
    try {
      const page = await ipc.call("agentGetToolCalls", {
        agentId,
        cursor: toolCursor,
        limit: 50,
        ...(q ? { q } : {}),
        ...(toolName ? { name: toolName } : {}),
        ...(toolOk ? { ok: toolOk } : {}),
        ...(r ? { from: r.from, to: r.to } : {}),
      });
      toolItems = [...toolItems, ...page.items];
      toolCursor = page.nextCursor;
    } catch (e) {
      toolError = String(e);
    }
  }

  function pickDay(key: string) {
    selDay = key;
    showPicker = false;
    const [y, m] = key.split("-").map(Number);
    pickerMonth = { year: y, month: m };
  }

  function clearDay() {
    selDay = undefined;
  }

  function switchTab(next: Tab) {
    if (tab === next) return;
    tab = next;
    showPicker = false;
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key !== "Escape") return;
    // ⚠️ 有抽屉先关抽屉（抽屉是「更上一层」）
    if (openedTurnId !== null) {
      openedTurnId = null;
      return;
    }
    if (openedToolSeq !== null) {
      openedToolSeq = null;
      return;
    }
    if (showPicker) {
      showPicker = false;
      return;
    }
    e.preventDefault();
    onClose();
  }

  function currentMonth(): { year: number; month: number } {
    const n = new Date();
    return { year: n.getFullYear(), month: n.getMonth() + 1 };
  }

  // ── 派生：分组 ──
  const chatGroups = $derived(groupByDay(chatItems, (r) => localDayKey(r.startedAt)));
  const toolGroups = $derived(groupByDay(toolItems, (r) => localDayKey(r.startedAt)));

  const okCounts = $derived({
    all: toolStatus?.scanned ?? toolItems.length,
    succeeded: toolItems.filter((r) => r.ok === true).length,
    failed: toolItems.filter((r) => r.ok === false).length,
    pending: toolItems.filter((r) => r.ok === undefined).length,
  });
</script>

<svelte:window onkeydown={onKeydown} />

<div class="rd-scrim" onclick={onClose} role="presentation"></div>

<div
  class="rd-dialog"
  role="dialog"
  aria-modal="true"
  aria-label={t().records.title}
  tabindex="-1"
  bind:this={rootEl}
  data-testid="records-dialog"
>
  <div class="rd-head">
    <h2 class="rd-title">{t().records.title}</h2>
    <span class="rd-who">{agentName}</span>
    <span class="rd-spacer"></span>
    <button type="button" class="rd-icon" onclick={onClose} aria-label={t().records.close}>
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M4.2 4.2 L11.8 11.8 M11.8 4.2 L4.2 11.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
      </svg>
    </button>
  </div>

  <div class="rd-tabs" role="tablist">
    <button
      type="button"
      class="rd-tab"
      class:on={tab === "chat"}
      role="tab"
      aria-selected={tab === "chat"}
      data-tab="chat"
      onclick={() => switchTab("chat")}
    >
      {t().records.tabChat}
      <span class="rd-count">{chatItems.length}</span>
    </button>
    <button
      type="button"
      class="rd-tab"
      class:on={tab === "tool"}
      role="tab"
      aria-selected={tab === "tool"}
      data-tab="tool"
      onclick={() => switchTab("tool")}
    >
      {t().records.tabTool}
      <span class="rd-count">{okCounts.all}</span>
    </button>
  </div>

  <div class="rd-filters">
    <div class="rd-searchrow">
      {#if tab === "chat"}
        <div class="rd-searchbox">
          <svg class="rd-mag" viewBox="0 0 16 16" aria-hidden="true">
            <circle cx="7" cy="7" r="4.4" fill="none" stroke="currentColor" stroke-width="1.5" />
            <path d="M10.3 10.3 L13.6 13.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
          {#if selDay}
            <span class="rd-chip">
              <svg class="rd-cal" viewBox="0 0 16 16" aria-hidden="true">
                <rect x="2.2" y="3.4" width="11.6" height="10.4" rx="1.6" fill="none" stroke="currentColor" stroke-width="1.4" />
                <path d="M2.2 6.6 H13.8" stroke="currentColor" stroke-width="1.4" />
              </svg>
              <span>{fmtDay(selDay, t().records.dateShort)}</span>
              <button type="button" onclick={clearDay} aria-label={t().records.clearDay}>
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <path d="M4.2 4.2 L11.8 11.8 M11.8 4.2 L4.2 11.8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
                </svg>
              </button>
            </span>
          {:else}
            <button type="button" class="rd-calbtn" onclick={() => (showPicker = !showPicker)} title={t().records.pickDay}>
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <rect x="2.2" y="3.4" width="11.6" height="10.4" rx="1.6" fill="none" stroke="currentColor" stroke-width="1.4" />
                <path d="M2.2 6.6 H13.8" stroke="currentColor" stroke-width="1.4" />
                <path d="M5.4 2.2 V4.4 M10.6 2.2 V4.4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
              </svg>
            </button>
          {/if}
          <input bind:value={chatQ} placeholder={t().records.searchChat} aria-label={t().records.searchChat} />
        </div>
      {:else}
        <div class="rd-searchbox">
          <svg class="rd-mag" viewBox="0 0 16 16" aria-hidden="true">
            <circle cx="7" cy="7" r="4.4" fill="none" stroke="currentColor" stroke-width="1.5" />
            <path d="M10.3 10.3 L13.6 13.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
          {#if selDay}
            <span class="rd-chip">
              <svg class="rd-cal" viewBox="0 0 16 16" aria-hidden="true">
                <rect x="2.2" y="3.4" width="11.6" height="10.4" rx="1.6" fill="none" stroke="currentColor" stroke-width="1.4" />
                <path d="M2.2 6.6 H13.8" stroke="currentColor" stroke-width="1.4" />
              </svg>
              <span>{fmtDay(selDay, t().records.dateShort)}</span>
              <button type="button" onclick={clearDay} aria-label={t().records.clearDay}>
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <path d="M4.2 4.2 L11.8 11.8 M11.8 4.2 L4.2 11.8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
                </svg>
              </button>
            </span>
          {:else}
            <button type="button" class="rd-calbtn" onclick={() => (showPicker = !showPicker)} title={t().records.pickDay}>
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <rect x="2.2" y="3.4" width="11.6" height="10.4" rx="1.6" fill="none" stroke="currentColor" stroke-width="1.4" />
                <path d="M2.2 6.6 H13.8" stroke="currentColor" stroke-width="1.4" />
                <path d="M5.4 2.2 V4.4 M10.6 2.2 V4.4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
              </svg>
            </button>
          {/if}
          <input bind:value={toolQ} placeholder={t().records.searchTool} aria-label={t().records.searchTool} />
        </div>
      {/if}

      {#if showPicker}
        <DayPicker
          value={selDay}
          {daysWithRecords}
          month={pickerMonth}
          onPick={pickDay}
          onClose={() => (showPicker = false)}
        />
      {/if}
    </div>

    {#if tab === "chat"}
      <div class="rd-statusrow">
        <span class="rd-hint">{t().records.chatHint}</span>
      </div>
    {:else}
      <div class="rd-statusrow">
        <button
          type="button"
          class="rd-seg"
          class:on={toolOk === ""}
          onclick={() => (toolOk = "")}
        >
          {t().records.all} <span class="rd-n">{okCounts.all}</span>
        </button>
        <button
          type="button"
          class="rd-seg ok"
          class:on={toolOk === "succeeded"}
          onclick={() => (toolOk = "succeeded")}
        >
          {t().records.succeeded} <span class="rd-n">{okCounts.succeeded}</span>
        </button>
        <button
          type="button"
          class="rd-seg bad"
          class:on={toolOk === "failed"}
          onclick={() => (toolOk = "failed")}
        >
          {t().records.failed} <span class="rd-n">{okCounts.failed}</span>
        </button>
        <button
          type="button"
          class="rd-seg pend"
          class:on={toolOk === "pending"}
          onclick={() => (toolOk = "pending")}
        >
          {t().records.pending} <span class="rd-n">{okCounts.pending}</span>
        </button>
        <span class="rd-spacer"></span>
        <input
          class="rd-nameinput"
          bind:value={toolName}
          placeholder={t().records.toolNameFilter}
          aria-label={t().records.toolNameFilter}
        />
      </div>
    {/if}
  </div>

  <div class="rd-list">
    {#if tab === "chat"}
      {#if chatError}
        <!-- ⚠️ 失败要如实说，不能显示成「没有记录」 -->
        <div class="rd-error">{t().records.loadFailed}{chatError}</div>
      {:else if chatLoading && chatItems.length === 0}
        <div class="rd-loading">{t().records.loading}</div>
      {:else if chatItems.length === 0}
        <div class="rd-empty">
          <p class="rd-empty-t1">{t().records.emptyChat}</p>
          <p class="rd-empty-t2">{t().records.emptyHint}</p>
        </div>
      {:else}
        {#each chatGroups as g (g.day)}
          <div class="rd-daylabel">{fmtDay(g.day, t().records.dateFull)}</div>
          {#each g.items as r (r.id)}
            <button
              type="button"
              class="rd-mrow"
              data-turn-id={r.id}
              onclick={() => (openedTurnId = r.id)}
            >
              <span class="rd-time">{localTime(r.startedAt)}</span>
              <span class="rd-body">
                <span class="rd-ask">
                  {#if r.endReason}
                    <svg class="rd-warn" viewBox="0 0 16 16" aria-hidden="true">
                      <path d="M8 2.4 L14.2 13.2 H1.8 Z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" />
                      <path d="M8 6.2 V9.4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
                    </svg>
                  {/if}
                  {r.firstUser}
                </span>
                {#if r.lastReply}
                  <!-- ⚠️ 全文给进去，让 CSS 截（text-overflow: ellipsis）。
                       后端不截、前端也不截 —— 拉宽窗口自动多显示，复制出来是全文。 -->
                  <span class="rd-reply">{r.lastReply}</span>
                {/if}
              </span>
              <span class="rd-count2">{r.messageCount}</span>
              <svg class="rd-chev" viewBox="0 0 16 16" aria-hidden="true">
                <path d="M6 3.6 L10.4 8 L6 12.4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
            </button>
          {/each}
        {/each}
        {#if chatHasMore}
          <button type="button" class="rd-more" onclick={loadMoreChat}>{t().records.loadMore}</button>
        {/if}
      {/if}
    {:else}
      {#if toolError}
        <div class="rd-error">{t().records.loadFailed}{toolError}</div>
      {:else if toolLoading && toolItems.length === 0}
        <div class="rd-loading">{t().records.loading}</div>
      {:else if toolItems.length === 0}
        <div class="rd-empty">
          <p class="rd-empty-t1">{t().records.emptyTool}</p>
          {#if toolStatus}
            <!-- ⭐ 态势：让用户分得清「真的只有几条」和「筛条件太窄」 -->
            <p class="rd-empty-t2">
              {t().records.scanned.replace("{n}", String(toolStatus.scanned))}
            </p>
          {/if}
        </div>
      {:else}
        {#each toolGroups as g (g.day)}
          <div class="rd-daylabel">{fmtDay(g.day, t().records.dateFull)}</div>
          {#each g.items as r (r.seq)}
            <button
              type="button"
              class="rd-trow"
              class:is-failed={r.ok === false}
              data-tool-seq={r.seq}
              onclick={() => (openedToolSeq = r.seq)}
            >
              <span class="rd-time">{localTime(r.startedAt)}</span>
              <span class="rd-tname" data-tool={r.name}>{r.name}</span>
              <span class="rd-ok" data-ok={r.ok === true ? "1" : r.ok === false ? "0" : "n"}>
                {#if r.ok === true}
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M3.2 8.6 L6.4 11.8 L12.8 4.6" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" />
                  </svg>
                {:else if r.ok === false}
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M4.4 4.4 L11.6 11.6 M11.6 4.4 L4.4 11.6" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" />
                  </svg>
                {:else}
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <circle cx="8" cy="8" r="6" fill="none" stroke="currentColor" stroke-width="1.4" />
                    <path d="M6.3 6.2a1.8 1.8 0 1 1 2.2 1.8c-.4.15-.5.5-.5.9" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
                    <circle cx="8" cy="11.4" r=".85" fill="currentColor" />
                  </svg>
                {/if}
              </span>
              <span class="rd-dur" class:slow={(r.elapsedMs ?? 0) >= SLOW_MS}>
                {fmtDuration(r.elapsedMs)}
              </span>
              <span class="rd-args">
                {r.argsPreview}{#if r.argsPreview.length < r.argsSize - 4}<span class="rd-ellip">…</span>{/if}
                {#if r.detail}<span class="rd-detail">{r.detail}</span>{/if}
              </span>
              <svg class="rd-chev" viewBox="0 0 16 16" aria-hidden="true">
                <path d="M6 3.6 L10.4 8 L6 12.4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
            </button>
          {/each}
        {/each}
        {#if toolStatus?.hasMore}
          <button type="button" class="rd-more" onclick={loadMoreTools}>{t().records.loadMore}</button>
        {/if}
      {/if}
    {/if}
  </div>

  <div class="rd-foot">
    {#if tab === "chat"}
      <span>{t().records.showing.replace("{n}", String(chatItems.length))}</span>
    {:else if toolStatus}
      <span>
        {t().records.showingOf
          .replace("{m}", String(toolItems.length))
          .replace("{n}", String(toolStatus.matched))
          .replace("{s}", String(toolStatus.scanned))}
      </span>
    {/if}
  </div>

  {#if openedTurnId}
    <TurnDrawer agentId={agentId} turnId={openedTurnId} onClose={() => (openedTurnId = null)} />
  {/if}
  {#if openedToolSeq !== null}
    <ToolCallDrawer agentId={agentId} seq={openedToolSeq} onClose={() => (openedToolSeq = null)} />
  {/if}
</div>

<style>
  .rd-scrim {
    position: fixed;
    inset: 0;
    z-index: 50;
    background: var(--scrim);
  }

  .rd-dialog {
    position: fixed;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    z-index: 51;
    width: 760px;
    max-width: calc(100vw - 40px);
    height: 720px;
    max-height: calc(100vh - 40px);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--pane);
    border: 1px solid var(--border);
    border-radius: var(--r-pane);
    box-shadow: var(--shadow-card), var(--shadow-seg);
    /*
     * ⭐ `outline: none` 是**故意的，不是漏了环**（#1160 B2 逐条判定）：
     *   这个容器是 `tabindex="-1"` 的对话框壳（`:287-291`），只会被**代码**聚焦
     *   （开框时把焦点收进来），Tab 到不了它 ⇒ 给它画环只会添一圈噪音。
     *   真正的焦点在框内的控件上，它们各自有环。
     */
    outline: none;
  }

  .rd-head {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-3) var(--sp-4) var(--sp-2);
    flex: 0 0 auto;
  }
  .rd-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }
  .rd-who {
    font-size: var(--fs-meta);
    color: var(--text-4);
    font-family: var(--font-mono);
  }
  .rd-spacer {
    flex: 1;
  }
  .rd-icon {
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
  .rd-icon:hover {
    background: var(--accent);
    color: var(--text-1);
  }
  .rd-icon svg {
    width: 15px;
    height: 15px;
  }

  .rd-tabs {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    padding: 0 var(--sp-4);
    flex: 0 0 auto;
    border-bottom: 1px solid var(--border);
  }
  .rd-tab {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
    height: 34px;
    padding: 0 var(--sp-3);
    /* spacing-exempt: -1px 是让 tab 下划线与容器边框重叠的经典技巧，不是间距 */
    margin-bottom: -1px;
    background: transparent;
    border: 0;
    border-bottom: 2px solid transparent;
    font: inherit;
    font-size: 12.5px;
    font-weight: 500;
    color: var(--text-3);
    cursor: pointer;
  }
  .rd-tab:hover {
    color: var(--text-2);
  }
  .rd-tab.on {
    color: var(--text-1);
    border-bottom-color: var(--primary);
    font-weight: 600;
  }
  .rd-count {
    font-family: var(--font-mono);
    font-size: var(--fs-label);
    color: var(--text-4);
    font-weight: 600;
  }
  .rd-tab.on .rd-count {
    color: var(--primary);
  }

  .rd-filters {
    padding: var(--sp-3) var(--sp-4) var(--sp-2);
    flex: 0 0 auto;
  }
  .rd-searchrow {
    position: relative;
    display: flex;
    align-items: center;
  }
  .rd-searchbox {
    flex: 1;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    height: 34px;
    padding: 0 var(--sp-2);
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
  }
  .rd-searchbox:focus-within {
    border-color: var(--border-hi);
    background: var(--pane-2);
  }
  .rd-mag {
    width: 14px;
    height: 14px;
    flex: 0 0 auto;
    color: var(--text-5);
  }
  .rd-searchbox input {
    flex: 1;
    min-width: 60px;
    border: 0;
    /* 环在父级 `:724 .rd-searchbox:focus-within`（边框变色 + 底色变浅）—— #1160 B2 */
    outline: 0;
    background: transparent;
    color: var(--text-1);
    font: inherit;
    font-size: 12.5px;
  }
  .rd-searchbox input::placeholder {
    color: var(--text-5);
  }

  .rd-calbtn {
    width: 22px;
    height: 22px;
    flex: 0 0 auto;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--text-4);
    cursor: pointer;
    display: grid;
    place-items: center;
  }
  .rd-calbtn:hover {
    background: var(--accent);
    color: var(--text-2);
  }
  .rd-calbtn svg {
    width: 13px;
    height: 13px;
  }

  .rd-chip {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
    height: 22px;
    padding: 0 var(--sp-1) 0 var(--sp-2);
    background: var(--brand-soft);
    color: var(--primary);
    border: 1px solid var(--brand-line);
    border-radius: 5px;
    font-size: var(--fs-meta);
    font-weight: 500;
    white-space: nowrap;
    flex: 0 0 auto;
  }
  .rd-cal {
    width: 11px;
    height: 11px;
  }
  .rd-chip button {
    border: 0;
    background: transparent;
    color: inherit;
    cursor: pointer;
    padding: 0 var(--sp-1);
    opacity: 0.7;
    display: grid;
    place-items: center;
  }
  .rd-chip button:hover {
    opacity: 1;
  }
  .rd-chip button svg {
    width: 10px;
    height: 10px;
  }

  .rd-statusrow {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    margin-top: var(--sp-2);
    flex-wrap: wrap;
  }
  .rd-hint {
    font-size: var(--fs-label);
    color: var(--text-5);
  }
  .rd-seg {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
    height: 26px;
    padding: 0 var(--sp-2);
    background: transparent;
    border: 1px solid var(--border);
    border-radius: 6px;
    font: inherit;
    font-size: var(--fs-meta);
    font-weight: 500;
    color: var(--text-2);
    cursor: pointer;
  }
  .rd-seg:hover {
    background: var(--accent);
  }
  .rd-seg .rd-n {
    font-family: var(--font-mono);
    font-size: var(--fs-label);
    color: var(--text-4);
    font-weight: 600;
  }
  .rd-seg.on {
    background: var(--brand-soft);
    border-color: var(--brand-line);
    color: var(--primary);
  }
  .rd-seg.on .rd-n {
    color: var(--primary);
  }
  .rd-seg.ok.on {
    background: var(--ok-bg);
    border-color: var(--ok-line);
    color: var(--ok);
  }
  .rd-seg.ok.on .rd-n {
    color: var(--ok);
  }
  .rd-seg.bad.on {
    background: var(--danger-bg);
    border-color: var(--danger-line);
    color: var(--danger);
  }
  .rd-seg.bad.on .rd-n {
    color: var(--danger);
  }
  .rd-seg.pend.on {
    background: var(--info-bg);
    border-color: var(--info-line);
    color: var(--info);
  }
  .rd-seg.pend.on .rd-n {
    color: var(--info);
  }
  .rd-nameinput {
    width: 130px;
    height: 26px;
    padding: 0 var(--sp-2);
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: 6px;
    color: var(--text-2);
    font: inherit;
    font-size: var(--fs-meta);
  }
  .rd-nameinput::placeholder {
    color: var(--text-5);
  }

  .rd-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    border-top: 1px solid var(--border-soft);
    overscroll-behavior: contain;
  }

  .rd-daylabel {
    position: sticky;
    top: 0;
    z-index: 2;
    padding: var(--sp-2) var(--sp-4) var(--sp-2);
    background: var(--pane);
    font-size: var(--fs-meta);
    font-weight: 600;
    color: var(--text-3);
    border-bottom: 1px solid var(--border-soft);
  }

  /* ── 聊天记录行（两行制）── */
  .rd-mrow {
    display: grid;
    grid-template-columns: 62px 1fr 30px 16px;
    align-items: start;
    gap: var(--sp-2);
    width: 100%;
    padding: var(--sp-2) var(--sp-4) var(--sp-2);
    background: transparent;
    border: 0;
    border-bottom: 1px solid var(--border-soft);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .rd-mrow:hover {
    background: var(--accent);
  }
  .rd-mrow:focus-visible {
    outline: 2px solid var(--brand-line);
    outline-offset: -2px;
  }
  .rd-mrow .rd-time {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-4);
    text-align: right;
    /* spacing-exempt: 1px 是对齐文字基线的微调，不是间距 */
    padding-top: 1px;
  }
  .rd-body {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
    min-width: 0;
  }
  .rd-ask {
    font-size: 12.5px;
    font-weight: 500;
    color: var(--text-1);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rd-warn {
    width: 11px;
    height: 11px;
    color: var(--danger);
    margin-right: var(--sp-1);
    vertical-align: -1px;
  }
  /* ⚠️ 结论段全文塞进来，让 CSS 截 —— 不在这里二次截字符串 */
  .rd-reply {
    font-size: 11.5px;
    color: var(--text-4);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rd-count2 {
    font-family: var(--font-mono);
    font-size: var(--fs-label);
    color: var(--text-4);
    text-align: right;
    /* spacing-exempt: 2px 是对齐文字基线的微调，不是间距 */
    padding-top: 2px;
  }

  /* ── 工具记录行 ── */
  .rd-trow {
    display: grid;
    grid-template-columns: 62px 92px 18px 54px 1fr 16px;
    align-items: center;
    gap: var(--sp-2);
    width: 100%;
    padding: var(--sp-2) var(--sp-4);
    background: transparent;
    border: 0;
    border-bottom: 1px solid var(--border-soft);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .rd-trow:hover {
    background: var(--accent);
  }
  .rd-trow:focus-visible {
    outline: 2px solid var(--brand-line);
    outline-offset: -2px;
  }
  .rd-trow .rd-time {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-4);
    text-align: right;
  }
  .rd-tname {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 20px;
    padding: 0 var(--sp-2);
    border-radius: 4px;
    font-family: var(--font-mono);
    font-size: var(--fs-label);
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    background: var(--sunken);
    color: var(--text-2);
    border: 1px solid var(--border);
  }
  .rd-ok {
    display: grid;
    place-items: center;
  }
  .rd-ok svg {
    width: 12px;
    height: 12px;
  }
  .rd-ok[data-ok="1"] {
    color: var(--ok);
  }
  .rd-ok[data-ok="0"] {
    color: var(--danger);
  }
  /* ⚠️ 「没结果」是灰的，不是红的 —— 它不是失败 */
  .rd-ok[data-ok="n"] {
    color: var(--text-5);
  }
  .rd-dur {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-3);
    text-align: right;
  }
  .rd-dur.slow {
    color: var(--primary);
  }
  .rd-args {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rd-ellip {
    color: var(--text-5);
  }
  .rd-detail {
    color: var(--danger);
  }

  .rd-chev {
    width: 11px;
    height: 11px;
    color: var(--text-5);
  }
  .rd-mrow:hover .rd-chev,
  .rd-trow:hover .rd-chev {
    color: var(--text-3);
  }

  .rd-more {
    display: block;
    width: 100%;
    padding: var(--sp-2);
    background: transparent;
    border: 0;
    border-top: 1px solid var(--border-soft);
    font: inherit;
    font-size: var(--fs-meta);
    color: var(--text-3);
    cursor: pointer;
  }
  .rd-more:hover {
    background: var(--accent);
    color: var(--text-1);
  }

  .rd-loading,
  .rd-error {
    padding: var(--sp-5) var(--sp-4);
    text-align: center;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
  .rd-error {
    color: var(--danger);
  }

  .rd-empty {
    /* spacing-exempt: 空态需要比 --sp-6(32px) 更大的留白，56px 是刻意的 */
    padding: 56px var(--sp-5);
    text-align: center;
  }
  .rd-empty-t1 {
    margin: 0 0 var(--sp-2);
    font-size: 13px;
    font-weight: 500;
    color: var(--text-3);
  }
  .rd-empty-t2 {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .rd-foot {
    flex: 0 0 auto;
    padding: var(--sp-2) var(--sp-4);
    border-top: 1px solid var(--border-soft);
    background: var(--pane);
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
</style>
