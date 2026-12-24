<script lang="ts">
  /**
   * ⭐ 管理成员（P5）—— 头像条上 `＋` 打开。
   *
   * 用共用 `MemberPicker`（联系人行 + 成员 Toggle + 皇冠领队 toggle）：
   * 保存 = 一次 `updateSection`（名称不动）—— 成员差分 + 领队在一个事务里落。
   * 「管理成员」与「编辑部门」的区别只是这里没有名称框。
   */
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import MemberPicker from "./MemberPicker.svelte";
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

  let selected = $state<string[]>([...section.members]);
  let leadId = $state<string | null>(section.leadId);
  let saving = $state(false);
  let error = $state("");

  async function save(): Promise<void> {
    if (saving) return;
    saving = true;
    error = "";
    try {
      await boardStore.updateSection(section.id, section.name, selected, leadId);
      await boardStore.loadSections();
      await boardStore.loadBoard(section.id);
      onClose();
    } catch (e) {
      error = f.saveFailed(e instanceof Error ? e.message : String(e));
    } finally {
      saving = false;
    }
  }
</script>

<Dialog.Root open={true} onOpenChange={(v) => !v && onClose()}>
  <Dialog.Content
    class="grid max-h-[90vh] grid-rows-[auto_minmax(0,1fr)_auto] sm:max-w-md"
    data-testid="board-members-dialog"
  >
    <Dialog.Header>
      <Dialog.Title>{f.membersTitle}</Dialog.Title>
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
      <Button variant="outline" onclick={onClose}>{f.cancel}</Button>
      <Button disabled={saving} onclick={save} data-testid="board-members-save">
        {saving ? f.saving : f.membersSave}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
