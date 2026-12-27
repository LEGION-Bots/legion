<script lang="ts">
  /**
   * ⭐ 编辑部门（P5）—— 入口两个：顶栏 `…` → 「编辑」 与 成员条那颗 ＋（#1785 合后只剩这一个 dialog，
   * 原来的「管理成员」并进来了）。
   *
   * 一个 dialog 管三样：名称 + 成员 + 领队（长得跟「新建部门」一样，只是带初值）；
   * 保存走一次 `updateSection`（core 里一个事务：改名 + 成员差分 + 领队 + todo 列表改名）。
   *
   * 表单基线（#1788 / #1786）：`<form>` 回车提交、名称必填给 `Field.Error` + `aria-invalid`、
   * 脏了关前确认、存完 toast。
   */
  import { toast } from "svelte-sonner";
  import { untrack } from "svelte";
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
    name: section.name,
    members: [...section.members],
    leadId: section.leadId,
  }));

  let name = $state(init.name);
  let members = $state<string[]>([...init.members]);
  let leadId = $state<string | null>(init.leadId);
  let saving = $state(false);
  let error = $state("");
  let submitted = $state(false);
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
    name !== section.name || leadId !== section.leadId || !sameSet(members, section.members),
  );
  const nameMissing = $derived(submitted && name.trim() === "");

  function requestClose(): void {
    if (dirty) {
      confirmDiscard = true;
      // 关的那一下又拉回来：**底下这个 dialog 留着**（内容不丢），确认框盖在它上面
      open = true;
    } else onClose();
  }

  async function save(): Promise<void> {
    submitted = true;
    if (saving || !name.trim()) return;
    saving = true;
    error = "";
    try {
      await boardStore.updateSection(section.id, name.trim(), members, leadId);
      toast.success(f.sectionSaved);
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
    data-testid="board-section-edit-dialog"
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
        <Dialog.Title>{f.sectionEditTitle}</Dialog.Title>
        <Dialog.Description>{f.sectionEditDesc}</Dialog.Description>
      </Dialog.Header>

      <Field.FieldGroup class="-mx-1 min-h-0 gap-5 overflow-y-auto px-1 py-2">
        <Field.Field data-invalid={nameMissing ? "true" : undefined}>
          <Field.FieldLabel for="se-name">{f.nameLabel}</Field.FieldLabel>
          <Input
            id="se-name"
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
            <MemberPicker {roster} bind:selected={members} bind:leadId idPrefix="se" sectionId={section.id} />
          </div>
        </Field.FieldSet>
      </Field.FieldGroup>

      {#if error}
        <p class="text-destructive text-sm" role="alert">{error}</p>
      {/if}

      <Dialog.Footer>
        <Button variant="outline" onclick={requestClose}>{f.cancel}</Button>
        <Button type="submit" disabled={saving} data-testid="board-section-edit-save"
          >{saving ? f.saving : f.save}</Button
        >
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>

{#if confirmDiscard}
  <ConfirmDialog
    testid="board-section-edit-discard"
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
