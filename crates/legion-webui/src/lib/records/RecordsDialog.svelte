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
   *
   * ## 壳与控件走 shadcn（#1807）
   *
   * | 原来 | 现在 |
   * |---|---|
   * | `.rd-scrim` + `.rd-dialog`（手写 `role=dialog` / 焦点 / Esc） | `Dialog.Root / Content / Header / Title` |
   * | `.rd-tabs` / `.rd-tab`（手写 `role=tablist`） | `Tabs`（`line` 变体） |
   * | `.rd-searchbox` + 自绘放大镜 | `InputGroup` |
   * | `DayPicker.svelte`（自绘月历，123 行 style） | `Popover` + `Calendar`（`isDateUnavailable` 管置灰） |
   * | `.rd-seg` 四段 | `ToggleGroup` |
   * | `.rd-nameinput` | `Input` |
   * | `.rd-more` | `Button` |
   * | `.rd-empty` / `.rd-loading` / `.rd-error` | `Empty` / `Skeleton` / 文字 |
   * | `TurnDrawer` / `ToolCallDrawer` 自绘抽屉 | `Sheet` |
   *
   * ⚠️ **行版式没换**：`rd-daylabel` / `rd-mrow` / `rd-trow` … 那套 scoped CSS 还在
   * —— shadcn 没有「行」的对应件，重排是视觉决定（不在这一单）。
   *
   * ⚠️ 日历的「哪些天有记录」：`daysWithRecords === undefined` ⇒ **全部可点**
   * （不知道 ≠ 没有，见 `date.ts` 的 `isDayUnavailable`）。
   */
  import { ipc } from "$lib/ipc";
  import type { ToolCallBrief, TurnBrief } from "$lib/ipc/contract";
  import { getLocale, t } from "$lib/i18n/index.svelte";
  import { CalendarDate, parseDate, type DateValue } from "@internationalized/date";
  import {
    dayKeyOf,
    dayRangeUtc,
    fmtDay,
    fmtDuration,
    groupByDay,
    isDayUnavailable,
    localDayKey,
    localTime,
    SLOW_MS,
    tzOffsetMinutes,
  } from "./date";
  import TurnDrawer from "./TurnDrawer.svelte";
  import ToolCallDrawer from "./ToolCallDrawer.svelte";
  import { CHAT_PAGE_SIZE, hasMoreChatPage, nextChatCursor } from "./paging";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Tabs from "$lib/components/ui/tabs/index.js";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import * as Popover from "$lib/components/ui/popover/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import * as Empty from "$lib/components/ui/empty/index.js";
  import { Calendar } from "$lib/components/ui/calendar/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Skeleton } from "$lib/components/ui/skeleton/index.js";
  import CalendarIcon from "@lucide/svelte/icons/calendar";
  import ChevronRightIcon from "@lucide/svelte/icons/chevron-right";
  import CircleCheckIcon from "@lucide/svelte/icons/circle-check";
  import CircleHelpIcon from "@lucide/svelte/icons/circle-help";
  import CircleXIcon from "@lucide/svelte/icons/circle-x";
  import SearchIcon from "@lucide/svelte/icons/search";
  import TriangleAlertIcon from "@lucide/svelte/icons/triangle-alert";
  import XIcon from "@lucide/svelte/icons/x";

  let { agentId, agentName, onClose }: {
    agentId: string;
    agentName: string;
    onClose: () => void;
  } = $props();

  type Tab = "chat" | "tool";
  let tab = $state<Tab>("chat");

  /** `Dialog.Root` 恒开：父组件用 `{#if recordsOpen}` 挂载，关 = 卸载。 */
  let open = $state(true);

  // ── 共用：日期筛选（默认不选 —— 煊定） ──
  let selDay = $state<string | undefined>(undefined);
  let showPicker = $state(false);
  let daysWithRecords = $state<ReadonlySet<string> | undefined>(undefined);
  /** Calendar 的视图月（`bind:placeholder`）—— 翻月就重新拉那个月的 active days */
  let calMonth = $state<DateValue>(todayDate());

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

  /** 加载骨架条数（固定六条，够填满一屏的视觉节奏） */
  const SKELETON_ROWS = [0, 1, 2, 3, 4, 5];

  /** Calendar 的当前值：`selDay`（`"2026-10-28"`）→ `CalendarDate` */
  const calValue = $derived(selDay ? parseDate(selDay) : undefined);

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
    void loadActiveDays(calMonth.year, calMonth.month);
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
    calMonth = parseDate(key);
  }

  function clearDay() {
    selDay = undefined;
  }

  /** Calendar 的 `isDateUnavailable`：没记录的日子置灰不可点；还不知道 ⇒ 全部可点 */
  function dateUnavailable(date: DateValue): boolean {
    return isDayUnavailable(dayKeyOf(date), daysWithRecords);
  }

  function onCalendarPick(v: DateValue | undefined) {
    if (!v) return;
    pickDay(dayKeyOf(v));
  }

  function onToolOkChange(v: string) {
    toolOk = v === "" || v === "all" ? "" : (v as "succeeded" | "failed" | "pending");
  }

  function switchTab(next: Tab) {
    if (tab === next) return;
    tab = next;
    showPicker = false;
  }

  function todayDate(): CalendarDate {
    const n = new Date();
    return new CalendarDate(n.getFullYear(), n.getMonth() + 1, n.getDate());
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

{#snippet dayFilter()}
  {#if selDay}
    <Badge variant="secondary" class="gap-1 font-normal">
      {fmtDay(selDay, t().records.dateShort)}
      <button
        type="button"
        class="hover:text-foreground cursor-pointer"
        onclick={clearDay}
        aria-label={t().records.clearDay}
      >
        <XIcon class="size-3" />
      </button>
    </Badge>
  {:else}
    <Popover.Root bind:open={showPicker}>
      <Popover.Trigger>
        {#snippet child({ props })}
          <Button
            {...props}
            variant="ghost"
            size="icon-sm"
            aria-label={t().records.pickDay}
            title={t().records.pickDay}
          >
            <CalendarIcon />
          </Button>
        {/snippet}
      </Popover.Trigger>
      <Popover.Content class="w-auto p-0" align="start">
        <Calendar
          type="single"
          value={calValue}
          bind:placeholder={calMonth}
          locale={getLocale()}
          weekStartsOn={1}
          calendarLabel={t().records.pickDay}
          isDateUnavailable={dateUnavailable}
          onValueChange={onCalendarPick}
        />
        <p class="text-muted-foreground border-border border-t px-3 py-2 text-center text-xs">
          {t().records.oneDayOnly}
        </p>
      </Popover.Content>
    </Popover.Root>
  {/if}
{/snippet}

<Dialog.Root bind:open onOpenChange={(v) => !v && onClose()}>
  <Dialog.Content
    class="flex h-[720px] max-h-[calc(100vh-40px)] w-[760px] max-w-[calc(100vw-40px)] flex-col gap-0 overflow-hidden p-0 sm:max-w-[760px]"
    data-testid="records-dialog"
  >
    <Dialog.Header class="flex-row items-center gap-2 px-4 pt-3 pb-2 pr-12">
      <Dialog.Title>{t().records.title}</Dialog.Title>
      <Dialog.Description class="font-mono text-xs">{agentName}</Dialog.Description>
    </Dialog.Header>

    <Tabs.Root value={tab} onValueChange={(v) => switchTab(v as Tab)} class="min-h-0 flex-1 gap-0">
      <Tabs.List
        variant="line"
        class="border-border w-full justify-start rounded-none border-b px-4"
      >
        <Tabs.Trigger value="chat" class="flex-none px-2.5" data-tab="chat">
          {t().records.tabChat}
          <Badge variant="secondary" class="font-mono">{chatItems.length}</Badge>
        </Tabs.Trigger>
        <Tabs.Trigger value="tool" class="flex-none px-2.5" data-tab="tool">
          {t().records.tabTool}
          <Badge variant="secondary" class="font-mono">{okCounts.all}</Badge>
        </Tabs.Trigger>
      </Tabs.List>

      <!-- ⚠️ 纵向节奏（12 / 8 / 8）：分隔线在这块下面（列表容器的 border-t），
           上下两行都要 pb-2 —— 少一个就贴线（#1807 换壳时丢过，#1814 回归）。 -->
      <div class="px-4 pt-3">
        {#if tab === "chat"}
          <InputGroup.Root>
            <InputGroup.Addon align="inline-start" class="gap-1">
              <SearchIcon />
              {@render dayFilter()}
            </InputGroup.Addon>
            <InputGroup.Input
              bind:value={chatQ}
              placeholder={t().records.searchChat}
              aria-label={t().records.searchChat}
            />
          </InputGroup.Root>
        {:else}
          <InputGroup.Root>
            <InputGroup.Addon align="inline-start" class="gap-1">
              <SearchIcon />
              {@render dayFilter()}
            </InputGroup.Addon>
            <InputGroup.Input
              bind:value={toolQ}
              placeholder={t().records.searchTool}
              aria-label={t().records.searchTool}
            />
          </InputGroup.Root>
        {/if}
      </div>

      {#if tab === "chat"}
        <div class="flex items-center gap-2 px-4 pt-2 pb-2">
          <span class="text-muted-foreground text-xs">{t().records.chatHint}</span>
        </div>
      {:else}
        <div class="flex flex-wrap items-center gap-2 px-4 pt-2 pb-2">
          <ToggleGroup.Root
            type="single"
            value={toolOk === "" ? "all" : toolOk}
            onValueChange={onToolOkChange}
            variant="outline"
            size="sm"
            spacing={2}
            class="rounded-none"
          >
            <ToggleGroup.Item value="all">
              {t().records.all}
              <span class="font-mono text-xs opacity-70">{okCounts.all}</span>
            </ToggleGroup.Item>
            <ToggleGroup.Item
              value="succeeded"
              class="data-[state=on]:border-[color:var(--ok-line)] data-[state=on]:bg-[var(--ok-bg)] data-[state=on]:text-[color:var(--ok)]"
            >
              {t().records.succeeded}
              <span class="font-mono text-xs opacity-70">{okCounts.succeeded}</span>
            </ToggleGroup.Item>
            <ToggleGroup.Item
              value="failed"
              class="data-[state=on]:border-[color:var(--danger-line)] data-[state=on]:bg-[var(--danger-bg)] data-[state=on]:text-[color:var(--danger)]"
            >
              {t().records.failed}
              <span class="font-mono text-xs opacity-70">{okCounts.failed}</span>
            </ToggleGroup.Item>
            <ToggleGroup.Item
              value="pending"
              class="data-[state=on]:border-[color:var(--info-line)] data-[state=on]:bg-[var(--info-bg)] data-[state=on]:text-[color:var(--info)]"
            >
              {t().records.pending}
              <span class="font-mono text-xs opacity-70">{okCounts.pending}</span>
            </ToggleGroup.Item>
          </ToggleGroup.Root>
          <span class="flex-1"></span>
          <Input
            class="h-7 w-[130px] text-xs"
            bind:value={toolName}
            placeholder={t().records.toolNameFilter}
            aria-label={t().records.toolNameFilter}
          />
        </div>
      {/if}

      <div class="border-border min-h-0 flex-1 overflow-y-auto border-t overscroll-contain">
        {#if tab === "chat"}
          {#if chatError}
            <!-- ⚠️ 失败要如实说，不能显示成「没有记录」 -->
            <div class="text-destructive px-4 py-5 text-center text-xs">
              {t().records.loadFailed}{chatError}
            </div>
          {:else if chatLoading && chatItems.length === 0}
            <div class="flex flex-col gap-2 p-3">
              {#each SKELETON_ROWS as i (i)}
                <Skeleton class="h-9 w-full" />
              {/each}
            </div>
          {:else if chatItems.length === 0}
            <Empty.Root class="py-10">
              <Empty.Header>
                <Empty.Title>{t().records.emptyChat}</Empty.Title>
                <Empty.Description>{t().records.emptyHint}</Empty.Description>
              </Empty.Header>
            </Empty.Root>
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
                        <TriangleAlertIcon class="rd-warn" />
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
                  <ChevronRightIcon class="rd-chev" />
                </button>
              {/each}
            {/each}
            {#if chatHasMore}
              <Button
                variant="ghost"
                onclick={loadMoreChat}
                class="text-muted-foreground w-full rounded-none font-normal"
              >
                {t().records.loadMore}
              </Button>
            {/if}
          {/if}
        {:else}
          {#if toolError}
            <div class="text-destructive px-4 py-5 text-center text-xs">
              {t().records.loadFailed}{toolError}
            </div>
          {:else if toolLoading && toolItems.length === 0}
            <div class="flex flex-col gap-2 p-3">
              {#each SKELETON_ROWS as i (i)}
                <Skeleton class="h-9 w-full" />
              {/each}
            </div>
          {:else if toolItems.length === 0}
            <Empty.Root class="py-10">
              <Empty.Header>
                <Empty.Title>{t().records.emptyTool}</Empty.Title>
                {#if toolStatus}
                  <!-- ⭐ 态势：让用户分得清「真的只有几条」和「筛条件太窄」 -->
                  <Empty.Description>
                    {t().records.scanned.replace("{n}", String(toolStatus.scanned))}
                  </Empty.Description>
                {/if}
              </Empty.Header>
            </Empty.Root>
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
                      <CircleCheckIcon />
                    {:else if r.ok === false}
                      <CircleXIcon />
                    {:else}
                      <CircleHelpIcon />
                    {/if}
                  </span>
                  <span class="rd-dur" class:slow={(r.elapsedMs ?? 0) >= SLOW_MS}>
                    {fmtDuration(r.elapsedMs)}
                  </span>
                  <span class="rd-args">
                    {r.argsPreview}{#if r.argsPreview.length < r.argsSize - 4}<span class="rd-ellip"
                        >…</span
                      >{/if}
                    {#if r.detail}<span class="rd-detail">{r.detail}</span>{/if}
                  </span>
                  <ChevronRightIcon class="rd-chev" />
                </button>
              {/each}
            {/each}
            {#if toolStatus?.hasMore}
              <Button
                variant="ghost"
                onclick={loadMoreTools}
                class="text-muted-foreground w-full rounded-none font-normal"
              >
                {t().records.loadMore}
              </Button>
            {/if}
          {/if}
        {/if}
      </div>

      <div class="border-border text-muted-foreground flex-none border-t px-4 py-2 text-xs">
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
    </Tabs.Root>

    {#if openedTurnId}
      <TurnDrawer agentId={agentId} turnId={openedTurnId} onClose={() => (openedTurnId = null)} />
    {/if}
    {#if openedToolSeq !== null}
      <ToolCallDrawer agentId={agentId} seq={openedToolSeq} onClose={() => (openedToolSeq = null)} />
    {/if}
  </Dialog.Content>
</Dialog.Root>

<style>
  /* ── 行版式（没换，只走 token）── */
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
  /* ⚠️ lucide 图标的根元素是子组件的 svg，Svelte 的 scoped class 作用不到它 ——
     选择器必须挂在 scoped 父元素上、用 :global() 接住 svg（同 DesktopActivityIsland.svelte）。 */
  .rd-ask :global(.rd-warn) {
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
  .rd-ok :global(svg) {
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

  .rd-mrow :global(.rd-chev),
  .rd-trow :global(.rd-chev) {
    width: 11px;
    height: 11px;
    color: var(--text-5);
  }
  .rd-mrow:hover :global(.rd-chev),
  .rd-trow:hover :global(.rd-chev) {
    color: var(--text-3);
  }
</style>
