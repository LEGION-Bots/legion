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
   * - 正文里打 `@` 弹候选列表（本部门成员 + `@all`）—— 判据在 `./mention.ts`；
   *   插入的是**成员 id**（后端只认 id，写昵称不会叫醒谁）。
   */
  import { toast } from "svelte-sonner";
  import { tick, untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import AgentAvatar from "$lib/components/AgentAvatar.svelte";
  import { Users } from "@lucide/svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import * as Select from "$lib/components/ui/select/index.js";
  import { Command, CommandItem, CommandList } from "$lib/components/ui/command/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import * as Popover from "$lib/components/ui/popover/index.js";
  import { Calendar } from "$lib/components/ui/calendar/index.js";
  import CalendarIcon from "@lucide/svelte/icons/calendar";
  import X from "@lucide/svelte/icons/x";
  import { CalendarDate, DateFormatter, getLocalTimeZone, parseDate } from "@internationalized/date";
  import type { BoardPost, RosterEntry } from "./model";
  import { applyMention, mentionCandidates, mentionSpanAt, type MentionSpan } from "./mention";
  import { boardStore } from "./store.svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";

  type NewKind = "propose" | "notice";

  let {
    sectionId,
    initialKind = "propose",
    editing = null,
    /** 本部门成员（顺序同 `section.members`）—— `@` 候选只列他们 */
    members = [],
    onClose,
  }: {
    sectionId: string;
    initialKind?: NewKind;
    editing?: BoardPost | null;
    members?: RosterEntry[];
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

  // ── 正文 `@` 候选（本部门成员 + all）────────────────────────────────────
  // 判据（`@` 在哪算触发 / 怎么过滤 / 怎么替换）全在 `./mention.ts`（纯函数、有单测）；
  // 这里只管 DOM 事件：焦点一直在 textarea 里，键盘事件由它自己接（同 `ui/command` README 的 A1）。
  let bodyEl: HTMLTextAreaElement | null = $state(null);
  /** 光标处那次 `@…` 的区间；`null` = 当前不在补全里 */
  let mentionSpan = $state<MentionSpan | null>(null);
  /** 键盘高亮下标（越界时按 `activeMention` 收窄） */
  let mentionIndex = $state(0);
  /** `Esc` 关掉之后同一段 `@…` 不再弹回来（记被关掉那个 `@` 的位置；离开这段就清零） */
  let dismissedAt = $state<number | null>(null);
  const mentionList = $derived(
    mentionSpan ? mentionCandidates(members, mentionSpan.query, f.mentionAll) : [],
  );
  const mentionOpen = $derived(mentionList.length > 0);
  const activeMention = $derived(mentionOpen ? Math.min(mentionIndex, mentionList.length - 1) : 0);

  /** 从 textarea 的当前值 + 光标位置同步候选（输入 / 点击 / 方向键松手都走它） */
  function syncMention(): void {
    const el = bodyEl;
    if (!el) {
      mentionSpan = null;
      return;
    }
    // 有选区（拖选了一段字）时不弹 —— 那不是 `@` 补全的上下文
    if (el.selectionStart !== el.selectionEnd) {
      mentionSpan = null;
      return;
    }
    const span = mentionSpanAt(el.value, el.selectionStart ?? 0);
    if (!span) {
      mentionSpan = null;
      dismissedAt = null;
      return;
    }
    if (dismissedAt === span.start) {
      mentionSpan = null;
      return;
    }
    // 换了另一段 `@`（或 query 变了）→ 高亮回到第一条；同一段继续打字不重置
    if (!mentionSpan || mentionSpan.start !== span.start || mentionSpan.query !== span.query) {
      mentionIndex = 0;
    }
    mentionSpan = mentionCandidates(members, span.query, f.mentionAll).length > 0 ? span : null;
  }

  /** 选中一条：把 `@query` 换成 `@<id>`，光标落到后面 */
  function pickMention(i: number): void {
    const el = bodyEl;
    const span = mentionSpan;
    const c = mentionList[i];
    if (!el || !span || !c) return;
    const out = applyMention(el.value, span, c.id);
    body = out.text;
    mentionSpan = null;
    // ⚠️ 后面紧跟中文 / 标点时不会补空格 ⇒ 光标就停在 `@id` 里，
    //    keyup 的 syncMention 会把它当一次新的 `@` 补全又弹回来 ——
    //    把这段标成已关（同 Esc 的判据），要再弹得挪到别的 `@`
    dismissedAt = span.start;
    mentionIndex = 0;
    // 等这次值刷进 DOM 再把光标放回去（不然会被 bind:value 的写回盖掉）
    void tick().then(() => {
      if (!bodyEl) return;
      bodyEl.focus();
      bodyEl.setSelectionRange(out.caret, out.caret);
    });
  }

  function onBodyKeydown(e: KeyboardEvent): void {
    // 中文输入法组字中的 Enter / 方向键是输入法的，不是「选人」也不是「换行」
    if (e.isComposing) return;
    if (!mentionOpen) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const n = mentionList.length;
      mentionIndex = (activeMention + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
      return;
    }
    if (e.key === "Enter" || e.key === "Tab") {
      e.preventDefault();
      e.stopPropagation();
      pickMention(activeMention);
      return;
    }
    if (e.key === "Escape") {
      // 只收起候选，别让 dialog 跟着关
      e.preventDefault();
      e.stopPropagation();
      dismissedAt = mentionSpan?.start ?? null;
      mentionSpan = null;
    }
  }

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
            bind:ref={bodyEl}
            bind:value={body}
            placeholder={kind === "notice" ? f.noticeBodyPlaceholder : f.proposeBodyPlaceholder}
            rows={5}
            aria-invalid={bodyMissing}
            data-testid="board-post-body"
            oninput={syncMention}
            onkeyup={syncMention}
            onkeydown={onBodyKeydown}
            onclick={syncMention}
            onblur={() => (mentionSpan = null)}
          />
          {#if mentionOpen}
            <Command data-testid="board-mention-list">
              <CommandList aria-label={f.mentionListLabel} class="max-h-48">
                {#each mentionList as c, i (c.kind + ":" + c.id)}
                  <CommandItem
                    selected={i === activeMention}
                    onselect={() => pickMention(i)}
                    data-testid={`board-mention-${c.id}`}
                  >
                    {#if c.kind === "member"}
                      <AgentAvatar
                        avatar={c.avatarSpec ?? null}
                        fallback={c.avatar ?? c.label.slice(0, 1)}
                        size={24}
                      />
                    {:else}
                      <Users class="text-muted-foreground size-4 shrink-0" />
                    {/if}
                    <span class="min-w-0 flex-1 truncate">{c.label}</span>
                    <span class="text-muted-foreground shrink-0 font-mono text-xs">@{c.id}</span>
                  </CommandItem>
                {/each}
              </CommandList>
            </Command>
          {/if}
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
