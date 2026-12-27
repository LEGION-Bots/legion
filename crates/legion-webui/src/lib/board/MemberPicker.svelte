<script lang="ts">
  /**
   * ⭐ 部门成员选择器（P5）—— 管理成员 / 新建部门 / 编辑部门 **三处共用**。
   *
   * 版式（煊 2026-12-24）：「联系人列表」式 —— 一人一行：头像 + 名字，
   * 右边两个控件：
   *
   * | 控件 | 作用 | 语义 |
   * |---|---|---|
   * | 成员 Toggle | 在不在这个部门（`active`） | `aria-pressed` |
   * | 皇冠 Toggle | 领队（**点谁谁领队，再点一下取消领队**） | `aria-pressed`，非成员禁用 |
   *
   * ⚠️ 关掉某人的成员身份 ⇒ 他要是领队就顺手清掉（不会留「不是成员的领队」）。
   * ⚠️ 领队下拉已去掉（「省下一个交互」）—— 皇冠就是那个开关。
   */
  import { t } from "$lib/i18n/index.svelte";
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import { Toggle } from "$lib/components/ui/toggle/index.js";
  import { Crown } from "@lucide/svelte";
  import type { RosterEntry } from "./model";

  let {
    roster,
    selected = $bindable([]),
    leadId = $bindable(null),
    idPrefix = "bm",
  }: {
    roster: RosterEntry[];
    selected: string[];
    leadId: string | null;
    /** 行内控件的 id / data-testid 前缀（三处各一个） */
    idPrefix?: string;
  } = $props();

  const f = $derived(t().board);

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

<ul
  class="divide-border flex max-h-64 flex-col divide-y overflow-y-auto rounded-lg border"
  data-testid={`${idPrefix}-picker`}
>
  {#each roster as r (r.id)}
    {@const inDept = selected.includes(r.id)}
    {@const isLead = leadId === r.id}
    <li class="flex items-center gap-2 px-3 py-2" data-testid={`${idPrefix}-row-${r.id}`}>
      <AgentAvatar
        avatar={r.avatarSpec ?? null}
        fallback={r.avatar ?? r.label.slice(0, 1)}
        size={32}
      />
      <span class="min-w-0 flex-1 truncate text-sm" title={r.label}>{r.label}</span>
      <Toggle
        type="button"
        size="sm"
        variant="outline"
        pressed={inDept}
        onPressedChange={(v) => toggleMember(r.id, v)}
        aria-label={`${r.label} · ${f.memberToggle}`}
        title={inDept ? f.memberToggle : f.memberJoin}
        data-testid={`${idPrefix}-member-${r.id}`}
      >
        {inDept ? f.memberOn : f.memberJoin}
      </Toggle>
      <Toggle
        type="button"
        size="sm"
        class={isLead ? "text-primary hover:text-primary" : ""}
        pressed={isLead}
        disabled={!inDept}
        onPressedChange={() => toggleLead(r.id)}
        aria-label={`${r.label} · ${isLead ? f.leadUnset : f.leadSet}`}
        title={isLead ? f.leadUnset : f.leadSet}
        data-testid={`${idPrefix}-lead-${r.id}`}
      >
        <Crown fill={isLead ? "currentColor" : "none"} />
      </Toggle>
    </li>
  {/each}
</ul>
