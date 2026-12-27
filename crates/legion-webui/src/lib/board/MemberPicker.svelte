<script lang="ts">
  /**
   * ⭐ 部门成员选择器（P5）—— 编辑部门 / 新建部门 **两处共用**（#1785 起「管理成员」并进「编辑部门」）。
   *
   * 版式（煊 2026-12-24）：「联系人列表」式 —— 一人一行：头像 + 名字，
   * 右边两个控件：
   *
   * | 控件 | 作用 | 语义 |
   * |---|---|---|
   * | 成员 Toggle | 在不在这个部门（`active`） | `aria-pressed`；文案写**动作**（添加 / 移除） |
   * | 皇冠 Toggle | 领队（**点谁谁领队，再点一下取消领队**） | `aria-pressed`，非成员禁用（有说明） |
   *
   * ⚠️ 关掉某人的成员身份 ⇒ 他要是领队就顺手清掉（不会留「不是成员的领队」）。
   * ⚠️ 领队下拉已去掉（「省下一个交互」）—— 皇冠就是那个开关。
   *
   * #1785：
   * - 名单顶上有搜索框（按名字 / id 过滤；空结果给一句）
   * - 「一个伙伴只能在一个部门」→ 已经在别的部门的那一行**直接写「已在 XX 部门」**并禁用添加
   *   （数据来自 `boardStore.sections` —— App 启动就 loadSections 了）
   * - 皇冠禁用的原因写明（`leadNeedMember`）
   */
  import { t } from "$lib/i18n/index.svelte";
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import { Toggle } from "$lib/components/ui/toggle/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Crown } from "@lucide/svelte";
  import type { RosterEntry } from "./model";
  import { boardStore } from "./store.svelte";

  let {
    roster,
    selected = $bindable([]),
    leadId = $bindable(null),
    idPrefix = "bm",
    /** 正要编辑的部门 id（新建部门时 `null`）—— 用来算「已在 XX 部门」时跳过自己 */
    sectionId = null,
  }: {
    roster: RosterEntry[];
    selected: string[];
    leadId: string | null;
    /** 行内控件的 id / data-testid 前缀（两处各一个） */
    idPrefix?: string;
    sectionId?: string | null;
  } = $props();

  const f = $derived(t().board);

  /** 这个伙伴现在在**别的**哪个部门（一个伙伴只能在一个部门） */
  const elsewhere = $derived.by(() => {
    const map: Record<string, string> = {};
    for (const s of boardStore.sections) {
      if (s.id === sectionId) continue;
      for (const m of s.members) map[m] = s.name;
    }
    return map;
  });

  let query = $state("");
  const shown = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return roster;
    return roster.filter((r) => r.label.toLowerCase().includes(q) || r.id.toLowerCase().includes(q));
  });

  function toggleMember(id: string, on: boolean): void {
    if (on) {
      if (!selected.includes(id)) selected = [...selected, id];
      return;
    }
    selected = selected.filter((m) => m !== id);
    if (leadId === id) leadId = null;
  }

  function toggleLead(id: string): void {
    if (!selected.includes(id)) return;
    leadId = leadId === id ? null : id;
  }
</script>

<div class="flex flex-col gap-2">
  <Input
    bind:value={query}
    placeholder={f.memberSearch}
    aria-label={f.memberSearch}
    data-testid={`${idPrefix}-search`}
    onkeydown={(e) => {
      // ⚠️ 搜索框在 <form> 里：Enter 不该把整个表单提交掉（用户只是搜个人）
      if (e.key === "Enter") {
        e.preventDefault();
        e.stopPropagation();
      }
    }}
  />
  <ul
    class="divide-border flex max-h-64 flex-col divide-y overflow-y-auto rounded-lg border"
    data-testid={`${idPrefix}-picker`}
  >
    {#if shown.length === 0}
      <li
        class="text-muted-foreground px-3 py-3 text-xs"
        data-testid={`${idPrefix}-search-empty`}>{f.memberSearchEmpty}</li
      >
    {/if}
    {#each shown as r (r.id)}
      {@const inDept = selected.includes(r.id)}
      {@const isLead = leadId === r.id}
      {@const other = elsewhere[r.id]}
      {@const blocked = other !== undefined && !inDept}
      <li class="flex items-center gap-2 px-3 py-2" data-testid={`${idPrefix}-row-${r.id}`}>
        <AgentAvatar
          avatar={r.avatarSpec ?? null}
          fallback={r.avatar ?? r.label.slice(0, 1)}
          size={32}
        />
        <span class="min-w-0 flex-1 truncate text-sm" title={r.label}>{r.label}</span>
        {#if blocked}
          <span
            class="text-muted-foreground shrink-0 text-xs"
            data-testid={`${idPrefix}-elsewhere-${r.id}`}>{f.memberElsewhere(other)}</span
          >
        {/if}
        <Toggle
          type="button"
          size="sm"
          variant="outline"
          pressed={inDept}
          disabled={blocked}
          onPressedChange={(v) => toggleMember(r.id, v)}
          aria-label={`${r.label} · ${inDept ? f.memberRemove : f.memberAdd}`}
          title={blocked ? f.memberElsewhere(other) : inDept ? f.memberRemove : f.memberAdd}
          data-testid={`${idPrefix}-member-${r.id}`}
        >
          {inDept ? f.memberRemove : f.memberAdd}
        </Toggle>
        <Toggle
          type="button"
          size="sm"
          class={isLead ? "text-primary hover:text-primary" : ""}
          pressed={isLead}
          disabled={!inDept}
          onPressedChange={() => toggleLead(r.id)}
          aria-label={`${r.label} · ${!inDept ? f.leadNeedMember : isLead ? f.leadUnset : f.leadSet}`}
          title={!inDept ? f.leadNeedMember : isLead ? f.leadUnset : f.leadSet}
          data-testid={`${idPrefix}-lead-${r.id}`}
        >
          <Crown fill={isLead ? "currentColor" : "none"} />
        </Toggle>
      </li>
    {/each}
  </ul>
</div>
