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
   * ⚠️ 认不得的段落（agent / 手写）进「其他内容」原样展示，保存时原样带回去。
   */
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

  let form = $state<CharterForm>(initialState());
  let saving = $state(false);
  let error = $state("");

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

  /** 选目录 → 只拿路径文本（取消 ⇒ null ⇒ 不动；不验存在）。 */
  async function pickPath(): Promise<void> {
    try {
      const p = await ipc.call("pickFolder", {});
      if (p) form.projectPath = p;
    } catch (e) {
      error = f.saveFailed(e instanceof Error ? e.message : String(e));
    }
  }

  async function save(): Promise<void> {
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
    data-testid="board-charter-dialog"
  >
    <Dialog.Header>
      <Dialog.Title>{editing ? f.charterDialogEdit : f.charterDialogNew}</Dialog.Title>
      <Dialog.Description>{f.charterHint}</Dialog.Description>
    </Dialog.Header>

    <Field.FieldGroup class="min-h-0 gap-5 overflow-y-auto py-2">
      <!-- 标题 -->
      <Field.Field>
        <Field.FieldLabel for="bc-title">{f.charterTitleLabel}</Field.FieldLabel>
        <Input id="bc-title" bind:value={form.title} placeholder={f.charterTitleDefault} />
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

      <!-- 2 · 项目目录 -->
      <Field.Field>
        <Field.FieldLabel for="bc-path">{f.projectPathLabel}</Field.FieldLabel>
        <div class="flex items-center gap-2">
          <Input
            id="bc-path"
            bind:value={form.projectPath}
            placeholder={f.projectPathPlaceholder}
            class="flex-1"
          />
          <Button
            variant="outline"
            onclick={pickPath}
            data-testid="board-charter-pick-folder">{f.projectPathPick}</Button
          >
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
                onclick={() => removeDuty(i)}>✕</Button
              >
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

      <!-- 认不得的段落：只读展示，原样带回去 -->
      {#if form.others}
        <Field.Field>
          <Field.FieldLabel for="bc-others">{f.othersLabel}</Field.FieldLabel>
          <Textarea id="bc-others" value={form.others} readonly rows={3} />
          <Field.FieldDescription>{f.othersHint}</Field.FieldDescription>
        </Field.Field>
      {/if}
    </Field.FieldGroup>

    {#if error}
      <p class="text-destructive text-sm" role="alert">{error}</p>
    {/if}

    <Dialog.Footer>
      <Button variant="outline" onclick={onClose}>{f.cancel}</Button>
      <Button
        disabled={saving || !canSaveCharter(form)}
        onclick={save}
        data-testid="board-charter-save">{saving ? f.saving : f.save}</Button
      >
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
