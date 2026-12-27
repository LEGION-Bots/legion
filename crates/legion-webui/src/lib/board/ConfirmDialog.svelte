<script lang="ts">
  /**
   * ⭐ 白板的确认框 —— 危险操作（删公告 / 删帖 / 解散部门）与「放弃未保存的修改」共用这一份。
   *
   * ## 为什么是 Dialog 而不是 AlertDialog
   *
   * `lib/components/ui/` 里**没有 alert-dialog**（只有 `alert` 横幅）。照仓里既有的确认框配方
   * （`lib/schedule/RemoveDialog.svelte`、`lib/mcp/RemoveDialog.svelte`）：
   * 一个 `Dialog` + 危险按钮 `variant="destructive"`；**标题写问题、正文写后果**，按钮写清动作与对象
   * （不是「确定」）。
   *
   * ⚠️ **受控**：由父组件 `{#if confirm}` 决定挂不挂。Esc / 点遮罩 / 关闭 ✕ 都走 `onCancel`。
   * ⚠️ 可以叠在另一个 dialog 上面（「放弃未保存的修改？」就是这样用的 —— 它自己的 `Dialog.Root`
   *    和底下那个是兄弟，不是嵌套在 `Dialog.Content` 里）。
   */
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { Button } from "$lib/components/ui/button/index.js";

  let {
    title,
    body,
    confirmLabel,
    cancelLabel = undefined,
    destructive = true,
    onConfirm,
    onCancel,
    testid,
  }: {
    title: string;
    body: string;
    /** 危险按钮上写的**动作与对象**（「删除公告」不是「确定」） */
    confirmLabel: string;
    /** 取消按钮的文案；不给 = 通用「取消」 */
    cancelLabel?: string;
    destructive?: boolean;
    onConfirm: () => void;
    onCancel: () => void;
    testid: string;
  } = $props();

  const f = $derived(t().board);
</script>

<Dialog.Root open={true} onOpenChange={(v) => !v && onCancel()}>
  <Dialog.Content class="sm:max-w-md" data-testid={testid}>
    <Dialog.Header>
      <Dialog.Title>{title}</Dialog.Title>
      <Dialog.Description>{body}</Dialog.Description>
    </Dialog.Header>
    <Dialog.Footer>
      <Button variant="outline" onclick={onCancel} data-testid={`${testid}-cancel`}>
        {cancelLabel ?? f.cancel}
      </Button>
      <Button
        variant={destructive ? "destructive" : "default"}
        onclick={onConfirm}
        data-testid={`${testid}-confirm`}>{confirmLabel}</Button
      >
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
