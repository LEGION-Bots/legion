<script lang="ts">
  /**
   * ⭐ 部门白板顶部的成员头像条（P5；#1784 收口）。
   *
   * 版式（煊 2026-12-24 定的样张）：**每个成员一列** —— `AgentAvatar` 在上、名牌在下；
   * 一行不换行，`＋` 钉在条外最右。领队标 = 头像角上戴 `Crown`（`--primary` 实心）。
   * 名牌 = `labelOf(m)` 全名，超宽交给 **CSS `truncate`**（不量字数、不在 JS 里截）。
   *
   * #1784（领队拍板 A）：
   * - 最多露 **8 个**头像；超出的折成一个 **`+N` 圆片**（N = 成员数 − 8），**8 人以内完全不出现**
   * - `+N` 不是只有 `title`：有 `aria-label`（列全名）并**可点** → 打开「编辑部门」（跟 `＋` 同一个入口 `onEdit`）
   * - 原来那颗 `＋` 全角字符 → lucide `Plus`
   */
  import { getLocale, t } from "$lib/i18n/index.svelte";
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Crown, Plus } from "@lucide/svelte";
  import { nameListSeparator, visibleMembers, type RosterEntry } from "./model";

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

  // 切分（前 8 / 其余）在 model.visibleMembers 里，8 人以内不出现 +N 由那里的单测钉住
  const split = $derived(visibleMembers(members));
  const shown = $derived(split.shown);
  const hidden = $derived(split.hidden);
  /** 被折起来的那些人的名字（aria-label / title 里列全） */
  const hiddenNames = $derived(hidden.map((id) => entryOf(id).label).join(nameListSeparator(getLocale())));
</script>

<div class="flex items-center gap-2" data-testid="board-members">
  <div class="flex min-w-0 flex-1 items-start gap-3 overflow-x-auto pb-1">
    {#each shown as m (m)}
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
  <!--
    ⚠️ `+N` 钉在滚动条**外面**（跟 ＋ 一样 shrink-0）：放在 track 里的话，容器一窄
    （白板右栏一内联、板面只剩 ~350px）它就在被裁掉的那截里看不见了。
  -->
  {#if hidden.length > 0}
    <Button
      variant="outline"
      class="text-muted-foreground size-8 shrink-0 rounded-full p-0 text-xs font-normal"
      aria-label={f.memberMore(hidden.length, hiddenNames)}
      title={f.memberMoreHint(hidden.length, hiddenNames)}
      onclick={onEdit}
      data-testid="board-members-more">{`+${hidden.length}`}</Button
    >
  {/if}
  <Button
    variant="outline"
    size="icon-xs"
    class="shrink-0"
    title={f.sectionEditTitle}
    aria-label={f.sectionEditTitle}
    onclick={onEdit}
    data-testid="board-members-open"><Plus /></Button
  >
</div>
