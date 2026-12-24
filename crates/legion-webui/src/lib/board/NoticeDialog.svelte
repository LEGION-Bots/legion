<script lang="ts">
  /**
   * ⭐ 发 / 改公告（P5）—— `notice` 帖：标题 + 正文 + `urgent` 开关 + 可选 `validUntil`。
   *
   * ⭐ P5 口径（煊 2026-12-24）：
   * - `editing` 传入 = 改公告：**version + 1**；`urgent` 开关为准 —— 勾了就叫醒全部门（除作者），
   *   没勾就不发（新建、编辑同一套规则）
   * - 标准 dialog 壳：header 固定 / 中间楼层滚 / `Dialog.Footer` 分色底栏
   * - 字段用 shadcn 标准件（`Input` / `Textarea`）—— InputGroup + MarkdownInput 只给「发消息 / 回帖」
   *
   * ⚠️ 公告不可回复（V7）。
   */
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import Label from "$lib/components/ui/label/label.svelte";
  import * as Popover from "$lib/components/ui/popover/index.js";
  import { Calendar } from "$lib/components/ui/calendar/index.js";
  import CalendarIcon from "@lucide/svelte/icons/calendar";
  import X from "@lucide/svelte/icons/x";
  import { CalendarDate, DateFormatter, getLocalTimeZone, parseDate } from "@internationalized/date";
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

  // ── 有效期 = Date Picker（照闹钟「触发日期」那套：Popover + Calendar single）──
  // core 认 YYYY-MM-DD（或 RFC3339）；日历只给日期，选完写回 YYYY-MM-DD 字符串。
  const df = new DateFormatter("zh-CN", { dateStyle: "medium" });
  function dateOf(v: string): CalendarDate | undefined {
    const m = /^\d{4}-\d{2}-\d{2}/.exec(v);
    return m ? parseDate(m[0]) : undefined;
  }
  const dateStr = (v: CalendarDate | undefined) =>
    v ? `${v.year}-${String(v.month).padStart(2, "0")}-${String(v.day).padStart(2, "0")}` : "";
  let due = $state<CalendarDate | undefined>(dateOf(editing?.validUntil ?? ""));
  /** 选完就收起（跟闹钟那个 Date Picker 同一手感 —— 不 bind open 的话 popover 会赖着不走） */
  let pickerOpen = $state(false);
  $effect(() => {
    validUntil = dateStr(due);
  });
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
        <Input id="bn-title" bind:value={title} />
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bn-body">{f.noticeBodyLabel}</Field.FieldLabel>
        <Textarea
          id="bn-body"
          bind:value={body}
          placeholder={f.noticeBodyPlaceholder}
          rows={5}
        />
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
        <div class="flex items-center gap-2">
          <Popover.Root bind:open={pickerOpen}>
            <Popover.Trigger>
              {#snippet child({ props })}
                <Button
                  {...props}
                  id="bn-until"
                  variant="outline"
                  class="flex-1 justify-start font-normal"
                  data-testid="board-notice-until"
                >
                  <CalendarIcon data-icon="inline-start" />
                  {due ? df.format(due.toDate(getLocalTimeZone())) : f.noticeValidUntilPlaceholder}
                </Button>
              {/snippet}
            </Popover.Trigger>
            <Popover.Content class="w-auto p-0" align="start">
              <Calendar
                type="single"
                bind:value={due}
                initialFocus
                onValueChange={() => (pickerOpen = false)}
              />
            </Popover.Content>
          </Popover.Root>
          {#if due}
            <Button
              variant="ghost"
              size="icon-sm"
              aria-label={f.noticeValidUntilClear}
              title={f.noticeValidUntilClear}
              onclick={() => (due = undefined)}
              data-testid="board-notice-until-clear"
            >
              <X class="size-4" />
            </Button>
          {/if}
        </div>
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
