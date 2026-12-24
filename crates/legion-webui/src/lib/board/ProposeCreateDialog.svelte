<script lang="ts">
  /**
   * ⭐ 提提议（P5）—— 提议区标题行右边「提提议」打开（人类也能提 propose）。
   *
   * 字段（core 校验：title / body / wish / why 必填；用户发不必填 evidence）：
   * 标题、正文（MarkdownInput）、我希望、依据，其余可选（证据 / 影响谁 / 请谁拍板 / 代价 / 引用）。
   */
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import * as Select from "$lib/components/ui/select/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import MarkdownInput from "$lib/components/MarkdownInput.svelte";
  import type { Evidence } from "./model";
  import { boardStore } from "./store.svelte";

  let {
    sectionId,
    onClose,
  }: {
    sectionId: string;
    onClose: () => void;
  } = $props();

  const f = $derived(t().board);
  const NONE = "__none__";

  let title = $state("");
  let body = $state("");
  let wish = $state("");
  let why = $state("");
  let evidence = $state<Evidence | null>(null);
  let scope = $state("");
  let ask = $state("");
  let cost = $state("");
  let refs = $state("");
  let saving = $state(false);
  let error = $state("");

  const canSubmit = $derived(
    title.trim() !== "" && body.trim() !== "" && wish.trim() !== "" && why.trim() !== "",
  );

  function evidenceLabel(e: Evidence | null): string {
    if (e === "verified") return f.evidenceVerified;
    if (e === "inferred") return f.evidenceInferred;
    if (e === "unverified") return f.evidenceUnverified;
    return f.evidenceNone;
  }

  async function submit(): Promise<void> {
    if (saving || !canSubmit) return;
    saving = true;
    error = "";
    try {
      await boardStore.createPost({
        sectionId,
        kind: "propose",
        title: title.trim(),
        body: body.trim(),
        wish: wish.trim(),
        why: why.trim(),
        evidence: evidence ?? undefined,
        scope: scope.trim() || undefined,
        ask: ask.trim() || undefined,
        cost: cost.trim() || undefined,
        refs: refs
          .split(/[\s,，]+/)
          .map((s) => s.trim())
          .filter((s) => s !== ""),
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
    data-testid="board-propose-new"
  >
    <Dialog.Header>
      <Dialog.Title>{f.proposeDialogTitle}</Dialog.Title>
    </Dialog.Header>

    <Field.FieldGroup class="min-h-0 gap-5 overflow-y-auto py-2">
      <Field.Field>
        <Field.FieldLabel for="bp-title">{f.noticeTitleLabel}</Field.FieldLabel>
        <InputGroup.Root>
          <InputGroup.Input id="bp-title" bind:value={title} />
        </InputGroup.Root>
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bp-body">{f.noticeBodyLabel}</Field.FieldLabel>
        <div class="border-input rounded-lg border" data-testid="board-propose-body">
          <MarkdownInput
            placeholder={f.proposeBodyPlaceholder}
            mode="rich"
            variant="note"
            layout="stack"
            submitMode="cmd-enter"
            onchange={(md) => (body = md)}
            onsubmit={(md) => {
              body = md;
              void submit();
            }}
          />
        </div>
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bp-wish">{f.wish}</Field.FieldLabel>
        <InputGroup.Root>
          <InputGroup.Input id="bp-wish" bind:value={wish} />
        </InputGroup.Root>
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bp-why">{f.why}</Field.FieldLabel>
        <InputGroup.Root>
          <InputGroup.Input id="bp-why" bind:value={why} />
        </InputGroup.Root>
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bp-evidence">{f.evidence}（{f.optional}）</Field.FieldLabel>
        <Select.Root
          type="single"
          value={evidence ?? NONE}
          onValueChange={(v) => (evidence = v === NONE || !v ? null : (v as Evidence))}
        >
          <Select.Trigger id="bp-evidence">{evidenceLabel(evidence)}</Select.Trigger>
          <Select.Content>
            <Select.Group>
              <Select.Item value={NONE}>{f.evidenceNone}</Select.Item>
              <Select.Item value="verified">{f.evidenceVerified}</Select.Item>
              <Select.Item value="inferred">{f.evidenceInferred}</Select.Item>
              <Select.Item value="unverified">{f.evidenceUnverified}</Select.Item>
            </Select.Group>
          </Select.Content>
        </Select.Root>
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bp-scope">{f.scope}（{f.optional}）</Field.FieldLabel>
        <InputGroup.Root>
          <InputGroup.Input id="bp-scope" bind:value={scope} />
        </InputGroup.Root>
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bp-ask">{f.ask}（{f.optional}）</Field.FieldLabel>
        <InputGroup.Root>
          <InputGroup.Input id="bp-ask" bind:value={ask} placeholder={f.proposeAskPlaceholder} />
        </InputGroup.Root>
        <Field.FieldDescription>{f.proposeAskHint}</Field.FieldDescription>
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bp-cost">{f.cost}（{f.optional}）</Field.FieldLabel>
        <InputGroup.Root>
          <InputGroup.Input id="bp-cost" bind:value={cost} />
        </InputGroup.Root>
      </Field.Field>

      <Field.Field>
        <Field.FieldLabel for="bp-refs">{f.refs}（{f.optional}）</Field.FieldLabel>
        <InputGroup.Root>
          <InputGroup.Input id="bp-refs" bind:value={refs} placeholder={f.proposeRefsPlaceholder} />
        </InputGroup.Root>
      </Field.Field>
    </Field.FieldGroup>

    {#if error}
      <p class="text-destructive text-sm" role="alert">{error}</p>
    {/if}

    <Dialog.Footer>
      <Button variant="outline" onclick={onClose}>{f.cancel}</Button>
      <Button
        disabled={saving || !canSubmit}
        onclick={submit}
        data-testid="board-propose-submit">{saving ? f.saving : f.proposeSubmit}</Button
      >
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
