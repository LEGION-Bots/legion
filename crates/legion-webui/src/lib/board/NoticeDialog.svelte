<script lang="ts">
  /**
   * ⭐ 发 / 改公告（#1749 / P4）—— `notice` 帖：标题 + 正文 + `urgent` 开关 + 可选 `validUntil`。
   *
   * `editing` 传入时是**就地改**（不刷版本、不重发叫醒）；不传就是新发一条。
   * ⚠️ 公告不可回复（V7）；`urgent=true` 会叫醒本部门全员（除作者本人，V4）。
   */
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import Label from "$lib/components/ui/label/label.svelte";
  import type { BoardPost } from "./model";
  import { boardStore } from "./store.svelte";

  let {
    sectionId,
    editing = null,
    onClose,
  }: {
    sectionId: string;
    editing?: BoardPost | null;
    onClose: () => void;
  } = $props();

  const f = $derived(t().board);

  let title = $state(editing?.title ?? "");
  let body = $state(editing?.body ?? "");
  let urgent = $state(editing?.urgent ?? false);
  let validUntil = $state(editing?.validUntil ?? "");
  let saving = $state(false);
  let error = $state("");

  const canSave = $derived(title.trim() !== "" && body.trim() !== "");

  async function submit(): Promise<void> {
    if (saving || !canSave) return;
    saving = true;
    error = "";
    try {
      if (editing) {
        await boardStore.editNotice(sectionId, editing.id, {
          title: title.trim(),
          body: body.trim(),
          urgent,
          validUntil: validUntil.trim() || undefined,
          reviewBy: editing.reviewBy ?? undefined,
        });
      } else {
        await boardStore.createPost({
          sectionId,
          kind: "notice",
          title: title.trim(),
          body: body.trim(),
          urgent,
          validUntil: validUntil.trim() || undefined,
        });
      }
      onClose();
    } catch (e) {
      error = f.saveFailed(e instanceof Error ? e.message : String(e));
    } finally {
      saving = false;
    }
  }
</script>

<Dialog.Root open={true} onOpenChange={(v) => !v && onClose()}>
  <Dialog.Content class="max-h-[90vh] overflow-y-auto sm:max-w-xl" data-testid="board-notice-dialog">
    <Dialog.Header>
      <Dialog.Title>{editing ? f.noticeEditTitle : f.noticeDialogTitle}</Dialog.Title>
    </Dialog.Header>

    <Field.FieldGroup class="gap-5 py-2">
      <Field.Field>
        <Field.FieldLabel for="bn-title">{f.noticeTitleLabel}</Field.FieldLabel>
        <Input id="bn-title" bind:value={title} />
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bn-body">{f.noticeBodyLabel}</Field.FieldLabel>
        <Textarea id="bn-body" bind:value={body} rows={4} />
      </Field.Field>

      <Field.Field>
        <div class="flex items-center gap-2">
          <Switch id="bn-urgent" checked={urgent} onCheckedChange={(v) => (urgent = v)} />
          <Label for="bn-urgent">{f.noticeUrgentLabel}</Label>
        </div>
        <Field.FieldDescription>{f.noticeUrgentHint}</Field.FieldDescription>
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bn-until">{f.noticeValidUntilLabel}</Field.FieldLabel>
        <Input id="bn-until" bind:value={validUntil} placeholder={f.noticeValidUntilPlaceholder} />
      </Field.Field>
    </Field.FieldGroup>

    {#if error}
      <p class="text-destructive text-sm" role="alert">{error}</p>
    {/if}

    <Dialog.Footer>
      <Button variant="outline" onclick={onClose}>{f.cancel}</Button>
      <Button
        disabled={saving || !canSave}
        onclick={submit}
        data-testid={editing ? "board-notice-save" : "board-notice-send"}
      >
        {saving ? f.saving : editing ? f.save : f.noticeSend}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
