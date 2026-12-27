<script lang="ts">
  /**
   * ⭐ 管理成员（P5）—— 头像条上 `＋` 打开。
   *
   * 用共用 `MemberPicker`（联系人行 + 成员 Toggle + 皇冠领队 toggle）：
   * 保存 = 一次 `updateSection`（名称不动）—— 成员差分 + 领队在一个事务里落。
   * 「管理成员」与「编辑部门」的区别只是这里没有名称框。
   *
   * 表单基线（#1788 / #1786）：`<form>`（回车/提交语义一致）、脏了关前确认、存完 toast。
   */
  import { toast } from "svelte-sonner";
  import { untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import MemberPicker from "./MemberPicker.svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import type { RosterEntry, SectionView } from "./model";
  import { boardStore } from "./store.svelte";

  let {
    section,
    roster,
    onClose,
  }: {
    section: SectionView;
    roster: RosterEntry[];
    onClose: () => void;
  } = $props();

  const f = $derived(t().board);

  // 打开那一刻的快照：初值 + 脏检查的基线
  const init = untrack(() => ({
    members: [...section.members],
    leadId: section.leadId,
  }));

  let selected = $state<string[]>([...init.members]);
  let leadId = $state<string | null>(init.leadId);
  let saving = $state(false);
  let error = $state("");
  let confirmDiscard = $state(false);
  /** 本 dialog 自己的 open（`bind:open`）—— 关掉那一下要能把它拉回来（见 requestClose） */
  let open = $state(true);

  /** 成员按集合比（勾选顺序不同不算改过） */
  function sameSet(a: string[], b: string[]): boolean {
    if (a.length !== b.length) return false;
    const sa = [...a].sort().join("\u0000");
    const sb = [...b].sort().join("\u0000");
    return sa === sb;
  }

  const dirty = $derived(
    leadId !== section.leadId || !sameSet(selected, section.members),
  );

  function requestClose(): void {
    if (dirty) {
      confirmDiscard = true;
      // 关的那一下又拉回来：**底下这个 dialog 留着**（内容不丢），确认框盖在它上面
      open = true;
    } else onClose();
  }

  async function save(): Promise<void> {
    if (saving) return;
    saving = true;
    error = "";
    try {
      await boardStore.updateSection(section.id, section.name, selected, leadId);
      await boardStore.loadSections();
      await boardStore.loadBoard(section.id);
      toast.success(f.membersSaved);
      onClose();
    } catch (e) {
      error = f.saveFailed(e instanceof Error ? e.message : String(e));
    } finally {
      saving = false;
    }
  }
</script>

<Dialog.Root bind:open onOpenChange={(v) => !v && requestClose()}>
  <Dialog.Content
    class="grid max-h-[90vh] grid-rows-[auto_minmax(0,1fr)_auto] sm:max-w-md"
    data-testid="board-members-dialog"
  >
    <form
      class="contents"
      novalidate
      onsubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <Dialog.Header>
        <Dialog.Title>{f.membersTitle}</Dialog.Title>
        <Dialog.Description>{f.membersDesc}</Dialog.Description>
      </Dialog.Header>

      <Field.FieldGroup class="min-h-0 gap-5 overflow-y-auto py-2">
        <Field.FieldSet class="border-0">
          <Field.FieldLegend>{f.membersLabel}</Field.FieldLegend>
          <Field.FieldDescription>{f.membersHint}</Field.FieldDescription>
          <div class="mt-2">
            <MemberPicker {roster} bind:selected bind:leadId idPrefix="bm" />
          </div>
        </Field.FieldSet>
      </Field.FieldGroup>

      {#if error}
        <p class="text-destructive text-sm" role="alert">{error}</p>
      {/if}

      <Dialog.Footer>
        <Button variant="outline" onclick={requestClose}>{f.cancel}</Button>
        <Button type="submit" disabled={saving} data-testid="board-members-save">
          {saving ? f.saving : f.membersSave}
        </Button>
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>

{#if confirmDiscard}
  <ConfirmDialog
    testid="board-members-discard"
    title={f.discardTitle}
    body={f.discardBody}
    confirmLabel={f.discardConfirm}
    cancelLabel={f.discardKeep}
    onCancel={() => (confirmDiscard = false)}
    onConfirm={() => {
      confirmDiscard = false;
      onClose();
    }}
  />
{/if}
