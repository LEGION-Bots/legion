<script lang="ts">
  /**
   * ⭐ 发 / 改公告（P5）—— `notice` 帖：标题 + 正文 + `urgent` 开关 + 可选 `validUntil`。
   *
   * ⭐ P5 口径（煊 2026-12-24）：
   * - `editing` 传入 = 改公告：**version + 1**；`urgent` 开关为准 —— 勾了就叫醒全部门（除作者），
   *   没勾就不发（新建、编辑同一套规则）
   * - 标准 dialog 壳：header 固定 / 中间楼层滚 / `Dialog.Footer` 分色底栏
   *
   * ⚠️ 公告不可回复（V7）。
   */
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import Label from "$lib/components/ui/label/label.svelte";
  import MarkdownInput from "$lib/components/MarkdownInput.svelte";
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
  <Dialog.Content
    class="grid max-h-[90vh] grid-rows-[auto_minmax(0,1fr)_auto] sm:max-w-xl"
    data-testid="board-notice-dialog"
  >
    <Dialog.Header>
      <Dialog.Title>{editing ? f.noticeEditTitle : f.noticeDialogTitle}</Dialog.Title>
    </Dialog.Header>

    <Field.FieldGroup class="min-h-0 gap-5 overflow-y-auto py-2">
      <Field.Field>
        <Field.FieldLabel for="bn-title">{f.noticeTitleLabel}</Field.FieldLabel>
        <InputGroup.Root>
          <InputGroup.Input id="bn-title" bind:value={title} />
        </InputGroup.Root>
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bn-body">{f.noticeBodyLabel}</Field.FieldLabel>
        <div class="border-input rounded-lg border">
          <MarkdownInput
            placeholder={f.noticeBodyPlaceholder}
            mode="rich"
            variant="note"
            layout="stack"
            submitMode="cmd-enter"
            initialValue={editing?.body ?? ""}
            onchange={(md) => (body = md)}
            onsubmit={(md) => {
              body = md;
              void submit();
            }}
          />
        </div>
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
        <InputGroup.Root>
          <InputGroup.Input
            id="bn-until"
            bind:value={validUntil}
            placeholder={f.noticeValidUntilPlaceholder}
          />
        </InputGroup.Root>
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
