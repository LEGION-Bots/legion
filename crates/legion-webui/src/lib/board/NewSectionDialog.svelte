<script lang="ts">
  /**
   * ⭐ 新建部门（P5）—— 部门名 + 共用 `MemberPicker`（成员 Toggle + 皇冠领队 toggle）。
   * 跟「编辑部门」同一个选择器（#1785 起已没有独立的「管理成员」dialog）。
   *
   * 表单基线（#1788 / #1786）：`<form>` 回车提交、名称必填给 `Field.Error` + `aria-invalid`、
   * 脏了关前确认、存完 toast。
   */
  import { toast } from "svelte-sonner";
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import MemberPicker from "./MemberPicker.svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";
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
  let submitted = $state(false);
  let confirmDiscard = $state(false);
  /** 本 dialog 自己的 open（`bind:open`）—— 关掉那一下要能把它拉回来（见 requestClose） */
  let open = $state(true);

  const dirty = $derived(name !== "" || members.length > 0 || leadId !== null);
  const nameMissing = $derived(submitted && name.trim() === "");

  function requestClose(): void {
    if (dirty) {
      confirmDiscard = true;
      // 关的那一下又拉回来：**底下这个 dialog 留着**（内容不丢），确认框盖在它上面
      open = true;
    } else onClose();
  }

  async function submit(): Promise<void> {
    submitted = true;
    if (saving || !name.trim()) return;
    saving = true;
    error = "";
    try {
      const s = await boardStore.createSection(name.trim(), members, leadId ?? undefined);
      toast.success(f.sectionCreated);
      onCreated(s);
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
    data-testid="board-new-section"
  >
    <form
      class="contents"
      novalidate
      onsubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <Dialog.Header>
        <Dialog.Title>{f.newSectionTitle}</Dialog.Title>
        <Dialog.Description>{f.newSectionDesc}</Dialog.Description>
      </Dialog.Header>

      <Field.FieldGroup class="-mx-1 min-h-0 gap-5 overflow-y-auto px-1 py-2">
        <Field.Field data-invalid={nameMissing ? "true" : undefined}>
          <Field.FieldLabel for="bs-name">{f.nameLabel}</Field.FieldLabel>
          <Input
            id="bs-name"
            bind:value={name}
            placeholder={f.namePlaceholder}
            aria-invalid={nameMissing}
          />
          {#if nameMissing}
            <Field.Error>{f.fieldRequired}</Field.Error>
          {/if}
        </Field.Field>

        <Field.FieldSet class="border-0">
          <Field.FieldLegend>{f.membersLabel}</Field.FieldLegend>
          <Field.FieldDescription>{f.membersHint}</Field.FieldDescription>
          <div class="mt-2">
            <MemberPicker {roster} bind:selected={members} bind:leadId idPrefix="bs" sectionId={null} />
          </div>
        </Field.FieldSet>
      </Field.FieldGroup>

      {#if error}
        <p class="text-destructive text-sm" role="alert">{error}</p>
      {/if}

      <Dialog.Footer>
        <Button variant="outline" onclick={requestClose}>{f.cancel}</Button>
        <Button type="submit" disabled={saving} data-testid="board-create-section">
          {saving ? f.creating : f.create}
        </Button>
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>

{#if confirmDiscard}
  <ConfirmDialog
    testid="board-new-section-discard"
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
