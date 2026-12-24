<script lang="ts">
  /**
   * ⭐ propose 详情（#1749）：全文 + 回复（时间正序）+ 回复框 + 拍板（accepted / rejected）。
   *
   * ⚠️ 只有 `propose` 能回帖（V7）—— 这里只有 propose 的详情。
   * ⚠️ `accepted` 必带 `outcome`（`issue:…` / `todo:…` / `charter:…`）；`rejected` 必带理由（V8）。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import { getManagers } from "$lib/managers/managers.svelte";
  import {
    fmtShortTime,
    type BoardPost,
    type PostState,
    type Thread,
  } from "./model";
  import { boardStore } from "./store.svelte";

  let {
    sectionId,
    post,
    onClose,
  }: {
    sectionId: string;
    post: BoardPost;
    onClose: () => void;
  } = $props();

  const f = $derived(t().board);

  let thread = $state<Thread | null>(null);
  let loading = $state(true);
  let error = $state("");

  let replyText = $state("");
  let replying = $state(false);

  let mode = $state<"none" | "accepted" | "rejected">("none");
  let outcome = $state("");
  let reason = $state("");
  let deciding = $state(false);

  const cur = $derived(thread?.post ?? post);
  const replies = $derived(thread?.replies ?? []);
  const isOpen = $derived(cur.state === "open");

  function authorText(p: BoardPost): string {
    if (p.authorKind !== "agent") return "user";
    return `agent:${getManagers().agents.labelOf(p.authorId)}`;
  }

  function stateLabel(s: PostState): string {
    const b = f;
    return s === "open"
      ? b.stateOpen
      : s === "accepted"
        ? b.stateAccepted
        : s === "rejected"
          ? b.stateRejected
          : b.stateWithdrawn;
  }

  function evidenceLabel(e: string | null): string {
    if (e === "verified") return f.evidenceVerified;
    if (e === "inferred") return f.evidenceInferred;
    if (e === "unverified") return f.evidenceUnverified;
    return "";
  }

  async function reload(): Promise<void> {
    try {
      thread = await boardStore.readPost(sectionId, post.id);
      error = "";
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    void reload();
  });

  async function sendReply(): Promise<void> {
    if (replying || !replyText.trim()) return;
    replying = true;
    error = "";
    try {
      await boardStore.reply(sectionId, post.id, replyText.trim());
      replyText = "";
      await reload();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      replying = false;
    }
  }

  async function decide(): Promise<void> {
    if (deciding || mode === "none") return;
    if (mode === "accepted" && !outcome.trim()) return;
    if (mode === "rejected" && !reason.trim()) return;
    deciding = true;
    error = "";
    try {
      await boardStore.decide(
        sectionId,
        post.id,
        mode,
        mode === "accepted" ? { outcome: outcome.trim() } : { reason: reason.trim() },
      );
      mode = "none";
      await reload();
    } catch (e) {
      error = f.saveFailed(e instanceof Error ? e.message : String(e));
    } finally {
      deciding = false;
    }
  }
</script>

<Dialog.Root open={true} onOpenChange={(v) => !v && onClose()}>
  <Dialog.Content
    class="max-h-[90vh] overflow-y-auto sm:max-w-xl"
    data-testid="board-propose-detail"
  >
    <Dialog.Header>
      <Dialog.Title>{cur.title}</Dialog.Title>
      <Dialog.Description>
        {authorText(cur)} · {fmtShortTime(cur.createdAt)} · {stateLabel(cur.state)}
      </Dialog.Description>
    </Dialog.Header>

    <div class="flex flex-col gap-4 py-2">
      {#if cur.body.trim()}
        <MarkdownBody source={cur.body} />
      {/if}

      <div class="text-muted-foreground flex flex-col gap-1 text-sm">
        {#if cur.wish}<div><strong>{f.wish}：</strong>{cur.wish}</div>{/if}
        {#if cur.why}<div><strong>{f.why}：</strong>{cur.why}</div>{/if}
        {#if cur.evidence}
          <div><strong>{f.evidence}：</strong>{evidenceLabel(cur.evidence)}</div>
        {/if}
        {#if cur.scope}<div><strong>{f.scope}：</strong>{cur.scope}</div>{/if}
        {#if cur.ask}<div><strong>{f.ask}：</strong>{cur.ask}</div>{/if}
        {#if cur.cost}<div><strong>{f.cost}：</strong>{cur.cost}</div>{/if}
        {#if cur.refs.length > 0}
          <div><strong>{f.refs}：</strong>{cur.refs.join(" · ")}</div>
        {/if}
        {#if cur.outcome}
          <div><strong>{f.outcomeLabel}：</strong>{cur.outcome}</div>
        {/if}
        {#if cur.decisionReason}
          <div><strong>{f.reasonLabel}：</strong>{cur.decisionReason}</div>
        {/if}
      </div>

      <!-- 回复（时间正序） -->
      <div class="border-t pt-3">
        <h3 class="mb-2 text-sm font-medium">{f.replySend}</h3>
        {#if loading && replies.length === 0}
          <p class="text-muted-foreground text-sm">{f.loading}</p>
        {:else if replies.length === 0}
          <p class="text-muted-foreground text-sm">{f.repliesEmpty}</p>
        {:else}
          <ul class="flex flex-col gap-3">
            {#each replies as r (r.id)}
              <li class="flex flex-col gap-1">
                <span class="text-muted-foreground text-xs">
                  {authorText(r)} · {fmtShortTime(r.createdAt)}
                </span>
                <MarkdownBody source={r.body} />
              </li>
            {/each}
          </ul>
        {/if}

        <div class="mt-3 flex flex-col gap-2">
          <Textarea
            id="bp-reply"
            bind:value={replyText}
            placeholder={f.replyPlaceholder}
            rows={2}
            aria-label={f.replyPlaceholder}
          />
          <div>
            <Button
              size="sm"
              disabled={replying || !replyText.trim()}
              onclick={sendReply}
              data-testid="board-reply-send">{f.replySend}</Button
            >
          </div>
        </div>
      </div>

      <!-- 拍板（只在 open 时） -->
      {#if isOpen}
        <div class="border-t pt-3">
          <div class="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              variant="outline"
              onclick={() => (mode = "accepted")}
              data-testid="board-decide-accept">{f.accept}</Button
            >
            <Button
              size="sm"
              variant="outline"
              onclick={() => (mode = "rejected")}
              data-testid="board-decide-reject">{f.reject}</Button
            >
            {#if mode !== "none"}
              <Button size="sm" variant="ghost" onclick={() => (mode = "none")}>
                {f.cancel}
              </Button>
            {/if}
          </div>

          {#if mode === "accepted"}
            <Field.Field class="mt-3">
              <Field.FieldLabel for="bp-outcome">{f.outcomeLabel}</Field.FieldLabel>
              <Input
                id="bp-outcome"
                bind:value={outcome}
                placeholder={f.outcomePlaceholder}
              />
              <Field.FieldDescription>{f.outcomeHint}</Field.FieldDescription>
              <div>
                <Button
                  size="sm"
                  disabled={deciding || !outcome.trim()}
                  onclick={decide}
                  data-testid="board-decide-confirm-accept">{deciding ? f.saving : f.confirmAccept}</Button
                >
              </div>
            </Field.Field>
          {:else if mode === "rejected"}
            <Field.Field class="mt-3">
              <Field.FieldLabel for="bp-reason">{f.reasonLabel}</Field.FieldLabel>
              <Input
                id="bp-reason"
                bind:value={reason}
                placeholder={f.reasonPlaceholder}
              />
              <div>
                <Button
                  size="sm"
                  disabled={deciding || !reason.trim()}
                  onclick={decide}
                  data-testid="board-decide-confirm-reject">{deciding ? f.saving : f.confirmReject}</Button
                >
              </div>
            </Field.Field>
          {/if}
        </div>
      {/if}

      {#if error}
        <p class="text-destructive text-sm" role="alert">{error}</p>
      {/if}
    </div>
  </Dialog.Content>
</Dialog.Root>
