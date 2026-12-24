<script lang="ts">
  /**
   * ⭐ 部门白板面板（#1749 · P3）。
   *
   * 版式（煊定的顺序）：**顶部成员区 → 章程置顶块 → 公告（置顶）→ propose 流（最新在上）**。
   * 章程永远只有一份（core 不变量）；表单编辑见 `CharterDialog.svelte`。
   *
   * ⚠️ v1 不实时推送：`onMount` 刷一次 + 操作后自己刷（同 messages）。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import PlatformPanel from "$lib/components/PlatformPanel.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import { getManagers } from "$lib/managers/managers.svelte";
  import { fmtShortTime, versionLabel, type BoardPost, type PostState } from "./model";
  import { boardStore } from "./store.svelte";
  import CharterDialog from "./CharterDialog.svelte";
  import MembersDialog from "./MembersDialog.svelte";
  import NoticeDialog from "./NoticeDialog.svelte";
  import ProposeDetailDialog from "./ProposeDetailDialog.svelte";

  let {
    sectionId,
    roster,
  }: {
    sectionId: string;
    roster: { id: string; label: string }[];
  } = $props();

  const f = $derived(t().board);
  /** 只信任「正是这个部门的板」（换部门时旧板还在 store 里，不能拿错） */
  const board = $derived(boardStore.board?.section.id === sectionId ? boardStore.board : null);

  let membersOpen = $state(false);
  let noticeDialog = $state<{ editing: BoardPost | null } | null>(null);
  let charterDialog = $state<{ editing: BoardPost | null } | null>(null);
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

  function stateLabel(s: PostState): string {
    const b = f;
    return s === "open"
      ? b.stateOpen
      : s === "accepted"
        ? b.stateAccepted
        : s === "rejected"
          ? b.stateRejected
          : b.stateWithdrawn;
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
</script>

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
    <Button size="sm" onclick={() => (noticeDialog = { editing: null })} data-testid="board-new-notice">
      {f.noticeNew}
    </Button>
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
      <!-- 顶部成员区：成员 + 领队标记 + ＋ -->
      <div class="flex flex-wrap items-center gap-2" data-testid="board-members">
        {#each b.section.members as m (m)}
          <span class="rounded-full border px-2 py-0.5 text-xs">
            {labelOf(m)}{#if b.section.leadId === m}<span class="text-muted-foreground">
                · {f.leadTag}</span>{/if}
          </span>
        {/each}
        <Button
          variant="outline"
          size="icon-xs"
          title={f.manageMembers}
          aria-label={f.manageMembers}
          onclick={() => (membersOpen = true)}
          data-testid="board-members-open">＋</Button
        >
      </div>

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

      <!-- 公告（置顶）-->
      <section data-testid="board-notices">
        <h3 class="mb-2 text-sm font-medium">{f.noticesHeading}</h3>
        {#if actionError}
          <p class="text-destructive mb-2 text-sm" role="alert">{actionError}</p>
        {/if}
        {#if b.notices.length === 0}
          <p class="text-muted-foreground text-sm">{f.noticesEmpty}</p>
        {:else}
          <div class="flex flex-col gap-2">
            {#each b.notices as n (n.id)}
              <article class="rounded-md border p-3" data-testid="board-notice">
                <div class="text-muted-foreground mb-1 flex flex-wrap items-center gap-2 text-xs">
                  <span class="text-foreground text-sm font-medium">{n.title}</span>
                  <span>v{n.version} · {authorText(n)} · {fmtShortTime(n.createdAt)}</span>
                  {#if n.urgent}
                    <span class="text-destructive rounded-full border px-1.5">{f.urgentTag}</span>
                  {/if}
                  {#if n.validUntil}
                    <span>{f.validUntil(n.validUntil)}</span>
                  {/if}
                  <span class="flex-1"></span>
                  <Button
                    variant="ghost"
                    size="sm"
                    onclick={() => (noticeDialog = { editing: n })}
                    data-testid="board-notice-edit">{f.noticeEdit}</Button
                  >
                  <Button
                    variant="ghost"
                    size="sm"
                    onclick={() => removeNotice(n)}
                    data-testid="board-notice-delete">{f.noticeDelete}</Button
                  >
                </div>
                <MarkdownBody source={n.body} />
              </article>
            {/each}
          </div>
        {/if}
      </section>

      <!-- propose 流（最新在上）-->
      <section data-testid="board-proposes">
        <h3 class="mb-2 text-sm font-medium">{f.proposesHeading}</h3>
        {#if b.proposes.length === 0}
          <p class="text-muted-foreground text-sm">{f.proposesEmpty}</p>
        {:else}
          <div class="flex flex-col gap-2">
            {#each b.proposes as p (p.id)}
              <Button
                variant="outline"
                class="flex h-auto flex-col items-start gap-1 rounded-md p-3 text-left whitespace-normal"
                onclick={() => (detail = p)}
                data-testid="board-propose"
              >
                <span class="flex items-center gap-2">
                  <span class="text-sm font-medium">{p.title}</span>
                  <span class="text-muted-foreground text-xs">{stateLabel(p.state)}</span>
                </span>
                <span class="text-muted-foreground text-xs">
                  {authorText(p)} · {fmtShortTime(p.createdAt)}
                </span>
              </Button>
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
{#if noticeDialog}
  <NoticeDialog
    {sectionId}
    editing={noticeDialog.editing}
    onClose={() => (noticeDialog = null)}
  />
{/if}
{#if charterDialog}
  <CharterDialog
    {sectionId}
    editing={charterDialog.editing}
    {roster}
    onClose={() => (charterDialog = null)}
  />
{/if}
{#if detail}
  <ProposeDetailDialog {sectionId} post={detail} onClose={() => (detail = null)} />
{/if}
