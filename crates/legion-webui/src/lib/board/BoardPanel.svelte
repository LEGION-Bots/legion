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
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import PlatformPanel from "$lib/components/PlatformPanel.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import * as Item from "$lib/components/ui/item/index.js";
  import * as Tooltip from "$lib/components/ui/tooltip/index.js";
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import { getManagers } from "$lib/managers/managers.svelte";
  import { Pencil, Trash2 } from "@lucide/svelte";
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

  onMount(() => {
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
    <Button
      variant="ghost"
      size="icon-xs"
      title={f.refresh}
      aria-label={f.refresh}
      disabled={boardStore.boardLoading}
      onclick={() => boardStore.loadBoard(sectionId)}>↻</Button
    >
    {#if board}
      <Button size="sm" onclick={() => (sectionEditOpen = true)} data-testid="board-section-edit">
        {f.sectionEdit}
      </Button>
      <Button
        variant="destructive"
        size="sm"
        onclick={() => void dissolveSection()}
        data-testid="board-section-delete">{f.sectionDelete}</Button
      >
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
    <div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-4">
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
