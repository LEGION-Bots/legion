<script lang="ts">
  /**
   * ⭐ propose 详情（#1749 / P4）：全文 + 回复（时间正序）+ 底部一体输入区。
   *
   * 一块输入框 + 一个「类型」Select（回复 / 采纳 / 拒绝 / 撤回）+ 右下角按钮：
   * - 回复：正文必填；@ 成员会叫醒他
   * - 采纳：`outcome` 自由文本，可空；core 自动建一条 pending 待办，空则系统写 `todo:<新待办 id>`
   * - 拒绝：理由必填
   * - 撤回：原因可空
   *
   * ⚠️ 只有 `propose` 能回帖（V7）—— 这里只有 propose 的详情。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Select from "$lib/components/ui/select/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Textarea } from "$lib/components/ui/textarea/index.js";
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import { getManagers } from "$lib/managers/managers.svelte";
  import { fmtShortTime, type BoardPost, type PostState, type Thread } from "./model";
  import { boardStore } from "./store.svelte";

  type ComposerKind = "reply" | "accepted" | "rejected" | "withdrawn";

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

  let text = $state("");
  let kind = $state<ComposerKind>("reply");
  let busy = $state(false);

  const cur = $derived(thread?.post ?? post);
  const replies = $derived(thread?.replies ?? []);
  const isOpen = $derived(cur.state === "open");
  /** 已拍板的 propose 只能继续回复 —— 类型选择只在 open 时出现 */
  const effectiveKind = $derived<ComposerKind>(isOpen ? kind : "reply");

  const placeholder = $derived(
    effectiveKind === "reply"
      ? f.replyPlaceholder
      : effectiveKind === "accepted"
        ? f.outcomePlaceholder
        : effectiveKind === "rejected"
          ? f.reasonPlaceholder
          : f.withdrawPlaceholder,
  );

  const actionLabel = $derived(
    effectiveKind === "reply"
      ? f.replySend
      : effectiveKind === "accepted"
        ? f.accept
        : effectiveKind === "rejected"
          ? f.reject
          : f.withdraw,
  );

  const canSubmit = $derived(
    !busy &&
      (effectiveKind === "reply"
        ? text.trim() !== ""
        : effectiveKind === "rejected"
          ? text.trim() !== ""
          : true),
  );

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

  function kindLabel(k: ComposerKind): string {
    return k === "reply"
      ? f.replySend
      : k === "accepted"
        ? f.accept
        : k === "rejected"
          ? f.reject
          : f.withdraw;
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

  async function submit(): Promise<void> {
    if (!canSubmit) return;
    busy = true;
    error = "";
    const trimmed = text.trim();
    try {
      if (effectiveKind === "reply") {
        await boardStore.reply(sectionId, post.id, trimmed);
      } else {
        const extra: { outcome?: string; reason?: string } = {};
        if (effectiveKind === "accepted" && trimmed) extra.outcome = trimmed;
        if (effectiveKind === "rejected") extra.reason = trimmed;
        if (effectiveKind === "withdrawn" && trimmed) extra.reason = trimmed;
        await boardStore.decide(sectionId, post.id, effectiveKind, extra);
      }
      text = "";
      kind = "reply";
      await reload();
    } catch (e) {
      error = f.saveFailed(e instanceof Error ? e.message : String(e));
    } finally {
      busy = false;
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
      </div>

      <!-- 一体输入区：文本框 + 类型 Select + 右下角按钮 -->
      <div class="flex flex-col gap-2 border-t pt-3">
        <Textarea
          id="bp-composer"
          bind:value={text}
          placeholder={placeholder}
          rows={3}
          aria-label={placeholder}
          data-testid="board-composer-text"
        />
        {#if effectiveKind === "accepted"}
          <p class="text-muted-foreground text-xs">{f.outcomeHint}</p>
        {/if}
        <div class="flex items-center justify-end gap-2">
          {#if isOpen}
            <Select.Root
              type="single"
              value={kind}
              onValueChange={(v) => v && (kind = v as ComposerKind)}
            >
              <Select.Trigger class="w-32" aria-label={f.replyTypeLabel}>
                {kindLabel(kind)}
              </Select.Trigger>
              <Select.Content>
                <Select.Group>
                  <Select.Item value="reply">{f.replySend}</Select.Item>
                  <Select.Item value="accepted">{f.accept}</Select.Item>
                  <Select.Item value="rejected">{f.reject}</Select.Item>
                  <Select.Item value="withdrawn">{f.withdraw}</Select.Item>
                </Select.Group>
              </Select.Content>
            </Select.Root>
          {/if}
          <Button size="sm" disabled={!canSubmit} onclick={submit} data-testid="board-composer-send">
            {busy ? f.saving : actionLabel}
          </Button>
        </div>
      </div>

      {#if error}
        <p class="text-destructive text-sm" role="alert">{error}</p>
      {/if}
    </div>
  </Dialog.Content>
</Dialog.Root>
