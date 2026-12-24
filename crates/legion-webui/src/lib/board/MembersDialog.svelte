<script lang="ts">
  /**
   * ⭐ 白板顶部成员区：成员 Avatars + `＋` → 管理成员（增 / 删 / 设领队，V14）。
   * 做完一整张 diff 再写回（增 / 删 / 设领队），最后刷新一次。
   */
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import * as Select from "$lib/components/ui/select/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Checkbox } from "$lib/components/ui/checkbox/index.js";
  import Label from "$lib/components/ui/label/label.svelte";
  import type { SectionView } from "./model";
  import { boardStore } from "./store.svelte";

  let {
    section,
    roster,
    onClose,
  }: {
    section: SectionView;
    roster: { id: string; label: string }[];
    onClose: () => void;
  } = $props();

  const f = $derived(t().board);
  const NONE = "__none__";

  let selected = $state<string[]>([...section.members]);
  let leadId = $state<string>(section.leadId ?? NONE);
  let saving = $state(false);
  let error = $state("");

  function toggle(id: string, on: boolean): void {
    selected = on ? [...selected, id] : selected.filter((m) => m !== id);
    if (!on && leadId === id) leadId = NONE;
  }

  const leadLabel = $derived(
    leadId === NONE ? f.leadNone : (roster.find((r) => r.id === leadId)?.label ?? leadId),
  );

  async function save(): Promise<void> {
    if (saving) return;
    saving = true;
    error = "";
    try {
      const before = new Set(section.members);
      const after = new Set(selected);
      for (const id of before) {
        if (!after.has(id)) await boardStore.removeMember(section.id, id);
      }
      for (const id of after) {
        if (!before.has(id)) await boardStore.addMember(section.id, id);
      }
      const wantLead = leadId === NONE ? null : leadId;
      if (wantLead !== section.leadId) await boardStore.setLead(section.id, wantLead);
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
  <Dialog.Content class="max-h-[90vh] overflow-y-auto sm:max-w-md" data-testid="board-members-dialog">
    <Dialog.Header>
      <Dialog.Title>{f.membersTitle}</Dialog.Title>
    </Dialog.Header>

    <Field.FieldGroup class="gap-5 py-2">
      <Field.FieldSet class="border-0">
        <Field.FieldLegend>{f.membersLabel}</Field.FieldLegend>
        <Field.FieldDescription>{f.membersHint}</Field.FieldDescription>
        <div class="mt-2 flex max-h-56 flex-wrap gap-x-4 gap-y-2 overflow-y-auto">
          {#each roster as r (r.id)}
            <div class="flex items-center gap-2">
              <Checkbox
                id="bm-{r.id}"
                checked={selected.includes(r.id)}
                onCheckedChange={(v) => toggle(r.id, v === true)}
              />
              <Label for="bm-{r.id}">{r.label}</Label>
            </div>
          {/each}
        </div>
      </Field.FieldSet>

      <Field.Field>
        <Field.FieldLabel for="bm-lead">{f.leadLabel}</Field.FieldLabel>
        <Select.Root type="single" value={leadId} onValueChange={(v) => v && (leadId = v)}>
          <Select.Trigger id="bm-lead">{leadLabel}</Select.Trigger>
          <Select.Content>
            <Select.Group>
              <Select.Item value={NONE}>{f.leadNone}</Select.Item>
              {#each roster.filter((r) => selected.includes(r.id)) as r (r.id)}
                <Select.Item value={r.id}>{r.label}</Select.Item>
              {/each}
            </Select.Group>
          </Select.Content>
        </Select.Root>
      </Field.Field>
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
