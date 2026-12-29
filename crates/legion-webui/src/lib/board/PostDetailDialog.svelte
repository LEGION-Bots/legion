<script lang="ts">
  /**
   * ⭐ 帖详情 —— 标准 dialog 壳 + 待办抽屉同款输入框。
   *
   * ⚠️ 公告也走这一份（煊 2026-12-29：「让公告也跟帖子一样可以点击打开看回复，走相同规则」）：
   *    公告能看 + 能回（core `read_post` / `reply` 对顶层帖一视同仁），但**不能拍板** ——
   *    拍板入口全看 `canDecide(cur)`（只 propose 且 state=open）。
   *
   * 版式（煊 2026-12-24）：
   *
   * ```
   * Dialog.Content  grid-rows-[auto_minmax(0,1fr)_auto] max-h-[90vh]
   *   Dialog.Header   固定（标题 + 作者·时间·状态）
   *   中间楼层         flex-1 min-h-0 overflow-y-auto（正文 + 回复列表）
   *   Dialog.Footer   分色固定底栏 = 输入框（InputGroup + MarkdownInput；**只有回帖用它**，
   *                   壳同聊天 / 待办抽屉：`.composer-shell` + `focusRing="host"`）
   *                   toolbar：类型 Select（回复 / 采纳 / 驳回 / 撤回）+ 发送
   * ```
   *
   * ⭐ 拍板（采纳 / 驳回 / 撤回）落成一条**普通回复**（`[采纳]…` / `[驳回]…` / `[撤回]…`）——
   * 由 core 在拍板的同一事务里写；正文里不再有 outcome / 理由两行字段。
   *
   * ⭐ 2026-12-27 贴吧化（F2）：wish / why / evidence / scope / ask / cost / refs 的
   * 展示去掉了 —— 帖只剩正文，状态 `state` 只是一个纯标记（拍板按钮 / 回复流照旧）。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as Select from "$lib/components/ui/select/index.js";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import MarkdownInput, { type MarkdownInputApi } from "$lib/components/MarkdownInput.svelte";
  import { getManagers } from "$lib/managers/managers.svelte";
  import { canDecide, fmtShortTime, proposeTone, type BoardPost, type PostState, type Thread } from "./model";
  import { boardStore } from "./store.svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";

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
  let composerApi: MarkdownInputApi | null = $state(null);
  /** 关前确认「放弃未保存的修改？」（#1786）—— 输入框里有草稿才算脏 */
  let confirmDiscard = $state(false);
  /** 本 dialog 自己的 open（`bind:open`）—— 关掉那一下要能把它拉回来（见 requestClose） */
  let open = $state(true);

  const cur = $derived(thread?.post ?? post);
  const replies = $derived(thread?.replies ?? []);
  /**
   * 待拍板的**普通帖**（#1783）—— 判据抽在 `model.canDecide`（纯函数，有单测）：
   * ⚠️ 要管 kind：公告 / 章程的 `state` 恒为 `open`，不该露拍板入口。
   */
  const isOpen = $derived(canDecide(cur));
  /**
   * 头部那行的「状态」段：propose 显示拍板态（待拍板 / 已采纳 …）；
   * 公告这类**没有拍板这一说**的顶层帖（`state` 恒 `open`）显示它是什么 ——
   * 别把「待拍板」安在公告头上（公告也能点开看回复后，详情 dialog 是同一份）。
   */
  const stateOrKind = $derived(
    cur.kind === "propose"
      ? stateLabel(cur.state)
      : cur.kind === "notice"
        ? f.postKindNotice
        : f.charterHeading,
  );
  /** 已拍板的 propose 只能继续回复 —— 类型选择只在待拍板时出现 */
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

  function kindLabel(k: ComposerKind): string {
    return k === "reply"
      ? f.replySend
      : k === "accepted"
        ? f.accept
        : k === "rejected"
          ? f.reject
          : f.withdraw;
  }

  /** 拍板标签（回复前缀）—— 跟界面语言走（i18n），不写死在 core 里。 */
  function kindTag(k: Exclude<ComposerKind, "reply">): string {
    return k === "accepted" ? f.accept : k === "rejected" ? f.reject : f.withdraw;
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

  /**
   * 详情头部那颗「采纳」（#1783）：不用写说明，直接拍（`[采纳]` 一条回复）——
   * 想带说明就还是走 composer（选「采纳」再写）——两路都落 `boardStore.decide`。
   */
  async function acceptNow(): Promise<void> {
    if (busy) return;
    busy = true;
    error = "";
    try {
      await boardStore.decide(sectionId, post.id, "accepted", kindTag("accepted"), {});
      await reload();
    } catch (e) {
      error = f.saveFailed(e instanceof Error ? e.message : String(e));
    } finally {
      busy = false;
    }
  }

  /** 头部那颗「驳回」：驳回必须有理由 → 把 composer 切到驳回模式并聚焦，理由写在那边 */
  function startReject(): void {
    kind = "rejected";
    composerApi?.focus();
  }

  /** 关之前：输入框里有草稿就先问一句，空的直接关 */
  function requestClose(): void {
    if (text.trim() !== "") {
      confirmDiscard = true;
      open = true;
    } else onClose();
  }

  /** 真正的提交（正文来自 MarkdownInput 的 onsubmit）。 */
  async function send(md: string): Promise<void> {
    const trimmed = md.trim();
    if (busy) return;
    if (effectiveKind === "reply" && trimmed === "") return;
    if (effectiveKind === "rejected" && trimmed === "") return;
    busy = true;
    error = "";
    try {
      if (effectiveKind === "reply") {
        await boardStore.reply(sectionId, post.id, trimmed);
      } else {
        const extra: { outcome?: string; reason?: string } = {};
        if (effectiveKind === "accepted" && trimmed) extra.outcome = trimmed;
        if (effectiveKind === "rejected") extra.reason = trimmed;
        if (effectiveKind === "withdrawn" && trimmed) extra.reason = trimmed;
        await boardStore.decide(sectionId, post.id, effectiveKind, kindTag(effectiveKind), extra);
      }
      text = "";
      kind = "reply";
      composerApi?.clear();
      await reload();
    } catch (e) {
      error = f.saveFailed(e instanceof Error ? e.message : String(e));
    } finally {
      busy = false;
    }
  }
</script>

{#snippet composerTools(_args: { submit: () => void; pickFiles: () => void; hasContent: boolean })}
  <div class="flex items-center gap-2">
    {#if isOpen}
      <Select.Root
        type="single"
        value={kind}
        onValueChange={(v) => v && (kind = v as ComposerKind)}
      >
        <Select.Trigger class="w-28" aria-label={f.replyTypeLabel} data-testid="board-composer-kind">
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
    <Button
      size="sm"
      disabled={!canSubmit}
      onclick={() => void send(text)}
      data-testid="board-composer-send"
    >
      {busy ? f.saving : actionLabel}
    </Button>
  </div>
{/snippet}

<Dialog.Root bind:open onOpenChange={(v) => !v && requestClose()}>
  <Dialog.Content
    class="grid max-h-[90vh] grid-rows-[auto_minmax(0,1fr)_auto] sm:max-w-xl"
    data-testid="board-post-detail"
  >
    <Dialog.Header>
      <div class="flex items-start gap-2 pr-8">
        <Dialog.Title class="min-w-0 flex-1">{cur.title}</Dialog.Title>
        {#if isOpen}
          <div class="flex shrink-0 items-center gap-1.5">
            <Button
              size="sm"
              disabled={busy}
              onclick={() => void acceptNow()}
              data-testid="board-detail-accept">{f.accept}</Button
            >
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onclick={startReject}
              data-testid="board-detail-reject">{f.reject}</Button
            >
          </div>
        {/if}
      </div>
      <Dialog.Description>
        {authorText(cur)} · {fmtShortTime(cur.createdAt)} · {stateOrKind}
      </Dialog.Description>
    </Dialog.Header>

    <!-- 可滚的楼层：正文 + 回复列表（输入框不在这一层，钉在 Footer） -->
    <div class="flex min-h-0 flex-col gap-4 overflow-y-auto py-2" data-testid="board-detail-scroll">
      {#if cur.body.trim()}
        <MarkdownBody source={cur.body} class="max-w-[65ch]" />
      {/if}

      <!-- 回复（时间正序；拍板也落成一条普通回复在这里） -->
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
                <MarkdownBody source={r.body} class="max-w-[65ch]" />
              </li>
            {/each}
          </ul>
        {/if}
      </div>

      {#if error}
        <p class="text-destructive text-sm" role="alert">{error}</p>
      {/if}
    </div>

    <!-- 分色底栏（固定）：输入框 + 类型 Select + 发送 -->
    <Dialog.Footer class="flex-col items-stretch gap-2 sm:flex-col sm:justify-start">
      {#if effectiveKind === "accepted"}
        <p class="text-muted-foreground text-xs">{f.outcomeHint}</p>
      {/if}
      <!-- 壳 = shadcn InputGroup.Root + `.composer-shell`（跟聊天 / 待办抽屉同一套）：
           focus 环画在壳这一层（`focusRing="host"` + `.composer-shell`），不画在里层 `.lg-md` 上
           —— 否则就是「框里套框」（煊 2026-12-24 报的 outline 怪样子）。 -->
      <InputGroup.Root
        class="h-auto rounded-xl px-3 py-2 composer-shell has-disabled:opacity-100"
        data-resize-edge
      >
        <MarkdownInput
          placeholder={placeholder}
          mode="rich"
          variant="note"
          layout="stack"
          submitMode="cmd-enter"
          toolbar={composerTools}
          toolbarWrap
          resizable
          focusRing="host"
          onchange={(md) => (text = md)}
          onsubmit={(md) => void send(md)}
          onapi={(a) => (composerApi = a)}
        />
      </InputGroup.Root>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>

{#if confirmDiscard}
  <ConfirmDialog
    testid="board-post-detail-discard"
    title={f.discardTitle}
    body={f.discardBody}
    confirmLabel={f.discardConfirm}
    cancelLabel={f.discardKeep}
    onCancel={() => (confirmDiscard = false)}
    onConfirm={() => {
      confirmDiscard = false;
      composerApi?.clear();
      text = "";
      onClose();
    }}
  />
{/if}
