<script lang="ts">
  /**
   * ⭐ 编辑部门（P5）—— 顶栏「编辑」打开。
   *
   * 一个 dialog 管三样：名称 + 成员 + 领队（长得跟「新建部门」一样，只是带初值）；
   * 保存走一次 `updateSection`（core 里一个事务：改名 + 成员差分 + 领队 + todo 列表改名）。
   */
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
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

  let name = $state(section.name);
  let members = $state<string[]>([...section.members]);
  let leadId = $state<string | null>(section.leadId);
  let saving = $state(false);
  let error = $state("");

  async function save(): Promise<void> {
    if (saving || !name.trim()) return;
    saving = true;
    error = "";
    try {
      await boardStore.updateSection(section.id, name.trim(), members, leadId);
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
    data-testid="board-section-edit-dialog"
  >
    <Dialog.Header>
      <Dialog.Title>{f.sectionEditTitle}</Dialog.Title>
    </Dialog.Header>

    <Field.FieldGroup class="min-h-0 gap-5 overflow-y-auto py-2">
      <Field.Field>
        <Field.FieldLabel for="se-name">{f.nameLabel}</Field.FieldLabel>
        <InputGroup.Root>
          <InputGroup.Input id="se-name" bind:value={name} placeholder={f.namePlaceholder} />
        </InputGroup.Root>
      </Field.Field>

      <Field.FieldSet class="border-0">
        <Field.FieldLegend>{f.membersLabel}</Field.FieldLegend>
        <Field.FieldDescription>{f.membersHint}</Field.FieldDescription>
        <div class="mt-2">
          <MemberPicker {roster} bind:selected={members} bind:leadId idPrefix="se" />
        </div>
      </Field.FieldSet>
    </Field.FieldGroup>

    {#if error}
      <p class="text-destructive text-sm" role="alert">{error}</p>
    {/if}

    <Dialog.Footer>
      <Button variant="outline" onclick={onClose}>{f.cancel}</Button>
      <Button
        disabled={saving || !name.trim()}
        onclick={save}
        data-testid="board-section-edit-save">{saving ? f.saving : f.save}</Button
      >
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
