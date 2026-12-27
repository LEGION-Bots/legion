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
   *
   * 表单基线（#1788 / #1786 / #1787）：
   * - 内容区包 `<form>`（`display: contents`，不挡 grid 行）→ 单行输入框里 **Enter 能提交**；
   *   正文 Textarea 里的 Enter 仍是换行。
   * - 保存按钮不再「无故置灰」：点了才校验（`submitted`），缺必填给 `Field.Error` + `aria-invalid`。
   * - 写过东西（dirty）就关 → 先问「放弃未保存的修改？」（`ConfirmDialog`）；没改直接关。
   * - 存成功 → `toast.success`。
   */
  import { toast } from "svelte-sonner";
  import { untrack } from "svelte";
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
  import ConfirmDialog from "./ConfirmDialog.svelte";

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
  let kind = $state<NewKind>("propose");

  let title = $state("");
  let body = $state("");
  let saving = $state(false);
  let error = $state("");
  /** 点过一次保存才显示必填错（别一打开就满屏红字） */
  let submitted = $state(false);
  /** 关前确认「放弃未保存的修改？」（#1786） */
  let confirmDiscard = $state(false);
  /** 本 dialog 自己的 open（`bind:open`）—— 关掉那一下要能把它拉回来（见 requestClose） */
  let open = $state(true);

  // ── 有效期 = Date Picker（照闹钟「触发日期」那套：Popover + Calendar single）──
  // core 认 YYYY-MM-DD（或 RFC3339）；日历只给日期，选完写回 YYYY-MM-DD 字符串。
  const df = new DateFormatter("zh-CN", { dateStyle: "medium" });
  function dateOf(v: string): CalendarDate | undefined {
    const m = /^\d{4}-\d{2}-\d{2}/.exec(v);
    return m ? parseDate(m[0]) : undefined;
  }
  const dateStr = (v: CalendarDate | undefined) =>
    v ? `${v.year}-${String(v.month).padStart(2, "0")}-${String(v.day).padStart(2, "0")}` : "";

  // ── 打开那一刻的快照：初值 + 脏检查的基线（`untrack` 是为了不把 props 当成响应式依赖）──
  const init = untrack(() => {
    const e = editing;
    return {
      kind: (e ? "notice" : initialKind) as NewKind,
      title: e?.title ?? "",
      body: e?.body ?? "",
      // 有效期按**归一后的日期串**比（`editing.validUntil` 可能是 RFC3339，别把格式差异当成「改过」）
      validUntil: dateStr(dateOf(e?.validUntil ?? "")),
    };
  });
  kind = init.kind;
  title = init.title;
  body = init.body;

  let due = $state<CalendarDate | undefined>(dateOf(init.validUntil));
  /** 选完就收起（跟闹钟那个 Date Picker 同一手感 —— 不 bind open 的话 popover 会赖着不走） */
  let pickerOpen = $state(false);
  let validUntil = $state(init.validUntil);
  $effect(() => {
    validUntil = dateStr(due);
  });

  const dirty = $derived(
    title !== init.title ||
      body !== init.body ||
      validUntil !== init.validUntil ||
      (!editing && kind !== init.kind),
  );

  const canSave = $derived(title.trim() !== "" && body.trim() !== "");
  const titleMissing = $derived(submitted && title.trim() === "");
  const bodyMissing = $derived(submitted && body.trim() === "");

  function kindLabel(k: NewKind): string {
    return k === "notice" ? f.postKindNotice : f.postKindPropose;
  }

  function requestClose(): void {
    if (dirty) {
      confirmDiscard = true;
      // 关的那一下又拉回来：**底下这个 dialog 留着**（内容不丢），确认框盖在它上面
      open = true;
    } else onClose();
  }

  async function submit(): Promise<void> {
    submitted = true;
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
      toast.success(editing ? f.noticeUpdated : f.postSaved);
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
    class="grid max-h-[90vh] grid-rows-[auto_minmax(0,1fr)_auto] sm:max-w-xl"
    data-testid="board-post-dialog"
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
        <Dialog.Title>
          {editing
            ? f.noticeEditTitle
            : kind === "notice"
              ? f.noticeDialogTitle
              : f.proposeDialogTitle}
        </Dialog.Title>
        <Dialog.Description>{f.postDialogDesc}</Dialog.Description>
      </Dialog.Header>

      <Field.FieldGroup class="-mx-1 min-h-0 gap-5 overflow-y-auto px-1 py-2">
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

        <Field.Field data-invalid={titleMissing ? "true" : undefined}>
          <Field.FieldLabel for="bp-title">{f.noticeTitleLabel}</Field.FieldLabel>
          <Input
            id="bp-title"
            bind:value={title}
            aria-invalid={titleMissing}
            data-testid="board-post-title"
          />
          {#if titleMissing}
            <Field.Error>{f.fieldRequired}</Field.Error>
          {/if}
        </Field.Field>

        <Field.Field data-invalid={bodyMissing ? "true" : undefined}>
          <Field.FieldLabel for="bp-body">{f.noticeBodyLabel}</Field.FieldLabel>
          <Textarea
            id="bp-body"
            bind:value={body}
            placeholder={kind === "notice" ? f.noticeBodyPlaceholder : f.proposeBodyPlaceholder}
            rows={5}
            aria-invalid={bodyMissing}
            data-testid="board-post-body"
          />
          {#if bodyMissing}
            <Field.Error>{f.fieldRequired}</Field.Error>
          {/if}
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
        <Button variant="outline" onclick={requestClose}>{f.cancel}</Button>
        <Button type="submit" disabled={saving} data-testid="board-post-submit">
          {saving ? f.saving : editing ? f.save : kind === "notice" ? f.noticeSend : f.proposeSubmit}
        </Button>
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>

{#if confirmDiscard}
  <ConfirmDialog
    testid="board-post-discard"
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
