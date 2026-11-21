<script lang="ts">
  /**
   * ⭐ **删一个 MCP server 的确认框**（#798 最后一件）。
   *
   * ## 为什么要一个单独的框，而不是点一下就删
   *
   * 删除跟「关掉」不是一个量级的动作：
   *
   * | | 关掉（开关） | 删掉 |
   * |---|---|---|
   * | 配置文件 | 留着 | **移进回收站** |
   * | 注册表 | 留着（重启还回来） | **摘掉** |
   * | agent 手里的挂载 | 摘掉 | 摘掉 |
   * | 怎么撤销 | 再点一下开关 | **去 `~/.legion/trash/mcp/` 捞文件** |
   *
   * 一行一个按钮、点错就删的话，代价是去回收站里找回。所以这里停一下，
   * 并且**把要做的事写在按钮上面** —— 不是「确定要删除吗」这种废话。
   *
   * ## ⚠️ 它不说「彻底删除」
   *
   * 文件是移走的，不是 `rm`。文案必须准确：说「彻底删除」会让人以为
   * 找不回来了，反而去别处备份；说「移到回收站」他才找得到。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { mcpStore } from "./store.svelte";

  const target = $derived(mcpStore.removeTarget);

  let error = $state<string | null>(null);

  /** 打开新的一条时把上一条的错误清掉（否则串台） */
  let lastTarget: unknown = null;
  $effect(() => {
    const tg = target;
    if (tg !== lastTarget) {
      lastTarget = tg;
      error = null;
    }
  });

  async function confirm(): Promise<void> {
    if (!target) return;
    error = null;
    const res = await mcpStore.remove(target.id);
    // ⚠️ **失败不关框**：错误要显示在它自己的上下文里（删的是哪一条、删到哪一步）
    if (!res.ok) error = res.error;
  }
</script>

<Dialog.Root open={target !== null} onOpenChange={(v) => !v && mcpStore.cancelRemove()}>
  <Dialog.Content class="sm:max-w-md" data-testid="mcp-remove-dialog">
    <Dialog.Header>
      <Dialog.Title>{t().mcp.removeTitle(target?.name ?? "")}</Dialog.Title>
    </Dialog.Header>

    <div class="flex flex-col gap-2 py-1 text-sm">
      <p>{t().mcp.removeWhat}</p>
      <p class="text-muted-foreground text-xs">{t().mcp.removeWhere}</p>
      {#if error}
        <div
          class="border-destructive/40 bg-destructive/5 text-destructive rounded-md border p-2 text-xs whitespace-pre-wrap"
          data-testid="mcp-remove-error"
        >
          {error}
        </div>
      {/if}
    </div>

    <Dialog.Footer>
      <Button variant="outline" onclick={() => mcpStore.cancelRemove()} data-testid="mcp-remove-cancel">
        {t().mcp.installCancel}
      </Button>
      <Button
        variant="destructive"
        disabled={mcpStore.removing}
        onclick={confirm}
        data-testid="mcp-remove-confirm"
      >
        {mcpStore.removing ? t().mcp.removing : t().mcp.removeServer}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
