<script lang="ts">
  /**
   * ⭐ 部门白板面板（P5：UX 打磨版）。
   *
   * 版式（煊定的顺序）：**顶部成员头像条 → 章程置顶块 → 公告（置顶）→ 帖流（最新在上）**。
   *
   * ## P10 改动（2026-12-27 贴吧化，F3）
   *
   * - 「提议」区 → **帖流**（`proposesHeading` 文案跟着改成「帖子」）；「发帖」开 PostDialog
   * - 公告 / 章程只按 `kind` 置顶（纯显示）；公告上的 `urgent` 徽标没了（叫醒全员改正文 `@all`）
   * - 发帖 / 发公告 / 改公告共用同一个 `PostDialog`（原 ProposeCreateDialog + NoticeDialog 合并）
   * - 详情 dialog 改叫 `PostDetailDialog`
   *
   * ## P5 改动（煊 2026-12-24）
   *
   * - 顶栏：只留刷新；**编辑**（名称+成员+领队一个 dialog）与**解散部门**（硬删，二次确认）搬到这里
   * - 「发公告」→ 公告区标题行右侧；「提提议」→ 提议区标题行右侧（人类也能提）
   * - 成员区：`MemberStrip`（头像 + 名牌 + 皇冠角标）
   * - 公告行：画笔 + 垃圾桶图标 hover 才显（Tooltip + aria-label）；删除二次确认
   * - 提议行：`ui/item`；状态 Badge 照待办抽屉（已采纳=ok 绿）；accepted 淡+划线、rejected/withdrawn 更淡+划线；
   *   hover 出删除图标（二次确认）
   *
   * ## P8 改动（煊 2026-12-24）
   *
   * - 顶栏右侧：刷新 / 编辑 / 解散收进 `…` 菜单（低频动作，避免误触）；右栏开合贴最右，
   *   图标用与聊天头同款 `PanelRight`（两个状态不换形）
   *
   * ## P9 改动（煊 2026-12-25）
   *
   * - 右栏**不再拿 `window.innerWidth` 判响应式**（白板不住在窗口里，住在 `Sidebar.Inset` 里，
   *   左栏展开就吃掉 256px ⇒ 同一扇窗下白板比窗口窄一截）。改量**白板自己的容器宽**
   *   （`ResizeObserver` 盯 `.relative` 那一行），判据在 `./pane-layout`。
   * - 右栏画法照聊天右栏（`DockPane`）那套：内联一栏 + 拖拽条（`role=separator`）可调宽、
   *   记忆宽度（`legion.board.todoPaneWidth`）；窄了转**浮层**（`position:absolute` + 遮罩 + shadow-side）。
   * - 默认宽度 320 → **640**（煊：「默认宽度加宽一倍」）。
   */
  import { onMount, untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import PlatformPanel from "$lib/components/PlatformPanel.svelte";
  import {
    BOARD_PANE_WIDTH_KEY,
    DEFAULT_BOARD_PANE_WIDTH,
    boardPaneDrawerWidth,
    boardPaneMode,
    boardPaneWidth,
    parseBoardPaneWidth,
    persistBoardPaneWidth,
  } from "./pane-layout";
  import TodoDrawer from "$lib/todo/TodoDrawer.svelte";
  import BoardTodoPane from "./BoardTodoPane.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import * as DropdownMenu from "$lib/components/ui/dropdown-menu/index.js";
  import * as Item from "$lib/components/ui/item/index.js";
  import * as Tooltip from "$lib/components/ui/tooltip/index.js";
  import * as Alert from "$lib/components/ui/alert/index.js";
  import * as Empty from "$lib/components/ui/empty/index.js";
  import { Skeleton } from "$lib/components/ui/skeleton/index.js";
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import { getManagers } from "$lib/managers/managers.svelte";
  import { MoreHorizontal, PanelRight, Pencil, Trash2, CircleAlert, Megaphone, MessageSquare, ScrollText } from "@lucide/svelte";
  import {
    fmtShortTime,
    proposeTone,
    stripCharterMarker,
    validUntilState,
    versionLabel,
    type BoardPost,
    type RosterEntry,
  } from "./model";
  import { boardStore } from "./store.svelte";
  import { sectionMentionRoster } from "./mention";
  import MemberStrip from "./MemberStrip.svelte";
  import CharterDialog from "./CharterDialog.svelte";
  import PostDetailDialog from "./PostDetailDialog.svelte";
  import PostDialog from "./PostDialog.svelte";
  import SectionEditDialog from "./SectionEditDialog.svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";

  let {
    sectionId,
    roster,
    onDeleted,
  }: {
    sectionId: string;
    roster: RosterEntry[];
    /** 解散成功后回调（App：清 currentSectionId + selectNav("todo")） */
    onDeleted?: () => void;
  } = $props();

  const f = $derived(t().board);
  /** 只信任「正是这个部门的板」（换部门时旧板还在 store 里，不能拿错） */
  const board = $derived(boardStore.board?.section.id === sectionId ? boardStore.board : null);

  /** 本部门成员的名册行（按 `section.members` 顺序）—— 发帖对话框的 `@` 候选用 */
  const mentionMembers = $derived(board ? sectionMentionRoster(board.section.members, roster) : []);

  let sectionEditOpen = $state(false);
  /** 发帖 / 发公告 / 改公告 共用同一个 PostDialog（贴吧化 F1） */
  let postDialog = $state<{ kind: "propose" | "notice"; editing: BoardPost | null } | null>(null);
  let charterDialog = $state<{ editing: BoardPost | null } | null>(null);
  let detail = $state<BoardPost | null>(null);
  let actionError = $state("");

  // ── 右栏「部门待办」投射（P7 / P9）──────────────────────────────────────
  //
  // 版式：左（章程 / 公告 / 提议）| 右（该部门 todo 列表）—— 照**聊天右栏**（`DockPane`）那一套：
  // - 容器够宽（`boardPaneMode(areaW) === "column"`）：内联一栏，带拖拽条（可调宽、记忆宽度）
  // - 容器窄了（`"drawer"`）：不占位，点开是覆盖在板面上的浮层（同聊天右栏的抽屉）
  //
  // ⚠️ 判据的尺子是**这块白板自己的容器宽**（`areaW`，`ResizeObserver` 量这一行），
  //    不是 `window.innerWidth` —— 白板住在 `Sidebar.Inset` 里，左栏展开吃掉 256px。
  //
  // ⚠️ 开合状态记 localStorage（`legion.board.todoPane`）：键不存在 = 默认**展开**。
  //    存储挂了（隐私模式）只该「记不住」，不该让右栏跟着挂 —— 所以 try/catch。
  const PANE_STORAGE_KEY = "legion.board.todoPane";

  function readPaneOpen(): boolean {
    try {
      const raw = localStorage.getItem(PANE_STORAGE_KEY);
      return raw === null ? true : raw === "1";
    } catch {
      return true;
    }
  }

  function writePaneOpen(v: boolean): void {
    try {
      localStorage.setItem(PANE_STORAGE_KEY, v ? "1" : "0");
    } catch {
      // 存储写失败 = 只是记不住，不影响这次开合
    }
  }

  function readPaneWidth(): number {
    try {
      return parseBoardPaneWidth(localStorage.getItem(BOARD_PANE_WIDTH_KEY));
    } catch {
      return DEFAULT_BOARD_PANE_WIDTH;
    }
  }

  /** 内联一栏时的常驻开合 */
  let paneOpen = $state(readPaneOpen());
  /** 浮层（窄了）时的开合（默认关；不落存储 —— 它只描述这一次「临时看一眼」） */
  let paneOverlayOpen = $state(false);

  /** 「现在」—— 只在挂载时取一次（同 TodoPanel：渲染里反复取系统时间会让 dueLabel 抖动） */
  let nowMs = $state(Date.now());

  /** 左右分栏那一行（量容器宽 + 给浮层/抽屉当 `relative` 锚点） */
  let rowEl = $state<HTMLDivElement | null>(null);
  /** 这一行的实际宽（**不是** `window.innerWidth`）。0 = 还没量到 */
  let areaW = $state(0);
  /** 用户想要的右栏宽（内存里的意图；松手才落盘） */
  let desired = $state(DEFAULT_BOARD_PANE_WIDTH);

  $effect(() => {
    const el = rowEl;
    if (!el) return;
    // ⚠️ 先读持久化值再挂 observer —— 顺序反了会先按默认值画一帧再跳变（同 DockPane）
    desired = untrack(readPaneWidth);
    const ro = new ResizeObserver(() => {
      areaW = el.clientWidth;
    });
    ro.observe(el);
    areaW = el.clientWidth;
    return () => ro.disconnect();
  });

  /** 画法：内联一栏 / 浮层（判据在 `./pane-layout`，量不到宽默认按内联画） */
  const paneAsOverlay = $derived(boardPaneMode(areaW) === "drawer");
  /** 内联时的实际渲染宽（动态夹上下限；没量到 → desired） */
  const paneWidth = $derived(boardPaneWidth(areaW, desired));
  /** 浮层宽（容器百分比：中档 90%、小档 100%） */
  const paneOverlayW = $derived(boardPaneDrawerWidth(areaW));
  /** 右栏这会儿渲染不渲染 */
  const showPane = $derived(paneAsOverlay ? paneOverlayOpen : paneOpen);

  /** 回到内联就把浮层开关复位（同 TodoPanel 的树抽屉：不然下次缩窄它会自己弹出来） */
  $effect(() => {
    if (!paneAsOverlay) paneOverlayOpen = false;
  });

  /** 顶栏那颗开合按钮 / 浮层遮罩 —— 都走这里（⑥ #1784：右栏头的 ✕ 拆了，就剩顶栏 toggle 这一个入口） */
  function togglePane(): void {
    if (paneAsOverlay) {
      paneOverlayOpen = !paneOverlayOpen;
      return;
    }
    paneOpen = !paneOpen;
    writePaneOpen(paneOpen);
  }

  /**
   * 拖拽调宽。
   *
   * ⚠️ 用 `pointermove` 挂在 `window` 上，不挂在拖拽条自己身上 ——
   *    鼠标移动比拖拽条快得多，挂在自己身上时指针一出边界就丢事件。
   * ⚠️ 每次 move 都过一遍 `boardPaneWidth()`：`desired` 不存越界值，
   *    否则松手后再拉回来会有一段「死行程」。
   */
  function startDrag(e: PointerEvent) {
    e.preventDefault();
    const startX = e.clientX;
    const startW = paneWidth;

    // i18n-exempt: 拖拽过程不产生任何用户可见文案
    const onMove = (ev: PointerEvent) => {
      // 往左拖 = 更宽
      desired = boardPaneWidth(areaW, startW + (startX - ev.clientX));
    };

    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      /*
       * ⚠️ 走 `persistBoardPaneWidth()`，不裸写 `String(Math.round(desired))`：
       *    否则「放不下时存个 0 进去」会盖掉用户上次的真实意图（判据在 columns.ts 那一份）。
       */
      const next = persistBoardPaneWidth(areaW, desired);
      if (next !== null) {
        try {
          localStorage.setItem(BOARD_PANE_WIDTH_KEY, next);
        } catch {
          // 存储写失败 = 只是记不住，不影响这次拖动
        }
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  }

  onMount(() => {
    nowMs = Date.now();
    void boardStore.loadBoard(sectionId);
  });

  function labelOf(id: string): string {
    return getManagers().agents.labelOf(id);
  }

  function authorText(p: BoardPost): string {
    return p.authorKind === "agent" ? `agent:${labelOf(p.authorId)}` : "user";
  }

  /** 危险操作的确认框（#1787）—— 删公告 / 删帖 / 解散部门 3 个入口共用；`null` = 没在确认 */
  let pendingDelete = $state<
    | { kind: "notice"; post: BoardPost }
    | { kind: "post"; post: BoardPost }
    | { kind: "section" }
    | null
  >(null);

  function askRemoveNotice(n: BoardPost): void {
    pendingDelete = { kind: "notice", post: n };
  }

  function askRemovePropose(p: BoardPost): void {
    pendingDelete = { kind: "post", post: p };
  }

  function askDissolve(): void {
    if (board) pendingDelete = { kind: "section" };
  }

  /** 确认框里点了危险按钮（Esc / 遮罩 → 取消，什么都不做） */
  async function runDelete(): Promise<void> {
    const target = pendingDelete;
    if (!target) return;
    pendingDelete = null;
    actionError = "";
    try {
      if (target.kind === "notice") await boardStore.deleteNotice(sectionId, target.post.id);
      else if (target.kind === "post") await boardStore.deletePropose(sectionId, target.post.id);
      else {
        const ok = await boardStore.deleteSection(sectionId);
        if (ok) onDeleted?.();
      }
    } catch (e) {
      actionError = f.saveFailed(e instanceof Error ? e.message : String(e));
    }
  }
</script>

{#snippet actionIcon(label: string, testid: string, onclick: (e: MouseEvent) => void, danger = false)}
  <Tooltip.Provider>
    <Tooltip.Root>
      <Tooltip.Trigger>
        {#snippet child({ props })}
          <Button
            {...props}
            variant="ghost"
            size="icon-sm"
            class={danger ? "hover:text-destructive text-muted-foreground" : "text-muted-foreground"}
            aria-label={label}
            title={label}
            {onclick}
            data-testid={testid}
          >
            {#if danger}<Trash2 class="size-4" />{:else}<Pencil class="size-4" />{/if}
          </Button>
        {/snippet}
      </Tooltip.Trigger>
      <Tooltip.Content>{label}</Tooltip.Content>
    </Tooltip.Root>
  </Tooltip.Provider>
{/snippet}

<PlatformPanel title={board?.section.name ?? f.group}>
  {#snippet actions()}
    <!-- 顶栏右侧（P8）：低频动作收进 `…` 菜单，右栏开合贴最右（跟聊天头同一版式：`…` → `PanelRight`） -->
    <DropdownMenu.Root>
      <DropdownMenu.Trigger>
        {#snippet child({ props })}
          <Button
            {...props}
            variant="ghost"
            size="icon-sm"
            title={f.more}
            aria-label={f.more}
            data-testid="board-more"
          >
            <MoreHorizontal class="size-4" />
          </Button>
        {/snippet}
      </DropdownMenu.Trigger>
      <DropdownMenu.Content align="end" sideOffset={4}>
        <!-- ⚠️ 用 `onSelect` 不用 `onclick`：bits-ui 的 item 在 onclick 里先查 disabled，
             而刷新一点下去 `boardLoading` 就变 true ⇒ 那份 disabled 把关闭菜单的路径也一起挡了，
             菜单会赖着不收。`onSelect` 是官方回调（关菜单在它之后，不再回头查 disabled）。 -->
        <DropdownMenu.Item
          data-testid="board-refresh"
          disabled={boardStore.boardLoading}
          onSelect={() => boardStore.loadBoard(sectionId)}>{f.refresh}</DropdownMenu.Item
        >
        {#if board}
          <DropdownMenu.Item
            data-testid="board-section-edit"
            onSelect={() => (sectionEditOpen = true)}>{f.sectionEdit}</DropdownMenu.Item
          >
          <DropdownMenu.Separator />
          <DropdownMenu.Item
            variant="destructive"
            data-testid="board-section-delete"
            onSelect={askDissolve}>{f.sectionDelete}</DropdownMenu.Item
          >
        {/if}
      </DropdownMenu.Content>
    </DropdownMenu.Root>
    {#if board}
      <Button
        variant="ghost"
        size="icon-sm"
        class={showPane
          ? "aria-expanded:bg-[var(--accent)] aria-expanded:text-[color:var(--text-1)] hover:bg-[var(--accent)]"
          : undefined}
        title={showPane ? f.todoPaneHide : f.todoPaneShow}
        aria-label={showPane ? f.todoPaneHide : f.todoPaneShow}
        aria-expanded={showPane}
        onclick={togglePane}
        data-testid="board-todo-pane-toggle"
      >
        <PanelRight class="size-4" />
      </Button>
    {/if}
  {/snippet}

  {#if boardStore.boardLoading && !board}
    <!-- 加载态：Skeleton（1789）；⚠️ 读屏对 Skeleton 是空的，得配一句 sr-only（1803 复核 nit） -->
    <div class="flex flex-col gap-2 p-4" data-testid="board-loading" aria-busy="true">
      <span class="sr-only">{f.loading}</span>
      <Skeleton class="h-4 w-32" />
      <Skeleton class="h-4 w-56" />
      <Skeleton class="h-4 w-40" />
    </div>
  {:else if boardStore.boardError && !board}
    <div class="p-4">
      <Alert.Root variant="destructive" data-testid="board-load-error">
        <CircleAlert />
        <Alert.Description>{f.loadFailed(boardStore.boardError)}</Alert.Description>
      </Alert.Root>
    </div>
  {:else if board}
    {@const b = board}
    <!-- 左右分栏（P7）：左 = 板面内容（自己滚），右 = 该部门 todo 投射（可开合）
         ⚠️ `relative` 是给两件绝对定位的东西锚的：小档下的右栏浮层 + 详情抽屉（TodoDrawer） -->
    <div
      class="relative flex min-h-0 min-w-0 flex-1"
      bind:this={rowEl}
      style="--board-overlay-w: {paneOverlayW}"
      data-testid="board-row"
    >
      <div class="flex min-h-0 min-w-0 flex-1 flex-col gap-4 overflow-y-auto p-4">
      <!-- 顶部成员头像条：头像 + 名牌 + 领队皇冠角标；＋ 钉在条外 -->
      <MemberStrip
        members={b.section.members}
        leadId={b.section.leadId}
        {roster}
        onEdit={() => (sectionEditOpen = true)}
      />

      {#if actionError}
        <p class="text-destructive text-sm" role="alert">{actionError}</p>
      {/if}

      <!-- 章程置顶块（② 三区同一种容器：圆角 10 + 1px --border-soft + --pane 底 + p-3） -->
      <section
        class="rounded-lg border border-[color:var(--border-soft)] bg-[var(--pane)] p-3"
        data-testid="board-charter"
      >
        <div class="mb-2 flex items-center gap-2">
          <span class="text-[length:13px] font-semibold tracking-[0.01em]">{f.charterHeading}</span>
          {#if b.charters[0]}
            {@const c = b.charters[0]}
            <span class="text-muted-foreground text-xs">
              {versionLabel(c)} · {authorText(c)}
            </span>
            <span class="flex-1"></span>
            <Button
              variant="outline"
              size="sm"
              onclick={() => (charterDialog = { editing: c })}
              data-testid="board-charter-edit">{f.charterEdit}</Button
            >
          {:else}
            <span class="flex-1"></span>
            <Button
              variant="outline"
              size="sm"
              onclick={() => (charterDialog = { editing: null })}
              data-testid="board-charter-write">{f.charterWrite}</Button
            >
          {/if}
        </div>
        {#if b.charters[0]}
          <!-- 阅读态把 `<! 表单生成>` 分割标记剔掉（#1789）；存储里的原文不动 -->
          <MarkdownBody source={stripCharterMarker(b.charters[0].body)} class="max-w-[65ch]" />
        {:else}
          <Empty.Root class="p-4" data-testid="board-charter-empty">
            <Empty.Header>
              <Empty.Media variant="icon"><ScrollText /></Empty.Media>
              <Empty.Title>{f.charterEmpty}</Empty.Title>
            </Empty.Header>
          </Empty.Root>
        {/if}
      </section>

      <!-- 公告（置顶）—— 「发公告」在标题行右侧 -->
      <section
        class="rounded-lg border border-[color:var(--border-soft)] bg-[var(--pane)] p-3"
        data-testid="board-notices"
      >
        <div class="mb-2 flex items-center gap-2">
          <h3 class="text-[length:13px] font-semibold tracking-[0.01em]">{f.noticesHeading}</h3>
          <span class="text-muted-foreground text-[length:var(--fs-label)] tabular-nums"
            >{b.notices.length}</span
          >
          <span class="flex-1"></span>
          <Button size="sm" onclick={() => (postDialog = { kind: "notice", editing: null })} data-testid="board-new-notice">
            {f.noticeNew}
          </Button>
        </div>
        {#if b.notices.length === 0}
          <Empty.Root class="p-4" data-testid="board-notices-empty">
            <Empty.Header>
              <Empty.Media variant="icon"><Megaphone /></Empty.Media>
              <Empty.Title>{f.noticesEmpty}</Empty.Title>
            </Empty.Header>
          </Empty.Root>
        {:else}
          <div class="flex flex-col">
            {#each b.notices as n (n.id)}
              <article
                class="group relative border-t border-[color:var(--border-soft)] pt-2 first:border-t-0 first:pt-0"
                data-testid="board-notice"
              >
                <!--
                  整行可点 = 一颗盖满整行的真 <button>（跟帖行 / 待办行同一套配方，#1793）：
                  点公告 → 开同一个 PostDetailDialog（看回复 + 回帖）。
                  ⚠️ 不再给外层 article 挂 role="button" + tabindex —— 里面的「编辑 / 删除」是 Button，
                    套进 role=button 就是 nested-interactive（axe 会报）。
                  ⚠️ 内容层 pointer-events-none 透过去；「编辑 / 删除」自己 pointer-events-auto 收回
                    （pointer-events 是继承属性）。
                -->
                <Button
                  variant="ghost"
                  class="absolute inset-0 h-auto w-auto rounded-lg p-0 hover:bg-transparent"
                  aria-label={n.title}
                  data-testid="board-notice-open"
                  onclick={() => (detail = n)}
                ></Button>
                <div class="pointer-events-none relative">
                  <div class="text-muted-foreground mb-1 flex flex-wrap items-center gap-2 text-xs">
                    <span class="text-foreground text-sm font-medium">{n.title}</span>
                    <!-- ④ #1784：列表 meta 不再露 `vN`（版本号只在详情 / 编辑处看） -->
                    <span>{authorText(n)} · {fmtShortTime(n.createdAt)}</span>
                    {#if n.validUntil}
                      {@const vu = validUntilState(n.validUntil, nowMs)}
                      {#if vu.kind === "expired"}
                        <span class="text-destructive">{f.validUntilExpired(vu.mmdd)}</span>
                      {:else if vu.kind === "today"}
                        <span>{f.validUntilToday}</span>
                      {:else if vu.kind === "left"}
                        <span>{f.validUntilLeft(vu.days)}</span>
                      {/if}
                    {/if}
                    <span class="flex-1"></span>
                    <span class="pointer-events-auto relative z-10 flex items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
                      {@render actionIcon(f.noticeEdit, "board-notice-edit", () =>
                        (postDialog = { kind: "notice", editing: n }),
                      )}
                      {@render actionIcon(
                        f.noticeDelete,
                        "board-notice-delete",
                        () => askRemoveNotice(n),
                        true,
                      )}
                    </span>
                  </div>
                  <!-- #1818：公告正文不设 max-w-[65ch]（#1784 ③ 加的）—— 实测 1600×900、右栏收起：块宽 1312 / 正文区 1286，
                       65ch 只用到 506px，右边空出一大半还提前换行（煊 2026-12-27 报）。章程块仍留着 65ch。 -->
                  <div class="notice-body">
                    <MarkdownBody source={n.body} />
                  </div>
                </div>
              </article>
            {/each}
          </div>
        {/if}
      </section>

      <!-- 帖流（最新在上）—— 「发帖」在标题行右侧 -->
      <section
        class="rounded-lg border border-[color:var(--border-soft)] bg-[var(--pane)] p-3"
        data-testid="board-posts"
      >
        <div class="mb-2 flex items-center gap-2">
          <h3 class="text-[length:13px] font-semibold tracking-[0.01em]">{f.proposesHeading}</h3>
          <span class="text-muted-foreground text-[length:var(--fs-label)] tabular-nums"
            >{b.proposes.length}</span
          >
          <span class="flex-1"></span>
          <Button
            size="sm"
            onclick={() => (postDialog = { kind: "propose", editing: null })}
            data-testid="board-new-post">
            {f.proposeNew}
          </Button>
        </div>
        {#if b.proposes.length === 0}
          <Empty.Root class="p-4" data-testid="board-posts-empty">
            <Empty.Header>
              <Empty.Media variant="icon"><MessageSquare /></Empty.Media>
              <Empty.Title>{f.proposesEmpty}</Empty.Title>
            </Empty.Header>
          </Empty.Root>
        {:else}
          <div class="flex flex-col">
            {#each b.proposes as p (p.id)}
              {@const tone = proposeTone(p.state)}
              <div class="border-t border-[color:var(--border-soft)] first:border-t-0">
              <Item.Root
                variant="outline"
                class="group relative items-center rounded-none border-0"
                data-testid="board-post-row"
              >
                <!--
                  整行可点 = 一颗盖满整行的真 <button>（在内容下面，内容 pointer-events-none 透过去）。
                  ⚠️ 不再给 Item.Root 挂 role="button" + tabindex —— 那会把里面的「删除」按钮
                  套进一个 role=button 里（#1793 的 nested-interactive；axe 会报）。
                  ⚠️ 也别改回「标题 Button + after:inset-0 铺满整行」：Button 基线的
                  active:translate-y-px 会给它建新的包含块 ⇒ ::after 缩回按钮自身 ⇒
                  mouseup 落到 item-content ⇒ 点条目没反应（煊 2026-12-24 报）。
                -->
                <Button
                  variant="ghost"
                  class="absolute inset-0 h-auto w-auto rounded-lg p-0 hover:bg-transparent"
                  aria-label={p.title}
                  data-testid="board-post-open"
                  onclick={() => (detail = p)}
                ></Button>
                <Item.Content class="pointer-events-none relative">
                  <Item.Title class="line-clamp-2">
                    <span
                      class="inline {tone === 'open' ? '' : 'text-[color:var(--text-3)] line-through'}"
                      data-testid="board-post">{p.title}</span
                    >
                    <!-- 已结案都给文字 Badge（不只已采纳）；文字色抬 --text-3（#1793 —— --text-4/5 对不上 4.5:1） -->
                    {#if p.state === "accepted"}
                      <Badge
                        variant="secondary"
                        class="h-auto shrink-0 rounded-sm border-[color:var(--ok-line)] bg-[var(--ok-bg)] px-[7px] py-px font-normal text-[length:var(--fs-label)] text-[color:var(--ok)]"
                        >{f.stateAccepted}</Badge
                      >
                    {:else if p.state === "rejected"}
                      <Badge
                        variant="outline"
                        class="text-muted-foreground h-auto shrink-0 rounded-sm px-[7px] py-px font-normal text-[length:var(--fs-label)]"
                        >{f.stateRejected}</Badge
                      >
                    {:else if p.state === "withdrawn"}
                      <Badge
                        variant="outline"
                        class="text-muted-foreground h-auto shrink-0 rounded-sm px-[7px] py-px font-normal text-[length:var(--fs-label)]"
                        >{f.stateWithdrawn}</Badge
                      >
                    {/if}
                  </Item.Title>
                  <Item.Description
                    class="text-xs {tone === 'open'
                      ? ''
                      : 'text-[color:var(--text-3)] line-through'}"
                  >
                    {authorText(p)} · {fmtShortTime(p.createdAt)}
                  </Item.Description>
                </Item.Content>
                <Item.Actions class="relative z-10 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
                  {@render actionIcon(
                    f.proposeDelete,
                    "board-post-delete",
                    () => askRemovePropose(p),
                    true,
                  )}
                </Item.Actions>
              </Item.Root>
              </div>
            {/each}
          </div>
        {/if}
      </section>
      </div>

      {#if showPane}
        {#if paneAsOverlay}
          <!-- 窄容器：右栏变浮层盖在板面上（点遮罩关）—— 同聊天右栏抽屉 -->
          <div
            class="absolute inset-0 z-10 bg-[var(--scrim-soft)]"
            role="presentation"
            data-testid="board-todo-pane-scrim"
            onclick={(e) => e.target === e.currentTarget && (paneOverlayOpen = false)}
          ></div>
        {/if}
        <!--
          右栏容器 —— 版式照聊天右栏 `DockPane`：
          - 内联：`dock-w` + 拖拽条（`role=separator`，可调宽）/ 浮层：`absolute` 贴右、带 shadow-side
          - 面板本身是「下沉的一块」：`--sunken` 底 + 弱描边 + 圆角（跟聊天右栏同一套）
          ⚠️ 拖拽条在浮层形态**不渲染**：浮层宽是容器百分比，拖了也不变（同 DockPane）。
        -->
        <div
          class="board-dock"
          class:drawer={paneAsOverlay}
          style="--dock-w: {paneWidth}px"
          data-testid="board-todo-pane-wrap"
          data-presentation={paneAsOverlay ? "drawer" : "column"}
        >
          {#if !paneAsOverlay}
            <div
              class="gutter"
              role="separator"
              aria-orientation="vertical"
              aria-label={f.todoPaneResize}
              data-gutter
              onpointerdown={startDrag}
            >
              <span class="grip"></span>
            </div>
          {/if}
          <section class="panel">
            <BoardTodoPane todoListId={b.section.todoListId} {nowMs} />
          </section>
        </div>
      {/if}

      <!-- 条目详情抽屉（复用待办那一个；position:absolute 盖整个板面联动区） -->
      <TodoDrawer {nowMs} />
    </div>
  {/if}
</PlatformPanel>

{#if sectionEditOpen && board}
  <SectionEditDialog section={board.section} {roster} onClose={() => (sectionEditOpen = false)} />
{/if}
{#if postDialog}
  <PostDialog
    sectionId={sectionId}
    initialKind={postDialog.kind}
    editing={postDialog.editing}
    members={mentionMembers}
    onClose={() => (postDialog = null)}
  />
{/if}
{#if charterDialog}
  <CharterDialog sectionId={sectionId} editing={charterDialog.editing} {roster} onClose={() => (charterDialog = null)} />
{/if}
{#if detail}
  <PostDetailDialog {sectionId} post={detail} onClose={() => (detail = null)} />
{/if}

{#if pendingDelete && board}
  <ConfirmDialog
    testid="board-confirm-{pendingDelete.kind}"
    title={pendingDelete.kind === "notice"
      ? f.noticeDeleteTitle
      : pendingDelete.kind === "post"
        ? f.proposeDeleteTitle
        : f.sectionDeleteTitle(board.section.name)}
    body={pendingDelete.kind === "notice"
      ? f.noticeDeleteConfirm
      : pendingDelete.kind === "post"
        ? f.proposeDeleteConfirm
        : f.sectionDeleteConfirm()}
    confirmLabel={pendingDelete.kind === "notice"
      ? f.noticeDeleteAction
      : pendingDelete.kind === "post"
        ? f.proposeDeleteAction
        : f.sectionDeleteAction}
    onCancel={() => (pendingDelete = null)}
    onConfirm={() => void runDelete()}
  />
{/if}

<style>
  /*
   * 右栏容器 —— 抄聊天右栏 `DockPane` 的配方（同一套尺寸、同一套 token），不另造一套形状。
   * ⚠️ 这里的数字跟 `DockPane.svelte` 是孪生：改那边先看这边要不要跟。
   */
  .board-dock {
    flex: 0 0 auto;
    /* 面板 + 两侧 gutter 的视觉留白（`rightLimits` 口径里的 `GUTTER`） */
    width: calc(var(--dock-w) + var(--sp-2));
    display: flex;
    align-items: stretch;
    min-height: 0;
    margin-left: var(--sp-1);
  }

  /* 浮层形态：不占布局，贴右、上下撑满（`inset: 0 0 0 auto`） */
  .board-dock.drawer {
    position: absolute;
    inset: 0 0 0 auto;
    z-index: 20;
    width: var(--board-overlay-w, 90%);
    margin-left: 0;
    padding: var(--sp-1);
  }

  .board-dock.drawer .panel {
    /* `--shadow-side` 就是「从侧面滑入」那个阴影（同 DockPane） */
    box-shadow: var(--shadow-side);
  }

  .gutter {
    flex: 0 0 var(--sp-1);
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: col-resize;
    /* 触摸设备上别把拖拽变成滚动 */
    touch-action: none;
  }

  /* 只有悬停时露出来的抓手 —— 平时保持安静（同 DockPane） */
  .grip {
    width: 2px;
    height: var(--sp-6);
    border-radius: 999px;
    background: transparent;
  }

  .gutter:hover .grip {
    background: var(--border-soft);
  }

  .panel {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    /* 右栏比板面低一层底色 —— 它是「另一个东西」，不是板面的延长线（同 DockPane） */
    background: var(--sunken);
    border: 1px solid var(--border-soft);
    border-radius: var(--radius-md);
  }

  /*
   * 公告正文里的可点东西（链接 / 代码块复制按钮 / 图片灯箱 / 视频卡…）要把 pointer-events 要回去 ——
   * 外面那层 `pointer-events-none` 是把点击透给盖满整行的「打开」按钮的（见公告行注释）；
   * 不还的话公告里的链接就点不动了（#1818 之后公告正文是吃满宽的大段 markdown，链接不罕见）。
   */
  .notice-body :global(a),
  .notice-body :global(button),
  .notice-body :global(img) {
    pointer-events: auto;
  }
</style>
