<script lang="ts">
  /**
   * ⭐ 部门白板顶部的成员头像条（P5；#1784 收口）。
   *
   * 版式（煊 2026-12-24 定的样张）：**每个成员一列** —— `AgentAvatar` 在上、名牌在下；
   * 一行不换行，`＋` 钉在条外最右。领队标 = 头像角上戴 `Crown`（`--primary` 实心）。
   * 名牌 = `labelOf(m)` 全名，超宽交给 **CSS `truncate`**（不量字数、不在 JS 里截）。
   *
   * #1784（领队拍板 A）：溢出的折成一个 **`+N` 圆片**（N = 被折起来的成员数）、
   * 有 `aria-label` 且可点；原来那颗 `＋` 全角字符 → lucide `Plus`。
   *
   * ⭐ 2026-12-28（煊的 todo：明明还有空间却只露 8 个）：
   * - **折几个人按实测宽度算，不按固定人数** —— 条子还有空就把人摆出来。
   * - 宽度从 DOM 量（离屏探针 `probe`，跟真行同一份格子片段）：容器总宽 / 每格真实宽 /
   *   格间距 / 末尾 ＋ 按钮 / `+N` 圆片自己。判法全在 `model.splitMembersByWidth`（有单测）。
   *   量不到（首帧）先全露；`ResizeObserver` 盯容器，面板一宽一窄就重量。
   * - `+N` 点开 = **菜单列表**（把这些被折起来的人列出来 + 「编辑部门」），不再直接弹编辑 dialog。
   */
  import { getLocale, t } from "$lib/i18n/index.svelte";
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as DropdownMenu from "$lib/components/ui/dropdown-menu/index.js";
  import { Crown, Plus } from "@lucide/svelte";
  import { nameListSeparator, splitMembersByWidth, type RosterEntry } from "./model";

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

  // ── 实测宽度 ──────────────────────────────────────────────────────────────
  let outerEl = $state<HTMLDivElement | null>(null);
  let probeEl = $state<HTMLDivElement | null>(null);
  let plusEl = $state<HTMLButtonElement | null>(null);
  /** 全是量出来的，不写死；`widths` 还没量到时长度对不上 members，splitMembersByWidth 会先全露 */
  let metrics = $state({ total: 0, gap: 12, trailing: 24, moreW: 32, widths: [] as number[] });

  $effect(() => {
    const outer = outerEl;
    const probe = probeEl;
    if (!outer || !probe) return;
    void members.length; // 名单增删要重量（探针里的格子数跟着变）
    const measure = () => {
      const kids = Array.from(probe.children) as HTMLElement[];
      const chip = kids.pop(); // 探针最后一个孩子 = `+N` 圆片的样张
      const widths = kids.map((k) => k.getBoundingClientRect().width);
      metrics = {
        total: outer.clientWidth,
        gap: parseFloat(getComputedStyle(probe).columnGap) || 0,
        trailing:
          (parseFloat(getComputedStyle(outer).columnGap) || 0) +
          (plusEl?.getBoundingClientRect().width ?? 24),
        moreW: chip?.getBoundingClientRect().width ?? 32,
        widths,
      };
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(outer);
    ro.observe(probe);
    if (plusEl) ro.observe(plusEl);
    return () => ro.disconnect();
  });

  // 切分在 model.splitMembersByWidth 里（有单测）；组件只喂量到的数
  const split = $derived(
    splitMembersByWidth(members, metrics.widths, {
      total: metrics.total,
      gap: metrics.gap,
      trailing: metrics.trailing,
      moreW: metrics.moreW,
    }),
  );
  const shown = $derived(split.shown);
  const hidden = $derived(split.hidden);
  /** 被折起来的那些人的名字（`+N` 的 aria-label / title 里列全） */
  const hiddenNames = $derived(hidden.map((id) => entryOf(id).label).join(nameListSeparator(getLocale())));
</script>

{#snippet cell(r: RosterEntry)}
  <div class="flex w-16 shrink-0 flex-col items-center gap-1" title={r.label}>
    <div class="relative">
      <AgentAvatar
        avatar={r.avatarSpec ?? null}
        fallback={r.avatar ?? r.label.slice(0, 1)}
        size={32}
      />
      {#if leadId === r.id}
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
{/snippet}

<div bind:this={outerEl} class="relative flex items-center gap-2" data-testid="board-members">
  <!-- 量宽度的离屏探针：跟真行同一份格子片段（w-16 / gap-3），只量不显示、不进无障碍树 -->
  <div
    bind:this={probeEl}
    class="pointer-events-none invisible absolute top-0 left-0 flex items-start gap-3"
    aria-hidden="true"
    inert
  >
    {#each members as m (m)}
      {@const r = entryOf(m)}
      {@render cell(r)}
    {/each}
    <!-- `+N` 圆片的样张（宽度的真源；不写 testid、不进 tab） -->
    <Button
      variant="outline"
      class="text-muted-foreground size-8 shrink-0 rounded-full p-0 text-xs font-normal"
      tabindex={-1}>{`+${members.length}`}</Button
    >
  </div>
  <div class="flex min-w-0 flex-1 items-start gap-3 overflow-hidden pb-1">
    {#each shown as m (m)}
      {@const r = entryOf(m)}
      {@render cell(r)}
    {/each}
  </div>
  {#if hidden.length > 0}
    <DropdownMenu.Root>
      <DropdownMenu.Trigger>
        {#snippet child({ props })}
          <Button
            {...props}
            variant="outline"
            class="text-muted-foreground size-8 shrink-0 rounded-full p-0 text-xs font-normal"
            aria-label={f.memberMore(hidden.length, hiddenNames)}
            title={f.memberMore(hidden.length, hiddenNames)}
            data-testid="board-members-more">{`+${hidden.length}`}</Button
          >
        {/snippet}
      </DropdownMenu.Trigger>
      <DropdownMenu.Content align="end" sideOffset={6} class="min-w-44">
        <DropdownMenu.Label>{f.memberMoreHeading(hidden.length)}</DropdownMenu.Label>
        <DropdownMenu.Group>
          {#each hidden as id (id)}
            {@const r = entryOf(id)}
            <DropdownMenu.Item class="gap-2" data-testid="board-members-more-item">
              <AgentAvatar
                avatar={r.avatarSpec ?? null}
                fallback={r.avatar ?? r.label.slice(0, 1)}
                size={24}
              />
              {#if leadId === id}
                <Crown class="text-primary size-3" fill="currentColor" />
              {/if}
              <span class="truncate">{r.label}</span>
              <span class="text-muted-foreground ml-auto text-xs">{`@${r.id}`}</span>
            </DropdownMenu.Item>
          {/each}
        </DropdownMenu.Group>
        <DropdownMenu.Separator />
        <DropdownMenu.Item onSelect={onEdit} data-testid="board-members-edit"
          >{f.sectionEditTitle}</DropdownMenu.Item
        >
      </DropdownMenu.Content>
    </DropdownMenu.Root>
  {/if}
  <Button
    bind:ref={plusEl}
    variant="outline"
    size="icon-xs"
    class="shrink-0"
    title={f.sectionEditTitle}
    aria-label={f.sectionEditTitle}
    onclick={onEdit}
    data-testid="board-members-open"><Plus /></Button
  >
</div>
