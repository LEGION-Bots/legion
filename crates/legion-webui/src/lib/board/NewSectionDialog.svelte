<script lang="ts">
  /**
   * ⭐ 新建部门（P5）—— 部门名 + 共用 `MemberPicker`（成员 Toggle + 皇冠领队 toggle）。
   * 跟「管理成员 / 编辑部门」同一套选择器（之前是同一模板的第二份副本）。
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
    roster,
    onCreated,
    onClose,
  }: {
    roster: RosterEntry[];
    onCreated: (s: SectionView) => void;
    onClose: () => void;
  } = $props();

  const f = $derived(t().board);

  let name = $state("");
  let members = $state<string[]>([]);
  let leadId = $state<string | null>(null);
  let saving = $state(false);
  let error = $state("");

  async function submit(): Promise<void> {
    if (saving || !name.trim()) return;
    saving = true;
    error = "";
    try {
      const s = await boardStore.createSection(name.trim(), members, leadId ?? undefined);
      onCreated(s);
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
    data-testid="board-new-section"
  >
    <Dialog.Header>
      <Dialog.Title>{f.newSectionTitle}</Dialog.Title>
    </Dialog.Header>

    <Field.FieldGroup class="min-h-0 gap-5 overflow-y-auto py-2">
      <Field.Field>
        <Field.FieldLabel for="bs-name">{f.nameLabel}</Field.FieldLabel>
        <InputGroup.Root>
          <InputGroup.Input id="bs-name" bind:value={name} placeholder={f.namePlaceholder} />
        </InputGroup.Root>
      </Field.Field>

      <Field.FieldSet class="border-0">
        <Field.FieldLegend>{f.membersLabel}</Field.FieldLegend>
        <Field.FieldDescription>{f.membersHint}</Field.FieldDescription>
        <div class="mt-2">
          <MemberPicker {roster} bind:selected={members} bind:leadId idPrefix="bs" />
        </div>
      </Field.FieldSet>
    </Field.FieldGroup>

    {#if error}
      <p class="text-destructive text-sm" role="alert">{error}</p>
    {/if}

    <Dialog.Footer>
      <Button variant="outline" onclick={onClose}>{f.cancel}</Button>
      <Button disabled={saving || !name.trim()} onclick={submit} data-testid="board-create-section">
        {saving ? f.creating : f.create}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
