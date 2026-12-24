<script lang="ts">
  /**
   * ⭐ 部门白板面板（P5：UX 打磨版）。
   *
   * 版式（煊定的顺序）：**顶部成员头像条 → 章程置顶块 → 公告（置顶）→ propose 流（最新在上）**。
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
   */
  import { onMount, untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import PlatformPanel from "$lib/components/PlatformPanel.svelte";
  import { cn } from "$lib/utils.js";
  import {
    nextTierOfWindow,
    tierOfWindow,
    type Tier,
  } from "$lib/layout/columns";
  import TodoDrawer from "$lib/todo/TodoDrawer.svelte";
  import BoardTodoPane from "./BoardTodoPane.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import * as DropdownMenu from "$lib/components/ui/dropdown-menu/index.js";
  import * as Item from "$lib/components/ui/item/index.js";
  import * as Tooltip from "$lib/components/ui/tooltip/index.js";
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import { getManagers } from "$lib/managers/managers.svelte";
  import { MoreHorizontal, PanelRight, Pencil, Trash2 } from "@lucide/svelte";
  import {
    fmtShortTime,
    proposeTone,
    versionLabel,
    type BoardPost,
    type RosterEntry,
  } from "./model";
  import { boardStore } from "./store.svelte";
  import MemberStrip from "./MemberStrip.svelte";
  import CharterDialog from "./CharterDialog.svelte";
  import MembersDialog from "./MembersDialog.svelte";
  import NoticeDialog from "./NoticeDialog.svelte";
  import ProposeDetailDialog from "./ProposeDetailDialog.svelte";
  import ProposeCreateDialog from "./ProposeCreateDialog.svelte";
  import SectionEditDialog from "./SectionEditDialog.svelte";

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

  let membersOpen = $state(false);
  let sectionEditOpen = $state(false);
  let noticeDialog = $state<{ editing: BoardPost | null } | null>(null);
  let charterDialog = $state<{ editing: BoardPost | null } | null>(null);
  let proposeNewOpen = $state(false);
  let detail = $state<BoardPost | null>(null);
  let actionError = $state("");

  // ── 右栏「部门待办」投射（P7）──────────────────────────────────────────
  //
  // 版式：左（章程 / 公告 / 提议）| 右（该部门 todo 列表）。大档下常驻、可收起；
  // 小档（`activeTier !== "large"`）下不占位，点开是覆盖在板面上的浮层。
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

  /** 大档下的常驻开合 */
  let paneOpen = $state(readPaneOpen());
  /** 小档下的浮层开合（默认关；不落存储 —— 它只描述这一次「临时看一眼」） */
  let paneOverlayOpen = $state(false);

  /** 「现在」—— 只在挂载时取一次（同 TodoPanel：渲染里反复取系统时间会让 dueLabel 抖动） */
  let nowMs = $state(Date.now());

  /** 窗口宽 → 档位（带死区；判据用 window.innerWidth，同 TodoPanel / App 外壳） */
  let winW = $state(0);
  let tier = $state<Tier | null>(null);

  $effect(() => {
    const update = () => (winW = window.innerWidth);
    update();
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  });

  $effect(() => {
    const w = winW;
    if (w <= 0) return;
    const prev = untrack(() => tier);
    const next = nextTierOfWindow(prev, w);
    if (next !== prev) tier = next;
  });

  const activeTier = $derived<Tier>(tier ?? (winW > 0 ? tierOfWindow(winW) : "large"));
  /** 小档：右栏不占位，点开是覆盖浮层 */
  const paneAsOverlay = $derived(activeTier !== "large");
  /** 右栏这会儿渲染不渲染 */
  const showPane = $derived(paneAsOverlay ? paneOverlayOpen : paneOpen);

  /** 回大档就把浮层开关复位（同 TodoPanel 的树抽屉：不然下次缩回小屏它会自己弹出来） */
  $effect(() => {
    if (!paneAsOverlay) paneOverlayOpen = false;
  });

  /** 顶栏那颗开合按钮 / 栏头 ✕ / 浮层遮罩 —— 都走这里 */
  function togglePane(): void {
    if (paneAsOverlay) {
      paneOverlayOpen = !paneOverlayOpen;
      return;
    }
    paneOpen = !paneOpen;
    writePaneOpen(paneOpen);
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

  async function removeNotice(n: BoardPost): Promise<void> {
    if (!confirm(f.noticeDeleteConfirm)) return;
    actionError = "";
    try {
      await boardStore.deleteNotice(sectionId, n.id);
    } catch (e) {
      actionError = f.saveFailed(e instanceof Error ? e.message : String(e));
    }
  }

  async function removePropose(p: BoardPost): Promise<void> {
    if (!confirm(f.proposeDeleteConfirm)) return;
    actionError = "";
    try {
      await boardStore.deletePropose(sectionId, p.id);
    } catch (e) {
      actionError = f.saveFailed(e instanceof Error ? e.message : String(e));
    }
  }

  async function dissolveSection(): Promise<void> {
    if (!board) return;
    if (!confirm(f.sectionDeleteConfirm(board.section.name))) return;
    actionError = "";
    try {
      const ok = await boardStore.deleteSection(sectionId);
      if (ok) onDeleted?.();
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
            onSelect={() => void dissolveSection()}>{f.sectionDelete}</DropdownMenu.Item
          >
        {/if}
      </DropdownMenu.Content>
    </DropdownMenu.Root>
    {#if board}
      <Button
        variant="ghost"
        size="icon-sm"
        class={showPane
          ? "aria-expanded:bg-[var(--brand-soft)] aria-expanded:text-[color:var(--primary)] hover:bg-[var(--brand-soft)]"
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
    <div class="text-muted-foreground p-4 text-sm">{f.loading}</div>
  {:else if boardStore.boardError && !board}
    <div class="text-destructive p-4 text-sm" role="alert">
      {f.loadFailed(boardStore.boardError)}
    </div>
  {:else if board}
    {@const b = board}
    <!-- 左右分栏（P7）：左 = 板面内容（自己滚），右 = 该部门 todo 投射（可开合）
         ⚠️ `relative` 是给两件绝对定位的东西锚的：小档下的右栏浮层 + 详情抽屉（TodoDrawer） -->
    <div class="relative flex min-h-0 flex-1">
      <div class="flex min-h-0 min-w-0 flex-1 flex-col gap-4 overflow-y-auto p-4">
      <!-- 顶部成员头像条：头像 + 名牌 + 领队皇冠角标；＋ 钉在条外 -->
      <MemberStrip
        members={b.section.members}
        leadId={b.section.leadId}
        {roster}
        onManage={() => (membersOpen = true)}
      />

      {#if actionError}
        <p class="text-destructive text-sm" role="alert">{actionError}</p>
      {/if}

      <!-- 章程置顶块 -->
      <section class="rounded-lg border p-3" data-testid="board-charter">
        <div class="mb-2 flex items-center gap-2">
          <span class="text-xs font-medium">{f.charterHeading}</span>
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
          <MarkdownBody source={b.charters[0].body} />
        {:else}
          <p class="text-muted-foreground text-sm">{f.charterEmpty}</p>
        {/if}
      </section>

      <!-- 公告（置顶）—— 「发公告」在标题行右侧 -->
      <section data-testid="board-notices">
        <div class="mb-2 flex items-center gap-2">
          <h3 class="text-sm font-medium">{f.noticesHeading}</h3>
          <span class="flex-1"></span>
          <Button size="sm" onclick={() => (noticeDialog = { editing: null })} data-testid="board-new-notice">
            {f.noticeNew}
          </Button>
        </div>
        {#if b.notices.length === 0}
          <p class="text-muted-foreground text-sm">{f.noticesEmpty}</p>
        {:else}
          <div class="flex flex-col gap-2">
            {#each b.notices as n (n.id)}
              <article class="group relative rounded-md border p-3" data-testid="board-notice">
                <div class="text-muted-foreground mb-1 flex flex-wrap items-center gap-2 text-xs">
                  <span class="text-foreground text-sm font-medium">{n.title}</span>
                  <span>v{n.version} · {authorText(n)} · {fmtShortTime(n.createdAt)}</span>
                  {#if n.urgent}
                    <Badge
                      variant="secondary"
                      class="h-auto rounded-full border-[color:var(--destructive)] bg-transparent px-1.5 py-0 text-[length:var(--fs-label)] font-normal text-[color:var(--destructive)]"
                      >{f.urgentTag}</Badge
                    >
                  {/if}
                  {#if n.validUntil}
                    <span>{f.validUntil(n.validUntil)}</span>
                  {/if}
                  <span class="flex-1"></span>
                  <span class="flex items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
                    {@render actionIcon(f.noticeEdit, "board-notice-edit", () =>
                      (noticeDialog = { editing: n }),
                    )}
                    {@render actionIcon(
                      f.noticeDelete,
                      "board-notice-delete",
                      () => void removeNotice(n),
                      true,
                    )}
                  </span>
                </div>
                <MarkdownBody source={n.body} />
              </article>
            {/each}
          </div>
        {/if}
      </section>

      <!-- propose 流（最新在上）—— 「提提议」在标题行右侧 -->
      <section data-testid="board-proposes">
        <div class="mb-2 flex items-center gap-2">
          <h3 class="text-sm font-medium">{f.proposesHeading}</h3>
          <span class="flex-1"></span>
          <Button size="sm" onclick={() => (proposeNewOpen = true)} data-testid="board-new-propose">
            {f.proposeNew}
          </Button>
        </div>
        {#if b.proposes.length === 0}
          <p class="text-muted-foreground text-sm">{f.proposesEmpty}</p>
        {:else}
          <div class="flex flex-col gap-2">
            {#each b.proposes as p (p.id)}
              {@const tone = proposeTone(p.state)}
              <Item.Root
                variant="outline"
                role="button"
                tabindex={0}
                class="group relative cursor-pointer items-center"
                data-testid="board-propose-row"
                onclick={() => (detail = p)}
                onkeydown={(e) => {
                  if (e.target !== e.currentTarget) return;
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    detail = p;
                  }
                }}
              >
                <Item.Content>
                  <Item.Title class="line-clamp-2">
                    <!-- 整行可点：点击落在 Item.Root 自己身上（role=button + tabindex）。
                         ⚠️ 别改回「标题 Button + after:inset-0 铺满整行」—— 那条链会在按下时失效：
                            Button 基线的 `active:translate-y-px` 给按钮建了新的包含块，
                            ::after 从整行缩回按钮自身 ⇒ mouseup 落到 item-content ⇒ click 传不到按钮
                            （煊 2026-12-24 报：只有标题能点开，点条目没反应） -->
                    <span
                      class="inline {tone === 'accepted'
                        ? 'text-[color:var(--text-4)] line-through'
                        : tone === 'closed'
                          ? 'text-[color:var(--text-5)] line-through'
                          : ''}"
                      data-testid="board-propose">{p.title}</span
                    >
                    {#if tone === "accepted"}
                      <Badge
                        variant="secondary"
                        class="h-auto shrink-0 rounded-sm border-[color:var(--ok-line)] bg-[var(--ok-bg)] px-[7px] py-px font-normal text-[length:var(--fs-label)] text-[color:var(--ok)]"
                        >{f.stateAccepted}</Badge
                      >
                    {/if}
                  </Item.Title>
                  <Item.Description
                    class="text-xs {tone === 'accepted'
                      ? 'text-[color:var(--text-4)] line-through'
                      : tone === 'closed'
                        ? 'text-[color:var(--text-5)] line-through'
                        : ''}"
                  >
                    {authorText(p)} · {fmtShortTime(p.createdAt)}
                  </Item.Description>
                </Item.Content>
                <Item.Actions class="relative z-10 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
                  {@render actionIcon(
                    f.proposeDelete,
                    "board-propose-delete",
                    (e) => {
                      e.stopPropagation();
                      void removePropose(p);
                    },
                    true,
                  )}
                </Item.Actions>
              </Item.Root>
            {/each}
          </div>
        {/if}
      </section>
      </div>

      {#if showPane}
        {#if paneAsOverlay}
          <!-- 小档：右栏盖在板面上（点遮罩关） -->
          <div
            class="absolute inset-0 z-10 bg-[var(--scrim-soft)]"
            role="presentation"
            onclick={(e) => e.target === e.currentTarget && (paneOverlayOpen = false)}
          ></div>
        {/if}
        <aside
          class={cn(
            "flex w-[320px] shrink-0 flex-col border-l",
            paneAsOverlay && "absolute inset-y-0 right-0 z-20 bg-[var(--pane)] shadow-[var(--shadow-side)]",
          )}
          data-testid="board-todo-pane-wrap"
        >
          <BoardTodoPane todoListId={b.section.todoListId} {nowMs} onClose={togglePane} />
        </aside>
      {/if}

      <!-- 条目详情抽屉（复用待办那一个；position:absolute 盖整个板面联动区） -->
      <TodoDrawer {nowMs} />
    </div>
  {/if}
</PlatformPanel>

{#if membersOpen && board}
  <MembersDialog section={board.section} {roster} onClose={() => (membersOpen = false)} />
{/if}
{#if sectionEditOpen && board}
  <SectionEditDialog section={board.section} {roster} onClose={() => (sectionEditOpen = false)} />
{/if}
{#if noticeDialog}
  <NoticeDialog sectionId={sectionId} editing={noticeDialog.editing} onClose={() => (noticeDialog = null)} />
{/if}
{#if charterDialog}
  <CharterDialog sectionId={sectionId} editing={charterDialog.editing} {roster} onClose={() => (charterDialog = null)} />
{/if}
{#if proposeNewOpen}
  <ProposeCreateDialog {sectionId} onClose={() => (proposeNewOpen = false)} />
{/if}
{#if detail}
  <ProposeDetailDialog {sectionId} post={detail} onClose={() => (detail = null)} />
{/if}
