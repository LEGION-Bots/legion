<script lang="ts">
  /**
   * ⭐ 新建部门对话框（#1749 · V1）—— 照微信拉群：
   * 部门名 + 勾选成员 +（可选）选领队。
   */
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import * as Select from "$lib/components/ui/select/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Checkbox } from "$lib/components/ui/checkbox/index.js";
  import Label from "$lib/components/ui/label/label.svelte";
  import type { SectionView } from "./model";
  import { boardStore } from "./store.svelte";

  let {
    roster,
    onCreated,
    onClose,
  }: {
    roster: { id: string; label: string }[];
    onCreated: (s: SectionView) => void;
    onClose: () => void;
  } = $props();

  const f = $derived(t().board);
  const NONE = "__none__";

  let name = $state("");
  let members = $state<string[]>([]);
  let leadId = $state<string>(NONE);
  let saving = $state(false);
  let error = $state("");

  function toggleMember(id: string, on: boolean): void {
    members = on ? [...members, id] : members.filter((m) => m !== id);
    if (!on && leadId === id) leadId = NONE;
  }

  const leadLabel = $derived(
    leadId === NONE ? f.leadNone : (roster.find((r) => r.id === leadId)?.label ?? leadId),
  );

  async function submit(): Promise<void> {
    if (saving || !name.trim()) return;
    saving = true;
    error = "";
    try {
      const s = await boardStore.createSection(
        name.trim(),
        members,
        leadId === NONE ? undefined : leadId,
      );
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
  <Dialog.Content class="max-h-[90vh] overflow-y-auto sm:max-w-md" data-testid="board-new-section">
    <Dialog.Header>
      <Dialog.Title>{f.newSectionTitle}</Dialog.Title>
    </Dialog.Header>

    <Field.FieldGroup class="gap-5 py-2">
      <Field.Field>
        <Field.FieldLabel for="bs-name">{f.nameLabel}</Field.FieldLabel>
        <Input id="bs-name" bind:value={name} placeholder={f.namePlaceholder} />
      </Field.Field>

      <Field.FieldSet class="border-0">
        <Field.FieldLegend>{f.membersLabel}</Field.FieldLegend>
        <Field.FieldDescription>{f.membersHint}</Field.FieldDescription>
        <div class="mt-2 flex max-h-56 flex-wrap gap-x-4 gap-y-2 overflow-y-auto">
          {#each roster as r (r.id)}
            <div class="flex items-center gap-2">
              <Checkbox
                id="bs-m-{r.id}"
                checked={members.includes(r.id)}
                onCheckedChange={(v) => toggleMember(r.id, v === true)}
              />
              <Label for="bs-m-{r.id}">{r.label}</Label>
            </div>
          {/each}
        </div>
      </Field.FieldSet>

      <Field.Field>
        <Field.FieldLabel for="bs-lead">{f.leadLabel}</Field.FieldLabel>
        <Select.Root type="single" value={leadId} onValueChange={(v) => v && (leadId = v)}>
          <Select.Trigger id="bs-lead">{leadLabel}</Select.Trigger>
          <Select.Content>
            <Select.Group>
              <Select.Item value={NONE}>{f.leadNone}</Select.Item>
              {#each roster.filter((r) => members.includes(r.id)) as r (r.id)}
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
      <Button disabled={saving || !name.trim()} onclick={submit} data-testid="board-create-section">
        {saving ? f.creating : f.create}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
