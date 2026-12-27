<script lang="ts">
  /**
   * ⭐ 部门白板顶部的成员头像条（P5）。
   *
   * 版式（煊 2026-12-24 定的样张）：**每个成员一列** —— `AgentAvatar` 在上、名牌在下；
   * 一行不换行，人多了**只滚头像条**（`overflow-x-auto`），`＋` 钉在条外最右不跟着滚。
   * 领队标 = 头像角上戴 `Crown`（`--primary` 实心）；名牌不写「· 领队」（读屏靠 `aria-label`）。
   * 名牌 = `labelOf(m)` 全名，超宽交给 **CSS `truncate`**（不量字数、不在 JS 里截）。
   */
  import { t } from "$lib/i18n/index.svelte";
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Crown } from "@lucide/svelte";
  import type { RosterEntry } from "./model";

  let {
    members,
    leadId,
    roster,
    onEdit,
  }: {
    members: string[];
    leadId: string | null;
    roster: RosterEntry[];
    /** 打开「编辑部门」（成员 + 名称 + 领队一个 dialog；#1785 合并后只剩这一个入口） */
    onEdit: () => void;
  } = $props();

  const f = $derived(t().board);

  function entryOf(id: string): RosterEntry {
    return roster.find((r) => r.id === id) ?? { id, label: id };
  }
</script>

<div class="flex items-center gap-2" data-testid="board-members">
  <!-- 只滚这一条（超宽才出现横滚条）；＋ 在条外 shrink-0 -->
  <div class="flex min-w-0 flex-1 items-start gap-3 overflow-x-auto pb-1">
    {#each members as m (m)}
      {@const r = entryOf(m)}
      <div class="flex w-16 shrink-0 flex-col items-center gap-1" title={r.label}>
        <div class="relative">
          <AgentAvatar
            avatar={r.avatarSpec ?? null}
            fallback={r.avatar ?? r.label.slice(0, 1)}
            size={32}
          />
          {#if leadId === m}
            <span
              class="bg-background text-primary ring-border absolute -right-1 -bottom-1 flex size-4 items-center justify-center rounded-full ring-1"
              role="img"
              aria-label={f.leadTag}
              data-lead-badge
            >
              <Crown class="size-2.5" fill="currentColor" />
            </span>
          {/if}
        </div>
        <span class="w-full truncate text-center text-[length:var(--fs-label)]">{r.label}</span>
      </div>
    {/each}
  </div>
  <Button
    variant="outline"
    size="icon-xs"
    class="shrink-0"
    title={f.sectionEditTitle}
    aria-label={f.sectionEditTitle}
    onclick={onEdit}
    data-testid="board-members-open">＋</Button
  >
</div>
