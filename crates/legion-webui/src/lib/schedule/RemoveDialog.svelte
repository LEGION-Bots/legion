<script lang="ts">
  /**
   * 闹钟的**删除确认框** —— 物理删、没有回收站（煊 2026-12-09 拍板：闹钟不是记录，不需要审计）。
   *
   * ## 为什么单独一个框，而不是点一下就删
   *
   | | 关掉（开关） | 删掉 |
   |---|---|---|
   | 能不能恢复 | 再点一下开关 | **找不回来** |
   | 数据 | 留着，只是 enabled=false | **物理行消失** |
   *
   * 删错了没法撤销 —— 所以停一下，并且**把「找不回来」写在框里**，
   * 不是「确定要删除吗」这种废话。
   *
   * ## 文案不在这里拼
   *
   * `store.removeError` 是 `WriteOutcome` 的失败分支（不是字符串）——
   * 纯逻辑层只记「为什么失败」，界面按 `kind` 查消息表。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { scheduleStore } from "./store.svelte";

  const target = $derived(scheduleStore.removeTarget);
  const error = $derived(scheduleStore.removeError);

  let removing = $state(false);

  async function confirm(): Promise<void> {
    if (!target) return;
    removing = true;
    try {
      await scheduleStore.confirmRemove();
    } finally {
      removing = false;
    }
  }

  function errorText(): string {
    if (!error) return "";
    return error.kind === "notOwner"
      ? t().schedule.removeFailNotOwner(error.createdBy)
      : t().schedule.removeFailNotFound;
  }
</script>

<Dialog.Root open={target !== null} onOpenChange={(v) => !v && scheduleStore.cancelRemove()}>
  <Dialog.Content class="sm:max-w-md" data-testid="schedule-remove-dialog">
    <Dialog.Header>
      <Dialog.Title>{t().schedule.removeTitle(target?.name ?? "")}</Dialog.Title>
    </Dialog.Header>

    <div class="flex flex-col gap-2 py-1 text-sm">
      <p>{t().schedule.removeWhat}</p>
      {#if error}
        <div
          class="border-destructive/40 bg-destructive/5 text-destructive rounded-md border p-2 text-xs whitespace-pre-wrap"
          data-testid="schedule-remove-error"
        >
          {errorText()}
        </div>
      {/if}
    </div>

    <Dialog.Footer>
      <Button variant="outline" onclick={() => scheduleStore.cancelRemove()} data-testid="schedule-remove-cancel">
        {t().schedule.removeCancel}
      </Button>
      <Button
        variant="destructive"
        disabled={removing}
        onclick={confirm}
        data-testid="schedule-remove-confirm"
      >
        {t().schedule.removeConfirm}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
