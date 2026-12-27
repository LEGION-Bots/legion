<script lang="ts">
  /**
   * ⭐ 发帖 / 改公告（2026-12-27 贴吧化 —— 合并原 ProposeCreateDialog + NoticeDialog）。
   *
   * - `initialKind`：从哪儿打开 —— 「发帖」= propose / 「发公告」= notice
   * - `editing` 传入 = 改公告：**version + 1**（只有公告有编辑入口）
   * - 字段：标题 + 正文（shadcn `Input` / `Textarea`）；公告多一个可选 `validUntil`
   * - ⚠️ **没有 `urgent` 开关了** —— 叫醒全员改在正文里写 `@all`（`@<id>` 叫醒谁，一条规则）
   * - ⚠️ 任何顶层帖都能回（公告 / 章程不再是「不可回复」的特例）
   *
   * 标准 dialog 壳：header 固定 / 中间楼层滚 / `Dialog.Footer` 分色底栏。
   */
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import * as Select from "$lib/components/ui/select/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import * as Popover from "$lib/components/ui/popover/index.js";
  import { Calendar } from "$lib/components/ui/calendar/index.js";
  import CalendarIcon from "@lucide/svelte/icons/calendar";
  import X from "@lucide/svelte/icons/x";
  import { CalendarDate, DateFormatter, getLocalTimeZone, parseDate } from "@internationalized/date";
  import type { BoardPost } from "./model";
  import { boardStore } from "./store.svelte";

  type NewKind = "propose" | "notice";

  let {
    sectionId,
    initialKind = "propose",
    editing = null,
    onClose,
  }: {
    sectionId: string;
    initialKind?: NewKind;
    editing?: BoardPost | null;
    onClose: () => void;
  } = $props();

  const f = $derived(t().board);

  /** 新建时可以选类型；改公告时只有公告（改版入口只在公告行上） */
  let kind = $state<NewKind>(editing ? "notice" : initialKind);

  let title = $state(editing?.title ?? "");
  let body = $state(editing?.body ?? "");
  let saving = $state(false);
  let error = $state("");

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
  let validUntil = $state(editing?.validUntil ?? "");
  $effect(() => {
    validUntil = dateStr(due);
  });

  const canSave = $derived(title.trim() !== "" && body.trim() !== "");

  function kindLabel(k: NewKind): string {
    return k === "notice" ? f.postKindNotice : f.postKindPropose;
  }

  async function submit(): Promise<void> {
    if (saving || !canSave) return;
    saving = true;
    error = "";
    try {
      if (editing) {
        await boardStore.editNotice(sectionId, editing.id, {
          title: title.trim(),
          body: body.trim(),
          validUntil: validUntil.trim() || undefined,
          reviewBy: editing.reviewBy ?? undefined,
        });
      } else {
        await boardStore.createPost({
          sectionId,
          kind,
          title: title.trim(),
          body: body.trim(),
          validUntil: kind === "notice" ? validUntil.trim() || undefined : undefined,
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
    data-testid="board-post-dialog"
  >
    <Dialog.Header>
      <Dialog.Title>
        {editing
          ? f.noticeEditTitle
          : kind === "notice"
            ? f.noticeDialogTitle
            : f.proposeDialogTitle}
      </Dialog.Title>
    </Dialog.Header>

    <Field.FieldGroup class="min-h-0 gap-5 overflow-y-auto py-2">
      {#if !editing}
        <Field.Field>
          <Field.FieldLabel for="bp-kind">{f.postKindLabel}</Field.FieldLabel>
          <Select.Root
            type="single"
            value={kind}
            onValueChange={(v) => v && (kind = v as NewKind)}
          >
            <Select.Trigger id="bp-kind" data-testid="board-post-kind">
              {kindLabel(kind)}
            </Select.Trigger>
            <Select.Content>
              <Select.Group>
                <Select.Item value="propose">{f.postKindPropose}</Select.Item>
                <Select.Item value="notice">{f.postKindNotice}</Select.Item>
              </Select.Group>
            </Select.Content>
          </Select.Root>
        </Field.Field>
      {/if}

      <Field.Field>
        <Field.FieldLabel for="bp-title">{f.noticeTitleLabel}</Field.FieldLabel>
        <Input id="bp-title" bind:value={title} data-testid="board-post-title" />
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bp-body">{f.noticeBodyLabel}</Field.FieldLabel>
        <Textarea
          id="bp-body"
          bind:value={body}
          placeholder={kind === "notice" ? f.noticeBodyPlaceholder : f.proposeBodyPlaceholder}
          rows={5}
          data-testid="board-post-body"
        />
      </Field.Field>

      {#if kind === "notice"}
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
      {/if}
    </Field.FieldGroup>

    {#if error}
      <p class="text-destructive text-sm" role="alert">{error}</p>
    {/if}

    <Dialog.Footer>
      <Button variant="outline" onclick={onClose}>{f.cancel}</Button>
      <Button
        disabled={saving || !canSave}
        onclick={submit}
        data-testid="board-post-submit"
      >
        {saving ? f.saving : editing ? f.save : kind === "notice" ? f.noticeSend : f.proposeSubmit}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
