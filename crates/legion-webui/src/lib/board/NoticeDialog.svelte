<script lang="ts">
  /**
   * ⭐ 发公告（#1749）—— `notice` 帖：标题 + 正文 + `urgent` 开关 + 可选 `validUntil`。
   *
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
  import { boardStore } from "./store.svelte";

  let {
    sectionId,
    onClose,
  }: {
    sectionId: string;
    onClose: () => void;
  } = $props();

  const f = $derived(t().board);

  let title = $state("");
  let body = $state("");
  let urgent = $state(false);
  let validUntil = $state("");
  let saving = $state(false);
  let error = $state("");

  const canSave = $derived(title.trim() !== "" && body.trim() !== "");

  async function submit(): Promise<void> {
    if (saving || !canSave) return;
    saving = true;
    error = "";
    try {
      await boardStore.createPost({
        sectionId,
        kind: "notice",
        title: title.trim(),
        body: body.trim(),
        urgent,
        validUntil: validUntil.trim() || undefined,
      });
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
      <Dialog.Title>{f.noticeDialogTitle}</Dialog.Title>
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
      <Button disabled={saving || !canSave} onclick={submit} data-testid="board-notice-send">
        {saving ? f.saving : f.noticeSend}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
