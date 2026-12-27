<script lang="ts">
  /**
   * ⭐ 章程表单（#1749）—— 白板右上「写章程 / 编辑」开的就是这个。
   *
   * ## 形状（煊 2026-12-24）
   *
   * 三段固定内容块（`## 项目纪律` / `## 项目目录` / `## 分工`）→
   * `charterToMarkdown` 拼成 markdown → `board_create_post`（改版带 `supersedes`）。
   * 打开时从当前章程的 `body` 用 `parseCharter` 解析回来。
   *
   * ⚠️ 一个部门**永远只有一份章程**（core 有校验）—— 所以总是 `supersedes` 当前那份。
   * ⚠️ 认不得的段落（agent / 手写）不再进「其他内容」—— 全部算项目纪律原文；
   *    表单生成的块（项目目录 / 分工）用 `<! 表单生成>` 一行分割标记隔开
   *    （煊 2026-12-25：原样保留取消）。
   *
   * 表单基线（#1788 / #1786）：`<form>` 回车提交（多行 Textarea 仍是换行）、缺必填给
   * `Field.Error` + `aria-invalid`、脏了关前确认、存完 toast。
   */
  import { toast } from "svelte-sonner";
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import * as Select from "$lib/components/ui/select/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import { ipc } from "$lib/ipc";
  import {
    canSaveCharter,
    charterToMarkdown,
    emptyCharterForm,
    parseCharter,
    resolveDuties,
    type BoardPost,
    type CharterForm,
  } from "./model";
  import { boardStore } from "./store.svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import X from "@lucide/svelte/icons/x";

  let {
    sectionId,
    editing = null,
    roster,
    onClose,
  }: {
    sectionId: string;
    /** 编辑哪一份（`null` = 写新章程） */
    editing?: BoardPost | null;
    roster: { id: string; label: string }[];
    onClose: () => void;
  } = $props();

  const f = $derived(t().board);

  function initialState(): CharterForm {
    if (!editing) return emptyCharterForm();
    const parsed = parseCharter(editing.body);
    if (editing.title.trim()) parsed.title = editing.title;
    return { ...parsed, duties: resolveDuties(parsed.duties, roster) };
  }

  /** 打开那一刻的快照 —— 脏检查的基线（关前问不问「放弃？」） */
  const initSnapshot = JSON.stringify(initialState());
  let form = $state<CharterForm>(initialState());
  let saving = $state(false);
  let error = $state("");
  /** 点过一次保存才亮必填错 */
  let submitted = $state(false);
  let confirmDiscard = $state(false);
  /** 本 dialog 自己的 open（`bind:open`）—— 关掉那一下要能把它拉回来（见 requestClose） */
  let open = $state(true);

  const dirty = $derived(JSON.stringify(form) !== initSnapshot);

  /** 除标题外「至少一块内容」（跟 core / canSaveCharter 同一条规矩） */
  const hasContent = $derived(
    form.discipline.trim() !== "" ||
      form.projectPaths.some((p) => p.trim() !== "") ||
      form.duties.some((d) => d.label.trim() !== "" && d.note.trim() !== ""),
  );
  const titleMissing = $derived(submitted && form.title.trim() === "");
  const contentMissing = $derived(submitted && !hasContent);

  function addDuty(): void {
    form.duties = [...form.duties, { agentId: null, label: "", note: "" }];
  }

  function removeDuty(i: number): void {
    form.duties = form.duties.filter((_, k) => k !== i);
  }

  function pickAgent(i: number, id: string): void {
    const hit = roster.find((r) => r.id === id);
    if (!hit) return;
    form.duties = form.duties.map((d, k) =>
      k === i ? { ...d, agentId: hit.id, label: hit.label } : d,
    );
  }

  function setNote(i: number, note: string): void {
    form.duties = form.duties.map((d, k) => (k === i ? { ...d, note } : d));
  }

  /** 选目录 → 追加路径（取消 ⇒ 空数组 ⇒ 不动；不验存在；已在列表里的不重复加）。 */
  async function pickPaths(): Promise<void> {
    try {
      const picked = await ipc.call("pickFolder", { multiple: true });
      if (picked.length === 0) return;
      const next = form.projectPaths.map((p) => p.trim()).filter((p) => p !== "");
      for (const p of picked) if (!next.includes(p)) next.push(p);
      form.projectPaths = next;
    } catch (e) {
      error = f.saveFailed(e instanceof Error ? e.message : String(e));
    }
  }

  function setPath(i: number, value: string): void {
    const next = [...form.projectPaths];
    while (next.length <= i) next.push("");
    next[i] = value;
    form.projectPaths = next;
  }

  function removePath(i: number): void {
    form.projectPaths = form.projectPaths.filter((_, k) => k !== i);
  }

  /** 一条也没有时也渲染一行空输入框（直接打字能写）；行号就是 projectPaths 的下标。 */
  const rows = $derived(form.projectPaths.length > 0 ? form.projectPaths : [""]);

  function requestClose(): void {
    if (dirty) {
      confirmDiscard = true;
      // 关的那一下又拉回来：**底下这个 dialog 留着**（内容不丢），确认框盖在它上面
      open = true;
    } else onClose();
  }

  async function save(): Promise<void> {
    submitted = true;
    if (saving || !canSaveCharter(form)) return;
    saving = true;
    error = "";
    try {
      await boardStore.createPost({
        sectionId,
        kind: "charter",
        title: form.title.trim(),
        body: charterToMarkdown(form),
        supersedes: editing?.id,
      });
      toast.success(f.charterSaved);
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
    data-testid="board-charter-dialog"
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
        <Dialog.Title>{editing ? f.charterDialogEdit : f.charterDialogNew}</Dialog.Title>
        <Dialog.Description>{f.charterHint}</Dialog.Description>
      </Dialog.Header>

      <Field.FieldGroup class="-mx-1 min-h-0 gap-5 overflow-y-auto px-1 py-2">
        <!-- 标题 -->
        <Field.Field data-invalid={titleMissing ? "true" : undefined}>
          <Field.FieldLabel for="bc-title">{f.charterTitleLabel}</Field.FieldLabel>
          <Input
            id="bc-title"
            bind:value={form.title}
            placeholder={f.charterTitleDefault}
            aria-invalid={titleMissing}
          />
          {#if titleMissing}
            <Field.Error>{f.fieldRequired}</Field.Error>
          {/if}
        </Field.Field>

        <!-- 1 · 项目纪律 -->
        <Field.Field>
          <Field.FieldLabel for="bc-discipline">{f.disciplineLabel}</Field.FieldLabel>
          <Textarea
            id="bc-discipline"
            bind:value={form.discipline}
            placeholder={f.disciplinePlaceholder}
            rows={4}
          />
        </Field.Field>

        <!-- 2 · 项目目录（可多个；一行一个路径） -->
        <Field.Field>
          <Field.FieldLabel for="bc-path">{f.projectPathLabel}</Field.FieldLabel>
          <div class="flex flex-col gap-2">
            {#each rows as p, i (i)}
              <div class="flex items-center gap-2">
                <Input
                  id={i === 0 ? "bc-path" : undefined}
                  value={p}
                  oninput={(e) => setPath(i, e.currentTarget.value)}
                  placeholder={f.projectPathPlaceholder}
                  aria-label={i === 0 ? undefined : f.projectPathLabel}
                  class="flex-1"
                />
                {#if form.projectPaths.length > 0}
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    title={f.projectPathRemove}
                    aria-label={f.projectPathRemove}
                    onclick={() => removePath(i)}
                  >
                    <X class="size-3" />
                  </Button>
                {/if}
              </div>
            {/each}
            <div>
              <Button
                variant="outline"
                size="sm"
                onclick={pickPaths}
                data-testid="board-charter-pick-folder">{f.projectPathPick}</Button
              >
            </div>
          </div>
        </Field.Field>

        <!-- 3 · 分工（agent + 描述，可增删改） -->
        <Field.Field>
          <Field.FieldLabel>{f.dutiesLabel}</Field.FieldLabel>
          <div class="flex flex-col gap-2">
            {#each form.duties as d, i (i)}
              <div class="flex items-center gap-2">
                <Select.Root
                  type="single"
                  value={d.agentId ?? (d.label ? "__free__" : undefined)}
                  onValueChange={(v) => v && v !== "__free__" && pickAgent(i, v)}
                >
                  <Select.Trigger class="w-44" aria-label={f.dutyAgent}>
                    <Select.Value>{d.label || f.dutyAgentPlaceholder}</Select.Value>
                  </Select.Trigger>
                  <Select.Content>
                    <Select.Group>
                      {#each roster as r (r.id)}
                        <Select.Item value={r.id}>{r.label}</Select.Item>
                      {/each}
                      {#if d.agentId === null && d.label}
                        <Select.Item value="__free__">{d.label}</Select.Item>
                      {/if}
                    </Select.Group>
                  </Select.Content>
                </Select.Root>
                <Input
                  value={d.note}
                  oninput={(e) => setNote(i, e.currentTarget.value)}
                  placeholder={f.dutyNotePlaceholder}
                  aria-label={f.dutyNote}
                  class="flex-1"
                />
                <Button
                  variant="ghost"
                  size="icon-xs"
                  title={f.dutyRemove}
                  aria-label={f.dutyRemove}
                  onclick={() => removeDuty(i)}
                >
                  <X class="size-3" />
                </Button>
              </div>
            {/each}
            <div>
              <Button
                variant="outline"
                size="sm"
                onclick={addDuty}
                data-testid="board-charter-add-duty">{f.dutiesAdd}</Button
              >
            </div>
          </div>
        </Field.Field>

        {#if contentMissing}
          <Field.Error>{f.charterNeedContent}</Field.Error>
        {/if}
      </Field.FieldGroup>

      {#if error}
        <p class="text-destructive text-sm" role="alert">{error}</p>
      {/if}

      <Dialog.Footer>
        <Button variant="outline" onclick={requestClose}>{f.cancel}</Button>
        <Button type="submit" disabled={saving} data-testid="board-charter-save"
          >{saving ? f.saving : f.save}</Button
        >
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>

{#if confirmDiscard}
  <ConfirmDialog
    testid="board-charter-discard"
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
