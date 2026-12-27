<script lang="ts">
  /**
   * **工具调用详情抽屉**。
   *
   * 判据（同 `TodoDrawer`）：**一条的详情是「局部」，不是「一部分布局」**
   * ⇒ 盖子，不是柱子。Esc / 遮罩 / ✕ 三种都能关。
   *
   * ## ⚠️ 两级返回：列表给摘要，这里给全文
   *
   * `agentGetToolCalls` 给 `argsPreview`（摘要 + `argsSize` 让你知道丢了多少），
   * `agentGetToolCall` 才给 `arguments` 全文。
   *
   * 判据：一个 agent 攒几千条记录之后，一次 IPC 传所有参数全文会卡。
   *
   * ## ⚠️ 结果正文：三种「没有」不是一回事（#387）
   *
   * 这个抽屉以前的文案是「结果 N B —— 内容没有落库」，而那是**三件事被拧成了一句**：
   *
   * | 真相 | 该说的话 |
   * |---|---|
   * | 轮次还在跑，`chat_message` 还没写 | 「这一轮还没写完」 |
   * | 轮次收尾了，正文却不在 | 「结果丢了」 |
   * | 有正文，只是很大 | 给头 ± 尾，并说清掐掉了多少 |
   *
   * 实测（2026-11-24 真库）：「无正文」238 条里 **232 条是第一类**（还没写），
   * **6 条**是真丢。所以那句旧文案把极大概率的情况说错了，
   * 而它描述的那种情况才是少数。
   *
   * 区分逻辑全在 `./result-view.ts`（纯函数，`result-view.test.ts` 守住）。
   *
   * ## 壳走 shadcn Sheet（#1807）
   *
   * 自绘的 `.tw-scrim` / `.tw-drawer` / `modalTrap` 换成 `Sheet`。
   */
  import { ipc } from "$lib/ipc";
  import type { ToolCallDetail } from "$lib/ipc/contract";
  import { t } from "$lib/i18n/index.svelte";
  import { cn } from "$lib/utils.js";
  import { fmtDuration, localTime, SLOW_MS } from "./date";
  import { presentResult } from "./result-view";
  import * as Sheet from "$lib/components/ui/sheet/index.js";
  import { Skeleton } from "$lib/components/ui/skeleton/index.js";

  let { agentId, seq, onClose }: {
    agentId: string;
    seq: number;
    onClose: () => void;
  } = $props();

  /** `Sheet.Root` 恒开：父组件用 `{#if openedToolSeq !== null}` 挂载，关 = 卸载。 */
  let open = $state(true);

  let detail = $state<ToolCallDetail | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);

  $effect(() => {
    let alive = true;
    loading = true;
    error = null;
    ipc
      .call("agentGetToolCall", { agentId, seq })
      .then((d) => {
        if (!alive) return;
        detail = d;
      })
      .catch((e) => {
        if (!alive) return;
        error = String(e);
      })
      .finally(() => {
        if (alive) loading = false;
      });
    return () => {
      alive = false;
    };
  });

  /** 结果三态：成功绿 / 失败红 / 没结果灰（⚠️「没结果」不是失败） */
  const okText = $derived(
    detail?.ok === true
      ? "text-[color:var(--ok)]"
      : detail?.ok === false
        ? "text-destructive"
        : "text-muted-foreground",
  );

  /** 等宽代码块（参数全文 / 结果正文 / 失败原因）共用一份 */
  const codeCls =
    "bg-muted border-border max-h-[260px] overflow-y-auto rounded-md border p-3 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words";
</script>

<Sheet.Root bind:open onOpenChange={(v) => !v && onClose()}>
  <Sheet.Content
    side="right"
    class="data-[side=right]:w-[78%] data-[side=right]:sm:max-w-[608px] gap-0"
    data-testid="tool-drawer"
  >
    <Sheet.Header class="border-border flex-row flex-wrap items-center gap-2 border-b px-3 py-2.5 pr-12">
      {#if detail}
        <Sheet.Title class="font-mono" data-tool={detail.name}>{detail.name}</Sheet.Title>
        <span class="text-muted-foreground font-mono text-xs">{localTime(detail.startedAt)}</span>
      {:else}
        <Sheet.Title>{t().records.toolDetail}</Sheet.Title>
      {/if}
    </Sheet.Header>

    <div class="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto p-3 overscroll-contain">
      {#if error}
        <p class="text-destructive p-5 text-center text-xs">
          {t().records.loadFailed}{error}
        </p>
      {:else if loading}
        <div class="flex flex-col gap-3">
          <Skeleton class="h-24 w-full" />
          <Skeleton class="h-6 w-32" />
          <Skeleton class="h-20 w-full" />
        </div>
      {:else if detail}
        <dl class="grid grid-cols-[84px_1fr] gap-x-3 gap-y-2 text-xs">
          <dt class="text-muted-foreground">{t().records.resultLabel}</dt>
          <dd class={cn("font-mono break-all", okText)} data-ok={detail.ok === true ? "1" : detail.ok === false ? "0" : "n"}>
            {#if detail.ok === true}
              {t().records.succeeded}
            {:else if detail.ok === false}
              {t().records.failed}
            {:else}
              <!-- ⚠️ 「没结果」不是失败 —— 它是「请求了但没回来」 -->
              {t().records.pending}
            {/if}
          </dd>
          <dt class="text-muted-foreground">{t().records.elapsed}</dt>
          <dd
            class={cn(
              "font-mono",
              (detail.elapsedMs ?? 0) >= SLOW_MS && "text-primary",
            )}
          >
            {fmtDuration(detail.elapsedMs)}
          </dd>
          <dt class="text-muted-foreground">{t().records.resultSize}</dt>
          <dd class="font-mono">{detail.resultSize === undefined ? "—" : `${detail.resultSize} B`}</dd>
          <dt class="text-muted-foreground">seq</dt>
          <dd class="font-mono">{detail.seq}</dd>
          <dt class="text-muted-foreground">turn</dt>
          <dd class="font-mono break-all">{detail.turnId} · iter {detail.iter}</dd>
          <dt class="text-muted-foreground">call id</dt>
          <dd class="font-mono break-all">{detail.callId}</dd>
        </dl>

        <p class="text-muted-foreground mt-2 text-xs font-semibold">{t().records.argsFull}</p>
        <pre class={codeCls}>{detail.arguments}</pre>

        <!--
          ⚠️ A5：最该看原因的地方（详情）以前反而没画 ——
          列表上有红字（RecordsDialog 的 .rd-detail），点进来就没了。
          只在 detail 有值时才出现：36～37 条里才有，成功时不占空间。
        -->
        {#if detail.detail}
          <p class="text-destructive text-xs font-semibold">{t().records.failReason}</p>
          <pre class={cn(codeCls, "text-destructive border-destructive/30 bg-destructive/10")}
            >{detail.detail}</pre
          >
        {/if}

        {@const rv = presentResult({
          result: detail.result,
          turnEnded: detail.turnEnded,
          declaredBytes: detail.resultSize,
        })}

        <p class="text-muted-foreground mt-2 text-xs font-semibold">{t().records.resultField}</p>
        {#if rv.kind === "unfinished"}
          <p class="text-muted-foreground text-xs leading-relaxed">{t().records.resultUnfinished}</p>
        {:else if rv.kind === "lost"}
          <p class="text-destructive text-xs leading-relaxed">
            {rv.declaredBytes === undefined
              ? t().records.resultLost
              : t().records.resultLostSized.replace("{n}", String(rv.declaredBytes))}
          </p>
        {:else}
          {#if rv.writeTruncated}
            <p class="text-primary text-xs leading-relaxed">{t().records.resultWriteTruncated}</p>
            {#if rv.filePath}
              <p class="text-muted-foreground font-mono text-xs break-all">
                {t().records.resultFileHint.replace("{p}", rv.filePath)}
              </p>
            {/if}
          {/if}

          {#if rv.kind === "whole"}
            <!-- A1：默认全显示，不加展开/收起 -->
            <pre class={codeCls}>{rv.text}</pre>
          {:else}
            <!-- A2：头 ± 尾；A3：中间那句必须说清掉了多少 -->
            <pre class={codeCls}>{rv.head}</pre>
            <p class="text-muted-foreground text-center font-mono text-xs select-none">
              {t().records.resultFolded
                .replace("{n}", String(rv.omittedBytes))
                .replace("{total}", String(rv.bytes))}
            </p>
            <pre class={codeCls}>{rv.tail}</pre>
          {/if}
        {/if}
      {/if}
    </div>
  </Sheet.Content>
</Sheet.Root>
