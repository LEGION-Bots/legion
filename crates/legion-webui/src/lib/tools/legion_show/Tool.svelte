<script lang="ts">
  /**
   * `legion_show` 的 Tool 组件。
   *
   * ## 它的槽
   *
   * | 槽 | 内容 | 为什么归这里 |
   * |---|---|---|
   * | `debugPanel` | 路径输入 + 「打开文档」 | 这是**操作** |
   *
   * ⚠️ 原来还有一个 `setting` 槽，里面是一句「打开时一律用副本」的说明。
   *    2026-11-12 把它并进 `debugPanel` 了 —— 那句话是**规则**（不是可配项），
   *    放在「设置」的位置会让人以为能改。放在调试区当提示是对的。
   *
   * ⚠️ 这条**跟 agent 调 `legion_show({path})` 走同一个
   *    `legion_core::document::show`**：一律开副本、原件永不被改。
   *    两个入口，一个实现。
   *
   * ## 2026-11-12：零 scoped CSS
   *
   * 裸 `<input>` / `<button>` 换 `Input` / `Button`
   * （`check:tokens` 基线制会拦新增裸元素）。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { documentStore } from "$lib/document/store.svelte";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import ToolCard from "../ToolCard.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";

  let { tool, onDone }: { tool: ToolDescriptor; onDone: () => void } = $props();

  /** 默认要打开的路径（记在 localStorage 太早：先把默认值给出来） */
  let path = $state("/tmp/docviewer-test.pdf");
  let msg = $state<{ text: string; error: boolean } | null>(null);
  let busy = $state(false);

  async function open() {
    const p = path.trim();
    if (!p || busy) return;
    busy = true;
    msg = null;
    try {
      await documentStore.show(p);
      // 打开后关掉设置 —— 让用户直接看到文档
      onDone();
    } catch (e) {
      msg = {
        text: t().settings.docOpenFailed(e instanceof Error ? e.message : String(e)),
        error: true,
      };
    } finally {
      busy = false;
    }
  }
</script>

<ToolCard {tool} {onDone}>
  {#snippet debugPanel()}
    <Input
      class="h-7 min-w-[200px] flex-1 font-mono text-xs"
      bind:value={path}
      placeholder={t().settings.docPathPlaceholder}
      onkeydown={(e) => e.key === "Enter" && open()}
    />
    <Button size="xs" variant="outline" data-testid="open-doc" onclick={open} disabled={busy}>
      ▶ {t().settings.openDoc}
    </Button>
    <span
      class="max-w-full truncate text-xs"
      class:text-destructive={msg?.error}
      class:text-muted-foreground={!msg?.error}
    >
      {msg?.text ??
        (documentStore.editing ? `editing → ${documentStore.editing}` : t().settings.showHint)}
    </span>
    <!-- 那句「一律用副本」是**规则**不是配置项，所以放这里当提示 -->
    <span class="text-muted-foreground w-full text-[11px]">{t().settings.showCopyRule}</span>
  {/snippet}
</ToolCard>
